//! The aligned buffer an unbuffered read needs: its alignment, and a buffer whose start is aligned to it. Portable: the
//! buffer is the same on every platform, so the Windows reads and the other platforms' stubs share it.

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
