//! The cache file's upkeep, below the schema and the writer: the day's check of the totals (`heal_is_due`, and the walk
//! `heal_chunk` that the writer runs between its ops), and giving free pages back (`shrink`).
//!
//! The check is a walk over chunks of 65,536 ids (`id >> 16`). Each step is one IMMEDIATE transaction that checks one chunk:
//! its `chunk_heights` rows are set to what the entries hold, and a difference is corrected there. The walk's position is
//! `meta.heal_next`, so an interrupted walk resumes where it stopped. Past the last chunk, the totals and `height_totals`
//! are set from `chunk_heights` and the check is recorded as done (`meta.healed`). Because the triggers change a chunk's
//! rows in the same transaction as its entries, a chunk checked once stays exact, whatever the other writers do between
//! the steps; nothing is restarted and nothing is held between the steps.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::Result;
use pg_dbfile::{any_rows, expect_rows};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};

use crate::config::HEAL_INTERVAL;
use pg_platform::clock::unix_now;

/// Shrinking (after a pass, at idle) starts when this many pages are free, and frees this many per step, for at
/// most this many steps; freed pages are otherwise reused by later writes.
pub(crate) const SHRINK_ABOVE_PAGES: i64 = if cfg!(test) { 16 } else { 16_384 };

macro_rules! shrink_step_pages {
    () => {
        4096
    };
}

const SHRINK_STEPS: usize = 16;

/// The ids a chunk of the check covers: `id >> HEAL_CHUNK_SHIFT` is the chunk (the `chunk_heights` triggers say `id >> 16`,
/// which is this value; a test holds them to it).
pub(crate) const HEAL_CHUNK_SHIFT: u32 = 16;

/// The totals as they were and as the entries have them, when the check had to fix them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drift {
    /// The kept totals: bytes and entries.
    pub kept: (i64, i64),
    /// The entries' own sums: bytes and entries.
    pub actual: (i64, i64),
}

/// Whether the day's check is due: the last one (`meta.healed`, the Unix second it was done) is `HEAL_INTERVAL` ago or
/// more. Read at open, which starts the writer with the check; the walk itself runs there.
pub(crate) fn heal_is_due(conn: &Connection) -> Result<bool> {
    let last: i64 =
        conn.query_row("SELECT coalesce((SELECT value FROM meta WHERE key = 'healed'), 0)", [], |r| r.get(0))?;
    Ok(unix_now().saturating_sub(last) >= i64::try_from(HEAL_INTERVAL.as_secs()).unwrap_or(i64::MAX))
}

/// What one step of the check did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HealStep {
    /// A chunk was checked; `fixed` when its `chunk_heights` rows were off and are now set to the entries'. The walk goes on.
    Chunk { fixed: bool },
    /// The walk is over: the totals and `height_totals` are set from the chunks, and the check is recorded as done. `Some`
    /// when the totals were off.
    Done(Option<Drift>),
}

/// One step of the check, in its own IMMEDIATE transaction (see the module's documentation): the next chunk is checked
/// against the entries, or, past the last chunk, the totals are fixed. A failure is the step's error, and the walk
/// resumes at the same chunk at the next try.
pub(crate) fn heal_chunk(conn: &mut Connection) -> Result<HealStep> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let chunk: i64 =
        tx.query_row("SELECT coalesce((SELECT value FROM meta WHERE key = 'heal_next'), 0)", [], |r| r.get(0))?;
    // The walk covers every chunk the entries are in, and every chunk with a row (a stray row beyond them is checked too:
    // the final fix sums the rows).
    let (max_id, max_row): (Option<i64>, Option<i64>) =
        tx.query_row("SELECT (SELECT max(id) FROM entries), (SELECT max(chunk) FROM chunk_heights)", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    let last_chunk = max_id.map_or(-1, |id| id >> HEAL_CHUNK_SHIFT).max(max_row.unwrap_or(-1));
    if chunk > last_chunk {
        return finish(tx);
    }
    let fixed = check_chunk(&tx, chunk)?;
    let moved = tx.execute("INSERT OR REPLACE INTO meta(key, value) VALUES ('heal_next', ?1)", [chunk + 1])?;
    expect_rows(moved, 1, "the check's position")?;
    tx.commit()?;
    Ok(HealStep::Chunk { fixed })
}

/// The last step: the totals and `height_totals` set from `chunk_heights` (which every chunk has been checked against the
/// entries for), the walk's position dropped and the check recorded as done. Its result is what the totals were off by.
fn finish(tx: Transaction<'_>) -> Result<HealStep> {
    let kept: (i64, i64) = tx.query_row("SELECT bytes, count FROM totals", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let actual: (i64, i64) =
        tx.query_row("SELECT coalesce(sum(bytes), 0), coalesce(sum(count), 0) FROM chunk_heights", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    // The schema seeds one totals row. Without it the update sets nothing, and the totals stay wrong.
    let totals = tx.execute("UPDATE totals SET bytes = ?1, count = ?2", params![actual.0, actual.1])?;
    expect_rows(totals, 1, "the cache's totals")?;
    any_rows(tx.execute("DELETE FROM height_totals", [])?);
    any_rows(tx.execute(
        "INSERT INTO height_totals(height, bytes, count)
         SELECT height, sum(bytes), sum(count) FROM chunk_heights GROUP BY height HAVING sum(count) > 0",
        [],
    )?);
    // A cache with no entries is done at its first step: it has no position to drop.
    any_rows(tx.execute("DELETE FROM meta WHERE key = 'heal_next'", [])?);
    let healed = tx.execute("INSERT OR REPLACE INTO meta(key, value) VALUES ('healed', ?1)", [unix_now()])?;
    expect_rows(healed, 1, "the time of the check")?;
    tx.commit()?;
    Ok(HealStep::Done((kept != actual).then_some(Drift { kept, actual })))
}

/// A row of (height, bytes, count) as a height and its sums.
fn sums_of_height(r: &rusqlite::Row<'_>) -> rusqlite::Result<(i64, (i64, i64))> {
    Ok((r.get(0)?, (r.get(1)?, r.get(2)?)))
}

/// Checks chunk `chunk` in `tx`: its entries' sums per height against its `chunk_heights` rows, and each height that differs
/// is set to the entries'. Returns whether any did. The map is one entry per height (a bounded number), never per entry.
fn check_chunk(tx: &Transaction<'_>, chunk: i64) -> Result<bool> {
    let (lo, hi) = (chunk << HEAL_CHUNK_SHIFT, (chunk + 1) << HEAL_CHUNK_SHIFT);
    let actual: BTreeMap<i64, (i64, i64)> = {
        let mut stmt = tx.prepare(
            "SELECT height, coalesce(sum(bytes), 0), count(*) FROM entries WHERE id >= ?1 AND id < ?2 GROUP BY height",
        )?;
        let rows = stmt.query_map(params![lo, hi], sums_of_height)?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let stored: BTreeMap<i64, (i64, i64)> = {
        let mut stmt = tx.prepare("SELECT height, bytes, count FROM chunk_heights WHERE chunk = ?1")?;
        let rows = stmt.query_map([chunk], sums_of_height)?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let heights: BTreeSet<i64> = actual.keys().chain(stored.keys()).copied().collect();
    let mut fixed = false;
    for height in heights {
        let sums = actual.get(&height).copied().unwrap_or((0, 0));
        if stored.get(&height).copied().unwrap_or((0, 0)) == sums {
            continue;
        }
        fixed = true;
        let set = if sums.1 == 0 {
            // The row is in `stored` (read in this transaction) and no entry is left: the delete takes that one row.
            tx.execute("DELETE FROM chunk_heights WHERE chunk = ?1 AND height = ?2", params![chunk, height])?
        } else {
            tx.execute(
                "INSERT INTO chunk_heights(chunk, height, bytes, count) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(chunk, height) DO UPDATE SET bytes = excluded.bytes, count = excluded.count",
                params![chunk, height, sums.0, sums.1],
            )?
        };
        expect_rows(set, 1, format_args!("the totals of chunk {chunk} at height {height}"))?;
    }
    Ok(fixed)
}

/// The whole check, every step in turn, for the tests: the drift it fixed, if any.
#[cfg(test)]
pub(crate) fn heal_all(conn: &mut Connection) -> Result<Option<Drift>> {
    loop {
        if let HealStep::Done(drift) = heal_chunk(conn)? {
            return Ok(drift);
        }
    }
}

/// One bounded pass of shrinking: at most [`SHRINK_STEPS`] steps. Returns the free pages left, which the caller compares
/// with [`SHRINK_ABOVE_PAGES`] to see whether another pass would give more back.
pub(crate) fn shrink(conn: &Connection) -> Result<i64> {
    for _ in 0..SHRINK_STEPS {
        let free: i64 = conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
        if free <= SHRINK_ABOVE_PAGES {
            break;
        }
        // Each step asks for `shrink_step_pages!()` pages. The statement is stepped to its end rather than run with
        // `execute`, which refuses a statement that returns rows.
        let mut step = conn.prepare(concat!("PRAGMA incremental_vacuum(", shrink_step_pages!(), ")"))?;
        let mut rows = step.query([])?;
        while rows.next()?.is_some() {}
    }
    Ok(conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?)
}

/// For the tests: the totals, `height_totals` and `chunk_heights` are each equal to what the entries recount to (their sums
/// and counts), row for row.
#[cfg(test)]
pub(crate) fn assert_exact(conn: &Connection) {
    let rows = |sql: &str, columns: usize| -> Vec<Vec<i64>> {
        let mut stmt = conn.prepare(sql).unwrap();
        let mapped =
            stmt.query_map([], |r| (0..columns).map(|i| r.get::<_, i64>(i)).collect::<rusqlite::Result<Vec<_>>>());
        mapped.unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap()
    };
    assert_eq!(
        rows("SELECT bytes, count FROM totals", 2),
        rows("SELECT coalesce(sum(bytes), 0), count(*) FROM entries", 2),
        "the totals"
    );
    assert_eq!(
        rows("SELECT height, bytes, count FROM height_totals ORDER BY height", 3),
        rows("SELECT height, coalesce(sum(bytes), 0), count(*) FROM entries GROUP BY height ORDER BY height", 3),
        "the height totals"
    );
    assert_eq!(
        rows("SELECT chunk, height, bytes, count FROM chunk_heights ORDER BY chunk, height", 4),
        rows(
            "SELECT id >> 16, height, coalesce(sum(bytes), 0), count(*) FROM entries
             GROUP BY id >> 16, height ORDER BY id >> 16, height",
            4
        ),
        "the chunk totals"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::SCHEMA;

    fn memory() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn
    }

    /// Entries with explicit ids, so they span chunks: the check's drift is injected in one chunk's rows, and the walk fixes
    /// that chunk alone.
    #[test]
    fn the_walk_fixes_a_drifted_chunk_and_the_totals_from_the_chunks() {
        let mut conn = memory();
        conn.execute_batch(
            "INSERT INTO entries(id, file_id, height, mtime, rotation, content_gen, format, bytes, last_used) VALUES
                (1, 1, 100, 1, 0, 1, 'jpeg', 10, 0),
                (70000, 2, 100, 1, 0, 1, 'jpeg', 20, 0),
                (70001, 3, 200, 1, 0, 1, 'jpeg', 30, 0);",
        )
        .unwrap();
        // Chunk 1's rows are made wrong, and the totals too: the check fixes both.
        conn.execute_batch(
            "UPDATE chunk_heights SET count = 5 WHERE chunk = 1 AND height = 100;
             UPDATE totals SET bytes = 999, count = 7;",
        )
        .unwrap();
        assert_eq!(
            heal_all(&mut conn).unwrap(),
            Some(Drift { kept: (999, 7), actual: (60, 3) }),
            "the totals were off, and are reported as they were"
        );
        let chunk_one: i64 = conn
            .query_row("SELECT count FROM chunk_heights WHERE chunk = 1 AND height = 100", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chunk_one, 1, "the chunk's row is the entries'");
        assert_eq!(heal_all(&mut conn).unwrap(), None, "a second check finds nothing");
        let healed: i64 = conn.query_row("SELECT count(*) FROM meta WHERE key = 'healed'", [], |r| r.get(0)).unwrap();
        assert_eq!(healed, 1, "the check is recorded as done");
    }

    /// A walk stopped after one chunk resumes at the next one, from `meta.heal_next`, and the chunks it skipped are not
    /// checked again. (Only the first chunk's step runs, then the walk is picked up by a second call.)
    #[test]
    fn a_walk_resumes_where_it_stopped() {
        let mut conn = memory();
        conn.execute_batch(
            "INSERT INTO entries(id, file_id, height, mtime, rotation, content_gen, format, bytes, last_used) VALUES
                (1, 1, 100, 1, 0, 1, 'jpeg', 10, 0),
                (140000, 2, 100, 1, 0, 1, 'jpeg', 20, 0);",
        )
        .unwrap();
        assert_eq!(heal_chunk(&mut conn).unwrap(), HealStep::Chunk { fixed: false });
        let next: i64 = conn.query_row("SELECT value FROM meta WHERE key = 'heal_next'", [], |r| r.get(0)).unwrap();
        assert_eq!(next, 1, "the walk is at chunk 1 after checking chunk 0");
        // Drift in chunk 2 (not yet walked) is found by the rest of the walk.
        conn.execute_batch("UPDATE chunk_heights SET bytes = 0 WHERE chunk = 2").unwrap();
        assert!(heal_all(&mut conn).unwrap().is_none(), "the totals were right; the chunk's row is fixed");
    }
}
