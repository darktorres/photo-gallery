//! The record lengths and offsets a spill file stores, checked: the limit a record may have, and the arithmetic on lengths
//! and offsets that a file's bytes reach.

use pg_model::bytes::ByteUnits;

use crate::error::{Error, Result};

/// The longest record a spill holds, in bytes. The files store a record's length in a `u32`, so this is well inside it.
pub const MAX_RECORD: usize = usize::GIB;

/// The error for a record of `len` bytes that is over the limit.
fn too_large(len: usize) -> Error {
    Error::TooLarge { len, max: MAX_RECORD }
}

/// Checks that `record` may be spilled: at most [`MAX_RECORD`] bytes, or [`Error::TooLarge`].
pub(crate) fn check_record_len(record: &[u8]) -> Result<()> {
    if record.len() > MAX_RECORD || u32::try_from(record.len()).is_err() {
        return Err(too_large(record.len()));
    }
    Ok(())
}

/// The length of `record` as the files store it, or [`Error::TooLarge`].
pub(crate) fn record_len(record: &[u8]) -> Result<u32> {
    check_record_len(record)?;
    u32::try_from(record.len()).map_err(|_| too_large(record.len()))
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
