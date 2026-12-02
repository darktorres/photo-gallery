//! Files as the library opens them, and their times.

#![expect(unsafe_code, reason = "FFI: the Windows file handle calls, and libc's posix_fadvise on Unix")]

use std::fs::{File, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Writes `bytes` to a new file at `path` and flushes them to disk: the step that both an atomic replace and a claimed
/// save start with (each names its temporary its own way).
pub fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    std::io::Write::write_all(&mut file, bytes)?;
    file.sync_all()
}

use crate::native::NativePath;

/// A file that couldn't be read, as the I/O error of the read (its kind and OS code kept whole). It is the one read
/// failure the library names: `MakeError::Unreadable` holds it, and an error chain that holds it also holds the I/O
/// error, as its [`std::error::Error::source`], so a check for either finds it.
#[derive(Debug)]
pub struct ReadFailed(io::Error);

impl ReadFailed {
    /// The I/O error of the read.
    pub fn io(&self) -> &io::Error {
        &self.0
    }
}

impl From<io::Error> for ReadFailed {
    fn from(error: io::Error) -> ReadFailed {
        ReadFailed(error)
    }
}

impl std::fmt::Display for ReadFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the file can't be read")
    }
}

impl std::error::Error for ReadFailed {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

/// Open the file at `path` for reading, with every sharing mode and no flags: the call std makes, without std's
/// conversion of the path into a new buffer for each file.
#[cfg(windows)]
pub fn open_read(path: &NativePath) -> io::Result<File> {
    open_read_with(path, 0)
}

/// [`open_read`] for reads here and there in the file: the system reads no further ahead than each read asks
/// (`FILE_FLAG_RANDOM_ACCESS`), so a read of a file's two ends doesn't pull in the bytes after each.
#[cfg(windows)]
pub fn open_read_random(path: &NativePath) -> io::Result<File> {
    open_read_with(path, windows_sys::Win32::Storage::FileSystem::FILE_FLAG_RANDOM_ACCESS)
}

/// [`open_read`] for a file read from its start to its end, one read after another: the system reads ahead of each read
/// (`FILE_FLAG_SEQUENTIAL_SCAN`).
#[cfg(windows)]
pub fn open_read_sequential(path: &NativePath) -> io::Result<File> {
    open_read_with(path, windows_sys::Win32::Storage::FileSystem::FILE_FLAG_SEQUENTIAL_SCAN)
}

#[cfg(windows)]
fn open_read_with(path: &NativePath, flags: u32) -> io::Result<File> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    let path = path.units();
    debug_assert_eq!(path.last(), Some(&0));
    // SAFETY: `path` is NUL-terminated and outlives the call; the null pointers are optional arguments.
    let h = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            flags,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a handle just opened, owned by nothing else; the `File` closes it.
    Ok(unsafe { File::from_raw_handle(h) })
}

/// Elsewhere, the same file, opened by its bytes.
#[cfg(unix)]
pub fn open_read(path: &NativePath) -> io::Result<File> {
    use std::os::unix::ffi::OsStrExt;
    File::open(std::ffi::OsStr::from_bytes(path.units()))
}

/// [`open_read`] for reads here and there in the file: on Linux the kernel is told so (`POSIX_FADV_RANDOM`), and reads
/// no further ahead than each read asks; elsewhere the plain open.
#[cfg(unix)]
pub fn open_read_random(path: &NativePath) -> io::Result<File> {
    let file = open_read(path)?;
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor is open for the call; the advice is a hint, and its failure is not an error.
        let advice = unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_RANDOM) };
        if advice != 0 {
            tracing::trace!(advice, "file.fadvise_refused");
        }
    }
    Ok(file)
}

/// [`open_read`] for a file read from its start to its end: on Linux the kernel is told so (`POSIX_FADV_SEQUENTIAL`);
/// elsewhere the plain open.
#[cfg(unix)]
pub fn open_read_sequential(path: &NativePath) -> io::Result<File> {
    let file = open_read(path)?;
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor is open for the call; the advice is a hint, and its failure is not an error.
        let advice = unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_SEQUENTIAL) };
        if advice != 0 {
            tracing::trace!(advice, "file.fadvise_refused");
        }
    }
    Ok(file)
}

/// The read a file is opened for, which the system's read-ahead follows (see [`open_read_hinted`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadHint {
    /// Reads here and there in the file: the system reads no further ahead than each read asks.
    Random,
    /// The file read from its start to its end: the system reads ahead.
    Sequential,
}

/// The file at `path` opened for reading with `hint` (`None`: the plain open, [`open_read`]). The one place a read's
/// hint is turned into the system's open, so a bench and the pipeline open a file the same way.
pub fn open_read_hinted(path: &NativePath, hint: Option<ReadHint>) -> io::Result<File> {
    match hint {
        None => open_read(path),
        Some(ReadHint::Random) => open_read_random(path),
        Some(ReadHint::Sequential) => open_read_sequential(path),
    }
}

/// Open the file at `path` to write it in place (the writer's copy of a new content into the original), while denying
/// other writers: other programs may read it meanwhile, but an open of theirs for writing or deleting fails until this
/// handle is closed, so a save of theirs can't interleave with the copy. A program that has it open for writing
/// already makes this open fail (a sharing violation). The handle can also read the file's attributes, so its size and
/// write time can be read from it (`File::metadata`).
#[cfg(windows)]
pub fn open_for_copy(path: &NativePath) -> io::Result<File> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, OPEN_EXISTING};
    let path = path.units();
    debug_assert_eq!(path.last(), Some(&0));
    // SAFETY: `path` is NUL-terminated and outlives the call; the null pointers are optional arguments.
    let h = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_WRITE | FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a handle just opened, owned by nothing else; the `File` closes it.
    Ok(unsafe { File::from_raw_handle(h) })
}

/// Elsewhere, the same file opened for writing by its bytes. Unix has no sharing modes: other writers aren't denied.
#[cfg(unix)]
pub fn open_for_copy(path: &NativePath) -> io::Result<File> {
    use std::os::unix::ffi::OsStrExt;
    std::fs::OpenOptions::new().write(true).open(std::ffi::OsStr::from_bytes(path.units()))
}

/// A temporary file that is removed when this is dropped, unless [`TempFile::persist`] said it was kept (renamed
/// into place). Armed as soon as the temporary's path is known, before its first write, so a failed or partial
/// write, or a failure after it (a time not set, a rename refused), leaves no temporary behind. The removal is
/// best-effort: a file that can't be removed (or was never made) is left as it is.
#[must_use = "a TempFile dropped at once removes its file at once"]
#[derive(Debug)]
pub struct TempFile {
    path: PathBuf,
    armed: bool,
}

impl TempFile {
    /// The guard for the temporary file at `path` (made or not yet).
    pub fn new(path: &Path) -> TempFile {
        TempFile { path: path.to_path_buf(), armed: true }
    }

    /// Where the temporary file is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The temporary is kept (it has been renamed into place): the guard no longer removes anything.
    pub fn persist(mut self) {
        self.armed = false;
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if self.armed {
            match std::fs::remove_file(&self.path) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    tracing::trace!(path = %self.path.display(), "file.temp_absent");
                }
                Err(e) => crate::diag::failure("temp_not_removed", &format!("{}: {e}", self.path.display())),
            }
        }
    }
}

/// A file written in full before it takes its name: the bytes go to a temporary beside `target`, and [`Staged::commit`]
/// flushes them and renames the temporary over `target`, so a reader sees the old file or the new one, never a part of
/// either. A `Staged` dropped uncommitted removes its temporary and leaves `target` as it was.
#[must_use = "a Staged dropped uncommitted writes nothing: its temporary is removed"]
#[derive(Debug)]
pub struct Staged {
    file: File,
    temp: TempFile,
    target: PathBuf,
}

/// The counter that makes each temporary's name its own within the process (the process id makes it so across processes).
static STAGED_SEQ: AtomicU64 = AtomicU64::new(0);

impl Staged {
    /// A new temporary beside `target`, to be written and then committed. The name is new (`create_new`), so a temporary
    /// left by a crash, which keeps its `.staged` suffix, is never reused.
    pub fn create(target: &Path) -> io::Result<Staged> {
        let seq = STAGED_SEQ.fetch_add(1, Ordering::Relaxed);
        let temp_path = beside(target, &format!(".{}-{seq}.staged", std::process::id()));
        let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&temp_path)?;
        // Armed only once the file is ours: a name that was taken belongs to someone else, and is left alone.
        Ok(Staged { file, temp: TempFile::new(&temp_path), target: target.to_path_buf() })
    }

    /// The file this write replaces when it is committed.
    pub fn target(&self) -> &Path {
        &self.target
    }

    /// Flushes the bytes to disk and renames the temporary over the target. An error before the rename leaves the target as
    /// it was, and the temporary removed. The folder is flushed after the rename so the rename survives a crash; a folder
    /// that can't be flushed is counted, not returned, since the new file is already in place.
    pub fn commit(self) -> io::Result<()> {
        self.file.sync_all()?;
        let Staged { file, temp, target } = self;
        drop(file);
        std::fs::rename(temp.path(), &target)?;
        temp.persist();
        let folder = match target.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        if let Err(error) = sync_folder(folder) {
            crate::diag::failure("staged_folder_not_synced", &format!("{}: {error}", folder.display()));
        }
        Ok(())
    }
}

impl io::Write for Staged {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        io::Write::write(&mut self.file, buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        io::Write::flush(&mut self.file)
    }
}

/// Whether `name` is a temporary [`Staged::create`] gives: `.<pid>-<seq>.staged`, both numbers decimal.
fn is_staged_name(name: &str) -> bool {
    let Some(core) = name.strip_prefix('.').and_then(|n| n.strip_suffix(".staged")) else { return false };
    let Some((pid, seq)) = core.split_once('-') else { return false };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    digits(pid) && digits(seq)
}

/// Whether no other handle is open on `path`. It is opened with no sharing, which Windows refuses while any other handle is
/// open on the file. Without sharing rules (Unix), nothing tells a live writer's temporary from a crashed one, so none is
/// judged free.
#[cfg(windows)]
fn no_handle_open(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).share_mode(0).open(path).is_ok()
}

#[cfg(not(windows))]
fn no_handle_open(_path: &Path) -> bool {
    false
}

/// Removes the temporaries a crash left in `folder`: the `.<pid>-<seq>.staged` files [`Staged::create`] makes. A temporary
/// another handle has open (a writer still at work) is left alone. Returns how many were removed; a folder that cannot be
/// read is an error, and nothing is removed from it.
pub fn sweep_staged(folder: &Path) -> io::Result<usize> {
    let mut removed = 0;
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
        if !is_staged_name(&name) || !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        if no_handle_open(&path) && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

/// A file's last write time in FILETIME ticks: 100 ns since 1601-01-01 UTC, as the catalog stores it.
#[cfg(windows)]
pub fn last_write_time(meta: &Metadata) -> i64 {
    use std::os::windows::fs::MetadataExt;
    i64::try_from(meta.last_write_time()).unwrap_or(i64::MAX)
}

/// A file's size in bytes and last write time ([`last_write_time`]), as the scanner records them, from its metadata.
pub fn size_and_time(meta: &Metadata) -> io::Result<(u64, i64)> {
    Ok((meta.len(), last_write_time(meta)))
}

/// [`size_and_time`] of the file at `path` (a `names::disk_path`, which names it exactly).
pub fn stat(path: &Path) -> io::Result<(u64, i64)> {
    size_and_time(&std::fs::metadata(path)?)
}

/// [`size_and_time`] of an open file, from its handle.
pub fn stat_of(file: &File) -> io::Result<(u64, i64)> {
    size_and_time(&file.metadata()?)
}

/// Elsewhere, the same count from the Unix time. A time too far out for an i64 of ticks saturates at the bound.
#[cfg(unix)]
pub fn last_write_time(meta: &Metadata) -> i64 {
    use std::os::unix::fs::MetadataExt;
    meta.mtime()
        .saturating_mul(10_000_000)
        .saturating_add(meta.mtime_nsec() / 100)
        .saturating_add(pg_model::date::FILETIME_UNIX_EPOCH_TICKS)
}

/// The birth time in FILETIME ticks, where the file system gives one (`statx` with `STATX_BTIME`, which std asks for in
/// its metadata calls). `None` when it doesn't (drvfs, older kernels) or when the time is before 1970.
#[cfg(unix)]
pub fn created_time(meta: &Metadata) -> Option<i64> {
    let since = meta.created().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    let secs = i64::try_from(since.as_secs()).ok()?;
    Some(
        pg_model::date::FILETIME_UNIX_EPOCH_TICKS
            .saturating_add(secs.saturating_mul(10_000_000))
            .saturating_add(i64::from(since.subsec_nanos() / 100)),
    )
}

/// The file at `path` (a `names::disk_path`), open for reading, as the raw handle the video player takes over and
/// closes: a `HANDLE` on Windows, a descriptor on Unix, as one integer. The player can't be given the file by name: on
/// Windows Qt's file engine normalizes every name it opens, the verbatim one too (`GetFullPathNameW`), which drops a
/// folder's trailing dot, and on Unix a name with a byte that isn't UTF-8 has no `QString` form.
#[cfg(windows)]
pub fn player_handle(path: &Path) -> io::Result<i64> {
    use std::os::windows::io::IntoRawHandle;
    let handle = File::open(path)?.into_raw_handle();
    // A handle is a small kernel table index, well inside an i64; one that weren't is closed and refused.
    i64::try_from(handle.addr()).map_err(|_| {
        // SAFETY: the handle was just taken from the `File`, and nothing else owns it.
        drop(unsafe { <File as std::os::windows::io::FromRawHandle>::from_raw_handle(handle) });
        io::Error::other("a file handle out of range")
    })
}

/// The file at `path` open for reading, as the descriptor the video player takes over (see the Windows one).
#[cfg(unix)]
pub fn player_handle(path: &Path) -> io::Result<i64> {
    use std::os::unix::io::IntoRawFd;
    Ok(i64::from(File::open(path)?.into_raw_fd()))
}

/// The suffix of a lock file, beside the file it locks (`beside(path, LOCK_SUFFIX)`).
pub const LOCK_SUFFIX: &str = ".lock";

/// `path` with `suffix` added to its file name, in the name's own units (`gallery.json` and `.bad` give
/// `gallery.json.bad`; a database and `-wal` its WAL).
pub fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Rename `from` to `to` unless `to` exists, which is then `AlreadyExists` and nothing moves. std's `rename` replaces
/// its target on both systems; this never does, in one call (no window between a check and the rename).
#[cfg(windows)]
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() };
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both are NUL-terminated and outlive the call. No flag: an existing `to` fails the move
    // (ERROR_ALREADY_EXISTS, which std reads as `AlreadyExists`).
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Rename `from` to `to` unless `to` exists (see the Windows one): `renameat2` with `RENAME_NOREPLACE`. A file system
/// without that flag (`EINVAL`) gets a hard link then the old name's removal, which fails the same way on an existing
/// `to`.
#[cfg(target_os = "linux")]
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(io::Error::other);
    let (c_from, c_to) = (c(from)?, c(to)?);
    // SAFETY: both are NUL-terminated and outlive the call; AT_FDCWD resolves them as std's calls do.
    let done = unsafe {
        libc::renameat2(libc::AT_FDCWD, c_from.as_ptr(), libc::AT_FDCWD, c_to.as_ptr(), libc::RENAME_NOREPLACE)
    };
    if done == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::EINVAL) {
        return link_then_unlink(from, to);
    }
    Err(error)
}

/// Rename `from` to `to` unless `to` exists (see the Windows one): a hard link, which fails on an existing `to`, then
/// the old name's removal.
#[cfg(all(unix, not(target_os = "linux")))]
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    link_then_unlink(from, to)
}

/// The move as a hard link of `to` to `from`'s file, then the removal of `from`. When that removal fails the new name is
/// taken back, so an error means the move did not happen: `from` still names the file, and `to` is as it was.
#[cfg(unix)]
fn link_then_unlink(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::hard_link(from, to)?;
    if let Err(error) = std::fs::remove_file(from) {
        // The link was made just above (a hard link never replaces a name), so `to` is the name this call took.
        if let Err(undo) = std::fs::remove_file(to) {
            crate::diag::failure("move_undo_failed", &format!("{}: {undo}", to.display()));
        }
        return Err(error);
    }
    Ok(())
}

/// The first free `mark` name beside `path` for `parts` (suffixes beside it, such as `-wal`; `""` is `path` itself): `mark`,
/// then `mark.1`, and so on. A name is taken when any part's name beside it exists. A part that can't be checked (its
/// stat fails) is not known to be absent, so the name is not taken as free: the error is returned. The name is returned
/// as the suffix it adds beside `path` (`beside(path, &name)` is the file).
pub fn free_mark(path: &Path, parts: &[&str], mark: &str) -> io::Result<String> {
    for n in 0..=u32::MAX {
        let name = if n == 0 { mark.to_string() } else { format!("{mark}.{n}") };
        let mut taken = false;
        for part in parts {
            if beside(path, &format!("{name}{part}")).try_exists()? {
                taken = true;
                break;
            }
        }
        if !taken {
            return Ok(name);
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("no free name beside {}", path.display())))
}

/// Move each of `parts` of `path` that exists, from its name with `from` added to its name with `to` added (`""` is the
/// name itself), in the order given: the sidecars go first. A part that isn't there is not moved. A part whose presence
/// can't be checked is not known to be absent, so it is not moved either: the move fails with the error. Each move never
/// replaces a file (see [`rename_no_replace`]), so a file another program makes in between fails the move, and the error
/// names the part. When a move fails, the parts already moved go back to their names, so nothing is left half moved.
pub fn move_parts(path: &Path, parts: &[&str], from: &str, to: &str) -> io::Result<()> {
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for part in parts {
        let src = beside(path, &format!("{from}{part}"));
        let present = match src.try_exists() {
            Ok(present) => present,
            Err(e) => {
                move_back(&moved);
                return Err(io::Error::new(e.kind(), format!("can't check {}: {e}", src.display())));
            }
        };
        if present {
            let dst = beside(path, &format!("{to}{part}"));
            if let Err(e) = rename_no_replace(&src, &dst) {
                move_back(&moved);
                return Err(io::Error::new(
                    e.kind(),
                    format!("can't move {} to {}: {e}", src.display(), dst.display()),
                ));
            }
            moved.push((src, dst));
        }
    }
    Ok(())
}

/// Moves each of the `moved` pairs back, newest first: each name moved back is free (its file was just moved off it), so
/// the move back never replaces. A move back that fails is said (`move_back_failed`).
fn move_back(moved: &[(PathBuf, PathBuf)]) {
    for (back_from, back_to) in moved.iter().rev() {
        if let Err(undo) = rename_no_replace(back_to, back_from) {
            crate::diag::failure(
                "move_back_failed",
                &format!("{} to {}: {undo}", back_to.display(), back_from.display()),
            );
        }
    }
}

/// Move `path` and each of its `parts` aside together, to the first free name beside `path` ([`free_mark`]):
/// `<name><mark>`, then `<name><mark>.1`, and so on. Returns the new path of `path`. The parts move in the order given
/// ([`move_parts`]), so the sidecars go first. A part that isn't there is not moved. A file another program makes between
/// the check for a free name and its move fails the move, and the error names the part. (A preferences file that can't
/// be read is kept so for the user, and an earlier one kept is never lost.) When a move fails, the parts already moved go
/// back to their names, so `path` is never left without the sidecars its changes are in.
pub fn move_aside(path: &Path, parts: &[&str], mark: &str) -> io::Result<PathBuf> {
    let name = free_mark(path, parts, mark)?;
    move_parts(path, parts, "", &name)?;
    Ok(beside(path, &name))
}

/// Give `to` the bytes of `from`, as a second name for the same file where the volume has links: a hard link. Where the
/// link is refused (a file system without links), the file is copied to `to` and the copy flushed to disk. `to` is made
/// here, so it must not exist: neither makes an existing name over. A failed copy removes the `to` it made.
pub fn link_or_copy(from: &Path, to: &Path) -> io::Result<()> {
    match std::fs::hard_link(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        Err(e) => {
            tracing::trace!(from = %from.display(), error = %e, "file.link_refused: copying instead");
            let mut src = File::open(from)?;
            let mut dst = std::fs::OpenOptions::new().write(true).create_new(true).open(to)?;
            let copied = io::copy(&mut src, &mut dst).and_then(|_| dst.sync_all());
            if copied.is_err() {
                drop(dst);
                if let Err(undo) = std::fs::remove_file(to) {
                    crate::diag::failure("copy_undo_failed", &format!("{}: {undo}", to.display()));
                }
            }
            copied
        }
    }
}

/// Flush the entries of the folder `dir` to disk, so a rename into it is durable. On Unix this is a sync of the folder's
/// handle. On Windows the folder is opened with backup semantics and its handle flushed (`FlushFileBuffers`).
#[cfg(unix)]
pub fn sync_folder(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Flush the entries of the folder `dir` to disk (see the Unix one): the folder's handle, opened with backup semantics, is
/// flushed.
#[cfg(windows)]
pub fn sync_folder(dir: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FlushFileBuffers, OPEN_EXISTING,
    };
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call; the null pointers are optional arguments.
    let h = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a handle just opened, owned by nothing else; the `File` closes it when dropped.
    let folder = unsafe { File::from_raw_handle(h) };
    // SAFETY: the handle is open for the call (`folder` owns it until after it).
    if unsafe { FlushFileBuffers(h) } == 0 {
        return Err(io::Error::last_os_error());
    }
    drop(folder);
    Ok(())
}

/// Reads exactly `buf.len()` bytes of `file` from `offset`, without a cursor (`pread` on Unix). A file that ends first is an
/// `UnexpectedEof` error. On Windows the positional read moves the handle's own position too, so a handle shared with a
/// cursor-based reader must not interleave the two.
#[cfg(unix)]
pub fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
}

/// Reads exactly `buf.len()` bytes of `file` from `offset` (see the Unix one): `ReadFile` with an offset, looped until the
/// buffer is full.
#[cfg(windows)]
pub fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    let mut done = 0usize;
    while done < buf.len() {
        let at = position(offset, done)?;
        let rest = buf.get_mut(done..).ok_or_else(|| io::Error::other("a read past its buffer"))?;
        let read = file.seek_read(rest, at)?;
        if read == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the file ends before the read does"));
        }
        done += read;
    }
    Ok(())
}

/// Writes all of `bytes` to `file` at `offset`, without a cursor (`pwrite` on Unix). A write past the end extends the file, and
/// the bytes between the old end and `offset` read as zeros.
#[cfg(unix)]
pub fn write_at(file: &File, bytes: &[u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, bytes, offset)
}

/// Writes all of `bytes` to `file` at `offset` (see the Unix one): `WriteFile` with an offset, looped until all are written.
#[cfg(windows)]
pub fn write_at(file: &File, bytes: &[u8], offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    let mut done = 0usize;
    while done < bytes.len() {
        let at = position(offset, done)?;
        let rest = bytes.get(done..).ok_or_else(|| io::Error::other("a write past its buffer"))?;
        let written = file.seek_write(rest, at)?;
        if written == 0 {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "the file takes no more bytes"));
        }
        done += written;
    }
    Ok(())
}

/// `offset` moved on by `done` bytes, with the sum checked.
#[cfg(windows)]
fn position(offset: u64, done: usize) -> io::Result<u64> {
    let by = u64::try_from(done).map_err(io::Error::other)?;
    offset.checked_add(by).ok_or_else(|| io::Error::other("an offset past the file's range"))
}

/// Whether `error` is a full disk: the write found no room. std reports it as `StorageFull`; the OS codes are checked too, so
/// a code std does not map is still recognized.
pub fn is_out_of_space(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::StorageFull || error.raw_os_error().is_some_and(out_of_space_code)
}

/// `ERROR_HANDLE_DISK_FULL` and `ERROR_DISK_FULL`, the Windows codes of a full disk.
#[cfg(windows)]
fn out_of_space_code(code: i32) -> bool {
    const ERROR_HANDLE_DISK_FULL: i32 = 39;
    const ERROR_DISK_FULL: i32 = 112;
    code == ERROR_HANDLE_DISK_FULL || code == ERROR_DISK_FULL
}

/// `ENOSPC`, the Unix code of a full disk (libc's, on Linux, where libc is a dependency).
#[cfg(target_os = "linux")]
fn out_of_space_code(code: i32) -> bool {
    code == libc::ENOSPC
}

/// `ENOSPC` on the other Unixes, where the value is 28 (macOS and the BSDs); libc is not a dependency there.
#[cfg(all(unix, not(target_os = "linux")))]
fn out_of_space_code(code: i32) -> bool {
    code == 28
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    // A rename onto an existing name is refused and moves nothing; onto a free one it moves the file.
    #[test]
    fn a_rename_never_replaces() {
        let dir = crate::testing::run_folder("scratch_platform", "no-replace").unwrap();
        let (from, taken, free) = (dir.join("a"), dir.join("b"), dir.join("c"));
        std::fs::write(&from, b"a").unwrap();
        std::fs::write(&taken, b"b").unwrap();
        let refused = rename_no_replace(&from, &taken).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists, "{refused}");
        assert_eq!(std::fs::read(&taken).unwrap(), b"b", "the target is kept");
        assert_eq!(std::fs::read(&from).unwrap(), b"a", "nothing moved");
        rename_no_replace(&from, &free).unwrap();
        assert_eq!(std::fs::read(&free).unwrap(), b"a");
        assert!(!from.exists());
    }

    // Each file kept aside takes the next free name, so an earlier one kept is never overwritten.
    #[test]
    fn a_file_kept_aside_takes_the_next_free_name() {
        let dir = crate::testing::run_folder("scratch_platform", "keep-aside").unwrap();
        let path = dir.join("gallery.json");
        for (n, want) in [(1, "gallery.json.bad"), (2, "gallery.json.bad.1"), (3, "gallery.json.bad.2")] {
            std::fs::write(&path, format!("{n}")).unwrap();
            assert_eq!(move_aside(&path, &[""], ".bad").unwrap(), dir.join(want));
            assert!(!path.exists());
        }
        assert_eq!(std::fs::read_to_string(dir.join("gallery.json.bad")).unwrap(), "1", "the first one kept is kept");
        assert_eq!(std::fs::read_to_string(dir.join("gallery.json.bad.2")).unwrap(), "3");
    }

    // A name that can't be checked is no free name (an error), while a clean answer is as it was.
    #[test]
    fn a_name_that_cannot_be_checked_is_not_taken_as_free() {
        let dir = crate::testing::run_folder("scratch_platform", "free-mark").unwrap();
        // A NUL is a name the OS refuses: its stat fails (not NotFound), so it is an error and not an absent file.
        assert!(free_mark(&dir.join("bad\0name"), &[""], ".bad").is_err(), "a name that can't be checked is not free");
        assert_eq!(free_mark(&dir.join("gallery.json"), &[""], ".bad").unwrap(), ".bad", "a clean answer is as before");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A move whose part can't be checked moves nothing: the parts moved before it go back to their names.
    #[test]
    fn a_move_whose_part_cannot_be_checked_moves_nothing() {
        let dir = crate::testing::run_folder("scratch_platform", "move-parts").unwrap();
        let path = dir.join("db.sqlite");
        std::fs::write(&path, b"main").unwrap();
        // The file itself moves first; the next part's name is one the OS refuses, so the file goes back.
        let err = move_parts(&path, &["", "\0-wal"], "", ".moved").unwrap_err();
        assert!(err.to_string().contains("can't check"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), b"main", "the file is back at its name");
        assert!(!dir.join("db.sqlite.moved").exists(), "nothing is left half moved");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // The video player's handle is the file, open for reading, through a folder whose name ends in a dot.
    #[cfg(windows)]
    #[test]
    fn the_player_handle_is_the_file_in_a_dotted_folder() {
        use std::os::windows::io::FromRawHandle;
        let dir =
            std::path::absolute(crate::testing::run_folder("scratch_platform", "player-handle").unwrap()).unwrap();
        let (dotted, sibling) = (dir.join("a."), dir.join("a"));
        std::fs::create_dir_all(crate::native::verbatim(&dotted)).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        std::fs::write(crate::native::verbatim(&dotted.join("v.mp4")), b"dotted").unwrap();
        std::fs::write(sibling.join("v.mp4"), b"sibling").unwrap();
        let handle = player_handle(&crate::native::verbatim(&dotted.join("v.mp4"))).unwrap();
        let raw = std::ptr::without_provenance_mut(usize::try_from(handle).unwrap());
        // SAFETY: the handle was just opened for this test, and is owned by nothing else.
        let file = unsafe { File::from_raw_handle(raw) };
        assert_eq!(io::read_to_string(file).unwrap(), "dotted");
    }

    // The copy's open writes the file in place; other programs may read it meanwhile, and on Windows a writer of theirs
    // is refused until the handle closes. Its size is read from the handle.
    #[test]
    fn a_copy_open_writes_in_place_and_denies_other_writers() {
        let dir = crate::testing::run_folder("scratch_platform", "open-copy").unwrap();
        let path = dir.join("a.bin");
        std::fs::write(&path, b"before").unwrap();
        let mut native = NativePath::default();
        crate::native::set_os_str(&mut native, path.as_os_str());
        let mut file = open_for_copy(&native).unwrap();
        assert_eq!(file.metadata().unwrap().len(), 6);
        if cfg!(windows) {
            assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err(), "another writer is refused");
        }
        let mut read = String::new();
        std::fs::File::open(&path).unwrap().read_to_string(&mut read).unwrap();
        assert_eq!(read, "before", "a reader is let in");
        file.write_all(b"after!").unwrap();
        drop(file);
        assert_eq!(std::fs::read(&path).unwrap(), b"after!");
        // A missing file is the open's error, as std's.
        crate::native::set_os_str(&mut native, dir.join("missing.bin").as_os_str());
        assert_eq!(open_for_copy(&native).unwrap_err().kind(), io::ErrorKind::NotFound);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A temporary is removed when its guard drops, unless it was persisted; one never made is no error.
    #[test]
    fn a_temp_file_is_removed_unless_persisted() {
        let dir = crate::testing::run_folder("scratch_platform", "temp-file").unwrap();
        let path = dir.join("a.tmp");
        {
            let guard = TempFile::new(&path);
            std::fs::write(guard.path(), b"partial").unwrap();
        }
        assert!(!path.exists(), "dropped: removed");
        let guard = TempFile::new(&path);
        std::fs::write(&path, b"whole").unwrap();
        guard.persist();
        assert_eq!(std::fs::read(&path).unwrap(), b"whole", "persisted: kept");
        drop(TempFile::new(&dir.join("never-made.tmp")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A crashed temporary is swept; a temporary another handle holds is not, and nothing else in the folder is touched.
    #[cfg(windows)]
    #[test]
    fn the_sweep_removes_a_crashed_temporary_and_keeps_a_held_one() {
        let dir = crate::testing::run_folder("scratch_platform", "sweep-staged").unwrap();
        // A writer at work holds its temporary open.
        let held = Staged::create(&dir.join("catalog.rebuild")).unwrap();
        let crashed = dir.join(".4242-7.staged");
        std::fs::write(&crashed, b"left by a crash").unwrap();
        let other = dir.join("notes.txt");
        std::fs::write(&other, b"not a temporary").unwrap();
        assert_eq!(sweep_staged(&dir).unwrap(), 1, "only the crashed temporary goes");
        assert!(!crashed.exists());
        assert!(held.temp.path().exists(), "a temporary another handle holds is kept");
        assert!(other.exists(), "a file that is not a temporary is kept");
        drop(held);
    }

    // A staged write replaces its target only when committed; one dropped uncommitted leaves the target and no temporary.
    #[test]
    fn a_staged_write_replaces_its_target_only_when_committed() {
        let dir = crate::testing::run_folder("scratch_platform", "staged").unwrap();
        let target = dir.join("catalog.json");
        std::fs::write(&target, b"old").unwrap();
        let mut staged = Staged::create(&target).unwrap();
        staged.write_all(b"new").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"old", "the target is kept until the commit");
        staged.commit().unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new", "committed: the target is the new file");
        {
            let mut staged = Staged::create(&target).unwrap();
            staged.write_all(b"lost").unwrap();
        }
        assert_eq!(std::fs::read(&target).unwrap(), b"new", "dropped uncommitted: the target is as it was");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "and no temporary is left");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A positional write leaves the bytes around it alone, and a read past the end is an `UnexpectedEof`.
    #[test]
    fn a_positional_read_and_write_leave_the_rest_of_the_file_alone() {
        let dir = crate::testing::run_folder("scratch_platform", "read-at").unwrap();
        let path = dir.join("pages.bin");
        let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        write_at(&file, b"abc", 5).unwrap();
        let mut back = [0u8; 3];
        read_at(&file, &mut back, 5).unwrap();
        assert_eq!(&back, b"abc");
        let mut head = [9u8; 5];
        read_at(&file, &mut head, 0).unwrap();
        assert_eq!(head, [0u8; 5], "the bytes before the write read as zeros");
        let mut past = [0u8; 4];
        assert_eq!(read_at(&file, &mut past, 6).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
