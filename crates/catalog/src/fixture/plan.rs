//! The guard toolkit: checks on the shape of a statement's plan and of the rows a write touches, for the catalog's tests and
//! the other crates' (behind the `fixture` feature). A guard runs with no statistics, and again with the statistics of a
//! 1B-row library ([`with_billion_stats`]), so a plan that scans or sorts at scale fails the same test a small library passes.
//!
//! The plan is `EXPLAIN QUERY PLAN` (the steps, as the planner chose them) and `EXPLAIN` (the bytecode, counted by opcode).
//! The bytecode listing includes trigger subprograms: SQLite's `EXPLAIN` lists the statement's own program and then each
//! trigger subprogram it reaches, flattened in the order it meets them (`sqlite3VdbeList` with `explain == 1`), so the
//! census counts a trigger's opcodes with the statement's, and [`Plan::programs`] counts the programs (each restarts its
//! addresses at 0). Subqueries and CTEs are inside the statement's own program, so nothing extra is walked for them.
//!
//! Parameters are unbound when a plan is made (SQLite plans a `?` as an unknown value), so a guard that depends on a
//! parameter's value says so where it binds it.

use std::collections::BTreeMap;

use rusqlite::types::Value;
use rusqlite::{Connection, Params, params, params_from_iter};

use crate::error::{Error, Result};

/// One step of a query plan: one row of `EXPLAIN QUERY PLAN`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The row's id (SQLite numbers the nodes of the plan tree).
    pub id: i64,
    /// The id of the node this step is under (0 at the top).
    pub parent: i64,
    /// The step's text, as SQLite prints it (`SCAN files`, `SEARCH files USING INDEX files_v (v=?)`).
    pub detail: String,
}

/// A statement's plan (its steps) and its bytecode census (the count of each opcode).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The steps, in SQLite's order.
    pub steps: Vec<Step>,
    /// Whether any step is a temp b-tree (`USE TEMP B-TREE ...`): a sorter, or a grouping or distinct set.
    pub sorter: bool,
    /// The count of each opcode in the bytecode, across the statement's program and its trigger subprograms.
    pub opcodes: BTreeMap<String, usize>,
    /// How many programs the bytecode lists: the statement's own, and one for each trigger subprogram it reaches.
    pub programs: usize,
}

impl Plan {
    /// The plan of `sql` on `conn`, with its parameters unbound. Preparing the statement runs nothing, so a write's plan
    /// has no effect on the rows.
    pub fn of(conn: &Connection, sql: &str) -> Result<Plan> {
        let steps = {
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
            let unbound = vec![Value::Null; stmt.parameter_count()];
            let rows = stmt.query_map(params_from_iter(unbound), |r| {
                Ok(Step { id: r.get(0)?, parent: r.get(1)?, detail: r.get(3)? })
            })?;
            rows.collect::<rusqlite::Result<Vec<Step>>>()?
        };
        let mut opcodes: BTreeMap<String, usize> = BTreeMap::new();
        let mut programs: usize = 0;
        {
            // Column 0 is the address, which restarts at 0 in each program, and column 1 the opcode's name.
            let mut stmt = conn.prepare(&format!("EXPLAIN {sql}"))?;
            let unbound = vec![Value::Null; stmt.parameter_count()];
            let rows =
                stmt.query_map(params_from_iter(unbound), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            for row in rows {
                let (addr, opcode) = row?;
                if addr == 0 {
                    programs += 1;
                }
                *opcodes.entry(opcode).or_insert(0) += 1;
            }
        }
        let sorter = steps.iter().any(|s| s.detail.contains("TEMP B-TREE"));
        Ok(Plan { steps, sorter, opcodes, programs })
    }

    /// Whether a step's text contains `name` (an index's or a table's name, as the plan prints it).
    pub fn mentions(&self, name: &str) -> bool {
        self.steps.iter().any(|s| s.detail.contains(name))
    }
}

/// The steps as text, one line each, indented by their depth in the plan tree (two spaces a level), for golden tests.
pub fn steps_of(plan: &Plan) -> Vec<String> {
    let mut depth: BTreeMap<i64, usize> = BTreeMap::new();
    plan.steps
        .iter()
        .map(|s| {
            let d = depth.get(&s.parent).map_or(0, |p| p + 1);
            depth.extend([(s.id, d)]);
            format!("{}{}", "  ".repeat(d), s.detail)
        })
        .collect()
}

/// The temp b-trees a plan uses, each as the text SQLite prints after `USE TEMP B-TREE` (`FOR ORDER BY`, `FOR DISTINCT`).
pub fn temps(plan: &Plan) -> Vec<String> {
    plan.steps
        .iter()
        .filter_map(|s| s.detail.split_once("USE TEMP B-TREE ").map(|(_, used)| used.to_string()))
        .collect()
}

/// The plan with `why` as its first line, for a failed guard's message.
fn failure(plan: &Plan, why: &str) -> String {
    format!("{why}\nthe plan:\n{}", steps_of(plan).join("\n"))
}

/// Why `plan` sorts or materializes, if it does: a temp b-tree (`USE TEMP B-TREE`, for ORDER BY, GROUP BY or DISTINCT), a
/// `MATERIALIZE` step (a CTE or subquery built as a table), or an `AUTOMATIC` index built for a join. Its message is the plan.
pub fn streaming_violation(plan: &Plan) -> Option<String> {
    plan.steps
        .iter()
        .find(|s| {
            s.detail.contains("TEMP B-TREE")
                || s.detail.starts_with("MATERIALIZE ")
                || s.detail.starts_with("AUTOMATIC ")
        })
        .map(|s| failure(plan, &format!("the plan is not streaming: {:?}", s.detail)))
}

/// Asserts that `plan` streams: no temp b-tree, no `MATERIALIZE`, no `AUTOMATIC` index.
pub fn assert_streaming(plan: &Plan) {
    let problem = streaming_violation(plan);
    assert!(problem.is_none(), "{}", problem.unwrap_or_default());
}

/// Why `plan` uses a temp b-tree that `allowed` does not name, if it does. Each name is the text after `USE TEMP B-TREE`
/// (see [`temps`]); an allowed b-tree the plan does not use is not a violation.
pub fn temps_violation(plan: &Plan, allowed: &[&str]) -> Option<String> {
    temps(plan)
        .into_iter()
        .find(|used| !allowed.contains(&used.as_str()))
        .map(|used| failure(plan, &format!("the plan uses a temp b-tree that is not allowed: {used:?}")))
}

/// Asserts that every temp b-tree `plan` uses is one of `allowed` (for example `&["FOR ORDER BY"]`).
pub fn assert_temps(plan: &Plan, allowed: &[&str]) {
    let problem = temps_violation(plan, allowed);
    assert!(problem.is_none(), "{}", problem.unwrap_or_default());
}

/// Why `plan` scans a table (or a subquery, or a table-valued function) without an index, if it does: a `SCAN` step with no
/// `USING` clause, other than `SCAN CONSTANT ROW`. The name is the one the step gives (the table, or its alias), and a
/// name in `allow` is not a violation. The plan does not know the schema, so a subquery's name needs allowing too.
pub fn bounded_violation(plan: &Plan, allow: &[&str]) -> Option<String> {
    plan.steps
        .iter()
        .find_map(|s| {
            let rest = s.detail.strip_prefix("SCAN ")?;
            if rest.contains("CONSTANT ROW") || rest.contains(" USING ") {
                return None;
            }
            let name = rest.split_whitespace().next()?;
            (!allow.contains(&name)).then(|| format!("a full scan of {name:?} with no index: {}", s.detail))
        })
        .map(|why| failure(plan, &why))
}

/// Asserts that `plan` has no full scan other than of the tables in `allow` (see [`bounded_violation`]).
pub fn assert_bounded(plan: &Plan, allow: &[&str]) {
    let problem = bounded_violation(plan, allow);
    assert!(problem.is_none(), "{}", problem.unwrap_or_default());
}

/// What a write touched, as [`write_fanout`] measures it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fanout {
    /// The rows the statement changed itself (its `execute` count, which excludes the triggers).
    pub primary: u64,
    /// Every row changed while the statement ran: its own, and those its triggers wrote (`sqlite3_total_changes`).
    pub total: u64,
}

impl Fanout {
    /// The rows the triggers changed: [`Fanout::total`] less [`Fanout::primary`].
    pub fn triggered(&self) -> u64 {
        self.total.saturating_sub(self.primary)
    }
}

const FANOUT: &str = "pg_fanout";

/// Runs the write `sql` with `params` inside a savepoint, measures the rows it changed, and rolls it back, so the
/// connection's rows are as they were. The degree of the write is the count of rows its statement selects: a test picks
/// it with the statement's `WHERE` (or its parameters). The trigger set is whatever triggers the connection's schema holds.
pub fn write_fanout<P: Params>(conn: &Connection, sql: &str, params: P) -> Result<Fanout> {
    conn.execute_batch(&format!("SAVEPOINT {FANOUT}"))?;
    let before = conn.total_changes();
    let ran = conn.execute(sql, params).map(|_| conn.changes());
    let total = conn.total_changes().saturating_sub(before);
    let undone = conn.execute_batch(&format!("ROLLBACK TO {FANOUT}; RELEASE {FANOUT}"));
    let primary = ran?;
    undone?;
    Ok(Fanout { primary, total })
}

/// Checks that the write `sql` (with `params`) changes at most `max_per_row` rows for each row it changes itself, its
/// triggers included: [`write_fanout`]'s `total <= max_per_row * primary`. The write is rolled back. Returns the
/// measurement, so a test can also check its exact counts; a write over the limit is an error that says so.
pub fn assert_write_fanout<P: Params>(conn: &Connection, sql: &str, params: P, max_per_row: u64) -> Result<Fanout> {
    let fanout = write_fanout(conn, sql, params)?;
    let limit = max_per_row.saturating_mul(fanout.primary);
    if fanout.total > limit {
        return Err(Error::Invalid(format!(
            "{sql}: {} rows changed in all, for the {} rows it changed itself (at most {max_per_row} per row)",
            fanout.total, fanout.primary
        )));
    }
    Ok(fanout)
}

/// One `sqlite_stat1` row: a table (`None` for its row count), or an index of it, with its statistic text. The text is
/// SQLite's format: the table's row count, then for an index the rows per distinct value of its first column, then of its
/// first two columns, and so on (`"1000000000 500000000 1"` for a two-column index on a column with two values).
pub type Stat<'a> = (&'a str, Option<&'a str>, &'a str);

const STATS: &str = "pg_billion_stats";

/// Runs `run` on `conn` with the planner's statistics set to `stats` (the rows written to `sqlite_stat1`), then rolls the
/// rows back. With no `stats`, `run` is called as it is. The first table of `stats` is analyzed first, which creates
/// `sqlite_stat1` when the connection has none; its own rows are replaced by `stats`, and the planner's statistics are
/// loaded from the table by an `ANALYZE` of `sqlite_stat1` (SQLite loads statistics when it reads a schema, and an `ANALYZE`
/// emits that load). The rollback removes the rows and the table, but the connection keeps the statistics it loaded: a test
/// runs its no-statistics guards first, or on a connection of its own, and says which.
pub fn with_billion_stats<T>(
    conn: &Connection,
    stats: &[Stat<'_>],
    run: impl FnOnce(&Connection) -> Result<T>,
) -> Result<T> {
    let Some(&(table, _, _)) = stats.first() else {
        return run(conn);
    };
    conn.execute_batch(&format!("SAVEPOINT {STATS}"))?;
    let loaded = load_stats(conn, table, stats).and_then(|()| run(conn));
    let undone = conn.execute_batch(&format!("ROLLBACK TO {STATS}; RELEASE {STATS}"));
    let value = loaded?;
    undone?;
    Ok(value)
}

/// Writes `stats` into `sqlite_stat1` (creating it through an `ANALYZE` of `table`) and loads them into the planner.
fn load_stats(conn: &Connection, table: &str, stats: &[Stat<'_>]) -> Result<()> {
    conn.execute_batch(&format!("ANALYZE {table}"))?;
    // The ANALYZE above wrote the rows it has: a name with none left has none to clear, which is normal, so the count is logged.
    let mut cleared = 0;
    for &(name, _, _) in stats {
        cleared += conn.execute("DELETE FROM sqlite_stat1 WHERE tbl = ?1", params![name])?;
    }
    tracing::debug!(cleared, "fixture.stats.cleared");
    for &(name, index, stat) in stats {
        crate::error::changed_rows(
            conn.execute("INSERT INTO sqlite_stat1(tbl, idx, stat) VALUES (?1, ?2, ?3)", params![name, index, stat])?,
            1,
        )?;
    }
    conn.execute_batch("ANALYZE sqlite_stat1")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table with an index (`t`), one without (`u`), a table `a` whose insert a trigger writes into `log`.
    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE t(id INTEGER PRIMARY KEY, k INTEGER, v TEXT);
             CREATE INDEX t_k ON t(k);
             CREATE TABLE u(id INTEGER PRIMARY KEY, k INTEGER, v TEXT);
             CREATE TABLE a(id INTEGER PRIMARY KEY, v TEXT);
             CREATE TABLE log(id INTEGER PRIMARY KEY, a_id INTEGER, v TEXT);
             CREATE TRIGGER a_log AFTER INSERT ON a BEGIN INSERT INTO log(a_id, v) VALUES (NEW.id, NEW.v); END;",
        )
        .unwrap();
        conn
    }

    #[test]
    fn a_table_with_an_index_seeks_and_one_without_scans() {
        let conn = db();
        let seek = Plan::of(&conn, "SELECT v FROM t WHERE k = 5").unwrap();
        assert_bounded(&seek, &[]);
        assert_streaming(&seek);
        let scan = Plan::of(&conn, "SELECT v FROM u WHERE k = 5").unwrap();
        assert!(bounded_violation(&scan, &[]).is_some(), "{:?}", steps_of(&scan));
        assert_bounded(&scan, &["u"]);
    }

    #[test]
    fn an_order_by_without_an_index_needs_a_sorter() {
        let conn = db();
        let sorted = Plan::of(&conn, "SELECT v FROM u ORDER BY v").unwrap();
        assert!(sorted.sorter);
        assert!(streaming_violation(&sorted).is_some());
        assert_eq!(temps(&sorted), vec!["FOR ORDER BY"]);
        assert_temps(&sorted, &["FOR ORDER BY"]);
        assert!(temps_violation(&sorted, &[]).is_some());
        assert!(steps_of(&sorted).iter().any(|s| s == "USE TEMP B-TREE FOR ORDER BY"), "{:?}", steps_of(&sorted));
    }

    #[test]
    fn an_order_by_the_rowid_streams() {
        let conn = db();
        let plan = Plan::of(&conn, "SELECT v FROM u ORDER BY id").unwrap();
        assert!(!plan.sorter);
        assert_streaming(&plan);
        assert_temps(&plan, &[]);
    }

    #[test]
    fn a_materialized_cte_is_not_streaming() {
        let conn = db();
        let plan = Plan::of(&conn, "WITH c AS MATERIALIZED (SELECT v FROM u) SELECT v FROM c").unwrap();
        assert!(streaming_violation(&plan).is_some(), "{:?}", steps_of(&plan));
    }

    #[test]
    fn a_trigger_that_writes_a_second_table_is_in_the_census() {
        let conn = db();
        let plan = Plan::of(&conn, "INSERT INTO a(v) VALUES ('x')").unwrap();
        assert_eq!(plan.programs, 2, "the statement's program and its trigger's: {:?}", plan.opcodes);
        assert_eq!(plan.opcodes.get("Program"), Some(&1));
        assert!(plan.opcodes.get("Insert").copied().unwrap_or(0) >= 2, "{:?}", plan.opcodes);
    }

    #[test]
    fn a_write_fans_out_through_its_trigger_and_is_rolled_back() {
        let conn = db();
        let fanout = assert_write_fanout(&conn, "INSERT INTO a(v) VALUES ('x')", [], 2).unwrap();
        assert_eq!(fanout, Fanout { primary: 1, total: 2 });
        assert_eq!(fanout.triggered(), 1);
        let refused = assert_write_fanout(&conn, "INSERT INTO a(v) VALUES ('y')", [], 1);
        assert!(refused.is_err(), "one trigger row per row is more than 1");
        let rows: i64 = conn.query_row("SELECT count(*) FROM a", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0, "the measured writes are rolled back");
    }

    #[test]
    fn billion_stats_are_loaded_for_the_closure_and_their_rows_are_rolled_back() {
        let conn = db();
        let seen: String =
            with_billion_stats(&conn, &[("t", None, "1000000000"), ("t", Some("t_k"), "1000000000 1")], |c| {
                let stat: String =
                    c.query_row("SELECT stat FROM sqlite_stat1 WHERE tbl = 't' AND idx IS NULL", [], |r| r.get(0))?;
                Ok(stat)
            })
            .unwrap();
        assert_eq!(seen, "1000000000");
        let left: i64 =
            conn.query_row("SELECT count(*) FROM sqlite_master WHERE name = 'sqlite_stat1'", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0, "the rollback removes sqlite_stat1 again");
    }

    #[test]
    fn steps_are_indented_by_their_depth() {
        let conn = db();
        let plan = Plan::of(&conn, "SELECT v FROM t WHERE k IN (SELECT k FROM u)").unwrap();
        let steps = steps_of(&plan);
        assert_eq!(steps.len(), plan.steps.len());
        assert!(steps.iter().all(|s| !s.is_empty()));
    }
}
