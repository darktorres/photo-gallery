//! The file writes queue (`file_writes`): what the user changed that the files themselves should carry, and what
//! the writer does with it. A rating or a turn is queued here in the same transaction that changes the catalog
//! (the producers: `set_rating`, `queue_rotation`). The writer takes the oldest settled job with `next_write`, records
//! the temp file it made with `record_write_temp` once the original is open for the copy (a recorded temp means the copy
//! into the original may have started; the record holds the temp's BLAKE3 and the original's size and mtime as they were,
//! `TempRecord`, which recovery checks), and ends the job with `write_done` (with what the write changed in the catalog, a
//! `WriteEffect`), `write_failed`, or `drop_gone_write`. A failure never discards a recorded temp: a copy that keeps failing
//! stays recorded, and `retry_write_copies` lets each start of the writer try it again. `drop_gone_write` is the one
//! exception: it removes the row of a write whose original is gone under a removal, temp included, and the temp file is
//! left in place for the writer to name to the user. Each call is one transaction or one statement, so no reader sees a
//! write both done and still queued.

use crate::core::Catalog;
use crate::error::Result;
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use pg_model::format::Format;
use pg_model::ids::FileId;
use pg_model::location::Location;
use pg_model::media::Kind;
use pg_model::num::count_u64;
use pg_model::orientation::Orientation;
use pg_model::rating::Rating;
use pg_model::turns::Turns;
use pg_model::write::{Write, WriteKind};
use pg_model::{write_rating, write_rotation};

use crate::types::{DELETE_FILE_RATING, DELETE_RATING, SET_FILE_RATING, SET_RATING, bad_value};

mod job;
pub use job::{Generations, Job, Rewrite, TempRecord, WriteEffect};

mod park;
pub use park::{
    Answer, FOLDER_RECHECK_SECS, ParkedFolder, ParkedRoot, RECHECK_HORIZON_SECS, ROOT_ABSENT, ROOT_PRESENT,
    ROOT_RECHECK_SECS, UNTIL_RELEASED,
};

/// Failed writes are retried at most this many times (offline drives retry without counting).
pub const MAX_ATTEMPTS: i64 = 5;

impl Catalog {
    /// Rate a file: 1–5, or `None` to clear. The catalog changes at once. With `write_back`, the rating is also queued
    /// for the file itself (`pg_writeback`) when it may hold one (`pg_model::media::rating_in_file_possible`: an image whose format can
    /// hold one, or that isn't analyzed yet, but not one whose analysis failed) and it differs from what the file holds;
    /// clearing writes 0 only into a file that holds a rating.
    pub fn set_rating(&self, file_id: FileId, rating: Option<Rating>, write_back: bool) -> Result<()> {
        let conn = &self.conn;
        let tx = crate::transaction::durable_transaction(conn)?;
        let file_id = file_id.get();
        match rating {
            Some(rating) => {
                let set = tx.execute(SET_RATING, params![file_id, rating.get()])?;
                crate::error::one_row(set, "the file's rating")?;
            }
            None => {
                // Zero rows when the file is unrated already: a normal outcome.
                let cleared = tx.execute(DELETE_RATING, [file_id])?;
                tracing::debug!(cleared, "a file's rating is cleared");
            }
        }
        // The file's kind, its analyzed format, and whether its analysis failed (a file the import couldn't read isn't
        // written into).
        let target: Option<(Kind, Option<Format>, bool)> = tx
            .query_row(
                "SELECT f.kind, a.format, a.error IS NOT NULL FROM files f LEFT JOIN analysis a ON a.file_id = f.id
                 WHERE f.id = ?1",
                [file_id],
                |r| Ok((crate::types::kind_at(r, 0)?, crate::types::format_at(r, 1)?, r.get(2)?)),
            )
            .optional()?;
        let can_hold = target
            .is_some_and(|(kind, format, failed)| !failed && pg_model::media::rating_in_file_possible(kind, format));
        // The file's rating as it holds it (no `file_ratings` row is unrated), and the rating it should hold. Unrated is
        // written as 0, the job's wire value.
        let in_file: Option<u8> =
            tx.query_row("SELECT value FROM file_ratings WHERE file_id = ?1", [file_id], |r| r.get(0)).optional()?;
        let wanted: Option<u8> = rating.map(Rating::get);
        if write_back && can_hold && wanted != in_file {
            let queued = tx.execute(
                concat!(
                    "INSERT INTO file_writes(file_id, kind, value, queued) VALUES (?1, '",
                    write_rating!(),
                    "', ?2, unixepoch())
                 ON CONFLICT(file_id, kind) DO UPDATE SET value = excluded.value, queued = excluded.queued,
                    attempts = 0, error = NULL, parked_folder = NULL"
                ),
                params![file_id, wanted.unwrap_or(0)],
            )?;
            crate::error::one_row(queued, "the file's queued rating")?;
        } else {
            // Back to what the file holds (or not written back): nothing left to write. A write already being
            // copied in finishes, and then this value follows it; its attempts start again, so a copy that had failed
            // up to the cap is tried again for the change.
            // Zero rows when no rating write is queued, or only a copy in progress is: normal outcomes, logged.
            let dropped = tx.execute(
                concat!(
                    "DELETE FROM file_writes WHERE file_id = ?1 AND kind = '",
                    write_rating!(),
                    "' AND temp IS NULL"
                ),
                [file_id],
            )?;
            let restarted = tx.execute(
                concat!(
                    "UPDATE file_writes SET value = ?2, attempts = 0, parked_folder = NULL WHERE file_id = ?1 AND kind = '",
                    write_rating!(),
                    "'"
                ),
                params![file_id, wanted.unwrap_or(0)],
            )?;
            tracing::debug!(dropped, restarted, "a file's queued rating is brought back to what it holds");
        }
        tx.commit()?;
        Ok(())
    }

    /// Turn a file `turns` quarter turns clockwise: queued for the writer, which turns the file itself losslessly where
    /// it can and keeps the turn in the catalog otherwise. Turns add up until written. Returns the file's queued turns
    /// now, the total the catalog holds (what a reader sees as its pending turns), so a caller sets its picture of them
    /// to this rather than adding `turns` to it; and the file's `turns_queued` counter as this same transaction left it
    /// (`Entry::turns_queued`). The counter adds the quarter turns queued and no write lowers it, so a caller that
    /// counts its own presses against it counts each press once, whenever it reads.
    pub fn queue_rotation(&self, file_id: FileId, turns: Turns) -> Result<(Turns, u64)> {
        let conn = &self.conn;
        let tx = crate::transaction::durable_transaction(conn)?;
        let file_id = file_id.get();
        // The sum is taken as a `Turns` here, not by SQL's modulus: the queued turns, with these added, and the write is
        // the one row of the file's queued turns.
        let queued: Option<i64> = tx
            .query_row(
                concat!("SELECT value FROM file_writes WHERE file_id = ?1 AND kind = '", write_rotation!(), "'"),
                [file_id],
                |r| r.get(0),
            )
            .optional()?;
        let total = Turns::of(queued.unwrap_or(0)).plus(turns);
        let written = tx.execute(
            concat!(
                "INSERT INTO file_writes(file_id, kind, value, queued) VALUES (?1, '",
                write_rotation!(),
                "', ?2, unixepoch())
             ON CONFLICT(file_id, kind) DO UPDATE SET value = excluded.value, queued = excluded.queued,
                attempts = 0, error = NULL, parked_folder = NULL"
            ),
            params![file_id, total.get()],
        )?;
        crate::error::one_row(written, "the file's queued turns")?;
        // Zero rows when the queue is not at zero: the usual case, which keeps the row.
        let emptied = tx.execute(
            concat!(
                "DELETE FROM file_writes WHERE file_id = ?1 AND kind = '",
                write_rotation!(),
                "' AND value = 0 AND temp IS NULL"
            ),
            [file_id],
        )?;
        tracing::debug!(emptied, "a file's queued turns that net to zero are dropped");
        // The counter moves with the queue, in the same transaction: a read that sees the queued turns sees the count. The
        // grid reads it as a `u32`, so a queue that would pass `u32::MAX` is refused: the transaction drops uncommitted, and
        // nothing of this queue is written.
        let counted = tx.execute(
            "UPDATE files SET turns_queued = turns_queued + ?2 WHERE id = ?1",
            params![file_id, i64::from(turns.get())],
        )?;
        // The counter is read from this same row just below.
        crate::error::one_row(counted, "the file's turns counter")?;
        let turns_queued: i64 =
            tx.query_row("SELECT turns_queued FROM files WHERE id = ?1", [file_id], |r| r.get(0))?;
        if turns_queued > i64::from(u32::MAX) {
            return Err(crate::error::Error::TurnsFull { id: file_id });
        }
        tx.commit()?;
        Ok((total, u64::try_from(turns_queued).unwrap_or(0)))
    }

    /// The oldest job the writer can try now: an interrupted copy first (its temp is complete), then the oldest change
    /// that has settled for `settle_secs`. A failed job waits `settle_secs` longer for each attempt so far. A parked job
    /// (its folder is away, `park`) is not offered: the writer's prober releases it.
    ///
    /// At most [`MAX_ATTEMPTS`] times 2 probes of the ready index (`READY_PROBE`): for each class (a temp, then none),
    /// the first settled job of each attempts count, and the earliest of those by (`queued`, `rowid`), which is the order
    /// the queue has always had. The first class with a job gives the answer, so a call reads at most ten index entries
    /// and never sorts the queue (checked against the old single query in the tests, `next_ready_reference`).
    pub fn next_write(&self, settle_secs: i64) -> Result<Option<Job>> {
        let mut probe = self.conn.prepare_cached(READY_PROBE)?;
        for temp in [0_i64, 1] {
            let mut earliest: Option<Ready> = None;
            for attempts in 0..MAX_ATTEMPTS {
                let hit = probe.query_row(params![temp, attempts, settle_secs], |r| self.ready_at(r)).optional()?;
                if let Some(hit) = hit {
                    earliest = match earliest {
                        Some(best) if (best.queued, best.rowid) <= (hit.queued, hit.rowid) => Some(best),
                        _ => Some(hit),
                    };
                }
            }
            if let Some(best) = earliest {
                return Ok(Some(best.job));
            }
        }
        Ok(None)
    }

    /// The job at the probe's row (its first six columns, the order's `queued` and `rowid` after).
    fn ready_at(&self, r: &rusqlite::Row<'_>) -> rusqlite::Result<Ready> {
        Ok(Ready { job: self.job_at(r)?, queued: r.get(6)?, rowid: r.get(7)? })
    }

    /// A job read from a row of `file_writes` (`file_id, kind, value, temp, temp_value, attempts`, then the two columns of
    /// the probe's order, then the temp's volume serial, as [`READY_PROBE`] selects them).
    fn job_at(&self, r: &rusqlite::Row<'_>) -> rusqlite::Result<Job> {
        let kind: String = r.get(1)?;
        let kind = WriteKind::from_key(&kind).ok_or_else(|| bad_value(1, Type::Text, "file_writes.kind", &kind))?;
        // The value read with its kind: one out of the kind's range is a damaged row (the schema's CHECK).
        let write_at = |i: usize, column: &'static str| -> rusqlite::Result<Option<Write>> {
            let Some(value) = r.get::<_, Option<i64>>(i)? else { return Ok(None) };
            Write::from_stored(kind, value)
                .map(Some)
                .ok_or_else(|| bad_value(i, Type::Integer, column, &value.to_string()))
        };
        let temp: Option<Vec<u8>> = r.get(3)?;
        let temp_value = write_at(4, "file_writes.temp_value")?;
        // The temp's location is its volume's serial and the rules' bytes of its place (`record_write_temp`); one that
        // doesn't read is a damaged row.
        let temp =
            match temp {
                Some(bytes) => {
                    let serial: i64 = r.get(8)?;
                    Some(self.rules().parse_location(serial.cast_unsigned(), &bytes).ok_or_else(|| {
                        bad_value(3, Type::Blob, "file_writes.temp", &String::from_utf8_lossy(&bytes))
                    })?)
                }
                None => None,
            };
        Ok(Job {
            file_id: FileId::new(r.get(0)?),
            write: write_at(2, "file_writes.value")?
                .ok_or_else(|| bad_value(2, Type::Null, "file_writes.value", "NULL"))?,
            temp: temp.zip(temp_value),
            attempts: r.get(5)?,
        })
    }

    /// Whether a job is left that may still be tried (the writer waits for it to settle, rather than stopping). A
    /// parked job is not one: it waits for its folder, which the prober checks.
    pub fn writes_attemptable(&self) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM file_writes WHERE attempts < 5 AND parked_folder IS NULL)",
            [],
            |r| r.get(0),
        )?)
    }

    /// Every queued write, failing or not: the counts row's `writes` (2.6).
    pub fn writes_remaining(&self) -> Result<u64> {
        Ok(crate::counts::read(&self.conn)?.writes)
    }

    /// The queued writes still to make now: those that have retries left, and aren't failing without a temp to finish.
    /// The counts row's `writes_left` (2.6), which the triggers keep exact; the limit it counts by is `MAX_ATTEMPTS`.
    pub fn left_to_write(&self) -> Result<u64> {
        Ok(crate::counts::read(&self.conn)?.writes_left)
    }

    /// The latest errors of the queue, for the command line: newest first. `error` is set only by [`Catalog::write_failed`], which
    /// stamps `queued` with the time of the failure, so `queued` orders them; the file and the kind break a tie within a
    /// second, so the rows shown under the limit are always the same.
    pub fn recent_write_errors(&self, limit: usize) -> Result<Vec<String>> {
        let conn = &self.conn;
        let mut stmt = conn.prepare(
            "SELECT error FROM file_writes WHERE error IS NOT NULL ORDER BY queued DESC, file_id DESC, kind DESC LIMIT ?1",
        )?;
        let errors = stmt
            .query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(errors)
    }

    /// The new content of a job is complete and durable at `temp`, carrying `write`, and the original is open for the copy
    /// into it, which starts next: from here the original may be part-written. Until `done`, readers see the file as being
    /// written (`pg_model::state::FileState::writing`), and the writer finishes the copy from `temp` before anything else.
    ///
    /// `record` is what the temp was made against: its content's hash, and the original's (size, mtime) before the copy.
    /// It is durable (`durable_transaction`): the temp is what a power loss must not take.
    ///
    /// `false` when the job's row is no longer there (it was removed after the writer read it, so nothing is recorded): the
    /// copy must not start then. The caller leaves the original as it is.
    pub fn record_write_temp(&self, job: &Job, temp: &Location, write: Write, record: TempRecord) -> Result<bool> {
        let conn = &self.conn;
        let bytes = self.rules().join(temp.place());
        let tx = crate::transaction::durable_transaction(conn)?;
        let volume = crate::types::volume_id(&tx, temp.volume())?;
        // Not for a file hidden since the job was picked (a removal is under way): its temp would then be the only copy
        // of the edit with nothing that finishes it.
        let recorded = tx.execute(
            "UPDATE file_writes SET temp = ?3, temp_value = ?4, temp_hash = ?5, before_size = ?6, before_mtime = ?7,
                temp_volume = ?8
             WHERE file_id = ?1 AND kind = ?2 AND EXISTS (SELECT 1 FROM files WHERE id = ?1 AND missing = 0)",
            params![
                job.file_id.get(),
                job.kind().key(),
                bytes,
                write.stored(),
                &record.hash.0[..],
                record.before.0,
                record.before.1,
                volume
            ],
        )?;
        tx.commit()?;
        Ok(recorded == 1)
    }

    /// The record of the job's recorded temp (`record_write_temp`). `None` when there is none: a job with no temp, or one
    /// recorded before the record existed (its columns are NULL, and nothing can check it), or a record that doesn't read
    /// as one.
    pub fn temp_record(&self, job: &Job) -> Result<Option<TempRecord>> {
        let row = self
            .conn
            .query_row(
                "SELECT temp_hash, before_size, before_mtime FROM file_writes WHERE file_id = ?1 AND kind = ?2",
                params![job.file_id.get(), job.kind().key()],
                |r| Ok((r.get::<_, Option<Vec<u8>>>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<i64>>(2)?)),
            )
            .optional()?;
        let Some((Some(hash), Some(size), Some(mtime))) = row else { return Ok(None) };
        let (Ok(hash), Ok(size)) = (<[u8; 32]>::try_from(hash.as_slice()), u64::try_from(size)) else {
            return Ok(None);
        };
        Ok(Some(TempRecord { hash: pg_model::analysis::FileHash(hash), before: (size, mtime) }))
    }

    /// Forgets the job's recorded temp, and so its record: the original is as it was read, so the write is made again from
    /// the file (the writer's recovery does this when the copy never started). The temp file is the caller's to remove.
    pub fn clear_temp(&self, job: &Job) -> Result<()> {
        // Zero rows when the job's row is gone (a removal took it): nothing is left to forget, so the count is logged.
        let cleared = self.conn.execute(
            "UPDATE file_writes SET temp = NULL, temp_volume = NULL, temp_value = NULL, temp_hash = NULL,
                before_size = NULL, before_mtime = NULL
             WHERE file_id = ?1 AND kind = ?2",
            params![job.file_id.get(), job.kind().key()],
        )?;
        tracing::debug!(cleared, "a job's recorded temp is forgotten");
        Ok(())
    }

    /// The job is written: its value (a rating, or the turns) is now in the file or the catalog. `effect` changes the
    /// catalog in the same transaction that takes the job off the queue (a rating or turns changed again meanwhile stays
    /// queued for the rest). For an effect that rewrote the file, the file's content generations before and after the
    /// rewrite (`None` for the others, and for a file no longer in the catalog).
    pub fn write_done(&self, job: &Job, effect: WriteEffect) -> Result<Option<Generations>> {
        let conn = &self.conn;
        let (file_id, kind) = (job.file_id.get(), job.kind().key());
        // What the queue records as written: the job's rating, or its turns.
        let written = job.write.stored();
        let tx = crate::transaction::durable_transaction(conn)?;
        let generations = match effect {
            WriteEffect::FileRating { rewrite, rating } => {
                let generations = file_rewritten(&tx, job.file_id, rewrite)?;
                set_file_rating(&tx, job.file_id, rating)?;
                generations
            }
            WriteEffect::TurnedBack { rewrite, turns, exif } => {
                let generations = file_rewritten(&tx, job.file_id, rewrite)?;
                analysis_turned_back(&tx, job.file_id, turns, exif)?;
                generations
            }
            WriteEffect::KeptInCatalog(turns) => {
                add_catalog_rotation(&tx, job.file_id, turns)?;
                None
            }
            WriteEffect::Nothing => None,
        };
        match job.write {
            Write::Rotation(turns) => {
                // The queued turns less the ones written, as a `Turns` (what is left is the turns still to write).
                let queued: Option<i64> = tx
                    .query_row(
                        concat!(
                            "SELECT value FROM file_writes WHERE file_id = ?1 AND kind = '",
                            write_rotation!(),
                            "'"
                        ),
                        [file_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(queued) = queued {
                    // The row the lookup above found is the one updated: any other count means it changed under this
                    // write.
                    let rows = tx.execute(
                        concat!(
                            "UPDATE file_writes SET value = ?2 WHERE file_id = ?1 AND kind = '",
                            write_rotation!(),
                            "'"
                        ),
                        params![file_id, Turns::of(queued - written).get()],
                    )?;
                    if rows != 1 {
                        return Err(rusqlite::Error::StatementChangedRows(rows).into());
                    }
                }
                // Zero rows when no turns are left queued at zero: the usual case.
                let emptied = tx.execute(
                    concat!(
                        "DELETE FROM file_writes WHERE file_id = ?1 AND kind = '",
                        write_rotation!(),
                        "' AND value = 0"
                    ),
                    [file_id],
                )?;
                tracing::debug!(emptied, "a written turn's queue at zero is dropped");
                // The upright size at once: the grid lays the file out turned before its analysis is redone.
                if turns.swaps_axes() {
                    // Zero rows when the file has no analysis yet: its size is then read when it is analyzed.
                    let swapped =
                        tx.execute("UPDATE analysis SET width = height, height = width WHERE file_id = ?1", [file_id])?;
                    tracing::debug!(swapped, "a turned file's analysis size is swapped");
                }
            }
            Write::Rating(_) => {
                // Zero rows when the queued value moved on meanwhile: that value stays queued for the rest.
                let dropped = tx.execute(
                    "DELETE FROM file_writes WHERE file_id = ?1 AND kind = ?2 AND value = ?3",
                    params![file_id, kind, written],
                )?;
                tracing::debug!(dropped, "a written rating's queue entry is dropped");
            }
        }
        // Zero rows when the write's row went with its value above: nothing is left to clear then.
        let cleared = tx.execute(
            "UPDATE file_writes SET temp = NULL, temp_volume = NULL, temp_value = NULL, temp_hash = NULL,
                before_size = NULL, before_mtime = NULL, attempts = 0, error = NULL
             WHERE file_id = ?1 AND kind = ?2",
            params![file_id, kind],
        )?;
        tracing::debug!(cleared, "a written job's temp and attempts are cleared");
        tx.commit()?;
        Ok(generations)
    }

    /// The write failed. An offline drive's failure doesn't count as an attempt. The message is the status line's until a
    /// success.
    pub fn write_failed(&self, job: &Job, message: &str, offline: bool) -> Result<()> {
        let conn = &self.conn;
        // Zero rows when the job's row is gone meanwhile (a removal took it): nothing is recorded then.
        let recorded = conn.execute(
            "UPDATE file_writes SET attempts = attempts + ?3, error = ?4, queued = unixepoch()
             WHERE file_id = ?1 AND kind = ?2",
            params![job.file_id.get(), job.kind().key(), if offline { 0 } else { 1 }, message],
        )?;
        tracing::debug!(recorded, offline, "a job's failed attempt is recorded");
        Ok(())
    }

    /// The write is dropped with its row, which holds the temp's path when one is recorded: the caller leaves the temp file
    /// in place (see the module doc). Used for a file that is gone, or whose original is gone under a removal.
    pub fn drop_gone_write(&self, job: &Job) -> Result<()> {
        let conn = &self.conn;
        let tx = crate::transaction::durable_transaction(conn)?;
        // Zero rows when the row is gone already: dropping it is idempotent.
        let dropped = tx.execute(
            "DELETE FROM file_writes WHERE file_id = ?1 AND kind = ?2",
            params![job.file_id.get(), job.kind().key()],
        )?;
        tracing::debug!(dropped, "a write for a gone file is dropped");
        tx.commit()?;
        Ok(())
    }

    /// The copies into the originals that failed up to the cap get their attempts back: the writer calls it when it starts,
    /// so each start tries a stuck copy again. Its temp is the only whole copy of the new content while the original may be
    /// part-written, so it is never given up. The number of rows reset.
    pub fn retry_write_copies(&self) -> Result<u64> {
        let tx = crate::transaction::durable_transaction(&self.conn)?;
        let retried =
            count_u64(tx.execute("UPDATE file_writes SET attempts = 0 WHERE temp IS NOT NULL AND attempts > 0", [])?);
        tx.commit()?;
        Ok(retried)
    }
}

const _: () = assert!(MAX_ATTEMPTS == 5, "READY_PROBE and the partial indexes of baseline.sql name the limit 5");

/// One probe of [`Catalog::next_write`]: the first settled job of one class (`?1`: 0 has a temp, 1 has none) and one
/// attempts count (`?2`), by (`queued`, `rowid`). `?3` is the settle time. The index `file_writes_ready` serves it: its
/// predicate (`attempts < 5 AND parked_folder IS NULL`) is written out here, so the planner can use the partial index,
/// and the probe reads the first index entry of its (class, attempts) prefix, with no sort. The `queued` and `rowid`
/// columns after the job's six are the order.
const READY_PROBE: &str = "SELECT file_id, kind, value, temp, temp_value, attempts, queued, rowid,
         (SELECT serial FROM volumes WHERE id = temp_volume) FROM file_writes
     WHERE (temp IS NULL) = ?1 AND attempts = ?2 AND queued <= unixepoch() - ?3 * (?2 + 1)
       AND attempts < 5 AND parked_folder IS NULL
     ORDER BY queued, rowid LIMIT 1";

/// A probe's hit: the job, and the order it is by.
struct Ready {
    job: Job,
    queued: i64,
    rowid: i64,
}

/// The single query [`Catalog::next_write`] was before the probes (its order is `temp IS NULL, queued`): the oracle of the
/// order test, with nothing skipped. A plain `WHERE` with no `INDEXED BY`: the index it once read by name (`file_writes_next`)
/// is dropped (write-back follow-up A), and the test compares the rows the query returns, not its plan.
#[cfg(test)]
const NEXT_READY_REFERENCE: &str = "SELECT file_id, kind, value, temp, temp_value, attempts, queued, rowid,
         (SELECT serial FROM volumes WHERE id = temp_volume) FROM file_writes
     WHERE attempts < ?1 AND queued <= unixepoch() - ?2 * (attempts + 1) AND file_id NOT IN rarray(?3)
     ORDER BY temp IS NULL, queued, rowid LIMIT 1";

/// Record what the file holds now (the rating it was last written with, or the import's reads).
pub(crate) fn set_file_rating(conn: &Connection, file_id: FileId, value: Option<Rating>) -> Result<()> {
    match value {
        Some(v) => {
            let set = conn.prepare_cached(SET_FILE_RATING)?.execute(params![file_id.get(), v.get()])?;
            crate::error::one_row(set, "the file's rating as it holds it")?;
        }
        None => {
            // Zero rows when the file holds no rating (unrated): a normal outcome.
            let cleared = conn.prepare_cached(DELETE_FILE_RATING)?.execute([file_id.get()])?;
            tracing::debug!(cleared, "the file holds no rating");
        }
    }
    Ok(())
}

/// A file rewritten in place (`?1`), with its new size (`?2`) and mtime (`?3`): every link of it takes them. The file's
/// own values follow from its present links (`links_file_updated`); a file has no values of its own to write.
pub(crate) const REWRITTEN_LINKS: &str = "UPDATE links SET size = ?2, mtime = ?3 WHERE file_id = ?1";

/// File `file_id` was rewritten in place by the app (a write-back, a border cut), and now has the (size, mtime) `after`:
/// every link of it takes them, and the file is one content generation up. The links' trigger steps the generation when
/// the file's size or mtime changes; a rewrite that leaves both as they were (a coarse mtime, a write within its tick)
/// is still new content, so the step is made here when the trigger made none. One step either way. The file's
/// generations before and after (`None`: no such file).
pub(crate) fn rewrite_links(conn: &Connection, file_id: FileId, after: (u64, i64)) -> Result<Option<Generations>> {
    let mut generation = conn.prepare_cached("SELECT content_gen FROM files WHERE id = ?1")?;
    let before: Option<i64> = generation.query_row([file_id.get()], |r| r.get(0)).optional()?;
    // Zero rows when the file has no links (no present name for it): nothing to take the values.
    let links = conn.prepare_cached(REWRITTEN_LINKS)?.execute(params![file_id.get(), after.0, after.1])?;
    tracing::debug!(links, "a rewritten file's links take its new size and mtime");
    let Some(before) = before else { return Ok(None) };
    // Zero rows when the trigger has stepped the generation already: then there is no step left to make here.
    let stepped = conn
        .prepare_cached("UPDATE files SET content_gen = ?2 + 1 WHERE id = ?1 AND content_gen = ?2")?
        .execute(params![file_id.get(), before])?;
    tracing::debug!(stepped, "a rewritten file's content generation is stepped here");
    let after: i64 = generation.query_row([file_id.get()], |r| r.get(0))?;
    Ok(Some(Generations { before, after }))
}

/// The file was rewritten in place: record its new size and mtime, so the scanner and the import see it as the file
/// it is. `before` is the (size, mtime) the file had on disk just before the write, when it is known. After a
/// metadata-only change (`metadata_only` = the new BLAKE3) an analysis made from exactly those bytes stays valid and
/// follows the file to its new content generation: nothing is re-imported. After a pixel change, or from a file whose
/// state before isn't known, it is left stale, so the import redoes it (new upright size, hashes, PDQ). The file's
/// generations before and after (`None`: no such file).
fn file_rewritten(tx: &Transaction, file_id: FileId, rewrite: Rewrite) -> Result<Option<Generations>> {
    let Rewrite { before, after, metadata_only } = rewrite;
    // The file's links are its names, so each holds the new values; the file takes them from its present ones
    // (`links_file_updated`), and its content generation steps up.
    let generations = rewrite_links(tx, file_id, after)?;
    if let (Some(file_hash), Some(before), Some(generations)) = (metadata_only, before, generations) {
        // An analysis stored without its duplicate hashes (`hashes_owed`) follows the file's size, mtime and content
        // generation, but takes no hash here: a file hash alone would make it look hashed while its pixel hashes are
        // missing. The Hashes pass makes all of them, from the file as it now is.
        // Zero rows when the analysis is not the one this file was before the rewrite: then it stays stale.
        let analysed = tx.execute(
            "UPDATE analysis SET size = ?2, mtime = ?3, content_gen = ?8,
                file_hash = CASE WHEN EXISTS (SELECT 1 FROM hashes_owed WHERE file_id = ?1) THEN file_hash ELSE ?4 END
             WHERE file_id = ?1 AND size = ?5 AND mtime = ?6 AND content_gen = ?7",
            params![
                file_id.get(),
                after.0,
                after.1,
                &file_hash.0[..],
                before.0,
                before.1,
                generations.before,
                generations.after
            ],
        )?;
        tracing::debug!(analysed, "a metadata-only rewrite's analysis follows the file");
        // The placeholder of the same pixels follows the file too: a rating written into the file is not a reason to
        // make it again (its identity is the file's size and mtime, `placeholders`).
        let placeholders = tx.execute(
            "UPDATE placeholders SET size = ?2, mtime = ?3 WHERE file_id = ?1 AND size = ?4 AND mtime = ?5",
            params![file_id.get(), after.0, after.1, before.0, before.1],
        )?;
        tracing::debug!(placeholders, "a metadata-only rewrite's placeholder follows the file");
    }
    Ok(generations)
}

/// A turn written into the file (its pixels or its orientation tag): the analysis, and the placeholder, made before are of
/// the file as it is now turned back by them, so they are recorded as made at the catalog rotation that many turns back.
/// Both are stale anyway (the mtime changed): until the import redoes the analysis and the Placeholders pass redoes the
/// placeholder (the identity no longer matches), the placeholder shows the file as it is now.
fn analysis_turned_back(tx: &Transaction, file_id: FileId, turns: Turns, exif: Orientation) -> Result<()> {
    let back = |stored: Turns| Turns::of(i64::from(stored.get()) - i64::from(turns.get()));
    change_turns(tx, ("analysis", "file_id", "rotation"), file_id.get(), back)?;
    // The file's tag is what the write left in it: exact, where the rest of the analysis is only stale.
    // Zero rows when the file has no analysis: its tag is then read when it is analyzed.
    let tagged =
        tx.execute("UPDATE analysis SET exif_orientation = ?2 WHERE file_id = ?1", (file_id.get(), exif.get()))?;
    tracing::debug!(tagged, "a turned-back file's orientation tag is recorded");
    change_turns(tx, ("placeholders", "file_id", "rotation"), file_id.get(), back)
}

/// The turn is kept in the catalog (the file can't hold it): the analysis, made without it, is stale (`files.pending`),
/// and the thumbnails no longer match (thumbs::Source).
fn add_catalog_rotation(tx: &Transaction, file_id: FileId, turns: Turns) -> Result<()> {
    change_turns(tx, ("files", "id", "turns"), file_id.get(), |stored| stored.plus(turns))
}

/// Sets the quarter turns of the row `key` = `id` of `table` (its `column`, a `Turns`) to `change` of what it holds, when the
/// row is there. The arithmetic is `Turns`'s, so the modulus is in one place and not in SQL.
fn change_turns(
    tx: &Transaction,
    (table, key, column): (&'static str, &'static str, &'static str),
    id: i64,
    change: impl FnOnce(Turns) -> Turns,
) -> Result<()> {
    let stored: Option<i64> =
        tx.query_row(&format!("SELECT {column} FROM {table} WHERE {key} = ?1"), [id], |r| r.get(0)).optional()?;
    if let Some(stored) = stored {
        let changed = change(Turns::of(stored));
        // The row the lookup above found is the one updated.
        let rows =
            tx.execute(&format!("UPDATE {table} SET {column} = ?2 WHERE {key} = ?1"), params![id, changed.get()])?;
        if rows != 1 {
            return Err(rusqlite::Error::StatementChangedRows(rows).into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browse::fixtures::{library, under_both_rules};
    use crate::fixture;
    use crate::fixture::{Plan, assert_streaming, assert_temps, raw, steps_of, with_billion_stats};
    use pg_model::ids::FolderId;
    use pg_model::rules::PathRules;
    use rusqlite::StatementStatus;

    /// A temp's record as a test makes it: a hash, and the original's (size, mtime) before the copy.
    fn recorded() -> TempRecord {
        TempRecord { hash: pg_model::analysis::FileHash([9; 32]), before: (10, 1) }
    }

    under_both_rules!(
        ratings_and_turns_queue_for_the_file,
        ratings_and_turns_queue_for_the_file_windows,
        ratings_and_turns_queue_for_the_file_posix
    );

    fn ratings_and_turns_queue_for_the_file(rules: PathRules) {
        let c = library(rules);
        c.set_rating(FileId::new(2), Rating::new(3), true).unwrap();
        assert_eq!(raw::queued(&c, 2, "rating"), Some(3));
        // Back to what the file holds (nothing): nothing to write.
        c.set_rating(FileId::new(2), None, true).unwrap();
        assert_eq!(raw::queued(&c, 2, "rating"), None);
        // A file that holds 4: clearing writes 0.
        raw::holds_rating(&c, FileId::new(1), Rating::new(4));
        c.set_rating(FileId::new(1), None, true).unwrap();
        assert_eq!(raw::queued(&c, 1, "rating"), Some(0));
        // BMP can't hold one; write-back off writes nothing.
        c.set_rating(FileId::new(4), Rating::new(5), true).unwrap();
        c.set_rating(FileId::new(3), Rating::new(5), false).unwrap();
        assert_eq!((raw::queued(&c, 4, "rating"), raw::queued(&c, 3, "rating")), (None, None));
        // Turns add up modulo 4; a full turn leaves nothing to do.
        assert_eq!(c.queue_rotation(FileId::new(1), Turns::new(1)).unwrap(), (Turns::new(1), 1));
        assert_eq!(c.queue_rotation(FileId::new(1), Turns::new(1)).unwrap(), (Turns::new(2), 2));
        assert_eq!(raw::queued(&c, 1, "rotation"), Some(2));
        assert_eq!(c.queue_rotation(FileId::new(1), Turns::new(2)).unwrap(), (Turns::new(0), 4));
        assert_eq!(raw::queued(&c, 1, "rotation"), None);
    }

    /// The counter adds the quarter turns each press queues (a counterclockwise press is three), and the write of them
    /// leaves it where it is.
    #[test]
    fn the_turns_queued_counter_adds_quarter_turns_and_no_write_lowers_it() {
        let c = library(PathRules::Windows);
        assert_eq!(c.queue_rotation(FileId::new(1), Turns::new(1)).unwrap(), (Turns::new(1), 1));
        assert_eq!(c.queue_rotation(FileId::new(1), Turns::new(3)).unwrap(), (Turns::new(0), 4));
        assert_eq!(c.queue_rotation(FileId::new(1), Turns::new(2)).unwrap(), (Turns::new(2), 6));
        let job = c.next_write(0).unwrap().unwrap();
        assert!(c.write_done(&job, WriteEffect::KeptInCatalog(Turns::new(2))).unwrap().is_none());
        assert_eq!(c.grid_entry(pg_model::ids::LinkId::new(1)).unwrap().unwrap().turns_queued, 6);
    }

    /// The grid reads the counter as a `u32`, so a queue that would pass `u32::MAX` is refused whole: the counter stays where
    /// it was, and the turns are not queued.
    #[test]
    fn a_queue_that_would_pass_the_counter_is_refused_whole() {
        let c = library(PathRules::Windows);
        let updated = c.conn.execute("UPDATE files SET turns_queued = ?1 WHERE id = 1", [i64::from(u32::MAX) - 1]);
        assert_eq!(updated.unwrap(), 1);
        assert_eq!(c.queue_rotation(FileId::new(1), Turns::new(1)).unwrap(), (Turns::new(1), u64::from(u32::MAX)));
        let refused = c.queue_rotation(FileId::new(1), Turns::new(1));
        assert!(matches!(refused, Err(crate::error::Error::TurnsFull { id: 1 })), "{refused:?}");
        assert_eq!(c.grid_entry(pg_model::ids::LinkId::new(1)).unwrap().unwrap().turns_queued, u32::MAX);
        assert_eq!(c.grid_entry(pg_model::ids::LinkId::new(1)).unwrap().unwrap().pending_turns, Turns::new(1));
    }

    #[test]
    fn a_job_is_taken_once_it_settles_and_done_applies_its_effect() {
        let c = library(PathRules::Windows);
        c.set_rating(FileId::new(1), Rating::new(3), true).unwrap();
        assert_eq!(c.queue_rotation(FileId::new(2), Turns::new(1)).unwrap(), (Turns::new(1), 1));
        // Both are new: nothing is ready until they settle (a settle time of 0 takes them now).
        let first = c.next_write(0).unwrap().unwrap();
        assert_eq!((first.file_id, first.write), (FileId::new(1), Write::Rating(Rating::new(3))));
        // The rating is in the file: the catalog records it, and the job leaves the queue.
        let after = (11, 101);
        let rewrite =
            Rewrite { before: Some((10, 1)), after, metadata_only: Some(pg_model::analysis::FileHash([7; 32])) };
        assert!(c.write_done(&first, WriteEffect::FileRating { rewrite, rating: Rating::new(3) }).unwrap().is_some());
        assert_eq!(raw::queued(&c, 1, "rating"), None);
        assert_eq!(raw::file_size(&c, FileId::new(1)), 11);
        // The turn can't go in the file: the catalog keeps it, and the upright size swaps at once.
        let turn = c.next_write(0).unwrap().unwrap();
        assert_eq!((turn.file_id, turn.write), (FileId::new(2), Write::Rotation(Turns::new(1))));
        assert!(c.write_done(&turn, WriteEffect::KeptInCatalog(Turns::new(1))).unwrap().is_none());
        assert_eq!(raw::queued(&c, 2, "rotation"), None);
        assert_eq!(raw::rotation_and_width(&c, FileId::new(2)), (1, 3));
        assert!(c.next_write(0).unwrap().is_none());
    }

    /// A file rewritten in place whose analysis is owed its duplicate hashes (`hashes_owed`) takes its new size and mtime,
    /// and no file hash: a hash alone would make the analysis look hashed while its pixel hashes are missing.
    #[test]
    fn a_rewrite_of_an_unhashed_file_follows_its_size_and_takes_no_hash() {
        let c = library(PathRules::Windows);
        // The analysis was made from the file as it was before the write: its size and mtime are the rewrite's `before`.
        let analysed = c
            .conn
            .execute(
                "UPDATE analysis SET file_hash = NULL, pixel_hash = NULL, size = 10, mtime = 1 WHERE file_id = 1",
                [],
            )
            .unwrap();
        assert_eq!(analysed, 1);
        assert_eq!(c.conn.execute("INSERT INTO hashes_owed(file_id) VALUES (1)", []).unwrap(), 1);
        c.set_rating(FileId::new(1), Rating::new(3), true).unwrap();
        let job = c.next_write(0).unwrap().unwrap();
        let after = (11, 101);
        let rewrite =
            Rewrite { before: Some((10, 1)), after, metadata_only: Some(pg_model::analysis::FileHash([7; 32])) };
        assert!(c.write_done(&job, WriteEffect::FileRating { rewrite, rating: Rating::new(3) }).unwrap().is_some());
        assert_eq!(raw::file_size(&c, FileId::new(1)), 11);
        let (size, file_hash): (i64, Option<Vec<u8>>) = c
            .conn
            .query_row("SELECT size, file_hash FROM analysis WHERE file_id = 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((size, file_hash), (11, None));
        // The file is not pending: a guarded size and mtime would leave the analysis stale, and every rating write would
        // then force a full re-import.
        let pending: i64 = c.conn.query_row("SELECT pending FROM files WHERE id = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(pending, 0);
        assert_eq!(c.owed_hashes().unwrap(), 1, "still owed: the Hashes pass makes them from the file as it is");
    }

    /// A write of the app's is new content even when the file's size and mtime come back as they were (a write within
    /// the mtime's tick): the file is one content generation up, and `write_done` says both generations (what the
    /// thumbnails move between). A rating write's analysis follows the file to the new generation; an analysis that does
    /// not follow (the bytes before the write unknown) is stale, though the size and mtime match it.
    #[test]
    fn a_write_that_keeps_the_size_and_mtime_is_still_a_new_content_generation() {
        let c = library(PathRules::Windows);
        let generation =
            || -> i64 { c.conn.query_row("SELECT content_gen FROM files WHERE id = 1", [], |r| r.get(0)).unwrap() };
        let pending =
            || -> i64 { c.conn.query_row("SELECT pending FROM files WHERE id = 1", [], |r| r.get(0)).unwrap() };
        let same: (u64, i64) =
            c.conn.query_row("SELECT size, mtime FROM files WHERE id = 1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        // The analysis is of the file as it is.
        let analysed = c
            .conn
            .execute(
                "UPDATE analysis SET (size, mtime, rotation, kind, content_gen) =
                     (SELECT size, mtime, turns, kind, content_gen FROM files WHERE id = 1)
                 WHERE file_id = 1",
                [],
            )
            .unwrap();
        assert_eq!(analysed, 1);
        assert_eq!(pending(), 0);
        let first = generation();

        c.set_rating(FileId::new(1), Rating::new(3), true).unwrap();
        let job = c.next_write(0).unwrap().unwrap();
        let rewrite =
            Rewrite { before: Some(same), after: same, metadata_only: Some(pg_model::analysis::FileHash([7; 32])) };
        let generations = c.write_done(&job, WriteEffect::FileRating { rewrite, rating: Rating::new(3) }).unwrap();
        assert_eq!(generations, Some(Generations { before: first, after: first + 1 }));
        assert_eq!(generation(), first + 1);
        assert_eq!(pending(), 0, "the analysis follows a rating write to the new generation");

        c.set_rating(FileId::new(1), Rating::new(4), true).unwrap();
        let job = c.next_write(0).unwrap().unwrap();
        let rewrite = Rewrite { before: None, after: same, metadata_only: None };
        let generations = c.write_done(&job, WriteEffect::FileRating { rewrite, rating: Rating::new(4) }).unwrap();
        assert_eq!(generations, Some(Generations { before: first + 1, after: first + 2 }));
        assert_eq!(pending(), 1, "an analysis of the generation before is stale, though its size and mtime match");
    }

    #[test]
    fn a_failure_waits_longer_and_an_offline_drive_does_not_count() {
        let c = library(PathRules::Windows);
        c.set_rating(FileId::new(1), Rating::new(3), true).unwrap();
        let job = c.next_write(0).unwrap().unwrap();
        c.write_failed(&job, "denied", false).unwrap();
        // One attempt in: due two settle times later, not now.
        assert!(c.next_write(1).unwrap().is_none());
        assert!(c.writes_attemptable().unwrap());
        let job = c.next_write(0).unwrap().unwrap();
        assert_eq!(job.attempts, 1);
        c.write_failed(&job, "offline", true).unwrap();
        let job = c.next_write(0).unwrap().unwrap();
        assert_eq!(job.attempts, 1, "an offline failure is not an attempt");
        assert_eq!(c.recent_write_errors(5).unwrap(), ["offline"]);
        c.drop_gone_write(&job).unwrap();
        assert_eq!(c.writes_remaining().unwrap(), 0);
    }

    /// A queue of 40 rotations, each file's row given a temp, an attempts count (up to the cap and past it) and a queue
    /// time (a few within the last few minutes, some tied) from `seed`. Returns the catalog and the time it was made at.
    fn forty_queued(seed: u64) -> (Catalog, i64) {
        let c = library(PathRules::Windows);
        let mut state = seed;
        let mut next = move |n: u64| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % n
        };
        let now: i64 = c.conn.query_row("SELECT unixepoch()", [], |r| r.get(0)).unwrap();
        for id in 5..=44 {
            let name: &'static str = Box::leak(format!("f{id}.jpg").into_boxed_str());
            fixture::insert(&c, &[fixture::File::new(FileId::new(id), FolderId::new(1), name, 7, 8)]).unwrap();
            assert_eq!(c.queue_rotation(FileId::new(id), Turns::new(1)).unwrap(), (Turns::new(1), 1));
            let temp = fixture::location(PathRules::Windows, &format!(r"D:\p\.f{id}.jpg.rotation.pg-write")).unwrap();
            let temp_bytes = PathRules::Windows.join(temp.place());
            let temp_volume = crate::types::volume_id(&c.conn, temp.volume()).unwrap();
            let attempts = i64::try_from(next(7)).unwrap();
            let queued = now - 10 - i64::try_from(next(60)).unwrap() * 3;
            let temped = next(3) == 0;
            let updated = c
                .conn
                .execute(
                    "UPDATE file_writes SET attempts = ?2, queued = ?3, temp = CASE WHEN ?4 THEN ?5 END,
                        temp_volume = CASE WHEN ?4 THEN ?6 END, temp_value = CASE WHEN ?4 THEN value END
                     WHERE file_id = ?1 AND kind = 'rotation'",
                    params![id, attempts, queued, temped, temp_bytes, temp_volume],
                )
                .unwrap();
            assert_eq!(updated, 1);
        }
        (c, now)
    }

    /// The probes' answer is the old single query's (`next_ready_reference`) at every step of draining the queue, for
    /// several settle times (some settle none of the rows, some a few of them, and the attempts' longer waits split them).
    #[test]
    fn next_ready_gives_the_order_of_the_old_query() {
        for seed in [1, 0x2545_F491] {
            for settle in [0, 1, 50, 100, 1000] {
                let (c, _) = forty_queued(seed);
                let mut drained = 0;
                loop {
                    let probed = c.next_write(settle).unwrap();
                    let reference = c.next_ready_reference(settle).unwrap();
                    assert_eq!(probed, reference, "seed {seed}, settle {settle}, after {drained}");
                    let Some(job) = probed else { break };
                    c.drop_gone_write(&job).unwrap();
                    drained += 1;
                }
            }
        }
    }

    /// The queue has a job with a temp first (the interrupted copies), then the others by queue time and row: the first
    /// settled job of the probes is that one, checked against a queue built to have a clear answer.
    #[test]
    fn an_interrupted_copy_comes_before_an_older_change() {
        let c = library(PathRules::Windows);
        c.set_rating(FileId::new(1), Rating::new(3), true).unwrap();
        assert_eq!(c.queue_rotation(FileId::new(2), Turns::new(1)).unwrap(), (Turns::new(1), 1));
        assert_eq!(c.conn.execute("UPDATE file_writes SET queued = 10 WHERE file_id = 1", []).unwrap(), 1);
        assert_eq!(c.conn.execute("UPDATE file_writes SET queued = 20 WHERE file_id = 2", []).unwrap(), 1);
        assert_eq!(c.next_write(0).unwrap().unwrap().file_id, FileId::new(1), "the older one first");
        let temp = fixture::location(PathRules::Windows, r"E:\p\.a.png.rotation.pg-write").unwrap();
        let volume = crate::types::volume_id(&c.conn, temp.volume()).unwrap();
        let recorded = c
            .conn
            .execute(
                "UPDATE file_writes SET temp = ?3, temp_volume = ?4, temp_value = value WHERE file_id = ?1 AND kind = ?2",
                params![2, "rotation", PathRules::Windows.join(temp.place()), volume],
            )
            .unwrap();
        assert_eq!(recorded, 1);
        assert_eq!(c.next_write(0).unwrap().unwrap().file_id, FileId::new(2), "a recorded temp first");
        assert_eq!(c.next_ready_reference(0).unwrap().unwrap().file_id, FileId::new(2));
    }

    /// The latest errors come first, a tie within a second broken by the file and the kind, and the limit keeps the
    /// newest.
    #[test]
    fn recent_errors_are_the_newest_in_a_fixed_order() {
        let c = library(PathRules::Windows);
        c.set_rating(FileId::new(1), Rating::new(3), true).unwrap();
        c.set_rating(FileId::new(2), Rating::new(3), true).unwrap();
        assert_eq!(c.queue_rotation(FileId::new(1), Turns::new(1)).unwrap(), (Turns::new(1), 1));
        let fail = |id: i64, kind: &str, queued: i64, error: &str| {
            let changed = c
                .conn
                .execute(
                    "UPDATE file_writes SET error = ?3, queued = ?4 WHERE file_id = ?1 AND kind = ?2",
                    params![id, kind, error, queued],
                )
                .unwrap();
            assert_eq!(changed, 1);
        };
        fail(1, "rating", 100, "oldest");
        fail(1, "rotation", 200, "tied, lower file");
        fail(2, "rating", 200, "tied, higher file");
        assert_eq!(c.recent_write_errors(5).unwrap(), ["tied, higher file", "tied, lower file", "oldest"]);
        assert_eq!(c.recent_write_errors(2).unwrap(), ["tied, higher file", "tied, lower file"]);
        // A tie on the file too: the kind decides.
        fail(1, "rating", 200, "tied, rating");
        assert_eq!(c.recent_write_errors(3).unwrap(), ["tied, higher file", "tied, lower file", "tied, rating"]);
    }

    fn attempts(c: &Catalog, id: i64, kind: &str) -> i64 {
        c.conn
            .query_row("SELECT attempts FROM file_writes WHERE file_id = ?1 AND kind = ?2", params![id, kind], |r| {
                r.get(0)
            })
            .unwrap()
    }

    /// A finishing copy is done with the value its temp carries: a turn or a rating made after the temp was recorded
    /// stays queued for the rest, with its attempts back to 0.
    #[test]
    fn a_finished_copy_leaves_a_later_change_queued() {
        let c = library(PathRules::Windows);
        // Three turns recorded in a temp; then one more turn (a full circle in all), and a failed copy.
        assert_eq!(c.queue_rotation(FileId::new(1), Turns::new(3)).unwrap(), (Turns::new(3), 3));
        let job = c.next_write(0).unwrap().unwrap();
        let temp = fixture::location(PathRules::Windows, r"D:\p\.b.jpg.rotation.pg-write").unwrap();
        let three = Write::Rotation(Turns::new(3));
        assert!(c.record_write_temp(&job, &temp, three, recorded()).unwrap());
        assert_eq!(c.queue_rotation(FileId::new(1), Turns::new(1)).unwrap(), (Turns::new(0), 4));
        assert_eq!(raw::queued(&c, 1, "rotation"), Some(0), "kept while its temp is recorded");
        let job = c.next_write(0).unwrap().unwrap();
        assert_eq!(job.temp, Some((temp, three)));
        c.write_failed(&job, "locked", false).unwrap();
        let job = c.next_write(0).unwrap().unwrap();
        let rewrite = Rewrite { before: None, after: (31, 7), metadata_only: None };
        assert!(
            c.write_done(
                &Job { write: three, ..job },
                WriteEffect::TurnedBack { rewrite, turns: Turns::new(3), exif: Orientation::new(6).unwrap() },
            )
            .unwrap()
            .is_some()
        );
        // Three turns are in the file: one is left to make the full circle. The file's tag is what the write left in it.
        assert_eq!(raw::queued(&c, 1, "rotation"), Some(1));
        let tag = raw::rows_of(&c, "SELECT exif_orientation FROM analysis WHERE file_id = 1", [], |r| {
            r.get::<_, Option<i64>>(0)
        });
        assert_eq!(tag, [Some(6)], "the analysis holds the tag the write left in the file");
        assert_eq!(attempts(&c, 1, "rotation"), 0);
        let rest = c.next_write(0).unwrap().unwrap();
        assert_eq!(rest.temp, None);
        c.drop_gone_write(&rest).unwrap();

        // A rating of 3 recorded in a temp, then 5: the copy of 3 is done, and 5 stays queued.
        c.set_rating(FileId::new(2), Rating::new(3), true).unwrap();
        let job = c.next_write(0).unwrap().unwrap();
        assert_eq!((job.file_id, job.kind()), (FileId::new(2), WriteKind::Rating));
        let temp = fixture::location(PathRules::Windows, r"E:\p\.a.png.rating.pg-write").unwrap();
        let (three, five) = (Rating::new(3).unwrap(), Rating::new(5).unwrap());
        assert!(c.record_write_temp(&job, &temp, Write::Rating(Some(three)), recorded()).unwrap());
        c.set_rating(FileId::new(2), Some(five), true).unwrap();
        let job = c.next_write(0).unwrap().unwrap();
        assert_eq!(
            (job.file_id, job.write, job.temp.as_ref().map(|t| t.1)),
            (FileId::new(2), Write::Rating(Some(five)), Some(Write::Rating(Some(three))))
        );
        let rewrite = Rewrite { before: None, after: (11, 9), metadata_only: None };
        assert!(
            c.write_done(
                &Job { write: Write::Rating(Some(three)), ..job },
                WriteEffect::FileRating { rewrite, rating: Some(three) },
            )
            .unwrap()
            .is_some()
        );
        assert_eq!(raw::queued(&c, 2, "rating"), Some(5));
        let in_file: u8 =
            c.conn.query_row("SELECT value FROM file_ratings WHERE file_id = 2", [], |r| r.get(0)).unwrap();
        assert_eq!(in_file, 3, "the file holds what the temp carried");
    }

    /// A copy that failed up to the cap keeps its temp, and is tried again: after a change to the file (even one that
    /// only goes back to what the file holds), and at each start of the writer.
    #[test]
    fn a_stuck_copy_is_tried_again_after_a_change_and_at_a_start() {
        let c = library(PathRules::Windows);
        c.set_rating(FileId::new(2), Rating::new(3), true).unwrap();
        let job = c.next_write(0).unwrap().unwrap();
        let temp = fixture::location(PathRules::Windows, r"E:\p\.a.png.rating.pg-write").unwrap();
        let three = Write::Rating(Rating::new(3));
        assert!(c.record_write_temp(&job, &temp, three, recorded()).unwrap());
        let stuck = |c: &Catalog| {
            for _ in 0..MAX_ATTEMPTS {
                c.write_failed(&job, "locked", false).unwrap();
            }
            assert_eq!(attempts(c, 2, "rating"), MAX_ATTEMPTS);
            assert!(c.next_write(0).unwrap().is_none(), "at the cap");
        };
        stuck(&c);
        // Back to what the file holds (none): the row stays for its copy, with its attempts back.
        c.set_rating(FileId::new(2), None, true).unwrap();
        assert_eq!(attempts(&c, 2, "rating"), 0);
        assert_eq!(c.next_write(0).unwrap().unwrap().temp, Some((temp, three)));
        stuck(&c);
        assert_eq!(c.retry_write_copies().unwrap(), 1);
        assert_eq!(attempts(&c, 2, "rating"), 0);
        // A failing write without a temp is not a copy: it keeps its attempts.
        assert_eq!(c.queue_rotation(FileId::new(1), Turns::new(1)).unwrap(), (Turns::new(1), 1));
        let turn = Job { file_id: FileId::new(1), write: Write::Rotation(Turns::new(1)), temp: None, attempts: 0 };
        c.write_failed(&turn, "locked", false).unwrap();
        assert_eq!(c.retry_write_copies().unwrap(), 0);
        assert_eq!(attempts(&c, 1, "rotation"), 1);
    }

    /// A rating is queued for an image whose format can hold one or isn't known yet (not analyzed), and not for a
    /// video, a format that can't hold one, or a file whose analysis failed.
    #[test]
    fn a_rating_is_queued_for_the_files_that_may_hold_one() {
        let c = crate::browse::fixtures::mixed_library(PathRules::Windows);
        // 5: a video; 7: its analysis failed; 8: not analyzed yet; 4: a BMP.
        for id in [4, 5, 7, 8] {
            c.set_rating(FileId::new(id), Rating::new(4), true).unwrap();
        }
        let queued: Vec<Option<i64>> = [4, 5, 7, 8].iter().map(|&id| raw::queued(&c, id, "rating")).collect();
        assert_eq!(queued, [None, None, None, Some(4)]);
        assert!(pg_model::media::rating_in_file_possible(Kind::Image, None));
        assert!(pg_model::media::rating_in_file_possible(Kind::Image, Some(Format::Jpeg)));
        assert!(!pg_model::media::rating_in_file_possible(Kind::Image, Some(Format::Bmp)));
        assert!(!pg_model::media::rating_in_file_possible(Kind::Video, None));
    }

    /// Each probe is a seek into the ready index, with no sort and no full scan: checked with no statistics, and again
    /// with those of a 1B-row queue (half its rows off a temp, each queued time near unique).
    #[test]
    fn the_next_job_comes_off_the_queue_index() {
        let c = library(PathRules::Windows);
        let guard = |conn: &Connection| -> Result<()> {
            let plan = Plan::of(conn, READY_PROBE)?;
            assert!(plan.mentions("file_writes_ready"), "{:?}", steps_of(&plan));
            assert_streaming(&plan);
            assert_temps(&plan, &[]);
            Ok(())
        };
        guard(&c.conn).unwrap();
        let billion = [
            ("file_writes", None, "1000000000"),
            ("file_writes", Some("file_writes_ready"), "1000000000 500000000 100000000 1"),
        ];
        with_billion_stats(&c.conn, &billion, guard).unwrap();
    }

    /// The probe at a queue of 10^6 settled rows reads one index entry of its class and attempts count: the answer is the
    /// earliest of them, with a bounded number of VM steps and no full scan.
    #[test]
    fn a_million_settled_rows_cost_a_seek_per_probe() {
        let c = library(PathRules::Windows);
        c.conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
        let inserted = c
            .conn
            .execute(
                "INSERT INTO file_writes(file_id, kind, value, queued, attempts)
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000000)
                 SELECT i, 'rotation', 1, unixepoch() - 100 - (i % 97), 0 FROM n",
                [],
            )
            .unwrap();
        assert_eq!(inserted, 1_000_000);
        // The earliest queued row is the one with the largest i % 97 (96), and the least rowid of those: file 96.
        let job = c.next_write(2).unwrap().unwrap();
        assert_eq!(job.file_id, FileId::new(96));
        let mut probe = c.conn.prepare(READY_PROBE).unwrap();
        let with_temp = probe.query_row(params![0, 0, 2], |r| r.get::<_, i64>(0)).optional().unwrap();
        assert_eq!(with_temp, None, "no row has a temp");
        let hit = probe.query_row(params![1, 0, 2], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(hit, 96, "the probe's own answer");
        assert!(
            probe.get_status(StatementStatus::VmStep) < 1000,
            "a probe is a seek, not a walk: {} VM steps",
            probe.get_status(StatementStatus::VmStep)
        );
        assert_eq!(probe.get_status(StatementStatus::FullscanStep), 0, "no full scan");
        c.conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    }

    /// The queue's order before parking: the old single query, with nothing skipped, for the reference of the order test.
    #[cfg(test)]
    impl Catalog {
        /// The old single query of [`Catalog::next_write`] (`NEXT_READY_REFERENCE`), as it was before the probes.
        pub(crate) fn next_ready_reference(&self, settle_secs: i64) -> Result<Option<Job>> {
            use rusqlite::types::Value;
            use std::rc::Rc;
            let skip = Rc::new(Vec::<Value>::new());
            Ok(self
                .conn
                .query_row(NEXT_READY_REFERENCE, (MAX_ATTEMPTS, settle_secs, skip), |r| self.job_at(r))
                .optional()?)
        }
    }

    /// A recorded temp's record reads back as it was written, and goes with the temp when it is cleared: the write itself
    /// stays queued.
    #[test]
    fn a_temp_record_reads_back_and_clears_with_its_temp() {
        let c = library(PathRules::Windows);
        c.set_rating(FileId::new(2), Rating::new(3), true).unwrap();
        let job = c.next_write(0).unwrap().unwrap();
        assert_eq!(c.temp_record(&job).unwrap(), None, "no temp, no record");
        let temp = fixture::location(PathRules::Windows, r"E:\p\.a.png.rating.pg-write").unwrap();
        assert!(c.record_write_temp(&job, &temp, job.write, recorded()).unwrap());
        assert_eq!(c.temp_record(&job).unwrap(), Some(recorded()));
        c.clear_temp(&job).unwrap();
        assert_eq!(c.temp_record(&job).unwrap(), None);
        assert_eq!(raw::queued(&c, 2, "rating"), Some(3), "the write is still queued");
    }

    #[test]
    fn a_file_with_no_row_has_no_folder() {
        let c = library(PathRules::Windows);
        assert!(c.file_folder(FileId::new(1)).unwrap().is_some());
        assert!(c.file_folder(FileId::new(999)).unwrap().is_none());
    }
}
