//! The update sequence fixups of a multi-sector block (a file record): NTFS writes the block's update
//! sequence number over the last two bytes of each 512-byte stride and keeps the bytes it replaced in the update sequence
//! array. A stride whose last two bytes are not the number is a torn write (the block was written in part), and the block
//! can't be used.

use crate::bytes::{offset, slice, u16_at};
use crate::error::{Error, Result};

/// The stride of the fixups: 512 bytes, whatever the sector size of the disk.
pub const STRIDE: usize = 512;

/// Checks `block`'s signature (`magic`, its first four bytes), checks every stride's fixup against the update sequence
/// number, and puts the saved bytes back, in place. `block` is the whole block (a file record).
pub fn apply(block: &mut [u8], magic: &[u8; 4], what: &'static str) -> Result<()> {
    if block.get(..4) != Some(magic.as_slice()) {
        return Err(Error::Magic { what });
    }
    let usa = offset(u16_at(block, 4, "update sequence offset")?, "update sequence offset")?;
    let count = usize::from(u16_at(block, 6, "update sequence size")?);
    // The array holds the number and one saved pair per stride.
    let strides = count.checked_sub(1).ok_or(Error::Malformed { what: "an update sequence with no number" })?;
    if strides == 0 || strides.checked_mul(STRIDE) != Some(block.len()) {
        return Err(Error::Malformed { what: "the update sequence does not cover the block" });
    }
    let array = slice(block, usa, count * 2, "update sequence array")?.to_vec();
    // `usa` must lie in the first stride, before its own fixup: the saved bytes are read before any is written back.
    if usa < 8 || usa + count * 2 > STRIDE - 2 {
        return Err(Error::Malformed { what: "the update sequence array overlaps a fixup" });
    }
    let (number, saved) = array.split_at(2);
    for (i, pair) in saved.as_chunks::<2>().0.iter().enumerate() {
        let at = (i + 1) * STRIDE - 2;
        let tail = block.get_mut(at..at + 2).ok_or(Error::Truncated { what: "fixup", at, len: 2, size: 0 })?;
        if tail != number {
            return Err(Error::Fixup { offset: i * STRIDE });
        }
        tail.copy_from_slice(pair);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth;

    #[test]
    fn a_block_with_matching_fixups_gets_its_bytes_back() {
        let mut plain = vec![0u8; 1024];
        plain[..4].copy_from_slice(b"FILE");
        plain[510] = 0xAA;
        plain[511] = 0xBB;
        plain[1022] = 0xCC;
        plain[1023] = 0xDD;
        let mut block = plain.clone();
        synth::protect(&mut block, 0x30, 7);
        assert_ne!(block[510..512], plain[510..512], "the stride ends hold the number on disk");
        apply(&mut block, b"FILE", "record").unwrap();
        assert_eq!(block[510..512], [0xAA, 0xBB]);
        assert_eq!(block[1022..1024], [0xCC, 0xDD]);
    }

    #[test]
    fn a_torn_block_is_an_error() {
        let mut block = vec![0u8; 1024];
        block[..4].copy_from_slice(b"FILE");
        synth::protect(&mut block, 0x30, 7);
        block[1023] ^= 1;
        assert_eq!(apply(&mut block, b"FILE", "record"), Err(Error::Fixup { offset: 512 }));
    }

    #[test]
    fn a_wrong_signature_or_size_is_an_error() {
        let mut block = vec![0u8; 1024];
        block[..4].copy_from_slice(b"INDX");
        synth::protect(&mut block, 0x28, 7);
        assert_eq!(apply(&mut block, b"FILE", "record"), Err(Error::Magic { what: "record" }));
        let mut short = vec![0u8; 1000];
        short[..4].copy_from_slice(b"FILE");
        short[4] = 0x30;
        short[6] = 3;
        assert!(matches!(apply(&mut short, b"FILE", "record"), Err(Error::Malformed { .. })));
    }
}
