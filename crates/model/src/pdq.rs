//! PDQ's model types (tier 1): the 256-bit hash, its quality, the thresholds the catalog and the grouping use, the key
//! of a pair of pictures and the bands its distance falls in. The hasher that makes them is pg-analysis's `pdq` module.

use core::cmp::Ordering;

use crate::ids::FileId;

/// The size of a PDQ hash, in bytes.
pub const HASH_BYTES: usize = 32;
/// The orientations a picture's PDQ is kept in: the image as is and its three mirrors (`pg_analysis::pdq`'s variants
/// 0..4). The other four dihedral variants are their transposes ([`Hash::transpose`]), bit for bit, so they are not
/// kept: the DCT of a transposed image is the transposed DCT, and the median the bits are cut at is the same.
pub const ORIENTATIONS: usize = 4;

/// Meta's recommended match threshold (d ≤ 31 finds 82.8% of the labeled pairs).
pub const MATCH_DISTANCE: u32 = 31;
/// Below this quality the hash is unreliable (flat or near-flat images); Meta's recommendation.
pub const MIN_QUALITY: u8 = 50;
/// [`GROUP_DISTANCE`] as a literal, for SQL made at compile time.
#[macro_export]
macro_rules! group_distance {
    () => {
        22
    };
}
/// Distance up to which a tier-1 pair counts as the same picture when grouping and filtering (PDQ ≤ 22 between reliable
/// hashes was right on every pair checked).
pub const GROUP_DISTANCE: u32 = group_distance!();

/// A 256-bit hash in Meta's byte order (byte 0 holds the highest coefficients), so its hex string matches the
/// reference tools.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Hash(pub [u8; HASH_BYTES]);

impl Hash {
    /// The number of bits the two hashes differ in.
    pub fn distance(&self, other: &Hash) -> u32 {
        let (a, b) = (self.words(), other.words());
        a.iter().zip(&b).map(|(x, y)| (x ^ y).count_ones()).sum()
    }

    /// The hash as four 64-bit words, least significant byte first.
    pub fn words(&self) -> [u64; 4] {
        let mut words = [0; 4];
        for (word, bytes) in words.iter_mut().zip(self.0.as_chunks::<8>().0) {
            *word = u64::from_le_bytes(*bytes);
        }
        words
    }

    /// The 16 rows of the hash's 16x16 bit grid: row `r` is bytes `2r` and `2r + 1`, most significant first, so bit 15
    /// of a row is its column 0.
    pub fn rows(&self) -> [u16; 16] {
        let mut rows = [0; 16];
        for (row, bytes) in rows.iter_mut().zip(self.0.as_chunks::<2>().0) {
            *row = u16::from_be_bytes(*bytes);
        }
        rows
    }

    /// The hash made of 16 grid rows ([`Hash::rows`]'s inverse).
    pub fn from_rows(rows: &[u16; 16]) -> Hash {
        let mut out = [0u8; HASH_BYTES];
        for (bytes, row) in out.as_chunks_mut::<2>().0.iter_mut().zip(rows) {
            *bytes = row.to_be_bytes();
        }
        Hash(out)
    }

    /// The hash of the same picture transposed: its 16x16 bit grid turned over the main diagonal (row `r`, column `c`
    /// goes to row `c`, column `r`). Orientation `v + 4` of a picture is this of its orientation `v`, bit for bit. Four
    /// rounds of block swaps on the rows (Hacker's Delight, 7-3), about 30 ns.
    pub fn transpose(&self) -> Hash {
        Hash::from_rows(&transpose_rows(self.rows()))
    }
}

/// A 16x16 bit matrix (16 rows, bit 15 the leftmost column) turned over its main diagonal: at each of the four rounds
/// the top-right and bottom-left blocks of every `2j`-square swap, for `j` = 8, 4, 2, 1.
#[expect(
    clippy::indexing_slicing,
    reason = "k + j < 16 at every step: k runs over the rows whose bit j is clear, and j <= 8"
)]
// Always: the join's store permutes every stored hash through it (751,216 on 187,804 pictures). With a second caller in
// pg-dedup (`unpermuted`) LLVM stopped inlining it there, even under `#[inline]`, and `Joiner::new` took 14 ms longer.
#[expect(
    clippy::inline_always,
    reason = "measured: the join's store permutes every stored hash through this (751,216 on 187,804 pictures), and without `always` LLVM stops inlining it in pg-dedup's second caller, 14 ms slower"
)]
#[inline(always)]
pub fn transpose_rows(mut a: [u16; 16]) -> [u16; 16] {
    let (mut j, mut m): (usize, u16) = (8, 0x00FF);
    while j != 0 {
        let mut k = 0;
        while k < 16 {
            let t = (a[k] ^ (a[k + j] >> j)) & m;
            a[k] ^= t;
            a[k + j] ^= t << j;
            k = (k + j + 1) & !j;
        }
        j >>= 1;
        m ^= m << j;
    }
    a
}

/// A picture's PDQ: its hash in each kept orientation ([`ORIENTATIONS`]; the first is the image as is), and the quality.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pdq {
    /// The hashes of the image and its three mirrors ([`ORIENTATIONS`]).
    pub orientations: [Hash; ORIENTATIONS],
    /// 0–100, Meta's gradient-based quality metric.
    pub quality: u8,
}

impl Pdq {
    /// The hash of the image as is (orientation 0).
    pub fn hash(&self) -> Hash {
        let [hash, ..] = self.orientations;
        hash
    }
}

/// The bytes the kept orientations are stored as (`analysis.pdq_dihedral`): each hash's 32 bytes, in orientation order.
pub const BLOB_BYTES: usize = ORIENTATIONS * HASH_BYTES;

/// The kept orientations as they are stored ([`BLOB_BYTES`]).
pub fn to_blob(orientations: &[Hash; ORIENTATIONS]) -> [u8; BLOB_BYTES] {
    let mut out = [0u8; BLOB_BYTES];
    for (bytes, hash) in out.as_chunks_mut::<HASH_BYTES>().0.iter_mut().zip(orientations) {
        *bytes = hash.0;
    }
    out
}

/// The kept orientations from their stored bytes; `None` unless the blob is [`BLOB_BYTES`] long.
pub fn from_blob(blob: &[u8]) -> Option<[Hash; ORIENTATIONS]> {
    if blob.len() != BLOB_BYTES {
        return None;
    }
    let hashes = <&[[u8; HASH_BYTES]; ORIENTATIONS]>::try_from(blob.as_chunks::<HASH_BYTES>().0).ok()?;
    Some(hashes.map(Hash))
}

/// A PDQ pair: two different pictures, by file id, the lower id first. `pdq_pairs` keeps each pair once with `a < b`, so
/// a pair has one key whichever picture owes it (D25).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PairKey {
    lo: FileId,
    hi: FileId,
}

impl PairKey {
    /// The pair of two pictures, in id order; `None` for a picture with itself, which is not a pair.
    pub fn new(a: FileId, b: FileId) -> Option<PairKey> {
        match a.cmp(&b) {
            Ordering::Less => Some(PairKey { lo: a, hi: b }),
            Ordering::Greater => Some(PairKey { lo: b, hi: a }),
            Ordering::Equal => None,
        }
    }

    /// The picture with the lower id.
    pub fn lo(self) -> FileId {
        self.lo
    }

    /// The picture with the higher id.
    pub fn hi(self) -> FileId {
        self.hi
    }
}

/// A band of PDQ distances. The `counts` row holds the present pairs by band (`band_0` to `band_3`, D22), so every
/// distance in 0..=[`MATCH_DISTANCE`] is in exactly one of them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Band {
    /// Distances 0 to 7.
    Band0,
    /// Distances 8 to 15.
    Band1,
    /// Distances 16 to [`GROUP_DISTANCE`]: the same picture, as the grouping counts it.
    Band2,
    /// Distances from one past [`GROUP_DISTANCE`] to [`MATCH_DISTANCE`].
    Band3,
}

impl Band {
    /// Every band, from the lowest distances up.
    pub const ALL: [Band; 4] = [Band::Band0, Band::Band1, Band::Band2, Band::Band3];

    /// The smallest distance in the band.
    pub const fn lowest(self) -> u32 {
        match self {
            Band::Band0 => 0,
            Band::Band1 => 8,
            Band::Band2 => 16,
            Band::Band3 => GROUP_DISTANCE + 1,
        }
    }

    /// The largest distance in the band.
    pub const fn highest(self) -> u32 {
        match self {
            Band::Band0 => 7,
            Band::Band1 => 15,
            Band::Band2 => GROUP_DISTANCE,
            Band::Band3 => MATCH_DISTANCE,
        }
    }

    /// The band a distance is in; `None` past [`MATCH_DISTANCE`].
    pub fn of(distance: u32) -> Option<Band> {
        Band::ALL.into_iter().find(|band| (band.lowest()..=band.highest()).contains(&distance))
    }
}

/// The bands partition 0..=[`MATCH_DISTANCE`]: the first starts at 0, the last ends at [`MATCH_DISTANCE`], and each band
/// starts the value after the one before it ends, so no distance is in two bands and none is in no band.
const fn bands_partition_the_distances() -> bool {
    Band::Band0.lowest() == 0
        && Band::Band0.lowest() <= Band::Band0.highest()
        && Band::Band0.highest() + 1 == Band::Band1.lowest()
        && Band::Band1.lowest() <= Band::Band1.highest()
        && Band::Band1.highest() + 1 == Band::Band2.lowest()
        && Band::Band2.lowest() <= Band::Band2.highest()
        && Band::Band2.highest() + 1 == Band::Band3.lowest()
        && Band::Band3.lowest() <= Band::Band3.highest()
        && Band::Band3.highest() == MATCH_DISTANCE
}
const _: () = assert!(bands_partition_the_distances(), "the bands partition 0..=MATCH_DISTANCE");
// The stored pairs' distance is at most 31 (`pdq_pairs` is checked to it, D25): the radius stays exactly 31.
const _: () = assert!(MATCH_DISTANCE == 31, "the PDQ radius of a stored pair is 31");

#[cfg(test)]
mod tests {
    use super::*;

    /// The definition, bit by bit: bit `k` (byte `k / 8`, most significant first) is row `k / 16`, column `k % 16`.
    fn transpose_bits(h: &Hash) -> Hash {
        let bit = |k: usize| (h.0[k / 8] >> (7 - k % 8)) & 1;
        let mut out = [0u8; 32];
        for k in 0..256 {
            out[k / 8] |= bit((k % 16) * 16 + k / 16) << (7 - k % 8);
        }
        Hash(out)
    }

    #[test]
    fn the_word_transpose_is_the_bit_transpose_and_an_involution() {
        let mut rng = pg_testrng::Rng::new(0x9E37_79B9_7F4A_7C15);
        for _ in 0..500 {
            let mut b = [0u8; 32];
            for byte in &mut b {
                *byte = rng.next_u64().to_le_bytes()[0];
            }
            let h = Hash(b);
            assert_eq!(h.transpose(), transpose_bits(&h));
            assert_eq!(h.transpose().transpose(), h);
            assert_eq!(Hash::from_rows(&h.rows()), h);
            let four = [h, h.transpose(), Hash([7; 32]), Hash([0; 32])];
            assert_eq!(from_blob(&to_blob(&four)), Some(four));
        }
        assert_eq!(from_blob(&[0; BLOB_BYTES + 1]), None);
        assert_eq!(from_blob(&[0; 8 * HASH_BYTES]), None);
        // One bit: row 2, column 5 goes to row 5, column 2.
        let mut one = [0u8; 32];
        one[4] = 0b0000_0100;
        let mut moved = [0u8; 32];
        moved[10] = 0b0010_0000;
        assert_eq!(Hash(one).transpose(), Hash(moved));
    }

    #[test]
    fn a_pair_is_two_pictures_lower_id_first() {
        let (a, b) = (FileId::new(9), FileId::new(-4));
        let key = PairKey::new(a, b).unwrap();
        assert_eq!((key.lo(), key.hi()), (b, a));
        assert_eq!(PairKey::new(b, a), Some(key));
        assert_eq!(PairKey::new(a, a), None);
    }

    #[test]
    fn a_distance_is_in_the_band_the_partition_gives() {
        for (distance, band) in [
            (0, Some(Band::Band0)),
            (7, Some(Band::Band0)),
            (8, Some(Band::Band1)),
            (15, Some(Band::Band1)),
            (16, Some(Band::Band2)),
            (22, Some(Band::Band2)),
            (23, Some(Band::Band3)),
            (31, Some(Band::Band3)),
            (32, None),
        ] {
            assert_eq!(Band::of(distance), band, "{distance}");
        }
        for d in 0..=MATCH_DISTANCE {
            let holding = Band::ALL.iter().filter(|band| (band.lowest()..=band.highest()).contains(&d)).count();
            assert_eq!(holding, 1, "distance {d}");
        }
    }
}
