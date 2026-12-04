//! The MFT read's operating system side (`docs/plans/NTFS_MFT_SCAN_PLAN.md`, The MFT read): a raw volume handle for
//! unbuffered reads ([`VolumeReader`]) into a sector-aligned buffer ([`AlignedBuf`]), the flush that makes the records
//! on disk current ([`flush`]), and the access check of a stored security descriptor against the unelevated user's
//! token ([`AccessChecker`]). The parsing of what is read is `pg-volume`'s.
//!
//! Windows only: elsewhere every call is `Unsupported` (the MFT read is NTFS's), except the buffer, which is portable.

#![cfg_attr(windows, expect(unsafe_code, reason = "FFI: the token and access check calls"))]

use std::io;

/// The alignment of an unbuffered read's offset, length and buffer: 4096, a multiple of every sector size in use (512 and
/// 4096).
pub const ALIGN: usize = 4096;

/// A zeroed buffer whose start is [`ALIGN`]-aligned, as an unbuffered read needs. Safe code: a vector one alignment longer
/// than asked, used from its first aligned byte (the vector never grows, so it never moves).
pub struct AlignedBuf {
    raw: Vec<u8>,
    start: usize,
    len: usize,
}

impl AlignedBuf {
    /// A buffer of `len` bytes, a multiple of [`ALIGN`].
    pub fn new(len: usize) -> io::Result<Self> {
        if !len.is_multiple_of(ALIGN) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "an unbuffered read's length is a multiple of 4096",
            ));
        }
        let raw = vec![0u8; len + ALIGN];
        let start = raw.as_ptr().align_offset(ALIGN);
        if start >= ALIGN {
            return Err(io::Error::other("the buffer can't be aligned"));
        }
        Ok(Self { raw, start, len })
    }

    /// The bytes.
    pub fn bytes(&self) -> &[u8] {
        self.raw.get(self.start..self.start + self.len).unwrap_or_default()
    }

    /// The bytes, writable.
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        self.raw.get_mut(self.start..self.start + self.len).unwrap_or_default()
    }

    /// The length in bytes.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether the buffer has no bytes.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// The access the walk's open of a folder asks for, which the access check of a folder's descriptor tests: list the
/// folder (`FILE_LIST_DIRECTORY`), with what `CreateFileW` adds to every open (`SYNCHRONIZE`, `FILE_READ_ATTRIBUTES`).
pub const LIST_FOLDER: u32 = 0x1 | 0x10_0000 | 0x80;

#[cfg(windows)]
pub use windows::{AccessChecker, VolumeReader, flush};

#[cfg(not(windows))]
pub use other::{AccessChecker, VolumeReader, flush};

/// Whether `sd` is a self-relative security descriptor whose parts all lie inside it: the header, the owner and group
/// SIDs, and each ACL's header and declared size. This is what makes the Windows calls on it read only its own bytes (they
/// trust its offsets and the ACL sizes; `IsValidSecurityDescriptor` then checks the ACEs within each ACL). The Windows
/// module is its only caller outside the tests, so it is built where one of them is.
#[cfg(any(windows, test))]
fn descriptor_in_bounds(sd: &[u8]) -> bool {
    let u16_at = |at: usize| sd.get(at..at + 2).and_then(|b| b.try_into().ok()).map(u16::from_le_bytes);
    let u32_at = |at: usize| sd.get(at..at + 4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
    let (Some(control), Some(owner), Some(group), Some(sacl), Some(dacl)) =
        (u16_at(2), u32_at(4), u32_at(8), u32_at(12), u32_at(16))
    else {
        return false;
    };
    if sd.first() != Some(&1) || control & 0x8000 == 0 {
        return false;
    }
    let sid_ok = |offset: u32| {
        let Ok(at) = usize::try_from(offset) else { return false };
        if at == 0 {
            return true;
        }
        // A SID: revision 1, its sub-authority count (at most 15), the 6-byte authority, then 4 bytes per sub-authority.
        match sd.get(at + 1) {
            Some(&n) if n <= 15 => sd.get(at) == Some(&1) && at + 8 + 4 * usize::from(n) <= sd.len(),
            _ => false,
        }
    };
    let acl_ok = |offset: u32, present: bool| {
        let Ok(at) = usize::try_from(offset) else { return false };
        if !present || at == 0 {
            return true;
        }
        match u16_at(at + 2) {
            Some(size) => usize::from(size) >= 8 && at + usize::from(size) <= sd.len(),
            None => false,
        }
    };
    sid_ok(owner) && sid_ok(group) && acl_ok(sacl, control & 0x10 != 0) && acl_ok(dacl, control & 0x4 != 0)
}

#[cfg(windows)]
mod windows {
    use super::{ALIGN, AlignedBuf, descriptor_in_bounds};
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::{Path, PathBuf};
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Security::{
        AccessCheck, DuplicateToken, GENERIC_MAPPING, GetTokenInformation, IsValidSecurityDescriptor,
        SecurityIdentification, TOKEN_DUPLICATE, TOKEN_ELEVATION_TYPE, TOKEN_LINKED_TOKEN, TOKEN_QUERY,
        TokenElevationType, TokenElevationTypeFull, TokenLinkedToken,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ALL_ACCESS, FILE_FLAG_NO_BUFFERING, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    /// The device path of the volume at `root` (`C:\` → `\\.\C:`; `\\?\Volume{...}\` → the same without its separator).
    fn device(root: &Path) -> io::Result<PathBuf> {
        let text = root
            .to_str()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a volume root that is not text"))?;
        let trimmed = text.trim_end_matches('\\');
        let bytes = trimmed.as_bytes();
        if matches!(bytes, [drive, b':'] if drive.is_ascii_alphabetic()) {
            return Ok(crate::native::device_of_drive(trimmed));
        }
        if crate::native::is_volume_guid(trimmed) {
            return Ok(PathBuf::from(trimmed));
        }
        Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{text} is not a volume root")))
    }

    /// A read-only handle on a volume, unbuffered, for the raw reads of the MFT and the index blocks. Needs an elevated
    /// process (or SeManageVolumePrivilege).
    pub struct VolumeReader(File);

    impl VolumeReader {
        /// Opens the volume at `root` (`C:\`, or a volume GUID path) for unbuffered reads, at normal IO priority: the low
        /// priority hint makes Windows issue the handle's reads one at a time (measured 2026-12-02, the plan's Reads).
        pub fn open(root: &Path) -> io::Result<Self> {
            let file = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_NO_BUFFERING)
                .open(device(root)?)?;
            Ok(Self(file))
        }

        /// Reads `len` bytes at `offset` into the start of `buf`: both multiples of [`ALIGN`], and `len` at most the
        /// buffer's length.
        pub fn read(&self, offset: u64, buf: &mut AlignedBuf, len: usize) -> io::Result<()> {
            if !offset.is_multiple_of(u64::try_from(ALIGN).map_err(io::Error::other)?) || !len.is_multiple_of(ALIGN) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "an unbuffered read's offset and length are multiples of 4096",
                ));
            }
            let dest = buf
                .bytes_mut()
                .get_mut(..len)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a read longer than its buffer"))?;
            crate::file::read_at(&self.0, dest, offset)
        }
    }

    /// Flushes the volume at `root` (`FlushFileBuffers` on a short-lived handle opened for writing, which the call
    /// needs): the records and index blocks of recent changes reach the disk before a raw read. Needs an elevated process.
    pub fn flush(root: &Path) -> io::Result<()> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(device(root)?)?
            .sync_all()
    }

    /// The access check of a stored descriptor against the unelevated user's token: the check the kernel makes when the
    /// user opens the folder.
    pub struct AccessChecker(OwnedHandle);

    /// The file generic mapping.
    const FILE_MAPPING: GENERIC_MAPPING = GENERIC_MAPPING {
        GenericRead: FILE_GENERIC_READ,
        GenericWrite: FILE_GENERIC_WRITE,
        GenericExecute: FILE_GENERIC_EXECUTE,
        GenericAll: FILE_ALL_ACCESS,
    };

    impl AccessChecker {
        /// The checker for this process's user, unelevated: an identification token duplicated from this process's own
        /// token, or, when this process runs elevated (a full token with a linked one), from its linked filtered token.
        pub fn unelevated() -> io::Result<Self> {
            let mut process: HANDLE = std::ptr::null_mut();
            // SAFETY: GetCurrentProcess's pseudo-handle is valid; `process` is a valid out-pointer.
            if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE, &mut process) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: the call succeeded, so `process` is a token handle this code owns.
            let process = unsafe { OwnedHandle::from_raw_handle(process) };
            let mut kind: TOKEN_ELEVATION_TYPE = 0;
            let mut len = 0u32;
            let size = u32::try_from(size_of::<TOKEN_ELEVATION_TYPE>()).map_err(io::Error::other)?;
            // SAFETY: the token is open for query; `kind` is writable for `size` bytes.
            if unsafe {
                GetTokenInformation(process.as_raw_handle(), TokenElevationType, (&raw mut kind).cast(), size, &mut len)
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            let source = if kind == TokenElevationTypeFull {
                let mut linked = TOKEN_LINKED_TOKEN { LinkedToken: std::ptr::null_mut() };
                let size = u32::try_from(size_of::<TOKEN_LINKED_TOKEN>()).map_err(io::Error::other)?;
                // SAFETY: as above; the class's value is a TOKEN_LINKED_TOKEN.
                if unsafe {
                    GetTokenInformation(
                        process.as_raw_handle(),
                        TokenLinkedToken,
                        (&raw mut linked).cast(),
                        size,
                        &mut len,
                    )
                } == 0
                {
                    return Err(io::Error::last_os_error());
                }
                // SAFETY: the call succeeded, so the linked token handle is this code's to close.
                unsafe { OwnedHandle::from_raw_handle(linked.LinkedToken) }
            } else {
                process
            };
            let mut token: HANDLE = std::ptr::null_mut();
            // SAFETY: `source` is a token open for duplication (the linked token comes with TOKEN_ALL_ACCESS minus
            // impersonation rights, and an identification copy needs none); `token` is a valid out-pointer.
            if unsafe { DuplicateToken(source.as_raw_handle(), SecurityIdentification, &mut token) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: the call succeeded, so `token` is this code's to close.
            Ok(Self(unsafe { OwnedHandle::from_raw_handle(token) }))
        }

        /// Whether the token is granted `desired` (for a folder, [`super::LIST_FOLDER`]) by the self-relative
        /// descriptor `sd`. A descriptor that is not well formed is an error, never a grant.
        pub fn granted(&self, sd: &[u8], desired: u32) -> io::Result<bool> {
            if !descriptor_in_bounds(sd) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a security descriptor that is not well formed",
                ));
            }
            // An aligned copy: the descriptor's fields are read as 4-byte values.
            let mut words = vec![0u32; sd.len().div_ceil(4)];
            for (w, chunk) in words.iter_mut().zip(sd.chunks(4)) {
                let mut b = [0u8; 4];
                b.get_mut(..chunk.len()).unwrap_or_default().copy_from_slice(chunk);
                *w = u32::from_le_bytes(b);
            }
            let psd = words.as_mut_ptr().cast();
            // SAFETY: `psd` is a self-relative descriptor whose offsets and ACL sizes lie inside `words`
            // (descriptor_in_bounds); the call reads it only.
            if unsafe { IsValidSecurityDescriptor(psd) } == 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "a security descriptor that is not valid"));
            }
            let mut privileges = [0u64; 32];
            let mut privileges_len = u32::try_from(size_of_val(&privileges)).map_err(io::Error::other)?;
            let (mut granted, mut status) = (0u32, 0i32);
            // SAFETY: `psd` is a valid descriptor (checked above), the token is an identification token, the mapping is
            // a valid value, and the privilege set buffer is writable for its stated length.
            let ok = unsafe {
                AccessCheck(
                    psd,
                    self.0.as_raw_handle(),
                    desired,
                    &FILE_MAPPING,
                    privileges.as_mut_ptr().cast(),
                    &mut privileges_len,
                    &mut granted,
                    &mut status,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(status != 0)
        }
    }
}

#[cfg(not(windows))]
mod other {
    use super::AlignedBuf;
    use std::io;
    use std::path::Path;

    fn unsupported() -> io::Error {
        io::Error::new(io::ErrorKind::Unsupported, "the MFT read is NTFS's, on Windows")
    }

    /// A raw volume handle: Windows only.
    pub struct VolumeReader(());

    impl VolumeReader {
        /// Unsupported here.
        pub fn open(_root: &Path) -> io::Result<Self> {
            Err(unsupported())
        }

        /// Unsupported here.
        pub fn read(&self, _offset: u64, _buf: &mut AlignedBuf, _len: usize) -> io::Result<()> {
            Err(unsupported())
        }
    }

    /// Unsupported here.
    pub fn flush(_root: &Path) -> io::Result<()> {
        Err(unsupported())
    }

    /// The access check of a stored descriptor: Windows only.
    pub struct AccessChecker(());

    impl AccessChecker {
        /// Unsupported here.
        pub fn unelevated() -> io::Result<Self> {
            Err(unsupported())
        }

        /// Unsupported here.
        pub fn granted(&self, _sd: &[u8], _desired: u32) -> io::Result<bool> {
            Err(unsupported())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A self-relative descriptor: owner and group the SID S-1-5-18, and a DACL with one ACE granting `mask` to S-1-1-0
    /// (Everyone).
    fn descriptor(mask: u32) -> Vec<u8> {
        let sid_system = [1u8, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];
        let sid_everyone = [1u8, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        let mut ace = vec![0u8, 0, 20, 0];
        ace.extend(mask.to_le_bytes());
        ace.extend(sid_everyone);
        let mut acl = vec![2u8, 0, 28, 0, 1, 0, 0, 0];
        acl.extend(ace);
        let mut sd = vec![1u8, 0, 0x04, 0x80];
        let owner = 20u32;
        let group = owner + 12;
        let dacl = group + 12;
        for v in [owner, group, 0, dacl] {
            sd.extend(v.to_le_bytes());
        }
        sd.extend(sid_system);
        sd.extend(sid_system);
        sd.extend(acl);
        sd
    }

    #[test]
    fn a_descriptor_is_checked_for_bounds() {
        let sd = descriptor(0x1F_01FF);
        assert!(descriptor_in_bounds(&sd));
        assert!(!descriptor_in_bounds(&sd[..sd.len() - 1]), "the DACL's declared size runs past the end");
        let mut bad = sd.clone();
        bad[4] = 200;
        assert!(!descriptor_in_bounds(&bad), "the owner past the end");
        let mut absolute = sd.clone();
        absolute[3] = 0;
        assert!(!descriptor_in_bounds(&absolute), "not self-relative");
        assert!(!descriptor_in_bounds(&[]));
    }

    #[test]
    fn an_aligned_buffer() {
        let mut b = AlignedBuf::new(2 * ALIGN).unwrap();
        assert_eq!(b.bytes().len(), 2 * ALIGN);
        assert_eq!(b.bytes().as_ptr().align_offset(ALIGN), 0);
        b.bytes_mut()[0] = 7;
        assert_eq!(b.bytes()[0], 7);
        assert!(AlignedBuf::new(100).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn the_access_check_grants_and_denies_by_the_descriptor() {
        let checker = AccessChecker::unelevated().unwrap();
        assert!(checker.granted(&descriptor(0x1F_01FF), LIST_FOLDER).unwrap(), "Everyone has full control");
        assert!(!checker.granted(&descriptor(0x2), LIST_FOLDER).unwrap(), "Everyone may only add files");
        assert!(checker.granted(&[1, 0, 4], LIST_FOLDER).is_err());
    }
}
