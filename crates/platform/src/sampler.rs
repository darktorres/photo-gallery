//! Stack sampling: where a thread is, now. The watchdog samples a thread of this process whose open step has run too long
//! or that is busy without moving ([`Sampler::new`]); `pg-driver sample` samples another process ([`Sampler::attach`]). A
//! sample is the thread's return addresses, innermost first, each as a module and an offset into it ([`Frame`]), so a
//! stack can be written down and symbolised later, offline, on another machine: the module's path and debug id
//! ([`Module`]) name the symbols to use (the PDB on Windows, the build id's debug file on Linux).
//!
//! How each platform takes a sample, and what it costs the sampled thread:
//!
//! - Windows, this process: the thread is suspended, its registers are read (`GetThreadContext`), and its stack is copied,
//!   from its stack pointer to the top of the stack's committed region, into a buffer the sampler owns; then it is
//!   resumed. The thread is held for the copy only: tens of microseconds for a stack of a few hundred KiB. Nothing that
//!   allocates or takes a lock runs while it is held, since the held thread may own the heap's lock or the loader's: the
//!   calls made are system calls (`GetThreadContext`, `VirtualQuery`, `ReadProcessMemory`), and the buffer is grown, when
//!   a stack outgrows it, only after the thread is resumed (and the sample is taken again). The stack is unwound
//!   afterwards, from the copy, with the system's x64 unwinder (`RtlLookupFunctionEntry`, `RtlVirtualUnwind`), which may
//!   take the loader's lock and so is never run while the thread is held. The copy's words that point into the original
//!   stack (saved frame pointers, the registers' stack addresses) are moved to point into the copy first, so the unwinder
//!   reads only the copy. A thread whose stack pointer sits in its stack's guard page (it is growing its stack) is not
//!   copied, since reading a guard page from another thread would take the guard away; that sample fails, and the next
//!   one usually succeeds. A thread the system refuses to resume stays suspended: that sample fails with the system's
//!   error, and the sampler does not suspend the thread again (`ResourceBusy`).
//! - Windows, another process: dbghelp's `StackWalkEx`, with the process's own unwind tables (`SymFunctionTableAccess64`,
//!   `SymGetModuleBase64`), while the thread is suspended. dbghelp is single-threaded, so its calls take one lock in this
//!   process; the other process's locks are not this one's, so the walk may allocate while the thread is held.
//! - Linux, this process: a real-time signal (`SIGRTMIN + 5`) sent to the one thread (`tgkill`), whose handler walks the
//!   frame-pointer chain from the interrupted registers into a fixed buffer and reports. The handler is async-signal-safe:
//!   it reads memory only through `process_vm_readv` on this process (a bad frame pointer is an error, not a fault),
//!   allocates nothing and takes no lock. The walk needs frame pointers: code built without them (the default for
//!   optimised Rust, and for most distributions' C libraries) ends the chain early or skips frames. The workspace's Linux
//!   builds (CI's Linux job and the container, `RUSTFLAGS`) pass `-C force-frame-pointers=yes`; Ubuntu's own libraries
//!   keep frame pointers since 24.04, and code from elsewhere (the Qt kit) may end a stack early. A blocked system call the signal interrupts is
//!   restarted (`SA_RESTART`) where the kernel restarts it; the few it does not (`poll`, `nanosleep`, `epoll_wait`) return
//!   `EINTR`, which their callers retry. A thread that blocks the signal does not answer, and its sample times out.
//! - Linux, another process: not built ([`std::io::ErrorKind::Unsupported`]). It would need `ptrace`, which Yama's default
//!   scope refuses for a process that is not a child of the sampler.
//!
//! The sampler never samples the thread that calls it (`InvalidInput`): a thread can't suspend itself and go on walking.
//! A walk is at most [`MAX_FRAMES`] frames; deeper stacks keep their innermost frames. Memory: the frame buffers are fixed;
//! the Windows stack copy is the largest committed stack sampled so far; the module table grows with the modules the
//! process loads. None of them grows with what the app stores.

use std::io;

mod debug_id;
mod stack;
pub use stack::{Frame, MAX_FRAMES, Module, Stack};

#[cfg(all(windows, target_arch = "x86_64"))]
mod windows;
// `self::`: the `windows` crate is a dependency too, so the bare name would be ambiguous.
#[cfg(all(windows, target_arch = "x86_64"))]
use self::windows as imp;

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
mod linux;
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
use self::linux as imp;

#[cfg(not(any(all(windows, target_arch = "x86_64"), all(target_os = "linux", target_pointer_width = "64"))))]
mod imp {
    //! Elsewhere no thread is sampled: making a sampler fails with `Unsupported`, and no module is listed.

    use super::stack::{Located, Module, Stack};
    use std::convert::Infallible;
    use std::io;

    /// A sampler that can't be made here.
    pub(super) struct Inner(Infallible);

    impl Inner {
        /// No sampler on this platform.
        pub(super) fn new() -> io::Result<Inner> {
            Err(io::Error::new(io::ErrorKind::Unsupported, "stack sampling is not built on this platform"))
        }

        /// No sampler on this platform.
        pub(super) fn attach(_pid: u32) -> io::Result<Inner> {
            Self::new()
        }

        /// Never called: no sampler exists.
        pub(super) fn threads(&self) -> Vec<u64> {
            match self.0 {}
        }

        /// Never called: no sampler exists.
        pub(super) fn sample(&mut self, _tid: u64) -> io::Result<Stack> {
            match self.0 {}
        }

        /// Never called: no sampler exists.
        pub(super) fn modules(&self) -> &[Module] {
            match self.0 {}
        }
    }

    /// No module is listed here.
    pub(super) fn located_modules() -> Vec<Located> {
        Vec::new()
    }
}

/// Samples the stacks of one process's threads: this process's ([`Sampler::new`]) or another's ([`Sampler::attach`]).
/// The sampler keeps the buffers a walk needs and the table of the process's modules that its frames index
/// ([`Sampler::modules`]).
pub struct Sampler {
    /// The platform's sampler.
    inner: imp::Inner,
}

impl Sampler {
    /// A sampler of this process's threads. Fails with `Unsupported` on a platform without one (only Windows on x86-64 and
    /// Linux have one), and on Linux when the sampling signal already has another handler (`AlreadyExists`).
    pub fn new() -> io::Result<Sampler> {
        // Windows's sampler starts without a failure to report, so its constructor cannot fail; the others' can.
        #[cfg(all(windows, target_arch = "x86_64"))]
        let sampler = Sampler { inner: imp::Inner::new() };
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        let sampler = imp::Inner::new().map(|inner| Sampler { inner })?;
        Ok(sampler)
    }

    /// A sampler of process `pid`'s threads. This process's own id gives [`Sampler::new`]'s sampler. Another process is
    /// opened for reading its memory and suspending its threads, which needs the rights a debugger needs over it (the same
    /// user, or an elevated sampler for an elevated process); Linux has no sampler of another process (`Unsupported`).
    pub fn attach(pid: u32) -> io::Result<Sampler> {
        imp::Inner::attach(pid).map(|inner| Sampler { inner })
    }

    /// The ids of the sampled process's threads now (the ids [`Sampler::sample`] takes).
    pub fn threads(&self) -> Vec<u64> {
        self.inner.threads()
    }

    /// One sample of thread `tid`'s stack: its innermost frame first. The first frame is where the thread was; each later
    /// one is a return address, so a symboliser looks up the address one byte before it to name the call. Fails when the
    /// thread has ended, when it is the calling thread (`InvalidInput`), when it does not answer in time (Linux,
    /// `TimedOut`), when its stack can't be read at that moment (it is growing its stack; Windows), or when an earlier
    /// sample could not resume it (`ResourceBusy`; Windows).
    pub fn sample(&mut self, tid: u64) -> io::Result<Stack> {
        self.inner.sample(tid)
    }

    /// The modules the sampler's frames index ([`Frame::module`]), in the order first seen. A module is added when a sample
    /// finds an address no known module holds, and is never removed or moved, so an index stays valid for the sampler's
    /// life; a module that was unloaded and replaced at its addresses keeps its entry, and the new one gets its own.
    pub fn modules(&self) -> &[Module] {
        self.inner.modules()
    }
}

/// The modules loaded in this process now, in the loader's order, each with its debug id. Empty on a platform without a
/// sampler.
pub fn modules() -> Vec<Module> {
    imp::located_modules().into_iter().map(|located| located.module).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether `module` is this test executable, by file name (the loader may spell the folder differently).
    #[cfg(any(all(windows, target_arch = "x86_64"), all(target_os = "linux", target_pointer_width = "64")))]
    fn is_this_executable(module: &Module) -> bool {
        let exe = std::env::current_exe().unwrap();
        let name = |path: &std::path::Path| path.file_name().map(|name| name.to_string_lossy().to_lowercase());
        name(&module.path).is_some() && name(&module.path) == name(&exe)
    }

    #[cfg(any(all(windows, target_arch = "x86_64"), all(target_os = "linux", target_pointer_width = "64")))]
    #[test]
    fn the_modules_include_this_executable() {
        let listed = modules();
        let exe = listed.iter().find(|module| is_this_executable(module)).expect("this executable is listed");
        assert!(exe.size > 0, "{exe:?}");
        if let Some(id) = &exe.debug_id {
            assert!(id.chars().all(|c| c.is_ascii_hexdigit()), "{exe:?}");
        }
        // The test build has debug information, so its PDB is named in the image (Windows).
        #[cfg(windows)]
        {
            let id = exe.debug_id.as_ref().expect("the test executable names its PDB");
            assert!(id.len() >= 33, "{id}");
            assert!(listed.iter().any(|module| module.path.to_string_lossy().to_lowercase().ends_with("ntdll.dll")));
        }
    }

    /// Spins until `stop` is set: a function of this executable, where a sample of its thread finds it.
    #[cfg(any(all(windows, target_arch = "x86_64"), all(target_os = "linux", target_pointer_width = "64")))]
    #[inline(never)]
    fn spin_until(stop: &std::sync::atomic::AtomicBool) {
        let mut turns = 0u64;
        while !stop.load(std::sync::atomic::Ordering::Relaxed) {
            turns = std::hint::black_box(turns.wrapping_add(1));
        }
    }

    /// Calls itself `depth` times, then spins until `stop` is set: `depth + 1` frames of this executable above
    /// [`spin_until`]'s. Returns `depth`. The check on what the call below returned comes after the call, which keeps
    /// the call from being a tail call, and a tail call has no frame of its own.
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[inline(never)]
    fn nest_then_spin(depth: usize, stop: &std::sync::atomic::AtomicBool) -> usize {
        if depth == 0 {
            spin_until(stop);
        } else {
            let below = nest_then_spin(std::hint::black_box(depth - 1), stop);
            assert_eq!(below, depth - 1, "the call below returns the depth it was given");
        }
        depth
    }

    /// Runs `work` on a thread of its own, named `pg-sampled`, and samples that thread 20 times while it runs. The
    /// sampler and the samples that succeeded (at least one). `work` must return once its flag is set.
    #[cfg(any(all(windows, target_arch = "x86_64"), all(target_os = "linux", target_pointer_width = "64")))]
    fn sample_while(work: impl FnOnce(&std::sync::atomic::AtomicBool) + Send + 'static) -> (Sampler, Vec<Stack>) {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let stop = Arc::new(AtomicBool::new(false));
        let (sent, received) = std::sync::mpsc::channel();
        let worker = {
            let stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("pg-sampled".to_string())
                .spawn(move || {
                    sent.send(crate::process::current_thread_id()).unwrap();
                    work(&stop);
                })
                .unwrap()
        };
        let tid = received.recv().unwrap();
        let mut sampler = Sampler::new().unwrap();
        assert!(sampler.threads().contains(&tid), "the sampled thread {tid} is listed");
        let mut stacks = Vec::new();
        for _ in 0..20 {
            match sampler.sample(tid) {
                Ok(stack) => stacks.push(stack),
                // A thread caught growing its stack is not copied; another sample is taken.
                Err(e) => eprintln!("a sample failed: {e}"),
            }
        }
        stop.store(true, Ordering::Relaxed);
        worker.join().unwrap();
        assert!(!stacks.is_empty(), "no sample succeeded");
        (sampler, stacks)
    }

    // The frame-pointer walk climbs a whole chain of calls in this executable. CI's Linux job and the container build with
    // `-C force-frame-pointers=yes` (tools/test_ci_files.py checks both), so a walk that stops inside the chain is a frame
    // without a frame pointer, or a walk that lost one.
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn a_linux_sample_climbs_a_whole_chain_of_calls() {
        const DEPTH: usize = 12;
        let (sampler, stacks) = sample_while(|stop| assert_eq!(nest_then_spin(DEPTH, stop), DEPTH));
        let module_of = |frame: &Frame| sampler.modules().get(pg_model::num::index(frame.module));
        let leading = |stack: &Stack| {
            stack.frames.iter().take_while(|frame| module_of(frame).is_some_and(is_this_executable)).count()
        };
        // spin_until's frame, then the chain's DEPTH + 1, then the thread's closure.
        let deepest = stacks.iter().map(leading).max().unwrap_or(0);
        assert!(deepest >= DEPTH + 2, "the deepest walk has {deepest} frames of this executable: {stacks:?}");
    }

    // Another thread of this process, spinning in this executable, is sampled there; on Windows its stack is unwound
    // down to the thread's start in ntdll.
    #[cfg(any(all(windows, target_arch = "x86_64"), all(target_os = "linux", target_pointer_width = "64")))]
    #[test]
    fn another_thread_of_this_process_is_sampled_where_it_spins() {
        let (sampler, stacks) = sample_while(spin_until);
        let module_of = |frame: &Frame| sampler.modules().get(pg_model::num::index(frame.module));
        for stack in &stacks {
            assert!(!stack.frames.is_empty() && stack.frames.len() <= MAX_FRAMES, "{stack:?}");
        }
        let in_executable = stacks
            .iter()
            .filter(|stack| stack.frames.first().and_then(module_of).is_some_and(is_this_executable))
            .count();
        assert!(in_executable > 0, "no sample was in this executable: {stacks:?}");
        #[cfg(windows)]
        {
            let reaches_start = stacks.iter().any(|stack| {
                stack.frames.len() >= 3
                    && stack
                        .frames
                        .last()
                        .and_then(module_of)
                        .is_some_and(|module| module.path.to_string_lossy().to_lowercase().ends_with("ntdll.dll"))
            });
            assert!(reaches_start, "no stack was unwound to the thread's start: {stacks:?}");
        }
    }

    #[cfg(any(all(windows, target_arch = "x86_64"), all(target_os = "linux", target_pointer_width = "64")))]
    #[test]
    fn the_calling_thread_is_not_sampled() {
        let mut sampler = Sampler::attach(std::process::id()).unwrap();
        let error = sampler.sample(crate::process::current_thread_id()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn another_process_is_not_sampled_on_linux() {
        let error = Sampler::attach(1).err().expect("no sampler of another process on Linux");
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }

    // The helper for the next test: sleeps in a process of its own, to be sampled from outside. It does nothing unless
    // the test below runs it.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn sleeper_helper() {
        if std::env::var_os("PG_PLATFORM_SAMPLER_SLEEPER").is_none() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_secs(30));
    }

    // Another process (this test executable, running the sleeper) is sampled through dbghelp: its threads are listed,
    // and a sample reaches the system's thread start in ntdll.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn another_process_is_sampled_through_dbghelp() {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};
        let exe = std::env::current_exe().unwrap();
        let mut child = Command::new(exe)
            .args(["--exact", "sampler::tests::sleeper_helper", "--nocapture", "--test-threads=1"])
            .env("PG_PLATFORM_SAMPLER_SLEEPER", "1")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut found = None;
        while found.is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(200));
            let Ok(mut sampler) = Sampler::attach(child.id()) else {
                continue;
            };
            for tid in sampler.threads() {
                let Ok(stack) = sampler.sample(tid) else {
                    continue;
                };
                let in_ntdll = stack.frames.iter().any(|frame| {
                    sampler
                        .modules()
                        .get(pg_model::num::index(frame.module))
                        .is_some_and(|module| module.path.to_string_lossy().to_lowercase().ends_with("ntdll.dll"))
                });
                if stack.frames.len() >= 2 && in_ntdll {
                    found = Some(stack);
                    break;
                }
            }
        }
        child.kill().expect("the test kills the child it started");
        let status = child.wait().expect("the test reaps the child it killed");
        assert!(!status.success(), "a killed child does not exit successfully: {status}");
        let stack = found.expect("a thread of the other process was sampled down to ntdll");
        assert!(stack.frames.len() <= MAX_FRAMES);
    }
}
