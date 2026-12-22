//! Parking: the write-back queue's offline jobs wait on their folder, the folder on its library folder (`roots`), and the
//! writer's prober (`pg_writeback::prober`) checks the folders and roots and tells the answers here. A job whose folder
//! is away has `file_writes.parked_folder` set, so [`Catalog::next_write`] does not offer it: the ready index holds only
//! the jobs that can be tried now.
//!
//! The schema (`baseline.sql`): `write_parked_roots(root_id, folder_id, recheck_at, state)`, one row per library folder that
//! has a parked folder; `write_parked_folders(folder_id, root_id, recheck_at)`, one row per parked folder (indexed by
//! `(root_id, recheck_at)`); and `file_writes.parked_folder`, the parked folder's id, on each parked job.
//!
//! What `recheck_at` means: `0` is due now; [`UNTIL_RELEASED`] (`i64::MAX`) is parked until a drive is connected again,
//! which only a change of the drives can make ([`Catalog::release_parked_on`]); any other value is the time of a retry
//! after a failed check. A finite value further ahead of the clock than [`RECHECK_HORIZON_SECS`] is due: the clock went
//! back, and the row would otherwise sleep for the size of the jump.
//!
//! The schedule. A root whose library folder is away is probed every [`ROOT_RECHECK_SECS`], and its folders are not probed
//! (they cannot be there): 10^5 parked folders on an absent root cost one root probe per interval. A root whose library
//! folder is there is not probed again at all (`UNTIL_RELEASED`): its folders are probed as they come due, and a folder
//! that finds its library folder gone asks the root again ([`Catalog::folder_answer`]). A folder found present releases
//! its oldest job, so that one write is tried as a probe; a job that ran with its folder present releases the folder's
//! other jobs ([`Catalog::release_folder_of`]). A folder found away waits [`FOLDER_RECHECK_SECS`]; a folder whose drive is
//! not connected waits until the drive is ([`Answer::Offline`]).
//!
//! Unparking on a change: the producers (`set_rating`, `queue_rotation`) clear `parked_folder` in their upserts, so a
//! changed file is tried at once; and the schema unparks a file's jobs when the file goes missing or present again
//! (`files_unpark_writes`), or a link of it moves to another folder or is new (`links_unpark_writes`,
//! `links_unpark_writes_new`). A file is parked on the folder of the link it is written through (`file_link!`).
//!
//! Nothing here reads the clock: every time is the caller's, in Unix seconds, so a test drives the schedule.

use std::rc::Rc;

use pg_model::ids::{FileId, FolderId, RootId};
use pg_model::location::Location;
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params};

use super::job::Job;
use crate::core::Catalog;
use crate::error::Result;
use crate::transaction::durable_transaction;
use crate::types::{covering_root, stored_location};

/// A root whose library folder is there. Its folders are probed as they come due; the root itself is not probed again
/// (its `recheck_at` is [`UNTIL_RELEASED`]) until one of its folders finds the library folder gone.
pub const ROOT_PRESENT: i64 = 0;
/// A root whose library folder is away: probed every [`ROOT_RECHECK_SECS`], or parked until its drive is connected.
pub const ROOT_ABSENT: i64 = 1;
/// Seconds between two probes of an away root.
pub const ROOT_RECHECK_SECS: i64 = 30;
/// Seconds before an away folder is probed again.
pub const FOLDER_RECHECK_SECS: i64 = 30;
/// `recheck_at` of a row parked until its drive is connected: released by [`Catalog::release_parked_on`], never by a clock.
pub const UNTIL_RELEASED: i64 = i64::MAX;
/// The furthest ahead of the clock that a legitimate finite `recheck_at` lies: the longest retry interval.
pub const RECHECK_HORIZON_SECS: i64 =
    if ROOT_RECHECK_SECS > FOLDER_RECHECK_SECS { ROOT_RECHECK_SECS } else { FOLDER_RECHECK_SECS };
/// The rows one statement moves in one transaction: a commit per chunk, so a drive's change does not hold the file for
/// all its parked rows at once.
const CHUNK: i64 = 2000;
/// The tries of a transaction that the file's busy timeout refused (another connection held the file).
const BUSY_TRIES: u32 = 3;

/// The answer to a probe of a root or a folder, as the writer tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// There. A folder found there releases its oldest job; a root's folders are then probed as they come due.
    Present,
    /// Its drive is not connected, or not usable: nothing to probe until the drive is connected again
    /// ([`UNTIL_RELEASED`]).
    Offline,
    /// Its drive is connected, and the folder is not there (or did not answer in time): probed again at the fixed
    /// interval.
    Away,
}

/// The roots due for a probe: `?1` is the time, `?2` the horizon ([`RECHECK_HORIZON_SECS`]), `?3` [`UNTIL_RELEASED`],
/// `?4` the most. Due at or before the time, or further ahead than the horizon (a clock that went back).
pub(crate) const DUE_ROOTS: &str = "SELECT p.root_id, v.serial, f.path FROM write_parked_roots p
     JOIN folders f ON f.id = p.folder_id JOIN volumes v ON v.id = f.volume
     WHERE p.recheck_at < ?3 AND (p.recheck_at <= ?1 OR p.recheck_at > ?1 + ?2) ORDER BY p.recheck_at, p.root_id LIMIT ?4";

/// The roots whose library folder was found there (`?1` is [`ROOT_PRESENT`]): their folders are probed as they come due.
pub(crate) const PRESENT_ROOTS: &str = "SELECT p.root_id, v.serial, f.path FROM write_parked_roots p
     JOIN folders f ON f.id = p.folder_id JOIN volumes v ON v.id = f.volume WHERE p.state = ?1 ORDER BY p.root_id";

/// The folders of one root due for a probe: `?1` is the root, `?2` the time, `?3` the horizon, `?4` [`UNTIL_RELEASED`],
/// `?5` the most. Served by the index `write_parked_folders_root (root_id, recheck_at)`.
pub(crate) const DUE_FOLDERS: &str = "SELECT w.folder_id, v.serial, fo.path FROM write_parked_folders w
     JOIN folders fo ON fo.id = w.folder_id JOIN volumes v ON v.id = fo.volume
     WHERE w.root_id = ?1 AND w.recheck_at < ?4 AND (w.recheck_at <= ?2 OR w.recheck_at > ?2 + ?3)
     ORDER BY w.recheck_at, w.folder_id LIMIT ?5";

/// The earliest finite `recheck_at` a probe is due at: a root's, and a folder's under a present root (`?1` is
/// [`UNTIL_RELEASED`], `?2` [`ROOT_PRESENT`]). A folder under an absent root is not probed, so it is not counted. One seek
/// per root on `(root_id, recheck_at)`: a global minimum over that index would scan it.
pub(crate) const NEXT_PROBE: &str = "SELECT min(t) FROM (
     SELECT min(recheck_at) AS t FROM write_parked_roots WHERE recheck_at < ?1
     UNION ALL
     SELECT (SELECT min(w.recheck_at) FROM write_parked_folders w WHERE w.root_id = p.root_id AND w.recheck_at < ?1)
     FROM write_parked_roots p WHERE p.state = ?2)";

/// Whether [`RELEASE_ROOTS`] or [`RELEASE_FOLDERS`] would move a row: `?1` [`UNTIL_RELEASED`], `?2` the connected drives'
/// serials (`rarray`), `?3` [`ROOT_ABSENT`]. The roots arm carries the absent filter: a present root parked at
/// `UNTIL_RELEASED` is healthy, and releasing it would probe it on every pass.
const ANY_RELEASE: &str = "SELECT EXISTS(SELECT 1 FROM write_parked_roots p
     JOIN folders fo ON fo.id = p.folder_id JOIN volumes v ON v.id = fo.volume
     WHERE p.recheck_at = ?1 AND p.state = ?3 AND v.serial IN rarray(?2))
  OR EXISTS(SELECT 1 FROM write_parked_folders w WHERE w.recheck_at = ?1 AND w.root_id IN (
     SELECT r.id FROM roots r JOIN folders rf ON rf.id = r.folder_id JOIN volumes v ON v.id = rf.volume
     WHERE v.serial IN rarray(?2)))";

/// One chunk of the release of the absent roots on connected drives: `?1` [`UNTIL_RELEASED`], `?2` the serials, `?3`
/// [`ROOT_ABSENT`], `?4` the chunk. Released to `0`: due at once.
const RELEASE_ROOTS: &str = "UPDATE write_parked_roots SET recheck_at = 0 WHERE root_id IN (
     SELECT p.root_id FROM write_parked_roots p JOIN folders fo ON fo.id = p.folder_id JOIN volumes v ON v.id = fo.volume
     WHERE p.recheck_at = ?1 AND p.state = ?3 AND v.serial IN rarray(?2) LIMIT ?4)";

/// One chunk of the release of the folders under roots on connected drives: `?1` [`UNTIL_RELEASED`], `?2` the serials,
/// `?4` the chunk (`?3` is unused here, so the statements share their parameters).
const RELEASE_FOLDERS: &str = "UPDATE write_parked_folders SET recheck_at = 0 WHERE folder_id IN (
     SELECT w.folder_id FROM write_parked_folders w WHERE w.recheck_at = ?1 AND w.root_id IN (
     SELECT r.id FROM roots r JOIN folders rf ON rf.id = r.folder_id JOIN volumes v ON v.id = rf.volume
     WHERE v.serial IN rarray(?2)) LIMIT ?4)";

/// One chunk of a drive's loss: the parked folders of one root, set to [`UNTIL_RELEASED`]. `?1` [`UNTIL_RELEASED`], `?2`
/// the root, `?3` the chunk.
const PARK_FOLDERS: &str = "UPDATE write_parked_folders SET recheck_at = ?1 WHERE folder_id IN (
     SELECT folder_id FROM write_parked_folders WHERE root_id = ?2 AND recheck_at < ?1 LIMIT ?3)";

/// A root that is probed: its id, and the location of its library folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParkedRoot {
    /// The library folder (`roots.id`).
    pub root: RootId,
    /// Its location.
    pub location: Location,
}

/// A parked folder that is probed: its id, and its location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParkedFolder {
    /// The folder (`folders.id`).
    pub folder: FolderId,
    /// Its location.
    pub location: Location,
}

/// A parked row's id, its volume's serial and its stored place.
fn parked_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<(i64, i64, Vec<u8>)> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
}

impl Catalog {
    /// Parks the job on its folder, and the folder on the library folder that covers it, at `now`. `decide` gives the
    /// answer for the folder's drive (its serial, as the catalog holds it, bit-cast back to `u64`): an offline or away
    /// answer parks the folder, and a `Present` one is taken as away. The root is probed next (a new root row is due at
    /// once, and an absent root parked at [`UNTIL_RELEASED`] is due again); a new folder row is probed again at
    /// `now + FOLDER_RECHECK_SECS`, or parked until its drive is connected when `decide` says offline. A folder already
    /// parked is left on its schedule, unless the answer is offline or the folder was parked until its drive came back.
    /// `false` when no library folder holds the file's folder (the job is not parked: the caller counts its failure
    /// instead, so a job that can't be parked is not offered again at each settle time).
    pub fn park_write(&self, job: &Job, decide: &dyn Fn(u64) -> Answer, now: i64) -> Result<bool> {
        let rules = self.rules;
        let tx = durable_transaction(&self.conn)?;
        let row: Option<(i64, i64, Vec<u8>)> = tx
            .query_row(
                concat!(
                    "SELECT fo.id, v.serial, fo.path FROM files f JOIN links l ON l.id = ",
                    file_link!("f"),
                    " JOIN folders fo ON fo.id = l.folder_id JOIN volumes v ON v.id = fo.volume WHERE f.id = ?1"
                ),
                [job.file_id.get()],
                parked_row,
            )
            .optional()?;
        let Some((folder, serial, bytes)) = row else { return Ok(false) };
        let answer = decide(serial.cast_unsigned());
        let folder_location = stored_location(rules, serial, &bytes)?;
        let Some(root) = covering_root(&tx, rules, &folder_location)? else { return Ok(false) };
        // A healthy present root is left alone: a later park must not make it due, or every failing job would re-open
        // its disk. An absent root is due again: a park on it is a new reason to look.
        // Zero rows when the root is healthy and present: the usual case, which is left alone.
        let rooted = tx.execute(
            "INSERT INTO write_parked_roots(root_id, folder_id, recheck_at, state)
             VALUES (?1, (SELECT folder_id FROM roots WHERE id = ?1), ?2, ?3)
             ON CONFLICT(root_id) DO UPDATE SET recheck_at = excluded.recheck_at
             WHERE write_parked_roots.state = ?4 AND write_parked_roots.recheck_at = ?5",
            params![root.id.get(), now, ROOT_PRESENT, ROOT_ABSENT, UNTIL_RELEASED],
        )?;
        tracing::debug!(root = root.id.get(), rooted, "a root is parked for a probe");
        let folder_recheck = match answer {
            Answer::Offline => UNTIL_RELEASED,
            Answer::Present | Answer::Away => now + FOLDER_RECHECK_SECS,
        };
        // A row at the offline mark yields to an away answer and the reverse; a finite schedule is otherwise kept.
        // Zero rows when the folder's schedule is kept as it is: the same as the root's.
        let parked_folder = tx.execute(
            "INSERT INTO write_parked_folders(folder_id, root_id, recheck_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(folder_id) DO UPDATE SET recheck_at = excluded.recheck_at
             WHERE write_parked_folders.recheck_at = ?4 OR excluded.recheck_at = ?4",
            params![folder, root.id.get(), folder_recheck, UNTIL_RELEASED],
        )?;
        tracing::debug!(folder, parked_folder, "a folder is parked for a probe");
        let marked = tx.execute(
            "UPDATE file_writes SET parked_folder = ?3 WHERE file_id = ?1 AND kind = ?2",
            params![job.file_id.get(), job.kind().key(), folder],
        )?;
        if marked != 1 {
            // The job's row is gone (a removal, or a write that finished, took it): nothing is parked, so the caller
            // counts the failure instead, and the transaction goes back with the rows above.
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    /// The job of `file` ran with its folder present (its write went through, or failed for a reason other than the
    /// folder's absence): the folder's other parked jobs are released, and its row goes. A file with no parked folder is
    /// a read of one row and nothing else.
    pub fn release_folder_of(&self, file: FileId) -> Result<()> {
        let tx = durable_transaction(&self.conn)?;
        let folder: Option<i64> = tx
            .query_row(
                concat!("SELECT l.folder_id FROM files f JOIN links l ON l.id = ", file_link!("f"), " WHERE f.id = ?1"),
                [file.get()],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(folder) = folder
            && is_parked_folder(&tx, folder)?
        {
            // Zero rows when the folder's row is left with no job parked under it: a normal outcome.
            let released =
                tx.execute("UPDATE file_writes SET parked_folder = NULL WHERE parked_folder = ?1", [folder])?;
            tracing::debug!(folder, released, "a folder's parked jobs are released");
            drop_folder_row(&tx, folder)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The roots due for a probe at `now`, at most `limit`, the oldest first.
    pub fn parked_roots_due(&self, now: i64, limit: usize) -> Result<Vec<ParkedRoot>> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut stmt = self.conn.prepare_cached(DUE_ROOTS)?;
        let rows = stmt.query_map(params![now, RECHECK_HORIZON_SECS, UNTIL_RELEASED, limit], parked_row)?;
        self.parked_roots(rows)
    }

    /// The roots whose library folder was found there (their folders are probed as they come due).
    pub fn parked_roots_present(&self) -> Result<Vec<ParkedRoot>> {
        let mut stmt = self.conn.prepare_cached(PRESENT_ROOTS)?;
        let rows = stmt.query_map([ROOT_PRESENT], parked_row)?;
        self.parked_roots(rows)
    }

    /// The folders of `root` due for a probe at `now`, at most `limit`, the oldest first.
    pub fn parked_folders_due(&self, root: RootId, now: i64, limit: usize) -> Result<Vec<ParkedFolder>> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut stmt = self.conn.prepare_cached(DUE_FOLDERS)?;
        let params = params![root.get(), now, RECHECK_HORIZON_SECS, UNTIL_RELEASED, limit];
        let rows = stmt.query_map(params, parked_row)?;
        let mut out = Vec::new();
        for row in rows {
            let (folder, serial, bytes) = row?;
            let location = stored_location(self.rules, serial, &bytes)?;
            out.push(ParkedFolder { folder: FolderId::new(folder), location });
        }
        Ok(out)
    }

    /// The earliest time a probe is due at: the smallest finite `recheck_at` of a root, and of a folder under a present
    /// root. `None` when nothing is to be probed. Rows parked until their drive is connected are not counted: only a
    /// change of the drives frees them ([`Catalog::release_parked_on`]).
    pub fn next_probe(&self) -> Result<Option<i64>> {
        let next: Option<i64> = self.conn.query_row(NEXT_PROBE, params![UNTIL_RELEASED, ROOT_PRESENT], |r| r.get(0))?;
        Ok(next)
    }

    /// The answer to a root's probe at `now`. Present: the root is not probed again ([`UNTIL_RELEASED`]). Offline: absent
    /// until its drive is connected again. Away: absent, probed again in [`ROOT_RECHECK_SECS`]. A root with no parked
    /// folder left is forgotten.
    pub fn root_answer(&self, root: RootId, answer: Answer, now: i64) -> Result<()> {
        let tx = durable_transaction(&self.conn)?;
        let folders: bool =
            tx.query_row("SELECT EXISTS(SELECT 1 FROM write_parked_folders WHERE root_id = ?1)", [root.get()], |r| {
                r.get(0)
            })?;
        if folders {
            let (state, recheck) = match answer {
                Answer::Present => (ROOT_PRESENT, UNTIL_RELEASED),
                Answer::Offline => (ROOT_ABSENT, UNTIL_RELEASED),
                Answer::Away => (ROOT_ABSENT, now + ROOT_RECHECK_SECS),
            };
            // The root's folders are parked under its row, which the park made with them: one row is there.
            let set = tx.execute(
                "UPDATE write_parked_roots SET state = ?2, recheck_at = ?3 WHERE root_id = ?1",
                params![root.get(), state, recheck],
            )?;
            crate::error::one_row(set, "the parked root's state")?;
        } else {
            // Zero rows when the root has no row: there is nothing parked under it to forget.
            let forgotten = tx.execute("DELETE FROM write_parked_roots WHERE root_id = ?1", [root.get()])?;
            tracing::debug!(forgotten, "a root with no parked folder is forgotten");
        }
        tx.commit()?;
        Ok(())
    }

    /// The answer to a folder's probe at `now`. Present: its oldest parked job is released, to be tried as the probe (a
    /// failure away parks it again; a try that goes through releases the rest, [`Catalog::release_folder_of`]). Away: the
    /// folder is probed again in [`FOLDER_RECHECK_SECS`], and a present root is asked again in [`ROOT_RECHECK_SECS`] (a
    /// folder missing on a mounted drive is how its root learns the library folder is gone). Offline: the folder waits
    /// until its drive is connected, and so do the other folders of its root, which the root turns absent for. A folder
    /// with no parked job left has its row removed. A folder whose row is gone has nothing to tell, and the answer is
    /// dropped.
    pub fn folder_answer(&self, folder: FolderId, answer: Answer, now: i64) -> Result<()> {
        let key = folder.get();
        let tx = durable_transaction(&self.conn)?;
        if !is_parked_folder(&tx, key)? {
            tx.commit()?;
            return Ok(());
        }
        if answer == Answer::Present {
            // Zero rows when no job is parked under the folder: the check below then drops its row.
            let released = tx.execute(
                "UPDATE file_writes SET parked_folder = NULL WHERE rowid = (
                     SELECT rowid FROM file_writes WHERE parked_folder = ?1 ORDER BY queued, rowid LIMIT 1)",
                [key],
            )?;
            tracing::debug!(folder = key, released, "a present folder's oldest parked job is released");
        }
        let parked: bool =
            tx.query_row("SELECT EXISTS(SELECT 1 FROM file_writes WHERE parked_folder = ?1)", [key], |r| r.get(0))?;
        if !parked {
            drop_folder_row(&tx, key)?;
            tx.commit()?;
            return Ok(());
        }
        let root: i64 =
            tx.query_row("SELECT root_id FROM write_parked_folders WHERE folder_id = ?1", [key], |r| r.get(0))?;
        let recheck = match answer {
            Answer::Offline => UNTIL_RELEASED,
            Answer::Present | Answer::Away => now + FOLDER_RECHECK_SECS,
        };
        // The folder's row was read above, so it is the one row this updates.
        let sql = "UPDATE write_parked_folders SET recheck_at = ?2 WHERE folder_id = ?1";
        let rechecked = tx.execute(sql, params![key, recheck])?;
        if rechecked != 1 {
            return Err(rusqlite::Error::StatementChangedRows(rechecked).into());
        }
        match answer {
            // The drive went with this folder: the root is absent until it is back, and its folders are parked with it.
            Answer::Offline => {
                // The folder's row names this root, and the park made the root's row with it: one row is there.
                let set = tx.execute(
                    "UPDATE write_parked_roots SET state = ?2, recheck_at = ?3 WHERE root_id = ?1",
                    params![root, ROOT_ABSENT, UNTIL_RELEASED],
                )?;
                crate::error::one_row(set, "the parked root's state")?;
            }
            // A present root is never probed on its own: its folder finding the library folder gone is the reason to
            // ask it again, once per interval, and only while it is at the offline mark (a root already scheduled stays).
            Answer::Away => {
                // Zero rows when the root is not at the offline mark, or already scheduled: both are kept as they are.
                let asked = tx.execute(
                    "UPDATE write_parked_roots SET recheck_at = ?2
                     WHERE root_id = ?1 AND state = ?3 AND recheck_at = ?4",
                    params![root, now + ROOT_RECHECK_SECS, ROOT_PRESENT, UNTIL_RELEASED],
                )?;
                tracing::debug!(root, asked, "a present root is asked again");
            }
            Answer::Present => {}
        }
        tx.commit()?;
        if answer == Answer::Offline {
            self.park_folders_of(root)?;
        }
        Ok(())
    }

    /// Releases every job parked under a folder that has no parked-folder row: a folder row removed by a cascade (its
    /// folder went) leaves its jobs parked on nothing. The writer does this once per start, before its first drain. The
    /// number released.
    pub fn release_orphan_parks(&self) -> Result<u64> {
        let tx = durable_transaction(&self.conn)?;
        let released = tx.execute(
            "UPDATE file_writes SET parked_folder = NULL WHERE parked_folder IS NOT NULL
             AND parked_folder NOT IN (SELECT folder_id FROM write_parked_folders)",
            [],
        )?;
        tx.commit()?;
        Ok(u64::try_from(released).unwrap_or(0))
    }

    /// Releases the parked rows whose drive is one of `serials` (the connected drives): an absent root parked until its
    /// drive is back, and the folders under a root on such a drive, are due at once. A pass that finds none reads and
    /// writes nothing beyond two index seeks. The writes go a chunk to a transaction, each retried while the file is
    /// busy. Every such row is released, whichever drive went away after the writer looked at it. The rows released.
    pub fn release_parked_on(&self, serials: &[i64]) -> Result<u64> {
        if serials.is_empty() {
            return Ok(0);
        }
        let list: Rc<Vec<Value>> = Rc::new(serials.iter().map(|serial| Value::Integer(*serial)).collect());
        let pending: bool =
            self.conn.query_row(ANY_RELEASE, (UNTIL_RELEASED, Rc::clone(&list), ROOT_ABSENT), |r| r.get(0))?;
        if !pending {
            return Ok(0);
        }
        let roots =
            self.in_chunks(|c| c.execute(RELEASE_ROOTS, (UNTIL_RELEASED, Rc::clone(&list), ROOT_ABSENT, CHUNK)))?;
        let folders =
            self.in_chunks(|c| c.execute(RELEASE_FOLDERS, (UNTIL_RELEASED, Rc::clone(&list), ROOT_ABSENT, CHUNK)))?;
        Ok(roots + folders)
    }

    /// Marks every parked row below [`UNTIL_RELEASED`] due: a start of the writer looks at them again (a drive may be back,
    /// a folder gone). The rows at [`UNTIL_RELEASED`] are not touched: only the release frees them, so a second process
    /// starting a writer does not reset this one's offline rows.
    pub fn mark_parked_due(&self) -> Result<()> {
        let tx = durable_transaction(&self.conn)?;
        // Zero rows when nothing is parked below the mark: a normal outcome, so the counts are logged.
        let roots =
            tx.execute("UPDATE write_parked_roots SET recheck_at = 0 WHERE recheck_at < ?1", [UNTIL_RELEASED])?;
        let folders =
            tx.execute("UPDATE write_parked_folders SET recheck_at = 0 WHERE recheck_at < ?1", [UNTIL_RELEASED])?;
        tracing::debug!(roots, folders, "the parked rows below the mark are marked due");
        tx.commit()?;
        Ok(())
    }

    /// The folders of `root` not yet at [`UNTIL_RELEASED`] are set there, a chunk to a transaction, until none is left: a
    /// drive gone with 10^5 parked folders costs one commit per chunk, not one per folder.
    fn park_folders_of(&self, root: i64) -> Result<()> {
        let parked = self.in_chunks(|c| c.execute(PARK_FOLDERS, params![UNTIL_RELEASED, root, CHUNK]))?;
        tracing::debug!(root, parked, "the folders of a root whose drive went are parked");
        Ok(())
    }

    /// Runs `statement` a chunk to a transaction, until a chunk moves fewer rows than a full one, and returns the rows
    /// moved. A chunk whose transaction the file's busy timeout refused is tried again ([`BUSY_TRIES`] in all); the error
    /// of the last try is the caller's.
    fn in_chunks(&self, statement: impl Fn(&Connection) -> rusqlite::Result<usize>) -> Result<u64> {
        let mut total: u64 = 0;
        loop {
            let moved = self.chunk(&statement)?;
            total = total.saturating_add(u64::try_from(moved).unwrap_or(0));
            if i64::try_from(moved).unwrap_or(i64::MAX) < CHUNK {
                return Ok(total);
            }
        }
    }

    /// One chunk, in its own durable transaction; a busy refusal is tried again, a few times.
    fn chunk(&self, statement: &impl Fn(&Connection) -> rusqlite::Result<usize>) -> Result<usize> {
        let mut tries = 1;
        loop {
            let attempt = (|| -> Result<usize> {
                let tx = durable_transaction(&self.conn)?;
                let moved = statement(&tx)?;
                tx.commit()?;
                Ok(moved)
            })();
            match attempt {
                Err(e) if e.is_busy() && tries < BUSY_TRIES => tries += 1,
                other => return other,
            }
        }
    }

    fn parked_roots<I>(&self, rows: I) -> Result<Vec<ParkedRoot>>
    where
        I: Iterator<Item = rusqlite::Result<(i64, i64, Vec<u8>)>>,
    {
        let mut out = Vec::new();
        for row in rows {
            let (root, serial, bytes) = row?;
            out.push(ParkedRoot { root: RootId::new(root), location: stored_location(self.rules, serial, &bytes)? });
        }
        Ok(out)
    }
}

/// Whether `folder` has a parked-folder row.
fn is_parked_folder(conn: &Connection, folder: i64) -> Result<bool> {
    Ok(conn
        .query_row("SELECT EXISTS(SELECT 1 FROM write_parked_folders WHERE folder_id = ?1)", [folder], |r| r.get(0))?)
}

/// Removes `folder`'s parked-folder row, and its root's row when that was the root's last parked folder.
fn drop_folder_row(conn: &Connection, folder: i64) -> Result<()> {
    let root: Option<i64> = conn
        .query_row("SELECT root_id FROM write_parked_folders WHERE folder_id = ?1", [folder], |r| r.get(0))
        .optional()?;
    let Some(root) = root else { return Ok(()) };
    // The row the lookup above found is the one deleted.
    let deleted = conn.execute("DELETE FROM write_parked_folders WHERE folder_id = ?1", [folder])?;
    if deleted != 1 {
        return Err(rusqlite::Error::StatementChangedRows(deleted).into());
    }
    // Zero rows when the root still has parked folders: its row stays.
    let forgotten = conn.execute(
        "DELETE FROM write_parked_roots WHERE root_id = ?1
         AND NOT EXISTS (SELECT 1 FROM write_parked_folders WHERE root_id = ?1)",
        [root],
    )?;
    tracing::debug!(root, forgotten, "a root with no parked folder left is forgotten");
    Ok(())
}

#[cfg(test)]
mod tests;
