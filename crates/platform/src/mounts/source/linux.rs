//! The Linux source: the mount table's changes. `/proc/thread-self/mountinfo` is polled for `POLLPRI` (the kernel raises it once
//! per change, for each open file), with the read end of a pipe for cancellation. The pipe is close-on-exec by construction,
//! so the children the library runs do not inherit it, and dropping its writer raises `POLLHUP` on the reader, which ends the
//! watch.
//!
//! Only `POLLPRI` is asked for: the kernel's `mounts_poll` always returns `POLLIN`, so asking for it would spin. Every event
//! carries no key (the table is relisted), since the change says nothing of which mount moved.
//!
//! The loop takes any descriptor and event mask so the tests run it on a pipe; the table is the only use in the app.

#![expect(unsafe_code, reason = "FFI: poll(2) on the mount table and on the cancellation pipe")]

use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use super::types::{Event, EventKind, MountSource, Sink, Watching};

/// The mount table of this thread's mount namespace (`/proc/self` is the leader's, which a thread that unshared does not have).
const TABLE: &str = "/proc/thread-self/mountinfo";

/// The running watch: its cancellation (the writer), its thread, and whether the table could not be polled any more.
struct Watch {
    cancel: Option<std::io::PipeWriter>,
    thread: Option<JoinHandle<()>>,
    degraded: Arc<AtomicBool>,
}

impl Watch {
    /// Ends the watch whose cancellation is `cancel`, and joins its thread. An error when the thread panicked.
    fn end(&mut self, cancel: std::io::PipeWriter) -> io::Result<()> {
        // Dropping the writer is the stop: it raises POLLHUP on the reader, which the loop takes as one.
        drop(cancel);
        let Some(thread) = self.thread.take() else { return Ok(()) };
        // The loop does nothing that can block once it is woken, so the join is prompt.
        thread.join().map_err(|_| io::Error::other("the mount table watch's thread panicked"))
    }
}

impl Watching for Watch {
    fn stop(&mut self) -> io::Result<()> {
        let Some(cancel) = self.cancel.take() else { return Ok(()) };
        self.end(cancel)
    }

    fn degraded(&self) -> bool {
        self.degraded.load(Ordering::Relaxed)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // A drop finds the watch stopped already more often than not, and then there is nothing to end.
        if let Err(error) = self.stop() {
            crate::diag::failure("mount_watch_thread_panicked", &error.to_string());
        }
    }
}

/// Polls `fd` for `events` (and the cancellation pipe), reporting each wake as a change until the pipe hangs up. `POLLERR`
/// and `POLLPRI` on the table are a change; `POLLNVAL` is a source that cannot be polled, so the watch is degraded and ends.
fn run(fd: RawFd, events: i16, cancel: std::io::PipeReader, sink: Sink, degraded: Arc<AtomicBool>) {
    let cancel_fd = cancel.as_raw_fd();
    loop {
        let mut fds =
            [libc::pollfd { fd, events, revents: 0 }, libc::pollfd { fd: cancel_fd, events: libc::POLLIN, revents: 0 }];
        // The thread is marked idle while it polls: it waits for the table to change by design.
        let idle = crate::mounts::threads::idle_for("mount_events");
        // SAFETY: `fds` is a valid array of two pollfd, and the descriptors are open: `fd` is owned by the watch and
        // `cancel` lives until this function returns. No timeout: the wake is the change or the cancellation.
        let polled = unsafe { libc::poll(fds.as_mut_ptr(), libc::nfds_t::from(2u8), -1) };
        drop(idle);
        if polled < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            degraded.store(true, Ordering::Relaxed);
            return;
        }
        if fds[1].revents != 0 {
            return;
        }
        // A table that cannot be polled, or one that hung up, is not quiet: the watch is degraded and ends (a hung-up
        // descriptor is ready at once, so going on would spin).
        if fds[0].revents & (libc::POLLNVAL | libc::POLLHUP) != 0 {
            degraded.store(true, Ordering::Relaxed);
            return;
        }
        if fds[0].revents & (libc::POLLPRI | libc::POLLERR) != 0 {
            sink(Event { kind: EventKind::Change, key: None });
        }
    }
}

/// Starts a watch on `table` (kept open by the watch) for `events`.
fn spawn_watch<F: AsRawFd + Send + 'static>(table: F, events: i16, sink: Sink) -> io::Result<Box<dyn Watching>> {
    let (cancel_read, cancel_write) = std::io::pipe()?;
    let degraded = Arc::new(AtomicBool::new(false));
    let thread_degraded = Arc::clone(&degraded);
    let thread = std::thread::Builder::new().name("mount-events".into()).spawn(move || {
        crate::mounts::threads::thread_started("watching the mount table");
        let fd = table.as_raw_fd();
        run(fd, events, cancel_read, sink, thread_degraded);
        drop(table);
    })?;
    Ok(Box::new(Watch { cancel: Some(cancel_write), thread: Some(thread), degraded }))
}

/// The Linux source of volume events.
pub(super) struct Source;

impl MountSource for Source {
    fn watch(&self, sink: Sink) -> io::Result<Box<dyn Watching>> {
        let table = File::open(TABLE)?;
        spawn_watch(table, libc::POLLPRI, sink)
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::{CStr, CString};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::process::CommandExt;
    use std::path::Path;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use super::*;

    fn events() -> (Sink, Arc<Mutex<Vec<Event>>>) {
        let out = Arc::new(Mutex::new(Vec::new()));
        let sink_out = Arc::clone(&out);
        (Arc::new(move |event| sink_out.lock().unwrap().push(event)), out)
    }

    #[test]
    fn an_idle_table_does_not_wake_the_poll() {
        let table = File::open(TABLE).expect("the mount table of this namespace");
        let mut fds = [libc::pollfd { fd: table.as_raw_fd(), events: libc::POLLPRI, revents: 0 }];
        // Retried once: a busy namespace can change between the two polls.
        let quiet = (0..2).any(|_| {
            // SAFETY: one valid pollfd, open for the call; a zero timeout returns at once.
            let polled = unsafe { libc::poll(fds.as_mut_ptr(), 1, 0) };
            polled == 0
        });
        assert!(quiet, "the table reports no change on an idle host: POLLPRI is not an always-on event");
    }

    #[test]
    fn stop_ends_the_thread_and_a_second_stop_is_not_a_second_stop() {
        let (read, _write) = std::io::pipe().unwrap();
        let (sink, _out) = events();
        let mut watch = spawn_watch(read, libc::POLLIN, sink).unwrap();
        watch.stop().expect("the watch stops, its thread not having panicked");
        watch.stop().expect("a second stop does nothing and is not an error");
        assert!(!watch.degraded());
    }

    #[test]
    fn dropping_the_watch_stops_it() {
        let (read, _write) = std::io::pipe().unwrap();
        let (sink, _out) = events();
        drop(spawn_watch(read, libc::POLLIN, sink).unwrap());
    }

    #[test]
    fn a_hung_up_descriptor_ends_the_watch_as_degraded_and_does_not_spin() {
        // The writer is gone before the loop starts: the reader is hung up, which is not a quiet table.
        let (read, write) = std::io::pipe().unwrap();
        drop(write);
        let (cancel_read, _cancel_write) = std::io::pipe().unwrap();
        let (sink, out) = events();
        let degraded = Arc::new(AtomicBool::new(false));
        run(read.as_raw_fd(), libc::POLLIN, cancel_read, sink, Arc::clone(&degraded));
        assert!(degraded.load(Ordering::Relaxed));
        assert!(out.lock().unwrap().is_empty(), "a hang-up is not a change");
    }

    /// Set in the child that `a_mount_in_a_new_namespace_is_seen_by_the_source` re-runs: its value is the folder to mount on.
    const CHILD_TARGET: &str = "PG_PLATFORM_MOUNT_NS_TARGET";

    /// The libtest name of that test, which the child runs alone.
    const NAMESPACE_TEST: &str = "mounts::source::linux::tests::a_mount_in_a_new_namespace_is_seen_by_the_source";

    /// Writes `bytes` to the file at `path` with open, write and close only, so it can run between fork and exec. A short
    /// write is an error too.
    fn write_file(path: &CStr, bytes: &[u8]) -> io::Result<()> {
        // SAFETY: `path` is NUL-terminated and lives for the call.
        let fd = unsafe { libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `bytes` is readable for its length, and `fd` is open until the close below.
        let written = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
        let error = io::Error::last_os_error();
        // SAFETY: `fd` is ours and is closed once. A close that fails can be the write's failure, so it is an error
        // too.
        let closed = unsafe { libc::close(fd) };
        if usize::try_from(written).ok() != Some(bytes.len()) {
            return Err(if written < 0 { error } else { io::Error::from_raw_os_error(libc::EIO) });
        }
        if closed != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// The child's half: the watch opens the table of this namespace, a tmpfs is mounted on `target` in it, and the source
    /// reports the change and the table shows the mount. Each step names itself in its failure message, so the parent's
    /// output says which one failed. The test asserts the change and the table line, not how the mount propagates, so the
    /// namespace's propagation is left as it came: a container's root mounts are locked, and changing them is refused.
    fn mount_and_observe(target: &Path) {
        let (sink, out) = events();
        let mut watch = Source.watch(sink).expect("step 1 (open the mount table of the new namespace) failed");
        let point = CString::new(target.as_os_str().as_bytes()).expect("step 2 (the mount point) has no NUL byte");
        let fstype = c"tmpfs";
        // SAFETY: `point` is a folder the test made, and both strings are NUL-terminated and live for the call. The mount is
        // in this process's own namespace, which the child unshared before it started.
        let rc = unsafe { libc::mount(fstype.as_ptr(), point.as_ptr(), fstype.as_ptr(), 0, std::ptr::null()) };
        assert_eq!(rc, 0, "step 2 (mount a tmpfs on {}) failed: {}", target.display(), io::Error::last_os_error());
        let deadline = Instant::now() + Duration::from_secs(10);
        while !out.lock().unwrap().iter().any(|event| event.kind == EventKind::Change) {
            assert!(Instant::now() < deadline, "step 3 (the source reports the mount as a change) timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
        // mountinfo spells a space in a path as `\040`.
        let needle = target.to_string_lossy().replace(' ', r"\040");
        let table = std::fs::read_to_string(TABLE).expect("step 4 (read the mount table) failed");
        assert!(
            table.lines().any(|line| line.contains(&needle)),
            "step 4 (the table shows the mount on {needle}) failed"
        );
        watch.stop().expect("step 5 (stop the watch) failed");
    }

    /// A mount in a new mount namespace is seen by the source. The mount is made in a child that owns the namespace. The
    /// test process is multi-threaded and `unshare(CLONE_NEWUSER)` needs one thread, so the child is this test binary run
    /// again with only this test, and the unshare runs in the forked child before its exec (`Command::pre_exec`). The
    /// child's exit status is the result. Needs unprivileged user namespaces (CI sets
    /// `kernel.apparmor_restrict_unprivileged_userns=0`).
    #[test]
    fn a_mount_in_a_new_namespace_is_seen_by_the_source() {
        if let Some(target) = std::env::var_os(CHILD_TARGET) {
            mount_and_observe(Path::new(&target));
            return;
        }
        let dir = crate::testing::run_folder("scratch_platform", "mount-ns").expect("a scratch folder");
        let target = dir.join("mnt");
        std::fs::create_dir_all(&target).expect("the mount point");
        let mut command = std::process::Command::new(std::env::current_exe().expect("this test binary"));
        let child =
            command.args(["--exact", NAMESPACE_TEST, "--nocapture", "--test-threads=1"]).env(CHILD_TARGET, &target);
        // The outer ids are read here, and the map lines are formatted here, so the closure below allocates nothing.
        // SAFETY: getuid and getgid take no arguments and cannot fail.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let uid_map = format!("0 {uid} 1\n").into_bytes();
        let gid_map = format!("0 {gid} 1\n").into_bytes();
        // The child maps its outer ids to root in its new user namespace, as `unshare -r` does. Without a map it is the
        // unmapped overflow user, and the tmpfs mount in its namespace is refused.
        let map_namespace = move || -> io::Result<()> {
            // SAFETY: unshare takes only flags. The forked child has one thread, so the namespace change is allowed.
            if unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNS) } != 0 {
                return Err(io::Error::last_os_error());
            }
            write_file(c"/proc/self/setgroups", b"deny")?;
            write_file(c"/proc/self/uid_map", &uid_map)?;
            write_file(c"/proc/self/gid_map", &gid_map)
        };
        // SAFETY: the closure runs in the forked child before exec, where the fork left a single thread. It makes only
        // unshare, open, write and close, and allocates nothing.
        let child = unsafe { child.pre_exec(map_namespace) };
        // The child's output is kept, so a failing step is named in this test's failure.
        let out = child.output().expect("step 0 (the child starts: unshare, its uid and gid maps, then exec) failed");
        crate::testing::remove_tree(&dir);
        assert!(
            out.status.success(),
            "the child failed ({}); unprivileged user namespaces must be allowed.\n--- child stdout\n{}\n--- child stderr\n{}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// With no change to the table, a poll for `POLLPRI` with a timeout returns at the timeout with no event: the kernel
    /// raises `POLLPRI` only on a change. Retried, since a busy host's namespace can change between two polls.
    #[test]
    fn an_idle_poll_times_out_with_no_event() {
        let table = File::open(TABLE).expect("the mount table of this namespace");
        let timed_out = (0..3).any(|_| {
            let mut fds = [libc::pollfd { fd: table.as_raw_fd(), events: libc::POLLPRI, revents: 0 }];
            // SAFETY: one valid pollfd, open for the call, and a timeout of 100 ms.
            let polled = unsafe { libc::poll(fds.as_mut_ptr(), 1, 100) };
            polled == 0 && fds[0].revents == 0
        });
        assert!(timed_out, "the poll of an idle table times out with no event");
    }

    /// Dropping the cancel writer wakes the poll. While nothing is ready and nothing is cancelled, the loop stays in the poll;
    /// once the writer is dropped it ends, neither degraded nor with an event.
    #[test]
    fn dropping_the_cancel_writer_wakes_the_poll() {
        // The watched descriptor: its writer stays open, so the reader is never ready.
        let (watched, _watched_writer) = std::io::pipe().expect("a pipe");
        let (cancel_read, cancel_write) = std::io::pipe().expect("a pipe");
        let (sink, out) = events();
        let degraded = Arc::new(AtomicBool::new(false));
        let fd = watched.as_raw_fd();
        let thread_degraded = Arc::clone(&degraded);
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            run(fd, libc::POLLIN, cancel_read, sink, thread_degraded);
            done_tx.send(()).expect("the test waits for the loop to end");
        });
        assert!(
            done_rx.recv_timeout(Duration::from_millis(100)).is_err(),
            "the loop waits in the poll while nothing changes or cancels"
        );
        drop(cancel_write);
        done_rx.recv_timeout(Duration::from_secs(5)).expect("dropping the writer wakes the poll and the loop ends");
        thread.join().expect("the loop thread does not panic");
        assert!(!degraded.load(Ordering::Relaxed), "a cancel is not a degradation");
        assert!(out.lock().unwrap().is_empty(), "a cancel is not a change");
    }
}
