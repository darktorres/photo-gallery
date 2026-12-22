//! The catalog's write transaction, which every module that writes begins: a leaf, below `core`. With it, the catalog's
//! checkpoints of its write-ahead log, each recorded as the event `catalog.checkpoint` ([`checkpoint`]).
//!
//! The tests of the crates around the catalog watch each write transaction's hold of the write lock (`watch_holds`,
//! through `crate::fixture::WriteHolds`): the SQL work done under it, and whether one is open now. A walk must never hold
//! it across a listing or a pause.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use pg_dbfile::{Checkpoint, CheckpointMode, WriteHolder};
use pg_span::Class;
use rusqlite::{Connection, ErrorCode, Transaction, TransactionBehavior};

use crate::error::{Error, Result};

/// The four intervals of a write transaction, for the span records (plan F11):
/// - `catalog.tx.gate`: the wait for this thread's turn at the file's write gate (the other writers of this process);
/// - `catalog.tx.busy`: the wait for SQLite's write lock once the turn is taken (`BEGIN IMMEDIATE`, with the connection's
///   busy timeout and this thread's [`Patience`] retries: another process, or a connection the gate does not see);
/// - `catalog.tx.hold`: the hold, from the begin to the end of the commit (or the rollback);
/// - `catalog.tx.commit`: the commit alone.
///
/// Each is credited to the nearest enabled tally scope above the thread's span (the pass or batch that began the
/// transaction), and rolled up into every enclosing span's totals when each closes. They are nested steps: each runs
/// inside the caller's own step (a batch's write), so they do not partition the thread's time. Every transaction counts
/// one of each, waited or not, and a wait is timed whether or not the transaction then begins.
const CLASS_TX_GATE: Class = Class::nested("catalog.tx.gate").rollup();
const CLASS_TX_BUSY: Class = Class::nested("catalog.tx.busy").rollup();
const CLASS_TX_HOLD: Class = Class::nested("catalog.tx.hold").rollup();
const CLASS_TX_COMMIT: Class = Class::nested("catalog.tx.commit").rollup();

/// The reason a thread waiting for a write transaction's turn or lock gives (`pg_span::parked_for`): the wait is by
/// design, on another holder, whom the watchdog names from the holder registry (`pg_dbfile::WriteHolder`).
const WRITE_LOCK_WAIT: &str = "write lock";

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

/// Whether this thread tries to begin once more: its patience holds, and it sleeps a step first. The caller marks the wait
/// (`begin`'s busy loop is parked for the write lock as a whole).
fn keep_waiting() -> bool {
    let patient = PATIENCE
        .with_borrow(|p| p.as_ref().is_some_and(|p| !p.stop.load(Ordering::SeqCst) && Instant::now() < p.until));
    if patient {
        std::thread::sleep(RETRY_EVERY);
    }
    patient
}

thread_local! {
    static GIVE_UP: RefCell<Option<Arc<OnceLock<Instant>>>> = const { RefCell::new(None) };
}

/// Makes this thread's write transactions stop waiting for their turn at a catalog's write gate from the time `at` is
/// given, until the guard is dropped, when the one it replaced comes back. `at` may be given while a write already waits.
///
/// For a writer with a close to meet (the inbox's): until then it waits its turn as any write does, in the order it
/// arrived, so the writes of a long scan or import don't pass it by. A turn waited for past the time is the busy error.
pub fn give_up_writes_at(at: Arc<OnceLock<Instant>>) -> GiveUpGuard {
    let earlier = GIVE_UP.with_borrow_mut(|g| g.replace(at));
    GiveUpGuard { earlier }
}

/// The time set by [`give_up_writes_at`], restored when dropped.
pub struct GiveUpGuard {
    earlier: Option<Arc<OnceLock<Instant>>>,
}

impl Drop for GiveUpGuard {
    fn drop(&mut self) {
        let earlier = self.earlier.take();
        GIVE_UP.with_borrow_mut(|g| *g = earlier);
    }
}

/// The stop flag of this thread's patience, when it has one: a batch's WAL-ceiling waits stop with it (`batch`).
pub(crate) fn patience_stop() -> Option<Arc<AtomicBool>> {
    PATIENCE.with_borrow(|p| p.as_ref().map(|p| p.stop.clone()))
}

/// A holder that has held its file's gate this long yields it: it pauses [`YIELD_FOR`] before the gate moves on, so a
/// waiter that has just woken takes its turn (plan §1.4). The pause is before the line moves, while the SQLite lock is
/// already released by the commit.
const YIELD_AFTER: Duration = Duration::from_secs(1);
/// The pause of a yield (see [`YIELD_AFTER`]).
const YIELD_FOR: Duration = Duration::from_millis(2);

/// The write gates, by catalog path. A file-backed catalog's write transactions take their turns at its gate in arrival
/// order, before they take the SQLite lock; the lock is still waited for afterwards ([`keep_waiting`]), for the other
/// processes the gate cannot see. An in-memory catalog has none. The map grows with the catalogs opened, not the library.
static GATES: Mutex<BTreeMap<String, Arc<Gate>>> = Mutex::new(BTreeMap::new());

thread_local! {
    /// The gates this thread holds, by path. A write on one of them passes straight through: the holder of the gate is
    /// this thread, so waiting for the gate would wait for the thread's own transaction.
    static HELD_GATES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// One file's ticket line: each arrival takes the next ticket, and the holder of `now_serving` may take the gate.
#[derive(Default)]
struct Gate {
    line: Mutex<Line>,
    /// Notified when the line moves.
    turn: Condvar,
}

#[derive(Default)]
struct Line {
    /// The ticket the next arrival takes.
    next_ticket: u64,
    /// The ticket whose holder may take the gate.
    now_serving: u64,
    /// The tickets whose waiters gave up (their patience ran out before their turn): the line passes over them.
    abandoned: BTreeSet<u64>,
}

fn lock_line(line: &Mutex<Line>) -> MutexGuard<'_, Line> {
    line.lock().unwrap_or_else(PoisonError::into_inner)
}

/// This thread's turn at a file's write gate, from its arrival to the end of its transaction. Dropped (after the commit or
/// the rollback), it moves the gate on to the next ticket.
pub(crate) struct GateTurn {
    gate: Arc<Gate>,
    path: String,
    since: Instant,
}

/// Takes this thread's turn at `conn`'s gate, waiting for the holders ahead of it. None for an in-memory connection, and for
/// a thread that already holds the gate of its file (the reentrant pass, see [`HELD_GATES`]). A waiter that stops being
/// patient before its turn gives up with the busy error a busy `BEGIN IMMEDIATE` returns, and its ticket is passed over.
fn take_turn(conn: &Connection) -> rusqlite::Result<Option<GateTurn>> {
    let Some(path) = conn.path().filter(|p| !p.is_empty()) else { return Ok(None) };
    let path = path.to_string();
    if HELD_GATES.with_borrow(|held| held.contains(&path)) {
        return Ok(None);
    }
    let gate = GATES.lock().unwrap_or_else(PoisonError::into_inner).entry(path.clone()).or_default().clone();
    let waited = Instant::now();
    let mut line = lock_line(&gate.line);
    let ticket = line.next_ticket;
    line.next_ticket += 1;
    // A thread in the line waits by design for the holders ahead of it: parked, so the watchdog does not take a thread that
    // does not move for a stalled one. Marked only when there is a line to wait in.
    let parked = (line.now_serving != ticket).then(|| pg_span::parked_for(WRITE_LOCK_WAIT));
    while line.now_serving != ticket {
        if !gate_patient(waited) {
            // Each ticket is taken once, by this thread alone, so it is new to the set: a repeat is a broken line.
            if !line.abandoned.insert(ticket) {
                return Err(rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_INTERNAL),
                    Some("the write gate's line abandoned a ticket twice".to_string()),
                ));
            }
            return Err(busy("the write gate's line did not reach this write in time"));
        }
        line = gate.turn.wait_timeout(line, RETRY_EVERY).unwrap_or_else(PoisonError::into_inner).0;
    }
    drop(line);
    drop(parked);
    HELD_GATES.with_borrow_mut(|held| held.push(path.clone()));
    Ok(Some(GateTurn { gate, path, since: Instant::now() }))
}

/// Whether a waiter for a gate, which began waiting at `waited`, is still waiting. Three things end the wait (plan §1.4): a
/// stop set for this thread's [`Patience`] cancels it, the thread's [`give_up_writes_at`] time passes, and the catalog's
/// busy timeout (`pg_dbfile::BUSY_TIMEOUT`, whatever the connection's own is) runs out. A [`Patience`] deadline does not
/// extend a gate wait.
fn gate_patient(waited: Instant) -> bool {
    let stopped = PATIENCE.with_borrow(|p| p.as_ref().is_some_and(|p| p.stop.load(Ordering::SeqCst)));
    let given_up = GIVE_UP.with_borrow(|g| g.as_ref().and_then(|at| at.get()).is_some_and(|&at| Instant::now() >= at));
    !stopped && !given_up && waited.elapsed() < pg_dbfile::BUSY_TIMEOUT
}

fn busy(message: &str) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY), Some(message.to_string()))
}

impl Drop for GateTurn {
    fn drop(&mut self) {
        if self.since.elapsed() >= YIELD_AFTER {
            std::thread::sleep(YIELD_FOR);
        }
        HELD_GATES.with_borrow_mut(|held| {
            if let Some(at) = held.iter().rposition(|p| *p == self.path) {
                // The removal is the effect: this turn's path leaves the list, and nothing needs the string back.
                drop(held.remove(at));
            }
        });
        let mut guard = lock_line(&self.gate.line);
        let line = &mut *guard;
        line.now_serving += 1;
        while line.abandoned.remove(&line.now_serving) {
            line.now_serving += 1;
        }
        drop(guard);
        self.gate.turn.notify_all();
    }
}

/// Merges the whole write-ahead log of `conn` into its file and empties the log (the one truncate checkpoint), recorded as
/// [`checkpoint`] records it, with the current span's name as its caller ([`caller_here`]). A merge that left frames in
/// the log is [`Error::WalNotMerged`], and the file is whole regardless (its changes stay in the log). A merge that moved
/// every frame but could not empty the log, because another connection was still reading it, is a merge ([`merged`]).
pub(crate) fn checkpoint_truncate(conn: &Connection) -> Result<()> {
    checkpoint_truncate_by(conn, caller_here())
}

/// [`checkpoint_truncate`], recorded with `caller` as its caller.
pub(crate) fn checkpoint_truncate_by(conn: &Connection, caller: &str) -> Result<()> {
    if !merged(&checkpoint(conn, CheckpointMode::Truncate, caller)?) {
        return Err(Error::WalNotMerged { path: conn.path().unwrap_or_default().to_string() });
    }
    Ok(())
}

/// Whether the checkpoint `done` left the file holding every change of the log. SQLite says `busy` for a truncate (or
/// restart) that moved every frame and then could not wait out a reader to reset the log: the file is whole then, and
/// only the log's reset is left to a later checkpoint. So `busy` is a merge that did not finish only when frames were left
/// (`ckpt_frames < log_frames`), or when the checkpoint could not start at all (SQLite gives -1 frames then: another
/// connection held the checkpoint's lock). The close at 2026-12-09 had `ckpt_frames == log_frames` and `busy`, and was
/// reported as not merged.
fn merged(done: &Checkpoint) -> bool {
    !done.busy || (done.log_frames >= 0 && done.frames_left() == 0)
}

/// Runs a checkpoint of `conn`'s catalog in `mode` (`pg_dbfile::checkpoint`: the named statement `wal_checkpoint(<mode>)`
/// on the calling thread, its result row, and the log file's size around it) and records it as the event
/// `catalog.checkpoint`, with `caller`, the code that asked for it (a lane's round, a removal, the close). The record is
/// `info` when the log held anything, the checkpoint could not finish, or it is a truncate (`debug` for a passive one that
/// found the log empty): a truncate is rare (the close, a migration, an index build) and its outcome is the account of
/// that step, as the close's is of the app's last write.
pub(crate) fn checkpoint(conn: &Connection, mode: CheckpointMode, caller: &str) -> rusqlite::Result<Checkpoint> {
    let done = pg_dbfile::checkpoint(conn, mode)?;
    record_checkpoint(&done, caller);
    Ok(done)
}

/// Records the checkpoint `done` as the event `catalog.checkpoint` (see [`checkpoint`]).
fn record_checkpoint(done: &Checkpoint, caller: &str) {
    let ms = done.time.as_secs_f64() * 1000.0;
    let (mode, busy, log_frames, ckpt_frames) = (done.mode.key(), done.busy, done.log_frames, done.ckpt_frames);
    let (wal_bytes_before, wal_bytes_after) = (done.wal_bytes_before, done.wal_bytes_after);
    let frames_left = done.frames_left();
    if done.log_frames > 0 || done.busy || done.mode == CheckpointMode::Truncate {
        tracing::info!(
            caller,
            mode,
            busy,
            log_frames,
            ckpt_frames,
            frames_left,
            wal_bytes_before,
            wal_bytes_after,
            ms,
            "catalog.checkpoint"
        );
    } else {
        tracing::debug!(
            caller,
            mode,
            busy,
            log_frames,
            ckpt_frames,
            frames_left,
            wal_bytes_before,
            wal_bytes_after,
            ms,
            "catalog.checkpoint"
        );
    }
}

/// The name of the calling thread's current span, as the `caller` of a record whose caller did not say: the span the work
/// runs in (a lane's `round`, a pass) names it well enough. `"unnamed"` outside every span.
pub(crate) fn caller_here() -> &'static str {
    tracing::Span::current().metadata().map_or("unnamed", |meta| meta.name())
}

/// A transaction that writes: it takes its turn at the file's write gate (arrival order, within this process), then the
/// write lock when it begins, so a lock held by another connection is waited for (`busy_timeout`, then this thread's
/// [`Patience`]) before anything is read. A deferred one that reads first and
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
    // The turn at the file's gate comes first: a thread in line holds neither the sync level nor the SQLite lock. Its wait
    // is `catalog.tx.gate`, timed whether or not the turn comes.
    let turn = {
        let _gate = pg_span::tally_timer(CLASS_TX_GATE);
        take_turn(conn)?
    };
    // The sync level is set before the transaction begins (its commit is the one it governs), and restored when the
    // transaction ends, however it ends: a failed begin drops the guard here.
    let durable = durable.then(|| Durable::set(conn)).transpose()?;
    // The wait for SQLite's lock: the busy timeout inside each `BEGIN IMMEDIATE` and the patience's retries between them,
    // `catalog.tx.busy`. Parked as a whole: the thread waits by design for the holder of the lock.
    let inner = {
        let _busy = pg_span::tally_timer(CLASS_TX_BUSY);
        let _parked = pg_span::parked_for(WRITE_LOCK_WAIT);
        loop {
            match Transaction::new_unchecked(conn, TransactionBehavior::Immediate) {
                Ok(inner) => break inner,
                Err(e) if e.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) && keep_waiting() => {}
                Err(e) => return Err(e),
            }
        }
    };
    // The holder is named before the hold's timer starts, so the step it names is the caller's, not the hold's own.
    let holder = WriteHolder::begin(conn);
    Ok(WriteTx {
        inner,
        _hold: Hold::begin(),
        span_hold: pg_span::tally_timer(CLASS_TX_HOLD),
        _durable: durable,
        _holder: holder,
        _gate: turn,
    })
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
        // A drop can't return an error. The next durable transaction sets the level again, and a failed restore leaves
        // the connection at FULL, which only costs syncs: it is logged, and nothing else follows from it.
        if let Err(error) = self.0.pragma_update(None, "synchronous", "NORMAL") {
            tracing::warn!(%error, "the connection's synchronous level was not restored to NORMAL");
        }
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
    _holder: WriteHolder,
    /// The gate's turn, passed on last: after the marker is cleared, so the next holder's marker is not cleared by this one.
    _gate: Option<GateTurn>,
}

impl<'c> Deref for WriteTx<'c> {
    type Target = Transaction<'c>;

    fn deref(&self) -> &Transaction<'c> {
        &self.inner
    }
}

impl WriteTx<'_> {
    /// Commit, and end the hold: `_hold` is dropped at the end of the body, after the commit it times. A durable
    /// transaction's sync level is restored at the end too, after its commit. The gate is passed on last of all.
    pub(crate) fn commit(self) -> rusqlite::Result<()> {
        let WriteTx { inner, _hold, span_hold, _durable, _holder, _gate } = self;
        // The connection's cache is read before the commit, between statements; the reading is the batch's own.
        crate::cache::sample(&inner);
        let span_commit = pg_span::tally_timer(CLASS_TX_COMMIT);
        // The commit is a statement of its own for the watchdog: its WAL writes and sync can take long, with no steps.
        let result = {
            let _statement = pg_span::in_statement("commit");
            inner.commit()
        };
        drop(span_commit);
        drop(span_hold);
        // Locals drop in reverse declaration order, which would pass the gate on first: the ends are taken in the order
        // a struct's own drop takes them, and the turn last.
        drop(_holder);
        drop(_durable);
        // `Hold` has a drop only in the test and fixture builds (the watch); elsewhere it is a unit value and the call
        // marks the order all the same.
        #[cfg_attr(
            not(any(test, feature = "fixture")),
            expect(clippy::drop_non_drop, reason = "Hold is a unit value outside the test and fixture builds")
        )]
        drop(_hold);
        drop(_gate);
        result
    }
}

#[cfg(any(test, feature = "fixture"))]
mod holds {
    use std::cell::{Cell, RefCell};

    thread_local! {
        /// The holds measured on this thread while a watch is on (`watch_holds`), in the order they ended.
        static WATCHED: RefCell<Option<Vec<Option<u64>>>> = const { RefCell::new(None) };
        /// The watched holds this thread has open now.
        static OPEN: Cell<usize> = const { Cell::new(0) };
    }

    /// One write transaction's hold of the lock, watched when a watch is on.
    pub(crate) struct Hold(Option<Began>);

    /// A watched hold's beginning: the thread's SQL counter then (`pg_dbfile::install_progress` moves it), when the
    /// thread has one.
    struct Began {
        ticks: Option<u64>,
    }

    fn sql_ticks() -> Option<u64> {
        pg_span::current().map(|thread| thread.sql_ticks())
    }

    impl Hold {
        pub(crate) fn begin() -> Hold {
            Hold(WATCHED.with_borrow(Option::is_some).then(|| {
                OPEN.set(OPEN.get().saturating_add(1));
                Began { ticks: sql_ticks() }
            }))
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            if let Some(began) = &self.0 {
                OPEN.set(OPEN.get().saturating_sub(1));
                let used = began.ticks.zip(sql_ticks()).map(|(a, b)| b.wrapping_sub(a));
                WATCHED.with_borrow_mut(|w| {
                    if let Some(holds) = w.as_mut() {
                        holds.push(used);
                    }
                });
            }
        }
    }

    /// Whether this thread has a watched write transaction open now.
    pub(crate) fn holding() -> bool {
        OPEN.get() > 0
    }

    /// Start timing this thread's write transactions (any earlier holds measured are dropped).
    pub(crate) fn watch_holds() {
        WATCHED.with_borrow_mut(|w| *w = Some(Vec::new()));
    }

    /// The holds measured on this thread since the watch began, taken: the watch goes on, empty.
    pub(crate) fn take_holds() -> Vec<Option<u64>> {
        WATCHED.with_borrow_mut(|w| w.as_mut().map(std::mem::take).unwrap_or_default())
    }

    /// Stop timing this thread's write transactions.
    pub(crate) fn unwatch_holds() {
        WATCHED.with_borrow_mut(|w| *w = None);
    }
}

#[cfg(any(test, feature = "fixture"))]
pub(crate) use holds::{Hold, holding, take_holds, unwatch_holds, watch_holds};

/// Without the test fixture, nothing is timed.
#[cfg(not(any(test, feature = "fixture")))]
#[expect(
    clippy::cfg_not_test,
    reason = "holds are timed in the test and fixture builds only; elsewhere a hold is a unit value"
)]
pub(crate) struct Hold;

#[cfg(not(any(test, feature = "fixture")))]
#[expect(
    clippy::cfg_not_test,
    reason = "holds are timed in the test and fixture builds only; elsewhere a hold is a unit value"
)]
impl Hold {
    fn begin() -> Hold {
        Hold
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Catalog;
    use crate::test_support::versions;
    use pg_model::rules::PathRules;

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
        assert_eq!(tx.execute("INSERT INTO t (x) VALUES (1)", []).unwrap(), 1);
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

    /// The `since` of a holder text (`held by pulse N since X ms, …`) whose pulse is `serial`, if the text is one.
    fn holder_since(text: &str, serial: u64) -> Option<u64> {
        let prefix = format!("held by pulse {serial} since ");
        text.strip_prefix(prefix.as_str())?.split(" ms").next()?.parse().ok()
    }

    /// The holder registry while a write waits. A first catalog's write transaction holds the lock; a second catalog on the
    /// same file waits for it on its own thread. Both are in this process, so the waiter waits at the file's write gate
    /// (`catalog.tx.gate`), parked for the write lock. While the waiter waits, the registry names the first transaction's
    /// holder: its pulse, the time its hold began, and the span it began in. The waiter's wait is one occurrence on its
    /// scope's gate tally. When the first transaction ends, the waiter begins and is named in its turn, and the name goes
    /// when its transaction does. The handshakes are channels, each received with a bound; nothing here sleeps for
    /// correctness.
    #[test]
    fn a_write_transaction_names_its_holder_while_it_holds_the_lock() {
        use std::sync::mpsc;

        let ((), records) = pg_testkit::capture(|| {
            let dir = pg_testkit::run_folder("scratch_catalog", "write-holder").unwrap();
            let path = dir.join("catalog.sqlite");
            let first = Catalog::prepare(&path, versions(), PathRules::Windows).unwrap();
            let second = Catalog::open(&path, PathRules::Windows, crate::role::Role::Keeper).unwrap();
            second.set_busy_timeout(Duration::ZERO).unwrap();
            let key = first.conn.path().unwrap_or_default().to_string();
            let named = || {
                pg_span::write_lock_holders().into_iter().find(|(db, _)| db.as_str() == key.as_str()).map(|(_, h)| h)
            };
            assert_eq!(named(), None, "no transaction, no holder");

            // The waiter's span: its tally scope is where its wait is counted.
            let scope = pg_span::pg_span!(tracing::Level::INFO, "pass.write-wait", tally_scope = true);
            let waiter_scope = scope.clone();
            let (waiting_tx, waiting_rx) = mpsc::channel::<u64>();
            let (begun_tx, begun_rx) = mpsc::channel::<u64>();
            let (release_tx, release_rx) = mpsc::channel::<()>();

            // The holder begins in a span of its own, which its holder text names.
            let holder_span = tracing::info_span!("test.write-holder");
            let before = pg_span::mono_ms();
            let holder = holder_span.in_scope(|| write_transaction(&first.conn).unwrap());
            let after = pg_span::mono_ms();
            let me = pg_span::current().expect("the test thread has a pulse").serial();

            std::thread::scope(|s| {
                let waiter_thread = s.spawn(move || {
                    let _entered = waiter_scope.enter();
                    let _patience = wait_for_writers(Patience {
                        stop: Arc::new(AtomicBool::new(false)),
                        until: Instant::now() + Duration::from_secs(30),
                    });
                    let serial = pg_span::current().map_or(0, |pulse| pulse.serial());
                    waiting_tx.send(serial).unwrap();
                    let tx = write_transaction(&second.conn).expect("the waiter begins once the holder lets go");
                    begun_tx.send(serial).unwrap();
                    // Holds its transaction until the test has read the registry and sent the release. A test that ends
                    // without sending it panics here, and the scope with it.
                    release_rx.recv().expect("the test sends the release");
                    drop(tx);
                });

                let waiting = waiting_rx.recv_timeout(Duration::from_secs(30)).expect("the waiter reached its write");
                // In the gate's line, the waiter is parked for the write lock: a wait by design, not a stall.
                let parked = || {
                    pg_span::snapshot().iter().any(|pulse| {
                        pulse.serial() == waiting && pulse.is_parked() && pulse.wait_reason() == Some(WRITE_LOCK_WAIT)
                    })
                };
                pg_testkit::wait_until(Duration::from_secs(30), || "the waiter to park for the write lock", &parked);
                let text = named().expect("the registry names the holder while it holds the lock");
                assert!(
                    holder_since(&text, me).is_some_and(|since| before <= since && since <= after),
                    "{text}: the hold began between {before} and {after} ms"
                );
                assert!(text.contains(", span test.write-holder"), "{text}: the span the hold began in");
                assert!(begun_rx.try_recv().is_err(), "the waiter does not begin while the holder holds the lock");

                drop(holder);
                let waiter = begun_rx.recv_timeout(Duration::from_secs(30)).expect("the waiter begins");
                assert_ne!(waiter, me, "the waiter is another thread");
                assert!(!parked(), "the waiter is no longer parked once it begins");
                let gate = pg_span::tally_handle(&scope, CLASS_TX_GATE).totals().expect("the scope tallies its waits");
                assert_eq!(gate.count, 1, "one wait at the gate, however long: {gate:?}");
                assert!(gate.total_ms > 0.0, "the wait at the gate took time: {gate:?}");
                let busy = pg_span::tally_handle(&scope, CLASS_TX_BUSY).totals().expect("the scope tallies its waits");
                assert_eq!(busy.count, 1, "one begin, with the gate's turn taken: {busy:?}");
                let text = named().expect("the waiter's transaction is named");
                assert!(holder_since(&text, waiter).is_some(), "{text}");
                release_tx.send(()).unwrap();
                waiter_thread.join().unwrap();
            });
            assert_eq!(named(), None, "the name goes with the waiter's transaction");
        });
        assert!(
            records.iter().any(|r| r.kind == pg_testkit::Kind::Close && r.name == "test.write-holder"),
            "the holder's span closed in the capture"
        );
    }

    /// A lock the gate does not see (a connection outside the catalog's transactions, as another process's would be) is
    /// waited for in the busy loop: the wait is `catalog.tx.busy`, while the gate's turn came at once. The holder is a raw
    /// `BEGIN IMMEDIATE`, released after a pause the waiter's patience outlasts.
    #[test]
    fn a_lock_the_gate_does_not_see_is_waited_for_as_busy() {
        let ((), records) = pg_testkit::capture(|| {
            let (_setup, holder, mine) = two_connections("write-busy-split");
            holder.execute_batch("BEGIN IMMEDIATE").unwrap();
            let scope = pg_span::pg_span!(tracing::Level::INFO, "pass.write-busy", tally_scope = true);
            let entered = scope.enter();
            let releaser = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(150));
                holder.execute_batch("COMMIT").unwrap();
            });
            let _patience = wait_for_writers(Patience {
                stop: Arc::new(AtomicBool::new(false)),
                until: Instant::now() + Duration::from_secs(30),
            });
            let tx = write_transaction(&mine).unwrap();
            assert_eq!(tx.execute("INSERT INTO t (x) VALUES (1)", []).unwrap(), 1);
            tx.commit().unwrap();
            drop(entered);
            releaser.join().unwrap();
            let totals =
                |class| pg_span::tally_handle(&scope, class).totals().expect("the scope tallies the transaction");
            let (gate, busy, hold, commit) =
                (totals(CLASS_TX_GATE), totals(CLASS_TX_BUSY), totals(CLASS_TX_HOLD), totals(CLASS_TX_COMMIT));
            assert_eq!((gate.count, busy.count, hold.count, commit.count), (1, 1, 1, 1), "one of each per transaction");
            assert!(busy.total_ms >= 100.0, "the wait for the lock is the busy one: {busy:?}");
            assert!(gate.total_ms < busy.total_ms, "the gate's turn came at once: {gate:?} against {busy:?}");
        });
        assert!(
            records.iter().any(|r| r.kind == pg_testkit::Kind::Close && r.name == "pass.write-busy"),
            "the scope's span closed in the capture"
        );
    }

    /// A checkpoint is recorded as `catalog.checkpoint`, with its caller, its mode and SQLite's row, and the log's size
    /// before it; a truncate's record says the log file is empty after it.
    #[test]
    fn a_checkpoint_is_recorded_with_its_caller_and_its_row() {
        let ((), records) = pg_testkit::capture(|| {
            let (_setup, _holder, mine) = two_connections("checkpoint-record");
            for i in 0..20 {
                assert_eq!(mine.execute("INSERT INTO t (x) VALUES (?1)", [i]).unwrap(), 1);
            }
            let done = checkpoint(&mine, CheckpointMode::Passive, "test.checkpoint-record").unwrap();
            assert!(!done.busy && done.log_frames > 0 && done.ckpt_frames == done.log_frames, "{done:?}");
            checkpoint_truncate_by(&mine, "test.checkpoint-record").unwrap();
        });
        let ours: Vec<_> = records
            .iter()
            .filter(|r| r.field("message") == Some("catalog.checkpoint"))
            .filter(|r| r.field("caller") == Some("test.checkpoint-record"))
            .collect();
        assert_eq!(ours.len(), 2, "{records:?}");
        let passive = ours.first().unwrap();
        assert_eq!(passive.level, tracing::Level::INFO, "the log held frames");
        assert_eq!(passive.field("mode"), Some("passive"));
        assert_eq!(passive.field("busy"), Some("false"));
        assert_eq!(passive.field("log_frames"), passive.field("ckpt_frames"));
        assert!(passive.field("wal_bytes_before").and_then(|b| b.parse::<u64>().ok()).is_some_and(|b| b > 0));
        let truncate = ours[1];
        assert_eq!(truncate.field("mode"), Some("truncate"));
        assert_eq!(truncate.field("wal_bytes_after"), Some("0"));
    }

    /// A truncate that moved every frame but could not empty the log, because a reader still held its snapshot (one
    /// taken after every write), is a merge: SQLite says `busy`, yet the file holds every change (the close of 2026-12-09:
    /// `ckpt_frames == log_frames`, reported as not merged). A reader whose snapshot is older keeps frames back, and that
    /// is still not a merge.
    #[test]
    fn a_truncate_that_moved_every_frame_is_a_merge_though_a_reader_kept_the_log() {
        let ((), records) = pg_testkit::capture(|| {
            let (_setup, reader, mine) = two_connections("checkpoint-busy-merged");
            for i in 0..20 {
                assert_eq!(mine.execute("INSERT INTO t (x) VALUES (?1)", [i]).unwrap(), 1);
            }
            reader.execute_batch("BEGIN; SELECT count(*) FROM t;").unwrap();
            let done = checkpoint(&mine, CheckpointMode::Truncate, "test.busy-merged").unwrap();
            assert!(done.busy && done.log_frames > 0 && done.frames_left() == 0, "{done:?}");
            assert!(merged(&done));
            checkpoint_truncate_by(&mine, "test.busy-merged").expect("every frame is in the file: a merge");
            reader.execute_batch("COMMIT").unwrap();

            // The reader's snapshot comes before the writes now: the frames after it stay in the log.
            reader.execute_batch("BEGIN; SELECT count(*) FROM t;").unwrap();
            for i in 0..20 {
                assert_eq!(mine.execute("INSERT INTO t (x) VALUES (?1)", [i]).unwrap(), 1);
            }
            let err = checkpoint_truncate_by(&mine, "test.busy-merged").unwrap_err();
            assert!(matches!(err, Error::WalNotMerged { .. }), "{err}");
            reader.execute_batch("COMMIT").unwrap();
        });
        assert!(
            records.iter().any(|r| r.field("caller") == Some("test.busy-merged")),
            "the merge was recorded with its caller"
        );
    }

    /// A truncate's record is `info` even when it found the log empty: the close's result is in the log at the level the
    /// app writes, where a passive checkpoint that found nothing stays `debug`.
    #[test]
    fn a_truncate_is_recorded_at_info_when_the_log_was_empty() {
        let ((), records) = pg_testkit::capture(|| {
            let (_setup, _holder, mine) = two_connections("checkpoint-empty-truncate");
            // The table's creation is in the log: a first truncate empties it.
            checkpoint_truncate_by(&mine, "test.empty-first").unwrap();
            checkpoint_truncate_by(&mine, "test.empty-truncate").unwrap();
            let passive = checkpoint(&mine, CheckpointMode::Passive, "test.empty-truncate").unwrap();
            assert_eq!(passive.log_frames, 0, "the log is empty: the passive checkpoint finds nothing");
        });
        let ours: Vec<_> = records
            .iter()
            .filter(|r| r.field("message") == Some("catalog.checkpoint"))
            .filter(|r| r.field("caller") == Some("test.empty-truncate"))
            .collect();
        assert_eq!(ours.len(), 2, "{records:?}");
        let (truncate, passive) = (ours[0], ours[1]);
        assert_eq!((truncate.field("mode"), truncate.field("log_frames")), (Some("truncate"), Some("0")));
        assert_eq!(truncate.level, tracing::Level::INFO, "the truncate's outcome is said");
        assert_eq!((passive.field("mode"), passive.level), (Some("passive"), tracing::Level::DEBUG));
    }

    /// The caller of a record whose caller did not say is the current span's name, and `unnamed` outside every span.
    #[test]
    fn the_caller_here_is_the_current_span() {
        let ((), records) = pg_testkit::capture(|| {
            assert_eq!(caller_here(), "unnamed");
            let span = tracing::info_span!("test.caller-here");
            assert_eq!(span.in_scope(caller_here), "test.caller-here");
        });
        assert!(
            records.iter().any(|r| r.kind == pg_testkit::Kind::Close && r.name == "test.caller-here"),
            "the span closed in the capture"
        );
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
        assert_eq!(tx.execute("INSERT INTO t (x) VALUES (1)", []).unwrap(), 1);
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

    /// The gate gives its turns in arrival order. Eight threads queue behind a holder one at a time: each is in the line
    /// (its ticket taken) before the next is spawned, so the line's order is the spawn order, and the gate must pass in it.
    #[test]
    fn the_gate_gives_its_turns_in_arrival_order() {
        let dir = pg_testkit::run_folder("scratch_catalog", "gate-fifo").unwrap();
        let path = dir.join("catalog.sqlite");
        let open = || Connection::open(&path).unwrap();
        let holder_conn = open();
        let key = holder_conn.path().unwrap().to_string();
        let held = take_turn(&holder_conn).unwrap().expect("a file-backed catalog has a gate");
        let queued = || GATES.lock().unwrap().get(&key).map_or(0, |g| lock_line(&g.line).next_ticket);
        let order = Arc::new(Mutex::new(Vec::new()));
        let open = &open;
        std::thread::scope(|s| {
            let mut threads = Vec::new();
            for i in 0..8u64 {
                let order = order.clone();
                threads.push(s.spawn(move || {
                    let conn = open();
                    let turn = take_turn(&conn).unwrap().expect("a turn");
                    order.lock().unwrap().push(i);
                    drop(turn);
                }));
                // The holder took ticket 0, so thread i's ticket is the (i + 2)th count once it is in the line.
                let deadline = Instant::now() + Duration::from_secs(10);
                while queued() < i + 2 {
                    assert!(Instant::now() < deadline, "thread {i} never reached the line");
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            drop(held);
            for thread in threads {
                thread.join().unwrap();
            }
        });
        assert_eq!(*order.lock().unwrap(), (0..8).collect::<Vec<u64>>());
    }

    /// A write on the thread that holds its file's gate passes the gate (it would otherwise wait for itself) and meets the
    /// SQLite lock as before: at once with no busy timeout, and not after the gate's own wait (which is the busy timeout).
    #[test]
    fn a_nested_write_on_the_holding_thread_does_not_deadlock() {
        let (_setup, _holder, mine) = two_connections("gate-nested");
        let other = Connection::open(mine.path().unwrap()).unwrap();
        other.busy_timeout(Duration::ZERO).unwrap();
        let outer = write_transaction(&mine).unwrap();
        let began = Instant::now();
        assert!(write_transaction(&other).is_err(), "the nested write meets the SQLite lock");
        assert!(began.elapsed() < Duration::from_secs(2), "it fails at once: it did not wait for its own gate");
        drop(outer);
        drop(write_transaction(&other).expect("with the outer transaction gone, the nested write begins"));
    }

    /// A loop of writes on one connection does not starve a second connection on the same file: the second one's turns
    /// come in line, so each of its writes begins within a short wait while the loop runs.
    #[test]
    fn a_second_connection_is_not_starved_by_a_loop_of_writes() {
        let (_setup, looping, waiting) = two_connections("gate-starve");
        let stop = AtomicBool::new(false);
        let stop_ref = &stop;
        // The loop also ends at a deadline, so a failed assertion below cannot hang the scope's join.
        let deadline = Instant::now() + Duration::from_secs(60);
        std::thread::scope(|s| {
            let looper = s.spawn(move || {
                while !stop_ref.load(Ordering::SeqCst) && Instant::now() < deadline {
                    let tx = write_transaction(&looping).unwrap();
                    assert_eq!(tx.execute("INSERT INTO t (x) VALUES (1)", []).unwrap(), 1);
                    tx.commit().unwrap();
                }
            });
            let _patience = wait_for_writers(Patience {
                stop: Arc::new(AtomicBool::new(false)),
                until: Instant::now() + Duration::from_secs(60),
            });
            for _ in 0..20 {
                let began = Instant::now();
                let tx = write_transaction(&waiting).expect("the second connection begins");
                assert!(began.elapsed() < Duration::from_secs(5), "the wait was {:?}", began.elapsed());
                assert_eq!(tx.execute("INSERT INTO t (x) VALUES (2)", []).unwrap(), 1);
                tx.commit().unwrap();
            }
            stop_ref.store(true, Ordering::SeqCst);
            looper.join().unwrap();
        });
    }
}
