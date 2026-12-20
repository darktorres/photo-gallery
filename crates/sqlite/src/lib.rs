//! The SQLite calls the safe `rusqlite` API lacks: the flush of a connection's dirty pages, the count of pages its cache has
//! written, the WAL's frame count, a state of the database other connections can read too ([`Snapshot`]), and a file layer
//! that reads ahead ([`read_ahead`]). They are the only `unsafe` for SQLite in the workspace, so each block says why it is
//! sound, and the catalog reaches them through this crate alone.

#![expect(
    unsafe_code,
    reason = "FFI: the SQLite calls the safe rusqlite API lacks (the cache flush, the cache-write count, the WAL frame \
              count, the snapshots, the read-ahead file layer)"
)]

use std::ffi::c_int;

use rusqlite::{Connection, ffi};

mod ahead;
mod snapshot;

pub use ahead::{ReadAhead, read_ahead};
pub use snapshot::Snapshot;

/// Flushes the dirty pages of `conn`'s cache to its file (`sqlite3_db_cacheflush`). Inside a write transaction the pages go
/// to the WAL, uncommitted: the transaction's frames are then counted by [`cache_writes`].
pub fn flush_cache(conn: &Connection) -> rusqlite::Result<()> {
    // SAFETY: `handle` is the open connection's handle, valid while `conn` is borrowed, and `sqlite3_db_cacheflush` takes
    // only that handle. A `Connection` is not `Sync`, so no other thread uses it during the call.
    let rc = unsafe { ffi::sqlite3_db_cacheflush(conn.handle()) };
    result(rc)
}

/// The pages `conn`'s cache has written out since the connection opened (`SQLITE_DBSTATUS_CACHE_WRITE`), read without
/// resetting the counter: a caller takes the difference between two reads with wrapping subtraction. It over-counts the
/// frames a commit writes, since a spill is counted too.
pub fn cache_writes(conn: &Connection) -> rusqlite::Result<u32> {
    let mut current: c_int = 0;
    let mut highwater: c_int = 0;
    // SAFETY: the handle is valid while `conn` is borrowed; both out-pointers are locals that outlive the call, and the reset
    // flag 0 leaves the counter as it is. No other thread uses the connection during the call (see `flush_cache`).
    let rc = unsafe {
        ffi::sqlite3_db_status(conn.handle(), ffi::SQLITE_DBSTATUS_CACHE_WRITE, &mut current, &mut highwater, 0)
    };
    result(rc)?;
    // A count of pages is never negative, so the conversion cannot fail; the fallback is the impossible case only.
    Ok(u32::try_from(current).unwrap_or(0))
}

/// The frames in `conn`'s WAL, the live log's size (`pnLog`), read by a checkpoint that does no work
/// (`SQLITE_CHECKPOINT_NOOP`, on the main database). A connection that is not in WAL mode reads as 0.
pub fn wal_frames(conn: &Connection) -> rusqlite::Result<u32> {
    let mut log: c_int = -1;
    let mut checkpointed: c_int = -1;
    // SAFETY: the handle is valid while `conn` is borrowed; `c"main"` is a static NUL-terminated name, and both out-pointers
    // are locals that outlive the call. A NOOP checkpoint moves no pages. No other thread uses the connection (see `flush_cache`).
    let rc = unsafe {
        ffi::sqlite3_wal_checkpoint_v2(
            conn.handle(),
            c"main".as_ptr(),
            ffi::SQLITE_CHECKPOINT_NOOP,
            &mut log,
            &mut checkpointed,
        )
    };
    result(rc)?;
    Ok(u32::try_from(log).unwrap_or(0))
}

/// The SQLite result code `rc` as the error a failed call returns; `SQLITE_OK` is `Ok`.
fn result(rc: c_int) -> rusqlite::Result<()> {
    if rc == ffi::SQLITE_OK { Ok(()) } else { Err(rusqlite::Error::SqliteFailure(ffi::Error::new(rc), None)) }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;

    #[test]
    fn the_counts_and_the_flush_work_on_an_open_database() {
        let conn = Connection::open_in_memory().unwrap();
        flush_cache(&conn).unwrap();
        let before = cache_writes(&conn).unwrap();
        conn.execute_batch("CREATE TABLE t(x); INSERT INTO t VALUES (1);").unwrap();
        assert!(cache_writes(&conn).unwrap() >= before, "the cache-write count never goes down");
        // An in-memory database has no WAL, so its frame count is 0.
        assert_eq!(wal_frames(&conn).unwrap(), 0);
    }
}
