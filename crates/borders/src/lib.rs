//! Borders (`pg_analysis::borders`): the pass after the import that looks for them in the files it analyzed, and in
//! every file after a new detector (`files.borders_due`), each decoded at full size. The tools that report on
//! borders, or take review marks into the catalog, were the command line's, which is gone; the borders' eval tools went with it.

#![forbid(unsafe_code)]

use std::cell::Cell;
use std::collections::BTreeMap;

use pg_analysis::analyze::{Analyzer, FileBorders};
use pg_catalog::Catalog;
use pg_catalog::ledger::Failure;
use pg_catalog::{Cursor, PAGE_ROWS, WorkItem};
use pg_jobs::control::Control;
use pg_jobs::failure::{Class, Failed};
use pg_jobs::pipeline::{self, Batch, Feed, FeedError, Halt, ItemError, Kept, Options, Order, Read, Settled};
use pg_model::ids::{FileId, RootId};
use pg_model::notice::FilePass;
use pg_model::num::count_u64;
use pg_model::progress::PassPhase;
use pg_platform::mounts::MountTable;
use pg_span::{Class as Step, Counts, TallyHandle, Unit};

/// A file whose look for borders takes at least this long is reported on its own (`borders.file.slow`, with its steps):
/// a full-size decode of a large photo takes about a second, so five is a file worth naming.
const FILE_OUTLIER_MS: u32 = 5_000;

/// The steps of the pass's own thread (the lane's): the list's open, and the end's counts. They partition that thread's
/// time with the pipeline's own steps (its writer runs the flush on this thread).
const SETUP: Step = Step::step("borders.setup");
/// The pass's end: the counts read and logged (see [`SETUP`]).
const FINISH: Step = Step::step("borders.finish");
/// One page of the feed: the cursor's keyset page and its probes. Nested: the pipeline's feed step holds it, under its
/// dispenser lock. Items: the files the page yields.
const FEED_PAGE: Step = Step::nested("borders.feed.page");
/// The probe of a page's files in the failure ledger (one statement per page, plan 4.2). Items: the files probed.
const FEED_LEDGER_PROBE: Step = Step::nested("borders.feed.ledger_probe");
/// One file's look for borders on a worker (the analyzer's read of its metadata, its full-size decode and the detector),
/// a unit of its own (`Unit::File`): nested in the pipeline's work step.
const FILE: Step = Step::nested("borders.file").outlier_ms(FILE_OUTLIER_MS);
/// A batch's stores of the borders found (`BordersWriter::store_borders`). Items: the files stored.
const WRITE_STORE: Step = Step::nested("borders.write.store");
/// A batch's writes to the failure ledger (its failures recorded, its files found cleared). Items: the rows written.
const WRITE_LEDGER: Step = Step::nested("borders.write.ledger");

/// The files the feed gave the pipeline: the whole of the pass's balance (`pg_span::balance`), whose parts are what each
/// file came to in the flush (the flows below).
const FED: Step = Step::flow("borders.flow.fed");
/// Files whose borders were found and stored.
const FOUND: Step = Step::flow("borders.flow.found");
/// Files read and looked at, with no borders (or not looked for: animated, too small), stored as none.
const NONE: Step = Step::flow("borders.flow.none");
/// Files that don't decode (or the detector panicked on): stored as none, and recorded in the failure ledger.
const UNDECODABLE: Step = Step::flow("borders.flow.undecodable");
/// Files that couldn't be read: nothing stored, still due.
const UNREADABLE: Step = Step::flow("borders.flow.unreadable");
/// Files whose store was refused (changed since listed, or being written by the app): still due.
const CHANGED: Step = Step::flow("borders.flow.changed");
/// Files the pipeline did not run (the pass stopped): still due.
const STOPPED: Step = Step::flow("borders.flow.stopped");
/// The rows the cursor examined for the pages it read (yielded or skipped by its probe): not a part of the balance, the
/// feed's own count, logged with the end.
const EXAMINED: Step = Step::flow("borders.flow.examined");

/// The parts of [`FED`] in the pass's balance.
const OUTCOMES: &[&str] = &[
    "borders.flow.found",
    "borders.flow.none",
    "borders.flow.undecodable",
    "borders.flow.unreadable",
    "borders.flow.changed",
    "borders.flow.stopped",
];

/// The pass's tallies, handles on its span (`borders.find`, a tally scope): shared by its feed, its workers and its flush.
struct Tallies {
    feed_page: TallyHandle,
    ledger_probe: TallyHandle,
    file: TallyHandle,
    store: TallyHandle,
    ledger: TallyHandle,
    fed: TallyHandle,
    found: TallyHandle,
    none: TallyHandle,
    undecodable: TallyHandle,
    unreadable: TallyHandle,
    changed: TallyHandle,
    stopped: TallyHandle,
    examined: TallyHandle,
}

impl Tallies {
    fn new(span: &tracing::Span) -> Tallies {
        let on = |class| pg_span::tally_handle(span, class);
        Tallies {
            feed_page: on(FEED_PAGE),
            ledger_probe: on(FEED_LEDGER_PROBE),
            file: on(FILE),
            store: on(WRITE_STORE),
            ledger: on(WRITE_LEDGER),
            fed: on(FED),
            found: on(FOUND),
            none: on(NONE),
            undecodable: on(UNDECODABLE),
            unreadable: on(UNREADABLE),
            changed: on(CHANGED),
            stopped: on(STOPPED),
            examined: on(EXAMINED),
        }
    }
}

/// What a batch's files came to, counted by the flush and added to the flows once the batch is in.
#[derive(Default)]
struct Outcomes {
    found: u64,
    none: u64,
    undecodable: u64,
    unreadable: u64,
    changed: u64,
    stopped: u64,
}

impl Outcomes {
    /// The batch's outcomes added to the pass's flows (its transaction committed).
    fn add_to(&self, tallies: &Tallies) {
        for (handle, n) in [
            (&tallies.found, self.found),
            (&tallies.none, self.none),
            (&tallies.undecodable, self.undecodable),
            (&tallies.unreadable, self.unreadable),
            (&tallies.changed, self.changed),
            (&tallies.stopped, self.stopped),
        ] {
            if n > 0 {
                handle.add(None, n);
            }
        }
    }
}

/// The label of a file's unit record (`borders.file.slow`): its size, its format by its first bytes, and the stored size
/// the decode found (when it got that far).
fn file_label(bytes: &[u8], dims: Option<(u32, u32)>) -> String {
    let format: &'static str = pg_model::format::Format::sniff(bytes).map_or("unknown", <&'static str>::from);
    match dims {
        Some((w, h)) => format!("{format} {w}x{h}, {} bytes", bytes.len()),
        None => format!("{format}, {} bytes", bytes.len()),
    }
}

/// A due file as the pass's feed gives it: the item, and whether the failure ledger held a borders failure for it when its
/// page was read. Only those files have a row for the flush to clear, so the others are not written to the ledger.
struct Due {
    item: WorkItem,
    failed: bool,
}

/// The borders' list (a `pg_catalog::Cursor`) as a pipeline's feed: each page's totals go to the pass's control (a known
/// total goes down by its skipped rows: D6; an unknown one goes up by the items it found), and the
/// items are given at most as many as the pipeline asks for. Each page is probed once for the ledger's rows of its files
/// (plan 4.2), so the pass never reads the whole ledger. Each page is a step of its own (`borders.feed.page`, then
/// `borders.feed.ledger_probe`), and the rows it examined and the files it gave are counted (`borders.flow.examined`,
/// `borders.flow.fed`).
struct BordersFeed<'a> {
    cursor: Cursor<WorkItem>,
    ctl: &'a Control,
    tallies: &'a Tallies,
}

impl Feed for BordersFeed<'_> {
    type Item = Due;

    fn next_page(&mut self, want: usize) -> std::result::Result<Option<Vec<Due>>, FeedError> {
        let tallies = self.tallies;
        // A pulse per page: the feed's loop is the pipeline's, one page at a time.
        pg_span::tick();
        let examined_before = self.cursor.examined();
        let mut page_step = tallies.feed_page.timer();
        let Some(page) = self.cursor.take(want.min(PAGE_ROWS)).map_err(|e| Failed::new(Class::Other, e))? else {
            return Ok(None);
        };
        let examined = self.cursor.examined().saturating_sub(examined_before);
        if examined > 0 {
            tallies.examined.add(None, examined);
        }
        page_step.items(count_u64(page.items.len()));
        drop(page_step);
        self.ctl.lower_total(page.skipped);
        self.ctl.raise_total(page.found);
        let ids: Vec<FileId> = page.items.iter().map(|item| item.id).collect();
        let held = {
            let _named = pg_span::in_statement("borders.feed.ledger_probe");
            let mut probe = tallies.ledger_probe.timer();
            probe.items(count_u64(ids.len()));
            self.cursor.failures_among(FilePass::Borders, &ids).map_err(|e| Failed::new(Class::Other, e))?
        };
        let due: Vec<Due> = page
            .items
            .into_iter()
            .map(|item| {
                let failed = held.contains(&item.id);
                Due { item, failed }
            })
            .collect();
        if !due.is_empty() {
            tallies.fed.add(None, count_u64(due.len()));
        }
        Ok(Some(due))
    }

    fn size_hint(&self) -> Option<usize> {
        self.cursor.size_hint()
    }

    fn volume(due: &Due) -> Option<u64> {
        Some(due.item.folder_volume)
    }
}

#[cfg(feature = "fault")]
pub mod fault;

/// What the borders pass couldn't do: the detector failed on a file, the catalog failed, the pipeline failed, or the
/// pass's own list didn't hold the item it was asked for.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The detector failed on a file's bytes (see `pg_analysis::Error`): the file doesn't decode, or the detector can't
    /// take it.
    #[error(transparent)]
    Analysis(#[from] pg_analysis::Error),
    /// The catalog failed (see `pg_catalog::Error`).
    #[error(transparent)]
    Catalog(#[from] pg_catalog::Error),
    /// The pass's pipeline failed (see `pg_jobs::failure::Failed`).
    #[error(transparent)]
    Pass(#[from] Failed),
    /// An item the pass's list doesn't hold.
    #[error("{0}")]
    Invalid(&'static str),
}

/// The result of the borders pass.
pub type Result<T> = std::result::Result<T, Error>;

impl From<Error> for Failed {
    /// A file the detector refused is a data failure: recorded, with no borders, so it isn't tried again every pass.
    /// Anything else of the pass is an ordinary failure.
    fn from(error: Error) -> Failed {
        match error {
            Error::Pass(failed) => failed,
            Error::Analysis(_) => Failed::new(Class::Data, error),
            Error::Catalog(_) | Error::Invalid(_) => Failed::new(Class::Other, error),
        }
    }
}

/// What a borders pass did over its files: the counts its report states.
#[derive(Clone, Copy, Debug)]
pub struct Stats {
    /// The files looked at, read or not.
    pub files: usize,
    /// Of those, the ones that couldn't be read or decoded.
    pub failed: usize,
    /// Of the failed ones, those that couldn't be read (a locked file, an offline drive): tried again by the next pass,
    /// and not recorded in the failure ledger.
    pub unreadable: usize,
    /// The files whose result went into the catalog: those read (borders or none), and those that don't decode
    /// (stored as none). A file that couldn't be read stores nothing and stays due.
    pub stored: usize,
    /// The files the full-size fallback decoded, as libjpeg-turbo refused their JPEG (the span's `jpeg_fallbacks`).
    pub jpeg_fallbacks: usize,
    /// Of the stored files, those whose borders were found (the rest are stored as none).
    pub found: usize,
    /// The files read (or found undecodable) whose store was refused: changed since they were listed, or being written by
    /// the app. They stay due.
    pub changed: usize,
    /// Every file due was looked at (the pass wasn't stopped).
    pub complete: bool,
}

impl Stats {
    /// The stats of a pass that looked at nothing yet; `complete` says whether there was nothing to look at.
    fn empty(complete: bool) -> Stats {
        Stats { files: 0, failed: 0, unreadable: 0, stored: 0, jpeg_fallbacks: 0, found: 0, changed: 0, complete }
    }
}

/// Unix seconds now.
use pg_platform::clock::unix_now;

/// The class a failed file is counted under in the pass's warn: what kind of failure it was.
fn failure_class(class: Class) -> &'static str {
    match class {
        Class::Panic => "panic",
        Class::Read => "read",
        Class::Data => "data",
        Class::Other => "other",
    }
}

/// Look for the borders that are due, committing in batches (stopping loses at most the batch). The files that don't
/// decode, or that the detector panics on, are recorded in the catalog's failure ledger (`pg_catalog::ledger`); the
/// ledger's files whose borders are found leave it. The ledger's rows are written in the transaction of the borders
/// they go with (`Tx::ledger_writer`): a batch stores both or neither, so a failure to write the ledger stores
/// nothing, leaves the batch's files due, and fails the pass.
pub fn find(
    catalog: &mut Catalog,
    mounts: &MountTable,
    opts: &Options,
    roots: &[RootId],
    ctl: &Control,
) -> Result<Stats> {
    find_while(catalog, mounts, opts, roots, &|| true, ctl)
}

/// [`find`], which ends after the batch in which `still_wanted` turns false: the files it had not looked at stay due.
/// `roots` limits the pass to the files in those roots (a file is in a root when a present link of it is in the root or
/// below it).
pub fn find_while(
    catalog: &mut Catalog,
    mounts: &MountTable,
    opts: &Options,
    roots: &[RootId],
    still_wanted: &(dyn Fn() -> bool + Sync),
    ctl: &Control,
) -> Result<Stats> {
    // The pass's work in the run's log: `borders.find`, inside the caller's `pass.borders` (one span per pass name). It
    // owns the pass's tallies: its steps, its flows, and the write transactions made inside it (`pg_catalog` credits the
    // nearest scope).
    let find = pg_span::pg_span!(
        tracing::Level::INFO,
        "borders.find",
        pass = "borders",
        tally_scope = true,
        jpeg_fallbacks = tracing::field::Empty
    );
    let _find = find.enter();
    let tallies = Tallies::new(&find);
    let setup = pg_span::tally_handle(&find, SETUP);
    let setup_step = setup.timer();
    // What the pass runs with, once per pass (C14).
    tracing::info!(
        batch = count_u64(pg_catalog::PASS_BATCH),
        page = count_u64(PAGE_ROWS),
        decode = "full",
        version = pg_model::versions::BORDERS_VERSION,
        min_side = count_u64(pg_model::detection::MIN_SIDE),
        params = ?pg_analysis::borders::Params::default(),
        file_outlier_ms = FILE_OUTLIER_MS,
        "borders.config"
    );
    // The list is a cursor: its total is the root sets' borders due in the roots, less this run's marks. Its span ends with
    // the open: the pages are read by the feed, in the pipeline.
    // Gated on the Upgrade's import and borders steps (D32): while they wait, nothing is looked for, and it is not complete.
    let pending_span = pg_span::pg_span!(tracing::Level::INFO, "pending.borders");
    let opened = pending_span.in_scope(|| pg_catalog::skip_while_upgrading(catalog.borders_cursor(roots)));
    drop(pending_span);
    let Some(cursor) = opened? else {
        tracing::debug!(pass = "borders", reason = "upgrade_pending", "pass.skipped");
        return Ok(Stats::empty(false));
    };
    let total = cursor.total();
    if cursor.total_known() {
        if total > 0 {
            tracing::info!(count = total, "pending.borders");
        } else {
            tracing::debug!(count = total, "pending.borders");
        }
        find.total(total);
        pg_span::live(&find).total(total);
    } else {
        tracing::debug!("pending.borders.unknown");
    }
    let stats = Stats::empty(true);
    // The volumes the pass reads: its progress is carried per volume (D13), the volumes of its roots.
    let carried_on = catalog.root_volumes(roots)?;
    if cursor.total_known() && total == 0 {
        tracing::debug!(pass = "borders", reason = "nothing_due", "pass.skipped");
        // Nothing is due: what the volumes settled before is done.
        ctl.phase_ends(&PassPhase::Borders, &carried_on, true);
        return Ok(stats);
    }
    drop(setup_step);
    // The phase ends when this is dropped, however the pass leaves. It resumes what the pass has settled on its volumes when
    // its total is known: an unknown total stays unknown (a carried count would make it a known one).
    let _phase = if cursor.total_known() {
        ctl.begin_resumed(PassPhase::Borders, total, &carried_on)
    } else {
        ctl.begin(PassPhase::Borders, total)
    };
    let completion = Options { order: Order::Completion, ..opts.clone() };
    let feed = BordersFeed { cursor, ctl, tallies: &tallies };
    // The pass's failed files by class, for its one warn per class at the end; a batch's count joins it once the batch
    // is in, as its stats do.
    let mut failed_by_class: BTreeMap<&'static str, usize> = BTreeMap::new();
    let flush = |catalog: &mut Catalog,
                 batch: &mut Kept<Due, FileBorders, Error>,
                 stats: &mut Stats,
                 by_class: &mut BTreeMap<&'static str, usize>|
     -> Result<()> {
        let tx = catalog.tx()?;
        let mut done = *stats;
        let mut outcomes = Outcomes::default();
        let mut batch_classes: BTreeMap<&'static str, usize> = BTreeMap::new();
        // The files this batch settles (stored, or marked for this run), each with its volume and whether it failed: what a
        // resumed pass carries, counted once the transaction is in.
        let mut settled_files: Vec<(u64, bool)> = Vec::with_capacity(batch.len());
        let changed = {
            let mut store_step = tallies.store.timer();
            let mut writer = tx.borders_writer()?;
            let (mut failures, mut found_known) = (Vec::new(), Vec::new());
            for (due, settled) in batch.drain(..) {
                // A pulse per file of the batch: each is a store or a ledger row.
                pg_span::tick();
                let Due { item, failed: in_ledger } = due;
                // A stopped item was not run: it has no result, and is not counted (its cursor keeps its place).
                let result = match settled {
                    Settled::Ran(result) => result,
                    Settled::Stopped => {
                        outcomes.stopped += 1;
                        continue;
                    }
                };
                done.files += 1;
                let result = match result {
                    Ok(b) => Ok(b),
                    Err(ItemError::File(failed)) => Err(failed),
                    // The pass's own error, met on an item: the batch stores nothing, and the pass ends with it.
                    Err(ItemError::Pass(e)) => return Err(e),
                };
                let (size, found) = match result {
                    Ok(b) => {
                        done.jpeg_fallbacks += usize::from(b.jpeg_fallback);
                        if in_ledger {
                            found_known.push(item.id);
                        }
                        tracing::trace!(
                            file = item.id.get(),
                            outcome = if b.borders.is_some() { "found" } else { "none" },
                            jpeg_fallback = b.jpeg_fallback,
                            "borders.file"
                        );
                        // The decode's own size: the header's, corrected to it (`store_borders`).
                        (Some((b.width, b.height)), b.borders)
                    }
                    // Couldn't be read (a locked file, an offline drive): nothing is stored, so the file stays due and
                    // the next pass tries it again. Storing "no borders" here would hide it until BORDERS_VERSION
                    // changed. A panic in the read is the detector's own (below).
                    // Marked unreadable for this run, in the borders' own mark (D15): the list skips it until the next run (D11).
                    Err(e) if e.is_read() => {
                        if writer.store_unreadable(&item)? {
                            done.failed += 1;
                            done.unreadable += 1;
                            settled_files.push((item.folder_volume, true));
                            outcomes.unreadable += 1;
                            *batch_classes.entry(failure_class(e.class())).or_default() += 1;
                            tracing::trace!(file = item.id.get(), outcome = "unreadable", "borders.file");
                        } else {
                            // Changed since it was listed: nothing is marked, and it stays due (as below).
                            done.changed += 1;
                            outcomes.changed += 1;
                            tracing::trace!(file = item.id.get(), outcome = "changed", "borders.file");
                        }
                        continue;
                    }
                    // It doesn't decode, or the detector panicked on it: no borders, for the file as it is, so a file
                    // that panics isn't tried again every round; the ledger records it.
                    Err(e) => {
                        done.failed += 1;
                        *batch_classes.entry(failure_class(e.class())).or_default() += 1;
                        tracing::trace!(file = item.id.get(), outcome = "failed", "borders.file");
                        failures.push(Failure {
                            file_id: item.id,
                            mtime: item.mtime,
                            size: item.size,
                            turns: item.turns,
                            error: e.text().to_string(),
                            retry: false,
                        });
                        (None, None)
                    }
                };
                // Undecodable: the ledger row for it is in `failures` (size is `None` only on that path).
                let undecodable = size.is_none();
                if writer.store_borders(&item, size, found.as_ref())? {
                    done.stored += 1;
                    settled_files.push((item.folder_volume, undecodable));
                    if undecodable {
                        outcomes.undecodable += 1;
                    } else if found.is_some() {
                        done.found += 1;
                        outcomes.found += 1;
                    } else {
                        outcomes.none += 1;
                    }
                } else {
                    // Changed since it was listed, or being written by the app: nothing is stored, and it stays due.
                    done.changed += 1;
                    outcomes.changed += 1;
                    tracing::trace!(file = item.id.get(), outcome = "changed", "borders.file");
                }
            }
            drop(writer);
            store_step.items(outcomes.found + outcomes.none + outcomes.undecodable);
            drop(store_step);
            // In the batch's transaction: the failures it found, and the files of the ledger it found borders for (a
            // file that failed again is never among those, so the failure path never clears its own row).
            let mut ledger_step = tallies.ledger.timer();
            ledger_step.items(count_u64(failures.len() + found_known.len()));
            let mut ledger = tx.ledger_writer();
            let recorded = ledger.record(FilePass::Borders, &failures, unix_now())?;
            let cleared = ledger.clear(FilePass::Borders, &found_known)?;
            recorded || cleared
        };
        tx.commit()?;
        // Counted once the batch is in: a batch that failed stored nothing.
        for (volume, failed) in settled_files {
            ctl.carry(&PassPhase::Borders, volume, failed);
        }
        let stored = done.stored.saturating_sub(stats.stored);
        *stats = done;
        outcomes.add_to(&tallies);
        pg_span::live(&find).items(count_u64(stored));
        for (class, count) in batch_classes {
            *by_class.entry(class).or_default() += count;
        }
        if changed {
            ctl.ledger_changed();
        }
        Ok(())
    };
    // The flush gets the batch in flight on every end, a stop included: `batched_feed` hands over its last batch unless
    // the writer has stopped (a `still_wanted` false, or a failed write), so `complete` is the only thing an end decides.
    let (state, result) = pipeline::batched_feed(
        pipeline::FeedPass { feed, opts: &completion, ctl },
        |due: &Due, wide| {
            pg_platform::names::set_full(wide, due.item.full(mounts).as_deref());
            Read::File
        },
        || Analyzer::new().map_err(Error::Analysis),
        |analyzer, due: &Due, bytes| {
            // The file is a unit of its own: a slow one is reported with its steps, labelled by what it is (its format,
            // its size, and the stored size once the decode found it).
            let dims: Cell<Option<(u32, u32)>> = Cell::new(None);
            let label = || file_label(bytes, dims.get());
            let _unit = tallies.file.unit(Unit::File(due.item.id.get().cast_unsigned()), &label);
            #[cfg(feature = "fault")]
            fault::in_detector(due.item.id);
            // A file the detector refuses is the file's failure (`Data`, recorded): section 10, D4.
            let found = analyzer
                .borders(bytes, due.item.turns)
                .map_err(|e| ItemError::File(Failed::new(Class::Data, Error::Analysis(e))))?;
            dims.set(Some((found.width, found.height)));
            Ok(found)
        },
        Batch { size: pg_catalog::PASS_BATCH, every: None },
        None,
        pipeline::Sink::new((catalog, stats, &mut failed_by_class), |(catalog, stats, by_class), batch| {
            flush(catalog, batch, stats, by_class).map(|()| still_wanted())
        }),
    );
    let finish = pg_span::tally_handle(&find, FINISH);
    let _finish = finish.timer();
    let ended = match result {
        Ok(ended) => ended,
        Err(halt) => return Err(halt.into_pass()),
    };
    // Every due file ended as one of the outcomes counted, or was skipped by its cursor; a stopped pass is not complete.
    let complete = matches!(ended, pipeline::Ended::Exhausted);
    ctl.phase_ends(&PassPhase::Borders, &carried_on, complete);
    if let pipeline::Ended::FeedFailed(failed) = ended {
        return Err(Halt::<Error>::Pipeline(failed).into_pass());
    }
    let (_, mut stats, _) = state;
    stats.complete = complete;
    // A pass that ran its list to the end accounts for every file its feed gave: each one is an outcome of the flush. A
    // stopped one may leave files in flight that no flush saw, so its flows are not held to a balance.
    if complete {
        pg_span::balance(&find, FED.name, OUTCOMES);
    }
    let examined = tallies.examined.totals().map_or(0, |t| t.items);
    let fed = tallies.fed.totals().map_or(0, |t| t.items);
    let undecodable = stats.failed.saturating_sub(stats.unreadable);
    tracing::info!(
        files = count_u64(stats.files),
        stored = count_u64(stats.stored),
        found = count_u64(stats.found),
        none = count_u64(stats.stored.saturating_sub(stats.found)),
        failed = count_u64(stats.failed),
        unreadable = count_u64(stats.unreadable),
        undecodable = count_u64(undecodable),
        changed = count_u64(stats.changed),
        jpeg_fallbacks = count_u64(stats.jpeg_fallbacks),
        examined,
        fed,
        complete,
        "borders.finished"
    );
    find.items(count_u64(stats.stored));
    find.failed(count_u64(stats.failed));
    pg_span::set_field(&find, "jpeg_fallbacks", count_u64(stats.jpeg_fallbacks));
    for (class, count) in &failed_by_class {
        tracing::warn!(class = *class, count = count_u64(*count), "borders.failed");
    }
    Ok(stats)
}
