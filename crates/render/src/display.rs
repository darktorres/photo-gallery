//! What a file shows as: its pixels turned upright (the EXIF orientation, then the catalog's quarter turns), decoded
//! at the smallest size a caller needs. The one place that reads a file's EXIF orientation for decoding, so the codec
//! ([`pg_codec::decode`]) takes the orientation as a value and reads no metadata itself.
//!
//! The viewer's pipeline is here too: the decode a [`View`] asks for ([`min_size`]), a kept decode reused while it is
//! big enough ([`Shown::covers`]), the fit and the zoomed region ([`Shown::resized`]), a video's poster frame
//! ([`poster`]) and the ThumbHash placeholder ([`placeholder`]), as premultiplied RGBA ([`Rgba`]).

use std::path::Path;

use crate::{Error, Result};
use pg_codec::decode::{Decoded, Decoder, Info, MinSize, Request, transform};
use pg_codec::pixels::Rgb;
use pg_codec::resize::Resizer;
use pg_model::format::Format;
use pg_model::image::View;
use pg_model::num::count;
use pg_model::orientation::Orientation;
use pg_model::turns::Turns;

/// The margin a DCT-scaled decode keeps over its target, per side: a decode at least `DECODE_MARGIN` times the target's
/// width and height has `DECODE_MARGIN²` (16) times its pixels. The resize from such a decode matched a full decode with
/// Lanczos3; not re-measured with MKS2021. The thumbnails' decode and the viewer's keep this margin.
pub(crate) const DECODE_MARGIN: usize = 4;

/// Decode `bytes` upright at the smallest DCT scale that keeps `min` (full size if the image is smaller) into a
/// worker's buffers, which keep their capacity from file to file: the pixels go into `image`, oriented through
/// `spare`. `turns` is the catalog rotation (`files.rotation`, quarter turns clockwise), applied after the EXIF
/// orientation.
pub fn decode_into(
    decoder: &mut Decoder,
    bytes: &[u8],
    min: MinSize,
    turns: Turns,
    image: &mut Rgb,
    spare: &mut Vec<u8>,
) -> Result<Info> {
    let format = Format::sniff(bytes).ok_or(Error::Invalid("unknown image format"))?;
    let exif = pg_metadata::orientation(bytes, format);
    decoder.decode_into(bytes, Request { format, exif, min, turns }, image, spare).map_err(Error::Codec)
}

/// The EXIF orientation the file's own tag holds, without any catalog turns (1 when it holds none, or isn't an image).
pub fn orientation_of(bytes: &[u8]) -> Orientation {
    Format::sniff(bytes).map_or(Orientation::UPRIGHT, |format| pg_metadata::orientation(bytes, format))
}

/// [`decode_into`] as the file stores it: the pixels into `image`, not yet turned. The caller scales them before it turns
/// them (a thumbnail's resize comes first), by the returned `Info::orientation`, which carries `turns` too.
pub fn decode_stored_into(
    decoder: &mut Decoder,
    bytes: &[u8],
    min: MinSize,
    turns: Turns,
    image: &mut Rgb,
) -> Result<Info> {
    let format = Format::sniff(bytes).ok_or(Error::Invalid("unknown image format"))?;
    let exif = pg_metadata::orientation(bytes, format);
    decoder.decode_stored_into(bytes, Request { format, exif, min, turns }, image).map_err(Error::Codec)
}

/// [`decode_into`] into new buffers: a one-off decode.
pub fn decode(decoder: &mut Decoder, bytes: &[u8], min: MinSize, turns: Turns) -> Result<Decoded> {
    let mut image = Rgb::default();
    let info = decode_into(decoder, bytes, min, turns, &mut image, &mut Vec::new())?;
    Ok(Decoded { image, info })
}

/// The least the viewer decodes for `view`: each side at least `DECODE_MARGIN` (4×) the view's, so 16× its pixels (the
/// margin the thumbnails keep too).
pub fn min_size(view: View) -> MinSize {
    match view {
        View::Fit(w, h) => MinSize::Fit(w * DECODE_MARGIN, h * DECODE_MARGIN),
        // A zoomed region is cut from the full decode. A scaled decode grows as the user zooms in, so it would be made
        // again at every step, and the sharp part would trail the zoom. The full decode is kept (`Images::last_decodes`),
        // and every later region of the picture is a resample of it.
        View::Full | View::Region(..) => MinSize::Full,
    }
}

/// A decode as the viewer keeps it: upright, possibly DCT-scaled, with the upright full size of the image it is of.
pub struct Shown {
    pub(crate) full: (usize, usize),
    pub(crate) image: Rgb,
}

impl From<Decoded> for Shown {
    fn from(decoded: Decoded) -> Shown {
        let full = (pg_model::num::index(decoded.info.full_width), pg_model::num::index(decoded.info.full_height));
        Shown { full, image: decoded.image }
    }
}

impl Shown {
    /// Whether this decode is enough for `view` ([`min_size`]): it is the full size, or at least as large as the
    /// decode the view asks for.
    pub fn covers(&self, view: View) -> bool {
        let (w, h, full) = (self.image.width, self.image.height, self.full);
        if (w, h) == full {
            return true;
        }
        match min_size(view) {
            MinSize::Full => false,
            MinSize::Fit(bw, bh) => {
                let scale = MinSize::fit_scale(bw, bh, full.0, full.1).min(1.0);
                count(w) >= (count(full.0) * scale).floor() && count(h) >= (count(full.1) * scale).floor()
            }
            MinSize::Upright(mw, mh) => w >= mw.min(full.0) && h >= mh.min(full.1),
            MinSize::Sides(long, short) => {
                w.max(h) >= long.min(full.0.max(full.1)) && w.min(h) >= short.min(full.0.min(full.1))
            }
        }
    }

    /// The image the viewer shows for `view`, resampled from this decode: fitted into the window, or the zoomed region
    /// at the window's size. `None` for [`View::Full`], which shows the decode as it is. `resizer` is the caller's, kept
    /// from one resize to the next (its coefficients and buffers are the costly part of a small resize).
    pub fn resized(&self, view: View, resizer: &mut Resizer) -> Result<Option<Rgb>> {
        let img = &self.image;
        let mut out = Rgb::default();
        match view {
            View::Fit(w, h) => resizer.fit_box(img, w, h, &mut out)?,
            View::Full => return Ok(None),
            View::Region((x, y, rw, rh), w, h) => {
                let (iw, ih) = (count(img.width), count(img.height));
                resizer.resize_region(img, (x * iw, y * ih, rw * iw, rh * ih), w, h, &mut out)?;
            }
        }
        Ok(Some(out))
    }

    /// What the viewer shows for `view` ([`Shown::resized`]), as RGBA.
    pub fn rgba(&self, view: View, resizer: &mut Resizer) -> Result<Rgba> {
        Ok(match self.resized(view, resizer)? {
            Some(resized) => Rgba::opaque(&resized),
            None => Rgba::opaque(&self.image),
        })
    }
}

/// `bytes` upright at full size, as the viewer keeps it: a thumbnail turned for a turn not yet written into its file.
pub fn decode_full(decoder: &mut Decoder, bytes: &[u8], turns: Turns) -> Result<Shown> {
    decode(decoder, bytes, MinSize::Full, turns).map(Shown::from)
}

/// The poster frame of the video at `path` (`at_ms` into it), upright: what the viewer shows of a video until it plays.
pub fn poster(path: &Path, at_ms: i64, turns: Turns) -> Result<Shown> {
    let frame = pg_video::frame(path, at_ms, turns)?;
    Ok(Shown { full: (frame.width, frame.height), image: frame })
}

/// The ThumbHash placeholder `hash` as a tiny image, turned by `turns`.
pub fn placeholder(hash: &[u8], turns: Turns) -> Result<Rgba> {
    let (w, h, rgba) = thumbhash::thumb_hash_to_rgba(hash).ok().ok_or(Error::Invalid("bad thumbhash"))?;
    let (rgba, w, h) = transform(&rgba, w, h, 4, Orientation::UPRIGHT.compose(turns));
    Ok(Rgba::premultiply(w, h, rgba))
}

impl Rgba {
    /// A transparent square, 1 px: what a placeholder not made yet is shown as.
    pub fn transparent() -> Rgba {
        Rgba { width: 1, height: 1, pixels: vec![0; 4], opaque: false }
    }
}

/// An image as RGBA rows premultiplied by alpha, 4 bytes a pixel: what the viewer shows. `opaque` says every alpha is
/// 255 (an image with no transparency), so a front end may take the fourth byte as padding.
pub struct Rgba {
    /// The width, in pixels.
    pub width: usize,
    /// The height, in pixels.
    pub height: usize,
    /// The rows, 4 bytes a pixel, row after row.
    pub pixels: Vec<u8>,
    /// Whether every alpha is 255 (no transparency).
    pub opaque: bool,
}

impl Rgba {
    /// `img` with an alpha of 255.
    pub fn opaque(img: &Rgb) -> Rgba {
        // One pass into a buffer of its own size; a pixel the image lacks is white, as it always was.
        let mut pixels = Vec::with_capacity(img.width * img.height * 4);
        pixels.extend(img.pixels.as_chunks::<3>().0.iter().flat_map(|&[r, g, b]| [r, g, b, u8::MAX]));
        pixels.resize(img.width * img.height * 4, u8::MAX);
        Rgba { width: img.width, height: img.height, pixels, opaque: true }
    }

    /// Straight RGBA premultiplied in place: each colour times its alpha over 255, rounded to the nearest.
    pub fn premultiply(width: usize, height: usize, mut pixels: Vec<u8>) -> Rgba {
        for px in pixels.as_chunks_mut::<4>().0 {
            let a = u32::from(px[3]);
            if a != 255 {
                for c in &mut px[..3] {
                    let t = u32::from(*c) * a;
                    *c = u8::try_from((t + (t >> 8) + 0x80) >> 8).unwrap_or(u8::MAX);
                }
            }
        }
        Rgba { width, height, pixels, opaque: false }
    }
}

#[cfg(test)]
mod tests {
    use pg_model::turns::Turns;

    #[test]
    fn upright_follows_the_decoders_transform() {
        // A 4×2 stored image whose only lit pixel block is the rectangle x 1..3, y 0..1; every orientation and turn
        // must put the rectangle where decode::orient (and then quarter turns) puts the pixels.
        let (w, h) = (4usize, 2usize);
        let lit = |x: usize, y: usize| (1..3).contains(&x) && y < 1;
        let pixels: Vec<u8> = (0..h).flat_map(|y| (0..w).map(move |x| u8::from(lit(x, y)))).collect();
        let rect = [1.0 / 4.0, 0.0, 3.0 / 4.0, 1.0 / 2.0];
        for tag in 1..=8u8 {
            let orientation = pg_model::orientation::Orientation::new(tag).unwrap();
            for turns in 0..4u8 {
                let (mut px, mut pw, mut ph) = pg_codec::decode::transform(&pixels, w, h, 1, orientation);
                for _ in 0..turns {
                    (px, pw, ph) = pg_codec::decode::transform(
                        &px,
                        pw,
                        ph,
                        1,
                        pg_model::orientation::Orientation::new(6).unwrap(),
                    );
                }
                let [x0, y0, x1, y1] = orientation.upright_rect(rect, Turns::new(turns));
                for y in 0..ph {
                    for x in 0..pw {
                        let (cx, cy) = (
                            (pg_model::num::count(x) + 0.5) / pg_model::num::count(pw),
                            (pg_model::num::count(y) + 0.5) / pg_model::num::count(ph),
                        );
                        let inside = (x0..x1).contains(&cx) && (y0..y1).contains(&cy);
                        assert_eq!(px[y * pw + x] == 1, inside, "orientation {tag}, {turns} turns, ({x}, {y})");
                    }
                }
            }
        }
    }

    // A decode covers a view when it is the full size, or at least the decode the view asks for.
    #[test]
    fn a_decode_covers_the_views_it_is_big_enough_for() {
        use super::{Rgb, Shown, View};
        let shown = |w, h| Shown { full: (4000, 3000), image: Rgb { width: w, height: h, pixels: Vec::new() } };
        assert!(shown(4000, 3000).covers(View::Full), "the full size covers everything");
        assert!(!shown(1000, 750).covers(View::Full));
        // A 250×200 window asks for 4× each side: 1000×800, which the 4000×3000 image fits into at 1000×750.
        assert!(shown(1000, 750).covers(View::Fit(250, 200)));
        assert!(!shown(500, 375).covers(View::Fit(250, 200)));
    }

    // The margin is per side: a fit view asks for each side 4 times its own, so 16 times its pixels.
    #[test]
    fn a_fit_view_asks_for_four_times_each_side() {
        use super::{DECODE_MARGIN, MinSize, View, min_size};
        assert_eq!(DECODE_MARGIN, 4);
        for (w, h) in [(1, 1), (250, 200), (640, 400)] {
            let asked = min_size(View::Fit(w, h));
            assert!(
                matches!(asked, MinSize::Fit(bw, bh) if (bw, bh) == (4 * w, 4 * h)),
                "the view {w} x {h} asks for {asked:?}"
            );
        }
    }
}
