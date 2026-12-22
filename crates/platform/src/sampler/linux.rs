//! Linux on 64-bit processors: this process's threads through a real-time signal whose handler walks the frame-pointer
//! chain (the parent module says how it works and what it needs). Another process is not sampled here.

#![expect(
    unsafe_code,
    reason = "FFI: the sampling signal (sigaction, tgkill), its handler's reads of the registers and the stack, and \
              dl_iterate_phdr"
)]

use super::debug_id;
use super::stack::{Located, MAX_FRAMES, Module, ModuleTable, Stack};
use std::ffi::{CStr, OsStr, c_int, c_void};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// The slot is free: no sample is asked for.
const IDLE: u32 = 0;
/// A sample is asked for: the handler on the target thread may take it.
const ARMED: u32 = 1;
/// The handler is walking the target's stack into the slot.
const WALKING: u32 = 2;
/// The walk is in the slot, for the sampler to read.
const DONE: u32 = 3;

/// How long a sampled thread has to answer the signal before the sample times out.
const ANSWER_WAIT: Duration = Duration::from_secs(1);

/// The one place a sample is asked for and answered: the signal handler can reach only statics, so the frame buffer is
/// one fixed array here, preallocated with the process, and one sample is in flight at a time (`TURN`).
struct Slot {
    /// `IDLE`, `ARMED`, `WALKING` or `DONE`; the handler claims the slot by moving it from `ARMED` to `WALKING`.
    state: AtomicU32,
    /// The thread asked to answer.
    target: AtomicI32,
    /// The frames the walk wrote.
    depth: AtomicUsize,
    /// The walk's addresses, innermost first.
    frames: [AtomicU64; MAX_FRAMES],
}

/// The slot.
static SLOT: Slot = Slot {
    state: AtomicU32::new(IDLE),
    target: AtomicI32::new(0),
    depth: AtomicUsize::new(0),
    frames: [const { AtomicU64::new(0) }; MAX_FRAMES],
};

/// Held while a sample is in flight, so samplers on several threads take turns with the one slot.
static TURN: Mutex<()> = Mutex::new(());

/// A sampler of this process's threads: the signal it sends, the module table, and the walk's addresses.
pub(super) struct Inner {
    /// The sampling signal, whose handler is installed.
    signal: c_int,
    /// The modules the frames index.
    table: ModuleTable,
    /// The last walk's addresses; never more than `MAX_FRAMES`, its capacity.
    addresses: Vec<u64>,
}

impl Inner {
    /// A sampler of this process's threads: the signal's handler is installed (once per process) and the modules listed.
    pub(super) fn new() -> io::Result<Inner> {
        let signal = installed_signal()?;
        let mut table = ModuleTable::default();
        table.merge(located_modules());
        Ok(Inner { signal, table, addresses: Vec::with_capacity(MAX_FRAMES) })
    }

    /// This process's own id gives [`Inner::new`]'s sampler; another process is not sampled on Linux.
    pub(super) fn attach(pid: u32) -> io::Result<Inner> {
        if pid == std::process::id() {
            return Self::new();
        }
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "sampling another process is not built on Linux: it would need ptrace, which Yama's default scope refuses \
             for a process that is not the sampler's child",
        ))
    }

    /// This process's thread ids now, from `/proc/self/task`.
    pub(super) fn threads(&self) -> Vec<u64> {
        let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
            return Vec::new();
        };
        tasks.flatten().filter_map(|task| task.file_name().to_str().and_then(|name| name.parse().ok())).collect()
    }

    /// One sample of thread `tid`: the signal is sent to it, and its handler's walk is read from the slot.
    pub(super) fn sample(&mut self, tid: u64) -> io::Result<Stack> {
        if tid == crate::process::current_thread_id() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "a thread does not sample itself"));
        }
        let target = libc::pid_t::try_from(tid)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a Linux thread id fits in a pid_t"))?;
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        // A handler still walking for a sample that timed out is waited for: its walk is bounded, so it ends unless its
        // thread was stopped mid-walk.
        let free_by = Instant::now() + ANSWER_WAIT;
        while SLOT.state.load(Ordering::Acquire) == WALKING {
            if Instant::now() >= free_by {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "an earlier sample's walk has not finished"));
            }
            std::thread::sleep(Duration::from_micros(50));
        }
        SLOT.depth.store(0, Ordering::Relaxed);
        SLOT.target.store(target, Ordering::Relaxed);
        SLOT.state.store(ARMED, Ordering::Release);
        // SAFETY: tgkill sends the signal to one thread of this process; the signal's handler is installed (`new`).
        let sent = unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), target, self.signal) };
        if sent != 0 {
            let error = io::Error::last_os_error();
            SLOT.state.store(IDLE, Ordering::Release);
            return Err(error);
        }
        let deadline = Instant::now() + ANSWER_WAIT;
        loop {
            match SLOT.state.load(Ordering::Acquire) {
                DONE => break,
                // The thread has not taken the sample: it is withdrawn, unless the handler takes it at this moment.
                ARMED if Instant::now() >= deadline => {
                    if SLOT.state.compare_exchange(ARMED, IDLE, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "the thread did not answer the sampling signal (it may block the signal)",
                        ));
                    }
                }
                // The walk is bounded; one that runs this long had its thread stopped. The slot stays claimed, and the
                // next sample waits for it.
                WALKING if Instant::now() >= deadline + ANSWER_WAIT => {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "the thread's walk did not finish"));
                }
                _ => {}
            }
            std::thread::sleep(Duration::from_micros(50));
        }
        let depth = SLOT.depth.load(Ordering::Relaxed).min(MAX_FRAMES);
        self.addresses.clear();
        self.addresses.extend(SLOT.frames.iter().take(depth).map(|frame| frame.load(Ordering::Relaxed)));
        SLOT.state.store(IDLE, Ordering::Release);
        let frames = self.table.resolve(&self.addresses, located_modules);
        Ok(Stack { frames })
    }

    /// The modules the samples' frames index.
    pub(super) fn modules(&self) -> &[Module] {
        self.table.modules()
    }
}

/// The sampling signal, its handler installed once per process: `SIGRTMIN + 5`, clear of the real-time signals glibc
/// keeps for itself (below `SIGRTMIN`) and of the first few that libraries commonly take. An error when the signal
/// already has a handler that is not this one (`AlreadyExists`), since replacing it would break its owner.
fn installed_signal() -> io::Result<c_int> {
    static INSTALLED: OnceLock<Result<c_int, (io::ErrorKind, String)>> = OnceLock::new();
    INSTALLED
        .get_or_init(|| install().map_err(|error| (error.kind(), error.to_string())))
        .clone()
        .map_err(|(kind, message)| io::Error::new(kind, message))
}

/// Installs the handler of `SIGRTMIN + 5`, when the signal has none (see [`installed_signal`]).
fn install() -> io::Result<c_int> {
    let signal = libc::SIGRTMIN() + 5;
    if signal > libc::SIGRTMAX() {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "the system has too few real-time signals"));
    }
    let mut old = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: with no new action, sigaction only writes the current one into `old`.
    if unsafe { libc::sigaction(signal, std::ptr::null(), old.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so it wrote the whole action (and a zeroed one is a valid action anyway).
    let old = unsafe { old.assume_init() };
    if old.sa_sigaction != libc::SIG_DFL {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "the sampling signal already has a handler"));
    }
    // SAFETY: an all-zero sigaction is a valid one (the default disposition, an empty mask, no flags); it is filled below.
    let mut action = unsafe { std::mem::MaybeUninit::<libc::sigaction>::zeroed().assume_init() };
    action.sa_sigaction = handler_address();
    action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
    // SAFETY: sigemptyset initialises the mask it is given; it fails only for an invalid mask pointer, which this is
    // not.
    if unsafe { libc::sigemptyset(&mut action.sa_mask) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: installs `on_signal`, which is async-signal-safe, for a signal nothing else handles (checked above).
    if unsafe { libc::sigaction(signal, &action, std::ptr::null_mut()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(signal)
}

/// The handler's address, as `sigaction` takes it.
#[expect(clippy::as_conversions, reason = "sigaction takes the handler's address as an integer (sighandler_t)")]
fn handler_address() -> libc::sighandler_t {
    // The signature is checked here, by the binding: the handler is installed with `SA_SIGINFO`, so it takes the three arguments.
    let handler: extern "C" fn(c_int, *mut libc::siginfo_t, *mut c_void) = on_signal;
    handler as *const () as libc::sighandler_t
}

/// The sampling signal's handler, on the thread asked to answer. It claims the slot (`ARMED` to `WALKING`), checks that
/// it is the thread asked, walks the frame-pointer chain into the slot and marks it `DONE`. Async-signal-safe: atomics, a
/// `gettid` and `process_vm_readv` system calls; no allocation, no lock. `errno` is kept for the interrupted code.
extern "C" fn on_signal(_signal: c_int, _info: *mut libc::siginfo_t, context: *mut c_void) {
    // SAFETY: __errno_location gives the calling thread's errno, which is read here and restored at the end.
    let errno = unsafe { *libc::__errno_location() };
    if SLOT.state.compare_exchange(ARMED, WALKING, Ordering::Acquire, Ordering::Relaxed).is_ok() {
        // SAFETY: gettid has no preconditions.
        let me = unsafe { libc::syscall(libc::SYS_gettid) };
        if libc::c_long::from(SLOT.target.load(Ordering::Relaxed)) == me {
            let depth = walk(context);
            SLOT.depth.store(depth, Ordering::Relaxed);
            SLOT.state.store(DONE, Ordering::Release);
        } else {
            // A late signal from a withdrawn sample, on another thread than the one now asked: the slot is given back.
            SLOT.state.store(ARMED, Ordering::Release);
        }
    }
    // SAFETY: as above.
    unsafe { *libc::__errno_location() = errno };
}

/// Walks the interrupted thread's frame-pointer chain into the slot: the interrupted address, then each frame's return
/// address, while the frame pointer is aligned, above the interrupted stack pointer, climbing, and readable. The depth.
fn walk(context: *mut c_void) -> usize {
    let Some((pc, mut fp, sp)) = registers(context) else {
        return 0;
    };
    let Some(first) = SLOT.frames.first() else {
        return 0;
    };
    first.store(pc, Ordering::Relaxed);
    let mut depth = 1;
    while let Some(slot) = SLOT.frames.get(depth) {
        if fp == 0 || !fp.is_multiple_of(8) || fp < sp {
            break;
        }
        // A frame record is the caller's frame pointer, then the return address.
        let Some([next, back]) = read_pair(fp) else {
            break;
        };
        if back == 0 {
            break;
        }
        slot.store(back, Ordering::Relaxed);
        depth += 1;
        if next <= fp {
            break;
        }
        fp = next;
    }
    depth
}

/// The interrupted program counter, frame pointer and stack pointer, from the handler's context.
fn registers(context: *mut c_void) -> Option<(u64, u64, u64)> {
    if context.is_null() {
        return None;
    }
    let context = context.cast::<libc::ucontext_t>();
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: the kernel passes an SA_SIGINFO handler a valid ucontext_t; its registers are copied out.
        let registers = unsafe { (*context).uc_mcontext.gregs };
        let register = |n: c_int| {
            let value = *registers.get(usize::try_from(n).ok()?)?;
            u64::try_from(value).ok()
        };
        Some((register(libc::REG_RIP)?, register(libc::REG_RBP)?, register(libc::REG_RSP)?))
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: as above; x29 is the frame pointer.
        let (pc, fp, sp) = unsafe {
            let machine = &(*context).uc_mcontext;
            (machine.pc, machine.regs.get(29).copied(), machine.sp)
        };
        Some((pc, fp?, sp))
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        // The handler always passes its context; this architecture's registers are not read, so there is no walk.
        debug_assert!(!context.is_null(), "the handler passes its context");
        None
    }
}

/// The two words at `address` of this process's memory, read through `process_vm_readv` so that an address that is not
/// mapped is an error (`EFAULT`) instead of a fault in the handler. `None` when they can't be read.
fn read_pair(address: u64) -> Option<[u64; 2]> {
    let mut pair = [0u64; 2];
    let length = std::mem::size_of_val(&pair);
    let local = libc::iovec { iov_base: pair.as_mut_ptr().cast(), iov_len: length };
    // The address is only handed to the kernel, never dereferenced here.
    let source = std::ptr::without_provenance_mut(usize::try_from(address).ok()?);
    let remote = libc::iovec { iov_base: source, iov_len: length };
    // SAFETY: process_vm_readv copies from this process's memory at `address` into `pair`, both `length` bytes; the
    // kernel checks the source, so an unmapped address fails the call.
    let read = unsafe { libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0) };
    (usize::try_from(read).ok() == Some(length)).then_some(pair)
}

/// This process's loaded objects now (`dl_iterate_phdr`): each one's range, path and build id. The main program, which
/// the loader lists with an empty name, gets the executable's path.
pub(super) fn located_modules() -> Vec<Located> {
    let mut found: Vec<Located> = Vec::new();
    // SAFETY: the callback receives each loaded object's header table, valid during the call, and `found`, which outlives
    // the call and is touched only by the callback while it runs.
    let stopped = unsafe { libc::dl_iterate_phdr(Some(each_object), (&raw mut found).cast()) };
    // The call returns the last non-zero value of the callback, or 0. The callback returns 0 for every object, so the
    // result is 0 whenever the walk ran to its end.
    debug_assert_eq!(stopped, 0, "the callback never stops the walk");
    if let Some(main) = found.iter_mut().find(|located| located.module.path.as_os_str().is_empty())
        && let Ok(exe) = std::fs::read_link("/proc/self/exe")
    {
        main.module.path = exe;
    }
    found
}

/// `dl_iterate_phdr`'s callback: adds the object to the list `data` points to. Never unwinds (nothing in it panics).
unsafe extern "C" fn each_object(info: *mut libc::dl_phdr_info, _size: usize, data: *mut c_void) -> c_int {
    // SAFETY: dl_iterate_phdr passes a valid info for one object, and `data` is the list `located_modules` passed.
    let (info, found) = unsafe { (&*info, &mut *data.cast::<Vec<Located>>()) };
    if let Some(located) = located_object(info) {
        found.push(located);
    }
    0
}

/// One loaded object: its range (its loaded segments), its name and its GNU build id, read from its `PT_NOTE` segments
/// where they lie in a loaded segment.
fn located_object(info: &libc::dl_phdr_info) -> Option<Located> {
    if info.dlpi_phdr.is_null() {
        return None;
    }
    // SAFETY: dlpi_phdr points at dlpi_phnum program headers, valid while the callback runs.
    let headers = unsafe { std::slice::from_raw_parts(info.dlpi_phdr, usize::from(info.dlpi_phnum)) };
    // A 64-bit object's addresses and sizes are u64 (this module is built for 64-bit Linux only).
    let bias = info.dlpi_addr;
    let loads = || headers.iter().filter(|header| header.p_type == libc::PT_LOAD);
    let first = loads().map(|header| header.p_vaddr).min()?;
    let last = loads().map(|header| header.p_vaddr.saturating_add(header.p_memsz)).max()?;
    let mut debug_id = None;
    for note in headers.iter().filter(|header| header.p_type == libc::PT_NOTE) {
        let (from, size) = (note.p_vaddr, note.p_memsz);
        let to = from.saturating_add(size);
        let mapped = loads().any(|load| load.p_vaddr <= from && to <= load.p_vaddr.saturating_add(load.p_memsz));
        let (Some(address), Ok(length)) = (bias.checked_add(from), usize::try_from(size)) else {
            continue;
        };
        let Ok(address) = usize::try_from(address) else {
            continue;
        };
        if !mapped || length == 0 {
            continue;
        }
        // SAFETY: the notes lie inside one of the object's loaded segments (checked above), mapped while the object is
        // loaded, which it stays while the callback runs (the loader's lock is held).
        let notes = unsafe { std::slice::from_raw_parts(std::ptr::with_exposed_provenance::<u8>(address), length) };
        debug_id = debug_id::elf_build_id(notes);
        if debug_id.is_some() {
            break;
        }
    }
    let path = if info.dlpi_name.is_null() {
        PathBuf::new()
    } else {
        // SAFETY: a non-null dlpi_name is a NUL-terminated string, valid while the callback runs; it is copied.
        PathBuf::from(OsStr::from_bytes(unsafe { CStr::from_ptr(info.dlpi_name) }.to_bytes()))
    };
    let start = bias.checked_add(first)?;
    let end = bias.checked_add(last)?;
    Some(Located { module: Module { path, base: bias, size: last, debug_id }, start, end })
}
