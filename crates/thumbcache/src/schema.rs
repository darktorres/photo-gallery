//! The cache file's layout and how it is opened: the schema this build makes, the judgement of a file that exists
//! (kept, started over, or moved aside as damaged), and the writer's connection to it.

use std::path::{Path, PathBuf};

use pg_dbfile::{Damage, Expected, Schema, any_rows, expect_rows};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

use crate::config::{MAX_DEFAULT_CAP_BYTES, default_cap_bytes};
use crate::error::{Error, Result};
use crate::maintenance::heal_is_due;
use pg_model::bytes::ByteUnits;
use pg_model::notice::StartOverReason;
use pg_model::versions::CACHE_VERSION;

/// `PRAGMA auto_vacuum`'s value for incremental vacuum (0 none, 1 full, 2 incremental).
const AUTO_VACUUM_INCREMENTAL: i64 = 2;

/// A new cache file's tables, at [`CACHE_VERSION`]. Read with the triggers below: every counter here is kept exact by
/// them, in the statement that changes the entries, so a counter is never a sum taken over the entries (only the heal
/// checks it, a chunk at a time).
pub(crate) const SCHEMA: &str = "
CREATE TABLE entries(
    id        INTEGER PRIMARY KEY,
    file_id   INTEGER NOT NULL,  -- catalog files.id
    height    INTEGER NOT NULL CHECK (height BETWEEN 16 AND 2048),  -- requested grid height (the image may be smaller)
    mtime     INTEGER NOT NULL,  -- Source: stale when any of the three differs from the file's
    rotation  INTEGER NOT NULL,
    content_gen INTEGER NOT NULL,  -- the catalog's files.content_gen
    format    TEXT NOT NULL,
    bytes     INTEGER NOT NULL,
    last_used INTEGER NOT NULL,  -- Unix seconds, to the hour (TOUCH_AGE)
    UNIQUE(file_id, height));
-- A height's entries in file-id order: a pass's merge with the catalog reads only its height's (`with_entries`).
CREATE INDEX entries_height ON entries(height, file_id);
-- Eviction's order within a height: least recently used first, then bytes, then id (the rowid, the index's last key).
-- Eviction reads only this index.
CREATE INDEX entries_height_lru ON entries(height, last_used, bytes);
-- The JPEG of entry `id`.
CREATE TABLE data(
    id   INTEGER PRIMARY KEY,
    jpeg BLOB NOT NULL);
-- Sum and count of all entries, kept by the triggers.
CREATE TABLE totals(
    one   INTEGER PRIMARY KEY CHECK (one = 1),
    bytes INTEGER NOT NULL,
    count INTEGER NOT NULL);
INSERT INTO totals VALUES (1, 0, 0);
-- Per height: the sum and count of its entries, kept by the triggers. A height with no entries has no row.
CREATE TABLE height_totals(
    height INTEGER PRIMARY KEY CHECK (height BETWEEN 16 AND 2048),
    bytes  INTEGER NOT NULL,
    count  INTEGER NOT NULL);
-- Per height and chunk of 65,536 ids (`id >> 16`): the sum and count of those entries, kept by the triggers. The heal
-- checks one chunk at a time against the entries (`maintenance::heal_chunk`), so it is exact while other writers run:
-- each chunk's rows are changed in the same transaction that changes its entries. A chunk with no entries has no rows.
CREATE TABLE chunk_heights(
    chunk  INTEGER NOT NULL,
    height INTEGER NOT NULL CHECK (height BETWEEN 16 AND 2048),
    bytes  INTEGER NOT NULL,
    count  INTEGER NOT NULL,
    PRIMARY KEY (chunk, height));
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
-- checked for a current entry. No row: not known, so the height is looked at whole. A row whose `walk` is set is not a
-- checkpoint: it is a walk of the volume (`thumbs::pending`) that stopped before it finished: `seq` is the change
-- number the walk started at (the checkpoint it will make, when the round completes), and `walk` is the key
-- the walk read up to (16 bytes, see `types::WalkKey`). A completed round clears `walk`; an eviction deletes the row.
CREATE TABLE checkpoints(
    height INTEGER NOT NULL CHECK (height BETWEEN 16 AND 2048),
    volume INTEGER NOT NULL,
    seq    INTEGER NOT NULL,
    walk   BLOB,
    PRIMARY KEY (height, volume));
CREATE TRIGGER entries_added AFTER INSERT ON entries BEGIN
    UPDATE totals SET bytes = bytes + new.bytes, count = count + 1;
    INSERT INTO height_totals(height, bytes, count) VALUES (new.height, new.bytes, 1)
        ON CONFLICT(height) DO UPDATE SET bytes = bytes + excluded.bytes, count = count + 1;
    INSERT INTO chunk_heights(chunk, height, bytes, count) VALUES (new.id >> 16, new.height, new.bytes, 1)
        ON CONFLICT(chunk, height) DO UPDATE SET bytes = bytes + excluded.bytes, count = count + 1;
END;
CREATE TRIGGER entries_removed AFTER DELETE ON entries BEGIN
    UPDATE totals SET bytes = bytes - old.bytes, count = count - 1;
    UPDATE height_totals SET bytes = bytes - old.bytes, count = count - 1 WHERE height = old.height;
    DELETE FROM height_totals WHERE height = old.height AND count = 0;
    UPDATE chunk_heights SET bytes = bytes - old.bytes, count = count - 1
        WHERE chunk = old.id >> 16 AND height = old.height;
    DELETE FROM chunk_heights WHERE chunk = old.id >> 16 AND height = old.height AND count = 0;
    DELETE FROM data WHERE id = old.id;
END;
-- An entry that changes its size or its height leaves its old height and chunk and joins the new ones. (Its bytes
-- change in the totals alone, since the count stays; the height and chunk moves net out when they are the same.)
CREATE TRIGGER entries_resized AFTER UPDATE OF bytes, height ON entries BEGIN
    UPDATE totals SET bytes = bytes - old.bytes + new.bytes;
    UPDATE height_totals SET bytes = bytes - old.bytes, count = count - 1 WHERE height = old.height;
    DELETE FROM height_totals WHERE height = old.height AND count = 0;
    INSERT INTO height_totals(height, bytes, count) VALUES (new.height, new.bytes, 1)
        ON CONFLICT(height) DO UPDATE SET bytes = bytes + excluded.bytes, count = count + 1;
    UPDATE chunk_heights SET bytes = bytes - old.bytes, count = count - 1
        WHERE chunk = old.id >> 16 AND height = old.height;
    DELETE FROM chunk_heights WHERE chunk = old.id >> 16 AND height = old.height AND count = 0;
    INSERT INTO chunk_heights(chunk, height, bytes, count) VALUES (new.id >> 16, new.height, new.bytes, 1)
        ON CONFLICT(chunk, height) DO UPDATE SET bytes = bytes + excluded.bytes, count = count + 1;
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

/// The writer's page cache, in bytes: a 200-thumbnail batch fits in it, so its transaction doesn't go to the file for each.
const WRITER_CACHE: u64 = 16 * u64::MIB;

/// What a file this build can't use is moved aside as, until it is deleted: `<name>.stale`, or the first free
/// `<name>.stale.<n>`.
pub(crate) const STALE_MARK: &str = ".stale";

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
    /// Not a database, one SQLite finds damaged (`NotADatabase`, `DatabaseCorrupt`), or one whose check recorded damage
    /// in its entries ([`record_damage`]): moved aside to `<name>.bad` and made anew. Nothing in it can be trusted, its
    /// cap included, and it held derived data only.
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
pub(crate) fn damage_in(e: &Error) -> Option<Why> {
    Damage::in_chain(e).map(why_damaged)
}

/// The `meta` key a damage found by the day's check (`maintenance::heal_chunk`) is recorded under, with its account. The
/// file is open when the check finds it, so it is not moved aside then: the next open reads the key ([`read_found`]) and
/// moves the file aside, as an open that finds damage does, and makes a new one.
const DAMAGE_KEY: &str = "damaged";

/// Records, in the open file's `meta`, that the check met damage `detail` (see [`DAMAGE_KEY`]). A write that fails
/// leaves nothing recorded: the check's walk is not done, so the next open runs it again and meets the damage again.
pub(crate) fn record_damage(conn: &Connection, detail: &str) -> Result<()> {
    let recorded = conn.execute("INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)", [DAMAGE_KEY, detail])?;
    Ok(expect_rows(recorded, 1, "the damage's account")?)
}

/// The cache's layout as the expectation makes it: the catalog's id is not part of the schema (only the keys of its
/// rows are compared, so any id will do here).
fn expected_layout(conn: &Connection) -> Result<()> {
    make_layout(conn, "", MAX_DEFAULT_CAP_BYTES)
}

/// The cache's schema as this build makes it, for the comparison in [`judge`]: made in memory, once per process.
static EXPECTED: Expected<Error> = Expected::new(expected_layout, SEEDS);

/// Make the cache's layout in `conn`, an empty database: its tables ([`SCHEMA`]), its application id, the cap row and the
/// catalog's id. Creating a file and making the expected schema both do this, so they can't disagree.
fn make_layout(conn: &Connection, catalog_id: &str, cap_bytes: i64) -> Result<()> {
    conn.execute_batch(SCHEMA)?;
    conn.pragma_update(None, "user_version", CACHE_VERSION)?;
    conn.pragma_update(None, "application_id", APPLICATION_ID)?;
    expect_rows(conn.execute("INSERT INTO limits VALUES (1, ?1)", [cap_bytes])?, 1, "the cap")?;
    expect_rows(conn.execute("INSERT INTO meta VALUES ('catalog_id', ?1)", [catalog_id])?, 1, "the catalog's id")?;
    let output = pg_model::versions::THUMB_OUTPUT_VERSION;
    let versioned = conn.execute("INSERT INTO meta VALUES ('thumb_output_version', ?1)", [output])?;
    expect_rows(versioned, 1, "the thumbnails' output version")?;
    Ok(())
}

/// What the file at `path` is, for a writer of catalog `catalog_id`. It reads only: a file that is not ours gets no
/// pragma and no write, so it is left as it was. A read SQLite fails as damage ([`damage`]) is [`Found::Damaged`].
fn judge(path: &Path, catalog_id: &str) -> Result<Found> {
    // A file whose check fails is not absent: it is not judged new (a new one is made in its place), so the error stands.
    if !path.try_exists()? {
        return Ok(Found::New);
    }
    let expected = EXPECTED.schema()?;
    pg_dbfile::configure_sqlite();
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
    // Damage the day's check found in the entries' pages (`record_damage`) is acted on here, at the next open: the file is
    // this build's layout and version, so its `meta` is read, and a recorded damage makes it [`Found::Damaged`] (moved
    // aside, and made anew). Read before the owner, as the owner's own damage would be found the same way.
    if shape.is_none() && version == CACHE_VERSION {
        let recorded: Option<String> =
            conn.query_row("SELECT value FROM meta WHERE key = ?1", [DAMAGE_KEY], |r| r.get(0)).optional()?;
        if let Some(detail) = recorded {
            let detail = format!("the day's check of its entries found damage: {detail}");
            return Ok(Found::Damaged { why: Why { reason: StartOverReason::Damaged, detail } });
        }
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
/// [`Event::StartedOver`](crate::Event::StartedOver) (`None`: it was kept, or it is new), whether the day's check of the
/// totals is due (the writer runs it, `write_loop`), and the shared hold on the file (`pg_dbfile::Live`), kept for as
/// long as the connection is.
pub(crate) struct OpenedWriter {
    pub(crate) conn: Connection,
    pub(crate) started_over: Option<(Why, PathBuf)>,
    pub(crate) heal_due: bool,
    pub(crate) live: pg_dbfile::Live,
}

/// One try at the file ([`open_once`]): opened, or found damaged (the reason), with nothing of it held.
enum Attempt {
    Opened(OpenedWriter),
    Damaged(Why),
}

/// The writer's connection to a cache of catalog `catalog_id`, with the cap set if one is given ([`OpenedWriter`]). A file
/// this build can't use (of another catalog or layout) is moved aside with its sidecars ([`STALE_MARK`]) and made anew,
/// keeping its cap: that needs the exclusive hold, so no other program or connection has the file open (a start over is
/// refused otherwise, and nothing is moved). The move costs the same at any size; the old file is deleted later
/// ([`ThumbCache::remove_stale`](crate::ThumbCache::remove_stale)). A file that is not a database, or one SQLite finds damaged when it is judged or
/// opened (its header and layout; the entries are not read here), or whose check recorded damage in the entries' pages
/// at an earlier open ([`record_damage`]), is moved aside to `<name>.bad` with its sidecars
/// (`pg_dbfile::move_aside`, which overwrites nothing) and made anew once; it holds derived data only. A database
/// that is not a thumbnail cache is refused and left alone, and any other failure (busy, no permission, a full disk)
/// stays an error. The lock beside the file is held while it is judged, checked and changed, so another process
/// opening it finds the result. While another process has it, `wait` is asked whether to go on waiting; an error once it
/// says no.
pub(crate) fn open_writer(
    path: &Path,
    catalog_id: &str,
    cap_bytes: Option<i64>,
    thumbs_version: i64,
    wait: &dyn Fn() -> bool,
) -> Result<OpenedWriter> {
    let _lock = pg_dbfile::Lock::take_while(path, wait)
        .map_err(|e| Error::step(format!("{}: its lock file", path.display()), e))?
        .ok_or_else(|| Error::invalid("thumbnail cache closed while it waited for another program to let go"))?;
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
        // With its sidecars, the sidecars first: a `-wal` left beside a new file would be replayed into it. Moved, not
        // deleted: deleting tens of gigabytes takes a while, and the new file needs only the name. The moved file is
        // found by its mark when it is deleted, so its path is not kept.
        drop(pg_dbfile::move_aside(path, STALE_MARK).map_err(|e| {
            Error::invalid(format!(
                "{}: made for another catalog or layout, and can't be started over while another program has it open: \
                 {e}",
                path.display()
            ))
        })?);
    }
    let (conn, heal_due) = match ready(path, catalog_id, cap_bytes.or(cap), thumbs_version, !usable) {
        Ok(ready) => ready,
        // The connection is closed (`ready` dropped it) and the exclusive hold goes with this return.
        Err(e) => return damage_in(&e).map(Attempt::Damaged).ok_or(e),
    };
    // The file is made: the exclusive hold gives way to the shared one the connection keeps.
    drop(exclusive);
    let live = hold_shared(path)?;
    // The event names the cache's own file: the old one is about to be deleted.
    let started_over = why.map(|why| (why, path.to_path_buf()));
    Ok(Attempt::Opened(OpenedWriter { conn, started_over, heal_due, live }))
}

/// The writer's connection to the judged file ([`open_file`]), and whether the day's check of its totals is due. A file
/// made here (`made`) is judged again first, and must be this build's. The file's thumbnails are marked as made by
/// `thumbs_version` ([`set_thumbs_version`]). Nothing here reads the entries: the check runs on the writer, between its
/// ops, so opening costs the same at any size.
fn ready(
    path: &Path,
    catalog_id: &str,
    cap_bytes: Option<i64>,
    thumbs_version: i64,
    made: bool,
) -> Result<(Connection, bool)> {
    let mut conn = open_file(path, catalog_id, cap_bytes)?;
    if made && !matches!(judge(path, catalog_id)?, Found::Usable) {
        return Err(Error::invalid(format!("{}: not usable even when made anew", path.display())));
    }
    let heal_due = heal_is_due(&conn)?;
    // This write's failures are judged like the open's: damage moves the file aside (`open_once`), any other failure
    // is an error. The row is there: a file judged usable has it, and a stale one was made anew above.
    if let Some(cap) = cap_bytes {
        let set = conn.execute("UPDATE limits SET cap = ?1", [cap])?;
        expect_rows(set, 1, format_args!("{}: the cap", path.display()))?;
    }
    set_thumbs_version(&mut conn, thumbs_version)?;
    Ok((conn, heal_due))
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
        any_rows(tx.execute("UPDATE checked SET evictions = evictions + 1", [])?);
        any_rows(tx.execute("DELETE FROM checkpoints", [])?);
        let set = tx.execute("INSERT OR REPLACE INTO meta(key, value) VALUES ('thumbs_version', ?1)", [current])?;
        expect_rows(set, 1, "the thumbnailer's version")?;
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
    pg_dbfile::configure_sqlite();
    let mut conn = Connection::open(path)?;
    pg_dbfile::install_progress(&mut conn, None)?;
    // Every connection to the cache waits this long for another's lock (`pg_dbfile::BUSY_TIMEOUT`): the writer's
    // transactions and the readers' pass wait for each other, rather than failing at once.
    conn.busy_timeout(pg_dbfile::BUSY_TIMEOUT)?;
    // auto_vacuum must be set before the first table exists. Setting it writes page 1 even when the file already has
    // it, so it is set only when it differs: a cache judged usable has it, and its open must write nothing before the
    // judgement's damage is settled (a file found damaged is moved aside as it was).
    let auto_vacuum: i64 = conn.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?;
    if auto_vacuum != 2 {
        conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;")?;
    }
    conn.execute_batch(CONNECTION_PRAGMAS)?;
    pg_dbfile::set_cache_size(&conn, WRITER_CACHE)?;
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
