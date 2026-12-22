//! A connection's page cache: the size it may grow to ([`set_cache_size`], [`cache_size`]), and what it holds now
//! ([`cache_used`]).
//!
//! The size is in bytes here and everywhere outside this module. SQLite's setting (`PRAGMA cache_size`) counts KiB when it
//! is negative and pages when it is positive: this module is the one place that converts.
//!
//! What it holds is read through SQLite's C API (`SQLITE_DBSTATUS_CACHE_USED`): rusqlite does not wrap the call. It does
//! not depend on the memory statistics (`SQLITE_CONFIG_MEMSTATUS`, which this build turns off), so the reading is the same
//! either way. The call takes the connection's mutex, which a running statement holds, so a caller reads it on the thread
//! that uses the connection, between statements.

#![expect(unsafe_code, reason = "the SQLite C API's db status call, which rusqlite does not wrap")]

use pg_model::bytes::ByteUnits;
use rusqlite::{Connection, ffi};

/// Sets the most bytes of pages `conn` keeps of its main file. SQLite counts whole KiB: a size is rounded down to one,
/// and is at least one.
pub fn set_cache_size(conn: &Connection, bytes: u64) -> rusqlite::Result<()> {
    set(conn, None, bytes)
}

/// Sets the most bytes of pages `conn` keeps of the file it attached as `name`, rounded as [`set_cache_size`] does: each
/// attached file has a cache of its own.
pub fn set_attached_cache_size(conn: &Connection, name: &str, bytes: u64) -> rusqlite::Result<()> {
    set(conn, Some(name), bytes)
}

fn set(conn: &Connection, file: Option<&str>, bytes: u64) -> rusqlite::Result<()> {
    let kib = i64::try_from(bytes / u64::KIB).unwrap_or(i64::MAX).max(1);
    conn.pragma_update(file, "cache_size", -kib)
}

/// The most bytes of pages `conn` keeps of its main file ([`set_cache_size`], or SQLite's default).
pub fn cache_size(conn: &Connection) -> rusqlite::Result<u64> {
    let size: i64 = conn.pragma_query_value(None, "cache_size", |r| r.get(0))?;
    let unit = if size < 0 { u64::KIB } else { conn.pragma_query_value(None, "page_size", |r| r.get(0))? };
    Ok(size.unsigned_abs().saturating_mul(unit))
}

/// The bytes of page cache `conn` holds now. An error only when SQLite refuses the call.
pub fn cache_used(conn: &Connection) -> rusqlite::Result<u64> {
    let (mut current, mut highwater) = (0, 0);
    // SAFETY: the handle is an open connection's, used on this thread between statements; the out pointers are locals that
    // outlive the call.
    let rc = unsafe {
        ffi::sqlite3_db_status(conn.handle(), ffi::SQLITE_DBSTATUS_CACHE_USED, &raw mut current, &raw mut highwater, 0)
    };
    if rc == ffi::SQLITE_OK {
        Ok(u64::try_from(current).unwrap_or_else(|_| {
            tracing::trace!(current, "cache used is negative: reported as zero");
            0
        }))
    } else {
        Err(rusqlite::Error::SqliteFailure(ffi::Error::new(rc), None))
    }
}

/// A number that names the open connection `conn` for as long as it is open: its SQLite handle, which callers compare and
/// never read. A connection's handle is not reused while it is open, so two open connections never share a number.
pub fn connection_id(conn: &Connection) -> usize {
    // SAFETY: the handle is only converted to a number, never dereferenced.
    unsafe { conn.handle() }.addr()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A connection that has written and read its rows holds more cache than it did before.
    #[test]
    fn a_connection_that_has_read_holds_cache() {
        let conn = Connection::open_in_memory().unwrap();
        let before = cache_used(&conn).unwrap();
        conn.execute_batch(
            "CREATE TABLE t(v TEXT);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000)
             INSERT INTO t SELECT printf('%0200d', i) FROM n;",
        )
        .unwrap();
        let rows: i64 = conn.query_row("SELECT count(*) FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 2000, "the rows are read back");
        assert!(cache_used(&conn).unwrap() > before, "reading and writing rows grows the cache");
    }

    /// SQLite is given KiB, and the size reads back in bytes: whole KiB, and never none.
    #[test]
    fn a_cache_size_is_bytes_whatever_sqlite_counts_in() {
        let conn = Connection::open_in_memory().unwrap();
        let raw = || conn.pragma_query_value(None, "cache_size", |r| r.get::<_, i64>(0)).unwrap();
        set_cache_size(&conn, 16 * u64::MIB).unwrap();
        assert_eq!((raw(), cache_size(&conn).unwrap()), (-16_384, 16 * u64::MIB));
        set_cache_size(&conn, 3 * u64::KIB + 1).unwrap();
        assert_eq!(cache_size(&conn).unwrap(), 3 * u64::KIB, "rounded down");
        set_cache_size(&conn, 0).unwrap();
        assert_eq!(cache_size(&conn).unwrap(), u64::KIB, "at least one KiB");
        conn.pragma_update(None, "cache_size", 100).unwrap();
        assert_eq!(cache_size(&conn).unwrap(), 400 * u64::KIB, "a count of pages, of 4 KiB each");
    }

    /// An attached file's cache is its own.
    #[test]
    fn an_attached_files_cache_is_set_apart() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("ATTACH DATABASE ':memory:' AS other").unwrap();
        set_cache_size(&conn, 8 * u64::MIB).unwrap();
        set_attached_cache_size(&conn, "other", 2 * u64::MIB).unwrap();
        let other: i64 = conn.pragma_query_value(Some("other"), "cache_size", |r| r.get(0)).unwrap();
        assert_eq!((cache_size(&conn).unwrap(), other), (8 * u64::MIB, -2_048));
    }
}
