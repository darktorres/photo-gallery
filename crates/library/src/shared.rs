//! What the job's lanes and its runner share: the catalog's path, the thumbnail cache, the cells the app sets, the notices
//! and the change bus, the tally of the lanes' notices, the pairing gate, and the job's counts. The cells and the generation
//! are public types the app names from here (`pg_library::shared`); the runner takes them as arguments. They live here, so
//! that the lanes and the coordinator name them without naming the runner, which names the coordinator.

use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use pg_catalog::VolumeSet;
use pg_jobs::NoticeSink;
use pg_jobs::events::Bus;
use pg_jobs::pipeline::{self, Options, Readers, SizeRefused};
use pg_jobs::tuner::MAX_READERS;
use pg_model::features::Features;
use pg_model::job::Change;
use pg_model::removal::Volumes;
use pg_model::size::ThumbHeight;
use pg_platform::mounts::Mounts;
use pg_platform::priority::Priority;
use pg_thumbcache::ThumbCache;

use crate::mask::{PassCell, PassMask};
use crate::pair_gate::PairGate;
use crate::tally::Tally;
use crate::tuning::{ProfileStore, TuningLog};

/// The thumbnail height the grid asks for. It is held here, not given to the job at its start, so the height may be set
/// before the job starts (the window's scale arrives after the library is made). The thumbnail pass makes thumbnails only
/// once a height is set. A change wakes the job, and the thumbnail pass in progress ends after its batch (it watches the
/// height it runs for, `run`); a round is not stopped.
#[derive(Clone, Default)]
pub struct HeightCell(Arc<Mutex<HeightState>>);

/// The background features the owner has on (`Features`, from the preferences), held here so a change reaches the job
/// without a restart. A change wakes the job; it stops nothing. Each pass a feature gates reads it when it starts, and
/// ends after its batch when its feature is turned off (`still` in each pass).
#[derive(Clone)]
pub struct FeatureCell(Arc<Mutex<FeatureState>>);

struct FeatureState {
    features: Features,
    /// Run on a change, once a job listens (`FeatureCell::listen`).
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl FeatureCell {
    /// A cell holding `features`, with no waiter yet.
    pub fn new(features: Features) -> FeatureCell {
        FeatureCell(Arc::new(Mutex::new(FeatureState { features, wake: None })))
    }

    /// The features, as they are now.
    pub fn get(&self) -> Features {
        self.state().features
    }

    /// Set the features. A change wakes the job, if one listens.
    pub fn set(&self, features: Features) {
        let wake = {
            let mut state = self.state();
            if state.features == features {
                return;
            }
            state.features = features;
            state.wake.clone()
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    /// Run `wake` on each change from now on (the job's own, installed at its start).
    pub(crate) fn listen(&self, wake: impl Fn() + Send + Sync + 'static) {
        self.state().wake = Some(Arc::new(wake));
    }

    fn state(&self) -> MutexGuard<'_, FeatureState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Default)]
struct HeightState {
    height: Option<ThumbHeight>,
    /// Run on a change, once a job listens (`HeightCell::listen`).
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl HeightCell {
    /// The height, once one has been set.
    pub fn get(&self) -> Option<ThumbHeight> {
        self.state().height
    }

    /// Set the height. A change to a different height wakes the job, if one listens.
    pub fn set(&self, height: ThumbHeight) {
        let wake = {
            let mut state = self.state();
            if state.height == Some(height) {
                return;
            }
            state.height = Some(height);
            state.wake.clone()
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    /// Run `wake` on each change from now on (the job's own, installed at its start).
    pub(crate) fn listen(&self, wake: impl Fn() + Send + Sync + 'static) {
        self.state().wake = Some(Arc::new(wake));
    }

    fn state(&self) -> MutexGuard<'_, HeightState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What the job has done so far, for the app to refresh its views.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Generation {
    /// Folder scans that changed the catalog: files new, moved, renamed, rewritten, back or gone (the folder tree
    /// and the lists changed). A scan that found the files as they were counts for nothing: the app would read its
    /// tree and its list again for no change.
    pub scans: u64,
    /// Import passes that analyzed something (sizes and placeholders changed).
    pub imports: u64,
}

/// The volumes a removal has parked (section 1, D5 and D6). A lane whose volumes include one of them does not start its
/// round until the removal releases them: `Control::begin_round` asks `blocker`, and the release wakes the lanes.
/// Each removal parks under its folder's display path, and releases that key.
#[derive(Default)]
pub(crate) struct Parks {
    parked: Mutex<BTreeMap<String, Volumes>>,
}

/// Whether a lane on `set` is parked by `parked`: every lane is, when `parked.all` is set, else a lane on one of its volumes.
fn blocks(parked: &Volumes, set: &VolumeSet) -> bool {
    parked.all || parked.volumes.iter().any(|&volume| set.contains(volume))
}

impl Parks {
    /// Parks the lanes of `volumes` under `key`. Parking again under the same key replaces the volumes.
    pub(crate) fn park(&self, key: &str, volumes: Volumes) {
        *self.parked.lock().unwrap_or_else(PoisonError::into_inner).entry(key.to_owned()).or_default() = volumes;
    }

    /// Releases `key`'s parks. The lanes waiting for them are woken by the caller after this (`Lanes::release_parks`),
    /// and then may start their rounds.
    pub(crate) fn release(&self, key: &str) {
        // The parks are few (one per removal), so a scan for this key is as cheap as a lookup.
        self.parked.lock().unwrap_or_else(PoisonError::into_inner).retain(|held, _| held.as_str() != key);
    }

    /// The volumes parked under `key`, if any (the coordinator's own parks, for the lanes it parks itself).
    #[cfg(test)]
    pub(crate) fn parked(&self, key: &str) -> Option<Volumes> {
        self.parked.lock().unwrap_or_else(PoisonError::into_inner).get(key).cloned()
    }

    /// Whether a lane on `set` is parked now (by any removal, or by the startup parks). The tests' reading: the lanes ask
    /// [`Parks::blocker`], which also names the park.
    #[cfg(test)]
    pub(crate) fn is_blocked(&self, set: &VolumeSet) -> bool {
        self.parked.lock().unwrap_or_else(PoisonError::into_inner).values().any(|volumes| blocks(volumes, set))
    }

    /// The key of the first park that blocks a lane on `set`, if one does: what a lane's admission names as its
    /// `park_key` (`lane.admit`).
    pub(crate) fn blocker(&self, set: &VolumeSet) -> Option<String> {
        let parked = self.parked.lock().unwrap_or_else(PoisonError::into_inner);
        parked.iter().find(|(_, volumes)| blocks(volumes, set)).map(|(key, _)| key.clone())
    }

    /// How many keys are parked now (the `removal.startup_park` record).
    pub(crate) fn count(&self) -> usize {
        self.parked.lock().unwrap_or_else(PoisonError::into_inner).len()
    }
}

/// A test's hooks into the job, at the two points a test holds it at: the start of a lane's round (inside the round, so a
/// park waits for the round, as it waits for a pass), and a removal's hide, before its park is taken. A hook runs without
/// any lock held, so it may block. A build that is not a test has none of this.
/// A hook at a lane's round start, with the lane's volumes.
#[cfg(test)]
type RoundHook = Arc<dyn Fn(&VolumeSet) + Send + Sync>;

/// A hook at a removal's hide, before its park, with the marker's folder.
#[cfg(test)]
type HideHook = Arc<dyn Fn(&pg_model::location::Location) + Send + Sync>;

/// A hook once a removal's lanes are parked (its holds taken), before its files are hidden, with the marker's folder. An
/// error fails the hide there, with the park held, as a hide that fails for real does.
#[cfg(test)]
type ParkedHook = Arc<dyn Fn(&pg_model::location::Location) -> std::result::Result<(), String> + Send + Sync>;

/// A hook at each folder the scans pass takes from its queue, before it reads the roots, with the folder.
#[cfg(test)]
type PopHook = Arc<dyn Fn(&pg_model::location::Location) + Send + Sync>;

/// A hook at each batch the delete job is about to delete (its thumbnails forgotten, its rows still there).
#[cfg(test)]
type DeleteHook = Arc<dyn Fn() + Send + Sync>;

/// A hook at a coordinator's round, between its two reads: of the scans asked for, and of the roots.
#[cfg(test)]
type RouteHook = Arc<dyn Fn() + Send + Sync>;

#[cfg(test)]
#[derive(Default)]
pub(crate) struct TestHooks {
    route: Mutex<Option<RouteHook>>,
    round: Mutex<Option<RoundHook>>,
    hide: Mutex<Option<HideHook>>,
    parked: Mutex<Option<ParkedHook>>,
    pop: Mutex<Option<PopHook>>,
    delete: Mutex<Option<DeleteHook>>,
    /// The counts the hooks keep (see [`HookCounts`]).
    counts: Mutex<HookCounts>,
}

/// What the test hooks count: the hide job's passes finished (`count_hide_pass`: the job's first pass is at its start, not
/// at a wake), and the times a lane found its next round parked (`count_parked_round`: its thread is at that admission, so
/// every round it had before is over and reported).
#[cfg(test)]
#[derive(Default)]
struct HookCounts {
    hide_passes: usize,
    parked_rounds: usize,
}

#[cfg(test)]
impl TestHooks {
    /// Counts a lane's look at a park that blocks its next round.
    pub(crate) fn count_parked_round(&self) {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner).parked_rounds += 1;
    }

    /// The times a lane found its next round parked.
    pub(crate) fn parked_rounds(&self) -> usize {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner).parked_rounds
    }

    /// Counts a pass of the hide job, after the pass has finished.
    pub(crate) fn count_hide_pass(&self) {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner).hide_passes += 1;
    }

    /// The hide job's passes finished so far.
    pub(crate) fn hide_passes(&self) -> usize {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner).hide_passes
    }

    /// Runs `hook` in each of the coordinator's rounds, between its read of the scans asked for and its read of the roots.
    pub(crate) fn on_route(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.route.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(hook));
    }

    /// The route hook, if one is set (called by the coordinator). The hook runs without any lock held.
    pub(crate) fn at_route(&self) {
        let hook = self.route.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(hook) = hook {
            hook();
        }
    }

    /// Runs `hook` at each folder the scans pass takes from its queue, before it reads the roots.
    pub(crate) fn on_pop(&self, hook: impl Fn(&pg_model::location::Location) + Send + Sync + 'static) {
        *self.pop.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(hook));
    }

    /// The pop hook, if one is set.
    pub(crate) fn at_pop(&self, path: &pg_model::location::Location) {
        let hook = self.pop.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(hook) = hook {
            hook(path);
        }
    }

    /// Runs `hook` at the start of each lane round, with the lane's volumes.
    pub(crate) fn on_round(&self, hook: impl Fn(&VolumeSet) + Send + Sync + 'static) {
        *self.round.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(hook));
    }

    /// Runs `hook` in the removal job before each marker's park, with the marker's folder.
    pub(crate) fn on_hide(&self, hook: impl Fn(&pg_model::location::Location) + Send + Sync + 'static) {
        *self.hide.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(hook));
    }

    /// Runs `hook` once a marker's lanes are parked (its holds taken), before its files are hidden. An `Err` fails that
    /// hide, with the park still held.
    pub(crate) fn on_parked(
        &self,
        hook: impl Fn(&pg_model::location::Location) -> std::result::Result<(), String> + Send + Sync + 'static,
    ) {
        *self.parked.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(hook));
    }

    /// The parked hook, if one is set (called by the removal job once its lanes are held).
    pub(crate) fn at_parked(&self, path: &pg_model::location::Location) -> std::result::Result<(), String> {
        let hook = self.parked.lock().unwrap_or_else(PoisonError::into_inner).clone();
        match hook {
            Some(hook) => hook(path),
            None => Ok(()),
        }
    }

    /// The round hook, if one is set (called by the lane at a round's start).
    pub(crate) fn at_round(&self, volumes: &VolumeSet) {
        let hook = self.round.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(hook) = hook {
            hook(volumes);
        }
    }

    /// The hide hook, if one is set (called by the removal job before a marker's park).
    pub(crate) fn at_hide(&self, path: &pg_model::location::Location) {
        let hook = self.hide.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(hook) = hook {
            hook(path);
        }
    }

    /// Runs `hook` before each batch the delete job deletes, in every delete pass from now on.
    pub(crate) fn on_delete(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.delete.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(hook));
    }

    /// The delete hook, if one is set (called by the delete job before each batch). The hook runs without any lock held.
    pub(crate) fn at_delete(&self) {
        let hook = self.delete.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(hook) = hook {
            hook();
        }
    }
}

/// The counts a developer pinned for a run (`RunnerConfig`): the run's pass options take them in place of the defaults
/// (`pinned_options`). Nothing else reads the environment or a flag for them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Pins {
    /// The reads in flight, when pinned.
    pub(crate) readers: Option<NonZeroUsize>,
    /// The decode threads, when pinned.
    pub(crate) workers: Option<NonZeroUsize>,
}

/// The pass options a run's lanes give their passes, below normal (the one background priority): the defaults, or the
/// counts a run pinned (`Pins`), with the slots that follow from them as they do by default. Unpinned, the readers are
/// sized for the most a tuned pass takes ([`MAX_READERS`]); each lane hands its passes its tuners (`Inner::options`).
/// Refused when the pinned counts are out of range (`Options::sized`): the runner does not start with them. Here, with
/// `Pins`, so the lanes' state (`inner`) need not be named by the shared state.
pub(crate) fn pinned_options(pins: Pins) -> Result<Options, SizeRefused> {
    let readers = pins.readers.unwrap_or(MAX_READERS);
    let workers = pins.workers.unwrap_or_else(pipeline::default_workers);
    Options::sized(Readers::Fixed(readers), workers, Priority::BelowNormal)
}

/// What the lanes share: the catalog's path, the thumbnail cache, the cells, the notices and the change bus, the tally of
/// the lanes' notices, the pairing gate, and the job's counts (what the app reads to refresh its views).
pub(crate) struct Shared {
    pub(crate) catalog_path: PathBuf,
    pub(crate) thumbs: Arc<ThumbCache>,
    pub(crate) heights: HeightCell,
    pub(crate) features: FeatureCell,
    pub(crate) notices: Arc<dyn NoticeSink>,
    pub(crate) changes: Arc<Bus<Change>>,
    /// Where the volumes are mounted: a folder's full path is made from its location by the table as it is when the
    /// folder is walked or its files read.
    pub(crate) mounts: Arc<Mounts>,
    pub(crate) tally: Tally,
    pub(crate) pairing: PairGate,
    /// The volumes the removals have parked: the lanes on them wait at the start of their rounds.
    pub(crate) parks: Parks,
    /// The passes a round runs (`Runner::set_passes`): read at the start of each round.
    pub(crate) passes: PassCell,
    /// The pass options of the run's lanes (`pinned_options`): the defaults, or the counts a developer pinned
    /// (`RunnerConfig`), checked when the run starts. Sized for the most readers a tuned pass takes. Each lane adds its
    /// tuner (`Inner::options`).
    pub(crate) options: Options,
    /// Whether the run pinned its readers: its lanes then read with that count, tune nothing and write no profile.
    pub(crate) pinned: bool,
    /// Where the lanes keep what they learned of their drives (`RunnerConfig::profiles`); none: nothing is kept.
    pub(crate) profiles: Option<Arc<dyn ProfileStore>>,
    /// Told a line for each change of a lane's reader count (`RunnerConfig::on_tuning`).
    pub(crate) on_tuning: Option<TuningLog>,
    /// The test hooks (none in a build that is not a test).
    #[cfg(test)]
    pub(crate) hooks: Arc<TestHooks>,
    /// The totals the job has made (`Generation`, `rounds_ended`): only ever incremented, under this one lock.
    totals: Mutex<Totals>,
    /// The volumes each live lane reads, by the lane's number (D18: the volumes of its roots). The coordinator writes it when it
    /// gives a lane its roots, and forgets it when the lane has ended; the lane reads it for its parks and its round's span.
    /// A lane with no entry reads no volume.
    lane_volumes: Mutex<BTreeMap<usize, VolumeSet>>,
    /// Each live lane's round generation, by the lane's number: the count of its rounds that have ended. A round is the one
    /// running while the count stands at its value, so a claim made in a round is released once the count has moved past it
    /// (the coordinator's `Lane::vacated`). Forgotten with the lane (`forget_lane`), and numbers are never reused.
    lane_rounds: Mutex<BTreeMap<usize, u64>>,
    /// Called when a lane's round has ended. The coordinator sets it: a group that waits on the disks a lane gave up wakes
    /// it then (D-L26), so the wait ends without a timer.
    pub(crate) on_lane_round_end: OnceLock<Arc<dyn Fn() + Send + Sync>>,
}

/// The job's totals of what it has done, under one lock: the walks and the imports that changed the catalog (`Generation`),
/// and the lanes' rounds that have ended (`rounds_ended`).
#[derive(Default)]
struct Totals {
    scans: u64,
    imports: u64,
    rounds: u64,
}

impl Shared {
    pub(crate) fn new(
        catalog_path: PathBuf,
        thumbs: Arc<ThumbCache>,
        heights: HeightCell,
        features: FeatureCell,
        notices: Arc<dyn NoticeSink>,
        changes: Arc<Bus<Change>>,
        mounts: Arc<Mounts>,
    ) -> Shared {
        let tally = Tally::new(notices.clone());
        Shared {
            catalog_path,
            thumbs,
            heights,
            features,
            notices,
            changes,
            mounts,
            tally,
            parks: Parks::default(),
            passes: PassCell::new(PassMask::ALL),
            options: pinned_options(Pins::default()).unwrap_or_else(|_| Options::new(Priority::BelowNormal)),
            pinned: false,
            profiles: None,
            on_tuning: None,
            #[cfg(test)]
            hooks: Arc::default(),
            pairing: PairGate::default(),
            totals: Mutex::new(Totals::default()),
            lane_volumes: Mutex::new(BTreeMap::new()),
            lane_rounds: Mutex::new(BTreeMap::new()),
            on_lane_round_end: OnceLock::new(),
        }
    }

    /// The volumes lane `number` reads (see `lane_volumes`).
    pub(crate) fn lane_volumes(&self, number: usize) -> VolumeSet {
        let volumes = self.lane_volumes.lock().unwrap_or_else(PoisonError::into_inner);
        volumes.get(&number).cloned().unwrap_or(VolumeSet::Only(Vec::new()))
    }

    /// Sets the volumes lane `number` reads: the coordinator's, when it gives the lane its roots.
    pub(crate) fn set_lane_volumes(&self, number: usize, set: VolumeSet) {
        let mut volumes = self.lane_volumes.lock().unwrap_or_else(PoisonError::into_inner);
        *volumes.entry(number).or_insert(VolumeSet::Only(Vec::new())) = set;
    }

    /// Lane `number`'s round generation: the count of its rounds that have ended (see `lane_rounds`). 0 for a lane not known.
    pub(crate) fn lane_round(&self, number: usize) -> u64 {
        self.lane_rounds.lock().unwrap_or_else(PoisonError::into_inner).get(&number).copied().unwrap_or(0)
    }

    /// Forgets lane `number`, once it has ended: its volumes and its round generation.
    pub(crate) fn forget_lane(&self, number: usize) {
        // The lanes are few (one per drive), so a scan of each map is as cheap as a lookup.
        self.lane_volumes.lock().unwrap_or_else(PoisonError::into_inner).retain(|&held, _| held != number);
        self.lane_rounds.lock().unwrap_or_else(PoisonError::into_inner).retain(|&held, _| held != number);
    }

    /// A walk changed the catalog.
    pub(crate) fn scanned(&self) {
        self.totals.lock().unwrap_or_else(PoisonError::into_inner).scans += 1;
        self.changes.publish(Change::Scanned);
    }

    /// A pass changed what the views show.
    pub(crate) fn imported(&self) {
        self.totals.lock().unwrap_or_else(PoisonError::into_inner).imports += 1;
        self.changes.publish(Change::Imported);
    }

    /// Lane `lane`'s round ended: its generation moves on (`lane_round`), the round is counted, published for the owner's views,
    /// and the coordinator is told (`on_lane_round_end`). Called after the round's `Round` is dropped, so the lane is out of its
    /// round when the generation moves.
    pub(crate) fn round_ended(&self, lane: usize) {
        {
            let mut rounds = self.lane_rounds.lock().unwrap_or_else(PoisonError::into_inner);
            *rounds.entry(lane).or_insert(0) += 1;
        }
        self.totals.lock().unwrap_or_else(PoisonError::into_inner).rounds += 1;
        self.changes.publish(Change::Round);
        if let Some(hook) = self.on_lane_round_end.get() {
            hook();
        }
    }

    /// The rounds that have ended, over every lane (the runner's `rounds`).
    pub(crate) fn rounds_ended(&self) -> u64 {
        self.totals.lock().unwrap_or_else(PoisonError::into_inner).rounds
    }

    pub(crate) fn generation(&self) -> Generation {
        let totals = self.totals.lock().unwrap_or_else(PoisonError::into_inner);
        Generation { scans: totals.scans, imports: totals.imports }
    }
}

#[cfg(test)]
mod parks_tests {
    use std::collections::BTreeSet;

    use super::*;

    fn volumes(of: &[u64]) -> Volumes {
        Volumes { volumes: of.iter().copied().collect(), all: false }
    }

    /// A parked volume blocks only the lanes whose roots are on it (D2): a lane on another volume runs, one on it does not, and
    /// a set that is every volume (a removal's park, which no lane's own set is) blocks every lane.
    #[test]
    fn a_parked_volume_blocks_only_the_lanes_that_read_it() {
        let parks = Parks::default();
        parks.park("folder", volumes(&[7]));
        assert_eq!(parks.parked("folder"), Some(volumes(&[7])));
        assert!(!parks.is_blocked(&VolumeSet::Only(vec![3])), "a lane on another volume runs");
        assert!(parks.is_blocked(&VolumeSet::Only(vec![7])), "a lane on the parked volume waits");
        assert!(parks.is_blocked(&VolumeSet::All), "a set of every volume waits");
    }

    /// Releasing the key clears the block for the lanes that waited on it.
    #[test]
    fn releasing_the_key_clears_the_block_on_its_lanes() {
        let parks = Parks::default();
        parks.park("folder", volumes(&[7]));
        assert!(parks.is_blocked(&VolumeSet::Only(vec![7])));
        parks.release("folder");
        assert!(!parks.is_blocked(&VolumeSet::Only(vec![7])), "the released lane may run");
        assert_eq!(parks.parked("folder"), None);
    }

    /// An all-park blocks every lane, and parking again under the same key replaces the volumes.
    #[test]
    fn an_all_park_blocks_every_lane_until_the_key_is_parked_again_without_it() {
        let parks = Parks::default();
        parks.park("startup removals", Volumes { volumes: BTreeSet::new(), all: true });
        assert!(parks.is_blocked(&VolumeSet::Only(vec![1])), "every lane waits");
        parks.park("startup removals", volumes(&[]));
        assert!(!parks.is_blocked(&VolumeSet::Only(vec![1])), "replaced: no volume is parked");
    }
}
