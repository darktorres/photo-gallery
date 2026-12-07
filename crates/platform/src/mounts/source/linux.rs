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

use super::{Event, EventKind, MountSource, Sink, Watching};

/// The mount table of this thread's mount namespace (`/proc/self` is the leader's, which a thread that unshared does not have).
const TABLE: &str = "/proc/thread-self/mountinfo";

/// The running watch: its cancellation (the writer), its thread, and whether the table could not be polled any more.
struct Watch {
    cancel: Option<std::io::PipeWriter>,
    thread: Option<JoinHandle<()>>,
    degraded: Arc<AtomicBool>,
}

impl Watching for Watch {
    fn stop(&mut self) -> bool {
        let Some(cancel) = self.cancel.take() else { return false };
        // Dropping the writer raises POLLHUP on the reader, which the loop takes as a stop.
        drop(cancel);
        if let Some(thread) = self.thread.take() {
            // The loop does nothing that can block once it is woken, so the join is prompt.
            let _ = thread.join();
        }
        true
    }

    fn degraded(&self) -> bool {
        self.degraded.load(Ordering::Relaxed)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Polls `fd` for `events` (and the cancellation pipe), reporting each wake as a change until the pipe hangs up. `POLLERR`
/// and `POLLPRI` on the table are a change; `POLLNVAL` is a source that cannot be polled, so the watch is degraded and ends.
fn run(fd: RawFd, events: i16, cancel: std::io::PipeReader, sink: Sink, degraded: Arc<AtomicBool>) {
    let cancel_fd = cancel.as_raw_fd();
    loop {
        let mut fds = [
            libc::pollfd { fd, events, revents: 0 },
            libc::pollfd { fd: cancel_fd, events: libc::POLLIN, revents: 0 },
        ];
        // SAFETY: `fds` is a valid array of two pollfd, and the descriptors are open: `fd` is owned by the watch and
        // `cancel` lives until this function returns. No timeout: the wake is the change or the cancellation.
        let polled = unsafe { libc::poll(fds.as_mut_ptr(), libc::nfds_t::from(2u8), -1) };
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
    let thread = std::thread::Builder::new().name("mount table".into()).spawn(move || {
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
    use std::sync::Mutex;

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
        assert!(watch.stop());
        assert!(!watch.stop());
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
}
