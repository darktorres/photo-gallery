//! The library: the folders the user added, and the background work that keeps the catalog and the files in step. The
//! job (`pg_library::runner`) scans, imports, makes thumbnails and saves cropped copies; the writer
//! (`pg_writeback`) puts ratings and turns into the files. Both announce what changed on one bus of
//! [`Change`]s, so a front end waits for those instead of polling; the progress and the writer's state are read here.
//!
//! The library starts on first use ([`LibraryService::start`]), at the thumbnail height the grid asks for. Its folder
//! operations are on [`LibraryService`]: they work on the catalog whether or not the job has started.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use pg_jobs::NoticeSink;
use pg_jobs::events::Bus;
use pg_library::folders::AddError;
use pg_library::mask::PassMask;
use pg_library::runner::{JobWaker, Runner, RunnerConfig};
use pg_library::shared::{FeatureCell, Generation, HeightCell};
use pg_model::addition::Added;
use pg_model::features::Features;
use pg_model::ids::{FileId, RootId};
use pg_model::job::Change;
use pg_model::location::{Location, ShowLocation};
use pg_model::notice::{Notice, Op, Trigger};
use pg_model::progress::Progress;
use pg_model::progress::{LaneProgress, UnlanedRoot};
use pg_model::refusal::RefusedReason;
use pg_model::removal::Begun;
use pg_model::size::ThumbHeight;
use pg_platform::drive::SystemDrives;
use pg_platform::mounts::{MountTable, Mounts};
use pg_thumbcache::ThumbCache;
use pg_writeback::{WriteStatus, Writer};

use crate::catalogs::Catalogs;
use crate::error::{Error, Result, failed};
use crate::mount_watch::{MountWatch, Wait};
use crate::retry_wake::RetryWake;

/// How long a stop waits for the job's file (or batch) in progress. A file that takes longer to read is left to end
/// with the process, and its last changes are merged at the next open.
const JOB_STOP_WAIT: Duration = Duration::from_secs(5);

/// A panic outside a writer job ends the writer's thread (`Writer::is_running`). The writer is started again after a
/// wait that doubles with each restart in a row (`RESTART_WAIT` times 2^restarts: 5, 10 and 20 s, 35 s in all), and at
/// most `MAX_RESTARTS` times in a row: after that it is given up, and the status says so. A writer that has run for
/// `RESTART_RESET` is healthy again, so its count starts over. A panic that repeats at every start is thereby stopped
/// after those 35 s of waits, not spun on.
const MAX_RESTARTS: u32 = 3;
const RESTART_WAIT: Duration = Duration::from_secs(5);
const RESTART_RESET: Duration = Duration::from_secs(60);

/// How a library starts: the job's settings (`RunnerConfig`), and whether the writer runs. The app runs the writer. A headless
/// run on a real catalog does not, so the ratings and turns queued in the catalog are written into the files only when a run
/// asks for it.
#[derive(Clone, Debug)]
pub struct StartConfig {
    /// The job's settings.
    pub runner: RunnerConfig,
    /// Whether the writer runs.
    pub writer: bool,
    /// Where the writer fails, for the tests of what a failing writer does to a run (`pg-driver`'s `fault` feature). `None`
    /// is the writer as the app runs it.
    #[cfg(feature = "fault")]
    pub writer_fault: Option<pg_writeback::fault::Fault>,
}

impl Default for StartConfig {
    fn default() -> StartConfig {
        StartConfig {
            runner: RunnerConfig::default(),
            writer: true,
            #[cfg(feature = "fault")]
            writer_fault: None,
        }
    }
}

/// The writer as `start` asks for it: with the test fault it names, when there is one.
/// The writer as the app runs it, or with the fault `start` names (the `fault` feature's tests).
#[cfg(feature = "fault")]
fn spawn_writer(
    catalog_path: PathBuf,
    thumbs: Arc<ThumbCache>,
    changes: Arc<Bus<Change>>,
    notices: Arc<dyn NoticeSink>,
    mounts: Arc<Mounts>,
    start: &StartConfig,
) -> pg_writeback::Result<Writer> {
    if let Some(fault) = start.writer_fault {
        return Writer::start_with_fault(catalog_path, thumbs, changes, fault, notices, mounts);
    }
    Writer::start(catalog_path, thumbs, changes, notices, mounts)
}

/// The writer as the app runs it (without the `fault` feature, `StartConfig` has no fault to name).
#[cfg(not(feature = "fault"))]
fn spawn_writer(
    catalog_path: PathBuf,
    thumbs: Arc<ThumbCache>,
    changes: Arc<Bus<Change>>,
    notices: Arc<dyn NoticeSink>,
    mounts: Arc<Mounts>,
    _start: &StartConfig,
) -> pg_writeback::Result<Writer> {
    Writer::start(catalog_path, thumbs, changes, notices, mounts)
}

/// The started job, and its writer when there is one.
pub struct Library {
    runner: Runner,
    /// The writer, restarted by [`Library::tend`] when its thread has ended. `None` when the library starts without one
    /// (`StartConfig::writer`): then nothing queued in the catalog is written into the files by this run.
    writer: Option<Mutex<WriterSlot>>,
    /// What a restart needs to start the writer again.
    catalog_path: PathBuf,
    thumbs: Arc<ThumbCache>,
    changes: Arc<Bus<Change>>,
    /// Where the job's and the writer's notices go (the inbox): the writer posts its failures there, and the library its
    /// stop ([`Library::tend`]).
    notices: Arc<dyn NoticeSink>,
    /// Where the volumes are mounted, shared by the job and the writer.
    mounts: Arc<Mounts>,
}

/// The writer and its restarts.
struct WriterSlot {
    writer: Writer,
    /// Restarts in a row (the count of the writer's starts after its first, until it has run for `RESTART_RESET`).
    restarts: u32,
    /// When the current writer started.
    started: Instant,
    /// When the next restart may happen (set when one is due, after its wait).
    retry_at: Option<Instant>,
    /// Restarts were exhausted: the writer is not started again until the app is.
    given_up: bool,
    /// The library is stopping: the writer is not started again.
    stopping: bool,
}

/// The job's rows now: the crop thread, each lane (`LaneProgress`, in the lanes' order), and each library folder no lane reads.
pub struct LaneLines {
    /// The crop thread's progress.
    pub crop: Progress,
    /// The time since the crop last had work (`LaneProgress::since_work`).
    pub crop_since_work: Option<Duration>,
    /// Each lane's progress, in the lanes' order.
    pub lanes: Vec<LaneProgress>,
    /// The library folders no lane reads, each with why, in the library's order.
    pub unlaned: Vec<UnlanedRoot>,
}

/// What the library is doing now, for the status line and the progress: a snapshot the app's `Library::status` takes.
pub struct LibraryActivity {
    /// The library's one progress: the crop's when it works, else the first lane that works (`lane_lines` has each row's).
    pub progress: Progress,
    /// Whether the whole run is paused.
    pub paused: bool,
    /// The queue of writes into the files, as the app shows it.
    pub writes: WriteStatus,
    /// Files turned by the writer so far (their images and sizes changed).
    pub turned: u64,
    /// The writer died too often (a panic outside its jobs, at every start) and is no longer started: the changes stay
    /// queued in the catalog, and are written when the app starts again.
    pub writer_stopped: bool,
    /// The writer's thread is not running now: it ended, and until the app starts it again (after a wait) nothing is written.
    /// Set at once, where `writer_stopped` is set only once the app gives up restarting it.
    pub writer_down: bool,
    /// The generation of the library's state, which changes when its contents do.
    pub generation: Generation,
    /// Rounds of the job so far (for measuring).
    pub rounds: u64,
}

impl Library {
    /// Start the job and the writer; they first finish whatever is pending. The writer's states an earlier run kept
    /// (`write-stopped`, `write-failed`) are cleared first: a new writer starts running and with no error, so neither
    /// would otherwise see a change that clears it. Cleared before the writer starts, so a failure of its own, posted
    /// after, is kept (the inbox writes in the order posted).
    pub(crate) fn start(
        catalog_path: PathBuf,
        thumbs: Arc<ThumbCache>,
        heights: HeightCell,
        features: FeatureCell,
        notices: Arc<dyn NoticeSink>,
        mounts: Arc<Mounts>,
        start: StartConfig,
    ) -> Result<Library> {
        notices.resolve(Trigger::Status);
        let changes = Arc::new(Bus::new(256));
        let runner = Runner::start_with_drives(
            catalog_path.clone(),
            thumbs.clone(),
            heights,
            features,
            changes.clone(),
            notices.clone(),
            (Arc::new(SystemDrives), mounts.clone()),
            start.runner.clone(),
        )
        .map_err(failed)?;
        let writer = if start.writer {
            let _writer = pg_span::pg_span!(tracing::Level::INFO, "library.start.writer").entered();
            let (path, notices, mounts) = (catalog_path.clone(), notices.clone(), mounts.clone());
            let writer =
                spawn_writer(path, thumbs.clone(), changes.clone(), notices, mounts, &start).map_err(failed)?;
            Some(Mutex::new(WriterSlot {
                writer,
                restarts: 0,
                started: Instant::now(),
                retry_at: None,
                given_up: false,
                stopping: false,
            }))
        } else {
            None
        };
        Ok(Library { runner, writer, catalog_path, thumbs, changes, notices, mounts })
    }

    /// Whether the job has nothing left to do (`Runner::quiescent`), and every write queued in the catalog is written.
    pub fn quiescent(&self) -> bool {
        self.runner.quiescent()
    }

    /// The passes each round runs (`Runner::passes`).
    pub fn passes(&self) -> PassMask {
        self.runner.passes()
    }

    /// Sets the passes each round runs (`Runner::set_passes`).
    pub fn set_passes(&self, passes: PassMask) {
        self.runner.set_passes(passes);
    }

    /// The writer's slot, or `None` when this library runs without a writer.
    fn writer(&self) -> Option<MutexGuard<'_, WriterSlot>> {
        self.writer.as_ref().map(|slot| slot.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Starts the writer again when its thread has ended (`Writer::is_running`), once its wait is over (see
    /// `MAX_RESTARTS`). A writer that has run long enough clears the count. When the restarts are exhausted the writer
    /// is given up, and `write-stopped` is posted there, once: a stop at shutdown, or a panic a restart recovers from,
    /// posts nothing.
    ///
    /// Lock order: called with the writer slot held (`slot`), and a post takes only the inbox's work lock, so the order
    /// is slot → `Work` (`crate::inbox::Inbox::push`), never the reverse.
    fn tend(&self, slot: &mut WriterSlot) {
        if slot.given_up || slot.stopping {
            return;
        }
        if slot.writer.is_running() {
            if slot.started.elapsed() >= RESTART_RESET {
                slot.restarts = 0;
            }
            return;
        }
        if slot.restarts >= MAX_RESTARTS {
            slot.given_up = true;
            // Slot → Work (see above): the post only queues.
            self.notices.post(Notice::WriteStopped);
            return;
        }
        let now = Instant::now();
        let due = *slot.retry_at.get_or_insert_with(|| now + RESTART_WAIT * 2u32.pow(slot.restarts));
        if now < due {
            return;
        }
        slot.retry_at = None;
        slot.restarts += 1;
        // Each restart is said (`writer.restart`, warn): the writer's thread ended without being asked to, so its queue
        // waited from then until now.
        tracing::warn!(
            restart = slot.restarts,
            of = MAX_RESTARTS,
            ran_ms = u64::try_from(slot.started.elapsed().as_millis()).unwrap_or(u64::MAX),
            "writer.restart: the writer's thread ended; it is started again"
        );
        let restarted = Writer::start(
            self.catalog_path.clone(),
            self.thumbs.clone(),
            self.changes.clone(),
            self.notices.clone(),
            self.mounts.clone(),
        );
        match restarted {
            Ok(writer) => {
                // The old writer's thread has ended, so dropping it doesn't wait.
                slot.writer = writer;
                slot.started = now;
                slot.writer.wake();
            }
            // A later tend tries again, after a longer wait (`restarts` already counts this try).
            Err(e) => pg_platform::diag::failure("writer_restart_failed", &e.to_string()),
        }
    }

    /// The bus the job and the writer announce on. Subscribe to it; a slow subscriber loses the oldest changes (counted),
    /// and what they announce is read again from [`Library::status`]. What the job tells the user goes to the inbox.
    pub fn changes(&self) -> Arc<Bus<Change>> {
        self.changes.clone()
    }

    /// Stop the writer, then the job, which stops after the file (or batch) it has. Returns false when the job was still
    /// running after the wait.
    pub(crate) fn stop(&self) -> bool {
        self.stop_within(JOB_STOP_WAIT)
    }

    /// [`Library::stop`], waiting at most `wait` for the writer and then `wait` for the job. Idempotent: after a stop that
    /// timed out, another asks again and waits again for the threads still running (`Duration::ZERO` only looks).
    pub(crate) fn stop_within(&self, wait: Duration) -> bool {
        if let Some(mut slot) = self.writer() {
            slot.stopping = true;
            // A writer still in a copy is finished from its temp at the next start: its wait isn't in the result.
            if !slot.writer.stop(wait) {
                tracing::warn!("the library's writer did not end within its stop wait");
            }
        }
        self.runner.stop(wait)
    }

    /// The drives changed: the writer looks again at the rows parked on a drive that is connected now (a wake; nothing is
    /// written when the library runs without a writer).
    pub(crate) fn writer_mounts_changed(&self) {
        if let Some(slot) = self.writer() {
            slot.writer.mounts_changed();
        }
    }

    /// Ratings and turns were queued for the files. Nothing is written when the library runs without a writer.
    pub fn wake_writer(&self) {
        if let Some(mut slot) = self.writer() {
            self.tend(&mut slot);
            slot.writer.wake();
        }
    }

    /// Wake the job for the files the writer turned since it was last asked: the lanes of their volumes re-analyze them.
    pub fn wake_turned(&self) {
        let turned = self.writer().map(|slot| slot.writer.take_turned()).unwrap_or_default();
        self.runner.wake_files(turned);
    }

    /// Wake the job, which re-analyzes files whose content changed (a turned file's analysis is stale). Every lane.
    pub fn wake_job(&self) {
        self.runner.wake();
    }

    /// A handle that wakes the job from any thread, for as long as it runs.
    pub fn job_waker(&self) -> JobWaker {
        self.runner.waker()
    }

    /// Save cropped copies of these files' borders into `folder`, first thing in the background job.
    pub fn save_crops(&self, ids: Vec<FileId>, folder: PathBuf) {
        self.runner.save_crops(ids, folder);
    }

    /// Cut the borders off these files' originals, in place (see `Runner::cut_borders`).
    pub fn cut_borders(&self, ids: Vec<FileId>, confirmed: bool) {
        self.runner.cut_borders(ids, confirmed);
    }

    /// Scan these folders (the job skips folders no longer in the library).
    pub fn scan(&self, roots: Vec<Location>) {
        self.runner.scan(roots);
    }

    /// A library folder was removed: its scans are dropped, and one in progress stops (`Runner::stop_scans_under`).
    pub fn stop_scans_under(&self, root: &Location) {
        self.runner.stop_scans_under(root);
    }

    /// A folder's removal began: its lanes are parked on its volumes (`Runner::park_removal`).
    pub fn park_removal(&self, path: &Location, volumes: &pg_model::removal::Volumes) {
        self.runner.park_removal(path, volumes);
    }

    /// A folder was taken out of the library: its removal is finished by the job now (`Runner::wake_removals`).
    pub fn wake_removals(&self) {
        self.runner.wake_removals();
    }

    /// Pauses or resumes the background job (`Runner::set_paused`, the global pause).
    pub fn set_paused(&self, paused: bool) {
        self.runner.set_paused(paused);
    }

    /// Whether the library's run is paused.
    pub fn is_paused(&self) -> bool {
        self.runner.is_paused()
    }

    /// Pauses or resumes one lane (its number from `LaneProgress::number`); `false` when no lane has that number.
    pub fn set_lane_paused(&self, number: usize, paused: bool) -> bool {
        self.runner.set_lane_paused(number, paused)
    }

    /// The rows of the job now: the crop's progress and its time since work, each lane's, and the folders no lane reads. Reads
    /// the runner only, so the writer is left alone (`status` also tends it).
    pub fn lane_lines(&self) -> LaneLines {
        let (crop, crop_since_work) = self.runner.crop_progress();
        LaneLines { crop, crop_since_work, lanes: self.runner.lane_progress(), unlaned: self.runner.unlaned_roots() }
    }

    /// The job's and the writer's state now.
    pub fn status(&self) -> LibraryActivity {
        // Without a writer, nothing is written and nothing has turned: the writer's part is its idle state.
        let (writes, turned, writer_stopped, writer_down) = match self.writer() {
            Some(mut slot) => {
                self.tend(&mut slot);
                (slot.writer.status(), slot.writer.turned(), slot.given_up, !slot.writer.is_running())
            }
            None => (WriteStatus::default(), Default::default(), false, false),
        };
        LibraryActivity {
            progress: self.runner.progress(),
            paused: self.runner.is_paused(),
            writes,
            turned,
            writer_stopped,
            writer_down,
            generation: self.runner.generation(),
            rounds: self.runner.rounds(),
        }
    }
}

/// How long an add of a folder on a volume the table doesn't know waits for the drives to be read again.
const ADD_WAIT: Duration = Duration::from_secs(15);

/// Wakes the mount watch's records worker at each walk that changed the catalog (`Change::Scanned`), on a thread of its
/// own: a walk can make a volume's row (a mount below a library folder is walked onto its own volume), and a volume with
/// no row is not retried on a timer, so the walk's end is what gets its name written (VOLUME_OFFLINE 4.10). A walk's end
/// is rare, and the records pass it brings reads the volume rows and writes only a name that differs. The thread ends
/// when the job's bus goes, or at the first walk after the watch has gone; a thread that can't start is logged, and the
/// names then wait for the next folder add or change of the drives.
pub(crate) fn watch_walks(changes: &Bus<Change>, watch: Weak<MountWatch>) {
    let walks = changes.subscribe();
    let spawned = std::thread::Builder::new().name("walk-volumes".into()).spawn(move || {
        while let Some(change) = walks.recv() {
            if !matches!(change, Change::Scanned) {
                continue;
            }
            let Some(watch) = watch.upgrade() else { return };
            watch.volume_rows_changed();
        }
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "the thread that wakes the volume records at a walk's end could not start");
    }
}

/// [`LibraryService::unlink_leftover`], where `mounts` puts the temp.
fn unlink_leftover(catalogs: &Catalogs, mounts: &MountTable, temp: &Location) -> Option<Location> {
    match pg_writeback::discard_temps(mounts, std::slice::from_ref(temp)).into_iter().next() {
        Some((at, e)) => {
            tracing::warn!("{}: the temp file wasn't deleted: {e:#}", mounts.show(&at));
            Some(at)
        }
        None => {
            // Its record is dropped. One that can't be is logged, and kept: the next start deletes the temp (again) and tries
            // the record once more.
            if let Err(e) = catalogs.with_catalog(|c| c.clear_temp_leftover(temp)) {
                tracing::warn!("a temp file's record wasn't cleared: {}", pg_model::error::chain(&e));
            }
            None
        }
    }
}

/// The library's service: the job and the writer, started on first use, and the folder operations, which work on the catalog
/// whether or not the job has started.
pub struct LibraryService {
    catalog_path: PathBuf,
    catalogs: Arc<Catalogs>,
    thumbs: Arc<ThumbCache>,
    /// Where the job's notices go.
    inbox: Arc<dyn NoticeSink>,
    /// The thumbnail height the grid asks for. Held from the start, so it may be set before the job starts.
    heights: HeightCell,
    /// Which background work is on (the borders, the duplicates), from the preferences. Held from the start, as the
    /// height is.
    features: FeatureCell,
    /// How the job starts: its settings and whether the writer runs. Held until the job starts; the lock is held across the
    /// start, so a `set_passes` cannot slip between reading it and the job's start.
    start: Mutex<StartConfig>,
    /// The started job and writer; set once, by the first [`LibraryService::start`].
    cell: OnceLock<Library>,
    /// Set by the inbox when it replayed a queued Retry at the app's start: the job is woken once it starts, for the
    /// files the Retry marked.
    retry_wake: Arc<RetryWake>,
    /// Where the volumes are mounted: a folder added is located by its table, the job and the writer open the catalog's
    /// locations by it, and the words show them by it. The watch keeps the table current, and reads the drives on request.
    mount_watch: Arc<MountWatch>,
}

impl LibraryService {
    #[expect(clippy::too_many_arguments, reason = "the service's inputs: each is a distinct handle or setting")]
    pub(crate) fn new(
        catalog_path: PathBuf,
        catalogs: Arc<Catalogs>,
        mount_watch: Arc<MountWatch>,
        thumbs: Arc<ThumbCache>,
        inbox: Arc<dyn NoticeSink>,
        retry_wake: Arc<RetryWake>,
        features: Features,
        start: StartConfig,
    ) -> LibraryService {
        LibraryService {
            catalog_path,
            catalogs,
            thumbs,
            inbox,
            heights: HeightCell::default(),
            features: FeatureCell::new(features),
            start: Mutex::new(start),
            cell: OnceLock::new(),
            retry_wake,
            mount_watch,
        }
    }

    /// Where the volumes are mounted: the table the job and the words read.
    pub fn mounts(&self) -> &Arc<Mounts> {
        self.mount_watch.mounts()
    }

    /// Sets the passes each round runs. Before the job starts it is the job's first setting; after, the next round uses it.
    pub fn set_passes(&self, passes: PassMask) {
        let mut start = self.start.lock().unwrap_or_else(PoisonError::into_inner);
        start.runner.passes = passes;
        if let Some(library) = self.cell.get() {
            library.set_passes(passes);
        }
    }

    /// Whether the job has nothing left to do (`Library::quiescent`). A job that has not started has nothing to do.
    pub fn quiescent(&self) -> bool {
        self.cell.get().is_none_or(Library::quiescent)
    }

    /// The grid's thumbnail height: the thumbnails are made at it. Set before or after the job starts; a change ends the
    /// thumbnail pass in progress after its batch.
    pub fn set_thumb_height(&self, height: ThumbHeight) {
        self.heights.set(height);
    }

    /// Which background work is on: a change applies from the job's next batch (or round, for a pass not yet started).
    /// Set before or after the job starts.
    pub fn set_features(&self, features: Features) {
        self.features.set(features);
    }

    /// The library, started on first use. Fails when a thread can't start; the next call tries again.
    pub fn start(&self) -> Result<&Library> {
        if let Some(library) = self.cell.get() {
            return Ok(library);
        }
        let start = self.start.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(library) = self.cell.get() {
            return Ok(library);
        }
        // The start is one span (`library.start`, info, owning its transactions' tallies), and its steps its children: the
        // keys, the parks and the services (`pg_library`), the writer, the pending scans and the leftovers (here).
        let span = pg_span::pg_span!(tracing::Level::INFO, "library.start", tally_scope = true);
        let _start = span.enter();
        let cache_opening = self.thumbs.is_opening();
        let library = Library::start(
            self.catalog_path.clone(),
            self.thumbs.clone(),
            self.heights.clone(),
            self.features.clone(),
            self.inbox.clone(),
            self.mounts().clone(),
            start.clone(),
        );
        let library = match library {
            Ok(library) => library,
            Err(e) => {
                tracing::warn!(
                    outcome = "failed",
                    error = %e,
                    "library.start: the library did not start; the next use tries again"
                );
                return Err(e);
            }
        };
        // The scans asked for before the app quit are walked now: their requests are kept until each complete walk ends.
        {
            let pending = pg_span::pg_span!(tracing::Level::INFO, "library.start.pending_scans");
            let _pending = pending.enter();
            match self.catalogs.with_catalog(|c| c.pending_scans()) {
                Ok(roots) => {
                    tracing::info!(
                        roots = roots.len(),
                        "library.start.pending_scans: the scans kept from the last run"
                    );
                    if !roots.is_empty() {
                        library.scan(roots);
                    }
                }
                Err(e) => self.inbox.post(Notice::RescanFailed { error: pg_model::notice::error_text(&e) }),
            }
        }
        // A queued Retry the inbox replayed has marked its files: the job is woken for them, now or as soon as the replay
        // finishes (`RetryWake` takes whichever comes second).
        self.retry_wake.start(library.job_waker());
        {
            let _leftovers = pg_span::pg_span!(tracing::Level::INFO, "library.start.leftovers").entered();
            self.retry_leftovers();
        }
        tracing::info!(outcome = "started", "library.start: the library is running");
        let running = self.cell.get_or_init(|| library);
        // A table change that came before the job was in its cell was not heard (the first read of the drives among them): the
        // coordinator compares its lanes again now, and the writer looks at the drives again.
        running.runner.mounts_changed();
        running.writer_mounts_changed();
        // Nor was the cache's opening, if it came in between: the passes may have found it still being opened.
        if cache_opening && !self.thumbs.is_opening() {
            running.runner.cache_opened();
        }
        watch_walks(&running.changes, Arc::downgrade(&self.mount_watch));
        Ok(running)
    }

    /// The drives' table was replaced: the running job's coordinator compares its lanes with it (a wake). A change before the job
    /// is running is not lost: `start` wakes the coordinator once the job is in its cell.
    pub(crate) fn mounts_changed(&self) {
        if let Some(library) = self.cell.get() {
            library.runner.mounts_changed();
            library.writer_mounts_changed();
        }
    }

    /// The thumbnail cache is open, or is not going to be: the running job's passes that waited for it run. A cache opened
    /// before the job is running is not lost: `start` looks at it once the job is in its cell.
    pub(crate) fn cache_opened(&self) {
        if let Some(library) = self.cell.get() {
            library.runner.cache_opened();
        }
    }

    /// The started library, if it has started. The folder operations scan through it, and do nothing with it until then.
    pub fn running(&self) -> Option<&Library> {
        self.cell.get()
    }

    /// Ratings and turns were queued for the files; a no-op until the library has started.
    pub fn wake_writer(&self) {
        if let Some(library) = self.running() {
            library.wake_writer();
        }
    }

    /// Wake the job (the user retried a pass's failed files); a no-op until the library has started.
    pub fn wake_job(&self) {
        if let Some(library) = self.running() {
            library.wake_job();
        }
    }

    /// Save cropped copies into `folder`; a no-op until the library has started.
    pub fn save_crops(&self, ids: Vec<FileId>, folder: PathBuf) {
        if let Some(library) = self.running() {
            library.save_crops(ids, folder);
        }
    }

    /// Cut the borders off these files' originals, in place, once the user has confirmed it (`confirmed`: the only
    /// caller that passes `true` is the confirmation dialog's accept). A no-op until the library has started.
    pub fn cut_borders(&self, ids: Vec<FileId>, confirmed: bool) {
        if let Some(library) = self.running() {
            library.cut_borders(ids, confirmed);
        }
    }

    /// Add a folder to the library, at the path given (exact): normalized, located on its volume, and scanned. Returns
    /// the folder (its location and its real path) and whether it was new; a folder already in the library is
    /// rescanned. A folder whose volume the table doesn't know may be on a drive that came since the drives were read: the
    /// drives are read again and the add tried once more (the wait is for that read, not for the catalog). An add made
    /// before the drives were first read waits for that read.
    ///
    /// The add is one span (`library.add_folder`, info, owning its transactions' tallies). Whether it waited for a read of
    /// the drives (`reread`) and whether it finished removals first (`finished_removals`) are said as events inside it.
    pub fn add_folder(&self, path: &std::path::Path) -> Result<Added> {
        let span = pg_span::pg_span!(
            tracing::Level::INFO,
            "library.add_folder",
            running = self.running().is_some(),
            tally_scope = true
        );
        let _add = span.enter();
        self.mount_watch.wait_known(Some(Instant::now() + ADD_WAIT), &|| false);
        let add = || -> Result<Added> {
            let mounts = self.mounts().table();
            self.catalogs.with_catalog(|c| Ok(pg_library::folders::add_folder(c, &mounts, path)))?.map_err(
                |e| match e {
                    AddError::Refused { folder, reason } => Error::FolderRefused { folder, reason },
                    AddError::Path(e) => Error::FolderPath(e),
                    AddError::Catalog(e) => Error::Catalog(e),
                },
            )
        };
        let added = match add() {
            // The volume isn't in the table: the drives are read again, and the add is tried once more when that read has
            // finished. A read that fails, or that doesn't finish in time, says so.
            Err(Error::FolderRefused { folder, reason: RefusedReason::NoStableIdentity })
                if self.mounts().table().locate(&folder).is_none() =>
            {
                tracing::info!(reread = true, "library.add_folder: the volume is unknown; the drives are read again");
                let ticket = self.mount_watch.request_read();
                match self.mount_watch.wait_for(ticket, Instant::now() + ADD_WAIT) {
                    Wait::Read => add()?,
                    Wait::Failed => return Err(Error::Failed("the drives could not be read".to_string())),
                    Wait::Timeout | Wait::Stopped => {
                        return Err(Error::FolderRefused { folder, reason: RefusedReason::NoStableIdentity });
                    }
                }
            }
            // A removal kept for its unfinished writes refuses the add. With the library not running nothing else finishes
            // it, so the removals are finished here, and the add is tried again.
            Err(Error::FolderRefused { .. }) if self.running().is_none() => {
                tracing::info!(
                    finished_removals = true,
                    "library.add_folder: the kept removals are finished here first"
                );
                self.finish_removals_here()?;
                add()?
            }
            result => result?,
        };
        // A new folder's root may be the first location on its volume, which makes the volume's row: the records worker
        // writes the drive's name into it now, as nothing else would (a volume with no row is not retried).
        if added.new {
            self.mount_watch.volume_rows_changed();
        }
        // The scan is asked for in the catalog before the job is asked: a scan the app quits before it finishes is walked at
        // the next start. A request that can't be kept is said, and the scan still runs now.
        if let Err(e) = self.record_scans(std::slice::from_ref(&added.location)) {
            self.inbox.post(Notice::RescanFailed { error: pg_model::notice::error_text(&e) });
        }
        match self.running() {
            Some(library) => {
                library.scan(vec![added.location.clone()]);
            }
            // The folder is in the library, and its scan is kept for the library's start: the inbox says so, at the add.
            None => {
                self.inbox.post(Notice::LibraryUnavailable {
                    error: "the folder was added, but the library isn't running, so it will be scanned when it starts"
                        .to_string(),
                });
            }
        }
        Ok(added)
    }

    /// Records that `roots` are asked to be scanned (`Catalog::request_scan`): the request is kept in the catalog until
    /// the folder's complete walk ends, so a scan the app quits before it finishes runs at the next start.
    fn record_scans(&self, roots: &[Location]) -> Result<()> {
        for root in roots {
            self.catalogs.with_catalog(|c| c.request_scan(root))?;
        }
        Ok(())
    }

    /// Deletes the temp file at `temp` that a discard or a removal left behind. Deleted, or gone, its record is dropped;
    /// when it can't be deleted (its drive isn't connected, or it is in use) the record stays for the next start, and its
    /// location is returned so the caller says so.
    fn unlink_leftover(&self, temp: &Location) -> Option<Location> {
        unlink_leftover(&self.catalogs, &self.mounts().table(), temp)
    }

    /// Tries again the temp files that earlier discards and removals left behind (`temp_leftovers`), at the start: a temp
    /// that was in use then is deleted once it is not. A failure stays recorded; the discard that left it said so. They are
    /// deleted on a thread of their own, once the drives have been read: the start waits for neither.
    fn retry_leftovers(&self) {
        let leftovers = match self.catalogs.with_catalog(|c| c.temp_leftovers()) {
            Ok(leftovers) if leftovers.is_empty() => return,
            Ok(leftovers) => leftovers,
            Err(e) => {
                tracing::warn!("the temp files left behind weren't listed: {}", pg_model::error::chain(&e));
                return;
            }
        };
        let (catalogs, watch) = (Arc::clone(&self.catalogs), Arc::clone(&self.mount_watch));
        let spawned = std::thread::Builder::new().name("temp-leftovers".into()).spawn(move || {
            // Ends with the watch when the app closes first: the records stay for the next start.
            let mounts = watch.known(None, &|| false);
            if mounts.known() {
                let mut left = 0usize;
                for temp in &leftovers {
                    left += usize::from(unlink_leftover(&catalogs, &mounts, temp).is_some());
                }
                if left > 0 {
                    tracing::info!(
                        files = left,
                        "temp files left behind weren't deleted; the next start tries them again"
                    );
                }
            }
        });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "the thread that deletes the temp files left behind could not start");
        }
    }

    /// Remove a folder from the library for good, by its id (from the roots `Point::roots` reads): its files, their analyses,
    /// ratings and thumbnails, and its folders. `expected` is the folder the caller showed (its location, as the roots
    /// have it). The folder leaves the library at once (`Catalog::begin_removal`), and a scan of it in progress stops. Then the
    /// library's removal job parks the folder's lanes, hides its files and publishes `Change::Scanned` (the grid and the
    /// tree read again), and deletes them; when the library is not running, all of that runs here. Returns what the
    /// catalog found: [`Begun::Changed`] when the id names another folder now (nothing was changed).
    pub fn remove_folder(&self, id: RootId, expected: &Location) -> Result<Begun> {
        let begun = self.catalogs.with_catalog(|c| c.begin_removal(id, expected))?;
        if let Begun::Started { location: path, volumes } = &begun {
            match self.running() {
                Some(library) => {
                    // The lanes that read the folder are parked before the removal's files are hidden: from now on no lane
                    // works on them (section 1, D1). The removal job takes its own holds, hides the files, and publishes
                    // `Change::Scanned` then: that is when the grid and the tree stop showing them.
                    library.park_removal(path, volumes);
                    library.stop_scans_under(path);
                    library.wake_removals();
                }
                None => {
                    // The removal is committed, so the folder has left the library whatever the finish comes to: a failure
                    // is said, and the caller still reads the list as it is now.
                    if let Err(e) = self.finish_removals_here() {
                        let error = pg_model::notice::error_text(&e);
                        self.inbox.post(Notice::FolderNotRemoved { error });
                    }
                }
            }
        }
        Ok(begun)
    }

    /// Finishes the removals not finished, on the caller, for when the library is not running to do it. Nothing is done
    /// when no removal is pending.
    fn finish_removals_here(&self) -> Result<()> {
        let finished = self.catalogs.with_catalog(|c| {
            if c.removal_markers()?.is_empty() {
                return Ok(None);
            }
            let _pass =
                pg_span::pg_span!(tracing::Level::INFO, "pass.removal", pass = "removal", tally_scope = true).entered();
            pg_library::removals::finish(c, &self.thumbs, &mut |_| true)
                .map(Some)
                .map_err(|e| pg_catalog::Error::Step { what: pg_model::error::chain(&e), source: Box::new(e) })
        })?;
        if let Some(finished) = finished {
            self.swept(&finished.swept);
        }
        Ok(())
    }

    /// The folders whose removal is not finished, with the rows each keeps for an unfinished write (`Catalog::removal_markers`).
    pub fn pending_removals(&self) -> Result<Vec<(Location, u64)>> {
        let markers = self.catalogs.with_catalog(|c| c.removal_markers())?;
        Ok(markers.into_iter().map(|m| (m.location, m.deferred)).collect())
    }

    /// Gives up a removal kept for its unfinished writes (`Catalog::discard_removal`): the changes are dropped, their temp
    /// files are unlinked (one that can't be is logged), and the thumbnails of the files are dropped. `false` when no such
    /// removal is pending.
    pub fn discard_removal(&self, path: &Location) -> Result<bool> {
        let Some(discarded) = self.catalogs.with_catalog(|c| c.discard_removal(path))? else { return Ok(false) };
        // Each temp is the only copy of an edit the user made. One that can't be deleted now stays recorded as a leftover
        // (the catalog kept it in the discard's transaction), is deleted at the next start, and is said here.
        for temp in &discarded.temps {
            if let Some(temp) = self.unlink_leftover(temp) {
                // One on a drive that isn't connected waits for the drive; any other that can't be deleted is in use (or worse).
                let away = self.mounts().table().full(&temp).is_none();
                self.inbox.post(if away {
                    Notice::TempWaits { path: temp }
                } else {
                    Notice::TempLeftBehind { path: temp }
                });
            }
        }
        // The thumbnails of the files the discard dropped (section 10, D11). A sweep that fails is said as its own state,
        // not as this discard's failure: the files are gone, and a later sweep drops their thumbnails.
        // The catalog is opened again for the sweep, after the discard has committed: a sweep that cannot run is told the same
        // way, and the discard still reports success.
        match self.catalogs.with_catalog(|c| Ok(pg_library::removals::sweep_orphans(&self.thumbs, c))) {
            Ok(swept) => self.swept(&swept),
            Err(e) => {
                let error = pg_model::notice::error_text(&e);
                self.inbox.post(Notice::CacheNotSwept { error });
            }
        }
        Ok(true)
    }

    /// A sweep's outcome, told through the inbox (section 10, D12): a failure is the kept `CacheNotSwept` state, and a
    /// sweep that ran clears it. A caller that finishes a removal itself (`pg_driver`, over a library that is not running)
    /// tells its sweep here too.
    pub fn swept(&self, outcome: &pg_library::Result<usize>) {
        match outcome {
            Ok(_) => self.inbox.resolve(Trigger::Op(Op::Sweep)),
            Err(e) => self.inbox.post(Notice::CacheNotSwept { error: pg_model::notice::error_text(e) }),
        }
    }

    /// Scan every library folder again (new, changed, moved and deleted files). The folders are read here, on the caller's
    /// thread; the window reads them on the point lane and calls `scan_roots` itself.
    pub fn rescan(&self) -> Result<()> {
        let roots: Vec<Location> =
            self.catalogs.with_catalog(|c| Ok(c.roots()?.into_iter().map(|r| r.location).collect()))?;
        self.scan_roots(roots)
    }

    /// Scan the library's folders `roots` again (new, changed, moved and deleted files); the caller reads them from the
    /// catalog. The scans are recorded in the catalog, a write, so the window calls this off its own thread.
    /// An error when the library is not running, since nothing is scanned then: the caller says so.
    pub fn scan_roots(&self, roots: Vec<Location>) -> Result<()> {
        match self.running() {
            Some(library) => {
                self.record_scans(&roots)?;
                library.scan(roots);
                Ok(())
            }
            None => Err(Error::Failed("the library isn't running, so no folder was scanned".to_string())),
        }
    }

    /// Turn `file_id` by `turns` quarter turns (clockwise, as the grid shows it) and queue the rotation for the file.
    /// Returns the file's queued turns now, the catalog's total, and the file's `turns_queued` counter as the write left
    /// it: the count of the quarter turns queued for the file, which a grid read carries (`Catalog::queue_rotation`).
    pub fn turn(&self, file_id: FileId, turns: pg_model::turns::Turns) -> Result<(pg_model::turns::Turns, u64)> {
        let queued = self.catalogs.with_catalog(|c| c.queue_rotation(file_id, turns))?;
        self.wake_writer();
        Ok(queued)
    }

    /// Stop the library; an error when the job was still running after its wait.
    pub fn stop(&self) -> Result<()> {
        match self.running() {
            Some(library) if !library.stop() => Err(Error::Failed(
                "background job still running at exit: its last changes are merged at the next open".to_string(),
            )),
            _ => Ok(()),
        }
    }

    /// Whether the job's threads have all ended, after a [`LibraryService::stop`]: the stop is asked again with no wait,
    /// so it only looks (a job not started has ended). Called before anything shuts under the job only: on a running job
    /// it is a stop.
    pub(crate) fn ended(&self) -> bool {
        self.running().is_none_or(|library| library.stop_within(Duration::ZERO))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_model::notice::KeyBuf;

    /// What the library tells its sink, in order, by code.
    #[derive(Default)]
    struct Recording {
        calls: Mutex<Vec<String>>,
    }

    impl Recording {
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl NoticeSink for Recording {
        fn post(&self, notice: Notice) {
            self.calls.lock().unwrap().push(format!("post {}", notice.code()));
        }
        fn replace(&self, scope: KeyBuf, notices: Vec<Notice>) {
            self.calls.lock().unwrap().push(format!("replace {} {}", scope.code, notices.len()));
        }
        fn resolve(&self, trigger: Trigger) {
            self.calls.lock().unwrap().push(format!("resolve {trigger:?}"));
        }
        fn poke(&self) {}
    }

    fn library(name: &str) -> (Library, Arc<Recording>, PathBuf) {
        let (dir, layout) = crate::test_support::catalog_home(name);
        let thumbs = Arc::new(ThumbCache::disabled());
        let sink = Arc::new(Recording::default());
        let heights = HeightCell::default();
        heights.set(ThumbHeight::new(100).expect("a height in range"));
        let library = Library::start(
            layout.catalog_path(),
            thumbs,
            heights,
            FeatureCell::new(Features::ALL),
            sink.clone(),
            pg_platform::testing::system_mounts().0,
            StartConfig::default(),
        )
        .unwrap();
        (library, sink, dir)
    }

    // A start clears the writer's states an earlier run kept, before anything the new writer could post.
    #[test]
    fn a_start_clears_the_writers_states_first() {
        let (library, sink, dir) = library("library-start");
        assert_eq!(sink.calls()[..1], ["resolve Status"]);
        assert!(library.stop());
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // `write-stopped` is posted where the restarts run out, once; a writer stopped at shutdown posts nothing.
    #[test]
    fn write_stopped_is_posted_once_where_the_writer_is_given_up() {
        let (library, sink, dir) = library("library-given-up");
        {
            let mut slot = library.writer().expect("the library has a writer");
            assert!(slot.writer.stop(JOB_STOP_WAIT), "an idle writer stops in time");
            slot.restarts = MAX_RESTARTS;
            library.tend(&mut slot);
            assert!(slot.given_up);
            library.tend(&mut slot);
        }
        assert!(library.status().writer_stopped);
        let stopped = |sink: &Recording| sink.calls().iter().filter(|c| *c == "post write-stopped").count();
        assert_eq!(stopped(&sink), 1);
        assert!(library.stop());
        assert_eq!(stopped(&sink), 1, "a stop posts nothing");
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A restart posts nothing: a writer that has ended is started again once its wait is over, and that is not news
    /// (only giving up is, and that has its own test).
    #[test]
    fn a_restart_posts_nothing() {
        let (library, sink, dir) = library("library-restart");
        // Only posts count: the job's own rounds resolve notices on their own schedule, while this test runs.
        let posts = |sink: &Recording| sink.calls().iter().filter(|c| c.starts_with("post")).count();
        let before = posts(&sink);
        {
            let mut slot = library.writer().expect("the library has a writer");
            assert!(slot.writer.stop(JOB_STOP_WAIT), "an idle writer stops in time");
            // Its wait is over: the restart is due now.
            slot.retry_at = Some(Instant::now());
            library.tend(&mut slot);
            assert_eq!(slot.restarts, 1);
            assert!(!slot.given_up);
            assert!(slot.writer.is_running(), "the writer was started again");
        }
        assert_eq!(posts(&sink), before, "a restart posts nothing: {:?}", sink.calls());
        assert!(library.stop());
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A writer that has run for `RESTART_RESET` is healthy: its restart count starts over, so its next failure gets the
    /// first wait again. A writer that has not run that long keeps its count.
    #[test]
    fn a_healthy_writer_starts_its_restart_count_over() {
        let (library, sink, dir) = library("library-healthy");
        let before = sink.calls().len();
        {
            let mut slot = library.writer().expect("the library has a writer");
            slot.restarts = MAX_RESTARTS - 1;
            slot.started = Instant::now();
            library.tend(&mut slot);
            assert_eq!(slot.restarts, MAX_RESTARTS - 1, "a writer that just started keeps its count");
            slot.started = Instant::now().checked_sub(RESTART_RESET).expect("the clock is older than a minute");
            library.tend(&mut slot);
            assert_eq!(slot.restarts, 0, "a writer that ran for RESTART_RESET starts its count over");
            assert!(!slot.given_up);
        }
        assert_eq!(sink.calls().len(), before, "a reset posts nothing: {:?}", sink.calls());
        assert!(library.stop());
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// The writer's `write-stopped` state of one run is cleared by the next run's start, which is the healthy restart:
    /// the start resolves the status triggers before its writer can post, and the writer it starts is running and not
    /// given up. (The notice's resolver is `Trigger::Status`, as `write-stopped` is in the model.)
    #[test]
    fn a_restart_after_a_given_up_writer_resolves_the_status_before_its_writer_posts() {
        let (first, first_sink, dir) = library("library-restart-given-up");
        {
            let mut slot = first.writer().expect("the library has a writer");
            assert!(slot.writer.stop(JOB_STOP_WAIT), "an idle writer stops in time");
            slot.restarts = MAX_RESTARTS;
            first.tend(&mut slot);
            assert!(slot.given_up);
        }
        assert!(first_sink.calls().iter().any(|call| call == "post write-stopped"));
        assert!(first.stop());

        // The next run, on the same catalog.
        let layout = pg_library::layout::Layout::in_home(&dir);
        let thumbs = Arc::new(ThumbCache::disabled());
        let sink = Arc::new(Recording::default());
        let heights = HeightCell::default();
        heights.set(ThumbHeight::new(100).expect("a height in range"));
        let second = Library::start(
            layout.catalog_path(),
            thumbs,
            heights,
            FeatureCell::new(Features::ALL),
            sink.clone(),
            pg_platform::testing::system_mounts().0,
            StartConfig::default(),
        )
        .unwrap();
        assert_eq!(sink.calls()[..1], ["resolve Status"]);
        assert!(!second.status().writer_stopped, "the new run's writer is not given up");
        assert!(!sink.calls().iter().any(|c| c == "post write-stopped"), "{:?}", sink.calls());
        assert!(second.stop());
        pg_testkit::remove_app_folder(&dir).unwrap();
    }
}
