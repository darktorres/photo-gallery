//! The other platforms' half of the MFT read: every call is `Unsupported`, as the MFT read is NTFS's, on Windows. `mft`
//! re-exports `VolumeReader`, `flush` and `AccessChecker`.

use super::buffer::AlignedBuf;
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
