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
pub(crate) const PROBE_DEADLINE: Duration = Duration::from_secs(5);
/// How long a retired lane gets to end its round.
pub(crate) const RETIRE_WAIT: Duration = Duration::from_secs(10);
/// How long the coordinator waits before it routes again after a round that failed.
pub(crate) const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(15);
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
///
/// A probe that runs past its deadline is overdue (D-3): its root is unknown from then on, and the probe counts as a broken
/// answer, so it is asked again after the backoff, on a new thread, while the overdue one is left to end on its own (a dead
/// drive's call can't be cancelled). Each retry is a `drive.probe` record, so a drive that never answers is retried and
/// logged with a growing wait, not left collapsing the lanes for good with nothing said. The overdue probes still out are
/// counted (`hung`): a late answer of the overdue probe is taken when it is a good one, so a slow drive that does answer
/// splits the lanes again at once, without waiting for the retry.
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
    /// The broken answers in a row (unknown, or unplugged on a mounted volume, or a probe past its deadline). A good answer
    /// resets it.
    attempts: u32,
    /// When the last probe that ran past its deadline began, while no answer has come since: the root is unknown until one
    /// does. A good late answer of that probe, or any answer of a later one, clears it.
    overdue: Option<Instant>,
    /// The probes of this root past their deadline whose threads have not returned yet: each is a thread blocked in the
    /// drive's call. Bounded by the retries' backoff (one a minute at most once it is capped).
    hung: u32,
    /// The fingerprint of the root when a scan under it was refused because its volume was offline (`Handed::Refused`): the scan
    /// is held while the root still holds it (`refusal_holds`), so it is not walked again at CPU speed while the volume is away.
    refused: Option<Fingerprint>,
}

/// How a probe's answer was taken (`Probe::answered`), for its record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Taken {
    /// The answer of the probe that runs now.
    Current,
    /// The late answer of the overdue probe: taken when it is a good one (`kept`), else the root stays unknown.
    Late { kept: bool },
    /// The answer of an older probe, which a later one has replaced: dropped.
    Superseded,
}

impl Taken {
    /// The answer's kind in the log.
    fn name(self) -> &'static str {
        match self {
            Taken::Current => "current",
            Taken::Late { kept: true } => "late_kept",
            Taken::Late { kept: false } => "late_dropped",
            Taken::Superseded => "superseded",
        }
    }
}

impl Probe {
    /// The root's place now: its answer, or unknown once a probe has run past its deadline (and until an answer comes).
    /// `None` before any answer.
    fn place(&self, now: Instant) -> Option<Place> {
        if self.overdue.is_some()
            || self.running.is_some_and(|since| now.saturating_duration_since(since) >= PROBE_DEADLINE)
        {
            return Some(Place::Unknown);
        }
        self.answer.as_ref().map(|answer| answer.place.clone())
    }

    /// Takes a probe that has run past its deadline at `now` as a broken answer: the root is unknown (`overdue`), the
    /// probe is counted as hung until its thread returns, and the next probe is due after the backoff of the broken answers
    /// in a row. Returns how long the overdue probe has run, the first time it is seen past its deadline; `None` when no
    /// probe is overdue.
    fn overdue_at(&mut self, now: Instant) -> Option<Duration> {
        let since = self.running?;
        let age = now.saturating_duration_since(since);
        if age < PROBE_DEADLINE {
            return None;
        }
        self.running = None;
        self.overdue = Some(since);
        self.hung = self.hung.saturating_add(1);
        self.attempts = self.attempts.saturating_add(1);
        self.retry_at = Some(now + Backoff::default().delay(self.attempts));
        Some(age)
    }

    /// Whether a probe is due now, and none runs: there is no answer yet, the answer is stale, or it was given against a table
    /// the root's fingerprint no longer holds (`cur`), or a scan was asked for the root newly (`fresh`), or a broken answer's
    /// retry is due. A good answer that holds is not asked again by time: there is no timer that probes a healthy root.
    ///
    /// While a broken answer's retry is ahead (`retry_at`), only a table the root's fingerprint no longer holds asks
    /// early (the drive was plugged in again, or another volume took the letter): no answer yet, a stale mark and a fresh
    /// scan wait for the retry. A probe past its deadline is such a broken answer (D-3), and leaves no answer when it was
    /// the root's first: asked again at once, a hung drive would take a new blocked thread at every deadline.
    fn wanted(&self, cur: &Fingerprint, now: Instant, fresh: bool) -> bool {
        let moved = self.answer.as_ref().is_some_and(|answer| !answer.stamp.still(cur));
        if self.running.is_some() {
            return false;
        }
        if self.retry_at.is_some_and(|at| at > now) {
            return moved;
        }
        fresh || self.stale.is_some() || self.retry_at.is_some() || self.answer.is_none() || moved
    }

    /// Keeps the answer of a probe that ended at `now`: a broken one backs off by `Backoff` of the broken answers in a row, and
    /// a good one resets them. An answer clears a stale mark only when its probe began no earlier than the mark (`started`): a
    /// probe that began before the change may have read the table before it. A round marks and asks against the same table and
    /// instant, so a probe the round itself began after marking it clears the mark (`>=`).
    ///
    /// A probe is told apart by when it began (`started`): the answer of the probe that runs now is taken as above; the late
    /// answer of the overdue probe (`overdue_at`) is taken only when it is a good one (the drive did answer: the root is
    /// known again, at once), and a broken one changes nothing, since its overdue already counted as that broken answer; an
    /// answer older than either is dropped. A probe's thread that returns after its deadline is no longer hung.
    fn answered(&mut self, answer: Probed, broken: bool, started: Instant, now: Instant) -> Taken {
        let taken = if self.running == Some(started) {
            Taken::Current
        } else if self.overdue == Some(started) {
            Taken::Late { kept: !broken }
        } else {
            Taken::Superseded
        };
        if taken != Taken::Current {
            self.hung = self.hung.saturating_sub(1);
        }
        match taken {
            Taken::Current => {
                self.running = None;
                self.overdue = None;
                self.attempts = if broken { self.attempts.saturating_add(1) } else { 0 };
                self.retry_at = broken.then(|| now + Backoff::default().delay(self.attempts));
            }
            Taken::Late { kept: true } => {
                self.overdue = None;
                self.attempts = 0;
                // A retry that runs now answers too, and is taken as the current answer then.
                if self.running.is_none() {
                    self.retry_at = None;
                }
            }
            Taken::Late { kept: false } | Taken::Superseded => return taken,
        }
        if self.stale.is_some_and(|mark| started >= mark) {
            self.stale = None;
        }
        self.answer = Some(answer);
        taken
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

/// The shape of a lane plan, as `coord.plan` compares two: each lane's roots (by their display keys) and its volume set, in
/// the lanes' order, and whether a root was unknown (which collapses the plan into one lane).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct PlanShape {
    lanes: Vec<(Vec<String>, String)>,
    unknown: bool,
}

/// Why the plan changed from `before` to `after`, or `None` when it did not (`coord.plan`'s `reason`):
///
/// - `unknown_root`: a root's place became unknown (a probe past its deadline, an unknown drive), so the lanes collapsed;
/// - `root_known`: no root is unknown any more, so the lanes split by drive again;
/// - `roots_joined`, `roots_left`, `roots_changed`: roots came into the lanes (a probe answered, a folder was added), went
///   (unplugged, removed), or both;
/// - `drives_changed`: the same roots, grouped otherwise (a root's drive changed);
/// - `volumes_changed`: the same lanes, with other volume sets.
fn plan_change(before: &PlanShape, after: &PlanShape) -> Option<&'static str> {
    if before == after {
        return None;
    }
    if after.unknown && !before.unknown {
        return Some("unknown_root");
    }
    if before.unknown && !after.unknown {
        return Some("root_known");
    }
    let roots = |shape: &PlanShape| -> BTreeSet<String> { shape.lanes.iter().flat_map(|(r, _)| r.clone()).collect() };
    let (was, now) = (roots(before), roots(after));
    if was != now {
        return Some(if now.is_superset(&was) {
            "roots_joined"
        } else if was.is_superset(&now) {
            "roots_left"
        } else {
            "roots_changed"
        });
    }
    let groups = |shape: &PlanShape| -> Vec<Vec<String>> { shape.lanes.iter().map(|(r, _)| r.clone()).collect() };
    if groups(before) != groups(after) {
        return Some("drives_changed");
    }
    Some("volumes_changed")
}

/// What a coordinator round did, for its span (`coord.route`).
#[derive(Default)]
struct Routed {
    probes_started: u64,
    overdue: u64,
    unknown: u64,
    unplugged: u64,
    scans_routed: u64,
    scans_held: u64,
}

/// Milliseconds of `d`, saturated, for the records.
fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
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
    /// The plan the last round left, compared with the next round's (`coord.plan` on a change).
    plan: PlanShape,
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
                    tracing::info!(
                        lane = lane.inner.number,
                        root = %key,
                        kept_full_read = keep,
                        shown = cur.shown_now(),
                        "coord.stamp_stop: a root's fingerprint changed under its lane"
                    );
                    reg.stamps.insert(key.clone(), cur);
                    if !keep {
                        lane.inner.ctl.request_stop();
                        lane.service.wake_by("stamp");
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
pub(crate) const REMOVAL_RECHECK: Duration = Duration::from_secs(30);

/// How often the Upgrade is looked at without a wake: a step that is due runs at the first look, and one that a run ended
/// early (another instance's lease, an error) is tried again at the next.
pub(crate) const UPGRADE_RECHECK: Duration = Duration::from_secs(30);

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

/// A probe the round begins (`Lanes::spawn_probe`): the root and its key, when the round began it, the broken answers in a
/// row before it, and the overdue probes of the root still out.
struct Asked {
    root: Location,
    key: String,
    started: Instant,
    attempts: u32,
    hung: u32,
}

impl Lanes {
    /// Starts the coordinator and the crop thread. No lane yet: the coordinator makes them when it has the roots' places.
    /// The folders' keys are current before any of it starts (`keys_first`).
    pub(crate) fn start(
        shared: Arc<Shared>,
        root: Arc<Control>,
        drives: Arc<dyn Drives + Send + Sync>,
    ) -> Result<Arc<Lanes>> {
        // Each step of the start is a child of `library.start` (`Runner::start_built`), so the 11 s a start can take is
        // split by them: the keys, the parks of the earlier removals, the services.
        {
            let _keys = pg_span::pg_span!(tracing::Level::INFO, "library.start.keys").entered();
            keys_first(&shared)?;
        }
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
        {
            let _parks = pg_span::pg_span!(tracing::Level::INFO, "library.start.parks").entered();
            park_earlier_removals(&lanes.shared);
        }
        let _services = pg_span::pg_span!(tracing::Level::INFO, "library.start.services").entered();
        // The crops and cuts waiting for the crop thread, read on each snapshot (the registry's lock, held for a count).
        let weak = Arc::downgrade(&lanes);
        pg_span::gauge("crop.queue", move || {
            weak.upgrade().map_or(0, |lanes| {
                let reg = lanes.registry();
                count_u64(reg.crops.len().saturating_add(reg.cuts.len()))
            })
        });
        // The folders asked for that no lane has yet (their root has none, or a refusal holds them).
        let weak = Arc::downgrade(&lanes);
        pg_span::gauge("coord.scans_unrouted", move || {
            weak.upgrade().map_or(0, |lanes| count_u64(lanes.registry().scans.len()))
        });
        let weak = Arc::downgrade(&lanes);
        let span = pg_span::resident!("service.lane_coord");
        let coordinator = Service::start("lane-coord", span, move |waker| coordinate(&weak, waker))
            .map_err(|e| Error::step("can't start the lane coordinator", e))?;
        let _ = lanes.coordinator.set(Arc::new(coordinator));
        let weak = Arc::downgrade(&lanes);
        let cropper = Service::start("crop-job", pg_span::resident!("service.crop"), move |waker| crop(&weak, waker))
            .map_err(|e| Error::step("start the crop job", e))?;
        let _ = lanes.cropper.set(Arc::new(cropper));
        let weak = Arc::downgrade(&lanes);
        let span = pg_span::resident!("service.hide");
        let hide = Service::start("hide-job", span, move |waker| hide_removals(&weak, waker))
            .map_err(|e| Error::step("start the hide job", e))?;
        let _ = lanes.hide.set(Arc::new(hide));
        let weak = Arc::downgrade(&lanes);
        let span = pg_span::resident!("service.delete");
        let deletes = Service::start("del-job", span, move |waker| delete_removals(&weak, waker))
            .map_err(|e| Error::step("start the delete job", e))?;
        let _ = lanes.deletes.set(Arc::new(deletes));
        let weak = Arc::downgrade(&lanes);
        let span = pg_span::resident!("service.upgrade");
        let upgrader = Service::start("upgrade-job", span, move |waker| run_upgrades(&weak, waker))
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

    /// Wakes the coordinator for a round; `by` names the cause (`coord.route`'s `trigger`).
    fn wake_coordinator(&self, by: &'static str) {
        if let Some(service) = self.coordinator.get() {
            service.wake_by(by);
        }
    }

    fn wake_cropper(&self, by: &'static str) {
        if let Some(service) = self.cropper.get() {
            service.wake_by(by);
        }
    }

    /// A removal was begun (`Catalog::begin_removal`): the hide job hides its folder now, and not at its next recheck.
    pub(crate) fn wake_removals(&self) {
        if let Some(service) = self.hide.get() {
            service.wake_by("removal_begun");
        }
    }

    /// A removal's folder was hidden: the delete job deletes the files of the hidden removals now.
    fn wake_deletes(&self) {
        if let Some(service) = self.deletes.get() {
            service.wake_by("hidden");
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
            tracing::debug!(source = "scan", queued = reg.scans.len(), "coord.request: folders to walk");
        }
        self.wake_coordinator("scan");
    }

    /// The mount table was replaced: the coordinator reads the roots' answers again, and compares each lane's stamps with the
    /// table it now has. Only the wake: the comparison is the coordinator's, under its lock.
    pub(crate) fn mounts_changed(&self) {
        tracing::debug!(source = "mounts_changed", "coord.request: the mount table was replaced");
        self.wake_coordinator("mounts_changed");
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
                    lane.service.wake_by("folder_removed");
                }
            }
        }
        self.wake_coordinator("folder_removed");
    }

    pub(crate) fn request_crop(&self, ids: Vec<FileId>, folder: PathBuf) {
        tracing::debug!(source = "crop", files = ids.len(), "crop.request");
        self.registry().crops.push_back((ids, folder));
        self.wake_cropper("crop");
    }

    pub(crate) fn request_cut(&self, ids: Vec<FileId>) {
        tracing::debug!(source = "cut", files = ids.len(), "crop.request");
        self.registry().cuts.push_back(ids);
        self.wake_cropper("cut");
    }

    /// The catalog has new work outside a scan (a file was turned): every lane starts a round, and one that is running
    /// stops its round at its next file to do it. `stop` says whether the running rounds stop; `by` names the cause, for
    /// the lanes' `lane.wait` and the coordinator's `coord.route`.
    pub(crate) fn wake_all(&self, stop: bool, by: &'static str) {
        tracing::debug!(source = by, stop, "coord.request: every lane is woken");
        for lane in self.all() {
            if stop {
                lane.inner.ctl.request_stop();
            }
            lane.service.wake_by(by);
        }
        self.wake_coordinator(by);
    }

    /// Files were turned (their analysis is stale): the lanes of their volumes stop their rounds and start again, and the
    /// other lanes keep theirs. A file the catalog doesn't know has no volume, so every lane is woken for it.
    pub(crate) fn wake_files(&self, ids: Vec<FileId>) {
        if ids.is_empty() {
            return;
        }
        tracing::debug!(source = "turned", files = ids.len(), "coord.request: files were turned");
        self.registry().turned.extend(ids);
        self.wake_coordinator("turned");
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
    ///
    /// The round is a `coord.route` span (it owns its transactions' tallies), with what woke it (`trigger`) and what it did:
    /// the roots, the probes it started, the roots unknown and unplugged, the lanes before and after, the scans routed and
    /// held, the turned files, and when it must look again. A probe found past its deadline is a `coord.probe_overdue` warn,
    /// and a plan that changed is a `coord.plan` record with its reason.
    fn route(self: &Arc<Self>, catalog: &mut Option<Catalog>, trigger: &'static str) -> Result<Option<Duration>> {
        let span = pg_span::pg_span!(
            tracing::Level::INFO,
            "coord.route",
            trigger,
            roots = tracing::field::Empty,
            probes_started = tracing::field::Empty,
            overdue = tracing::field::Empty,
            unknown = tracing::field::Empty,
            unplugged = tracing::field::Empty,
            lanes_before = tracing::field::Empty,
            lanes_after = tracing::field::Empty,
            scans_routed = tracing::field::Empty,
            scans_held = tracing::field::Empty,
            turned = tracing::field::Empty,
            next_due_ms = tracing::field::Empty,
            tally_scope = true
        );
        let _route = span.enter();
        let conn = match catalog.take() {
            Some(c) => c,
            None => Catalog::open_for(&self.shared.catalog_path, PATH_RULES, Role::Coordinator, "coordinator.route")?,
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
        span.record("roots", count_u64(roots.len()));
        let now = Instant::now();
        // The table this round reads, once: every answer's stamp is this table's fingerprint of its root, and the stamps are
        // compared with it below, so the lanes and the answers agree on what the drives were.
        let table = self.shared.mounts.table();
        let turned = std::mem::take(&mut self.registry().turned);
        span.record("turned", count_u64(turned.len()));
        if !turned.is_empty() {
            self.wake_turned(&conn, &turned);
        }
        let mut routed = Routed::default();
        let (retiring, next) = {
            let mut guard = self.registry();
            let reg: &mut Registry = &mut guard;
            span.record("lanes_before", count_u64(reg.lanes.len()));
            // The probes are keyed by each root as it is displayed (a location is not ordered, so it is not a key itself).
            let keys: Vec<String> = roots.iter().map(|root| rules.display_location(root)).collect();
            reg.probes.retain(|key, _| keys.contains(key));
            reg.fresh.retain(|path| roots.iter().any(|root| rules.location_under(path, root)));
            // A probe past its deadline is a broken answer from now on (D-3): its root is unknown, and it is asked again on a
            // new thread after the backoff. Said once per overdue probe, here, where the deadline is seen.
            for (key, probe) in &mut reg.probes {
                let hung = probe.hung;
                if let Some(age) = probe.overdue_at(now) {
                    routed.overdue += 1;
                    tracing::warn!(
                        root = %key,
                        ran_ms = ms(age),
                        deadline_ms = ms(PROBE_DEADLINE),
                        attempts = probe.attempts,
                        hung = hung.saturating_add(1),
                        retry_in_ms = probe.retry_at.map(|at| ms(at.saturating_duration_since(now))),
                        "coord.probe_overdue: the drive's probe ran past its deadline; the root is unknown until it answers"
                    );
                }
            }
            for (root, key) in roots.iter().zip(&keys) {
                let fresh = reg.fresh.iter().any(|path| rules.location_under(path, root));
                let cur = table.fingerprint(root);
                let probe = reg.probes.entry(key.clone()).or_default();
                if probe.wanted(&cur, now, fresh) {
                    probe.running = Some(now);
                    probe.retry_at = None;
                    let (attempts, hung) = (probe.attempts, probe.hung);
                    reg.fresh.retain(|path| !rules.location_under(path, root));
                    routed.probes_started += 1;
                    let asked = Asked { root: root.clone(), key: key.clone(), started: now, attempts, hung };
                    if self.spawn_probe(asked, rules, table.clone()).is_err() {
                        // No thread to ask with: the root is unknown, and broken, until a probe can run (one lane, the fail-closed
                        // answer), and it is asked again after a backoff.
                        tracing::warn!(root = %key, "drive.probe: no thread to probe the root's drive on");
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
            routed.unknown =
                count_u64(places.iter().filter(|(_, place)| matches!(place, Some(Place::Unknown))).count());
            routed.unplugged =
                count_u64(places.iter().filter(|(_, place)| matches!(place, Some(Place::Unplugged))).count());
            let groups = lanes::plan(&places);
            let before = lane_names(&reg.lanes);
            let (retiring, moved) = match self.assign_lanes(reg, &groups, &volumes) {
                Ok(assigned) => assigned,
                Err(e) => {
                    requeue(&mut reg.scans, pending);
                    return Err(e);
                }
            };
            self.note_plan(reg, &rules, &places, routed.unknown > 0);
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
            routed.scans_held = count_u64(held.len());
            requeue(&mut reg.scans, held);
            let (to_lanes, waiting) = route_scans(reg, &rules, &roots, ready);
            routed.scans_routed = to_lanes;
            routed.scans_held = routed.scans_held.saturating_add(waiting);
            span.record("lanes_after", count_u64(reg.lanes.len()));
            let next = reg.probes.values().filter_map(|probe| probe.due(now)).min();
            (retiring, next.map(|due| due.saturating_duration_since(Instant::now())))
        };
        span.record("probes_started", routed.probes_started);
        span.record("overdue", routed.overdue);
        span.record("unknown", routed.unknown);
        span.record("unplugged", routed.unplugged);
        span.record("scans_routed", routed.scans_routed);
        span.record("scans_held", routed.scans_held);
        if let Some(next) = next {
            span.record("next_due_ms", ms(next));
        }
        self.retire(retiring);
        *catalog = Some(conn);
        Ok(next)
    }

    /// Files were turned since the last round (`coord.turned`): the lanes of their volumes are stopped and woken. A file with
    /// no volume (not in the catalog, or the lookup failed) wakes every lane: the safe answer, since no lane can be shown to be
    /// unaffected. Each file is looked up on its own, so one such file among known ones still wakes them all.
    fn wake_turned(&self, conn: &Catalog, turned: &[FileId]) {
        let span = pg_span::pg_span!(
            tracing::Level::INFO,
            "coord.turned",
            files = count_u64(turned.len()),
            volumes = tracing::field::Empty,
            unknown = tracing::field::Empty,
            lanes_woken = tracing::field::Empty
        );
        let _turned = span.enter();
        let mut volumes = BTreeSet::new();
        let mut unknown = false;
        for id in turned {
            match conn.volumes_of(std::slice::from_ref(id)) {
                Ok(found) if !found.is_empty() => volumes.extend(found),
                _ => unknown = true,
            }
            pg_span::tick();
        }
        let reg = self.registry();
        let sets: Vec<VolumeSet> = reg.lanes.iter().map(|lane| lane.inner.volume_set()).collect();
        let wake = if unknown { (0..sets.len()).collect() } else { lanes_with(&sets, &volumes) };
        for (index, lane) in reg.lanes.iter().enumerate() {
            if wake.contains(&index) {
                lane.inner.ctl.request_stop();
                lane.service.wake_by("turned");
            }
        }
        span.record("volumes", count_u64(volumes.len()));
        span.record("unknown", unknown);
        span.record("lanes_woken", count_u64(wake.len()));
    }

    /// Compares the plan this round made with the last one, and says a change (`coord.plan`, info): the reason
    /// (`plan_change`), each lane's number, roots, volume set and drive, and each root's place. Under the registry lock: it
    /// only formats and emits.
    fn note_plan(&self, reg: &mut Registry, rules: &PathRules, places: &[(Location, Option<Place>)], unknown: bool) {
        let shape = PlanShape {
            lanes: reg
                .lanes
                .iter()
                .map(|lane| {
                    let roots = lane.roots.iter().map(|root| rules.display_location(root)).collect();
                    (roots, format!("{:?}", lane.inner.volume_set()))
                })
                .collect(),
            unknown,
        };
        let Some(reason) = plan_change(&reg.plan, &shape) else { return };
        let lanes: Vec<String> = reg
            .lanes
            .iter()
            .zip(&shape.lanes)
            .map(|(lane, (roots, set))| {
                let place_of =
                    |root: &Location| places.iter().find(|(path, _)| path == root).and_then(|(_, place)| place.clone());
                let drive = crate::lanes::lane_drive(&lane.roots, place_of)
                    .map_or_else(|| "unknown".to_string(), |drive| format!("{} {:?}", drive.label, drive.kind));
                format!("lane {}: {} on {set} ({drive})", lane.inner.number, roots.join(", "))
            })
            .collect();
        let roots: Vec<String> = places
            .iter()
            .map(|(root, place)| {
                format!("{}={}", rules.display_location(root), crate::lanes::place_name(place.as_ref()))
            })
            .collect();
        tracing::info!(
            reason,
            lanes_before = reg.plan.lanes.len(),
            lanes_after = shape.lanes.len(),
            plan = ?lanes,
            roots = ?roots,
            "coord.plan"
        );
        reg.plan = shape;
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
                tracing::info!(
                    lane = lane.inner.number,
                    before = ?lane.inner.volume_set(),
                    after = ?set,
                    "coord.volumes: the lane's volumes changed; its round stops"
                );
                lane.inner.ctl.request_stop();
                lane.service.wake_by("volumes");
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
        // Named by the lanes it ends (`lane-retire-3`, `lane-retire-3-4`), so two retirements at once are told apart.
        let numbers: Vec<String> = retiring.iter().map(|lane| lane.inner.number.to_string()).collect();
        let spawned = std::thread::Builder::new().name(format!("lane-retire-{}", numbers.join("-"))).spawn(move || {
            // Registered with the watchdog at once: its waits are marked, so a lane that does not end shows here.
            pg_span::tick();
            finish_retired(&weak, ending);
        });
        // No thread to end them on: they are ended here, which waits as the coordinator's own round would.
        if spawned.is_err() {
            finish_retired(&Arc::downgrade(self), retiring);
        }
    }

    /// The lanes' news (`Handed`): recorded under the registry lock, and the coordinator woken. A refused folder is held on its
    /// root's probe, with the fingerprint the walk's table gave the root, and queued; a folder under no root of a lane is dropped
    /// (the lane's root is gone, so is the folder's).
    fn handed(&self, handed: Handed) {
        match &handed {
            Handed::Refused { path, .. } => {
                tracing::info!(kind = "refused", folder = %PATH_RULES.display_location(path), "coord.handed");
            }
            Handed::Failed { path } => {
                tracing::info!(kind = "failed", folder = %PATH_RULES.display_location(path), "coord.handed");
            }
            Handed::IndexesBuilt => tracing::info!(kind = "indexes_built", "coord.handed"),
        }
        match handed {
            // The passes skipped while the indexes were set aside run now, on every lane.
            Handed::IndexesBuilt => self.wake_all(false, "indexes built"),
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
                self.wake_coordinator("refused");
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
                self.wake_coordinator("walk_failed");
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
        // The lane's thread runs its rounds in a span of its own, not in the coordinator's routing span it is started in.
        let span = pg_span::resident!("service.lane", lane = number);
        let service = Service::start(&format!("lane-{number}-round"), span, move |waker| job.run(waker))
            .map_err(|e| Error::step("start a background job lane", e))?;
        tracing::info!(lane = number, "lane created");
        Ok(Lane { inner, service: Arc::new(service), roots: Vec::new() })
    }

    /// Asks a root's drive on a thread of its own, against `table` (the table this round read, so the answer's stamp is the
    /// table the probe used). The answer is kept on the root's probe, and wakes the coordinator. A broken answer (unknown, or
    /// unplugged on a volume that is mounted) backs off by `Backoff` from the broken answers in a row. `asked.started` is when
    /// the round began the probe, which decides whether a stale mark is cleared by its answer, and tells its answer from a
    /// later probe's.
    ///
    /// The thread is registered with the watchdog and runs in a `drive.probe` span of its own (a root span: it outlives the
    /// round that began it): the root, the attempt (the broken answers before it), the overdue probes of the root still out,
    /// and at its end the place, whether it was broken, how it was taken (`Taken`), and the retry it set. Its children
    /// (`probe_place`) say which call a slow probe is in. An answer after the deadline is a `coord.probe_late` record.
    fn spawn_probe(self: &Arc<Self>, asked: Asked, rules: PathRules, table: Arc<MountTable>) -> std::io::Result<()> {
        let weak = Arc::downgrade(self);
        let drives = self.drives.clone();
        #[cfg(test)]
        self.probes_asked.fetch_add(1, Ordering::SeqCst);
        std::thread::Builder::new().name("drive-probe".into()).spawn(move || {
            pg_span::tick();
            let Asked { root, key, started, attempts, hung } = asked;
            pg_span::note(&format!("drive probe of {key}"));
            let span = pg_span::pg_span!(
                tracing::Level::INFO,
                "drive.probe",
                root = %key,
                attempts,
                hung,
                place = tracing::field::Empty,
                broken = tracing::field::Empty,
                taken = tracing::field::Empty,
                retry_in_ms = tracing::field::Empty
            );
            let _probe = span.enter();
            let place = probe_place(rules, &root, &table, drives.as_ref());
            let stamp = table.fingerprint(&root);
            // Unplugged on a volume that is mounted is a folder gone or renamed: that is retried, not seen by an event.
            let broken = match &place {
                Place::Unknown => true,
                Place::Unplugged => table.full(&root).is_some(),
                Place::Mounted { .. } => false,
            };
            span.record("place", crate::lanes::place_name(Some(&place)));
            span.record("broken", broken);
            let Some(lanes) = weak.upgrade() else { return };
            let now = Instant::now();
            let (taken, retry_in) = {
                let mut reg = lanes.registry();
                match reg.probes.get_mut(&key) {
                    Some(probe) => {
                        let taken = probe.answered(Probed { place, stamp }, broken, started, now);
                        (Some(taken), probe.retry_at.map(|at| at.saturating_duration_since(now)))
                    }
                    None => (None, None),
                }
            };
            span.record("taken", taken.map_or("root_gone", Taken::name));
            if let Some(retry_in) = retry_in {
                span.record("retry_in_ms", ms(retry_in));
            }
            let ran = now.saturating_duration_since(started);
            if ran >= PROBE_DEADLINE {
                tracing::info!(
                    root = %key,
                    ms = ms(ran),
                    broken,
                    taken = taken.map_or("root_gone", Taken::name),
                    "coord.probe_late: a probe past its deadline answered"
                );
            }
            lanes.wake_coordinator("probe");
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
    ///
    /// The wait is a `lane.park` span: the lanes held, the volumes, how long it waited for their rounds to end, and whether
    /// it was stopped. The thread is parked meanwhile (`Control::wait_idle`), not idle: it waits on the lanes by design.
    pub(crate) fn park_owners(&self, parked: &Volumes, stop: &Control) -> Option<Vec<Hold>> {
        let owners = self.lanes_on(parked);
        let span = pg_span::pg_span!(
            tracing::Level::INFO,
            "lane.park",
            lanes = ?owners.iter().map(|lane| lane.inner.number).collect::<Vec<_>>(),
            volumes = ?parked.volumes,
            all = parked.all,
            waited_ms = tracing::field::Empty,
            stopped = tracing::field::Empty
        );
        let _park = span.enter();
        let began = Instant::now();
        let holds: Vec<Hold> = owners
            .iter()
            .map(|lane| {
                let hold = lane.inner.ctl.hold();
                lane.inner.ctl.request_stop();
                lane.service.wake_by("park");
                hold
            })
            .collect();
        let mut parked_all = true;
        for lane in &owners {
            if !lane.inner.ctl.wait_idle(stop) {
                parked_all = false;
                break;
            }
        }
        // `wait_idle` looks at the stop only while it waits: a stop asked while the lanes were parked is seen here too, when
        // they were already idle and it did not wait (the removal then leaves its park, as a stop during the wait does).
        let stopped = !parked_all || stop.stop_requested();
        span.record("waited_ms", ms(began.elapsed()));
        span.record("stopped", stopped);
        if stopped {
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
            lane.service.wake_by("removal_park");
        }
    }

    /// One crop or cut: its files' volumes are parked, and it runs on a connection of the crop thread's.
    ///
    /// The job is a `crop.job` span (it owns its transactions' tallies): its kind, its files, and how it ended (`outcome`:
    /// `finished`, `stopped`, `failed`). Its connection, the volumes' lookup and the park are a `crop.park` span inside it.
    fn job(&self, conn: &mut Option<Catalog>, job: Job) -> Result<Done> {
        let (kind, files) = match &job {
            Job::Save(ids, _) => ("save", ids.len()),
            Job::Cut(ids) => ("cut", ids.len()),
        };
        let span = pg_span::pg_span!(
            tracing::Level::INFO,
            "crop.job",
            kind,
            files = count_u64(files),
            outcome = tracing::field::Empty,
            tally_scope = true
        );
        let _job = span.enter();
        let done = self.job_in(conn, job);
        span.record(
            "outcome",
            match &done {
                Ok(Done::Finished) => "finished",
                Ok(Done::Stopped(_)) => "stopped",
                Err(_) => "failed",
            },
        );
        done
    }

    /// [`Lanes::job`]'s work, inside its span.
    fn job_in(&self, conn: &mut Option<Catalog>, job: Job) -> Result<Done> {
        let park = pg_span::pg_span!(tracing::Level::INFO, "crop.park", volumes = tracing::field::Empty).entered();
        let catalog = match conn.take() {
            Some(c) => c,
            None => Catalog::open_for(&self.shared.catalog_path, PATH_RULES, Role::Crop, "crop.job")?,
        };
        let ids = match &job {
            Job::Save(ids, _) | Job::Cut(ids) => ids,
        };
        let volumes = catalog.volumes_of(ids)?;
        park.record("volumes", tracing::field::debug(&volumes));
        let Some(_holds) = self.park(&volumes) else {
            *conn = Some(catalog);
            return Ok(Done::Stopped(job));
        };
        drop(park);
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
            Job::Cut(ids) => {
                match Catalog::open_for(&self.shared.catalog_path, PATH_RULES, Role::Crop, "crop.cut_check")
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
                        pg_crop::cut(&catalog, &mounts, &ids, true, &opts, &self.crop_ctl, &present)
                            .map_err(Error::from)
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
                }
            }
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
/// Returns the folders given to a lane, and the ones that wait (for `coord.route`).
fn route_scans(reg: &mut Registry, rules: &PathRules, roots: &[Location], pending: VecDeque<Location>) -> (u64, u64) {
    let (mut routed, mut waiting) = (0u64, 0u64);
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
                routed += 1;
                // A new folder for a lane: its round stops at the next file, and the folder is walked next.
                lane.inner.ctl.request_stop();
                lane.service.wake_by("route");
            }
            None => {
                waiting += 1;
                if !reg.scans.contains(&path) {
                    reg.scans.push_back(path);
                }
            }
        }
    }
    (routed, waiting)
}

/// Ends the retired lanes, in turn: each is waited for up to [`RETIRE_WAIT`], then what it learned of its drive is kept, and
/// its queued and refused scans go back to the coordinator. A lane that doesn't end in time is left to its own end: its walk
/// stops by its lease (`Busy`) if another lane takes its folder meanwhile.
///
/// Each lane's end is a `lane.retire` span: how long it was waited for, and whether its thread stopped; a lane still running
/// when the wait is spent is a `warn`. The wait is parked (it waits on the lane by design), so it is not taken for a stall.
fn finish_retired(weak: &Weak<Lanes>, retiring: Vec<Lane>) {
    let deadline = Instant::now() + RETIRE_WAIT;
    for lane in retiring {
        let span = pg_span::pg_span!(
            tracing::Level::INFO,
            "lane.retire",
            lane = lane.inner.number,
            waited_ms = tracing::field::Empty,
            stopped = tracing::field::Empty,
            moved = tracing::field::Empty
        );
        let _retire = span.enter();
        let began = Instant::now();
        let stopped = {
            let _parked = pg_span::parked_for("lane_retire");
            lane.service.stop_within(deadline.saturating_duration_since(Instant::now()))
        };
        span.record("waited_ms", ms(began.elapsed()));
        span.record("stopped", stopped);
        if !stopped {
            tracing::warn!(
                lane = lane.inner.number,
                waited_ms = ms(began.elapsed()),
                "lane.retire: the retired lane is still running; it is left to end on its own"
            );
        }
        // What the lane learned of its drive is kept for the next lane on it.
        lane.inner.save_profiles();
        let moved = lane.inner.take_scans();
        span.record("moved", count_u64(moved.len()));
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
        lanes.wake_coordinator("retired");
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

/// The coordinator's thread: a round each time it is woken, or when the next probe is due. The wait is marked with its reason
/// (`due`: a probe's deadline or retry is ahead; `retry`: after a failed round; `wake`: only a wake ends it), and the round
/// names what ended it (`coord.route`'s `trigger`: the waker's tag, or the reason when its time came). A failed round is a
/// `warn` with its class, besides the tally's notice.
fn coordinate(weak: &Weak<Lanes>, waker: &Waker<'_>) {
    let mut catalog: Option<Catalog> = None;
    let mut next: Option<Duration> = None;
    let mut failed = false;
    loop {
        let reason = match (next, failed) {
            (Some(_), true) => "retry",
            (Some(_), false) => "due",
            (None, _) => "wake",
        };
        let began = Instant::now();
        let woke = waker.wait_for(next, reason);
        if woke == Woke::Quit {
            return;
        }
        let trigger = match woke {
            Woke::Work => waker.woken_by().unwrap_or(pg_jobs::service::UNSPECIFIED),
            Woke::Idle | Woke::Quit => reason,
        };
        // The wait before each route is a debug record (`coord.wait`): what it waited for, what ended it, and how long.
        tracing::debug!(
            reason,
            trigger,
            wakes = waker.wakes(),
            due_ms = next.map(ms),
            waited_ms = ms(began.elapsed()),
            "coord.wait"
        );
        let Some(lanes) = weak.upgrade() else { return };
        next = match lanes.route(&mut catalog, trigger) {
            Ok(next) => {
                failed = false;
                lanes.shared.tally.round(COORDINATOR, RoundEnd::Done);
                next
            }
            Err(e) => {
                failed = true;
                tracing::warn!(
                    class = e.class(),
                    error = %error_text(&e),
                    retry_in_ms = ms(RETRY_AFTER_FAILURE),
                    "coord.route: the coordinator's round failed"
                );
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
    // The open's failure last told: one that repeats at each look is told once, until it changes or the open succeeds.
    let mut told: Option<String> = None;
    // The first look is at once, not after a recheck: the service starts woken (`Service::start`), so the first wait returns at
    // once, and a step the preparation started runs without waiting for a recheck.
    loop {
        if waker.wait_for(Some(UPGRADE_RECHECK), "recheck") == Woke::Quit {
            return;
        }
        let Some(lanes) = weak.upgrade() else { return };
        // Each look is a span of its own (debug: one every 30 s), which owns its transactions' tallies.
        let look = pg_span::pg_span!(
            tracing::Level::DEBUG,
            "upgrade.look",
            due = tracing::field::Empty,
            outcome = tracing::field::Empty,
            tally_scope = true
        );
        let _look = look.enter();
        if catalog.is_none() {
            match Catalog::open_for(&lanes.shared.catalog_path, PATH_RULES, Role::Upgrade, "upgrade.look") {
                Ok(open) => {
                    told = None;
                    catalog = Some(open);
                }
                Err(error) => {
                    let text = error_text(&error);
                    if told.as_deref() != Some(text.as_str()) {
                        tracing::warn!(
                            error = %text,
                            recheck_ms = ms(UPGRADE_RECHECK),
                            "upgrade.look: the catalog could not be opened for the upgrade; it is tried again at the next look"
                        );
                        told = Some(text);
                    }
                    look.record("outcome", "open_failed");
                }
            }
        }
        if let Some(open) = &catalog {
            // The passes a due step gated were skipped (not failed): when this run lands the steps, the lanes and the crop
            // thread are woken to run them. A failed check of what is due counts as due (a wake is cheap).
            let due = open.upgrade_due().unwrap_or(true);
            look.record("due", due);
            // The Upgrade's phase is shown while a step is due: it ends when the run returns (done, busy, stopped or failed).
            let shown = due.then(|| lanes.upgrade_ctl.begin(PassPhase::Upgrade, 0));
            let run = open.run_upgrades(&|| waker.quitting());
            drop(shown);
            look.record(
                "outcome",
                match &run {
                    Ok(pg_catalog::Progress::Done) => "done",
                    Ok(pg_catalog::Progress::Busy) => "busy",
                    Ok(pg_catalog::Progress::Stopped) => "stopped",
                    Ok(_) => "batch",
                    Err(_) => "failed",
                },
            );
            match run {
                Ok(pg_catalog::Progress::Done) if due => {
                    lanes.wake_all(false, "upgraded");
                    lanes.wake_cropper("upgraded");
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

/// How often a start that waits for another instance's keys says so (`upgrade.keys_wait`).
const KEYS_WAIT_SAID: Duration = Duration::from_secs(30);

/// How long a start waits for another instance's lease on the keys before it gives up (D-4).
const KEYS_GIVE_UP: Duration = Duration::from_secs(10 * 60);

/// What a start that waits for another instance's keys does next, after it has waited `waited` and last said so at
/// `said` (the wait's start, at first).
#[derive(Debug, PartialEq, Eq)]
enum KeysWait {
    /// Wait on, and say nothing.
    Wait,
    /// Wait on, and say how long it has waited (`upgrade.keys_wait`, every [`KEYS_WAIT_SAID`]).
    Say,
    /// Give up: the wait passed [`KEYS_GIVE_UP`].
    GiveUp,
}

/// The step of a keys wait that has waited `waited`, and last said so `since_said` ago (D-4's bound, pure for its test).
fn keys_wait(waited: Duration, since_said: Duration) -> KeysWait {
    if waited >= KEYS_GIVE_UP {
        KeysWait::GiveUp
    } else if since_said >= KEYS_WAIT_SAID {
        KeysWait::Say
    } else {
        KeysWait::Wait
    }
}

/// Another instance held the folders' keys past [`KEYS_GIVE_UP`] (D-4): the library is not started now.
#[derive(Debug, thiserror::Error)]
#[error(
    "another instance has held the catalog's folder keys for {minutes} minutes; the library starts once they are done"
)]
struct KeysHeld {
    minutes: u64,
}

/// The folders' keys, run to their end before any lane or scan starts (BOUNDED_MEMORY_PLAN 2.5, `upgrade.rs`). A scan inserts
/// folders under this build's keys, and a folder whose key is stale can collide with another's on the unique index
/// (`folders_path_key`), which the keys step's placeholders prevent only when it has finished first. Synchronous: the start
/// waits for the keys, and for another instance's lease on them (held a batch at a time, and expired if its holder dies).
/// Nothing when the catalog file is not there yet: then no folder is there to collide with.
///
/// The wait is bounded (D-4). The keys must be done before any lane starts, so the start does not go on without them; it
/// waits for another instance's lease with the thread marked parked (`keys_lease`, so the watchdog does not take it for a
/// stall), says how long it has waited every [`KEYS_WAIT_SAID`] (`upgrade.keys_wait`, info), and after [`KEYS_GIVE_UP`]
/// gives up with a `warn` and an error: the library's start fails and is tried again at its next use
/// (`LibraryService::start`), instead of holding its caller's thread for as long as the other instance runs. The keys
/// themselves are an `upgrade.keys` span, with the batches run and the time waited.
fn keys_first(shared: &Shared) -> Result<()> {
    if !shared.catalog_path.exists() {
        return Ok(());
    }
    let span = pg_span::pg_span!(
        tracing::Level::INFO,
        "upgrade.keys",
        waited_ms = tracing::field::Empty,
        busy = tracing::field::Empty,
        tally_scope = true
    );
    let _keys = span.enter();
    let catalog = Catalog::open_for(&shared.catalog_path, PATH_RULES, Role::Upgrade, "upgrade.keys")?;
    let began = Instant::now();
    let mut said = began;
    let mut busy: u64 = 0;
    loop {
        if catalog.run_keys(&|| false)? == pg_catalog::Progress::Done {
            if busy > 0 {
                span.record("waited_ms", ms(began.elapsed()));
                span.record("busy", busy);
            }
            return Ok(());
        }
        busy += 1;
        let now = Instant::now();
        match keys_wait(now.saturating_duration_since(began), now.saturating_duration_since(said)) {
            KeysWait::Wait => {}
            KeysWait::Say => {
                said = now;
                tracing::info!(
                    waited_ms = ms(now.saturating_duration_since(began)),
                    give_up_ms = ms(KEYS_GIVE_UP),
                    "upgrade.keys_wait: another instance holds the folder keys; the library's start waits for them"
                );
            }
            KeysWait::GiveUp => {
                span.record("waited_ms", ms(began.elapsed()));
                span.record("busy", busy);
                tracing::warn!(
                    waited_ms = ms(began.elapsed()),
                    "upgrade.keys_wait: another instance held the folder keys too long; the library is not started now"
                );
                let minutes = KEYS_GIVE_UP.as_secs() / 60;
                return Err(Error::step("wait for the catalog's folder keys", KeysHeld { minutes }));
            }
        }
        let _parked = pg_span::parked_for("keys_lease");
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
        if waker.wait_for(Some(REMOVAL_RECHECK), "recheck") == Woke::Quit {
            return;
        }
        let Some(lanes) = weak.upgrade() else { return };
        // Each look is a debug span that owns its reads' tallies; each hide is an info span of its own (`removal.hide`).
        let _look = pg_span::pg_span!(
            tracing::Level::DEBUG,
            "removal.look",
            job = "hide",
            woken_by = waker.woken_by(),
            tally_scope = true
        )
        .entered();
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
        if waker.wait_for(Some(REMOVAL_RECHECK), "recheck") == Woke::Quit {
            return;
        }
        let Some(lanes) = weak.upgrade() else { return };
        // Each look is a debug span that owns its reads' tallies; the deletes and the sweep are info spans of their own.
        let _look = pg_span::pg_span!(
            tracing::Level::DEBUG,
            "removal.look",
            job = "delete",
            woken_by = waker.woken_by(),
            tally_scope = true
        )
        .entered();
        // Until it succeeds, tried again at each recheck (section 10, D12); its failure is the kept `CacheNotSwept`.
        if !swept {
            let _sweep = pg_span::pg_span!(tracing::Level::INFO, "removal.startup_sweep", tally_scope = true).entered();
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
            None => Catalog::open_for(&self.shared.catalog_path, PATH_RULES, Role::Removal, "removal.hide")
                .map_err(|e| error_text(&e))?,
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
            None => Catalog::open_for(&self.shared.catalog_path, PATH_RULES, Role::Removal, "removal.delete")
                .map_err(|e| error_text(&e))?,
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
        // The deletes are a span of their own that owns their transactions' tallies (the phase's span is a child of it).
        let _delete = pg_span::pg_span!(
            tracing::Level::INFO,
            "removal.delete",
            folders = count_u64(ready.len()),
            tally_scope = true
        )
        .entered();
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
        let path = &self.shared.catalog_path;
        let catalog = match conn.take() {
            Some(c) => c,
            None => match Catalog::open_for(path, PATH_RULES, Role::Removal, "removal.startup_sweep") {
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
    ///
    /// The hide is a `removal.hide` span (it owns its transactions' tallies): the folder, how long its lanes took to park
    /// (`parked_ms`; the park itself is the `lane.park` span inside), and how it ended (`outcome`).
    fn hide_marker(&self, catalog: &Catalog, path: &Location) -> std::result::Result<bool, String> {
        let key = park_key(path);
        let span = pg_span::pg_span!(
            tracing::Level::INFO,
            "removal.hide",
            folder = %key,
            parked_ms = tracing::field::Empty,
            outcome = tracing::field::Empty,
            tally_scope = true
        );
        let _hide = span.enter();
        let hidden = self.hide_marker_in(catalog, path, &key, &span);
        span.record(
            "outcome",
            match &hidden {
                Ok(true) => "hidden",
                Ok(false) => "stopped",
                Err(_) => "failed",
            },
        );
        hidden
    }

    /// [`Lanes::hide_marker`]'s work, inside its span.
    fn hide_marker_in(
        &self,
        catalog: &Catalog,
        path: &Location,
        key: &str,
        span: &tracing::Span,
    ) -> std::result::Result<bool, String> {
        #[cfg(test)]
        self.shared.hooks.at_hide(path);
        let volumes = catalog.removal_volumes(path).map_err(|e| error_text(&e))?;
        self.shared.parks.park(key, volumes.clone());
        let parking = Instant::now();
        let parked = self.park_owners(&volumes, &self.removal_ctl);
        span.record("parked_ms", ms(parking.elapsed()));
        let Some(holds) = parked else {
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
        self.release_parks(key);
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
///
/// The parks taken are said (`removal.startup_park`, info): they can hold every lane until the hide job's first pass, so a
/// lane that waits at its admission at start is explained by this record.
fn park_earlier_removals(shared: &Shared) {
    let Ok(catalog) = Catalog::open_for(&shared.catalog_path, PATH_RULES, Role::Removal, "removal.startup_park") else {
        return;
    };
    let mut every_lane = false;
    match catalog.removal_markers() {
        Ok(markers) => {
            for marker in markers {
                let volumes = catalog.removal_volumes(&marker.location).unwrap_or_else(|_| {
                    every_lane = true;
                    Volumes { volumes: BTreeSet::new(), all: true }
                });
                shared.parks.park(&park_key(&marker.location), volumes);
            }
        }
        Err(_) => {
            every_lane = true;
            shared.parks.park(STARTUP_KEY, Volumes { volumes: BTreeSet::new(), all: true });
        }
    }
    let parks = shared.parks.count();
    if parks > 0 {
        tracing::info!(
            parks,
            every_lane,
            "removal.startup_park: an earlier run's removals park their lanes until hidden"
        );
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

    /// A probe past its deadline is a broken answer (D-3): its root is unknown, it is counted as hung, and it is retried after
    /// the backoff rather than left collapsing the lanes for good. Each overdue retry backs off further.
    #[test]
    fn an_overdue_probe_is_retried_after_the_backoff() {
        let now = Instant::now();
        let mounted = table(&["E:"], "g1");
        let fp = mounted.fingerprint(&photos());
        let mut probe = answered(&mounted, Place::Unplugged);
        probe.running = Some(now);
        assert_eq!(probe.overdue_at(now + Duration::from_secs(1)), None, "before the deadline it is not overdue");
        let late = now + PROBE_DEADLINE;
        assert_eq!(probe.overdue_at(late), Some(PROBE_DEADLINE), "at the deadline it is");
        assert_eq!(probe.overdue_at(late), None, "and it is said once");
        assert_eq!(probe.place(late), Some(Place::Unknown), "its root is unknown");
        assert_eq!((probe.attempts, probe.hung), (1, 1), "a broken answer, and a thread still out");
        assert_eq!(probe.due(late), Some(late + Duration::from_secs(5)), "the coordinator wakes for the retry");
        assert!(!probe.wanted(&fp, late, false), "not before the retry is due");
        let retry = late + Duration::from_secs(5);
        assert!(probe.wanted(&fp, retry, false), "due: a new probe is asked, on a new thread");
        // The retry hangs too: it is overdue in turn, with a longer wait.
        probe.running = Some(retry);
        probe.retry_at = None;
        let again = retry + PROBE_DEADLINE;
        assert!(probe.overdue_at(again).is_some());
        assert_eq!((probe.attempts, probe.hung), (2, 2));
        assert_eq!(probe.retry_at, Some(again + Duration::from_secs(10)), "each overdue in a row doubles the wait");
    }

    /// The late answer of an overdue probe is taken when it is good (the root is known again at once), and changes nothing when
    /// it is broken (its overdue already counted); an answer older than the overdue one is dropped. Each returned thread is no
    /// longer hung.
    #[test]
    fn a_late_answer_is_kept_only_when_it_is_good() {
        let now = Instant::now();
        let mounted = table(&["E:"], "g1");
        let fp = mounted.fingerprint(&photos());
        let mut probe = Probe { running: Some(now), ..Probe::default() };
        let late = now + PROBE_DEADLINE;
        assert!(probe.overdue_at(late).is_some());
        let broken = Probed { place: Place::Unknown, stamp: fp.clone() };
        assert_eq!(probe.answered(broken, true, now, late), Taken::Late { kept: false });
        assert_eq!((probe.attempts, probe.hung), (1, 0), "the broken late answer is not counted twice");
        assert_eq!(probe.place(late), Some(Place::Unknown), "the root stays unknown");
        let good = Probed { place: Place::Unplugged, stamp: fp.clone() };
        assert_eq!(probe.answered(good, false, now, late), Taken::Late { kept: true });
        assert_eq!(probe.place(late), Some(Place::Unplugged), "a good late answer makes the root known at once");
        assert_eq!((probe.attempts, probe.retry_at), (0, None), "and ends the retries");
        let older = Probed { place: Place::Unknown, stamp: fp };
        assert_eq!(
            probe.answered(older, true, now - Duration::from_secs(1), late),
            Taken::Superseded,
            "an older probe's answer is dropped"
        );
        assert_eq!(probe.place(late), Some(Place::Unplugged));
    }

    fn shape(lanes: &[&[&str]], unknown: bool) -> PlanShape {
        PlanShape {
            lanes: lanes
                .iter()
                .map(|roots| (roots.iter().map(|root| (*root).to_string()).collect(), "All".to_string()))
                .collect(),
            unknown,
        }
    }

    /// The plan's change is named: a collapse by an unknown root, a split when none is unknown any more, roots that came or
    /// went, the same roots grouped otherwise, and the same lanes with other volumes; no change, no record.
    #[test]
    fn a_plan_change_is_named_by_what_changed() {
        let one = shape(&[&["a", "b"]], false);
        assert_eq!(plan_change(&one, &one), None);
        assert_eq!(plan_change(&shape(&[&["a"], &["b"]], false), &shape(&[&["a", "b"]], true)), Some("unknown_root"));
        assert_eq!(plan_change(&shape(&[&["a", "b"]], true), &shape(&[&["a"], &["b"]], false)), Some("root_known"));
        assert_eq!(plan_change(&shape(&[&["a"]], false), &shape(&[&["a"], &["b"]], false)), Some("roots_joined"));
        assert_eq!(plan_change(&shape(&[&["a"], &["b"]], false), &shape(&[&["a"]], false)), Some("roots_left"));
        assert_eq!(plan_change(&shape(&[&["a"]], false), &shape(&[&["b"]], false)), Some("roots_changed"));
        assert_eq!(
            plan_change(&shape(&[&["a", "b"]], false), &shape(&[&["a"], &["b"]], false)),
            Some("drives_changed")
        );
        let mut other = one.clone();
        other.lanes[0].1 = "Only([1])".to_string();
        assert_eq!(plan_change(&one, &other), Some("volumes_changed"));
        assert_eq!(plan_change(&PlanShape::default(), &one), Some("roots_joined"), "the first plan");
    }

    /// The start's wait for another instance's keys says so every 30 seconds and gives up after its bound (D-4).
    #[test]
    fn a_keys_wait_says_so_and_gives_up_at_its_bound() {
        let s = Duration::from_secs;
        assert_eq!(keys_wait(s(1), s(1)), KeysWait::Wait);
        assert_eq!(keys_wait(s(31), s(30)), KeysWait::Say);
        assert_eq!(keys_wait(s(45), s(14)), KeysWait::Wait, "said at 31 s: not again before 61 s");
        assert_eq!(keys_wait(KEYS_GIVE_UP, s(0)), KeysWait::GiveUp);
        assert_eq!(keys_wait(KEYS_GIVE_UP + s(1), s(40)), KeysWait::GiveUp, "the bound wins over the saying");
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
