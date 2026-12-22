//! A refresh of the list shown: the same listing read again, made ready on a worker, from a copy of the list shown, so that the
//! window only puts it in. What did not change keeps its chunks ([`Sharer`]), the rows that changed are named for the view, and
//! the selection is found in the new list. Meanwhile the window goes on, and a refresh that came too late for what it shows by
//! then is handed back to the worker, patched and compared again (`grid::Coming`).

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cmp::Ordering;

use pg_model::grid::Entry;
use pg_model::ids::LinkId;

use crate::changes::{Changes, Shape, Update};
use crate::chunks::{CHUNK, Chunks, Cursor};
use crate::layout::Row;
use crate::shown::{NEAR_ROWS, Shown, Size};

/// A run of new entries shorter than this joins the chunk beside it, so that refreshes don't leave crumbs.
const CRUMB: usize = CHUNK / 10;

/// Puts a list read again together from the chunks of the list shown, wherever the entries are the same: what did not change is
/// held once, and is not compared again. A chunk is recognised by its first link, so any order will do.
pub struct Sharer {
    /// The chunks of the list shown, by the link of their first entry.
    #[expect(clippy::rc_buffer, reason = "the chunks of `Chunks`, which are `Arc<Vec<T>>` (see `chunks::Chunk`)")]
    heads: BTreeMap<LinkId, Arc<Vec<Entry>>>,
    out: Chunks<Entry>,
    /// The entries read and not put in `out` yet.
    wait: Vec<Entry>,
    /// How many of them are looked at: none of those begins a shared chunk.
    looked: usize,
    /// The last chunk of `out` is the list shown's, so nothing is added to it but a crumb.
    last_is_shared: bool,
}

impl Sharer {
    /// For a list that is read again while `shown` is shown.
    pub fn new(shown: &Chunks<Entry>) -> Sharer {
        let heads = shown.chunks().filter_map(|c| Some((c.first()?.link, c.clone()))).collect();
        Sharer { heads, out: Chunks::default(), wait: Vec::new(), looked: 0, last_is_shared: false }
    }

    /// The next entries read.
    pub fn part(&mut self, part: Vec<Entry>) {
        self.wait.extend(part);
        self.settle(false);
    }

    /// The whole list.
    pub fn finish(mut self) -> Chunks<Entry> {
        self.settle(true);
        let rest = core::mem::take(&mut self.wait);
        self.put(&rest);
        self.out
    }

    /// Puts what can be decided into `out`. Without the list's `end`, the entries that may yet turn out a whole chunk wait.
    fn settle(&mut self, end: bool) {
        let wait = core::mem::take(&mut self.wait);
        // The entries from `from` on are not put in yet, and those before `at` are looked at.
        let (mut from, mut at) = (0, self.looked);
        while let Some(entry) = wait.get(at) {
            if let Some(chunk) = self.heads.get(&entry.link).cloned() {
                let read = wait.get(at..).unwrap_or_default();
                if read.starts_with(&chunk) {
                    self.put(wait.get(from..at).unwrap_or_default());
                    at += chunk.len();
                    from = at;
                    self.out.push_shared(chunk);
                    self.last_is_shared = true;
                    continue;
                }
                if !end && chunk.starts_with(read) {
                    break;
                }
            }
            at += 1;
            if at - from == CHUNK {
                self.put(wait.get(from..at).unwrap_or_default());
                from = at;
            }
        }
        self.wait = wait.get(from..).unwrap_or_default().to_vec();
        self.looked = at - from;
    }

    /// Puts entries the list shown doesn't have in these places into a chunk of their own, or into the one before it when
    /// either is a crumb.
    fn put(&mut self, run: &[Entry]) {
        if run.is_empty() {
            return;
        }
        let last = self.out.chunks().last().map_or(0, |c| c.len());
        let joins = run.len() < CRUMB || (!self.last_is_shared && last < CRUMB);
        if last > 0 && joins && last + run.len() <= 2 * CHUNK {
            let before = self.out.pop_chunk();
            self.out.push([before.as_ref().map_or(&[][..], |c| c.as_slice()), run].concat());
        } else {
            self.out.push(run.to_vec());
        }
        self.last_is_shared = false;
    }
}

/// A list ready to take the place of the one shown.
pub struct Refresh {
    next: Shown,
    changes: Changes,
    /// The item that was selected, and where the selection goes.
    selected: (Option<usize>, Option<usize>),
    /// The rows it was compared with (`Shown::laid`).
    laid: u64,
}

impl Refresh {
    /// Makes `items` ready to be shown in place of `shown`, at `size`, with the item `current` of `shown` selected.
    pub fn new(shown: &Shown, items: Chunks<Entry>, size: Size, current: Option<usize>) -> Refresh {
        let next = Shown::of(items, size);
        let changes = changes(shown, &next);
        let selected = (current, select(shown.items(), next.items(), current));
        Refresh { next, changes, selected, laid: shown.laid() }
    }

    /// The new list.
    pub fn items(&self) -> &Chunks<Entry> {
        self.next.items()
    }

    /// Where the selection goes: the item selected, or the nearest one still listed.
    pub fn selection(&self) -> Option<usize> {
        self.selected.1
    }

    /// Whether it was made for what `shown` shows now, with `current` selected: a photo may have been turned since, the window
    /// resized, or another photo selected.
    pub(crate) fn fits(&self, shown: &Shown, current: Option<usize>) -> bool {
        self.laid == shown.laid() && self.selected.0 == current
    }

    /// Compares it again with what the window shows by now.
    pub(crate) fn compare_again(&mut self, shown: &Shown, current: Option<usize>) {
        self.changes = changes(shown, &self.next);
        self.laid = shown.laid();
        if self.selected.0 != current {
            self.selected = (current, select(shown.items(), self.next.items(), current));
        }
    }

    /// Where the item `top` of `shown` is in the new list, or the nearest one after it still listed, else before it. It is asked
    /// as the list is put in, since the view may have been scrolled until then, so it is looked for around its old numbers
    /// first, from either end. The whole list is gone through only when nothing near it is there any more.
    pub(crate) fn top(&self, shown: &Shown, top: usize) -> Option<usize> {
        let (old, new) = (shown.items(), self.next.items());
        let from_end = (top + new.len()).saturating_sub(old.len());
        let wanted: BTreeMap<LinkId, usize> =
            old.iter_from(top).take(CRUMB).zip(top..).map(|(e, at)| (e.link, at)).collect();
        [top, from_end]
            .into_iter()
            .flat_map(|near| {
                let from = near.saturating_sub(CHUNK);
                new.iter_from(from).take(2 * CHUNK).zip(from..)
            })
            .filter_map(|(e, at)| wanted.get(&e.link).map(|&was| (was, at)))
            .min()
            .map(|(_, at)| at)
            .or_else(|| select(old, new, Some(top)))
    }

    /// Puts the window's own entry of the selected photo in: the window is ahead of what was read of it.
    pub(crate) fn keep(&mut self, mine: &Entry) {
        let Some(at) = self.selected.1.filter(|&at| self.next.items().get(at).is_some_and(|e| e.link == mine.link))
        else {
            return;
        };
        if self.next.apply(&[at], |slot| *slot = *mine) {
            // The changes are compared again after this (`compare_again`), which is what the rows' changes are told by.
            if let Some(rows) = self.next.lay_near(at, NEAR_ROWS) {
                self.next.put_near(&rows);
            }
        }
    }

    /// Puts entries read again in the places of their links. An item that changed its shape leaves the rows stale, so the
    /// list is laid out again at `size` here (`relay`). `compare_again` comes after.
    pub(crate) fn patch(&mut self, fresh: &[Entry], size: Size) {
        if fresh.is_empty() {
            return;
        }
        let fresh: BTreeMap<LinkId, Entry> = fresh.iter().map(|e| (e.link, *e)).collect();
        let at = self.next.positions(|e| fresh.contains_key(&e.link));
        if self.next.apply(&at, |slot| {
            if let Some(now) = fresh.get(&slot.link) {
                *slot = *now;
            }
        }) {
            self.relay(size);
        }
    }

    /// Takes items out: files rejected since a list that hides rejects was read. Returns how many. Their places change the
    /// numbers of the items after them, so the list is made ready again (`Refresh::new`, with its `items`).
    pub(crate) fn take_out(&mut self, gone: impl Fn(&Entry) -> bool) -> usize {
        let at = self.next.positions(gone);
        if !at.is_empty() {
            let mut items = self.next.items().clone();
            at.iter().rev().for_each(|&item| items.splice(item, 1, &[]));
            self.next = Shown::of(items, self.next.size());
        }
        at.len()
    }

    /// Lays its rows out again, when an item changed its shape or the window wants another size by now.
    pub(crate) fn relay(&mut self, size: Size) {
        if self.next.is_stale() || self.next.size() != size {
            let relaid = self.next.relay(size);
            // The rows it replaces are let go here, on the thread that made the layout (`put_relaid`).
            drop(self.next.put_relaid(relaid));
        }
    }

    /// The new list, for the window to show, and what to tell the view.
    pub(crate) fn into_parts(self) -> (Shown, Changes) {
        (self.next, self.changes)
    }
}

/// How the rows of `next` differ from those of `shown`. A row is the same when it holds the same items. The rows before the
/// first difference and after the last one are kept; those between are changed in place, then inserted or removed after them.
fn changes(shown: &Shown, next: &Shown) -> Changes {
    let (old, new) = (shown.rows(), next.rows());
    let (old_items, new_items) = (shown.items(), next.items());
    // Counted from the end, an item is the same at a number moved by what the lists differ in length.
    let moved = |item: usize| (item + new_items.len()).checked_sub(old_items.len());
    let same_length = old_items.len() == new_items.len();
    let same = |(a, b): &(&Row, &Row)| (a.first, a.count) == (b.first, b.count);
    let before = old.iter().zip(new.iter()).take_while(same).count();
    let mut tail = old_items.iter().rev().zip(new_items.iter().rev());
    let after = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(old.len().min(new.len()) - before)
        .take_while(|(a, b)| {
            (moved(a.first), a.count) == (Some(b.first), b.count)
                && (same_length || tail.by_ref().take(a.count).all(|(x, y)| x.link == y.link))
        })
        .count();
    let (old_end, new_end) = (old.len() - after, new.len() - after);
    let changed_end = old_end.min(new_end);
    let shape = match new_end.cmp(&old_end) {
        Ordering::Greater => Shape::Insert(changed_end..new_end),
        Ordering::Less => Shape::Remove(changed_end..old_end),
        Ordering::Equal => Shape::Same,
    };

    let mut updates: Vec<Update> = Vec::new();
    let (mut old_rows, mut a, mut b) = (Cursor::new(old), Cursor::new(old_items), Cursor::new(new_items));
    for (n, row) in new.iter().enumerate() {
        let in_tail = n >= new_end;
        if n >= changed_end && !in_tail {
            continue;
        }
        let Some(was) = old_rows.at(if in_tail { n - new_end + old_end } else { n }) else { continue };
        let was = was.value;
        let first = if in_tail { moved(was.first) } else { Some(was.first) };
        let span = (first, was.count) != (Some(row.first), row.count);
        let items = !span
            && (0..row.count).any(|k| match (a.at(was.first + k), b.at(row.first + k)) {
                (Some(x), Some(y)) => !x.is_shared_with(&y) && x.value != y.value,
                _ => true,
            });
        let height = was.height.to_bits() != row.height.to_bits();
        if !(span || items || height) {
            continue;
        }
        let update = Update { rows: n..n + 1, span, items, height: span || height };
        match updates.last_mut() {
            Some(last) if last.rows.end == n && last.same_roles(&update) => last.rows.end += 1,
            _ => updates.push(update),
        }
    }
    let renumbered = if same_length { new.len()..new.len() } else { new_end..new.len() };
    Changes { shape, updates, renumbered }
}

/// Where the selected item `current` of `old` is in `new`, when it is still listed, else the nearest item after it that is, else
/// the nearest before it.
fn select(old: &Chunks<Entry>, new: &Chunks<Entry>, current: Option<usize>) -> Option<usize> {
    let k = current?;
    if k < old.len() {
        return nearest_listed(old, new, k, true).or_else(|| nearest_listed(old, new, k, false));
    }
    // The item is not in `old` (no list was shown): the number it had, kept within the list.
    new.len().checked_sub(1).map(|last| k.min(last))
}

/// The place in `new` of the nearest item of `old` on one side of `k` (from `k` itself when `after`, else before it) whose link
/// is still listed. `old` is searched in steps that double, so a near one costs little; each step is one pass over `new`.
fn nearest_listed(old: &Chunks<Entry>, new: &Chunks<Entry>, k: usize, after: bool) -> Option<usize> {
    let (mut step, mut edge) = (1_usize, k);
    loop {
        let range =
            if after { edge..edge.saturating_add(step).min(old.len()) } else { edge.saturating_sub(step)..edge };
        if range.is_empty() {
            return None;
        }
        edge = if after { range.end } else { range.start };
        let links: BTreeMap<LinkId, usize> = old.iter_from(range.start).zip(range).map(|(e, o)| (e.link, o)).collect();
        let found = new.iter().enumerate().filter_map(|(n, e)| links.get(&e.link).map(|&o| (o, n)));
        let nearest = if after { found.min() } else { found.max() };
        if let Some((_, n)) = nearest {
            return Some(n);
        }
        step = step.saturating_mul(2);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use core::ops::Range;

    use super::*;
    use crate::fixtures::{View, append_part, entry, relay_near, see, shown_in_parts, shows, tell};
    use pg_model::rating::Rating;
    use proptest::prelude::*;

    const SIZE: Size = Size { width: 1900.0, row_height: 220.0, spacing: 4.0 };

    /// One change of a list, its places given as numbers that are taken within it.
    #[derive(Clone, Debug)]
    enum Change {
        Out(usize, usize),
        In(usize, Vec<(u32, u32)>),
        Rated(usize, u8),
        ByWidth,
    }

    fn shapes(n: Range<usize>) -> impl Strategy<Value = Vec<(u32, u32)>> {
        prop::collection::vec((200u32..4000, 200u32..3000), n)
    }

    fn list_changes() -> impl Strategy<Value = Vec<Change>> {
        let change = prop_oneof![
            2 => (any::<usize>(), 1usize..30).prop_map(|(at, n)| Change::Out(at, n)),
            4 => (any::<usize>(), shapes(1..30)).prop_map(|(at, new)| Change::In(at, new)),
            2 => (any::<usize>(), 1u8..6).prop_map(|(at, stars)| Change::Rated(at, stars)),
            1 => Just(Change::ByWidth),
        ];
        prop::collection::vec(change, 0..4)
    }

    fn changed(old: &[Entry], changes: &[Change]) -> Vec<Entry> {
        let mut new = old.to_vec();
        let mut link = 10_000;
        for change in changes {
            match change {
                Change::Out(at, n) if !new.is_empty() => {
                    let at = at % new.len();
                    // The drain takes the photos out of the list when it is dropped here: that is the effect wanted.
                    drop(new.drain(at..(at + n).min(new.len())));
                }
                Change::In(at, shapes) => {
                    let at = at % (new.len() + 1);
                    let more: Vec<Entry> = (link..).zip(shapes).map(|(id, &(w, h))| entry(id, w, h)).collect();
                    link += 100;
                    // The splice puts the new photos in the list when it is dropped here: that is the effect wanted.
                    drop(new.splice(at..at, more));
                }
                Change::Rated(at, stars) if !new.is_empty() => {
                    let at = at % new.len();
                    new[at].rating = Rating::new(*stars);
                }
                Change::ByWidth => new.sort_by_key(|e| (e.width, e.link)),
                _ => {}
            }
        }
        new
    }

    fn list(shapes: &[(u32, u32)]) -> Vec<Entry> {
        (1..).zip(shapes).map(|(id, &(w, h))| entry(id, w, h)).collect()
    }

    /// A view told of the changes alone shows what the window then holds.
    fn told(mut view: View, changes: &Changes, now: &Shown) {
        assert_ne!(changes.shape, Shape::Reset, "a refresh keeps the rows");
        tell(&mut view, changes, now);
        shows(&view, now);
    }

    /// The selection's rule, said plainly.
    fn selected(old: &[Entry], new: &[Entry], k: usize) -> Option<usize> {
        let place = |e: &Entry| new.iter().position(|n| n.link == e.link);
        if k >= old.len() {
            return new.len().checked_sub(1).map(|last| k.min(last));
        }
        old[k..].iter().find_map(place).or_else(|| old[..k].iter().rev().find_map(place))
    }

    proptest! {
        #[test]
        fn a_view_told_of_a_refresh_shows_the_new_list(
            shapes in shapes(0..400),
            list_changes in list_changes(),
            parts in (1usize..90, 1usize..90),
            current in prop::option::of(0usize..420),
            edit in prop::option::of((any::<usize>(), any::<bool>())),
        ) {
            let old = list(&shapes);
            let mut new = changed(&old, &list_changes);
            let mut shown = shown_in_parts(&old, SIZE, parts.0);
            let mut sharer = Sharer::new(shown.items());
            new.chunks(parts.1).for_each(|part| sharer.part(part.to_vec()));
            let mut refresh = Refresh::new(&shown, sharer.finish(), SIZE, current);
            prop_assert!(refresh.fits(&shown, current));
            prop_assert_eq!(refresh.items().iter().copied().collect::<Vec<_>>(), new.clone());
            prop_assert_eq!(refresh.selection(), current.and_then(|k| selected(&old, &new, k)));
            for k in (0..old.len()).step_by(37) {
                prop_assert_eq!(refresh.top(&shown, k), selected(&old, &new, k), "the photo {} at the view's top", k);
            }

            // An item edited, or turned, while the refresh was made: shown at once, and read again for the refresh.
            if let Some((at, turned)) = edit.filter(|_| !old.is_empty()) {
                let at = at % old.len();
                let change = |e: &mut Entry| {
                    e.rating = Rating::new(5);
                    if turned {
                        (e.width, e.height) = (e.height, e.width);
                    }
                };
                if shown.apply(&[at], change) {
                    prop_assert!(relay_near(&mut shown, at, 1000).is_some(), "the photo is in a row");
                    prop_assert!(!refresh.fits(&shown, current));
                }
                new.iter_mut().filter(|e| e.link == old[at].link).for_each(change);
                let fresh: Vec<Entry> = new.iter().filter(|e| e.link == old[at].link).copied().collect();
                refresh.patch(&fresh, SIZE);
                refresh.relay(SIZE);
                refresh.compare_again(&shown, current);
            }
            let view = see(&shown);
            let (next, changes) = refresh.into_parts();
            prop_assert_eq!(next.items().iter().copied().collect::<Vec<_>>(), new.clone());
            let mut whole = Shown::new(0, SIZE);
            append_part(&mut whole, new);
            prop_assert_eq!(see(&next), see(&whole), "laid out as a new list is");
            prop_assert_eq!((next.bordered(), next.pending()), (whole.bordered(), whole.pending()));
            told(view, &changes, &next);
        }
    }

    #[test]
    fn the_same_list_read_again_changes_nothing_and_is_held_once() {
        let all = list(&vec![(900, 600); 12_000]);
        let shown = shown_in_parts(&all, SIZE, CHUNK);
        let mut sharer = Sharer::new(shown.items());
        all.chunks(700).for_each(|part| sharer.part(part.to_vec()));
        let items = sharer.finish();
        assert!(items.chunks().zip(shown.items().chunks()).all(|(a, b)| Arc::ptr_eq(a, b)));
        let (_, changes) = Refresh::new(&shown, items, SIZE, None).into_parts();
        let rows = shown.rows().len();
        assert_eq!(changes, Changes { shape: Shape::Same, updates: Vec::new(), renumbered: rows..rows });
    }

    /// One photo more or less at a time, three hundred times: each refresh copies a chunk or two, and the chunks stay few.
    #[test]
    fn refreshes_share_what_did_not_change() {
        let mut all = list(&vec![(900, 600); 40_000]);
        let mut shown: Chunks<Entry> = all.iter().copied().collect();
        for k in 0..300_usize {
            let at = k * 7919 % all.len();
            if k % 3 == 0 {
                // The drain takes the photo out of the list when it is dropped here: that is the effect wanted.
                drop(all.drain(at..at + 1));
            } else {
                all.insert(at, entry(100_000 + i64::try_from(k).unwrap(), 900, 600));
            }
            let mut sharer = Sharer::new(&shown);
            all.chunks(CHUNK).for_each(|part| sharer.part(part.to_vec()));
            let next = sharer.finish();
            assert!(next.iter().eq(all.iter()));
            let fresh = next.chunks().filter(|c| !shown.chunks().any(|s| Arc::ptr_eq(s, c)));
            let copied: usize = fresh.map(|c| c.len()).sum();
            assert!(copied <= 4 * CHUNK, "refresh {k} copied {copied}");
            shown = next;
        }
        assert!(shown.chunks().count() <= 24, "{} chunks", shown.chunks().count());
    }

    #[test]
    fn files_rejected_since_are_taken_out() {
        let all = list(&[(900, 600); 30]);
        let mut shown = Shown::new(1, SIZE);
        append_part(&mut shown, all.clone());
        let mut refresh = Refresh::new(&shown, all.iter().copied().collect(), SIZE, Some(4));
        let gone = |e: &Entry| [5, 6, 20].contains(&e.link.get());
        assert_eq!(refresh.take_out(gone), 3);
        let refresh = Refresh::new(&shown, refresh.items().clone(), SIZE, Some(4));
        let left: Vec<Entry> = all.into_iter().filter(|e| !gone(e)).collect();
        assert_eq!(refresh.items().iter().copied().collect::<Vec<_>>(), left);
        assert_eq!(refresh.selection(), Some(4), "link 7, the next one listed after link 5");
        let view = see(&shown);
        let (next, changes) = refresh.into_parts();
        told(view, &changes, &next);
    }
}
