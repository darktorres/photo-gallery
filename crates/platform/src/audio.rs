//! Qt's PipeWire audio output, and whether PipeWire can start here. Qt 6.12 uses PipeWire for audio when its library is
//! installed, and then dereferences a NULL PipeWire context if PipeWire cannot make one. A PipeWire install without its
//! client configuration (`client.conf`, which the `pipewire` package ships, not the libraries) is one such case: its
//! `pw_context_new` returns NULL. The app asks Qt for PulseAudio in that case ([`crate::qt_env::prepare`]).
//!
//! The question is asked in a child process, with a time limit: it is asked before the app has a window or a log, so a
//! PipeWire that hangs, or crashes, must not take the app with it.

#![cfg_attr(
    target_os = "linux",
    expect(unsafe_code, reason = "FFI: the child process, and the PipeWire calls it makes, on Linux")
)]

#[cfg(target_os = "linux")]
use std::ffi::{c_char, c_int, c_void};
#[cfg(target_os = "linux")]
use std::io;
#[cfg(target_os = "linux")]
use std::path::Path;
#[cfg(target_os = "linux")]
use std::ptr;
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use libloading::Library;

/// How long the child has to answer. PipeWire makes a context in a few milliseconds.
#[cfg(target_os = "linux")]
const ANSWER_WAIT: Duration = Duration::from_secs(2);

/// Whether PipeWire's library is installed and cannot make a context, the way Qt's startup makes one: a thread loop
/// started, then a context on its loop (no daemon is needed). True as well when it does not answer in time
/// (`ANSWER_WAIT`), or crashes. False where the library is absent (Qt does not use PipeWire then), where PipeWire works,
/// where no child could be made to ask, and off Linux.
///
/// Call it while the process has one thread: the child is a fork, which has only the calling one.
#[must_use]
pub fn pipewire_context_fails() -> bool {
    #[cfg(target_os = "linux")]
    {
        in_child(context_fails, ANSWER_WAIT).unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// What `ask` says, asked in a forked child that has `limit` to answer: true as well for a child that does not end in time
/// (it is killed), or that ends any other way than by answering. An error when there is no child.
#[cfg(target_os = "linux")]
fn in_child(ask: fn() -> bool, limit: Duration) -> io::Result<bool> {
    const NO: c_int = 0;
    const YES: c_int = 1;
    let mut ends: [c_int; 2] = [-1; 2];
    // SAFETY: `ends` has room for the pipe's two descriptors.
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let [read, write] = ends;
    // SAFETY: the child only asks and exits. It has the calling thread alone, which is every thread the process has.
    let child = unsafe { libc::fork() };
    if child == 0 {
        let answer = std::panic::catch_unwind(ask).map_or(YES, |fails| if fails { YES } else { NO });
        // SAFETY: ends the child at once: no destructor and no exit handler of the parent's runs in it.
        unsafe { libc::_exit(answer) };
    }
    let failed = (child < 0).then(io::Error::last_os_error);
    // SAFETY: this process's copy of the write end, used by nobody here. The child's own copy is then the last one, and the
    // read end reports the hang-up when the child ends, however it ends.
    if unsafe { libc::close(write) } != 0 {
        crate::diag::failure("pipe_close_write", &io::Error::last_os_error().to_string());
    }
    if let Some(e) = failed {
        // SAFETY: the read end, used by nobody after this.
        if unsafe { libc::close(read) } != 0 {
            crate::diag::failure("pipe_close_read_after_failed_fork", &io::Error::last_os_error().to_string());
        }
        return Err(e);
    }
    let ended = ends_within(read, limit);
    // SAFETY: as above.
    if unsafe { libc::close(read) } != 0 {
        crate::diag::failure("pipe_close_read", &io::Error::last_os_error().to_string());
    }
    if !ended {
        // SAFETY: a signal to the child, which has not been waited for, so its number is still its own.
        if unsafe { libc::kill(child, libc::SIGKILL) } != 0 {
            crate::diag::failure("pipe_probe_kill", &io::Error::last_os_error().to_string());
        }
    }
    let mut status: c_int = 0;
    // A killed child ends at once, unless the kernel holds it: then it is left as it is, rather than waited for.
    let flags = if ended { 0 } else { libc::WNOHANG };
    // SAFETY: `status` is this call's to write, and the child is this process's.
    let waited = unsafe { libc::waitpid(child, &raw mut status, flags) };
    Ok(!(ended && waited == child && libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == NO))
}

/// Whether the pipe's other end, whose reading end is `read`, is closed within `limit`.
#[cfg(target_os = "linux")]
fn ends_within(read: c_int, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let mut poll = libc::pollfd { fd: read, events: libc::POLLIN, revents: 0 };
        let wait = c_int::try_from(left.as_millis()).unwrap_or(c_int::MAX);
        // SAFETY: one descriptor, described by `poll`, which outlives the call.
        match unsafe { libc::poll(&raw mut poll, 1, wait) } {
            0 => return false,
            n if n > 0 => return true,
            // Interrupted by a signal: what is left of the time is waited for.
            _ if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
            _ => return false,
        }
    }
}

/// The question itself, asked of this process's own PipeWire library.
#[cfg(target_os = "linux")]
fn context_fails() -> bool {
    // SAFETY: loading PipeWire's library runs its initializers, as Qt's own load of it does.
    let Ok(lib) = (unsafe { crate::dll::load(Path::new("libpipewire-0.3.so.0")) }) else {
        return false;
    };
    symbols_fail(&lib).unwrap_or(false)
}

#[cfg(target_os = "linux")]
type Init = unsafe extern "C" fn(*mut c_int, *mut c_void);
#[cfg(target_os = "linux")]
type LoopNew = unsafe extern "C" fn(*const c_char, *const c_void) -> *mut c_void;
#[cfg(target_os = "linux")]
type LoopStart = unsafe extern "C" fn(*mut c_void) -> c_int;
#[cfg(target_os = "linux")]
type LoopCall = unsafe extern "C" fn(*mut c_void);
#[cfg(target_os = "linux")]
type LoopGetLoop = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
#[cfg(target_os = "linux")]
type ContextNew = unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void;
#[cfg(target_os = "linux")]
type ContextDestroy = unsafe extern "C" fn(*mut c_void);

/// The startup itself, in the order Qt makes its calls. `None` when a function is missing (the check is then not made).
#[cfg(target_os = "linux")]
fn symbols_fail(lib: &Library) -> Option<bool> {
    let init: Init = symbol(lib, b"pw_init\0")?;
    let loop_new: LoopNew = symbol(lib, b"pw_thread_loop_new\0")?;
    let loop_start: LoopStart = symbol(lib, b"pw_thread_loop_start\0")?;
    let loop_stop: LoopCall = symbol(lib, b"pw_thread_loop_stop\0")?;
    let loop_lock: LoopCall = symbol(lib, b"pw_thread_loop_lock\0")?;
    let loop_unlock: LoopCall = symbol(lib, b"pw_thread_loop_unlock\0")?;
    let loop_destroy: LoopCall = symbol(lib, b"pw_thread_loop_destroy\0")?;
    let loop_get_loop: LoopGetLoop = symbol(lib, b"pw_thread_loop_get_loop\0")?;
    let context_new: ContextNew = symbol(lib, b"pw_context_new\0")?;
    let context_destroy: ContextDestroy = symbol(lib, b"pw_context_destroy\0")?;

    // SAFETY: each call is PipeWire's own, with the arguments its header declares: null options, the loop started before
    // the context is made on it, and the context destroyed under the lock before the loop is stopped and destroyed.
    unsafe {
        init(ptr::null_mut(), ptr::null_mut());
        let thread_loop = loop_new(c"PwEventLoop".as_ptr(), ptr::null());
        if thread_loop.is_null() {
            return Some(true);
        }
        let started = loop_start(thread_loop) == 0;
        let mut context = ptr::null_mut();
        if started {
            loop_lock(thread_loop);
            context = context_new(loop_get_loop(thread_loop), ptr::null_mut(), 0);
            loop_unlock(thread_loop);
        }
        let fails = context.is_null();
        if !context.is_null() {
            loop_lock(thread_loop);
            context_destroy(context);
            loop_unlock(thread_loop);
        }
        if started {
            loop_stop(thread_loop);
        }
        loop_destroy(thread_loop);
        Some(fails)
    }
}

/// The function `name` of `lib`, as the type `T` (a C function pointer). `None` when the library does not have it.
#[cfg(target_os = "linux")]
fn symbol<T: Copy>(lib: &Library, name: &[u8]) -> Option<T> {
    // SAFETY: the caller names a function with the C signature `T` declares, as PipeWire's headers do.
    unsafe { lib.get::<T>(name).ok().map(|symbol| *symbol) }
}

#[cfg(test)]
mod tests {
    use super::pipewire_context_fails;

    // Only meaningful where PipeWire's client configuration is missing: run it with PIPEWIRE_CONFIG_DIR set to an empty
    // folder (`cargo test -p pg-platform audio -- --ignored`), where it reports the failure Qt crashes on.
    #[test]
    #[ignore = "needs PipeWire's client configuration missing: run with PIPEWIRE_CONFIG_DIR set to an empty folder"]
    fn a_missing_client_configuration_is_reported() {
        assert!(pipewire_context_fails());
    }

    #[test]
    fn the_check_does_not_panic_here() {
        // The answer depends on the machine (a PipeWire install with its configuration gives false); the check itself must
        // return either way, and its answer is the run's record of this machine.
        println!("PipeWire context check on this machine: fails = {}", pipewire_context_fails());
    }

    // The child's answer comes back, and a child that hangs, or dies, is one whose PipeWire can't be used. The limit holds.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_child_that_hangs_or_dies_is_a_failure() {
        use std::time::{Duration, Instant};

        let long = Duration::from_secs(20);
        assert!(!super::in_child(|| false, long).unwrap());
        assert!(super::in_child(|| true, long).unwrap());
        assert!(super::in_child(|| std::process::abort(), long).unwrap());
        #[expect(clippy::infinite_loop, reason = "the child that hangs: the parent's time limit ends it")]
        fn hangs() -> bool {
            loop {
                std::thread::sleep(Duration::from_secs(1));
            }
        }
        let began = Instant::now();
        assert!(super::in_child(hangs, Duration::from_millis(100)).unwrap());
        assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
    }
}
