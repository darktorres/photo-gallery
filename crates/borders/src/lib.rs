//! Borders (`pg_analysis::borders`): the pass after the import that looks for them in the files it analyzed, and in
//! every file after a new detector (`files.borders_due`), each decoded at full size. The tools that report on
//! borders, or take review marks into the catalog, were the command line's, which is gone; the borders' eval tools went with it.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use pg_analysis::analyze::{Analyzer, FileBorders};
use pg_catalog::Catalog;
use pg_catalog::ledger::Failure;
use pg_catalog::{Cursor, PAGE_ROWS, WorkItem};
use pg_jobs::control::Control;
use pg_jobs::failure::{Class, Failed};
use pg_jobs::pipeline::{self, Batch, Feed, FeedError, Halt, ItemError, Kept, Options, Order, Read, Settled};
use pg_model::ids::FileId;
use pg_model::notice::FilePass;
use pg_model::progress::PassPhase;
use pg_platform::mounts::MountTable;
use pg_span::Counts;

/// A due file as the pass's feed gives it: the item, and whether the failure ledger held a borders failure for it when its
/// page was read. Only those files have a row for the flush to clear, so the others are not written to the ledger.
struct Due {
    item: WorkItem,
    failed: bool,
}

/// The borders' list (a `pg_catalog::Cursor`) as a pipeline's feed: each page's totals go to the pass's control (a known
/// total goes down by its skipped rows: D6; an unknown one goes up by the items it found), and the
/// items are given at most as many as the pipeline asks for. Each page is probed once for the ledger's rows of its files
/// (plan 4.2), so the pass never reads the whole ledger.
struct BordersFeed<'a> {
    cursor: Cursor<WorkItem>,
    ctl: &'a Control,
}

impl Feed for BordersFeed<'_> {
    type Item = Due;

    fn next_page(&mut self, want: usize) -> std::result::Result<Option<Vec<Due>>, FeedError> {
        let Some(page) = self.cursor.take(want.min(PAGE_ROWS)).map_err(|e| Failed::new(Class::Other, e))? else {
            return Ok(None);
        };
        self.ctl.lower_total(page.skipped);
        self.ctl.raise_total(page.found);
        let ids: Vec<FileId> = page.items.iter().map(|item| item.id).collect();
        let held = self.cursor.failures_among(FilePass::Borders, &ids).map_err(|e| Failed::new(Class::Other, e))?;
        let due: Vec<Due> = page
            .items
            .into_iter()
            .map(|item| {
                let failed = held.contains(&item.id);
                Due { item, failed }
            })
            .collect();
        Ok(Some(due))
    }

    fn size_hint(&self) -> Option<usize> {
        self.cursor.size_hint()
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
    /// Every file due was looked at (the pass wasn't stopped).
    pub complete: bool,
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
    volumes: &pg_catalog::VolumeSet,
    ctl: &Control,
) -> Result<Stats> {
    find_while(catalog, mounts, opts, volumes, &|| true, ctl)
}

/// [`find`], which ends after the batch in which `still_wanted` turns false: the files it had not looked at stay due.
/// `volumes` limits the pass to those volumes' files.
pub fn find_while(
    catalog: &mut Catalog,
    mounts: &MountTable,
    opts: &Options,
    volumes: &pg_catalog::VolumeSet,
    still_wanted: &(dyn Fn() -> bool + Sync),
    ctl: &Control,
) -> Result<Stats> {
    // The pass's span in the run's log. It owns the tallies of the write transactions made inside it (`pg_catalog`
    // credits the nearest scope).
    let pass = pg_span::pg_span!(
        tracing::Level::INFO,
        "pass.borders",
        pass = "borders",
        tally_scope = true,
        jpeg_fallbacks = tracing::field::Empty
    );
    let _pass = pass.enter();
    let pending_span = pg_span::pg_span!(tracing::Level::INFO, "pending.borders");
    // The list is a cursor: its total is the counts' borders due when every volume is listed (else unknown, and the items
    // it finds make it).
    // Gated on the Upgrade's import and borders steps (D32): while they wait, nothing is looked for, and it is not complete.
    let Some(cursor) = pending_span.in_scope(|| pg_catalog::skip_while_upgrading(catalog.borders_cursor(volumes)))?
    else {
        return Ok(Stats { files: 0, failed: 0, unreadable: 0, stored: 0, jpeg_fallbacks: 0, complete: false });
    };
    let total = cursor.total();
    let stats = Stats { files: 0, failed: 0, unreadable: 0, stored: 0, jpeg_fallbacks: 0, complete: true };
    if cursor.total_known() && total == 0 {
        return Ok(stats);
    }
    // The phase ends when this is dropped, however the pass leaves.
    let _phase = ctl.begin(PassPhase::Borders, total);
    let completion = Options { order: Order::Completion, ..opts.clone() };
    let feed = BordersFeed { cursor, ctl };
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
        let mut batch_classes: BTreeMap<&'static str, usize> = BTreeMap::new();
        let changed = {
            let mut writer = tx.borders_writer()?;
            let (mut failures, mut found_known) = (Vec::new(), Vec::new());
            for (due, settled) in batch.drain(..) {
                let Due { item, failed: in_ledger } = due;
                // A stopped item was not run: it has no result, and is not counted (its cursor keeps its place).
                let result = match settled {
                    Settled::Ran(result) => result,
                    Settled::Stopped => continue,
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
                    Err(e) if e.is_read() => {
                        done.failed += 1;
                        done.unreadable += 1;
                        *batch_classes.entry(failure_class(e.class())).or_default() += 1;
                        tracing::trace!(file = item.id.get(), outcome = "unreadable", "borders.file");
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
                if writer.store_borders(&item, size, found.as_ref())? {
                    done.stored += 1;
                }
            }
            drop(writer);
            // In the batch's transaction: the failures it found, and the files of the ledger it found borders for (a
            // file that failed again is never among those, so the failure path never clears its own row).
            let mut ledger = tx.ledger_writer();
            let recorded = ledger.record(FilePass::Borders, &failures, unix_now())?;
            let cleared = ledger.clear(FilePass::Borders, &found_known)?;
            recorded || cleared
        };
        tx.commit()?;
        // Counted once the batch is in: a batch that failed stored nothing.
        *stats = done;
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
            #[cfg(feature = "fault")]
            fault::in_detector(due.item.id);
            // A file the detector refuses is the file's failure (`Data`, recorded): section 10, D4.
            analyzer
                .borders(bytes, due.item.turns)
                .map_err(|e| ItemError::File(Failed::new(Class::Data, Error::Analysis(e))))
        },
        Batch { size: pg_catalog::PASS_BATCH, every: None },
        None,
        pipeline::Sink::new((catalog, stats, &mut failed_by_class), |(catalog, stats, by_class), batch| {
            flush(catalog, batch, stats, by_class).map(|()| still_wanted())
        }),
    );
    let ended = match result {
        Ok(ended) => ended,
        Err(halt) => return Err(halt.into_pass()),
    };
    // Every due file ended as one of the outcomes counted, or was skipped by its cursor; a stopped pass is not complete.
    let complete = matches!(ended, pipeline::Ended::Exhausted);
    if let pipeline::Ended::FeedFailed(failed) = ended {
        return Err(Halt::<Error>::Pipeline(failed).into_pass());
    }
    let (_, mut stats, _) = state;
    stats.complete = complete;
    pass.items(u64::try_from(stats.stored).unwrap_or(u64::MAX));
    pass.record("jpeg_fallbacks", pg_model::num::count_u64(stats.jpeg_fallbacks));
    for (class, count) in &failed_by_class {
        tracing::warn!(class = *class, count = pg_model::num::count_u64(*count), "borders.failed");
    }
    Ok(stats)
}
