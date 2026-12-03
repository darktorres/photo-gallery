//! Little-endian reads with bounds: every read of the parsers goes through these, so an offset or a length from the input
//! can only fail, never index out of range.

use crate::error::{Error, Result};

/// The `len` bytes at `at`, or [`Error::Truncated`] naming `what`.
pub(crate) fn slice<'a>(bytes: &'a [u8], at: usize, len: usize, what: &'static str) -> Result<&'a [u8]> {
    at.checked_add(len)
        .and_then(|end| bytes.get(at..end))
        .ok_or(Error::Truncated { what, at, len, size: bytes.len() })
}

/// The `N` bytes at `at`, as an array.
fn array<const N: usize>(bytes: &[u8], at: usize, what: &'static str) -> Result<[u8; N]> {
    let s = slice(bytes, at, N, what)?;
    let mut out = [0u8; N];
    out.copy_from_slice(s);
    Ok(out)
}

/// The byte at `at`.
pub(crate) fn u8_at(bytes: &[u8], at: usize, what: &'static str) -> Result<u8> {
    Ok(u8::from_le_bytes(array(bytes, at, what)?))
}

/// The little-endian `u16` at `at`.
pub(crate) fn u16_at(bytes: &[u8], at: usize, what: &'static str) -> Result<u16> {
    Ok(u16::from_le_bytes(array(bytes, at, what)?))
}

/// The little-endian `u32` at `at`.
pub(crate) fn u32_at(bytes: &[u8], at: usize, what: &'static str) -> Result<u32> {
    Ok(u32::from_le_bytes(array(bytes, at, what)?))
}

/// The little-endian `u64` at `at`.
pub(crate) fn u64_at(bytes: &[u8], at: usize, what: &'static str) -> Result<u64> {
    Ok(u64::from_le_bytes(array(bytes, at, what)?))
}

/// The little-endian `i64` at `at`.
pub(crate) fn i64_at(bytes: &[u8], at: usize, what: &'static str) -> Result<i64> {
    Ok(i64::from_le_bytes(array(bytes, at, what)?))
}

/// A `u16` or `u32` field used as an offset or a length.
pub(crate) fn offset(value: impl Into<u64>, what: &'static str) -> Result<usize> {
    usize::try_from(value.into()).map_err(|_| Error::Malformed { what })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_are_little_endian_and_bounded() {
        let b = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
        assert_eq!(u16_at(&b, 0, "x"), Ok(0x0201));
        assert_eq!(u32_at(&b, 1, "x"), Ok(0x0504_0302));
        assert_eq!(u64_at(&b, 1, "x"), Ok(0x0908_0706_0504_0302));
        assert_eq!(u64_at(&b, 2, "x"), Err(Error::Truncated { what: "x", at: 2, len: 8, size: 9 }));
        assert!(slice(&b, usize::MAX, 2, "x").is_err(), "an overflowing end is an error, not a wrap");
    }
}
