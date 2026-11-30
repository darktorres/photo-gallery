//! The walk's count of the rows it has marked in its set (`temp.scan_seen`): every mark, and the fresh ones (unpaired).
//!
//! The set is a temporary table of one connection, so each connection keeps its own count ([`SeenCount`], a field of
//! `Catalog`). A count moves only with the rows the set took: a write's marks are counted as the writer makes them
//! ([`Marks`], held by its transaction) and join the connection's count when that transaction commits, so a batch that
//! rolls back counts nothing, as the rows it marked do not survive either. The count is reset wherever the set is
//! emptied. The pairing reads the fresh count when it starts, as its tiers' total, instead of counting the set again.
//! The pairing's own changes to the set (a rebind's marks and deletes, made in its batches after the read) are not
//! counted: the count is the walk's marks, and it is emptied with the set at the walk's end.
//!
//! The gauges (`catalog.seen_rows`, `catalog.fresh_rows`) read process-wide sums of the connections' counts, which move
//! with the same commits and resets, so they need no catalog: they are registered by [`register_gauges`].

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

use pg_model::num::count_u64;

/// The marks of every connection's walk, in the process: the gauges' values.
static SEEN_ROWS: AtomicU64 = AtomicU64::new(0);
static FRESH_ROWS: AtomicU64 = AtomicU64::new(0);

/// Marks made by one transaction, or held by one set: the rows the set took (`seen`), and those of them that are
/// unpaired (`fresh`).
#[derive(Debug, Default)]
pub(crate) struct Marks {
    seen: Cell<u64>,
    fresh: Cell<u64>,
}

impl Marks {
    /// Counts one insert into the set: `inserted` is the rows it changed (`INSERT OR IGNORE` changes none for a row the
    /// set already has), and `unpaired` the mark it made.
    pub(crate) fn count(&self, inserted: usize, unpaired: bool) {
        let n = count_u64(inserted);
        self.seen.set(self.seen.get() + n);
        if unpaired {
            self.fresh.set(self.fresh.get() + n);
        }
    }
}

/// A connection's count of its walk's marks: every row the set took since it was last emptied, and the unpaired ones.
/// Its values are added to the process-wide sums the gauges read, and taken back out when it is reset or dropped.
#[derive(Debug, Default)]
pub(crate) struct SeenCount {
    marks: Marks,
}

impl SeenCount {
    /// The rows the set took since it was last emptied (the tests' reading: the pairing needs only the fresh ones).
    #[cfg(test)]
    pub(crate) fn seen(&self) -> u64 {
        self.marks.seen.get()
    }

    /// The unpaired rows the set took since it was last emptied: the pairing's fresh rows.
    pub(crate) fn fresh(&self) -> u64 {
        self.marks.fresh.get()
    }

    /// Adds a committed transaction's marks to this count.
    pub(crate) fn add(&self, committed: &Marks) {
        let (seen, fresh) = (committed.seen.get(), committed.fresh.get());
        self.marks.seen.set(self.marks.seen.get() + seen);
        self.marks.fresh.set(self.marks.fresh.get() + fresh);
        SEEN_ROWS.fetch_add(seen, Ordering::Relaxed);
        FRESH_ROWS.fetch_add(fresh, Ordering::Relaxed);
    }

    /// Empties the count, as the set is emptied: its values go back out of the process-wide sums.
    pub(crate) fn reset(&self) {
        let seen = self.marks.seen.replace(0);
        let fresh = self.marks.fresh.replace(0);
        SEEN_ROWS.fetch_sub(seen, Ordering::Relaxed);
        FRESH_ROWS.fetch_sub(fresh, Ordering::Relaxed);
    }
}

impl Drop for SeenCount {
    /// A connection closed with rows in its set leaves nothing in the process-wide sums.
    fn drop(&mut self) {
        self.reset();
    }
}

/// Registers the walk's gauges, `catalog.seen_rows` and `catalog.fresh_rows` (idempotent: the first registration of a
/// name stays, and every registration reads the same sums).
pub(crate) fn register_gauges() {
    pg_span::gauge("catalog.seen_rows", || SEEN_ROWS.load(Ordering::Relaxed));
    pg_span::gauge("catalog.fresh_rows", || FRESH_ROWS.load(Ordering::Relaxed));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only inserts the set took are counted, and an unpaired one is fresh as well; a reset empties the count.
    #[test]
    fn marks_count_the_rows_the_set_took_and_the_fresh_ones() {
        let count = SeenCount::default();
        let marks = Marks::default();
        marks.count(1, true);
        marks.count(0, true);
        marks.count(1, false);
        count.add(&marks);
        assert_eq!((count.seen(), count.fresh()), (2, 1));
        count.reset();
        assert_eq!((count.seen(), count.fresh()), (0, 0));
    }
}
