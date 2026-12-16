//! The lock that orders the processes changing a database file's layout, and the holds a process keeps on a file it has
//! open. Both are files beside the database, which stay after they are let go.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;
use std::time::Duration;

use pg_platform::file::{LOCK_SUFFIX, beside};

/// How long a connection to a database file waits for another connection's lock before it fails with "database is
/// locked": the busy timeout every connection sets (the catalog's `apply_settings` and read-only open, the cache's writer
/// and readers). The file lock's retries ([`Lock`], [`Live`]) are derived from it.
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a file lock's retry waits between its tries, and how many tries there are: together they wait as long as a
/// connection's busy timeout ([`BUSY_TIMEOUT`]), so a holder that waits for a file lock and a connection give up together.
const LOCK_WAIT_MS: u64 = 50;
const LOCK_WAIT: Duration = Duration::from_millis(LOCK_WAIT_MS);
const LOCK_TRIES: u64 = BUSY_TIMEOUT.as_secs() * 1000 / LOCK_WAIT_MS;

/// A lock on a database file, held by a process that is about to change the file's layout, so that two such processes
/// go one after the other and the second finds the first's result. The lock is a file beside the database
/// (`<database>.lock`), which stays after the lock is released. It holds between processes of one operating system; a
/// folder shared between two (Windows and WSL) needs the database's own transactions to be the guard.
#[derive(Debug)]
pub struct Lock {
    _held: File,
}

impl Lock {
    /// The lock on the database at `path`, waiting for another holder to let go however long it takes: a rebuild of a
    /// large catalog runs for minutes, and the second process finds its result once the lock is free. No time limit
    /// applies, because the operating system frees the lock when its holder exits, so a killed holder cannot leave it held.
    pub fn take(path: &Path) -> io::Result<Lock> {
        let file = Lock::open(path)?;
        {
            // The wait is for another process to let go: the thread is idle, not stalled.
            let _idle = pg_span::idle();
            file.lock()?;
        }
        tracing::trace!(path = %path.display(), "database layout lock");
        Ok(Lock { _held: file })
    }

    /// [`Lock::take`], for a caller that shows its wait and can give it up: while another holder has the lock, `wait` is
    /// asked every [`LOCK_WAIT`] whether to go on waiting (first as soon as the lock is found held). `None` once it says no.
    pub fn take_while(path: &Path, mut wait: impl FnMut() -> bool) -> io::Result<Option<Lock>> {
        let file = Lock::open(path)?;
        // As above: idle, not stalled.
        let _idle = pg_span::idle();
        loop {
            match file.try_lock() {
                Ok(()) => {
                    tracing::trace!(path = %path.display(), "database layout lock");
                    return Ok(Some(Lock { _held: file }));
                }
                Err(TryLockError::Error(e)) => return Err(e),
                Err(TryLockError::WouldBlock) if wait() => std::thread::sleep(LOCK_WAIT),
                Err(TryLockError::WouldBlock) => return Ok(None),
            }
        }
    }

    /// The lock file of the database at `path`, made if it isn't there.
    fn open(path: &Path) -> io::Result<File> {
        OpenOptions::new().create(true).write(true).truncate(false).open(beside(path, LOCK_SUFFIX))
    }
}

/// Takes the lock on `file` (shared, or exclusive), trying up to `LOCK_TRIES` times `LOCK_WAIT` apart. `false` when
/// another holder still has it after that.
fn lock_with_retries(file: &File, shared: bool) -> io::Result<bool> {
    // The retries wait for another process to let go: the thread is idle, not stalled.
    let _idle = pg_span::idle();
    for attempt in 0..LOCK_TRIES {
        let taken = if shared { file.try_lock_shared() } else { file.try_lock() };
        match taken {
            Ok(()) => return Ok(true),
            Err(TryLockError::Error(e)) => return Err(e),
            Err(TryLockError::WouldBlock) if attempt + 1 < LOCK_TRIES => std::thread::sleep(LOCK_WAIT),
            Err(TryLockError::WouldBlock) => {}
        }
    }
    Ok(false)
}

/// A hold on a database file that a process has open: `<database>.live`, which stays after the hold is released. A
/// process that has the file open (a catalog, a cache, for as long as it is open) holds it shared, and so does nothing
/// to stop another such process. A process that would move the file aside or delete it (a catalog's rebuild, a cache
/// started over) takes it exclusively, which fails while any other process or connection holds it. The contents are
/// the transactions' business: this is about the file itself, which only a rebuild or a start over replaces. It holds
/// between processes of one operating system, as [`Lock`] does.
#[derive(Debug)]
pub struct Live {
    _held: File,
}

impl Live {
    /// The shared hold on the database at `path`, for as long as the caller keeps it. It waits up to `LOCK_TRIES` tries
    /// while an exclusive holder (a rebuild) lets go. `None` when one still holds the file after that.
    pub fn shared(path: &Path) -> io::Result<Option<Live>> {
        let file = open_live(path)?;
        let taken = lock_with_retries(&file, true)?;
        tracing::trace!(path = %path.display(), taken, "database file hold: shared");
        Ok(taken.then_some(Live { _held: file }))
    }

    /// The exclusive hold on the database at `path`, for a change to the file itself. It doesn't wait: `None` when any
    /// other process or connection holds the file, which then can't be changed.
    pub fn exclusive(path: &Path) -> io::Result<Option<Live>> {
        let file = open_live(path)?;
        let taken = match file.try_lock() {
            Ok(()) => true,
            Err(TryLockError::WouldBlock) => false,
            Err(TryLockError::Error(e)) => return Err(e),
        };
        tracing::trace!(path = %path.display(), taken, "database file hold: exclusive");
        Ok(taken.then_some(Live { _held: file }))
    }
}

/// The `.live` file beside the database at `path`, made if it isn't there.
fn open_live(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).write(true).truncate(false).open(beside(path, ".live"))
}
