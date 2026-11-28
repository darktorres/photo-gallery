//! What a rewrite does to the stored pixels: a turn under an EXIF orientation, or a crop.

use crate::decode::transform;
use crate::{Error, Result};

use pg_model::orientation::Orientation;

use super::buffers::reserved;

/// Where a frame lands after an operation: its new place (left, top), the part of it kept (left, top, width, height, in
/// the frame) and the new screen size (width, height).
pub(super) type Placed = ((usize, usize), [usize; 4], (usize, usize));

/// What happens to the stored pixels.
#[derive(Clone, Copy, Debug)]
pub enum Op {
    /// Turned under an EXIF orientation (1–8).
    Orient(Orientation),
    /// Cut to this rectangle: left, top, width, height.
    Crop([usize; 4]),
}

/// Whether the cut `rect` (left, top, width, height) lies inside a `width` × `height` raster and is not empty. A cut that
/// doesn't is an error, not a cut to what is there: the sides are added with checks, so none wraps.
pub(crate) fn within([x, y, w, h]: [usize; 4], width: usize, height: usize) -> Result<()> {
    let inside = w > 0
        && h > 0
        && x.checked_add(w).is_some_and(|right| right <= width)
        && y.checked_add(h).is_some_and(|bottom| bottom <= height);
    if inside { Ok(()) } else { Err(Error::invalid("the crop is outside the image")) }
}

impl Op {
    /// Width and height swap.
    pub(super) fn quarter(self) -> bool {
        matches!(self, Op::Orient(o) if o.swaps_axes())
    }

    /// The new size of a `w` × `h` raster.
    pub(super) fn size(self, w: usize, h: usize) -> (usize, usize) {
        match self {
            Op::Orient(_) if self.quarter() => (h, w),
            Op::Orient(_) => (w, h),
            Op::Crop([_, _, cw, ch]) => (cw, ch),
        }
    }

    /// The pixels of a `w` × `h` raster of `unit` bytes per pixel, with the new width and height. A crop that
    /// reaches outside the raster's rows is an error.
    pub(super) fn apply(self, pixels: &[u8], w: usize, h: usize, unit: usize) -> Result<(Vec<u8>, usize, usize)> {
        match self {
            Op::Orient(o) => Ok(transform(pixels, w, h, unit, o)),
            Op::Crop([x, y, cw, ch]) => {
                within([x, y, cw, ch], w, h)?;
                let mut out = reserved(cw * ch * unit)?;
                // (`max`: a raster no pixel wide has no rows.)
                for row in pixels.chunks_exact((w * unit).max(1)).skip(y).take(ch) {
                    let kept = row.get(x * unit..(x + cw) * unit);
                    out.extend_from_slice(kept.ok_or_else(|| Error::invalid("the crop is outside the image"))?);
                }
                if out.len() != cw * ch * unit {
                    return Err(Error::invalid("the crop is outside the image"));
                }
                Ok((out, cw, ch))
            }
        }
    }

    /// Where the `w` × `h` frame at (`left`, `top`) of a `sw` × `sh` screen (a GIF's logical screen) goes: its
    /// new place, the part of it kept (left, top, width, height, in the frame), and the new screen size. `None`
    /// when nothing of it is kept.
    ///
    /// A turn keeps the part of the frame on the screen: a frame may stick out past it (real GIFs have them), and
    /// the app's decoder places it into the screen as far as the screen goes, so that part is the picture the user
    /// turned. A frame with no pixels, or wholly off the screen, keeps nothing.
    pub(super) fn frame(self, [left, top, w, h]: [usize; 4], sw: usize, sh: usize) -> Option<Placed> {
        match self {
            Op::Orient(o) => {
                // The part on the screen: x0..x1, y0..y1. Empty (a 0-size frame, or one past the screen's edge)
                // keeps nothing, so `x1 - 1` and `y1 - 1` below are pixels of the screen.
                let (x0, y0) = (left, top);
                let (x1, y1) = (left.saturating_add(w).min(sw), top.saturating_add(h).min(sh));
                if x0 >= x1 || y0 >= y1 {
                    return None;
                }
                let (a, b) = (o.shown_pixel(x0, y0, sw, sh), o.shown_pixel(x1 - 1, y1 - 1, sw, sh));
                Some(((a.0.min(b.0), a.1.min(b.1)), [x0 - left, y0 - top, x1 - x0, y1 - y0], self.size(sw, sh)))
            }
            Op::Crop([cx, cy, cw, ch]) => {
                let (x0, y0) = (left.max(cx), top.max(cy));
                let (x1, y1) = ((left + w).min(cx + cw), (top + h).min(cy + ch));
                (x0 < x1 && y0 < y1).then_some(((x0 - cx, y0 - cy), [x0 - left, y0 - top, x1 - x0, y1 - y0], (cw, ch)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::within;

    /// A cut inside the raster is fine, one touching the edges included; one past any edge, empty, or wrapping is an error
    /// (not a cut to what is there).
    #[test]
    fn a_cut_must_lie_inside_the_raster() {
        assert!(within([0, 0, 4, 3], 4, 3).is_ok(), "the whole raster");
        assert!(within([1, 1, 2, 1], 4, 3).is_ok(), "inside");
        assert!(within([3, 0, 1, 1], 4, 3).is_ok(), "the last column");
        assert!(within([4, 0, 1, 1], 4, 3).is_err(), "past the right edge");
        assert!(within([0, 3, 1, 1], 4, 3).is_err(), "past the bottom edge");
        assert!(within([usize::MAX, 0, 2, 1], 4, 3).is_err(), "a left edge whose sum wraps");
        assert!(within([0, 0, 0, 1], 4, 3).is_err(), "an empty width");
        assert!(within([0, 0, 1, 0], 4, 3).is_err(), "an empty height");
    }
}
