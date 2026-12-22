//! The failure ledgers (see the docs below). The files a pass couldn't make its result of, for the state each file was
//! in (`file_failures`): the thumbnails' and the borders' passes write theirs; the import's rows are kept by triggers
//! on `analysis`, mirroring the failed analyses. And the folders the walks couldn't take
//! (`folder_failures`), which the scan's writer records and a complete walk sweeps (`ScanLease::mark_missing`).
//!
//! Each ledger is one inbox entry ([`LedgerKind`]), built when the inbox is read ([`Catalog::ledger_entries`]) from its
//! cheap state ([`Catalog::ledger_state`]: its newest and oldest rows, each one index seek), and its counts only while
//! the inbox is viewed. What the user saw of it is its acknowledgement (`ledger_ack`, by serial: [`LedgerAck`]): it is
//! shown while it has live rows and wasn't dismissed or has one since, and unread while never read or with a row since
//! the user last saw it. Uses `core` (the connection), `writers` (the ledger's writes) and the leaves `failure` and
//! `state`.
//!
//! A file's row describes the file as it failed: a change to the file (its size, time or turn) removes the thumbnails'
//! and the borders' rows (`file_failures_stale`), and so does a pass that makes the file's result after all
//! ([`Catalog::clear_failures`]); a file gone missing keeps them, hidden (`hidden`), so they come back with their serials.
//! A failure that holds writes nothing when it is recorded again ([`Catalog::record_failures`]): it keeps its serial, so
//! it is not news again.
//!
//! ## The failure ledgers
//!
//! The files a pass failed on are the `file_failures` table of `catalog.sqlite`, read and written by `pg_catalog::ledger`: one row per file and pass (thumbnails, borders, import),
//! holding the file as the pass read it (mtime, size, rotation), the error, whether the pass tries it again by itself
//! (`retry`), when it first failed, a serial (`meta.seq` when it was recorded) and whether it is hidden.
//!
//! - **Thumbnails and borders** write their own rows. A failure is recorded only while the catalog has the file as the pass
//!   read it. Recorded again unchanged, nothing is written and the serial stays: a file that fails at every pass is not news
//!   each time. A new error updates the row and keeps the serial. A file whose mtime, size or rotation changes leaves these
//!   ledgers (`file_failures_stale`), as does a file made since (the pass's flush, a thumbnail the window made on demand)
//!   and a replaced file (`pair.rs`). A deleted file's rows go with it.
//! - **The import's rows mirror its failed analyses**, kept by triggers on `analysis` (`analysis_import`,
//!   `analysis_import_rewritten`, `analysis_import_removed`), with the state of the bytes the analysis read.
//!   `analysis_import` fires its body only for a failure or for a file that has
//!   a row, so the common analysis, a success with nothing recorded, costs the import one index probe. A re-analysis that fails on the same bytes (an `IMPORT_VERSION` bump, the user's Retry) keeps
//!   the row and its serial; a changed file that fails again is a new row with a new serial (a dismissed entry comes back);
//!   a fixed file's row goes, and so does a deleted analysis's. An in-place update of the analysis by a write-back (the
//!   app rewrote the file: `file_rewritten`, `analysis_turned_back`) copies the new state into the row and keeps the
//!   serial. `file_failures_stale` doesn't touch the import's rows, and a Retry or a rotation that bumps `files.seq`
//!   doesn't either, so a thumbnail Retry never re-badges the import.
//! - **Missing is hidden, not removed.** A file gone missing keeps its rows of every pass, and the import's rows are also
//!   hidden while the file is pending (`hidden`, kept by `file_failures_hidden`, which fires only when `pending` or
//!   `missing` changes). They come back with their old serials, so an offline blip or a folder removed and added again is
//!   not news. The inbox reads the rest through the partial index `file_failures_live(pass, serial) WHERE hidden = 0`, and
//!   every read repeats that literal condition (`live_failures!()`), since SQLite uses a partial index only then. The inbox
//!   and the grid's failed filter agree by construction.
//! - What a failure is decides what follows (`pg_render::maker::MakeError`): a file that can't be read (`Unreadable`: an
//!   offline drive, a file in use or gone) is not recorded, only counted, and the pass tries it again; the job's
//!   `unreadable-files` state says how many, and clears after a complete pass with none. A file that doesn't decode
//!   (`Undecodable`) and a thumbnail that panicked are recorded without `retry`: the thumbnails' pass doesn't list them again
//!   until the file changes (its pending query leaves out a `retry = 0` row that matches the file as it is), or the user
//!   retries. A border search that failed or panicked is recorded the same way.
//! - **The thumbnails' pass** buffers its failures and writes them through its own connection in batches, or at least every
//!   2 s (`LEDGER_EVERY`), whatever ends the pass. A write that fails doesn't fail the pass (its files are tried again) and
//!   posts `ledger-not-written` (`LedgerOutcome::Failed`) until one works (`Written`; an empty pass is `Untouched` and clears
//!   nothing). This state is the thumbnails' only: their ledger is in the catalog and their results in the cache, two
//!   databases.
//! - **The borders' rows are written in the borders transaction** (`Tx::ledger_writer`, beside `Tx::borders_writer`): a
//!   batch stores its results and its ledger rows or neither, so a failure leaves the files due and is the round's
//!   failure (`round-failed`), not `ledger-not-written`.
//! - **The window's on-demand thumbnails** (`app/src/images.rs`): a thumbnail that doesn't decode is recorded through the
//!   inbox's writer (each file once while it is among the last 256), before the fallback to a smaller kept thumbnail, and
//!   logged once. An original that can't be read, a file being rewritten and a file the catalog doesn't have are not
//!   recorded. A thumbnail the window makes takes its file out of the ledger, through the writer too, only while the ledger
//!   has rows.
//!
//! ### An entry's state: shown, new, unread
//!
//! Each ledger is one entry of the inbox (`EntryId::Ledger { kind, seen }`, where `kind` is a `LedgerKind`: a pass's
//! files, or `scan-folders`). `ledger_ack` holds the user's marks by serial: `seen_to` (the newest serial listed when they
//! last read or dismissed it), `dismissed_to` (the newest serial listed when they dismissed it, or none) and `read`.
//! `Catalog::ledger_state` reads the ledger's newest and oldest live rows, one index seek each, and applies the rules:
//!
//! - **shown** iff it has live rows and (`dismissed_to` is none, or a row has `serial > dismissed_to`);
//! - **new** iff a row has `serial > seen_to`;
//! - **unread** iff shown and (never read, or new).
//!
//! Marking it read moves only `seen_to`; dismissing it moves `dismissed_to` and `seen_to`; neither ever moves back. So
//! opening the inbox never hides an entry, and a dismissed entry comes back with its next row, saying how many came since
//! it was dismissed. The counts (`Catalog::ledger_counts`) are read only while the inbox is open.
//!
//! **`THUMBS_VERSION`** (`pg_model::versions`) is the thumbnailer's version, bumped by hand when a change of the decoder or the maker
//! could make a file that failed work. The catalog keeps the version it last ran under (`meta.thumbs_version`): a new one
//! relists the thumbnails that won't be tried again (`retry = 0`) and empties the thumbnails' ledger. The cache keeps its
//! own mark, and a new one makes every height forget how far it was checked, so the next pass looks at every file once. A
//! new **`BORDERS_VERSION`** (`pg_analysis::borders`, its owner) empties the borders' ledger, as the pass redoes them all.
//!
//! **Retry** is `Catalog::retry_failures`. For the thumbnails and the borders the rows go, and the files are listed again
//! by the next pass, which the job is woken for. The import's rows mirror its analyses and are never deleted by a Retry:
//! the present files whose analysis failed are marked pending, the next import pass analyzes them again, and their rows
//! are hidden while they wait. Its entry also has "Show the failed files", which lists every file whose analysis failed
//! (the `failed` status, in every folder).

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, params};

use pg_model::ids::{FileId, RootId};
use pg_model::location::Location;
use pg_model::notice::{FilePass, LedgerCounts, LedgerKind, Notice};

use pg_model::inbox::InboxCounts as Counts;
use pg_model::ledger::{FailedFile, FailedFolder, FolderFailure};

use crate::core::Catalog;
use crate::error::{Error, Result};
use crate::transaction::{durable_transaction, write_transaction};
use crate::types::stored_location;
use crate::writers::{clear_failures_on, failures_held, record_failures_on};

pub(crate) mod failure;
use failure::relist_failures;
mod state;
pub use failure::{ERROR_BYTES, Failure};
pub use state::{LedgerAck, LedgerRow, LedgerState};

/// The import's Retry (`Catalog::retry_failures`): every present file whose analysis failed is pending again, in one
/// bulk statement whose failures are read from their partial index (`analysis_failed`). A file already pending is set
/// as it is; a missing one waits until it is back and rescanned.
pub(crate) const IMPORT_RETRY: &str =
    "UPDATE files SET pending = 1 WHERE missing = 0 AND id IN (SELECT file_id FROM analysis WHERE error IS NOT NULL)";

/// A ledger as the inbox shows it: one entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    /// The ledger the rows are in.
    pub kind: LedgerKind,
    /// The newest row's serial: what the user sees of the entry when it is listed ([`Catalog::mark_ledger_read`],
    /// [`Catalog::dismiss_ledger`]).
    pub newest: i64,
    /// When the oldest and the newest rows were first recorded (Unix seconds).
    pub created: i64,
    /// When the newest row was last changed (Unix seconds).
    pub updated: i64,
    /// Whether the rows have been read.
    pub read: bool,
    /// Read only while the inbox is viewed (`viewing`): `None` otherwise, and nothing renders a count then.
    pub counts: Option<Counts>,
    /// The acknowledgement's mark when it was listed: the rows past it are new. The window keeps the one it had when
    /// the inbox opened, so its list says what was new then, whatever marking it read does meanwhile.
    pub seen_to: i64,
}

impl Summary {
    /// The entry's notice: with its counts once some rows are new and some were seen (and the counts were read).
    pub fn notice(&self) -> Notice {
        let counts = self
            .counts
            .filter(|c| c.new > 0 && c.total > c.new)
            .map(|c| LedgerCounts { new: c.new, earlier: c.total - c.new });
        self.kind.notice(counts)
    }
}

impl Catalog {
    /// Record `failures` of `pass` (the thumbnails' or the borders'), found at `now`, in a write transaction of its own
    /// (a pass that stores its results in a transaction records them there instead: `Tx::ledger_writer`). Whether a row
    /// changed. The import's ledger is its analyses' (an error).
    pub fn record_failures(&self, pass: FilePass, failures: &[Failure], now: i64) -> Result<bool> {
        if failures.is_empty() {
            return Ok(false);
        }
        let tx = write_transaction(&self.conn)?;
        let changed = record_failures_on(&tx, pass, failures, now)?;
        tx.commit()?;
        Ok(changed)
    }

    /// How many Retries of the failed files have been made so far (`relist_failures`). A pass reads it when it starts, and
    /// records what it found with that count (`record_failures_since`).
    pub fn failure_retries(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT value FROM meta WHERE key = 'failure_retries'", [], |r| r.get(0))?)
    }

    /// `record_failures` for failures a pass found since `retries` was read ([`Catalog::failure_retries`]). A Retry since
    /// then says the files are tried again by the pass's next run, so these are not recorded (the answer is `false`): the
    /// count is checked in the same transaction as the write, so a late flush cannot undo a Retry.
    pub fn record_failures_since(&self, pass: FilePass, failures: &[Failure], now: i64, retries: i64) -> Result<bool> {
        if failures.is_empty() {
            return Ok(false);
        }
        let tx = write_transaction(&self.conn)?;
        let current: i64 = tx.query_row("SELECT value FROM meta WHERE key = 'failure_retries'", [], |r| r.get(0))?;
        if current != retries {
            return Ok(false);
        }
        let changed = record_failures_on(&tx, pass, failures, now)?;
        tx.commit()?;
        Ok(changed)
    }

    /// The files `pass`'s ledger holds: a pass reads them when it starts, to [`Catalog::clear_failures`] only those it
    /// then makes.
    pub fn recorded_failures(&self, pass: FilePass) -> Result<BTreeSet<FileId>> {
        let mut stmt = self.conn.prepare_cached("SELECT file_id FROM file_failures WHERE pass = ?1")?;
        let ids = stmt.query_map([pass.key()], |r| r.get::<_, i64>(0))?;
        Ok(ids.map(|id| id.map(FileId::new)).collect::<rusqlite::Result<_>>()?)
    }

    /// Whether `pass`'s ledger holds any file (dismissed, hidden or not).
    pub fn any_failures(&self, pass: FilePass) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT EXISTS(SELECT 1 FROM file_failures WHERE pass = ?1)", [pass.key()], |r| r.get(0))?)
    }

    /// The results of `files` were made by `pass` (the thumbnails' or the borders'): their failures are gone. Nothing is
    /// written when the ledger holds none of them (it is looked at first, so a clear of what isn't there doesn't take
    /// the write lock). A failure recorded between that check and the transaction is newer than these results, so it
    /// stays. Whether a row went.
    pub fn clear_failures(&self, pass: FilePass, files: &[FileId]) -> Result<bool> {
        if !failures_held(&self.conn, pass, files)? {
            return Ok(false);
        }
        let tx = write_transaction(&self.conn)?;
        let gone = clear_failures_on(&tx, pass, files)?;
        tx.commit()?;
        Ok(gone)
    }

    /// Try every failed file of `pass` again: the user's Retry. For the thumbnails and the borders, the pass's next run
    /// lists them (their `seq` moves on), and the rows go, so what still fails is recorded anew. The import's rows mirror
    /// its analyses, so they are not deleted: the present files whose analysis failed are marked pending, in one statement
    /// (`IMPORT_RETRY`), and the next import pass analyzes them again. While they are pending the ledger's trigger hides
    /// their rows (`file_failures_hidden`); a file that fails again is listed again, and one that is made leaves it.
    pub fn retry_failures(&self, pass: FilePass) -> Result<()> {
        let tx = durable_transaction(&self.conn)?;
        if pass == FilePass::Import {
            tx.execute_batch(IMPORT_RETRY)?;
            tx.commit()?;
            return Ok(());
        }
        relist_failures(&tx, pass.key(), |tx| Ok(tx.execute(failures_relisted!(""), [pass.key()])?))?;
        tx.commit()?;
        Ok(())
    }

    /// What the user saw of `kind`'s entry (the default, nothing seen, when never acknowledged).
    pub fn ledger_ack(&self, kind: LedgerKind) -> Result<LedgerAck> {
        ack_on(&self.conn, kind)
    }

    /// `kind`'s cheap state as `ack` acknowledges it: from its newest and oldest live rows, each one seek of the
    /// ledger's serial index (`file_failures_live`, `folder_failures_serial`), whatever the ledger holds.
    pub fn ledger_state(&self, kind: LedgerKind, ack: &LedgerAck) -> Result<LedgerState> {
        state_on(&self.conn, kind, ack)
    }

    /// `kind`'s counts as `ack` acknowledges it: a count over its live rows, for the inbox while it is viewed.
    pub fn ledger_counts(&self, kind: LedgerKind, ack: &LedgerAck) -> Result<Counts> {
        counts_on(&self.conn, kind, ack)
    }

    /// The ledgers' entries the inbox shows ([`LedgerState::shown`]), in one snapshot; with their counts when
    /// `viewing`.
    pub fn ledger_entries(&self, viewing: bool) -> Result<Vec<Summary>> {
        let snapshot = self.conn.unchecked_transaction()?;
        let entries = ledger_entries_on(&snapshot, viewing)?;
        snapshot.commit()?;
        Ok(entries)
    }

    /// The failed files of `pass`'s entry, newest first, at most `limit`: the live rows (of files present, and for the
    /// import not pending, as the grid's failed filter has them).
    pub fn failed_files(&self, pass: FilePass, limit: usize) -> Result<Vec<FailedFile>> {
        self.failed_files_since(pass, limit, None)
    }

    /// [`Catalog::failed_files`], new past `seen_to` (a [`Summary::seen_to`] the window kept) or, with `None`, past
    /// the acknowledgement as it is now.
    pub fn failed_files_since(&self, pass: FilePass, limit: usize, seen_to: Option<i64>) -> Result<Vec<FailedFile>> {
        let conn = &self.conn;
        let seen_to = match seen_to {
            Some(seen_to) => seen_to,
            None => ack_on(conn, LedgerKind::File(pass))?.seen_to,
        };
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut stmt = conn.prepare_cached(concat!(
            "SELECT f.id, v.serial, fo.path, k.name, l.error, l.retry, l.first_seen, l.serial > ?1
             FROM file_failures l JOIN files f ON f.id = l.file_id JOIN links k ON k.id = ",
            file_link!("f"),
            " JOIN folders fo ON fo.id = k.folder_id JOIN volumes v ON v.id = fo.volume
             WHERE l.pass = ?3 AND l.",
            live_failures!(),
            " ORDER BY l.serial DESC, l.id DESC LIMIT ?2"
        ))?;
        let rows = stmt
            .query_map(params![seen_to, limit, pass.key()], |r| {
                Ok((r.get(0)?, (r.get(1)?, r.get(2)?), r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?))
            })?
            .collect::<rusqlite::Result<Vec<FailedRow>>>()?;
        let rules = self.rules();
        let mut out = Vec::with_capacity(rows.len());
        for (id, (serial, folder), name, error, retry, first_seen, new) in rows {
            let location = stored_location(rules, serial, &folder)?.child(&pg_model::name::Name::from_raw(&name));
            out.push(FailedFile { file_id: FileId::new(id), location, error, retry, first_seen, new });
        }
        Ok(out)
    }

    /// The folders of the scans' ledger, grouped by the library folder that holds them (by its path, then theirs), at
    /// most `limit`: its expanded entry's detail.
    pub fn failed_folders(&self, limit: usize) -> Result<Vec<FailedFolder>> {
        self.failed_folders_since(limit, None)
    }

    /// [`Catalog::failed_folders`], new past `seen_to` (as [`Catalog::failed_files_since`]).
    pub fn failed_folders_since(&self, limit: usize, seen_to: Option<i64>) -> Result<Vec<FailedFolder>> {
        let conn = &self.conn;
        let seen_to = match seen_to {
            Some(seen_to) => seen_to,
            None => ack_on(conn, LedgerKind::ScanFolders)?.seen_to,
        };
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows: Vec<FolderRow> = conn
            .prepare_cached(
                "SELECT l.root, rv.serial, rf.path, lv.serial, lf.path, l.reason, l.error, l.first_seen, l.serial > ?1
                 FROM folder_failures l JOIN roots r ON r.id = l.root
                   JOIN folders rf ON rf.id = r.folder_id JOIN volumes rv ON rv.id = rf.volume
                   JOIN folders lf ON lf.id = l.folder_id JOIN volumes lv ON lv.id = lf.volume
                 ORDER BY rf.volume, rf.path, lf.path LIMIT ?2",
            )?
            .query_map(params![seen_to, limit], |r| {
                Ok((
                    r.get(0)?,
                    (r.get(1)?, r.get(2)?),
                    (r.get(3)?, r.get(4)?),
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let rules = self.rules();
        let parse = |(serial, bytes): &(i64, Vec<u8>)| -> Result<Location> { stored_location(rules, *serial, bytes) };
        let mut out = Vec::with_capacity(rows.len());
        for (root, root_location, location, reason, error, first_seen, new) in rows {
            let failure = FolderFailure::from_key(&reason)
                .ok_or_else(|| Error::Invalid(format!("a failed folder's reason {reason:?}")))?;
            out.push(FailedFolder {
                root: RootId::new(root),
                root_location: parse(&root_location)?,
                location: parse(&location)?,
                failure,
                error,
                first_seen,
                new,
            });
        }
        Ok(out)
    }

    /// The user read `kind`'s entry as it was listed up to `seen` (its [`Summary::newest`]): later rows stay new. A
    /// mark older than the one kept moves nothing back. Whether the acknowledgement changed.
    pub fn mark_ledger_read(&self, kind: LedgerKind, seen: i64, now: i64) -> Result<bool> {
        mark_ledger_read_on(&self.conn, kind, seen, now)
    }

    /// The user dismissed `kind`'s entry as it was listed up to `seen`: it comes back with the next row after it, and
    /// says how many came since. Whether the acknowledgement changed.
    pub fn dismiss_ledger(&self, kind: LedgerKind, seen: i64, now: i64) -> Result<bool> {
        dismiss_ledger_on(&self.conn, kind, seen, now)
    }
}

/// A failed file as [`Catalog::failed_files`] reads it: id, its folder's volume serial and place, name, error, retry, first
/// seen, new.
type FailedRow = (i64, (i64, Vec<u8>), Vec<u8>, String, bool, i64, bool);

/// A failed folder as [`Catalog::failed_folders`] reads it: root, the root's volume serial and place, the folder's volume
/// serial and place, reason, error, first seen, new.
type FolderRow = (i64, (i64, Vec<u8>), (i64, Vec<u8>), String, String, i64, bool);

/// [`Catalog::ledger_ack`] on `conn`.
pub(crate) fn ack_on(conn: &Connection, kind: LedgerKind) -> Result<LedgerAck> {
    Ok(conn
        .prepare_cached("SELECT seen_to, dismissed_to, read IS NOT NULL FROM ledger_ack WHERE kind = ?1")?
        .query_row([kind.key()], |r| Ok(LedgerAck { seen_to: r.get(0)?, dismissed_to: r.get(1)?, read: r.get(2)? }))
        .optional()?
        .unwrap_or_default())
}

/// The newest (`DESC`) and oldest (`ASC`) live rows of a file pass's ledger: one seek each on `file_failures_live`.
macro_rules! file_ledger_end {
    ($order:literal) => {
        concat!(
            "SELECT serial, first_seen FROM file_failures WHERE pass = ?1 AND ",
            live_failures!(),
            " ORDER BY serial ",
            $order,
            ", id ",
            $order,
            " LIMIT 1"
        )
    };
}

/// The newest and oldest rows of the scans' ledger: one seek each on `folder_failures_serial`.
macro_rules! folder_ledger_end {
    ($order:literal) => {
        concat!("SELECT serial, first_seen FROM folder_failures ORDER BY serial ", $order, ", id ", $order, " LIMIT 1")
    };
}

pub(crate) const FILE_LEDGER_NEWEST: &str = file_ledger_end!("DESC");
const FILE_LEDGER_OLDEST: &str = file_ledger_end!("ASC");
const FOLDER_LEDGER_NEWEST: &str = folder_ledger_end!("DESC");
const FOLDER_LEDGER_OLDEST: &str = folder_ledger_end!("ASC");

/// A count of a file pass's live rows (`?1` the pass) on its index, with `$and` more of its condition.
macro_rules! file_ledger_count {
    ($and:literal) => {
        concat!("(SELECT count(*) FROM file_failures WHERE pass = ?1 AND ", live_failures!(), $and, ")")
    };
}

/// A file pass's counts over its live rows (`?1` the pass, `?2` seen to, `?3` dismissed to, or NULL). Each is a count
/// of its own on the index: the total reads every live row, but the new and the since-dismissed are ranges of serials
/// above a mark, seeks, so a ledger seen to its end reads nothing more (one pass with filters tested every row).
pub(crate) const FILE_LEDGER_COUNTS: &str = concat!(
    "SELECT ",
    file_ledger_count!(""),
    ", ",
    file_ledger_count!(" AND serial > ?2"),
    ", ",
    file_ledger_count!(" AND ?3 IS NOT NULL AND serial > ?3")
);

/// The scans' ledger's counts (`?2` seen to, `?3` dismissed to, or NULL; `?1` unused), as [`FILE_LEDGER_COUNTS`]'s.
const FOLDER_LEDGER_COUNTS: &str = "SELECT (SELECT count(*) FROM folder_failures),
     (SELECT count(*) FROM folder_failures WHERE serial > ?2),
     (SELECT count(*) FROM folder_failures WHERE ?3 IS NOT NULL AND serial > ?3)";

/// The end row `sql` reads of `kind`'s ledger (`?1` its pass, for a file pass's).
fn ledger_end(conn: &Connection, kind: LedgerKind, sql: &str) -> Result<Option<LedgerRow>> {
    let row = |r: &rusqlite::Row<'_>| Ok(LedgerRow { serial: r.get(0)?, first_seen: r.get(1)? });
    let mut stmt = conn.prepare_cached(sql)?;
    Ok(match kind {
        LedgerKind::File(pass) => stmt.query_row([pass.key()], row),
        LedgerKind::ScanFolders => stmt.query_row([], row),
    }
    .optional()?)
}

/// [`Catalog::ledger_state`] on `conn`.
pub(crate) fn state_on(conn: &Connection, kind: LedgerKind, ack: &LedgerAck) -> Result<LedgerState> {
    let (newest, oldest) = match kind {
        LedgerKind::File(_) => (FILE_LEDGER_NEWEST, FILE_LEDGER_OLDEST),
        LedgerKind::ScanFolders => (FOLDER_LEDGER_NEWEST, FOLDER_LEDGER_OLDEST),
    };
    let newest = ledger_end(conn, kind, newest)?;
    // The oldest only matters for an entry that has rows.
    let oldest = if newest.is_some() { ledger_end(conn, kind, oldest)? } else { None };
    Ok(LedgerState::of(newest, oldest, ack))
}

/// [`Catalog::ledger_counts`] on `conn`.
pub(crate) fn counts_on(conn: &Connection, kind: LedgerKind, ack: &LedgerAck) -> Result<Counts> {
    let (sql, code) = match kind {
        LedgerKind::File(pass) => (FILE_LEDGER_COUNTS, pass.key()),
        LedgerKind::ScanFolders => (FOLDER_LEDGER_COUNTS, kind.key()),
    };
    // Each count is read as a `u64`: a negative `COUNT(*)` is an error, not a 0.
    let (total, new, since_dismissed): (u64, u64, u64) = conn
        .prepare_cached(sql)?
        .query_row(params![code, ack.seen_to, ack.dismissed_to], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(Counts { total, new, since_dismissed })
}

/// [`Catalog::ledger_entries`] on `conn`, which the caller holds a snapshot on.
pub(crate) fn ledger_entries_on(conn: &Connection, viewing: bool) -> Result<Vec<Summary>> {
    let mut out = Vec::new();
    for kind in LedgerKind::ALL {
        let ack = ack_on(conn, kind)?;
        let state = state_on(conn, kind, &ack)?;
        let (true, Some(newest), Some(oldest)) = (state.shown, state.newest, state.oldest) else { continue };
        let counts = if viewing { Some(counts_on(conn, kind, &ack)?) } else { None };
        out.push(Summary {
            kind,
            newest: newest.serial,
            created: oldest.first_seen,
            updated: newest.first_seen,
            read: !state.unread,
            counts,
            seen_to: ack.seen_to,
        });
    }
    Ok(out)
}

/// [`Catalog::mark_ledger_read`] on `conn`: `seen_to` only moves on, and `read` is the first time it was read.
pub(crate) fn mark_ledger_read_on(conn: &Connection, kind: LedgerKind, seen: i64, now: i64) -> Result<bool> {
    let changed = conn
        .prepare_cached(
            "INSERT INTO ledger_ack(kind, seen_to, read) VALUES (?1, ?2, ?3)
             ON CONFLICT(kind) DO UPDATE SET seen_to = max(seen_to, excluded.seen_to), read = coalesce(read, excluded.read)
             WHERE excluded.seen_to > seen_to OR read IS NULL",
        )?
        .execute(params![kind.key(), seen, now])?;
    Ok(changed > 0)
}

/// [`Catalog::dismiss_ledger`] on `conn`: `dismissed_to` and `seen_to` only move on.
pub(crate) fn dismiss_ledger_on(conn: &Connection, kind: LedgerKind, seen: i64, now: i64) -> Result<bool> {
    let changed = conn
        .prepare_cached(
            "INSERT INTO ledger_ack(kind, seen_to, read, dismissed_to) VALUES (?1, ?2, ?3, ?2)
             ON CONFLICT(kind) DO UPDATE SET seen_to = max(seen_to, excluded.seen_to),
                 read = coalesce(read, excluded.read),
                 dismissed_to = max(coalesce(dismissed_to, excluded.dismissed_to), excluded.dismissed_to)
             WHERE excluded.seen_to > seen_to OR read IS NULL OR dismissed_to IS NULL
                 OR excluded.dismissed_to > dismissed_to",
        )?
        .execute(params![kind.key(), seen, now])?;
    Ok(changed > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browse::fixtures::{spelled, under_both_rules};
    use crate::fixture::{self, File, Plan, assert_bounded, assert_temps, raw, steps_of};
    use crate::queue;
    use crate::role::Role;
    use crate::test_support::versions;
    use pg_model::ids::FolderId;
    use pg_model::rules::PathRules;
    use pg_model::turns::Turns;

    const THUMBS: LedgerKind = LedgerKind::File(FilePass::Thumbs);
    const IMPORT: LedgerKind = LedgerKind::File(FilePass::Import);

    /// A catalog at `path` with files 1 to `n` (size 10, mtime 100) in one folder, none analyzed.
    fn catalog_at(path: &std::path::Path, rules: PathRules, n: i64) -> Catalog {
        let c = Catalog::prepare(path, versions(), rules).unwrap();
        let folder = spelled(rules, r"D:\p");
        fixture::state::add_scan(&c, 1, &folder).unwrap();
        fixture::state::add_folder(&c, 1, &folder).unwrap();
        let files: Vec<File> =
            (1..=n).map(|i| File::new(FileId::new(i), FolderId::new(1), format!("{i}.jpg").leak(), 10, 100)).collect();
        fixture::insert(&c, &files).unwrap();
        c
    }

    fn catalog_of(rules: PathRules, n: i64) -> Catalog {
        catalog_at(std::path::Path::new(":memory:"), rules, n)
    }

    fn catalog(rules: PathRules) -> Catalog {
        catalog_of(rules, 4)
    }

    /// The failure of file `id` as the fixture made it (size 10, mtime 100).
    fn failure(id: i64, error: &str) -> Failure {
        Failure {
            file_id: FileId::new(id),
            mtime: 100,
            size: 10,
            turns: Turns::NONE,
            error: error.into(),
            retry: false,
        }
    }

    /// The rows of `pass`'s ledger: file and serial.
    fn serials(c: &Catalog, pass: &str) -> Vec<(i64, i64)> {
        raw::rows_of(c, "SELECT file_id, serial FROM file_failures WHERE pass = ?1 ORDER BY file_id", [pass], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
    }

    /// The import storing an analysis of file `id` made from the bytes it read (`size`, `mtime`), failed with `error`
    /// or not: `INSERT OR REPLACE` at this build's import version, as the import writes it.
    fn analysis(c: &Catalog, id: i64, size: i64, mtime: i64, error: Option<&str>) {
        let changed = c
            .conn
            .execute(
                "INSERT OR REPLACE INTO analysis(file_id, version, size, mtime, rotation, kind, analyzed, error, content_gen)
                 VALUES (?1, ?2, ?3, ?4, 0, 0, 5, ?5, (SELECT content_gen FROM files WHERE id = ?1))",
                params![id, versions().import, size, mtime, error],
            )
            .unwrap();
        assert_eq!(changed, 1, "an analysis is one row");
        crate::writers::touch_analysis(&c.conn, id).unwrap();
    }

    fn state(c: &Catalog, kind: LedgerKind) -> LedgerState {
        c.ledger_state(kind, &c.ledger_ack(kind).unwrap()).unwrap()
    }

    fn counts(c: &Catalog, kind: LedgerKind) -> Counts {
        c.ledger_counts(kind, &c.ledger_ack(kind).unwrap()).unwrap()
    }

    fn newest(c: &Catalog, kind: LedgerKind) -> i64 {
        state(c, kind).newest.unwrap().serial
    }

    // A failure is recorded once per file, for the file as it was read: one recorded again keeps its serial and writes
    // nothing (another connection sees no change), one of a file changed since is not recorded, and a change to the
    // file removes its row; a file gone missing keeps it, hidden, and a deleted one takes it.
    #[test]
    fn a_failure_is_one_row_for_the_file_as_it_failed() {
        let dir = pg_testkit::run_folder("scratch_catalog", "ledger-one-row").unwrap();
        let path = dir.join("catalog.sqlite");
        let rules = pg_platform::native::PATH_RULES;
        let c = catalog_at(&path, rules, 4);
        let other = Catalog::open(&path, rules, Role::Keeper).unwrap();

        assert!(c.record_failures(FilePass::Thumbs, &[failure(1, "a"), failure(2, "b")], 10).unwrap());
        let first = serials(&c, "thumbs");
        assert_eq!(first.len(), 2);
        let version = other.data_version().unwrap();
        assert!(!c.record_failures(FilePass::Thumbs, &[failure(1, "a"), failure(2, "b")], 20).unwrap());
        assert_eq!(serials(&c, "thumbs"), first);
        assert_eq!(other.data_version().unwrap(), version, "an unchanged failure writes nothing");
        // A new error is kept, the serial too.
        assert!(c.record_failures(FilePass::Thumbs, &[failure(1, "a again")], 30).unwrap());
        assert_eq!(serials(&c, "thumbs"), first);
        assert_ne!(other.data_version().unwrap(), version);
        // Read at another state: not recorded.
        assert!(!c.record_failures(FilePass::Thumbs, &[Failure { mtime: 99, ..failure(3, "c") }], 30).unwrap());
        // The file changes: its rows go; the other file's stay.
        assert!(c.record_failures(FilePass::Borders, &[failure(2, "b")], 30).unwrap());
        raw::set_size(&c, FileId::new(2), 11);
        assert_eq!(serials(&c, "thumbs").iter().map(|s| s.0).collect::<Vec<_>>(), [1]);
        assert!(serials(&c, "borders").is_empty());
        assert_eq!(c.recorded_failures(FilePass::Thumbs).unwrap(), BTreeSet::from([FileId::new(1)]));
        assert!(c.clear_failures(FilePass::Thumbs, &[FileId::new(1), FileId::new(3)]).unwrap());
        assert!(!c.clear_failures(FilePass::Thumbs, &[FileId::new(1)]).unwrap(), "nothing held");
        // A missing file is not recorded; one gone missing after keeps its row, hidden; a deleted one takes its rows.
        raw::set_missing(&c, FileId::new(4));
        assert!(!c.record_failures(FilePass::Thumbs, &[failure(4, "d")], 40).unwrap());
        assert!(c.record_failures(FilePass::Thumbs, &[failure(3, "c")], 40).unwrap());
        raw::set_missing(&c, FileId::new(3));
        assert_eq!(serials(&c, "thumbs").len(), 1);
        assert!(!state(&c, THUMBS).live);
        c.conn.execute_batch("DELETE FROM files WHERE id = 3").unwrap();
        assert!(serials(&c, "thumbs").is_empty());
        // The import's ledger is its analyses'.
        assert!(c.record_failures(FilePass::Import, &[failure(1, "x")], 50).is_err());
        assert!(c.clear_failures(FilePass::Import, &[FileId::new(1)]).is_ok(), "nothing held: no write to refuse");
        drop((c, other));
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    // A pass's ledger is one entry: unread until read up to its newest failure, gone once dismissed, and back, unread,
    // with the next new failure, which it counts apart from the earlier ones (while the inbox is viewed).
    fn a_ledger_is_one_entry_new_again_with_a_new_failure(rules: PathRules) {
        let c = catalog(rules);
        assert!(c.ledger_entries(true).unwrap().is_empty());
        assert!(c.record_failures(FilePass::Thumbs, &[failure(1, "a"), failure(2, "b")], 10).unwrap());
        let [entry] = c.ledger_entries(true).unwrap()[..] else { panic!("one entry") };
        let two_new = Counts { total: 2, new: 2, since_dismissed: 0 };
        assert_eq!((entry.kind, entry.counts, entry.read), (THUMBS, Some(two_new), false));
        assert_eq!(entry.notice(), Notice::ThumbsFailed { counts: None });
        assert_eq!(c.ledger_entries(false).unwrap()[0].counts, None, "no count unless viewed");
        // Read as listed: a later failure is new.
        assert!(c.mark_ledger_read(THUMBS, entry.newest, 11).unwrap());
        assert!(!c.mark_ledger_read(THUMBS, entry.newest, 11).unwrap(), "read already");
        assert!(c.ledger_entries(false).unwrap()[0].read);
        assert!(c.dismiss_ledger(THUMBS, entry.newest, 12).unwrap());
        assert!(c.ledger_entries(false).unwrap().is_empty());
        // The same failures again: still dismissed.
        assert!(!c.record_failures(FilePass::Thumbs, &[failure(1, "a"), failure(2, "b")], 13).unwrap());
        assert!(c.ledger_entries(false).unwrap().is_empty());
        assert!(c.record_failures(FilePass::Thumbs, &[failure(3, "c")], 14).unwrap());
        let [again] = c.ledger_entries(true).unwrap()[..] else { panic!("one entry") };
        assert_eq!((again.counts, again.read), (Some(Counts { total: 3, new: 1, since_dismissed: 1 }), false));
        assert_eq!(again.notice(), Notice::ThumbsFailed { counts: Some(LedgerCounts { new: 1, earlier: 2 }) });
        // A stale mark moves nothing back.
        assert!(!c.mark_ledger_read(THUMBS, entry.newest, 15).unwrap());
        assert_eq!(counts(&c, THUMBS).new, 1);
        let listed = c.failed_files(FilePass::Thumbs, 10).unwrap();
        assert_eq!(
            listed.iter().map(|f| (f.file_id.get(), f.new)).collect::<Vec<_>>(),
            [(3, true), (2, false), (1, false)]
        );
        assert_eq!(listed[0].location.parts().last().unwrap().display(), "3.jpg");
        // Read against the mark the entry was listed with: once it is read, what was new then still is.
        assert!(c.mark_ledger_read(THUMBS, again.newest, 16).unwrap());
        assert!(c.failed_files(FilePass::Thumbs, 10).unwrap().iter().all(|f| !f.new));
        let since = c.failed_files_since(FilePass::Thumbs, 10, Some(again.seen_to)).unwrap();
        assert_eq!(since.iter().filter(|f| f.new).map(|f| f.file_id.get()).collect::<Vec<_>>(), [3]);
        // A retry lists the files again for the pass and empties the ledger.
        let before = raw::file_seq(&c, FileId::new(1));
        c.retry_failures(FilePass::Thumbs).unwrap();
        assert!(raw::file_seq(&c, FileId::new(1)) > before && c.ledger_entries(false).unwrap().is_empty());
    }

    under_both_rules!(
        a_ledger_is_one_entry_new_again_with_a_new_failure,
        a_ledger_is_one_entry_new_again_with_a_new_failure_windows,
        a_ledger_is_one_entry_new_again_with_a_new_failure_posix
    );

    // A dismissal is the serial it was made at: reading the entry once it is back never hides it again, and it says how
    // many came since.
    #[test]
    fn a_dismissed_entry_that_comes_back_stays_when_read() {
        let c = catalog(PathRules::Posix);
        assert!(c.record_failures(FilePass::Thumbs, &[failure(1, "a")], 10).unwrap());
        assert!(c.dismiss_ledger(THUMBS, newest(&c, THUMBS), 11).unwrap());
        assert!(!state(&c, THUMBS).shown);
        assert!(c.record_failures(FilePass::Thumbs, &[failure(2, "b")], 12).unwrap());
        let back = state(&c, THUMBS);
        assert!(back.shown && back.unread && back.since_dismissed, "{back:?}");
        // Opened: read up to what was listed. It stays listed, read.
        assert!(c.mark_ledger_read(THUMBS, back.newest.unwrap().serial, 13).unwrap());
        let read = state(&c, THUMBS);
        assert!(read.shown && !read.unread && read.since_dismissed, "{read:?}");
        assert_eq!(counts(&c, THUMBS), Counts { total: 2, new: 0, since_dismissed: 1 });
        let [entry] = c.ledger_entries(false).unwrap()[..] else { panic!("still listed") };
        assert!(entry.read);
    }

    // The import's ledger mirrors its failed analyses, by the bytes each read: a re-analysis that fails the same keeps
    // its serial, a changed file that fails again is new, and a fixed or deleted analysis takes its row.
    fn the_imports_ledger_mirrors_its_failed_analyses(rules: PathRules) {
        let c = catalog(rules);
        analysis(&c, 1, 10, 100, Some("it doesn't decode"));
        let [(1, serial)] = serials(&c, "import")[..] else { panic!("one row") };
        let [entry] = c.ledger_entries(false).unwrap()[..] else { panic!("one entry") };
        assert_eq!((entry.kind, entry.newest, entry.created), (IMPORT, serial, 5));
        assert_eq!(c.failed_files(FilePass::Import, 10).unwrap()[0].error, "it doesn't decode");
        // Again, from the same bytes (the user's Retry): the same serial, the new error.
        analysis(&c, 1, 10, 100, Some("still no"));
        assert_eq!(serials(&c, "import"), [(1, serial)]);
        assert_eq!(c.failed_files(FilePass::Import, 10).unwrap()[0].error, "still no");
        // The file changed and fails again: new.
        raw::set_size(&c, FileId::new(1), 11);
        analysis(&c, 1, 11, 100, Some("no"));
        let [(1, changed)] = serials(&c, "import")[..] else { panic!("one row") };
        assert!(changed > serial);
        // Fixed: gone. A deleted analysis takes its row too.
        analysis(&c, 1, 11, 100, None);
        assert!(serials(&c, "import").is_empty());
        analysis(&c, 2, 10, 100, Some("no"));
        assert_eq!(serials(&c, "import").len(), 1);
        c.conn.execute_batch("DELETE FROM analysis WHERE file_id = 2").unwrap();
        assert!(serials(&c, "import").is_empty());
        // Its Retry leaves the rows: it marks the files pending, and the rows are hidden while they wait.
        analysis(&c, 3, 10, 100, Some("no"));
        c.retry_failures(FilePass::Import).unwrap();
        assert_eq!(serials(&c, "import").len(), 1);
        assert!(!state(&c, IMPORT).live, "hidden while pending");
    }

    /// Whether file `id` is pending for the import.
    fn pending(c: &Catalog, id: i64) -> bool {
        c.conn.query_row("SELECT pending FROM files WHERE id = ?1", [id], |r| r.get(0)).unwrap()
    }

    // The import's Retry marks only the present files whose analysis failed: not one that was analysed, and not one that
    // is missing. The next import lists them; one that fails again is listed again in the ledger, one that is made leaves it.
    #[test]
    fn the_imports_retry_marks_only_present_failed_files_and_a_new_failure_is_listed_again() {
        let c = catalog(PathRules::Posix);
        // The import lists the roots' files: the fixture's folder is the root.
        assert!(c.add_root(&crate::test_support::p(PathRules::Posix, r"D:\p")).unwrap());
        analysis(&c, 1, 10, 100, Some("no"));
        analysis(&c, 2, 10, 100, None);
        analysis(&c, 3, 10, 100, Some("no"));
        analysis(&c, 4, 10, 100, Some("no"));
        raw::set_missing(&c, FileId::new(3));
        assert!((1..=4).all(|id| !pending(&c, id)), "every file is analysed as it is");
        c.retry_failures(FilePass::Import).unwrap();
        assert_eq!((1..=4).map(|id| pending(&c, id)).collect::<Vec<_>>(), [true, false, false, true]);
        let mut listed: Vec<i64> = c
            .pending_import(&crate::test_support::all_roots(&c))
            .unwrap()
            .items
            .iter()
            .map(|item| item.id.get())
            .collect();
        listed.sort_unstable();
        assert_eq!(listed, [1, 4], "the next import lists the present failed files");
        assert!(!state(&c, IMPORT).live, "their rows are hidden while they wait");
        // The import again: file 1 fails again and is listed again; file 4 is made and leaves the ledger.
        analysis(&c, 1, 10, 100, Some("still no"));
        analysis(&c, 4, 10, 100, None);
        assert!(!pending(&c, 1) && !pending(&c, 4));
        assert!(state(&c, IMPORT).live, "the file that failed again is listed");
        let failed: Vec<(i64, String)> =
            c.failed_files(FilePass::Import, 10).unwrap().into_iter().map(|f| (f.file_id.get(), f.error)).collect();
        assert!(failed.contains(&(1, "still no".to_string())), "{failed:?}");
        assert!(!failed.iter().any(|(id, _)| *id == 4), "{failed:?}");
    }

    under_both_rules!(
        the_imports_ledger_mirrors_its_failed_analyses,
        the_imports_ledger_mirrors_its_failed_analyses_windows,
        the_imports_ledger_mirrors_its_failed_analyses_posix
    );

    // A failed analysis that leaves its file pending (the analysis is of other bytes) is hidden as the pending file's row
    // is: the grid's failed filter hides it, so the inbox must not list it. The conflict path keeps it hidden, and an
    // analysis of the file's own bytes shows it.
    #[test]
    fn a_failed_analysis_that_leaves_its_file_pending_is_hidden() {
        let c = catalog(PathRules::Posix);
        analysis(&c, 1, 10, 100, None);
        raw::set_size(&c, FileId::new(1), 11);
        analysis(&c, 1, 10, 100, Some("no"));
        let hidden = |c: &Catalog| -> i64 {
            c.conn.query_row("SELECT hidden FROM file_failures WHERE pass = 'import'", [], |r| r.get(0)).unwrap()
        };
        assert_eq!(hidden(&c), 1);
        assert!(!state(&c, IMPORT).live, "hidden rows are not live");
        analysis(&c, 1, 10, 100, Some("still no"));
        assert_eq!(hidden(&c), 1, "the conflict keeps it hidden");
        analysis(&c, 1, 11, 100, Some("no"));
        assert_eq!(hidden(&c), 0, "analysed as the file is, it is not pending, so it is listed");
    }

    // A new IMPORT_VERSION makes the analyses it doesn't cover stale: every file they are of becomes pending, and its
    // import row is hidden with it (`set_import_version`'s recompute, through `file_failures_hidden`). A file with no
    // row has none to hide.
    #[test]
    fn a_new_import_version_hides_the_import_rows_of_the_files_it_makes_pending() {
        let c = catalog(PathRules::Posix);
        analysis(&c, 1, 10, 100, Some("no"));
        analysis(&c, 2, 10, 100, Some("no"));
        let hidden = |c: &Catalog| {
            raw::rows_of(
                c,
                "SELECT file_id, hidden FROM file_failures WHERE pass = 'import' ORDER BY file_id",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
        };
        assert_eq!(hidden(&c), [(1, 0), (2, 0)], "analysed as the files are: listed");
        assert_eq!(
            crate::lifecycle::set_import_version(&c.conn, versions().import + 1).unwrap(),
            crate::lifecycle::MarkChange::Raised
        );
        assert_eq!(hidden(&c), [(1, 1), (2, 1)], "pending now, so hidden");
    }

    // A turn written back into the file turns its analysis, and the import row follows the analysis's rotation through
    // `analysis_import_rewritten`, keeping its serial: the same failure, turned. A Retry of the same bytes at that
    // rotation is the same failure again.
    #[test]
    fn a_turn_written_back_moves_the_import_rows_rotation_and_keeps_its_serial() {
        let c = catalog(PathRules::Posix);
        analysis(&c, 1, 10, 100, Some("no"));
        assert!(c.mark_ledger_read(IMPORT, newest(&c, IMPORT), 1).unwrap());
        let seen = serials(&c, "import");
        let rotations = |c: &Catalog| {
            raw::rows_of(c, "SELECT rotation FROM file_failures WHERE pass = 'import'", [], |r| r.get::<_, i64>(0))
        };
        assert_eq!(rotations(&c), [0]);
        let job = queue::Job {
            file_id: FileId::new(1),
            write: pg_model::write::Write::Rotation(Turns::new(1)),
            temp: None,
            attempts: 0,
        };
        let rewrite = queue::Rewrite { before: None, after: (10, 100), metadata_only: None };
        // The file's content generation steps up by one for the rewrite, and the write returns the two.
        let generations = c
            .write_done(
                &job,
                queue::WriteEffect::TurnedBack {
                    rewrite,
                    turns: Turns::new(1),
                    exif: pg_model::orientation::Orientation::UPRIGHT,
                },
            )
            .unwrap();
        assert!(generations.as_ref().is_some_and(|g| g.after == g.before + 1), "one generation up: {generations:?}");
        // One turn back is rotation 3 (`analysis_turned_back`): the row takes it, and is the same failure.
        assert_eq!(rotations(&c), [3]);
        assert_eq!(serials(&c, "import"), seen, "the same failure, turned: not news");
        // The Retry, and the same bytes analysed again at that rotation: the row is kept.
        c.retry_failures(FilePass::Import).unwrap();
        let changed = c
            .conn
            .execute(
                "INSERT OR REPLACE INTO analysis(file_id, version, size, mtime, rotation, kind, analyzed, error, content_gen)
                 VALUES (1, ?1, 10, 100, 3, 0, 5, 'no', (SELECT content_gen FROM files WHERE id = 1))",
                (versions().import,),
            )
            .unwrap();
        assert_eq!(changed, 1, "the analysis is one row");
        crate::writers::touch_analysis(&c.conn, 1).unwrap();
        assert_eq!(rotations(&c), [3]);
        assert_eq!(serials(&c, "import"), seen, "a retry of the same bytes is the same failure");
    }

    // `file_failures_hidden` fires only when `pending` or `missing` changes (its WHEN): an update that changes neither
    // leaves the row's `hidden` alone, and a change to either sets it from the file as it is now.
    #[test]
    fn the_hidden_trigger_fires_only_when_pending_or_missing_changes() {
        let c = catalog(PathRules::Posix);
        analysis(&c, 1, 10, 100, Some("no"));
        let hidden = |c: &Catalog| -> i64 {
            c.conn.query_row("SELECT hidden FROM file_failures WHERE file_id = 1", [], |r| r.get(0)).unwrap()
        };
        assert_eq!(hidden(&c), 0);
        c.conn.execute_batch("UPDATE file_failures SET hidden = 7 WHERE file_id = 1").unwrap();
        c.conn.execute_batch("UPDATE files SET pending = pending WHERE id = 1").unwrap();
        assert_eq!(hidden(&c), 7, "neither pending nor missing changed: the row is not rewritten");
        c.conn.execute_batch("UPDATE files SET pending = 1 - pending WHERE id = 1").unwrap();
        assert_eq!(hidden(&c), 1, "pending now: hidden");
        c.conn.execute_batch("UPDATE files SET pending = 0 WHERE id = 1").unwrap();
        assert_eq!(hidden(&c), 0, "not pending: listed");
        c.conn.execute_batch("UPDATE links SET missing = 1 WHERE file_id = 1").unwrap();
        assert_eq!(hidden(&c), 1, "missing: hidden");
    }

    // A new IMPORT_VERSION fires `file_failures_hidden` only where a file's pending changes: a row whose file was already
    // pending keeps its `hidden`, here set to a value the trigger would not write.
    #[test]
    fn set_import_version_fires_the_hidden_trigger_only_where_pending_changes() {
        let c = catalog(PathRules::Posix);
        analysis(&c, 1, 10, 100, Some("no"));
        analysis(&c, 2, 10, 100, Some("no"));
        raw::set_size(&c, FileId::new(2), 11);
        c.conn.execute_batch("UPDATE file_failures SET hidden = 7 WHERE file_id = 2").unwrap();
        assert_eq!(
            crate::lifecycle::set_import_version(&c.conn, versions().import + 1).unwrap(),
            crate::lifecycle::MarkChange::Raised
        );
        let hidden = raw::rows_of(
            &c,
            "SELECT file_id, hidden FROM file_failures WHERE pass = 'import' ORDER BY file_id",
            [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        );
        assert_eq!(hidden, [(1, 1), (2, 7)]);
    }

    // The import's rows are hidden while their file is missing or pending, and come back with their serials, so none
    // is news again: missing and back, a new IMPORT_VERSION failing the same bytes again, a thumbnail Retry, and a
    // metadata-only write-back (and a Retry after it).
    #[test]
    fn the_imports_rows_come_back_with_their_serials() {
        let c = catalog(PathRules::Posix);
        analysis(&c, 1, 10, 100, Some("no"));
        assert!(c.mark_ledger_read(IMPORT, newest(&c, IMPORT), 1).unwrap());
        let seen = serials(&c, "import");
        let quiet = |c: &Catalog, what: &str| {
            let s = state(c, IMPORT);
            assert!(s.shown && !s.new && !s.unread, "{what}: {s:?}");
            assert_eq!(serials(c, "import"), seen, "{what}");
        };
        // Missing, then back.
        raw::set_missing(&c, FileId::new(1));
        assert!(!state(&c, IMPORT).live);
        assert!(c.failed_files(FilePass::Import, 10).unwrap().is_empty());
        c.conn.execute_batch("UPDATE links SET missing = 0 WHERE file_id = 1").unwrap();
        quiet(&c, "back from missing");
        // A new IMPORT_VERSION: pending, so not listed; failing again on the same bytes, listed as it was.
        raw::older_import_version(&c);
        raw::start_import_version(&c);
        assert!(!state(&c, IMPORT).live, "a pending file is not listed");
        assert!(c.failed_files(FilePass::Import, 10).unwrap().is_empty());
        analysis(&c, 1, 10, 100, Some("no"));
        quiet(&c, "a new import version");
        // A thumbnail Retry moves `files.seq`, which the import's ledger doesn't read.
        assert!(c.record_failures(FilePass::Thumbs, &[failure(1, "t")], 2).unwrap());
        c.retry_failures(FilePass::Thumbs).unwrap();
        quiet(&c, "a thumbnail retry");
        // A metadata-only write-back: the analysis follows the file, and so does its row; a Retry failing the same
        // bytes again is the same failure.
        let rating = pg_model::rating::Rating::new(3).unwrap();
        let write = pg_model::write::Write::Rating(Some(rating));
        let job = queue::Job { file_id: FileId::new(1), write, temp: None, attempts: 0 };
        let rewrite = queue::Rewrite {
            before: Some((10, 100)),
            after: (12, 102),
            metadata_only: Some(pg_model::analysis::FileHash([0; 32])),
        };
        // The file's content generation steps up by one for the rewrite, and the write returns the two.
        let generations = c.write_done(&job, queue::WriteEffect::FileRating { rewrite, rating: Some(rating) }).unwrap();
        assert!(generations.as_ref().is_some_and(|g| g.after == g.before + 1), "one generation up: {generations:?}");
        let moved = raw::rows_of(&c, "SELECT size, mtime FROM file_failures WHERE pass = 'import'", [], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        });
        assert_eq!(moved, [(12, 102)]);
        quiet(&c, "a metadata write-back");
        analysis(&c, 1, 12, 102, Some("no"));
        quiet(&c, "a retry after the write-back");
    }

    // 10 failures seen, then 5 of them fixed and 5 new ones: 5 new, 5 earlier.
    #[test]
    fn ten_seen_five_fixed_and_five_new_is_five_new() {
        let c = catalog_of(PathRules::Posix, 15);
        for id in 1..=10 {
            analysis(&c, id, 10, 100, Some("no"));
        }
        assert!(c.mark_ledger_read(IMPORT, newest(&c, IMPORT), 1).unwrap());
        for id in 1..=5 {
            analysis(&c, id, 10, 100, None);
        }
        for id in 11..=15 {
            analysis(&c, id, 10, 100, Some("no"));
        }
        assert_eq!(counts(&c, IMPORT), Counts { total: 10, new: 5, since_dismissed: 0 });
        let [entry] = c.ledger_entries(true).unwrap()[..] else { panic!("one entry") };
        assert_eq!(entry.notice(), Notice::ImportFailed { counts: Some(LedgerCounts { new: 5, earlier: 5 }) });
    }

    // A thumbnail row survives an offline blip with its serial, so it is not news when the drive comes back.
    #[test]
    fn a_thumbs_row_survives_an_offline_blip() {
        let c = catalog(PathRules::Posix);
        assert!(c.record_failures(FilePass::Thumbs, &[failure(1, "a")], 10).unwrap());
        let before = serials(&c, "thumbs");
        assert!(c.mark_ledger_read(THUMBS, newest(&c, THUMBS), 11).unwrap());
        raw::set_missing(&c, FileId::new(1));
        assert!(!state(&c, THUMBS).shown);
        c.conn.execute_batch("UPDATE links SET missing = 0 WHERE file_id = 1").unwrap();
        assert_eq!(serials(&c, "thumbs"), before);
        let back = state(&c, THUMBS);
        assert!(back.shown && !back.new && !back.unread, "{back:?}");
    }

    // A new thumbnailer tries the panicked files again (their seq moves on) and starts the ledger anew; a new borders
    // detector starts its ledger anew.
    #[test]
    fn a_new_version_starts_its_ledger_anew() {
        let c = catalog(PathRules::Posix);
        assert!(
            c.record_failures(
                FilePass::Thumbs,
                &[failure(1, "panicked"), Failure { retry: true, ..failure(2, "b") }],
                1
            )
            .unwrap()
        );
        assert!(c.record_failures(FilePass::Borders, &[failure(3, "c")], 1).unwrap());
        let (one, two) = (raw::file_seq(&c, FileId::new(1)), raw::file_seq(&c, FileId::new(2)));
        raw::start_thumbs_version(&c);
        assert_eq!(serials(&c, "thumbs").len(), 2, "the same version changes nothing");
        assert_eq!(raw::file_seq(&c, FileId::new(1)), one, "and lists nothing again");
        raw::older_thumbs_version(&c);
        raw::start_thumbs_version(&c);
        assert!(raw::file_seq(&c, FileId::new(1)) > one, "the panicked file is listed again");
        assert_eq!(raw::file_seq(&c, FileId::new(2)), two);
        assert!(c.recorded_failures(FilePass::Thumbs).unwrap().is_empty());
        // A later version is a raised mark, which starts its failures anew (a lower one is refused, not reset).
        assert_eq!(crate::lifecycle::set_borders_version(&c.conn, 2).unwrap(), crate::lifecycle::MarkChange::Raised);
        assert!(c.recorded_failures(FilePass::Borders).unwrap().is_empty());
    }

    // A Retry lists exactly the failing files again for the incremental thumbnail pass: past its checkpoint
    // (`files.seq`).
    #[test]
    fn a_retry_relists_exactly_the_failing_files() {
        let c = catalog(PathRules::Posix);
        assert!(c.record_failures(FilePass::Thumbs, &[failure(1, "a"), failure(3, "c")], 1).unwrap());
        let checkpoint = raw::meta_seq(&c);
        c.retry_failures(FilePass::Thumbs).unwrap();
        let relisted =
            raw::rows_of(&c, "SELECT id FROM files WHERE seq > ?1 ORDER BY id", [checkpoint], |r| r.get::<_, i64>(0));
        assert_eq!(relisted, [1, 3]);
    }

    // The ledger's writer writes in its transaction: one that doesn't commit stores nothing.
    #[test]
    fn the_ledger_writer_writes_in_its_transaction() {
        let mut c = catalog(PathRules::Posix);
        let tx = c.tx().unwrap();
        assert!(tx.ledger_writer().record(FilePass::Borders, &[failure(1, "a")], 1).unwrap());
        drop(tx);
        assert!(serials(&c, "borders").is_empty(), "rolled back with the batch");
        let tx = c.tx().unwrap();
        assert!(tx.ledger_writer().record(FilePass::Borders, &[failure(1, "a"), failure(2, "b")], 1).unwrap());
        assert!(tx.ledger_writer().clear(FilePass::Borders, &[FileId::new(2)]).unwrap());
        assert!(tx.ledger_writer().record(FilePass::Import, &[failure(3, "c")], 1).is_err());
        tx.commit().unwrap();
        assert_eq!(serials(&c, "borders").iter().map(|s| s.0).collect::<Vec<_>>(), [1]);
    }

    // The inbox's reads of a ledger seek its serial index: a file pass's the live rows' partial index, which a query
    // uses only with its condition spelled as the index's (`live_failures!`), and in order (no sort).
    /// A ledger fault is scoped to its catalog's file: while it is held, the faulted catalog's writes fail and another
    /// catalog of the process records normally; once it is dropped, the faulted one records again.
    #[test]
    fn a_ledger_fault_is_scoped_to_its_catalog_file() {
        let dir = pg_testkit::run_folder("scratch_catalog", "ledger-fault").unwrap();
        let a = catalog_at(&dir.join("a.sqlite"), PathRules::Windows, 4);
        let b = catalog_at(&dir.join("b.sqlite"), PathRules::Windows, 4);
        let faulted = fixture::LedgerWritesFail::on(&a).unwrap();
        assert!(a.record_failures(FilePass::Thumbs, &[failure(1, "a")], 10).is_err(), "the faulted catalog refuses");
        assert!(b.record_failures(FilePass::Thumbs, &[failure(1, "b")], 10).unwrap(), "the other catalog records");
        drop(faulted);
        assert!(
            a.record_failures(FilePass::Thumbs, &[failure(1, "a")], 11).unwrap(),
            "recorded once the fault is gone"
        );
        drop((a, b));
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    /// A ledger in memory has no file to scope a fault to, so the fault is refused for it.
    #[test]
    fn a_ledger_fault_is_refused_for_a_catalog_in_memory() {
        assert!(fixture::LedgerWritesFail::on(&catalog(PathRules::Windows)).is_err());
    }

    #[test]
    fn the_ledgers_reads_seek_their_index() {
        let c = catalog(PathRules::Posix);
        let plan = Plan::of(&c.conn, FILE_LEDGER_NEWEST).unwrap();
        assert!(plan.mentions("file_failures_live"), "{:?}", steps_of(&plan));
        assert_temps(&plan, &[]);
        let plan = Plan::of(&c.conn, FILE_LEDGER_OLDEST).unwrap();
        assert!(plan.mentions("file_failures_live"), "{:?}", steps_of(&plan));
        assert_temps(&plan, &[]);
        let plan = Plan::of(&c.conn, FILE_LEDGER_COUNTS).unwrap();
        assert!(plan.mentions("file_failures_live"), "{:?}", steps_of(&plan));
        let text = steps_of(&plan).join("\n");
        assert_eq!(text.matches("serial>?").count(), 2, "the marks' counts are ranges: {text}");
        let plan = Plan::of(&c.conn, FOLDER_LEDGER_NEWEST).unwrap();
        assert!(plan.mentions("folder_failures_serial"), "{:?}", steps_of(&plan));
        assert_temps(&plan, &[]);
    }

    // The inbox's reads skip the hidden rows (a file gone missing, or an import pending) and take the live ones, by the
    // same index, with 5,000 hidden among 6,000 files. Without ANALYZE (production never runs it) the planner does not
    // look at the row counts, so the plans are those of any size: this checks them, and that the reads return live rows.
    #[test]
    fn the_ledgers_reads_seek_their_index_past_many_hidden_rows() {
        const FILES: i64 = 6_000;
        const HIDDEN: i64 = 5_000;
        const LIVE: i64 = FILES - HIDDEN;
        let c = catalog_of(PathRules::Posix, FILES);
        let failures: Vec<Failure> = (1..=FILES).map(|i| failure(i, "no")).collect();
        assert!(c.record_failures(FilePass::Thumbs, &failures, 1).unwrap());
        for id in 1..=HIDDEN {
            raw::set_missing(&c, FileId::new(id));
        }
        let hidden: i64 =
            c.conn.query_row("SELECT count(*) FROM file_failures WHERE hidden = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(hidden, HIDDEN);

        for sql in [FILE_LEDGER_NEWEST, FILE_LEDGER_OLDEST] {
            let plan = Plan::of(&c.conn, sql).unwrap();
            assert!(plan.mentions("file_failures_live"), "{:?}", steps_of(&plan));
            assert_bounded(&plan, &[]);
            assert_temps(&plan, &[]);
        }
        let plan = Plan::of(&c.conn, FILE_LEDGER_COUNTS).unwrap();
        assert!(plan.mentions("file_failures_live"), "{:?}", steps_of(&plan));
        assert_bounded(&plan, &[]);

        // The ends and the counts are the live rows': the hidden ones are not the ends, whichever serials they have.
        let (live_min, live_max): (i64, i64) = c
            .conn
            .query_row(
                "SELECT min(serial), max(serial) FROM file_failures WHERE pass = 'thumbs' AND hidden = 0",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let end = |sql: &str| -> i64 { c.conn.query_row(sql, ["thumbs"], |r| r.get(0)).unwrap() };
        assert_eq!(end(FILE_LEDGER_NEWEST), live_max, "the newest live row");
        assert_eq!(end(FILE_LEDGER_OLDEST), live_min, "the oldest live row");
        let counts: (i64, i64, i64) = c
            .conn
            .query_row(FILE_LEDGER_COUNTS, params!["thumbs", 0, Option::<i64>::None], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!(counts, (LIVE, LIVE, 0), "the total and the new count the live rows only");
        // The failed-files listing (its SQL is inline in `failed_files_since`) reads the live rows too.
        assert_eq!(c.failed_files(FilePass::Thumbs, 10_000).unwrap().len(), usize::try_from(LIVE).unwrap());
    }

    /// Statement executions the trace of [`a_record_and_a_retry_run_the_same_statements_for_any_number_of_failures`] saw
    /// on a `file_failures` statement.
    static TRACED_FAILURE_STATEMENTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// The trace callback: counts each statement that runs on `file_failures` that the code itself issues. SQLite reports
    /// a trigger's body statements too, and `file_failures_stamp` runs two per inserted row (it names the row as `new.`):
    /// those are the trigger's work, not a statement per failure from the code, so they are not counted.
    fn count_failure_statement(event: rusqlite::trace::TraceEvent<'_>) {
        if let rusqlite::trace::TraceEvent::Stmt(_, sql) = event
            && sql.contains("file_failures")
            && !sql.contains("new.")
            && !sql.starts_with("-- TRIGGER")
        {
            // Only the one test that installs this callback writes the counter, on its own thread: a load and a store
            // make the step, with no other writer to lose it.
            let count = TRACED_FAILURE_STATEMENTS.load(std::sync::atomic::Ordering::SeqCst);
            TRACED_FAILURE_STATEMENTS.store(count + 1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// A record and a retry of the failures are set-based: a statement per batch, not per failure. Counted by the
    /// connection's trace (not timed, so a slow host can't fail it, and a per-row write can't pass it): the record and
    /// the retry of 10 failures run the same number of statements as those of 1,000.
    #[test]
    fn a_record_and_a_retry_run_the_same_statements_for_any_number_of_failures() {
        fn statements(n: i64) -> (usize, usize) {
            let mut c = catalog_of(PathRules::Posix, n);
            c.conn
                .trace_v2(rusqlite::trace::TraceEventCodes::SQLITE_TRACE_STMT, Some(count_failure_statement))
                .unwrap();
            TRACED_FAILURE_STATEMENTS.store(0, std::sync::atomic::Ordering::SeqCst);
            let failures: Vec<Failure> = (1..=n).map(|i| failure(i, "no")).collect();
            assert!(c.record_failures(FilePass::Thumbs, &failures, 1).unwrap());
            assert_eq!(c.recorded_failures(FilePass::Thumbs).unwrap().len(), usize::try_from(n).unwrap());
            let recorded = TRACED_FAILURE_STATEMENTS.swap(0, std::sync::atomic::Ordering::SeqCst);
            c.retry_failures(FilePass::Thumbs).unwrap();
            let retried = TRACED_FAILURE_STATEMENTS.load(std::sync::atomic::Ordering::SeqCst);
            assert!(!c.any_failures(FilePass::Thumbs).unwrap());
            c.conn
                .trace_v2(rusqlite::trace::TraceEventCodes::empty(), None::<fn(rusqlite::trace::TraceEvent<'_>)>)
                .unwrap();
            (recorded, retried)
        }
        let (few, many) = (statements(10), statements(1_000));
        assert_eq!(few, many, "10 failures and 1,000 run the same statements");
        assert!(few.0 > 0 && few.1 > 0, "the trace saw the record and the retry");
    }

    #[test]
    fn an_error_is_kept_on_one_line_and_bounded() {
        assert_eq!(super::failure::kept_error("a\nb\tc"), "a b c");
        let long = "é".repeat(ERROR_BYTES);
        let kept = super::failure::kept_error(&long);
        assert!(kept.len() <= ERROR_BYTES && kept.ends_with('…'), "{}", kept.len());
    }
}
