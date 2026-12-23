//! The app's background job: one lane per drive, each a thread that runs the round of passes over its volumes (`lane`,
//! `passes`), and the coordinator that plans the lanes from the drives the library's folders are on (`coordinator`,
//! `lanes`). Folders on two drives are walked and processed at once; folders on one drive go one after the other, since two
//! readers on one spindle fight over its head.
//!
//! A new request (a folder added, a rescan) stops the round in progress at its next file, on the lane of its folder; a new
//! thumbnail height or a feature turned on or off does not stop a round, but the pass it concerns ends after its batch (each
//! watches the value it runs for). A pass commits what it has and the next round starts with the new work. Every pass is
//! resumable from the catalog, so stopping costs nothing but the batch in flight. The notices the lanes share are told
//! through `tally`, which says what all the lanes say together.

use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::{Error, Result};
use pg_catalog::{Catalog, Role};
use pg_jobs::NoticeSink;
use pg_jobs::control::Control;
use pg_jobs::events::Bus;
use pg_model::ids::FileId;
use pg_model::job::Change;
use pg_model::location::Location;
use pg_model::progress::{PassPhase, Progress};
use pg_platform::drive::{Drives, SystemDrives};
use pg_platform::mounts::Mounts;
use pg_platform::native::PATH_RULES;
use pg_thumbcache::ThumbCache;

use crate::coordinator::Lanes;
use crate::mask::{PassKind, PassMask};
use crate::shared::{FeatureCell, Generation, HeightCell, Pins, Shared};
use crate::tuning::{ProfileStore, TuningLog};
use pg_model::progress::{LaneProgress, UnlanedRoot};

/// The settings a job starts with: the counts a developer pins for the run, the passes a round runs, where the lanes keep
/// what they learn of their drives, and who is told when a lane's reader count changes. The handles the job shares (the
/// cells, the change bus, the notices, the drives) are arguments of [`Runner::start`], not settings.
#[derive(Clone, Default)]
pub struct RunnerConfig {
    /// The reads in flight, pinned for the run (a developer's sweep). `None`: each lane tunes its own (`tuning`); a pinned
    /// run tunes nothing and writes no learned profile.
    pub pin_readers: Option<NonZeroUsize>,
    /// The decode threads, pinned for the run. `None` keeps the default (one per logical CPU).
    pub pin_workers: Option<NonZeroUsize>,
    /// The passes each round runs. Every pass by default; a pass left out is skipped in the real round.
    pub passes: PassMask,
    /// Where the lanes keep the reader counts they learned (the app's `drive-profiles.json`). `None`: each run starts from
    /// the drive kinds' priors, and keeps nothing.
    pub profiles: Option<Arc<dyn ProfileStore>>,
    /// Told one line for each change of a lane's reader count (the app logs it, for the dev-mode log view: the library
    /// writes no log of its own).
    pub on_tuning: Option<TuningLog>,
}

impl std::fmt::Debug for RunnerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunnerConfig")
            .field("pin_readers", &self.pin_readers)
            .field("pin_workers", &self.pin_workers)
            .field("passes", &self.passes)
            .field("profiles", &self.profiles.is_some())
            .field("on_tuning", &self.on_tuning.is_some())
            .finish()
    }
}

/// The background job the module comment describes. It holds the lanes, one per drive the library's folders are on.
pub struct Runner {
    pub(crate) lanes: Arc<Lanes>,
    /// The connection [`Runner::quiescent`] reads with, opened on its first call and kept (a harness polls it often): `None`
    /// until then, and again after a read failed on it.
    quiet: std::sync::Mutex<Option<Catalog>>,
}

/// Wakes a job from any thread ([`Runner::waker`]). It holds the lanes weakly, so a handle does not keep a stopped job
/// alive, and a wake after the job has stopped does nothing.
#[derive(Clone)]
pub struct JobWaker {
    lanes: std::sync::Weak<Lanes>,
}

impl JobWaker {
    /// Starts a round on every lane, as [`Runner::wake`] does. The wake's tag is `wake` (`lane.wait`'s `woken_by`).
    pub fn wake(&self) {
        self.wake_by("wake");
    }

    /// [`JobWaker::wake`], tagged `by` (the caller's name: the inbox's retry, the app's own wake).
    pub fn wake_by(&self, by: &'static str) {
        if let Some(lanes) = self.lanes.upgrade() {
            lanes.wake_all(true, by);
        }
    }
}

impl Runner {
    /// Start the job. It makes a lane for each drive the library's folders are on, as the drives are found out; each lane
    /// begins by importing whatever is pending on its drive, and makes the thumbnails still missing at the height `heights`
    /// holds (none until one is set). `features` says which background work is on (the borders, the duplicates). What it
    /// changes is published on `changes` (`Change`), and what it tells the user goes to `notices`, which is poked whenever a
    /// pass changes the failure ledger (`Control::ledger_changed`). `mounts` is where the volumes are mounted, by which each
    /// folder's full path is made. `config` holds the run's settings (`RunnerConfig`). An
    /// error if the job's threads can't be started.
    #[expect(clippy::too_many_arguments, reason = "the job's handles, and its settings: each is a distinct argument")]
    pub fn start(
        catalog_path: PathBuf,
        thumbs: Arc<ThumbCache>,
        heights: HeightCell,
        features: FeatureCell,
        changes: Arc<Bus<Change>>,
        notices: Arc<dyn NoticeSink>,
        mounts: Arc<Mounts>,
        config: RunnerConfig,
    ) -> Result<Runner> {
        Runner::start_with_drives(
            catalog_path,
            thumbs,
            heights,
            features,
            changes,
            notices,
            (Arc::new(SystemDrives), mounts),
            config,
        )
    }

    /// [`Runner::start`] with the drives the library's roots are on asked of `drives` (the system's, or a test's), and
    /// their volumes' mounts of `mounts` (each folder's full path is made from its location by the table as it is when
    /// it is walked or read).
    #[expect(clippy::too_many_arguments, reason = "the job's handles, and its settings: each is a distinct argument")]
    pub fn start_with_drives(
        catalog_path: PathBuf,
        thumbs: Arc<ThumbCache>,
        heights: HeightCell,
        features: FeatureCell,
        changes: Arc<Bus<Change>>,
        notices: Arc<dyn NoticeSink>,
        (drives, mounts): (Arc<dyn Drives + Send + Sync>, Arc<Mounts>),
        config: RunnerConfig,
    ) -> Result<Runner> {
        let shared = Shared::new(catalog_path, thumbs, heights.clone(), features.clone(), notices, changes, mounts);
        Runner::start_built(shared, heights, features, drives, config)
    }

    /// A runner over the test's hooks (`hooks`), in place before the job starts, so a hook holds even the removal the
    /// library starts with. The change bus and the notices are a test's own.
    #[cfg(test)]
    pub(crate) fn start_hooked(
        catalog_path: PathBuf,
        thumbs: Arc<ThumbCache>,
        heights: HeightCell,
        features: FeatureCell,
        drives: Arc<dyn Drives + Send + Sync>,
        hooks: Arc<crate::shared::TestHooks>,
    ) -> Result<Runner> {
        let mut shared = Shared::new(
            catalog_path,
            thumbs,
            heights.clone(),
            features.clone(),
            pg_jobs_testkit::RecordingSink::new(),
            Arc::new(Bus::new(64)),
            pg_platform::testing::system_mounts().0,
        );
        shared.hooks = hooks;
        Runner::start_built(shared, heights, features, drives, RunnerConfig::default())
    }

    /// The job over `shared`, started: its lanes, its coordinator, its crop thread, and its hide and delete jobs. The settings
    /// are in place before the lanes start, so the first round already runs with them.
    ///
    /// The settings the job starts with are one `library.config` record (C14): the pinned counts, the passes, the pass
    /// options (readers, workers, slots, priority), whether the readers are tuned and the profiles kept, the CPU permits the
    /// lanes share, the drives' and the heights' state, and the coordinator's own constants (the probe deadline, the waits
    /// it retires and retries with, the rechecks).
    fn start_built(
        shared: Shared,
        heights: HeightCell,
        features: FeatureCell,
        drives: Arc<dyn Drives + Send + Sync>,
        config: RunnerConfig,
    ) -> Result<Runner> {
        shared.passes.set(config.passes);
        let mut shared = shared;
        let pins = Pins { readers: config.pin_readers, workers: config.pin_workers };
        shared.options = crate::shared::pinned_options(pins)
            .map_err(|refused| Error::step(format!("the pinned counts {pins:?} are refused"), refused))?;
        shared.pinned = pins.readers.is_some();
        shared.profiles = config.profiles;
        shared.on_tuning = config.on_tuning;
        log_config(&shared, &heights, &features, pins);
        register_gauges(&shared.catalog_path, shared.thumbs.path());
        let shared = Arc::new(shared);
        let root = Arc::new(Control::new());
        let announce = shared.changes.clone();
        root.on_change(move || announce.publish(Change::Progress))?;
        // The inbox reads the ledger again when a pass changed it, within the pass, not only at the round's end.
        let ledger = shared.notices.clone();
        root.on_ledger_change(move || ledger.poke())?;
        let lanes = Lanes::start(shared, root, drives)?;
        // A new height or a change of features wakes every lane; the passes they concern end after their batch, and the next
        // round reads the new values.
        heights.listen(wake_all_lanes(&lanes, "height"));
        features.listen(wake_all_lanes(&lanes, "features"));
        Ok(Runner { lanes, quiet: std::sync::Mutex::new(None) })
    }

    /// Stop the job after the file (or the batch) in progress, as a new request does, and wait for its threads to end, for at
    /// most `timeout`: their connections close with them. `false` if one is still running then; it ends with the process,
    /// and the WAL it left is merged at the next open.
    pub fn stop(&self, timeout: Duration) -> bool {
        self.lanes.stop(timeout)
    }

    /// Scan these folders (normalized), then import and thumbnail what they hold.
    pub fn scan(&self, roots: Vec<Location>) {
        self.lanes.request_scans(roots);
    }

    /// A library folder was removed: the scans asked for under `root` are dropped, and one walking a folder under it is
    /// woken. That walk writes nothing more: the removal took its lease (`Catalog::remove_root`), so its next write
    /// ends it as `ScanError::Removed`, and it isn't asked for again, as the folder is no longer in the library.
    pub fn stop_scans_under(&self, root: &Location) {
        self.lanes.stop_scans_under(root);
    }

    /// A removal began (`Catalog::begin_removal`): its lanes are parked on the folder's volumes now, so no lane starts a
    /// round on them before the removal hides the folder's files (section 1, D1). Does not wait.
    pub fn park_removal(&self, path: &Location, volumes: &pg_model::removal::Volumes) {
        self.lanes.park_removal(path, volumes);
    }

    /// Save cropped copies of these files' borders into `folder` (`pg_crop::save`), before anything else.
    pub fn save_crops(&self, ids: Vec<FileId>, folder: PathBuf) {
        self.lanes.request_crop(ids, folder);
    }

    /// Cut the borders off the originals of these files, in place (`pg_crop::cut`), after the copies asked for. Nothing
    /// is queued unless `confirmed`: the originals change, and only the user's confirmation says they may.
    pub fn cut_borders(&self, ids: Vec<FileId>, confirmed: bool) {
        if confirmed {
            self.lanes.request_cut(ids);
        }
    }

    /// A folder was taken out of the library (`Catalog::begin_removal`): the hide job hides its folder now, and not only at
    /// its next recheck. The delete job deletes the hidden files after it, on its own thread.
    pub fn wake_removals(&self) {
        self.lanes.wake_removals();
    }

    /// The catalog has new work outside a scan (a file turned in place needs its analysis redone): every lane starts a round,
    /// and the running ones stop at their next file.
    pub fn wake(&self) {
        self.lanes.wake_all(true, "wake");
    }

    /// A handle that wakes the job from any thread, as [`Runner::wake`] does, for as long as the job runs.
    pub fn waker(&self) -> JobWaker {
        JobWaker { lanes: Arc::downgrade(&self.lanes) }
    }

    /// Files were turned in place: only the lanes of their volumes start again, so the other drives' rounds are not
    /// interrupted. Nothing is done for no files.
    pub fn wake_files(&self, ids: Vec<FileId>) {
        self.lanes.wake_files(ids);
    }

    /// The mount table was replaced: the coordinator compares each lane's stamps with the table, and asks the roots whose
    /// answers no longer hold again. Only a wake; a lane is stopped only where a stamp fails (`coordinator::stamp_lanes`).
    pub fn mounts_changed(&self) {
        self.lanes.mounts_changed();
    }

    /// The thumbnail cache the job was started with has been opened (`ThumbCache::fill`), or is not going to be: the passes
    /// that waited for it run now.
    pub fn cache_opened(&self) {
        self.lanes.cache_opened();
    }

    /// The lanes the job has now: one per physical drive its roots are on (`coordinator`), or one when they collapse.
    pub fn lanes(&self) -> usize {
        self.lanes.all().len()
    }

    /// Whether no lane is in a round now (for the measuring harness: it waits for the job to be idle).
    pub fn idle(&self) -> bool {
        self.lanes.all().iter().all(|lane| !lane.inner.ctl.in_round())
    }

    /// Whether the job has nothing left to do, and nothing that is owed is still running: no lane is in a round, no crop or cut
    /// is queued or running, no write is left, and no removal is unfinished. The folder walks count only while the scan pass
    /// runs (`set_passes`): a walk asked for while it is left out waits for the next run that includes it, as the work of any
    /// pass left out does, and is not a reason to wait here. A root with no lane (its drive is not there) keeps the job busy
    /// while its walk is asked for, so a run waiting for it times out rather than finishing early; but not a root refused where
    /// it is (its folder missing from its mounted volume, or its drive one no lane reads), which the folder ledger has. `false`
    /// when the catalog can't be read, and while the thumbnail cache is being opened, if the thumbnail pass runs.
    pub fn quiescent(&self) -> bool {
        if self.passes().contains(PassKind::Thumbs) && self.lanes.shared.thumbs.is_opening() {
            return false;
        }
        let scans = self.passes().contains(PassKind::Scans);
        let retiring = self.lanes.retiring();
        let lanes_quiet = self.lanes.all().iter().chain(&retiring).all(|lane| {
            !lane.inner.ctl.in_round() && (!scans || (lane.inner.scans().is_empty() && lane.inner.busy().is_empty()))
        });
        if !lanes_quiet || !self.lanes.unrouted(scans) {
            return false;
        }
        let (crop, _) = self.lanes.crop_snapshot();
        if crop.phase != PassPhase::Idle {
            return false;
        }
        // One connection for every call (a harness polls this often): opened on the first, and again after a failed read.
        let mut quiet = self.quiet.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if quiet.is_none() {
            *quiet =
                Catalog::open_for(&self.lanes.shared.catalog_path, PATH_RULES, Role::Lane, "library.quiescent").ok();
        }
        let Some(catalog) = quiet.as_ref() else { return false };
        let (left, markers) = (catalog.left_to_write(), catalog.removal_markers());
        if left.is_err() || markers.is_err() {
            *quiet = None;
        }
        left.is_ok_and(|left| left == 0) && markers.is_ok_and(|markers| markers.is_empty())
    }

    /// The passes each round runs (`RunnerConfig::passes`, or the last `set_passes`).
    pub fn passes(&self) -> PassMask {
        self.lanes.shared.passes.get()
    }

    /// Sets the passes each round runs. A round in progress keeps the set it began with; the next round uses this one. The
    /// passes left out are not run, and what they owe stays owed.
    pub fn set_passes(&self, passes: PassMask) {
        self.lanes.shared.passes.set(passes);
    }

    /// Pauses or resumes the whole run (every lane).
    pub fn set_paused(&self, paused: bool) {
        self.lanes.root.set_paused(paused);
    }

    /// Whether the whole run is paused.
    pub fn is_paused(&self) -> bool {
        self.lanes.root.is_paused()
    }

    /// Every lane's progress, in the lanes' order, each with its drive's label (`LaneProgress`). The library's one progress
    /// (`progress`) is the first of them that works.
    pub fn lane_progress(&self) -> Vec<LaneProgress> {
        self.lanes.progress_lines()
    }

    /// The library folders no lane reads now, each with why (`UnlanedRoot`): rows of the lanes' list beside the lanes' own.
    pub fn unlaned_roots(&self) -> Vec<UnlanedRoot> {
        self.lanes.unlaned()
    }

    /// The crop thread's progress and its time since work (`LaneProgress::since_work`): the crop is a row of its own.
    pub fn crop_progress(&self) -> (Progress, Option<Duration>) {
        self.lanes.crop_snapshot()
    }

    /// Pauses or resumes one lane (by its `LaneProgress::number`), leaving the others running. `false` when no lane has
    /// that number. The run's global pause (`set_paused`) still holds every lane.
    pub fn set_lane_paused(&self, number: usize, paused: bool) -> bool {
        self.lanes.set_lane_paused(number, paused)
    }

    /// The progress of the first job that is busy (the crop thread's, then the lanes' in order), for the app's one line.
    /// Idle when none is.
    pub fn progress(&self) -> Progress {
        self.lanes
            .controls()
            .iter()
            .map(|control| control.snapshot())
            .find(|progress| progress.phase != PassPhase::Idle)
            .unwrap_or_else(|| self.lanes.root.snapshot())
    }

    /// The generation of the library's state: it changes when the library's contents do.
    pub fn generation(&self) -> Generation {
        self.lanes.shared.generation()
    }

    /// Rounds finished so far, for the app to count them as stages: every lane's.
    pub fn rounds(&self) -> u64 {
        self.lanes.shared.rounds_ended()
    }

    /// The hide job's passes finished so far (a test waits for its first pass, which runs at the job's start).
    #[cfg(test)]
    pub(crate) fn hide_passes(&self) -> u64 {
        self.lanes.shared.hooks.hide_passes()
    }
}

/// The listener of a cell whose change wakes every lane, tagged `by`. The lanes are held weakly: the cell (held by the
/// library) must not keep the job alive.
fn wake_all_lanes(lanes: &Arc<Lanes>, by: &'static str) -> impl Fn() + Send + Sync + 'static {
    let weak = Arc::downgrade(lanes);
    move || {
        if let Some(lanes) = weak.upgrade() {
            lanes.wake_all(false, by);
        }
    }
}

/// Milliseconds of `d`, saturated, for the records.
fn duration_ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// The job's settings at its start, as one `library.config` record (info): see `Runner::start_built`. Read once.
fn log_config(shared: &Shared, heights: &HeightCell, features: &FeatureCell, pins: Pins) {
    let options = &shared.options;
    tracing::info!(
        pin_readers = pins.readers.map(NonZeroUsize::get),
        pin_workers = pins.workers.map(NonZeroUsize::get),
        passes = ?shared.passes.get(),
        readers_max = options.readers.max().get(),
        workers = options.workers.get(),
        slots = ?options.slots,
        priority = ?options.priority,
        tuned = !shared.pinned,
        profiles = shared.profiles.is_some(),
        cpu_permits = pg_jobs::pipeline::cpus(),
        height = heights.get().map(|h| h.get()),
        features = ?features.get(),
        retry_after_failure_ms = duration_ms(crate::coordinator::RETRY_AFTER_FAILURE),
        removal_recheck_ms = duration_ms(crate::coordinator::REMOVAL_RECHECK),
        upgrade_recheck_ms = duration_ms(crate::coordinator::UPGRADE_RECHECK),
        busy_retry_ms = duration_ms(crate::lane::BUSY_RETRY),
        demote_after = crate::lane::DEMOTE_AFTER,
        catalog = %shared.catalog_path.display(),
        thumbs = shared.thumbs.path().map(|p| p.display().to_string()),
        "library.config"
    );
}

/// Registers the gauges the watchdog reads on each snapshot: the catalog's file and its `-wal`, and the thumbs database
/// (sizes from the file system, so no connection and no lock is taken), the walks' `seen` rows (an atomic), and the
/// process's private bytes. Idempotent: the first registration of a name stays. The thumbs database is sized by the path
/// its cache has (`thumbs`; a disabled cache has none, and reads 0). SQLite's memory figures are not registered.
fn register_gauges(catalog_path: &std::path::Path, thumbs: Option<&std::path::Path>) {
    fn file_len(path: &std::path::Path) -> u64 {
        std::fs::metadata(path).map_or(0, |m| m.len())
    }
    let catalog = catalog_path.to_path_buf();
    let mut wal = catalog_path.as_os_str().to_owned();
    wal.push("-wal");
    let wal = PathBuf::from(wal);
    let thumbs = thumbs.map(std::path::Path::to_path_buf);
    pg_span::gauge("catalog.bytes", move || file_len(&catalog));
    pg_span::gauge("catalog.wal_bytes", move || file_len(&wal));
    pg_span::gauge("thumbs.db_bytes", move || thumbs.as_deref().map_or(0, file_len));
    pg_span::gauge("scan.seen_rows", pg_scan::seen_rows);
    pg_span::gauge("process.private_bytes", || pg_platform::process::stats().private_bytes);
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::atomic::Ordering;

    use pg_catalog::Catalog;
    use pg_jobs::pipeline::Options;
    use pg_jobs::schedule::{Pass, Step};
    use pg_jobs_testkit::{Call, Quiet, RecordingSink};
    use pg_model::features::Features;
    use pg_model::meter::Counter;
    use pg_model::notice::{FilePass, Key, Notice, Op, ScanNote, Trigger};
    use pg_model::size::ThumbHeight;
    use pg_platform::native::PATH_RULES;
    use pg_platform::priority::Priority;
    use pg_testkit::{Captured, Kind};
    use pg_thumbs::LedgerOutcome;

    use super::*;
    use crate::inner::Inner;
    use crate::lane::{DEMOTE_AFTER, Streak};
    use crate::passes::{Borders, Cx, Hashes, Pairing, Placeholders, Scans, Thumbs, after_pairing, cache_failure};
    use crate::shared::TestHooks;

    /// A height cell set to 64 pixels, as the grid asks at the start.
    fn height_64() -> HeightCell {
        let heights = HeightCell::default();
        heights.set(ThumbHeight::new(64).expect("a height in range"));
        heights
    }

    /// A height is held before anything listens, and each change to a different height wakes the job once; the same height
    /// again wakes nothing.
    #[test]
    fn a_height_is_held_and_each_change_wakes_the_job_once() {
        let heights = HeightCell::default();
        assert_eq!(heights.get(), None, "no height until the grid asks");
        let woke = Arc::new(Counter::default());
        let counter = woke.clone();
        heights.listen(move || counter.add(1));
        let at = |px| ThumbHeight::new(px).expect("a height in range");
        heights.set(at(220));
        heights.set(at(220));
        heights.set(at(440));
        assert_eq!(heights.get(), Some(at(440)));
        assert_eq!(woke.get(), 2, "one wake for each change of the height");
    }

    /// The features are held as they were set, and each change to other features wakes the job once; the same features
    /// again wake nothing.
    #[test]
    fn features_are_held_and_each_change_wakes_the_job_once() {
        let features = FeatureCell::new(Features::ALL);
        let woke = Arc::new(Counter::default());
        let counter = woke.clone();
        features.listen(move || counter.add(1));
        let no_duplicates = Features { borders: true, duplicates: false };
        features.set(Features::ALL);
        features.set(no_duplicates);
        features.set(no_duplicates);
        assert_eq!(features.get(), no_duplicates);
        assert_eq!(woke.get(), 1, "one wake for the change to other features");
    }

    /// A library folder `images` in a run folder, holding `names` (small PNGs), scanned and imported into the catalog
    /// beside it: the run folder, the catalog's path, and the library folder.
    fn library(prefix: &str, names: &[&str]) -> (PathBuf, PathBuf, Location) {
        library_sized(prefix, names, 8)
    }

    /// The system's mount table, by which the passes reach the run folders.
    fn mounts() -> Arc<pg_platform::mounts::MountTable> {
        pg_platform::testing::system_mounts().0.table()
    }

    /// The folder at `path` (in a run folder) as the catalog holds it.
    fn location(path: &Path) -> Location {
        pg_platform::testing::located(path).unwrap().1
    }

    /// [`library`], with square pictures of `side` pixels (the border detector looks at those of 64 or more).
    fn library_sized(prefix: &str, names: &[&str], side: u32) -> (PathBuf, PathBuf, Location) {
        let dir = pg_testkit::run_folder_with("scratch_library", prefix, &["images"]).unwrap();
        // A pattern, not a flat colour: a flat picture has too little PDQ quality to owe its pairs.
        let pixels: Vec<u8> =
            (0..side * side * 3).map(|i| u8::try_from(i.wrapping_mul(2_654_435_761) >> 24).unwrap()).collect();
        for name in names {
            std::fs::write(dir.join("images").join(name), pg_codec::fixtures::png_rgb(side, side, &pixels).unwrap())
                .unwrap();
        }
        let catalog_path = dir.join("catalog.sqlite");
        let mut c = Catalog::prepare(&catalog_path, crate::versions(), PATH_RULES).unwrap();
        let root = location(&dir.join("images"));
        assert!(c.add_root(&root).unwrap());
        assert!(pg_scan::scan(&mut c, &root, &mounts(), &Control::new()).unwrap().complete, "the scan completes");
        let roots: Vec<_> = c.roots().unwrap().iter().map(|r| r.id).collect();
        let options = Options::new(Priority::Normal);
        let imported = pg_import::import_while(&mut c, &mounts(), &options, &roots, &|| true, &Control::new()).unwrap();
        assert!(imported.complete, "the import completes");
        (dir, catalog_path, root)
    }

    /// With a feature off, its passes do nothing and what they owe stays owed: the Hashes and Pairing passes while
    /// duplicates is off, the Borders pass while borders is off. Turned back on, the Hashes pass makes the hashes owed.
    #[test]
    fn a_pass_whose_feature_is_off_does_nothing_and_its_work_stays_owed() {
        let (dir, catalog_path, _root) = library("runner-off", &["a.png"]);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache, sink);
        inner.shared.features.set(Features { borders: false, duplicates: false });
        let due = pg_catalog::fixture::state::borders_due(
            &Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap(),
            "a.png",
        )
        .unwrap();
        assert_eq!(run(&mut Hashes, &inner), Step::Done);
        assert_eq!(run(&mut Pairing, &inner), Step::Done);
        assert_eq!(run(&mut Borders, &inner), Step::Done);
        let c = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        assert_eq!(c.owed_hashes().unwrap(), 1, "the hashes stay owed while duplicates is off");
        assert_eq!(pg_catalog::fixture::state::borders_due(&c, "a.png").unwrap(), due, "the borders are not touched");

        inner.shared.features.set(Features { borders: false, duplicates: true });
        assert_eq!(run(&mut Hashes, &inner), Step::Done);
        assert_eq!(c.owed_hashes().unwrap(), 0, "turned on, the pass makes them");
    }

    /// One round makes the thumbnails, then the placeholders, then the hashes, then the pairs, then the borders: each
    /// pass's phase span closes in that order (`pg_testkit::capture`). A picture imported without its hashes
    /// owes all four, at a 300-pixel size the borders look at.
    #[test]
    fn a_round_makes_the_thumbnails_then_the_hashes_then_the_pairs_then_the_borders() {
        let (dir, catalog_path, _root) = library_sized("runner-order", &["a.png"], 300);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache, sink);
        let run = inner.ctl.run_id().to_string();
        let (round, records) = pg_testkit::capture(|| inner.round(&mut None, Streak::default()));
        assert!(!round.unwrap().said, "no pass of the round failed");
        assert_eq!(phase_order(&records, &run), ["thumbs", "placeholders", "hashes", "pairs", "borders"]);
    }

    /// The passes of the run `run` (its number, `Control::run_id`) whose phase spans closed, in the order they closed,
    /// among the four the round's order is about (a pass that ends with nothing to do closes its span too, and says so as
    /// the others do). Only span closes count: each phase is one span, named `phase.<name>` (`pg_jobs::control`), and the
    /// run's own phases carry its number as `run`.
    fn phase_order(records: &[Captured], run: &str) -> Vec<&'static str> {
        records
            .iter()
            .filter(|record| record.kind == Kind::Close && record.field("run") == Some(run))
            .filter_map(|record| match record.name.as_str() {
                "phase.thumbs" => Some("thumbs"),
                "phase.placeholders" => Some("placeholders"),
                "phase.hashes" => Some("hashes"),
                "phase.pairing" => Some("pairs"),
                "phase.borders" => Some("borders"),
                _ => None,
            })
            .collect()
    }

    /// A lane's round ends with a PASSIVE checkpoint on the catalog it used, so the round's writes leave the WAL (section 11).
    #[test]
    fn a_lane_round_checkpoints_the_wal_at_its_end() {
        let (dir, catalog_path, _root) = library_sized("runner-checkpoint", &["a.png"], 300);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache, sink);
        let mut conn = None;
        let round = inner.round(&mut conn, Streak::default()).unwrap();
        assert!(!round.said, "no pass of the round failed");
        assert!(conn.as_ref().expect("the round keeps its catalog").passive_checkpoints() >= 1);
    }

    /// A thumbnail cache that refuses its batch is said (`CacheNotStored`), and the round goes on: the hashes, the pairs
    /// and the borders still run after the thumbnails. The round is a failed one for the backoff (section 10, D7), with no
    /// `RoundFailed` of its own: the cache's state says it.
    #[test]
    fn a_thumbnail_cache_error_is_said_and_the_round_goes_on() {
        let (dir, catalog_path, _root) = library_sized("runner-cache-error", &["a.png"], 300);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        pg_thumbcache::fault::refuse_stores(&dir.join("thumbs.sqlite")).unwrap();
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache, sink.clone());
        let run = inner.ctl.run_id().to_string();
        let (ran, records) = pg_testkit::capture(|| inner.round(&mut None, Streak::default()));
        assert!(ran.unwrap().said, "the cache's failure makes the round a failed one");
        let posted = sink.posted();
        assert!(
            posted.iter().any(|n| matches!(n, Notice::CacheNotStored { error } if error.contains("refuses"))),
            "{posted:?}"
        );
        assert!(!posted.iter().any(|n| matches!(n, Notice::RoundFailed { .. })), "{posted:?}");
        assert_eq!(phase_order(&records, &run), ["thumbs", "placeholders", "hashes", "pairs", "borders"]);
    }

    /// The thumbnail cache beside the catalog, holding at most `cap` bytes (`None`: the default), leaked as the job's
    /// is, with the watch on its events.
    fn thumbs(dir: &Path, catalog_path: &Path, cap: Option<i64>) -> (Arc<ThumbCache>, Quiet<pg_thumbcache::Event>) {
        let id = Catalog::open(catalog_path, PATH_RULES, Role::Keeper).unwrap().catalog_id().unwrap();
        let (events, quiet) = Quiet::bus();
        let cap = cap.and_then(pg_model::cache::ThumbCap::from_bytes);
        let cache =
            ThumbCache::open(&dir.join("thumbs.sqlite"), &id, cap, pg_model::versions::THUMBS_VERSION, events).unwrap();
        (Arc::new(cache), quiet)
    }

    /// The job's state without its thread: the test runs its passes one by one. Its lane holds the catalog's roots, as
    /// the coordinator gives a lane its roots (a lane with none reads nothing).
    fn job(catalog_path: &Path, thumbs: Arc<ThumbCache>, sink: Arc<RecordingSink>) -> Inner {
        let shared = Shared::new(
            catalog_path.to_path_buf(),
            thumbs,
            height_64(),
            FeatureCell::new(Features::ALL),
            sink,
            Arc::new(Bus::new(16)),
            pg_platform::testing::system_mounts().0,
        );
        let inner = Inner::new(Arc::new(shared), 0, Arc::new(Control::new()), Arc::new(|_: crate::inner::Handed| {}));
        let catalog = Catalog::open(catalog_path, PATH_RULES, Role::Keeper).unwrap();
        let roots: Vec<_> = catalog.roots().unwrap().iter().map(|r| r.id).collect();
        inner.set_roots(roots);
        inner
    }

    /// Run `pass` once on a connection of its own, as a round does.
    fn run(pass: &mut dyn for<'a> Pass<Cx<'a>>, inner: &Inner) -> Step {
        let mut catalog = Catalog::open(&inner.shared.catalog_path, PATH_RULES, Role::Keeper).unwrap();
        pass.run(&mut Cx { inner, catalog: &mut catalog, said: &mut false, import_reads: None, demoted: false })
            .unwrap()
    }

    /// Runs `diskpart` on `commands`, as a script named `name` in `dir`.
    fn diskpart(dir: &Path, name: &str, commands: &str) {
        let script = dir.join(format!("{name}.txt"));
        std::fs::write(&script, commands).unwrap();
        let out = std::process::Command::new("diskpart").arg("/s").arg(&script).output().unwrap();
        assert!(
            out.status.success(),
            "diskpart {name} failed: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// Detaches the test disk when dropped, so a failed assertion leaves nothing attached.
    struct Attached {
        dir: PathBuf,
        vhd: PathBuf,
    }

    impl Drop for Attached {
        fn drop(&mut self) {
            // A drop can't return an error: a VHD that stays attached is said, so the next run can be explained by it.
            let commands = format!("select vdisk file=\"{}\"\ndetach vdisk\n", self.vhd.display());
            let script = self.dir.join("detach-drop.txt");
            if let Err(e) = std::fs::write(&script, commands) {
                eprintln!("the detach script for {} is not written: {e}", self.vhd.display());
                return;
            }
            match std::process::Command::new("diskpart").arg("/s").arg(&script).output() {
                Ok(out) if out.status.success() => {}
                Ok(out) => eprintln!(
                    "diskpart does not detach {}: {}",
                    self.vhd.display(),
                    String::from_utf8_lossy(&out.stdout)
                ),
                Err(e) => eprintln!("diskpart can't run to detach {}: {e}", self.vhd.display()),
            }
        }
    }

    /// A library on a virtual disk, detached and attached again under another folder: the detach makes its files offline
    /// (present in the catalog, not missing), and the attach brings the same rows back. Elevated: diskpart makes and
    /// attaches the disk.
    #[test]
    #[ignore = "elevated shell and a test VHD"]
    fn elevated_a_detached_library_is_offline_and_comes_back_with_its_files() {
        let dir = pg_testkit::run_folder("scratch_library", "vhd-detach").unwrap();
        let vhd = dir.join("library.vhd");
        let first = dir.join("first");
        let second = dir.join("second");
        // The holder the scans read through; its writer reads the drives again after each attach or detach.
        let (system, writer) = pg_platform::testing::system_mounts();
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let pixels: Vec<u8> = (0..8 * 8 * 3).map(|i| u8::try_from(i % 251).unwrap()).collect();
        diskpart(
            &dir,
            "make",
            &format!(
                "create vdisk file=\"{v}\" maximum=64 type=fixed\nselect vdisk file=\"{v}\"\nattach vdisk\n\
                 create partition primary\nformat fs=ntfs quick label=PGLIB\nassign mount=\"{f}\"\n",
                v = vhd.display(),
                f = first.display()
            ),
        );
        let attached = Attached { dir: dir.clone(), vhd: vhd.clone() };
        std::fs::create_dir_all(first.join("images")).unwrap();
        for name in ["a.png", "b.png"] {
            std::fs::write(first.join("images").join(name), pg_codec::fixtures::png_rgb(8, 8, &pixels).unwrap())
                .unwrap();
        }
        writer.refresh();
        let catalog_path = dir.join("catalog.sqlite");
        let root = pg_platform::testing::located(&first.join("images")).unwrap().1;
        let mut c = Catalog::prepare(&catalog_path, crate::versions(), PATH_RULES).unwrap();
        assert!(c.add_root(&root).unwrap());
        assert!(pg_scan::scan(&mut c, &root, &system.table(), &Control::new()).unwrap().complete, "the scan completes");
        let scanned = c.status().unwrap();
        assert_eq!((scanned.files, scanned.missing), (2, 0), "the library is scanned");
        drop(c);

        // Detached: the scan is refused (the root's volume is mounted nowhere), and the files stay present, not missing.
        diskpart(&dir, "detach", &format!("select vdisk file=\"{}\"\ndetach vdisk\n", vhd.display()));
        writer.refresh();
        let mut c = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        let refused = pg_scan::scan(&mut c, &root, &system.table(), &Control::new());
        assert!(
            matches!(&refused, Err(pg_scan::ScanError::Refused(pg_model::refusal::RefusedReason::VolumeOffline))),
            "a detached root's scan is refused: {refused:?}"
        );
        let offline = c.status().unwrap();
        assert_eq!((offline.files, offline.missing), (2, 0), "a detached library is offline, not missing");
        drop(c);

        // Attached again under another folder: the same rows, present again.
        diskpart(
            &dir,
            "attach",
            &format!(
                "select vdisk file=\"{}\"\nattach vdisk\nselect partition 1\nassign mount=\"{}\"\n",
                vhd.display(),
                second.display()
            ),
        );
        writer.refresh();
        let root = pg_platform::testing::located(&second.join("images")).unwrap().1;
        let mut c = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        assert!(pg_scan::scan(&mut c, &root, &system.table(), &Control::new()).unwrap().complete, "the scan completes");
        let back = c.status().unwrap();
        assert_eq!((back.files, back.missing), (2, 0), "the same two files are present again, with no new rows");
        drop(c);
        drop(attached);
        std::fs::remove_dir_all(&dir).expect("the test's folder is removed");
    }

    /// A file that can't be read (here, gone since the import) is said, not recorded in the ledger; once nothing is
    /// left to read, the next complete pass (its early return) clears what was said.
    #[test]
    fn an_offline_file_is_said_not_recorded_and_a_complete_pass_clears_it() {
        let (dir, catalog_path, root) = library("runner-offline", &["a.png", "b.png"]);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache, sink.clone());
        std::fs::remove_file(dir.join("images").join("b.png")).unwrap();
        assert_eq!(run(&mut Thumbs, &inner), Step::Done);
        assert_eq!(sink.posted(), [Notice::UnreadableFiles { pass: FilePass::Thumbs, count: 1, drives: Vec::new() }]);
        let c = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        assert!(c.failed_files(FilePass::Thumbs, 10).unwrap().is_empty(), "an unreadable file is in no ledger");
        // The rescan finds it missing: the next pass has nothing to make, and is complete.
        let mut catalog = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        assert!(!catalog.add_root(&root).unwrap(), "the folder is already a root");
        assert!(
            pg_scan::scan(&mut catalog, &root, &mounts(), &Control::new()).unwrap().complete,
            "the rescan completes"
        );
        // The take is the effect (the calls leave the sink); the calls it returns are not checked.
        drop(sink.take());
        assert_eq!(run(&mut Thumbs, &inner), Step::Done);
        assert!(sink.posted().is_empty(), "{:?}", sink.calls());
        assert!(sink.calls().contains(&Call::Resolve(Trigger::Pass(FilePass::Thumbs))), "{:?}", sink.calls());
    }

    /// A cache too small for one thumbnail is said; a complete pass (here, once its file left the library) clears it.
    #[test]
    fn a_full_cache_is_said_and_a_complete_pass_clears_it() {
        let (dir, catalog_path, root) = library("runner-full", &["a.png"]);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, Some(1));
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache, sink.clone());
        assert_eq!(run(&mut Thumbs, &inner), Step::Done);
        assert_eq!(
            sink.posted(),
            [Notice::CacheFull { height: ThumbHeight::new(64).expect("a height in range"), made: 0 }]
        );
        std::fs::remove_file(dir.join("images").join("a.png")).unwrap();
        let mut catalog = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        assert!(!catalog.add_root(&root).unwrap(), "the folder is already a root");
        assert!(
            pg_scan::scan(&mut catalog, &root, &mounts(), &Control::new()).unwrap().complete,
            "the rescan completes"
        );
        // The take is the effect (the calls leave the sink); the calls it returns are not checked.
        drop(sink.take());
        assert_eq!(run(&mut Thumbs, &inner), Step::Done);
        assert!(sink.calls().contains(&Call::Resolve(Trigger::Pass(FilePass::Thumbs))), "{:?}", sink.calls());
    }

    /// A round that fails (its catalog can't be opened) is said; the lane tries again after its backoff, with no wake
    /// (section 3), and the next round that runs to its end clears it.
    #[test]
    fn a_failed_round_is_said_and_the_next_round_clears_it() {
        let (dir, catalog_path, _root) = library("runner-round", &[]);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let aside = dir.join("aside.sqlite");
        std::fs::rename(&catalog_path, &aside).unwrap();
        let sink = RecordingSink::new();
        let runner = Runner::start(
            catalog_path.clone(),
            cache,
            height_64(),
            FeatureCell::new(Features::ALL),
            Arc::new(Bus::new(16)),
            sink.clone(),
            pg_platform::testing::system_mounts().0,
            RunnerConfig::default(),
        )
        .unwrap();
        pg_testkit::wait_until(
            Duration::from_secs(30),
            || "the round's failure",
            || sink.posted().iter().any(|n| matches!(n, Notice::RoundFailed { .. })),
        );
        std::fs::rename(&aside, &catalog_path).unwrap();
        // No wake: the backoff (5 s after the first failure) runs the next round.
        pg_testkit::wait_until(
            Duration::from_secs(30),
            || "the failure cleared",
            || sink.calls().contains(&Call::Resolve(Trigger::Op(Op::Round))),
        );
        assert!(runner.stop(Duration::from_secs(30)));
    }

    /// The scan notes split by what they describe (`ScanNote::lifecycle`): a complete walk of the library folder
    /// replaces the folder's conditions with what it found (here, a link to a folder, indexed without being followed);
    /// a walk of a folder inside it says nothing of them.
    #[test]
    fn only_a_walk_of_the_whole_library_folder_replaces_its_conditions() {
        let (dir, catalog_path, root) = library("runner-notes", &["a.png"]);
        let images = dir.join("images");
        std::fs::create_dir_all(images.join("sub")).unwrap();
        std::fs::create_dir_all(dir.join("elsewhere")).unwrap();
        if !pg_platform::testing::require(folder_link(&dir.join("elsewhere"), &images.join("link")), "folder links") {
            return;
        }
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache, sink.clone());
        let sub = location(&images.join("sub"));
        inner.scans().extend([root.clone(), sub]);
        assert_eq!(run(&mut Scans, &inner), Step::Done);
        let reparse = Notice::ScanNote { root: root.clone(), note: ScanNote::SkippedReparse, count: 1 };
        // A failed walk of it is a condition too (section 9): the complete walk clears it.
        assert_eq!(
            sink.take(),
            [
                Call::Replace(Key::all("scan-note", Some(&root)).to_buf(), vec![reparse]),
                Call::Replace(Key::all("scan-failed", Some(&root)).to_buf(), Vec::new())
            ]
        );
    }

    /// A link at `link` to the folder `target`, which a listing doesn't follow: a junction on Windows (made without the
    /// symbolic-link privilege), a symbolic link elsewhere. Whether it was made.
    fn folder_link(target: &Path, link: &Path) -> bool {
        #[cfg(windows)]
        {
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .is_ok_and(|out| out.status.success())
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).is_ok()
        }
    }

    /// A library folder added while the scans pass walks another is walked, not dropped (section 2): the pass reads the
    /// roots at each folder it takes from its queue, not once at its start. Here the folder becomes a root as the pass
    /// takes it, after the pass began and after its first walk; a pass that read the roots once would skip it.
    #[test]
    fn a_root_added_while_the_scans_pass_walks_another_is_walked() {
        let (dir, catalog_path, root) = library("runner-added", &["a.png"]);
        let more = dir.join("more");
        std::fs::create_dir_all(&more).unwrap();
        std::fs::write(more.join("b.png"), pg_codec::fixtures::png_rgb(8, 8, &[7u8; 8 * 8 * 3]).unwrap()).unwrap();
        let added = location(&more);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache, sink);
        let (path, adding) = (catalog_path.clone(), added.clone());
        inner.shared.hooks.on_pop(move |popped| {
            if *popped == adding {
                assert!(Catalog::open(&path, PATH_RULES, Role::Keeper).unwrap().add_root(&adding).unwrap());
            }
        });
        inner.scans().extend([root, added]);
        assert_eq!(run(&mut Scans, &inner), Step::Done);
        let c = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        assert_eq!(pg_catalog::fixture::state::present_files(&c).unwrap().len(), 2, "b.png of the added folder is in");
    }

    /// A walk refused by another's lease posts nothing, waits apart, and runs once it is put back after the lease ends.
    #[test]
    fn a_walk_refused_by_a_lease_is_tried_again_after_it() {
        let (dir, catalog_path, root) = library("runner-busy", &["a.png"]);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache, sink.clone());
        let mut holder = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        let lease = holder.begin_scan(&root).unwrap();
        inner.scans().push_back(root.clone());
        assert_eq!(run(&mut Scans, &inner), Step::Done);
        assert_eq!(*inner.busy(), std::slice::from_ref(&root));
        assert!(sink.calls().is_empty(), "{:?}", sink.calls());
        drop(lease);
        inner.requeue_busy();
        assert!(inner.busy().is_empty());
        assert_eq!(run(&mut Scans, &inner), Step::Done);
        assert_eq!(
            sink.take(),
            [
                Call::Replace(Key::all("scan-note", Some(&root)).to_buf(), Vec::new()),
                Call::Replace(Key::all("scan-failed", Some(&root)).to_buf(), Vec::new())
            ]
        );
    }

    /// The pass `pass`, run on `catalog`: a connection the test keeps, with the faults it has on it. What it came to, and
    /// whether it said a failure of its own (`Cx::said`).
    fn run_on(
        pass: &mut dyn for<'a> Pass<Cx<'a>>,
        inner: &Inner,
        catalog: &mut Catalog,
    ) -> (std::result::Result<Step, pg_jobs::failure::Failed>, bool) {
        let mut said = false;
        let ran = pass.run(&mut Cx { inner, catalog, said: &mut said, import_reads: None, demoted: false });
        (ran, said)
    }

    /// The file at `path` is another file now, `png` (another identity, and another creation time), as a program that
    /// writes a new file and puts it in the old one's place leaves it.
    fn replace_file(path: &Path, aside: &Path, png: &[u8]) {
        std::fs::write(aside, png).unwrap();
        std::fs::rename(aside, path).unwrap();
        // Windows gives a file put at a name that just lost its own the old file's creation time (file system tunneling).
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileTimesExt;
            #[expect(
                clippy::disallowed_methods,
                reason = "the test's file needs a creation time of its own, which the clock module doesn't return"
            )]
            let created = std::time::SystemTime::now() + Duration::from_secs(3600);
            let times = std::fs::FileTimes::new().set_created(created);
            std::fs::File::options().write(true).open(path).unwrap().set_times(times).unwrap();
        }
    }

    /// A walk that fails after its pairing committed a replacement still has what was committed acted on (section 5): the
    /// replaced file's thumbnail is forgotten and the temp file of its queued write is deleted, whether the walk lost its
    /// lease or couldn't write its missing marks. A lost lease says nothing and the folder is walked again at the busy
    /// retry; the other failure is said.
    #[test]
    fn a_walk_that_fails_after_a_replacement_hands_over_what_it_committed() {
        use pg_catalog::fixture::state::{self, WalkFault};

        for (prefix, fault) in
            [("runner-partial-lease", WalkFault::LeaseTaken), ("runner-partial-marks", WalkFault::MarksRefused)]
        {
            let (dir, catalog_path, root) = library(prefix, &["a.png", "b.png"]);
            let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
            let sink = RecordingSink::new();
            let inner = job(&catalog_path, cache.clone(), sink.clone());
            assert_eq!(run(&mut Thumbs, &inner), Step::Done);
            let mut c = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
            let (id, place) = state::file_and_location(&c, "a.png").unwrap();
            let height = ThumbHeight::of::<64>();
            assert!(cache.entries_at(height, &[id]).unwrap()[0].is_some(), "{fault:?}: a.png has its thumbnail");
            // A rating's finished copy waits beside a.png, as a writer stopped before its last step leaves it.
            let temp = pg_writeback::temp_of(&place, pg_model::write::WriteKind::Rating);
            let temp_file = pg_platform::names::disk_path(PATH_RULES, &mounts().full(&temp).unwrap());
            assert!(std::fs::copy(dir.join("images").join("a.png"), &temp_file).unwrap() > 0, "the copy has bytes");
            state::queue_finished_copy(&c, id, "rating", 3, &temp, &mounts()).unwrap();
            // a.png is another file now, and b.png is gone (a missing mark to write).
            let png = pg_codec::fixtures::png_rgb(16, 16, &[9; 16 * 16 * 3]).unwrap();
            replace_file(&dir.join("images").join("a.png"), &dir.join("new.png"), &png);
            std::fs::remove_file(dir.join("images").join("b.png")).unwrap();
            // The take is the effect (the calls leave the sink); the calls it returns are not checked.
            drop(sink.take());

            state::fail_walk_after_replacement(&c, fault).unwrap();
            inner.scans().push_back(root.clone());
            let (ran, _) = run_on(&mut Scans, &inner, &mut c);
            assert_eq!(ran.unwrap(), Step::Done, "{fault:?}");
            assert_eq!(state::write_row(&c, id).unwrap().temp, None, "{fault:?}: the replacement is committed");
            assert!(!temp_file.exists(), "{fault:?}: its temp file is deleted");
            assert_eq!(cache.entries_at(height, &[id]).unwrap(), [None], "{fault:?}: its thumbnail is forgotten");
            let posted = sink.posted();
            match fault {
                WalkFault::LeaseTaken => {
                    assert!(posted.is_empty(), "a first lost lease says nothing: {posted:?}");
                    assert_eq!(*inner.busy(), std::slice::from_ref(&root), "the folder waits for the busy retry");
                }
                WalkFault::MarksRefused => {
                    assert!(matches!(&posted[..], [Notice::ScanFailed { walk: true, .. }]), "{posted:?}");
                    assert!(inner.busy().is_empty(), "nothing waits for a retry");
                    inner.scans().push_back(root.clone());
                }
            }

            // The walk after it (the busy retry's, or the one asked for) ends, and finds b.png gone.
            state::let_walks_end(&c).unwrap();
            inner.requeue_busy();
            // The take is the effect (the calls leave the sink); the calls it returns are not checked.
            drop(sink.take());
            let (ran, _) = run_on(&mut Scans, &inner, &mut c);
            assert_eq!(ran.unwrap(), Step::Done, "{fault:?}");
            assert!(inner.busy().is_empty() && inner.scans().is_empty(), "{fault:?}");
            let cleared = Call::Replace(Key::all("scan-failed", Some(&root)).to_buf(), Vec::new());
            assert!(sink.calls().contains(&cleared), "{fault:?}: the walk completed: {:?}", sink.calls());
            assert_eq!(state::present_files(&c).unwrap().len(), 1, "{fault:?}: b.png is missing, a.png is there");
        }
    }

    /// The thumbnail pass can't read the cache (section 10, D7): it is said (`CacheNotRead`), the round is a failed one for
    /// the backoff with no `RoundFailed` of its own, and the passes after it run. The next pass that reads the cache makes
    /// the thumbnail and clears what was said.
    #[test]
    fn a_thumbnail_cache_that_cant_be_read_is_said_and_the_next_read_clears_it() {
        let (dir, catalog_path, _root) = library_sized("runner-cache-read", &["a.png"], 300);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        pg_thumbcache::fault::break_marks(&dir.join("thumbs.sqlite")).unwrap();
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache.clone(), sink.clone());
        let run_id = inner.ctl.run_id().to_string();
        let (ran, records) = pg_testkit::capture(|| inner.round(&mut None, Streak::default()));
        assert!(ran.unwrap().said, "the cache's failure makes the round a failed one");
        let posted = sink.posted();
        assert!(matches!(&posted[..], [Notice::CacheNotRead { .. }]), "{posted:?}");
        let passes = phase_order(&records, &run_id);
        assert!(passes.ends_with(&["placeholders", "hashes", "pairs", "borders"]), "{passes:?}");

        pg_thumbcache::fault::mend_marks(&dir.join("thumbs.sqlite")).unwrap();
        // The take is the effect (the calls leave the sink); the calls it returns are not checked.
        drop(sink.take());
        assert!(!inner.round(&mut None, Streak::default()).unwrap().said);
        assert!(sink.calls().contains(&Call::Resolve(Trigger::Op(Op::CacheRead))), "{:?}", sink.calls());
        assert_eq!(cache.totals().unwrap().1, 1, "the thumbnail is made");
    }

    /// The placeholder pass's failures are told apart (section 10, D7): a cache it can't read is the cache's state, and a
    /// catalog it can't read is the round's error, with nothing said of the cache.
    #[test]
    fn a_placeholder_passes_cache_and_catalog_failures_are_told_apart() {
        let (dir, catalog_path, _root) = library("runner-placeholders", &["a.png"]);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache, sink.clone());
        let mut c = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        pg_catalog::fixture::state::rename_table(&c, "placeholders", "placeholders_away").unwrap();
        let (ran, said) = run_on(&mut Placeholders, &inner, &mut c);
        assert!(ran.is_err() && !said, "the catalog's failure is the round's");
        assert!(sink.posted().is_empty(), "{:?}", sink.posted());
        pg_catalog::fixture::state::rename_table(&c, "placeholders_away", "placeholders").unwrap();

        pg_thumbcache::fault::break_reads(&dir.join("thumbs.sqlite")).unwrap();
        let (ran, said) = run_on(&mut Placeholders, &inner, &mut c);
        assert_eq!(ran.unwrap(), Step::Done);
        let posted = sink.posted();
        assert!(said && matches!(&posted[..], [Notice::CacheNotRead { .. }]), "{posted:?}");
        assert_eq!(c.owed_placeholders().unwrap(), 1, "the placeholder stays owed");
    }

    /// A catalog the thumbnail pass can't read (a view it reads is gone, so its own open is refused) is the round's error,
    /// not the cache's: no cache state is said, and the passes after it run on the lane's connection.
    #[test]
    fn a_catalog_error_in_the_thumbnail_pass_is_the_rounds_and_the_later_passes_run() {
        let (dir, catalog_path, _root) = library_sized("runner-view", &["a.png"], 300);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache.clone(), sink.clone());
        let run_id = inner.ctl.run_id().to_string();
        let mut conn = Some(Catalog::open(&catalog_path, PATH_RULES, Role::Lane).unwrap());
        let keeper = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        let view = pg_catalog::fixture::state::take_view(&keeper, "thumb_clock").unwrap();
        let (ran, records) = pg_testkit::capture(|| inner.round(&mut conn, Streak::default()));
        assert!(ran.is_err(), "the round returns the pass's error");
        assert!(sink.posted().is_empty(), "nothing is said of the cache: {:?}", sink.posted());
        let passes = phase_order(&records, &run_id);
        assert!(passes.ends_with(&["placeholders", "hashes", "pairs", "borders"]), "{passes:?}");

        pg_catalog::fixture::state::give_back_view(&keeper, &view).unwrap();
        assert!(!inner.round(&mut None, Streak::default()).unwrap().said);
        assert_eq!(cache.totals().unwrap().1, 1, "the next round makes the thumbnail");
    }

    /// A maker that can't start is the round's error (section 10, D5): nothing is said of the cache, so the round's own
    /// failure is (`RoundFailed`, with its backoff: `a_failed_round_is_said_and_the_next_round_clears_it`).
    #[test]
    fn a_maker_that_cant_start_is_the_rounds_error() {
        let (dir, catalog_path, _root) = library("runner-maker", &[]);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache, sink.clone());
        let mut catalog = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        let mut said = false;
        let mut cx = Cx { inner: &inner, catalog: &mut catalog, said: &mut said, import_reads: None, demoted: false };
        let error = pg_thumbs::Error::Render(pg_render::Error::Invalid("no maker here"));
        let failed = cache_failure(&mut cx, error).unwrap_err();
        assert!(failed.text().contains("no maker here"), "{failed}");
        assert!(!said && sink.calls().is_empty(), "{:?}", sink.calls());
    }

    /// The failure ledger and the cache fail in one pass (section 10, D6): both are said, each as its own state, and the
    /// file whose failure couldn't be recorded is tried again.
    #[test]
    fn a_ledger_and_a_cache_that_both_fail_are_both_said() {
        let (dir, catalog_path, _root) = library("runner-both", &["a.png", "b.png"]);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        // b.png is damaged after its import, at its size and time: its thumbnail fails, and is the ledger's to record.
        let b = dir.join("images").join("b.png");
        let meta = std::fs::metadata(&b).unwrap();
        std::fs::write(&b, vec![0_u8; usize::try_from(meta.len()).unwrap()]).unwrap();
        std::fs::File::options().write(true).open(&b).unwrap().set_modified(meta.modified().unwrap()).unwrap();
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache, sink.clone());
        let mut c = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        pg_thumbcache::fault::refuse_stores(&dir.join("thumbs.sqlite")).unwrap();
        let failing = pg_catalog::fixture::LedgerWritesFail::on(&c).unwrap();
        let (ran, said) = run_on(&mut Thumbs, &inner, &mut c);
        assert_eq!(ran.unwrap(), Step::Done);
        assert!(said, "the cache's failure makes the round a failed one");
        let posted = sink.posted();
        assert!(posted.iter().any(|n| matches!(n, Notice::CacheNotStored { .. })), "{posted:?}");
        assert!(posted.iter().any(|n| matches!(n, Notice::LedgerNotWritten { .. })), "{posted:?}");

        drop(failing);
        pg_thumbcache::fault::allow_stores(&dir.join("thumbs.sqlite")).unwrap();
        // The take is the effect (the calls leave the sink); the calls it returns are not checked.
        drop(sink.take());
        let (ran, said) = run_on(&mut Thumbs, &inner, &mut c);
        assert!(ran.is_ok() && !said);
        assert_eq!(c.failed_files(FilePass::Thumbs, 10).unwrap().len(), 1, "b.png is tried again, and recorded");
        let cleared = Call::Resolve(Trigger::Op(Op::LedgerWrite(FilePass::Thumbs)));
        assert!(sink.calls().contains(&cleared), "{:?}", sink.calls());
    }

    /// A round a pass said the failure of (here a cache that stores nothing) is tried again after the lane's backoff, with
    /// no wake (section 10, D7): the thumbnail is made once the cache takes it.
    #[test]
    fn a_round_that_said_a_cache_failure_is_tried_again_after_the_backoff() {
        let (dir, catalog_path, root) = library("runner-cache-retry", &["a.png"]);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        pg_thumbcache::fault::refuse_stores(&dir.join("thumbs.sqlite")).unwrap();
        let hooks = Arc::new(TestHooks::default());
        // The rounds run on the lane's thread: their records are this test's.
        let me = std::thread::current().id();
        hooks.on_round(move |_| pg_testkit::join_capture(me));
        let (runner, records) = pg_testkit::capture(|| {
            let runner = Runner::start_hooked(
                catalog_path.clone(),
                cache.clone(),
                height_64(),
                FeatureCell::new(Features::ALL),
                Arc::new(SystemDrives),
                hooks,
            )
            .unwrap();
            runner.scan(vec![root]);
            // The wakes of the start and of the scan are over once the lane's rounds have not moved for a while (less than
            // its first backoff, 5 seconds): the next one is the backoff's.
            let mut seen = (runner.rounds(), std::time::Instant::now());
            pg_testkit::wait_until(
                Duration::from_secs(60),
                || "the lane to wait out its backoff",
                || {
                    if runner.rounds() != seen.0 {
                        seen = (runner.rounds(), std::time::Instant::now());
                    }
                    seen.0 > 0 && seen.1.elapsed() > Duration::from_secs(2)
                },
            );
            assert_eq!(cache.totals().unwrap().1, 0, "nothing is stored yet");
            pg_thumbcache::fault::allow_stores(&dir.join("thumbs.sqlite")).unwrap();
            pg_testkit::wait_until(
                Duration::from_secs(90),
                || "the round after the backoff",
                || cache.totals().is_ok_and(|(_, count)| count == 1),
            );
            pg_testkit::wait_until(Duration::from_secs(30), || "that round's end", || runner.rounds() > seen.0);
            runner
        });
        assert!(runner.stop(Duration::from_secs(30)));
        let retried = records.iter().any(|r| {
            r.kind == Kind::Close
                && r.name == "round"
                && r.field("trigger") == Some("backoff")
                && r.field("failures").is_some_and(|failures| failures != "0")
        });
        assert!(retried, "a round was started by the backoff");
    }

    /// A library folder the scan refuses (here, gone since it was added: its facts can't be read) is the folder
    /// ledger's, not a failed scan: nothing is posted, and the refusal is a row of the ledger.
    #[test]
    fn a_refused_folder_is_in_the_folder_ledger_not_a_failed_scan() {
        let (dir, catalog_path, root) = library("runner-refused", &["a.png"]);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache, sink.clone());
        std::fs::remove_dir_all(dir.join("images")).unwrap();
        inner.scans().push_back(root.clone());
        assert_eq!(run(&mut Scans, &inner), Step::Done);
        assert!(sink.posted().is_empty(), "{:?}", sink.calls());
        let c = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        let failed = c.failed_folders(10).unwrap();
        assert_eq!(
            failed.iter().map(|f| (&f.location, f.failure)).collect::<Vec<_>>(),
            [(&root, pg_model::ledger::FolderFailure::Refused)]
        );
    }

    /// The thumbnail pass's ledger outcome: a failure is said, a write clears what was said, and nothing written says
    /// nothing.
    #[test]
    fn a_ledger_outcome_is_said_cleared_or_left() {
        let (dir, catalog_path, _root) = library("runner-ledger", &[]);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let sink = RecordingSink::new();
        let inner = job(&catalog_path, cache, sink.clone());
        inner.ledger_written(LedgerOutcome::Untouched);
        assert!(sink.take().is_empty());
        inner.ledger_written(LedgerOutcome::Failed("disk full".into()));
        assert_eq!(sink.take(), [Call::Post(Notice::LedgerNotWritten { error: "disk full".into() })]);
        inner.ledger_written(LedgerOutcome::Written);
        assert_eq!(sink.take(), [Call::Resolve(Trigger::Op(Op::LedgerWrite(FilePass::Thumbs)))]);
    }

    /// The job pokes its sink when a pass says the ledger changed (`Control::ledger_changed`).
    #[test]
    fn a_ledger_change_pokes_the_sink() {
        let (dir, catalog_path, _root) = library("runner-poke", &[]);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let sink = RecordingSink::new();
        let runner = Runner::start(
            catalog_path,
            cache,
            height_64(),
            FeatureCell::new(Features::ALL),
            Arc::new(Bus::new(16)),
            sink.clone(),
            pg_platform::testing::system_mounts().0,
            RunnerConfig::default(),
        )
        .unwrap();
        let before = sink.pokes();
        runner.lanes.root.ledger_changed();
        assert_eq!(sink.pokes(), before + 1);
        assert!(runner.stop(Duration::from_secs(30)));
    }

    /// A cut is queued only once confirmed: an unconfirmed one queues nothing. A confirmed one runs its pass, which says
    /// what became of the file (here, a file with no borders to cut: skipped).
    #[test]
    fn a_cut_is_queued_only_when_confirmed_and_is_told() {
        let (dir, catalog_path, _root) = library("runner-cut", &["a.png"]);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let sink = RecordingSink::new();
        let runner = Runner::start(
            catalog_path.clone(),
            cache,
            height_64(),
            FeatureCell::new(Features::ALL),
            Arc::new(Bus::new(16)),
            sink.clone(),
            pg_platform::testing::system_mounts().0,
            RunnerConfig::default(),
        )
        .unwrap();
        let c = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        let id = pg_catalog::fixture::state::present_files(&c).unwrap()[0].0;
        runner.cut_borders(vec![id], false);
        assert!(runner.lanes.cuts_queued() == 0, "an unconfirmed cut queues nothing");
        runner.cut_borders(vec![id], true);
        pg_testkit::wait_until(
            Duration::from_secs(30),
            || "the cut's notice",
            || sink.posted().iter().any(|n| matches!(n, Notice::BordersCut { .. })),
        );
        let posted = sink.posted();
        let told =
            Notice::BordersCut { saved: 0, skipped: 1, failed: 0, failures: Vec::new(), unfinished: 0, offline: 0 };
        assert!(posted.contains(&told), "{posted:?}");
        assert!(runner.stop(Duration::from_secs(30)));
    }

    /// The after-pairing loop (`after_pairing`, one statement per thumbnail it forgets) bumps the calling thread's pulse
    /// once per file, so a long run of them shows as moving (Stall diagnosis, item 1; Verification 3).
    #[test]
    fn after_pairings_forget_loop_bumps_the_pulse_once_per_file() {
        let (dir, catalog_path, root) = library("runner-pulse-after", &["a.png", "b.png"]);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let inner = job(&catalog_path, cache, RecordingSink::new());
        let c = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        let present = pg_catalog::fixture::state::present_files(&c).unwrap();
        let replaced_ids: Vec<FileId> = present.iter().map(|f| f.0).collect();
        assert_eq!(replaced_ids.len(), 2, "the two files of the library");
        let pairing = pg_catalog::pair::Pairing { replaced_ids: replaced_ids.clone(), ..Default::default() };
        let before = pg_span::current().map_or(0, |p| p.loop_progress());
        after_pairing(&inner, &c, &root, &pairing);
        let after = pg_span::current().map_or(0, |p| p.loop_progress());
        let files = u64::try_from(replaced_ids.len()).unwrap();
        assert!(after >= before + files, "the pulse moved from {before} to {after} for {files} files");
    }

    /// A round the lane demoted (`Streak::demoted`) closes its round span at debug, and the thumbnail pass's span, which
    /// `pg_thumbs` creates at the level the pass is given, at debug too.
    #[test]
    fn a_demoted_round_creates_the_thumbs_pass_span_at_debug() {
        let (dir, catalog_path, _root) = library_sized("runner-demoted-round", &["a.png"], 300);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let inner = job(&catalog_path, cache, RecordingSink::new());
        let demoted = Streak { failures: DEMOTE_AFTER, demoted: true };
        let (round, records) = pg_testkit::capture(|| inner.round(&mut None, demoted));
        assert!(!round.unwrap().said, "no pass of the round failed");
        let closed = |name: &str| -> Vec<tracing::Level> {
            records.iter().filter(|r| r.kind == Kind::Close && r.name == name).map(|r| r.level).collect()
        };
        let debug = tracing::Level::DEBUG;
        let thumbs_passes = closed("pass.thumbs");
        assert!(thumbs_passes.contains(&debug), "the thumbnail pass's span closed at debug: {thumbs_passes:?}");
        let round_spans = closed("round");
        assert!(round_spans.contains(&debug), "the round's span closed at debug: {round_spans:?}");
    }

    /// Three rounds that fail in a row make the next round a demoted one: the round that succeeds after them closes its
    /// round span at debug, with its thumbnail pass's, while the failed rounds before it closed at info. A lane's round fails
    /// here by a panic at its start (the test hook `on_round`), which the lane counts as a failed round, as it counts an
    /// error. The catalog is not touched: an unopenable catalog fails the coordinator's route instead (its own `RoundFailed`,
    /// retried every 15 seconds), so no lane would run a round at all. The lane's backoff after one, two and three failures
    /// is 5, 10 and 20 seconds, so the round that succeeds starts about 35 seconds in.
    #[test]
    fn three_failed_rounds_in_a_row_demote_the_round_that_succeeds() {
        let (dir, catalog_path, root) = library_sized("runner-demoted", &["a.png"], 300);
        let (cache, _quiet) = thumbs(&dir, &catalog_path, None);
        let hooks = Arc::new(TestHooks::default());
        let starts = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let counter = starts;
        // The rounds run on the lane's thread: their records are this test's.
        let me = std::thread::current().id();
        hooks.on_round(move |_| {
            pg_testkit::join_capture(me);
            assert!(counter.fetch_add(1, Ordering::SeqCst) >= DEMOTE_AFTER, "the test's failing round");
        });
        let (runner, records) = pg_testkit::capture(|| {
            let runner = Runner::start_hooked(
                catalog_path.clone(),
                cache,
                height_64(),
                FeatureCell::new(Features::ALL),
                Arc::new(SystemDrives),
                hooks,
            )
            .unwrap();
            // Work for the lane: a round with nothing to do starts none to fail.
            runner.scan(vec![root]);
            // `rounds` counts the lane's rounds as they end, failed ones too: three of them, then the round that succeeds.
            pg_testkit::wait_until(
                Duration::from_secs(30),
                || "three failed rounds",
                || runner.rounds() >= u64::from(DEMOTE_AFTER),
            );
            pg_testkit::wait_until(
                Duration::from_secs(60),
                || "the round that succeeds",
                || runner.rounds() > u64::from(DEMOTE_AFTER),
            );
            runner
        });
        assert!(runner.stop(Duration::from_secs(30)));
        // The round span's `failures` is the failures in a row it started with: 0, 1 and 2 for the failed rounds, and 3
        // for the round that succeeds.
        let rounds = |failures: &str| -> Vec<tracing::Level> {
            records
                .iter()
                .filter(|r| r.kind == Kind::Close && r.name == "round" && r.field("failures") == Some(failures))
                .map(|r| r.level)
                .collect()
        };
        let (info, debug) = (tracing::Level::INFO, tracing::Level::DEBUG);
        let (failed_before, demoted) = (rounds("2"), rounds("3"));
        assert!(!failed_before.is_empty() && failed_before.iter().all(|l| *l == info), "{failed_before:?}");
        assert!(!demoted.is_empty() && demoted.iter().all(|l| *l == debug), "{demoted:?}");
        assert!(
            records.iter().any(|r| r.kind == Kind::Close && r.name == "pass.thumbs" && r.level == debug),
            "the demoted round's thumbnail pass closed at debug"
        );
    }
}
