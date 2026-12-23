//! The read side of the cache file: its read connections ([`ReaderPool`]), which serve lookups without waiting for the
//! writer, and the checkpoint a pass's pending work starts from ([`checkpoint_since`]).

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use crate::error::Result;
use rusqlite::{Connection, OptionalExtension, params};

use crate::schema::CONNECTION_PRAGMAS;
use crate::types::{CacheState, Walk, WalkKey};

/// The cache's state now: its bytes and entries (`totals`) and its cap.
pub(crate) fn cache_state(conn: &Connection) -> Result<CacheState> {
    Ok(conn.query_row("SELECT t.bytes, t.count, l.cap FROM totals t, limits l", [], |r| {
        Ok(CacheState { bytes: r.get(0)?, count: r.get(1)?, cap: r.get(2)? })
    })?)
}

/// The text a memo of a rejected batch is stored as (`meta.full_memo`): the state it was made in, and the batch's digest.
/// A memo matches when its text is this text for the state now.
pub(crate) fn memo_text(state: CacheState, digest: u64) -> String {
    format!("{} {} {} {digest}", state.bytes, state.count, state.cap)
}

/// The change number every one of `volumes` was checked up to at `height`: the least of their checkpoints, or `None`
/// when one has none (the height is looked at whole), or there are no volumes. A walk that has not finished (its row's
/// `walk` is set) is not a checkpoint.
pub(crate) fn checkpoint_since(tx: &Connection, height: i64, volumes: &[i64]) -> Result<Option<i64>> {
    if volumes.is_empty() {
        return Ok(None);
    }
    let mut stmt = tx.prepare("SELECT seq FROM checkpoints WHERE height = ?1 AND volume = ?2 AND walk IS NULL")?;
    let mut least: Option<i64> = None;
    for &volume in volumes {
        let Some(seq) = stmt.query_row(params![height, volume], |r| r.get::<_, i64>(0)).optional()? else {
            return Ok(None);
        };
        least = Some(least.map_or(seq, |l| l.min(seq)));
    }
    Ok(least)
}

/// The walks of `volumes` at `height` that stopped before they finished (rows whose `walk` is set): the change number each
/// started at, and the key it read up to. A row whose key is not a key of this build's width is no walk (the volume is
/// walked from its start, which is always right).
pub(crate) fn walks_of(tx: &Connection, height: i64, volumes: &[i64]) -> Result<Vec<Walk>> {
    let mut stmt =
        tx.prepare("SELECT seq, walk FROM checkpoints WHERE height = ?1 AND volume = ?2 AND walk IS NOT NULL")?;
    let mut walks = Vec::new();
    for &volume in volumes {
        let row: Option<(i64, Vec<u8>)> =
            stmt.query_row(params![height, volume], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((seq, key)) = row else { continue };
        if let Ok(after) = WalkKey::try_from(key.as_slice()) {
            walks.push(Walk { volume, seq, after });
        }
    }
    Ok(walks)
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
    #[expect(clippy::unreachable, reason = "only `Drop` takes the connection out, and nothing reads it after that")]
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
    pg_dbfile::configure_sqlite();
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
            "CREATE TABLE checkpoints(height INTEGER, volume INTEGER, seq INTEGER, walk BLOB, PRIMARY KEY (height, volume));",
        )
        .unwrap();
        conn
    }

    #[test]
    fn a_height_is_checked_up_to_the_least_of_its_volumes_checkpoints() {
        let conn = checkpoints();
        let rows = "INSERT INTO checkpoints(height, volume, seq) VALUES (100, 1, 40), (100, 3, 25)";
        assert_eq!(conn.execute(rows, []).unwrap(), 2);
        assert_eq!(checkpoint_since(&conn, 100, &[1, 3]).unwrap(), Some(25), "the least");
        assert_eq!(checkpoint_since(&conn, 100, &[1]).unwrap(), Some(40), "one volume: its own");
        assert_eq!(checkpoint_since(&conn, 100, &[1, 7]).unwrap(), None, "a volume with none is looked at whole");
        assert_eq!(checkpoint_since(&conn, 100, &[]).unwrap(), None);
        assert_eq!(checkpoint_since(&conn, 200, &[1]).unwrap(), None, "another height has none");
    }

    /// A walk that stopped is not a checkpoint: its volume is looked at whole, and its walk is read back with its start
    /// and its key. A key of another width is no walk.
    #[test]
    fn a_walk_is_not_a_checkpoint_and_is_read_back() {
        let conn = checkpoints();
        let key: Vec<u8> = (0u8..16).collect();
        assert_eq!(
            conn.execute("INSERT INTO checkpoints(height, volume, seq, walk) VALUES (100, 1, 40, ?1)", [&key]).unwrap(),
            1
        );
        assert_eq!(
            conn.execute("INSERT INTO checkpoints(height, volume, seq, walk) VALUES (100, 2, 30, ?1)", [&[1u8, 2][..]])
                .unwrap(),
            1
        );
        let completed = "INSERT INTO checkpoints(height, volume, seq, walk) VALUES (100, 3, 20, NULL)";
        assert_eq!(conn.execute(completed, []).unwrap(), 1);
        assert_eq!(checkpoint_since(&conn, 100, &[1]).unwrap(), None, "a walk is not a checkpoint");
        assert_eq!(checkpoint_since(&conn, 100, &[3]).unwrap(), Some(20), "a completed row is");
        let walks = walks_of(&conn, 100, &[1, 2, 3]).unwrap();
        assert_eq!(walks.len(), 1, "the key of the wrong width is no walk");
        assert_eq!((walks[0].volume, walks[0].seq), (1, 40));
        assert_eq!(walks[0].after.to_vec(), key);
    }
}
