//! The import pass: every pending file is read once, in on-disk order, and analyzed from its header and container alone
//! (format, dimensions, orientation, frames, dates, rating; a video's probe). No pixel is decoded and no hash is made:
//! the duplicate hashes are the Hashes pass's (`hashes`, for the files stored owing them, `hashes_owed`), the placeholders
//! and thumbnails are the thumbnail crate's, and the tier-1 pairs are the pairing pass's (`pairs`). Results are committed in
//! batches: stopping at any point loses at most the current batch, and the next run picks up the rest from the catalog.
//!
//! A JPEG is read up to the end of its header (`pg_container::jpeg_import_bytes`: a block, then on as its segment lengths
//! say), so a camera file is not read whole for its facts. A PNG is read at its two ends (`pg_container::png_import_bytes`):
//! the chunks before its image data and those after it, without the image data; so a large PNG is not read whole either.
//!
//! **Tracing** (`docs/plans/IMPORT_TRACING_PLAN.md`, §3.5). Each pass opens one span of its own, `import.run`,
//! `hashes.run` or `pairing.run`, inside the lane's `pass.<name>` (a pass is one span name: C15), at the round's level
//! ([`PassLevel`]: debug while the lane's rounds keep failing). The span has a `tally_scope`: the pipeline's steps, the
//! analysis's (`analysis.meta`, `hashes.decode`, ...) and the store's are its tallies, and its flows balance at its close
//! (every item the cursor gave ends as exactly one outcome). Each pass logs its configuration first (`import.config`,
//! `hashes.config`, `pairing.config`), and each file is a unit (`pg_span::Unit::File`) in the reader, the worker and the
//! writer (`ListFeed`'s `unit`).

#![forbid(unsafe_code)]

/// A pass's own span at the round's level: `info`, or `debug` while the lane's rounds keep failing ([`PassLevel`]). The
/// level of a `tracing` span is part of its callsite, so each level is a callsite of its own.
macro_rules! run_span {
    ($level:expr, $name:literal $(, $($fields:tt)*)?) => {
        match $level {
            $crate::PassLevel::Info => pg_span::pg_span!(tracing::Level::INFO, $name $(, $($fields)*)?),
            $crate::PassLevel::Debug => pg_span::pg_span!(tracing::Level::DEBUG, $name $(, $($fields)*)?),
        }
    };
}

/// An event at the round's level ([`PassLevel`]), as [`run_span`] is a span at it.
macro_rules! at_level {
    ($level:expr, $($rest:tt)*) => {
        match $level {
            $crate::PassLevel::Info => tracing::info!($($rest)*),
            $crate::PassLevel::Debug => tracing::debug!($($rest)*),
        }
    };
}

pub mod hashes;
pub mod pairs;

use std::sync::Arc;

use pg_analysis::Failures;
use pg_analysis::analyze::Analyzer;
use pg_catalog::{Catalog, Cursor, PAGE_ROWS, Tx, WorkItem};
use pg_model::analysis::Analysis;
use pg_model::bytes::ByteUnits;
use pg_model::format::Format;
use pg_model::ids::RootId;
use pg_model::media::{Ext, Kind};
use pg_model::num::count_u64;
use pg_platform::mounts::MountTable;
use std::path::PathBuf;

use pg_jobs::control::Control;
use pg_jobs::failure::{Class, Failed};
use pg_jobs::pipeline::{self, Batch, Feed, FeedError, Halt, ItemError, Kept, Options, Order, Read, Settled};
use pg_model::progress::PassPhase;
use pg_span::{Counts as _, set_field};

/// The level of a pass's own span and its records: the lane's round's (a lane whose rounds keep failing runs its rounds at
/// debug, so a repeated failure does not flood the log at info).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PassLevel {
    /// The normal level.
    #[default]
    Info,
    /// A demoted round's.
    Debug,
}

/// A work cursor as a pipeline's feed: each page's totals go to the pass's control (a known total is left as it is, since a
/// skipped row never lowers it: D6; an unknown one goes up by the items it found), and the items are given at most as many
/// as the pipeline asks for. Each item is a unit, its file (`pg_span::Unit::File`), labelled by its size, extension and
/// kind; the rows the cursor examined are the feed's own count.
/// The import's list and the hashes' are both cursors of work items (`pg_catalog::Cursor`).
pub(crate) struct ListFeed<'a> {
    /// The cursor, which reads a page of its list at a time.
    pub(crate) cursor: Cursor<WorkItem>,
    /// The pass's control, which the totals go to.
    pub(crate) ctl: &'a Control,
}

impl Feed for ListFeed<'_> {
    type Item = WorkItem;

    fn next_page(&mut self, want: usize) -> std::result::Result<Option<Vec<WorkItem>>, FeedError> {
        let Some(page) = self.cursor.take(want.min(PAGE_ROWS)).map_err(feed_failure)? else {
            return Ok(None);
        };
        self.ctl.lower_total(page.skipped);
        self.ctl.raise_total(page.found);
        Ok(Some(page.items))
    }

    fn size_hint(&self) -> Option<usize> {
        self.cursor.size_hint()
    }

    fn examined(&self) -> Option<u64> {
        Some(self.cursor.examined())
    }

    fn unit(item: &WorkItem) -> Option<pg_span::Unit> {
        Some(file_unit(item))
    }

    fn volume(item: &WorkItem) -> Option<u64> {
        Some(item.folder_volume)
    }
}

/// A work item's unit: its file.
pub(crate) fn file_unit(item: &WorkItem) -> pg_span::Unit {
    pg_span::Unit::File(item.id.get().cast_unsigned())
}

/// A work item's label, for a unit reported as slow: its size, its name's extension and its kind.
pub(crate) fn file_label(item: &WorkItem) -> String {
    let ext = item.name.rsplit(|&b| b == b'.').next().filter(|ext| ext.len() < item.name.len()).unwrap_or_default();
    format!("{} bytes, .{}, {:?}", item.size, String::from_utf8_lossy(ext), item.kind)
}

/// A cursor's failure, as the pipeline's: a catalog read that fails is the pass's failure.
fn feed_failure(error: pg_catalog::Error) -> Failed {
    Failed::new(Class::Other, error)
}

/// What the import couldn't do: the analysis of a file failed, the catalog failed, the pipeline failed, or the pass's own
/// list didn't hold the item it was asked for.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The analysis of a file failed (see `pg_analysis::Error`): the file doesn't decode, or no analysis takes it.
    #[error(transparent)]
    Analysis(#[from] pg_analysis::Error),
    /// The catalog failed (see `pg_catalog::Error`).
    #[error(transparent)]
    Catalog(#[from] pg_catalog::Error),
    /// The pass's pipeline failed (see `pg_jobs::failure::Failed`).
    #[error(transparent)]
    Pass(#[from] Failed),
    /// The duplicate join was given more pictures than it takes (see `pg_dedup::TooManyPictures`).
    #[error(transparent)]
    Dedup(#[from] pg_dedup::join::TooManyPictures),
    /// An item the pass's list doesn't hold.
    #[error("{0}")]
    Invalid(&'static str),
}

/// The result of an import pass.
pub type Result<T> = std::result::Result<T, Error>;

impl From<Error> for Failed {
    /// A file whose analysis refuses it is a data failure, stored as failed; a file that couldn't be read is a read
    /// failure, left pending and recorded nowhere; anything else of the pass is ordinary.
    fn from(error: Error) -> Failed {
        match error {
            Error::Pass(failed) => failed,
            Error::Analysis(analysis) => {
                let class = if analysis.is_unreadable() { Class::Read } else { Class::Data };
                Failed::new(class, Error::Analysis(analysis))
            }
            Error::Catalog(_) | Error::Dedup(_) | Error::Invalid(_) => Failed::new(Class::Other, error),
        }
    }
}

/// The admission a JPEG takes before it is read: its header's first block (`pg_container::jpeg_import_bytes` reads 16 KiB,
/// then on to the header's end; the median header of a wallpaper set is under 1 KiB, the 99th percentile under 100 KiB). A
/// JPEG no longer than this is read whole.
const JPEG_HINT: usize = 16 * usize::KIB;

/// The bytes a PNG's gather is expected to need (its chunks before the image data, and the metadata after it): the
/// admission a PNG takes before it is read.
const PNG_HINT: usize = 64 * usize::KIB;

/// A PNG no longer than this is read whole: one read, where its gather makes two (the file's head and tail). The gather
/// is measured on larger files only.
const PNG_GATHER_FROM: usize = 256 * usize::KIB;

/// How the import reads an image named `name` of `size` bytes: the one rule, so a bench reads a file as the pass does.
/// The gathers are for the JPEG and PNG names: the format the name's last extension is (`Ext`, case-blind). The read is
/// chosen by name: another format under a JPEG's or a PNG's name is gathered as one too, and then read whole, as the
/// gather finds no header of that format. The gathers read through the pipeline's source (`pg_jobs::source::ReadSeek`), a
/// trait object: the container's readers take it by a reference to it, which is `Read + Seek` itself. (A video is not
/// read by the pipeline: the pass streams it.)
pub fn image_read(name: &[u8], size: u64) -> Read {
    let size = usize::try_from(size).unwrap_or(usize::MAX);
    let format = Ext::of_name_bytes(name).and_then(Ext::format);
    if size > JPEG_HINT && format == Some(Format::Jpeg) {
        return Read::Gather { hint: JPEG_HINT, gather: |mut file| pg_container::jpeg_import_bytes(&mut file) };
    }
    if size > PNG_GATHER_FROM && format == Some(Format::Png) {
        return Read::Gather { hint: PNG_HINT, gather: |mut file| pg_container::png_import_bytes(&mut file) };
    }
    Read::File
}

/// What the import pass did over the files it had to import: the counts its report states.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportStats {
    /// The files the pass had to import.
    pub pending: usize,
    /// The files imported and stored (their analyses, or their failures).
    pub files: usize,
    /// Of `files`, those that failed to import, recorded in the import ledger.
    pub failed: usize,
    /// Files changed while they were read (or being rewritten by the app): nothing stored, due again.
    pub changed: usize,
    /// Files whose result the writer's guard refused: the file changed since it was listed (its size, time or turns), so
    /// nothing was stored and it is due again.
    pub guard_rejected: usize,
    /// The files that couldn't be read this time (a locked file, an offline drive): nothing stored and nothing
    /// recorded, so they stay pending and are due again at the next pass.
    pub unreadable: usize,
    /// The files the cursor gave that a stop left unrun: still pending.
    pub stopped: usize,
    /// Every pending file was looked at: the pass wasn't stopped before the last batch.
    pub complete: bool,
}

/// What the writer has stored so far, by outcome: each item the cursor gave ends as exactly one of these.
#[derive(Default)]
struct Counts {
    /// Analyses stored.
    analysed: usize,
    /// Failures stored.
    failed: usize,
    changed: usize,
    guard_rejected: usize,
    unreadable: usize,
    stopped: usize,
    /// The batches stored.
    batches: u64,
}

impl Counts {
    /// The files stored: analyses and failures.
    fn files(&self) -> usize {
        self.analysed + self.failed
    }
}

// The import's steps and flows, on its span (`import.run`).
/// The list's cursor opened: its connection, S0 and the counts (the pass's thread).
const OPEN: pg_span::Class = pg_span::Class::step("import.open");
/// The analyses stored, batch by batch: each is one write transaction of the writer's thread, inside its flush.
const STORE: pg_span::Class = pg_span::Class::nested("import.store");
/// One file's store in its batch: a unit, reported when slow.
const STORE_FILE: pg_span::Class = pg_span::Class::nested("import.store_file").outlier_ms(1_000);
/// The flows: every item the writer was given (`import.sunk`) is one of the outcomes after it.
const SUNK: pg_span::Class = pg_span::Class::flow("import.sunk");
const ANALYSED: pg_span::Class = pg_span::Class::flow("import.analysed");
const FAILED: pg_span::Class = pg_span::Class::flow("import.failed");
const CHANGED: pg_span::Class = pg_span::Class::flow("import.changed");
const GUARD_REJECTED: pg_span::Class = pg_span::Class::flow("import.guard_rejected");
const UNREADABLE: pg_span::Class = pg_span::Class::flow("import.unreadable");
const STOPPED: pg_span::Class = pg_span::Class::flow("import.stopped");
const OUTCOMES: &[&str] =
    &[ANALYSED.name, FAILED.name, CHANGED.name, GUARD_REJECTED.name, UNREADABLE.name, STOPPED.name];

/// The pending files of the lanes' `roots` analyzed, and never stopped but by `ctl`.
pub fn import(
    catalog: &mut Catalog,
    mounts: &MountTable,
    opts: &Options,
    roots: &[RootId],
    ctl: &Control,
) -> Result<ImportStats> {
    import_while(catalog, mounts, opts, roots, &|| true, ctl)
}

/// Analyzes the pending files in `roots` (a file is in a root when a present link of it is in the root or below it), each
/// read where `mounts` puts it (one whose volume is mounted nowhere fails as unreadable, and is tried again). `still_wanted`
/// is asked after each batch: false ends the pass there, and the rest stays pending for the next round, which reads the
/// features again.
pub fn import_while(
    catalog: &mut Catalog,
    mounts: &MountTable,
    opts: &Options,
    roots: &[RootId],
    still_wanted: &(dyn Fn() -> bool + Sync),
    ctl: &Control,
) -> Result<ImportStats> {
    import_at(catalog, mounts, opts, roots, still_wanted, ctl, PassLevel::Info)
}

/// [`import_while`], its span and records at `level` (the lane's round's).
pub fn import_at(
    catalog: &mut Catalog,
    mounts: &MountTable,
    opts: &Options,
    roots: &[RootId],
    still_wanted: &(dyn Fn() -> bool + Sync),
    ctl: &Control,
    level: PassLevel,
) -> Result<ImportStats> {
    // The pass's span: the pending query before its phase, the phase, and the store's share (the `import.store` tally it
    // owns). Its transactions' time is rolled up into it at each child's close.
    let pass = run_span!(
        level,
        "import.run",
        pass = "import",
        tally_scope = true,
        pending = tracing::field::Empty,
        analysed = tracing::field::Empty,
        changed = tracing::field::Empty,
        guard_rejected = tracing::field::Empty,
        unreadable = tracing::field::Empty,
        stopped = tracing::field::Empty,
        complete = tracing::field::Empty
    );
    let _pass = pass.enter();
    at_level!(
        level,
        batch = pg_catalog::PASS_BATCH,
        page_rows = PAGE_ROWS,
        jpeg_hint = JPEG_HINT,
        png_hint = PNG_HINT,
        png_gather_from = PNG_GATHER_FROM,
        roots = ?roots,
        "import.config"
    );
    // The list is a cursor: its total is the root sets' pending files of the roots at its start (S0), read with the first
    // page's snapshot. Gated on the Upgrade's import step (D32): while it waits, the pass has nothing to do, and is not complete.
    let opened = {
        let _open = pg_span::tally_timer(OPEN);
        pg_catalog::skip_while_upgrading(catalog.import_cursor(roots))?
    };
    let Some(cursor) = opened else {
        tracing::debug!(pass = "import", reason = "upgrade pending", "pass.skipped");
        return Ok(ImportStats { complete: false, ..ImportStats::default() });
    };
    // The count is known from the root sets (`root_sets`, D17): the pass's total (the rate's denominator) and the `pending`
    // record.
    let total = cursor.total();
    let known = cursor.total_known();
    pass.total(total);
    pg_span::live(&pass).total(total);
    let pending = usize::try_from(total).unwrap_or(usize::MAX);
    if total > 0 {
        at_level!(level, count = total, known, "pending.import");
    } else {
        tracing::debug!(count = 0_u64, known, "pending.import");
    }
    let store_tally = pg_span::tally_handle(&pass, STORE);
    let mut stats = ImportStats { pending, complete: true, ..ImportStats::default() };
    // The volumes the pass reads: its progress is carried per volume (D13), the volumes of its roots.
    let carried_on = catalog.root_volumes(roots)?;
    if cursor.total_known() && total == 0 {
        // An empty list is a complete pass: what the volumes settled before is done.
        ctl.phase_ends(&PassPhase::Import, &carried_on, true);
        return Ok(stats);
    }

    // The phase ends when this is dropped, however the pass leaves. It resumes what the pass has settled on its volumes, when
    // its total is known: an unknown total stays unknown (a carried count would make it a known one).
    let _phase = if cursor.total_known() {
        ctl.begin_resumed(PassPhase::Import, total, &carried_on)
    } else {
        ctl.begin(PassPhase::Import, total)
    };
    let completion = Options { order: Order::Completion, ..opts.clone() };
    let feed = ListFeed { cursor, ctl };
    // The pass's analysis failures by class, over its workers: logged when it ends.
    let failures = Arc::new(Failures::default());

    let (state, result) = pipeline::batched_feed(
        pipeline::FeedPass { feed, opts: &completion, ctl },
        |item: &WorkItem, wide| {
            if item.kind == Kind::Video {
                // A video is read by FFmpeg, from its path: its size is counted as read.
                return Read::Streamed { bytes: item.size };
            }
            pg_platform::names::set_full(wide, item.full(mounts).as_deref());
            image_read(&item.name, item.size)
        },
        || Analyzer::with_failures(Arc::clone(&failures)).map_err(Error::Analysis),
        |analyzer, item: &WorkItem, bytes| {
            // An analysis that refuses the file is the file's failure: `Data` (recorded) when its bytes don't decode,
            // `Read` (left pending) when it couldn't be read. The one contract of the pipeline's passes (section 10, D4),
            // which `Failed::from` keeps. The worker runs it under the file's unit (the pipeline's `pipeline.work`).
            let refused = |e| ItemError::File(Failed::from(Error::Analysis(e)));
            if item.kind == Kind::Video {
                let disk = video_disk_path(item, mounts);
                analyzer.video(&disk, item.turns).map_err(refused)
            } else {
                analyzer.analyze(bytes, item.turns).map_err(refused)
            }
        },
        Batch { size: pg_catalog::PASS_BATCH, every: None },
        None,
        pipeline::Sink::new((catalog, Counts::default()), |(catalog, counts), batch| {
            // The writer runs on a thread of its own, with no span of its own: its transaction is the pass's while it
            // stores.
            let _in_pass = pass.enter();
            store(catalog, counts, batch, ctl, &store_tally).map(|()| still_wanted())
        }),
    );
    failures.log("import");
    let ended = match result {
        Ok(ended) => ended,
        Err(halt) => return Err(halt.into_pass()),
    };
    // Every item of the list ended as one of the outcomes counted, or was skipped by its cursor (the total went down by
    // it); a pass that was stopped before its list ended is not complete.
    let complete = matches!(ended, pipeline::Ended::Exhausted);
    ctl.phase_ends(&PassPhase::Import, &carried_on, complete);
    if let pipeline::Ended::FeedFailed(failed) = ended {
        return Err(Halt::<Error>::Pipeline(failed).into_pass());
    }
    let (_, counts) = state;
    // Every item the writer was given ended as one outcome: checked at the span's close.
    pg_span::balance(&pass, SUNK.name, OUTCOMES);
    stats.files = counts.files();
    stats.failed = counts.failed;
    stats.changed = counts.changed;
    stats.guard_rejected = counts.guard_rejected;
    stats.unreadable = counts.unreadable;
    stats.stopped = counts.stopped;
    stats.complete = complete;
    if !known {
        // Without a count at the start, the pending the pass saw is the files it ended.
        stats.pending = counts.files() + counts.changed + counts.guard_rejected + counts.unreadable;
    }
    pass.items(count_u64(stats.files));
    pass.failed(count_u64(stats.failed));
    set_field(&pass, "pending", count_u64(stats.pending));
    set_field(&pass, "analysed", count_u64(counts.analysed));
    set_field(&pass, "changed", count_u64(stats.changed));
    set_field(&pass, "guard_rejected", count_u64(stats.guard_rejected));
    set_field(&pass, "unreadable", count_u64(stats.unreadable));
    set_field(&pass, "stopped", count_u64(stats.stopped));
    set_field(&pass, "complete", complete);
    Ok(stats)
}

/// Stores a batch of analyses (or failures) in one transaction. It runs on the writer's thread (`pipeline::batched`),
/// while the workers analyze the next files; its time goes to `tally` (the pass's `import.store`). Each file's store is a
/// unit of its own (`import.store_file`), and the batch's outcomes are the pass's flows, added once the batch is in.
fn store(
    catalog: &mut Catalog,
    counts: &mut Counts,
    batch: &mut Kept<WorkItem, Analysis, Error>,
    ctl: &Control,
    tally: &pg_span::TallyHandle,
) -> Result<()> {
    let mut store = tally.timer();
    store.items(count_u64(batch.len()));
    // One debug span per batch, a child of the pass (the writer runs inside it): the batch's number, its first file, its
    // items and failures.
    let first_id = batch.first().map_or(0, |(item, _)| item.id.get());
    let batch_span =
        pg_span::pg_span!(tracing::Level::DEBUG, "import.batch", batch = counts.batches + 1, first_id = first_id);
    batch_span.items(count_u64(batch.len()));
    let _in_batch = batch_span.enter();
    let mut done = Counts { batches: counts.batches, ..Counts::default() };
    let sunk = batch.len();
    // The files this batch settles (stored, or marked for this run), each with its volume and whether it failed: what a
    // resumed pass carries, counted once the transaction is in.
    let mut settled_files: Vec<(u64, bool)> = Vec::with_capacity(sunk);
    in_batch_tx(catalog, ctl, |tx| {
        let mut writer = tx.analysis_writer(pg_model::versions::IMPORT_VERSION)?;
        for (item, settled) in batch.drain(..) {
            // A stopped item was not run: it has no result, and counts as nothing (its cursor keeps its place).
            let result = match settled {
                Settled::Ran(result) => result,
                Settled::Stopped => {
                    done.stopped += 1;
                    continue;
                }
            };
            let result = match result {
                Ok(a) => Ok(a),
                Err(ItemError::File(failed)) => Err(failed),
                // The pass's own error, met on an item: the batch stores nothing, and the pass ends with it.
                Err(ItemError::Pass(e)) => return Err(e),
            };
            let label = || file_label(&item);
            let _unit = pg_span::unit_here(STORE_FILE, file_unit(&item), &label);
            match result {
                Ok(a) => {
                    if writer.store_analysis(&item, &a)? {
                        done.analysed += 1;
                        settled_files.push((item.folder_volume, false));
                    } else {
                        done.guard_rejected += 1;
                    }
                }
                // Changed while it was read whole (section 7): its bytes are no version of the file, so nothing is analysed,
                // and the file stays pending. It is marked unreadable for this run as well (D23): a change during the read is
                // a read failure, so the list skips it until the next run (D11), and its next scan sees the change.
                Err(e) if e.is_changed() => {
                    // Not marked when the file changed since it was listed (the writer's guard): a guard rejection.
                    if writer.store_unreadable(&item)? {
                        done.changed += 1;
                        settled_files.push((item.folder_volume, true));
                    } else {
                        done.guard_rejected += 1;
                    }
                }
                // A read that failed is not a result of the file: no analysis is stored, and the file stays pending, marked
                // unreadable for this run (D11, D15's import mark), and due again at the next run (any media;
                // BACKGROUND_JOB_AUDIT_FIXES D7).
                Err(e) if e.is_read() => {
                    if writer.store_unreadable(&item)? {
                        done.unreadable += 1;
                        settled_files.push((item.folder_volume, true));
                    } else {
                        done.guard_rejected += 1;
                    }
                }
                Err(e) => {
                    if writer.store_failure(&item, e.text())? {
                        done.failed += 1;
                        settled_files.push((item.folder_volume, true));
                    } else {
                        done.guard_rejected += 1;
                    }
                }
            }
        }
        Ok(())
    })?;
    // Counted once the batch is in: a batch that failed stored nothing.
    for (volume, failed) in settled_files {
        ctl.carry(&PassPhase::Import, volume, failed);
    }
    counts.batches += 1;
    counts.analysed += done.analysed;
    counts.failed += done.failed;
    counts.changed += done.changed;
    counts.guard_rejected += done.guard_rejected;
    counts.unreadable += done.unreadable;
    counts.stopped += done.stopped;
    batch_span.failed(count_u64(done.failed));
    for (class, n) in [
        (SUNK, sunk),
        (ANALYSED, done.analysed),
        (FAILED, done.failed),
        (CHANGED, done.changed),
        (GUARD_REJECTED, done.guard_rejected),
        (UNREADABLE, done.unreadable),
        (STOPPED, done.stopped),
    ] {
        pg_span::tally_here(class, None, count_u64(n));
    }
    Ok(())
}

/// The disk path a video of `work` is opened by where `mounts` puts it, for the analysis and the hash alike. FFmpeg
/// opens the file by its disk path: the plain one would lose a trailing dot or space in a folder's name, and open a
/// sibling's file. A video whose volume is mounted nowhere is opened at no path, which fails as a file not found.
pub(crate) fn video_disk_path(item: &WorkItem, mounts: &MountTable) -> PathBuf {
    pg_platform::names::disk_path_of(&item.full(mounts).unwrap_or_default())
}

/// Runs `store` in one write transaction, which commits once `store` returns Ok (a `store` that fails commits nothing),
/// then tells the failure ledger it may have moved. The import's failure ledger is kept by the catalog's triggers on the
/// analyses, whose changes don't show in a statement's count: every batch committed may have moved it, so whoever shows
/// it reads it again (cheap, and the reads coalesce). Shared by the import and the hashes passes.
pub(crate) fn in_batch_tx<T>(
    catalog: &mut Catalog,
    ctl: &Control,
    store: impl FnOnce(&Tx<'_>) -> Result<T>,
) -> Result<T> {
    let tx = catalog.tx()?;
    let out = store(&tx)?;
    tx.commit()?;
    ctl.ledger_changed();
    Ok(out)
}
