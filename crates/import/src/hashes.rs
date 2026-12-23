//! The Hashes pass: the duplicate hashes of the files the import stored without them (`hashes_owed`, while duplicates
//! detection was off). Each file is decoded as the import decodes it (`Analyzer::hash_image`, `Analyzer::video_file_hash`),
//! so its values are the import's own. The pairs they owe are the pairing pass's (`pairs_owed`, set by
//! `AnalysisWriter::store_hashes`).
//!
//! The owed set is built and sorted before the pipeline starts (`Cursor::build`: the `cursor.build` and `cursor.sort`
//! spans, D-2 of `docs/plans/IMPORT_TRACING_PLAN.md`), on the lane's thread, as a step of its own: its size is the pass's
//! total and its `pending.hashes`, and no reader waits on it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{Error, ListFeed, PassLevel, Result, file_label, file_unit, in_batch_tx, video_disk_path};
use pg_analysis::Failures;
use pg_analysis::analyze::Analyzer;
use pg_catalog::{Catalog, OwedHashes, PAGE_ROWS, WorkItem};
use pg_jobs::control::Control;
use pg_jobs::failure::Failed;
use pg_jobs::pipeline::{self, Batch, Halt, ItemError, Kept, Options, Order, Read, Settled};
use pg_model::ids::RootId;
use pg_model::media::Kind;
use pg_model::num::count_u64;
use pg_model::progress::PassPhase;
use pg_platform::mounts::MountTable;
use pg_span::{Counts as _, set_field};

/// The folder the owed set's sort is made in, when it outgrows a page: the catalog's own folder (the scratch root is not
/// yet the sorts' home: no caller of `ScratchRoot::open` exists), or the system's temporary folder for a catalog in memory.
fn sort_root(catalog: &Catalog) -> PathBuf {
    catalog
        .file()
        .and_then(|file| Path::new(file).parent())
        .filter(|folder| !folder.as_os_str().is_empty())
        .map_or_else(pg_platform::dirs::temp_folder, Path::to_path_buf)
}

/// What the hashes pass did over its files: the counts its report states.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    /// The files looked at, read or not.
    pub files: usize,
    /// Of those, the ones whose hashes couldn't be made: unreadable (they stay owed, for the next pass) or failed (stored
    /// as the import stores a failure: the file's analysis is an error, with no hashes to owe).
    pub failed: usize,
    /// Of the failed ones, those that couldn't be read (a locked file, an offline drive).
    pub unreadable: usize,
    /// The files whose hashes went into the catalog.
    pub stored: usize,
    /// Files changed while they were read: nothing stored, still owed.
    pub changed: usize,
    /// Files whose hashes the writer's guard refused (the file changed since it was listed): still owed.
    pub guard_rejected: usize,
    /// Videos stopped inside their hash (between two chunks): not hashed yet, still owed.
    pub stopped_in_hash: usize,
    /// The files the cursor gave that a stop left unrun: still owed.
    pub stopped: usize,
    /// The files the full-size fallback decoded, as libjpeg-turbo refused their JPEG (the span's `jpeg_fallbacks`).
    pub jpeg_fallbacks: usize,
    /// Every file owed was looked at (the pass wasn't stopped).
    pub complete: bool,
}

// The pass's steps and flows, on its span (`hashes.run`).
/// The owed set's cursor opened: its connection and S0 (the pass's thread).
const OPEN: pg_span::Class = pg_span::Class::step("hashes.open");
/// The hashes stored, batch by batch: one write transaction of the writer's thread, inside its flush.
const STORE: pg_span::Class = pg_span::Class::nested("hashes.store");
/// One file's store in its batch: a unit, reported when slow.
const STORE_FILE: pg_span::Class = pg_span::Class::nested("hashes.store_file").outlier_ms(1_000);
/// The flows: every item the writer was given (`hashes.sunk`) is one of the outcomes after it.
const SUNK: pg_span::Class = pg_span::Class::flow("hashes.sunk");
const STORED: pg_span::Class = pg_span::Class::flow("hashes.stored");
const FAILED: pg_span::Class = pg_span::Class::flow("hashes.failed");
const UNREADABLE: pg_span::Class = pg_span::Class::flow("hashes.unreadable");
const CHANGED: pg_span::Class = pg_span::Class::flow("hashes.changed");
const GUARD_REJECTED: pg_span::Class = pg_span::Class::flow("hashes.guard_rejected");
const STOPPED_IN_HASH: pg_span::Class = pg_span::Class::flow("hashes.stopped_in_hash");
const STOPPED: pg_span::Class = pg_span::Class::flow("hashes.stopped");
const OUTCOMES: &[&str] =
    &[STORED.name, FAILED.name, UNREADABLE.name, CHANGED.name, GUARD_REJECTED.name, STOPPED_IN_HASH.name, STOPPED.name];

/// Makes the owed hashes, committing in batches, each file read where `mounts` puts it. `still_wanted` is asked after
/// each batch: false ends the pass there, and what is left stays owed for the next round.
pub fn hash(
    catalog: &mut Catalog,
    mounts: &MountTable,
    opts: &Options,
    roots: &[RootId],
    still_wanted: &(dyn Fn() -> bool + Sync),
    ctl: &Control,
) -> Result<Stats> {
    hash_at(catalog, mounts, opts, roots, still_wanted, ctl, PassLevel::Info)
}

/// [`hash`], its span and records at `level` (the lane's round's).
pub fn hash_at(
    catalog: &mut Catalog,
    mounts: &MountTable,
    opts: &Options,
    roots: &[RootId],
    still_wanted: &(dyn Fn() -> bool + Sync),
    ctl: &Control,
    level: PassLevel,
) -> Result<Stats> {
    // The pass's span: the owed set's build and sort, and its phase. Its transactions' time is rolled up into it.
    let pass = run_span!(
        level,
        "hashes.run",
        pass = "hashes",
        tally_scope = true,
        pending = tracing::field::Empty,
        stored = tracing::field::Empty,
        unreadable = tracing::field::Empty,
        changed = tracing::field::Empty,
        guard_rejected = tracing::field::Empty,
        stopped_in_hash = tracing::field::Empty,
        stopped = tracing::field::Empty,
        jpeg_fallbacks = tracing::field::Empty,
        complete = tracing::field::Empty
    );
    let _pass = pass.enter();
    let scratch = sort_root(catalog);
    at_level!(
        level,
        batch = pg_catalog::PASS_BATCH,
        page_rows = PAGE_ROWS,
        scratch = %scratch.display(),
        roots = ?roots,
        "hashes.config"
    );
    // Gated on the Upgrade's import step (D32): while it waits, nothing is hashed and the pass is not complete.
    let opened = {
        let _open = pg_span::tally_timer(OPEN);
        pg_catalog::skip_while_upgrading(catalog.hashes_cursor(roots, &scratch))?
    };
    let Some(mut cursor) = opened else {
        tracing::debug!(pass = "hashes", reason = "upgrade pending", "pass.skipped");
        return Ok(Stats { complete: false, ..Stats::default() });
    };
    // The owed set, built and sorted now, before any reader starts (D-2): its count is the pass's total. A stop during
    // the build leaves everything owed.
    let Some(owed) = cursor.build(&|| ctl.stop_requested())? else {
        return Ok(Stats { complete: false, ..Stats::default() });
    };
    pass.total(owed);
    set_field(&pass, "pending", owed);
    pg_span::live(&pass).total(owed);
    if owed > 0 {
        at_level!(level, count = owed, "pending.hashes");
    } else {
        tracing::debug!(count = owed, "pending.hashes");
        return Ok(Stats { complete: true, ..Stats::default() });
    }
    let stats = Stats { complete: true, ..Stats::default() };
    // The phase ends when this is dropped, however the pass leaves.
    let _phase = ctl.begin(PassPhase::Hashes, owed);
    let completion = Options { order: Order::Completion, ..opts.clone() };
    let feed = ListFeed { cursor, ctl };
    let store_tally = pg_span::tally_handle(&pass, STORE);
    // The pass's analysis failures by class, over its workers: logged when it ends.
    let failures = Arc::new(Failures::default());
    let (state, result) = pipeline::batched_feed(
        pipeline::FeedPass { feed, opts: &completion, ctl },
        |item: &WorkItem, wide| {
            if item.kind == Kind::Video {
                // A video is read by FFmpeg, from its path, and streamed for its hash: its size is counted as read.
                return Read::Streamed { bytes: item.size };
            }
            pg_platform::names::set_full(wide, item.full(mounts).as_deref());
            Read::File
        },
        || Analyzer::with_failures(Arc::clone(&failures)).map_err(Error::Analysis),
        |analyzer, item: &WorkItem, bytes| {
            // A hash the analysis refuses is the file's failure, classed as the import classes it (`Failed::from`):
            // `Data` when it doesn't decode, `Read` when it couldn't be read (section 10, D4).
            let refused = |e| ItemError::File(Failed::from(Error::Analysis(e)));
            if item.kind == Kind::Video {
                // The hash opens the file by its disk path, as the import does. It is read in chunks, the stop looked for
                // between them (section 7): a stop is "not hashed yet", not a failure.
                let disk = video_disk_path(item, mounts);
                let stopped = || ctl.stop_requested();
                analyzer
                    .video_file_hash(&disk, &stopped)
                    .map(|h| h.map(|hash| (OwedHashes::Video(hash), false)))
                    .map_err(refused)
            } else {
                analyzer
                    .hash_image(bytes, item.turns)
                    .map(|h| Some((OwedHashes::Image(h.hashes), h.jpeg_fallback)))
                    .map_err(refused)
            }
        },
        Batch { size: pg_catalog::PASS_BATCH, every: None },
        None,
        pipeline::Sink::new((catalog, stats), |(catalog, stats), batch| {
            // The writer runs on a thread of its own, with no span of its own: its transaction is the pass's while it
            // stores.
            let _in_pass = pass.enter();
            flush(catalog, batch, stats, ctl, &store_tally).map(|()| still_wanted())
        }),
    );
    failures.log("hashes");
    let ended = match result {
        Ok(ended) => ended,
        Err(halt) => return Err(halt.into_pass()),
    };
    // Every owed file ended as one of the outcomes counted, or was skipped by its cursor; a stopped pass is not complete.
    let complete = matches!(ended, pipeline::Ended::Exhausted);
    if let pipeline::Ended::FeedFailed(failed) = ended {
        return Err(Halt::<Error>::Pipeline(failed).into_pass());
    }
    let (_, mut stats) = state;
    stats.complete = complete;
    // Every item the writer was given ended as one outcome: checked at the span's close.
    pg_span::balance(&pass, SUNK.name, OUTCOMES);
    pass.items(count_u64(stats.files));
    pass.failed(count_u64(stats.failed));
    set_field(&pass, "stored", count_u64(stats.stored));
    set_field(&pass, "unreadable", count_u64(stats.unreadable));
    set_field(&pass, "changed", count_u64(stats.changed));
    set_field(&pass, "guard_rejected", count_u64(stats.guard_rejected));
    set_field(&pass, "stopped_in_hash", count_u64(stats.stopped_in_hash));
    set_field(&pass, "stopped", count_u64(stats.stopped));
    set_field(&pass, "jpeg_fallbacks", count_u64(stats.jpeg_fallbacks));
    set_field(&pass, "complete", complete);
    Ok(stats)
}

/// Stores a batch: the hashes made (with whether their decode took the full-size fallback), the failures as the import
/// stores them, in one transaction. A file that couldn't be read stays owed; one that changed since it was listed is left
/// as it is (the writer's guard). The batch is the pass's `hashes.store` step, each file's store a unit of its own, and
/// its outcomes are the pass's flows, added once the batch is in.
fn flush(
    catalog: &mut Catalog,
    batch: &mut Kept<WorkItem, Option<(OwedHashes, bool)>, Error>,
    stats: &mut Stats,
    ctl: &Control,
    tally: &pg_span::TallyHandle,
) -> Result<()> {
    let mut step = tally.timer();
    step.items(count_u64(batch.len()));
    // One debug span per batch, a child of the pass (the writer runs inside it): the batch's first file, its files and
    // failures.
    let first_id = batch.first().map_or(0, |(item, _)| item.id.get());
    let batch_span = pg_span::pg_span!(tracing::Level::DEBUG, "hashes.batch", first_id = first_id);
    batch_span.items(count_u64(batch.len()));
    let _in_batch = batch_span.enter();
    let sunk = batch.len();
    let mut done = *stats;
    in_batch_tx(catalog, ctl, |tx| {
        let mut writer = tx.analysis_writer(pg_model::versions::IMPORT_VERSION)?;
        for (item, settled) in batch.drain(..) {
            // A stopped item was not run: it has no result, and is not counted as looked at (its cursor keeps its place).
            let result = match settled {
                Settled::Ran(result) => result,
                Settled::Stopped => {
                    done.stopped += 1;
                    continue;
                }
            };
            done.files += 1;
            let result = match result {
                Ok(hashes) => Ok(hashes),
                Err(ItemError::File(failed)) => Err(failed),
                // The pass's own error, met on an item: the batch stores nothing, and the pass ends with it.
                Err(ItemError::Pass(e)) => return Err(e),
            };
            let label = || file_label(&item);
            let _unit = pg_span::unit_here(STORE_FILE, file_unit(&item), &label);
            match result {
                Ok(Some((hashes, jpeg_fallback))) => {
                    done.jpeg_fallbacks += usize::from(jpeg_fallback);
                    if writer.store_hashes(&item, &hashes)? {
                        done.stored += 1;
                    } else {
                        done.guard_rejected += 1;
                    }
                }
                // Stopped inside its hash (a video's, section 7): not hashed yet. It stays owed and is not counted as looked
                // at, so the pass is not complete; the next round hashes it.
                Ok(None) => {
                    done.files = done.files.saturating_sub(1);
                    done.stopped_in_hash += 1;
                }
                // Changed while it was read: nothing is stored, and it stays owed, as the import leaves such a file pending. It is
                // marked unreadable for this run as well (D21, D23), so the list skips it until the next run (D11).
                // Not marked when the file changed since it was listed (the writer's guard): a guard rejection.
                Err(e) if e.is_changed() => {
                    if writer.store_hashes_unreadable(&item)? {
                        done.changed += 1;
                    } else {
                        done.guard_rejected += 1;
                    }
                }
                // A read that failed: its own mark (`hashes_unreadable_run`, D21), for this run.
                Err(e) if e.is_read() => {
                    if writer.store_hashes_unreadable(&item)? {
                        done.failed += 1;
                        done.unreadable += 1;
                    } else {
                        done.guard_rejected += 1;
                    }
                }
                Err(e) => {
                    if writer.store_failure(&item, e.text())? {
                        done.failed += 1;
                    } else {
                        done.guard_rejected += 1;
                    }
                }
            }
        }
        Ok(())
    })?;
    // Counted once the batch is in: a batch that failed stored nothing.
    batch_span.failed(count_u64(done.failed.saturating_sub(stats.failed)));
    // The outcomes of this batch: a failure that couldn't be read is counted once, as unreadable.
    let delta = |now: usize, before: usize| count_u64(now.saturating_sub(before));
    let unreadable = delta(done.unreadable, stats.unreadable);
    let failed = delta(done.failed, stats.failed).saturating_sub(unreadable);
    for (class, n) in [
        (SUNK, count_u64(sunk)),
        (STORED, delta(done.stored, stats.stored)),
        (FAILED, failed),
        (UNREADABLE, unreadable),
        (CHANGED, delta(done.changed, stats.changed)),
        (GUARD_REJECTED, delta(done.guard_rejected, stats.guard_rejected)),
        (STOPPED_IN_HASH, delta(done.stopped_in_hash, stats.stopped_in_hash)),
        (STOPPED, delta(done.stopped, stats.stopped)),
    ] {
        pg_span::tally_here(class, None, n);
    }
    *stats = done;
    Ok(())
}
