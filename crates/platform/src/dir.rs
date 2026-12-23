//! Directory listings: each entry's name, kind, identity, size and last write time, a block at a time. On Windows
//! this is NTFS's `FileIdBothDirectoryInfo`, which gives each file's identity with the listing: no file is opened, and
//! no administrator rights are needed. On Linux it is `readdir` on the folder opened with `O_NOATIME`, elsewhere on Unix
//! `std::fs::read_dir`, with the identity from the metadata. The library decides which entries it keeps. A listing leaves
//! the folder's last-access time alone where the file system lets the open ask (`file::open_folder_keep_times`), as a read
//! of an original does; the folder dialog's listing ([`folders_in`]) is the user's own, and updates it.

#![expect(unsafe_code, reason = "FFI: the Windows directory and handle calls, and libc's statfs and ioctl on Unix")]
//!
//! The facts about the volume a folder is on are here too ([`RootFacts`], [`fs_type`]): the scanner decides from them
//! which folders it accepts, and why it refuses one (`crates/scan/src/refusal.rs`).

#[cfg(windows)]
use crate::native::NativePath;
#[cfg(windows)]
use crate::native::SEP;
use crate::native::Unit;
use pg_model::containers::MapExt as _;
use std::io;

mod listing;
pub use listing::{Entry, ListCounts};

/// The folders in `dir`, by name, sorted (a folder's name is kept exactly: the path is the listing's own): the in-app
/// folder dialog's listing. An error when `dir` can't be read, or one of its entries can't.
pub fn folders_in(dir: &std::path::Path) -> io::Result<Vec<std::path::PathBuf>> {
    let mut folders = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            folders.push(entry.path());
        }
    }
    folders.sort();
    Ok(folders)
}

/// The identity of each entry in `paths` (a file, or a folder, which is a directory's identity), in their order: the file
/// ID its folder's listing gives it (NTFS's `FileIdBothDirectoryInfo`, the identity the import orders its reads by; the
/// inode on Unix). Each folder is listed once for the paths in it. An error when a path names no entry its folder lists
/// (a gone path is `NotFound`), or a folder can't be read.
pub fn file_ids(paths: &[std::path::PathBuf]) -> io::Result<Vec<u64>> {
    // Ordered maps (not hashed): a clippy-banned hash map is randomly seeded, and these keys are ordered anyway.
    let mut listed: std::collections::BTreeMap<&std::path::Path, std::collections::BTreeMap<std::ffi::OsString, u64>> =
        std::collections::BTreeMap::new();
    let mut ids = Vec::with_capacity(paths.len());
    for path in paths {
        let folder = match path.parent() {
            Some(folder) if !folder.as_os_str().is_empty() => folder,
            _ => std::path::Path::new("."),
        };
        let folder_ids = match listed.entry(folder) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert(file_ids_in(folder)?),
        };
        let name = path.file_name().ok_or_else(|| io::Error::other(format!("{} names no entry", path.display())))?;
        let id = folder_ids.get(name).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, format!("{} is not in its folder", path.display()))
        })?;
        ids.push(*id);
    }
    Ok(ids)
}

/// The identity of the one entry at `path` (a file, or a folder), not following a link: the file ID its folder's listing
/// gives it ([`file_ids`]), read from the entry itself with one open for its attributes (NTFS's file reference, from
/// `GetFileInformationByHandle`; the inode of `lstat` on Unix), so no folder is listed: the answer for one name in a
/// folder of any size. An error when the path names no entry (`NotFound`, the entry or its folder gone) or the entry
/// can't be opened.
pub fn file_id(path: &std::path::Path) -> io::Result<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle,
            OPEN_EXISTING,
        };
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated and outlives the call; the null pointers are optional arguments. Only the
        // attributes are asked for, and a reparse point is opened itself (its target is not followed).
        let h = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a handle just opened, owned by nothing else; the `OwnedHandle` closes it.
        let handle = unsafe { OwnedHandle::from_raw_handle(h) };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: an open handle; `info` is the struct the call fills.
        if unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &raw mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow))
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(std::fs::symlink_metadata(path)?.ino())
    }
}

/// The entries directly in `folder`, files and folders, by name, each with its file ID (see [`file_ids`]).
fn file_ids_in(folder: &std::path::Path) -> io::Result<std::collections::BTreeMap<std::ffi::OsString, u64>> {
    let mut lister = Lister::new();
    let dir = lister.open(&crate::names::units_of(&crate::names::canonical_of(folder)))?;
    let mut ids = std::collections::BTreeMap::new();
    // The callback never breaks, so a listing that breaks is a bug: it is an error, not a partial list.
    if lister
        .each(&dir, |e| {
            ids.put(crate::names::os_name(&crate::names::name_from_native(e.name)), e.file_id);
            std::ops::ControlFlow::Continue(())
        })?
        .is_break()
    {
        return Err(io::Error::other("a listing that never breaks was cut short"));
    }
    Ok(ids)
}

/// Which checks a folder of this system takes before it is scanned for its identities: the facts there are to decide
/// from. Stated here, as [`crate::native::PATH_RULES`] is, so the scanner's policy names no platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootCheck {
    /// Windows: the drive, the link, the real location and the file system ([`RootFacts`], [`SystemFacts`]).
    Ntfs,
    /// Linux: the file system's type ([`fs_type`]), of the root and of each mount under it.
    FsType,
    /// Any other system: no identity is checked, so nothing is scanned.
    Unsupported,
}

/// The checks this system's folders take.
pub const ROOT_CHECK: RootCheck = if cfg!(windows) {
    RootCheck::Ntfs
} else if cfg!(target_os = "linux") {
    RootCheck::FsType
} else {
    RootCheck::Unsupported
};

/// What kind of drive a volume is (`GetDriveTypeW`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveType {
    /// A fixed local disk, the only kind the scanner takes.
    Fixed,
    /// A removable drive, such as a memory card or a USB stick.
    Removable,
    /// A network drive.
    Remote,
    /// Anything else: an optical drive, a RAM disk, no root, or a type the system doesn't know.
    Other,
}

/// The facts the Windows checks read, one call each, behind a trait so the decision is tested with fakes. `Handle` is a
/// folder opened without following a link.
pub trait RootFacts {
    /// An open folder, as [`RootFacts::open`] gives it.
    type Handle;
    /// The volume root of `path`, with its separator (`GetVolumePathNameW`).
    fn volume_root(&self, path: &[Unit]) -> io::Result<Vec<Unit>>;
    /// The kind of drive a volume root is (`GetDriveTypeW`).
    fn drive_type(&self, volume_root: &[Unit]) -> DriveType;
    /// `path` opened for its attributes, without following a link (`FILE_FLAG_OPEN_REPARSE_POINT`).
    fn open(&self, path: &[Unit]) -> io::Result<Self::Handle>;
    /// Whether the handle's folder is a reparse point (a link, or a mount).
    fn is_reparse_point(&self, handle: &Self::Handle) -> io::Result<bool>;
    /// The path the handle really names, in the verbatim form (`GetFinalPathNameByHandleW`).
    fn final_path(&self, handle: &Self::Handle) -> io::Result<Vec<Unit>>;
    /// The file system's name (`GetVolumeInformationByHandleW`), such as `NTFS`.
    fn file_system(&self, handle: &Self::Handle) -> io::Result<String>;
}

/// A caution about where a folder is, for the log at startup. Neither stops anything: the catalog works on either, but
/// these are the places its files are at risk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caution {
    /// The folder's drive is a network drive (`GetDriveType`): SQLite's locks and write-ahead log are not reliable over
    /// one.
    NetworkDrive,
    /// The folder lies under one a sync client keeps (`OneDrive`, `Dropbox`): the client can lock or move its files while
    /// the catalog is open.
    SyncFolder(&'static str),
    /// The folder's file system is one whose inode numbers are not stable (Linux: NFS, SMB, FAT, exFAT; see [`FsKind`]).
    FileSystem(FsKind),
}

/// The caution for `folder`, if any: a folder under a sync client's root (the roots come from `env`: `OneDrive` and its
/// variants, and `%USERPROFILE%\Dropbox`) first, then a network drive. `None` for an ordinary folder, and when the folder
/// can't be read.
pub fn folder_caution(folder: &std::path::Path, env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<Caution> {
    let caution = match sync_folder(folder, &env) {
        Some(name) => Some(Caution::SyncFolder(name)),
        None => system_caution(&crate::names::units_of(&crate::names::canonical_of(folder))),
    };
    tracing::trace!(folder = %folder.display(), caution = ?caution, "a folder's caution");
    caution
}

/// The system's caution for a folder's units: on Windows its drive is a network drive (`GetDriveType`).
#[cfg(windows)]
fn system_caution(units: &[Unit]) -> Option<Caution> {
    let facts = SystemFacts;
    let volume = match facts.volume_root(units) {
        Ok(volume) => volume,
        Err(e) => {
            tracing::trace!(error = %e, "a folder's caution: its volume root is unknown");
            return None;
        }
    };
    (facts.drive_type(&volume) == DriveType::Remote).then_some(Caution::NetworkDrive)
}

/// The system's caution for a folder's units: on Linux its file system is one the scanner refuses for its inode numbers
/// (NFS, SMB, FAT, exFAT). The pseudo file systems are not cautioned: nothing is stored under them.
#[cfg(not(windows))]
fn system_caution(units: &[Unit]) -> Option<Caution> {
    let fs = match fs_type(units) {
        Ok(fs) => fs,
        Err(e) => {
            tracing::trace!(error = %e, "a folder's caution: its file system is unknown");
            return None;
        }
    };
    match fs_kind(fs)? {
        FsKind::Pseudo(_) => None,
        kind => Some(Caution::FileSystem(kind)),
    }
}

/// The sync client's name when `folder` is under one of its roots, else `None`. Compared without case, with `\` and `/`
/// alike, as Windows paths are.
pub fn sync_folder(folder: &std::path::Path, env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<&'static str> {
    const ONE_DRIVE: [&str; 3] = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"];
    if ONE_DRIVE.iter().any(|var| env(var).is_some_and(|root| under(folder, &root))) {
        return Some("OneDrive");
    }
    crate::dirs::user_folder(&env)
        .map(|home| home.join("Dropbox"))
        .filter(|dropbox| under(folder, dropbox.as_os_str()))
        .map(|_| "Dropbox")
}

/// Whether `folder` is `root` or lies under it, compared as Windows compares paths.
fn under(folder: &std::path::Path, root: &std::ffi::OsStr) -> bool {
    let fold = |p: &std::ffi::OsStr| p.to_string_lossy().to_lowercase().replace('/', "\\");
    let root = fold(root);
    let root = root.trim_end_matches('\\');
    if root.is_empty() {
        return false;
    }
    let folder = fold(folder.as_os_str());
    folder == root || folder.starts_with(&format!("{root}\\"))
}

/// The system's own facts: Win32's on Windows. Elsewhere ([`ROOT_CHECK`] is not [`RootCheck::Ntfs`]) none can be read,
/// and each call says so.
pub struct SystemFacts;

/// No Win32 off Windows: every fact is unsupported, and no drive is a fixed one.
#[cfg(not(windows))]
impl RootFacts for SystemFacts {
    type Handle = ();

    fn volume_root(&self, _path: &[Unit]) -> io::Result<Vec<Unit>> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "not supported on this platform"))
    }

    fn drive_type(&self, _volume_root: &[Unit]) -> DriveType {
        DriveType::Other
    }

    fn open(&self, _path: &[Unit]) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "not supported on this platform"))
    }

    fn is_reparse_point(&self, _handle: &()) -> io::Result<bool> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "not supported on this platform"))
    }

    fn final_path(&self, _handle: &()) -> io::Result<Vec<Unit>> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "not supported on this platform"))
    }

    fn file_system(&self, _handle: &()) -> io::Result<String> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "not supported on this platform"))
    }
}

#[cfg(windows)]
impl RootFacts for SystemFacts {
    type Handle = std::os::windows::io::OwnedHandle;

    fn volume_root(&self, path: &[Unit]) -> io::Result<Vec<Unit>> {
        crate::volume::volume_root(path)
    }

    fn drive_type(&self, volume_root: &[Unit]) -> DriveType {
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        // `GetDriveTypeW`'s values, from windows-sys (its `Win32_System_WindowsProgramming` feature, which the workspace takes).
        use windows_sys::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOTE, DRIVE_REMOVABLE};
        let mut wide = NativePath::default();
        wide.set_plain(&[volume_root]);
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        match unsafe { GetDriveTypeW(wide.units().as_ptr()) } {
            DRIVE_FIXED => DriveType::Fixed,
            DRIVE_REMOVABLE => DriveType::Removable,
            DRIVE_REMOTE => DriveType::Remote,
            _ => DriveType::Other,
        }
    }

    fn open(&self, path: &[Unit]) -> io::Result<Self::Handle> {
        use std::os::windows::io::FromRawHandle;
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        };
        // The drive root needs its separator, as `Lister::open` gives it.
        let mut wide = NativePath::default();
        wide.set(&[path, &[SEP]]);
        // SAFETY: `wide` is NUL-terminated and outlives the call; the null pointers are optional arguments.
        let h = unsafe {
            CreateFileW(
                wide.units().as_ptr(),
                FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a handle just opened, owned by nothing else; the `OwnedHandle` closes it.
        Ok(unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(h) })
    }

    fn is_reparse_point(&self, handle: &Self::Handle) -> io::Result<bool> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, GetFileInformationByHandle,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: an open handle; `info` is the struct the call fills.
        if unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0)
    }

    fn final_path(&self, handle: &Self::Handle) -> io::Result<Vec<Unit>> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
        let mut out: Vec<Unit> = vec![0; 512];
        loop {
            let len = u32::try_from(out.len()).map_err(io::Error::other)?;
            // SAFETY: an open handle; `out` is writable for its length.
            let n = unsafe { GetFinalPathNameByHandleW(handle.as_raw_handle(), out.as_mut_ptr(), len, 0) };
            if n == 0 {
                return Err(io::Error::last_os_error());
            }
            // The length without the NUL when it fits; otherwise the length needed, with the NUL.
            if pg_model::num::index(n) < out.len() {
                out.truncate(pg_model::num::index(n));
                return Ok(out);
            }
            out.resize(pg_model::num::index(n) + 1, 0);
        }
    }

    fn file_system(&self, handle: &Self::Handle) -> io::Result<String> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationByHandleW;
        let mut volume = [0; 261];
        let mut fs = [0; 64];
        let (volume_len, fs_len) = (
            u32::try_from(volume.len()).map_err(io::Error::other)?,
            u32::try_from(fs.len()).map_err(io::Error::other)?,
        );
        // SAFETY: an open handle; both buffers are writable for their lengths; the other out-pointers are optional.
        let ok = unsafe {
            GetVolumeInformationByHandleW(
                handle.as_raw_handle(),
                volume.as_mut_ptr(),
                volume_len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs.as_mut_ptr(),
                fs_len,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(String::from_utf16_lossy(&until_nul(&fs)))
    }
}

/// The units before the first NUL.
#[cfg(windows)]
fn until_nul(units: &[Unit]) -> Vec<Unit> {
    units.iter().copied().take_while(|&u| u != 0).collect()
}

/// A file system the Linux checks refuse, by kind (`fs_kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsKind {
    /// A network file system (NFS).
    Nfs,
    /// A file share (SMB, CIFS).
    Smb,
    /// FAT.
    Fat,
    /// exFAT.
    ExFat,
    /// A pseudo file system, by its name: the kernel's own entries, not files.
    Pseudo(&'static str),
}

impl FsKind {
    /// The file system's name, for a message.
    pub fn name(self) -> &'static str {
        match self {
            FsKind::Nfs => "NFS",
            FsKind::Smb => "SMB",
            FsKind::Fat => "FAT",
            FsKind::ExFat => "exFAT",
            FsKind::Pseudo(name) => name,
        }
    }
}

/// The `f_type` magic numbers refused. The network file systems (kernel `uapi/linux/magic.h`) hand out inode numbers
/// from the server. FAT (`vfat` and `msdos`, which share `MSDOS_SUPER_MAGIC`) and exFAT store no inode numbers: the
/// kernel derives each from where the entry is found while the volume is mounted, so a file's number is not the same
/// after the volume is mounted again, and the catalog would see every file as new. The pseudo file systems are the
/// kernel's own entries, not files: a scan of `/proc` reads process state, and `/sys`'s entries are attributes. The
/// numbers of the pseudo ones were read with `stat -f` on the kernel this was built on (7.0). `devtmpfs` is not here:
/// it reports tmpfs's number, which is accepted.
const FS_TYPES: &[(i64, FsKind)] = &[
    (0x6969, FsKind::Nfs),
    (0x517B, FsKind::Smb),
    (0xFF53_4D42, FsKind::Smb),
    (0xFE53_4D42, FsKind::Smb),
    (0x4D44, FsKind::Fat),
    (0x2011_BAB0, FsKind::ExFat),
    (0x9FA0, FsKind::Pseudo("proc")),
    (0x6265_6572, FsKind::Pseudo("sysfs")),
    (0x1CD1, FsKind::Pseudo("devpts")),
    (0x6367_7270, FsKind::Pseudo("cgroup2")),
    (0x6462_6720, FsKind::Pseudo("debugfs")),
    (0x7472_6163, FsKind::Pseudo("tracefs")),
    (0x7363_6673, FsKind::Pseudo("securityfs")),
    (0xCAFE_4A11, FsKind::Pseudo("bpf")),
    (0x6165_676C, FsKind::Pseudo("pstore")),
    (0x6265_6570, FsKind::Pseudo("configfs")),
];

/// The refused kind of the file system with `f_type`, `None` for every other type.
pub fn fs_kind(f_type: i64) -> Option<FsKind> {
    FS_TYPES.iter().find(|(magic, _)| *magic == f_type).map(|(_, kind)| *kind)
}

/// The local file systems the Linux scan accepts, by `f_type` and name. The check is an allow list, so a file system not
/// here is refused by name, and a server or a FUSE file system (whose inode numbers can change per mount, and whose dead
/// server can hang the walk) is never read by accident (RV-0870). Each has a stable inode number for a file on the volume.
/// `ntfs3` (the kernel's NTFS driver) is the only NTFS accepted; `fuseblk` (ntfs-3g) is refused, because telling its
/// device is NTFS needs a raw read this check does not make.
const LOCAL_FS_TYPES: &[(i64, &str)] = &[
    (0xEF53, "ext2/3/4"),
    (0x9123_683E, "btrfs"),
    (0x5846_5342, "XFS"),
    (0xF2F5_2010, "F2FS"),
    (0xCA45_1A4E, "bcachefs"),
    (0x2FC1_2FC1, "ZFS"),
    (0x5346_544E, "NTFS"),
    (0x794C_7630, "overlayfs"),
];

/// The file systems with no disk the scanner reads (D-L28), refused as an unsupported drive: tmpfs is memory, not a disk
/// (c); 9p is WSL's drvfs, a Windows drive whose disk identity this check does not verify, so it is refused until that
/// identity is verified (b). They are on neither list: [`is_local_fs`] is false for them, and [`fs_kind`] has no kind for
/// them. This table is the one place 9p is decided.
const NO_DISK_FS_TYPES: &[(i64, &str)] = &[(0x0102_1994, "tmpfs"), (0x0102_1997, "9p")];

/// Whether the file system with `f_type` is one with no disk the scanner reads (`NO_DISK_FS_TYPES`).
pub fn is_no_disk_fs(f_type: i64) -> bool {
    NO_DISK_FS_TYPES.iter().any(|(magic, _)| *magic == f_type)
}

/// Whether the file system with `f_type` is on the allow list (`LOCAL_FS_TYPES`).
pub fn is_local_fs(f_type: i64) -> bool {
    LOCAL_FS_TYPES.iter().any(|(magic, _)| *magic == f_type)
}

/// The name of the file system with `f_type` for a message: its kind's name when the deny list has it, `fuseblk` for a
/// FUSE mount (ntfs-3g, which the scanner refuses on purpose: RV-0870), else its type number.
pub fn fs_name(f_type: i64) -> String {
    match fs_kind(f_type) {
        Some(kind) => kind.name().to_string(),
        None if f_type == 0x6573_5546 => "fuseblk".to_string(),
        None => format!("type 0x{f_type:X}"),
    }
}

/// The `f_type` of the file system holding `path` (`statfs`), the fact the Linux checks read ([`RootCheck::FsType`]).
/// Elsewhere there is none to read, and the call says so. `f_type` is `i64` on 64-bit Linux, where the conversion below
/// is the identity, so the lint is allowed rather than the conversion dropped (it is needed on 32-bit).
#[cfg(target_os = "linux")]
#[expect(clippy::useless_conversion, reason = "the identity on 64-bit Linux, where f_type is i64; needed on 32-bit")]
pub fn fs_type(path: &[Unit]) -> io::Result<i64> {
    let c = std::ffi::CString::new(path).map_err(|_| io::Error::other("the path has a NUL"))?;
    let mut st = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `c` is NUL-terminated and outlives the call; `st` is what the call fills when it returns 0.
    if unsafe { libc::statfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statfs returned 0, so it filled `st`.
    Ok(i64::from(unsafe { st.assume_init() }.f_type))
}

/// No `statfs` type to read off Linux.
#[cfg(not(target_os = "linux"))]
pub fn fs_type(_path: &[Unit]) -> io::Result<i64> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "not supported on this platform"))
}

#[cfg(unix)]
pub use unix::{Dir, Lister};
#[cfg(windows)]
pub use windows::{Dir, Lister};

#[cfg(windows)]
mod windows {
    use super::listing::{Entry, ListCounts};
    use crate::native::{NativePath, SEP, Unit};
    use std::io;
    use std::ops::ControlFlow;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_FILES, HANDLE};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ID_BOTH_DIR_INFO, FILE_ID_INFO,
        FileIdBothDirectoryInfo, FileIdInfo, GetFileInformationByHandleEx,
    };

    /// An open folder.
    pub struct Dir(HANDLE);

    impl Drop for Dir {
        fn drop(&mut self) {
            // SAFETY: the handle came from a successful open (`Lister::open`), was released to this folder, and is
            // closed only here.
            if unsafe { CloseHandle(self.0) } == 0 {
                crate::diag::failure("close_folder", &io::Error::last_os_error().to_string());
            }
        }
    }

    impl Dir {
        /// The volume's 64-bit serial number (`FileIdInfo`), which with a file ID identifies a file. Its low 32 bits
        /// are the old 32-bit serial, which two volumes can share; the whole value is what the catalog keys on. Read
        /// after the file-system check: `FileIdInfo` fails on FAT32.
        pub fn volume(&self) -> io::Result<u64> {
            let mut info = FILE_ID_INFO::default();
            let size = u32::try_from(std::mem::size_of::<FILE_ID_INFO>()).map_err(io::Error::other)?;
            // SAFETY: an open handle, and `info` is the struct the call fills (its size is the buffer's).
            let ok =
                unsafe { GetFileInformationByHandleEx(self.0, FileIdInfo, std::ptr::from_mut(&mut info).cast(), size) };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(info.VolumeSerialNumber)
        }
    }

    /// What listing a folder needs, kept from one folder to the next, so a listing reuses its buffers.
    pub struct Lister {
        /// The folder's path, as the call is given it.
        wide: NativePath,
        /// The records, as u64s to keep them 8-byte aligned as they must be.
        buf: Vec<u64>,
        /// What this lister has done ([`Lister::counts`]).
        counts: ListCounts,
    }

    impl Default for Lister {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Lister {
        /// A lister with a buffer of its own.
        pub fn new() -> Lister {
            Lister { wide: NativePath::default(), buf: vec![0; 8192], counts: ListCounts::default() }
        }

        /// What this lister has done since it was made: its opens, its buffer reads and the entries it gave.
        pub fn counts(&self) -> ListCounts {
            self.counts
        }

        /// The volume a folder is on: NTFS's 64-bit volume serial number, which is the identity itself. Always there on
        /// NTFS; a folder on another file system is refused before it is listed (`pg_scan`'s checks).
        pub fn folder_volume(&mut self, dir: &Dir) -> io::Result<Option<u64>> {
            self.stable_volume(dir)
        }

        /// The stable identity of the volume a folder is on: its serial. `None` never happens on NTFS.
        pub fn stable_volume(&mut self, dir: &Dir) -> io::Result<Option<u64>> {
            dir.volume().map(Some)
        }

        /// The device a folder is on, as a listing numbers it: none here, where each entry is on the folder's volume.
        pub fn device(&self, _dir: &Dir) -> Option<u64> {
            None
        }

        /// The identity of device `device`, from a path on it. Never called: no entry here carries a device.
        pub fn map_device(&mut self, device: u64, _probe: &[Unit]) -> Option<u64> {
            Some(device)
        }

        /// Open the folder `path` for listing, its last-access time kept (`file::open_folder_keep_times`: a listing
        /// leaves the folder's time as the user's own listings set it). A drive root (`D:`) names the drive's current
        /// folder, so the path is opened with its trailing backslash, and in its verbatim form (`native`), which reaches
        /// a folder whose name ends in a dot and lifts the 260-character limit.
        pub fn open(&mut self, path: &[Unit]) -> io::Result<Dir> {
            use std::os::windows::io::IntoRawHandle;
            self.counts.opens = self.counts.opens.saturating_add(1);
            self.wide.set(&[path, &[SEP]]);
            let folder = crate::file::open_folder_keep_times(&self.wide)?;
            Ok(Dir(folder.into_raw_handle()))
        }

        /// Each entry of the folder, in the order the file system gives them, until the listing ends. `each` may break
        /// the listing: the result is then `Break`, and the entries after the one it broke on are not given.
        pub fn each(
            &mut self,
            dir: &Dir,
            mut each: impl FnMut(Entry<'_>) -> ControlFlow<()>,
        ) -> io::Result<ControlFlow<()>> {
            let len = u32::try_from(std::mem::size_of_val(&self.buf[..])).map_err(io::Error::other)?;
            loop {
                // SAFETY: an open handle, and `buf` is writable for the length given.
                let ok = unsafe {
                    GetFileInformationByHandleEx(dir.0, FileIdBothDirectoryInfo, self.buf.as_mut_ptr().cast(), len)
                };
                if ok == 0 {
                    let err = io::Error::last_os_error();
                    if err.raw_os_error() == Some(ERROR_NO_MORE_FILES.cast_signed()) {
                        return Ok(ControlFlow::Continue(()));
                    }
                    return Err(err);
                }
                self.counts.reads = self.counts.reads.saturating_add(1);
                let base = self.buf.as_ptr().cast::<u8>();
                let mut offset = 0usize;
                loop {
                    // SAFETY: the API filled `buf` with a chain of 8-byte-aligned records linked by NextEntryOffset,
                    // each followed by its FileNameLength bytes of name.
                    let (info, name) = unsafe {
                        let record = base.add(offset);
                        let info = &*record.cast::<FILE_ID_BOTH_DIR_INFO>();
                        let name_ptr = record.add(std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileName));
                        let len = pg_model::num::index(info.FileNameLength) / 2;
                        (info, std::slice::from_raw_parts(name_ptr.cast::<Unit>(), len))
                    };
                    let size = u64::try_from(info.EndOfFile).map_err(io::Error::other)?;
                    let reparse = info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0;
                    self.counts.entries = self.counts.entries.saturating_add(1);
                    let flow = each(Entry {
                        name,
                        folder: info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0,
                        reparse,
                        file_id: info.FileId.cast_unsigned(),
                        size,
                        mtime: info.LastWriteTime,
                        device: None,
                        created: Some(info.CreationTime),
                        attributes: info.FileAttributes,
                        // With the reparse attribute set, EaSize holds the tag (MS-FSCC 2.4.17).
                        reparse_tag: reparse.then_some(info.EaSize),
                    });
                    if flow.is_break() {
                        return Ok(ControlFlow::Break(()));
                    }
                    if info.NextEntryOffset == 0 {
                        break;
                    }
                    offset += pg_model::num::index(info.NextEntryOffset);
                }
            }
        }
    }
}

#[cfg(unix)]
mod unix {
    use super::listing::{Entry, ListCounts};
    use crate::native::Unit;
    use pg_model::containers::{MapExt as _, VacantExt as _};
    use std::collections::btree_map;
    use std::ffi::OsStr;
    use std::io;
    use std::ops::ControlFlow;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    /// An open folder: on Unix, its path (listed by `std::fs::read_dir` when asked) and its device number.
    pub struct Dir {
        path: PathBuf,
        dev: u64,
    }

    /// What listing a folder needs, kept from one folder to the next: the volume identities found so far
    /// (`std::fs::read_dir` holds its own buffer).
    #[derive(Default)]
    pub struct Lister {
        /// The identity each device was given, by its device number: `None` for a device refused (see `Lister::identify`).
        volumes: std::collections::BTreeMap<u64, Option<u64>>,
        /// The device that holds each identity, so a second device with the same one is found.
        claimed: std::collections::BTreeMap<u64, u64>,
        /// What this lister has done ([`Lister::counts`]).
        counts: ListCounts,
    }

    impl Lister {
        /// A lister that has seen no volumes yet.
        pub fn new() -> Lister {
            Lister::default()
        }

        /// What this lister has done since it was made: its opens, its listings, the entries it gave and the entries
        /// that vanished while listed.
        pub fn counts(&self) -> ListCounts {
            self.counts
        }

        /// The device a folder is on, as a listing numbers it (`Entry::device`).
        pub fn device(&self, dir: &Dir) -> Option<u64> {
            Some(dir.dev)
        }

        /// The volume a folder is on, by its stable identity (see `Lister::identify`). `None`: the volume has none, or
        /// another device holds it, so the folder is refused.
        pub fn folder_volume(&mut self, dir: &Dir) -> io::Result<Option<u64>> {
            Ok(self.identify(dir.dev, &dir.path.join("")))
        }

        /// The stable identity of the volume a folder is on (its file system's UUID, or an ext `f_fsid`), `None` when it
        /// has none. Not claimed for the listing: the mount table reads each mount's identity with it, and then refuses
        /// both mounts of two that share one (the duplicate-serial rule), so the result does not depend on their order.
        pub fn stable_volume(&mut self, dir: &Dir) -> io::Result<Option<u64>> {
            Ok(volume_id(dir.dev, &dir.path.join("")))
        }

        /// The stable identity of device `device`, from a path on it (a probe: an entry's path, or the folder's). A walk
        /// calls it on its own thread, in the order it lists, so that two devices with one identity are told apart as
        /// the walk meets them (`identify`).
        pub fn map_device(&mut self, device: u64, probe: &[Unit]) -> Option<u64> {
            self.identify(device, Path::new(OsStr::from_bytes(probe)))
        }

        /// The stable identity of the volume device `dev` is, found from `probe` (a path on the volume) and kept for the
        /// listing. A volume with no identity, or whose identity an earlier device holds (a clone of its disk, or a
        /// btrfs subvolume's device), is refused: `None`. The walk refuses a folder on a refused volume, the same as a
        /// volume the library cannot identify at all.
        fn identify(&mut self, dev: u64, probe: &Path) -> Option<u64> {
            if let Some(id) = self.volumes.get(&dev) {
                return *id;
            }
            let id = match volume_id(dev, probe) {
                Some(id) => match self.claimed.entry(id) {
                    btree_map::Entry::Vacant(free) => {
                        free.fill(dev);
                        Some(id)
                    }
                    btree_map::Entry::Occupied(_) => {
                        tracing::trace!(device = dev, identity = id, "a device with another's identity is refused");
                        None
                    }
                },
                None => {
                    tracing::trace!(device = dev, "a device with no stable identity is refused");
                    None
                }
            };
            self.volumes.put(dev, id);
            id
        }

        /// Opens the folder at `path`, a folder's name as units, and reads its volume's identity.
        pub fn open(&mut self, path: &[Unit]) -> io::Result<Dir> {
            self.counts.opens = self.counts.opens.saturating_add(1);
            let path = PathBuf::from(OsStr::from_bytes(path));
            let meta = std::fs::metadata(&path)?;
            if !meta.is_dir() {
                return Err(io::Error::other(format!("{} is not a folder", path.display())));
            }
            Ok(Dir { path, dev: meta.dev() })
        }

        /// Each entry of the folder, until the listing ends, with its device as the platform gives it: no identity is
        /// looked up here, so a listing needs no state of the lister's and may run on any thread (see `map_device`). An
        /// entry that vanishes while listed is skipped, as a listing that doesn't see it would; any other metadata error
        /// fails the listing (the folder is unreadable). `each` may break the listing (`Break`), as on Windows.
        pub fn each(
            &mut self,
            dir: &Dir,
            mut each: impl FnMut(Entry<'_>) -> ControlFlow<()>,
        ) -> io::Result<ControlFlow<()>> {
            let mut listing = Listing::open(&dir.path)?;
            self.counts.reads = self.counts.reads.saturating_add(1);
            while let Some(name) = listing.next_name()? {
                let path = dir.path.join(OsStr::from_bytes(name));
                // As `DirEntry::metadata`: the entry itself, a link not followed.
                let meta = match std::fs::symlink_metadata(&path) {
                    Ok(meta) => meta,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        // Counted (`ListCounts::vanished`, the scan's `dir.vanished`); the path only at trace.
                        self.counts.vanished = self.counts.vanished.saturating_add(1);
                        tracing::trace!(path = %path.display(), "dir.entry_vanished");
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                self.counts.entries = self.counts.entries.saturating_add(1);
                let reparse = meta.file_type().is_symlink();
                // A link is a folder when it leads to one, as Windows marks a junction or a folder link (its directory
                // attribute): the link is followed for this alone, and one that leads nowhere is not a folder.
                let folder = if reparse { std::fs::metadata(&path).is_ok_and(|to| to.is_dir()) } else { meta.is_dir() };
                let flow = each(Entry {
                    name,
                    folder,
                    reparse,
                    file_id: meta.ino(),
                    size: meta.len(),
                    mtime: crate::file::last_write_time(&meta),
                    device: Some(meta.dev()),
                    created: crate::file::created_time(&meta),
                    attributes: 0,
                    reparse_tag: None,
                });
                if flow.is_break() {
                    return Ok(ControlFlow::Break(()));
                }
            }
            Ok(ControlFlow::Continue(()))
        }
    }

    /// A folder's listing, entry by entry. On Linux the folder is opened as the library opens every original
    /// (`file::open_folder_keep_times`, with `O_NOATIME` where allowed), so a listing leaves its last-access time alone,
    /// and listed through that descriptor (`readdir`); `std::fs::read_dir` takes no open flags. Elsewhere `read_dir`.
    #[cfg(target_os = "linux")]
    struct Listing(std::ptr::NonNull<libc::DIR>);

    #[cfg(target_os = "linux")]
    impl Listing {
        /// The listing of the folder at `path`.
        fn open(path: &Path) -> io::Result<Listing> {
            use std::os::fd::IntoRawFd;
            let mut native = crate::native::NativePath::default();
            crate::native::set_os_str(&mut native, path.as_os_str());
            let fd = crate::file::open_folder_keep_times(&native)?.into_raw_fd();
            // SAFETY: `fd` is an open folder descriptor this call takes over when it succeeds.
            match std::ptr::NonNull::new(unsafe { libc::fdopendir(fd) }) {
                Some(dir) => Ok(Listing(dir)),
                None => {
                    let error = io::Error::last_os_error();
                    // SAFETY: fdopendir failed, so the descriptor is still this function's to close.
                    if unsafe { libc::close(fd) } != 0 {
                        crate::diag::failure("listing_fd_not_closed", &io::Error::last_os_error().to_string());
                    }
                    Err(error)
                }
            }
        }

        /// The next entry's name (`.` and `..` skipped), `None` at the listing's end. The name lives until the next call.
        fn next_name(&mut self) -> io::Result<Option<&[u8]>> {
            loop {
                // SAFETY: errno is this thread's; it is cleared so that readdir's null at the end is told from an error.
                unsafe { *libc::__errno_location() = 0 };
                // SAFETY: the stream is open until drop; readdir is called from one thread at a time (`&mut self`).
                let entry = unsafe { libc::readdir(self.0.as_ptr()) };
                if entry.is_null() {
                    let error = io::Error::last_os_error();
                    return if error.raw_os_error() == Some(0) { Ok(None) } else { Err(error) };
                }
                // SAFETY: a non-null entry from readdir, whose name is NUL-terminated and valid until the next readdir
                // on this stream, which the borrow of `self` rules out while the name is held.
                let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
                if name != b"." && name != b".." {
                    return Ok(Some(name));
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for Listing {
        fn drop(&mut self) {
            // SAFETY: the stream came from fdopendir and is closed only here (which closes its descriptor).
            if unsafe { libc::closedir(self.0.as_ptr()) } != 0 {
                crate::diag::failure("closedir_failed", &io::Error::last_os_error().to_string());
            }
        }
    }

    /// Elsewhere, `std::fs::read_dir` (no open there can ask to keep the time).
    #[cfg(not(target_os = "linux"))]
    struct Listing {
        entries: std::fs::ReadDir,
        name: std::ffi::OsString,
    }

    #[cfg(not(target_os = "linux"))]
    impl Listing {
        fn open(path: &Path) -> io::Result<Listing> {
            Ok(Listing { entries: std::fs::read_dir(path)?, name: std::ffi::OsString::new() })
        }

        fn next_name(&mut self) -> io::Result<Option<&[u8]>> {
            match self.entries.next() {
                None => Ok(None),
                Some(entry) => {
                    self.name = entry?.file_name();
                    Ok(Some(self.name.as_bytes()))
                }
            }
        }
    }

    /// The stable identity of the volume that device `dev` is: the file system's UUID (from the kernel, or from udev's
    /// database), or, for an ext file system, its `f_fsid` (which the kernel builds from the UUID). None when there is none
    /// (procfs, tmpfs, a fuse or network mount, FAT without a UUID in udev's database): such a volume is refused, since the
    /// device number a restart can change is no identity. `probe` is a path on the volume.
    #[cfg(target_os = "linux")]
    fn volume_id(dev: u64, probe: &Path) -> Option<u64> {
        linux_ids::volume_id(dev, probe)
    }

    /// Elsewhere there is no UUID to read, so no volume has an identity (and every folder is refused).
    #[cfg(not(target_os = "linux"))]
    fn volume_id(_dev: u64, _probe: &Path) -> Option<u64> {
        None
    }

    #[cfg(target_os = "linux")]
    mod linux_ids {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::OpenOptionsExt;
        use std::os::unix::io::AsRawFd;
        use std::path::Path;

        use crate::drive::stable_hash;

        /// `FS_IOC_GETFSUUID`, `_IOR(0x15, 0, struct fsuuid2)`: the kernel's file system UUID (Linux 6.13 and later).
        const FS_IOC_GETFSUUID: u32 = 0x8011_1500;

        pub(super) fn volume_id(dev: u64, probe: &Path) -> Option<u64> {
            let id = uuid_from_kernel(probe).or_else(|| uuid_from_udev(dev)).or_else(|| ext_fsid(probe));
            tracing::trace!(device = dev, found = id.is_some(), "dir.volume_id: from the kernel, udev or statfs");
            id
        }

        /// The UUID the kernel gives the file system holding `probe`: a length byte, then the UUID (FAT gives its 4-byte serial).
        fn uuid_from_kernel(probe: &Path) -> Option<u64> {
            // O_NONBLOCK, so a FIFO named like an entry doesn't block the open; O_NOFOLLOW, so the probe is the entry itself.
            let file = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
                .open(probe)
                .ok()?;
            let mut buf = [0u8; 17];
            // SAFETY: `file` is open, and the kernel writes at most the struct's 17 bytes (a length byte, then 16 bytes).
            let rc = unsafe { libc::ioctl(file.as_raw_fd(), libc::c_ulong::from(FS_IOC_GETFSUUID), buf.as_mut_ptr()) };
            if rc != 0 {
                return None;
            }
            let len = usize::from(buf[0]).min(16);
            uuid_id(buf.get(1..=len)?)
        }

        /// The ID_FS_UUID udev recorded for the device, in `/run/udev/data/b<major>:<minor>`, as it is written.
        fn uuid_from_udev(dev: u64) -> Option<u64> {
            let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff);
            let minor = (dev & 0xff) | ((dev >> 12) & !0xff);
            let db = std::fs::read_to_string(format!("/run/udev/data/b{major}:{minor}")).ok()?;
            let value = db.lines().find_map(|line| line.strip_prefix("E:ID_FS_UUID="))?;
            let hex: String = value.chars().filter(|c| *c != '-').collect();
            if hex.len() == 32 {
                let bytes: Option<Vec<u8>> = (0..16)
                    .map(|i| hex.get(2 * i..2 * i + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok()))
                    .collect();
                return uuid_id(&bytes?);
            }
            // A serial is written as its number in hex: vfat's `D35C-84C7` is 0xD35C84C7.
            u64::from_str_radix(&hex, 16).ok()
        }

        /// The `f_fsid` of an ext2, ext3 or ext4 file system. Other types are not used: a vfat's is built from the device
        /// number, as procfs's is.
        fn ext_fsid(probe: &Path) -> Option<u64> {
            let c = std::ffi::CString::new(probe.as_os_str().as_bytes()).ok()?;
            let mut st = std::mem::MaybeUninit::<libc::statfs>::uninit();
            // SAFETY: `c` is NUL-terminated and outlives the call; `st` is what the call fills when it returns 0.
            if unsafe { libc::statfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
                return None;
            }
            // SAFETY: statfs returned 0, so it filled `st`.
            let st = unsafe { st.assume_init() };
            if st.f_type != 0xEF53 {
                return None;
            }
            // libc keeps fsid_t's field private: its two words, which are C ints, read as they are.
            // SAFETY: fsid_t is two C ints, the same size and layout as [i32; 2].
            let halves: [i32; 2] = unsafe { std::mem::transmute(st.f_fsid) };
            Some(u64::from(halves[0].cast_unsigned()) | (u64::from(halves[1].cast_unsigned()) << 32))
        }

        /// A file system's UUID bytes as its id: 16 bytes folded to 64 bits (FNV-1a, a fixed function, since the id is
        /// stored); a shorter serial as the little-endian integer of its bytes, which is the number udev writes in hex.
        fn uuid_id(bytes: &[u8]) -> Option<u64> {
            match bytes.len() {
                16 => Some(stable_hash(bytes)),
                1..=8 => Some(bytes.iter().rev().fold(0u64, |acc, b| (acc << 8) | u64::from(*b))),
                _ => None,
            }
        }

        #[cfg(test)]
        mod tests {
            use super::*;

            #[test]
            fn a_serial_gets_the_number_udev_writes() {
                // The kernel gives vfat's serial as bytes c7 84 5c d3; udev writes it as D35C-84C7.
                assert_eq!(uuid_id(&[0xc7, 0x84, 0x5c, 0xd3]), Some(0xD35C_84C7));
                assert_eq!(u64::from_str_radix("D35C84C7", 16).ok(), Some(0xD35C_84C7));
            }

            #[test]
            fn the_kernel_and_udev_agree_on_the_root_volume_when_both_know_it() {
                use std::os::unix::fs::MetadataExt;
                let dev = std::fs::metadata("/").unwrap().dev();
                if let (Some(kernel), Some(udev)) = (uuid_from_kernel(Path::new("/")), uuid_from_udev(dev)) {
                    assert_eq!(kernel, udev);
                }
            }

            #[test]
            fn the_root_volume_has_the_same_identity_on_every_call() {
                use std::os::unix::fs::MetadataExt;
                let dev = std::fs::metadata("/").unwrap().dev();
                assert_eq!(volume_id(dev, Path::new("/")), volume_id(dev, Path::new("/")));
            }

            #[test]
            fn procfs_has_no_identity_of_its_own() {
                use std::os::unix::fs::MetadataExt;
                let dev = std::fs::metadata("/proc").unwrap().dev();
                assert_eq!(volume_id(dev, Path::new("/proc")), None);
            }
        }
    }
}

#[cfg(test)]
mod folders_tests {
    use std::path::Path;

    use super::folders_in;

    #[test]
    fn the_folders_listed_are_the_folders_by_their_exact_names() {
        let tree = crate::testing::run_folder("scratch_platform", "folders-listing").unwrap();
        let odd = tree.join(crate::testing::odd_name("odd"));
        std::fs::create_dir_all(&odd).unwrap();
        std::fs::create_dir_all(tree.join("Beta")).unwrap();
        std::fs::create_dir_all(tree.join("alpha")).unwrap();
        std::fs::write(tree.join("a file.txt"), b"x").unwrap();
        let mut want = vec![tree.join("Beta"), tree.join("alpha"), odd];
        want.sort();
        assert_eq!(folders_in(&tree).unwrap(), want, "folders only, each by its exact path");
        crate::testing::remove_tree(&tree);
    }

    #[test]
    fn a_folder_that_is_gone_is_an_error_not_an_empty_listing() {
        let error = folders_in(Path::new("no-such-folder-for-the-listing-test")).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    }
}

#[cfg(test)]
mod facts_tests {
    use super::*;
    use crate::names::units_of;

    // Real calls on the test binary's folder, which must not be a link and must really be where it is. The facts are
    // checked on a fixed NTFS disk; a test run from a volume of another kind skips, since it has no such folder.
    #[cfg(windows)]
    #[test]
    fn the_facts_of_a_folder_on_a_fixed_ntfs_disk() {
        let dir = std::env::current_dir().unwrap();
        let path = units_of(dir.to_str().unwrap().as_bytes());
        let facts = SystemFacts;
        let volume = facts.volume_root(&path).unwrap();
        let handle = facts.open(&path).unwrap();
        if facts.drive_type(&volume) != DriveType::Fixed || facts.file_system(&handle).unwrap() != "NTFS" {
            crate::testing::skip(&format!("{} is not on a fixed NTFS disk", dir.display()));
            return;
        }
        assert!(!facts.is_reparse_point(&handle).unwrap());
        assert!(facts.final_path(&handle).unwrap().starts_with(&units_of(br"\\?\")));
        assert_eq!(facts.file_system(&handle).unwrap(), "NTFS");
        assert_eq!(ROOT_CHECK, RootCheck::Ntfs);
    }

    // Real calls: `/` and `/proc` have the type numbers of their file systems.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_file_system_type_of_proc_is_procfs() {
        assert_eq!(fs_type(&units_of(b"/proc")).unwrap(), 0x9FA0);
        assert!(fs_type(&units_of(b"/")).is_ok());
        assert!(fs_type(&units_of(b"/no/such/folder")).is_err());
        assert_eq!(ROOT_CHECK, RootCheck::FsType);
    }
}
#[cfg(test)]
mod listing_tests {
    use super::*;
    use crate::names::units_of;

    /// The folder at `path` given a last-access time two days back, through a handle that writes its times and reads
    /// nothing: NTFS updates a time only when it is over an hour old, and Linux's relatime only when it is over a day.
    #[cfg(any(windows, target_os = "linux"))]
    fn set_access_back(path: &std::path::Path) {
        let back = crate::testing::two_days_back();
        #[cfg(windows)]
        let folder = {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES};
            // A folder opens only with the backup-semantics flag.
            std::fs::OpenOptions::new()
                .access_mode(FILE_WRITE_ATTRIBUTES)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
                .open(path)
                .unwrap()
        };
        #[cfg(target_os = "linux")]
        let folder = std::fs::File::open(path).unwrap();
        folder.set_times(std::fs::FileTimes::new().set_accessed(back)).unwrap();
    }

    // A scan's listing leaves its folder's last-access time as it was, once a plain listing is seen to change it (the
    // control): the folder is opened as an original is (`file::open_folder_keep_times`).
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_listing_keeps_the_folders_last_access_time() {
        let base =
            std::path::absolute(crate::testing::run_folder("scratch_platform", "keep-listing").unwrap()).unwrap();
        let folder = base.join("photos");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.jpg"), b"a").unwrap();
        let accessed = || std::fs::metadata(&folder).unwrap().accessed().unwrap();
        set_access_back(&folder);
        let before = accessed();
        let entries: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap()).collect();
        assert_eq!(entries.len(), 1, "the folder's one file");
        if accessed() == before {
            eprintln!("skipped: a plain listing doesn't update last-access times on {} here", base.display());
            return;
        }
        set_access_back(&folder);
        let before = accessed();
        let mut lister = Lister::new();
        let dir = lister.open(&units_of(folder.to_str().unwrap().as_bytes())).unwrap();
        let mut names = Vec::new();
        // The callback never breaks, so the listing is never cut short.
        let outcome = lister
            .each(&dir, |e| {
                // Windows gives the folder's `.` and `..` too, which its callers skip.
                if e.name != units_of(b".").as_slice() && e.name != units_of(b"..").as_slice() {
                    names.push(e.name.to_vec());
                }
                std::ops::ControlFlow::Continue(())
            })
            .unwrap();
        assert!(outcome.is_continue(), "the callback never breaks, so the listing is not cut short");
        drop(dir);
        assert_eq!(names, vec![units_of(b"a.jpg")], "the folder is listed");
        assert_eq!(accessed(), before, "and its last-access time is as it was");
        crate::testing::remove_tree(&base);
    }

    #[test]
    fn a_listing_gives_each_entry_its_identity_volume_and_creation_time() {
        // The crate's own folder: read, never written.
        let mut lister = Lister::new();
        let dir = lister.open(&units_of(env!("CARGO_MANIFEST_DIR").as_bytes())).unwrap();
        // A folder's volume is its stable identity, or none (refused): never a device number.
        let volume = lister.folder_volume(&dir).unwrap();
        assert_eq!(volume, lister.stable_volume(&dir).unwrap(), "the listing's identity is the volume's");
        assert_ne!(volume, Some(0), "an identity is never zero");
        let wanted = units_of(b"Cargo.toml");
        let mut found = None;
        // The callback never breaks, so the listing is never cut short.
        let outcome = lister
            .each(&dir, |e| {
                if e.name == wanted.as_slice() {
                    found = Some((e.folder, e.file_id, e.device, e.created));
                }
                std::ops::ControlFlow::Continue(())
            })
            .unwrap();
        assert!(outcome.is_continue(), "the callback never breaks, so the listing is not cut short");
        let (folder, file_id, device, created) = found.expect("Cargo.toml is in the crate's folder");
        assert!(!folder);
        assert_ne!(file_id, 0, "a file has an identity");
        // Windows gives the folder's volume once, with `volume()`, so no entry carries a device; Unix gives each entry's.
        #[cfg(windows)]
        assert_eq!(device, None);
        #[cfg(not(windows))]
        assert!(device.is_some(), "Unix gives each entry its device");
        #[cfg(windows)]
        assert!(created.is_some(), "NTFS gives the creation time");
        #[cfg(not(windows))]
        assert!(created.is_none_or(|ticks| ticks > 0), "a creation time, where there is one, is positive: {created:?}");
    }

    // A link is listed as a reparse point, not followed, and as a folder when it leads to one (as Windows lists a
    // junction): the walk then skips it as a reparse folder rather than ignoring it as a file it doesn't hold.
    #[cfg(unix)]
    #[test]
    fn a_link_is_a_reparse_point_and_a_folder_when_it_leads_to_one() {
        let base = std::path::absolute(crate::testing::run_folder("scratch_platform", "links").unwrap()).unwrap();
        let listed = base.join("listed");
        std::fs::create_dir_all(listed.join("sub")).unwrap();
        std::fs::create_dir_all(base.join("elsewhere")).unwrap();
        std::fs::write(base.join("a.jpg"), b"a").unwrap();
        std::os::unix::fs::symlink(base.join("elsewhere"), listed.join("to-folder")).unwrap();
        std::os::unix::fs::symlink(base.join("a.jpg"), listed.join("to-file.jpg")).unwrap();
        std::os::unix::fs::symlink(base.join("gone"), listed.join("to-nothing")).unwrap();
        let mut lister = Lister::new();
        let dir = lister.open(&units_of(listed.to_str().unwrap().as_bytes())).unwrap();
        let mut found = std::collections::BTreeMap::new();
        // The callback never breaks, so the listing is never cut short.
        let outcome = lister
            .each(&dir, |e| {
                found.put(e.name.to_vec(), (e.folder, e.reparse));
                std::ops::ControlFlow::Continue(())
            })
            .unwrap();
        assert!(outcome.is_continue(), "the callback never breaks, so the listing is not cut short");
        let expected = std::collections::BTreeMap::from([
            (units_of(b"sub"), (true, false)),
            (units_of(b"to-file.jpg"), (false, true)),
            (units_of(b"to-folder"), (true, true)),
            (units_of(b"to-nothing"), (false, true)),
        ]);
        assert_eq!(found, expected, "(folder, reparse) of each entry");
        crate::testing::remove_tree(&base);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn each_entry_carries_its_own_device_across_a_mount() {
        // `/proc` is a mount of its own (procfs), so it is on a different device from `/`. Each entry carries the device
        // of its own `lstat`. Procfs has no identity, so its entries are refused (`map_device` gives `None`); a path a
        // container masks with a bind mount (Docker does, for some of /proc) has its mount's identity, if it has one.
        // The check: the identities that are given follow the devices, one per device, and none is shared. It fails if
        // procfs's entries were given an identity, or two devices share one.
        use std::collections::BTreeMap;
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::MetadataExt;
        let mut lister = Lister::new();
        let proc = lister.open(&units_of(b"/proc")).unwrap();
        assert_eq!(lister.folder_volume(&proc).unwrap(), None, "procfs has no stable identity, so it is refused");
        let proc_dev = std::fs::metadata("/proc").unwrap().dev();
        let mut seen = Vec::new();
        let walked = lister
            .each(&proc, |e| {
                seen.push((e.name.to_vec(), e.device));
                std::ops::ControlFlow::Continue(())
            })
            .unwrap();
        assert_eq!(walked, std::ops::ControlFlow::Continue(()), "the listing ran to its end");
        assert!(!seen.is_empty());
        let mut by_device = BTreeMap::new();
        let mut checked = 0;
        for (name, device) in &seen {
            let shown = OsStr::from_bytes(name);
            let probe = std::path::Path::new("/proc").join(shown);
            // `/proc` changes under the walk: a process that exits after the listing has no entry to stat, and is
            // skipped as `Lister::each` skips a vanished entry. The check below needs at least one entry still there.
            let own = match std::fs::symlink_metadata(&probe) {
                Ok(meta) => meta.dev(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => panic!("the entry {shown:?} of /proc could not be statted: {e}"),
            };
            checked += 1;
            let device = device.unwrap_or_else(|| panic!("the entry {shown:?} of /proc has no device"));
            assert_eq!(device, own, "the entry {shown:?} of /proc gives its own device");
            let volume = lister.map_device(device, probe.as_os_str().as_bytes());
            assert_eq!(*by_device.entry(own).or_insert(volume), volume, "the entry {shown:?} of /proc");
            if own == proc_dev {
                assert_eq!(volume, None, "the entry {shown:?} of /proc is refused");
            }
        }
        assert!(checked > 0, "every entry of /proc vanished before it was checked");
        let given: Vec<u64> = by_device.values().flatten().copied().collect();
        let identities: std::collections::BTreeSet<_> = given.iter().collect();
        assert_eq!(identities.len(), given.len(), "two devices share an identity: {by_device:?}");
    }
}

#[cfg(test)]
mod caution_tests {
    use super::*;
    use std::ffi::OsString;
    use std::path::Path;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| OsString::from(v))
    }

    // The refused types are NFS, SMB, FAT, exFAT and the pseudo file systems; ext4 is not refused. A kind names itself.
    #[test]
    fn a_refused_file_system_type_has_its_kind_and_name() {
        assert_eq!(fs_kind(0x6969), Some(FsKind::Nfs));
        assert_eq!(fs_kind(0x4D44), Some(FsKind::Fat));
        assert_eq!(fs_kind(0xEF53), None, "ext4 is accepted");
        assert_eq!(fs_kind(0x9FA0).map(FsKind::name), Some("proc"));
        assert_eq!(FsKind::ExFat.name(), "exFAT");
    }

    #[test]
    fn the_allowed_local_types_are_distinct_and_not_refused() {
        let magics: std::collections::BTreeSet<i64> = LOCAL_FS_TYPES.iter().map(|(magic, _)| *magic).collect();
        assert_eq!(magics.len(), LOCAL_FS_TYPES.len());
        for (magic, name) in LOCAL_FS_TYPES {
            assert_eq!(fs_kind(*magic), None, "{name} is on the allow list, not the deny list");
            assert!(is_local_fs(*magic));
        }
        assert!(!is_local_fs(0x6573_5546), "fuseblk (ntfs-3g) is not on the allow list");
    }

    /// tmpfs and 9p are the no-disk types, on neither list; btrfs, overlay and ext4 are not (the drive key refuses the first
    /// two when the probe finds no disk, D-L18, and they are local types).
    #[test]
    fn the_no_disk_types_are_refused_by_type_and_on_no_list() {
        for (magic, name) in NO_DISK_FS_TYPES {
            assert!(is_no_disk_fs(*magic), "{name}");
            assert!(!is_local_fs(*magic), "{name} is not on the allow list");
            assert_eq!(fs_kind(*magic), None, "{name} is not on the deny list");
        }
        assert!(!is_no_disk_fs(0xEF53), "ext4 has a disk");
        assert!(!is_no_disk_fs(0x9123_683E), "btrfs is decided by the drive key, not here");
        assert!(is_local_fs(0x794C_7630), "overlayfs is a local type; its drive key decides");
    }

    // The table is keyed by its numbers: two rows with one number would make the first one win without a sign.
    #[test]
    fn the_refused_magic_numbers_are_distinct() {
        let magics: std::collections::BTreeSet<i64> = FS_TYPES.iter().map(|(magic, _)| *magic).collect();
        assert_eq!(magics.len(), FS_TYPES.len());
    }

    // A folder under a sync client's root is named by its client, whatever the case of either and whichever separator.
    // Drive-letter paths are paths only on Windows: elsewhere `Path` reads `C:\Users\...` as one name, so this runs there.
    #[cfg(windows)]
    #[test]
    fn a_folder_under_a_sync_root_is_named_by_its_client() {
        let roots = env(&[("OneDrive", r"C:\Users\Ana\OneDrive"), ("USERPROFILE", r"C:\Users\Ana")]);
        assert_eq!(sync_folder(Path::new(r"c:\users\ana\onedrive\Photos\catalog"), &roots), Some("OneDrive"));
        assert_eq!(sync_folder(Path::new("C:/Users/Ana/OneDrive"), &roots), Some("OneDrive"));
        assert_eq!(sync_folder(Path::new(r"C:\Users\Ana\Dropbox\catalog"), &roots), Some("Dropbox"));
    }

    // An ordinary folder, a folder that only shares a prefix with a root, and no roots at all are not sync folders.
    #[test]
    fn a_folder_that_is_not_under_a_root_is_no_caution() {
        let roots = env(&[("OneDrive", r"C:\Users\Ana\OneDrive"), ("USERPROFILE", r"C:\Users\Ana")]);
        assert_eq!(sync_folder(Path::new(r"C:\Users\Ana\OneDriveBackup\catalog"), &roots), None);
        assert_eq!(sync_folder(Path::new(r"D:\PhotoGallery\catalog"), &roots), None);
        assert_eq!(sync_folder(Path::new(r"C:\Users\Ana\Dropbox2"), &roots), None);
        assert_eq!(sync_folder(Path::new(r"D:\catalog"), env(&[])), None);
    }
}
