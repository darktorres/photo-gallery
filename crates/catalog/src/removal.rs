//! Removing a folder from the library for good: its files go from the catalog, with their analyses, ratings and queued
//! writes, and its folders, and the walks' rows under it. The removal does not check that the folder is on disk: an
//! offline folder, or one a walk no longer sees, is removed like any other.
//!
//! The removal runs in steps, each idempotent, and the marker `root_removals` says it is not finished:
//!
//! - **A** [`Catalog::begin_removal`]: one transaction takes the library folder and its leases away and makes the marker.
//!   From here the folder is not a library folder, and no walk of it can write.
//! - **B** [`Catalog::hide_pages`]: its files are marked missing, in batches, so the grid and every pass stop seeing them
//!   before anything is deleted.
//! - **C** [`Catalog::drive_removals`]: its files are deleted in batches of `SWEEP_BATCH`, each batch in one short
//!   transaction (the cascades go with it: analyses, ratings, verdicts, fix marks, pairs, failures). A file with a
//!   recorded write (`file_writes.
//!   temp`, the only whole copy of an edit) is kept, and so is its folder: the write finishes it, or the user discards it
//!   ([`Catalog::discard_removal`]).
//! - **D** (the end of C): the folders with no file left go, the walks' `scans` rows under the folder go, and the marker
//!   goes, in one transaction; while files are kept, the marker records how many.
//! - **E** [`Catalog::shrink`]: the freed pages are given back to the file system.
//!
//! A crash after any step leaves the marker, and the next drive finishes the rest. The thumbnails are the caller's: the
//! `before_page` callback of [`Catalog::drive_removals`] forgets each batch's, before the batch is deleted.

use std::rc::Rc;

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use pg_model::ids::{FileId, RootId};
use pg_model::location::Location;
use pg_model::num::count_u64;
use pg_model::removal::{Begun, Volumes};
use pg_model::rules::PathRules;

use crate::convert::identity_to_sql;
use crate::core::Catalog;
use crate::error::{Error, Result};
use crate::keyset::{Dir, KeySeek};
use crate::subtree::{FOLDER_PAGE, FolderPages};
use crate::transaction::{checkpoint_truncate, durable_transaction, write_transaction};

use crate::types::{SWEEP_BATCH, Subtree, roots_on, stored_location, under_params};
use pg_span::Class as Step;

/// One link a removal hides: still present (`missing = 0`), marked missing; its file goes missing with it unless it has a
/// present link elsewhere (`links_file_updated`). A tagged write (`removal.hide`).
const HIDE: &str = "UPDATE links SET missing = 1 WHERE id = ?1 AND missing = 0";

// The removal's steps (section 3.7 of the import tracing plan), each an exclusive step of the thread that runs it, tallied
// into the nearest scope above it (the removal's span, `removal.drive` or the coordinator's): the steps of a drive do
// not nest in one another, and the thumbnails' forget between them is the caller's (`removal.forget`).

/// Step A, the marker made (`Catalog::begin_removal`).
const BEGIN: Step = Step::step("removal.begin");
/// The hidden folders an older build left given markers (`Catalog::adopt_hidden_folders`). Items: the markers made.
const ADOPT: Step = Step::step("removal.adopt");
/// One batch of step B: a page of a folder's present links read, and hidden in a transaction of its own. Items: the files
/// hidden.
const HIDE_BATCH: Step = Step::step("removal.hide.batch");
/// A page of the removal's folders read (`FolderPages`). Items: the folders.
const FOLDER_PAGE_STEP: Step = Step::step("removal.folder_page");
/// A page of a folder's deletable links read (step C). Items: the links.
const PAGE: Step = Step::step("removal.page");
/// A batch's checks and the files its delete leaves with no link, read in a transaction. Items: the files.
const BATCH_FILES_STEP: Step = Step::step("removal.batch_files");
/// A batch's links and files deleted, the cascades with them. Items: the files deleted.
const DELETE: Step = Step::step("removal.delete");
/// A folder's watermark moved (or reset at the end of a drive).
const WATERMARK: Step = Step::step("removal.watermark");
/// Step D: the files still kept counted, then the folders and the marker gone or the count recorded. Items: the files
/// kept.
const FINISH: Step = Step::step("removal.finish");
/// The files under the removals counted, for their progress's total (`Catalog::removal_files_of`).
const FILES_OF: Step = Step::step("removal.files_of");

/// The folder row of a removal's marker (`root_removals.folder_id`), at `loc`, if the marker is there. A marker names the
/// folder row, so the row is what the removal's statements find; no row is made by a look-up.
fn marker_folder(conn: &Connection, rules: PathRules, loc: &Location) -> Result<Option<i64>> {
    Ok(crate::tree::row_of(conn, rules, loc)?.map(|(id, _)| id))
}

/// The marker rows in the order they were made: each one's volume serial, stored place and deferred count.
const MARKERS: &str = "SELECT v.serial, f.path, r.deferred FROM root_removals r
    JOIN folders f ON f.id = r.folder_id JOIN volumes v ON v.id = f.volume ORDER BY r.id";

/// What a drive of the removals did: the files deleted, the files kept for an unfinished write, and whether the drive
/// was stopped before the end (the removal goes on at the next drive).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Driven {
    /// The files the removal deleted.
    pub files: u64,
    /// The files it left for a later try (a write is pending on them).
    pub deferred: u64,
    /// Whether the removal stopped before it finished.
    pub stopped: bool,
}

/// A removal that is not finished: its folder, and the files kept for an unfinished write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    /// The folder being removed.
    pub location: Location,
    /// The files deferred so far.
    pub deferred: u64,
}

/// What [`Catalog::discard_removal`] deleted: the rows, and the temp files their writes had recorded, as their locations.
/// The temps are the only copies of the edits they held; the caller unlinks them and says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discarded {
    /// The rows discarded.
    pub rows: u64,
    /// The temp files the discarded writes had.
    pub temps: Vec<Location>,
}

/// The links of one folder that a delete page may take: those whose file has no recorded write, bound with the folder
/// (`?1`). A link whose file's write is recorded is kept, and the keyset steps past it (it is read once per drive, not on
/// every page).
const FOLDER_DELETABLE: &str = concat!("folder_id = ?1 AND ", not_being_written!(links));

/// The batch's links, deleted if they are still in the folder and their file still has no recorded write (a write recorded
/// since the page was read keeps its file and its link: its temp is the only copy of the edit).
const DELETE_LINKS: &str = "DELETE FROM links WHERE id IN rarray(?1) AND folder_id = ?2 AND NOT EXISTS \
                            (SELECT 1 FROM file_writes w WHERE w.file_id = links.file_id AND w.temp IS NOT NULL)";

/// The files of the batch's links (`?1`) that have no link outside it: the files its delete leaves with none, which go
/// with it (their thumbnails are the caller's to forget first).
const BATCH_FILES: &str = "SELECT DISTINCT file_id FROM links WHERE id IN rarray(?1) AND NOT EXISTS \
                           (SELECT 1 FROM links o WHERE o.file_id = links.file_id AND o.id NOT IN rarray(?1))";

/// The files of `?1` left with no link: deleted, with what hangs off them (the cascades).
const DELETE_UNLINKED: &str =
    "DELETE FROM files WHERE id IN rarray(?1) AND NOT EXISTS (SELECT 1 FROM links WHERE file_id = files.id)";

impl Catalog {
    /// Step A: takes the library folder `root` out of the library, with its leases, and makes its marker, in one
    /// transaction. `expected` is the folder the caller showed (as the rules have it, not as text): when the id names
    /// another folder now, nothing changes ([`Begun::Changed`]). The folder's files are still there, and visible, until
    /// [`Catalog::hide_pages`] runs.
    pub fn begin_removal(&self, root: RootId, expected: &Location) -> Result<Begun> {
        let rules = self.rules;
        let _step = pg_span::tally_timer(BEGIN);
        let _named = pg_span::in_statement("removal.begin");
        let tx = durable_transaction(&self.conn)?;
        let stored: Option<i64> =
            tx.query_row("SELECT folder_id FROM roots WHERE id = ?1", [root.get()], |r| r.get(0)).optional()?;
        let Some(folder) = stored else { return Ok(Begun::NotFound) };
        let location = crate::tree::location_of(&tx, rules, folder)?;
        if !rules.same_location(&location, expected) {
            return Ok(Begun::Changed);
        }
        if marker_present(&tx, Some(folder))? {
            return Ok(Begun::Pending(location));
        }
        let volumes = volumes_under(&tx, rules, &location)?;
        // The root the lookup above found is the one deleted.
        let deleted = tx.execute("DELETE FROM roots WHERE id = ?1", [root.get()])?;
        if deleted != 1 {
            return Err(rusqlite::Error::StatementChangedRows(deleted).into());
        }
        // The root's sets lose it (`root_sets::remap`): a set left with no root has its files counted in no row. Its links
        // are removed later, and their triggers see no root for them, so they change no count.
        crate::root_sets::remap(&tx, &[root.get()], None)?;
        release_leases(&tx, rules, &location)?;
        let begun = tx.execute("INSERT INTO root_removals(folder_id, started) VALUES (?1, unixepoch())", [folder])?;
        crate::error::one_row(begun, "the removal's marker")?;
        tx.commit()?;
        Ok(Begun::Started { location, volumes })
    }

    /// The lanes a removal of `location` parks, read now: the volumes of its present files (`Volumes`). The files are still
    /// present until [`Catalog::hide_pages`] runs.
    pub fn removal_volumes(&self, location: &Location) -> Result<Volumes> {
        volumes_under(&self.conn, self.rules, location)
    }

    /// Step B: hides the files under `location`, in batches. Idempotent: a batch that is hidden already changes nothing,
    /// so the resume of a removal can run it again. Each batch checks the folder's marker in its own transaction, as the
    /// drive does: once the removal has finished, been discarded, or been overtaken by a library folder over it, nothing
    /// more is hidden. Returns the files hidden by this call.
    pub fn hide_pages(&self, location: &Location) -> Result<u64> {
        let rules = self.rules;
        // No marker, nothing is hidden: each batch below would be skipped.
        let Some(marker) = marker_folder(&self.conn, rules, location)? else { return Ok(0) };
        // The folders of the removal a page at a time, and each folder's present links a page at a time by id: a page is
        // read (no write transaction is open), then hidden in a transaction of its own. No list of ids is built.
        let mut folders = FolderPages::new(&self.conn, rules, location, FOLDER_PAGE);
        let keys = KeySeek::single("id", Dir::Asc);
        let mut hidden: u64 = 0;
        loop {
            let page = folder_page(&mut folders)?;
            if page.is_empty() {
                return Ok(hidden);
            }
            for (_, folder) in page {
                let mut last: Option<Vec<Value>> = None;
                loop {
                    // A pulse per batch: a removal of many files shows it moves.
                    pg_span::tick();
                    let mut step = pg_span::tally_timer(HIDE_BATCH);
                    let rows = {
                        let _named = pg_span::in_statement("removal.hide.page");
                        keys.next_page(
                            &self.conn,
                            "SELECT id FROM links",
                            "missing = 0 AND folder_id = ?1",
                            &[Value::Integer(folder)],
                            last.as_deref(),
                            SWEEP_BATCH,
                            |r| r.get::<_, i64>(0),
                        )?
                    };
                    let Some(next) = rows.last().map(|(key, _)| key.clone()) else { break };
                    last = Some(next);
                    let tx = durable_transaction(&self.conn)?;
                    if batch_skipped(&tx, rules, location, marker)? {
                        tx.commit()?;
                        return Ok(hidden);
                    }
                    let mut batch: u64 = 0;
                    {
                        let _named = pg_span::in_statement("removal.hide");
                        for (_, id) in rows {
                            let _tag = pg_dbfile::write_tag("removal.hide");
                            batch += count_u64(pg_dbfile::execute_write(&tx, HIDE, [id])?);
                        }
                    }
                    tx.commit()?;
                    step.items(batch);
                    hidden += batch;
                }
            }
        }
    }

    /// Steps C and D for every marker, as far as they go (see [`Catalog::drive_removals_of`]).
    pub fn drive_removals(&self, before_page: &mut dyn FnMut(&[i64]) -> bool) -> Result<Driven> {
        self.drive_removals_where(&|_: &Location| true, before_page)
    }

    /// Steps C and D for the markers at `folders` only, as far as they go. The library's delete job drives the removals its
    /// hide job has hidden, and leaves the others to their own drives: a removal whose hide is running has its files still
    /// visible, and no delete may touch them. `before_page` is called with each batch's file ids before the batch is deleted
    /// (the caller forgets their thumbnails there); it returns `false` to stop: the drive then ends with [`Driven::stopped`],
    /// and the marker stays for the next drive. A marker is dropped without a deletion when a library folder that overlaps it
    /// is found (an older build added one meanwhile): the rows stay hidden, and that folder's walk takes them back.
    pub fn drive_removals_of(
        &self,
        folders: &[Location],
        before_page: &mut dyn FnMut(&[i64]) -> bool,
    ) -> Result<Driven> {
        let rules = self.rules;
        self.drive_removals_where(
            &|loc: &Location| folders.iter().any(|folder| rules.same_location(folder, loc)),
            before_page,
        )
    }

    /// The drive of the markers `wanted` takes, in their order.
    fn drive_removals_where(
        &self,
        wanted: &dyn Fn(&Location) -> bool,
        before_page: &mut dyn FnMut(&[i64]) -> bool,
    ) -> Result<Driven> {
        let mut driven = Driven::default();
        for marker in self.removal_markers()?.into_iter().filter(|marker| wanted(&marker.location)) {
            if !drive_one(self, &marker.location, before_page, &mut driven)? {
                driven.stopped = true;
                break;
            }
        }
        Ok(driven)
    }

    /// [`Catalog::drive_removals`] for the one marker at `location`: the other removals are left as they are, and their
    /// markers stay for their own drives.
    pub(crate) fn drive_removal(
        &self,
        location: &Location,
        before_page: &mut dyn FnMut(&[i64]) -> bool,
    ) -> Result<Driven> {
        let mut driven = Driven::default();
        for marker in self.removal_markers()?.into_iter().filter(|m| self.rules.same_location(&m.location, location)) {
            if !drive_one(self, &marker.location, before_page, &mut driven)? {
                driven.stopped = true;
                break;
            }
        }
        Ok(driven)
    }

    /// Gives a marker to each folder whose files are hidden while no library folder and no removal covers them: what an
    /// older build left when it hid a removed folder's files and kept no marker. Their removal then finishes them like any
    /// other, deleting their rows and thumbnails. A folder that overlaps a library folder is left alone (its scan keeps
    /// its files), and so is one under a marker already. Returns how many markers were made.
    ///
    /// The candidates are streamed, not collected (D-7): the folders that hold a hidden link, in `path_key` order, read
    /// through the folders' key index as the loop goes. In that order a folder's subtree is one run of keys right after
    /// it, so a candidate is covered by the markers there were before (a handful: one per removal not finished) or by the
    /// last marker this call made; none older can cover it, and none is kept.
    pub fn adopt_hidden_folders(&self) -> Result<u64> {
        let rules = self.rules;
        let mut step = pg_span::tally_timer(ADOPT);
        let existing: Vec<Location> = self.removal_markers()?.into_iter().map(|m| m.location).collect();
        let tx = durable_transaction(&self.conn)?;
        let roots: Vec<Location> = roots_on(&tx, rules)?.into_iter().map(|r| r.location).collect();
        let mut last_made: Option<Location> = None;
        let mut made: u64 = 0;
        let mut examined: u64 = 0;
        {
            let _named = pg_span::in_statement("removal.adopt.candidates");
            let mut stmt = tx.prepare(
                "SELECT fo.id, v.serial, fo.path FROM folders fo JOIN volumes v ON v.id = fo.volume \
                 WHERE EXISTS (SELECT 1 FROM links l WHERE l.folder_id = fo.id AND l.missing = 1) ORDER BY fo.path_key",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                examined += 1;
                let (folder_id, serial, bytes): (i64, i64, Vec<u8>) = (row.get(0)?, row.get(1)?, row.get(2)?);
                let Some(folder) = rules.parse_location(serial.cast_unsigned(), &bytes) else { continue };
                let overlaps_root = roots.iter().any(|r| overlaps(rules, r, &folder));
                let covered = existing.iter().chain(last_made.as_ref()).any(|m| rules.location_under(&folder, m));
                if overlaps_root || covered {
                    continue;
                }
                // No marker covers it, so its row is new: a row changed other than one is an error.
                let begun =
                    tx.execute("INSERT INTO root_removals(folder_id, started) VALUES (?1, unixepoch())", [folder_id])?;
                crate::error::one_row(begun, "an adopted folder's removal marker")?;
                last_made = Some(folder);
                made += 1;
            }
        }
        tx.commit()?;
        step.items(made);
        if made > 0 {
            tracing::info!(made, examined, "removal.adopt");
        } else {
            tracing::debug!(made, examined, "removal.adopt");
        }
        Ok(made)
    }

    /// The removals not finished, with the files each keeps.
    pub fn removal_markers(&self) -> Result<Vec<Marker>> {
        let rules = self.rules;
        let rows: Vec<(i64, Vec<u8>, u64)> = self
            .conn
            .prepare(MARKERS)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut markers = Vec::with_capacity(rows.len());
        for (serial, bytes, deferred) in rows {
            let location = stored_location(rules, serial, &bytes)?;
            markers.push(Marker { location, deferred });
        }
        Ok(markers)
    }

    /// The files under the removals of `folders` (kept ones included): the total of their progress. One statement whose
    /// folders are the key ranges of the removals' subtrees (`under_range!`, one pair of bounds per removal), so no list
    /// of their folder ids is read into memory (D-7); a file with links under two of the removals is counted once.
    pub fn removal_files_of(&self, folders: &[Location]) -> Result<u64> {
        if folders.is_empty() {
            return Ok(0);
        }
        let _step = pg_span::tally_timer(FILES_OF);
        let mut ranges = String::new();
        let mut bounds: Vec<Value> = Vec::with_capacity(folders.len() * 2);
        for (at, folder) in folders.iter().enumerate() {
            let under = under_params(self.rules, folder);
            let (low, high) = (at * 2 + 1, at * 2 + 2);
            if at > 0 {
                ranges.push_str(" OR ");
            }
            ranges.push_str(&format!("(path_key >= ?{low} AND (?{high} IS NULL OR path_key < ?{high}))"));
            bounds.push(Value::Blob(under.key));
            bounds.push(under.upper.map_or(Value::Null, Value::Blob));
        }
        let sql = format!(
            "SELECT count(DISTINCT file_id) FROM links WHERE folder_id IN (SELECT id FROM folders WHERE {ranges})"
        );
        let _named = pg_span::in_statement("removal.files_of");
        Ok(self.conn.query_row(&sql, rusqlite::params_from_iter(bounds), |r| r.get(0))?)
    }

    /// Whether `file` is under a removal not finished: its files are going, and no write of the app's may change them. A
    /// file is judged by the link it is written through (`file_link!`).
    pub fn under_marker(&self, file: FileId) -> Result<bool> {
        let folder: Option<(i64, Vec<u8>)> = self
            .conn
            .query_row(
                concat!(
                    "SELECT v.serial, f.path FROM files x JOIN links l ON l.id = ",
                    file_link!("x"),
                    " JOIN folders f ON f.id = l.folder_id JOIN volumes v ON v.id = f.volume WHERE x.id = ?1"
                ),
                [file.get()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((serial, folder)) = folder else { return Ok(false) };
        let folder = stored_location(self.rules, serial, &folder)?;
        Ok(self.removal_markers()?.iter().any(|m| self.rules.location_under(&folder, &m.location)))
    }

    /// Gives up the removal of `location` that waits for writes: its remaining rows go with their recorded writes, and
    /// the folders and the marker with them. Refused when a library folder overlaps it. `None` when no removal of it is
    /// pending. The caller unlinks the returned temps (see [`Discarded`]).
    pub fn discard_removal(&self, location: &Location) -> Result<Option<Discarded>> {
        let rules = self.rules;
        let tx = durable_transaction(&self.conn)?;
        let Some(marker) = marker_folder(&tx, rules, location)? else { return Ok(None) };
        if !marker_present(&tx, Some(marker))? {
            return Ok(None);
        }
        if overlapping_root(&tx, rules, location)?.is_some() {
            return Err(Error::RootAgain { location: location.clone() });
        }
        let folders = folder_ids_under(&tx, rules, location)?;
        // The files whose every link is in the removal's folders: they go, with their writes. A file with a link outside
        // keeps its writes, and loses only these links.
        let files: Vec<i64> = {
            let mut stmt = tx.prepare(
                "SELECT DISTINCT file_id FROM links WHERE folder_id IN rarray(?1) AND NOT EXISTS \
                 (SELECT 1 FROM links o WHERE o.file_id = links.file_id AND o.folder_id NOT IN rarray(?1))",
            )?;
            let rows = stmt.query_map([Rc::new(values(&folders))], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let temps: Vec<(i64, i64, Vec<u8>)> = {
            let mut stmt = tx.prepare(
                "SELECT w.temp_volume, v.serial, w.temp FROM file_writes w JOIN volumes v ON v.id = w.temp_volume
                 WHERE w.temp IS NOT NULL AND w.file_id IN rarray(?1)",
            )?;
            let rows = stmt.query_map([Rc::new(values(&files))], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        // The temps are recorded as leftovers in this transaction, before the rows that name them go: a temp the caller
        // can't delete is then still known to the catalog, and is deleted at a later start (`temp_leftovers`).
        let mut located = Vec::with_capacity(temps.len());
        let mut recorded = 0;
        for (volume, serial, temp) in &temps {
            // Zero rows for a temp that is recorded already: that is the normal case for a leftover a run has seen.
            recorded += tx
                .execute("INSERT OR IGNORE INTO temp_leftovers(volume, path) VALUES (?1, ?2)", params![volume, temp])?;
            located.push(stored_location(rules, *serial, temp)?);
        }
        tracing::debug!(recorded, "temp files left behind are recorded");
        let unlinked = tx.execute("DELETE FROM links WHERE folder_id IN rarray(?1)", [Rc::new(values(&folders))])?;
        tracing::debug!(links = unlinked, "the links of the folders being removed are deleted");
        let rows = tx.execute(DELETE_UNLINKED, [Rc::new(values(&files))])?;
        finish_folders(&tx, rules, location, marker)?;
        tx.commit()?;
        Ok(Some(Discarded { rows: count_u64(rows), temps: located }))
    }

    /// The temp files left behind and not yet deleted (`temp_leftovers`), by volume, then by their places' bytes.
    pub fn temp_leftovers(&self) -> Result<Vec<Location>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT v.serial, t.path FROM temp_leftovers t JOIN volumes v ON v.id = t.volume ORDER BY t.volume, t.path",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
        let mut temps = Vec::new();
        for row in rows {
            let (serial, place) = row?;
            temps.push(stored_location(self.rules, serial, &place)?);
        }
        Ok(temps)
    }

    /// The temp file `temp` is deleted, or was gone: it is no longer left behind.
    pub fn clear_temp_leftover(&self, temp: &Location) -> Result<()> {
        // Zero rows when the temp was not recorded: the case the caller asks about either way.
        let cleared = self.conn.execute(
            "DELETE FROM temp_leftovers WHERE volume = (SELECT id FROM volumes WHERE serial = ?1) AND path = ?2",
            params![identity_to_sql(temp.volume()), self.rules.join(temp.place())],
        )?;
        tracing::debug!(cleared, "a temp file left behind is no longer recorded");
        Ok(())
    }

    /// Gives the free pages of the catalog file back to the file system (step E). Only with incremental auto-vacuum,
    /// which a catalog has once its conversion has run (`vacuum_if_owed`): without it there is nothing to return here.
    /// Each step is a short write of its own, and the file is then truncated by a checkpoint; a checkpoint that a reader
    /// holds off falls back to a passive one.
    pub fn shrink(&self) -> Result<()> {
        let mode: i64 = self.conn.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?;
        if mode != crate::schema::AUTO_VACUUM_INCREMENTAL {
            return Ok(());
        }
        let mut free: i64 = self.conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
        while free > 0 {
            self.conn.execute_batch("PRAGMA incremental_vacuum(4096)")?;
            let now: i64 = self.conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
            if now >= free {
                break;
            }
            free = now;
        }
        // A merge that a reader's pages kept from finishing is left to a PASSIVE checkpoint, not reported.
        match checkpoint_truncate(&self.conn) {
            Err(Error::WalNotMerged { .. }) => self.conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE)")?,
            other => other?,
        }
        Ok(())
    }
}

/// The removal of one marker's folder, steps C and D. Returns `false` when `before_page` stopped the drive. A free
/// function rather than a method of `Catalog`: the method's body would make `core` depend on this module's `Driven`.
fn drive_one(
    catalog: &Catalog,
    path: &Location,
    before_page: &mut dyn FnMut(&[i64]) -> bool,
    driven: &mut Driven,
) -> Result<bool> {
    let rules = catalog.rules;
    // No marker (finished or discarded by another drive): nothing is left to do, which is a drive that ran to its end.
    let Some(marker) = marker_folder(&catalog.conn, rules, path)? else { return Ok(true) };
    // Step C, folder by folder in path-key order (`FolderPages`), resuming after the watermark when a drive stopped. Each
    // folder's links go a page at a time by id (`KeySeek`), with the files they leave with no link; the links kept for a
    // write are read once, as the keyset steps past them. The folder's rows are never listed whole, nor is the root's
    // folder list bound on each page.
    let mut folders = match resume_after(catalog, marker)? {
        Some(key) => FolderPages::after(&catalog.conn, rules, path, FOLDER_PAGE, &key),
        None => FolderPages::new(&catalog.conn, rules, path, FOLDER_PAGE),
    };
    let keys = KeySeek::single("id", Dir::Asc);
    loop {
        let page = folder_page(&mut folders)?;
        if page.is_empty() {
            break;
        }
        for (_, folder) in page {
            let mut last: Option<Vec<Value>> = None;
            loop {
                // A pulse per batch: a removal of many files shows it moves.
                pg_span::tick();
                let rows = {
                    let mut step = pg_span::tally_timer(PAGE);
                    let _named = pg_span::in_statement("removal.page");
                    let rows = keys.next_page(
                        &catalog.conn,
                        "SELECT id FROM links",
                        FOLDER_DELETABLE,
                        &[Value::Integer(folder)],
                        last.as_deref(),
                        SWEEP_BATCH,
                        |r| r.get::<_, i64>(0),
                    )?;
                    step.items(count_u64(rows.len()));
                    rows
                };
                let Some(next) = rows.last().map(|(key, _)| key.clone()) else { break };
                last = Some(next);
                let links: Vec<i64> = rows.into_iter().map(|(_, id)| id).collect();
                // A batch the checks skip is not shown to `before_page`, so it forgets only the thumbnails of files it
                // deletes: those the batch's links leave with none.
                let (skipped, files) = {
                    let mut step = pg_span::tally_timer(BATCH_FILES_STEP);
                    let tx = write_transaction(&catalog.conn)?;
                    let skipped = batch_skipped(&tx, rules, path, marker)?;
                    let files: Vec<i64> = {
                        let _named = pg_span::in_statement("removal.batch_files");
                        tx.prepare_cached(BATCH_FILES)?
                            .query_map([Rc::new(values(&links))], |r| r.get(0))?
                            .collect::<rusqlite::Result<_>>()?
                    };
                    tx.commit()?;
                    step.items(count_u64(files.len()));
                    (skipped, files)
                };
                if skipped {
                    return Ok(true);
                }
                if !before_page(&files) {
                    return Ok(false);
                }
                let mut step = pg_span::tally_timer(DELETE);
                let tx = durable_transaction(&catalog.conn)?;
                if batch_skipped(&tx, rules, path, marker)? {
                    tx.commit()?;
                    return Ok(true);
                }
                let deleted = {
                    let _named = pg_span::in_statement("removal.delete");
                    let unlinked = tx.prepare_cached(DELETE_LINKS)?.execute((Rc::new(values(&links)), folder))?;
                    let files_gone = tx.prepare_cached(DELETE_UNLINKED)?.execute([Rc::new(values(&files))])?;
                    tracing::debug!(links = unlinked, files = files_gone, "a removal batch is deleted");
                    files_gone
                };
                tx.commit()?;
                step.items(count_u64(deleted));
                driven.files += count_u64(deleted);
            }
            // The folder is finished: the watermark moves past it, so a drive that stops here resumes after it.
            let _step = pg_span::tally_timer(WATERMARK);
            let _named = pg_span::in_statement("removal.watermark");
            let moved = catalog
                .conn
                .execute("UPDATE root_removals SET cursor = ?2 WHERE folder_id = ?1", params![marker, folder])?;
            if moved != 1 {
                // The marker is gone (discarded, or finished by another drive): nothing is left to do, as at the start.
                return Ok(true);
            }
        }
    }
    // Every folder has been visited: the next drive starts again from the first, so a file kept for a write that has since
    // finished (in a folder this drive passed) is deleted by it.
    {
        let _step = pg_span::tally_timer(WATERMARK);
        let _named = pg_span::in_statement("removal.watermark");
        let reset = catalog.conn.execute("UPDATE root_removals SET cursor = 0 WHERE folder_id = ?1", [marker])?;
        if reset != 1 {
            // The marker is gone, as above: the finish below would find it so and stop too.
            return Ok(true);
        }
    }
    // Step D: the folders that hold no file, the walks under the folder, and the marker, once nothing is kept.
    let mut step = pg_span::tally_timer(FINISH);
    let tx = durable_transaction(&catalog.conn)?;
    if !marker_present(&tx, Some(marker))? {
        return Ok(true);
    }
    let under = under_params(rules, path);
    let kept: u64 = {
        let _named = pg_span::in_statement("removal.finish.kept");
        tx.query_row(
            concat!("SELECT count(DISTINCT file_id) FROM links WHERE folder_id IN (", under_root!(), ")"),
            params![under.key, under.upper],
            |r| r.get(0),
        )?
    };
    step.items(kept);
    driven.deferred += kept;
    if kept == 0 {
        finish_folders(&tx, rules, path, marker)?;
    } else {
        // Folders that hold no file go even while files are kept.
        delete_empty_folders(&tx, &under)?;
        // The marker was checked above, in this transaction: it is the one row updated.
        let deferred =
            tx.execute("UPDATE root_removals SET deferred = ?2 WHERE folder_id = ?1", params![marker, kept])?;
        if deferred != 1 {
            return Err(rusqlite::Error::StatementChangedRows(deferred).into());
        }
    }
    tx.commit()?;
    Ok(true)
}

/// The next page of a removal's folders, as the step `removal.folder_page`.
fn folder_page(folders: &mut FolderPages<'_>) -> Result<Vec<(Vec<u8>, i64)>> {
    let mut step = pg_span::tally_timer(FOLDER_PAGE_STEP);
    let _named = pg_span::in_statement("removal.folder_page");
    let page = folders.next_page()?;
    step.items(count_u64(page.len()));
    Ok(page)
}

/// The path key of the folder the watermark (`root_removals.cursor`, a folder id) names: the drive resumes after it. `None`
/// when the marker has no watermark (the drive starts at the first folder), or its folder is gone (the drive starts over,
/// which is idempotent).
fn resume_after(catalog: &Catalog, marker: i64) -> Result<Option<Vec<u8>>> {
    let cursor: i64 = catalog
        .conn
        .query_row("SELECT cursor FROM root_removals WHERE folder_id = ?1", [marker], |r| r.get(0))
        .optional()?
        .unwrap_or(0);
    if cursor == 0 {
        return Ok(None);
    }
    Ok(catalog
        .conn
        .query_row("SELECT path_key FROM folders WHERE id = ?1", [cursor], |r| r.get::<_, Vec<u8>>(0))
        .optional()?)
}

/// The ids of the folders at `path` or below it: folders are matched by the rules, not by the bytes of `path`, so under
/// the Windows rules a folder spelled in another case is under the library folder all the same. The range of their
/// `path_key`s, which is the scan below (`folder_ids_under_by_scan`) over every folder.
pub(crate) fn folder_ids_under(conn: &Connection, rules: PathRules, path: &Location) -> Result<Vec<i64>> {
    crate::types::folders_under(conn, rules, path)
}

/// [`folder_ids_under`] by a scan of every folder with `location_under`: the definition the range query must equal, kept
/// for the test that checks it.
#[cfg(test)]
pub(crate) fn folder_ids_under_by_scan(conn: &Connection, rules: PathRules, path: &Location) -> Result<Vec<i64>> {
    let mut stmt =
        conn.prepare_cached("SELECT fo.id, v.serial, fo.path FROM folders fo JOIN volumes v ON v.id = fo.volume")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Vec<u8>>(2)?)))?;
    let mut ids = Vec::new();
    for row in rows {
        let (id, serial, bytes) = row?;
        let folder = stored_location(rules, serial, &bytes)?;
        if rules.location_under(&folder, path) {
            ids.push(id);
        }
    }
    Ok(ids)
}

/// The locations of the removals not finished, on `conn`.
pub(crate) fn marker_locations(conn: &Connection, rules: PathRules) -> Result<Vec<Location>> {
    let rows: Vec<(i64, Vec<u8>)> =
        conn.prepare(MARKERS)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let mut locations = Vec::with_capacity(rows.len());
    for (serial, bytes) in &rows {
        locations.push(stored_location(rules, *serial, bytes)?);
    }
    Ok(locations)
}

/// A removal not finished that overlaps `loc` (equal, inside or containing), if there is one: a library folder can't be
/// added there until the removal is finished (`Catalog::add_root`).
pub(crate) fn overlapping_marker(conn: &Connection, rules: PathRules, loc: &Location) -> Result<Option<Location>> {
    Ok(marker_locations(conn, rules)?.into_iter().find(|m| overlaps(rules, m, loc)))
}

/// Whether two locations overlap by the rules: the same folder, or one inside the other.
fn overlaps(rules: PathRules, a: &Location, b: &Location) -> bool {
    rules.location_under(a, b) || rules.location_under(b, a)
}

/// The library folder that overlaps `loc` (equal, inside or containing), on `conn`.
fn overlapping_root(conn: &Transaction<'_>, rules: PathRules, loc: &Location) -> Result<Option<Location>> {
    Ok(roots_on(conn, rules)?.into_iter().map(|r| r.location).find(|r| overlaps(rules, r, loc)))
}

/// Whether a batch of the removal of `loc` (its marker at `at`) is skipped, with nothing deleted: its marker is gone
/// (finished or discarded by another drive), or a library folder overlaps it, which drops the marker (an older build added
/// the folder meanwhile).
fn batch_skipped(tx: &Transaction<'_>, rules: PathRules, loc: &Location, marker: i64) -> Result<bool> {
    if !marker_present(tx, Some(marker))? {
        return Ok(true);
    }
    if overlapping_root(tx, rules, loc)?.is_some() {
        // The marker was checked above, in this transaction: it is the one row deleted.
        let deleted = tx.execute("DELETE FROM root_removals WHERE folder_id = ?1", [marker])?;
        if deleted != 1 {
            return Err(rusqlite::Error::StatementChangedRows(deleted).into());
        }
        return Ok(true);
    }
    Ok(false)
}

/// Whether the marker of folder `marker` (`None`: the folder has no row, so no marker) is there.
fn marker_present(conn: &Connection, marker: Option<i64>) -> Result<bool> {
    let Some(marker) = marker else { return Ok(false) };
    let count: i64 =
        conn.query_row("SELECT count(*) FROM root_removals WHERE folder_id = ?1", [marker], |r| r.get(0))?;
    Ok(count > 0)
}

/// The walks' rows of `table` (`scans` or `scan_leases`), each with its id and its folder's location, on `tx`.
fn walks(tx: &Transaction<'_>, rules: PathRules, table: &str, filter: &str) -> Result<Vec<(i64, Location)>> {
    let rows: Vec<(i64, i64, Vec<u8>)> = tx
        .prepare(&format!("SELECT w.id, v.serial, w.root FROM {table} w JOIN volumes v ON v.id = w.volume {filter}"))?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::with_capacity(rows.len());
    for (id, serial, place) in rows {
        out.push((id, stored_location(rules, serial, &place)?));
    }
    Ok(out)
}

/// The walks' rows (`scans`), each with its id and the location of its folder, on `tx`.
fn scans(tx: &Transaction<'_>, rules: PathRules) -> Result<Vec<(i64, Location)>> {
    let rows: Vec<(i64, i64, Vec<u8>)> = tx
        .prepare(
            "SELECT s.id, v.serial, f.path FROM scans s JOIN folders f ON f.id = s.folder_id
             JOIN volumes v ON v.id = f.volume",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::with_capacity(rows.len());
    for (id, serial, place) in rows {
        out.push((id, stored_location(rules, serial, &place)?));
    }
    Ok(out)
}

/// Deletes the leases of the walks under `loc`, as `begin_scan` matches them (by the rules).
fn release_leases(tx: &Transaction<'_>, rules: PathRules, loc: &Location) -> Result<()> {
    for (id, walked) in walks(tx, rules, "scan_leases", "WHERE w.kind = 'scan'")? {
        if rules.location_under(&walked, loc) {
            // The lease the walk's listing above found is the one deleted.
            let deleted = tx.execute("DELETE FROM scan_leases WHERE id = ?1", [id])?;
            if deleted != 1 {
                return Err(rusqlite::Error::StatementChangedRows(deleted).into());
            }
        }
    }
    Ok(())
}

/// Step D's end: the walks, the failures and the parked folders under `loc` go, the folders under it with nothing in them
/// go, then the marker, and the marker's folder with the rows above it that nothing names any more (`tree::prune_chain`).
fn finish_folders(tx: &Transaction<'_>, rules: PathRules, loc: &Location, marker: i64) -> Result<()> {
    let under = under_params(rules, loc);
    for (id, walked) in scans(tx, rules)? {
        if rules.location_under(&walked, loc) {
            // The scan the listing above found is the one deleted.
            let deleted = tx.execute("DELETE FROM scans WHERE id = ?1", [id])?;
            if deleted != 1 {
                return Err(rusqlite::Error::StatementChangedRows(deleted).into());
            }
        }
    }
    // The ledger's failures and the parked folders under `loc` name folders that the removal is taking: the folder rows
    // below can go only once they are gone.
    for table in ["folder_failures", "write_parked_folders"] {
        // Zero rows when no failure or parked write is under the removal: a normal outcome.
        let gone = tx.execute(
            &format!(
                "DELETE FROM {table} WHERE folder_id IN (SELECT id FROM folders WHERE path_key >= ?1 AND (?2 IS NULL OR path_key < ?2))"
            ),
            params![under.key, under.upper],
        )?;
        tracing::debug!(table, gone, "the removal's folders lose their rows in this table");
    }
    delete_empty_folders(tx, &under)?;
    // Both callers checked the marker in this transaction: it is the one row deleted.
    let deleted = tx.execute("DELETE FROM root_removals WHERE folder_id = ?1", [marker])?;
    if deleted != 1 {
        return Err(rusqlite::Error::StatementChangedRows(deleted).into());
    }
    let pruned = crate::tree::prune_chain(tx, marker)?;
    tracing::debug!(pruned, "the rows above the removed folder that nothing names are deleted");
    Ok(())
}

/// The folders in `under` (the subtree's key range, bound, not listed) that nothing names are deleted, leaf first: a folder
/// goes once its children have gone (`tree::UNNAMED`), so a pass deletes the leaves, and the next pass the rows above
/// them, until a pass deletes none. The merged folders that no folder is in any more go after them. Nothing the root holds
/// is read into RAM: each pass reads the subtree's rows through the key range.
fn delete_empty_folders(tx: &Transaction<'_>, under: &Subtree) -> Result<()> {
    let delete = format!(
        "DELETE FROM folders WHERE path_key >= ?1 AND (?2 IS NULL OR path_key < ?2) AND {}",
        crate::tree::UNNAMED
    );
    while tx.execute(&delete, params![under.key, under.upper])? > 0 {}
    tx.execute_batch("DELETE FROM mfolders WHERE NOT EXISTS (SELECT 1 FROM folders WHERE mid = mfolders.id);")?;
    Ok(())
}

/// The ids as the `rarray` parameter takes them.
fn values(ids: &[i64]) -> Vec<Value> {
    ids.iter().copied().map(Value::Integer).collect()
}

/// The lanes a removal of `path` parks: the volumes of its present files. `all` is set when a present file has no volume,
/// and when no file is present to tell the volumes by (the lanes that read the folder can't be told apart then).
fn volumes_under(conn: &Connection, rules: PathRules, path: &Location) -> Result<Volumes> {
    let under = under_params(rules, path);
    // The serial of each volume a present file is on, each once (none for a file with no identity): as many as there are
    // volumes, not as many as there are files.
    let mut stmt = conn.prepare(concat!(
        "SELECT DISTINCT v.serial FROM links l JOIN files f ON f.id = l.file_id LEFT JOIN volumes v ON v.id = f.volume
         WHERE l.missing = 0 AND l.folder_id IN (",
        under_root!(),
        ")"
    ))?;
    let serials: Vec<Option<i64>> =
        stmt.query_map(params![under.key, under.upper], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    // A file with no volume makes the answer `all`. A volume id is stored as the SQL integer of its bits (`work.rs`,
    // `volumes_of`).
    let mut out =
        Volumes { volumes: Default::default(), all: serials.is_empty() || serials.iter().any(Option::is_none) };
    out.volumes.extend(serials.into_iter().flatten().map(i64::cast_unsigned));
    Ok(out)
}

#[cfg(test)]
mod tests {

    use pg_model::ids::FolderId;

    use super::*;
    use crate::browse::fixtures::{spelled, under_both_rules};
    use crate::fixture::{self, File};
    use crate::test_support::{p, rooted};

    fn library(rules: PathRules) -> Catalog {
        let c = rooted(rules);
        crate::fixture::state::add_folder(&c, 1, &spelled(rules, r"D:\r")).unwrap();
        crate::fixture::state::add_folder(&c, 2, &spelled(rules, r"D:\r\sub")).unwrap();
        fixture::insert(
            &c,
            &[
                File::new(FileId::new(1), FolderId::new(1), "a.jpg", 10, 100),
                File::new(FileId::new(2), FolderId::new(2), "b.jpg", 10, 100),
            ],
        )
        .unwrap();
        assert_eq!(c.conn.execute("INSERT INTO ratings(file_id, rating, updated) VALUES (1, 3, 0)", []).unwrap(), 1);
        assert_eq!(c.conn.execute("INSERT INTO verdicts(file_id, verdict, updated) VALUES (1, 1, 0)", []).unwrap(), 1);
        assert_eq!(c.conn.execute("INSERT INTO fixes(file_id, marked) VALUES (2, 0)", []).unwrap(), 1);
        c
    }

    fn rows(c: &Catalog, table: &str) -> i64 {
        c.conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
    }

    fn begin(c: &Catalog, rules: PathRules) {
        let root = c.root_id(&p(rules, r"D:\r")).unwrap().unwrap();
        assert!(matches!(c.begin_removal(root, &p(rules, r"D:\r")).unwrap(), Begun::Started { .. }));
    }

    /// The whole of a removal: its files, their children (the rating goes with its file), its folders and its marker.
    fn a_removed_folder_is_deleted_with_its_children(rules: PathRules) {
        let c = library(rules);
        begin(&c, rules);
        assert_eq!(c.hide_pages(&p(rules, r"D:\r")).unwrap(), 2);
        let driven = c.drive_removals(&mut |_| true).unwrap();
        assert_eq!(driven.files, 2);
        assert_eq!(driven.deferred, 0);
        assert_eq!(
            (rows(&c, "files"), rows(&c, "ratings"), rows(&c, "verdicts"), rows(&c, "fixes"), rows(&c, "folders")),
            (0, 0, 0, 0, 0)
        );
        assert!(c.removal_markers().unwrap().is_empty());
        assert!(c.root_id(&p(rules, r"D:\r")).unwrap().is_none());
    }

    under_both_rules!(
        a_removed_folder_is_deleted_with_its_children,
        a_removed_folder_is_deleted_with_its_children_windows,
        a_removed_folder_is_deleted_with_its_children_posix
    );

    /// The lanes a removal parks: the volumes of its folder's present files, as `begin_removal` returns them, and every lane
    /// once no file of the folder is present (section 1, D2).
    fn a_removal_names_the_volumes_of_its_present_files(rules: PathRules) {
        let c = library(rules);
        let folder = p(rules, r"D:\r");
        let root = c.root_id(&folder).unwrap().unwrap();
        match c.begin_removal(root, &folder).unwrap() {
            Begun::Started { volumes, .. } => {
                assert_eq!(volumes, Volumes { volumes: std::iter::once(1).collect(), all: false });
            }
            other => panic!("the removal did not start: {other:?}"),
        }
        assert_eq!(c.removal_volumes(&folder).unwrap(), Volumes { volumes: std::iter::once(1).collect(), all: false });
        assert_eq!(c.hide_pages(&folder).unwrap(), 2);
        assert!(c.removal_volumes(&folder).unwrap().all, "no present file: every lane is parked");
    }

    under_both_rules!(
        a_removal_names_the_volumes_of_its_present_files,
        a_removal_names_the_volumes_of_its_present_files_windows,
        a_removal_names_the_volumes_of_its_present_files_posix
    );

    /// A removal an older build left: the library folder went, its files stayed hidden and no marker was kept. Adopting
    /// makes one marker, for the folder (which covers its sub-folder), and the removal then deletes the rows; a second
    /// adoption finds nothing.
    fn an_older_removal_is_adopted_and_finished(rules: PathRules) {
        let c = library(rules);
        assert_eq!(c.conn.execute("DELETE FROM roots", []).unwrap(), 1, "the fixture's one root");
        assert_eq!(c.conn.execute("UPDATE links SET missing = 1", []).unwrap(), 2);
        assert_eq!(c.adopt_hidden_folders().unwrap(), 1, "the folder's marker covers its sub-folder too");
        assert_eq!(c.removal_markers().unwrap().len(), 1);
        let driven = c.drive_removals(&mut |_| true).unwrap();
        assert_eq!(driven.files, 2);
        assert_eq!((rows(&c, "files"), rows(&c, "folders")), (0, 0));
        assert!(c.removal_markers().unwrap().is_empty());
        assert_eq!(c.adopt_hidden_folders().unwrap(), 0);
    }

    /// D-7: the candidates are streamed in key order, and a candidate is covered by the last marker made: two hidden trees
    /// apart get a marker each, and neither's sub-folders get one of their own.
    fn two_older_removals_are_adopted_apart(rules: PathRules) {
        let c = library(rules);
        crate::fixture::state::add_folder(&c, 3, &spelled(rules, r"D:\x")).unwrap();
        fixture::insert(&c, &[File::new(FileId::new(3), FolderId::new(3), "c.jpg", 10, 100)]).unwrap();
        assert_eq!(c.conn.execute("DELETE FROM roots", []).unwrap(), 1, "the fixture's one root");
        assert_eq!(c.conn.execute("UPDATE links SET missing = 1", []).unwrap(), 3);
        assert_eq!(c.adopt_hidden_folders().unwrap(), 2, "D:\\r (with its sub-folder) and D:\\x");
        let mut adopted: Vec<Location> = c.removal_markers().unwrap().into_iter().map(|m| m.location).collect();
        adopted.sort_by_key(|l| rules.location_key(l));
        assert_eq!(adopted, vec![p(rules, r"D:\r"), p(rules, r"D:\x")]);
        assert_eq!(c.adopt_hidden_folders().unwrap(), 0, "the markers cover every hidden folder now");
    }

    under_both_rules!(
        two_older_removals_are_adopted_apart,
        two_older_removals_are_adopted_apart_windows,
        two_older_removals_are_adopted_apart_posix
    );

    /// A hidden file under a library folder is the scan's (a file gone from disk), not a removal's: nothing is adopted.
    fn a_hidden_file_a_library_folder_covers_is_not_adopted(rules: PathRules) {
        let c = library(rules);
        assert_eq!(c.conn.execute("UPDATE links SET missing = 1 WHERE file_id = 1", []).unwrap(), 1);
        assert_eq!(c.adopt_hidden_folders().unwrap(), 0);
        assert!(c.removal_markers().unwrap().is_empty());
        assert_eq!(rows(&c, "files"), 2);
    }

    under_both_rules!(
        an_older_removal_is_adopted_and_finished,
        an_older_removal_is_adopted_and_finished_windows,
        an_older_removal_is_adopted_and_finished_posix
    );

    under_both_rules!(
        a_hidden_file_a_library_folder_covers_is_not_adopted,
        a_hidden_file_a_library_folder_covers_is_not_adopted_windows,
        a_hidden_file_a_library_folder_covers_is_not_adopted_posix
    );

    /// A removal begun but not yet hidden (the process ended between the two) keeps its rows: they are hidden, and then
    /// deleted, by the next run of the removal.
    fn a_removal_begun_and_not_hidden_keeps_its_rows_until_the_next_run(rules: PathRules) {
        let c = library(rules);
        begin(&c, rules);
        assert_eq!(rows(&c, "files"), 2, "nothing is deleted before the rows are hidden");
        assert_eq!(c.removal_markers().unwrap().len(), 1);
        assert_eq!(c.hide_pages(&p(rules, r"D:\r")).unwrap(), 2);
        assert_eq!(c.drive_removals(&mut |_| true).unwrap().files, 2);
        assert_eq!(rows(&c, "files"), 0);
    }

    under_both_rules!(
        a_removal_begun_and_not_hidden_keeps_its_rows_until_the_next_run,
        a_removal_begun_and_not_hidden_keeps_its_rows_until_the_next_run_windows,
        a_removal_begun_and_not_hidden_keeps_its_rows_until_the_next_run_posix
    );

    /// A refused start changes nothing: a folder that is not the one the caller showed keeps its files visible, and the
    /// rows, the roots and the markers stay as they were.
    fn a_refused_start_hides_nothing(rules: PathRules) {
        let c = library(rules);
        let root = c.root_id(&p(rules, r"D:\r")).unwrap().unwrap();
        assert!(matches!(c.begin_removal(root, &p(rules, r"D:\other")).unwrap(), Begun::Changed));
        let visible: i64 = c.conn.query_row("SELECT count(*) FROM files WHERE missing = 0", [], |r| r.get(0)).unwrap();
        assert_eq!(visible, 2);
        assert!(c.removal_markers().unwrap().is_empty());
        assert!(c.root_id(&p(rules, r"D:\r")).unwrap().is_some());
    }

    under_both_rules!(
        a_refused_start_hides_nothing,
        a_refused_start_hides_nothing_windows,
        a_refused_start_hides_nothing_posix
    );

    /// While a removal is pending its folder can't be added again (the rows would be the removed ones, still going).
    fn add_is_refused_over_a_pending_removal(rules: PathRules) {
        let c = library(rules);
        begin(&c, rules);
        for folder in [r"D:\r", r"D:\r\sub"] {
            let refused = c.add_root(&p(rules, folder));
            assert!(matches!(refused, Err(Error::RemovalPending { .. })), "{folder}: {refused:?}");
        }
    }

    under_both_rules!(
        add_is_refused_over_a_pending_removal,
        add_is_refused_over_a_pending_removal_windows,
        add_is_refused_over_a_pending_removal_posix
    );

    /// A file with a change still to write keeps its row and its folder (the change's temp is the only copy); the other
    /// rows go. Discarding the removal gives the row up and returns its temp for the caller to unlink.
    fn a_deferred_row_is_kept_until_discarded_and_its_temp_is_returned(rules: PathRules) {
        let c = library(rules);
        queue_with_temp(&c, rules);
        begin(&c, rules);
        assert_eq!(c.hide_pages(&p(rules, r"D:\r")).unwrap(), 2);
        let driven = c.drive_removals(&mut |_| true).unwrap();
        assert_eq!((driven.files, driven.deferred), (1, 1));
        assert_eq!(rows(&c, "files"), 1, "the deferred row stays");
        assert_eq!(c.removal_markers().unwrap().len(), 1, "and so does its marker");

        let discarded = c.discard_removal(&p(rules, r"D:\r")).unwrap().expect("a removal is pending");
        assert_eq!(discarded.rows, 1);
        assert_eq!(discarded.temps, [p(rules, r"D:\r\.a.jpg.rating.pg-write")]);
        assert_eq!((rows(&c, "files"), rows(&c, "folders")), (0, 0));
        assert!(c.removal_markers().unwrap().is_empty());
        assert!(c.discard_removal(&p(rules, r"D:\r")).unwrap().is_none(), "nothing is left to discard");
    }

    under_both_rules!(
        a_deferred_row_is_kept_until_discarded_and_its_temp_is_returned,
        a_deferred_row_is_kept_until_discarded_and_its_temp_is_returned_windows,
        a_deferred_row_is_kept_until_discarded_and_its_temp_is_returned_posix
    );

    /// File 1's rating queued with a recorded temp at `D:\r\.a.jpg.rating.pg-write` (its volume and place, as the writer
    /// records it).
    fn queue_with_temp(c: &Catalog, rules: PathRules) {
        let temp = p(rules, r"D:\r\.a.jpg.rating.pg-write");
        let volume = crate::types::volume_id(&c.conn, temp.volume()).unwrap();
        let inserted = c
            .conn
            .execute(
                "INSERT INTO file_writes(file_id, kind, value, queued, temp_volume, temp, temp_value) \
                 VALUES (1, 'rating', 3, 0, ?2, ?1, 3)",
                params![rules.join(temp.place()), volume],
            )
            .unwrap();
        assert_eq!(inserted, 1);
    }

    /// A removal's run, from the start: hide, then drive. A run after a stop or a crash is this again.
    fn resume(c: &Catalog, rules: PathRules) -> Driven {
        assert!(c.hide_pages(&p(rules, r"D:\r")).is_ok(), "the hide runs");
        c.drive_removals(&mut |_| true).unwrap()
    }

    /// A crash after the start, before anything is hidden: the start is kept, the rows are still visible, and the next run
    /// finishes the removal.
    fn a_removal_left_after_its_start_is_finished_by_the_next_run(rules: PathRules) {
        let c = library(rules);
        begin(&c, rules);
        assert_eq!((rows(&c, "files"), c.removal_markers().unwrap().len()), (2, 1));
        let driven = resume(&c, rules);
        assert_eq!((driven.files, driven.deferred, driven.stopped), (2, 0, false));
        assert_eq!(
            (rows(&c, "files"), rows(&c, "ratings"), rows(&c, "verdicts"), rows(&c, "fixes"), rows(&c, "folders")),
            (0, 0, 0, 0, 0)
        );
        assert!(c.removal_markers().unwrap().is_empty());
    }

    under_both_rules!(
        a_removal_left_after_its_start_is_finished_by_the_next_run,
        a_removal_left_after_its_start_is_finished_by_the_next_run_windows,
        a_removal_left_after_its_start_is_finished_by_the_next_run_posix
    );

    /// A crash part way through hiding: one file already hidden, the rest not. The next run hides the rest and deletes
    /// them all, and a hide that is done again changes nothing.
    fn a_removal_left_part_hidden_is_finished_by_the_next_run(rules: PathRules) {
        let c = library(rules);
        begin(&c, rules);
        fixture::state::mark_missing(&c, FileId::new(1)).unwrap();
        assert_eq!(c.hide_pages(&p(rules, r"D:\r")).unwrap(), 1, "only the file not hidden yet");
        assert_eq!(c.hide_pages(&p(rules, r"D:\r")).unwrap(), 0, "a hide that is done changes nothing");
        let driven = c.drive_removals(&mut |_| true).unwrap();
        assert_eq!(driven.files, 2);
        assert_eq!((rows(&c, "files"), rows(&c, "folders")), (0, 0));
        assert!(c.removal_markers().unwrap().is_empty());
    }

    under_both_rules!(
        a_removal_left_part_hidden_is_finished_by_the_next_run,
        a_removal_left_part_hidden_is_finished_by_the_next_run_windows,
        a_removal_left_part_hidden_is_finished_by_the_next_run_posix
    );

    /// A stop before the first batch is deleted (the thumbnails of the batch were forgotten, its rows not): nothing is
    /// deleted, the marker stays, and the next run deletes it all.
    fn a_removal_stopped_before_its_batch_keeps_its_rows_for_the_next_run(rules: PathRules) {
        let c = library(rules);
        begin(&c, rules);
        assert_eq!(c.hide_pages(&p(rules, r"D:\r")).unwrap(), 2);
        let mut batches = Vec::new();
        let stopped = c
            .drive_removals(&mut |ids| {
                batches.push(ids.len());
                false
            })
            .unwrap();
        assert_eq!((stopped.files, stopped.stopped), (0, true));
        // A batch is one folder's files (`drive_one` goes folder by folder), so the first folder's one file is the batch.
        assert_eq!(batches, [1]);
        assert_eq!((rows(&c, "files"), c.removal_markers().unwrap().len()), (2, 1));
        assert_eq!(resume(&c, rules).files, 2);
        assert_eq!(rows(&c, "files"), 0);
    }

    under_both_rules!(
        a_removal_stopped_before_its_batch_keeps_its_rows_for_the_next_run,
        a_removal_stopped_before_its_batch_keeps_its_rows_for_the_next_run_windows,
        a_removal_stopped_before_its_batch_keeps_its_rows_for_the_next_run_posix
    );

    /// A stop between two batches: the first batch is deleted, the rest is kept, and the next run deletes the rest.
    fn a_removal_stopped_between_batches_keeps_the_rest_for_the_next_run(rules: PathRules) {
        let c = library(rules);
        let bulk = i64::try_from(SWEEP_BATCH).unwrap() + 5;
        crate::fixture::raw::bulk_files(&c, 100, 100 + bulk, "1", "CAST('bulk' || i || '.jpg' AS BLOB)", 1);
        let total = rows(&c, "files");
        begin(&c, rules);
        let hidden = c.hide_pages(&p(rules, r"D:\r")).unwrap();
        assert_eq!(hidden, u64::try_from(total).unwrap(), "every file of the folder is hidden");
        let mut batches = 0;
        let stopped = c
            .drive_removals(&mut |ids| {
                batches += 1;
                if batches == 1 {
                    assert_eq!(ids.len(), SWEEP_BATCH, "a full batch first");
                }
                batches == 1
            })
            .unwrap();
        assert!(stopped.stopped);
        assert_eq!(stopped.files, u64::try_from(SWEEP_BATCH).unwrap());
        assert_eq!(rows(&c, "files"), total - i64::try_from(SWEEP_BATCH).unwrap());
        assert_eq!(c.removal_markers().unwrap().len(), 1);
        let rest = resume(&c, rules);
        assert_eq!(rest.files, u64::try_from(total).unwrap() - u64::try_from(SWEEP_BATCH).unwrap());
        assert_eq!((rows(&c, "files"), rows(&c, "folders")), (0, 0));
    }

    under_both_rules!(
        a_removal_stopped_between_batches_keeps_the_rest_for_the_next_run,
        a_removal_stopped_between_batches_keeps_the_rest_for_the_next_run_windows,
        a_removal_stopped_between_batches_keeps_the_rest_for_the_next_run_posix
    );

    /// Folders whose names start with the removed folder's name (`r2`, `r_x`, `r%`) are not its subtree: a removal takes
    /// the folder and what is under it, by path, and nothing else.
    fn a_sibling_named_folder_is_not_removed(rules: PathRules) {
        let c = library(rules);
        crate::fixture::state::add_folder(&c, 3, &spelled(rules, r"D:\r2")).unwrap();
        crate::fixture::state::add_folder(&c, 4, &spelled(rules, r"D:\r_x")).unwrap();
        crate::fixture::state::add_folder(&c, 5, &spelled(rules, r"D:\r%")).unwrap();
        fixture::insert(
            &c,
            &[
                File::new(FileId::new(3), FolderId::new(3), "c.jpg", 10, 100),
                File::new(FileId::new(4), FolderId::new(4), "d.jpg", 10, 100),
                File::new(FileId::new(5), FolderId::new(5), "e.jpg", 10, 100),
            ],
        )
        .unwrap();
        begin(&c, rules);
        let driven = resume(&c, rules);
        assert_eq!(driven.files, 2, "the library folder's own files, not its siblings'");
        // The removed folder and what is under it are gone; the volume's root stays, the siblings' ancestor.
        assert_eq!((rows(&c, "files"), rows(&c, "folders")), (3, 4));
        let hidden: i64 = c.conn.query_row("SELECT count(*) FROM files WHERE missing = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(hidden, 0, "the siblings' files stay visible");
    }

    under_both_rules!(
        a_sibling_named_folder_is_not_removed,
        a_sibling_named_folder_is_not_removed_windows,
        a_sibling_named_folder_is_not_removed_posix
    );

    /// A folder spelled in another case is the library folder's subtree under the Windows rules, where the case of a path
    /// does not matter, and another folder under the POSIX rules.
    fn a_folder_spelled_in_another_case_is_removed_only_by_the_windows_rules(rules: PathRules) {
        let c = library(rules);
        crate::fixture::state::add_folder(&c, 3, &spelled(rules, r"d:\R\Case")).unwrap();
        fixture::insert(&c, &[File::new(FileId::new(3), FolderId::new(3), "c.jpg", 10, 100)]).unwrap();
        begin(&c, rules);
        let driven = resume(&c, rules);
        match rules {
            PathRules::Windows => {
                assert_eq!(driven.files, 3);
                assert_eq!(rows(&c, "files"), 0);
            }
            PathRules::Posix => {
                assert_eq!(driven.files, 2);
                assert_eq!(rows(&c, "files"), 1, "another folder under the POSIX rules: kept");
            }
        }
    }

    under_both_rules!(
        a_folder_spelled_in_another_case_is_removed_only_by_the_windows_rules,
        a_folder_spelled_in_another_case_is_removed_only_by_the_windows_rules_windows,
        a_folder_spelled_in_another_case_is_removed_only_by_the_windows_rules_posix
    );

    /// A deferred row (a write still recorded for it) goes at a later run once that write is resolved: the writer drops or
    /// finishes the record, and the next drive then deletes the row and its folder.
    fn a_deferred_row_goes_at_a_later_run_once_its_write_is_resolved(rules: PathRules) {
        let c = library(rules);
        queue_with_temp(&c, rules);
        begin(&c, rules);
        let deferred = resume(&c, rules);
        assert_eq!((deferred.files, deferred.deferred), (1, 1));
        assert_eq!(c.removal_markers().unwrap()[0].deferred, 1, "the marker says what it keeps");

        assert_eq!(c.conn.execute("DELETE FROM file_writes WHERE file_id = 1", []).unwrap(), 1);
        let driven = resume(&c, rules);
        assert_eq!((driven.files, driven.deferred), (1, 0));
        assert_eq!((rows(&c, "files"), rows(&c, "folders")), (0, 0));
        assert!(c.removal_markers().unwrap().is_empty());
    }

    under_both_rules!(
        a_deferred_row_goes_at_a_later_run_once_its_write_is_resolved,
        a_deferred_row_goes_at_a_later_run_once_its_write_is_resolved_windows,
        a_deferred_row_goes_at_a_later_run_once_its_write_is_resolved_posix
    );

    /// The delete job drives the removals it is given and no other: the other marker and its rows stay for its own drive,
    /// whose hide may be running (`drive_removals_of`).
    fn a_drive_of_some_removals_leaves_the_others(rules: PathRules) {
        let c = library(rules);
        // A second root, `D:\x`, with its own folder and file: its removal is the one the other drive must not touch.
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        crate::fixture::state::add_folder(&c, 3, &spelled(rules, r"D:\x")).unwrap();
        fixture::insert(&c, &[File::new(FileId::new(3), FolderId::new(3), "c.jpg", 10, 100)]).unwrap();
        let (r, x) = (p(rules, r"D:\r"), p(rules, r"D:\x"));
        for folder in [&r, &x] {
            let root = c.root_id(folder).unwrap().unwrap();
            assert!(matches!(c.begin_removal(root, folder).unwrap(), Begun::Started { .. }));
        }
        assert_eq!(c.hide_pages(&r).unwrap(), 2);
        assert_eq!(c.hide_pages(&x).unwrap(), 1);
        assert_eq!(c.removal_files_of(std::slice::from_ref(&x)).unwrap(), 1);
        // D-7: the removals' subtrees are ranges of one statement, no folder ids read; each file is counted once.
        assert_eq!(c.removal_files_of(&[r.clone(), x.clone()]).unwrap(), 3);
        assert_eq!(
            c.removal_files_of(&[x.clone(), x.clone()]).unwrap(),
            1,
            "a removal named twice counts its files once"
        );
        assert_eq!(c.removal_files_of(&[]).unwrap(), 0);
        let driven = c.drive_removals_of(std::slice::from_ref(&x), &mut |_| true).unwrap();
        assert_eq!(driven.files, 1);
        assert_eq!(rows(&c, "files"), 2, "the other removal's files are not deleted");
        let left: Vec<Location> = c.removal_markers().unwrap().into_iter().map(|m| m.location).collect();
        assert_eq!(left, std::slice::from_ref(&r), "only x's marker went");
        assert_eq!(c.drive_removals(&mut |_| true).unwrap().files, 2);
        assert_eq!((rows(&c, "files"), c.removal_markers().unwrap().len()), (0, 0));
    }

    under_both_rules!(
        a_drive_of_some_removals_leaves_the_others,
        a_drive_of_some_removals_leaves_the_others_windows,
        a_drive_of_some_removals_leaves_the_others_posix
    );

    /// The folders under a path are the range over their `path_key`s, and that is the scan with `is_under` over every
    /// folder: folders in mixed case, one the prefix of another, a name that extends another's, and a Unicode case pair.
    fn the_folders_under_a_path_are_the_same_by_the_range_and_by_the_scan(rules: PathRules) {
        let c = rooted(rules);
        let folders = [r"D:\r", r"D:\R\Sub", r"D:\r\sub\deep", r"D:\rr", r"D:\r-x", r"D:\ρ\X", r"D:\Ρ\x\y"];
        for (i, text) in folders.iter().enumerate() {
            crate::fixture::state::add_folder(&c, i64::try_from(i).unwrap() + 1, &spelled(rules, text)).unwrap();
        }
        for text in [r"D:\r", r"D:\R", r"D:\r\sub", r"D:\ρ", r"D:\rr", r"D:\r-", r"D:\Ρ\x", r"D:\"] {
            let root = p(rules, text);
            let mut by_range = folder_ids_under(&c.conn, rules, &root).unwrap();
            let mut by_scan = folder_ids_under_by_scan(&c.conn, rules, &root).unwrap();
            by_range.sort_unstable();
            by_scan.sort_unstable();
            assert_eq!(by_range, by_scan, "under {text}");
        }
    }

    under_both_rules!(
        the_folders_under_a_path_are_the_same_by_the_range_and_by_the_scan,
        the_folders_under_a_path_are_the_same_by_the_range_and_by_the_scan_windows,
        the_folders_under_a_path_are_the_same_by_the_range_and_by_the_scan_posix
    );

    /// A removal of a folder of 25 000 files deletes them a page at a time, and the holds of its writes are the pages' (two a
    /// page: the check and the delete). The marker and the folder are gone at the end.
    #[test]
    fn a_removal_of_25000_files_in_one_folder_is_paged() {
        const FILES: i64 = 25_000;
        let rules = PathRules::Posix;
        let c = rooted(rules);
        crate::fixture::state::add_folder(&c, 1, &spelled(rules, r"D:\r")).unwrap();
        // Volume 1 (serial 1): the POSIX test root's, which the library folder interned first.
        c.conn.execute_batch("INSERT OR IGNORE INTO volumes(id, serial) VALUES (1, 1);").unwrap();
        crate::fixture::raw::bulk_files(&c, 1, FILES, "1", "CAST(i || '.jpg' AS BLOB)", 1);
        begin(&c, rules);
        assert_eq!(c.hide_pages(&p(rules, r"D:\r")).unwrap(), 25_000);
        let holds = crate::fixture::WriteHolds::watch();
        let mut largest = 0;
        let driven = c
            .drive_removals(&mut |ids: &[i64]| {
                largest = largest.max(ids.len());
                true
            })
            .unwrap();
        let held = holds.take();
        assert!(largest <= SWEEP_BATCH, "a page is at most one batch: {largest}");
        assert_eq!((driven.files, driven.deferred), (25_000, 0));
        assert!(held.len() >= 50, "two transactions a page: {} holds", held.len());
        assert_eq!((rows(&c, "files"), rows(&c, "folders")), (0, 0));
        assert!(c.removal_markers().unwrap().is_empty());
    }

    /// A file with a recorded write is kept by a drive, which counts it and leaves the marker; the watermark is back at zero
    /// for the next drive, which takes the file once its write has gone.
    #[test]
    fn a_file_with_a_recorded_write_is_kept_and_the_next_drive_takes_it() {
        let rules = PathRules::Posix;
        let c = library(rules);
        let mounts = crate::fixture::test_mounts(rules);
        crate::fixture::state::queue_finished_copy(
            &c,
            FileId::new(1),
            "rating",
            3,
            &p(rules, r"D:\r\a.jpg.tmp"),
            &mounts,
        )
        .unwrap();
        begin(&c, rules);
        assert_eq!(c.hide_pages(&p(rules, r"D:\r")).unwrap(), 2);
        let driven = c.drive_removals(&mut |_| true).unwrap();
        assert_eq!((driven.files, driven.deferred), (1, 1), "b.jpg goes; a.jpg waits for its write");
        assert_eq!(c.removal_markers().unwrap(), [Marker { location: p(rules, r"D:\r"), deferred: 1 }]);
        let cursor: i64 = c.conn.query_row("SELECT cursor FROM root_removals", [], |r| r.get(0)).unwrap();
        assert_eq!(cursor, 0, "a drive that visited every folder leaves the watermark at zero");
        assert_eq!(c.conn.execute("DELETE FROM file_writes", []).unwrap(), 1);
        let driven = c.drive_removals(&mut |_| true).unwrap();
        assert_eq!((driven.files, driven.deferred), (1, 0));
        assert!(c.removal_markers().unwrap().is_empty());
        assert_eq!(rows(&c, "files"), 0);
    }

    /// A drive stopped between two folders resumes after the folder it finished last: the watermark names it, and the next
    /// drive begins with the folder after it.
    #[test]
    fn a_stopped_drive_resumes_after_the_folder_it_finished() {
        let rules = PathRules::Posix;
        let c = library(rules);
        begin(&c, rules);
        assert_eq!(c.hide_pages(&p(rules, r"D:\r")).unwrap(), 2);
        // The folders in path-key order: D:\r (id 1), then D:\r\sub (id 2). The drive stops at the second folder's page.
        let mut calls = 0;
        let driven = c
            .drive_removals(&mut |_| {
                calls += 1;
                calls < 2
            })
            .unwrap();
        assert!(driven.stopped);
        assert_eq!(driven.files, 1, "a.jpg, in the first folder");
        let cursor: i64 = c.conn.query_row("SELECT cursor FROM root_removals", [], |r| r.get(0)).unwrap();
        assert_eq!(cursor, 1, "the watermark is the folder finished last");
        let mut listed = Vec::new();
        let driven = c
            .drive_removals(&mut |ids: &[i64]| {
                listed.extend_from_slice(ids);
                true
            })
            .unwrap();
        assert_eq!(listed, [2], "the next drive begins with the folder after the watermark");
        assert_eq!(driven.files, 1);
        assert!(c.removal_markers().unwrap().is_empty());
    }

    /// `delete_empty_folders` deletes the folders under a path that nothing names, leaf first, and keeps a folder that a root
    /// names, with the folder above it that holds that root.
    #[test]
    fn delete_empty_folders_goes_leaf_first_and_keeps_a_folder_a_root_names() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let mut c = rooted(rules);
            let under = p(rules, &spelled(rules, r"D:\r\a"));
            assert!(crate::tree::ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\a\b\c"))).is_ok());
            assert!(crate::tree::ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\a\x"))).is_ok());
            let named =
                crate::tree::ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\a\kept"))).unwrap().0;
            assert_eq!(c.conn.execute("INSERT INTO roots(folder_id, added) VALUES (?1, 0)", [named]).unwrap(), 1);
            let tx = c.conn.transaction().unwrap();
            delete_empty_folders(&tx, &crate::types::under_params(rules, &under)).unwrap();
            tx.commit().unwrap();
            let gone =
                |text: &str| crate::tree::row_of(&c.conn, rules, &p(rules, &spelled(rules, text))).unwrap().is_none();
            assert!(
                gone(r"D:\r\a\b\c") && gone(r"D:\r\a\b") && gone(r"D:\r\a\x"),
                "the unnamed folders under the path go"
            );
            assert!(!gone(r"D:\r\a") && !gone(r"D:\r\a\kept"), "the root's folder and the folder above it stay");
        }
    }
}
