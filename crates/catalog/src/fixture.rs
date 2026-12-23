//! Test catalogs: files inserted as the scanner would, with their merged folders. Behind the `fixture` feature (and in
//! this crate's tests), so every crate that reads a catalog in its tests builds the same files. `raw` (the rows as the
//! scanner writes them) is for this crate's own tests only.

pub mod plan;
#[cfg(test)]
pub(crate) mod raw;
pub mod state;

pub use plan::{
    Fanout, Plan, Stat, Step, assert_bounded, assert_streaming, assert_temps, assert_write_fanout, bounded_violation,
    steps_of, streaming_violation, temps, temps_violation, with_billion_stats, write_fanout,
};

use std::path::Path;

use crate::core::Catalog;
use crate::error::{Error, Result};
use crate::schema::{apply_settings, register};
use pg_dbfile::{any_rows, expect_rows};
use pg_model::ids::{FileId, FolderId};
use pg_model::location::Location;
use pg_model::rules::PathRules;
use pg_model::turns::Turns;
use pg_platform::mounts::{Mount, MountPoint, MountTable};
use rusqlite::{Connection, params};

/// A file row; `folder` must exist in `folders`.
pub struct File {
    /// The file's id.
    pub id: FileId,
    /// The folder it is in (a `folders` row).
    pub folder: FolderId,
    /// The name's exact bytes (a name with no UTF-8 form is one of these too).
    pub name: &'static [u8],
    /// The file's kind, by its name (`"image"`, `"video"`; the row stores its code).
    pub kind: &'static str,
    /// The file's size in bytes.
    pub size: i64,
    /// The file's modification time (Unix seconds).
    pub mtime: i64,
    /// The file's identity on its volume (its file reference).
    pub file_ref: i64,
    /// Whether the file is marked missing.
    pub missing: bool,
    /// The file's quarter turns in the catalog.
    pub turns: Turns,
}

impl File {
    /// An image present on volume 1, its file reference its id.
    pub fn new(id: FileId, folder: FolderId, name: &'static str, size: i64, mtime: i64) -> File {
        File::named(id, folder, name.as_bytes(), size, mtime)
    }

    /// [`File::new`] for a name given as its exact bytes, which a `&str` can't hold (a lone surrogate, a raw byte).
    pub fn named(id: FileId, folder: FolderId, name: &'static [u8], size: i64, mtime: i64) -> File {
        File { id, folder, name, kind: "image", size, mtime, file_ref: id.get(), missing: false, turns: Turns::NONE }
    }
}

/// While held, every ledger write (record or clear) on the connections of one catalog file fails: a ledger that can't be
/// written, as an aborted statement would leave it. The fault is scoped to that file, so the other catalogs of the process,
/// and the tests that use them, are unaffected.
pub struct LedgerWritesFail(String);

impl LedgerWritesFail {
    /// Makes the ledger writes of `catalog`'s file fail until the fault is dropped. A catalog in memory has no file to
    /// name, so it is refused.
    pub fn on(catalog: &Catalog) -> Result<LedgerWritesFail> {
        let file = catalog
            .file()
            .ok_or_else(|| Error::Invalid("a catalog in memory has no file for a ledger fault".into()))?
            .to_string();
        crate::writers::LEDGER_FAULT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(file.clone());
        Ok(LedgerWritesFail(file))
    }
}

impl Drop for LedgerWritesFail {
    fn drop(&mut self) {
        let mut faulted = crate::writers::LEDGER_FAULT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(at) = faulted.iter().position(|f| *f == self.0) {
            // The removal is the effect: the fault's name goes with it, and nothing needs it back.
            drop(faulted.remove(at));
        }
    }
}

/// The write transactions this thread begins, watched while this is held: the SQL work each did while it held the
/// catalog's write lock, from its begin to its commit or rollback (`transaction::write_transaction`; every catalog write
/// but the preparation's version marks takes it), and whether one is open now ([`WriteHolds::holding`]). What a test of a
/// walk checks: no hold may span a listing or a pause.
pub struct WriteHolds(());

impl WriteHolds {
    /// Start the watch (one per thread: a second starts it over).
    pub fn watch() -> WriteHolds {
        crate::transaction::watch_holds();
        WriteHolds(())
    }

    /// The holds that ended since the watch began or was last taken, in the order they ended: each one's SQL work, in the
    /// thread's SQL ticks of 100 000 virtual-machine steps (`pg_dbfile::install_progress`; `None` on a thread that has no
    /// counter). A count of work, not a time, so the same work counts the same on any machine however busy.
    pub fn take(&self) -> Vec<Option<u64>> {
        crate::transaction::take_holds()
    }

    /// Whether the calling thread has a watched write transaction open now: what a lister asks, to hold a walk to listing
    /// nothing under the write lock.
    pub fn holding() -> bool {
        crate::transaction::holding()
    }
}

impl Drop for WriteHolds {
    fn drop(&mut self) {
        crate::transaction::unwatch_holds();
    }
}

/// The first id the tree's own rows take in a test catalog. A test names its folders by small ids of its own, and the places
/// above a folder (made by the tree, [`fixture_folder`]) take ids from here up, so the two never meet.
const FIXTURE_IDS: i64 = 1_000_000;

/// Gives the folder row `from` the id `to`, and every row whose foreign key names `from` the new id (test-only: a test names
/// its folders by its own ids, and a tree row made before the test named one takes the test's). Foreign keys are off for
/// the move, and back on as they were.
fn retarget(conn: &Connection, from: i64, to: i64) -> Result<()> {
    let refs: Vec<(String, String)> = conn
        .prepare(
            "SELECT m.name, f.\"from\" FROM sqlite_schema m JOIN pragma_foreign_key_list(m.name) f
             WHERE m.type = 'table' AND f.\"table\" = 'folders' AND f.\"to\" = 'id'",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let was_on: bool = conn.query_row("PRAGMA foreign_keys", [], |r| r.get::<_, i64>(0))? != 0;
    conn.pragma_update(None, "foreign_keys", false)?;
    for (table, column) in &refs {
        // A table may have any number of rows that name `from`, none included.
        any_rows(
            conn.execute(&format!("UPDATE \"{table}\" SET \"{column}\" = ?1 WHERE \"{column}\" = ?2"), [to, from])?,
        );
    }
    expect_rows(
        conn.execute("UPDATE folders SET id = ?1 WHERE id = ?2", [to, from])?,
        1,
        format_args!("the folder {from} given the id {to}"),
    )?;
    conn.pragma_update(None, "foreign_keys", was_on)?;
    Ok(())
}

/// Frees the folder id `id` for a test's folder: the row that holds it (another folder's, made earlier, such as the root
/// `rooted` made under id 1) moves to the next id the tree would take ([`retarget`]).
fn free_id(conn: &Connection, id: i64) -> Result<()> {
    let held: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE id = ?1)", [id], |r| r.get(0))?;
    if held {
        let fresh: i64 =
            conn.query_row("UPDATE sqlite_sequence SET seq = seq + 1 WHERE name = 'folders' RETURNING seq", [], |r| {
                r.get(0)
            })?;
        retarget(conn, id, fresh)?;
    }
    Ok(())
}

/// The folder row of `path` (a test's text, [`location`]), with id `id` when one is given (a row the path has is moved to
/// that id, [`retarget`]), or else with the next id (the row the tree has, or makes). The places above it are made by the tree when it lacks
/// them, so the row's parent is the row of its parent place. Returns the row's id.
pub(crate) fn fixture_folder(c: &Catalog, id: Option<i64>, path: &str) -> Result<i64> {
    let (conn, rules) = (&c.conn, c.rules());
    let location = location(rules, path)?;
    // The first fixture folder makes the sequence's row or moves it up; for the next ones both change nothing.
    any_rows(conn.execute(
        "INSERT INTO sqlite_sequence(name, seq) SELECT 'folders', ?1
         WHERE NOT EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'folders')",
        [FIXTURE_IDS],
    )?);
    any_rows(conn.execute("UPDATE sqlite_sequence SET seq = ?1 WHERE name = 'folders' AND seq < ?1", [FIXTURE_IDS])?);
    let Some(id) = id else {
        return Ok(crate::tree::ensure_place(conn, rules, &location)?.0);
    };
    if let Some((existing, _)) = crate::tree::row_of(conn, rules, &location)? {
        // The row the tree made for this place (an ancestor of an earlier fixture, or the root `add_root` made) takes the
        // test's id, with every row that names it.
        if existing != id {
            free_id(conn, id)?;
            retarget(conn, existing, id)?;
        }
        return Ok(id);
    }
    free_id(conn, id)?;
    let parent = match location.split_last() {
        Some((parent, _)) => Some(crate::tree::ensure_place(conn, rules, &parent)?.0),
        None => None,
    };
    Ok(crate::tree::insert_row(conn, rules, Some(id), &location, parent)?.0)
}

/// The volume serial of a test's Linux root (`/`), and of any path whose anchor is not a drive letter ([`location`]).
pub const ROOT_VOLUME: u64 = 1;

/// The location a test names by its path's text, as it reads under the rules (`D:\p`, `/p`): its parts on the volume its
/// drive names. A test's drives are the letters, each its own volume, whose serial is the letter's code (`D:` is 0x44,
/// any case); the Linux root, and any other anchor, is volume [`ROOT_VOLUME`]. [`test_mounts`] mounts them.
pub fn location(rules: PathRules, text: &str) -> Result<Location> {
    let path = rules.parse(text).ok_or_else(|| Error::Invalid(format!("{text:?} is not a test path")))?;
    Ok(Location::new(drive_volume(&path.anchor), path.parts))
}

/// The volume of a test's drive ([`location`]).
fn drive_volume(anchor: &pg_model::name::Name) -> u64 {
    match anchor.as_bytes() {
        [letter, b':'] if letter.is_ascii_alphabetic() => u64::from(letter.to_ascii_uppercase()),
        _ => ROOT_VOLUME,
    }
}

/// The mount table of a test's drives ([`location`]): under the Windows rules each letter mounted at its drive, under the
/// Linux rules the root volume at `/`. So a test's location and its full path are the text it was named by.
pub fn test_mounts(rules: PathRules) -> MountTable {
    let mount = |volume: u64, at: &str| {
        rules.parse(at).map(|at| Mount {
            volume,
            label: String::new(),
            guid_path: String::new(),
            points: vec![MountPoint::whole(at)],
        })
    };
    let mounts = match rules {
        PathRules::Windows => {
            (b'A'..=b'Z').filter_map(|letter| mount(u64::from(letter), &format!("{}:\\", char::from(letter)))).collect()
        }
        PathRules::Posix => mount(ROOT_VOLUME, "/").into_iter().collect(),
    };
    MountTable::new(rules, mounts)
}

/// The stored code of a kind's name (`"image"`, `"video"`), as a test names it.
fn kind_code(name: &str) -> Result<i64> {
    match name {
        "image" => Ok(pg_model::media::Kind::Image.code()),
        "video" => Ok(pg_model::media::Kind::Video.code()),
        other => Err(Error::Invalid(format!("{other:?} is not a kind"))),
    }
}

/// Insert the files (scan 1 must exist), each on volume 1 (interned as a writer interns it) with one link, in its folder
/// and its folder's merged folder. The link's id is the file's, so a test names a file's one grid entry by the file's id.
pub fn insert(catalog: &Catalog, files: &[File]) -> Result<()> {
    let conn = &catalog.conn;
    // Volume 1 may be there already.
    any_rows(conn.execute("INSERT INTO volumes(serial) VALUES (1) ON CONFLICT(serial) DO NOTHING", [])?);
    for f in files {
        let mid: i64 =
            conn.query_row("SELECT mid FROM folders WHERE id = ?1", [f.folder.get()], |r| r.get(0)).map_err(|e| {
                Error::step(
                    format!("the folder {} of {}", f.folder.get(), pg_model::name::Name::from_raw(f.name).display()),
                    e,
                )
            })?;
        let name = pg_model::name::Name::from_raw(f.name);
        let ext = pg_model::media::Ext::of_name_bytes(f.name)
            .ok_or_else(|| Error::Invalid(format!("{} is not a media file", name.display())))?;
        // A new row's change number, as the scan's writer takes it: one `meta.seq` a file, as the trigger it replaces took.
        let change: i64 =
            conn.query_row("UPDATE meta SET value = value + 1 WHERE key = 'seq' RETURNING value", [], |r| r.get(0))?;
        expect_rows(
            conn.execute(
                "INSERT INTO files(id, volume, file_ref, kind, size, mtime, missing, turns, pending, seq, changed, content_gen)
                 VALUES (?1, (SELECT id FROM volumes WHERE serial = 1), ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8, ?8, 1)",
                params![f.id.get(), f.file_ref, kind_code(f.kind)?, f.size, f.mtime, f.missing, f.turns.get(), change],
            )
            .map_err(|e| Error::step(format!("insert {}", name.display()), e))?,
            1,
            format_args!("the file {}", name.display()),
        )?;
        expect_rows(
            conn.execute(
                "INSERT INTO links(id, file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                 VALUES (?1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![f.id.get(), f.folder.get(), mid, f.name, ext.code(), f.size, f.mtime, f.missing, change],
            )
            .map_err(|e| Error::step(format!("link {}", name.display()), e))?,
            1,
            format_args!("the link {}", name.display()),
        )?;
    }
    Ok(())
}

/// A file's size and mtime as a scan that found it changed records them: the state the thumbnail and failure keys name,
/// so a file rewritten on disk is seen as changed only once this has run (the `files_pending_changed` trigger fires as it would).
/// Written to its links, which the file takes its values from (`links_file_updated`).
pub fn set_state(catalog: &Catalog, id: FileId, size: i64, mtime: i64) -> Result<()> {
    let links = catalog
        .conn
        .execute(crate::queue::REWRITTEN_LINKS, params![id.get(), size, mtime])
        .map_err(|e| Error::step(format!("set the state of file {}", id.get()), e))?;
    // A file in the catalog has links, and each of them takes the state: none means the file is not there.
    if links == 0 {
        return Err(Error::NotInCatalog { id: id.get() });
    }
    Ok(())
}

/// Sets the WAL ceiling every background batch of this process holds (D18) to `bytes`, in place of the catalog's own
/// (`batch::WAL_CEILING`); 0 sets it back. A probe's knob: a ceiling the walk never reaches measures the walk without
/// its checkpoints.
pub fn set_wal_ceiling(bytes: u64) {
    crate::batch::PROBE_CEILING.store(bytes, std::sync::atomic::Ordering::Relaxed);
}

/// A read-write connection to the catalog file at `path`, with the catalog's own settings (`apply_settings`: the busy
/// timeout, the connection pragmas, `wal_autocheckpoint = 0`) and its functions registered for `rules`: what a catalog
/// connection is. A probe opens through this and sets only what it varies, and says so.
pub fn open_raw(path: &Path, rules: PathRules) -> Result<Connection> {
    pg_dbfile::configure_sqlite();
    let mut conn =
        Connection::open(path).map_err(|e| Error::step(format!("catalog {}: opening it", path.display()), e))?;
    pg_dbfile::install_progress(&mut conn, None)?;
    apply_settings(&conn)?;
    register(&conn, rules)?;
    Ok(conn)
}

/// A read-only connection to the catalog file `file`, with a page cache of `cache` bytes, as the catalog's readers open
/// it (`core::read_only`). A probe that measures a read opens through this.
pub fn open_read_only(file: &str, rules: PathRules, cache: u64) -> Result<Connection> {
    crate::core::read_only(file, rules, cache, None)
}
