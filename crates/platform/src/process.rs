//! Child processes. ExifTool, which writes ratings and orientations, runs without a console window and ends with the process
//! that started it: `spawn_background` arranges that (a job object on Windows, a parent-death signal on Linux).

#![expect(unsafe_code, reason = "FFI: the Windows job object and process calls, and libc's getpid on Unix")]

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
        // Without the job the child would outlive this process, so it is ended here and the start fails.
        let _ = child.kill();
        let _ = child.wait();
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
                        let _ = reply.send(spawn_with_parent_death(&mut cmd));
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
