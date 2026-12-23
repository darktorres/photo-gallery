//! The library folders (`roots`) and their scans: which folders the library holds, a walk's start (with its lease) and
//! end, the files a finished walk didn't see, and the folder ledger's rows a walk records or sweeps. Methods of
//! `Catalog`.
//!
//! ### The folder ledger
//!
//! The folders a walk couldn't read are the `folder_failures` table: one row per folder, by its path key (`UNIQUE(path_key)`,
//! as `folders.path_key`, so a folder's spelling in another case is the same row), tied to the library folder that holds it (a foreign key: removing the library folder, or `add_root`
//! replacing the folders inside a new one, removes its rows), with the reason (`unreadable`, `mount-refused`, `refused`),
//! the error, the `scans` row of the walk that last saw it (`walk`), a serial and when it was first seen. It is the inbox's
//! `scan-folders-failed` entry, acknowledged as `scan-folders` in `ledger_ack` with the same rules; its detail lists the
//! folders grouped by library folder, with the reason and the error, Copy includes them, and Reveal opens a folder's parent.
//!
//! The rule is **written as it goes, swept at the end**:
//!
//! - **During the walk**, each folder it can't open or list, and each refused mount, is upserted inside the batch's
//!   transaction that commits around it (`ScanWriter`'s `folder_failed`), with `walk` this walk's id. The covering library
//!   folder is resolved in Rust once per walk (`types::covering_root`, since the Windows rules compare names
//!   Unicode-lowercased, which SQLite's `lower()` doesn't); the insert checks the library folder's id and path, so a walk
//!   of a folder no library folder covers, or one whose library folder was removed mid-walk, writes nothing and doesn't
//!   fail. An unchanged unreadable folder keeps its serial and `first_seen`: it is not news again.
//! - **At the end of a complete walk of folder F**, in `mark_missing`'s last transaction, the rows under F whose `walk` is
//!   older than this walk's go, except those strictly below a folder the walk skipped as unreadable or a refused mount: it
//!   never looked there, so it can't say they resolved. A reparse folder spares nothing. A root walk sweeps its library
//!   folder; a sub-folder walk sweeps exactly its subtree, so nothing is counted twice and nothing outside the walk is
//!   touched. `scans` ids only grow, and the scan lease means no overlapping walk runs meanwhile.
//! - **An incomplete walk sweeps nothing**: what it wrote is still true.
//! - **A refused root** (the walked folder itself: not NTFS, a FAT drive) is refused before any walk, so there is no scans
//!   row; `Catalog::folder_refused` writes it in a small transaction of its own with `walk` the newest `scans` id, so the
//!   next complete walk of it or of a folder above it sweeps it.
//!
//! The scan's other notes are split by what they describe (`ScanNote::lifecycle`): the conditions of a library folder
//! (`duplicates`, `reparse`, `ambiguous`, `unpaired`) are states keyed `(root, code)` and replaced only by a
//! root walk; what one walk did (`replaced`, `rebound`) is an event of that walk, with its count.

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params};

use pg_dbfile::{any_rows, expect_rows};
use pg_model::bytes::ByteUnits;
use pg_model::ids::{FileIdentity, RootId, ScanId};
use pg_model::location::Location;
use pg_model::name::Name;
use pg_model::num::count_u64;
use pg_model::root::Root;
use pg_model::rules::PathRules;
use pg_span::{Class, Counts, TallyHandle};

use crate::batch::background_transaction;
use crate::convert::identity_to_sql;
use crate::core::Catalog;
use crate::error::{Error, Result};
use crate::keyset::{Dir, KeySeek};
use crate::lease::HeldLease;
use crate::ledger::failure::kept_error;
use crate::removal::overlapping_marker;
use crate::scan_lease::ScanLease;
use crate::seen::folder_rows_upto_on;
use crate::seen_count::{Marks, Settling};
use crate::subtree::{FOLDER_PAGE, FolderPages, SkipMerge, SkipSet, note_skips};
use crate::transaction::{durable_transaction, write_transaction};
use crate::tree;
use crate::types::{
    FOLDER_FAILED, FolderRows, Prior, SCAN_LEASE_SECS, SWEEP_BATCH, SeenRow, Skip, covering_root, folder_row_at, keyed,
    link_key, roots_on, stored_location, under_params, volume_id,
};

/// A volume row the catalog holds (`Catalog::volume_records`): its id, its serial, and the label and GUID path the mount
/// table last named it with (empty when not known).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VolumeRecord {
    /// The row's id, the one locations refer to.
    pub id: i64,
    /// The volume's serial, its stable identity.
    pub serial: u64,
    /// The label last read for it (empty when none is known).
    pub label: String,
    /// The GUID path last read for it (empty when none is known).
    pub guid_path: String,
}

/// The library folder at a location (`?1` its location's key, `PathRules::location_key`), as a subquery.
const ROOT_AT: &str = "SELECT r.id FROM roots r JOIN folders f ON f.id = r.folder_id WHERE f.path_key = ?1";
use pg_model::ledger::FolderFailure;
use pg_model::removal::Begun;

impl Catalog {
    /// The rows of `folder`, as [`Catalog::folder_rows`] gives them, unless it has more than `cap` of them: then `None`,
    /// and the folder is relisted instead. The read is bounded by `cap` rows in RAM, in one snapshot.
    pub fn folder_rows_upto(&self, folder: &Location, cap: usize) -> Result<Option<FolderRows>> {
        folder_rows_upto_on(&self.conn, self.rules, folder, cap)
    }
}

impl Catalog {
    /// The library folders, by location (volume serial, then place), with their ids.
    pub fn roots(&self) -> Result<Vec<Root>> {
        roots_on(&self.conn, self.rules)
    }

    /// The id of a library folder, by its location; `None` when the location is not one.
    pub fn root_id(&self, root: &Location) -> Result<Option<RootId>> {
        let id: Option<i64> = self.conn.query_row(ROOT_AT, [self.rules.location_key(root)], |r| r.get(0)).optional()?;
        Ok(id.map(RootId::new))
    }

    /// Asks for library folder `root` to be walked, and keeps the request until its complete walk ends
    /// ([`Catalog::finish_scan_request`]), so a scan asked for before the app quits runs at the next start
    /// ([`Catalog::pending_scans`]). A location that is not a library folder asks for nothing.
    pub fn request_scan(&self, root: &Location) -> Result<()> {
        any_rows(self.conn.execute(
            &format!("INSERT INTO scan_requests(root) {ROOT_AT} ON CONFLICT(root) DO NOTHING"),
            [self.rules.location_key(root)],
        )?);
        Ok(())
    }

    /// The library folders whose scan was asked for and has not completed, in the order they were asked for.
    pub fn pending_scans(&self) -> Result<Vec<Location>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT v.serial, f.path FROM scan_requests q JOIN roots r ON r.id = q.root
             JOIN folders f ON f.id = r.folder_id JOIN volumes v ON v.id = f.volume
             ORDER BY q.root",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
        let mut roots = Vec::new();
        for row in rows {
            let (serial, place) = row?;
            roots.push(stored_location(self.rules, serial, &place)?);
        }
        Ok(roots)
    }

    /// The scan request of library folder `root` is done: its complete walk ended. A folder with no request is no change.
    pub fn finish_scan_request(&self, root: &Location) -> Result<()> {
        any_rows(self.conn.execute(
            &format!("DELETE FROM scan_requests WHERE root = ({ROOT_AT})"),
            [self.rules.location_key(root)],
        )?);
        Ok(())
    }

    /// Add a folder to the library, by its location. A folder already inside the library adds nothing (returns false);
    /// one that contains library folders replaces them (their notices and their folder ledger's rows go with them).
    pub fn add_root(&self, root: &Location) -> Result<bool> {
        // One transaction: the roots it replaces go only with the insert that replaces them (a crash between the two
        // would lose them), and the check reads what the replacement will see. Durable: the folder is what a rerun can't remake.
        let tx = durable_transaction(&self.conn)?;
        // A folder whose removal is not finished can't come back until it is (its files are still going).
        if let Some(removing) = overlapping_marker(&tx, self.rules, root)? {
            return Err(Error::RemovalPending { location: removing });
        }
        let roots = roots_on(&tx, self.rules)?;
        if roots.iter().any(|r| self.rules.location_under(root, &r.location)) {
            return Ok(false);
        }
        let mut replaced = Vec::new();
        let mut replaced_roots = Vec::new();
        for r in roots.iter().filter(|r| self.rules.location_under(&r.location, root)) {
            let folder: i64 =
                tx.query_row("SELECT folder_id FROM roots WHERE id = ?1", [r.id.get()], |row| row.get(0))?;
            let deleted = tx.execute("DELETE FROM roots WHERE id = ?1", [r.id.get()])?;
            expect_rows(deleted, 1, format_args!("the replaced library folder {}", r.id.get()))?;
            replaced.push(folder);
            replaced_roots.push(r.id.get());
        }
        // The new root's folder is the chain's last row (made with the rows above it the tree lacks), and the rows of the
        // roots it replaced go unless something else names them (their files, and the rows above the new root).
        let (folder, _) = tree::ensure_place(&tx, self.rules, root)?;
        let made = tx.execute("INSERT INTO roots(folder_id, added) VALUES (?1, unixepoch())", [folder])?;
        expect_rows(made, 1, format_args!("the new library folder at folder {folder}"))?;
        // The sets that named a replaced root now name the new one (`root_sets::remap`): the files under the replaced roots
        // are the files whose sets change, and no other file has a present link under a root (a removal in progress refuses
        // an overlapping add above).
        let new_root = tx.last_insert_rowid();
        crate::root_sets::remap(&tx, &replaced_roots, Some(new_root))?;
        for replaced in replaced {
            tree::prune_chain(&tx, replaced)?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// The volume `serial`'s label and GUID path as the mount table read them now (what names it while it is offline).
    ///
    /// `label` is `None` when it could not be read, which keeps the stored label: an unreadable label is not an empty one.
    /// An empty `guid_path` is "not known" and keeps the stored GUID path for the same reason. The write runs in a write
    /// transaction, like every other writer's, and the result is the number of rows changed: a volume's row exists only
    /// once a location or a file on it is written (`volume_id`), so before that nothing changes. The caller skips the
    /// volumes with no row (the app's mount watch, `names_due`) and names one in the pass that follows its row's making.
    pub fn name_volume(&self, serial: u64, label: Option<&str>, guid_path: &str) -> Result<usize> {
        let tx = write_transaction(&self.conn)?;
        let changed = tx.execute(
            "UPDATE volumes
             SET label = COALESCE(?2, label),
                 guid_path = CASE WHEN ?3 = '' THEN guid_path ELSE ?3 END
             WHERE serial = ?1
               AND (label IS NOT COALESCE(?2, label)
                    OR guid_path IS NOT (CASE WHEN ?3 = '' THEN guid_path ELSE ?3 END))",
            params![identity_to_sql(serial), label, guid_path],
        )?;
        tx.commit()?;
        Ok(changed)
    }

    /// Every volume row the catalog holds, in id order: its serial, the label and GUID path the mount table last named it
    /// with (an empty label or path is not known).
    pub fn volume_records(&self) -> Result<Vec<VolumeRecord>> {
        let mut stmt = self.conn.prepare_cached("SELECT id, serial, label, guid_path FROM volumes ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            Ok(VolumeRecord {
                id: r.get(0)?,
                serial: r.get::<_, i64>(1)?.cast_unsigned(),
                label: r.get(2)?,
                guid_path: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The labels the catalog keeps of its volumes (by serial), as the mount table last read them: what names a volume
    /// while it is offline. A volume with no label is left out.
    pub fn volume_labels(&self) -> Result<Vec<(u64, String)>> {
        let mut stmt = self.conn.prepare_cached("SELECT serial, label FROM volumes WHERE label <> ''")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?.cast_unsigned(), r.get::<_, String>(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Take a folder out of the library, and its files out of the catalog for good: the removal run to its end
    /// (`begin_removal`, `hide_pages`, `drive_removal`, for this folder's marker alone) without thumbnails (the caller forgets them). Returns
    /// how many files went; `None`, with nothing changed, when `root` is not a library folder. A file with an unfinished
    /// write is kept, and so is its folder, and the marker stays for the write (or a discard) to finish.
    ///
    /// The walks of the folder, or of folders inside it, end: their leases go in the same transaction as the root, so
    /// each walk's next write finds its lease gone and writes nothing ([`Error::RootRemoved`]).
    pub fn remove_root(&self, root: RootId) -> Result<Option<u64>> {
        let Some(location) = self.roots()?.into_iter().find(|r| r.id == root).map(|r| r.location) else {
            return Ok(None);
        };
        match self.begin_removal(root, &location)? {
            Begun::Started { location, .. } => {
                // The answer is the files the drive deletes, not the ones hidden for it.
                let driven =
                    self.hide_pages(&location).and_then(|_hidden| self.drive_removal(&location, &mut |_| true))?;
                Ok(Some(driven.files))
            }
            Begun::NotFound | Begun::Changed | Begun::Pending(_) => Ok(None),
        }
    }

    /// Begin a walk of `root`: its `scans` row (the id the walk stamps its writes with), and its lease, in one write
    /// transaction. Refused with [`Error::ScanBusy`], with nothing written, while another walk of a folder that overlaps
    /// `root` (either is inside the other, by the rules) holds an unexpired lease, in this process or another; a lease
    /// with no heartbeat for [`SCAN_LEASE_SECS`] is a crashed walk's, and goes. The walk reads and writes through the
    /// lease, which gives itself back when the walk ends however it ends ([`ScanLease`]).
    ///
    /// A walk of a folder that holds no link when it begins (a first import, or a library folder added beside others)
    /// writes its new rows settled (`seen_count`): no tier of the pairing can match one, since every tier's candidate is
    /// a row with a link in the folder that the walk did not see, or a row it displaced. Only walks write links there,
    /// and the lease keeps every other walk of the folder out meanwhile. A walk that continues a stopped first import
    /// writes settled the new rows of the folders it makes, and leaves the others to the pairing (`settling`).
    pub fn begin_scan(&mut self, root: &Location) -> Result<ScanLease<'_>> {
        let rules = self.rules;
        ensure_seen(&self.conn)?;
        let tx = write_transaction(&self.conn)?;
        // A walk is of a library folder, or of one below it: a folder the library no longer holds (removed, or never
        // added) is not walked, and nothing is written for it.
        if covering_root(&tx, rules, root)?.is_none() {
            return Err(Error::RootRemoved { root: root.clone() });
        }
        // The kind and the holder of each lease with no heartbeat for `SCAN_LEASE_SECS`, which a crash left: they go.
        let expired: Vec<(String, String)> = {
            let _statement = pg_span::in_statement("DELETE FROM scan_leases (expired)");
            tx.prepare("DELETE FROM scan_leases WHERE heartbeat < unixepoch() - ?1 RETURNING kind, holder")?
                .query_map([SCAN_LEASE_SECS], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        let held: Vec<(i64, Vec<u8>, String)> = tx
            .prepare(
                "SELECT v.serial, l.root, l.holder FROM scan_leases l JOIN volumes v ON v.id = l.volume
                 WHERE l.kind = 'scan' ORDER BY l.id",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (serial, other, holder) in held {
            let other = stored_location(rules, serial, &other)?;
            if rules.location_under(root, &other) || rules.location_under(&other, root) {
                return Err(Error::ScanBusy { root: other, holder });
            }
        }
        let settling = settling(&tx, rules, root)?;
        let scan = open_walk(&tx, rules, root, &lease_holder())?;
        // A walk starts with no rows seen (the set is the walk's, and a walk that ended emptied it already). Its skip set and
        // the pairing's position and ambiguous rows are the walk's too, and go with it. Each clear is named for the
        // watchdog: a set an earlier walk left (one that ended early) holds a row per file it saw.
        for clear in [
            "DELETE FROM temp.scan_seen",
            "DELETE FROM temp.scan_seen_links",
            "DELETE FROM temp.scan_skips",
            "DELETE FROM temp.pair_ambiguous",
            "DELETE FROM temp.pair_cursor",
        ] {
            let _statement = pg_span::in_statement(clear);
            any_rows(tx.execute(clear, [])?);
        }
        {
            let _statement = pg_span::in_statement("begin_scan commit");
            tx.commit()?;
        }
        // Said once the commit has removed them: a walk refused above leaves them as they were.
        for (kind, holder) in expired {
            if kind == "upgrade" {
                tracing::warn!(holder, "the lease of an upgrade that stopped without giving it back is removed");
            } else {
                tracing::warn!(holder, "the lease of a walk that stopped without giving it back is removed");
            }
        }
        self.seen.reset();
        self.seen.begin_settling(settling);
        Ok(ScanLease::new(self, scan, root.clone()))
    }

    /// Records that the scan `scan` finished, stamping its `finished` time now. A complete walk of a folder covers all of it, so
    /// the walks of that folder that were cut short before it (their rows still open) are finished with it: a resumed walk
    /// opens its own row, and the earlier one would otherwise stay open. Walks of one folder never overlap (`begin_scan`).
    pub fn finish_scan(&self, scan: ScanId) -> Result<()> {
        any_rows(self.conn.execute(
            "UPDATE scans SET finished = unixepoch()
             WHERE finished IS NULL AND folder_id = (SELECT folder_id FROM scans WHERE id = ?1)",
            [scan.get()],
        )?);
        Ok(())
    }

    /// The scans begun and not finished: a walk that was cut short (a stop, a failure) and not superseded by a complete walk
    /// of its folder. A run that was not interrupted owes none.
    pub fn unfinished_scans(&self) -> Result<u64> {
        let count: i64 =
            self.conn.query_row("SELECT count(*) FROM scans WHERE finished IS NULL", [], |row| row.get(0))?;
        Ok(u64::try_from(count).unwrap_or(0))
    }
}

impl ScanLease<'_> {
    /// The end of a complete walk of the lease's folder. Files under it that the walk didn't see are marked missing;
    /// their rows stay (ratings, decisions). Files in `skipped` folders (and their subfolders) are left as they are: the
    /// walk didn't list them (it couldn't, they are mounts it refuses, or reparse folders it doesn't follow), so it saw
    /// nothing there to compare with. `skipped` is the walk's skip list; it is written to the skip set the sweep reads
    /// (`note_skips`), so the sweep's judgement is the list's, whatever the folder ledger holds.
    ///
    /// The sweep is paged (D31, 3.3): folders come a page at a time, each folder's unseen rows a page at a time, and the
    /// marks are written in batches of `SWEEP_BATCH` rows, each batch a write transaction of its own that holds the lease
    /// first. Nothing the root holds is read into RAM, and no other writer waits behind the whole pass.
    ///
    /// Then the folder ledger's rows under the folder that this walk didn't see (`walk` before it) are resolved and go, in
    /// pages too, except those strictly below a folder it skipped as unreadable or a refused mount (it never looked there;
    /// a reparse folder spares nothing, since what is below it can't resolve while it is one). The last transaction gives
    /// the walk's lease back. The number of files marked.
    ///
    /// Each transaction holds the lease first ([`ScanLease::renew`]'s check): one that is gone (the folder removed
    /// from the library, which took it) writes nothing, and the marks end with [`Error::RootRemoved`] or
    /// [`Error::LeaseLost`]. Another walk of the folder may have begun then, whose rows these marks would hide.
    pub fn mark_missing(&self, skipped: &[Skip]) -> Result<u64> {
        let (rules, scan) = (self.rules, self.id());
        let held = self.held();
        // The pass's span: its steps are its children, and the write transactions they run roll up into its totals.
        let pass =
            pg_span::pg_span!(tracing::Level::INFO, "pass.mark_missing", pass = "mark_missing", tally_scope = true);
        let _pass = pass.enter();
        let steps = MarkSteps::new(&pass);
        {
            // The walk's skip list is the sweep's set: written where the sweep's merges read it (`temp.scan_skips`), so
            // every folder the caller says the walk did not list is out of the sweep, a reparse folder included (it has no
            // ledger row).
            let mut skips = steps.skips.timer();
            skips.items(count_u64(skipped.len()));
            ensure_seen(&self.conn)?;
            note_skips(&self.conn, rules, skipped)?;
        }
        let sweep_span = pg_span::pg_span!(tracing::Level::INFO, "mark_missing.sweep");
        let sweeping = sweep_span.enter();
        let marked = sweep_unseen(&self.conn, rules, self.root(), held, &steps)?;
        sweep_ledger(&self.conn, rules, self.root(), scan, held, &steps)?;
        let _close = steps.close.timer();
        let tx = write_transaction(&self.conn)?;
        held.hold(&tx)?;
        // `hold` has just found the lease and written its heartbeat: the one row is this walk's.
        let released = tx.execute("DELETE FROM scan_leases WHERE id = ?1", [scan.get()])?;
        expect_rows(released, 1, format_args!("the lease of walk {}", scan.get()))?;
        {
            // A clear of the whole set, which the progress handler does not step through: named for the watchdog.
            let _statement = pg_span::in_statement("DELETE FROM temp.scan_seen");
            any_rows(tx.execute("DELETE FROM temp.scan_seen", [])?);
            any_rows(tx.execute("DELETE FROM temp.scan_seen_links", [])?);
        }
        any_rows(tx.execute("DELETE FROM temp.scan_skips", [])?);
        tx.commit()?;
        self.seen.reset();
        drop(sweeping);
        drop(sweep_span);
        pass.items(marked);
        Ok(marked)
    }
}

impl Catalog {
    /// A folder refused before a walk of it began (not NTFS, a FAT drive, and so on: the walked folder itself, so there
    /// is no walk and no scan id), with its error, in the folder ledger, in a small transaction of its own. Its `walk`
    /// is the newest `scans` row: any later walk has a larger id, so the next complete walk of the folder (or of one
    /// above it) sweeps the row, and a walk already running never does. Nothing is written when no library folder holds
    /// it. Whether a row was written.
    pub fn folder_refused(&self, folder: &Location, error: &str) -> Result<bool> {
        let tx = write_transaction(&self.conn)?;
        let Some(root) = covering_root(&tx, self.rules, folder)? else { return Ok(false) };
        let walk: i64 = tx.query_row("SELECT coalesce(max(id), 0) FROM scans", [], |r| r.get(0))?;
        let (folder_id, _) = tree::ensure_place(&tx, self.rules, folder)?;
        let written = tx.execute(
            FOLDER_FAILED,
            params![root.id.get(), folder_id, FolderFailure::Refused.key(), kept_error(error), walk],
        )?;
        tx.commit()?;
        Ok(written > 0)
    }

    /// The rows of `folder` as they are now, with the change number now as their mark ([`FolderRows`]), read in one
    /// snapshot outside any transaction of a walk's. A walk reads them just before it lists the folder: so a write-back
    /// that commits after the read, while the folder is listed or later, leaves a row that no longer equals what was
    /// read, and the batch only marks the file seen ([`crate::types::ScannedFile::prior`]). Read after the listing, they
    /// would be the write-back's, and the batch would write the older listing over them.
    pub fn folder_rows(&self, folder: &Location) -> Result<FolderRows> {
        folder_rows_on(&self.conn, self.rules, folder)
    }

    /// The rows of `listed`, the files a walk listed in the folder whose rows are `rows` (read before the listing,
    /// [`Catalog::folder_rows`]), each by its identity and the name it was listed by, as the batch is to compare them
    /// ([`crate::types::ScannedFile::prior`]): `None` for a file with no row.
    ///
    /// A listed name's row is its link among the folder's (two names of one file are two links, each with its own
    /// values), but for a name new to the folder (or a file new to the catalog); those are looked up by identity, one by
    /// one, in one snapshot, after the listing (it gives the identities). Order alone doesn't
    /// make that read safe: a write-back opens the file by its row's path, and a hard link, or a file moved away and
    /// back, reaches the same file by another name, so it can rewrite the file the walk listed in this folder, and commit,
    /// before this read. So a row whose change number is past the folder's mark, which changed after the listing began,
    /// is `None` too: the file is only marked seen, and the next walk records it. An import or a rating in that
    /// window bumps the number as well, and recording the file's move waits for the next walk; nothing is lost.
    pub fn prior_states(&self, rows: &FolderRows, listed: &[(FileIdentity, &Name)]) -> Result<Vec<Option<Prior>>> {
        self.prior_states_with(rows, listed, true)
    }

    /// [`Catalog::prior_states`], with the reads by identity only when `by_identity`: without them, a name new to the
    /// folder is `None`, the answer that never overwrites a row (`crate::scan_lease::ScanLease::prior_states`).
    pub(crate) fn prior_states_with(
        &self,
        rows: &FolderRows,
        listed: &[(FileIdentity, &Name)],
        by_identity: bool,
    ) -> Result<Vec<Option<Prior>>> {
        let key = |identity: &FileIdentity| (identity_to_sql(identity.volume), identity_to_sql(identity.file_index));
        let mut out: Vec<Option<Prior>> = listed
            .iter()
            .map(|(identity, name)| {
                rows.rows.get(&link_key(name.as_bytes(), *identity)).map(|r| Prior { size: r.size, mtime: r.mtime })
            })
            .collect();
        if !by_identity || out.iter().all(Option::is_some) {
            return Ok(out);
        }
        let identities: Vec<FileIdentity> = listed.iter().map(|(identity, _)| *identity).collect();
        let snapshot = self.conn.unchecked_transaction()?;
        {
            // The file's link (`file_link!`): the one a batch moves when the file is listed at a new name. Its change
            // number is the greater of the link's and the file's.
            let mut by_identity = snapshot.prepare_cached(concat!(
                "SELECT l.size, l.mtime, max(l.changed, f.changed) FROM files f JOIN links l ON l.id = ",
                file_link!("f"),
                " WHERE f.volume = (SELECT id FROM volumes WHERE serial = ?1) AND f.file_ref = ?2"
            ))?;
            for (identity, prior) in identities.iter().zip(out.iter_mut()).filter(|(_, prior)| prior.is_none()) {
                let (volume, file_ref) = key(identity);
                let row = by_identity
                    .query_row(params![volume, file_ref], |r| {
                        Ok((Prior { size: r.get(0)?, mtime: r.get(1)? }, r.get::<_, i64>(2)?))
                    })
                    .optional()?;
                *prior = row.filter(|&(_, changed)| changed <= rows.mark).map(|(row, _)| row);
            }
        }
        snapshot.commit()?;
        Ok(out)
    }
}

/// The rows of `folder` on `conn`, read in one snapshot with the change number as their mark ([`Catalog::folder_rows`]).
pub(crate) fn folder_rows_on(conn: &Connection, rules: PathRules, folder: &Location) -> Result<FolderRows> {
    let snapshot = conn.unchecked_transaction()?;
    let rows = {
        let mark: i64 =
            snapshot.prepare_cached("SELECT value FROM meta WHERE key = 'seq'")?.query_row([], |r| r.get(0))?;
        let path_key = rules.location_key(folder);
        // A folder new to the catalog has no row, and no files: its merged folder is none (0, no `mfolders` id).
        let mid: i64 = snapshot
            .prepare_cached("SELECT mid FROM folders WHERE path_key = ?1")?
            .query_row([&path_key], |r| r.get(0))
            .optional()?
            .unwrap_or(0);
        // The folder's links by their name and their file's identity: the volume's serial (the interned id's), and the
        // reference.
        let rows = snapshot
            .prepare_cached(FOLDER_LINKS)?
            .query_map([&path_key], |r| Ok(keyed((r.get(0)?, r.get(1)?), folder_row_at(r, 2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        FolderRows { mark, mid, rows }
    };
    snapshot.commit()?;
    Ok(rows)
}

/// A folder's links (`?1` its path key), each with its file's identity first: the volume's serial and the reference,
/// then `FOLDER_ROW_COLUMNS`.
pub(crate) const FOLDER_LINKS: &str = concat!(
    "SELECT v.serial, f.file_ref, ",
    folder_row_columns!(),
    " FROM links l JOIN files f ON f.id = l.file_id JOIN volumes v ON v.id = f.volume
     WHERE l.folder_id = (SELECT id FROM folders WHERE path_key = ?1)"
);

/// The page cache of a [`FolderRowReader`], in bytes: a folder's rows, read a folder at a time.
const READER_CACHE: u64 = 2 * u64::MIB;

/// A read-only connection of a scan's own, for its listing workers (`pg_scan`): a folder's rows as they are, read on the
/// worker's thread before it lists the folder ([`Catalog::folder_rows`]). It opens the catalog's file with a shared hold
/// of its own (`take_shared`), so it does not depend on the catalog being open, and it is made on the thread that reads
/// with it. An in-memory catalog has no file another connection could open, so its scans run without workers.
pub struct FolderRowReader {
    conn: Connection,
    rules: PathRules,
    /// Keeps the catalog's file shared while the reader lives: a rebuild of the file waits for it.
    _hold: pg_dbfile::Live,
}

impl FolderRowReader {
    /// A reader of the catalog at `file` (its [`Catalog::file`]). It fails while another program is changing the file.
    pub fn open(file: &str, rules: PathRules) -> Result<FolderRowReader> {
        let hold = crate::lifecycle::take_shared(std::path::Path::new(file))?;
        // No catalog in hand here (the scan's workers open it by its file), so SQLite's temporary files take the system's
        // folder for this reader: the gap D21 leaves for the walk's readers.
        let conn = crate::core::read_only(file, rules, READER_CACHE, None)?;
        Ok(FolderRowReader { conn, rules, _hold: hold })
    }

    /// The rows of `folder` as they are now, with their mark ([`Catalog::folder_rows`]).
    pub fn folder_rows(&self, folder: &Location) -> Result<FolderRows> {
        folder_rows_on(&self.conn, self.rules, folder)
    }

    /// The rows of `folder`, unless it has more than `cap` of them: then `None` ([`Catalog::folder_rows_upto`]).
    pub fn folder_rows_upto(&self, folder: &Location, cap: usize) -> Result<Option<FolderRows>> {
        crate::seen::folder_rows_upto_on(&self.conn, self.rules, folder, cap)
    }
}

/// The walk's sets of the rows it has seen: its files (`temp.scan_seen`) and its links (`temp.scan_seen_links`), temporary
/// tables of this connection, made here by the first walk on it and kept. The files' partial index holds the unpaired
/// rows, which the pairing reads; the sweep reads the links. Emptied when a walk begins and when its lease is given back.
pub(crate) fn ensure_seen(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS scan_seen(id INTEGER PRIMARY KEY, unpaired INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS temp.scan_seen_unpaired ON scan_seen(id) WHERE unpaired = 1;
         CREATE TEMP TABLE IF NOT EXISTS scan_seen_links(id INTEGER PRIMARY KEY);
         -- A batch's new files and links, staged in memory by the scan writer and written here when its transaction
         -- commits (`writers::flush_staged`), which then writes them on and empties it. No index: the writer finds a
         -- file staged earlier in the batch in its stage, and the flush reads the table in order.
         CREATE TEMP TABLE IF NOT EXISTS scan_new(n INTEGER PRIMARY KEY, new_file INTEGER NOT NULL,
             volume INTEGER NOT NULL, file_ref INTEGER NOT NULL, created INTEGER, kind INTEGER NOT NULL,
             folder_id INTEGER NOT NULL, mid INTEGER NOT NULL, name BLOB NOT NULL, ext INTEGER NOT NULL,
             size INTEGER NOT NULL, mtime INTEGER NOT NULL, change INTEGER NOT NULL);
         -- The walk's skip list (`subtree::note_skips`): one row per skipped folder, by its path key; `failure` is 1 for the
         -- two reasons a ledger row records (unreadable, mount-refused), 0 for a reparse folder.
         CREATE TEMP TABLE IF NOT EXISTS scan_skips(path_key BLOB PRIMARY KEY, volume INTEGER NOT NULL, path BLOB NOT NULL,
             failure INTEGER NOT NULL);
         -- The pairing's ambiguous fresh rows (3.2), and its position: the tier and the last id its batches reached, for the
         -- walk `scan` (a resumed pairing skips to it; a walk that begins empties both).
         CREATE TEMP TABLE IF NOT EXISTS pair_ambiguous(id INTEGER PRIMARY KEY);
         CREATE TEMP TABLE IF NOT EXISTS pair_cursor(id INTEGER PRIMARY KEY CHECK (id = 1), scan INTEGER NOT NULL,
             tier INTEGER NOT NULL, last_id INTEGER NOT NULL);
         -- The pairing's outbox (3.5): the replaced and deleted ids of a pairing past one page, in the order spilled. Kept
         -- until the caller has forgotten their thumbnails (`Catalog::drain_pair_outbox`): a walk does not empty it.
         CREATE TEMP TABLE IF NOT EXISTS pair_outbox(kind INTEGER NOT NULL, id INTEGER NOT NULL);",
    )?;
    Ok(())
}

impl ScanLease<'_> {
    /// Records rows as seen by this walk, in the sets (each row's file and link), in one deferred transaction that touches
    /// only the temporary database: it neither waits for nor holds the catalog's write lock.
    pub fn mark_seen(&self, rows: &[SeenRow]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        // The files the set took (`INSERT OR IGNORE` takes none of a row it has), counted once the set has them.
        let marks = Marks::default();
        {
            let mut insert = tx.prepare_cached("INSERT OR IGNORE INTO temp.scan_seen(id, unpaired) VALUES (?1, ?2)")?;
            let mut insert_link =
                tx.prepare_cached("INSERT INTO temp.scan_seen_links(id) VALUES (?1) ON CONFLICT(id) DO NOTHING")?;
            for row in rows {
                marks.count(insert.execute(params![row.file, row.unpaired])?, row.unpaired);
                any_rows(insert_link.execute([row.link])?);
            }
        }
        tx.commit()?;
        self.seen.add(&marks);
        Ok(())
    }
}

/// Who holds a lease this process takes, for the words of another's refusal.
fn lease_holder() -> String {
    format!("process {}", std::process::id())
}

/// Which of its new rows the walk of `root` that begins now writes settled (`Catalog::begin_scan`, `seen_count`): every
/// one when no link is in `root` or below it ([`holds_no_link`]); those of the folders it makes, on `root`'s volume, when
/// it continues a stopped first import (`deferred_ddl::first_walk_continues`: every old row is then on that volume, with
/// its links in folders that exist now, which no new row of a new folder can be a tier's match for); else none.
pub(crate) fn settling(conn: &Connection, rules: PathRules, root: &Location) -> Result<Settling> {
    if holds_no_link(conn, rules, root)? {
        return Ok(Settling::All);
    }
    if !crate::deferred_ddl::first_walk_continues(conn, rules, root)? {
        return Ok(Settling::None);
    }
    // A bare `max` of the rowid: read from the table's last row. `folders.id` is AUTOINCREMENT, so every folder made
    // from here has an id above it.
    let above: Option<i64> = conn.prepare_cached("SELECT max(id) FROM folders")?.query_row([], |r| r.get(0))?;
    let volume: Option<i64> = conn
        .prepare_cached("SELECT id FROM volumes WHERE serial = ?1")?
        .query_row([identity_to_sql(root.volume())], |r| r.get(0))
        .optional()?;
    Ok(match (above, volume) {
        (Some(above), Some(volume)) => Settling::NewFolders { above, volume },
        _ => Settling::None,
    })
}

/// Whether no link is in `root` or below it, on `conn`: a walk that begins on such a folder writes its new rows settled
/// (`Catalog::begin_scan`). The root's folders in key order, each asked for a link through the folder index
/// (`links_fm`), up to the first that has one: on a folder the library has walked, that is its first folder with files.
pub(crate) fn holds_no_link(conn: &Connection, rules: PathRules, root: &Location) -> Result<bool> {
    let under = under_params(rules, root);
    let _statement = pg_span::in_statement("holds_no_link");
    Ok(conn
        .prepare_cached(concat!(
            "SELECT NOT EXISTS (SELECT 1 FROM folders WHERE ",
            under_range!(),
            " AND EXISTS (SELECT 1 FROM links WHERE links.folder_id = folders.id))"
        ))?
        .query_row(params![under.key, under.upper], |r| r.get(0))?)
}

/// Opens a walk of the folder `root`: its `scans` row, and its lease held by `holder`, on `conn` (a transaction, for
/// `begin_scan`, or the connection in a test). Returns the walk's id.
pub(crate) fn open_walk(conn: &Connection, rules: PathRules, root: &Location, holder: &str) -> Result<ScanId> {
    let volume = volume_id(conn, root.volume())?;
    let place = rules.join_parts(root.parts());
    let (folder, _) = tree::ensure_place(conn, rules, root)?;
    let made = conn.execute("INSERT INTO scans(folder_id, started) VALUES (?1, unixepoch())", [folder])?;
    expect_rows(made, 1, format_args!("the scan of folder {folder}"))?;
    let scan = ScanId::new(conn.last_insert_rowid());
    let leased = conn.execute(
        "INSERT INTO scan_leases(id, volume, root, holder, heartbeat) VALUES (?1, ?2, ?3, ?4, unixepoch())",
        params![scan.get(), volume, place, holder],
    )?;
    expect_rows(leased, 1, format_args!("the lease of walk {}", scan.get()))?;
    Ok(scan)
}

/// The steps of [`ScanLease::mark_missing`], each a tally of its `pass.mark_missing` span, which partition the pass's
/// time on its thread: the skip set written (`mark_missing.skips`), the sweep's reads of folders and unseen links
/// (`mark_missing.read`) and its batches of marks (`mark_missing.write`), the folder ledger's sweep
/// (`mark_missing.ledger`), and the last transaction that gives the lease back (`mark_missing.close`).
struct MarkSteps {
    skips: TallyHandle,
    read: TallyHandle,
    write: TallyHandle,
    ledger: TallyHandle,
    close: TallyHandle,
}

impl MarkSteps {
    /// The steps of the pass span `pass` (a tally scope).
    fn new(pass: &tracing::Span) -> MarkSteps {
        MarkSteps {
            skips: pg_span::tally_handle(pass, Class::step("mark_missing.skips")),
            read: pg_span::tally_handle(pass, Class::step("mark_missing.read")),
            write: pg_span::tally_handle(pass, Class::step("mark_missing.write")),
            ledger: pg_span::tally_handle(pass, Class::step("mark_missing.ledger")),
            close: pg_span::tally_handle(pass, Class::step("mark_missing.close")),
        }
    }
}

/// The folder-mark sweep of [`ScanLease::mark_missing`]: the present links of every folder under `root` that the walk did
/// not skip and did not see go: deleted where their file has another present link (that name is gone, the file is not),
/// else kept and marked missing as the file's last place (its file goes missing with it, `links_file_updated`). The
/// folders come a page at a time from [`FolderPages`]; a folder the skip set holds ([`SkipMerge`], `SkipSet::All`) is
/// passed over with its subtree. Each folder's unseen links are read a page at a time by id (`SWEEP_BATCH`), each read
/// with no write transaction open, and their marks are written in batches of `SWEEP_BATCH` rows, a folder's rows batched
/// together with the next folder's (so a batch is a full page, not a folder). The rows read and not yet written are at
/// most two pages, whatever the root holds. Returns the links marked missing: the files that went missing.
///
/// The reads (a page of folders, the skip set's merge, a page of a folder's unseen links) are `mark_missing.read`, the
/// batches of marks `mark_missing.write` (`steps`); the thread's note names the folder and the marks so far, per folder.
fn sweep_unseen(
    conn: &Connection,
    rules: PathRules,
    root: &Location,
    held: HeldLease<'_>,
    steps: &MarkSteps,
) -> Result<u64> {
    let mut skips = SkipMerge::new(conn, rules, SkipSet::All);
    let mut folders = FolderPages::new(conn, rules, root, FOLDER_PAGE);
    let keys = KeySeek::single("id", Dir::Asc);
    let mut pending: Vec<(i64, i64)> = Vec::new();
    let mut marked: u64 = 0;
    loop {
        let page = {
            let mut read = steps.read.timer();
            let page = folders.next_page()?;
            read.items(count_u64(page.len()));
            page
        };
        if page.is_empty() {
            break;
        }
        for (key, folder) in page {
            pg_span::tick();
            pg_span::note(&format!("mark_missing.read folder {folder} marked {marked}"));
            let skipped = {
                let _read = steps.read.timer();
                skips.skipped(&key)?
            };
            if skipped {
                continue;
            }
            let mut last: Option<Vec<Value>> = None;
            loop {
                let rows = {
                    let mut read = steps.read.timer();
                    let rows = keys.next_page(
                        conn,
                        "SELECT id FROM links",
                        FOLDER_UNSEEN,
                        &[Value::Integer(folder)],
                        last.as_deref(),
                        SWEEP_BATCH,
                        |r| r.get::<_, i64>(0),
                    )?;
                    read.items(count_u64(rows.len()));
                    rows
                };
                let Some(next) = rows.last().map(|(key, _)| key.clone()) else { break };
                last = Some(next);
                pending.extend(rows.into_iter().map(|(_, id)| (id, folder)));
                while pending.len() >= SWEEP_BATCH {
                    let rest = pending.split_off(SWEEP_BATCH);
                    marked += write_marks(conn, held, &pending, steps)?;
                    pending = rest;
                }
            }
        }
    }
    marked += write_marks(conn, held, &pending, steps)?;
    Ok(marked)
}

/// The links of a folder the walk did not see, and are present: its `links` rows, by id.
const FOLDER_UNSEEN: &str = concat!("folder_id = ?1 AND missing = 0 AND ", not_seen!(links));

/// One link the sweep deletes (`write_marks`): still present, unseen and in its folder, and its file has another present
/// link. A tagged write (`roots.mark_missing`).
const DELETE_UNSEEN: &str = concat!(
    "DELETE FROM links WHERE id = ?1 AND folder_id = ?2 AND missing = 0 AND ",
    not_seen!(links),
    " AND EXISTS (SELECT 1 FROM links o WHERE o.file_id = links.file_id AND o.missing = 0 AND o.id <> links.id)"
);

/// One link the sweep marks missing (`write_marks`), its file's last present one: still present, unseen and in its folder.
const MARK_MISSING: &str =
    concat!("UPDATE links SET missing = 1 WHERE id = ?1 AND folder_id = ?2 AND missing = 0 AND ", not_seen!(links));

/// One batch of the sweep's marks: `(id, folder)` links, each deleted or marked missing (`DELETE_UNSEEN`, `MARK_MISSING`)
/// if it is still present, unseen and in its folder, in one write transaction that holds the lease first. The predicate
/// repeats the read's, so a link seen or changed since the read is left alone. Nothing is written for an empty batch (no
/// transaction either). Returns the links marked missing.
fn write_marks(conn: &Connection, held: HeldLease<'_>, marks: &[(i64, i64)], steps: &MarkSteps) -> Result<u64> {
    if marks.is_empty() {
        return Ok(0);
    }
    let mut write = steps.write.timer();
    write.items(count_u64(marks.len()));
    let tx = background_transaction(conn)?;
    held.hold(&tx)?;
    let mut marked: u64 = 0;
    {
        // Each link the walk did not see goes here, and nowhere else in `roots`: a tagged write per link.
        for &(id, folder) in marks {
            pg_span::tick();
            let _tag = pg_dbfile::write_tag("roots.mark_missing");
            if pg_dbfile::execute_write(&tx, DELETE_UNSEEN, params![id, folder])? == 0 {
                marked += count_u64(pg_dbfile::execute_write(&tx, MARK_MISSING, params![id, folder])?);
            }
        }
    }
    tx.commit()?;
    Ok(marked)
}

/// The folder ledger's sweep of [`ScanLease::mark_missing`]: the rows under `root` that the walk `scan` did not see (`walk`
/// before it), except those strictly below a folder the walk could not read or mount-refused (`SkipSet::Failures`: it never
/// looked there, so it can't say they resolved). A reparse folder spares nothing. Read a page at a time by path key; each
/// page's rows that go are deleted in one transaction that holds the lease first. Each page is `mark_missing.ledger`
/// (`steps`), with a tick, and the thread's note names the pages and rows so far.
fn sweep_ledger(
    conn: &Connection,
    rules: PathRules,
    root: &Location,
    scan: ScanId,
    held: HeldLease<'_>,
    steps: &MarkSteps,
) -> Result<()> {
    let under = under_params(rules, root);
    let base =
        [Value::Blob(under.key.clone()), under.upper.map_or(Value::Null, Value::Blob), Value::Integer(scan.get())];
    let keys = KeySeek::single("path_key", Dir::Asc);
    let mut unseen = SkipMerge::new(conn, rules, SkipSet::Failures);
    let mut last: Option<Vec<Value>> = None;
    let (mut pages, mut seen): (u64, u64) = (0, 0);
    loop {
        pg_span::tick();
        let mut page = steps.ledger.timer();
        let rows = keys.next_page(
            conn,
            "SELECT f.path_key, ff.id, ff.folder_id FROM folder_failures ff JOIN folders f ON f.id = ff.folder_id",
            concat!(under_range!(), " AND walk < ?3"),
            &base,
            last.as_deref(),
            SWEEP_BATCH,
            |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)),
        )?;
        let Some(next) = rows.last().map(|(key, _)| key.clone()) else { return Ok(()) };
        last = Some(next);
        pages = pages.saturating_add(1);
        seen = seen.saturating_add(count_u64(rows.len()));
        page.items(count_u64(rows.len()));
        pg_span::note(&format!("mark_missing.ledger pages {pages} rows {seen}"));
        let tx = background_transaction(conn)?;
        held.hold(&tx)?;
        {
            let mut delete = tx.prepare_cached("DELETE FROM folder_failures WHERE id = ?1")?;
            for (_, (path_key, id, folder)) in rows {
                if !unseen.skipped(&path_key)? {
                    // The row was read a moment ago, under this walk's lease: it is there to be deleted.
                    expect_rows(delete.execute([id])?, 1, format_args!("the folder failure {id}"))?;
                    tree::prune_chain(&tx, folder)?;
                }
            }
        }
        tx.commit()?;
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crate::browse::fixtures::{spelled, under_both_rules};
    use crate::fixture::{self, WriteHolds, raw};
    use crate::fixture::{File, state};
    use crate::ledger::Failure;
    use crate::test_support::{ChangeRows as _, begin, fixture_seen, lease, listed, p, rooted, versions};
    use crate::transaction::write_transaction;
    use crate::types::rules_name;
    use crate::types::{
        FOLDER_FAILED, SWEEP_BATCH, Subtree, covering_root, folders_under, skipped_folders, under_params,
    };
    use crate::{Catalog, Error, Prior, Recorded, SCAN_LEASE_SECS, ScanLease, ScannedFile, Skip, SkipReason};
    use pg_dbfile::any_rows;
    use pg_model::ids::{FileId, FolderId};
    use pg_model::ids::{FileIdentity, ScanId};
    use pg_model::ledger::FolderFailure;
    use pg_model::location::Location;
    use pg_model::media::Ext;
    use pg_model::name::Name;
    use pg_model::notice::{FilePass, LedgerCounts, LedgerKind, Notice};
    use pg_model::rules::PathRules;
    use pg_model::turns::Turns;
    use rusqlite::params;

    const UNREADABLE: FolderFailure = FolderFailure::Unreadable;

    /// A catalog whose library is `D:\r`.
    /// A walk of `root` that couldn't take the folders `failed` (each recorded, and skipped as the walk skips it) and
    /// skipped `also`: complete (its end sweeps the ledger) or stopped (its lease dropped, nothing swept).
    fn walk(c: &mut Catalog, root: &str, failed: &[(&str, FolderFailure)], also: &[Skip], complete: bool) {
        let rules = c.rules();
        let root = p(rules, root);
        let mut lease = c.begin_scan(&root).unwrap();
        let scan = lease.id();
        let mut skipped = also.to_vec();
        let tx = lease.tx().unwrap();
        let mut writer = tx.scan_writer(scan, &root).unwrap();
        for &(folder, failure) in failed {
            assert!(writer.folder_failed(&p(rules, folder), failure, "access is denied").unwrap());
            let reason = match failure {
                FolderFailure::MountRefused => SkipReason::RefusedMount,
                FolderFailure::Unreadable | FolderFailure::Refused => SkipReason::Unreadable,
            };
            skipped.push(Skip { location: p(rules, folder), reason });
        }
        drop(writer);
        tx.commit().unwrap();
        if complete {
            // These catalogs hold no file (`rooted`), so no file is there to be marked missing.
            assert_eq!(lease.mark_missing(&skipped).unwrap(), 0, "no file is in the library");
        }
    }

    /// The folder ledger's rows: path (as text), reason and serial, by path.
    fn ledger(c: &Catalog) -> Vec<(String, String, i64)> {
        raw::rows_of(
            c,
            "SELECT CAST(f.path AS TEXT), ff.reason, ff.serial FROM folder_failures ff
             JOIN folders f ON f.id = ff.folder_id ORDER BY f.path",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
    }

    fn paths(c: &Catalog) -> Vec<String> {
        ledger(c).into_iter().map(|row| row.0).collect()
    }

    /// The place of a test path, as `rules` store it (the ledger's `path`, as text).
    fn place(rules: PathRules, text: &str) -> String {
        String::from_utf8(rules.join_parts(p(rules, text).parts())).unwrap()
    }

    /// The places of these test paths (all on one volume), as `rules` store them, in the ledger's order (their bytes').
    fn stored(rules: PathRules, texts: &[&str]) -> Vec<String> {
        let mut paths: Vec<String> = texts.iter().map(|t| place(rules, t)).collect();
        paths.sort();
        paths
    }

    // A walk records each folder it couldn't take; a complete walk of a folder resolves the rows of its subtree it
    // didn't see, and only those: a walk of a folder below replaces its subtree's, and a later walk of the library
    // folder that takes everything resolves the rest.
    fn a_complete_walk_resolves_the_folders_of_its_subtree(rules: PathRules) {
        let mut c = rooted(rules);
        walk(&mut c, r"D:\r", &[(r"D:\r\a", UNREADABLE), (r"D:\r\b\c", UNREADABLE)], &[], true);
        assert_eq!(paths(&c), stored(rules, &[r"D:\r\a", r"D:\r\b\c"]));
        walk(&mut c, r"D:\r\b", &[(r"D:\r\b\d", UNREADABLE)], &[], true);
        assert_eq!(paths(&c), stored(rules, &[r"D:\r\a", r"D:\r\b\d"]));
        walk(&mut c, r"D:\r", &[], &[], true);
        assert!(paths(&c).is_empty());
    }

    under_both_rules!(
        a_complete_walk_resolves_the_folders_of_its_subtree,
        a_complete_walk_resolves_the_folders_of_its_subtree_windows,
        a_complete_walk_resolves_the_folders_of_its_subtree_posix
    );

    // The subtree is a range of bytes: a sibling whose name starts with the folder's (`X2`), or has a byte a pattern
    // would take for a wildcard (`X_`, `X%`), is not in it.
    fn the_sweep_takes_the_subtree_by_its_bytes(rules: PathRules) {
        let mut c = rooted(rules);
        let all = [r"D:\r\X\y", r"D:\r\X2\y", r"D:\r\X_\y", r"D:\r\X%\y"];
        let failed: Vec<(&str, FolderFailure)> = all.iter().map(|f| (*f, UNREADABLE)).collect();
        walk(&mut c, r"D:\r", &failed, &[], true);
        assert_eq!(paths(&c), stored(rules, &all));
        walk(&mut c, r"D:\r\X", &[], &[], true);
        assert_eq!(paths(&c), stored(rules, &[r"D:\r\X2\y", r"D:\r\X_\y", r"D:\r\X%\y"]));
    }

    under_both_rules!(
        the_sweep_takes_the_subtree_by_its_bytes,
        the_sweep_takes_the_subtree_by_its_bytes_windows,
        the_sweep_takes_the_subtree_by_its_bytes_posix
    );

    // A row is a folder by its path key: one row per folder, so two spellings of one folder are one row under the Windows
    // rules (which fold case), and two rows under the POSIX rules (whose names are case-sensitive). The row keeps the
    // spelling the walk last saw. A folder recorded again keeps its serial (it is not news again), whatever its reason now.
    fn a_folder_is_one_row_by_its_path_key_and_keeps_its_serial(rules: PathRules) {
        let mut c = rooted(rules);
        let both = [(r"D:\r\a", UNREADABLE), (r"D:\r\A", UNREADABLE)];
        walk(&mut c, r"D:\r", &both, &[], true);
        let first = ledger(&c);
        let rows = match rules {
            PathRules::Windows => 1,
            PathRules::Posix => 2,
        };
        assert_eq!(first.len(), rows, "{first:?}");
        walk(&mut c, r"D:\r", &both, &[], true);
        assert_eq!(ledger(&c), first, "the same rows, the same serials");
        walk(&mut c, r"D:\r", &[(r"D:\r\a", FolderFailure::MountRefused)], &[], true);
        // The row the last walk saw under this spelling: under Windows the one row (spelled `A` by the walk before).
        let seen = match rules {
            PathRules::Windows => r"D:\r\A",
            PathRules::Posix => r"D:\r\a",
        };
        let kept = first.iter().find(|row| row.0 == place(rules, seen)).unwrap();
        assert_eq!(ledger(&c), [(place(rules, r"D:\r\a"), "mount-refused".to_string(), kept.2)]);
    }

    under_both_rules!(
        a_folder_is_one_row_by_its_path_key_and_keeps_its_serial,
        a_folder_is_one_row_by_its_path_key_and_keeps_its_serial_windows,
        a_folder_is_one_row_by_its_path_key_and_keeps_its_serial_posix
    );

    // The insert trigger stamps a new folder's serial past the ones already there (`folder_failures_stamp`). A
    // folder recorded again keeps its stamp, so the walk that follows sees only the new one as news.
    fn a_new_folder_failure_is_stamped_past_the_older_ones(rules: PathRules) {
        let mut c = rooted(rules);
        walk(&mut c, r"D:\r", &[(r"D:\r\a", UNREADABLE)], &[], true);
        let first = ledger(&c);
        assert_eq!(first.len(), 1, "{first:?}");
        assert!(first[0].2 > 0, "the insert is stamped: {first:?}");
        walk(&mut c, r"D:\r", &[(r"D:\r\a", UNREADABLE), (r"D:\r\b", UNREADABLE)], &[], true);
        let both = ledger(&c);
        let a = both.iter().find(|row| row.0 == place(rules, r"D:\r\a")).unwrap();
        let b = both.iter().find(|row| row.0 == place(rules, r"D:\r\b")).unwrap();
        assert_eq!(a.2, first[0].2, "a folder recorded again keeps its serial");
        assert!(b.2 > a.2, "a new folder is stamped past the older one: {both:?}");
    }

    under_both_rules!(
        a_new_folder_failure_is_stamped_past_the_older_ones,
        a_new_folder_failure_is_stamped_past_the_older_ones_windows,
        a_new_folder_failure_is_stamped_past_the_older_ones_posix
    );

    // Only a complete walk resolves anything. Below a folder it couldn't read the rows stay (it never looked), below a
    // reparse folder they go (nothing below one can resolve while it is one), and a reparse folder is no row. The rows
    // go with their library folder: removed, or replaced by one above it.
    fn the_ledger_follows_complete_walks_and_the_library(rules: PathRules) {
        let mut c = rooted(rules);
        walk(&mut c, r"D:\r", &[(r"D:\r\a\b", UNREADABLE), (r"D:\r\j\k", UNREADABLE)], &[], true);
        walk(&mut c, r"D:\r", &[], &[], false);
        assert_eq!(paths(&c).len(), 2, "a stopped walk resolves nothing");
        let reparse = Skip { location: p(rules, r"D:\r\j"), reason: SkipReason::Reparse };
        walk(&mut c, r"D:\r", &[(r"D:\r\a", UNREADABLE)], &[reparse], true);
        assert_eq!(paths(&c), stored(rules, &[r"D:\r\a", r"D:\r\a\b"]));
        let root = c.root_id(&p(rules, r"D:\r")).unwrap().unwrap();
        assert!(c.remove_root(root).unwrap().is_some(), "the library folder is there to remove");
        assert!(paths(&c).is_empty(), "removed with its library folder");
        assert!(c.add_root(&p(rules, r"D:\r\s")).unwrap());
        walk(&mut c, r"D:\r\s", &[(r"D:\r\s\t", UNREADABLE)], &[], true);
        assert_eq!(paths(&c).len(), 1);
        assert!(c.add_root(&p(rules, r"D:\r")).unwrap());
        assert!(paths(&c).is_empty(), "replaced by the library folder above it");
    }

    under_both_rules!(
        the_ledger_follows_complete_walks_and_the_library,
        the_ledger_follows_complete_walks_and_the_library_windows,
        the_ledger_follows_complete_walks_and_the_library_posix
    );

    // A sub-folder refused by its file system (a mount, or a file system the library refuses) is a row of the ledger
    // while the walk of its parent refuses it, and the next complete walk of the parent, which sees it again, sweeps it.
    fn a_refused_sub_folder_is_swept_by_its_parents_next_complete_walk(rules: PathRules) {
        let mut c = rooted(rules);
        let refused = [(r"D:\r\m", FolderFailure::MountRefused), (r"D:\r\n", FolderFailure::Refused)];
        walk(&mut c, r"D:\r", &refused, &[], true);
        assert_eq!(paths(&c), stored(rules, &[r"D:\r\m", r"D:\r\n"]));
        let reasons: Vec<String> = ledger(&c).into_iter().map(|row| row.1).collect();
        assert_eq!(reasons, ["mount-refused", "refused"]);
        walk(&mut c, r"D:\r", &[], &[], true);
        assert!(paths(&c).is_empty(), "the parent's complete walk resolves them");
    }

    under_both_rules!(
        a_refused_sub_folder_is_swept_by_its_parents_next_complete_walk,
        a_refused_sub_folder_is_swept_by_its_parents_next_complete_walk_windows,
        a_refused_sub_folder_is_swept_by_its_parents_next_complete_walk_posix
    );

    // Nothing is recorded for a folder no library folder holds, nor once its library folder is removed mid-walk.
    #[test]
    fn a_folder_outside_the_library_is_not_recorded() {
        let rules = PathRules::Posix;
        let mut c = rooted(rules);
        let elsewhere = p(rules, r"D:\elsewhere");
        assert!(
            matches!(c.begin_scan(&elsewhere).err(), Some(Error::RootRemoved { .. })),
            "a walk of a folder no library folder holds is refused"
        );
        // Removed between two batches of a walk: the removal took the walk's lease, so the next batch writes nothing,
        // and says why.
        let root = p(rules, r"D:\r");
        let mut lease = c.begin_scan(&root).unwrap();
        let scan = lease.id();
        let id = lease.root_id(&root).unwrap().unwrap();
        assert!(lease.remove_root(id).unwrap().is_some(), "the library folder is there to remove");
        let tx = lease.tx().unwrap();
        assert!(matches!(tx.scan_writer(scan, &root).err(), Some(Error::RootRemoved { .. })));
        drop(tx);
        assert!(paths(&lease).is_empty());
    }

    // Removing a library folder ends the walks of it and of the folders inside it, in any process: their leases go with
    // the marks, and each one's next write (a batch, the missing marks, a renewal) writes nothing and says why. A walk of
    // another library folder goes on. A walk whose lease expired and was taken over is told apart: its folder is still
    // the library's.
    fn removing_a_folder_ends_the_walks_under_it(rules: PathRules) {
        let mut c = rooted(rules);
        assert!(c.add_root(&p(rules, r"D:\s")).unwrap());
        let (r, sub, s) = (p(rules, r"D:\r"), p(rules, r"D:\r\sub"), p(rules, r"D:\s"));
        let (of_r, of_sub, of_s) = (begin(&mut c, &r), begin(&mut c, &sub), begin(&mut c, &s));
        let id = c.root_id(&r).unwrap().unwrap();
        assert!(c.remove_root(id).unwrap().is_some(), "the library folder is there to remove");
        let removed = |e: Option<Error>| matches!(e, Some(Error::RootRemoved { .. }));
        {
            let tx = c.tx().unwrap();
            assert!(removed(tx.scan_writer(of_r, &r).err()), "a batch of the removed folder's walk");
            assert!(removed(tx.scan_writer(of_sub, &sub).err()), "a batch of a walk of a folder inside it");
            drop(tx.scan_writer(of_s, &s).unwrap());
        }
        assert!(removed(lease(&mut c, of_r, &r).mark_missing(&[]).err()), "the missing marks");
        assert!(removed(lease(&mut c, of_sub, &sub).renew().err()), "a renewal");
        assert_eq!(c.conn.execute("DELETE FROM scan_leases WHERE id = ?1", [of_s.get()]).unwrap(), 1);
        assert!(matches!(lease(&mut c, of_s, &s).renew(), Err(Error::LeaseLost { .. })), "an expired lease");
    }

    under_both_rules!(
        removing_a_folder_ends_the_walks_under_it,
        removing_a_folder_ends_the_walks_under_it_windows,
        removing_a_folder_ends_the_walks_under_it_posix
    );

    // The removal deletes the newest scan, and the next walk must not be given its id: a lease is matched by id, so a
    // reused id would let an old walk's lease pass for the new one (RV-0084). `scans` is AUTOINCREMENT.
    fn a_removed_newest_scan_id_is_not_reissued(rules: PathRules) {
        let mut c = rooted(rules);
        let root = p(rules, r"D:\r");
        let first = c.begin_scan(&root).unwrap().id().get();
        let id = c.root_id(&root).unwrap().unwrap();
        assert!(c.remove_root(id).unwrap().is_some(), "the library folder is there to remove");
        assert!(c.add_root(&root).unwrap());
        let next = c.begin_scan(&root).unwrap().id().get();
        assert!(next > first, "the next walk has {next}, after the removed walk's {first}");
    }

    under_both_rules!(
        a_removed_newest_scan_id_is_not_reissued,
        a_removed_newest_scan_id_is_not_reissued_windows,
        a_removed_newest_scan_id_is_not_reissued_posix
    );

    // A walk cut short leaves its row open; the complete walk of its folder that resumes it finishes that row too.
    fn a_complete_walk_finishes_the_cut_short_walks_of_its_folder(rules: PathRules) {
        let mut c = rooted(rules);
        let root = p(rules, r"D:\r");
        let cut_short = c.begin_scan(&root).unwrap().id();
        assert_eq!(c.unfinished_scans().unwrap(), 1, "the cut-short walk is open");
        let complete = c.begin_scan(&root).unwrap().id();
        assert_ne!(cut_short, complete, "the resumed walk has its own row");
        c.finish_scan(complete).unwrap();
        assert_eq!(c.unfinished_scans().unwrap(), 0, "the complete walk finishes its folder's cut-short walks");
    }

    under_both_rules!(
        a_complete_walk_finishes_the_cut_short_walks_of_its_folder,
        a_complete_walk_finishes_the_cut_short_walks_of_its_folder_windows,
        a_complete_walk_finishes_the_cut_short_walks_of_its_folder_posix
    );

    // A folder refused before its walk began is a row of the ledger (one, however often refused); a walk already
    // running doesn't resolve it, the next complete walk does.
    fn a_refused_folder_is_resolved_by_its_next_complete_walk(rules: PathRules) {
        let mut c = rooted(rules);
        let root = p(rules, r"D:\r");
        let lease = c.begin_scan(&root).unwrap();
        assert!(lease.folder_refused(&root, "not an NTFS volume").unwrap());
        assert!(lease.folder_refused(&root, "not an NTFS volume").unwrap());
        let rows = ledger(&lease);
        assert_eq!(
            rows.iter().map(|r| (r.0.as_str(), r.1.as_str())).collect::<Vec<_>>(),
            [(place(rules, r"D:\r").as_str(), "refused")]
        );
        assert_eq!(lease.mark_missing(&[]).unwrap(), 0, "no file is in the library");
        assert_eq!(ledger(&lease).len(), 1, "the walk running when it was refused doesn't resolve it");
        drop(lease);
        walk(&mut c, r"D:\r", &[], &[], true);
        assert!(ledger(&c).is_empty());
        assert!(!c.folder_refused(&p(rules, r"D:\elsewhere"), "not NTFS").unwrap(), "no library folder holds it");
    }

    under_both_rules!(
        a_refused_folder_is_resolved_by_its_next_complete_walk,
        a_refused_folder_is_resolved_by_its_next_complete_walk_windows,
        a_refused_folder_is_resolved_by_its_next_complete_walk_posix
    );

    // The scans' ledger is one inbox entry, its folders the entry's detail, grouped by library folder; new until read,
    // and counted apart from the earlier ones once some are new.
    fn the_scans_ledger_is_one_entry_with_its_folders(rules: PathRules) {
        let mut c = rooted(rules);
        walk(&mut c, r"D:\r", &[(r"D:\r\a", UNREADABLE), (r"D:\r\m", FolderFailure::MountRefused)], &[], true);
        let [entry] = c.ledger_entries(true).unwrap()[..] else { panic!("one entry") };
        assert_eq!(entry.kind, LedgerKind::ScanFolders);
        assert_eq!(entry.counts.map(|n| (n.total, n.new)), Some((2, 2)));
        assert_eq!(entry.notice(), Notice::ScanFoldersFailed { counts: None });
        let listed = c.failed_folders(10).unwrap();
        let seen: Vec<_> = listed.iter().map(|f| (f.location.clone(), f.failure, f.new)).collect();
        assert_eq!(
            seen,
            [(p(rules, r"D:\r\a"), UNREADABLE, true), (p(rules, r"D:\r\m"), FolderFailure::MountRefused, true)]
        );
        assert_eq!((&listed[0].root_location, listed[0].error.as_str()), (&p(rules, r"D:\r"), "access is denied"));
        assert!(c.mark_ledger_read(LedgerKind::ScanFolders, entry.newest, 1).unwrap());
        assert!(c.failed_folders(10).unwrap().iter().all(|f| !f.new));
        let again = [(r"D:\r\a", UNREADABLE), (r"D:\r\m", FolderFailure::MountRefused), (r"D:\r\n", UNREADABLE)];
        walk(&mut c, r"D:\r", &again, &[], true);
        let [entry] = c.ledger_entries(true).unwrap()[..] else { panic!("one entry") };
        assert!(!entry.read);
        assert_eq!(entry.notice(), Notice::ScanFoldersFailed { counts: Some(LedgerCounts { new: 1, earlier: 2 }) });
    }

    under_both_rules!(
        the_scans_ledger_is_one_entry_with_its_folders,
        the_scans_ledger_is_one_entry_with_its_folders_windows,
        the_scans_ledger_is_one_entry_with_its_folders_posix
    );

    // A walk holds its lease, in any connection, until it ends: a walk of the same folder, one above or one below (by
    // the rules: by case too under Windows') is refused with the holder's words and nothing written, a sibling's isn't.
    // It is given back when the lease is dropped, by the end of a complete walk, and by `release`; a heartbeat (a batch
    // or `renew`) keeps it, and one missing for `SCAN_LEASE_SECS` is a crashed walk's, taken over.
    fn a_walk_holds_its_folders_until_it_ends(rules: PathRules) {
        let dir = pg_testkit::run_folder("scratch_catalog", &format!("scan-lease-{}", rules_name(rules))).unwrap();
        let path = dir.join("catalog.sqlite");
        let mut a = Catalog::prepare(&path, versions(), rules).unwrap();
        let mut b = Catalog::open(&path, rules, crate::role::Role::Keeper).unwrap();
        assert!(a.add_root(&p(rules, r"D:\r")).unwrap());
        let scans = |c: &Catalog| raw::rows_of(c, "SELECT count(*) FROM scans", [], |r| r.get::<_, i64>(0)).remove(0);
        // The holder's folder when `b`'s walk of `text` is refused; `None` when it may begin (it ends at once).
        let busy = |b: &mut Catalog, text: &str| -> Option<pg_model::location::Location> {
            let before = scans(&*b);
            // The lease of a walk that may begin is dropped at once (given back).
            let began = b.begin_scan(&p(rules, text)).map(drop);
            match began {
                Err(Error::ScanBusy { root, holder }) => {
                    assert!(holder.starts_with("process "), "{holder}");
                    assert_eq!(scans(&*b), before, "a refused walk writes nothing");
                    Some(root)
                }
                Err(e) => panic!("{e}"),
                Ok(()) => None,
            }
        };
        {
            let _lease = a.begin_scan(&p(rules, r"D:\r\sub")).unwrap();
            assert_eq!(busy(&mut b, r"D:\r\sub"), Some(p(rules, r"D:\r\sub")));
            assert!(busy(&mut b, r"D:\r").is_some(), "a folder above");
            assert!(busy(&mut b, r"D:\r\sub\deep").is_some(), "a folder below");
            assert_eq!(busy(&mut b, r"D:\r\sub2"), None, "a sibling");
            let windows = rules == PathRules::Windows;
            assert_eq!(busy(&mut b, r"D:\r\SUB").is_some(), windows, "the same folder by the rules");
        }
        assert_eq!(busy(&mut b, r"D:\r"), None, "given back when dropped");
        let lease = a.begin_scan(&p(rules, r"D:\r")).unwrap();
        assert_eq!(lease.mark_missing(&[]).unwrap(), 0, "no file is in the library");
        assert_eq!(busy(&mut b, r"D:\r"), None, "given back at the end of a complete walk");
        drop(lease);
        a.begin_scan(&p(rules, r"D:\r")).unwrap().release().unwrap();
        assert_eq!(busy(&mut b, r"D:\r"), None, "given back by release");
        // The heartbeat.
        let mut lease = a.begin_scan(&p(rules, r"D:\r")).unwrap();
        let stale = |c: &Catalog| {
            let aged =
                c.conn.execute("UPDATE scan_leases SET heartbeat = heartbeat - ?1", [SCAN_LEASE_SECS + 1]).unwrap();
            assert_eq!(aged, 1, "the one lease ages");
        };
        stale(&b);
        lease.renew().unwrap();
        assert!(busy(&mut b, r"D:\r").is_some(), "renewed");
        stale(&b);
        let scan = lease.id();
        let tx = lease.tx().unwrap();
        drop(tx.scan_writer(scan, &p(rules, r"D:\r")).unwrap());
        tx.commit().unwrap();
        assert!(busy(&mut b, r"D:\r").is_some(), "renewed by a batch");
        stale(&b);
        assert_eq!(busy(&mut b, r"D:\r"), None, "expired: a crashed walk's");
        assert!(matches!(lease.renew(), Err(Error::LeaseLost { .. })), "the expired lease is gone");
        drop(lease);
        drop((a, b));
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    under_both_rules!(
        a_walk_holds_its_folders_until_it_ends,
        a_walk_holds_its_folders_until_it_ends_windows,
        a_walk_holds_its_folders_until_it_ends_posix
    );

    /// The expired leases a walk's begin removes are said once they are gone, a walk's and the upgrade's apart: a begin that
    /// is refused removes none, and says nothing.
    #[test]
    fn expired_leases_are_said_only_when_they_are_removed() {
        let mut c = rooted(PathRules::Windows);
        let root = p(PathRules::Windows, r"D:\r");
        let live = begin(&mut c, &root);
        c.conn
            .change(
                1,
                "INSERT INTO scan_leases(id, volume, root, holder, heartbeat)
                 SELECT id + 1, volume, root, 'a crashed walk', 0 FROM scan_leases",
            )
            .unwrap();
        c.conn
            .change(
                1,
                "INSERT INTO scan_leases(id, root, holder, heartbeat, kind)
                 VALUES (-1, x'', 'a crashed upgrade', 0, 'upgrade')",
            )
            .unwrap();
        let leases =
            |c: &Catalog| raw::rows_of(c, "SELECT count(*) FROM scan_leases", [], |r| r.get::<_, i64>(0)).remove(0);
        // The warnings that name a crashed holder's lease, each as its holder and its words.
        let said = |records: &[pg_testkit::Captured]| -> Vec<(String, String)> {
            let mut said: Vec<(String, String)> = records
                .iter()
                .filter(|r| r.kind == pg_testkit::Kind::Event && r.level == tracing::Level::WARN)
                .filter_map(|r| Some((r.field("holder")?.to_string(), r.field("message")?.to_string())))
                .filter(|(holder, _)| holder.starts_with("a crashed "))
                .collect();
            said.sort();
            said
        };

        let (refused, records) =
            pg_testkit::capture(|| matches!(c.begin_scan(&root).err(), Some(Error::ScanBusy { .. })));
        assert!(refused, "the live walk holds the folder");
        assert_eq!(leases(&c), 3, "the refused begin removed nothing");
        assert!(said(&records).is_empty(), "and says nothing: {:?}", said(&records));

        assert_eq!(c.conn.execute("DELETE FROM scan_leases WHERE id = ?1", [live.get()]).unwrap(), 1);
        let ((), records) = pg_testkit::capture(|| c.begin_scan(&root).unwrap().release().unwrap());
        assert_eq!(leases(&c), 0, "the expired leases went, and the walk gave its own back");
        assert_eq!(
            said(&records),
            [
                ("a crashed upgrade", "the lease of an upgrade that stopped without giving it back is removed"),
                ("a crashed walk", "the lease of a walk that stopped without giving it back is removed"),
            ]
            .map(|(holder, words)| (holder.to_string(), words.to_string()))
        );
    }

    // A walk's batch changes a row only as the walk listed it: a write-back between the listing and the batch, or one
    // in progress, survives it (the row is only seen); an import, a retry or a new import version, which change nothing
    // on disk, don't keep a real change out.
    fn a_walk_changes_a_row_only_as_it_listed_it(rules: PathRules) {
        let mut c = rooted(rules);
        let root = p(rules, r"D:\r");
        let identity = FileIdentity::new(1, 7);
        let found = |c: &mut Catalog, scan: ScanId, size: u64, mtime: i64, prior: Option<Prior>| -> Recorded {
            let tx = c.tx().unwrap();
            let mut writer = tx.scan_writer(scan, &root).unwrap();
            let folder = writer.folder(&root).unwrap();
            let name = Name::from("a.jpg");
            let ext = Ext::of_name("a.jpg").unwrap();
            let file = ScannedFile { identity, name: &name, ext, size, mtime, created: None, prior };
            let recorded = writer.record_file(&folder, &file, &mut crate::test_support::left).unwrap();
            drop(writer);
            tx.commit().unwrap();
            recorded
        };
        let listed = |c: &Catalog| listed(c, &root, &[(identity, "a.jpg")]).remove(0);
        let scan = begin(&mut c, &root);
        let prior = listed(&c);
        assert_eq!(found(&mut c, scan, 10, 100, prior), Recorded::Changed);
        let id = fixture::state::file_id(&c, "a.jpg").unwrap();
        // The folder says where to look first, not what is found: the row of a file listed in another folder (moved
        // there, or a second name of it), or in one the catalog has no row for, is the same; an identity with no row
        // has none.
        let new = p(rules, r"D:\r\new");
        let rows = c.folder_rows(&new).unwrap();
        let a = Name::from("a.jpg");
        let elsewhere = c.prior_states(&rows, &[(identity, &a), (FileIdentity::new(1, 8), &a)]).unwrap();
        assert_eq!(elsewhere, [Some(Prior { size: 10, mtime: 100 }), None]);
        // Unless that row changed after the folder's rows were read, its listing begun: a write-back through the row's
        // own name can have rewritten the file the folder listed. It has no row to compare with then, and is only seen.
        assert_eq!(c.conn.execute("UPDATE links SET mtime = 101 WHERE file_id = ?1", [id.get()]).unwrap(), 1);
        assert_eq!(c.prior_states(&rows, &[(identity, &a)]).unwrap(), [None]);
        assert_eq!(found(&mut c, scan, 10, 100, None), Recorded::Same);
        assert_eq!(raw::file_row(&c).2, 101, "the write-back's row is kept");
        // A row of the folder itself was read before the listing, so it is as it was then, whatever changed since.
        let rows = c.folder_rows(&root).unwrap();
        assert_eq!(c.conn.execute("UPDATE links SET mtime = 100 WHERE file_id = ?1", [id.get()]).unwrap(), 1);
        assert_eq!(c.prior_states(&rows, &[(identity, &a)]).unwrap(), [Some(Prior { size: 10, mtime: 101 })]);
        // Listed, then rewritten by the app before the batch: the row is the newer.
        let prior = listed(&c);
        assert_eq!(prior, Some(Prior { size: 10, mtime: 100 }));
        assert_eq!(
            c.conn.execute("UPDATE links SET size = 12, mtime = 102 WHERE file_id = ?1", [id.get()]).unwrap(),
            1
        );
        assert_eq!(found(&mut c, scan, 10, 100, prior), Recorded::Same);
        assert_eq!(raw::file_size(&c, id), 12);
        // Listed, then imported, retried and a new import version: none is a change on disk.
        let prior = listed(&c);
        fixture::state::stub_analysis_of_all(&c).unwrap();
        let failure =
            Failure { file_id: id, mtime: 102, size: 12, turns: Turns::NONE, error: "no".into(), retry: false };
        assert!(c.record_failures(FilePass::Thumbs, &[failure], 1).unwrap(), "a new failure is recorded");
        c.retry_failures(FilePass::Thumbs).unwrap();
        raw::older_import_version(&c);
        assert_eq!(raw::start_import_version(&c), crate::lifecycle::MarkChange::Raised);
        assert_eq!(found(&mut c, scan, 20, 200, prior), Recorded::Changed);
        assert_eq!(raw::file_size(&c, id), 20);
        // A write into the file in progress: its temp is beside it, and the row is the writer's to change.
        let prior = listed(&c);
        let mounts = fixture::test_mounts(rules);
        fixture::state::queue_finished_copy(&c, id, "rating", 3, &p(rules, r"D:\r\a.jpg.tmp"), &mounts).unwrap();
        assert_eq!(found(&mut c, scan, 30, 300, prior), Recorded::Same);
        assert_eq!(raw::file_size(&c, id), 20);
    }

    under_both_rules!(
        a_walk_changes_a_row_only_as_it_listed_it,
        a_walk_changes_a_row_only_as_it_listed_it_windows,
        a_walk_changes_a_row_only_as_it_listed_it_posix
    );

    // The end of a walk marks in batches of at most `SWEEP_BATCH` files or folders, each a write transaction of its
    // own, so no other writer waits for the whole pass: 25 000 files, and 1 500 folders with nothing to mark.
    #[test]
    fn the_end_of_a_walk_writes_in_short_batches() {
        const FOLDERS: i64 = 1500;
        const FILES: i64 = 25_000;
        let rules = PathRules::Posix;
        let mut c = rooted(rules);
        fixture::state::add_scan(&c, 1, "/r").unwrap();
        for id in 1..=FOLDERS {
            fixture::state::add_folder(&c, id, &format!("/r/f{id}")).unwrap();
        }
        // Volume 1 (serial 1): the POSIX test root's, which the library folder interned first.
        any_rows(
            c.conn.execute("INSERT INTO volumes(id, serial) VALUES (1, 1) ON CONFLICT(serial) DO NOTHING", []).unwrap(),
        );
        fixture::raw::bulk_files(&c, 1, FILES, &format!("(i % {FOLDERS} + 1)"), "CAST(i || '.jpg' AS BLOB)", 1);
        let root = p(rules, r"D:\r");
        let scan = begin(&mut c, &root);
        let holds = WriteHolds::watch();
        assert_eq!(lease(&mut c, scan, &root).mark_missing(&[]).unwrap(), 25_000);
        let held = holds.take();
        // About 1 000 files a batch (a folder's files are marked together): 25 batches, then the sweep.
        assert!((25..=27).contains(&held.len()), "{} holds", held.len());
        assert_eq!(raw::missing_count(&c), FILES);
        // Nothing left to mark: no batch of marks, so the write lock is taken only by the last transaction, which gives the
        // lease back (Phase 3: `mark_missing` reads first and writes only when a row is to be marked).
        let scan = begin(&mut c, &root);
        let holds = WriteHolds::watch();
        assert_eq!(lease(&mut c, scan, &root).mark_missing(&[]).unwrap(), 0);
        assert_eq!(holds.take().len(), 1);
    }

    // The folder's read recognises a listing that matches its row, which the walk then only marks seen; a listing that
    // differs in any compared column is for the batch.
    fn the_folder_read_recognises_a_listing_that_matches_its_row(rules: PathRules) {
        let mut c = rooted(rules);
        let root = p(rules, r"D:\r");
        let scan = begin(&mut c, &root);
        let name = Name::from("a.jpg");
        let ext = Ext::of_name("a.jpg").unwrap();
        let file = |size: u64| ScannedFile {
            identity: FileIdentity::new(1, 7),
            name: &name,
            ext,
            size,
            mtime: 100,
            created: None,
            prior: None,
        };
        let tx = c.tx().unwrap();
        let mut writer = tx.scan_writer(scan, &root).unwrap();
        let folder = writer.folder(&root).unwrap();
        assert_eq!(writer.record_file(&folder, &file(10), &mut crate::test_support::left).unwrap(), Recorded::Changed);
        drop(writer);
        tx.commit().unwrap();
        let rows = c.folder_rows(&root).unwrap();
        assert!(rows.unchanged(&file(10)).is_some(), "the listing matches the row");
        assert!(rows.unchanged(&file(11)).is_none(), "a size change is for the batch");
    }

    under_both_rules!(
        the_folder_read_recognises_a_listing_that_matches_its_row,
        the_folder_read_recognises_a_listing_that_matches_its_row_windows,
        the_folder_read_recognises_a_listing_that_matches_its_row_posix
    );

    // The walk's count is of the rows its set took: a mark the set has already takes nothing, and giving the lease back
    // empties the set and its count together.
    fn the_walks_count_follows_the_rows_its_set_takes(rules: PathRules) {
        let mut c = rooted(rules);
        let root = p(rules, r"D:\r");
        let scan = begin(&mut c, &root);
        lease(&mut c, scan, &root).mark_seen(&fixture_seen(&[(1, true), (2, true), (3, false)])).unwrap();
        assert_eq!((c.seen.seen(), c.seen.fresh()), (3, 2));
        lease(&mut c, scan, &root).mark_seen(&fixture_seen(&[(1, true), (4, false)])).unwrap();
        assert_eq!((c.seen.seen(), c.seen.fresh()), (4, 2), "a row the set has takes nothing");
        ScanLease::new(&mut c, scan, root.clone()).release().unwrap();
        assert_eq!((c.seen.seen(), c.seen.fresh()), (0, 0), "given back: the set and its count are emptied");
    }

    under_both_rules!(
        the_walks_count_follows_the_rows_its_set_takes,
        the_walks_count_follows_the_rows_its_set_takes_windows,
        the_walks_count_follows_the_rows_its_set_takes_posix
    );

    /// Records the new file `name` (identity `file_ref`, volume 1) in `folder` of the walk `scan` of `root`, in its own
    /// batch: a change.
    fn record_in(c: &mut Catalog, scan: ScanId, root: &str, folder: &str, name: &str, file_ref: u64) {
        assert_eq!(
            record_as(c, scan, root, folder, name, file_ref),
            Recorded::Changed,
            "a new file is recorded as a change"
        );
    }

    /// Records the file `name` (identity `file_ref`, volume 1) in `folder` again, as the walk `scan` of `root` lists it
    /// after its record: unchanged, so the same.
    fn record_again_in(c: &mut Catalog, scan: ScanId, root: &str, folder: &str, name: &str, file_ref: u64) {
        assert_eq!(
            record_as(c, scan, root, folder, name, file_ref),
            Recorded::Same,
            "a file that is as it was recorded is the same"
        );
    }

    /// Records the file `name` (identity `file_ref`, volume 1) in `folder` of the walk `scan` of `root`, in its own batch,
    /// and returns what the record was.
    fn record_as(c: &mut Catalog, scan: ScanId, root: &str, folder: &str, name: &str, file_ref: u64) -> Recorded {
        let rules = c.rules();
        let identity = FileIdentity::new(1, file_ref);
        let prior = listed(c, &p(rules, folder), &[(identity, name)]).remove(0);
        let tx = c.tx().unwrap();
        let mut writer = tx.scan_writer(scan, &p(rules, root)).unwrap();
        let folder = writer.folder(&p(rules, folder)).unwrap();
        let ext = Ext::of_name(name).unwrap();
        let name = Name::from(name);
        let file = ScannedFile { identity, name: &name, ext, size: 1, mtime: 1, created: None, prior };
        let recorded = writer.record_file(&folder, &file, &mut crate::test_support::left).unwrap();
        drop(writer);
        tx.commit().unwrap();
        recorded
    }

    /// A write's marks count when its transaction commits: one dropped without a commit (rolled back, as an error leaves
    /// it) counts none, as the rows it marked are gone with it. A new file is fresh on a walk that does not settle, and
    /// only marked on one that does.
    #[test]
    fn a_rolled_back_write_counts_none_of_its_marks() {
        let rules = pg_platform::native::PATH_RULES;
        let mut c = rooted(rules);
        let root = p(rules, r"D:\r");
        let scan = crate::test_support::begin_unsettled(&mut c, &root);
        {
            let tx = c.tx().unwrap();
            let mut writer = tx.scan_writer(scan, &root).unwrap();
            let folder = writer.folder(&root).unwrap();
            let name = Name::from("a.jpg");
            let ext = Ext::of_name("a.jpg").unwrap();
            let file = ScannedFile {
                identity: FileIdentity::new(1, 7),
                name: &name,
                ext,
                size: 10,
                mtime: 100,
                created: None,
                prior: None,
            };
            assert_eq!(writer.record_file(&folder, &file, &mut crate::test_support::left).unwrap(), Recorded::Changed);
            drop(writer);
        }
        assert_eq!((c.seen.seen(), c.seen.fresh()), (0, 0), "rolled back: nothing counted");
        record_in(&mut c, scan, r"D:\r", r"D:\r", "a.jpg", 7);
        assert_eq!((c.seen.seen(), c.seen.fresh()), (1, 1), "committed: the new file is marked, and fresh");
        // A walk of a folder that held no link (one below the library folder) writes it settled: marked, not fresh.
        let settled = begin(&mut c, &p(rules, r"D:\r\s"));
        record_in(&mut c, settled, r"D:\r\s", r"D:\r\s", "a.jpg", 8);
        assert_eq!((c.seen.seen(), c.seen.fresh()), (1, 0), "settled: marked, not fresh");
    }

    /// A walk's batches, its pairing's pages and its sweep's marks are background batches: each begins with the WAL held
    /// under the ceiling (`batch::background_transaction`, D18), so a long walk's WAL stays bounded though the lane
    /// checkpoints only at the end of its round. Each is checked with a ceiling of its own, under the WAL it finds.
    #[test]
    fn a_walks_batches_pairing_and_sweep_hold_the_wal_under_its_ceiling() {
        use crate::batch::with_ceiling;
        let rules = pg_platform::native::PATH_RULES;
        let dir = pg_testkit::run_folder("scratch_catalog", "walk-wal-ceiling").unwrap();
        let mut c = Catalog::prepare(&dir.join("catalog.sqlite"), versions(), rules).unwrap();
        crate::fixture::state::add_folder(&c, 1, &spelled(rules, r"D:\r")).unwrap();
        assert!(c.add_root(&p(rules, r"D:\r")).unwrap());
        let root = p(rules, r"D:\r");
        // The ceiling spans of one ceiling.
        let held_at = |ceiling: u64, records: &[pg_testkit::Captured]| -> usize {
            let ceiling = ceiling.to_string();
            records
                .iter()
                .filter(|r| r.kind == pg_testkit::Kind::Close && r.name == "catalog.wal_ceiling")
                .filter(|r| r.field("ceiling") == Some(ceiling.as_str()))
                .count()
        };

        let first = begin(&mut c, &root);
        let ((), records) =
            pg_testkit::capture(|| with_ceiling(19, || record_in(&mut c, first, r"D:\r", r"D:\r", "a.jpg", 7)));
        assert_eq!(held_at(19, &records), 1, "the walk's batch");
        assert_eq!(lease(&mut c, first, &root).mark_missing(&[]).unwrap(), 0, "the walk saw its one file");

        // D:\r holds a link now: the next walk's new file is the pairing's.
        let second = begin(&mut c, &root);
        record_again_in(&mut c, second, r"D:\r", r"D:\r", "a.jpg", 7);
        record_in(&mut c, second, r"D:\r", r"D:\r", "b.jpg", 8);
        let coverage = crate::pair::Coverage { complete: true, skipped: &[] };
        let (paired, records) =
            pg_testkit::capture(|| with_ceiling(23, || lease(&mut c, second, &root).pair_after_scan(coverage)));
        if let Err(failed) = &paired {
            panic!("the pairing ends: {}", failed.error);
        }
        assert!(held_at(23, &records) >= 1, "the pairing's page");
        assert_eq!(lease(&mut c, second, &root).mark_missing(&[]).unwrap(), 0, "the walk saw both files");

        // A walk that saw neither file: the sweep marks them.
        let third = begin(&mut c, &root);
        let (marked, records) =
            pg_testkit::capture(|| with_ceiling(29, || lease(&mut c, third, &root).mark_missing(&[])));
        assert_eq!(marked.unwrap(), 2);
        assert!(held_at(29, &records) >= 1, "the sweep's marks");
    }

    /// `mark_missing`'s read loop ticks the thread's pulse once per folder it reads: a walk that saw both files, in two
    /// folders, has nothing to mark, and the read alone moves the pulse twice.
    #[test]
    fn mark_missing_reads_move_the_pulse_once_per_folder() {
        let rules = pg_platform::native::PATH_RULES;
        let mut c = rooted(rules);
        let root = p(rules, r"D:\r");
        let scan = begin(&mut c, &root);
        record_in(&mut c, scan, r"D:\r", r"D:\r", "a.jpg", 1);
        record_in(&mut c, scan, r"D:\r", r"D:\r\sub", "b.jpg", 2);
        let pulse = pg_span::current().expect("the test thread has a pulse");
        let before = pulse.loop_progress();
        assert_eq!(lease(&mut c, scan, &root).mark_missing(&[]).unwrap(), 0);
        assert!(pulse.loop_progress() >= before + 2, "{} -> {}", before, pulse.loop_progress());
    }

    /// A link the complete walk did not see is deleted while its file has another present link, and is kept missing when it
    /// is the file's last link (the plan's "A link's `missing`").
    #[test]
    fn a_link_the_walk_did_not_see_is_deleted_or_kept_missing_as_its_files_last() {
        let rules = pg_platform::native::PATH_RULES;
        let mut c = rooted(rules);
        let root = p(rules, r"D:\r");
        let first = begin(&mut c, &root);
        record_in(&mut c, first, r"D:\r", r"D:\r\one", "a.jpg", 42);
        record_in(&mut c, first, r"D:\r", r"D:\r\two", "a.jpg", 42);
        let link_rows =
            |c: &Catalog| -> i64 { c.conn.query_row("SELECT count(*) FROM links", [], |r| r.get(0)).unwrap() };
        let missing_links = |c: &Catalog| -> i64 {
            c.conn.query_row("SELECT count(*) FROM links WHERE missing = 1", [], |r| r.get(0)).unwrap()
        };
        let missing_files = |c: &Catalog| -> i64 {
            c.conn.query_row("SELECT count(*) FROM files WHERE missing = 1", [], |r| r.get(0)).unwrap()
        };
        assert_eq!(link_rows(&c), 2, "one file, two links");

        // The second walk sees the file in `one` only; the link in `two` is not seen by a complete walk.
        let second = begin(&mut c, &root);
        record_again_in(&mut c, second, r"D:\r", r"D:\r\one", "a.jpg", 42);
        let marked = lease(&mut c, second, &root).mark_missing(&[]).unwrap();
        assert_eq!(marked, 0, "a deleted link is not marked");
        assert_eq!(link_rows(&c), 1, "the unseen link goes: its file has a present link");
        assert_eq!((missing_links(&c), missing_files(&c)), (0, 0));

        // A third complete walk sees nothing: the file's last link stays, missing.
        let third = begin(&mut c, &root);
        let marked = lease(&mut c, third, &root).mark_missing(&[]).unwrap();
        assert_eq!(marked, 1, "the file's last link is marked missing");
        assert_eq!(link_rows(&c), 1, "the file's last link is kept");
        assert_eq!((missing_links(&c), missing_files(&c)), (1, 1));
    }

    /// `mark_missing`'s write loop ticks the thread's pulse once per row it marks: a walk that saw neither of two files
    /// marks both, and the pulse moves at least twice.
    #[test]
    fn mark_missing_writes_move_the_pulse_once_per_row() {
        let rules = pg_platform::native::PATH_RULES;
        let mut c = rooted(rules);
        let root = p(rules, r"D:\r");
        let first = begin(&mut c, &root);
        record_in(&mut c, first, r"D:\r", r"D:\r", "a.jpg", 1);
        record_in(&mut c, first, r"D:\r", r"D:\r", "b.jpg", 2);
        let next = begin(&mut c, &root);
        let pulse = pg_span::current().expect("the test thread has a pulse");
        let before = pulse.loop_progress();
        assert_eq!(lease(&mut c, next, &root).mark_missing(&[]).unwrap(), 2);
        assert!(pulse.loop_progress() >= before + 2, "{} -> {}", before, pulse.loop_progress());
    }

    // A walk's set of seen rows goes with its lease: giving the lease back (here, its drop) empties it.
    fn a_lease_given_back_empties_the_walks_set(rules: PathRules) {
        let mut c = rooted(rules);
        let root = p(rules, r"D:\r");
        let scan = begin(&mut c, &root);
        let seen =
            |c: &Catalog| -> i64 { c.conn.query_row("SELECT count(*) FROM temp.scan_seen", [], |r| r.get(0)).unwrap() };
        {
            let lease = ScanLease::new(&mut c, scan, root.clone());
            lease.mark_seen(&fixture_seen(&[(1, false), (2, true)])).unwrap();
        }
        assert_eq!(seen(&c), 0, "the set went with the lease");
    }

    under_both_rules!(
        a_lease_given_back_empties_the_walks_set,
        a_lease_given_back_empties_the_walks_set_windows,
        a_lease_given_back_empties_the_walks_set_posix
    );

    // A connection waits for a locked catalog only as long as its busy timeout, and the error says it was busy.
    #[test]
    fn a_busy_catalog_fails_after_the_busy_timeout_and_says_so() {
        let dir = pg_testkit::run_folder("scratch_catalog", "busy-timeout").unwrap();
        let path = dir.join("catalog.sqlite");
        let rules = pg_platform::native::PATH_RULES;
        let c = Catalog::prepare(&path, versions(), rules).unwrap();
        let holder = raw::on_disk(&path);
        holder.execute_batch("BEGIN IMMEDIATE").unwrap();
        c.set_busy_timeout(Duration::from_millis(100)).unwrap();
        let started = Instant::now();
        let err = c.add_root(&p(rules, r"D:\r")).unwrap_err();
        assert!(err.is_busy(), "{err:#}");
        // The error comes after the busy timeout has run. A lower bound (half the timeout) is what the test proves; an upper
        // bound would depend on the machine's load.
        assert!(started.elapsed() >= Duration::from_millis(50), "{:?}", started.elapsed());
        holder.execute_batch("ROLLBACK").unwrap();
        assert!(c.add_root(&p(rules, r"D:\r")).unwrap());
        drop((c, holder));
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // `remove_root` over a folder of more files than one write batch: every row under it is deleted, the root and the
    // leases of the walks under it go, and the other library folder's files and its walk's lease stay.
    #[test]
    fn removing_a_root_deletes_every_row_of_several_batches_and_leaves_the_others_alone() {
        use crate::types::SWEEP_BATCH;
        use pg_model::ids::{FileId, FolderId};
        let rules = PathRules::Posix;
        let mut c = rooted(rules);
        assert!(c.add_root(&p(rules, r"D:\s")).unwrap());
        crate::fixture::state::add_scan(&c, 1, &spelled(rules, "D:")).unwrap();
        for (id, path) in [(1, r"D:\r"), (2, r"D:\r\sub"), (3, r"D:\s")] {
            crate::fixture::state::add_folder(&c, id, &spelled(rules, path)).unwrap();
        }
        // 2 500 files under D:\r (in it and in D:\r\sub): three batches. 30 under D:\s.
        let under: i64 = 2_500;
        assert!(usize::try_from(under).unwrap() > SWEEP_BATCH);
        let mut files: Vec<fixture::File> = (1..=under)
            .map(|id| {
                let folder = FolderId::new(if id % 5 == 0 { 2 } else { 1 });
                fixture::File::new(FileId::new(id), folder, "a.jpg", 10, 100)
            })
            .collect();
        files.extend(
            (under + 1..=under + 30).map(|id| fixture::File::new(FileId::new(id), FolderId::new(3), "b.jpg", 10, 100)),
        );
        fixture::insert(&c, &files).unwrap();
        let (r, sub, s) = (p(rules, r"D:\r"), p(rules, r"D:\r\sub"), p(rules, r"D:\s"));
        let walks = [begin(&mut c, &r), begin(&mut c, &sub), begin(&mut c, &s)];
        let held: i64 = c.conn.query_row("SELECT count(*) FROM scan_leases", [], |r| r.get(0)).unwrap();
        assert_eq!(held, i64::try_from(walks.len()).unwrap(), "a lease for each walk begun");
        let root = c.root_id(&r).unwrap().unwrap();
        assert_eq!(c.remove_root(root).unwrap(), Some(2_500), "every file under the root is hidden");
        assert!(c.root_id(&r).unwrap().is_none(), "the root is gone");
        assert!(c.root_id(&s).unwrap().is_some(), "the other root stays");
        assert_eq!(raw::missing_count(&c), 0, "deleted: no hidden row of the removed folder is left");
        let rows: i64 = c.conn.query_row("SELECT count(*) FROM files", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 30, "the other root's files are the only rows");
        let present: Vec<i64> =
            crate::fixture::state::present_files(&c).unwrap().iter().map(|(id, _)| id.get()).collect();
        assert_eq!(present.len(), 30, "the other root's files are as they were");
        assert!(present.iter().all(|&id| id > under), "{present:?}");
        let leases: i64 = c.conn.query_row("SELECT count(*) FROM scan_leases", [], |r| r.get(0)).unwrap();
        assert_eq!(leases, 1, "the walks of the removed folder and under it lost their leases; the other root's stays");
        assert!(matches!(c.begin_scan(&r).err(), Some(Error::RootRemoved { .. })), "no library folder holds it now");
        assert!(matches!(c.begin_scan(&s).err(), Some(Error::ScanBusy { .. })), "the other root's lease stays");
    }

    /// The end of a walk as it was before the sweep was paged (the oracle of [`ScanLease::mark_missing`]): the unseen rows of
    /// the folders the walk listed, read in one snapshot as a `Vec`, then marked in batches of `SWEEP_BATCH`, then the ledger's
    /// sweep in one transaction, with the skipped set in RAM (`skipped_folders`). Returns the rows marked; gives the lease back.
    fn reference_mark_missing(lease: &ScanLease<'_>, skipped: &[Skip]) -> u64 {
        let (rules, scan) = (lease.rules, lease.id());
        let root = lease.root().clone();
        let held = lease.held();
        let conn = &lease.conn;
        let snapshot = conn.unchecked_transaction().unwrap();
        let skipped_set = skipped_folders(&snapshot, rules, skipped).unwrap();
        let folders: Vec<i64> =
            folders_under(&snapshot, rules, &root).unwrap().into_iter().filter(|f| !skipped_set.contains(f)).collect();
        let mut unseen = Vec::new();
        {
            let mut read =
                snapshot.prepare_cached(&format!("SELECT id FROM links WHERE {}", super::FOLDER_UNSEEN)).unwrap();
            for folder in &folders {
                for id in read.query_map([folder], |r| r.get::<_, i64>(0)).unwrap() {
                    unseen.push((id.unwrap(), *folder));
                }
            }
        }
        snapshot.commit().unwrap();
        let mut marked: u64 = 0;
        for batch in unseen.chunks(SWEEP_BATCH) {
            let tx = write_transaction(conn).unwrap();
            held.hold(&tx).unwrap();
            {
                // A link whose file has another present link goes; a file's last present link is marked missing.
                let mut delete = tx.prepare_cached(super::DELETE_UNSEEN).unwrap();
                let mut mark = tx.prepare_cached(super::MARK_MISSING).unwrap();
                for &(id, folder) in batch {
                    if delete.execute(params![id, folder]).unwrap() == 0 {
                        marked += pg_model::num::count_u64(mark.execute(params![id, folder]).unwrap());
                    }
                }
            }
            tx.commit().unwrap();
        }
        let under = under_params(rules, &root);
        let ledger: Vec<(i64, Vec<u8>, i64)> = {
            let mut read = conn
                .prepare(
                    "SELECT ff.id, f.path_key, ff.walk FROM folder_failures ff JOIN folders f ON f.id = ff.folder_id
                     WHERE f.path_key >= ?1 AND (?2 IS NULL OR f.path_key < ?2) AND ff.walk < ?3 ORDER BY f.path_key",
                )
                .unwrap();
            read.query_map(params![under.key, under.upper, scan.get()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let subtrees: Vec<Subtree> = skipped
            .iter()
            .filter(|s| matches!(s.reason, SkipReason::Unreadable | SkipReason::RefusedMount))
            .map(|s| under_params(rules, &s.location))
            .collect();
        let tx = write_transaction(conn).unwrap();
        held.hold(&tx).unwrap();
        for (id, key, _) in ledger {
            let below = subtrees.iter().any(|s| key > s.key && s.upper.as_ref().is_none_or(|u| key < *u));
            if !below {
                let deleted = tx.execute("DELETE FROM folder_failures WHERE id = ?1", [id]).unwrap();
                assert_eq!(deleted, 1, "a ledger row the walk read");
            }
        }
        let released = tx.execute("DELETE FROM scan_leases WHERE id = ?1", [scan.get()]).unwrap();
        assert_eq!(released, 1, "the walk's lease");
        any_rows(tx.execute("DELETE FROM temp.scan_seen", []).unwrap());
        tx.commit().unwrap();
        lease.seen.reset();
        marked
    }

    /// Records `folder` in the folder ledger as the walk `walk` found it, as the walk's writer does (`FOLDER_FAILED`).
    fn record_failure(c: &Catalog, rules: PathRules, folder: &Location, failure: FolderFailure, walk: i64) {
        let root = covering_root(&c.conn, rules, folder).unwrap().expect("a library folder holds it");
        let (folder_id, _) = crate::tree::ensure_place(&c.conn, rules, folder).unwrap();
        let written = c
            .conn
            .execute(FOLDER_FAILED, params![root.id.get(), folder_id, failure.key(), "access is denied", walk])
            .unwrap();
        assert_eq!(written, 1);
    }

    /// The library of the sweep's tests: `D:\r` (`rooted`), `D:\rr`, `E:\s` and `\\srv\share\u` as library folders, with
    /// folders in each (a name that is a prefix of another's, a nested one), three files in every folder, and the walk
    /// `walk_root`, begun, which has seen every third file (by id). `skips` is its skip list, a folder and its reason, and its
    /// ledger rows are the walk's writes for the failures among them; `old` are folder rows an earlier walk (`walk` 0) left.
    /// The same each time it is built.
    fn scenario(
        rules: PathRules,
        walk_root: &str,
        skips: &[(&str, SkipReason)],
        old: &[&str],
    ) -> (Catalog, ScanId, Location, Vec<Skip>) {
        let mut c = rooted(rules);
        for root in [r"D:\rr", r"E:\s", r"\\srv\share\u"] {
            assert!(c.add_root(&p(rules, root)).unwrap());
        }
        let folders = [
            (1, r"D:\r"),
            (2, r"D:\r\x"),
            (3, r"D:\r\x\y"),
            (4, r"D:\r\xx"),
            (5, r"D:\r\z"),
            (6, r"D:\r\z\w"),
            (7, r"D:\rr"),
            (8, r"D:\rr\x"),
            (9, r"E:\s"),
            (10, r"E:\s\x"),
            (11, r"\\srv\share\u"),
            (12, r"\\srv\share\u\x"),
            (13, r"\\srv\share\u\xx"),
        ];
        for (id, text) in folders {
            state::add_folder(&c, id, &spelled(rules, text)).unwrap();
        }
        let names: [&'static str; 3] = ["a.jpg", "b.jpg", "c.jpg"];
        let mut files = Vec::new();
        let mut next: i64 = 1;
        for (folder, _) in folders {
            for name in names {
                files.push(File::new(FileId::new(next), FolderId::new(folder), name, 10, 100));
                next += 1;
            }
        }
        fixture::insert(&c, &files).unwrap();
        let root = p(rules, walk_root);
        let scan = begin(&mut c, &root);
        let seen: Vec<(i64, bool)> = (1..next).filter(|id| id % 3 == 1).map(|id| (id, false)).collect();
        lease(&mut c, scan, &root).mark_seen(&fixture_seen(&seen)).unwrap();
        let mut skip = Vec::new();
        for &(text, reason) in skips {
            let path = p(rules, text);
            skip.push(Skip { location: path.clone(), reason });
            if reason != SkipReason::Reparse {
                let failure = match reason {
                    SkipReason::RefusedMount => FolderFailure::MountRefused,
                    _ => FolderFailure::Unreadable,
                };
                record_failure(&c, rules, &path, failure, scan.get());
            }
        }
        for text in old {
            record_failure(&c, rules, &p(rules, text), FolderFailure::Unreadable, 0);
        }
        (c, scan, root, skip)
    }

    /// The present flag of every file, by id.
    fn missing_flags(c: &Catalog) -> Vec<(i64, i64)> {
        raw::rows_of(c, "SELECT id, missing FROM files ORDER BY id", [], |r| Ok((r.get(0)?, r.get(1)?)))
    }

    /// The folder ledger's rows: the path key, the reason and the walk that last saw each.
    fn ledger_rows(c: &Catalog) -> Vec<(Vec<u8>, String, i64)> {
        raw::rows_of(
            c,
            "SELECT f.path_key, ff.reason, ff.walk FROM folder_failures ff
             JOIN folders f ON f.id = ff.folder_id ORDER BY f.path_key",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
    }

    /// The paged sweep marks what the in-RAM oracle marks, and resolves the ledger as it does, for every root shape (a drive,
    /// a folder nested under a library folder, a sibling name, UNC) and every kind of skip (unreadable, mount-refused,
    /// reparse, and one nested under another).
    #[test]
    fn mark_missing_equals_the_reference_on_nested_sibling_unc_and_drive_roots() {
        use SkipReason::{RefusedMount, Reparse, Unreadable};
        /// A case: a root, the folders the walk skipped (with the reason of each), and the paths to test.
        type Case<'a> = (&'a str, &'a [(&'a str, SkipReason)], &'a [&'a str]);
        let cases: [Case<'_>; 6] = [
            (
                r"D:\r",
                &[(r"D:\r\x", Unreadable), (r"D:\r\x\y", RefusedMount), (r"D:\r\xx", Reparse)],
                &[r"D:\r\x\y\q", r"D:\r\z", r"D:\r\xx\q", r"D:\r\x\y\w"],
            ),
            (r"D:\r\x", &[(r"D:\r\x\y", Unreadable)], &[r"D:\r\x\y\q", r"D:\r\x\zz"]),
            (r"D:\rr", &[(r"D:\rr\x", Reparse)], &[r"D:\rr\x\q"]),
            (r"E:\s", &[(r"E:\s\x", RefusedMount)], &[r"E:\s\x\q"]),
            (
                r"\\srv\share\u",
                &[(r"\\srv\share\u\x", Unreadable), (r"\\srv\share\u\xx", Reparse)],
                &[r"\\srv\share\u\x\q"],
            ),
            (r"\\srv\share\u\x", &[], &[r"\\srv\share\u\x\q"]),
        ];
        for rules in [PathRules::Windows, PathRules::Posix] {
            for (root, skips, old) in cases {
                let (mut want, scan, path, skipped) = scenario(rules, root, skips, old);
                let reference = reference_mark_missing(&lease(&mut want, scan, &path), &skipped);
                let (mut got, scan, path, skipped) = scenario(rules, root, skips, old);
                let marked = lease(&mut got, scan, &path).mark_missing(&skipped).unwrap();
                assert_eq!(marked, reference, "{rules:?} walk {root}: the marks");
                assert_eq!(missing_flags(&got), missing_flags(&want), "{rules:?} walk {root}: the rows");
                assert_eq!(ledger_rows(&got), ledger_rows(&want), "{rules:?} walk {root}: the ledger");
            }
        }
    }

    /// A reparse folder is swept by neither pass: the rows under it stay as they are (the walk did not look there), no ledger
    /// row says it failed, and the ledger's older rows below it go, since a reparse folder spares nothing.
    #[test]
    fn a_reparse_folder_is_not_swept() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let (mut c, scan, path, skipped) =
                scenario(rules, r"D:\r", &[(r"D:\r\xx", SkipReason::Reparse)], &[r"D:\r\xx\q"]);
            let marked = lease(&mut c, scan, &path).mark_missing(&skipped).unwrap();
            assert!(marked > 0, "{rules:?}: the other folders' unseen rows are marked");
            let in_reparse: i64 = c
                .conn
                .query_row("SELECT count(*) FROM links WHERE folder_id = 4 AND missing = 0", [], |r| r.get(0))
                .unwrap();
            assert_eq!(in_reparse, 3, "{rules:?}: the reparse folder's rows stay present");
            let rows: i64 = c.conn.query_row("SELECT count(*) FROM folder_failures", [], |r| r.get(0)).unwrap();
            assert_eq!(rows, 0, "{rules:?}: no ledger row for the reparse folder, and the old one below it is gone");
        }
    }

    /// A folder of 25 000 rows is swept a page at a time: the rows are read a page (`SWEEP_BATCH`) at a time and written in
    /// batches of one page, so the marks take about 25 write transactions, and the lease's last one.
    #[test]
    fn a_single_folder_of_25000_rows_is_swept_in_pages() {
        const FILES: i64 = 25_000;
        let rules = PathRules::Posix;
        let mut c = rooted(rules);
        state::add_folder(&c, 1, &spelled(rules, r"D:\r")).unwrap();
        // Volume 1 (serial 1): the POSIX test root's, which the library folder interned first.
        any_rows(
            c.conn.execute("INSERT INTO volumes(id, serial) VALUES (1, 1) ON CONFLICT(serial) DO NOTHING", []).unwrap(),
        );
        crate::fixture::raw::bulk_files(&c, 1, FILES, "1", "CAST(i || '.jpg' AS BLOB)", 1);
        let root = p(rules, r"D:\r");
        let scan = begin(&mut c, &root);
        let holds = WriteHolds::watch();
        assert_eq!(lease(&mut c, scan, &root).mark_missing(&[]).unwrap(), 25_000);
        let held = holds.take();
        assert!((25..=27).contains(&held.len()), "{} holds", held.len());
        assert_eq!(raw::missing_count(&c), FILES);
        let folders: i64 = c.conn.query_row("SELECT count(*) FROM folders", [], |r| r.get(0)).unwrap();
        // The volume's root (the tree's place above the library folder) and the one library folder.
        assert_eq!(folders, 2, "the folders are the sweep's folder pages: the root and the library folder");
    }

    #[test]
    fn name_volume_counts_the_rows_it_changed_and_never_erases_a_stored_name() {
        let c = rooted(PathRules::Windows);
        let guid = r"\\?\Volume{a}\";
        // No row for the volume yet: nothing to name, and the caller retries once there is one.
        assert_eq!(c.name_volume(7, Some("Photos"), guid).unwrap(), 0, "no row: nothing changes");
        let id = crate::types::volume_id(&c.conn, 7).unwrap();
        assert_eq!(crate::types::volume_id(&c.conn, 7).unwrap(), id, "a serial is interned to one id");
        assert_eq!(c.name_volume(7, Some("Photos"), guid).unwrap(), 1, "the new name is one changed row");
        assert_eq!(c.name_volume(7, Some("Photos"), guid).unwrap(), 0, "the same name again changes nothing");
        // A label that could not be read, and a GUID path not known, keep what is stored.
        assert_eq!(c.name_volume(7, None, "").unwrap(), 0, "an unreadable label and an unknown GUID erase nothing");
        let record = c.volume_records().unwrap().into_iter().find(|r| r.serial == 7).unwrap();
        assert_eq!((record.serial, record.label.as_str(), record.guid_path.as_str()), (7, "Photos", guid));
        // A new label with the GUID unknown: the label changes, the GUID stays.
        assert_eq!(c.name_volume(7, Some("Backup"), "").unwrap(), 1);
        let record = c.volume_records().unwrap().into_iter().find(|r| r.serial == 7).unwrap();
        assert_eq!((record.label.as_str(), record.guid_path.as_str()), ("Backup", guid));
        // An empty label that was read (the disk has none) is a name: it is kept as empty.
        assert_eq!(c.name_volume(7, Some(""), "").unwrap(), 1);
        assert_eq!(c.volume_records().unwrap().into_iter().find(|r| r.serial == 7).unwrap().label, "");
    }
}
