//! The pictures of a search's results. Each result's file is fetched once, from the server it is on, and kept for as long as
//! the search is shown: the grid shows it, and a save writes the same bytes. A file that can't be fetched, that isn't an
//! image this app decodes, or that the user marked unavailable (`Marks`), is dead: the result is taken off the grid
//! (`Poll::dead`), and it is never saved. The
//! files are fetched as the results come in, a few at a time from each server (`pg_yandex::Gate`), so dead links are
//! known before they are shown. A result's size is its file's, as it decodes: one that is kept is reported with its size
//! once (`Poll::sized`), as a dead one is. Yandex's own figures for the sizes are not used (`pg_yandex::OtherSize` says
//! why).
//!
//! A scheduler thread starts the queued fetches as the servers have room for them (it is kicked whenever a slot frees
//! up, by any search), and a request for a result (`get`) joins the same queue at the front and waits for it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use pg_jobs::events::Bus;
use pg_model::analysis::FileHash;
use pg_model::format::Format;
use pg_model::orientation::Orientation;
use pg_model::size::RowHeight;
use pg_model::turns::Turns;
use pg_model::yandex::UnexpectedReason;
use pg_yandex::{Download, Fetcher, Gate, Kick, Permit, ResultUrl, Server, YandexError};

use super::source::SourceError;
use crate::makers::Makers;

/// Decodes at once: the bodies of the results being decoded are the ones in memory, as the old four fetchers allowed.
const DECODERS: usize = 4;

/// Bodies downloaded and not yet decoded, past which no new fetch starts: a bound on the memory of a search whose files
/// come faster than they decode.
const DECODE_BACKLOG: usize = 2 * DECODERS;

/// How long a request waits before it looks again for a free server or a scheduler that has failed.
const WAIT: Duration = Duration::from_millis(200);

/// How long the scheduler waits after a fetch thread could not be started, before it tries again.
const BACKOFF: Duration = Duration::from_millis(250);

/// Panics in a row that end the scheduler for good. A request still fetches its own result without it.
const MAX_PANICS: u32 = 3;

/// Fetches a result's file from the server it is on, holding `permit`, the slot of that server, until the body is read.
/// `cancel` is set when the images are stopped: a fetch that is under way is then cut short, and it ends as
/// [`SourceError::Closed`].
pub trait Fetch: Send + Sync {
    /// The gate whose slots the fetches take. The images subscribe to it, so a freed slot wakes their schedulers.
    fn gate(&self) -> &Arc<Gate>;

    /// Fetches the file at `url`, with the slot of its server. The slot comes back with the file, and the caller releases
    /// it once the body is counted in the decode backlog; a fetch that fails releases it.
    fn fetch(&self, url: &ResultUrl, permit: Permit, cancel: &AtomicBool) -> Result<(Download, Permit), SourceError>;
}

impl Fetch for Fetcher {
    fn gate(&self) -> &Arc<Gate> {
        Fetcher::gate(self)
    }

    fn fetch(&self, url: &ResultUrl, permit: Permit, cancel: &AtomicBool) -> Result<(Download, Permit), SourceError> {
        match self.download(url, permit, cancel) {
            Ok(downloaded) => Ok(downloaded),
            // A download the close cut short is not a file that failed: the caller is told the images are closed.
            Err(_) if cancel.load(Ordering::Relaxed) => Err(SourceError::Closed),
            Err(e) => Err(e.into()),
        }
    }
}

/// Someone waiting for a result without holding a thread for it: [`Images::image_or_wake`] registers one instead of blocking.
/// `wake` is called once, after the table lock is released, on the thread that settled the result, stopped the images or
/// lost the scheduler; it must not block, and it asks again. `cancelled` says the waiter was abandoned: it is read under the
/// table lock, so it must be a cheap atomic read.
pub trait Waiter: Send {
    /// Called once when the result settles, the images stop, or the scheduler fails.
    fn wake(self: Box<Self>);
    /// Whether the waiter has been abandoned (its request was cancelled), so that it can be dropped unwoken.
    fn cancelled(&self) -> bool;
}

/// Makes the grid picture of bytes that are an image this app decodes, with the image's size; the reason when they are
/// not. The app's is `grid_picture`, with its makers and the panel's row height.
pub type Check = Arc<dyn Fn(&[u8]) -> Result<Picture, &'static str> + Send + Sync>;

/// What [`Check`] makes of a file: its grid picture, the size of the image the file is, whether it is an animation, and
/// the EXIF orientation its tag holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// The picture made for the grid.
    pub grid: Vec<u8>,
    /// The image's size, upright, as its bytes decode (width, height), in pixels.
    pub size: (u32, u32),
    /// Whether the file holds more than one frame (an animation), from its container.
    pub animated: bool,
    /// The EXIF orientation the file's tag holds (1 when it holds none).
    pub orientation: Orientation,
}

/// A result's file, kept: the file as Yandex's host gave it (what a save writes, and what the preview plays), its format
/// (a save's extension), its grid picture (a JPEG as high as the panel's rows, which the grid shows), its size, whether it
/// is an animation and its EXIF orientation.
#[derive(Debug)]
pub struct Fetched {
    /// The downloaded file.
    pub file: Download,
    /// The hash of the file's bytes (`FileHash::of`), which the marks are kept by.
    pub hash: FileHash,
    /// Its format.
    pub format: Format,
    /// The picture made for the grid.
    pub grid: Vec<u8>,
    /// The image's size, upright, as the file decodes (width, height), in pixels.
    pub size: (u32, u32),
    /// Whether the file is an animation.
    pub animated: bool,
    /// The EXIF orientation the file's tag holds.
    pub orientation: Orientation,
}

impl AsRef<[u8]> for Fetched {
    /// The file's bytes, as the host gave them: the animation player plays them without a copy.
    fn as_ref(&self) -> &[u8] {
        &self.file.bytes
    }
}

/// The hashes of the pictures marked unavailable, shared by every search: a result whose file is one of them is dead as it
/// comes in (its file is not decoded), and the results on the grid with one are taken off it (`Images::mark`).
///
/// There are two kinds of mark. The committed list (`bundled`: `committed_hashes`) is always in force, and nothing unmarks
/// it. The user's own marks (`user`) are kept as files in the marks folder (`dir`): one file per picture, named by its hash
/// and its format's extension, with the picture's own bytes, so the pictures can be reviewed there. A start lists the folder
/// once (`open`) and reads only the names; a check of a result's file is then a lookup in memory. `clear` unmarks the user's
/// marks by removing their files. A committed hash the user marks again is not a user mark, so no file is kept for it.
#[derive(Default)]
pub struct Marks {
    /// The folder the user's marks are kept in; `None` when they are kept in memory only (`new`).
    dir: Option<PathBuf>,
    user: Mutex<BTreeSet<FileHash>>,
    bundled: BTreeSet<FileHash>,
}

impl Marks {
    /// The user's marks `user` are, and the committed list `bundled` is, kept in memory only. A user hash that the list has
    /// too is not kept as a user mark.
    pub fn new(user: impl IntoIterator<Item = FileHash>, bundled: impl IntoIterator<Item = FileHash>) -> Marks {
        let bundled: BTreeSet<FileHash> = bundled.into_iter().collect();
        let user = user.into_iter().filter(|hash| !bundled.contains(hash)).collect();
        Marks { dir: None, user: Mutex::new(user), bundled }
    }

    /// The marks the folder `dir` holds, with the committed list `bundled`: one user mark per file whose name is a hash
    /// (`hash_of_name`). A folder that is missing holds none. One that cannot be read is logged and holds none, and the
    /// folder stays the one marks are kept in, so a mark made later reports its own failure if the folder is still broken.
    pub fn open(dir: PathBuf, bundled: impl IntoIterator<Item = FileHash>) -> Marks {
        let bundled: BTreeSet<FileHash> = bundled.into_iter().collect();
        let user = match fs::read_dir(&dir) {
            Ok(entries) => entries
                .filter_map(Result::ok)
                .filter_map(|entry| hash_of_name(&entry.file_name()))
                .filter(|hash| !bundled.contains(hash))
                .collect(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => BTreeSet::new(),
            Err(e) => {
                tracing::warn!("the marked pictures in {} are not read, so none is marked: {e}", dir.display());
                BTreeSet::new()
            }
        };
        Marks { dir: Some(dir), user: Mutex::new(user), bundled }
    }

    /// The folder the user's marks are kept in, `None` when they are kept in memory only.
    pub fn folder(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    fn contains(&self, hash: &FileHash) -> bool {
        self.bundled.contains(hash) || self.set().contains(hash)
    }

    /// Marks the picture `picture`: a result whose file it is, from now on, is dead. With a folder, the picture's file is
    /// kept there first, and it is marked only once the file is in: when it cannot be kept, the error is returned and
    /// nothing is marked. A hash the committed list has is already marked, so nothing is kept for it and it is not a user
    /// mark.
    pub fn insert(&self, picture: &Fetched) -> io::Result<()> {
        if self.bundled.contains(&picture.hash) {
            return Ok(());
        }
        if let Some(dir) = &self.dir {
            save_file(dir, picture)?;
        }
        self.set().extend([picture.hash]);
        Ok(())
    }

    /// The folder the user's marks are kept in; `None` when they are kept in memory only (`new`).
    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Unmarks every user mark: each one's file is removed from the marks folder. The committed list stays. A file that
    /// cannot be removed stays marked (it is still in the folder, where a start would read it as a mark), and the failure
    /// is logged.
    pub fn clear(&self) {
        let mut user = self.set();
        let Some(dir) = &self.dir else {
            user.clear();
            return;
        };
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                user.clear();
                return;
            }
            Err(e) => {
                tracing::warn!("the marked pictures in {} are not read, so they stay marked: {e}", dir.display());
                return;
            }
        };
        let mut stuck = BTreeSet::new();
        for entry in entries.filter_map(Result::ok) {
            let Some(hash) = hash_of_name(&entry.file_name()) else { continue };
            if !user.contains(&hash) {
                continue;
            }
            if let Err(e) = fs::remove_file(entry.path()) {
                tracing::warn!("the marked picture {} is not removed, so it stays marked: {e}", entry.path().display());
                stuck.extend([hash]);
            }
        }
        *user = stuck;
    }

    /// The user's marked hashes, in order (not the committed list's).
    pub fn hashes(&self) -> Vec<FileHash> {
        self.set().iter().copied().collect()
    }

    /// How many pictures the user marked (the committed list's are not counted: `clear` does not unmark them).
    pub fn count(&self) -> usize {
        self.set().len()
    }

    fn set(&self) -> MutexGuard<'_, BTreeSet<FileHash>> {
        self.user.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The hash a marks file's name holds: the text before its first `.`, when that is a hash (`<hash>.<extension>`). A name
/// without one is no mark: a file that is not a picture's (`notes.txt`), or a hidden one such as a partial write, whose
/// name begins with `.`.
fn hash_of_name(name: &OsStr) -> Option<FileHash> {
    FileHash::from_hex(name.to_str()?.split('.').next()?)
}

/// Keeps the picture's file in `dir` as `<hash>.<extension>`. It is written under a hidden partial name first, which is no
/// mark, and renamed into place once whole; a write that fails leaves no partial file.
fn save_file(dir: &Path, picture: &Fetched) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let name = format!("{}.{}", picture.hash.to_hex(), picture.format.extension());
    let partial = dir.join(format!(".{name}.part"));
    let written = fs::write(&partial, &picture.file.bytes).and_then(|()| fs::rename(&partial, dir.join(&name)));
    if written.is_err()
        && let Err(e) = fs::remove_file(&partial)
        && e.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(error = %e, file = %partial.display(), "a partial file couldn't be removed");
    }
    written
}

/// The committed list of unavailable pictures, one hash per line (`unavailable.txt`): a blank line or a `#` line is
/// skipped, and so is a line that is no hash. The tests check that every line is one.
const COMMITTED: &str = include_str!("unavailable.txt");

/// The hashes of the committed list, in the file's order.
pub fn committed_hashes() -> Vec<FileHash> {
    COMMITTED
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(FileHash::from_hex)
        .collect()
}

/// A result whose file came in: its id, its image's size, upright (width, height), in pixels, whether it is an
/// animation, and its EXIF orientation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Measured {
    /// The result's id (`Hit::id`).
    pub id: u64,
    /// The size of the image its file is.
    pub size: (u32, u32),
    /// Whether its file is an animation.
    pub animated: bool,
    /// The EXIF orientation its file's tag holds.
    pub orientation: Orientation,
}

/// Where a result's file is. The default is only the placeholder that an insert into `Table::slots` overwrites at once.
#[derive(Default)]
enum State {
    /// Waiting for a server to have room for it.
    #[default]
    Queued,
    /// Being fetched now, by the scheduler or by a request that asked for it.
    Fetching,
    Ready(Arc<Fetched>),
    Dead(SourceError),
}

#[derive(Default)]
struct Slot {
    /// The address the file is at, when it is one the app fetches. A result without one is dead from the start.
    url: Option<ResultUrl>,
    state: State,
}

/// Whether the scheduler thread has been started, and whether it has failed for good.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Scheduler {
    #[default]
    NotStarted,
    Running,
    /// It could not be started, or panicked too often: requests fetch their own results, and nothing else is started.
    Failed,
}

#[derive(Default)]
struct Table {
    slots: BTreeMap<u64, Slot>,
    /// The results waiting for their server to have room, in order.
    queue: VecDeque<u64>,
    /// The dead results, until `take_dead` reports them.
    dead: Vec<u64>,
    /// The waiters of [`Images::image_or_wake`], by result id: each is woken once, when its result settles.
    waiters: BTreeMap<u64, Vec<Box<dyn Waiter>>>,
    /// The results kept, with their sizes, until `take_sized` reports them.
    sized: Vec<Measured>,
    /// Set by [`Images::stop`]: nothing new is fetched, and a request for a file that is not kept gets `Closed`.
    stopped: bool,
    /// Bodies downloaded and not yet decoded.
    undecoded: usize,
    scheduler: Scheduler,
}

/// A fetch that has its slot: the result, its address and the permit of its server.
struct Job {
    id: u64,
    url: ResultUrl,
    permit: Permit,
}

/// What a pass of the scheduler did, for the scheduler (and for a request, which may need its own job back).
struct Pumped {
    /// A fetch thread could not be started: the scheduler pauses before it tries again.
    spawn_failed: bool,
    /// The job of the request that asked for the pass, when its fetch thread could not be started: the request fetches
    /// it itself, holding its slot.
    want_job: Option<Job>,
}

/// Which thread a spawn is for, so a test can make one kind fail and not the other.
#[derive(Clone, Copy, Debug)]
pub enum ThreadKind {
    /// The scheduler of an images set.
    Scheduler,
    /// A fetch of one result.
    Fetch,
}

/// How the images start their threads: [`thread::Builder`] in the app, a stand-in in the tests that make one fail.
type Spawner = Box<dyn Fn(ThreadKind, &str, Box<dyn FnOnce() + Send>) -> io::Result<()> + Send + Sync>;

fn thread_spawner() -> Spawner {
    Box::new(|_kind: ThreadKind, name: &str, work: Box<dyn FnOnce() + Send>| {
        thread::Builder::new().name(name.to_string()).spawn(work).map(drop)
    })
}

/// The files of one search's results, by result id.
pub struct Images {
    table: Mutex<Table>,
    /// Signalled when a file leaves `Fetching`, and when the scheduler fails.
    settled: Condvar,
    fetch: Arc<dyn Fetch>,
    check: Check,
    changes: Arc<Bus<()>>,
    /// The pictures the user marked unavailable: a file that is one of them is dead.
    marks: Arc<Marks>,
    /// Set by [`Images::stop`]: the fetches under way are cut short (`Fetch::fetch`), and the decodes waiting end.
    cancel: AtomicBool,
    /// Woken when a slot frees up, when a decode ends, and when a request queues a result.
    kick: Arc<Kick>,
    decoders: Decoders,
    spawn: Spawner,
    backoff: Duration,
}

/// The decodes running at once: a counting semaphore whose waiters can be cut short by the close.
#[derive(Default)]
struct Decoders {
    busy: Mutex<usize>,
    freed: Condvar,
}

/// A decode's place among the [`DECODERS`]: given back when it is dropped.
struct DecodeSlot<'a> {
    decoders: &'a Decoders,
}

fn lock(table: &Mutex<Table>) -> MutexGuard<'_, Table> {
    table.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_busy(busy: &Mutex<usize>) -> MutexGuard<'_, usize> {
    busy.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Decoders {
    /// A place among the decodes, waited for while all are taken. Ends as `Closed` when `cancel` is set, which is checked
    /// under the lock before each wait; [`Decoders::wake`] is how a waiter already asleep learns of it.
    fn enter(&self, cancel: &AtomicBool) -> Result<DecodeSlot<'_>, SourceError> {
        let mut busy = lock_busy(&self.busy);
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(SourceError::Closed);
            }
            if *busy < DECODERS {
                *busy += 1;
                return Ok(DecodeSlot { decoders: self });
            }
            busy = self.freed.wait(busy).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Wakes every waiter so that each checks the cancel flag. Takes the lock first, as [`pg_yandex::Gate::wake`] does.
    fn wake(&self) {
        let _busy = lock_busy(&self.busy);
        self.freed.notify_all();
    }
}

impl Drop for DecodeSlot<'_> {
    fn drop(&mut self) {
        {
            let mut busy = lock_busy(&self.decoders.busy);
            *busy = busy.saturating_sub(1);
        }
        self.decoders.freed.notify_one();
    }
}

/// A body downloaded and not yet decoded: counted while it is held, and the scheduler is kicked when it is decoded, since
/// the scheduler may have stopped fetching for the backlog.
struct Backlog<'a> {
    images: &'a Images,
}

impl<'a> Backlog<'a> {
    fn enter(images: &'a Images) -> Backlog<'a> {
        lock(&images.table).undecoded += 1;
        Backlog { images }
    }
}

impl Drop for Backlog<'_> {
    fn drop(&mut self) {
        {
            let mut t = lock(&self.images.table);
            t.undecoded = t.undecoded.saturating_sub(1);
        }
        self.images.kick.kick();
    }
}

/// A queued job whose fetch thread has not been started yet. If the pass that is starting it unwinds first, the job goes
/// back to the queue, so no slot is left `Fetching` with no thread.
struct Unstarted<'a> {
    images: &'a Images,
    cell: Arc<Mutex<Option<Job>>>,
    armed: bool,
}

impl Drop for Unstarted<'_> {
    fn drop(&mut self) {
        if self.armed
            && let Some(job) = take_job(&self.cell)
        {
            self.images.requeue(job);
        }
    }
}

/// The job in a cell, taken out of it: the cell is shared with the thread that runs the job, and whichever takes it first
/// runs it.
fn take_job(cell: &Mutex<Option<Job>>) -> Option<Job> {
    cell.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// The error of an address the app does not fetch.
fn not_web_address() -> SourceError {
    SourceError::Yandex(YandexError::Unexpected(UnexpectedReason::NotWebAddress))
}

/// Marks a result dead, with its reason, and reports it as dead.
fn kill(t: &mut Table, id: u64, error: SourceError) {
    *t.slots.entry(id).or_default() = Slot { url: None, state: State::Dead(error) };
    t.dead.push(id);
}

/// Takes every waiter out of the table, to be woken after the lock is released.
fn drain_waiters(t: &mut Table) -> Vec<Box<dyn Waiter>> {
    std::mem::take(&mut t.waiters).into_values().flatten().collect()
}

/// Wakes each waiter under a catch, so that one that panics does not strand the rest. A panic is reported, not swallowed.
fn wake_all(waiters: Vec<Box<dyn Waiter>>) {
    for waiter in waiters {
        if pg_jobs::panics::catch(AssertUnwindSafe(move || waiter.wake())).is_err() {
            pg_platform::diag::failure("yandex_waiter_panicked", "a waiter for a Yandex picture panicked");
        }
    }
}

/// Takes the result `id` out of the queue at `pos`, where the caller found it under the same lock. The removal is of `id`:
/// anything else there is a bug, which is logged.
fn take_queued(queue: &mut VecDeque<u64>, pos: usize, id: u64) {
    if queue.remove(pos) != Some(id) {
        tracing::error!(id, pos, "a queued result was not at the place it was found");
    }
}

/// Moves a queued result to the front of the queue: the next one to start, once its server has room.
fn promote(t: &mut Table, id: u64) {
    if let Some(pos) = t.queue.iter().position(|&queued| queued == id) {
        take_queued(&mut t.queue, pos, id);
    }
    t.queue.push_front(id);
}

impl Images {
    /// The files of a search, fetched with `fetch` and checked with `check`. Each dead result, and each kept one (with
    /// its size), is announced on `changes`.
    pub fn new(fetch: Arc<dyn Fetch>, check: Check, changes: Arc<Bus<()>>, marks: Arc<Marks>) -> Arc<Images> {
        Self::with_spawner(fetch, check, changes, marks, thread_spawner())
    }

    /// [`Images::new`], with the threads started by `spawn`.
    fn with_spawner(
        fetch: Arc<dyn Fetch>,
        check: Check,
        changes: Arc<Bus<()>>,
        marks: Arc<Marks>,
        spawn: Spawner,
    ) -> Arc<Images> {
        let kick = Kick::new();
        fetch.gate().subscribe(Arc::downgrade(&kick));
        Arc::new(Images {
            table: Mutex::default(),
            settled: Condvar::new(),
            fetch,
            check,
            changes,
            marks,
            cancel: AtomicBool::new(false),
            kick,
            decoders: Decoders::default(),
            spawn,
            backoff: BACKOFF,
        })
    }

    /// Queues the results `(id, url)` for fetching, and starts the scheduler, which starts them as their servers have
    /// room. A result whose address is not one the app fetches is dead from the start. A result no fetch reaches is
    /// fetched when it is asked for ([`Images::get`]).
    pub fn prefetch(self: &Arc<Self>, results: Vec<(u64, String)>) {
        let mut died = false;
        {
            let mut t = lock(&self.table);
            for (id, text) in results {
                match ResultUrl::parse(&text) {
                    Some(url) => {
                        *t.slots.entry(id).or_default() = Slot { url: Some(url), state: State::Queued };
                        t.queue.push_back(id);
                    }
                    None => {
                        kill(&mut t, id, not_web_address());
                        died = true;
                    }
                }
            }
        }
        if died {
            self.changes.publish(());
        }
        self.ensure_scheduler();
        self.kick.kick();
    }

    /// Starts the scheduler thread, once: never after the images are stopped, and not again after it has failed.
    fn ensure_scheduler(self: &Arc<Self>) {
        {
            let mut t = lock(&self.table);
            if t.stopped || t.scheduler != Scheduler::NotStarted {
                return;
            }
            t.scheduler = Scheduler::Running;
        }
        let images = Arc::downgrade(self);
        let kick = Arc::clone(&self.kick);
        let started =
            (self.spawn)(ThreadKind::Scheduler, "yandex-sched", Box::new(move || scheduler_loop(images, kick)));
        if let Err(e) = started {
            pg_platform::diag::failure("scheduler_not_started", &e.to_string());
            lock(&self.table).scheduler = Scheduler::Failed;
            self.settled.notify_all();
            self.wake_waiters();
        }
    }

    /// Nothing new is fetched from now on: the scheduler ends, and a request for a file that is not kept gets
    /// [`SourceError::Closed`] at once. A download under way is cut short between its reads (`Fetch::fetch`). No thread
    /// is joined: a caller is not held up by a download. Every waiter is woken, and its re-ask gets `Closed`.
    pub fn stop(&self) {
        let woken = {
            let mut t = lock(&self.table);
            t.stopped = true;
            drain_waiters(&mut t)
        };
        self.cancel.store(true, Ordering::Relaxed);
        self.fetch.gate().wake();
        self.decoders.wake();
        self.kick.close();
        self.settled.notify_all();
        wake_all(woken);
    }

    /// Wakes every waiter, each of which asks again: for when the scheduler has stopped or cannot start fetch threads, so
    /// that nothing is left waiting on a fetch that will not start.
    fn wake_waiters(&self) {
        let woken = drain_waiters(&mut lock(&self.table));
        wake_all(woken);
    }

    /// How many results the search has (all of them, not only those still kept).
    pub fn count(&self) -> usize {
        lock(&self.table).slots.len()
    }

    /// The next result that can start: the first queued one whose server has a free slot, which takes that slot. A
    /// result whose server is full keeps its place, and so do the others of that server. `None` when nothing can start,
    /// the images are stopped, or the decodes are backed up. Lock order: the table, then the gate's.
    fn next_queued(&self) -> Option<Job> {
        let mut t = lock(&self.table);
        if t.stopped || t.undecoded >= DECODE_BACKLOG {
            return None;
        }
        let gate = self.fetch.gate();
        // A server refused in this scan is not asked again, so a scan costs one gate call per distinct server.
        let mut refused: BTreeSet<Server> = BTreeSet::new();
        let mut i = 0;
        loop {
            let &id = t.queue.get(i)?;
            let candidate = match t.slots.get(&id) {
                Some(Slot { url: Some(url), state: State::Queued }) => Some((url.server().clone(), url.clone())),
                _ => None,
            };
            // A result that is no longer queued (it was fetched, or died) leaves the queue.
            let Some((server, url)) = candidate else {
                take_queued(&mut t.queue, i, id);
                continue;
            };
            if refused.contains(&server) {
                i += 1;
                continue;
            }
            match gate.try_acquire(&server) {
                Some(permit) => {
                    take_queued(&mut t.queue, i, id);
                    if let Some(slot) = t.slots.get_mut(&id) {
                        slot.state = State::Fetching;
                    }
                    return Some(Job { id, url, permit });
                }
                None => {
                    refused.extend([server]);
                    i += 1;
                }
            }
        }
    }

    /// A request's own result, taken out of the queue when its server has room, whatever its place in the queue. Used when
    /// the pass that a request runs could not start a fetch thread, so the request does not depend on the queue's order.
    fn claim(&self, id: u64) -> Option<Job> {
        let mut t = lock(&self.table);
        if t.stopped {
            return None;
        }
        let (server, url) = match t.slots.get(&id) {
            Some(Slot { url: Some(url), state: State::Queued }) => (url.server().clone(), url.clone()),
            _ => return None,
        };
        let permit = self.fetch.gate().try_acquire(&server)?;
        if let Some(pos) = t.queue.iter().position(|&queued| queued == id) {
            take_queued(&mut t.queue, pos, id);
        }
        if let Some(slot) = t.slots.get_mut(&id) {
            slot.state = State::Fetching;
        }
        Some(Job { id, url, permit })
    }

    /// One pass of the scheduler, or of a request that waits for its own result: starts every job that can start. A
    /// fetch thread that cannot be started gives its job back, and the pass stops (`spawn_failed`); the job of `want`, the
    /// result the request waits for, goes back to the request instead, which fetches it on its own thread.
    fn pump(self: &Arc<Self>, want: Option<u64>) -> Pumped {
        let mut pumped = Pumped { spawn_failed: false, want_job: None };
        while let Some(job) = self.next_queued() {
            let cell: Arc<Mutex<Option<Job>>> = Arc::new(Mutex::new(Some(job)));
            let mut unstarted = Unstarted { images: self, cell: Arc::clone(&cell), armed: true };
            let images = Arc::clone(self);
            let thread_cell = Arc::clone(&cell);
            let work: Box<dyn FnOnce() + Send> = Box::new(move || {
                if let Some(job) = take_job(&thread_cell) {
                    images.run(job);
                }
            });
            let started = (self.spawn)(ThreadKind::Fetch, "yandex-fetch", work);
            unstarted.armed = false;
            if let Err(e) = started {
                pg_platform::diag::failure("fetch_thread_not_started", &e.to_string());
                pumped.spawn_failed = true;
                if let Some(job) = take_job(&cell) {
                    if want == Some(job.id) {
                        pumped.want_job = Some(job);
                    } else {
                        self.requeue(job);
                    }
                }
                break;
            }
        }
        pumped
    }

    /// Gives a job that did not start back to the front of the queue, and its slot back to its server.
    fn requeue(&self, job: Job) {
        let Job { id, permit, .. } = job;
        {
            let mut t = lock(&self.table);
            if let Some(slot) = t.slots.get_mut(&id) {
                slot.state = State::Queued;
            }
            t.queue.push_front(id);
        }
        drop(permit);
    }

    /// Fetches the file of a job and keeps its outcome. Runs on a fetch thread, or on a request's own thread when the
    /// fetch thread could not start.
    fn run(&self, job: Job) {
        let Job { id, url, permit } = job;
        let outcome = self.fetch_caught(&url, permit);
        self.settle(id, outcome);
    }

    /// The file at `url`, fetched with `permit`, and kept only when the app decodes it: a format the model knows, which the
    /// check makes a grid picture of. A decode waits for one of the [`DECODERS`], and the body counts as backlog until it
    /// is decoded.
    fn fetch_checked(&self, url: &ResultUrl, permit: Permit) -> Result<Arc<Fetched>, SourceError> {
        let (file, permit) = self.fetch.fetch(url, permit, &self.cancel)?;
        let hash = FileHash::of(&file.bytes);
        // A picture the user marked is not decoded at all.
        if self.marks.contains(&hash) {
            return Err(SourceError::Marked);
        }
        let _backlog = Backlog::enter(self);
        // Only now: a scheduler that finds this slot free finds the body counted, so no fetch starts past the backlog.
        drop(permit);
        let _decode = self.decoders.enter(&self.cancel)?;
        let format = file.format.ok_or(SourceError::Undecodable("not a format this app knows"))?;
        let Picture { grid, size, animated, orientation } =
            (self.check)(&file.bytes).map_err(SourceError::Undecodable)?;
        Ok(Arc::new(Fetched { file, hash, format, grid, size, animated, orientation }))
    }

    /// [`Images::fetch_checked`], where a panic (the decoder's, on a malformed file) ends the result as dead: a result
    /// left in `Fetching` would hold up every caller that waits for it.
    fn fetch_caught(&self, url: &ResultUrl, permit: Permit) -> Result<Arc<Fetched>, SourceError> {
        match pg_jobs::panics::catch(AssertUnwindSafe(|| self.fetch_checked(url, permit))) {
            Ok(outcome) => outcome,
            Err(_) => Err(SourceError::Undecodable("the decoder stopped on this file")),
        }
    }

    /// Keeps the outcome of a fetch: its file and its size, or the death of the result. Either is announced on
    /// `changes`.
    fn settle(&self, id: u64, outcome: Result<Arc<Fetched>, SourceError>) {
        let woken = {
            let mut t = lock(&self.table);
            // A picture marked while its file was being decoded is dead too: the mark is checked again at the end.
            let outcome = outcome.and_then(|fetched| {
                if self.marks.contains(&fetched.hash) { Err(SourceError::Marked) } else { Ok(fetched) }
            });
            let state = match outcome {
                Ok(fetched) => {
                    t.sized.push(Measured {
                        id,
                        size: fetched.size,
                        animated: fetched.animated,
                        orientation: fetched.orientation,
                    });
                    State::Ready(fetched)
                }
                // Cut short by the close: the file is neither kept nor dead, and nothing is fetched for it any more.
                Err(SourceError::Closed) => State::Queued,
                Err(error) => {
                    t.dead.push(id);
                    State::Dead(error)
                }
            };
            if let Some(slot) = t.slots.get_mut(&id) {
                slot.state = state;
            }
            // Taken under the same lock as the state, so a waiter registered after this sees the settled state instead.
            t.waiters.remove(&id).unwrap_or_default()
        };
        self.settled.notify_all();
        self.changes.publish(());
        wake_all(woken);
    }

    /// The file of the result `id`, which is at `url`: kept when it is in, waited for when it is being fetched, and queued
    /// at the front otherwise, to be fetched as soon as its server has room. A dead result is an error. The caller waits
    /// only while the images are open: once they are stopped ([`Images::stop`]) it gets [`SourceError::Closed`] at once.
    pub fn get(self: &Arc<Self>, id: u64, url: &str) -> Result<Arc<Fetched>, SourceError> {
        self.request(id, ResultUrl::parse(url))
    }

    /// [`Images::get`], with the address already read (`None` when it is not one the app fetches).
    fn request(self: &Arc<Self>, id: u64, url: Option<ResultUrl>) -> Result<Arc<Fetched>, SourceError> {
        let mut died = false;
        {
            let mut t = lock(&self.table);
            let seen = match t.slots.get(&id) {
                Some(slot) => match &slot.state {
                    State::Ready(fetched) => Seen::Ready(fetched.clone()),
                    State::Dead(error) => Seen::Dead(error.clone()),
                    State::Queued => Seen::Queued,
                    State::Fetching => Seen::Fetching,
                },
                None => Seen::Unknown,
            };
            match seen {
                Seen::Ready(fetched) => return Ok(fetched),
                Seen::Dead(error) => return Err(error),
                _ if t.stopped => return Err(SourceError::Closed),
                Seen::Queued => promote(&mut t, id),
                Seen::Fetching => {}
                Seen::Unknown => match url {
                    Some(url) => {
                        *t.slots.entry(id).or_default() = Slot { url: Some(url), state: State::Queued };
                        t.queue.push_front(id);
                    }
                    None => {
                        kill(&mut t, id, not_web_address());
                        died = true;
                    }
                },
            }
        }
        if died {
            self.changes.publish(());
            return Err(not_web_address());
        }
        self.ensure_scheduler();
        self.kick.kick();
        self.await_result(id)
    }

    /// Waits for the result `id` to be kept or dead. While it is still queued, this thread starts what can start, itself
    /// (`pump`), so a request never depends on the scheduler: a failed scheduler, or fetch threads that cannot start, only
    /// slow it down. The result's own job, when its thread could not start, is run here, holding its slot.
    fn await_result(self: &Arc<Self>, id: u64) -> Result<Arc<Fetched>, SourceError> {
        loop {
            let queued = {
                let t = lock(&self.table);
                match t.slots.get(&id).map(|slot| &slot.state) {
                    Some(State::Ready(fetched)) => return Ok(fetched.clone()),
                    Some(State::Dead(error)) => return Err(error.clone()),
                    _ if t.stopped => return Err(SourceError::Closed),
                    Some(State::Queued) => true,
                    _ => false,
                }
            };
            if queued {
                let pumped = self.pump(Some(id));
                if let Some(job) = pumped.want_job {
                    self.run(job);
                } else if pumped.spawn_failed
                    && let Some(job) = self.claim(id)
                {
                    // Another result's fetch thread could not start, which stopped the pass before this one's turn.
                    self.run(job);
                }
            }
            let t = lock(&self.table);
            // The pause is the wait itself: the lock it returns is let go at once.
            drop(self.settled.wait_timeout(t, WAIT).unwrap_or_else(PoisonError::into_inner));
        }
    }

    /// The file of the result `id` if it is kept, and `None` otherwise. Never waits: unlike [`Images::get`] it starts no
    /// fetch and waits for none, so a player's thread can take it without a download holding it up.
    pub fn kept(&self, id: u64) -> Option<Arc<Fetched>> {
        match lock(&self.table).slots.get(&id).map(|slot| &slot.state) {
            Some(State::Ready(fetched)) => Some(fetched.clone()),
            _ => None,
        }
    }

    /// The file of the result `id`, at the address it was queued with. An id that no search has is an error.
    pub fn get_known(self: &Arc<Self>, id: u64) -> Result<Arc<Fetched>, SourceError> {
        let known = lock(&self.table).slots.get(&id).map(|slot| slot.url.clone());
        match known {
            Some(url) => self.request(id, url),
            None => Err(SourceError::NoSearch),
        }
    }

    /// The file of the result `id` for a waiter, without blocking the calling thread. `Some` is the answer (the file if it is
    /// kept, or why it is not), and no waiter is registered. `None` means `waiter` is registered: it is woken exactly once,
    /// when the result settles, the images stop, or the scheduler fails, and it asks again then. An id no search has is
    /// `NoSearch`, as in [`Images::get_known`]. The check and the registration share one lock, so a result that settles
    /// between the two cannot be missed. The request's own job is started here too (`pump`), so it never depends on the
    /// scheduler's thread.
    pub fn image_or_wake(
        self: &Arc<Self>,
        id: u64,
        waiter: Box<dyn Waiter>,
    ) -> Option<Result<Arc<Fetched>, SourceError>> {
        let stale = {
            let mut t = lock(&self.table);
            let seen = match t.slots.get(&id) {
                Some(slot) => match &slot.state {
                    State::Ready(fetched) => Seen::Ready(fetched.clone()),
                    State::Dead(error) => Seen::Dead(error.clone()),
                    State::Queued => Seen::Queued,
                    State::Fetching => Seen::Fetching,
                },
                None => Seen::Unknown,
            };
            match seen {
                Seen::Ready(fetched) => return Some(Ok(fetched)),
                Seen::Dead(error) => return Some(Err(error)),
                Seen::Unknown => return Some(Err(SourceError::NoSearch)),
                _ if t.stopped => return Some(Err(SourceError::Closed)),
                Seen::Queued => promote(&mut t, id),
                Seen::Fetching => {}
            }
            // A waiter whose request was cancelled is dropped here, so a tile scrolled away and back does not pile up waiters.
            let waiting = t.waiters.entry(id).or_default();
            let (live, stale): (Vec<_>, Vec<_>) = std::mem::take(waiting).into_iter().partition(|w| !w.cancelled());
            *waiting = live;
            waiting.push(waiter);
            stale
        };
        drop(stale);
        self.ensure_scheduler();
        self.kick.kick();
        // The request's own job, when no fetch thread can start, runs here: it settles the result, which wakes this waiter.
        let pumped = self.pump(Some(id));
        if let Some(job) = pumped.want_job {
            self.run(job);
        } else if pumped.spawn_failed
            && let Some(job) = self.claim(id)
        {
            self.run(job);
        }
        None
    }

    /// The results that died since the last call, each once.
    pub fn take_dead(&self) -> Vec<u64> {
        std::mem::take(&mut lock(&self.table).dead)
    }

    /// The results whose files came in since the last call, with their sizes, each once.
    pub fn take_sized(&self) -> Vec<Measured> {
        std::mem::take(&mut lock(&self.table).sized)
    }

    /// The results on the grid whose files are `hash` die now: they are reported dead (`take_dead`), so they come off the
    /// grid as the others that died do. The results still being fetched or decoded are caught as they come in.
    pub fn mark(&self, hash: FileHash) {
        let died = {
            let mut t = lock(&self.table);
            let ids: Vec<u64> = t
                .slots
                .iter()
                .filter(|(_, slot)| matches!(&slot.state, State::Ready(fetched) if fetched.hash == hash))
                .map(|(id, _)| *id)
                .collect();
            for id in &ids {
                if let Some(slot) = t.slots.get_mut(id) {
                    slot.state = State::Dead(SourceError::Marked);
                }
            }
            t.dead.extend(&ids);
            ids.len()
        };
        if died > 0 {
            self.changes.publish(());
        }
    }
}

impl Drop for Images {
    /// Ends the scheduler: it holds only a weak reference, so it would otherwise wait for a kick that never comes.
    fn drop(&mut self) {
        self.kick.close();
        let woken = drain_waiters(self.table.get_mut().unwrap_or_else(PoisonError::into_inner));
        wake_all(woken);
    }
}

/// What a request finds for its result, copied out of the table before it acts.
enum Seen {
    Ready(Arc<Fetched>),
    Dead(SourceError),
    Queued,
    Fetching,
    Unknown,
}

/// The scheduler's loop: waits to be kicked, then starts what can start. A pass that panics is logged by the panic hook
/// and the loop goes on; [`MAX_PANICS`] in a row end it, as `Failed`. It ends when the images are stopped or dropped.
fn scheduler_loop(images: Weak<Images>, kick: Arc<Kick>) {
    let mut panics: u32 = 0;
    loop {
        kick.wait();
        let Some(images) = images.upgrade() else { return };
        if lock(&images.table).stopped {
            return;
        }
        match pg_jobs::panics::catch(AssertUnwindSafe(|| images.pump(None))) {
            Ok(pumped) => {
                panics = 0;
                if pumped.spawn_failed {
                    // The backoff, then a retry: the kick is set again, so the wait below returns at once, and the waiters
                    // ask again (each one's own job is started by its request, if no thread can start).
                    kick.pause(images.backoff);
                    images.wake_waiters();
                    kick.kick();
                }
            }
            Err(_) => {
                panics = panics.saturating_add(1);
                if panics >= MAX_PANICS {
                    pg_platform::diag::failure(
                        "scheduler_stopped_by_panics",
                        &format!("{MAX_PANICS} passes in a row panicked; the fetch scheduler stops"),
                    );
                    lock(&images.table).scheduler = Scheduler::Failed;
                    images.settled.notify_all();
                    images.wake_waiters();
                    return;
                }
            }
        }
    }
}

/// The grid picture of `bytes`, an image this app decodes: a JPEG `height` px high (the panel's rows), made by the
/// gallery's thumbnail pipeline with one of the app's makers, and the image's upright size as the decode read it. The
/// reason when the bytes are not such an image.
pub(crate) fn grid_picture(makers: &Makers, bytes: &[u8], height: RowHeight) -> Result<Picture, &'static str> {
    let Some(format) = Format::sniff(bytes) else {
        return Err("the file is not a picture");
    };
    // The row's height in pixels, as the maker takes it.
    let px = pg_model::num::index(height.get());
    let made = makers
        .with_maker(|maker| maker.make_sized(bytes, px, Turns::NONE).map_err(|_| "the picture does not decode"))
        .map_err(|_| "no maker")?;
    made.map(|(grid, size)| Picture {
        grid,
        size,
        animated: pg_render::player::animated(bytes, format),
        orientation: pg_render::display::orientation_of(bytes),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use pg_model::format::Format;
    use pg_yandex::PER_SERVER;

    use super::*;

    /// A fetch that serves `body` for every URL except those in `fail`, and counts the fetches. Its gate is its own.
    struct Counting {
        calls: Mutex<usize>,
        fail: Vec<&'static str>,
        gate: Arc<Gate>,
    }

    impl Fetch for Counting {
        fn gate(&self) -> &Arc<Gate> {
            &self.gate
        }

        fn fetch(
            &self,
            url: &ResultUrl,
            permit: Permit,
            _cancel: &AtomicBool,
        ) -> Result<(Download, Permit), SourceError> {
            *self.calls.lock().unwrap_or_else(PoisonError::into_inner) += 1;
            if self.fail.contains(&url.original()) {
                return Err(YandexError::FileStatus(404).into());
            }
            Ok((Download { bytes: b"picture".to_vec(), format: Some(Format::Jpeg) }, permit))
        }
    }

    fn counting(fail: Vec<&'static str>) -> Arc<Counting> {
        Arc::new(Counting { calls: Mutex::new(0), fail, gate: Gate::new(PER_SERVER) })
    }

    /// The check that makes every file a picture of 810×1080: a `Check`, which is what the images take.
    fn accepting() -> Check {
        Arc::new(|_| {
            Ok(Picture {
                grid: b"grid".to_vec(),
                size: (810, 1080),
                animated: false,
                orientation: Orientation::UPRIGHT,
            })
        })
    }

    /// A fetch that holds its download until `release` gives it: the download of a result a player waits for.
    struct Blocked {
        gate: Arc<Gate>,
        release: Mutex<mpsc::Receiver<()>>,
    }

    impl Fetch for Blocked {
        fn gate(&self) -> &Arc<Gate> {
            &self.gate
        }

        fn fetch(
            &self,
            _url: &ResultUrl,
            permit: Permit,
            _cancel: &AtomicBool,
        ) -> Result<(Download, Permit), SourceError> {
            let release = self.release.lock().unwrap_or_else(PoisonError::into_inner);
            match release.recv() {
                Ok(()) | Err(_) => {}
            }
            Ok((Download { bytes: b"picture".to_vec(), format: Some(Format::Jpeg) }, permit))
        }
    }

    // A player's loader reads what is kept, and never waits: while a download is under way, `kept` answers at once
    // (None), and once the file is in it answers with it.
    #[test]
    fn kept_never_waits_for_a_download() {
        let (release, held) = mpsc::channel();
        let fetch = Arc::new(Blocked { gate: Gate::new(PER_SERVER), release: Mutex::new(held) });
        let images = images(fetch, accepting());
        let url = "https://a.example/1.jpg";
        let fetching = {
            let images = images.clone();
            thread::spawn(move || images.get(1, url))
        };
        thread::sleep(Duration::from_millis(50));
        let (answer, answered) = mpsc::channel();
        let probe = {
            let images = images.clone();
            thread::spawn(move || answer.send(images.kept(1).is_none()))
        };
        assert_eq!(
            answered.recv_timeout(Duration::from_secs(5)),
            Ok(true),
            "kept answers at once, with nothing kept, while the download runs"
        );
        probe.join().unwrap().unwrap();
        release.send(()).unwrap();
        let fetched = fetching.join().unwrap().unwrap();
        assert_eq!(fetched.size, (810, 1080), "the picture the check accepted is the one fetched");
        assert!(images.kept(1).is_some(), "once the file is in, kept has it");
    }

    /// The check that refuses every file: a `Check`, which is what the images take.
    fn rejecting() -> Check {
        Arc::new(|_| Err("no"))
    }

    fn changes() -> Arc<Bus<()>> {
        Arc::new(Bus::new(16))
    }

    fn images(fetch: Arc<dyn Fetch>, check: Check) -> Arc<Images> {
        Images::new(fetch, check, changes(), Arc::default())
    }

    /// A picture the user marked is dead as it comes in: it is not kept, and it is reported dead, not sized.
    #[test]
    fn a_marked_picture_is_dead_as_it_comes_in() {
        let marks = Arc::new(Marks::new([FileHash::of(b"picture")], []));
        let images = Images::new(counting(vec![]), accepting(), changes(), marks);
        assert!(matches!(images.get(1, "https://a.example/1.jpg"), Err(SourceError::Marked)));
        assert_eq!(images.take_dead(), vec![1]);
        assert!(images.take_sized().is_empty());
    }

    /// Marking a picture on the grid takes every kept result of its file off it (reported dead, once), and a result of
    /// that file that is fetched later is dead too.
    #[test]
    fn marking_a_picture_takes_its_kept_results_off_the_grid() {
        let marks: Arc<Marks> = Arc::default();
        let images = Images::new(counting(vec![]), accepting(), changes(), marks.clone());
        assert!(images.get(1, "https://a.example/1.jpg").is_ok());
        assert!(images.get(2, "https://b.example/2.jpg").is_ok());
        let picture = images.get_known(1).unwrap();
        let hash = picture.hash;
        marks.insert(&picture).unwrap();
        images.mark(hash);
        assert_eq!(images.take_dead(), vec![1, 2]);
        assert!(matches!(images.get_known(1), Err(SourceError::Marked)));
        assert!(images.kept(2).is_none());
        assert!(matches!(images.get(3, "https://c.example/3.jpg"), Err(SourceError::Marked)));
    }

    /// Every line of the committed list that is neither blank nor a `#` comment is a hash, and none is listed twice.
    #[test]
    fn every_line_of_the_committed_list_is_a_hash() {
        let lines = COMMITTED.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')).count();
        let hashes = committed_hashes();
        assert!(!hashes.is_empty());
        assert_eq!(hashes.len(), lines, "a line of unavailable.txt is no hash");
        assert_eq!(hashes.iter().collect::<BTreeSet<_>>().len(), hashes.len(), "a hash is listed twice");
    }

    /// A picture of `bytes`, as a result's file comes in: the file is the bytes as a JPEG.
    fn fetched(bytes: &[u8]) -> Fetched {
        Fetched {
            file: Download { bytes: bytes.to_vec(), format: Some(Format::Jpeg) },
            hash: FileHash::of(bytes),
            format: Format::Jpeg,
            grid: Vec::new(),
            size: (1, 1),
            animated: false,
            orientation: Orientation::UPRIGHT,
        }
    }

    /// A committed hash is dead in every search though the user never marked it, and no user action unmarks it: `insert`
    /// does not make it a user mark, and `clear` leaves it.
    #[test]
    fn the_committed_list_is_marked_and_no_user_action_unmarks_it() {
        let committed = FileHash::of(b"picture");
        let marks = Arc::new(Marks::new([], [committed]));
        let images = Images::new(counting(vec![]), accepting(), changes(), marks.clone());
        assert!(matches!(images.get(1, "https://a.example/1.jpg"), Err(SourceError::Marked)));
        marks.insert(&fetched(b"picture")).unwrap();
        marks.clear();
        assert!(marks.contains(&committed));
        assert_eq!(marks.count(), 0);
        assert!(marks.hashes().is_empty());
    }

    /// The user's marks are what `hashes` and `count` report and what `clear` unmarks; a user hash the committed list has
    /// is not one of them.
    #[test]
    fn the_user_marks_are_kept_and_cleared_apart_from_the_committed_list() {
        let (committed, user) = (FileHash::of(b"committed"), FileHash::of(b"user"));
        let marks = Marks::new([user, committed], [committed]);
        assert_eq!(marks.hashes(), vec![user]);
        assert_eq!(marks.count(), 1);
        marks.clear();
        assert!(!marks.contains(&user));
        assert!(marks.contains(&committed));
    }

    /// A mark is a file in the marks folder, named by its hash and its extension, with the picture's bytes. A start that
    /// opens the folder again has the same marks, read from the names alone: a file whose name is no hash is no mark.
    #[test]
    fn a_mark_is_a_file_named_by_its_hash_and_a_new_start_has_it() {
        let dir = pg_testkit::run_folder("scratch_app", "marks-files").unwrap();
        let picture = fetched(b"picture");
        let marks = Marks::open(dir.clone(), []);
        marks.insert(&picture).unwrap();
        let name = format!("{}.jpg", picture.hash.to_hex());
        assert_eq!(fs::read(dir.join(&name)).unwrap(), b"picture");
        fs::write(dir.join("notes.txt"), b"not a mark").unwrap();
        fs::write(dir.join(format!(".{name}.part")), b"cut short").unwrap();
        let reopened = Marks::open(dir, []);
        assert_eq!(reopened.hashes(), vec![picture.hash]);
        assert_eq!(reopened.count(), 1);
    }

    /// Unmarking removes the user's marks' files and nothing else; a committed hash has no file, and stays marked.
    #[test]
    fn clear_removes_the_marks_files_and_keeps_the_committed_list() {
        let dir = pg_testkit::run_folder("scratch_app", "marks-clear").unwrap();
        let (user, committed) = (fetched(b"user"), fetched(b"committed"));
        let marks = Marks::open(dir.clone(), [committed.hash]);
        marks.insert(&user).unwrap();
        marks.insert(&committed).unwrap();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "only the user's picture is kept");
        marks.clear();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        assert!(marks.contains(&committed.hash));
        assert_eq!(Marks::open(dir, [committed.hash]).count(), 0);
    }

    /// A mark whose file cannot be kept is not made: the error comes back, and the picture stays unmarked.
    #[test]
    fn a_mark_that_cannot_be_kept_is_not_made() {
        let dir = pg_testkit::run_folder("scratch_app", "marks-fail").unwrap();
        let blocker = dir.join("unavailable");
        fs::write(&blocker, b"a file, where the folder should be").unwrap();
        let marks = Marks::open(blocker, []);
        let picture = fetched(b"picture");
        assert!(marks.insert(&picture).is_err());
        assert!(!marks.contains(&picture.hash));
        assert_eq!(marks.count(), 0);
    }

    /// Bytes that are no picture make no grid picture.
    #[test]
    fn a_file_that_is_no_picture_makes_no_grid_picture() {
        assert_eq!(
            grid_picture(&Makers::new(), b"not a picture at all", RowHeight::DEFAULT),
            Err("the file is not a picture")
        );
    }

    /// A result fetched in the background is kept: asking for it again fetches nothing.
    #[test]
    fn a_result_is_fetched_once_and_kept() {
        let fetch = counting(vec![]);
        let images = images(fetch.clone(), accepting());
        images.prefetch(vec![(1, "https://a.example/1.jpg".into())]);
        let first = images.get(1, "https://a.example/1.jpg").unwrap();
        let again = images.get(1, "https://a.example/1.jpg").unwrap();
        assert_eq!(first.file.bytes, b"picture");
        assert_eq!(first.grid, b"grid");
        assert!(Arc::ptr_eq(&first, &again));
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(*fetch.calls.lock().unwrap(), 1, "one fetch for the file");
    }

    /// A kept file is reported once with the size its bytes decode to (the check's), and a dead one is not.
    #[test]
    fn a_kept_result_is_reported_once_with_its_files_size() {
        let images = images(counting(vec!["https://gone.example/2.jpg"]), accepting());
        assert_eq!(images.get(1, "https://a.example/1.jpg").unwrap().size, (810, 1080));
        assert!(images.get(2, "https://gone.example/2.jpg").is_err());
        assert_eq!(
            images.take_sized(),
            [Measured { id: 1, size: (810, 1080), animated: false, orientation: Orientation::UPRIGHT }]
        );
        assert!(images.take_sized().is_empty(), "reported once");
        assert!(images.get(1, "https://a.example/1.jpg").is_ok());
        assert!(images.take_sized().is_empty(), "a kept file asked for again is not reported again");
    }

    /// A file that can't be fetched is dead: asking for it fails, and the death is reported once.
    #[test]
    fn a_result_that_cannot_be_fetched_is_dead_and_reported_once() {
        let images = images(counting(vec!["https://gone.example/2.jpg"]), accepting());
        images.prefetch(vec![(2, "https://gone.example/2.jpg".into())]);
        assert!(images.get(2, "https://gone.example/2.jpg").is_err());
        assert_eq!(images.take_dead(), vec![2]);
        assert!(images.take_dead().is_empty(), "reported once");
    }

    /// A file that is not an image this app decodes is dead, with the check's reason.
    #[test]
    fn a_file_that_does_not_decode_is_dead() {
        let images = images(counting(vec![]), rejecting());
        let error = images.get(3, "https://a.example/3.png").unwrap_err();
        assert!(matches!(error, SourceError::Undecodable("no")), "{error:?}");
        assert_eq!(images.take_dead(), vec![3]);
    }

    /// A result with no fetch yet is fetched when it is asked for, and by its address.
    #[test]
    fn a_result_asked_for_before_it_is_queued_is_fetched_by_its_url() {
        let fetch = counting(vec![]);
        let images = images(fetch.clone(), accepting());
        assert_eq!(images.get_known(9).unwrap_err().to_string(), "the search is no longer shown");
        assert_eq!(images.get(9, "https://a.example/9.jpg").unwrap().file.bytes, b"picture");
        assert_eq!(images.get_known(9).unwrap().file.bytes, b"picture");
        assert_eq!(*fetch.calls.lock().unwrap(), 1);
    }

    /// An address that is not a web address is dead from the start, once, for `prefetch` and for `get` alike.
    #[test]
    fn a_result_with_no_web_address_is_dead_at_once() {
        let images = images(counting(vec![]), accepting());
        images.prefetch(vec![(5, "ftp://a.example/x.jpg".into())]);
        assert_eq!(images.take_dead(), vec![5]);
        let error = images.get(6, "https://user@a.example/x.jpg").unwrap_err();
        assert!(matches!(error, SourceError::Yandex(YandexError::Unexpected(UnexpectedReason::NotWebAddress))));
        assert_eq!(images.take_dead(), vec![6]);
    }

    /// A fetch that holds its slot until `hold` is cleared, and records the most fetches in flight at once.
    struct Holding {
        gate: Arc<Gate>,
        hold: Arc<AtomicBool>,
        in_flight: Mutex<usize>,
        peak: Mutex<usize>,
    }

    impl Fetch for Holding {
        fn gate(&self) -> &Arc<Gate> {
            &self.gate
        }

        fn fetch(
            &self,
            _url: &ResultUrl,
            permit: Permit,
            _cancel: &AtomicBool,
        ) -> Result<(Download, Permit), SourceError> {
            let now = {
                let mut in_flight = self.in_flight.lock().unwrap_or_else(PoisonError::into_inner);
                *in_flight += 1;
                *in_flight
            };
            {
                let mut peak = self.peak.lock().unwrap_or_else(PoisonError::into_inner);
                *peak = (*peak).max(now);
            }
            while self.hold.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            *self.in_flight.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
            Ok((Download { bytes: b"picture".to_vec(), format: Some(Format::Jpeg) }, permit))
        }
    }

    fn holding(gate: Arc<Gate>, hold: Arc<AtomicBool>) -> Arc<Holding> {
        Arc::new(Holding { gate, hold, in_flight: Mutex::new(0), peak: Mutex::new(0) })
    }

    /// Ten results of one server are fetched at most [`PER_SERVER`] at a time, and that many at once.
    #[test]
    fn one_server_is_fetched_from_at_most_its_limit_at_once() {
        let hold = Arc::new(AtomicBool::new(true));
        let fetch = holding(Gate::new(PER_SERVER), hold.clone());
        let images = images(fetch.clone(), accepting());
        let results: Vec<(u64, String)> = (1..=10).map(|id| (id, format!("https://a.example/{id}.jpg"))).collect();
        images.prefetch(results);
        let started = Instant::now();
        while *fetch.peak.lock().unwrap() < PER_SERVER && started.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(*fetch.peak.lock().unwrap(), PER_SERVER, "the limit is reached, and not passed");
        hold.store(false, Ordering::SeqCst);
        for id in 1..=10 {
            assert!(images.get(id, &format!("https://a.example/{id}.jpg")).is_ok());
        }
        assert_eq!(*fetch.peak.lock().unwrap(), PER_SERVER);
    }

    /// Images that share a gate: a result queued behind the other images' fetch starts once that fetch ends, without
    /// anything asking for it.
    #[test]
    fn a_slot_freed_by_another_search_starts_a_queued_result() {
        let gate = Gate::new(1);
        let hold = Arc::new(AtomicBool::new(true));
        let first = images(holding(gate.clone(), hold.clone()), accepting());
        let second_hold = Arc::new(AtomicBool::new(false));
        let second = images(holding(gate, second_hold), accepting());
        first.prefetch(vec![(1, "https://a.example/1.jpg".into())]);
        std::thread::sleep(Duration::from_millis(50));
        second.prefetch(vec![(2, "https://a.example/2.jpg".into())]);
        let (tx, rx) = mpsc::channel();
        let requester = std::thread::spawn(move || {
            tx.send(second.get(2, "https://a.example/2.jpg").is_ok()).unwrap();
        });
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err(), "the other search holds the slot");
        hold.store(false, Ordering::SeqCst);
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(true));
        requester.join().unwrap();
    }

    /// The scheduler cannot start: a request starts its own result all the same.
    #[test]
    fn a_failed_scheduler_does_not_stop_a_request() {
        let spawn: Spawner = Box::new(|kind: ThreadKind, name: &str, work: Box<dyn FnOnce() + Send>| match kind {
            ThreadKind::Scheduler => Err(io::Error::other("no thread for the scheduler")),
            ThreadKind::Fetch => thread::Builder::new().name(name.to_string()).spawn(work).map(drop),
        });
        let images = Images::with_spawner(counting(vec![]), accepting(), changes(), Arc::default(), spawn);
        images.prefetch(vec![(1, "https://a.example/1.jpg".into())]);
        assert_eq!(images.get(1, "https://a.example/1.jpg").unwrap().file.bytes, b"picture");
    }

    /// No thread can start at all: a request still runs its own fetch, inline.
    #[test]
    fn a_request_fetches_inline_when_no_thread_can_start() {
        let spawn: Spawner =
            Box::new(|_: ThreadKind, _: &str, _: Box<dyn FnOnce() + Send>| Err(io::Error::other("no threads left")));
        let images = Images::with_spawner(counting(vec![]), accepting(), changes(), Arc::default(), spawn);
        images.prefetch(vec![(1, "https://a.example/1.jpg".into())]);
        assert_eq!(images.get(1, "https://a.example/1.jpg").unwrap().file.bytes, b"picture");
        assert_eq!(images.take_dead(), Vec::<u64>::new());
    }

    /// A request that is waiting when the images close ends with `Closed`, and nothing is fetched after the close.
    #[test]
    fn a_stopped_image_set_gives_closed_to_a_waiting_request() {
        let gate = Gate::new(1);
        let hold = Arc::new(AtomicBool::new(true));
        let images = images(holding(gate, hold.clone()), accepting());
        images.prefetch(vec![(1, "https://a.example/1.jpg".into())]);
        let (tx, rx) = mpsc::channel();
        let waiting = images.clone();
        let requester = std::thread::spawn(move || {
            tx.send(waiting.get(2, "https://a.example/2.jpg").err()).unwrap();
        });
        std::thread::sleep(Duration::from_millis(50));
        images.stop();
        assert!(matches!(rx.recv_timeout(Duration::from_secs(10)), Ok(Some(SourceError::Closed))));
        requester.join().unwrap();
        hold.store(false, Ordering::SeqCst);
    }

    /// A check that holds every decode until `hold` is cleared.
    fn holding_check(hold: Arc<AtomicBool>) -> Check {
        Arc::new(move |_: &[u8]| {
            while hold.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(Picture { grid: b"grid".to_vec(), size: (1, 1), animated: false, orientation: Orientation::UPRIGHT })
        })
    }

    /// While the decodes are held, the scheduler stops starting fetches once the backlog is full: the fetches started are
    /// the backlog, plus at most the fetches that were already in flight.
    #[test]
    fn the_decode_backlog_bounds_the_fetches_started() {
        let hold = Arc::new(AtomicBool::new(true));
        let fetch = counting(vec![]);
        let images = Images::with_spawner(
            fetch.clone(),
            holding_check(hold.clone()),
            changes(),
            Arc::default(),
            thread_spawner(),
        );
        let results: Vec<(u64, String)> = (1..=20).map(|id| (id, format!("https://a.example/{id}.jpg"))).collect();
        images.prefetch(results);
        pg_testkit::wait_until(
            Duration::from_secs(60),
            || "the backlog to fill",
            || *fetch.calls.lock().unwrap() >= DECODE_BACKLOG,
        );
        // Time for fetches past the bound to start, were there nothing to hold them.
        std::thread::sleep(Duration::from_millis(300));
        let started = *fetch.calls.lock().unwrap();
        assert!(started <= DECODE_BACKLOG + PER_SERVER, "{started} fetches started while the decodes are held");
        hold.store(false, Ordering::SeqCst);
        for id in 1..=20 {
            assert!(images.get(id, &format!("https://a.example/{id}.jpg")).is_ok());
        }
    }

    /// A fetch that panics while `explode` is set, from the gate the scheduler asks for on each pass.
    struct Exploding {
        gate: Arc<Gate>,
        explode: Arc<AtomicBool>,
    }

    impl Fetch for Exploding {
        fn gate(&self) -> &Arc<Gate> {
            assert!(!self.explode.load(Ordering::SeqCst), "the gate broke");
            &self.gate
        }

        fn fetch(
            &self,
            _url: &ResultUrl,
            permit: Permit,
            _cancel: &AtomicBool,
        ) -> Result<(Download, Permit), SourceError> {
            Ok((Download { bytes: b"picture".to_vec(), format: Some(Format::Jpeg) }, permit))
        }
    }

    /// Three scheduler passes in a row that panic end the scheduler as failed; a request still fetches its own result.
    #[test]
    fn three_panicking_passes_fail_the_scheduler_and_a_request_still_fetches() {
        let explode = Arc::new(AtomicBool::new(false));
        let fetch = Arc::new(Exploding { gate: Gate::new(PER_SERVER), explode: explode.clone() });
        let images = images(fetch, accepting());
        // Armed only now: the images ask the gate once when they are made, and that must not panic.
        explode.store(true, Ordering::SeqCst);
        images.prefetch(vec![(1, "https://a.example/1.jpg".into())]);
        for _ in 0..2 {
            std::thread::sleep(Duration::from_millis(50));
            images.kick.kick();
        }
        let started = Instant::now();
        while lock(&images.table).scheduler != Scheduler::Failed && started.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(lock(&images.table).scheduler, Scheduler::Failed);
        explode.store(false, Ordering::SeqCst);
        assert_eq!(images.get(1, "https://a.example/1.jpg").unwrap().file.bytes, b"picture");
    }

    /// A fetch thread that cannot start leaves its result queued, not dead: nothing runs it until a request does, and a
    /// request runs its own result even when it is not first in the queue.
    #[test]
    fn a_fetch_thread_that_cannot_start_leaves_its_result_queued_for_a_request() {
        let spawn: Spawner = Box::new(|kind: ThreadKind, name: &str, work: Box<dyn FnOnce() + Send>| match kind {
            ThreadKind::Scheduler => thread::Builder::new().name(name.to_string()).spawn(work).map(drop),
            ThreadKind::Fetch => Err(io::Error::other("no thread for a fetch")),
        });
        let fetch = counting(vec![]);
        let images = Images::with_spawner(fetch.clone(), accepting(), changes(), Arc::default(), spawn);
        images.prefetch(vec![
            (1, "https://a.example/1.jpg".into()),
            (2, "https://a.example/2.jpg".into()),
            (3, "https://a.example/3.jpg".into()),
        ]);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(*fetch.calls.lock().unwrap(), 0, "nothing was run: no thread would run it");
        assert!(images.take_dead().is_empty(), "a result that cannot start is not dead");
        assert_eq!(images.get(2, "https://a.example/2.jpg").unwrap().file.bytes, b"picture");
        assert_eq!(images.get(1, "https://a.example/1.jpg").unwrap().file.bytes, b"picture");
    }

    /// Dropping the images ends their scheduler: it waits on the kick, which is closed then.
    #[test]
    fn dropping_the_images_closes_their_kick() {
        let images = images(counting(vec![]), accepting());
        let kick = Arc::clone(&images.kick);
        let (tx, rx) = mpsc::channel();
        let closer = std::thread::spawn(move || {
            kick.wait();
            tx.send(()).unwrap();
        });
        drop(images);
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(()));
        closer.join().unwrap();
    }

    /// A decode waiting for one of the decoding places ends with `Closed` when the images stop, not when a place frees up.
    #[test]
    fn a_decode_waiting_for_a_place_ends_when_the_images_stop() {
        let images = images(counting(vec![]), accepting());
        let held: Vec<DecodeSlot<'_>> = (0..DECODERS).map(|_| images.decoders.enter(&images.cancel).unwrap()).collect();
        let (tx, rx) = mpsc::channel();
        let waiting = images.clone();
        let decoder = std::thread::spawn(move || {
            let outcome = waiting.decoders.enter(&waiting.cancel).err();
            tx.send(outcome).unwrap();
        });
        std::thread::sleep(Duration::from_millis(50));
        images.stop();
        assert!(matches!(rx.recv_timeout(Duration::from_secs(10)), Ok(Some(SourceError::Closed))));
        decoder.join().unwrap();
        drop(held);
    }

    /// Once stopped, nothing is started: no scheduler thread is made, and a request for a queued result gets `Closed`.
    #[test]
    fn nothing_starts_once_the_images_are_stopped() {
        let fetch = counting(vec![]);
        let images = images(fetch.clone(), accepting());
        images.stop();
        images.prefetch(vec![(1, "https://a.example/1.jpg".into())]);
        assert_eq!(lock(&images.table).scheduler, Scheduler::NotStarted);
        assert!(matches!(images.get(1, "https://a.example/1.jpg"), Err(SourceError::Closed)));
        assert_eq!(*fetch.calls.lock().unwrap(), 0, "nothing was fetched");
    }

    /// A pass that unwinds after taking a job, before its thread starts, gives the job back: the result is queued again
    /// and its slot is free.
    #[test]
    fn a_pass_that_unwinds_before_its_thread_starts_gives_the_job_back() {
        let spawn: Spawner = Box::new(|kind: ThreadKind, _: &str, _: Box<dyn FnOnce() + Send>| match kind {
            ThreadKind::Scheduler => Err(io::Error::other("no scheduler thread in this test")),
            ThreadKind::Fetch => panic!("the spawn unwinds"),
        });
        let fetch = counting(vec![]);
        let images = Images::with_spawner(fetch.clone(), accepting(), changes(), Arc::default(), spawn);
        {
            let mut t = lock(&images.table);
            let slot = Slot { url: ResultUrl::parse("https://a.example/1.jpg"), state: State::Queued };
            assert!(t.slots.insert(1, slot).is_none(), "a new table holds no slot 1");
            t.queue.push_back(1);
        }
        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| images.pump(None)));
        assert!(outcome.is_err());
        {
            let t = lock(&images.table);
            assert!(matches!(t.slots.get(&1).map(|slot| &slot.state), Some(State::Queued)));
            assert_eq!(t.queue.front(), Some(&1));
        }
        let server = ResultUrl::parse("https://a.example/1.jpg").unwrap().server().clone();
        assert_eq!(fetch.gate.in_flight(&server), 0, "the slot is given back");
    }

    /// A waiter that counts its wakes, and whose cancel the test sets.
    #[derive(Default)]
    struct Counter {
        woken: Arc<Mutex<usize>>,
        cancelled: Arc<AtomicBool>,
    }

    impl Waiter for Counter {
        fn wake(self: Box<Self>) {
            *self.woken.lock().unwrap() += 1;
        }

        fn cancelled(&self) -> bool {
            self.cancelled.load(Ordering::SeqCst)
        }
    }

    /// A waiter that panics when woken.
    struct Panics;

    impl Waiter for Panics {
        fn wake(self: Box<Self>) {
            panic!("the waiter panics");
        }

        fn cancelled(&self) -> bool {
            false
        }
    }

    /// Waits until `count` reaches `want`, or gives up after a few seconds.
    fn wait_until(count: &Mutex<usize>, want: usize) -> bool {
        let started = Instant::now();
        while *count.lock().unwrap() < want && started.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(5));
        }
        *count.lock().unwrap() >= want
    }

    /// A kept result is answered at once, and no waiter is registered for it.
    #[test]
    fn a_kept_result_is_answered_at_once_without_a_waiter() {
        let images = images(counting(vec![]), accepting());
        images.prefetch(vec![(2, "https://a.example/2.jpg".into())]);
        assert!(images.get(2, "https://a.example/2.jpg").is_ok());
        let waiter = Counter::default();
        let woken = waiter.woken.clone();
        assert!(matches!(images.image_or_wake(2, Box::new(waiter)), Some(Ok(_))));
        assert_eq!(*woken.lock().unwrap(), 0);
        assert!(lock(&images.table).waiters.is_empty(), "nothing was registered");
    }

    /// A result whose file is not in registers the waiter, and the waiter is woken once, when the file settles.
    #[test]
    fn a_waiter_is_woken_once_when_its_result_settles() {
        let (release, held) = mpsc::channel();
        let fetch = Arc::new(Blocked { gate: Gate::new(PER_SERVER), release: Mutex::new(held) });
        let images = images(fetch, accepting());
        images.prefetch(vec![(1, "https://a.example/1.jpg".into())]);
        let waiter = Counter::default();
        let woken = waiter.woken.clone();
        assert!(images.image_or_wake(1, Box::new(waiter)).is_none(), "the file is not in: the waiter is registered");
        assert_eq!(*woken.lock().unwrap(), 0, "not woken before the result settles");
        release.send(()).unwrap();
        assert!(wait_until(&woken, 1), "woken when the file settles");
        thread::sleep(Duration::from_millis(20));
        assert_eq!(*woken.lock().unwrap(), 1, "woken exactly once");
        assert!(matches!(images.image_or_wake(1, Box::new(Counter::default())), Some(Ok(_))));
    }

    /// Stopping the images wakes every waiter, and a waiter's re-ask is then `Closed`.
    #[test]
    fn stopping_the_images_wakes_the_waiters_and_their_reask_is_closed() {
        let (_release, held) = mpsc::channel();
        let fetch = Arc::new(Blocked { gate: Gate::new(PER_SERVER), release: Mutex::new(held) });
        let images = images(fetch, accepting());
        images.prefetch(vec![(1, "https://a.example/1.jpg".into())]);
        let waiter = Counter::default();
        let woken = waiter.woken.clone();
        assert!(images.image_or_wake(1, Box::new(waiter)).is_none());
        images.stop();
        assert_eq!(*woken.lock().unwrap(), 1, "stop wakes the waiter");
        assert!(matches!(images.image_or_wake(1, Box::new(Counter::default())), Some(Err(SourceError::Closed))));
    }

    /// A cancelled waiter is dropped, unwoken, the next time a waiter registers for its result.
    #[test]
    fn a_cancelled_waiter_is_pruned_on_the_next_registration() {
        let (release, held) = mpsc::channel();
        let fetch = Arc::new(Blocked { gate: Gate::new(PER_SERVER), release: Mutex::new(held) });
        let images = images(fetch, accepting());
        images.prefetch(vec![(1, "https://a.example/1.jpg".into())]);
        let first = Counter::default();
        let (first_woken, first_cancelled) = (first.woken.clone(), first.cancelled.clone());
        assert!(images.image_or_wake(1, Box::new(first)).is_none());
        first_cancelled.store(true, Ordering::SeqCst);
        let second = Counter::default();
        let second_woken = second.woken.clone();
        assert!(images.image_or_wake(1, Box::new(second)).is_none());
        assert_eq!(lock(&images.table).waiters.get(&1).map(Vec::len), Some(1), "only the live waiter is kept");
        release.send(()).unwrap();
        assert!(wait_until(&second_woken, 1));
        assert_eq!(*first_woken.lock().unwrap(), 0, "the cancelled waiter is never woken");
    }

    /// An id no search has is `NoSearch`: no slot is made for it, nothing is reported dead, and nothing is registered.
    #[test]
    fn an_unknown_id_is_no_search_and_registers_nothing() {
        let images = images(counting(vec![]), accepting());
        let waiter = Counter::default();
        let woken = waiter.woken.clone();
        assert!(matches!(images.image_or_wake(42, Box::new(waiter)), Some(Err(SourceError::NoSearch))));
        assert_eq!(images.count(), 0, "no slot is made for an id no search has");
        assert!(images.take_dead().is_empty(), "nothing is reported dead");
        assert!(lock(&images.table).waiters.is_empty());
        assert_eq!(*woken.lock().unwrap(), 0);
    }

    /// A waiter that panics when woken does not stop the others on its result from being woken.
    #[test]
    fn a_panicking_waiter_does_not_stop_the_others() {
        let (_release, held) = mpsc::channel();
        let fetch = Arc::new(Blocked { gate: Gate::new(PER_SERVER), release: Mutex::new(held) });
        let images = images(fetch, accepting());
        images.prefetch(vec![(1, "https://a.example/1.jpg".into())]);
        assert!(images.image_or_wake(1, Box::new(Panics)).is_none());
        let waiter = Counter::default();
        let woken = waiter.woken.clone();
        assert!(images.image_or_wake(1, Box::new(waiter)).is_none());
        images.stop();
        assert_eq!(*woken.lock().unwrap(), 1, "the waiter after the panicking one is woken");
    }

    /// When the scheduler cannot start, a waiter is woken, and its request still starts the file's own fetch on a thread.
    #[test]
    fn a_failed_scheduler_wakes_its_waiters_and_the_request_still_fetches() {
        let spawn: Spawner = Box::new(|kind: ThreadKind, name: &str, work: Box<dyn FnOnce() + Send>| match kind {
            ThreadKind::Scheduler => Err(io::Error::other("no scheduler thread in this test")),
            ThreadKind::Fetch => thread::Builder::new().name(name.to_string()).spawn(work).map(drop),
        });
        let fetch = counting(vec![]);
        let images = Images::with_spawner(fetch, accepting(), changes(), Arc::default(), spawn);
        {
            let mut t = lock(&images.table);
            let slot = Slot { url: ResultUrl::parse("https://a.example/1.jpg"), state: State::Queued };
            assert!(t.slots.insert(1, slot).is_none(), "a new table holds no slot 1");
            t.queue.push_back(1);
        }
        let waiter = Counter::default();
        let woken = waiter.woken.clone();
        assert!(images.image_or_wake(1, Box::new(waiter)).is_none());
        assert_eq!(*woken.lock().unwrap(), 1, "the failed scheduler wakes the waiter at once");
        let started = Instant::now();
        while images.kept(1).is_none() && started.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(images.kept(1).is_some(), "the request's own fetch kept the file");
    }
}
