//! Borders (`pg_analysis::borders`): the pass after the import that looks for them in the files it analyzed, and in
//! every file after a new detector (`analysis.borders_due`), each decoded at full size. The tools that report on
//! borders, or take review marks into the catalog, were the command line's, which is gone; the borders' eval tools went with it.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use pg_analysis::analyze::{Analyzer, FileBorders};
use pg_catalog::Catalog;
use pg_catalog::ledger::Failure;
use pg_jobs::control::Control;
use pg_jobs::failure::{Class, Failed};
use pg_jobs::pipeline::{self, Batch, Done, Halt, ItemError, Options, Read};
use pg_model::ids::FileId;
use pg_model::notice::FilePass;
use pg_model::progress::PassPhase;
use pg_span::Counts;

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
pub fn find(catalog: &mut Catalog, opts: &Options, volumes: &pg_catalog::VolumeSet, ctl: &Control) -> Result<Stats> {
    find_while(catalog, opts, volumes, &|| true, ctl)
}

/// [`find`], which ends after the batch in which `still_wanted` turns false: the files it had not looked at stay due.
/// `volumes` limits the pass to those volumes' files.
pub fn find_while(
    catalog: &mut Catalog,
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
    let work = pending_span.in_scope(|| catalog.pending_borders(volumes))?;
    let items = &work.items;
    let stats = Stats { files: 0, failed: 0, unreadable: 0, stored: 0, jpeg_fallbacks: 0, complete: true };
    if items.is_empty() {
        return Ok(stats);
    }
    let known: BTreeSet<FileId> = catalog.recorded_failures(FilePass::Borders)?;
    // The phase ends when this is dropped, however the pass leaves.
    let _phase = ctl.begin(PassPhase::Borders, u64::try_from(items.len()).unwrap_or(u64::MAX));
    // The pass's failed files by class, for its one warn per class at the end; a batch's count joins it once the batch
    // is in, as its stats do.
    let mut failed_by_class: BTreeMap<&'static str, usize> = BTreeMap::new();
    let flush = |catalog: &mut Catalog,
                 batch: &mut Vec<Done<'_, pg_catalog::WorkItem, FileBorders, Error>>,
                 stats: &mut Stats,
                 by_class: &mut BTreeMap<&'static str, usize>|
     -> Result<()> {
        let tx = catalog.tx()?;
        let mut done = *stats;
        let mut batch_classes: BTreeMap<&'static str, usize> = BTreeMap::new();
        let changed = {
            let mut writer = tx.borders_writer()?;
            let (mut failures, mut found_known) = (Vec::new(), Vec::new());
            for (item, result) in batch.drain(..) {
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
                        if known.contains(&item.id) {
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
                if writer.store_borders(item, size, found.as_ref())? {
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
    let (state, result) = pipeline::batched(
        pipeline::Pass { items, opts, ctl },
        |item, wide| {
            let [folder, name] = work.parts(item.path);
            pg_platform::names::set_file(wide, folder, name);
            Read::File
        },
        || Analyzer::new().map_err(Error::Analysis),
        |analyzer, item, bytes| {
            #[cfg(feature = "fault")]
            fault::in_detector(item.id);
            // A file the detector refuses is the file's failure (`Data`, recorded): section 10, D4.
            analyzer
                .borders(bytes, item.turns)
                .map_err(|e| ItemError::File(Failed::new(Class::Data, Error::Analysis(e))))
        },
        Batch { size: pg_catalog::PASS_BATCH, every: None },
        (catalog, stats, &mut failed_by_class),
        |(catalog, stats, by_class), batch| flush(catalog, batch, stats, by_class).map(|()| still_wanted()),
    );
    result.map_err(Halt::into_pass)?;
    let (_, mut stats, _) = state;
    stats.complete = stats.files == items.len();
    pass.items(u64::try_from(stats.stored).unwrap_or(u64::MAX));
    pass.record("jpeg_fallbacks", pg_model::num::count_u64(stats.jpeg_fallbacks));
    for (class, count) in &failed_by_class {
        tracing::warn!(class = *class, count = pg_model::num::count_u64(*count), "borders.failed");
    }
    Ok(stats)
}
