//! Parking: the write-back queue's offline jobs wait on their folder, the folder on its library folder (`roots`), and the
//! writer's prober (`pg_writeback::prober`) checks the folders and roots and tells the answers here. A job whose folder
//! is away has `file_writes.parked_folder` set, so [`Catalog::next_write`] does not offer it: the ready index holds only
//! the jobs that can be tried now.
//!
//! The schema (`baseline.sql`): `write_parked_roots(root_id, folder_id, recheck_at, state)`, one row per library folder that
//! has a parked folder; `write_parked_folders(folder_id, root_id, recheck_at)`, one row per parked folder, probed again
//! at `recheck_at` (indexed by `(root_id, recheck_at)`); and `file_writes.parked_folder`, the parked folder's id, on each
//! parked job.
//!
//! The schedule. While a root is absent none of its folders is probed (they cannot be there), so 10^5 parked folders on
//! an absent root cost one root probe per [`ROOT_RECHECK_SECS`]. A present root's folders are probed as they come due. A
//! folder found present releases its oldest job, so that one write is tried as a probe; a job that ran with its folder
//! present releases the folder's other jobs ([`Catalog::release_folder_of`]). A folder found away waits
//! [`FOLDER_RECHECK_SECS`].
//!
//! Unparking on a change: the producers (`set_rating`, `queue_rotation`) clear `parked_folder` in their upserts, so a
//! changed file is tried at once; and the schema unparks a file's jobs when the file goes missing or present again
//! (`files_unpark_writes`), or a link of it moves to another folder or is new (`links_unpark_writes`,
//! `links_unpark_writes_new`). A file is parked on the folder of the link it is written through (`file_link!`).
//!
//! Nothing here reads the clock: every time is the caller's, in Unix seconds, so a test drives the schedule.

use pg_model::ids::{FileId, FolderId, RootId};
use pg_model::location::Location;
use rusqlite::{Connection, OptionalExtension, params};

use super::job::Job;
use crate::core::Catalog;
use crate::error::Result;
use crate::transaction::durable_transaction;
use crate::types::{covering_root, stored_location};

/// A root whose library folder is there: its folders are probed as they come due.
pub const ROOT_PRESENT: i64 = 0;
/// A root whose library folder is away: it is probed every [`ROOT_RECHECK_SECS`], and its folders are not probed.
pub const ROOT_ABSENT: i64 = 1;
/// Seconds between two probes of an absent root.
pub const ROOT_RECHECK_SECS: i64 = 30;
/// Seconds before a parked folder is probed again, after it was found away.
pub const FOLDER_RECHECK_SECS: i64 = 30;

/// The roots due for a probe, by their recheck time (at most `?2` of them).
pub(crate) const DUE_ROOTS: &str = "SELECT p.root_id, v.serial, f.path FROM write_parked_roots p
     JOIN folders f ON f.id = p.folder_id JOIN volumes v ON v.id = f.volume WHERE p.recheck_at <= ?1
     ORDER BY p.recheck_at, p.root_id LIMIT ?2";

/// The roots whose library folder was found there (`?1` is [`ROOT_PRESENT`]): their folders are probed as they come due.
pub(crate) const PRESENT_ROOTS: &str = "SELECT p.root_id, v.serial, f.path FROM write_parked_roots p
     JOIN folders f ON f.id = p.folder_id JOIN volumes v ON v.id = f.volume WHERE p.state = ?1 ORDER BY p.root_id";

/// The folders of one root due for a probe, by their recheck time (at most `?3` of them). Served by the index
/// `write_parked_folders_root (root_id, recheck_at)`.
pub(crate) const DUE_FOLDERS: &str = "SELECT w.folder_id, v.serial, fo.path FROM write_parked_folders w
     JOIN folders fo ON fo.id = w.folder_id JOIN volumes v ON v.id = fo.volume
     WHERE w.root_id = ?1 AND w.recheck_at <= ?2 ORDER BY w.recheck_at, w.folder_id LIMIT ?3";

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
    /// Parks the job on its folder, and the folder on the library folder that covers it, at `now`. The root is probed
    /// next (a new root row is due at once); a new folder row is probed again at `now + FOLDER_RECHECK_SECS`; a folder
    /// already parked keeps its schedule. `false` when no library folder holds the file's folder (the job is not parked:
    /// the caller counts its failure instead, so a job that can't be parked is not offered again at each settle time).
    pub fn park_write(&self, job: &Job, now: i64) -> Result<bool> {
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
        let folder_location = stored_location(rules, serial, &bytes)?;
        let Some(root) = covering_root(&tx, rules, &folder_location)? else { return Ok(false) };
        tx.execute(
            "INSERT INTO write_parked_roots(root_id, folder_id, recheck_at, state)
             VALUES (?1, (SELECT folder_id FROM roots WHERE id = ?1), ?2, ?3)
             ON CONFLICT(root_id) DO NOTHING",
            params![root.id.get(), now, ROOT_PRESENT],
        )?;
        tx.execute(
            "INSERT INTO write_parked_folders(folder_id, root_id, recheck_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(folder_id) DO NOTHING",
            params![folder, root.id.get(), now + FOLDER_RECHECK_SECS],
        )?;
        tx.execute(
            "UPDATE file_writes SET parked_folder = ?3 WHERE file_id = ?1 AND kind = ?2",
            params![job.file_id.get(), job.kind().key(), folder],
        )?;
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
            tx.execute("UPDATE file_writes SET parked_folder = NULL WHERE parked_folder = ?1", [folder])?;
            drop_folder_row(&tx, folder)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The roots due for a probe at `now`, at most `limit`, the oldest first.
    pub fn parked_roots_due(&self, now: i64, limit: usize) -> Result<Vec<ParkedRoot>> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut stmt = self.conn.prepare_cached(DUE_ROOTS)?;
        let rows = stmt.query_map(params![now, limit], parked_row)?;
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
        let rows = stmt.query_map(params![root.get(), now, limit], parked_row)?;
        let mut out = Vec::new();
        for row in rows {
            let (folder, serial, bytes) = row?;
            let location = stored_location(self.rules, serial, &bytes)?;
            out.push(ParkedFolder { folder: FolderId::new(folder), location });
        }
        Ok(out)
    }

    /// Whether any folder is parked. The writer keeps ticking its prober while one is.
    pub fn any_parked(&self) -> Result<bool> {
        Ok(self.conn.query_row("SELECT EXISTS(SELECT 1 FROM write_parked_folders)", [], |r| r.get(0))?)
    }

    /// The answer to a root's probe at `now`: `present` sets its state, and its next probe is due in
    /// [`ROOT_RECHECK_SECS`]. A root with no parked folder left is forgotten.
    pub fn root_answer(&self, root: RootId, present: bool, now: i64) -> Result<()> {
        let tx = durable_transaction(&self.conn)?;
        let state = if present { ROOT_PRESENT } else { ROOT_ABSENT };
        let folders: bool =
            tx.query_row("SELECT EXISTS(SELECT 1 FROM write_parked_folders WHERE root_id = ?1)", [root.get()], |r| {
                r.get(0)
            })?;
        if folders {
            tx.execute(
                "UPDATE write_parked_roots SET state = ?2, recheck_at = ?3 WHERE root_id = ?1",
                params![root.get(), state, now + ROOT_RECHECK_SECS],
            )?;
        } else {
            tx.execute("DELETE FROM write_parked_roots WHERE root_id = ?1", [root.get()])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The answer to a folder's probe at `now`. Present: its oldest parked job is released, to be tried as the probe (a
    /// failure away parks it again; a try that goes through releases the rest, [`Catalog::release_folder_of`]). Either
    /// way the folder is probed again in [`FOLDER_RECHECK_SECS`] while it has parked jobs, and its row goes when it has
    /// none. A folder whose row is gone has nothing to tell, and the answer is dropped.
    pub fn folder_answer(&self, folder: FolderId, present: bool, now: i64) -> Result<()> {
        let tx = durable_transaction(&self.conn)?;
        let key = folder.get();
        if !is_parked_folder(&tx, key)? {
            tx.commit()?;
            return Ok(());
        }
        if present {
            tx.execute(
                "UPDATE file_writes SET parked_folder = NULL WHERE rowid = (
                     SELECT rowid FROM file_writes WHERE parked_folder = ?1 ORDER BY queued, rowid LIMIT 1)",
                [key],
            )?;
        }
        let parked: bool =
            tx.query_row("SELECT EXISTS(SELECT 1 FROM file_writes WHERE parked_folder = ?1)", [key], |r| r.get(0))?;
        if parked {
            tx.execute(
                "UPDATE write_parked_folders SET recheck_at = ?2 WHERE folder_id = ?1",
                params![key, now + FOLDER_RECHECK_SECS],
            )?;
        } else {
            drop_folder_row(&tx, key)?;
        }
        tx.commit()?;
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
    conn.execute("DELETE FROM write_parked_folders WHERE folder_id = ?1", [folder])?;
    conn.execute(
        "DELETE FROM write_parked_roots WHERE root_id = ?1
         AND NOT EXISTS (SELECT 1 FROM write_parked_folders WHERE root_id = ?1)",
        [root],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
