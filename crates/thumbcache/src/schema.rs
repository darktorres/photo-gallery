//! The cache file's layout and how it is opened: the schema this build makes, the judgement of a file that exists
//! (kept, started over, or moved aside as damaged), and the writer's connection to it.

use std::path::{Path, PathBuf};

use pg_dbfile::{Damage, Expected, Schema};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

use crate::config::{MAX_DEFAULT_CAP_BYTES, default_cap_bytes};
use crate::error::{Error, Result};
use crate::maintenance::{Drift, heal_if_due};
use pg_model::notice::StartOverReason;
use pg_model::versions::CACHE_VERSION;

/// `PRAGMA auto_vacuum`'s value for incremental vacuum (0 none, 1 full, 2 incremental).
const AUTO_VACUUM_INCREMENTAL: i64 = 2;

/// A new cache file's tables, at [`CACHE_VERSION`].
const SCHEMA: &str = "
CREATE TABLE entries(
    id        INTEGER PRIMARY KEY,
    file_id   INTEGER NOT NULL,  -- catalog files.id
    height    INTEGER NOT NULL CHECK (height BETWEEN 16 AND 2048),  -- requested grid height (the image may be smaller)
    mtime     INTEGER NOT NULL,  -- Source: stale when either differs from the file's
    rotation  INTEGER NOT NULL,
    format    TEXT NOT NULL,
    bytes     INTEGER NOT NULL,
    last_used INTEGER NOT NULL,  -- Unix seconds, to the hour (TOUCH_AGE)
    UNIQUE(file_id, height));
-- Eviction reads only this index.
CREATE INDEX entries_lru ON entries(last_used, height, bytes);
-- The JPEG of entry `id`.
CREATE TABLE data(
    id   INTEGER PRIMARY KEY,
    jpeg BLOB NOT NULL);
-- Sum and count of entries, kept by the triggers in the statements that change them.
CREATE TABLE totals(
    one   INTEGER PRIMARY KEY CHECK (one = 1),
    bytes INTEGER NOT NULL,
    count INTEGER NOT NULL);
INSERT INTO totals VALUES (1, 0, 0);
-- The size limit, in bytes, for every process that writes the file (the row is made with the file).
CREATE TABLE limits(
    one INTEGER PRIMARY KEY CHECK (one = 1),
    cap INTEGER NOT NULL);
-- About the cache: `catalog_id`, the catalog's (its meta.catalog_id) whose file ids the entries use.
CREATE TABLE meta(
    key   TEXT PRIMARY KEY,
    value ANY NOT NULL);
-- Per height: how many times entries of that height were evicted (a pass that read its work before an eviction doesn't
-- store its watermark).
CREATE TABLE checked(
    height    INTEGER PRIMARY KEY CHECK (height BETWEEN 16 AND 2048),
    evictions INTEGER NOT NULL);
-- Per height and catalog volume: the catalog's change number (files.seq) up to which every file of that volume was
-- checked for a current entry. No row: not known, so the height is looked at whole.
CREATE TABLE checkpoints(
    height INTEGER NOT NULL CHECK (height BETWEEN 16 AND 2048),
    volume INTEGER NOT NULL,
    seq    INTEGER NOT NULL,
    PRIMARY KEY (height, volume));
CREATE TRIGGER entries_added AFTER INSERT ON entries BEGIN
    UPDATE totals SET bytes = bytes + new.bytes, count = count + 1;
END;
CREATE TRIGGER entries_removed AFTER DELETE ON entries BEGIN
    UPDATE totals SET bytes = bytes - old.bytes, count = count - 1;
    DELETE FROM data WHERE id = old.id;
END;
CREATE TRIGGER entries_resized AFTER UPDATE OF bytes ON entries BEGIN
    UPDATE totals SET bytes = bytes - old.bytes + new.bytes;
END;";

/// The `application_id` header field of a cache file (`PGTC`), set when the file is made: with [`SEEDS`] and the schema,
/// what tells a cache from another SQLite file.
pub(crate) const APPLICATION_ID: i64 = 0x5047_5443;

/// The rows that creation seeds and that a cache must have the keys of: `limits` and `totals`. Their values are not
/// compared: the cap is the user's. Not `meta`: the cache writes more keys there while it runs (`healed`), and its
/// `catalog_id` is checked by value on its own.
const SEEDS: &[(&str, &str)] = &[("limits", "one"), ("totals", "one")];

/// Settings for every connection to a cache file. Recursive triggers make a REPLACE fire the delete trigger
/// (this code never replaces entries; anything else writing the file might).
pub(crate) const CONNECTION_PRAGMAS: &str =
    "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA recursive_triggers = ON;";

/// Why a file is started over, inside the cache: the reason, and the technical account of it ([`Event::StartedOver`](crate::Event::StartedOver)).
pub(crate) struct Why {
    pub(crate) reason: StartOverReason,
    pub(crate) detail: String,
}

/// What a cache file is, for a writer of catalog `catalog_id`, before anything is written to it.
enum Found {
    /// This build's cache, of this catalog: kept.
    Usable,
    /// No file, or an empty one: made.
    New,
    /// A cache this build can't use (of another catalog, another layout, or an earlier build's): started over, with
    /// the reason and the cap it had.
    Stale { why: Why, cap: Option<i64> },
    /// Not a database, or one SQLite finds damaged (`NotADatabase`, `DatabaseCorrupt`): moved aside to
    /// `<name>.bad` and made anew. Nothing in it can be trusted, its cap included, and it held derived data only.
    Damaged { why: Why },
    /// A database that is not a thumbnail cache: refused, and left as it is.
    Foreign { why: String },
    /// A cache a later build made (a later layout, or later thumbnail pixels): refused, and left as it is, as a foreign
    /// file is. This build's own cache is not changed by it.
    Newer { why: String },
}

/// Why a damaged file is started over (`pg_dbfile::Damage`): the reason, and its account.
fn why_damaged(damage: Damage) -> Why {
    let reason = match damage {
        Damage::NotADatabase => StartOverReason::NotADatabase,
        Damage::Corrupt(_) => StartOverReason::Damaged,
    };
    Why { reason, detail: damage.to_string() }
}

/// Why `e` says the file is damaged (`Damage::of`); any other failure stays an error.
fn damage(e: &rusqlite::Error) -> Option<Why> {
    Damage::of(e).map(why_damaged)
}

/// [`damage`] for the first SQLite error in `e`'s chain.
fn damage_in(e: &Error) -> Option<Why> {
    Damage::in_chain(e).map(why_damaged)
}

/// The cache's layout as the expectation makes it: the catalog's id is not part of the schema (only the keys of its
/// rows are compared, so any id will do here).
fn expected_layout(conn: &Connection) -> rusqlite::Result<()> {
    make_layout(conn, "", MAX_DEFAULT_CAP_BYTES)
}

/// The cache's schema as this build makes it, for the comparison in [`judge`]: made in memory, once per process.
static EXPECTED: Expected = Expected::new(expected_layout, SEEDS);

fn expected() -> Result<&'static Schema> {
    Ok(EXPECTED.schema()?)
}

/// Make the cache's layout in `conn`, an empty database: its tables ([`SCHEMA`]), its application id, the cap row and the
/// catalog's id. Creating a file and making the expected schema both do this, so they can't disagree.
fn make_layout(conn: &Connection, catalog_id: &str, cap_bytes: i64) -> rusqlite::Result<()> {
    conn.execute_batch(SCHEMA)?;
    conn.pragma_update(None, "user_version", CACHE_VERSION)?;
    conn.pragma_update(None, "application_id", APPLICATION_ID)?;
    conn.execute("INSERT INTO limits VALUES (1, ?1)", [cap_bytes])?;
    conn.execute("INSERT INTO meta VALUES ('catalog_id', ?1)", [catalog_id])?;
    conn.execute("INSERT INTO meta VALUES ('thumb_output_version', ?1)", [pg_model::versions::THUMB_OUTPUT_VERSION])?;
    Ok(())
}

/// What the file at `path` is, for a writer of catalog `catalog_id`. It reads only: a file that is not ours gets no
/// pragma and no write, so it is left as it was. A read SQLite fails as damage ([`damage`]) is [`Found::Damaged`].
fn judge(path: &Path, catalog_id: &str) -> Result<Found> {
    // A file whose check fails is not absent: it is not judged new (a new one is made in its place), so the error stands.
    if !path.try_exists()? {
        return Ok(Found::New);
    }
    let expected = expected()?;
    let mut conn = Connection::open(path)?;
    pg_dbfile::install_progress(&mut conn, None)?;
    match read_found(&conn, catalog_id, expected) {
        Ok(found) => Ok(found),
        Err(e) => match damage(&e) {
            Some(why) => Ok(Found::Damaged { why }),
            None => Err(e.into()),
        },
    }
}

/// The account of a file of another layout version than this build's (`CACHE_VERSION`).
fn layout_version_text(version: i64) -> String {
    format!("layout version {version}, this build's is {CACHE_VERSION}")
}

/// The account of a file whose thumbnail pixels are of another output version than this build's, or of none recorded.
fn output_version_text(output: Option<i64>) -> String {
    match output {
        Some(output) => {
            format!("thumbnail output version {output}, this build's is {}", pg_model::versions::THUMB_OUTPUT_VERSION)
        }
        None => "no thumbnail output version (made before it was recorded)".to_string(),
    }
}

/// [`judge`]'s reads, on the file's connection `conn`: its schema compared with this build's (`expected`), its header
/// fields and its owner.
fn read_found(conn: &Connection, catalog_id: &str, expected: &Schema) -> rusqlite::Result<Found> {
    // Whose the file is, and its shape, by the shared judgement: only the cache's own application id makes a file ours. A
    // database with another id, or none (an earlier build's cache set none), is another program's: refused, and left alone.
    let shape = match pg_dbfile::judge_conn(conn, SEEDS, expected, APPLICATION_ID)? {
        pg_dbfile::Found::New => return Ok(Found::New),
        found @ pg_dbfile::Found::Foreign { .. } => return Ok(Found::Foreign { why: found.to_string() }),
        pg_dbfile::Found::Usable => None,
        pg_dbfile::Found::Differs(difference) => Some(difference),
    };
    let schema = Schema::read(conn, SEEDS)?;
    // The cap a stale file had: none when an earlier layout's `limits` has no `cap` column (or no table, or no row).
    // Any other failure to read it (busy, no permission, damage) is an error, so the cap is never replaced by the
    // default because of one.
    let has_cap: i64 =
        conn.query_row("SELECT count(*) FROM pragma_table_info('limits') WHERE name = 'cap'", [], |r| r.get(0))?;
    let cap = if has_cap == 0 {
        None
    } else {
        conn.query_row("SELECT cap FROM limits", [], |r| r.get::<_, i64>(0)).optional()?
    };
    let version = pg_dbfile::user_version(conn)?;
    // A later build's cache is refused and left alone, whichever of its versions is later (plan D9).
    if version > CACHE_VERSION {
        return Ok(Found::Newer { why: layout_version_text(version) });
    }
    // The thumbnail pixels' version: none in an earlier layout (its `meta` may be missing too, read only when there).
    let output: Option<i64> = if schema.has_table("meta") {
        conn.query_row("SELECT value FROM meta WHERE key = 'thumb_output_version'", [], |r| r.get(0)).optional()?
    } else {
        None
    };
    if let Some(output) = output.filter(|&output| output > pg_model::versions::THUMB_OUTPUT_VERSION) {
        return Ok(Found::Newer { why: output_version_text(Some(output)) });
    }
    let auto_vacuum: i64 = conn.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?;
    // The owner is read last: an earlier layout may have no `meta` table at all.
    let other_build = |detail: String| Some(Why { reason: StartOverReason::OtherBuild, detail });
    let difference = if version != CACHE_VERSION {
        other_build(layout_version_text(version))
    } else if let Some(difference) = shape {
        other_build(difference.to_string())
    } else if auto_vacuum != AUTO_VACUUM_INCREMENTAL {
        other_build("auto_vacuum is not incremental, so its free pages can't be given back".to_string())
    } else if output != Some(pg_model::versions::THUMB_OUTPUT_VERSION) {
        // A missing or earlier output version starts over: the pixels were made by another build.
        other_build(output_version_text(output))
    } else {
        let owner: Option<String> =
            conn.query_row("SELECT value FROM meta WHERE key = 'catalog_id'", [], |r| r.get(0)).optional()?;
        (owner.as_deref() != Some(catalog_id))
            .then(|| Why { reason: StartOverReason::OtherCatalog, detail: "made for another catalog".to_string() })
    };
    Ok(match difference {
        None => Found::Usable,
        Some(why) => Found::Stale { why, cap },
    })
}

/// What [`open_writer`] gives the cache: the writer's connection, why the file was started over and the path of
/// [`Event::StartedOver`](crate::Event::StartedOver) (`None`: it was kept, or it is new), what the day's check of the totals fixed
/// (`heal_if_due`), and the shared hold on the file (`pg_dbfile::Live`), kept for as long as the connection is.
pub(crate) struct OpenedWriter {
    pub(crate) conn: Connection,
    pub(crate) started_over: Option<(Why, PathBuf)>,
    pub(crate) drift: Option<Drift>,
    pub(crate) live: pg_dbfile::Live,
}

/// One try at the file ([`open_once`]): opened, or found damaged (the reason), with nothing of it held.
enum Attempt {
    Opened(OpenedWriter),
    Damaged(Why),
}

/// The writer's connection to a cache of catalog `catalog_id`, with the cap set if one is given ([`OpenedWriter`]). A file
/// this build can't use (of another catalog or layout) is deleted with its sidecars and made anew, keeping its cap:
/// that needs the exclusive hold, so no other program or connection has the file open (a start over is refused
/// otherwise, and nothing is deleted). A file that is not a database, or one SQLite finds damaged when it is judged,
/// opened or has its totals checked (`heal_if_due`), is moved aside to `<name>.bad` with its sidecars
/// (`pg_dbfile::move_aside`, which overwrites nothing) and made anew once; it holds derived data only. A database
/// that is not a thumbnail cache is refused and left alone, and any other failure (busy, no permission, a full disk)
/// stays an error. The lock beside the file is held while it is judged, checked and changed, so another process
/// opening it finds the result.
pub(crate) fn open_writer(
    path: &Path,
    catalog_id: &str,
    cap_bytes: Option<i64>,
    thumbs_version: i64,
) -> Result<OpenedWriter> {
    let _lock = pg_dbfile::Lock::take(path)
        .map_err(|e| Error::step(format!("{}: its lock file", path.display()), e))?
        .ok_or_else(|| Error::invalid(format!("{}: another process is changing it", path.display())))?;
    let why = match open_once(path, catalog_id, cap_bytes, thumbs_version)? {
        Attempt::Opened(writing) => return Ok(writing),
        Attempt::Damaged(why) => why,
    };
    let kept = move_damaged(path, &why.detail)?;
    match open_once(path, catalog_id, cap_bytes, thumbs_version)? {
        Attempt::Opened(mut writing) => {
            let detail = format!("{}; the old file is kept as {}", why.detail, kept.display());
            writing.started_over = Some((Why { reason: why.reason, detail }, kept));
            Ok(writing)
        }
        Attempt::Damaged(again) => Err(Error::invalid(format!(
            "{}: {}, even when made anew, so the cache can't be opened",
            path.display(),
            again.detail
        ))),
    }
}

/// One try of [`open_writer`], under its lock: the file judged, started over if this build can't use it, opened, and
/// its totals checked. Damage found on the way is [`Attempt::Damaged`], with every connection to the file closed and
/// every hold on it let go, so the file can be moved aside.
fn open_once(path: &Path, catalog_id: &str, cap_bytes: Option<i64>, thumbs_version: i64) -> Result<Attempt> {
    let (usable, why, cap) = match judge(path, catalog_id)? {
        Found::Usable => (true, None, None),
        Found::New => (false, None, None),
        Found::Stale { why, cap } => (false, Some(why), cap),
        Found::Damaged { why } => return Ok(Attempt::Damaged(why)),
        Found::Foreign { why } => {
            return Err(Error::invalid(format!("{}: {why}, so it is left alone", path.display())));
        }
        Found::Newer { why } => {
            return Err(Error::invalid(format!(
                "{}: {why}, made by a later build, so it is left alone",
                path.display()
            )));
        }
    };
    // Taken before anything is removed, and kept until the new file is made: the exclusive hold says nothing else has
    // the file open. Without it, the file is not touched.
    let exclusive = if why.is_some() {
        let held = pg_dbfile::Live::exclusive(path)
            .map_err(|e| Error::step(format!("{}: its open marker", path.display()), e))?
            .ok_or_else(|| {
                Error::invalid(format!(
                    "{}: made for another catalog or layout, and can't be started over while another program has it \
                     open",
                    path.display()
                ))
            })?;
        Some(held)
    } else {
        None
    };
    if why.is_some() {
        // With its sidecars, the sidecars first: a `-wal` left beside a new file would be replayed into it.
        pg_dbfile::remove_database(path).map_err(|e| {
            Error::invalid(format!(
                "{}: made for another catalog or layout, and can't be started over while another program has it open: \
                 {e}",
                path.display()
            ))
        })?;
    }
    let (conn, drift) = match ready(path, catalog_id, cap_bytes.or(cap), thumbs_version, !usable) {
        Ok(ready) => ready,
        // The connection is closed (`ready` dropped it) and the exclusive hold goes with this return.
        Err(e) => return damage_in(&e).map(Attempt::Damaged).ok_or(e),
    };
    // The file is made: the exclusive hold gives way to the shared one the connection keeps.
    drop(exclusive);
    let live = hold_shared(path)?;
    let started_over = why.map(|why| (why, path.to_path_buf()));
    Ok(Attempt::Opened(OpenedWriter { conn, started_over, drift, live }))
}

/// The writer's connection to the judged file ([`open_file`]), and what the day's check of its totals fixed. A file
/// made here (`made`) is judged again first, and must be this build's. The file's thumbnails are marked as made by
/// `thumbs_version` ([`set_thumbs_version`]).
fn ready(
    path: &Path,
    catalog_id: &str,
    cap_bytes: Option<i64>,
    thumbs_version: i64,
    made: bool,
) -> Result<(Connection, Option<Drift>)> {
    let mut conn = open_file(path, catalog_id, cap_bytes)?;
    if made && !matches!(judge(path, catalog_id)?, Found::Usable) {
        return Err(Error::invalid(format!("{}: not usable even when made anew", path.display())));
    }
    let drift = heal_if_due(&mut conn)?;
    // After the day's check, not in `open_file`: a write before it would commit to a damaged file, which would then be
    // moved aside changed. This write's failures are judged like the check's: damage moves the file aside
    // (`open_once`), any other failure is an error. The row is there: a file judged usable has it, and a stale one was
    // made anew above.
    if let Some(cap) = cap_bytes {
        conn.execute("UPDATE limits SET cap = ?1", [cap])?;
    }
    set_thumbs_version(&mut conn, thumbs_version)?;
    Ok((conn, drift))
}

/// Make the passes' checkpoints this build's: when the file's `meta.thumbs_version` is another (a thumbnailer that may
/// make what the old one failed on, `pg_model::versions::THUMBS_VERSION`), every height forgets how far it was checked, as an
/// eviction makes it, so the next pass at each looks at every file again: the files that panicked are behind the
/// checkpoint. The catalog's failure ledger has a mark of its own (`pg_catalog::Versions::thumbs`); each is set once,
/// whatever order and whichever process opens them. In one write transaction.
fn set_thumbs_version(conn: &mut Connection, current: i64) -> Result<()> {
    let stored = |c: &Connection| -> Result<Option<i64>> {
        Ok(c.query_row("SELECT value FROM meta WHERE key = 'thumbs_version'", [], |r| r.get(0)).optional()?)
    };
    if stored(conn)? == Some(current) {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if stored(&tx)? != Some(current) {
        tx.execute("UPDATE checked SET evictions = evictions + 1", [])?;
        tx.execute("DELETE FROM checkpoints", [])?;
        tx.execute("INSERT OR REPLACE INTO meta(key, value) VALUES ('thumbs_version', ?1)", [current])?;
    }
    tx.commit()?;
    Ok(())
}

/// Move the damaged cache at `path` aside, with its sidecars, to `<name>.bad` (or `.bad.1`, and so on): its new path.
/// Only with the exclusive hold, so no other program or connection has it open; refused otherwise, with nothing moved.
fn move_damaged(path: &Path, why: &str) -> Result<PathBuf> {
    let _exclusive = pg_dbfile::Live::exclusive(path)
        .map_err(|e| Error::step(format!("{}: its open marker", path.display()), e))?
        .ok_or_else(|| {
            Error::invalid(format!(
                "{}: {why}, and can't be moved aside while another program has it open",
                path.display()
            ))
        })?;
    let moved = pg_dbfile::move_aside(path, ".bad")
        .map_err(|e| Error::step(format!("{}: {why}, and can't be moved aside", path.display()), e))?;
    tracing::warn!(why, "thumbcache.moved_aside");
    Ok(moved)
}

/// The shared hold a cache keeps while it is open (`pg_dbfile::Live`): it waits for a start over in progress to finish.
pub(crate) fn hold_shared(path: &Path) -> Result<pg_dbfile::Live> {
    pg_dbfile::Live::shared(path)
        .map_err(|e| Error::step(format!("{}: its open marker", path.display()), e))?
        .ok_or_else(|| Error::invalid(format!("{}: another process is starting it over", path.display())))
}

/// A connection to the cache file, made with its layout if it is new (for catalog `catalog_id`), and the cap set if one
/// is given and the file has the table for it. The file was judged by [`judge`] first, so only a new one is made here.
fn open_file(path: &Path, catalog_id: &str, cap_bytes: Option<i64>) -> Result<Connection> {
    let mut conn = Connection::open(path)?;
    pg_dbfile::install_progress(&mut conn, None)?;
    // Every connection to the cache waits this long for another's lock (`pg_dbfile::BUSY_TIMEOUT`): the writer's
    // transactions and the readers' pass wait for each other, rather than failing at once.
    conn.busy_timeout(pg_dbfile::BUSY_TIMEOUT)?;
    // auto_vacuum must be set before the first table exists. Setting it writes page 1 even when the file already has
    // it, so it is set only when it differs: a cache judged usable has it, and its open must write nothing before the
    // day's check (which may find the file damaged and move it aside as it was).
    let auto_vacuum: i64 = conn.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?;
    if auto_vacuum != 2 {
        conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;")?;
    }
    conn.execute_batch(CONNECTION_PRAGMAS)?;
    // The writer's pages: a 200-thumbnail batch fits in them, so its transaction doesn't go to the file for each.
    conn.execute_batch("PRAGMA cache_size = -16384;")?;
    let empty = |c: &Connection| -> Result<bool> { Ok(Schema::read(c, &[])?.is_empty()) };
    if empty(&conn)? {
        // The setting takes effect only in a file SQLite has not written: an empty file that was written (a
        // user_version) needs a VACUUM to take it.
        let auto_vacuum: i64 = conn.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?;
        if auto_vacuum != 2 {
            conn.execute_batch("VACUUM;")?;
        }
        // Another process may be creating it too: decide inside the write lock.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if empty(&tx)? {
            let dir = path.parent().unwrap_or(path);
            make_layout(&tx, catalog_id, cap_bytes.unwrap_or_else(|| default_cap_bytes(dir)))?;
        }
        tx.commit()?;
    }
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::judge;
    use std::path::Path;

    // A file whose check fails is not absent: judging it is an error, not a new cache made in its place.
    #[test]
    fn a_file_that_cannot_be_checked_is_not_judged_new() {
        // A NUL is a name the OS refuses: its check fails (not NotFound), so the file is not absent.
        assert!(judge(Path::new("cache\0file"), "catalog").is_err());
    }
}
