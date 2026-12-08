//! The statement profile every connection installs (plan F11, Q8): each statement that finishes is handed to
//! `pg_span::sql_stat` with its text, its time and the rows it returned, and `pg_span` totals it per statement in the
//! nearest tally scope. Always on: a stall is read from the log after the fact, with nothing switched on beforehand.
//!
//! The hook is SQLite's `trace_v2` with three events:
//! - `SQLITE_TRACE_STMT`, as a statement starts a run: its start is taken on the monotonic clock;
//! - `SQLITE_TRACE_ROW`, as it returns a row: the row is counted;
//! - `SQLITE_TRACE_PROFILE`, as it ends (done, failed, reset or finalised): its time and rows go to the sink.
//!
//! SQLite's own profile time is not used where the start was seen: it is the VFS's wall clock in whole milliseconds,
//! which on Windows is `GetSystemTimeAsFileTime`, a clock that moves in steps of about 15.6 ms, so most statements would
//! read as 0. It stays the fallback for a statement whose start the hook did not see.
//!
//! A statement is known by the address of its SQL text: the text SQLite keeps for the statement (`sqlite3_sql`), which the
//! start event passes for a top-level run and the end event reads back. A connection's runs nest (a read whose rows the
//! caller walks while it runs other statements on the same connection), so the runs open on a connection are a stack:
//! a row is the innermost run's, and an end closes its own run and any left above it. The start of a trigger's program
//! and of a statement run from inside another (SQLite passes those as `-- ` comments) are not runs of their own.
//!
//! A run's time starts at its first step, after any recompile SQLite made first (a schema change, or a value bound to a
//! statement whose plan may depend on it), so the time does not hold the recompile. The end event reads the statement's
//! own recompile counter (`SQLITE_STMTSTATUS_REPREPARE`, which SQLite keeps across its recompiles) and hands over the
//! recompiles since the statement's last run ([`Recompiles`]), which `pg_span::sql_reprepared` counts.
//!
//! Cost per statement run: one clock read at each end, a push and a pop on a stack allocated once per connection, the
//! text's length and UTF-8 check at each end (the start's is rusqlite's own), and the counter's read and a lookup in a
//! bounded ordered map at the end; per row, one counter. Nothing is allocated per run here (the map takes an entry per
//! statement it first sees); what `sql_stat` keeps is its own.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use rusqlite::trace::{TraceEvent, TraceEventCodes};
use rusqlite::{Connection, StatementStatus};

/// The runs one connection keeps open at most. Deeper runs are not timed by the hook (their end falls back to SQLite's
/// time); the oldest open run makes room for a new one, since a run left open that long is one whose end was missed.
const MAX_OPEN: usize = 16;

/// The statements one connection keeps a recompile count for ([`Recompiles`]): more than the statements a connection
/// keeps prepared at once (rusqlite's statement cache and the statements in use).
const RECOMPILE_KEPT: usize = 256;

/// One finished statement run, as the hook hands it to its sink.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Finished {
    /// The run's time: from its first step to its end.
    pub(crate) time: Duration,
    /// The rows it returned.
    pub(crate) rows: u64,
    /// The times SQLite compiled the statement again since its last run.
    pub(crate) recompiles: u64,
}

/// Installs the statement profile on `conn`, with `pg_span::sql_stat` and `pg_span::sql_reprepared` as its sink. Replaces
/// any trace hook the connection had (SQLite keeps one per connection).
pub(crate) fn install_profile(conn: &mut Connection) -> rusqlite::Result<()> {
    install_profile_with(conn, |sql, finished| {
        pg_span::sql_stat(sql, finished.time, finished.rows);
        pg_span::sql_reprepared(sql, finished.recompiles);
    })
}

/// Installs the statement profile on `conn`, handing each finished statement's text and run ([`Finished`]) to `sink`.
pub(crate) fn install_profile_with<F>(conn: &mut Connection, mut sink: F) -> rusqlite::Result<()>
where
    F: FnMut(&str, Finished) + Send + 'static,
{
    let mut runs = Runs::new();
    let mut recompiles = Recompiles::new();
    let mask =
        TraceEventCodes::SQLITE_TRACE_STMT | TraceEventCodes::SQLITE_TRACE_ROW | TraceEventCodes::SQLITE_TRACE_PROFILE;
    conn.trace_v2(
        mask,
        Some(move |event: TraceEvent<'_>| match event {
            TraceEvent::Stmt(_, text) => {
                if !text.starts_with("--") {
                    runs.start(text.as_ptr().addr(), Instant::now());
                }
            }
            TraceEvent::Row(_) => runs.row(),
            TraceEvent::Profile(stmt, sqlite_time) => {
                let sql = stmt.sql();
                let text: &str = &sql;
                let key = text.as_ptr().addr();
                let (time, rows) = runs.end(key, Instant::now(), sqlite_time);
                let recompiled = recompiles.since(key, stmt.get_status(StatementStatus::RePrepare));
                sink(text, Finished { time, rows, recompiles: recompiled });
            }
            _ => {}
        }),
    )
}

/// One statement run the hook saw start: its text's address, its start, and the rows it has returned so far.
#[derive(Clone, Copy, Debug)]
struct Run {
    key: usize,
    start: Instant,
    rows: u64,
}

/// The runs open on one connection, innermost last (the module's docs). Its capacity is [`MAX_OPEN`], allocated once.
#[derive(Debug)]
struct Runs {
    open: Vec<Run>,
}

impl Runs {
    fn new() -> Runs {
        Runs { open: Vec::with_capacity(MAX_OPEN) }
    }

    /// The run of the statement whose text is at `key` starts at `now`. At the bound, the oldest open run is dropped.
    fn start(&mut self, key: usize, now: Instant) {
        if self.open.len() >= MAX_OPEN {
            self.open.remove(0);
        }
        self.open.push(Run { key, start: now, rows: 0 });
    }

    /// The innermost open run returned a row.
    fn row(&mut self) {
        if let Some(run) = self.open.last_mut() {
            run.rows += 1;
        }
    }

    /// The run of the statement whose text is at `key` ends at `now`: its time from its start and the rows it returned.
    /// Runs above it are closed too (their ends were missed). A run whose start was not seen takes `sqlite_time`, SQLite's
    /// own, and no rows.
    fn end(&mut self, key: usize, now: Instant, sqlite_time: Duration) -> (Duration, u64) {
        match self.open.iter().rposition(|run| run.key == key) {
            Some(at) => {
                let run = self.open.get(at).copied();
                self.open.truncate(at);
                run.map_or((sqlite_time, 0), |run| (now.saturating_duration_since(run.start), run.rows))
            }
            None => (sqlite_time, 0),
        }
    }
}

/// The recompile counts one connection last saw, per statement (its text's address, which a statement keeps across its
/// recompiles), with the run each was last seen at. At most [`RECOMPILE_KEPT`] statements, so it does not grow with the
/// statements a connection prepares over its life: past that, the one seen longest ago makes room. A statement not held
/// counts its whole counter, which is its recompiles since it was prepared: exact for a new statement. One that was
/// pushed out would count its earlier recompiles again, which needs more live statements on one connection than the
/// bound. (A table of hashed slots did that whenever two statements shared a slot, and reported recompiles that never
/// happened.)
#[derive(Debug)]
struct Recompiles {
    seen: BTreeMap<usize, (i32, u64)>,
    runs: u64,
}

impl Recompiles {
    fn new() -> Recompiles {
        Recompiles { seen: BTreeMap::new(), runs: 0 }
    }

    /// The recompiles of the statement whose text is at `key` since its last run, from its counter now (`count`).
    fn since(&mut self, key: usize, count: i32) -> u64 {
        self.runs += 1;
        let before = match self.seen.get(&key) {
            // A smaller count than the one held is another statement, prepared at a freed one's address.
            Some(&(held, _)) if held <= count => held,
            Some(_) => 0,
            None => {
                if self.seen.len() >= RECOMPILE_KEPT
                    && let Some(oldest) = self.seen.iter().min_by_key(|(_, (_, run))| *run).map(|(key, _)| *key)
                {
                    let _ = self.seen.remove(&oldest);
                }
                0
            }
        };
        let _ = self.seen.insert(key, (count, self.runs));
        u64::try_from(count.saturating_sub(before)).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// What a test sink saw: each statement's text and run, in the order they ended.
    type Seen = Arc<Mutex<Vec<(String, Duration, u64)>>>;

    /// What a test sink saw with the recompiles: each statement's text and run.
    type SeenRuns = Arc<Mutex<Vec<(String, Finished)>>>;

    fn recording(conn: &mut Connection) -> Seen {
        let seen: Seen = Arc::default();
        let sink = seen.clone();
        install_profile_with(conn, move |sql, run| sink.lock().unwrap().push((sql.to_string(), run.time, run.rows)))
            .unwrap();
        seen
    }

    fn recording_runs(conn: &mut Connection) -> SeenRuns {
        let seen: SeenRuns = Arc::default();
        let sink = seen.clone();
        install_profile_with(conn, move |sql, run| sink.lock().unwrap().push((sql.to_string(), run))).unwrap();
        seen
    }

    /// The rows each run of the statement `sql` returned, in the order the runs ended.
    fn rows_of(seen: &[(String, Duration, u64)], sql: &str) -> Vec<u64> {
        seen.iter().filter(|(s, _, _)| s == sql).map(|(_, _, rows)| *rows).collect()
    }

    /// A schema change makes SQLite compile a prepared statement again before its next run: the statement's ends hand
    /// over one recompile in all, after the change and none before it, and the read after that one none. (SQLite also
    /// ends the run the change stopped, and the recompile can come with that end: the count is the statement's, not a
    /// run's.)
    #[test]
    fn a_recompile_is_handed_over_once_with_its_statement() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (1);").unwrap();
        let seen = recording_runs(&mut conn);
        let sql = "SELECT x FROM t";
        let read = |conn: &Connection| conn.prepare_cached(sql).unwrap().query_row([], |r| r.get::<_, i64>(0)).unwrap();
        let ends = |seen: &SeenRuns| {
            seen.lock().unwrap().iter().filter(|(s, _)| s == sql).map(|(_, run)| *run).collect::<Vec<_>>()
        };
        read(&conn);
        let before = ends(&seen);
        conn.execute_batch("CREATE TABLE other (y INTEGER)").unwrap();
        read(&conn);
        let changed = ends(&seen);
        read(&conn);
        let after = ends(&seen);
        assert_eq!(before.iter().map(|run| run.recompiles).sum::<u64>(), 0, "{before:?}");
        let recompiles: u64 = changed.iter().skip(before.len()).map(|run| run.recompiles).sum();
        assert_eq!(recompiles, 1, "one recompile after the schema change: {changed:?}");
        assert_eq!(after.iter().skip(changed.len()).map(|run| run.recompiles).collect::<Vec<_>>(), [0], "{after:?}");
    }

    /// The table's own rules: a statement's later runs count what its counter moved; a statement first seen counts its
    /// whole counter; a smaller counter at the same address is a new statement. Statements that alternate keep their
    /// own counts (any number of them up to the bound: no slot is shared), and past the bound the one seen longest ago
    /// makes room.
    #[test]
    fn the_recompile_table_counts_what_each_statement_moved() {
        let mut table = Recompiles::new();
        assert_eq!(table.since(0x1000, 0), 0);
        assert_eq!(table.since(0x1000, 2), 2);
        assert_eq!(table.since(0x1000, 2), 0);
        assert_eq!(table.since(0x1000, 0), 0, "a new statement at a freed one's address");
        assert_eq!(table.since(0x1000, 1), 1);
        assert_eq!(table.since(0x2000, 3), 3, "a statement first seen counts its whole counter");
        for round in 0..3 {
            for key in 0..200usize {
                assert_eq!(
                    table.since(0x10_0000 + key * 8, 1),
                    u64::from(round == 0),
                    "statement {key}, round {round}"
                );
            }
        }
        for key in 0..RECOMPILE_KEPT {
            let _ = table.since(0x100_0000 + key * 8, 0);
        }
        assert_eq!(table.seen.len(), RECOMPILE_KEPT, "bounded");
        assert!(!table.seen.contains_key(&0x1000), "the statement seen longest ago made room");
    }

    /// A read's rows are counted, a write returns none, and each statement is handed over once, under its own text.
    #[test]
    fn each_statement_is_handed_over_once_with_its_rows() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (1), (2), (3);").unwrap();
        let seen = recording(&mut conn);
        conn.execute("INSERT INTO t VALUES (4)", []).unwrap();
        let mut select = conn.prepare("SELECT x FROM t ORDER BY x").unwrap();
        let read: Vec<i64> = select.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
        drop(select);
        assert_eq!(read, [1, 2, 3, 4]);
        let seen = seen.lock().unwrap();
        assert_eq!(rows_of(&seen, "INSERT INTO t VALUES (4)"), [0], "a write returns no rows: {seen:?}");
        assert_eq!(rows_of(&seen, "SELECT x FROM t ORDER BY x"), [4], "the read's four rows: {seen:?}");
    }

    /// A statement run while another's rows are walked on the same connection keeps its own rows, and the outer read's
    /// rows are its own; the outer one's time covers the inner one's.
    #[test]
    fn nested_runs_keep_their_own_rows_and_times() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (1), (2), (3); CREATE TABLE u (y INTEGER);",
        )
        .unwrap();
        let seen = recording(&mut conn);
        {
            let mut outer = conn.prepare("SELECT x FROM t ORDER BY x").unwrap();
            let mut rows = outer.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                let x: i64 = row.get(0).unwrap();
                conn.execute("INSERT INTO u VALUES (?1)", [x]).unwrap();
                let back: i64 = conn.query_row("SELECT count(*) FROM u", [], |r| r.get(0)).unwrap();
                assert_eq!(back, x);
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        let seen = seen.lock().unwrap();
        assert_eq!(rows_of(&seen, "INSERT INTO u VALUES (?1)"), [0, 0, 0]);
        assert_eq!(rows_of(&seen, "SELECT count(*) FROM u"), [1, 1, 1]);
        assert_eq!(rows_of(&seen, "SELECT x FROM t ORDER BY x"), [3], "the outer read's rows only: {seen:?}");
        let outer = seen.iter().find(|(s, _, _)| s == "SELECT x FROM t ORDER BY x").map(|(_, time, _)| *time);
        assert!(outer.is_some_and(|t| t >= Duration::from_millis(6)), "the outer run spans the sleeps: {outer:?}");
    }

    /// A trigger's program is not a run of its own: the statement that fired it ends once, with no rows.
    #[test]
    fn a_trigger_is_part_of_the_statement_that_fired_it() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE t (x INTEGER); CREATE TABLE log (x INTEGER);
             CREATE TRIGGER t_log AFTER INSERT ON t BEGIN INSERT INTO log VALUES (new.x); END;",
        )
        .unwrap();
        let seen = recording(&mut conn);
        conn.execute("INSERT INTO t VALUES (7)", []).unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen.first().map(|(s, _, rows)| (s.as_str(), *rows)), Some(("INSERT INTO t VALUES (7)", 0)));
    }

    /// The stack's own rules: an end closes its run and the runs left above it; an end whose start was not seen takes
    /// SQLite's time; at the bound the oldest run makes room.
    #[test]
    fn the_open_runs_pair_their_ends_with_their_starts() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut runs = Runs::new();
        runs.start(1, at(0));
        runs.row();
        runs.start(2, at(5));
        runs.row();
        runs.row();
        assert_eq!(runs.end(2, at(9), Duration::ZERO), (Duration::from_millis(4), 2));
        runs.start(3, at(10));
        assert_eq!(runs.end(1, at(20), Duration::ZERO), (Duration::from_millis(20), 1), "closes 3 above it too");
        assert_eq!(runs.end(3, at(21), Duration::from_millis(16)), (Duration::from_millis(16), 0), "3 was closed");
        for key in 0..=MAX_OPEN {
            runs.start(100 + key, at(30));
        }
        assert_eq!(runs.open.len(), MAX_OPEN);
        assert_eq!(
            runs.end(100, at(31), Duration::from_millis(3)),
            (Duration::from_millis(3), 0),
            "the oldest made room"
        );
        assert_eq!(runs.end(101, at(31), Duration::ZERO), (Duration::from_millis(1), 0));
    }

    /// The installed hook hands each statement to `pg_span::sql_stat`: under a tally scope, the statement's tally is in
    /// the scope after it ran, with the rows it returned as its items.
    #[test]
    fn a_statement_is_tallied_in_the_scope_it_ran_under() {
        use tracing_subscriber::registry::{LookupSpan, Registry};

        pg_testkit::capture(|| {
            let mut conn = Connection::open_in_memory().unwrap();
            crate::install_progress(&mut conn, None).unwrap();
            conn.execute_batch(
                "CREATE TABLE profile_probe (x INTEGER); INSERT INTO profile_probe VALUES (1), (2), (3);",
            )
            .unwrap();
            let scope = pg_span::pg_span!(tracing::Level::INFO, "dbfile.profile-test", tally_scope = true);
            let entered = scope.enter();
            let sum: i64 = conn
                .prepare("SELECT x FROM profile_probe WHERE x > 0")
                .unwrap()
                .query_map([], |r| r.get::<_, i64>(0))
                .unwrap()
                .map(|r| r.unwrap())
                .sum();
            assert_eq!(sum, 6);
            drop(entered);
            let tallies = scope
                .with_subscriber(|(id, dispatch)| {
                    let registry = dispatch.downcast_ref::<Registry>()?;
                    let span = registry.span(id)?;
                    let scope = span.extensions().get::<Arc<pg_span::Scope>>().cloned()?;
                    Some(scope.all())
                })
                .flatten()
                .expect("the capture gives the span a tally scope");
            let read = tallies
                .iter()
                .map(|t| (t.class().name, t.snapshot()))
                .find(|(name, _)| name.contains("profile_probe") && name.to_ascii_uppercase().contains("SELECT"));
            let Some((name, totals)) = read else {
                let names: Vec<&str> = tallies.iter().map(|t| t.class().name).collect();
                panic!("no tally of the read among {names:?}");
            };
            assert_eq!(totals.count, 1, "{name}: one run");
            assert_eq!(totals.items, 3, "{name}: its rows are its items");
        });
    }
}
