//! The table of set-aside objects (`deferred_ddl`) on a connection: which of them the file lacks (owed, so not drift),
//! the gates of the reads that need one, and their builds. A leaf below `core` and `schema`: the schema check reads what
//! is owed, and `open`'s `prepare` makes a crashed walk's, before there is a `Catalog`. The walk's methods that set the
//! indexes aside and make them again are `deferred`'s (the design is in its docs).
//!
//! **The WAL (D18).** A build is one statement, so its index goes into the WAL whole: at 100M files that is past the
//! 512 MiB ceiling, by one index at most (user decision, 2026-12-09). A TRUNCATE checkpoint follows each build, so the
//! overshoot lasts one build.

use std::time::Instant;

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{Error, Result};
use crate::transaction::{checkpoint_truncate_by, write_transaction};
use crate::types::SCAN_LEASE_SECS;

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

/// The indexes `prepare` finds owed: those set aside by walks whose lease is gone (a crash, or a process that ended before
/// its walk's builds). A live walk's are its own to make.
pub(crate) fn orphaned(conn: &Connection) -> Result<Vec<String>> {
    if !has_table(conn)? {
        return Ok(Vec::new());
    }
    owed(conn, None)
}

/// Makes the [`orphaned`] indexes. The names made.
pub(crate) fn build_orphaned(conn: &Connection) -> Result<Vec<String>> {
    if !has_table(conn)? {
        return Ok(Vec::new());
    }
    build(conn, None)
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
pub(crate) fn build(conn: &Connection, scan: Option<i64>) -> Result<Vec<String>> {
    let names = owed(conn, scan)?;
    if names.is_empty() {
        return Ok(names);
    }
    // The builds' sorts run on [`BUILD_THREADS`] helper threads of SQLite's (`PRAGMA threads`), and the connection is set
    // back to what it had however the builds end.
    let before: i64 = conn.query_row("PRAGMA threads", [], |r| r.get(0))?;
    conn.pragma_update(None, "threads", BUILD_THREADS)?;
    let built = build_each(conn, names);
    let restored = conn.pragma_update(None, "threads", before);
    let built = built?;
    restored?;
    Ok(built)
}

/// The helper threads an index build's sort may use (`PRAGMA threads`): a build sorts every row of its table, which on a
/// large catalog runs as sorted runs merged at the end, and the runs are sorted and merged on these threads beside the
/// connection's own. A fixed count chosen for speed; each thread's buffer is the connection's cache size at most.
const BUILD_THREADS: i64 = 4;

/// [`build`]'s loop: each of `names` made in a transaction of its own, then the WAL emptied.
fn build_each(conn: &Connection, names: Vec<String>) -> Result<Vec<String>> {
    let mut built = Vec::new();
    for name in names {
        let span = pg_span::pg_span!(tracing::Level::INFO, "scan.index", index = %name, ms = tracing::field::Empty);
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
            tx.execute_batch(&sql)?;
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
