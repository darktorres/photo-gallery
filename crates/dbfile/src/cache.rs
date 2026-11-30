//! The page cache a connection holds, read through SQLite's C API (`SQLITE_DBSTATUS_CACHE_USED`): rusqlite does not wrap the
//! call. It does not depend on the memory statistics (`SQLITE_CONFIG_MEMSTATUS`, which this build turns off), so the reading
//! is the same either way. The call takes the connection's mutex, which a running statement holds, so a caller reads it on
//! the thread that uses the connection, between statements.

#![expect(unsafe_code, reason = "the SQLite C API's db status call, which rusqlite does not wrap")]

use rusqlite::{Connection, ffi};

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
        let _: i64 = conn.query_row("SELECT count(*) FROM t", [], |r| r.get(0)).unwrap();
        assert!(cache_used(&conn).unwrap() > before, "reading and writing rows grows the cache");
    }
}
