//! Run lists (mapping pairs): where a non-resident attribute's clusters are. Each run is a header byte (the low nibble is
//! the size of the length field, the high nibble the size of the offset field), the run's length in clusters, and its
//! start as a signed delta from the previous run's start; an offset field of size 0 is a sparse run. A 0 header ends
//! the list.

use crate::bytes::slice;
use crate::error::{Error, Result};

/// One run: `clusters` clusters starting at virtual cluster `vcn`, stored at logical cluster `lcn` (`None` for a sparse
/// run, which has no clusters on disk).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    /// The first virtual cluster of the run (its place in the attribute).
    pub vcn: u64,
    /// The first logical cluster on the volume, or `None` for a sparse run.
    pub lcn: Option<u64>,
    /// The run's length in clusters.
    pub clusters: u64,
}

/// The runs of `pairs`, the mapping pairs of an attribute segment that starts at virtual cluster `start_vcn`. Bounded
/// by `pairs`: a list never yields more runs than it has bytes.
pub fn decode(pairs: &[u8], start_vcn: u64) -> Result<Vec<Run>> {
    let mut runs = Vec::new();
    let mut at = 0usize;
    let mut vcn = start_vcn;
    let mut lcn: i64 = 0;
    loop {
        let Some(&header) = pairs.get(at) else {
            return Err(Error::Truncated { what: "run list end", at, len: 1, size: pairs.len() });
        };
        if header == 0 {
            return Ok(runs);
        }
        let len_size = usize::from(header & 0x0F);
        let off_size = usize::from(header >> 4);
        if len_size == 0 || len_size > 8 || off_size > 8 {
            return Err(Error::Malformed { what: "a run header" });
        }
        let clusters = unsigned(slice(pairs, at + 1, len_size, "run length")?);
        if clusters == 0 {
            return Err(Error::Malformed { what: "a run of no clusters" });
        }
        let start = if off_size == 0 {
            None
        } else {
            let delta = signed(slice(pairs, at + 1 + len_size, off_size, "run offset")?);
            lcn = lcn.checked_add(delta).ok_or(Error::Malformed { what: "a run offset" })?;
            Some(u64::try_from(lcn).map_err(|_| Error::Malformed { what: "a run before the volume" })?)
        };
        runs.push(Run { vcn, lcn: start, clusters });
        vcn = vcn.checked_add(clusters).ok_or(Error::Malformed { what: "a run past the last cluster" })?;
        at += 1 + len_size + off_size;
    }
}

/// The little-endian unsigned value of up to 8 bytes.
fn unsigned(bytes: &[u8]) -> u64 {
    bytes.iter().rev().fold(0u64, |v, &b| (v << 8) | u64::from(b))
}

/// The little-endian two's-complement value of 1 to 8 bytes, sign-extended.
fn signed(bytes: &[u8]) -> i64 {
    let raw = unsigned(bytes);
    let bits = u32::try_from(bytes.len() * 8).unwrap_or(64);
    if bits >= 64 {
        return raw.cast_signed();
    }
    let sign = 1u64 << (bits - 1);
    ((raw ^ sign).wrapping_sub(sign)).cast_signed()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth;

    #[test]
    fn runs_with_forward_back_and_sparse_offsets() {
        let runs = [
            Run { vcn: 0, lcn: Some(0x1000), clusters: 16 },
            Run { vcn: 16, lcn: Some(0x200), clusters: 0x1_0000 },
            Run { vcn: 16 + 0x1_0000, lcn: None, clusters: 5 },
            Run { vcn: 21 + 0x1_0000, lcn: Some(0x7F_FFFF_FFFF), clusters: 1 },
        ];
        let pairs = synth::encode_runs(&runs);
        assert_eq!(decode(&pairs, 0).unwrap(), runs);
    }

    #[test]
    fn a_known_encoding() {
        // 0x21: 1-byte length, 2-byte offset. 0x18 clusters at 0x5634; then 0x11: 1 and 1 byte, -1 (0xFF) from there.
        let pairs = [0x21, 0x18, 0x34, 0x56, 0x11, 0x02, 0xFF, 0x00];
        assert_eq!(
            decode(&pairs, 4).unwrap(),
            vec![Run { vcn: 4, lcn: Some(0x5634), clusters: 0x18 }, Run { vcn: 0x1C, lcn: Some(0x5633), clusters: 2 }]
        );
    }

    #[test]
    fn a_list_without_its_end_or_before_the_volume_is_an_error() {
        assert!(decode(&[0x11, 0x01, 0x05], 0).is_err(), "no terminating 0");
        assert!(decode(&[0x11, 0x01, 0xFE, 0x00], 0).is_err(), "a start of -2");
        assert!(decode(&[0x10, 0x00], 0).is_err(), "a length field of size 0");
    }
}
