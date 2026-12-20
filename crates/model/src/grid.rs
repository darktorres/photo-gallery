//! The grid's entries as the model holds them: what a list of files shows of each file (`Entry`, 80 bytes), and
//! what the grid's borders show of it. The catalog reads them; the front ends draw from them.

use alloc::vec::Vec;

use crate::detection;
use crate::ids::{FileId, LinkId};
use crate::media::MediaType;
use crate::media::{Ext, Kind};
use crate::num::Rank;
use crate::orientation::Orientation;
use crate::rating::Rating;
use crate::turns::Turns;
use crate::verdict::Verdict;

/// A file as the grid holds it, at one of its names (a link): what laying it out, drawing its thumbnail and badge, and
/// naming its image take. The rest is read when the file is shown (`details`). Small and without a `String`, so a list of
/// 190,000 is 15.2 MB and quick to build.
///
/// An entry is a link: a file with two present hard links is two entries, each keyed by its `link`, both naming the same
/// file (`id`). A list, a selection and the change feed are keyed by `link`; a rating, a turn, a thumbnail and a write go
/// to the file.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Entry {
    /// The link the entry shows the file at: the entry's key in a list.
    pub link: LinkId,
    /// The file's id in the catalog.
    pub id: FileId,
    /// With `turns` and `content_gen`, what makes an image URL current.
    pub mtime: i64,
    /// The file's content generation (`files.content_gen`): a rewrite that keeps the mtime still changes it, so the image
    /// URL names the new picture.
    pub content_gen: i64,
    /// The file's `files.turns_queued` counter as the read took it: the quarter turns queued for the file in all
    /// (`Catalog::queue_rotation`, which refuses before it would pass `u32::MAX`). `pending_turns` is what the read found
    /// queued at this count.
    pub turns_queued: u32,
    /// The volume of the link's library folder (`volumes.id`, the folder's own volume, which a place's volume can differ from
    /// the file's under a followed link). Saturated to `u32::MAX` if the id is past it (the id is a small row number).
    pub volume: u32,
    /// As analyzed, without `pending_turns`; 0 until the file is imported.
    pub width: u32,
    /// As analyzed, the height, as `width` is.
    pub height: u32,
    /// Videos, once imported; `Entry::NO_DURATION` otherwise.
    pub duration_ms: u32,
    /// The file's extension, which also says its kind.
    pub ext: Ext,
    /// Catalog turns (quarter turns clockwise).
    pub turns: Turns,
    /// Quarter turns clockwise asked for but not yet written (`queue_rotation`): the grid shows them already.
    pub pending_turns: Turns,
    /// The rating in stars, `None` when unrated (the catalog keeps no row for it).
    pub rating: Option<Rating>,
    /// The verdict (reject, maybe, pick), `None` when the file has none (the catalog keeps no row for it).
    pub verdict: Option<Verdict>,
    /// Whether the file is marked as needing work (the fix mark). The catalog keeps no row for an unmarked file.
    pub fix: bool,
    /// More than one frame (known after the import).
    pub animated: bool,
    /// Orientation (1–8) of the analysis: what turns the stored pixels upright, the catalog rotation included.
    pub orientation: Orientation,
    /// The file's own EXIF orientation, without the catalog turns (`analysis.exif_orientation`; the composed one when the
    /// catalog holds none, as a carried-over one does).
    pub exif_orientation: Orientation,
    /// Borders found: stored pixels cut from the left, top, right and bottom (`analysis.cut_*`), all 0 for none.
    pub cut: [u32; 4],
    /// Whether the file's borders were looked for, and what came of it.
    pub borders: Borders,
}

// The fields come to 79 bytes, padded to 80 for the 8-byte alignment: 32 for `link`, `id`, `mtime` and `content_gen`, 36 for
// the nine `u32`s (`cut`'s four, `width`, `height`, `duration_ms`, `turns_queued` and `volume`), and 11 for `ext`, `turns`, `pending_turns`,
// `rating` (an `Option<Rating>`, 2 bytes: `Rating` is a `u8` with no niche), `verdict` (an `Option<Verdict>`, 1 byte: the
// enum's niche), `fix`, `animated`, `orientation`, `exif_orientation` and `borders`.
const _: () = assert!(size_of::<Entry>() == 80, "Entry's size, in its doc");

/// A list as the catalog reads it for the grid: its entries, and the hidden count R, how many rejected entries the
/// query left out. R respects the list's scope and its other filters, counts links (a hard-linked photo hides both),
/// and is 0 while the hide is not in force (`hide_rejected` off, or a verdict filter set).
#[derive(Clone, Debug, PartialEq)]
pub struct ListedGrid {
    /// The entries, in the list's order (as `Catalog::list_grid` gives them).
    pub entries: Vec<Entry>,
    /// The rejected entries the query leaves out of the list (R).
    pub hidden: usize,
}

/// How a list read is split into parts (`Catalog::listed_grid_parts`): the links each part is read from, the filters
/// leaving out some of them or all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridSplit {
    /// The links of the first part.
    pub first: usize,
    /// The links of each later part.
    pub rest: usize,
}

/// One part of a list read in parts: its entries, and how far the read has come. A part may hold no entry: the filters
/// left out every link it was read from, or the list is sorted and nothing of it can be shown yet.
#[derive(Clone, Debug, PartialEq)]
pub struct GridPart {
    /// The entries of this part, in the list's order.
    pub entries: Vec<Entry>,
    /// How many of the scope's present links are read so far, this part's among them.
    pub examined: usize,
    /// How many there are to read and what the filters hide: with one part only, since the first one does not wait for it.
    pub totals: Option<GridTotals>,
}

/// What is known of a list besides its entries, read from the same state of the catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridTotals {
    /// The present links of the list's scope: what `GridPart::examined` ends at, and as long as the list can be.
    pub links: usize,
    /// The hidden count R (`ListedGrid::hidden`).
    pub hidden: usize,
}

/// A row of the whole grid, counted from the first (0). A row holds several files, so a row's index and a file's
/// [`Rank`] are different numbers. A row's y is a `crate::num::LayoutY`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct GlobalRow(u64);

impl GlobalRow {
    /// The row `n`.
    pub const fn new(n: u64) -> GlobalRow {
        GlobalRow(n)
    }

    /// The row's index.
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Which build of a file list a reference was made from. A build bumps it, so a reference from an earlier build is
/// recognised and dropped, not applied to the rows that replaced its own.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct ListEpoch(u64);

impl ListEpoch {
    /// The epoch `n`.
    pub const fn new(n: u64) -> ListEpoch {
        ListEpoch(n)
    }

    /// The epoch's number.
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// A file in a list as the Qt edge names it (D29): its rank in the list, the list's epoch, and its id. A reference from
/// an older epoch is dropped, and the id says which file the rank was meant for.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, serde::Serialize, serde::Deserialize)]
pub struct ItemRef {
    /// The file's rank in the list.
    pub rank: Rank,
    /// The build of the list the rank is from.
    pub epoch: ListEpoch,
    /// The file.
    pub file: FileId,
}

/// Whether a file's borders were looked for, and what came of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Borders {
    /// Not looked for: not imported yet, a video, an animated or a tiny image.
    Unknown,
    /// Looked for, and none found.
    None,
    /// Looked for, and found.
    Found,
    /// Found, and marked as not a border (the review).
    Marked,
}

impl Entry {
    /// The duration of a file that has none: a still image, or a video not yet imported.
    pub const NO_DURATION: u32 = u32::MAX;

    /// The file's kind: an image or a video.
    pub fn kind(&self) -> Kind {
        self.ext.kind()
    }

    /// The media type, which tells an animated image apart from a still one.
    pub fn media_type(&self) -> MediaType {
        match self.kind() {
            Kind::Video => MediaType::Video,
            Kind::Image if self.animated => MediaType::Animated,
            Kind::Image => MediaType::Image,
        }
    }

    /// The length of the video, if it has one.
    pub fn duration_ms(&self) -> Option<u32> {
        (self.duration_ms != Entry::NO_DURATION).then_some(self.duration_ms)
    }

    /// Width and height as shown, pending turns included; 0 before the import.
    pub fn shown_size(&self) -> (u32, u32) {
        if self.pending_turns.swaps_axes() { (self.height, self.width) } else { (self.width, self.height) }
    }

    /// Width ÷ height as shown; 1 before the import.
    pub fn aspect(&self) -> f64 {
        let (w, h) = self.shown_size();
        if w > 0 && h > 0 { f64::from(w) / f64::from(h) } else { 1.0 }
    }

    /// What is left without the borders, as fractions of the image as shown (pending turns included): x, y, width,
    /// height. `None` without borders found (marked ones included).
    pub fn content(&self) -> Option<[f64; 4]> {
        if !matches!(self.borders, Borders::Found | Borders::Marked) {
            return None;
        }
        let [l, t, r, b] = self.cut.map(f64::from);
        let (w, h) = self.stored_size()?;
        Some(self.shown([l, t, w - r, h - b]))
    }

    /// What cropping the borders cuts from the left, top, right and bottom of the image as shown, in pixels. `None`
    /// without borders found (marked ones included).
    pub fn shown_cut(&self) -> Option<[u32; 4]> {
        let [x, y, w, h] = self.content()?;
        let (sw, sh) = self.shown_size();
        let px = |f: f64, side: u32| crate::num::f64_to_u32(crate::num::round_half_away(f * f64::from(side)));
        Some([px(x, sw), px(y, sh), px(1.0 - x - w, sw), px(1.0 - y - h, sh)])
    }

    /// Where a border detector's side would cut, `depth` stored pixels from its edge of the stored image, as a line
    /// across the image as shown: x, y, width, height in fractions, one of them 0.
    pub fn side_line(&self, edge: detection::Edge, depth: u32) -> Option<[f64; 4]> {
        let (w, h) = self.stored_size()?;
        let d = f64::from(depth);
        Some(self.shown(match edge {
            detection::Edge::Top => [0.0, d, w, d],
            detection::Edge::Bottom => [0.0, h - d, w, h - d],
            detection::Edge::Left => [d, 0.0, d, h],
            detection::Edge::Right => [w - d, 0.0, w - d, h],
        }))
    }

    /// The stored image's size; the analysis' is upright, its transpose when the orientation turns it. `None`
    /// before the import.
    fn stored_size(&self) -> Option<(f64, f64)> {
        let (w, h) = (f64::from(self.width), f64::from(self.height));
        (w > 0.0 && h > 0.0).then_some(if self.orientation.swaps_axes() { (h, w) } else { (w, h) })
    }

    /// A rectangle of the stored image in pixels (left, top, right, bottom) as fractions of the image as shown:
    /// x, y, width, height.
    fn shown(&self, rect: [f64; 4]) -> [f64; 4] {
        let Some((w, h)) = self.stored_size() else { return [0.0; 4] };
        let [l, t, r, b] = rect;
        let [x0, y0, x1, y1] = self.orientation.upright_rect([l / w, t / h, r / w, b / h], self.pending_turns);
        [x0, y0, x1 - x0, y1 - y0]
    }
}
