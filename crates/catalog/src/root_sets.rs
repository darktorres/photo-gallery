//! The lane totals' counts per set of roots (`root_sets`, LANE_TOTALS_PLAN D17): one row per distinct set of roots that
//! files' present links reach. The triggers of version 5 (`migrations/v5_scope_counts.sql`) keep the rows as links and
//! files change; this module holds what is not a trigger: the backfill (the migration's step and the rebuild's derive, one
//! definition), and the remap a root change makes, in the same transaction as the change of `roots`.

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::convert::Source;
use crate::error::Result;
use pg_model::rules::PathRules;

/// The backfill: every file's set (its present links' roots under `folder_roots`, ascending, comma-separated), counted into
/// its set's row. A file is counted once per set (one set per file). The marks are the counts of the file's current run
/// marks, and the run each is at is the largest one among them, as the triggers keep it. Ordering inside `group_concat`
/// follows the subquery's `ORDER BY`, which SQLite keeps for an aggregate over an ordered subquery.
const BACKFILL: &str = "\
INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
WITH fset AS (
    SELECT file_id, group_concat(root, ',') AS roots FROM (
        SELECT DISTINCT l.file_id AS file_id, fr.root AS root
        FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
        WHERE l.missing = 0 AND fr.root IS NOT NULL
        ORDER BY l.file_id, fr.root)
    GROUP BY file_id),
st AS (
    SELECT fs.roots AS roots, s.p AS p, s.be AS be, s.u AS u, s.bu AS bu
    FROM fset fs JOIN scope_state s ON s.file_id = fs.file_id),
mx AS (
    SELECT roots,
        max(CASE WHEN p = 1 AND u IS NOT NULL THEN u END) AS mu,
        max(CASE WHEN be = 1 AND bu IS NOT NULL THEN bu END) AS mbu
    FROM st GROUP BY roots)
SELECT st.roots, count(*), sum(st.p), sum(st.be),
    coalesce(sum(st.p = 1 AND st.u IS NOT NULL AND st.u = mx.mu), 0), coalesce(mx.mu, 0),
    coalesce(sum(st.be = 1 AND st.bu IS NOT NULL AND st.bu = mx.mbu), 0), coalesce(mx.mbu, 0)
FROM st JOIN mx ON mx.roots = st.roots
GROUP BY st.roots";

/// Makes `root_sets` from the rows of `files`, `links` and `roots` (the derived table is emptied first, so the backfill
/// is repeatable).
pub(crate) fn backfill(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM root_sets", [])?;
    conn.execute(BACKFILL, [])?;
    Ok(())
}

/// The migration's conversion step (`Step::Rust`): the backfill, in the migration's transaction.
pub(crate) fn backfill_step(tx: &Transaction<'_>, _source: Source, _rules: PathRules) -> Result<()> {
    backfill(tx)
}

/// One row's counts, as `root_sets` holds them.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(crate) struct Counts {
    pub present: i64,
    pub pending: i64,
    pub borders_due: i64,
    pub marks: i64,
    pub marks_run: i64,
    pub borders_marks: i64,
    pub borders_marks_run: i64,
}

impl Counts {
    /// Adds another row's counts to this one's, by the marks rule the triggers use: a mark run later than this one's
    /// restarts the count at the other's, the same run adds to it, and an earlier one is ignored.
    fn add(&mut self, other: Counts) {
        self.present += other.present;
        self.pending += other.pending;
        self.borders_due += other.borders_due;
        (self.marks, self.marks_run) = merge_run(self.marks, self.marks_run, other.marks, other.marks_run);
        (self.borders_marks, self.borders_marks_run) =
            merge_run(self.borders_marks, self.borders_marks_run, other.borders_marks, other.borders_marks_run);
    }
}

fn merge_run(count: i64, run: i64, other: i64, other_run: i64) -> (i64, i64) {
    if other_run > run {
        (other, other_run)
    } else if other_run == run {
        (count + other, run)
    } else {
        (count, run)
    }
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
/// (one per distinct set), not over the files.
pub(crate) fn remap(conn: &Connection, from: &[i64], to: Option<i64>) -> Result<()> {
    if from.is_empty() {
        return Ok(());
    }
    let rows: Vec<(String, Counts)> = {
        let mut stmt = conn.prepare(
            "SELECT roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run FROM root_sets",
        )?;
        let mapped = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                Counts {
                    present: r.get(1)?,
                    pending: r.get(2)?,
                    borders_due: r.get(3)?,
                    marks: r.get(4)?,
                    marks_run: r.get(5)?,
                    borders_marks: r.get(6)?,
                    borders_marks_run: r.get(7)?,
                },
            ))
        })?;
        mapped.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (key, counts) in rows {
        let ids = ids_of(&key)?;
        if !ids.iter().any(|id| from.contains(id)) {
            continue;
        }
        conn.execute("DELETE FROM root_sets WHERE roots = ?1", [&key])?;
        let mut kept: Vec<i64> = ids.into_iter().filter(|id| !from.contains(id)).collect();
        if let Some(root) = to {
            kept.push(root);
        }
        kept.sort_unstable();
        kept.dedup();
        let Some(new_key) = key_of(&kept) else { continue };
        let mut merged = conn
            .query_row(
                "SELECT present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run \
                 FROM root_sets WHERE roots = ?1",
                [&new_key],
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
            .optional()?
            .unwrap_or_default();
        merged.add(counts);
        conn.execute(
            "INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(roots) DO UPDATE SET present = excluded.present, pending = excluded.pending, \
             borders_due = excluded.borders_due, marks = excluded.marks, marks_run = excluded.marks_run, \
             borders_marks = excluded.borders_marks, borders_marks_run = excluded.borders_marks_run",
            params![
                new_key,
                merged.present,
                merged.pending,
                merged.borders_due,
                merged.marks,
                merged.marks_run,
                merged.borders_marks,
                merged.borders_marks_run
            ],
        )?;
    }
    Ok(())
}
