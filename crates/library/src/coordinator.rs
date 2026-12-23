//! The job's coordinator: what the lanes share, and the threads that sit beside them.
//!
//! The coordinator thread asks each library root's drive and volume (`probe`, on a probe thread of its own). A probe waits for
//! the OS's answer or error, with no deadline (D-L2): a root whose probe never returns has no lane and is not asked again.
//! It plans the lanes from the answers (`lanes::plan`), starts and retires lanes to match, gives each its roots, and routes
//! the folders asked for to the lane of their root. A lane is started on a drive only when no lane still holds that drive
//! (admission, D-L13, D-L26: a lane holds the disks it gives up until its round ends). Nothing it does waits for a lane's
//! round: a lane is asked to stop only when it has work routed to it, or its volumes changed. The pauses the user set on a
//! disk are kept in the catalog and applied to the lanes of that disk (D-L27).
//!
//! The crop thread saves cropped copies and cuts borders (`pg_crop`). It works on the files' volumes, so it holds the lanes
//! of those volumes first: each is asked to stop, and the crop waits until its round has ended, so no lane reads a file
//! while it is cut.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use crate::{Error, Invariant, Result};
use pg_catalog::{Catalog, Role, VolumeSet};
use pg_jobs::control::{Control, Hold};
use pg_jobs::panics;
use pg_jobs::pipeline::Options;
use pg_jobs::service::{Service, Waker, Woke};
use pg_model::containers::{MapExt as _, SetExt as _, VacantExt as _};
use pg_model::ids::{FileId, RootId};
use pg_model::job::Change;
use pg_model::location::Location;
#[cfg(test)]
use pg_model::meter::Counter;
use pg_model::notice::{ERROR_CAP, Notice, Op, Trigger, error_text, tidy};
use pg_model::num::count_u64;
use pg_model::progress::LaneProgress;
use pg_model::progress::{PassPhase, Progress, Unlaned, UnlanedRoot};
use pg_model::refusal::RefusedReason;
use pg_model::removal::Volumes;
use pg_model::rules::PathRules;
use pg_platform::backoff::Backoff;
use pg_platform::drive::{DiskId, DriveKey, Drives};
use pg_platform::mounts::{Fingerprint, MountTable};
use pg_platform::native::PATH_RULES;
use pg_platform::priority::Priority;
use pg_span::{Counts as _, set_field};

use crate::inner::{Hand, Handed, Inner};
use crate::lanes::{self, Group, Place, probe_place};
use crate::passes::{cap_error, cut_done};
use crate::removals;
use crate::shared::Shared;
use crate::tally::RoundEnd;

/// How long the coordinator waits before it routes again after a round that failed.
pub(crate) const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(15);
/// The tally's key for the coordinator's own failures (a lane's number is never this).
const COORDINATOR: usize = usize::MAX;

/// A lane, as the coordinator keeps it: its state and its thread, the library roots it walks, and the disks of its drive
/// (the key its roots' drives make together; empty until the lane is given its roots).
///
/// `volumes` is the volume set of its roots (D18), which the parks key on. `vacated` is the disks the lane gave up in a round
/// that has not ended: the lane holds them until that round ends, so no other lane starts on them (D-L26).
#[derive(Clone)]
pub(crate) struct Lane {
    pub(crate) inner: Arc<Inner>,
    service: Arc<Service>,
    roots: Vec<Location>,
    key: DriveKey,
    volumes: VolumeSet,
    /// The disks the lane gave up in a round, each with the lane's round generation at the give-up (`Shared::lane_round`). A
    /// disk is held while that generation stands: the round it was given up in has not ended. Once a round has ended the
    /// generation has moved on, and the disk is free, even if the lane is in a new round (`Lane::held_vacated`).
    vacated: BTreeMap<DiskId, u64>,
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
/// A probe has no deadline (D-L2): it holds its root until its OS answer or error comes. A probe that never returns keeps its
/// root unlaned, and it is not asked again while it runs. A broken answer (an error, or a folder missing on a mounted volume,
/// D-L4, D-L19) is asked again after the backoff, on a new thread.
#[derive(Default)]
struct Probe {
    answer: Option<Probed>,
    /// When a hook marked the answer stale (a failed walk, a change the answer does not cover). A probe that started no earlier
    /// than the mark clears it; one that started before keeps it, since it may have read the table before the change.
    stale: Option<Instant>,
    /// When the probe running now began. `None` while none runs. An answer whose start is not this one is dropped.
    running: Option<Instant>,
    /// When a broken answer's next probe is due (`Backoff` of `attempts`). Only while no probe runs.
    retry_at: Option<Instant>,
    /// The broken answers in a row (an error, or a folder missing on a mounted volume). A good answer resets it.
    attempts: u32,
    /// The fingerprint of the root when a scan under it was refused because its volume was offline (`Handed::Refused`): the scan
    /// is held while the root still holds it (`refusal_holds`), so it is not walked again at CPU speed while the volume is away.
    refused: Option<Fingerprint>,
    /// The refusal the folder ledger holds for the root's folder (`Place::refusal`: a missing folder, D-L19, or one on a drive
    /// no lane reads, D-L28). `route` records it once for each spell of it, and an answer with no refusal, or another one,
    /// clears it (`answered`).
    recorded: Option<RefusedReason>,
    /// The disks the root was last seen on, from the last answer that found it mounted, and that drive's label. Kept through an
    /// unplug, so a paused disk stays paused while its root is away (D-L27). `None` until a mounted answer: a root whose disks
    /// are not known may be on any disk, so no pause on a disk is cleared for it.
    disks: Option<BTreeSet<DiskId>>,
    label: String,
}

/// How a probe's answer was taken (`Probe::answered`), for its record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Taken {
    /// The answer of the probe that runs now.
    Current,
    /// The answer of an older probe, which a later one has replaced: dropped.
    Superseded,
}

impl Taken {
    /// The answer's kind in the log.
    fn name(self) -> &'static str {
        match self {
            Taken::Current => "current",
            Taken::Superseded => "superseded",
        }
    }
}

impl Probe {
    /// The root's place: its answer. `None` before any answer.
    fn place(&self) -> Option<Place> {
        self.answer.as_ref().map(|answer| answer.place.clone())
    }

    /// Whether a probe is due now, and none runs: there is no answer yet, the answer is stale, or it was given against a table
    /// the root's fingerprint no longer holds (`cur`), or a scan was asked for the root newly (`fresh`), or a broken answer's
    /// retry is due. A good answer that holds is not asked again by time: there is no timer that probes a healthy root.
    ///
    /// While a broken answer's retry is ahead (`retry_at`), only a table the root's fingerprint no longer holds asks
    /// early (the drive was plugged in again, or another volume took the letter): no answer yet, a stale mark and a fresh
    /// scan wait for the retry.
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

    /// Keeps the answer of the probe that began at `started` and ended at `now`, unless a later probe has begun since: that
    /// answer is dropped (`Superseded`), and the later probe's answer is the one kept. A broken answer backs off by `Backoff`
    /// of the broken answers in a row, and a good one resets them. An answer clears a stale mark only when its probe began no
    /// earlier than the mark: a probe that began before the change may have read the table before it. A round marks and asks
    /// against the same table and instant, so a probe the round itself began after marking it clears the mark (`>=`).
    fn answered(&mut self, answer: Probed, broken: bool, started: Instant, now: Instant) -> Taken {
        if self.running != Some(started) {
            return Taken::Superseded;
        }
        self.running = None;
        self.attempts = if broken { self.attempts.saturating_add(1) } else { 0 };
        self.retry_at = broken.then(|| now + Backoff::default().delay(self.attempts));
        if self.stale.is_some_and(|mark| started >= mark) {
            self.stale = None;
        }
        if let Place::Mounted { drive, .. } = &answer.place {
            self.disks = Some(disks_of(&drive.key));
            self.label = drive.label.clone();
        }
        if self.recorded.as_ref() != answer.place.refusal() {
            self.recorded = None;
        }
        self.answer = Some(answer);
        Taken::Current
    }

    /// When the coordinator must look at this probe again without a wake: a broken answer's retry, while no probe runs. A
    /// running probe has no time to wake for (its end wakes the coordinator), and a good answer holds until the table changes
    /// or a drive notifies.
    fn due(&self) -> Option<Instant> {
        if self.running.is_some() { None } else { self.retry_at }
    }
}

/// The shape of a lane plan, as `coord.plan` compares two: each lane's roots (by their display keys) and its volume set, in
/// the lanes' order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct PlanShape {
    lanes: Vec<(Vec<String>, String)>,
}

/// Why the plan changed from `before` to `after`, or `None` when it did not (`coord.plan`'s `reason`):
///
/// - `roots_joined`, `roots_left`, `roots_changed`: roots came into the lanes (a probe answered, a folder was added), went
///   (unplugged, removed), or both;
/// - `drives_changed`: the same roots, grouped otherwise (a root's drive changed);
/// - `volumes_changed`: the same lanes, with other volume sets.
fn plan_change(before: &PlanShape, after: &PlanShape) -> Option<&'static str> {
    if before == after {
        return None;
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
    /// The folders asked for whose root is refused where it is (`Place::refusal`): missing from its mounted volume (D-L19), or on
    /// a drive no lane reads (D-L28). Their refusal is in the folder ledger (`route` records it), so they wait here for the
    /// folder to be one a lane reads, and are not in `scans`: that wait is not work the job owes, so the job goes quiet
    /// (`unrouted`).
    unread: VecDeque<Location>,
    /// The library folders, as the last round read them: the rows of those with no lane are made of them (`unlaned`).
    library: Vec<(Location, RootId)>,
    /// The folders whose drive is known and that the last plan gave no lane, each with what it waits for (`assign_lanes`).
    held: Vec<(Location, Holder)>,
    /// The rows of the folders with no lane, as they were last announced (`unlaned`, with no time in them): a change is told to
    /// the hook, as a lane that comes or goes is.
    told: Vec<UnlanedRoot>,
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
    /// The disks the user paused (D-L27), as the registry holds them. Loaded from the catalog at the first round that has it, and
    /// kept in step with it by `paused_writes`. A lane on one of these disks starts paused.
    paused: BTreeSet<DiskId>,
    /// Whether `paused` has been read from the catalog (`load_paused`).
    paused_loaded: bool,
    /// The pause changes not yet written to the catalog: the latest for each disk (`true`: paused). Written by the coordinator
    /// (`flush_paused`), so only its thread writes the catalog for them.
    paused_writes: BTreeMap<DiskId, bool>,
    /// The row number each paused disk with no lane shows under (`progress_lines`), so the row can be resumed by its number.
    paused_rows: BTreeMap<DiskId, usize>,
    /// The retired lanes no thread ends yet, by number (D-L24): their thread could not be spawned. They stay in `retiring`, so
    /// admission still counts them, and they are joined on a later round (`join_unjoined`).
    unjoined: BTreeSet<usize>,
    /// Whether the last plan left a group waiting for the disks a lane holds (D-L26): then a lane's round that ends wakes the
    /// coordinator (`lane_round_ended`), so the group is planned again without a timer.
    waiting: bool,
}

/// What a folder whose drive is known waits for, when the plan gave it no lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holder {
    /// The lane of this number, which claims a disk the folder needs (D-L13, D-L26).
    Lane(usize),
    /// The record of the paused disks, which is not read yet (D-L27).
    Pauses,
}

impl Registry {
    /// The library folders no lane reads now, each with why (D-L6, D-L12), in the library's order. A folder on a volume that is
    /// mounted nowhere is left out (the folder list says so) unless its drive is being asked again (it was plugged in, and has
    /// not answered), and so is one whose drive has just answered: the next round gives it its lane. `now` is the time the
    /// questions' ages are taken at.
    fn unlaned(&self, rules: &PathRules, now: Instant) -> Vec<UnlanedRoot> {
        let label_of = |number: usize| {
            let lane = self.lanes.iter().chain(&self.retiring).find(|lane| lane.inner.number == number);
            lane.map(|lane| lane.inner.label()).unwrap_or_default()
        };
        self.library
            .iter()
            .filter(|(folder, _)| !self.lanes.iter().any(|lane| lane.roots.contains(folder)))
            .filter_map(|(folder, root)| {
                let probe = self.probes.get(&rules.display_location(folder))?;
                let asked = |began: Instant| Unlaned::Asking { since: now.saturating_duration_since(began) };
                let why = match probe.answer.as_ref().map(|answer| &answer.place) {
                    None => asked(probe.running.unwrap_or(now)),
                    Some(Place::Mounted { .. }) => match self.held.iter().find(|(held, _)| held == folder)?.1 {
                        Holder::Lane(lane) => Unlaned::Behind { lane, label: label_of(lane) },
                        Holder::Pauses => Unlaned::PausesUnread,
                    },
                    Some(Place::Unplugged) => asked(probe.running?),
                    Some(Place::Unknown { error }) => Unlaned::Unknown { error: error.clone() },
                    Some(Place::FolderMissing { reason }) => Unlaned::FolderMissing { reason: reason.clone() },
                    Some(Place::Unsupported { reason }) => Unlaned::Unsupported { reason: reason.clone() },
                };
                Some(UnlanedRoot { root: *root, folder: folder.clone(), label: probe.label.clone(), why })
            })
            .collect()
    }
}

/// The rows of `unlaned` with the questions' ages taken out: what is compared to tell whether the rows changed, since an age
/// changes with every look.
fn ageless(mut rows: Vec<UnlanedRoot>) -> Vec<UnlanedRoot> {
    for row in &mut rows {
        if let Unlaned::Asking { since } = &mut row.why {
            *since = Duration::ZERO;
        }
    }
    rows
}

/// The disks of a drive key: none for a drive no lane reads (`Unsupported`).
fn disks_of(key: &DriveKey) -> BTreeSet<DiskId> {
    match key {
        DriveKey::Disks(disks) => disks.clone(),
        DriveKey::Unsupported(_) => BTreeSet::new(),
    }
}

/// Records `disk` in the claims a plan works from, for the lane `owner` (the first claim wins: a disk has one owner).
fn claim(claimed: &mut BTreeMap<DiskId, usize>, owner: usize, disks: BTreeSet<DiskId>) {
    for disk in disks {
        claimed.keep_first(disk, owner);
    }
}

/// Records (or clears) the user's pause of `disk` (D-L27): in the registry at once, and in the catalog by the coordinator's next
/// round (`paused_writes`). Clearing it also drops the disk's row, so its number is free again.
fn record_pause(reg: &mut Registry, disk: DiskId, paused: bool) {
    if paused {
        reg.paused.put(disk);
    } else {
        reg.paused.forget(&disk);
        reg.paused_rows.forget(&disk);
    }
    reg.paused_writes.put(disk, paused);
}

/// Makes a lane's pause agree with the record of its disks (D-L27), for the disks `key` it has now. A lane on a recorded disk is
/// paused; a paused lane records each of its disks, so its pause follows its disks: the record and the lane's pause agree.
fn settle_pause(reg: &mut Registry, lane: &Lane, key: &BTreeSet<DiskId>) {
    if key.iter().any(|disk| reg.paused.contains(disk)) && !lane.inner.ctl.is_own_paused() {
        lane.inner.ctl.set_paused(true);
    }
    if lane.inner.ctl.is_own_paused() {
        for disk in key {
            if !reg.paused.contains(disk) {
                record_pause(reg, *disk, true);
            }
        }
    }
}

/// The pause-record loads the tests refuse, by catalog path: each refusal takes one count (`paused_load_refused`).
#[cfg(test)]
static PAUSED_LOAD_REFUSALS: Mutex<BTreeMap<PathBuf, usize>> = Mutex::new(BTreeMap::new());

/// Whether a load of the pause record is refused now for the catalog at `path` (the tests' seam, D-L27). A refusal takes one of
/// the count; a catalog's count is its own, so tests running together do not refuse each other's loads.
#[cfg(test)]
fn paused_load_refused(path: &std::path::Path) -> bool {
    let mut refusals = PAUSED_LOAD_REFUSALS.lock().unwrap_or_else(PoisonError::into_inner);
    match refusals.get_mut(path) {
        Some(count) if *count > 0 => {
            *count -= 1;
            true
        }
        _ => false,
    }
}

/// The ids of the library roots among `roots`, in their order (a root the library does not list is left out).
fn root_ids(library: &[(Location, RootId)], roots: &[Location]) -> Vec<RootId> {
    roots.iter().filter_map(|root| library.iter().find(|(location, _)| location == root).map(|(_, id)| *id)).collect()
}

/// What a plan does with a group (`assign_lanes`).
#[derive(Clone, Copy)]
enum Step {
    /// The group keeps its matched lane (`index` into the lanes before the plan). `blocked`: the lane would grow onto a disk
    /// another lane claims, so it keeps the disks and roots it has until that lane is gone.
    Keep { index: usize, blocked: bool },
    /// The group gets a new lane.
    Start,
    /// The group waits: a disk it needs is claimed by another lane (D-L13, D-L26).
    Wait,
}

impl Lane {
    /// The disks this lane claims, against the start of a lane on them (D-L26). It always claims its key's disks, and the disks
    /// it gave up in a round that has not ended (`held_vacated`). A lane kept for a group (`kept_for`) that is not in a round
    /// claims only the disks it keeps: a disk it gives up is free, since no round is left to end.
    fn claims(&self, kept_for: Option<&DriveKey>) -> BTreeSet<DiskId> {
        let in_round = self.inner.ctl.in_round();
        let mut disks = match kept_for {
            Some(key) if !in_round => {
                let keeps = disks_of(key);
                disks_of(&self.key).into_iter().filter(|disk| keeps.contains(disk)).collect()
            }
            _ => disks_of(&self.key),
        };
        disks.extend(self.held_vacated());
        disks
    }

    /// The disks this lane gave up in a round that has not ended: an entry is held while the lane's round generation is the one
    /// it was given up in (`Shared::lane_round`). A new round the lane begins after that round ended does not hold it: the
    /// generation has moved on, and the lane no longer reads the disk.
    fn held_vacated(&self) -> BTreeSet<DiskId> {
        let round = self.inner.shared.lane_round(self.inner.number);
        self.vacated.iter().filter(|(_, given)| **given == round).map(|(disk, _)| *disk).collect()
    }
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
            let cur = table.fingerprint(root);
            match reg.stamps.entry(rules.display_location(root)) {
                Entry::Vacant(slot) => {
                    let answer = reg.probes.get(slot.key()).and_then(|probe| probe.answer.as_ref());
                    slot.fill(answer.map_or(cur, |answer| answer.stamp.clone()));
                }
                Entry::Occupied(held) if held.get().still(&cur) => {}
                Entry::Occupied(mut held) => {
                    let keep = change_keeps_full_read(lane.inner.full_read(), root, held.get(), &cur);
                    tracing::info!(
                        lane = lane.inner.number,
                        root = %held.key(),
                        kept_full_read = keep,
                        shown = cur.shown_now(),
                        "coord.stamp_stop: a root's fingerprint changed under its lane"
                    );
                    if !keep {
                        lane.inner.ctl.request_stop();
                        lane.service.wake_by("stamp");
                        if let Some(probe) = reg.probes.get_mut(held.key()) {
                            probe.stale = Some(now);
                        }
                    }
                    *held.get_mut() = cur;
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
    /// What the tests count and set (see [`TestCounts`]).
    #[cfg(test)]
    counts: TestCounts,
}

/// The tests' counts of a `Lanes`.
#[cfg(test)]
#[derive(Default)]
struct TestCounts {
    /// The probes the coordinator has started (`spawn_probe`).
    probes_asked: Counter,
    /// The rounds the coordinator has finished (`coordinate`).
    rounds_done: Counter,
    /// The retirements whose thread the tests refuse (D-L24): while it is above zero a thread is refused and one is
    /// taken off; `usize::MAX` refuses every one. Under a lock, since it is looked at and lowered in one step
    /// (`retire_spawn_refused`).
    retire_spawn_failures: Mutex<usize>,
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

/// A probe the round begins (`Lanes::spawn_probe`): the root and its key, when the round began it, and the broken answers in
/// a row before it.
struct Asked {
    root: Location,
    key: String,
    started: Instant,
    attempts: u32,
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
        root.share_cpu(cpus)?;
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
            counts: TestCounts::default(),
        });
        // A lane's round that ends wakes the coordinator when a group waits for the disks it held (D-L26).
        let weak = Arc::downgrade(&lanes);
        lanes
            .shared
            .on_lane_round_end
            .set(Arc::new(move || {
                if let Some(lanes) = weak.upgrade() {
                    lanes.lane_round_ended();
                }
            }))
            .map_err(|_| Error::step("set the lanes' round-end hook: it was set before", Invariant))?;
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
        lanes
            .coordinator
            .set(Arc::new(coordinator))
            .map_err(|_| Error::step("set the lane coordinator: it was set before", Invariant))?;
        let weak = Arc::downgrade(&lanes);
        let cropper = Service::start("crop-job", pg_span::resident!("service.crop"), move |waker| crop(&weak, waker))
            .map_err(|e| Error::step("start the crop job", e))?;
        lanes
            .cropper
            .set(Arc::new(cropper))
            .map_err(|_| Error::step("set the crop job: it was set before", Invariant))?;
        let weak = Arc::downgrade(&lanes);
        let span = pg_span::resident!("service.hide");
        let hide = Service::start("hide-job", span, move |waker| hide_removals(&weak, waker))
            .map_err(|e| Error::step("start the hide job", e))?;
        lanes.hide.set(Arc::new(hide)).map_err(|_| Error::step("set the hide job: it was set before", Invariant))?;
        let weak = Arc::downgrade(&lanes);
        let span = pg_span::resident!("service.delete");
        let deletes = Service::start("del-job", span, move |waker| delete_removals(&weak, waker))
            .map_err(|e| Error::step("start the delete job", e))?;
        lanes
            .deletes
            .set(Arc::new(deletes))
            .map_err(|_| Error::step("set the delete job: it was set before", Invariant))?;
        let weak = Arc::downgrade(&lanes);
        let span = pg_span::resident!("service.upgrade");
        let upgrader = Service::start("upgrade-job", span, move |waker| run_upgrades(&weak, waker))
            .map_err(|e| Error::step("start the upgrade job", e))?;
        lanes
            .upgrader
            .set(Arc::new(upgrader))
            .map_err(|_| Error::step("set the upgrade job: it was set before", Invariant))?;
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

    /// Each lane's progress, with its drive's label: the probe's answer for the lane's first root. A paused disk with no lane
    /// shows a row of its own (D-L27): paused, with no progress, under the number it was given (`paused_rows`).
    pub(crate) fn progress_lines(&self) -> Vec<LaneProgress> {
        let lanes = self.all();
        let mut lines: Vec<LaneProgress> = lanes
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
            .collect();
        let covered: BTreeSet<DiskId> = lanes.iter().flat_map(|lane| disks_of(&lane.key)).collect();
        let mut guard = self.registry();
        let Registry { paused, paused_rows, next_number, probes, .. } = &mut *guard;
        // A row whose disk has a lane, or is no longer paused, is not shown; its number is free again.
        paused_rows.retain(|disk, _| paused.contains(disk) && !covered.contains(disk));
        for disk in paused.iter().filter(|disk| !covered.contains(*disk)) {
            let number = *paused_rows.entry(*disk).or_insert_with(|| {
                let number = *next_number;
                *next_number += 1;
                number
            });
            let label = probes
                .values()
                .find(|probe| probe.disks.as_ref().is_some_and(|disks| disks.contains(disk)))
                .map_or_else(|| disk.to_string(), |probe| probe.label.clone());
            lines.push(LaneProgress {
                number,
                label,
                progress: Progress::idle(),
                since_work: None,
                paused: true,
                readers: None,
            });
        }
        lines
    }

    /// The library folders no lane reads now, each with why (`Registry::unlaned`).
    pub(crate) fn unlaned(&self) -> Vec<UnlanedRoot> {
        self.registry().unlaned(&PATH_RULES, Instant::now())
    }

    /// Pauses or resumes the lane numbered `number` alone, and records the pause by its disks (D-L27). A paused row (a paused
    /// disk with no lane) is resumed by its number too. `false` when no lane or row has that number (it has retired).
    pub(crate) fn set_lane_paused(&self, number: usize, paused: bool) -> bool {
        let found = {
            let mut reg = self.registry();
            if let Some(lane) = reg.lanes.iter().find(|lane| lane.inner.number == number).cloned() {
                lane.inner.ctl.set_paused(paused);
                for disk in disks_of(&lane.key) {
                    record_pause(&mut reg, disk, paused);
                }
                true
            } else if let Some(disk) = reg.paused_rows.iter().find(|(_, row)| **row == number).map(|(disk, _)| *disk) {
                record_pause(&mut reg, disk, paused);
                true
            } else {
                false
            }
        };
        if found {
            self.wake_coordinator("paused");
        }
        found
    }

    /// Reads the disks the user paused from the catalog, once (D-L27). A change the registry made since (not yet written) wins
    /// over the catalog's row. `false` when the read failed: no lane starts on a disk until the read succeeds (`assign_lanes`),
    /// and the next round reads again on the retry delay.
    ///
    /// A row that is not a disk's canonical text is kept in the catalog and not loaded: it is warned about on every load, and
    /// never deleted, since the coordinator writes only canonical texts and so could not clear it.
    fn load_paused(&self, conn: &Catalog) -> bool {
        let mut reg = self.registry();
        if reg.paused_loaded {
            return true;
        }
        #[cfg(test)]
        let refused = paused_load_refused(&self.shared.catalog_path);
        #[cfg(not(test))]
        #[expect(clippy::cfg_not_test, reason = "the refusal is the tests' seam (D-L27): test builds only, by design")]
        let refused = false;
        if refused {
            tracing::warn!(
                "coord.paused: the paused disks are not read (a test's refusal); they are read again on the next round"
            );
            return false;
        }
        match conn.paused_disks() {
            Ok(rows) => {
                for row in rows {
                    match row.parse::<DiskId>() {
                        Ok(disk) if disk.to_string() == row => {
                            if !reg.paused_writes.contains_key(&disk) {
                                reg.paused.put(disk);
                            }
                        }
                        Ok(disk) => tracing::warn!(
                            row = %row,
                            disk = %disk,
                            "coord.paused: a pause row is not a disk's canonical text; it is kept in the catalog and not applied"
                        ),
                        Err(e) => tracing::warn!(
                            row = %row,
                            error = %e,
                            "coord.paused: a pause row that is not a disk is kept in the catalog and not applied"
                        ),
                    }
                }
                reg.paused_loaded = true;
                true
            }
            Err(e) => {
                tracing::warn!(error = %e, "coord.paused: the paused disks are not read; they are read again on the next round");
                false
            }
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

    /// The thumbnail cache is open, or is not going to be: the lanes make what its passes left while it was being opened, and
    /// the delete job makes the sweep it owes ([`Lanes::startup_sweep`]).
    pub(crate) fn cache_opened(&self) {
        self.wake_all(false, "cache_opened");
        if let Some(service) = self.deletes.get() {
            service.wake_by("cache_opened");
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
    /// root with no lane is waiting too, but not one whose root is refused where it is (its folder missing from a mounted
    /// volume, or its drive one no lane reads): that one is in the folder ledger, and waits in `Registry::unread`.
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
            reg.unread.retain(|path| !rules.location_under(path, root));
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
    /// when the coordinator must look again, if it must without a wake (a retry's time, an answer's expiry).
    ///
    /// The round is a `coord.route` span (it owns its transactions' tallies), with what woke it (`trigger`) and what it did:
    /// the roots, the probes it started, the roots unknown and unplugged, the lanes before and after, the scans routed and
    /// held, the turned files, and when it must look again. A plan that changed is a `coord.plan` record with its reason.
    fn route(self: &Arc<Self>, catalog: &mut Option<Catalog>, trigger: &'static str) -> Result<Option<Duration>> {
        let span = pg_span::pg_span!(
            tracing::Level::INFO,
            "coord.route",
            trigger,
            roots = tracing::field::Empty,
            probes_started = tracing::field::Empty,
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
        let mut conn = match catalog.take() {
            Some(c) => c,
            None => Catalog::open_for(&self.shared.catalog_path, PATH_RULES, Role::Coordinator, "coordinator.route")?,
        };
        let rules = conn.rules();
        // The requests are taken before the roots are read (section 2): the app adds a root before it asks for its scan, so
        // every request taken here is for a root the read below includes. A failure before they are routed puts them back.
        let pending = std::mem::take(&mut self.registry().scans);
        #[cfg(test)]
        self.shared.hooks.at_route();
        let library: Vec<(Location, RootId)> = match conn.roots() {
            Ok(roots) => roots.into_iter().map(|r| (r.location, r.id)).collect(),
            Err(e) => {
                self.unroute(pending);
                return Err(e.into());
            }
        };
        let roots: Vec<Location> = library.iter().map(|(location, _)| location.clone()).collect();
        set_field(&span, "roots", count_u64(roots.len()));
        // The pauses the user set are read once, from the catalog, before any lane starts on a disk they hold (D-L27).
        let mut retry = !self.load_paused(&conn);
        let now = Instant::now();
        // The table this round reads, once: every answer's stamp is this table's fingerprint of its root, and the stamps are
        // compared with it below, so the lanes and the answers agree on what the drives were.
        let table = self.shared.mounts.table();
        let turned = std::mem::take(&mut self.registry().turned);
        set_field(&span, "turned", count_u64(turned.len()));
        if !turned.is_empty() {
            self.wake_turned(&conn, &turned);
        }
        let mut routed = Routed::default();
        // The folders refused where they are that this round records in the folder ledger, with their refusals.
        let mut refusals: Vec<(Location, RefusedReason)> = Vec::new();
        let (retiring, next) = {
            let mut guard = self.registry();
            let reg: &mut Registry = &mut guard;
            set_field(&span, "lanes_before", count_u64(reg.lanes.len()));
            // The probes are keyed by each root as it is displayed (a location is not ordered, so it is not a key itself).
            let keys: Vec<String> = roots.iter().map(|root| rules.display_location(root)).collect();
            reg.probes.retain(|key, _| keys.contains(key));
            reg.fresh.retain(|path| roots.iter().any(|root| rules.location_under(path, root)));
            for (root, key) in roots.iter().zip(&keys) {
                let fresh = reg.fresh.iter().any(|path| rules.location_under(path, root));
                let cur = table.fingerprint(root);
                let probe = reg.probes.entry(key.clone()).or_default();
                // Before the drives are read (the app's first moments) no root is asked: every one would look unplugged. The
                // table's first read wakes the coordinator, which asks then.
                if table.known() && probe.wanted(&cur, now, fresh) {
                    probe.running = Some(now);
                    probe.retry_at = None;
                    let attempts = probe.attempts;
                    reg.fresh.retain(|path| !rules.location_under(path, root));
                    routed.probes_started += 1;
                    let asked = Asked { root: root.clone(), key: key.clone(), started: now, attempts };
                    if let Err(e) = self.spawn_probe(asked, rules, table.clone()) {
                        // No thread to ask with: the root is unknown, and broken, until a probe can run, and it is asked again
                        // after a backoff.
                        let probe = reg.probes.entry(key.clone()).or_default();
                        let place = Place::Unknown { error: e.to_string() };
                        let taken = probe.answered(Probed { place, stamp: cur }, true, now, now);
                        debug_assert_eq!(taken, Taken::Current, "the probe this round began is the one that runs");
                        tracing::warn!(root = %key, error = %e, "drive.probe: no thread to probe the root's drive on");
                    }
                }
            }
            // A pause whose disk no root is on is over (D-L27): the disks are those the roots' probes last saw mounted. A root that
            // was never seen mounted may be on any disk, so no pause is cleared while one such root remains.
            if reg.probes.values().all(|probe| probe.disks.is_some()) {
                let on: BTreeSet<DiskId> =
                    reg.probes.values().flat_map(|probe| probe.disks.iter().flatten().copied()).collect();
                let over: Vec<DiskId> = reg.paused.iter().filter(|disk| !on.contains(*disk)).copied().collect();
                for disk in over {
                    tracing::info!(disk = %disk, "coord.paused: no root is on the disk; its pause is over");
                    record_pause(reg, disk, false);
                }
            }
            let places: Vec<(Location, Option<Place>)> = roots
                .iter()
                .zip(&keys)
                .map(|(root, key)| (root.clone(), reg.probes.get(key).and_then(Probe::place)))
                .collect();
            let volumes: Vec<(Location, u64)> = places
                .iter()
                .filter_map(|(root, place)| match place {
                    Some(Place::Mounted { volume, .. }) => Some((root.clone(), *volume)),
                    _ => None,
                })
                .collect();
            routed.unknown =
                count_u64(places.iter().filter(|(_, place)| matches!(place, Some(Place::Unknown { .. }))).count());
            routed.unplugged =
                count_u64(places.iter().filter(|(_, place)| matches!(place, Some(Place::Unplugged))).count());
            // A root that is refused where it is (its folder missing from its mounted volume, D-L19, or its drive one no lane
            // reads, D-L28) is recorded once for each spell of it: `recorded` is the refusal the ledger has, and `answered`
            // clears it when the answer is another.
            for ((root, key), (_, place)) in roots.iter().zip(&keys).zip(&places) {
                let Some(reason) = place.as_ref().and_then(Place::refusal) else { continue };
                let probe = reg.probes.entry(key.clone()).or_default();
                if probe.recorded.is_none() {
                    probe.recorded = Some(reason.clone());
                    refusals.push((root.clone(), reason.clone()));
                }
            }
            let groups = lanes::plan(&places);
            let before = lane_names(&reg.lanes);
            let (retiring, moved) = match self.assign_lanes(reg, &groups, &volumes, &library) {
                Ok(assigned) => assigned,
                Err(e) => {
                    requeue(&mut reg.scans, pending);
                    return Err(e);
                }
            };
            self.note_plan(reg, &rules, &places);
            // The scans a shrunk lane gave up join this round's, so they are routed below, not left for a wake that may not come.
            let mut pending = pending;
            pending.extend(moved);
            // The folders waiting for their root to be one a lane reads are looked at again this round, as the others are.
            pending.extend(std::mem::take(&mut reg.unread));
            stamp_lanes(reg, &rules, &table, now);
            for lane in &reg.lanes {
                let place_of =
                    |root: &Location| places.iter().find(|(path, _)| path == root).and_then(|(_, place)| place.clone());
                lane.inner.set_label(crate::lanes::drive_label(&lane.roots, place_of));
                // The lane's tuners follow its drive: bound on every round, started again only when it changed.
                lane.inner.bind_drive(crate::lanes::lane_drive(&lane.roots, place_of).as_ref());
            }
            // The rows of the folders with no lane, of the plan just made.
            reg.library.clone_from(&library);
            let told = ageless(reg.unlaned(&rules, now));
            // A label that changed, a lane that retired, and a folder with no lane that came, went or waits for something else
            // change the rows without any progress event: tell the hook. The hook only publishes on the bus, so it is safe
            // under the registry lock.
            if before != lane_names(&reg.lanes) || told != reg.told {
                reg.told = told;
                self.root.announce();
            }
            // A folder whose volume was offline when its walk was refused waits in the queue while its root still holds that
            // refusal; the others are routed. The refusal is released as soon as the root's fingerprint changes.
            let mut ready = VecDeque::new();
            let mut held = VecDeque::new();
            for path in pending {
                let root = roots.iter().find(|root| rules.location_under(&path, root));
                // A folder refused where it is is not read, and holds no lane: it waits for its root to be one a lane reads.
                let refused = root.is_some_and(|root| {
                    places.iter().any(|(place_root, place)| {
                        place_root == root && place.as_ref().is_some_and(|place| place.refusal().is_some())
                    })
                });
                if refused {
                    if !reg.unread.contains(&path) {
                        reg.unread.push_back(path);
                    }
                    continue;
                }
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
            set_field(&span, "lanes_after", count_u64(reg.lanes.len()));
            let next = reg.probes.values().filter_map(Probe::due).min();
            (retiring, next.map(|due| due.saturating_duration_since(Instant::now())))
        };
        set_field(&span, "probes_started", routed.probes_started);
        set_field(&span, "unknown", routed.unknown);
        set_field(&span, "unplugged", routed.unplugged);
        set_field(&span, "scans_routed", routed.scans_routed);
        set_field(&span, "scans_held", routed.scans_held);
        // The retirements and their joins run outside the registry's lock: nothing here waits for a lane's stop (D-L24).
        if !self.retire(retiring) {
            retry = true;
        }
        // The folders refused where they are go in the folder ledger: the row the scan writes for a folder it refuses, with its
        // walk the newest, so the next complete walk of the folder sweeps it (`ScanLease::mark_missing`). A write that fails
        // clears the mark, and the root is recorded again on the backoff.
        let mut recorded = false;
        for (root, reason) in refusals {
            match conn.folder_refused(&root, &reason.to_string()) {
                Ok(written) => {
                    if written {
                        tracing::info!(folder = %rules.display_location(&root), reason = %reason, "coord.refused: no lane reads the folder where it is; refused into the folder ledger");
                    }
                    recorded |= written;
                }
                Err(e) => {
                    tracing::warn!(folder = %rules.display_location(&root), reason = %reason, error = %e, "coord.refused: the refused folder is not recorded; it is recorded again");
                    if let Some(probe) = self.registry().probes.get_mut(&rules.display_location(&root)) {
                        probe.recorded = None;
                    }
                    retry = true;
                }
            }
        }
        if recorded {
            self.root.ledger_changed();
        }
        // The pauses the user set are written now, outside the lock. A write that fails is kept for the next round.
        let writes = std::mem::take(&mut self.registry().paused_writes);
        for (disk, paused) in writes {
            if let Err(e) = conn.set_disk_paused(&disk.to_string(), paused) {
                tracing::warn!(disk = %disk, paused, error = %e, "coord.paused: the pause is not written; it is written again");
                // A change made meanwhile is the newer one: it stays.
                self.registry().paused_writes.keep_first(disk, paused);
                retry = true;
            }
        }
        *catalog = Some(conn);
        // A round that could not finish a write or a join is tried again after the backoff, not left to a wake.
        let next =
            if retry { Some(next.map_or(RETRY_AFTER_FAILURE, |due| due.min(RETRY_AFTER_FAILURE))) } else { next };
        set_field(&span, "next_due_ms", next.map(ms));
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
        let sets: Vec<VolumeSet> = reg.lanes.iter().map(|lane| lane.volumes.clone()).collect();
        let wake = if unknown { (0..sets.len()).collect() } else { lanes_with(&sets, &volumes) };
        for (index, lane) in reg.lanes.iter().enumerate() {
            if wake.contains(&index) {
                lane.inner.ctl.request_stop();
                lane.service.wake_by("turned");
            }
        }
        set_field(&span, "volumes", count_u64(volumes.len()));
        set_field(&span, "unknown", unknown);
        set_field(&span, "lanes_woken", count_u64(wake.len()));
    }

    /// Compares the plan this round made with the last one, and says a change (`coord.plan`, info): the reason
    /// (`plan_change`), each lane's number, roots, volume set and drive, and each root's place. Under the registry lock: it
    /// only formats and emits.
    fn note_plan(&self, reg: &mut Registry, rules: &PathRules, places: &[(Location, Option<Place>)]) {
        let shape = PlanShape {
            lanes: reg
                .lanes
                .iter()
                .map(|lane| {
                    let roots = lane.roots.iter().map(|root| rules.display_location(root)).collect();
                    (roots, format!("{:?}", lane.volumes))
                })
                .collect(),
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

    /// Matches the lanes to the groups of roots the plan made, by drive (D-L8, D-L16): a group keeps the lane whose disks it
    /// shares, and a lane whose drive no group has is retired. Each lane is given its group's roots (D18) and its volumes.
    ///
    /// Admission (D-L13, D-L26) works from the disks each lane claims (`Lane::claims`): a lane that is retiring claims its
    /// disks; a lane that gave a disk up claims it until its round ends. A new lane starts only on disks no lane claims. A
    /// matched lane whose group adds a disk another lane claims waits: it keeps the disks and roots it has, less the roots its
    /// group no longer has, until that lane is gone (`Step::Keep` with `blocked`). A group that waits is planned again when a
    /// round ends (`lane_round_ended`) or a retiring lane ends (`finish_retired`), which both wake the coordinator. A kept lane
    /// that gained a root, or whose volumes changed, is asked to stop, so its round starts again with them.
    ///
    /// The scans a lane gives up when it shrinks (its roots' walks queued or begun there) are returned too: the round routes
    /// them, since no wake is issued for them later.
    fn assign_lanes(
        self: &Arc<Self>,
        reg: &mut Registry,
        groups: &[Group<Location>],
        volumes: &[(Location, u64)],
        library: &[(Location, RootId)],
    ) -> Result<(Vec<Lane>, Vec<Location>)> {
        let mut old: Vec<Option<Lane>> = std::mem::take(&mut reg.lanes).into_iter().map(Some).collect();
        // Each group takes the first lane whose disks it shares. The groups share no disk, so a lane is taken by one group at most.
        let mut taken_by: Vec<Option<usize>> = vec![None; old.len()];
        let mut matched: Vec<Option<usize>> = Vec::with_capacity(groups.len());
        for (gi, group) in groups.iter().enumerate() {
            let found = old.iter().zip(&taken_by).position(|(lane, taken)| {
                taken.is_none() && lane.as_ref().is_some_and(|lane| lane.key.shares_disk(&group.key))
            });
            if let Some(slot) = found.and_then(|index| taken_by.get_mut(index)) {
                *slot = Some(gi);
            }
            matched.push(found);
        }
        // The disks each lane claims now, by the lane that claims them: a retiring lane its own, a lane kept for a group what it
        // keeps when no round runs (`Lane::claims`).
        let mut claimed: BTreeMap<DiskId, usize> = BTreeMap::new();
        for ending in &reg.retiring {
            claim(&mut claimed, ending.inner.number, ending.claims(None));
        }
        for (slot, taken) in old.iter().zip(&taken_by) {
            if let Some(lane) = slot {
                let disks = match taken.and_then(|gi| groups.get(gi)) {
                    Some(group) => lane.claims(Some(&group.key)),
                    None => lane.claims(None),
                };
                claim(&mut claimed, lane.inner.number, disks);
            }
        }
        // What each group does. A group that needs a disk another lane claims waits (D-L13, D-L26): a new lane waits for it, and a
        // matched lane that would grow onto it keeps its disks and roots for now.
        let mut plan: Vec<Step> = Vec::with_capacity(groups.len());
        // What the group of each step waits for, when it does (the rows of the folders with no lane say it, D-L12).
        let mut holders: Vec<Option<Holder>> = Vec::with_capacity(groups.len());
        for (group, matched_to) in groups.iter().zip(&matched) {
            let wanted = disks_of(&group.key);
            let (step, holder) = match *matched_to {
                Some(index) => match old.get(index).and_then(Option::as_ref) {
                    Some(lane) => {
                        let had = disks_of(&lane.key);
                        let owner = wanted
                            .iter()
                            .filter(|disk| !had.contains(disk))
                            .find_map(|disk| claimed.get(disk).filter(|owner| **owner != lane.inner.number));
                        (Step::Keep { index, blocked: owner.is_some() }, owner.copied().map(Holder::Lane))
                    }
                    None => (Step::Wait, None),
                },
                // Fail closed (D-L27): with the record unread, any disk may be a paused one, so no lane starts.
                None if !reg.paused_loaded => (Step::Wait, Some(Holder::Pauses)),
                None => match wanted.iter().find_map(|disk| claimed.get(disk)) {
                    Some(owner) => (Step::Wait, Some(Holder::Lane(*owner))),
                    None => (Step::Start, None),
                },
            };
            plan.push(step);
            holders.push(holder);
        }
        // The new lanes are started first, since a start can fail. A failure changes nothing: the lanes are back as they were, the
        // started ones are ended, and the error is returned.
        let mut started: Vec<Option<Lane>> = Vec::with_capacity(groups.len());
        for (group, step) in groups.iter().zip(&plan) {
            if !matches!(step, Step::Start) {
                started.push(None);
                continue;
            }
            match self.spawn_lane(reg, &group.key) {
                Ok(lane) => started.push(Some(lane)),
                Err(e) => {
                    for lane in started.iter().flatten() {
                        lane.service.quit();
                        lane.inner.ctl.request_stop();
                    }
                    reg.lanes = old.into_iter().flatten().collect();
                    return Err(e);
                }
            }
        }
        let mut waiting = plan.iter().any(|step| matches!(step, Step::Wait));
        let mut moved: Vec<Location> = Vec::new();
        let mut retiring: Vec<Lane> = Vec::new();
        let mut kept: Vec<Lane> = Vec::with_capacity(groups.len());
        for ((group, step), started_lane) in groups.iter().zip(&plan).zip(started) {
            match *step {
                Step::Wait => {}
                Step::Start => {
                    if let Some(lane) = started_lane {
                        let set = lanes::lane_volumes(group.roots.iter().filter_map(|root| volume_of(volumes, root)));
                        settle_pause(reg, &lane, &disks_of(&group.key));
                        self.shared.set_lane_volumes(lane.inner.number, set.clone());
                        lane.inner.set_roots(root_ids(library, &group.roots));
                        // Its thread runs already, and its first round may have begun with no roots: a round of them follows.
                        lane.service.wake_by("roots");
                        kept.push(Lane {
                            roots: group.roots.clone(),
                            key: group.key.clone(),
                            volumes: set,
                            vacated: BTreeMap::new(),
                            ..lane
                        });
                    }
                }
                Step::Keep { index, blocked } => {
                    let Some(lane) = old.get_mut(index).and_then(Option::take) else { continue };
                    let wanted = disks_of(&group.key);
                    let had = disks_of(&lane.key);
                    // A blocked lane keeps the disks it has that its group still has, and the roots of its group it had.
                    let (keeps, roots) = if blocked {
                        let keeps: BTreeSet<DiskId> = had.intersection(&wanted).copied().collect();
                        let roots: Vec<Location> =
                            lane.roots.iter().filter(|root| group.roots.contains(root)).cloned().collect();
                        (keeps, roots)
                    } else {
                        (wanted, group.roots.clone())
                    };
                    // The roots the lane held and does not keep: their walks go back to this round, to the lanes that hold them now.
                    let gone: Vec<Location> = lane.roots.iter().filter(|root| !roots.contains(root)).cloned().collect();
                    if !gone.is_empty() {
                        moved.extend(take_scans_under(&lane.inner, &gone));
                    }
                    if roots.is_empty() {
                        // Blocked, with none of the lane's roots in its group: the lane ends, and the group waits for it.
                        waiting = true;
                        retiring.push(lane);
                        continue;
                    }
                    let set = lanes::lane_volumes(roots.iter().filter_map(|root| volume_of(volumes, root)));
                    // A root the lane gained, on a volume it has or on a new one, or a volume that left it: the round in progress
                    // lists the roots it began with, so it is not the round of the lane's roots any more (D-L14).
                    let changed = lane.volumes != set || roots.iter().any(|root| !lane.roots.contains(root));
                    let gives_up = had.difference(&keeps).next().is_some();
                    // The disks given up are held while the round they were given up in has not ended (D-L26): the lane's round
                    // generation (`Shared::lane_round`) says whether it has. The round is read before the state, so a round that ends
                    // between the two is taken as ended, which releases the disks: the safe direction is not a hold.
                    let round = lane.inner.shared.lane_round(lane.inner.number);
                    let in_round = lane.inner.ctl.in_round();
                    let mut vacated: BTreeMap<DiskId, u64> = lane
                        .vacated
                        .iter()
                        .filter(|(_, given)| **given == round)
                        .map(|(disk, given)| (*disk, *given))
                        .collect();
                    if in_round {
                        for disk in had.difference(&keeps) {
                            vacated.keep_first(*disk, round);
                        }
                    }
                    vacated.retain(|disk, _| !keeps.contains(disk));
                    // A grown lane on a recorded disk is paused, and a paused lane records the disks it now has (D-L27).
                    settle_pause(reg, &lane, &keeps);
                    let key = if blocked { DriveKey::Disks(keeps) } else { group.key.clone() };
                    self.shared.set_lane_volumes(lane.inner.number, set.clone());
                    lane.inner.set_roots(root_ids(library, &roots));
                    // The stops and the wakes come after the lane has its roots: a round they start reads the new ones.
                    //
                    // A non-resumable read that the change leaves alone is not stopped (`guards_full_read`), but the lane is woken,
                    // so a round of the new roots follows the read's.
                    if changed {
                        let stops = !guards_full_read(lane.inner.full_read(), &set);
                        tracing::info!(
                            lane = lane.inner.number,
                            before = ?lane.volumes,
                            after = ?set,
                            roots = roots.len(),
                            stops,
                            "coord.volumes: the lane's roots or volumes changed; a round of them follows"
                        );
                        if stops {
                            lane.inner.ctl.request_stop();
                        }
                        lane.service.wake_by("volumes");
                    }
                    // A paused lane that gives disks up is stopped: its round waits at the checkpoints while the pause lasts, and would
                    // hold the disks for that long. A stop ends the round at its next checkpoint (`checkpoint_until`), and begins no
                    // round of its own (the next one holds nothing it gave up). A full read is not stopped: it quits after its read,
                    // as for a change of volumes (`guards_full_read`).
                    if gives_up && in_round && lane.inner.ctl.is_own_paused() && lane.inner.full_read().is_none() {
                        tracing::info!(
                            lane = lane.inner.number,
                            "coord.shrink: a paused lane gave disks up; its round stops"
                        );
                        lane.inner.ctl.request_stop();
                        lane.service.wake_by("shrunk");
                    }
                    kept.push(Lane { roots, key, volumes: set, vacated, ..lane });
                }
            }
        }
        // The old lanes no group took are retiring.
        retiring.extend(old.into_iter().flatten());
        // The folders this plan gave no lane, each with what its group waits for: a blocked lane has only some of its group's.
        reg.held = groups
            .iter()
            .zip(&holders)
            .filter_map(|(group, holder)| holder.map(|holder| (group, holder)))
            .flat_map(|(group, holder)| group.roots.iter().map(move |root| (root.clone(), holder)))
            .filter(|(root, _)| !kept.iter().any(|lane| lane.roots.contains(root)))
            .collect();
        reg.waiting = waiting;
        reg.lanes = kept;
        Ok((retiring, moved))
    }

    /// Requests taken from the queue and not routed (the round failed before it routed them) go back to its front.
    fn unroute(&self, pending: VecDeque<Location>) {
        requeue(&mut self.registry().scans, pending);
    }

    /// Retires the lanes: they leave the lanes, are asked to stop, and join the retiring list, unjoined until a thread ends them.
    /// Their queued and refused scans go back to the coordinator once they have ended, to be routed to the lanes that hold
    /// their roots now. The coordinator never waits for a lane's stop (D-L24): the joins are `join_unjoined`, which says
    /// whether every retiring lane has a thread. `false` means some lane is still unjoined, and is joined on a later round.
    fn retire(self: &Arc<Self>, retiring: Vec<Lane>) -> bool {
        if !retiring.is_empty() {
            {
                let mut reg = self.registry();
                for lane in &retiring {
                    reg.lanes.retain(|kept| kept.inner.number != lane.inner.number);
                    reg.unjoined.put(lane.inner.number);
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
        }
        self.join_unjoined()
    }

    /// Gives the unjoined retiring lanes a thread that ends them (`finish_retired`), spawned outside the registry's lock. A lane
    /// whose thread cannot be spawned stays unjoined and in the retiring list, so admission still counts it, and the next round
    /// tries again. `true` when no retiring lane is unjoined afterwards.
    fn join_unjoined(self: &Arc<Self>) -> bool {
        let ending: Vec<Lane> = {
            let reg = self.registry();
            reg.retiring.iter().filter(|lane| reg.unjoined.contains(&lane.inner.number)).cloned().collect()
        };
        if ending.is_empty() {
            return true;
        }
        // Named by the lanes it ends (`lane-retire-3`, `lane-retire-3-4`), so two retirements at once are told apart.
        let numbers: Vec<usize> = ending.iter().map(|lane| lane.inner.number).collect();
        let names: Vec<String> = numbers.iter().map(usize::to_string).collect();
        let weak = Arc::downgrade(self);
        #[cfg(test)]
        let refused = self.retire_spawn_refused();
        #[cfg(not(test))]
        #[expect(clippy::cfg_not_test, reason = "the refusal is the tests' seam (D-L24): test builds only, by design")]
        let refused = false;
        let spawned = if refused {
            Err(std::io::Error::other("no thread for the retirement (a test's refusal)"))
        } else {
            std::thread::Builder::new().name(format!("lane-retire-{}", names.join("-"))).spawn(move || {
                // Registered with the watchdog at once: its waits are marked, so a lane that does not end shows here.
                pg_span::tick();
                finish_retired(&weak, ending);
            })
        };
        match spawned {
            Ok(_) => {
                // The thread ends them, and takes them out of the unjoined set when it has (`finish_retired`); until then they
                // are marked as joined here, so no second thread is started for them.
                let mut reg = self.registry();
                reg.unjoined.retain(|number| !numbers.contains(number));
                true
            }
            Err(e) => {
                tracing::warn!(lanes = ?names, error = %e, "coord.retire: no thread to end the retired lanes on; they are joined on a later round");
                false
            }
        }
    }

    /// Counts a probe the coordinator started (`spawn_probe`), for the tests.
    #[cfg(test)]
    fn count_probe(&self) {
        self.counts.probes_asked.add(1);
    }

    /// Counts a round the coordinator finished (`coordinate`), for the tests.
    #[cfg(test)]
    fn count_round(&self) {
        self.counts.rounds_done.add(1);
    }

    /// Whether the retirement's thread is refused now (the tests' seam, D-L24): each refusal takes one of the count, and
    /// `usize::MAX` refuses every one.
    #[cfg(test)]
    fn retire_spawn_refused(&self) -> bool {
        let mut left = self.counts.retire_spawn_failures.lock().unwrap_or_else(PoisonError::into_inner);
        if *left == 0 {
            return false;
        }
        if *left != usize::MAX {
            *left -= 1;
        }
        true
    }

    /// A lane's round ended: when a group waits for the disks it held (`Registry::waiting`), the coordinator is woken to plan
    /// again. Checked under the registry's lock, after the round's end, so a wait set by a plan is never missed.
    fn lane_round_ended(&self) {
        let waiting = self.registry().waiting;
        if waiting {
            self.wake_coordinator("lane round ended");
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
    fn spawn_lane(self: &Arc<Self>, reg: &mut Registry, key: &DriveKey) -> Result<Lane> {
        let number = reg.next_number;
        reg.next_number += 1;
        let weak = Arc::downgrade(self);
        let hand: Hand = Arc::new(move |handed| {
            if let Some(lanes) = weak.upgrade() {
                lanes.handed(handed);
            }
        });
        let inner = Arc::new(Inner::new(self.shared.clone(), number, self.root.lane(), hand));
        // A lane on a disk the user paused starts paused, before its thread runs (D-L27): the pause is the disk's, not the lane's.
        if disks_of(key).iter().any(|disk| reg.paused.contains(disk)) {
            inner.ctl.set_paused(true);
        }
        let job = inner.clone();
        // The lane's thread runs its rounds in a span of its own, not in the coordinator's routing span it is started in.
        let span = pg_span::resident!("service.lane", lane = number);
        let service = Service::start(&format!("lane-{number}-round"), span, move |waker| job.run(waker))
            .map_err(|e| Error::step("start a background job lane", e))?;
        tracing::info!(lane = number, "lane created");
        Ok(Lane {
            inner,
            service: Arc::new(service),
            roots: Vec::new(),
            key: DriveKey::Disks(BTreeSet::new()),
            volumes: VolumeSet::Only(Vec::new()),
            vacated: BTreeMap::new(),
        })
    }

    /// Asks a root's drive on a thread of its own, against `table` (the table this round read, so the answer's stamp is the
    /// table the probe used). The answer is kept on the root's probe, and wakes the coordinator. A broken answer (an error, or
    /// a folder missing on a mounted volume) backs off by `Backoff` from the broken answers in a row. `asked.started` is when
    /// the round began the probe, which decides whether a stale mark is cleared by its answer, and tells its answer from a
    /// later probe's.
    ///
    /// The probe has no deadline (D-L2). A panic in it becomes an error answer (D-L15), so the root is asked again after the
    /// backoff like any other error. The thread is registered with the watchdog and runs in a `drive.probe` span of its own
    /// (a root span: it outlives the round that began it): the root, the attempt (the broken answers before it), and at its
    /// end the place, whether it was broken, how it was taken (`Taken`), and the retry it set. Its children (`probe_place`)
    /// say which call a slow probe is in.
    fn spawn_probe(self: &Arc<Self>, asked: Asked, rules: PathRules, table: Arc<MountTable>) -> std::io::Result<()> {
        let weak = Arc::downgrade(self);
        let drives = self.drives.clone();
        #[cfg(test)]
        self.count_probe();
        // The probe runs on its own: it outlives the round that began it, so its handle is not kept. Dropping the handle
        // detaches the thread, which is the intent; a spawn that fails is the `?` below, not a lost error.
        drop(std::thread::Builder::new().name("drive-probe".into()).spawn(move || {
            pg_span::tick();
            let Asked { root, key, started, attempts } = asked;
            pg_span::note(&format!("drive probe of {key}"));
            let span = pg_span::pg_span!(
                tracing::Level::INFO,
                "drive.probe",
                root = %key,
                attempts,
                place = tracing::field::Empty,
                broken = tracing::field::Empty,
                taken = tracing::field::Empty,
                retry_in_ms = tracing::field::Empty
            );
            let _probe = span.enter();
            let place = match panics::catch(AssertUnwindSafe(|| probe_place(rules, &root, &table, drives.as_ref()))) {
                Ok(place) => place,
                Err(payload) => {
                    let error = panics::message(&*payload);
                    tracing::warn!(root = %key, panic = %error, "drive.probe: the probe panicked; the root is unknown until it is asked again");
                    Place::Unknown { error: error.to_string() }
                }
            };
            let stamp = table.fingerprint(&root);
            // A folder gone from a mounted volume is retried too (D-L19); an unplugged volume is not (its event brings it back).
            let broken = matches!(place, Place::Unknown { .. } | Place::FolderMissing { .. });
            set_field(&span, "place", crate::lanes::place_name(Some(&place)));
            set_field(&span, "broken", broken);
            let Some(lanes) = weak.upgrade() else { return };
            let now = Instant::now();
            let (taken, retry_in) = {
                let mut reg = lanes.registry();
                let kept = match reg.probes.get_mut(&key) {
                    Some(probe) => {
                        let taken = probe.answered(Probed { place, stamp }, broken, started, now);
                        (Some(taken), probe.retry_at.map(|at| at.saturating_duration_since(now)))
                    }
                    None => (None, None),
                };
                // Under the registry lock: whoever sees the probe over also sees the wake it asked for, and does not take
                // the coordinator as settled in between.
                lanes.wake_coordinator("probe");
                kept
            };
            set_field(&span, "taken", taken.map_or("root_gone", Taken::name));
            set_field(&span, "retry_in_ms", retry_in.map(ms));
        })?);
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
        let sets: Vec<VolumeSet> = all.iter().map(|lane| lane.volumes.clone()).collect();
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
        set_field(&span, "waited_ms", ms(began.elapsed()));
        set_field(&span, "stopped", stopped);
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
        let key = park_key(path);
        self.hidden_set().forget(&key);
        self.shared.parks.park(&key, volumes.clone());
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
        let outcome = match &done {
            Ok(Done::Finished) => "finished",
            Ok(Done::Stopped(_)) => "stopped",
            Err(_) => "failed",
        };
        set_field(&span, "outcome", outcome);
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
        set_field(&park, "volumes", tracing::field::debug(&volumes));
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
                    // A new folder for a lane: its round stops at the next file, and the folder is walked next.
                    // A folder already queued changes nothing, so it stops nothing.
                    lane.inner.ctl.request_stop();
                }
                routed += 1;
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

/// Ends the retired lanes, in turn: each is waited for until it has ended (no timeout, D-L13), then what it learned of its drive
/// is kept, and its queued and refused scans go back to the coordinator. A retiring lane stays in the registry until it has
/// ended, so a group on its drive waits for it (admission, `assign_lanes`).
///
/// Each lane's end is a `lane.retire` span: how long it was waited for, and the scans it gave back. The wait is parked (it
/// waits on the lane by design), so it is not taken for a stall.
fn finish_retired(weak: &Weak<Lanes>, retiring: Vec<Lane>) {
    for lane in retiring {
        let span = pg_span::pg_span!(
            tracing::Level::INFO,
            "lane.retire",
            lane = lane.inner.number,
            waited_ms = tracing::field::Empty,
            moved = tracing::field::Empty
        );
        let _retire = span.enter();
        let began = Instant::now();
        {
            let _parked = pg_span::parked_for("lane_retire");
            lane.service.stop();
        }
        set_field(&span, "waited_ms", ms(began.elapsed()));
        // What the lane learned of its drive is kept for the next lane on it.
        lane.inner.save_profiles();
        let moved = lane.inner.take_scans();
        set_field(&span, "moved", count_u64(moved.len()));
        lane.inner.shared.tally.lane_retired(lane.inner.number);
        lane.inner.shared.forget_lane(lane.inner.number);
        tracing::info!(lane = lane.inner.number, "lane retired");
        if let Some(lanes) = weak.upgrade() {
            let mut reg = lanes.registry();
            reg.unjoined.forget(&lane.inner.number);
            reg.retiring.retain(|kept| kept.inner.number != lane.inner.number);
            for path in moved {
                if !reg.scans.contains(&path) {
                    reg.scans.push_back(path);
                }
            }
            // Under the registry lock, as for a probe's answer: whoever sees the lane gone also sees the wake.
            lanes.wake_coordinator("retired");
        }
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
/// (`due`: a retry is ahead; `retry`: after a failed round; `wake`: only a wake ends it), and the round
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
        lanes.count_round();
        drop(lanes);
    }
}

/// The Upgrade's thread: runs the version recomputes' batches (`Catalog::run_upgrades`, BOUNDED_MEMORY_PLAN 2.5) while a step is
/// due, and looks again every [`UPGRADE_RECHECK`] otherwise. It takes no lane: a pass whose list waits for a step is skipped
/// for the run (the catalog's `Error::UpgradePending`, D32, read through `skip_while_upgrading`) until the step lands. A run
/// another instance holds, or one that errs, is tried again at the next look. The catalog is opened once and kept, as the
/// other jobs keep theirs.
///
/// The lanes and the crop thread are woken once the last step a pass waits for has landed, whoever landed it: in this run, or
/// in another instance's while this one found the lease held. The lane totals' count comes after, and nothing waits for it.
fn run_upgrades(weak: &Weak<Lanes>, waker: &Waker<'_>) {
    let mut catalog: Option<Catalog> = None;
    // The open's failure last told: one that repeats at each look is told once, until it changes or the open succeeds.
    let mut told: Option<String> = None;
    // Whether passes were skipped for a step that was due and have not been woken since. Kept from look to look: the step may
    // land in another instance's run.
    let mut passes_wait = false;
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
                    set_field(&look, "outcome", "open_failed");
                }
            }
        }
        if let Some(open) = &catalog {
            // The passes a due step gated were skipped (not failed): once those steps have landed, the lanes and the crop
            // thread are woken to run them. A failed check of what is due counts as due (a wake is cheap).
            let due = open.upgrade_due().unwrap_or(true);
            passes_wait |= open.passes_wait_for_upgrade().unwrap_or(true);
            set_field(&look, "due", due);
            // The Upgrade's phase is shown while a step is due: it ends when the run returns (done, busy, stopped or failed).
            let shown = due.then(|| lanes.upgrade_ctl.begin(PassPhase::Upgrade, 0));
            let run = open.run_upgrades_telling(&|| waker.quitting(), &mut || {
                if std::mem::take(&mut passes_wait) {
                    lanes.wake_all(false, "upgraded");
                    lanes.wake_cropper("upgraded");
                }
            });
            drop(shown);
            let outcome = match &run {
                Ok(pg_catalog::Progress::Done) => "done",
                Ok(pg_catalog::Progress::Busy) => "busy",
                Ok(pg_catalog::Progress::Stopped) => "stopped",
                Ok(_) => "batch",
                Err(_) => "failed",
            };
            set_field(&look, "outcome", outcome);
            if let Err(error) = run {
                tracing::warn!(error = %error, "the catalog's upgrade stopped; it is tried again at the next look");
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
                set_field(&span, "waited_ms", ms(began.elapsed()));
                set_field(&span, "busy", busy);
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
                set_field(&span, "waited_ms", ms(began.elapsed()));
                set_field(&span, "busy", busy);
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
            let folders = catalog.adopt_hidden_folders().map_err(|e| error_text(&e))?;
            if folders > 0 {
                tracing::info!(folders, "coord.adopt: hidden folders given a removal marker");
            }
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
            self.hidden_set().put(park_key(path));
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
    /// removed with the app closed, and what was removed before the cache was open. Whether it succeeded; a failure is said,
    /// and the sweep is tried again at the recheck. While the cache is being opened the sweep is owed, and nothing is said.
    fn startup_sweep(&self, conn: &mut Option<Catalog>) -> bool {
        if self.shared.thumbs.is_opening() {
            return false;
        }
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
    /// (`parked_ms`; the park itself is the `lane.park` span inside), the files it hid (`items`), and how it ended
    /// (`outcome`).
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
        let outcome = match &hidden {
            Ok(true) => "hidden",
            Ok(false) => "stopped",
            Err(_) => "failed",
        };
        set_field(&span, "outcome", outcome);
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
        set_field(span, "parked_ms", ms(parking.elapsed()));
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
        span.items(hidden.map_err(|e| error_text(&e))?);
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
    use std::sync::atomic::Ordering;

    use pg_jobs::events::Bus;
    use pg_jobs_testkit::{Call, Quiet, RecordingSink};
    use pg_model::features::Features;
    use pg_model::name::Name;
    use pg_model::size::ThumbHeight;
    use pg_platform::drive::{DiskId, Drive, DriveKey, Kind};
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
        // A lane's set is the volumes of its roots (D18): no lane reads every volume.
        let sets = [VolumeSet::Only(vec![1, 3]), VolumeSet::Only(vec![7]), VolumeSet::Only(vec![7, 9])];
        assert_eq!(lanes_with(&sets, &volumes(&[7])), vec![1, 2], "the lanes whose roots are on 7");
        assert_eq!(lanes_with(&sets, &volumes(&[3])), vec![0]);
        assert_eq!(lanes_with(&sets, &volumes(&[9])), vec![2], "only the lane with a root on 9 reads 9");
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

    /// An answer that can't tell the drive.
    fn unknown() -> Place {
        Place::Unknown { error: "no answer".into() }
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
        assert_eq!(probe.due(), None, "a good answer has no time to wake for");
        assert!(
            !probe.wanted(&before.fingerprint(&photos()), much_later, false),
            "and the answer is not asked again by time, not a day later either"
        );
        assert_eq!(Probe::default().due(), None, "a root with nothing to probe has no time either");
    }

    /// A probe has no deadline (D-L2): one that runs for any time has no time to wake for, and the root is not asked again
    /// while it runs, however long it has been running. Only its end (an answer or an error) wakes the coordinator.
    #[test]
    fn a_running_probe_has_no_deadline_and_no_time_to_wake_for() {
        let now = Instant::now();
        let before = table(&["E:"], "g1");
        let probe = Probe {
            running: Some(now),
            retry_at: Some(now.checked_sub(Duration::from_secs(1)).expect("an instant a second back")),
            ..Probe::default()
        };
        let forever = now + Duration::from_secs(24 * 3600);
        assert!(!probe.wanted(&before.fingerprint(&photos()), forever, false), "a probe that runs is not asked again");
        assert_eq!(probe.due(), None, "no deadline to wait for, and a retry is not due while a probe runs");
    }

    #[test]
    fn a_broken_answer_backs_off_and_a_good_one_resets_the_count() {
        let now = Instant::now();
        let root = photos();
        let mounted = table(&["E:"], "g1");
        let mut probe = Probe { running: Some(now), ..Probe::default() };
        let broken = Probed { place: unknown(), stamp: mounted.fingerprint(&root) };
        assert_eq!(probe.answered(broken, true, now, now), Taken::Current);
        assert_eq!(probe.attempts, 1);
        assert_eq!(probe.retry_at, Some(now + Duration::from_secs(5)), "the first broken answer waits the base");
        assert_eq!(probe.due(), Some(now + Duration::from_secs(5)), "and the coordinator wakes for the retry");
        assert!(!probe.wanted(&mounted.fingerprint(&root), now, false), "not before the retry is due");
        assert!(probe.wanted(&mounted.fingerprint(&root), now + Duration::from_secs(5), false), "due: asked again");

        probe.running = Some(now);
        assert_eq!(
            probe.answered(Probed { place: unknown(), stamp: mounted.fingerprint(&root) }, true, now, now),
            Taken::Current
        );
        assert_eq!(probe.retry_at, Some(now + Duration::from_secs(10)), "each broken answer in a row doubles the wait");

        probe.running = Some(now);
        assert_eq!(
            probe.answered(
                Probed { place: Place::Unplugged, stamp: MountTable::empty(PathRules::Windows).fingerprint(&root) },
                false,
                now,
                now,
            ),
            Taken::Current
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
        assert_eq!(
            probe.answered(
                Probed { place: Place::Unplugged, stamp: fp.clone() },
                false,
                now,
                now + Duration::from_secs(2)
            ),
            Taken::Current
        );
        assert_eq!(probe.stale, Some(mark), "a probe that began before the change may have read the table before it");
        probe.running = Some(mark + Duration::from_millis(1));
        assert_eq!(
            probe.answered(
                Probed { place: Place::Unplugged, stamp: fp.clone() },
                false,
                mark + Duration::from_millis(1),
                now + Duration::from_secs(3),
            ),
            Taken::Current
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
        assert_eq!(
            probe.answered(Probed { place: Place::Unplugged, stamp: fp.clone() }, false, now, now),
            Taken::Current
        );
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

    /// A probe whose start is not the one running now is dropped: a later probe has begun, and its answer is the one kept. A
    /// dropped answer counts for nothing, and the probe that runs is still running.
    #[test]
    fn an_answer_of_a_probe_no_longer_running_is_dropped() {
        let now = Instant::now();
        let mounted = table(&["E:"], "g1");
        let fp = mounted.fingerprint(&photos());
        let mut probe = Probe { running: Some(now), ..Probe::default() };
        let older = Probed { place: unknown(), stamp: fp.clone() };
        let second_back = now.checked_sub(Duration::from_secs(1)).expect("an instant a second back");
        assert_eq!(probe.answered(older, true, second_back, now), Taken::Superseded);
        assert_eq!(probe.place(), None, "no answer kept");
        assert_eq!(
            (probe.running, probe.attempts, probe.retry_at),
            (Some(now), 0, None),
            "the probe that runs still runs"
        );
        let current = Probed { place: Place::Unplugged, stamp: fp };
        assert_eq!(probe.answered(current, false, now, now), Taken::Current);
        assert_eq!(probe.place(), Some(Place::Unplugged));
    }

    /// A folder gone from a mounted volume is a broken answer (D-L19): it is shown with its reason and retried after the
    /// backoff, as an error is (D-L4). An unplugged volume is not retried by time: its event brings it back.
    #[test]
    fn a_folder_missing_answer_is_retried_and_an_unplugged_one_is_not() {
        let now = Instant::now();
        let mounted = table(&["E:"], "g1");
        let fp = mounted.fingerprint(&photos());
        let mut probe = Probe { running: Some(now), ..Probe::default() };
        let missing = Place::FolderMissing {
            reason: RefusedReason::Unreadable { fact: pg_model::refusal::Fact::Folder, error: "not found".into() },
        };
        assert_eq!(
            probe.answered(Probed { place: missing.clone(), stamp: fp.clone() }, true, now, now),
            Taken::Current
        );
        assert_eq!(probe.retry_at, Some(now + Duration::from_secs(5)), "retried after the base backoff");
        assert_eq!(probe.place(), Some(missing.clone()), "and shown with its reason");
        probe.recorded = missing.refusal().cloned();
        probe.running = Some(now);
        assert_eq!(
            probe.answered(Probed { place: missing.clone(), stamp: fp.clone() }, true, now, now),
            Taken::Current
        );
        assert_eq!(probe.recorded.as_ref(), missing.refusal(), "the same refusal again is the one the ledger has");
        probe.running = Some(now);
        let opaque = Place::Unsupported { reason: RefusedReason::OpaqueDisk };
        assert_eq!(probe.answered(Probed { place: opaque, stamp: fp.clone() }, false, now, now), Taken::Current);
        assert_eq!(probe.recorded, None, "another refusal is recorded anew");
        assert_eq!(probe.retry_at, None, "and a drive no lane reads is not retried by time");
        probe.recorded = missing.refusal().cloned();
        probe.running = Some(now);
        assert_eq!(probe.answered(Probed { place: Place::Unplugged, stamp: fp }, false, now, now), Taken::Current);
        assert_eq!(probe.retry_at, None, "an unplugged volume is not retried by time");
        assert_eq!(probe.recorded, None, "and an answer that is no refusal clears the ledger's mark");
    }

    fn shape(lanes: &[&[&str]]) -> PlanShape {
        PlanShape {
            lanes: lanes
                .iter()
                .map(|roots| (roots.iter().map(|root| (*root).to_string()).collect(), "All".to_string()))
                .collect(),
        }
    }

    /// The plan's change is named: roots that came or went, the same roots grouped otherwise, and the same lanes with other
    /// volumes; no change, no record. An unknown root is no change of lanes at all (D-L1).
    #[test]
    fn a_plan_change_is_named_by_what_changed() {
        let one = shape(&[&["a", "b"]]);
        assert_eq!(plan_change(&one, &one), None);
        assert_eq!(plan_change(&shape(&[&["a"]]), &shape(&[&["a"], &["b"]])), Some("roots_joined"));
        assert_eq!(plan_change(&shape(&[&["a"], &["b"]]), &shape(&[&["a"]])), Some("roots_left"));
        assert_eq!(plan_change(&shape(&[&["a"]]), &shape(&[&["b"]])), Some("roots_changed"));
        assert_eq!(plan_change(&shape(&[&["a", "b"]]), &shape(&[&["a"], &["b"]])), Some("drives_changed"));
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
        /// A folder whose next ask of its drive panics (once).
        panic: Mutex<Option<&'static str>>,
    }

    /// The drive key of the given disks (`DiskId::Identity`), as the fake drives report it.
    fn disks(of: &[u64]) -> DriveKey {
        DriveKey::Disks(of.iter().map(|disk| DiskId::Identity(*disk)).collect())
    }

    impl Fake {
        fn new(drives: &[(&'static str, DriveKey)]) -> Fake {
            Fake { drives: Mutex::new(drives.to_vec()), slow: Mutex::new(None), panic: Mutex::new(None) }
        }

        /// The next ask of `folder`'s drive panics, once.
        fn panic_once(&self, folder: &'static str) {
            *self.panic.lock().unwrap_or_else(PoisonError::into_inner) = Some(folder);
        }

        /// Puts `folder` on the drive of `key` from now on.
        fn set_key(&self, folder: &str, key: DriveKey) {
            for (name, current) in self.drives.lock().unwrap_or_else(PoisonError::into_inner).iter_mut() {
                if *name == folder {
                    *current = key.clone();
                }
            }
        }

        /// Puts `folder` on drive `disk` from now on.
        fn move_to(&self, folder: &str, disk: u64) {
            self.set_key(folder, disks(&[disk]));
        }

        /// The next ask of `folder`'s drive waits `delay`, then answers healthily (`answers`) or fails.
        fn slow_once(&self, folder: &'static str, delay: Duration, answers: bool) {
            *self.slow.lock().unwrap_or_else(PoisonError::into_inner) = Some((folder, delay, answers));
        }
    }

    /// The panic `panic_once` asks for: the probe thread panics here, as a real probe's drive call would. It is its own fn,
    /// so the drive lookup that returns a `Result` holds no panic of its own.
    fn injected_probe_panic(folder: &str) -> ! {
        panic!("the drive probe of {folder} panicked");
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
            let panics_now = {
                let mut panic = self.panic.lock().unwrap_or_else(PoisonError::into_inner);
                if panic.as_ref().is_some_and(|folder| *folder == name) { panic.take() } else { None }
            };
            if panics_now.is_some() {
                injected_probe_panic(&name);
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
        catalog_path: PathBuf,
        a: Location,
        b: Location,
        /// What the job told the inbox.
        sink: Arc<RecordingSink>,
        _quiet: Quiet<pg_thumbcache::Event>,
    }

    impl Job {
        /// A job over the folders `a` and `b` of a run folder `prefix`, their drives as `drives` says (folder, disk).
        fn new(prefix: &str, drives: &[(&'static str, u64)]) -> Job {
            let keys: Vec<(&'static str, DriveKey)> =
                drives.iter().map(|(folder, disk)| (*folder, disks(&[*disk]))).collect();
            Job::with_keys(prefix, &keys)
        }

        /// A job like [`Job::new`], with each folder's drive key (a folder on two disks, or on none) given whole.
        fn with_keys(prefix: &str, drives: &[(&'static str, DriveKey)]) -> Job {
            Job::build(prefix, drives, &[], 0, &[])
        }

        /// The job's runner over `drives`, with the catalog's pause record holding `paused_rows` (their text, as the catalog
        /// stores them) before the run starts, and the first `failing_loads` reads of the record refused (`paused_load_refused`).
        /// The folders in `unknown` are roots too, before the run starts, with no drive the fake drives know.
        fn build(
            prefix: &str,
            drives: &[(&'static str, DriveKey)],
            paused_rows: &[String],
            failing_loads: usize,
            unknown: &[&str],
        ) -> Job {
            let dir = pg_testkit::run_folder("scratch_library", prefix).expect("a run folder");
            std::fs::create_dir_all(dir.join("a")).expect("folder a");
            std::fs::create_dir_all(dir.join("b")).expect("folder b");
            let catalog_path = dir.join("catalog.sqlite");
            let mut catalog = Catalog::prepare(&catalog_path, crate::versions(), PATH_RULES).expect("a catalog");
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
            // Only the folders the test gives a drive (or names in `unknown`) are roots: a root with no drive fails closed.
            // They are roots before the first round, which starts with the run.
            for (folder, location) in [("a", &a), ("b", &b)] {
                if drives.iter().any(|(name, _)| *name == folder) || unknown.contains(&folder) {
                    assert!(catalog.add_root(location).expect("a root"));
                }
            }
            for row in paused_rows {
                catalog.set_disk_paused(row, true).expect("a pause row");
            }
            refuse_paused_loads(&catalog_path, failing_loads);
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
            let sink = RecordingSink::new();
            let runner = Runner::start_with_drives(
                catalog_path.clone(),
                Arc::new(cache),
                heights,
                FeatureCell::new(Features::ALL),
                Arc::new(Bus::new(64)),
                sink.clone(),
                (drives, mounts),
                RunnerConfig::default(),
            )
            .expect("a runner");
            Job { runner, drives: fake, writer, base, catalog_path, a, b, sink, _quiet: quiet }
        }

        fn lanes(&self) -> Arc<Lanes> {
            self.runner.lanes.clone()
        }

        /// The volume of the folders, offline: the table the system's volume is not in.
        fn away(&self) {
            assert!(self.writer.set(MountTable::empty(PATH_RULES)).differs, "the volume goes away");
        }

        /// The job's table again.
        fn back(&self) {
            assert!(self.writer.set(self.base.clone()).differs, "the volume comes back");
        }

        fn stop(self) {
            assert!(self.runner.stop(WAIT), "the job stops");
        }
    }

    /// A job dropped without `stop` (a test that fails first) still stops its lanes: a lane's thread is joined when its
    /// service is dropped, and that join waits for the lane's round, which only a stop ends.
    impl Drop for Job {
        fn drop(&mut self) {
            if !self.runner.stop(WAIT) {
                tracing::warn!("the job did not stop within its wait; its lanes may still be running");
            }
        }
    }

    fn probes_asked(lanes: &Lanes) -> u64 {
        lanes.counts.probes_asked.get()
    }

    fn rounds_done(lanes: &Lanes) -> u64 {
        lanes.counts.rounds_done.get()
    }

    /// Refuses the next `times` threads that would end a retired lane (`usize::MAX`: every one).
    fn refuse_retire_threads(lanes: &Lanes, times: usize) {
        *lanes.counts.retire_spawn_failures.lock().unwrap_or_else(PoisonError::into_inner) = times;
    }

    /// Refuses the next `times` loads of the pause record of the catalog at `path`.
    fn refuse_paused_loads(path: &Path, times: usize) {
        PAUSED_LOAD_REFUSALS.lock().unwrap_or_else(PoisonError::into_inner).put(path.to_path_buf(), times);
    }

    /// Whether a probe runs now.
    fn probing(lanes: &Lanes) -> bool {
        lanes.registry().probes.values().any(|probe| probe.running.is_some())
    }

    /// Whether a retired lane is being ended now, by a thread that nothing of the test's holds back: one with a thread (not
    /// left unjoined), while the test holds no round (a held one can keep a retired lane from ending).
    fn ending(lanes: &Lanes) -> bool {
        if lanes.shared.parks.parked(TEST_ROUND).is_some() {
            return false;
        }
        let reg = lanes.registry();
        reg.retiring.iter().any(|lane| !reg.unjoined.contains(&lane.inner.number))
    }

    /// Waits until the coordinator has no round left to run: every wake was taken and its round has ended, no probe runs, no
    /// retired lane is being ended, and its rounds have not moved for `QUIET`. The rounds alone do not say it: on a loaded
    /// machine the round a test has just woken may not have started within `QUIET`.
    fn settle(lanes: &Lanes) {
        let idle = || lanes.coordinator.get().is_some_and(|service| service.is_idle());
        let mut seen = rounds_done(lanes);
        let mut quiet_since = Instant::now();
        pg_testkit::wait_until(
            WAIT,
            || "the coordinator to settle",
            || {
                let rounds = rounds_done(lanes);
                // `idle` is read last: a probe or a retirement seen over has already asked for its wake.
                if rounds != seen || probing(lanes) || ending(lanes) || !idle() {
                    seen = rounds;
                    quiet_since = Instant::now();
                    // A busy look never ends the wait, however long the poll's sleep takes before the next one.
                    return false;
                }
                quiet_since.elapsed() >= QUIET
            },
        );
    }

    /// One wake of the coordinator (`wake`), and the rounds it runs until it is quiet again.
    fn round(lanes: &Lanes, wake: impl FnOnce(&Lanes)) {
        wake(lanes);
        settle(lanes);
    }

    /// The park that keeps the job's one lane from a round of its own while a test holds its round.
    const TEST_ROUND: &str = "a test's round";

    /// Takes the round of `lane`, the job's only lane: it is in a round until the returned one drops, and its own thread
    /// starts none until [`let_go`]. The lane's thread is first seen waiting at its next round's admission, which the park
    /// blocks, so a round it was in (a new lane has its first at once) is over and reported. Taken without that, the test's
    /// round could run beside the lane's own, whose end would release what the test's round is to hold.
    fn take_round<'a>(lanes: &Lanes, lane: &'a Lane) -> pg_jobs::control::Round<'a> {
        let before = lanes.shared.hooks.parked_rounds();
        lanes.shared.parks.park(TEST_ROUND, Volumes { volumes: BTreeSet::new(), all: true });
        lane.service.wake_by("test");
        pg_testkit::wait_until(
            WAIT,
            || {
                format!(
                    "the lane to wait for its next round (in a round: {}, idle: {}, running: {})",
                    lane.inner.ctl.in_round(),
                    lane.service.is_idle(),
                    lane.service.is_running()
                )
            },
            || lanes.shared.hooks.parked_rounds() > before,
        );
        lane.inner.ctl.begin_round(&|| false, &|| false).expect("the lane's round")
    }

    /// Lets the lanes have rounds of their own again, after [`take_round`].
    fn let_go(lanes: &Lanes) {
        lanes.release_parks(TEST_ROUND);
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

    /// A folder added and asked for while the coordinator's round runs is walked (section 2): the round takes the requests
    /// before it reads the roots, so a request it holds is never for a root it did not read. Here the folder is added, then
    /// its scan is asked for, between the two reads: a round that read the roots first would hold the request without its
    /// root, and drop it as a folder that is not in the library.
    #[test]
    fn a_scan_asked_for_between_a_rounds_two_reads_is_routed_not_dropped() {
        let job = Job::new("coord-added-between", &[("a", 1), ("b", 1)]);
        let lanes = job.lanes();
        remove_root(&job, &job.b);
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        assert!(lane_of(&lanes, &job.b).is_none(), "b is not in the library");
        let walked = Arc::new(Mutex::new(Vec::new()));
        let seen = walked.clone();
        lanes.shared.hooks.on_pop(move |path| seen.lock().unwrap_or_else(PoisonError::into_inner).push(path.clone()));
        let once = std::sync::atomic::AtomicBool::new(true);
        let (asked, catalog_path, b) = (Arc::downgrade(&lanes), job.catalog_path.clone(), job.b.clone());
        lanes.shared.hooks.on_route(move || {
            if once.swap(false, Ordering::SeqCst) {
                let catalog = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).expect("a catalog");
                assert!(catalog.add_root(&b).expect("the root is added"), "the root was not there");
                asked.upgrade().expect("the job runs").request_scans(vec![b.clone()]);
            }
        });
        round(&lanes, |lanes| lanes.wake_coordinator("test"));
        assert!(lane_of(&lanes, &job.b).is_some(), "b has a lane");
        assert!(lanes.unrouted(true), "its scan waits for nothing");
        pg_testkit::wait_until(
            WAIT,
            || "b to be walked",
            || walked.lock().unwrap_or_else(PoisonError::into_inner).contains(&job.b),
        );
        job.stop();
    }

    /// A folder asked for that is under no library root is dropped: it was removed, so nothing waits for it.
    #[test]
    fn a_scan_of_a_folder_in_no_root_is_dropped() {
        let job = Job::new("coord-no-root", &[("a", 1)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone(), job.b.clone()]));
        assert!(lane_of(&lanes, &job.b).is_none(), "b is not in the library");
        assert!(lanes.unrouted(true), "its request is dropped, not kept for later");
        assert!(lanes.all().iter().all(|lane| !lane.inner.scans().contains(&job.b)), "and no lane has it");
        job.stop();
    }

    /// The sweep of the cache's orphans that can't read the catalog (section 10, D12): it is said as its own state, not as a
    /// folder that couldn't be removed, and drops nothing. The next one, as the recheck runs it, drops the orphans and
    /// clears the state.
    #[test]
    fn a_failed_sweep_is_said_as_the_caches_and_the_next_one_clears_it() {
        let job = Job::new("coord-sweep", &[("a", 1)]);
        let lanes = job.lanes();
        // The job's own sweep, at its start, is over.
        let swept = Call::Resolve(Trigger::Op(Op::Sweep));
        pg_testkit::wait_until(WAIT, || "the startup sweep", || job.sink.calls().contains(&swept));
        settle(&lanes);
        let catalog = Catalog::open(&job.catalog_path, PATH_RULES, Role::Removal).expect("a catalog");
        pg_catalog::fixture::state::file_ids_given_to(&catalog, 7).expect("the ids given out");
        let (gone, height) = (FileId::new(7), ThumbHeight::of::<64>());
        let source = pg_thumbcache::Source { mtime: 1, turns: pg_model::turns::Turns::NONE, content_gen: 1 };
        let thumb = pg_thumbcache::Thumb { file_id: gone, height, source, data: vec![0; 10] };
        assert!(lanes.shared.thumbs.put_batch(&mut vec![thumb], None).expect("the orphan is stored"));
        // The notices of the setup are cleared: only the sweep's are checked below. The take is the effect (the calls
        // leave the sink); the calls it returns are not needed.
        drop(job.sink.take());

        pg_catalog::fixture::state::break_view(&catalog, "thumb_file_ids").expect("the view is broken");
        let mut conn = Some(catalog);
        assert!(!lanes.startup_sweep(&mut conn), "the sweep is still owed");
        let posted = job.sink.posted();
        assert!(matches!(&posted[..], [Notice::CacheNotSwept { .. }]), "{posted:?}");
        assert!(lanes.shared.thumbs.entries_at(height, &[gone]).expect("the entry")[0].is_some(), "nothing dropped");
        // The notices of the failed sweep are cleared: the repeat's are checked below. As above, the take is the effect.
        drop(job.sink.take());

        pg_catalog::fixture::state::mend_view(conn.as_ref().expect("the connection is kept"), "thumb_file_ids")
            .expect("the view is mended");
        assert!(lanes.startup_sweep(&mut conn));
        assert_eq!(job.sink.take(), [swept]);
        assert_eq!(
            lanes.shared.thumbs.entries_at(height, &[gone]).expect("the entry"),
            [None],
            "the orphan is dropped"
        );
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

    /// A probe has no deadline (D-L2): a slow answer holds its root unlaned until it comes, and the root is not asked again
    /// while its probe runs. The answer then forms the lane.
    #[test]
    fn a_slow_probe_holds_its_root_until_it_answers_and_is_not_asked_again() {
        let job = Job::new("coord-slow", &[("a", 1)]);
        let lanes = job.lanes();
        job.drives.slow_once("a", Duration::from_millis(1500), true);
        lanes.request_scans(vec![job.a.clone()]);
        pg_testkit::wait_until(WAIT, || "the probe to start", || probing(&lanes));
        let asked = probes_asked(&lanes);
        std::thread::sleep(Duration::from_millis(500));
        assert!(lanes.all().is_empty(), "while the probe runs its root has no lane");
        assert!(!lanes.unrouted(true), "and its scan is held");
        assert_eq!(probes_asked(&lanes), asked, "and it is not asked again while it runs");
        let row = row_of(&lanes, &job.a).expect("its row");
        assert!(
            matches!(row.why, Unlaned::Asking { since } if since >= Duration::from_millis(400)),
            "the row says how long its drive has been asked: {row:?}"
        );
        pg_testkit::wait_until(WAIT, || "the probe's answer", || !probing(&lanes));
        settle(&lanes);
        assert_eq!(lanes.all().len(), 1, "the answer forms the lane");
        assert_eq!(row_of(&lanes, &job.a), None, "and the row goes with it");
        job.stop();
    }

    /// An error answer is a broken answer (D-L4): the root is retried after the backoff, and a later good answer forms the lane.
    #[test]
    fn a_failed_probe_is_retried_after_the_backoff_and_a_good_answer_forms_the_lane() {
        let job = Job::new("coord-failed", &[("a", 1)]);
        let lanes = job.lanes();
        job.drives.slow_once("a", Duration::from_millis(200), false);
        lanes.request_scans(vec![job.a.clone()]);
        pg_testkit::wait_until(
            WAIT,
            || "the failed answer",
            || lanes.registry().probes.values().any(|p| p.attempts == 1 && p.running.is_none()),
        );
        {
            let reg = lanes.registry();
            let probe = probe_of(&reg, &job.a);
            assert!(probe.retry_at.is_some(), "the broken answer backs off");
        }
        assert!(lanes.all().is_empty(), "and its root has no lane meanwhile");
        assert_eq!(
            row_of(&lanes, &job.a).map(|row| row.why),
            Some(Unlaned::Unknown { error: "the drive did not answer".into() }),
            "its row has the drive's error"
        );
        // The backed-off retry asks again, and the drive answers now.
        pg_testkit::wait_until(
            WAIT,
            || "the retry's answer",
            || lanes.registry().probes.values().all(|p| p.attempts == 0 && p.running.is_none()),
        );
        settle(&lanes);
        assert_eq!(lanes.all().len(), 1, "the good answer forms the lane");
        job.stop();
    }

    /// A panicking probe is an error answer (D-L15): its root has no lane and is retried after the backoff, and a later good
    /// answer forms the lane. The panic does not take the coordinator down.
    #[test]
    fn a_panicking_probe_gives_an_error_answer_and_is_retried() {
        let job = Job::new("coord-panicked", &[("a", 1)]);
        let lanes = job.lanes();
        job.drives.panic_once("a");
        lanes.request_scans(vec![job.a.clone()]);
        pg_testkit::wait_until(
            WAIT,
            || "the panic's answer",
            || lanes.registry().probes.values().any(|p| p.attempts == 1 && p.running.is_none()),
        );
        {
            let reg = lanes.registry();
            assert!(probe_of(&reg, &job.a).retry_at.is_some(), "the panic is a broken answer, which backs off");
        }
        assert!(lanes.all().is_empty(), "and its root has no lane meanwhile");
        pg_testkit::wait_until(
            WAIT,
            || "the retry's answer",
            || lanes.registry().probes.values().all(|p| p.attempts == 0 && p.running.is_none()),
        );
        settle(&lanes);
        assert_eq!(lanes.all().len(), 1, "the good answer forms the lane");
        job.stop();
    }

    /// A probe that never returns (a dead drive's call) holds only its own root: that root has no lane, is never asked again
    /// while its probe runs, and the other roots run.
    #[test]
    fn a_probe_that_never_returns_holds_only_its_root() {
        let job = Job::new("coord-blocked", &[("a", 1), ("b", 2)]);
        let lanes = job.lanes();
        job.drives.slow_once("a", Duration::from_secs(3600), true);
        lanes.request_scans(vec![job.a.clone(), job.b.clone()]);
        pg_testkit::wait_until(WAIT, || "b's lane", || lanes.all().len() == 1);
        let asked = probes_asked(&lanes);
        lanes.mounts_changed();
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(probes_asked(&lanes), asked, "the blocked root is not asked again");
        let all = lanes.all();
        assert_eq!(all.len(), 1, "only b has a lane");
        assert_eq!(all[0].roots, vec![job.b.clone()]);
        job.stop();
    }

    #[test]
    fn a_slow_probe_does_not_collapse_a_lane_that_reads_non_resumably() {
        let job = Job::new("coord-full-read", &[("a", 1), ("b", 2)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone(), job.b.clone()]));
        let all = lanes.all();
        assert_eq!(all.len(), 2, "two drives: two lanes");
        // The first lane's root is slow to answer; the second lane reads its volume non-resumably.
        let (slow, reading) = (all[0].clone(), all[1].clone());
        // The reading lane is in a round, as a lane in a read is (`take_round`, once both lanes are done with their first).
        pg_testkit::wait_until(
            WAIT,
            || "the lanes to rest",
            || all.iter().all(|lane| lane.service.is_idle() && !lane.inner.ctl.in_round()),
        );
        let round_held = take_round(&lanes, &reading);
        reading.inner.set_full_read(Some(reading.roots[0].volume()));
        let folder: &'static str = if slow.roots[0] == job.a { "a" } else { "b" };
        job.drives.slow_once(folder, Duration::from_millis(1500), true);
        lanes.request_scans(vec![slow.roots[0].clone()]);
        pg_testkit::wait_until(WAIT, || "the probe to start", || probing(&lanes));
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(lanes.all().len(), 2, "while the probe runs nothing collapsed");
        assert!(!reading.inner.ctl.stop_requested(), "and the reading lane was not stopped");
        settle(&lanes);
        assert_eq!(lanes.all().len(), 2, "the probe's healthy answer keeps both lanes");
        assert!(lanes.all().iter().any(|lane| lane.inner.number == reading.inner.number), "the reading lane stays");
        assert!(!reading.inner.ctl.stop_requested(), "and is never stopped");
        reading.inner.set_full_read(None);
        drop(round_held);
        let_go(&lanes);
        job.stop();
    }

    #[test]
    fn a_retired_lane_in_a_non_resumable_read_is_not_stopped() {
        let job = Job::new("coord-retire", &[("a", 1)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        let lane = lanes.all().remove(0);
        // In a round, as a lane in a read is. It also ends what routing the walk asked of the lane: a stop, which stays asked
        // until the lane's next round begins.
        let round_held = take_round(&lanes, &lane);
        lane.inner.set_full_read(Some(lane.roots[0].volume()));
        assert!(lanes.retire(vec![lane.clone()]), "the retired lane gets a thread that ends it");
        assert!(!lane.inner.ctl.stop_requested(), "a read is not restarted by its retirement");
        lane.inner.set_full_read(None);
        drop(round_held);
        let_go(&lanes);
        job.stop();
    }

    /// The disks a lane claims, as a set.
    fn claims(lane: &Lane) -> BTreeSet<DiskId> {
        disks_of(&lane.key)
    }

    /// The lane that has `root`, if one does.
    fn lane_of(lanes: &Lanes, root: &Location) -> Option<Lane> {
        lanes.all().into_iter().find(|lane| lane.roots.contains(root))
    }

    /// The row of `root`, if it has one: a folder no lane reads (`Registry::unlaned`).
    fn row_of(lanes: &Lanes, root: &Location) -> Option<UnlanedRoot> {
        lanes.unlaned().into_iter().find(|row| &row.folder == root)
    }

    /// The folder ledger's rows: each refused folder, with its error.
    fn refused_folders(job: &Job) -> Vec<(Location, Option<String>)> {
        let catalog = Catalog::open(&job.catalog_path, PATH_RULES, Role::Keeper).expect("a catalog");
        let rows = catalog.failed_folders(10).expect("the ledger");
        rows.into_iter().map(|row| (row.location, Some(row.error))).collect()
    }

    /// A folder missing from its mounted volume (D-L19): no lane, a row with the reason, a row in the folder ledger, and a job
    /// that goes quiet with its walk asked for. The volume's other folder keeps its lane. The folder back, the walk asked for
    /// is done on the lane.
    #[test]
    fn a_missing_folder_is_in_the_ledger_and_its_walk_does_not_keep_the_job_busy() {
        let job = Job::new("coord-missing", &[("a", 1), ("b", 1)]);
        let lanes = job.lanes();
        let gone = job.catalog_path.with_file_name("b");
        std::fs::remove_dir(&gone).expect("folder b goes");
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone(), job.b.clone()]));
        let lane = lanes.all().remove(0);
        assert_eq!(lane.roots, vec![job.a.clone()], "the other folder of the volume has the lane");
        let Some(Unlaned::FolderMissing { reason }) = row_of(&lanes, &job.b).map(|row| row.why) else {
            panic!("b's row says its folder is missing: {:?}", lanes.unlaned());
        };
        assert_eq!(
            refused_folders(&job).into_iter().find(|(folder, _)| *folder == job.b),
            Some((job.b.clone(), Some(reason.to_string()))),
            "the ledger has the same refusal"
        );
        assert!(lanes.unrouted(true), "b's walk waits apart, and is not work the job owes");
        assert!(lanes.registry().unread.contains(&job.b), "it is kept for when the folder is back");
        #[expect(
            clippy::create_dir,
            reason = "the folder was removed above, so the create makes it new: create_dir_all would accept one still there"
        )]
        std::fs::create_dir(&gone).expect("folder b is back");
        round(&lanes, |lanes| lanes.request_scans(vec![job.b.clone()]));
        pg_testkit::wait_until(WAIT, || "b to join the lane", || lane_of(&lanes, &job.b).is_some());
        settle(&lanes);
        assert_eq!(lanes.all().len(), 1, "on the same drive, so the same lane");
        assert!(lanes.registry().unread.is_empty(), "its walk went to the lane");
        assert_eq!(row_of(&lanes, &job.b), None, "and its row went");
        job.stop();
    }

    /// D-L28a: a root whose drive became one no lane reads is refused as a missing folder is: a row with the reason, a row in the
    /// folder ledger, and a job that goes quiet with its walk asked for. It is not asked again by time, only when it is asked
    /// for, and a drive that is read again gives it its lane.
    #[test]
    fn a_root_on_an_unsupported_drive_is_refused_into_the_ledger_and_does_not_keep_the_job_busy() {
        let opaque = DriveKey::Unsupported(pg_platform::drive::Unsupported::Opaque);
        let job = Job::with_keys("coord-unsupported", &[("a", disks(&[1])), ("b", opaque)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone(), job.b.clone()]));
        assert_eq!(lanes.all().len(), 1, "only a has a lane");
        let reason = RefusedReason::OpaqueDisk;
        assert_eq!(
            row_of(&lanes, &job.b).map(|row| row.why),
            Some(Unlaned::Unsupported { reason: reason.clone() }),
            "b's row says why"
        );
        assert_eq!(
            refused_folders(&job).into_iter().find(|(folder, _)| *folder == job.b),
            Some((job.b.clone(), Some(reason.to_string()))),
            "and so does the ledger"
        );
        assert!(lanes.unrouted(true), "b's walk is not work the job owes");
        {
            let reg = lanes.registry();
            assert_eq!(probe_of(&reg, &job.b).due(), None, "no timer asks it again");
        }
        job.drives.move_to("b", 2);
        round(&lanes, |lanes| lanes.request_scans(vec![job.b.clone()]));
        assert!(lane_of(&lanes, &job.b).is_some(), "the drive is one that is read: b has its lane");
        assert_eq!(row_of(&lanes, &job.b), None, "and no row");
        job.stop();
    }

    /// D-L8: a change of the mount table that moves a root's stamp asks the root again, and its held answer keeps its lane while
    /// the probe runs. The same drive keeps the lane; another drive retires it, and the root gets a lane there.
    #[test]
    fn a_moved_stamp_keeps_the_lane_on_the_same_drive_and_retires_it_on_another() {
        let job = Job::new("coord-stamp", &[("a", 1)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        let number = lanes.all()[0].inner.number;
        let renamed = |guid: &str| {
            let mounts = job.base.mount_of(1).map(|mount| Mount { guid_path: guid.to_string(), ..mount.clone() });
            MountTable::new(PATH_RULES, mounts.into_iter().collect())
        };
        job.drives.slow_once("a", Duration::from_millis(1000), true);
        assert!(job.writer.set(renamed("g1")).differs, "the table is replaced by one with another GUID");
        let probes = probes_asked(&lanes);
        lanes.mounts_changed();
        pg_testkit::wait_until(WAIT, || "the probe to start", || probes_asked(&lanes) > probes && probing(&lanes));
        assert_eq!(lanes.all().len(), 1, "the held answer keeps the lane while its drive is asked");
        assert_eq!(row_of(&lanes, &job.a), None, "and the root has no waiting row");
        settle(&lanes);
        assert_eq!(
            lane_of(&lanes, &job.a).map(|lane| lane.inner.number),
            Some(number),
            "the same drive: the same lane"
        );
        job.drives.move_to("a", 2);
        assert!(job.writer.set(renamed("g2")).differs, "the table is replaced by one with another GUID");
        round(&lanes, |lanes| lanes.mounts_changed());
        pg_testkit::wait_until(
            WAIT,
            || "a's lane on disk 2",
            || lane_of(&lanes, &job.a).is_some_and(|lane| claims(&lane) == BTreeSet::from([DiskId::Identity(2)])),
        );
        assert_ne!(lane_of(&lanes, &job.a).map(|lane| lane.inner.number), Some(number), "another drive: another lane");
        pg_testkit::wait_until(WAIT, || "the old lane to end", || lanes.retiring().is_empty());
        job.stop();
    }

    /// D-L3: a lane's volumes are its own roots', never those of a root whose drive has not answered, and a lane that has been
    /// given none yet reads none.
    #[test]
    fn a_lanes_volumes_are_those_of_its_own_answered_roots() {
        let job = Job::new("coord-volumes", &[("a", 1)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        // b, on a volume of its own, whose drive does not answer for as long as the test looks.
        let first = job.base.mount_of(1).expect("the test's volume").clone();
        let second = Mount { volume: 2, ..first.clone() };
        job.drives.slow_once("b", Duration::from_secs(3600), true);
        assert!(job.writer.set(MountTable::new(PATH_RULES, vec![first, second])).differs, "a second volume is mounted");
        let b = Location::new(2, vec![Name::from("b")]);
        add_root(&job, &b);
        lanes.request_scans(vec![b.clone()]);
        pg_testkit::wait_until(
            WAIT,
            || "b's drive to be asked",
            || matches!(row_of(&lanes, &b).map(|row| row.why), Some(Unlaned::Asking { .. })),
        );
        let lane = lane_of(&lanes, &job.a).expect("a's lane");
        assert_eq!(lanes.all().len(), 1, "b has no lane");
        assert_eq!(lane.volumes, VolumeSet::Only(vec![1]), "b's volume is not in the lane's set");
        assert_eq!(
            lanes.shared.lane_volumes(lane.inner.number),
            VolumeSet::Only(vec![1]),
            "nor in what its round reads"
        );
        assert_eq!(
            lanes.shared.lane_volumes(lane.inner.number + 1),
            VolumeSet::Only(Vec::new()),
            "a lane not given its roots yet reads no volume"
        );
        job.stop();
    }

    /// Adds `root` to the catalog the job's runner reads (a folder the user adds again).
    fn add_root(job: &Job, root: &Location) {
        let catalog = Catalog::open(&job.catalog_path, PATH_RULES, Role::Keeper).expect("a catalog");
        assert!(catalog.add_root(root).expect("the root is added"), "the root was not there");
    }

    /// Removes `root` from the catalog the job's runner reads (a folder the user removes).
    fn remove_root(job: &Job, root: &Location) {
        let catalog = Catalog::open(&job.catalog_path, PATH_RULES, Role::Keeper).expect("a catalog");
        let id = catalog
            .roots()
            .expect("the roots")
            .into_iter()
            .find(|found| &found.location == root)
            .expect("the root is in the catalog")
            .id;
        assert!(catalog.remove_root(id).expect("the root is removed").is_some(), "the folder was a library folder");
    }

    /// The disks the catalog records as paused, as their text (`set_disk_paused` writes them so).
    fn recorded_pauses(job: &Job) -> Vec<String> {
        Catalog::open(&job.catalog_path, PATH_RULES, Role::Keeper)
            .expect("a catalog")
            .paused_disks()
            .expect("the record")
    }

    /// D-L26 (G1): a lane that gives a disk up keeps claiming it until its round ends, so a group that needs that disk waits
    /// for the round. On the code before this change the group `b` (disk 2) got its lane at once, while the old round still
    /// ran: the lane `a` kept had shrunk to disk 1, and `assign_lanes` spawned for `b` with no check of the lanes' claims.
    #[test]
    fn a_group_waits_for_the_disk_a_shrinking_lane_gave_up_until_its_round_ends() {
        let job = Job::with_keys("coord-vacate", &[("a", disks(&[1, 2])), ("b", disks(&[2]))]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone(), job.b.clone()]));
        assert_eq!(lanes.all().len(), 1, "a and b share disk 2: one lane");
        let lane = lanes.all().remove(0);
        // The test holds the lane's round: it is in a round until `round_held` drops, and no round of its own starts meanwhile.
        let round_held = take_round(&lanes, &lane);
        // a moves to disk 1 alone: the lane keeps a and gives disk 2 up, while b's group still needs disk 2.
        job.drives.set_key("a", disks(&[1]));
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        assert_eq!(lanes.all().len(), 1, "no lane starts on disk 2 while the lane that gave it up is in its round");
        assert_eq!(claims(&lanes.all()[0]), BTreeSet::from([DiskId::Identity(1)]), "the lane claims the disk it keeps");
        assert!(lane_of(&lanes, &job.b).is_none(), "b waits");
        let label = lanes.all()[0].inner.label();
        assert!(!label.is_empty(), "the lane has its drive's label");
        assert_eq!(
            row_of(&lanes, &job.b).map(|row| row.why),
            Some(Unlaned::Behind { lane: lane.inner.number, label }),
            "and its row names the lane it waits for"
        );
        assert_eq!(row_of(&lanes, &job.a), None, "a has its lane, so it has no row of its own");
        drop(round_held);
        // The round's end, as `lane.rs` reports it after the round is dropped: the disk it gave up is free from here.
        lanes.shared.round_ended(lane.inner.number);
        let_go(&lanes);
        round(&lanes, |lanes| lanes.wake_coordinator("test"));
        assert_eq!(lanes.all().len(), 2, "the round ended: b's group gets its lane");
        let b = lane_of(&lanes, &job.b).expect("b's lane");
        assert_eq!(claims(&b), BTreeSet::from([DiskId::Identity(2)]), "on disk 2");
        job.stop();
    }

    /// D-L26 (G2): a growing lane waits while a retiring lane holds a disk it would take. The retiring lane's thread cannot be
    /// spawned here (D-L24's seam), so it stays in the retiring list and holds disk 2. On the code before this change the
    /// match of `a` took disk 2 at once: `assign_lanes` checked the retiring lanes only for the groups with no lane.
    #[test]
    fn a_growing_lane_waits_while_a_retiring_lane_holds_the_disk_it_takes() {
        let job = Job::with_keys("coord-grow", &[("a", disks(&[1])), ("b", disks(&[2]))]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone(), job.b.clone()]));
        assert_eq!(lanes.all().len(), 2, "two drives: two lanes");
        refuse_retire_threads(&lanes, usize::MAX);
        remove_root(&job, &job.b);
        round(&lanes, |lanes| lanes.wake_coordinator("test"));
        assert_eq!(lanes.retiring().len(), 1, "b's lane is retiring, and no thread ends it");
        // a moves onto disk 2, which the retiring lane holds: a's lane keeps disk 1 and its own root until that lane has ended.
        job.drives.set_key("a", disks(&[1, 2]));
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        let grown = lane_of(&lanes, &job.a).expect("a's lane");
        assert_eq!(claims(&grown), BTreeSet::from([DiskId::Identity(1)]), "the lane does not take disk 2 yet");
        assert_eq!(grown.roots, vec![job.a.clone()], "its roots are a's");
        // The retiring lane ends: the lane grows onto the disk.
        refuse_retire_threads(&lanes, 0);
        round(&lanes, |lanes| lanes.wake_coordinator("test"));
        pg_testkit::wait_until(
            WAIT,
            || "a's lane to take disk 2",
            || lane_of(&lanes, &job.a).is_some_and(|lane| claims(&lane).len() == 2),
        );
        assert!(lanes.retiring().is_empty(), "the retiring lane was joined and ended");
        job.stop();
    }

    /// D-L24: a retiring lane whose thread cannot be spawned stays in the retiring list, unjoined. The coordinator keeps routing:
    /// a folder on another disk gets its lane. A later round, with a thread available, joins the lane.
    #[test]
    fn a_retiring_lane_whose_thread_cannot_start_is_joined_on_a_later_round() {
        let job = Job::new("coord-unjoined", &[("a", 1), ("b", 2)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone(), job.b.clone()]));
        assert_eq!(lanes.all().len(), 2, "two drives: two lanes");
        let gone = lane_of(&lanes, &job.b).expect("b's lane").inner.number;
        refuse_retire_threads(&lanes, usize::MAX);
        remove_root(&job, &job.b);
        round(&lanes, |lanes| lanes.wake_coordinator("test"));
        assert_eq!(lanes.retiring().len(), 1, "b's lane stays in the retiring list");
        assert!(lanes.registry().unjoined.contains(&gone), "and is unjoined: no thread ends it");
        // b comes back on disk 3: it gets its lane there, while the unjoined lane still holds disk 2.
        job.drives.set_key("b", disks(&[3]));
        add_root(&job, &job.b);
        round(&lanes, |lanes| lanes.request_scans(vec![job.b.clone()]));
        let b = lane_of(&lanes, &job.b).expect("b's lane");
        assert_eq!(claims(&b), BTreeSet::from([DiskId::Identity(3)]), "b's lane is on disk 3");
        assert_eq!(lanes.retiring().len(), 1, "the unjoined lane still waits to be joined");
        // A thread can start now: a later round joins the lane.
        refuse_retire_threads(&lanes, 0);
        round(&lanes, |lanes| lanes.wake_coordinator("test"));
        pg_testkit::wait_until(WAIT, || "the unjoined lane to be joined", || lanes.retiring().is_empty());
        assert!(lanes.registry().unjoined.is_empty(), "nothing is left unjoined");
        job.stop();
    }

    /// D-L27: a pause is recorded by the lane's disk, and survives the unplug: the replacement lane starts paused, and while
    /// the disk is away its row shows as paused, with no progress.
    #[test]
    fn a_pause_survives_an_unplug_and_the_replacement_lane_starts_paused() {
        let job = Job::new("coord-pause", &[("a", 1)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        let number = lanes.all()[0].inner.number;
        round(&lanes, |lanes| assert!(lanes.set_lane_paused(number, true), "the lane is there to pause"));
        assert_eq!(recorded_pauses(&job), vec![DiskId::Identity(1).to_string()], "the pause is written to the catalog");
        job.away();
        round(&lanes, |lanes| lanes.mounts_changed());
        assert!(lanes.all().is_empty(), "the unplugged root has no lane");
        let rows = lanes.progress_lines();
        assert!(
            rows.iter().any(|row| row.paused && row.since_work.is_none()),
            "the paused disk shows a row while it is away"
        );
        job.back();
        round(&lanes, |lanes| lanes.mounts_changed());
        let replacement = lanes.all().remove(0);
        assert!(replacement.inner.ctl.is_own_paused(), "the replacement lane starts paused");
        job.stop();
    }

    /// D-L27: a resumed disk is not paused on its replug: the resume clears the record.
    #[test]
    fn a_resumed_disk_is_not_paused_on_its_replug() {
        let job = Job::new("coord-resume", &[("a", 1)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        let number = lanes.all()[0].inner.number;
        round(&lanes, |lanes| {
            assert!(lanes.set_lane_paused(number, true), "the lane is there to pause");
        });
        job.away();
        round(&lanes, |lanes| lanes.mounts_changed());
        let row = lanes.progress_lines().into_iter().find(|row| row.paused).expect("the paused row");
        round(&lanes, |lanes| assert!(lanes.set_lane_paused(row.number, false), "the row resumes"));
        assert!(recorded_pauses(&job).is_empty(), "the resume clears the record");
        job.back();
        round(&lanes, |lanes| lanes.mounts_changed());
        assert!(!lanes.all()[0].inner.ctl.is_own_paused(), "the replacement lane is not paused");
        job.stop();
    }

    /// D-L27: a pause clears when no root remains on its disk.
    #[test]
    fn a_pause_is_cleared_when_no_root_remains_on_its_disk() {
        let job = Job::new("coord-unroot", &[("a", 1)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        assert!(lanes.set_lane_paused(lanes.all()[0].inner.number, true), "the lane is there to pause");
        remove_root(&job, &job.a);
        round(&lanes, |lanes| lanes.wake_coordinator("test"));
        assert!(recorded_pauses(&job).is_empty(), "the record is gone with the root");
        assert!(lanes.registry().paused.is_empty(), "and in the registry");
        assert!(lanes.progress_lines().is_empty(), "no row remains for it");
        job.stop();
    }

    /// D-L27: repeated pauses and replugs keep one record for the disk, not one per cycle.
    #[test]
    fn repeated_pauses_and_replugs_keep_one_record_per_disk() {
        let job = Job::new("coord-pause-cycles", &[("a", 1)]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        for _ in 0..5 {
            let number = lanes.all()[0].inner.number;
            round(&lanes, |lanes| {
                assert!(lanes.set_lane_paused(number, true), "the lane is there to pause");
            });
            job.away();
            round(&lanes, |lanes| lanes.mounts_changed());
            job.back();
            round(&lanes, |lanes| lanes.mounts_changed());
            assert!(lanes.registry().paused.len() <= 1, "one disk, one entry");
            assert!(recorded_pauses(&job).len() <= 1, "one row in the catalog");
        }
        let number = lanes.all()[0].inner.number;
        round(&lanes, |lanes| {
            assert!(lanes.set_lane_paused(number, false), "the lane is there to resume");
        });
        assert!(recorded_pauses(&job).is_empty(), "the last resume clears the record");
        job.stop();
    }

    /// D-L27 (item 1): while the pause record is unread, no lane starts, since any disk may be a paused one. A refused read
    /// delays the lane by the retry delay; the next read succeeds, and the lane starts paused on its recorded disk.
    #[test]
    fn a_lane_waits_for_the_pause_record_and_a_failed_read_delays_it() {
        // The read is refused until the test lets it through: how many rounds run before `round` returns is not fixed (a
        // service's first pass, the scan's round, and the retries), so the refusals are held, not counted.
        let job = Job::build("coord-paused-load", &[("a", disks(&[1]))], &[DiskId::Identity(1).to_string()], 1000, &[]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        assert!(lanes.all().is_empty(), "the first read was refused: no lane starts on disk 1");
        assert!(!lanes.registry().paused_loaded, "the record is not read yet");
        assert_eq!(
            row_of(&lanes, &job.a).map(|row| row.why),
            Some(Unlaned::PausesUnread),
            "its row says what the folder waits for"
        );
        refuse_paused_loads(&job.catalog_path, 0);
        pg_testkit::wait_until(WAIT, || "the record to be read, and the lane to start", || !lanes.all().is_empty());
        assert!(lanes.registry().paused_loaded, "the record was read");
        assert!(lanes.all()[0].inner.ctl.is_own_paused(), "the lane starts paused: the record holds its disk");
        job.stop();
    }

    /// D-L27 (item 2): a lane that grows onto a recorded disk is paused, and a paused lane records its disks, so the pause and
    /// the record agree. The record of disk 2 is kept while `b`'s drive is unknown (item 5), so it is still there to apply.
    #[test]
    fn a_lane_that_grows_onto_a_recorded_disk_is_paused() {
        // `b` is a root from the start, with no drive known: the run's first round must see it. Added after the start,
        // the round would find no root on disk 2 and end the pause, and the record would be gone before the test looks.
        let job = Job::build("coord-grow-paused", &[("a", disks(&[1]))], &[DiskId::Identity(2).to_string()], 0, &["b"]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        assert!(!lane_of(&lanes, &job.a).expect("a's lane").inner.ctl.is_own_paused(), "disk 1 is not recorded");
        assert_eq!(recorded_pauses(&job), vec![DiskId::Identity(2).to_string()], "disk 2's record is kept");
        job.drives.set_key("a", disks(&[1, 2]));
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        let grown = lane_of(&lanes, &job.a).expect("a's lane");
        assert_eq!(
            claims(&grown),
            BTreeSet::from([DiskId::Identity(1), DiskId::Identity(2)]),
            "the lane grew onto disk 2"
        );
        assert!(grown.inner.ctl.is_own_paused(), "a lane on a recorded disk is paused");
        let recorded = recorded_pauses(&job);
        assert_eq!(recorded.len(), 2, "the paused lane's disks are recorded");
        assert!(recorded.contains(&DiskId::Identity(1).to_string()), "disk 1 too");
        job.stop();
    }

    /// D-L27 (item 3): a pause row that is not a disk is kept in the catalog, not applied to any disk, and not deleted by later
    /// rounds. (Its warning is a log line: the library has no notice for a row.)
    #[test]
    fn an_unparseable_pause_row_is_kept_and_not_applied() {
        let job = Job::build("coord-bad-row", &[("a", disks(&[1]))], &["not-a-disk".to_string()], 0, &[]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        assert!(lanes.registry().paused_loaded, "the record was read");
        assert!(lanes.registry().paused.is_empty(), "the row is no disk, so no disk is paused");
        assert!(!lanes.all()[0].inner.ctl.is_own_paused(), "and no lane is paused by it");
        round(&lanes, |lanes| lanes.mounts_changed());
        assert_eq!(recorded_pauses(&job), vec!["not-a-disk".to_string()], "the row is kept, in later rounds too");
        job.stop();
    }

    /// D-L27 (item 5): while a root whose drive was never seen mounted remains, no pause is cleared, since that root may be on
    /// any disk. Removing the root that held the pause does not clear it.
    #[test]
    fn no_pause_is_cleared_while_a_root_was_never_seen_mounted() {
        let job = Job::with_keys("coord-unknown-root", &[("a", disks(&[1]))]);
        add_root(&job, &job.b);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        let number = lanes.all()[0].inner.number;
        round(&lanes, |lanes| {
            assert!(lanes.set_lane_paused(number, true), "the lane is there to pause");
        });
        assert_eq!(recorded_pauses(&job), vec![DiskId::Identity(1).to_string()], "the pause is recorded");
        remove_root(&job, &job.a);
        round(&lanes, |lanes| lanes.wake_coordinator("test"));
        assert_eq!(
            recorded_pauses(&job),
            vec![DiskId::Identity(1).to_string()],
            "b's drive is unknown: the record stays"
        );
        assert!(lanes.registry().paused.contains(&DiskId::Identity(1)), "and so does the registry's");
        job.stop();
    }

    /// A paused shrinking lane gives disk 2 up in a round the test holds (standing for the lane's pass, which waits at its
    /// checkpoints while paused). The lane is stopped, so its round ends at its next checkpoint; the round's end moves the lane's
    /// generation and releases disk 2, and the other root on it gets its lane (item 4).
    #[test]
    fn a_paused_shrinking_lane_is_stopped_and_releases_its_disk_when_its_round_ends() {
        let job = Job::with_keys("coord-paused-shrink", &[("a", disks(&[1, 2])), ("b", disks(&[2]))]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone(), job.b.clone()]));
        assert_eq!(lanes.all().len(), 1, "a and b share disk 2: one lane");
        let lane = lanes.all().remove(0);
        let number = lane.inner.number;
        // The round is the test's, and the lane's own thread waits behind the park, so no other round starts.
        let round_held = take_round(&lanes, &lane);
        round(&lanes, |lanes| {
            assert!(lanes.set_lane_paused(number, true), "the lane is there to pause");
        });
        assert!(lane.inner.ctl.is_own_paused(), "the lane is paused");
        job.drives.set_key("a", disks(&[1]));
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        assert!(lane.inner.ctl.stop_requested(), "the paused lane that gave disk 2 up is stopped");
        assert_eq!(lanes.all().len(), 1, "b waits while the round that gave disk 2 up runs");
        // The round ends as `lane.rs` ends it: dropped, then reported. Then b's group starts on disk 2.
        drop(round_held);
        lanes.shared.round_ended(number);
        let_go(&lanes);
        round(&lanes, |lanes| lanes.wake_coordinator("test"));
        assert_eq!(lanes.all().len(), 2, "the round ended: b's lane starts on disk 2");
        let b = lane_of(&lanes, &job.b).expect("b's lane");
        assert_eq!(claims(&b), BTreeSet::from([DiskId::Identity(2)]), "on disk 2");
        job.stop();
    }

    /// An unpaused shrinking lane is not stopped by its shrink: it holds disk 2 until its round ends, as before (D-L26).
    #[test]
    fn an_unpaused_shrinking_lane_holds_its_disk_until_its_round_ends_and_is_not_stopped() {
        let job = Job::with_keys("coord-unpaused-shrink", &[("a", disks(&[1, 2])), ("b", disks(&[2]))]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone(), job.b.clone()]));
        assert_eq!(lanes.all().len(), 1, "one lane");
        let lane = lanes.all().remove(0);
        let number = lane.inner.number;
        let round_held = take_round(&lanes, &lane);
        // The round that formed the lane walked `a` and `b` before the test held it, so neither is queued. In production
        // `a` is queued when a request for it arrives while the lane is busy with another walk: it waits in the lane's queue
        // rather than being walked. The test puts it there directly. A request for a folder already queued stops nothing
        // (`route_scans`), and the request still asks for the probe of `a`'s root, so the shrink is seen.
        lane.inner.scans().push_back(job.a.clone());
        job.drives.set_key("a", disks(&[1]));
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        assert!(!lane.inner.ctl.stop_requested(), "an unpaused lane is not stopped by its shrink");
        for _ in 0..3 {
            round(&lanes, |lanes| lanes.wake_coordinator("test"));
        }
        assert_eq!(lanes.all().len(), 1, "b waits while the round runs");
        drop(round_held);
        lanes.shared.round_ended(number);
        let_go(&lanes);
        round(&lanes, |lanes| lanes.wake_coordinator("test"));
        assert_eq!(lanes.all().len(), 2, "the round ended: b's lane starts");
        job.stop();
    }

    /// A vacated disk is held while the generation of the round it was given up in stands: the coordinator's wakes do not
    /// release it. When the round ends, the disk is free even if the lane begins a new round at once, since the new round is
    /// not the one that held it.
    #[test]
    fn a_vacated_disk_is_not_released_while_the_generation_has_not_advanced() {
        let job = Job::with_keys("coord-generation", &[("a", disks(&[1, 2])), ("b", disks(&[2]))]);
        let lanes = job.lanes();
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone(), job.b.clone()]));
        let lane = lanes.all().remove(0);
        let number = lane.inner.number;
        let round_held = take_round(&lanes, &lane);
        job.drives.set_key("a", disks(&[1]));
        round(&lanes, |lanes| lanes.request_scans(vec![job.a.clone()]));
        let given = lanes.shared.lane_round(number);
        let held = lane_of(&lanes, &job.a).expect("a's lane");
        assert_eq!(held.vacated.get(&DiskId::Identity(2)), Some(&given), "disk 2 is held in the round that runs");
        for _ in 0..3 {
            round(&lanes, |lanes| lanes.wake_coordinator("test"));
        }
        assert_eq!(lanes.shared.lane_round(number), given, "the generation has not moved");
        assert!(held.claims(None).contains(&DiskId::Identity(2)), "the disk is still claimed");
        assert_eq!(lanes.all().len(), 1, "b waits");
        drop(round_held);
        lanes.shared.round_ended(number);
        // A new round the lane begins at once does not hold the disk again: the generation has moved past its give-up.
        // It is the test's too: the lane's own thread still waits behind the park.
        let again = lane.inner.ctl.begin_round(&|| false, &|| false).expect("a new round");
        assert!(
            !lane_of(&lanes, &job.a).expect("a's lane").claims(None).contains(&DiskId::Identity(2)),
            "the new round holds nothing"
        );
        drop(again);
        let_go(&lanes);
        round(&lanes, |lanes| lanes.wake_coordinator("test"));
        assert_eq!(lanes.all().len(), 2, "b's lane starts once the round it waited on has ended");
        job.stop();
    }
}
