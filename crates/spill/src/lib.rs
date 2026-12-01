//! The disk-backed working storage of the passes: an external sort, a spill queue and stack, a paged file, the block codec
//! for walk frames, the reorder buffer of ordered results, and the scratch root with its disk reservations. Every working
//! set is a fixed constant (a sort's buffer, a segment's handle, a codec block); what grows with the library lives in files.

pub mod codec;
pub mod extsort;
pub mod paged;
pub mod reorder;
pub mod scratch;
mod spill;

pub use spill::{Mark, SpillQueue, SpillStack};

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use pg_platform::diag;
use pg_platform::file::is_out_of_space;
use pg_platform::live::LiveFile;

/// The longest record a spill holds, in bytes. The files store a record's length in a `u32`, so this is well inside it.
pub const MAX_RECORD: usize = 1 << 30;

/// What a spill can fail with. A claim the disk can't hold is [`Error::OutOfSpace`], refused before any work starts; a
/// write that runs out of room mid-work is [`Error::DiskFull`]. The caller then rolls back, and the state is the one a
/// crash would leave.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The scratch root can't hold the claim: `needed` bytes (the claim, with the headroom its priority keeps free) against
    /// `free` bytes not yet reserved. Nothing was written.
    #[error("out of disk space for {owner:?}: {needed} bytes needed, {free} free")]
    OutOfSpace {
        /// The owner that asked.
        owner: scratch::Owner,
        /// The bytes the claim needs, with the headroom its priority keeps free.
        needed: u64,
        /// The bytes not yet reserved.
        free: u64,
    },
    /// A write found the disk full.
    #[error("the disk is full")]
    DiskFull(#[source] io::Error),
    /// Any other I/O failure.
    #[error("an i/o error: {0}")]
    Io(#[source] io::Error),
    /// A record (or a name, for the codec) longer than its limit.
    #[error("a record of {len} is over the limit of {max}")]
    TooLarge {
        /// The length given.
        len: usize,
        /// The limit.
        max: usize,
    },
    /// Spill data that doesn't decode: a torn or altered file. `what` names the part that is wrong.
    #[error("corrupt spill data: {what}")]
    Corrupt {
        /// The part of the data that failed.
        what: &'static str,
    },
    /// A stack mark past the top: the stack was popped below the mark after it was taken.
    #[error("the stack was popped below this mark")]
    StaleMark,
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Error {
        if is_out_of_space(&error) { Error::DiskFull(error) } else { Error::Io(error) }
    }
}

/// The result of a spill's operation.
pub type Result<T> = std::result::Result<T, Error>;

/// A folder one spill keeps its files in. It is made when the spill starts, and removed with everything in it when the
/// spill is dropped. A folder from the scratch root also holds the claim's disk reservation and its liveness sidecar (see
/// [`scratch`]), both released when it is dropped.
#[derive(Debug)]
pub struct SpillDir {
    path: PathBuf,
    live: Option<LiveFile>,
    claim: Option<scratch::Claim>,
}

impl SpillDir {
    /// A new folder at `path`, which must not exist. It is not claimed against a scratch root: for a spill outside one.
    pub fn create(path: &Path) -> Result<SpillDir> {
        fs::create_dir(path)?;
        Ok(SpillDir { path: path.to_path_buf(), live: None, claim: None })
    }

    /// The folder's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// A folder the scratch root made and claimed (see [`scratch::ScratchRoot::claim`]).
    pub(crate) fn claimed(path: PathBuf, live: LiveFile, claim: scratch::Claim) -> SpillDir {
        SpillDir { path, live: Some(live), claim: Some(claim) }
    }
}

impl Drop for SpillDir {
    fn drop(&mut self) {
        // The liveness hold goes first: Windows does not remove a folder that holds an open file.
        drop(self.live.take());
        if let Err(error) = fs::remove_dir_all(&self.path)
            && error.kind() != io::ErrorKind::NotFound
        {
            diag::failure("spill_dir_not_removed", &format!("{}: {error}", self.path.display()));
        }
        drop(self.claim.take());
    }
}

/// The length of `record` as the files store it, or [`Error::TooLarge`].
pub(crate) fn record_len(record: &[u8]) -> Result<u32> {
    let too_large = Error::TooLarge { len: record.len(), max: MAX_RECORD };
    if record.len() > MAX_RECORD {
        return Err(too_large);
    }
    u32::try_from(record.len()).map_err(|_| too_large)
}

/// A record length read from a file, checked against [`MAX_RECORD`] before anything is allocated for it.
pub(crate) fn read_len(bytes: [u8; 4]) -> Result<usize> {
    let len = usize::try_from(u32::from_le_bytes(bytes)).map_err(|_| Error::Corrupt { what: "a record length" })?;
    if len > MAX_RECORD {
        return Err(Error::Corrupt { what: "a record longer than the limit" });
    }
    Ok(len)
}

/// A count of bytes or items as a `u64` (every `usize` fits one).
pub(crate) fn widen(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// `at` moved on by `by` bytes, with the sum checked.
pub(crate) fn advance(at: u64, by: usize) -> Result<u64> {
    at.checked_add(widen(by)).ok_or(Error::Corrupt { what: "an offset past the file's range" })
}
