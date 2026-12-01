//! The walk (3.1): the loop over a root's folders, and each folder's decisions. The write-lock and lease rules are the crate's
//! (the crate docs); this module is what they are applied to.
//!
//! ## Listing a folder
//!
//! A folder is listed in one of two ways.
//!
//! - **Inline** (a folder of at most [`INLINE_ENTRIES`] rows and entries). Its rows are read before its listing, as
//!   SCAN_OPTIMIZATION Phase F does (`ScanLease::folder_rows_upto`), and its listing is kept in a Vec. The walk decides
//!   each entry in listing order against those rows: the rows are the folder's state from before the listing.
//! - **Streamed** (more rows than that, or more entries). The folder is listed twice. The first listing (`gather`, the
//!   *validate* pass) keeps no entry: its state is O(1), an overflow flag and the no-ID flag, and its I/O result is the
//!   folder's unreadable result, as today. The second, the *relist*, streams each entry through the per-entry decision in
//!   listing order (`Walker::relist`), with an identity probe per entry (`ScanLease::probe`) in place of the folder's rows.
//!
//! ## Why the per-entry probe keeps Phase F's guarantee
//!
//! Phase F reads the rows before the listing so that a write-back committed during the listing is seen as a change, and
//! the batch then writes nothing over it (`ScanWriter::record_file`, `ScannedFile::prior`). The relist keeps that guarantee
//! with a different read: the relist's mark (the change number, `meta.seq`) is read before its listing begins, and each
//! entry is probed by identity at a later instant. A row changed after the mark has a `changed` past the mark, so the probe
//! gives it no prior (the batch only marks it seen); a row not changed since has the prior the listing was taken against.
//! `ScanLease::probe` has the full argument, which is the one `prior_states` already relies on. A hard link's other name,
//! a file moved in from another folder, and a file new to the catalog are the same cases `prior_states` covers.
//!
//! The cases that keep the inline path: a folder whose rows and entries are both at most `INLINE_ENTRIES`. Those keep
//! their rows read before the listing, as before, so their behaviour is unchanged. The relist is used for the others only.
//!
//! ## Failures, stops and pauses
//!
//! A relist that fails after it has recorded some entries keeps those rows (deviation 3.1(a)): the batch takes the entries
//! already streamed, the folder is recorded as unreadable, and the frames the relist pushed are dropped (`truncate_to`), so
//! there is no descent below it. A stop inside a relist leaves part of the folder recorded (3.1(b)): the batch is written at
//! the checkpoint, and the walk ends without marking anything missing. Out of space is typed (3.1(c)): see `ScanError`.
//!
//! ## Order
//!
//! Subfolders are visited last to first, as the walk always has (the plan's R3: an in-order walk would change row ids).
//! A child's key is its parent's key and then `u64::MAX - index`, where `index` is its place in the listing, so the
//! smallest key is the last entry and the pool's order is the stack's order (`order.rs` gives the names' keys).

use std::collections::BTreeMap;
use std::io;
use std::ops::ControlFlow;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use pg_catalog::pair::{Coverage, Pairing};
use pg_catalog::{FolderRowReader, FolderRows, Probe, Recorded, Relist, ScanLease, ScannedFile, Skip, SkipReason};
use pg_jobs::control::{Checkpoint, Control};
use pg_jobs::failure::{FAILURES_KEPT, keep_failure};
use pg_jobs::panics;
use pg_model::ids::FileIdentity;
use pg_model::ledger::FolderFailure;
use pg_model::media::Ext;
use pg_model::name::Name;
use pg_model::progress::PassPhase;
use pg_model::refusal::RefusedReason;
use pg_model::rules::{Path as RulePath, PathRules};
use pg_platform::dir::Entry;
use pg_platform::names::{name_from_native, units_of};
use pg_platform::priority::{self, Priority};
use pg_span::{Class, Counts, TallyHandle};

use crate::frames::Frames;
use crate::{
    DirEntry, Error, LOCK_WAIT_WARN, LOCK_WAITS_WARNED, LONG_WAIT, Listing, Pacing, RefusedMount, Result, SEEN_ROWS,
    ScanStats, SeenCount, Start, WARNED_FOLDERS, millis, open_folder, other_device, skipped_name,
};

/// The most entries (and rows) a folder is kept with inline (`Pacing::inline_entries`): a folder with more is listed twice
/// and streamed. Production uses this; the tests lower it, to stream a few entries.
pub(crate) const INLINE_ENTRIES: usize = 16_384;

/// The workers that list folders ahead of the walk, on a catalog that is a file (`walk_paced`).
pub(crate) const WORKERS: usize = 4;

/// The look-ahead window: the most folders the workers may have offered at once (the pool holds at most this many jobs).
pub(crate) const AHEAD: usize = 50_000;

/// The frames held in RAM before they spill to the scratch disk.
pub(crate) const FRAMES_RAM: usize = 16_384;

/// Entries between the checkpoints inside a listing: a stop or a pause is seen within this many entries.
const CHECK_EVERY: u64 = 1_024;

/// Relisted files' marks are written to the catalog's set once this many are held.
const MARK_EVERY: usize = 1_024;

/// How often the walk, waiting for a worker's listing, looks at its progress.
const POLL: Duration = Duration::from_millis(100);

/// A folder's key in the walk: its place (see the module docs).
pub(crate) type Key = Vec<u64>;

/// A folder to list: its place in the walk, its path, its device and volume as the walk has them, and the folders it is
/// under (with itself last), as `(volume, file ID)`, which a folder met again is looked for in (a cycle).
#[derive(Clone)]
pub(crate) struct Job {
    /// The folder's key (see the module docs).
    pub(crate) key: Key,
    /// The folder's path.
    pub(crate) path: RulePath,
    /// The folder's device as its listing numbers it (`None` where there is one volume per folder).
    pub(crate) device: Option<u64>,
    /// The folder's volume.
    pub(crate) volume: u64,
    /// The folders above it, with itself last, as `(volume, file ID)`.
    pub(crate) chain: Vec<(u64, u64)>,
}

/// A folder the walk has yet to consume: its job, its listing when it is already open (the root's), and whether a worker
/// may list it (it was not on another device, whose mount is checked first).
pub(crate) struct Frame<D> {
    /// The folder's job.
    pub(crate) job: Job,
    /// The folder's open listing: the root's, which the walk lists without opening it again.
    pub(crate) dir: Option<D>,
    /// Whether a worker may list the folder.
    pub(crate) pooled: bool,
}

/// A media file a listing gave, with the catalog's row for its identity as it was then (`prior`).
struct ListedFile {
    identity: FileIdentity,
    name: Name,
    ext: Ext,
    size: u64,
    mtime: i64,
    created: Option<i64>,
    prior: Option<pg_catalog::Prior>,
}

/// A listed folder's changed files, in the batch.
struct ListedFolder {
    path: RulePath,
    files: Vec<ListedFile>,
}

/// What the walk listed and hasn't written yet: written together, in one write transaction ([`write_batch`]).
#[derive(Default)]
struct Batch {
    folders: Vec<ListedFolder>,
    /// Reparse files: their rows are only marked seen.
    reparse: Vec<FileIdentity>,
    /// The folders the walk couldn't take, for the folder ledger: why, and the error.
    failed: Vec<(RulePath, FolderFailure, String)>,
    /// The entries the batch holds (files and reparse files).
    entries: usize,
}

impl Batch {
    fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.reparse.is_empty() && self.failed.is_empty()
    }
}

/// A folder's listing kept inline: its rows read before the listing, and its entries in listing order.
pub(crate) struct Listed {
    rows: FolderRows,
    entries: Vec<DirEntry>,
}

/// What listing a folder gave.
pub(crate) enum Outcome {
    /// The folder's rows and entries, both within the inline bound.
    Inline(Listed),
    /// The folder is too big to keep: it was listed to check it, and the walk relists it.
    Streamed,
    /// The folder can't be opened or listed: it is unreadable, and the walk records it.
    Unreadable(io::Error),
    /// The catalog couldn't be read for the folder: the walk fails.
    Failed(Error),
    /// The listing panicked: the walk raises the panic again, with its payload.
    Panicked(Box<dyn std::any::Any + Send>),
    /// The walk was stopped inside the listing.
    Stopped,
}

impl Outcome {
    /// How much of the bound on the listing ahead a delivered outcome holds: its entries.
    fn weight(&self) -> usize {
        match self {
            Outcome::Inline(listed) => listed.entries.len() + 1,
            _ => 1,
        }
    }
}

/// What one listing pass found: the entries (within the inline bound), that the folder is too big, or that it was stopped.
pub(crate) enum Gathered {
    Entries(Vec<DirEntry>),
    Overflow,
    Stopped,
}

/// What the walk keeps of a listed entry.
enum Kept {
    /// A folder (other than a dot folder) or a media file.
    Entry(DirEntry),
    /// Neither: a dot folder, or a file the library doesn't hold.
    Ignored,
    /// An entry with no file ID (other than a dot folder): the folder can't be read.
    NoId,
}

/// What the walk keeps of a listed entry (see [`Kept`]).
fn kept(e: Entry<'_>) -> Kept {
    let name = name_from_native(e.name);
    // An entry with no file ID has no identity to keep its rows by. The folder is then unreadable, so its entries are not
    // recorded and its rows are not marked missing.
    if e.file_id == 0 && !name.is_dot() {
        return Kept::NoId;
    }
    let ext = if e.folder { None } else { Ext::of_name_bytes(name.as_bytes()) };
    let keep = (e.folder && !name.is_dot()) || ext.is_some();
    if !keep {
        return Kept::Ignored;
    }
    Kept::Entry(DirEntry {
        name,
        ext,
        file_id: e.file_id,
        size: e.size,
        mtime: e.mtime,
        reparse: e.reparse,
        device: e.device,
        created: e.created,
    })
}

/// Lists a folder's entries, keeping them up to [`INLINE_ENTRIES`]: past that the folder is only checked (an overflow),
/// which keeps O(1) state (the no-ID flag and the count of the entries the walk would keep). `beat` runs before each entry
/// (the lease's renewal and the progress); it breaks the listing when the walk is stopped.
pub(crate) fn gather<L: Listing>(
    lister: &mut L,
    dir: &L::Dir,
    inline: usize,
    beat: &mut dyn FnMut() -> ControlFlow<()>,
) -> io::Result<Gathered> {
    let mut entries: Vec<DirEntry> = Vec::new();
    let mut overflow = false;
    let mut no_id = false;
    let flow = lister.each(dir, |e| {
        if beat().is_break() {
            return ControlFlow::Break(());
        }
        match kept(e) {
            Kept::NoId => no_id = true,
            Kept::Ignored => {}
            Kept::Entry(entry) => {
                if !overflow {
                    if entries.len() < inline {
                        entries.push(entry);
                    } else {
                        overflow = true;
                        entries = Vec::new();
                    }
                }
            }
        }
        ControlFlow::Continue(())
    })?;
    if flow.is_break() {
        return Ok(Gathered::Stopped);
    }
    if no_id {
        return Err(io::Error::other("an entry has no file ID, so the folder's identities can't be read"));
    }
    Ok(if overflow { Gathered::Overflow } else { Gathered::Entries(entries) })
}

/// Lists folder `job`, opened already as `dir` or opened here: its rows, read before the listing when they are within
/// the inline bound (`rows`), and its entries. What the walk consumes.
fn unit<L: Listing>(
    lister: &mut L,
    rules: PathRules,
    job: &Job,
    dir: Option<L::Dir>,
    inline: usize,
    rows: &dyn Fn(&RulePath) -> Result<Option<FolderRows>>,
    beat: &mut dyn FnMut() -> ControlFlow<()>,
) -> Outcome {
    let dir = match dir {
        Some(dir) => dir,
        None => match open_folder(lister, rules, &job.path) {
            Ok(dir) => dir,
            Err(e) => return Outcome::Unreadable(e),
        },
    };
    let rows = match rows(&job.path) {
        Ok(rows) => rows,
        Err(e) => return Outcome::Failed(e),
    };
    match gather(lister, &dir, inline, beat) {
        Ok(Gathered::Entries(entries)) => match rows {
            Some(rows) => Outcome::Inline(Listed { rows, entries }),
            None => Outcome::Streamed,
        },
        Ok(Gathered::Overflow) => Outcome::Streamed,
        Ok(Gathered::Stopped) => Outcome::Stopped,
        Err(e) => Outcome::Unreadable(e),
    }
}

/// The workers' pool: the folders the walk offers for listing ahead, and what they have listed. Only the pool's own state is
/// under its lock: no catalog read or write is made under it.
pub(crate) struct Pool {
    state: Mutex<PoolState>,
    /// Signalled when a folder is offered, a listing is delivered, the walk resumes, or the pool stops.
    changed: Condvar,
}

#[derive(Default)]
struct PoolState {
    /// The offered folders no worker has taken, in walk order.
    pending: BTreeMap<Key, Job>,
    /// The folders a worker is listing, with its progress (the entries it has listed).
    taken: BTreeMap<Key, Arc<AtomicU64>>,
    /// The listings delivered and not yet consumed by the walk.
    results: BTreeMap<Key, Outcome>,
    /// The weight of `results`.
    held: usize,
    stopped: bool,
}

impl Pool {
    pub(crate) fn new() -> Pool {
        Pool { state: Mutex::new(PoolState::default()), changed: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, PoolState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Folders the workers may take, offered by the walk.
    pub(crate) fn add(&self, jobs: Vec<Job>) {
        if jobs.is_empty() {
            return;
        }
        let mut st = self.lock();
        for job in jobs {
            st.pending.insert(job.key.clone(), job);
        }
        drop(st);
        self.changed.notify_all();
    }

    /// Withdraws the offers of `keys` that no worker has taken: the walk lists those folders itself. A folder a worker is
    /// listing, or has listed, keeps its listing: the walk takes it when it comes to the folder.
    pub(crate) fn withdraw(&self, keys: &[Key]) {
        let mut st = self.lock();
        for key in keys {
            st.pending.remove(key);
        }
    }

    /// Drops every trace of folders the walk will never take (its frames a failed relist pushed): their offers, their
    /// listings held, and any listing a worker is making (which `deliver` then drops).
    pub(crate) fn discard(&self, keys: &[Key]) {
        let mut st = self.lock();
        for key in keys {
            st.pending.remove(key);
            st.taken.remove(key);
            if let Some(outcome) = st.results.remove(key) {
                st.held = st.held.saturating_sub(outcome.weight());
            }
        }
        drop(st);
        self.changed.notify_all();
    }

    fn pending_len(&self) -> usize {
        self.lock().pending.len()
    }

    /// The next folder for a worker: the first in walk order that no worker has taken, once the walk isn't paused and
    /// the listings held are under [`AHEAD`]. Waits for that. `None` once the pool or the walk has stopped.
    fn claim(&self, ctl: &Control) -> Option<(Job, Arc<AtomicU64>)> {
        let mut st = self.lock();
        loop {
            if st.stopped || ctl.stop_requested() {
                return None;
            }
            if !ctl.is_paused()
                && st.held < AHEAD
                && let Some((key, job)) = st.pending.pop_first()
            {
                let progress = Arc::new(AtomicU64::new(0));
                st.taken.insert(key, Arc::clone(&progress));
                return Some((job, progress));
            }
            let idle = pg_span::idle();
            st = self.changed.wait(st).unwrap_or_else(PoisonError::into_inner);
            drop(idle);
        }
    }

    /// A worker's listing of `key`, for the walk. Dropped once the pool stopped, or when the folder was discarded while it
    /// was listed (`discard` takes its `taken` mark).
    fn deliver(&self, key: &Key, outcome: Outcome) {
        let mut st = self.lock();
        let still_wanted = st.taken.remove(key).is_some();
        if st.stopped || !still_wanted {
            return;
        }
        st.held += outcome.weight();
        st.results.insert(key.clone(), outcome);
        drop(st);
        self.changed.notify_all();
    }

    /// Wakes the workers: the walk resumed, so they may take folders again.
    fn kick(&self) {
        self.changed.notify_all();
    }

    fn stop(&self) {
        self.lock().stopped = true;
        self.changed.notify_all();
    }

    /// The keys of the offers no worker has taken (the tests' reading).
    #[cfg(test)]
    pub(crate) fn offered_keys(&self) -> Vec<Key> {
        self.lock().pending.keys().cloned().collect()
    }
}

/// Stops the pool however the walk leaves (its end, an error, a panic): no worker takes another folder.
struct PoolStop<'a>(&'a Pool);

impl Drop for PoolStop<'_> {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// What the walk gets from the pool for a folder it comes to.
enum Taken {
    Listed(Outcome),
    /// No worker has taken the folder (not offered, or not yet): the walk lists it itself.
    Inline,
    /// The walk was stopped while it waited.
    Stopped,
}

/// The walk's wait for a worker's listing (see [`take`]): recorded at debug when it lasted over [`LONG_WAIT`], with the
/// folder and how far the worker had got. Recorded on every exit from the wait.
struct ListingWait<'a> {
    rules: PathRules,
    folder: &'a RulePath,
    since: Instant,
    worker_progress: u64,
}

impl Drop for ListingWait<'_> {
    fn drop(&mut self) {
        let waited = self.since.elapsed();
        if waited >= LONG_WAIT {
            tracing::debug!(
                folder = %self.rules.display(self.folder),
                waited_ms = millis(waited),
                worker_progress = self.worker_progress,
                "the walk waited a long time for a worker's listing"
            );
        }
    }
}

/// The listing of folder `key` as a worker makes it, waited for; or `Inline`, when no worker has taken it. While the walk
/// waits, the lease is renewed each `renew_every` in which the listing moved, so a listing that hangs lets the lease
/// expire, as the walk's own listing would (`list_here`).
fn take(
    pool: &Pool,
    key: &Key,
    path: &RulePath,
    ctl: &Control,
    lease: &ScanLease<'_>,
    renewal: &mut Renewal,
    tallies: &WalkTallies,
) -> Result<Taken> {
    // Declared before the pool's lock, so it is recorded after the lock is given up.
    let mut waited = ListingWait { rules: lease.rules(), folder: path, since: Instant::now(), worker_progress: 0 };
    let mut st = pool.lock();
    let mut renewed_at: Option<u64> = None;
    let mut checked = Instant::now();
    loop {
        if let Some(outcome) = st.results.remove(key) {
            st.held -= outcome.weight();
            return Ok(Taken::Listed(outcome));
        }
        if st.pending.remove(key).is_some() {
            return Ok(Taken::Inline);
        }
        // Neither offered nor being listed: the walk never offered it (it lies below the window), so it lists it itself.
        let Some(progress) = st.taken.get(key).map(|p| p.load(Ordering::Relaxed)) else {
            return Ok(Taken::Inline);
        };
        waited.worker_progress = progress;
        if ctl.stop_requested() {
            return Ok(Taken::Stopped);
        }
        if checked.elapsed() >= renewal.every {
            if renewed_at != Some(progress) {
                drop(st);
                renew(lease, tallies)?;
                renewal.renewed();
                st = pool.lock();
                renewed_at = Some(progress);
            }
            checked = Instant::now();
        }
        let idle = pg_span::idle();
        st = pool.changed.wait_timeout(st, POLL).unwrap_or_else(PoisonError::into_inner).0;
        drop(idle);
    }
}

/// The walk lists folder `job` itself: its rows (within the inline bound) read before the listing, and its entries. The
/// lease is renewed as the entries come, and a stop breaks the listing (`Outcome::Stopped`); a lease that can't be renewed
/// is the error.
#[expect(clippy::too_many_arguments, reason = "the walk's state: each part is its own argument")]
fn list_here<L: Listing>(
    lease: &ScanLease<'_>,
    renewal: &mut Renewal,
    lister: &mut L,
    rules: PathRules,
    job: &Job,
    dir: Option<L::Dir>,
    inline: usize,
    ctl: &Control,
    tallies: &WalkTallies,
) -> Result<Outcome> {
    let mut lost: Option<Error> = None;
    let mut seen: u64 = 0;
    let outcome = {
        let mut beat = || -> ControlFlow<()> {
            pg_span::tick();
            seen = seen.saturating_add(1);
            if renewal.due() {
                if let Err(e) = renew(lease, tallies) {
                    lost = Some(e);
                    return ControlFlow::Break(());
                }
                renewal.renewed();
            }
            if seen % CHECK_EVERY != 0 {
                return ControlFlow::Continue(());
            }
            // The checkpoint, every CHECK_EVERY entries: a stop ends the listing, and a pause is waited out with the lease
            // renewed, holding no lock.
            loop {
                match ctl.checkpoint_within(renewal.every) {
                    Checkpoint::Go => return ControlFlow::Continue(()),
                    Checkpoint::Stop => return ControlFlow::Break(()),
                    Checkpoint::Paused => {
                        if let Err(e) = renew(lease, tallies) {
                            lost = Some(e);
                            return ControlFlow::Break(());
                        }
                        renewal.renewed();
                    }
                }
            }
        };
        let rows = |folder: &RulePath| -> Result<Option<FolderRows>> {
            let _step = tallies.folder_rows.timer();
            Ok(lease.folder_rows_upto(folder, inline)?)
        };
        unit(lister, rules, job, dir, inline, &rows, &mut beat)
    };
    if let Some(e) = lost {
        return Err(e);
    }
    Ok(outcome)
}

/// A worker thread's loop: it lists the folders the pool gives it, each with its rows read first, until the pool stops. A
/// listing that panics is delivered as such, for the walk to raise. A worker that can't open the catalog's file takes no
/// folders: the walk lists them itself.
fn worker<L: Listing>(
    lister: &mut L,
    pool: &Pool,
    ctl: &Control,
    file: &str,
    rules: PathRules,
    index: u64,
    inline: usize,
) {
    priority::set_current_thread(Priority::BelowNormal);
    let reader = match FolderRowReader::open(file, rules) {
        Ok(reader) => reader,
        Err(e) => {
            tracing::warn!(
                class = "reader_open",
                worker = index,
                error = %e,
                "a scan worker can't open the catalog to read: the walk lists its folders itself"
            );
            return;
        }
    };
    tracing::debug!(worker = index, "scan worker started");
    let mut listed = 0u64;
    while let Some((job, progress)) = pool.claim(ctl) {
        listed = listed.saturating_add(1);
        let key = job.key.clone();
        let rows = |folder: &RulePath| -> Result<Option<FolderRows>> {
            reader.folder_rows_upto(folder, inline).map_err(Error::from)
        };
        let mut beat = || -> ControlFlow<()> {
            pg_span::tick();
            progress.fetch_add(1, Ordering::Relaxed);
            ControlFlow::Continue(())
        };
        let run = panics::catch(AssertUnwindSafe(|| unit(lister, rules, &job, None, inline, &rows, &mut beat)));
        let outcome = match run {
            Ok(outcome) => outcome,
            Err(payload) => Outcome::Panicked(payload),
        };
        pool.deliver(&key, outcome);
    }
    tracing::debug!(worker = index, folders = listed, "scan worker ended");
}

/// Starts worker `index` (named `scan-worker-N`) on the walk's scope, with its own lister. A worker that can't start is
/// warned; the walk then lists its folders itself.
#[expect(clippy::too_many_arguments, reason = "the walk's state: each part is its own argument")]
fn spawn_worker<'scope, 'env, L: Listing + 'scope>(
    scope: &'scope std::thread::Scope<'scope, 'env>,
    pool: &'env Pool,
    ctl: &'env Control,
    file: &'env str,
    rules: PathRules,
    mut lister: L,
    index: u64,
    inline: usize,
) {
    // The worker adopts the span that spawned it, so its listings move the walk's pass (and it is not seen as stalled).
    let span = tracing::Span::current();
    let started = std::thread::Builder::new().name(format!("scan-worker-{index}")).spawn_scoped(scope, move || {
        pg_span::adopt(&span);
        worker(&mut lister, pool, ctl, file, rules, index, inline)
    });
    if let Err(e) = started {
        tracing::warn!(class = "spawn_failed", worker = index, error = %e, "a scan worker can't start: the walk lists its folders itself");
    }
}

/// When the walk's lease was last renewed, and how long it may go without one (`Pacing::renew_every`).
struct Renewal {
    at: Instant,
    every: Duration,
}

impl Renewal {
    fn new(every: Duration) -> Renewal {
        Renewal { at: Instant::now(), every }
    }

    /// The lease has gone `every` without a renewal.
    fn due(&self) -> bool {
        self.at.elapsed() >= self.every
    }

    /// The lease was just renewed (a batch's write renews it too).
    fn renewed(&mut self) {
        self.at = Instant::now();
    }
}

/// Renew the walk's lease. A lease that is gone ends the walk: its folder was removed from the library, which took it
/// (`pg_catalog::Error::RootRemoved`, [`ScanError::Removed`]), or it expired while the walk was held up, and another
/// walk may have begun (`pg_catalog::Error::LeaseLost`): the walk can no longer tell that it is alone.
fn renew(lease: &ScanLease<'_>, tallies: &WalkTallies) -> Result<()> {
    let _step = tallies.renew.timer();
    Ok(lease.renew()?)
}

/// Write the batch in one write transaction, committed at once, and empty it: the folder ledger's rows, the reparse
/// files seen, the folders and their files (each written only while its row is as the listing read it). The writer's
/// making renews the lease. Nothing is written for an empty batch. A failure (a full disk included) drops the transaction,
/// which rolls the batch back.
fn write_batch(
    lease: &mut ScanLease<'_>,
    root: &RulePath,
    batch: &mut Batch,
    stats: &mut ScanStats,
    ctl: &Control,
    tallies: &WalkTallies,
) -> Result<()> {
    if batch.is_empty() {
        return Ok(());
    }
    let mut timer = tallies.write_batch.timer();
    timer.items(u64::try_from(batch.entries).unwrap_or(u64::MAX));
    let (entries, folders) = (batch.entries, batch.folders.len());
    let changed_before = stats.changed;
    let scan_id = lease.id();
    // Renewed just before the batch's transaction: a walk whose lease was taken (it expired while the walk was held up)
    // writes nothing beside the other walk's writes.
    renew(&*lease, tallies)?;
    let began = Instant::now();
    let tx = lease.tx()?;
    let waited = began.elapsed();
    if waited >= LOCK_WAIT_WARN {
        let waits = tallies.lock_waits.get().saturating_add(1);
        tallies.lock_waits.set(waits);
        if waits <= LOCK_WAITS_WARNED {
            tracing::warn!(
                waited_ms = millis(waited),
                entries = u64::try_from(entries).unwrap_or(u64::MAX),
                "a batch waited for the catalog's write lock"
            );
        }
    }
    let mut ledger = false;
    {
        let mut writer = tx.scan_writer(scan_id, root)?;
        for (path, failure, error) in &batch.failed {
            ledger |= writer.folder_failed(path, *failure, error)?;
        }
        for identity in &batch.reparse {
            writer.seen_identity(*identity)?;
        }
        for listed in &batch.folders {
            let folder = writer.folder(&listed.path)?;
            for f in &listed.files {
                let file = ScannedFile {
                    identity: f.identity,
                    name: &f.name,
                    ext: f.ext,
                    size: f.size,
                    mtime: f.mtime,
                    created: f.created,
                    prior: f.prior,
                };
                match writer.record_file(&folder, &file)? {
                    Recorded::Same => {}
                    Recorded::Changed => stats.changed += 1,
                    Recorded::Foreign => stats.duplicates += 1,
                }
            }
        }
    }
    tx.commit()?;
    tracing::debug!(
        entries = u64::try_from(entries).unwrap_or(u64::MAX),
        folders = u64::try_from(folders).unwrap_or(u64::MAX),
        changed = stats.changed.saturating_sub(changed_before),
        waited_ms = millis(waited),
        took_ms = millis(began.elapsed()),
        "scan batch written"
    );
    *batch = Batch::default();
    if ledger {
        ctl.ledger_changed();
    }
    Ok(())
}

/// A folder the walk couldn't open or list: counted, kept for the report, skipped (its files aren't judged), and
/// recorded in the folder ledger with the next batch.
fn unreadable(
    stats: &mut ScanStats,
    skipped: &mut Vec<Skip>,
    batch: &mut Batch,
    rules: PathRules,
    path: RulePath,
    error: &io::Error,
) {
    let error = format!("{error:#}");
    keep_failure(&mut stats.failures, path.clone(), error.clone());
    stats.errors += 1;
    if stats.errors <= WARNED_FOLDERS {
        tracing::warn!(
            class = "unreadable",
            folder = %rules.display(&path),
            error = %error,
            "a folder can't be read: its files are skipped and its rows are kept"
        );
    }
    batch.failed.push((path.clone(), FolderFailure::Unreadable, error));
    skipped.push(Skip { path, reason: SkipReason::Unreadable });
}

/// The walk's tallies, one per step: the time the walk's thread spent in each (thread time), created with the `scan.walk`
/// span and passed by reference to the steps that count. Each is timed always: they are per folder or per batch.
const WRITE_BATCH: Class = Class { name: "scan.write_batch", timed: true, rollup: false };
const CHECKPOINT: Class = Class { name: "scan.checkpoint", timed: true, rollup: false };
const WAIT_LISTING: Class = Class { name: "scan.wait_listing", timed: true, rollup: false };
const LIST_HERE: Class = Class { name: "scan.list_here", timed: true, rollup: false };
const CONSUME: Class = Class { name: "scan.consume", timed: true, rollup: false };
const UNCHANGED: Class = Class { name: "scan.unchanged", timed: true, rollup: false };
const MARK_SEEN: Class = Class { name: "scan.mark_seen", timed: true, rollup: false };
const PRIOR_STATES: Class = Class { name: "scan.prior_states", timed: true, rollup: false };
const SPAWN: Class = Class { name: "scan.spawn", timed: true, rollup: false };
// Nested in those: the volume probe is per foreign-device entry (counted always, timed under `pg_span::timing`), the
// folder's rows are inside `LIST_HERE` and `CONSUME`, and the renewals are inside any of them. They are reported beside
// the steps, not summed with them.
const VOLUME_PROBE: Class = Class { name: "scan.volume_probe", timed: false, rollup: false };
const FOLDER_ROWS: Class = Class { name: "scan.folder_rows", timed: true, rollup: false };
const RENEW: Class = Class { name: "scan.renew", timed: true, rollup: false };

/// The walk's tallies, owned by its `scan.walk` span (its scope): one handle for each class above.
pub(crate) struct WalkTallies {
    /// The batches whose write lock wait was over [`LOCK_WAIT_WARN`] so far (the first are warned).
    lock_waits: std::cell::Cell<u64>,
    write_batch: TallyHandle,
    checkpoint: TallyHandle,
    wait_listing: TallyHandle,
    list_here: TallyHandle,
    consume: TallyHandle,
    unchanged: TallyHandle,
    mark_seen: TallyHandle,
    prior_states: TallyHandle,
    spawn: TallyHandle,
    volume_probe: TallyHandle,
    folder_rows: TallyHandle,
    renew: TallyHandle,
}

impl WalkTallies {
    /// The tallies of `walk`, a span declared with `tally_scope = true`.
    pub(crate) fn new(walk: &tracing::Span) -> WalkTallies {
        let handle = |class| pg_span::tally_handle(walk, class);
        WalkTallies {
            lock_waits: std::cell::Cell::new(0),
            write_batch: handle(WRITE_BATCH),
            checkpoint: handle(CHECKPOINT),
            wait_listing: handle(WAIT_LISTING),
            list_here: handle(LIST_HERE),
            consume: handle(CONSUME),
            unchanged: handle(UNCHANGED),
            mark_seen: handle(MARK_SEEN),
            prior_states: handle(PRIOR_STATES),
            spawn: handle(SPAWN),
            volume_probe: handle(VOLUME_PROBE),
            folder_rows: handle(FOLDER_ROWS),
            renew: handle(RENEW),
        }
    }

    /// The steps that sum to the walk's time. The walk's `unaccounted_ms` is its wall time less these.
    fn steps(&self) -> [&TallyHandle; 9] {
        [
            &self.checkpoint,
            &self.wait_listing,
            &self.list_here,
            &self.consume,
            &self.unchanged,
            &self.mark_seen,
            &self.prior_states,
            &self.spawn,
            &self.write_batch,
        ]
    }
}

/// How a streamed folder's relist ended, as far as the loop goes.
enum Relisted {
    /// The folder is relisted (or failed, and is recorded as such): the walk goes on.
    Done,
    /// The walk was stopped inside the relist.
    Stopped,
}

/// Why a relist's listing stopped before its end (the closure of [`Walker::relist`] records it).
enum Halt {
    /// The walk was stopped at a checkpoint.
    Stopped,
    /// An entry with no file ID: the folder can't be read.
    NoId,
    /// An entry on another device, which needs the lister: it is handled outside the listing, and the listing begins again
    /// after it (`index`, the entry's place in the listing).
    Deferred(u64, DirEntry),
    /// The catalog or the spill failed: the walk fails.
    Failed(Error),
}

/// The walk's state across its folders: the catalog's lease, the frames, what it has listed and not yet written, and the
/// tallies. The loop itself is [`walk_leased`].
pub(crate) struct Walker<'a, 'c, L: Listing> {
    lease: &'a mut ScanLease<'c>,
    root: &'a RulePath,
    ctl: &'a Control,
    pool: &'a Pool,
    tallies: &'a WalkTallies,
    pacing: Pacing,
    frames: Frames<L::Dir>,
    stats: ScanStats,
    skipped: Vec<Skip>,
    /// The verdict on each device a folder under the root is on, by its identity: one check per mount, not per folder.
    mounts: BTreeMap<u64, std::result::Result<(), RefusedReason>>,
    /// The identities this walk has claimed, counted for the gauge `scan.seen_rows`.
    seen_count: SeenCount,
    batch: Batch,
    renewal: Renewal,
    /// The changed files of the streamed folder being relisted, not yet in the batch.
    relisted: Vec<ListedFile>,
    /// The rows of the relisted folder that are unchanged, not yet marked seen in the catalog's set.
    unchanged_rows: Vec<(i64, bool)>,
}

impl<'a, 'c, L: Listing> Walker<'a, 'c, L> {
    fn new(
        lease: &'a mut ScanLease<'c>,
        root: &'a RulePath,
        ctl: &'a Control,
        pool: &'a Pool,
        tallies: &'a WalkTallies,
        pacing: Pacing,
        catalog: Option<&str>,
    ) -> Walker<'a, 'c, L> {
        Walker {
            lease,
            root,
            ctl,
            pool,
            tallies,
            pacing,
            frames: Frames::new(pacing.frames_ram, AHEAD, catalog),
            stats: ScanStats::default(),
            skipped: Vec::new(),
            mounts: BTreeMap::new(),
            seen_count: SeenCount::new(&SEEN_ROWS),
            batch: Batch::default(),
            renewal: Renewal::new(pacing.renew_every),
            relisted: Vec::new(),
            unchanged_rows: Vec::new(),
        }
    }

    /// The walk's checkpoint before each folder, with nothing of the catalog held across a wait: a pause or a stop first
    /// writes the batch built so far, and a pause renews the lease while it lasts (so does a walk held up anywhere, every
    /// `renew_every`, [`RENEW_EVERY`] in production). A resumed walk wakes the workers, which wait on a pause too. False for
    /// a stop.
    fn checkpoint(&mut self) -> Result<bool> {
        if self.renewal.due() {
            renew(&*self.lease, self.tallies)?;
            self.renewal.renewed();
        }
        if self.ctl.is_paused() || self.ctl.stop_requested() {
            self.write_batch()?;
            self.renewal.renewed();
        }
        loop {
            match self.ctl.checkpoint_within(self.renewal.every) {
                Checkpoint::Go => {
                    self.pool.kick();
                    return Ok(true);
                }
                Checkpoint::Stop => {
                    tracing::info!(
                        folder = %self.lease.rules().display(self.root),
                        folders = self.stats.folders,
                        files = self.stats.files,
                        "scan stopped at a folder boundary: nothing is marked missing"
                    );
                    return Ok(false);
                }
                Checkpoint::Paused => {
                    tracing::debug!(
                        folder = %self.lease.rules().display(self.root),
                        "scan still paused: its batch is written and its lease renewed"
                    );
                    // A pause set after the look above: what is built is written now, not held over the pause.
                    self.write_batch()?;
                    renew(&*self.lease, self.tallies)?;
                    self.renewal.renewed();
                }
            }
        }
    }

    /// Writes the batch (see [`write_batch`]).
    fn write_batch(&mut self) -> Result<()> {
        write_batch(&mut *self.lease, self.root, &mut self.batch, &mut self.stats, self.ctl, self.tallies)
    }

    /// After a folder: a full batch is written at the folder's end, and the progress is shown.
    fn after_folder(&mut self) -> Result<()> {
        if self.batch.entries >= self.pacing.batch {
            self.write_batch()?;
            self.renewal.renewed();
        }
        self.ctl.set_done(self.stats.files);
        Ok(())
    }

    /// A folder the walk could not read, recorded (see [`unreadable`]).
    fn unreadable_folder(&mut self, path: RulePath, error: &io::Error) {
        let rules = self.lease.rules();
        unreadable(&mut self.stats, &mut self.skipped, &mut self.batch, rules, path, error);
    }

    /// Decides one kept entry of folder `job`, at place `at` of its listing. A folder is pushed as a frame (a child, or
    /// recorded as skipped: a reparse folder, a folder whose name is skipped, a cycle, or a refused mount). A reparse file
    /// is marked seen by its identity. A media file is returned, for the caller to claim and decide: the inline path
    /// claims them together, the relist one at a time. `lister` is given for an entry on another device, whose volume and
    /// mount the walk asks of the platform; the relist passes none for those (it defers them, see [`Walker::relist`]).
    fn entry(&mut self, mut lister: Option<&mut L>, job: &Job, e: DirEntry, at: u64) -> Result<Option<ListedFile>> {
        let rules = self.lease.rules();
        let other = other_device(&e, job.device);
        // The identity of an entry on another device is the walk's to find, here, in walk order: the same probes and the
        // same claims a walk with no workers makes.
        let volume = if other {
            match (lister.as_deref_mut(), e.device) {
                (Some(lister), Some(device)) => {
                    let probe = units_of(&rules.join(&job.path.child(&e.name)));
                    let _probe = self.tallies.volume_probe.timer();
                    lister.volume_of_device(device, &probe)
                }
                _ => return Err(Error::invalid("an entry on another device was met without the lister that finds it")),
            }
        } else {
            job.volume
        };
        if e.reparse {
            self.stats.skipped_reparse += 1;
            match e.ext {
                // A reparse folder is not descended into (it may lead anywhere, and its listing may be a download).
                None => {
                    let child = job.path.child(&e.name);
                    tracing::trace!(folder = %rules.display(&child), reason = "reparse", "scan skips a folder");
                    self.skipped.push(Skip { path: child, reason: SkipReason::Reparse });
                }
                // A reparse file keeps its row if it has one: its listing gives no content, so none is queued.
                Some(_) => {
                    self.batch.reparse.push(FileIdentity::new(volume, e.file_id));
                    self.batch.entries += 1;
                }
            }
            return Ok(None);
        }
        let Some(ext) = e.ext else {
            let child = job.path.child(&e.name);
            if skipped_name(rules, e.name.as_bytes()) {
                tracing::trace!(folder = %rules.display(&child), reason = "name", "scan skips a folder");
                return Ok(None);
            }
            if job.chain.contains(&(volume, e.file_id)) {
                self.stats.loops += 1;
                tracing::trace!(folder = %rules.display(&child), reason = "loop", "scan skips a folder on its path");
                return Ok(None);
            }
            if other {
                let verdict = match self.mounts.get(&volume) {
                    Some(verdict) => verdict.clone(),
                    None => {
                        let Some(lister) = lister.as_deref_mut() else {
                            return Err(Error::invalid(
                                "a mount on another device was met without the lister that checks it",
                            ));
                        };
                        let verdict = lister.check_mount(&units_of(&rules.join(&child)));
                        self.mounts.insert(volume, verdict.clone());
                        verdict
                    }
                };
                if let Err(reason) = verdict {
                    self.stats.refused_mounts += 1;
                    if self.stats.refused_mount_list.len() < FAILURES_KEPT {
                        self.stats
                            .refused_mount_list
                            .push(RefusedMount { mount: child.clone(), reason: reason.clone() });
                    }
                    if self.stats.refused_mounts <= WARNED_FOLDERS {
                        tracing::warn!(
                            class = "refused_mount",
                            folder = %rules.display(&child),
                            reason = %reason,
                            "a folder under the library is on a file system that is refused: not walked"
                        );
                    }
                    self.batch.failed.push((child.clone(), FolderFailure::MountRefused, reason.to_string()));
                    self.skipped.push(Skip { path: child, reason: SkipReason::RefusedMount });
                    return Ok(None);
                }
            }
            let next = child_job(job, &e, at, volume);
            // A folder on the folder's device may be listed by a worker: the walk offers it as it pushes it.
            self.frames.push(self.pool, Frame { job: next, dir: None, pooled: !other })?;
            return Ok(None);
        };
        self.stats.files += 1;
        Ok(Some(ListedFile {
            identity: FileIdentity::new(volume, e.file_id),
            name: e.name,
            ext,
            size: e.size,
            mtime: e.mtime,
            created: e.created,
            prior: None,
        }))
    }

    /// Consumes an inline listing of `job` (its rows read before it, and its entries in listing order).
    fn consume(&mut self, lister: &mut L, job: &Job, listed: Listed) -> Result<()> {
        let Listed { rows, entries } = listed;
        self.stats.folders += 1;
        let mut consume = self.tallies.consume.timer();
        consume.items(u64::try_from(entries.len()).unwrap_or(u64::MAX));
        let mut candidates = Vec::with_capacity(entries.len());
        for (at, e) in entries.into_iter().enumerate() {
            pg_span::tick();
            let at = u64::try_from(at).unwrap_or(u64::MAX);
            if let Some(file) = self.entry(Some(&mut *lister), job, e, at)? {
                candidates.push(file);
            }
        }
        drop(consume);
        self.settle_inline(&job.path, &rows, candidates)
    }

    /// Decides an inline folder's media files against its rows, read before its listing: they are claimed together (the
    /// first path to a file wins, in listing order), an unchanged row is marked seen, and the rest go to the batch with
    /// the prior their row had when the folder's rows were read.
    fn settle_inline(&mut self, path: &RulePath, rows: &FolderRows, candidates: Vec<ListedFile>) -> Result<()> {
        let ids: Vec<FileIdentity> = candidates.iter().map(|f| f.identity).collect();
        let claimed = self.lease.claim_identities(&ids)?;
        let mut unchanged = Vec::new();
        let mut changed: Vec<ListedFile> = Vec::with_capacity(candidates.len());
        let mut compare = self.tallies.unchanged.timer();
        compare.items(u64::try_from(candidates.len()).unwrap_or(u64::MAX));
        for (f, claimed) in candidates.into_iter().zip(claimed) {
            if !claimed {
                self.stats.duplicates += 1;
                continue;
            }
            self.seen_count.added();
            let scanned = ScannedFile {
                identity: f.identity,
                name: &f.name,
                ext: f.ext,
                size: f.size,
                mtime: f.mtime,
                created: f.created,
                prior: None,
            };
            match rows.unchanged(&scanned) {
                Some(row) => unchanged.push(row),
                None => changed.push(f),
            }
        }
        drop(compare);
        {
            let mut mark = self.tallies.mark_seen.timer();
            mark.items(u64::try_from(unchanged.len()).unwrap_or(u64::MAX));
            self.lease.mark_seen(&unchanged)?;
        }
        if !changed.is_empty() {
            // The rows the batch compares with: the folder's, read before the listing, and the others' by identity, read
            // now but none changed since the listing began (`Catalog::prior_states`). The batch, written later, changes
            // only those still so, so a write-back from the folder's listing on is kept.
            let identities: Vec<FileIdentity> = changed.iter().map(|f| f.identity).collect();
            let priors = {
                let mut prior = self.tallies.prior_states.timer();
                prior.items(u64::try_from(identities.len()).unwrap_or(u64::MAX));
                self.lease.prior_states(rows, &identities)?
            };
            if priors.len() != changed.len() {
                return Err(Error::invalid(format!(
                    "the catalog gave {} rows for {} files",
                    priors.len(),
                    changed.len()
                )));
            }
            for (file, prior) in changed.iter_mut().zip(priors) {
                file.prior = prior;
            }
            self.batch.entries += changed.len();
            self.batch.folders.push(ListedFolder { path: path.clone(), files: changed });
        }
        Ok(())
    }

    /// Decides one media file of a relisted folder: claimed on its own, probed against its row as the relist's mark
    /// allows (`ScanLease::probe`), and either marked seen or queued for the batch.
    fn settle_one(&mut self, relist: &Relist, mut file: ListedFile) -> Result<()> {
        if !self.lease.claim_identity(file.identity)? {
            self.stats.duplicates += 1;
            return Ok(());
        }
        self.seen_count.added();
        let decided = {
            let scanned = ScannedFile {
                identity: file.identity,
                name: &file.name,
                ext: file.ext,
                size: file.size,
                mtime: file.mtime,
                created: file.created,
                prior: None,
            };
            self.lease.probe(relist, &scanned)?
        };
        match decided {
            Probe::Unchanged { id, unpaired } => {
                self.unchanged_rows.push((id, unpaired));
                if self.unchanged_rows.len() >= MARK_EVERY {
                    self.flush_unchanged()?;
                }
            }
            Probe::Changed { prior } => {
                file.prior = prior;
                self.batch.entries += 1;
                self.relisted.push(file);
            }
        }
        Ok(())
    }

    /// Between two groups of a relist's entries: its changed files go to the batch, and the batch is written if it is
    /// full; a stop or a pause is seen (`checkpoint`). False for a stop.
    fn in_listing(&mut self, job: &Job) -> Result<bool> {
        self.flush_relisted(&job.path);
        let go = self.checkpoint()?;
        if go && self.batch.entries >= self.pacing.batch {
            self.write_batch()?;
            self.renewal.renewed();
        }
        Ok(go)
    }

    /// Hands the relisted changed files to the batch, as one folder's files.
    fn flush_relisted(&mut self, path: &RulePath) {
        if self.relisted.is_empty() {
            return;
        }
        let files = std::mem::take(&mut self.relisted);
        self.batch.folders.push(ListedFolder { path: path.clone(), files });
    }

    /// Marks the relisted folder's unchanged rows seen, in the catalog's set.
    fn flush_unchanged(&mut self) -> Result<()> {
        if self.unchanged_rows.is_empty() {
            return Ok(());
        }
        let rows = std::mem::take(&mut self.unchanged_rows);
        let mut mark = self.tallies.mark_seen.timer();
        mark.items(u64::try_from(rows.len()).unwrap_or(u64::MAX));
        self.lease.mark_seen(&rows)?;
        Ok(())
    }

    /// Relists the streamed folder `job`: its mark is read, then its entries are streamed through [`Walker::entry`] and
    /// [`Walker::settle_one`] in listing order. An entry on another device is handled with the lister, and the listing
    /// begins again after it (the listing is the same on the second pass, so the entries before it are skipped).
    ///
    /// A failure after some entries were recorded keeps those rows (the batch takes them), records the folder as
    /// unreadable, and drops the frames the relist pushed (`truncate_to`): nothing below it is walked.
    fn relist(&mut self, lister: &mut L, job: &Job) -> Result<Relisted> {
        let rules = self.lease.rules();
        let relist = self.lease.relist(&job.path)?;
        let mark = self.frames.count();
        self.stats.folders += 1;
        let mut skip: u64 = 0;
        loop {
            let dir = match open_folder(lister, rules, &job.path) {
                Ok(dir) => dir,
                Err(e) => return self.relist_failed(job, mark, e),
            };
            let mut index: u64 = 0;
            let mut halt: Option<Halt> = None;
            let flow = {
                let mut visit = |e: Entry<'_>| -> ControlFlow<()> {
                    let at = index;
                    index = index.saturating_add(1);
                    if at < skip {
                        return ControlFlow::Continue(());
                    }
                    if (at + 1) % CHECK_EVERY == 0 {
                        match self.in_listing(job) {
                            Ok(true) => {}
                            Ok(false) => {
                                halt = Some(Halt::Stopped);
                                return ControlFlow::Break(());
                            }
                            Err(e) => {
                                halt = Some(Halt::Failed(e));
                                return ControlFlow::Break(());
                            }
                        }
                    }
                    match kept(e) {
                        Kept::NoId => {
                            halt = Some(Halt::NoId);
                            ControlFlow::Break(())
                        }
                        Kept::Ignored => ControlFlow::Continue(()),
                        Kept::Entry(d) => {
                            if other_device(&d, job.device) {
                                halt = Some(Halt::Deferred(at, d));
                                return ControlFlow::Break(());
                            }
                            match self.entry(None, job, d, at) {
                                Ok(Some(file)) => match self.settle_one(&relist, file) {
                                    Ok(()) => ControlFlow::Continue(()),
                                    Err(e) => {
                                        halt = Some(Halt::Failed(e));
                                        ControlFlow::Break(())
                                    }
                                },
                                Ok(None) => ControlFlow::Continue(()),
                                Err(e) => {
                                    halt = Some(Halt::Failed(e));
                                    ControlFlow::Break(())
                                }
                            }
                        }
                    }
                };
                lister.each(&dir, &mut visit)
            };
            match (flow, halt.take()) {
                (Err(e), _) => return self.relist_failed(job, mark, e),
                (Ok(_), Some(Halt::Failed(e))) => return Err(e),
                (Ok(_), Some(Halt::Stopped)) => {
                    self.flush_relisted(&job.path);
                    self.flush_unchanged()?;
                    return Ok(Relisted::Stopped);
                }
                (Ok(_), Some(Halt::NoId)) => {
                    let e = io::Error::other("an entry has no file ID, so the folder's identities can't be read");
                    return self.relist_failed(job, mark, e);
                }
                (Ok(_), Some(Halt::Deferred(at, d))) => {
                    if let Some(file) = self.entry(Some(&mut *lister), job, d, at)? {
                        self.settle_one(&relist, file)?;
                    }
                    skip = at.saturating_add(1);
                }
                (Ok(_), None) => {
                    self.flush_relisted(&job.path);
                    self.flush_unchanged()?;
                    return Ok(Relisted::Done);
                }
            }
        }
    }

    /// A relist that failed (its listing, or its folder): the rows it recorded stay, the frames it pushed are dropped, and
    /// the folder is recorded as unreadable.
    fn relist_failed(&mut self, job: &Job, mark: u64, error: io::Error) -> Result<Relisted> {
        self.flush_relisted(&job.path);
        self.flush_unchanged()?;
        self.frames.truncate_to(self.pool, mark)?;
        self.unreadable_folder(job.path.clone(), &error);
        Ok(Relisted::Done)
    }

    /// Ends the walk's writes: the look-ahead is stopped, the marks and the batch are written, and the walk's counts are
    /// logged. The walk's stats and skip list are returned.
    fn finish(mut self) -> Result<(ScanStats, Vec<Skip>)> {
        // The workers take no more folders: what they still list is dropped when it's delivered.
        self.pool.stop();
        self.flush_unchanged()?;
        // What is built is written, however the walk ended (a stop commits what it has).
        self.write_batch()?;
        if self.stats.errors > WARNED_FOLDERS {
            tracing::warn!(
                class = "unreadable",
                count = self.stats.errors,
                logged = WARNED_FOLDERS,
                "the rest of this scan's unreadable folders are counted, not logged"
            );
        }
        if self.stats.refused_mounts > WARNED_FOLDERS {
            tracing::warn!(
                class = "refused_mount",
                count = self.stats.refused_mounts,
                logged = WARNED_FOLDERS,
                "the rest of this scan's refused mounts are counted, not logged"
            );
        }
        Ok((self.stats, self.skipped))
    }
}

/// The job of child `e` (entry `at` of its folder) of folder `job`, on `volume`: its key (the parent's, then its place,
/// `u64::MAX - at`, so the last entry sorts first), its path, its device and its chain.
fn child_job(job: &Job, e: &DirEntry, at: u64, volume: u64) -> Job {
    let mut key = job.key.clone();
    key.push(u64::MAX.saturating_sub(at));
    let mut chain = job.chain.clone();
    chain.push((volume, e.file_id));
    Job { key, path: job.path.child(&e.name), device: e.device.or(job.device), volume, chain }
}

/// The walk of the lease's folder, from `start`: the loop over its folders (inline or streamed, see the module docs), the
/// workers spawned as the walk goes (at most `pacing.workers`), then the pairing and the missing marks of a complete walk.
/// `partial` holds what the pairing's batches did, for a walk that fails after them (section 5).
pub(crate) fn walk_leased<L: Listing>(
    lease: &mut ScanLease<'_>,
    start: Start<'_, L::Dir>,
    ctl: &Control,
    lister: &mut L,
    pacing: Pacing,
    partial: &mut Pairing,
) -> Result<ScanStats> {
    let Start { path: root, dir: root_dir, device: root_device, volume: root_volume } = start;
    let rules = lease.rules();
    let scan_id = lease.id();
    let file = lease.file().map(str::to_owned);
    lease.begin_identities()?;
    let pool = Pool::new();
    std::thread::scope(|scope| -> Result<ScanStats> {
        // However the walk leaves, no worker takes another folder, and a listing still running is dropped when it's
        // delivered.
        let _stop = PoolStop(&pool);
        // The phase ends when this is dropped, however the walk leaves.
        let _phase = ctl.begin(PassPhase::Scan { folder: root.clone() }, 0);
        // The walk's span owns its tallies (the steps, and the volume probe, folder rows and renewals nested in them). A
        // write made during a pause is inside both `checkpoint` and `write_batch`, so the unaccounted time is understated
        // by it.
        let walk = pg_span::pg_span!(
            tracing::Level::INFO,
            "scan.walk",
            tally_scope = true,
            folder = %rules.display(root),
            unaccounted_ms = tracing::field::Empty,
            folders = tracing::field::Empty,
            changed = tracing::field::Empty,
            unreadable = tracing::field::Empty,
            refused_mounts = tracing::field::Empty,
            duplicates = tracing::field::Empty,
            loops = tracing::field::Empty,
            skipped_reparse = tracing::field::Empty,
            lock_waits = tracing::field::Empty,
            complete = tracing::field::Empty
        )
        .entered();
        let tallies = WalkTallies::new(&walk);
        let walk_began = Instant::now();
        let mut walker: Walker<'_, '_, L> = Walker::new(lease, root, ctl, &pool, &tallies, pacing, file.as_deref());
        let root_job =
            Job { key: Vec::new(), path: root.clone(), device: root_device, volume: root_volume, chain: Vec::new() };
        walker.frames.push(&pool, Frame { job: root_job, dir: Some(root_dir), pooled: false })?;
        let mut complete = true;
        let mut spawned = 0usize;
        while let Some(frame) = walker.frames.pop(&pool)? {
            pg_span::tick();
            // A stop ends the walk here: nothing is marked missing and the scan's `finished` stays NULL. The pairing
            // still runs, on what was seen (tier 1 only: it needs no whole tree).
            let go = {
                let _step = tallies.checkpoint.timer();
                walker.checkpoint()?
            };
            if !go {
                complete = false;
                break;
            }
            let Frame { job, dir, pooled } = frame;
            // The status line shows the folder the walk is on: the one it takes up here.
            ctl.set_scan_folder(job.path.clone());
            pg_span::note(&rules.display(&job.path));
            let outcome = if pooled {
                let taken = {
                    let _wait = tallies.wait_listing.timer();
                    take(&pool, &job.key, &job.path, ctl, &*walker.lease, &mut walker.renewal, &tallies)?
                };
                match taken {
                    Taken::Listed(outcome) => outcome,
                    Taken::Inline => {
                        let _listing = tallies.list_here.timer();
                        let inline = pacing.inline_entries;
                        list_here(
                            &*walker.lease,
                            &mut walker.renewal,
                            lister,
                            rules,
                            &job,
                            None,
                            inline,
                            ctl,
                            &tallies,
                        )?
                    }
                    Taken::Stopped => {
                        complete = false;
                        break;
                    }
                }
            } else {
                let _listing = tallies.list_here.timer();
                let inline = pacing.inline_entries;
                list_here(&*walker.lease, &mut walker.renewal, lister, rules, &job, dir, inline, ctl, &tallies)?
            };
            match outcome {
                Outcome::Inline(listed) => walker.consume(lister, &job, listed)?,
                Outcome::Streamed => {
                    if let Relisted::Stopped = walker.relist(lister, &job)? {
                        complete = false;
                        break;
                    }
                }
                Outcome::Unreadable(e) => walker.unreadable_folder(job.path.clone(), &e),
                Outcome::Failed(e) => return Err(e),
                Outcome::Panicked(payload) => std::panic::resume_unwind(payload),
                Outcome::Stopped => {
                    complete = false;
                    break;
                }
            }
            walker.after_folder()?;
            if spawned < pacing.workers
                && pool.pending_len() > 1
                && let Some(file) = &file
            {
                spawned += 1;
                let _spawn_step = tallies.spawn.timer();
                let index = u64::try_from(spawned).unwrap_or(u64::MAX);
                spawn_worker(scope, &pool, ctl, file.as_str(), rules, lister.fresh(), index, pacing.inline_entries);
            }
        }
        let (mut stats, skipped) = walker.finish()?;
        walk.items(stats.files);
        walk.record("folders", stats.folders);
        walk.record("changed", stats.changed);
        walk.record("unreadable", stats.errors);
        walk.record("refused_mounts", stats.refused_mounts);
        walk.record("duplicates", stats.duplicates);
        walk.record("loops", stats.loops);
        walk.record("skipped_reparse", stats.skipped_reparse);
        walk.record("lock_waits", tallies.lock_waits.get());
        walk.record("complete", complete);
        // The walk's time that no step covers: the walk's wall time less the steps that sum to it.
        let covered_ms: f64 = tallies.steps().iter().filter_map(|step| step.totals()).map(|t| t.total_ms).sum();
        let wall_ms = walk_began.elapsed().as_secs_f64() * 1e3;
        walk.record("unaccounted_ms", (wall_ms - covered_ms).max(0.0));
        drop(walk);
        // The pairing needs the tree looked through for tiers 2 and replacement, so it runs them only on a complete walk,
        // and outside the folders it skipped. Each of its transactions, and the missing marks', holds the lease first, as
        // the batches do: after the folder's removal, none of them writes.
        // What its committed batches did is kept in `partial` first, so a failure here or in the missing marks after it
        // still hands the caller the replaced rows and the temp files (section 5).
        match lease.pair_after_scan(Coverage { complete, skipped: &skipped }) {
            Ok(pairing) => *partial = pairing,
            Err(failed) => {
                let failed = *failed;
                *partial = failed.done;
                return Err(failed.error.into());
            }
        }
        if complete {
            // Its last transaction sweeps the folder ledger under `root` and gives the lease back.
            stats.missing = lease.mark_missing(&skipped)?;
            lease.finish_scan(scan_id)?;
            ctl.ledger_changed();
        }
        stats.pairing = std::mem::take(partial);
        stats.complete = complete;
        stats.volume_fallbacks = lister.fallback_volumes();
        Ok(stats)
    })
}
