//! The catalog's counts (2.6, D22): the one `counts` row, which the triggers in `baseline.sql` (the section that starts
//! `-- counts`) keep exact, and the recount of a family from the rows.
//!
//! A family is one table's counts ([`Family`]), with its own cursor. A row whose key is below the family's cursor is
//! counted: the triggers adjust the row for it. A row at or above the cursor is not counted yet, and a recount step counts
//! it when the cursor passes its key. [`IDLE`] (2^62) is every key: the state of a catalog whose counts are made. The keys
//! are the files' ids, which each family's table carries (`files.id`, `analysis.file_id`, `file_writes.file_id`,
//! `file_failures.file_id`).
//!
//! The SQL here and in the triggers names the queue's limit as 5 (`queue::MAX_ATTEMPTS`): a trigger can't take a
//! parameter, and a test pins the two together.

use pg_dbfile::expect_rows;
use rusqlite::{Connection, params, params_from_iter};

use crate::error::Result;
use crate::transaction::write_transaction;

/// The cursor of a family whose every key is counted.
pub(crate) const IDLE: i64 = 1 << 62;

/// The counts row, as the status and the work totals read it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Totals {
    pub(crate) files: u64,
    pub(crate) present: u64,
    pub(crate) pending: u64,
    pub(crate) borders_due: u64,
    pub(crate) analyzed: u64,
    pub(crate) failed: u64,
    pub(crate) failed_retryable: u64,
    pub(crate) writes: u64,
    pub(crate) writes_failed: u64,
    pub(crate) writes_left: u64,
}

/// The counts row. Several counts that must agree are read in one transaction, and the caller's is that one.
pub(crate) fn read(conn: &Connection) -> rusqlite::Result<Totals> {
    conn.query_row(
        "SELECT files, present, pending, borders_due, analyzed, failed, failed_retryable, writes, writes_failed, writes_left
         FROM counts WHERE id = 1",
        [],
        |r| {
            Ok(Totals {
                files: r.get(0)?,
                present: r.get(1)?,
                pending: r.get(2)?,
                borders_due: r.get(3)?,
                analyzed: r.get(4)?,
                failed: r.get(5)?,
                failed_retryable: r.get(6)?,
                writes: r.get(7)?,
                writes_failed: r.get(8)?,
                writes_left: r.get(9)?,
            })
        },
    )
}

/// One family of the counts: the table whose rows it counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Family {
    /// `files`: files, present, pending and borders_due.
    Files,
    /// `analysis`, by the presence of its file: analyzed and failed.
    Analysis,
    /// `file_writes`: writes, writes_failed and writes_left.
    Writes,
    /// `file_failures`, the import's rows the pass tries again by itself: failed_retryable.
    Retries,
}

const FAMILIES: [Family; 4] = [Family::Files, Family::Analysis, Family::Writes, Family::Retries];

/// One family's SQL. `totals` counts the rows whose key is in `[?1, ?2)`: `width` values, in the order `add` takes them.
struct Spec {
    totals: &'static str,
    width: usize,
    /// Adds the totals, then sets the family's cursor (the parameters: the totals in order, then the cursor).
    add: &'static str,
    reset: &'static str,
    /// Whether a row has a key at or above `?1`.
    above: &'static str,
    cursor: &'static str,
}

static FILES: Spec = Spec {
    totals: "SELECT count(*), coalesce(sum(missing = 0), 0), coalesce(sum(missing = 0 AND pending = 1), 0),
             coalesce(sum(missing = 0 AND pending = 0 AND borders_due = 1), 0)
             FROM files WHERE id >= ?1 AND id < ?2",
    width: 4,
    add: "UPDATE counts SET files = files + ?1, present = present + ?2, pending = pending + ?3,
          borders_due = borders_due + ?4, cur_files = ?5 WHERE id = 1",
    reset: "UPDATE counts SET files = 0, present = 0, pending = 0, borders_due = 0, cur_files = 0 WHERE id = 1",
    above: "SELECT EXISTS(SELECT 1 FROM files WHERE id >= ?1)",
    cursor: "SELECT cur_files FROM counts WHERE id = 1",
};

static ANALYSIS: Spec = Spec {
    totals: "SELECT coalesce(sum(f.missing = 0 AND a.error IS NULL), 0),
             coalesce(sum(f.missing = 0 AND a.error IS NOT NULL), 0)
             FROM analysis a JOIN files f ON f.id = a.file_id WHERE a.file_id >= ?1 AND a.file_id < ?2",
    width: 2,
    add: "UPDATE counts SET analyzed = analyzed + ?1, failed = failed + ?2, cur_analysis = ?3 WHERE id = 1",
    reset: "UPDATE counts SET analyzed = 0, failed = 0, cur_analysis = 0 WHERE id = 1",
    above: "SELECT EXISTS(SELECT 1 FROM analysis WHERE file_id >= ?1)",
    cursor: "SELECT cur_analysis FROM counts WHERE id = 1",
};

static WRITES: Spec = Spec {
    totals: "SELECT count(*), coalesce(sum(error IS NOT NULL), 0),
             coalesce(sum(attempts < 5 AND (error IS NULL OR temp IS NOT NULL)), 0)
             FROM file_writes WHERE file_id >= ?1 AND file_id < ?2",
    width: 3,
    add: "UPDATE counts SET writes = writes + ?1, writes_failed = writes_failed + ?2, writes_left = writes_left + ?3,
          cur_writes = ?4 WHERE id = 1",
    reset: "UPDATE counts SET writes = 0, writes_failed = 0, writes_left = 0, cur_writes = 0 WHERE id = 1",
    above: "SELECT EXISTS(SELECT 1 FROM file_writes WHERE file_id >= ?1)",
    cursor: "SELECT cur_writes FROM counts WHERE id = 1",
};

static RETRIES: Spec = Spec {
    totals: "SELECT coalesce(sum(pass = 'import' AND retry <> 0 AND hidden = 0), 0)
             FROM file_failures WHERE file_id >= ?1 AND file_id < ?2",
    width: 1,
    add: "UPDATE counts SET failed_retryable = failed_retryable + ?1, cur_retry = ?2 WHERE id = 1",
    reset: "UPDATE counts SET failed_retryable = 0, cur_retry = 0 WHERE id = 1",
    above: "SELECT EXISTS(SELECT 1 FROM file_failures WHERE file_id >= ?1)",
    cursor: "SELECT cur_retry FROM counts WHERE id = 1",
};

impl Family {
    fn spec(self) -> &'static Spec {
        match self {
            Family::Files => &FILES,
            Family::Analysis => &ANALYSIS,
            Family::Writes => &WRITES,
            Family::Retries => &RETRIES,
        }
    }
}

/// Counts the rows of `family` with keys in `[lo, hi)` into the counts row, and sets the family's cursor to `hi`. The
/// caller's transaction makes the counts and the cursor one change.
fn step(conn: &Connection, family: Family, lo: i64, hi: i64) -> Result<()> {
    let spec = family.spec();
    let totals = conn.query_row(spec.totals, params![lo, hi], |r| {
        (0..spec.width).map(|i| r.get::<_, i64>(i)).collect::<rusqlite::Result<Vec<i64>>>()
    })?;
    let changed = conn.execute(spec.add, params_from_iter(totals.into_iter().chain([hi])))?;
    Ok(expect_rows(changed, 1, format_args!("the counts row, for {family:?}"))?)
}

/// Clears `family`'s counts and sets its cursor to 0: no key counted, so the triggers leave the family alone until steps
/// count it.
fn reset(conn: &Connection, family: Family) -> Result<()> {
    let changed = conn.execute(family.spec().reset, [])?;
    Ok(expect_rows(changed, 1, format_args!("the counts row, for {family:?}"))?)
}

/// Makes every family's counts exact from the rows, in one step over all keys each, and leaves every cursor idle. The
/// rebuild's Derive uses it: its copy runs with the triggers off (`rebuild.rs`).
pub(crate) fn derive(conn: &Connection) -> Result<()> {
    for family in FAMILIES {
        reset(conn, family)?;
        step(conn, family, 0, IDLE)?;
    }
    Ok(())
}

/// Recounts `family` from the rows, `keys` keys to a step, each step a transaction of its own, until the cursor is idle.
/// Between the steps the triggers keep the counted part exact, so other writes go on. The Upgrade's recount step (2.5)
/// is this loop, with its own batches.
#[cfg_attr(not(test), expect(dead_code, reason = "wired by the Upgrade's recount step (2.5); see the ledger"))]
pub(crate) fn recount_family_in_steps(conn: &Connection, family: Family, keys: i64) -> Result<()> {
    let spec = family.spec();
    let tx = write_transaction(conn)?;
    reset(&tx, family)?;
    tx.commit()?;
    loop {
        let tx = write_transaction(conn)?;
        let lo: i64 = tx.query_row(spec.cursor, [], |r| r.get(0))?;
        let next = lo + keys;
        let more: bool = tx.query_row(spec.above, [next], |r| r.get(0))?;
        step(&tx, family, lo, if more { next } else { IDLE })?;
        tx.commit()?;
        if !more {
            return Ok(());
        }
    }
}

/// [`recount_family_in_steps`] at the default step size.
#[cfg_attr(not(test), expect(dead_code, reason = "wired by the Upgrade's recount step (2.5); see the ledger"))]
pub(crate) fn recount_family(conn: &Connection, family: Family) -> Result<()> {
    recount_family_in_steps(conn, family, 65_536)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Catalog;
    use crate::fixture::{self, File};
    use crate::queue::MAX_ATTEMPTS;
    use crate::test_support::{ChangeRows as _, one_file, versions};
    use pg_model::ids::{FileId, FolderId};
    use pg_model::rules::PathRules;
    use std::path::Path;

    /// The counts row as the tables give it: each count by its own query, the status's and the work totals' as they were.
    /// The oracle of the row.
    fn recounted(c: &Catalog) -> Totals {
        let n = |sql: &str| -> u64 { c.conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        Totals {
            files: n("SELECT count(*) FROM files"),
            present: n("SELECT count(*) FROM files WHERE missing = 0"),
            pending: n("SELECT count(*) FROM files WHERE missing = 0 AND pending = 1"),
            borders_due: n("SELECT count(*) FROM files WHERE missing = 0 AND pending = 0 AND borders_due = 1"),
            analyzed: n(
                "SELECT count(*) FROM analysis a JOIN files f ON f.id = a.file_id WHERE f.missing = 0 AND a.error IS NULL",
            ),
            failed: n(
                "SELECT count(*) FROM analysis a JOIN files f ON f.id = a.file_id WHERE f.missing = 0 AND a.error IS NOT NULL",
            ),
            failed_retryable: n(
                "SELECT count(*) FROM file_failures WHERE pass = 'import' AND retry <> 0 AND hidden = 0",
            ),
            writes: n("SELECT count(*) FROM file_writes"),
            writes_failed: n("SELECT count(*) FROM file_writes WHERE error IS NOT NULL"),
            writes_left: c
                .conn
                .query_row(
                    "SELECT count(*) FROM file_writes WHERE attempts < ?1 AND (error IS NULL OR temp IS NOT NULL)",
                    [MAX_ATTEMPTS],
                    |r| r.get(0),
                )
                .unwrap(),
        }
    }

    /// The counts row and `status` against their oracles, at this point of a test.
    fn assert_exact(c: &Catalog, when: &str) {
        assert_eq!(read(&c.conn).unwrap(), recounted(c), "the counts row after {when}");
        assert_eq!(c.status().unwrap(), c.old_status().unwrap(), "status after {when}");
    }

    /// An analysis of `file` stored as the writers store one (`INSERT OR REPLACE`), failed with `error` when given.
    fn analyze(c: &Catalog, file: i64, error: Option<&str>) {
        let changed = c
            .conn
            .execute(
                "INSERT OR REPLACE INTO analysis(file_id, version, size, mtime, rotation, kind, analyzed, error, content_gen)
                 VALUES (?1, 1, 10, 100, 0, 0, 0, ?2, 1)",
                params![file, error],
            )
            .unwrap();
        assert_eq!(changed, 1, "an analysis is one row");
    }

    /// A queued write of `file`, stored as the queue stores one.
    fn queue(c: &Catalog, file: i64, kind: &str, value: i64, attempts: i64, error: Option<&str>, temp: Option<&[u8]>) {
        let changed = c
            .conn
            .execute(
                "INSERT INTO file_writes(file_id, kind, value, queued, attempts, error, temp, temp_volume)
                 VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6, CASE WHEN ?6 IS NOT NULL THEN (SELECT min(id) FROM volumes) END)",
                params![file, kind, value, attempts, error, temp],
            )
            .unwrap();
        assert_eq!(changed, 1, "a queued write is one row");
    }

    /// Files 2 and 3 and 4 beside the one-file catalog's file 1: each 10 bytes, modified at 100, pending.
    fn three_more(c: &Catalog) {
        fixture::insert(
            c,
            &[
                File::new(FileId::new(2), FolderId::new(1), "b.jpg", 10, 100),
                File::new(FileId::new(3), FolderId::new(1), "c.jpg", 10, 100),
                File::new(FileId::new(4), FolderId::new(1), "d.jpg", 10, 100),
            ],
        )
        .unwrap();
    }

    #[test]
    fn the_seeded_row_is_the_empty_catalog() {
        let c = Catalog::prepare(Path::new(":memory:"), versions(), PathRules::Windows).unwrap();
        assert_eq!(read(&c.conn).unwrap(), Totals::default());
        let idle: bool = c
            .conn
            .query_row(
                "SELECT cur_files = ?1 AND cur_analysis = ?1 AND cur_writes = ?1 AND cur_retry = ?1 AND bulk = 0
                 FROM counts WHERE id = 1",
                [IDLE],
                |r| r.get(0),
            )
            .unwrap();
        assert!(idle, "every family is idle and the bulk flag is clear in the seed");
    }

    #[test]
    fn the_counts_follow_every_kind_of_write() {
        let (c, _) = one_file(PathRules::Windows);
        assert_exact(&c, "one file");
        three_more(&c);
        assert_exact(&c, "four files");

        analyze(&c, 1, None);
        analyze(&c, 2, Some("undecodable"));
        assert_exact(&c, "two analyses, one failed");
        analyze(&c, 1, Some("undecodable"));
        assert_exact(&c, "a REPLACE that makes an analysis a failure");
        analyze(&c, 1, None);
        assert_exact(&c, "a REPLACE that makes it an analysis again");

        c.conn.change(1, "UPDATE links SET missing = 1 WHERE file_id = 2").unwrap();
        assert_exact(&c, "a file goes missing");
        c.conn.change(1, "UPDATE links SET missing = 0 WHERE file_id = 2").unwrap();
        assert_exact(&c, "the file is back");
        c.conn.change(1, "UPDATE files SET pending = 0 WHERE id = 3").unwrap();
        assert_exact(&c, "a file's import is done");
        c.conn.change(1, "UPDATE files SET borders_due = 1 WHERE id = 3").unwrap();
        assert_exact(&c, "its borders are due");
        c.conn.change(1, "UPDATE links SET missing = 1 WHERE file_id = 3").unwrap();
        assert_exact(&c, "a file with borders due goes missing");

        queue(&c, 1, "rating", 3, 0, None, None);
        queue(&c, 2, "rotation", 1, MAX_ATTEMPTS, Some("denied"), None);
        queue(&c, 3, "rating", 4, MAX_ATTEMPTS, Some("denied"), Some(&[0u8][..]));
        assert_exact(&c, "three queued writes");
        c.conn.change(1, "UPDATE file_writes SET attempts = attempts + 1, error = 'denied' WHERE file_id = 1").unwrap();
        assert_exact(&c, "a write fails");
        c.conn.change(1, "DELETE FROM file_writes WHERE file_id = 2").unwrap();
        assert_exact(&c, "a queued write is dropped");

        // The import's failure row, as the analysis trigger writes it, then an upsert of it (the pass's retry marks it).
        analyze(&c, 4, Some("undecodable"));
        assert_exact(&c, "a failed analysis of a pending file");
        c.conn
            .change(
                1,
                "INSERT INTO file_failures(file_id, pass, mtime, size, rotation, error, retry, first_seen, hidden)
                 VALUES (4, 'import', 100, 10, 0, 'undecodable', 1, 0, 0)
                 ON CONFLICT(file_id, pass) DO UPDATE SET retry = excluded.retry, hidden = excluded.hidden",
            )
            .unwrap();
        assert_exact(&c, "an upsert makes the failure retryable and live");

        // Cascades: a present file with an analysis and a write; a missing file with a write.
        c.conn.change(1, "DELETE FROM files WHERE id = 1").unwrap();
        assert_exact(&c, "a present file with an analysis and a write is deleted");
        c.conn.change(1, "DELETE FROM files WHERE id = 3").unwrap();
        assert_exact(&c, "a missing file with a queued write is deleted");
    }

    #[test]
    fn an_upsert_of_a_failure_and_a_replace_of_an_analysis_count_once() {
        let (c, _) = one_file(PathRules::Windows);
        analyze(&c, 1, Some("x"));
        analyze(&c, 1, Some("y"));
        let t = read(&c.conn).unwrap();
        assert_eq!((t.analyzed, t.failed), (0, 1), "a REPLACE of a failure is one failure");

        let retry = "INSERT INTO file_failures(file_id, pass, mtime, size, rotation, error, retry, first_seen, hidden)
                     VALUES (1, 'import', 100, 10, 0, 'y', ?1, 0, ?2)
                     ON CONFLICT(file_id, pass) DO UPDATE SET retry = excluded.retry, hidden = excluded.hidden";
        // The analysis trigger wrote the row hidden (the file is pending); an upsert that unhides and retries it counts
        // once, and the same upsert again counts nothing more.
        assert_eq!(c.conn.execute(retry, params![1, 0]).unwrap(), 1, "the upsert is one row");
        assert_eq!(read(&c.conn).unwrap().failed_retryable, 1);
        assert_eq!(c.conn.execute(retry, params![1, 0]).unwrap(), 1, "the upsert again is one row");
        assert_eq!(read(&c.conn).unwrap().failed_retryable, 1, "the same upsert again is no new retry");
        assert_eq!(c.conn.execute(retry, params![1, 1]).unwrap(), 1, "the upsert hides it");
        assert_eq!(read(&c.conn).unwrap().failed_retryable, 0, "hidden again, it is not tried by the list");
        assert_exact(&c, "the upserts of one failure");
    }

    #[test]
    fn a_file_delete_takes_its_analysis_and_writes_once() {
        let (c, _) = one_file(PathRules::Windows);
        three_more(&c);
        analyze(&c, 1, None);
        analyze(&c, 2, Some("x"));
        queue(&c, 1, "rating", 2, 0, None, None);
        assert_exact(&c, "the start");
        c.conn.change(1, "DELETE FROM files WHERE id = 2").unwrap();
        let t = read(&c.conn).unwrap();
        assert_eq!((t.failed, t.files, t.present), (0, 3, 3), "the failed analysis of the deleted file is gone once");
        c.conn.change(1, "DELETE FROM files WHERE id = 1").unwrap();
        let t = read(&c.conn).unwrap();
        assert_eq!((t.analyzed, t.writes, t.writes_left), (0, 0, 0), "the analysis and the write went with the file");
        assert_exact(&c, "both deletes");
    }

    #[test]
    fn the_queue_limit_is_the_one_the_counts_sql_names() {
        assert_eq!(MAX_ATTEMPTS, 5, "the counts SQL (`baseline.sql`, `WRITES`) names 5");
        let (c, _) = one_file(PathRules::Windows);
        queue(&c, 1, "rating", 3, MAX_ATTEMPTS - 1, None, None);
        assert_eq!(read(&c.conn).unwrap().writes_left, 1, "one attempt short of the limit is still to write");
        assert_eq!(c.conn.execute("UPDATE file_writes SET attempts = ?1", [MAX_ATTEMPTS]).unwrap(), 1, "one write");
        assert_eq!(read(&c.conn).unwrap().writes_left, 0, "at the limit it is not");
        assert_exact(&c, "the attempts reached the limit");
    }

    #[test]
    fn a_family_recounted_in_steps_stays_exact_while_others_write() {
        let (c, _) = one_file(PathRules::Windows);
        three_more(&c);
        fixture::insert(&c, &[File::new(FileId::new(5), FolderId::new(1), "e.jpg", 10, 100)]).unwrap();
        analyze(&c, 1, None);
        analyze(&c, 2, None);
        analyze(&c, 3, Some("x"));
        analyze(&c, 4, None);
        analyze(&c, 5, None);
        queue(&c, 1, "rating", 3, 0, None, None);
        assert_exact(&c, "the start");

        // The files and analysis families are recounted from their own starts, in interleaved steps. Writes land below
        // and above each cursor: a row below is counted by its trigger, a row above is counted by its step later.
        reset(&c.conn, Family::Files).unwrap();
        step(&c.conn, Family::Files, 0, 3).unwrap();
        reset(&c.conn, Family::Analysis).unwrap();
        step(&c.conn, Family::Analysis, 0, 3).unwrap();
        c.conn.change(1, "UPDATE links SET missing = 1 WHERE file_id = 2").unwrap();
        c.conn.change(1, "UPDATE files SET pending = 0 WHERE id = 5").unwrap();
        fixture::insert(&c, &[File::new(FileId::new(6), FolderId::new(1), "f.jpg", 10, 100)]).unwrap();
        analyze(&c, 2, None);
        analyze(&c, 4, Some("y"));
        queue(&c, 5, "rotation", 1, 0, None, None);
        step(&c.conn, Family::Analysis, 3, IDLE).unwrap();
        step(&c.conn, Family::Files, 3, IDLE).unwrap();
        assert_exact(&c, "both families recounted, with writes between their steps");

        // A whole family again, in steps of one key, over the queue and the retries.
        recount_family_in_steps(&c.conn, Family::Writes, 1).unwrap();
        recount_family_in_steps(&c.conn, Family::Retries, 1).unwrap();
        assert_exact(&c, "the queue and the retries recounted in steps of one key");
    }

    #[test]
    fn a_drifted_row_is_made_exact_again_by_the_recount() {
        let (c, _) = one_file(PathRules::Windows);
        three_more(&c);
        analyze(&c, 1, Some("x"));
        queue(&c, 2, "rating", 1, 0, None, None);
        c.conn.change(1, "UPDATE counts SET files = 99, analyzed = 7, writes = 5, failed_retryable = 3").unwrap();
        recount_family(&c.conn, Family::Files).unwrap();
        recount_family(&c.conn, Family::Analysis).unwrap();
        recount_family(&c.conn, Family::Writes).unwrap();
        recount_family(&c.conn, Family::Retries).unwrap();
        assert_exact(&c, "each family recounted");

        c.conn.change(1, "UPDATE counts SET files = 0, present = 0, writes_left = 9").unwrap();
        derive(&c.conn).unwrap();
        assert_exact(&c, "derive from the rows");
    }
}
