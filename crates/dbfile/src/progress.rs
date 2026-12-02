//! The progress handler every connection to a database file installs: the cancel check, and the statement ticks that show a
//! long statement moving.

use std::collections::BTreeMap;
use std::ffi::c_int;
#[cfg(feature = "instrumented")]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::Connection;

/// The virtual-machine steps between two calls of the handler: the granularity of the cancel check (microseconds of work).
const STEPS_PER_CALL: i32 = 1000;

/// Every this-many calls of the handler moves the thread's SQL counter (`pg_span::sql_tick`): 100 000 steps.
const CALLS_PER_TICK: u32 = 100;

/// Installs the progress handler on `conn`, which replaces any handler it had (SQLite allows one per connection). The
/// handler runs every 1000 virtual-machine steps. On every 100th call it ticks the calling thread's SQL counter, so a long
/// statement shows that it moves (the watchdog's `busy-in-sql` verdict reads it). When `cancel` is given and set, the
/// handler stops the statement, which then fails as interrupted.
pub fn install_progress(conn: &mut Connection, cancel: Option<Arc<AtomicBool>>) -> rusqlite::Result<()> {
    install_wal_hook(conn)?;
    let mut calls: u32 = 0;
    conn.progress_handler(
        STEPS_PER_CALL,
        Some(move || {
            calls = calls.wrapping_add(1);
            #[cfg(feature = "instrumented")]
            PROGRESS_CALLS.fetch_add(1, Ordering::Relaxed);
            if calls.is_multiple_of(CALLS_PER_TICK) {
                pg_span::sql_tick();
            }
            cancel.as_ref().is_some_and(|c| c.load(Ordering::SeqCst))
        }),
    )
}

/// The largest write-ahead log, in pages, that a commit has left on each database file. Keyed by the file's path: every
/// connection to a file shares its WAL. The map grows with the files opened, not with the library.
static WAL_HIGH: Mutex<BTreeMap<String, Arc<AtomicU32>>> = Mutex::new(BTreeMap::new());

/// The high-water slot of the file at `path`, made when the file is new.
fn high_water_of(path: &str) -> Arc<AtomicU32> {
    let mut map = WAL_HIGH.lock().unwrap_or_else(PoisonError::into_inner);
    map.entry(path.to_owned()).or_default().clone()
}

/// The largest write-ahead log, in pages, a commit has left on the database at `path` since the process started: 0 when no
/// connection to it has committed in WAL mode. The sampler of the verification harness reads it (plan §1.2, D18).
pub fn wal_high_water(path: &str) -> u32 {
    let map = WAL_HIGH.lock().unwrap_or_else(PoisonError::into_inner);
    map.get(path).map_or(0, |high| high.load(Ordering::Relaxed))
}

/// Records each commit's log size (SQLite's `nLog`, the pages the log holds) as the file's high-water. A connection with no
/// path (in memory) has no log to record.
fn install_wal_hook(conn: &mut Connection) -> rusqlite::Result<()> {
    let Some(path) = conn.path().filter(|p| !p.is_empty()).map(str::to_owned) else { return Ok(()) };
    let high = high_water_of(&path);
    conn.wal_hook(Some(move |_wal: &mut rusqlite::hooks::Wal, pages: c_int| {
        high.fetch_max(u32::try_from(pages).unwrap_or(0), Ordering::Relaxed);
        Ok(())
    }))
}

/// The progress calls every connection's handler has made since the process started: the step counter of the `instrumented`
/// build (plan §1.2). A test reads it to see a statement move.
#[cfg(feature = "instrumented")]
static PROGRESS_CALLS: AtomicU64 = AtomicU64::new(0);

/// The progress calls made so far (the `instrumented` build's step counter).
#[cfg(feature = "instrumented")]
pub fn progress_calls() -> u64 {
    PROGRESS_CALLS.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::functions::FunctionFlags;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// A commit in WAL mode leaves its log's size as the file's high-water, which any connection to the file reads back.
    #[test]
    fn a_commit_records_the_wal_high_water_of_its_file() {
        let dir = pg_testkit::run_folder("scratch_dbfile", "wal-high").unwrap();
        let path = dir.join("wal.sqlite");
        let path_text = path.to_str().unwrap().to_owned();
        let mut conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        install_progress(&mut conn, None).unwrap();
        conn.execute_batch("CREATE TABLE t(x INTEGER); INSERT INTO t VALUES (1), (2), (3);").unwrap();
        assert!(wal_high_water(&path_text) > 0, "a commit in WAL mode left its log recorded");
        assert_eq!(wal_high_water(&dir.join("never-opened.sqlite").to_string_lossy()), 0);
    }

    /// A long statement is stopped while the cancel flag is set, and runs to its end once the flag is cleared.
    #[test]
    fn cancel_stops_a_long_statement_until_it_is_cleared() {
        let mut conn = Connection::open_in_memory().unwrap();
        let cancel = Arc::new(AtomicBool::new(true));
        install_progress(&mut conn, Some(cancel.clone())).unwrap();
        let long =
            "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 100000) SELECT count(*) FROM c";
        assert!(conn.query_row(long, [], |r| r.get::<_, i64>(0)).is_err());
        cancel.store(false, Ordering::SeqCst);
        assert_eq!(conn.query_row(long, [], |r| r.get::<_, i64>(0)).unwrap(), 100_000);
    }

    /// A statement under `in_statement` is the thread's note while it runs (a function the statement calls reads it),
    /// its steps tick the thread's SQL counter, and the note goes back when it ends.
    #[test]
    fn a_statement_is_the_threads_note_while_it_runs_and_its_steps_tick() {
        let mut conn = Connection::open_in_memory().unwrap();
        install_progress(&mut conn, None).unwrap();
        let seen: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let probe = seen.clone();
        conn.create_scalar_function("probe", 1, FunctionFlags::SQLITE_UTF8, move |ctx| {
            let x: i64 = ctx.get(0)?;
            if x == 100_000 {
                *probe.lock().unwrap() = pg_span::current().and_then(|p| p.note());
            }
            Ok(x)
        })
        .unwrap();
        let before_note = pg_span::current().and_then(|p| p.note());
        let ticks_before = pg_span::current().map_or(0, |p| p.sql_ticks());
        let counted: i64 = {
            let _statement = pg_span::in_statement("progress.test.count");
            conn.query_row(
                "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 200000)
                 SELECT count(probe(x)) FROM c",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(counted, 200_000);
        assert_eq!(seen.lock().unwrap().as_deref(), Some("progress.test.count"), "the note while it ran");
        assert_eq!(pg_span::current().and_then(|p| p.note()), before_note, "the note goes back when it ends");
        let ticks = pg_span::current().map_or(0, |p| p.sql_ticks());
        assert!(ticks > ticks_before, "the handler ticked over the statement's steps: {ticks_before} -> {ticks}");
    }

    /// The cancel check keeps its granularity: a cancel set from inside a statement (by a function it calls) stops it
    /// within the handler's 1000 steps, far under a second, and a cleared flag lets the next statement run to its end.
    #[test]
    fn a_cancel_set_inside_a_statement_stops_it_promptly() {
        let mut conn = Connection::open_in_memory().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        install_progress(&mut conn, Some(cancel.clone())).unwrap();
        let set_at: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
        let (flag, at) = (cancel.clone(), set_at.clone());
        conn.create_scalar_function("trip", 1, FunctionFlags::SQLITE_UTF8, move |ctx| {
            let x: i64 = ctx.get(0)?;
            // Once only: the second statement below must not be cancelled by it.
            let mut set = at.lock().unwrap();
            if x == 1_000 && set.is_none() {
                *set = Some(Instant::now());
                flag.store(true, Ordering::SeqCst);
            }
            Ok(x)
        })
        .unwrap();
        let long = concat!(
            "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 200000) ",
            "SELECT count(trip(x)) FROM c"
        );
        assert!(conn.query_row(long, [], |r| r.get::<_, i64>(0)).is_err());
        let since = set_at.lock().unwrap().unwrap();
        assert!(since.elapsed() < Duration::from_secs(1), "stopped {:?} after the cancel was set", since.elapsed());
        cancel.store(false, Ordering::SeqCst);
        assert_eq!(conn.query_row(long, [], |r| r.get::<_, i64>(0)).unwrap(), 200_000);
    }

    /// The check runs once per `STEPS_PER_CALL` virtual-machine steps, and a row of the statement takes at least one step: a
    /// cancel set at row 1000 stops the statement before one more interval of rows has run. The rows evaluated after the
    /// cancel are counted (a count, not a clock, so the bound does not depend on the machine's speed).
    #[test]
    fn a_cancel_stops_a_statement_within_one_check_interval_of_steps() {
        let mut conn = Connection::open_in_memory().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        install_progress(&mut conn, Some(cancel.clone())).unwrap();
        let tripped = Arc::new(AtomicBool::new(false));
        let after = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (flag, seen, counted) = (cancel.clone(), tripped.clone(), after.clone());
        conn.create_scalar_function("trip", 1, FunctionFlags::SQLITE_UTF8, move |ctx| {
            let x: i64 = ctx.get(0)?;
            if seen.load(Ordering::SeqCst) {
                counted.fetch_add(1, Ordering::SeqCst);
            }
            if x == 1_000 {
                seen.store(true, Ordering::SeqCst);
                flag.store(true, Ordering::SeqCst);
            }
            Ok(x)
        })
        .unwrap();
        let long = concat!(
            "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 200000) ",
            "SELECT count(trip(x)) FROM c"
        );
        assert!(conn.query_row(long, [], |r| r.get::<_, i64>(0)).is_err(), "the cancel stops the statement");
        let rows_after = after.load(Ordering::SeqCst);
        assert!(rows_after <= 1_000, "{rows_after} rows ran after the cancel: more than one check interval");
    }
}
