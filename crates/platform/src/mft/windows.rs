//! The Windows half of the MFT read: a raw volume handle for unbuffered reads, the flush that makes the records on disk
//! current, and the access check of a stored security descriptor against the unelevated user's token. `mft` re-exports
//! `VolumeReader`, `flush` and `AccessChecker`.

use super::buffer::{ALIGN, AlignedBuf};
use super::descriptor::descriptor_in_bounds;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Security::{
    AccessCheck, DuplicateToken, GENERIC_MAPPING, GetTokenInformation, IsValidSecurityDescriptor,
    SecurityIdentification, TOKEN_DUPLICATE, TOKEN_ELEVATION_TYPE, TOKEN_LINKED_TOKEN, TOKEN_QUERY, TokenElevationType,
    TokenElevationTypeFull, TokenLinkedToken,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ALL_ACCESS, FILE_FLAG_NO_BUFFERING, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    FILE_SHARE_READ, FILE_SHARE_WRITE,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// The device path of the volume at `root` (`C:\` → `\\.\C:`; `\\?\Volume{...}\` → the same without its separator).
fn device(root: &Path) -> io::Result<PathBuf> {
    let text =
        root.to_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a volume root that is not text"))?;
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
                GetTokenInformation(process.as_raw_handle(), TokenLinkedToken, (&raw mut linked).cast(), size, &mut len)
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
            return Err(io::Error::new(io::ErrorKind::InvalidData, "a security descriptor that is not well formed"));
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
