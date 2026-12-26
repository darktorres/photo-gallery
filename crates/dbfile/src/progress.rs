//! The progress handler every connection to a database file installs: the cancel check, and the statement ticks that show a
//! long statement moving. With it go the statement profile (`profile`: each finished statement's time and rows, for
//! `pg_span::sql_stat`) and the WAL hook that keeps each file's log marks (the high-water, and the frames a checkpoint has
//! not yet moved into the file).

use std::collections::BTreeMap;
use std::ffi::c_int;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use pg_model::meter::Peak;
use rusqlite::config::DbConfig;
use rusqlite::wal::CheckpointMode;
use rusqlite::{Connection, MAIN_DB};

use crate::profile::install_profile;

/// The virtual-machine steps between two calls of the handler: the granularity of the cancel check (microseconds of work).
const STEPS_PER_CALL: i32 = 1000;

/// Every this-many calls of the handler moves the thread's SQL counter (`pg_span::sql_tick`): 100 000 steps.
const CALLS_PER_TICK: u32 = 100;

/// Installs the progress handler on `conn`, which replaces any handler it had (SQLite allows one per connection). The
/// handler runs every 1000 virtual-machine steps. On every 100th call it ticks the calling thread's SQL counter, so a long
/// statement shows that it moves (the watchdog's `busy-in-sql` verdict reads it). When `cancel` is given and set, the
/// handler stops the statement, which then fails as interrupted.
///
/// It also installs the statement profile (plan F11: each finished statement's text, time and result rows go to
/// `pg_span::sql_stat`, which tallies them in the nearest scope) and the WAL hook (each commit's log size, for
/// [`wal_high_water`] and [`wal_lag_frames`]). Each replaces the connection's earlier one, so a second call (a cancel
/// flag set later) leaves one of each.
///
/// And it turns on SQLite's query planner stability guarantee (`SQLITE_DBCONFIG_ENABLE_QPSG`): a statement's plan does
/// not depend on the values bound to it. Without it, SQLite marks a parameter whose value its planner looked at, and a new
/// binding of it (or `sqlite3_clear_bindings`, which rusqlite calls each time a cached statement goes back to its cache)
/// expires the statement: every later use of it compiled it again. The relist's probe (`WHERE file_id = ? ORDER BY
/// missing` over the index `(file_id, missing)`) spent two thirds of the relist's time so with the SQLite of the time
/// (`docs/reference/LOGGING.md`). SQLite 3.55 marks that shape only when the index has STAT4 samples, which the files don't
/// make (they never run `ANALYZE`), so the guarantee now guards against a statement or a SQLite that marks again. The plans
/// it gives up are those that read a bound value: STAT4 statistics (none), a `LIKE ?` prefix (no statement has one), and
/// a partial index matched through a bound value (the statements write those conditions as literals).
pub fn install_progress(conn: &mut Connection, cancel: Option<Arc<AtomicBool>>) -> rusqlite::Result<()> {
    // SQLite answers with the setting it now has. Off means the guarantee above is not in place: that costs re-planning
    // and nothing else, so it is logged and the install goes on.
    if !conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG, true)? {
        tracing::debug!("SQLite refused the query planner stability guarantee: statements may be planned again");
    }
    install_wal_hook(conn)?;
    install_profile(conn)?;
    let mut calls: u32 = 0;
    conn.progress_handler(
        STEPS_PER_CALL,
        Some(move || {
            calls = calls.wrapping_add(1);
            if calls.is_multiple_of(CALLS_PER_TICK) {
                pg_span::sql_tick();
            }
            cancel.as_ref().is_some_and(|c| c.load(Ordering::SeqCst))
        }),
    )
}

/// SQLite's own automatic checkpoint threshold (`SQLITE_DEFAULT_WAL_AUTOCHECKPOINT`): a commit that leaves the log at this
/// many frames or more runs a PASSIVE checkpoint. The WAL hook of [`install_progress`] runs it in SQLite's place for a
/// file that has not set its own ([`set_wal_autocheckpoint`]).
pub const DEFAULT_WAL_AUTOCHECKPOINT: u32 = 1000;

/// One database file's write-ahead log as this process has seen it: by its commits (the WAL hook) and its checkpoints
/// ([`crate::checkpoint`]). The numbers are frames (pages) of the log.
struct WalMarks {
    /// The largest log a commit has left ([`wal_high_water`]).
    high: Peak,
    /// The log as SQLite last described it.
    log: Mutex<LogState>,
    /// The log's frames at which a commit runs a PASSIVE checkpoint; 0: never ([`set_wal_autocheckpoint`]).
    auto: AtomicU32,
}

/// A log at one moment, as SQLite describes it ([`log_state`]).
#[derive(Clone, Copy, Debug, Default)]
struct LogState {
    /// The frames in the log: SQLite's `mxFrame`.
    frames: u32,
    /// Those of them already in the file: SQLite's `nBackfill`.
    backfilled: u32,
}

impl Default for WalMarks {
    fn default() -> Self {
        WalMarks {
            high: Peak::new(),
            log: Mutex::new(LogState::default()),
            auto: AtomicU32::new(DEFAULT_WAL_AUTOCHECKPOINT),
        }
    }
}

impl WalMarks {
    fn log(&self) -> MutexGuard<'_, LogState> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps the log's state as `ask` reads it from SQLite now. The connections' commits and checkpoints are reported
    /// in any order, so what one of them saw may be old by the time it is reported. The question is therefore asked
    /// while the lock is held: a state stored later was also read later.
    ///
    /// SQLite refuses the question while the asking connection still has a transaction open (a statement being read
    /// beside the commit), and answers -1 for a file that is not in WAL mode. The state then stays as it was, until the
    /// next commit or checkpoint.
    fn refresh(&self, ask: impl FnOnce() -> rusqlite::Result<(c_int, c_int)>) {
        let mut log = self.log();
        if let Ok((frames, backfilled)) = ask()
            && let (Ok(frames), Ok(backfilled)) = (u32::try_from(frames), u32::try_from(backfilled))
        {
            *log = LogState { frames, backfilled };
        }
    }

    /// The frames of the log that no checkpoint has moved into the file.
    fn lag(&self) -> u32 {
        let log = *self.log();
        log.frames.saturating_sub(log.backfilled)
    }
}

/// The frames in the log of `conn`'s main file, and those of them already in the file: a checkpoint that moves nothing
/// and takes no lock, only for its answer.
fn log_state(conn: &Connection) -> rusqlite::Result<(c_int, c_int)> {
    conn.wal_checkpoint_v2(Some(MAIN_DB), CheckpointMode::NOOP)
}

/// Sets the automatic checkpoint of `conn`'s database file: a commit that leaves its log at `frames` frames or more runs a
/// PASSIVE checkpoint, and `0` turns it off (the catalog's: its writers checkpoint at the end of their work). It holds
/// for every connection to the file in this process, as the log does.
///
/// It takes the place of `PRAGMA wal_autocheckpoint`, which must not be used on a connection with [`install_progress`]:
/// SQLite keeps one WAL callback per connection, and its automatic checkpoint is one (`sqlite3WalDefaultHook`). The pragma
/// replaces this crate's hook (and with `0` removes it), and the hook replaces the automatic checkpoint, so the hook runs
/// that checkpoint itself. A connection with no path (in memory) has no log, and nothing is set.
pub fn set_wal_autocheckpoint(conn: &Connection, frames: u32) {
    if let Some(path) = conn.path().filter(|p| !p.is_empty()) {
        marks_of(path).auto.store(frames, Ordering::Relaxed);
    }
}

/// The log marks of each database file. Keyed by the file's path: every connection to a file shares its WAL. The map grows
/// with the files opened, not with the library.
static WAL_MARKS: Mutex<BTreeMap<String, Arc<WalMarks>>> = Mutex::new(BTreeMap::new());

/// The marks of the file at `path`, made when the file is new.
fn marks_of(path: &str) -> Arc<WalMarks> {
    let mut map = WAL_MARKS.lock().unwrap_or_else(PoisonError::into_inner);
    map.entry(path.to_owned()).or_default().clone()
}

/// The marks of the file at `path`, if any connection to it has recorded one.
fn marks_if_any(path: &str) -> Option<Arc<WalMarks>> {
    WAL_MARKS.lock().unwrap_or_else(PoisonError::into_inner).get(path).cloned()
}

/// The largest write-ahead log, in pages, a commit has left on the database at `path` since the process started: 0 when no
/// connection to it has committed in WAL mode. The sampler of the verification harness reads it (plan §1.2, D18).
pub fn wal_high_water(path: &str) -> u64 {
    marks_if_any(path).map_or(0, |marks| marks.high.get())
}

/// The frames of the database at `path`'s write-ahead log that no checkpoint has moved into the file yet, as SQLite
/// told this process after its last commit or checkpoint. 0 when nothing was seen. A file whose automatic checkpoint is
/// off (the catalog's: [`set_wal_autocheckpoint`] with 0) grows this between its writers' checkpoints: the gauge
/// `catalog.wal_ckpt_lag_frames` reads it.
///
/// It is as old as this process's last commit or checkpoint: what another process did after it is not seen, and neither
/// is the checkpoint SQLite runs when the last connection to the file closes.
pub fn wal_lag_frames(path: &str) -> u32 {
    marks_if_any(path).map_or(0, |marks| marks.lag())
}

/// Records the log of `conn`'s database after a checkpoint `conn` ran. A connection with no path (in memory) has none.
pub(crate) fn note_checkpoint(conn: &Connection) {
    if let Some(path) = conn.path().filter(|p| !p.is_empty()) {
        marks_of(path).refresh(|| log_state(conn));
    }
}

/// Records, at each commit to the main file, the log it left: its size (SQLite's `nLog`, the pages the log holds) for
/// the high-water, and the log's state for the lag. SQLite calls the hook after the commit, with the write lock
/// released, so another connection may have committed or run a checkpoint since: the state is read from SQLite
/// ([`WalMarks::refresh`]) and not worked out from this commit. A connection with no path (in memory) has no log to
/// record, and keeps SQLite's own hook.
///
/// The hook replaces SQLite's automatic checkpoint (one WAL callback per connection), so it runs that checkpoint as
/// SQLite would: a PASSIVE one once the log holds the file's threshold ([`set_wal_autocheckpoint`], by default SQLite's
/// own), its failure not the commit's (SQLite ignores its own's result too). It runs before the state is read, so what
/// it moved is in it. SQLite calls the hook for an attached file's commits too: they get the checkpoint, and are not in
/// the marks.
fn install_wal_hook(conn: &mut Connection) -> rusqlite::Result<()> {
    let Some(path) = conn.path().filter(|p| !p.is_empty()).map(str::to_owned) else { return Ok(()) };
    let marks = marks_of(&path);
    conn.wal_hook(Some(move |wal: &mut rusqlite::hooks::Wal, pages: c_int| {
        let pages = u32::try_from(pages).unwrap_or(0);
        let auto = marks.auto.load(Ordering::Relaxed);
        if auto > 0
            && pages >= auto
            && let Err(error) = wal.checkpoint_v2(CheckpointMode::PASSIVE)
        {
            tracing::debug!(%error, "the automatic checkpoint did not run: a later commit runs it");
        }
        if wal.name() == MAIN_DB {
            marks.high.raise(u64::from(pages));
            marks.refresh(|| wal.checkpoint_v2(CheckpointMode::NOOP));
        }
        Ok(())
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_model::meter::Counter;
    use rusqlite::functions::FunctionFlags;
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

    /// Two connections' commits and a checkpoint, reported in the reverse of the order they happened in: the marks are
    /// the largest log and the log as it is now, not the log of the event reported last. A connection with a
    /// transaction open can't ask, and leaves the marks as they are.
    #[test]
    fn events_reported_in_reverse_leave_the_marks_of_the_log_as_it_is() {
        let dir = pg_testkit::run_folder("scratch_dbfile", "wal-reverse").unwrap();
        let path = dir.join("wal.sqlite");
        // Without the hook: the test reports the events itself.
        let first = Connection::open(&path).unwrap();
        first.pragma_update(None, "journal_mode", "WAL").unwrap();
        let second = Connection::open(&path).unwrap();
        first.execute_batch("CREATE TABLE t(x INTEGER); INSERT INTO t VALUES (1); INSERT INTO t VALUES (2);").unwrap();
        // A connection knows of the log once it has read the file.
        let rows: i64 = second.query_row("SELECT count(*) FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 2);
        let (large, moved) = log_state(&first).unwrap();
        assert_eq!(moved, 0, "nothing is checkpointed yet");
        let checkpointed = second.wal_checkpoint_v2(Some(MAIN_DB), CheckpointMode::PASSIVE).unwrap();
        assert_eq!(checkpointed, (large, large), "the checkpoint moved the whole log");
        // The next commit starts the log over.
        assert_eq!(second.execute("INSERT INTO t VALUES (3)", []).unwrap(), 1);
        let (small, moved) = log_state(&second).unwrap();
        assert_eq!(moved, 0, "nothing of the new log is checkpointed");
        assert!(0 < small && small < large, "the log started over: {small} frames after {large}");

        let (large, small) = (u32::try_from(large).unwrap(), u32::try_from(small).unwrap());
        let marks = WalMarks::default();
        marks.high.raise(u64::from(small));
        marks.refresh(|| log_state(&second));
        marks.refresh(|| log_state(&second));
        marks.high.raise(u64::from(large));
        marks.refresh(|| log_state(&first));
        assert_eq!(marks.high.get(), u64::from(large));
        assert_eq!(marks.lag(), small, "the log as it is now");

        first.execute_batch("BEGIN; SELECT count(*) FROM t;").unwrap();
        let refused = log_state(&first).unwrap_err();
        assert_eq!(refused.sqlite_error_code(), Some(rusqlite::ErrorCode::DatabaseLocked));
        marks.refresh(|| log_state(&first));
        assert_eq!(marks.lag(), small, "a refused question changes nothing");
    }

    /// The hook takes the place of SQLite's automatic checkpoint, so it runs it: a file that set no threshold has its log
    /// checkpointed once it reaches SQLite's own (the thumbnail cache relies on this), and a file whose threshold is 0
    /// keeps every frame until a checkpoint is asked for (the catalog's). A later `PRAGMA` would have removed the hook,
    /// and with it both: the settings set the threshold here instead.
    #[test]
    fn the_hook_runs_the_automatic_checkpoint_at_the_files_threshold() {
        let dir = pg_testkit::run_folder("scratch_dbfile", "wal-auto").unwrap();
        let commits = |name: &str, frames: Option<u32>| {
            let path = dir.join(name);
            let mut conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "journal_mode", "WAL").unwrap();
            install_progress(&mut conn, None).unwrap();
            if let Some(frames) = frames {
                set_wal_autocheckpoint(&conn, frames);
            }
            conn.execute_batch("CREATE TABLE t(x INTEGER PRIMARY KEY, v TEXT)").unwrap();
            // Each commit writes at least one frame: past the default threshold.
            for i in 0..(DEFAULT_WAL_AUTOCHECKPOINT + 200) {
                assert_eq!(conn.execute("INSERT OR REPLACE INTO t VALUES (1, ?1)", [i.to_string()]).unwrap(), 1);
            }
            let path = path.to_str().unwrap().to_owned();
            (wal_high_water(&path), wal_lag_frames(&path), conn)
        };
        let (high, lag, _keep) = commits("default.sqlite", None);
        assert!(high >= u64::from(DEFAULT_WAL_AUTOCHECKPOINT), "the log reached the threshold: {high}");
        assert!(lag < DEFAULT_WAL_AUTOCHECKPOINT, "a checkpoint moved the log at the threshold: {lag} frames left");
        let (_, lag, _keep) = commits("off.sqlite", Some(0));
        assert!(lag > DEFAULT_WAL_AUTOCHECKPOINT, "no checkpoint ran with the threshold off: {lag} frames left");
    }

    /// The relist's probe has the shape `WHERE file_id = ? ORDER BY missing` over the index `(file_id, missing)`. With
    /// STAT4 samples of that index (the `ANALYZE` here), SQLite's planner reads the bound value, so on a plain connection
    /// it marks the parameter, and each new binding (the first, over the parameter's NULL, included) expires the
    /// statement: every use compiles it again. On a connection set up here (the planner stability guarantee) it is
    /// compiled once. The plain case is the guard that the test still has a shape SQLite marks: SQLite 3.55 marks this
    /// one only when the index has samples.
    #[test]
    fn a_cached_statement_is_not_compiled_again_for_its_bound_values() {
        let sql = "SELECT id FROM links WHERE file_id = ?1 ORDER BY missing LIMIT 1";
        let files = [10, 11, 10, 11];
        let recompiles = |conn: &Connection| {
            conn.execute_batch(
                "CREATE TABLE links (id INTEGER PRIMARY KEY, file_id INTEGER NOT NULL, missing INTEGER NOT NULL);
                 CREATE INDEX links_file ON links(file_id, missing);
                 INSERT INTO links VALUES (1, 10, 0), (2, 11, 0), (3, 11, 1);
                 ANALYZE;",
            )
            .unwrap();
            for file in files {
                let id: i64 = conn.prepare_cached(sql).unwrap().query_row([file], |r| r.get(0)).unwrap();
                assert!(id > 0);
            }
            conn.prepare_cached(sql).unwrap().get_status(rusqlite::StatementStatus::RePrepare)
        };
        let plain = Connection::open_in_memory().unwrap();
        let plain_count = recompiles(&plain);
        let mut set_up = Connection::open_in_memory().unwrap();
        install_progress(&mut set_up, None).unwrap();
        let set_up_count = recompiles(&set_up);
        let uses = i32::try_from(files.len()).unwrap();
        assert_eq!(plain_count, uses, "a plain connection compiles it again at each use (set up: {set_up_count})");
        assert_eq!(set_up_count, 0, "a connection set up here compiles it once");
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
        // The rows the statement ran after the cancel.
        let after = Arc::new(Counter::new());
        let (flag, seen, counted) = (cancel, tripped, after.clone());
        conn.create_scalar_function("trip", 1, FunctionFlags::SQLITE_UTF8, move |ctx| {
            let x: i64 = ctx.get(0)?;
            if seen.load(Ordering::SeqCst) {
                counted.add(1);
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
        let rows_after = after.get();
        assert!(rows_after <= 1_000, "{rows_after} rows ran after the cancel: more than one check interval");
    }
}
