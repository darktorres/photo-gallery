//! A state of a WAL database that other connections can read too (`sqlite3_snapshot_*`, which the workspace's SQLite is built
//! with). One connection begins a read and takes the state it is at; each other one begins its own read at that state, so all
//! of them read the same rows, whatever is committed meanwhile.

use core::ptr::NonNull;
use std::time::{Duration, Instant};

use rusqlite::{Connection, ffi};

use crate::rc::result;

/// How long an open waits while a writer holds the log's header for a moment (SQLite answers busy then).
const PATIENCE: Duration = Duration::from_secs(5);

/// A state of a WAL database, taken from one connection's read ([`Snapshot::take`]) and opened by others
/// ([`Snapshot::open_on`]). It stays valid while the read it was taken from is open: SQLite cannot reset its log past a
/// state a read is at.
#[derive(Debug)]
pub struct Snapshot(NonNull<ffi::sqlite3_snapshot>);

// SAFETY: a snapshot is a copy of the log's header that SQLite allocated for it, tied to no connection and no thread:
// `sqlite3_snapshot_open` only reads it, and `sqlite3_snapshot_free` frees it, from any thread. Nothing here changes it after
// it is made, so sharing it between threads is sound.
unsafe impl Send for Snapshot {}
// SAFETY: see `Send`: the copy is read-only once made.
unsafe impl Sync for Snapshot {}

impl Snapshot {
    /// The state the read transaction of `conn` is at. `conn` must be in a read transaction that has read the database (a
    /// transaction begun and not yet read from is at no state). `None` when SQLite has no state to give: the log has had no
    /// commit since the file was opened, so its header has no checksum to name the state by.
    pub fn take(conn: &Connection) -> rusqlite::Result<Option<Snapshot>> {
        let mut taken: *mut ffi::sqlite3_snapshot = core::ptr::null_mut();
        // SAFETY: the handle is the open connection's, valid while `conn` is borrowed, and no other thread uses it during the
        // call (a `Connection` is not `Sync`). `c"main"` is a static NUL-terminated name and `taken` a local that outlives the
        // call; SQLite writes the snapshot's address there, or leaves it null on an error.
        let rc = unsafe { ffi::sqlite3_snapshot_get(conn.handle(), c"main".as_ptr(), &mut taken) };
        if rc == ffi::SQLITE_ERROR {
            return Ok(None);
        }
        result(rc)?;
        Ok(NonNull::new(taken).map(Snapshot))
    }

    /// Begins the read of `conn` at this state. `conn` must have read the database before (until it has, it does not know the
    /// file is in WAL mode, and SQLite refuses), and be in a transaction begun with `BEGIN` that has read nothing yet. A writer
    /// that holds the log's header for a moment makes SQLite answer busy: the open is tried again, for up to five seconds.
    pub fn open_on(&self, conn: &Connection) -> rusqlite::Result<()> {
        let began = Instant::now();
        let mut tries: u32 = 0;
        loop {
            // SAFETY: the handle is valid while `conn` is borrowed and used by no other thread during the call; the snapshot
            // is this one's, not freed while `self` lives; `c"main"` is a static NUL-terminated name.
            let rc = unsafe { ffi::sqlite3_snapshot_open(conn.handle(), c"main".as_ptr(), self.0.as_ptr()) };
            if rc & 0xff != ffi::SQLITE_BUSY || began.elapsed() >= PATIENCE {
                return result(rc);
            }
            tries = tries.saturating_add(1);
            if tries < 100 {
                std::thread::yield_now();
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        // SAFETY: the snapshot came from `sqlite3_snapshot_get` and is freed once, here, when nothing can open it any more.
        unsafe { ffi::sqlite3_snapshot_free(self.0.as_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(c: &Connection) -> i64 {
        c.query_row("SELECT count(*) FROM t", [], |r| r.get(0)).unwrap()
    }

    /// A second reader opens the state the first began at, and sees no commit made since; a log with no commit since the file
    /// was opened has no state to give.
    #[test]
    fn a_reader_opens_the_state_another_began_at() {
        let dir = pg_testkit::run_folder("scratch_sqlite", "snapshot").unwrap();
        let path = dir.join("snapshot.db");
        {
            let made = Connection::open(&path).unwrap();
            made.execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE t(x); INSERT INTO t VALUES (1);").unwrap();
        }
        // Closed, its log merged and emptied: the next open's log has no commit.
        let writer = Connection::open(&path).unwrap();
        let first = Connection::open(&path).unwrap();
        first.execute_batch("BEGIN").unwrap();
        assert_eq!(count(&first), 1);
        assert!(Snapshot::take(&first).unwrap().is_none(), "no commit in the log yet");
        first.execute_batch("COMMIT").unwrap();
        writer.execute_batch("INSERT INTO t VALUES (2);").unwrap();
        first.execute_batch("BEGIN").unwrap();
        assert_eq!(count(&first), 2);
        let state = Snapshot::take(&first).unwrap().expect("a state, once the log has a commit");
        writer.execute_batch("INSERT INTO t VALUES (3);").unwrap();
        let second = Connection::open(&path).unwrap();
        assert_eq!(count(&second), 3, "it has read the file, so it knows the log");
        second.execute_batch("BEGIN").unwrap();
        state.open_on(&second).unwrap();
        assert_eq!(count(&second), 2, "the state the first reader began at");
        second.execute_batch("COMMIT").unwrap();
        first.execute_batch("COMMIT").unwrap();
        drop(state);
        drop((first, second, writer));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
