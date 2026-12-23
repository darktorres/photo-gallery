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
//! - **Streamed** (more rows than that, or more entries). A folder with more rows is not listed first. One with more
//!   entries is found so by its first listing (`gather`), which stops at the first kept entry past the bound and keeps
//!   none of them (3.1.4c): a failure it meets before then (an I/O error, an entry with no file ID) leaves the folder
//!   unreadable, as for an inline folder, and one after it is the relist's. The *relist* streams each entry through the
//!   per-entry decision in listing order (`Walker::relist`), with an identity probe per entry (`ScanLease::probe`) in
//!   place of the folder's rows.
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
//! already streamed, the folder is recorded as unreadable (`relist_list`, `relist_no_id`), and the frames the relist
//! pushed are dropped (`truncate_to`), so there is no descent below it and nothing is marked missing. As the first
//! listing stops past the inline bound, that is how a folder fails after its first [`INLINE_ENTRIES`] entries, whichever
//! thread listed it first (D9). A stop inside a relist leaves part of the folder recorded (3.1(b)): the batch is written at
//! the checkpoint, and the walk ends without marking anything missing. Out of space is typed (3.1(c)): see `ScanError`.
//! A stop also breaks the workers' listings (D-8): a worker's listing reads the pool's stop per entry, so the walk's end
//! does not wait for a listing it will not take.
//!
//! ## Order
//!
//! Subfolders are visited last to first, as the walk always has (the plan's R3: an in-order walk would change row ids).
//! A child's key is its parent's key and then `u64::MAX - index`, where `index` is its place in the listing, so the
//! smallest key is the last entry and the pool's order is the stack's order (`order.rs` gives the names' keys).
//!
//! ## What the walk records (IMPORT_TRACING_PLAN §3.2)
//!
//! - **Steps.** The walk's thread is in one *exclusive* step at a time ([`WalkTallies::steps`]): taking the next frame
//!   (`scan.pop`), the checkpoint and its pause (`scan.checkpoint`, `scan.paused`), the wait for a worker's listing
//!   (`scan.wait_listing`), its own listing (`scan.list_here`), an inline folder's decisions (`scan.consume`), a streamed
//!   folder's relist (`scan.relist`), a batch's write (`scan.write_batch`), a worker's start (`scan.spawn`) and the end's
//!   marks (`scan.finish`). The finer steps are *nested* in those: a folder's open, rows and listing (`scan.open`,
//!   `scan.folder_rows`, `scan.list`), the probes (`scan.probe`, per entry through a batched tally in a relist), the
//!   batch's lock wait, folder entries, records and commit (`scan.batch_*`, with the disk's answers, `scan.holds`), the
//!   spill. A worker's
//!   thread has its own exclusive steps (`scan.worker_open`, `scan.worker_list`), and waits idle with a reason.
//! - **Units.** Each folder the walk takes is a unit (`scan.folder`, `Unit::Folder` of the walk's ordinal of the folder),
//!   reported when it took [`SLOW_FOLDER_MS`] or more (its pauses left out), with its mode, its entries and its path.
//!   Each media file is a trace record (`scan.file`, its file reference), tagged with its folder's unit. A worker's
//!   listing is a unit too (`scan.worker_folder`, `Unit::Listing` of the folder's key, `pool::listing_unit`), so its
//!   steps reach the trace, with its outcome and entries (`scan.worker_inline`, `scan.worker_streamed`, ...).
//! - **The look-ahead in the trace** (F19). The pool's events, tagged with the folder's listing unit: a folder offered
//!   (`scan.ahead_offer`), a listing dropped to make room (`scan.ahead_drop`, its weight), and the walk's need of the
//!   folder (`scan.ahead_need`, how it found it: [`Need`]), after which the walk links the listing unit to its folder
//!   unit. A wait for a listing (`scan.wait_listing`) then reads as a folder just offered or one dropped and listed
//!   again (`pg-driver log trace --summary`).
//! - **Flows.** What the walk counts is a flow of the walk's span, published per folder and every [`CHECK_EVERY`] entries
//!   of a relist, with its balances declared at the walk's end ([`declare_balances`]): every listed entry is kept, ignored
//!   or has no ID; every kept entry ends one way; every file is unchanged or in a batch; and so on.
//! - **Configuration.** The pacing and the walk's constants are logged once, as fields of `scan.walk` and the info event
//!   `scan.config`.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry as MapEntry;
use std::io;
use std::ops::ControlFlow;
use std::panic::AssertUnwindSafe;
use std::sync::{Once, PoisonError};
use std::time::{Duration, Instant};

use pg_catalog::pair::{Coverage, Pairing};
use pg_catalog::{
    FolderRowReader, FolderRows, Probe, Recorded, Relist, ScanLease, ScannedFile, SeenRow, Skip, SkipReason,
};
use pg_jobs::control::{Checkpoint, Control};
use pg_jobs::failure::{FAILURES_KEPT, keep_failure};
use pg_jobs::panics;
use pg_model::containers::VacantExt as _;
use pg_model::ids::FileIdentity;
use pg_model::ledger::FolderFailure;
use pg_model::media::Ext;
use pg_model::name::Name;
use pg_model::progress::PassPhase;
use pg_model::refusal::RefusedReason;
use pg_model::rules::{Path as RulePath, PathRules};
use pg_platform::dir::{Entry, ListCounts};
use pg_platform::names::{name_from_native, units_of};
use pg_platform::priority::{self, Priority};
use pg_span::{Class, Counts, TallyHandle, Unit, set_field};

use crate::error::{Error, Result};
use crate::frames::{Child, FrameTallies, Frames, RelistMark};
use crate::holds::Holds;
use crate::job::{Frame, Job, Key, Listed, Outcome};
use crate::listing::{DirEntry, Listing, open_folder, other_device};
use crate::pace::{
    BATCH, LOCK_WAIT_WARN, LOCK_WAITS_WARNED, LONG_WAIT, Pacing, RENEW_EVERY, SLOW_BATCH, Start, WARNED_FOLDERS, millis,
};
use crate::place::RootAt;
use crate::pool::{AHEAD_NEED, CHILDREN_AHEAD, OFFER_WINDOW, Pool, Reached, listing_unit};
use crate::skip::skipped_name;
use crate::stats::{RefusedMount, SEEN_ROWS, ScanStats, SeenCount};

/// The most entries (and rows) a folder is kept with inline (`Pacing::inline_entries`): a folder with more is listed twice
/// and streamed. Production uses this; the tests lower it, to stream a few entries.
pub(crate) const INLINE_ENTRIES: usize = 16_384;

/// The workers that list folders ahead of the walk, on a catalog that is a file (`walk_paced`).
pub(crate) const WORKERS: usize = 4;

/// The frames held in RAM before they spill to the scratch disk.
pub(crate) const FRAMES_RAM: usize = 16_384;

/// Entries between the checkpoints inside a listing: a stop or a pause is seen within this many entries.
const CHECK_EVERY: u64 = 1_024;

/// Relisted files' marks are written to the catalog's set once this many are held.
const MARK_EVERY: usize = 1_024;

/// How often the walk, waiting for a worker's listing, looks at its progress.
const POLL: Duration = Duration::from_millis(100);

/// A folder (`scan.folder`) that took this long is reported with its steps and its path, as a unit outlier (F22). One
/// second: the trace names a folder only by its ordinal, so the folders of 1–5 s, under the first threshold of 5 s, went
/// unnamed (14 of 3–5 s on E:, 2026-12-09). The trace's folder times there (p90 ≤ 33 ms, p99 ≤ 262 ms over 27k folders)
/// put at most 1% of the folders (about 270) over 262 ms, so tens of records over 1 s. The log stays bounded whatever the
/// library: the walk takes its folders one at a time on one thread, and a user's pause is not a folder's time
/// (`pg_span::unit_paused`), so there is at most one record per second of the walk's work.
const SLOW_FOLDER_MS: u32 = 1_000;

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

/// A listed folder's changed files, in the batch, and the directory the folder is (`None` for the root, which the walk
/// does not name by its identity).
struct ListedFolder {
    path: RulePath,
    identity: Option<FileIdentity>,
    files: Vec<ListedFile>,
}

/// The directory a job's folder is: the last of its chain, the folder's own file ID in its parent's listing (the root's
/// chain is empty).
fn directory_of(job: &Job) -> Option<FileIdentity> {
    job.chain.last().map(|&(volume, file_index)| FileIdentity { volume, file_index })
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

/// What a folder's first listing found ([`gather`]): the entries (within the inline bound) with the count of the entries
/// it ignored, that the folder is too big (the listing stopped at the first kept entry past the bound), that an entry
/// within the bound has no file ID (the folder can't be read), or that it was stopped.
pub(crate) enum Gathered {
    Entries { entries: Vec<DirEntry>, ignored: u64 },
    Overflow,
    NoId,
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

/// A count as the records hold it.
fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// Lists a folder's entries, keeping them up to `inline` ([`INLINE_ENTRIES`] in production). The listing stops at the
/// first kept entry past that (an overflow: the folder is streamed, and its relist lists it whole), and at the first entry
/// with no file ID (the folder can't be read): either decides the folder, so reading on would only find what the relist
/// finds itself (3.1.4c, D9). So a folder's first listing reads at most `inline + 1` kept entries, and a failure past them
/// (an I/O error, an entry with no file ID) is the relist's, which keeps the rows it recorded before it. `beat` runs before
/// each entry (the lease's renewal and the progress); it breaks the listing when the walk is stopped.
pub(crate) fn gather<L: Listing>(
    lister: &mut L,
    dir: &L::Dir,
    inline: usize,
    beat: &mut dyn FnMut() -> ControlFlow<()>,
) -> io::Result<Gathered> {
    let mut entries: Vec<DirEntry> = Vec::new();
    let mut ignored: u64 = 0;
    let mut ended: Option<Gathered> = None;
    let flow = lister.each(dir, |e| {
        if beat().is_break() {
            ended = Some(Gathered::Stopped);
            return ControlFlow::Break(());
        }
        match kept(e) {
            Kept::NoId => {
                ended = Some(Gathered::NoId);
                return ControlFlow::Break(());
            }
            Kept::Ignored => ignored = ignored.saturating_add(1),
            Kept::Entry(entry) if entries.len() < inline => entries.push(entry),
            Kept::Entry(_) => {
                ended = Some(Gathered::Overflow);
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    })?;
    // Each break says why (`ended`); a listing that ran to its end kept its entries.
    debug_assert!(flow.is_continue() || ended.is_some(), "a listing broke with no reason");
    Ok(ended.unwrap_or(Gathered::Entries { entries, ignored }))
}

/// The error of a folder an entry of which has no file ID.
fn no_id_error() -> io::Error {
    io::Error::other("an entry has no file ID, so the folder's identities can't be read")
}

/// The nested steps of listing one folder (its open, its rows, its listing), on the thread that lists it: the walk's own
/// thread inside `scan.list_here`, or a worker's inside `scan.worker_list`. Each thread makes its own from the walk's span.
struct ListTallies {
    open: TallyHandle,
    folder_rows: TallyHandle,
    list: TallyHandle,
}

impl ListTallies {
    fn new(walk: &tracing::Span) -> ListTallies {
        ListTallies {
            open: pg_span::tally_handle(walk, OPEN),
            folder_rows: pg_span::tally_handle(walk, FOLDER_ROWS),
            list: pg_span::tally_handle(walk, LIST),
        }
    }
}

/// Lists folder `job`, opened already as `dir` or opened here: its rows, read before the listing when they are within
/// the inline bound (`rows`), and its entries. What the walk consumes. A folder whose rows are past the bound is streamed
/// whatever its listing holds, and its relist meets its failures itself (3.1.4c), so it is neither opened nor listed here.
/// The open, the rows and the listing are timed in `tallies` (the listing's items are the entries it gave).
#[expect(clippy::too_many_arguments, reason = "the listing's state: each part is its own argument")]
fn unit<L: Listing>(
    lister: &mut L,
    rules: PathRules,
    job: &Job,
    dir: Option<L::Dir>,
    inline: usize,
    rows: &dyn Fn(&RulePath) -> Result<Option<FolderRows>>,
    beat: &mut dyn FnMut() -> ControlFlow<()>,
    tallies: &ListTallies,
) -> Outcome {
    let rows = {
        let _rows = tallies.folder_rows.timer();
        match rows(&job.path) {
            Ok(Some(rows)) => rows,
            Ok(None) => return Outcome::Streamed,
            Err(e) => return Outcome::Failed(e),
        }
    };
    let dir = match dir {
        Some(dir) => dir,
        None => {
            let opened = {
                let _open = tallies.open.timer();
                open_folder(lister, rules, &job.path)
            };
            match opened {
                Ok(dir) => dir,
                Err(e) => return Outcome::Unreadable(e, "open"),
            }
        }
    };
    let mut listed: u64 = 0;
    let gathered = {
        let mut list = tallies.list.timer();
        let mut counted = || -> ControlFlow<()> {
            listed = listed.saturating_add(1);
            beat()
        };
        let gathered = gather(lister, &dir, inline, &mut counted);
        list.items(listed);
        gathered
    };
    match gathered {
        Ok(Gathered::Entries { entries, ignored }) => Outcome::Inline(Listed { rows, entries, ignored }),
        Ok(Gathered::Overflow) => Outcome::Streamed,
        Ok(Gathered::NoId) => Outcome::Unreadable(no_id_error(), "no_id"),
        Ok(Gathered::Stopped) => Outcome::Stopped,
        Err(e) => Outcome::Unreadable(e, "list"),
    }
}

/// Stops the pool however the walk leaves (its end, an error, a panic): no worker takes another folder, and a worker's
/// listing breaks off at its next entry (D-8).
struct PoolStop<'a>(&'a Pool);

impl Drop for PoolStop<'_> {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Publishes the look-ahead's drops to the walk's flow `scan.ahead_dropped` however the walk leaves (F18): a walk that
/// fails leaves through its error before [`Walker::finish`], and its flow still ends at the pool's count. The pool is
/// stopped first (as `PoolStop` does after), so no worker drops another listing after the count is read. Declared after
/// the walk's span, so it publishes while the span is open; after a walk that ended, it adds nothing.
struct DropsAtExit<'a> {
    pool: &'a Pool,
    tallies: &'a WalkTallies,
}

impl Drop for DropsAtExit<'_> {
    fn drop(&mut self) {
        self.pool.stop();
        self.tallies.publish_drops(self.pool.lock().dropped);
    }
}

/// The workers' threads, joined when the walk's scope ends, however it ends: the join is a span of its own
/// (`scan.join_workers`), marked idle, as the lane's thread only waits there for the workers' last listings, which the
/// pool's stop breaks off. Declared before the pool's stop, so the stop comes first.
struct Joiner<'scope> {
    handles: Vec<std::thread::ScopedJoinHandle<'scope, ()>>,
}

impl Drop for Joiner<'_> {
    fn drop(&mut self) {
        if self.handles.is_empty() {
            return;
        }
        let span = pg_span::pg_span!(tracing::Level::DEBUG, "scan.join_workers", workers = count(self.handles.len()))
            .entered();
        let _idle = pg_span::idle_for("scan workers ending their listings");
        let mut panicked: u64 = 0;
        for handle in self.handles.drain(..) {
            if handle.join().is_err() {
                panicked = panicked.saturating_add(1);
            }
        }
        if panicked > 0 {
            tracing::warn!(class = "worker_panicked", workers = panicked, "a scan worker ended with a panic");
        }
        drop(span);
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

/// How the walk found a folder as it came to it, in the look-ahead: the value of the trace's `scan.ahead_need` (F19),
/// which `pg-driver log trace --summary` reads by the same codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Need {
    /// The folder's frame was never offered (the root, or a frame the walk took below the offer window): the walk lists
    /// it itself.
    Unpooled,
    /// A worker's listing was held: the walk takes it at once.
    Ready,
    /// A worker was listing it: the walk waits for the listing.
    Listing,
    /// Offered (by the walk, or by a worker's listing of its parent), and no worker had taken it: the walk withdraws the
    /// offer and lists it itself.
    Offered,
    /// Neither offered, listed nor held (its offer withdrawn, or let go): the walk lists it itself.
    Absent,
}

impl Need {
    /// The code the trace records: 0 unpooled, 1 ready, 2 listing, 3 offered, 4 absent.
    fn code(self) -> u64 {
        match self {
            Need::Unpooled => 0,
            Need::Ready => 1,
            Need::Listing => 2,
            Need::Offered => 3,
            Need::Absent => 4,
        }
    }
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

/// The listing of folder `key` (at `path`) as a worker makes it, waited for; or `Inline`, when no worker has taken it, or
/// the listing held under its key is another path's (`PoolState::reach`, which also lets go of whatever the pool holds
/// behind the folder). While the walk waits, the lease is renewed each `renew_every` in which the listing moved, so a listing that hangs lets the lease
/// expire, as the walk's own listing would (`list_here`). The wait is idle, with its reason.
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
    // The trace's look-ahead event (F19): how the walk found the folder as it came to it, before the pool's state moves.
    if pg_span::trace_enabled() {
        let need = if st.folders.held().contains_key(key) {
            Need::Ready
        } else if st.folders.taken().contains_key(key) {
            Need::Listing
        } else if st.folders.contains(key) {
            Need::Offered
        } else {
            Need::Absent
        };
        pg_span::trace_unit(AHEAD_NEED, listing_unit(key), need.code());
    }
    let mut renewed_at: Option<u64> = None;
    let mut checked = Instant::now();
    loop {
        // What lies behind the folder goes, and its listing is taken if a worker made it of its path; an offer no worker
        // took is withdrawn, and a folder never offered (below the window) is listed by the walk itself.
        let progress = match st.reach(key, path) {
            Reached::Listing(progress) => progress,
            reached => {
                st.publish();
                drop(st);
                // Room under the bound, and folders within reach: a waiting worker may take a folder now.
                pool.changed.notify_all();
                return Ok(match reached {
                    Reached::Listed(outcome) => Taken::Listed(outcome),
                    Reached::Here | Reached::Listing(_) => Taken::Inline,
                });
            }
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
        let idle = pg_span::idle_for("a worker's listing");
        st = pool.changed.wait_timeout(st, POLL).unwrap_or_else(PoisonError::into_inner).0;
        drop(idle);
    }
}

/// The walk lists folder `job` itself: its rows (within the inline bound) read before the listing, and its entries. The
/// lease is renewed as the entries come, and a stop breaks the listing (`Outcome::Stopped`); a lease that can't be renewed
/// is the error. Every [`CHECK_EVERY`] entries the thread's note names the step, the folder and the entries so far.
#[expect(clippy::too_many_arguments, reason = "the walk's state: each part is its own argument")]
fn list_here<L: Listing>(
    lease: &ScanLease<'_>,
    renewal: &mut Renewal,
    lister: &mut L,
    rules: PathRules,
    at: &RootAt,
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
            if !seen.is_multiple_of(CHECK_EVERY) {
                return ControlFlow::Continue(());
            }
            pg_span::note(&format!("scan.list_here {} entries {seen}", rules.display(&job.path)));
            // The checkpoint, every CHECK_EVERY entries: a stop ends the listing, and a pause is waited out with the lease
            // renewed, holding no lock.
            loop {
                let was_paused = ctl.is_paused();
                let began = Instant::now();
                let decided = ctl.checkpoint_within(renewal.every);
                // A user's pause is not the folder's time (F21): kept out of its unit.
                if was_paused || matches!(decided, Checkpoint::Paused) {
                    pg_span::unit_paused(began.elapsed());
                }
                match decided {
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
        let rows =
            |folder: &RulePath| -> Result<Option<FolderRows>> { Ok(lease.folder_rows_upto(&at.of(folder), inline)?) };
        unit(lister, rules, job, dir, inline, &rows, &mut beat, &tallies.listing)
    };
    if let Some(e) = lost {
        return Err(e);
    }
    Ok(outcome)
}

/// A worker's tallies, of the walk's span (which the worker adopts): its exclusive steps (the reader's open, each
/// folder's listing), its wait for a folder (nested: the thread is idle there), each listing as a unit, its listing's
/// nested steps, and its lister's counts (`dir.*`).
struct WorkerTallies {
    open_reader: TallyHandle,
    list: TallyHandle,
    idle: TallyHandle,
    folder: TallyHandle,
    listing: ListTallies,
    flows: FlowTallies,
}

impl WorkerTallies {
    fn new(walk: &tracing::Span) -> WorkerTallies {
        WorkerTallies {
            open_reader: pg_span::tally_handle(walk, WORKER_OPEN),
            list: pg_span::tally_handle(walk, WORKER_LIST),
            idle: pg_span::tally_handle(walk, WORKER_IDLE),
            folder: pg_span::tally_handle(walk, WORKER_FOLDER),
            listing: ListTallies::new(walk),
            flows: FlowTallies::new(walk),
        }
    }
}

/// The trace's name of a worker's listing's outcome (F19), recorded in its unit with the entries it listed.
fn worker_outcome(outcome: &Outcome) -> &'static str {
    match outcome {
        Outcome::Inline(_) => "scan.worker_inline",
        Outcome::Streamed => "scan.worker_streamed",
        Outcome::Unreadable(..) => "scan.worker_unreadable",
        Outcome::Failed(_) => "scan.worker_failed",
        Outcome::Panicked(_) => "scan.worker_panicked",
        Outcome::Stopped => "scan.worker_stopped",
    }
}

/// What a worker is given: the pool, the walk's control, the catalog's file, the folders' rules and root, its number, the
/// inline bound, and the walk's span (adopted, and its tallies'). Copied into the worker's thread.
#[derive(Clone)]
struct WorkerCx<'env> {
    pool: &'env Pool,
    ctl: &'env Control,
    file: &'env str,
    rules: PathRules,
    at: &'env RootAt,
    index: u64,
    inline: usize,
    walk: tracing::Span,
}

/// A worker thread's loop: it lists the folders the pool gives it, each with its rows read first, until the pool stops. A
/// listing that panics is delivered as such, for the walk to raise. A worker that can't open the catalog's file takes no
/// folders: the walk lists them itself. A listing breaks off at its next entry once the walk has stopped (D-8).
fn worker<L: Listing>(lister: &mut L, cx: &WorkerCx<'_>) {
    let WorkerCx { pool, ctl, file, rules, at, index, inline, .. } = *cx;
    priority::set_current_thread(Priority::BelowNormal);
    let tallies = WorkerTallies::new(&cx.walk);
    let opened = {
        let _open = tallies.open_reader.timer();
        FolderRowReader::open(file, rules)
    };
    let reader = match opened {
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
    tracing::debug!(worker = index, priority = "below_normal", "scan worker started");
    let mut listed = 0u64;
    let mut flow = FlowCounts::default();
    let mut published = FlowCounts::default();
    loop {
        let claimed = {
            let _idle = tallies.idle.timer();
            pool.claim(ctl)
        };
        let Some(claim) = claimed else { break };
        let job = &claim.job;
        listed = listed.saturating_add(1);
        pg_span::note(&format!("scan.worker_list {}", rules.display(&job.path)));
        let outcome = {
            let mut step = tallies.list.timer();
            // The listing is a unit (F19), of the folder's id in the look-ahead: its open, rows and listing reach the
            // trace as its steps, on this thread.
            let mut listing = tallies.folder.unit(listing_unit(&job.key), &String::new);
            let rows = |folder: &RulePath| -> Result<Option<FolderRows>> {
                reader.folder_rows_upto(&at.of(folder), inline).map_err(Error::from)
            };
            let mut beat = || -> ControlFlow<()> {
                pg_span::tick();
                claim.progress.add(1);
                // D-8: the walk has stopped (its end, an error, a stop): it will not take this listing.
                if pool.is_stopped() || ctl.stop_requested() {
                    return ControlFlow::Break(());
                }
                ControlFlow::Continue(())
            };
            let run = panics::catch(AssertUnwindSafe(|| {
                unit(lister, rules, job, None, inline, &rows, &mut beat, &tallies.listing)
            }));
            let entries = claim.progress.get();
            step.items(entries);
            let outcome = match run {
                Ok(outcome) => outcome,
                Err(payload) => Outcome::Panicked(payload),
            };
            // The listing's outcome and entries, in its unit (one trace record; nothing while the trace is off).
            listing.items(entries);
            pg_span::trace(worker_outcome(&outcome), entries);
            drop(listing);
            outcome
        };
        flow.set_dir(lister.counts(), ListCounts::default());
        tallies.flows.publish(&flow, &mut published);
        // The listing offers its folder's nearest subfolders, so the workers list ahead down the tree (`pool`).
        let found = match &outcome {
            Outcome::Inline(listed) => children_ahead(rules, job, &listed.entries, CHILDREN_AHEAD),
            _ => Vec::new(),
        };
        pool.deliver(claim, outcome, found);
    }
    tracing::debug!(worker = index, folders = listed, "scan worker ended");
}

/// The subfolders of `job`'s inline listing (`entries`) that a worker offers ahead of the walk: the nearest `n` (the last
/// in the listing, which the walk takes first) of those the walk will push as frames a worker may list, each with the job
/// the walk will give it. The same rules as [`Walker::entry`]'s: a folder on the folder's own device (one on another is
/// the walk's to check, in walk order), not a reparse point, not skipped by its name, and not one on its own path (a
/// loop); its key from its place in `entries`, as the walk's consume numbers it ([`Child::key_under`]). A folder the walk
/// does not push after all (its listing changed before the walk's) is an offer the walk never takes: the pool lets it go
/// once the walk passes it.
pub(crate) fn children_ahead(rules: PathRules, job: &Job, entries: &[DirEntry], n: usize) -> Vec<Job> {
    entries
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, e)| {
            e.ext.is_none()
                && !e.reparse
                && !other_device(e, job.device)
                && !skipped_name(rules, e.name.as_bytes())
                && !job.chain.contains(&(job.volume, e.file_id))
        })
        .take(n)
        .map(|(at, e)| Child::of(job, e, count(at), job.volume, true).job_under(job))
        .collect()
}

/// A worker's thread name: `scan-worker-N`, after its lane's (`lane-K-scan-worker-N`) when the walk runs on a lane's
/// thread (`lane-K-round`).
fn worker_name(index: u64) -> String {
    let current = std::thread::current();
    match current.name().and_then(|name| name.strip_suffix("-round")).filter(|lane| lane.starts_with("lane-")) {
        Some(lane) => format!("{lane}-scan-worker-{index}"),
        None => format!("scan-worker-{index}"),
    }
}

/// Starts a worker on the walk's scope, with its own lister, and keeps its thread for the join (`joiner`). A worker that
/// can't start is warned; the walk then lists its folders itself.
fn spawn_worker<'scope, 'env, L: Listing + 'scope>(
    scope: &'scope std::thread::Scope<'scope, 'env>,
    cx: WorkerCx<'env>,
    mut lister: L,
    joiner: &mut Joiner<'scope>,
) {
    let index = cx.index;
    let started = std::thread::Builder::new().name(worker_name(index)).spawn_scoped(scope, move || {
        // The worker adopts the walk's span, so its listings move the walk's pass (and it is not seen as stalled).
        pg_span::adopt(&cx.walk);
        worker(&mut lister, &cx);
    });
    match started {
        Ok(handle) => joiner.handles.push(handle),
        Err(e) => {
            tracing::warn!(class = "spawn_failed", worker = index, error = %e, "a scan worker can't start: the walk lists its folders itself");
        }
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
/// (`pg_catalog::Error::RootRemoved`, `ScanError::Removed`), or it expired while the walk was held up, and another
/// walk may have begun (`pg_catalog::Error::LeaseLost`): the walk can no longer tell that it is alone.
fn renew(lease: &ScanLease<'_>, tallies: &WalkTallies) -> Result<()> {
    let _step = tallies.renew.timer();
    Ok(lease.renew()?)
}

/// What a batch's write is given beside the batch: the walk's counts it adds to, its batch count, and its scan.
struct BatchCx<'b> {
    stats: &'b mut ScanStats,
    flow: &'b mut FlowCounts,
    batches: &'b mut u64,
}

/// Write the batch in one write transaction, committed at once, and empty it: the folder ledger's rows, the reparse
/// files seen, the folders and their files (each written only while its row is as the listing read it). The writer's
/// making renews the lease. Nothing is written for an empty batch. A failure (a full disk included) drops the transaction,
/// which rolls the batch back.
///
/// The batch's steps are nested in `scan.write_batch`: the wait to begin its transaction (`scan.batch_tx`: the WAL held
/// under its ceiling, `catalog.wal_ceiling`, then the write lock), each folder's entry
/// (`scan.batch_enter`), each file's record (`scan.batch_record`, batched per file), the disk's answers to whether a
/// folder's or a file's old place still holds it (`scan.holds`, inside those two) and the commit with its staged rows
/// (`scan.batch_flush`: the staged rows' write, the catalog's `scan.flush_staged`, then the commit). The batch's record names its number in the walk, its change
/// number, the scan, and the new files and links it staged; it is info when the batch took [`SLOW_BATCH`] or more.
fn write_batch(
    lease: &mut ScanLease<'_>,
    at: &RootAt,
    batch: &mut Batch,
    ctl: &Control,
    tallies: &WalkTallies,
    holds: &mut dyn Holds,
    cx: BatchCx<'_>,
) -> Result<()> {
    if batch.is_empty() {
        return Ok(());
    }
    let BatchCx { stats, flow, batches } = cx;
    let mut timer = tallies.write_batch.timer();
    timer.items(count(batch.entries));
    let (entries, folders) = (batch.entries, batch.folders.len());
    let changed_before = stats.changed;
    let scan_id = lease.id();
    *batches = batches.saturating_add(1);
    let number = *batches;
    // Renewed just before the batch's transaction: a walk whose lease was taken (it expired while the walk was held up)
    // writes nothing beside the other walk's writes.
    renew(&*lease, tallies)?;
    let began = Instant::now();
    let tx = {
        let _wait = tallies.batch_tx.timer();
        lease.tx()?
    };
    let waited = began.elapsed();
    if waited >= LOCK_WAIT_WARN {
        let waits = tallies.lock_waits.get().saturating_add(1);
        tallies.lock_waits.set(waits);
        if waits <= LOCK_WAITS_WARNED {
            tracing::warn!(
                waited_ms = millis(waited),
                entries = count(entries),
                batch = number,
                "a batch waited to begin its write (the WAL's checkpoint under its ceiling, or the catalog's write lock)"
            );
        }
    }
    let mut ledger = false;
    let (change, new_files, new_links) = {
        let mut writer = tx.scan_writer(scan_id, at.location())?;
        for (path, failure, error) in &batch.failed {
            ledger |= writer.folder_failed(&at.of(path), *failure, error)?;
        }
        for identity in &batch.reparse {
            writer.seen_identity(*identity)?;
        }
        // The batch's identities with no row, found in one read: their records stage them with no lookup each.
        writer.classify(batch.folders.iter().flat_map(|listed| listed.files.iter().map(|f| f.identity)))?;
        let mut record = tallies.batch_record.batched();
        for listed in &batch.folders {
            let folder = {
                let _enter = tallies.batch_enter.timer();
                writer.enter(&at.of(&listed.path), listed.identity, &mut |place, identity| {
                    let _asked = tallies.holds.timer();
                    holds.holds(place, identity)
                })?
            };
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
                let recorded = {
                    let _record = record.timer();
                    // Asked of the disk only for a file listed at a name it has no link at, while it has links
                    // elsewhere: whether their places still hold it (a move, or a hard link's other name).
                    writer.record_file(&folder, &file, &mut |place, identity| {
                        let _asked = tallies.holds.timer();
                        holds.holds_file(place, identity)
                    })?
                };
                match recorded {
                    Recorded::Same => flow.recorded_same = flow.recorded_same.saturating_add(1),
                    Recorded::Changed => {
                        stats.changed += 1;
                        flow.recorded_changed = flow.recorded_changed.saturating_add(1);
                    }
                }
            }
        }
        record.flush();
        let (new_files, new_links) = writer.staged_counts();
        (writer.change_number(), new_files, new_links)
    };
    {
        let _flush = tallies.batch_flush.timer();
        tx.commit()?;
    }
    flow.batch_entries = flow.batch_entries.saturating_add(count(entries));
    let took = began.elapsed();
    let changed = stats.changed.saturating_sub(changed_before);
    if took >= SLOW_BATCH {
        tracing::info!(
            batch = number,
            change = change,
            scan_id = scan_id.get(),
            entries = count(entries),
            folders = count(folders),
            changed,
            new_files,
            new_links,
            waited_ms = millis(waited),
            took_ms = millis(took),
            "scan batch written"
        );
    } else {
        tracing::debug!(
            batch = number,
            change = change,
            scan_id = scan_id.get(),
            entries = count(entries),
            folders = count(folders),
            changed,
            new_files,
            new_links,
            waited_ms = millis(waited),
            took_ms = millis(took),
            "scan batch written"
        );
    }
    *batch = Batch::default();
    if ledger {
        ctl.ledger_changed();
    }
    drop(timer);
    Ok(())
}

/// A folder the walk couldn't open or list: counted, kept for the report, skipped (its files aren't judged), and
/// recorded in the folder ledger with the next batch. `reason` says which step failed (`open`, `list`, `no_id`, or a
/// relist's `relist_open`, `relist_list`, `relist_no_id`).
#[expect(clippy::too_many_arguments, reason = "the walk's state: each part is its own argument")]
fn unreadable(
    stats: &mut ScanStats,
    skipped: &mut Vec<Skip>,
    batch: &mut Batch,
    rules: PathRules,
    at: &RootAt,
    path: RulePath,
    error: &io::Error,
    reason: &'static str,
) {
    let error = format!("{error:#}");
    keep_failure(&mut stats.failures, at.of(&path), error.clone());
    stats.errors += 1;
    if stats.errors <= WARNED_FOLDERS {
        tracing::warn!(
            class = "unreadable",
            reason,
            folder = %rules.display(&path),
            error = %error,
            "a folder can't be read: its files are skipped and its rows are kept"
        );
    }
    skipped.push(Skip { location: at.of(&path), reason: SkipReason::Unreadable });
    batch.failed.push((path, FolderFailure::Unreadable, error));
}

// The walk's tallies, one per step, created with the `scan.walk` span and passed by reference to the steps that count.
// Each is timed always.
//
// The exclusive steps of the walk's thread: together they partition its time in the walk (`WalkTallies::steps`).
const POP: Class = Class::step("scan.pop");
const CHECKPOINT: Class = Class::step("scan.checkpoint");
const PAUSED: Class = Class::step("scan.paused");
const WAIT_LISTING: Class = Class::step("scan.wait_listing");
const LIST_HERE: Class = Class::step("scan.list_here");
const CONSUME: Class = Class::step("scan.consume");
const RELIST: Class = Class::step("scan.relist");
const WRITE_BATCH: Class = Class::step("scan.write_batch").cpu();
const SPAWN: Class = Class::step("scan.spawn");
const FINISH: Class = Class::step("scan.finish");
// The exclusive steps of a worker's thread.
const WORKER_OPEN: Class = Class::step("scan.worker_open");
const WORKER_LIST: Class = Class::step("scan.worker_list");
// Nested in those: reported beside the steps, not summed with them.
const OPEN: Class = Class::nested("scan.open");
const FOLDER_ROWS: Class = Class::nested("scan.folder_rows");
const LIST: Class = Class::nested("scan.list");
const PROBE: Class = Class::nested("scan.probe");
const COMPARE: Class = Class::nested("scan.compare");
const MARK_SEEN: Class = Class::nested("scan.mark_seen");
const PRIOR_STATES: Class = Class::nested("scan.prior_states");
const RELIST_MARK: Class = Class::nested("scan.relist_mark");
const RENEW: Class = Class::nested("scan.renew");
const VOLUME_PROBE: Class = Class::nested("scan.volume_probe");
const CHECK_MOUNT: Class = Class::nested("scan.check_mount");
const BATCH_TX: Class = Class::nested("scan.batch_tx");
const BATCH_ENTER: Class = Class::nested("scan.batch_enter");
const HOLDS: Class = Class::nested("scan.holds");
const BATCH_RECORD: Class = Class::nested("scan.batch_record");
const BATCH_FLUSH: Class = Class::nested("scan.batch_flush");
const WORKER_IDLE: Class = Class::nested("scan.worker_idle");
/// Each folder the walk takes, as a unit: reported with its steps when it took [`SLOW_FOLDER_MS`] or more.
const FOLDER: Class = Class::nested("scan.folder").outlier_ms(SLOW_FOLDER_MS).cpu();
/// Each worker's listing of a folder, as a unit (F19), inside `scan.worker_list`: in the trace, never reported as an
/// outlier (a slow listing the walk waited for shows in its folder's unit, `scan.wait_listing`).
const WORKER_FOLDER: Class = Class::nested("scan.worker_folder");
/// The listings dropped to make room for nearer offers (F18): a flow of its own, published from the pool's count
/// ([`WalkTallies::publish_drops`]), not from a counter of the walk's.
const AHEAD_DROPPED: Class = Class::flow("scan.ahead_dropped");

/// Declares the walk's flow: a plain counter per class ([`FlowCounts`], bumped per entry with no shared write), and a
/// `Class::flow` tally per class ([`FlowTallies`]) that [`FlowTallies::publish`] adds what moved to, at most once per
/// folder and every [`CHECK_EVERY`] entries of a relist.
macro_rules! flows {
    ($($field:ident => $name:literal,)*) => {
        /// The walk's count flow so far (IMPORT_TRACING_PLAN §3.2), one plain counter per flow class: what the walk's
        /// thread (or a worker's) counted, published to the flow tallies of the walk's span.
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        struct FlowCounts {
            $($field: u64,)*
        }

        /// The flow tallies of the walk's span, one per counter of [`FlowCounts`].
        struct FlowTallies {
            $($field: TallyHandle,)*
        }

        impl FlowTallies {
            fn new(walk: &tracing::Span) -> FlowTallies {
                FlowTallies { $($field: pg_span::tally_handle(walk, Class::flow($name)),)* }
            }

            /// Adds to each tally what `now` counted past `published`, and keeps `now` as published.
            fn publish(&self, now: &FlowCounts, published: &mut FlowCounts) {
                $(
                    let moved = now.$field.saturating_sub(published.$field);
                    if moved > 0 {
                        self.$field.add(None, moved);
                    }
                )*
                *published = *now;
            }
        }
    };
}

flows! {
    listed => "scan.listed",
    kept => "scan.kept",
    ignored => "scan.ignored",
    no_id => "scan.no_id",
    files => "scan.files",
    subfolders => "scan.subfolders",
    reparse_files => "scan.reparse_files",
    reparse_folders => "scan.reparse_folders",
    refused_mounts => "scan.refused_mounts",
    skipped_name => "scan.skipped_name",
    loops => "scan.loops",
    files_unidentified => "scan.files_unidentified",
    unchanged => "scan.unchanged",
    to_batch => "scan.to_batch",
    batch_entries => "scan.batch_entries",
    recorded_changed => "scan.recorded_changed",
    recorded_same => "scan.recorded_same",
    folders_taken => "scan.folders_taken",
    from_worker => "scan.from_worker",
    listed_by_walk => "scan.listed_by_walk",
    inline_folders => "scan.inline_folders",
    streamed_folders => "scan.streamed_folders",
    unreadable_folders => "scan.unreadable_folders",
    stopped_folders => "scan.stopped_folders",
    listing_failed => "scan.listing_failed",
    relist_failed => "scan.relist_failed",
    partial_entries => "scan.partial_entries",
    relist_restarts => "scan.relist_restarts",
    frames_pushed => "scan.frames_pushed",
    frames_popped => "scan.frames_popped",
    frames_dropped => "scan.frames_dropped",
    frames_left => "scan.frames_left",
    spilled => "scan.spilled",
    unspilled => "scan.unspilled",
    spill_left => "scan.spill_left",
    spill_dropped => "scan.spill_dropped",
    spills => "scan.spills",
    dir_opens => "dir.opens",
    dir_reads => "dir.reads",
    dir_entries => "dir.entries",
    dir_vanished => "dir.vanished",
}

impl FlowCounts {
    /// The lister's counts as flows: what it did past `base` (the counts it had when the walk began).
    fn set_dir(&mut self, now: ListCounts, base: ListCounts) {
        self.dir_opens = now.opens.saturating_sub(base.opens);
        self.dir_reads = now.reads.saturating_sub(base.reads);
        self.dir_entries = now.entries.saturating_sub(base.entries);
        self.dir_vanished = now.vanished.saturating_sub(base.vanished);
    }
}

/// The walk's balances (IMPORT_TRACING_PLAN §2.3, F16): each whole is the sum of its parts, checked when the walk's span
/// closes. Declared once the walk has ended and its flows are published (a walk that fails leaves through its error, with
/// its flows part-way).
///
/// - Every entry a listing gave the walk is kept, ignored, or has no ID.
/// - Every kept entry ends one way: a file, a subfolder pushed, a reparse file or folder, a refused mount, a folder skipped
///   by its name, a loop, or a file on a device with no identity.
/// - Every file is unchanged (marked seen) or handed to a batch: each path to a file is a link of it, decided on its own.
/// - A batch's entries are its files and its reparse files; each file it records is changed, another root's, or the same.
/// - Every folder taken was inline, streamed, unreadable, stopped or failed (and was listed by a worker or by the walk:
///   `scan.from_worker` and `scan.listed_by_walk` sum to it by construction, so that is not declared; a balance is one per
///   whole).
/// - Every frame pushed was popped, dropped by a failed relist, or left by a stop; every frame spilled came back or was
///   left in the spill.
fn declare_balances(walk: &tracing::Span) {
    pg_span::balance(walk, "scan.listed", &["scan.kept", "scan.ignored", "scan.no_id"]);
    pg_span::balance(
        walk,
        "scan.kept",
        &[
            "scan.files",
            "scan.subfolders",
            "scan.reparse_files",
            "scan.reparse_folders",
            "scan.refused_mounts",
            "scan.skipped_name",
            "scan.loops",
            "scan.files_unidentified",
        ],
    );
    pg_span::balance(walk, "scan.files", &["scan.unchanged", "scan.to_batch"]);
    pg_span::balance(walk, "scan.batch_entries", &["scan.to_batch", "scan.reparse_files"]);
    pg_span::balance(walk, "scan.to_batch", &["scan.recorded_changed", "scan.recorded_same"]);
    pg_span::balance(
        walk,
        "scan.folders_taken",
        &[
            "scan.inline_folders",
            "scan.streamed_folders",
            "scan.unreadable_folders",
            "scan.stopped_folders",
            "scan.listing_failed",
        ],
    );
    pg_span::balance(walk, "scan.frames_pushed", &["scan.frames_popped", "scan.frames_dropped", "scan.frames_left"]);
    pg_span::balance(walk, "scan.spilled", &["scan.unspilled", "scan.spill_dropped", "scan.spill_left"]);
}

/// The walk's tallies, owned by its `scan.walk` span (its scope): one handle for each class above, and the flows.
pub(crate) struct WalkTallies {
    /// The batches whose write lock wait was over [`LOCK_WAIT_WARN`] so far (the first are warned).
    lock_waits: Cell<u64>,
    pop: TallyHandle,
    checkpoint: TallyHandle,
    paused: TallyHandle,
    wait_listing: TallyHandle,
    list_here: TallyHandle,
    consume: TallyHandle,
    relist: TallyHandle,
    write_batch: TallyHandle,
    spawn: TallyHandle,
    finish: TallyHandle,
    listing: ListTallies,
    probe: TallyHandle,
    compare: TallyHandle,
    mark_seen: TallyHandle,
    prior_states: TallyHandle,
    relist_mark: TallyHandle,
    renew: TallyHandle,
    volume_probe: TallyHandle,
    check_mount: TallyHandle,
    batch_tx: TallyHandle,
    batch_enter: TallyHandle,
    holds: TallyHandle,
    batch_record: TallyHandle,
    batch_flush: TallyHandle,
    folder: TallyHandle,
    flows: FlowTallies,
    /// The flow `scan.ahead_dropped` (F18), and the pool's drops it has been given so far.
    ahead_dropped: TallyHandle,
    drops_published: Cell<u64>,
}

impl WalkTallies {
    /// The tallies of `walk`, a span declared with `tally_scope = true`.
    pub(crate) fn new(walk: &tracing::Span) -> WalkTallies {
        let handle = |class| pg_span::tally_handle(walk, class);
        WalkTallies {
            lock_waits: Cell::new(0),
            pop: handle(POP),
            checkpoint: handle(CHECKPOINT),
            paused: handle(PAUSED),
            wait_listing: handle(WAIT_LISTING),
            list_here: handle(LIST_HERE),
            consume: handle(CONSUME),
            relist: handle(RELIST),
            write_batch: handle(WRITE_BATCH),
            spawn: handle(SPAWN),
            finish: handle(FINISH),
            listing: ListTallies::new(walk),
            probe: handle(PROBE),
            compare: handle(COMPARE),
            mark_seen: handle(MARK_SEEN),
            prior_states: handle(PRIOR_STATES),
            relist_mark: handle(RELIST_MARK),
            renew: handle(RENEW),
            volume_probe: handle(VOLUME_PROBE),
            check_mount: handle(CHECK_MOUNT),
            batch_tx: handle(BATCH_TX),
            batch_enter: handle(BATCH_ENTER),
            holds: handle(HOLDS),
            batch_record: handle(BATCH_RECORD),
            batch_flush: handle(BATCH_FLUSH),
            folder: handle(FOLDER),
            flows: FlowTallies::new(walk),
            ahead_dropped: handle(AHEAD_DROPPED),
            drops_published: Cell::new(0),
        }
    }

    /// Publishes the pool's drops (`dropped`, its count so far) to the flow `scan.ahead_dropped`: what moved since the
    /// last time (F18). Each window reads the pool's published count (`Pool::dropped`, no lock), the walk's end and a walk
    /// that fails read it under the lock once the pool has stopped ([`DropsAtExit`]), so the flow ends at the pool's own
    /// count however the walk ends. Never down: a count read late is never below one read earlier.
    fn publish_drops(&self, dropped: u64) {
        let moved = dropped.saturating_sub(self.drops_published.get());
        if moved > 0 {
            self.ahead_dropped.add(None, moved);
            self.drops_published.set(dropped);
        }
    }

    /// The exclusive steps of the walk's thread, which partition its time in the walk. The walk's `unaccounted_ms` is its
    /// wall time less these.
    fn steps(&self) -> [&TallyHandle; 10] {
        [
            &self.pop,
            &self.checkpoint,
            &self.paused,
            &self.wait_listing,
            &self.list_here,
            &self.consume,
            &self.relist,
            &self.write_batch,
            &self.spawn,
            &self.finish,
        ]
    }
}

/// The steps the walk times per entry: each a batched tally (a local sum, added to the shared tally every 1,024 entries
/// and when the walk ends), within the per-entry budget (IMPORT_TRACING_PLAN §2.4).
struct PerEntry<'a> {
    probe: pg_span::Batched<'a>,
    list: pg_span::Batched<'a>,
    volume_probe: pg_span::Batched<'a>,
}

impl<'a> PerEntry<'a> {
    fn new(tallies: &'a WalkTallies) -> PerEntry<'a> {
        PerEntry {
            probe: tallies.probe.batched(),
            list: tallies.listing.list.batched(),
            volume_probe: tallies.volume_probe.batched(),
        }
    }

    /// Adds what is held to the shared tallies.
    fn flush(&mut self) {
        self.probe.flush();
        self.list.flush();
        self.volume_probe.flush();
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

/// What the walk hands back at its end ([`Walker::finish`]): its stats and skip list, its batches and the time it was
/// paused (its flow is published by then).
struct WalkEnd {
    stats: ScanStats,
    skipped: Vec<Skip>,
    batches: u64,
    paused: Duration,
}

/// The walk's state across its folders: the catalog's lease, the frames, what it has listed and not yet written, and the
/// tallies. The loop itself is [`walk_leased`].
pub(crate) struct Walker<'a, 'c, L: Listing> {
    lease: &'a mut ScanLease<'c>,
    root: &'a RulePath,
    /// The root's location: what the walk's folders are, as the catalog holds them.
    at: &'a RootAt,
    ctl: &'a Control,
    pool: &'a Pool,
    tallies: &'a WalkTallies,
    /// The disk's answer to whether a place still holds a directory (a move found by the walk).
    holds: &'a mut dyn Holds,
    pacing: Pacing,
    frames: Frames<L::Dir>,
    stats: ScanStats,
    skipped: Vec<Skip>,
    /// The verdict on each device a folder under the root is on, by its identity: one check per mount, not per folder.
    mounts: BTreeMap<u64, std::result::Result<(), RefusedReason>>,
    /// The files this walk has decided (marked seen, or handed to a batch), counted for the gauge `scan.seen_rows`.
    seen_count: SeenCount,
    batch: Batch,
    renewal: Renewal,
    /// The changed files of the streamed folder being relisted, not yet in the batch.
    relisted: Vec<ListedFile>,
    /// The rows of the relisted folder that are unchanged, not yet marked seen in the catalog's set.
    unchanged_rows: Vec<SeenRow>,
    /// The steps timed per entry.
    per_entry: PerEntry<'a>,
    /// The walk's flow so far, and as it was last published.
    flow: FlowCounts,
    published: FlowCounts,
    /// The walk span's live counters: its items (the files) as they are seen.
    live: pg_span::Live,
    /// The files the live counter has been given.
    live_files: u64,
    /// The walk's lister's counts when the walk began.
    dir_base: ListCounts,
    /// The batches written so far.
    batches: u64,
    /// The time the walk was paused (at its checkpoints).
    paused: Duration,
}

impl<'a, 'c, L: Listing> Walker<'a, 'c, L> {
    #[expect(clippy::too_many_arguments, reason = "the walk's state: each part is its own argument")]
    fn new(
        lease: &'a mut ScanLease<'c>,
        (root, at): (&'a RulePath, &'a RootAt),
        ctl: &'a Control,
        pool: &'a Pool,
        tallies: &'a WalkTallies,
        holds: &'a mut dyn Holds,
        pacing: Pacing,
        walk: &tracing::Span,
        dir_base: ListCounts,
    ) -> Walker<'a, 'c, L> {
        let file = lease.file().map(str::to_owned);
        Walker {
            lease,
            root,
            at,
            ctl,
            pool,
            tallies,
            holds,
            pacing,
            frames: Frames::new(pacing.frames_ram, OFFER_WINDOW, file.as_deref()).with_tallies(FrameTallies::new(walk)),
            stats: ScanStats::default(),
            skipped: Vec::new(),
            mounts: BTreeMap::new(),
            seen_count: SeenCount::new(&SEEN_ROWS),
            batch: Batch::default(),
            renewal: Renewal::new(pacing.renew_every),
            relisted: Vec::new(),
            unchanged_rows: Vec::new(),
            per_entry: PerEntry::new(tallies),
            flow: FlowCounts::default(),
            published: FlowCounts::default(),
            live: pg_span::live(walk),
            live_files: 0,
            dir_base,
            batches: 0,
            paused: Duration::ZERO,
        }
    }

    /// Publishes the walk's progress: its flow (with the lister's counts, when the caller can read them, and the
    /// look-ahead's drops), its files to the walk span's live items, and the frames' gauges. At most once per folder, and
    /// every [`CHECK_EVERY`] entries of a relist.
    fn publish(&mut self, lister: Option<ListCounts>) {
        self.flow.files = self.stats.files;
        self.flow.loops = self.stats.loops;
        self.flow.refused_mounts = self.stats.refused_mounts;
        let frames = self.frames.counts();
        self.flow.frames_pushed = frames.pushed;
        self.flow.frames_popped = frames.popped;
        self.flow.frames_dropped = frames.dropped;
        self.flow.spilled = frames.spilled;
        self.flow.unspilled = frames.unspilled;
        self.flow.spill_dropped = frames.spill_dropped;
        self.flow.spills = frames.spills;
        if let Some(counts) = lister {
            self.flow.set_dir(counts, self.dir_base);
        }
        self.tallies.flows.publish(&self.flow, &mut self.published);
        // The look-ahead's drops, as the pool last published them (F18): no lock.
        self.tallies.publish_drops(self.pool.dropped());
        let files = self.stats.files;
        let moved = files.saturating_sub(self.live_files);
        if moved > 0 {
            self.live.items(moved);
            self.live_files = files;
        }
        self.frames.publish();
    }

    /// The walk's checkpoint before each folder, with nothing of the catalog held across a wait: a pause or a stop first
    /// writes the batch built so far, and a pause renews the lease while it lasts (so does a walk held up anywhere, every
    /// `renew_every`, `RENEW_EVERY` in production). A resumed walk wakes the workers, which wait on a pause too. False for
    /// a stop.
    ///
    /// Its time is `scan.checkpoint`, its waits while paused are `scan.paused` (and the walk's `paused_ms`), and the batch
    /// it writes is `scan.write_batch`: each its own exclusive step, none inside another.
    fn checkpoint(&mut self) -> Result<bool> {
        let tallies = self.tallies;
        let paused = {
            let _step = tallies.checkpoint.timer();
            if self.renewal.due() {
                renew(&*self.lease, tallies)?;
                self.renewal.renewed();
            }
            self.ctl.is_paused()
        };
        if paused || self.ctl.stop_requested() {
            self.write_batch()?;
            self.renewal.renewed();
        }
        if paused {
            // The workers waiting for a folder name the pause as their reason from now (F20), not the one they began with.
            self.pool.kick();
        }
        loop {
            let began = Instant::now();
            let decided = self.ctl.checkpoint_within(self.renewal.every);
            let took = began.elapsed();
            if paused || matches!(decided, Checkpoint::Paused) {
                tallies.paused.add(Some(took), 0);
                self.paused = self.paused.saturating_add(took);
                // Not the open folder's time (F21): a folder the user paused in is not slow for it.
                pg_span::unit_paused(took);
            } else {
                tallies.checkpoint.add(Some(took), 0);
            }
            match decided {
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
                    // A pause set after the look above: what is built is written now, not held over the pause, and the
                    // workers are woken to name it (F20).
                    self.pool.kick();
                    self.write_batch()?;
                    {
                        let _step = tallies.checkpoint.timer();
                        renew(&*self.lease, tallies)?;
                    }
                    self.renewal.renewed();
                }
            }
        }
    }

    /// Writes the batch (see [`write_batch`]).
    fn write_batch(&mut self) -> Result<()> {
        let cx = BatchCx { stats: &mut self.stats, flow: &mut self.flow, batches: &mut self.batches };
        write_batch(&mut *self.lease, self.at, &mut self.batch, self.ctl, self.tallies, &mut *self.holds, cx)
    }

    /// After a folder: a full batch is written at the folder's end, and the progress is shown and published (`lister`:
    /// the walk's lister's counts).
    fn after_folder(&mut self, lister: ListCounts) -> Result<()> {
        if self.batch.entries >= self.pacing.batch {
            self.write_batch()?;
            self.renewal.renewed();
        }
        self.ctl.set_done(self.stats.files);
        self.publish(Some(lister));
        Ok(())
    }

    /// A folder the walk could not read, recorded (see [`unreadable`]).
    fn unreadable_folder(&mut self, path: RulePath, error: &io::Error, reason: &'static str) {
        let rules = self.lease.rules();
        unreadable(&mut self.stats, &mut self.skipped, &mut self.batch, rules, self.at, path, error, reason);
    }

    /// Refuses an entry on a device with no stable identity, or one another device holds (the duplicate-serial rule): a
    /// folder is recorded as a refused mount, as one on a refused file system is, and is not walked into; a file is not
    /// listed (counted, `scan.files_unidentified`). The same rule the root's volume meets when it is added and scanned.
    fn refuse_unidentified(&mut self, job: &Job, e: &DirEntry) {
        if e.ext.is_some() {
            self.flow.files_unidentified = self.flow.files_unidentified.saturating_add(1);
            return;
        }
        let rules = self.lease.rules();
        let child = job.path.child(&e.name);
        let reason = RefusedReason::NoStableIdentity;
        self.stats.refused_mounts += 1;
        if self.stats.refused_mount_list.len() < FAILURES_KEPT {
            self.stats.refused_mount_list.push(RefusedMount { mount: child.clone(), reason: reason.clone() });
        }
        if self.stats.refused_mounts <= WARNED_FOLDERS {
            tracing::warn!(
                class = "refused_mount",
                folder = %rules.display(&child),
                reason = %reason,
                "a folder under the library is on a volume with no stable identity: not walked"
            );
        }
        self.skipped.push(Skip { location: self.at.of(&child), reason: SkipReason::RefusedMount });
        self.batch.failed.push((child, FolderFailure::MountRefused, reason.to_string()));
    }

    /// Decides one kept entry of folder `job`, at place `at` of its listing. A folder is pushed as a frame (a child, or
    /// recorded as skipped: a reparse folder, a folder whose name is skipped, a cycle, or a refused mount). A reparse file
    /// is marked seen by its identity. A media file is returned, for the caller to decide: the inline path decides a
    /// folder's together, the relist one at a time. `lister` is given for an entry on another device, whose volume and
    /// mount the walk asks of the platform; the relist passes none for those (it defers them, see [`Walker::relist`]).
    ///
    /// Each outcome is counted in the walk's flow (the parts of `scan.kept`); a media file is a trace record (`scan.file`).
    fn entry(&mut self, mut lister: Option<&mut L>, job: &Job, e: DirEntry, at: u64) -> Result<Option<ListedFile>> {
        let rules = self.lease.rules();
        let other = other_device(&e, job.device);
        // The identity of an entry on another device is the walk's to find, here, in walk order: the same probes and the
        // same decisions a walk with no workers makes.
        let identity = if other {
            match (lister.as_deref_mut(), e.device) {
                (Some(lister), Some(device)) => {
                    let probe = units_of(&rules.join(&job.path.child(&e.name)));
                    let _probe = self.per_entry.volume_probe.timer();
                    lister.volume_of_device(device, &probe)
                }
                _ => return Err(Error::invalid("an entry on another device was met without the lister that finds it")),
            }
        } else {
            Some(job.volume)
        };
        // A device with no stable identity, or one another device holds, is refused (see `refuse_unidentified`).
        let Some(volume) = identity else {
            self.refuse_unidentified(job, &e);
            return Ok(None);
        };
        if e.reparse {
            self.stats.skipped_reparse += 1;
            match e.ext {
                // A reparse folder is not descended into (it may lead anywhere, and its listing may be a download).
                None => {
                    self.flow.reparse_folders = self.flow.reparse_folders.saturating_add(1);
                    let child = job.path.child(&e.name);
                    tracing::trace!(folder = %rules.display(&child), reason = "reparse", "scan skips a folder");
                    self.skipped.push(Skip { location: self.at.of(&child), reason: SkipReason::Reparse });
                }
                // A reparse file keeps its row if it has one: its listing gives no content, so none is queued.
                Some(_) => {
                    self.flow.reparse_files = self.flow.reparse_files.saturating_add(1);
                    self.batch.reparse.push(FileIdentity::new(volume, e.file_id));
                    self.batch.entries += 1;
                }
            }
            return Ok(None);
        }
        let Some(ext) = e.ext else {
            let child = job.path.child(&e.name);
            if skipped_name(rules, e.name.as_bytes()) {
                self.flow.skipped_name = self.flow.skipped_name.saturating_add(1);
                tracing::trace!(folder = %rules.display(&child), reason = "name", "scan skips a folder");
                return Ok(None);
            }
            if job.chain.contains(&(volume, e.file_id)) {
                self.stats.loops += 1;
                tracing::trace!(folder = %rules.display(&child), reason = "loop", "scan skips a folder on its path");
                return Ok(None);
            }
            if other {
                let verdict = match self.mounts.entry(volume) {
                    MapEntry::Occupied(known) => known.get().clone(),
                    MapEntry::Vacant(slot) => {
                        let Some(lister) = lister else {
                            return Err(Error::invalid(
                                "a mount on another device was met without the lister that checks it",
                            ));
                        };
                        let verdict = {
                            let _check = self.tallies.check_mount.timer();
                            lister.check_mount(&units_of(&rules.join(&child)))
                        };
                        slot.fill(verdict.clone());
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
                    self.skipped.push(Skip { location: self.at.of(&child), reason: SkipReason::RefusedMount });
                    self.batch.failed.push((child, FolderFailure::MountRefused, reason.to_string()));
                    return Ok(None);
                }
            }
            // A folder on the folder's device may be listed by a worker: the walk offers it as it pushes it.
            self.frames.push(self.pool, Child::of(job, &e, at, volume, !other))?;
            self.flow.subfolders = self.flow.subfolders.saturating_add(1);
            return Ok(None);
        };
        self.stats.files += 1;
        // One trace record per file, tagged with the folder's unit: the file's reference on its volume.
        pg_span::trace("scan.file", e.file_id);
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

    /// Consumes an inline listing of `job` (its rows read before it, and its entries in listing order): each entry decided,
    /// then the folder's files settled against its rows, all in one step (`scan.consume`).
    fn consume(&mut self, lister: &mut L, job: &Job, listed: Listed) -> Result<()> {
        let Listed { rows, entries, ignored } = listed;
        self.stats.folders += 1;
        let kept_n = count(entries.len());
        self.flow.listed = self.flow.listed.saturating_add(kept_n).saturating_add(ignored);
        self.flow.kept = self.flow.kept.saturating_add(kept_n);
        self.flow.ignored = self.flow.ignored.saturating_add(ignored);
        let tallies = self.tallies;
        let mut consume = tallies.consume.timer();
        consume.items(kept_n);
        let mut candidates = Vec::with_capacity(entries.len());
        for (at, e) in entries.into_iter().enumerate() {
            pg_span::tick();
            let at = count(at);
            if let Some(file) = self.entry(Some(&mut *lister), job, e, at)? {
                candidates.push(file);
            }
        }
        self.settle_inline(job, &rows, candidates)?;
        drop(consume);
        Ok(())
    }

    /// Decides an inline folder's media files against its rows, read before its listing: each name is a link of its file
    /// (two names of one file, hard links, are two links), so an unchanged link is marked seen, and the rest go to the
    /// batch with the prior their link had when the folder's rows were read.
    fn settle_inline(&mut self, job: &Job, rows: &FolderRows, candidates: Vec<ListedFile>) -> Result<()> {
        let tallies = self.tallies;
        let mut unchanged = Vec::new();
        let mut changed: Vec<ListedFile> = Vec::with_capacity(candidates.len());
        let mut compare = tallies.compare.timer();
        compare.items(count(candidates.len()));
        for f in candidates {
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
        self.flow.unchanged = self.flow.unchanged.saturating_add(count(unchanged.len()));
        {
            let mut mark = tallies.mark_seen.timer();
            mark.items(count(unchanged.len()));
            self.lease.mark_seen(&unchanged)?;
        }
        if !changed.is_empty() {
            // The rows the batch compares with: the folder's links, read before the listing, and the others' by identity,
            // read now but none changed since the listing began (`Catalog::prior_states`). The batch, written later,
            // changes only those still so, so a write-back from the folder's listing on is kept.
            let listed: Vec<(FileIdentity, &Name)> = changed.iter().map(|f| (f.identity, &f.name)).collect();
            let priors = {
                let mut prior = tallies.prior_states.timer();
                prior.items(count(listed.len()));
                self.lease.prior_states(rows, &listed)?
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
            self.flow.to_batch = self.flow.to_batch.saturating_add(count(changed.len()));
            self.batch.entries += changed.len();
            self.batch.folders.push(ListedFolder {
                path: job.path.clone(),
                identity: directory_of(job),
                files: changed,
            });
        }
        Ok(())
    }

    /// Decides one media file of a relisted folder: probed against its link (its name's, else its file's) as the
    /// relist's mark allows (`ScanLease::probe`), and either marked seen or queued for the batch. The probe is timed per
    /// entry, batched (`scan.probe`).
    fn settle_one(&mut self, relist: &Relist, mut file: ListedFile) -> Result<()> {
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
            let _probe = self.per_entry.probe.timer();
            self.lease.probe(relist, &scanned)?
        };
        match decided {
            Probe::Unchanged(row) => {
                self.flow.unchanged = self.flow.unchanged.saturating_add(1);
                self.unchanged_rows.push(row);
                if self.unchanged_rows.len() >= MARK_EVERY {
                    self.flush_unchanged()?;
                }
            }
            Probe::Changed { prior } => {
                file.prior = prior;
                self.flow.to_batch = self.flow.to_batch.saturating_add(1);
                self.batch.entries += 1;
                self.relisted.push(file);
            }
        }
        Ok(())
    }

    /// Between two groups of a relist's entries: its changed files go to the batch, and the batch is written if it is
    /// full; a stop or a pause is seen (`checkpoint`); the progress is shown and published. False for a stop.
    fn in_listing(&mut self, job: &Job) -> Result<bool> {
        self.flush_relisted(job);
        let go = self.checkpoint()?;
        if go && self.batch.entries >= self.pacing.batch {
            self.write_batch()?;
            self.renewal.renewed();
        }
        self.ctl.set_done(self.stats.files);
        self.publish(None);
        Ok(go)
    }

    /// Hands the relisted changed files to the batch, as one folder's files.
    fn flush_relisted(&mut self, job: &Job) {
        if self.relisted.is_empty() {
            return;
        }
        let files = std::mem::take(&mut self.relisted);
        self.batch.folders.push(ListedFolder { path: job.path.clone(), identity: directory_of(job), files });
    }

    /// Marks the relisted folder's unchanged rows seen, in the catalog's set.
    fn flush_unchanged(&mut self) -> Result<()> {
        if self.unchanged_rows.is_empty() {
            return Ok(());
        }
        let rows = std::mem::take(&mut self.unchanged_rows);
        let mut mark = self.tallies.mark_seen.timer();
        mark.items(count(rows.len()));
        self.lease.mark_seen(&rows)?;
        Ok(())
    }

    /// Decides one entry of a relist (its place `at` in the listing), past the checkpoint: counted, kept or not, and a kept
    /// one decided ([`Walker::entry`], [`Walker::settle_one`]). An entry on another device is deferred (`halt`), and so is
    /// any failure: the listing then breaks.
    fn relist_entry(
        &mut self,
        job: &Job,
        relist: &Relist,
        at: u64,
        e: Entry<'_>,
        halt: &mut Option<Halt>,
    ) -> ControlFlow<()> {
        self.flow.listed = self.flow.listed.saturating_add(1);
        match kept(e) {
            Kept::NoId => {
                self.flow.no_id = self.flow.no_id.saturating_add(1);
                *halt = Some(Halt::NoId);
                ControlFlow::Break(())
            }
            Kept::Ignored => {
                self.flow.ignored = self.flow.ignored.saturating_add(1);
                ControlFlow::Continue(())
            }
            Kept::Entry(d) => {
                self.flow.kept = self.flow.kept.saturating_add(1);
                if other_device(&d, job.device) {
                    *halt = Some(Halt::Deferred(at, d));
                    return ControlFlow::Break(());
                }
                match self.entry(None, job, d, at) {
                    Ok(Some(file)) => match self.settle_one(relist, file) {
                        Ok(()) => ControlFlow::Continue(()),
                        Err(e) => {
                            *halt = Some(Halt::Failed(e));
                            ControlFlow::Break(())
                        }
                    },
                    Ok(None) => ControlFlow::Continue(()),
                    Err(e) => {
                        *halt = Some(Halt::Failed(e));
                        ControlFlow::Break(())
                    }
                }
            }
        }
    }

    /// Relists the streamed folder `job`: its mark is read, then its entries are streamed through [`Walker::entry`] and
    /// [`Walker::settle_one`] in listing order. An entry on another device is handled with the lister, and the listing
    /// begins again after it (the listing is the same on the second pass, so the entries before it are skipped). Returns
    /// how it ended and the entries it decided.
    ///
    /// The relist is a span of its own (`scan.relist`, debug, with its entries, files, changed and unchanged files, and
    /// restarts), and the walk's step `scan.relist`, closed over each checkpoint inside it (whose batch write,
    /// renewal and pause are their own steps). The listing's own time between entries is `scan.list`, batched per entry.
    ///
    /// A failure after some entries were recorded keeps those rows (the batch takes them), records the folder as
    /// unreadable, and drops the frames the relist pushed (`truncate_to`): nothing below it is walked.
    fn relist(&mut self, lister: &mut L, job: &Job) -> Result<(Relisted, u64)> {
        let rules = self.lease.rules();
        let tallies = self.tallies;
        let shown = rules.display(&job.path);
        let span = pg_span::pg_span!(
            tracing::Level::DEBUG,
            "scan.relist",
            folder = %shown,
            entries = tracing::field::Empty,
            files = tracing::field::Empty,
            changed = tracing::field::Empty,
            unchanged = tracing::field::Empty,
            restarts = tracing::field::Empty
        );
        let entered = span.enter();
        let before = self.flow;
        let files_before = self.stats.files;
        let mut step = Some(tallies.relist.timer());
        let relist = {
            let _mark = tallies.relist_mark.timer();
            self.lease.relist(&self.at.of(&job.path))?
        };
        let mark = self.frames.relist_mark();
        self.stats.folders += 1;
        let mut skip: u64 = 0;
        let mut restarts: u64 = 0;
        let mut entries: u64 = 0;
        let ended = loop {
            let opened = {
                let _open = tallies.listing.open.timer();
                open_folder(lister, rules, &job.path)
            };
            let dir = match opened {
                Ok(dir) => dir,
                Err(e) => break self.relist_failed(job, mark, e, "relist_open", entries)?,
            };
            let mut index: u64 = 0;
            let mut halt: Option<Halt> = None;
            let mut segment: u64 = 0;
            let mut last = Instant::now();
            let flow = {
                let mut visit = |e: Entry<'_>| -> ControlFlow<()> {
                    // The lister's time since the last entry: the listing's own share of the relist.
                    let arrived = Instant::now();
                    self.per_entry.list.add(Some(arrived.saturating_duration_since(last)), 1);
                    let at = index;
                    index = index.saturating_add(1);
                    if at < skip {
                        last = Instant::now();
                        return ControlFlow::Continue(());
                    }
                    pg_span::tick();
                    if (at + 1).is_multiple_of(CHECK_EVERY) {
                        // The relist's step closes over the checkpoint, whose steps are its own.
                        if let Some(mut open) = step.take() {
                            open.add_items(segment);
                        }
                        segment = 0;
                        pg_span::note(&format!("scan.relist {shown} entries {}", at + 1));
                        let go = self.in_listing(job);
                        step = Some(tallies.relist.timer());
                        match go {
                            Ok(true) => {}
                            Ok(false) => {
                                halt = Some(Halt::Stopped);
                                last = Instant::now();
                                return ControlFlow::Break(());
                            }
                            Err(e) => {
                                halt = Some(Halt::Failed(e));
                                last = Instant::now();
                                return ControlFlow::Break(());
                            }
                        }
                    }
                    entries = entries.saturating_add(1);
                    segment = segment.saturating_add(1);
                    let flow = self.relist_entry(job, &relist, at, e, &mut halt);
                    last = Instant::now();
                    flow
                };
                lister.each(&dir, &mut visit)
            };
            if let Some(open) = step.as_mut() {
                open.add_items(segment);
            }
            match (flow, halt.take()) {
                (Err(e), _) => break self.relist_failed(job, mark, e, "relist_list", entries)?,
                (Ok(_), Some(Halt::Failed(e))) => return Err(e),
                (Ok(_), Some(Halt::Stopped)) => {
                    self.flush_relisted(job);
                    self.flush_unchanged()?;
                    break Relisted::Stopped;
                }
                (Ok(_), Some(Halt::NoId)) => {
                    break self.relist_failed(job, mark, no_id_error(), "relist_no_id", entries)?;
                }
                (Ok(_), Some(Halt::Deferred(at, d))) => {
                    if let Some(file) = self.entry(Some(&mut *lister), job, d, at)? {
                        self.settle_one(&relist, file)?;
                    }
                    skip = at.saturating_add(1);
                    restarts = restarts.saturating_add(1);
                    self.flow.relist_restarts = self.flow.relist_restarts.saturating_add(1);
                }
                (Ok(_), None) => {
                    self.flush_relisted(job);
                    self.flush_unchanged()?;
                    break Relisted::Done;
                }
            }
        };
        // The relist is over: a failure truncated to its mark already, and the children it pushed otherwise stay.
        self.frames.end_relist();
        drop(step);
        set_field(&span, "entries", entries);
        set_field(&span, "files", self.stats.files.saturating_sub(files_before));
        set_field(&span, "changed", self.flow.to_batch.saturating_sub(before.to_batch));
        set_field(&span, "unchanged", self.flow.unchanged.saturating_sub(before.unchanged));
        set_field(&span, "restarts", restarts);
        drop(entered);
        Ok((ended, entries))
    }

    /// A relist that failed (its listing, or its folder) after `entries` entries: the rows it recorded stay, the frames it
    /// pushed are dropped, and the folder is recorded as unreadable, with `reason`.
    fn relist_failed(
        &mut self,
        job: &Job,
        mark: RelistMark,
        error: io::Error,
        reason: &'static str,
        entries: u64,
    ) -> Result<Relisted> {
        self.flush_relisted(job);
        self.flush_unchanged()?;
        self.frames.truncate_to(self.pool, mark)?;
        self.flow.relist_failed = self.flow.relist_failed.saturating_add(1);
        self.flow.partial_entries = self.flow.partial_entries.saturating_add(entries);
        self.unreadable_folder(job.path.clone(), &error, reason);
        Ok(Relisted::Done)
    }

    /// Ends the walk's writes: the look-ahead is stopped, the marks and the batch are written, the walk's counts are
    /// logged, and its flow published whole (`lister`: the walk's lister's counts). The walk's stats and skip list, its
    /// flow, its batches and its paused time are returned.
    fn finish(mut self, lister: ListCounts) -> Result<WalkEnd> {
        // The workers take no more folders: what they still list breaks off, and is dropped when it's delivered.
        self.pool.stop();
        {
            let _step = self.tallies.finish.timer();
            self.flush_unchanged()?;
        }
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
        self.flow.frames_left = self.frames.count();
        // The workers' listings dropped to make room for nearer folders, listed again when the walk came near them: the
        // pool's own count, read under its lock now that it has stopped (F18).
        self.tallies.publish_drops(self.pool.lock().dropped);
        self.flow.spill_left = self.frames.spilled_len();
        self.publish(Some(lister));
        self.per_entry.flush();
        Ok(WalkEnd {
            stats: std::mem::take(&mut self.stats),
            skipped: std::mem::take(&mut self.skipped),
            batches: self.batches,
            paused: self.paused,
        })
    }
}

/// Registers the scan's gauges, once per process: the workers' pool depths and the frames' depths, summed over the walks
/// in flight (each walk adds its own and takes it back when it ends).
fn register_gauges() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        pg_span::gauge("scan.pool_pending", || crate::pool::PENDING.get());
        pg_span::gauge("scan.pool_taken", || crate::pool::TAKEN.get());
        pg_span::gauge("scan.pool_held", || crate::pool::HELD.get());
        pg_span::gauge("scan.frames_ram", || crate::frames::RAM_NOW.get());
        pg_span::gauge("scan.frames_spilled", || crate::frames::SPILLED_NOW.get());
    });
}

/// The walk's configuration, logged once at its start (C14): its pacing and the constants it runs with, which the run's
/// figures are read against.
fn log_config(scan_id: i64, pacing: Pacing) {
    tracing::info!(
        scan_id,
        batch = count(pacing.batch),
        renew_every_ms = millis(pacing.renew_every),
        workers = count(pacing.workers),
        frames_ram = count(pacing.frames_ram),
        inline_entries = count(pacing.inline_entries),
        production_batch = count(BATCH),
        production_renew_every_ms = millis(RENEW_EVERY),
        check_every = CHECK_EVERY,
        mark_every = count(MARK_EVERY),
        poll_ms = millis(POLL),
        offer_window = count(OFFER_WINDOW),
        ahead_entries = count(pacing.ahead_entries),
        slow_folder_ms = SLOW_FOLDER_MS,
        slow_batch_ms = millis(SLOW_BATCH),
        lock_wait_warn_ms = millis(LOCK_WAIT_WARN),
        lock_waits_warned = LOCK_WAITS_WARNED,
        long_wait_ms = millis(LONG_WAIT),
        warned_folders = WARNED_FOLDERS,
        scan_lease_secs = pg_catalog::SCAN_LEASE_SECS,
        worker_priority = "below_normal",
        timing = pg_span::timing(),
        "scan.config"
    );
}

/// The walk of the lease's folder, from `start`: the loop over its folders (inline or streamed, see the module docs), the
/// workers spawned as the walk goes (at most `pacing.workers`), then the pairing and the missing marks of a complete walk.
/// `partial` holds what the pairing's batches did, for a walk that fails after them (section 5).
pub(crate) fn walk_leased<L: Listing>(
    lease: &mut ScanLease<'_>,
    start: Start<'_, L::Dir>,
    ctl: &Control,
    lister: &mut L,
    holds: &mut dyn Holds,
    pacing: Pacing,
    partial: &mut Pairing,
) -> Result<ScanStats> {
    let Start { path: root, at, dir: root_dir, device: root_device, volume: root_volume } = start;
    let at = &at;
    let rules = lease.rules();
    let scan_id = lease.id();
    let file = lease.file().map(str::to_owned);
    register_gauges();
    let pool = Pool::new(pacing.ahead_entries);
    std::thread::scope(|scope| -> Result<ScanStats> {
        // The workers' threads, joined last (after the pool's stop below breaks off their listings).
        let mut joiner = Joiner { handles: Vec::new() };
        // However the walk leaves, no worker takes another folder, and a listing still running is dropped when it's
        // delivered.
        let _stop = PoolStop(&pool);
        // The phase ends when this is dropped, however the walk leaves.
        let _phase = ctl.begin(PassPhase::Scan { folder: at.location().clone() }, 0);
        // The walk's span owns its tallies (the steps, the nested steps and the flows), and carries its pacing.
        let walk = pg_span::pg_span!(
            tracing::Level::INFO,
            "scan.walk",
            tally_scope = true,
            folder = %rules.display(root),
            scan_id = scan_id.get(),
            batch = count(pacing.batch),
            renew_every_ms = millis(pacing.renew_every),
            workers = count(pacing.workers),
            frames_ram = count(pacing.frames_ram),
            inline_entries = count(pacing.inline_entries),
            unaccounted_ms = tracing::field::Empty,
            folders = tracing::field::Empty,
            changed = tracing::field::Empty,
            unreadable = tracing::field::Empty,
            refused_mounts = tracing::field::Empty,
            loops = tracing::field::Empty,
            skipped_reparse = tracing::field::Empty,
            batches = tracing::field::Empty,
            lock_waits = tracing::field::Empty,
            complete = tracing::field::Empty
        )
        .entered();
        log_config(scan_id.get(), pacing);
        let tallies = WalkTallies::new(&walk);
        // The look-ahead's drops reach the walk's flow however it leaves (F18), a walk that fails too: before its span.
        let _drops = DropsAtExit { pool: &pool, tallies: &tallies };
        let walk_began = Instant::now();
        let mut walker: Walker<'_, '_, L> =
            Walker::new(lease, (root, at), ctl, &pool, &tallies, holds, pacing, &walk, lister.counts());
        let root_job =
            Job { key: Vec::new(), path: root.clone(), device: root_device, volume: root_volume, chain: Vec::new() };
        walker.frames.push_root(Frame { job: root_job, dir: Some(root_dir), pooled: false });
        let mut complete = true;
        let mut spawned = 0usize;
        let mut ordinal: u64 = 0;
        loop {
            let popped = {
                let _step = tallies.pop.timer();
                walker.frames.pop(&pool)?
            };
            let Some(frame) = popped else { break };
            pg_span::tick();
            // A stop ends the walk here: nothing is marked missing and the scan's `finished` stays NULL. The pairing
            // still runs, on what was seen (tier 1 only: it needs no whole tree).
            if !walker.checkpoint()? {
                complete = false;
                break;
            }
            let Frame { job, dir, pooled } = frame;
            ordinal = ordinal.saturating_add(1);
            // The folder is a unit: reported with its steps when it is slow, named by its mode, entries and path.
            let mode: Cell<&'static str> = Cell::new("listing");
            let entries: Cell<u64> = Cell::new(0);
            let label = || format!("mode={} entries={} path={}", mode.get(), entries.get(), rules.display(&job.path));
            let _unit = tallies.folder.unit(Unit::Folder(ordinal), &label);
            // The folder's unit in the look-ahead is joined to this one (F19), so the trace follows a worker's listing of
            // it to the walk's use of it; a frame never offered says so (an offered one is told in `take`).
            if pg_span::trace_enabled() {
                let listing = listing_unit(&job.key);
                if !pooled {
                    pg_span::trace_unit(AHEAD_NEED, listing, Need::Unpooled.code());
                }
                pg_span::link_units(listing, Unit::Folder(ordinal));
            }
            // The status line shows the folder the walk is on: the one it takes up here.
            ctl.set_scan_folder(at.of(&job.path));
            pg_span::note(&format!("scan.folder {}", rules.display(&job.path)));
            let inline = pacing.inline_entries;
            let outcome = if pooled {
                let taken = {
                    let _wait = tallies.wait_listing.timer();
                    take(&pool, &job.key, &job.path, ctl, &*walker.lease, &mut walker.renewal, &tallies)?
                };
                match taken {
                    Taken::Listed(outcome) => {
                        walker.flow.from_worker = walker.flow.from_worker.saturating_add(1);
                        outcome
                    }
                    Taken::Inline => {
                        walker.flow.listed_by_walk = walker.flow.listed_by_walk.saturating_add(1);
                        let _listing = tallies.list_here.timer();
                        list_here(
                            &*walker.lease,
                            &mut walker.renewal,
                            lister,
                            rules,
                            at,
                            &job,
                            None,
                            inline,
                            ctl,
                            &tallies,
                        )?
                    }
                    Taken::Stopped => {
                        mode.set("stopped");
                        complete = false;
                        break;
                    }
                }
            } else {
                walker.flow.listed_by_walk = walker.flow.listed_by_walk.saturating_add(1);
                let _listing = tallies.list_here.timer();
                list_here(&*walker.lease, &mut walker.renewal, lister, rules, at, &job, dir, inline, ctl, &tallies)?
            };
            walker.flow.folders_taken = walker.flow.folders_taken.saturating_add(1);
            match outcome {
                Outcome::Inline(listed) => {
                    mode.set("inline");
                    entries.set(count(listed.entries.len()).saturating_add(listed.ignored));
                    walker.flow.inline_folders = walker.flow.inline_folders.saturating_add(1);
                    walker.consume(lister, &job, listed)?;
                }
                Outcome::Streamed => {
                    mode.set("streamed");
                    walker.flow.streamed_folders = walker.flow.streamed_folders.saturating_add(1);
                    let (relisted, decided) = walker.relist(lister, &job)?;
                    entries.set(decided);
                    if matches!(relisted, Relisted::Stopped) {
                        complete = false;
                        break;
                    }
                }
                Outcome::Unreadable(e, reason) => {
                    mode.set("unreadable");
                    walker.flow.unreadable_folders = walker.flow.unreadable_folders.saturating_add(1);
                    walker.unreadable_folder(job.path.clone(), &e, reason);
                }
                Outcome::Failed(e) => {
                    walker.flow.listing_failed = walker.flow.listing_failed.saturating_add(1);
                    return Err(e);
                }
                Outcome::Panicked(payload) => {
                    walker.flow.listing_failed = walker.flow.listing_failed.saturating_add(1);
                    std::panic::resume_unwind(payload)
                }
                Outcome::Stopped => {
                    mode.set("stopped");
                    walker.flow.stopped_folders = walker.flow.stopped_folders.saturating_add(1);
                    complete = false;
                    break;
                }
            }
            walker.after_folder(lister.counts())?;
            if spawned < pacing.workers
                && pool.pending_len() > 1
                && let Some(file) = &file
            {
                spawned += 1;
                let _spawn_step = tallies.spawn.timer();
                let cx = WorkerCx {
                    pool: &pool,
                    ctl,
                    file: file.as_str(),
                    rules,
                    at,
                    index: count(spawned),
                    inline,
                    walk: tracing::Span::clone(&walk),
                };
                spawn_worker(scope, cx, lister.fresh(), &mut joiner);
            }
        }
        let WalkEnd { mut stats, skipped, batches, paused } = walker.finish(lister.counts())?;
        walk.items(stats.files);
        walk.paused(paused);
        set_field(&walk, "folders", stats.folders);
        set_field(&walk, "changed", stats.changed);
        set_field(&walk, "unreadable", stats.errors);
        set_field(&walk, "refused_mounts", stats.refused_mounts);
        set_field(&walk, "loops", stats.loops);
        set_field(&walk, "skipped_reparse", stats.skipped_reparse);
        set_field(&walk, "batches", batches);
        set_field(&walk, "lock_waits", tallies.lock_waits.get());
        set_field(&walk, "complete", complete);
        declare_balances(&walk);
        // The walk's time that no step covers: the walk's wall time less the steps that sum to it.
        let covered_ms: f64 = tallies.steps().iter().filter_map(|step| step.totals()).map(|t| t.total_ms).sum();
        let wall_ms = walk_began.elapsed().as_secs_f64() * 1e3;
        set_field(&walk, "unaccounted_ms", (wall_ms - covered_ms).max(0.0));
        drop(walk);
        // The pairing needs the tree looked through for tiers 2 and replacement, so it runs them only on a complete walk,
        // and outside the folders it skipped. Each of its transactions, and the missing marks', holds the lease first, as
        // the batches do: after the folder's removal, none of them writes.
        // What its committed batches did is kept in `partial` first, so a failure here or in the missing marks after it
        // still hands the caller the replaced rows and the temp files (section 5).
        // The pairing stops when the pass is asked to (the stop is asked between its pages, `pair.rs`).
        match lease.pair_after_scan_stoppable(Coverage { complete, skipped: &skipped }, &|| ctl.stop_requested()) {
            Ok(pairing) => *partial = pairing,
            Err(failed) => {
                let failed = *failed;
                *partial = failed.done;
                return Err(failed.error.into());
            }
        }
        if complete {
            // Its last transaction sweeps the folder ledger under `root` and gives the lease back. The scan's row is
            // stamped finished in the scan's teardown (`run::walk_paced`).
            stats.missing = lease.mark_missing(&skipped)?;
            ctl.ledger_changed();
        }
        stats.pairing = std::mem::take(partial);
        stats.complete = complete;
        stats.scan = Some(scan_id);
        Ok(stats)
    })
}

/// The walk's tracing of its look-ahead (IMPORT_TRACING_PLAN F18, F19): the drops published while the walk runs, and the
/// workers' listings in the trace stream.
#[cfg(test)]
mod look_ahead_tracing {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Duration;

    use pg_catalog::{Catalog, Role};
    use pg_jobs::control::Control;
    use pg_model::containers::SetExt as _;
    use pg_model::location::Location;
    use pg_platform::names::units_of;
    use pg_platform::native::PATH_RULES;
    use pg_span::{TraceOp, TraceRecord, Unit};

    use crate::fake::{self, TreeEntry, TreeListing};
    use crate::pace::{Pacing, RENEW_EVERY};
    use crate::pool::AHEAD_ENTRIES;
    use crate::run;
    use crate::stats::ScanStats;

    fn entry(name: &str, folder: bool, file_id: u64) -> TreeEntry {
        TreeEntry {
            name: units_of(name.as_bytes()),
            folder,
            reparse: false,
            file_id,
            size: 1,
            mtime: 1,
            device: None,
            created: None,
        }
    }

    /// `siblings` folders under the root, each with six files and four subfolders (`c0`..`c3`); each subfolder with three
    /// files and two subfolders (`g0`, `g1`) of three files. A sibling's listing gives 10 entries and weighs 11, a
    /// subfolder's 5, the deepest 3.
    fn tree(siblings: u64) -> Vec<(String, Vec<TreeEntry>)> {
        let mut next = 1_000u64;
        let mut id = || {
            next += 1;
            next
        };
        let mut tree = Vec::new();
        let mut root = Vec::new();
        for s in 0..siblings {
            let sibling = format!("s{s}");
            root.push(entry(&sibling, true, id()));
            let mut entries: Vec<TreeEntry> = (0..6).map(|f| entry(&format!("f{f}.jpg"), false, id())).collect();
            for c in 0..4 {
                let child = format!("{sibling}/c{c}");
                entries.push(entry(&format!("c{c}"), true, id()));
                let mut files: Vec<TreeEntry> = (0..3).map(|f| entry(&format!("h{f}.jpg"), false, id())).collect();
                for g in 0..2 {
                    files.push(entry(&format!("g{g}"), true, id()));
                    let deepest = (0..3).map(|f| entry(&format!("k{f}.jpg"), false, id())).collect();
                    tree.push((format!("{child}/g{g}"), deepest));
                }
                tree.push((child, files));
            }
            tree.push((sibling, entries));
        }
        tree.push((String::new(), root));
        tree
    }

    /// The pacing of the tests' walks: batches of 4 entries, `workers` workers, a look-ahead of `ahead_entries`.
    fn pacing(workers: usize, ahead_entries: usize) -> Pacing {
        Pacing { workers, ahead_entries, ..run::pacing_of(4, RENEW_EVERY) }
    }

    /// The walk of `lister`'s tree with `pacing`, into a catalog of its own on disk (the workers need its file).
    fn walk(prefix: &str, lister: &mut TreeListing, pacing: Pacing) -> ScanStats {
        let dir = pg_testkit::run_folder("scratch_scan", prefix).unwrap();
        let path = dir.join("catalog.sqlite");
        let root = PATH_RULES.parse(&fake::path_of(PATH_RULES, "")).unwrap();
        let at = Location::new(1, root.parts.clone());
        {
            let c = Catalog::prepare(&path, pg_catalog::Versions::current(), PATH_RULES).unwrap();
            assert!(c.add_root(&at).unwrap());
        }
        let mut c = Catalog::open(&path, PATH_RULES, Role::Keeper).unwrap();
        let mut holds = lister.holds();
        run::walk_paced(&mut c, &at, &root, &Control::new(), lister, &mut holds, pacing).unwrap()
    }

    /// The flow `scan.ahead_dropped` of the walk the calling thread is in (a worker adopts the walk's span), as its scope
    /// holds it now.
    fn dropped_now() -> Option<u64> {
        let scope = pg_span::scope_of(&tracing::Span::current())?;
        scope.all().into_iter().find(|t| t.class().name == "scan.ahead_dropped").map(|t| t.snapshot().items)
    }

    /// What has happened in a walk, for a listing to wait for: which of its threads go first is then the test's, not the
    /// scheduler's.
    #[derive(Default)]
    struct Happened {
        seen: Mutex<BTreeSet<&'static str>>,
        changed: Condvar,
    }

    impl Happened {
        fn mark(&self, what: &'static str) {
            let new = self.seen.lock().unwrap().insert(what);
            if new {
                self.changed.notify_all();
            }
        }

        fn wait_for(&self, what: &'static str) {
            let seen = self.seen.lock().unwrap();
            let waited = self.changed.wait_timeout_while(seen, Duration::from_secs(60), |seen| !seen.contains(what));
            assert!(!waited.unwrap().1.timed_out(), "the walk never got to: {what}");
        }
    }

    fn on_a_worker() -> bool {
        std::thread::current().name().is_some_and(|name| name.contains("scan-worker"))
    }

    /// The flow `scan.ahead_dropped` (F18) is published as the walk goes, not only at its end. The walk takes folders in
    /// the reverse of their listing's order, so its first sibling is `s19`. That one is made too big to take inline: the
    /// walk lists it itself and offers its subfolders itself. It goes on only once a worker holds the next sibling's
    /// listing (`s18`), which alone fills the look-ahead bound; and it lists its first subfolder (`s19/c3`) only once a
    /// worker has listed another of them, which takes dropping that listing. Read from the walk's scope while the deepest
    /// folders are listed, the flow is above 0 before the walk ends, never goes down, and the walk's end record holds at
    /// least the last reading.
    #[test]
    fn the_look_aheads_drops_are_published_while_the_walk_runs() {
        let mut tree = tree(20);
        let inline = 16;
        for (rel, entries) in &mut tree {
            if rel == "s19" {
                entries.extend((0..10).map(|f| entry(&format!("x{f}.jpg"), false, 900_000 + f)));
            }
        }
        let readings: Arc<Mutex<Vec<u64>>> = Arc::default();
        let happened: Arc<Happened> = Arc::default();
        let mut lister = TreeListing::under(PATH_RULES, 1, &tree);
        let held = Arc::clone(&happened);
        lister = lister.after_listing("s18", move || {
            if on_a_worker() {
                held.mark("a worker listed s18");
            }
        });
        for (rel, _) in &tree {
            let readings = Arc::clone(&readings);
            let happened = Arc::clone(&happened);
            let deepest = rel.matches('/').count() == 2;
            let (first, child_of_first) = (rel == "s19", rel.starts_with("s19/c"));
            let first_child = rel == "s19/c3";
            lister = lister.on_listing(rel, move || {
                if on_a_worker() {
                    if child_of_first {
                        happened.mark("a worker listed a subfolder of s19");
                    }
                } else if first {
                    happened.wait_for("a worker listed s18");
                } else if first_child {
                    happened.wait_for("a worker listed a subfolder of s19");
                }
                if deepest {
                    // Read under the lock, so the readings are in the order they were made, whichever thread made them.
                    let mut readings = readings.lock().unwrap();
                    if let Some(dropped) = dropped_now() {
                        readings.push(dropped);
                    }
                }
            });
        }
        // A sibling weighs 11: the bound it fills alone.
        let paced = Pacing { inline_entries: inline, ..pacing(4, 11) };
        let (stats, records) = pg_testkit::capture_records(|| walk("ahead-dropped-live", &mut lister, paced));
        assert!(stats.complete);
        let readings = readings.lock().unwrap().clone();
        assert!(!readings.is_empty(), "the listings read the walk's flow");
        assert!(readings.windows(2).all(|w| w[0] <= w[1]), "the flow never goes down: {readings:?}");
        let last = readings.last().copied().unwrap_or(0);
        assert!(last > 0, "drops were published before the walk ended: {readings:?}");
        let end = pg_testkit::own_records(&records)
            .into_iter()
            .find(|r| r["kind"] == "end" && r["msg"] == "scan.walk")
            .expect("the walk's end record");
        let total = end["flows"]["scan.ahead_dropped"]["items"].as_u64().expect("the flow in the end record");
        assert!(total >= last, "the end holds every drop published before it: {total} < {last}");
    }

    /// Switches the trace stream off when dropped (a failed test's too), so no thread of another test waits on a ring
    /// that nobody drains.
    struct TraceOn;

    impl Drop for TraceOn {
        fn drop(&mut self) {
            pg_span::set_trace_enabled(false);
        }
    }

    /// The workers' listings reach the trace (F19): each is a unit of its folder's id in the look-ahead
    /// (`scan.worker_folder`), whose steps (its open, rows and listing) are traced on the worker's thread, from two
    /// workers at least, with its outcome and entries; and the walk tells how it found each folder (`scan.ahead_need`) and
    /// links the folder's listing unit to its own.
    #[test]
    fn a_walk_with_workers_traces_their_listings_from_their_threads() {
        let tree = tree(12);
        // The threads that listed a folder as workers, by their OS ids (the trace's).
        let workers: Arc<Mutex<BTreeSet<u64>>> = Arc::default();
        let mut lister = TreeListing::under(PATH_RULES, 1, &tree);
        for (rel, _) in &tree {
            let workers = Arc::clone(&workers);
            lister = lister.on_listing(rel, move || {
                if std::thread::current().name().is_some_and(|name| name.contains("scan-worker")) {
                    workers.lock().unwrap().put(pg_platform::process::current_thread_id());
                    // A listing that takes a moment, so the folders spread over the workers.
                    std::thread::sleep(Duration::from_millis(3));
                }
            });
        }
        let on = TraceOn;
        pg_span::set_trace_enabled(true);
        let stop = Arc::new(AtomicBool::new(false));
        // The drain, on a thread of its own (a draining thread's own records are no-ops): the look-ahead's records, by
        // the thread that wrote them. It drains once more after the stop.
        let drain = {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let mut records: Vec<(u64, TraceRecord)> = Vec::new();
                loop {
                    let last = stop.load(Ordering::SeqCst);
                    pg_span::wait_traces(Duration::from_millis(20));
                    pg_span::drain_traces(&mut |chunk| {
                        for record in chunk.decode() {
                            if matches!(record.unit, Some(Unit::Listing(_))) {
                                records.push((chunk.tid, record));
                            }
                        }
                    });
                    if last {
                        return records;
                    }
                }
            })
        };
        let stats = walk("trace-workers", &mut lister, pacing(4, AHEAD_ENTRIES));
        let walker = pg_platform::process::current_thread_id();
        drop(on);
        stop.store(true, Ordering::SeqCst);
        let records = drain.join().unwrap();
        assert!(stats.complete);

        let names: BTreeMap<u32, &str> = pg_span::trace_names().into_iter().collect();
        let name = |code: u32| names.get(&code).copied().unwrap_or("");
        let workers = workers.lock().unwrap().clone();
        let (records, workers) = (&records, &workers);
        let by_workers = move || records.iter().filter(move |(tid, _)| workers.contains(tid)).map(|(tid, r)| (*tid, r));
        let mut steps: BTreeMap<u64, BTreeSet<&str>> = BTreeMap::new();
        for (tid, r) in by_workers().filter(|(_, r)| r.op == TraceOp::Step) {
            steps.entry(tid).or_default().put(name(r.name));
        }
        assert!(steps.len() >= 2, "worker steps from two threads at least: {steps:?}");
        assert!(
            steps.values().all(|names| names.contains("scan.list") && names.contains("scan.folder_rows")),
            "each worker's listings have their steps: {steps:?}"
        );
        let count =
            |op: TraceOp, wanted: &str| by_workers().filter(|(_, r)| r.op == op && name(r.name) == wanted).count();
        let begun = count(TraceOp::UnitBegin, "scan.worker_folder");
        assert!(begun > 0);
        assert_eq!(begun, count(TraceOp::UnitEnd, "scan.worker_folder"), "each listing's unit closes");
        let outcomes: Vec<u64> = by_workers()
            .filter(|(_, r)| r.op == TraceOp::Event && name(r.name) == "scan.worker_inline")
            .map(|(_, r)| r.value)
            .collect();
        assert_eq!(outcomes.len(), begun, "each listing's outcome, in its unit");
        assert!(
            outcomes.iter().all(|&n| [3, 5, 10].contains(&n)),
            "a listing's entries, a sibling's 10, a subfolder's 5, the deepest's 3: {outcomes:?}"
        );

        // The walk's side, on this thread: one need and one link per folder it took, and the offers it made.
        let walked = |op: TraceOp, wanted: &str| {
            records.iter().filter(|(tid, r)| *tid == walker && r.op == op && name(r.name) == wanted).count()
        };
        assert_eq!(walked(TraceOp::Event, "scan.ahead_need"), tree.len(), "each folder's need");
        assert_eq!(walked(TraceOp::LinkFrom, ""), tree.len(), "each folder's listing unit joined to its unit");
        assert!(walked(TraceOp::Event, "scan.ahead_offer") > 0, "the folders offered");
    }
}
