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
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use pg_model::ids::FileIdentity;
use pg_model::num::count_u64;
use pg_model::rules::{Path as RulePath, PathRules};
use rusqlite::{Connection, OptionalExtension, params};

use crate::convert::identity_to_sql;
use crate::core::{Catalog, ScanLease};
use crate::error::{Error, Result};
use crate::types::{FolderRow, FolderRows, Prior, ScannedFile, ext_at, kind_at};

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

/// The walk's identity set (`temp.scan_ids`, 3.1): the identities the walk has claimed, so that a second path to a file
/// is skipped. It replaces the walk's in-RAM `BTreeSet`, which held 25-35 B per file of the root. A temporary table of
/// the lane's connection, on disk (`temp_store = FILE`): a walk empties it when it begins ([`ScanLease::begin_identities`])
/// and when it ends ([`ScanLease::end_identities`]).
impl ScanLease<'_> {
    /// Empties the walk's identity set, making the table on first use: a walk begins with none.
    pub fn begin_identities(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS scan_ids(volume INTEGER NOT NULL, file_ref INTEGER NOT NULL,
                 PRIMARY KEY(volume, file_ref)) WITHOUT ROWID;
             DELETE FROM temp.scan_ids;",
        )?;
        Ok(())
    }

    /// Empties the walk's identity set, as the walk ends (a walk that ends early leaves it to the next walk's start).
    pub fn end_identities(&self) -> Result<()> {
        self.conn.execute("DELETE FROM temp.scan_ids", [])?;
        Ok(())
    }

    /// Claims each identity of `ids` in the walk's set, in order: `true` for one the set did not hold (the walk meets
    /// it first), `false` for a second path to it. One deferred transaction on the temporary database, which neither
    /// waits for nor holds the catalog's write lock.
    pub fn claim_identities(&self, ids: &[FileIdentity]) -> Result<Vec<bool>> {
        let tx = self.conn.unchecked_transaction()?;
        let mut claimed = Vec::with_capacity(ids.len());
        {
            let mut insert =
                tx.prepare_cached("INSERT OR IGNORE INTO temp.scan_ids(volume, file_ref) VALUES (?1, ?2)")?;
            for id in ids {
                let changed = insert.execute(params![identity_to_sql(id.volume), identity_to_sql(id.file_index)])?;
                claimed.push(changed == 1);
            }
        }
        tx.commit()?;
        Ok(claimed)
    }

    /// Claims one identity in the walk's set: `true` when the set did not hold it (see [`ScanLease::claim_identities`]).
    pub fn claim_identity(&self, id: FileIdentity) -> Result<bool> {
        let changed = self
            .conn
            .prepare_cached("INSERT OR IGNORE INTO temp.scan_ids(volume, file_ref) VALUES (?1, ?2)")?
            .execute(params![identity_to_sql(id.volume), identity_to_sql(id.file_index)])?;
        Ok(changed == 1)
    }

    /// The mark of a folder's relist, read in one snapshot before the folder is listed again (3.1): the change number
    /// (`meta.seq`), and the folder row's id and merged folder (none when the folder has no row).
    pub fn relist(&self, folder: &RulePath) -> Result<Relist> {
        let path_key = self.rules.path_key(folder);
        let snapshot = self.conn.unchecked_transaction()?;
        let mark: i64 =
            snapshot.prepare_cached("SELECT value FROM meta WHERE key = 'seq'")?.query_row([], |r| r.get(0))?;
        let row: Option<(i64, i64)> = snapshot
            .prepare_cached("SELECT id, mid FROM folders WHERE path_key = ?1")?
            .query_row([&path_key], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        snapshot.commit()?;
        let (folder, mid) = row.unwrap_or((0, 0));
        Ok(Relist { mark, folder, mid })
    }

    /// Decides one listed file of a relist (3.1), by its identity: the file's row as the catalog holds it now, read in
    /// one snapshot, one read per file (the relist keeps no folder's rows in RAM).
    ///
    /// **Why the per-entry read is as safe as the folder's rows read before the listing (Phase F).** The mark is the
    /// change number, read before the folder's listing began. A write to a row stamps the row's `changed` with a new
    /// number, taken in the write's own transaction, past every mark read before it (`prior_states` relies on the same
    /// stamp, and so does `FolderRows::unchanged`'s caller). So a row whose `changed` is at or below the mark has not
    /// changed since the listing began, and its size and mtime are those the listing was taken against: that is the
    /// prior the batch compares with, and the batch's write happens only while the row still has it
    /// (`ScanWriter::record_file`). A row past the mark did change, and gets no prior: the batch only marks it seen, as
    /// `prior_states` does for a row changed since the listing. Each read is one snapshot, at a later instant than the
    /// mark, and the two cases above are exact at any such instant.
    ///
    /// The unchanged test compares the listing with the row as it is now (`FolderRows::unchanged`, the same test as the
    /// inline path's). It only decides whether the walk writes: a row that already equals the listing needs no write
    /// whatever it changed since the mark, and a row that does not equal it is handed to the batch as above. So the
    /// argument holds for the same cases as `prior_states`: a row in the folder, a row moved in from another folder, a
    /// hard link's other name written in the window, and a file new to the catalog (no row, so the batch inserts it).
    /// The inline path (a folder of at most `INLINE_ENTRIES` rows and entries) keeps its folder's rows, read before the
    /// listing, as before.
    pub fn probe(&self, relist: &Relist, f: &ScannedFile<'_>) -> Result<Probe> {
        let key = (identity_to_sql(f.identity.volume), identity_to_sql(f.identity.file_index));
        let found = self
            .conn
            .prepare_cached(
                "SELECT f.id, f.folder_id, f.unpaired, f.missing, f.name, f.ext, f.kind, f.size, f.mtime, f.mid, f.created,
                        f.changed
                 FROM files f
                 WHERE f.volume = (SELECT id FROM volumes WHERE serial = ?1) AND f.file_ref = ?2",
            )?
            .query_row(params![key.0, key.1], |r| {
                Ok(Probed {
                    folder: r.get(1)?,
                    changed: r.get(11)?,
                    row: FolderRow {
                        id: r.get(0)?,
                        unpaired: r.get::<_, i64>(2)? != 0,
                        missing: r.get::<_, i64>(3)? != 0,
                        name: r.get(4)?,
                        ext: ext_at(r, 5)?,
                        kind: kind_at(r, 6)?,
                        size: r.get(7)?,
                        mtime: r.get(8)?,
                        mid: r.get(9)?,
                        created: r.get(10)?,
                    },
                })
            })
            .optional()?;
        let Some(found) = found else { return Ok(Probe::Changed { prior: None }) };
        if found.folder == relist.folder {
            let rows =
                FolderRows { mark: relist.mark, mid: relist.mid, rows: BTreeMap::from([(key, found.row.clone())]) };
            if let Some((id, unpaired)) = rows.unchanged(f) {
                return Ok(Probe::Unchanged { id, unpaired });
            }
        }
        let prior = (found.changed <= relist.mark).then_some(Prior { size: found.row.size, mtime: found.row.mtime });
        Ok(Probe::Changed { prior })
    }
}

/// A row as a probe read it, with its folder and its change number.
struct Probed {
    folder: i64,
    changed: i64,
    row: FolderRow,
}

/// A folder's relist mark (see [`ScanLease::relist`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Relist {
    /// The change number when the mark was read.
    mark: i64,
    /// The folder row's id, or 0 for a folder with no row.
    folder: i64,
    /// The folder row's merged folder, or 0.
    mid: i64,
}

/// What a relist's probe makes of one listed file (see [`ScanLease::probe`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    /// The row is in the folder and equals the listing: the batch only marks it seen. Its id, and whether it is unpaired.
    Unchanged {
        /// The row's id.
        id: i64,
        /// Whether the row is unpaired.
        unpaired: bool,
    },
    /// The file is new to the catalog, or its row must be checked against the listing. `prior` is the row's size and
    /// mtime when it did not change since the relist's mark (the batch writes only while the row still has them), and
    /// `None` otherwise (the batch only marks the row seen).
    Changed {
        /// The row's size and mtime as of the relist's mark, when they are still those.
        prior: Option<Prior>,
    },
}

impl Catalog {
    /// The rows of `folder`, as [`Catalog::folder_rows`] gives them, unless it has more than `cap` of them: then `None`,
    /// and the folder is relisted instead. The read is bounded by `cap` rows in RAM, in one snapshot.
    pub fn folder_rows_upto(&self, folder: &RulePath, cap: usize) -> Result<Option<FolderRows>> {
        folder_rows_upto_on(&self.conn, self.rules, folder, cap)
    }
}

/// [`Catalog::folder_rows_upto`] on `conn`, for the catalog's connection and a folder reader's.
pub(crate) fn folder_rows_upto_on(
    conn: &Connection,
    rules: PathRules,
    folder: &RulePath,
    cap: usize,
) -> Result<Option<FolderRows>> {
    let cap = i64::try_from(cap).unwrap_or(i64::MAX);
    let snapshot = conn.unchecked_transaction()?;
    let mark: i64 = snapshot.prepare_cached("SELECT value FROM meta WHERE key = 'seq'")?.query_row([], |r| r.get(0))?;
    let path_key = rules.path_key(folder);
    let row: Option<(i64, i64)> = snapshot
        .prepare_cached("SELECT id, mid FROM folders WHERE path_key = ?1")?
        .query_row([&path_key], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let (folder_id, mid) = row.unwrap_or((0, 0));
    // A row past the cap (the cap'th row, counted from zero) means more than `cap` rows: the folder is not read whole.
    let more: Option<i64> = snapshot
        .prepare_cached("SELECT 1 FROM files WHERE folder_id = ?1 LIMIT 1 OFFSET ?2")?
        .query_row(params![folder_id, cap], |r| r.get(0))
        .optional()?;
    let rows = if more.is_some() {
        None
    } else {
        let rows = folder_rows_of(&snapshot, folder_id)?;
        Some(FolderRows { mark, mid, rows })
    };
    snapshot.commit()?;
    Ok(rows)
}

/// The rows of the folder with id `folder_id`, by identity (the shape [`FolderRows`] keeps).
fn folder_rows_of(conn: &Connection, folder_id: i64) -> Result<BTreeMap<(i64, i64), FolderRow>> {
    let rows = conn
        .prepare_cached(
            "SELECT v.serial, f.file_ref, f.id, f.unpaired, f.missing, f.name, f.ext, f.kind, f.size, f.mtime, f.mid,
                    f.created
             FROM files f JOIN volumes v ON v.id = f.volume
             WHERE f.folder_id = ?1",
        )?
        .query_map([folder_id], |r| {
            let row = FolderRow {
                id: r.get(2)?,
                unpaired: r.get::<_, i64>(3)? != 0,
                missing: r.get::<_, i64>(4)? != 0,
                name: r.get(5)?,
                ext: ext_at(r, 6)?,
                kind: kind_at(r, 7)?,
                size: r.get(8)?,
                mtime: r.get(9)?,
                mid: r.get(10)?,
                created: r.get(11)?,
            };
            Ok(((r.get(0)?, r.get(1)?), row))
        })?
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
    Ok(rows)
}

impl Error {
    /// Whether the error is SQLite's disk full (`SQLITE_FULL`): a write the disk had no room for, which a walk reports as
    /// out of space (`ScanError::OutOfSpace`).
    pub fn disk_full(&self) -> bool {
        matches!(self, Error::Sqlite(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull))
    }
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
