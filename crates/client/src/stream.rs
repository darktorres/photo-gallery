//! A list on its way in parts: the parts that wait to be shown, in the list's order, and the files edited since it was asked
//! for. A part is read from the state the catalog was in when the list's read began, so an edit made since is not in it: each
//! edited file that a part holds is read again before the part is shown, whenever the part comes.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;

use pg_model::containers::MapExt as _;
use pg_model::grid::Entry;
use pg_model::ids::{FileId, LinkId};
use pg_model::verdict::Verdict;

/// A part that waits.
struct Part {
    entries: Vec<Entry>,
    /// The edits up to this one are in `entries`: their files were read again for it.
    seen: u64,
    /// Its edited files are being read again, as of this edit.
    reading: Option<u64>,
}

/// What the first waiting part needs.
#[derive(Debug, PartialEq)]
pub enum Next {
    /// Nothing to do: no part waits, or the first one's files are being read.
    Wait,
    /// These files are read again for it, and the answer goes to [`Stream::fresh`].
    Read(Vec<FileId>),
    /// It is ready: these entries are shown.
    Show(Vec<Entry>),
}

/// A list on its way in parts.
#[derive(Default)]
pub struct Stream {
    /// Each file edited since the list was asked for, with the number of its latest edit. Kept to the list's end, since any
    /// part still to come may hold it.
    edits: BTreeMap<FileId, u64>,
    /// How many edits were made.
    edit: u64,
    parts: VecDeque<Part>,
    /// Whether the list hides rejects.
    hides: bool,
    /// The rejects taken out of parts, not yet given out (`take_dropped`).
    dropped: usize,
}

impl Stream {
    /// A list that was just asked for, which hides rejects or not.
    pub fn new(hides: bool) -> Stream {
        Stream { hides, ..Stream::default() }
    }

    /// Whether no part waits.
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// A file was edited and its write is committed, whether the list shows the file yet or not.
    pub fn edited(&mut self, file: FileId) {
        self.edit += 1;
        self.edits.put(file, self.edit);
    }

    /// A part came in.
    pub fn part(&mut self, entries: Vec<Entry>) {
        self.parts.push_back(Part { entries, seen: 0, reading: None });
    }

    /// Moves the stream on, by what the first waiting part needs: a part that is ready is given out here, so the parts come in
    /// their order. Not an iterator's next: [`Next::Wait`] is no end, and the stream is asked again when more comes.
    pub fn advance(&mut self) -> Next {
        let Some(front) = self.parts.front_mut() else { return Next::Wait };
        if front.reading.is_some() {
            return Next::Wait;
        }
        // Most lists come without an edit, and then no part is looked through.
        let mut files = Vec::new();
        if !self.edits.is_empty() {
            let late = |id: &FileId| self.edits.get(id).is_some_and(|&edit| edit > front.seen);
            files.extend(front.entries.iter().map(|e| e.id).filter(late));
            files.sort_unstable();
            files.dedup();
        }
        if files.is_empty() {
            return self.parts.pop_front().map_or(Next::Wait, |part| Next::Show(part.entries));
        }
        front.reading = Some(self.edit);
        Next::Read(files)
    }

    /// The entries of the files `advance` named, as the catalog has them now: each takes its link's place in the first part. A
    /// file that could not be read keeps the entry it had. In a list that hides rejects, a file rejected since is taken out.
    pub fn fresh(&mut self, fresh: Vec<Entry>) {
        let Some(front) = self.parts.front_mut() else { return };
        let Some(seen) = front.reading.take() else { return };
        front.seen = seen;
        let fresh: BTreeMap<LinkId, Entry> = fresh.into_iter().map(|e| (e.link, e)).collect();
        let before = front.entries.len();
        front.entries.retain_mut(|slot| {
            let Some(now) = fresh.get(&slot.link) else { return true };
            *slot = *now;
            !(self.hides && now.verdict == Some(Verdict::Reject))
        });
        self.dropped += before - front.entries.len();
    }

    /// How many rejects were taken out of the parts since this was last asked: they belong to the list's hidden count.
    pub fn take_dropped(&mut self) -> usize {
        core::mem::take(&mut self.dropped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::entry;
    use alloc::vec;
    use pg_model::rating::Rating;
    use proptest::prelude::*;

    fn file(id: i64) -> FileId {
        FileId::new(id)
    }

    #[test]
    fn a_part_without_an_edited_file_is_shown_as_it_came() {
        let mut s = Stream::new(false);
        assert_eq!(s.advance(), Next::Wait);
        s.edited(file(9));
        s.part(vec![entry(1, 1, 1)]);
        s.part(vec![entry(2, 1, 1)]);
        assert_eq!(s.advance(), Next::Show(vec![entry(1, 1, 1)]));
        assert_eq!(s.advance(), Next::Show(vec![entry(2, 1, 1)]));
        assert!(s.is_empty());
    }

    /// The edit is made before any part is in, and its file is in the second one: the note outlives the first.
    #[test]
    fn an_edited_file_is_read_again_in_whichever_part_holds_it() {
        let mut s = Stream::new(false);
        s.edited(file(2));
        s.part(vec![entry(1, 1, 1)]);
        s.part(vec![entry(2, 1, 1), entry(3, 1, 1)]);
        s.part(vec![entry(4, 1, 1)]);
        assert_eq!(s.advance(), Next::Show(vec![entry(1, 1, 1)]));
        assert_eq!(s.advance(), Next::Read(vec![file(2)]));
        assert_eq!(s.advance(), Next::Wait, "the third part doesn't overtake it");
        // Edited again while it is read: it is read once more.
        s.edited(file(2));
        s.fresh(vec![entry(2, 1, 1)]);
        assert_eq!(s.advance(), Next::Read(vec![file(2)]));
        let rated = Entry { rating: Rating::new(4), ..entry(2, 1, 1) };
        s.fresh(vec![rated]);
        assert_eq!(s.advance(), Next::Show(vec![rated, entry(3, 1, 1)]));
        assert_eq!(s.advance(), Next::Show(vec![entry(4, 1, 1)]));
    }

    /// A file at two links is read once, and each item takes its own link's entry; one that can't be read stays as it was.
    #[test]
    fn each_item_takes_its_own_links_entry() {
        let mut s = Stream::new(false);
        let second = Entry { link: LinkId::new(9), ..entry(2, 1, 1) };
        s.part(vec![entry(2, 1, 1), second, entry(5, 1, 1)]);
        s.edited(file(2));
        s.edited(file(5));
        assert_eq!(s.advance(), Next::Read(vec![file(2), file(5)]));
        let rated = |e: Entry| Entry { rating: Rating::new(3), ..e };
        s.fresh(vec![rated(second), rated(entry(2, 1, 1))]);
        assert_eq!(s.advance(), Next::Show(vec![rated(entry(2, 1, 1)), rated(second), entry(5, 1, 1)]));
    }

    #[test]
    fn a_file_rejected_since_is_taken_out_and_counted_only_where_rejects_are_hidden() {
        let reject = Entry { verdict: Some(Verdict::Reject), ..entry(2, 1, 1) };
        for hides in [true, false] {
            let mut s = Stream::new(hides);
            s.part(vec![entry(1, 1, 1), entry(2, 1, 1)]);
            s.edited(file(2));
            assert_eq!(s.advance(), Next::Read(vec![file(2)]));
            s.fresh(vec![reject]);
            let left = if hides { vec![entry(1, 1, 1)] } else { vec![entry(1, 1, 1), reject] };
            assert_eq!(s.advance(), Next::Show(left));
            assert_eq!((s.take_dropped(), s.take_dropped()), (usize::from(hides), 0));
        }
    }

    proptest! {
        /// Edits, parts and answers in any order: every part is shown in the list's order with the values the catalog has when
        /// it is shown.
        #[test]
        fn nothing_stale_is_shown(steps in prop::collection::vec((0u8..4, 1i64..40, 1u8..6), 1..200)) {
            let mut catalog: Vec<Entry> = (1..40).map(|id| entry(id, 1, 1)).collect();
            let read = catalog.clone();
            let mut coming = read.chunks(7);
            let mut s = Stream::new(false);
            let (mut shown, mut asked): (Vec<Entry>, Option<Vec<FileId>>) = (Vec::new(), None);
            let end = core::iter::repeat_n([(1, 1, 1), (2, 1, 1), (3, 1, 1)], 60).flatten();
            for (step, id, stars) in steps.into_iter().chain(end) {
                match step {
                    0 => {
                        let edited = catalog.iter_mut().filter(|e| e.id == file(id));
                        edited.for_each(|e| e.rating = Rating::new(stars));
                        shown.iter_mut().filter(|e| e.id == file(id)).for_each(|e| e.rating = Rating::new(stars));
                        s.edited(file(id));
                    }
                    1 => coming.next().into_iter().for_each(|part| s.part(part.to_vec())),
                    2 => match s.advance() {
                        Next::Wait => {}
                        Next::Read(files) => asked = Some(files),
                        Next::Show(entries) => shown.extend(entries),
                    },
                    _ => {
                        if let Some(files) = asked.take() {
                            s.fresh(catalog.iter().filter(|e| files.contains(&e.id)).copied().collect());
                        }
                    }
                }
                prop_assert_eq!(&shown, &catalog[..shown.len()]);
            }
            prop_assert_eq!(shown.len(), catalog.len(), "every part is shown in the end");
        }
    }
}
