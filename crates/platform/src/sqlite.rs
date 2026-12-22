//! The folder SQLite opens files in, exact. A folder whose name has a UTF-8 form is used as it is. One with no UTF-8 form
//! is reached through an alias whose name is ASCII, made in the alias folder the caller names (the data folder's
//! `sqlite-aliases`, `pg_library::layout::Layout::sqlite_aliases`): on Windows a directory junction, made from the
//! folder's exact UTF-16 units (it points at the folder on any local NTFS volume); on Unix a symbolic link to the folder's
//! bytes. The alias is needed on Unix too: SQLite's temporary-folder setting (`PRAGMA temp_store_directory`) takes its value
//! as text, which rusqlite passes as UTF-8, so a catalog's temporary files cannot be named by a folder with no UTF-8 form.
//! SQLite's own files (the journal, the `-wal`) are then made in the folder, through the alias. Nothing is made outside the
//! alias folder.

#![cfg_attr(windows, expect(unsafe_code, reason = "the Windows directory and handle calls behind the SQLite folder"))]

use std::io;
use std::path::{Path, PathBuf};

/// The folder SQLite opens files of `folder` in: `folder` itself where its name has a UTF-8 form; otherwise an alias to it,
/// made (or reused) in `aliases`: a junction on Windows, a symbolic link on Unix. The files in it are named by the app
/// (ASCII), so a path under the folder returned is one SQLite opens.
pub fn openable_folder(folder: &Path, aliases: &Path) -> io::Result<PathBuf> {
    if folder.to_str().is_some() {
        return Ok(folder.to_path_buf());
    }
    #[cfg(unix)]
    {
        unix::alias_under(aliases, folder)
    }
    #[cfg(windows)]
    {
        windows::alias_under(aliases, folder)
    }
}

/// The folder SQLite makes its temporary files in (a sort's, a `VACUUM`'s), for a check of its volume's room: the
/// platform's temp folder, except that on Unix SQLite looks for `/var/tmp` before `/tmp` when `TMPDIR` names none.
/// (`SQLITE_TMPDIR`, which SQLite reads first on Unix, is not read here.)
pub fn temp_folder() -> PathBuf {
    let platform = crate::dirs::temp_folder();
    #[cfg(unix)]
    {
        let before = Path::new("/var/tmp");
        if platform == Path::new("/tmp") && before.is_dir() {
            return before.to_path_buf();
        }
    }
    platform
}

/// The most UTF-16 units a path may have on Windows, the terminating NUL included (`MAX_PATH`). SQLite takes a Windows path
/// as it is, without the `\\?\` prefix that lifts this limit for the standard library, so the files it makes beside a
/// catalog must fit under it too.
const WINDOWS_MAX_PATH: usize = 260;

/// Whether a path of `path_units` UTF-16 units, with a file name of `name_units` added to it, fits the limit SQLite
/// opens Windows paths under. Pure, so the boundary is tested on every platform.
pub fn units_fit(path_units: usize, name_units: usize) -> bool {
    path_units.saturating_add(name_units) < WINDOWS_MAX_PATH
}

/// Whether `path`, with the longest name the catalog makes beside it (`name`) added, fits what SQLite can open: on Unix
/// always; on Windows the [`units_fit`] limit, which the standard library's long-path prefix does not lift for SQLite.
#[cfg(windows)]
pub fn fits_beside(path: &Path, name: &str) -> bool {
    use std::os::windows::ffi::OsStrExt;
    units_fit(path.as_os_str().encode_wide().count(), name.encode_utf16().count())
}

/// On Unix SQLite opens a path of any length, so there is no limit to fit.
#[cfg(unix)]
pub fn fits_beside(_path: &Path, _name: &str) -> bool {
    true
}

/// The file name SQLite is given for an ATTACH of `path`, a path SQLite opens (under an [`openable_folder`]): on Unix
/// the path's own bytes, which SQLite takes as they are; on Windows its UTF-8 (an error for a path with none). Bound as
/// a BLOB, so no text conversion is made.
pub fn attach_bytes(path: &Path) -> io::Result<Vec<u8>> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(path.as_os_str().as_bytes().to_vec())
    }
    #[cfg(windows)]
    {
        path.to_str().map(|text| text.as_bytes().to_vec()).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "a path with no UTF-8 form, which SQLite can't take")
        })
    }
}

/// How an ATTACH opens the file it names ([`attach_uri`]). Neither mode creates the file: an ATTACH of an absent path fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachMode {
    /// `mode=ro`: the file is read, and never written through this name.
    Ro,
    /// `mode=rw`: the file is read and written, but still never created.
    Rw,
}

impl AttachMode {
    /// The value of the URI's `mode` parameter.
    fn query(self) -> &'static str {
        match self {
            AttachMode::Ro => "ro",
            AttachMode::Rw => "rw",
        }
    }
}

/// The name an ATTACH takes for the file at `path`, as a `file:` URI with `mode` (BLOB-bound, as [`attach_bytes`] is). Its
/// path is percent-encoded, so a `?`, `#`, `%` or space in a folder's name is part of the path and not of the URI. The
/// connection must have URI processing on (rusqlite's default open flags do). On Windows the path must have a UTF-8 form,
/// as [`attach_bytes`] needs; its separators are taken as `/`, which the URI form uses.
pub fn attach_uri(path: &Path, mode: AttachMode) -> io::Result<Vec<u8>> {
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    };
    #[cfg(windows)]
    let bytes = {
        let text = path.to_str().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "a path with no UTF-8 form, which SQLite can't take")
        })?;
        text.replace('\\', "/").into_bytes()
    };
    Ok(uri_for(&bytes, mode))
}

/// [`attach_uri`]'s encoding of a path whose separators are `/`: the scheme and the authority the path's form takes (a
/// Unix absolute path, a drive path, a UNC path or a relative one), then the path itself, percent-encoded except for the
/// unreserved characters, `/` and `:`. Pure, so the encoding is tested on every platform.
fn uri_for(path: &[u8], mode: AttachMode) -> Vec<u8> {
    let is_drive = matches!(path, [drive, b':', ..] if drive.is_ascii_alphabetic());
    let prefix: &[u8] = if path.starts_with(b"/") && !path.starts_with(b"//") {
        b"file://"
    } else if is_drive {
        b"file:///"
    } else {
        b"file:"
    };
    let mut out = prefix.to_vec();
    for &byte in path {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/' | b':') {
            out.push(byte);
        } else {
            out.extend_from_slice(format!("%{byte:02X}").as_bytes());
        }
    }
    out.extend_from_slice(b"?mode=");
    out.extend_from_slice(mode.query().as_bytes());
    out
}

#[cfg(windows)]
mod windows {
    use std::ffi::OsString;
    use std::io;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};

    use pg_model::bytes::ByteUnits;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_NOT_A_REPARSE_POINT, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateDirectoryW, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, RemoveDirectoryW,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    /// `FSCTL_SET_REPARSE_POINT` and `FSCTL_GET_REPARSE_POINT` (winioctl.h).
    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    const FSCTL_GET_REPARSE_POINT: u32 = 0x0009_00A8;
    /// A junction's reparse tag (winnt.h).
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
    /// The largest reparse data a read can return (winnt.h).
    const MAXIMUM_REPARSE_DATA_BUFFER_SIZE: usize = 16 * usize::KIB;
    /// The prefix of a junction's substitute name: the object-manager form of an absolute path.
    const NT_PREFIX: [u16; 4] = [0x5C, 0x3F, 0x3F, 0x5C];

    /// The junction at `root\<hash of folder>` to `folder`, made or reused. `root` must have a UTF-8 path (the link's
    /// name is ASCII, and SQLite is given `root\...`). Links in `root` whose folder is gone are removed first. A folder
    /// that holds the name but isn't a junction is an error, not replaced, unless it is empty: an interrupted make leaves
    /// one (`make_link` makes the folder before it sets the link), and that one is removed and made again.
    pub(super) fn alias_under(root: &Path, folder: &Path) -> io::Result<PathBuf> {
        if root.to_str().is_none() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "the alias folder has no UTF-8 path"));
        }
        let target = std::path::absolute(folder)?;
        if !target.is_dir() {
            return Err(io::Error::new(io::ErrorKind::NotFound, format!("{}: no such folder", target.display())));
        }
        let units: Vec<u16> = target.as_os_str().encode_wide().collect();
        let substitute: Vec<u16> = NT_PREFIX.iter().copied().chain(units.iter().copied()).collect();
        std::fs::create_dir_all(root)?;
        sweep(root);
        let name_bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        let link = root.join(format!("{:016x}", crate::drive::stable_hash(&name_bytes)));
        match read_mount_point(&link)? {
            Some(existing) if existing == substitute => return Ok(link),
            Some(_) => remove_link(&link)?,
            // Only an empty folder is removed (`remove_dir` refuses one that holds anything, which is then an error).
            None if link.symlink_metadata().is_ok() => {
                std::fs::remove_dir(&link)
                    .map_err(|e| io::Error::new(e.kind(), format!("{}: is not an alias ({e})", link.display())))?;
            }
            None => {}
        }
        make_link(&link, &substitute, &units)?;
        Ok(link)
    }

    /// Removes the junctions in `root` whose folder is gone (a junction is removed as a link: its folder is not touched).
    /// Best-effort: the junctions are other folders' aliases, so one that can't be read or removed is left for a later
    /// sweep, and its error does not fail the request for a folder of its own.
    fn sweep(root: &Path) {
        let entries = match std::fs::read_dir(root) {
            Ok(entries) => entries,
            Err(e) => {
                tracing::trace!(root = %root.display(), error = %e, "sqlite.alias_sweep_skipped");
                return;
            }
        };
        for entry in entries.flatten() {
            let link = entry.path();
            let Ok(Some(substitute)) = read_mount_point(&link) else { continue };
            let Some(target) = substitute.strip_prefix(&NT_PREFIX[..]) else { continue };
            let target = PathBuf::from(OsString::from_wide(target));
            // A target whose check fails is not known to be gone: its link stays for a later sweep.
            let gone = match target.try_exists() {
                Ok(present) => !present,
                Err(e) => {
                    tracing::trace!(link = %link.display(), error = %e, "sqlite.alias_target_unknown");
                    continue;
                }
            };
            if gone && let Err(e) = remove_link(&link) {
                tracing::trace!(link = %link.display(), error = %e, "sqlite.alias_left_for_later");
            }
        }
    }

    /// A junction's substitute name (its `\??\` prefix included), or None when `link` is not a junction (or doesn't
    /// exist).
    fn read_mount_point(link: &Path) -> io::Result<Option<Vec<u16>>> {
        let name = nul_terminated(link.as_os_str().encode_wide());
        // SAFETY: `name` is NUL-terminated and lives for the call; the handle is closed below in every path.
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::NotFound { Ok(None) } else { Err(e) };
        }
        let mut buf = vec![0u8; MAXIMUM_REPARSE_DATA_BUFFER_SIZE];
        let mut returned = 0u32;
        // SAFETY: an open handle; `buf` is the output buffer, and its length is the size given.
        let ok = unsafe {
            DeviceIoControl(
                handle,
                FSCTL_GET_REPARSE_POINT,
                std::ptr::null(),
                0,
                buf.as_mut_ptr().cast(),
                u32::try_from(buf.len()).map_err(io::Error::other)?,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        let error = (ok == 0).then(io::Error::last_os_error);
        close(handle);
        if let Some(e) = error {
            // Not a reparse point at all: not a junction.
            return if e.raw_os_error() == Some(i32::try_from(ERROR_NOT_A_REPARSE_POINT).unwrap_or(-1)) {
                Ok(None)
            } else {
                Err(e)
            };
        }
        let len = usize::try_from(returned).map_err(io::Error::other)?;
        let data = buf.get(..len).ok_or_else(|| io::Error::other("the reparse data is longer than its buffer"))?;
        Ok(parse_mount_point(data))
    }

    /// The substitute name of a mount point's reparse data (`REPARSE_DATA_BUFFER`): the tag, the length, then the
    /// offsets and lengths of the two names, and the names' units (the offsets are from the names' buffer, in bytes).
    fn parse_mount_point(data: &[u8]) -> Option<Vec<u16>> {
        let tag = u32::from_le_bytes(data.get(0..4)?.try_into().ok()?);
        if tag != IO_REPARSE_TAG_MOUNT_POINT {
            return None;
        }
        let offset = usize::from(u16::from_le_bytes(data.get(8..10)?.try_into().ok()?));
        let len = usize::from(u16::from_le_bytes(data.get(10..12)?.try_into().ok()?));
        let bytes = data.get(16 + offset..16 + offset + len)?;
        let (pairs, _) = bytes.as_chunks::<2>();
        Some(pairs.iter().map(|&[lo, hi]| u16::from_le_bytes([lo, hi])).collect())
    }

    /// Makes the junction `link` with the substitute name and the print name (the folder's own units). The folder is
    /// created first and removed again if the reparse data can't be set.
    fn make_link(link: &Path, substitute: &[u16], print: &[u16]) -> io::Result<()> {
        let name = nul_terminated(link.as_os_str().encode_wide());
        // SAFETY: `name` is NUL-terminated and lives for the call.
        if unsafe { CreateDirectoryW(name.as_ptr(), std::ptr::null()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let result = set_reparse(&name, substitute, print);
        if result.is_err() {
            // SAFETY: `name` is NUL-terminated; the folder was just made, and is empty.
            if unsafe { RemoveDirectoryW(name.as_ptr()) } == 0 {
                crate::diag::failure("remove_link_folder", &std::io::Error::last_os_error().to_string());
            }
        }
        result
    }

    fn set_reparse(name: &[u16], substitute: &[u16], print: &[u16]) -> io::Result<()> {
        // The names as the buffer holds them: each NUL-terminated, the print name after the substitute name.
        let mut names: Vec<u16> = substitute.to_vec();
        names.push(0);
        let print_offset = names.len() * 2;
        names.extend_from_slice(print);
        names.push(0);
        let path_bytes: Vec<u8> = names.iter().flat_map(|u| u.to_le_bytes()).collect();
        let data_len = 8 + path_bytes.len();
        let mut buf = Vec::with_capacity(8 + data_len);
        buf.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
        buf.extend_from_slice(&u16::try_from(data_len).map_err(io::Error::other)?.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes()); // substitute name offset
        buf.extend_from_slice(&u16::try_from(substitute.len() * 2).map_err(io::Error::other)?.to_le_bytes());
        buf.extend_from_slice(&u16::try_from(print_offset).map_err(io::Error::other)?.to_le_bytes());
        buf.extend_from_slice(&u16::try_from(print.len() * 2).map_err(io::Error::other)?.to_le_bytes());
        buf.extend_from_slice(&path_bytes);
        // SAFETY: `name` is NUL-terminated; the handle is closed below; `buf` is the input, with its length given.
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut returned = 0u32;
        // SAFETY: an open handle; the input buffer and its length are `buf`'s.
        let ok = unsafe {
            DeviceIoControl(
                handle,
                FSCTL_SET_REPARSE_POINT,
                buf.as_ptr().cast(),
                u32::try_from(buf.len()).map_err(io::Error::other)?,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        let error = (ok == 0).then(io::Error::last_os_error);
        close(handle);
        error.map_or(Ok(()), Err)
    }

    /// Removes the junction `link` (its folder is not touched).
    fn remove_link(link: &Path) -> io::Result<()> {
        let name = nul_terminated(link.as_os_str().encode_wide());
        // SAFETY: `name` is NUL-terminated and lives for the call.
        if unsafe { RemoveDirectoryW(name.as_ptr()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn close(handle: HANDLE) {
        // SAFETY: the handle came from a successful CreateFileW and is closed once, here.
        if unsafe { CloseHandle(handle) } == 0 {
            crate::diag::failure("close_link_handle", &std::io::Error::last_os_error().to_string());
        }
    }

    fn nul_terminated(units: impl Iterator<Item = u16>) -> Vec<u16> {
        let mut v: Vec<u16> = units.collect();
        v.push(0);
        v
    }

    #[cfg(test)]
    mod tests {
        use super::{NT_PREFIX, alias_under, make_link, sweep};
        use crate::names::path_buf;
        use std::os::windows::ffi::OsStrExt;

        /// A folder with a lone surrogate in its name (WTF-8 `ED A0 80`), in `parent`.
        fn odd_folder(parent: &std::path::Path, name: &[u8]) -> std::path::PathBuf {
            let folder = parent.join(path_buf(name));
            std::fs::create_dir_all(&folder).unwrap();
            folder
        }

        // A file made through the alias is in the folder; a second request reuses the same junction.
        #[test]
        fn a_folder_without_a_utf8_name_is_reached_through_an_alias() {
            let dir = crate::testing::run_folder("scratch_platform", "alias").unwrap();
            let folder = odd_folder(&dir, b"cat\xED\xA0\x80");
            let root = dir.join("aliases");
            let link = alias_under(&root, &folder).unwrap();
            assert!(link.to_str().is_some(), "{}", link.display());
            std::fs::write(link.join("made-through-it.txt"), b"x").unwrap();
            assert!(folder.join("made-through-it.txt").exists());
            assert_eq!(alias_under(&root, &folder).unwrap(), link, "the same junction is reused");
            crate::testing::remove_tree(&dir);
        }

        // A junction whose folder is gone is swept by the next alias made in its folder.
        #[test]
        fn a_stale_alias_is_swept() {
            let dir = crate::testing::run_folder("scratch_platform", "stale").unwrap();
            let root = dir.join("aliases");
            let gone = odd_folder(&dir, b"gone\xED\xA0\x80");
            let stale = alias_under(&root, &gone).unwrap();
            std::fs::remove_dir_all(&gone).unwrap();
            let kept = odd_folder(&dir, b"kept\xED\xA0\x80");
            let kept_link = alias_under(&root, &kept).unwrap();
            assert!(kept_link.symlink_metadata().is_ok(), "{} was not made", kept_link.display());
            assert!(stale.symlink_metadata().is_err(), "{} is still there", stale.display());
            crate::testing::remove_tree(&dir);
        }

        // A junction whose target can't be checked (a name past the 255 units NTFS keeps, so its stat fails and is not
        // NotFound) is not known to be gone: the sweep leaves it for a later one.
        #[test]
        fn a_junction_whose_target_cannot_be_checked_is_left() {
            let dir =
                std::path::absolute(crate::testing::run_folder("scratch_platform", "unchecked").unwrap()).unwrap();
            let root = dir.join("aliases");
            std::fs::create_dir_all(&root).unwrap();
            let target = dir.join("x".repeat(300));
            let units: Vec<u16> = target.as_os_str().encode_wide().collect();
            let substitute: Vec<u16> = NT_PREFIX.iter().copied().chain(units.iter().copied()).collect();
            let link = root.join("stuck");
            make_link(&link, &substitute, &units).unwrap();
            sweep(&root);
            assert!(link.symlink_metadata().is_ok(), "a link whose target can't be checked is kept");
            crate::testing::remove_tree(&dir);
        }

        // An empty folder left where the alias goes (an interrupted make: the folder made, the link not yet set) is removed
        // and made into the alias.
        #[test]
        fn an_empty_folder_an_interrupted_make_left_is_made_into_the_alias() {
            let dir = crate::testing::run_folder("scratch_platform", "interrupted").unwrap();
            let folder = odd_folder(&dir, b"half\xED\xA0\x80");
            let root = dir.join("aliases");
            let link = alias_under(&root, &folder).unwrap();
            std::fs::remove_dir(&link).unwrap();
            std::fs::create_dir_all(&link).unwrap();
            assert_eq!(alias_under(&root, &folder).unwrap(), link, "the leftover is made into the alias");
            std::fs::write(link.join("made.txt"), b"x").unwrap();
            assert!(folder.join("made.txt").exists());
            crate::testing::remove_tree(&dir);
        }

        // The alias may point at a folder on another volume than the alias's own: the target is in the temp folder, and
        // the test folder is under `PG_TEST_DIR`. With `PG_TEST_DIR` on another volume the alias crosses volumes; without
        // it both are on the system drive, and the assertions hold there too. CI sets no `PG_TEST_DIR`, so CI runs that
        // single-volume case.
        #[test]
        fn an_alias_can_point_at_a_folder_on_another_volume() {
            let dir = crate::testing::run_folder("scratch_platform", "volume").unwrap();
            let temp = crate::testing::run_folder_on_system_temp("alias").unwrap();
            let folder = odd_folder(&temp, b"pg-alias-\xED\xA0\x80");
            let link = alias_under(&dir.join("aliases"), &folder).unwrap();
            std::fs::write(link.join("across.txt"), b"x").unwrap();
            assert!(folder.join("across.txt").exists());
            crate::testing::remove_tree(&temp);
            crate::testing::remove_tree(&dir);
        }
    }
}

/// On Unix, the alias of a folder whose name has no UTF-8 form: a symbolic link to it, in the alias folder, named by the hash
/// of its bytes. A symbolic link needs no privilege, and its target is the folder's own bytes.
#[cfg(unix)]
mod unix {
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;
    use std::path::{Path, PathBuf};

    /// The symbolic link at `root\<hash of the folder's bytes>` to `folder`, made or reused. `root` must have a UTF-8 path,
    /// since SQLite is given `root\...` as text. Links in `root` whose folder is gone are removed first. A path of that name
    /// that is not a link is an error, not replaced.
    pub(super) fn alias_under(root: &Path, folder: &Path) -> io::Result<PathBuf> {
        if root.to_str().is_none() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "the alias folder has no UTF-8 path"));
        }
        let target = std::path::absolute(folder)?;
        if !target.is_dir() {
            return Err(io::Error::new(io::ErrorKind::NotFound, format!("{}: no such folder", target.display())));
        }
        std::fs::create_dir_all(root)?;
        sweep(root);
        let link = root.join(format!("{:016x}", crate::drive::stable_hash(target.as_os_str().as_bytes())));
        match std::fs::symlink_metadata(&link) {
            Ok(meta) if meta.file_type().is_symlink() => {
                if std::fs::read_link(&link)? == target {
                    return Ok(link);
                }
                std::fs::remove_file(&link)?;
            }
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{}: is not an alias", link.display()),
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        symlink(&target, &link)?;
        Ok(link)
    }

    /// Removes the links in `root` whose folder is gone. Best-effort: a link that can't be removed is left for a later sweep.
    fn sweep(root: &Path) {
        let Ok(entries) = std::fs::read_dir(root) else { return };
        for entry in entries.flatten() {
            let link = entry.path();
            let is_link = std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink());
            if is_link
                && !link.exists()
                && let Err(err) = std::fs::remove_file(&link)
            {
                crate::diag::failure("alias_left_behind", &format!("{}: {err}", link.display()));
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::openable_folder;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn a_folder_with_a_utf8_name_is_used_as_it_is() {
        let base = crate::testing::run_folder("scratch_platform", "openable-utf8").unwrap();
        let folder = base.join("plain");
        std::fs::create_dir_all(&folder).unwrap();
        let aliases = base.join("aliases");
        assert_eq!(openable_folder(&folder, &aliases).unwrap(), folder);
        assert!(!aliases.exists(), "nothing is made in the alias folder for it");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_folder_with_no_utf8_name_is_reached_through_a_link_in_the_aliases() {
        let base = crate::testing::run_folder("scratch_platform", "openable-odd").unwrap();
        let folder = base.join(OsString::from_vec(b"odd-\xFF".to_vec()));
        std::fs::create_dir_all(&folder).unwrap();
        let aliases = base.join("aliases");
        let alias = openable_folder(&folder, &aliases).unwrap();
        assert_ne!(alias, folder, "SQLite can't name the folder: it is reached through an alias");
        assert!(alias.starts_with(&aliases));
        assert!(alias.to_str().is_some(), "the alias has a UTF-8 path");
        std::fs::write(alias.join("probe.txt"), b"x").unwrap();
        assert!(folder.join("probe.txt").exists(), "the alias leads to the folder");
        assert_eq!(openable_folder(&folder, &aliases).unwrap(), alias, "the same link is reused");
        std::fs::remove_dir_all(&base).unwrap();
    }
}

#[cfg(test)]
mod length_tests {
    use super::units_fit;

    // The limit is `MAX_PATH` less its NUL: a path and a name whose units sum to 259 fit, 260 do not.
    #[test]
    fn a_path_with_its_longest_name_fits_up_to_259_units() {
        assert!(units_fit(259 - 35, 35));
        assert!(!units_fit(260 - 35, 35));
        assert!(units_fit(0, 0));
    }
}

#[cfg(test)]
mod attach_uri_tests {
    use super::{AttachMode, uri_for};

    /// A drive path: the three slashes, the drive's colon kept, and a space percent-encoded.
    #[test]
    fn a_drive_path_is_a_file_uri_with_the_mode() {
        assert_eq!(
            uri_for(b"D:/GitHub/a b/c.sqlite.replaced", AttachMode::Ro),
            b"file:///D:/GitHub/a%20b/c.sqlite.replaced?mode=ro".to_vec()
        );
    }

    /// A Unix absolute path: the path's own leading slash follows the two of the authority.
    #[test]
    fn a_unix_path_keeps_its_leading_slash() {
        assert_eq!(uri_for(b"/tmp/catalog.sqlite", AttachMode::Rw), b"file:///tmp/catalog.sqlite?mode=rw".to_vec());
    }

    /// The characters that would end the path in a URI are percent-encoded: `?`, `#` and `%` itself.
    #[test]
    fn uri_delimiters_in_a_name_are_percent_encoded() {
        assert_eq!(uri_for(b"/t/a?b#c%d.sqlite", AttachMode::Ro), b"file:///t/a%3Fb%23c%25d.sqlite?mode=ro".to_vec());
    }

    /// Non-ASCII bytes are percent-encoded byte by byte (the UTF-8 of `é` is two bytes).
    #[test]
    fn non_ascii_bytes_are_percent_encoded_by_byte() {
        assert_eq!(uri_for("D:/é.sqlite".as_bytes(), AttachMode::Ro), b"file:///D:/%C3%A9.sqlite?mode=ro".to_vec());
    }

    /// A UNC path keeps its two leading slashes in the path after `file:`, so the server is the authority.
    #[test]
    fn a_unc_path_takes_the_server_as_its_authority() {
        assert_eq!(
            uri_for(b"//server/share/c.sqlite", AttachMode::Ro),
            b"file://server/share/c.sqlite?mode=ro".to_vec()
        );
    }

    /// A relative path has no authority and is written as it is.
    #[test]
    fn a_relative_path_is_written_as_it_is() {
        assert_eq!(uri_for(b"data/c.sqlite", AttachMode::Ro), b"file:data/c.sqlite?mode=ro".to_vec());
    }
}
