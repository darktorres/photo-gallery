//! The passes of a lane's round, in order: the folders asked for are walked (`Scans`), the pictures they hold are imported,
//! their thumbnails and placeholders made, their duplicates hashed and paired, and the borders looked for. Each pass works
//! over the lane's roots (`Inner::roots`), so the lanes of two drives run these passes at once, and the lanes of
//! one drive run them in turn.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};

use pg_catalog::Catalog;
use pg_jobs::failure::Failed;
use pg_jobs::schedule::{Pass, Step};
use pg_model::ids::FileId;
use pg_model::location::{Location, ShowLocation};
use pg_model::notice::{ERROR_CAP, FileFailure, FilePass, Key, Notice, Op, Trigger, error_text, tidy};
use pg_model::num::count_u64;
use pg_model::refusal::RefusedReason;
use pg_scan::ScanError;
use pg_span::{Class, Counts, set_field};
use pg_thumbs::PassLevel;

use crate::Error;
use crate::inner::{Handed, Inner};
use crate::scans;
use crate::shared::Shared;
use crate::tuning::TunedPass;

/// The level of the thumbnail and placeholder passes' spans (`pass.thumbs`, `pass.placeholders`, created by `pg_thumbs`):
/// the round's level, as the lane's own pass spans have it (`Cx::demoted`).
fn pass_level(demoted: bool) -> PassLevel {
    if demoted { PassLevel::Debug } else { PassLevel::Info }
}

/// The level of the import crate's own pass spans (`import.run`, `hashes.run`, `pairing.run`): the round's, as
/// [`pass_level`] is the thumbnail passes'.
fn import_level(demoted: bool) -> pg_import::PassLevel {
    if demoted { pg_import::PassLevel::Debug } else { pg_import::PassLevel::Info }
}

/// A pass's span, with its `pass` and `lane` fields and the tallies its transactions credit: at `info`, or at `debug` while
/// the lane's rounds keep failing (`Cx::demoted`). Both callsites are literal, so each keeps its own level.
macro_rules! pass_span {
    ($cx:expr, $name:expr, $pass:expr) => {
        if $cx.demoted {
            pg_span::pg_span!(tracing::Level::DEBUG, $name, pass = $pass, lane = $cx.inner.number, tally_scope = true)
        } else {
            pg_span::pg_span!(tracing::Level::INFO, $name, pass = $pass, lane = $cx.inner.number, tally_scope = true)
        }
    };
}

/// A lane's pass context: the lane, its round's connection, and whether a pass of the round failed with an error it said
/// with a notice of its own (the thumbnail cache's states, section 10 D7): the round is then a failed one for the backoff,
/// and posts no `RoundFailed` for it.
pub(crate) struct Cx<'a> {
    pub(crate) inner: &'a Inner,
    pub(crate) catalog: &'a mut Catalog,
    pub(crate) said: &'a mut bool,
    /// The import pass's reads of this round, once it has run: the Hashes pass counts them with its own, under the one
    /// Import notice (a lane's entry for a pass is replaced by each report, so two reports would not add up).
    pub(crate) import_reads: Option<ImportReads>,
    /// Whether the round's spans are at debug (`Streak::demoted`): the passes' spans follow it.
    pub(crate) demoted: bool,
}

/// What the import pass read in a round: the files it couldn't read, and whether it ran to its end.
#[derive(Clone, Copy)]
pub(crate) struct ImportReads {
    pub(crate) unreadable: usize,
    pub(crate) complete: bool,
}

/// A file failure of a crop job, with its error capped as a notice holds it.
pub(crate) fn cap_error(failure: FileFailure) -> FileFailure {
    FileFailure { error: tidy(&failure.error, ERROR_CAP), ..failure }
}

/// The cut originals' thumbnails forgotten, one file at a time (`cut_done`): the step of the span `cut.forget`.
const CUT_FORGET: Class = Class::step("cut.forget");

/// Originals were cut in place: their thumbnails are forgotten (they show the uncut pixels), and the import that follows
/// analyzes them again. The app is told the files changed.
pub(crate) fn cut_done(shared: &Shared, cut: &[FileId]) {
    if cut.is_empty() {
        return;
    }
    // The forgets' span, with the count up front: they run after `pass.cut` closed, so a stall in them is this span's.
    let span = pg_span::pg_span!(
        tracing::Level::INFO,
        "cut.forget",
        files = pg_model::num::count_u64(cut.len()),
        tally_scope = true
    );
    let _entered = span.enter();
    // The cut itself went through: a thumbnail the cache refused to forget is the cache's failure, counted as its own
    // notice, and not a failed cut of the originals.
    let refused = {
        let mut step = pg_span::tally_timer(CUT_FORGET);
        step.items(count_u64(cut.len()));
        scans::forget_replaced(&shared.thumbs, cut).len()
    };
    span.items(pg_model::num::count_u64(cut.len().saturating_sub(refused)));
    span.failed(pg_model::num::count_u64(refused));
    if refused > 0 {
        shared.notices.post(Notice::ThumbnailForgetFailed { count: pg_model::num::count_u64(refused) });
    }
    shared.imported();
}

/// The lost leases of one folder's walks in a row at which the loss is said (section 5): one or two are a walk held up,
/// walked again quietly.
pub(crate) const LOSSES_SAID: u32 = 3;

/// The steps of a scan pass on the lane's thread, each credited to the nearest tally scope (the lane's `pass.scan`): the
/// prelude of each walk (the roots and the mounts read, the walking mark set), and after a walk the thumbnails it replaced
/// forgotten one at a time (`scan.forget_replaced`), the pairing's outbox drained (`scan.forget_outbox`) and the dropped
/// writes' temp files deleted (`scan.discard_temps`).
const PRELUDE: Class = Class::step("scan.prelude");
const FORGET_REPLACED: Class = Class::step("scan.forget_replaced");
const FORGET_OUTBOX: Class = Class::step("scan.forget_outbox");
const DISCARD_TEMPS: Class = Class::step("scan.discard_temps");

/// What the pairing of a walk committed, acted on after the commit: the thumbnails of the rows it replaced and of the fresh
/// rows it deleted are forgotten (section 10, D14), and the temp files of the queued writes it dropped are deleted. A
/// failure of either is said as an event (`ScanFailed`, not a walk's). Its span is `scan.forget`, and each of its three
/// steps a tally of the pass that runs it.
pub(crate) fn after_pairing(inner: &Inner, catalog: &Catalog, path: &Location, pairing: &pg_catalog::pair::Pairing) {
    // The ids held in the pairing's lists (below one page): one statement at a time (`forget_replaced` pulses per
    // thumbnail). The ids of a pairing past one page are in the catalog's outbox, drained below.
    let stale: Vec<FileId> = pairing.replaced_ids.iter().chain(&pairing.deleted_ids).copied().collect();
    // This span is the owner of the thumbnails' forgetting, with the count up front, so a stall in them shows as this span's.
    let span = pg_span::pg_span!(tracing::Level::INFO, "scan.forget", outbox_pages = tracing::field::Empty);
    let _entered = span.enter();
    span.total(count_u64(stale.len()));
    {
        let mut step = pg_span::tally_timer(FORGET_REPLACED);
        step.items(count_u64(stale.len()));
        for (_, e) in scans::forget_replaced(&inner.shared.thumbs, &stale) {
            inner.notify(Notice::ScanFailed { root: path.clone(), error: error_text(&e), walk: false });
        }
    }
    span.items(count_u64(stale.len()));
    // The outbox (3.5), a page at a time: each page's thumbnails go to the cache's `forget_many`, which chunks them by
    // files. A failed forget is said as the one-at-a-time forgets above say theirs, and the page's rows are dropped all the
    // same (a thumbnail left behind is an orphan, not a wrong one); a drain that fails to read is said too.
    let never = AtomicBool::new(false);
    let mut pages: u64 = 0;
    let drained = {
        let mut step = pg_span::tally_timer(FORGET_OUTBOX);
        let mut forget = |page: &[FileId]| {
            pages = pages.saturating_add(1);
            step.add_items(count_u64(page.len()));
            if let Err(e) = inner.shared.thumbs.forget_many(page) {
                let error =
                    tidy(&format!("{} thumbnails were not forgotten: {}", page.len(), error_text(&e)), ERROR_CAP);
                inner.notify(Notice::ScanFailed { root: path.clone(), error, walk: false });
            }
        };
        catalog.drain_pair_outbox(&never, &mut forget)
    };
    set_field(&span, "outbox_pages", pages);
    if let Err(e) = drained {
        let error = tidy(&format!("the pairing's outbox was not drained: {e}"), ERROR_CAP);
        inner.notify(Notice::ScanFailed { root: path.clone(), error, walk: false });
    }
    let mut discard = pg_span::tally_timer(DISCARD_TEMPS);
    discard.items(count_u64(pairing.temps.len()));
    let mounts = inner.shared.mounts.table();
    for (temp, e) in pg_writeback::discard_temps(&mounts, &pairing.temps) {
        inner.notify(Notice::ScanFailed {
            root: path.clone(),
            error: tidy(&format!("can't delete {}: {e}", mounts.show(&temp)), ERROR_CAP),
            walk: false,
        });
    }
}

/// The folder a lane is walking, shown to the coordinator until the guard drops: the mark is cleared however the walk ends,
/// a panic included.
struct Walking<'a>(&'a Mutex<Option<Location>>);

impl<'a> Walking<'a> {
    fn begin(slot: &'a Mutex<Option<Location>>, path: &Location) -> Self {
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(path.clone());
        Self(slot)
    }
}

impl Drop for Walking<'_> {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// Walks the folders asked for, skipping those no longer in the library. A scan stopped early goes back to the front.
pub(crate) struct Scans;

impl Pass<Cx<'_>> for Scans {
    fn run(&mut self, cx: &mut Cx<'_>) -> Result<Step, Failed> {
        let shared = &cx.inner.shared;
        let rules = cx.catalog.rules();
        let pass = pass_span!(cx, "pass.scan", "scan");
        let _pass = pass.enter();
        // The folders asked for when the pass began: the count is the pass's total (the walks it ends with come after).
        let queued = count_u64(cx.inner.scans().len());
        pass.total(queued);
        if queued > 0 {
            tracing::info!(lane = cx.inner.number, count = queued, "pending.scans");
        } else {
            tracing::debug!(lane = cx.inner.number, count = queued, "pending.scans");
        }
        let mut walked = false;
        loop {
            // A pulse per folder the pass takes: the walks are the pass's loop, and each one is long.
            pg_span::tick();
            let Some(path) = cx.inner.scans().pop_front() else {
                // A pass that walked ends by pruning the change log (3.7). A prune that fails says so; the pass is done all
                // the same, and the next pass that walks prunes again.
                if walked && let Err(e) = cx.catalog.prune_files_log() {
                    tracing::warn!(lane = cx.inner.number, error = %e, "the change log was not pruned");
                }
                return Ok(Step::Done);
            };
            #[cfg(test)]
            shared.hooks.at_pop(&path);
            // The walk's prelude (the roots and the mounts read) is a step of the pass.
            let prelude = pg_span::tally_timer(PRELUDE);
            // The roots as they are at this pop, not at the pass's start: a folder added while an earlier walk ran is in
            // them (section 2). Roots are few, so this is one indexed read per walk. A read that fails puts the folder back.
            let library: Vec<Location> = match cx.catalog.roots() {
                Ok(roots) => roots.into_iter().map(|r| r.location).collect(),
                Err(e) => {
                    cx.inner.push_front_scan(path);
                    return Err(Error::from(e).into());
                }
            };
            // A folder asked for that is no longer in the library is skipped: a removed folder, whose scans the removal
            // stopped.
            if !library.iter().any(|l| rules.location_under(&path, l)) {
                continue;
            }
            walked = true;
            // The mounts as they are now: a drive that came or went since the last walk is where it is now. Bound here, so a
            // refusal can hand the table it was made against to the coordinator.
            let table = shared.mounts.table();
            let built_before = cx.catalog.indexes_built();
            let scanned = {
                let _walking = Walking::begin(&cx.inner.scanning, &path);
                drop(prelude);
                pg_scan::scan(cx.catalog, &path, &table, &cx.inner.ctl)
            };
            // A first import's walk made again the indexes it set aside (at its end, unless it was stopped), or the walk
            // made those a gone walk left owed (as it began): the passes the other lanes skipped meanwhile can run.
            if cx.catalog.indexes_built() > built_before {
                cx.inner.hand(Handed::IndexesBuilt);
            }
            // How the walk ended, for the log (the folder itself is traced by the scan): the losses and failures say so at
            // info, the rest at debug. A walk that ran names its scan, its files and its changes.
            let outcome = match &scanned {
                Ok(s) if s.complete => "complete",
                Ok(_) => "preempted",
                Err(ScanError::Refused(_)) => "refused",
                Err(ScanError::Busy { .. }) => "busy",
                Err(ScanError::Removed { .. }) => "removed",
                Err(ScanError::LeaseLost { .. }) => "lease_lost",
                Err(ScanError::Failed { .. }) => "failed",
                Err(ScanError::OutOfSpace { .. }) => "out_of_space",
            };
            let (scan_id, files, changed) = match &scanned {
                Ok(s) => (s.scan.map(|id| id.get()), Some(s.files), Some(s.changed)),
                Err(_) => (None, None, None),
            };
            if matches!(outcome, "lease_lost" | "failed" | "out_of_space") {
                tracing::info!(lane = cx.inner.number, outcome, scan_id, files, changed, "a walk ended");
            } else {
                tracing::debug!(lane = cx.inner.number, outcome, scan_id, files, changed, "a walk ended");
            }
            // What a scan leaves to the runner after the scan's phase has closed: the replaced thumbnails, the temp files, the
            // notices.
            let _after = pg_span::pg_span!(tracing::Level::INFO, "scan.after").entered();
            // What the pairing's committed batches did is acted on however the walk ended (section 5): a walk that failed
            // after them carries them in its error.
            if let Some(pairing) = scanned.as_ref().map_or_else(ScanError::pairing, |s| Some(&s.pairing)) {
                after_pairing(cx.inner, cx.catalog, &path, pairing);
            }
            match scanned {
                Ok(s) => {
                    // A scan stopped early has committed what it recorded so far.
                    if s.changed > 0 || s.missing > 0 || s.pairing.rebound > 0 || s.pairing.replaced > 0 {
                        cx.inner.scanned();
                    }
                    let found = scans::scan_notices(&path, &s);
                    // What the walk did is said whatever folder it walked, and stopped or not: the pairing's binds and
                    // replacements are in, and the walk that resumes doesn't do them again.
                    for notice in found.events {
                        cx.inner.notify(notice);
                    }
                    if !s.complete {
                        cx.inner.push_front_scan(path);
                        return Ok(Step::Preempted);
                    }
                    // A complete walk of a whole library folder is what holds for it now: its kept notes (the folder's
                    // conditions) are replaced by the ones it found. A walk of a folder under it looked at part of the
                    // folder only, so it changes none of them. The folders it couldn't read are the folder ledger's,
                    // which the walk itself recorded and swept.
                    // A failed walk of it is a condition of the folder too (section 9): the complete walk clears it.
                    if library.contains(&path) {
                        shared.notices.replace(Key::all("scan-note", Some(&path)).to_buf(), found.conditions);
                        shared.notices.replace(Key::all("scan-failed", Some(&path)).to_buf(), Vec::new());
                        // The request that asked for this walk is done (`Catalog::request_scan`). A request that is not
                        // cleared is walked again at the next start, which is harmless, so the failure is said as an event.
                        if let Err(e) = cx.catalog.finish_scan_request(&path) {
                            cx.inner.notify(Notice::ScanFailed {
                                root: path.clone(),
                                error: error_text(&e),
                                walk: false,
                            });
                        }
                    }
                    // A complete walk ends the run of lost leases.
                    cx.inner.lease_kept(&path);
                }
                // Refused before any walk: the refusal is in the folder ledger (`pg_scan::scan` recorded it, and poked
                // the inbox), until a walk of the folder can run. An offline volume is the one refusal that ends by itself: it is
                // handed to the coordinator with the table this walk saw, which holds the folder while that volume stays as it
                // was (a flap back online is not lost, and a folder on an offline volume is not walked again at CPU speed).
                Err(ScanError::Refused(reason)) => {
                    if matches!(reason, RefusedReason::VolumeOffline) {
                        // Said, so the rescan (or adding the folder again) that asked for it is not silent: the walk waits for the drive.
                        cx.inner.notify(Notice::ScanWaits { root: path.clone() });
                        cx.inner.hand(Handed::Refused { path, table: Arc::clone(&table) });
                    }
                }
                // Another walk of an overlapping folder holds its lease (in this process or another): nothing was
                // written, and the scan is tried again once that walk can have ended.
                Err(ScanError::Busy { .. }) => cx.inner.walk_busy(path),
                // The folder was removed from the library while it was walked (here, or by another process): the
                // removal marked its files missing and took the walk's lease, so the walk wrote nothing after it.
                // Nothing failed, and the folder isn't asked for again.
                Err(ScanError::Removed { .. }) => {}
                // The walk's lease expired while it was held up (section 5): the folder is still in the library (a
                // removal ends a walk as `Removed`), so it is walked again after the busy retry, from its root. The
                // first losses say nothing; [`LOSSES_SAID`] in a row say so, kept as a condition of the folder.
                Err(error @ ScanError::LeaseLost { .. }) => {
                    if cx.inner.lease_lost(&path) >= LOSSES_SAID {
                        cx.inner.notify(Notice::ScanFailed {
                            root: path.clone(),
                            error: error_text(&error),
                            walk: true,
                        });
                    }
                    // Its batches before the loss are in.
                    cx.inner.scanned();
                    cx.inner.walk_busy(path);
                }
                Err(ScanError::Failed { error, .. }) => {
                    // Told to the coordinator too: the failed walk's lane asks its mounted roots again (`Handed::Failed`).
                    cx.inner.hand(Handed::Failed { path: path.clone() });
                    cx.inner.notify(Notice::ScanFailed { root: path, error: error_text(&error), walk: true });
                    // Its batches before the error are in.
                    cx.inner.scanned();
                }
                // A full disk (3.1): the batches before it are in, the open one was rolled back, and the walk is tried
                // again from its root once there is room.
                Err(error @ ScanError::OutOfSpace { .. }) => {
                    cx.inner.notify(Notice::ScanFailed { root: path, error: error_text(&error), walk: true });
                    cx.inner.scanned();
                }
            }
        }
    }
}

/// Analyzes what the scans found, from each file's header alone (`pg_import::import_while`): no hash, no pixel. The
/// duplicates are the Hashes pass's, after the thumbnails.
pub(crate) struct Import;

impl Pass<Cx<'_>> for Import {
    fn run(&mut self, cx: &mut Cx<'_>) -> Result<Step, Failed> {
        let pass = pass_span!(cx, "pass.import", "import");
        let _pass = pass.enter();
        let roots = cx.inner.roots();
        let opts = cx.inner.options(TunedPass::Import);
        let mounts = cx.inner.shared.mounts.table();
        let level = import_level(cx.demoted);
        let s = pg_import::import_at(cx.catalog, &mounts, &opts, &roots, &|| true, &cx.inner.ctl, level)?;
        if s.files > 0 {
            cx.inner.imported();
        }
        // The files it couldn't read are due again; the Hashes pass, after it, reports the sum with its own.
        cx.import_reads = Some(ImportReads { unreadable: s.unreadable, complete: s.complete });
        cx.inner.files_read(FilePass::Import, s.unreadable, s.complete);
        Ok(Step::Done)
    }
}

/// Makes the duplicate hashes the import stored without them, while duplicates detection was off (`pg_import::hashes`).
/// Its pass ends after a batch when duplicates detection is turned off; what is left stays owed (`hashes_owed`).
pub(crate) struct Hashes;

impl Pass<Cx<'_>> for Hashes {
    fn run(&mut self, cx: &mut Cx<'_>) -> Result<Step, Failed> {
        let pass = pass_span!(cx, "pass.hashes", "hashes");
        let _pass = pass.enter();
        let features = cx.inner.shared.features.clone();
        // The import's reads of this round (none when it didn't run), which the Import notice counts with the hashes'.
        let (imported, imported_complete) =
            cx.import_reads.map_or((0, true), |reads| (reads.unreadable, reads.complete));
        if !features.get().duplicates {
            // Nothing is hashed here, so the import's reads are the notice's alone.
            cx.inner.files_read(FilePass::Import, imported, imported_complete);
            return Ok(Step::Done);
        }
        let roots = cx.inner.roots();
        let s = pg_import::hashes::hash_at(
            cx.catalog,
            &cx.inner.shared.mounts.table(),
            &cx.inner.options(TunedPass::Hashes),
            &roots,
            &|| features.get().duplicates,
            &cx.inner.ctl,
            import_level(cx.demoted),
        )?;
        // Its stored hashes are new pictures for the pairing pass, and the views list the duplicates again.
        if s.stored > 0 {
            cx.inner.imported();
        }
        // The files that couldn't be read, of the import and of the hashes, are said as one count; one that didn't
        // decode is an import failure, which the import's ledger holds.
        cx.inner.files_read(FilePass::Import, imported + s.unreadable, imported_complete && s.complete);
        Ok(Step::Done)
    }
}

/// Pairs what the import and the hashes left owed (`pg_import::pairs`): the pictures analyzed since the last pass, against
/// every picture hashed, of every lane. Skipped while duplicates detection is off: the owed pairs wait (`pairs_owed`) for
/// it to come back on. One lane's join at a time (`PairGate`): its join runs to the end once started, as a pass of seconds
/// to minutes, unless the lane is stopped, when the join is wanted again by the next lane's round.
pub(crate) struct Pairing;

impl Pass<Cx<'_>> for Pairing {
    fn run(&mut self, cx: &mut Cx<'_>) -> Result<Step, Failed> {
        let pass = pass_span!(cx, "pass.pairing", "pairing");
        let _pass = pass.enter();
        if !cx.inner.shared.features.get().duplicates {
            return Ok(Step::Done);
        }
        let gate = &cx.inner.shared.pairing;
        if !gate.begin() {
            return Ok(Step::Done);
        }
        let level = import_level(cx.demoted);
        let mut runs = 0_u64;
        while gate.next() {
            // A pulse per join step: one lane's join is a pass of seconds to minutes, and each step is a batch of pairs.
            pg_span::tick();
            runs += 1;
            if runs > 1 {
                // The gate asked for another run: another lane's import owed pairs while this one paired.
                tracing::debug!(run = runs, "pairing.rerun");
            }
            let settings = pg_import::pairs::Settings::default();
            let s =
                match pg_import::pairs::pair_at(cx.catalog, &cx.inner.base_options(), settings, &cx.inner.ctl, level) {
                    Ok(s) => s,
                    Err(e) => {
                        gate.abandon();
                        return Err(e.into());
                    }
                };
            // The duplicates the views list change with the pairs stored.
            if s.pairs > 0 || s.files > 0 {
                cx.inner.imported();
            }
            if cx.inner.ctl.stop_requested() {
                gate.abandon();
                break;
            }
        }
        Ok(Step::Done)
    }
}

/// Looks for the borders of what was imported. Its own pass, after the import: the import's decode is reduced, the
/// detector wants full size. Skipped while border detection is off, and its due files stay due (`borders_due`), so
/// turning it back on finds them; it ends after a batch when it is turned off.
pub(crate) struct Borders;

impl Pass<Cx<'_>> for Borders {
    fn run(&mut self, cx: &mut Cx<'_>) -> Result<Step, Failed> {
        let pass = pass_span!(cx, "pass.borders", "borders");
        let _pass = pass.enter();
        let features = cx.inner.shared.features.clone();
        if !features.get().borders {
            // Nothing is looked for, so nothing is unreadable: a notice from an earlier pass is no longer true.
            tracing::debug!(pass = "borders", reason = "feature_off", "pass.skipped");
            cx.inner.files_read(FilePass::Borders, 0, true);
            return Ok(Step::Done);
        }
        let roots = cx.inner.roots();
        let s = pg_borders::find_while(
            cx.catalog,
            &cx.inner.shared.mounts.table(),
            &cx.inner.options(TunedPass::Borders),
            &roots,
            &|| features.get().borders,
            &cx.inner.ctl,
        )?;
        // Only what went into the catalog changes what the app shows: files that couldn't be read stored nothing.
        if s.stored > 0 {
            cx.inner.imported();
        }
        cx.inner.files_read(FilePass::Borders, s.unreadable, s.complete);
        // The borders' ledger rows are written in the transaction of the borders they go with (`pg_borders::find`): a
        // failure to write them fails the batch, which is the round's failure, not a ledger's of its own.
        Ok(Step::Done)
    }
}

/// Makes the thumbnails still missing at the grid's current height. It runs before the duplicates and the borders: the
/// grid shows them first. It ends after a batch when the grid asks for another height; the next round makes that one.
pub(crate) struct Thumbs;

impl Pass<Cx<'_>> for Thumbs {
    fn run(&mut self, cx: &mut Cx<'_>) -> Result<Step, Failed> {
        // No height yet: the grid has not said which thumbnails it wants, so there is nothing to make.
        let Some(height) = cx.inner.shared.heights.get() else {
            tracing::debug!(pass = "thumbs", reason = "no_height", "pass.skipped");
            return Ok(Step::Done);
        };
        if cx.inner.shared.thumbs.suspended() {
            tracing::debug!(pass = "thumbs", reason = "cache_off", height = height.get(), "pass.skipped");
            // The cache is off (the Library panel): nothing is made or stored. Nothing is unreadable now, and a lane that
            // never runs this pass has no tally entry, so the notices of the pass are settled here: a stale "cache full" or
            // "unreadable files" would otherwise stay (they re-post when the cache is back on and the pass runs).
            cx.inner.files_read(FilePass::Thumbs, 0, true);
            cx.inner.cache_room();
            return Ok(Step::Done);
        }
        if cx.inner.shared.thumbs.is_opening() {
            // There is nowhere to keep them yet. The lanes are woken once the cache is open (`Runner::cache_opened`).
            tracing::debug!(pass = "thumbs", reason = "cache_opening", height = height.get(), "pass.skipped");
            return Ok(Step::Done);
        }
        let heights = cx.inner.shared.heights.clone();
        let opts = cx.inner.options(TunedPass::Thumbs);
        let roots = cx.inner.roots();
        let thumbs = &cx.inner.shared.thumbs;
        let ran = pg_thumbs::run_while(
            thumbs,
            &cx.inner.shared.catalog_path,
            &cx.inner.shared.mounts.table(),
            height,
            &opts,
            &roots,
            &|| heights.get() == Some(height) && !thumbs.suspended(),
            &pg_thumbs::new_maker,
            &cx.inner.ctl,
            pass_level(cx.demoted),
        );
        // What the pass did is reported however it ended (section 10, D6): its ledger outcome, its unreadable files.
        let (s, error) = match ran {
            Ok(s) => (s, None),
            Err(stopped) => {
                let pg_thumbs::Stopped { error, stats } = *stopped;
                (stats, Some(error))
            }
        };
        if s.cache_full {
            cx.inner.cache_full(height, s.made);
        } else if s.complete {
            cx.inner.cache_room();
        }
        cx.inner.files_read(FilePass::Thumbs, s.unreadable, s.complete);
        cx.inner.ledger_written(s.ledger);
        match error {
            // The cache was read: a failed read's notice no longer holds.
            None => {
                cx.inner.shared.notices.resolve(Trigger::Op(Op::CacheRead));
                Ok(Step::Done)
            }
            Some(error) => cache_failure(cx, error),
        }
    }
}

/// A thumbnail or placeholder pass's error, classified (section 10, D7). The cache's store and read failures are said with
/// their own states (`CacheNotStored`, `CacheNotRead`) and make the round a failed one for the backoff without a
/// `RoundFailed` (`Cx::said`); the passes after it still run (section 3). Every other error (the catalog, the maker's
/// start, the pipeline) is the round's.
pub(crate) fn cache_failure(cx: &mut Cx<'_>, error: pg_thumbs::Error) -> Result<Step, Failed> {
    match error {
        pg_thumbs::Error::CacheStore(e) => {
            cx.inner.notify(Notice::CacheNotStored { error: error_text(&e) });
            *cx.said = true;
            Ok(Step::Done)
        }
        pg_thumbs::Error::CacheRead(e) => {
            cx.inner.notify(Notice::CacheNotRead { error: error_text(&e) });
            *cx.said = true;
            Ok(Step::Done)
        }
        other => Err(Failed::new(pg_jobs::failure::Class::Other, other)),
    }
}

/// Makes the ThumbHash placeholders the thumbnails left owing (`pg_thumbs::placeholders`), after them. It is not tied to
/// the grid's height: a placeholder is read from a cached thumbnail or from the original, whatever the grid shows. The
/// thumbnail cache's setting (the Library panel) turns it off too: while the cache is off nothing is made, and the
/// placeholders already stored keep showing.
pub(crate) struct Placeholders;

impl Pass<Cx<'_>> for Placeholders {
    fn run(&mut self, cx: &mut Cx<'_>) -> Result<Step, Failed> {
        if cx.inner.shared.thumbs.suspended() {
            tracing::debug!(pass = "placeholders", reason = "cache_off", "pass.skipped");
            return Ok(Step::Done);
        }
        if cx.inner.shared.thumbs.is_opening() {
            // They are made from the kept thumbnails: without the cache every original would be read instead.
            tracing::debug!(pass = "placeholders", reason = "cache_opening", "pass.skipped");
            return Ok(Step::Done);
        }
        // Its failures (the files that don't decode) are the Thumbs ledger's rows, which the pass writes in its batches.
        let roots = cx.inner.roots();
        let thumbs = &cx.inner.shared.thumbs;
        let opts = cx.inner.options(TunedPass::Placeholders);
        let ran = pg_thumbs::placeholders::run_while(
            cx.catalog,
            &cx.inner.shared.mounts.table(),
            thumbs,
            &opts,
            &roots,
            &|| !thumbs.suspended(),
            &pg_thumbs::new_maker,
            &cx.inner.ctl,
            pass_level(cx.demoted),
        );
        match ran {
            // Its stats are the pass's own `placeholders.finished` record; here they say what the round got of it.
            Ok(s) => {
                tracing::debug!(
                    needed = pg_model::num::count_u64(s.needed),
                    files = pg_model::num::count_u64(s.files),
                    made = pg_model::num::count_u64(s.made),
                    from_cache = pg_model::num::count_u64(s.from_cache),
                    failed = pg_model::num::count_u64(s.failed),
                    unreadable = pg_model::num::count_u64(s.unreadable),
                    changed = pg_model::num::count_u64(s.changed),
                    complete = s.complete,
                    "placeholders.round"
                );
                Ok(Step::Done)
            }
            Err(stopped) => cache_failure(cx, stopped.error),
        }
    }
}
