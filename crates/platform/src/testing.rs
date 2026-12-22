//! The test scratch folders. A test gets a folder of its own from [`run_folder`], and the folders that earlier runs left
//! are removed first. The rule the cleanup keeps: a folder is deleted only by whoever holds its lock, and the lock is
//! held before the folder is made, so no cleanup sees a folder in the gap between the two.
//!
//! A folder's lock is the file beside it, `<folder>.owner`. Its holder keeps it open (on Windows unshared; on Unix
//! `flock`ed), so no other open takes it while the holder lives. A lock whose holder has ended is a file nothing holds:
//! the next cleanup takes it, and removes the folder with it.

#![cfg_attr(windows, expect(unsafe_code, reason = "FFI: the Windows short path and volume calls the test helpers use"))]

pub mod held;
mod lock;
mod seam;
#[cfg(test)]
mod tests;

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use lock::HeldLock;
use seam::{Step, seam};

/// The suffix of a run folder's lock: `<folder>.owner`, beside the folder.
const LOCK_SUFFIX: &str = ".owner";

/// What a claim's hidden name (Unix) is made of: `.<folder>.owner.claim-<process id>-<n>`, until it is locked and linked.
const CLAIM_INFIX: &str = ".owner.claim-";

/// The owner file an earlier build put inside each folder, locked while its process ran.
const OLD_OWNER: &str = ".owner";

/// The locks of the folders this process has claimed. They stay open until the process ends, so no cleanup takes them.
static HELD: Mutex<Vec<HeldLock>> = Mutex::new(Vec::new());

/// The base folder for a test's files: `PG_TEST_DIR` when it is set, else the temp folder's `scratch` folder. The name
/// is a plain folder name (`"scratch_platform"`): no test writes to a drive it was not told about.
pub fn base(scratch: &str) -> PathBuf {
    match pg_env::read(pg_env::Var::TestDir) {
        // `.env` writes paths with forward slashes, and the verbatim (`\\?\`) paths that pg-platform opens are not
        // normalized: a test's folders need the native separator, as the paths the app itself is given have.
        Some(dir) => native_separators(&dir),
        None => system_temp().join(scratch),
    }
}

/// The temp folder. This is the one place test scratch reads it: every other test folder goes through [`run_folder`].
#[expect(clippy::disallowed_methods, reason = "the one read of the temp folder; clippy.toml disallows the rest")]
fn system_temp() -> PathBuf {
    std::env::temp_dir()
}

/// The time two days ago: a last-access time set back this far is one NTFS (over an hour old) and Linux's relatime (over
/// a day old) both update on the next plain access, so a test can see whether an access updated it.
pub fn two_days_back() -> std::time::SystemTime {
    std::time::UNIX_EPOCH + std::time::Duration::from_secs((crate::clock::unix_now() - 2 * 86_400).unsigned_abs())
}

/// `text` followed by a unit that is no UTF-8, as a name the system can hold: a lone surrogate (`0xD800`) on Windows, a
/// raw `0xFF` byte on Unix. For the tests that a name, a path or an argument is kept exactly.
pub fn odd_name(text: &str) -> std::ffi::OsString {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        let mut units: Vec<u16> = text.encode_utf16().collect();
        units.push(0xD800);
        std::ffi::OsString::from_wide(&units)
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::ffi::OsStringExt;
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0xFF);
        std::ffi::OsString::from_vec(bytes)
    }
}

/// Whether the external program `tool` runs here: `exe` starts and `version_arg` (its version flag, such as `-ver` or
/// `-version`) exits with success. A test that needs the tool returns when this is false, after the call has said so (see
/// [`require`]): the tool missing is a skip, or, with `PG_REQUIRE_TOOLS` set to a true value (CI sets it), a failure.
pub fn require_tool(tool: &str, exe: impl AsRef<OsStr>, version_arg: &str) -> bool {
    let have = std::process::Command::new(exe).arg(version_arg).output().is_ok_and(|out| out.status.success());
    require(have, tool)
}

/// Whether a capability a test needs is there (`have`). When it is not, the test says so and returns: the skip is
/// written to the process's stderr, where the run shows it (libtest captures `eprintln!` for a passing test, so it would
/// be hidden), and with `PG_REQUIRE_TOOLS` set to a true value (CI sets it) the test fails, so a missing capability can't
/// pass silently in CI. `what` names the capability; the test returns `have`.
pub fn require(have: bool, what: &str) -> bool {
    if have {
        return true;
    }
    let required = pg_env::flag(pg_env::Var::RequireTools);
    if let pg_env::Parsed::Invalid(text) = &required {
        say(&format!("PG_REQUIRE_TOOLS: {text} is not on or off, so the tests skip instead of failing"));
    }
    assert!(required != pg_env::Parsed::On, "{what} (not available here), and PG_REQUIRE_TOOLS is set");
    skip(&format!("{what} (not available here)"));
    false
}

/// A test that can't check what it is for in this environment (the reason says what) returns after this call: it
/// passes, with the reason written to the process's stderr (see [`require`]).
pub fn skip(reason: &str) {
    say(&format!("skipped: {reason}"));
}

/// Removes the folder tree at `path`, a test's own folder. One that is already gone is fine; any other failure fails the
/// test, since a folder left behind (a handle still open on Windows) is a leak that a passing test must not hide.
pub fn remove_tree(path: &Path) {
    let removed = fs::remove_dir_all(path);
    let missing = matches!(&removed, Err(err) if err.kind() == io::ErrorKind::NotFound);
    assert!(removed.is_ok() || missing, "the test folder {} could not be removed: {removed:?}", path.display());
}

/// One line to the process's stderr. Written to the stream itself: `eprintln!` goes through the test harness's capture,
/// which hides the line from a test that passes.
pub fn say(line: &str) {
    use std::io::Write;
    if let Err(err) = writeln!(std::io::stderr(), "{line}") {
        // A stderr that cannot be written leaves the skip unsaid: the failure is counted, and the test goes on.
        crate::diag::failure("test_stderr_unwritable", &err.to_string());
    }
}

/// `path` spelled with the 8.3 short names its parts have on their volume (`GetShortPathNameW`): a spelling a path typed by
/// hand can be, and the one a temp folder's long name gets when short names are on. `None` when no part of it has a short
/// name (short names off on the volume, or none made), so there is no other spelling to test.
#[cfg(windows)]
pub fn short_path(path: &Path) -> Option<PathBuf> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
    let long: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut buf = vec![0u16; 32_768];
    let capacity = u32::try_from(buf.len()).ok()?;
    // SAFETY: `long` ends in a NUL, and `buf` holds `capacity` units, the length the call is told.
    let len = unsafe { GetShortPathNameW(long.as_ptr(), buf.as_mut_ptr(), capacity) };
    let len = usize::try_from(len).ok().filter(|&len| len > 0 && len < buf.len())?;
    buf.truncate(len);
    let short = PathBuf::from(std::ffi::OsString::from_wide(&buf));
    (!short.as_os_str().eq_ignore_ascii_case(path.as_os_str())).then_some(short)
}

/// How long a test's read of the system's mounts waits for the volumes. The app gives up on a slow volume after seconds
/// and takes its answer later ([`crate::mounts::SystemReader`]); a test reads once and has no later, so it waits, on a
/// machine whose drives are busy or asleep too.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(120);

/// The system's table, every volume waited for ([`PATIENCE`]).
fn read_patiently() -> io::Result<crate::mounts::MountTable> {
    let reader = crate::mounts::SystemReader::system().with_deadline(PATIENCE);
    reader.read(&std::collections::BTreeSet::new(), true).map_err(io::Error::from)
}

/// The system's mounts for a test: a holder over the system's table, read once per process (a full read is not made per
/// test), and the writer of that holder. A test that attaches or detaches a drive calls [`crate::mounts::MountsWriter::refresh`], which
/// reads the table again. A table that can't be read is unknown ([`crate::mounts::MountTable::unknown`]), and said.
pub fn system_mounts() -> (std::sync::Arc<crate::mounts::Mounts>, crate::mounts::MountsWriter) {
    static TABLE: std::sync::OnceLock<crate::mounts::MountTable> = std::sync::OnceLock::new();
    let table = TABLE
        .get_or_init(|| {
            read_patiently().unwrap_or_else(|e| {
                crate::diag::failure("mounts_unreadable", &e.to_string());
                crate::mounts::MountTable::unknown(crate::native::PATH_RULES)
            })
        })
        .clone();
    crate::mounts::Mounts::with_writer(table)
}

/// The folder at `path` (a test's run folder, or one in it) as the catalog holds it: its location on the volume the
/// system's mount table has it on (`names::normalize_path`, then `MountTable::locate`), with that table, by which a scan,
/// a pass or the writer reaches it. The table is read now, not the process's cached one: a test that attached a drive
/// needs the drive to be found. An error when it can't be normalized or no mounted volume has it.
pub fn located(path: &Path) -> io::Result<(std::sync::Arc<crate::mounts::MountTable>, pg_model::location::Location)> {
    let full = crate::names::normalize_path(path).map_err(|e| io::Error::other(format!("{}: {e}", path.display())))?;
    let mounts = read_patiently()
        .map_err(|e| io::Error::new(e.kind(), format!("{}: the mounts can't be read: {e}", path.display())))?;
    let mounts = std::sync::Arc::new(mounts);
    let location = mounts.locate(&full).ok_or_else(|| {
        // What the table has in the volume's place says why: a mount not ready, or one refused.
        io::Error::other(format!(
            "{}: on no mounted volume (not ready: {:?}, refused: {:?}, volumes at: {:?})",
            path.display(),
            mounts.unready(),
            mounts.refusals(),
            mounts.mounts().iter().flat_map(|m| m.points.iter().map(|p| &p.at)).collect::<Vec<_>>(),
        ))
    })?;
    Ok((mounts, location))
}

/// The elevated Windows tests' virtual disks: made, attached, given letters and mount points, and detached with `diskpart`
/// (the tool the platform's other elevated tests use), and read back through the system's volume calls. Each function
/// needs an elevated shell where it changes a disk; the read-only ones need none.
#[cfg(windows)]
pub mod windows {
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use windows_sys::Win32::Storage::FileSystem::{
        GetLogicalDrives, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    };

    /// The script that makes a fixed `64` MB virtual disk at `vhd`, attaches it, and makes one NTFS partition on it. The
    /// partition is not given a letter or a mount point: the test does that itself, so it can wait for each event.
    pub fn make_script(vhd: &Path) -> String {
        format!(
            "create vdisk file=\"{v}\" maximum=64 type=fixed\nselect vdisk file=\"{v}\"\nattach vdisk\n\
             create partition primary\nformat fs=ntfs quick label=PGSOURCE\n",
            v = vhd.display()
        )
    }

    /// The script that runs `command` on the first partition of the disk at `vhd` (which must be attached).
    pub fn on_partition(vhd: &Path, command: &str) -> String {
        format!("select vdisk file=\"{}\"\nselect partition 1\n{command}\n", vhd.display())
    }

    /// The script that detaches the disk at `vhd`.
    pub fn detach_script(vhd: &Path) -> String {
        format!("select vdisk file=\"{}\"\ndetach vdisk\n", vhd.display())
    }

    /// Runs `diskpart /s` on `commands`, as the script file `name` in `dir`. A failure carries the tool's own output.
    pub fn diskpart(dir: &Path, name: &str, commands: &str) -> io::Result<()> {
        let script = dir.join(format!("{name}.txt"));
        std::fs::write(&script, commands)?;
        let out = Command::new("diskpart").arg("/s").arg(&script).output()?;
        if out.status.success() {
            return Ok(());
        }
        Err(io::Error::other(format!(
            "diskpart failed: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )))
    }

    /// The disk at `vhd`, detached when dropped, so a failed assertion leaves nothing attached.
    pub struct Attached {
        dir: PathBuf,
        vhd: PathBuf,
    }

    impl Attached {
        /// Guards the disk at `vhd`, whose script file goes in `dir`.
        pub fn new(dir: &Path, vhd: &Path) -> Attached {
            Attached { dir: dir.to_path_buf(), vhd: vhd.to_path_buf() }
        }
    }

    impl Drop for Attached {
        fn drop(&mut self) {
            if let Err(err) = diskpart(&self.dir, "detach", &detach_script(&self.vhd)) {
                // A disk that stays attached is seen by the tests that run after: the failure is counted.
                crate::diag::failure("vhd_detach_failed", &format!("{}: {err}", self.vhd.display()));
            }
        }
    }

    /// The first drive letter (from `D` on) that no drive has now, from the system's drive bitmask. `None` when all are in
    /// use.
    pub fn free_letter() -> Option<char> {
        // SAFETY: a plain query of the system's drive bitmask; it takes no pointer.
        let mask = unsafe { GetLogicalDrives() };
        (u32::from('D')..=u32::from('Z')).find_map(|letter| {
            let bit = letter - u32::from('A');
            ((mask & (1u32 << bit)) == 0).then(|| char::from_u32(letter)).flatten()
        })
    }

    /// The `\\?\Volume{GUID}\` name of the volume `path` is on, as the system reads it (the path's own mount point, so a
    /// folder mount or a letter gives the volume it shows).
    pub fn volume_name_of_path(path: &Path) -> io::Result<String> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut root = vec![0u16; 1024];
        let root_len = u32::try_from(root.len()).map_err(io::Error::other)?;
        // SAFETY: `wide` is NUL-terminated, and `root` is writable for `root_len` units.
        if unsafe { GetVolumePathNameW(wide.as_ptr(), root.as_mut_ptr(), root_len) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut name = vec![0u16; 50];
        // SAFETY: `root` holds the NUL-terminated mount point the call above wrote; `name` is writable for 50 units, the
        // length a volume GUID path takes.
        if unsafe { GetVolumeNameForVolumeMountPointW(root.as_ptr(), name.as_mut_ptr(), 50) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let units: Vec<u16> = name.into_iter().take_while(|&unit| unit != 0).collect();
        Ok(String::from_utf16_lossy(&units))
    }
}

/// `dir` with its forward slashes made the native separator. On Windows this is done on the UTF-16 units, so every other
/// unit is kept, a lone surrogate included. On Unix a forward slash is already the separator: the path is kept as it is.
#[cfg(windows)]
fn native_separators(dir: &OsStr) -> PathBuf {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let units: Vec<u16> =
        dir.encode_wide().map(|unit| if unit == u16::from(b'/') { u16::from(b'\\') } else { unit }).collect();
    PathBuf::from(std::ffi::OsString::from_wide(&units))
}

/// `dir` as it is: on Unix a forward slash is the separator, and every other byte is kept.
#[cfg(not(windows))]
fn native_separators(dir: &OsStr) -> PathBuf {
    PathBuf::from(dir)
}

/// A fresh folder for one test (or one part of a test) in a test binary's run: `prefix-<process id>-<n>` under
/// `base(scratch)`. The run folders of `prefix` that no running process holds are removed first (the ones earlier runs
/// left, and any that have ended); a folder another running process holds is kept, so two test binaries can share a
/// base. Fails if it can't be made.
pub fn run_folder(scratch: &str, prefix: &str) -> io::Result<PathBuf> {
    run_in(&base(scratch), prefix)
}

/// [`run_folder`] in the temp folder itself, for a test that needs the system's volume (see the `sqlite` test).
pub fn run_folder_on_system_temp(prefix: &str) -> io::Result<PathBuf> {
    run_in(&system_temp(), prefix)
}

/// The error for a folder that can't be made or claimed: it names the folder. When `PG_TEST_DIR` is set, the folder is
/// under it, and the error says how to choose another.
fn in_folder(base: &Path, err: io::Error) -> io::Error {
    let hint = if pg_env::read(pg_env::Var::TestDir).is_some() { ": PG_TEST_DIR names another folder" } else { "" };
    io::Error::new(err.kind(), format!("the test folder {} ({err}){hint}", base.display()))
}

fn run_in(base: &Path, prefix: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(base).map_err(|err| in_folder(base, err))?;
    sweep(base, prefix);
    let pid = std::process::id();
    for _ in 0..lock::ATTEMPTS {
        let n = lock::next_number();
        let name = format!("{prefix}-{pid}-{n}");
        let folder = base.join(&name);
        let lock_path = base.join(format!("{name}{LOCK_SUFFIX}"));
        let lock = match lock::create_held(&lock_path) {
            Ok(lock) => lock,
            // Another run's claim (or a leftover not yet swept) has the name: the next number.
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(in_folder(base, err)),
        };
        seam(Step::ClaimLocked(&lock_path));
        // `create_dir` on purpose: its AlreadyExists is the leftover case below; `create_dir_all` would accept it.
        #[expect(clippy::create_dir, reason = "AlreadyExists is the leftover signal; create_dir_all would accept it")]
        let made = fs::create_dir(&folder);
        match made {
            Ok(()) => {}
            // A folder with no lock is a leftover. The lock is ours, so the leftover is replaced.
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                fs::remove_dir_all(&folder).map_err(|err| in_folder(base, err))?;
                // The leftover is gone and the lock is ours: a folder that is there now is an error, not a reuse.
                #[expect(clippy::create_dir, reason = "the folder was just removed under our lock; it must be new")]
                fs::create_dir(&folder).map_err(|err| in_folder(base, err))?;
            }
            Err(err) => return Err(in_folder(base, err)),
        }
        seam(Step::ClaimMade(&folder));
        HELD.lock().unwrap_or_else(PoisonError::into_inner).push(lock);
        return Ok(folder);
    }
    Err(io::Error::other(format!(
        "no free run folder of {prefix} in {} after {} tries",
        base.display(),
        lock::ATTEMPTS
    )))
}

/// What a name in the base folder is, to the cleanup.
enum Kind {
    /// A run folder.
    Folder,
    /// A run folder's lock.
    Lock,
    /// A claim's hidden name (Unix), before its lock is linked.
    Hidden,
}

/// Whether `name` is a run folder of `prefix`: `prefix-<process id>-<n>`, or an earlier build's `prefix-<process id>`.
/// Digits only, so a folder of a longer prefix, or of this prefix with a digit after it, is another test's.
fn is_run_name(prefix: &str, name: &str) -> bool {
    let Some(rest) = name.strip_prefix(prefix).and_then(|rest| rest.strip_prefix('-')) else { return false };
    let parts: Vec<&str> = rest.split('-').collect();
    (1..=2).contains(&parts.len())
        && parts.iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn classify(prefix: &str, name: &str, is_dir: bool) -> Option<Kind> {
    if is_dir {
        return is_run_name(prefix, name).then_some(Kind::Folder);
    }
    if let Some(folder) = name.strip_suffix(LOCK_SUFFIX) {
        return is_run_name(prefix, folder).then_some(Kind::Lock);
    }
    let (folder, _claim) = name.strip_prefix('.')?.split_once(CLAIM_INFIX)?;
    is_run_name(prefix, folder).then_some(Kind::Hidden)
}

/// Whether a lock's folder is gone, from the check of its name. A check that fails is not known to be gone: the lock is
/// kept, as a lock whose folder is there is.
fn folder_gone(check: io::Result<bool>) -> bool {
    matches!(check, Ok(false))
}

/// The value of a cleanup's step on `path`: `None` when another holds the lock, or it is gone (a cleanup that raced this one).
/// Any other failure is reported (through the failure counts), and the path is left for the next cleanup.
fn settled<T>(path: &Path, result: io::Result<Option<T>>) -> Option<T> {
    match result {
        Ok(value) => value,
        Err(err) => {
            if err.kind() != io::ErrorKind::NotFound {
                crate::diag::failure("scratch_cleanup_skipped", &format!("{}: {err}", path.display()));
            }
            None
        }
    }
}

/// Reports a removal that failed. The path is left for the next cleanup, which removes it if it can.
fn left_behind(path: &Path, result: io::Result<()>) {
    if let Err(err) = result {
        crate::diag::failure("scratch_left_behind", &format!("{}: {err}", path.display()));
    }
}

/// The cleanup: removes the folders of `prefix` that no running process holds, with their locks, and the claims that
/// were left. A folder that can't be removed is left for the next cleanup, and the failure is counted.
fn sweep(base: &Path, prefix: &str) {
    let entries = match fs::read_dir(base) {
        Ok(entries) => entries,
        Err(err) => {
            crate::diag::failure("scratch_sweep_unreadable", &format!("{}: {err}", base.display()));
            return;
        }
    };
    let (mut folders, mut locks, mut hidden) = (Vec::new(), Vec::new(), Vec::new());
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        match classify(prefix, &name, is_dir) {
            Some(Kind::Folder) => folders.push(name),
            Some(Kind::Lock) => locks.push(name),
            Some(Kind::Hidden) => hidden.push(name),
            None => {}
        }
    }
    for name in &folders {
        let folder = base.join(name);
        let lock_path = base.join(format!("{name}{LOCK_SUFFIX}"));
        seam(Step::SweepBeforeAcquire(&lock_path));
        // A lock another process holds (or that a claim is making) is not ours: the folder is kept.
        if let Some(lock) = settled(&lock_path, lock::acquire_for_delete(&lock_path)) {
            remove_folder(&folder, lock);
        }
    }
    // A lock whose folder is gone: a claim that never made its folder, or one this cleanup just removed (a folder it kept
    // has no lock left, and one that exists now has a claim's lock, which is not this lock's to remove).
    for name in &locks {
        let Some(folder) = name.strip_suffix(LOCK_SUFFIX) else { continue };
        let check = base.join(folder).try_exists();
        if let Err(error) = &check {
            crate::diag::failure("lock_folder_unchecked", &format!("{}: {error}", base.join(folder).display()));
        }
        if !folder_gone(check) {
            continue;
        }
        let path = base.join(name);
        if let Some(lock) = settled(&path, lock::take_for_delete(&path)) {
            left_behind(&path, lock.delete());
        }
    }
    for name in &hidden {
        let path = base.join(name);
        if let Some(lock) = settled(&path, lock::take_for_delete(&path)) {
            left_behind(&path, lock.delete());
        }
    }
}

/// Removes `folder`, whose lock `lock` is ours, then the lock. An earlier build kept an owner file inside its folder,
/// locked while its process ran: taken, that process has ended, and the owner goes with the folder; held, the folder is
/// kept.
fn remove_folder(folder: &Path, lock: HeldLock) {
    match lock::take_for_delete(&folder.join(OLD_OWNER)) {
        Ok(Some(owner)) => {
            clear_except(folder, OLD_OWNER);
            left_behind(folder, owner.delete());
            seam(Step::OldBeforeRemove(folder));
            left_behind(folder, fs::remove_dir(folder));
        }
        // Held by the earlier build's process: keep the folder.
        Ok(None) => {}
        // No owner file: a folder of this build, whose lock is the only guard.
        Err(err) if err.kind() == io::ErrorKind::NotFound => left_behind(folder, fs::remove_dir_all(folder)),
        Err(err) => crate::diag::failure("scratch_owner_unreadable", &format!("{}: {err}", folder.display())),
    }
    left_behind(folder, lock.delete());
}

/// Removes what is in `folder` but for the file named `keep`.
fn clear_except(folder: &Path, keep: &str) {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(err) => {
            crate::diag::failure("scratch_clear_unreadable", &format!("{}: {err}", folder.display()));
            return;
        }
    };
    for entry in entries.flatten() {
        if entry.file_name().as_os_str() == OsStr::new(keep) {
            continue;
        }
        let path = entry.path();
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        left_behind(&path, if is_dir { fs::remove_dir_all(&path) } else { fs::remove_file(&path) });
    }
}

/// A child process of a test binary, killed and reaped when this value drops, so a failed assertion in the test that started
/// it does not leave the child running. See [`ChildGuard::start`].
#[cfg(test)]
pub(crate) struct ChildGuard {
    child: std::process::Child,
}

#[cfg(test)]
impl ChildGuard {
    /// Starts this test binary again, running only `test` (the path libtest names it by, such as `live::tests::name`), with
    /// `var` set to `value` in its environment. Returns once the child prints `ready` on its stdout. The child's test returns
    /// at once unless `var` is set, so the binary's normal run does nothing there.
    pub(crate) fn start(test: &str, var: &str, value: &Path) -> ChildGuard {
        use std::io::BufRead;
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env(var, value)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        // Owned from here on, so a failed read below still kills the child.
        let guard = ChildGuard { child };
        let mut reader = io::BufReader::new(stdout);
        loop {
            let mut line = String::new();
            assert!(reader.read_line(&mut line).unwrap() > 0, "the child {test} ended before it said ready");
            if line.trim_end() == "ready" {
                return guard;
            }
        }
    }

    /// Kills the child and waits for it to end. Once it has, the OS has released whatever it held.
    pub(crate) fn kill(&mut self) -> io::Result<()> {
        self.child.kill()?;
        self.child.wait().map(|_| ())
    }
}

#[cfg(test)]
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Err(err) = self.kill() {
            crate::diag::failure("test_child_not_killed", &err.to_string());
        }
    }
}

/// A count that a test's closures bump from any thread, and the test reads. It is a mutex around a struct, not an atomic:
/// an atomic's add returns the count before it, which a bump that only counts has no use for, and a mutex over a bare
/// integer is the shape `clippy::mutex_atomic` denies.
#[cfg(test)]
#[derive(Default)]
pub struct Calls(Mutex<Tally>);

/// The totals a [`Calls`] keeps.
#[cfg(test)]
#[derive(Default)]
struct Tally {
    /// The calls counted so far.
    count: usize,
}

#[cfg(test)]
impl Calls {
    /// Counts one more call.
    pub fn bump(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).count += 1;
    }

    /// Counts one more call, and returns the count now (1 for the first call).
    pub fn bump_and_get(&self) -> usize {
        let mut tally = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        tally.count += 1;
        tally.count
    }

    /// The calls counted so far.
    pub fn get(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).count
    }
}
