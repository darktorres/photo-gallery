//! The lane totals' counts per set of roots (`root_sets`, LANE_TOTALS_PLAN D17): one row per distinct set of roots that
//! files' present links reach. The triggers of version 5 (`migrations/v5_scope_counts.sql`) keep the rows as links and
//! files change; this module holds what is not a trigger: the fill the migration owes (`fill_owed`, in commits of files, run
//! by the open that migrates), the one-statement backfill (the rebuild's derive and a folder's merge), and the remap a root
//! change makes, in the same transaction as the change of `roots`.

use pg_model::progress::PreparePhase;
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;
use crate::progress::PrepareProgress;
use crate::transaction::write_transaction;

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

/// The files a commit of the fill takes. It is the unit a stop can lose (the chunk in progress), not a limit on memory: a
/// chunk's rows are one per set of roots.
const FILL_FILES: i64 = 10_000;

/// One commit's share of the fill: the files with id in `(after, upto]`, aggregated per set, and merged into the rows the
/// earlier commits made by the triggers' rule (`excluded` is this chunk's row, the marks merge as [`Counts::add`] does). The
/// merge is associative, so any split of the files into chunks gives the rows of [`BACKFILL`].
const FILL_CHUNK: &str = "\
INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
WITH fset AS (
    SELECT file_id, group_concat(root, ',') AS roots FROM (
        SELECT DISTINCT l.file_id AS file_id, fr.root AS root
        FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
        WHERE l.missing = 0 AND fr.root IS NOT NULL AND l.file_id > ?1 AND l.file_id <= ?2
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
GROUP BY st.roots
ON CONFLICT(roots) DO UPDATE SET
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
    borders_marks_run = max(root_sets.borders_marks_run, excluded.borders_marks_run)";

/// Makes `root_sets` from the rows of `files`, `links` and `roots` in one statement (the derived table is emptied first, so
/// the backfill is repeatable). A whole recount is a complete fill, so nothing is owed after it.
pub(crate) fn backfill(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM root_sets", [])?;
    conn.execute(BACKFILL, [])?;
    // A complete fill's state: nothing owed, and its progress at the library's end (the last file id, and every file counted),
    // as a fill in commits leaves it.
    conn.execute("UPDATE meta SET value = 0 WHERE key = 'root_sets_owed'", [])?;
    conn.execute("UPDATE meta SET value = (SELECT coalesce(max(id), 0) FROM files) WHERE key = 'root_sets_after'", [])?;
    conn.execute("UPDATE meta SET value = (SELECT count(*) FROM files) WHERE key = 'root_sets_done'", [])?;
    Ok(())
}

/// Whether the fill is owed (`meta.root_sets_owed`, set by the migration): the rows are not all there until it is done.
pub(crate) fn owed(conn: &Connection) -> Result<bool> {
    let owed: i64 =
        conn.query_row("SELECT coalesce((SELECT value FROM meta WHERE key = 'root_sets_owed'), 0)", [], |r| r.get(0))?;
    Ok(owed != 0)
}

/// The fill the migration owes, in commits of [`FILL_FILES`] files. Reported to `progress` as it goes.
pub(crate) fn fill_owed(conn: &Connection, progress: &dyn PrepareProgress) -> Result<()> {
    fill_owed_in(conn, progress, FILL_FILES)
}

/// The fill with `files` files to a commit. Each commit makes its files' rows and moves `meta.root_sets_after` past them in
/// the same transaction, so a stop loses only the chunk in progress, and the next open goes on from the last commit. It
/// runs under the exclusive hold: no link or file changes while it runs, so no trigger's row and no fill's row mix.
pub(crate) fn fill_owed_in(conn: &Connection, progress: &dyn PrepareProgress, files: i64) -> Result<()> {
    if !owed(conn)? {
        return Ok(());
    }
    // The catalog's own count of its files (`counts`): counting them took 62 s at 97.6 million, before the first report.
    let of: i64 = conn.query_row("SELECT files FROM counts WHERE id = 1", [], |r| r.get(0))?;
    while !fill_one(conn, files)? {
        let done: i64 = conn.query_row("SELECT value FROM meta WHERE key = 'root_sets_done'", [], |r| r.get(0))?;
        progress.phase(PreparePhase::Totals { done, of });
    }
    Ok(())
}

/// One commit of the fill: the next `files` files after `root_sets_after`. `true` when none is left, and then nothing is
/// owed any more.
pub(crate) fn fill_one(conn: &Connection, files: i64) -> Result<bool> {
    let tx = write_transaction(conn)?;
    crate::schema::name_the_build(&tx)?;
    let after: i64 = tx.query_row("SELECT value FROM meta WHERE key = 'root_sets_after'", [], |r| r.get(0))?;
    let upto: Option<i64> = tx.query_row(
        "SELECT max(id) FROM (SELECT id FROM files WHERE id > ?1 ORDER BY id LIMIT ?2)",
        params![after, files],
        |r| r.get(0),
    )?;
    let Some(upto) = upto else {
        tx.execute("UPDATE meta SET value = 0 WHERE key = 'root_sets_owed'", [])?;
        tx.commit()?;
        return Ok(true);
    };
    tx.execute(FILL_CHUNK, params![after, upto])?;
    let taken: i64 =
        tx.query_row("SELECT count(*) FROM files WHERE id > ?1 AND id <= ?2", params![after, upto], |r| r.get(0))?;
    tx.execute("UPDATE meta SET value = ?1 WHERE key = 'root_sets_after'", [upto])?;
    tx.execute("UPDATE meta SET value = value + ?1 WHERE key = 'root_sets_done'", [taken])?;
    tx.commit()?;
    Ok(false)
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

/// The key of the set of roots that a file reaches now: the roots of its present links' folders, ascending, built as the
/// triggers build it (one scan of `roots` in id order). `file` is the SQL expression for the file's id. The inner alias is
/// `k`, so it does not shadow an outer `l` that the caller's query may use.
fn file_key(file: &str) -> String {
    format!(
        "(SELECT group_concat(r.id, ',') FROM roots r WHERE EXISTS (
            SELECT 1 FROM links k JOIN folder_roots fr ON fr.folder_id = k.folder_id
            WHERE k.file_id = {file} AND k.missing = 0 AND fr.root = r.id))"
    )
}

/// The files with a present link under `folder` (the folder and its subtree, as the tree is now), each with the key of its
/// set now. Taken before a folder moves, these are the files whose sets the move may change (see [`rescope`]).
pub(crate) fn under(conn: &Connection, folder: i64) -> Result<Vec<(i64, Option<String>)>> {
    let sql = format!(
        "WITH RECURSIVE sub(id) AS (
            SELECT ?1 UNION ALL SELECT f.id FROM folders f JOIN sub ON f.parent_id = sub.id)
         SELECT DISTINCT l.file_id, {key} FROM links l
         WHERE l.missing = 0 AND l.folder_id IN (SELECT id FROM sub)",
        key = file_key("l.file_id")
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([folder], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// After a folder moved, the sets of the files in `before` (from [`under`], taken before the move) may have changed: each
/// file whose set changed leaves its old row and joins its new one. The contributions are the triggers' own rules (the
/// link delete and insert triggers), applied to a file's whole contribution at once. Exact for a move that touches no link,
/// which is the case of a plain move: a merge re-points links (and moves folders) without the triggers' view of the tree,
/// so it is recounted with [`backfill`] instead.
pub(crate) fn rescope(conn: &Connection, before: &[(i64, Option<String>)]) -> Result<()> {
    for (file, old) in before {
        let now: Option<String> = conn.query_row(&format!("SELECT {}", file_key("?1")), [file], |r| r.get(0))?;
        if now == *old {
            continue;
        }
        if let Some(key) = old {
            leave(conn, *file, key)?;
        }
        if let Some(key) = now.as_deref() {
            join(conn, *file, key)?;
        }
    }
    Ok(())
}

/// Takes file `file`'s contribution out of the row of set `key` (the triggers' delete rule: a file's state as it is now).
fn leave(conn: &Connection, file: i64, key: &str) -> Result<()> {
    conn.execute(
        "UPDATE root_sets SET
            present = root_sets.present - 1,
            pending = root_sets.pending - s.p,
            borders_due = root_sets.borders_due - s.be,
            borders_marks = root_sets.borders_marks - (s.be AND s.bu IS root_sets.borders_marks_run),
            marks = root_sets.marks - (s.p AND s.u IS root_sets.marks_run)
         FROM scope_state s
         WHERE s.file_id = ?1 AND root_sets.roots = ?2",
        params![file, key],
    )?;
    Ok(())
}

/// Adds file `file`'s contribution to the row of set `key`, creating the row (the triggers' insert rule).
fn join(conn: &Connection, file: i64, key: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
         SELECT ?2, 1, s.p, s.be,
            (s.p AND s.u IS NOT NULL), coalesce(s.u, 0) * (s.p AND s.u IS NOT NULL),
            (s.be AND s.bu IS NOT NULL), coalesce(s.bu, 0) * (s.be AND s.bu IS NOT NULL)
         FROM scope_state s WHERE s.file_id = ?1
         ON CONFLICT(roots) DO UPDATE SET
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
            borders_marks_run = max(root_sets.borders_marks_run, excluded.borders_marks_run)",
        params![file, key],
    )?;
    Ok(())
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
