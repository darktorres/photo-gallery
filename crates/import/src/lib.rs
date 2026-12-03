//! The import pass: every pending file is read once, in on-disk order, and analyzed from its header and container alone
//! (format, dimensions, orientation, frames, dates, rating; a video's probe). No pixel is decoded and no hash is made:
//! the duplicate hashes are the Hashes pass's (`hashes`, for the files stored owing them, `hashes_owed`), the placeholders
//! and thumbnails are the thumbnail crate's, and the tier-1 pairs are the pairing pass's (`pairs`). Results are committed in
//! batches: stopping at any point loses at most the current batch, and the next run picks up the rest from the catalog.
//!
//! A JPEG is read up to the end of its header (`pg_container::jpeg_import_bytes`: a block, then on as its segment lengths
//! say), so a camera file is not read whole for its facts. A PNG is read at its two ends (`pg_container::png_import_bytes`):
//! the chunks before its image data and those after it, without the image data; so a large PNG is not read whole either.

#![forbid(unsafe_code)]

pub mod hashes;
pub mod pairs;

use pg_analysis::analyze::Analyzer;
use pg_catalog::{Catalog, Cursor, PAGE_ROWS, Tx, WorkItem};
use pg_model::analysis::Analysis;
use pg_model::format::Format;
use pg_model::media::{Ext, Kind};
use pg_model::num::count_u64;
use pg_platform::mounts::MountTable;
use std::path::PathBuf;

use pg_jobs::control::Control;
use pg_jobs::failure::{Class, Failed};
use pg_jobs::pipeline::{self, Batch, Feed, FeedError, Halt, ItemError, Kept, Options, Order, Read, Settled};
use pg_model::progress::PassPhase;
use pg_span::Counts as _;

/// A work cursor as a pipeline's feed: each page's totals go to the pass's control (a known total is left as it is, since a
/// skipped row lowers a known total: D6; an unknown one goes up by the items it found), and the items are given at most as many
/// as the pipeline asks for.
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
const JPEG_HINT: usize = 16 << 10;

/// The bytes a PNG's gather is expected to need (its chunks before the image data, and the metadata after it): the
/// admission a PNG takes before it is read.
const PNG_HINT: usize = 64 << 10;

/// A PNG no longer than this is read whole: one read, where its gather makes two (the file's head and tail). The gather
/// is measured on larger files only.
const PNG_GATHER_FROM: usize = 256 << 10;

/// What the import pass did over the files it had to import: the counts its report states.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportStats {
    /// The files the pass had to import.
    pub pending: usize,
    /// The files imported and stored.
    pub files: usize,
    /// The files that failed to import, recorded in the import ledger.
    pub failed: usize,
    /// Files changed while they were read (or being rewritten by the app): nothing stored, due again.
    pub changed: usize,
    /// The files that couldn't be read this time (a locked file, an offline drive): nothing stored and nothing
    /// recorded, so they stay pending and are due again at the next pass.
    pub unreadable: usize,
    /// Every pending file was looked at: the pass wasn't stopped before the last batch.
    pub complete: bool,
}

/// What the writer has stored so far.
#[derive(Default)]
struct Counts {
    files: usize,
    failed: usize,
    changed: usize,
    unreadable: usize,
}

/// The pending files analyzed, and never stopped but by `ctl`.
pub fn import(
    catalog: &mut Catalog,
    mounts: &MountTable,
    opts: &Options,
    volumes: &pg_catalog::VolumeSet,
    ctl: &Control,
) -> Result<ImportStats> {
    import_while(catalog, mounts, opts, volumes, &|| true, ctl)
}

/// Analyzes the pending files of `volumes`, each read where `mounts` puts it (one whose volume is mounted nowhere fails
/// as unreadable, and is tried again). `still_wanted` is asked after each batch: false ends the pass there, and the
/// rest stays pending for the next round, which reads the features again.
pub fn import_while(
    catalog: &mut Catalog,
    mounts: &MountTable,
    opts: &Options,
    volumes: &pg_catalog::VolumeSet,
    still_wanted: &(dyn Fn() -> bool + Sync),
    ctl: &Control,
) -> Result<ImportStats> {
    // The pass's span: the pending query before its phase, the phase, and the store's share (the `import.store` tally it
    // owns). Its transactions' time is rolled up into it at each child's close.
    let pass = pg_span::pg_span!(
        tracing::Level::INFO,
        "pass.import",
        pass = "import",
        tally_scope = true,
        pending = tracing::field::Empty,
        changed = tracing::field::Empty
    );
    let _pass = pass.enter();
    // The list is a cursor: its total is the counts' pending files at its start (S0), read with the first page's snapshot.
    // Gated on the Upgrade's import step (D32): while it waits, the pass has nothing to do, and is not complete.
    let Some(cursor) = pg_catalog::skip_while_upgrading(catalog.import_cursor(volumes))? else {
        return Ok(ImportStats { pending: 0, files: 0, failed: 0, changed: 0, unreadable: 0, complete: false });
    };
    // The count is known from the counts row: the pass's total (the rate's denominator) and the `pending` record.
    let total = cursor.total();
    let known = cursor.total_known();
    pass.total(total);
    let pending = usize::try_from(total).unwrap_or(usize::MAX);
    if total > 0 {
        tracing::info!(count = total, "pending.import");
    } else {
        tracing::debug!(count = 0_u64, "pending.import");
    }
    let store_tally = pg_span::tally_handle(&pass, STORE);
    let mut stats = ImportStats { pending, files: 0, failed: 0, changed: 0, unreadable: 0, complete: true };
    if cursor.total_known() && total == 0 {
        return Ok(stats);
    }

    // The phase ends when this is dropped, however the pass leaves.
    let _phase = ctl.begin(PassPhase::Import, total);
    let completion = Options { order: Order::Completion, ..opts.clone() };
    let feed = ListFeed { cursor, ctl };

    let (state, result) = pipeline::batched_feed(
        pipeline::FeedPass { feed, opts: &completion, ctl },
        |item: &WorkItem, wide| {
            if item.kind == Kind::Video {
                // A video is read by FFmpeg, from its path: its size is counted as read.
                return Read::Streamed { bytes: item.size };
            }
            pg_platform::names::set_full(wide, item.full(mounts).as_deref());
            let size = usize::try_from(item.size).unwrap_or(usize::MAX);
            // The gathers read through the pipeline's source (`pg_jobs::source::ReadSeek`), a trait object: the
            // container's readers take it by a reference to it, which is `Read + Seek` itself.
            // The gathers are for the JPEG and PNG names: the format the name's last extension is (`Ext`, case-blind). The
            // read is chosen by name: another format under a JPEG's or a PNG's name is gathered as one too, and then read
            // whole, as the gather finds no header of that format.
            let format = Ext::of_name_bytes(&item.name).and_then(Ext::format);
            if size > JPEG_HINT && format == Some(Format::Jpeg) {
                return Read::Gather { hint: JPEG_HINT, gather: |mut file| pg_container::jpeg_import_bytes(&mut file) };
            }
            if size > PNG_GATHER_FROM && format == Some(Format::Png) {
                return Read::Gather { hint: PNG_HINT, gather: |mut file| pg_container::png_import_bytes(&mut file) };
            }
            Read::File
        },
        || Analyzer::new().map_err(Error::Analysis),
        |analyzer, item: &WorkItem, bytes| {
            // An analysis that refuses the file is the file's failure: `Data` (recorded) when its bytes don't decode,
            // `Read` (left pending) when it couldn't be read. The one contract of the pipeline's passes (section 10, D4),
            // which `Failed::from` keeps.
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
    let ended = match result {
        Ok(ended) => ended,
        Err(halt) => return Err(halt.into_pass()),
    };
    // Every item of the list ended as one of the outcomes counted, or was skipped by its cursor (the total went down by
    // it); a pass that was stopped before its list ended is not complete.
    let complete = matches!(ended, pipeline::Ended::Exhausted);
    if let pipeline::Ended::FeedFailed(failed) = ended {
        return Err(Halt::<Error>::Pipeline(failed).into_pass());
    }
    let (_, counts) = state;
    stats.files = counts.files;
    stats.failed = counts.failed;
    stats.changed = counts.changed;
    stats.unreadable = counts.unreadable;
    stats.complete = complete;
    if !known {
        // Without a count at the start, the pending the pass saw is the files it ended.
        stats.pending = counts.files + counts.changed + counts.unreadable;
    }
    pass.items(count_u64(stats.files));
    pass.failed(count_u64(stats.failed));
    pass.record("pending", count_u64(stats.pending));
    pass.record("changed", count_u64(stats.changed));
    Ok(stats)
}

/// The analyses stored, batch by batch: each is one write transaction of the writer's thread.
const STORE: pg_span::Class = pg_span::Class { name: "import.store", timed: true, rollup: false };

/// Stores a batch of analyses (or failures) in one transaction. It runs on the writer's thread (`pipeline::batched`),
/// while the workers analyze the next files; its time goes to `tally` (the pass's `import.store`).
fn store(
    catalog: &mut Catalog,
    counts: &mut Counts,
    batch: &mut Kept<WorkItem, Analysis, Error>,
    ctl: &Control,
    tally: &pg_span::TallyHandle,
) -> Result<()> {
    let mut store = tally.timer();
    store.items(count_u64(batch.len()));
    // One debug span per batch, a child of the pass (the writer runs inside it): the batch's items and failures.
    let batch_span = pg_span::pg_span!(tracing::Level::DEBUG, "import.store");
    batch_span.items(count_u64(batch.len()));
    let failed_before = counts.failed;
    let _in_batch = batch_span.enter();
    let stored = in_batch_tx(catalog, ctl, |tx| {
        let mut writer = tx.analysis_writer(pg_model::versions::IMPORT_VERSION)?;
        for (item, settled) in batch.drain(..) {
            // A stopped item was not run: it has no result, and counts as nothing (its cursor keeps its place).
            let result = match settled {
                Settled::Ran(result) => result,
                Settled::Stopped => continue,
            };
            let result = match result {
                Ok(a) => Ok(a),
                Err(ItemError::File(failed)) => Err(failed),
                // The pass's own error, met on an item: the batch stores nothing, and the pass ends with it.
                Err(ItemError::Pass(e)) => return Err(e),
            };
            match result {
                Ok(a) => {
                    if !writer.store_analysis(&item, &a)? {
                        counts.changed += 1;
                        continue;
                    }
                }
                // Changed while it was read whole (section 7): its bytes are no version of the file, so nothing is stored,
                // and the file stays pending (its next scan sees the new size and time as well).
                Err(e) if e.is_changed() => {
                    counts.changed += 1;
                    continue;
                }
                // A read that failed is not a result of the file: nothing is stored or recorded, and the file stays
                // pending, due again at the next pass (any media; BACKGROUND_JOB_AUDIT_FIXES D7).
                Err(e) if e.is_read() => {
                    counts.unreadable += 1;
                    continue;
                }
                Err(e) => {
                    if !writer.store_failure(&item, e.text())? {
                        counts.changed += 1;
                        continue;
                    }
                    counts.failed += 1;
                }
            }
            counts.files += 1;
        }
        Ok(())
    });
    batch_span.failed(count_u64(counts.failed.saturating_sub(failed_before)));
    stored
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
