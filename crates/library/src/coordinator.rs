//! The job's coordinator: what the lanes share, and the threads that sit beside them.
//!
//! The coordinator thread asks each library root's drive and volume (`probe`, on a probe thread of its own, with a deadline:
//! a dead drive can't be cancelled, so a probe that runs past its deadline makes its root unknown, and it is left running).
//! It plans the lanes from the answers (`lanes::plan`), starts and retires lanes to match, gives each its volumes, and routes
//! the folders asked for to the lane of their root. Nothing it does waits for a lane's round: a lane is asked to stop only
//! when it has work routed to it, or its volumes changed.
//!
//! The crop thread saves cropped copies and cuts borders (`pg_crop`). It works on the files' volumes, so it holds the lanes
//! of those volumes first: each is asked to stop, and the crop waits until its round has ended, so no lane reads a file
//! while it is cut.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use crate::{Error, Result};
use pg_catalog::{Catalog, Role, VolumeSet};
use pg_jobs::control::{Control, Hold};
use pg_jobs::panics;
use pg_jobs::pipeline::Options;
use pg_jobs::service::{Service, Waker, Woke};
use pg_model::ids::FileId;
use pg_model::job::Change;
use pg_model::location::Location;
use pg_model::notice::{ERROR_CAP, Notice, Op, Trigger, error_text, tidy};
use pg_model::num::count_u64;
use pg_model::progress::LaneProgress;
use pg_model::progress::{PassPhase, Progress};
use pg_model::removal::Volumes;
use pg_model::rules::PathRules;
use pg_platform::backoff::Backoff;
use pg_platform::drive::Drives;
use pg_platform::mounts::{Fingerprint, MountTable};
use pg_platform::native::PATH_RULES;
use pg_platform::priority::Priority;

use crate::inner::{Hand, Handed, Inner};
use crate::lanes::{self, Place, probe_place};
use crate::passes::{cap_error, cut_done};
use crate::removals;
use crate::shared::Shared;
use crate::tally::RoundEnd;

/// How long a root's probe may run before its root is taken as unknown: the lanes collapse to one until it answers.
const PROBE_DEADLINE: Duration = Duration::from_secs(5);
/// How long a retired lane gets to end its round.
const RETIRE_WAIT: Duration = Duration::from_secs(10);
/// How long the coordinator waits before it routes again after a round that failed.
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(15);
/// The tally's key for the coordinator's own failures (a lane's number is never this).
const COORDINATOR: usize = usize::MAX;

/// A lane, as the coordinator keeps it: its state and its thread, and the library roots it walks.
#[derive(Clone)]
pub(crate) struct Lane {
    pub(crate) inner: Arc<Inner>,
    service: Arc<Service>,
    roots: Vec<Location>,
}

/// A root's answer: its place, and the table's fingerprint of the root that the probe read (its stamp). It holds while the
/// fingerprint does, and a drive's change reaches the coordinator as an event (the lanes' level-triggered wakes), not as a timer.
struct Probed {
    place: Place,
    stamp: Fingerprint,
}

/// A root's probe: its answer, a mark that makes the answer stale, when the probe running now began, and, after a broken
/// answer, when the next probe is due and how many broken answers came in a row.
#[derive(Default)]
struct Probe {
    answer: Option<Probed>,
    /// When a hook marked the answer stale (a failed walk, a change the answer does not cover). A probe that started no earlier
    /// than the mark clears it; one that started before keeps it, since it may have read the table before the change.
    stale: Option<Instant>,
    running: Option<Instant>,
    /// When a broken answer's next probe is due (`Backoff` of `attempts`). Only while no probe runs: a running probe's own
    /// deadline is what the coordinator waits for (`due`).
    retry_at: Option<Instant>,
    /// The broken answers in a row (unknown, or unplugged on a mounted volume). A good answer resets it.
    attempts: u32,
    /// The fingerprint of the root when a scan under it was refused because its volume was offline (`Handed::Refused`): the scan
    /// is held while the root still holds it (`refusal_holds`), so it is not walked again at CPU speed while the volume is away.
    refused: Option<Fingerprint>,
}

impl Probe {
    /// The root's place now: its answer, or unknown once a probe has run past its deadline. `None` before any answer.
    fn place(&self, now: Instant) -> Option<Place> {
        if self.running.is_some_and(|since| now.saturating_duration_since(since) >= PROBE_DEADLINE) {
            return Some(Place::Unknown);
        }
        self.answer.as_ref().map(|answer| answer.place.clone())
    }

    /// Whether a probe is due now, and none runs: there is no answer yet, the answer is stale, or it was given against a table
    /// the root's fingerprint no longer holds (`cur`), or a scan was asked for the root newly (`fresh`), or a broken answer's
    /// retry is due. A good answer that holds is not asked again by time: there is no timer that probes a healthy root.
    fn wanted(&self, cur: &Fingerprint, now: Instant, fresh: bool) -> bool {
        self.running.is_none()
            && (fresh
                || self.stale.is_some()
                || self.retry_at.is_some_and(|at| at <= now)
                || self.answer.as_ref().is_none_or(|answer| !answer.stamp.still(cur)))
    }

    /// Keeps the answer of a probe that ended at `now`: a broken one backs off by `Backoff` of the broken answers in a row, and
    /// a good one resets them. An answer clears a stale mark only when its probe began no earlier than the mark (`started`): a
    /// probe that began before the change may have read the table before it. A round marks and asks against the same table and
    /// instant, so a probe the round itself began after marking it clears the mark (`>=`).
    fn answered(&mut self, answer: Probed, broken: bool, started: Instant, now: Instant) {
        self.running = None;
        self.attempts = if broken { self.attempts.saturating_add(1) } else { 0 };
        self.retry_at = broken.then(|| now + Backoff::default().delay(self.attempts));
        if self.stale.is_some_and(|mark| started >= mark) {
            self.stale = None;
        }
        self.answer = Some(answer);
    }

    /// When the coordinator must look at this probe again without a wake: a running probe's deadline, while it is still ahead;
    /// otherwise a broken answer's retry. A good answer has no time to wake for: it holds until the table changes or a drive
    /// notifies. A deadline already past is not a time to wake for (the probe's end wakes the coordinator), and a retry is not
    /// one while a probe runs.
    fn due(&self, now: Instant) -> Option<Instant> {
        match self.running {
            Some(since) => {
                let deadline = since + PROBE_DEADLINE;
                (deadline > now).then_some(deadline)
            }
            None => self.retry_at,
        }
    }
}

/// The coordinator's registry, under one lock.
#[derive(Default)]
struct Registry {
    lanes: Vec<Lane>,
    /// The lanes asked to end, whose threads are still ending them (`retire`): not routed to, but they may be in a round.
    retiring: Vec<Lane>,
    /// The number the next lane gets. Numbers are not reused: the tally keys its reports by them.
    next_number: usize,
    /// The folders asked for, not yet given to a lane (their root has none yet, or the request is new).
    scans: VecDeque<Location>,
    /// The crops asked for: the files, and the folder.
    crops: VecDeque<(Vec<FileId>, PathBuf)>,
    /// The cuts asked for: the files. Queued only once confirmed (`Runner::cut_borders`).
    cuts: VecDeque<Vec<FileId>>,
    /// Each library root's probe, keyed by the root as it is displayed.
    probes: BTreeMap<String, Probe>,
    /// The stamp each root in a lane holds its lane by: its fingerprint when it joined the lane (from its answer), kept until
    /// it leaves every lane. A change the stamp does not hold stops the lane (`route`). Keyed as `probes` is.
    stamps: BTreeMap<String, Fingerprint>,
    /// The folders asked for since the coordinator last probed their root: each asks for one probe of its root, and a folder
    /// merely re-pushed by `route_scans` asks for none.
    fresh: Vec<Location>,
    /// The files turned since the coordinator last routed: the lanes of their volumes start again (`Lanes::wake_files`).
    turned: Vec<FileId>,
}

/// The indexes of the lanes whose volumes include one of `volumes`: the lanes that read the files on those volumes.
pub(crate) fn lanes_with(sets: &[VolumeSet], volumes: &BTreeSet<u64>) -> Vec<usize> {
    sets.iter()
        .enumerate()
        .filter(|(_, set)| volumes.iter().any(|&volume| set.contains(volume)))
        .map(|(index, _)| index)
        .collect()
}

/// The volume of `root` among `volumes`, if it has one.
fn volume_of(volumes: &[(Location, u64)], root: &Location) -> Option<u64> {
    volumes.iter().find(|(path, _)| path == root).map(|(_, volume)| *volume)
}

/// Whether a folder under a root whose refusal (`refused`, the root's fingerprint when its scan was refused) is held, against the
/// root's fingerprint now (`cur`): held while the refusal's fingerprint still holds. A refusal that no longer holds is released
/// (cleared), so the folder is routed again.
fn refusal_holds(refused: &mut Option<Fingerprint>, cur: &Fingerprint) -> bool {
    match refused {
        Some(stamp) if stamp.still(cur) => true,
        _ => {
            *refused = None;
            false
        }
    }
}

/// Whether a lane whose non-resumable read is of `full` (`None`: it reads none) keeps that read through a change of its volume
/// set: the volume it reads is still in the set. Only the read's own volume going away stops it (a full read is not restarted
/// for another volume's change).
fn guards_full_read(full: Option<u64>, set: &VolumeSet) -> bool {
    full.is_some_and(|volume| set.contains(volume))
}

/// Whether a change of `root`'s fingerprint from `stamp` to `cur` leaves a lane's non-resumable read of `full` alone: a read of
/// another volume is not touched, and a read of this root's volume is kept while the volume is still shown through the same
/// GUID. Only the read's own volume going away, or changing its GUID, stops it.
fn change_keeps_full_read(full: Option<u64>, root: &Location, stamp: &Fingerprint, cur: &Fingerprint) -> bool {
    match full {
        None => false,
        Some(volume) if volume != root.volume() => true,
        Some(_) => cur.shown_now() && stamp.guid() == cur.guid(),
    }
}

/// Takes the walks of a lane (`inner`) under any of `roots` out of its queue and its busy list, and returns them: the
/// coordinator routes them again (a shrunk lane gave them up).
fn take_scans_under(inner: &Inner, roots: &[Location]) -> Vec<Location> {
    let rules = PATH_RULES;
    let under = |path: &Location| roots.iter().any(|root| rules.location_under(path, root));
    let mut taken = Vec::new();
    inner.scans().retain(|path| {
        let keep = !under(path);
        if !keep {
            taken.push(path.clone());
        }
        keep
    });
    inner.busy().retain(|path| {
        let keep = !under(path);
        if !keep {
            taken.push(path.clone());
        }
        keep
    });
    taken
}

/// Keeps the lanes' stamps against the table this round reads. A root that newly joins a lane takes the stamp of its answer (the
/// table's own fingerprint of it while it has none); a stamp the table no longer holds stops the lane the root is in, unless the
/// change leaves that lane's non-resumable read alone, and marks the root's answer stale, so it is asked again. Stamps of roots
/// in no lane are dropped. Under the registry lock, so no lane is routed to between the comparison and the stop.
fn stamp_lanes(reg: &mut Registry, rules: &PathRules, table: &MountTable, now: Instant) {
    let in_lane: BTreeSet<String> =
        reg.lanes.iter().flat_map(|lane| lane.roots.iter()).map(|root| rules.display_location(root)).collect();
    reg.stamps.retain(|key, _| in_lane.contains(key));
    for lane in &reg.lanes {
        for root in &lane.roots {
            let key = rules.display_location(root);
            let cur = table.fingerprint(root);
            match reg.stamps.get(&key).cloned() {
                None => {
                    let stamp = reg
                        .probes
                        .get(&key)
                        .and_then(|probe| probe.answer.as_ref())
                        .map_or_else(|| cur.clone(), |answer| answer.stamp.clone());
                    reg.stamps.insert(key, stamp);
                }
                Some(stamp) if stamp.still(&cur) => {}
                Some(stamp) => {
                    let keep = change_keeps_full_read(lane.inner.full_read(), root, &stamp, &cur);
                    reg.stamps.insert(key.clone(), cur);
                    if !keep {
                        lane.inner.ctl.request_stop();
                        lane.service.wake();
                        if let Some(probe) = reg.probes.get_mut(&key) {
                            probe.stale = Some(now);
                        }
                    }
                }
            }
        }
    }
}

/// The job's lanes, and the coordinator and crop threads beside them.
pub(crate) struct Lanes {
    /// The run's root control: its global pause, and its stop reaches every lane and the crop.
    pub(crate) root: Arc<Control>,
    /// The crop thread's control: a child of the root, shown as a job of its own.
    crop_ctl: Arc<Control>,
    /// The removals' control: a child of the root too, shown as a job of its own (the delete job's progress, and its pause).
    /// The hide job waits on it as well: its stop stops both removal jobs.
    pub(crate) removal_ctl: Arc<Control>,
    /// The Upgrade's control, a child of the root as the other jobs' are: its phase is `Upgrade` while a step is due and
    /// running (`run_upgrades`), and it is shown with the other jobs' progress (`controls`).
    upgrade_ctl: Arc<Control>,
    pub(crate) shared: Arc<Shared>,
    /// Where the roots' drives are asked (the system's, or a test's).
    drives: Arc<dyn Drives + Send + Sync>,
    registry: Mutex<Registry>,
    /// The removals the hide job has hidden in this run, by park key (`hide_marker`): the delete job deletes these, and no
    /// other. Cleared when a removal is begun (`park_removal`), so a folder removed again is hidden again.
    hidden: Mutex<BTreeSet<String>>,
    coordinator: OnceLock<Arc<Service>>,
    cropper: OnceLock<Arc<Service>>,
    /// The hide job: hides a removal's folder under its park, as soon as the removal is begun.
    hide: OnceLock<Arc<Service>>,
    /// The delete job: deletes the files of the removals the hide job has hidden.
    deletes: OnceLock<Arc<Service>>,
    /// The Upgrade job: runs the version recomputes' batches while a step is due (`run_upgrades`, BOUNDED_MEMORY_PLAN 2.5).
    upgrader: OnceLock<Arc<Service>>,
    /// The probes the coordinator has started (`spawn_probe`), and the rounds it has finished (`coordinate`): the tests count them.
    #[cfg(test)]
    probes_asked: AtomicUsize,
    #[cfg(test)]
    rounds_done: AtomicUsize,
}

/// How often the removals are looked at without a wake: a removal kept for an unfinished write is tried again then.
const REMOVAL_RECHECK: Duration = Duration::from_secs(30);

/// How often the Upgrade is looked at without a wake: a step that is due runs at the first look, and one that a run ended
/// early (another instance's lease, an error) is tried again at the next.
const UPGRADE_RECHECK: Duration = Duration::from_secs(30);

/// One crop or cut, as the crop thread takes it from the queues.
enum Job {
    Save(Vec<FileId>, PathBuf),
    Cut(Vec<FileId>),
}

/// How a crop or cut ended: finished, or stopped with its rest to do.
enum Done {
    Finished,
    Stopped(Job),
}

impl Lanes {
    /// Starts the coordinator and the crop thread. No lane yet: the coordinator makes them when it has the roots' places.
    /// The folders' keys are current before any of it starts (`keys_first`).
    pub(crate) fn start(
        shared: Arc<Shared>,
        root: Arc<Control>,
        drives: Arc<dyn Drives + Send + Sync>,
    ) -> Result<Arc<Lanes>> {
        keys_first(&shared)?;
        let crop_ctl = root.lane();
        let removal_ctl = root.lane();
        let upgrade_ctl = root.lane();
        // The lanes' CPU is shared: their workers take permits, so two drives' decoders share the cores.
        let cpus = pg_jobs::pipeline::cpus();
        root.share_cpu(cpus);
        // No memory is shared out: each lane's passes hold what their files in flight take (no cap, by decision).
        let lanes = Arc::new(Lanes {
            root,
            crop_ctl,
            removal_ctl,
            upgrade_ctl,
            shared,
            drives,
            registry: Mutex::new(Registry::default()),
            hidden: Mutex::new(BTreeSet::new()),
            coordinator: OnceLock::new(),
            cropper: OnceLock::new(),
            hide: OnceLock::new(),
            deletes: OnceLock::new(),
            upgrader: OnceLock::new(),
            #[cfg(test)]
            probes_asked: AtomicUsize::new(0),
            #[cfg(test)]
            rounds_done: AtomicUsize::new(0),
        });
        // The removals an earlier run left are parked before any lane starts (D5), and released by the hide job once hidden.
        park_earlier_removals(&lanes.shared);
        let weak = Arc::downgrade(&lanes);
        let coordinator = Service::start("lane-coord", move |waker| coordinate(&weak, waker))
            .map_err(|e| Error::step("can't start the lane coordinator", e))?;
        let _ = lanes.coordinator.set(Arc::new(coordinator));
        let weak = Arc::downgrade(&lanes);
        let cropper = Service::start("crop-job", move |waker| crop(&weak, waker))
            .map_err(|e| Error::step("start the crop job", e))?;
        let _ = lanes.cropper.set(Arc::new(cropper));
        let weak = Arc::downgrade(&lanes);
        let hide = Service::start("hide-job", move |waker| hide_removals(&weak, waker))
            .map_err(|e| Error::step("start the hide job", e))?;
        let _ = lanes.hide.set(Arc::new(hide));
        let weak = Arc::downgrade(&lanes);
        let deletes = Service::start("del-job", move |waker| delete_removals(&weak, waker))
            .map_err(|e| Error::step("start the delete job", e))?;
        let _ = lanes.deletes.set(Arc::new(deletes));
        let weak = Arc::downgrade(&lanes);
        let upgrader = Service::start("upgrade-job", move |waker| run_upgrades(&weak, waker))
            .map_err(|e| Error::step("start the upgrade job", e))?;
        let _ = lanes.upgrader.set(Arc::new(upgrader));
        Ok(lanes)
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The lanes now, in order.
    pub(crate) fn all(&self) -> Vec<Lane> {
        self.registry().lanes.clone()
    }

    /// The lanes being ended (retired, and not yet ended): not among [`Lanes::all`], but possibly still in a round.
    pub(crate) fn retiring(&self) -> Vec<Lane> {
        self.registry().retiring.clone()
    }

    /// Each lane's progress, with its drive's label: the probe's answer for the lane's first root.
    pub(crate) fn progress_lines(&self) -> Vec<LaneProgress> {
        self.all()
            .iter()
            .map(|lane| {
                // One snapshot for both, so a row's phase and its time since work agree.
                let (progress, since_work) = lane.inner.ctl.snapshot_since();
                LaneProgress {
                    number: lane.inner.number,
                    label: lane.inner.label(),
                    progress,
                    since_work,
                    paused: lane.inner.ctl.is_own_paused(),
                    readers: lane.inner.readers_now(),
                }
            })
            .collect()
    }

    /// Pauses or resumes the lane numbered `number` alone. `false` when no lane has that number (it has retired).
    pub(crate) fn set_lane_paused(&self, number: usize, paused: bool) -> bool {
        match self.all().iter().find(|lane| lane.inner.number == number) {
            Some(lane) => {
                lane.inner.ctl.set_paused(paused);
                true
            }
            None => false,
        }
    }

    /// The crop thread's progress and time since work, read together.
    pub(crate) fn crop_snapshot(&self) -> (Progress, Option<Duration>) {
        self.crop_ctl.snapshot_since()
    }

    /// The controls of the crop thread and the lanes, the crop's first: each one's progress is a line of its own.
    pub(crate) fn controls(&self) -> Vec<Arc<Control>> {
        let mut controls = vec![self.crop_ctl.clone(), self.removal_ctl.clone(), self.upgrade_ctl.clone()];
        controls.extend(self.all().into_iter().map(|lane| lane.inner.ctl.clone()));
        controls
    }

    fn wake_coordinator(&self) {
        if let Some(service) = self.coordinator.get() {
            service.wake();
        }
    }

    fn wake_cropper(&self) {
        if let Some(service) = self.cropper.get() {
            service.wake();
        }
    }

    /// A removal was begun (`Catalog::begin_removal`): the hide job hides its folder now, and not at its next recheck.
    pub(crate) fn wake_removals(&self) {
        if let Some(service) = self.hide.get() {
            service.wake();
        }
    }

    /// A removal's folder was hidden: the delete job deletes the files of the hidden removals now.
    fn wake_deletes(&self) {
        if let Some(service) = self.deletes.get() {
            service.wake();
        }
    }

    /// Folders to walk: each goes to the lane of its root, once the coordinator has routed it.
    pub(crate) fn request_scans(&self, roots: Vec<Location>) {
        {
            let mut reg = self.registry();
            for root in roots {
                if !reg.fresh.contains(&root) {
                    reg.fresh.push(root.clone());
                }
                if !reg.scans.contains(&root) {
                    reg.scans.push_back(root);
                }
            }
        }
        self.wake_coordinator();
    }

    /// The mount table was replaced: the coordinator reads the roots' answers again, and compares each lane's stamps with the
    /// table it now has. Only the wake: the comparison is the coordinator's, under its lock.
    pub(crate) fn mounts_changed(&self) {
        self.wake_coordinator();
    }

    /// Whether every request has been given to a lane: no crop or cut is waiting for one, no turned file is waiting for its lane to
    /// start again, and, when `scans` (the scan pass runs), no scan is waiting either (`Runner::quiescent`). A scan waiting for a
    /// root with no lane is waiting too.
    pub(crate) fn unrouted(&self, scans: bool) -> bool {
        let reg = self.registry();
        (!scans || reg.scans.is_empty()) && reg.crops.is_empty() && reg.cuts.is_empty() && reg.turned.is_empty()
    }

    /// A library folder was removed: the scans asked for under `root` are dropped, and a walk of a folder under it stops.
    /// That walk writes nothing more: the removal took its lease (`Catalog::remove_root`).
    pub(crate) fn stop_scans_under(&self, root: &Location) {
        let rules = PATH_RULES;
        {
            let mut reg = self.registry();
            reg.scans.retain(|path| !rules.location_under(path, root));
            for lane in &reg.lanes {
                lane.inner.scans().retain(|path| !rules.location_under(path, root));
                lane.inner.busy().retain(|path| !rules.location_under(path, root));
                let running = lane.inner.scanning.lock().unwrap_or_else(PoisonError::into_inner).clone();
                if running.is_some_and(|path| rules.location_under(&path, root)) {
                    lane.inner.ctl.request_stop();
                    lane.service.wake();
                }
            }
        }
        self.wake_coordinator();
    }

    pub(crate) fn request_crop(&self, ids: Vec<FileId>, folder: PathBuf) {
        self.registry().crops.push_back((ids, folder));
        self.wake_cropper();
    }

    pub(crate) fn request_cut(&self, ids: Vec<FileId>) {
        self.registry().cuts.push_back(ids);
        self.wake_cropper();
    }

    /// The catalog has new work outside a scan (a file was turned): every lane starts a round, and one that is running
    /// stops its round at its next file to do it. `stop` says whether the running rounds stop.
    pub(crate) fn wake_all(&self, stop: bool) {
        for lane in self.all() {
            if stop {
                lane.inner.ctl.request_stop();
            }
            lane.service.wake();
        }
        self.wake_coordinator();
    }

    /// Files were turned (their analysis is stale): the lanes of their volumes stop their rounds and start again, and the
    /// other lanes keep theirs. A file the catalog doesn't know has no volume, so every lane is woken for it.
    pub(crate) fn wake_files(&self, ids: Vec<FileId>) {
        if ids.is_empty() {
            return;
        }
        self.registry().turned.extend(ids);
        self.wake_coordinator();
    }

    /// The number of cuts queued and not yet begun (tests: a cut is queued only once confirmed).
    #[cfg(test)]
    pub(crate) fn cuts_queued(&self) -> usize {
        self.registry().cuts.len()
    }

    /// Stops every thread: the coordinator, the crop thread and the removal jobs first (so no lane starts after the lanes are
    /// asked), then the lanes, each after its round. `false` if one is still running when `timeout` is spent.
    pub(crate) fn stop(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut stopped = true;
        self.root.request_stop();
        let services =
            [self.coordinator.get(), self.cropper.get(), self.hide.get(), self.deletes.get(), self.upgrader.get()];
        for service in services.into_iter().flatten() {
            service.quit();
            self.root.wake();
            stopped &= service.stop_within(deadline.saturating_duration_since(Instant::now()));
        }
        let mut lanes = self.all();
        lanes.extend(self.retiring());
        for lane in &lanes {
            lane.inner.ctl.request_stop();
            lane.service.quit();
            lane.inner.ctl.wake();
        }
        for lane in &lanes {
            stopped &= lane.service.stop_within(deadline.saturating_duration_since(Instant::now()));
        }
        stopped
    }

    /// The coordinator's round: the roots' places, the lanes they make, the scans routed, and the lanes retired. Returns
    /// when the coordinator must look again, if it must without a wake (a probe's deadline, an answer's expiry).
    fn route(self: &Arc<Self>, catalog: &mut Option<Catalog>) -> Result<Option<Duration>> {
        let conn = match catalog.take() {
            Some(c) => c,
            None => Catalog::open(&self.shared.catalog_path, PATH_RULES, Role::Coordinator)?,
        };
        let rules = conn.rules();
        // The requests are taken before the roots are read (section 2): the app adds a root before it asks for its scan, so
        // every request taken here is for a root the read below includes. A failure before they are routed puts them back.
        let pending = std::mem::take(&mut self.registry().scans);
        let roots: Vec<Location> = match conn.roots() {
            Ok(roots) => roots.into_iter().map(|r| r.location).collect(),
            Err(e) => {
                self.unroute(pending);
                return Err(e.into());
            }
        };
        let now = Instant::now();
        // The table this round reads, once: every answer's stamp is this table's fingerprint of its root, and the stamps are
        // compared with it below, so the lanes and the answers agree on what the drives were.
        let table = self.shared.mounts.table();
        let turned = std::mem::take(&mut self.registry().turned);
        if !turned.is_empty() {
            // The volumes the turned files are on. A file with no volume (not in the catalog, or the lookup failed) wakes every
            // lane: the safe answer, since no lane can be shown to be unaffected. Each file is looked up on its own, so one such
            // file among known ones still wakes them all.
            let mut volumes = BTreeSet::new();
            let mut unknown = false;
            for id in &turned {
                match conn.volumes_of(std::slice::from_ref(id)) {
                    Ok(found) if !found.is_empty() => volumes.extend(found),
                    _ => unknown = true,
                }
            }
            let reg = self.registry();
            let sets: Vec<VolumeSet> = reg.lanes.iter().map(|lane| lane.inner.volume_set()).collect();
            let wake = if unknown { (0..sets.len()).collect() } else { lanes_with(&sets, &volumes) };
            for (index, lane) in reg.lanes.iter().enumerate() {
                if wake.contains(&index) {
                    lane.inner.ctl.request_stop();
                    lane.service.wake();
                }
            }
        }
        let (retiring, next) = {
            let mut guard = self.registry();
            let reg: &mut Registry = &mut guard;
            // The probes are keyed by each root as it is displayed (a location is not ordered, so it is not a key itself).
            let keys: Vec<String> = roots.iter().map(|root| rules.display_location(root)).collect();
            reg.probes.retain(|key, _| keys.contains(key));
            reg.fresh.retain(|path| roots.iter().any(|root| rules.location_under(path, root)));
            for (root, key) in roots.iter().zip(&keys) {
                let fresh = reg.fresh.iter().any(|path| rules.location_under(path, root));
                let cur = table.fingerprint(root);
                let probe = reg.probes.entry(key.clone()).or_default();
                if probe.wanted(&cur, now, fresh) {
                    probe.running = Some(now);
                    probe.retry_at = None;
                    reg.fresh.retain(|path| !rules.location_under(path, root));
                    if self.spawn_probe(root.clone(), key.clone(), rules, table.clone(), now).is_err() {
                        // No thread to ask with: the root is unknown, and broken, until a probe can run (one lane, the fail-closed
                        // answer), and it is asked again after a backoff.
                        let probe = reg.probes.entry(key.clone()).or_default();
                        probe.answered(Probed { place: Place::Unknown, stamp: cur }, true, now, now);
                    }
                }
            }
            // While any lane is in a non-resumable read, a probe past its deadline keeps its root's last answer: the deadline's
            // unknown of any root would collapse the lanes, and the collapse would retire the reading lane (`guards_full_read`).
            let reading = reg.lanes.iter().any(|lane| lane.inner.full_read().is_some());
            let places: Vec<(Location, Option<Place>)> = roots
                .iter()
                .zip(&keys)
                .map(|(root, key)| {
                    let place = reg.probes.get(key).and_then(|probe| probe.place(now));
                    let place = match place {
                        Some(Place::Unknown) if reading => reg
                            .probes
                            .get(key)
                            .and_then(|probe| probe.answer.as_ref().map(|answer| answer.place.clone())),
                        other => other,
                    };
                    (root.clone(), place)
                })
                .collect();
            let volumes: Vec<(Location, u64)> = places
                .iter()
                .filter_map(|(root, place)| match place {
                    Some(Place::Mounted { volume, .. }) => Some((root.clone(), *volume)),
                    _ => None,
                })
                .collect();
            let groups = lanes::plan(&places);
            let before = lane_names(&reg.lanes);
            let (retiring, moved) = match self.assign_lanes(reg, &groups, &volumes) {
                Ok(assigned) => assigned,
                Err(e) => {
                    requeue(&mut reg.scans, pending);
                    return Err(e);
                }
            };
            // The scans a shrunk lane gave up join this round's, so they are routed below, not left for a wake that may not come.
            let mut pending = pending;
            pending.extend(moved);
            stamp_lanes(reg, &rules, &table, now);
            for lane in &reg.lanes {
                let place_of =
                    |root: &Location| places.iter().find(|(path, _)| path == root).and_then(|(_, place)| place.clone());
                lane.inner.set_label(crate::lanes::drive_label(&lane.roots, place_of));
                // The lane's tuners follow its drive: bound on every round, started again only when it changed.
                lane.inner.bind_drive(crate::lanes::lane_drive(&lane.roots, place_of).as_ref());
            }
            // A label that changed and a lane that retired change the rows without any progress event: tell the hook.
            // The hook only publishes on the bus, so it is safe under the registry lock.
            if before != lane_names(&reg.lanes) {
                self.root.announce();
            }
            // A folder whose volume was offline when its walk was refused waits in the queue while its root still holds that
            // refusal; the others are routed. The refusal is released as soon as the root's fingerprint changes.
            let mut ready = VecDeque::new();
            let mut held = VecDeque::new();
            for path in pending {
                let root = roots.iter().find(|root| rules.location_under(&path, root));
                let hold = root.is_some_and(|root| {
                    let cur = table.fingerprint(root);
                    reg.probes
                        .get_mut(&rules.display_location(root))
                        .is_some_and(|probe| refusal_holds(&mut probe.refused, &cur))
                });
                if hold { held.push_back(path) } else { ready.push_back(path) }
            }
            requeue(&mut reg.scans, held);
            route_scans(reg, &rules, &roots, ready);
            let next = reg.probes.values().filter_map(|probe| probe.due(now)).min();
            (retiring, next.map(|due| due.saturating_duration_since(Instant::now())))
        };
        self.retire(retiring);
        *catalog = Some(conn);
        Ok(next)
    }

    /// Matches the lanes to the groups of roots the plan made: a group keeps the lane that holds most of its roots, and
    /// gets a new lane when none does. The lanes no group keeps are returned to be retired; a kept lane whose volumes changed
    /// is asked to stop, so its round starts again with them.
    ///
    /// The scans a lane gives up when it shrinks (its roots' walks queued or begun there) are returned too: the round routes
    /// them, since no wake is issued for them later.
    fn assign_lanes(
        self: &Arc<Self>,
        reg: &mut Registry,
        groups: &[Vec<Location>],
        volumes: &[(Location, u64)],
    ) -> Result<(Vec<Lane>, Vec<Location>)> {
        let mut old: Vec<Option<Lane>> = std::mem::take(&mut reg.lanes).into_iter().map(Some).collect();
        let mut kept: Vec<Lane> = Vec::with_capacity(groups.len());
        let mut moved: Vec<Location> = Vec::new();
        let mut failure = None;
        for group in groups {
            let best = old
                .iter()
                .enumerate()
                .filter_map(|(index, lane)| {
                    let lane = lane.as_ref()?;
                    let shared = group.iter().filter(|root| lane.roots.contains(root)).count();
                    (shared > 0).then_some((index, shared))
                })
                .max_by_key(|&(index, shared)| (shared, Reverse(index)));
            let lane = match best.and_then(|(index, _)| old.get_mut(index).and_then(Option::take)) {
                Some(lane) => lane,
                None => match self.spawn_lane(reg) {
                    Ok(lane) => {
                        // A pause the lanes this group takes over from held is the user's: the new lane keeps it.
                        let paused = old.iter().flatten().any(|previous| {
                            let shares = group.iter().any(|root| previous.roots.contains(root));
                            shares && previous.inner.ctl.is_own_paused()
                        });
                        if paused {
                            lane.inner.ctl.set_paused(true);
                        }
                        lane
                    }
                    Err(e) => {
                        failure = Some(e);
                        break;
                    }
                },
            };
            // The roots the lane held and the group does not keep: their walks go back to this round, to the lanes that hold them now.
            let gone: Vec<Location> = lane.roots.iter().filter(|root| !group.contains(root)).cloned().collect();
            if !gone.is_empty() {
                moved.extend(take_scans_under(&lane.inner, &gone));
            }
            kept.push(Lane { roots: group.clone(), ..lane });
        }
        // Whatever the spawn failure left unplanned keeps running, as before: the lanes are returned to the registry.
        let mut retiring: Vec<Lane> = old.into_iter().flatten().collect();
        if let Some(e) = failure {
            requeue(&mut reg.scans, moved.into_iter().collect());
            reg.lanes.append(&mut retiring);
            reg.lanes.append(&mut kept);
            return Err(e);
        }
        let single = kept.len() == 1;
        for lane in &kept {
            let set = crate::lanes::lane_volumes(single, lane.roots.iter().filter_map(|root| volume_of(volumes, root)));
            // A change of the lane's volumes stops its round, unless the lane is in a non-resumable read that the change leaves alone.
            if lane.inner.volume_set() != set && !guards_full_read(lane.inner.full_read(), &set) {
                lane.inner.ctl.request_stop();
                lane.service.wake();
            }
            lane.inner.set_volumes(set);
        }
        reg.lanes = kept;
        Ok((retiring, moved))
    }

    /// Requests taken from the queue and not routed (the round failed before it routed them) go back to its front.
    fn unroute(&self, pending: VecDeque<Location>) {
        requeue(&mut self.registry().scans, pending);
    }

    /// Stops the retired lanes, and ends them on a thread of their own: the coordinator does not wait for a lane's round.
    /// Their queued and refused scans go back to the coordinator once they have ended, to be routed to the lanes that hold
    /// their roots now. Until then they are in the registry's retiring list.
    fn retire(self: &Arc<Self>, retiring: Vec<Lane>) {
        if retiring.is_empty() {
            return;
        }
        {
            let mut reg = self.registry();
            for lane in &retiring {
                reg.lanes.retain(|kept| kept.inner.number != lane.inner.number);
            }
            reg.retiring.extend(retiring.iter().cloned());
        }
        for lane in &retiring {
            // A lane in a non-resumable read is not asked to stop: the read is not restarted (`guards_full_read`). It quits, so
            // it ends after its read.
            if lane.inner.full_read().is_none() {
                lane.inner.ctl.request_stop();
            }
            lane.service.quit();
            lane.inner.ctl.wake();
        }
        let weak = Arc::downgrade(self);
        let ending = retiring.clone();
        let spawned =
            std::thread::Builder::new().name("lane-retire".into()).spawn(move || finish_retired(&weak, ending));
        // No thread to end them on: they are ended here, which waits as the coordinator's own round would.
        if spawned.is_err() {
            finish_retired(&Arc::downgrade(self), retiring);
        }
    }

    /// The lanes' news (`Handed`): recorded under the registry lock, and the coordinator woken. A refused folder is held on its
    /// root's probe, with the fingerprint the walk's table gave the root, and queued; a folder under no root of a lane is dropped
    /// (the lane's root is gone, so is the folder's).
    fn handed(&self, handed: Handed) {
        match handed {
            Handed::Refused { path, table } => {
                {
                    let mut guard = self.registry();
                    let reg: &mut Registry = &mut guard;
                    let rules = PATH_RULES;
                    let root = reg
                        .lanes
                        .iter()
                        .flat_map(|lane| lane.roots.iter())
                        .find(|root| rules.location_under(&path, root))
                        .cloned();
                    if let Some(root) = root {
                        let key = rules.display_location(&root);
                        reg.probes.entry(key).or_default().refused = Some(table.fingerprint(&root));
                        if !reg.scans.contains(&path) {
                            reg.scans.push_back(path);
                        }
                    }
                }
                self.wake_coordinator();
            }
            Handed::Failed { path } => {
                let now = Instant::now();
                {
                    let mut guard = self.registry();
                    let reg: &mut Registry = &mut guard;
                    let rules = PATH_RULES;
                    // The lane whose walk failed: its mounted roots are asked again. Their answers stay (the failed walk does not
                    // retire the lane), and a probe that began before this mark keeps the mark until it answers (`Probe::answered`).
                    let roots: Vec<Location> = reg
                        .lanes
                        .iter()
                        .find(|lane| lane.roots.iter().any(|root| rules.location_under(&path, root)))
                        .map(|lane| lane.roots.clone())
                        .unwrap_or_default();
                    for root in &roots {
                        let Some(probe) = reg.probes.get_mut(&rules.display_location(root)) else { continue };
                        if matches!(probe.answer.as_ref().map(|answer| &answer.place), Some(Place::Mounted { .. })) {
                            probe.stale = Some(now);
                        }
                    }
                }
                self.wake_coordinator();
            }
        }
    }

    /// A new lane: its state (a child of the root's control), and its thread, which waits for its first round. Its news goes
    /// to the coordinator through a hook that holds the coordinator weakly.
    fn spawn_lane(self: &Arc<Self>, reg: &mut Registry) -> Result<Lane> {
        let number = reg.next_number;
        reg.next_number += 1;
        let weak = Arc::downgrade(self);
        let hand: Hand = Arc::new(move |handed| {
            if let Some(lanes) = weak.upgrade() {
                lanes.handed(handed);
            }
        });
        let inner = Arc::new(Inner::new(self.shared.clone(), number, self.root.lane(), hand));
        let job = inner.clone();
        let service = Service::start(&format!("lane-{number}-round"), move |waker| job.run(waker))
            .map_err(|e| Error::step("start a background job lane", e))?;
        tracing::info!(lane = number, "lane created");
        Ok(Lane { inner, service: Arc::new(service), roots: Vec::new() })
    }

    /// Asks a root's drive on a thread of its own, against `table` (the table this round read, so the answer's stamp is the
    /// table the probe used). The answer is kept on the root's probe, and wakes the coordinator. A broken answer (unknown, or
    /// unplugged on a volume that is mounted) backs off by `Backoff` from the broken answers in a row. `started` is when the
    /// round began the probe, which decides whether a stale mark is cleared by its answer.
    fn spawn_probe(
        self: &Arc<Self>,
        root: Location,
        key: String,
        rules: PathRules,
        table: Arc<MountTable>,
        started: Instant,
    ) -> std::io::Result<()> {
        let weak = Arc::downgrade(self);
        let drives = self.drives.clone();
        #[cfg(test)]
        self.probes_asked.fetch_add(1, Ordering::SeqCst);
        std::thread::Builder::new().name("drive-probe".into()).spawn(move || {
            let place = probe_place(rules, &root, &table, drives.as_ref());
            let stamp = table.fingerprint(&root);
            // Unplugged on a volume that is mounted is a folder gone or renamed: that is retried, not seen by an event.
            let broken = match &place {
                Place::Unknown => true,
                Place::Unplugged => table.full(&root).is_some(),
                Place::Mounted { .. } => false,
            };
            if let Some(lanes) = weak.upgrade() {
                {
                    let mut reg = lanes.registry();
                    if let Some(probe) = reg.probes.get_mut(&key) {
                        probe.answered(Probed { place, stamp }, broken, started, Instant::now());
                    }
                }
                lanes.wake_coordinator();
            }
        })?;
        Ok(())
    }

    /// Holds the lanes that own `volumes`, and waits until each has ended its round: a crop or a cut is about to change
    /// files on those volumes, which the lanes read. `None` when the crop is stopped first (the holds are given back).
    pub(crate) fn park(&self, volumes: &BTreeSet<u64>) -> Option<Vec<Hold>> {
        self.park_owners(&Volumes { volumes: volumes.clone(), all: false }, &self.crop_ctl)
    }

    /// The lanes that own `parked`'s volumes (every lane when `parked.all`).
    fn lanes_on(&self, parked: &Volumes) -> Vec<Lane> {
        let all = self.all();
        if parked.all {
            return all;
        }
        let sets: Vec<VolumeSet> = all.iter().map(|lane| lane.inner.volume_set()).collect();
        lanes_with(&sets, &parked.volumes).into_iter().filter_map(|index| all.get(index).cloned()).collect()
    }

    /// Holds the lanes that own `parked`'s volumes, asks them to stop, and waits until each has ended its round. `stop` is
    /// the caller's control: when it is asked first, `None` (the holds are given back, and nothing was changed).
    pub(crate) fn park_owners(&self, parked: &Volumes, stop: &Control) -> Option<Vec<Hold>> {
        let owners = self.lanes_on(parked);
        let holds: Vec<Hold> = owners
            .iter()
            .map(|lane| {
                let hold = lane.inner.ctl.hold();
                lane.inner.ctl.request_stop();
                lane.service.wake();
                hold
            })
            .collect();
        for lane in &owners {
            if !lane.inner.ctl.wait_idle(stop) {
                return None;
            }
        }
        // `wait_idle` looks at the stop only while it waits: a stop asked while the lanes were parked is seen here too, when
        // they were already idle and it did not wait (the removal then leaves its park, as a stop during the wait does).
        if stop.stop_requested() {
            return None;
        }
        Some(holds)
    }

    /// A removal began (`Begun::Started`): its lanes are parked now, without waiting, so no lane starts a round on the
    /// folder's volumes from here (section 1, D1). The rounds running are asked to stop; the removal job waits for them and
    /// takes its own holds before it hides the files.
    pub(crate) fn park_removal(&self, path: &Location, volumes: &Volumes) {
        // The removal is begun now, so its folder is hidden by the hide job again, whatever an earlier removal of it left.
        self.hidden_set().remove(&park_key(path));
        self.shared.parks.park(&park_key(path), volumes.clone());
        for lane in self.lanes_on(volumes) {
            lane.inner.ctl.request_stop();
            lane.service.wake();
        }
    }

    /// One crop or cut: its files' volumes are parked, and it runs on a connection of the crop thread's.
    fn job(&self, conn: &mut Option<Catalog>, job: Job) -> Result<Done> {
        let catalog = match conn.take() {
            Some(c) => c,
            None => Catalog::open(&self.shared.catalog_path, PATH_RULES, Role::Coordinator)?,
        };
        let ids = match &job {
            Job::Save(ids, _) | Job::Cut(ids) => ids,
        };
        let volumes = catalog.volumes_of(ids)?;
        let Some(_holds) = self.park(&volumes) else {
            *conn = Some(catalog);
            return Ok(Done::Stopped(job));
        };
        let opts = Options::new(Priority::BelowNormal);
        let done = match job {
            Job::Save(ids, folder) => {
                match pg_crop::save(&catalog, &self.shared.mounts.table(), &ids, &folder, &opts, &self.crop_ctl) {
                    // A stop tells what was saved (or skipped, or failed) by then, and how many were not reached: the rest is queued
                    // again, and the notice says so.
                    Ok(s) => {
                        self.shared.notices.post(Notice::Cropped {
                            folder: folder.display().to_string(),
                            saved: count_u64(s.saved),
                            skipped: count_u64(s.skipped),
                            failed: count_u64(s.failed),
                            failures: s.failures.into_iter().map(cap_error).collect(),
                            unfinished: count_u64(s.remaining.len()),
                            changed: count_u64(s.changed),
                            missing: count_u64(s.missing),
                            offline: count_u64(s.offline),
                        });
                        if s.remaining.is_empty() {
                            Done::Finished
                        } else {
                            Done::Stopped(Job::Save(s.remaining, folder))
                        }
                    }
                    Err(e) => {
                        self.shared.notices.post(Notice::CropFailed { error: error_text(&e) });
                        Done::Finished
                    }
                }
            }
            // The presence check runs on its own connection, shared by the cut's writers: a folder removed while the cut runs
            // is not written to.
            Job::Cut(ids) => match Catalog::open(&self.shared.catalog_path, PATH_RULES, Role::Coordinator)
                .map(Mutex::new)
                .map_err(Error::from)
                .and_then(|checker| {
                    // A failed check fails its file (the cut counts it), never reads as "gone". A poisoned lock is taken as it
                    // is: the checker only reads a row, so a panic that poisoned it left nothing half done.
                    let present = |id: FileId| {
                        let guard = checker.lock().unwrap_or_else(PoisonError::into_inner);
                        guard.is_present(id)
                    };
                    let mounts = self.shared.mounts.table();
                    pg_crop::cut(&catalog, &mounts, &ids, true, &opts, &self.crop_ctl, &present).map_err(Error::from)
                }) {
                Ok(s) => {
                    // The cut's files are forgotten and analyzed again, whether or not the cut is done.
                    cut_done(&self.shared, &s.cut);
                    // A stop tells the originals it cut (or skipped, or failed) by then, and how many were not reached: the rest is
                    // queued again, and the notice says so.
                    self.shared.notices.post(Notice::BordersCut {
                        saved: count_u64(s.saved),
                        skipped: count_u64(s.skipped),
                        failed: count_u64(s.failed),
                        failures: s.failures.into_iter().map(cap_error).collect(),
                        unfinished: count_u64(s.remaining.len()),
                        offline: count_u64(s.offline),
                    });
                    if s.remaining.is_empty() { Done::Finished } else { Done::Stopped(Job::Cut(s.remaining)) }
                }
                Err(e) => {
                    self.shared.notices.post(Notice::CutFailed { error: error_text(&e) });
                    Done::Finished
                }
            },
        };
        *conn = Some(catalog);
        Ok(done)
    }

    /// Runs the queued crops, then the cuts, until none is left or the thread quits. A stopped one keeps its rest at the
    /// front of its queue.
    fn run_jobs(&self, conn: &mut Option<Catalog>, waker: &Waker<'_>) {
        loop {
            if waker.quitting() {
                return;
            }
            let next = {
                let mut reg = self.registry();
                match reg.crops.pop_front() {
                    Some((ids, folder)) => Job::Save(ids, folder),
                    None => match reg.cuts.pop_front() {
                        Some(ids) => Job::Cut(ids),
                        None => return,
                    },
                }
            };
            let is_cut = matches!(next, Job::Cut(_));
            // The job's failure, as the text of its notice: none when it finished or was stopped.
            let failure = match panics::catch(AssertUnwindSafe(|| self.job(conn, next))) {
                Ok(Ok(Done::Finished)) => None,
                Ok(Ok(Done::Stopped(rest))) => {
                    let mut reg = self.registry();
                    match rest {
                        Job::Save(ids, folder) => reg.crops.push_front((ids, folder)),
                        Job::Cut(ids) => reg.cuts.push_front(ids),
                    }
                    return;
                }
                Ok(Err(e)) => Some(error_text(&e)),
                Err(panic) => {
                    *conn = None;
                    Some(tidy(panics::message(&*panic), ERROR_CAP))
                }
            };
            if let Some(error) = failure {
                let notice = if is_cut { Notice::CutFailed { error } } else { Notice::CropFailed { error } };
                self.shared.notices.post(notice);
            }
        }
    }
}

/// Gives each folder of `pending` (the requests taken before `roots` were read, section 2) to the lane of its root. A folder
/// under no library root is dropped (it isn't in the library: it was removed); one whose root has no lane yet waits for it.
fn route_scans(reg: &mut Registry, rules: &PathRules, roots: &[Location], pending: VecDeque<Location>) {
    for path in pending {
        let Some(root) = roots.iter().find(|root| rules.location_under(&path, root)) else { continue };
        match reg.lanes.iter().find(|lane| lane.roots.contains(root)) {
            Some(lane) => {
                // The walk under way of this folder is the request: a second one would walk the folder again from its start,
                // so nothing is queued and the round goes on.
                if lane.inner.walking(&path) {
                    continue;
                }
                if !lane.inner.scans().contains(&path) {
                    lane.inner.scans().push_back(path);
                }
                // A new folder for a lane: its round stops at the next file, and the folder is walked next.
                lane.inner.ctl.request_stop();
                lane.service.wake();
            }
            None => {
                if !reg.scans.contains(&path) {
                    reg.scans.push_back(path);
                }
            }
        }
    }
}

/// Ends the retired lanes, in turn: each is waited for up to [`RETIRE_WAIT`], then what it learned of its drive is kept, and
/// its queued and refused scans go back to the coordinator. A lane that doesn't end in time is left to its own end: its walk
/// stops by its lease (`Busy`) if another lane takes its folder meanwhile.
fn finish_retired(weak: &Weak<Lanes>, retiring: Vec<Lane>) {
    let deadline = Instant::now() + RETIRE_WAIT;
    for lane in retiring {
        lane.service.stop_within(deadline.saturating_duration_since(Instant::now()));
        // What the lane learned of its drive is kept for the next lane on it.
        lane.inner.save_profiles();
        let moved = lane.inner.take_scans();
        lane.inner.shared.tally.lane_retired(lane.inner.number);
        tracing::info!(lane = lane.inner.number, "lane retired");
        if let Some(lanes) = weak.upgrade() {
            let mut reg = lanes.registry();
            reg.retiring.retain(|kept| kept.inner.number != lane.inner.number);
            for path in moved {
                if !reg.scans.contains(&path) {
                    reg.scans.push_back(path);
                }
            }
        }
    }
    if let Some(lanes) = weak.upgrade() {
        lanes.wake_coordinator();
    }
}

/// Puts `pending` back at the front of `queue`, in its order, skipping a folder asked for again meanwhile.
fn requeue(queue: &mut VecDeque<Location>, pending: VecDeque<Location>) {
    for path in pending.into_iter().rev() {
        if !queue.contains(&path) {
            queue.push_front(path);
        }
    }
}

/// The coordinator's thread: a round each time it is woken, or when the next probe is due.
fn coordinate(weak: &Weak<Lanes>, waker: &Waker<'_>) {
    let mut catalog: Option<Catalog> = None;
    let mut next: Option<Duration> = None;
    loop {
        if waker.wait(next) == Woke::Quit {
            return;
        }
        let Some(lanes) = weak.upgrade() else { return };
        next = match lanes.route(&mut catalog) {
            Ok(next) => {
                lanes.shared.tally.round(COORDINATOR, RoundEnd::Done);
                next
            }
            Err(e) => {
                lanes.shared.tally.round(COORDINATOR, RoundEnd::Failed(error_text(&e)));
                Some(RETRY_AFTER_FAILURE)
            }
        };
        #[cfg(test)]
        lanes.rounds_done.fetch_add(1, Ordering::SeqCst);
        drop(lanes);
    }
}

/// The Upgrade's thread: runs the version recomputes' batches (`Catalog::run_upgrades`, BOUNDED_MEMORY_PLAN 2.5) while a step is
/// due, and looks again every [`UPGRADE_RECHECK`] otherwise. It takes no lane: a pass whose list waits for a step is skipped
/// for the run (the catalog's `Error::UpgradePending`, D32, read through `skip_while_upgrading`) until the step lands. A run
/// another instance holds, or one that errs, is tried again at the next look. The catalog is opened once and kept, as the
/// other jobs keep theirs.
fn run_upgrades(weak: &Weak<Lanes>, waker: &Waker<'_>) {
    let mut catalog: Option<Catalog> = None;
    // The first look is at once, not after a recheck: the service starts woken (`Service::start`), so the first wait returns at
    // once, and a step the preparation started runs without waiting for a recheck.
    loop {
        if waker.wait(Some(UPGRADE_RECHECK)) == Woke::Quit {
            return;
        }
        let Some(lanes) = weak.upgrade() else { return };
        if catalog.is_none() {
            catalog = Catalog::open(&lanes.shared.catalog_path, PATH_RULES, Role::Upgrade).ok();
        }
        if let Some(open) = &catalog {
            // The passes a due step gated were skipped (not failed): when this run lands the steps, the lanes and the crop
            // thread are woken to run them. A failed check of what is due counts as due (a wake is cheap).
            let due = open.upgrade_due().unwrap_or(true);
            // The Upgrade's phase is shown while a step is due: it ends when the run returns (done, busy, stopped or failed).
            let shown = due.then(|| lanes.upgrade_ctl.begin(PassPhase::Upgrade, 0));
            let run = open.run_upgrades(&|| waker.quitting());
            drop(shown);
            match run {
                Ok(pg_catalog::Progress::Done) if due => {
                    lanes.wake_all(false);
                    lanes.wake_cropper();
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(error = %error, "the catalog's upgrade stopped; it is tried again at the next look");
                }
            }
        }
        drop(lanes);
    }
}

/// How often the start waits again for another instance's lease on the keys (its keys run meanwhile).
const KEYS_RECHECK: Duration = Duration::from_millis(100);

/// The folders' keys, run to their end before any lane or scan starts (BOUNDED_MEMORY_PLAN 2.5, `upgrade.rs`). A scan inserts
/// folders under this build's keys, and a folder whose key is stale can collide with another's on the unique index
/// (`folders_path_key`), which the keys step's placeholders prevent only when it has finished first. Synchronous: the start
/// waits for the keys, and for another instance's lease on them (held a batch at a time, and expired if its holder dies).
/// Nothing when the catalog file is not there yet: then no folder is there to collide with.
fn keys_first(shared: &Shared) -> Result<()> {
    if !shared.catalog_path.exists() {
        return Ok(());
    }
    let catalog = Catalog::open(&shared.catalog_path, PATH_RULES, Role::Upgrade)?;
    loop {
        if catalog.run_keys(&|| false)? == pg_catalog::Progress::Done {
            return Ok(());
        }
        std::thread::sleep(KEYS_RECHECK);
    }
}

/// The crop thread: the queued crops and cuts, each time it is woken.
fn crop(weak: &Weak<Lanes>, waker: &Waker<'_>) {
    let mut catalog: Option<Catalog> = None;
    loop {
        if waker.wait(None) == Woke::Quit {
            return;
        }
        let Some(lanes) = weak.upgrade() else { return };
        lanes.run_jobs(&mut catalog, waker);
        drop(lanes);
    }
}

/// The hide job's thread: woken when a folder is removed, and every [`REMOVAL_RECHECK`] otherwise. It hides the folders of the
/// removals not hidden yet (`hide_markers`), and wakes the delete job as each is hidden. It never waits for a delete pass: a
/// folder removed while another folder's files are being deleted is hidden at once.
fn hide_removals(weak: &Weak<Lanes>, waker: &Waker<'_>) {
    let mut catalog: Option<Catalog> = None;
    // The failure last told: a failure that repeats at each recheck is told once, until it changes or goes.
    let mut told: Option<String> = None;
    // The hidden folders no marker covers (an older build's removals) are given one, once the job has read the markers.
    let mut adopted = false;
    // The first pass is at once, not after a recheck: the service starts woken (`Service::start`), so the first wait returns at
    // once, and a removal a command left (with the app closed) is hidden at start.
    loop {
        if waker.wait(Some(REMOVAL_RECHECK)) == Woke::Quit {
            return;
        }
        let Some(lanes) = weak.upgrade() else { return };
        match lanes.run_hides(&mut catalog, &mut adopted) {
            Ok(()) => told = None,
            Err(error) => {
                if told.as_deref() != Some(error.as_str()) {
                    lanes.shared.notices.post(Notice::FolderNotRemoved { error: error.clone() });
                    told = Some(error);
                }
            }
        }
        #[cfg(test)]
        lanes.shared.hooks.count_hide_pass();
        drop(lanes);
    }
}

/// The delete job's thread: woken when a removal's folder is hidden, and every [`REMOVAL_RECHECK`] otherwise. It deletes the
/// files of the hidden removals (`delete_hidden`): a removal kept for an unfinished write is tried again at the recheck, and
/// one a command left (with the app closed) is finished here. The thumbnail cache's startup sweep runs on it too.
fn delete_removals(weak: &Weak<Lanes>, waker: &Waker<'_>) {
    let mut catalog: Option<Catalog> = None;
    // The failure last told: a failure that repeats at each recheck is told once, until it changes or goes.
    let mut told: Option<String> = None;
    // The thumbnails of the files a command removed (with the app closed) are dropped once, at the first start.
    let mut swept = false;
    // The first pass is at once, not after a recheck: the service starts woken (`Service::start`), so the first wait returns at
    // once, and a hidden removal left by an earlier run is deleted at start.
    loop {
        if waker.wait(Some(REMOVAL_RECHECK)) == Woke::Quit {
            return;
        }
        let Some(lanes) = weak.upgrade() else { return };
        // Until it succeeds, tried again at each recheck (section 10, D12); its failure is the kept `CacheNotSwept`.
        if !swept {
            swept = lanes.startup_sweep(&mut catalog);
        }
        match lanes.run_deletes(&mut catalog) {
            Ok(()) => told = None,
            Err(error) => {
                if told.as_deref() != Some(error.as_str()) {
                    lanes.shared.notices.post(Notice::FolderNotRemoved { error: error.clone() });
                    told = Some(error);
                }
            }
        }
        drop(lanes);
    }
}

impl Lanes {
    /// The removals the hide job has hidden in this run, by park key (`Lanes::hidden`).
    fn hidden_set(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.hidden.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Releases `key`'s parks, and wakes every lane: a lane that waits on the parks is admitted to its round by the wake
    /// (`Control::begin_round`), once the park is gone.
    fn release_parks(&self, key: &str) {
        self.shared.parks.release(key);
        for lane in self.all() {
            lane.inner.ctl.wake();
        }
    }

    /// The hide job's pass, on its connection: the removals not hidden yet are hidden (`hide_markers`). The removals an earlier
    /// run left are unknown until their markers are read, so [`STARTUP_KEY`] holds the lanes until every one is hidden.
    fn run_hides(&self, conn: &mut Option<Catalog>, adopted: &mut bool) -> std::result::Result<(), String> {
        // The try is a round of the removal job's control: a stop the last try was asked (a stop during its hide, which
        // leaves the marker parked) is cleared at this admission, as a lane's is (`Control::begin_round`). Nothing holds
        // or parks the removal job, so the admission does not wait.
        let _try = self.removal_ctl.begin_round(&|| false, &|| false);
        let catalog = match conn.take() {
            Some(c) => c,
            None => {
                Catalog::open(&self.shared.catalog_path, PATH_RULES, Role::Coordinator).map_err(|e| error_text(&e))?
            }
        };
        let result = self.hide_markers(&catalog, adopted);
        if matches!(result, Ok(true)) {
            self.release_parks(STARTUP_KEY);
        }
        *conn = Some(catalog);
        result.map(|_| ())
    }

    /// The removals not hidden in this run, hidden: each under its park (`hide_marker`), its folder's scans stopped first, and
    /// the delete job woken as each one is hidden. A hidden removal is recorded in `hidden` and not hidden again, so its park
    /// is taken and released by its own hide, once per run. `Ok(false)` when a stop came first: the rest waits for the next
    /// try. The hidden folders no marker covers are given one, once (`adopt_hidden_folders`).
    fn hide_markers(&self, catalog: &Catalog, adopted: &mut bool) -> std::result::Result<bool, String> {
        if !*adopted {
            catalog.adopt_hidden_folders().map_err(|e| error_text(&e))?;
            *adopted = true;
        }
        let markers = catalog.removal_markers().map_err(|e| error_text(&e))?;
        let pending: Vec<Location> = {
            let hidden = self.hidden_set();
            markers.into_iter().map(|marker| marker.location).filter(|path| !hidden.contains(&park_key(path))).collect()
        };
        for path in &pending {
            self.stop_scans_under(path);
        }
        for path in &pending {
            if self.removal_ctl.stop_requested() {
                return Ok(false);
            }
            if !self.hide_marker(catalog, path)? {
                return Ok(false);
            }
            self.hidden_set().insert(park_key(path));
            self.wake_deletes();
        }
        Ok(true)
    }

    /// The delete job's pass, on its connection: the removals the hide job has hidden are deleted (`delete_hidden`).
    fn run_deletes(&self, conn: &mut Option<Catalog>) -> std::result::Result<(), String> {
        let catalog = match conn.take() {
            Some(c) => c,
            None => {
                Catalog::open(&self.shared.catalog_path, PATH_RULES, Role::Coordinator).map_err(|e| error_text(&e))?
            }
        };
        let result = self.delete_hidden(&catalog);
        *conn = Some(catalog);
        result
    }

    /// The files of the removals the hide job has hidden, deleted, as one phase of the delete job: its row in the status bar,
    /// its progress (the files of those removals, as they go), and its pause, which waits between batches. A removal not
    /// hidden yet is left alone: its files are the hide job's until its hide is done. No lane is parked for the deletes: the
    /// hidden files are invisible to every pass. The error text when a removal could not be finished.
    fn delete_hidden(&self, catalog: &Catalog) -> std::result::Result<(), String> {
        let markers = catalog.removal_markers().map_err(|e| error_text(&e))?;
        let hidden = self.hidden_set().clone();
        let ready: Vec<Location> =
            markers.into_iter().map(|marker| marker.location).filter(|path| hidden.contains(&park_key(path))).collect();
        if ready.is_empty() {
            return Ok(());
        }
        let total = catalog.removal_files_of(&ready).unwrap_or(0);
        let _phase = self.removal_ctl.begin(PassPhase::Removing, total);
        let mut done = 0u64;
        let finished = removals::drive(catalog, &self.shared.thumbs, &ready, &mut |files| {
            #[cfg(test)]
            self.shared.hooks.at_delete();
            done = done.saturating_add(count_u64(files));
            self.removal_ctl.set_done(done);
            self.removal_ctl.checkpoint()
        });
        self.shared.changes.publish(Change::Scanned);
        // The sweep's outcome is said apart: it is not the removal's failure (section 10, D12).
        let finished = finished.map_err(|e| error_text(&e))?;
        self.swept(&finished.swept);
        Ok(())
    }

    /// The sweep of the cache's orphans at the removal job's start, on its connection (opened if it has none): what a command
    /// removed with the app closed. Whether it succeeded; a failure is said, and the sweep is tried again at the recheck.
    fn startup_sweep(&self, conn: &mut Option<Catalog>) -> bool {
        let catalog = match conn.take() {
            Some(c) => c,
            None => match Catalog::open(&self.shared.catalog_path, PATH_RULES, Role::Coordinator) {
                Ok(c) => c,
                Err(e) => {
                    self.swept(&Err(e.into()));
                    return false;
                }
            },
        };
        let outcome = removals::sweep_orphans(&self.shared.thumbs, &catalog);
        *conn = Some(catalog);
        self.swept(&outcome);
        outcome.is_ok()
    }

    /// A sweep's outcome, told (section 10, D12): a failure is the kept `CacheNotSwept` state, replaced by a repeat; a
    /// sweep that ran clears it.
    fn swept(&self, outcome: &Result<usize>) {
        match outcome {
            Ok(_) => self.shared.notices.resolve(Trigger::Op(Op::Sweep)),
            Err(e) => self.shared.notices.post(Notice::CacheNotSwept { error: error_text(e) }),
        }
    }

    /// One marker's hide (section 1, D1): its lanes are parked on the folder's volumes, its files are hidden in batches,
    /// the grid is told (D4), and then the park is released. A stop, or a failed hide, keeps the park: the folder may be
    /// partly hidden, and no lane may work on it until the hide completes at a later try. `false` when a stop came while
    /// the lanes were being parked.
    fn hide_marker(&self, catalog: &Catalog, path: &Location) -> std::result::Result<bool, String> {
        #[cfg(test)]
        self.shared.hooks.at_hide(path);
        let key = park_key(path);
        let volumes = catalog.removal_volumes(path).map_err(|e| error_text(&e))?;
        self.shared.parks.park(&key, volumes.clone());
        let Some(holds) = self.park_owners(&volumes, &self.removal_ctl) else {
            return Ok(false);
        };
        // A test's failure here is the failure of the hide with the park held (see `TestHooks::on_parked`). The holds drop
        // on the way out, and the park stays: the folder may be partly hidden.
        #[cfg(test)]
        self.shared.hooks.at_parked(path).map_err(|e| format!("the hide failed (a test's failure): {e}"))?;
        let hidden = catalog.hide_pages(path);
        self.shared.changes.publish(Change::Scanned);
        drop(holds);
        hidden.map_err(|e| error_text(&e))?;
        self.release_parks(&key);
        Ok(true)
    }
}

/// The key a removal parks under: its folder's location as the rules display it.
fn park_key(path: &Location) -> String {
    PATH_RULES.display_location(path)
}

/// The key of the parks the removals an earlier run left have, when their markers can't be read: released when those
/// removals are all hidden.
const STARTUP_KEY: &str = "startup removals";

/// Parks the volumes of the removals an earlier run left, before any lane starts (section 1, D5): no lane works on a folder
/// whose files are not hidden yet. A marker whose volumes can't be read parks every lane, under [`STARTUP_KEY`], until the
/// removals are hidden. No catalog yet means no removal.
fn park_earlier_removals(shared: &Shared) {
    let Ok(catalog) = Catalog::open(&shared.catalog_path, PATH_RULES, Role::Coordinator) else { return };
    match catalog.removal_markers() {
        Ok(markers) => {
            for marker in markers {
                let volumes = catalog
                    .removal_volumes(&marker.location)
                    .unwrap_or(Volumes { volumes: BTreeSet::new(), all: true });
                shared.parks.park(&park_key(&marker.location), volumes);
            }
        }
        Err(_) => shared.parks.park(STARTUP_KEY, Volumes { volumes: BTreeSet::new(), all: true }),
    }
}

/// Each lane's number and label, the two things the rows show that no progress event carries.
fn lane_names(lanes: &[Lane]) -> Vec<(usize, String)> {
    lanes.iter().map(|lane| (lane.inner.number, lane.inner.label())).collect()
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::Path;

    use pg_jobs::events::Bus;
    use pg_jobs_testkit::{Quiet, RecordingSink};
    use pg_model::features::Features;
    use pg_model::name::Name;
    use pg_model::size::ThumbHeight;
    use pg_platform::drive::{Drive, DriveKey, Kind};
    use pg_platform::mounts::{Mount, MountPoint, MountTable, Mounts, MountsWriter};
    use pg_thumbcache::ThumbCache;

    use super::*;
    use crate::runner::{Runner, RunnerConfig};
    use crate::shared::{FeatureCell, HeightCell};

    fn volumes(of: &[u64]) -> BTreeSet<u64> {
        of.iter().copied().collect()
    }

    /// The lanes that read the files on a volume are the ones whose volumes include it: a turned file or a crop wakes or
    /// parks only those (L5), and every other lane keeps its round.
    #[test]
    fn a_volume_belongs_to_the_lanes_that_read_it() {
        let sets = [VolumeSet::Only(vec![1, 3]), VolumeSet::Only(vec![7]), VolumeSet::All];
        assert_eq!(
            lanes_with(&sets, &volumes(&[7])),
            vec![1, 2],
            "the lane of 7, and the lane that reads every volume"
        );
        assert_eq!(lanes_with(&sets, &volumes(&[3])), vec![0, 2]);
        assert_eq!(lanes_with(&sets, &volumes(&[9])), vec![2], "only the lane that reads every volume reads 9");
    }

    #[test]
    fn no_volume_is_no_lane() {
        let sets = [VolumeSet::Only(vec![1]), VolumeSet::Only(vec![2])];
        assert!(lanes_with(&sets, &volumes(&[])).is_empty(), "the caller decides what an unknown volume wakes");
        assert!(lanes_with(&[], &volumes(&[1])).is_empty());
    }

    /// A table with volume 1 mounted at each of `letters`, under the Windows rules whatever the host (so the tests run on
    /// every platform), with the GUID path `guid`.
    fn table(letters: &[&str], guid: &str) -> MountTable {
        let rules = PathRules::Windows;
        let points =
            letters.iter().map(|letter| MountPoint::whole(rules.parse(letter).expect("a drive path"))).collect();
        MountTable::new(rules, vec![Mount { volume: 1, label: String::new(), guid_path: guid.to_string(), points }])
    }

    /// The root the tests probe: a folder on volume 1.
    fn photos() -> Location {
        Location::new(1, vec![Name::from("photos")])
    }

    /// A probe whose answer `place` was given against `table`.
    fn answered(table: &MountTable, place: Place) -> Probe {
        Probe { answer: Some(Probed { place, stamp: table.fingerprint(&photos()) }), ..Probe::default() }
    }

    #[test]
    fn a_root_is_asked_for_only_when_its_answer_no_longer_holds() {
        let now = Instant::now();
        let root = photos();
        let before = table(&["E:"], "g1");
        let probe = answered(&before, Place::Unplugged);
        assert!(!probe.wanted(&before.fingerprint(&root), now, false), "the same table: the answer holds");
        assert!(
            !probe.wanted(&table(&["E:", "F:"], "g1").fingerprint(&root), now, false),
            "a letter that sorts after the root's own changes nothing it opens through"
        );
        assert!(
            !probe.wanted(&table(&["D:", "E:"], "g1").fingerprint(&root), now, false),
            "a letter that sorts before the root's own changes nothing either"
        );
        assert!(probe.wanted(&table(&["E:"], "g2").fingerprint(&root), now, false), "the volume's GUID changed");
        assert!(probe.wanted(&table(&["F:"], "g1").fingerprint(&root), now, false), "the root's own letter is gone");
        assert!(
            !probe.wanted(&before.fingerprint(&root), now + Duration::from_secs(3600), false),
            "an answer that holds is not asked again by time"
        );
        assert!(probe.wanted(&before.fingerprint(&root), now, true), "a folder newly asked for is probed");
        assert!(Probe::default().wanted(&before.fingerprint(&root), now, false), "a root with no answer is probed");
    }

    #[test]
    fn repeated_rounds_do_not_probe_a_held_answer_again() {
        // A queued scan on an offline root, over many rounds of the same table: none of them asks for a probe, so the cost is
        // the probes the answer's life and its retry allow, not one per round.
        let now = Instant::now();
        let offline = MountTable::empty(PathRules::Windows);
        let probe = answered(&offline, Place::Unplugged);
        let asked = (0..100).filter(|_| probe.wanted(&offline.fingerprint(&photos()), now, false)).count();
        assert_eq!(asked, 0, "a good answer that holds is not asked again");
    }

    /// No timer probes a healthy root: a good answer that holds has no time to wake for, and an idle probe has no next time
    /// at all (the coordinator's `next` is the minimum of these, and an idle coordinator with no retry waits for an event).
    #[test]
    fn no_timed_re_probe_of_a_healthy_root_remains() {
        let now = Instant::now();
        let before = table(&["E:"], "g1");
        let probe = answered(&before, Place::Unplugged);
        let much_later = now + Duration::from_secs(24 * 3600);
        assert_eq!(probe.due(now), None, "a good answer has no time to wake for");
        assert_eq!(probe.due(much_later), None, "not a day later either");
        assert!(
            !probe.wanted(&before.fingerprint(&photos()), much_later, false),
            "and the answer is not asked again by time"
        );
        assert_eq!(Probe::default().due(now), None, "a root with nothing to probe has no time either");
    }

    #[test]
    fn a_running_probe_past_its_retry_is_no_wait_of_zero() {
        let now = Instant::now();
        let before = table(&["E:"], "g1");
        let probe = Probe { running: Some(now), retry_at: Some(now - Duration::from_secs(1)), ..Probe::default() };
        assert!(!probe.wanted(&before.fingerprint(&photos()), now, false), "a probe that runs is not asked again");
        assert_eq!(probe.due(now), Some(now + PROBE_DEADLINE), "the wait is the probe's deadline, not the past retry");
        let hung = Probe {
            running: Some(now - PROBE_DEADLINE),
            retry_at: Some(now - Duration::from_secs(1)),
            ..Probe::default()
        };
        assert_eq!(
            hung.due(now),
            None,
            "a deadline past is not a time to wake for: the probe's end wakes the coordinator"
        );
    }

    #[test]
    fn a_broken_answer_backs_off_and_a_good_one_resets_the_count() {
        let now = Instant::now();
        let root = photos();
        let mounted = table(&["E:"], "g1");
        let mut probe = Probe { running: Some(now), ..Probe::default() };
        let broken = Probed { place: Place::Unknown, stamp: mounted.fingerprint(&root) };
        probe.answered(broken, true, now, now);
        assert_eq!(probe.attempts, 1);
        assert_eq!(probe.retry_at, Some(now + Duration::from_secs(5)), "the first broken answer waits the base");
        assert_eq!(probe.due(now), Some(now + Duration::from_secs(5)), "and the coordinator wakes for the retry");
        assert!(!probe.wanted(&mounted.fingerprint(&root), now, false), "not before the retry is due");
        assert!(probe.wanted(&mounted.fingerprint(&root), now + Duration::from_secs(5), false), "due: asked again");

        probe.running = Some(now);
        probe.answered(Probed { place: Place::Unknown, stamp: mounted.fingerprint(&root) }, true, now, now);
        assert_eq!(probe.retry_at, Some(now + Duration::from_secs(10)), "each broken answer in a row doubles the wait");

        probe.running = Some(now);
        probe.answered(
            Probed { place: Place::Unplugged, stamp: MountTable::empty(PathRules::Windows).fingerprint(&root) },
            false,
            now,
            now,
        );
        assert_eq!(probe.attempts, 0, "a good answer resets the count");
        assert_eq!(probe.retry_at, None, "and there is no retry for it");
    }

    #[test]
    fn an_answer_clears_a_stale_mark_only_when_its_probe_began_after_the_mark() {
        let now = Instant::now();
        let mark = now + Duration::from_secs(1);
        let mounted = table(&["E:"], "g1");
        let fp = mounted.fingerprint(&photos());
        let mut probe = Probe { running: Some(now), stale: Some(mark), ..Probe::default() };
        probe.answered(Probed { place: Place::Unplugged, stamp: fp.clone() }, false, now, now + Duration::from_secs(2));
        assert_eq!(probe.stale, Some(mark), "a probe that began before the change may have read the table before it");
        probe.running = Some(mark + Duration::from_millis(1));
        probe.answered(
            Probed { place: Place::Unplugged, stamp: fp.clone() },
            false,
            mark + Duration::from_millis(1),
            now + Duration::from_secs(3),
        );
        assert_eq!(probe.stale, None, "a probe that began after the mark answers for it");
        assert!(!probe.wanted(&fp, now + Duration::from_secs(3), false), "and nothing asks again");
    }

    /// A round marks a root stale and asks its probe at one instant, against one table: the probe the round began with the mark
    /// answers for it, so its answer clears the mark (the flap test counts this: no second probe for one change).
    #[test]
    fn a_probe_begun_in_the_round_of_its_mark_clears_it() {
        let now = Instant::now();
        let mounted = table(&["E:"], "g1");
        let fp = mounted.fingerprint(&photos());
        let mut probe = Probe { running: Some(now), stale: Some(now), ..Probe::default() };
        probe.answered(Probed { place: Place::Unplugged, stamp: fp.clone() }, false, now, now);
        assert_eq!(probe.stale, None, "the probe began with the mark: it answers for it");
        assert!(!probe.wanted(&fp, now, false), "and nothing asks again");
    }

    #[test]
    fn a_change_of_another_volume_or_of_an_online_root_keeps_a_full_read() {
        let mounted = table(&["E:"], "g1");
        let stamp = mounted.fingerprint(&photos());
        let added = table(&["E:", "F:"], "g1").fingerprint(&photos());
        let other_volume = Location::new(2, vec![Name::from("other")]);
        assert!(guards_full_read(Some(1), &VolumeSet::Only(vec![1])), "the read's volume is still in the lane's set");
        assert!(!guards_full_read(Some(2), &VolumeSet::Only(vec![1])), "a read of a volume that left is not kept");
        assert!(!guards_full_read(None, &VolumeSet::Only(vec![1])), "no read, nothing kept");
        assert!(
            change_keeps_full_read(Some(1), &other_volume, &stamp, &added),
            "another volume's change is not the read's"
        );
        assert!(
            change_keeps_full_read(Some(1), &photos(), &stamp, &added),
            "a letter added on its volume, same GUID, is kept"
        );
        assert!(
            !change_keeps_full_read(Some(1), &photos(), &stamp, &table(&["E:"], "g2").fingerprint(&photos())),
            "its GUID changed: stopped"
        );
        assert!(
            !change_keeps_full_read(
                Some(1),
                &photos(),
                &stamp,
                &MountTable::empty(PathRules::Windows).fingerprint(&photos())
            ),
            "its volume went offline: stopped"
        );
        assert!(
            !change_keeps_full_read(None, &photos(), &stamp, &added),
            "no read: the change stops the lane as before"
        );
    }

    #[test]
    fn a_refused_folder_is_held_while_its_root_still_holds_the_refusal() {
        let offline = MountTable::empty(PathRules::Windows).fingerprint(&photos());
        let mut refused = Some(offline.clone());
        assert!(refusal_holds(&mut refused, &offline), "still offline: the folder waits in the queue");
        assert!(refused.is_some(), "and the refusal stays while it holds");
        let back = table(&["E:"], "g1").fingerprint(&photos());
        assert!(!refusal_holds(&mut refused, &back), "the volume came back: the folder is routed again");
        assert_eq!(refused, None, "and the refusal is cleared with it");
        assert!(!refusal_holds(&mut None, &offline), "no refusal, nothing holds");
    }

    // The coordinator run for real: a runner over two library folders `a` and `b`, their drives faked, their mounts the
    // table the test makes (volume 1, mounted at the run folder), which a test replaces through the writer (a flap, a volume
    // going away). The counters (`probes_asked`, `rounds_done`) are the coordinator's own, so the tests count what it did, not
    // what it was told.

    /// How long a test waits for the coordinator to do what it should.
    const WAIT: Duration = Duration::from_secs(30);
    /// How long the coordinator must be quiet, with no probe running, before a test takes it as settled.
    const QUIET: Duration = Duration::from_millis(250);

    /// The fake drives: each folder's drive, by the folder's name, which a test can move; and a folder whose next answer is slow
    /// (it answers after the delay, healthily or not) once.
    struct Fake {
        drives: Mutex<Vec<(&'static str, DriveKey)>>,
        slow: Mutex<Option<(&'static str, Duration, bool)>>,
    }

    impl Fake {
        fn new(drives: &[(&'static str, u64)]) -> Fake {
            let drives =
                drives.iter().map(|(folder, disk)| (*folder, DriveKey::Disks(BTreeSet::from([*disk])))).collect();
            Fake { drives: Mutex::new(drives), slow: Mutex::new(None) }
        }

        /// Puts `folder` on drive `disk` from now on.
        fn move_to(&self, folder: &str, disk: u64) {
            for (name, key) in self.drives.lock().unwrap_or_else(PoisonError::into_inner).iter_mut() {
                if *name == folder {
                    *key = DriveKey::Disks(BTreeSet::from([disk]));
                }
            }
        }

        /// The next ask of `folder`'s drive waits `delay`, then answers healthily (`answers`) or fails.
        fn slow_once(&self, folder: &'static str, delay: Duration, answers: bool) {
            *self.slow.lock().unwrap_or_else(PoisonError::into_inner) = Some((folder, delay, answers));
        }
    }

    impl Drives for Fake {
        fn of(&self, path: &Path) -> io::Result<Drive> {
            let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_string();
            let slow = {
                let mut slow = self.slow.lock().unwrap_or_else(PoisonError::into_inner);
                if slow.as_ref().is_some_and(|(folder, _, _)| *folder == name) { slow.take() } else { None }
            };
            if let Some((_, delay, answers)) = slow {
                std::thread::sleep(delay);
                if !answers {
                    return Err(io::Error::other("the drive did not answer"));
                }
            }
            let drives = self.drives.lock().unwrap_or_else(PoisonError::into_inner);
            let (_, key) = drives
                .iter()
                .find(|(folder, _)| *folder == name)
                .ok_or_else(|| io::Error::other("no drive is known for this path"))?;
            Ok(Drive { key: key.clone(), kind: Kind::Rotational, label: format!("{key:?}"), identity: None })
        }
    }

    /// A test's job: its runner, the fake drives, the mounts' writer and the table to put back, and the roots.
    struct Job {
        runner: Runner,
        drives: Arc<Fake>,
        writer: MountsWriter,
        base: MountTable,
        a: Location,
        b: Location,
        _quiet: Quiet<pg_thumbcache::Event>,
    }

    impl Job {
        /// A job over the folders `a` and `b` of a run folder `prefix`, their drives as `drives` says (folder, disk).
        fn new(prefix: &str, drives: &[(&'static str, u64)]) -> Job {
            let dir = pg_testkit::run_folder("scratch_library", prefix).expect("a run folder");
            std::fs::create_dir_all(dir.join("a")).expect("folder a");
            std::fs::create_dir_all(dir.join("b")).expect("folder b");
            let catalog_path = dir.join("catalog.sqlite");
            let catalog = Catalog::prepare(&catalog_path, crate::versions(), PATH_RULES).expect("a catalog");
            // The folders are on a volume this test makes (number 1, mounted at the run folder), not on the host's: the host's
            // mounts need not list the run folder (a Linux container's /tmp is on none they list).
            let at = pg_platform::names::normalize_path(&dir).expect("the run folder as a path");
            let table = MountTable::new(
                PATH_RULES,
                vec![Mount {
                    volume: 1,
                    label: String::new(),
                    guid_path: String::new(),
                    points: vec![MountPoint::whole(at)],
                }],
            );
            let a = Location::new(1, vec![Name::from("a")]);
            let b = Location::new(1, vec![Name::from("b")]);
            // Only the folders the test gives a drive are roots: a root with no drive is a root that fails closed.
            for (folder, location) in [("a", &a), ("b", &b)] {
                if drives.iter().any(|(name, _)| *name == folder) {
                    assert!(catalog.add_root(location).expect("a root"));
                }
            }
            let id =
                Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).expect("a catalog").catalog_id().expect("an id");
            let (events, quiet) = Quiet::bus();
            let cache =
                ThumbCache::open(&dir.join("thumbs.sqlite"), &id, None, pg_model::versions::THUMBS_VERSION, events)
                    .expect("a thumbnail cache");
            let heights = HeightCell::default();
            heights.set(ThumbHeight::new(64).expect("a height"));
            let (mounts, writer) = Mounts::with_writer(table.clone());
            let base = table;
            let fake = Arc::new(Fake::new(drives));
            let drives: Arc<dyn Drives + Send + Sync> = fake.clone();
            let runner = Runner::start_with_drives(
                catalog_path,
                Arc::new(cache),
                heights,
                FeatureCell::new(Features::ALL),
                Arc::new(Bus::new(64)),
                RecordingSink::new(),
                (drives, mounts),
                RunnerConfig::default(),
            )
            .expect("a runner");
            Job { runner, drives: fake, writer, base, a, b, _quiet: quiet }
        }

        fn lanes(&self) -> Arc<Lanes> {
            self.runner.lanes.clone()
        }

        /// The volume of the folders, offline: the table the system's volume is not in.
        fn away(&self) {
            self.writer.set(MountTable::empty(PATH_RULES));
        }

        /// The job's table again.
        fn back(&self) {
            self.writer.set(self.base.clone());
        }

        fn stop(self) {
            assert!(self.runner.stop(WAIT), "the job stops");
        }
    }

    fn probes_asked(lanes: &Lanes) -> usize {
        lanes.probes_asked.load(Ordering::SeqCst)
    }

    fn rounds_done(lanes: &Lanes) -> usize {
        lanes.rounds_done.load(Ordering::SeqCst)
    }

    /// Whether a probe runs now.
    fn probing(lanes: &Lanes) -> bool {
        lanes.registry().probes.values().any(|probe| probe.running.is_some())
    }

    /// Waits until the coordinator has no round left to run: no probe runs, and its rounds have not moved for `QUIET`.
    fn settle(lanes: &Lanes) {
        let mut seen = rounds_done(lanes);
        let mut quiet_since = Instant::now();
        pg_testkit::wait_until(
            WAIT,
            || "the coordinator to settle",
            || {
                let rounds = rounds_done(lanes);
                if rounds != seen || probing(lanes) {
                    seen = rounds;
                    quiet_since = Instant::now();
                }
                std::thread::sleep(Duration::from_millis(10));
                quiet_since.elapsed() >= QUIET
            },
        );
    }

    /// One wake of the coordinator (`wake`), and the rounds it runs until it is quiet again.
    fn round(lanes: &Lanes, wake: impl FnOnce(&Lanes)) {
        wake(lanes);
        settle(lanes);
    }

    /// The probe of `folder`'s root is the one a test reads.
    fn probe_of<'a>(reg: &'a Registry, root: &Location) -> &'a Probe {
        reg.probes.get(&PATH_RULES.display_location(root)).expect("the root was probed")
    }

    #[test]
    fn a_held_answer_is_not_probed_across_repeated_rounds() {
        let job = Job::new("coord-held", &[("a", 1)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        assert_eq!(lanes.all().len(), 1, "the root has its lane");
        let (probes, rounds) = (probes_asked(&lanes), rounds_done(&lanes));
        for _ in 0..10 {
            round(&lanes, |lanes| lanes.mounts_changed());
        }
        assert_eq!(probes_asked(&lanes), probes, "a held answer (its stamp still matches) is not probed again");
        assert!(rounds_done(&lanes) >= rounds + 10, "each wake ran a round, and none probed");
        job.stop();
    }

    #[test]
    fn a_newly_requested_folder_asks_for_one_probe_of_its_root() {
        let job = Job::new("coord-fresh", &[("a", 1)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        let probes = probes_asked(&lanes);
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        assert_eq!(probes_asked(&lanes), probes + 1, "a folder asked for anew asks for one probe of its root");
        job.stop();
    }

    #[test]
    fn a_re_pushed_scan_asks_for_no_probe_and_is_routed_when_its_root_returns() {
        let job = Job::new("coord-repush", &[("a", 1)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        job.away();
        round(&lanes, |lanes| lanes.mounts_changed());
        assert!(lanes.all().is_empty(), "the root's volume is away: no lane");
        let probes = probes_asked(&lanes);
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        assert_eq!(probes_asked(&lanes), probes + 1, "the request asks once");
        assert!(!lanes.unrouted(true), "the scan waits for its root");
        for _ in 0..10 {
            round(&lanes, |lanes| lanes.mounts_changed());
        }
        assert_eq!(probes_asked(&lanes), probes + 1, "a scan merely re-pushed each round asks for no probe");
        job.back();
        round(&lanes, |lanes| lanes.mounts_changed());
        assert_eq!(lanes.all().len(), 1, "the root is back: its lane");
        assert!(lanes.unrouted(true), "the waiting scan went to the lane when its root came back");
        job.stop();
    }

    #[test]
    fn a_shrunk_lanes_scans_are_routed_in_the_same_round() {
        let job = Job::new("coord-shrink", &[("a", 1), ("b", 1)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone(), job.b.clone()]));
        assert_eq!(lanes.all().len(), 1, "two folders on one drive: one lane");
        // The lane holds its round while the test queues b's walk in it, so only another lane could walk b.
        let holds = lanes
            .park_owners(&Volumes { volumes: BTreeSet::new(), all: true }, &Control::new())
            .expect("the lane parks");
        let walked = Arc::new(Mutex::new(Vec::new()));
        let seen = walked.clone();
        lanes.shared.hooks.on_pop(move |path| seen.lock().unwrap_or_else(PoisonError::into_inner).push(path.clone()));
        let shared_lane = lanes.all().remove(0);
        shared_lane.inner.scans().push_back(job.b.clone());
        // b is on another drive now, and its answer is asked again (as a hook's mark asks it): the lane shrinks to a alone.
        job.drives.move_to("b", 2);
        {
            let mut reg = lanes.registry();
            reg.probes.get_mut(&PATH_RULES.display_location(&job.b)).expect("b was probed").stale =
                Some(Instant::now());
        }
        round(&lanes, |lanes| lanes.mounts_changed());
        assert_eq!(lanes.all().len(), 2, "b's drive is another: its own lane");
        let kept = lanes.all().into_iter().find(|lane| lane.roots.contains(&job.a)).expect("a's lane");
        assert!(!kept.inner.scans().contains(&job.b), "the shrunk lane gave b's walk up");
        pg_testkit::wait_until(
            WAIT,
            || "b's walk to start on its own lane",
            || walked.lock().unwrap_or_else(PoisonError::into_inner).contains(&job.b),
        );
        drop(holds);
        job.stop();
    }

    #[test]
    fn a_flap_is_decided_by_the_stamp_and_does_not_spin() {
        let job = Job::new("coord-flap", &[("a", 1)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        let probes = probes_asked(&lanes);
        // Away, and the coordinator sees it: the lane goes, and the root is asked once.
        job.away();
        round(&lanes, |lanes| lanes.mounts_changed());
        assert!(lanes.all().is_empty(), "away: no lane");
        assert_eq!(probes_asked(&lanes), probes + 1, "the change is asked once");
        // Back, and seen: the root is asked once more and its lane is made again.
        job.back();
        round(&lanes, |lanes| lanes.mounts_changed());
        assert_eq!(lanes.all().len(), 1, "back: its lane");
        assert_eq!(probes_asked(&lanes), probes + 2, "back: asked once more");
        // Away and back between two rounds: the coordinator sees the same table, so the answer holds and nothing is asked.
        let probes = probes_asked(&lanes);
        let number = lanes.all()[0].inner.number;
        job.away();
        job.back();
        round(&lanes, |lanes| lanes.mounts_changed());
        assert_eq!(probes_asked(&lanes), probes, "a flap the coordinator never sees asks nothing");
        assert_eq!(
            lanes.all().iter().map(|lane| lane.inner.number).collect::<Vec<_>>(),
            vec![number],
            "and keeps its lane"
        );
        for _ in 0..5 {
            round(&lanes, |lanes| lanes.mounts_changed());
        }
        assert_eq!(probes_asked(&lanes), probes, "and does not spin afterwards");
        job.stop();
    }

    #[test]
    fn a_failed_walk_asks_its_mounted_roots_again_without_retiring_the_lane() {
        let job = Job::new("coord-failed", &[("a", 1)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        let (probes, number) = (probes_asked(&lanes), lanes.all()[0].inner.number);
        // The lane's hook, as the walk's failure reaches it (`passes`).
        round(&lanes, |lanes| lanes.all()[0].inner.hand(Handed::Failed { path: job.a.clone() }));
        assert_eq!(probes_asked(&lanes), probes + 1, "the failed walk's root is asked again");
        assert_eq!(
            lanes.all().iter().map(|lane| lane.inner.number).collect::<Vec<_>>(),
            vec![number],
            "the lane stays"
        );
        assert!(
            lanes.registry().probes.values().all(|probe| probe.stale.is_none()),
            "and the mark is cleared by the answer"
        );
        job.stop();
    }

    #[test]
    fn a_scan_held_by_a_hung_probe_is_routed_at_its_deadline_and_backed_off() {
        let job = Job::new("coord-hung", &[("a", 1)]);
        let lanes = job.lanes();
        // The probe takes longer than its deadline, then fails: a broken answer.
        job.drives.slow_once("a", PROBE_DEADLINE + Duration::from_secs(1), false);
        let asked = Instant::now();
        lanes.request_scans(vec![job.a.clone()]);
        pg_testkit::wait_until(WAIT, || "the probe to start", || probing(&lanes));
        std::thread::sleep(Duration::from_millis(500));
        assert!(lanes.all().is_empty(), "before the deadline the scan waits for its probe, with no lane");
        assert!(!lanes.unrouted(true), "and is held");
        pg_testkit::wait_until(WAIT, || "the scan to be routed at the deadline", || !lanes.all().is_empty());
        assert!(asked.elapsed() >= PROBE_DEADLINE - Duration::from_millis(500), "routed at the deadline, not before");
        pg_testkit::wait_until(WAIT, || "the probe's answer", || !probing(&lanes));
        {
            let reg = lanes.registry();
            let probe = probe_of(&reg, &job.a);
            assert_eq!(probe.attempts, 1, "the broken answer counts");
            assert!(probe.retry_at.is_some(), "and backs off");
        }
        pg_testkit::wait_until(WAIT, || "the scan walked", || lanes.unrouted(true));
        // The backed-off retry asks again, and the drive answers now.
        pg_testkit::wait_until(
            WAIT,
            || "the retry's answer",
            || lanes.registry().probes.values().all(|p| p.attempts == 0 && p.running.is_none()),
        );
        settle(&lanes);
        assert_eq!(lanes.all().len(), 1, "the root keeps its lane");
        job.stop();
    }

    #[test]
    fn a_probe_past_its_deadline_does_not_collapse_a_lane_that_reads_non_resumably() {
        let job = Job::new("coord-full-read", &[("a", 1), ("b", 2)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone(), job.b.clone()]));
        let all = lanes.all();
        assert_eq!(all.len(), 2, "two drives: two lanes");
        // The first lane's root hangs; the second lane reads its volume non-resumably.
        let (hanging, reading) = (all[0].clone(), all[1].clone());
        reading.inner.set_full_read(Some(reading.roots[0].volume()));
        let folder: &'static str = if hanging.roots[0] == job.a { "a" } else { "b" };
        job.drives.slow_once(folder, PROBE_DEADLINE + Duration::from_secs(1), true);
        let asked = Instant::now();
        lanes.request_scans(vec![hanging.roots[0].clone()]);
        pg_testkit::wait_until(
            WAIT,
            || "the deadline to pass",
            || asked.elapsed() > PROBE_DEADLINE + Duration::from_millis(500),
        );
        assert_eq!(lanes.all().len(), 2, "past the deadline nothing collapsed");
        assert!(!reading.inner.ctl.stop_requested(), "and the reading lane was not stopped");
        settle(&lanes);
        assert_eq!(lanes.all().len(), 2, "the probe's healthy answer keeps both lanes");
        assert!(lanes.all().iter().any(|lane| lane.inner.number == reading.inner.number), "the reading lane stays");
        assert!(!reading.inner.ctl.stop_requested(), "and is never stopped");
        reading.inner.set_full_read(None);
        job.stop();
    }

    #[test]
    fn a_retired_lane_in_a_non_resumable_read_is_not_stopped() {
        let job = Job::new("coord-retire", &[("a", 1)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        let lane = lanes.all().remove(0);
        lane.inner.set_full_read(Some(lane.roots[0].volume()));
        lanes.retire(vec![lane.clone()]);
        assert!(!lane.inner.ctl.stop_requested(), "a read is not restarted by its retirement");
        lane.inner.set_full_read(None);
        job.stop();
    }
}
