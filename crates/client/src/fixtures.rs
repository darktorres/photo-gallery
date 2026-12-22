//! What the tests of the grid's modules share.

use alloc::vec::Vec;

use crate::changes::{Changes, Shape};
use crate::layout::Row;
use crate::shown::{Near, Shown, Size};
use pg_model::grid::{Borders, Entry};
use pg_model::ids::{FileId, LinkId};
use pg_model::media::Ext;
use pg_model::orientation::Orientation;
use pg_model::turns::Turns;

/// What a view shows: each row, and the items in it.
pub(crate) type View = Vec<(Row, Vec<Entry>)>;

/// The view of a list that shows all it holds.
pub(crate) fn see(shown: &Shown) -> View {
    let items = shown.items();
    shown.rows().iter().map(|r| (*r, items.iter_from(r.first).take(r.count).copied().collect())).collect()
}

/// The list `items`, shown as it comes in parts of `part` items: each put in after the last, laid out at `size`, as
/// [`Shown::append`] does it. What each part did to the rows is not looked at; the tests of the append look at it.
pub(crate) fn shown_in_parts(items: &[Entry], size: Size, part: usize) -> Shown {
    let mut shown = Shown::new(1, size);
    for part in items.chunks(part) {
        append_part(&mut shown, part.to_vec());
    }
    shown
}

/// Appends `part` to `shown`, as [`Shown::append`] does, for a test that does not look at what the append did to the rows.
pub(crate) fn append_part(shown: &mut Shown, part: Vec<Entry>) {
    let tail = shown.lay_part(&part);
    shown.put_part(part, tail);
}

/// Lays out the rows near `item` again and puts them in: the layout a whole test of `Shown` makes, as one call.
pub(crate) fn relay_near(shown: &mut Shown, item: usize, limit: usize) -> Option<Near> {
    let rows = shown.lay_near(item, limit)?;
    shown.put_near(&rows);
    Some(rows.near)
}

/// Tells a view what changed, and nothing else, as Qt does: it reads again what it is told of, from the list shown now.
pub(crate) fn tell(view: &mut View, changes: &Changes, now: &Shown) {
    let now = see(now);
    match &changes.shape {
        // The splice and the drain change the view when they are dropped here: that is the effect wanted.
        Shape::Insert(at) => drop(view.splice(at.start..at.start, now[at.clone()].iter().cloned())),
        Shape::Remove(at) => drop(view.drain(at.clone())),
        Shape::Reset => *view = now.clone(),
        Shape::Same => {}
    }
    for row in changes.renumbered.clone() {
        view[row].0.first = now[row].0.first;
    }
    for update in &changes.updates {
        for row in update.rows.clone() {
            if update.span || update.items {
                let height = view[row].0.height;
                view[row] = now[row].clone();
                view[row].0.height = height;
            }
            if update.height {
                view[row].0.height = now[row].0.height;
            }
        }
    }
}

/// The view shows the list.
pub(crate) fn shows(view: &View, shown: &Shown) {
    let now = see(shown);
    assert_eq!(view.len(), now.len());
    for (row, (told, now)) in view.iter().zip(&now).enumerate() {
        assert_eq!(told, now, "row {row} was not told");
    }
}

/// An image of `w` by `h` pixels: file `id`, at its one link (of the same id).
pub(crate) fn entry(id: i64, w: u32, h: u32) -> Entry {
    Entry {
        link: LinkId::new(id),
        id: FileId::new(id),
        mtime: 0,
        content_gen: 1,
        turns_queued: 0,
        volume: 0,
        width: w,
        height: h,
        duration_ms: Entry::NO_DURATION,
        ext: Ext::of("jpg").unwrap(),
        turns: Turns::NONE,
        pending_turns: Turns::NONE,
        rating: None,
        verdict: None,
        fix: false,
        animated: false,
        orientation: Orientation::UPRIGHT,
        exif_orientation: Orientation::UPRIGHT,
        cut: [0; 4],
        borders: Borders::Unknown,
    }
}
