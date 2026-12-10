//! The table of set-aside objects (`deferred_ddl`) on a connection: which of them the file lacks (owed, so not drift),
//! the gates of the reads that need one, their builds, and whether a library folder's walk continues a first import
//! (which keeps them set aside). A leaf below `core` and `schema`: the schema check reads what is owed, and `open`'s
//! `prepare` makes a crashed walk's, before there is a `Catalog`. The walk's methods that set the indexes aside and make
//! them again are `deferred`'s (the design is in its docs).
//!
//! **The WAL (D18).** A build is one statement, so its index goes into the WAL whole: at 100M files that is past the
//! 512 MiB ceiling, by one index at most (user decision, 2026-12-09). A TRUNCATE checkpoint follows each build, so the
//! overshoot lasts one build.
//!
//! **A stop.** A walk's builds stop when the walk is stopped (the app closing, a preemption: [`build`]'s `stop`), the
//! one running as well: its `CREATE INDEX` is interrupted, its transaction rolls back, and its row stays owed. A build of
//! 100M rows outlasts the app's close; cut off by the process's end it would be lost all the same, and hold the close
//! meanwhile (FAST_FIRST_IMPORT_PLAN row R6).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use pg_model::location::Location;
use pg_model::rules::PathRules;
use rusqlite::{Connection, OptionalExtension, params};

use crate::convert::identity_to_sql;
use crate::error::{Error, Result};
use crate::transaction::{checkpoint_truncate_by, write_transaction};
use crate::types::{SCAN_LEASE_SECS, stored_location, under_params};

/// The indexes a first import sets aside: written in near-random order per new row, and read by no statement of the walk
/// (each reader is gated, [`gate`]). Measured at 1M files (FAST_FIRST_IMPORT_PLAN, Results): each of these two saved the
/// walk about 2.4 s for a 0.8 s build; `files_seq` saved 0.3 s for a 0.4 s build and `links_name` none for 0.8 s, so those
/// stay live (step N). The gates name what each read needs, whatever is set aside: a row an older set left is still made
/// again from its statement.
pub(crate) const DEFERRABLE: &[&str] = &["files_to_import", "files_present_order"];

/// What the import's list reads (`cursors::import_cursor`): the pending files by volume and place.
pub(crate) const IMPORT_NEEDS: &[&str] = &["files_to_import"];
/// What the pairing's work list reads (`work::PRESENT`, `work::PRESENT_PENDING`).
pub(crate) const PAIRING_NEEDS: &[&str] = &["files_present_order", "files_to_import"];
/// What the placeholders' and thumbnails' walks read: the present files in place order, and the changes since a mark.
pub(crate) const WALKS_NEED: &[&str] = &["files_present_order", "files_seq"];

/// How often a build that runs looks at its stop: the longest a stop waits for the build to be interrupted, against a
/// build of minutes.
const STOP_POLL: Duration = Duration::from_millis(20);

/// Whether `conn`'s catalog has the table of set-aside objects (a catalog of an earlier version, judged before its
/// migration, does not).
fn has_table(conn: &Connection) -> Result<bool> {
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM main.sqlite_schema WHERE type = 'table' AND name = 'deferred_ddl')",
        )?
        .query_row([], |r| r.get(0))?)
}

/// The objects set aside that the file lacks, each by its kind and name: owed, so not drift (`schema::mismatch`).
pub(crate) fn missing(conn: &Connection) -> Result<Vec<(String, String)>> {
    if !has_table(conn)? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare_cached(
        "SELECT kind, name FROM deferred_ddl
         WHERE NOT EXISTS (SELECT 1 FROM main.sqlite_schema s WHERE s.name = deferred_ddl.name) ORDER BY name",
    )?;
    Ok(stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
}

/// Checks that none of the indexes `needs` names is set aside: [`Error::IndexesSetAside`] names those that are. The reads
/// that need one call it before they read, so their pass is skipped for the run rather than failed or left scanning.
pub(crate) fn gate(conn: &Connection, needs: &[&str]) -> Result<()> {
    let owed: Vec<String> =
        missing(conn)?.into_iter().map(|(_, name)| name).filter(|n| needs.contains(&n.as_str())).collect();
    if owed.is_empty() { Ok(()) } else { Err(Error::IndexesSetAside { names: owed }) }
}

/// The indexes `prepare` finds owed: those set aside by walks whose lease is gone (a crash, or a walk stopped before its
/// builds, R6). A live walk's are its own to make.
pub(crate) fn orphaned(conn: &Connection) -> Result<Vec<String>> {
    if !has_table(conn)? {
        return Ok(Vec::new());
    }
    owed(conn, None)
}

/// Makes the [`orphaned`] indexes, until `stop` says to stop ([`build`]). The names made.
pub(crate) fn build_orphaned(conn: &Connection, stop: &(dyn Fn() -> bool + Sync)) -> Result<Vec<String>> {
    if !has_table(conn)? {
        return Ok(Vec::new());
    }
    build(conn, None, stop)
}

/// Takes the [`orphaned`] indexes over for the walk `scan`, on `conn` (the walk's transaction): their rows name it from
/// here, so its end makes them, and no other builder does meanwhile. A walk that continues a first import does this as
/// it begins ([`first_walk_continues`]): the stopped walk's indexes stay set aside for the rest of the import, not made
/// at the start only to be dropped again. The names taken over.
pub(crate) fn adopt_orphaned(conn: &Connection, scan: i64) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(
        "UPDATE deferred_ddl SET scan = ?1
         WHERE NOT EXISTS (SELECT 1 FROM scan_leases l WHERE l.id = deferred_ddl.scan AND l.heartbeat >= unixepoch() - ?2)
         RETURNING name",
    )?;
    let mut names: Vec<String> =
        stmt.query_map(params![scan, SCAN_LEASE_SECS], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    names.sort();
    Ok(names)
}

/// The set-aside indexes of the walk `scan` (`Some`), or of every walk whose lease is gone (`None`: none in `scan_leases`
/// with a heartbeat within [`SCAN_LEASE_SECS`], the lease's own expiry), by name.
fn owed(conn: &Connection, scan: Option<i64>) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT d.name FROM deferred_ddl d
         WHERE ?1 IS NULL AND NOT EXISTS (SELECT 1 FROM scan_leases l
                                          WHERE l.id = d.scan AND l.heartbeat >= unixepoch() - ?2)
            OR d.scan = ?1
         ORDER BY d.name",
    )?;
    Ok(stmt.query_map(params![scan, SCAN_LEASE_SECS], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
}

/// Makes the [`owed`] indexes of `scan`, one per transaction: the row read again in it, the index made when the file lacks
/// it, the row deleted. A TRUNCATE checkpoint follows each build (the WAL held the whole index, past the ceiling: the
/// module's docs); a busy one is said and left to the next checkpoint. Each build is the span `scan.index`, with its name
/// and its time.
///
/// `stop` is asked before each build and, while one runs, every [`STOP_POLL`]: a stop interrupts the running build (its
/// transaction rolls back, and its row stays owed) and makes no other. The names made, those before a stop included.
pub(crate) fn build(conn: &Connection, scan: Option<i64>, stop: &(dyn Fn() -> bool + Sync)) -> Result<Vec<String>> {
    let names = owed(conn, scan)?;
    if names.is_empty() || stop() {
        return Ok(Vec::new());
    }
    // The builds' sorts run on [`BUILD_THREADS`] helper threads of SQLite's (`PRAGMA threads`), and the connection is set
    // back to what it had however the builds end.
    let before: i64 = conn.query_row("PRAGMA threads", [], |r| r.get(0))?;
    conn.pragma_update(None, "threads", BUILD_THREADS)?;
    let built = build_each(conn, names, stop);
    let restored = conn.pragma_update(None, "threads", before);
    let built = built?;
    restored?;
    Ok(built)
}

/// The helper threads an index build's sort may use (`PRAGMA threads`): a build sorts every row of its table, which on a
/// large catalog runs as sorted runs merged at the end, and the runs are sorted and merged on these threads beside the
/// connection's own. A fixed count chosen for speed; each thread's buffer is the connection's cache size at most.
const BUILD_THREADS: i64 = 4;

/// [`build`]'s loop: each of `names` made in a transaction of its own, then the WAL emptied, until a stop.
fn build_each(conn: &Connection, names: Vec<String>, stop: &(dyn Fn() -> bool + Sync)) -> Result<Vec<String>> {
    let mut built = Vec::new();
    for name in names {
        if stop() {
            break;
        }
        let span = pg_span::pg_span!(
            tracing::Level::INFO,
            "scan.index",
            index = %name,
            ms = tracing::field::Empty,
            stopped = tracing::field::Empty
        );
        let _entered = span.enter();
        let began = Instant::now();
        let tx = write_transaction(conn)?;
        let sql: Option<String> =
            tx.query_row("SELECT sql FROM deferred_ddl WHERE name = ?1", [&name], |r| r.get(0)).optional()?;
        let Some(sql) = sql else { continue };
        let present: bool =
            tx.query_row("SELECT EXISTS (SELECT 1 FROM main.sqlite_schema WHERE name = ?1)", [&name], |r| r.get(0))?;
        if !present {
            let _statement = pg_span::in_statement("scan.index");
            match run_until_stopped(&tx, &sql, stop) {
                // Interrupted by the stop: the transaction (dropped here) rolls back, and the row stays owed.
                Err(Error::Interrupted) if stop() => {
                    span.record("stopped", true);
                    tracing::info!(index = %name, "an index build was stopped with its walk; it stays owed");
                    break;
                }
                ran => ran?,
            }
        }
        tx.execute("DELETE FROM deferred_ddl WHERE name = ?1", [&name])?;
        tx.commit()?;
        span.record("ms", u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX));
        if let Err(error) = checkpoint_truncate_by(conn, "scan.index") {
            tracing::info!(index = %name, error = %error, "the WAL after an index build was not emptied; the next checkpoint merges it");
        }
        built.push(name);
    }
    Ok(built)
}

/// Runs `sql` (one build's statement) on `conn`, interrupted (`sqlite3_interrupt`, [`Error::Interrupted`]) once `stop`
/// says to stop while it runs. A watcher thread asks `stop` every [`STOP_POLL`] until the statement ends, and is joined
/// before this returns, so its interrupt can reach no later statement: one that comes after the statement ended finds
/// none running, and SQLite clears it as the next one starts. The connection's own progress handler (its cancel flag,
/// the statement ticks) is left as it is.
fn run_until_stopped(conn: &Connection, sql: &str, stop: &(dyn Fn() -> bool + Sync)) -> Result<()> {
    let interrupt = conn.get_interrupt_handle();
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let watcher = scope.spawn(|| {
            while !done.load(Ordering::SeqCst) {
                if stop() {
                    interrupt.interrupt();
                    return;
                }
                std::thread::park_timeout(STOP_POLL);
            }
        });
        let ran = conn.execute_batch(sql);
        done.store(true, Ordering::SeqCst);
        watcher.thread().unpark();
        // A watcher that panicked (its `stop` did) interrupted nothing more: the statement's own result stands.
        let _ = watcher.join();
        ran.map_err(Error::from)
    })
}

/// Whether the walk of `root` that begins now continues a first import: the first import's speedups that stay exact on
/// the rows an earlier walk of it left (FAST_FIRST_IMPORT_PLAN row R1, decision D7) are kept on it. It holds when
///
/// 1. `root` is a library folder, and no walk of it has completed (a complete walk stamps its `scans` rows finished,
///    `Catalog::finish_scan`; a stopped or crashed one leaves its row open, and its scan request with it);
/// 2. every link the catalog holds is in `root` or below it (no other library folder has rows yet): the folders outside
///    its key range, in key order, are each asked for a link (`links_fm`) up to the first that has one;
/// 3. every file the catalog holds is on `root`'s volume (the least and the greatest volume of `files_identity`).
///
/// On an empty catalog it holds trivially. What it keeps, and why each stays exact on the rows a stopped walk wrote:
///
/// - **The set-aside indexes** (V2, `ScanLease::set_aside_indexes`): the gates hold whatever rows there are, so this is
///   the cost rule (D2) widened by D7, and the stopped walk's owed indexes are taken over ([`adopt_orphaned`]) rather
///   than made and dropped again. Under (2) and (3) every gated read is of `root`'s own files, which wait for the
///   import's end as they did while its first walk ran.
/// - **Not kept: the reads by identity skipped (L) and the relist's probe skipped (R2).** The `None` prior they answer
///   never overwrites a row, which is exact only when every row is the walk's own or newer than its listing (an empty
///   catalog): here a stopped walk's row of a file changed or moved while the app was closed would keep its old values
///   until the next walk. Both stay keyed to a catalog with no files (`ScanLease::began_empty`).
/// - **Settled writes (step 3)**: exact only per row, for a new row in a folder that held no link when the walk began (its
///   folder row is new: the replacement tier and tier 1 look for candidates at the row's own folder and name), on
///   `root`'s volume (tier 2's candidates are on a volume the walk saw none of: by (3) the old rows are all on `root`'s,
///   which a row there is). A new row in a folder the stopped walk wrote stays unpaired for the end pairing, as a save
///   over a file while the app was closed must be paired with the row it replaced.
pub(crate) fn first_walk_continues(conn: &Connection, rules: PathRules, root: &Location) -> Result<bool> {
    let _statement = pg_span::in_statement("first_walk_continues");
    let folder: Option<i64> = conn
        .prepare_cached("SELECT r.folder_id FROM roots r JOIN folders f ON f.id = r.folder_id WHERE f.path_key = ?1")?
        .query_row([rules.location_key(root)], |r| r.get(0))
        .optional()?;
    let Some(folder) = folder else { return Ok(false) };
    let completed: bool = conn
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM scans WHERE folder_id = ?1 AND finished IS NOT NULL)")?
        .query_row([folder], |r| r.get(0))?;
    if completed {
        return Ok(false);
    }
    let under = under_params(rules, root);
    let outside: bool = conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM folders WHERE path_key < ?1
                            AND EXISTS (SELECT 1 FROM links WHERE links.folder_id = folders.id))
                 OR (?2 IS NOT NULL AND EXISTS (SELECT 1 FROM folders WHERE path_key >= ?2
                            AND EXISTS (SELECT 1 FROM links WHERE links.folder_id = folders.id)))",
        )?
        .query_row(params![under.key, under.upper], |r| r.get(0))?;
    if outside {
        return Ok(false);
    }
    let volume: Option<i64> = conn
        .prepare_cached("SELECT id FROM volumes WHERE serial = ?1")?
        .query_row([identity_to_sql(root.volume())], |r| r.get(0))
        .optional()?;
    let (low, high): (Option<i64>, Option<i64>) = conn
        .prepare_cached("SELECT (SELECT min(volume) FROM files), (SELECT max(volume) FROM files)")?
        .query_row([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(match (low, high) {
        (None, None) => true,
        (low, high) => volume.is_some() && low == volume && high == volume,
    })
}

/// Whether the [`orphaned`] indexes are left to a walk that will take them over: a library folder whose scan is asked
/// for (`scan_requests`, kept until its complete walk ends) and whose walk continues a first import
/// ([`first_walk_continues`]). `prepare` then leaves them owed (R6): that walk begins with them set aside, so making them
/// at the start would hold the app's start for a build of the whole table only for the walk to drop them again. Under
/// that rule's (2) and (3) the reads they gate are of that folder's own files. Otherwise `prepare` makes them (D4).
pub(crate) fn left_to_a_continuation(conn: &Connection, rules: PathRules) -> Result<bool> {
    // One row per library folder asked for: a handful.
    let pending: Vec<(i64, Vec<u8>)> = conn
        .prepare_cached(
            "SELECT v.serial, f.path FROM scan_requests q JOIN roots r ON r.id = q.root
             JOIN folders f ON f.id = r.folder_id JOIN volumes v ON v.id = f.volume
             ORDER BY q.root",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (serial, place) in pending {
        if first_walk_continues(conn, rules, &stored_location(rules, serial, &place)?)? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file of an earlier version has no table of set-aside objects: none is owed.
    #[test]
    fn a_file_without_the_table_owes_nothing() {
        let conn = Connection::open_in_memory().unwrap();
        assert!(missing(&conn).unwrap().is_empty() && orphaned(&conn).unwrap().is_empty());
    }
}
