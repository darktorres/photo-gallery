//! The walk's count of the rows it has marked in its set (`temp.scan_seen`): every mark, and the fresh ones (unpaired).
//!
//! Each connection keeps its own count ([`SeenCount`], a field of `Catalog`). A count moves only with the rows the set
//! took: a write's marks are counted as the writer makes them ([`Marks`], held by its transaction) and join the
//! connection's count when that transaction commits, so a batch that rolls back counts nothing, as the rows it marked do
//! not survive either. The count is reset wherever the set is emptied. The pairing reads the fresh count when it starts,
//! as its tiers' total, instead of counting the set again. The pairing's own changes to the set (a rebind's marks and
//! deletes, made in its batches after the read) are not counted: the count is the walk's marks, and it is emptied with
//! the set at the walk's end.
//!
//! The gauges (`catalog.seen_rows`, `catalog.fresh_rows`) read process-wide sums of the connections' counts, which move
//! with the same commits and resets, so they need no catalog: they are registered by [`register_gauges`].
//!
//! The count also keeps whether the walk writes its new rows settled ([`SeenCount::settles`]): a walk of a folder that
//! held no link when it began (`Catalog::begin_scan`), whose new rows no tier of the pairing can match, as none was
//! there before it. Such a row is written `unpaired = 0` and marked in the set as [`SETTLED`], so it is not one of the
//! pairing's fresh rows. A displaced row is the one thing the pairing could match a fresh row with (its replacement
//! tier): a displace un-settles the walk's settled rows in its transaction ([`Marks::unsettle`]), and from that
//! transaction's commit the walk writes its new rows unpaired, as a walk of a folder with links does.

/// The set's mark (`temp.scan_seen.unpaired`) of a new row a settling walk wrote settled: not fresh (the pairing reads
/// the marks of 1), and told apart from a known file's settled mark (0), so a displace can un-settle exactly the rows the
/// walk wrote.
pub(crate) const SETTLED: i64 = 2;

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

use pg_model::num::count_u64;

/// The marks of every connection's walk, in the process: the gauges' values.
static SEEN_ROWS: AtomicU64 = AtomicU64::new(0);
static FRESH_ROWS: AtomicU64 = AtomicU64::new(0);

/// Marks made by one transaction, or held by one set: the rows the set took (`seen`), and those of them that are
/// unpaired (`fresh`). A transaction's marks also carry whether its new rows are written settled (`settles`, the walk's
/// when the transaction began) and whether it un-settled the walk's rows (`unsettled`), which its commit hands on.
#[derive(Debug, Default)]
pub(crate) struct Marks {
    seen: Cell<u64>,
    fresh: Cell<u64>,
    settles: Cell<bool>,
    unsettled: Cell<bool>,
}

impl Marks {
    /// A transaction's marks of the walk whose count is `walk`: none yet, writing new rows settled when the walk does.
    pub(crate) fn of_walk(walk: &SeenCount) -> Marks {
        let marks = Marks::default();
        marks.settles.set(walk.settles());
        marks
    }

    /// Counts one insert into the set: `inserted` is the rows it changed (`INSERT OR IGNORE` changes none for a row the
    /// set already has), and `unpaired` the mark it made.
    pub(crate) fn count(&self, inserted: usize, unpaired: bool) {
        let n = count_u64(inserted);
        self.seen.set(self.seen.get() + n);
        if unpaired {
            self.fresh.set(self.fresh.get() + n);
        }
    }

    /// Whether this transaction writes the walk's new rows settled ([`SeenCount::settles`], until a displace in it).
    pub(crate) fn settles(&self) -> bool {
        self.settles.get()
    }

    /// The transaction un-settled the walk's settled rows, `rows` of them, which are fresh now (the set took no row, so
    /// they are not counted as seen again): it writes its new rows unpaired from here, and the walk does from its commit.
    pub(crate) fn unsettle(&self, rows: usize) {
        self.fresh.set(self.fresh.get() + count_u64(rows));
        self.settles.set(false);
        self.unsettled.set(true);
    }
}

/// A connection's count of its walk's marks: every row the set took since it was last emptied, and the unpaired ones;
/// and whether the walk writes its new rows settled. Its values are added to the process-wide sums the gauges read, and
/// taken back out when it is reset or dropped.
#[derive(Debug, Default)]
pub(crate) struct SeenCount {
    marks: Marks,
    /// The walk writes its new rows settled ([`SeenCount::settles`]).
    settles: Cell<bool>,
}

impl SeenCount {
    /// Whether the walk writes its new rows settled: it began on a folder that held no link (`Catalog::begin_scan`), and no
    /// committed transaction of it has displaced a row since.
    pub(crate) fn settles(&self) -> bool {
        self.settles.get()
    }

    /// The walk that begins now writes its new rows settled, or not (`Catalog::begin_scan`, after the set is emptied).
    pub(crate) fn begin_settling(&self, settles: bool) {
        self.settles.set(settles);
    }

    /// The rows the set took since it was last emptied (the tests' reading: the pairing needs only the fresh ones).
    #[cfg(test)]
    pub(crate) fn seen(&self) -> u64 {
        self.marks.seen.get()
    }

    /// The unpaired rows the set took since it was last emptied: the pairing's fresh rows.
    pub(crate) fn fresh(&self) -> u64 {
        self.marks.fresh.get()
    }

    /// Adds a committed transaction's marks to this count. A transaction that un-settled the walk's rows ends its
    /// settling.
    pub(crate) fn add(&self, committed: &Marks) {
        if committed.unsettled.get() {
            self.settles.set(false);
        }
        let (seen, fresh) = (committed.seen.get(), committed.fresh.get());
        self.marks.seen.set(self.marks.seen.get() + seen);
        self.marks.fresh.set(self.marks.fresh.get() + fresh);
        SEEN_ROWS.fetch_add(seen, Ordering::Relaxed);
        FRESH_ROWS.fetch_add(fresh, Ordering::Relaxed);
    }

    /// Empties the count, as the set is emptied: its values go back out of the process-wide sums. The walk is over, and
    /// so is its settling.
    pub(crate) fn reset(&self) {
        self.settles.set(false);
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

    /// A settling walk's transactions write settled until one un-settles: its rows count as fresh, the transactions after
    /// its commit write unpaired, and one that rolled back (not added) leaves the walk settling.
    #[test]
    fn an_unsettle_counts_its_rows_fresh_and_ends_the_walks_settling_at_its_commit() {
        let count = SeenCount::default();
        count.begin_settling(true);
        let rolled_back = Marks::of_walk(&count);
        rolled_back.unsettle(3);
        assert!(!rolled_back.settles());
        assert!(count.settles(), "not committed: the walk still settles");
        let committed = Marks::of_walk(&count);
        assert!(committed.settles());
        committed.count(2, false);
        committed.unsettle(2);
        count.add(&committed);
        assert_eq!((count.seen(), count.fresh()), (2, 2));
        assert!(!count.settles() && !Marks::of_walk(&count).settles());
        count.begin_settling(true);
        count.reset();
        assert!(!count.settles(), "a reset ends the walk");
    }
}
