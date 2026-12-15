//! The Placeholders pass: the ThumbHash placeholder of each file that owes one (`Catalog::pending_placeholders`), made
//! after the thumbnails. A file's placeholder is read from its cached thumbnail when the cache holds one at least
//! `PLACEHOLDER_DECODE_SIDE` high (about a millisecond: the thumbnail is already decoded once, for the Thumbs pass), and from a
//! DCT-scaled decode of the original otherwise. A file whose original doesn't decode is recorded in the Thumbs ledger, as
//! the Thumbs pass records one (`retry = false`: tried again once the file changes, or when the user retries it).
//!
//! The pass is the Hashes pass's shape (`pg_import::hashes`): batches, one transaction per batch, the stop asked after each.
//! It runs with or without the cache, and whatever the grid's height is: it does not depend on the grid.
//!
//! A pass that runs its list to the end, with nothing left owed by it, marks its volumes as checked through the list's
//! start (`Catalog::placeholders_checked`): the next pass reads only the files changed since on those volumes, not every
//! present file (D-6).
//!
//! **Tracing.** The pass's span (`pass.placeholders`) is its tally scope. Its own thread's time is `placeholders.setup`
//! (the list's open), the pipeline's steps, and `placeholders.finish`; the feed's pages are `placeholders.feed.page`, a
//! reader's look in the cache is `placeholders.classify`, a worker's file is a unit (`placeholders.file`, with its
//! `placeholders.cache_read`, `placeholders.file_read` and `render.*` steps), and a batch's writes are
//! `placeholders.write.store` and `placeholders.write.ledger`. The files the feed gave balance against what each came to
//! (`placeholders.flow.*`) when the pass ran its list to the end.

use std::collections::BTreeMap;

use crate::{Error, Result};
use pg_catalog::ledger::Failure as LedgerFailure;
use pg_catalog::{Catalog, Cursor, PAGE_ROWS, PlaceholderWork, WorkItem};
use pg_jobs::control::Control;
use pg_jobs::pipeline::{self, Batch, Feed, FeedError, Halt, ItemError, Kept, Options, Order, Read, Settled};
use pg_model::analysis::ThumbHash;
use pg_model::ids::RootId;
use pg_model::media::Kind;
use pg_model::notice::FilePass;
use pg_model::num::count_u64;
use pg_model::progress::PassPhase;
use pg_model::size::ThumbHeight;
use pg_render::maker::{Maker, PLACEHOLDER_DECODE_SIDE, RenderTallies, THUMBHASH_SIDE};
use pg_span::{Class as Step, Counts, TallyHandle, Unit};
use pg_thumbcache::{Source, ThumbCache};

use crate::pending::BATCH;
use crate::{Failed, MakerSource, PassLevel, Ran, file_failed, stopped};
use pg_platform::clock::unix_now;
use pg_platform::mounts::MountTable;

/// The height of the cached thumbnail a placeholder is read from when there is one: the nearest the cache has to it
/// (`ThumbCache::get_nearest_into`), and it is used only if it is at least [`PLACEHOLDER_DECODE_SIDE`] high: a shorter
/// one is fitted from a decode of the original, as the placeholder's definition is.
const CACHED_HEIGHT: u32 = 256;

/// A file whose placeholder takes at least this long is reported on its own (`placeholders.file.slow`): a placeholder
/// is a scaled decode of a few hundred pixels, milliseconds even from the original.
const FILE_OUTLIER_MS: u32 = 2_000;

/// The pass's own thread: the list's open (see the module's docs).
const SETUP: Step = Step::step("placeholders.setup");
/// The pass's own thread: the end's mark and counts.
const FINISH: Step = Step::step("placeholders.finish");
/// One page of the feed (the cursor's page and its probes), under the pipeline's feed step. Items: the files it yields.
const FEED_PAGE: Step = Step::nested("placeholders.feed.page");
/// A reader's look in the cache for a file's thumbnail (its height only), which decides whether the file is read.
const CLASSIFY: Step = Step::nested("placeholders.classify");
/// A worker's read of a cached thumbnail's bytes. Items: the bytes.
const CACHE_READ: Step = Step::nested("placeholders.cache_read");
/// A worker's own read of a file the reader did not read (its thumbnail was gone when the worker looked). Items: bytes.
const FILE_READ: Step = Step::nested("placeholders.file_read");
/// One file's placeholder on a worker, a unit of its own (`Unit::File`), with its steps.
const FILE: Step = Step::nested("placeholders.file").outlier_ms(FILE_OUTLIER_MS);
/// A batch's stores of the placeholders made. Items: the files stored.
const WRITE_STORE: Step = Step::nested("placeholders.write.store");
/// A batch's failures recorded in the Thumbs ledger. Items: the rows.
const WRITE_LEDGER: Step = Step::nested("placeholders.write.ledger");

/// The files the feed gave: the whole of the pass's balance.
const FED: Step = Step::flow("placeholders.flow.fed");
/// Placeholders stored from a cached thumbnail.
const FROM_CACHE: Step = Step::flow("placeholders.flow.from_cache");
/// Placeholders stored from the original (or a video's frame).
const FROM_FILE: Step = Step::flow("placeholders.flow.from_file");
/// Files changed since they were listed (or being written): nothing stored, owed again.
const CHANGED: Step = Step::flow("placeholders.flow.changed");
/// Files whose placeholder couldn't be made (recorded or not).
const FAILED: Step = Step::flow("placeholders.flow.failed");
/// Files the pipeline did not run (the pass stopped).
const STOPPED: Step = Step::flow("placeholders.flow.stopped");
/// The rows the cursor examined for its pages: the feed's own count, logged with the end.
const EXAMINED: Step = Step::flow("placeholders.flow.examined");

/// The parts of [`FED`] in the pass's balance.
const OUTCOMES: &[&str] = &[
    "placeholders.flow.from_cache",
    "placeholders.flow.from_file",
    "placeholders.flow.changed",
    "placeholders.flow.failed",
    "placeholders.flow.stopped",
];

/// The pass's tallies, handles on its span: shared by its feed, its readers, its workers and its flush.
struct Tallies {
    feed_page: TallyHandle,
    classify: TallyHandle,
    cache_read: TallyHandle,
    file_read: TallyHandle,
    file: TallyHandle,
    store: TallyHandle,
    ledger: TallyHandle,
    fed: TallyHandle,
    from_cache: TallyHandle,
    from_file: TallyHandle,
    changed: TallyHandle,
    failed: TallyHandle,
    stopped: TallyHandle,
    examined: TallyHandle,
}

impl Tallies {
    fn new(span: &tracing::Span) -> Tallies {
        let on = |class| pg_span::tally_handle(span, class);
        Tallies {
            feed_page: on(FEED_PAGE),
            classify: on(CLASSIFY),
            cache_read: on(CACHE_READ),
            file_read: on(FILE_READ),
            file: on(FILE),
            store: on(WRITE_STORE),
            ledger: on(WRITE_LEDGER),
            fed: on(FED),
            from_cache: on(FROM_CACHE),
            from_file: on(FROM_FILE),
            changed: on(CHANGED),
            failed: on(FAILED),
            stopped: on(STOPPED),
            examined: on(EXAMINED),
        }
    }
}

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
    /// Of the failed ones, those recorded in the Thumbs ledger (they don't decode, or panicked): not owed again until the
    /// file changes or the user retries them.
    pub recorded: usize,
    /// Files changed since they were listed, or being written by the app: nothing stored, owed again.
    pub changed: usize,
    /// Every file owed was looked at (the pass wasn't stopped).
    pub complete: bool,
}

impl PlaceholderStats {
    /// The files this pass leaves owed that it looked at: the unreadable, the changed, and the failures not recorded.
    pub fn left_owed(&self) -> usize {
        self.failed.saturating_sub(self.recorded) + self.changed
    }
}

/// The placeholders' list (a `pg_catalog::Cursor`) as a pipeline's feed: each page's totals go to the pass's control (the
/// total is unknown, so the items the cursor finds raise it), and the items are given at most as many as asked for. Each
/// page is a step (`placeholders.feed.page`), and the rows it examined and the files it gave are counted.
struct PlaceholdersFeed<'a> {
    cursor: Cursor<PlaceholderWork>,
    ctl: &'a Control,
    tallies: &'a Tallies,
}

impl Feed for PlaceholdersFeed<'_> {
    type Item = PlaceholderWork;

    fn next_page(&mut self, want: usize) -> std::result::Result<Option<Vec<PlaceholderWork>>, FeedError> {
        let tallies = self.tallies;
        // A pulse per page: the feed's loop is the pipeline's.
        pg_span::tick();
        let examined_before = self.cursor.examined();
        let mut page_step = tallies.feed_page.timer();
        let page = self
            .cursor
            .take(want.min(PAGE_ROWS))
            .map_err(|e| pg_jobs::failure::Failed::new(pg_jobs::failure::Class::Other, e))?;
        let examined = self.cursor.examined().saturating_sub(examined_before);
        if examined > 0 {
            tallies.examined.add(None, examined);
        }
        let Some(page) = page else {
            return Ok(None);
        };
        page_step.items(count_u64(page.items.len()));
        drop(page_step);
        self.ctl.lower_total(page.skipped);
        self.ctl.raise_total(page.found);
        if !page.items.is_empty() {
            tallies.fed.add(None, count_u64(page.items.len()));
        }
        Ok(Some(page.items))
    }

    fn size_hint(&self) -> Option<usize> {
        self.cursor.size_hint()
    }

    fn volume(work: &PlaceholderWork) -> Option<u64> {
        Some(work.item.folder_volume)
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

/// The label of a file's unit record (`placeholders.file.slow`): where its placeholder came from, and what it was made of.
fn file_label(item: &WorkItem, source: &str, bytes: usize) -> String {
    format!("{source}, {} bytes ({} on disk)", bytes, item.size)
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
    roots: &[RootId],
    still_wanted: &(dyn Fn() -> bool + Sync),
    maker: &MakerSource,
    ctl: &Control,
    level: PassLevel,
) -> Ran<PlaceholderStats> {
    // The pass's span in the run's log: the pending query before its phase, the phase, and the transaction time it
    // caused (`pg_catalog` credits the write transactions to the nearest scope).
    let pass = pass_span(level);
    let _pass = pass.enter();
    let tallies = Tallies::new(&pass);
    let setup = pg_span::tally_handle(&pass, SETUP);
    let setup_step = setup.timer();
    let stats = PlaceholderStats {
        needed: 0,
        files: 0,
        made: 0,
        from_cache: 0,
        failed: 0,
        unreadable: 0,
        recorded: 0,
        changed: 0,
        complete: true,
    };
    // What the pass runs with, once per pass (C14).
    tracing::info!(
        batch = count_u64(BATCH),
        page = count_u64(PAGE_ROWS),
        cached_height = CACHED_HEIGHT,
        decode_side = count_u64(PLACEHOLDER_DECODE_SIDE),
        thumbhash_side = count_u64(THUMBHASH_SIDE),
        version = pg_model::versions::PLACEHOLDER_VERSION,
        file_outlier_ms = FILE_OUTLIER_MS,
        "placeholders.config"
    );
    // The list is a cursor. Its total is not known before the pass (no counts row holds the owed set): the items it finds
    // make the total, so the phase starts at 0 and grows. Its span ends with the open: the pages are the feed's.
    let pending_span = pg_span::pg_span!(tracing::Level::INFO, "pending.placeholders");
    let opened = pending_span.in_scope(|| pg_catalog::skip_while_upgrading(catalog.placeholders_cursor(roots)));
    drop(pending_span);
    // While a first import's walk has the indexes the list reads set aside, the pass has nothing to do now and is not
    // complete: the lanes are woken once they are made (`pg_catalog::Error::IndexesSetAside`).
    let Some(cursor) = opened.map_err(Error::from).map_err(stopped(stats))? else {
        tracing::debug!(pass = "placeholders", reason = "indexes set aside", "pass.skipped");
        return Ok(stats);
    };
    // What a complete pass marks as checked (D-6), and how the list reads: every volume by its changes since its mark, or
    // at least one walked whole. The count is not known before the pass reads it (see above).
    let mark = cursor.placeholder_mark();
    tracing::info!(mode = if mark.changes_only() { "changes" } else { "walk" }, "pending.placeholders");
    drop(setup_step);
    // The phase ends when this is dropped, however the pass leaves.
    let phase = ctl.begin(PassPhase::Placeholders, 0);
    // The render steps of this pass's pictures, counted into the pass's span.
    let render = RenderTallies::new(&pass);
    let completion = Options { order: Order::Completion, ..opts.clone() };
    let feed = PlaceholdersFeed { cursor, ctl, tallies: &tallies };
    // The pass's failed files by class, for its one warn per class at the end.
    let mut failed_by_class: BTreeMap<&'static str, usize> = BTreeMap::new();
    let (state, result) = pipeline::batched_feed(
        pipeline::FeedPass { feed, opts: &completion, ctl },
        |pw: &PlaceholderWork, wide| {
            let item = &pw.item;
            // A video's frame is read by FFmpeg from its path, and a file whose thumbnail is cached is not read at all.
            if item.kind == Kind::Video {
                return Read::Streamed { bytes: 0 };
            }
            let cache_holds = {
                let _classify = tallies.classify.timer();
                cached(cache, item).unwrap_or_else(|e| {
                    tracing::trace!(file = item.id.get(), error = %e, "placeholders.classify_unknown");
                    false
                })
            };
            if cache_holds {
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
            let source = if item.kind == Kind::Video {
                "video frame"
            } else if bytes.is_empty() {
                "cached thumbnail or own read"
            } else {
                "original read by the pipeline"
            };
            let label = || file_label(item, source, bytes.len());
            let _unit = tallies.file.unit(Unit::File(item.id.get().cast_unsigned()), &label);
            if item.kind == Kind::Video {
                // FFmpeg opens the file by its disk path, as the import does (no path when its drive isn't connected).
                let disk = pg_platform::names::disk_path_of(&item.full(mounts).unwrap_or_default());
                let hash = worker
                    .maker
                    .placeholder_of_frame_with(&disk, pw.poster_ms, item.turns, &render)
                    .map_err(|e| file_failed(Error::Make(e)))?;
                return Ok((hash, false));
            }
            // A cache that can't be read is the pass's (`CacheRead`, D7); one row that doesn't read is a miss (D8,
            // `ThumbCache::get_nearest_into`). The classifier asked for the height; the worker reads the bytes once.
            let from_cache = if cached(cache, item).map_err(ItemError::Pass)? {
                let mut read = tallies.cache_read.timer();
                let found = read_cached(cache, item, &mut worker.jpeg).map_err(ItemError::Pass)?;
                read.items(count_u64(worker.jpeg.len()));
                found
            } else {
                false
            };
            if from_cache {
                let hash = worker
                    .maker
                    .placeholder_of_thumbnail_with(&worker.jpeg, &render)
                    .map_err(|e| file_failed(Error::Make(e)))?;
                return Ok((hash, true));
            }
            // The reader did not read this file (its thumbnail was cached when it looked, and is not now): read it here.
            let read;
            let whole = if bytes.is_empty() {
                let disk = pg_platform::names::disk_path_of(&item.full(mounts).unwrap_or_default());
                let mut file_read = tallies.file_read.timer();
                read = pg_platform::file::read_keep_times(&disk).map_err(|source| {
                    file_failed(Error::Read { what: format!("can't read {}", disk.display()), source })
                })?;
                file_read.items(count_u64(read.len()));
                read.as_slice()
            } else {
                bytes
            };
            let hash =
                worker.maker.placeholder_with(whole, item.turns, &render).map_err(|e| file_failed(Error::Make(e)))?;
            Ok((hash, false))
        },
        Batch { size: BATCH, every: None },
        None,
        pipeline::Sink::new((catalog, stats, &mut failed_by_class), |(catalog, stats, by_class), batch| {
            flush(catalog, batch, stats, by_class, &Flushing { ctl, tallies: &tallies, pass: &pass })
                .map(|()| still_wanted())
        }),
    );
    let finish = pg_span::tally_handle(&pass, FINISH);
    let _finish = finish.timer();
    let (catalog, mut stats, _) = state;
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
    drop(phase);
    stats.complete = complete;
    // The files listed: each was looked at, unless the pass stopped (then the rest stay owed).
    stats.needed = stats.files;
    // A pass that ran its list to the end accounts for every file its feed gave, and with nothing left owed by it, its
    // volumes are checked through its start (D-6). A mark that can't be stored is no failure of the pass: the next pass
    // walks those volumes again.
    let mut marked = false;
    if complete {
        pg_span::balance(&pass, FED.name, OUTCOMES);
        if stats.left_owed() == 0 {
            match catalog.placeholders_checked(&mark) {
                Ok(stored) => marked = stored,
                Err(e) => pg_platform::diag::failure("placeholders_mark_not_stored", &pg_model::error::chain(&e)),
            }
        }
    }
    let examined = tallies.examined.totals().map_or(0, |t| t.items);
    let fed = tallies.fed.totals().map_or(0, |t| t.items);
    tracing::info!(
        files = count_u64(stats.files),
        made = count_u64(stats.made),
        from_cache = count_u64(stats.from_cache),
        failed = count_u64(stats.failed),
        unreadable = count_u64(stats.unreadable),
        recorded = count_u64(stats.recorded),
        changed = count_u64(stats.changed),
        examined,
        fed,
        mode = if mark.changes_only() { "changes" } else { "walk" },
        marked,
        complete,
        "placeholders.finished"
    );
    for (class, count) in &failed_by_class {
        tracing::warn!(class = *class, count = count_u64(*count), "placeholders.failed");
    }
    pass.items(count_u64(stats.made));
    pass.failed(count_u64(stats.failed));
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

/// What a batch's flush reports to: the pass's control, its tallies, and its span (for the live count).
struct Flushing<'a> {
    ctl: &'a Control,
    tallies: &'a Tallies,
    pass: &'a tracing::Span,
}

/// Stores a batch: the placeholders made, and the failures recorded in the Thumbs ledger, in one transaction. A file that
/// changed since it was listed, or is being written, is left as it is (`PlaceholderWriter::store`). The pass's own error,
/// met on a file, stores nothing of the batch and ends the pass.
fn flush(
    catalog: &mut Catalog,
    batch: &mut Made,
    stats: &mut PlaceholderStats,
    by_class: &mut BTreeMap<&'static str, usize>,
    to: &Flushing<'_>,
) -> Result<()> {
    if let Some(at) = batch.iter().position(|(_, settled)| matches!(settled, Settled::Ran(Err(ItemError::Pass(_)))))
        && let Some((_, Settled::Ran(Err(ItemError::Pass(e))))) = batch.drain(..).nth(at)
    {
        return Err(e);
    }
    let tallies = to.tallies;
    let tx = catalog.tx()?;
    let mut store_step = tallies.store.timer();
    let mut writer = tx.placeholder_writer()?;
    let mut done = *stats;
    let mut failures = Vec::new();
    let mut batch_classes: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut stopped_items: u64 = 0;
    for (pw, settled) in batch.drain(..) {
        // A stopped item was not run: it has no result, and is not counted (its cursor keeps its place).
        let result = match settled {
            Settled::Ran(result) => result,
            Settled::Stopped => {
                stopped_items += 1;
                continue;
            }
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
                *batch_classes.entry(failed.class()).or_default() += 1;
                pg_platform::diag::failure(failed.class(), e.text());
                if let Some(retry) = failed.recorded() {
                    done.recorded += 1;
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
    store_step.items(count_u64(done.made.saturating_sub(stats.made)));
    drop(store_step);
    let changed = if failures.is_empty() {
        false
    } else {
        let mut ledger_step = tallies.ledger.timer();
        ledger_step.items(count_u64(failures.len()));
        tx.ledger_writer().record(FilePass::Thumbs, &failures, unix_now())?
    };
    tx.commit()?;
    // Counted once the batch is in: a batch that failed stored nothing.
    let from_cache = count_u64(done.from_cache.saturating_sub(stats.from_cache));
    let made = count_u64(done.made.saturating_sub(stats.made));
    for (handle, n) in [
        (&tallies.from_cache, from_cache),
        (&tallies.from_file, made.saturating_sub(from_cache)),
        (&tallies.changed, count_u64(done.changed.saturating_sub(stats.changed))),
        (&tallies.failed, count_u64(done.failed.saturating_sub(stats.failed))),
        (&tallies.stopped, stopped_items),
    ] {
        if n > 0 {
            handle.add(None, n);
        }
    }
    pg_span::live(to.pass).items(made);
    *stats = done;
    for (class, count) in batch_classes {
        *by_class.entry(class).or_default() += count;
    }
    if changed {
        to.ctl.ledger_changed();
    }
    Ok(())
}
