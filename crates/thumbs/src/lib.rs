//! The background thumbnail task: after the import, thumbnails for every analyzed file at the height
//! the grid currently uses, in on-disk order, until done or until the cache is full of that height. Runs at idle
//! priority, as it competes with the user for the disk and the CPU. The cache is shared with the app's on-demand
//! thumbnails; neither waits for the other but in the cache's writer, one batch at a time.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use pg_catalog::ledger::Failure as LedgerFailure;
use pg_catalog::{Catalog, Listed, Role};
use pg_render::maker::{MakeError, Maker, RenderTallies};
use pg_thumbcache::{Thumb, ThumbCache, ThumbWork, WalkKey};

use pg_jobs::control::Control;
use pg_jobs::failure::{Class, Failed as JobFailed, file_failure, keep_file_failure, shown_location};
use pg_jobs::pipeline::{self, Batch, Feed, Halt, ItemError, Kept, Options, Order, Read, Settled};
use pg_model::ids::{FileId, RootId};
use pg_model::notice::FileFailure;
use pg_model::notice::FilePass;
use pg_model::num::count_u64;
use pg_model::progress::PassPhase;
use pg_model::size::ThumbHeight;
use pg_platform::clock::unix_now;
use pg_platform::mounts::MountTable;
use pg_span::{Class as Step, Counts, TallyHandle, Unit};

mod error;
mod pending;
pub mod placeholders;

use pending::{BATCH, Item, Pending};

/// A file whose thumbnail takes at least this long is reported on its own (`thumbs.file.slow`, with its steps): a
/// thumbnail is a DCT-scaled decode, a resize and an encode, tens of milliseconds for a large photo.
const FILE_OUTLIER_MS: u32 = 2_000;

/// The pass's own thread before its phase: the catalog's open, the work's read (`pending.thumbs`), the cache's totals and
/// the ledger's retry count. With the pipeline's steps and [`FINISH`], it partitions the thread's time.
const SETUP: Step = Step::step("thumbs.setup");
/// The pass's own thread after its phase: the last ledger write, the walks saved, the checkpoint, the shrink, the counts.
const FINISH: Step = Step::step("thumbs.finish");
/// One file's thumbnail on a worker, a unit of its own (`Unit::File`), with its `render.*` steps. Nested in the
/// pipeline's work step.
const FILE: Step = Step::nested("thumbs.file").outlier_ms(FILE_OUTLIER_MS);
/// A batch's check of its made files against the catalog (`Catalog::currents`). Items: the files checked.
const WRITE_CURRENTS: Step = Step::nested("thumbs.write.currents");
/// The failures written to the ledger, or the made files cleared from it. Items: the rows.
const WRITE_LEDGER: Step = Step::nested("thumbs.write.ledger");
/// A batch's probe of the ledger for its made files (`Catalog::thumb_failures_among`). Items: the files probed.
const WRITE_LEDGER_PROBE: Step = Step::nested("thumbs.write.ledger_probe");
/// A batch's store in the thumbnail cache (`ThumbCache::put_batch`), the wait for the cache's writer included (which the
/// cache marks idle, `thumbcache.call.wait`). Items: the thumbnails.
const WRITE_CACHE_STORE: Step = Step::nested("thumbs.write.cache_store");

/// Thumbnails made and stored in the cache.
const MADE: Step = Step::flow("thumbs.flow.made");
/// Thumbnails made and not stored: the cache had no room, or was turned off.
const NOT_STORED: Step = Step::flow("thumbs.flow.not_stored");
/// Files changed since they were listed (or being rewritten): their thumbnails are not kept.
const CHANGED: Step = Step::flow("thumbs.flow.changed");
/// Files whose thumbnail couldn't be made.
const FAILED: Step = Step::flow("thumbs.flow.failed");
/// Files the pipeline did not run (the pass stopped).
const STOPPED: Step = Step::flow("thumbs.flow.stopped");
/// Files of a batch that came after the stop was asked for: read ahead, not kept.
const DISCARDED: Step = Step::flow("thumbs.flow.discarded");

/// The parts of the feed's count (`thumbs.flow.fed`) in the pass's balance.
const OUTCOMES: &[&str] = &[
    "thumbs.flow.made",
    "thumbs.flow.not_stored",
    "thumbs.flow.changed",
    "thumbs.flow.failed",
    "thumbs.flow.stopped",
    "thumbs.flow.discarded",
];

/// The pass's tallies for its workers and its writer: handles on its span.
struct Tallies {
    file: TallyHandle,
    currents: TallyHandle,
    ledger: TallyHandle,
    ledger_probe: TallyHandle,
    cache_store: TallyHandle,
    made: TallyHandle,
    not_stored: TallyHandle,
    changed: TallyHandle,
    failed: TallyHandle,
    stopped: TallyHandle,
    discarded: TallyHandle,
}

impl Tallies {
    fn new(span: &tracing::Span) -> Tallies {
        let on = |class| pg_span::tally_handle(span, class);
        Tallies {
            file: on(FILE),
            currents: on(WRITE_CURRENTS),
            ledger: on(WRITE_LEDGER),
            ledger_probe: on(WRITE_LEDGER_PROBE),
            cache_store: on(WRITE_CACHE_STORE),
            made: on(MADE),
            not_stored: on(NOT_STORED),
            changed: on(CHANGED),
            failed: on(FAILED),
            stopped: on(STOPPED),
            discarded: on(DISCARDED),
        }
    }
}

/// The label of a file's unit record (`thumbs.file.slow`): what was made of what.
fn file_label(bytes: &[u8], video: bool, height: ThumbHeight) -> String {
    if video {
        return format!("video frame, {}px high", height.get());
    }
    let format: &'static str = pg_model::format::Format::sniff(bytes).map_or("unknown", <&'static str>::from);
    format!("{format}, {} bytes, {}px high", bytes.len(), height.get())
}

pub use error::{Error, Result, Stopped};

/// What a thumbnail or placeholder pass returns: its stats, or its error with them ([`Stopped`], boxed: the stats are
/// large beside a pass's `Ok`).
pub type Ran<S> = std::result::Result<S, Box<Stopped<S>>>;

/// A pass step's error, with the stats so far: what `?` makes of an error inside a pass.
pub(crate) fn stopped<S>(stats: S) -> impl FnOnce(Error) -> Box<Stopped<S>> {
    move |error| Box::new(Stopped { error, stats })
}

/// A file's thumbnail or placeholder that couldn't be made, as the pipeline's one contract has it (section 10, D4): a
/// read that failed (the maker's, or the pass's own) is `Read`, tried again by the next pass; a picture that doesn't
/// decode is `Data`, recorded. Every other error is the pass's, and halts it.
pub(crate) fn file_failed(error: Error) -> ItemError<Error> {
    match error {
        Error::Make(MakeError::Unreadable(_)) | Error::Read { .. } => {
            ItemError::File(JobFailed::new(Class::Read, error))
        }
        Error::Make(MakeError::Undecodable(_)) => ItemError::File(JobFailed::new(Class::Data, error)),
        other => ItemError::Pass(other),
    }
}

/// The maker a worker starts with (section 10, D5): production's makes a new one, its failure the pass's `Render`; a test
/// can give one that fails.
pub type MakerSource = dyn Fn() -> Result<Maker> + Sync;

/// Production's maker source: a new [`Maker`], its failure the pass's `Render` error.
pub fn new_maker() -> Result<Maker> {
    Maker::new().map_err(Error::Render)
}

/// The failures found are written to the ledger at least this often, so the inbox follows a long pass.
const LEDGER_EVERY: Duration = Duration::from_secs(2);

/// The level of a pass's span (`pass.thumbs`, `pass.placeholders`), chosen by the caller: `Info` for a pass of a round that
/// runs as usual, `Debug` for a pass of a round the lane demoted (its rounds keep failing, so its spans are at debug until
/// it succeeds: `pg_library`'s repeated-failure demotion).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassLevel {
    /// The pass's span is at `info`.
    Info,
    /// The pass's span is at `debug`.
    Debug,
}

/// The thumbnail pass's span at `level`: `pass.thumbs`, with its tallies its own (`tally_scope`) and the height it makes.
fn pass_span(level: PassLevel, height: ThumbHeight) -> tracing::Span {
    let height = height.get();
    match level {
        PassLevel::Info => {
            pg_span::pg_span!(tracing::Level::INFO, "pass.thumbs", pass = "thumbs", tally_scope = true, height)
        }
        PassLevel::Debug => {
            pg_span::pg_span!(tracing::Level::DEBUG, "pass.thumbs", pass = "thumbs", tally_scope = true, height)
        }
    }
}

/// What a thumbnail pass did: the counts its report states, the failures it kept, and whether the cache held.
pub struct ThumbStats {
    /// The files that needed a thumbnail at the height when the pass began, when that is known: none while a walk of the
    /// volumes is open (no checkpoint: the count is a join across the catalog and the cache, and is not known until it ends).
    pub needed: Option<usize>,
    /// The thumbnail cache's size (bytes) when the pass began.
    pub cache_bytes: i64,
    /// The thumbnails made by the pass.
    pub made: usize,
    /// The files whose thumbnail couldn't be made, for whatever reason ([`ThumbStats::unreadable`] among them).
    pub failed: usize,
    /// Of the failed files, those that couldn't be read (an offline drive, a file in use): tried again by the next pass,
    /// and not recorded in the failure ledger.
    pub unreadable: usize,
    /// The first failures (`FAILURES_KEPT`), for whoever shows the pass.
    pub failures: Vec<FileFailure>,
    /// Files changed while they were read (or being rewritten by the app): not kept, tried again.
    pub changed: usize,
    /// Thumbnails made of a batch that came after the stop was asked for (read ahead): not kept, made again.
    pub discarded: usize,
    /// Thumbnails made and not stored: the cache had no room for their batch, or was turned off.
    pub not_stored: usize,
    /// Whether the cache had no room for the next thumbnail.
    pub cache_full: bool,
    /// The cache was turned off during the pass (`ThumbCache::set_suspended`): a batch it was asked to store was not
    /// stored, so the pass ended there. Not a full cache.
    pub stopped: bool,
    /// Every file of the work was tried (not stopped, the cache not full, the cache not turned off during the pass):
    /// the next pass starts from this one's snapshot (`ThumbCache::checked`).
    pub complete: bool,
    /// What the pass's writes to the failure ledger came to.
    pub ledger: LedgerOutcome,
}

/// What a thumbnail pass's writes to the failure ledger came to. The ledger is in the catalog, apart from the cache the
/// thumbnails go to, so it can fail on its own: then the files it would have held are tried again by the next pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LedgerOutcome {
    /// The pass had nothing to write or clear.
    Untouched,
    /// Every write and clear it made went through.
    Written,
    /// A write or a clear failed (the first error), whatever went through besides.
    Failed(String),
}

impl LedgerOutcome {
    /// A write or a clear went through.
    fn written(&mut self) {
        if *self == LedgerOutcome::Untouched {
            *self = LedgerOutcome::Written;
        }
    }

    /// A write or a clear failed with `error`: the first failure is kept.
    fn failed(&mut self, error: &(dyn std::error::Error + 'static)) {
        let text = pg_model::error::chain(error);
        pg_platform::diag::failure("ledger_write_failed", &text);
        if !matches!(self, LedgerOutcome::Failed(_)) {
            *self = LedgerOutcome::Failed(text);
        }
    }
}

/// What a failed thumbnail or placeholder is, for what is done about it. Shared by the thumbnail pass and the placeholder
/// pass, so both keep, count and record a failure the same way.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Failed {
    /// It panicked: recorded, and tried again only once the file changes (it would panic again, and log its backtrace
    /// at every pass), or the user retries it, or a new thumbnailer comes.
    Panicked,
    /// It doesn't decode: recorded, and tried again only once the file changes (or the user retries it), as a panic is: a
    /// file whose header the import read may still not decode, and it would fail again at every pass.
    Undecodable,
    /// It couldn't be read (an offline drive, a file in use): tried again by the next pass, not recorded.
    Unreadable,
    /// Anything else: tried again, not recorded.
    Other,
}

impl Failed {
    /// By the error's type, never its text or its root cause: a truncated file's decode error has an I/O error at its
    /// root, and is no read failure.
    pub(crate) fn of(e: &JobFailed) -> Failed {
        match e.class() {
            Class::Panic => Failed::Panicked,
            Class::Data => Failed::Undecodable,
            Class::Read => Failed::Unreadable,
            Class::Other => Failed::Other,
        }
    }

    /// Whether the ledger records it, and with which retry: `Some(false)` is recorded and tried again only once the file
    /// changes (or the user retries it), which is every recorded failure today. `Some(true)` (the ledger's retry flag,
    /// tried again by the next pass) is not produced by any failure yet. `None` is not recorded (tried again, and no
    /// failure of the file's).
    pub(crate) fn recorded(&self) -> Option<bool> {
        match self {
            Failed::Panicked | Failed::Undecodable => Some(false),
            Failed::Unreadable | Failed::Other => None,
        }
    }

    /// The failure class the log counts this kind under (`pg_platform::diag::failure`): one per kind, shared by the
    /// thumbnail and the placeholder passes.
    pub(crate) fn class(&self) -> &'static str {
        match self {
            Failed::Panicked => "file_panicked",
            Failed::Undecodable => "file_undecodable",
            Failed::Unreadable => "file_unreadable",
            Failed::Other => "file_other",
        }
    }
}

/// `seq` folded into the smallest change number of the files to try again.
fn fold(first_failed: &mut Option<i64>, seq: i64) {
    *first_failed = Some(first_failed.map_or(seq, |s: i64| s.min(seq)));
}

/// The failures waiting to be written to the ledger, with each file's change number: one that couldn't be written is
/// tried again by the next pass (its number holds the checkpoint back), so no panicked file is lost with it.
struct Unwritten {
    failures: Vec<(LedgerFailure, i64)>,
    since: Instant,
    /// The catalog's Retry count when the pass started: a Retry since then makes these failures stale.
    retries: i64,
}

impl Unwritten {
    /// Write the failures waiting, in a transaction of their own (a `thumbs.write.ledger` step of `step`). A write that
    /// changed rows is announced (`Control::ledger_changed`); one that failed holds their files' change numbers back.
    fn write(
        &mut self,
        catalog: &Catalog,
        first_failed: &mut Option<i64>,
        ledger: &mut LedgerOutcome,
        ctl: &Control,
        step: &TallyHandle,
    ) {
        self.since = Instant::now();
        if self.failures.is_empty() {
            return;
        }
        let mut written = step.timer();
        written.items(count_u64(self.failures.len()));
        let failures: Vec<LedgerFailure> = self.failures.iter().map(|(f, _)| f.clone()).collect();
        match catalog.record_failures_since(FilePass::Thumbs, &failures, unix_now(), self.retries) {
            Ok(changed) => {
                ledger.written();
                if changed {
                    ctl.ledger_changed();
                }
            }
            Err(e) => {
                for (_, seq) in &self.failures {
                    fold(first_failed, *seq);
                }
                ledger.failed(&e);
            }
        }
        self.failures.clear();
    }
}

/// What the thumbs pass's writer keeps across its batches: the catalog the files are checked against and the failures are
/// written to, the thumbnails waiting to be kept, the walks' stops (`resume_at`: per volume, the earliest page of an item
/// that did not run), and what the pass has counted so far.
struct Writing {
    catalog: Catalog,
    thumbs: Vec<Thumb>,
    unwritten: Unwritten,
    first_failed: Option<i64>,
    resume_at: BTreeMap<i64, (i64, i64)>,
    stats: ThumbStats,
    /// The pass's failed files by class (`Failed::class`), for its one warn per class at the end.
    by_class: BTreeMap<&'static str, usize>,
}

/// One pass at `height` over the files of `roots` (the caller's roots, D18): the files changed since the last complete one
/// (or all of them, `pending::work`). The files whose thumbnail couldn't be made are recorded in the catalog's failure
/// ledger (`pg_catalog::ledger`), and the ledger's files whose thumbnail it makes leave it. Each file is read at the full
/// path `mounts` makes of its location. The pass's span is at `level`.
#[expect(clippy::too_many_arguments, reason = "the pass's inputs, each its own")]
pub fn run(
    cache: &ThumbCache,
    catalog_path: &Path,
    mounts: &MountTable,
    thumb: ThumbHeight,
    opts: &Options,
    roots: &[RootId],
    ctl: &Control,
    level: PassLevel,
) -> Ran<ThumbStats> {
    run_while(cache, catalog_path, mounts, thumb, opts, roots, &|| true, &new_maker, ctl, level)
}

/// The check for work a pass at `height` starts with, over every volume of the catalog at `catalog`: the catalog's
/// candidates merged with the entries of the cache file at `cache_path` (opened here, for that catalog). Nothing is made
/// or recorded. The bench of the check (`pending_thumbs`) calls it; a pass reads through [`run_while`].
pub fn pending_work(cache_path: &Path, catalog: &Catalog, height: ThumbHeight) -> Result<Vec<ThumbWork>> {
    let events = std::sync::Arc::new(pg_jobs::events::Bus::new(1));
    let cache = ThumbCache::open(cache_path, &catalog.catalog_id()?, None, pg_model::versions::THUMBS_VERSION, events)
        .map_err(Error::CacheRead)?;
    let shared = pending::Shared::default();
    let ctl = Control::new();
    // Every root of the catalog: the check's list is every file the catalog holds, as it was over every volume.
    let roots: Vec<RootId> = catalog.roots()?.iter().map(|root| root.id).collect();
    let Pending { mut feed, .. } = pending::work(&cache, catalog, height, &roots, &shared, &ctl, pending::PAGE)?;
    let mut items = Vec::new();
    while let Some(page) = feed.next_page(pending::PAGE).map_err(Error::Pipeline)? {
        items.extend(page.into_iter().map(|item| item.work));
    }
    Ok(items)
}

impl ThumbStats {
    /// A pass's stats before it made anything: `needed` files to make, when that is known.
    fn empty(needed: Option<usize>) -> ThumbStats {
        ThumbStats {
            needed,
            cache_bytes: 0,
            made: 0,
            failed: 0,
            unreadable: 0,
            failures: Vec::new(),
            changed: 0,
            discarded: 0,
            not_stored: 0,
            cache_full: false,
            stopped: false,
            complete: false,
            ledger: LedgerOutcome::Untouched,
        }
    }
}

/// [`run`], which ends after the batch in which `still_wanted` turns false: the files it had not made stay changed (no
/// `checked` row is written), so the next pass lists them again. The grid's height changing is such a reason. Each worker's
/// maker comes from `maker` (section 10, D5: production passes [`new_maker`]). An error comes back with what the pass did
/// before it ([`Stopped`], D6), its kind telling the cache's stores and reads from the rest (D7). The pass's span is at
/// `level`.
#[expect(
    clippy::too_many_arguments,
    reason = "the pass's inputs, each its own: the cache, the catalog, the height, ..."
)]
pub fn run_while(
    cache: &ThumbCache,
    catalog_path: &Path,
    mounts: &MountTable,
    thumb: ThumbHeight,
    opts: &Options,
    roots: &[RootId],
    still_wanted: &(dyn Fn() -> bool + Sync),
    maker: &MakerSource,
    ctl: &Control,
    level: PassLevel,
) -> Ran<ThumbStats> {
    // The pass's span in the run's log: the setup before its phase (the catalog's open, the work, the cache's totals), the
    // phase, and the finish after. It owns the pass's tallies: its steps, its flows, and the write transactions made
    // inside it (`pg_catalog` credits the nearest scope).
    let pass = pass_span(level, thumb);
    let _pass = pass.enter();
    let tallies = Tallies::new(&pass);
    let setup_tally = pg_span::tally_handle(&pass, SETUP);
    let setup_step = setup_tally.timer();
    let setup = pg_span::pg_span!(tracing::Level::DEBUG, "thumbs.setup");
    let setup_entered = setup.enter();
    // To read the candidates from, check each file against before its thumbnail is kept, and for the failure ledger.
    let catalog = Catalog::open_for(catalog_path, pg_platform::native::PATH_RULES, Role::Pool, "thumbs.pass")
        .map_err(Error::from)
        .map_err(stopped(ThumbStats::empty(None)))?;
    // While a first import's walk has the indexes the walk reads set aside, the pass has nothing to do now and is not
    // complete: the lanes are woken once they are made (`Catalog::walks_ready`).
    let ready = pg_catalog::skip_while_upgrading(catalog.walks_ready())
        .map_err(Error::from)
        .map_err(stopped(ThumbStats::empty(None)))?;
    if ready.is_none() {
        tracing::debug!(pass = "thumbs", reason = "indexes set aside", "pass.skipped");
        return Ok(ThumbStats::empty(None));
    }
    // The work: the changes since the checkpoints, or a walk of the volumes, read a page at a time (`pending`). Its feed reads
    // the catalog on a connection of its own; the stop request and the feed's read errors are shared with the pass. Its
    // span ends with the read: a walk's pages are the feed's, in the pipeline.
    let shared = pending::Shared::default();
    let pending_span = pg_span::pg_span!(tracing::Level::INFO, "pending.thumbs");
    let Pending { mut feed, snapshot, needed } = pending_span
        .in_scope(|| pending::work(cache, &catalog, thumb, roots, &shared, ctl, pending::PAGE))
        .map_err(stopped(ThumbStats::empty(None)))?;
    drop(pending_span);
    feed.count_into(&pass);
    // The count of the work, when it is known (a walk's is not: its total grows as its pages are read). The pass's total is it.
    match needed {
        Some(owed) => {
            let owed = count_u64(owed);
            if owed > 0 {
                tracing::info!(count = owed, height = thumb.get(), "pending.thumbs");
            } else {
                tracing::debug!(count = owed, height = thumb.get(), "pending.thumbs");
            }
            pass.total(owed);
            pg_span::live(&pass).total(owed);
        }
        None => {
            tracing::info!(height = thumb.get(), volumes = count_u64(snapshot.volumes.len()), "pending.thumbs.walk")
        }
    }
    let mut stats = ThumbStats::empty(needed);
    let (cache_bytes, cache_count) = match cache.totals().map_err(Error::CacheRead) {
        Ok(totals) => totals,
        Err(error) => return Err(stopped(stats)(error)),
    };
    stats.cache_bytes = cache_bytes;
    // What the pass runs with, once per pass (C14): the cache's own limits are logged when it opens (`thumbcache.config`).
    tracing::info!(
        height = thumb.get(),
        batch = count_u64(BATCH),
        page = count_u64(pending::PAGE),
        jpeg_quality = pg_render::maker::JPEG_QUALITY,
        chroma = "4:2:0",
        decode_margin = count_u64(pg_render::display::DECODE_MARGIN),
        ledger_every_ms = u64::try_from(LEDGER_EVERY.as_millis()).unwrap_or(u64::MAX),
        version = pg_model::versions::THUMBS_VERSION,
        cache_bytes = stats.cache_bytes,
        cache_entries = cache_count,
        file_outlier_ms = FILE_OUTLIER_MS,
        "thumbs.config"
    );
    // The Retry count the pass's failures are recorded under: a Retry made while the pass runs makes them stale.
    let retries = match catalog.failure_retries() {
        Ok(retries) => retries,
        Err(e) => return Err(stopped(stats)(Error::Catalog(e))),
    };
    drop(setup_entered);
    drop(setup_step);
    // The thumbnails' buffers, back from the cache's writer with each batch (and from the ones not kept), for the
    // workers to make the next ones in: about a batch's worth and one per worker and slot, not one per file.
    let spare: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());
    // The phase ends when this is dropped: after the last flush, before the cache is checked and shrunk, or when the
    // pass leaves early (an error, a panic).
    let phase = ctl.begin(PassPhase::Thumbs { height: thumb }, needed.map_or(0, count_u64));
    // The writer's state: the catalog (moved in, and back when the pass ends), the thumbnails to keep, the failures.
    let writing = Writing {
        catalog,
        thumbs: Vec::with_capacity(BATCH),
        unwritten: Unwritten { failures: Vec::new(), since: Instant::now(), retries },
        first_failed: None,
        resume_at: BTreeMap::new(),
        stats,
        by_class: BTreeMap::new(),
    };

    // A batch of results, written by the writer's thread: the thumbnails made from the file as listed are kept, the
    // failures recorded; false once the cache is full. Each file's outcome is counted in the pass's flows as it is met.
    let flush = |writing: &mut Writing, batch: &mut Kept<Item, Vec<u8>, Error>| -> Result<bool> {
        let Writing { catalog, thumbs, unwritten, first_failed, resume_at, stats, by_class } = writing;
        // A batch that comes after the stop was asked for is read-ahead: its files were decoded before the stop was seen, and
        // a stopped pass keeps none of them. They stay changed, and their walk resumes before the earliest of their pages (as
        // for a stopped item, below); the sink's `false` ends the pass at once.
        if shared.stop.load(Ordering::Relaxed) {
            let discarded = batch.len();
            for (item, _) in batch.drain(..) {
                if let Some(page) = item.page {
                    let at = resume_at.entry(item.volume).or_insert(page);
                    *at = (*at).min(page);
                }
            }
            stats.discarded += discarded;
            if discarded > 0 {
                tallies.discarded.add(None, count_u64(discarded));
            }
            return Ok(false);
        }
        let rules = catalog.rules();
        // The pass's own error, met on an item (section 10, D2): nothing of the batch is kept, and the pass ends with it.
        if let Some(at) = batch.iter().position(|(_, settled)| matches!(settled, Settled::Ran(Err(ItemError::Pass(_)))))
            && let Some((_, Settled::Ran(Err(ItemError::Pass(e))))) = batch.drain(..).nth(at)
        {
            return Err(e);
        }
        // The made thumbnails' files are checked together, in one read per few hundred (`Catalog::currents`), in the order of
        // the results that are `Ok`: the loop takes one answer for each.
        let checks: Vec<(FileId, Listed)> = batch
            .iter()
            .filter_map(|(item, settled)| match settled {
                Settled::Ran(Ok(_)) => Some((
                    item.work.id,
                    Listed {
                        size: item.work.size,
                        mtime: item.work.source.mtime,
                        turns: item.work.source.turns,
                        content_gen: item.work.source.content_gen,
                    },
                )),
                _ => None,
            })
            .collect();
        let mut current = {
            let mut step = tallies.currents.timer();
            step.items(count_u64(checks.len()));
            catalog.currents(&checks)?.into_iter()
        };
        // The batch's files at their change numbers, as the memo of a rejection keys it (`record_full`).
        let digest = pending::batch_digest(batch.iter().filter_map(|(item, settled)| match settled {
            Settled::Ran(Ok(_)) => Some((item.work.id, item.work.seq)),
            _ => None,
        }));
        // Whether every file of the batch was made and kept: only then is a rejection of the batch memoized.
        let mut all_made = true;
        for (item, settled) in batch.drain(..) {
            // A pulse per result of the batch: the checks and the writes below are per result too.
            pg_span::tick();
            let result = match settled {
                Settled::Ran(result) => result,
                // A stopped item was not run: it is not counted, and its walk resumes before its page (`resume_at`).
                Settled::Stopped => {
                    all_made = false;
                    tallies.stopped.add(None, 1);
                    if let Some(page) = item.page {
                        let at = resume_at.entry(item.volume).or_insert(page);
                        *at = (*at).min(page);
                    }
                    continue;
                }
            };
            let result = match result {
                Ok(data) => Ok(data),
                Err(ItemError::File(failed)) => Err(failed),
                Err(ItemError::Pass(e)) => return Err(e),
            };
            match result {
                // Kept only if made from the file as listed: not changed since (size and mtime, as the scanner
                // decides), nor being rewritten by the app (`Catalog::is_current`). Otherwise tried again by the next
                // pass, from its change number on.
                Ok(data) => {
                    if current.next().unwrap_or(false) {
                        thumbs.push(Thumb { file_id: item.work.id, height: thumb, source: item.work.source, data });
                    } else {
                        spare.lock().unwrap_or_else(PoisonError::into_inner).push(data);
                        stats.changed += 1;
                        tallies.changed.add(None, 1);
                        all_made = false;
                        tracing::trace!(file = item.work.id.get(), "thumbs.changed_since_listed");
                        fold(first_failed, item.work.seq);
                    }
                }
                Err(e) => {
                    all_made = false;
                    stats.failed += 1;
                    tallies.failed.add(None, 1);
                    let failed = Failed::of(&e);
                    *by_class.entry(failed.class()).or_default() += 1;
                    let retry = failed.recorded();
                    if matches!(failed, Failed::Unreadable) {
                        stats.unreadable += 1;
                    }
                    // A file tried again only once it changes is not held back: the next pass starts after it.
                    if !matches!(failed, Failed::Panicked | Failed::Undecodable) {
                        fold(first_failed, item.work.seq);
                    }
                    let place = item.work.place(rules.sep_byte());
                    let shown = file_failure(shown_location(rules, item.work.folder_volume, &place), &e);
                    pg_platform::diag::failure(failed.class(), &shown.error);
                    if let Some(retry) = retry {
                        let failure = LedgerFailure {
                            file_id: item.work.id,
                            mtime: item.work.source.mtime,
                            size: item.work.size,
                            turns: item.work.source.turns,
                            error: shown.error.clone(),
                            retry,
                        };
                        unwritten.failures.push((failure, item.work.seq));
                    }
                    keep_file_failure(&mut stats.failures, shown);
                }
            }
        }
        if unwritten.failures.len() >= BATCH || unwritten.since.elapsed() >= LEDGER_EVERY {
            unwritten.write(catalog, first_failed, &mut stats.ledger, ctl, &tallies.ledger);
        }
        if thumbs.is_empty() {
            // Nothing to keep: the pass goes on unless it is no longer wanted, and then no further item is given.
            if !still_wanted() {
                shared.stop.store(true, Ordering::Relaxed);
            }
            return Ok(true);
        }
        let n = thumbs.len();
        // The failures the ledger holds, among the files made: they leave it (a clear of every file made would take the
        // catalog's write lock at every batch, so only these are asked for, in one statement).
        let ids: Vec<FileId> = thumbs.iter().map(|t| t.file_id).collect();
        let made_known = {
            let mut step = tallies.ledger_probe.timer();
            step.items(count_u64(ids.len()));
            catalog.thumb_failures_among(&ids)?
        };
        let stored = {
            let mut step = tallies.cache_store.timer();
            step.items(count_u64(n));
            cache.put_batch(thumbs, Some(thumb)).map_err(Error::CacheStore)?
        };
        spare.lock().unwrap_or_else(PoisonError::into_inner).extend(thumbs.drain(..).map(|t| t.data));
        if stored {
            stats.made += n;
            tallies.made.add(None, count_u64(n));
            pg_span::live(&pass).items(count_u64(n));
            let made_known: Vec<FileId> = made_known.into_iter().collect();
            if !made_known.is_empty() {
                let mut step = tallies.ledger.timer();
                step.items(count_u64(made_known.len()));
                match catalog.clear_failures(FilePass::Thumbs, &made_known) {
                    Ok(changed) => {
                        stats.ledger.written();
                        if changed {
                            ctl.ledger_changed();
                        }
                    }
                    Err(e) => stats.ledger.failed(&e),
                }
            }
        } else {
            stats.not_stored += n;
            tallies.not_stored.add(None, count_u64(n));
            if cache.suspended() {
                // Turned off during the pass: not full, and the batch is not stored. Nothing it did not store is counted as
                // done.
                stats.stopped = true;
            } else {
                stats.cache_full = true;
                // A batch the cache rejected for want of room, all of whose files were made: the same batch in the same
                // state is not decoded again (`ThumbCache::full_memo_matches`, checked by the feed at each batch).
                if all_made {
                    cache.record_full(digest).map_err(Error::CacheStore)?;
                }
            }
        }
        if stored && !still_wanted() {
            shared.stop.store(true, Ordering::Relaxed);
        }
        Ok(stored)
    };

    // The render steps of this pass's pictures, counted into the pass's span.
    let render = RenderTallies::new(&pass);
    // The feed's results are sunk in the feed's order where a stop allows it, as they complete otherwise (`Order::Completion`).
    let completion = Options { order: Order::Completion, ..opts.clone() };
    let (writing, ran) = pipeline::batched_feed(
        pipeline::FeedPass { feed, opts: &completion, ctl },
        |item: &Item, wide| {
            // A video's poster frame is read by FFmpeg, from its path: a part of the file, not counted as read.
            if item.work.poster_ms.is_some() {
                return Read::Streamed { bytes: 0 };
            }
            // A file whose volume is mounted nowhere (its drive taken out during the pass) is read at no path: the read
            // fails as for a file not found, and the file is tried again with the ledger's retry.
            match item.work.full(mounts) {
                Some(full) => pg_platform::names::set_path(wide, &full),
                None => wide.set(&[]),
            }
            Read::File
        },
        maker,
        |maker, item: &Item, bytes| {
            // A pulse per thumbnail made, on the worker that makes it.
            pg_span::tick();
            // The file is a unit of its own: a slow one is reported with its `render.*` steps and what it was.
            let label = || file_label(bytes, item.work.poster_ms.is_some(), thumb);
            let _unit = tallies.file.unit(Unit::File(item.work.id.get().cast_unsigned()), &label);
            #[cfg(test)]
            tests::fault(item.work.id);
            #[cfg(test)]
            tests::decoded();
            let mut out = spare.lock().unwrap_or_else(PoisonError::into_inner).pop().unwrap_or_default();
            let made = match item.work.poster_ms {
                // A video: its poster frame, read by FFmpeg itself.
                Some(at) => {
                    // FFmpeg opens the file by its disk path, as in import.
                    let disk = pg_platform::names::disk_path_of(&item.work.full(mounts).unwrap_or_default());
                    let height = pg_model::num::index(thumb.get());
                    maker
                        .load_frame_with(&disk, at, item.work.source.turns, height, &render)
                        .and_then(|()| maker.encode_frame_into_with(height, &mut out, &render))
                }
                None => maker.make_into_with(
                    bytes,
                    pg_model::num::index(thumb.get()),
                    item.work.source.turns,
                    &mut out,
                    &render,
                ),
            };
            match made {
                Ok(()) => Ok(out),
                Err(e) => {
                    spare.lock().unwrap_or_else(PoisonError::into_inner).push(out);
                    Err(file_failed(Error::Make(e)))
                }
            }
        },
        // The failures go to the ledger at least every `LEDGER_EVERY`, so the inbox follows a long pass.
        Batch { size: BATCH, every: Some(LEDGER_EVERY) },
        None,
        pipeline::Sink { writer: writing, flush },
    );
    // The finish: everything after the pipeline, the last ledger write and the walks' save included.
    let finish = pg_span::pg_span!(tracing::Level::INFO, "thumbs.finish");
    let _finish_entered = finish.enter();
    let finish_tally = pg_span::tally_handle(&pass, FINISH);
    let _finish_step = finish_tally.timer();
    let Writing { catalog, mut unwritten, mut first_failed, resume_at, mut stats, by_class, .. } = writing;
    // The failures are written whatever ended the pass (an error, a stop, the cache full), before its checkpoint.
    unwritten.write(&catalog, &mut first_failed, &mut stats.ledger, ctl, &tallies.ledger);
    for (class, count) in &by_class {
        tracing::warn!(class = *class, count = count_u64(*count), "thumbs.failed");
    }
    let ended = match ran {
        Ok(ended) => ended,
        Err(halt) => {
            // A setup or pipeline failure is a round error; the pass's own keeps its kind.
            let error = match halt {
                Halt::Pass(e) => e,
                Halt::Pipeline(failed) => Error::Pipeline(failed),
            };
            return Err(stopped(stats)(error));
        }
    };
    // A read of the work that failed ends the pass with the kind it had (the catalog's, or the cache's), not the pipeline's.
    if let pipeline::Ended::FeedFailed(failed) = ended {
        let feed_error = shared.error.lock().unwrap_or_else(PoisonError::into_inner).take();
        return Err(stopped(stats)(feed_error.unwrap_or(Error::Pipeline(failed))));
    }
    drop(phase);
    // The memo ended the feed: the cache is full for the next batch, as its rejection made it (no decode was made for it).
    if shared.memo_full.load(Ordering::Relaxed) {
        stats.cache_full = true;
    }
    // The pass is complete when the work ran to its end: not stopped (by the grid or the pipeline), not cache-full, and not
    // turned off.
    let stop_requested = shared.stop.load(Ordering::Relaxed);
    stats.complete =
        matches!(ended, pipeline::Ended::Exhausted) && !stop_requested && !stats.cache_full && !stats.stopped;
    // A walk that did not finish resumes from where it stopped (`pending`): its keys are saved, the feed's and the stopped
    // items' (the earlier of each volume's). A pass the cache was full for saves none: its walk starts again, as it may.
    if !stats.complete && !stats.cache_full {
        let mut walks: BTreeMap<i64, (i64, i64)> = resume_at;
        let published = shared.resume.lock().unwrap_or_else(PoisonError::into_inner).clone();
        for (volume, at) in published {
            let kept = walks.entry(volume).or_insert(at);
            *kept = (*kept).min(at);
        }
        let keys: Vec<(i64, WalkKey)> =
            walks.into_iter().map(|(volume, at)| (volume, pending::key_of(at.0, at.1))).collect();
        if let Err(e) = cache.save_walks(&snapshot, &keys) {
            return Err(stopped(stats)(Error::CacheStore(e)));
        }
    }
    // The checks after the pipeline are the cache's stores: an error comes back with the stats so far (D6).
    let checked = if stats.complete { cache.checked(&snapshot, first_failed) } else { Ok(()) };
    if let Err(e) = checked.and_then(|()| cache.shrink()) {
        return Err(stopped(stats)(Error::CacheStore(e)));
    }
    // A pass that ran its work to the end accounts for every file its feed handed out: each one is an outcome of a flush.
    // A pass that stopped, or that the cache filled, may leave files in flight no flush saw, so it is not held to it.
    if stats.complete {
        pg_span::balance(&pass, pending::FED.name, OUTCOMES);
    }
    let read = |class| pg_span::tally_handle(&pass, class).totals().map_or(0, |t| t.items);
    let (fed, examined) = (read(pending::FED), read(pending::EXAMINED));
    tracing::info!(
        height = thumb.get(),
        needed = needed.map(count_u64),
        made = count_u64(stats.made),
        failed = count_u64(stats.failed),
        unreadable = count_u64(stats.unreadable),
        changed = count_u64(stats.changed),
        discarded = count_u64(stats.discarded),
        not_stored = count_u64(stats.not_stored),
        failures_kept = count_u64(stats.failures.len()),
        ledger = ?stats.ledger,
        cache_full = stats.cache_full,
        cache_off = stats.stopped,
        memo_full = shared.memo_full.load(Ordering::Relaxed),
        stop_requested,
        since_checked = snapshot.since_checked,
        fed,
        examined,
        complete = stats.complete,
        "thumbs.finished"
    );
    pass.items(count_u64(stats.made));
    pass.failed(count_u64(stats.failed));
    Ok(stats)
}
#[cfg(test)]
mod tests {

    use std::sync::{Arc, Mutex};

    use pg_catalog::fixture::state;
    use pg_jobs_testkit::Quiet;
    use pg_model::bytes::ByteUnits;
    use pg_model::ids::{FileId, RootId};
    use pg_platform::file::ReadFailed;
    use pg_platform::priority::Priority;

    use super::*;

    /// The file whose thumbnail panics.
    static PANIC_ON: Mutex<Option<FileId>> = Mutex::new(None);
    /// The file whose thumbnail asks its pass to stop (before it is made, so the pass is stopped with that file's result
    /// in hand).
    static STOP_ON: Mutex<Option<(FileId, Arc<Control>)>> = Mutex::new(None);
    use pg_testkit::ONE_PASS;

    /// The system's mount table, by which the passes reach the run folders.
    fn test_mounts() -> Arc<pg_platform::mounts::MountTable> {
        pg_platform::testing::system_mounts().0.table()
    }

    /// The folder at `path` (in a run folder) as the catalog holds it.
    fn located(path: &std::path::Path) -> std::io::Result<pg_model::location::Location> {
        Ok(pg_platform::testing::located(path)?.1)
    }

    /// Every root of catalog `c`: the roots a test's passes are given (the library folders the test added).
    fn roots_of(c: &Catalog) -> Vec<RootId> {
        c.roots().unwrap().iter().map(|root| root.id).collect()
    }

    /// Every root of the catalog at `catalog_path`, as [`roots_of`] gives them.
    fn roots_at(catalog_path: &std::path::Path) -> Vec<RootId> {
        let c = Catalog::open_for(catalog_path, pg_platform::native::PATH_RULES, Role::Pool, "thumbs.test").unwrap();
        roots_of(&c)
    }

    /// Asks the pass to stop when `id` is the file asked for, and panics when it is the file that panics.
    pub(super) fn fault(id: FileId) {
        if let Some((stop, ctl)) = STOP_ON.lock().unwrap_or_else(PoisonError::into_inner).as_ref()
            && *stop == id
        {
            ctl.request_stop();
        }
        assert!(
            *PANIC_ON.lock().unwrap_or_else(PoisonError::into_inner) != Some(id),
            "a fault: the thumbnail of file {} panics",
            id.get()
        );
    }

    /// The decodes the passes have made: one entry per thumbnail a worker asked the maker for (`decoded`).
    static DECODES: Mutex<Vec<()>> = Mutex::new(Vec::new());

    /// Counts one decode.
    pub(super) fn decoded() {
        DECODES.lock().unwrap_or_else(PoisonError::into_inner).push(());
    }

    /// The decodes made so far.
    fn decodes() -> usize {
        DECODES.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// A cache with no room for any batch rejects each one, and a round that was rejected for want of room, all of whose
    /// files were made, memoizes the batch: the next round with the same batch in the same state decodes nothing before it
    /// stops (`pending`'s feed checks the memo at each batch; this test runs one worker, so a batch is the same files in
    /// the same order each round).
    #[test]
    fn a_cache_full_round_decodes_nothing_after_the_memo() {
        let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
        let names: Vec<String> = (0..=BATCH).map(|i| format!("{i:03}.png")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let (_dir, catalog_path, _c, cache, _quiet) = imported("thumbs-memo", &refs, 1);
        let opts = Options::sized(
            pg_jobs::pipeline::Readers::Fixed(std::num::NonZeroUsize::MIN),
            std::num::NonZeroUsize::MIN,
            Priority::Normal,
        )
        .unwrap();
        let first = run(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &Control::new(),
            PassLevel::Info,
        )
        .unwrap();
        assert!(first.cache_full, "the cache has no room for a batch");
        let decoded_first = decodes();
        assert!(decoded_first > 0, "the first round decodes its batch");
        let second = run(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &Control::new(),
            PassLevel::Info,
        )
        .unwrap();
        assert!(second.cache_full, "the second round is full too");
        assert_eq!(decodes() - decoded_first, 0, "the memo stops the batch before its decode");
    }

    /// The pass in the run's log (section 3.6 of the import tracing plan): `pass.thumbs` is covered by its steps (the
    /// setup, the pipeline's, the finish), its flows balance (every file fed is made, not stored, changed, failed, stopped
    /// or discarded), and it says what it ran with (`thumbs.config`, `thumbcache.config` at the cache's open) and what it
    /// did (`thumbs.finished`).
    #[test]
    fn the_pass_is_covered_by_its_steps_and_its_flows_balance() {
        let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
        let (_dir, catalog_path, _c, cache, _quiet) = imported("thumbs-coverage", &["a.png", "b.png"], i64::GIB);
        let (ran, records) = pg_testkit::capture_records(|| {
            run(
                &cache,
                &catalog_path,
                &test_mounts(),
                ThumbHeight::of::<64>(),
                &Options::new(Priority::Normal),
                &roots_at(&catalog_path),
                &Control::new(),
                PassLevel::Info,
            )
        });
        let stats = ran.unwrap();
        assert_eq!((stats.made, stats.failed, stats.complete), (2, 0, true));
        pg_testkit::assert_coverage(&records, "pass.thumbs", 0.8);
        let text: Vec<String> = records.iter().map(ToString::to_string).collect();
        assert!(!text.iter().any(|r| r.contains("flow imbalance")), "the pass's flows balance");
        assert!(text.iter().any(|r| r.contains("thumbs.flow.made")), "the made flow is tallied");
        assert!(text.iter().any(|r| r.contains("thumbs.config")), "the pass says what it runs with");
        assert!(text.iter().any(|r| r.contains("thumbs.finished")), "the pass says what it did");
    }

    // A panic is counted as a failure, but doesn't hold the pass's checkpoint back: the next pass doesn't list the
    // file again (it would only panic again, and log its backtrace every time), until it changes.
    #[test]
    fn a_file_whose_thumbnail_panics_is_not_listed_again() {
        let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
        let (dir, catalog_path, mut c) = pictures("thumbs-panic", &["a.png", "b.png"]);
        let ctl = Control::new();
        // The ledger's changes the pass announces (`Control::ledger_changed`): one entry per announcement.
        let announced = Arc::new(Mutex::new(Vec::<()>::new()));
        let counted = announced.clone();
        ctl.on_ledger_change(move || {
            counted.lock().unwrap_or_else(PoisonError::into_inner).push(());
        })
        .unwrap();
        let root = located(&dir.join("images")).unwrap();
        assert!(c.add_root(&root).unwrap());
        let scan_stats = pg_scan::scan(&mut c, &root, &test_mounts(), &ctl).unwrap();
        assert_eq!(scan_stats.files, 2, "both pictures are seen");
        let opts = Options::new(Priority::Normal);
        let import_stats = pg_import::import(&mut c, &test_mounts(), &opts, &roots_at(&catalog_path), &ctl).unwrap();
        assert_eq!(import_stats.pending, 2, "both pictures are imported");
        *PANIC_ON.lock().unwrap_or_else(PoisonError::into_inner) = Some(state::file_id(&c, "a.png").unwrap());
        let announcements = || announced.lock().unwrap_or_else(PoisonError::into_inner).len();
        let before = announcements();

        let (events, _quiet) = Quiet::bus();
        let cache = ThumbCache::open(
            &dir.join("thumbs.sqlite"),
            &c.catalog_id().unwrap(),
            pg_model::cache::ThumbCap::from_bytes(i64::GIB),
            pg_model::versions::THUMBS_VERSION,
            events,
        )
        .unwrap();
        let first = run(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &ctl,
            PassLevel::Info,
        )
        .unwrap();
        assert_eq!(
            (first.needed, first.made, first.failed, first.complete),
            (None, 1, 1, true),
            "a walk's count is not known"
        );
        assert_eq!((first.unreadable, first.ledger), (0, LedgerOutcome::Written));
        assert_eq!(announcements(), before + 1, "the ledger's write was announced");
        assert_eq!(ctl.snapshot().phase, PassPhase::Idle, "the phase ended");
        // The ledger holds it, not to be tried again by the pass.
        let panicked = state::file_id(&c, "a.png").unwrap();
        let [failed] = &c.failed_files(FilePass::Thumbs, 10).unwrap()[..] else { panic!("one failure") };
        assert_eq!((failed.file_id, failed.retry), (panicked, false));
        assert!(failed.error.contains("a fault"), "{}", failed.error);
        let second = run(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &ctl,
            PassLevel::Info,
        )
        .unwrap();
        assert_eq!(
            (second.needed, second.made, second.failed),
            (Some(0), 0, 0),
            "the file that panicked is not listed again"
        );
        assert_eq!(second.ledger, LedgerOutcome::Untouched, "an empty pass touches no ledger");
        // The user's Retry, the fault gone: the file is made, and leaves the ledger.
        *PANIC_ON.lock().unwrap_or_else(PoisonError::into_inner) = None;
        c.retry_failures(FilePass::Thumbs).unwrap();
        let third = run(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &ctl,
            PassLevel::Info,
        )
        .unwrap();
        assert_eq!((third.needed, third.made, third.failed), (Some(1), 1, 0));
        assert!(c.recorded_failures(FilePass::Thumbs).unwrap().is_empty());
        // The Retry deleted the row itself, so the made file clears nothing: nothing more is announced.
        assert_eq!(third.ledger, LedgerOutcome::Untouched);
        assert_eq!(announcements(), before + 1);
    }

    /// The files a pass at `height` would make now, read to their end as a pass reads them, with the snapshot it would
    /// checkpoint from.
    fn owed_of(cache: &ThumbCache, c: &Catalog, height: ThumbHeight) -> (Vec<ThumbWork>, pg_thumbcache::Snapshot) {
        use pg_jobs::pipeline::Feed;
        let shared = pending::Shared::default();
        let ctl = Control::new();
        let mut listed = pending::work(cache, c, height, &roots_of(c), &shared, &ctl, pending::PAGE).unwrap();
        let mut items = Vec::new();
        while let Some(page) = listed.feed.next_page(pending::PAGE).unwrap() {
            items.extend(page.into_iter().map(|item| item.work));
        }
        (items, listed.snapshot)
    }

    /// What [`imported`] makes: the run folder, the catalog's path, the open catalog, the cache, and the watch on the
    /// cache's events.
    type Imported = (std::path::PathBuf, std::path::PathBuf, Catalog, ThumbCache, Quiet<pg_thumbcache::Event>);

    /// A run folder of its own whose `images` folder holds `names` as small PNGs, and the catalog prepared beside them:
    /// the folder, the catalog's path, and the catalog.
    fn pictures(prefix: &str, names: &[&str]) -> (std::path::PathBuf, std::path::PathBuf, Catalog) {
        let dir = pg_testkit::run_folder_with("scratch_thumbs", prefix, &["images"]).unwrap();
        for name in names {
            std::fs::write(dir.join("images").join(name), pg_codec::fixtures::png_rgb(8, 8, &[128; 192]).unwrap())
                .unwrap();
        }
        let catalog_path = dir.join("catalog.sqlite");
        let c =
            Catalog::prepare(&catalog_path, pg_catalog::Versions::current(), pg_platform::native::PATH_RULES).unwrap();
        (dir, catalog_path, c)
    }

    /// A library folder in a run folder with `names` (small PNGs), scanned and imported, and a cache of `cap` bytes for
    /// its catalog.
    fn imported(prefix: &str, names: &[&str], cap: i64) -> Imported {
        let (dir, catalog_path, mut c) = pictures(prefix, names);
        let ctl = Control::new();
        let root = located(&dir.join("images")).unwrap();
        assert!(c.add_root(&root).unwrap());
        let scan_stats = pg_scan::scan(&mut c, &root, &test_mounts(), &ctl).unwrap();
        assert_eq!(scan_stats.files, u64::try_from(names.len()).unwrap(), "every picture is seen");
        let import_stats =
            pg_import::import(&mut c, &test_mounts(), &Options::new(Priority::Normal), &roots_at(&catalog_path), &ctl)
                .unwrap();
        assert_eq!(import_stats.pending, names.len(), "every picture is imported");
        let (events, quiet) = Quiet::bus();
        let cache = ThumbCache::open(
            &dir.join("thumbs.sqlite"),
            &c.catalog_id().unwrap(),
            pg_model::cache::ThumbCap::from_bytes(cap),
            pg_model::versions::THUMBS_VERSION,
            events,
        )
        .unwrap();
        (dir, catalog_path, c, cache, quiet)
    }

    // A pass stopped after its batch (`still_wanted` false, as a zoom makes it) writes no `checked` row: the files it did
    // not make are listed again, and the pass that runs through writes the row and leaves nothing listed.
    #[test]
    fn a_stopped_pass_writes_no_checked_row_and_the_next_one_makes_the_rest() {
        let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
        // More files than one batch (`BATCH`), so the stop leaves some.
        let names: Vec<String> = (0..=BATCH).map(|i| format!("{i:03}.png")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let (_dir, catalog_path, c, cache, _quiet) = imported("thumbs-stop", &refs, i64::GIB);
        let opts = Options::new(Priority::Normal);
        let stopped = run_while(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &|| false,
            &new_maker,
            &Control::new(),
            PassLevel::Info,
        )
        .unwrap();
        assert!(!stopped.complete, "a stopped pass is not complete");
        assert!(stopped.made > 0 && stopped.made < BATCH + 1, "one batch was made: {}", stopped.made);
        let (listed, listed_snapshot) = owed_of(&cache, &c, ThumbHeight::of::<64>());
        assert!(!listed_snapshot.since_checked, "no checked row: the pass is not done");
        assert_eq!(listed.len(), BATCH + 1 - stopped.made, "the files not made are listed again");
        let done = run_while(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &|| true,
            &new_maker,
            &Control::new(),
            PassLevel::Info,
        )
        .unwrap();
        assert!(done.complete);
        let (after, after_snapshot) = owed_of(&cache, &c, ThumbHeight::of::<64>());
        assert!(after_snapshot.since_checked, "the complete pass wrote the checked row");
        assert!(after.is_empty(), "nothing is listed after it");
    }

    // A ledger that can't be written (its writes fail, as an aborted statement would) is `Failed`; the pass goes on,
    // and the file it would have recorded holds the pass's checkpoint back, so the next pass lists it again (here, one
    // that panics, which a recorded failure would keep out of the next pass).
    #[test]
    fn a_ledger_that_cant_be_written_fails_the_ledger_and_not_the_pass() {
        let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
        let (_dir, catalog_path, c, cache, _quiet) = imported("thumbs-ledger-fails", &["a.png", "b.png"], i64::GIB);
        *PANIC_ON.lock().unwrap_or_else(PoisonError::into_inner) = Some(state::file_id(&c, "a.png").unwrap());
        let opts = Options::new(Priority::Normal);
        let failing = pg_catalog::fixture::LedgerWritesFail::on(&c).unwrap();
        let first = run(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &Control::new(),
            PassLevel::Info,
        )
        .unwrap();
        drop(failing);
        assert!(matches!(first.ledger, LedgerOutcome::Failed(_)), "{:?}", first.ledger);
        assert_eq!((first.made, first.failed, first.complete), (1, 1, true), "the pass went on");
        assert!(c.failed_files(FilePass::Thumbs, 10).unwrap().is_empty(), "nothing was recorded");
        // Its change number held the checkpoint back: the next pass lists it again, and records it.
        let second = run(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &Control::new(),
            PassLevel::Info,
        )
        .unwrap();
        *PANIC_ON.lock().unwrap_or_else(PoisonError::into_inner) = None;
        assert_eq!((second.needed, second.failed, second.ledger), (Some(1), 1, LedgerOutcome::Written));
        assert_eq!(c.failed_files(FilePass::Thumbs, 10).unwrap().len(), 1);
    }

    // The failures are written however the pass ends: here, with the cache full at the first batch.
    #[test]
    fn the_ledger_is_written_when_the_cache_fills() {
        let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
        let (_dir, catalog_path, c, cache, _quiet) = imported("thumbs-ledger-full", &["a.png", "b.png"], 1);
        *PANIC_ON.lock().unwrap_or_else(PoisonError::into_inner) = Some(state::file_id(&c, "a.png").unwrap());
        let first = run(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &Options::new(Priority::Normal),
            &roots_at(&catalog_path),
            &Control::new(),
            PassLevel::Info,
        )
        .unwrap();
        *PANIC_ON.lock().unwrap_or_else(PoisonError::into_inner) = None;
        assert!(first.cache_full && !first.complete);
        assert_eq!(first.ledger, LedgerOutcome::Written);
        assert_eq!(c.failed_files(FilePass::Thumbs, 10).unwrap().len(), 1);
    }

    // The failures are written when the pass is stopped too, not only when it runs to its end: a file fails, and the
    // stop is asked in its thumbnail, so the pass ends with that failure waiting for the ledger.
    #[test]
    fn the_ledger_is_written_when_the_pass_is_stopped() {
        let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
        let (_dir, catalog_path, c, cache, _quiet) = imported("thumbs-ledger-stop", &["a.png", "b.png"], i64::GIB);
        let a = state::file_id(&c, "a.png").unwrap();
        *PANIC_ON.lock().unwrap_or_else(PoisonError::into_inner) = Some(a);
        let ctl = Arc::new(Control::new());
        *STOP_ON.lock().unwrap_or_else(PoisonError::into_inner) = Some((a, ctl.clone()));
        let first = run(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &Options::new(Priority::Normal),
            &roots_at(&catalog_path),
            &ctl,
            PassLevel::Info,
        )
        .unwrap();
        *PANIC_ON.lock().unwrap_or_else(PoisonError::into_inner) = None;
        *STOP_ON.lock().unwrap_or_else(PoisonError::into_inner) = None;
        assert_eq!(first.failed, 1, "the file that panicked was reached before the stop");
        assert_eq!(first.ledger, LedgerOutcome::Written);
        let [failed] = &c.failed_files(FilePass::Thumbs, 10).unwrap()[..] else { panic!("one failure recorded") };
        assert_eq!(failed.file_id, a);
    }

    // A pass that ends with an error (here, the cache refuses the batch it stores) writes the failures it has before
    // it returns the error, so the ledger holds the file that panicked, and the pass's checkpoint is not moved. The
    // next pass, the cache working, makes the file that was refused; the one that panicked is held by its row (not
    // tried again until it changes), so the ledger holds it once.
    #[test]
    fn a_pass_that_errors_writes_its_failures_before_it_returns_the_error() {
        let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
        let (dir, catalog_path, c, cache, _quiet) = imported("thumbs-pass-error", &["a.png", "b.png"], i64::GIB);
        let a = state::file_id(&c, "a.png").unwrap();
        *PANIC_ON.lock().unwrap_or_else(PoisonError::into_inner) = Some(a);
        // The cache's data table refuses every thumbnail: the store's error comes back to the pass.
        pg_thumbcache::fault::refuse_stores(&dir.join("thumbs.sqlite")).unwrap();
        let opts = Options::new(Priority::Normal);
        let err = run(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &Control::new(),
            PassLevel::Info,
        )
        .err()
        .expect("the pass returns the store's error");
        pg_thumbcache::fault::allow_stores(&dir.join("thumbs.sqlite")).unwrap();
        assert!(format!("{err:#}").contains("the cache refuses the thumbnail"), "{err:#}");
        // The failure was written before the error was returned, and it is the one that panicked.
        let [failed] = &c.failed_files(FilePass::Thumbs, 10).unwrap()[..] else { panic!("one failure recorded") };
        assert_eq!((failed.file_id, failed.retry), (a, false));
        assert!(failed.error.contains("a fault"), "{}", failed.error);
        // The next pass, with the cache working: the refused file is made, the one that panicked is not listed (its row
        // holds it), and the ledger still holds it once. The first pass's walk is open, so the count is not known yet.
        let second = run(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &Control::new(),
            PassLevel::Info,
        )
        .unwrap();
        *PANIC_ON.lock().unwrap_or_else(PoisonError::into_inner) = None;
        assert_eq!((second.needed, second.made, second.failed, second.complete), (None, 1, 0, true));
        assert_eq!(c.failed_files(FilePass::Thumbs, 10).unwrap().len(), 1);
    }

    // A failure's kind, by its error's type, never its text: what the ledger records, and with which retry.
    #[test]
    fn a_failure_is_classified_by_its_class() {
        use std::io::{Error as IoError, ErrorKind};

        // A file's failure, as the pass's contract makes it (D4); anything else is the pass's.
        let file = |e: Error| match file_failed(e) {
            ItemError::File(failed) => failed,
            ItemError::Pass(e) => panic!("{e} is the pass's, not the file's"),
        };
        // A picture that doesn't decode is the file's: recorded, and not tried again until it changes.
        let undecodable = file(Error::Make(MakeError::Undecodable(pg_render::Error::Invalid("decoding the JPEG"))));
        assert_eq!((Failed::of(&undecodable), Failed::of(&undecodable).recorded()), (Failed::Undecodable, Some(false)));
        let unreadable =
            file(Error::Make(MakeError::Unreadable(ReadFailed::from(IoError::new(ErrorKind::NotFound, "gone")))));
        assert_eq!((Failed::of(&unreadable), Failed::of(&unreadable).recorded()), (Failed::Unreadable, None));
        let panicked = JobFailed::panic("boom".into());
        assert_eq!((Failed::of(&panicked), Failed::of(&panicked).recorded()), (Failed::Panicked, Some(false)));
        // The pipeline's read of the file, before any decoder.
        let read = file(Error::Read {
            what: "reading a.jpg".into(),
            source: IoError::new(ErrorKind::UnexpectedEof, "cut short"),
        });
        assert_eq!((Failed::of(&read), Failed::of(&read).recorded()), (Failed::Unreadable, None));
        // No per-file failure is `Other` (D4): a catalog or a cache error is the pass's.
        assert!(matches!(
            file_failed(Error::Render(pg_render::Error::Invalid("no maker here"))),
            ItemError::Pass(Error::Render(_))
        ));
        assert!(matches!(
            file_failed(Error::CacheStore(pg_thumbcache::Error::Invalid("refused".into()))),
            ItemError::Pass(Error::CacheStore(_))
        ));
    }

    // A maker that can't start fails the pass with its own error, typed (section 10, D3 and D5): `Render`, a round error,
    // with the pass's stats beside it.
    #[test]
    fn a_maker_that_cant_start_is_the_passes_render_error() {
        let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
        let (_dir, catalog_path, _c, cache, _quiet) = imported("thumbs-no-maker", &["a.png"], i64::GIB);
        let failing = || -> Result<Maker> { Err(Error::Render(pg_render::Error::Invalid("no maker here"))) };
        let opts = Options::new(Priority::Normal);
        let stopped = run_while(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &|| true,
            &failing,
            &Control::new(),
            PassLevel::Info,
        )
        .err()
        .expect("the pass fails");
        assert!(matches!(stopped.error, Error::Render(_)), "{stopped:?}");
        // A first pass is a walk, whose count is not known until it ends (`pending::walk`, plan 4.7).
        assert_eq!(stopped.stats.needed, None, "the stats come back with the error");
    }

    #[test]
    fn a_ledger_outcome_keeps_its_first_failure() {
        let mut outcome = LedgerOutcome::Untouched;
        outcome.written();
        assert_eq!(outcome, LedgerOutcome::Written);
        outcome.failed(&std::io::Error::other("busy"));
        outcome.written();
        outcome.failed(&std::io::Error::other("later"));
        assert_eq!(outcome, LedgerOutcome::Failed("busy".into()));
    }

    // A file that doesn't decode is recorded, and not tried again until it changes (or Retry clears its row, as a panic
    // does); once it decodes it is made, and its row is gone. A file that can't be read (gone since the listing) is
    // counted apart, and not recorded.
    #[test]
    fn a_file_that_doesnt_decode_is_recorded_and_one_unread_is_not() {
        let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
        let (dir, catalog_path, mut c) = pictures("thumbs-ledger", &["a.png", "b.png", "c.png"]);
        let images = dir.join("images");
        let ctl = Control::new();
        let root = located(&images).unwrap();
        assert!(c.add_root(&root).unwrap());
        let scan_stats = pg_scan::scan(&mut c, &root, &test_mounts(), &ctl).unwrap();
        assert_eq!(scan_stats.files, 3, "all three pictures are seen");
        let opts = Options::new(Priority::Normal);
        let import_stats = pg_import::import(&mut c, &test_mounts(), &opts, &roots_at(&catalog_path), &ctl).unwrap();
        assert_eq!(import_stats.pending, 3, "all three pictures are imported");
        // Damaged after the import, at the same size and time (as a disk error would leave it): the catalog has it as
        // it was. Another goes.
        let a = images.join("a.png");
        let (len, mtime) = {
            let meta = std::fs::metadata(&a).unwrap();
            (meta.len(), meta.modified().unwrap())
        };
        std::fs::write(&a, vec![0u8; usize::try_from(len).unwrap()]).unwrap();
        std::fs::File::options().write(true).open(&a).unwrap().set_modified(mtime).unwrap();
        std::fs::remove_file(images.join("b.png")).unwrap();

        let (events, _quiet) = Quiet::bus();
        let cache = ThumbCache::open(
            &dir.join("thumbs.sqlite"),
            &c.catalog_id().unwrap(),
            pg_model::cache::ThumbCap::from_bytes(i64::GIB),
            pg_model::versions::THUMBS_VERSION,
            events,
        )
        .unwrap();
        let first = run(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &ctl,
            PassLevel::Info,
        )
        .unwrap();
        assert_eq!((first.needed, first.made, first.failed, first.unreadable), (None, 1, 2, 1));
        let [failed] = &c.failed_files(FilePass::Thumbs, 10).unwrap()[..] else { panic!("one failure") };
        assert_eq!((failed.file_id, failed.retry), (state::file_id(&c, "a.png").unwrap(), false));
        // Not tried again (its row holds it); the file that could not be read is, and the recorded one is not news again.
        let summary = c.ledger_entries(false).unwrap();
        let second = run(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &ctl,
            PassLevel::Info,
        )
        .unwrap();
        assert_eq!((second.needed, second.failed), (Some(1), 1));
        assert_eq!(c.ledger_entries(false).unwrap(), summary);
        // Mended in place, and the user's Retry: it is made, and leaves the ledger.
        std::fs::write(&a, pg_codec::fixtures::png_rgb(8, 8, &[128; 192]).unwrap()).unwrap();
        std::fs::File::options().write(true).open(&a).unwrap().set_modified(mtime).unwrap();
        c.retry_failures(FilePass::Thumbs).unwrap();
        let third = run(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &ctl,
            PassLevel::Info,
        )
        .unwrap();
        assert_eq!((third.made, third.unreadable), (1, 1));
        assert!(c.recorded_failures(FilePass::Thumbs).unwrap().is_empty());
    }

    /// A thumbnail pass at `height`, as the lane runs one.
    fn pass_at(cache: &ThumbCache, catalog_path: &std::path::Path, height: ThumbHeight) -> Ran<ThumbStats> {
        let opts = Options::new(Priority::Normal);
        let ctl = Control::new();
        run(cache, catalog_path, &test_mounts(), height, &opts, &roots_at(catalog_path), &ctl, PassLevel::Info)
    }

    /// A placeholder pass, as the lane runs one.
    fn placeholders_of(
        cache: &ThumbCache,
        c: &mut Catalog,
        catalog_path: &std::path::Path,
    ) -> Ran<placeholders::PlaceholderStats> {
        placeholders::run_while(
            c,
            &test_mounts(),
            cache,
            &Options::new(Priority::Normal),
            &roots_at(catalog_path),
            &|| true,
            &new_maker,
            &Control::new(),
            PassLevel::Info,
        )
    }

    // A cached thumbnail whose row doesn't read is that file's, not the pass's (section 10, D8): its placeholder is made
    // from its original, the pass runs to its end, and the entry is forgotten so that the next thumbnail pass makes it
    // again, behind its checkpoint as it was.
    #[test]
    fn a_placeholder_whose_cached_thumbnail_doesnt_read_is_made_from_the_original() {
        let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
        let (dir, catalog_path, mut c, cache, _quiet) = imported("placeholder-bad-row", &["a.png", "b.png"], i64::GIB);
        let height = ThumbHeight::of::<256>();
        let made = pass_at(&cache, &catalog_path, height).unwrap();
        assert_eq!((made.made, made.complete), (2, true));
        let a = state::file_id(&c, "a.png").unwrap();
        assert_eq!(pg_thumbcache::fault::spoil_jpegs(&dir.join("thumbs.sqlite"), a.get()).unwrap(), 1);
        let placed = placeholders_of(&cache, &mut c, &catalog_path).unwrap();
        assert_eq!((placed.made, placed.from_cache, placed.failed, placed.complete), (2, 1, 0, true));
        assert_eq!(cache.entries_at(height, &[a]).unwrap(), vec![None], "the entry is forgotten");
        let again = pass_at(&cache, &catalog_path, height).unwrap();
        assert_eq!((again.made, again.complete), (1, true), "and made again");
    }

    // A cache that can't be read is the pass's own error, typed (section 10, D7): `CacheRead`, for the thumbnail pass (it
    // can't read where to start) and for the placeholder pass (it can't look for a file's thumbnail). Read again, both
    // passes make what they owed.
    #[test]
    fn a_cache_that_cant_be_read_is_the_passes_cache_read_error() {
        let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
        let (dir, catalog_path, mut c, cache, _quiet) = imported("cache-read", &["a.png"], i64::GIB);
        let file = dir.join("thumbs.sqlite");
        let height = ThumbHeight::of::<256>();
        pg_thumbcache::fault::break_marks(&file).unwrap();
        let stopped = pass_at(&cache, &catalog_path, height).err().expect("the pass can't start");
        assert!(matches!(stopped.error, Error::CacheRead(_)), "{stopped:?}");
        pg_thumbcache::fault::mend_marks(&file).unwrap();
        assert_eq!(pass_at(&cache, &catalog_path, height).unwrap().made, 1);

        pg_thumbcache::fault::break_reads(&file).unwrap();
        let stopped = placeholders_of(&cache, &mut c, &catalog_path).expect_err("the pass can't look");
        assert!(matches!(stopped.error, Error::CacheRead(_)), "{stopped:?}");
        assert_eq!(c.owed_placeholders().unwrap(), 1, "the placeholder stays owed");
    }

    // The placeholders follow the thumbnails: a file whose thumbnail is made gets its placeholder from its original (these
    // thumbnails are too small to serve one), and a file the thumbnails record as undecodable owes none (its row in the
    // Thumbs ledger holds it, as the owed query has it), so the owed count is what is left.
    #[test]
    fn placeholders_follow_the_thumbnails_and_an_undecodable_file_owes_none() {
        let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
        let (dir, catalog_path, mut c) = pictures("thumbs-placeholders", &["a.png", "b.png"]);
        let images = dir.join("images");
        let ctl = Control::new();
        let root = located(&images).unwrap();
        assert!(c.add_root(&root).unwrap());
        let scan_stats = pg_scan::scan(&mut c, &root, &test_mounts(), &ctl).unwrap();
        assert_eq!(scan_stats.files, 2, "both pictures are seen");
        let opts = Options::new(Priority::Normal);
        let import_stats = pg_import::import(&mut c, &test_mounts(), &opts, &roots_at(&catalog_path), &ctl).unwrap();
        assert_eq!(import_stats.pending, 2, "both pictures are imported");
        // Damaged after the import, at the same size and time: the import's analysis is what the catalog has.
        let b = images.join("b.png");
        let (len, mtime) = {
            let meta = std::fs::metadata(&b).unwrap();
            (meta.len(), meta.modified().unwrap())
        };
        std::fs::write(&b, vec![0u8; usize::try_from(len).unwrap()]).unwrap();
        std::fs::File::options().write(true).open(&b).unwrap().set_modified(mtime).unwrap();

        let (events, _quiet) = Quiet::bus();
        let cache = ThumbCache::open(
            &dir.join("thumbs.sqlite"),
            &c.catalog_id().unwrap(),
            pg_model::cache::ThumbCap::from_bytes(i64::GIB),
            pg_model::versions::THUMBS_VERSION,
            events,
        )
        .unwrap();
        assert_eq!(c.owed_placeholders().unwrap(), 2, "both are owed before the thumbnails");
        let thumbs = run(
            &cache,
            &catalog_path,
            &test_mounts(),
            ThumbHeight::of::<64>(),
            &opts,
            &roots_at(&catalog_path),
            &ctl,
            PassLevel::Info,
        )
        .unwrap();
        assert_eq!((thumbs.made, thumbs.failed), (1, 1));
        assert_eq!(c.owed_placeholders().unwrap(), 1, "the undecodable file is held by its ledger row");
        let placed = crate::placeholders::run_while(
            &mut c,
            &test_mounts(),
            &cache,
            &opts,
            &roots_at(&catalog_path),
            &|| true,
            &new_maker,
            &ctl,
            PassLevel::Info,
        )
        .unwrap();
        assert_eq!((placed.needed, placed.made, placed.from_cache, placed.failed), (1, 1, 0, 0));
        assert!(placed.complete);
        assert_eq!(c.owed_placeholders().unwrap(), 0);
        let [failed] = &c.failed_files(FilePass::Thumbs, 10).unwrap()[..] else { panic!("one failure") };
        assert_eq!((failed.file_id, failed.retry), (state::file_id(&c, "b.png").unwrap(), false));
    }
}
