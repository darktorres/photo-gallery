//! Windows on x86-64: this process's threads through a copy of the suspended thread's stack and the system's unwinder,
//! another process's through dbghelp's stack walk (the parent module says how each works and what it costs the thread).

#![expect(
    unsafe_code,
    reason = "FFI: thread suspension and contexts, the x64 unwinder, dbghelp's stack walk, the module list, memory reads"
)]

use super::debug_id;
use super::stack::{Located, MAX_FRAMES, Module, ModuleTable, Stack};
use pg_model::bytes::ByteUnits;
use std::ffi::{OsString, c_void};
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HMODULE};
use windows_sys::Win32::System::Diagnostics::Debug::{
    ADDRESS64, AddrModeFlat, CONTEXT, CONTEXT_CONTROL_AMD64, CONTEXT_FULL_AMD64, CONTEXT_INTEGER_AMD64,
    GetThreadContext, IMAGE_RUNTIME_FUNCTION_ENTRY, ReadProcessMemory, RtlLookupFunctionEntry, RtlVirtualUnwind,
    STACKFRAME_EX, SYM_STKWALK_DEFAULT, SYMOPT_DEFERRED_LOADS, SYMOPT_FAIL_CRITICAL_ERRORS, SYMOPT_IGNORE_NT_SYMPATH,
    SYMOPT_NO_PROMPTS, StackWalkEx, SymCleanup, SymFunctionTableAccess64, SymGetModuleBase64, SymInitializeW,
    SymSetOptions, UNW_FLAG_NHANDLER,
};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery,
};
use windows_sys::Win32::System::ProcessStatus::{
    EnumProcessModulesEx, GetModuleFileNameExW, GetModuleInformation, LIST_MODULES_ALL, MODULEINFO,
};
use windows_sys::Win32::System::SystemInformation::IMAGE_FILE_MACHINE_AMD64;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenThread, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ, ResumeThread,
    SuspendThread, THREAD_GET_CONTEXT, THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME,
};

/// The words kept past a stack copy's end. The unwinder may read a little past the copied top while it unwinds the
/// outermost frame; those reads land in this buffer rather than in memory that may not be mapped.
const SLACK_WORDS: usize = 64 * usize::KIB / 8;

/// The suspensions tried for one sample when the stack outgrows the copy buffer between one and the next.
const COPY_TRIES: usize = 4;

/// The rights a sample needs over a thread.
const THREAD_RIGHTS: u32 = THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION;

/// A sampler of this process's threads or of another process's.
pub(super) enum Inner {
    /// This process's threads.
    Local(Local),
    /// Another process's threads.
    Remote(Remote),
}

impl Inner {
    /// A sampler of this process's threads, with the modules loaded now.
    pub(super) fn new() -> Inner {
        Inner::Local(Local::new())
    }

    /// A sampler of process `pid`'s threads; this process's own id gives [`Inner::new`]'s.
    pub(super) fn attach(pid: u32) -> io::Result<Inner> {
        if pid == std::process::id() {
            return Ok(Self::new());
        }
        Remote::attach(pid).map(Inner::Remote)
    }

    /// The sampled process's thread ids now, from one system process listing.
    pub(super) fn threads(&self) -> Vec<u64> {
        let pid = match self {
            Inner::Local(_) => std::process::id(),
            Inner::Remote(remote) => remote.pid,
        };
        crate::process::thread_stats_of(pid).into_iter().map(|thread| thread.tid).collect()
    }

    /// One sample of thread `tid`.
    pub(super) fn sample(&mut self, tid: u64) -> io::Result<Stack> {
        let tid = u32::try_from(tid)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a Windows thread id fits in 32 bits"))?;
        match self {
            Inner::Local(local) => local.sample(tid),
            Inner::Remote(remote) => remote.sample(tid),
        }
    }

    /// The modules the samples' frames index.
    pub(super) fn modules(&self) -> &[Module] {
        match self {
            Inner::Local(local) => local.table.modules(),
            Inner::Remote(remote) => remote.table.modules(),
        }
    }
}

/// This process's modules now.
pub(super) fn located_modules() -> Vec<Located> {
    located_modules_of(current_process())
}

/// This process's pseudo-handle.
fn current_process() -> HANDLE {
    // SAFETY: GetCurrentProcess reads no memory and returns a pseudo-handle that needs no closing.
    unsafe { GetCurrentProcess() }
}

/// A handle opened here, closed when it drops.
struct Owned(HANDLE);

impl Owned {
    /// Takes the handle an open call returned; a null one is that call's error.
    fn new(handle: HANDLE) -> io::Result<Owned> {
        if handle.is_null() { Err(io::Error::last_os_error()) } else { Ok(Owned(handle)) }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is this value's own, closed once.
        if unsafe { CloseHandle(self.0) } == 0 {
            crate::diag::failure("close_handle", &io::Error::last_os_error().to_string());
        }
    }
}

/// A thread held suspended, resumed when this drops, whatever way the scope is left. Resuming allocates nothing and takes
/// no lock, so the drop is safe at any point of a hold.
struct Suspended<'a>(&'a Owned);

impl<'a> Suspended<'a> {
    /// Suspends `thread` (opened with `THREAD_SUSPEND_RESUME`). Suspension is asynchronous: the next `GetThreadContext`
    /// waits until the thread has stopped.
    fn new(thread: &'a Owned) -> io::Result<Suspended<'a>> {
        // SAFETY: the handle is open with THREAD_SUSPEND_RESUME.
        if unsafe { SuspendThread(thread.0) } == u32::MAX {
            return Err(io::Error::last_os_error());
        }
        Ok(Suspended(thread))
    }
}

impl Drop for Suspended<'_> {
    fn drop(&mut self) {
        // SAFETY: the thread was suspended once by this value; this resumes it once.
        if unsafe { ResumeThread(self.0.0) } == u32::MAX {
            crate::diag::failure("resume_thread", &io::Error::last_os_error().to_string());
        }
    }
}

/// A thread context, aligned to 16 bytes as `GetThreadContext` requires (the SDK's declaration does not say so).
#[repr(C, align(16))]
struct Context(CONTEXT);

impl Context {
    /// A zeroed context on the heap (it is over a kilobyte).
    fn boxed() -> Box<Context> {
        Box::new(Context(CONTEXT::default()))
    }
}

/// What one hold of the thread gave.
enum Held {
    /// The stack was copied: its stack pointer, and the bytes copied from it.
    Copied {
        /// The thread's stack pointer when it was held.
        sp: u64,
        /// The bytes copied, from `sp` up to the top of its committed stack.
        length: usize,
    },
    /// The stack is longer than the copy buffer: the bytes it needs. The thread was resumed without a copy.
    Grow(usize),
    /// The stack could not be read at this moment, and why.
    Unreadable(&'static str),
    /// A call failed.
    Failed(io::Error),
}

/// The sampler of this process's threads: the module table, and the buffers a sample reuses.
pub(super) struct Local {
    /// The modules the frames index.
    table: ModuleTable,
    /// The copy of the sampled thread's stack, in 8-byte words: as large as the largest committed stack copied so far,
    /// plus `SLACK_WORDS`.
    copy: Vec<u64>,
    /// The sampled thread's registers, unwound in place frame by frame.
    context: Box<Context>,
    /// The walk's addresses, innermost first; never more than `MAX_FRAMES`, its capacity.
    addresses: Vec<u64>,
}

impl Local {
    /// A sampler with the modules loaded now and empty buffers.
    fn new() -> Local {
        let mut table = ModuleTable::default();
        table.merge(located_modules());
        Local { table, copy: Vec::new(), context: Context::boxed(), addresses: Vec::with_capacity(MAX_FRAMES) }
    }

    /// One sample of thread `tid`: copy its stack while it is held, then unwind the copy.
    fn sample(&mut self, tid: u32) -> io::Result<Stack> {
        if u64::from(tid) == crate::process::current_thread_id() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "a thread does not sample itself"));
        }
        // SAFETY: OpenThread reads no memory; the handle is closed by Owned.
        let thread = Owned::new(unsafe { OpenThread(THREAD_RIGHTS, 0, tid) })?;
        let (sp, length) = self.copy_stack(&thread)?;
        drop(thread);
        self.unwind(sp, length);
        let frames = self.table.resolve(&self.addresses, located_modules);
        Ok(Stack { frames })
    }

    /// Copies the thread's registers and stack, growing the buffer (while the thread runs) and holding the thread again
    /// when its stack is longer than the buffer. The stack pointer and the bytes copied.
    fn copy_stack(&mut self, thread: &Owned) -> io::Result<(u64, usize)> {
        for _ in 0..COPY_TRIES {
            match self.hold_and_copy(thread) {
                Held::Copied { sp, length } => return Ok((sp, length)),
                Held::Grow(length) => {
                    // A zeroed vector is fresh pages from the system: the part a stack never reaches is never touched.
                    self.copy = vec![0; length.div_ceil(8).saturating_add(SLACK_WORDS)];
                }
                Held::Unreadable(why) => return Err(io::Error::other(why)),
                Held::Failed(error) => return Err(error),
            }
        }
        Err(io::Error::other("the thread's stack kept outgrowing the copy buffer"))
    }

    /// Holds the thread for as long as it takes to read its registers and copy its stack, from its stack pointer to the top
    /// of the committed region that holds it, into the buffer.
    ///
    /// While the thread is held nothing here allocates, takes a lock or logs: the held thread may own the heap's lock or
    /// the loader's. The calls made are system calls (`GetThreadContext`, `VirtualQuery`, `ReadProcessMemory`), the
    /// errors are OS error codes (which allocate nothing), and the buffer is only written, never grown.
    fn hold_and_copy(&mut self, thread: &Owned) -> Held {
        let held = match Suspended::new(thread) {
            Ok(held) => held,
            Err(error) => return Held::Failed(error),
        };
        let context = &mut self.context.0;
        context.ContextFlags = CONTEXT_CONTROL_AMD64 | CONTEXT_INTEGER_AMD64;
        // SAFETY: the context is 16-byte aligned, as the call requires, and its flags say which registers to fill; the
        // handle is open with THREAD_GET_CONTEXT.
        if unsafe { GetThreadContext(thread.0, context) } == 0 {
            let error = io::Error::last_os_error();
            drop(held);
            return Held::Failed(error);
        }
        let sp = context.Rsp;
        if !sp.is_multiple_of(8) {
            drop(held);
            return Held::Unreadable("the thread's stack pointer is not 8-byte aligned");
        }
        let Some(length) = committed_top(sp).and_then(|top| top.checked_sub(sp)).and_then(|n| usize::try_from(n).ok())
        else {
            drop(held);
            return Held::Unreadable(
                "the thread's stack pointer is not in readable committed memory (growing its stack?)",
            );
        };
        if length > self.copy.len().saturating_mul(8) {
            drop(held);
            return Held::Grow(length);
        }
        // SAFETY: a byte view of the buffer's own initialised words, as long as the buffer; it ends before the buffer is
        // used again as words.
        let bytes = unsafe { std::slice::from_raw_parts_mut(self.copy.as_mut_ptr().cast::<u8>(), self.copy.len() * 8) };
        let copied = bytes.get_mut(..length).is_some_and(|into| read_memory(current_process(), sp, into));
        let error = (!copied).then(io::Error::last_os_error);
        drop(held);
        match error {
            None => Held::Copied { sp, length },
            Some(error) => Held::Failed(error),
        }
    }

    /// Unwinds the copied stack into `addresses`. The registers, and every word of the copy, that pointed into the original
    /// stack (`sp` up to `sp + length`) are moved to point at the same place in the copy, so the saved frame pointers and
    /// the stack addresses the unwinder follows lead into the copy. Then the system's unwinder walks it frame by frame
    /// (a function with no unwind data is a leaf, whose return address is at the stack pointer), while the stack pointer
    /// stays in the copy and moves up.
    fn unwind(&mut self, sp: u64, length: usize) {
        let Local { copy, context, addresses, .. } = self;
        addresses.clear();
        let low = pg_model::num::count_u64(copy.as_ptr().addr());
        let length = pg_model::num::count_u64(length);
        let (Some(high), Some(top)) = (low.checked_add(length), sp.checked_add(length)) else {
            return;
        };
        let moved = |value: u64| if (sp..top).contains(&value) { value - sp + low } else { value };
        let words = usize::try_from(length / 8).unwrap_or(0);
        for word in copy.iter_mut().take(words) {
            *word = moved(*word);
        }
        let context = &mut context.0;
        for register in [
            &mut context.Rax,
            &mut context.Rcx,
            &mut context.Rdx,
            &mut context.Rbx,
            &mut context.Rsp,
            &mut context.Rbp,
            &mut context.Rsi,
            &mut context.Rdi,
            &mut context.R8,
            &mut context.R9,
            &mut context.R10,
            &mut context.R11,
            &mut context.R12,
            &mut context.R13,
            &mut context.R14,
            &mut context.R15,
        ] {
            *register = moved(*register);
        }
        // The lowest stack pointer the next frame may have: each caller's frame is above its callee's return address.
        let mut floor = low;
        loop {
            let (pc, sp) = (context.Rip, context.Rsp);
            if pc == 0 {
                break;
            }
            addresses.push(pc);
            if addresses.len() >= MAX_FRAMES || sp < floor || sp >= high {
                break;
            }
            let mut image_base = 0u64;
            // SAFETY: looks up the unwind data of an address in this process; it writes only `image_base`, and the history
            // table may be null.
            let entry = unsafe { RtlLookupFunctionEntry(pc, &mut image_base, std::ptr::null_mut()) };
            if entry.is_null() {
                let Some(&back) = word_index(low, sp).and_then(|index| copy.get(index)) else {
                    break;
                };
                context.Rip = back;
                context.Rsp = sp + 8;
            } else {
                if !frame_register_in_copy(entry, image_base, context, low, high) {
                    break;
                }
                let mut handler_data = std::ptr::null_mut();
                let mut establisher = 0u64;
                // SAFETY: the entry is the lookup's for `pc` in the image at `image_base`; the context's stack registers
                // point into the copy (the frame register was checked to), so the unwinder reads only the copy, the
                // image's unwind data and its code; the nonvolatile-register pointers may be null.
                // UNW_FLAG_NHANDLER: no handler routine is run here, so the pointer the call returns has no use.
                let handler = unsafe {
                    RtlVirtualUnwind(
                        UNW_FLAG_NHANDLER,
                        image_base,
                        pc,
                        entry,
                        context,
                        &mut handler_data,
                        &mut establisher,
                        std::ptr::null_mut(),
                    )
                };
                // With UNW_FLAG_NHANDLER no handler is searched for, so none is returned. A handler here means the
                // unwind did not follow the flag, and the walk stops at it as it does at any frame it cannot read.
                if handler.is_some() {
                    break;
                }
            }
            floor = sp + 8;
        }
    }
}

/// The index in the copy of the word at address `at`, when it is word-aligned and not below the copy's start `low`.
fn word_index(low: u64, at: u64) -> Option<usize> {
    let offset = at.checked_sub(low)?;
    if offset.is_multiple_of(8) { usize::try_from(offset / 8).ok() } else { None }
}

/// Whether the frame register that `entry`'s function uses, if it uses one (and that of each function its unwind data
/// chains to), points into the copy (`low` to `high`). The unwinder finds such a function's frame through that register,
/// so a value outside the copy (a function caught in its prologue before it sets the register, or a frame read wrong)
/// would have it read memory outside the copy; the walk stops there instead.
fn frame_register_in_copy(
    entry: *const IMAGE_RUNTIME_FUNCTION_ENTRY,
    image_base: u64,
    context: &CONTEXT,
    low: u64,
    high: u64,
) -> bool {
    /// `UNW_FLAG_CHAININFO`, in the unwind info's flags.
    const CHAINED: u8 = 4;
    /// The most links followed: an entry's own info, its chained ones and any indirection.
    const MOST_LINKS: usize = 32;
    let me = current_process();
    // SAFETY: the lookup returned a valid entry of a function table; both of the union's fields are the unwind data's RVA.
    let mut unwind = unsafe { (*entry).Anonymous.UnwindData };
    for _ in 0..MOST_LINKS {
        // An odd value names another function entry, whose unwind data is the one to read.
        if unwind & 1 != 0 {
            let mut function = [0u8; 12];
            if !read_memory(me, image_base.wrapping_add(u64::from(unwind & !1)), &mut function) {
                return false;
            }
            let [.., a, b, c, d] = function;
            unwind = u32::from_le_bytes([a, b, c, d]);
            continue;
        }
        let info = image_base.wrapping_add(u64::from(unwind));
        let mut header = [0u8; 4];
        if !read_memory(me, info, &mut header) {
            return false;
        }
        let [version_and_flags, _prologue, codes, frame] = header;
        let register = frame & 0x0f;
        if register != 0 && !register_value(context, register).is_some_and(|value| (low..high).contains(&value)) {
            return false;
        }
        if (version_and_flags >> 3) & CHAINED == 0 {
            return true;
        }
        // The chained function entry follows the unwind codes (two bytes each, their count padded to an even one).
        let codes = u64::from(codes).next_multiple_of(2);
        let mut chained = [0u8; 12];
        if !read_memory(me, info.wrapping_add(4 + 2 * codes), &mut chained) {
            return false;
        }
        let [.., a, b, c, d] = chained;
        unwind = u32::from_le_bytes([a, b, c, d]);
    }
    false
}

/// The value of integer register `number` as the unwind data numbers them (0 is RAX, 4 RSP, 5 RBP, 15 R15).
fn register_value(context: &CONTEXT, number: u8) -> Option<u64> {
    Some(match number {
        0 => context.Rax,
        1 => context.Rcx,
        2 => context.Rdx,
        3 => context.Rbx,
        4 => context.Rsp,
        5 => context.Rbp,
        6 => context.Rsi,
        7 => context.Rdi,
        8 => context.R8,
        9 => context.R9,
        10 => context.R10,
        11 => context.R11,
        12 => context.R12,
        13 => context.R13,
        14 => context.R14,
        15 => context.R15,
        _ => return None,
    })
}

/// The end of the committed, readable memory region that holds `sp`: the top of the thread's stack, since a stack's
/// committed pages are one region up to its base. `None` when `sp` is in a guard page (the thread is growing its stack:
/// reading the page from another thread would take its guard away), in uncommitted memory or in memory with no access.
/// `VirtualQuery` is a system call: it allocates nothing and takes no lock of this process.
fn committed_top(sp: u64) -> Option<u64> {
    let address = usize::try_from(sp).ok()?;
    let mut info = MEMORY_BASIC_INFORMATION::default();
    // SAFETY: VirtualQuery writes at most the size it is given into `info`; the address is looked up, not read.
    let written = unsafe {
        VirtualQuery(std::ptr::without_provenance(address), &mut info, std::mem::size_of::<MEMORY_BASIC_INFORMATION>())
    };
    if written == 0 || info.State != MEM_COMMIT || info.Protect & (PAGE_GUARD | PAGE_NOACCESS) != 0 {
        return None;
    }
    u64::try_from(info.BaseAddress.addr().checked_add(info.RegionSize)?).ok()
}

/// Reads `into.len()` bytes of `process`'s memory at `address` into `into`; whether all of them were read.
/// `ReadProcessMemory` is a system call that reports an unreadable address as an error rather than faulting.
fn read_memory(process: HANDLE, address: u64, into: &mut [u8]) -> bool {
    let Ok(address) = usize::try_from(address) else {
        return false;
    };
    let mut read = 0usize;
    // The address is only handed to the kernel, never dereferenced here.
    let from = std::ptr::without_provenance(address);
    // SAFETY: the call writes at most `into.len()` bytes into `into` and the count into `read`; the source is read through
    // the kernel, which fails the call for an address that can't be read.
    let ok = unsafe { ReadProcessMemory(process, from, into.as_mut_ptr().cast(), into.len(), &mut read) } != 0;
    ok && read == into.len()
}

/// dbghelp's lock: its functions must not run on two threads at once, so every call to them here holds it. (Rust's own
/// backtraces hold a lock of their own around dbghelp, which this one does not take: a panic's backtrace printed while a
/// sample is taken could overlap it.)
static DBGHELP: Mutex<()> = Mutex::new(());

/// Takes dbghelp's lock; a poisoned lock is still the lock.
fn dbghelp() -> MutexGuard<'static, ()> {
    DBGHELP.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The sampler of another process's threads: its handle, a dbghelp session on it, and its module table.
pub(super) struct Remote {
    /// The process's id.
    pid: u32,
    /// The process, open for reading its memory and querying it.
    process: Owned,
    /// The modules the frames index.
    table: ModuleTable,
    /// The sampled thread's registers, which the walk updates.
    context: Box<Context>,
}

impl Remote {
    /// Opens process `pid` and begins a dbghelp session on it.
    fn attach(pid: u32) -> io::Result<Remote> {
        // SAFETY: OpenProcess reads no memory; the handle is closed by Owned.
        let process = Owned::new(unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid) })?;
        {
            let _dbghelp = dbghelp();
            let wanted =
                SYMOPT_DEFERRED_LOADS | SYMOPT_FAIL_CRITICAL_ERRORS | SYMOPT_IGNORE_NT_SYMPATH | SYMOPT_NO_PROMPTS;
            // SAFETY: sets dbghelp's options (process-wide): no symbol file is loaded until asked for, since the walk
            // needs only the images' unwind tables, which dbghelp reads from the process; no symbol server named by
            // _NT_SYMBOL_PATH is consulted and no dialog is shown.
            let options = unsafe { SymSetOptions(wanted) };
            // The call returns the options dbghelp holds now. Without the ones the walk relies on (above), a symbol load
            // could prompt or reach a server, so the attach fails instead.
            if options & wanted != wanted {
                return Err(io::Error::other(format!(
                    "dbghelp holds options {options:#x}, not the {wanted:#x} the walk needs"
                )));
            }
            // SAFETY: begins dbghelp's session on the open handle, listing the process's modules; Drop ends it before the
            // handle closes. A null search path is dbghelp's default.
            if unsafe { SymInitializeW(process.0, std::ptr::null(), 1) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        let mut table = ModuleTable::default();
        table.merge(located_modules_of(process.0));
        Ok(Remote { pid, process, table, context: Context::boxed() })
    }

    /// One sample of thread `tid`: hold it, walk its stack with dbghelp, resume it.
    fn sample(&mut self, tid: u32) -> io::Result<Stack> {
        /// The low byte of an inline frame's `InlineFrameContext` (`STACK_FRAME_TYPE_INLINE`).
        const INLINE_FRAME: u32 = 2;
        // SAFETY: OpenThread reads no memory; the handle is closed by Owned.
        let thread = Owned::new(unsafe { OpenThread(THREAD_RIGHTS, 0, tid) })?;
        let mut addresses = Vec::with_capacity(MAX_FRAMES);
        {
            let _dbghelp = dbghelp();
            let held = Suspended::new(&thread)?;
            let context = &mut self.context.0;
            context.ContextFlags = CONTEXT_FULL_AMD64;
            // SAFETY: the context is 16-byte aligned and its flags say which registers to fill; the handle is open with
            // THREAD_GET_CONTEXT.
            if unsafe { GetThreadContext(thread.0, context) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let flat = |offset: u64| ADDRESS64 { Offset: offset, Segment: 0, Mode: AddrModeFlat };
            let mut frame = STACKFRAME_EX {
                AddrPC: flat(context.Rip),
                AddrFrame: flat(context.Rbp),
                AddrStack: flat(context.Rsp),
                StackFrameSize: u32::try_from(std::mem::size_of::<STACKFRAME_EX>()).unwrap_or(0),
                ..STACKFRAME_EX::default()
            };
            // Inline frames are skipped, so the walk is bounded by its calls, not by the frames kept.
            for _ in 0..MAX_FRAMES.saturating_mul(4) {
                // SAFETY: the process and thread handles are open with the rights the walk needs; the frame and the AMD64
                // context are this sampler's own; the callbacks are dbghelp's, for the session `attach` began; dbghelp's
                // lock is held.
                let more = unsafe {
                    StackWalkEx(
                        u32::from(IMAGE_FILE_MACHINE_AMD64),
                        self.process.0,
                        thread.0,
                        &mut frame,
                        std::ptr::from_mut(context).cast::<c_void>(),
                        None,
                        Some(SymFunctionTableAccess64),
                        Some(SymGetModuleBase64),
                        None,
                        SYM_STKWALK_DEFAULT,
                    )
                } != 0;
                if !more || frame.AddrPC.Offset == 0 || addresses.len() >= MAX_FRAMES {
                    break;
                }
                if frame.InlineFrameContext & 0xff != INLINE_FRAME {
                    addresses.push(frame.AddrPC.Offset);
                }
            }
            drop(held);
        }
        let process = self.process.0;
        let frames = self.table.resolve(&addresses, || located_modules_of(process));
        Ok(Stack { frames })
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        let _dbghelp = dbghelp();
        // SAFETY: ends the dbghelp session `attach` began on this handle, which is still open: the fields drop after this.
        if unsafe { SymCleanup(self.process.0) } == 0 {
            crate::diag::failure("sym_cleanup", &io::Error::last_os_error().to_string());
        }
    }
}

/// The modules of `process` now (`EnumProcessModulesEx`, then each module's range, path and PDB id). A module that
/// unloads while it is read is left out; a listing that fails is counted (`sampler_modules_unlisted`) and empty.
fn located_modules_of(process: HANDLE) -> Vec<Located> {
    /// The tries at a module list that grows between the call that sizes it and the one that fills it.
    const TRIES: usize = 8;
    let handle_size = std::mem::size_of::<HMODULE>();
    let mut handles: Vec<HMODULE> = vec![std::ptr::null_mut(); 512];
    let mut listed = None;
    for _ in 0..TRIES {
        let bytes = u32::try_from(handles.len().saturating_mul(handle_size)).unwrap_or(u32::MAX);
        let mut needed = 0u32;
        // SAFETY: the buffer holds `bytes` bytes of module handles for the call to write; `needed` is the u32 it writes
        // the size it needs into.
        if unsafe { EnumProcessModulesEx(process, handles.as_mut_ptr(), bytes, &mut needed, LIST_MODULES_ALL) } == 0 {
            crate::diag::failure(
                "sampler_modules_unlisted",
                &format!("EnumProcessModulesEx: {}", io::Error::last_os_error()),
            );
            return Vec::new();
        }
        let count = usize::try_from(needed).unwrap_or(usize::MAX) / handle_size;
        if count <= handles.len() {
            listed = Some(count);
            break;
        }
        handles.resize(count.saturating_add(64), std::ptr::null_mut());
    }
    let Some(count) = listed else {
        crate::diag::failure("sampler_modules_unlisted", "EnumProcessModulesEx: the list kept growing");
        return Vec::new();
    };
    handles.truncate(count);
    let mut name = vec![0u16; 32_768];
    handles.into_iter().filter_map(|module| located_module(process, module, &mut name)).collect()
}

/// One module of `process`: its range, its path (read into `name`, reused across modules) and its PDB id, read from its
/// headers in the process's memory. `None` when it unloaded since the listing.
fn located_module(process: HANDLE, module: HMODULE, name: &mut [u16]) -> Option<Located> {
    let mut info = MODULEINFO::default();
    let info_size = u32::try_from(std::mem::size_of::<MODULEINFO>()).ok()?;
    // SAFETY: the call writes at most `info_size` bytes into `info`; a module that unloaded since the listing is an error.
    if unsafe { GetModuleInformation(process, module, &mut info, info_size) } == 0 {
        return None;
    }
    let capacity = u32::try_from(name.len()).unwrap_or(u32::MAX);
    // SAFETY: the call writes at most `capacity` UTF-16 units into `name` and returns how many (0 on failure).
    let length = unsafe { GetModuleFileNameExW(process, module, name.as_mut_ptr(), capacity) };
    let path = PathBuf::from(OsString::from_wide(name.get(..usize::try_from(length).ok()?)?));
    let base = pg_model::num::count_u64(info.lpBaseOfDll.addr());
    let size = u64::from(info.SizeOfImage);
    let debug_id = debug_id::pe(&mut |offset: u64, into: &mut [u8]| {
        offset < size && offset.checked_add(base).is_some_and(|at| read_memory(process, at, into))
    });
    let end = base.checked_add(size)?;
    Some(Located { module: Module { path, base, size, debug_id }, start: base, end })
}
