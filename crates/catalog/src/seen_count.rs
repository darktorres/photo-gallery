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
//! The count also keeps which of its new rows the walk writes settled ([`Settling`], `Catalog::begin_scan` chooses): a
//! new row no tier of the pairing can match, as no candidate of any tier was there before it. Every new row of a walk of
//! a folder that held no link when it began; the new rows in the folders a walk that continues a first import makes (a
//! folder the stopped walk never reached). Such a row is written `unpaired = 0` and marked in the set as [`SETTLED`], so
//! it is not one of the pairing's fresh rows. A displaced row is the one thing the pairing could match a fresh row with
//! there (its replacement tier): a displace un-settles the walk's settled rows in its transaction ([`Marks::unsettle`]),
//! and from that transaction's commit the walk writes its new rows unpaired, as a walk of a folder with links does.

/// The set's mark (`temp.scan_seen.unpaired`) of a new row a settling walk wrote settled: not fresh (the pairing reads
/// the marks of 1), and told apart from a known file's settled mark (0), so a displace can un-settle exactly the rows the
/// walk wrote.
pub(crate) const SETTLED: i64 = 2;

/// Which of its new rows a walk writes settled (`Catalog::begin_scan` chooses, `writers::flush_staged` applies it per
/// row). A new row's folder is its first link's, the one the pairing reads it through (`file_link!`): the link written
/// with it, which the walk never moves (it is seen) and which goes missing only with a displace, which un-settles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Settling {
    /// None: the pairing at the walk's end decides every new row.
    #[default]
    None,
    /// Every new row: the walked folder held no link when the walk began, so no tier has a candidate in it.
    All,
    /// The new rows on the interned volume `volume` whose folder's row is above `above` (`folders.id` is AUTOINCREMENT,
    /// so a folder made after the walk began): a walk that continues a stopped first import
    /// (`deferred_ddl::first_walk_continues`), where every old row is on `volume` and in a folder at or below `above`.
    /// A new row in a folder the stopped walk wrote is left to the pairing (a file saved over while the app was closed
    /// is the replacement of the row it replaced).
    NewFolders {
        /// The greatest folder id when the walk began.
        above: i64,
        /// The walked folder's volume, interned (`volumes.id`).
        volume: i64,
    },
}

impl Settling {
    /// Whether the walk writes any new row settled.
    pub(crate) fn any(self) -> bool {
        self != Settling::None
    }

    /// The parameters of `writers::FLUSH_FILES`'s rule: whether any row settles, the folder id a settled row's folder is
    /// above, and the volume it is on (`None`: any).
    pub(crate) fn params(self) -> (bool, i64, Option<i64>) {
        match self {
            Settling::None => (false, i64::MAX, None),
            Settling::All => (true, i64::MIN, None),
            Settling::NewFolders { above, volume } => (true, above, Some(volume)),
        }
    }

    /// Whether a new row in the folder `folder_id`, on the interned volume `volume`, is written settled: the rule of
    /// `writers::FLUSH_FILES`, written again for the tests' oracle (`writers::flush_row_by_row`) to check it against.
    #[cfg(test)]
    pub(crate) fn settles(self, folder_id: i64, volume: i64) -> bool {
        match self {
            Settling::None => false,
            Settling::All => true,
            Settling::NewFolders { above, volume: on } => folder_id > above && volume == on,
        }
    }
}

use std::cell::Cell;
use std::sync::{Mutex, MutexGuard, PoisonError};

use pg_model::num::count_u64;

/// The marks of every connection's walk, in the process: the gauges' values. One lock holds both sums, so a commit or a
/// reset moves them with plain updates; an atomic's `fetch_add` would hand back the value it replaced, which nothing reads.
#[derive(Debug)]
struct Totals {
    seen: u64,
    fresh: u64,
}

static TOTALS: Mutex<Totals> = Mutex::new(Totals { seen: 0, fresh: 0 });

fn totals() -> MutexGuard<'static, Totals> {
    TOTALS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Marks made by one transaction, or held by one set: the rows the set took (`seen`), and those of them that are
/// unpaired (`fresh`). A transaction's marks also carry which of its new rows are written settled (`settling`, the
/// walk's when the transaction began) and whether it un-settled the walk's rows (`unsettled`), which its commit hands on.
#[derive(Debug, Default)]
pub(crate) struct Marks {
    seen: Cell<u64>,
    fresh: Cell<u64>,
    settling: Cell<Settling>,
    unsettled: Cell<bool>,
}

impl Marks {
    /// A transaction's marks of the walk whose count is `walk`: none yet, writing new rows settled as the walk does.
    pub(crate) fn of_walk(walk: &SeenCount) -> Marks {
        let marks = Marks::default();
        marks.settling.set(walk.settling());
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

    /// Which of the walk's new rows this transaction writes settled ([`SeenCount::settling`], until a displace in it).
    pub(crate) fn settling(&self) -> Settling {
        self.settling.get()
    }

    /// Whether this transaction writes any of the walk's new rows settled.
    pub(crate) fn settles(&self) -> bool {
        self.settling().any()
    }

    /// The transaction un-settled the walk's settled rows, `rows` of them, which are fresh now (the set took no row, so
    /// they are not counted as seen again): it writes its new rows unpaired from here, and the walk does from its commit.
    pub(crate) fn unsettle(&self, rows: usize) {
        self.fresh.set(self.fresh.get() + count_u64(rows));
        self.settling.set(Settling::None);
        self.unsettled.set(true);
    }
}

/// A connection's count of its walk's marks: every row the set took since it was last emptied, and the unpaired ones;
/// and which of its new rows the walk writes settled. Its values are added to the process-wide sums the gauges read, and
/// taken back out when it is reset or dropped.
#[derive(Debug, Default)]
pub(crate) struct SeenCount {
    marks: Marks,
    /// Which of its new rows the walk writes settled ([`SeenCount::settling`]).
    settling: Cell<Settling>,
}

impl SeenCount {
    /// Which of its new rows the walk writes settled: the rule it began with (`Catalog::begin_scan`), until a committed
    /// transaction of it displaced a row ([`Settling::None`] from then).
    pub(crate) fn settling(&self) -> Settling {
        self.settling.get()
    }

    /// Whether the walk writes any of its new rows settled ([`SeenCount::settling`]).
    #[cfg(test)]
    pub(crate) fn settles(&self) -> bool {
        self.settling().any()
    }

    /// The walk that begins now writes its new rows settled by `settling` (`Catalog::begin_scan`, after the set is
    /// emptied).
    pub(crate) fn begin_settling(&self, settling: Settling) {
        self.settling.set(settling);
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
            self.settling.set(Settling::None);
        }
        let (seen, fresh) = (committed.seen.get(), committed.fresh.get());
        self.marks.seen.set(self.marks.seen.get() + seen);
        self.marks.fresh.set(self.marks.fresh.get() + fresh);
        let mut sums = totals();
        sums.seen = sums.seen.wrapping_add(seen);
        sums.fresh = sums.fresh.wrapping_add(fresh);
    }

    /// Empties the count, as the set is emptied: its values go back out of the process-wide sums. The walk is over, and
    /// so is its settling.
    pub(crate) fn reset(&self) {
        self.settling.set(Settling::None);
        let seen = self.marks.seen.replace(0);
        let fresh = self.marks.fresh.replace(0);
        let mut sums = totals();
        sums.seen = sums.seen.wrapping_sub(seen);
        sums.fresh = sums.fresh.wrapping_sub(fresh);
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
    pg_span::gauge("catalog.seen_rows", || totals().seen);
    pg_span::gauge("catalog.fresh_rows", || totals().fresh);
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
        count.begin_settling(Settling::All);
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
        count.begin_settling(Settling::NewFolders { above: 3, volume: 1 });
        assert_eq!(Marks::of_walk(&count).settling(), Settling::NewFolders { above: 3, volume: 1 });
        count.reset();
        assert!(!count.settles(), "a reset ends the walk");
    }

    /// A walk that continues a first import settles a new row only in a folder made after it began, on its volume; the
    /// other rules settle every row or none.
    #[test]
    fn a_continued_first_import_settles_the_new_rows_of_its_new_folders_on_its_volume() {
        let continued = Settling::NewFolders { above: 3, volume: 1 };
        assert!(continued.settles(4, 1));
        assert!(!continued.settles(3, 1), "a folder the stopped walk wrote");
        assert!(!continued.settles(4, 2), "another volume");
        assert!(Settling::All.settles(1, 2) && !Settling::None.settles(4, 1));
        assert!(continued.any() && Settling::All.any() && !Settling::None.any());
    }
}
