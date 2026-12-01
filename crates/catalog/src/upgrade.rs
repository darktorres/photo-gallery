//! The version recomputes, as the Upgrade's steps (BOUNDED_MEMORY_PLAN 2.5, D8, D20, D32).
//!
//! A version mark that moves (`import_version`, `borders_version`, `pairing_version`, `thumbs_version`, `taken_zone`,
//! `key_version`, `held_exts`) used to recompute every row inside the preparation's own transaction: an import-version
//! change rewrote `files.pending` for the whole library before the catalog opened. Now the preparation ([`begin_marks`])
//! writes the new mark and sets its step's key to the step's first batch, in one transaction whose cost does not depend on
//! the library. The steps then run in key-ordered batches ([`Catalog::upgrade_step`]), each batch a transaction of its own
//! through [`WriteBatch`], until every step's key is [`IDLE`].
//!
//! **A step's key** (`meta.upgrade_<step>`, seeded in `baseline.sql`) is [`IDLE`] when the step is not due, else
//! `phase << 48 | cursor`: the cursor is the next id the phase reads (a file's, a folder's, an analysis's, by the phase), and a
//! phase that ends moves to the next one at cursor 0. A batch reads its key inside its own transaction, so two runners
//! (two app instances, a stop and a restart) never repeat or skip a row.
//!
//! **Exact reads.** Until a step has passed a row, the row's stored flag is the old one, so the readers use the exact
//! macros of `pg_query` (`pending_now!`, `taken_now!`): below the step's cursor the stored flag, at or above it the value the
//! step would give. The steps' own cursors are those macros' cursors.
//!
//! **The import and the borders** write three-valued flags (D20, `files.pending`, `files.borders_due`): 0 ready (or not
//! due), 1 due for the import (the queue, `files_to_import`), 2 stale since the first pass. Pass A of each sets the flags
//! the new version gives, in id order, with `counts.bulk` set in its transaction, which suppresses the change stamps
//! (`files_pending_stamp`, `files_borders_stamp`: the two triggers of `baseline.sql`'s Upgrade section). Pass B turns the 2s
//! into 1s. The lists these flags feed are gated (D32) until both passes have run ([`Catalog::gate`]).
//!
//! **The lease** (D16). A runner takes `meta.upgrade_lease` in its first statement of each batch (`holder epoch`, a
//! heartbeat in Unix seconds, expiring with `SCAN_LEASE_SECS` as a scan's does). It lives in `meta`, not `scan_leases`, because
//! `scan_leases`' readers (`roots::begin_scan`, `removal`'s release) take every row of the table as a walk, so a lease row of
//! another kind would refuse scans; the table can take the kind when those readers do (see the report of this step).
//!
//! **The keys step runs before any scan.** It is the one step no gate covers. A scan, or any other writer that inserts a
//! folder, that runs while the keys are stale inserts its folder under the old key, which can collide with another folder's
//! key on the unique index (`folders_path_key`). The placeholders only keep the keys step's own rewrite collision-free, not
//! a row inserted behind it. So the Keys step must complete before any scan or folder insert starts. The app does that in
//! `library::coordinator`'s `Lanes::start` (`keys_first`: synchronously, before the coordinator and the lanes exist), and
//! the driver's `run` does it before its rescan ([`Catalog::run_keys`]). The scan's own code is not gated, by design.
//!
//! **Not built here:** the bulk walk's second stream (`cursors.rs`): the import is gated until Pass B has run, so the
//! flag-2 rows are never listed by a pass. The shadow steps (2.3) and the counter families' recounts (2.6) are not steps of
//! the version marks: a definition change of the counts is a schema change (the rebuild derives them).

use std::fmt;

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use pg_model::media::Ext;
use pg_model::rules::PathRules;

use crate::batch::WriteBatch;
use crate::core::Catalog;
use crate::counts::IDLE;
use crate::error::{Error, Result};
use crate::transaction::write_transaction;
use crate::types::{SCAN_LEASE_SECS, TAKEN_ZONE_QUERY, Versions, key_version_text};

/// The rows a batch reads at most: a fixed page, so nothing a batch holds grows with the library.
pub(crate) const BATCH_ROWS: i64 = 4096;

/// The bits of a step key below its phase: a cursor is a row id, far below 2^48.
const PHASE_SHIFT: u32 = 48;
const CURSOR_MASK: i64 = (1 << PHASE_SHIFT) - 1;

/// The last phase of the keys step: the phase after the paged ones, which rebuilds the name index once.
const KEYS_LAST: i64 = 5;
/// The placeholders a folder row's key holds while the keys step moves the keys that change (unique to the row).
const PLACEHOLDER_FOLDER: u8 = 0xFE;
const PLACEHOLDER_FAILURE: u8 = 0xFD;

/// One of the Upgrade's steps: one version mark's recompute, or one count's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The folders' keys follow this build's key algorithm (`key_version`), and the name index is rebuilt.
    Keys,
    /// The files the held extensions exclude are missing (`held_exts`).
    Held,
    /// The import's flags follow this build's import version (`import_version`).
    Import,
    /// The borders' flags follow this build's detector (`borders_version`).
    Borders,
    /// The taken values follow this system's zone (`taken_zone`).
    Taken,
    /// The owed pairs follow this build's pairing (`pairing_version`).
    Pairing,
    /// The thumbnails' failures are listed again (`thumbs_version`).
    Thumbs,
}

impl Step {
    /// The steps, in the order the service runs them: the folders' keys first, then the flags the lists read.
    pub const ALL: [Step; 7] =
        [Step::Keys, Step::Held, Step::Import, Step::Borders, Step::Taken, Step::Pairing, Step::Thumbs];

    /// The step's name, for the messages and the status line.
    pub fn name(self) -> &'static str {
        match self {
            Step::Keys => "keys",
            Step::Held => "held",
            Step::Import => "import",
            Step::Borders => "borders",
            Step::Taken => "taken",
            Step::Pairing => "pairing",
            Step::Thumbs => "thumbs",
        }
    }

    /// The step's seeded `meta` key (`baseline.sql`).
    pub(crate) fn key(self) -> &'static str {
        match self {
            Step::Keys => "upgrade_keys",
            Step::Held => "upgrade_held",
            Step::Import => "upgrade_import",
            Step::Borders => "upgrade_borders",
            Step::Taken => "upgrade_taken",
            Step::Pairing => "upgrade_pairing",
            Step::Thumbs => "upgrade_thumbs",
        }
    }
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The steps a pass waits for (D32). The lists of the import and the hashes wait for the import's flags; the borders and
/// the crops wait for the borders' too; the pairing waits for its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// The import's list.
    Import,
    /// The duplicate hashes' list.
    Hashes,
    /// The borders' list.
    Borders,
    /// A crop's source and gap.
    Crops,
    /// The pairing pass.
    Pairing,
}

impl Need {
    fn steps(self) -> &'static [Step] {
        match self {
            Need::Import | Need::Hashes => &[Step::Import],
            Need::Borders | Need::Crops => &[Step::Import, Step::Borders],
            Need::Pairing => &[Step::Import, Step::Pairing],
        }
    }
}

/// What one call of [`Catalog::upgrade_step`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Every step is done.
    Done,
    /// A batch of a step ran, passing some rows.
    Batch {
        /// The step the batch belongs to.
        step: Step,
        /// The rows the batch passed.
        rows: u64,
    },
    /// Another app instance holds the upgrade's lease: nothing ran, and the caller tries again later.
    Busy,
    /// The caller asked to stop between batches: the steps stay due, and the next run resumes them.
    Stopped,
}

/// The step a batch's transaction ran, for its caller.
enum Outcome {
    /// Another holder has the lease.
    Busy,
    /// The batch passed `rows` rows (a restart of a step passes none).
    Ran(u64),
}

impl Catalog {
    /// Checks that the Upgrade's steps `need` waits for have all landed. `Error::UpgradePending` names the ones that have
    /// not. The lists (`cursors`) and the pairing and crop APIs call it inside themselves, so no caller can skip it (D32).
    pub fn gate(&self, need: Need) -> Result<()> {
        gate_at(&self.conn, need)
    }

    /// Runs one batch of the first step that is due, for `holder` (the lease's token: a runner's own). [`Progress::Done`]
    /// when none is due.
    pub fn upgrade_step(&self, holder: &str) -> Result<Progress> {
        self.upgrade_step_sized(holder, BATCH_ROWS)
    }

    /// [`Catalog::upgrade_step`] at `batch` rows a batch (the tests' sizes: 1, 7 and 100,000).
    pub(crate) fn upgrade_step_sized(&self, holder: &str, batch: i64) -> Result<Progress> {
        let Some(step) = first_due(&self.conn)? else { return Ok(Progress::Done) };
        self.batch_of(step, holder, batch)
    }

    /// Runs the keys step to its end, and no other step, for `holder`'s lease: the folders' keys must be current before a
    /// scan or any other folder insert starts (the module's docs). [`Progress::Done`] when the keys are current (or were never
    /// due), [`Progress::Busy`] when another instance holds the lease (its keys are the ones running: the caller waits and
    /// asks again), [`Progress::Stopped`] when `stop` says so between batches.
    pub fn run_keys(&self, stop: &dyn Fn() -> bool) -> Result<Progress> {
        let holder = holder_token();
        loop {
            if key_value(&self.conn, Step::Keys)? == IDLE {
                release(&self.conn, &holder)?;
                return Ok(Progress::Done);
            }
            if stop() {
                release(&self.conn, &holder)?;
                return Ok(Progress::Stopped);
            }
            match self.batch_of(Step::Keys, &holder, BATCH_ROWS)? {
                Progress::Batch { .. } => {}
                other => {
                    release(&self.conn, &holder)?;
                    return Ok(other);
                }
            }
        }
    }

    /// Whether any Upgrade step is due: the gated passes wait for it. The app's Upgrade thread reads it before a run, to
    /// wake the passes it skipped once the run has landed their steps.
    pub fn upgrade_due(&self) -> Result<bool> {
        Ok(first_due(&self.conn)?.is_some())
    }

    /// The Upgrade's steps still due, in the order they run (empty when none is). `Catalog::status`'s `pending` counts only
    /// the import's queue, so while a step is due it under-reports (the stale files are not in it): a run's output names the
    /// steps instead.
    pub fn upgrade_steps_due(&self) -> Result<Vec<Step>> {
        steps_due(&self.conn)
    }

    /// One batch of `step` for `holder`: the Thumbs relist is its own transaction; every other step runs [`run_batch`].
    fn batch_of(&self, step: Step, holder: &str, batch: i64) -> Result<Progress> {
        if step == Step::Thumbs {
            // The thumbnails' relist is one transaction of its own: the rows it lists are the thumbnail failures.
            let tx = write_transaction(&self.conn)?;
            if !hold(&tx, holder)? {
                return Ok(Progress::Busy);
            }
            crate::ledger::failure::relist_thumbs_panics(&tx)?;
            tx.execute("UPDATE meta SET value = ?1 WHERE key = ?2", params![IDLE, step.key()])?;
            tx.commit()?;
            return Ok(Progress::Batch { step, rows: 0 });
        }
        let rules = self.rules;
        let mut writes = WriteBatch::new(&self.conn, 1, false);
        let outcome = writes.with(|tx| run_batch(tx, step, holder, rules, batch))?;
        writes.flush()?;
        Ok(match outcome {
            Outcome::Busy => Progress::Busy,
            Outcome::Ran(rows) => Progress::Batch { step, rows },
        })
    }

    /// Runs the Upgrade's batches until every step is done, the lease is another's, or `stop` says so (checked between
    /// batches). The lease is given back when the steps are done or the run stops.
    pub fn run_upgrades(&self, stop: &dyn Fn() -> bool) -> Result<Progress> {
        let holder = holder_token();
        loop {
            if stop() {
                release(&self.conn, &holder)?;
                return Ok(Progress::Stopped);
            }
            match self.upgrade_step(&holder)? {
                Progress::Batch { .. } => {}
                Progress::Done => {
                    release(&self.conn, &holder)?;
                    return Ok(Progress::Done);
                }
                other => return Ok(other),
            }
        }
    }
}

/// The preparation's marks (`Catalog::prepare`): each version mark that differs from this build's is written, and its step's
/// key is set to the step's first batch, in one write transaction. Nothing is recomputed here, so the cost does not depend on
/// the library. A mark newer than this build's is refused before this runs (`lifecycle::newer_mark`).
pub(crate) fn begin_marks(conn: &Connection, versions: Versions) -> Result<()> {
    let tx = write_transaction(conn)?;
    // A catalog with no rows has nothing for a step to pass: its marks are written, and no step is started, so a new
    // catalog's gates are open from its first start. Four existence probes, whatever the library.
    let rows: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM files) OR EXISTS(SELECT 1 FROM folders)
            OR EXISTS(SELECT 1 FROM folder_failures) OR EXISTS(SELECT 1 FROM file_failures)",
        [],
        |r| r.get(0),
    )?;
    if raise_int(&tx, "import_version", versions.import, Step::Import, rows)? {
        // The thumbnail pass looks at every file again (the epoch it reads, D20).
        tx.execute("UPDATE meta SET value = value + 1 WHERE key = 'thumb_epoch'", [])?;
    }
    raise_int(&tx, "borders_version", versions.borders, Step::Borders, rows)?;
    raise_int(&tx, "pairing_version", versions.pairing, Step::Pairing, rows)?;
    raise_int(&tx, "thumbs_version", versions.thumbs, Step::Thumbs, rows)?;
    let zone: String = tx.query_row(TAKEN_ZONE_QUERY, [], |r| r.get(0))?;
    raise_text(&tx, "taken_zone", &zone, Step::Taken, rows)?;
    raise_text(&tx, "key_version", &key_version_text(), Step::Keys, rows)?;
    raise_text(&tx, "held_exts", &pg_model::media::held_exts(), Step::Held, rows)?;
    tx.commit()?;
    Ok(())
}

/// Raises the integer mark `mark` to `current` when it is another (or missing). `true` when it moved. When it moved, `step`
/// starts, unless the catalog has no rows (`rows` false): nothing is there for the step to pass.
fn raise_int(conn: &Connection, mark: &str, current: i64, step: Step, rows: bool) -> Result<bool> {
    let stored: Option<i64> =
        conn.query_row("SELECT value FROM meta WHERE key = ?1", [mark], |r| r.get(0)).optional()?;
    if stored.is_some_and(|found| found >= current) {
        return Ok(false);
    }
    put_int(conn, mark, current)?;
    begin_step(conn, step, rows)?;
    Ok(true)
}

/// Raises the text mark `mark` to `current` when it is another (or missing). `true` when it moved; the step starts as
/// [`raise_int`] starts its own.
fn raise_text(conn: &Connection, mark: &str, current: &str, step: Step, rows: bool) -> Result<bool> {
    let stored: Option<String> =
        conn.query_row("SELECT value FROM meta WHERE key = ?1", [mark], |r| r.get(0)).optional()?;
    if stored.as_deref() == Some(current) {
        return Ok(false);
    }
    put_text(conn, mark, current)?;
    begin_step(conn, step, rows)?;
    Ok(true)
}

fn put_int(conn: &Connection, key: &str, value: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES (?2, ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![value, key],
    )?;
    Ok(())
}

fn put_text(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES (?2, ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![value, key],
    )?;
    Ok(())
}

/// Starts `step` at its first batch (phase 0, cursor 0) when the catalog has rows for it to pass; with none, the step is not due
/// (IDLE): there is nothing to recompute, and a cursor an earlier run left would be meaningless.
fn begin_step(conn: &Connection, step: Step, rows: bool) -> rusqlite::Result<()> {
    let value = if rows { pack(0, 0) } else { IDLE };
    conn.execute("UPDATE meta SET value = ?1 WHERE key = ?2", params![value, step.key()])?;
    Ok(())
}

/// The key a step holds: `phase << 48 | cursor`.
fn pack(phase: i64, cursor: i64) -> i64 {
    (phase << PHASE_SHIFT) | cursor
}

/// The phase and cursor of a key, or `None` for a step that is not due (IDLE).
fn unpack(value: i64) -> Option<(i64, i64)> {
    (value < IDLE).then_some((value >> PHASE_SHIFT, value & CURSOR_MASK))
}

/// The key after a phase's batch that ended at `hi` (`more`: rows follow): the same phase at `hi`, else the next phase at 0,
/// or IDLE after the step's last phase `last`.
fn after(phase: i64, hi: i64, more: bool, last: i64) -> i64 {
    if more {
        pack(phase, hi)
    } else if phase >= last {
        IDLE
    } else {
        pack(phase + 1, 0)
    }
}

fn count(n: impl TryInto<u64>) -> u64 {
    n.try_into().unwrap_or(0)
}

/// [`Catalog::gate`] on a connection: the readers (`Reader`) gate on theirs the same way.
pub(crate) fn gate_at(conn: &Connection, need: Need) -> Result<()> {
    let mut steps = Vec::new();
    for &step in need.steps() {
        if key_value(conn, step)? != IDLE {
            steps.push(step);
        }
    }
    if steps.is_empty() { Ok(()) } else { Err(Error::UpgradePending { steps }) }
}

fn key_value(conn: &Connection, step: Step) -> Result<i64> {
    Ok(conn.query_row("SELECT value FROM meta WHERE key = ?1", [step.key()], |r| r.get(0))?)
}

/// The steps whose key is not IDLE, in [`Step::ALL`] order.
fn steps_due(conn: &Connection) -> Result<Vec<Step>> {
    let mut due = Vec::new();
    for step in Step::ALL {
        if key_value(conn, step)? != IDLE {
            due.push(step);
        }
    }
    Ok(due)
}

/// The first step (in [`Step::ALL`] order) whose key is not IDLE.
fn first_due(conn: &Connection) -> Result<Option<Step>> {
    Ok(steps_due(conn)?.first().copied())
}

/// A token for one run's lease: the process and the time, with no space in it (the lease's value is `holder epoch`).
fn holder_token() -> String {
    let nanos = pg_platform::clock::unix_now_nanos();
    format!("{:x}-{:x}", std::process::id(), nanos)
}

/// Takes the upgrade's lease for `holder` as the first statement of a batch: free, or its own, or expired (its heartbeat is
/// older than `SCAN_LEASE_SECS`). Renews it. `false` when another holder has it.
fn hold(conn: &Connection, holder: &str) -> rusqlite::Result<bool> {
    let (value, now): (String, i64) =
        conn.query_row("SELECT value, unixepoch() FROM meta WHERE key = 'upgrade_lease'", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    let (who, at) = value.split_once(' ').unwrap_or(("", "0"));
    let at: i64 = at.parse().unwrap_or(0);
    if !who.is_empty() && who != holder && now - at <= SCAN_LEASE_SECS {
        return Ok(false);
    }
    conn.execute("UPDATE meta SET value = ?1 WHERE key = 'upgrade_lease'", [format!("{holder} {now}")])?;
    Ok(true)
}

/// Gives the upgrade's lease back, when `holder` has it.
fn release(conn: &Connection, holder: &str) -> Result<()> {
    conn.execute(
        "UPDATE meta SET value = '' WHERE key = 'upgrade_lease' AND instr(value, ?1) = 1",
        [format!("{holder} ")],
    )?;
    Ok(())
}

/// The id range `[lo, hi)` of the next `batch` rows of `table` (keyed by `col`) at or above `lo`, and whether a row at or
/// above `hi` follows it. No row at or above `lo` gives an empty range and no more.
fn span(tx: &Connection, table: &str, col: &str, lo: i64, batch: i64) -> rusqlite::Result<(i64, bool)> {
    let hi: Option<i64> = tx.query_row(
        &format!("SELECT max({col}) + 1 FROM (SELECT {col} FROM {table} WHERE {col} >= ?1 ORDER BY {col} LIMIT ?2)"),
        params![lo, batch],
        |r| r.get(0),
    )?;
    let hi = hi.unwrap_or(lo);
    let more: bool =
        tx.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE {col} >= ?1)"), [hi], |r| r.get(0))?;
    Ok((hi, more))
}

/// Runs one batch of `step` in `tx`, which the caller commits: the lease first, then the phase's rows, then the key.
fn run_batch(
    tx: &Transaction<'_>,
    step: Step,
    holder: &str,
    rules: PathRules,
    batch: i64,
) -> rusqlite::Result<Outcome> {
    if !hold(tx, holder)? {
        return Ok(Outcome::Busy);
    }
    let value: i64 = tx.query_row("SELECT value FROM meta WHERE key = ?1", [step.key()], |r| r.get(0))?;
    let Some((phase, cursor)) = unpack(value) else { return Ok(Outcome::Ran(0)) };
    let (next, rows) = match step {
        Step::Import => import(tx, phase, cursor, batch)?,
        Step::Borders => borders(tx, phase, cursor, batch)?,
        Step::Taken => taken(tx, cursor, batch)?,
        Step::Pairing => pairing(tx, cursor, batch)?,
        Step::Held => held(tx, cursor, batch)?,
        Step::Keys => keys(tx, rules, phase, cursor, batch)?,
        // Run by `upgrade_step_sized` in a transaction of its own; never a batch.
        Step::Thumbs => (IDLE, 0),
    };
    tx.execute("UPDATE meta SET value = ?1 WHERE key = ?2", params![next, step.key()])?;
    Ok(Outcome::Ran(rows))
}

/// Sets `counts.bulk`: the stamps the Upgrade's passes would otherwise write stand down (`baseline.sql`'s Upgrade section).
fn set_bulk(tx: &Connection, on: bool) -> rusqlite::Result<()> {
    tx.execute("UPDATE counts SET bulk = ?1 WHERE id = 1", [i64::from(on)])?;
    Ok(())
}

/// The import's flags. Phase 0 (Pass A): every file's flag as the new version gives it: 0 when it has an analysis at this
/// version, else 2 for a present file that was not due, 1 otherwise. Phase 1 (Pass B): the 2s become 1s, the import's queue.
fn import(tx: &Transaction<'_>, phase: i64, lo: i64, batch: i64) -> rusqlite::Result<(i64, u64)> {
    let (hi, more) = span(tx, "files", "id", lo, batch)?;
    set_bulk(tx, true)?;
    let rows = if phase == 0 {
        tx.execute(
            concat!(
                "UPDATE files SET pending = CASE WHEN ",
                stale!(),
                " THEN (CASE WHEN missing = 0 AND pending <> 1 THEN 2 ELSE 1 END) ELSE 0 END
                 WHERE id >= ?1 AND id < ?2"
            ),
            params![lo, hi],
        )?
    } else {
        tx.execute("UPDATE files SET pending = 1 WHERE id >= ?1 AND id < ?2 AND pending = 2", params![lo, hi])?
    };
    set_bulk(tx, false)?;
    Ok((after(phase, hi, more, 1), count(rows)))
}

/// The borders' flags. Phase 0 (Pass A): a present, not pending file with borders to look for is 2 (due, not yet listed),
/// and every other file is 1 or 0 as its analysis has borders; the borders' failures are forgotten, as the detector is new.
/// Phase 1 (Pass B): the 2s become 1s.
fn borders(tx: &Transaction<'_>, phase: i64, lo: i64, batch: i64) -> rusqlite::Result<(i64, u64)> {
    let (hi, more) = span(tx, "files", "id", lo, batch)?;
    set_bulk(tx, true)?;
    let rows = if phase == 0 {
        tx.execute(
            "DELETE FROM file_failures WHERE pass = 'borders' AND file_id >= ?1 AND file_id < ?2",
            params![lo, hi],
        )?;
        tx.execute(
            concat!(
                "UPDATE files SET borders_due = CASE WHEN missing = 0 AND pending = 0
                   THEN 2 * coalesce((SELECT 1 FROM analysis WHERE file_id = files.id AND ",
                has_borders!(),
                "), 0)
                   ELSE coalesce((SELECT 1 FROM analysis WHERE file_id = files.id AND ",
                has_borders!(),
                "), 0) END
                 WHERE id >= ?1 AND id < ?2"
            ),
            params![lo, hi],
        )?
    } else {
        tx.execute("UPDATE files SET borders_due = 1 WHERE id >= ?1 AND id < ?2 AND borders_due = 2", params![lo, hi])?
    };
    set_bulk(tx, false)?;
    Ok((after(phase, hi, more, 1), count(rows)))
}

/// The taken values (`analysis.taken`) of the analyses with a UTC instant, by the file id. The zone's fingerprint is read
/// in every batch: a zone that changed since the step began restarts it, so no row it passed keeps another zone's value.
fn taken(tx: &Connection, lo: i64, batch: i64) -> rusqlite::Result<(i64, u64)> {
    let zone: String = tx.query_row(TAKEN_ZONE_QUERY, [], |r| r.get(0))?;
    let mark: Option<String> =
        tx.query_row("SELECT value FROM meta WHERE key = 'taken_zone'", [], |r| r.get(0)).optional()?;
    if mark.as_deref() != Some(zone.as_str()) {
        put_text(tx, "taken_zone", &zone)?;
        return Ok((pack(0, 0), 0));
    }
    let (hi, more) = span(tx, "analysis", "file_id", lo, batch)?;
    let rows = tx.execute(
        "UPDATE analysis SET taken = unixepoch(taken_utc, 'unixepoch', 'localtime')
         WHERE taken_utc IS NOT NULL AND file_id >= ?1 AND file_id < ?2",
        params![lo, hi],
    )?;
    Ok((after(0, hi, more, 0), count(rows)))
}

/// The owed pairs (`owe_pairs_again`), by the analysis's file id: each batch drops the pairs that touch its ids, and an
/// owed row for each eligible analysis in it (`INSERT OR IGNORE`, as the whole-table form does).
fn pairing(tx: &Connection, lo: i64, batch: i64) -> rusqlite::Result<(i64, u64)> {
    let (hi, more) = span(tx, "analysis", "file_id", lo, batch)?;
    let dropped =
        tx.execute("DELETE FROM pdq_pairs WHERE (a >= ?1 AND a < ?2) OR (b >= ?1 AND b < ?2)", params![lo, hi])?;
    tx.execute(
        "INSERT OR IGNORE INTO pairs_owed(file_id)
         SELECT file_id FROM analysis WHERE pdq_dihedral IS NOT NULL AND pdq_quality >= ?3 AND file_id >= ?1 AND file_id < ?2",
        params![lo, hi, pg_model::pdq::MIN_QUALITY],
    )?;
    tx.execute(next_seq!(), [])?;
    Ok((after(0, hi, more, 0), count(dropped)))
}

/// The held extensions: a present file whose extension this build does not hold is missing, a row at a time in each
/// batch (D10). The codes this build does not hold are those from [`unheld_from`] up.
fn held(tx: &Connection, lo: i64, batch: i64) -> rusqlite::Result<(i64, u64)> {
    let (hi, more) = span(tx, "files", "id", lo, batch)?;
    let ids: Vec<i64> = {
        let mut read = tx.prepare("SELECT id FROM files WHERE id >= ?1 AND id < ?2 AND missing = 0 AND ext >= ?3")?;
        read.query_map(params![lo, hi, unheld_from()], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
    };
    for id in &ids {
        tx.execute("UPDATE files SET missing = 1 WHERE id = ?1", [id])?;
    }
    Ok((after(0, hi, more, 0), count(ids.len())))
}

/// The first extension code this build does not hold: the table's length. A stored code at or past it is an extension
/// the build does not hold (`Ext::from_code`).
fn unheld_from() -> i64 {
    let mut code = 0;
    while Ext::from_code(code).is_some() {
        code += 1;
    }
    code
}

/// The folders' keys (`path_key`, the merged folders), in five phases (the module's docs): 0 the placeholders for the keys
/// that change, 1 the final keys with the folders that share one merged into the lower id, 2 the merged folders no folder
/// is in, 3 the folder ledger's placeholders, 4 its final keys (one row per key, the lowest id kept), 5 the name index.
fn keys(tx: &Transaction<'_>, rules: PathRules, phase: i64, lo: i64, batch: i64) -> rusqlite::Result<(i64, u64)> {
    match phase {
        0 => keys_placeholders(tx, rules, lo, batch),
        1 => keys_finals(tx, rules, lo, batch),
        2 => {
            let (hi, more) = span(tx, "mfolders", "id", lo, batch)?;
            let n = tx.execute(
                "DELETE FROM mfolders WHERE id >= ?1 AND id < ?2 AND id NOT IN (SELECT mid FROM folders)",
                params![lo, hi],
            )?;
            Ok((after(2, hi, more, KEYS_LAST), count(n)))
        }
        3 => keys_failure_placeholders(tx, rules, lo, batch),
        4 => keys_failure_finals(tx, rules, lo, batch),
        _ => {
            tx.execute_batch("REINDEX files_mn")?;
            Ok((IDLE, 0))
        }
    }
}

/// Phase 0 of the keys: each folder whose key differs from this algorithm's gets a placeholder, unique to its id, so no
/// folder holds a key another folder is about to take.
fn keys_placeholders(tx: &Transaction<'_>, rules: PathRules, lo: i64, batch: i64) -> rusqlite::Result<(i64, u64)> {
    let (hi, more) = span(tx, "folders", "id", lo, batch)?;
    let rows = read_paths(tx, "folders", "path_key", lo, hi)?;
    let mut moved = 0;
    for (id, path, stored) in rows {
        // A path that doesn't parse under the rules keeps its keys (logged by the recompute, not an error).
        let Some(parsed) = rules.parse_bytes(&path) else { continue };
        if rules.path_key(&parsed) != stored {
            tx.execute(
                "UPDATE folders SET path_key = ?1 WHERE id = ?2",
                params![placeholder(PLACEHOLDER_FOLDER, id), id],
            )?;
            moved += 1;
        }
    }
    Ok((after(0, hi, more, KEYS_LAST), count(moved)))
}

/// Phase 1 of the keys: each folder takes its key and its merged folder. A folder whose key another folder holds is merged
/// into the lower id (the one kept): the lower one is already final (phase 0 left every changed key a placeholder).
fn keys_finals(tx: &Transaction<'_>, rules: PathRules, lo: i64, batch: i64) -> rusqlite::Result<(i64, u64)> {
    let (hi, more) = span(tx, "folders", "id", lo, batch)?;
    let rows: Vec<FolderKeyRow> = {
        let mut read = tx.prepare(
            "SELECT fo.id, fo.path, fo.path_key, m.key FROM folders fo JOIN mfolders m ON m.id = fo.mid
             WHERE fo.id >= ?1 AND fo.id < ?2 ORDER BY fo.id",
        )?;
        read.query_map(params![lo, hi], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?, r.get::<_, Vec<u8>>(2)?, r.get::<_, Vec<u8>>(3)?))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    let mut moved = 0;
    for (id, path, stored, stored_merged) in rows {
        // A folder merged into a lower one earlier in this batch is gone.
        if !row_exists(tx, "folders", id)? {
            continue;
        }
        let Some(parsed) = rules.parse_bytes(&path) else { continue };
        let key = rules.path_key(&parsed);
        let merged = rules.folder_key(&parsed.parts);
        if let Some(holder) = folder_holder(tx, &key, id)? {
            let (keep, drop) = if holder < id { (holder, id) } else { (id, holder) };
            moved += merge(tx, keep, drop)?;
            if drop == id {
                continue;
            }
        }
        if key != stored {
            tx.execute("UPDATE folders SET path_key = ?1 WHERE id = ?2", params![key, id])?;
        }
        if merged != stored_merged {
            let mid = merged_id(tx, &merged)?;
            tx.execute("UPDATE folders SET mid = ?1 WHERE id = ?2", params![mid, id])?;
            tx.execute("UPDATE files SET mid = ?1 WHERE folder_id = ?2 AND mid <> ?1", params![mid, id])?;
        }
    }
    Ok((after(1, hi, more, KEYS_LAST), count(moved)))
}

/// Phase 3 of the keys: the folder ledger's changed keys get placeholders, as the folders' do.
fn keys_failure_placeholders(
    tx: &Transaction<'_>,
    rules: PathRules,
    lo: i64,
    batch: i64,
) -> rusqlite::Result<(i64, u64)> {
    let (hi, more) = span(tx, "folder_failures", "id", lo, batch)?;
    let rows = read_paths(tx, "folder_failures", "path_key", lo, hi)?;
    let mut moved = 0;
    for (id, path, stored) in rows {
        let Some(parsed) = rules.parse_bytes(&path) else { continue };
        if rules.path_key(&parsed) != stored {
            tx.execute(
                "UPDATE folder_failures SET path_key = ?1 WHERE id = ?2",
                params![placeholder(PLACEHOLDER_FAILURE, id), id],
            )?;
            moved += 1;
        }
    }
    Ok((after(3, hi, more, KEYS_LAST), count(moved)))
}

/// Phase 4 of the keys: the folder ledger's final keys, one row per key (the lowest id kept). A row whose path doesn't parse
/// keeps its stored key, and the dedupe reads that key as its own.
fn keys_failure_finals(tx: &Transaction<'_>, rules: PathRules, lo: i64, batch: i64) -> rusqlite::Result<(i64, u64)> {
    let (hi, more) = span(tx, "folder_failures", "id", lo, batch)?;
    let rows = read_paths(tx, "folder_failures", "path_key", lo, hi)?;
    let mut dropped = 0;
    for (id, path, stored) in rows {
        if !row_exists(tx, "folder_failures", id)? {
            continue;
        }
        let key = rules.parse_bytes(&path).map_or_else(|| stored.clone(), |parsed| rules.path_key(&parsed));
        if let Some(other) = failure_holder(tx, &key, id)? {
            let gone = if other < id { id } else { other };
            tx.execute("DELETE FROM folder_failures WHERE id = ?1", [gone])?;
            dropped += 1;
            if gone == id {
                continue;
            }
        }
        if key != stored {
            tx.execute("UPDATE folder_failures SET path_key = ?1 WHERE id = ?2", params![key, id])?;
        }
    }
    Ok((after(4, hi, more, KEYS_LAST), count(dropped)))
}

/// A folder's id, its path, its path key and its merged folder's key, as one batch of the keys steps reads them.
type FolderKeyRow = (i64, Vec<u8>, Vec<u8>, Vec<u8>);

/// A row's id, path and stored key (the paths read by [`read_paths`]).
type PathRow = (i64, Vec<u8>, Vec<u8>);

/// The ids, paths and stored keys of `table`'s rows in `[lo, hi)`, in id order (a batch's page).
fn read_paths(tx: &Connection, table: &str, key_col: &str, lo: i64, hi: i64) -> rusqlite::Result<Vec<PathRow>> {
    let mut read =
        tx.prepare(&format!("SELECT id, path, {key_col} FROM {table} WHERE id >= ?1 AND id < ?2 ORDER BY id"))?;
    read.query_map(params![lo, hi], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?, r.get::<_, Vec<u8>>(2)?)))?
        .collect()
}

/// Whether row `id` of `table` is there.
fn row_exists(tx: &Connection, table: &str, id: i64) -> rusqlite::Result<bool> {
    tx.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id = ?1)"), [id], |r| r.get(0))
}

/// The folder other than `id` that holds `key`, if one does.
fn folder_holder(tx: &Connection, key: &[u8], id: i64) -> rusqlite::Result<Option<i64>> {
    tx.query_row("SELECT id FROM folders WHERE path_key = ?1 AND id <> ?2", params![key, id], |r| r.get(0)).optional()
}

/// The folder ledger's row other than `id` that holds `key`, if one does.
fn failure_holder(tx: &Connection, key: &[u8], id: i64) -> rusqlite::Result<Option<i64>> {
    tx.query_row("SELECT id FROM folder_failures WHERE path_key = ?1 AND id <> ?2", params![key, id], |r| r.get(0))
        .optional()
}

/// Merges folder `drop` into `keep`, the same folder: its files move to `keep` (with its merged folder), and its row goes.
/// Returns the files moved.
fn merge(tx: &Connection, keep: i64, drop: i64) -> rusqlite::Result<u64> {
    let moved = tx.execute(
        "UPDATE files SET folder_id = ?1, mid = (SELECT mid FROM folders WHERE id = ?1) WHERE folder_id = ?2",
        params![keep, drop],
    )?;
    tx.execute("DELETE FROM folders WHERE id = ?1", [drop])?;
    tracing::warn!(folder = drop, kept = keep, "the same folder under another case; merged into it");
    Ok(count(moved))
}

/// The id of the merged folder whose key is `key`, made if there is none (as `lifecycle::merged_folder`).
fn merged_id(tx: &Connection, key: &[u8]) -> rusqlite::Result<i64> {
    let found: Option<i64> = tx.query_row("SELECT id FROM mfolders WHERE key = ?1", [key], |r| r.get(0)).optional()?;
    match found {
        Some(id) => Ok(id),
        None => tx.query_row("INSERT INTO mfolders(key) VALUES (?1) RETURNING id", [key], |r| r.get(0)),
    }
}

/// The placeholder a row's key holds while the keys step moves the keys that change: the namespace's byte and the row's id.
fn placeholder(namespace: u8, id: i64) -> Vec<u8> {
    std::iter::once(namespace).chain(id.to_be_bytes()).collect()
}

/// The whole keys recompute, in the caller's transaction, paged (`lifecycle::recompute_keys`, the rebuild's copy): the same
/// phases as the Upgrade's, each page of [`BATCH_ROWS`] folders at a time, so no page of folders is held in RAM. The name
/// index is the caller's to rebuild.
pub(crate) fn recompute_keys_all(tx: &Transaction<'_>, rules: PathRules) -> crate::error::Result<()> {
    for phase in 0..KEYS_LAST {
        let mut lo = 0;
        loop {
            let (next, _) = keys(tx, rules, phase, lo, BATCH_ROWS)?;
            match unpack(next) {
                Some((p, cursor)) if p == phase => lo = cursor,
                _ => break,
            }
        }
    }
    Ok(())
}

/// The steps' names, joined, for the message of [`Error::UpgradePending`].
pub(crate) fn steps_text(steps: &[Step]) -> String {
    steps.iter().map(|step| step.name()).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browse::fixtures::spelled;
    use crate::fixture::{self, raw, state};
    use crate::lifecycle;
    use crate::test_support::versions;
    use pg_model::ids::{FileId, FolderId};

    /// `versions()` with each mark one more than this build's (`bump`), for the moves the tests make.
    fn moved(bump: impl Fn(&mut Versions)) -> Versions {
        let mut v = versions();
        bump(&mut v);
        v
    }

    fn import_bumped() -> Versions {
        moved(|v| v.import += 1)
    }

    /// A catalog of `n` files in folder 1 (under `D:\x`), with analyses on some of them: a third at this build's version (not
    /// stale), a quarter at the version after it (not stale once the import version is raised there), and the rest none.
    /// Every fourth file is missing. The steps have run on the empty catalog first, so the marks are settled.
    fn library(n: i64) -> Catalog {
        let c = Catalog::prepare(std::path::Path::new(":memory:"), versions(), PathRules::Posix).unwrap();
        c.run_upgrades(&|| false).unwrap();
        state::add_scan(&c, 1, &spelled(PathRules::Posix, "D:")).unwrap();
        state::add_folder(&c, 1, &spelled(PathRules::Posix, r"D:\x")).unwrap();
        let files: Vec<fixture::File> =
            (1..=n).map(|i| fixture::File::new(FileId::new(i), FolderId::new(1), "a.jpg", 10 + i, 100 + i)).collect();
        fixture::insert(&c, &files).unwrap();
        for i in 1..=n {
            if i % 3 == 0 || i % 4 == 0 {
                raw::insert_analysis(&c, &raw::AnalysisRow::image(i, 10 + i, 100 + i));
            }
            if i % 4 == 0 {
                c.conn.execute("UPDATE analysis SET version = version + 1 WHERE file_id = ?1", [i]).unwrap();
            }
            if i % 5 == 0 {
                raw::set_missing(&c, FileId::new(i));
            }
        }
        c
    }

    /// Runs the Upgrade to the end, `batch` rows a batch, and returns the batches it ran.
    fn run_to_end(c: &Catalog, batch: i64) -> u64 {
        let mut batches = 0;
        loop {
            match c.upgrade_step_sized("test", batch).unwrap() {
                Progress::Batch { .. } => batches += 1,
                Progress::Done => return batches,
                other => panic!("no other holder runs in this test: {other:?}"),
            }
        }
    }

    /// Each file's `(id, pending, borders_due)`, in id order.
    fn flags(c: &Catalog) -> Vec<(i64, i64, i64)> {
        let mut read = c.conn.prepare("SELECT id, pending, borders_due FROM files ORDER BY id").unwrap();
        read.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect()
    }

    /// The Import pass's oracle: today's whole-table statement (`set_import_version`) on a library, its flags as it leaves them.
    fn oracle_import(n: i64) -> Catalog {
        let c = library(n);
        lifecycle::set_import_version(&c.conn, import_bumped().import).unwrap();
        c
    }

    /// The Import step at sizes 1, 7 and 100,000 ends with the flags the whole-table recompute gives, on every row.
    #[test]
    fn the_import_pass_matches_the_oracle_at_every_batch_size() {
        for batch in [1, 7, 100_000] {
            let a = library(40);
            let b = oracle_import(40);
            begin_marks(&a.conn, import_bumped()).unwrap();
            assert!(run_to_end(&a, batch) >= 1, "the step ran");
            assert_eq!(flags(&a), flags(&b), "batch size {batch}");
            let counts: i64 = a.conn.query_row("SELECT bulk FROM counts WHERE id = 1", [], |r| r.get(0)).unwrap();
            assert_eq!(counts, 0, "the bulk flag is clear once the pass has run");
        }
    }

    /// A new import version raised in the middle of a pass starts the pass again, and it still ends as the oracle's
    /// two-version recompute does.
    #[test]
    fn a_re_bump_mid_pass_restarts_it_and_still_matches() {
        let a = library(40);
        let b = {
            let c = library(40);
            lifecycle::set_import_version(&c.conn, import_bumped().import + 1).unwrap();
            c
        };
        begin_marks(&a.conn, import_bumped()).unwrap();
        for _ in 0..3 {
            a.upgrade_step_sized("test", 5).unwrap();
        }
        begin_marks(&a.conn, moved(|v| v.import += 2)).unwrap();
        run_to_end(&a, 5);
        assert_eq!(flags(&a), flags(&b));
    }

    /// At every stop of the pass the exact read is the recompute: `pending_now!` gives, for every file, whether the
    /// whole-table recompute would leave it pending.
    #[test]
    fn the_exact_pending_read_is_the_recompute_at_every_stop() {
        let a = library(40);
        let b = oracle_import(40);
        let expected: Vec<(i64, bool)> = flags(&b).into_iter().map(|(id, pending, _)| (id, pending != 0)).collect();
        begin_marks(&a.conn, import_bumped()).unwrap();
        let read = format!("SELECT f.id, {} FROM files f ORDER BY f.id", pg_query::pending_now!("f"));
        loop {
            let got: Vec<(i64, bool)> = {
                let mut stmt = a.conn.prepare(&read).unwrap();
                stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? != 0)))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            };
            assert_eq!(got, expected, "the exact read at this stop");
            if matches!(a.upgrade_step_sized("test", 3).unwrap(), Progress::Done) {
                break;
            }
        }
    }

    /// The preparation's cost does not depend on the library: the rows it changes are the marks and the step keys, on a
    /// small library and a large one alike.
    #[test]
    fn the_preparation_writes_a_fixed_number_of_rows() {
        for n in [4, 1500] {
            let c = library(n);
            let before = c.conn.total_changes();
            begin_marks(
                &c.conn,
                moved(|v| {
                    v.import += 1;
                    v.borders += 1;
                    v.pairing += 1;
                    v.thumbs += 1;
                }),
            )
            .unwrap();
            let changed = c.conn.total_changes() - before;
            assert!(changed <= 16, "{changed} rows changed for {n} files: the marks and the keys only");
        }
    }

    /// The gates name the steps a pass waits for, and open when they have landed.
    #[test]
    fn the_gates_name_their_steps_and_open_when_they_land() {
        let c = library(3);
        begin_marks(&c.conn, import_bumped()).unwrap();
        assert!(matches!(c.gate(Need::Import), Err(Error::UpgradePending { steps }) if steps == [Step::Import]));
        assert!(matches!(c.gate(Need::Hashes), Err(Error::UpgradePending { steps }) if steps == [Step::Import]));
        assert!(matches!(c.gate(Need::Pairing), Err(Error::UpgradePending { steps }) if steps == [Step::Import]));
        run_to_end(&c, 1);
        c.gate(Need::Import).unwrap();
        c.gate(Need::Borders).unwrap();
        c.gate(Need::Pairing).unwrap();
        c.gate(Need::Crops).unwrap();
    }

    /// Another holder's lease is respected: the batch runs nothing and says so; a free lease is taken.
    #[test]
    fn a_held_lease_is_not_run_over() {
        let c = library(3);
        begin_marks(&c.conn, import_bumped()).unwrap();
        c.conn.execute("UPDATE meta SET value = 'elsewhere ' || unixepoch() WHERE key = 'upgrade_lease'", []).unwrap();
        assert_eq!(c.upgrade_step_sized("mine", 1).unwrap(), Progress::Busy);
        c.conn.execute("UPDATE meta SET value = '' WHERE key = 'upgrade_lease'", []).unwrap();
        run_to_end(&c, 1);
    }

    /// The keys step, at every stop and at size 1, ends with the keys the whole-table recompute gives, and the folder keys
    /// are never in conflict on the way (the unique key would refuse the batch).
    #[test]
    fn the_keys_match_the_oracle_at_every_stop() {
        let rules = PathRules::Posix;
        let garbage = |c: &Catalog| {
            c.conn.execute_batch("UPDATE folders SET path_key = CAST(printf('G%d', id) AS BLOB) WHERE id > 1").unwrap();
        };
        let build = || {
            let c = library(3);
            for i in 2..=24 {
                state::add_folder(&c, i, &spelled(rules, &format!(r"D:\d{i}"))).unwrap();
            }
            garbage(&c);
            c.conn.execute("UPDATE meta SET value = 'older' WHERE key = 'key_version'", []).unwrap();
            c
        };
        let a = build();
        let b = build();
        {
            let tx = b.conn.unchecked_transaction().unwrap();
            lifecycle::recompute_keys_oracle(&tx, rules).unwrap();
            tx.execute_batch("REINDEX files_mn").unwrap();
            tx.commit().unwrap();
        }
        begin_marks(&a.conn, versions()).unwrap();
        run_to_end(&a, 1);
        let keyed = |c: &Catalog| -> Vec<(i64, Vec<u8>, Vec<u8>)> {
            let mut read = c
                .conn
                .prepare(
                    "SELECT fo.id, fo.path_key, m.key FROM folders fo JOIN mfolders m ON m.id = fo.mid ORDER BY fo.id",
                )
                .unwrap();
            read.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect()
        };
        assert_eq!(keyed(&a), keyed(&b));
        let placeholders: i64 = a
            .conn
            .query_row("SELECT count(*) FROM folders WHERE path_key >= X'FD' AND path_key < X'FF'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(placeholders, 0, "no placeholder is left");
    }

    /// The taken step ends with the whole-table zone recompute, and the exact read is that recompute at every stop.
    #[test]
    fn the_taken_values_are_exact_at_every_stop() {
        let a = library(30);
        let b = library(30);
        for c in [&a, &b] {
            c.conn
                .execute_batch(
                    "UPDATE analysis SET taken_utc = 1000000000 + file_id * 3600, taken = 7;
                     UPDATE meta SET value = 'another zone' WHERE key = 'taken_zone';",
                )
                .unwrap();
        }
        lifecycle::set_taken_zone(&b.conn).unwrap();
        let expected: Vec<(i64, Option<i64>)> = {
            let mut read = b.conn.prepare("SELECT file_id, taken FROM analysis ORDER BY file_id").unwrap();
            read.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
        };
        begin_marks(&a.conn, versions()).unwrap();
        let read = format!("SELECT a.file_id, {} FROM analysis a ORDER BY a.file_id", pg_query::taken_now!("a"));
        loop {
            let got: Vec<(i64, Option<i64>)> = {
                let mut stmt = a.conn.prepare(&read).unwrap();
                stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
            };
            assert_eq!(got, expected, "the exact read at this stop");
            if matches!(a.upgrade_step_sized("test", 4).unwrap(), Progress::Done) {
                break;
            }
        }
        let stored: Vec<(i64, Option<i64>)> = {
            let mut read = a.conn.prepare("SELECT file_id, taken FROM analysis ORDER BY file_id").unwrap();
            read.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
        };
        assert_eq!(stored, expected, "the stored values at the end");
    }

    /// The held extensions: a present file of an extension this build does not hold is missing once the step has run,
    /// as the whole-table statement leaves it (`mark_unheld_missing`).
    #[test]
    fn an_unheld_extension_is_missing_after_the_held_step() {
        let a = library(6);
        let b = library(6);
        for c in [&a, &b] {
            c.conn.execute("UPDATE files SET ext = 250 WHERE id = 2", []).unwrap();
            c.conn.execute("UPDATE meta SET value = 'older' WHERE key = 'held_exts'", []).unwrap();
        }
        lifecycle::mark_unheld_missing(&b.conn).unwrap();
        begin_marks(&a.conn, versions()).unwrap();
        run_to_end(&a, 2);
        let missing = |c: &Catalog| -> Vec<(i64, i64)> {
            let mut read = c.conn.prepare("SELECT id, missing FROM files ORDER BY id").unwrap();
            read.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
        };
        assert_eq!(missing(&a), missing(&b));
        assert_eq!(missing(&a).iter().find(|(id, _)| *id == 2).map(|(_, m)| *m), Some(1));
    }

    /// The query crate's readers take the flags through the exact macros, never the stored flag (the grep guard of D20).
    #[test]
    fn the_query_readers_take_the_flags_through_the_exact_reads() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../query/src/lib.rs")).unwrap();
        for (number, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            assert!(!code.contains(".pending"), "query/src/lib.rs:{} reads the stored flag", number + 1);
            assert!(!code.contains("a.taken"), "query/src/lib.rs:{} reads the stored taken", number + 1);
        }
    }
}
