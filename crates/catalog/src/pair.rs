//! Pairing, at the end of every scan of a root. The scan writes each file it finds by its
//! identity (`ScanWriter::record_file`, in the private `writers` module); a file the catalog has no row for gets a
//! fresh row, `unpaired`, and a row whose identity is another file's is displaced, `unpaired`. This module decides
//! what those rows are, in tiers:
//!
//! 1. **Same folder and name** on another volume: the file came back under a new identity (a renumbered volume), so
//!    its old row takes the new identity and keeps everything else.
//! 2. **Moved while closed**: the same file ID, size, mtime and extension on another volume whose files are all gone
//!    from this scan, and the same creation time where both rows have one. Only on a complete scan, since the old
//!    volume's files must have been looked for.
//! 3. **Replacement** (a save over the same name): a fresh row with no children takes the row of the file it replaced,
//!    which loses its content state and the rating the old file held, and keeps the user's rating. Only on a complete
//!    scan.
//!
//! The folders the scan did not list (unreadable ones, and the reparse folders it does not follow, with what is below
//! them) are out of every tier: their rows were not seen, so a row there is neither a candidate nor cleared, and the
//! rows paired are only those this scan saw (the walk's set, `temp.scan_seen`), which are in folders it listed. The rest of the root is
//! paired in full on a complete scan.
//!
//! A candidate counts when it matches exactly one row, every row counted (missing or not); several bind nothing and
//! are counted as ambiguous. A fresh row with children is never paired: pairing deletes it, and its children with it.
//!
//! Each tier runs over the fresh rows in batches of at most `SWEEP_BATCH` by id, each in a short write transaction of
//! its own, which reads its batch and runs the tier's queries inside it, so a decision sees the rows as they are (an
//! edit committed between two batches is part of that state), and no other writer waits behind the whole pass. The
//! last tier's batches also clear the rows nothing paired. A batch is a seek on the set's unpaired index, so each pass
//! reads each fresh row once, and a scan with nothing fresh reads nothing. The walk's lease keeps any other walk of the
//! root out meanwhile.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};

use pg_model::ids::FileId;
use pg_model::location::Location;
use pg_model::media::{Ext, Kind};
use pg_model::num::count_u64;
use pg_model::rules::PathRules;
use pg_span::{Class, Counts, TallyHandle};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::batch::background_transaction;
use crate::core::Catalog;
use crate::error::{Error, Result};
use crate::error::{at_most_one_row, one_row};
use crate::lease::HeldLease;
use crate::roots::ensure_seen;
use crate::scan_lease::ScanLease;
use crate::seen_count::SeenCount;
use crate::subtree::SkipCover;
use crate::types::{SWEEP_BATCH, Subtree, stored_location, under_params};

mod coverage;
pub use coverage::Coverage;

/// The ids a pairing keeps in RAM before it spills them to the outbox (3.5, `temp.pair_outbox`): one page of ids. A batch
/// adds at most one page of them, so the lists hold at most two pages between two spills.
pub(crate) const OUTBOX_SPILL: usize = SWEEP_BATCH;
/// The `kind` of an outbox row: a replaced row (its thumbnail is stale), or a fresh row a rebind or a replacement deleted.
const KIND_REPLACED: i64 = 0;
const KIND_DELETED: i64 = 1;

/// What the pairing did, for the scan's report.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pairing {
    /// Old rows that took the identity of a new row on another volume (tiers 1 and 2).
    pub rebound: u64,
    /// Rows that took the identity of the file that replaced them.
    pub replaced: u64,
    /// Fresh rows still unpaired at the end whose candidates, in some tier, were several: nothing was bound to them.
    pub ambiguous: u64,
    /// Unpaired rows with children, which no tier pairs; counted on every scan.
    pub unpaired_with_data: u64,
    /// The rows whose content state was reset: their thumbnails are deleted by the caller, after the commit. Past one page
    /// of ids (with `deleted_ids`), they move to the outbox, and [`Catalog::drain_pair_outbox`] hands them out instead.
    pub replaced_ids: Vec<FileId>,
    /// The temp files of queued writes that were dropped with a replacement: deleted by the caller, after the commit.
    pub temps: Vec<Location>,
    /// The fresh rows a rebind or a replacement deleted (their file is the old row's now): a thumbnail made for one is
    /// forgotten by the caller, after the commit (section 10, D14). Spilled with `replaced_ids` (see there).
    pub deleted_ids: Vec<FileId>,
    /// Whether a stop ended the pairing before its last page (3.2). The pages not reached are still fresh: the pairing is
    /// resumed by calling [`ScanLease::pair_after_scan_stoppable`] again on the same walk, and nothing else is counted
    /// meanwhile (the counts above are those of the pages that were reached, and the caller adds them up).
    pub stopped: bool,
}

impl Pairing {
    /// Adds what one committed batch did (`batch`) to the pairing so far.
    fn absorb(&mut self, batch: Pairing) {
        self.rebound = self.rebound.saturating_add(batch.rebound);
        self.replaced = self.replaced.saturating_add(batch.replaced);
        self.ambiguous = self.ambiguous.saturating_add(batch.ambiguous);
        self.replaced_ids.extend(batch.replaced_ids);
        self.temps.extend(batch.temps);
        self.deleted_ids.extend(batch.deleted_ids);
    }
}

/// A pairing that failed: its error, and what its batches committed before it (`done`). The committed batches' replaced
/// rows, temp files and deleted rows are the caller's to act on all the same: their thumbnails are stale, and the temp
/// paths are in no other list once the batch that dropped them has committed (section 5).
#[derive(Debug)]
pub struct PairingFailed {
    /// Why the pairing ended.
    pub error: Error,
    /// What the batches committed before the error did.
    pub done: Pairing,
}

/// A fresh row, as the pairing reads it: the new file, with its link (its only one: the walk made it with the file).
struct Fresh {
    id: i64,
    volume: i64,
    file_ref: i64,
    created: Option<i64>,
    /// The link's folder, name, extension, size and mtime.
    folder_id: i64,
    name: Vec<u8>,
    ext: Ext,
    kind: Kind,
    size: i64,
    mtime: i64,
    /// Its link's merged folder (`links.mid`), which the name lookups seek by (`links_mn`).
    mid: i64,
    /// The path key of its folder: the walk's skip set is judged by it (`SkipCover`).
    folder_key: Vec<u8>,
}

/// The inputs of a scan's pairing: the connection, the walk's lease (its scan, the folder it walks, the rules), the stop
/// flag checked before each page, and the page size (`SWEEP_BATCH`; a test's own). The pairing takes these rather than a
/// `ScanLease`, so this module does not depend on the catalog's `core`.
struct PairScan<'a> {
    conn: &'a Connection,
    held: HeldLease<'a>,
    /// The walk's count of the rows it marked in its set: the fresh total is read from it.
    seen: &'a SeenCount,
    /// Asked before each page whether the pairing stops (`true`: it does).
    stop: &'a (dyn Fn() -> bool + Sync),
    /// The fresh rows a page reads, and writes in one transaction.
    page: usize,
}

/// The pairing at the end of the scan of the lease's folder, over what `coverage` says the scan saw (the lease's
/// `ScanLease::pair_after_scan`), whose connection's walk count is `seen`. Tier 1 runs on any scan that reached this
/// point. Tier 2, the replacements and the clearing run when the walk was complete, since they need the tree to have been
/// looked through: they leave out the folders it skipped, whose rows were not seen, and pair only the fresh rows this
/// scan saw.
///
/// Each batch's transaction holds the lease first ([`crate::scan_lease::ScanLease::renew`]'s check): one that is gone (the folder
/// removed from the library, which took it) writes nothing, and the pairing ends with [`crate::error::Error::RootRemoved`]
/// or [`crate::error::Error::LeaseLost`]. A rebind or a replacement would otherwise bring a removed folder's rows back as
/// present. A pairing that fails returns what its committed batches did with its error ([`PairingFailed`]).
pub(crate) fn after_scan(
    conn: &Connection,
    held: HeldLease<'_>,
    coverage: Coverage<'_>,
    seen: &SeenCount,
) -> std::result::Result<Pairing, Box<PairingFailed>> {
    after_scan_stoppable(conn, held, coverage, seen, &|| false, SWEEP_BATCH)
}

/// [`after_scan`], stoppable (3.2): `stop` is checked before each page, and a stop returns the pairing so far with
/// [`Pairing::stopped`] set. The position (the tier and the last id its batches reached) is kept on the connection
/// (`temp.pair_cursor`) for as long as the walk's set lives, so calling this again on the same walk resumes it, and a
/// resumed pairing skips the ids up to that position within its tier.
pub(crate) fn after_scan_stoppable(
    conn: &Connection,
    held: HeldLease<'_>,
    coverage: Coverage<'_>,
    seen: &SeenCount,
    stop: &(dyn Fn() -> bool + Sync),
    page: usize,
) -> std::result::Result<Pairing, Box<PairingFailed>> {
    PairScan { conn, held, seen, stop, page }.pair_after_scan(coverage)
}

impl ScanLease<'_> {
    /// The pairing at the end of the scan of the lease's folder, over what `coverage` says the scan saw: the pass itself
    /// is `after_scan`, which is crate-private.
    pub fn pair_after_scan(&self, coverage: Coverage<'_>) -> std::result::Result<Pairing, Box<PairingFailed>> {
        after_scan(&self.conn, self.held(), coverage, &self.seen)
    }

    /// The pairing at the end of the scan of the lease's folder, stoppable: [`ScanLease::pair_after_scan`], with `stop`
    /// checked before each page. A stop returns what was done, with [`Pairing::stopped`] set, and the walk's lease and set
    /// stay as they are: calling this again on the same lease resumes the pairing where it stopped. A walk that is abandoned
    /// (its lease dropped, or another walk begun) loses the position with its set.
    pub fn pair_after_scan_stoppable(
        &self,
        coverage: Coverage<'_>,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> std::result::Result<Pairing, Box<PairingFailed>> {
        after_scan_stoppable(&self.conn, self.held(), coverage, &self.seen, stop, SWEEP_BATCH)
    }
}

impl PairScan<'_> {
    fn pair_after_scan(&self, coverage: Coverage<'_>) -> std::result::Result<Pairing, Box<PairingFailed>> {
        let mut out = Pairing::default();
        match self.pair_into(coverage, &mut out) {
            Ok(()) => Ok(out),
            Err(error) => Err(Box::new(PairingFailed { error, done: out })),
        }
    }

    /// Where a pairing of this walk resumes: the tier and the last id its batches reached (`temp.pair_cursor`), when that
    /// position is this walk's. `None`: a walk's first pairing.
    fn resume_point(&self) -> Result<Option<(i64, i64)>> {
        let row: Option<(i64, i64, i64)> = self
            .conn
            .prepare_cached("SELECT scan, tier, last_id FROM temp.pair_cursor WHERE id = 1")?
            .query_row([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        Ok(row.filter(|(scan, _, _)| *scan == self.held.scan.get()).map(|(_, tier, after)| (tier, after)))
    }

    /// [`PairScan::pair_after_scan`], into `out`: each batch's counts and ids join it once the batch has committed.
    fn pair_into(&self, coverage: Coverage<'_>, out: &mut Pairing) -> Result<()> {
        // The pass's span: its tiers are its children, and the write transactions they run roll up into its totals.
        let pass = pg_span::pg_span!(tracing::Level::INFO, "pass.rebind", pass = "rebind", tally_scope = true);
        let _pass = pass.enter();
        let held = self.held;
        let rules = held.rules;
        let conn = self.conn;
        ensure_seen(conn)?;
        let under = under_params(rules, held.root);
        // A row this scan saw was upserted in a folder it listed; one in a skipped folder is left out all the same. The
        // skipped folders are judged from the walk's skip list in RAM (`SkipCover`, O(log skips) a folder), not as a set
        // of folder ids that would grow with the folders under the skipped subtrees.
        let setup = pg_span::pg_span!(tracing::Level::DEBUG, "rebind.setup").entered();
        let skipped = SkipCover::new(rules, coverage.skipped);
        // The fresh rows this scan saw: the walk's own count of the unpaired rows it marked, read before the pairing changes
        // the set. Each tier's batches read them (the subtree and skip filters only lower what is read), so the tiers' spans
        // carry this as their total and the snapshot shows their progress against it.
        let fresh_total = self.seen.fresh();
        // Where this pairing starts: at its position when it resumes this walk's, else at the first tier, with no ambiguous
        // row noted yet. A tier starts at its first id, or at the position's id when the position is in that tier.
        let (resume_tier, resume_after) = match self.resume_point()? {
            Some(point) => point,
            None => {
                let _statement = pg_span::in_statement("DELETE FROM temp.pair_ambiguous (rebind.setup)");
                conn.execute_batch("DELETE FROM temp.pair_ambiguous")?;
                (1, i64::MIN)
            }
        };
        drop(setup);
        let start = |tier: i64| if resume_tier == tier { resume_after } else { i64::MIN };
        // Whether a stop ended a tier's pages: the later tiers are then not run, and the pairing returns with `stopped`.
        let mut paused;

        // Tier 1: the same folder and name, on another volume. Each tier has its own steps and its own span, which carries
        // the rows it found and changed and its transactions.
        let tier1 = pg_span::pg_span!(tracing::Level::INFO, "rebind.tier1", tally_scope = true);
        tier1.total(fresh_total);
        let steps1 = Steps::new(&tier1);
        let mut found1 = 0u64;
        let rebound1 = out.rebound;
        let tier1_entered = tier1.enter();
        let walk = PagedWalk { conn, held, under: &under, skipped: &skipped, stop: self.stop, page: self.page };
        paused = resume_tier <= 1
            && in_batches(walk, &steps1, out, 1, start(1), |tx, fresh, staged| {
                let mut same_name = tx.prepare_cached(SAME_NAME)?;
                let (mut queries, mut writes) = (steps1.query.batched(), steps1.write.batched());
                for f in fresh {
                    pg_span::tick();
                    let ids: Vec<i64> = {
                        let _query = queries.timer();
                        same_name
                            .query_map(
                                params![
                                    f.volume,
                                    f.file_ref,
                                    f.folder_id,
                                    f.name,
                                    f.size,
                                    f.mtime,
                                    f.created,
                                    f.id,
                                    f.mid
                                ],
                                |r| r.get(0),
                            )?
                            .collect::<rusqlite::Result<_>>()?
                    };
                    match ids.as_slice() {
                        [] => {}
                        [only] => {
                            let _write = writes.timer();
                            staged.deleted_ids.push(rebind(tx, *only, f)?);
                            staged.rebound += 1;
                        }
                        _ => {
                            found1 += 1;
                            note_ambiguous(tx, f.id)?;
                        }
                    }
                }
                Ok(())
            })?;
        drop(tier1_entered);
        steps1.close(
            &tier1,
            TierCounts { rebound: out.rebound.saturating_sub(rebound1), ambiguous_found: found1, ..Default::default() },
        );

        if coverage.complete {
            // Tier 2: the same file ID, size, mtime and extension, on a volume none of whose files this scan saw, in a
            // folder it did not skip. The volumes are read once, at the tier's first batch, not per candidate (a
            // volume's rows, per candidate, was a quadratic scan). The query binds the volumes this scan did not see,
            // so it seeks the identity index (volume, file_ref) once per such volume: there is no index on `file_ref`
            // alone. `seen` only grows in the tier (a rebind adds its volume), so the list read at the start is a
            // superset of the volumes still unseen, and the filter below drops the rest.
            let mut seen: Option<BTreeSet<i64>> = None;
            let mut unseen: Option<std::rc::Rc<Vec<rusqlite::types::Value>>> = None;
            let tier2 = pg_span::pg_span!(tracing::Level::INFO, "rebind.tier2", tally_scope = true);
            tier2.total(fresh_total);
            let steps2 = Steps::new(&tier2);
            let volumes = pg_span::tally_handle(&tier2, VOLUMES);
            let mut found2 = 0u64;
            let rebound2 = out.rebound;
            let tier2_entered = tier2.enter();
            paused = paused
                || (resume_tier <= 2
                    && in_batches(walk, &steps2, out, 2, start(2), |tx, fresh, staged| {
                        if seen.is_none() {
                            let _volumes = volumes.timer();
                            let found = seen_volumes(tx)?;
                            let others: Vec<rusqlite::types::Value> = all_volumes(tx)?
                                .into_iter()
                                .filter(|volume| !found.contains(volume))
                                .map(rusqlite::types::Value::Integer)
                                .collect();
                            unseen = Some(std::rc::Rc::new(others));
                            seen = Some(found);
                        }
                        let (Some(seen), Some(unseen)) = (seen.as_mut(), unseen.as_ref()) else { return Ok(()) };
                        if unseen.is_empty() {
                            // Every volume with files was seen by this scan: no file moved here from an unseen one.
                            return Ok(());
                        }
                        let mut moved = tx.prepare_cached(MOVED)?;
                        let (mut queries, mut writes) = (steps2.query.batched(), steps2.write.batched());
                        for f in fresh {
                            pg_span::tick();
                            // Each fresh row is unpaired when it is read (`fresh_rows`), and no rebind in the batch takes a
                            // fresh row: a candidate is an old row (the walk did not see it), and a rebind deletes only
                            // its own fresh row.
                            let query = queries.timer();
                            let candidates: Vec<(i64, i64, Vec<u8>)> = moved
                                .query_map(
                                    (
                                        &under.key,
                                        &under.upper,
                                        std::rc::Rc::clone(unseen),
                                        f.file_ref,
                                        f.size,
                                        f.mtime,
                                        f.ext.code(),
                                        f.created,
                                        f.id,
                                    ),
                                    |r| Ok((r.get(0)?, r.get(1)?, r.get(3)?)),
                                )?
                                .collect::<rusqlite::Result<_>>()?;
                            drop(query);
                            let ids: Vec<i64> = candidates
                                .into_iter()
                                .filter(|(_, volume, folder_key)| !seen.contains(volume) && !skipped.covers(folder_key))
                                .map(|(id, _, _)| id)
                                .collect();
                            match ids.as_slice() {
                                [] => {}
                                [only] => {
                                    let _write = writes.timer();
                                    staged.deleted_ids.push(rebind(tx, *only, f)?);
                                    // The rebound row is on this scan's volume now: seen, as a row this scan saw would be.
                                    seen.extend([f.volume]);
                                    staged.rebound += 1;
                                }
                                _ => {
                                    found2 += 1;
                                    note_ambiguous(tx, f.id)?;
                                }
                            }
                        }
                        Ok(())
                    })?);
            drop(tier2_entered);
            steps2.close(
                &tier2,
                TierCounts {
                    rebound: out.rebound.saturating_sub(rebound2),
                    ambiguous_found: found2,
                    ..Default::default()
                },
            );

            // Replacement: the file that took a name, in the same folder, with a changed or unknown creation time.
            // Candidates are rows displaced or still unpaired, or live rows this scan did not see. They are in the
            // fresh row's folder, which the scan listed.
            //
            // Then, in the same batch, the clearing: the fresh rows nothing paired, which have no children, are
            // genuinely new files, and stop being unpaired (outside the skipped folders, which no batch has). A fresh
            // row's fate is settled once this tier has looked at it, since no tier takes a row this scan saw as a
            // candidate (each asks for the rows the walk did not see), so clearing it here is clearing it after every
            // tier; an ambiguous row is counted as it is cleared, while it is still unpaired. Only the rows this scan
            // saw are cleared: an unpaired row it did not see is a file that is gone for now, and stays unpaired, so
            // the file coming back under its identity is paired with its row (and its data) rather than taken for a
            // new file. Displaced rows (no identity) stay as they are, as tombstones a later file can replace.
            let replace_clear = pg_span::pg_span!(tracing::Level::INFO, "rebind.replace_clear", tally_scope = true);
            replace_clear.total(fresh_total);
            let steps_r = Steps::new(&replace_clear);
            let mut found_r = 0u64;
            let replaced0 = out.replaced;
            let replace_entered = replace_clear.enter();
            paused = paused
                || (resume_tier <= 3
                    && in_batches(walk, &steps_r, out, 3, start(3), |tx, fresh, staged| {
                        let mut replaced_by = tx.prepare_cached(REPLACED_BY)?;
                        // The fresh rows this batch leaves unpaired. A replaced row is gone (its row took the file), so it is
                        // not among them. The clearing is one statement for the batch, after the matches.
                        let mut to_clear: Vec<i64> = Vec::new();
                        let (mut queries, mut writes) = (steps_r.query.batched(), steps_r.write.batched());
                        for f in fresh {
                            pg_span::tick();
                            let ids: Vec<i64> = {
                                let _query = queries.timer();
                                replaced_by
                                    .query_map(params![f.folder_id, f.name, f.id, f.created, f.mid], |r| r.get(0))?
                                    .collect::<rusqlite::Result<_>>()?
                            };
                            match ids.as_slice() {
                                [] => to_clear.push(f.id),
                                [only] => {
                                    let _write = writes.timer();
                                    staged.deleted_ids.push(replace(tx, rules, *only, f, &mut staged.temps)?);
                                    staged.replaced += 1;
                                    staged.replaced_ids.push(FileId::new(*only));
                                }
                                _ => {
                                    found_r += 1;
                                    note_ambiguous(tx, f.id)?;
                                    to_clear.push(f.id);
                                }
                            }
                        }
                        let json = serde_json::to_string(&to_clear).map_err(Error::bare)?;
                        // An ambiguous row is counted as it is cleared (while it is still unpaired): the rows this returns.
                        let clear = steps_r.clear.timer();
                        let cleared: Vec<i64> = tx
                    .prepare_cached(
                        "UPDATE files SET unpaired = 0 WHERE unpaired = 1 AND id IN (SELECT value FROM json_each(?1))
                         RETURNING id",
                    )?
                    .query_map([json], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                        drop(clear);
                        // Each cleared row that was noted as ambiguous is counted once, as it leaves the table.
                        for id in cleared {
                            let removed =
                                tx.prepare_cached("DELETE FROM temp.pair_ambiguous WHERE id = ?1")?.execute([id])?;
                            staged.ambiguous += count_u64(removed);
                        }
                        Ok(())
                    })?);
            drop(replace_entered);
            steps_r.close(
                &replace_clear,
                TierCounts {
                    replaced: out.replaced.saturating_sub(replaced0),
                    ambiguous_found: found_r,
                    ..Default::default()
                },
            );
        }

        if paused {
            out.stopped = true;
            return Ok(());
        }

        // The ambiguous rows not counted as they were cleared: all of them on a scan that was not complete, which
        // clears nothing; on a complete one, those that stopped being fresh between the tiers (a rating given
        // meanwhile, say), still unpaired.
        let tail = pg_span::pg_span!(tracing::Level::INFO, "rebind.ambiguous");
        let total: u64 = {
            let _tail = tail.enter();
            // One statement over the noted rows, in one snapshot: those still unpaired are counted now. Two counts of the
            // ambiguous set, named for the watchdog.
            let _statement = pg_span::in_statement("rebind.ambiguous count(*)");
            let (total, still): (u64, u64) = conn.query_row(
                "SELECT (SELECT count(*) FROM temp.pair_ambiguous),
                        (SELECT count(*) FROM temp.pair_ambiguous a JOIN files f ON f.id = a.id WHERE f.unpaired = 1)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            out.ambiguous += still;
            total
        };
        tail.items(total);
        drop(tail);

        let close = pg_span::pg_span!(tracing::Level::INFO, "rebind.close").entered();
        // The count reads the unpaired index (`files_unpaired`, `unpaired = 1`: the library's unpaired rows, which are few),
        // joined to the root's folders through their links by the folders' path key, so it is not a scan of the root's
        // files. Named for the watchdog all the same.
        out.unpaired_with_data = {
            let _statement = pg_span::in_statement("rebind.close count(*)");
            conn.query_row(
                concat!(
                    "SELECT count(*) FROM files INDEXED BY files_unpaired
                     WHERE files.unpaired = 1
                       AND EXISTS (SELECT 1 FROM links l JOIN folders ON folders.id = l.folder_id WHERE l.file_id = files.id
                                   AND folders.path_key >= ?1 AND (?2 IS NULL OR folders.path_key < ?2)) AND ",
                    has_children!()
                ),
                params![under.key, under.upper],
                |r| r.get::<_, u64>(0),
            )?
        };
        // The pairing is complete: its position and its ambiguous rows are done with.
        conn.execute_batch("DELETE FROM temp.pair_cursor; DELETE FROM temp.pair_ambiguous")?;
        drop(close);
        // The pass's counts are known only now: they are the pass's event, emitted while the pass is entered.
        pass.in_scope(|| {
            tracing::info!(
                rebound = out.rebound,
                replaced = out.replaced,
                ambiguous = out.ambiguous,
                unpaired_with_data = out.unpaired_with_data,
                "pass.rebind.counts"
            )
        });
        pass.items(out.rebound.saturating_add(out.replaced));
        Ok(())
    }
}

/// Notes a fresh row as ambiguous, in `temp.pair_ambiguous` (inside the batch's transaction, so a rolled-back batch notes
/// nothing): counted at the end, once each (3.2). The ambiguous rows are counted from the table at the end, so the count
/// of this insert is only checked ([`at_most_one_row`]).
fn note_ambiguous(tx: &Transaction<'_>, id: i64) -> Result<()> {
    let noted = tx.prepare_cached("INSERT OR IGNORE INTO temp.pair_ambiguous(id) VALUES (?1)")?.execute([id])?;
    at_most_one_row(noted, "a row noted as ambiguous")
}

/// Moves the replaced and deleted ids `out` holds to the outbox (`temp.pair_outbox`, 3.5) once they pass the spill threshold
/// ([`OUTBOX_SPILL`]): the lists are then empty, and [`Catalog::drain_pair_outbox`] hands the ids out a page at a time.
/// Below the threshold nothing moves. The rows go in one transaction on the temporary database, which takes no write lock
/// of the catalog. A row stays until a drain has handed its id out, so a thumbnail whose file went is not left behind.
fn spill_outbox(conn: &Connection, out: &mut Pairing) -> Result<()> {
    if out.replaced_ids.len() + out.deleted_ids.len() <= spill_threshold() {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    {
        // Each statement inserts one row or fails: its count is checked.
        let mut insert = tx.prepare_cached("INSERT INTO temp.pair_outbox(kind, id) VALUES (?1, ?2)")?;
        for id in &out.replaced_ids {
            one_row(insert.execute(params![KIND_REPLACED, id.get()])?, "a replaced row's outbox entry")?;
        }
        for id in &out.deleted_ids {
            one_row(insert.execute(params![KIND_DELETED, id.get()])?, "a deleted row's outbox entry")?;
        }
    }
    tx.commit()?;
    out.replaced_ids = Vec::new();
    out.deleted_ids = Vec::new();
    Ok(())
}

/// The threshold [`spill_outbox`] spills past: [`OUTBOX_SPILL`], or a test's lower one.
#[cfg(not(test))]
#[expect(
    clippy::cfg_not_test,
    reason = "a test lowers the threshold per thread (`fault::spill_at`), so only this build reads it"
)]
fn spill_threshold() -> usize {
    OUTBOX_SPILL
}

#[cfg(test)]
fn spill_threshold() -> usize {
    fault::spill_threshold()
}

impl Catalog {
    /// Hands out the outbox's ids (3.5) a page at a time, oldest first, to `forget` (the caller forgets their thumbnails, in
    /// the cache's own chunks). A page's rows are deleted once `forget` has returned for it, so a row is handed out until
    /// it has been acted on. `stop` is read before each page, as [`ScanLease::pair_after_scan_stoppable`] reads its own:
    /// a set flag returns `true` with the rest still in the outbox, for the next drain. Returns `false` when it ran to the
    /// end, with the outbox empty.
    pub fn drain_pair_outbox(&self, stop: &AtomicBool, forget: impl FnMut(&[FileId])) -> Result<bool> {
        drain_outbox_paged(&self.conn, stop, SWEEP_BATCH, forget)
    }
}

/// [`Catalog::drain_pair_outbox`], at `page` ids a page.
fn drain_outbox_paged(
    conn: &Connection,
    stop: &AtomicBool,
    page: usize,
    mut forget: impl FnMut(&[FileId]),
) -> Result<bool> {
    ensure_seen(conn)?;
    let limit = i64::try_from(page).unwrap_or(i64::MAX);
    loop {
        // The stop flag is read between pages: a page that began is handed out whole.
        if stop.load(Ordering::SeqCst) {
            return Ok(true);
        }
        let rows: Vec<(i64, i64)> = conn
            .prepare_cached("SELECT rowid, id FROM temp.pair_outbox ORDER BY rowid LIMIT ?1")?
            .query_map([limit], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        if rows.is_empty() {
            return Ok(false);
        }
        let ids: Vec<FileId> = rows.iter().map(|&(_, id)| FileId::new(id)).collect();
        forget(&ids);
        let mut delete = conn.prepare_cached("DELETE FROM temp.pair_outbox WHERE rowid = ?1")?;
        for (rowid, _) in rows {
            one_row(delete.execute([rowid])?, "a drained outbox row")?;
        }
        pg_span::tick();
    }
}

/// The batch-level steps, each exclusive on the pairing's thread: each batch's probe (outside any write transaction), its
/// read, its extension stamp, its position's write, its commit.
const PROBE: Class = Class::step("rebind.probe");
const READ: Class = Class::step("rebind.read");
const STAMP: Class = Class::step("rebind.stamp");
const COMMIT: Class = Class::step("rebind.commit");
/// The per-row steps: each fresh row's candidate query and its rebind or replacement, timed per row through a batched
/// tally (a local sum added every 1,024 rows and at the page's end), and each page's clearing.
const QUERY: Class = Class::step("rebind.query");
const WRITE: Class = Class::step("rebind.write");
const CLEAR: Class = Class::step("rebind.clear");
/// The volumes read once at tier 2's first batch.
const VOLUMES: Class = Class::step("rebind.volumes");

/// The steps of one tier's batches, each a tally of the tier's span: the probe that starts a batch outside any write
/// transaction, the batch's read (its count is the batches, its items the rows), the extension stamp, the candidate
/// queries, the rebinds and replacements, the clearing and the commit. The tiers' tallies are the tier span's own, so
/// [`Steps::close`] only puts the rows and the counts on the span; the rows read are the span's live items as each page
/// is read.
struct Steps {
    probe: TallyHandle,
    read: TallyHandle,
    stamp: TallyHandle,
    query: TallyHandle,
    write: TallyHandle,
    clear: TallyHandle,
    commit: TallyHandle,
    live: pg_span::Live,
}

impl Steps {
    /// The steps of the tier span `span`, which declares `tally_scope`.
    fn new(span: &tracing::Span) -> Steps {
        Steps {
            probe: pg_span::tally_handle(span, PROBE),
            read: pg_span::tally_handle(span, READ),
            stamp: pg_span::tally_handle(span, STAMP),
            query: pg_span::tally_handle(span, QUERY),
            write: pg_span::tally_handle(span, WRITE),
            clear: pg_span::tally_handle(span, CLEAR),
            commit: pg_span::tally_handle(span, COMMIT),
            live: pg_span::live(span),
        }
    }

    /// Closes a tier's span: the rows it read (its items), and its batches and `counts` as the tier's event, emitted inside
    /// the span (the counts are known only at its end). Its steps and transactions are already its tallies.
    fn close(&self, span: &tracing::Span, counts: TierCounts) {
        let (batches, rows) = self.read.totals().map_or((0, 0), |t| (t.count, t.items));
        span.items(rows);
        span.in_scope(|| {
            tracing::info!(
                batches,
                rebound = counts.rebound,
                replaced = counts.replaced,
                ambiguous_found = counts.ambiguous_found,
                "rebind.tier.closed"
            )
        });
    }
}

/// What one tier changed and found, as its span's counts ([`Steps::close`]).
#[derive(Default)]
struct TierCounts {
    rebound: u64,
    replaced: u64,
    ambiguous_found: u64,
}

/// What the pages of a pairing tier share: the connection and the lease its writes run under, the folder the walk covers and
/// the folders it skips, the stop flag, and the page size.
#[derive(Clone, Copy)]
struct PagedWalk<'a> {
    conn: &'a Connection,
    held: HeldLease<'a>,
    under: &'a Subtree,
    skipped: &'a SkipCover,
    stop: &'a (dyn Fn() -> bool + Sync),
    page: usize,
}

/// Run `tier` over the fresh rows of the root this scan saw ([`fresh_rows`]), outside the `skipped` folders, in pages of
/// `page` rows by id, from `after`: each page is read in a write transaction of its own, which holds the walk's lease
/// first (`held`), which the tier's queries and writes run in (and `meta.held_exts` is stamped in), and which commits before
/// the next. A row a page bound or cleared is gone from the next one's read, and an id below the last read is never read
/// again. A page's tier writes what it did into a pairing of its own, which joins `out` only once the page has committed: a
/// page rolled back adds nothing. The page's last id is saved as the position (`temp.pair_cursor`) in the same transaction,
/// and `stop` is read before each page: a set flag returns `true` (stopped) with the pages committed so far counted.
fn in_batches(
    walk: PagedWalk<'_>,
    steps: &Steps,
    out: &mut Pairing,
    tier_no: i64,
    mut after: i64,
    mut tier: impl FnMut(&Transaction<'_>, &[Fresh], &mut Pairing) -> Result<()>,
) -> Result<bool> {
    let PagedWalk { conn, held, under, skipped, stop, page } = walk;
    loop {
        pg_span::tick();
        // The stop is asked between pages: a page that began is committed whole, and the next one is not begun.
        if stop() {
            return Ok(true);
        }
        // A probe outside any write transaction: a root with no fresh row past `after` takes no write lock.
        let more = {
            let _probe = steps.probe.timer();
            let _span = pg_span::pg_span!(tracing::Level::DEBUG, "rebind.batch_probe").entered();
            !fresh_rows(conn, under, after, 1)?.is_empty()
        };
        if !more {
            return Ok(false);
        }
        // The batch's read: the write transaction begun (its wait for the lock included, and the WAL held under its
        // ceiling first) and its rows read.
        let mut reading = steps.read.timer();
        let tx = background_transaction(conn)?;
        held.hold(&tx)?;
        let batch = fresh_rows(&tx, under, after, page)?;
        reading.items(count_u64(batch.len()));
        drop(reading);
        steps.live.items(count_u64(batch.len()));
        let Some(last) = batch.last().map(|f| f.id) else { return Ok(false) };
        let read = batch.len();
        // A rebind or a replacement revives a row with the fresh row's extension, which this build holds.
        {
            let _stamp = steps.stamp.timer();
            crate::lifecycle::stamp_held_exts(&tx)?;
        }
        let batch: Vec<Fresh> = batch.into_iter().filter(|f| !skipped.covers(&f.folder_key)).collect();
        let mut staged = Pairing::default();
        tier(&tx, &batch, &mut staged)?;
        let commit = steps.commit.timer();
        // The position moves with the page, in its transaction: a stop after this commit resumes at `last`. The upsert
        // writes one row either way, which is checked.
        one_row(
            tx.prepare_cached(
                "INSERT INTO temp.pair_cursor(id, scan, tier, last_id) VALUES (1, ?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET scan = excluded.scan, tier = excluded.tier, last_id = excluded.last_id",
            )?
            .execute(params![held.scan.get(), tier_no, last])?,
            "the pairing's position",
        )?;
        #[cfg(test)]
        fault::after_batch()?;
        tx.commit()?;
        #[cfg(test)]
        fault::after_commit();
        out.absorb(staged);
        spill_outbox(conn, out)?;
        drop(commit);
        tracing::debug!(
            read = count_u64(read),
            tiered = count_u64(batch.len()),
            after = last,
            "rebind batch committed"
        );
        after = last;
    }
}

/// A test's failure of a pairing batch after its tier ran, before its commit: the batch rolls back, as one whose lease was
/// lost at its commit would.
#[cfg(test)]
mod fault {
    use std::cell::{Cell, RefCell};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::OUTBOX_SPILL;
    use crate::error::{Error, Result};

    thread_local! {
        /// The batches still to commit before the next one fails, when a test asked for a failure.
        static COMMITS_LEFT: Cell<Option<usize>> = const { Cell::new(None) };
        /// The batches still to commit before a test's stop flag is set, with the flag (`stop_after`).
        static STOP_AFTER: RefCell<Option<(usize, Arc<AtomicBool>)>> = const { RefCell::new(None) };
        /// The outbox's spill threshold, when a test lowers it (`spill_at`); [`OUTBOX_SPILL`] otherwise.
        static SPILL_AT: Cell<Option<usize>> = const { Cell::new(None) };
    }

    /// On this thread, the outbox spills past `ids` ids in the lists (the threshold of [`super::spill_threshold`]).
    pub(super) fn spill_at(ids: usize) {
        SPILL_AT.with(|s| s.set(Some(ids)));
    }

    /// The threshold this thread's pairings spill past.
    pub(super) fn spill_threshold() -> usize {
        SPILL_AT.with(|s| s.get()).unwrap_or(OUTBOX_SPILL)
    }

    /// On this thread, `stop` is set once `commits` pairing batches have committed (the last one included): the pages after
    /// it are not read.
    pub(super) fn stop_after(commits: usize, stop: Arc<AtomicBool>) {
        STOP_AFTER.with_borrow_mut(|s| *s = Some((commits, stop)));
    }

    /// Counts a committed batch against `stop_after`, and sets the flag when the count is reached.
    pub(super) fn after_commit() {
        STOP_AFTER.with_borrow_mut(|s| {
            let reached = match s.as_mut() {
                Some((left, _)) => {
                    *left = left.saturating_sub(1);
                    *left == 0
                }
                None => false,
            };
            if reached && let Some((_, stop)) = s.take() {
                stop.store(true, Ordering::SeqCst);
            }
        });
    }

    /// On this thread, the pairing batch after `commits` committed batches fails, and so does every one after it.
    pub(super) fn fail_after(commits: usize) {
        COMMITS_LEFT.with(|left| left.set(Some(commits)));
    }

    /// On this thread, no pairing batch fails.
    pub(super) fn clear() {
        COMMITS_LEFT.with(|left| left.set(None));
        STOP_AFTER.with_borrow_mut(|s| *s = None);
        SPILL_AT.with(|s| s.set(None));
    }

    /// The failure of this batch, if a test asked for one here.
    pub(super) fn after_batch() -> Result<()> {
        COMMITS_LEFT.with(|left| match left.get() {
            None => Ok(()),
            Some(0) => Err(Error::LeaseLost { root: "a test's failure".to_string() }),
            Some(n) => {
                left.set(Some(n.saturating_sub(1)));
                Ok(())
            }
        })
    }
}

/// The volumes of the files this scan saw: those of the rows in the walk's set.
fn seen_volumes(tx: &Transaction) -> Result<std::collections::BTreeSet<i64>> {
    // A statement over the walk's set and the files: a join the progress handler steps through, named for the watchdog.
    let _statement = pg_span::in_statement("seen_volumes");
    let mut stmt = tx.prepare(
        "SELECT DISTINCT files.volume FROM temp.scan_seen s JOIN files ON files.id = s.id WHERE files.volume IS NOT NULL",
    )?;
    Ok(stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
}

/// Tier 1's candidates: the files with a link at the fresh row's folder (`?3`) and name (`?4`, exact bytes) whose size and
/// mtime are the fresh row's, with its file ID on another volume, that the walk did not see. The name is sought in the
/// merged folder's name index (`links_mn`: `?9` the merged folder, both `missing` states, the name's key), then compared
/// exactly; unpinned, the planner took the folder index and read the whole folder for each probe.
const SAME_NAME: &str = concat!(
    "SELECT DISTINCT files.id FROM links l INDEXED BY links_mn JOIN files ON files.id = l.file_id
     WHERE l.mid = ?9 AND l.missing IN (0, 1) AND path_name_key(l.name) = path_name_key(?4)
       AND l.folder_id = ?3 AND l.name = ?4 AND l.size = ?5 AND l.mtime = ?6
       AND files.volume IS NOT NULL AND files.volume <> ?1 AND files.file_ref = ?2
       AND (files.created IS NULL OR ?7 IS NULL OR files.created = ?7)
       AND ",
    not_seen!(),
    " AND files.id <> ?8 ORDER BY files.id"
);

/// The replacement's candidates: the files with a link at the fresh row's folder (`?1`) under its exact name (`?2`) that
/// are displaced or unpaired and unseen, or whose link there is live and unseen, with a changed or unknown creation time.
/// Sought as [`SAME_NAME`] is, in `links_mn` (`?5` the merged folder).
const REPLACED_BY: &str = concat!(
    "SELECT DISTINCT files.id FROM links l INDEXED BY links_mn JOIN files ON files.id = l.file_id
     WHERE l.mid = ?5 AND l.missing IN (0, 1) AND path_name_key(l.name) = path_name_key(?2)
       AND l.folder_id = ?1 AND l.name = ?2 AND files.id <> ?3
       AND ((files.unpaired = 1 AND (files.volume IS NULL OR ",
    not_seen!(),
    ")) OR (l.missing = 0 AND files.volume IS NOT NULL AND ",
    not_seen!(),
    "))
       AND (files.created IS NULL OR ?4 IS NULL OR files.created <> ?4)
     ORDER BY files.id"
);

/// Tier 2's candidates: the files with the fresh row's file ID, size, mtime and extension (their link's, `file_link!`) on
/// the volumes this scan did not see (`?3`, a `rarray`), that the walk did not see either, under the root. A seek of the
/// identity index per volume. The subtree is tested per candidate through its link's folder (`link_folder_under_root!`):
/// this runs once per fresh row.
const MOVED: &str = concat!(
    "SELECT files.id, files.volume, l.folder_id, lf.path_key
     FROM files JOIN links l ON l.id = ",
    file_link!("files"),
    " ",
    link_folder_under_root!(),
    " WHERE files.volume IN rarray(?3) AND files.file_ref = ?4
     AND files.size = ?5 AND files.mtime = ?6 AND l.ext = ?7 AND (files.created IS NULL OR ?8 IS NULL OR files.created = ?8)
     AND ",
    not_seen!(),
    " AND files.id <> ?9 ORDER BY files.id"
);

/// Every volume with a file row, by an index seek per volume on the identity index (volume, file_ref): the cost is
/// O(volumes × log n), not a pass over the rows.
fn all_volumes(tx: &Transaction) -> Result<Vec<i64>> {
    let first: Option<i64> = tx.query_row("SELECT min(volume) FROM files", [], |r| r.get(0))?;
    let mut next = tx.prepare_cached("SELECT min(volume) FROM files WHERE volume > ?1")?;
    let mut volumes = Vec::new();
    let mut at = first;
    while let Some(volume) = at {
        volumes.push(volume);
        at = next.query_row([volume], |r| r.get(0))?;
    }
    Ok(volumes)
}

/// [`fresh_rows`]' statement: ?1 and ?2 the root's key range, ?3 the id to start after, ?4 the batch's size.
const FRESH_ROWS: &str = concat!(
    "SELECT files.id, files.volume, files.file_ref, files.created, l.folder_id, l.name, l.ext,
            files.kind, l.size, l.mtime, l.mid, lf.path_key
     FROM temp.scan_seen s CROSS JOIN files ON files.id = s.id JOIN links l ON l.id = ",
    file_link!("files"),
    " ",
    link_folder_under_root!(),
    " WHERE s.unpaired = 1 AND files.unpaired = 1 AND files.volume IS NOT NULL AND s.id > ?3
       AND NOT ",
    has_children!(),
    " ORDER BY s.id LIMIT ?4"
);

/// The fresh rows of the root that this scan saw (the walk's set, unpaired), with an identity and no children: the rows to
/// pair, the next batch of them, at most [`SWEEP_BATCH`] with an id after `after`, by id. A row with children is counted
/// by [`crate::scan_lease::ScanLease::pair_after_scan`] and left alone. A fresh row the scan did not see may be in a folder it did not list,
/// so it is not paired until a scan sees it.
///
/// Read from the set's unpaired index (`scan_seen_unpaired`): the scan's fresh rows in id order, so a batch is a seek from
/// `after` that stops at `limit` rows, and a scan's batches read each fresh row once. The root's folders filter what it
/// finds. The reads take no write lock, so a probe with a limit of one can run before a write transaction is opened.
///
/// `CROSS JOIN` keeps the set as the outer loop. With a plain `JOIN` the planner drove the query from the folder's
/// files and sorted every match for each batch: the cost grew with the square of the library (12.9 s for 85,071 rows
/// in 172 batches of 500, the batch size of that run, against 0.27 s with the set outside).
///
/// The root's subtree is tested per row through the link's folder (`link_folder_under_root!`), not with an `IN` list of
/// the root's folders, which SQLite built again on each of the statement's runs (two a batch): 42 ms a batch of 1,000
/// at 5M files in 29k folders, against 1.7 ms (`docs/plans/FAST_FIRST_IMPORT_PLAN.md`, Results).
fn fresh_rows(conn: &Connection, under: &Subtree, after: i64, limit: usize) -> Result<Vec<Fresh>> {
    let mut stmt = conn.prepare_cached(FRESH_ROWS)?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let rows = stmt
        .query_map(params![under.key, under.upper, after, limit], |r| {
            Ok(Fresh {
                id: r.get(0)?,
                volume: r.get(1)?,
                file_ref: r.get(2)?,
                created: r.get(3)?,
                folder_id: r.get(4)?,
                name: r.get(5)?,
                ext: crate::types::ext_at(r, 6)?,
                kind: crate::types::kind_at(r, 7)?,
                size: r.get(8)?,
                mtime: r.get(9)?,
                mid: r.get(10)?,
                folder_key: r.get(11)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Give the old row `id` the identity and the place of the fresh row `from`, which is deleted: the old row keeps its
/// id, ratings, rotation, analysis and content. The fresh row's id, which is gone (its thumbnail is the caller's to forget).
fn rebind(tx: &Transaction, id: i64, from: &Fresh) -> Result<FileId> {
    let others = forget_fresh(tx, from)?;
    take_identity(tx, REBIND, id, from, &others)?;
    Ok(FileId::new(from.id))
}

/// A present link of a fresh row other than the one the pairing takes the place of (`Fresh`'s): another name of the new
/// file the walk listed (a hard link), which the old row takes too ([`take_names`]).
struct OtherName {
    folder_id: i64,
    mid: i64,
    name: Vec<u8>,
    ext: i64,
    size: i64,
    mtime: i64,
    created: Option<i64>,
}

/// The fresh row `from` goes, with its links (the cascade), out of the walk's sets: its file is the old row's now.
/// Returns its other names (its present links but the one at `from`'s place), which the old row takes once it has the
/// identity: until then it may have none, and a row with no identity has no present link.
fn forget_fresh(tx: &Transaction, from: &Fresh) -> Result<Vec<OtherName>> {
    let others = tx
        .prepare_cached(
            "SELECT folder_id, mid, name, ext, size, mtime, created FROM links
             WHERE file_id = ?1 AND missing = 0 AND NOT (folder_id = ?2 AND name = ?3) ORDER BY id",
        )?
        .query_map(params![from.id, from.folder_id, from.name], |r| {
            Ok(OtherName {
                folder_id: r.get(0)?,
                mid: r.get(1)?,
                name: r.get(2)?,
                ext: r.get(3)?,
                size: r.get(4)?,
                mtime: r.get(5)?,
                created: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // The fresh row's links leave the walk's set with it: how many there were is logged (a fresh row may have none).
    let unlinked = tx
        .execute("DELETE FROM temp.scan_seen_links WHERE id IN (SELECT id FROM links WHERE file_id = ?1)", [from.id])?;
    tracing::debug!(file = from.id, unlinked, "a fresh row's links leave the walk's set");
    one_row(
        tx.execute("DELETE FROM files WHERE id = ?1", [from.id])?,
        "the fresh row a rebind or a replacement deletes",
    )?;
    one_row(
        tx.execute("DELETE FROM temp.scan_seen WHERE id = ?1", [from.id])?,
        "the fresh row's mark in the walk's set",
    )?;
    Ok(others)
}

/// The old row `id` takes the fresh row's other names (`others`), each seen by the walk: its own link at the name's
/// folder and name when it has one (the entry keeps its id, with the listing's values), else a new link.
fn take_names(tx: &Transaction, id: i64, others: &[OtherName]) -> Result<()> {
    for other in others {
        let kept: Option<i64> = tx
            .prepare_cached(
                "UPDATE links SET mid = ?3, ext = ?4, size = ?5, mtime = ?6, created = coalesce(?7, created), missing = 0
                 WHERE id = (SELECT id FROM links WHERE file_id = ?1 AND folder_id = ?2 AND name = ?8
                             ORDER BY missing LIMIT 1)
                 RETURNING id",
            )?
            .query_row(
                params![id, other.folder_id, other.mid, other.ext, other.size, other.mtime, other.created, other.name],
                |r| r.get(0),
            )
            .optional()?;
        let link = match kept {
            Some(link) => link,
            None => {
                let change: i64 = tx.query_row(concat!(next_seq!(), " RETURNING value"), [], |r| r.get(0))?;
                tx.prepare_cached(
                    "INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, created, missing, changed)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9) RETURNING id",
                )?
                .query_row(
                    params![
                        id,
                        other.folder_id,
                        other.mid,
                        other.name,
                        other.ext,
                        other.size,
                        other.mtime,
                        other.created,
                        change
                    ],
                    |r| r.get(0),
                )?
            }
        };
        // Marked in the walk's set, once: 1 when it was marked now, 0 when it was marked already.
        at_most_one_row(
            tx.execute("INSERT OR IGNORE INTO temp.scan_seen_links(id) VALUES (?1)", [link])?,
            "a link marked in the walk's set",
        )?;
    }
    Ok(())
}

/// The row `?1` takes the identity of a new file: its volume, reference, creation time (`created`: kept when the new file
/// has none, or the new file's) and kind, and is paired. `reset` is what else the take resets (a replacement's rotation).
/// Its place is `TAKE_PLACE`'s.
macro_rules! take_identity {
    ($created:literal, $reset:literal) => {
        concat!(
            "UPDATE files SET volume = ?2, file_ref = ?3, created = ",
            $created,
            ", kind = ?5, unpaired = 0",
            $reset,
            " WHERE id = ?1"
        )
    };
}

/// [`rebind`]'s take: the old row keeps its creation time when the fresh one has none, and its rotation.
const REBIND: &str = take_identity!("coalesce(?4, created)", "");
/// [`replace`]'s take: the new file's creation time, and no rotation (the old file's turns are not the new one's).
const REPLACE: &str = take_identity!("?4", ", turns = 0");

/// The place of a new file, taken by the old row `?1`: its link at the new file's folder (`?2`) and name (`?4`) if it has
/// one (tier 1, a replacement), else the link it is read through, moved there (tier 2, a file moved while closed). The
/// link is present, with the new link's values; the file's values and presence follow it (`links_file_updated`).
/// Returns the link.
const TAKE_PLACE: &str = "UPDATE links SET folder_id = ?2, mid = ?3, name = ?4, ext = ?5, size = ?6, mtime = ?7,
        created = coalesce(?8, created), missing = 0
     WHERE id = coalesce((SELECT id FROM links WHERE file_id = ?1 AND folder_id = ?2 AND name = ?4 ORDER BY missing LIMIT 1),
                         (SELECT id FROM links WHERE file_id = ?1 ORDER BY missing, id LIMIT 1))
     RETURNING id";

/// Runs `sql` (a take of [`take_identity!`]) for the row `id` and the fresh row `from`, moves its place (`TAKE_PLACE`),
/// and gives it the fresh row's other names (`others`, [`take_names`]). The taken row and its links are seen by the
/// walk, and the row is paired (`unpaired = 0`), so it joins the walk's set as paired.
fn take_identity(tx: &Transaction, sql: &str, id: i64, from: &Fresh, others: &[OtherName]) -> Result<()> {
    let _tag = pg_dbfile::write_tag("pair.identity");
    one_row(
        tx.execute(sql, params![id, from.volume, from.file_ref, from.created, from.kind.code()])?,
        "the row taking a fresh row's identity",
    )?;
    let link: i64 = tx.query_row(
        TAKE_PLACE,
        params![id, from.folder_id, from.mid, from.name, from.ext.code(), from.size, from.mtime, from.created],
        |r| r.get(0),
    )?;
    // Marked in the walk's set, once each: 1 when marked now, 0 when marked already.
    at_most_one_row(
        tx.execute("INSERT OR IGNORE INTO temp.scan_seen(id, unpaired) VALUES (?1, 0)", [id])?,
        "a taken row marked in the walk's set",
    )?;
    at_most_one_row(
        tx.execute("INSERT OR IGNORE INTO temp.scan_seen_links(id) VALUES (?1)", [link])?,
        "a taken link marked in the walk's set",
    )?;
    take_names(tx, id, others)
}

/// Give the replaced row `id` the identity of the new file `from` (deleted), and reset what was made from the old file:
/// the rotation and its queued turns, the analysis and what hangs off it, the file's own rating (`file_ratings`), and
/// the verdict and the fix mark, which judge the old photo (a kept reject would hide the new one). The rating row is
/// kept: it is also in the file (decision 4). The queued ratings stay, without their temp files, which hold the old
/// file's bytes; the rating row's `value` is written again from the new file. The temp files to delete go to `temps`.
/// The fresh row's id, which is gone.
fn replace(tx: &Transaction, rules: PathRules, id: i64, from: &Fresh, temps: &mut Vec<Location>) -> Result<FileId> {
    {
        let mut stmt = tx.prepare(
            "SELECT v.serial, w.temp FROM file_writes w JOIN volumes v ON v.id = w.temp_volume
             WHERE w.file_id = ?1 AND w.temp IS NOT NULL",
        )?;
        for row in stmt.query_map([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))? {
            let (serial, bytes) = row?;
            temps.push(stored_location(rules, serial, &bytes)?);
        }
    }
    // What the old file left behind: each statement clears the old row's dependents, of which there may be none, so the
    // rows cleared are summed and logged rather than required.
    let cleared = tx.execute(
        concat!("DELETE FROM file_writes WHERE file_id = ?1 AND kind = '", pg_model::write_rotation!(), "'"),
        [id],
    )? + tx.execute(
        concat!(
            "UPDATE file_writes SET temp = NULL, temp_volume = NULL, temp_value = NULL WHERE file_id = ?1 AND kind = '",
            pg_model::write_rating!(),
            "'"
        ),
        [id],
    )? + tx.execute("DELETE FROM file_ratings WHERE file_id = ?1", [id])?
        + tx.execute("DELETE FROM analysis WHERE file_id = ?1", [id])?
        + tx.execute("DELETE FROM border_sides WHERE file_id = ?1", [id])?
        + tx.execute("DELETE FROM border_marks WHERE file_id = ?1", [id])?
        + tx.execute("DELETE FROM pdq_pairs WHERE a = ?1 OR b = ?1", [id])?
        // Another file's content now: what failed on the old one is not known to fail (the file's own trigger misses a
        // replacement with the same size, time and turn).
        + tx.execute("DELETE FROM file_failures WHERE file_id = ?1", [id])?;
    tracing::debug!(file = id, cleared, "a replaced file's dependents are cleared");
    // The verdict and the fix mark are only in the catalog, so a replacement drops them (logged at info, not shown).
    let marks = tx.execute("DELETE FROM verdicts WHERE file_id = ?1", [id])?
        + tx.execute("DELETE FROM fixes WHERE file_id = ?1", [id])?;
    if marks > 0 {
        tracing::info!(file = id, marks, "a replaced file's verdict and fix mark are dropped");
    }
    let others = forget_fresh(tx, from)?;
    take_identity(tx, REPLACE, id, from, &others)?;
    Ok(FileId::new(from.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use crate::browse::fixtures::{spelled, under_both_rules};
    use crate::test_support::lease;
    use crate::transaction::write_transaction;
    use crate::types::skipped_folders;
    use crate::{Catalog, Recorded, ScannedFile, Versions};
    use pg_model::ids::FileIdentity;
    use pg_model::ids::ScanId;
    use pg_model::media::Ext;
    use pg_model::name::Name;
    use pg_model::rules::PathRules;
    use pg_model::verdict::Verdict;

    fn p(rules: PathRules, text: &str) -> Location {
        crate::test_support::p(rules, text)
    }

    fn catalog(rules: PathRules) -> Catalog {
        Catalog::prepare(std::path::Path::new(":memory:"), Versions::current(), rules).unwrap()
    }

    /// A walk of D:\x begun, its lease kept (`test_support::begin`: the tests begin walks one after another). A first
    /// walk settles its new rows: D:\x holds no link.
    fn begin(c: &mut Catalog) -> ScanId {
        let rules = c.rules();
        crate::test_support::begin(c, &p(rules, r"D:\x"))
    }

    /// [`begin`], with the new rows left to the pairing even on a first walk (`test_support::begin_unsettled`).
    fn begin_unsettled(c: &mut Catalog) -> ScanId {
        let rules = c.rules();
        crate::test_support::begin_unsettled(c, &p(rules, r"D:\x"))
    }

    /// The facts of one scanned file: its volume and file identity, its name, its size and its creation time.
    struct Found<'a> {
        volume: u64,
        file: u64,
        name: &'a str,
        size: u64,
        created: Option<i64>,
    }

    /// The scanner finding a file in D:\x with this identity, name, size and creation time (mtime 100). The tests that set
    /// a file up check the rows the pairing leaves, not what the scan recorded: [`recorded`] returns that.
    fn found(c: &mut Catalog, scan: ScanId, volume: u64, file: u64, name: &str, size: u64, created: Option<i64>) {
        found_in(c, scan, r"D:\x", Found { volume, file, name, size, created });
    }

    /// [`found`], which returns what the scan recorded for the file (`Recorded::Same` or `Recorded::Changed`).
    fn recorded(
        c: &mut Catalog,
        scan: ScanId,
        volume: u64,
        file: u64,
        name: &str,
        size: u64,
        created: Option<i64>,
    ) -> Recorded {
        recorded_in(c, scan, r"D:\x", Found { volume, file, name, size, created })
    }

    /// [`found`], in the folder `folder` of the root D:\x.
    fn found_in(c: &mut Catalog, scan: ScanId, folder: &str, what: Found<'_>) {
        // Setup: what the record was (new, or the file it was) is the walk's business, not the pairing's, so it is logged.
        let recorded = recorded_in(c, scan, folder, what);
        tracing::debug!(?recorded, folder, "pair.test.found");
    }

    /// [`recorded`], in the folder `folder` of the root D:\x.
    fn recorded_in(c: &mut Catalog, scan: ScanId, folder: &str, what: Found<'_>) -> Recorded {
        let rules = c.rules();
        let identity = FileIdentity::new(what.volume, what.file);
        let prior = crate::test_support::listed(c, &p(rules, folder), &[(identity, what.name)]).remove(0);
        let tx = c.tx().unwrap();
        let mut writer = tx.scan_writer(scan, &p(rules, r"D:\x")).unwrap();
        let folder = writer.folder(&p(rules, folder)).unwrap();
        let ext = Ext::of_name(what.name).unwrap();
        let name = Name::from(what.name);
        let file =
            ScannedFile { identity, name: &name, ext, size: what.size, mtime: 100, created: what.created, prior };
        let recorded = writer.record_file(&folder, &file, &mut crate::test_support::left).unwrap();
        drop(writer);
        tx.commit().unwrap();
        recorded
    }

    /// The pairing of a scan of D:\x that skipped no folder, `complete` or stopped.
    fn pair(c: &mut Catalog, scan: ScanId, complete: bool) -> Pairing {
        let rules = c.rules();
        lease(c, scan, &p(rules, r"D:\x")).pair_after_scan(Coverage { complete, skipped: &[] }).unwrap()
    }

    /// The pairing of a complete scan of D:\x that did not list `skipped` (the folders' texts).
    fn pair_skipping(c: &mut Catalog, scan: ScanId, skipped: &[&str]) -> Pairing {
        let rules = c.rules();
        let skipped: Vec<crate::types::Skip> = skipped
            .iter()
            .map(|text| crate::types::Skip { location: p(rules, text), reason: crate::types::SkipReason::Unreadable })
            .collect();
        lease(c, scan, &p(rules, r"D:\x")).pair_after_scan(Coverage { complete: true, skipped: &skipped }).unwrap()
    }

    fn count(c: &Catalog) -> i64 {
        c.conn.query_row("SELECT count(*) FROM files", [], |r| r.get(0)).unwrap()
    }

    /// The id of the row with this identity.
    fn id_of(c: &Catalog, volume: i64, file_ref: i64) -> i64 {
        c.conn
            .query_row(
                "SELECT id FROM files WHERE volume = (SELECT id FROM volumes WHERE serial = ?1) AND file_ref = ?2",
                [volume, file_ref],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// The pairing's spans follow the span rule: the pass is `pass.rebind`, and its steps are `rebind.<step>` (the
    /// per-batch probe too, `rebind.batch_probe`), all emitted from this module, as a capture of one pairing records them.
    /// The pass carries its pass name; the counts it made, and each tier's batches, are events inside their spans.
    #[test]
    fn the_pairing_spans_are_named_by_the_span_rule() {
        let rules = PathRules::Windows;
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        let (_, records) = pg_testkit::capture(|| pair(&mut c, first, true));
        let module = module_path!().trim_end_matches("::tests");
        let closed: Vec<&pg_testkit::Captured> =
            records.iter().filter(|r| r.kind == pg_testkit::Kind::Close && r.target == module).collect();
        let names: Vec<&str> = closed.iter().map(|r| r.name.as_str()).collect();
        assert!(names.contains(&"pass.rebind"), "{names:?}");
        assert!(names.contains(&"rebind.tier1"), "{names:?}");
        assert!(names.iter().all(|n| *n == "pass.rebind" || n.starts_with("rebind.")), "{names:?}");
        let pass = closed.iter().find(|r| r.name == "pass.rebind").expect("the pass closes");
        assert_eq!(pass.field("pass"), Some("rebind"));
        // The counts are known only at the pass's end, so they are an event inside the pass, not fields of its span.
        let events: Vec<&pg_testkit::Captured> =
            records.iter().filter(|r| r.kind == pg_testkit::Kind::Event && r.target == module).collect();
        let counts = events.iter().find(|r| r.field("unpaired_with_data").is_some()).expect("the pass's counts event");
        assert!(counts.field("rebound").is_some(), "{:?}", counts.fields);
        let tier1 = closed.iter().find(|r| r.name == "rebind.tier1").expect("tier 1 closes");
        assert!(tier1.field("batches").is_none(), "a tier's batches are its event: {:?}", tier1.fields);
        assert!(events.iter().any(|r| r.field("batches").is_some()), "a tier's batches are an event");
    }

    /// A pairing that fails after some batches committed returns what they did with its error (section 5): here tier 1's
    /// rebind (its batch committed, so its deleted fresh row is in the result, D14), and not the replacement, whose batch
    /// rolled back. The catalog agrees: the rebind is in, the old row was not replaced.
    #[test]
    fn a_failed_pairing_returns_what_its_committed_batches_did() {
        let rules = PathRules::Windows;
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        found(&mut c, first, 1, 8, "b.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let old_b = id_of(&c, 1, 8);
        // a.jpg's volume renumbered (tier 1 rebinds it); b.jpg saved over (the replacement takes it).
        let second = begin(&mut c);
        found(&mut c, second, 2, 7, "a.jpg", 10, Some(5));
        found(&mut c, second, 1, 9, "b.jpg", 12, Some(6));
        let fresh_a = id_of(&c, 2, 7);
        // Tier 1's batch and tier 2's commit; the replacement's batch fails.
        fault::fail_after(2);
        let failed = lease(&mut c, second, &p(rules, r"D:\x"))
            .pair_after_scan(Coverage { complete: true, skipped: &[] })
            .expect_err("the replacement's batch fails");
        fault::clear();
        assert!(matches!(failed.error, Error::LeaseLost { .. }), "{:?}", failed.error);
        let done = failed.done;
        assert_eq!((done.rebound, done.replaced), (1, 0), "{done:?}");
        assert_eq!(done.deleted_ids, vec![FileId::new(fresh_a)]);
        assert!(done.replaced_ids.is_empty() && done.temps.is_empty(), "{done:?}");
        let b_ref: i64 = c.conn.query_row("SELECT file_ref FROM files WHERE id = ?1", [old_b], |r| r.get(0)).unwrap();
        assert_eq!(b_ref, 8, "the replacement rolled back");
    }

    /// A file with two names (hard links) found again under a new identity keeps both names: the old row takes the
    /// fresh row's other name too, not only the one its pairing matched. A name the old row has is its own link, which
    /// keeps its id (the entry stays); a name it lacks is a new link of it.
    #[test]
    fn a_rebound_file_keeps_every_name_the_walk_listed() {
        let rules = PathRules::Windows;
        let mut c = catalog(rules);
        let links = |c: &Catalog| -> Vec<(i64, i64, String)> {
            let mut stmt = c
                .conn
                .prepare("SELECT id, file_id, CAST(name AS TEXT) FROM links WHERE missing = 0 ORDER BY name")
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect()
        };
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let old = id_of(&c, 1, 7);
        let old_a = links(&c).first().map(|l| l.0).unwrap();
        // The volume renumbered, and the file has a second name now: the old row takes both.
        let second = begin(&mut c);
        found(&mut c, second, 2, 7, "a.jpg", 10, Some(5));
        found(&mut c, second, 2, 7, "b.jpg", 10, Some(5));
        assert_eq!(pair(&mut c, second, true).rebound, 1);
        let after = links(&c);
        assert_eq!(count(&c), 1, "one file: {after:?}");
        assert_eq!(after.first(), Some(&(old_a, old, "a.jpg".to_string())), "a.jpg keeps its entry: {after:?}");
        assert_eq!(
            after.get(1).map(|l| (l.1, l.2.as_str())),
            Some((old, "b.jpg")),
            "b.jpg is the old row's: {after:?}"
        );
        let old_b = after.get(1).map(|l| l.0).unwrap();
        // Renumbered again with both names: each keeps its entry.
        let third = begin(&mut c);
        found(&mut c, third, 3, 7, "a.jpg", 10, Some(5));
        found(&mut c, third, 3, 7, "b.jpg", 10, Some(5));
        assert_eq!(pair(&mut c, third, true).rebound, 1);
        assert_eq!(
            links(&c),
            [(old_a, old, "a.jpg".to_string()), (old_b, old, "b.jpg".to_string())],
            "both names keep their entries"
        );
        let seen: i64 = c
            .conn
            .query_row("SELECT count(*) FROM temp.scan_seen_links WHERE id IN (?1, ?2)", [old_a, old_b], |r| r.get(0))
            .unwrap();
        assert_eq!(seen, 2, "both are seen by the walk, so its sweep keeps them");
    }

    /// A rebind and a replacement name the fresh rows they deleted (D14), so their thumbnails can be forgotten.
    #[test]
    fn a_rebind_and_a_replacement_name_the_fresh_rows_they_delete() {
        let rules = PathRules::Windows;
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        found(&mut c, first, 1, 8, "b.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let second = begin(&mut c);
        found(&mut c, second, 2, 7, "a.jpg", 10, Some(5));
        found(&mut c, second, 1, 9, "b.jpg", 12, Some(6));
        let (fresh_a, fresh_b) = (id_of(&c, 2, 7), id_of(&c, 1, 9));
        let paired = pair(&mut c, second, true);
        assert_eq!((paired.rebound, paired.replaced), (1, 1));
        assert_eq!(paired.deleted_ids, vec![FileId::new(fresh_a), FileId::new(fresh_b)]);
    }

    /// The same two files, with the outbox's threshold lowered to one id (3.5): the replacement's ids spill, so the pairing
    /// keeps none in its lists, and the drain hands them out in the order they were spilled (the replaced row, then the
    /// fresh rows the rebind and the replacement deleted).
    #[test]
    fn a_pairing_past_one_page_spills_its_ids_and_the_drain_hands_them_out() {
        let rules = PathRules::Windows;
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        found(&mut c, first, 1, 8, "b.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let old_b = id_of(&c, 1, 8);
        let second = begin(&mut c);
        found(&mut c, second, 2, 7, "a.jpg", 10, Some(5));
        found(&mut c, second, 1, 9, "b.jpg", 12, Some(6));
        let (fresh_a, fresh_b) = (id_of(&c, 2, 7), id_of(&c, 1, 9));
        fault::spill_at(1);
        let paired = pair(&mut c, second, true);
        fault::clear();
        assert_eq!((paired.rebound, paired.replaced), (1, 1));
        assert!(paired.replaced_ids.is_empty() && paired.deleted_ids.is_empty(), "{paired:?}");
        let never = AtomicBool::new(false);
        let mut handed: Vec<FileId> = Vec::new();
        let stopped = c.drain_pair_outbox(&never, |page| handed.extend_from_slice(page)).unwrap();
        assert!(!stopped);
        assert_eq!(handed, vec![FileId::new(old_b), FileId::new(fresh_a), FileId::new(fresh_b)]);
        let left: i64 = c.conn.query_row("SELECT count(*) FROM temp.pair_outbox", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0, "the drain deletes the rows it handed out");
    }

    /// The drain's stop is read between pages (as the pairing's is): a stop after the first page leaves the rest in the
    /// outbox, and the next drain hands out what is left, in order.
    #[test]
    fn a_drain_stopped_between_pages_hands_out_the_rest_on_the_next() {
        let rules = PathRules::Windows;
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        found(&mut c, first, 1, 8, "b.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let old_b = id_of(&c, 1, 8);
        let second = begin(&mut c);
        found(&mut c, second, 2, 7, "a.jpg", 10, Some(5));
        found(&mut c, second, 1, 9, "b.jpg", 12, Some(6));
        let (fresh_a, fresh_b) = (id_of(&c, 2, 7), id_of(&c, 1, 9));
        fault::spill_at(1);
        assert!(!pair(&mut c, second, true).stopped, "a pairing nothing stops runs to its end");
        fault::clear();
        let stop = AtomicBool::new(false);
        let mut pages: Vec<Vec<FileId>> = Vec::new();
        let stopped = drain_outbox_paged(&c.conn, &stop, 1, |page| {
            pages.push(page.to_vec());
            stop.store(true, Ordering::SeqCst);
        })
        .unwrap();
        assert!(stopped, "the stop is read before the second page");
        assert_eq!(pages, vec![vec![FileId::new(old_b)]]);
        stop.store(false, Ordering::SeqCst);
        let stopped = drain_outbox_paged(&c.conn, &stop, 1, |page| pages.push(page.to_vec())).unwrap();
        assert!(!stopped);
        assert_eq!(
            pages,
            vec![vec![FileId::new(old_b)], vec![FileId::new(fresh_a)], vec![FileId::new(fresh_b)]],
            "one page of one id each, in the order they were spilled"
        );
    }

    /// The rebind's batches tick the thread's pulse: two new files (two fresh rows, read in one batch, then the batch
    /// after it, which finds none) move it at least twice.
    #[test]
    fn the_rebind_batches_move_the_pulse() {
        let rules = PathRules::Windows;
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        found(&mut c, first, 1, 8, "b.jpg", 10, Some(5));
        let pulse = pg_span::current().expect("the test thread has a pulse");
        let before = pulse.loop_progress();
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        assert!(pulse.loop_progress() >= before + 2, "{} -> {}", before, pulse.loop_progress());
    }

    // The pairing works in batches of at most `SWEEP_BATCH` fresh rows, each a write transaction of its own, so no
    // other writer waits for the whole pass: 2 500 new files take at least three.
    #[test]
    fn the_pairing_writes_in_short_batches() {
        const FILES: i64 = 2500;
        let rules = PathRules::Posix;
        let mut c = catalog(rules);
        let scan = begin(&mut c);
        crate::fixture::state::add_folder(&c, 1, &spelled(rules, r"D:\x")).unwrap();
        // Volume 1 (serial 1): the POSIX test root's, which the folder interned first.
        c.conn.execute_batch("INSERT OR IGNORE INTO volumes(id, serial) VALUES (1, 1)").unwrap();
        assert_eq!(
            c.conn
                .execute(
                    "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
                     INSERT INTO files(id, volume, file_ref, kind, size, mtime, missing, turns, unpaired, pending, seq, changed,
                                       content_gen)
                     SELECT i, 1, i, ?3, 10, 100, 0, 0, 1, 1, 0, 0, 1 FROM n",
                    params![FILES, Ext::of("jpg").unwrap().code(), Kind::Image.code()],
                )
                .unwrap(),
            usize::try_from(FILES).unwrap()
        );
        assert_eq!(
            c.conn
                .execute(
                    "INSERT INTO links(id, file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                     SELECT id, id, 1, (SELECT mid FROM folders WHERE id = 1), CAST(id || '.jpg' AS BLOB), ?1, 10, 100, 0, 0
                     FROM files",
                    [Ext::of("jpg").unwrap().code()],
                )
                .unwrap(),
            usize::try_from(FILES).unwrap()
        );
        // The walk saw every row (its set, marked through the lease, as a listing marks them, so the count is kept).
        let ids: Vec<crate::SeenRow> = c
            .conn
            .prepare("SELECT id, file_id FROM links")
            .unwrap()
            .query_map([], |r| Ok(crate::SeenRow { link: r.get(0)?, file: r.get(1)?, unpaired: true }))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        lease(&mut c, scan, &p(rules, r"D:\x")).mark_seen(&ids).unwrap();
        let holds = crate::fixture::WriteHolds::watch();
        let pulse = pg_span::current().expect("the test thread has a pulse");
        let progress_before = pulse.loop_progress();
        assert!(!pair(&mut c, scan, true).stopped, "a pairing nothing stops runs to its end");
        // Each batch ticks the calling thread's pulse once (and the probe before it), so the batches move it at least as
        // many times as there are batches.
        assert!(pulse.loop_progress() >= progress_before + 3, "{progress_before} -> {}", pulse.loop_progress());
        let held = holds.take();
        assert!(held.len() >= 3, "{} holds", held.len());
        let unpaired: i64 =
            c.conn.query_row("SELECT count(*) FROM files WHERE unpaired = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(unpaired, 0, "each new file is settled");
    }

    /// The row of the file called `name` (the lowest id of the files with a link of that name): its id, its volume, and
    /// whether it is unpaired.
    fn row(c: &Catalog, name: &str) -> (i64, Option<i64>, bool) {
        c.conn
            .query_row(
                "SELECT f.id, v.serial, f.unpaired FROM files f LEFT JOIN volumes v ON v.id = f.volume
                 WHERE f.id IN (SELECT file_id FROM links WHERE name = ?1) ORDER BY f.id LIMIT 1",
                [name.as_bytes()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? == 1)),
            )
            .unwrap()
    }

    fn a_file_on_another_volume_under_the_same_file_id_keeps_its_row(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        assert_eq!(pair(&mut c, first, true).rebound, 0);
        let (id, _, _) = row(&c, "a.jpg");
        assert_eq!(c.conn.execute("INSERT INTO file_ratings(file_id, value) VALUES (?1, 4)", [id]).unwrap(), 1);

        // The volume was renumbered: the same file, under its new identity, in the same place.
        let second = begin(&mut c);
        assert_eq!(recorded(&mut c, second, 2, 7, "a.jpg", 10, Some(5)), Recorded::Changed);
        let paired = pair(&mut c, second, true);
        assert_eq!((paired.rebound, paired.ambiguous, paired.replaced), (1, 0, 0));
        assert_eq!(count(&c), 1);
        assert_eq!(row(&c, "a.jpg"), (id, Some(2), false));
        let kept: i64 =
            c.conn.query_row("SELECT count(*) FROM file_ratings WHERE file_id = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(kept, 1);
    }

    /// The verdict of the row `id` (the `verdicts` table, which a rebind keeps and a replacement drops), if any.
    fn verdict_of(c: &Catalog, id: i64) -> Option<i64> {
        c.conn.query_row("SELECT verdict FROM verdicts WHERE file_id = ?1", [id], |r| r.get(0)).optional().unwrap()
    }

    /// How many fix marks the row `id` has (`fixes`, which a rebind keeps and a replacement drops): 0 or 1.
    fn fix_marks(c: &Catalog, id: i64) -> i64 {
        c.conn.query_row("SELECT count(*) FROM fixes WHERE file_id = ?1", [id], |r| r.get(0)).unwrap()
    }

    /// The verdict and the fix mark are the user's judgement of the photo, so a rebind (the same file under a new
    /// volume identity) keeps both on its row, as it keeps the rating.
    fn a_rebind_keeps_the_verdict_and_the_fix_mark(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        assert_eq!(pair(&mut c, first, true).rebound, 0);
        let (id, _, _) = row(&c, "a.jpg");
        c.set_verdict(FileId::new(id), Some(Verdict::Pick)).unwrap();
        c.set_fix(FileId::new(id), true).unwrap();

        let second = begin(&mut c);
        assert_eq!(recorded(&mut c, second, 2, 7, "a.jpg", 10, Some(5)), Recorded::Changed);
        let paired = pair(&mut c, second, true);
        assert_eq!((paired.rebound, paired.replaced), (1, 0));
        assert_eq!(row(&c, "a.jpg"), (id, Some(2), false));
        assert_eq!(verdict_of(&c, id), Some(3), "the verdict stays on the rebound row");
        assert_eq!(fix_marks(&c, id), 1, "the fix mark stays on the rebound row");
    }

    under_both_rules!(
        a_rebind_keeps_the_verdict_and_the_fix_mark,
        a_rebind_keeps_the_verdict_and_the_fix_mark_windows,
        a_rebind_keeps_the_verdict_and_the_fix_mark_posix
    );

    under_both_rules!(
        a_file_on_another_volume_under_the_same_file_id_keeps_its_row,
        a_file_on_another_volume_under_the_same_file_id_keeps_its_row_windows,
        a_file_on_another_volume_under_the_same_file_id_keeps_its_row_posix
    );

    fn several_candidates_bind_nothing_and_count_as_one_ambiguous_row(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        found(&mut c, first, 3, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");

        // Tiers 1 and 2 both see two candidates for the new row: nothing is bound to it, and it counts as one ambiguous
        // row. It is then cleared as a new file (the scan is complete and it has no children), so it isn't unpaired.
        let second = begin(&mut c);
        found(&mut c, second, 2, 7, "a.jpg", 10, Some(5));
        let paired = pair(&mut c, second, true);
        assert_eq!((paired.rebound, paired.ambiguous), (0, 1));
        assert_eq!(count(&c), 3);
    }

    under_both_rules!(
        several_candidates_bind_nothing_and_count_as_one_ambiguous_row,
        several_candidates_bind_nothing_and_count_as_one_ambiguous_row_windows,
        several_candidates_bind_nothing_and_count_as_one_ambiguous_row_posix
    );

    fn a_file_renamed_while_closed_is_paired_on_a_clean_scan_only(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let (id, _, _) = row(&c, "a.jpg");

        // Moved to another volume under another name: an incomplete scan does not pair it.
        let second = begin(&mut c);
        found(&mut c, second, 2, 7, "b.jpg", 10, Some(5));
        assert_eq!(pair(&mut c, second, false).rebound, 0);
        assert!(row(&c, "b.jpg").2, "still unpaired");

        // A complete scan, which looked for the old volume's files and found none of them, pairs it.
        let third = begin(&mut c);
        assert_eq!(recorded(&mut c, third, 2, 7, "b.jpg", 10, Some(5)), Recorded::Same);
        assert_eq!(pair(&mut c, third, true).rebound, 1);
        assert_eq!(count(&c), 1);
        assert_eq!(row(&c, "b.jpg"), (id, Some(2), false));
    }

    under_both_rules!(
        a_file_renamed_while_closed_is_paired_on_a_clean_scan_only,
        a_file_renamed_while_closed_is_paired_on_a_clean_scan_only_windows,
        a_file_renamed_while_closed_is_paired_on_a_clean_scan_only_posix
    );

    fn a_file_saved_over_keeps_its_row_and_rating_but_loses_its_content(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let (id, _, _) = row(&c, "a.jpg");
        // The file's own rating, a queued rating whose temp file holds the old bytes, and a queued rotation.
        assert_eq!(c.conn.execute("INSERT INTO file_ratings(file_id, value) VALUES (?1, 4)", [id]).unwrap(), 1);
        let temp = p(rules, r"D:\x\a.jpg.tmp");
        let volume = crate::types::volume_id(&c.conn, temp.volume()).unwrap();
        assert_eq!(
            c.conn
                .execute(
                    "INSERT INTO file_writes(file_id, kind, value, queued, temp_volume, temp, temp_value)
                     VALUES (?1, 'rating', 3, 0, ?3, ?2, 3)",
                    rusqlite::params![id, rules.join(temp.place()), volume],
                )
                .unwrap(),
            1
        );
        assert_eq!(
            c.conn
                .execute("INSERT INTO file_writes(file_id, kind, value, queued) VALUES (?1, 'rotation', 1, 0)", [id])
                .unwrap(),
            1
        );
        // Its thumbnail failed.
        assert_eq!(
            c.conn
                .execute(
                    "INSERT INTO file_failures(file_id, pass, mtime, size, rotation, error, retry, first_seen)
                     SELECT id, 'thumbs', mtime, size, turns, 'it panicked', 0, 0 FROM files WHERE id = ?1",
                    [id],
                )
                .unwrap(),
            1
        );

        // Saved over: the name is taken by a new file, with another file ID and creation time.
        let second = begin(&mut c);
        assert_eq!(recorded(&mut c, second, 1, 9, "a.jpg", 12, Some(6)), Recorded::Changed);
        let paired = pair(&mut c, second, true);
        assert_eq!(paired.replaced, 1);
        assert_eq!(paired.replaced_ids, vec![FileId::new(id)]);
        assert_eq!(paired.temps, vec![p(rules, r"D:\x\a.jpg.tmp")]);
        assert_eq!(count(&c), 1);

        let (size, created, file_ref): (i64, Option<i64>, i64) = c
            .conn
            .query_row("SELECT size, created, file_ref FROM files WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!((size, created, file_ref), (12, Some(6), 9));
        let ratings: i64 =
            c.conn.query_row("SELECT count(*) FROM file_ratings WHERE file_id = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(ratings, 0, "the file's own rating is the old file's");
        let rotations: i64 = c
            .conn
            .query_row("SELECT count(*) FROM file_writes WHERE file_id = ?1 AND kind = 'rotation'", [id], |r| r.get(0))
            .unwrap();
        assert_eq!(rotations, 0);
        let rating: (i64, bool) = c
            .conn
            .query_row(
                "SELECT value, temp IS NULL FROM file_writes WHERE file_id = ?1 AND kind = 'rating'",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(rating, (3, true), "the queued rating stays, without its temp file");
        let failures: i64 =
            c.conn.query_row("SELECT count(*) FROM file_failures WHERE file_id = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(failures, 0, "the old file's failure is not the new one's");
    }

    under_both_rules!(
        a_file_saved_over_keeps_its_row_and_rating_but_loses_its_content,
        a_file_saved_over_keeps_its_row_and_rating_but_loses_its_content_windows,
        a_file_saved_over_keeps_its_row_and_rating_but_loses_its_content_posix
    );

    fn a_displaced_row_with_data_is_counted_and_never_paired(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let (id, _, _) = row(&c, "a.jpg");
        assert_eq!(c.conn.execute("INSERT INTO file_ratings(file_id, value) VALUES (?1, 4)", [id]).unwrap(), 1);

        // The identity is now another file, with another name and creation time: the old row is displaced.
        let second = begin(&mut c);
        assert_eq!(recorded(&mut c, second, 1, 7, "b.jpg", 10, Some(6)), Recorded::Changed);
        let paired = pair(&mut c, second, true);
        assert_eq!((paired.rebound, paired.replaced, paired.unpaired_with_data), (0, 0, 1));
        assert_eq!(count(&c), 2);
        assert_eq!(row(&c, "a.jpg"), (id, None, true));
        assert_eq!(row(&c, "b.jpg").1, Some(1));
        assert!(!row(&c, "b.jpg").2);
    }

    under_both_rules!(
        a_displaced_row_with_data_is_counted_and_never_paired,
        a_displaced_row_with_data_is_counted_and_never_paired_windows,
        a_displaced_row_with_data_is_counted_and_never_paired_posix
    );

    fn a_new_file_is_cleared_only_by_a_clean_scan(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin_unsettled(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, false).stopped, "a pairing nothing stops runs to its end");
        assert!(row(&c, "a.jpg").2, "an incomplete scan leaves it unpaired");

        let second = begin(&mut c);
        found(&mut c, second, 1, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, second, true).stopped, "a pairing nothing stops runs to its end");
        assert!(!row(&c, "a.jpg").2);
    }

    under_both_rules!(
        a_new_file_is_cleared_only_by_a_clean_scan,
        a_new_file_is_cleared_only_by_a_clean_scan_windows,
        a_new_file_is_cleared_only_by_a_clean_scan_posix
    );

    /// A complete scan that skipped a folder (unreadable, or a reparse folder) pairs and clears the rest of the root,
    /// and leaves the skipped folder's rows as they are: a row there is no tier-2 candidate, and a fresh row there is
    /// neither paired nor cleared.
    fn a_skipped_folders_rows_are_not_paired_or_cleared(rules: PathRules) {
        let mut c = catalog(rules);
        // old.jpg in sub, a known file; new.jpg in sub, found by a scan that was stopped (still unpaired).
        let first = begin(&mut c);
        found_in(&mut c, first, r"D:\x\sub", Found { volume: 1, file: 7, name: "old.jpg", size: 10, created: Some(5) });
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let (old, _, _) = row(&c, "old.jpg");
        let stopped = begin(&mut c);
        found_in(
            &mut c,
            stopped,
            r"D:\x\sub\deeper",
            Found { volume: 1, file: 8, name: "new.jpg", size: 10, created: Some(5) },
        );
        assert!(!pair(&mut c, stopped, false).stopped, "a pairing nothing stops runs to its end");
        assert!(row(&c, "new.jpg").2);

        // Now sub can't be read. A file on another volume with old.jpg's file ID, size, mtime and creation time shows
        // up in the root: old.jpg's volume is not seen, but its folder was not looked in, so it is not a candidate.
        let third = begin(&mut c);
        found(&mut c, third, 2, 7, "moved.jpg", 10, Some(5));
        let paired = pair_skipping(&mut c, third, &[r"D:\x\sub"]);
        assert_eq!((paired.rebound, paired.replaced, paired.ambiguous), (0, 0, 0));
        assert_eq!(count(&c), 3);
        assert_eq!(row(&c, "old.jpg"), (old, Some(1), false));
        assert!(row(&c, "new.jpg").2, "a fresh row in a skipped folder is not cleared");
        assert!(!row(&c, "moved.jpg").2, "the rest of the root is cleared");

        // Read again: the fresh row the scan sees there is cleared.
        let fourth = begin(&mut c);
        found(&mut c, fourth, 2, 7, "moved.jpg", 10, Some(5));
        found_in(
            &mut c,
            fourth,
            r"D:\x\sub\deeper",
            Found { volume: 1, file: 8, name: "new.jpg", size: 10, created: Some(5) },
        );
        assert!(!pair(&mut c, fourth, true).stopped, "a pairing nothing stops runs to its end");
        assert!(!row(&c, "new.jpg").2);
    }

    under_both_rules!(
        a_skipped_folders_rows_are_not_paired_or_cleared,
        a_skipped_folders_rows_are_not_paired_or_cleared_windows,
        a_skipped_folders_rows_are_not_paired_or_cleared_posix
    );

    /// A stopped scan leaves a new file unpaired in a folder it listed, and a later complete scan does not see that
    /// file. The later scan pairs only the fresh rows it saw (`fresh_rows`, the walk's set), so the unseen row is no
    /// candidate: the live row on another volume with the same file ID and facts (a moved-while-closed candidate, on a
    /// volume the later scan did not see) is not rebound to it. Without that filter, tier 2 would rebind it.
    fn a_fresh_row_the_later_complete_scan_did_not_see_is_not_paired(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        // c.jpg: a live row on volume 2, with file ID 8.
        found(&mut c, first, 2, 8, "c.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let (live, _, _) = row(&c, "c.jpg");

        // A stopped scan finds b.jpg: file ID 8 on volume 1, unpaired in the listed folder D:\x.
        let stopped = begin(&mut c);
        found(&mut c, stopped, 1, 8, "b.jpg", 10, Some(5));
        assert_eq!(pair(&mut c, stopped, false).rebound, 0);
        assert!(row(&c, "b.jpg").2, "still unpaired");

        // A later complete scan sees a.jpg and not b.jpg. Volume 2 is not among the volumes it saw.
        let later = begin(&mut c);
        assert_eq!(recorded(&mut c, later, 1, 7, "a.jpg", 10, Some(5)), Recorded::Same);
        let paired = pair(&mut c, later, true);
        assert_eq!((paired.rebound, paired.replaced, paired.ambiguous), (0, 0, 0));
        assert_eq!(row(&c, "c.jpg"), (live, Some(2), false), "the live row on the other volume is not rebound");
        assert_eq!(count(&c), 3);
    }

    /// A complete scan that doesn't see an unpaired live row leaves it unpaired: its file is gone for now, and when it
    /// comes back under its identity, the row (with its data) is paired with it, rather than a new row being made.
    fn an_unpaired_row_a_complete_scan_did_not_see_stays_unpaired_for_its_return(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        // b.jpg: a live row on volume 1 that a stopped scan finds, so it is unpaired.
        let stopped = begin(&mut c);
        found(&mut c, stopped, 1, 8, "b.jpg", 10, Some(5));
        assert_eq!(pair(&mut c, stopped, false).rebound, 0);
        assert!(row(&c, "b.jpg").2, "unpaired after the stopped scan");

        // A complete scan that doesn't see b.jpg: it is gone for now, so it stays unpaired.
        let gone = begin(&mut c);
        found(&mut c, gone, 1, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, gone, true).stopped, "a pairing nothing stops runs to its end");
        assert!(row(&c, "b.jpg").2, "still unpaired: a complete scan that didn't see it doesn't clear it");
        assert_eq!(count(&c), 2);

        // The file is back under its identity: it is paired with its row, not made a new one.
        let back = begin(&mut c);
        found(&mut c, back, 1, 7, "a.jpg", 10, Some(5));
        found(&mut c, back, 1, 8, "b.jpg", 10, Some(5));
        assert!(!pair(&mut c, back, true).stopped, "a pairing nothing stops runs to its end");
        assert!(!row(&c, "b.jpg").2, "paired with its returning file");
        assert_eq!(count(&c), 2, "no new row for the returning file");
    }

    under_both_rules!(
        an_unpaired_row_a_complete_scan_did_not_see_stays_unpaired_for_its_return,
        an_unpaired_row_a_complete_scan_did_not_see_stays_unpaired_for_its_return_windows,
        an_unpaired_row_a_complete_scan_did_not_see_stays_unpaired_for_its_return_posix
    );

    under_both_rules!(
        a_fresh_row_the_later_complete_scan_did_not_see_is_not_paired,
        a_fresh_row_the_later_complete_scan_did_not_see_is_not_paired_windows,
        a_fresh_row_the_later_complete_scan_did_not_see_is_not_paired_posix
    );

    /// The user's rating of the row `id` (the `ratings` table, which a replacement keeps), if any.
    fn rating(c: &Catalog, id: i64) -> Option<i64> {
        c.conn.query_row("SELECT rating FROM ratings WHERE file_id = ?1", [id], |r| r.get(0)).optional().unwrap()
    }

    fn rate(c: &Catalog, id: i64, stars: i64) {
        let inserted = c.conn.execute("INSERT INTO ratings(file_id, rating, updated) VALUES (?1, ?2, 0)", [id, stars]);
        assert_eq!(inserted.unwrap(), 1);
    }

    /// The row `id`'s file ID and name (its link's, `file_link!`).
    fn identity_of(c: &Catalog, id: i64) -> (Option<i64>, String) {
        c.conn
            .query_row(
                concat!(
                    "SELECT f.file_ref, l.name FROM files f JOIN links l ON l.id = ",
                    file_link!("f"),
                    " WHERE f.id = ?1"
                ),
                [id],
                |r| Ok((r.get(0)?, String::from_utf8(r.get(1)?).unwrap())),
            )
            .unwrap()
    }

    /// Tier 1 binds a fresh row to one candidate only: with none (a near miss, another size) it binds nothing and is not
    /// ambiguous; with two it binds nothing and is. Both on a stopped scan, where tier 1 is the only tier.
    fn tier_one_binds_nothing_with_no_candidate_or_two(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let second = begin(&mut c);
        found(&mut c, second, 2, 7, "a.jpg", 11, Some(5));
        let paired = pair(&mut c, second, false);
        assert_eq!((paired.rebound, paired.ambiguous), (0, 0));
        assert_eq!(count(&c), 2);

        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        found(&mut c, first, 3, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let second = begin(&mut c);
        found(&mut c, second, 2, 7, "a.jpg", 10, Some(5));
        let paired = pair(&mut c, second, false);
        assert_eq!((paired.rebound, paired.ambiguous), (0, 1));
        assert_eq!(count(&c), 3);
    }

    under_both_rules!(
        tier_one_binds_nothing_with_no_candidate_or_two,
        tier_one_binds_nothing_with_no_candidate_or_two_windows,
        tier_one_binds_nothing_with_no_candidate_or_two_posix
    );

    /// Tier 2 asks for the extension too: a file on another volume with the old row's file ID, size, mtime and creation
    /// time, but another name and extension, is a different file, and does not take the row.
    fn tier_two_does_not_pair_a_file_of_another_extension(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let (id, _, _) = row(&c, "a.jpg");

        let second = begin(&mut c);
        found(&mut c, second, 2, 7, "b.png", 10, Some(5));
        let paired = pair(&mut c, second, true);
        assert_eq!((paired.rebound, paired.replaced, paired.ambiguous), (0, 0, 0));
        assert_eq!(count(&c), 2);
        assert_eq!(row(&c, "a.jpg"), (id, Some(1), false), "the old row keeps its identity");
        assert!(!row(&c, "b.png").2, "the new file is cleared as new");
    }

    under_both_rules!(
        tier_two_does_not_pair_a_file_of_another_extension,
        tier_two_does_not_pair_a_file_of_another_extension_windows,
        tier_two_does_not_pair_a_file_of_another_extension_posix
    );

    /// Tier 2 among three volumes: the file moved while closed from volume 1 to volume 2. Volume 3 has a file with the
    /// same file ID and facts, but this scan saw volume 3, so its row is no candidate; only the unseen volume's row is,
    /// and it takes the moved file.
    fn tier_two_looks_only_on_the_volumes_the_scan_did_not_see(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        found(&mut c, first, 3, 7, "c.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let (old, _, _) = row(&c, "a.jpg");
        let (other, _, _) = row(&c, "c.jpg");

        let second = begin(&mut c);
        found(&mut c, second, 3, 7, "c.jpg", 10, Some(5));
        found(&mut c, second, 2, 7, "moved.jpg", 10, Some(5));
        let paired = pair(&mut c, second, true);
        assert_eq!((paired.rebound, paired.replaced, paired.ambiguous), (1, 0, 0), "{paired:?}");
        assert_eq!(count(&c), 2);
        assert_eq!(identity_of(&c, old), (Some(7), "moved.jpg".to_string()), "the unseen volume's row took the file");
        assert_eq!(row(&c, "c.jpg"), (other, Some(3), false), "the seen volume's row is untouched");
    }

    under_both_rules!(
        tier_two_looks_only_on_the_volumes_the_scan_did_not_see,
        tier_two_looks_only_on_the_volumes_the_scan_did_not_see_windows,
        tier_two_looks_only_on_the_volumes_the_scan_did_not_see_posix
    );

    /// Tier 2's query seeks the identity index per unseen volume (there is no index on `file_ref` alone, so without the
    /// volume list it would scan every row), and every volume is found by seeks on the same index.
    #[test]
    fn tier_two_seeks_the_identity_index() {
        use crate::fixture::raw;
        use rusqlite::types::Value;
        use std::rc::Rc;
        let mut c = catalog(PathRules::Windows);
        let scan = begin(&mut c);
        found(&mut c, scan, 1, 7, "a.jpg", 10, Some(5));
        let unseen = Rc::new(vec![Value::Integer(1), Value::Integer(2)]);
        let jpg = Ext::of("jpg").unwrap().code();
        let plan = raw::query_plan(&c, MOVED, (b"".to_vec(), None::<Vec<u8>>, unseen, 7, 10, 100, jpg, 5, 0));
        assert!(plan.contains("(volume=? AND file_ref=?)") && !plan.contains("SCAN files"), "{plan}");
        // The subtree is the candidate's folder, by its id: no list of the root's folders built on each run (the plan's one
        // list is the unseen volumes' `rarray`).
        assert!(plan.contains("SEARCH lf USING INTEGER PRIMARY KEY (rowid=?)"), "{plan}");
        assert!(!plan.contains("folders_path_key") && !plan.contains("SEARCH folders"), "{plan}");
        let tx = c.conn.unchecked_transaction().unwrap();
        // The files' one volume (serial 1), interned after the folder's (the test drive's).
        let files_volume: i64 = tx.query_row("SELECT id FROM volumes WHERE serial = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(all_volumes(&tx).unwrap(), vec![files_volume]);
        drop(tx);
        let plan = raw::query_plan(&c, "SELECT min(volume) FROM files WHERE volume > ?1", [1]);
        assert!(plan.contains("SEARCH files USING COVERING INDEX"), "{plan}");
    }

    /// A batch of fresh rows is a seek in the walk's set from the batch's start, each row's file, link and folder by
    /// their ids: the set stays the outer loop, and the root's subtree is the link's folder's key, not a list of the
    /// root's folders built on each of the statement's runs (which made the pairing cost batches × folders).
    #[test]
    fn a_batch_of_fresh_rows_seeks_the_set_and_tests_each_rows_folder() {
        use crate::fixture::raw;
        let mut c = catalog(PathRules::Windows);
        let scan = begin(&mut c);
        found(&mut c, scan, 1, 7, "a.jpg", 10, Some(5));
        let plan = raw::query_plan(&c, FRESH_ROWS, params![b"".to_vec(), None::<Vec<u8>>, 0, 500]);
        assert!(plan.starts_with("SEARCH s USING COVERING INDEX scan_seen_unpaired (id>?)"), "{plan}");
        assert!(plan.contains("SEARCH lf USING INTEGER PRIMARY KEY (rowid=?)"), "{plan}");
        assert!(
            !plan.contains("LIST SUBQUERY") && !plan.contains("folders_path_key") && !plan.contains("SCAN"),
            "{plan}"
        );
    }

    /// Tier 1's and the replacement's name lookups seek the merged folder's name index (`links_mn`), by its key, for
    /// both `missing` states, and not the folder's rows: a probe costs the names that share the key, not the folder.
    #[test]
    fn the_name_lookups_seek_the_name_index() {
        use crate::fixture::raw;
        let mut c = catalog(PathRules::Windows);
        let scan = begin(&mut c);
        found(&mut c, scan, 1, 7, "a.jpg", 10, Some(5));
        let name = b"a.jpg".to_vec();
        let plan = raw::query_plan(&c, SAME_NAME, params![2, 7, 1, name, 10, 100, 5, 0, 1]);
        assert!(plan.contains("links_mn (mid=? AND missing=? AND <expr>=?)"), "{plan}");
        let plan = raw::query_plan(&c, REPLACED_BY, params![1, name, 0, 5, 1]);
        assert!(plan.contains("links_mn (mid=? AND missing=? AND <expr>=?)"), "{plan}");
    }

    /// Two files that swapped names while their volume was renumbered: each row follows its file (its file ID), not
    /// its old name, so neither row is bound to the other's file.
    fn swapped_names_across_a_volume_change_are_not_cross_bound(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        found(&mut c, first, 1, 8, "b.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let (a, _, _) = row(&c, "a.jpg");
        let (b, _, _) = row(&c, "b.jpg");

        let second = begin(&mut c);
        found(&mut c, second, 2, 8, "a.jpg", 10, Some(5));
        found(&mut c, second, 2, 7, "b.jpg", 10, Some(5));
        let paired = pair(&mut c, second, true);
        assert_eq!((paired.rebound, paired.replaced, paired.ambiguous), (2, 0, 0));
        assert_eq!(count(&c), 2);
        assert_eq!(identity_of(&c, a), (Some(7), "b.jpg".to_string()), "a.jpg's row follows file 7");
        assert_eq!(identity_of(&c, b), (Some(8), "a.jpg".to_string()), "b.jpg's row follows file 8");
    }

    under_both_rules!(
        swapped_names_across_a_volume_change_are_not_cross_bound,
        swapped_names_across_a_volume_change_are_not_cross_bound_windows,
        swapped_names_across_a_volume_change_are_not_cross_bound_posix
    );

    /// The library folder removed after the scan's batches and before its pairing (by another process, which can't stop
    /// the walk; or between two of the pairing's batches): the pairing writes nothing, so no rebind brings the removed
    /// folder's rows back, and its result is empty.
    fn a_pairing_after_its_folder_was_removed_writes_nothing(rules: PathRules) {
        let mut c = catalog(rules);
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, None);
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        // The volume renumbered: the next scan finds the file under another identity, a fresh row that tier 1 rebinds.
        let second = begin(&mut c);
        found(&mut c, second, 2, 7, "a.jpg", 10, None);
        let root = c.root_id(&p(rules, r"D:\x")).unwrap().unwrap();
        assert_eq!(c.remove_root(root).unwrap(), Some(2));
        // The walk's lease went with the root, and so did the rows: the pairing finds nothing and writes nothing.
        let paired = lease(&mut c, second, &p(rules, r"D:\x"))
            .pair_after_scan(Coverage { complete: false, skipped: &[] })
            .unwrap();
        assert_eq!((paired.rebound, paired.replaced), (0, 0), "{paired:?}");
        assert_eq!(count(&c), 0, "the removed folder's rows are gone: nothing was rebound back");
    }

    under_both_rules!(
        a_pairing_after_its_folder_was_removed_writes_nothing,
        a_pairing_after_its_folder_was_removed_writes_nothing_windows,
        a_pairing_after_its_folder_was_removed_writes_nothing_posix
    );

    /// A missing row is never a replacement candidate: a rated photo deleted (a complete scan marked it missing), then a
    /// new file under its name in its folder, leaves the rating on the deleted photo's row.
    fn a_missing_row_is_never_a_replacement_candidate(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let (old, _, _) = row(&c, "a.jpg");
        rate(&c, old, 4);

        let deleted = begin(&mut c);
        assert!(!pair(&mut c, deleted, true).stopped, "a pairing nothing stops runs to its end");
        assert_eq!(lease(&mut c, deleted, &p(rules, r"D:\x")).mark_missing(&[]).unwrap(), 1);

        let third = begin(&mut c);
        found(&mut c, third, 1, 9, "a.jpg", 12, Some(6));
        let paired = pair(&mut c, third, true);
        assert_eq!((paired.replaced, paired.ambiguous), (0, 0));
        assert_eq!(count(&c), 2);
        assert_eq!(rating(&c, old), Some(4), "the rating stays on the deleted photo's row");
        let fresh: i64 = c.conn.query_row("SELECT id FROM files WHERE file_ref = 9", [], |r| r.get(0)).unwrap();
        assert_eq!(rating(&c, fresh), None);
    }

    under_both_rules!(
        a_missing_row_is_never_a_replacement_candidate,
        a_missing_row_is_never_a_replacement_candidate_windows,
        a_missing_row_is_never_a_replacement_candidate_posix
    );

    /// Two rows the scan did not see share a name in the new file's folder (a live one, and one a stopped scan left
    /// unpaired): the new file has two replacement candidates, so nothing binds, and it counts as ambiguous.
    fn two_unseen_rows_with_one_name_bind_nothing(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let (live, _, _) = row_of(&c, 7);
        rate(&c, live, 4);
        let stopped = begin(&mut c);
        found(&mut c, stopped, 1, 8, "a.jpg", 11, Some(6));
        assert!(!pair(&mut c, stopped, false).stopped, "a pairing nothing stops runs to its end");

        let third = begin(&mut c);
        found(&mut c, third, 1, 9, "a.jpg", 12, Some(7));
        let paired = pair(&mut c, third, true);
        assert_eq!((paired.replaced, paired.rebound, paired.ambiguous), (0, 0, 1));
        assert_eq!(count(&c), 3);
        assert_eq!(identity_of(&c, live).0, Some(7), "the live row keeps its file");
        assert_eq!(rating(&c, live), Some(4));
    }

    under_both_rules!(
        two_unseen_rows_with_one_name_bind_nothing,
        two_unseen_rows_with_one_name_bind_nothing_windows,
        two_unseen_rows_with_one_name_bind_nothing_posix
    );

    /// The row of the file with this file ID: its id, its volume, and whether it is unpaired.
    fn row_of(c: &Catalog, file_ref: i64) -> (i64, Option<i64>, bool) {
        c.conn
            .query_row(
                "SELECT f.id, v.serial, f.unpaired FROM files f LEFT JOIN volumes v ON v.id = f.volume
                 WHERE f.file_ref = ?1",
                [file_ref],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? == 1)),
            )
            .unwrap()
    }

    /// ext4 reuses a deleted file's inode for a new file under another name: the creation times differ, so the old row
    /// is displaced and stays a tombstone with its rating, and the new file inherits no rating.
    fn an_inode_reused_under_another_name_leaves_a_tombstone_and_no_rating(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let (old, _, _) = row(&c, "a.jpg");
        rate(&c, old, 4);

        let second = begin(&mut c);
        assert_eq!(recorded(&mut c, second, 1, 7, "b.jpg", 12, Some(6)), Recorded::Changed);
        let paired = pair(&mut c, second, true);
        assert_eq!((paired.rebound, paired.replaced), (0, 0));
        assert_eq!(row(&c, "a.jpg"), (old, None, true), "a tombstone: no identity, unpaired");
        assert_eq!(rating(&c, old), Some(4));
        let (new, volume, unpaired) = row(&c, "b.jpg");
        assert_eq!((volume, unpaired), (Some(1), false));
        assert_eq!(rating(&c, new), None, "the new file inherits no rating");
    }

    under_both_rules!(
        an_inode_reused_under_another_name_leaves_a_tombstone_and_no_rating,
        an_inode_reused_under_another_name_leaves_a_tombstone_and_no_rating_windows,
        an_inode_reused_under_another_name_leaves_a_tombstone_and_no_rating_posix
    );

    /// ext4 reuses a deleted file's inode for a new file under the same name: that is a save over (an accepted
    /// case), so the new file takes the row and its rating. The test records that it does.
    fn an_inode_reused_under_the_same_name_takes_the_rating(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let (old, _, _) = row(&c, "a.jpg");
        rate(&c, old, 4);

        let second = begin(&mut c);
        assert_eq!(recorded(&mut c, second, 1, 7, "a.jpg", 12, Some(6)), Recorded::Changed);
        let paired = pair(&mut c, second, true);
        assert_eq!((paired.replaced, paired.replaced_ids), (1, vec![FileId::new(old)]));
        assert_eq!(count(&c), 1);
        assert_eq!(row(&c, "a.jpg"), (old, Some(1), false));
        assert_eq!(rating(&c, old), Some(4));
    }

    under_both_rules!(
        an_inode_reused_under_the_same_name_takes_the_rating,
        an_inode_reused_under_the_same_name_takes_the_rating_windows,
        an_inode_reused_under_the_same_name_takes_the_rating_posix
    );

    /// A replacement (a different file under the old one's name) keeps the rating, which is also in the file, and drops
    /// the verdict and the fix mark, which judged the old photo.
    fn a_replacement_keeps_the_rating_and_drops_the_verdict_and_the_fix_mark(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let (old, _, _) = row(&c, "a.jpg");
        rate(&c, old, 4);
        c.set_verdict(FileId::new(old), Some(Verdict::Reject)).unwrap();
        c.set_fix(FileId::new(old), true).unwrap();

        let second = begin(&mut c);
        found(&mut c, second, 1, 9, "a.jpg", 12, Some(6));
        let paired = pair(&mut c, second, true);
        assert_eq!((paired.replaced, paired.replaced_ids), (1, vec![FileId::new(old)]));
        assert_eq!(rating(&c, old), Some(4), "the rating stays");
        assert_eq!(verdict_of(&c, old), None, "the verdict is dropped");
        assert_eq!(fix_marks(&c, old), 0, "the fix mark is dropped");
    }

    under_both_rules!(
        a_replacement_keeps_the_rating_and_drops_the_verdict_and_the_fix_mark,
        a_replacement_keeps_the_rating_and_drops_the_verdict_and_the_fix_mark_windows,
        a_replacement_keeps_the_rating_and_drops_the_verdict_and_the_fix_mark_posix
    );

    /// Tier 3 on a link: a candidate is a link, missing ones included, so a fresh file saved over the name of one of a file's
    /// two links takes that file's row, and the row keeps the identity the new file brought.
    #[test]
    fn a_replacement_candidate_is_a_link_of_a_file_with_two_links() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let mut c = catalog(rules);
            let first = begin(&mut c);
            found_in(&mut c, first, r"D:\x", Found { volume: 1, file: 7, name: "a.jpg", size: 10, created: Some(5) });
            found_in(
                &mut c,
                first,
                r"D:\x\two",
                Found { volume: 1, file: 7, name: "a.jpg", size: 10, created: Some(5) },
            );
            assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
            let (old, _, _) = row(&c, "a.jpg");
            let links: i64 = c.conn.query_row("SELECT count(*) FROM links", [], |r| r.get(0)).unwrap();
            assert_eq!(links, 2, "one file with two links");

            let second = begin(&mut c);
            found_in(&mut c, second, r"D:\x", Found { volume: 1, file: 9, name: "a.jpg", size: 12, created: Some(6) });
            let paired = pair(&mut c, second, true);
            assert_eq!((paired.replaced, paired.replaced_ids), (1, vec![FileId::new(old)]));
            assert_eq!(count(&c), 1, "the fresh row is gone: the old row took its place");
            let file_ref: i64 =
                c.conn.query_row("SELECT file_ref FROM files WHERE id = ?1", [old], |r| r.get(0)).unwrap();
            assert_eq!(file_ref, 9, "the old row now holds the new file's identity");
        }
    }

    /// The replacement's NULL creation time does not protect the marks: a row with no creation time is a candidate too,
    /// so the marks are dropped with a NULL on either side (here both).
    fn a_replacement_with_no_creation_time_drops_the_marks(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, None);
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let (old, _, _) = row(&c, "a.jpg");
        c.set_verdict(FileId::new(old), Some(Verdict::Maybe)).unwrap();
        c.set_fix(FileId::new(old), true).unwrap();

        let second = begin(&mut c);
        found(&mut c, second, 1, 9, "a.jpg", 12, None);
        let paired = pair(&mut c, second, true);
        assert_eq!((paired.replaced, paired.replaced_ids), (1, vec![FileId::new(old)]));
        assert_eq!(verdict_of(&c, old), None, "the verdict is dropped");
        assert_eq!(fix_marks(&c, old), 0, "the fix mark is dropped");
    }

    under_both_rules!(
        a_replacement_with_no_creation_time_drops_the_marks,
        a_replacement_with_no_creation_time_drops_the_marks_windows,
        a_replacement_with_no_creation_time_drops_the_marks_posix
    );

    /// A verdict or a fix mark alone makes a file one a pairing keeps (`has_children!`), as a rating does.
    fn a_verdict_or_a_fix_mark_alone_is_a_child_of_its_file(rules: PathRules) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        found(&mut c, first, 1, 7, "a.jpg", 10, Some(5));
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let (id, _, _) = row(&c, "a.jpg");
        let has_children = |c: &Catalog| -> bool {
            c.conn
                .query_row(concat!("SELECT ", has_children!(), " FROM files WHERE id = ?1"), [id], |r| r.get(0))
                .unwrap()
        };
        assert!(!has_children(&c), "a plain file has no child");
        c.set_verdict(FileId::new(id), Some(Verdict::Maybe)).unwrap();
        assert!(has_children(&c), "a verdict alone is a child");
        c.set_verdict(FileId::new(id), None).unwrap();
        c.set_fix(FileId::new(id), true).unwrap();
        assert!(has_children(&c), "a fix mark alone is a child");
    }

    under_both_rules!(
        a_verdict_or_a_fix_mark_alone_is_a_child_of_its_file,
        a_verdict_or_a_fix_mark_alone_is_a_child_of_its_file_windows,
        a_verdict_or_a_fix_mark_alone_is_a_child_of_its_file_posix
    );

    /// One pass of the tiers, in pages of `page` fresh rows, each page's transaction holding the lease: the shape of
    /// `in_batches` before it could stop, with the skipped folders' ids in a set (the oracle's `skipped`).
    fn reference_batches(
        conn: &Connection,
        held: HeldLease<'_>,
        under: &Subtree,
        skipped: &BTreeSet<i64>,
        page: usize,
        out: &mut Pairing,
        mut tier: impl FnMut(&Transaction<'_>, &[Fresh], &mut Pairing) -> Result<()>,
    ) -> Result<()> {
        let mut after = i64::MIN;
        loop {
            if fresh_rows(conn, under, after, 1)?.is_empty() {
                return Ok(());
            }
            let tx = write_transaction(conn)?;
            held.hold(&tx)?;
            let batch = fresh_rows(&tx, under, after, page)?;
            let Some(last) = batch.last().map(|f| f.id) else { return Ok(()) };
            let batch: Vec<Fresh> = batch.into_iter().filter(|f| !skipped.contains(&f.folder_id)).collect();
            let mut staged = Pairing::default();
            tier(&tx, &batch, &mut staged)?;
            tx.commit()?;
            out.absorb(staged);
            after = last;
        }
    }

    /// The pairing as it was before its pages were stoppable and its sets were tables (3.2's oracle): the same tiers over
    /// the same statements and helpers, in pages of `page` fresh rows, with the skipped folders as the set of their ids
    /// (`skipped_folders`) and the ambiguous rows in a `BTreeSet`. It stops nothing and keeps no position.
    fn reference_pair(c: &Catalog, scan: ScanId, root: &Location, coverage: Coverage<'_>, page: usize) -> Pairing {
        let rules = c.rules();
        let conn = &c.conn;
        let held = HeldLease { scan, rules, root };
        let under = under_params(rules, root);
        let skipped = skipped_folders(conn, rules, coverage.skipped).unwrap();
        let mut ambiguous: BTreeSet<i64> = BTreeSet::new();
        let mut out = Pairing::default();

        reference_batches(conn, held, &under, &skipped, page, &mut out, |tx, fresh, staged| {
            let mut same_name = tx.prepare_cached(SAME_NAME)?;
            for f in fresh {
                let ids: Vec<i64> = same_name
                    .query_map(
                        params![f.volume, f.file_ref, f.folder_id, f.name, f.size, f.mtime, f.created, f.id, f.mid],
                        |r| r.get(0),
                    )?
                    .collect::<rusqlite::Result<_>>()?;
                match ids.as_slice() {
                    [] => {}
                    [only] => {
                        staged.deleted_ids.push(rebind(tx, *only, f)?);
                        staged.rebound += 1;
                    }
                    _ => {
                        ambiguous.extend([f.id]);
                    }
                }
            }
            Ok(())
        })
        .unwrap();

        if coverage.complete {
            let mut seen: Option<BTreeSet<i64>> = None;
            let mut unseen: Option<std::rc::Rc<Vec<rusqlite::types::Value>>> = None;
            reference_batches(conn, held, &under, &skipped, page, &mut out, |tx, fresh, staged| {
                if seen.is_none() {
                    let found = seen_volumes(tx)?;
                    let others: Vec<rusqlite::types::Value> = all_volumes(tx)?
                        .into_iter()
                        .filter(|volume| !found.contains(volume))
                        .map(rusqlite::types::Value::Integer)
                        .collect();
                    unseen = Some(std::rc::Rc::new(others));
                    seen = Some(found);
                }
                let (Some(seen), Some(unseen)) = (seen.as_mut(), unseen.as_ref()) else { return Ok(()) };
                if unseen.is_empty() {
                    return Ok(());
                }
                let mut moved = tx.prepare_cached(MOVED)?;
                for f in fresh {
                    let candidates: Vec<(i64, i64, i64)> = moved
                        .query_map(
                            (
                                &under.key,
                                &under.upper,
                                std::rc::Rc::clone(unseen),
                                f.file_ref,
                                f.size,
                                f.mtime,
                                f.ext.code(),
                                f.created,
                                f.id,
                            ),
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )?
                        .collect::<rusqlite::Result<_>>()?;
                    let ids: Vec<i64> = candidates
                        .into_iter()
                        .filter(|(_, volume, folder)| !seen.contains(volume) && !skipped.contains(folder))
                        .map(|(id, _, _)| id)
                        .collect();
                    match ids.as_slice() {
                        [] => {}
                        [only] => {
                            staged.deleted_ids.push(rebind(tx, *only, f)?);
                            seen.extend([f.volume]);
                            staged.rebound += 1;
                        }
                        _ => {
                            ambiguous.extend([f.id]);
                        }
                    }
                }
                Ok(())
            })
            .unwrap();

            reference_batches(conn, held, &under, &skipped, page, &mut out, |tx, fresh, staged| {
                let mut replaced_by = tx.prepare_cached(REPLACED_BY)?;
                let mut to_clear: Vec<i64> = Vec::new();
                for f in fresh {
                    let ids: Vec<i64> = replaced_by
                        .query_map(params![f.folder_id, f.name, f.id, f.created, f.mid], |r| r.get(0))?
                        .collect::<rusqlite::Result<_>>()?;
                    match ids.as_slice() {
                        [] => to_clear.push(f.id),
                        [only] => {
                            staged.deleted_ids.push(replace(tx, rules, *only, f, &mut staged.temps)?);
                            staged.replaced += 1;
                            staged.replaced_ids.push(FileId::new(*only));
                        }
                        _ => {
                            ambiguous.extend([f.id]);
                            to_clear.push(f.id);
                        }
                    }
                }
                let json = serde_json::to_string(&to_clear).map_err(Error::bare)?;
                let cleared: Vec<i64> = tx
                    .prepare_cached(
                        "UPDATE files SET unpaired = 0 WHERE unpaired = 1 AND id IN (SELECT value FROM json_each(?1))
                         RETURNING id",
                    )?
                    .query_map([json], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                for id in cleared {
                    if ambiguous.remove(&id) {
                        staged.ambiguous += 1;
                    }
                }
                Ok(())
            })
            .unwrap();
        }

        for id in &ambiguous {
            let unpaired: Option<i64> =
                conn.query_row("SELECT unpaired FROM files WHERE id = ?1", [id], |r| r.get(0)).optional().unwrap();
            if unpaired == Some(1) {
                out.ambiguous += 1;
            }
        }
        out.unpaired_with_data = conn
            .query_row(
                concat!(
                    "SELECT count(*) FROM files WHERE unpaired = 1
                       AND EXISTS (SELECT 1 FROM links WHERE file_id = files.id AND folder_id IN (",
                    under_root!(),
                    ")) AND ",
                    has_children!()
                ),
                params![under.key, under.upper],
                |r| r.get::<_, u64>(0),
            )
            .unwrap();
        out
    }

    /// The scenario of the pairing's equivalence and resume tests: a first walk of `D:\x` that saw six files (in `D:\x`,
    /// `D:\x\ok` and `D:\x\locked`), completed and paired; then a second walk that saw some of them again, renumbered (a
    /// rebind), moved (tier 2), replaced (a save over a name) and listed twice, and that did not list `D:\x\locked`. Built the
    /// same way each time. Returns the catalog and the second walk.
    fn two_walks(rules: PathRules) -> (Catalog, ScanId) {
        let mut c = catalog(rules);
        let first = begin(&mut c);
        for (folder, file, name, size, created) in [
            (r"D:\x", 1, "a.jpg", 10, Some(5)),
            (r"D:\x", 2, "b.jpg", 20, None),
            (r"D:\x\ok", 3, "c.jpg", 30, Some(7)),
            (r"D:\x\locked", 4, "d.jpg", 40, None),
            (r"D:\x\ok", 5, "e.jpg", 50, None),
            (r"D:\x\ok", 6, "f.jpg", 60, Some(9)),
        ] {
            found_in(&mut c, first, folder, Found { volume: 1, file, name, size, created });
        }
        assert!(!pair(&mut c, first, true).stopped, "a pairing nothing stops runs to its end");
        let second = begin(&mut c);
        for (folder, file, name, size, created) in [
            (r"D:\x", 1, "a.jpg", 10, Some(5)),
            (r"D:\x", 3, "c.jpg", 30, Some(7)),
            (r"D:\x\ok", 9, "e.jpg", 50, None),
            (r"D:\x\ok", 10, "f.jpg", 60, Some(9)),
            (r"D:\x\ok", 11, "f.jpg", 60, Some(9)),
        ] {
            found_in(&mut c, second, folder, Found { volume: 2, file, name, size, created });
        }
        (c, second)
    }

    /// Every row of `files`, as the pairing leaves it: its id, identity, folder (its link's, `file_link!`), pairing and
    /// presence.
    fn file_rows(c: &Catalog) -> Vec<(i64, i64, i64, i64, i64, i64)> {
        c.conn
            .prepare(concat!(
                "SELECT f.id, f.volume, f.file_ref, l.folder_id, f.unpaired, f.missing FROM files f JOIN links l ON l.id = ",
                file_link!("f"),
                " ORDER BY f.id"
            ))
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// Every row of `table` by id, each column as `name=value`, but the columns in `leave_out`.
    fn dump(c: &Catalog, table: &str, leave_out: &[&str]) -> Vec<String> {
        let mut stmt = c.conn.prepare(&format!("SELECT * FROM {table} ORDER BY id")).unwrap();
        let names: Vec<String> = stmt.column_names().map(str::to_string).collect();
        stmt.query_map([], |r| {
            let mut row = Vec::new();
            for (i, name) in names.iter().enumerate() {
                if !leave_out.contains(&name.as_str()) {
                    row.push(format!("{name}={:?}", r.get_ref(i)?));
                }
            }
            Ok(row.join(" "))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    }

    /// The rows a walk's end leaves: every column of `files` and `links` but those in `leave_out`.
    fn rows_after(c: &Catalog, leave_out: &[&str]) -> (Vec<String>, Vec<String>) {
        (dump(c, "files", leave_out), dump(c, "links", leave_out))
    }

    /// One entry a walk lists: its folder, then the file's volume, identity, name, size and creation time.
    type Listed = (&'static str, u64, u64, &'static str, u64, Option<i64>);

    /// A random first walk of D:\x: what it lists, in order. Few identities, names and creation times over three folders
    /// and two volumes, so a walk lists files at several names (hard links), moves them, lists a name another identity
    /// held, and lists an identity again with another creation time (a displace).
    fn random_first_walk(rng: &mut pg_testrng::Rng) -> Vec<Listed> {
        const FOLDERS: [&str; 3] = [r"D:\x", r"D:\x\a", r"D:\x\a\b"];
        const NAMES: [&str; 4] = ["a.jpg", "b.jpg", "c.jpg", "d.jpg"];
        const CREATED: [Option<i64>; 3] = [None, Some(5), Some(6)];
        let events = 1 + rng.below(24);
        (0..events)
            .map(|_| {
                let folder = FOLDERS[rng.below(FOLDERS.len())];
                let volume = 1 + count_u64(rng.below(2));
                let file = 1 + count_u64(rng.below(8));
                let name = NAMES[rng.below(NAMES.len())];
                let size = [10, 20][rng.below(2)];
                (folder, volume, file, name, size, CREATED[rng.below(CREATED.len())])
            })
            .collect()
    }

    /// The first walk `listing` of D:\x into a new catalog, settled (`test_support::begin`: D:\x holds no link) or left to
    /// the pairing, and its pairing, `complete` or stopped; and whether the walk still settled when it ended (no displace
    /// un-settled it).
    fn first_walk(rules: PathRules, listing: &[Listed], settled: bool, complete: bool) -> (Catalog, Pairing, bool) {
        let mut c = catalog(rules);
        let scan = if settled { begin(&mut c) } else { begin_unsettled(&mut c) };
        for &(folder, volume, file, name, size, created) in listing {
            found_in(&mut c, scan, folder, Found { volume, file, name, size, created });
        }
        let settling = c.seen.settles();
        let pairing = pair(&mut c, scan, complete);
        (c, pairing, settling)
    }

    /// A first walk that settles its new rows ends as the same walk whose rows the pairing decides. Complete, the two
    /// leave the same rows and the same pairing (a displace un-settles the walk's rows, so its replacements run as they
    /// would). Stopped, they differ only in `unpaired` (settled, against left for a later walk), and a later complete
    /// walk that lists the same files leaves the same rows.
    #[test]
    fn a_settled_first_walk_ends_as_the_one_the_pairing_decides() {
        // The walks that settled to their end, and those a displace un-settled: the property covers both.
        let (mut settled_to_the_end, mut unsettled_by_a_displace) = (0, 0);
        for rules in [PathRules::Windows, PathRules::Posix] {
            for seed in 0..150u64 {
                let mut rng = pg_testrng::Rng::new(seed);
                let listing = random_first_walk(&mut rng);
                for complete in [true, false] {
                    let (settled, got, settling) = first_walk(rules, &listing, true, complete);
                    if settling {
                        settled_to_the_end += 1;
                    } else {
                        unsettled_by_a_displace += 1;
                    }
                    let (reference, want, _) = first_walk(rules, &listing, false, complete);
                    let case = format!("{rules:?}, seed {seed}, complete {complete}: {listing:?}");
                    assert_eq!(got, want, "the pairing, {case}");
                    let leave_out: &[&str] = if complete { &[] } else { &["unpaired"] };
                    assert_eq!(rows_after(&settled, leave_out), rows_after(&reference, leave_out), "{case}");
                    if !complete {
                        let mut both = [settled, reference];
                        for c in &mut both {
                            let again = begin(c);
                            for &(folder, volume, file, name, size, created) in &listing {
                                found_in(c, again, folder, Found { volume, file, name, size, created });
                            }
                            assert!(!pair(c, again, true).stopped, "a pairing nothing stops runs to its end");
                        }
                        let [settled, reference] = both;
                        assert_eq!(rows_after(&settled, &[]), rows_after(&reference, &[]), "a later walk: {case}");
                    }
                }
            }
        }
        assert!(
            settled_to_the_end > 50 && unsettled_by_a_displace > 50,
            "{settled_to_the_end}, {unsettled_by_a_displace}"
        );
    }

    /// A first import of D:\x stopped partway and the walk that continues it, made from `rng`, all on the root's volume
    /// `on`: what each lists, in order. The disk holds files at some of four names in each of four folders, listed folder
    /// by folder, and the first walk stops after any of them. While the app is closed, files are saved over (a new
    /// identity at the name, its creation time kept or not), given another creation time (a displace when both are
    /// known), moved to a free name of any folder, deleted, and made at free names; the continued walk lists the disk as
    /// it is then, folder by folder, so it also reaches the folders the first walk never did.
    fn random_continued_import(rng: &mut pg_testrng::Rng, on: u64) -> (Vec<Listed>, Vec<Listed>) {
        const FOLDERS: [&str; 4] = [r"D:\x", r"D:\x\a", r"D:\x\a\b", r"D:\x\c"];
        const NAMES: [&str; 4] = ["a.jpg", "b.jpg", "c.jpg", "d.jpg"];
        const CREATED: [Option<i64>; 3] = [None, Some(5), Some(6)];
        let mut last = 0;
        let mut new_file = || {
            last += 1;
            last
        };
        let mut disk: Vec<Listed> = Vec::new();
        for folder in FOLDERS {
            for name in NAMES {
                if rng.below(2) == 0 {
                    let (size, created) = ([10, 20][rng.below(2)], CREATED[rng.below(CREATED.len())]);
                    disk.push((folder, on, new_file(), name, size, created));
                }
            }
        }
        let stopped = disk[..rng.below(disk.len() + 1)].to_vec();
        for entry in &mut disk {
            match rng.below(8) {
                0 => {
                    entry.2 = new_file();
                    if rng.below(2) == 0 {
                        entry.5 = CREATED[rng.below(CREATED.len())];
                    }
                }
                1 => entry.5 = CREATED[rng.below(CREATED.len())],
                _ => {}
            }
        }
        for at in 0..disk.len() {
            if rng.below(8) == 0 {
                let (folder, name) = (FOLDERS[rng.below(FOLDERS.len())], NAMES[rng.below(NAMES.len())]);
                if !disk.iter().any(|e| e.0 == folder && e.3 == name) {
                    (disk[at].0, disk[at].3) = (folder, name);
                }
            }
        }
        disk.retain(|_| rng.below(8) != 0);
        for folder in FOLDERS {
            for name in NAMES {
                if rng.below(4) == 0 && !disk.iter().any(|e| e.0 == folder && e.3 == name) {
                    let (size, created) = ([10, 20][rng.below(2)], CREATED[rng.below(CREATED.len())]);
                    disk.push((folder, on, new_file(), name, size, created));
                }
            }
        }
        disk.sort_by_key(|e| (FOLDERS.iter().position(|f| *f == e.0), e.3));
        (stopped, disk)
    }

    /// The first import `stopped` of D:\x (a library folder: a continuation's rule asks for one) into a new catalog,
    /// settled as a first walk is, and its pairing, stopped; then the walk `continued` that continues it, settled as
    /// `begin_scan` chooses (`test_support::begin`) or left to the pairing, and its complete pairing. Also the rule the
    /// continued walk began with, and the rows it marked settled.
    fn continued_import(
        rules: PathRules,
        stopped: &[Listed],
        continued: &[Listed],
        settled: bool,
    ) -> (Catalog, Pairing, crate::seen_count::Settling, i64) {
        let mut c = catalog(rules);
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let first = begin(&mut c);
        for &(folder, volume, file, name, size, created) in stopped {
            found_in(&mut c, first, folder, Found { volume, file, name, size, created });
        }
        assert!(!pair(&mut c, first, false).stopped, "a pairing nothing stops runs to its end");
        let again = if settled { begin(&mut c) } else { begin_unsettled(&mut c) };
        let settling = c.seen.settling();
        for &(folder, volume, file, name, size, created) in continued {
            found_in(&mut c, again, folder, Found { volume, file, name, size, created });
        }
        let marked = c
            .conn
            .query_row("SELECT count(*) FROM temp.scan_seen WHERE unpaired = ?1", [crate::seen_count::SETTLED], |r| {
                r.get(0)
            })
            .unwrap();
        let pairing = pair(&mut c, again, true);
        (c, pairing, settling, marked)
    }

    /// A first import stopped partway and continued after the app was closed ends as the continuation whose rows the
    /// pairing decides. The walk that continues it settles the new rows of the folders the stopped walk never reached
    /// (`Settling::NewFolders`) and leaves the others to the pairing, so a file saved over while the app was closed still
    /// replaces the row the stopped walk wrote for it. Both catalogs' stopped walks settle, as a first walk does, and
    /// only the continuation differs: the two leave the same rows and the same pairing.
    #[test]
    fn a_continued_first_import_ends_as_the_one_the_pairing_decides() {
        // The continuations under the per-row rule, the rows they settled, and the replacements the pairing made: the
        // property covers each.
        let (mut per_row, mut settled_rows, mut replaced) = (0, 0, 0);
        for rules in [PathRules::Windows, PathRules::Posix] {
            let on = p(rules, r"D:\x").volume();
            for seed in 0..150u64 {
                let mut rng = pg_testrng::Rng::new(seed);
                let (stopped, continued) = random_continued_import(&mut rng, on);
                let (settled, got, settling, marked) = continued_import(rules, &stopped, &continued, true);
                let (reference, want, _, _) = continued_import(rules, &stopped, &continued, false);
                let case = format!("{rules:?}, seed {seed}: {stopped:?}, then {continued:?}");
                if matches!(settling, crate::seen_count::Settling::NewFolders { .. }) {
                    per_row += 1;
                }
                settled_rows += marked;
                replaced += want.replaced;
                assert_eq!(got, want, "the pairing, {case}");
                assert_eq!(rows_after(&settled, &[]), rows_after(&reference, &[]), "{case}");
            }
        }
        assert!(per_row > 150 && settled_rows > 100 && replaced > 20, "{per_row}, {settled_rows}, {replaced}");
    }

    /// The pairing of the second walk of [`two_walks`] skips `D:\x\locked` (its files were not listed).
    fn locked_skip(rules: PathRules) -> Vec<crate::types::Skip> {
        vec![crate::types::Skip { location: p(rules, r"D:\x\locked"), reason: crate::types::SkipReason::Unreadable }]
    }

    /// The pairing equals the reference at every page size, and leaves the rows as the reference does, under both rules.
    #[test]
    fn the_pairing_equals_the_reference_at_pages_of_one_two_and_a_thousand() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let root = p(rules, r"D:\x");
            let skipped = locked_skip(rules);
            let coverage = Coverage { complete: true, skipped: &skipped };
            let (want_c, second) = two_walks(rules);
            let want = reference_pair(&want_c, second, &root, coverage, 1000);
            let want_rows = file_rows(&want_c);
            for page in [1, 2, 1000] {
                let (c, second) = two_walks(rules);
                let held = HeldLease { scan: second, rules, root: &root };
                let never = AtomicBool::new(false);
                let got =
                    after_scan_stoppable(&c.conn, held, coverage, &c.seen, &|| never.load(Ordering::SeqCst), page)
                        .unwrap();
                assert_eq!(got, want, "{rules:?}: the pages of {page}");
                assert_eq!(file_rows(&c), want_rows, "{rules:?}: the rows at pages of {page}");
            }
        }
    }

    /// A stop between two pages, then a resume on the same walk, makes the pairing the uninterrupted one: the counts of the
    /// two calls add up, and the rows are the same.
    #[test]
    fn a_stop_between_pages_then_a_resume_equals_the_uninterrupted_pairing() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let root = p(rules, r"D:\x");
            let skipped = locked_skip(rules);
            let coverage = Coverage { complete: true, skipped: &skipped };
            let never = AtomicBool::new(false);

            let (whole, second) = two_walks(rules);
            let held = HeldLease { scan: second, rules, root: &root };
            let uninterrupted =
                after_scan_stoppable(&whole.conn, held, coverage, &whole.seen, &|| never.load(Ordering::SeqCst), 1)
                    .unwrap();

            let (c, second) = two_walks(rules);
            let held = HeldLease { scan: second, rules, root: &root };
            let stop = Arc::new(AtomicBool::new(false));
            fault::stop_after(2, stop.clone());
            let first =
                after_scan_stoppable(&c.conn, held, coverage, &c.seen, &|| stop.load(Ordering::SeqCst), 1).unwrap();
            assert!(first.stopped, "{rules:?}: the stop lands between two pages");
            stop.store(false, Ordering::SeqCst);
            let rest =
                after_scan_stoppable(&c.conn, held, coverage, &c.seen, &|| stop.load(Ordering::SeqCst), 1).unwrap();
            assert!(!rest.stopped, "{rules:?}: the resumed pairing runs to its end");

            assert_eq!(first.rebound + rest.rebound, uninterrupted.rebound, "{rules:?}: rebound");
            assert_eq!(first.replaced + rest.replaced, uninterrupted.replaced, "{rules:?}: replaced");
            assert_eq!(first.ambiguous + rest.ambiguous, uninterrupted.ambiguous, "{rules:?}: ambiguous");
            assert_eq!(rest.unpaired_with_data, uninterrupted.unpaired_with_data, "{rules:?}: unpaired with data");
            let mut deleted = first.deleted_ids.clone();
            deleted.extend(rest.deleted_ids.iter().copied());
            assert_eq!(deleted, uninterrupted.deleted_ids, "{rules:?}: the rows deleted, in order");
            let mut replaced = first.replaced_ids;
            replaced.extend(rest.replaced_ids.iter().copied());
            assert_eq!(replaced, uninterrupted.replaced_ids, "{rules:?}: the rows replaced, in order");
            assert_eq!(file_rows(&c), file_rows(&whole), "{rules:?}: the rows");
        }
    }
}
