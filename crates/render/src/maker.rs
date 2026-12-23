//! A worker's thumbnail and placeholder pipeline: the decode (DCT-scaled, so a thumbnail never decodes more than it
//! needs), the resize and the JPEG encode, and the ThumbHash placeholder of a picture, with the buffers a worker keeps
//! from file to file. What a thumbnail and a placeholder are made of; where thumbnails are kept is `pg_thumbcache`.

use pg_model::analysis::{THUMBHASH_MAX, ThumbHash};
use pg_model::image::View;
use pg_model::turns::Turns;
use std::path::Path;

use pg_codec::decode::{Decoder, MinSize, transform_into};
use pg_codec::encode::{Chroma, JpegEncoder};
use pg_codec::pixels::{Rgb, release_over};
use pg_codec::resize::Resizer;
use pg_model::orientation::Orientation;
use pg_platform::file::ReadFailed;
use pg_span::Class;
use pg_span::TallyHandle;

use crate::display::{self, DECODE_MARGIN, Shown};

/// The steps a worker's picture takes, each a tally of the pass that makes it. They are timed always (a clock read at
/// each end of a step that takes milliseconds), and they are nested steps: they run inside the pipeline's work step of
/// the worker, which is the step that partitions the worker's time. The decode is a thumbnail's and a placeholder's
/// alike (items: the pixels decoded); the resize (items: the pixels it made), the turn (items: the pixels turned) and the
/// encode (items: the JPEG's bytes) are a thumbnail's; the resize and the hash (items: the pixels hashed) a placeholder's.
const DECODE: Class = Class::nested("render.decode");
/// The resize step's class (see [`DECODE`]).
const RESIZE: Class = Class::nested("render.resize");
/// The orientation turn of a thumbnail's scaled pixels (see [`DECODE`]): a copy of the thumbnail, not of the decode.
const TURN: Class = Class::nested("render.turn");
/// The encode step's class (see [`DECODE`]).
const ENCODE: Class = Class::nested("render.encode");
/// The ThumbHash step's class (see [`DECODE`]).
const THUMBHASH: Class = Class::nested("render.thumbhash");
/// A video's poster frame (see [`DECODE`]): FFmpeg's open, seek and decode of the frame, read from the file by FFmpeg
/// itself (so it is disk time too). Items: the frame's pixels as converted.
const VIDEO_FRAME: Class = Class::nested("render.video_frame");
/// The decodes of a thumbnail or a placeholder that libjpeg-turbo refused and the full-size fallback took (one item
/// each, a count and no time): the thumbnail and placeholder passes count the files that took it.
const JPEG_FALLBACK: Class = Class::flow("render.jpeg_fallback");

/// The render steps' tallies of one pass: handles on the pass's span (which declares `tally_scope = true`), made with
/// [`RenderTallies::new`]. A maker call takes one borrowed. It is never stored in a [`Maker`], which is pooled, and a
/// stored handle would keep the pass's span from closing.
pub struct RenderTallies {
    decode: TallyHandle,
    resize: TallyHandle,
    turn: TallyHandle,
    encode: TallyHandle,
    thumbhash: TallyHandle,
    video_frame: TallyHandle,
    jpeg_fallback: TallyHandle,
}

/// The pixels of an image `width` × `height`, as a step's items.
fn pixels(width: usize, height: usize) -> u64 {
    pg_model::num::count_u64(width.saturating_mul(height))
}

impl RenderTallies {
    /// The tallies of the pass whose span is `span`: each step counts into the span's scope.
    pub fn new(span: &tracing::Span) -> RenderTallies {
        RenderTallies {
            decode: pg_span::tally_handle(span, DECODE),
            resize: pg_span::tally_handle(span, RESIZE),
            turn: pg_span::tally_handle(span, TURN),
            encode: pg_span::tally_handle(span, ENCODE),
            thumbhash: pg_span::tally_handle(span, THUMBHASH),
            video_frame: pg_span::tally_handle(span, VIDEO_FRAME),
            jpeg_fallback: pg_span::tally_handle(span, JPEG_FALLBACK),
        }
    }

    /// Tallies that count nothing: a call that is not a pass's (the viewer's and the grid's, which have no span of
    /// their own) passes these.
    pub fn inert() -> RenderTallies {
        RenderTallies::new(&tracing::Span::none())
    }
}

/// Counts a thumbnail's or a placeholder's decode the full-size fallback took (`pg_codec::decode::Info::jpeg_fallback`).
fn count_fallback(tallies: &RenderTallies, jpeg_fallback: bool) {
    if jpeg_fallback {
        tallies.jpeg_fallback.add(None, 1);
        tracing::trace!(outcome = "jpeg_fallback", "render.decode");
    }
}

/// Whether a process's `n`th failure of a class is one the log writes: the 1st, 10th, 100th...
fn is_a_mark(n: u64) -> bool {
    n.checked_ilog10().is_some_and(|exp| 10u64.pow(exp) == n)
}

/// Counts a file's image that couldn't be made, by its class. A leaf has no pass to count in, so the count is the
/// process's: the warn is at the 1st, 10th, 100th... of each class, and the caller that owns the pass counts its own.
fn failed(e: &MakeError) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static UNREADABLE: AtomicU64 = AtomicU64::new(0);
    static UNDECODABLE: AtomicU64 = AtomicU64::new(0);
    let (class, counter) = match e {
        MakeError::Unreadable(_) => ("unreadable", &UNREADABLE),
        MakeError::Undecodable(_) => ("undecodable", &UNDECODABLE),
    };
    let n = counter.fetch_add(1, Ordering::Relaxed).saturating_add(1);
    if is_a_mark(n) {
        tracing::warn!(class, count = n, error = %e, "render.make_failed");
    } else {
        tracing::trace!(class, count = n, error = %e, "render.make_failed");
    }
}

/// The image a placeholder is encoded from is fitted into this many px on its long side (the encoder's blur is at its
/// 100 px).
pub const THUMBHASH_SIDE: usize = 100;
/// The decode a placeholder of a file takes keeps at least this many px on the long side: the fit to [`THUMBHASH_SIDE`]
/// is then a resize of a picture at least twice its size, not of a scaled-down one.
pub const PLACEHOLDER_DECODE_SIDE: usize = 200;

/// libjpeg-turbo q85, 4:2:0 (SSIMULACRA2 ~82). The cache format is JPEG (decided, `docs/plans/PLAN.md` section 6): the
/// fastest to make on demand (~1 ms) and to show (~0.6 ms). Public for the thumbnail pass's `thumbs.config` record.
pub const JPEG_QUALITY: u8 = 85;
/// What a worker keeps of each buffer: a thumbnail decode is DCT-scaled to 4× its height, so this holds a 2048 px
/// high one of a 3:2 photo. A larger image (a PNG, decoded at full size) frees its buffers once it is done. The
/// analysis keeps more (`pg_analysis::analyze`'s full-size decodes, 96 MB): one value for both would over-retain in
/// this pool or churn the analyzer.
pub const MAKER_KEEP_BYTES: usize = 3072 * 2048 * 3;

/// Why an image wasn't made of a file, by what to do about it: tried again later, or not until the file changes.
#[derive(Debug, thiserror::Error)]
pub enum MakeError {
    /// The file couldn't be read: an I/O failure (an offline drive, a file in use, a file gone), which the next try may
    /// not have. A video's reads (its open, its seeks, its packets) are read here; an image's bytes are read before
    /// ([`Maker::make_of_file`]).
    #[error(transparent)]
    Unreadable(ReadFailed),
    /// The file was read and doesn't decode (damaged, truncated, a format the decoder can't take), or the encoder failed:
    /// it fails again until the file changes, or the decoder does ([`pg_model::versions::THUMBS_VERSION`]).
    #[error(transparent)]
    Undecodable(crate::Error),
}

impl MakeError {
    /// A video's frame error: [`MakeError::Unreadable`] when its file couldn't be read ([`pg_video::Error::Unreadable`]).
    fn of_video(e: pg_video::Error) -> MakeError {
        match e {
            pg_video::Error::Unreadable { source, .. } => MakeError::Unreadable(source),
            other => MakeError::Undecodable(other.into()),
        }
    }
}

/// A worker's codecs and buffers for thumbnails, kept from file to file: the import's background pass keeps one
/// per worker, and the app one per image-provider thread.
pub struct Maker {
    decoder: Decoder,
    resizer: Resizer,
    encoder: JpegEncoder,
    /// The decoded image (or a video's frame), the buffer it is oriented through, and its scaled copy.
    image: Rgb,
    spare: Vec<u8>,
    small: Rgb,
    /// The file a request read (the app's: a thumbnail made on a miss, the viewer's decode).
    file: Vec<u8>,
    thumbhasher: thumbhash::Encoder,
}

/// Threads for the viewer's full-size decodes (`Maker::decode_of_file`), through parajpeg. Six
/// of the i7-8700's twelve: on a 7.5 MP camera JPEG a decode takes 30 ms against libjpeg-turbo's 57 ms (19 ms with all
/// twelve), at about twice the CPU time, which leaves the import's workers some of the cores while a photo is shown.
pub const VIEWER_THREADS: usize = 6;

impl Maker {
    /// A maker with a decoder of its own, for the viewer's thread count.
    pub fn new() -> crate::Result<Maker> {
        Ok(Maker {
            decoder: Decoder::with_full_threads(VIEWER_THREADS)?,
            resizer: Resizer::new(),
            encoder: JpegEncoder::new(JPEG_QUALITY, Chroma::Half)?,
            image: Rgb::default(),
            spare: Vec::new(),
            small: Rgb::default(),
            file: Vec::new(),
            thumbhasher: thumbhash::Encoder::default(),
        })
    }

    /// The decoder, for a one-off decode on this thread.
    pub fn decoder(&mut self) -> &mut Decoder {
        &mut self.decoder
    }

    /// The resizer, for the viewer's resizes on this thread: its coefficients and buffers are kept from one resize to the
    /// next.
    pub fn resizer(&mut self) -> &mut Resizer {
        &mut self.resizer
    }

    /// A thumbnail `height` px high of the file at `path`, turned by `turns` (its catalog rotation). The file is read
    /// and made in this one call, so the buffer holds this file's bytes for all of it. A file that can't be read is
    /// [`MakeError::Unreadable`].
    pub fn make_of_file(&mut self, path: &Path, height: usize, turns: Turns) -> Result<Vec<u8>, MakeError> {
        self.make_of_file_with(path, height, turns, &RenderTallies::inert())
    }

    /// [`Maker::make_of_file`], its steps counted into `tallies`.
    pub fn make_of_file_with(
        &mut self,
        path: &Path,
        height: usize,
        turns: Turns,
        tallies: &RenderTallies,
    ) -> Result<Vec<u8>, MakeError> {
        self.read_file(path).map_err(|e| MakeError::Unreadable(ReadFailed::from(e)))?;
        self.make_from_file(height, turns, tallies).inspect_err(failed)
    }

    /// A one-off decode of the file at `path` for the viewer's `view` ([`display::min_size`]), read and decoded in this
    /// one call as [`Maker::make_of_file`] reads it. Its pixels go to new buffers.
    pub fn decode_of_file(&mut self, path: &Path, view: View, turns: Turns) -> Result<Shown, MakeError> {
        self.read_file(path).map_err(|e| MakeError::Unreadable(ReadFailed::from(e)))?;
        self.decode_file(view, turns).inspect_err(failed)
    }

    /// Read the file at `path` whole into the maker's buffer, as `std::fs::read` reads it (the same errors), for
    /// [`Maker::make_from_file`] or [`Maker::decode_file`]. The buffer is kept for the next file, up to
    /// [`MAKER_KEEP_BYTES`].
    fn read_file(&mut self, path: &Path) -> std::io::Result<()> {
        use std::io::Read;
        self.file.clear();
        let result = pg_platform::file::open_path_keep_times(path, None, None)
            .and_then(|mut f| f.read_to_end(&mut self.file))
            .map(drop);
        if result.is_err() {
            release_over(&mut self.file, MAKER_KEEP_BYTES);
        }
        result
    }

    /// [`Maker::make`] of the file [`Maker::read_file`] read.
    fn make_from_file(&mut self, height: usize, turns: Turns, tallies: &RenderTallies) -> Result<Vec<u8>, MakeError> {
        let mut out = Vec::new();
        let result = self.then_trim(|maker| {
            // The file is taken out while it is made, so the maker can be borrowed for the make.
            let file = std::mem::take(&mut maker.file);
            let result = maker.make_image(&file, height, turns, &mut out, tallies).map(drop);
            maker.file = file;
            result
        });
        result.map(|()| out).map_err(MakeError::Undecodable)
    }

    /// A one-off decode of the file [`Maker::read_file`] read, for the viewer's `view` ([`display::min_size`]): its
    /// pixels go to new buffers.
    fn decode_file(&mut self, view: View, turns: Turns) -> Result<Shown, MakeError> {
        let min = display::min_size(view);
        self.then_trim(|maker| display::decode(&mut maker.decoder, &maker.file, min, turns))
            .map(Shown::from)
            .map_err(MakeError::Undecodable)
    }

    /// A thumbnail `height` px high (or the image's own height, if smaller), aspect ratio kept. `turns` is the
    /// file's catalog rotation.
    pub fn make(&mut self, bytes: &[u8], height: usize, turns: Turns) -> Result<Vec<u8>, MakeError> {
        let mut out = Vec::new();
        self.make_into(bytes, height, turns, &mut out).map(|()| out)
    }

    /// [`Maker::make`] into `out` (replacing what it holds), a buffer the caller reuses: the background pass's,
    /// given back by the cache's writer (`pg_thumbcache::ThumbCache::put_batch`).
    pub fn make_into(&mut self, bytes: &[u8], height: usize, turns: Turns, out: &mut Vec<u8>) -> Result<(), MakeError> {
        self.make_into_with(bytes, height, turns, out, &RenderTallies::inert())
    }

    /// [`Maker::make_into`], its steps counted into `tallies`.
    pub fn make_into_with(
        &mut self,
        bytes: &[u8],
        height: usize,
        turns: Turns,
        out: &mut Vec<u8>,
        tallies: &RenderTallies,
    ) -> Result<(), MakeError> {
        self.then_trim(|maker| maker.make_image(bytes, height, turns, out, tallies).map(drop))
            .map_err(MakeError::Undecodable)
            .inspect_err(failed)
    }

    /// [`Maker::make`], with the size of the full image, upright as `turns` and its orientation make it (width, height),
    /// as the decode read it from the file.
    pub fn make_sized(
        &mut self,
        bytes: &[u8],
        height: usize,
        turns: Turns,
    ) -> Result<(Vec<u8>, (u32, u32)), MakeError> {
        let mut out = Vec::new();
        let tallies = RenderTallies::inert();
        let result = self.then_trim(|maker| maker.make_image(bytes, height, turns, &mut out, &tallies));
        result.map(|size| (out, size)).map_err(MakeError::Undecodable)
    }

    /// The thumbnail of `bytes` into `out`; returns the full image's upright size (width, height).
    fn make_image(
        &mut self,
        bytes: &[u8],
        height: usize,
        turns: Turns,
        out: &mut Vec<u8>,
        tallies: &RenderTallies,
    ) -> crate::Result<(u32, u32)> {
        let min = MinSize::Upright(0, height * DECODE_MARGIN);
        // The decode is left as stored: the thumbnail's scale comes before its turn, so the turn touches the thumbnail
        // and not the decoded image, which is several times its size.
        let info = {
            let mut decode = tallies.decode.timer();
            let info = display::decode_stored_into(&mut self.decoder, bytes, min, turns, &mut self.image)?;
            decode.items(pixels(self.image.width, self.image.height));
            info
        };
        count_fallback(tallies, info.jpeg_fallback);
        // The decode's full size is the stored one (it is not oriented): a quarter turn swaps its sides.
        let upright = if info.orientation.swaps_axes() {
            (info.full_height, info.full_width)
        } else {
            (info.full_width, info.full_height)
        };
        self.encode_turned(info.orientation, height, out, tallies)?;
        Ok(upright)
    }

    /// The placeholder (ThumbHash) of the image `bytes`, upright as `turns` makes it: a DCT-scaled decode keeping
    /// [`PLACEHOLDER_DECODE_SIDE`] px on the long side, fitted to [`THUMBHASH_SIDE`] and encoded.
    pub fn placeholder(&mut self, bytes: &[u8], turns: Turns) -> Result<ThumbHash, MakeError> {
        self.placeholder_with(bytes, turns, &RenderTallies::inert())
    }

    /// [`Maker::placeholder`], its steps counted into `tallies`.
    pub fn placeholder_with(
        &mut self,
        bytes: &[u8],
        turns: Turns,
        tallies: &RenderTallies,
    ) -> Result<ThumbHash, MakeError> {
        let min = MinSize::Sides(PLACEHOLDER_DECODE_SIDE, 0);
        self.then_trim(|maker| {
            let decoded = {
                let mut decode = tallies.decode.timer();
                let decoded =
                    display::decode_into(&mut maker.decoder, bytes, min, turns, &mut maker.image, &mut maker.spare);
                decode.items(pixels(maker.image.width, maker.image.height));
                decoded
            };
            decoded.and_then(|info| {
                count_fallback(tallies, info.jpeg_fallback);
                maker.thumbhash_of_image(tallies)
            })
        })
        .map_err(MakeError::Undecodable)
        .inspect_err(failed)
    }

    /// The placeholder of a thumbnail the cache holds (`jpeg`: upright already, so no turns), decoded whole: the same
    /// picture as [`Maker::placeholder`] of the file, at the thumbnail's size.
    pub fn placeholder_of_thumbnail(&mut self, jpeg: &[u8]) -> Result<ThumbHash, MakeError> {
        self.placeholder_of_thumbnail_with(jpeg, &RenderTallies::inert())
    }

    /// [`Maker::placeholder_of_thumbnail`], its steps counted into `tallies`.
    pub fn placeholder_of_thumbnail_with(
        &mut self,
        jpeg: &[u8],
        tallies: &RenderTallies,
    ) -> Result<ThumbHash, MakeError> {
        self.then_trim(|maker| {
            let decoded = {
                let mut decode = tallies.decode.timer();
                let decoded = display::decode_into(
                    &mut maker.decoder,
                    jpeg,
                    MinSize::Full,
                    Turns::NONE,
                    &mut maker.image,
                    &mut maker.spare,
                );
                decode.items(pixels(maker.image.width, maker.image.height));
                decoded
            };
            decoded.and_then(|info| {
                count_fallback(tallies, info.jpeg_fallback);
                maker.thumbhash_of_image(tallies)
            })
        })
        .map_err(MakeError::Undecodable)
        .inspect_err(failed)
    }

    /// The placeholder of a video's frame at `at_ms` (its poster, `turns` the file's rotation), as [`Maker::load_frame`]
    /// decodes it.
    pub fn placeholder_of_frame(&mut self, path: &Path, at_ms: i64, turns: Turns) -> Result<ThumbHash, MakeError> {
        self.placeholder_of_frame_with(path, at_ms, turns, &RenderTallies::inert())
    }

    /// [`Maker::placeholder_of_frame`], its steps counted into `tallies`.
    pub fn placeholder_of_frame_with(
        &mut self,
        path: &Path,
        at_ms: i64,
        turns: Turns,
        tallies: &RenderTallies,
    ) -> Result<ThumbHash, MakeError> {
        self.then_trim(|maker| -> Result<ThumbHash, MakeError> {
            maker.decode_frame(path, at_ms, turns, MinSize::Sides(PLACEHOLDER_DECODE_SIDE, 0), tallies)?;
            maker.thumbhash_of_image(tallies).map_err(MakeError::Undecodable)
        })
        .inspect_err(failed)
    }

    /// The ThumbHash of the decoded image (`self.image`), fitted to [`THUMBHASH_SIDE`] through `small`. The encoder reads
    /// the RGB as it is: the hash of the same pixels as opaque RGBA.
    fn thumbhash_of_image(&mut self, tallies: &RenderTallies) -> crate::Result<ThumbHash> {
        let img = {
            let mut resize = tallies.resize.timer();
            let img = if self.resizer.fit_within(&self.image, THUMBHASH_SIDE, &mut self.small)? {
                &self.small
            } else {
                &self.image
            };
            resize.items(pixels(img.width, img.height));
            img
        };
        let mut bytes = [0; THUMBHASH_MAX];
        let len = {
            let mut hash = tallies.thumbhash.timer();
            hash.items(pixels(img.width, img.height));
            self.thumbhasher.rgb_to_thumb_hash_into(img.width, img.height, &img.pixels, &mut bytes)
        };
        Ok(ThumbHash::encoded(bytes, len))
    }

    /// Decode a video's frame (`video::frame`) into the maker, for [`Maker::encode_frame`]: at the size a `height`-px
    /// thumbnail of it is made from, as [`Maker::make`] decodes a still (the frame is scaled while it is converted).
    pub fn load_frame(&mut self, path: &Path, at_ms: i64, turns: Turns, height: usize) -> Result<(), MakeError> {
        self.load_frame_with(path, at_ms, turns, height, &RenderTallies::inert())
    }

    /// [`Maker::load_frame`], its frame counted into `tallies` (`render.video_frame`).
    pub fn load_frame_with(
        &mut self,
        path: &Path,
        at_ms: i64,
        turns: Turns,
        height: usize,
        tallies: &RenderTallies,
    ) -> Result<(), MakeError> {
        self.decode_frame(path, at_ms, turns, MinSize::Upright(0, height * DECODE_MARGIN), tallies).inspect_err(failed)
    }

    /// [`Maker::load_frame`] at the size `min` asks for: FFmpeg's open, seek and decode, one `render.video_frame` step.
    fn decode_frame(
        &mut self,
        path: &Path,
        at_ms: i64,
        turns: Turns,
        min: MinSize,
        tallies: &RenderTallies,
    ) -> Result<(), MakeError> {
        let result = {
            let mut frame = tallies.video_frame.timer();
            let result = pg_video::frame_into(path, at_ms, turns, min, &mut self.image, &mut self.spare);
            if result.is_ok() {
                frame.items(pixels(self.image.width, self.image.height));
            }
            result
        };
        if result.is_err() {
            self.trim();
        }
        result.map_err(MakeError::of_video)
    }

    /// A thumbnail `height` px high (or the frame's own height) of the frame [`Maker::load_frame`] decoded.
    pub fn encode_frame(&mut self, height: usize) -> Result<Vec<u8>, MakeError> {
        let mut out = Vec::new();
        self.encode_frame_into(height, &mut out).map(|()| out)
    }

    /// [`Maker::encode_frame`] into `out`, as [`Maker::make_into`].
    pub fn encode_frame_into(&mut self, height: usize, out: &mut Vec<u8>) -> Result<(), MakeError> {
        self.encode_frame_into_with(height, out, &RenderTallies::inert())
    }

    /// [`Maker::encode_frame_into`], its steps counted into `tallies`.
    pub fn encode_frame_into_with(
        &mut self,
        height: usize,
        out: &mut Vec<u8>,
        tallies: &RenderTallies,
    ) -> Result<(), MakeError> {
        self.then_trim(|maker| maker.encode_image(height, out, tallies))
            .map_err(MakeError::Undecodable)
            .inspect_err(failed)
    }

    /// The thumbnail of `image`: scaled to `height`, then encoded into `out`.
    fn encode_image(&mut self, height: usize, out: &mut Vec<u8>, tallies: &RenderTallies) -> crate::Result<()> {
        self.encode_turned(Orientation::UPRIGHT, height, out, tallies)
    }

    /// The thumbnail of the decoded image (`self.image`, as stored) shown turned by `orientation`: scaled to `height`
    /// px high once turned, then turned, then encoded into `out`. The scale comes first, on the stored pixels, so the
    /// turn moves the thumbnail's pixels and not the decode's.
    fn encode_turned(
        &mut self,
        orientation: Orientation,
        height: usize,
        out: &mut Vec<u8>,
        tallies: &RenderTallies,
    ) -> crate::Result<()> {
        let scaled = {
            let mut resize = tallies.resize.timer();
            let scaled = if orientation.swaps_axes() {
                self.resizer.to_width(&self.image, height, &mut self.small)?
            } else {
                self.resizer.to_height(&self.image, height, &mut self.small)?
            };
            let made = if scaled { &self.small } else { &self.image };
            resize.items(pixels(made.width, made.height));
            scaled
        };
        let img = if scaled { &mut self.small } else { &mut self.image };
        if orientation != Orientation::UPRIGHT {
            let mut turn = tallies.turn.timer();
            turn.items(pixels(img.width, img.height));
            let (w, h) = transform_into(&img.pixels, img.width, img.height, 3, orientation, &mut self.spare);
            (img.width, img.height) = (w, h);
            std::mem::swap(&mut img.pixels, &mut self.spare);
        }
        let mut encode = tallies.encode.timer();
        let encoded = self.encoder.encode_into(img, out).map_err(crate::Error::Codec);
        encode.items(pg_model::num::count_u64(out.len()));
        encoded
    }

    /// Runs `make` on the maker and then trims what it grew (see [`Maker::trim`]), giving back its result: every method
    /// that decodes or encodes ends this way, so none can skip the trim.
    fn then_trim<T>(&mut self, make: impl FnOnce(&mut Self) -> T) -> T {
        let result = make(self);
        self.trim();
        result
    }

    /// Free what one oversize image grew (see [`MAKER_KEEP_BYTES`]).
    fn trim(&mut self) {
        for buf in [&mut self.image.pixels, &mut self.spare, &mut self.small.pixels, &mut self.file] {
            release_over(buf, MAKER_KEEP_BYTES);
        }
        self.encoder.trim(MAKER_KEEP_BYTES);
        self.decoder.trim(MAKER_KEEP_BYTES);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_analysis::analyze::Analyzer;
    use pg_model::analysis::Analysis;
    use pg_testkit::run_folder;
    use std::path::PathBuf;

    fn pattern(w: usize, h: usize, seed: usize) -> Vec<u8> {
        let value = |i: usize| (i / 3 % w) * 7 + (i / 3 / w) * 3 + (i % 3) * 50 + seed * 31;
        // The low byte of each value: the pattern wraps.
        (0..w * h * 3).map(|i| value(i).to_le_bytes()[0]).collect()
    }

    fn jpeg(w: usize, h: usize, seed: usize) -> Vec<u8> {
        let image = Rgb { width: w, height: h, pixels: pattern(w, h, seed) };
        JpegEncoder::new(90, Chroma::Half).unwrap().encode(&image).unwrap()
    }

    /// A PNG with transparency, flattened onto white when decoded.
    fn png_rgba(w: usize, h: usize, seed: usize) -> Vec<u8> {
        let rgb = pattern(w, h, seed);
        // An alpha ramp that wraps: the low byte of i × 13.
        let alpha = |i: usize| (i * 13).to_le_bytes()[0];
        let rgba: Vec<u8> =
            rgb.as_chunks::<3>().0.iter().enumerate().flat_map(|(i, p)| [p[0], p[1], p[2], alpha(i)]).collect();
        pg_codec::fixtures::png_rgba(u32::try_from(w).unwrap(), u32::try_from(h).unwrap(), &rgba).unwrap()
    }

    fn summary(r: &Analysis) -> impl PartialEq + std::fmt::Debug + use<> {
        (r.format(), r.orientation, r.width, r.height, r.frames)
    }

    // One analyzer and one thumbnail maker for files of every size, format and turn, as a worker keeps them: what a
    // file leaves in their buffers changes nothing of the next one's results.
    #[test]
    fn kept_buffers_give_what_new_ones_do() {
        let files = [
            (jpeg(1200, 800, 1), Turns::new(0)),
            (png_rgba(300, 200, 2), Turns::new(1)),
            (jpeg(640, 480, 3), Turns::new(3)),
            (jpeg(90, 60, 4), Turns::new(2)),
            (png_rgba(40, 700, 5), Turns::new(0)),
        ];
        let mut kept = Analyzer::new().unwrap();
        let mut maker = Maker::new().unwrap();
        for _ in 0..2 {
            for (bytes, turns) in &files {
                let new = || Analyzer::new().unwrap();
                assert_eq!(
                    summary(&kept.analyze(bytes, *turns).unwrap()),
                    summary(&new().analyze(bytes, *turns).unwrap())
                );
                let (a, b) =
                    (kept.hash_image(bytes, *turns).unwrap().hashes, new().hash_image(bytes, *turns).unwrap().hashes);
                assert_eq!((a.file, a.pixels.pixel_hash), (b.file, b.pixels.pixel_hash));
                let (a, b) = (kept.borders(bytes, *turns).unwrap(), new().borders(bytes, *turns).unwrap());
                assert_eq!((a.width, a.height, a.borders), (b.width, b.height, b.borders));
                let thumb = maker.make(bytes, 64, *turns).unwrap();
                assert_eq!(thumb, Maker::new().unwrap().make(bytes, 64, *turns).unwrap());
                let placeholder = maker.placeholder(bytes, *turns).unwrap();
                assert_eq!(placeholder, Maker::new().unwrap().placeholder(bytes, *turns).unwrap());
            }
        }
    }

    // The model's longest ThumbHash is the encoder's own: the literal the model writes must be the encoder's length.
    // The size a sized thumbnail reports is the file's full one, upright: a DCT-scaled JPEG decode and a full PNG one
    // give their files' sizes, and a quarter turn swaps the sides. The thumbnail is the one `make` makes.
    #[test]
    fn a_sized_thumbnail_gives_the_files_upright_size() {
        let mut maker = Maker::new().unwrap();
        let big = jpeg(1200, 800, 1);
        let (thumb, size) = maker.make_sized(&big, 64, Turns::NONE).unwrap();
        assert_eq!(size, (1200, 800), "the full size, not the scaled decode's");
        assert_eq!(thumb, maker.make(&big, 64, Turns::NONE).unwrap());
        assert_eq!(maker.make_sized(&big, 64, Turns::new(1)).unwrap().1, (800, 1200));
        assert_eq!(maker.make_sized(&png_rgba(40, 70, 2), 64, Turns::NONE).unwrap().1, (40, 70));
        assert!(maker.make_sized(b"not an image", 64, Turns::NONE).is_err());
    }

    #[test]
    fn thumbhash_max_is_the_encoders_longest() {
        assert_eq!(THUMBHASH_MAX, thumbhash::MAX_LEN);
    }

    // The placeholder of a file and of the thumbnail the cache keeps of it are both ThumbHashes of the same picture:
    // each decodes to the same size, and to the same mean colour within a few levels.
    #[test]
    fn a_placeholder_of_the_file_and_of_its_thumbnail_are_the_same_picture() {
        let bytes = jpeg(1200, 800, 1);
        let mut maker = Maker::new().unwrap();
        let of_file = maker.placeholder(&bytes, Turns::NONE).unwrap();
        let thumb = maker.make(&bytes, 256, Turns::NONE).unwrap();
        let of_thumb = maker.placeholder_of_thumbnail(&thumb).unwrap();
        let (w1, h1, p1) =
            thumbhash::thumb_hash_to_rgba(of_file.as_slice()).ok().unwrap_or_else(|| panic!("a ThumbHash"));
        let (w2, h2, p2) =
            thumbhash::thumb_hash_to_rgba(of_thumb.as_slice()).ok().unwrap_or_else(|| panic!("a ThumbHash"));
        assert_eq!((w1, h1), (w2, h2));
        let mean = |p: &[u8]| p.iter().map(|&b| u64::from(b)).sum::<u64>() / u64::try_from(p.len()).unwrap();
        assert!(mean(&p1).abs_diff(mean(&p2)) < 4, "{} and {}", mean(&p1), mean(&p2));
    }

    const SCRATCH: &str = "scratch_render";

    // Files read into the maker make the thumbnails and decodes their bytes make, file after file (larger, smaller,
    // missing, not an image), and a missing file fails as `std::fs::read` does.
    #[test]
    fn files_read_into_the_maker_are_their_bytes() {
        let dir = run_folder(SCRATCH, "read-file").unwrap();
        let files: Vec<(PathBuf, Vec<u8>)> = [(640, 480, 1), (64, 48, 2), (1200, 800, 3), (33, 77, 4)]
            .into_iter()
            .enumerate()
            .map(|(i, (w, h, seed))| (dir.join(format!("{i}.jpg")), jpeg(w, h, seed)))
            .chain([(dir.join("text.jpg"), b"not an image".to_vec())])
            .collect();
        for (path, bytes) in &files {
            std::fs::write(path, bytes).unwrap();
        }
        let missing = dir.join("missing.jpg");
        let mut maker = Maker::new().unwrap();
        for _ in 0..2 {
            for (path, bytes) in &files {
                maker.read_file(path).unwrap();
                let made =
                    maker.make_from_file(120, Turns::new(1), &RenderTallies::inert()).map_err(|e| format!("{e:#}"));
                let expected = Maker::new().unwrap().make(bytes, 120, Turns::new(1)).map_err(|e| format!("{e:#}"));
                assert_eq!(made, expected, "{}", path.display());
                maker.read_file(path).unwrap();
                let view = View::Fit(75, 75);
                let decoded = maker.decode_file(view, Turns::new(3)).map(|d| (d.image.width, d.image.pixels));
                let expected =
                    crate::display::decode(&mut Decoder::new().unwrap(), bytes, display::min_size(view), Turns::new(3));
                let expected = expected.map(|d| (d.image.width, d.image.pixels));
                assert_eq!(decoded.map_err(|e| format!("{e:#}")), expected.map_err(|e| format!("{e:#}")));
            }
            let err = maker.read_file(&missing).unwrap_err();
            assert_eq!(err.to_string(), std::fs::read(&missing).unwrap_err().to_string());
        }
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // What a failure is decides whether it is tried again: a video whose file can't be opened is unreadable (an offline
    // drive), an image that is cut short doesn't decode, though the codec's own error under it is an I/O one.
    #[test]
    fn a_file_that_cant_be_opened_is_unreadable_and_a_damaged_one_undecodable() {
        let dir = run_folder(SCRATCH, "make-errors").unwrap();
        let mut maker = Maker::new().unwrap();
        let gone = maker.load_frame(&dir.join("gone.mp4"), 0, Turns::NONE, 64);
        assert!(
            matches!(gone, Err(MakeError::Unreadable(ref e)) if e.io().kind() == std::io::ErrorKind::NotFound),
            "{gone:?}"
        );
        let whole = jpeg(640, 480, 1);
        // Cut inside its frame header (the SOF segment: its marker and length are there, its size is not): the frame
        // is what the decoder can't do without, so the cut file is undecodable. Found by the marker, not an offset.
        let sof = whole.windows(2).position(|w| w == [0xFF, 0xC0] || w == [0xFF, 0xC2]).expect("a frame header");
        let cut = &whole[..sof + 6];
        assert!(matches!(maker.make(cut, 64, Turns::NONE), Err(MakeError::Undecodable(_))));
        assert!(matches!(maker.make(b"not an image", 64, Turns::NONE), Err(MakeError::Undecodable(_))));
        pg_testkit::remove_app_folder(&dir).unwrap();
    }
}
