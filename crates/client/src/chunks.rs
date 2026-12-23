//! A list kept in chunks that its copies share. A copy costs a pointer for each chunk and not the list, so the window can hand
//! a worker the list it shows, and go on showing and changing its own: a change copies the chunk it is in, if it is shared,
//! and no other. A list that grows at its end moves nothing it has.

use alloc::sync::Arc;
use alloc::vec::Vec;

/// How many values a chunk is made with: a part of a list's read. A chunk that is added to holds up to twice as many.
pub const CHUNK: usize = 5000;

/// One chunk, and where it ends in the list.
#[derive(Debug)]
#[expect(
    clippy::rc_buffer,
    reason = "a chunk that no other list shares is changed in place (`Arc::make_mut`), and a `Vec` can shrink where a slice cannot: `drop_last` takes the last value off the last chunk"
)]
struct Chunk<T> {
    end: usize,
    values: Arc<Vec<T>>,
}

// By hand: a chunk is shared, so it is cloned for any `T`.
impl<T> Clone for Chunk<T> {
    fn clone(&self) -> Self {
        Chunk { end: self.end, values: self.values.clone() }
    }
}

/// A list in chunks. No chunk is empty.
#[derive(Debug)]
pub struct Chunks<T> {
    chunks: Vec<Chunk<T>>,
}

impl<T> Clone for Chunks<T> {
    fn clone(&self) -> Self {
        Chunks { chunks: self.chunks.clone() }
    }
}

impl<T> Default for Chunks<T> {
    fn default() -> Self {
        Chunks { chunks: Vec::new() }
    }
}

impl<T: Copy> Chunks<T> {
    /// How many values the list holds.
    pub fn len(&self) -> usize {
        self.chunks.last().map_or(0, |c| c.end)
    }

    /// Whether the list holds none.
    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// The number of the chunk that holds the value at `at`, and where the chunk begins: past the last one at the list's end.
    fn chunk_of(&self, at: usize) -> (usize, usize) {
        let chunk = self.chunks.partition_point(|c| c.end <= at);
        (chunk, self.start_of(chunk))
    }

    /// Where a chunk begins in the list.
    fn start_of(&self, chunk: usize) -> usize {
        chunk.checked_sub(1).and_then(|before| self.chunks.get(before)).map_or(0, |c| c.end)
    }

    /// The value at `at`; `None` past the end.
    pub fn get(&self, at: usize) -> Option<&T> {
        let (chunk, start) = self.chunk_of(at);
        self.chunks.get(chunk)?.values.get(at - start)
    }

    /// The last value.
    pub fn last(&self) -> Option<&T> {
        self.chunks.last()?.values.last()
    }

    /// Every value, in order, from either end.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &T> + Clone {
        self.chunks.iter().flat_map(|c| c.values.iter())
    }

    /// The values from `at` on.
    pub fn iter_from(&self, at: usize) -> impl Iterator<Item = &T> + Clone {
        let (chunk, start) = self.chunk_of(at);
        let chunks = self.chunks.get(chunk..).unwrap_or_default();
        // The chunk that holds `at` gives what it has from there; `at` lies before all of the others.
        chunks.iter().flat_map(|c| c.values.iter()).skip(at - start)
    }

    /// Adds values after the last one, as a chunk of their own.
    pub fn push(&mut self, values: Vec<T>) {
        if !values.is_empty() {
            self.chunks.push(Chunk { end: self.len() + values.len(), values: Arc::new(values) });
        }
    }

    /// Adds a chunk that another list has too, after the last value.
    #[expect(clippy::rc_buffer, reason = "the chunk type's `Arc<Vec<T>>` (see `Chunk`)")]
    pub(crate) fn push_shared(&mut self, values: Arc<Vec<T>>) {
        if !values.is_empty() {
            self.chunks.push(Chunk { end: self.len() + values.len(), values });
        }
    }

    /// Takes the last chunk off.
    #[expect(clippy::rc_buffer, reason = "the chunk type's `Arc<Vec<T>>` (see `Chunk`)")]
    pub(crate) fn pop_chunk(&mut self) -> Option<Arc<Vec<T>>> {
        self.chunks.pop().map(|c| c.values)
    }

    /// The chunks, in order.
    pub(crate) fn chunks(&self) -> impl Iterator<Item = &Arc<Vec<T>>> {
        self.chunks.iter().map(|c| &c.values)
    }

    /// Takes the last value out, if there is one.
    pub fn drop_last(&mut self) {
        match self.chunks.last_mut() {
            Some(last) if last.values.len() > 1 => {
                last.end -= 1;
                let values = Arc::make_mut(&mut last.values);
                values.truncate(values.len() - 1);
            }
            // The chunk holds that value alone, and a chunk is never empty: it goes whole.
            _ => drop(self.chunks.pop()),
        }
    }

    /// Changes the value at `at` in place; nothing past the end.
    pub fn edit(&mut self, at: usize, change: impl FnOnce(&mut T)) {
        let (chunk, start) = self.chunk_of(at);
        if let Some(chunk) = self.chunks.get_mut(chunk)
            && let Some(value) = Arc::make_mut(&mut chunk.values).get_mut(at - start)
        {
            change(value);
        }
    }

    /// Takes `gone` values out at `at` and puts `new` in their place. Only the chunks it touches are made again.
    pub fn splice(&mut self, at: usize, gone: usize, new: &[T]) {
        let at = at.min(self.len());
        let end = at.saturating_add(gone).min(self.len());
        if at == end && new.is_empty() {
            return;
        }
        // The chunks from the one that holds `at` (the last one, at the list's end) to the one that holds the last value gone.
        let first = self.chunk_of(at).0.min(self.chunks.len().saturating_sub(1));
        let last = self.chunks.partition_point(|c| c.end < end).max(first);
        let part = |chunk: usize| self.chunks.get(chunk).map_or(&[][..], |c| c.values.as_slice());
        let before = part(first).get(..at - self.start_of(first)).unwrap_or_default();
        let after = part(last).get(end - self.start_of(last)..).unwrap_or_default();
        let run = [before, new, after].concat();
        let made: Vec<Chunk<T>> = if run.len() <= 2 * CHUNK {
            let whole = Some(run).filter(|run| !run.is_empty());
            whole.into_iter().map(|run| Chunk { end: 0, values: Arc::new(run) }).collect()
        } else {
            run.chunks(CHUNK).map(|c| Chunk { end: 0, values: Arc::new(c.to_vec()) }).collect()
        };
        let mut end = self.start_of(first);
        // The chunks taken out are dropped here, which is when the splice takes effect.
        drop(self.chunks.splice(first..(last + 1).min(self.chunks.len()), made));
        for chunk in self.chunks.iter_mut().skip(first) {
            end += chunk.values.len();
            chunk.end = end;
        }
    }
}

/// Reads a list by places that never go back, without looking for the chunk each time.
pub(crate) struct Cursor<'a, T> {
    list: &'a Chunks<T>,
    chunk: usize,
}

/// A value [`Cursor::at`] found, with its chunk and its place in it: the same chunk at the same place holds the same value.
#[expect(clippy::rc_buffer, reason = "the chunk type's `Arc<Vec<T>>` (see `Chunk`)")]
pub(crate) struct Found<'a, T> {
    pub(crate) value: &'a T,
    chunk: &'a Arc<Vec<T>>,
    place: usize,
}

impl<T> Found<'_, T> {
    /// Whether the two are one value in memory, so it need not be compared.
    pub(crate) fn is_shared_with(&self, other: &Self) -> bool {
        self.place == other.place && Arc::ptr_eq(self.chunk, other.chunk)
    }
}

impl<'a, T: Copy> Cursor<'a, T> {
    /// At the list's start.
    pub(crate) fn new(list: &'a Chunks<T>) -> Self {
        Cursor { list, chunk: 0 }
    }

    /// The value at `at`, which is in the chunk of the last one asked for or in a later one; `None` past the end.
    pub(crate) fn at(&mut self, at: usize) -> Option<Found<'a, T>> {
        while self.list.chunks.get(self.chunk)?.end <= at {
            self.chunk += 1;
        }
        let place = at.checked_sub(self.list.start_of(self.chunk))?;
        let chunk = &self.list.chunks.get(self.chunk)?.values;
        Some(Found { value: chunk.get(place)?, chunk, place })
    }
}

/// Puts values into chunks, one after another.
pub(crate) struct Filler<T> {
    full: Chunks<T>,
    open: Vec<T>,
}

impl<T: Copy> Filler<T> {
    /// No value yet.
    pub(crate) fn new() -> Self {
        Filler { full: Chunks::default(), open: Vec::new() }
    }

    /// The next value.
    pub(crate) fn push(&mut self, value: T) {
        self.open.push(value);
        if self.open.len() == CHUNK {
            self.full.push(core::mem::take(&mut self.open));
        }
    }

    /// The list of them.
    pub(crate) fn finish(mut self) -> Chunks<T> {
        self.open.shrink_to_fit();
        self.full.push(self.open);
        self.full
    }
}

impl<T: Copy> FromIterator<T> for Chunks<T> {
    fn from_iter<I: IntoIterator<Item = T>>(values: I) -> Self {
        let mut out = Filler::new();
        values.into_iter().for_each(|value| out.push(value));
        out.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use proptest::prelude::*;

    fn all(list: &Chunks<u32>) -> Vec<u32> {
        list.iter().copied().collect()
    }

    /// What the list says of itself, against the plain list it should be.
    fn check(list: &Chunks<u32>, plain: &[u32]) {
        assert_eq!(all(list), plain);
        assert_eq!(list.iter().rev().copied().collect::<Vec<_>>(), plain.iter().rev().copied().collect::<Vec<_>>());
        assert_eq!((list.len(), list.is_empty(), list.last()), (plain.len(), plain.is_empty(), plain.last()));
        for at in 0..plain.len() + 2 {
            assert_eq!(list.get(at), plain.get(at), "at {at}");
            let rest: Vec<u32> = list.iter_from(at).copied().collect();
            assert_eq!(rest, plain.get(at..).unwrap_or_default(), "from {at}");
        }
        assert!(list.chunks.iter().all(|c| !c.values.is_empty()), "no chunk is empty");
    }

    proptest! {
        /// Parts added, values taken out, put in, changed and popped: the list is the plain one, and a copy taken before any of
        /// it still holds what it held.
        #[test]
        fn a_list_in_chunks_is_the_plain_list(
            parts in prop::collection::vec(prop::collection::vec(any::<u32>(), 0..40), 0..8),
            changes in prop::collection::vec((any::<u16>(), 0usize..60, prop::collection::vec(any::<u32>(), 0..30), 0..4u8), 0..8),
        ) {
            let (mut list, mut plain) = (Chunks::default(), Vec::new());
            for part in parts {
                plain.extend_from_slice(&part);
                list.push(part);
            }
            check(&list, &plain);
            for (at, gone, new, kind) in changes {
                let (copy, was) = (list.clone(), plain.clone());
                let at = usize::from(at) % (plain.len() + 1);
                match kind {
                    0 => {
                        list.drop_last();
                        plain.truncate(plain.len().saturating_sub(1));
                    }
                    1 => {
                        list.edit(at, |v| *v = v.wrapping_add(1));
                        if let Some(v) = plain.get_mut(at) {
                            *v = v.wrapping_add(1);
                        }
                    }
                    _ => {
                        list.splice(at, gone, &new);
                        // The splice puts the new values in when it is dropped here: that is the effect wanted.
                        drop(plain.splice(at..(at + gone).min(plain.len()), new));
                    }
                }
                check(&list, &plain);
                prop_assert_eq!(all(&copy), was, "the copy keeps its own");
            }
        }
    }

    /// A change copies the chunk it is in and shares the others, and a long run is cut into chunks of the usual size.
    #[test]
    fn a_change_copies_one_chunk() {
        let mut list: Chunks<u32> = (0..20_000).collect();
        assert_eq!(list.chunks.iter().map(|c| c.values.len()).collect::<Vec<_>>(), vec![CHUNK; 4]);
        let copy = list.clone();
        let shared = |a: &Chunks<u32>, b: &Chunks<u32>| {
            a.chunks.iter().filter(|x| b.chunks.iter().any(|y| Arc::ptr_eq(&x.values, &y.values))).count()
        };
        list.edit(7_000, |v| *v = 0);
        assert_eq!(shared(&list, &copy), 3);
        list.splice(12_000, 1, &[]);
        assert_eq!(shared(&list, &copy), 2);
        list.push(vec![1; 10]);
        assert_eq!((shared(&list, &copy), list.len()), (2, 20_009));
        let long: Vec<u32> = (0..12_000).collect();
        list.splice(0, 0, &long);
        assert_eq!(list.len(), 32_009);
        assert!(list.chunks.iter().all(|c| c.values.len() <= 2 * CHUNK));
    }
}
