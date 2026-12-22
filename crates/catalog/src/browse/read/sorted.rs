//! A list in another order than the name's (GRID_LOAD_PLAN L4): read in name order, each entry with its sort key, and then put
//! in the key's order. Beside the entries there are 16 bytes a photo, its key and its place; the order is sorted by several
//! threads; the first entries are handed on at once, copied out; and then each entry is moved to its place once, in the memory
//! it is in, so the list is never held twice. Entries with the same key stay in name order.

use pg_model::grid::{Entry, GridPart, GridSplit};

use super::entry::SORT_COLUMN;

/// The threads a list is sorted on, as many as read it through the pool (LD2): at 24 million photos eight sorted the order in
/// 0.8 s (M26).
const THREADS: usize = 8;

/// The bits of an [`Ordered`] that hold the entry's place in name order.
const PLACE: u128 = (1 << 63) - 1;
/// The bit of an [`Ordered`] that says the entry has no key.
const MISSING: u128 = 1 << 127;

/// An entry's place in the sorted list, as one number: from the highest bit, whether its key is missing (so that it comes
/// last), the key (64 bits, [`Key`]), and its place in name order (63 bits), which breaks a tie. 16 bytes, as the order's
/// pairs of a key and a place would be.
type Ordered = u128;

/// A sort key as the list is ordered by it, from the key's column (`pg_query::key_sql`, a whole number or NULL): every whole
/// number in its order, or the other way round, and none after all of them either way. An [`Ordered`] with no place yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Key(u128);

impl Key {
    /// The key of `value`, in a `descending` list or not.
    fn new(value: Option<i64>, descending: bool) -> Key {
        let Some(value) = value else { return Key(MISSING) };
        // The sign bit flipped: the whole numbers in their order as unsigned ones.
        let up = u64::from_ne_bytes(value.to_ne_bytes()) ^ (1 << 63);
        Key(u128::from(if descending { !up } else { up }) << 63)
    }
}

/// The sort key of a row read with the key's column after the entry's.
pub(super) fn key_of(r: &rusqlite::Row, descending: bool) -> rusqlite::Result<Key> {
    Ok(Key::new(r.get(SORT_COLUMN)?, descending))
}

/// A list read in name order, to be put in its key's order.
pub(super) struct Sorter {
    /// The entries, in chunks of `chunk`: in name order until `finish` moves them to their places.
    chunks: Vec<Vec<Entry>>,
    chunk: usize,
    /// Each entry's key and place in name order: in the list's order once sorted.
    order: Vec<Ordered>,
}

impl Sorter {
    /// An empty list, kept in chunks of `chunk` entries (at least one): the sorted list is handed on a chunk at a time.
    pub(super) fn new(chunk: usize) -> Sorter {
        Sorter { chunks: Vec::new(), chunk: chunk.max(1), order: Vec::new() }
    }

    /// The next entry in name order, with its key.
    pub(super) fn push(&mut self, key: Key, entry: Entry) {
        // A list holds far fewer than 2⁶³ entries, so the place fits its bits.
        let place = u64::try_from(self.order.len()).map_or(PLACE, u128::from) & PLACE;
        match self.chunks.last_mut().filter(|c| c.len() < self.chunk) {
            Some(last) => last.push(entry),
            None => {
                let mut fresh = Vec::with_capacity(self.chunk);
                fresh.push(entry);
                self.chunks.push(fresh);
            }
        }
        self.order.push(key.0 | place);
    }

    /// Puts the order in place, on [`THREADS`] threads at most: the order is split at its middle value, and each half is sorted
    /// on a thread of its own, down to one for each thread.
    pub(super) fn sort(&mut self) {
        fn sort_part(part: &mut [Ordered], threads: usize) {
            if threads <= 1 || part.len() < 2 {
                part.sort_unstable();
                return;
            }
            let middle = part.len() / 2;
            let (below, _, above) = part.select_nth_unstable(middle);
            std::thread::scope(|scope| {
                let lower = scope.spawn(|| sort_part(below, threads / 2));
                sort_part(above, threads - threads / 2);
                if let Err(panic) = lower.join() {
                    std::panic::resume_unwind(panic);
                }
            });
        }
        sort_part(&mut self.order, THREADS);
    }

    /// The entry at a place in the chunks.
    fn at(&self, place: usize) -> Option<&Entry> {
        self.chunks.get(place / self.chunk)?.get(place % self.chunk)
    }

    /// The place in name order an item of the order names.
    fn place(ordered: Ordered) -> usize {
        usize::try_from(ordered & PLACE).unwrap_or(usize::MAX)
    }

    /// The first `count` entries of the sorted list, copied out, before the entries themselves are moved.
    pub(super) fn first(&self, count: usize) -> Vec<Entry> {
        self.order.iter().take(count).filter_map(|&o| self.at(Self::place(o))).copied().collect()
    }

    /// The entries moved to their places, each once, in the chunks they are in: the sorted list, in chunks.
    pub(super) fn finish(mut self) -> Vec<Vec<Entry>> {
        // The order's item at a place says where the entry for that place is. Each cycle of moves is followed from its first
        // place: the entry there is held, each place takes the entry that belongs in it, and the last takes the held one. A
        // place done is marked as its own, so its cycle is not followed again.
        for start in 0..self.order.len() {
            let mut from = self.order.get(start).map_or(start, |&o| Self::place(o));
            if from == start {
                continue;
            }
            let Some(&held) = self.at(start) else { break };
            let mut to = start;
            while from != start {
                let Some(&moved) = self.at(from) else { break };
                self.put(to, moved);
                to = from;
                from = self.order.get(to).map_or(start, |&o| Self::place(o));
            }
            self.put(to, held);
        }
        if let Some(last) = self.chunks.last_mut() {
            last.shrink_to_fit();
        }
        self.chunks
    }

    /// Puts `entry` at `place`, which is then done.
    fn put(&mut self, place: usize, entry: Entry) {
        let chunk = self.chunk;
        if let Some(slot) = self.chunks.get_mut(place / chunk).and_then(|c| c.get_mut(place % chunk)) {
            *slot = entry;
        }
        if let Some(ordered) = self.order.get_mut(place) {
            let own = u64::try_from(place).map_or(PLACE, u128::from) & PLACE;
            *ordered = (*ordered & !PLACE) | own;
        }
    }

    /// Sorts the list, and hands it on in parts of `split`'s sizes: the first at once, the rest once every entry is in its place,
    /// each a chunk as it is (made with `split.rest`, so none is copied). A list with no entry hands on nothing. `examined`
    /// goes with each part. False when `emit` asks to stop.
    pub(super) fn hand_on(mut self, split: GridSplit, examined: usize, emit: &mut dyn FnMut(GridPart) -> bool) -> bool {
        self.sort();
        let first = self.first(split.first.max(1));
        let mut skip = first.len();
        if skip == 0 {
            return true;
        }
        if !emit(GridPart { entries: first, examined, totals: None }) {
            return false;
        }
        // The entries handed on first are skipped: the chunks they are in give only what comes after them.
        for chunk in self.finish() {
            let len = chunk.len();
            let entries = if skip == 0 {
                // Handed on whole: its memory is the part's.
                chunk
            } else {
                chunk.get(skip.min(len)..).unwrap_or_default().to_vec()
            };
            skip = skip.saturating_sub(len);
            if !entries.is_empty() && !emit(GridPart { entries, examined, totals: None }) {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_model::grid::Borders;
    use pg_model::ids::{FileId, LinkId};
    use pg_model::media::Ext;
    use pg_model::orientation::Orientation;
    use pg_model::turns::Turns;
    use pg_testrng::Rng;

    /// An entry told apart by its link.
    fn entry(link: usize) -> Entry {
        let id = i64::try_from(link).unwrap();
        Entry {
            link: LinkId::new(id),
            id: FileId::new(id),
            mtime: 0,
            content_gen: 1,
            turns_queued: 0,
            volume: 0,
            width: 1,
            height: 1,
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

    /// A random list: its keys (some missing, some the same, some at the ends of `i64`), in name order.
    fn keys(rng: &mut Rng) -> Vec<Option<i64>> {
        let values = [i64::MIN, i64::MIN + 1, -3, 0, 2, 7, i64::MAX - 1, i64::MAX];
        let len = rng.below(120);
        (0..len).map(|_| values.get(rng.below(values.len() + 2)).copied()).collect()
    }

    /// The list in the key's order, as it is meant: whole numbers up or down, missing keys last, ties in name order.
    fn meant(keys: &[Option<i64>], descending: bool) -> Vec<Entry> {
        let mut places: Vec<usize> = (0..keys.len()).collect();
        places.sort_by(|&a, &b| match (keys[a], keys[b]) {
            (None, None) => a.cmp(&b),
            (None, Some(_)) => core::cmp::Ordering::Greater,
            (Some(_), None) => core::cmp::Ordering::Less,
            (Some(x), Some(y)) => (if descending { y.cmp(&x) } else { x.cmp(&y) }).then(a.cmp(&b)),
        });
        places.into_iter().map(entry).collect()
    }

    fn sorter(keys: &[Option<i64>], descending: bool, chunk: usize) -> Sorter {
        let mut sorter = Sorter::new(chunk);
        for (place, &value) in keys.iter().enumerate() {
            sorter.push(Key::new(value, descending), entry(place));
        }
        sorter
    }

    /// Random lists, either way, in chunks of any size: the first entries and the moved list are the list in its order, in
    /// chunks of the size asked for.
    #[test]
    fn a_sorted_list_is_in_its_keys_order_with_ties_in_name_order() {
        let mut rng = Rng::new(11);
        for _ in 0..2000 {
            let (keys, descending, chunk) = (keys(&mut rng), rng.below(2) == 1, 1 + rng.below(9));
            let meant = meant(&keys, descending);
            let mut sorted = sorter(&keys, descending, chunk);
            sorted.sort();
            let first = rng.below(keys.len() + 3);
            assert_eq!(sorted.first(first), &meant[..first.min(meant.len())]);
            let chunks = sorted.finish();
            assert_eq!(chunks.concat(), meant, "{keys:?} {descending} {chunk}");
            let sizes: Vec<usize> = chunks.iter().map(Vec::len).collect();
            assert!(sizes.iter().rev().skip(1).all(|&size| size == chunk), "{sizes:?}");
            assert!(sizes.last().is_none_or(|&size| (1..=chunk).contains(&size)), "{sizes:?}");
        }
    }

    /// Handed on in parts: the first of its size, then the rest, none empty, none larger than a chunk; and a stop is a stop.
    #[test]
    fn a_sorted_list_is_handed_on_in_parts() {
        let mut rng = Rng::new(12);
        for _ in 0..2000 {
            let (keys, descending) = (keys(&mut rng), rng.below(2) == 1);
            let split = GridSplit { first: rng.below(12), rest: 1 + rng.below(9) };
            let meant = meant(&keys, descending);
            let mut parts = Vec::new();
            // The part at which `emit` asks to stop, if the list has that many.
            let stop = 1 + rng.below(6);
            let went_on = sorter(&keys, descending, split.rest).hand_on(split, 40, &mut |part| {
                parts.push(part);
                parts.len() != stop
            });
            let at = format!("{keys:?} {descending} {split:?}, stopped at {stop}");
            assert_eq!(went_on, parts.len() != stop, "{at}");
            let joined: Vec<Entry> = parts.iter().flat_map(|p| p.entries.clone()).collect();
            if went_on {
                assert_eq!(joined, meant, "{at}");
            } else {
                assert_eq!(parts.len(), stop, "{at}");
                assert_eq!(joined, &meant[..joined.len()], "{at}");
            }
            if let Some(first) = parts.first() {
                assert_eq!(first.entries.len(), split.first.max(1).min(meant.len()), "{at}");
            }
            assert!(parts.iter().skip(1).all(|p| (1..=split.rest).contains(&p.entries.len())), "{at}");
            assert!(parts.iter().all(|p| p.examined == 40 && p.totals.is_none()), "{at}");
        }
    }

    /// The entries are moved in the memory they were read into: each full chunk is the one they were pushed into. The last,
    /// which is not full, is made as small as it holds.
    #[test]
    fn the_entries_are_moved_where_they_are() {
        let mut rng = Rng::new(13);
        let keys: Vec<Option<i64>> = (0..1000).map(|_| i64::try_from(rng.below(50)).ok()).collect();
        let mut sorted = sorter(&keys, false, 64);
        let memory: Vec<*const Entry> = sorted.chunks.iter().map(|c| c.as_ptr()).collect();
        sorted.sort();
        let chunks = sorted.finish();
        let full = memory.len() - 1;
        assert_eq!(chunks.iter().take(full).map(|c| c.as_ptr()).collect::<Vec<_>>(), &memory[..full]);
        assert_eq!(chunks.last().map(|c| (c.len(), c.capacity())), Some((1000 % 64, 1000 % 64)));
        assert_eq!(chunks.concat(), meant(&keys, false));
    }

    /// The keys order every whole number, and a missing one after all of them, either way.
    #[test]
    fn the_keys_order_every_whole_number_and_none_last() {
        let values = [i64::MIN, i64::MIN + 1, -1, 0, 1, i64::MAX - 1, i64::MAX];
        for pair in values.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            assert!(Key::new(Some(a), false) < Key::new(Some(b), false), "{a} {b}");
            assert!(Key::new(Some(a), true) > Key::new(Some(b), true), "{a} {b} down");
        }
        for value in values {
            for descending in [false, true] {
                assert!(Key::new(Some(value), descending) < Key::new(None, descending), "{value} {descending}");
                assert_eq!(Key::new(Some(value), descending).0 & PLACE, 0, "the key leaves the place's bits");
            }
        }
    }
}
