//! `$Secure`'s `$SDS` stream: every distinct security descriptor of the volume, once, keyed by the security ID that each
//! record's `$STANDARD_INFORMATION` names. The stream is laid out in 256 KiB blocks, each followed by a mirror copy of
//! itself; the entries of a block are packed, 16-byte aligned, each a 20-byte header and a self-relative descriptor.
//!
//! The parser takes one block at a time ([`block_entries`]), so a reader streams the `$SDS` and holds one block, never
//! the whole stream.

use pg_model::bytes::ByteUnits;

use crate::bytes::{offset, slice, u32_at, u64_at};
use crate::error::{Error, Result};

/// The size of an `$SDS` block, and of its mirror.
pub const BLOCK: usize = 256 * usize::KIB;

/// The size of an entry's header.
const HEADER: usize = 20;

/// Whether the block at `index` (counted from the stream's start, in [`BLOCK`]s) is a mirror: every odd block repeats
/// the one before it.
pub fn is_mirror(index: u64) -> bool {
    index % 2 == 1
}

/// One descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Descriptor<'a> {
    /// The hash NTFS keys its `$SDH` index with.
    pub hash: u32,
    /// The security ID (from 0x100).
    pub id: u32,
    /// The entry's offset in the stream, as the entry records it.
    pub offset: u64,
    /// The self-relative security descriptor.
    pub bytes: &'a [u8],
}

/// The descriptors of `block`, the primary block at `block_offset` in the stream (a multiple of 2 × [`BLOCK`]; the
/// mirror after it is not passed). The walk ends at the first empty slot. An entry whose recorded offset is not where it
/// lies is an error: the block is not what its place says.
pub fn block_entries(block: &[u8], block_offset: u64) -> Result<Vec<Descriptor<'_>>> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + HEADER <= block.len() {
        let hash = u32_at(block, at, "descriptor hash")?;
        let id = u32_at(block, at + 4, "security id")?;
        let recorded = u64_at(block, at + 8, "descriptor offset")?;
        let len = offset(u32_at(block, at + 16, "descriptor length")?, "descriptor length")?;
        if len == 0 && id == 0 && hash == 0 {
            break;
        }
        if len < HEADER + 20 {
            return Err(Error::Malformed { what: "a descriptor entry length" });
        }
        let here = block_offset.checked_add(u64::try_from(at).map_err(|_| Error::Malformed { what: "an offset" })?);
        if here != Some(recorded) {
            return Err(Error::Malformed { what: "a descriptor entry not at its recorded offset" });
        }
        let entry = slice(block, at, len, "descriptor entry")?;
        let bytes = entry.get(HEADER..).ok_or(Error::Malformed { what: "a descriptor entry" })?;
        out.push(Descriptor { hash, id, offset: recorded, bytes });
        // The next entry starts at the next 16-byte boundary.
        at = (at + len).next_multiple_of(16);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth;

    #[test]
    fn the_entries_of_a_block() {
        let sd_a = synth::descriptor(0x101);
        let sd_b = synth::descriptor(0x102);
        let at = 2 * u64::try_from(BLOCK).unwrap();
        let block = synth::sds_block(at, &[(0x101, &sd_a), (0x102, &sd_b)]);
        let got = block_entries(&block, at).unwrap();
        assert_eq!(got.iter().map(|d| d.id).collect::<Vec<_>>(), [0x101, 0x102]);
        assert_eq!(got[1].bytes, sd_b.as_slice());
        assert!(is_mirror(1) && !is_mirror(2));
    }

    #[test]
    fn an_entry_not_at_its_offset_is_an_error() {
        let sd = synth::descriptor(0x101);
        let block = synth::sds_block(0, &[(0x101, &sd)]);
        assert!(block_entries(&block, 2 * u64::try_from(BLOCK).unwrap()).is_err());
    }
}
