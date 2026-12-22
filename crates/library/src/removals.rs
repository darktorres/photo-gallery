//! Finishing the removals of folders from the library (`Catalog::begin_removal`): the folder's files are hidden, then deleted
//! from the catalog batch by batch, with their thumbnails, and its folders go; the catalog's free pages are given back and
//! the thumbnail cache's orphans are dropped. [`finish`] is the one place this runs: the library's delete job runs [`drive`]
//! as a job of its own (with a progress row and a pause), after its hide job has hidden each folder; a command, or the app
//! when the library is not running, runs [`finish`] on the caller. Every step is idempotent, so a removal interrupted
//! anywhere is finished by the next call.
//!
//! The run's log (section 3.7 of the import tracing plan): a drive is the span `removal.drive`, the scope of its steps. The
//! catalog's steps (`removal.page`, `removal.batch_files`, `removal.delete`, `removal.watermark`, `removal.finish`) are
//! exclusive steps of the thread, and so are this module's between them: `removal.forget` (a batch's thumbnails), then
//! `removal.checkpoint`, `removal.shrink`, `removal.sweep` and `removal.cache_shrink` at the end. The drive ends with an
//! info summary (`removal.finished`).

use std::ops::ControlFlow;

use crate::{Error, Result};
use pg_catalog::{Catalog, Driven};
use pg_model::ids::FileId;
use pg_model::location::Location;
use pg_model::num::count_u64;
use pg_span::{Class as Step, Counts};
use pg_thumbcache::ThumbCache;

/// A batch's thumbnails forgotten, before the batch is deleted. Items: the files.
const FORGET: Step = Step::step("removal.forget");
/// The deletes moved from the WAL into the file (PASSIVE).
const CHECKPOINT: Step = Step::step("removal.checkpoint");
/// The catalog's free pages given back (`Catalog::shrink`).
const SHRINK: Step = Step::step("removal.shrink");
/// The sweep of the cache's orphans: the catalog's ids merged with the cache's (`sweep_orphans`). Items: the entries
/// looked at. The forgets of the orphans it finds are `removal.sweep.forget`, nested in it.
const SWEEP: Step = Step::step("removal.sweep");
/// A chunk of the sweep's orphans forgotten, inside the sweep. Items: the files.
const SWEEP_FORGET: Step = Step::nested("removal.sweep.forget");
/// The cache's free pages given back (`ThumbCache::shrink_all`).
const CACHE_SHRINK: Step = Step::step("removal.cache_shrink");

/// The orphans the sweep holds before it forgets them, a chunk at a time: the sweep's memory is this, whatever the number
/// of orphans (D-7). The cache's writer forgets a chunk in transactions of `FORGET_CHUNK` files.
const SWEEP_CHUNK: usize = 4096;

/// What [`finish`] and [`drive`] did: the removals' deletes, and apart from them the sweep of the cache's orphans
/// (section 10, D12). The folder is hidden and deleted whatever the sweep came to, so a failed sweep is not the removal's
/// failure: its caller says it (`CacheNotSwept`) or clears that state, and a later sweep drops what this one couldn't.
#[derive(Debug)]
pub struct Finished {
    /// The removals' deletes.
    pub driven: Driven,
    /// The sweep's outcome: the files whose thumbnails it dropped, or why it couldn't.
    pub swept: Result<usize>,
}

impl std::ops::Deref for Finished {
    type Target = Driven;

    fn deref(&self) -> &Driven {
        &self.driven
    }
}

/// Finishes every removal not finished. `progress` is told how many files each batch is about to delete, before the
/// batch goes, and returns `false` to stop (the removal then waits for the next call). The batch's thumbnails are
/// forgotten first; a thumbnail that could not be forgotten is not a reason to keep the removal from going on, so the
/// first such failure is told as the sweep's (`Finished::swept`) after the rest is done, and the sweep at the end drops
/// what it can.
pub fn finish(catalog: &Catalog, thumbs: &ThumbCache, progress: &mut dyn FnMut(usize) -> bool) -> Result<Finished> {
    let markers = catalog.removal_markers()?;
    let mut hidden = 0;
    for marker in &markers {
        hidden += catalog.hide_pages(&marker.location)?;
    }
    tracing::info!(folders = count_u64(markers.len()), hidden, "removal.hidden");
    let folders: Vec<Location> = markers.into_iter().map(|marker| marker.location).collect();
    drive(catalog, thumbs, &folders, progress)
}

/// The deletes of [`finish`], for the removals at `folders`, once their folders are hidden: their files go batch by batch,
/// each batch's thumbnails forgotten before it, then the free pages are given back and the orphans dropped. The library's
/// delete job calls this for the removals its hide job has hidden under their parks (section 1); a caller with no lanes to
/// park uses [`finish`].
pub fn drive(
    catalog: &Catalog,
    thumbs: &ThumbCache,
    folders: &[Location],
    progress: &mut dyn FnMut(usize) -> bool,
) -> Result<Finished> {
    // The drive's span: the scope of its steps and the catalog's, and of the transactions they make.
    let span = pg_span::pg_span!(
        tracing::Level::INFO,
        "removal.drive",
        folders = count_u64(folders.len()),
        tally_scope = true
    );
    let _entered = span.enter();
    let mut forget_failed = None;
    let driven = catalog.drive_removals_of(folders, &mut |ids| {
        let ids: Vec<FileId> = ids.iter().map(|&id| FileId::new(id)).collect();
        {
            let mut step = pg_span::tally_timer(FORGET);
            step.items(count_u64(ids.len()));
            // The first failure is kept; every batch's forget still runs.
            let failed = thumbs.forget_many(&ids).err();
            forget_failed = forget_failed.take().or(failed);
        }
        pg_span::live(&span).items(count_u64(ids.len()));
        progress(ids.len())
    })?;
    // The deletes are in the WAL: this job moves them into the file at the end of its work (PASSIVE).
    {
        let _step = pg_span::tally_timer(CHECKPOINT);
        // `catalog.checkpoint` records what it did (its frames and the log's size before and after), so the pass has no
        // use for the row it returns.
        catalog.checkpoint_passive_by("removal").map(|_| ())?;
    }
    {
        let _step = pg_span::tally_timer(SHRINK);
        catalog.shrink()?;
    }
    // The sweep's outcome is returned, not the removal's failure (D12).
    let swept = sweep_orphans(thumbs, catalog);
    // The forgotten thumbnails' pages go back to the file system too (the cache keeps a little free space, as its own
    // maintenance does, and gives the rest back).
    let shrunk = {
        let _step = pg_span::tally_timer(CACHE_SHRINK);
        thumbs.shrink_all()
    };
    let forget_ok = forget_failed.is_none();
    let shrink_ok = shrunk.is_ok();
    // A thumbnail the cache could not forget or give its pages back is the cache's failure, not the removal's: the folder
    // is hidden and its files deleted already, so it is told as the sweep's (`CacheNotSwept`), not as a failed removal.
    let swept = match forget_failed.or_else(|| shrunk.err()) {
        Some(e) => Err(Error::Cache(e)),
        None => swept,
    };
    span.items(driven.files);
    tracing::info!(
        folders = count_u64(folders.len()),
        files = driven.files,
        deferred = driven.deferred,
        stopped = driven.stopped,
        swept = swept.as_ref().ok().map(|n| count_u64(*n)),
        swept_ok = swept.is_ok(),
        forget_ok,
        cache_shrink_ok = shrink_ok,
        "removal.finished"
    );
    Ok(Finished { driven, swept })
}

/// Drops the thumbnails of the files the catalog no longer has (section 10, D11): what a removal left behind, or an entry of
/// a catalog that was rebuilt. The catalog's id high-water mark is read first (ids are never reused): an entry at or below
/// it whose file is absent was deleted for good, and a file added during the merge is above it. The catalog's file ids and
/// the cache's entries are then streamed in id order, each on its owner's connection, and merged: no file is attached to
/// the other. The orphans are forgotten as the merge finds them, `SWEEP_CHUNK` at a time, so the sweep holds one chunk
/// whatever their number (D-7): an entry forgotten is behind both streams, which read on. Returns how many files'
/// thumbnails were dropped.
pub fn sweep_orphans(thumbs: &ThumbCache, catalog: &Catalog) -> Result<usize> {
    let mut step = pg_span::tally_timer(SWEEP);
    let _named = pg_span::in_statement("removal.sweep");
    let high = catalog.thumb_high_water()?;
    let mut orphans = Orphans { thumbs, chunk: Vec::with_capacity(SWEEP_CHUNK), dropped: 0, failed: None };
    let mut entry_error: Option<pg_thumbcache::Error> = None;
    let mut examined: u64 = 0;
    let walked = thumbs.with_entry_ids(high, |next| {
        let mut entry = pull(next, &mut entry_error, &mut examined);
        let read = catalog.thumb_file_ids(high, &mut |id| {
            // The cache's entries below this file id have no file.
            while let Some(e) = entry
                && e.get() < id
            {
                orphans.push(e);
                entry = pull(next, &mut entry_error, &mut examined);
            }
            if entry_error.is_some() || orphans.failed.is_some() {
                return ControlFlow::Break(());
            }
            if entry.is_some_and(|e| e.get() == id) {
                entry = pull(next, &mut entry_error, &mut examined);
            }
            ControlFlow::Continue(())
        });
        // The entries after the catalog's last file id have none either.
        if read.is_ok() {
            while let Some(e) = entry
                && orphans.failed.is_none()
            {
                orphans.push(e);
                entry = pull(next, &mut entry_error, &mut examined);
            }
        }
        read
    })?;
    step.items(examined);
    if let Some(e) = entry_error {
        return Err(Error::Cache(e));
    }
    walked?;
    orphans.forget();
    if let Some(e) = orphans.failed {
        return Err(Error::Cache(e));
    }
    tracing::debug!(examined, dropped = count_u64(orphans.dropped), high, "removal.sweep");
    Ok(orphans.dropped)
}

/// The sweep's orphans not yet forgotten: at most [`SWEEP_CHUNK`], forgotten when the chunk is full and at the end.
struct Orphans<'a> {
    thumbs: &'a ThumbCache,
    chunk: Vec<FileId>,
    /// The files whose thumbnails were forgotten so far.
    dropped: usize,
    /// The first forget that failed: the sweep stops there.
    failed: Option<pg_thumbcache::Error>,
}

impl Orphans<'_> {
    /// One more orphan; a full chunk is forgotten.
    fn push(&mut self, id: FileId) {
        self.chunk.push(id);
        if self.chunk.len() >= SWEEP_CHUNK {
            self.forget();
        }
    }

    /// The chunk forgotten, as a nested step of the sweep, with a pulse: a sweep of many orphans shows it moves.
    fn forget(&mut self) {
        if self.chunk.is_empty() || self.failed.is_some() {
            return;
        }
        pg_span::tick();
        let mut step = pg_span::tally_timer(SWEEP_FORGET);
        step.items(count_u64(self.chunk.len()));
        match self.thumbs.forget_many(&self.chunk) {
            Ok(()) => self.dropped += self.chunk.len(),
            Err(e) => self.failed = Some(e),
        }
        self.chunk.clear();
    }
}

/// The next entry of the cache's stream; an error ends the stream, and is kept for the merge to return. Each entry read is
/// counted in `examined`, with a pulse every few thousand.
fn pull(
    next: &mut dyn FnMut() -> pg_thumbcache::Result<Option<FileId>>,
    error: &mut Option<pg_thumbcache::Error>,
    examined: &mut u64,
) -> Option<FileId> {
    match next() {
        Ok(entry) => {
            if entry.is_some() {
                *examined += 1;
                if *examined % 4096 == 0 {
                    pg_span::tick();
                }
            }
            entry
        }
        Err(e) => {
            *error = Some(e);
            None
        }
    }
}
