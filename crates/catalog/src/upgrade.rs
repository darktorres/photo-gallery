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
//! **The lease** (D16). A runner takes the upgrade's row of `scan_leases` (`kind = 'upgrade'`, id -1) in its first statement of
//! each batch: a heartbeat in Unix seconds, expiring with `SCAN_LEASE_SECS` as a scan's does. The scan readers (`roots::begin_scan`,
//! `removal`'s release) read only the `scan` rows.
//!
//! **The keys step runs before any scan.** It is the one step no gate covers. A scan, or any other writer that inserts a
//! folder, that runs while the keys are stale inserts its folder under the old key, which can collide with another folder's
//! key on the unique index (`folders_path_key`). The placeholders only keep the keys step's own rewrite collision-free, not
//! a row inserted behind it. So the Keys step must complete before any scan or folder insert starts. The app does that in
//! `library::coordinator`'s `Lanes::start` (`keys_first`: synchronously, before the coordinator and the lanes exist), and
//! the driver's `run` does it before its rescan ([`Catalog::run_keys`]). The scan's own code is not gated, by design.
//!
//! **The lane totals' count** (`Step::RootSets`, STARTUP_PLAN Phase 2) follows no mark: version 6 sets its key, for a catalog
//! whose files were never counted. Its key is a gate too: the triggers keep the files below it and leave the others alone
//! (`root_sets`), so it has one phase, and the key is the plain file id. It runs last, and no pass waits for it: until it is
//! done the totals are unknown.
//!
//! **Not built here:** the bulk walk's second stream (`cursors.rs`): the import is gated until Pass B has run, so the
//! flag-2 rows are never listed by a pass. The shadow steps (2.3) and the counter families' recounts (2.6) are not steps of
//! the version marks: a definition change of the counts is a schema change (the rebuild derives them).

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use pg_model::location::Location;
use pg_model::media::Ext;
use pg_model::rules::PathRules;

use crate::batch::WriteBatch;
use crate::core::Catalog;
use crate::counts::IDLE;
use crate::error::{Error, Result, expect_one};
use crate::transaction::write_transaction;
use crate::types::{SCAN_LEASE_SECS, TAKEN_ZONE_QUERY, Versions, key_version_text};

/// The rows a batch reads at most: a fixed page, so nothing a batch holds grows with the library.
pub(crate) const BATCH_ROWS: i64 = 4096;

/// The bits of a step key below its phase: a cursor is a row id, far below 2^48.
const PHASE_SHIFT: u32 = 48;
const CURSOR_MASK: i64 = (1 << PHASE_SHIFT) - 1;

/// The last phase of the keys step: the phase after the paged ones, which rebuilds the name index once.
const KEYS_LAST: i64 = 3;
/// The placeholders a folder row's keys hold while the keys step moves the keys that change (unique to the row): its path
/// key, and its name key (unique among its siblings, `folders`' `UNIQUE(parent_id, name_key)`).
const PLACEHOLDER_FOLDER: u8 = 0xFE;
const PLACEHOLDER_NAME: u8 = 0xFD;

use crate::step::Step;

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

    /// Whether any Upgrade step is due: the app's Upgrade thread reads it before a run, to show the run.
    pub fn upgrade_due(&self) -> Result<bool> {
        Ok(first_due(&self.conn)?.is_some())
    }

    /// Whether a step some pass waits for is due (`Step::passes_wait`): the passes skip their work until it lands, and the
    /// app's Upgrade thread wakes them then.
    pub fn passes_wait_for_upgrade(&self) -> Result<bool> {
        Ok(first_due(&self.conn)?.is_some_and(Step::passes_wait))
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
            expect_one(tx.execute("UPDATE meta SET value = ?1 WHERE key = ?2", params![IDLE, step.key()])?)?;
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
        self.run_upgrades_telling(stop, &mut || {})
    }

    /// [`Catalog::run_upgrades`], which calls `passes_ready` once, as soon as no step that a pass waits for is due (none may have
    /// been): before the count that no pass waits for, which can take half an hour on a large library.
    pub fn run_upgrades_telling(&self, stop: &dyn Fn() -> bool, passes_ready: &mut dyn FnMut()) -> Result<Progress> {
        let holder = holder_token();
        let mut told = false;
        loop {
            if !told && !self.passes_wait_for_upgrade()? {
                told = true;
                passes_ready();
            }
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
    let import = raise_int(&tx, "import_version", versions.import, Step::Import, rows)?;
    if import {
        // The thumbnail pass looks at every file again (the epoch it reads, D20).
        tx.execute_batch("UPDATE meta SET value = value + 1 WHERE key = 'thumb_epoch'")?;
    }
    let zone: String = tx.query_row(TAKEN_ZONE_QUERY, [], |r| r.get(0))?;
    let raised = [
        import,
        raise_int(&tx, "borders_version", versions.borders, Step::Borders, rows)?,
        raise_int(&tx, "pairing_version", versions.pairing, Step::Pairing, rows)?,
        raise_int(&tx, "thumbs_version", versions.thumbs, Step::Thumbs, rows)?,
        raise_text(&tx, "taken_zone", &zone, Step::Taken, rows)?,
        raise_text(&tx, "key_version", &key_version_text(), Step::Keys, rows)?,
        raise_text(&tx, "held_exts", &pg_model::media::held_exts(), Step::Held, rows)?,
    ];
    // A mark raised is a change of this build's, and the one a later refusal over a newer mark names it by.
    if raised.contains(&true) {
        crate::schema::name_the_build(&tx)?;
    }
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
    expect_one(conn.execute(
        "INSERT INTO meta(key, value) VALUES (?2, ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![value, key],
    )?)
}

fn put_text(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    expect_one(conn.execute(
        "INSERT INTO meta(key, value) VALUES (?2, ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![value, key],
    )?)
}

/// Starts `step` at its first batch (phase 0, cursor 0) when the catalog has rows for it to pass; with none, the step is not due
/// (IDLE): there is nothing to recompute, and a cursor an earlier run left would be meaningless.
fn begin_step(conn: &Connection, step: Step, rows: bool) -> rusqlite::Result<()> {
    let value = if rows { pack(0, 0) } else { IDLE };
    expect_one(conn.execute("UPDATE meta SET value = ?1 WHERE key = ?2", params![value, step.key()])?)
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

/// The upgrade's row in `scan_leases` (`kind = 'upgrade'`). No scan takes a negative id, so the row cannot collide with one.
const UPGRADE_LEASE: i64 = -1;

/// Takes the upgrade's lease for `holder` as the first statement of a batch: free, or its own, or expired (its heartbeat is
/// older than `SCAN_LEASE_SECS`). Renews it. `false` when another holder has it.
fn hold(conn: &Connection, holder: &str) -> rusqlite::Result<bool> {
    let now: i64 = conn.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
    let held: Option<(String, i64)> = conn
        .query_row(
            "SELECT holder, heartbeat FROM scan_leases WHERE id = ?1 AND kind = 'upgrade'",
            [UPGRADE_LEASE],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((who, at)) = held
        && who != holder
        && now - at <= SCAN_LEASE_SECS
    {
        return Ok(false);
    }
    expect_one(conn.execute(
        "INSERT INTO scan_leases(id, root, holder, heartbeat, kind) VALUES (?1, x'', ?2, ?3, 'upgrade')
         ON CONFLICT(id) DO UPDATE SET holder = excluded.holder, heartbeat = excluded.heartbeat",
        params![UPGRADE_LEASE, holder, now],
    )?)?;
    Ok(true)
}

/// Gives the upgrade's lease back, when `holder` has it. The rows deleted are the lease (one) or none (another holder's, or
/// none's): either is the answer the caller needs, so the count is only logged.
fn release(conn: &Connection, holder: &str) -> Result<()> {
    let given = conn.execute(
        "DELETE FROM scan_leases WHERE id = ?1 AND kind = 'upgrade' AND holder = ?2",
        params![UPGRADE_LEASE, holder],
    )?;
    tracing::debug!(given, "the upgrade's lease given back: none when another holder has it");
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
fn run_batch(tx: &Transaction<'_>, step: Step, holder: &str, rules: PathRules, batch: i64) -> Result<Outcome> {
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
        Step::RootSets => root_sets(tx, cursor, batch)?,
        // Run by `upgrade_step_sized` in a transaction of its own; never a batch.
        Step::Thumbs => (IDLE, 0),
    };
    expect_one(tx.execute("UPDATE meta SET value = ?1 WHERE key = ?2", params![next, step.key()])?)?;
    Ok(Outcome::Ran(rows))
}

/// Sets `counts.bulk`: the stamps the Upgrade's passes would otherwise write stand down (`baseline.sql`'s Upgrade section).
fn set_bulk(tx: &Connection, on: bool) -> rusqlite::Result<()> {
    expect_one(tx.execute("UPDATE counts SET bulk = ?1 WHERE id = 1", [i64::from(on)])?)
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
        // The failures forgotten here are not counted: the batch's rows are the borders' own writes below.
        let forgotten = tx.execute(
            "DELETE FROM file_failures WHERE pass = 'borders' AND file_id >= ?1 AND file_id < ?2",
            params![lo, hi],
        )?;
        tracing::debug!(forgotten, "border failures forgotten in a batch: the detector is new");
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
    // The owed rows inserted are not counted: `OR IGNORE` makes their number depend on the rows already owed. Logged only.
    let owed = tx.execute(
        "INSERT OR IGNORE INTO pairs_owed(file_id)
         SELECT file_id FROM analysis WHERE pdq_dihedral IS NOT NULL AND pdq_quality >= ?3 AND file_id >= ?1 AND file_id < ?2",
        params![lo, hi, pg_model::pdq::MIN_QUALITY],
    )?;
    tracing::debug!(dropped, owed, "pairs dropped and owed again in a batch");
    tx.execute_batch(next_seq!())?;
    Ok((after(0, hi, more, 0), count(dropped)))
}

/// The held extensions: a present link whose extension this build does not hold is missing (and its file with it, when it
/// has no other present link: `links_file_updated`), a row at a time in each batch (D10). The codes this build does not
/// hold are those from [`unheld_from`] up.
fn held(tx: &Connection, lo: i64, batch: i64) -> rusqlite::Result<(i64, u64)> {
    let (hi, more) = span(tx, "links", "id", lo, batch)?;
    let ids: Vec<i64> = {
        let mut read = tx.prepare("SELECT id FROM links WHERE id >= ?1 AND id < ?2 AND missing = 0 AND ext >= ?3")?;
        read.query_map(params![lo, hi, unheld_from()], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
    };
    let _tag = pg_dbfile::write_tag("upgrade.held");
    for id in &ids {
        expect_one(tx.execute("UPDATE links SET missing = 1 WHERE id = ?1", [id])?)?;
    }
    Ok((after(0, hi, more, 0), count(ids.len())))
}

/// The lane totals (`root_sets`), by the file id: each batch counts its files, and the key moved past them in the same
/// transaction opens the gate for the triggers, which keep them from then on. The last batch ends at `IDLE`, above every id,
/// so the files made later are the triggers' from the start.
fn root_sets(tx: &Connection, lo: i64, batch: i64) -> rusqlite::Result<(i64, u64)> {
    let (hi, more) = span(tx, "files", "id", lo, batch)?;
    let sets = crate::root_sets::fill(tx, lo, hi)?;
    tracing::debug!(sets, "root sets counted in a batch");
    let files: i64 =
        tx.query_row("SELECT count(*) FROM files WHERE id >= ?1 AND id < ?2", params![lo, hi], |r| r.get(0))?;
    Ok((after(0, hi, more, 0), count(files)))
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

/// The folders' keys (`path_key`, the name key the tree's siblings are unique by, the merged folders), in three phases (the
/// module's docs): 0 the placeholders for the keys that change, 1 the final keys with the folders that share one merged
/// into the lower id, 2 the merged folders no folder is in, then the name index. A folder's keys are its own place's, read
/// from its stored path, so the tree needs no walk: its parent's keys follow from its own path the same way.
fn keys(tx: &Transaction<'_>, rules: PathRules, phase: i64, lo: i64, batch: i64) -> Result<(i64, u64)> {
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
        _ => {
            tx.execute_batch("REINDEX links_mn")?;
            Ok((IDLE, 0))
        }
    }
}

/// Phase 0 of the keys: each folder whose path key or name key differs from this algorithm's gets a placeholder, unique to
/// its id, so no folder holds a key another folder is about to take.
fn keys_placeholders(tx: &Transaction<'_>, rules: PathRules, lo: i64, batch: i64) -> Result<(i64, u64)> {
    let (hi, more) = span(tx, "folders", "id", lo, batch)?;
    let rows = read_folder_keys(tx, rules, lo, hi)?;
    let mut moved = 0;
    for (id, location, stored_key, stored_name_key) in rows {
        // A place that doesn't parse under the rules keeps its keys (logged by the recompute, not an error).
        let Some(location) = location else { continue };
        let name_key = name_key_of(rules, &location);
        if rules.location_key(&location) != stored_key {
            expect_one(tx.execute(
                "UPDATE folders SET path_key = ?1 WHERE id = ?2",
                params![placeholder(PLACEHOLDER_FOLDER, id), id],
            )?)?;
            moved += 1;
        }
        if name_key != stored_name_key {
            expect_one(tx.execute(
                "UPDATE folders SET name_key = ?1 WHERE id = ?2",
                params![placeholder(PLACEHOLDER_NAME, id), id],
            )?)?;
        }
    }
    Ok((after(0, hi, more, KEYS_LAST), count(moved)))
}

/// The name key of a place's last part, under the rules (empty at a volume's root): the folder row's `name_key`.
fn name_key_of(rules: PathRules, location: &Location) -> Vec<u8> {
    location.parts().last().map_or_else(Vec::new, |name| rules.name_key(name))
}

/// A folder row read for its keys: its id, its location (`None` when the stored place doesn't read under the rules), and
/// its stored path key and name key.
type FolderKeys = (i64, Option<Location>, Vec<u8>, Vec<u8>);

/// The folder rows in `[lo, hi)` with their locations (`None` when the stored place doesn't read under the rules) and
/// their stored path and name keys, in id order.
fn read_folder_keys(tx: &Connection, rules: PathRules, lo: i64, hi: i64) -> rusqlite::Result<Vec<FolderKeys>> {
    let mut read = tx.prepare(
        "SELECT f.id, v.serial, f.path, f.path_key, f.name_key FROM folders f JOIN volumes v ON v.id = f.volume
         WHERE f.id >= ?1 AND f.id < ?2 ORDER BY f.id",
    )?;
    read.query_map(params![lo, hi], |r| {
        let (serial, path): (i64, Vec<u8>) = (r.get(1)?, r.get(2)?);
        Ok((
            r.get::<_, i64>(0)?,
            rules.parse_location(serial.cast_unsigned(), &path),
            r.get::<_, Vec<u8>>(3)?,
            r.get::<_, Vec<u8>>(4)?,
        ))
    })?
    .collect()
}

/// Phase 1 of the keys: each folder takes its key and its merged folder. A folder whose key another folder holds is merged
/// into the lower id (the one kept): the lower one is already final (phase 0 left every changed key a placeholder).
fn keys_finals(tx: &Transaction<'_>, rules: PathRules, lo: i64, batch: i64) -> Result<(i64, u64)> {
    let (hi, more) = span(tx, "folders", "id", lo, batch)?;
    let rows: Vec<FolderKeyRow> = {
        let mut read = tx.prepare(
            "SELECT fo.id, v.serial, fo.path, fo.path_key, fo.name_key, m.key FROM folders fo
               JOIN mfolders m ON m.id = fo.mid JOIN volumes v ON v.id = fo.volume
             WHERE fo.id >= ?1 AND fo.id < ?2 ORDER BY fo.id",
        )?;
        read.query_map(params![lo, hi], |r| {
            let (serial, path): (i64, Vec<u8>) = (r.get(1)?, r.get(2)?);
            Ok((
                r.get::<_, i64>(0)?,
                rules.parse_location(serial.cast_unsigned(), &path),
                r.get::<_, Vec<u8>>(3)?,
                r.get::<_, Vec<u8>>(4)?,
                r.get::<_, Vec<u8>>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    let mut moved = 0;
    for (id, location, stored, stored_name, stored_merged) in rows {
        // A folder merged into a lower one earlier in this batch is gone.
        if !row_exists(tx, "folders", id)? {
            continue;
        }
        let Some(location) = location else { continue };
        let key = rules.location_key(&location);
        let merged = rules.folder_key(location.parts());
        if let Some(holder) = folder_holder(tx, &key, id)? {
            let (keep, drop) = if holder < id { (holder, id) } else { (id, holder) };
            moved += count(crate::tree::merge_folder(tx, rules, keep, drop)?);
            tracing::warn!(folder = drop, kept = keep, "the same folder under another case; merged into it");
            if drop == id {
                continue;
            }
        }
        // The keys are set with the rows that hold a placeholder (phase 0 moved them): a row whose keys were already this
        // algorithm's is not written. Each row's keys come from its own path, so the rows under it need no change here.
        let name_key = name_key_of(rules, &location);
        if key != stored || name_key != stored_name {
            expect_one(tx.execute(
                "UPDATE folders SET path_key = ?1, name_key = ?2 WHERE id = ?3",
                params![key, name_key, id],
            )?)?;
        }
        if merged != stored_merged {
            let mid = crate::tree::merged_folder(tx, &merged)?;
            expect_one(tx.execute("UPDATE folders SET mid = ?1 WHERE id = ?2", params![mid, id])?)?;
            // The links re-pointed are not counted: how many there are depends on the folder's files. Logged only.
            let repointed =
                tx.execute("UPDATE links SET mid = ?1 WHERE folder_id = ?2 AND mid <> ?1", params![mid, id])?;
            tracing::debug!(folder = id, repointed, "links re-pointed to their folder's merged folder");
        }
    }
    Ok((after(1, hi, more, KEYS_LAST), count(moved)))
}

/// A folder's id, its location (`None` when its stored place doesn't read under the rules), its stored path key, its stored
/// name key and its merged folder's key, as one batch of the keys steps reads them.
type FolderKeyRow = (i64, Option<Location>, Vec<u8>, Vec<u8>, Vec<u8>);

/// Whether row `id` of `table` is there.
fn row_exists(tx: &Connection, table: &str, id: i64) -> rusqlite::Result<bool> {
    tx.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id = ?1)"), [id], |r| r.get(0))
}

/// The folder other than `id` that holds `key`, if one does.
fn folder_holder(tx: &Connection, key: &[u8], id: i64) -> rusqlite::Result<Option<i64>> {
    tx.query_row("SELECT id FROM folders WHERE path_key = ?1 AND id <> ?2", params![key, id], |r| r.get(0)).optional()
}

/// The placeholder a row's key holds while the keys step moves the keys that change: the namespace's byte and the row's id.
fn placeholder(namespace: u8, id: i64) -> Vec<u8> {
    std::iter::once(namespace).chain(id.to_be_bytes()).collect()
}

/// The whole keys recompute, in the caller's transaction, paged (`lifecycle::recompute_keys`, the rebuild oracle's): the
/// same phases as the Upgrade's, each page of [`BATCH_ROWS`] folders at a time, so no page of folders is held in RAM. The
/// name index is the caller's to rebuild.
#[cfg(test)]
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
        assert_eq!(c.run_upgrades(&|| false).unwrap(), Progress::Done);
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
                let changed =
                    c.conn.execute("UPDATE analysis SET version = version + 1 WHERE file_id = ?1", [i]).unwrap();
                assert_eq!(changed, 1, "file {i} has the analysis it was given");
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
        assert_eq!(
            lifecycle::set_import_version(&c.conn, import_bumped().import).unwrap(),
            lifecycle::MarkChange::Raised
        );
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
            assert_eq!(
                lifecycle::set_import_version(&c.conn, import_bumped().import + 1).unwrap(),
                lifecycle::MarkChange::Raised
            );
            c
        };
        begin_marks(&a.conn, import_bumped()).unwrap();
        for _ in 0..3 {
            assert!(matches!(a.upgrade_step_sized("test", 5).unwrap(), Progress::Batch { .. }), "a batch ran");
        }
        begin_marks(&a.conn, moved(|v| v.import += 2)).unwrap();
        assert!(run_to_end(&a, 5) >= 1, "the pass ran again");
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
        assert!(run_to_end(&c, 1) >= 1, "the import ran");
        c.gate(Need::Import).unwrap();
        c.gate(Need::Borders).unwrap();
        c.gate(Need::Pairing).unwrap();
        c.gate(Need::Crops).unwrap();
    }

    /// The passes are told once, when the last step they wait for has landed: before the lane totals' count, which holds
    /// nothing up and is the long one.
    #[test]
    fn the_passes_are_told_before_the_lane_totals_are_counted() {
        let c = library(40);
        begin_marks(&c.conn, import_bumped()).unwrap();
        crate::root_sets::owe(&c.conn);
        assert_eq!(c.upgrade_steps_due().unwrap(), [Step::Import, Step::RootSets]);
        for need in [Need::Import, Need::Hashes, Need::Borders, Need::Crops, Need::Pairing] {
            assert!(!need.steps().contains(&Step::RootSets), "{need:?} does not wait for the count");
        }
        let mut told = Vec::new();
        let due = || (c.upgrade_steps_due().unwrap(), crate::root_sets::counted_below(&c.conn).unwrap());
        assert_eq!(c.run_upgrades_telling(&|| false, &mut || told.push(due())).unwrap(), Progress::Done);
        assert_eq!(told, [(vec![Step::RootSets], 0)], "told once, with no file counted yet");
        assert_eq!(crate::root_sets::counted_below(&c.conn).unwrap(), IDLE);

        told.clear();
        assert_eq!(c.run_upgrades_telling(&|| false, &mut || told.push(due())).unwrap(), Progress::Done);
        assert_eq!(told, [(vec![], IDLE)], "a run with nothing due says so too: the steps may be another's work");
    }

    /// Another holder's lease is respected: the batch runs nothing and says so; a free lease is taken.
    #[test]
    fn a_held_lease_is_not_run_over() {
        let c = library(3);
        begin_marks(&c.conn, import_bumped()).unwrap();
        c.conn
            .execute_batch(
                "INSERT INTO scan_leases(id, root, holder, heartbeat, kind) VALUES (-1, x'', 'elsewhere', unixepoch(), 'upgrade')",
            )
            .unwrap();
        assert_eq!(c.upgrade_step_sized("mine", 1).unwrap(), Progress::Busy);
        c.conn.execute_batch("DELETE FROM scan_leases WHERE id = -1").unwrap();
        assert!(run_to_end(&c, 1) >= 1, "the pass runs once the lease is free");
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
            c.conn.execute_batch("UPDATE meta SET value = 'older' WHERE key = 'key_version'").unwrap();
            c
        };
        let a = build();
        let b = build();
        {
            let tx = b.conn.unchecked_transaction().unwrap();
            lifecycle::recompute_keys_oracle(&tx, rules).unwrap();
            tx.execute_batch("REINDEX links_mn").unwrap();
            tx.commit().unwrap();
        }
        begin_marks(&a.conn, versions()).unwrap();
        assert!(run_to_end(&a, 1) >= 1, "the keys ran");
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
            c.conn.execute_batch("UPDATE links SET ext = 250 WHERE file_id = 2").unwrap();
            c.conn.execute_batch("UPDATE meta SET value = 'older' WHERE key = 'held_exts'").unwrap();
        }
        lifecycle::mark_unheld_missing(&b.conn).unwrap();
        begin_marks(&a.conn, versions()).unwrap();
        assert!(run_to_end(&a, 2) >= 1, "the held step ran");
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
