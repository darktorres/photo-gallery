//! Justified grid layout: rows of images at their aspect ratio, each row scaled to fill the width.
//! Computed in Rust for any row height, so the grid can change size at runtime; the UI only positions delegates.

use alloc::vec;
use alloc::vec::Vec;

use crate::chunks::Chunks;

/// The space between the grid's rows and between its cells, in pixels. The gallery and the Yandex results both lay out
/// with it, so they agree.
pub const GAP: f64 = 4.0;

/// One row: items `first..first + count`, all `height` px high.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    /// The row's first item.
    pub first: usize,
    /// How many items the row holds.
    pub count: usize,
    /// The row's height, in pixels.
    pub height: f64,
}

/// The aspect ratio an item is laid out (and shown) at: clamped to 1:20–20:1, so a single extreme panorama or
/// strip can't collapse a row.
pub fn clamp_aspect(aspect: f64) -> f64 {
    if aspect.is_finite() { aspect.clamp(0.05, 20.0) } else { 1.0 }
}

/// Greedy justified layout of items of these aspect ratios, into `rows` (cleared, its capacity kept: relayouts at
/// every resize and size change don't allocate). A row is closed as soon as its items, at `target_height`, fill
/// `width`; it is then scaled to fit exactly, so rows come out at or below the target. The last row keeps the
/// target height. One pass: `rows` grows as it needs to.
pub(crate) fn justify_into(
    rows: &mut Vec<Row>,
    aspects: impl Iterator<Item = f64>,
    width: f64,
    target_height: f64,
    spacing: f64,
) {
    rows.clear();
    greedy(aspects, width, target_height, spacing, |row| rows.push(row));
}

pub(crate) fn greedy(
    aspects: impl Iterator<Item = f64>,
    width: f64,
    target_height: f64,
    spacing: f64,
    mut row: impl FnMut(Row),
) {
    let mut open = OpenRow::at(0);
    for aspect in aspects {
        if let Some(closed) = open.add(aspect, width, target_height, spacing) {
            row(closed);
        }
    }
    if let Some(last) = open.rest(target_height) {
        row(last);
    }
}

/// The row being filled: what closes a row, for every layout of the grid. It looks at the items before the row's end and at
/// none after it, so a closed row stays as it is whatever the list holds after it.
pub(crate) struct OpenRow {
    first: usize,
    count: usize,
    sum: f64,
}

impl OpenRow {
    /// An empty row that begins at the item `first`.
    pub(crate) fn at(first: usize) -> OpenRow {
        OpenRow { first, count: 0, sum: 0.0 }
    }

    /// The row's first item.
    pub(crate) fn first(&self) -> usize {
        self.first
    }

    /// Adds the next item. The row, when the item closes it: the next one is then empty, after it.
    pub(crate) fn add(&mut self, aspect: f64, width: f64, target_height: f64, spacing: f64) -> Option<Row> {
        let gaps = spacing * pg_model::num::count(self.count);
        self.count += 1;
        self.sum += clamp_aspect(aspect);
        if self.sum * target_height + gaps < width {
            return None;
        }
        let row = Row { first: self.first, count: self.count, height: ((width - gaps) / self.sum).max(1.0) };
        *self = OpenRow::at(self.first + self.count);
        Some(row)
    }

    /// The row as the list's last one, which keeps the target height; `None` when it holds no item.
    pub(crate) fn rest(&self, target_height: f64) -> Option<Row> {
        (self.count > 0).then_some(Row { first: self.first, count: self.count, height: target_height })
    }
}

/// Where an item is in a laid-out grid: its left edge and top, and its size, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    /// The left edge, in pixels.
    pub x: f64,
    /// The top edge, in pixels.
    pub y: f64,
    /// The width, in pixels.
    pub width: f64,
    /// The height, in pixels.
    pub height: f64,
}

/// The frames of a justified grid of items of these aspect ratios in `width` (the rows of `justify_into`, stacked from
/// the top left, `spacing` apart both ways), and the grid's height. One frame per item, in order; the items of a row
/// are as wide as their clamped aspect at the row's height. With no width or no height (or one that is not a number),
/// every frame is empty.
pub fn frames(aspects: &[f64], width: f64, target_height: f64, spacing: f64) -> (Vec<Frame>, f64) {
    if width.is_nan() || target_height.is_nan() || width <= 0.0 || target_height <= 0.0 {
        return (vec![Frame::default(); aspects.len()], 0.0);
    }
    let mut rows = Vec::new();
    justify_into(&mut rows, aspects.iter().copied(), width, target_height, spacing);
    let mut frames = Vec::with_capacity(aspects.len());
    let mut y = 0.0;
    for row in &rows {
        let mut x = 0.0;
        // A row holds items of `aspects`, as `justify_into` made it of them.
        for &aspect in aspects.get(row.first..row.first + row.count).unwrap_or_default() {
            let w = clamp_aspect(aspect) * row.height;
            frames.push(Frame { x, y, width: w, height: row.height });
            x += w + spacing;
        }
        y += row.height + spacing;
    }
    let height = if rows.is_empty() { 0.0 } else { y - spacing };
    (frames, height)
}

/// The row an item is in: past the last one for an item that is in none.
pub(crate) fn row_of(rows: &Chunks<Row>, item: usize) -> usize {
    let (mut from, mut to) = (0, rows.len());
    while from < to {
        let middle = usize::midpoint(from, to);
        if rows.get(middle).is_some_and(|r| r.first + r.count <= item) { from = middle + 1 } else { to = middle }
    }
    from
}

/// Where the items of a laid-out grid are: the rows, the spacing, and the clamped aspect each item is laid out at
/// (`aspect(i)` for item `i`, of `len` items). It answers the cursor's questions: an item's row, its span in the row,
/// and the item a step away.
pub struct Placement<'a, A> {
    /// The rows, in order.
    pub rows: &'a Chunks<Row>,
    /// The space between items, in pixels.
    pub spacing: f64,
    /// The number of items.
    pub len: usize,
    /// The aspect ratios of the items.
    pub aspect: A,
}

impl<A: Fn(usize) -> f64> Placement<'_, A> {
    /// The row an item is in.
    pub fn row_index(&self, item: usize) -> usize {
        row_of(self.rows, item)
    }

    /// Left edge and width of an item in its row; `None` for an item past the rows.
    pub fn span(&self, item: usize) -> Option<(f64, f64)> {
        let row = self.rows.get(self.row_index(item))?;
        let w = |i: usize| (self.aspect)(i) * row.height;
        let x: f64 = (row.first..item).map(|i| w(i) + self.spacing).sum();
        Some((x, w(item)))
    }

    /// The item `dx` along the row, or `dy` rows along: in the other row, the item under the centre of this one (or the
    /// row's last item, when the row is shorter). Clamped to the grid, so an item stays where it is when there is no row
    /// that way; `None` for an empty grid.
    pub fn neighbor(&self, item: usize, dx: i32, dy: i32) -> Option<usize> {
        if self.len == 0 || self.rows.is_empty() {
            return None;
        }
        let last = self.len - 1;
        let item = item.min(last);
        if dy == 0 {
            return Some(step(item, dx, last));
        }
        let row = self.row_index(item);
        let target = step(row, dy, self.rows.len() - 1);
        if target == row {
            return Some(item);
        }
        let Some((x, w)) = self.span(item) else { return Some(item) };
        let center = x + w / 2.0;
        let Some(&r) = self.rows.get(target) else { return Some(item) };
        let found = (r.first..r.first + r.count)
            .find(|&i| self.span(i).is_some_and(|(x, w)| center < x + w + self.spacing))
            .unwrap_or(r.first + r.count - 1);
        Some(found.min(last))
    }
}

/// `at` moved `by` places, kept within `0..=last`.
fn step(at: usize, by: i32, last: usize) -> usize {
    let by_abs = usize::try_from(by.unsigned_abs()).unwrap_or(usize::MAX);
    if by < 0 { at.saturating_sub(by_abs) } else { at.saturating_add(by_abs).min(last) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// The rows of `aspects` laid out at `width`, `target` and `spacing`, as `justify_into` makes them.
    fn rows_of(aspects: &[f64], width: f64, target: f64, spacing: f64) -> Vec<Row> {
        let mut rows = Vec::new();
        justify_into(&mut rows, aspects.iter().copied(), width, target, spacing);
        rows
    }

    /// Aspect ratios as the images give them: thin strips to wide panoramas, with the odd zero or non-finite value (which
    /// `clamp_aspect` lays out as a square or as the nearest limit).
    fn aspects() -> impl Strategy<Value = Vec<f64>> {
        prop::collection::vec(
            prop_oneof![
                18 => 0.01f64..100.0,
                1 => Just(0.0),
                1 => Just(f64::NAN),
                1 => Just(f64::INFINITY),
            ],
            0..200,
        )
    }

    proptest! {
        #[test]
        fn rows_cover_every_item_once_and_in_order(
            aspects in aspects(),
            width in 1.0f64..4000.0,
            target in 1.0f64..800.0,
            spacing in 0.0f64..20.0,
        ) {
            let rows = rows_of(&aspects, width, target, spacing);
            let mut next = 0;
            for row in &rows {
                prop_assert_eq!(row.first, next);
                prop_assert!(row.count >= 1);
                next += row.count;
            }
            prop_assert_eq!(next, aspects.len());
        }

        #[test]
        fn rows_fit_the_width_and_stay_at_or_below_the_target(
            aspects in aspects(),
            width in 1.0f64..4000.0,
            target in 1.0f64..800.0,
            spacing in 0.0f64..20.0,
        ) {
            let rows = rows_of(&aspects, width, target, spacing);
            for (k, row) in rows.iter().enumerate() {
                let sum: f64 = aspects[row.first..row.first + row.count].iter().map(|&a| clamp_aspect(a)).sum();
                let used = sum * row.height + spacing * pg_model::num::count(row.count - 1);
                prop_assert!(row.height <= target + 1e-9, "row {k} is {} px, above the target {target}", row.height);
                // A row is at least 1 px high (`justify_into`'s floor), and at that floor it can be wider than the width: a
                // single item too wide for a 1 px row. Above the floor, the row fits.
                let floored = row.height <= 1.0 + 1e-9;
                if !floored {
                    prop_assert!(used <= width + 1e-6 * width, "row {k} overflows: {used} > {width}");
                }
                // Every row but the last is closed, and a closed row is scaled to fill the width exactly.
                if k + 1 < rows.len() && !floored {
                    prop_assert!(
                        (used - width).abs() <= 1e-6 * width,
                        "closed row {k} does not fill the width: {used} vs {width}"
                    );
                }
            }
        }
    }

    fn rows(spans: &[(usize, usize, f64)]) -> Chunks<Row> {
        spans.iter().map(|&(first, count, height)| Row { first, count, height }).collect()
    }

    #[test]
    fn rows_fill_the_width() {
        let aspects = [1.5, 0.66, 1.0, 1.0, 2.0, 0.75, 1.33, 1.0, 0.5];
        let (width, spacing) = (1000.0, 4.0);
        let mut rows = vec![Row { first: 9, count: 9, height: 9.0 }; 64];
        justify_into(&mut rows, aspects.iter().copied(), width, 200.0, spacing);
        // Cleared first; its capacity kept.
        assert!(rows.capacity() >= 64 && rows[0].first == 0);
        assert_eq!(rows.iter().map(|r| r.count).sum::<usize>(), aspects.len());
        for r in &rows[..rows.len() - 1] {
            let used: f64 =
                aspects[r.first..r.first + r.count].iter().map(|&a| clamp_aspect(a) * r.height).sum::<f64>()
                    + spacing * pg_model::num::count(r.count - 1);
            assert!((used - width).abs() < 1e-6, "{used}");
            assert!(r.height <= 200.0);
        }
        assert_eq!(rows.last().unwrap().height, 200.0);
        // Made from nothing, the same rows.
        let mut fresh = Vec::new();
        justify_into(&mut fresh, aspects.iter().copied(), width, 200.0, spacing);
        assert_eq!(fresh, rows);
        justify_into(&mut fresh, core::iter::empty(), width, 200.0, spacing);
        assert!(fresh.is_empty());
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "each item of a row copies the row's top and height, so they are equal exactly"
    )]
    fn frames_stack_the_rows_and_fill_their_width() {
        let aspects = [1.5, 0.66, 1.0, 1.0, 2.0, 0.75, 1.33, 1.0, 0.5];
        let (width, spacing, target) = (1000.0, 4.0, 200.0);
        let (laid, height) = frames(&aspects, width, target, spacing);
        assert_eq!(laid.len(), aspects.len());
        let mut rows = Vec::new();
        justify_into(&mut rows, aspects.iter().copied(), width, target, spacing);
        // Each row starts at the left edge, one row-height and a spacing below the one before; its items are as wide
        // as their aspects, and a full row fills the width.
        let mut top = 0.0;
        for r in &rows {
            let row = &laid[r.first..r.first + r.count];
            assert!(row.iter().all(|f| f.y == top && f.height == r.height));
            assert_eq!(row[0].x, 0.0);
            for (f, pair) in row.iter().zip(row.iter().skip(1)) {
                assert!((f.x + f.width + spacing - pair.x).abs() < 1e-9);
            }
            let end = row.last().map_or(0.0, |f| f.x + f.width);
            if r.count > 0 && r != rows.last().unwrap() {
                assert!((end - width).abs() < 1e-6, "{end}");
            }
            top += r.height + spacing;
        }
        assert_eq!(height, top - spacing);
        assert_eq!(rows.last().unwrap().height, target);
        // A frame's width is its clamped aspect at its row's height.
        assert!((laid[1].width - 0.66 * rows[0].height).abs() < 1e-9);
        // Nothing to lay out, and no width to lay it out in.
        assert_eq!(frames(&[], width, target, spacing), (Vec::new(), 0.0));
        assert_eq!(frames(&aspects, 0.0, target, spacing), (vec![Frame::default(); aspects.len()], 0.0));
        assert_eq!(frames(&aspects, width, 0.0, spacing), (vec![Frame::default(); aspects.len()], 0.0));
        // Not a number is no width either, as `plan` reads it.
        assert_eq!(frames(&aspects, f64::NAN, target, spacing), (vec![Frame::default(); aspects.len()], 0.0));
        assert_eq!(frames(&aspects, width, f64::NAN, spacing), (vec![Frame::default(); aspects.len()], 0.0));
    }

    #[test]
    fn placement_finds_the_row_and_the_neighbour_under_the_centre() {
        // Row 0: items 0..3 at height 100 (aspects 1, 1, 2). Row 1: items 3..5 at height 50 (aspects 1, 1).
        let rows = rows(&[(0, 3, 100.0), (3, 2, 50.0)]);
        let aspects = [1.0, 1.0, 2.0, 1.0, 1.0];
        let p = Placement { rows: &rows, spacing: 0.0, len: 5, aspect: |i: usize| aspects[i] };
        assert_eq!((p.row_index(2), p.row_index(3)), (0, 1));
        assert_eq!(p.span(2), Some((200.0, 200.0)));
        assert_eq!(p.span(4), Some((50.0, 50.0)));
        // Along the row, clamped at its ends.
        assert_eq!((p.neighbor(1, 1, 0), p.neighbor(0, -1, 0), p.neighbor(4, 1, 0)), (Some(2), Some(0), Some(4)));
        // Down from item 2 (its centre at 300 px): row 1 has no item that far right, so its last one.
        assert_eq!(p.neighbor(2, 0, 1), Some(4));
        // Up from item 3 (its centre at 25 px): item 0 is the first in row 0 with its right edge past it.
        assert_eq!(p.neighbor(3, 0, -1), Some(0));
        // No row that way: the item stays.
        assert_eq!(p.neighbor(3, 0, 1), Some(3));
        let none = Placement { rows: &Chunks::default(), spacing: 0.0, len: 0, aspect: |_: usize| 1.0 };
        assert_eq!(none.neighbor(0, 1, 0), None);
    }
}
