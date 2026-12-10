//! The walk's probes of the rows it lists: what a relist and a probe read of a folder's rows. The methods are
//! `ScanLease`'s (the walk's lease, [`ScanLease`]). Every path the walk lists is decided on its own, a file's second
//! name (a hard link) included: each name is a link of the file (`ScanWriter::record_file`).

use std::collections::BTreeMap;

use pg_model::location::Location;
use pg_model::rules::PathRules;
use rusqlite::{Connection, OptionalExtension, params};

use crate::convert::identity_to_sql;
use crate::error::{Error, Result};
use crate::scan_lease::ScanLease;
use crate::types::{FolderRow, FolderRows, LinkKey, Prior, ScannedFile, SeenRow, folder_row_at, keyed};

impl ScanLease<'_> {
    /// The mark of a folder's relist, read in one snapshot before the folder is listed again (3.1): the change number
    /// (`meta.seq`), and the folder row's id and merged folder (none when the folder has no row).
    pub fn relist(&self, folder: &Location) -> Result<Relist> {
        let path_key = self.rules.location_key(folder);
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
    ///
    /// **A walk that began on a catalog with no files reads nothing** (FAST_FIRST_IMPORT_PLAN row R2, as row L does for
    /// `ScanLease::prior_states`): every entry is `Changed` with no prior, and the batch's own lookup in its transaction
    /// (`ScanWriter::record_file`) stays the authority. A first import's probes all missed, one read each (8.85M of them,
    /// 40.4 s, on E:). The rows such a walk can find are its own and those written since it began. Its own row at the
    /// listed folder and name can't be (a folder is decided once a walk), so its own row is another name of the file (a
    /// hard link, or a file moved under the walk): the batch stages a new link whatever the prior, which guards only a
    /// write over an existing link. A row written since, by another walk, gets `None`, the prior that never overwrites a
    /// row: the file is marked seen and the next walk records it, as `prior_states` does there. Not on a walk that
    /// continues a first import (`deferred_ddl::first_walk_continues`): an earlier walk's row of a file changed while the
    /// app was closed needs its prior, or its change would wait for the next walk.
    pub fn probe(&self, relist: &Relist, f: &ScannedFile<'_>) -> Result<Probe> {
        if self.began_empty.get() {
            return Ok(Probe::Changed { prior: None });
        }
        let key = (identity_to_sql(f.identity.volume), identity_to_sql(f.identity.file_index));
        // The file's link at the listed folder and name if it has one, else the link it is read through (`file_link!`),
        // which the batch moves; the change number is the greater of the link's and the file's.
        let found = self
            .conn
            .prepare_cached(concat!(
                "SELECT l.folder_id, max(l.changed, f.changed), ",
                folder_row_columns!(),
                " FROM files f JOIN links l ON l.id = coalesce(
                     (SELECT id FROM links WHERE file_id = f.id AND folder_id = ?3 AND name = ?4 ORDER BY missing LIMIT 1),
                     ",
                file_link!("f"),
                ") WHERE f.volume = (SELECT id FROM volumes WHERE serial = ?1) AND f.file_ref = ?2"
            ))?
            .query_row(params![key.0, key.1, relist.folder, f.name.as_bytes()], |r| {
                Ok(Probed { folder: r.get(0)?, changed: r.get(1)?, row: folder_row_at(r, 2)? })
            })
            .optional()?;
        let Some(found) = found else { return Ok(Probe::Changed { prior: None }) };
        if found.folder == relist.folder {
            let rows = FolderRows {
                mark: relist.mark,
                mid: relist.mid,
                rows: BTreeMap::from([keyed(key, found.row.clone())]),
            };
            if let Some(row) = rows.unchanged(f) {
                return Ok(Probe::Unchanged(row));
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
    /// The link is in the folder and equals the listing: the batch only marks it seen.
    Unchanged(SeenRow),
    /// The file is new to the catalog, or its row must be checked against the listing. `prior` is the row's size and
    /// mtime when it did not change since the relist's mark (the batch writes only while the row still has them), and
    /// `None` otherwise (the batch only marks the row seen).
    Changed {
        /// The row's size and mtime as of the relist's mark, when they are still those.
        prior: Option<Prior>,
    },
}

/// `Catalog::folder_rows_upto` (in `roots`) on `conn`, for the catalog's connection and a folder reader's.
pub(crate) fn folder_rows_upto_on(
    conn: &Connection,
    rules: PathRules,
    folder: &Location,
    cap: usize,
) -> Result<Option<FolderRows>> {
    let cap = i64::try_from(cap).unwrap_or(i64::MAX);
    let snapshot = conn.unchecked_transaction()?;
    let mark: i64 = snapshot.prepare_cached("SELECT value FROM meta WHERE key = 'seq'")?.query_row([], |r| r.get(0))?;
    let path_key = rules.location_key(folder);
    let row: Option<(i64, i64)> = snapshot
        .prepare_cached("SELECT id, mid FROM folders WHERE path_key = ?1")?
        .query_row([&path_key], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let (folder_id, mid) = row.unwrap_or((0, 0));
    // A row past the cap (the cap'th row, counted from zero) means more than `cap` rows: the folder is not read whole.
    let more: Option<i64> = snapshot
        .prepare_cached("SELECT 1 FROM links WHERE folder_id = ?1 LIMIT 1 OFFSET ?2")?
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

/// The links of the folder with id `folder_id`, by their name and their file's identity (the shape [`FolderRows`] keeps).
fn folder_rows_of(conn: &Connection, folder_id: i64) -> Result<BTreeMap<LinkKey, FolderRow>> {
    let rows = conn
        .prepare_cached(concat!(
            "SELECT v.serial, f.file_ref, ",
            folder_row_columns!(),
            " FROM links l JOIN files f ON f.id = l.file_id JOIN volumes v ON v.id = f.volume
             WHERE l.folder_id = ?1"
        ))?
        .query_map([folder_id], |r| Ok(keyed((r.get(0)?, r.get(1)?), folder_row_at(r, 2)?)))?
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
