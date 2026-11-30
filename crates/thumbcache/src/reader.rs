//! The read side of the cache file: its read connections ([`ReaderPool`]), which serve lookups without waiting for the
//! writer, and the checkpoint a pass's pending work starts from ([`checkpoint_since`]).

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use crate::error::Result;
use rusqlite::{Connection, OptionalExtension, params};

use crate::schema::CONNECTION_PRAGMAS;

/// The change number every one of `volumes` was checked up to at `height`: the least of their checkpoints, or `None`
/// when one has none (the height is looked at whole), or there are no volumes.
pub(crate) fn checkpoint_since(tx: &Connection, height: i64, volumes: &[i64]) -> Result<Option<i64>> {
    if volumes.is_empty() {
        return Ok(None);
    }
    let mut stmt = tx.prepare("SELECT seq FROM checkpoints WHERE height = ?1 AND volume = ?2")?;
    let mut least: Option<i64> = None;
    for &volume in volumes {
        let Some(seq) = stmt.query_row(params![height, volume], |r| r.get::<_, i64>(0)).optional()? else {
            return Ok(None);
        };
        least = Some(least.map_or(seq, |l| l.min(seq)));
    }
    Ok(least)
}

/// The read connections of one cache file, shared by every reader of the cache (on any thread): the idle ones, and how many
/// readers hold one now. A read takes an idle connection (or opens one), runs, and gives it back. An idle connection holds
/// no transaction, so the writer's checkpoint is never held up by one.
pub(crate) struct ReaderPool {
    path: PathBuf,
    state: Mutex<PoolState>,
    /// Signalled when a reader gives its connection back, for [`ReaderPool::shut`].
    returned: Condvar,
}

#[derive(Default)]
struct PoolState {
    idle: Vec<Connection>,
    /// The readers holding a connection now.
    out: usize,
    /// Set by [`ReaderPool::shut`]: no connection is kept after it. A read then opens its own, closed when it returns.
    closed: bool,
}

impl ReaderPool {
    pub(crate) fn new(path: &Path) -> ReaderPool {
        ReaderPool { path: path.to_path_buf(), state: Mutex::new(PoolState::default()), returned: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, PoolState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `f` on a read connection of the cache file.
    pub(crate) fn with<R>(&self, f: impl FnOnce(&Connection) -> Result<R>) -> Result<R> {
        let checkout = self.checkout()?;
        f(checkout.connection())
    }

    fn checkout(&self) -> Result<Checkout<'_>> {
        let (idle, pooled) = {
            let mut state = self.lock();
            if state.closed {
                (None, false)
            } else {
                state.out += 1;
                (state.idle.pop(), true)
            }
        };
        let mut checkout = Checkout { pool: self, conn: idle, pooled };
        if checkout.conn.is_none() {
            // A failure here still counts the reader out: the checkout is dropped with the error.
            checkout.conn = Some(open_reader(&self.path)?);
        }
        Ok(checkout)
    }

    /// Stops keeping connections, and waits until the readers holding one have given it back. `ThumbCache::close` calls
    /// it first, so no read is mid-way when the writer stops; [`ReaderPool::drain`] comes after the writer.
    pub(crate) fn shut(&self) {
        let mut state = self.lock();
        state.closed = true;
        let _state = self.returned.wait_while(state, |s| s.out > 0).unwrap_or_else(PoisonError::into_inner);
    }

    /// Closes the idle connections: the last connection to the file to close merges its WAL and deletes its index.
    pub(crate) fn drain(&self) {
        let idle = std::mem::take(&mut self.lock().idle);
        drop(idle);
    }
}

/// A read connection checked out of a [`ReaderPool`]. It is given back when dropped, which is also when a read that
/// panicked lets go of it: the pool counts the reader out either way.
struct Checkout<'a> {
    pool: &'a ReaderPool,
    conn: Option<Connection>,
    /// Whether the reader is counted out: it took its connection from a pool that was open.
    pooled: bool,
}

impl Checkout<'_> {
    fn connection(&self) -> &Connection {
        match &self.conn {
            Some(conn) => conn,
            None => unreachable!("a checkout holds its connection until it is dropped"),
        }
    }
}

impl Drop for Checkout<'_> {
    fn drop(&mut self) {
        let mut state = self.pool.lock();
        if self.pooled {
            state.out -= 1;
        }
        let conn = self.conn.take();
        let back = match conn {
            Some(conn) if self.pooled && !state.closed => {
                state.idle.push(conn);
                None
            }
            other => other,
        };
        drop(state);
        self.pool.returned.notify_all();
        // Dropped outside the lock: closing the last connection to a file merges its WAL.
        drop(back);
    }
}

/// The setting every read connection has: a read never writes to the cache file.
const READ_ONLY: &str = "PRAGMA query_only = ON;";

/// A read connection to the cache file at `path`: busy-timed, with `pragmas` run, then the read-only setting. Every
/// read connection is opened here, so the read-only setting has one definition.
fn open_read(path: &Path, pragmas: &str) -> Result<Connection> {
    let mut conn = Connection::open(path)?;
    pg_dbfile::install_progress(&mut conn, None)?;
    conn.busy_timeout(pg_dbfile::BUSY_TIMEOUT)?;
    conn.execute_batch(pragmas)?;
    conn.execute_batch(READ_ONLY)?;
    Ok(conn)
}

/// A read connection to the cache file at `path`, with the connection's pragmas, and read-only.
fn open_reader(path: &Path) -> Result<Connection> {
    open_read(path, CONNECTION_PRAGMAS)
}

#[cfg(test)]
mod checkpoint_tests {
    use super::*;

    /// A connection with the cache's checkpoints table, and nothing else.
    fn checkpoints() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE checkpoints(height INTEGER, volume INTEGER, seq INTEGER, PRIMARY KEY (height, volume));",
        )
        .unwrap();
        conn
    }

    #[test]
    fn a_height_is_checked_up_to_the_least_of_its_volumes_checkpoints() {
        let conn = checkpoints();
        conn.execute_batch("INSERT INTO checkpoints VALUES (100, 1, 40), (100, 3, 25);").unwrap();
        assert_eq!(checkpoint_since(&conn, 100, &[1, 3]).unwrap(), Some(25), "the least");
        assert_eq!(checkpoint_since(&conn, 100, &[1]).unwrap(), Some(40), "one volume: its own");
        assert_eq!(checkpoint_since(&conn, 100, &[1, 7]).unwrap(), None, "a volume with none is looked at whole");
        assert_eq!(checkpoint_since(&conn, 100, &[]).unwrap(), None);
        assert_eq!(checkpoint_since(&conn, 200, &[1]).unwrap(), None, "another height has none");
    }
}
