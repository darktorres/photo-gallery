//! The Placeholders pass: the ThumbHash placeholder of each file that owes one (`Catalog::pending_placeholders`), made
//! after the thumbnails. A file's placeholder is read from its cached thumbnail when the cache holds one at least
//! `PLACEHOLDER_DECODE_SIDE` high (about a millisecond: the thumbnail is already decoded once, for the Thumbs pass), and from a
//! DCT-scaled decode of the original otherwise. A file whose original doesn't decode is recorded in the Thumbs ledger, as
//! the Thumbs pass records one (`retry = false`: tried again once the file changes, or when the user retries it).
//!
//! The pass is the Hashes pass's shape (`pg_import::hashes`): batches, one transaction per batch, the stop asked after each.
//! It runs with or without the cache, and whatever the grid's height is: it does not depend on the grid.

use crate::{Error, Result};
use pg_catalog::ledger::Failure as LedgerFailure;
use pg_catalog::{Catalog, Cursor, PAGE_ROWS, PlaceholderWork, WorkItem};
use pg_jobs::control::Control;
use pg_jobs::pipeline::{self, Batch, Feed, FeedError, Halt, ItemError, Kept, Options, Order, Read, Settled};
use pg_model::analysis::ThumbHash;
use pg_model::media::Kind;
use pg_model::notice::FilePass;
use pg_model::progress::PassPhase;
use pg_model::size::ThumbHeight;
use pg_render::maker::{Maker, PLACEHOLDER_DECODE_SIDE, RenderTallies};
use pg_thumbcache::{Source, ThumbCache};

use crate::pending::BATCH;
use crate::{Failed, MakerSource, PassLevel, Ran, file_failed, stopped};
use pg_platform::clock::unix_now;
use pg_platform::mounts::MountTable;
use pg_span::Counts;

/// The height of the cached thumbnail a placeholder is read from when there is one: the nearest the cache has to it
/// (`ThumbCache::get_nearest_into`), and it is used only if it is at least [`PLACEHOLDER_DECODE_SIDE`] high: a shorter
/// one is fitted from a decode of the original, as the placeholder's definition is.
const CACHED_HEIGHT: u32 = 256;

/// What a placeholder pass did: the counts its report states.
#[derive(Clone, Copy, Debug)]
pub struct PlaceholderStats {
    /// The files that owed a placeholder when the pass began.
    pub needed: usize,
    /// The files looked at, read or not.
    pub files: usize,
    /// The placeholders stored.
    pub made: usize,
    /// Of those, the ones read from a cached thumbnail (the rest from a decode of the original, or of a video's frame).
    pub from_cache: usize,
    /// The files whose placeholder couldn't be made, for whatever reason.
    pub failed: usize,
    /// Of the failed ones, those that couldn't be read (an offline drive, a file in use): they stay owed.
    pub unreadable: usize,
    /// Files changed since they were listed, or being written by the app: nothing stored, owed again.
    pub changed: usize,
    /// Every file owed was looked at (the pass wasn't stopped).
    pub complete: bool,
}

/// The placeholders' list (a `pg_catalog::Cursor`) as a pipeline's feed: each page's totals go to the pass's control (the
/// total is unknown, so the items the cursor finds raise it), and the items are given at most as many as asked for.
struct PlaceholdersFeed<'a> {
    cursor: Cursor<PlaceholderWork>,
    ctl: &'a Control,
}

impl Feed for PlaceholdersFeed<'_> {
    type Item = PlaceholderWork;

    fn next_page(&mut self, want: usize) -> std::result::Result<Option<Vec<PlaceholderWork>>, FeedError> {
        let page = self
            .cursor
            .take(want.min(PAGE_ROWS))
            .map_err(|e| pg_jobs::failure::Failed::new(pg_jobs::failure::Class::Other, e))?;
        let Some(page) = page else {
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

/// A worker's maker, and the bytes of the cached thumbnail it reads a placeholder from, kept from file to file.
struct Worker {
    maker: Maker,
    jpeg: Vec<u8>,
}

/// The placeholder pass's span at `level`: `pass.placeholders`, with its tallies its own (`tally_scope`).
fn pass_span(level: PassLevel) -> tracing::Span {
    match level {
        PassLevel::Info => {
            pg_span::pg_span!(tracing::Level::INFO, "pass.placeholders", pass = "placeholders", tally_scope = true)
        }
        PassLevel::Debug => {
            pg_span::pg_span!(tracing::Level::DEBUG, "pass.placeholders", pass = "placeholders", tally_scope = true)
        }
    }
}

/// Makes the owed placeholders, committing in batches. `still_wanted` is asked after each batch: false ends the pass
/// there, and what is left stays owed for the next round. The pass's span is at `level`.
#[expect(
    clippy::too_many_arguments,
    reason = "the pass's inputs, each its own: the catalog, the cache, the options, ..."
)]
pub fn run_while(
    catalog: &mut Catalog,
    mounts: &MountTable,
    cache: &ThumbCache,
    opts: &Options,
    volumes: &pg_catalog::VolumeSet,
    still_wanted: &(dyn Fn() -> bool + Sync),
    maker: &MakerSource,
    ctl: &Control,
    level: PassLevel,
) -> Ran<PlaceholderStats> {
    // The pass's span in the run's log: the pending query before its phase, the phase, and the transaction time it
    // caused (`pg_catalog` credits the write transactions to the nearest scope).
    let pass = pass_span(level);
    let _pass = pass.enter();
    let stats = PlaceholderStats {
        needed: 0,
        files: 0,
        made: 0,
        from_cache: 0,
        failed: 0,
        unreadable: 0,
        changed: 0,
        complete: true,
    };
    let pending_span = pg_span::pg_span!(tracing::Level::INFO, "pending.placeholders");
    // The list is a cursor. Its total is not known before the pass (no counts row holds the owed set): the items it finds
    // make the total, so the phase starts at 0 and grows.
    let cursor =
        pending_span.in_scope(|| catalog.placeholders_cursor(volumes)).map_err(Error::from).map_err(stopped(stats))?;
    // The phase ends when this is dropped, however the pass leaves.
    let _phase = ctl.begin(PassPhase::Placeholders, 0);
    // The render steps of this pass's pictures, counted into the pass's span.
    let tallies = RenderTallies::new(&pass);
    let completion = Options { order: Order::Completion, ..opts.clone() };
    let feed = PlaceholdersFeed { cursor, ctl };
    let (state, result) = pipeline::batched_feed(
        pipeline::FeedPass { feed, opts: &completion, ctl },
        |pw: &PlaceholderWork, wide| {
            let item = &pw.item;
            // A video's frame is read by FFmpeg from its path, and a file whose thumbnail is cached is not read at all.
            let cache_holds = || {
                cached(cache, item).unwrap_or_else(|e| {
                    tracing::trace!(file = item.id.get(), error = %e, "placeholders.classify_unknown");
                    false
                })
            };
            if item.kind == Kind::Video || cache_holds() {
                return Read::Streamed { bytes: 0 };
            }
            pg_platform::names::set_full(wide, item.full(mounts).as_deref());
            Read::File
        },
        || -> Result<Worker> { Ok(Worker { maker: maker()?, jpeg: Vec::new() }) },
        |worker, pw: &PlaceholderWork, bytes| -> std::result::Result<(ThumbHash, bool), ItemError<Error>> {
            // A pulse per placeholder made, on the worker that makes it.
            pg_span::tick();
            let item = &pw.item;
            if item.kind == Kind::Video {
                // FFmpeg opens the file by its disk path, as the import does (no path when its drive isn't connected).
                let disk = pg_platform::names::disk_path_of(&item.full(mounts).unwrap_or_default());
                let hash = worker
                    .maker
                    .placeholder_of_frame_with(&disk, pw.poster_ms, item.turns, &tallies)
                    .map_err(|e| file_failed(Error::Make(e)))?;
                return Ok((hash, false));
            }
            // A cache that can't be read is the pass's (`CacheRead`, D7); one row that doesn't read is a miss (D8,
            // `ThumbCache::get_nearest_into`). The classifier asked for the height; the worker reads the bytes once.
            if cached(cache, item).map_err(ItemError::Pass)?
                && read_cached(cache, item, &mut worker.jpeg).map_err(ItemError::Pass)?
            {
                let hash = worker
                    .maker
                    .placeholder_of_thumbnail_with(&worker.jpeg, &tallies)
                    .map_err(|e| file_failed(Error::Make(e)))?;
                return Ok((hash, true));
            }
            // The reader did not read this file (its thumbnail was cached when it looked, and is not now): read it here.
            let read;
            let whole = if bytes.is_empty() {
                let disk = pg_platform::names::disk_path_of(&item.full(mounts).unwrap_or_default());
                read = std::fs::read(&disk).map_err(|source| {
                    file_failed(Error::Read { what: format!("can't read {}", disk.display()), source })
                })?;
                read.as_slice()
            } else {
                bytes
            };
            let hash =
                worker.maker.placeholder_with(whole, item.turns, &tallies).map_err(|e| file_failed(Error::Make(e)))?;
            Ok((hash, false))
        },
        Batch { size: BATCH, every: None },
        None,
        pipeline::Sink::new((catalog, stats), |(catalog, stats), batch| {
            flush(catalog, batch, stats, ctl).map(|()| still_wanted())
        }),
    );
    let (_, mut stats) = state;
    let ended = match result {
        Ok(ended) => ended,
        Err(halt) => {
            let error = match halt {
                Halt::Pass(e) => e,
                Halt::Pipeline(failed) => Error::Pipeline(failed),
            };
            return Err(stopped(stats)(error));
        }
    };
    // Every owed file was looked at, or skipped by its cursor: the pass ran to the end of its list.
    let complete = matches!(ended, pipeline::Ended::Exhausted);
    if let pipeline::Ended::FeedFailed(failed) = ended {
        return Err(stopped(stats)(Error::Pipeline(failed)));
    }
    stats.complete = complete;
    // The files listed: each was looked at, unless the pass stopped (then the rest stay owed).
    stats.needed = stats.files;
    pass.items(u64::try_from(stats.files).unwrap_or(u64::MAX));
    pass.failed(u64::try_from(stats.failed).unwrap_or(0));
    Ok(stats)
}

/// The height the placeholder's cached thumbnail is asked for at, and the source it must be made from.
fn cached_request(item: &WorkItem) -> (ThumbHeight, Source) {
    (ThumbHeight::of::<CACHED_HEIGHT>(), Source { mtime: item.mtime, turns: item.turns, content_gen: item.content_gen })
}

/// Whether the cache holds a thumbnail of `item` as it is, at least [`PLACEHOLDER_DECODE_SIDE`] high. Asks for its height
/// only (`ThumbCache::nearest_height`: no bytes, no touch), so the classifier reads nothing. A row that doesn't read is a
/// miss (the cache says so, D8); an error reading the cache is the pass's (`CacheRead`, D7), mapped here.
fn cached(cache: &ThumbCache, item: &WorkItem) -> Result<bool> {
    let (height, source) = cached_request(item);
    let nearest = cache.nearest_height(item.id, height, source).map_err(Error::CacheRead)?;
    Ok(nearest.is_some_and(|h| pg_model::num::index(h.get()) >= PLACEHOLDER_DECODE_SIDE))
}

/// The bytes of the thumbnail [`cached`] found, read into `jpeg` by the worker that makes the placeholder from them. `false`
/// when the cache holds none at that size now (it changed since the classifier asked), which makes the file's own read.
fn read_cached(cache: &ThumbCache, item: &WorkItem, jpeg: &mut Vec<u8>) -> Result<bool> {
    let (height, source) = cached_request(item);
    let nearest = cache.get_nearest_into(item.id, height, source, jpeg).map_err(Error::CacheRead)?;
    Ok(nearest.is_some_and(|h| pg_model::num::index(h.get()) >= PLACEHOLDER_DECODE_SIDE))
}

/// One file of a batch: the file, and what making its placeholder came to (the placeholder, and whether it was read from
/// the cache).
type Made = Kept<PlaceholderWork, (ThumbHash, bool), Error>;

/// Stores a batch: the placeholders made, and the failures recorded in the Thumbs ledger, in one transaction. A file that
/// changed since it was listed, or is being written, is left as it is (`PlaceholderWriter::store`). The pass's own error,
/// met on a file, stores nothing of the batch and ends the pass.
fn flush(catalog: &mut Catalog, batch: &mut Made, stats: &mut PlaceholderStats, ctl: &Control) -> Result<()> {
    if let Some(at) = batch.iter().position(|(_, settled)| matches!(settled, Settled::Ran(Err(ItemError::Pass(_)))))
        && let Some((_, Settled::Ran(Err(ItemError::Pass(e))))) = batch.drain(..).nth(at)
    {
        return Err(e);
    }
    let tx = catalog.tx()?;
    let mut writer = tx.placeholder_writer()?;
    let mut done = *stats;
    let mut failures = Vec::new();
    for (pw, settled) in batch.drain(..) {
        // A stopped item was not run: it has no result, and is not counted (its cursor keeps its place).
        let result = match settled {
            Settled::Ran(result) => result,
            Settled::Stopped => continue,
        };
        // A pulse per file of the batch: each is a placeholder stored or a failure recorded.
        pg_span::tick();
        done.files += 1;
        let item = &pw.item;
        let result = match result {
            Ok(made) => Ok(made),
            Err(ItemError::File(failed)) => Err(failed),
            Err(ItemError::Pass(e)) => return Err(e),
        };
        match result {
            Ok((hash, from_cache)) => {
                if writer.store(item, &hash)? {
                    done.made += 1;
                    done.from_cache += usize::from(from_cache);
                } else {
                    done.changed += 1;
                }
            }
            Err(e) => {
                done.failed += 1;
                let failed = Failed::of(&e);
                if matches!(failed, Failed::Unreadable) {
                    done.unreadable += 1;
                }
                pg_platform::diag::failure(failed.class(), e.text());
                if let Some(retry) = failed.recorded() {
                    failures.push(LedgerFailure {
                        file_id: item.id,
                        mtime: item.mtime,
                        size: item.size,
                        turns: item.turns,
                        error: e.text().to_string(),
                        retry,
                    });
                }
            }
        }
    }
    drop(writer);
    let changed =
        if failures.is_empty() { false } else { tx.ledger_writer().record(FilePass::Thumbs, &failures, unix_now())? };
    tx.commit()?;
    // Counted once the batch is in: a batch that failed stored nothing.
    *stats = done;
    if changed {
        ctl.ledger_changed();
    }
    Ok(())
}
