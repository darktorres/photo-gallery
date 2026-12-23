//! Child processes, and this process's own figures for the log's watchdog: its CPU time, memory and I/O counters ([`stats`]),
//! its threads with their creation times and CPU time ([`threads`]), every thread's CPU time, state, wait reason and context
//! switches in one call per watchdog tick ([`thread_stats`]), and the calling thread's precise CPU time for the steps that
//! time their own CPU ([`current_thread_cpu_ns`]). ExifTool, which writes ratings and orientations, runs without a console
//! window and ends with the process that started it: `spawn_background` arranges that (a job object on Windows, a
//! parent-death signal on Linux). The figures are read at the call, and a figure the OS does not report is 0.

use std::ffi::OsStr;
use std::io;
use std::process::{Child, Command, Stdio};

/// Starts `cmd` as a child process that does not open a console window (on Windows).
#[cfg(windows)]
pub fn spawn_hidden(cmd: &mut Command) -> io::Result<Child> {
    use std::os::windows::process::CommandExt;
    /// CREATE_NO_WINDOW.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW).spawn()
}

/// Starts `cmd` as a child process. Elsewhere there is no console window to keep from opening.
#[cfg(not(windows))]
pub fn spawn_hidden(cmd: &mut Command) -> io::Result<Child> {
    cmd.spawn()
}

/// Starts `program` with `args` as a child process that ends when this process does, however it ends: the app quitting
/// runs no destructors, so a stay-open ExifTool would otherwise outlive it. Its stdin, stdout and stderr are pipes, for
/// the caller to take. It has no console window on Windows.
#[cfg(windows)]
pub fn spawn_background(program: &OsStr, args: &[&str]) -> io::Result<Child> {
    let mut child = spawn_hidden(
        Command::new(program).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()),
    )?;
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

/// Starts `program` with `args` as a child that the kernel ends when this process does, however it ends. Its stdin,
/// stdout and stderr are pipes, for the caller to take. Linux's parent-death signal is sent when the thread that
/// started the child ends, so the starts are made on one thread that lives as long as the process (`spawner`): a child
/// started on a short-lived thread would be killed when that thread ended.
#[cfg(target_os = "linux")]
pub fn spawn_background(program: &OsStr, args: &[&str]) -> io::Result<Child> {
    let (reply, result) = std::sync::mpsc::channel();
    let gone = || io::Error::other("the child spawner thread has ended");
    let args = args.iter().map(|arg| (*arg).to_owned()).collect();
    spawner()?.send(Start { program: program.to_owned(), args, reply }).map_err(|_| gone())?;
    result.recv().map_err(|_| gone())?
}

/// Elsewhere nothing ends a child with this process. The app's own exit ends a stay-open ExifTool through its `Drop`;
/// after a crash, a stay-open ExifTool keeps running, since it does not end when its pipes close. The child's stdin,
/// stdout and stderr are pipes, for the caller to take.
#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn spawn_background(program: &OsStr, args: &[&str]) -> io::Result<Child> {
    Command::new(program).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
}

/// A start for the spawner thread. It is plain data: the thread builds the command, and runs no code of the caller's,
/// whose panic would end it and every later start with it.
#[cfg(target_os = "linux")]
struct Start {
    program: std::ffi::OsString,
    args: Vec<String>,
    /// Where the child, or the error of its start, goes back.
    reply: std::sync::mpsc::Sender<io::Result<Child>>,
}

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
                    for Start { program, args, reply } in rx {
                        let started = spawn_with_parent_death(
                            Command::new(program)
                                .args(args)
                                .stdin(Stdio::piped())
                                .stdout(Stdio::piped())
                                .stderr(Stdio::piped()),
                        );
                        // The caller has gone only if its reply can't be sent, and then nothing is left to tell it.
                        if reply.send(started).is_err() {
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
    let cmd = unsafe {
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
        })
    };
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
            if CloseHandle(job) == 0 {
                crate::diag::failure("close_job", &io::Error::last_os_error().to_string());
            }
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
    /// storage layer, so a read served from the page cache is not in it. The same figure as `io.read_bytes`, kept for the
    /// callers that read it by this name.
    pub io_read_bytes: u64,
    /// The bytes written, counted as `io_read_bytes` counts reads. The same figure as `io.write_bytes`.
    pub io_write_bytes: u64,
    /// Every I/O counter the OS keeps for the process: reads, writes and the other operations, in bytes and in calls.
    pub io: IoCounters,
}

/// A process's I/O counters since it started, read at the call. A counter the OS does not keep is 0.
///
/// Windows (`GetProcessIoCounters`) counts every call through the I/O manager, cached or not. "Other" is every operation
/// that is neither a read nor a write: directory listings, metadata queries and device controls among them, so a scan that
/// spends its time listing folders shows as other operations, not reads. Linux (`/proc/self/io`) counts bytes that reached
/// the storage layer (`read_bytes`, `write_bytes`) and read and write system calls (`syscr`, `syscw`); it keeps no "other"
/// counters, so those are 0 there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IoCounters {
    /// The bytes read.
    pub read_bytes: u64,
    /// The bytes written.
    pub write_bytes: u64,
    /// The bytes moved by operations that are neither reads nor writes (Windows only).
    pub other_bytes: u64,
    /// The read operations (Windows) or read system calls (Linux).
    pub read_ops: u64,
    /// The write operations (Windows) or write system calls (Linux).
    pub write_ops: u64,
    /// The operations that are neither reads nor writes: directory listings, queries, device controls (Windows only).
    pub other_ops: u64,
}

/// One thread's figures from the OS, as [`thread_stats`] reads them for every thread at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThreadStat {
    /// The OS's thread id: the value [`current_thread_id`] gives on that thread.
    pub tid: u64,
    /// The CPU time the thread has spent in user mode, in nanoseconds. Windows and Linux both count it in scheduler ticks
    /// (15.625 ms on Windows by default, 1/`CLK_TCK` s on Linux), so it moves in those steps; a step's own CPU time is
    /// [`current_thread_cpu_ns`].
    pub user_ns: u64,
    /// The CPU time the thread has spent in the kernel, in nanoseconds, counted as `user_ns` is.
    pub kernel_ns: u64,
    /// What the thread waits on, when its state is `"waiting"`: on Windows the kernel's wait reason in snake case
    /// (`"user_request"`, `"wr_queue"`, `"wr_alert_by_thread_id"`, `"page_in"`, `"delay_execution"` and the others of
    /// `KWAIT_REASON`); on Linux `"sleeping"` (an interruptible sleep), `"disk_sleep"` (uninterruptible, mostly I/O) or
    /// `"idle"`. `None` for a thread that is not waiting.
    pub wait_reason: Option<&'static str>,
    /// The times the thread has been switched onto a processor (Windows), or its voluntary and involuntary context
    /// switches together (Linux).
    pub context_switches: u64,
    /// The thread's scheduling state: `"running"`, `"ready"` (runnable, waiting for a processor; Windows only, Linux shows
    /// it as running), `"waiting"`, `"standby"`, `"transition"`, `"initialized"`, `"terminated"`, `"stopped"`, `"zombie"`,
    /// or `"unknown"`.
    pub state: &'static str,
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
        out.io = IoCounters {
            read_bytes: io.ReadTransferCount,
            write_bytes: io.WriteTransferCount,
            other_bytes: io.OtherTransferCount,
            read_ops: io.ReadOperationCount,
            write_ops: io.WriteOperationCount,
            other_ops: io.OtherOperationCount,
        };
        out.io_read_bytes = out.io.read_bytes;
        out.io_write_bytes = out.io.write_bytes;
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
    use pg_model::bytes::ByteUnits;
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
    out.private_bytes = keyed(&status, "VmData:").saturating_mul(u64::KIB);
    let io = proc_text("/proc/self/io");
    out.io = IoCounters {
        read_bytes: keyed(&io, "read_bytes:"),
        write_bytes: keyed(&io, "write_bytes:"),
        other_bytes: 0,
        read_ops: keyed(&io, "syscr:"),
        write_ops: keyed(&io, "syscw:"),
        other_ops: 0,
    };
    out.io_read_bytes = out.io.read_bytes;
    out.io_write_bytes = out.io.write_bytes;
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
    if unsafe { CloseHandle(snapshot) } == 0 {
        crate::diag::failure("close_snapshot", &io::Error::last_os_error().to_string());
    }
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
    if unsafe { CloseHandle(handle) } == 0 {
        crate::diag::failure("close_thread", &io::Error::last_os_error().to_string());
    }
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
    if unsafe { CloseHandle(handle) } == 0 {
        crate::diag::failure("close_thread", &io::Error::last_os_error().to_string());
    }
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
    if !unsafe { LocalFree(name.cast()) }.is_null() {
        crate::diag::failure("local_free", &io::Error::last_os_error().to_string());
    }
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

/// Every thread of this process now, with its CPU time, state, wait reason and context switches: the watchdog's one read
/// of the OS per tick. On Windows one `NtQuerySystemInformation(SystemProcessInformation)` call, which reports every
/// process of the system with its threads, filtered to this one; no handle is opened per thread, so a thread that ends
/// during the call is simply absent. On Linux `/proc/self/task/<tid>/stat` and `status` per thread. Elsewhere the list is
/// empty. A failure is counted (`process_threads_unlisted`) and gives an empty list.
#[cfg(windows)]
pub fn thread_stats() -> Vec<ThreadStat> {
    thread_stats_of(std::process::id())
}

/// The threads of process `pid`, from one `NtQuerySystemInformation(SystemProcessInformation)` call (see
/// [`thread_stats`]); the stack sampler lists another process's threads with it.
///
/// The call writes a record per process of the system, each followed by a record per thread. The buffer it writes into is
/// kept per calling thread and reused, so a tick does not allocate it again; it grows when the system has more processes
/// and threads than it holds (by what the call says it needs, plus an eighth for the threads that start before the next
/// call), so its size follows the system's thread count, not anything the app stores.
///
/// The records' fields that the SDK leaves unnamed are read by their NT names (stable since NT 4): in
/// `SYSTEM_THREAD_INFORMATION`, `Reserved1` is `KernelTime`, `UserTime` and `CreateTime` (100 ns units), and `Reserved3` is
/// `ContextSwitches`.
#[cfg(windows)]
#[expect(unsafe_code, reason = "FFI: NtQuerySystemInformation, and the reads of the records it writes into the buffer")]
pub(crate) fn thread_stats_of(pid: u32) -> Vec<ThreadStat> {
    use std::cell::RefCell;
    use windows_sys::Win32::System::WindowsProgramming::{SYSTEM_PROCESS_INFORMATION, SYSTEM_THREAD_INFORMATION};

    thread_local! {
        /// The buffer the system's process records are written into, in 8-byte words for the records' alignment.
        static RECORDS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    }
    RECORDS.with(|records| {
        // The buffer is borrowed only here, and nothing in the call reenters it; a failed borrow lists nothing.
        let Ok(mut records) = records.try_borrow_mut() else {
            return Vec::new();
        };
        let Some(filled) = query_processes(&mut records) else {
            return Vec::new();
        };
        let Ok(pid) = usize::try_from(pid) else {
            return Vec::new();
        };
        let base = records.as_ptr().cast::<u8>();
        let process_size = std::mem::size_of::<SYSTEM_PROCESS_INFORMATION>();
        let thread_size = std::mem::size_of::<SYSTEM_THREAD_INFORMATION>();
        let mut at = 0usize;
        loop {
            if at.checked_add(process_size).is_none_or(|end| end > filled) {
                return Vec::new();
            }
            // SAFETY: the record lies within the part of the buffer the call filled (checked above); it is copied out
            // unaligned, so its offset need not be a multiple of its alignment.
            let process = unsafe { base.add(at).cast::<SYSTEM_PROCESS_INFORMATION>().read_unaligned() };
            if process.UniqueProcessId.addr() == pid {
                let count = usize::try_from(process.NumberOfThreads).unwrap_or(0);
                let mut found = Vec::with_capacity(count);
                let first = at + process_size;
                for n in 0..count {
                    let Some(start) = n.checked_mul(thread_size).and_then(|offset| offset.checked_add(first)) else {
                        break;
                    };
                    if start.checked_add(thread_size).is_none_or(|end| end > filled) {
                        break;
                    }
                    // SAFETY: the thread record lies within the filled part of the buffer (checked above), after its
                    // process's record; it is copied out unaligned.
                    let thread = unsafe { base.add(start).cast::<SYSTEM_THREAD_INFORMATION>().read_unaligned() };
                    found.push(windows_thread_stat(&thread));
                }
                return found;
            }
            if process.NextEntryOffset == 0 {
                return Vec::new();
            }
            let Some(next) = usize::try_from(process.NextEntryOffset).ok().and_then(|step| at.checked_add(step)) else {
                return Vec::new();
            };
            at = next;
        }
    })
}

/// Fills `records` with the system's process and thread records, growing it until they fit; the bytes filled, or `None`
/// (counted) when the call fails for another reason than the size. A few tries cover the system starting threads between
/// the call that reports the size and the one that fills it.
#[cfg(windows)]
#[expect(unsafe_code, reason = "FFI: NtQuerySystemInformation into the buffer")]
fn query_processes(records: &mut Vec<u64>) -> Option<usize> {
    use pg_model::bytes::ByteUnits;
    use windows_sys::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
    use windows_sys::Win32::Foundation::{STATUS_BUFFER_TOO_SMALL, STATUS_INFO_LENGTH_MISMATCH};
    /// The first size tried: room for a few hundred processes, so a first call usually fills at once.
    const FIRST_BYTES: usize = 512 * usize::KIB;
    /// The tries before the call is counted as failed.
    const TRIES: usize = 8;
    if records.is_empty() {
        records.resize(FIRST_BYTES / 8, 0);
    }
    for _ in 0..TRIES {
        let bytes = records.len().saturating_mul(8);
        let length = u32::try_from(bytes).unwrap_or(u32::MAX);
        let mut needed = 0u32;
        // SAFETY: the buffer is `length` bytes (at most its size) of 8-byte-aligned memory that the call may write; `needed`
        // is the u32 it writes the size it needs into.
        let status = unsafe {
            NtQuerySystemInformation(SystemProcessInformation, records.as_mut_ptr().cast(), length, &mut needed)
        };
        if status >= 0 {
            return usize::try_from(length).ok();
        }
        if status != STATUS_INFO_LENGTH_MISMATCH && status != STATUS_BUFFER_TOO_SMALL {
            let detail = format!("NtQuerySystemInformation: status {status:#010x}");
            crate::diag::failure("process_threads_unlisted", &detail);
            return None;
        }
        // What it needs now (or more than it had, when it does not say), plus an eighth for threads that start meanwhile.
        let want = usize::try_from(needed).unwrap_or(0).max(bytes.saturating_add(1));
        let want = want.saturating_add(want / 8);
        records.resize(want.div_ceil(8), 0);
    }
    let detail = "NtQuerySystemInformation: the records kept outgrowing the buffer";
    crate::diag::failure("process_threads_unlisted", detail);
    None
}

/// One thread's figures from its `SYSTEM_THREAD_INFORMATION` record (see [`thread_stats_of`] for the fields' NT names).
#[cfg(windows)]
fn windows_thread_stat(
    thread: &windows_sys::Win32::System::WindowsProgramming::SYSTEM_THREAD_INFORMATION,
) -> ThreadStat {
    /// `KTHREAD_STATE`'s `Waiting`.
    const WAITING: u32 = 5;
    let [kernel, user, _created] = thread.Reserved1;
    // 100 ns units; a negative time (never reported) reads as 0.
    let nanos = |ticks: i64| u64::try_from(ticks).unwrap_or(0).saturating_mul(100);
    ThreadStat {
        tid: pg_model::num::count_u64(thread.ClientId.UniqueThread.addr()),
        user_ns: nanos(user),
        kernel_ns: nanos(kernel),
        wait_reason: (thread.ThreadState == WAITING).then(|| windows_wait_reason(thread.WaitReason)),
        context_switches: u64::from(thread.Reserved3),
        state: windows_thread_state(thread.ThreadState),
    }
}

/// A `KTHREAD_STATE` value's name.
#[cfg(windows)]
fn windows_thread_state(state: u32) -> &'static str {
    match state {
        0 => "initialized",
        1 => "ready",
        2 => "running",
        3 => "standby",
        4 => "terminated",
        5 => "waiting",
        6 => "transition",
        7 => "deferred_ready",
        8 => "gate_wait",
        9 => "waiting_for_process_in_swap",
        _ => "unknown",
    }
}

/// A `KWAIT_REASON` value's name: the kernel's name in snake case (`WrQueue` is `"wr_queue"`). The reasons a user-mode
/// thread of this app shows most: `"user_request"` (a wait on an object: an event, a mutex, a handle), `"wr_queue"` (an
/// I/O completion port or a worker queue), `"wr_alert_by_thread_id"` (a `WaitOnAddress`, so std's locks, condvars and
/// parks), `"delay_execution"` (a sleep), `"executive"` and `"page_in"` (a page fault, often a memory-mapped read).
#[cfg(windows)]
fn windows_wait_reason(reason: u32) -> &'static str {
    match reason {
        0 => "executive",
        1 => "free_page",
        2 => "page_in",
        3 => "pool_allocation",
        4 => "delay_execution",
        5 => "suspended",
        6 => "user_request",
        7 => "wr_executive",
        8 => "wr_free_page",
        9 => "wr_page_in",
        10 => "wr_pool_allocation",
        11 => "wr_delay_execution",
        12 => "wr_suspended",
        13 => "wr_user_request",
        14 => "wr_spare0",
        15 => "wr_queue",
        16 => "wr_lpc_receive",
        17 => "wr_lpc_reply",
        18 => "wr_virtual_memory",
        19 => "wr_page_out",
        20 => "wr_rendezvous",
        21 => "wr_keyed_event",
        22 => "wr_terminated",
        23 => "wr_process_in_swap",
        24 => "wr_cpu_rate_control",
        25 => "wr_callout_stack",
        26 => "wr_kernel",
        27 => "wr_resource",
        28 => "wr_push_lock",
        29 => "wr_mutex",
        30 => "wr_quantum_end",
        31 => "wr_dispatch_int",
        32 => "wr_preempted",
        33 => "wr_yield_execution",
        34 => "wr_fast_mutex",
        35 => "wr_guarded_mutex",
        36 => "wr_rundown",
        37 => "wr_alert_by_thread_id",
        38 => "wr_deferred_preempt",
        39 => "wr_physical_fault",
        40 => "wr_io_ring",
        41 => "wr_mdl_cache",
        42 => "wr_rcu",
        _ => "other",
    }
}

/// Every thread of this process now (see the Windows version), from `/proc/self/task`: each thread's `stat` gives its
/// state and its user and kernel ticks, its `status` its voluntary and involuntary context switches. One text buffer is
/// reused for every file of the call. A thread that ends while it is read is left out.
#[cfg(target_os = "linux")]
pub fn thread_stats() -> Vec<ThreadStat> {
    use std::io::Read;
    let tasks = match std::fs::read_dir("/proc/self/task") {
        Ok(tasks) => tasks,
        Err(e) => {
            crate::diag::failure("process_threads_unlisted", &format!("/proc/self/task: {e}"));
            return Vec::new();
        }
    };
    let hz = clock_ticks();
    let nanos = |ticks: u64| u64::try_from(u128::from(ticks) * 1_000_000_000 / u128::from(hz)).unwrap_or(u64::MAX);
    let mut text = String::new();
    // Reads a file into the reused buffer; false when it can't (the thread has ended).
    let read = |path: &std::path::Path, text: &mut String| -> bool {
        text.clear();
        std::fs::File::open(path).and_then(|mut file| file.read_to_string(text)).is_ok()
    };
    let mut found = Vec::new();
    for task in tasks.flatten() {
        let Some(tid) = task.file_name().to_str().and_then(|name| name.parse::<u64>().ok()) else {
            continue;
        };
        if !read(&task.path().join("stat"), &mut text) {
            continue;
        }
        let fields = stat_fields(&text);
        // Field 3 is the state letter; 14 and 15 are utime and stime, in clock ticks (see proc(5)).
        let letter = fields.first().and_then(|state| state.chars().next()).unwrap_or('?');
        let (user, kernel) = (stat_field(&fields, 14), stat_field(&fields, 15));
        let switches = if read(&task.path().join("status"), &mut text) {
            keyed(&text, "voluntary_ctxt_switches:").saturating_add(keyed(&text, "nonvoluntary_ctxt_switches:"))
        } else {
            0
        };
        let (state, wait_reason) = linux_thread_state(letter);
        found.push(ThreadStat {
            tid,
            user_ns: nanos(user),
            kernel_ns: nanos(kernel),
            wait_reason,
            context_switches: switches,
            state,
        });
    }
    found
}

/// A `/proc` state letter as a state and, for a waiting thread, its reason.
#[cfg(target_os = "linux")]
fn linux_thread_state(letter: char) -> (&'static str, Option<&'static str>) {
    match letter {
        'R' => ("running", None),
        'S' => ("waiting", Some("sleeping")),
        'D' => ("waiting", Some("disk_sleep")),
        'I' => ("waiting", Some("idle")),
        'T' | 't' => ("stopped", None),
        'Z' => ("zombie", None),
        'X' | 'x' => ("terminated", None),
        'P' => ("parked", None),
        'W' => ("waking", None),
        _ => ("unknown", None),
    }
}

/// Elsewhere no thread is read: the list is empty.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn thread_stats() -> Vec<ThreadStat> {
    Vec::new()
}

/// The calling thread's CPU time so far, user and kernel together, in nanoseconds, precise enough to time one step (a
/// folder, a batch) rather than counted in scheduler ticks; `None` when the OS gives none. Linux reads
/// `clock_gettime(CLOCK_THREAD_CPUTIME_ID)`.
///
/// Windows has no per-thread CPU clock in time units finer than its 15.625 ms tick, so this reads
/// `QueryThreadCycleTime`, the processor cycles the thread has run (the time-stamp counter, which the kernel accumulates
/// per thread at each switch), and converts them with the counter's rate. The rate is measured once per process, on the
/// first call: the time-stamp counter is read on both sides of the performance counter (`Instant`), twice, 10 ms apart,
/// so that first call spins for 10 ms. Each end is uncertain by about the performance counter's 100 ns tick plus the
/// width of the read pair, so the rate, and so every converted time, is off by about 3 parts in 100,000 (30 µs per CPU
/// second). The conversion assumes an invariant time-stamp counter (constant rate whatever the core's frequency), which
/// every x86-64 processor of the last fifteen years has; on an older one the times are off by the ratio of the core's
/// frequency to its rate at the first call. On Windows on another processor than x86-64 the time is `GetThreadTimes`',
/// in ticks.
#[cfg(all(windows, target_arch = "x86_64"))]
#[expect(unsafe_code, reason = "FFI: QueryThreadCycleTime on the calling thread")]
pub fn current_thread_cpu_ns() -> Option<u64> {
    use windows_sys::Win32::System::Threading::GetCurrentThread;
    use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;
    let hz = cycle_clock::hz()?;
    let mut cycles = 0u64;
    // SAFETY: GetCurrentThread's pseudo-handle names the calling thread; the call writes only `cycles`.
    if unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) } == 0 {
        return None;
    }
    Some(cycle_clock::nanos(cycles, hz))
}

/// See the x86-64 version: here the calling thread's `GetThreadTimes`, in 100 ns units that move in scheduler ticks.
#[cfg(all(windows, not(target_arch = "x86_64")))]
#[expect(unsafe_code, reason = "FFI: GetThreadTimes on the calling thread")]
pub fn current_thread_cpu_ns() -> Option<u64> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: GetCurrentThread's pseudo-handle names the calling thread; the call writes only the four FILETIMEs.
    if unsafe { GetThreadTimes(GetCurrentThread(), &mut created, &mut exited, &mut kernel, &mut user) } == 0 {
        return None;
    }
    filetime_ticks(kernel).checked_add(filetime_ticks(user))?.checked_mul(100)
}

/// See the Windows version: the calling thread's CPU clock, `CLOCK_THREAD_CPUTIME_ID`.
#[cfg(target_os = "linux")]
#[expect(unsafe_code, reason = "FFI: clock_gettime on the calling thread's CPU clock")]
pub fn current_thread_cpu_ns() -> Option<u64> {
    let mut now = std::mem::MaybeUninit::<libc::timespec>::uninit();
    // SAFETY: clock_gettime writes the timespec it is given when it succeeds, and only then is it read.
    if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, now.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: the call succeeded, so it wrote the whole timespec.
    let now = unsafe { now.assume_init() };
    let seconds = u64::try_from(now.tv_sec).ok()?;
    let nanos = u64::try_from(now.tv_nsec).ok()?;
    seconds.checked_mul(1_000_000_000)?.checked_add(nanos)
}

/// Elsewhere no thread CPU time is read.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn current_thread_cpu_ns() -> Option<u64> {
    None
}

/// The time-stamp counter's rate, measured once, for [`current_thread_cpu_ns`]'s conversion of cycles to time.
#[cfg(all(windows, target_arch = "x86_64"))]
mod cycle_clock {
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    /// How long the measurement spins between its two readings.
    const SPAN: Duration = Duration::from_millis(10);
    /// The widest read pair kept, in counter cycles (about 5 µs at 4 GHz): a wider one had the thread interrupted between
    /// its reads, so its midpoint is not when the performance counter was read, and it is taken again.
    const WIDEST_PAIR: u64 = 20_000;
    /// The tries at a narrow read pair before the measurement gives up.
    const PAIR_TRIES: usize = 64;

    /// The time-stamp counter's cycles per second, or `None` when they could not be measured.
    pub(super) fn hz() -> Option<u64> {
        static HZ: OnceLock<Option<u64>> = OnceLock::new();
        *HZ.get_or_init(measure)
    }

    /// `cycles` of the time-stamp counter in nanoseconds, at `hz` cycles per second (`hz` is never 0: `measure` refuses it).
    pub(super) fn nanos(cycles: u64, hz: u64) -> u64 {
        let nanos = u128::from(cycles) * 1_000_000_000 / u128::from(hz.max(1));
        u64::try_from(nanos).unwrap_or(u64::MAX)
    }

    /// The counter's rate: the cycles between two read pairs `SPAN` apart over the performance counter's time between
    /// them.
    fn measure() -> Option<u64> {
        let (first_cycles, first_time) = pair()?;
        while first_time.elapsed() < SPAN {
            std::hint::spin_loop();
        }
        let (last_cycles, last_time) = pair()?;
        let nanos = u64::try_from(last_time.duration_since(first_time).as_nanos()).ok().filter(|&nanos| nanos > 0)?;
        let cycles = last_cycles.checked_sub(first_cycles)?;
        let hz = u128::from(cycles) * 1_000_000_000 / u128::from(nanos);
        u64::try_from(hz).ok().filter(|&hz| hz > 0)
    }

    /// The time-stamp counter at the moment the performance counter is read: the midpoint of a counter read on each side
    /// of an `Instant::now` (the performance counter), from the first pair no wider than `WIDEST_PAIR`.
    #[expect(unsafe_code, reason = "the time-stamp counter read (rdtsc), an intrinsic")]
    fn pair() -> Option<(u64, Instant)> {
        // Through an `unsafe fn` pointer, which the intrinsic coerces to whether or not it is declared unsafe.
        let read: unsafe fn() -> u64 = core::arch::x86_64::_rdtsc;
        for _ in 0..PAIR_TRIES {
            // SAFETY: rdtsc reads the processor's time-stamp counter; it has no preconditions on x86-64.
            let before = unsafe { read() };
            let now = Instant::now();
            // SAFETY: as above.
            let after = unsafe { read() };
            let width = after.wrapping_sub(before);
            if width <= WIDEST_PAIR {
                return Some((before.wrapping_add(width / 2), now));
            }
        }
        None
    }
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

    /// Spins until `counted` finds CPU time counted for the calling thread. The OS counts it in scheduler ticks, each
    /// charged to the thread that runs when it falls, so on a loaded machine no length of spin is sure to be charged one.
    /// It gives up after 30 s, and the test's own check of the figure then fails.
    fn spin_until(counted: impl Fn() -> bool) {
        let start = std::time::Instant::now();
        while !counted() && start.elapsed() < Duration::from_secs(30) {
            std::hint::spin_loop();
        }
    }

    // A named thread that spins until its CPU time is counted is listed with it; it is kept alive until the listing is taken.
    #[test]
    fn a_named_thread_that_spins_shows_cpu_time_in_the_listing() {
        let (spun, spun_done) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::Builder::new()
            .name("pg-spin".to_string())
            .spawn(move || {
                let me = current_thread_id();
                spin_until(|| threads().iter().any(|thread| thread.id == me && thread.cpu_ms > 0.0));
                spun.send(current_thread_id()).expect("the test is listening for the thread's id");
                released.recv().expect("the test releases the thread");
            })
            .unwrap();
        let worker_id = spun_done.recv().unwrap();
        let listed = threads();
        release.send(()).expect("the thread is waiting for its release");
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
        let (release, released) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                sent.send(current_thread_id()).expect("the test is listening for the thread's id");
                released.recv().expect("the test releases the thread");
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
        release.send(()).expect("the thread is waiting for its release");
        worker.join().unwrap();
    }

    // The I/O counters agree with the two figures kept by their old names, and reading a file counts read operations.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn reading_a_file_counts_read_operations() {
        let before = stats();
        assert_eq!(before.io.read_bytes, before.io_read_bytes);
        assert_eq!(before.io.write_bytes, before.io_write_bytes);
        let exe = std::env::current_exe().unwrap();
        let bytes = std::fs::read(&exe).unwrap();
        assert!(!bytes.is_empty());
        let after = stats();
        assert!(after.io.read_ops > before.io.read_ops, "{before:?} then {after:?}");
    }

    // The calling thread is listed, running (it is, while it reads the list).
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn the_thread_stats_list_the_calling_thread_as_running() {
        let me = current_thread_id();
        let listed = thread_stats();
        let mine = listed.iter().find(|thread| thread.tid == me).expect("the calling thread is listed");
        assert_eq!(mine.state, "running", "{mine:?}");
        assert_eq!(mine.wait_reason, None, "{mine:?}");
        assert!(listed.iter().all(|thread| thread.tid != 0), "{listed:?}");
    }

    // A thread that spun until its CPU time was counted and then blocks is listed with CPU time, context switches, and a
    // wait with a reason.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_thread_that_spun_and_blocks_shows_cpu_time_and_a_wait() {
        let (spun, spun_done) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::spawn(move || {
            let me = current_thread_id();
            spin_until(|| thread_stats().iter().any(|t| t.tid == me && t.user_ns.saturating_add(t.kernel_ns) > 0));
            spun.send(current_thread_id()).expect("the test is listening for the thread's id");
            released.recv().expect("the test releases the thread");
        });
        let worker_id = spun_done.recv().unwrap();
        // The worker blocks soon after it reports; the list is read until it shows the wait, for up to 5 s.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let seen = loop {
            let seen = thread_stats().into_iter().find(|thread| thread.tid == worker_id).expect("the worker is listed");
            if seen.state == "waiting" || std::time::Instant::now() > deadline {
                break seen;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        release.send(()).expect("the thread is waiting for its release");
        worker.join().unwrap();
        assert_eq!(seen.state, "waiting", "{seen:?}");
        assert!(seen.wait_reason.is_some(), "{seen:?}");
        assert!(seen.user_ns.saturating_add(seen.kernel_ns) > 0, "{seen:?}");
        assert!(seen.context_switches > 0, "{seen:?}");
    }

    // The thread CPU clock moves with the thread's own work, never faster than the wall clock (which bounds the
    // conversion of cycles on Windows), and is monotonic.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn the_thread_cpu_clock_counts_a_spin_and_no_more_than_the_wall_clock() {
        // The first call measures the cycle rate on Windows; it is made before the timed part, and its reading must not be
        // ahead of the timed part's first one.
        let warm_up = current_thread_cpu_ns().expect("the thread CPU clock is read");
        let wall = std::time::Instant::now();
        let first = current_thread_cpu_ns().unwrap();
        assert!(warm_up <= first, "the thread CPU clock went back: {warm_up} then {first}");
        while wall.elapsed() < Duration::from_millis(50) {
            std::hint::spin_loop();
        }
        let last = current_thread_cpu_ns().unwrap();
        let elapsed = u64::try_from(wall.elapsed().as_nanos()).unwrap();
        assert!(last > first, "{first} then {last}");
        let spent = last - first;
        // At least a millisecond of the 50 ms spin ran, however loaded the machine; no more than the wall time plus 1%.
        assert!(spent >= 1_000_000, "{spent} ns of CPU in {elapsed} ns");
        assert!(spent <= elapsed + elapsed / 100, "{spent} ns of CPU in {elapsed} ns");
    }

    #[cfg(windows)]
    #[test]
    fn every_windows_wait_reason_and_state_has_a_name() {
        for reason in 0..43 {
            assert_ne!(windows_wait_reason(reason), "other", "{reason}");
        }
        assert_eq!(windows_wait_reason(43), "other");
        assert_eq!(windows_wait_reason(37), "wr_alert_by_thread_id");
        for state in 0..10 {
            assert_ne!(windows_thread_state(state), "unknown", "{state}");
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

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
        let mut child = std::thread::spawn(|| spawn_background(OsStr::new("sleep"), &["30"])).join().unwrap().unwrap();
        // The thread has ended; the child has not.
        std::thread::sleep(Duration::from_millis(200));
        assert!(alive(child.id()), "the child ended with the thread that started it");
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success(), "a killed child does not exit successfully");
    }

    // The helper for the next test: starts a child and exits at once, without running destructors. It does nothing
    // unless the test below runs it in a process of its own.
    #[test]
    #[expect(clippy::exit, reason = "the helper must end without running destructors, which is what it tests")]
    fn spawn_helper() {
        if std::env::var_os("PG_PLATFORM_SPAWN_HELPER").is_none() {
            return;
        }
        let child = spawn_background(OsStr::new("sleep"), &["60"]).unwrap();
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
            // Cleaned up before the failure is reported: a kill that fails is named in the message too.
            let killed = std::process::Command::new("kill").args(["-KILL", &pid.to_string()]).status();
            assert!(
                killed.is_ok_and(|status| status.success()),
                "the child {pid} outlived the process, and kill failed"
            );
        }
        assert!(!outlived, "the child {pid} outlived the process that started it");
    }
}
