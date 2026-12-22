//! The window's catalog reads off its thread: the grid's files, the folder tree and the filter bar's counts, a file's details
//! and entries, and the inbox's own reads: a ledger entry's files (or folders) when it is expanded, what Copy puts on the
//! clipboard, and the folder a Reveal opens, so the inbox reads nothing on the window's thread. Three threads run them, each
//! with its own catalog connection (`Lane`): the grid's list, which can take minutes; the tree and the counts, which can
//! take seconds; and the quick reads, which wait behind neither. The list's thread reads a list in parts through a pool of
//! connections of its own besides (`ListPool`, GRID_LOAD_PLAN L5), which it opens at its first list. Each thread runs its
//! requests one at a time, oldest first, and each has a kind of its own, so none cancels another.
//!
//! A `Session` is one client's end of it (the desktop has one). Each of its kinds keeps only its newest request: a
//! request replaces that kind's request not yet started (and goes to the back), so typing in a filter or clicking
//! through folders never queues stale queries, and a stream of one kind never holds back the others. A newer request
//! also cancels the same kind's running one (its result would be dropped anyway): the connection's statements fail
//! until the thread takes the next request (`Catalog::cancel_when`).
//!
//! A request is a read of the catalog and a delivery of its result; the owner delivers it to its own thread. Every
//! request is delivered, as a result or as an error (the connection couldn't be opened, the read failed or panicked),
//! except one cut short by a newer one or by `stop`.

use std::collections::BTreeMap;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;

use pg_catalog::browse::read::pool::ListPool;
use pg_catalog::{Catalog, Role};
use pg_model::details::Details;
use pg_model::facets::Facets;
use pg_model::grid::{Entry, GridPart, GridSplit, ListedGrid};
use pg_model::ids::{FileId, LinkId};
use pg_model::inbox::InboxCounts as Counts;
use pg_model::ledger::{FailedFile, FailedFolder};
use pg_model::location::Location;
use pg_model::notice::LedgerKind;
use pg_model::query::{Query, Sort};
use pg_model::rules::Merged;
use pg_model::tree::FolderTree;
use pg_platform::drive::{Drives as _, Kind as DriveKind, SystemDrives};

use crate::catalogs::Catalogs;
use crate::error::{Error, ReadError, Result};

/// What a request is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// The grid's list of files.
    Grid,
    /// The folder tree.
    Tree,
    /// The facets' counts.
    Facets,
    /// An expanded ledger entry's list ([`Session::failed_files`]).
    FailedFiles,
    /// What the inbox's Copy puts on the clipboard ([`Session::copy_details`]).
    CopyDetails,
    /// The folder a Reveal opens ([`Session::reveal_folder`]).
    RevealFolder,
    /// The grid entries of files whose turns are waiting to be written ([`Session::entries`]).
    Entries,
    /// A file's details, for the status bar and the viewer ([`Session::details`]).
    Details,
}

impl Kind {
    /// The request's name, as the watchdog shows what the reader thread is reading (its note).
    fn label(self) -> &'static str {
        match self {
            Kind::Grid => "grid",
            Kind::Tree => "folder tree",
            Kind::Facets => "facets",
            Kind::FailedFiles => "failed files",
            Kind::CopyDetails => "copy details",
            Kind::RevealFolder => "reveal folder",
            Kind::Entries => "entries",
            Kind::Details => "details",
        }
    }

    /// The thread that runs it.
    fn lane(self) -> Lane {
        match self {
            Kind::Grid => Lane::List,
            Kind::Tree | Kind::Facets => Lane::Browse,
            Kind::FailedFiles | Kind::CopyDetails | Kind::RevealFolder | Kind::Entries | Kind::Details => Lane::Quick,
        }
    }
}

/// The reader's threads. What a request may wait behind is what shares its thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lane {
    /// The grid's list.
    List,
    /// The folder tree and the filter bar's counts.
    Browse,
    /// The reads of a few rows: details, entries, and the inbox's.
    Quick,
}

impl Lane {
    /// The thread's name.
    fn thread(self) -> &'static str {
        match self {
            Lane::List => "reader-list",
            Lane::Browse => "reader-browse",
            Lane::Quick => "reader-quick",
        }
    }

    /// The gauge of the requests that wait for it.
    fn queue(self) -> &'static str {
        match self {
            Lane::List => "reader.list.queue",
            Lane::Browse => "reader.browse.queue",
            Lane::Quick => "reader.quick.queue",
        }
    }
}

/// What a ledger entry lists: a pass's failed files, or the folders the scans couldn't take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FailedItems {
    /// Newest first (`pg_catalog::Catalog::failed_files`).
    Files(Vec<FailedFile>),
    /// Grouped by the library folder that holds them (`pg_catalog::Catalog::failed_folders`).
    Folders(Vec<FailedFolder>),
}

impl FailedItems {
    /// How many failed items there are.
    pub fn len(&self) -> usize {
        match self {
            FailedItems::Files(files) => files.len(),
            FailedItems::Folders(folders) => folders.len(),
        }
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A ledger entry's detail: what it lists (at most the limit asked for) and its counts over all its rows, read together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    /// The ledger the failures are in.
    pub kind: LedgerKind,
    /// The failed items.
    pub items: FailedItems,
    /// How many failed, and how many of them are new.
    pub counts: Counts,
}

/// The detail of `kind`'s ledger, at most `limit` items, new past `seen_to` (the mark the window kept when the inbox
/// opened; `None`: the acknowledgement as it is now).
fn read_failed(c: &Catalog, kind: LedgerKind, limit: usize, seen_to: Option<i64>) -> pg_catalog::Result<Failed> {
    let items = match kind {
        LedgerKind::File(pass) => FailedItems::Files(c.failed_files_since(pass, limit, seen_to)?),
        LedgerKind::ScanFolders => FailedItems::Folders(c.failed_folders_since(limit, seen_to)?),
    };
    let mut ack = c.ledger_ack(kind)?;
    if let Some(seen_to) = seen_to {
        ack.seen_to = seen_to;
    }
    let counts = c.ledger_counts(kind, &ack)?;
    Ok(Failed { kind, items, counts })
}

/// A read this slow is an info record (`reader.slow`), not a debug one.
const SLOW_READ: std::time::Duration = std::time::Duration::from_secs(1);

/// What a streamed grid read delivers (`Session::grid_parts`): a part of the list as it is read, then `Done` once the whole
/// list has been delivered.
#[derive(Clone, Debug, PartialEq)]
pub enum GridStep {
    /// A part of the list, in the list's order.
    Part(GridPart),
    /// The last part has been delivered.
    Done,
}

/// How a read ended, for its record.
fn outcome<T>(result: &Result<T, ReadError>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(ReadError::Catalog(pg_catalog::Error::Interrupted)) => "cut_short",
        Err(_) => "err",
    }
}

/// One read's record: what it was for, how it ended, and how long the catalog took. A read of a second or more is an info
/// record (`reader.slow`): the window waited that long for it.
fn record(kind: Kind, how: &str, took: std::time::Duration) {
    let ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
    if took >= SLOW_READ {
        tracing::info!(?kind, outcome = how, ms, "reader.slow: a read took a second or more");
    } else {
        tracing::debug!(?kind, outcome = how, ms, "a read");
    }
}

/// What a request reads with: its thread's connection (or why there is none), and on the list's thread the connections a list
/// is read through (`ListPool`, GRID_LOAD_PLAN L5), which open at its first list.
pub(crate) struct Reach<'a> {
    catalog: pg_catalog::Result<&'a Catalog, &'a pg_catalog::Error>,
    pool: Option<&'a mut ListPool>,
}

/// A request, given what it reads with.
type Job = Box<dyn FnOnce(Reach<'_>) + Send>;

#[derive(Default)]
struct Slots {
    /// Each session's and kind's waiting request, with its place in line.
    jobs: BTreeMap<(u64, Kind), (u64, Job)>,
    next: u64,
    running: Option<(u64, Kind)>,
    stop: bool,
}

/// One of the reader's threads, with its requests and its connection.
pub(crate) struct Reader {
    slots: Mutex<Slots>,
    wake: Condvar,
    /// Set to cancel the running request; cleared, under `slots`, when the next one is taken.
    cancel: Arc<AtomicBool>,
    catalog_path: PathBuf,
    lane: Lane,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Reader {
    /// Start `lane`'s thread; an error if it can't be started.
    fn start(catalog_path: PathBuf, lane: Lane) -> Result<Arc<Reader>> {
        let reader = Arc::new(Reader {
            slots: Mutex::new(Slots::default()),
            wake: Condvar::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            catalog_path,
            lane,
            thread: Mutex::new(None),
        });
        // The requests waiting (a gauge read on each snapshot): at most one per session and kind, so a count that stays up
        // is a reader that does not keep up.
        let weak = Arc::downgrade(&reader);
        pg_span::gauge(lane.queue(), move || {
            weak.upgrade().map_or(0, |reader| {
                let waiting = reader.slots.lock().unwrap_or_else(PoisonError::into_inner).jobs.len();
                u64::try_from(waiting).unwrap_or(u64::MAX)
            })
        });
        let worker = reader.clone();
        let thread = std::thread::Builder::new()
            .name(lane.thread().into())
            .spawn(move || worker.run())
            .map_err(|e| Error::Failed(format!("can't start the catalog reader: {e}")))?;
        *reader.thread.lock().unwrap_or_else(PoisonError::into_inner) = Some(thread);
        Ok(reader)
    }

    /// Ask the thread to stop: a running query is interrupted, waiting requests are dropped.
    fn ask_stop(&self) {
        {
            let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
            slots.stop = true;
            self.cancel.store(true, Ordering::SeqCst);
        }
        self.wake.notify_one();
    }

    /// Stop the thread (`ask_stop`), and wait for it to end.
    fn stop(&self) {
        self.ask_stop();
        let thread = self.thread.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(thread) = thread
            && thread.join().is_err()
        {
            tracing::error!("a reader thread ended in a panic");
        }
    }

    fn run(&self) {
        let mut catalog: Option<Catalog> = None;
        let mut pool = (self.lane == Lane::List).then(|| self.pool());
        loop {
            let (key, job) = {
                let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
                loop {
                    if slots.stop {
                        return;
                    }
                    let oldest = slots.jobs.iter().min_by_key(|(_, (place, _))| *place).map(|(key, _)| *key);
                    if let Some((key, (_, job))) = oldest.and_then(|key| slots.jobs.remove_entry(&key)) {
                        slots.running = Some(key);
                        self.cancel.store(false, Ordering::SeqCst);
                        break (key, job);
                    }
                    // Nothing to read: the thread waits for the next request, which is idle, not stalled.
                    let _idle = pg_span::idle_for("reader_wait");
                    slots = self.wake.wait(slots).unwrap_or_else(PoisonError::into_inner);
                }
            };
            pg_span::note(key.1.label());
            // Opened by the first request, and again by the next one if that failed.
            let opened = match catalog.take() {
                Some(c) => Ok(c),
                None => {
                    let rules = pg_platform::native::PATH_RULES;
                    Catalog::open_for(&self.catalog_path, rules, Role::Grid, "app.reader").and_then(|mut c| {
                        c.cancel_when(self.cancel.clone())?;
                        Ok(c)
                    })
                }
            };
            job(Reach { catalog: opened.as_ref(), pool: pool.as_mut() });
            // The pages a job read aren't kept for the next: listing the whole library (189,518 files) fills the page cache
            // with 120 MB, which the connection would otherwise hold for as long as the app runs, a second copy of what the
            // file cache holds. Listing it again then takes ~100 ms more (360-430 ms against 210-310 ms, measured on the
            // pinterest catalog). A failure to release them leaves them held, which costs memory and nothing else.
            if let Ok(c) = &opened
                && let Err(e) = c.release_memory()
            {
                tracing::debug!(error = %e, "the catalog's pages were kept (they are not released)");
            }
            if let Some(pool) = &pool
                && let Err(e) = pool.release_memory()
            {
                tracing::debug!(error = %e, "the pool's pages were kept (they are not released)");
            }
            catalog = opened.ok();
            let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
            if slots.running == Some(key) {
                slots.running = None;
            }
        }
    }

    /// The list's pool, stopped by this thread's cancel. Its read-ahead is by the kind of the catalog's drive (LD24), asked
    /// here, off the window's thread: a drive whose kind can't be told reads as a solid one.
    fn pool(&self) -> ListPool {
        let kind = SystemDrives.of(&self.catalog_path).map_or(DriveKind::Unknown, |drive| drive.kind);
        let mut pool = ListPool::new(&self.catalog_path, pg_platform::native::PATH_RULES, kind);
        // Nothing is open yet, so the cancel is only kept: it cannot fail, and a failure is logged all the same.
        if let Err(e) = pool.cancel_when(self.cancel.clone()) {
            tracing::error!(error = %e, "the list's pool can't be cancelled by its thread");
        }
        pool
    }
}

/// The reader's threads together.
#[derive(Clone)]
struct Readers {
    list: Arc<Reader>,
    browse: Arc<Reader>,
    quick: Arc<Reader>,
}

impl Readers {
    /// Start the threads; an error if one can't be started, and then none is left running.
    fn start(catalog_path: &Path) -> Result<Readers> {
        let mut started = Vec::new();
        let mut start = |lane| -> Result<Arc<Reader>> {
            let reader = Reader::start(catalog_path.to_path_buf(), lane).inspect_err(|_| {
                started.iter().for_each(|r: &Arc<Reader>| r.stop());
            })?;
            started.push(reader.clone());
            Ok(reader)
        };
        Ok(Readers { list: start(Lane::List)?, browse: start(Lane::Browse)?, quick: start(Lane::Quick)? })
    }

    /// The thread of `lane`.
    fn of(&self, lane: Lane) -> &Arc<Reader> {
        match lane {
            Lane::List => &self.list,
            Lane::Browse => &self.browse,
            Lane::Quick => &self.quick,
        }
    }

    /// Stop the threads: all are asked first, so the wait is the longest of them and not their sum.
    fn stop(&self) {
        let all = [&self.list, &self.browse, &self.quick];
        all.iter().for_each(|r| r.ask_stop());
        all.iter().for_each(|r| r.stop());
    }
}

/// One client's end of the reads: its requests replace its own waiting requests of a kind, and no other client's.
#[derive(Clone)]
pub struct Session {
    id: u64,
    readers: Readers,
}

impl Session {
    /// A session whose every kind is run by `reader`, so a test can hold them all back with one request.
    #[cfg(test)]
    fn on_one(id: u64, reader: Arc<Reader>) -> Session {
        Session { id, readers: Readers { list: reader.clone(), browse: reader.clone(), quick: reader } }
    }

    /// Run `read` on `kind`'s thread and give `deliver` its result there, replacing this session's `kind` request not
    /// yet started, and interrupting its `kind` request running. `deliver` is not called when the read was cut short (by
    /// a newer one, by `stop`).
    pub(crate) fn submit<T: 'static>(
        &self,
        kind: Kind,
        read: impl FnOnce(&Catalog) -> pg_catalog::Result<T> + Send + 'static,
        deliver: impl FnOnce(Result<T, ReadError>) + Send + 'static,
    ) {
        let job: Job = Box::new(move |reach| {
            let started = std::time::Instant::now();
            let result = match reach.catalog {
                // A panic is logged by the panic hook and reported here; the thread goes on serving the others.
                Ok(c) => pg_jobs::panics::catch(AssertUnwindSafe(|| read(c)))
                    .map_err(|_| ReadError::Panicked)
                    .and_then(|read| read.map_err(ReadError::from)),
                Err(e) => Err(ReadError::Unopened(format!("{e:#}"))),
            };
            // Every read the window asks for (the grid, the tree, the facets, the details) is one record (`record`).
            record(kind, outcome(&result), started.elapsed());
            // A read that the next request (or `stop`) cut short is not delivered. A delivery that panics is logged, and
            // the thread goes on, so the later reads are still served.
            if !matches!(&result, Err(ReadError::Catalog(pg_catalog::Error::Interrupted)))
                && pg_jobs::panics::catch(AssertUnwindSafe(|| deliver(result))).is_err()
            {
                tracing::error!("a read's delivery panicked; the reader goes on");
            }
        });
        self.enqueue(kind, job);
    }

    /// Queue `job` as this session's `kind` request: it replaces the one waiting, and interrupts the one running.
    fn enqueue(&self, kind: Kind, job: Job) {
        let key = (self.id, kind);
        let reader = self.readers.of(kind.lane());
        let mut slots = reader.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let place = slots.next;
        slots.next += 1;
        // The waiting request this one replaces is dropped with its job, unrun: its delivery is never called. That drop
        // is the replacement itself.
        drop(slots.jobs.insert(key, (place, job)));
        if slots.running == Some(key) {
            reader.cancel.store(true, Ordering::SeqCst);
        }
        reader.wake.notify_one();
    }

    /// The folder tree, merged across drives (its kind's newest request, as with `submit`).
    pub fn tree(&self, deliver: impl FnOnce(Result<FolderTree>) + Send + 'static) {
        self.submit(Kind::Tree, pg_catalog::Catalog::folder_tree, move |r| deliver(r.map_err(Error::from)));
    }

    /// The files of `folder` (merged). The empty folder is every file with `recursive`, else the drive roots' own
    /// files. Filtered by `query` and sorted by `sort`: what the grid shows, with the count of the rejected files the
    /// query hides (`ListedGrid::hidden`).
    pub fn grid(
        &self,
        folder: Merged,
        recursive: bool,
        query: Query,
        sort: Sort,
        deliver: impl FnOnce(Result<ListedGrid>) + Send + 'static,
    ) {
        self.submit(
            Kind::Grid,
            move |c| c.listed_grid(&folder, recursive, &query, sort),
            move |r| deliver(r.map_err(Error::from)),
        );
    }

    /// `grid`, in parts: each part of the list is delivered as it is read, then `Done`. On the list's thread the list is read
    /// through its pool of connections (`ListPool::listed_grid_parts`), elsewhere on the thread's connection
    /// (`Catalog::listed_grid_parts`): the same parts. A newer grid request cuts this one short, and nothing more is delivered
    /// for it. A part already delivered by a cut request stays with its window's generation, which the window drops as stale.
    pub fn grid_parts(
        &self,
        folder: Merged,
        recursive: bool,
        query: Query,
        sort: Sort,
        split: GridSplit,
        mut deliver: impl FnMut(Result<GridStep, ReadError>) + Send + 'static,
    ) {
        let job: Job = Box::new(move |reach| {
            let started = std::time::Instant::now();
            let result = match reach.catalog {
                // A panic is caught here (the thread goes on serving the others); a part's delivery that panics is
                // caught with the read, as a read is.
                Ok(c) => pg_jobs::panics::catch(AssertUnwindSafe(|| {
                    let emit = |part| {
                        deliver(Ok(GridStep::Part(part)));
                        true
                    };
                    match reach.pool {
                        Some(pool) => pool.listed_grid_parts(&folder, recursive, &query, sort, split, emit),
                        None => c.listed_grid_parts(&folder, recursive, &query, sort, split, emit),
                    }
                }))
                .map_err(|_| ReadError::Panicked)
                .and_then(|read| read.map_err(ReadError::from)),
                Err(e) => Err(ReadError::Unopened(format!("{e:#}"))),
            };
            record(Kind::Grid, outcome(&result), started.elapsed());
            // A read the next request (or `stop`) cut short is not delivered, as `submit` does.
            let step = result.map(|()| GridStep::Done);
            if !matches!(&step, Err(ReadError::Catalog(pg_catalog::Error::Interrupted)))
                && pg_jobs::panics::catch(AssertUnwindSafe(|| deliver(step))).is_err()
            {
                tracing::error!("a read's delivery panicked; the reader goes on");
            }
        });
        self.enqueue(Kind::Grid, job);
    }

    /// The filter bar's counts: the files of `folder` in all, and the ones `query` matches.
    pub fn facets(
        &self,
        folder: Merged,
        recursive: bool,
        query: Query,
        deliver: impl FnOnce(Result<Facets>) + Send + 'static,
    ) {
        self.submit(
            Kind::Facets,
            move |c| c.facets(&folder, recursive, &query),
            move |r| deliver(r.map_err(Error::from)),
        );
    }

    /// What `kind`'s expanded entry lists, at most `limit`, with its counts (its kind's newest request, as with
    /// `submit`): the list shows "loading" until it is delivered.
    /// New is past `seen_to` (see `read_failed`).
    pub fn failed_files(
        &self,
        kind: LedgerKind,
        limit: usize,
        seen_to: Option<i64>,
        deliver: impl FnOnce(Result<Failed>) + Send + 'static,
    ) {
        self.submit(
            Kind::FailedFiles,
            move |c| read_failed(c, kind, limit, seen_to),
            move |r| deliver(r.map_err(Error::from)),
        );
    }

    /// What the inbox's Copy of `kind`'s entry adds to its words: its files (or folders), at most `limit`. Its own kind,
    /// so a Copy doesn't cancel the expanded list's read, nor that one the Copy.
    pub fn copy_details(
        &self,
        kind: LedgerKind,
        limit: usize,
        seen_to: Option<i64>,
        deliver: impl FnOnce(Result<Failed>) + Send + 'static,
    ) {
        self.submit(
            Kind::CopyDetails,
            move |c| read_failed(c, kind, limit, seen_to),
            move |r| deliver(r.map_err(Error::from)),
        );
    }

    /// The folder of `file_id` where a Reveal opens it, if the library shows the file (present); `None` for one gone or
    /// missing (the front end says the file is no longer in the library). A newer Reveal supersedes it: its delivery is
    /// dropped.
    pub fn reveal_folder(&self, file_id: FileId, deliver: impl FnOnce(Result<Option<Location>>) + Send + 'static) {
        self.submit(
            Kind::RevealFolder,
            move |c| c.present_file_folder(file_id),
            move |r| deliver(r.map_err(Error::from)),
        );
    }

    /// The grid entries of these files, read now in one read (the turns' refresh; its kind's newest request, as with
    /// `submit`). Each entry names its file, so the order is the catalog's.
    pub fn entries(&self, file_ids: Vec<FileId>, deliver: impl FnOnce(Result<Vec<Entry>>) + Send + 'static) {
        self.submit(Kind::Entries, move |c| c.grid_entries(&file_ids), move |r| deliver(r.map_err(Error::from)));
    }

    /// A file's details, read off the window's thread; `None` when the file is gone from the catalog (the status bar's
    /// and the viewer's, which read them off the window's thread). Its kind's newest request, as with `submit`.
    pub fn details(&self, file_id: FileId, deliver: impl FnOnce(Result<Option<Details>>) + Send + 'static) {
        self.submit(Kind::Details, move |c| c.details(file_id), move |r| deliver(r.map_err(Error::from)));
    }
}

/// The catalog reads: the reader threads' session (the grid, the folder tree, the filter bar's counts, a file's
/// details), and the read a front end makes on its own thread (a file's grid entry).
pub struct Reading {
    session: Session,
    catalogs: Arc<Catalogs>,
}

impl Reading {
    /// Start the reader's threads on the catalog at `catalog_path`; an error if one can't be started.
    pub(crate) fn start(catalog_path: &Path, catalogs: Arc<Catalogs>) -> Result<Reading> {
        Ok(Reading { session: Session { id: 1, readers: Readers::start(catalog_path)? }, catalogs })
    }

    /// The catalog reader's session (the front end's one).
    pub fn session(&self) -> Session {
        self.session.clone()
    }

    /// Stop the reader's threads (see [`Readers::stop`]).
    pub(crate) fn stop(&self) {
        self.session.readers.stop();
    }

    /// A grid entry (a file at one of its links) as the catalog has it now; `None` when the link is gone.
    pub fn entry(&self, link: LinkId) -> Result<Option<Entry>> {
        self.catalogs.with_catalog(|c| c.grid_entry(link))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_catalog::fixture::{self, File};
    use pg_catalog::ledger::Failure;
    use pg_model::grid::GridTotals;
    use pg_model::ids::FolderId;
    use pg_model::notice::FilePass;
    use pg_model::turns::Turns;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Duration;

    const THUMBS: LedgerKind = LedgerKind::File(FilePass::Thumbs);

    /// A catalog in a test folder holding files 1 and 2, both with a thumbnail failure, and the folder's path.
    fn catalog(name: &str) -> (PathBuf, PathBuf) {
        let (path, dir, keeper) = catalog_kept(name);
        drop(keeper);
        (path, dir)
    }

    /// `catalog`, with the connection that prepared it kept open, as the app keeps its own: its close would empty the log,
    /// and a list would have no state to share among its connections (LD23).
    fn catalog_kept(name: &str) -> (PathBuf, PathBuf, Catalog) {
        let (dir, layout) = crate::test_support::catalog_home(name);
        let mounts = std::sync::Arc::new(pg_platform::mounts::MountTable::empty(pg_platform::native::PATH_RULES));
        let c = pg_library::open_catalog(&layout, &mounts, &pg_model::progress::Unwatched).unwrap();
        let folder = dir.to_str().unwrap();
        fixture::state::add_scan(&c, 1, folder).unwrap();
        fixture::state::add_folder(&c, 1, folder).unwrap();
        let files = [
            File::new(FileId::new(1), FolderId::new(1), "a.jpg", 10, 0),
            File::new(FileId::new(2), FolderId::new(1), "b.jpg", 10, 0),
        ];
        fixture::insert(&c, &files).unwrap();
        let failure = |id| Failure {
            file_id: FileId::new(id),
            mtime: 0,
            size: 10,
            turns: Turns::NONE,
            error: "x".into(),
            retry: false,
        };
        assert!(c.record_failures(FilePass::Thumbs, &[failure(1), failure(2)], 1).unwrap());
        (layout.catalog_path(), dir, c)
    }

    /// Hold the reader's thread until the sender is dropped (or sends), so the requests made meanwhile wait.
    fn hold(session: &Session) -> Sender<()> {
        let (release, held) = channel::<()>();
        session.submit(
            Kind::Grid,
            move |_| {
                match held.recv() {
                    Ok(()) | Err(_) => {}
                }
                Ok(())
            },
            |_: Result<(), ReadError>| {},
        );
        release
    }

    fn got<T>(deliveries: &Receiver<T>) -> T {
        deliveries.recv_timeout(Duration::from_secs(20)).expect("delivered")
    }

    /// Every request made before this one has been run (the reader runs them oldest first).
    fn settle(session: &Session) {
        let (done, wait) = channel();
        session.submit(Kind::Tree, |_| Ok(()), move |_: Result<(), ReadError>| done.send(()).unwrap());
        got(&wait);
    }

    // A newer request for a ledger's list replaces the waiting one: only the newer is delivered.
    #[test]
    fn a_superseded_failed_files_request_is_not_delivered() {
        let (path, dir) = catalog("reader-failed-superseded");
        let reader = Reader::start(path, Lane::List).unwrap();
        let session = Session::on_one(1, reader.clone());
        let (deliver, deliveries) = channel();
        let release = hold(&session);
        for limit in [1, 10] {
            let deliver = deliver.clone();
            session.failed_files(THUMBS, limit, None, move |r| deliver.send(r.map(|f| f.items.len())).unwrap());
        }
        drop(release);
        assert_eq!(got(&deliveries).unwrap(), 2, "the newer request's limit");
        settle(&session);
        assert!(deliveries.try_recv().is_err(), "the older one is not delivered");
        reader.stop();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A list that is being read holds back no other read but its own kind's, and a slow tree no quick one.
    #[test]
    fn the_other_reads_do_not_wait_for_the_list_nor_the_quick_ones_for_the_tree() {
        let (path, dir) = catalog("reader-lanes");
        let session = Session { id: 1, readers: Readers::start(&path).unwrap() };
        let release_list = hold(&session);
        let (release_tree, held) = channel::<()>();
        let (tree, tree_got) = channel();
        session.submit(
            Kind::Tree,
            move |_| {
                match held.recv() {
                    Ok(()) | Err(_) => {}
                }
                Ok(())
            },
            move |_: Result<(), ReadError>| tree.send(()).unwrap(),
        );
        let (details, details_got) = channel();
        session.details(FileId::new(1), move |r| details.send(r.map(|d| d.is_some())).unwrap());
        assert!(got(&details_got).unwrap(), "the details are read beside the list and the tree");
        drop(release_tree);
        got(&tree_got);
        drop(release_list);
        session.readers.stop();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // The grid in parts: the parts, in order, are the list the one-shot read gives, the totals come once and not with the
    // first part, and `Done` is last. On the list's thread through its pool, and on another thread on its connection.
    #[test]
    fn the_grid_in_parts_is_the_list_then_done() {
        let (path, dir, keeper) = catalog_kept("reader-grid-parts");
        for lane in [Lane::List, Lane::Quick] {
            let reader = Reader::start(path.clone(), lane).unwrap();
            let session = Session::on_one(1, reader.clone());
            let (whole, whole_got) = channel();
            session.grid(Merged::default(), true, Query::default(), Sort::default(), move |r| whole.send(r).unwrap());
            let whole = got(&whole_got).unwrap();
            let (deliver, steps) = channel();
            let split = GridSplit { first: 1, rest: 1 };
            session.grid_parts(Merged::default(), true, Query::default(), Sort::default(), split, move |r| {
                deliver.send(r).unwrap();
            });
            let mut entries = Vec::new();
            let mut parts = 0;
            let mut totals = Vec::new();
            loop {
                match got(&steps).unwrap() {
                    GridStep::Part(part) => {
                        entries.extend(part.entries);
                        totals.extend(part.totals.map(|t| (parts, t)));
                        parts += 1;
                    }
                    GridStep::Done => break,
                }
            }
            assert_eq!(entries, whole.entries, "{lane:?}: the parts, in order, are the list");
            let told = GridTotals { links: 2, hidden: whole.hidden };
            assert!(
                matches!(totals[..], [(at, t)] if at > 0 && t == told),
                "{lane:?}: the totals once, not first: {totals:?}"
            );
            reader.stop();
        }
        drop(keeper);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A delivery that panics is caught where it runs: the reader serves the requests after it.
    #[test]
    fn a_panicking_delivery_does_not_stop_the_reader() {
        let (path, dir) = catalog("reader-panicking-delivery");
        let reader = Reader::start(path, Lane::List).unwrap();
        let session = Session::on_one(1, reader.clone());
        session.tree(|_| panic!("the delivery panics"));
        let (deliver, deliveries) = channel();
        session.failed_files(THUMBS, 10, None, move |r| deliver.send(r.map(|f| f.items.len())).unwrap());
        assert_eq!(got(&deliveries).unwrap(), 2, "the read after the panic is delivered");
        reader.stop();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // The inbox's three kinds don't cancel each other: each is delivered, with what it read. The list's counts are over
    // every row, whatever the limit.
    #[test]
    fn the_inboxs_kinds_dont_cancel_each_other() {
        let (path, dir) = catalog("reader-three-kinds");
        let reader = Reader::start(path, Lane::List).unwrap();
        let session = Session::on_one(1, reader.clone());
        let (failed, failed_got) = channel();
        let (copied, copied_got) = channel();
        let (revealed, revealed_got) = channel();
        let release = hold(&session);
        session.failed_files(THUMBS, 1, None, move |r| failed.send(r).unwrap());
        session.copy_details(THUMBS, 10, None, move |r| copied.send(r).unwrap());
        session.reveal_folder(FileId::new(1), move |r| revealed.send(r).unwrap());
        drop(release);
        let list = got(&failed_got).unwrap();
        assert_eq!((list.kind, list.items.len(), list.counts.total, list.counts.new), (THUMBS, 1, 2, 2));
        let FailedItems::Files(files) = got(&copied_got).unwrap().items else { panic!("files") };
        let mut ids: Vec<i64> = files.iter().map(|f| f.file_id.get()).collect();
        ids.sort_unstable();
        assert_eq!(ids, [1, 2]);
        let folder = got(&revealed_got).unwrap().expect("a present file's folder");
        assert_eq!(Some(folder), files[0].location.split_last().map(|(folder, _)| folder));
        // The scans' ledger is listed by its folders (none here).
        let (folders, folders_got) = channel();
        session.failed_files(LedgerKind::ScanFolders, 10, None, move |r| folders.send(r).unwrap());
        let list = got(&folders_got).unwrap();
        assert!(matches!(list.items, FailedItems::Folders(ref f) if f.is_empty()));
        assert_eq!(list.counts.total, 0);
        reader.stop();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A newer Reveal supersedes the waiting one, whose delivery is dropped; a file the catalog doesn't have is `None`.
    #[test]
    fn a_superseded_reveal_is_dropped() {
        let (path, dir) = catalog("reader-reveal");
        let reader = Reader::start(path, Lane::List).unwrap();
        let session = Session::on_one(1, reader.clone());
        let (deliver, deliveries) = channel();
        let release = hold(&session);
        for file in [1, 99] {
            let deliver = deliver.clone();
            session.reveal_folder(FileId::new(file), move |r| deliver.send((file, r.unwrap())).unwrap());
        }
        drop(release);
        assert_eq!(got(&deliveries), (99, None));
        settle(&session);
        assert!(deliveries.try_recv().is_err());
        reader.stop();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A read that can't be made is delivered as an error, for every kind.
    #[test]
    fn an_error_is_delivered_as_an_error() {
        let dir = pg_testkit::run_folder("scratch_app", "reader-error").unwrap();
        let reader = Reader::start(dir.join("no-such-catalog.sqlite"), Lane::List).unwrap();
        let session = Session::on_one(1, reader.clone());
        let (failed, failed_got) = channel();
        let (copied, copied_got) = channel();
        let (revealed, revealed_got) = channel();
        session.failed_files(THUMBS, 10, None, move |r| failed.send(r.map(|_| ())).unwrap());
        session.copy_details(THUMBS, 10, None, move |r| copied.send(r.map(|_| ())).unwrap());
        session.reveal_folder(FileId::new(1), move |r| revealed.send(r.map(|_| ())).unwrap());
        for result in [got(&failed_got), got(&copied_got), got(&revealed_got)] {
            let e = result.unwrap_err();
            assert!(e.to_string().contains("can't be opened"), "{e}");
        }
        reader.stop();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }
}
