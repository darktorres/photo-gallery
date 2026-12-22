//! The state the tests of the crates around the catalog set up or check, by name. Test-only (this module is behind the
//! `fixture` feature): each statement is a function here, so the SQL is in one place and a test says what it sets up
//! or checks. Production code reads through the catalog's functions. Each returns the statement's error, so a test
//! fails with it.

use std::path::Path;

use crate::core::Catalog;
use crate::error::{Error, Result, at_most_one_row};
use crate::queue::MAX_ATTEMPTS;
use pg_model::ids::{FileId, LinkId};
use pg_model::turns::Turns;
use pg_model::verdict::Verdict;
use rusqlite::{OptionalExtension, params};

use crate::error::changed_rows;

/// Lowers the import version mark of the catalog file at `path` by one, as an older build would have left it: this build's
/// open then finds the import step due. For the driver's tests of the upgrade's status.
pub fn lower_import_version_on_disk(path: &Path) -> rusqlite::Result<()> {
    rusqlite::Connection::open(path)?
        .execute("UPDATE meta SET value = value - 1 WHERE key = 'import_version'", [])
        .map(|_| ())
}

/// Writes the parked rows of the write-back's prober tests into the catalog file at `path` (made by `Catalog::prepare`):
/// library root 1, the whole test drive `D:` ([`super::location`]: its volume's root), in state `root_state`; the folder
/// `p` (id 1); and `folders` folders under it (ids 2 and up, `p\f2` on), each parked at `recheck`. The keys are the
/// tests' own, unique to each folder (no lookup by key reads them).
pub fn park_tree_on_disk(path: &Path, folders: i64, root_state: i64, recheck: i64) -> rusqlite::Result<()> {
    let raw = rusqlite::Connection::open(path)?;
    let serial = i64::from(b'D');
    // The volume root's folder takes the id after the test's folders (`p` is 1, the folders under it 2 and up).
    let root_folder = folders + 2;
    changed_rows(raw.execute("INSERT INTO volumes(id, serial) VALUES (1, ?1)", [serial])?, 1)?;
    changed_rows(raw.execute("INSERT INTO mfolders(id, key) VALUES (1, X'01')", [])?, 1)?;
    changed_rows(
        raw.execute(
            "INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid)
             VALUES (?1, NULL, X'', X'', 1, X'', X'', 1)",
            [root_folder],
        )?,
        1,
    )?;
    changed_rows(
        raw.execute(
            "INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid)
             VALUES (1, ?1, CAST('p' AS BLOB), CAST('p' AS BLOB), 1, CAST('p' AS BLOB), CAST('p' AS BLOB), 1)",
            [root_folder],
        )?,
        1,
    )?;
    // The ids 2 to `folders + 1`: `folders` rows. A negative count is no count of rows, so it is the error.
    let rows = usize::try_from(folders).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(0, folders))?;
    changed_rows(
        raw.execute(
            "WITH RECURSIVE n(i) AS (SELECT 2 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
             INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid)
             SELECT i, 1, CAST('f' || i AS BLOB), CAST('f' || i AS BLOB), 1,
                    CAST('p\\f' || i AS BLOB), CAST('p\\f' || i AS BLOB), 1 FROM n",
            [folders + 1],
        )?,
        rows,
    )?;
    changed_rows(raw.execute("INSERT INTO roots(id, folder_id, added) VALUES (1, ?1, 0)", [root_folder])?, 1)?;
    changed_rows(
        raw.execute(
            "INSERT INTO write_parked_folders(folder_id, root_id, recheck_at)
             SELECT id, 1, ?1 FROM folders WHERE id BETWEEN 2 AND ?2",
            params![recheck, folders + 1],
        )?,
        rows,
    )?;
    changed_rows(
        raw.execute(
            "INSERT INTO write_parked_roots(root_id, folder_id, recheck_at, state) VALUES (1, ?1, 0, ?2)",
            params![root_folder, root_state],
        )?,
        1,
    )?;
    Ok(())
}

/// A scan row. Ids are the test's own: [`super::insert`] needs scan 1, and the folders its files name. The scan's folder is
/// the root's (made by the tree when it lacks it).
pub fn add_scan(c: &Catalog, id: i64, root: &str) -> Result<()> {
    let folder = super::fixture_folder(c, None, root)?;
    let scans = c.conn.execute("INSERT INTO scans(id, folder_id, started) VALUES (?1, ?2, 0)", params![id, folder])?;
    changed_rows(scans, 1)?;
    Ok(())
}

/// A folder row with the test's id (see [`add_scan`]); its path is a test's ([`super::location`]).
pub fn add_folder(c: &Catalog, id: i64, path: &str) -> Result<()> {
    let folder = super::fixture_folder(c, Some(id), path)?;
    if folder != id {
        return Err(Error::Invalid(format!("the folder {path} was given id {id} and has {folder}")));
    }
    Ok(())
}

/// Puts every file on its folder's volume, where a scan records it. [`super::insert`] puts each on volume 1, whatever the
/// drive of its folder, so a test of a list that reads the volumes its roots are on (`Catalog::root_volumes`) calls this.
pub fn files_on_their_folders_volume(c: &Catalog) -> Result<()> {
    c.conn.execute_batch(
        "UPDATE files SET volume = (SELECT fo.volume FROM links l JOIN folders fo ON fo.id = l.folder_id
                                    WHERE l.file_id = files.id ORDER BY l.id LIMIT 1)",
    )?;
    Ok(())
}

/// An analysis row at this build's import version for every file, with no pixel data: a stub for the tests that only need
/// the row (the thumbnail pass reads its size, mtime, rotation and kind). At the registry's version, so the import doesn't
/// find it owed.
pub fn stub_analysis_of_all(c: &Catalog) -> Result<()> {
    c.conn.execute_batch(&format!(
        "INSERT INTO analysis(file_id, version, size, mtime, rotation, kind, analyzed, content_gen)
             SELECT id, {}, size, mtime, turns, kind, 0, content_gen FROM files;",
        pg_model::versions::IMPORT_VERSION
    ))?;
    let ids: Vec<i64> =
        c.conn.prepare("SELECT id FROM files")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    for id in ids {
        crate::writers::touch_analysis(&c.conn, id)?;
    }
    Ok(())
}

/// The catalog's own change number, as a restored copy of an older catalog would have it.
pub fn set_meta_seq(c: &Catalog, value: i64) -> Result<()> {
    changed_rows(c.conn.execute("UPDATE meta SET value = ?1 WHERE key = 'seq'", [value])?, 1)?;
    Ok(())
}

/// Time passes for every scan lease: each heartbeat is `secs` older (a walk that has not renewed since, as a listing that
/// outlasts the lease does not). Past `SCAN_LEASE_SECS`, the lease is one a crashed walk left, and the next walk takes it.
pub fn age_leases(c: &Catalog, secs: i64) -> Result<()> {
    // Zero leases is a normal state (no walk has taken one), so the count is logged rather than required.
    let aged = c.conn.execute("UPDATE scan_leases SET heartbeat = heartbeat - ?1", [secs])?;
    tracing::debug!(secs, aged, "fixture.leases.aged");
    Ok(())
}

/// A file changed on disk: its mtime is `mtime` (on its links, which the file takes it from, a content generation up),
/// and its analysis follows, to the new generation, as a metadata write's does.
pub fn change_mtime(c: &Catalog, id: FileId, mtime: i64) -> Result<()> {
    // A file in the catalog has links, and each takes the mtime: none means the file is not there.
    if c.conn.execute("UPDATE links SET mtime = ?2 WHERE file_id = ?1", params![id.get(), mtime])? == 0 {
        return Err(Error::NotInCatalog { id: id.get() });
    }
    // A file has an analysis row once it is analysed: one the scan only listed has none, which is not a change to make. A
    // second row would be the error (the table keys one row per file).
    at_most_one_row(
        c.conn.execute(
            "UPDATE analysis SET mtime = ?2, content_gen = (SELECT content_gen FROM files WHERE id = ?1) WHERE file_id = ?1",
            params![id.get(), mtime],
        )?,
        "a file's analysis row",
    )?;
    Ok(())
}

/// The files the catalog lists and has not found missing, by name: each at each of its present links.
pub fn present_files(c: &Catalog) -> Result<Vec<(FileId, String)>> {
    let mut stmt = c.conn.prepare("SELECT file_id, name FROM links WHERE missing = 0 ORDER BY name")?;
    // A name with no UTF-8 form is shown lossily (its display form), so the listing never fails on one.
    let rows = stmt.query_map([], |r| {
        let name: Vec<u8> = r.get(1)?;
        Ok((FileId::new(r.get(0)?), pg_model::name::Name::from_raw(&name).display().into_owned()))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The present links (the grid's entries), by id: each with its file and its name, so a test can tell an entry that
/// kept its id (a rename) from one deleted and made again.
pub fn present_links(c: &Catalog) -> Result<Vec<(LinkId, FileId, String)>> {
    let mut stmt = c.conn.prepare("SELECT id, file_id, name FROM links WHERE missing = 0 ORDER BY id")?;
    let rows = stmt.query_map([], |r| {
        let name: Vec<u8> = r.get(2)?;
        Ok((
            LinkId::new(r.get(0)?),
            FileId::new(r.get(1)?),
            pg_model::name::Name::from_raw(&name).display().into_owned(),
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The id of the file called `name` (the file of the first link of that name).
pub fn file_id(c: &Catalog, name: &str) -> Result<FileId> {
    Ok(FileId::new(c.conn.query_row(
        "SELECT file_id FROM links WHERE name = ?1 ORDER BY id LIMIT 1",
        [name.as_bytes()],
        |r| r.get(0),
    )?))
}

/// The id and the location the database has for the file called `name` (its folder's location and its name).
pub fn file_and_location(c: &Catalog, name: &str) -> Result<(FileId, pg_model::location::Location)> {
    let id = file_id(c, name)?;
    let location = c.file_location(id)?.ok_or(Error::NotInCatalog { id: id.get() })?;
    Ok((id, location))
}

/// The turn the file holds in the catalog (`files.turns`), by name.
pub fn file_rotation(c: &Catalog, name: &str) -> Result<Turns> {
    let id = file_id(c, name)?;
    let stored: i64 = c.conn.query_row("SELECT turns FROM files WHERE id = ?1", [id.get()], |r| r.get(0))?;
    Ok(Turns::of(stored))
}

/// Marks the file missing, as a scan that doesn't find it does: its links go missing, and it follows them.
pub fn mark_missing(c: &Catalog, id: FileId) -> Result<()> {
    // A file in the catalog has links, and each goes missing: none means the file is not there.
    if c.conn.execute("UPDATE links SET missing = 1 WHERE file_id = ?1", [id.get()])? == 0 {
        return Err(Error::NotInCatalog { id: id.get() });
    }
    Ok(())
}

/// The rating the catalog holds for the file (`ratings`), unrated as `None`.
pub fn rating_of(c: &Catalog, id: FileId) -> Result<Option<u8>> {
    Ok(c.conn.query_row("SELECT rating FROM ratings WHERE file_id = ?1", [id.get()], |r| r.get(0)).optional()?)
}

/// The rating the file itself holds (`file_ratings`, as it was written into the file or read from it), unrated as `None`.
pub fn file_rating_of(c: &Catalog, id: FileId) -> Result<Option<u8>> {
    Ok(c.conn.query_row("SELECT value FROM file_ratings WHERE file_id = ?1", [id.get()], |r| r.get(0)).optional()?)
}

/// The verdict the catalog holds for the file (`verdicts`), none as `None`.
pub fn verdict_of(c: &Catalog, id: FileId) -> Result<Option<Verdict>> {
    let code: Option<u8> =
        c.conn.query_row("SELECT verdict FROM verdicts WHERE file_id = ?1", [id.get()], |r| r.get(0)).optional()?;
    Ok(code.and_then(Verdict::from_code))
}

/// Whether the file has its fix mark (`fixes`).
pub fn fix_marked(c: &Catalog, id: FileId) -> Result<bool> {
    Ok(c.conn.query_row("SELECT EXISTS(SELECT 1 FROM fixes WHERE file_id = ?1)", [id.get()], |r| r.get(0))?)
}

/// The `borders_due` flag of the file called `name`: 1 while the borders pass still has to read it.
pub fn borders_due(c: &Catalog, name: &str) -> Result<i64> {
    let id = file_id(c, name)?;
    Ok(c.conn.query_row("SELECT borders_due FROM files WHERE id = ?1", [id.get()], |r| r.get(0))?)
}

/// Whether the file called `name` owes its pairs (a `pairs_owed` row): true until the pairing pass has paired it.
pub fn owes_pairs(c: &Catalog, name: &str) -> Result<bool> {
    Ok(c.conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pairs_owed o JOIN links l ON l.file_id = o.file_id WHERE l.name = ?1)",
        [name.as_bytes()],
        |r| r.get(0),
    )?)
}

/// The page cache of the catalog's connection, in bytes.
pub fn cache_size(c: &Catalog) -> Result<u64> {
    Ok(pg_dbfile::cache_size(&c.conn)?)
}

/// Every pair stored, as its two files' ids (`a` below `b`) and its distance, in order.
pub fn pairs(c: &Catalog) -> Result<Vec<(i64, i64, i64)>> {
    let mut stmt = c.conn.prepare("SELECT a, b, distance FROM pdq_pairs ORDER BY a, b")?;
    Ok(stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?)
}

/// The pairs shown (`present_pdq_pairs`: both files present), as [`pairs`] lists them.
pub fn shown_pairs(c: &Catalog) -> Result<Vec<(i64, i64, i64)>> {
    let mut stmt = c.conn.prepare("SELECT a, b, distance FROM present_pdq_pairs ORDER BY a, b")?;
    Ok(stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?)
}

/// The file's volume went away and came back renumbered, and it was not there meanwhile: its row is missing, on the
/// volume `volume` (one no scan sees), under the name `name`, as a scan of the old volume left it.
pub fn on_lost_volume(c: &Catalog, id: FileId, volume: i64, name: &str) -> Result<()> {
    // The volume's serial, interned as a writer interns it: a serial the catalog has already is not inserted again.
    let interned = c.conn.execute("INSERT OR IGNORE INTO volumes(serial) VALUES (?1)", [volume])?;
    tracing::debug!(volume, interned, "fixture.volume.interned");
    if c.conn
        .execute("UPDATE links SET name = ?2, missing = 1 WHERE file_id = ?1", params![id.get(), name.as_bytes()])?
        == 0
    {
        return Err(Error::NotInCatalog { id: id.get() });
    }
    changed_rows(
        c.conn.execute(
            "UPDATE files SET volume = (SELECT id FROM volumes WHERE serial = ?2) WHERE id = ?1",
            params![id.get(), volume],
        )?,
        1,
    )?;
    Ok(())
}

/// The file's analysis was made by a build of import version `version` (an older one, say).
pub fn set_analysis_version(c: &Catalog, id: FileId, version: i64) -> Result<()> {
    let changed = c.conn.execute("UPDATE analysis SET version = ?2 WHERE file_id = ?1", params![id.get(), version])?;
    changed_rows(changed, 1)?;
    Ok(())
}

/// Makes every pair write fail, until [`allow_pair_writes`]: a pass that writes a pair then fails as a write does.
pub fn fail_pair_writes(c: &Catalog) -> Result<()> {
    Ok(c.conn.execute_batch(
        "CREATE TRIGGER pairs_fault BEFORE INSERT ON pdq_pairs BEGIN SELECT RAISE(ABORT, 'a test fault'); END;",
    )?)
}

/// Lets the pair writes through again (see [`fail_pair_writes`]).
pub fn allow_pair_writes(c: &Catalog) -> Result<()> {
    Ok(c.conn.execute_batch("DROP TRIGGER pairs_fault;")?)
}

/// The view `name` is gone from the catalog's file, until [`give_back_view`] is given what this returns (its SQL): a read
/// of it fails, and so does an open of the catalog, whose schema is not the build's. A connection open already goes on.
pub fn take_view(c: &Catalog, name: &str) -> Result<String> {
    let sql: String =
        c.conn.query_row("SELECT sql FROM sqlite_schema WHERE type = 'view' AND name = ?1", [name], |r| r.get(0))?;
    c.conn.execute_batch(&format!("DROP VIEW {name}"))?;
    Ok(sql)
}

/// The view [`take_view`] took, made again from its SQL.
pub fn give_back_view(c: &Catalog, sql: &str) -> Result<()> {
    Ok(c.conn.execute_batch(sql)?)
}

/// The table `from` of the catalog's file is called `to`: a read of it fails until it has its name again.
pub fn rename_table(c: &Catalog, from: &str, to: &str) -> Result<()> {
    Ok(c.conn.execute_batch(&format!("ALTER TABLE {from} RENAME TO {to}"))?)
}

/// On this connection alone, a read of the view `name` fails, until [`mend_view`]: a temporary view of the same name, over
/// a table that is not there, is read in its place. The catalog's file is as it was.
pub fn break_view(c: &Catalog, name: &str) -> Result<()> {
    Ok(c.conn.execute_batch(&format!("CREATE TEMP VIEW {name} AS SELECT * FROM no_such_table"))?)
}

/// Undoes [`break_view`].
pub fn mend_view(c: &Catalog, name: &str) -> Result<()> {
    Ok(c.conn.execute_batch(&format!("DROP VIEW temp.{name}"))?)
}

/// What [`fail_walk_after_replacement`] does to a walk once its pairing has committed a replacement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WalkFault {
    /// The walk's lease is gone with the replacement's transaction, as another process that took it over leaves it: the
    /// walk's next write finds it lost.
    LeaseTaken,
    /// The walk's missing marks can't be written.
    MarksRefused,
}

/// On this connection, a walk fails once its pairing has replaced a file that has a queued write's temp file, until
/// [`let_walks_end`]: what the replacement committed is then what the failed walk has to hand over.
pub fn fail_walk_after_replacement(c: &Catalog, fault: WalkFault) -> Result<()> {
    Ok(c.conn.execute_batch(match fault {
        WalkFault::LeaseTaken => {
            "CREATE TEMP TRIGGER walk_fault AFTER UPDATE OF temp ON main.file_writes
             WHEN old.temp IS NOT NULL AND new.temp IS NULL BEGIN DELETE FROM scan_leases; END;"
        }
        WalkFault::MarksRefused => {
            "CREATE TEMP TRIGGER walk_fault BEFORE UPDATE OF missing ON main.links
             WHEN old.missing = 0 AND new.missing = 1 AND NOT EXISTS (SELECT 1 FROM file_writes WHERE temp IS NOT NULL)
             BEGIN SELECT RAISE(ABORT, 'a test fault'); END;"
        }
    })?)
}

/// Undoes [`fail_walk_after_replacement`].
pub fn let_walks_end(c: &Catalog) -> Result<()> {
    Ok(c.conn.execute_batch("DROP TRIGGER temp.walk_fault;")?)
}

/// The catalog has given out file ids up to `high`, as if the files that had them were gone for good.
pub fn file_ids_given_to(c: &Catalog, high: i64) -> Result<()> {
    c.conn.execute_batch("DELETE FROM sqlite_sequence WHERE name = 'files'")?;
    changed_rows(c.conn.execute("INSERT INTO sqlite_sequence(name, seq) VALUES ('files', ?1)", [high])?, 1)?;
    Ok(())
}

/// The eight directions of the file's PDQ hash are of a length no build writes: a blob the pairing's load can't read.
pub fn malform_hashes(c: &Catalog, id: FileId) -> Result<()> {
    let changed = c.conn.execute("UPDATE analysis SET pdq_dihedral = zeroblob(100) WHERE file_id = ?1", [id.get()])?;
    if changed != 1 {
        return Err(Error::Invalid(format!("file {} has no analysis to malform", id.get())));
    }
    Ok(())
}

/// Make the borders of the file called `name` due again, its file unchanged (as an analysis made again does).
pub fn make_borders_due(c: &Catalog, name: &str) -> Result<()> {
    let id = file_id(c, name)?;
    changed_rows(c.conn.execute("UPDATE files SET borders_due = 1 WHERE id = ?1", [id.get()])?, 1)?;
    Ok(())
}

/// The width and height the analysis holds for each present file, by name.
pub fn analysis_sizes(c: &Catalog) -> Result<Vec<(u32, u32)>> {
    let mut stmt = c
        .conn
        .prepare("SELECT a.width, a.height FROM analysis a JOIN links l ON l.file_id = a.file_id ORDER BY l.name")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The turn the analysis holds for the file (its pending turn, when a turn is queued and not yet analysed).
pub fn analysis_rotation(c: &Catalog, id: FileId) -> Result<Turns> {
    let stored: i64 = c.conn.query_row("SELECT rotation FROM analysis WHERE file_id = ?1", [id.get()], |r| r.get(0))?;
    Ok(Turns::of(stored))
}

/// Sets the turn the analysis holds for the file.
pub fn set_analysis_rotation(c: &Catalog, id: FileId, turns: Turns) -> Result<()> {
    let changed =
        c.conn.execute("UPDATE analysis SET rotation = ?2 WHERE file_id = ?1", params![id.get(), turns.get()])?;
    changed_rows(changed, 1)?;
    Ok(())
}

/// One row per present file that has a video analysis, by name: the name, the kind, the width, the height, the
/// duration and the poster time in milliseconds, and whether the pixel hash is missing (1) or present (0).
pub type MediaRow = (String, String, i64, i64, i64, i64, Option<i64>);

/// A present file's stored hashes: its name, its file hash and its pixel hash (`None` while not made).
pub type StoredHashes = (String, Option<Vec<u8>>, Option<Vec<u8>>);

/// Every present file's stored hashes, by name.
pub fn stored_hashes(c: &Catalog) -> Result<Vec<StoredHashes>> {
    let mut stmt = c.conn.prepare(
        "SELECT CAST(l.name AS TEXT), a.file_hash, a.pixel_hash
             FROM links l JOIN analysis a ON a.file_id = l.file_id ORDER BY l.name",
    )?;
    Ok(stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?)
}

/// The media rows of the present files (see [`MediaRow`]).
pub fn media_rows(c: &Catalog) -> Result<Vec<MediaRow>> {
    let mut stmt = c.conn.prepare(concat!(
        "SELECT CAST(l.name AS TEXT), CASE f.kind WHEN ",
        pg_model::kind_video!(),
        " THEN 'video' ELSE 'image' END, a.width, a.height, a.duration_ms, a.poster_ms, a.pixel_hash IS NULL
             FROM files f JOIN links l ON l.file_id = f.id JOIN analysis a ON a.file_id = f.id ORDER BY l.name"
    ))?;
    let rows =
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The capture time the analysis holds for the file called `name`, if it has one.
pub fn taken_of(c: &Catalog, name: &str) -> Result<Option<i64>> {
    Ok(c.conn.query_row(
        "SELECT taken FROM analysis a JOIN links l ON l.file_id = a.file_id WHERE l.name = ?1",
        [name.as_bytes()],
        |r| r.get(0),
    )?)
}

/// The Unix time at which the local clock shows `wall` seconds (as SQLite reads the local time zone).
pub fn local_epoch(c: &Catalog, wall: i64) -> Result<i64> {
    Ok(c.conn.query_row("SELECT unixepoch(?1, 'unixepoch', 'localtime')", [wall], |r| r.get(0))?)
}

/// Writes still to be tried: their attempts are below the queue's limit. (The queue's own count, `Catalog::left_to_write`,
/// leaves out a failed write with no temp file, which is not tried again until its time comes.)
pub fn writes_still_tried(c: &Catalog) -> Result<i64> {
    Ok(c.conn.query_row("SELECT count(*) FROM file_writes WHERE attempts < ?1", [MAX_ATTEMPTS], |r| r.get(0))?)
}

/// The write rows the queue holds for the file, whatever their kind.
pub fn writes_queued(c: &Catalog, id: FileId) -> Result<i64> {
    Ok(c.conn.query_row("SELECT count(*) FROM file_writes WHERE file_id = ?1", [id.get()], |r| r.get(0))?)
}

/// The state of the file's write row in the queue: the tries so far, the temp file a finishing copy left, and the
/// last error.
pub struct WriteRow {
    /// The tries so far.
    pub attempts: i64,
    /// The temp file a finishing copy left, if any.
    pub temp: Option<pg_model::location::Location>,
    /// The last error, as text, if any.
    pub error: Option<String>,
}

/// The file's write row (it must be in the queue: an error otherwise).
pub fn write_row(c: &Catalog, id: FileId) -> Result<WriteRow> {
    write_row_on(
        c,
        "SELECT attempts, temp, error, (SELECT serial FROM volumes WHERE id = temp_volume) FROM file_writes
         WHERE file_id = ?1",
        [id.get()],
    )
}

/// The file's write row of `kind` (`rating` or `rotation`), for a file with both queued (it must be in the queue: an
/// error otherwise).
pub fn write_row_of(c: &Catalog, id: FileId, kind: &str) -> Result<WriteRow> {
    write_row_on(
        c,
        concat!(
            "SELECT attempts, temp, error, (SELECT serial FROM volumes WHERE id = temp_volume)",
            " FROM file_writes WHERE file_id = ?1 AND kind = ?2"
        ),
        params![id.get(), kind],
    )
}

/// The one write row `sql` selects (its columns: attempts, temp, error, the temp's volume serial), read and its temp's
/// location read.
fn write_row_on(c: &Catalog, sql: &str, params: impl rusqlite::Params) -> Result<WriteRow> {
    let (attempts, temp, error, serial): (i64, Option<Vec<u8>>, Option<String>, Option<i64>) =
        c.conn.query_row(sql, params, |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    let temp = match (temp, serial) {
        (Some(bytes), Some(serial)) => Some(crate::types::stored_location(c.rules(), serial, &bytes)?),
        _ => None,
    };
    Ok(WriteRow { attempts, temp, error })
}

/// Queues a write of `kind` (`rating` or `rotation`) with `value` for the file, as a change made by hand.
pub fn queue_write(c: &Catalog, id: FileId, kind: &str, value: i64) -> Result<()> {
    changed_rows(
        c.conn.execute(
            "INSERT INTO file_writes(file_id, kind, value, queued) VALUES (?1, ?2, ?3, 0)",
            params![id.get(), kind, value],
        )?,
        1,
    )?;
    Ok(())
}

/// Queues a write whose copy was finished when the app stopped: its temp file `temp` is beside the original. The record
/// the copy would have made (`queue::TempRecord`) is the temp's BLAKE3 when the temp is on disk where `mounts` puts it
/// (zeros when it is not), and the file's (size, mtime) as the catalog holds them, which are the original's as it was
/// read.
pub fn queue_finished_copy(
    c: &Catalog,
    id: FileId,
    kind: &str,
    value: i64,
    temp: &pg_model::location::Location,
    mounts: &pg_platform::mounts::MountTable,
) -> Result<()> {
    let (size, mtime): (i64, i64) =
        c.conn.query_row("SELECT size, mtime FROM files WHERE id = ?1", [id.get()], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let on_disk =
        mounts.full(temp).and_then(|full| std::fs::read(pg_platform::names::disk_path(c.rules(), &full)).ok());
    let hash = on_disk.map_or([0; 32], |bytes| pg_model::analysis::FileHash::of(&bytes).0);
    let volume = crate::types::volume_id(&c.conn, temp.volume())?;
    changed_rows(
        c.conn.execute(
            "INSERT INTO file_writes(file_id, kind, value, queued, temp_volume, temp, temp_value, temp_hash, before_size,
                                     before_mtime)
             VALUES (?1, ?2, ?3, 0, ?8, ?4, ?3, ?5, ?6, ?7)",
            params![id.get(), kind, value, c.rules().join(temp.place()), &hash[..], size, mtime, volume],
        )?,
        1,
    )?;
    Ok(())
}

/// The stored notice rows of kind `kind` are rewritten to kind `to_kind` with `data` as their payload: a row that won't
/// read, as an older build or a damaged file leaves one. Returns how many rows changed.
pub fn rewrite_notices(c: &Catalog, kind: &str, to_kind: &str, data: &str) -> Result<usize> {
    Ok(c.conn.execute("UPDATE notices SET kind = ?2, data = ?3 WHERE kind = ?1", params![kind, to_kind, data])?)
}
