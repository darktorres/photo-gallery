//! Child processes, and this process's own figures for the log's watchdog: its CPU time, memory and I/O counters ([`stats`]),
//! and its threads with their creation times and CPU time ([`threads`]). ExifTool, which writes ratings and orientations,
//! runs without a console window and ends with the process that started it: `spawn_background` arranges that (a job object
//! on Windows, a parent-death signal on Linux). The figures are read at the call, and a figure the OS does not report is 0.

use std::io;
use std::process::{Child, Command};

/// Keep a child process from opening a console window (on Windows).
#[cfg(windows)]
pub fn hide_console_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    /// CREATE_NO_WINDOW.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

/// Elsewhere there is no console window to keep from opening.
#[cfg(not(windows))]
pub fn hide_console_window(_cmd: &mut Command) {}

/// Starts `cmd` as a child process that ends when this process does, however it ends: the app quitting runs no
/// destructors, so a stay-open ExifTool would otherwise outlive it.
#[cfg(windows)]
pub fn spawn_background(mut cmd: Command) -> io::Result<Child> {
    let mut child = cmd.spawn()?;
    if let Err(error) = die_with_parent(&child) {
        // Without the job the child would outlive this process, so it is ended here and the start fails. A kill that
        // finds the child already gone is the expected end, so both of these are traces.
        if let Err(kill) = child.kill() {
            tracing::trace!(error = %kill, "process.kill_after_failed_job");
        }
        if let Err(wait) = child.wait() {
            tracing::trace!(error = %wait, "process.wait_after_failed_job");
        }
        return Err(error);
    }
    Ok(child)
}

/// Starts `cmd` as a child that the kernel ends when this process does, however it ends. Linux's parent-death signal is
/// sent when the thread that started the child ends, so the starts are made on one thread that lives as long as the
/// process (`spawner`): a child started on a short-lived thread would be killed when that thread ended.
#[cfg(target_os = "linux")]
pub fn spawn_background(cmd: Command) -> io::Result<Child> {
    use std::sync::mpsc;
    let (reply, result) = mpsc::channel();
    let gone = || io::Error::other("the child spawner thread has ended");
    spawner()?.send((cmd, reply)).map_err(|_| gone())?;
    result.recv().map_err(|_| gone())?
}

/// Elsewhere nothing ends a child with this process. The app's own exit ends a stay-open ExifTool through its `Drop`;
/// after a crash, a stay-open ExifTool keeps running, since it does not end when its pipes close.
#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn spawn_background(mut cmd: Command) -> io::Result<Child> {
    cmd.spawn()
}

/// A start for the spawner thread: the command, and the channel its child (or its error) goes back on.
#[cfg(target_os = "linux")]
type Start = (Command, std::sync::mpsc::Sender<io::Result<Child>>);

/// The queue to the spawner thread, which starts on first use. If the thread can't start, each start is an error.
#[cfg(target_os = "linux")]
fn spawner() -> io::Result<&'static std::sync::mpsc::Sender<Start>> {
    use std::sync::{OnceLock, mpsc};
    static SPAWNER: OnceLock<Result<mpsc::Sender<Start>, String>> = OnceLock::new();
    SPAWNER
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Start>();
            std::thread::Builder::new()
                .name("child spawner".to_string())
                .spawn(move || {
                    for (mut cmd, reply) in rx {
                        // The caller has gone only if its reply can't be sent, and then nothing is left to tell it.
                        if reply.send(spawn_with_parent_death(&mut cmd)).is_err() {
                            tracing::trace!("process.spawn_reply_dropped");
                        }
                    }
                })
                .map(|_| tx)
                .map_err(|e| format!("starting the child spawner thread: {e}"))
        })
        .as_ref()
        .map_err(|e| io::Error::other(e.clone()))
}

/// Starts `cmd` with the parent-death signal set to SIGKILL, on the calling thread.
#[cfg(target_os = "linux")]
#[expect(unsafe_code, reason = "FFI: getpid, and prctl and getppid in the child's pre_exec hook")]
fn spawn_with_parent_death(cmd: &mut Command) -> io::Result<Child> {
    use std::os::unix::process::CommandExt;
    // SAFETY: getpid cannot fail.
    let parent = unsafe { libc::getpid() };
    // prctl takes its option's argument as an unsigned long. A signal number is positive, so unsigned_abs is its value;
    // the conversion is made here, not in the child.
    let sigkill = libc::c_ulong::from(libc::SIGKILL.unsigned_abs());
    // SAFETY: the closure runs in the forked child before exec, where only async-signal-safe calls are allowed. prctl and
    // getppid are, and the closure does not allocate: its error is a raw OS error.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, sigkill) != 0 {
                return Err(io::Error::last_os_error());
            }
            // The parent may have ended between the fork and the signal being set, when the signal could not fire. The
            // child is then already an orphan, so it fails to start rather than run on.
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
    cmd.spawn()
}

/// Put a child process in a job that kills it when this process ends, however it ends. An error when the job can't be
/// made or the child can't be put in it: the child would then outlive this process.
#[cfg(windows)]
#[expect(unsafe_code, reason = "FFI: AssignProcessToJobObject on the job made by kill_on_close_job")]
fn die_with_parent(child: &Child) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
    // The job is made once. Its failure is kept as its message, which every start reports.
    static JOB: OnceLock<Result<usize, String>> = OnceLock::new();
    let job = JOB
        .get_or_init(|| kill_on_close_job().map_err(|error| error.to_string()))
        .as_ref()
        .map_err(|message| io::Error::other(message.clone()))?;
    // The stored address becomes a handle again. A handle is a number the kernel gives, not memory: no provenance.
    let job = std::ptr::without_provenance_mut(*job);
    // SAFETY: the job handle is never closed, and the child's handle is open while `child` lives.
    if unsafe { AssignProcessToJobObject(job, child.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// A job object whose processes all end when its last handle closes, which is when this process ends. The job's handle is
/// returned as an address, and is never closed: the system closes it when the process exits.
#[cfg(windows)]
#[expect(unsafe_code, reason = "FFI: CreateJobObjectW, SetInformationJobObject and CloseHandle")]
fn kill_on_close_job() -> io::Result<usize> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let size = u32::try_from(std::mem::size_of_val(&info)).map_err(io::Error::other)?;
    // SAFETY: null security attributes and name are allowed; `info` is the struct this information class takes, with its
    // size. A job that can't take the limit is closed, since its processes would not end with this one.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        if SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const info).cast(), size) == 0 {
            let error = io::Error::last_os_error();
            CloseHandle(job);
            return Err(error);
        }
        Ok(job.addr())
    }
}

/// This process's own figures, read from the OS at the call. A figure the OS does not report is 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProcessStats {
    /// The CPU time the process's threads have used, user and kernel together, in milliseconds.
    pub cpu_ms: f64,
    /// The memory the process has resident, in bytes: the working set on Windows, the resident pages on Linux.
    pub working_set: u64,
    /// The memory the process has committed to itself, in bytes. Windows reports its private usage; Linux reports
    /// `VmData` (the data segment and the heap), an approximation of it.
    pub private_bytes: u64,
    /// The page faults so far (Windows: all faults; Linux: minor and major faults together).
    pub page_faults: u64,
    /// The bytes read. Windows counts every read's transfer, cached or not; Linux counts the bytes that reached the
    /// storage layer, so a read served from the page cache is not in it.
    pub io_read_bytes: u64,
    /// The bytes written, counted as `io_read_bytes` counts reads.
    pub io_write_bytes: u64,
}

/// A thread of this process, read from the OS at the call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThreadInfo {
    /// The OS's thread id: the value [`current_thread_id`] gives on that thread.
    pub id: u64,
    /// When the thread was created, as Unix epoch milliseconds; 0 where the OS does not report it.
    pub created_ms: u64,
    /// The CPU time the thread has used so far, user and kernel together, in milliseconds.
    pub cpu_ms: f64,
}

/// The figures of this process now: CPU time, memory, page faults and I/O counters (Windows: `GetProcessTimes`,
/// `GetProcessMemoryInfo` with its extended counters, `GetProcessIoCounters`; Linux: `/proc/self/stat`, `/proc/self/status`
/// and `/proc/self/io`). Elsewhere every figure is 0.
#[cfg(windows)]
#[expect(unsafe_code, reason = "FFI: GetProcessTimes, GetProcessMemoryInfo and GetProcessIoCounters on this process")]
pub fn stats() -> ProcessStats {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessIoCounters, GetProcessTimes, IO_COUNTERS,
    };
    // SAFETY: GetCurrentProcess returns the pseudo-handle of this process, which needs no closing and is valid for every call.
    let me = unsafe { GetCurrentProcess() };
    let mut out = ProcessStats::default();
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: GetProcessTimes writes only the four FILETIMEs it is given; the pseudo-handle of this process needs no closing.
    if unsafe { GetProcessTimes(me, &mut created, &mut exited, &mut kernel, &mut user) } != 0 {
        out.cpu_ms = pg_model::num::size(filetime_ticks(kernel).saturating_add(filetime_ticks(user))) / 1e4;
    } else {
        crate::diag::failure(
            "process_figures_unread",
            &format!("GetProcessTimes: {}", std::io::Error::last_os_error()),
        );
    }
    let cb = u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>()).unwrap_or(0);
    let mut memory = PROCESS_MEMORY_COUNTERS_EX { cb, ..Default::default() };
    // SAFETY: GetProcessMemoryInfo writes at most `cb` bytes, and the counters are the extended form of the structure the
    // API takes: the pointer is to the extended one, and `cb` is its size, which is how the API tells the two apart.
    if unsafe { GetProcessMemoryInfo(me, (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(), cb) } != 0 {
        out.working_set = u64::try_from(memory.WorkingSetSize).unwrap_or(0);
        out.private_bytes = u64::try_from(memory.PrivateUsage).unwrap_or(0);
        out.page_faults = u64::from(memory.PageFaultCount);
    } else {
        crate::diag::failure(
            "process_figures_unread",
            &format!("GetProcessMemoryInfo: {}", std::io::Error::last_os_error()),
        );
    }
    let mut io = IO_COUNTERS::default();
    // SAFETY: GetProcessIoCounters writes only the IO_COUNTERS it is given.
    if unsafe { GetProcessIoCounters(me, &mut io) } != 0 {
        out.io_read_bytes = io.ReadTransferCount;
        out.io_write_bytes = io.WriteTransferCount;
    } else {
        crate::diag::failure(
            "process_figures_unread",
            &format!("GetProcessIoCounters: {}", std::io::Error::last_os_error()),
        );
    }
    out
}

/// The figures of this process now, from `/proc/self`. The CPU ticks and the page sizes are the kernel's
/// (`sysconf`); a file that can't be read leaves its figures at 0.
#[cfg(target_os = "linux")]
pub fn stats() -> ProcessStats {
    let mut out = ProcessStats::default();
    let stat = proc_text("/proc/self/stat");
    let fields = stat_fields(&stat);
    // Fields 14 and 15 are utime and stime; 10 and 12 are minflt and majflt; 24 is rss, in pages (see proc(5)).
    let ticks = stat_field(&fields, 14).saturating_add(stat_field(&fields, 15));
    out.cpu_ms = pg_model::num::size(ticks) * 1000.0 / pg_model::num::size(clock_ticks());
    out.page_faults = stat_field(&fields, 10).saturating_add(stat_field(&fields, 12));
    out.working_set = stat_field(&fields, 24).saturating_mul(page_size());
    let status = proc_text("/proc/self/status");
    // VmData is reported in kibibytes.
    out.private_bytes = keyed(&status, "VmData:").saturating_mul(1024);
    let io = proc_text("/proc/self/io");
    out.io_read_bytes = keyed(&io, "read_bytes:");
    out.io_write_bytes = keyed(&io, "write_bytes:");
    out
}

/// A `/proc` file's text, or empty when it can't be read: the figures it gives are then 0, and the failure is counted.
#[cfg(target_os = "linux")]
fn proc_text(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| {
        crate::diag::failure("proc_unreadable", &format!("{path}: {e}"));
        String::new()
    })
}

/// Elsewhere no figure is read: every one is 0.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn stats() -> ProcessStats {
    ProcessStats::default()
}

/// Every thread of this process now, with its creation time and CPU time. On Windows, a Toolhelp snapshot of the system's
/// threads filtered to this process, then `OpenThread` and `GetThreadTimes` for each; a thread that ends between the two
/// steps is left out. On Linux, `/proc/self/task`. Elsewhere the list is empty.
#[cfg(windows)]
#[expect(unsafe_code, reason = "FFI: the Toolhelp thread snapshot, and OpenThread and CloseHandle for each thread")]
pub fn threads() -> Vec<ThreadInfo> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    let owner = std::process::id();
    let mut found = Vec::new();
    // SAFETY: a snapshot of the system's threads (the process id is not used for threads); it is closed below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        crate::diag::failure(
            "process_threads_unlisted",
            &format!("CreateToolhelp32Snapshot: {}", std::io::Error::last_os_error()),
        );
        return found;
    }
    let size = u32::try_from(std::mem::size_of::<THREADENTRY32>()).unwrap_or(0);
    let mut entry = THREADENTRY32 { dwSize: size, ..Default::default() };
    // SAFETY: the snapshot is open, and each call writes only the entry it is given, whose size is set above.
    let mut more = unsafe { Thread32First(snapshot, &mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == owner {
            found.extend(thread_times(entry.th32ThreadID));
        }
        // SAFETY: as for Thread32First.
        more = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
    }
    // SAFETY: the snapshot is this call's own handle, closed once.
    unsafe { CloseHandle(snapshot) };
    found
}

/// One thread's creation time and CPU time, from a handle opened and closed for the call. `None` when the thread has ended.
#[cfg(windows)]
#[expect(unsafe_code, reason = "FFI: OpenThread, GetThreadTimes and CloseHandle for one thread")]
fn thread_times(tid: u32) -> Option<ThreadInfo> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::Threading::{GetThreadTimes, OpenThread, THREAD_QUERY_LIMITED_INFORMATION};
    // SAFETY: OpenThread reads no memory; the handle it returns is closed below. A thread that has ended gives a null handle.
    let handle = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, tid) };
    if handle.is_null() {
        return None;
    }
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: GetThreadTimes writes only the four FILETIMEs it is given; the handle is open for the call.
    let ok = unsafe { GetThreadTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) } != 0;
    // SAFETY: the handle is this call's own, closed once.
    unsafe { CloseHandle(handle) };
    ok.then(|| ThreadInfo {
        id: u64::from(tid),
        created_ms: filetime_epoch_ms(created),
        cpu_ms: pg_model::num::size(filetime_ticks(kernel).saturating_add(filetime_ticks(user))) / 1e4,
    })
}

/// A FILETIME as its count of 100 ns ticks.
#[cfg(windows)]
fn filetime_ticks(t: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

/// A FILETIME (counted from 1601) as Unix epoch milliseconds; 0 for a time before 1970.
#[cfg(windows)]
fn filetime_epoch_ms(t: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    /// The milliseconds from 1601-01-01 to 1970-01-01.
    const EPOCH_OFFSET_MS: u64 = 11_644_473_600_000;
    (filetime_ticks(t) / 10_000).saturating_sub(EPOCH_OFFSET_MS)
}

/// Every thread of this process now (see the Windows version). Elsewhere the list is empty.
#[cfg(target_os = "linux")]
pub fn threads() -> Vec<ThreadInfo> {
    let tasks = match std::fs::read_dir("/proc/self/task") {
        Ok(tasks) => tasks,
        Err(e) => {
            crate::diag::failure("proc_unreadable", &format!("/proc/self/task: {e}"));
            return Vec::new();
        }
    };
    let hz = clock_ticks();
    // The boot time in whole seconds since the epoch; a thread's start is counted in ticks from it. 0 when /proc/stat has none.
    let boot_secs = keyed(&proc_text("/proc/stat"), "btime");
    tasks
        .filter_map(|task| match task {
            Ok(task) => Some(task),
            Err(e) => {
                tracing::trace!(error = %e, "process.task_unlisted");
                None
            }
        })
        .filter_map(|task| {
            let id = task.file_name().to_str()?.parse::<u64>().ok()?;
            let stat = match std::fs::read_to_string(task.path().join("stat")) {
                Ok(stat) => stat,
                Err(e) => {
                    // A thread that ended since the listing has no stat: it is left out, as a thread that ends is.
                    tracing::trace!(id, error = %e, "process.thread_gone");
                    return None;
                }
            };
            let fields = stat_fields(&stat);
            if fields.is_empty() {
                return None;
            }
            let ticks = stat_field(&fields, 14).saturating_add(stat_field(&fields, 15));
            let started = stat_field(&fields, 22);
            let created_ms = if boot_secs == 0 {
                0
            } else {
                boot_secs.saturating_mul(1000).saturating_add(started.saturating_mul(1000) / hz)
            };
            Some(ThreadInfo { id, created_ms, cpu_ms: pg_model::num::size(ticks) * 1000.0 / pg_model::num::size(hz) })
        })
        .collect()
}

/// Elsewhere the list is empty: no thread is read.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn threads() -> Vec<ThreadInfo> {
    Vec::new()
}

/// The name of thread `id` of this process, when it has one. On Windows, `GetThreadDescription` (which the caller uses for
/// the few threads it names in a snapshot, not every thread). On Linux, the thread's `comm`, which the kernel keeps to 15
/// bytes. Elsewhere `None`.
#[cfg(windows)]
#[expect(unsafe_code, reason = "FFI: OpenThread, GetThreadDescription, LocalFree and CloseHandle")]
pub fn thread_name(id: u64) -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::System::Threading::{GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION};
    let tid = u32::try_from(id).ok()?;
    // SAFETY: OpenThread reads no memory; the handle is closed below.
    let handle = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, tid) };
    if handle.is_null() {
        return None;
    }
    let mut name: windows_sys::core::PWSTR = std::ptr::null_mut();
    // SAFETY: GetThreadDescription writes the pointer it is given, to a string the system allocates and LocalFree releases
    // below; the handle is open for the call.
    let hr = unsafe { GetThreadDescription(handle, &mut name) };
    // SAFETY: the handle is this call's own, closed once.
    unsafe { CloseHandle(handle) };
    if hr < 0 || name.is_null() {
        return None;
    }
    // SAFETY: a successful call leaves a NUL-terminated string, valid until LocalFree; the length is found by reading to the NUL.
    let text = unsafe {
        let mut len = 0;
        while *name.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(name, len))
    };
    // SAFETY: the buffer came from GetThreadDescription and is freed once, here.
    unsafe { LocalFree(name.cast()) };
    Some(text)
}

/// The name of thread `id` of this process, from its `comm` (the kernel keeps 15 bytes of it). `None` when the thread has
/// ended.
#[cfg(target_os = "linux")]
pub fn thread_name(id: u64) -> Option<String> {
    let name = std::fs::read_to_string(format!("/proc/self/task/{id}/comm")).ok()?;
    Some(name.trim_end_matches('\n').to_string())
}

/// Elsewhere no name is read.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn thread_name(_id: u64) -> Option<String> {
    None
}

/// The OS's id of the calling thread: `GetCurrentThreadId` on Windows, `gettid` on Linux (the id `threads()` lists). Elsewhere
/// there is no OS id read here, so this is a hash of Rust's thread id: unique within the process and stable for the
/// thread's life, but not the OS's number, and so not matched by `threads()` (which is empty there).
#[cfg(windows)]
#[expect(unsafe_code, reason = "FFI: GetCurrentThreadId")]
pub fn current_thread_id() -> u64 {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    // SAFETY: GetCurrentThreadId reads no memory and cannot fail.
    u64::from(unsafe { GetCurrentThreadId() })
}

/// See the Windows version: the kernel's thread id.
#[cfg(target_os = "linux")]
#[expect(unsafe_code, reason = "FFI: libc's gettid")]
pub fn current_thread_id() -> u64 {
    // SAFETY: gettid reads no memory and cannot fail.
    let tid = unsafe { libc::gettid() };
    u64::try_from(tid).unwrap_or(0)
}

/// See the Windows version: a hash of Rust's thread id, since no OS id is read on this platform.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn current_thread_id() -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    std::thread::current().id().hash(&mut hasher);
    hasher.finish()
}

/// The fields of a `/proc/<pid>/stat` line after the command name. The name is in parentheses and may hold spaces or
/// parentheses, so the line is split at its last `)`; field 3 (the state) is then the first. Empty when the line has no `)`.
#[cfg(target_os = "linux")]
fn stat_fields(text: &str) -> Vec<&str> {
    text.rsplit_once(')').map_or_else(Vec::new, |(_, rest)| rest.split_whitespace().collect())
}

/// Field `n` of a `stat` line, numbered as proc(5) numbers them (1 for the pid), as a number; 0 when it is missing.
#[cfg(target_os = "linux")]
fn stat_field(fields: &[&str], n: usize) -> u64 {
    fields.get(n.saturating_sub(3)).and_then(|field| field.parse::<u64>().ok()).unwrap_or(0)
}

/// The first number after `key` on the `key: value` line of a `/proc` file, or 0 when there is none.
#[cfg(target_os = "linux")]
fn keyed(text: &str, key: &str) -> u64 {
    text.lines()
        .find_map(|line| line.strip_prefix(key))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|number| number.parse::<u64>().ok())
        .unwrap_or(0)
}

/// The kernel's clock ticks per second, which `/proc` counts CPU time and start times in (100 when `sysconf` fails).
#[cfg(target_os = "linux")]
fn clock_ticks() -> u64 {
    sysconf_or(libc::_SC_CLK_TCK, 100)
}

/// The size of a memory page in bytes (4096 when `sysconf` fails).
#[cfg(target_os = "linux")]
fn page_size() -> u64 {
    sysconf_or(libc::_SC_PAGESIZE, 4096)
}

/// `sysconf(name)` as a positive number, or `fallback` when the call fails or reports none.
#[cfg(target_os = "linux")]
#[expect(unsafe_code, reason = "FFI: libc's sysconf, which reads the system's configuration")]
fn sysconf_or(name: libc::c_int, fallback: u64) -> u64 {
    // SAFETY: sysconf reads the system's configuration and writes no memory of ours.
    let value = unsafe { libc::sysconf(name) };
    u64::try_from(value).ok().filter(|&value| value > 0).unwrap_or(fallback)
}

#[cfg(test)]
mod figures_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_process_has_cpu_time_and_a_working_set() {
        let figures = stats();
        assert!(figures.cpu_ms >= 0.0, "{figures:?}");
        assert!(figures.working_set > 0, "a running test process has resident pages: {figures:?}");
    }

    // A named thread that spins for 50 ms is listed with CPU time; it is kept alive until the listing is taken.
    #[test]
    fn a_named_thread_that_spins_shows_cpu_time_in_the_listing() {
        let (spun, spun_done) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::Builder::new()
            .name("pg-spin".to_string())
            .spawn(move || {
                let start = std::time::Instant::now();
                while start.elapsed() < Duration::from_millis(50) {
                    std::hint::black_box(start);
                }
                let _ = spun.send(current_thread_id());
                let _ = released.recv();
            })
            .unwrap();
        let worker_id = spun_done.recv().unwrap();
        let listed = threads();
        let _ = release.send(());
        worker.join().unwrap();
        let seen = listed.iter().find(|thread| thread.id == worker_id).expect("the spinning thread is listed");
        assert!(seen.cpu_ms > 0.0, "{seen:?}");
        assert!(stats().working_set > 0);
    }

    #[test]
    fn the_threads_list_the_calling_thread_and_a_named_one() {
        assert_ne!(current_thread_id(), 0);
        let listed = threads();
        assert!(!listed.is_empty(), "no thread of this process is listed");
        let me = current_thread_id();
        assert!(listed.iter().any(|thread| thread.id == me), "the calling thread {me} is not listed: {listed:?}");

        // A named thread, kept alive while the listing is taken, is listed with its CPU time and creation time.
        let name = "pg-figures";
        let (sent, received) = std::sync::mpsc::channel();
        let worker = std::thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                let _ = sent.send(current_thread_id());
                std::thread::sleep(Duration::from_millis(500));
            })
            .unwrap();
        let worker_id = received.recv().unwrap();
        let seen = threads()
            .into_iter()
            .find(|thread| thread.id == worker_id)
            .expect("the named thread is listed while it runs");
        assert!(seen.cpu_ms >= 0.0);
        // Creation times are Unix milliseconds after 2017, or 0 where the OS does not say.
        assert!(seen.created_ms == 0 || seen.created_ms > 1_500_000_000_000, "{seen:?}");
        if let Some(found) = thread_name(worker_id) {
            assert_eq!(found, name);
        }
        worker.join().unwrap();
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    /// `sleep` for `secs` seconds, with no input or output of its own.
    fn sleeper(secs: u32) -> Command {
        let mut cmd = Command::new("sleep");
        cmd.arg(secs.to_string()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        cmd
    }

    /// Whether `pid` is still a process that runs or waits. A zombie (ended, not yet reaped) is not.
    fn alive(pid: u32) -> bool {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            // The state is the first field after the command name, which is in parentheses and may hold spaces.
            Ok(stat) => !stat.rsplit(')').next().unwrap_or_default().trim_start().starts_with('Z'),
            Err(_) => false,
        }
    }

    #[test]
    fn a_child_outlives_the_thread_that_started_it() {
        let mut child = std::thread::spawn(|| spawn_background(sleeper(30))).join().unwrap().unwrap();
        // The thread has ended; the child has not.
        std::thread::sleep(Duration::from_millis(200));
        assert!(alive(child.id()), "the child ended with the thread that started it");
        child.kill().unwrap();
        child.wait().unwrap();
    }

    // The helper for the next test: starts a child and exits at once, without running destructors. It does nothing
    // unless the test below runs it in a process of its own.
    #[test]
    #[expect(clippy::exit, reason = "the helper must end without running destructors, which is what it tests")]
    fn spawn_helper() {
        if std::env::var_os("PG_PLATFORM_SPAWN_HELPER").is_none() {
            return;
        }
        let child = spawn_background(sleeper(60)).unwrap();
        println!("pid={}", child.id());
        std::process::exit(0);
    }

    #[test]
    fn a_child_ends_with_the_process_that_started_it() {
        let exe = std::env::current_exe().unwrap();
        let out = std::process::Command::new(exe)
            .args(["--exact", "process::tests::spawn_helper", "--nocapture"])
            .env("PG_PLATFORM_SPAWN_HELPER", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        let pid: u32 = stdout
            .lines()
            .find_map(|line| line.strip_prefix("pid="))
            .and_then(|pid| pid.trim().parse().ok())
            .expect("the helper prints its child's pid");
        // The helper has exited; its child must end with it, within a few seconds. This wait keeps its own loop, not
        // `pg_testkit::wait_until`: pg-testkit depends on pg-platform, so this crate's tests cannot reach it.
        let deadline = Instant::now() + Duration::from_secs(5);
        while alive(pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        let outlived = alive(pid);
        if outlived {
            let _ = std::process::Command::new("kill").args(["-KILL", &pid.to_string()]).status();
        }
        assert!(!outlived, "the child {pid} outlived the process that started it");
    }
}
