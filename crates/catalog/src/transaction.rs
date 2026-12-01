//! The catalog's write transaction, which every module that writes begins: a leaf, below `core`.
//!
//! The tests of the crates around the catalog measure how long each write transaction holds the write lock
//! (`watch_holds`, through `crate::fixture::WriteHolds`): a walk must never hold it across a listing or a pause.

use std::cell::RefCell;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use pg_span::Class;
use rusqlite::{Connection, ErrorCode, Transaction, TransactionBehavior};

use crate::error::{Error, Result};

/// The three intervals of a write transaction, for the span records: the wait for the write lock (`BEGIN IMMEDIATE`,
/// retries included), the hold from the begin to the end of the commit (or the rollback), and the commit alone. Each is
/// credited to the nearest enabled tally scope above the thread's span (the pass or batch that began the transaction),
/// and rolled up into every enclosing span's totals when each closes. They time always: a transaction is a per-batch step.
const CLASS_TX_WAIT: Class = Class { name: "catalog.tx.wait", timed: true, rollup: true };
const CLASS_TX_HOLD: Class = Class { name: "catalog.tx.hold", timed: true, rollup: true };
const CLASS_TX_COMMIT: Class = Class { name: "catalog.tx.commit", timed: true, rollup: true };

/// The write-lock marker of one write transaction: set on the database when it begins (in `pg_span`'s holder registry,
/// which the watchdog reads: the holding thread's pulse and the time the hold began), cleared when it is dropped (on a
/// commit, a rollback, or an error). An in-memory database has no file name to key it by, so it has no marker.
struct HolderMark(Option<String>);

impl HolderMark {
    /// Marks the calling thread as the holder of `conn`'s database, if the thread has a pulse to name it by.
    fn begin(conn: &Connection) -> HolderMark {
        let db = conn.path().filter(|p| !p.is_empty()).map(str::to_string);
        if let (Some(db), Some(pulse)) = (&db, pg_span::current()) {
            let since = pg_span::mono_ms();
            pg_span::set_write_lock_holder(db, Some(format!("held by pulse {} since {since} ms", pulse.serial())));
        }
        HolderMark(db)
    }
}

impl Drop for HolderMark {
    fn drop(&mut self) {
        if let Some(db) = &self.0 {
            pg_span::set_write_lock_holder(db, None);
        }
    }
}

/// How long a write waits between its tries to begin while another connection holds the write lock.
const RETRY_EVERY: Duration = Duration::from_millis(50);

/// How long this thread's write transactions keep trying to begin while another connection holds the write lock, once
/// the connection's own busy timeout (`pg_dbfile::BUSY_TIMEOUT`) has run out: until `until`, and not once `stop` is set. A thread
/// that sets no patience keeps the timeout alone.
#[derive(Clone)]
pub struct Patience {
    /// Set when the wait should stop.
    pub stop: Arc<AtomicBool>,
    /// The time the wait ends at.
    pub until: Instant,
}

thread_local! {
    static PATIENCE: RefCell<Option<Patience>> = const { RefCell::new(None) };
}

/// Sets this thread's [`Patience`] until the guard is dropped, when the one it replaced comes back.
pub fn wait_for_writers(patience: Patience) -> PatienceGuard {
    let earlier = PATIENCE.with_borrow_mut(|p| p.replace(patience));
    PatienceGuard { earlier }
}

/// The patience set by [`wait_for_writers`], restored when dropped.
pub struct PatienceGuard {
    earlier: Option<Patience>,
}

impl Drop for PatienceGuard {
    fn drop(&mut self) {
        let earlier = self.earlier.take();
        PATIENCE.with_borrow_mut(|p| *p = earlier);
    }
}

/// Whether this thread tries to begin once more: its patience holds, and it sleeps a step first.
fn keep_waiting() -> bool {
    let patient = PATIENCE
        .with_borrow(|p| p.as_ref().is_some_and(|p| !p.stop.load(Ordering::SeqCst) && Instant::now() < p.until));
    if patient {
        std::thread::sleep(RETRY_EVERY);
    }
    patient
}

/// Merges the whole write-ahead log of `conn` into its file and empties the log (`pg_dbfile::merge_wal`, the one truncate
/// checkpoint). A merge that did not finish is [`Error::WalNotMerged`], and the file is whole regardless (its changes stay
/// in the log).
pub(crate) fn checkpoint_truncate(conn: &Connection) -> Result<()> {
    match pg_dbfile::merge_wal(conn)? {
        pg_dbfile::Merge::Complete => Ok(()),
        pg_dbfile::Merge::Busy => Err(Error::WalNotMerged { path: conn.path().unwrap_or_default().to_string() }),
    }
}

/// A transaction that writes: it takes the write lock when it begins, so a lock held by another connection is waited
/// for (`busy_timeout`, then this thread's [`Patience`]) before anything is read. A deferred one that reads first and
/// then writes can instead fail at once when another connection has committed in between (SQLITE_BUSY_SNAPSHOT), which
/// no wait fixes.
pub(crate) fn write_transaction(conn: &Connection) -> rusqlite::Result<WriteTx<'_>> {
    begin(conn, false)
}

/// [`write_transaction`] for a change that a rerun can't remake: its commit is synced to disk (`synchronous = FULL`), so
/// a power loss after the commit returns keeps it. Under the catalog's `NORMAL` the last commits before a power loss can
/// be lost, and what they were can be the only copy of an edit (a file write's temp record, `queue::record_write_temp`).
/// Derived data and the thumbnail cache stay at `NORMAL`: a rerun makes them again.
pub(crate) fn durable_transaction(conn: &Connection) -> rusqlite::Result<WriteTx<'_>> {
    begin(conn, true)
}

fn begin(conn: &Connection, durable: bool) -> rusqlite::Result<WriteTx<'_>> {
    // The sync level is set before the transaction begins (its commit is the one it governs), and restored when the
    // transaction ends, however it ends: a failed begin drops the guard here.
    let mut durable = durable.then(|| Durable::set(conn)).transpose()?;
    // The wait for the lock, the retries included: timed whether or not the transaction begins.
    let span_wait = pg_span::tally_timer(CLASS_TX_WAIT);
    loop {
        match Transaction::new_unchecked(conn, TransactionBehavior::Immediate) {
            Ok(inner) => {
                drop(span_wait);
                return Ok(WriteTx {
                    inner,
                    _hold: Hold::begin(),
                    span_hold: pg_span::tally_timer(CLASS_TX_HOLD),
                    _durable: durable.take(),
                    _holder: HolderMark::begin(conn),
                });
            }
            Err(e) if e.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) && keep_waiting() => {}
            Err(e) => return Err(e),
        }
    }
}

/// A connection held at `synchronous = FULL` (a durable transaction's commit), back at the catalog's `NORMAL` when dropped
/// (`schema::SETTINGS`).
struct Durable<'c>(&'c Connection);

impl<'c> Durable<'c> {
    fn set(conn: &'c Connection) -> rusqlite::Result<Durable<'c>> {
        conn.pragma_update(None, "synchronous", "FULL")?;
        Ok(Durable(conn))
    }
}

impl Drop for Durable<'_> {
    fn drop(&mut self) {
        // Nothing to report from a drop. The next durable transaction sets the level again, and a failed restore leaves
        // the connection at FULL, which only costs syncs.
        let _ = self.0.pragma_update(None, "synchronous", "NORMAL");
    }
}

/// A write transaction ([`write_transaction`]): a `rusqlite::Transaction` that also times its hold of the write lock,
/// from its begin to its commit or rollback. It is used as the transaction it derefs to; [`WriteTx::commit`] ends it.
pub(crate) struct WriteTx<'c> {
    inner: Transaction<'c>,
    /// Dropped after `inner` ends (fields drop in order, and `commit` drops it last).
    _hold: Hold,
    /// The hold for the span records: the interval from the begin to the commit, credited to the enclosing scope.
    span_hold: pg_span::Timer<'static>,
    /// The sync level a [`durable_transaction`] set, restored after the transaction ends.
    _durable: Option<Durable<'c>>,
    /// Clears the database's write-lock marker when the transaction ends.
    _holder: HolderMark,
}

impl<'c> Deref for WriteTx<'c> {
    type Target = Transaction<'c>;

    fn deref(&self) -> &Transaction<'c> {
        &self.inner
    }
}

impl WriteTx<'_> {
    /// Commit, and end the hold: `_hold` is dropped at the end of the body, after the commit it times. A durable
    /// transaction's sync level is restored at the end too, after its commit.
    pub(crate) fn commit(self) -> rusqlite::Result<()> {
        let WriteTx { inner, _hold, span_hold, _durable, _holder } = self;
        // The connection's cache is read before the commit, between statements; the reading is the batch's own.
        crate::cache::sample(&inner);
        let span_commit = pg_span::tally_timer(CLASS_TX_COMMIT);
        let result = inner.commit();
        drop(span_commit);
        drop(span_hold);
        result
    }
}

#[cfg(any(test, feature = "fixture"))]
mod holds {
    use std::cell::RefCell;
    use std::time::{Duration, Instant};

    thread_local! {
        /// The holds measured on this thread while a watch is on (`watch_holds`), in the order they ended.
        static WATCHED: RefCell<Option<Vec<Duration>>> = const { RefCell::new(None) };
    }

    /// One write transaction's hold of the lock, timed when a watch is on.
    pub(crate) struct Hold(Option<Instant>);

    impl Hold {
        pub(crate) fn begin() -> Hold {
            Hold(WATCHED.with_borrow(Option::is_some).then(Instant::now))
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            if let Some(began) = self.0 {
                let held = began.elapsed();
                WATCHED.with_borrow_mut(|w| {
                    if let Some(holds) = w.as_mut() {
                        holds.push(held);
                    }
                });
            }
        }
    }

    /// Start timing this thread's write transactions (any earlier holds measured are dropped).
    pub(crate) fn watch_holds() {
        WATCHED.with_borrow_mut(|w| *w = Some(Vec::new()));
    }

    /// The holds measured on this thread since the watch began, taken: the watch goes on, empty.
    pub(crate) fn take_holds() -> Vec<Duration> {
        WATCHED.with_borrow_mut(|w| w.as_mut().map(std::mem::take).unwrap_or_default())
    }

    /// Stop timing this thread's write transactions.
    pub(crate) fn unwatch_holds() {
        WATCHED.with_borrow_mut(|w| *w = None);
    }
}

#[cfg(any(test, feature = "fixture"))]
pub(crate) use holds::{Hold, take_holds, unwatch_holds, watch_holds};

/// Without the test fixture, nothing is timed.
#[cfg(not(any(test, feature = "fixture")))]
pub(crate) struct Hold;

#[cfg(not(any(test, feature = "fixture")))]
impl Hold {
    fn begin() -> Hold {
        Hold
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A catalog file with a table, and a connection that doesn't wait on its own (`busy_timeout` 0), so only the
    /// patience can make a write wait.
    fn two_connections(name: &str) -> (Connection, Connection, Connection) {
        let dir = pg_testkit::run_folder("scratch_catalog", name).unwrap();
        let path = dir.join("catalog.sqlite");
        let open = || {
            let conn = Connection::open(&path).unwrap();
            conn.busy_timeout(Duration::ZERO).unwrap();
            conn
        };
        let setup = open();
        setup.execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE t (x INTEGER);").unwrap();
        (setup, open(), open())
    }

    #[test]
    fn a_busy_begin_fails_at_once_without_patience() {
        let (_setup, holder, mine) = two_connections("write-no-patience");
        holder.execute_batch("BEGIN IMMEDIATE").unwrap();
        // No busy timeout and no patience: the error comes at once, with no wait for a timer to measure.
        assert!(write_transaction(&mine).is_err());
        holder.execute_batch("COMMIT").unwrap();
    }

    #[test]
    fn a_write_waits_for_a_lock_released_within_its_patience() {
        let (_setup, holder, mine) = two_connections("write-patience");
        holder.execute_batch("BEGIN IMMEDIATE").unwrap();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            holder.execute_batch("COMMIT").unwrap();
        });
        let _patience = wait_for_writers(Patience {
            stop: Arc::new(AtomicBool::new(false)),
            until: Instant::now() + Duration::from_secs(5),
        });
        let tx = write_transaction(&mine).unwrap();
        tx.execute("INSERT INTO t (x) VALUES (1)", []).unwrap();
        tx.commit().unwrap();
        releaser.join().unwrap();
    }

    #[test]
    fn a_stop_ends_the_wait_and_the_patience_is_restored_after() {
        let (_setup, holder, mine) = two_connections("write-stop");
        holder.execute_batch("BEGIN IMMEDIATE").unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        {
            let _patience =
                wait_for_writers(Patience { stop: stop.clone(), until: Instant::now() + Duration::from_secs(60) });
            stop.store(true, Ordering::SeqCst);
            let began = Instant::now();
            assert!(write_transaction(&mine).is_err(), "a stopped wait gives up");
            // Well short of the 60 s patience, which the stop must cut short; the margin is wide so load can't fail it.
            assert!(began.elapsed() < Duration::from_secs(30));
        }
        assert!(PATIENCE.with_borrow(Option::is_none), "the guard restores the earlier patience");
        holder.execute_batch("COMMIT").unwrap();
    }

    /// While a write transaction holds the database, the holder registry names the holding thread's pulse, and the name goes
    /// when the transaction does. Only the catalog's own transactions are named: a foreign connection's `BEGIN IMMEDIATE` has
    /// no marker, so the watchdog can say the lock is held there but not by whom.
    #[test]
    fn a_write_transaction_names_its_holder_while_it_holds_the_lock() {
        let (_setup, _holder, mine) = two_connections("write-holder");
        let path = mine.path().unwrap_or_default().to_string();
        let named = || pg_span::write_lock_holders().into_iter().find(|(db, _)| db.as_str() == path).map(|(_, h)| h);
        assert_eq!(named(), None, "no transaction, no holder");
        let tx = write_transaction(&mine).unwrap();
        let holder = named().expect("the holder is named while the transaction holds the lock");
        assert!(holder.starts_with("held by pulse "), "{holder}");
        drop(tx);
        assert_eq!(named(), None, "the name goes with the transaction");
    }

    /// A durable transaction commits at `synchronous = FULL` and the connection is back at `NORMAL` once it ends, committed
    /// or not; an ordinary write transaction never changes the level.
    #[test]
    fn a_durable_transaction_syncs_its_commit_and_the_level_is_restored() {
        let (_setup, _holder, mine) = two_connections("write-durable");
        let level = |c: &Connection| -> i64 { c.query_row("PRAGMA synchronous", [], |r| r.get(0)).unwrap() };
        mine.pragma_update(None, "synchronous", "NORMAL").unwrap();
        let tx = durable_transaction(&mine).unwrap();
        assert_eq!(level(&mine), 2, "FULL while the durable transaction runs");
        tx.execute("INSERT INTO t (x) VALUES (1)", []).unwrap();
        tx.commit().unwrap();
        assert_eq!(level(&mine), 1, "NORMAL again after the commit");
        {
            let _rolled_back = durable_transaction(&mine).unwrap();
            assert_eq!(level(&mine), 2);
        }
        assert_eq!(level(&mine), 1, "NORMAL again after a rollback");
        drop(write_transaction(&mine).unwrap());
        assert_eq!(level(&mine), 1, "an ordinary transaction leaves the level as it is");
    }
}
