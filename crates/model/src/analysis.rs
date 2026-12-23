//! What the import computes from one file, as data: the record the catalog stores and the grid reads. Producing it
//! is the job of pg-analysis's `analyze` module. This module is the shape of the result, with no decoding and no I/O.

use alloc::string::String;

use crate::format::Format;
use crate::orientation::Orientation;
use crate::pdq;

/// A file's content hash: the BLAKE3 of its bytes (tier 0a). The import stores it; the write-back makes it again for a
/// file whose metadata it rewrote, so the analysis made from the same pixels stays.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct FileHash(pub [u8; 32]);

impl FileHash {
    /// The hash of `bytes`, loaded.
    pub fn of(bytes: &[u8]) -> FileHash {
        FileHash(*blake3::hash(bytes).as_bytes())
    }

    /// The hash as 64 lowercase hex digits (how the preferences keep it).
    pub fn to_hex(self) -> String {
        crate::text::hex(&self.0)
    }

    /// The hash read back from its 64 hex digits; `None` when the text is not that.
    pub fn from_hex(text: &str) -> Option<FileHash> {
        if text.len() != 64 || !text.bytes().all(|digit| digit.is_ascii_hexdigit()) {
            return None;
        }
        let mut bytes = [0u8; 32];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()?;
        }
        Some(FileHash(bytes))
    }
}

/// The [`FileHash`] of bytes that arrive in pieces: a file read in chunks, too large to load.
#[derive(Clone, Debug, Default)]
pub struct FileHasher(blake3::Hasher);

impl FileHasher {
    /// A hash of nothing yet.
    pub fn new() -> FileHasher {
        FileHasher::default()
    }

    /// Takes the next `bytes` of the file.
    pub fn feed(&mut self, bytes: &[u8]) {
        /// Ends the borrow the hasher gives back for a chain of calls.
        fn done(_: &mut blake3::Hasher) {}
        done(self.0.update(bytes));
    }

    /// The hash of every byte taken: [`FileHash::of`] all of them.
    pub fn finish(&self) -> FileHash {
        FileHash(*self.0.finalize().as_bytes())
    }
}

/// One file's analysis: what every file has, and the facts of its kind (an image's or a video's).
#[derive(Clone)]
pub struct Analysis {
    /// The version of the producer that made it (`pg_model::versions::IMPORT_VERSION`); an older one's are redone.
    pub version: i64,
    /// EXIF orientation (1–8) the file asks for (a video's display matrix), with the catalog turns the analysis was made at.
    pub orientation: Orientation,
    /// The file's own EXIF orientation (1–8), without the catalog turns: the tag as the file holds it, exact after each
    /// turn written into the file.
    pub exif_orientation: Orientation,
    /// Upright full-size dimensions.
    pub width: u32,
    /// Upright full-size height, as `width` is.
    pub height: u32,
    /// Frames in the file (more than one: animated); an image's analysis is of the first.
    pub frames: u32,
    /// When the file says it was taken, if it does.
    pub taken: Option<Taken>,
    /// What kind of file it is, and its facts.
    pub media: Media,
}

/// When a file was taken: a wall-clock time (no time zone: what the camera's clock showed), or a UTC instant (a
/// video's creation time). The catalog filters and sorts by the wall clock: a UTC instant is shown as the wall clock
/// of this computer's zone, and kept as the instant too, so the wall clock can be computed again for another zone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Taken {
    /// The camera's wall-clock time, in seconds.
    Wall(i64),
    /// A UTC instant, in seconds.
    Utc(i64),
}

impl Taken {
    /// The seconds the catalog stores, and whether they are a UTC instant (the catalog converts that to this
    /// computer's wall clock, and keeps the instant as `analysis.taken_utc`).
    pub fn parts(self) -> (i64, bool) {
        match self {
            Taken::Wall(t) => (t, false),
            Taken::Utc(t) => (t, true),
        }
    }
}

/// The facts of a file's kind.
#[derive(Clone)]
pub enum Media {
    /// A still image's facts.
    Image(ImageFacts),
    /// A video's facts.
    Video(VideoFacts),
}

/// A still image's facts: its format and the rating the file itself holds. Its duplicate hashes are the Hashes pass's
/// ([`ImageHashes`]), not the import's.
#[derive(Clone)]
pub struct ImageFacts {
    /// The image's format.
    pub format: Format,
    /// The rating the file itself holds (`Meta::rating`), for the catalog's three-way sync.
    pub file_rating: Option<crate::rating::Rating>,
}

/// A still image's duplicate hashes: the file's (tier 0a) and the pixels' (tiers 0b and 1). The Hashes pass makes them
/// (`pg_import::hashes`); the import does not.
#[derive(Clone)]
pub struct ImageHashes {
    /// BLAKE3 of the file bytes (tier 0a).
    pub file: FileHash,
    /// The pixels' hashes (tiers 0b and 1).
    pub pixels: PixelHashes,
}

/// A still image's pixel hashes.
#[derive(Clone)]
pub struct PixelHashes {
    /// XXH3-128 of the upright decoded pixels (tier 0b), see `pg_analysis::analyze::pixel_hash`.
    pub pixel_hash: [u8; 16],
    /// The PDQ perceptual hash of the pixels (tier 1), which finds near-duplicates.
    pub pdq: pdq::Pdq,
}

/// A video's facts: its codec, its length, and where the frame its thumbnails and placeholder come from is. The times are
/// in milliseconds, held as the grid holds them (`u32`): a length that is not known is [`crate::grid::Entry::NO_DURATION`], which the
/// catalog stores as NULL.
#[derive(Clone)]
pub struct VideoFacts {
    /// The video codec's short name.
    pub codec: &'static str,
    /// The length, in milliseconds.
    pub duration_ms: u32,
    /// The time of the frame the thumbnails come from, in milliseconds.
    pub poster_ms: u32,
}

impl Analysis {
    /// The format's name for an image, or the codec for a video. The catalog stores them apart: an image's format as its
    /// code (`analysis.format`), a video's codec as its name (`analysis.codec`).
    pub fn format(&self) -> &'static str {
        match &self.media {
            Media::Image(image) => image.format.key(),
            Media::Video(video) => video.codec,
        }
    }

    /// The image's facts, if the file is an image.
    pub fn image(&self) -> Option<&ImageFacts> {
        match &self.media {
            Media::Image(image) => Some(image),
            Media::Video(_) => None,
        }
    }

    /// The video's facts, if the file is a video.
    pub fn video(&self) -> Option<&VideoFacts> {
        match &self.media {
            Media::Video(video) => Some(video),
            Media::Image(_) => None,
        }
    }
}

/// The hashing decode keeps at least this many pixels on the upright long side (the import's decode rule, shared by
/// the analysis and the tools that time it)…
pub const DECODE_MIN_LONG: usize = 512;
/// …and on the short side, so the later SSCD input (320 px, tier 2) can come from the same decode rule.
pub const DECODE_MIN_SHORT: usize = 320;

/// The DCT scale denominator (1, 2, 4 or 8) a JPEG decodes at so that its draft keeps at least `min_w` pixels across and
/// `min_h` down, both already oriented to the image. libjpeg-turbo rounds a scaled size up, and so does this test. 1 when
/// no scale keeps both.
pub fn jpeg_scale_denom_min(w: usize, h: usize, min_w: usize, min_h: usize) -> usize {
    [8, 4, 2].into_iter().find(|&d| w.div_ceil(d) >= min_w && h.div_ceil(d) >= min_h).unwrap_or(1)
}

/// The scale denominator of the analysis's decode rule for a `w` x `h` JPEG: the long side keeps `min_long` and the short
/// side `min_short` (the width is the long side when `w >= h`). The rule is written once, here: codec decodes by it, and
/// the eval's Python and Rust copies are pinned to its golden size table (crates/model/tests/data/jpeg_scale_golden.csv).
pub fn jpeg_scale_denom(w: usize, h: usize, min_long: usize, min_short: usize) -> usize {
    let (min_w, min_h) = if w >= h { (min_long, min_short) } else { (min_short, min_long) };
    jpeg_scale_denom_min(w, h, min_w, min_h)
}
/// PDQ input: fitted into 512 px by the resizer (MKS2021 on sRGB bytes, sRGB bytes out), which PDQ's luminance step
/// reads as its spec says (hashing.pdf pp. 10-11).
pub const PDQ_SIDE: usize = 512;

/// The longest ThumbHash: 25 bytes with alpha, 24 opaque. It is the vendored encoder's `MAX_LEN` as a literal (the
/// encoder is not a dependency of the model); the `thumbhash_max_is_the_encoders_longest` test in pg-render checks the two are equal.
pub const THUMBHASH_MAX: usize = 25;

/// A ThumbHash (a placeholder's `hash`, `placeholders`), held inline: the grid's placeholder.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ThumbHash {
    bytes: [u8; THUMBHASH_MAX],
    len: u8,
}

impl ThumbHash {
    /// `None` for one longer than any ThumbHash, which only a damaged catalog holds.
    pub fn new(hash: &[u8]) -> Option<ThumbHash> {
        let mut bytes = [0; THUMBHASH_MAX];
        bytes.get_mut(..hash.len())?.copy_from_slice(hash);
        Some(ThumbHash { bytes, len: u8::try_from(hash.len()).ok()? })
    }

    /// A hash the encoder wrote into `bytes`, as its first `len` bytes; all of them for a `len` past the buffer.
    pub fn encoded(bytes: [u8; THUMBHASH_MAX], len: usize) -> ThumbHash {
        ThumbHash { bytes, len: u8::try_from(len.min(THUMBHASH_MAX)).unwrap_or(u8::MAX) }
    }

    /// The hash's bytes; all of the buffer for a length past it, which no encoder writes.
    pub fn as_slice(&self) -> &[u8] {
        self.bytes.get(..usize::from(self.len)).unwrap_or(&self.bytes)
    }
}

#[cfg(test)]
mod hash_tests {
    use alloc::string::String;

    use super::{FileHash, FileHasher};

    #[test]
    fn a_hash_made_in_pieces_is_the_hash_of_the_whole() {
        let mut hasher = FileHasher::new();
        assert_eq!(hasher.finish(), FileHash::of(b""));
        hasher.feed(b"pic");
        hasher.feed(b"");
        hasher.feed(b"ture");
        assert_eq!(hasher.finish(), FileHash::of(b"picture"));
    }

    #[test]
    fn a_hash_reads_back_from_its_hex() {
        let hash = FileHash::of(b"picture");
        let hex = hash.to_hex();
        assert_eq!(hex.len(), 64);
        assert_eq!(FileHash::from_hex(&hex), Some(hash));
        assert_eq!(FileHash::from_hex(&hex.to_uppercase()), Some(hash), "either case reads back");
        assert_eq!(FileHash::from_hex("abc"), None, "too short");
        assert_eq!(FileHash::from_hex(&"g".repeat(64)), None, "not hex");
        let signed = String::from("+") + hex.get(1..).unwrap_or_default();
        assert_eq!(FileHash::from_hex(&signed), None, "a sign is not a digit");
    }
}
