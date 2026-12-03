//! The Hashes pass: the duplicate hashes of the files the import stored without them (`hashes_owed`, while duplicates
//! detection was off). Each file is decoded as the import decodes it (`Analyzer::hash_image`, `Analyzer::video_file_hash`),
//! so its values are the import's own. The pairs they owe are the pairing pass's (`pairs_owed`, set by
//! `AnalysisWriter::store_hashes`).

use std::path::{Path, PathBuf};

use crate::{Error, ListFeed, Result, in_batch_tx, video_disk_path};
use pg_analysis::analyze::Analyzer;
use pg_catalog::{Catalog, OwedHashes, WorkItem};
use pg_jobs::control::Control;
use pg_jobs::failure::Failed;
use pg_jobs::pipeline::{self, Batch, Halt, ItemError, Kept, Options, Order, Read, Settled};
use pg_model::media::Kind;
use pg_model::num::count_u64;
use pg_model::progress::PassPhase;
use pg_platform::mounts::MountTable;
use pg_span::Counts as _;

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
#[derive(Clone, Copy, Debug)]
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
    /// The files the full-size fallback decoded, as libjpeg-turbo refused their JPEG (the span's `jpeg_fallbacks`).
    pub jpeg_fallbacks: usize,
    /// Every file owed was looked at (the pass wasn't stopped).
    pub complete: bool,
}

/// Makes the owed hashes, committing in batches, each file read where `mounts` puts it. `still_wanted` is asked after
/// each batch: false ends the pass there, and what is left stays owed for the next round.
pub fn hash(
    catalog: &mut Catalog,
    mounts: &MountTable,
    opts: &Options,
    volumes: &pg_catalog::VolumeSet,
    still_wanted: &(dyn Fn() -> bool + Sync),
    ctl: &Control,
) -> Result<Stats> {
    // The pass's span: its pending query (a child) and its phase. Its transactions' time is rolled up into it.
    let pass = pg_span::pg_span!(
        tracing::Level::INFO,
        "pass.hashes",
        pass = "hashes",
        tally_scope = true,
        jpeg_fallbacks = tracing::field::Empty
    );
    let _pass = pass.enter();
    // The owed set is a cursor: its total is unknown (no counts row holds it), so the phase's total is what the cursor has
    // found so far, and it grows as the pages are read.
    // Gated on the Upgrade's import step (D32): while it waits, nothing is hashed and the pass is not complete.
    let Some(cursor) = pg_catalog::skip_while_upgrading(catalog.hashes_cursor(volumes, &sort_root(catalog)))? else {
        return Ok(Stats { files: 0, failed: 0, unreadable: 0, stored: 0, jpeg_fallbacks: 0, complete: false });
    };
    let stats = Stats { files: 0, failed: 0, unreadable: 0, stored: 0, jpeg_fallbacks: 0, complete: true };
    // The phase ends when this is dropped, however the pass leaves.
    let _phase = ctl.begin(PassPhase::Hashes, cursor.total());
    let completion = Options { order: Order::Completion, ..opts.clone() };
    let feed = ListFeed { cursor, ctl };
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
        || Analyzer::new().map_err(Error::Analysis),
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
            flush(catalog, batch, stats, ctl).map(|()| still_wanted())
        }),
    );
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
    pass.items(count_u64(stats.files));
    pass.failed(count_u64(stats.failed));
    pass.record("jpeg_fallbacks", count_u64(stats.jpeg_fallbacks));
    Ok(stats)
}

/// Stores a batch: the hashes made (with whether their decode took the full-size fallback), the failures as the import
/// stores them, in one transaction. A file that couldn't be read stays owed; one that changed since it was listed is left
/// as it is (the writer's guard).
fn flush(
    catalog: &mut Catalog,
    batch: &mut Kept<WorkItem, Option<(OwedHashes, bool)>, Error>,
    stats: &mut Stats,
    ctl: &Control,
) -> Result<()> {
    // One debug span per batch, a child of the pass (the writer runs inside it): the batch's files and failures.
    let batch_span = pg_span::pg_span!(tracing::Level::DEBUG, "hashes.store");
    batch_span.items(count_u64(batch.len()));
    let _in_batch = batch_span.enter();
    let mut done = *stats;
    in_batch_tx(catalog, ctl, |tx| {
        let mut writer = tx.analysis_writer(pg_model::versions::IMPORT_VERSION)?;
        for (item, settled) in batch.drain(..) {
            // A stopped item was not run: it has no result, and is not counted as looked at (its cursor keeps its place).
            let result = match settled {
                Settled::Ran(result) => result,
                Settled::Stopped => continue,
            };
            done.files += 1;
            let result = match result {
                Ok(hashes) => Ok(hashes),
                Err(ItemError::File(failed)) => Err(failed),
                // The pass's own error, met on an item: the batch stores nothing, and the pass ends with it.
                Err(ItemError::Pass(e)) => return Err(e),
            };
            match result {
                Ok(Some((hashes, jpeg_fallback))) => {
                    done.jpeg_fallbacks += usize::from(jpeg_fallback);
                    if writer.store_hashes(&item, &hashes)? {
                        done.stored += 1;
                    }
                }
                // Stopped inside its hash (a video's, section 7): not hashed yet. It stays owed and is not counted as looked
                // at, so the pass is not complete; the next round hashes it.
                Ok(None) => done.files = done.files.saturating_sub(1),
                // Changed while it was read: nothing is stored, and it stays owed, as the import leaves such a file pending.
                Err(e) if e.is_changed() => {}
                Err(e) if e.is_read() => {
                    done.failed += 1;
                    done.unreadable += 1;
                }
                Err(e) => {
                    done.failed += 1;
                    writer.store_failure(&item, e.text())?;
                }
            }
        }
        Ok(())
    })?;
    // Counted once the batch is in: a batch that failed stored nothing.
    batch_span.failed(count_u64(done.failed.saturating_sub(stats.failed)));
    *stats = done;
    Ok(())
}
