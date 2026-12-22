//! The writes of the scan, of the import (analyses, failures and the ratings they carry), of the borders pass and of
//! the passes' failure ledger. Each writer borrows the transaction it is made in, so it is dropped before that commits.
//! The ledger's set-based writes are functions over a connection ([`record_failures_on`], [`clear_failures_on`]), which
//! `Catalog::record_failures`/`clear_failures` run in a transaction of their own and the [`LedgerWriter`] in its
//! caller's. Uses `types`, `ledger::failure`, `error`, the lease (`HeldLease`, the scan's hold), `current` (whether a file
//! is current) and `lifecycle` (the held extensions); its SQL macros are from `sql`.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use rusqlite::types::Value;
use rusqlite::{CachedStatement, Connection, OptionalExtension, Statement, Transaction, params};

use pg_model::analysis::{Analysis, FileHash, ImageHashes, ThumbHash};
use pg_model::detection::Detection;
use pg_model::grid::Entry;
use pg_model::ids::{FileId, FileIdentity, FolderId, ScanId};
use pg_model::location::Location;
use pg_model::name::Name;
use pg_model::notice::FilePass;
use pg_model::rating::Rating;
use pg_model::rules::PathRules;
use pg_model::versions::PLACEHOLDER_VERSION;

use crate::convert::identity_to_sql;
use crate::error::{Error, Result, at_most_one_row, one_row};
use crate::ledger::failure::{Failure, kept_error};
use crate::seen_count::{Marks, SETTLED};
use crate::tree;
use crate::types::PairingWork;
use crate::types::{
    DELETE_FILE_RATING, DELETE_RATING, DELETE_SIDES, FOLDER_FAILED, Folder, Hit, HitLink, Recorded, SET_FILE_RATING,
    SET_RATING, ScannedFile, SeenRow, Subtree, WorkItem, covering_root, under_params,
};
use pg_model::ledger::FolderFailure;
use pg_span::Class;

// The passes' writes: one writer per transaction. The statements are cached on the connection (`prepare_cached`; the
// connection's cache is sized to hold them all, `schema::register`), so a writer made for each batch reuses them rather
// than preparing them again. A writer borrows its transaction, so it is dropped before the transaction commits.

/// The batch's new rows, held by its transaction as the scan writer stages them ([`Stage`]) and written when the
/// transaction commits ([`flush_staged`], called by `Tx::commit`): the stage goes to the walk's `temp.scan_new`
/// ([`crate::roots::ensure_seen`]) in multi-row inserts ([`STAGE_ROWS`]), then one `INSERT … SELECT` of the new files and
/// one of the new links, so a batch is one statement (and one statement journal) per table, the triggers included, not two
/// per new file. A staged row is a new file at its first link (`new_file` 1), or another link of a file (`new_file` 0): a
/// known file's, or one staged earlier in the batch (a second name of a new file). Its file is found by its identity
/// (`volume`, the interned id, and `file_ref`) when its link is written. The columns, in the order a row binds them
/// ([`StagedRow::bind`]); the rows' parameters follow.
const STAGE_INTO: &str =
    "INSERT INTO temp.scan_new(new_file, volume, file_ref, created, kind, folder_id, mid, name, ext, size, mtime, change)
     VALUES ";
/// One staged row's parameters in a stage insert ([`STAGE_INTO`]), and how many they are.
const STAGE_ROW: &str = "(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
const STAGE_PARAMS: usize = 12;
/// The rows of the stage's inserts, largest first: a batch's rows go in inserts of 64, the rest in inserts of 8, then in
/// inserts of one. Three cached statements, a statement per 64 rows where it was one per row, and each under the 999
/// parameters an older SQLite binds at most (64 rows of 12 are 768).
const STAGE_ROWS: [usize; 3] = [64, 8, 1];

/// The stage insert of `rows` rows ([`STAGE_INTO`]).
fn stage_insert(rows: usize) -> String {
    format!("{STAGE_INTO}{}", vec![STAGE_ROW; rows].join(", "))
}

/// A transaction's staged new rows ([`STAGE_INTO`]), held in memory until it commits: the scan writers made in it stage
/// here ([`ScanWriter::record_file`]), `Tx::commit` writes them ([`flush_staged`]), and a dropped transaction drops them
/// with the rest. A transaction is one batch of the walk, so the stage is bounded by the batch, never by the library (a
/// folder of a million files is several batches, each committed with its own stage).
#[derive(Debug, Default)]
pub(crate) struct Stage {
    /// The rows, in the order they were staged: the order the inserts keep (`temp.scan_new.n`), and so the new files'
    /// and links' ids.
    rows: Vec<StagedRow>,
    /// The identities staged as new files, `(volume, file_ref)` with the volume interned: a later name of one in the
    /// batch is a link of it ([`Staging::is_staged`]). Only this transaction's rows are staged, so the set is exactly
    /// what `temp.scan_new`'s new files would be while the batch is written.
    new_files: BTreeSet<(i64, i64)>,
    /// The stored serials of the interned volumes the rows are on, for the trace stream's link of each new file's
    /// identity to its id (`link_identity`). One or a few per batch.
    serials: BTreeMap<i64, i64>,
    /// The oracle of the tests: the stage written as the writer wrote it before (each row inserted, and each new row
    /// marked seen, by a statement of its own), to compare the set-based write with.
    #[cfg(test)]
    row_by_row: bool,
}

impl Stage {
    /// Whether nothing was staged.
    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The stage is written row by row when its transaction commits (`row_by_row`, the tests' oracle).
    #[cfg(test)]
    pub(crate) fn row_by_row(&mut self) {
        self.row_by_row = true;
    }
}

/// A staged new row: `temp.scan_new`'s columns ([`STAGE_INTO`]).
#[derive(Debug)]
struct StagedRow {
    new_file: bool,
    volume: i64,
    file_ref: i64,
    created: Option<i64>,
    kind: i64,
    folder_id: i64,
    mid: i64,
    name: Box<[u8]>,
    ext: i64,
    size: u64,
    mtime: i64,
    change: i64,
}

impl StagedRow {
    /// Binds the row's columns, in [`STAGE_INTO`]'s order, to `insert`'s parameters from `first` (counted from 1).
    fn bind(&self, insert: &mut Statement<'_>, first: usize) -> rusqlite::Result<()> {
        insert.raw_bind_parameter(first, self.new_file)?;
        insert.raw_bind_parameter(first + 1, self.volume)?;
        insert.raw_bind_parameter(first + 2, self.file_ref)?;
        insert.raw_bind_parameter(first + 3, self.created)?;
        insert.raw_bind_parameter(first + 4, self.kind)?;
        insert.raw_bind_parameter(first + 5, self.folder_id)?;
        insert.raw_bind_parameter(first + 6, self.mid)?;
        insert.raw_bind_parameter(first + 7, &*self.name)?;
        insert.raw_bind_parameter(first + 8, self.ext)?;
        insert.raw_bind_parameter(first + 9, self.size)?;
        insert.raw_bind_parameter(first + 10, self.mtime)?;
        insert.raw_bind_parameter(first + 11, self.change)?;
        Ok(())
    }
}

/// Writes the staged `rows` to `temp.scan_new`, in their order: inserts of [`STAGE_ROWS`] rows, the largest that fit.
fn write_stage(conn: &Connection, rows: &[StagedRow]) -> Result<()> {
    let mut rest = rows;
    for size in STAGE_ROWS {
        if rest.len() < size {
            continue;
        }
        let mut insert = conn.prepare_cached(&stage_insert(size))?;
        let chunks = rest.chunks_exact(size);
        let tail = chunks.remainder();
        for chunk in chunks {
            for (k, row) in chunk.iter().enumerate() {
                row.bind(&mut insert, k * STAGE_PARAMS + 1)?;
            }
            // The statement inserts all of the chunk's rows or fails: its count is checked.
            let inserted = insert.raw_execute()?;
            if inserted != size {
                return Err(Error::Invalid(format!("{inserted} staged rows were written, {size} were expected")));
            }
        }
        rest = tail;
    }
    Ok(())
}

/// The staged new files (`temp.scan_new`): each unpaired (the pairing at the end of the scan decides what it is) or
/// settled by the walk's rule (`seen_count::Settling::params`: `?1` whether any row settles, then one whose first link's
/// folder is above `?2`, on the volume `?3` or any when NULL); pending (no analysis, so due), changed at their batch's
/// number, which the insert sets itself (no trigger does), and at their first content generation. The identities were
/// looked up in this transaction, so the insert cannot conflict. A file's values are its first link's, which the link's
/// insert then keeps (`links_file_inserted`). The new ids come back, each with whether it is unpaired, for the walk's
/// marks and the trace stream.
const FLUSH_FILES: &str =
    "INSERT INTO files(volume, file_ref, created, kind, size, mtime, unpaired, pending, seq, changed, content_gen)
     SELECT volume, file_ref, created, kind, size, mtime,
            NOT (?1 AND folder_id > ?2 AND (?3 IS NULL OR volume = ?3)), 1, change, change, 1
     FROM temp.scan_new WHERE new_file = 1
     ORDER BY n
     RETURNING id, volume, file_ref, unpaired";
/// The staged links, each of the file its identity names now (a new file's row is written by `FLUSH_FILES` first). Another
/// file's link that holds the same name stays until the walk's sweep, which the pairing's replacement tier reads first.
macro_rules! flush_links {
    () => {
        "INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, created, missing, changed)
         SELECT f.id, s.folder_id, s.mid, s.name, s.ext, s.size, s.mtime, s.created, 0, s.change
         FROM temp.scan_new s CROSS JOIN files f ON f.volume = s.volume AND f.file_ref = s.file_ref
         ORDER BY s.n"
    };
}
const FLUSH_LINKS: &str = flush_links!();
/// The largest link id before the batch's links are written (NULL for none): theirs are the ids above it (see
/// `MARK_LINKS`). A bare `max` of the rowid, so SQLite reads it from the table's last row, not by a scan.
const LAST_LINK: &str = "SELECT max(id) FROM links";
/// The walk's marks of the batch's new files (`?1`, ids `FLUSH_FILES` returned, as a `rarray`), each `?2` (fresh, or
/// [`SETTLED`]): one statement for the batch's unpaired files and one for its settled ones. `INSERT OR IGNORE` takes no
/// id the set has, so its count of rows is the sum of the row-by-row marks' counts.
const MARK_FILES: &str = "INSERT OR IGNORE INTO temp.scan_seen(id, unpaired) SELECT value, ?2 FROM rarray(?1)";
/// The walk's marks of the batch's new links: the links above `?1` ([`LAST_LINK`], read just before `FLUSH_LINKS`). Exact,
/// without the ids coming back: `links.id` is AUTOINCREMENT, so a new id is above every id the table held, and the batch's
/// transaction is the catalog's only writer and inserts no other link between the read and the mark (no trigger inserts
/// one). One range of the table's rowid, one statement.
const MARK_LINKS: &str = "INSERT OR IGNORE INTO temp.scan_seen_links(id) SELECT id FROM links WHERE id > ?1";

/// Writes the batch's staged rows (`stage`), on the transaction that staged them, and marks them seen by the walk: the new
/// files (each unpaired, or settled by the transaction's rule, `Marks::settling`, as `FLUSH_FILES` returned it) and every
/// new link, set-based (`MARK_FILES` once for the unpaired files and once for the settled ones, `MARK_LINKS`); a known
/// file's own mark was made when its link was staged. `temp.scan_new` is emptied. `marks` counts the files the set took,
/// as the transaction's other marks are counted.
///
/// Each statement is named for the watchdog (`in_statement`: the two inserts run the tables' triggers over the whole
/// batch). Each new file's identity is linked to its new id in the trace stream (`pg_span::link_units`), so a file the
/// scan traced by its identity is followed by its id from here on.
pub(crate) fn flush_staged(conn: &Connection, marks: &Marks, stage: &Stage) -> Result<()> {
    #[cfg(test)]
    if stage.row_by_row {
        return flush_row_by_row(conn, marks, stage);
    }
    {
        let _statement = pg_span::in_statement("scan.flush_stage");
        write_stage(conn, &stage.rows)?;
    }
    let (settles, above, volume) = marks.settling().params();
    let files: Vec<(i64, i64, i64, bool)> = {
        let _statement = pg_span::in_statement("scan.flush_files");
        conn.prepare_cached(FLUSH_FILES)?
            .query_map(params![settles, above, volume], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let last_link: i64 = conn.prepare_cached(LAST_LINK)?.query_row([], |r| r.get::<_, Option<i64>>(0))?.unwrap_or(0);
    {
        let _statement = pg_span::in_statement("scan.flush_links");
        conn.execute_batch(FLUSH_LINKS)?;
    }
    {
        let _statement = pg_span::in_statement("scan.flush_seen");
        let (mut fresh, mut settled) = (Vec::new(), Vec::new());
        for &(file, _, _, unpaired) in &files {
            let ids = if unpaired { &mut fresh } else { &mut settled };
            ids.push(Value::Integer(file));
        }
        let mut mark = conn.prepare_cached(MARK_FILES)?;
        for (ids, unpaired) in [(fresh, true), (settled, false)] {
            if !ids.is_empty() {
                let value = if unpaired { 1 } else { SETTLED };
                marks.count(mark.execute((Rc::new(ids), value))?, unpaired);
            }
        }
        // The links' marks are not counted into `marks` (the batch's counts are the files'): the count is logged.
        let linked = conn.prepare_cached(MARK_LINKS)?.execute([last_link])?;
        tracing::debug!(linked, "scan.flush.links_marked");
    }
    for (file, volume, file_ref, _) in files {
        // Every staged row's volume has its serial in the stage.
        if let Some(&serial) = stage.serials.get(&volume) {
            link_identity(serial, file_ref, file);
        }
    }
    {
        let _statement = pg_span::in_statement("DELETE FROM temp.scan_new");
        conn.execute_batch("DELETE FROM temp.scan_new")?;
    }
    Ok(())
}

/// The tests' oracle of [`flush_staged`] (`Stage::row_by_row`): the stage written as the writer wrote it before, each row
/// inserted by a statement of its own, the inserts' ids returned, and each new row marked seen by a statement of its own.
/// Whether each new row is settled is checked against the walk's rule written again in Rust (`Settling::settles`, on the
/// staged row's folder and volume).
#[cfg(test)]
fn flush_row_by_row(conn: &Connection, marks: &Marks, stage: &Stage) -> Result<()> {
    let mut insert = conn.prepare_cached(&stage_insert(1))?;
    for row in &stage.rows {
        row.bind(&mut insert, 1)?;
        one_row(insert.raw_execute()?, "a staged row")?;
    }
    let settling = marks.settling();
    let (settles, above, volume) = settling.params();
    let files: Vec<(i64, i64, i64, bool)> = conn
        .prepare_cached(FLUSH_FILES)?
        .query_map(params![settles, above, volume], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for &(_, volume, file_ref, unpaired) in &files {
        let row = stage.rows.iter().find(|row| row.new_file && row.volume == volume && row.file_ref == file_ref);
        let Some(row) = row else {
            return Err(Error::Invalid(format!("a new file {file_ref:?} of volume {volume} is not staged")));
        };
        let expected = !settling.settles(row.folder_id, row.volume);
        if unpaired != expected {
            return Err(Error::Invalid(format!(
                "{row:?} under {settling:?}: unpaired {unpaired}, expected {expected}"
            )));
        }
    }
    let links: Vec<i64> = conn
        .prepare_cached(concat!(flush_links!(), " RETURNING id"))?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut seen = conn.prepare_cached("INSERT OR IGNORE INTO temp.scan_seen(id, unpaired) VALUES (?1, ?2)")?;
    for (file, _, _, unpaired) in files {
        marks.count(seen.execute([file, if unpaired { 1 } else { SETTLED }])?, unpaired);
    }
    let mut seen_link = conn.prepare_cached("INSERT OR IGNORE INTO temp.scan_seen_links(id) VALUES (?1)")?;
    for link in links {
        // A new link is not marked yet: each insert marks exactly one row.
        one_row(seen_link.execute([link])?, "a new link marked seen")?;
    }
    conn.execute_batch("DELETE FROM temp.scan_new")?;
    Ok(())
}

/// Un-settles the rows this settling walk wrote settled (marked [`SETTLED`] in its set): unpaired again and fresh in
/// the set, as a walk that does not settle would have written them, counted in `marks`, whose transaction writes its new
/// rows unpaired from here (and the walk from its commit). A pass over the walk's set, once a walk: a settling walk
/// displaces a row only when a file it listed is listed again with another creation time.
fn unsettle(conn: &Connection, marks: &Marks) -> Result<()> {
    let _tag = pg_dbfile::write_tag("scan.unsettle");
    let _statement = pg_span::in_statement("scan.unsettle");
    // The files un-settled are logged; the walk's marks are counted from the set, below.
    let files = pg_dbfile::execute_write(
        conn,
        "UPDATE files SET unpaired = 1 WHERE unpaired = 0 AND id IN (SELECT id FROM temp.scan_seen WHERE unpaired = ?1)",
        [SETTLED],
    )?;
    let rows = conn.execute("UPDATE temp.scan_seen SET unpaired = 1 WHERE unpaired = ?1", [SETTLED])?;
    tracing::debug!(files, rows, "scan.unsettle");
    marks.unsettle(rows);
    Ok(())
}

/// Links a file's identity (its volume's serial and its reference, as stored) to its catalog id in the trace stream: one
/// trace record, within a file's budget.
fn link_identity(serial: i64, file_ref: i64, file: i64) {
    pg_span::link_units(
        pg_span::Unit::Identity { volume: serial.cast_unsigned(), file_ref: file_ref.cast_unsigned() },
        pg_span::Unit::File(file.cast_unsigned()),
    );
}

/// The scan writer's side of its transaction's [`Stage`] ([`ScanWriter::record_file`]): staging a row is a push, and no
/// statement runs until the transaction commits.
struct Staging<'tx> {
    stage: &'tx RefCell<Stage>,
    /// The new files and the new links this writer staged, for the batch's record ([`ScanWriter::staged_counts`]).
    files: u64,
    links: u64,
}

/// A volume as the writer names it: its stored serial (`identity_to_sql`) and its interned id ([`Volumes::id`]).
#[derive(Clone, Copy)]
struct Volume {
    serial: i64,
    id: i64,
}

impl Staging<'_> {
    /// Stages a new file (`new_file`) at its first link at `folder`, or a new link of a file already there or staged, at
    /// the batch's change number `change` ([`change_number`]).
    fn stage(&mut self, new_file: bool, f: &ScannedFile, folder: &Folder, volume: Volume, change: i64) {
        self.files = self.files.saturating_add(u64::from(new_file));
        self.links = self.links.saturating_add(1);
        let file_ref = identity_to_sql(f.identity.file_index);
        let mut stage = self.stage.borrow_mut();
        if new_file {
            stage.new_files.extend([(volume.id, file_ref)]);
        }
        // A volume's serial is the same for each of its rows, so the entry is written with it.
        stage.serials.extend([(volume.id, volume.serial)]);
        stage.rows.push(StagedRow {
            new_file,
            volume: volume.id,
            file_ref,
            created: f.created,
            kind: f.ext.kind().code(),
            folder_id: folder.id.get(),
            mid: folder.mid,
            name: f.name.as_bytes().into(),
            ext: f.ext.code(),
            size: f.size,
            mtime: f.mtime,
            change,
        });
    }

    /// Whether the identity (`volume` interned) is staged as a new file in this batch.
    fn is_staged(&self, volume: Volume, f: &ScannedFile) -> bool {
        self.stage.borrow().new_files.contains(&(volume.id, identity_to_sql(f.identity.file_index)))
    }
}

/// The file's links go missing first (the file follows them, `links_file_updated`, as the CHECK on `files` needs of a row
/// with no identity), then the file loses its identity. A tagged write (`scan.displace`).
const DISPLACE_LINKS: &str = "UPDATE links SET missing = 1 WHERE file_id = ?1 AND missing = 0";
const DISPLACE: &str = "UPDATE files SET volume = NULL, file_ref = NULL, unpaired = 1 WHERE id = ?1";

/// A known link is updated only while it is as the walk read it when it listed the folder (`?7`, `?8`: NULL for none), and
/// no write of the app's into its file is in progress: `current::IS_CURRENT`'s size and mtime rule (a listing has no
/// rotation). The values are compared, not a stamp: `files.seq` moves with imports and retries, which change nothing on
/// disk. The file's values follow its links (`links_file_updated`), and the triggers that depend on them keep the file's
/// pending and change numbers, whoever writes them.
const CHANGED_LINK: &str = concat!(
    "UPDATE links SET ext = ?2, mid = ?3, size = ?4, mtime = ?5, created = coalesce(created, ?6), missing = 0
     WHERE id = ?1 AND size IS ?7 AND mtime IS ?8 AND ",
    not_being_written!(links)
);

/// A file's link moved here (a move or a rename within the root, or a missing file found elsewhere): updated in place,
/// so the entry keeps its id, under `CHANGED_LINK`'s guard (`?9`, `?10`).
const MOVED_LINK: &str = concat!(
    "UPDATE links SET folder_id = ?2, mid = ?3, name = ?4, ext = ?5, size = ?6, mtime = ?7,
        created = coalesce(created, ?8), missing = 0
     WHERE id = ?1 AND size IS ?9 AND mtime IS ?10 AND ",
    not_being_written!(links)
);

/// The links of file `?1` this walk has not seen, the ones a file listed at a new name may move (`MOVED_LINK`), in the
/// order they are tried: the missing ones first (their place was found not to hold the file), then by id. Each with
/// whether it is missing, whether its folder is under the walked root (`?2`, `?3`: `under_params`), and its place: its
/// folder's volume serial and path, and its name.
const UNSEEN_LINKS: &str = "SELECT l.id, l.missing, (d.path_key >= ?2 AND (?3 IS NULL OR d.path_key < ?3)), v.serial,
        d.path, l.name
     FROM links l JOIN folders d ON d.id = l.folder_id JOIN volumes v ON v.id = d.volume
     WHERE l.file_id = ?1 AND NOT EXISTS (SELECT 1 FROM temp.scan_seen_links s WHERE s.id = l.id)
     ORDER BY l.missing DESC, l.id";

/// The link of the file `file` that its listing at a new name moves (`MOVED_LINK`), if one does: the first of its links
/// this walk has not seen (`UNSEEN_LINKS`) whose place no longer holds the file. A missing link's place was found not
/// to; a present link under the walked root is asked of the disk (`holds`, with the file's identity); a present link
/// outside the root is its own root's to settle, and is not moved. When every unseen link's place still holds the
/// file, the listed name is another name of it (a hard link the walk has not reached the other name of), and none moves.
/// The disk is asked only here, for a name the file has no link at: a rename, a move, or a hard link's new name.
fn link_to_move(
    unseen_links: &mut Statement<'_>,
    rules: PathRules,
    under: &Subtree,
    file: i64,
    identity: FileIdentity,
    holds: &mut dyn FnMut(&Location, FileIdentity) -> bool,
) -> Result<Option<i64>> {
    let mut rows = unseen_links.query(params![file, under.key, under.upper])?;
    while let Some(r) = rows.next()? {
        let (id, missing, in_root): (i64, bool, bool) = (r.get(0)?, r.get::<_, i64>(1)? != 0, r.get::<_, i64>(2)? != 0);
        if missing {
            return Ok(Some(id));
        }
        if !in_root {
            continue;
        }
        let (serial, path, name): (i64, Vec<u8>, Vec<u8>) = (r.get(3)?, r.get(4)?, r.get(5)?);
        let place = crate::types::stored_location(rules, serial, &path)?.child(&Name::from_raw(&name));
        if !holds(&place, identity) {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// Write a known link's changed fields (`CHANGED_LINK`), while it is as the walk read it when it listed the folder
/// (`f.prior`). The rows written: 0 when the link changed since the listing. A tagged write (`scan.changed`).
fn write_changed(conn: &Connection, f: &ScannedFile, folder: &Folder, link: i64) -> Result<usize> {
    let _tag = pg_dbfile::write_tag("scan.changed");
    Ok(pg_dbfile::execute_write(
        conn,
        CHANGED_LINK,
        params![
            link,
            f.ext.code(),
            folder.mid,
            f.size,
            f.mtime,
            f.created,
            f.prior.map(|p| p.size),
            f.prior.map(|p| p.mtime)
        ],
    )?)
}

/// Move a file's only link `link` to the listed folder and name (`MOVED_LINK`), under the same guard as `write_changed`.
/// The rows written. A tagged write (`scan.moved`).
fn write_moved(conn: &Connection, f: &ScannedFile, folder: &Folder, link: i64) -> Result<usize> {
    let _tag = pg_dbfile::write_tag("scan.moved");
    Ok(pg_dbfile::execute_write(
        conn,
        MOVED_LINK,
        params![
            link,
            folder.id.get(),
            folder.mid,
            f.name.as_bytes(),
            f.ext.code(),
            f.size,
            f.mtime,
            f.created,
            f.prior.map(|p| p.size),
            f.prior.map(|p| p.mtime)
        ],
    )?)
}

/// The interned volumes a writer has resolved: a volume's serial (as stored, `identity_to_sql`) to its `volumes.id`,
/// made the first time a file of the volume is written. A row is never deleted, so a resolved id stays valid.
pub(crate) struct Volumes<'tx> {
    find: CachedStatement<'tx>,
    make: CachedStatement<'tx>,
    ids: BTreeMap<i64, i64>,
}

impl<'tx> Volumes<'tx> {
    /// The resolver of `tx`.
    pub(crate) fn new(tx: &'tx Connection) -> Result<Volumes<'tx>> {
        Ok(Volumes {
            find: tx.prepare_cached("SELECT id FROM volumes WHERE serial = ?1")?,
            make: tx.prepare_cached("INSERT INTO volumes(serial) VALUES (?1) RETURNING id")?,
            ids: BTreeMap::new(),
        })
    }

    /// The id of the volume whose stored serial is `serial`, made if the catalog has none.
    pub(crate) fn id(&mut self, serial: i64) -> Result<i64> {
        if let Some(&id) = self.ids.get(&serial) {
            return Ok(id);
        }
        let id = match self.find.query_row([serial], |r| r.get(0)).optional()? {
            Some(id) => id,
            None => self.make.query_row([serial], |r| r.get(0))?,
        };
        self.ids.extend([(serial, id)]);
        Ok(id)
    }
}

/// The references of `?2` (a `rarray`) that no file on the volume whose stored serial is `?1` has: one seek of
/// `files_identity` each, in one statement ([`ScanWriter::classify`]). A volume the catalog has no row for has no file.
const UNKNOWN_IDENTITIES: &str = "SELECT r.value FROM rarray(?2) r
     WHERE NOT EXISTS (SELECT 1 FROM files f
                       WHERE f.volume = (SELECT id FROM volumes WHERE serial = ?1) AND f.file_ref = r.value)";

/// The classification of a batch's files ([`ScanWriter::classify`]), credited to the nearest scope as the walk's batch
/// steps are: a nested step of the walk's `scan.write_batch`, beside its `scan.batch_record`.
const CLASS_CLASSIFY: Class = Class::nested("scan.classify").rollup();

/// The batch's change number: the next `meta.seq`, taken by the batch's first new row and kept for the rest of the
/// batch (`ScanWriter::bump`). One number per batch: its rows become visible in one commit, and the readers compare
/// change numbers, never count them.
fn change_number(bump: &mut Statement<'_>, change: &mut Option<i64>) -> Result<i64> {
    if let Some(n) = *change {
        return Ok(n);
    }
    let n: i64 = bump.query_row([], |r| r.get(0))?;
    *change = Some(n);
    Ok(n)
}

/// The scan's writes.
pub struct ScanWriter<'tx> {
    scan: i64,
    rules: PathRules,
    /// The scanned root's subtree (`under_params`): a row's folder is in it when its `path_key` is in the range.
    under: Subtree,
    /// The library folder that holds the walked one (its id), resolved once when the writer is made; `None` when no
    /// library folder holds it (the folder ledger then records nothing).
    covering: Option<i64>,
    known: CachedStatement<'tx>,
    identity_row: CachedStatement<'tx>,
    /// Marks a file seen by this walk (`temp.scan_seen`), with whether it is unpaired, and a link (`temp.scan_seen_links`).
    insert_seen: CachedStatement<'tx>,
    insert_seen_link: CachedStatement<'tx>,
    /// This transaction's marks of the walk, counted as `insert_seen` takes rows (`crate::seen`).
    marks: &'tx Marks,
    backfill: CachedStatement<'tx>,
    /// A file whose listed extension is of another kind takes the kind.
    set_kind: CachedStatement<'tx>,
    unseen_links: CachedStatement<'tx>,
    /// New files and new links, staged in the transaction's stage and written when it commits; a known link's changed
    /// fields, a moved link and a displaced row are written by `execute_write`.
    links: Staging<'tx>,
    /// The identities, `(serial, file_ref)` as stored, that the catalog had no row for when the batch was classified
    /// ([`ScanWriter::classify`]): their records skip the lookup (`known`), which could find none either. Bounded by the
    /// batch.
    unknown: BTreeSet<(i64, i64)>,
    /// The next change number (`change_number`), and this batch's once taken.
    bump: CachedStatement<'tx>,
    change: Option<i64>,
    folder_failed: CachedStatement<'tx>,
    /// The id and merged folder of each folder this writer has resolved, by its `path_key`: a folder's files are written
    /// after its lookup once, not once per file (`folder`).
    folder_ids: BTreeMap<Vec<u8>, (i64, i64)>,
    /// The volumes this writer has written files of.
    volumes: Volumes<'tx>,
    /// The transaction's connection, for the merged folders a new folder takes (`merged_folder`).
    conn: &'tx Connection,
}

impl<'tx> ScanWriter<'tx> {
    /// The writer of the walk `scan` of `root`, in `tx`: the walk's lease is renewed (the heartbeat of each batch), and
    /// must still be the walk's. One that is gone (the folder removed from the library, which took it, or expired) is
    /// [`crate::error::Error::RootRemoved`] or [`crate::error::Error::LeaseLost`], with nothing written: the batch would bring a
    /// removed folder's files back as present, or interleave with another walk's.
    pub(crate) fn new(
        tx: &'tx Transaction,
        scan: ScanId,
        rules: PathRules,
        root: &Location,
        marks: &'tx Marks,
        stage: &'tx RefCell<Stage>,
    ) -> Result<ScanWriter<'tx>> {
        crate::lease::HeldLease { scan, rules, root }.hold(tx)?;
        crate::lifecycle::stamp_held_exts(tx)?;
        let covering = covering_root(tx, rules, root)?.map(|r| r.id.get());
        Ok(ScanWriter {
            folder_ids: BTreeMap::new(),
            scan: scan.get(),
            rules,
            under: under_params(rules, root),
            covering,
            // The file of the identity (`?1` the volume's serial, `?2` the reference); whether its kind is the listing's
            // (`?3`); and its link at the listed folder and name (`?4`, `?5`), a present one before a missing one, with
            // whether it equals the listing (`?6` the extension, `?7` the size, `?8` the mtime, `?9` the merged folder).
            known: tx.prepare_cached(
                "SELECT f.id, f.created, f.unpaired, f.kind = ?3,
                    l.id, (l.missing = 0 AND l.ext = ?6 AND l.size = ?7 AND l.mtime = ?8 AND l.mid = ?9)
                 FROM files f
                 LEFT JOIN links l ON l.id = (SELECT id FROM links WHERE file_id = f.id AND folder_id = ?4 AND name = ?5
                                              ORDER BY missing LIMIT 1)
                 WHERE f.volume = (SELECT id FROM volumes WHERE serial = ?1) AND f.file_ref = ?2",
            )?,
            identity_row: tx.prepare_cached(
                "SELECT id, unpaired FROM files WHERE volume = (SELECT id FROM volumes WHERE serial = ?1) AND file_ref = ?2",
            )?,
            insert_seen: tx.prepare_cached("INSERT OR IGNORE INTO temp.scan_seen(id, unpaired) VALUES (?1, ?2)")?,
            insert_seen_link: tx.prepare_cached("INSERT OR IGNORE INTO temp.scan_seen_links(id) VALUES (?1)")?,
            marks,
            backfill: tx.prepare_cached("UPDATE files SET created = ?2 WHERE id = ?1 AND created IS NULL")?,
            set_kind: tx.prepare_cached("UPDATE files SET kind = ?2 WHERE id = ?1 AND kind <> ?2")?,
            unseen_links: tx.prepare_cached(UNSEEN_LINKS)?,
            links: Staging { stage, files: 0, links: 0 },
            unknown: BTreeSet::new(),
            bump: tx.prepare_cached(BUMP_SEQ)?,
            folder_failed: tx.prepare_cached(FOLDER_FAILED)?,
            change: None,
            volumes: Volumes::new(tx)?,
            conn: tx,
        })
    }

    /// The batch's change number, once a new row of the batch has taken it (`None` for a batch that staged none; a known
    /// row's update takes its number from its triggers): what the walk's batch record names.
    pub fn change_number(&self) -> Option<i64> {
        self.change
    }

    /// The new files and the new links this writer staged so far (written when the transaction commits): what the walk's
    /// batch record names.
    pub fn staged_counts(&self) -> (u64, u64) {
        (self.links.files, self.links.links)
    }

    /// Record a folder the walk couldn't take (`failure`: unreadable, or a mount it refuses) with its error, in the
    /// folder ledger, as seen by this walk: the end of a complete walk of a folder above it sweeps the rows this walk
    /// didn't see (`ScanLease::mark_missing`). One already recorded keeps its serial, so it is not news again. Nothing is
    /// written when no library folder holds the walked one, or it was removed since the writer was made. Whether a row
    /// was written.
    pub fn folder_failed(&mut self, folder: &Location, failure: FolderFailure, error: &str) -> Result<bool> {
        let Some(root) = self.covering else { return Ok(false) };
        let (folder_id, merged) = tree::ensure_place(self.conn, self.rules, folder)?;
        // Respelling the folder's rows keeps their merged id (the key does not change): the id it returns must be the one
        // `ensure_place` found, or the rows are not the folder's.
        if tree::respell(self.conn, self.rules, folder)? != merged {
            return Err(Error::Stored { what: "a folder's merged id, which its respelling keeps" });
        }
        let written =
            self.folder_failed.execute(params![root, folder_id, failure.key(), kept_error(error), self.scan])?;
        Ok(written > 0)
    }

    /// The folder's row, made if it's new. A folder a walk lists is on the walked folder's volume (its location is
    /// the library folder's volume and the path it is listed by, even below a followed link).
    ///
    /// The folder is found by its `path_key` (one row per folder, whatever its case under the Windows rules). A folder
    /// found under another spelling keeps its row and takes the spelling the scan has now; a new one is made.
    pub fn folder(&mut self, folder: &Location) -> Result<Folder> {
        let key = self.rules.location_key(folder);
        let (id, mid) = match self.folder_ids.get(&key) {
            Some(&found) => found,
            None => {
                let (id, _) = tree::ensure_place(self.conn, self.rules, folder)?;
                let mid = tree::respell(self.conn, self.rules, folder)?;
                self.folder_ids.extend([(key, (id, mid))]);
                (id, mid)
            }
        };
        Ok(Folder { id: FolderId::new(id), mid })
    }

    /// The folder a walk enters at `folder`, whose directory is `identity` (the walk read it as it entered the folder), as
    /// [`ScanWriter::folder`], with the move rule where the folder's row is new. A folder the tree has is the directory's
    /// place: it is named by the directory. A new one is the directory moved here when a place it was at is gone, and
    /// otherwise a second listing of the directory. The place that moves is the lowest-numbered one `holds` says no longer
    /// holds the directory; a place on another volume, or under a root another walk holds the lease of, is not checked, and
    /// counts as still holding it (its own walk settles it: its links go missing, and the pairing keeps their data).
    /// `holds(place, identity)` answers whether `place` still holds the directory, `true` when it can't tell.
    pub fn enter(
        &mut self,
        folder: &Location,
        identity: Option<FileIdentity>,
        holds: &mut dyn FnMut(&Location, FileIdentity) -> bool,
    ) -> Result<Folder> {
        let Some(identity) = identity else { return self.folder(folder) };
        let key = self.rules.location_key(folder);
        if let Some(&(id, mid)) = self.folder_ids.get(&key) {
            return Ok(Folder { id: FolderId::new(id), mid });
        }
        let (id, mid) = match tree::row_of(self.conn, self.rules, folder)? {
            Some((id, _)) => (id, tree::respell(self.conn, self.rules, folder)?),
            None => {
                let mut moved = None;
                for (old, place) in self.places_of(identity)? {
                    if place.volume() != folder.volume() || self.leased_by_other(&place)? {
                        continue;
                    }
                    if !holds(&place, identity) {
                        moved = Some(old);
                        break;
                    }
                }
                let row = match moved {
                    Some(old) => tree::move_folder(self.conn, self.rules, old, folder)?,
                    None => tree::ensure_place(self.conn, self.rules, folder)?,
                };
                tree::name_directory(self.conn, row.0, identity)?;
                row
            }
        };
        tree::name_directory(self.conn, id, identity)?;
        self.folder_ids.extend([(key, (id, mid))]);
        Ok(Folder { id: FolderId::new(id), mid })
    }

    /// The folder rows that name the directory `identity` (`directories`), each with its place, by id.
    fn places_of(&mut self, identity: FileIdentity) -> Result<Vec<(i64, Location)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT f.id, v.serial, f.path FROM folders f
             JOIN directories d ON d.id = f.directory_id
             JOIN volumes v ON v.id = f.volume
             WHERE d.volume = (SELECT id FROM volumes WHERE serial = ?1) AND d.file_ref = ?2
             ORDER BY f.id",
        )?;
        let rows = stmt.query_map(
            params![
                crate::convert::identity_to_sql(identity.volume),
                crate::convert::identity_to_sql(identity.file_index)
            ],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Vec<u8>>(2)?)),
        )?;
        let mut places = Vec::new();
        for row in rows {
            let (id, serial, path) = row?;
            places.push((id, crate::types::stored_location(self.rules, serial, &path)?));
        }
        Ok(places)
    }

    /// Whether `place` is under a library folder another walk holds the lease of (not this walk's).
    fn leased_by_other(&mut self, place: &Location) -> Result<bool> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT v.serial, l.root FROM scan_leases l JOIN volumes v ON v.id = l.volume
             WHERE l.kind = 'scan' AND l.id <> ?1",
        )?;
        let leases = stmt.query_map([self.scan], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
        for lease in leases {
            let (serial, root) = lease?;
            let root = crate::types::stored_location(self.rules, serial, &root)?;
            if self.rules.location_under(place, &root) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Classify a batch's files before they are recorded: the identities of `files` the catalog has no row for, read in
    /// one statement per volume (`UNKNOWN_IDENTITIES`), whose records then skip their own lookup ([`Self::record_file`]).
    /// On a first import that is every file, and the batch's lookups are one join instead of one statement each.
    ///
    /// **Why a skipped lookup finds what it would have.** A row takes an identity only when the writer's transaction
    /// commits (`flush_staged` writes the staged new files then), and the transaction is the catalog's only writer, so an
    /// identity with no row at the classification has none at its record either: the lookup would have found nothing. An
    /// identity with a row is still looked up when its file is recorded, since what the records before it did decide what
    /// it finds (a displace frees an identity, a link moves, a second name is staged). Optional: a record of a file not
    /// classified looks it up. The set is the batch's identities at most, and goes with the writer.
    pub fn classify(&mut self, files: impl IntoIterator<Item = FileIdentity>) -> Result<()> {
        let _timer = pg_span::tally_timer(CLASS_CLASSIFY);
        let _statement = pg_span::in_statement("scan.classify");
        let mut by_volume: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
        for identity in files {
            by_volume
                .entry(identity_to_sql(identity.volume))
                .or_default()
                .push(Value::Integer(identity_to_sql(identity.file_index)));
        }
        let mut read = self.conn.prepare_cached(UNKNOWN_IDENTITIES)?;
        for (serial, refs) in by_volume {
            let mut rows = read.query((serial, Rc::new(refs)))?;
            while let Some(r) = rows.next()? {
                self.unknown.extend([(serial, r.get(0)?)]);
            }
        }
        Ok(())
    }

    /// Record a file the scan found at `folder`, by identity: every name of a file is a link of it, so a file listed at
    /// a name it has no link at either moved there or has another name there (a hard link). A file moved or renamed
    /// keeps its row, and so does one whose `created` is unknown on either side; the link whose place no longer holds it
    /// moves with it, so the entry keeps its id (`link_to_move`: `holds(place, identity)` answers whether `place` still
    /// holds the file, `true` when it can't tell). A file whose every other link's place still holds it gets a new link
    /// for the listed name, and the sweep deletes the names a complete walk did not see. A missing file of another root
    /// counts as moved here; a present one gets a link here, beside its links there (which this walk never moves). A
    /// hit whose `created` differs is a different file: the row is displaced (it keeps its id, its links as missing, its
    /// ratings and content, and loses its identity), and a new row is made for the identity; on a walk that settles, the
    /// displace un-settles the walk's rows (`unsettle`). A new row is `unpaired` until the pairing at the end of the scan,
    /// or settled when the walk's rule settles it (`seen_count::Settling`). New files and new links are staged, and written when the batch's
    /// transaction commits (`flush_staged`). A link that changed since the folder was listed (`f.prior`), or whose
    /// file the app is writing into, is only marked seen ([`Recorded::Same`]): the listing is older than the row. A file
    /// [`Self::classify`] found no row for is staged in memory, with no statement of its own (the batch's change number
    /// and its volume's id are taken once).
    pub fn record_file(
        &mut self,
        folder: &Folder,
        f: &ScannedFile,
        holds: &mut dyn FnMut(&Location, FileIdentity) -> bool,
    ) -> Result<Recorded> {
        let ScanWriter {
            rules,
            under,
            known,
            insert_seen,
            insert_seen_link,
            marks,
            backfill,
            set_kind,
            unseen_links,
            links,
            conn,
            bump,
            change,
            volumes,
            unknown,
            ..
        } = self;
        let (volume, file_ref) = (identity_to_sql(f.identity.volume), identity_to_sql(f.identity.file_index));
        let kind = f.ext.kind().code();
        // An identity the batch's classification found no row for has none now: it is not looked up.
        let hit = if unknown.contains(&(volume, file_ref)) {
            None
        } else {
            known
                .query_row(
                    params![
                        volume,
                        file_ref,
                        kind,
                        folder.id.get(),
                        f.name.as_bytes(),
                        f.ext.code(),
                        f.size,
                        f.mtime,
                        folder.mid
                    ],
                    |r| {
                        let link: Option<i64> = r.get(4)?;
                        Ok(Hit {
                            id: r.get(0)?,
                            created: r.get(1)?,
                            unpaired: r.get::<_, i64>(2)? != 0,
                            kind_same: r.get::<_, i64>(3)? != 0,
                            link: match link {
                                Some(id) => Some(HitLink { id, same: r.get::<_, i64>(5)? != 0 }),
                                None => None,
                            },
                        })
                    },
                )
                .optional()?
        };
        let Some(hit) = hit else {
            // A new file, or another name of one staged earlier in this batch: staged, written and marked seen when the
            // batch commits (`flush_staged`).
            let volume = Volume { serial: volume, id: volumes.id(volume)? };
            let new_file = !links.is_staged(volume, f);
            links.stage(new_file, f, folder, volume, change_number(bump, change)?);
            return Ok(Recorded::Changed);
        };
        // A file of another library folder is a file of this one too when the walk lists a name of it here: its links
        // there are that folder's to settle and never move (`link_to_move`), so the listed name is a link of its own. A
        // missing file found here is moved here with its data, as a move within the root would be (or displaced, if the
        // creation times say it is another file).
        if matches!((hit.created, f.created), (Some(a), Some(b)) if a != b) {
            {
                let _tag = pg_dbfile::write_tag("scan.displace");
                // The links' count is logged: any number of them may be present, zero included. The row is the one the lookup
                // just found, so the file's own update must change it.
                let links_displaced = pg_dbfile::execute_write(conn, DISPLACE_LINKS, params![hit.id])?;
                tracing::debug!(file = hit.id, links_displaced, "scan.displace.links");
                one_row(pg_dbfile::execute_write(conn, DISPLACE, params![hit.id])?, "a displaced file's identity")?;
            }
            // The displaced row is a replacement candidate for the fresh rows at its names: a settling walk un-settles
            // the rows it wrote settled, so the pairing reads them as it would have (`seen_count`).
            if marks.settles() {
                unsettle(conn, marks)?;
            }
            // The identity is free now: a new file takes it, staged as above.
            let volume = Volume { serial: volume, id: volumes.id(volume)? };
            links.stage(true, f, folder, volume, change_number(bump, change)?);
            return Ok(Recorded::Changed);
        }
        // The identity is this file's: linked to its id in the trace stream (a new file's is linked when it is written).
        link_identity(volume, file_ref, hit.id);
        if hit.created.is_none() && f.created.is_some() {
            one_row(backfill.execute(params![hit.id, f.created])?, "a file's creation time to backfill")?;
        }
        let seen = |link| SeenRow { link, file: hit.id, unpaired: hit.unpaired };
        let kind_changed = !hit.kind_same && set_kind.execute(params![hit.id, kind])? > 0;
        let recorded = match hit.link {
            // The file's link at the listed name: as listed, or changed since the walk read it (only marked seen).
            Some(HitLink { id, same }) => {
                let written = !same && write_changed(conn, f, folder, id)? > 0;
                mark_row(insert_seen, insert_seen_link, marks, seen(id))?;
                written
            }
            None => match link_to_move(unseen_links, *rules, under, hit.id, f.identity, holds)? {
                // A link of the file whose place no longer holds it, not seen by this walk: moved here, or only marked
                // seen when it changed since the listing (so the sweep leaves it, and the next walk records the move).
                Some(id) => {
                    let written = write_moved(conn, f, folder, id)? > 0;
                    mark_row(insert_seen, insert_seen_link, marks, seen(id))?;
                    written
                }
                // Another name of the file (a hard link): every link this walk has not seen is still at its place, or
                // the walk saw them all already. The link is staged (written and marked seen when the batch commits), the
                // file is marked seen now.
                None => {
                    let volume = Volume { serial: volume, id: volumes.id(volume)? };
                    links.stage(false, f, folder, volume, change_number(bump, change)?);
                    marks.count(insert_seen.execute(params![hit.id, hit.unpaired])?, hit.unpaired);
                    true
                }
            },
        };
        Ok(if recorded || kind_changed { Recorded::Changed } else { Recorded::Same })
    }

    /// Mark the file with this identity as seen by this walk, changing nothing else. A reparse point is recorded this
    /// way: its listing gives no content to analyze, and a row that is there is kept. Its present links are marked too,
    /// since the walk does not know which name it listed.
    pub fn seen_identity(&mut self, identity: FileIdentity) -> Result<()> {
        let row: Option<(i64, i64)> = self
            .identity_row
            .query_row(params![identity_to_sql(identity.volume), identity_to_sql(identity.file_index)], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        if let Some((id, unpaired)) = row {
            self.marks.count(self.insert_seen.execute(params![id, unpaired != 0])?, unpaired != 0);
            // The file's links marked seen: how many were marked now is logged (zero when they were marked already).
            let linked = self.conn.execute(
                "INSERT OR IGNORE INTO temp.scan_seen_links(id) SELECT id FROM links WHERE file_id = ?1 AND missing = 0",
                [id],
            )?;
            tracing::debug!(file = id, linked, "scan.seen_identity.links");
        }
        Ok(())
    }
}

/// Marks a row as seen by the walk in its sets (`insert_seen` for the file, `insert_seen_link` for the link), counting the
/// file's mark in `marks` when the set took it.
fn mark_row(
    insert_seen: &mut Statement<'_>,
    insert_seen_link: &mut Statement<'_>,
    marks: &Marks,
    row: SeenRow,
) -> Result<()> {
    marks.count(insert_seen.execute(params![row.file, row.unpaired])?, row.unpaired);
    // Marked once: 1 when the link was marked now, 0 when it was marked already.
    at_most_one_row(insert_seen_link.execute([row.link])?, "a link marked in the walk's set")
}

/// The duplicate hashes the Hashes pass makes for a file the import stored without them (`hashes_owed`): an image's
/// hashes, or a video's file hash (its only duplicate hash).
pub enum OwedHashes {
    /// An image's hashes.
    Image(ImageHashes),
    /// A video's file hash, its only duplicate hash.
    Video(FileHash),
}

/// The next change number of the change sequence (`meta.seq`), and a file's `pending`, `seq` and `changed` set to a
/// change number, as an analysis row's write sets its file (see `touch_analysis`).
const BUMP_SEQ: &str = concat!(next_seq!(), " RETURNING value");
const TOUCH_FILE: &str = concat!("UPDATE files SET pending = ", stale!(), ", seq = ?2, changed = ?2 WHERE id = ?1");

/// The borders of file `?1` are due again, as its analysis (the one row there is) says: an analysis with borders to look
/// for is due (`has_borders!`), and any other is not. The flag is the file's (`files.borders_due`).
const SET_BORDERS_DUE: &str = concat!(
    "UPDATE files SET borders_due = coalesce((SELECT 1 FROM analysis WHERE file_id = files.id AND ",
    has_borders!(),
    "), 0) WHERE id = ?1"
);
/// The borders of file `?1` are not due: they were looked for, or its analysis is a failure (none are looked for in one).
const CLEAR_BORDERS_DUE: &str = "UPDATE files SET borders_due = 0 WHERE id = ?1";
/// The run a file could not be read in (D11, D21): the mark counts in that run (`root_sets`), and a change of the file's
/// content clears it (D20). The file keeps its pending state and its stamps: a mark is not a change of the file.
const SET_UNREADABLE: &str =
    "UPDATE files SET unreadable_run = (SELECT value FROM meta WHERE key = 'run') WHERE id = ?1";
const SET_HASHES_UNREADABLE: &str =
    "UPDATE files SET hashes_unreadable_run = (SELECT value FROM meta WHERE key = 'run') WHERE id = ?1";
const SET_BORDERS_UNREADABLE: &str =
    "UPDATE files SET borders_unreadable_run = (SELECT value FROM meta WHERE key = 'run') WHERE id = ?1";

/// Make file `file`'s state what its new analysis row makes it: pending unless the analysis is current, and changed at
/// the next change number. Every write of an analysis row calls this after the row's insert, the writers and the
/// fixtures alike, since no trigger does. A failure is an analysis row too. The writers hold the statements
/// themselves (`AnalysisWriter::touch_file`); this is for the connection-level writes of the tests and the fixtures.
#[cfg(any(test, feature = "fixture"))]
pub(crate) fn touch_analysis(conn: &Connection, file: i64) -> rusqlite::Result<()> {
    let change: i64 = conn.query_row(BUMP_SEQ, [], |r| r.get(0))?;
    match conn.execute(TOUCH_FILE, params![file, change])? {
        1 => Ok(()),
        changed => Err(rusqlite::Error::StatementChangedRows(changed)),
    }
}

/// The value of one `meta` key, bound as `?1`: the marks the writers compare with this build's versions.
const META_VALUE: &str = "SELECT value FROM meta WHERE key = ?1";

/// The import's writes: analyses, failures, and the file ratings they carry. The pairs are the pairing pass's
/// ([`PairsWriter`]); an analysis that owes them has a `pairs_owed` row.
pub struct AnalysisWriter<'tx> {
    /// The build's IMPORT_VERSION, which a stored failure is made against.
    import: i64,
    current: CachedStatement<'tx>,
    /// The next change number, and the file a new analysis row touches (`touch_file`).
    bump: CachedStatement<'tx>,
    touch: CachedStatement<'tx>,
    delete_pairs: CachedStatement<'tx>,
    analysis: CachedStatement<'tx>,
    failure: CachedStatement<'tx>,
    borders_due: CachedStatement<'tx>,
    clear_borders_due: CachedStatement<'tx>,
    delete_sides: CachedStatement<'tx>,
    owe_pairs: CachedStatement<'tx>,
    owe_hashes: CachedStatement<'tx>,
    set_image_hashes: CachedStatement<'tx>,
    set_video_hash: CachedStatement<'tx>,
    set_unreadable: CachedStatement<'tx>,
    set_hashes_unreadable: CachedStatement<'tx>,
    clear_owed_hashes: CachedStatement<'tx>,
    known_rating: CachedStatement<'tx>,
    queued_rating: CachedStatement<'tx>,
    set_rating: CachedStatement<'tx>,
    delete_rating: CachedStatement<'tx>,
    set_file_rating: CachedStatement<'tx>,
    delete_file_rating: CachedStatement<'tx>,
    delete_thumbs_failure: CachedStatement<'tx>,
}

impl<'tx> AnalysisWriter<'tx> {
    pub(crate) fn new(tx: &'tx Transaction, import: i64) -> Result<AnalysisWriter<'tx>> {
        Ok(AnalysisWriter {
            import,
            current: tx.prepare_cached(crate::current::IS_CURRENT)?,
            bump: tx.prepare_cached(BUMP_SEQ)?,
            touch: tx.prepare_cached(TOUCH_FILE)?,
            delete_pairs: tx.prepare_cached("DELETE FROM pdq_pairs WHERE a = ?1 OR b = ?1")?,
            analysis: tx.prepare_cached(
                "INSERT OR REPLACE INTO analysis(file_id, version, size, mtime, rotation, kind, analyzed, error,
                    format, orientation, width, height, frames, taken, taken_utc, duration_ms, poster_ms,
                    codec, exif_orientation, content_gen)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, unixepoch(), NULL, ?7, ?8, ?9, ?10, ?11,
                         CASE WHEN ?13 THEN unixepoch(?12, 'unixepoch', 'localtime') ELSE ?12 END,
                         CASE WHEN ?13 THEN ?12 END, ?14, ?15, ?16, ?17, ?18)",
            )?,
            owe_pairs: tx.prepare_cached("INSERT OR IGNORE INTO pairs_owed(file_id) VALUES (?1)")?,
            owe_hashes: tx.prepare_cached("INSERT OR IGNORE INTO hashes_owed(file_id) VALUES (?1)")?,
            set_image_hashes: tx.prepare_cached(
                "UPDATE analysis SET file_hash = ?2, pixel_hash = ?3, pdq_dihedral = ?4, pdq_quality = ?5
                 WHERE file_id = ?1",
            )?,
            set_video_hash: tx.prepare_cached("UPDATE analysis SET file_hash = ?2 WHERE file_id = ?1")?,
            set_unreadable: tx.prepare_cached(SET_UNREADABLE)?,
            set_hashes_unreadable: tx.prepare_cached(SET_HASHES_UNREADABLE)?,
            clear_owed_hashes: tx.prepare_cached("DELETE FROM hashes_owed WHERE file_id = ?1")?,
            failure: tx.prepare_cached(
                "INSERT OR REPLACE INTO analysis(file_id, version, size, mtime, rotation, kind, analyzed, error,
                    content_gen)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, unixepoch(), ?7, ?8)",
            )?,
            borders_due: tx.prepare_cached(SET_BORDERS_DUE)?,
            clear_borders_due: tx.prepare_cached(CLEAR_BORDERS_DUE)?,
            delete_sides: tx.prepare_cached(DELETE_SIDES)?,
            known_rating: tx.prepare_cached("SELECT value FROM file_ratings WHERE file_id = ?1")?,
            queued_rating: tx.prepare_cached(concat!(
                "SELECT EXISTS(SELECT 1 FROM file_writes WHERE file_id = ?1 AND kind = '",
                pg_model::write_rating!(),
                "')"
            ))?,
            set_rating: tx.prepare_cached(SET_RATING)?,
            delete_rating: tx.prepare_cached(DELETE_RATING)?,
            set_file_rating: tx.prepare_cached(SET_FILE_RATING)?,
            delete_file_rating: tx.prepare_cached(DELETE_FILE_RATING)?,
            delete_thumbs_failure: tx.prepare_cached(concat!(
                "DELETE FROM file_failures WHERE file_id = ?1 AND pass = '",
                pg_model::pass_thumbs!(),
                "'"
            ))?,
        })
    }

    /// Whether the file is still as it was listed (`item`), with no write of the app's into it in progress: only
    /// then is what was read from it stored. Otherwise it is left as it is, due again (a changed file is stale; a
    /// file whose metadata was rewritten keeps the analysis made before, which the writer carried over).
    ///
    /// Every store asks it first, once per file: its tick is the writer's movement (a batch of thousands of files in one
    /// transaction moves file by file, not only at its commit).
    fn current(&mut self, item: &WorkItem) -> Result<bool> {
        pg_span::tick();
        crate::current::query_current(&mut self.current, item.id, &item.listed())
    }

    /// The file's state after a new analysis row of it (`touch_analysis`, with the statements this writer holds).
    fn touch_file(&mut self, file: FileId) -> Result<()> {
        let change: i64 = self.bump.query_row([], |r| r.get(0))?;
        one_row(self.touch.execute(params![file.get(), change])?, "a file an analysis row touches")?;
        Ok(())
    }

    /// Store an analysis, unless the file changed since it was listed (see `current`). Whether it was stored. The
    /// duplicate hashes are not in it: the import stores none, and the file owes them (`hashes_owed`) until the Hashes
    /// pass stores them. Its placeholder is not in it either: `placeholders` is keyed to the file, and outlives this row.
    pub fn store_analysis(&mut self, item: &WorkItem, analyzed: &Analysis) -> Result<bool> {
        if !self.current(item)? {
            return Ok(false);
        }
        let a = analyzed;
        // A re-analysis invalidates the file's tier-1 pairs and its hashes: the REPLACE below deletes the old analysis and,
        // through the foreign key, its `pairs_owed` and `hashes_owed` rows, so the new row owes both again.
        // The file's pairs may be none: the count of the pairs cleared is logged with the store's other clears.
        let pairs_cleared = self.delete_pairs.execute([item.id.get()])?;
        let (taken, taken_utc) = a.taken.map_or((None, false), |t| {
            let (seconds, utc) = t.parts();
            (Some(seconds), utc)
        });
        let (image, video) = (a.image(), a.video());
        // The analysis row is written as one row (the REPLACE), or the statement fails: its count is checked.
        let changed = self.analysis.execute(params![
            item.id.get(),
            a.version,
            item.size,
            item.mtime,
            item.turns.get(),
            item.kind.code(),
            // An image's format as its code, a video's codec as FFmpeg's name (an open set): two columns.
            image.map(|i| i.format.code()),
            a.orientation.get(),
            a.width,
            a.height,
            a.frames,
            taken,
            taken_utc,
            // An unknown length is `Entry::NO_DURATION` in the model, and NULL in the catalog.
            video.and_then(|v| (v.duration_ms != Entry::NO_DURATION).then_some(v.duration_ms)),
            video.map(|v| v.poster_ms),
            video.map(|v| v.codec),
            a.exif_orientation.get(),
            item.content_gen,
        ])?;
        one_row(changed, "the file's analysis row")?;
        self.touch_file(item.id)?;
        // The file owes its hashes: an owed row is made once (1), or was there already (0).
        at_most_one_row(self.owe_hashes.execute([item.id.get()])?, "a file's owed hashes")?;
        // The borders of what was there before are gone; the borders pass finds the new ones. The file's own row is the
        // one just touched, so its update must change it; the sides may be none.
        one_row(self.borders_due.execute([item.id.get()])?, "a file whose borders are due again")?;
        let sides_cleared = self.delete_sides.execute([item.id.get()])?;
        tracing::debug!(file = item.id.get(), pairs_cleared, sides_cleared, "analysis.stored");
        self.sync_file_rating(item.id, image.and_then(|i| i.file_rating))?;
        Ok(true)
    }

    /// Store the duplicate hashes of an analysis the import stored without them (`hashes_owed`), and the pairs they owe
    /// (`pairs_owed`, for a picture of a reliable quality), unless the file changed since it was listed (see `current`).
    /// Whether it was stored. The owed row is cleared with the hashes; no pairs existed for the file (they need hashes).
    pub fn store_hashes(&mut self, item: &WorkItem, hashes: &OwedHashes) -> Result<bool> {
        if !self.current(item)? {
            return Ok(false);
        }
        let id = item.id.get();
        match hashes {
            OwedHashes::Image(h) => {
                // The analysis that owes these hashes is the one row there is for the file (its owed row's foreign key).
                one_row(
                    self.set_image_hashes.execute(params![
                        id,
                        &h.file.0[..],
                        &h.pixels.pixel_hash[..],
                        pg_model::pdq::to_blob(&h.pixels.pdq.orientations),
                        h.pixels.pdq.quality,
                    ])?,
                    "an analysis that owes its image hashes",
                )?;
                if h.pixels.pdq.quality >= pg_model::pdq::MIN_QUALITY {
                    // The pairs owed are made once (1), or were owed already (0).
                    at_most_one_row(self.owe_pairs.execute([id])?, "a file's owed pairs")?;
                }
            }
            OwedHashes::Video(file) => {
                one_row(
                    self.set_video_hash.execute(params![id, &file.0[..]])?,
                    "an analysis that owes its video hash",
                )?;
            }
        }
        // The owed row may already be gone: zero is normal, and the count is logged.
        let owed_cleared = self.clear_owed_hashes.execute([id])?;
        tracing::debug!(file = id, owed_cleared, "hashes.stored");
        Ok(true)
    }

    /// Store a failure, unless the file changed since it was listed (see `current`). Whether it was stored.
    pub fn store_failure(&mut self, item: &WorkItem, error: &str) -> Result<bool> {
        if !self.current(item)? {
            return Ok(false);
        }
        // The file's pairs, and the thumbnail failure a Thumbs pass left, may be none: their counts are logged below.
        let pairs_cleared = self.delete_pairs.execute([item.id.get()])?;
        // A failed analysis is the file's failure now: a row the Thumbs or Placeholders pass left for it is stale.
        let thumbs_cleared = self.delete_thumbs_failure.execute([item.id.get()])?;
        // The failure row is written as one row (the REPLACE), or the statement fails: its count is checked.
        let changed = self.failure.execute(params![
            item.id.get(),
            self.import,
            item.size,
            item.mtime,
            item.turns.get(),
            item.kind.code(),
            error,
            item.content_gen
        ])?;
        one_row(changed, "the file's failure row")?;
        // A failure has no borders to look for, so the file's `borders_due` is cleared with its analysis.
        one_row(self.clear_borders_due.execute([item.id.get()])?, "a file whose failed borders are cleared")?;
        self.touch_file(item.id)?;
        let sides_cleared = self.delete_sides.execute([item.id.get()])?;
        tracing::debug!(file = item.id.get(), pairs_cleared, thumbs_cleared, sides_cleared, "failure.stored");
        Ok(true)
    }

    /// Record that the file could not be read in this run (`unreadable_run`, D11): it is marked until the run advances or
    /// its content changes (D20). The file stays pending and moves no stamp. Whether it was stored: `false` for a file that
    /// changed since it was listed (see `current`).
    pub fn store_unreadable(&mut self, item: &WorkItem) -> Result<bool> {
        if !self.current(item)? {
            return Ok(false);
        }
        one_row(self.set_unreadable.execute([item.id.get()])?, "a file marked unreadable in this run")?;
        Ok(true)
    }

    /// Record that the file's hashes could not be read in this run (`hashes_unreadable_run`, D21). The file keeps owing its
    /// hashes (`hashes_owed`). Whether it was stored, as [`Self::store_unreadable`].
    pub fn store_hashes_unreadable(&mut self, item: &WorkItem) -> Result<bool> {
        if !self.current(item)? {
            return Ok(false);
        }
        one_row(self.set_hashes_unreadable.execute([item.id.get()])?, "a file whose hashes are marked unreadable")?;
        Ok(true)
    }

    /// Three-way rating sync. `file_ratings` holds what the file was last known to hold; a file rating that
    /// differs from it was set by another program after that, so it becomes the catalog rating. Otherwise the
    /// catalog's stands (it may be newer and not written back yet, or the file can't hold one). A write of our own
    /// still queued is newer than anything in the file: nothing is adopted then.
    fn sync_file_rating(&mut self, file_id: FileId, in_file: Option<Rating>) -> Result<()> {
        let known: Option<Rating> =
            self.known_rating.query_row([file_id.get()], |r| r.get::<_, u8>(0)).optional()?.and_then(Rating::new);
        let queued: bool = self.queued_rating.query_row([file_id.get()], |r| r.get(0))?;
        if in_file == known || queued {
            return Ok(());
        }
        // The rating rows are set (an upsert: one row each) or cleared (a clear may find none, so its count is logged).
        match in_file {
            Some(v) => {
                one_row(self.set_rating.execute(params![file_id.get(), v.get()])?, "the file's rating")?;
                one_row(self.set_file_rating.execute(params![file_id.get(), v.get()])?, "the rating in the file")?;
            }
            None => {
                let cleared =
                    self.delete_rating.execute([file_id.get()])? + self.delete_file_rating.execute([file_id.get()])?;
                tracing::debug!(file = file_id.get(), cleared, "file_rating.cleared");
            }
        }
        Ok(())
    }
}

/// The pairing pass's writes: one batch per write transaction ([`PairsWriter::write`]). A pair is stored only while both
/// pictures still hold the analyses it was made from (their stored hashes and quality): a file analyzed again in
/// between (by an import, here or in another process) owes its own pairs again (its pass makes them), and a stale pair
/// must never be stored beside them. A picture is marked done only while it holds the analysis its pairs were made
/// from, so its owed state is kept by a change in the meantime. Its statements are prepared once per pass (the
/// connection's statement cache: the pass's connection runs only these while it writes).
pub struct PairsWriter<'tx> {
    conn: &'tx Connection,
}

/// One batch of the pairing pass's writes, in pictures of its load (indices into [`PairingWork`]'s columns).
#[derive(Clone, Copy, Debug)]
pub struct PairsBatch<'a> {
    /// The pictures marked done: every pair each one owns is in `pairs`.
    pub owners: &'a [usize],
    /// The pairs, `(a, b, distance)`, each once.
    pub pairs: &'a [(usize, usize, u32)],
}

/// What [`PairsWriter::write`] wrote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PairsWritten {
    /// The pairs stored or lowered (one already stored at a lower distance stays).
    pub pairs: usize,
    /// The owners marked done.
    pub done: usize,
    /// Whether the guard read the batch's analyses: something they depend on changed since the load
    /// (`meta.pairing_epoch`).
    pub guarded: bool,
}

/// [`PairsWriter`]'s statements.
const PAIR: &str = "INSERT INTO pdq_pairs(a, b, distance) VALUES (?1, ?2, ?3)
     ON CONFLICT(a, b) DO UPDATE SET distance = excluded.distance WHERE excluded.distance < pdq_pairs.distance";
const DONE: &str = "DELETE FROM pairs_owed WHERE file_id IN rarray(?1)";
const GUARD: &str = "SELECT file_id, pdq_dihedral, pdq_quality FROM analysis WHERE file_id IN rarray(?1)";
/// The analyses of `?1` whose stored hashes are still malformed (not a blob of `?2` bytes), checked in the write's own
/// transaction: one analysed again since the load holds this build's hashes, and is left alone.
macro_rules! still_malformed {
    () => {
        "SELECT file_id FROM analysis WHERE file_id IN rarray(?1) AND pdq_dihedral IS NOT NULL
           AND (typeof(pdq_dihedral) <> 'blob' OR length(pdq_dihedral) <> ?2)"
    };
}
const UNOWE_MALFORMED: &str = concat!(
    "DELETE FROM pairs_owed WHERE file_id IN (",
    still_malformed!(),
    ") AND file_id IN (SELECT id FROM files WHERE missing = 0)"
);
const REPEND_MALFORMED: &str =
    concat!("UPDATE files SET pending = 1 WHERE missing = 0 AND pending = 0 AND id IN (", still_malformed!(), ")");

impl<'tx> PairsWriter<'tx> {
    pub(crate) fn new(tx: &'tx Transaction) -> PairsWriter<'tx> {
        PairsWriter { conn: tx }
    }

    /// Write `batch`, paired from `work`: its pairs whose two pictures pass, and its owners that pass marked done. A
    /// picture passes while its analysis is the one the load read: it is there, with the stored hashes `hashes(i)`
    /// returns (as `pg_model::pdq::to_blob` stores them) and the load's quality. When the catalog's pairing epoch is the
    /// load's, nothing they depend on changed, and every picture passes unread; otherwise the batch's analyses are read,
    /// once each, by exact ids (`hashes` is asked only then). `None`, and nothing written, when the catalog's pairing
    /// version is not the load's: another build's pairing owes every pair again, and these are not its pairs.
    pub fn write(
        &mut self,
        work: &PairingWork,
        batch: PairsBatch<'_>,
        hashes: &dyn Fn(usize) -> Option<[u8; pg_model::pdq::BLOB_BYTES]>,
    ) -> Result<Option<PairsWritten>> {
        let marks = crate::types::pairing_marks(self.conn)?;
        if marks.version != work.marks.version {
            return Ok(None);
        }
        let guarded = marks.epoch != work.marks.epoch;
        // Picture indices, sorted: those that pass, when the guard ran.
        let passing = if guarded { Some(self.passing(work, batch, hashes)?) } else { None };
        let passes = |i: usize| passing.as_ref().is_none_or(|p: &Vec<usize>| p.binary_search(&i).is_ok());
        let id = |i: usize| work.ids.get(i).map(|id| id.get());
        let mut written = PairsWritten { guarded, ..PairsWritten::default() };
        let mut pair = self.conn.prepare_cached(PAIR)?;
        for &(a, b, distance) in batch.pairs {
            if let (true, Some(ia), Some(ib)) = (passes(a) && passes(b), id(a), id(b)) {
                written.pairs += pair.execute(params![ia.min(ib), ia.max(ib), distance])?;
            }
        }
        let owners: Vec<Value> =
            batch.owners.iter().filter(|&&i| passes(i)).filter_map(|&i| id(i)).map(Value::Integer).collect();
        written.done = self.conn.prepare_cached(DONE)?.execute([Rc::new(owners)])?;
        Ok(Some(written))
    }

    /// The load's malformed pictures (`PairingWork::malformed`, section 6), of present files, analysed again: their owed
    /// rows go (the pass would load them again, skip them again, and run every round for them), and their files are
    /// pending, so the import makes their analyses again, which replaces the rows (and owes their pairs again). Each is
    /// checked in this transaction: one analysed since the load is left alone. The files made pending.
    pub fn repend_malformed(&mut self, work: &PairingWork) -> Result<usize> {
        if work.malformed.is_empty() {
            return Ok(0);
        }
        let ids = Rc::new(work.malformed.iter().map(|id| Value::Integer(id.get())).collect::<Vec<Value>>());
        let bytes = i64::try_from(pg_model::pdq::BLOB_BYTES).unwrap_or(i64::MAX);
        // The owed rows of the malformed pictures may be none: zero is normal, and the count is logged.
        let unowed = self.conn.prepare_cached(UNOWE_MALFORMED)?.execute((ids.clone(), bytes))?;
        tracing::debug!(unowed, "pairs.unowe_malformed");
        Ok(self.conn.prepare_cached(REPEND_MALFORMED)?.execute((ids, bytes))?)
    }

    /// The batch's pictures (owners and partners) whose analysis is the one the load read, by index, sorted. An
    /// analysis that is gone (its file rebound or replaced), a failure in its place (no hashes), other hashes or another
    /// quality do not pass.
    fn passing(
        &self,
        work: &PairingWork,
        batch: PairsBatch<'_>,
        hashes: &dyn Fn(usize) -> Option<[u8; pg_model::pdq::BLOB_BYTES]>,
    ) -> Result<Vec<usize>> {
        let mut pictures: Vec<usize> = batch.owners.to_vec();
        pictures.extend(batch.pairs.iter().flat_map(|&(a, b, _)| [a, b]));
        pictures.sort_unstable();
        pictures.dedup();
        let ids: Vec<Value> =
            pictures.iter().filter_map(|&i| work.ids.get(i)).map(|id| Value::Integer(id.get())).collect();
        let mut guard = self.conn.prepare_cached(GUARD)?;
        let mut rows = guard.query([Rc::new(ids)])?;
        let mut passing = Vec::with_capacity(pictures.len());
        while let Some(r) = rows.next()? {
            let id = FileId::new(r.get(0)?);
            // The ids are the pictures' (in file-id order, as the indices are), so each row is one of them.
            let Some(&i) = pictures
                .binary_search_by_key(&Some(id), |&i| work.ids.get(i).copied())
                .ok()
                .and_then(|at| pictures.get(at))
            else {
                continue;
            };
            let stored = r.get_ref(1)?.as_blob_or_null()?;
            let quality: Option<u8> = r.get(2)?;
            if stored.is_some()
                && stored == hashes(i).as_ref().map(|h| &h[..])
                && quality == work.quality.get(i).copied()
            {
                passing.push(i);
            }
        }
        passing.sort_unstable();
        Ok(passing)
    }
}

/// The Placeholders pass's write: a file's placeholder at the identity it was made at, replacing one made at another
/// identity or version. Guarded as `IS_CURRENT` is: the file as it was listed, and no write of the app's into it in
/// progress. A narrow upsert (`placeholders` is keyed to the file, so an analysis's REPLACE never touches it).
const SET_PLACEHOLDER: &str = concat!(
    "INSERT INTO placeholders(file_id, size, mtime, rotation, version, hash)
     SELECT files.id, files.size, files.mtime, files.turns, ?5, ?6 FROM files
     WHERE files.id = ?1 AND files.size = ?2 AND files.mtime = ?3 AND files.turns = ?4 AND ",
    not_being_written!(files),
    " ON CONFLICT(file_id) DO UPDATE SET size = excluded.size, mtime = excluded.mtime,
         rotation = excluded.rotation, version = excluded.version, hash = excluded.hash"
);

/// The Placeholders pass's writes, in one transaction of the caller's.
pub struct PlaceholderWriter<'tx> {
    set: CachedStatement<'tx>,
}

impl<'tx> PlaceholderWriter<'tx> {
    pub(crate) fn new(tx: &'tx Transaction) -> Result<PlaceholderWriter<'tx>> {
        Ok(PlaceholderWriter { set: tx.prepare_cached(SET_PLACEHOLDER)? })
    }

    /// Store `hash` as the file's placeholder, made at `item`'s identity. Whether it was stored: not when the file has
    /// changed since it was listed or a write of the app's into it is in progress (it then stays owed).
    pub fn store(&mut self, item: &WorkItem, hash: &ThumbHash) -> Result<bool> {
        let stored = self.set.execute(params![
            item.id.get(),
            item.size,
            item.mtime,
            item.turns.get(),
            PLACEHOLDER_VERSION,
            hash.as_slice(),
        ])?;
        Ok(stored > 0)
    }
}

/// The borders pass's writes.
pub struct BordersWriter<'tx> {
    current: CachedStatement<'tx>,
    cut: CachedStatement<'tx>,
    clear_borders_due: CachedStatement<'tx>,
    delete_sides: CachedStatement<'tx>,
    side: CachedStatement<'tx>,
    set_unreadable: CachedStatement<'tx>,
    /// The catalog's `borders_version` mark, read at each store.
    mark: CachedStatement<'tx>,
}

impl<'tx> BordersWriter<'tx> {
    pub(crate) fn new(tx: &'tx Transaction) -> Result<BordersWriter<'tx>> {
        Ok(BordersWriter {
            mark: tx.prepare_cached(META_VALUE)?,
            current: tx.prepare_cached(crate::current::IS_CURRENT)?,
            cut: tx.prepare_cached(
                "UPDATE analysis SET cut_left = ?2, cut_top = ?3, cut_right = ?4, cut_bottom = ?5,
                    width = coalesce(?6, width), height = coalesce(?7, height)
                 WHERE file_id = ?1",
            )?,
            clear_borders_due: tx.prepare_cached(CLEAR_BORDERS_DUE)?,
            delete_sides: tx.prepare_cached(DELETE_SIDES)?,
            side: tx.prepare_cached(
                "INSERT INTO border_sides(file_id, pass, edge, kind, class, depth, color, straight, dev, drift,
                    rejected)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )?,
            set_unreadable: tx.prepare_cached(SET_BORDERS_UNREADABLE)?,
        })
    }

    /// Record that the file's borders could not be looked for in this run (`borders_unreadable_run`, D15). The borders stay
    /// due. Returns whether it was stored: `false` for a stale file, or a catalog whose `borders_version` another build has
    /// taken (as [`Self::store_borders`]).
    pub fn store_unreadable(&mut self, item: &WorkItem) -> Result<bool> {
        let mark: i64 = self.mark.query_row(["borders_version"], |r| r.get(0))?;
        if mark != pg_model::versions::BORDERS_VERSION {
            return Ok(false);
        }
        if !crate::current::query_current(&mut self.current, item.id, &item.listed())? {
            return Ok(false);
        }
        one_row(self.set_unreadable.execute([item.id.get()])?, "a file whose borders are marked unreadable")?;
        Ok(true)
    }

    /// Record borders looked for (`Catalog::pending_borders`; `None`: not looked for), replacing what was there. `size`
    /// is the stored size the decode found, upright: the import's header read is corrected to it in the same write, so
    /// the cut and the size a crop of it keeps are one fact (`analysis_cut_stamp` marks the change); `None` keeps the
    /// stored size. Unless the file changed meanwhile (the import then analyzes it again, and the borders are due again)
    /// or a write of the app's into it is in progress (they stay due). Returns whether the borders were stored: `false`
    /// writes nothing, for a stale file or a catalog whose `borders_version` another build has taken.
    pub fn store_borders(
        &mut self,
        item: &WorkItem,
        size: Option<(u32, u32)>,
        borders: Option<&Detection>,
    ) -> Result<bool> {
        // A detection is this build's: it is stored only where the catalog's `borders_version` is this build's. Another
        // build's mark (a later build prepared the catalog meanwhile) refuses it: nothing is written, as with a stale row.
        let mark: i64 = self.mark.query_row(["borders_version"], |r| r.get(0))?;
        if mark != pg_model::versions::BORDERS_VERSION {
            return Ok(false);
        }
        if !crate::current::query_current(&mut self.current, item.id, &item.listed())? {
            return Ok(false);
        }
        let cut = borders.map(Detection::cut);
        // The analysis the borders are stored on is the one row there is for the file.
        one_row(
            self.cut.execute(params![
                item.id.get(),
                cut.map(|c| c[0]),
                cut.map(|c| c[1]),
                cut.map(|c| c[2]),
                cut.map(|c| c[3]),
                size.map(|s| s.0),
                size.map(|s| s.1),
            ])?,
            "an analysis whose borders are stored",
        )?;
        one_row(self.clear_borders_due.execute([item.id.get()])?, "a file whose borders are no longer due")?;
        // The sides a file had are replaced by these: how many there were is logged (zero for a file with none).
        let sides_cleared = self.delete_sides.execute([item.id.get()])?;
        tracing::debug!(file = item.id.get(), sides_cleared, "borders.sides.replaced");
        for s in borders.map_or(&[][..], |b| &b.sides) {
            let color = s.packed_color();
            // One row per side, or the statement fails: its count is checked.
            let changed = self.side.execute(params![
                item.id.get(),
                s.pass,
                s.edge.code(),
                s.kind.code(),
                s.class().code(),
                s.depth,
                color,
                s.straight,
                s.dev,
                s.drift,
                s.rejected.map(|r| r.code()),
            ])?;
            one_row(changed, "a border side")?;
        }
        Ok(true)
    }
}

/// The failure ledger's writes in a transaction of the caller's: the borders pass records and clears its rows in the
/// transaction that stores the borders, so a failure to write the ledger stores nothing of the batch.
pub struct LedgerWriter<'tx> {
    conn: &'tx Connection,
}

impl<'tx> LedgerWriter<'tx> {
    pub(crate) fn new(tx: &'tx Transaction) -> LedgerWriter<'tx> {
        LedgerWriter { conn: tx }
    }

    /// `record_failures_on`: whether a row changed. Refused (`false`, nothing written) when the catalog's mark for the pass
    /// is not this build's: a failure of this build's pass is for its own version only (`pass_mark_is_ours`).
    pub fn record(&mut self, pass: FilePass, failures: &[Failure], now: i64) -> Result<bool> {
        if !pass_mark_is_ours(self.conn, pass)? {
            return Ok(false);
        }
        record_failures_on(self.conn, pass, failures, now)
    }

    /// `clear_failures_on`: whether a row went.
    pub fn clear(&mut self, pass: FilePass, files: &[FileId]) -> Result<bool> {
        clear_failures_on(self.conn, pass, files)
    }
}

/// Whether the catalog's mark for `pass` is this build's: the thumbnail and borders passes' failures are for their own
/// version, so a catalog another build marked takes no record of this build's. The other passes have no version here.
pub(crate) fn pass_mark_is_ours(conn: &Connection, pass: FilePass) -> Result<bool> {
    let (key, ours) = match pass {
        FilePass::Thumbs => ("thumbs_version", pg_model::versions::THUMBS_VERSION),
        FilePass::Borders => ("borders_version", pg_model::versions::BORDERS_VERSION),
        _ => return Ok(true),
    };
    let stored: i64 = conn.query_row(META_VALUE, [key], |r| r.get(0))?;
    Ok(stored == ours)
}

/// The import's ledger is the triggers' (`analysis_import_*`, mirroring the failed analyses): no pass writes it.
fn written_by_its_pass(pass: FilePass) -> Result<()> {
    match pass {
        FilePass::Thumbs | FilePass::Borders => Ok(()),
        FilePass::Import => Err(Error::Invalid("the import's failures are kept by its analyses, not written".into())),
    }
}

/// The catalog files whose ledger writes the test fixture fails ([`crate::fixture::LedgerWritesFail`]), by the path SQLite
/// has for them: a connection to one of them fails its ledger writes, and a connection to any other file does not. A
/// connection a pass opens for itself on the file is the same file, so it fails too.
#[cfg(any(test, feature = "fixture"))]
pub(crate) static LEDGER_FAULT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The fixture's failure of a ledger write on `conn`, when `conn`'s file is one the fixture fails ([`LEDGER_FAULT`]).
#[cfg(any(test, feature = "fixture"))]
fn injected_ledger_fault(conn: &Connection) -> Result<()> {
    let faulted = LEDGER_FAULT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if conn.path().is_some_and(|file| faulted.iter().any(|f| f == file)) {
        return Err(Error::Invalid("the test fixture fails the ledger's writes".into()));
    }
    Ok(())
}

/// Record `failures` of `pass` (the thumbnails' or the borders'), found at `now`, on `conn`: one row per file, kept
/// only while the catalog has the file as the pass read it (one changed or gone since is not recorded). A failure
/// recorded already is updated only if its error or its retry changed, and keeps its serial. One statement for them
/// all. Whether a row changed (`changes()`): a failure that holds writes nothing.
pub(crate) fn record_failures_on(conn: &Connection, pass: FilePass, failures: &[Failure], now: i64) -> Result<bool> {
    written_by_its_pass(pass)?;
    #[cfg(any(test, feature = "fixture"))]
    injected_ledger_fault(conn)?;
    if failures.is_empty() {
        return Ok(false);
    }
    let rows: Vec<serde_json::Value> = failures
        .iter()
        .map(|f| {
            serde_json::json!([
                f.file_id.get(),
                f.mtime,
                f.size,
                f.turns.get(),
                kept_error(&f.error),
                i64::from(f.retry)
            ])
        })
        .collect();
    let rows = serde_json::to_string(&rows).map_err(Error::bare)?;
    let changed = conn
        .prepare_cached(
            "INSERT INTO file_failures(file_id, pass, mtime, size, rotation, error, retry, first_seen)
         SELECT f.id, ?1, f.mtime, f.size, f.turns, j.value ->> 4, j.value ->> 5, ?3
         FROM json_each(?2) j CROSS JOIN files f ON f.id = j.value ->> 0
         WHERE f.mtime = j.value ->> 1 AND f.size = j.value ->> 2 AND f.turns = j.value ->> 3 AND f.missing = 0
         ON CONFLICT(file_id, pass) DO UPDATE SET error = excluded.error, retry = excluded.retry
         WHERE file_failures.error IS NOT excluded.error OR file_failures.retry IS NOT excluded.retry",
        )?
        .execute(params![pass.key(), rows, now])?;
    Ok(changed > 0)
}

/// The results of `files` were made by `pass` (the thumbnails' or the borders'): their rows go, on `conn`. Whether a
/// row went.
pub(crate) fn clear_failures_on(conn: &Connection, pass: FilePass, files: &[FileId]) -> Result<bool> {
    written_by_its_pass(pass)?;
    #[cfg(any(test, feature = "fixture"))]
    injected_ledger_fault(conn)?;
    if files.is_empty() {
        return Ok(false);
    }
    let gone = conn
        .prepare_cached("DELETE FROM file_failures WHERE pass = ?1 AND file_id IN (SELECT value FROM json_each(?2))")?
        .execute(params![pass.key(), file_ids_json(files)?])?;
    Ok(gone > 0)
}

/// Whether `pass`'s ledger holds any of `files`, on `conn`: a read, so a clear of what isn't there takes no write lock.
pub(crate) fn failures_held(conn: &Connection, pass: FilePass, files: &[FileId]) -> Result<bool> {
    if files.is_empty() {
        return Ok(false);
    }
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM file_failures WHERE pass = ?1 AND file_id IN (SELECT value FROM json_each(?2)))",
        )?
        .query_row(params![pass.key(), file_ids_json(files)?], |r| r.get(0))?)
}

/// The files of `files` that `pass`'s ledger holds, on `conn`, in one read: the probe of a page of a pass's list (the
/// borders pass, plan 4.2), in place of a read of the whole ledger. Any row of the pass counts, hidden or not, as
/// `Catalog::recorded_failures` counts them.
pub(crate) fn failures_among(conn: &Connection, pass: FilePass, files: &[FileId]) -> Result<BTreeSet<FileId>> {
    if files.is_empty() {
        return Ok(BTreeSet::new());
    }
    let mut stmt = conn.prepare_cached(
        "SELECT file_id FROM file_failures WHERE pass = ?1 AND file_id IN (SELECT value FROM json_each(?2))",
    )?;
    let ids = stmt.query_map(params![pass.key(), file_ids_json(files)?], |r| r.get::<_, i64>(0))?;
    Ok(ids.map(|id| id.map(FileId::new)).collect::<rusqlite::Result<_>>()?)
}

/// The ids of `files`, as the JSON array the ledger's statements read with `json_each`.
fn file_ids_json(files: &[FileId]) -> Result<String> {
    serde_json::to_string(&files.iter().map(|f| f.get()).collect::<Vec<_>>()).map_err(Error::bare)
}

#[cfg(test)]
mod tests {
    use crate::browse::fixtures::{spelled, under_both_rules};
    use crate::error::{at_most_one_row, one_row};
    use crate::fixture::{self, raw};
    use crate::seen_count::{SETTLED, Settling};
    use crate::test_support::*;
    use crate::writers::PairsWritten;
    use crate::{Catalog, PairingWork, PairsBatch, Recorded, ScannedFile, WorkItem, queue};
    use pg_model::analysis::{Analysis, FileHash, ImageHashes, PixelHashes, Taken};
    use pg_model::bytes::ByteUnits;
    use pg_model::detection::Detection;
    use pg_model::ids::{FileId, FileIdentity, FolderId, ScanId};
    use pg_model::location::Location;
    use pg_model::media::Ext;
    use pg_model::name::Name;
    use pg_model::orientation::Orientation;
    use pg_model::rating::Rating;
    use pg_model::rules::PathRules;
    use pg_model::turns::Turns;
    use rusqlite::{OptionalExtension, params};
    use std::path::Path;

    fn a_scan_tells_a_file_found_as_it_was_from_one_that_changed(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        // The file's merged folder is the folder's key (`mfolders.key`).
        let key = rules.merged_key(&rules.merge(&full(rules, r"D:\x")));
        // Each scan begins just before it lists, as a walk does: a rename is then the file's only link, unseen, moved.
        let next = |c: &mut Catalog| -> ScanId { begin(c, &p(rules, r"D:\x")) };
        let scan = next(&mut c);
        assert!(scanned(&mut c, scan, "a.jpg", 10, 100), "new");
        // As it was: only marked seen by the scan.
        let scan = next(&mut c);
        assert!(!scanned(&mut c, scan, "a.jpg", 10, 100));
        assert_eq!(raw::file_row(&c), ("a.jpg".into(), 10, 100, 0, key.clone()));
        for (name, size, mtime) in [("A.jpg", 10, 100), ("b.jpg", 10, 100), ("b.jpg", 11, 100), ("b.jpg", 11, 101)] {
            let scan = next(&mut c);
            assert!(scanned(&mut c, scan, name, size, mtime), "{name} {size} {mtime}");
            assert_eq!(raw::file_row(&c), (name.into(), i64::try_from(size).unwrap(), mtime, 0, key.clone()));
        }
        // Back from missing.
        raw::set_missing(&c, FileId::new(1));
        let scan = next(&mut c);
        assert!(scanned(&mut c, scan, "b.jpg", 11, 101));
        assert_eq!(raw::file_row(&c).3, 0);
        let scan = next(&mut c);
        assert!(!scanned(&mut c, scan, "b.jpg", 11, 101));
    }

    under_both_rules!(
        a_scan_tells_a_file_found_as_it_was_from_one_that_changed,
        a_scan_tells_a_file_found_as_it_was_from_one_that_changed_windows,
        a_scan_tells_a_file_found_as_it_was_from_one_that_changed_posix
    );

    /// The scanner finding a file in D:\x with this identity and creation time (a.jpg, 10 bytes, mtime 100).
    fn found_as(c: &mut Catalog, scan: ScanId, identity: FileIdentity, created: Option<i64>) -> Recorded {
        let rules = c.rules();
        let prior = listed(c, &p(rules, r"D:\x"), &[(identity, "a.jpg")]).remove(0);
        let tx = c.tx().unwrap();
        let mut writer = tx.scan_writer(scan, &p(rules, r"D:\x")).unwrap();
        let folder = writer.folder(&p(rules, r"D:\x")).unwrap();
        let file = ScannedFile {
            identity,
            name: &Name::from("a.jpg"),
            ext: Ext::of_name("a.jpg").unwrap(),
            size: 10,
            mtime: 100,
            created,
            prior,
        };
        let recorded = writer.record_file(&folder, &file, &mut crate::test_support::left).unwrap();
        drop(writer);
        tx.commit().unwrap();
        recorded
    }

    /// The new file `identity` listed in D:\x under each of `names` in one batch (a file at several names, hard links),
    /// committed or dropped.
    fn batch_of_names(c: &mut Catalog, scan: ScanId, identity: FileIdentity, names: &[&str], commit: bool) {
        let rules = c.rules();
        let tx = c.tx().unwrap();
        let mut writer = tx.scan_writer(scan, &p(rules, r"D:\x")).unwrap();
        let folder = writer.folder(&p(rules, r"D:\x")).unwrap();
        for name in names {
            let name = Name::from(*name);
            let ext = Ext::of_name(&name.display()).unwrap();
            let file = ScannedFile { identity, name: &name, ext, size: 10, mtime: 100, created: None, prior: None };
            assert_eq!(writer.record_file(&folder, &file, &mut crate::test_support::left).unwrap(), Recorded::Changed);
        }
        drop(writer);
        if commit {
            tx.commit().unwrap();
        }
    }

    /// A batch's new rows are staged and written when it commits: a new file listed at two names in one batch is one file
    /// at two links, the file seen (and fresh, once) and both links seen; a batch dropped before its commit writes none,
    /// and leaves nothing staged. (A walk that does not settle: its new rows are fresh.)
    fn a_new_file_at_two_names_in_one_batch_is_one_file_at_two_links(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let scan = begin_unsettled(&mut c, &p(rules, r"D:\x"));
        let identity = FileIdentity::new(1, 7);
        let count = |c: &Catalog, sql: &str| -> i64 { c.conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        batch_of_names(&mut c, scan, identity, &["a.jpg", "b.jpg"], false);
        assert_eq!(count(&c, "SELECT count(*) FROM files") + count(&c, "SELECT count(*) FROM links"), 0, "dropped");
        assert_eq!(count(&c, "SELECT count(*) FROM temp.scan_new"), 0, "nothing left staged");
        assert_eq!(c.seen.seen(), 0);
        batch_of_names(&mut c, scan, identity, &["a.jpg", "b.jpg"], true);
        assert_eq!(count(&c, "SELECT count(*) FROM files WHERE unpaired = 1 AND missing = 0"), 1);
        let names: Vec<(i64, String)> =
            raw::rows_of(&c, "SELECT file_id, CAST(name AS TEXT) FROM links WHERE missing = 0 ORDER BY id", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            });
        let file = count(&c, "SELECT id FROM files");
        assert_eq!(names, [(file, "a.jpg".to_string()), (file, "b.jpg".to_string())]);
        assert_eq!(count(&c, "SELECT count(*) FROM temp.scan_seen WHERE unpaired = 1"), 1);
        assert_eq!(count(&c, "SELECT count(*) FROM temp.scan_seen_links"), 2);
        assert_eq!((c.seen.seen(), c.seen.fresh()), (1, 1), "the file counted once, as fresh");
        assert_eq!(count(&c, "SELECT count(*) FROM temp.scan_new"), 0, "the stage is emptied");
        assert_eq!(count(&c, "SELECT present FROM folders WHERE present > 0"), 2, "the folder counts both links");
    }

    /// The known file `identity` listed in D:\x as `name`, in a batch of its own, the disk answering `holds` for the
    /// places of its other links.
    fn record_name(
        c: &mut Catalog,
        scan: ScanId,
        identity: FileIdentity,
        name: &str,
        holds: &mut dyn FnMut(&Location, FileIdentity) -> bool,
    ) -> Recorded {
        let rules = c.rules();
        let prior = listed(c, &p(rules, r"D:\x"), &[(identity, name)]).remove(0);
        let tx = c.tx().unwrap();
        let mut writer = tx.scan_writer(scan, &p(rules, r"D:\x")).unwrap();
        let folder = writer.folder(&p(rules, r"D:\x")).unwrap();
        let name = Name::from(name);
        let ext = Ext::of_name(&name.display()).unwrap();
        let file = ScannedFile { identity, name: &name, ext, size: 10, mtime: 100, created: None, prior };
        let recorded = writer.record_file(&folder, &file, holds).unwrap();
        drop(writer);
        tx.commit().unwrap();
        recorded
    }

    /// Every name of a file is a link of it. A file listed at a new name while the place of its link still holds it (a
    /// hard link's other name) gets a second link, whichever name the walk lists first; and a hard-linked file renamed
    /// keeps the entry of the name it left, which the disk says no longer holds it, instead of a new one beside a stale one.
    fn a_new_name_moves_the_link_whose_place_left_it_and_is_a_new_link_beside_a_held_one(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let identity = FileIdentity::new(1, 7);
        let links = |c: &Catalog| -> Vec<(i64, String)> {
            raw::rows_of(c, "SELECT id, CAST(name AS TEXT) FROM links WHERE missing = 0 ORDER BY id", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
        };
        let scan = begin(&mut c, &p(rules, r"D:\x"));
        batch_of_names(&mut c, scan, identity, &["a.jpg"], true);
        assert_eq!(links(&c).len(), 1);
        let a = links(&c).first().map(|(id, _)| *id).unwrap();
        // A second name, listed first by the next walk: a.jpg still holds the file, so b.jpg is a link of its own.
        let scan = begin(&mut c, &p(rules, r"D:\x"));
        assert_eq!(record_name(&mut c, scan, identity, "b.jpg", &mut still_there), Recorded::Changed);
        assert_eq!(record_name(&mut c, scan, identity, "a.jpg", &mut still_there), Recorded::Same);
        let both = links(&c);
        assert_eq!(both.first(), Some(&(a, "a.jpg".to_string())), "a.jpg keeps its entry: {both:?}");
        assert_eq!(both.len(), 2, "{both:?}");
        let b = both.get(1).map(|(id, _)| *id).unwrap();
        // b.jpg renamed to c.jpg, listed before a.jpg: a.jpg still holds the file and b.jpg does not, so b.jpg's link moves.
        let scan = begin(&mut c, &p(rules, r"D:\x"));
        let b_left = &mut |place: &Location, _: FileIdentity| place.parts().last() != Some(&Name::from("b.jpg"));
        assert_eq!(record_name(&mut c, scan, identity, "c.jpg", b_left), Recorded::Changed);
        assert_eq!(record_name(&mut c, scan, identity, "a.jpg", b_left), Recorded::Same);
        assert_eq!(links(&c), [(a, "a.jpg".to_string()), (b, "c.jpg".to_string())], "c.jpg is b.jpg's entry, renamed");
        let renamed: i64 = c
            .conn
            .query_row("SELECT count(*) FROM files_log WHERE kind = 'renamed' AND link_id = ?1", [b], |r| r.get(0))
            .unwrap();
        assert_eq!(renamed, 1, "logged as the entry's rename");
    }

    under_both_rules!(
        a_new_name_moves_the_link_whose_place_left_it_and_is_a_new_link_beside_a_held_one,
        a_new_name_moves_the_link_whose_place_left_it_and_is_a_new_link_beside_a_held_one_windows,
        a_new_name_moves_the_link_whose_place_left_it_and_is_a_new_link_beside_a_held_one_posix
    );

    under_both_rules!(
        a_new_file_at_two_names_in_one_batch_is_one_file_at_two_links,
        a_new_file_at_two_names_in_one_batch_is_one_file_at_two_links_windows,
        a_new_file_at_two_names_in_one_batch_is_one_file_at_two_links_posix
    );

    fn a_volume_and_file_id_above_i64_max_are_kept_whole_and_found_again(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        let scan = begin(&mut c, &p(rules, r"D:\x"));
        let (volume, file) = (u64::MAX - 1, u64::MAX);
        assert_eq!(found_as(&mut c, scan, FileIdentity::new(volume, file), None), Recorded::Changed);
        let stored: (i64, i64) = c
            .conn
            .query_row("SELECT v.serial, f.file_ref FROM files f JOIN volumes v ON v.id = f.volume", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((stored.0.cast_unsigned(), stored.1.cast_unsigned()), (volume, file));
        // The same identity read back from the catalog is the same file: no new row.
        assert_eq!(found_as(&mut c, scan, FileIdentity::new(volume, file), None), Recorded::Same);
    }

    under_both_rules!(
        a_volume_and_file_id_above_i64_max_are_kept_whole_and_found_again,
        a_volume_and_file_id_above_i64_max_are_kept_whole_and_found_again_windows,
        a_volume_and_file_id_above_i64_max_are_kept_whole_and_found_again_posix
    );

    fn a_creation_time_fills_in_once_and_a_different_one_is_a_different_file(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        let scan = begin(&mut c, &p(rules, r"D:\x"));
        let identity = FileIdentity::new(1, 7);
        // Unknown on the first scan (a file system that doesn't give it), then known: it is filled in.
        assert_eq!(found_as(&mut c, scan, identity, None), Recorded::Changed);
        assert_eq!(found_as(&mut c, scan, identity, Some(5)), Recorded::Same);
        let created: Option<i64> =
            c.conn.query_row("SELECT created FROM files WHERE volume IS NOT NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(created, Some(5));
        // A different creation time is a different file: the row is displaced, and a new row takes the identity.
        assert_eq!(found_as(&mut c, scan, identity, Some(6)), Recorded::Changed);
        let rows: i64 = c.conn.query_row("SELECT count(*) FROM files", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 2);
        let displaced: bool = c
            .conn
            .query_row(
                "SELECT volume IS NULL AND unpaired = 1 AND created = 5 FROM files WHERE volume IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(displaced);
    }

    under_both_rules!(
        a_creation_time_fills_in_once_and_a_different_one_is_a_different_file,
        a_creation_time_fills_in_once_and_a_different_one_is_a_different_file_windows,
        a_creation_time_fills_in_once_and_a_different_one_is_a_different_file_posix
    );

    fn what_was_read_from_a_file_is_kept_only_while_the_file_is_as_listed(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let scan = begin(&mut c, &p(rules, r"D:\x"));
        assert!(scanned(&mut c, scan, "a.jpg", 10, 100));
        let stored = |c: &mut Catalog, item: &WorkItem| {
            let tx = c.tx().unwrap();
            let stored = tx.analysis_writer(versions().import).unwrap().store_failure(item, "a stand-in").unwrap();
            tx.commit().unwrap();
            stored
        };
        let item = next_work(&c);
        // A write of the app's into it in progress: it may have been read part-written.
        assert_eq!(c.queue_rotation(item.id, Turns::new(3)).unwrap().0, Turns::new(3), "the queued turns now");
        let job = c.next_write(0).unwrap().unwrap();
        let temp = p(rules, r"D:\x\a.jpg.tmp");
        let record = queue::TempRecord { hash: pg_model::analysis::FileHash([3; 32]), before: (10, 1) };
        assert!(c.record_write_temp(&job, &temp, pg_model::write::Write::Rotation(Turns::new(3)), record).unwrap());
        assert!(!stored(&mut c, &item));
        assert!(due(&c, item.id), "still due");
        assert!(c.write_done(&job, queue::WriteEffect::Nothing).unwrap().is_none(), "no rewrite, so no generations");
        // Changed since it was listed.
        assert!(scanned(&mut c, scan, "a.jpg", 11, 101));
        assert!(!stored(&mut c, &item));
        // Turned in the catalog since.
        turn_kept(&c, item.id, 1);
        let listed = next_work(&c);
        assert_eq!(listed.turns, Turns::new(1));
        let unturned = WorkItem { turns: Turns::new(0), ..listed.clone() };
        assert!(!stored(&mut c, &unturned));
        // As listed.
        assert!(stored(&mut c, &listed));
        assert!(!due(&c, item.id));
    }

    under_both_rules!(
        what_was_read_from_a_file_is_kept_only_while_the_file_is_as_listed,
        what_was_read_from_a_file_is_kept_only_while_the_file_is_as_listed_windows,
        what_was_read_from_a_file_is_kept_only_while_the_file_is_as_listed_posix
    );

    fn a_size_change_alone_moves_the_file_in_the_thumbnail_source(rules: PathRules) {
        // The scanner decides a file changed by its size and mtime, so a size change with the same mtime must reach
        // the thumbnail pass, or a thumbnail made from the old file would be kept. It is a new content generation: the
        // analysis of the old one no longer makes the file a source, and the new analysis brings it back at a later
        // change number (files.seq).
        use fixture::{File, insert};
        let c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        crate::fixture::state::add_scan(&c, 1, &spelled(rules, r"D:\x")).unwrap();
        crate::fixture::state::add_folder(&c, 1, &spelled(rules, r"D:\x")).unwrap();
        insert(&c, &[File::new(FileId::new(1), FolderId::new(1), "a.jpg", 10, 100)]).unwrap();
        raw::insert_analysis(&c, &raw::AnalysisRow::image(1, 10, 100));
        let before = raw::thumb_source_seq(&c, FileId::new(1));
        raw::set_size(&c, FileId::new(1), 11);
        assert!(raw::thumb_sources(&c).is_empty(), "the analysis of the old content still made the file a source");
        c.conn
            .execute_batch(
                "UPDATE analysis SET size = 11, content_gen = (SELECT content_gen FROM files WHERE id = 1)
                 WHERE file_id = 1",
            )
            .unwrap();
        assert!(raw::thumb_source_seq(&c, FileId::new(1)) > before);
    }

    under_both_rules!(
        a_size_change_alone_moves_the_file_in_the_thumbnail_source,
        a_size_change_alone_moves_the_file_in_the_thumbnail_source_windows,
        a_size_change_alone_moves_the_file_in_the_thumbnail_source_posix
    );

    /// One batch of the walk `scan` of `root`: each `(file index, name, creation time)` is recorded as the walk records it.
    fn record_batch(
        c: &mut Catalog,
        scan: ScanId,
        root: &pg_model::location::Location,
        files: &[(u64, &str, Option<i64>)],
    ) {
        let tx = c.tx().unwrap();
        let mut writer = tx.scan_writer(scan, root).unwrap();
        let folder = writer.folder(root).unwrap();
        for &(index, text, created) in files {
            let name = Name::from(text);
            let ext = Ext::of_name(text).unwrap();
            let file = crate::types::ScannedFile {
                identity: FileIdentity::new(1, index),
                name: &name,
                ext,
                size: 10,
                mtime: 100,
                created,
                prior: None,
            };
            let recorded = writer.record_file(&folder, &file, &mut crate::test_support::left).unwrap();
            tracing::debug!(?recorded, index, "writers.test.record");
        }
        drop(writer);
        tx.commit().unwrap();
    }

    /// The `(pending, unpaired, seq, changed)` of every file, by id.
    fn new_row_columns(c: &Catalog) -> Vec<(i64, i64, i64, i64)> {
        c.conn
            .prepare("SELECT pending, unpaired, seq, changed FROM files ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// A walk's batch records its new files pending (they have no analysis) and unpaired, all changed at one change
    /// number: the one past `meta.seq` before the batch. The next batch takes the next number. (The `files_added` trigger
    /// that did this is gone: a new row's change is set by its insert.) A walk that does not settle; one that does is
    /// [`a_walk_of_a_folder_with_no_link_writes_its_new_files_settled`].
    fn a_scans_new_files_are_pending_and_unpaired_under_one_change_number(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        let root = p(rules, &spelled(rules, r"D:\x"));
        let scan = begin_unsettled(&mut c, &root);
        let before = raw::meta_seq(&c);
        record_batch(&mut c, scan, &root, &[(1, "a.jpg", None), (2, "b.jpg", None)]);
        assert_eq!(raw::meta_seq(&c), before + 1, "the batch takes one number");
        assert_eq!(new_row_columns(&c), vec![(1, 1, before + 1, before + 1); 2]);
        record_batch(&mut c, scan, &root, &[(3, "c.jpg", None)]);
        assert_eq!(raw::meta_seq(&c), before + 2, "the next batch takes the next");
        assert_eq!(new_row_columns(&c)[2], (1, 1, before + 2, before + 2));
    }

    under_both_rules!(
        a_scans_new_files_are_pending_and_unpaired_under_one_change_number,
        a_scans_new_files_are_pending_and_unpaired_under_one_change_number_windows,
        a_scans_new_files_are_pending_and_unpaired_under_one_change_number_posix
    );

    /// The marks of the walk's set, `(id, unpaired)` by id.
    fn set_marks(c: &Catalog) -> Vec<(i64, i64)> {
        raw::rows_of(c, "SELECT id, unpaired FROM temp.scan_seen ORDER BY id", [], |r| Ok((r.get(0)?, r.get(1)?)))
    }

    /// A walk of a folder that holds no link writes its new files settled: pending as any new file, not unpaired, marked
    /// settled in the walk's set and not counted fresh, so the pairing reads none of them. A second name of a file it wrote
    /// keeps the mark. A walk of a folder that holds a link writes its new files unpaired.
    fn a_walk_of_a_folder_with_no_link_writes_its_new_files_settled(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        let root = p(rules, &spelled(rules, r"D:\x"));
        let scan = begin(&mut c, &root);
        let before = raw::meta_seq(&c);
        record_batch(&mut c, scan, &root, &[(1, "a.jpg", None), (2, "b.jpg", None)]);
        assert_eq!(new_row_columns(&c), vec![(1, 0, before + 1, before + 1); 2]);
        record_batch(&mut c, scan, &root, &[(1, "c.jpg", None)]);
        assert_eq!(set_marks(&c), vec![(1, SETTLED), (2, SETTLED)]);
        assert_eq!((c.seen.seen(), c.seen.fresh()), (2, 0));

        let again = begin(&mut c, &root);
        record_batch(&mut c, again, &root, &[(3, "d.jpg", None)]);
        assert_eq!(new_row_columns(&c)[2].1, 1, "the folder holds links: unpaired");
        assert_eq!(set_marks(&c), vec![(3, 1)]);
        assert_eq!((c.seen.seen(), c.seen.fresh()), (1, 1));
    }

    under_both_rules!(
        a_walk_of_a_folder_with_no_link_writes_its_new_files_settled,
        a_walk_of_a_folder_with_no_link_writes_its_new_files_settled_windows,
        a_walk_of_a_folder_with_no_link_writes_its_new_files_settled_posix
    );

    /// A settling walk that displaces a row (a file it wrote, listed again with another creation time) un-settles the rows
    /// it wrote settled, the displaced one's too: each is unpaired and fresh in the set, as a walk that does not settle
    /// would have them, and the walk writes its new rows unpaired from then on. A displace in a batch that rolls back
    /// un-settles nothing, and the walk still settles.
    fn a_displace_unsettles_the_walks_rows_and_ends_its_settling(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        let root = p(rules, &spelled(rules, r"D:\x"));
        let scan = begin(&mut c, &root);
        record_batch(&mut c, scan, &root, &[(1, "a.jpg", Some(5)), (2, "b.jpg", None)]);
        {
            let tx = c.tx().unwrap();
            let mut writer = tx.scan_writer(scan, &root).unwrap();
            let folder = writer.folder(&root).unwrap();
            let name = Name::from("a.jpg");
            let ext = Ext::of_name("a.jpg").unwrap();
            let identity = FileIdentity::new(1, 1);
            let file = ScannedFile { identity, name: &name, ext, size: 10, mtime: 100, created: Some(6), prior: None };
            // A new creation time on a row the walk has: the row is displaced, which is a change.
            assert_eq!(
                writer.record_file(&folder, &file, &mut crate::test_support::left).unwrap(),
                Recorded::Changed,
                "a new creation time displaces the row"
            );
        }
        assert!(c.seen.settles(), "rolled back: still settling");
        assert_eq!(set_marks(&c), vec![(1, SETTLED), (2, SETTLED)]);
        record_batch(&mut c, scan, &root, &[(1, "a.jpg", Some(6))]);
        assert!(!c.seen.settles());
        // Row 1 displaced (no identity), row 2 written settled before, row 3 the identity's new row: all unpaired.
        assert_eq!(new_row_columns(&c).iter().map(|r| r.1).collect::<Vec<_>>(), vec![1, 1, 1]);
        assert_eq!(set_marks(&c), vec![(1, 1), (2, 1), (3, 1)]);
        assert_eq!((c.seen.seen(), c.seen.fresh()), (3, 3));
        record_batch(&mut c, scan, &root, &[(4, "e.jpg", None)]);
        assert_eq!(new_row_columns(&c)[3].1, 1, "written unpaired after the displace");
    }

    under_both_rules!(
        a_displace_unsettles_the_walks_rows_and_ends_its_settling,
        a_displace_unsettles_the_walks_rows_and_ends_its_settling_windows,
        a_displace_unsettles_the_walks_rows_and_ends_its_settling_posix
    );

    /// A walk that continues a stopped first import (`test_support::begin` chooses its rule as `begin_scan` does) writes
    /// settled only the new files in the folders it makes, on the walked folder's volume. A new file in a folder the
    /// stopped walk wrote (here a file saved over `a.jpg` while the app was closed) is unpaired, for the pairing to match
    /// with the row it replaced; so is one on another volume.
    fn a_continued_first_import_settles_only_the_new_files_of_the_folders_it_makes(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        let root = p(rules, &spelled(rules, r"D:\x"));
        let made = root.child(&Name::from("n"));
        assert!(c.add_root(&root).unwrap());
        let on_root = |index| FileIdentity::new(root.volume(), index);
        let record = |c: &mut Catalog, scan: ScanId, folder: &Location, files: &[(FileIdentity, &str)]| {
            let tx = c.tx().unwrap();
            let mut writer = tx.scan_writer(scan, &root).unwrap();
            let folder = writer.folder(folder).unwrap();
            for &(identity, text) in files {
                let name = Name::from(text);
                let ext = Ext::of_name(text).unwrap();
                let file = ScannedFile { identity, name: &name, ext, size: 10, mtime: 100, created: None, prior: None };
                let recorded = writer.record_file(&folder, &file, &mut crate::test_support::left).unwrap();
                tracing::debug!(?recorded, ?identity, "writers.test.record");
            }
            drop(writer);
            tx.commit().unwrap();
        };
        let first = begin(&mut c, &root);
        record(&mut c, first, &root, &[(on_root(1), "a.jpg")]);
        // Stopped: the walk finished nothing, so the next one continues it.
        let again = begin(&mut c, &root);
        assert!(matches!(c.seen.settling(), Settling::NewFolders { .. }), "{:?}", c.seen.settling());
        record(&mut c, again, &root, &[(on_root(2), "a.jpg")]);
        let elsewhere = FileIdentity::new(root.volume() + 1, 4);
        record(&mut c, again, &made, &[(on_root(3), "c.jpg"), (elsewhere, "d.jpg")]);
        let unpaired: Vec<i64> = new_row_columns(&c).iter().map(|r| r.1).collect();
        assert_eq!(unpaired, vec![0, 1, 0, 1], "settled by the first walk; saved over; made; another volume");
        assert_eq!(set_marks(&c), vec![(2, 1), (3, SETTLED), (4, 1)]);
        assert_eq!((c.seen.seen(), c.seen.fresh()), (3, 2));
    }

    under_both_rules!(
        a_continued_first_import_settles_only_the_new_files_of_the_folders_it_makes,
        a_continued_first_import_settles_only_the_new_files_of_the_folders_it_makes_windows,
        a_continued_first_import_settles_only_the_new_files_of_the_folders_it_makes_posix
    );

    /// The same identity with another creation time is another file: its row is displaced (it keeps its id and loses
    /// its identity, and that is a change of its `missing`), and a new row is made for the identity. The new row takes
    /// the batch's number, the newest, as any new row of the batch does.
    fn a_displaced_files_new_row_takes_the_batch_number(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        let root = p(rules, &spelled(rules, r"D:\x"));
        let scan = begin(&mut c, &root);
        record_batch(&mut c, scan, &root, &[(1, "a.jpg", Some(5))]);
        let before = raw::meta_seq(&c);
        record_batch(&mut c, scan, &root, &[(1, "a.jpg", Some(6))]);
        let displaced: (Option<i64>, i64) = c
            .conn
            .query_row("SELECT volume, unpaired FROM files WHERE id = 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(displaced, (None, 1), "the old row lost its identity");
        let (pending, unpaired, seq, changed): (i64, i64, i64, i64) = c
            .conn
            .query_row("SELECT pending, unpaired, seq, changed FROM files WHERE id = 2", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .unwrap();
        assert_eq!((pending, unpaired), (1, 1));
        assert!(seq > before, "past the displacement's own number");
        assert_eq!((seq, changed), (raw::meta_seq(&c), raw::meta_seq(&c)));
    }

    under_both_rules!(
        a_displaced_files_new_row_takes_the_batch_number,
        a_displaced_files_new_row_takes_the_batch_number_windows,
        a_displaced_files_new_row_takes_the_batch_number_posix
    );

    /// A file a planned batch lists ([`planned_walks`]): in the walked folder or its subfolder `s`, by its identity, at a
    /// name, as listed.
    #[derive(Clone, Debug)]
    struct Listing {
        sub: bool,
        identity: FileIdentity,
        name: &'static str,
        size: u64,
        mtime: i64,
        created: Option<i64>,
    }

    /// A planned batch: its files, in the order they are recorded; the names whose places the disk says the file left
    /// (every other place still holds it); and whether it commits or is dropped.
    #[derive(Clone, Debug)]
    struct PlannedBatch {
        files: Vec<Listing>,
        left: Vec<&'static str>,
        commit: bool,
    }

    /// What a batch did, as the walk sees it: each record's result, the new files and links staged, the batch's change
    /// number, the rows its commit added to `files` and `links`, and then the walk's count of its marks (seen, fresh) and
    /// which of its new rows it still settles.
    type BatchDid = (Vec<Recorded>, (u64, u64), Option<i64>, (i64, i64), (u64, u64, Settling));

    /// How a planned walk begins: as `begin_scan` does (`test_support::begin`: settling every new row when its folder
    /// holds no link), with its new rows left to the pairing (`begin_unsettled`), or settling the new rows on volume 1 in
    /// the folders above the greatest folder id less `back` (a continued first import's rule, `Settling::NewFolders`, here
    /// on a folder that may hold another root's rows: the writer applies the rule it is given).
    #[derive(Clone, Copy, Debug)]
    enum Begins {
        AsBeginScan,
        Unsettled,
        NewFolders { back: i64 },
    }

    /// The names a planned batch lists: of both kinds (a file listed as a video after an image takes the kind).
    const PLANNED_NAMES: [&str; 6] = ["a.jpg", "b.jpg", "c.jpg", "d.png", "e.mp4", "f.jpg"];

    /// Walks of `D:\x` for the writer's differential test, made from `seed`: each walk begins as [`Begins`] picks, and
    /// lists batches of files. A file is one of six identities of volume 1 met again and again (so at several names in a
    /// batch and across batches, moved, and with another creation time, displaced), one of the two files of the other
    /// root `D:\y`, a file of volume 2, or a new identity; a quarter of the batches are longer than one stage insert of 64
    /// rows. Some batches are dropped.
    fn planned_walks(seed: u64) -> Vec<(Begins, Vec<PlannedBatch>)> {
        let mut mix = Rng::new(seed);
        let mut fresh = 1000_u64;
        let mut pick = |mix: &mut Rng| -> FileIdentity {
            match mix.below(16) {
                k @ 0..=5 => FileIdentity::new(1, u64::try_from(k).unwrap() + 1),
                6 => FileIdentity::new(1, 100),
                7 => FileIdentity::new(1, 101),
                8 => FileIdentity::new(2, 1),
                _ => {
                    fresh += 1;
                    FileIdentity::new(1, fresh)
                }
            }
        };
        (0..2 + mix.below(2))
            .map(|_| {
                let begins = match mix.below(4) {
                    0 | 1 => Begins::AsBeginScan,
                    2 => Begins::Unsettled,
                    _ => Begins::NewFolders { back: i64::try_from(mix.below(2)).unwrap() },
                };
                let batches = (0..1 + mix.below(4))
                    .map(|_| {
                        let n = if mix.below(4) == 0 { 64 + mix.below(80) } else { 1 + mix.below(12) };
                        let files = (0..n)
                            .map(|_| Listing {
                                sub: mix.below(3) == 0,
                                identity: pick(&mut mix),
                                name: PLANNED_NAMES[mix.below(PLANNED_NAMES.len())],
                                size: [10, 11][mix.below(2)],
                                mtime: [100, 101][mix.below(2)],
                                created: [None, Some(5), Some(6)][mix.below(3)],
                            })
                            .collect();
                        let left = PLANNED_NAMES.iter().copied().filter(|_| mix.below(2) == 0).collect();
                        PlannedBatch { files, left, commit: mix.below(5) != 0 }
                    })
                    .collect();
                (begins, batches)
            })
            .collect()
    }

    /// Writes `batch` of the walk `scan` of `root` in a transaction of its own: set-based (the batch classified first, as
    /// the walk does, and the stage written by `flush_staged`), or by the oracle (no classification, and the stage written
    /// and marked row by row, `Tx::row_by_row`). Each file's prior is read before the batch, as a walk reads its folder's
    /// rows before it lists them.
    fn write_planned(
        c: &mut Catalog,
        scan: ScanId,
        root: &Location,
        batch: &PlannedBatch,
        set_based: bool,
    ) -> BatchDid {
        let sub = root.child(&Name::from("s"));
        let names: Vec<Name> = batch.files.iter().map(|l| Name::from(l.name)).collect();
        let mut priors = vec![None; batch.files.len()];
        for (in_sub, folder) in [(false, root), (true, &sub)] {
            let at: Vec<usize> = (0..batch.files.len()).filter(|&i| batch.files[i].sub == in_sub).collect();
            let listing: Vec<(FileIdentity, &str)> =
                at.iter().map(|&i| (batch.files[i].identity, batch.files[i].name)).collect();
            for (&i, prior) in at.iter().zip(listed(c, folder, &listing)) {
                priors[i] = prior;
            }
        }
        fn count(c: &Catalog, sql: &str) -> i64 {
            c.conn.query_row(sql, [], |r| r.get(0)).unwrap()
        }
        let before = (count(c, "SELECT count(*) FROM files"), count(c, "SELECT count(*) FROM links"));
        let tx = c.tx().unwrap();
        if !set_based {
            tx.row_by_row();
        }
        let mut writer = tx.scan_writer(scan, root).unwrap();
        if set_based {
            writer.classify(batch.files.iter().map(|l| l.identity)).unwrap();
        }
        let left: Vec<Name> = batch.left.iter().map(|name| Name::from(*name)).collect();
        let mut holds = |place: &Location, _: FileIdentity| !place.parts().last().is_some_and(|n| left.contains(n));
        let mut recorded = Vec::new();
        for ((l, name), prior) in batch.files.iter().zip(&names).zip(priors) {
            let folder = writer.folder(if l.sub { &sub } else { root }).unwrap();
            let ext = Ext::of_name(l.name).unwrap();
            let file = ScannedFile {
                identity: l.identity,
                name,
                ext,
                size: l.size,
                mtime: l.mtime,
                created: l.created,
                prior,
            };
            recorded.push(writer.record_file(&folder, &file, &mut holds).unwrap());
        }
        let (staged, change) = (writer.staged_counts(), writer.change_number());
        drop(writer);
        if batch.commit {
            tx.commit().unwrap();
        } else {
            drop(tx);
        }
        let added =
            (count(c, "SELECT count(*) FROM files") - before.0, count(c, "SELECT count(*) FROM links") - before.1);
        (recorded, staged, change, added, (c.seen.seen(), c.seen.fresh(), c.seen.settling()))
    }

    /// The rows a batch writes or reads after it, each table read whole in a fixed order: the files and links, the
    /// folders they count, the volumes, the log, the counters, the change number, the AUTOINCREMENT high marks, the walk's
    /// sets, and the stage (empty between batches). Not the walk's own rows (`scans`, `scan_leases`), which hold times.
    fn catalog_dump(c: &Catalog) -> Vec<(&'static str, Vec<Vec<rusqlite::types::Value>>)> {
        const READS: [&str; 12] = [
            "SELECT * FROM files ORDER BY id",
            "SELECT * FROM links ORDER BY id",
            "SELECT * FROM folders ORDER BY id",
            "SELECT * FROM mfolders ORDER BY id",
            "SELECT * FROM volumes ORDER BY id",
            "SELECT * FROM files_log ORDER BY seq",
            "SELECT * FROM counts",
            "SELECT value FROM meta WHERE key = 'seq'",
            "SELECT name, seq FROM sqlite_sequence WHERE name IN ('files', 'links') ORDER BY name",
            "SELECT * FROM temp.scan_seen ORDER BY id",
            "SELECT * FROM temp.scan_seen_links ORDER BY id",
            "SELECT * FROM temp.scan_new ORDER BY n",
        ];
        READS
            .iter()
            .map(|&sql| {
                let mut stmt = c.conn.prepare(sql).unwrap();
                let columns = stmt.column_count();
                let rows = stmt
                    .query_map([], |r| {
                        (0..columns)
                            .map(|i| r.get::<_, rusqlite::types::Value>(i))
                            .collect::<rusqlite::Result<Vec<_>>>()
                    })
                    .unwrap()
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap();
                (sql, rows)
            })
            .collect()
    }

    /// The batch writer writes what the row-by-row writer did: on 32 seeds of planned walks ([`planned_walks`]), each batch
    /// written set-based (classified first, staged rows inserted 64, 8 and 1 at a time, new rows marked seen by one
    /// statement per set) on one catalog and by the oracle (no classification, rows inserted and marked one at a time)
    /// on a copy, the two catalogs hold the same rows after every batch, committed or dropped: files, links, folders and
    /// their counts, the log, the change numbers, the walk's sets. Each batch also says the same to the walk (each
    /// record's result, its staged counts and change number, the walk's marks and settling), and balances: a committed
    /// batch adds the files and links it staged, a dropped one none. A walk settles its new rows as `begin_scan` would, or
    /// none, or per row by a continued first import's rule, which the oracle checks each new row against ([`Begins`]).
    /// The other root's walk (`D:\y`) goes first; between walks some files go missing, as a sweep leaves them.
    fn the_batch_writer_writes_what_the_row_by_row_writer_did(rules: PathRules) {
        let (x, y) = (p(rules, r"D:\x"), p(rules, r"D:\y"));
        let other_root = PlannedBatch {
            files: [(100, "y1.jpg"), (101, "y2.jpg")]
                .map(|(index, name)| Listing {
                    sub: false,
                    identity: FileIdentity::new(1, index),
                    name,
                    size: 10,
                    mtime: 100,
                    created: Some(5),
                })
                .to_vec(),
            left: Vec::new(),
            commit: true,
        };
        // The batches of walks under `Settling::NewFolders` after which the walk's set held both settled and unpaired
        // marks: the per-row rule's split, which the property must cover.
        let mut per_row = 0;
        for seed in 0..32 {
            let walks = planned_walks(seed);
            let made = || {
                let c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
                assert!(c.add_root(&x).unwrap());
                assert!(c.add_root(&y).unwrap());
                c
            };
            let (mut new, mut old) = (made(), made());
            for (c, set_based) in [(&mut new, true), (&mut old, false)] {
                let scan = begin(c, &y);
                // This first walk's counts are not compared; the batches below are, count by count and row by row. They are logged.
                let first = write_planned(c, scan, &y, &other_root, set_based);
                tracing::debug!(?first, set_based, "writers.test.first_walk");
            }
            let mut mix = Rng::new(seed ^ 0x5eed);
            for (w, (begins, batches)) in walks.iter().enumerate() {
                if w > 0 {
                    // A file goes missing by its links (`raw::set_missing`), so only the files that have links are picked.
                    let linked: Vec<i64> = new
                        .conn
                        .prepare("SELECT DISTINCT file_id FROM links ORDER BY file_id")
                        .unwrap()
                        .query_map([], |r| r.get(0))
                        .unwrap()
                        .map(Result::unwrap)
                        .collect();
                    let gone: Vec<i64> = if linked.is_empty() {
                        Vec::new()
                    } else {
                        (0..mix.below(3)).map(|_| linked[mix.below(linked.len())]).collect()
                    };
                    for c in [&mut new, &mut old] {
                        for &id in &gone {
                            raw::set_missing(c, FileId::new(id));
                        }
                    }
                }
                let begin_walk = |c: &mut Catalog| match *begins {
                    Begins::AsBeginScan => begin(c, &x),
                    Begins::Unsettled => begin_unsettled(c, &x),
                    Begins::NewFolders { back } => {
                        let last: i64 = c.conn.query_row("SELECT max(id) FROM folders", [], |r| r.get(0)).unwrap();
                        let volume = c.conn.query_row("SELECT id FROM volumes WHERE serial = 1", [], |r| r.get(0));
                        let settling = Settling::NewFolders { above: last - back, volume: volume.unwrap() };
                        begin_settling(c, &x, settling)
                    }
                };
                let (scan_new, scan_old) = (begin_walk(&mut new), begin_walk(&mut old));
                for (b, batch) in batches.iter().enumerate() {
                    let did = write_planned(&mut new, scan_new, &x, batch, true);
                    let oracle = write_planned(&mut old, scan_old, &x, batch, false);
                    let context = format!("seed {seed}, walk {w}, batch {b}: {batch:?}");
                    assert_eq!(did, oracle, "{context}");
                    let (_, staged, _, added, _) = &did;
                    let expected = if batch.commit {
                        (i64::try_from(staged.0).unwrap(), i64::try_from(staged.1).unwrap())
                    } else {
                        (0, 0)
                    };
                    assert_eq!(*added, expected, "{context}: the rows written are the rows staged");
                    assert_eq!(catalog_dump(&new), catalog_dump(&old), "{context}");
                    if matches!(begins, Begins::NewFolders { .. }) {
                        let marked = |mark: i64| -> i64 {
                            let sql = "SELECT count(*) FROM temp.scan_seen WHERE unpaired = ?1";
                            new.conn.query_row(sql, [mark], |r| r.get(0)).unwrap()
                        };
                        if marked(SETTLED) > 0 && marked(1) > 0 {
                            per_row += 1;
                        }
                    }
                }
            }
        }
        assert!(per_row > 0, "no walk under the continued first import's rule marked rows of both kinds");
    }

    under_both_rules!(
        the_batch_writer_writes_what_the_row_by_row_writer_did,
        the_batch_writer_writes_what_the_row_by_row_writer_did_windows,
        the_batch_writer_writes_what_the_row_by_row_writer_did_posix
    );

    fn thumb_sources_is_the_analysed_files_with_their_folders(rules: PathRules) {
        use fixture::{File, insert};
        let c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        crate::fixture::state::add_scan(&c, 1, &spelled(rules, r"D:\x")).unwrap();
        crate::fixture::state::add_folder(&c, 1, &spelled(rules, r"D:\x")).unwrap();
        crate::fixture::state::add_folder(&c, 2, &spelled(rules, r"D:\x\sub")).unwrap();
        insert(
            &c,
            &[
                File::new(FileId::new(1), FolderId::new(1), "a.jpg", 10, 100),
                File::new(FileId::new(2), FolderId::new(2), "b.jpg", 10, 100),
                File::new(FileId::new(3), FolderId::new(1), "c.jpg", 10, 100),
            ],
        )
        .unwrap();
        // File 1 analyzed (a source), file 2 failed and file 3 not analyzed (neither can have a thumbnail).
        raw::insert_analysis(&c, &raw::AnalysisRow::image(1, 10, 100));
        raw::insert_analysis(
            &c,
            &raw::AnalysisRow { error: Some("unreadable"), ..raw::AnalysisRow::image(2, 10, 100) },
        );
        assert_eq!(raw::thumb_sources(&c), [(1, p(rules, r"D:\x"))]);
        // An image has no poster time.
        let poster: Option<i64> = c.conn.query_row("SELECT poster_ms FROM thumb_sources", [], |r| r.get(0)).unwrap();
        assert_eq!(poster, None);
        // The clock is the catalog's change number, as the pass reads it.
        assert_eq!(raw::thumb_clock(&c), raw::meta_seq(&c));
        // A change number's range of the view still reads files_seq (the cache's join over it is tested there).
        let plan = raw::query_plan(&c, "SELECT id FROM thumb_sources WHERE seq > ?1", [-1]);
        assert!(plan.contains("files_seq"), "{plan:?}");
    }

    under_both_rules!(
        thumb_sources_is_the_analysed_files_with_their_folders,
        thumb_sources_is_the_analysed_files_with_their_folders_windows,
        thumb_sources_is_the_analysed_files_with_their_folders_posix
    );

    fn borders_are_looked_for_after_the_import_and_again_after_a_new_detector(rules: PathRules) {
        use pg_model::detection::{Edge, Kind as SideKind, Reason, Side};
        use pg_model::query::{BorderFacet, Query, Sort};

        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let scan = begin(&mut c, &p(rules, r"D:\x"));
        assert!(scanned(&mut c, scan, "a.jpg", 10, 100));
        let item = next_work(&c);
        let solid = |edge| Side {
            pass: 0,
            edge,
            kind: SideKind::Solid,
            depth: 41,
            color: Some([0, 0, 0]),
            straight: 1.0,
            dev: Some(0.0),
            drift: Some(0.5),
            rejected: None,
        };
        let sky = Side {
            pass: 0,
            edge: Edge::Left,
            kind: SideKind::Blur,
            depth: 30,
            color: None,
            straight: 0.75,
            dev: None,
            drift: None,
            rejected: Some(Reason::UnpairedBlur),
        };
        let found = Detection {
            width: 400,
            height: 300,
            content: [0, 41, 400, 259],
            sides: [solid(Edge::Top), solid(Edge::Bottom), sky].into_iter().collect(),
        };
        let analysis = Analysis {
            version: pg_model::versions::IMPORT_VERSION,
            orientation: Orientation::UPRIGHT,
            exif_orientation: Orientation::UPRIGHT,
            width: 400,
            height: 300,
            frames: 1,
            taken: None,
            media: a_jpeg(),
        };
        let tx = c.tx().unwrap();
        assert!(tx.analysis_writer(versions().import).unwrap().store_analysis(&item, &analysis).unwrap());
        tx.commit().unwrap();
        // The import leaves them to the borders pass.
        assert_eq!(raw::cut_sides(&c), [None; 4]);
        let due = c.pending_borders(&crate::test_support::all_roots(&c)).unwrap();
        assert_eq!(due.items.iter().map(|d| d.id).collect::<Vec<_>>(), [item.id]);
        let (_, since) = changed_files_since(&c, 0);
        let tx = c.tx().unwrap();
        assert!(tx.borders_writer().unwrap().store_borders(&due.items[0], Some((400, 300)), Some(&found)).unwrap());
        tx.commit().unwrap();
        assert_eq!(raw::cut_sides(&c), [Some(0), Some(41), Some(0), Some(41)]);
        // The cut and its sides (`analysis_cut_stamp`, `border_sides_stamp_insert`) name the file to a client that keeps
        // its list.
        assert_eq!(changed_files_since(&c, since).0, [item.id], "the borders name their file");
        assert_eq!(c.border_sides(item.id).unwrap(), found.sides);
        assert!(c.pending_borders(&crate::test_support::all_roots(&c)).unwrap().is_empty());

        // The grid's entry, the filters and the sort.
        let list = |c: &Catalog, q: Query| -> Vec<pg_model::grid::Entry> {
            c.list_grid(&pg_model::rules::Merged::default(), true, &q, Sort::default()).unwrap()
        };
        let entry = list(&c, Query::default()).remove(0);
        assert_eq!(entry.borders, pg_model::grid::Borders::Found);
        let [x, y, w, h] = entry.content().unwrap();
        assert!(
            x.abs() < 1e-9
                && (w - 1.0).abs() < 1e-9
                && (y - 41.0 / 300.0).abs() < 1e-9
                && (h - 218.0 / 300.0).abs() < 1e-9
        );
        let only = |b: Vec<BorderFacet>| Query { borders: b, ..Query::default() };
        assert_eq!(list(&c, only(vec![BorderFacet::Black])).len(), 1);
        assert!(list(&c, only(vec![BorderFacet::Blur, BorderFacet::None])).is_empty());
        let counts = c.facets(&pg_model::rules::Merged::default(), true, &Query::default()).unwrap().borders;
        assert_eq!(counts.iter().find(|(b, _)| *b == BorderFacet::Black).unwrap().1, 1);
        assert_eq!(counts.iter().find(|(b, _)| *b == BorderFacet::Blur).unwrap().1, 0);

        // Marked as not a border: no border to the filters, the mark to the review.
        c.set_border_mark(item.id, true).unwrap();
        assert_eq!(list(&c, Query::default())[0].borders, pg_model::grid::Borders::Marked);
        assert!(list(&c, only(vec![BorderFacet::Black])).is_empty());
        assert_eq!(list(&c, only(vec![BorderFacet::None])).len(), 1);
        assert_eq!(list(&c, Query { border_marked: Some(true), ..Query::default() }).len(), 1);

        // A new detector: due again, without a new import; the mark stays.
        raw::older_borders_version(&c);
        raw::start_borders_version(&c);
        assert!(c.pending_import(&crate::test_support::all_roots(&c)).unwrap().is_empty());
        let due = c.pending_borders(&crate::test_support::all_roots(&c)).unwrap();
        assert_eq!(due.len(), 1);
        let tx = c.tx().unwrap();
        assert!(
            tx.borders_writer()
                .unwrap()
                .store_borders(&due.items[0], Some((400, 300)), Some(&Detection::none(400, 300)))
                .unwrap()
        );
        tx.commit().unwrap();
        assert_eq!(raw::cut_sides(&c), [Some(0); 4]);
        assert!(c.border_sides(item.id).unwrap().is_empty());
        assert!(c.pending_borders(&crate::test_support::all_roots(&c)).unwrap().is_empty());
        assert_eq!(list(&c, Query::default())[0].borders, pg_model::grid::Borders::None);
        assert_eq!(raw::border_marks(&c), 1);

        // Analyzed again (the file changed): the old borders go, the new ones are due.
        let tx = c.tx().unwrap();
        assert!(tx.borders_writer().unwrap().store_borders(&due.items[0], Some((400, 300)), Some(&found)).unwrap());
        assert!(tx.analysis_writer(versions().import).unwrap().store_analysis(&item, &analysis).unwrap());
        tx.commit().unwrap();
        assert_eq!(raw::cut_sides(&c), [None; 4]);
        assert!(c.border_sides(item.id).unwrap().is_empty());
        assert_eq!(c.pending_borders(&crate::test_support::all_roots(&c)).unwrap().len(), 1);
    }

    under_both_rules!(
        borders_are_looked_for_after_the_import_and_again_after_a_new_detector,
        borders_are_looked_for_after_the_import_and_again_after_a_new_detector_windows,
        borders_are_looked_for_after_the_import_and_again_after_a_new_detector_posix
    );

    /// A later build's borders mark refuses this build's detection: the store reports it, and nothing is written (the
    /// file stays due, and the cut is still the one it had).
    fn a_later_borders_mark_refuses_the_store_and_writes_nothing(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let scan = begin(&mut c, &p(rules, r"D:\x"));
        assert!(scanned(&mut c, scan, "a.jpg", 10, 100));
        let item = next_work(&c);
        store_for(&mut c, item.id.get(), &picture([1; 32], 100));
        raw::newer_borders_version(&c);

        let tx = c.tx().unwrap();
        let stored = tx
            .borders_writer()
            .unwrap()
            .store_borders(&item, Some((400, 300)), Some(&Detection::none(400, 300)))
            .unwrap();
        tx.commit().unwrap();
        assert!(!stored, "a later build's mark refuses the store");
        assert_eq!(raw::cut_sides(&c), [None; 4], "nothing was written");
        let due = c.pending_borders(&crate::test_support::all_roots(&c)).unwrap();
        assert_eq!(due.items.iter().map(|d| d.id).collect::<Vec<_>>(), [item.id], "the file stays due");
    }

    under_both_rules!(
        a_later_borders_mark_refuses_the_store_and_writes_nothing,
        a_later_borders_mark_refuses_the_store_and_writes_nothing_windows,
        a_later_borders_mark_refuses_the_store_and_writes_nothing_posix
    );

    /// The borders the grid shows are a change of the file (`files.changed`): storing them, a changed cut, removed
    /// sides and a removed analysis each stamp it. Its thumbnails' source (`files.seq`) is not touched.
    fn borders_stamp_the_file_as_changed_and_not_its_thumbnails(rules: PathRules) {
        use pg_model::detection::{Edge, Kind as SideKind, Side};

        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let scan = begin(&mut c, &p(rules, r"D:\x"));
        assert!(scanned(&mut c, scan, "a.jpg", 10, 100));
        let item = next_work(&c);
        let analysis = Analysis {
            version: pg_model::versions::IMPORT_VERSION,
            orientation: Orientation::UPRIGHT,
            exif_orientation: Orientation::UPRIGHT,
            width: 400,
            height: 300,
            frames: 1,
            taken: None,
            media: a_jpeg(),
        };
        let tx = c.tx().unwrap();
        assert!(tx.analysis_writer(versions().import).unwrap().store_analysis(&item, &analysis).unwrap());
        tx.commit().unwrap();
        let seq = |c: &Catalog| -> i64 {
            c.conn.query_row("SELECT seq FROM files WHERE id = ?1", [item.id.get()], |r| r.get(0)).unwrap()
        };
        let thumbs = seq(&c);
        // Each step is a change of the file, after the change number before it.
        let stamped = |c: &Catalog, since: i64| -> i64 {
            let (changed, now) = changed_files_since(c, since);
            assert_eq!(changed, [item.id]);
            assert_eq!(seq(c), thumbs, "the thumbnails' source is not changed");
            now
        };
        let (_, before) = changed_files_since(&c, 0);

        let top = Side {
            pass: 0,
            edge: Edge::Top,
            kind: SideKind::Solid,
            depth: 41,
            color: Some([0, 0, 0]),
            straight: 1.0,
            dev: Some(0.0),
            drift: Some(0.5),
            rejected: None,
        };
        let sides = std::iter::once(top).collect();
        let found = Detection { width: 400, height: 300, content: [0, 41, 400, 300], sides };
        let tx = c.tx().unwrap();
        assert!(tx.borders_writer().unwrap().store_borders(&item, Some((400, 300)), Some(&found)).unwrap());
        tx.commit().unwrap();
        let now = stamped(&c, before);

        // The same cut written again changes nothing.
        let same = c.conn.execute("UPDATE analysis SET cut_top = cut_top WHERE file_id = ?1", [item.id.get()]).unwrap();
        assert_eq!(same, 1, "the file's one analysis");
        assert_eq!(changed_files_since(&c, now), (vec![], now));
        let cut = c.conn.execute("UPDATE analysis SET cut_top = 7 WHERE file_id = ?1", [item.id.get()]).unwrap();
        assert_eq!(cut, 1, "the file's one analysis");
        let now = stamped(&c, now);
        let sides = c.conn.execute("DELETE FROM border_sides WHERE file_id = ?1", [item.id.get()]).unwrap();
        tracing::debug!(sides, "writers.test.sides_deleted");
        let now = stamped(&c, now);
        let removed = c.conn.execute("DELETE FROM analysis WHERE file_id = ?1", [item.id.get()]).unwrap();
        assert_eq!(removed, 1, "the file's one analysis");
        // `analysis_removed`: a file with no analysis is pending again.
        let pending: i64 =
            c.conn.query_row("SELECT pending FROM files WHERE id = ?1", [item.id.get()], |r| r.get(0)).unwrap();
        assert_eq!(pending, 1, "a deleted analysis leaves its file pending");
        // Pending is a change of the thumbnails' source, not of the borders: the file is changed and its `seq` moves too.
        let (changed, _) = changed_files_since(&c, now);
        assert_eq!(changed, [item.id]);
        assert!(seq(&c) > thumbs, "a file made pending again moves its thumbnails' source");
    }

    under_both_rules!(
        borders_stamp_the_file_as_changed_and_not_its_thumbnails,
        borders_stamp_the_file_as_changed_and_not_its_thumbnails_windows,
        borders_stamp_the_file_as_changed_and_not_its_thumbnails_posix
    );

    fn border_depth_sorts_by_the_largest_share_of_a_side_cut(rules: PathRules) {
        use pg_model::query::{Query, Sort, SortKey};

        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let scan = begin(&mut c, &p(rules, r"D:\x"));
        // 400 × 300 stored. b: none; c: 30 of 300 at the top (10%); d: 60 of 400 at the left (15%), but turned a
        // quarter (orientation 6), so 60 of the 400 upright rows; e: 90 at the top (30%), marked not a border.
        let files = [("b.jpg", 1, None), ("c.jpg", 1, Some([0, 30, 0, 0])), ("d.jpg", 6, Some([60, 0, 0, 0]))];
        let files = files.into_iter().chain([("e.jpg", 1, Some([0, 90, 0, 0]))]);
        for (n, (name, orientation, cut)) in files.enumerate() {
            let tx = c.tx().unwrap();
            let mut writer = tx.scan_writer(scan, &p(rules, r"D:\x")).unwrap();
            let folder = writer.folder(&p(rules, r"D:\x")).unwrap();
            let ext = Ext::of_name(name).unwrap();
            let file = ScannedFile {
                identity: FileIdentity::new(1, 10 + u64::try_from(n).unwrap()),
                name: &Name::from(name),
                ext,
                size: 10,
                mtime: 100,
                created: None,
                prior: None,
            };
            let recorded = writer.record_file(&folder, &file, &mut crate::test_support::left).unwrap();
            tracing::debug!(?recorded, name, "writers.test.record");
            drop(writer);
            tx.commit().unwrap();
            let item = c.pending_import(&crate::test_support::all_roots(&c)).unwrap().items.remove(0);
            let [l, t, r, b] = cut.unwrap_or([0; 4]);
            let mut borders = Detection::none(400, 300);
            borders.content = [l, t, 400 - r, 300 - b];
            let (width, height) = if Orientation::from_tag(orientation).swaps_axes() { (300, 400) } else { (400, 300) };
            let analysis = Analysis {
                version: pg_model::versions::IMPORT_VERSION,
                orientation: Orientation::from_tag(orientation),
                exif_orientation: Orientation::from_tag(orientation),
                width,
                height,
                frames: 1,
                taken: None,
                media: a_jpeg(),
            };
            let tx = c.tx().unwrap();
            assert!(tx.analysis_writer(versions().import).unwrap().store_analysis(&item, &analysis).unwrap());
            assert!(tx.borders_writer().unwrap().store_borders(&item, Some((400, 300)), Some(&borders)).unwrap());
            tx.commit().unwrap();
            if name == "e.jpg" {
                c.set_border_mark(item.id, true).unwrap();
            }
        }
        let names = |descending: bool| -> Vec<String> {
            let sort = Sort { key: SortKey::Borders, descending };
            let entries = c.list_grid(&pg_model::rules::Merged::default(), true, &Query::default(), sort).unwrap();
            let name = |id| c.details(id).unwrap().unwrap().location.parts().last().map(|n| n.display().into_owned());
            entries.iter().map(|e| name(e.id).unwrap_or_default()).collect()
        };
        // Without a border (none found, or marked) last, by name, either way.
        assert_eq!(names(false), ["c.jpg", "d.jpg", "b.jpg", "e.jpg"]);
        assert_eq!(names(true), ["d.jpg", "c.jpg", "b.jpg", "e.jpg"]);
    }

    under_both_rules!(
        border_depth_sorts_by_the_largest_share_of_a_side_cut,
        border_depth_sorts_by_the_largest_share_of_a_side_cut_windows,
        border_depth_sorts_by_the_largest_share_of_a_side_cut_posix
    );

    fn a_camera_clock_is_kept_as_it_is(rules: PathRules) {
        let (mut c, _) = one_file(rules);
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let item = next_work(&c);
        store_taken(&mut c, &item, Some(Taken::Wall(1_700_000_000)));
        assert_eq!(taken_columns(&c), (Some(1_700_000_000), None));
    }

    under_both_rules!(
        a_camera_clock_is_kept_as_it_is,
        a_camera_clock_is_kept_as_it_is_windows,
        a_camera_clock_is_kept_as_it_is_posix
    );

    fn a_utc_instant_is_converted_to_the_local_wall_clock_and_kept_as_well(rules: PathRules) {
        let (mut c, _) = one_file(rules);
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let item = next_work(&c);
        let instant = 1_714_557_600;
        store_taken(&mut c, &item, Some(Taken::Utc(instant)));
        assert_eq!(taken_columns(&c), (Some(local_of(&c, instant)), Some(instant)));
    }

    under_both_rules!(
        a_utc_instant_is_converted_to_the_local_wall_clock_and_kept_as_well,
        a_utc_instant_is_converted_to_the_local_wall_clock_and_kept_as_well_windows,
        a_utc_instant_is_converted_to_the_local_wall_clock_and_kept_as_well_posix
    );

    /// A catalog with files 1 and 2 in D:\x, both pending: the import has not analyzed them yet.
    fn two_files(rules: PathRules) -> Catalog {
        let (c, _) = one_file(rules);
        add_file(&c, 2, "b.jpg");
        c
    }

    /// Adds file `id` (pending) to the scan and folder of [`one_file`].
    fn add_file(c: &Catalog, id: i64, name: &'static str) {
        fixture::insert(c, &[fixture::File::new(FileId::new(id), FolderId::new(1), name, 10, 100)]).unwrap();
    }

    /// A picture as the import and the Hashes pass store it: its analysis, and its duplicate hashes (which the import
    /// no longer makes: `store_for` stores them after the analysis, as the Hashes pass does).
    struct Picture {
        analysis: Analysis,
        hashes: ImageHashes,
    }

    /// An image's analysis as the import stores it: its PDQ hash `hash` at `quality`, in all four kept orientations (the
    /// writer does not check them).
    fn picture(hash: [u8; 32], quality: u8) -> Picture {
        let pdq =
            pg_model::pdq::Pdq { orientations: [pg_model::pdq::Hash(hash); pg_model::pdq::ORIENTATIONS], quality };
        let pixels = PixelHashes { pixel_hash: [0; 16], pdq };
        Picture {
            analysis: Analysis {
                version: pg_model::versions::IMPORT_VERSION,
                orientation: Orientation::UPRIGHT,
                exif_orientation: Orientation::UPRIGHT,
                width: 400,
                height: 300,
                frames: 1,
                taken: None,
                media: a_jpeg(),
            },
            hashes: ImageHashes { file: FileHash([1; 32]), pixels },
        }
    }

    /// File `id`'s work item as the work lists give it now, pending or not.
    fn item_of(c: &Catalog, id: i64) -> WorkItem {
        crate::work::work_item(&c.conn, FileId::new(id)).unwrap().unwrap()
    }

    /// A work item names its file's location: its folder's volume, its folder's place and its name, as the catalog has
    /// them, whichever reader made it (the cursor's or the item's own).
    fn a_work_item_is_its_files_location(rules: PathRules) {
        let (c, id) = one_file(rules);
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let want = p(rules, r"D:\x\a.jpg");
        assert_eq!(item_of(&c, id).location(rules), want);
        assert_eq!(next_work(&c).location(rules), want);
        assert_eq!(item_of(&c, id).folder_volume, want.volume());
    }

    under_both_rules!(
        a_work_item_is_its_files_location,
        a_work_item_is_its_files_location_windows,
        a_work_item_is_its_files_location_posix
    );

    /// Stores the analysis of `stored` as the import of file `id` stores it (no hashes: they are owed).
    fn store_analysis_for(c: &mut Catalog, id: i64, stored: &Analysis) {
        let item = item_of(c, id);
        let tx = c.tx().unwrap();
        assert!(tx.analysis_writer(versions().import).unwrap().store_analysis(&item, stored).unwrap());
        tx.commit().unwrap();
        // The file's own tag is stored as it was analysed, beside the composed orientation.
        let stored_tag =
            crate::fixture::raw::rows_of(c, "SELECT exif_orientation FROM analysis WHERE file_id = ?1", [id], |r| {
                r.get::<_, Option<i64>>(0)
            });
        assert_eq!(stored_tag, [Some(i64::from(stored.exif_orientation.get()))]);
    }

    /// Stores `stored` as the import and then the Hashes pass store it.
    fn store_for(c: &mut Catalog, id: i64, stored: &Picture) {
        store_analysis_for(c, id, &stored.analysis);
        let item = item_of(c, id);
        let tx = c.tx().unwrap();
        assert!(
            tx.analysis_writer(versions().import)
                .unwrap()
                .store_hashes(&item, &crate::writers::OwedHashes::Image(stored.hashes.clone()))
                .unwrap()
        );
        tx.commit().unwrap();
    }

    /// The files with a `pairs_owed` row, by id.
    fn state_owed(c: &Catalog) -> Vec<i64> {
        raw::rows_of(c, "SELECT file_id FROM pairs_owed ORDER BY file_id", [], |r| r.get(0))
    }

    /// Whether file `id` owes its pairs (a `pairs_owed` row).
    fn owes(c: &Catalog, id: i64) -> bool {
        c.conn.query_row("SELECT EXISTS(SELECT 1 FROM pairs_owed WHERE file_id = ?1)", [id], |r| r.get(0)).unwrap()
    }

    /// The stored distance of the pair `a`, `b` (`a < b`), if there is one.
    fn pair_distance(c: &Catalog, a: i64, b: i64) -> Option<i64> {
        c.conn
            .query_row("SELECT distance FROM pdq_pairs WHERE a = ?1 AND b = ?2", [a, b], |r| r.get(0))
            .optional()
            .expect("the pairs are read")
    }

    fn an_analysis_owes_its_pairs_only_with_hashes_of_a_reliable_quality(rules: PathRules) {
        let mut c = two_files(rules);
        store_for(&mut c, 1, &picture([1; 32], pg_model::pdq::MIN_QUALITY));
        store_for(&mut c, 2, &picture([2; 32], pg_model::pdq::MIN_QUALITY - 1));
        assert!(owes(&c, 1));
        assert!(!owes(&c, 2), "below the quality it owes nothing");
        // Analyzed again, it owes again: the REPLACE's delete takes the row through the foreign key, and the writer
        // puts it back.
        store_for(&mut c, 1, &picture([3; 32], 100));
        assert!(owes(&c, 1));
        // A failure owes nothing: its REPLACE takes the row, and nothing puts it back.
        let item = item_of(&c, 1);
        analyzed(&mut c, &item);
        assert!(!owes(&c, 1));
        // An analysis that goes (a path taken over by another file, `pair.rs`) takes its row with it.
        store_for(&mut c, 1, &picture([4; 32], 100));
        assert!(owes(&c, 1));
        c.conn.execute_batch("DELETE FROM analysis WHERE file_id = 1").unwrap();
        assert!(!owes(&c, 1));
        // A row needs its analysis.
        assert!(c.conn.execute("INSERT INTO pairs_owed(file_id) VALUES (2)", []).is_ok());
        assert!(c.conn.execute("INSERT INTO pairs_owed(file_id) VALUES (99)", []).is_err(), "no analysis 99");
    }

    under_both_rules!(
        an_analysis_owes_its_pairs_only_with_hashes_of_a_reliable_quality,
        an_analysis_owes_its_pairs_only_with_hashes_of_a_reliable_quality_windows,
        an_analysis_owes_its_pairs_only_with_hashes_of_a_reliable_quality_posix
    );

    /// One batch through [`PairsWriter::write`], in a transaction of its own, guarded by the load's hashes.
    fn write_batch(
        c: &mut Catalog,
        work: &PairingWork,
        owners: &[usize],
        pairs: &[(usize, usize, u32)],
    ) -> Option<PairsWritten> {
        let tx = c.tx().unwrap();
        let hashes = |i: usize| work.hashes.get(i).map(pg_model::pdq::to_blob);
        let written = tx.pairs_writer().unwrap().write(work, PairsBatch { owners, pairs }, &hashes).unwrap();
        tx.commit().unwrap();
        written
    }

    /// The catalog's pairing marks now.
    fn marks(c: &Catalog) -> crate::types::PairingMarks {
        crate::types::pairing_marks(&c.conn).unwrap()
    }

    /// The names of [`pictures`]' files.
    const NAMES: [&str; 13] = [
        "a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg", "f.jpg", "g.jpg", "h.jpg", "i.jpg", "j.jpg", "k.jpg", "l.jpg",
        "m.jpg",
    ];

    /// Files 1 to `n` (at most 12) in D:\x, each analysed as `picture([id; 32], 100)` ([`picture`]): picture `id - 1` of the load.
    fn pictures(rules: PathRules, n: u8) -> Catalog {
        let (mut c, _) = one_file(rules);
        for (id, name) in (2..=i64::from(n)).zip(NAMES.iter().skip(1)) {
            add_file(&c, id, name);
        }
        for id in 1..=n {
            store_for(&mut c, i64::from(id), &picture([id; 32], 100));
        }
        c
    }

    /// Section 1, D3's regression guard: a pair written with a partner that a removal deleted stores nothing and is not an
    /// error. The delete cascades through the analysis (the foreign key), and the guard skips a picture whose analysis is
    /// gone.
    fn a_pair_with_a_partner_a_removal_deleted_is_skipped_not_failed(rules: PathRules) {
        let mut c = pictures(rules, 2);
        let work = c.pairing_work().unwrap();
        c.conn.execute_batch("DELETE FROM files WHERE id = 2").unwrap();
        let written = write_batch(&mut c, &work, &[0], &[(0, 1, 5)]);
        assert_eq!(written.map_or(0, |w| w.pairs), 0, "no pair with the deleted partner");
        assert_eq!(pair_distance(&c, 1, 2), None);
    }

    under_both_rules!(
        a_pair_with_a_partner_a_removal_deleted_is_skipped_not_failed,
        a_pair_with_a_partner_a_removal_deleted_is_skipped_not_failed_windows,
        a_pair_with_a_partner_a_removal_deleted_is_skipped_not_failed_posix
    );

    fn a_pair_is_stored_only_while_both_pictures_hold_the_analyses_it_was_made_from(rules: PathRules) {
        let mut c = pictures(rules, 6);
        let work = c.pairing_work().unwrap();
        // Nothing changed since the load: written unread.
        assert_eq!(
            write_batch(&mut c, &work, &[1], &[(1, 0, 5)]),
            Some(PairsWritten { pairs: 1, done: 1, guarded: false }),
            "either order of the pair's pictures"
        );
        assert_eq!(write_batch(&mut c, &work, &[], &[(0, 1, 9)]).unwrap().pairs, 0, "a higher distance stays out");
        assert_eq!(write_batch(&mut c, &work, &[], &[(0, 1, 4)]).unwrap().pairs, 1, "a lower one replaces it");
        assert_eq!(pair_distance(&c, 1, 2), Some(4));
        // Since the load: file 3 analysed again with other hashes, 4 with the same ones, 5 at another quality; 6 failed.
        store_for(&mut c, 3, &picture([9; 32], 100));
        store_for(&mut c, 4, &picture([4; 32], 100));
        store_for(&mut c, 5, &picture([5; 32], 90));
        let failed = item_of(&c, 6);
        analyzed(&mut c, &failed);
        let pairs = [(0, 2, 1), (0, 3, 1), (0, 4, 1), (0, 5, 1)];
        assert_eq!(
            write_batch(&mut c, &work, &[0, 2, 3, 4, 5], &pairs),
            Some(PairsWritten { pairs: 1, done: 2, guarded: true }),
            "only files 1 and 4 hold the analyses the load read"
        );
        assert_eq!(pair_distance(&c, 1, 4), Some(1));
        for b in [3, 5, 6] {
            assert_eq!(pair_distance(&c, 1, b), None);
        }
        // 3 and 5 owe their new analyses' pairs; 6 failed, and owes none.
        assert_eq!(state_owed(&c), vec![3, 5]);
        // An analysis that is gone (a rebind or a replacement deletes it), with its file or alone: its pairs are left
        // out, with no foreign-key failure.
        c.conn.execute_batch("DELETE FROM analysis WHERE file_id = 2; DELETE FROM files WHERE id = 6").unwrap();
        assert_eq!(write_batch(&mut c, &work, &[], &[(1, 3, 2), (3, 5, 2)]).unwrap().pairs, 0);
    }

    under_both_rules!(
        a_pair_is_stored_only_while_both_pictures_hold_the_analyses_it_was_made_from,
        a_pair_is_stored_only_while_both_pictures_hold_the_analyses_it_was_made_from_windows,
        a_pair_is_stored_only_while_both_pictures_hold_the_analyses_it_was_made_from_posix
    );

    /// Another build's `Catalog::prepare` changed the pairing since the load: the batch writes nothing, and what was owed
    /// stays owed.
    fn a_batch_under_another_pairing_version_writes_nothing(rules: PathRules) {
        let mut c = pictures(rules, 2);
        let work = c.pairing_work().unwrap();
        assert_eq!(
            crate::lifecycle::set_pairing_version(&c.conn, pg_model::versions::PAIRING_VERSION + 1).unwrap(),
            crate::lifecycle::MarkChange::Raised,
            "a later pairing version is a raised mark"
        );
        assert_eq!(write_batch(&mut c, &work, &[0, 1], &[(0, 1, 3)]), None);
        assert_eq!(pair_distance(&c, 1, 2), None);
        assert_eq!(state_owed(&c), vec![1, 2]);
    }

    under_both_rules!(
        a_batch_under_another_pairing_version_writes_nothing,
        a_batch_under_another_pairing_version_writes_nothing_windows,
        a_batch_under_another_pairing_version_writes_nothing_posix
    );

    fn a_new_analysis_drops_the_pairs_it_made_and_owes_them_again(rules: PathRules) {
        let mut c = pictures(rules, 2);
        let work = c.pairing_work().unwrap();
        assert_eq!(write_batch(&mut c, &work, &[0, 1], &[(0, 1, 5)]).unwrap().pairs, 1);
        assert_eq!(pair_distance(&c, 1, 2), Some(5));
        assert!(state_owed(&c).is_empty());
        // File 2 changed: its pairs go with the old analysis, and it owes them again.
        store_for(&mut c, 2, &picture([3; 32], 100));
        assert_eq!(pair_distance(&c, 1, 2), None);
        assert_eq!((owes(&c, 1), owes(&c, 2)), (false, true));
    }

    under_both_rules!(
        a_new_analysis_drops_the_pairs_it_made_and_owes_them_again,
        a_new_analysis_drops_the_pairs_it_made_and_owes_them_again_windows,
        a_new_analysis_drops_the_pairs_it_made_and_owes_them_again_posix
    );

    /// Whether `change` moves the catalog's pairing epoch on (which only grows).
    fn moves(c: &mut Catalog, change: &dyn Fn(&mut Catalog)) -> bool {
        let before = marks(c).epoch;
        change(c);
        let after = marks(c).epoch;
        assert!(after >= before, "the epoch only grows");
        after > before
    }

    /// A change that is one statement.
    fn sql(statement: &'static str) -> impl Fn(&mut Catalog) {
        move |c: &mut Catalog| {
            c.conn.execute_batch(statement).unwrap();
        }
    }

    /// The baseline's pairing triggers: `meta.pairing_epoch` moves on each change to an analysis the pairs are guarded by,
    /// and on nothing else: not on owed rows, nor on the pass's own writes.
    fn the_pairing_epoch_moves_with_what_the_pairs_are_made_from(rules: PathRules) {
        let mut c = pictures(rules, 4);
        add_file(&c, 5, "e.jpg");
        let failed = item_of(&c, 5);
        analyzed(&mut c, &failed);
        // A new analysis over a picture (a REPLACE, whose own delete fires no trigger), with hashes or failed.
        assert!(moves(&mut c, &|c| store_for(c, 1, &picture([7; 32], 100))));
        assert!(moves(&mut c, &|c| {
            let item = item_of(c, 1);
            analyzed(c, &item);
        }));
        // An analysis's hashes or quality changed in place; the same values written again move nothing.
        assert!(moves(&mut c, &sql("UPDATE analysis SET pdq_quality = 80 WHERE file_id = 2")));
        assert!(moves(&mut c, &sql("UPDATE analysis SET pdq_dihedral = zeroblob(128) WHERE file_id = 2")));
        assert!(!moves(&mut c, &sql("UPDATE analysis SET pdq_quality = 80 WHERE file_id = 2")));
        // An analysis moved to another file (no writer does it; the guard would find the row gone).
        c.conn.execute_batch("DELETE FROM pairs_owed WHERE file_id = 4").unwrap();
        add_file(&c, 6, "f.jpg");
        assert!(moves(&mut c, &sql("UPDATE analysis SET file_id = 6 WHERE file_id = 4")));
        assert!(moves(&mut c, &sql("UPDATE analysis SET file_id = 4 WHERE file_id = 6")));
        // A picture's analysis deleted, alone or with its file (the cascade's delete fires the trigger); a failure's
        // moves nothing (no pair could hold it).
        assert!(moves(&mut c, &sql("DELETE FROM analysis WHERE file_id = 2")));
        assert!(moves(&mut c, &sql("DELETE FROM files WHERE id = 3")));
        assert!(!moves(&mut c, &sql("DELETE FROM analysis WHERE file_id = 5")));
        // A picture owed again (`owe_pairs_again`), or done (the pass's delete): the guard never reads owed rows.
        assert!(!moves(&mut c, &sql("INSERT INTO pairs_owed(file_id) VALUES (4)")));
        assert!(!moves(&mut c, &sql("DELETE FROM pairs_owed WHERE file_id = 4")));
        // What the pairs are not made from: the analysis's borders and turn, the file's state, a rating.
        assert!(!moves(&mut c, &sql("UPDATE files SET borders_due = 1 WHERE id = 4")));
        assert!(!moves(&mut c, &sql("UPDATE analysis SET rotation = 1, width = 7 WHERE file_id = 4")));
        assert!(!moves(&mut c, &sql("UPDATE links SET missing = 1, mtime = mtime + 1 WHERE file_id = 4")));
        assert!(!moves(&mut c, &|c| c.set_rating(FileId::new(4), Rating::new(3), false).unwrap()));
        // The pass's own writes.
        let mut c = pictures(rules, 2);
        let work = c.pairing_work().unwrap();
        assert!(!moves(&mut c, &|c| assert!(write_batch(c, &work, &[0, 1], &[(0, 1, 2)]).is_some())));
    }

    under_both_rules!(
        the_pairing_epoch_moves_with_what_the_pairs_are_made_from,
        the_pairing_epoch_moves_with_what_the_pairs_are_made_from_windows,
        the_pairing_epoch_moves_with_what_the_pairs_are_made_from_posix
    );

    /// The hashes an analysis stored without them gets (`store_hashes`) move the pairing epoch: a picture hashed now is one
    /// the pairs must see. Stored again with the same values, they move nothing.
    fn the_hashes_stored_later_move_the_pairing_epoch(rules: PathRules) {
        let mut c = pictures(rules, 1);
        store_analysis_for(&mut c, 1, &picture([7; 32], 100).analysis);
        assert_eq!(c.owed_hashes().unwrap(), 1, "stored without its hashes, it owes them");
        let hashes = || crate::writers::OwedHashes::Image(picture([7; 32], 100).hashes);
        let stored = |c: &mut Catalog| {
            let item = item_of(c, 1);
            let tx = c.tx().unwrap();
            assert!(tx.analysis_writer(versions().import).unwrap().store_hashes(&item, &hashes()).unwrap());
            tx.commit().unwrap();
        };
        assert!(moves(&mut c, &stored));
        assert_eq!(c.owed_hashes().unwrap(), 0);
        assert!(!moves(&mut c, &stored));
    }

    under_both_rules!(
        the_hashes_stored_later_move_the_pairing_epoch,
        the_hashes_stored_later_move_the_pairing_epoch_windows,
        the_hashes_stored_later_move_the_pairing_epoch_posix
    );

    use pg_testrng::Rng;

    /// `PairsWriter`'s writes before the set-based guard, as the oracle: each pair and each done one statement, guarded
    /// by the stored hashes of its analyses alone.
    fn oracle_write(c: &mut Catalog, work: &PairingWork, owners: &[usize], pairs: &[(usize, usize, u32)]) {
        let tx = crate::transaction::write_transaction(&c.conn).unwrap();
        let mut pair = tx
            .prepare(
                "INSERT INTO pdq_pairs(a, b, distance)
                 SELECT ?1, ?2, ?3
                 WHERE (SELECT pdq_dihedral FROM analysis WHERE file_id = ?1) IS ?4
                   AND (SELECT pdq_dihedral FROM analysis WHERE file_id = ?2) IS ?5
                 ON CONFLICT(a, b) DO UPDATE SET distance = excluded.distance WHERE excluded.distance < pdq_pairs.distance",
            )
            .unwrap();
        let mut done = tx
            .prepare(
                "DELETE FROM pairs_owed
                 WHERE file_id = ?1 AND (SELECT pdq_dihedral FROM analysis WHERE file_id = ?1) IS ?2",
            )
            .unwrap();
        let id = |i: usize| work.ids[i].get();
        let blob = |i: usize| pg_model::pdq::to_blob(&work.hashes[i]);
        for &(a, b, distance) in pairs {
            let (lo, hi) = if id(a) < id(b) { (a, b) } else { (b, a) };
            // The oracle's writes are compared as rows, not counted: a pair its guard refuses inserts nothing (0), and a pair
            // written is one row at most.
            let written = pair.execute(params![id(lo), id(hi), distance, &blob(lo)[..], &blob(hi)[..]]).unwrap();
            at_most_one_row(written, "an oracle pair").unwrap();
        }
        let mut cleared = 0;
        for &i in owners {
            cleared += done.execute(params![id(i), &blob(i)[..]]).unwrap();
        }
        tracing::debug!(cleared, "writers.oracle.owed_cleared");
        drop((pair, done));
        tx.commit().unwrap();
    }

    /// The changes a picture's file and analysis go through between the load and the write, as the differential test
    /// makes them ([`change`]).
    const CHANGES: usize = 9;

    /// Change `which` (below [`CHANGES`]) to file `id`, if it is still there.
    fn change(c: &mut Catalog, id: i64, which: usize) {
        let exists = |c: &Catalog, sql: &str| -> bool { c.conn.query_row(sql, [id], |r| r.get(0)).unwrap() };
        if !exists(c, "SELECT EXISTS(SELECT 1 FROM files WHERE id = ?1)") {
            return;
        }
        match which {
            // Analysed again: other hashes; the same hashes at the same quality.
            0 => store_for(c, id, &picture([200; 32], 100)),
            1 => store_for(c, id, &picture([u8::try_from(id).unwrap(); 32], 100)),
            // Failed.
            2 => {
                let item = item_of(c, id);
                analyzed(c, &item);
            }
            // Its analysis gone, alone or with its file. The rows changed are logged: a change may find none to change.
            3 => {
                let cleared = c.conn.execute("DELETE FROM analysis WHERE file_id = ?1", [id]).unwrap();
                tracing::debug!(id, cleared, "writers.test.change.analysis");
            }
            4 => {
                let removed = c.conn.execute("DELETE FROM files WHERE id = ?1", [id]).unwrap();
                tracing::debug!(id, removed, "writers.test.change.file");
            }
            // Its file missing, or pending.
            5 => {
                let missing = c.conn.execute("UPDATE links SET missing = 1 WHERE file_id = ?1", [id]).unwrap();
                tracing::debug!(id, missing, "writers.test.change.missing");
            }
            6 => {
                let marked = c.mark_pending(&[FileId::new(id)]).unwrap();
                tracing::debug!(id, marked, "writers.test.change.pending");
            }
            // Owed again (a row needs its analysis).
            7 => {
                if exists(c, "SELECT EXISTS(SELECT 1 FROM analysis WHERE file_id = ?1)") {
                    let owed = c.conn.execute("INSERT OR IGNORE INTO pairs_owed(file_id) VALUES (?1)", [id]).unwrap();
                    tracing::debug!(id, owed, "writers.test.change.owed");
                }
            }
            // Something the pairs are not made from: its rating.
            _ => c.set_rating(FileId::new(id), Rating::new(2), false).unwrap(),
        }
    }

    /// The batch writer stores and marks done what the row-by-row guard did (the oracle, [`oracle_write`]), whatever
    /// changed between the load and the write: on 64 random batches and changes, each written both ways on two copies
    /// of one catalog. Half the rounds move the epoch by hand, so the guard also runs where nothing changed. (A change of
    /// quality alone, which no writer makes, is the one the oracle let through: the test above has it.)
    fn the_batch_writer_writes_what_the_row_by_row_guard_did(rules: PathRules) {
        for seed in 0..64 {
            let mut mix = Rng::new(seed);
            let made = || {
                let mut c = pictures(rules, 12);
                // Half the pictures owe nothing (they are partners), and 13's analysis is below the quality and owed (a
                // malformed row: no picture's, so no batch's).
                for id in (2..=12).step_by(2) {
                    let unowed = c.conn.execute("DELETE FROM pairs_owed WHERE file_id = ?1", [id]).unwrap();
                    tracing::debug!(id, unowed, "writers.test.partners");
                }
                add_file(&c, 13, "m.jpg");
                store_for(&mut c, 13, &picture([13; 32], pg_model::pdq::MIN_QUALITY - 1));
                c.conn.execute_batch("INSERT INTO pairs_owed(file_id) VALUES (13)").unwrap();
                c
            };
            let (mut new, mut old) = (made(), made());
            let work = new.pairing_work().unwrap();
            let owners: Vec<usize> = (0..work.owed.len()).filter(|&i| work.owed.get(i) == Some(&true)).collect();
            // Repeated partners, partners that are owners, repeated pairs at other distances.
            let n = work.ids.len();
            let pairs: Vec<(usize, usize, u32)> = (0..mix.below(24))
                .map(|_| {
                    let a = mix.below(n);
                    let b = (a + 1 + mix.below(n - 1)) % n;
                    (a, b, u32::try_from(mix.below(32)).unwrap())
                })
                .collect();
            let changes: Vec<(i64, usize)> =
                (0..mix.below(5)).map(|_| (i64::try_from(mix.below(13) + 1).unwrap(), mix.below(CHANGES))).collect();
            let by_hand = mix.below(2) == 0;
            for c in [&mut new, &mut old] {
                for &(id, which) in &changes {
                    change(c, id, which);
                }
                if by_hand {
                    c.conn.execute_batch("UPDATE meta SET value = value + 1 WHERE key = 'pairing_epoch'").unwrap();
                }
            }
            let written = write_batch(&mut new, &work, &owners, &pairs).unwrap();
            tracing::debug!(?written, "writers.test.batch");
            oracle_write(&mut old, &work, &owners, &pairs);
            let all_pairs = |c: &Catalog| -> Vec<(i64, i64, i64)> {
                raw::rows_of(c, "SELECT a, b, distance FROM pdq_pairs ORDER BY a, b", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
            };
            let context = format!("seed {seed}: changes {changes:?}, pairs {pairs:?}");
            assert_eq!(all_pairs(&new), all_pairs(&old), "{context}");
            assert_eq!(state_owed(&new), state_owed(&old), "{context}");
        }
    }

    under_both_rules!(
        the_batch_writer_writes_what_the_row_by_row_guard_did,
        the_batch_writer_writes_what_the_row_by_row_guard_did_windows,
        the_batch_writer_writes_what_the_row_by_row_guard_did_posix
    );

    fn a_new_pairing_version_owes_the_eligible_analyses_again_and_drops_the_pairs(rules: PathRules) {
        let mut c = two_files(rules);
        store_for(&mut c, 1, &picture([1; 32], 100));
        store_for(&mut c, 2, &picture([2; 32], pg_model::pdq::MIN_QUALITY - 1));
        c.conn.execute_batch("DELETE FROM pairs_owed").unwrap();
        raw::add_pdq_pair(&c, 1, 2, 5);
        // The same version: nothing changes.
        assert_eq!(
            crate::lifecycle::set_pairing_version(&c.conn, pg_model::versions::PAIRING_VERSION).unwrap(),
            crate::lifecycle::MarkChange::Same,
            "the same version changes nothing"
        );
        assert_eq!(pair_distance(&c, 1, 2), Some(5));
        // Another version: the eligible analysis owes its pairs, the ineligible one owes nothing, and the pairs go.
        assert_eq!(
            crate::lifecycle::set_pairing_version(&c.conn, pg_model::versions::PAIRING_VERSION + 1).unwrap(),
            crate::lifecycle::MarkChange::Raised,
            "a later version is a raised mark"
        );
        assert_eq!(pair_distance(&c, 1, 2), None);
        assert_eq!((owes(&c, 1), owes(&c, 2)), (true, false));
    }

    under_both_rules!(
        a_new_pairing_version_owes_the_eligible_analyses_again_and_drops_the_pairs,
        a_new_pairing_version_owes_the_eligible_analyses_again_and_drops_the_pairs_windows,
        a_new_pairing_version_owes_the_eligible_analyses_again_and_drops_the_pairs_posix
    );

    /// [`PairingWork`]'s columns, to compare two reads.
    fn columns(w: &crate::types::PairingWork) -> (Vec<FileId>, Vec<bool>, Vec<[pg_model::pdq::Hash; 4]>, u64) {
        (w.ids.clone(), w.owed.clone(), w.hashes.clone(), w.legacy)
    }

    /// In memory, and on a file, where the pass reads on a connection of its own (`Catalog::reader`): the same rows,
    /// including the commits made just before it opened.
    fn pairing_work_lists_the_hashed_files_with_an_identity_in_one_read(rules: PathRules) {
        for on_file in [false, true] {
            let dir = on_file.then(|| {
                pg_testkit::run_folder("scratch_catalog", &format!("pairing-work-{}", crate::types::rules_name(rules)))
                    .unwrap()
            });
            let path = dir.as_ref().map_or_else(|| std::path::PathBuf::from(":memory:"), |d| d.join("catalog.sqlite"));
            pairing_work_at(rules, &path);
            if let Some(dir) = dir {
                pg_testkit::remove_app_folder(&dir).unwrap();
            }
        }
    }

    fn pairing_work_at(rules: PathRules, path: &std::path::Path) {
        let (mut c, _) = crate::test_support::one_file_at(rules, path);
        add_file(&c, 2, "b.jpg");
        add_file(&c, 3, "c.jpg");
        add_file(&c, 4, "d.jpg");
        add_file(&c, 5, "e.jpg");
        add_file(&c, 6, "f.jpg");
        add_file(&c, 7, "g.jpg");
        add_file(&c, 8, "h.jpg");
        add_file(&c, 9, "i.jpg");
        store_for(&mut c, 1, &picture([1; 32], 100));
        store_for(&mut c, 2, &picture([2; 32], 100));
        c.conn.execute_batch("DELETE FROM pairs_owed WHERE file_id = 2").unwrap();
        // A failure: no hashes at all.
        let failed = item_of(&c, 3);
        analyzed(&mut c, &failed);
        // Legacy: a reliable quality but no stored hashes, and so no pairs owed (an older build's analysis, or one
        // whose hashes failed the migration's check).
        store_for(&mut c, 4, &picture([4; 32], 100));
        c.conn.execute_batch("UPDATE analysis SET pdq_dihedral = NULL WHERE file_id = 4").unwrap();
        c.conn.execute_batch("DELETE FROM pairs_owed WHERE file_id = 4").unwrap();
        // Missing, and pending: partners like any other (their analyses are stored), though they owe their pairs too.
        store_for(&mut c, 5, &picture([5; 32], 100));
        c.conn.execute_batch("UPDATE links SET missing = 1 WHERE file_id = 5").unwrap();
        store_for(&mut c, 6, &picture([6; 32], 100));
        assert_eq!(c.mark_pending(&[FileId::new(6)]).unwrap(), 1, "a present file is marked");
        // Displaced (no identity, as `ScanWriter::record_file` leaves a row whose identity is another file's): left out.
        store_for(&mut c, 7, &picture([7; 32], 100));
        c.conn
            .execute_batch(
                "UPDATE links SET missing = 1 WHERE file_id = 7;
                 UPDATE files SET volume = NULL, file_ref = NULL, unpaired = 1 WHERE id = 7;",
            )
            .unwrap();
        // Legacy rows of a missing and a pending file: not counted, as a re-import does not reach them.
        for id in [8, 9] {
            store_for(&mut c, id, &picture([8; 32], 100));
            let nulled = c.conn.execute("UPDATE analysis SET pdq_dihedral = NULL WHERE file_id = ?1", [id]).unwrap();
            let unowed = c.conn.execute("DELETE FROM pairs_owed WHERE file_id = ?1", [id]).unwrap();
            tracing::debug!(id, nulled, unowed, "writers.test.legacy");
        }
        c.conn.execute_batch("UPDATE links SET missing = 1 WHERE file_id = 8").unwrap();
        assert_eq!(c.mark_pending(&[FileId::new(9)]).unwrap(), 1, "a present file is marked");
        let work = c.pairing_work().unwrap();
        let read = c.reader(u64::MIB).unwrap().pairing_work().unwrap();
        assert_eq!(columns(&read), columns(&work), "the reader reads what the catalog's connection does");
        let ids: Vec<i64> = work.ids.iter().map(|id| id.get()).collect();
        assert_eq!(ids, vec![1, 2, 5, 6]);
        // Files 5 and 6 owe theirs, but one is missing and the other pending: only partners until they are back.
        assert_eq!(work.owed, vec![true, false, false, false]);
        let hashes = [1, 2, 5, 6].map(|b| [pg_model::pdq::Hash([b; 32]); 4]);
        assert_eq!(work.hashes, hashes);
        assert_eq!(work.legacy, 1);
        // Only the owed pictures the pass can make (those `owed` marks) are counted and open the pass; the others' rows
        // stay for their return.
        assert_eq!(c.owed_pairs().unwrap(), u64::try_from(work.owed.iter().filter(|&&o| o).count()).unwrap());
        assert_eq!(c.owed_pairs().unwrap(), 1);
        assert!(c.has_owed_pairs().unwrap());
        assert_eq!(state_owed(&c), vec![1, 5, 6, 7]);
        c.conn.execute_batch("DELETE FROM pairs_owed WHERE file_id = 1").unwrap();
        assert_eq!(c.owed_pairs().unwrap(), 0);
        assert!(!c.has_owed_pairs().unwrap());
    }

    under_both_rules!(
        pairing_work_lists_the_hashed_files_with_an_identity_in_one_read,
        pairing_work_lists_the_hashed_files_with_an_identity_in_one_read_windows,
        pairing_work_lists_the_hashed_files_with_an_identity_in_one_read_posix
    );

    /// The load as it was before it read its id sets (the pairing plan's second round, step 8): one statement joining
    /// each analysis to its file and its owed row. The load must read what this does.
    const JOINED: &str = "SELECT a.file_id, o.file_id IS NOT NULL AND f.missing = 0 AND f.pending = 0, a.pdq_dihedral,
             f.missing = 0 AND f.pending = 0, a.pdq_quality
         FROM analysis a CROSS JOIN files f LEFT JOIN pairs_owed o ON o.file_id = a.file_id
         WHERE f.id = a.file_id AND f.volume IS NOT NULL AND a.pdq_quality >= ?1
         ORDER BY a.file_id";

    /// The load's columns, its qualities and its legacy count.
    type Loaded = (Vec<FileId>, Vec<bool>, Vec<[pg_model::pdq::Hash; 4]>, Vec<u8>, u64);

    fn loaded(w: &PairingWork) -> Loaded {
        (w.ids.clone(), w.owed.clone(), w.hashes.clone(), w.quality.clone(), w.legacy)
    }

    /// [`JOINED`]'s rows as the load makes its columns of them.
    fn joined(c: &Catalog) -> Loaded {
        let mut out: Loaded = Default::default();
        let mut stmt = c.conn.prepare(JOINED).unwrap();
        let mut rows = stmt.query([pg_model::pdq::MIN_QUALITY]).unwrap();
        while let Some(r) = rows.next().unwrap() {
            let Some(blob) = r.get_ref(2).unwrap().as_blob_or_null().unwrap() else {
                if r.get::<_, bool>(3).unwrap() {
                    out.4 += 1;
                }
                continue;
            };
            out.0.push(FileId::new(r.get(0).unwrap()));
            out.1.push(r.get(1).unwrap());
            out.2.push(pg_model::pdq::from_blob(blob).unwrap());
            out.3.push(r.get(4).unwrap());
        }
        out
    }

    /// Random catalogs: sparse ids and two far past the others (the id sets are sorted lists, sized by their rows and
    /// not by the largest id); analyses that are pictures, below the quality, failures, legacy rows, or none; files
    /// present, missing, pending (present or missing) or displaced; owed rows kept or not, some of them of analyses
    /// that are no picture; and an analysis with no file at all (made with the foreign keys off), which neither
    /// read includes. In memory, and on a file, where the reader's load is also split into parts on connections of
    /// their own (`Reader::pairing_work_split`): one part, a few, and more than there are pictures.
    fn the_load_reads_what_the_joined_statement_did(rules: PathRules) {
        for seed in 0..32 {
            let (c, nofile) = random_catalog(rules, seed, std::path::Path::new(":memory:"));
            let work = c.pairing_work().unwrap();
            assert_eq!(loaded(&work), joined(&c), "seed {seed}");
            assert!(!work.ids.contains(&FileId::new(nofile)), "seed {seed}: an analysis with no file is no picture");
        }
        let dir = pg_testkit::run_folder("scratch_catalog", &format!("load-split-{}", crate::types::rules_name(rules)))
            .unwrap();
        for seed in 0..8 {
            let path = dir.join(format!("catalog-{seed}.sqlite"));
            let (c, _) = random_catalog(rules, seed, &path);
            let expected = joined(&c);
            for threads in [1, 2, 3, 5, 64] {
                let work = c.reader(u64::MIB).unwrap().pairing_work_split(threads, &|| {}).unwrap();
                assert_eq!(loaded(&work), expected, "seed {seed}, {threads} threads");
            }
            drop(c);
        }
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A random catalog of [`the_load_reads_what_the_joined_statement_did`] at `path`, and the id of its analysis with no
    /// file.
    fn random_catalog(rules: PathRules, seed: u64, path: &std::path::Path) -> (Catalog, i64) {
        {
            let mut mix = Rng::new(seed);
            let (mut c, first) = crate::test_support::one_file_at(rules, path);
            let mut ids = vec![first];
            let mut next = first;
            for _ in 0..40 {
                next += 1 + i64::try_from(mix.below(4)).unwrap();
                ids.push(next);
            }
            ids.extend([1 << 40, (1 << 62) + 3]);
            for &id in ids.iter().skip(1) {
                add_file(&c, id, "x.jpg");
            }
            for (k, &id) in ids.iter().enumerate() {
                let hash = [u8::try_from(k % 250).unwrap() + 1; 32];
                match mix.below(6) {
                    0 | 1 => store_for(&mut c, id, &picture(hash, 100)),
                    2 => store_for(&mut c, id, &picture(hash, pg_model::pdq::MIN_QUALITY - 1)),
                    3 => {
                        let item = item_of(&c, id);
                        analyzed(&mut c, &item);
                    }
                    4 => {
                        store_for(&mut c, id, &picture(hash, 100));
                        let nulled =
                            c.conn.execute("UPDATE analysis SET pdq_dihedral = NULL WHERE file_id = ?1", [id]).unwrap();
                        tracing::debug!(id, nulled, "writers.test.random.nulled");
                    }
                    _ => {}
                }
                // A file goes missing through its links; a displaced one loses its identity once it is missing.
                const MISSING: &str = "UPDATE links SET missing = 1 WHERE file_id = ?1";
                const PENDING: &str = "UPDATE files SET pending = 1 WHERE id = ?1";
                const DISPLACED: &str = "UPDATE files SET volume = NULL, file_ref = NULL, unpaired = 1 WHERE id = ?1";
                let state: &[&str] = match mix.below(6) {
                    0 => &[MISSING],
                    1 => &[PENDING],
                    2 => &[MISSING, PENDING],
                    3 => &[MISSING, DISPLACED],
                    _ => &[],
                };
                for sql in state {
                    let changed = c.conn.execute(sql, [id]).unwrap();
                    tracing::debug!(id, changed, "writers.test.random.state");
                }
                let owed = if mix.below(3) == 0 {
                    "DELETE FROM pairs_owed WHERE file_id = ?1"
                } else {
                    "INSERT OR IGNORE INTO pairs_owed(file_id) SELECT file_id FROM analysis WHERE file_id = ?1"
                };
                let owed_changed = c.conn.execute(owed, [id]).unwrap();
                tracing::debug!(id, owed_changed, "writers.test.random.owed");
            }
            c.conn.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
            one_row(
                c.conn
                    .execute(
                        "INSERT INTO analysis(file_id, version, size, mtime, rotation, kind, analyzed, pdq_quality, pdq_dihedral,
                                              content_gen)
                         VALUES (?1, 1, 10, 100, 0, 0, 0, 100, zeroblob(128), 1)",
                        [next + 1],
                    )
                    .unwrap(),
                "the test's analysis row",
            )
            .unwrap();
            let owed = c.conn.execute("INSERT INTO pairs_owed(file_id) VALUES (?1)", [next + 1]).unwrap();
            one_row(owed, "the test's owed row").unwrap();
            c.conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
            (c, next + 1)
        }
    }

    under_both_rules!(
        the_load_reads_what_the_joined_statement_did,
        the_load_reads_what_the_joined_statement_did_windows,
        the_load_reads_what_the_joined_statement_did_posix
    );

    /// Each of the load's id sets is read from an index alone, never from `files`' rows.
    #[test]
    fn the_loads_id_sets_are_read_from_indexes_alone() {
        use crate::fixture::plan::{Plan, steps_of};
        let (c, _) = one_file(PathRules::Windows);
        for sql in [crate::work::WITH_IDENTITY, crate::work::PRESENT, crate::work::PRESENT_PENDING] {
            let plan = steps_of(&Plan::of(&c.conn, sql).unwrap());
            assert!(plan.len() == 1 && plan.iter().all(|p| p.contains("COVERING INDEX")), "{sql}: {plan:?}");
        }
    }

    /// A picture whose stored hashes don't read as 4 orientations' (another length, or not a blob) is left out of the
    /// load and named, not a failure of it (section 6). The re-pend drops its owed row and makes its file pending, so the
    /// import analyses it again; a second re-pend, after a new analysis, leaves the file alone.
    #[test]
    fn a_malformed_blob_is_left_out_of_the_load_and_analysed_again() {
        for stored in ["zeroblob(100)", "'not a blob'"] {
            let (mut c, id) = one_file(PathRules::Windows);
            store_for(&mut c, id, &picture([1; 32], 100));
            assert!(state_owed(&c).contains(&id), "{stored}: a new picture owes its pairs");
            let update = format!("UPDATE analysis SET pdq_dihedral = {stored} WHERE file_id = ?1");
            assert_eq!(c.conn.execute(&update, [id]).unwrap(), 1, "{stored}: the analysis just stored");
            let work = c.pairing_work().unwrap();
            assert!(work.ids.is_empty(), "{stored}: no picture loaded");
            assert_eq!(work.malformed, vec![FileId::new(id)], "{stored}");
            let tx = c.tx().unwrap();
            assert_eq!(tx.pairs_writer().unwrap().repend_malformed(&work).unwrap(), 1, "{stored}");
            tx.commit().unwrap();
            assert!(!state_owed(&c).contains(&id), "{stored}: its owed row is gone");
            let pending: i64 = c.conn.query_row("SELECT pending FROM files WHERE id = ?1", [id], |r| r.get(0)).unwrap();
            assert_eq!(pending, 1, "{stored}: the import analyses it again");
            // Analysed again: this build's hashes, which the re-pend leaves alone.
            store_for(&mut c, id, &picture([1; 32], 100));
            let tx = c.tx().unwrap();
            assert_eq!(tx.pairs_writer().unwrap().repend_malformed(&work).unwrap(), 0, "{stored}");
            tx.commit().unwrap();
        }
    }

    /// Another build's pairing (its version in the marks): the load reads no row, so a row in that build's layout is
    /// never read (section 6).
    #[test]
    fn another_builds_pairing_reads_no_hashes() {
        let (mut c, id) = one_file(PathRules::Windows);
        store_for(&mut c, id, &picture([1; 32], 100));
        assert_eq!(
            c.conn.execute("UPDATE analysis SET pdq_dihedral = zeroblob(100) WHERE file_id = ?1", [id]).unwrap(),
            1,
            "the analysis just stored"
        );
        one_row(
            c.conn
                .execute(
                    "UPDATE meta SET value = ?1 WHERE key = 'pairing_version'",
                    [pg_model::versions::PAIRING_VERSION.saturating_add(1)],
                )
                .unwrap(),
            "the pairing version's mark",
        )
        .unwrap();
        let work = c.pairing_work().unwrap();
        assert!(work.ids.is_empty() && work.malformed.is_empty() && work.hashes.is_empty(), "nothing read");
        assert_ne!(work.marks.version, pg_model::versions::PAIRING_VERSION);
    }

    fn set_rating(c: &Catalog, id: i64, n: u8) {
        c.set_rating(FileId::new(id), Rating::new(n), false).unwrap();
    }

    /// The import's sync of the file's rating, in a transaction of its own.
    fn sync_file(c: &mut Catalog, id: i64, in_file: Option<Rating>) {
        let tx = c.tx().unwrap();
        tx.analysis_writer(versions().import).unwrap().sync_file_rating(FileId::new(id), in_file).unwrap();
        tx.commit().unwrap();
    }

    fn three_way_rating_sync(rules: PathRules) {
        let (mut c, id) = one_file(rules);
        // First import of a file rated elsewhere (a rating app, Explorer): adopted.
        sync_file(&mut c, id, Rating::new(4));
        assert_eq!(raw::rating(&c, id), Some(4));
        // Rated in the app, not written back (or the format can't hold it): the file still says 4, as known, so
        // re-imports keep the catalog's 2.
        set_rating(&c, id, 2);
        sync_file(&mut c, id, Rating::new(4));
        assert_eq!(raw::rating(&c, id), Some(2));
        // Another program changes the file's rating: that is newer, and adopted.
        sync_file(&mut c, id, Rating::new(5));
        assert_eq!(raw::rating(&c, id), Some(5));
        // Another program clears it (writes 0, or removes it): the catalog follows.
        sync_file(&mut c, id, Rating::new(0));
        assert_eq!(raw::rating(&c, id), None);
        sync_file(&mut c, id, None);
        assert_eq!(raw::rating(&c, id), None);
        // A write of the app's own still queued wins over the file: a JPEG the app rates 3, queued for the file.
        raw::insert_analysis(&c, &raw::AnalysisRow { format: Some("jpeg"), ..raw::AnalysisRow::image(id, 10, 100) });
        c.set_rating(FileId::new(id), Rating::new(3), true).unwrap();
        sync_file(&mut c, id, Rating::new(1));
        assert_eq!(raw::rating(&c, id), Some(3));
    }

    under_both_rules!(three_way_rating_sync, three_way_rating_sync_windows, three_way_rating_sync_posix);

    // Unrated is no row: a file that holds no rating (a 0 in it, or none at all) leaves the user's rating alone on its
    // first sync. The store refuses a 0 row.
    fn a_file_with_no_rating_keeps_the_user_rating_on_its_first_sync(rules: PathRules) {
        let (mut c, id) = one_file(rules);
        set_rating(&c, id, 3);
        sync_file(&mut c, id, None);
        assert_eq!(raw::rating(&c, id), Some(3));
    }

    under_both_rules!(
        a_file_with_no_rating_keeps_the_user_rating_on_its_first_sync,
        a_file_with_no_rating_keeps_the_user_rating_on_its_first_sync_windows,
        a_file_with_no_rating_keeps_the_user_rating_on_its_first_sync_posix
    );

    #[test]
    fn the_store_refuses_a_zero_rating_row() {
        let (c, id) = one_file(pg_model::rules::PathRules::Windows);
        assert!(c.conn.execute("INSERT INTO file_ratings(file_id, value) VALUES (?1, 0)", [id]).is_err());
        assert!(c.conn.execute("INSERT INTO file_ratings(file_id, value) VALUES (?1, 5)", [id]).is_ok());
    }

    /// A file rated before its first import: the rating is queued for the file (its format isn't known yet), and the
    /// import, which finds no rating in the file, keeps the catalog's while the write is queued.
    fn a_rating_made_before_the_import_is_kept_and_queued(rules: PathRules) {
        let (mut c, id) = one_file(rules);
        c.set_rating(FileId::new(id), Rating::new(4), true).unwrap();
        assert_eq!(raw::queued(&c, id, "rating"), Some(4), "queued with no analysis");
        sync_file(&mut c, id, None);
        assert_eq!(raw::rating(&c, id), Some(4));
        assert_eq!(raw::queued(&c, id, "rating"), Some(4));
    }

    under_both_rules!(
        a_rating_made_before_the_import_is_kept_and_queued,
        a_rating_made_before_the_import_is_kept_and_queued_windows,
        a_rating_made_before_the_import_is_kept_and_queued_posix
    );
}
