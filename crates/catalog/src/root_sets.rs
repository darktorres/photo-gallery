//! The lane totals' counts per set of roots (`root_sets`, LANE_TOTALS_PLAN D17): one row per distinct set of roots that
//! files' present links reach. The triggers (`migrations/v5_scope_counts.sql`, gated by `migrations/v6_root_sets_gate.sql`,
//! a new link's made again by `migrations/v7_folder_roots.sql`) keep the rows as links and files change. They find a link's
//! root in `folder_roots`, a row for each folder under a root, which version 7's own triggers keep as the tree and the roots
//! change. This module holds what is not a trigger:
//!
//! - the count of the files the triggers have not met ([`fill`]): the Upgrade's last step runs it in batches
//!   (`upgrade::Step::RootSets`), and a rebuild's derive over every file at once ([`backfill`]);
//! - the difference a folder's move or merge makes ([`across_a_move`]): the sets follow the tree, which no trigger watches;
//! - the remap a root change makes ([`remap`]), in the same transaction as the change of `roots`.
//!
//! **The gate.** `meta.upgrade_root_sets` is the file id the count has reached ([`counted_below`]). A file below it is counted,
//! and the triggers keep it; one at or past it is in no row, and the triggers leave it alone. [`IDLE`] is "all counted".
//! While it is anything else the totals are unknown (`cursors::root_set_total`), never a partial sum.

use rusqlite::{Connection, OptionalExtension, params};

use crate::counts::IDLE;
use crate::error::Result;
use crate::step::Step;

/// What an `INSERT` into `root_sets` does when the set has its row: the counts add up, and the marks follow the triggers'
/// rule: a mark run later than the row's restarts the count at the new one's, the same run adds to it, and an earlier one is
/// ignored. The merge is associative, so any split of the files into batches gives the same rows.
macro_rules! merge_into_the_row {
    () => {
        "ON CONFLICT(roots) DO UPDATE SET
            present = root_sets.present + excluded.present,
            pending = root_sets.pending + excluded.pending,
            borders_due = root_sets.borders_due + excluded.borders_due,
            marks = CASE WHEN excluded.marks_run > root_sets.marks_run THEN excluded.marks
                         WHEN excluded.marks_run = root_sets.marks_run THEN root_sets.marks + excluded.marks
                         ELSE root_sets.marks END,
            marks_run = max(root_sets.marks_run, excluded.marks_run),
            borders_marks = CASE WHEN excluded.borders_marks_run > root_sets.borders_marks_run THEN excluded.borders_marks
                                 WHEN excluded.borders_marks_run = root_sets.borders_marks_run
                                     THEN root_sets.borders_marks + excluded.borders_marks
                                 ELSE root_sets.borders_marks END,
            borders_marks_run = max(root_sets.borders_marks_run, excluded.borders_marks_run)"
    };
}

/// The count of the files with an id in `[?1, ?2)`, merged into the rows there are.
///
/// Each folder the files are in has its root read once (`rooted`), however many of the files it holds. A file's set is
/// its present links' roots, ascending and comma-separated: `group_concat` follows the subquery's `ORDER BY`, which SQLite
/// keeps for an aggregate over an ordered subquery. The files are then counted by set and state (`tallied`), a few rows
/// whatever the files, and the marks of a set are those of the latest run among its files, as the triggers keep them.
///
/// The links are read by `links_file`, whatever the planner's statistics say: the range is of files, and another index would
/// read every link of the library to find them.
const FILL: &str = concat!(
    "INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
     WITH here AS MATERIALIZED (
         SELECT DISTINCT folder_id FROM links INDEXED BY links_file
         WHERE file_id >= ?1 AND file_id < ?2 AND missing = 0),
     rooted AS MATERIALIZED (
         SELECT h.folder_id AS folder_id, fr.root AS root
         FROM here h CROSS JOIN folder_roots fr ON fr.folder_id = h.folder_id WHERE fr.root IS NOT NULL),
     fset AS (
         SELECT file_id, group_concat(root, ',') AS roots FROM (
             SELECT DISTINCT l.file_id AS file_id, r.root AS root
             FROM links l INDEXED BY links_file CROSS JOIN rooted r ON r.folder_id = l.folder_id
             WHERE l.file_id >= ?1 AND l.file_id < ?2 AND l.missing = 0
             ORDER BY l.file_id, r.root)
         GROUP BY file_id),
     tallied AS MATERIALIZED (
         SELECT fs.roots AS roots, s.p AS p, s.be AS be, CASE WHEN s.p THEN s.u END AS u, CASE WHEN s.be THEN s.bu END AS bu,
             count(*) AS n
         FROM fset fs CROSS JOIN file_scope_state s ON s.file_id = fs.file_id
         GROUP BY 1, 2, 3, 4, 5),
     latest AS (SELECT roots, max(u) AS u, max(bu) AS bu FROM tallied GROUP BY roots)
     SELECT t.roots, sum(t.n), sum(t.n * t.p), sum(t.n * t.be),
         sum(t.n * (t.u IS NOT NULL AND t.u IS m.u)), coalesce(m.u, 0),
         sum(t.n * (t.bu IS NOT NULL AND t.bu IS m.bu)), coalesce(m.bu, 0)
     FROM tallied t JOIN latest m ON m.roots = t.roots
     GROUP BY t.roots ",
    merge_into_the_row!()
);

/// The file id the count has reached: the files below it are counted, [`IDLE`] when every file is.
pub(crate) fn counted_below(conn: &Connection) -> rusqlite::Result<i64> {
    conn.prepare_cached("SELECT value FROM meta WHERE key = ?1")?.query_row([Step::RootSets.key()], |r| r.get(0))
}

fn set_counted_below(conn: &Connection, file: i64) -> rusqlite::Result<()> {
    let changed = conn
        .prepare_cached("UPDATE meta SET value = ?1 WHERE key = ?2")?
        .execute(params![file, Step::RootSets.key()])?;
    match changed {
        1 => Ok(()),
        other => Err(rusqlite::Error::StatementChangedRows(other)),
    }
}

/// Counts the files with an id in `[lo, hi)` into their sets' rows. The caller moves the gate past them in the same write
/// transaction. Returns the set rows made or changed (zero when no file in the range is linked).
pub(crate) fn fill(conn: &Connection, lo: i64, hi: i64) -> rusqlite::Result<usize> {
    conn.prepare_cached(FILL)?.execute([lo, hi])
}

/// Makes `folder_roots` from the rows of `folders` and `roots`: each root's folder and the folders under it, down to the next
/// root (`migrations/v7_folder_roots.sql` made them so, and its triggers keep them). The rows there are go first.
fn derive_folder_roots(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "DELETE FROM folder_roots;
         INSERT INTO folder_roots(folder_id, root)
         WITH RECURSIVE sub(id, root) AS (
             SELECT folder_id, id FROM roots
             UNION
             SELECT c.id, sub.root FROM sub JOIN folders c ON c.parent_id = sub.id
             WHERE NOT EXISTS (SELECT 1 FROM roots r WHERE r.folder_id = c.id))
         SELECT id, root FROM sub;",
    )
}

/// Makes `folder_roots`, then `root_sets`, from the rows of `files`, `links`, `folders` and `roots`, the counts in one
/// statement (a rebuild's derive). The rows there are go first, so it is repeatable, and every file is counted after it.
pub(crate) fn backfill(conn: &Connection) -> Result<()> {
    derive_folder_roots(conn)?;
    conn.execute_batch("DELETE FROM root_sets")?;
    let sets = fill(conn, 0, IDLE)?;
    tracing::debug!(sets, "root sets counted by the derive");
    set_counted_below(conn, IDLE)?;
    Ok(())
}

/// One row's counts, as `root_sets` holds them.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Counts {
    present: i64,
    pending: i64,
    borders_due: i64,
    marks: i64,
    marks_run: i64,
    borders_marks: i64,
    borders_marks_run: i64,
}

/// Adds `counts` to the row of set `key`, making the row when the set has none.
fn add(conn: &Connection, key: &str, counts: &Counts) -> rusqlite::Result<()> {
    let changed = conn
        .prepare_cached(concat!(
            "INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ",
            merge_into_the_row!()
        ))?
        .execute(params![
            key,
            counts.present,
            counts.pending,
            counts.borders_due,
            counts.marks,
            counts.marks_run,
            counts.borders_marks,
            counts.borders_marks_run
        ])?;
    // An insert or an upsert of the set's row: exactly one row either way.
    crate::error::expect_one(changed)
}

/// What a file adds to its set's row: its state, as the view `file_scope_state` has it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct State {
    pending: bool,
    borders_due: bool,
    run: Option<i64>,
    borders_run: Option<i64>,
}

impl State {
    /// The state in the four columns of `row` from `at` (`p`, `be`, `u`, `bu`), or `None` when they are the NULLs of a file
    /// that is not there.
    fn read(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Option<State>> {
        let Some(pending) = row.get::<_, Option<bool>>(at)? else { return Ok(None) };
        Ok(Some(State { pending, borders_due: row.get(at + 1)?, run: row.get(at + 2)?, borders_run: row.get(at + 3)? }))
    }

    /// The counts the file alone makes: the triggers' insert rule.
    fn counts(self) -> Counts {
        let mark = self.run.filter(|_| self.pending);
        let borders_mark = self.borders_run.filter(|_| self.borders_due);
        Counts {
            present: 1,
            pending: i64::from(self.pending),
            borders_due: i64::from(self.borders_due),
            marks: i64::from(mark.is_some()),
            marks_run: mark.unwrap_or(0),
            borders_marks: i64::from(borders_mark.is_some()),
            borders_marks_run: borders_mark.unwrap_or(0),
        }
    }
}

/// Takes a file of state `state` out of the row of set `key`: the triggers' delete rule (a mark is in the count only when it
/// is of the row's run).
fn leave(conn: &Connection, key: &str, state: State) -> rusqlite::Result<()> {
    // The row of the set the file is in: one row, which the file's own count is taken from.
    let changed = conn
        .prepare_cached(
            "UPDATE root_sets SET
                present = present - 1,
                pending = pending - ?2,
                borders_due = borders_due - ?3,
                marks = marks - (?2 AND ?4 IS marks_run),
                borders_marks = borders_marks - (?3 AND ?5 IS borders_marks_run)
             WHERE roots = ?1",
        )?
        .execute(params![key, state.pending, state.borders_due, state.run, state.borders_run])?;
    match changed {
        1 => Ok(()),
        other => Err(rusqlite::Error::StatementChangedRows(other)),
    }
}

/// The key of the set of roots that a file reaches now: the roots of its present links' folders, ascending, built as the
/// triggers build it: one scan of `roots`, in id order because it is `NOT INDEXED` (SQLite would scan the narrower index of
/// `folder_id`, in folder order, and make another key of the same set). `file` is the SQL expression for the file's id. The
/// inner alias is `k`, so it does not shadow an outer `l` that the caller's query may use.
fn file_key(file: &str) -> String {
    format!(
        "(SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
            SELECT 1 FROM links k JOIN folder_roots fr ON fr.folder_id = k.folder_id
            WHERE k.file_id = {file} AND k.missing = 0 AND fr.root = r.id))"
    )
}

/// Runs `change`, which moves or merges folder rows and may re-point links and roots with them, and keeps the sets exact
/// across it. `folders` are the folders it works on: every file whose set or state it changes has a present link in one of
/// their subtrees, as the tree is before it.
///
/// A file's set follows the tree (`folders.parent_id`) and the roots, which no trigger watches, and a trigger that fires in
/// the middle of a merge sees a tree that is half changed. So the files' sets and states are taken down first; `change`
/// runs with the gate closed, which silences the triggers; and the files that differ afterwards leave the row they were in
/// and join the one they are in now. The caller's write transaction holds all of it, so no one sees the gate closed. The
/// work is the files under `folders`, and the list is a temporary table, on disk (`temp_store`).
///
/// A `change` that fails is settled too, so the sets hold for whatever it left.
pub(crate) fn across_a_move<T>(conn: &Connection, folders: &[i64], change: impl FnOnce() -> Result<T>) -> Result<T> {
    let counted = counted_below(conn)?;
    if counted == 0 {
        // No file is counted yet: there is nothing to keep, and the triggers are silent already.
        return change();
    }
    conn.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS moving_files(file_id INTEGER PRIMARY KEY, roots TEXT, p INTEGER NOT NULL,
             be INTEGER NOT NULL, u INTEGER, bu INTEGER);
         DELETE FROM temp.moving_files;",
    )?;
    // A file under two of the folders is taken once (`OR IGNORE`): the count is the files taken, and zero is a folder
    // with no file under it.
    let mut taken = 0_usize;
    for folder in folders {
        taken += conn.execute(
            &format!(
                "INSERT OR IGNORE INTO temp.moving_files(file_id, roots, p, be, u, bu)
                 WITH RECURSIVE sub(id) AS (
                     SELECT ?1 UNION ALL SELECT f.id FROM folders f JOIN sub ON f.parent_id = sub.id),
                 under AS (
                     SELECT DISTINCT l.file_id AS file_id FROM links l
                     WHERE l.missing = 0 AND l.folder_id IN (SELECT id FROM sub))
                 SELECT s.file_id, {key}, s.p, s.be, s.u, s.bu
                 FROM under CROSS JOIN scope_state s ON s.file_id = under.file_id",
                key = file_key("s.file_id")
            ),
            [folder],
        )?;
    }
    tracing::debug!(folders = folders.len(), taken, "files taken down for a move");
    set_counted_below(conn, 0)?;
    let changed = change();
    let settled = set_counted_below(conn, counted).and_then(|()| settle(conn));
    let value = changed?;
    settled?;
    Ok(value)
}

/// Applies the difference between the files of `moving_files` as they were taken down and as they are now.
fn settle(conn: &Connection) -> rusqlite::Result<()> {
    let mut read = conn.prepare(&format!(
        "SELECT m.roots, m.p, m.be, m.u, m.bu, {key}, s.p, s.be, s.u, s.bu
         FROM temp.moving_files m LEFT JOIN scope_state s ON s.file_id = m.file_id",
        key = file_key("m.file_id")
    ))?;
    let mut rows = read.query([])?;
    while let Some(row) = rows.next()? {
        let was: (Option<String>, Option<State>) = (row.get(0)?, State::read(row, 1)?);
        let now: (Option<String>, Option<State>) = (row.get(5)?, State::read(row, 6)?);
        if was == now {
            continue;
        }
        if let (Some(key), Some(state)) = was {
            leave(conn, &key, state)?;
        }
        if let (Some(key), Some(state)) = now {
            add(conn, &key, &state.counts())?;
        }
    }
    drop(rows);
    drop(read);
    conn.execute_batch("DELETE FROM temp.moving_files")?;
    Ok(())
}

/// The key of a set of root ids: ascending, comma-separated (`2,9,10`), or `None` for the empty set (no row).
fn key_of(ids: &[i64]) -> Option<String> {
    if ids.is_empty() {
        return None;
    }
    Some(ids.iter().map(i64::to_string).collect::<Vec<_>>().join(","))
}

/// The root ids a key names.
fn ids_of(key: &str) -> Result<Vec<i64>> {
    // A key the triggers and the remap wrote is always ids; a stored key that is not is a damaged catalog.
    key.split(',')
        .map(|part| part.parse::<i64>().map_err(|_| rusqlite::Error::InvalidQuery))
        .collect::<rusqlite::Result<_>>()
        .map_err(Into::into)
}

/// Rewrites the sets that name a root of `from`: each such set loses those roots and gains `to` (when given). A set that
/// empties (its files reach no root now) leaves the table: its files are counted in no row. A rewritten set that is the
/// key of an existing row merges with it. Called in the same transaction as the change of `roots` (the roots' rows are
/// deleted or inserted before this, and the triggers see no link change in between). Work is one pass over the rows
/// (one per distinct set), not over the files. A file the count has not reached is in no row: it is counted under the roots
/// there are when the count reaches it.
pub(crate) fn remap(conn: &Connection, from: &[i64], to: Option<i64>) -> Result<()> {
    if from.is_empty() {
        return Ok(());
    }
    let keys: Vec<String> =
        conn.prepare("SELECT roots FROM root_sets")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    for key in keys {
        let ids = ids_of(&key)?;
        if !ids.iter().any(|id| from.contains(id)) {
            continue;
        }
        let counts = conn
            .query_row(
                "DELETE FROM root_sets WHERE roots = ?1 RETURNING present, pending, borders_due, marks, marks_run, \
                 borders_marks, borders_marks_run",
                [&key],
                |r| {
                    Ok(Counts {
                        present: r.get(0)?,
                        pending: r.get(1)?,
                        borders_due: r.get(2)?,
                        marks: r.get(3)?,
                        marks_run: r.get(4)?,
                        borders_marks: r.get(5)?,
                        borders_marks_run: r.get(6)?,
                    })
                },
            )
            .optional()?;
        let mut kept: Vec<i64> = ids.into_iter().filter(|id| !from.contains(id)).chain(to).collect();
        kept.sort_unstable();
        kept.dedup();
        if let (Some(key), Some(counts)) = (key_of(&kept), counts) {
            add(conn, &key, &counts)?;
        }
    }
    Ok(())
}

/// The state a catalog from version 4 comes to this build in: no file counted, every file owed.
#[cfg(test)]
pub(crate) fn owe(conn: &Connection) {
    conn.execute_batch("DELETE FROM root_sets").unwrap();
    set_counted_below(conn, 0).unwrap();
}

/// The statement of [`fill`], for the test of its plan.
#[cfg(test)]
pub(crate) fn fill_statement() -> &'static str {
    FILL
}
