//! Batched writes. A writer that makes many small writes in a loop runs them through a [`WriteBatch`]: it opens one write
//! transaction for them when the first one comes, and commits it in bounded pieces, so no transaction holds the write lock
//! for long or puts an unbounded run of pages in the WAL (D18).
//!
//! A batch commits when any of its three limits is reached, checked after each write: its row limit, its age
//! ([`MAX_AGE`]), or the frame budget ([`FRAME_BUDGET`] over the page size). The pages count is taken at every
//! [`FLUSH_EVERY`] rows: the connection's dirty pages are flushed to the WAL, and the pages the cache wrote since the last
//! count are added. That count over-counts (a spill is counted as a frame too), so a batch commits early, never late.
//! Between two counts a batch writes at most `FLUSH_EVERY * PAGES_PER_ROW` pages, so one commit's frames are at most
//! `F + 64·P` pages ([`WriteBatch::page_bound`]).
//!
//! The limits are checked when a write runs or the batch is flushed, not on a timer: a caller that pauses between writes
//! keeps its open transaction (and its turn at the write gate) through the pause, so it flushes before any long pause.
//!
//! Before a batch's transaction begins, the WAL is held under [`WAL_CEILING`] (D18). A foreground batch (a user's write)
//! is exempt: nothing a user is waiting for waits for a checkpoint.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use pg_dbfile::CheckpointMode;
use pg_model::bytes::ByteUnits;
use pg_sqlite::{cache_writes, flush_cache, wal_frames};
use rusqlite::{Connection, Transaction};

use crate::error::{Error, Result};
use crate::transaction::{WriteTx, checkpoint, patience_stop, write_transaction};

/// F: the bytes one batch's transaction may write to the WAL before it commits. The page count it stands for is this over
/// the page size.
pub(crate) const FRAME_BUDGET: u64 = 16 * u64::MIB;
/// P: the pages a driving row writes at most, with its indexes and triggers. Pinned at 40, the value at which the bound
/// `F + 64·P` pages comes to the 26 MiB of plan §1.4 at 4 KiB pages; the census of step 3.8 is to confirm it.
pub(crate) const PAGES_PER_ROW: u64 = 40;
/// The driving rows between two counts of the pages written (a flush and a read of the cache's write count).
const FLUSH_EVERY: u64 = 64;
/// The age a batch's transaction may reach before its next write commits it.
const MAX_AGE: Duration = Duration::from_millis(250);
/// The WAL ceiling (D18): a batch's transaction begins only while the WAL is under it, a checkpoint making room first.
pub(crate) const WAL_CEILING: u64 = 512 * u64::MIB;
/// The busy budget of the RESTART checkpoint that follows the PASSIVE one.
const RESTART_BUSY: Duration = Duration::from_millis(50);
/// The pause after a ceiling checkpoint whose RESTART was busy, which lets the readers in its way finish.
const RESTART_PAUSE: Duration = Duration::from_millis(100);
/// The sizes of SQLite's WAL file header and of each frame's header, in bytes.
const WAL_HEADER: u64 = 32;
const WAL_FRAME_HEADER: u64 = 24;

/// A batch of writes to one catalog connection, committed in bounded transactions (the module's docs).
///
/// [`WriteBatch::with`] runs one write, which is one driving row. [`WriteBatch::commits`] counts the commits made so far, so a
/// caller that records progress only once it is committed can tell that a commit happened. [`WriteBatch::flush`] commits
/// the open tail. Dropping a batch with a tail open rolls the tail back, so a caller flushes before it drops the batch.
pub struct WriteBatch<'c> {
    conn: &'c Connection,
    row_limit: u64,
    foreground: bool,
    open: Option<Open<'c>>,
    commits: u64,
}

/// A batch's open transaction and its counts. `with` owns it while a write runs, so an error drops it, and dropping the
/// transaction rolls it back.
struct Open<'c> {
    tx: WriteTx<'c>,
    began: Instant,
    rows: u64,
    /// The pages this transaction has written to the WAL, as counted at the flushes.
    pages: u64,
    /// The cache's write count at the last count (its value at the begin before the first).
    cache_mark: u32,
    /// The pages this transaction may write before it commits: [`FRAME_BUDGET`] over the page size.
    budget: u64,
}

impl<'c> WriteBatch<'c> {
    /// A batch on `conn` that commits after `row_limit` writes. `foreground` marks a user's write, which the WAL ceiling does
    /// not hold back (D18).
    pub fn new(conn: &'c Connection, row_limit: usize, foreground: bool) -> WriteBatch<'c> {
        WriteBatch { conn, row_limit: u64::try_from(row_limit).unwrap_or(u64::MAX), foreground, open: None, commits: 0 }
    }

    /// Runs one write (one driving row) in the batch's open transaction, which begins now if none is open, and commits the
    /// transaction when a limit is reached. An error from `write` rolls the open transaction back: the batch's writes since
    /// its last commit are lost, and the error says so. The batch stays usable, and its next write begins a new transaction.
    pub fn with<T, E>(&mut self, write: impl FnOnce(&Transaction<'c>) -> std::result::Result<T, E>) -> Result<T>
    where
        Error: From<E>,
    {
        let mut open = match self.open.take() {
            Some(open) => open,
            None => Open::start(self.conn, self.foreground)?,
        };
        let value = write(&open.tx)?;
        open.rows += 1;
        if open.rows.is_multiple_of(FLUSH_EVERY) {
            open.count()?;
        }
        if open.rows >= self.row_limit || open.began.elapsed() >= MAX_AGE || open.pages >= open.budget {
            open.tx.commit()?;
            self.commits += 1;
        } else {
            self.open = Some(open);
        }
        Ok(value)
    }

    /// Commits the open transaction, if one is open, with the writes it holds. The batch stays usable.
    pub fn flush(&mut self) -> Result<()> {
        if let Some(open) = self.open.take() {
            open.tx.commit()?;
            self.commits += 1;
        }
        Ok(())
    }

    /// The commits this batch has made so far.
    pub fn commits(&self) -> u64 {
        self.commits
    }

    /// The most pages one commit of this batch can hold, at its catalog's page size: `F / page + 64·P` (D18).
    pub fn page_bound(&self) -> Result<u64> {
        Ok(FRAME_BUDGET / page_size(self.conn)? + FLUSH_EVERY * PAGES_PER_ROW)
    }
}

impl<'c> Open<'c> {
    /// Begins a batch's transaction. Before it, unless the batch is foreground, the WAL is held under [`WAL_CEILING`]; the
    /// stop flag of this thread's patience, when it has one, ends that work early.
    fn start(conn: &'c Connection, foreground: bool) -> Result<Open<'c>> {
        let page = page_size(conn)?;
        let tx = if foreground { write_transaction(conn)? } else { background_transaction(conn)? };
        let cache_mark = cache_writes(conn)?;
        Ok(Open { tx, began: Instant::now(), rows: 0, pages: 0, cache_mark, budget: FRAME_BUDGET / page })
    }

    /// Flushes the dirty pages to the WAL, and adds the pages the cache wrote since the last count to this transaction's.
    fn count(&mut self) -> rusqlite::Result<()> {
        let conn: &Connection = &self.tx;
        flush_cache(conn)?;
        let now = cache_writes(conn)?;
        self.pages += u64::from(now.wrapping_sub(self.cache_mark));
        self.cache_mark = now;
        Ok(())
    }
}

/// Begins a background batch's write transaction on `conn`: the WAL held under [`WAL_CEILING`] first (D18), with the stop
/// flag of this thread's patience, when it has one, ending that work early. Every background writer begins its batches
/// here (a [`WriteBatch`] that is not foreground, the catalog's `Tx`, the pairing's pages, the sweep's marks), so a long
/// run of them, a walk's above all, keeps the WAL bounded: the lane checkpoints only at the end of its round. A write a
/// user waits for begins with `write_transaction` and is exempt.
pub(crate) fn background_transaction(conn: &Connection) -> Result<WriteTx<'_>> {
    let patience = patience_stop();
    let never = AtomicBool::new(false);
    hold_wal_under_ceiling(conn, ceiling(), patience.as_deref().unwrap_or(&never))?;
    Ok(write_transaction(conn)?)
}

/// The WAL ceiling the background batches hold: [`WAL_CEILING`], or a test's own on its thread (`with_ceiling`, in test
/// builds only), or a probe's for the process (`PROBE_CEILING`, where `fixture` is built).
fn ceiling() -> u64 {
    #[cfg(test)]
    if let Some(ceiling) = TEST_CEILING.get() {
        return ceiling;
    }
    #[cfg(any(test, feature = "fixture"))]
    {
        let probe = PROBE_CEILING.load(std::sync::atomic::Ordering::Relaxed);
        if probe != 0 {
            return probe;
        }
    }
    WAL_CEILING
}

/// A probe's WAL ceiling for the whole process, in bytes (0: [`WAL_CEILING`]): `fixture::set_wal_ceiling`. Built where
/// `fixture` is (`cfg(any(test, feature = "fixture"))`), so its one writer always has it.
#[cfg(any(test, feature = "fixture"))]
pub(crate) static PROBE_CEILING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(test)]
thread_local! {
    static TEST_CEILING: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Runs `f` with the background batches of this thread holding the WAL under `ceiling` bytes, not [`WAL_CEILING`]: a test
/// of which writers hold it, without writing half a gigabyte.
#[cfg(test)]
pub(crate) fn with_ceiling<T>(ceiling: u64, f: impl FnOnce() -> T) -> T {
    let before = TEST_CEILING.replace(Some(ceiling));
    let out = f();
    TEST_CEILING.set(before);
    out
}

/// Holds the WAL of `conn` under `ceiling` bytes before a batch begins (D18). Over it: a PASSIVE checkpoint, then a RESTART
/// with [`RESTART_BUSY`] as its busy budget (the connection's own budget comes back after it), then, when the RESTART was
/// busy (a reader held frames it could not wait out), a [`RESTART_PAUSE`] for that reader to finish. A RESTART that was
/// not busy left no reader to wait for, so no pause: every ceiling hit paid it before (FAST_FIRST_IMPORT_PLAN, 1.4.6).
/// `stop` is checked before each step, and a set flag ends the work there.
///
/// The work over the ceiling is the span `catalog.wal_ceiling` (plan §3.1): the ceiling and the WAL's bytes when it was
/// found over it. Inside it, one event per checkpoint result (`passive_*`, `restart_*`: `busy`, `log_frames`,
/// `ckpt_frames`), one before the pause (`paused`), and one at the end (`wal_bytes_after`, and `stopped` when a stop cut
/// it short). Each of those events carries the span's `ceiling` too: a capture gives an event no span context, so the
/// work of two ceilings is told apart by it. Each checkpoint is also a `catalog.checkpoint` record (callers `catalog.wal_ceiling.passive` and
/// `.restart`), and the pause is parked (a wait by design, for the readers in the way).
pub(crate) fn hold_wal_under_ceiling(conn: &Connection, ceiling: u64, stop: &AtomicBool) -> Result<()> {
    let stopped = || stop.load(Ordering::SeqCst);
    if stopped() {
        return Ok(());
    }
    let page = page_size(conn)?;
    let frames = u64::from(wal_frames(conn)?);
    let wal_bytes = WAL_HEADER + frames * (page + WAL_FRAME_HEADER);
    if wal_bytes <= ceiling {
        return Ok(());
    }
    let span = pg_span::pg_span!(tracing::Level::INFO, "catalog.wal_ceiling", ceiling, wal_bytes,);
    let _entered = span.enter();
    let ended = |stopped_at: Option<&str>| {
        let wal_bytes_after = pg_dbfile::wal_bytes(conn);
        match stopped_at {
            Some(at) => tracing::info!(ceiling, wal_bytes_after, stopped = at, "catalog.wal_ceiling.stopped"),
            None => tracing::info!(ceiling, wal_bytes_after, "catalog.wal_ceiling.done"),
        }
    };
    let passive = checkpoint(conn, CheckpointMode::Passive, "catalog.wal_ceiling.passive")?;
    tracing::info!(
        ceiling,
        passive_busy = passive.busy,
        passive_log_frames = passive.log_frames,
        passive_ckpt_frames = passive.ckpt_frames,
        "catalog.wal_ceiling.passive_result"
    );
    if stopped() {
        ended(Some("after the passive checkpoint"));
        return Ok(());
    }
    conn.busy_timeout(RESTART_BUSY)?;
    let restart = checkpoint(conn, CheckpointMode::Restart, "catalog.wal_ceiling.restart");
    conn.busy_timeout(pg_dbfile::BUSY_TIMEOUT)?;
    let restart = restart?;
    tracing::info!(
        ceiling,
        restart_busy = restart.busy,
        restart_log_frames = restart.log_frames,
        restart_ckpt_frames = restart.ckpt_frames,
        "catalog.wal_ceiling.restart_result"
    );
    if stopped() {
        ended(Some("after the restart checkpoint"));
        return Ok(());
    }
    tracing::info!(ceiling, paused = restart.busy, "catalog.wal_ceiling.pause");
    if restart.busy {
        let _parked = pg_span::parked_for("wal ceiling pause");
        std::thread::sleep(RESTART_PAUSE);
    }
    ended(None);
    Ok(())
}

/// The page size of `conn`'s database, in bytes (`PRAGMA page_size`).
fn page_size(conn: &Connection) -> rusqlite::Result<u64> {
    let size: i64 = conn.query_row("PRAGMA page_size", [], |row| row.get(0))?;
    Ok(u64::try_from(size).unwrap_or(4096).max(1))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    /// A catalog-style file with a table of rows, its settings applied as a catalog's are.
    fn file_with_rows(name: &str) -> (PathBuf, Connection) {
        let dir = pg_testkit::run_folder("scratch_catalog", name).unwrap();
        let path = dir.join("catalog.sqlite");
        let conn = Connection::open(&path).unwrap();
        crate::schema::apply_settings(&conn).unwrap();
        conn.execute_batch("CREATE TABLE t (x INTEGER, pad BLOB);").unwrap();
        (path, conn)
    }

    /// The rows another connection sees: only the committed ones.
    fn rows_seen(path: &Path) -> i64 {
        Connection::open(path).unwrap().query_row("SELECT count(*) FROM t", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn a_batch_commits_at_its_row_limit_and_flush_commits_the_tail() {
        let (path, conn) = file_with_rows("batch-rows");
        let mut batch = WriteBatch::new(&conn, 3, true);
        for i in 0..2 {
            batch.with(|tx| tx.execute("INSERT INTO t (x) VALUES (?1)", [i]).map(drop)).unwrap();
        }
        assert_eq!((batch.commits(), rows_seen(&path)), (0, 0), "two rows, under the limit: nothing committed");
        batch.with(|tx| tx.execute("INSERT INTO t (x) VALUES (2)", []).map(drop)).unwrap();
        assert_eq!((batch.commits(), rows_seen(&path)), (1, 3), "the third row reaches the limit: committed");
        batch.with(|tx| tx.execute("INSERT INTO t (x) VALUES (3)", []).map(drop)).unwrap();
        batch.flush().unwrap();
        assert_eq!((batch.commits(), rows_seen(&path)), (2, 4), "the tail is committed by flush");
    }

    #[test]
    fn a_batch_commits_when_its_transaction_is_old() {
        let (path, conn) = file_with_rows("batch-age");
        let mut batch = WriteBatch::new(&conn, 1_000_000, true);
        batch.with(|tx| tx.execute("INSERT INTO t (x) VALUES (1)", []).map(drop)).unwrap();
        assert_eq!(batch.commits(), 0, "a young transaction is not committed");
        std::thread::sleep(MAX_AGE + Duration::from_millis(50));
        batch.with(|tx| tx.execute("INSERT INTO t (x) VALUES (2)", []).map(drop)).unwrap();
        assert_eq!(batch.commits(), 1, "past its age, the next write commits it");
        assert_eq!(rows_seen(&path), 2);
    }

    /// A 1 MiB row dirties 256 pages at 4 KiB, so 64 rows write about the 16 MiB budget. The count runs at the 64th row, so
    /// that is where the commit can first come. (On a very slow disk the age limit can commit earlier: the assertion allows it.)
    #[test]
    fn a_batch_commits_at_the_frame_budget() {
        let (path, conn) = file_with_rows("batch-frames");
        let mut batch = WriteBatch::new(&conn, 1_000_000, true);
        let blob = vec![7u8; usize::MIB];
        for _ in 0..FLUSH_EVERY {
            batch.with(|tx| tx.execute("INSERT INTO t (pad) VALUES (?1)", [&blob]).map(drop)).unwrap();
        }
        assert!(batch.commits() >= 1, "the 64th row counts the frames past the budget, and commits");
        batch.flush().unwrap();
        assert_eq!(rows_seen(&path), FLUSH_EVERY.cast_signed(), "every row is committed");
    }

    #[test]
    fn a_failed_write_rolls_the_open_batch_back_and_leaves_no_transaction() {
        let (path, conn) = file_with_rows("batch-error");
        let mut batch = WriteBatch::new(&conn, 1_000_000, true);
        batch.with(|tx| tx.execute("INSERT INTO t (x) VALUES (1)", []).map(drop)).unwrap();
        let failed = batch.with(|tx| tx.execute("INSERT INTO no_such_table (x) VALUES (2)", []).map(drop));
        assert!(failed.is_err());
        assert!(conn.is_autocommit(), "no transaction is left open");
        assert_eq!(rows_seen(&path), 0, "the open batch's earlier row went with the rollback");
        batch.with(|tx| tx.execute("INSERT INTO t (x) VALUES (3)", []).map(drop)).unwrap();
        batch.flush().unwrap();
        assert_eq!(rows_seen(&path), 1, "the batch stays usable after an error");
    }

    #[test]
    fn the_page_bound_is_the_frame_budget_plus_the_flush_cadence() {
        let (_path, conn) = file_with_rows("batch-bound");
        let batch = WriteBatch::new(&conn, 1, true);
        let page = page_size(&conn).unwrap();
        assert_eq!(batch.page_bound().unwrap(), FRAME_BUDGET / page + FLUSH_EVERY * PAGES_PER_ROW);
        assert!(batch.page_bound().unwrap() * page <= 27 * u64::MIB, "about 26 MiB at 4 KiB pages");
    }

    /// A set stop flag ends the ceiling's work before its checkpoints and pause. Clear, over a zero ceiling, the work runs
    /// (a PASSIVE and a RESTART checkpoint, then the pause, a reader being in the RESTART's way).
    #[test]
    fn the_wal_ceiling_honours_its_stop_flag() {
        let (path, conn) = file_with_rows("batch-ceiling");
        let reader = Connection::open(&path).unwrap();
        reader.execute_batch("BEGIN; SELECT count(*) FROM t").unwrap();
        assert_eq!(conn.execute("INSERT INTO t (x) VALUES (1)", []).unwrap(), 1);
        let stop = AtomicBool::new(true);
        let began = Instant::now();
        hold_wal_under_ceiling(&conn, 0, &stop).unwrap();
        assert!(began.elapsed() < RESTART_PAUSE, "a set flag ends the work before the pause");
        stop.store(false, Ordering::SeqCst);
        let began = Instant::now();
        hold_wal_under_ceiling(&conn, 0, &stop).unwrap();
        assert!(began.elapsed() >= RESTART_PAUSE, "clear, over the ceiling: the checkpoints run and pause");
        reader.execute_batch("COMMIT").unwrap();
    }

    /// The pause follows only a RESTART that was busy: with no reader in its way the work ends at its checkpoints (its
    /// events say it did not pause); with a reader holding its snapshot, the RESTART can't finish within its budget, and
    /// the pause lets the reader end.
    #[test]
    fn the_wal_ceiling_pauses_only_after_a_busy_restart() {
        let (path, conn) = file_with_rows("batch-ceiling-pause");
        let never = AtomicBool::new(false);
        // Ceilings no other test uses, so this test's spans are told apart from other threads' (the capture takes all).
        let (alone, in_the_way) = (2, 3);
        let ((), records) = pg_testkit::capture(|| {
            assert_eq!(conn.execute("INSERT INTO t (x) VALUES (1)", []).unwrap(), 1);
            hold_wal_under_ceiling(&conn, alone, &never).unwrap();
            let reader = Connection::open(&path).unwrap();
            reader.execute_batch("BEGIN; SELECT count(*) FROM t").unwrap();
            assert_eq!(conn.execute("INSERT INTO t (x) VALUES (2)", []).unwrap(), 1);
            let began = Instant::now();
            hold_wal_under_ceiling(&conn, in_the_way, &never).unwrap();
            assert!(began.elapsed() >= RESTART_PAUSE, "a reader in the way: the busy restart pauses");
            reader.execute_batch("COMMIT").unwrap();
        });
        // The restart's result and the pause are events inside the span, each with its ceiling.
        let event_at = |ceiling: u64, message: &str, field: &str| -> Option<String> {
            let ceiling = ceiling.to_string();
            records
                .iter()
                .filter(|r| r.kind == pg_testkit::Kind::Event)
                .find(|r| r.field("ceiling") == Some(ceiling.as_str()) && r.field("message") == Some(message))
                .and_then(|r| r.field(field).map(str::to_string))
        };
        let (restart, pause) = ("catalog.wal_ceiling.restart_result", "catalog.wal_ceiling.pause");
        assert_eq!(event_at(alone, restart, "restart_busy").as_deref(), Some("false"));
        assert_eq!(event_at(alone, pause, "paused").as_deref(), Some("false"), "no reader in the way: no pause");
        assert_eq!(event_at(in_the_way, restart, "restart_busy").as_deref(), Some("true"));
        assert_eq!(event_at(in_the_way, pause, "paused").as_deref(), Some("true"));
    }

    /// The work over the ceiling is the span `catalog.wal_ceiling`, with the bytes it found, each checkpoint's row and the
    /// bytes after; a WAL under the ceiling opens no span.
    #[test]
    fn the_wal_ceiling_records_its_checkpoints_in_its_span() {
        let (_path, conn) = file_with_rows("batch-ceiling-span");
        assert_eq!(conn.execute("INSERT INTO t (x) VALUES (1)", []).unwrap(), 1);
        let never = AtomicBool::new(false);
        // Ceilings no other test uses, so the records of other threads' ceilings (the capture takes every thread's) are
        // told apart: a high one the WAL is under, and a low one it is over.
        let (under, over) = (u64::MAX - 7, 1);
        let ((), records) = pg_testkit::capture(|| {
            hold_wal_under_ceiling(&conn, under, &never).unwrap();
            hold_wal_under_ceiling(&conn, over, &never).unwrap();
        });
        let spans_at = |ceiling: u64| -> Vec<&pg_testkit::Captured> {
            let ceiling = ceiling.to_string();
            records
                .iter()
                .filter(|r| r.kind == pg_testkit::Kind::Close && r.name == "catalog.wal_ceiling")
                .filter(|r| r.field("ceiling") == Some(ceiling.as_str()))
                .collect()
        };
        assert!(spans_at(under).is_empty(), "a WAL under its ceiling opens no span");
        let spans = spans_at(over);
        assert_eq!(spans.len(), 1, "{spans:?}");
        let span = spans.first().unwrap();
        assert!(span.field("wal_bytes").and_then(|b| b.parse::<u64>().ok()).is_some_and(|b| b > 0), "{span:?}");
        // The checkpoints, the pause and the end are events inside the span, each with its ceiling.
        let ceiling = over.to_string();
        let event = |message: &str, field: &str| -> Option<String> {
            records
                .iter()
                .filter(|r| r.kind == pg_testkit::Kind::Event)
                .find(|r| r.field("ceiling") == Some(ceiling.as_str()) && r.field("message") == Some(message))
                .and_then(|r| r.field(field).map(str::to_string))
        };
        let (passive, restart, pause, done) = (
            "catalog.wal_ceiling.passive_result",
            "catalog.wal_ceiling.restart_result",
            "catalog.wal_ceiling.pause",
            "catalog.wal_ceiling.done",
        );
        assert_eq!(event(passive, "passive_busy").as_deref(), Some("false"), "{span:?}");
        assert!(
            event(passive, "passive_log_frames").is_some() && event(restart, "restart_ckpt_frames").is_some(),
            "{span:?}"
        );
        assert!(event(done, "wal_bytes_after").is_some(), "{span:?}");
        assert_eq!(event(pause, "paused").as_deref(), Some("false"), "no reader in the way: {span:?}");
        assert_eq!(event(done, "stopped"), None, "{span:?}");
    }
}
