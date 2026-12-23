//! The list the window shows, with its rows and what is counted of it: its bordered files and the turns that wait. It is kept in
//! chunks (`chunks`), so a copy for a worker costs a pointer for each. What grows with the list is done on such a copy
//! ([`Shown::relay`]); what is done on the window's thread is the work of a part, or of a few rows. Rows are made first and put
//! in after (`lay_part` and `put_part`, `lay_near` and `put_near`), since Qt is told of a change before it is made.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ops::Range;

use pg_model::containers::{MapExt as _, SetExt as _};
use pg_model::grid::{Borders, Entry};
use pg_model::ids::{FileId, LinkId};
use pg_model::turns::Turns;
use pg_model::verdict::Verdict;

use crate::chunks::{Chunks, Filler};
use crate::layout::{self, OpenRow, Row};

/// The most rows laid out at once for a photo that changed its shape. Photos all of one shape may never fall into step again.
pub(crate) const NEAR_ROWS: usize = 1000;

/// Whether an entry counts as bordered: its borders are found and not marked as not a border, and its file is not
/// rejected (what cropping cuts: a rejected file is never cut).
pub fn is_bordered(entry: &Entry) -> bool {
    entry.borders == Borders::Found && entry.verdict != Some(Verdict::Reject)
}

/// The size rows are laid out at, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    /// The grid's width.
    pub width: f64,
    /// The height a row is at most.
    pub row_height: f64,
    /// The space between the cells.
    pub spacing: f64,
}

impl Size {
    /// Whether rows can be laid out at all: a grid not shown yet has no width, and then there are none.
    pub fn has_room(self) -> bool {
        self.width > 0.0 && self.row_height > 0.0
    }
}

/// What an append did to the rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Appended {
    /// The row that was open and took more items.
    pub changed: Option<usize>,
    /// The rows inserted, at the end.
    pub inserted: Range<usize>,
}

/// What laying out a few rows again did: the `removed` rows at `at` are `inserted` others now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Near {
    /// The first row laid out again.
    pub at: usize,
    /// How many rows were there.
    pub removed: usize,
    /// How many are there now.
    pub inserted: usize,
}

/// The rows `Shown::lay_near` made, and what putting them in does.
pub(crate) struct NearRows {
    pub(crate) near: Near,
    /// The item they are laid out for.
    item: usize,
    rows: Vec<Row>,
    /// The rows after them begin where the list's layout has them begin.
    whole: bool,
}

/// The rows at the list's end once more items come after it. The last row may be open, so it is laid out again.
pub(crate) struct Tail {
    /// The rows from the last one on; none when nothing can be laid out.
    rows: Vec<Row>,
    /// What putting them in does.
    pub(crate) said: Appended,
}

impl Tail {
    /// Lays out the end of `rows`, where `items` gives the items from a number on.
    fn lay<'a, I: Iterator<Item = &'a Entry>>(rows: &Chunks<Row>, size: Size, items: impl FnOnce(usize) -> I) -> Tail {
        let before = rows.len();
        if !size.has_room() {
            return Tail { rows: Vec::new(), said: Appended { changed: None, inserted: before..before } };
        }
        let last = rows.last();
        let at = before.saturating_sub(1);
        let mut open = OpenRow::at(last.map_or(0, |r| r.first));
        let Size { width, row_height, spacing } = size;
        let mut made = Vec::new();
        for entry in items(open.first()) {
            made.extend(open.add(entry.aspect(), width, row_height, spacing));
        }
        made.extend(open.rest(row_height));
        let changed = last.filter(|&was| made.first() != Some(was)).map(|_| at);
        let inserted = before..(at + made.len()).max(before);
        Tail { rows: made, said: Appended { changed, inserted } }
    }

    /// Puts them in the place of the last row.
    fn put(self, rows: &mut Chunks<Row>) {
        if !self.rows.is_empty() {
            rows.drop_last();
            rows.push(self.rows);
        }
    }
}

/// A layout made from a copy of the list shown (`Shown::relay`).
#[derive(Clone, Debug)]
pub struct Relaid {
    rows: Chunks<Row>,
    size: Size,
    /// How many items it lays out: the list may have grown since.
    items: usize,
    list: u64,
    shaped: u64,
}

impl Relaid {
    /// The size it is made at.
    pub fn size(&self) -> Size {
        self.size
    }

    /// Whether it lays `shown` out, and not another list.
    pub(crate) fn is_of(&self, shown: &Shown) -> bool {
        self.list == shown.list
    }

    /// How many rows it has.
    pub(crate) fn rows(&self) -> usize {
        self.rows.len()
    }

    /// Lays out the items `shown` has got since it was made.
    pub(crate) fn catch_up(&mut self, shown: &Shown) {
        if self.items < shown.items.len() {
            Tail::lay(&self.rows, self.size, |from| shown.items.iter_from(from)).put(&mut self.rows);
            self.items = shown.items.len();
        }
    }
}

/// The list shown.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    items: Chunks<Entry>,
    rows: Chunks<Row>,
    size: Size,
    /// Which list this is: a layout is of one of them.
    list: u64,
    /// Counts the changes of the rows (`laid`).
    laid: u64,
    /// Counts the items that changed their shape.
    shaped: u64,
    /// The items that changed their shape and whose rows are not laid out again yet (`put_near` does it for one).
    unlaid: BTreeSet<usize>,
    /// The rows are not those a whole layout makes, whatever is laid out near an item: only a whole layout ends it.
    uneven: bool,
    /// The bordered files (`is_bordered`), each with how many of its items are: a file at two links is one to crop.
    bordered: Arc<BTreeMap<FileId, usize>>,
    /// The items whose turns wait to be written, by link.
    pending: Arc<BTreeMap<LinkId, usize>>,
}

impl Shown {
    /// An empty list, the `list`th one, laid out at `size`.
    pub fn new(list: u64, size: Size) -> Shown {
        Shown { size, list, ..Shown::default() }
    }

    /// The list of `items`, laid out and counted whole: work that grows with the list, for a worker.
    pub(crate) fn of(items: Chunks<Entry>, size: Size) -> Shown {
        let mut shown = Shown { items, size, ..Shown::default() };
        shown.rows = shown.relay(size).rows;
        let items = shown.items.clone();
        for (item, entry) in items.iter().enumerate() {
            shown.count(item, None, entry);
        }
        shown
    }

    /// The numbers of the items that `wanted` names, in order: the whole list is looked through.
    pub fn positions(&self, wanted: impl Fn(&Entry) -> bool) -> Vec<usize> {
        self.items.iter().enumerate().filter(|(_, e)| wanted(e)).map(|(item, _)| item).collect()
    }

    /// Counts the changes of the rows: what is said of them at one count holds for no other.
    pub(crate) fn laid(&self) -> u64 {
        self.laid
    }

    /// The items, in the list's order.
    pub fn items(&self) -> &Chunks<Entry> {
        &self.items
    }

    /// The rows they are laid out in.
    pub fn rows(&self) -> &Chunks<Row> {
        &self.rows
    }

    /// The size the rows are laid out at.
    pub fn size(&self) -> Size {
        self.size
    }

    /// Which list this is (`new`).
    pub fn list(&self) -> u64 {
        self.list
    }

    /// Whether a whole layout is wanted at the same size: an item changed its shape, and the rows don't all show it.
    pub fn is_stale(&self) -> bool {
        self.uneven || !self.unlaid.is_empty()
    }

    /// How many files are bordered.
    pub fn bordered(&self) -> usize {
        self.bordered.len()
    }

    /// The items whose turns wait, by link.
    pub fn pending(&self) -> &BTreeMap<LinkId, usize> {
        &self.pending
    }

    /// The row an item is in: past the last one for an item that is in none.
    pub fn row_of(&self, item: usize) -> usize {
        layout::row_of(&self.rows, item)
    }

    /// Adds a part of the list after its last item, and lays it out: the work is the part's, whatever the list holds.
    pub(crate) fn append(&mut self, part: Vec<Entry>) -> Appended {
        let tail = self.lay_part(&part);
        let said = tail.said.clone();
        self.put_part(part, tail);
        said
    }

    /// The rows `part` makes after the last item. Nothing is changed: `put_part` puts the part in with them.
    pub(crate) fn lay_part(&self, part: &[Entry]) -> Tail {
        Tail::lay(&self.rows, self.size, |from| self.items.iter_from(from).chain(part))
    }

    /// Puts a part in after the last item, with the rows `lay_part` made for it.
    pub(crate) fn put_part(&mut self, part: Vec<Entry>, tail: Tail) {
        let start = self.items.len();
        for (item, entry) in (start..).zip(&part) {
            self.count(item, None, entry);
        }
        self.items.push(part);
        tail.put(&mut self.rows);
        self.laid += 1;
    }

    /// Changes the items at `at`, and keeps the counts. `true`: one changed its shape, so the rows are laid out again
    /// (`put_near`, or a whole layout).
    pub fn apply(&mut self, at: &[usize], change: impl Fn(&mut Entry)) -> bool {
        let shaped = self.shaped;
        self.change(at, change);
        self.shaped != shaped
    }

    /// [`Shown::apply`], for a caller that lays the rows out by `is_stale` and not by what this change did.
    pub(crate) fn change(&mut self, at: &[usize], change: impl Fn(&mut Entry)) {
        let mut reshaped = false;
        for &item in at {
            let Some(was) = self.items.get(item).copied() else { continue };
            let mut now = was;
            change(&mut now);
            if now == was {
                continue;
            }
            self.items.edit(item, |slot| *slot = now);
            self.count(item, Some(&was), &now);
            if now.aspect().to_bits() != was.aspect().to_bits() {
                reshaped = true;
                self.unlaid.put(item);
            }
        }
        if reshaped {
            self.shaped += 1;
        }
    }

    /// Counts an item that became `now`: it was `was`, or is new.
    fn count(&mut self, item: usize, was: Option<&Entry>, now: &Entry) {
        match (was.is_some_and(is_bordered), is_bordered(now)) {
            (false, true) => *Arc::make_mut(&mut self.bordered).entry(now.id).or_default() += 1,
            (true, false) => {
                let all = Arc::make_mut(&mut self.bordered);
                if let Some(n) = all.get_mut(&now.id) {
                    *n -= 1;
                    if *n == 0 {
                        all.forget(&now.id);
                    }
                }
            }
            _ => {}
        }
        if now.pending_turns != Turns::NONE {
            Arc::make_mut(&mut self.pending).put(now.link, item);
        } else if was.is_some_and(|e| e.pending_turns != Turns::NONE) {
            Arc::make_mut(&mut self.pending).forget(&now.link);
        }
    }

    /// The one item at `item` changed its shape: lays out from its row until a row begins where one began before, `limit` rows
    /// at most. No item changes its number, so the rows after that stay as they are. At the limit the last row made ends
    /// where an old one begins, whatever its width, and a whole layout stays wanted (`is_stale`). `None`: there is no such
    /// row. Nothing is changed: `put_near` puts the rows in.
    pub(crate) fn lay_near(&self, item: usize, limit: usize) -> Option<NearRows> {
        let Size { width, row_height, spacing } = self.size;
        let at = self.row_of(item);
        let mut open = OpenRow::at(self.rows.get(at)?.first);
        // The rows after this one, as they were: where each begins, and how many are passed.
        let mut old = self.rows.iter_from(at + 1).map(|r| r.first).peekable();
        let mut passed = 1;
        let mut made: Vec<Row> = Vec::new();
        let mut joined = false;
        let mut whole = true;
        for entry in self.items.iter_from(open.first()) {
            let Some(row) = open.add(entry.aspect(), width, row_height, spacing) else { continue };
            made.push(row);
            while old.next_if(|&first| first < open.first()).is_some() {
                passed += 1;
            }
            let Some(&next) = old.peek() else { continue };
            joined = next == open.first();
            if !joined && made.len() >= limit {
                made.push(Row { first: open.first(), count: next - open.first(), height: row_height });
                (joined, whole) = (true, false);
            }
            if joined {
                break;
            }
        }
        if !joined {
            made.extend(open.rest(row_height));
            passed = self.rows.len() - at;
        }
        Some(NearRows { near: Near { at, removed: passed, inserted: made.len() }, item, rows: made, whole })
    }

    /// Puts in the rows `lay_near` made.
    pub(crate) fn put_near(&mut self, rows: &NearRows) {
        self.rows.splice(rows.near.at, rows.near.removed, &rows.rows);
        self.laid += 1;
        // It is said of this item only: another may wait for its rows, and an uneven list stays one.
        self.unlaid.forget(&rows.item);
        self.uneven |= !rows.whole;
    }

    /// The layout of these items at `size`: work that grows with the list, for a worker's copy.
    pub fn relay(&self, size: Size) -> Relaid {
        let mut rows = Filler::new();
        if size.has_room() {
            let aspects = self.items.iter().map(Entry::aspect);
            layout::greedy(aspects, size.width, size.row_height, size.spacing, |row| rows.push(row));
        }
        Relaid { rows: rows.finish(), size, items: self.items.len(), list: self.list, shaped: self.shaped }
    }

    /// Puts a layout of this list in, and gives back the rows it replaces, to be let go off the window's thread. One that a newer
    /// size or shape has overtaken is put in too: while a size slider moves, the newest is never ready, and nothing would show.
    pub(crate) fn put_relaid(&mut self, mut relaid: Relaid) -> Chunks<Row> {
        relaid.catch_up(self);
        self.laid += 1;
        self.size = relaid.size;
        // A shape that changed since it was made is in none of its rows.
        self.uneven = relaid.shaped != self.shaped;
        self.unlaid.clear();
        core::mem::replace(&mut self.rows, relaid.rows)
    }

    /// The same list as the `list`th one.
    pub(crate) fn numbered(self, list: u64) -> Shown {
        Shown { list, ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{append_part, entry, relay_near, shown_in_parts};
    use proptest::prelude::*;

    /// Items of these shapes: some bordered, some with a turn that waits, each file at two links now and then.
    fn items() -> impl Strategy<Value = Vec<Entry>> {
        prop::collection::vec((200u32..4000, 200u32..3000, 0u8..8), 0..300).prop_map(|shapes| {
            (1..)
                .zip(shapes)
                .map(|(id, (w, h, kind))| Entry {
                    link: LinkId::new(id),
                    borders: if kind % 4 == 1 { Borders::Found } else { Borders::None },
                    pending_turns: Turns::new(u8::from(kind == 2)),
                    ..entry(if kind == 5 { (id - 1).max(1) } else { id }, w, h)
                })
                .collect()
        })
    }

    fn size() -> impl Strategy<Value = Size> {
        (300.0f64..2500.0, 60.0f64..400.0).prop_map(|(width, row_height)| Size { width, row_height, spacing: 4.0 })
    }

    /// The list is the one made of its items at once: the same rows and the same counts.
    fn is_whole(shown: &Shown, items: &[Entry]) {
        assert_eq!(shown.items().iter().copied().collect::<Vec<_>>(), items);
        let mut whole = Shown::new(shown.list(), shown.size());
        append_part(&mut whole, items.to_vec());
        assert_eq!(rows(shown), rows(&whole), "the rows");
        let mut plain = Vec::new();
        let Size { width, row_height, spacing } = shown.size();
        layout::justify_into(&mut plain, items.iter().map(Entry::aspect), width, row_height, spacing);
        assert_eq!(rows(shown), plain, "the rows of the plain layout");
        assert_eq!(shown.bordered, whole.bordered, "the bordered files");
        assert_eq!(shown.pending, whole.pending, "the turns that wait");
    }

    fn rows(shown: &Shown) -> Vec<Row> {
        rows_of(shown.rows())
    }

    fn rows_of(chunks: &Chunks<Row>) -> Vec<Row> {
        chunks.iter().copied().collect()
    }

    proptest! {
        /// Parts appended, of any sizes, with a resize made on a copy and put in some parts later: the list is the whole one at
        /// the last size put in, and the view, told of each change alone, has its rows.
        #[test]
        fn a_list_in_parts_is_the_whole_list(
            items in items(),
            cuts in prop::collection::vec(1usize..80, 1..40),
            first in size(),
            resizes in prop::collection::vec((size(), 0usize..4), 40),
        ) {
            let mut shown = Shown::new(1, first);
            let mut view: Vec<Row> = Vec::new();
            let mut waiting: Option<(Relaid, usize)> = None;
            let mut left = items.as_slice();
            for (cut, (size, parts)) in cuts.iter().cycle().zip(resizes.iter().cycle()) {
                if left.is_empty() {
                    break;
                }
                let (part, rest) = left.split_at((*cut).min(left.len()));
                left = rest;
                let Appended { changed, inserted } = shown.append(part.to_vec());
                let now = rows(&shown);
                if let Some(row) = changed {
                    view[row] = now[row];
                }
                // The splice puts the rows in the view when it is dropped here: that is the effect wanted.
                drop(view.splice(inserted.start..inserted.start, now[inserted].iter().copied()));
                prop_assert_eq!(&view, &now, "the view is told of every row that changed");
                waiting = match waiting.take() {
                    None => Some((shown.clone().relay(*size), *parts)),
                    Some((relaid, 0)) => {
                        let before = rows(&shown);
                        let replaced = rows_of(&shown.put_relaid(relaid));
                        prop_assert_eq!(replaced, before, "the rows put in replace the rows before");
                        view = rows(&shown);
                        None
                    }
                    Some((relaid, n)) => Some((relaid, n - 1)),
                };
            }
            is_whole(&shown, &items);
        }

        /// Items turned one after another, each laid out near it: the rows are the whole list's, only the few rows named
        /// change, and at the limit every item is still in one row, with a whole layout wanted.
        #[test]
        fn a_turned_item_is_laid_out_near_it(
            mut items in items(),
            size in size(),
            alike in any::<bool>(),
            turned in prop::collection::vec(any::<u16>(), 1..4),
            low in any::<bool>(),
        ) {
            prop_assume!(!items.is_empty());
            if alike {
                // The rows may never begin again where they did.
                items.iter_mut().for_each(|e| (e.width, e.height) = (1500, 1000));
            }
            let mut shown = shown_in_parts(&items, size, 90);
            for at in turned {
                let at = usize::from(at) % items.len();
                let turn = |e: &mut Entry| e.pending_turns = e.pending_turns.plus(Turns::new(1));
                turn(&mut items[at]);
                if !shown.apply(&[at], turn) {
                    continue;
                }
                let mut view = rows(&shown);
                let near = relay_near(&mut shown, at, if low { 2 } else { 1000 }).unwrap();
                let now = rows(&shown);
                // The splice puts the rows in the view when it is dropped here: that is the effect wanted.
                drop(view.splice(near.at..near.at + near.removed, now[near.at..near.at + near.inserted].iter().copied()));
                prop_assert_eq!(&view, &now, "no other row changed");
                let mut next = 0;
                for row in &now {
                    prop_assert_eq!(row.first, next, "every item is in one row");
                    next += row.count;
                }
                prop_assert_eq!(next, items.len());
                if shown.is_stale() {
                    prop_assert!(low, "only the limit leaves a whole layout to make");
                    let relaid = shown.clone().relay(size);
                    let before = rows(&shown);
                    let replaced = rows_of(&shown.put_relaid(relaid));
                    prop_assert_eq!(replaced, before, "the rows put in replace the rows before");
                }
                is_whole(&shown, &items);
            }
        }
    }

    #[test]
    fn a_layout_of_another_list_is_not_put_in() {
        let size = Size { width: 300.0, row_height: 100.0, spacing: 0.0 };
        let mut shown = Shown::new(1, size);
        assert_eq!(
            shown.append((1..=4).map(|i| entry(i, 100, 100)).collect()),
            Appended { changed: None, inserted: 0..2 },
            "four squares of 300 make two rows"
        );
        let relaid = shown.clone().relay(Size { width: 200.0, ..size });
        let mut next = Shown::new(2, size);
        assert_eq!(
            next.append((1..=3).map(|i| entry(i, 100, 100)).collect()),
            Appended { changed: None, inserted: 0..1 },
            "three squares make one row"
        );
        assert!(relaid.is_of(&shown) && !relaid.is_of(&next));
        // The shape that changed after the layout was asked for is not in it: another is wanted.
        assert!(
            shown.apply(&[0], |e| e.pending_turns = Turns::new(1)) || !shown.is_stale(),
            "a square keeps its shape"
        );
        assert!(shown.apply(&[0], |e| e.width = 400), "the square is now a rectangle");
        let before = rows(&shown);
        let replaced = rows_of(&shown.put_relaid(relaid));
        assert_eq!(replaced, before, "the rows put in replace the rows before");
        assert!(shown.is_stale() && (shown.size().width - 200.0).abs() < f64::EPSILON);
    }

    /// Laying out near one item says nothing of the rest of the list: a whole layout that was wanted stays wanted, and so does
    /// another item's.
    #[test]
    fn a_layout_near_an_item_leaves_what_else_is_wanted() {
        let size = Size { width: 300.0, row_height: 100.0, spacing: 0.0 };
        let squares = || (1..=30).map(|i| entry(i, 100, 100)).collect::<Vec<_>>();
        let mut shown = Shown::new(1, size);
        assert_eq!(
            shown.append(squares()),
            Appended { changed: None, inserted: 0..10 },
            "thirty squares of 300 make ten rows"
        );
        // A layout made before an item changed its shape is put in, and then an item far from it is laid out.
        let old = shown.relay(size);
        assert!(shown.apply(&[2], |e| e.width = 200));
        assert!(relay_near(&mut shown, 2, 1000).is_some(), "item 2 is in a row");
        let before = rows(&shown);
        let replaced = rows_of(&shown.put_relaid(old));
        assert_eq!(replaced, before, "the rows put in replace the rows before");
        assert!(shown.is_stale());
        assert!(shown.apply(&[20], |e| e.width = 200));
        assert!(relay_near(&mut shown, 20, 1000).is_some(), "item 20 is in a row");
        assert!(shown.is_stale(), "the first item's shape is in no row");
        let whole = shown.relay(size);
        let before = rows(&shown);
        let replaced = rows_of(&shown.put_relaid(whole));
        assert_eq!(replaced, before, "the rows put in replace the rows before");
        assert!(!shown.is_stale());

        // Two items changed at once are laid out one after the other, from either end.
        for order in [[3, 25], [25, 3]] {
            let mut shown = Shown::new(1, size);
            assert_eq!(
                shown.append(squares()),
                Appended { changed: None, inserted: 0..10 },
                "thirty squares of 300 make ten rows"
            );
            assert!(shown.apply(&order, |e| e.width = 200));
            assert!(relay_near(&mut shown, order[0], 1000).is_some(), "{order:?}: the first is in a row");
            assert!(shown.is_stale(), "{order:?}: the other one waits");
            assert!(relay_near(&mut shown, order[1], 1000).is_some(), "{order:?}: the second is in a row");
            assert!(!shown.is_stale());
            let items: Vec<Entry> = shown.items().iter().copied().collect();
            is_whole(&shown, &items);
        }
    }

    #[test]
    fn a_grid_without_room_has_no_rows_until_it_is_laid_out() {
        let mut shown = Shown::new(1, Size::default());
        let appended = shown.append((1..=4).map(|i| entry(i, 100, 100)).collect());
        assert_eq!((appended, shown.rows().len()), (Appended { changed: None, inserted: 0..0 }, 0));
        assert_eq!(relay_near(&mut shown, 0, 10), None);
        let relaid = shown.relay(Size { width: 300.0, row_height: 100.0, spacing: 0.0 });
        assert!(shown.put_relaid(relaid).is_empty(), "no rows were there to replace");
        assert_eq!(shown.rows().len(), 2);
        assert_eq!((shown.row_of(2), shown.row_of(3), shown.row_of(9)), (0, 1, 2));
    }
}
