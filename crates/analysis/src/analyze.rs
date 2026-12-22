//! What the import computes from one file: what it is and how big it is, from its header and its container, with no
//! decoding. The pixel work (the duplicate hashes, the thumbnails, the placeholders, the borders) is a pass of its own
//! after the import.

use crate::{Error, Failures, Result, count_failure, side};
use pg_model::turns::Turns;
use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;

use crate::borders::{self, Detector};
use crate::pdq;
use pg_codec::decode::{Decoder, MinSize, Request};
use pg_codec::pixels::{Rgb, release_over};
use pg_codec::resize::Resizer;
use pg_metadata::{Meta, MetaScratch};
use pg_model::analysis::{
    Analysis, DECODE_MIN_LONG, DECODE_MIN_SHORT, FileHash, ImageFacts, ImageHashes, Media, PDQ_SIDE, PixelHashes,
    Taken, VideoFacts,
};
use pg_model::bytes::ByteUnits;
use pg_model::detection::{self, Detection};
use pg_model::format::Format;

/// The chunk a video's hash reads at a time: a stop waits for one chunk at most (a few milliseconds at a disk's rate),
/// not for the whole file (section 7: about 6 s per GB on a hard disk).
pub const HASH_CHUNK: usize = usize::MIB;

// The steps of a file's analysis and hashing, inside the worker's `pipeline.work` (or `pipeline.streamed`) step: nested.
/// The import: the container's metadata (`Meta::read`).
const META: pg_span::Class = pg_span::Class::nested("analysis.meta");
/// The import: the decoder's dimensions and orientation, from the header.
const DIMS: pg_span::Class = pg_span::Class::nested("analysis.dims");
/// The import: a video's probe through FFmpeg (its disk I/O included).
const PROBE: pg_span::Class = pg_span::Class::nested("analysis.probe");
/// The Hashes pass: the decode at the hashing size.
const DECODE: pg_span::Class = pg_span::Class::nested("hashes.decode");
/// The Hashes pass: the file's content hash (BLAKE3 of its bytes).
const FILE_HASH: pg_span::Class = pg_span::Class::nested("hashes.file_hash");
/// The Hashes pass: the fit to PDQ's size, the eight PDQ hashes and the pixel hash.
const PDQ: pg_span::Class = pg_span::Class::nested("hashes.pdq");
/// The Hashes pass: one chunk of a video's file read for its hash (items: its bytes).
const VIDEO_READ: pg_span::Class = pg_span::Class::nested("hashes.video_read");
/// The Hashes pass: one chunk of a video's file hashed (items: its bytes).
const VIDEO_HASH: pg_span::Class = pg_span::Class::nested("hashes.video_hash");
/// The borders pass: the metadata, the full-size decode, and the detection.
const BORDERS_META: pg_span::Class = pg_span::Class::nested("borders.meta");
const BORDERS_DECODE: pg_span::Class = pg_span::Class::nested("borders.decode");
const BORDERS_DETECT: pg_span::Class = pg_span::Class::nested("borders.detect");

/// The content hash of a file streamed from `path`, for a video (not read whole): `FileHash::of` its bytes, read in
/// chunks of [`HASH_CHUNK`] with `stopped` asked before each. `None` when it said stop first: not hashed yet. Each chunk
/// is a tick, a `hashes.video_read` and a `hashes.video_hash` step (items: its bytes), so a long video's hash moves and
/// its I/O is told from its hashing.
fn file_hash_of(path: &Path, stopped: &dyn Fn() -> bool) -> io::Result<Option<FileHash>> {
    let mut file = pg_platform::file::open_path_keep_times(path, Some(pg_platform::file::ReadHint::Sequential), None)?;
    let mut hasher = blake3::Hasher::new();
    let mut chunk = vec![0u8; HASH_CHUNK];
    let mut total = 0u64;
    loop {
        if stopped() {
            return Ok(None);
        }
        let read = {
            let mut step = pg_span::tally_timer(VIDEO_READ);
            let read = match file.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => read,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            step.items(u64::try_from(read).unwrap_or(u64::MAX));
            read
        };
        pg_span::tick();
        total = total.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
        let mut step = pg_span::tally_timer(VIDEO_HASH);
        // `Write::write_all` is `update` for a blake3 hasher: it never fails, so the `?` is never taken.
        io::Write::write_all(&mut hasher, chunk.get(..read).unwrap_or_default())?;
        step.items(u64::try_from(read).unwrap_or(u64::MAX));
    }
    pg_span::trace("hashes.video_bytes", total);
    Ok(Some(FileHash(*hasher.finalize().as_bytes())))
}

/// A worker's buffers for one file's decode, scaled copies and hashes, kept from file to file (a file larger than
/// `ANALYZER_KEEP_BYTES` frees them after it). Its methods are the import's analysis, the Hashes pass and the borders pass.
pub struct Analyzer {
    decoder: Decoder,
    resizer: Resizer,
    hasher: pdq::Hasher,
    detector: Detector,
    /// The decoded image (for the hashes and the borders)...
    pub(crate) image: Rgb,
    /// ...and the buffer it is oriented through.
    pub(crate) spare: Vec<u8>,
    /// The image fitted for PDQ.
    pdq_in: Rgb,
    /// What reading each file's metadata works in.
    meta: MetaScratch,
    /// The pass's count of failures by class, when the pass keeps one ([`Analyzer::with_failures`]).
    failures: Option<Arc<Failures>>,
}

/// What a worker keeps of each buffer: a 32 MP RGB image's pixels. A larger file's are freed once it is done. The analysis
/// decodes full-size pictures, so its buffers are sized for those; the thumbnail makers decode DCT-scaled and keep far
/// less (`pg_render::maker::MAKER_KEEP_BYTES`). One value for both would over-retain in the maker pool or churn this one.
const ANALYZER_KEEP_BYTES: usize = 32_000_000 * 3;

impl Analyzer {
    /// An analyzer with its own decoder and resizer, for one worker's files.
    pub fn new() -> Result<Analyzer> {
        Ok(Analyzer {
            decoder: Decoder::new()?,
            resizer: Resizer::new(),
            hasher: pdq::Hasher::default(),
            detector: Detector::default(),
            image: Rgb::default(),
            spare: Vec::new(),
            pdq_in: Rgb::default(),
            meta: MetaScratch::default(),
            failures: None,
        })
    }

    /// [`Analyzer::new`], counting its failures by class in `failures` too: a pass's workers share one, and the pass
    /// reports its totals when it ends ([`Failures::log`]).
    pub fn with_failures(failures: Arc<Failures>) -> Result<Analyzer> {
        let mut analyzer = Analyzer::new()?;
        analyzer.failures = Some(failures);
        Ok(analyzer)
    }

    /// Counts a failure: in the process's count by class (`pg_platform::diag`), and in the pass's, if it keeps one.
    fn count(&self, error: &Error) {
        count_failure(error.class(), error);
        if let Some(failures) = &self.failures {
            failures.add(error);
        }
    }

    /// The import's analysis of an image, from its header alone: no pixels are decoded. `turns`: the file's catalog
    /// rotation (quarter turns clockwise), part of what "upright" means.
    pub fn analyze(&mut self, bytes: &[u8], turns: Turns) -> Result<Analysis> {
        let analyzed = self.analyze_image(bytes, turns);
        if let Err(e) = &analyzed {
            self.count(e);
        }
        analyzed
    }

    /// The import's analysis of a video: upright size, duration, codec, recording date and frame count, from the
    /// container's headers (`pg_video::probe`, an `analysis.probe` step). The poster frame is decoded later, by the
    /// thumbnail and placeholder passes. `turns` is the catalog rotation.
    pub fn video(&mut self, path: &Path, turns: Turns) -> Result<Analysis> {
        let analyzed = {
            let _step = pg_span::tally_timer(PROBE);
            analyze_video(path, turns)
        };
        if let Err(e) = &analyzed {
            self.count(e);
        }
        analyzed
    }

    /// The duplicate hashes of an image, for the Hashes pass: decoded at the hashing size, and the same values whenever
    /// they are made.
    pub fn hash_image(&mut self, bytes: &[u8], turns: Turns) -> Result<HashedImage> {
        let result = self.hash_decoded(bytes, turns);
        if let Err(e) = &result {
            self.count(e);
        }
        self.trim();
        result
    }

    /// The file hash (tier 0a) of a video, streamed from `path` in chunks, for the Hashes pass. `stopped` is asked between
    /// chunks: `None` when it said stop, not hashed yet (not a failure: the file stays owed).
    pub fn video_file_hash(&self, path: &Path, stopped: &dyn Fn() -> bool) -> Result<Option<FileHash>> {
        file_hash_of(path, stopped)
            .map_err(|source| Error::Read { path: path.to_path_buf(), source })
            .inspect_err(|e| self.count(e))
    }

    /// The import's analysis: the format sniffed, then the metadata (`analysis.meta`) and the dimensions from the header
    /// (`analysis.dims`), each a step of its own.
    fn analyze_image(&mut self, bytes: &[u8], turns: Turns) -> Result<Analysis> {
        let format = Format::sniff(bytes).ok_or(Error::Invalid("unknown image format"))?;
        let meta = {
            let _step = pg_span::tally_timer(META);
            Meta::read(bytes, format, &mut self.meta)
        };
        let dims = {
            let _step = pg_span::tally_timer(DIMS);
            self.decoder.dimensions(bytes, format, meta.orientation, turns)?
        };
        Ok(Analysis {
            version: pg_model::versions::IMPORT_VERSION,
            orientation: dims.orientation,
            exif_orientation: meta.orientation,
            width: dims.width,
            height: dims.height,
            frames: meta.frames,
            taken: meta.taken.map(Taken::Wall),
            media: Media::Image(ImageFacts { format, file_rating: meta.rating }),
        })
    }

    /// Decodes an image for its duplicate hashes, at the hashing decode's size: the metadata (`analysis.meta`), the decode
    /// (`hashes.decode`), the file's content hash (`hashes.file_hash`) and the PDQ and pixel hashes (`hashes.pdq`), each a
    /// step of its own.
    fn hash_decoded(&mut self, bytes: &[u8], turns: Turns) -> Result<HashedImage> {
        let format = Format::sniff(bytes).ok_or(Error::Invalid("unknown image format"))?;
        let meta = {
            let _step = pg_span::tally_timer(META);
            Meta::read(bytes, format, &mut self.meta)
        };
        let min = MinSize::Sides(DECODE_MIN_LONG, DECODE_MIN_SHORT);
        let (image, spare) = (&mut self.image, &mut self.spare);
        let info = {
            let _step = pg_span::tally_timer(DECODE);
            self.decoder.decode_into(bytes, Request { format, exif: meta.orientation, min, turns }, image, spare)?
        };
        let file = {
            let mut step = pg_span::tally_timer(FILE_HASH);
            step.items(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
            FileHash::of(bytes)
        };
        let hashes = {
            let _step = pg_span::tally_timer(PDQ);
            image_hashes(file, &self.image, &mut self.resizer, &mut self.pdq_in, &mut self.hasher)?
        };
        Ok(HashedImage { hashes, jpeg_fallback: info.jpeg_fallback })
    }

    /// The borders of a file ([`borders::detect`] on its stored pixels, at full size), looked for after the
    /// import, in a pass of their own. `None` for animated images and images too small to look at.
    pub fn borders(&mut self, bytes: &[u8], turns: Turns) -> Result<FileBorders> {
        let result = self.find_borders(bytes, turns);
        if let Err(e) = &result {
            self.count(e);
        }
        self.trim();
        result
    }

    /// The borders: the metadata (`borders.meta`), the full-size decode (`borders.decode`) and the detection
    /// (`borders.detect`), each a step of its own.
    fn find_borders(&mut self, bytes: &[u8], turns: Turns) -> Result<FileBorders> {
        let format = Format::sniff(bytes).ok_or(Error::Invalid("unknown image format"))?;
        let meta = {
            let _step = pg_span::tally_timer(BORDERS_META);
            Meta::read(bytes, format, &mut self.meta)
        };
        let request = Request { format, exif: meta.orientation, min: MinSize::Full, turns };
        let info = {
            // Items: the pixels decoded (the stored size: the decode is full size).
            let mut step = pg_span::tally_timer(BORDERS_DECODE);
            let info = self.decoder.decode_stored_into(bytes, request, &mut self.image)?;
            step.items(u64::from(info.full_width).saturating_mul(u64::from(info.full_height)));
            info
        };
        let frames = meta.frames;
        // The stored size, upright as `analysis.width/height` are (the crop's cut is of the stored pixels).
        let (width, height) = if info.orientation.swaps_axes() {
            (info.full_height, info.full_width)
        } else {
            (info.full_width, info.full_height)
        };
        let borders = (frames <= 1 && pg_model::num::index(width.min(height)) >= detection::MIN_SIDE)
            .then(|| {
                let _step = pg_span::tally_timer(BORDERS_DETECT);
                self.detector.detect(&self.image, &borders::Params::default())
            })
            .transpose()?;
        // Not looked for: animated, or too small to look at (the catalog stores none for it).
        let outcome = if borders.is_some() { "detected" } else { "not_looked_for" };
        tracing::trace!(outcome, frames, jpeg_fallback = info.jpeg_fallback, "analysis.borders");
        Ok(FileBorders { width, height, borders, jpeg_fallback: info.jpeg_fallback })
    }

    /// Free what one oversize file grew (see [`ANALYZER_KEEP_BYTES`]).
    pub(crate) fn trim(&mut self) {
        for buf in [&mut self.image.pixels, &mut self.spare, &mut self.pdq_in.pixels] {
            release_over(buf, ANALYZER_KEEP_BYTES);
        }
        self.decoder.trim(ANALYZER_KEEP_BYTES);
        self.detector.trim(ANALYZER_KEEP_BYTES);
    }
}

/// What [`Analyzer::hash_image`] made of an image: its duplicate hashes, and whether libjpeg-turbo refused its JPEG so the
/// full-size fallback decoded it (`pg_codec::decode::Info::jpeg_fallback`), for the Hashes pass's count.
pub struct HashedImage {
    /// The duplicate hashes.
    pub hashes: ImageHashes,
    /// The decode took the full-size fallback.
    pub jpeg_fallback: bool,
}

/// What [`Analyzer::borders`] found.
pub struct FileBorders {
    /// The stored size, upright (what `analysis.width/height` hold): the borders pass checks the header's dimensions
    /// against it.
    pub width: u32,
    /// The stored height, upright, as `width` is.
    pub height: u32,
    /// `None`: not looked for (animated, tiny).
    pub borders: Option<Detection>,
    /// The decode took the full-size fallback (`pg_codec::decode::Info::jpeg_fallback`), for the borders pass's count.
    pub jpeg_fallback: bool,
}

/// The duplicate hashes of an upright decoded image and of its file's bytes (`file`): the one definition the Hashes pass
/// makes. The PDQ input is the image fitted into [`PDQ_SIDE`] (`pdq_in` is its buffer).
fn image_hashes(
    file: FileHash,
    img: &Rgb,
    resizer: &mut Resizer,
    pdq_in: &mut Rgb,
    hasher: &mut pdq::Hasher,
) -> Result<ImageHashes> {
    let pdq_img = if resizer.fit_within(img, PDQ_SIDE, pdq_in)? { &*pdq_in } else { img };
    let pdq = hasher.hash_rgb_dihedral(&pdq_img.pixels, pdq_img.width, pdq_img.height);
    Ok(ImageHashes { file, pixels: PixelHashes { pixel_hash: pixel_hash(img)?, pdq } })
}

/// Hash of the upright pixels at the decode scale. The scale depends only on the stored size, so two files with
/// the same image data (re-saved metadata, a different container, lossless re-wraps like progressive <-> baseline)
/// hash equal. The same pixels in a different codec (JPEG vs PNG) usually decode at a different scale and don't;
/// tier 1 finds those at PDQ distance 0. An error for a side over `u32::MAX`, which the hash takes as 4 bytes.
pub fn pixel_hash(img: &Rgb) -> Result<[u8; 16]> {
    let mut h = xxhash_rust::xxh3::Xxh3::new();
    h.update(&side(img.width, "image width over u32")?.to_le_bytes());
    h.update(&side(img.height, "image height over u32")?.to_le_bytes());
    h.update(&img.pixels);
    Ok(h.digest128().to_le_bytes())
}

fn analyze_video(path: &Path, turns: Turns) -> Result<Analysis> {
    let p = pg_video::probe(path)?;
    let poster = pg_video::poster_ms(p.duration_ms);
    let duration_ms = match u32::try_from(p.duration_ms) {
        Ok(ms) => ms,
        Err(_) => {
            tracing::trace!(duration_ms = p.duration_ms, "analysis.video: the length is no grid u32: taken as unknown");
            pg_model::grid::Entry::NO_DURATION
        }
    };
    let (width, height) = if turns.swaps_axes() { (p.height, p.width) } else { (p.width, p.height) };
    Ok(Analysis {
        version: pg_model::versions::IMPORT_VERSION,
        // The stills' orientation includes the catalog turn (`decode_into`); the video's must too, or its stored
        // size and its shown orientation disagree. `width`/`height` above already carry the display matrix.
        orientation: p.orientation.compose(turns),
        exif_orientation: p.orientation,
        width,
        height,
        frames: p.frames,
        taken: p.taken,
        // An unknown length is the grid's sentinel; the poster is clamped to 0..=POSTER_MAX_MS by `poster_ms`.
        media: Media::Video(VideoFacts { codec: p.codec, duration_ms, poster_ms: u32::try_from(poster).unwrap_or(0) }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // A streamed file (a video) hashes as its loaded bytes do: one digest for both ways in.
    #[test]
    fn a_streamed_file_hashes_as_its_bytes_do() {
        let dir = pg_testkit::run_folder("scratch_analysis", "analysis").unwrap();
        let bytes: Vec<u8> =
            (0..3_000_000u32).map(|i| u8::try_from(i.wrapping_mul(2_654_435_761) >> 24).unwrap()).collect();
        let path = dir.join("streamed.bin");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(file_hash_of(&path, &|| false).unwrap(), Some(FileHash::of(&bytes)));
        assert!(file_hash_of(&dir.join("missing.bin"), &|| false).is_err());
    }

    // A stop is looked for between chunks (section 7): asked after the first chunk, the hash stops there, having read
    // one chunk, and says "not hashed yet" rather than failing.
    #[test]
    fn a_video_hash_stops_within_one_chunk() {
        let dir = pg_testkit::run_folder("scratch_analysis", "analysis-stop").unwrap();
        let path = dir.join("long.bin");
        std::fs::write(&path, vec![7u8; HASH_CHUNK * 4]).unwrap();
        let asked = std::sync::atomic::AtomicUsize::new(0);
        let stopped = || asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 1;
        assert_eq!(file_hash_of(&path, &stopped).unwrap(), None);
        assert_eq!(asked.load(std::sync::atomic::Ordering::Relaxed), 2, "asked before the first chunk and the second");
    }

    // The duplicate hashes are the same whenever they are made: the decode at the hashing size is deterministic, and the
    // import stores none.
    #[test]
    fn the_hashes_are_made_from_the_same_decode_each_time() {
        let bytes = pg_codec::fixtures::png_rgb(8, 8, &[128; 192]).unwrap();
        let mut analyzer = Analyzer::new().unwrap();
        let turns = pg_model::turns::Turns::NONE;
        let first = analyzer.hash_image(&bytes, turns).unwrap().hashes;
        let again = analyzer.hash_image(&bytes, turns).unwrap().hashes;
        assert_eq!(first.file, again.file);
        assert_eq!(first.pixels.pixel_hash, again.pixels.pixel_hash);
        assert_eq!(
            pg_model::pdq::to_blob(&first.pixels.pdq.orientations),
            pg_model::pdq::to_blob(&again.pixels.pdq.orientations)
        );
    }
}
