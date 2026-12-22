//! What a running pass shares with whoever started it: its progress, pause, and a stop request (a new job, a new
//! thumbnail height, quitting). It holds no text: whoever shows the progress formats it (the command line, the app).
//! The phase and the progress are the model's (`pg_model::progress`); the clock they are timed by is here.
//!
//! A run can have lanes (one per drive, `docs/plans/MULTI_DRIVE_LANES_PLAN.md`): [`Control::lane`] makes a child of the
//! root that has its own stop, its own pause and its own progress, and shares the root's global pause, its stop and the
//! hooks. The root's pause stops every lane's clock; a lane's pause stops that lane alone; the root's stop stops every
//! lane. A lane's round is admitted by [`Control::begin_round`], which waits while the lane is held or blocked.
//!
//! What an owner learns of a run is read, not subscribed to: [`Control::snapshot`] gives the progress, and the hook of
//! [`Control::on_change`] says when it changed. A pass's phases are in the log as spans (`phase.<name>`).

use std::collections::VecDeque;
use std::mem::{Discriminant, discriminant};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use pg_model::location::Location;
use pg_model::num::count_u64;
use pg_model::progress::{Mark, PassPhase, Progress};
use pg_span::Counts;
use tracing::span::EnteredSpan;

use crate::events::Watch;
use crate::failure::Failed;
use crate::governor::{CpuGate, Permit};

/// The error of a setter called a second time: the value set first stays.
fn already_set(what: &str) -> Failed {
    Failed::other(format!("{what} is already set for this run"))
}

/// The rate and the time left are taken over this much of the phase's latest progress: a sliding window.
const RATE_WINDOW: Duration = Duration::from_secs(30);
/// Marks of the count go down at most this often, so a window holds about `RATE_WINDOW / MARK_EVERY` of them.
const MARK_EVERY: Duration = Duration::from_millis(500);

/// The progress of the phase running, when it began, and the marks of its count the rate window is taken from.
#[derive(Clone)]
struct Running {
    progress: Progress,
    started: Instant,
    /// The pauses of the phase: the time spent paused, and the pause in progress.
    pauses: PauseClock,
    /// Files that finished while paused. They took no working time, so the rate leaves them out.
    drained: u64,
    /// (working time, count without the drained files), oldest first. The front one is where the window starts: the
    /// latest mark at least a window old, or the phase's start.
    marks: VecDeque<(Duration, u64)>,
    /// When the last phase ended: `None` until the control's first phase has ended.
    ended: Option<Instant>,
}

impl Running {
    fn begun(progress: Progress, started: Instant) -> Running {
        Running {
            progress,
            started,
            pauses: PauseClock::default(),
            drained: 0,
            marks: VecDeque::from([(Duration::ZERO, 0)]),
            ended: None,
        }
    }

    fn idle() -> Running {
        Running::begun(Progress::idle(), Instant::now())
    }

    /// The idle state a phase leaves behind, remembering when it ended.
    fn ended(now: Instant) -> Running {
        Running { ended: Some(now), ..Running::idle() }
    }

    /// The time since work last ran: `Some(0)` while a phase runs, the time since the last one ended, `None` before
    /// any phase has ended.
    fn since_work(&self, now: Instant) -> Option<Duration> {
        if self.progress.phase != PassPhase::Idle {
            Some(Duration::ZERO)
        } else {
            self.ended.map(|at| now.saturating_duration_since(at))
        }
    }

    /// The time the phase has run at `now`, not counting its pauses.
    fn active(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.started).saturating_sub(self.pauses.total_at(now))
    }

    /// Pauses or resumes the phase's clock at `now`. A repeat changes nothing.
    fn set_paused(&mut self, paused: bool, now: Instant) {
        self.pauses.set(paused, now);
    }

    /// Applies a change of the progress at `now`. A file finished while paused is drained, not counted in the window.
    fn change(&mut self, now: Instant, change: impl FnOnce(&mut Progress)) {
        let before = self.progress.done;
        change(&mut self.progress);
        if self.pauses.since.is_some() {
            self.drained += self.progress.done.saturating_sub(before);
        }
        self.mark(now);
    }

    /// Notes the count at `now` (when it is due), and forgets the marks the window no longer starts from.
    fn mark(&mut self, now: Instant) {
        let active = self.active(now);
        let counted = self.progress.done.saturating_sub(self.drained);
        let due = self.marks.back().is_none_or(|&(at, _)| active.saturating_sub(at) >= MARK_EVERY);
        if due {
            self.marks.push_back((active, counted));
        }
        while self.marks.get(1).is_some_and(|&(at, _)| at + RATE_WINDOW <= active) {
            // The drain removes the stale mark when it drops: that removal is what this loop is for.
            drop(self.marks.drain(..1));
        }
    }

    /// The progress as it is at `now`, with the working time the phase has run and the window's start. `since.done` is
    /// set so that `done - since.done` is the files finished in the window, drained ones left out.
    fn read(&self, now: Instant) -> Progress {
        let (at, counted) = self.marks.front().copied().unwrap_or((Duration::ZERO, 0));
        Progress {
            elapsed: self.active(now),
            since: Mark { at, done: counted.saturating_add(self.drained) },
            ..self.progress.clone()
        }
    }
}

/// A lane of a run: the root is [`LaneId::ROOT`], and each [`Control::lane`] takes the next number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LaneId(u32);

impl LaneId {
    /// The root control's lane: the run's own pass, when it has no lanes.
    pub const ROOT: LaneId = LaneId(0);

    /// The lane's number (0 for the root).
    pub fn get(self) -> u32 {
        self.0
    }
}

/// How often a lane waiting for another control's stop (`Control::wait_idle`) looks at it: a stop is not told to the
/// lane's own waiters.
const IDLE_POLL: Duration = Duration::from_millis(50);
/// A change of the count reaches the hook at most this often, across the run's lanes (about 10 a second): a pass with
/// fast files would otherwise call it for every file.
const NOTICE_INTERVAL: Duration = Duration::from_millis(100);

/// The runs begun in this process, numbered from 1 as they begin (`Family::run`).
static RUNS: AtomicU64 = AtomicU64::new(1);

/// What a run's controls share: the global pause, the root's stop, the hooks, and the lanes.
struct Family {
    /// This run's number in the process (`RUNS`). Its phases' spans carry it as `run`, so a log reader or a test can tell
    /// one run's phases from another's.
    run: u64,
    /// The root's pause: every lane waits, and every lane's clock stops.
    global_paused: AtomicBool,
    /// The root's stop: every lane stops.
    root_stop: AtomicBool,
    /// Called whenever what `snapshot` or `is_paused` says changes (progress, the pause), for an owner that reads them on
    /// its own thread instead of polling. A change of the count is throttled to [`NOTICE_INTERVAL`]; the others are not.
    hook: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// When the hook last ran for a change of the count, across the run's lanes.
    last_notice: Mutex<Option<Instant>>,
    /// A change of the count was held back by the throttle, and the hook has not been told of it yet.
    held: AtomicBool,
    /// A thread that tells the hook of the held change is running (one at a time).
    trailing: AtomicBool,
    /// Called when a lane changed the failure ledger ([`Control::ledger_changed`]).
    on_ledger: OnceLock<Box<dyn Fn() + Send + Sync>>,
    next_lane: AtomicU32,
    /// The run's CPU permits, shared by every lane's workers ([`Control::share_cpu`]); none until it is set.
    cpu: OnceLock<Arc<CpuGate>>,
    /// The lanes made by [`Control::lane`], held weakly: a lane lasts while its owner holds it.
    lanes: Mutex<Vec<Weak<Control>>>,
    /// What each (volume, pass) has settled and not yet cleared, for the resumed phases of the pass (D13). Kept per run, so it
    /// is cleared when the run ends (at quit); bounded by the volumes times the passes.
    carried: Mutex<Vec<(CarriedKey, Carried)>>,
}

/// A (volume, pass) entry's key: the volume, and the pass's phase kind (its discriminant, so a payload does not split it).
type CarriedKey = (u64, Discriminant<PassPhase>);

/// What one (volume, pass) has settled, carried to the pass's next phase on that volume (`Control::begin_resumed`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Carried {
    done: u64,
    failed: u64,
}

impl Family {
    fn new() -> Family {
        Family {
            run: RUNS.fetch_add(1, Ordering::Relaxed),
            global_paused: AtomicBool::new(false),
            root_stop: AtomicBool::new(false),
            hook: OnceLock::new(),
            last_notice: Mutex::new(None),
            held: AtomicBool::new(false),
            trailing: AtomicBool::new(false),
            on_ledger: OnceLock::new(),
            next_lane: AtomicU32::new(0),
            cpu: OnceLock::new(),
            lanes: Mutex::new(Vec::new()),
            carried: Mutex::new(Vec::new()),
        }
    }

    fn carried(&self) -> std::sync::MutexGuard<'_, Vec<(CarriedKey, Carried)>> {
        self.carried.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One file of `phase` settled on `volume`: its entry counts it.
    fn credit(&self, volume: u64, phase: &PassPhase, failed: bool) {
        let mut carried = self.carried();
        let key = (volume, discriminant(phase));
        if !carried.iter().any(|(k, _)| *k == key) {
            carried.push((key, Carried::default()));
        }
        if let Some((_, entry)) = carried.iter_mut().find(|(k, _)| *k == key) {
            entry.done += 1;
            entry.failed += u64::from(failed);
        }
    }

    /// What `phase` has settled on `volumes`, summed; `None` when none of them has an entry for it.
    fn carried_of(&self, phase: &PassPhase, volumes: &[u64]) -> Option<Carried> {
        let carried = self.carried();
        let key = discriminant(phase);
        let mut sum: Option<Carried> = None;
        for volume in volumes {
            if let Some((_, entry)) = carried.iter().find(|(k, _)| *k == (*volume, key)) {
                let total = sum.get_or_insert_with(Carried::default);
                total.done = total.done.saturating_add(entry.done);
                total.failed = total.failed.saturating_add(entry.failed);
            }
        }
        sum
    }

    /// Clears what `phase` has settled on `volumes` (a pass that completed on them).
    fn clear(&self, phase: &PassPhase, volumes: &[u64]) {
        let mut carried = self.carried();
        let key = discriminant(phase);
        // Scanned whole: the vector has one entry per (volume, pass), so its size is the volumes times the passes.
        carried.retain(|((volume, pass), _)| !(*pass == key && volumes.contains(volume)));
    }
}

/// One lane's handle on its job (or the root's, for the job as a whole): its stop, pause and rounds, and its progress. The
/// lanes of one job share a `Family`, which holds what they have in common.
pub struct Control {
    lane: LaneId,
    family: Arc<Family>,
    /// This lane's own stop (the root never sets it: its stop is the family's).
    stop: AtomicBool,
    /// This lane's own pause and holds, under the lock its waiters wait on (`resumed`). The root's own pause is never set:
    /// its pause is the family's global one.
    paused: Mutex<Pausing>,
    resumed: Condvar,
    progress: Watch<Running>,
    /// The pauses since the job started, for the pass records (a pass's pauses outside its phases count too).
    pauses: Mutex<PauseClock>,
}

/// The time this lane has been paused: the pauses ended, and the pause in progress since when it began.
#[derive(Clone, Default)]
struct PauseClock {
    total: Duration,
    since: Option<Instant>,
}

impl PauseClock {
    /// The time paused up to `now`: the pauses ended, and the pause in progress.
    fn total_at(&self, now: Instant) -> Duration {
        self.total.saturating_add(self.since.map_or(Duration::ZERO, |since| now.saturating_duration_since(since)))
    }

    /// Starts or ends a pause at `now`. A repeat changes nothing.
    fn set(&mut self, paused: bool, now: Instant) {
        match (paused, self.since) {
            (true, None) => self.since = Some(now),
            (false, Some(since)) => {
                self.total = self.total.saturating_add(now.saturating_duration_since(since));
                self.since = None;
            }
            _ => {}
        }
    }
}

/// A phase's span in the log (`phase.scan`, `phase.import`, ...), carrying the number of the run it belongs to (`run`). A
/// span's name is a literal, so each phase has its own call.
fn phase_span(phase: &PassPhase, run: u64) -> tracing::Span {
    match phase {
        PassPhase::Idle => pg_span::pg_span!(tracing::Level::INFO, "phase.idle", run = run),
        PassPhase::Crop => pg_span::pg_span!(tracing::Level::INFO, "phase.crop", run = run),
        PassPhase::Scan { .. } => pg_span::pg_span!(tracing::Level::INFO, "phase.scan", run = run),
        PassPhase::Import => pg_span::pg_span!(tracing::Level::INFO, "phase.import", run = run),
        PassPhase::Hashes => pg_span::pg_span!(tracing::Level::INFO, "phase.hashes", run = run),
        PassPhase::Pairing => pg_span::pg_span!(tracing::Level::INFO, "phase.pairing", run = run),
        PassPhase::Borders => pg_span::pg_span!(tracing::Level::INFO, "phase.borders", run = run),
        PassPhase::Thumbs { .. } => pg_span::pg_span!(tracing::Level::INFO, "phase.thumbs", run = run),
        PassPhase::Placeholders => pg_span::pg_span!(tracing::Level::INFO, "phase.placeholders", run = run),
        PassPhase::Removing => pg_span::pg_span!(tracing::Level::INFO, "phase.removing", run = run),
        PassPhase::Upgrade => pg_span::pg_span!(tracing::Level::INFO, "phase.upgrade", run = run),
        PassPhase::Rebuild => pg_span::pg_span!(tracing::Level::INFO, "phase.rebuild", run = run),
        PassPhase::ScanJournal => pg_span::pg_span!(tracing::Level::INFO, "phase.scan_journal", run = run),
        PassPhase::AccessReprobe => pg_span::pg_span!(tracing::Level::INFO, "phase.access_reprobe", run = run),
        PassPhase::Names => pg_span::pg_span!(tracing::Level::INFO, "phase.names", run = run),
        PassPhase::PreparingCatalog => pg_span::pg_span!(tracing::Level::INFO, "phase.preparing_catalog", run = run),
        PassPhase::PreparingPhase { .. } => pg_span::pg_span!(tracing::Level::INFO, "phase.preparing_phase", run = run),
    }
}

/// A lane's own waits: the user's pause of it, the holds on it ([`Control::hold`]), which count, and whether the lane is
/// in a round ([`Control::begin_round`]), which the holds keep from starting.
#[derive(Default)]
struct Pausing {
    own: bool,
    holds: u32,
    running: bool,
}

/// What a bounded checkpoint ([`Control::checkpoint_within`]) found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checkpoint {
    /// Not paused (any more): go on.
    Go,
    /// A stop was asked for.
    Stop,
    /// Still paused after the wait: the caller does what a long wait needs (gives back what it holds, renews a lease),
    /// and waits again.
    Paused,
}

impl Control {
    /// The root control of a new run.
    pub fn new() -> Control {
        Control::in_family(LaneId::ROOT, Arc::new(Family::new()))
    }

    fn in_family(lane: LaneId, family: Arc<Family>) -> Control {
        Control {
            lane,
            family,
            stop: AtomicBool::new(false),
            paused: Mutex::new(Pausing::default()),
            resumed: Condvar::new(),
            progress: Watch::new(Running::idle()),
            pauses: Mutex::new(PauseClock::default()),
        }
    }

    /// Shares `permits` CPU permits among every lane's workers, for as long as the run lasts. Set once: a second call is an
    /// error, and the first gate stays. Without it, a worker takes no permit.
    pub fn share_cpu(&self, permits: usize) -> Result<(), Failed> {
        self.family.cpu.set(Arc::new(CpuGate::new(permits))).map_err(|_| already_set("the run's CPU permits"))
    }

    /// A worker's CPU permit for the file it processes, when the run shares its CPU ([`Control::share_cpu`]).
    pub fn cpu_permit(&self) -> Option<Permit> {
        self.family.cpu.get().map(|gate| gate.acquire())
    }

    /// The time this lane has been paused, up to now (a pause in progress counts).
    pub fn paused_total(&self) -> Duration {
        let clock = self.pauses.lock().unwrap_or_else(PoisonError::into_inner);
        let open = clock.since.map_or(Duration::ZERO, |since| Instant::now().saturating_duration_since(since));
        clock.total.saturating_add(open)
    }

    /// This control's lane.
    pub fn lane_id(&self) -> LaneId {
        self.lane
    }

    /// The number of the run this control belongs to, unique in the process: the same for every lane of the run. Each
    /// phase's span carries it as `run`.
    pub fn run_id(&self) -> u64 {
        self.family.run
    }

    fn is_root(&self) -> bool {
        self.lane == LaneId::ROOT
    }

    /// A lane of this run: a control of its own, with its own stop, pause and progress, sharing the root's global pause,
    /// its stop, the hooks and the tagged bus. Keep the returned `Arc` for as long as the lane runs: the run forgets a
    /// lane once nothing holds it.
    pub fn lane(&self) -> Arc<Control> {
        let id = LaneId(self.family.next_lane.fetch_add(1, Ordering::SeqCst) + 1);
        let lane = Arc::new(Control::in_family(id, self.family.clone()));
        self.family.lanes.lock().unwrap_or_else(PoisonError::into_inner).push(Arc::downgrade(&lane));
        lane
    }

    /// The lanes of the run that are still held, in the order they were made.
    fn members(&self) -> Vec<Arc<Control>> {
        let mut lanes = self.family.lanes.lock().unwrap_or_else(PoisonError::into_inner);
        // A few lanes per run (one per volume and phase family), so the scan is bounded by them, not by the library.
        lanes.retain(|lane| lane.strong_count() > 0);
        lanes.iter().filter_map(Weak::upgrade).collect()
    }

    /// Ask the running pass to stop at the next file; it commits what it has. On the root, every lane stops too. The stop
    /// is set under the lane's pause lock, the one [`Control::begin_round`] reads, so a round admitted after this call
    /// is told of it, and a round admitted before it is stopped by it.
    pub fn request_stop(&self) {
        {
            let _own = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
            if self.is_root() {
                self.family.root_stop.store(true, Ordering::SeqCst);
            } else {
                self.stop.store(true, Ordering::SeqCst);
            }
        }
        self.wake_family();
    }

    /// Whether this lane must stop: its own stop, or the root's.
    pub fn stop_requested(&self) -> bool {
        self.stop.load(Ordering::SeqCst) || self.family.root_stop.load(Ordering::SeqCst)
    }

    /// Whether this lane waits at its checkpoints, given its own pauses: the global pause, its own pause, or a hold.
    fn waits(&self, own: &Pausing) -> bool {
        own.own || own.holds > 0 || self.family.global_paused.load(Ordering::SeqCst)
    }

    /// The mark a checkpoint's wait holds: paused when the user paused this lane or the run, parked when only a hold keeps
    /// it waiting (the stall rule exempts both).
    fn wait_mark(&self, own: &Pausing) -> pg_span::Depth {
        if own.own || self.family.global_paused.load(Ordering::SeqCst) {
            pg_span::paused()
        } else {
            pg_span::parked_for("hold")
        }
    }

    /// Pauses or resumes. On the root this is the global pause: every lane waits, and every lane's clock stops. On a lane
    /// it is that lane's pause alone. Each call is the user's action, and is in the log (`job.pause`, info): the lane
    /// (0 for the whole run), the run, and whether it pauses or resumes.
    pub fn set_paused(&self, paused: bool) {
        tracing::info!(lane = self.lane.0, run = self.family.run, paused, "job.pause");
        if self.is_root() {
            self.family.global_paused.store(paused, Ordering::SeqCst);
            self.wake_family();
            let now = Instant::now();
            self.refresh_clock(now);
            for lane in self.members() {
                lane.refresh_clock(now);
            }
        } else {
            let mut own = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
            own.own = paused;
            self.resumed.notify_all();
            self.stamp_clock(&own, Instant::now());
        }
        self.changed();
    }

    /// Stops or starts this lane's clock to match whether it waits, read under `own`: the lane's pause lock, which the
    /// caller holds, so the clock is stamped from the state it is applied with.
    fn stamp_clock(&self, own: &Pausing, now: Instant) {
        let paused = self.waits(own);
        self.progress.update(|running| running.set_paused(paused, now));
        self.pauses.lock().unwrap_or_else(PoisonError::into_inner).set(paused, now);
    }

    /// [`Control::stamp_clock`], taking the lane's pause lock itself.
    fn refresh_clock(&self, now: Instant) {
        let own = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
        self.stamp_clock(&own, now);
    }

    /// The hook `changed` calls from now on. Shared by the run's lanes. Set once: a second one is an error, and the first
    /// stays (two hooks for one run would each miss the changes the other sees).
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) -> Result<(), Failed> {
        self.family.hook.set(Box::new(hook)).map_err(|_| already_set("the change hook"))
    }

    fn changed(&self) {
        if let Some(hook) = self.family.hook.get() {
            hook();
        }
    }

    /// The hook for a change of the count: at most one call per [`NOTICE_INTERVAL`] across the run's lanes. A change the
    /// throttle holds back is told by a trailing call once the interval has passed (`trail`), so a row never trails the
    /// count when no later change comes (a file that takes long after a burst). The phase's begin and end, the pauses and
    /// the holds call the hook without the throttle.
    fn progress_changed(&self) {
        let now = Instant::now();
        let held_since = {
            let mut last = self.family.last_notice.lock().unwrap_or_else(PoisonError::into_inner);
            match *last {
                Some(at) if now.saturating_duration_since(at) < NOTICE_INTERVAL => Some(at),
                _ => {
                    *last = Some(now);
                    None
                }
            }
        };
        match held_since {
            None => self.changed(),
            Some(at) => {
                self.family.held.store(true, Ordering::SeqCst);
                self.trail(at);
            }
        }
    }

    /// Schedules the trailing call for a change held back since `since`: a thread (one at a time) sleeps out the rest of
    /// the interval, then tells the hook of what was held. A failure to start the thread leaves the held change for the
    /// phase's end, as it was. The thread holds no span: a phase's span ends with the phase, not a notice interval after
    /// it, since the trailing call is not the phase's work.
    fn trail(&self, since: Instant) {
        if self.family.trailing.swap(true, Ordering::SeqCst) {
            return;
        }
        let wait = NOTICE_INTERVAL.saturating_sub(Instant::now().saturating_duration_since(since));
        let family = Arc::clone(&self.family);
        let spawned = std::thread::Builder::new().name("pipeline-notice".to_string()).spawn(move || {
            std::thread::sleep(wait);
            family.trailing.store(false, Ordering::SeqCst);
            if family.held.swap(false, Ordering::SeqCst) {
                *family.last_notice.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
                if let Some(hook) = family.hook.get() {
                    hook();
                }
            }
        });
        if spawned.is_err() {
            self.family.trailing.store(false, Ordering::SeqCst);
        }
    }

    /// The hook [`Control::ledger_changed`] calls from now on. Shared by the run's lanes. Set once: a second one is an error,
    /// and the first stays.
    pub fn on_ledger_change(&self, hook: impl Fn() + Send + Sync + 'static) -> Result<(), Failed> {
        self.family.on_ledger.set(Box::new(hook)).map_err(|_| already_set("the ledger hook"))
    }

    /// The pass changed the failure ledger (wrote or cleared rows, or committed a batch whose triggers may have): whoever
    /// shows the ledger reads it again. Called on the pass's thread, after the commit.
    pub fn ledger_changed(&self) {
        if let Some(hook) = self.family.on_ledger.get() {
            hook();
        }
    }

    /// Whether this lane is paused: the global pause, or its own.
    pub fn is_paused(&self) -> bool {
        let own = self.paused.lock().unwrap_or_else(PoisonError::into_inner).own;
        own || self.family.global_paused.load(Ordering::SeqCst)
    }

    /// Whether this lane is paused itself (its own pause, which a per-lane toggle sets), not the run's global pause.
    pub fn is_own_paused(&self) -> bool {
        self.paused.lock().unwrap_or_else(PoisonError::into_inner).own
    }

    /// Called before each unit of work: waits while paused. `false` means stop.
    pub fn checkpoint(&self) -> bool {
        self.checkpoint_until(&AtomicBool::new(false))
    }

    /// [`Control::checkpoint`], which also stops for `stop`, a stop of the caller's own (a pipeline's, set when its
    /// pass ends). Both are checked under the lane's pause lock: whoever sets `stop` and then calls [`Control::wake`]
    /// can't set it between this check and the wait.
    pub fn checkpoint_until(&self, stop: &AtomicBool) -> bool {
        let mut own = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if self.stop_requested() || stop.load(Ordering::SeqCst) {
                return false;
            }
            if !self.waits(&own) {
                return true;
            }
            let _mark = self.wait_mark(&own);
            own = self.resumed.wait(own).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// [`Control::checkpoint`], waiting at most `wait` while paused: [`Checkpoint::Paused`] when the pause still holds
    /// then. For a pass that holds something a long pause must not keep (a scan's lease, renewed between waits).
    pub fn checkpoint_within(&self, wait: Duration) -> Checkpoint {
        let deadline = Instant::now() + wait;
        let mut own = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if self.stop_requested() {
                return Checkpoint::Stop;
            }
            if !self.waits(&own) {
                return Checkpoint::Go;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Checkpoint::Paused;
            }
            let _mark = self.wait_mark(&own);
            own = self.resumed.wait_timeout(own, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// Wakes this lane's paused checkpoints to look at their stops again, without resuming: one whose own stop was set
    /// ([`Control::checkpoint_until`]) returns, the others wait on.
    pub fn wake(&self) {
        let _own = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
        self.resumed.notify_all();
    }

    /// [`Control::wake`] for every lane of the run, the root's included.
    fn wake_family(&self) {
        self.wake();
        for lane in self.members() {
            lane.wake();
        }
    }

    /// Holds this lane: it waits at its checkpoints, and [`Control::begin_round`] keeps it from starting a round, until the
    /// hold is dropped. Unlike a pause a hold is not the user's: [`Control::is_paused`] says what the user set. Holds
    /// count, and each guard gives back its own. A caller that needs the lane to have stopped asks it to stop as well
    /// ([`Control::request_stop`]), and waits for its round to end ([`Control::wait_idle`]): a hold placed before that
    /// wait keeps the lane from starting another round.
    pub fn hold(self: &Arc<Self>) -> Hold {
        let holds = {
            let mut own = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
            own.holds += 1;
            self.stamp_clock(&own, Instant::now());
            own.holds
        };
        tracing::debug!(lane = self.lane.0, run = self.family.run, holds, "job.hold: the lane is held");
        self.changed();
        Hold { ctl: Arc::clone(self), since: Instant::now() }
    }

    /// Admits a round of this lane, or `None` when `quit` is asked first. The lane waits, under its pause lock, while it
    /// is held ([`Control::hold`]) or `blocked` says it is (a removal's park on its volumes). `blocked` runs under that
    /// lock, so the check and the admission are one step: a hold placed before the check is seen by it, and one placed
    /// after the admission waits for the round to end ([`Control::wait_idle`]). `blocked` must not call this lane's own
    /// methods, which take the lock. The lane's own stop is cleared at admission: a stop asked before the round is the
    /// round's own work, and a stop asked after it stops the round. The lane is in a round until the returned [`Round`]
    /// drops. Whoever releases what `blocked` waits for wakes the lane ([`Control::wake`]).
    ///
    /// The returned [`Round`] says whether the admission waited, how long, and for what at first
    /// ([`Round::waited`]): the lane's `lane.admit` record.
    pub fn begin_round(&self, blocked: &dyn Fn() -> bool, quit: &dyn Fn() -> bool) -> Option<Round<'_>> {
        let mut own = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
        // When the wait began, for what, and the holds on the lane then.
        let mut waited: Option<(Instant, Admission, u32)> = None;
        loop {
            if quit() {
                return None;
            }
            let reason = if own.holds > 0 {
                Admission::Hold
            } else if blocked() {
                Admission::Park
            } else {
                break;
            };
            let first = *waited.get_or_insert_with(|| (Instant::now(), reason, own.holds));
            let _parked = pg_span::parked_for(first.1.name());
            own = self.resumed.wait(own).unwrap_or_else(PoisonError::into_inner);
        }
        self.stop.store(false, Ordering::SeqCst);
        own.running = true;
        let waited = waited.map(|(since, reason, holds)| Waited { reason, waited: since.elapsed(), holds });
        Some(Round { ctl: self, waited })
    }

    /// Whether the lane is in a round now: from [`Control::begin_round`] to the drop of its [`Round`].
    pub fn in_round(&self) -> bool {
        self.paused.lock().unwrap_or_else(PoisonError::into_inner).running
    }

    /// Waits until the lane is not in a round, for as long as `stop` (the caller's own control, not this lane's) is not
    /// asked for: `false` when `stop` was asked first. A hold keeps the lane from starting another round, so the wait is
    /// for the round in progress, which ends after its batch.
    ///
    /// The caller is parked while it waits (`round_end`), not idle: it is blocked on another thread's work by design, and
    /// the snapshot names it so.
    pub fn wait_idle(&self, stop: &Control) -> bool {
        let mut own = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
        while own.running {
            if stop.stop_requested() {
                return false;
            }
            let _parked = pg_span::parked_for("round_end");
            own = self.resumed.wait_timeout(own, IDLE_POLL).unwrap_or_else(PoisonError::into_inner).0;
        }
        true
    }

    /// A phase starts: its progress from 0 of `total`. It ends when the guard is dropped, however the pass leaves (a
    /// return, an error, a panic): the phase is idle then, and its span in the log carries the progress it ended with.
    pub fn begin(&self, phase: PassPhase, total: u64) -> PhaseGuard<'_> {
        self.start(Progress { phase, total, ..Progress::idle() })
    }

    /// A phase of a pass that can be resumed (D13) starts on `volumes` with what the pass has already settled there: its
    /// `done` and `failed` are the carried ones, its total is that `done` plus `remaining` (the work the pass has left), and
    /// the rate's window starts at the carried `done`, so the rate counts only the new work. With no entries for `volumes`
    /// it is [`Control::begin`] with `remaining`. The caller ends the carry with [`Control::phase_ends`].
    pub fn begin_resumed(&self, phase: PassPhase, remaining: u64, volumes: &[u64]) -> PhaseGuard<'_> {
        match self.family.carried_of(&phase, volumes) {
            None => self.begin(phase, remaining),
            Some(carried) => self.start(Progress {
                phase,
                total: carried.done.saturating_add(remaining),
                done: carried.done,
                failed: carried.failed,
                ..Progress::idle()
            }),
        }
    }

    /// The phase's carry on `volumes` ends (D13): when `complete`, its entries are cleared, so the next phase of the pass on
    /// them starts from 0; when not (the pass was stopped, or a round failed), they are kept for the next phase. Called
    /// before the phase's guard drops.
    pub fn phase_ends(&self, phase: &PassPhase, volumes: &[u64], complete: bool) {
        if complete {
            self.family.clear(phase, volumes);
        }
    }

    /// Starts a phase from `progress` (its `done` is what the pass carried, 0 for a fresh one).
    fn start(&self, progress: Progress) -> PhaseGuard<'_> {
        let now = Instant::now();
        // The phase's span: entered here, and held until the guard drops.
        let span = phase_span(&progress.phase, self.family.run);
        let entered = span.clone().entered();
        // The pauses and holds outlive phases: a phase that begins while paused starts with its clock stopped.
        let mut running = Running::begun(progress, now);
        // The rate's window starts at what was already done, so only the work after it is rated.
        running.marks = VecDeque::from([(Duration::ZERO, running.progress.done)]);
        {
            let own = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
            running.set_paused(self.waits(&own), now);
            self.progress.set(running);
        }
        self.changed();
        PhaseGuard { ctl: self, span, _entered: entered }
    }

    /// One file done: the phase's progress. What a resumed phase carries is what was stored, which is told apart
    /// ([`Control::carry`]).
    pub fn add(&self, bytes: usize, failed: bool) {
        self.update(|p| {
            p.done += 1;
            p.failed += u64::from(failed);
            p.bytes += count_u64(bytes);
        });
    }

    /// One file of `phase` on `volume` settled in the catalog, so the pass's list no longer holds it: the volume's entry
    /// counts it, and a resumed phase on that volume carries it (D13). A pass calls it once the transaction that settled
    /// the file has committed: a result that was run and not stored (a batch that failed or was discarded, a file changed
    /// since it was listed) stays in the list, and the resumed phase counts it there.
    pub fn carry(&self, phase: &PassPhase, volume: u64, failed: bool) {
        self.family.credit(volume, phase, failed);
    }

    /// Set the count directly (the scanner counts images found).
    pub fn set_done(&self, done: u64) {
        self.update(|p| p.done = done);
    }

    /// The expected total goes down by `skipped`: the items a feed skipped (a row it no longer lists, which the pass will
    /// not run), so that `done` reaches `total` when the pass is exhausted. A total of 0 (unknown) stays 0.
    pub fn lower_total(&self, skipped: u64) {
        self.update(|p| p.total = p.total.saturating_sub(skipped));
    }

    /// The expected total goes up by `found`: the items a feed found past the total it started with (a row added during the
    /// pass that the pass reads), so that `done` still reaches `total`.
    pub fn raise_total(&self, found: u64) {
        self.update(|p| p.total = p.total.saturating_add(found));
    }

    /// The folder a scan is on now (`PassPhase::Scan`); a no-op in any other phase.
    pub fn set_scan_folder(&self, folder: Location) {
        self.update(|p| {
            if let PassPhase::Scan { folder: on } = &mut p.phase {
                *on = folder;
            }
        });
    }

    fn update(&self, change: impl FnOnce(&mut Progress)) {
        pg_span::tick();
        self.progress.update(|running| running.change(Instant::now(), change));
        self.progress_changed();
    }

    /// The phase ended, and the phase is idle. Called by [`PhaseGuard`]'s drop. Returns the progress it ended with, and
    /// the time the phase was paused (its wall time less its working time). The phase's span carries both.
    fn finish(&self) -> (Progress, Duration) {
        let (ended, paused) = self.progress.update(|running| {
            let now = Instant::now();
            let wall = now.saturating_duration_since(running.started);
            let ended = std::mem::replace(running, Running::ended(now)).read(now);
            let paused = wall.saturating_sub(ended.elapsed);
            (ended, paused)
        });
        self.changed();
        (ended, paused)
    }

    /// The progress now, with the time its phase has run.
    pub fn snapshot(&self) -> Progress {
        self.progress.get().read(Instant::now())
    }

    /// The progress now, and the time since work last ran (`Running::since_work`), read together so the two agree.
    pub fn snapshot_since(&self) -> (Progress, Option<Duration>) {
        let now = Instant::now();
        let running = self.progress.get();
        (running.read(now), running.since_work(now))
    }

    /// Tells the hook that something changed that no progress event reports (a lane's label, a retired lane).
    pub fn announce(&self) {
        self.changed();
    }

    /// Every lane's progress now, the root's and the held lanes', in lane order. Called on the root.
    pub fn snapshots(&self) -> Vec<(LaneId, Progress)> {
        let mut out = vec![(self.lane, self.snapshot())];
        out.extend(self.members().iter().map(|lane| (lane.lane, lane.snapshot())));
        out.sort_by_key(|(id, _)| *id);
        out
    }
}

impl Default for Control {
    fn default() -> Control {
        Control::new()
    }
}

/// A hold on a lane ([`Control::hold`]): the lane waits until it is dropped.
pub struct Hold {
    ctl: Arc<Control>,
    /// When the hold was taken: its release says how long it held the lane (`job.hold`).
    since: Instant,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let holds = {
            let mut own = self.ctl.paused.lock().unwrap_or_else(PoisonError::into_inner);
            own.holds = own.holds.saturating_sub(1);
            self.ctl.resumed.notify_all();
            self.ctl.stamp_clock(&own, Instant::now());
            own.holds
        };
        tracing::debug!(
            lane = self.ctl.lane.0,
            run = self.ctl.family.run,
            holds,
            held_ms = u64::try_from(self.since.elapsed().as_millis()).unwrap_or(u64::MAX),
            "job.hold: a hold on the lane is released"
        );
        self.ctl.changed();
    }
}

/// What kept a round's admission waiting ([`Control::begin_round`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    /// A hold on the lane ([`Control::hold`]): a crop, a cut or a removal works on its volumes.
    Hold,
    /// The caller's `blocked` (a removal's park on the lane's volumes).
    Park,
}

impl Admission {
    /// The reason's name in the log and in the thread's wait mark.
    pub fn name(self) -> &'static str {
        match self {
            Admission::Hold => "hold",
            Admission::Park => "park",
        }
    }
}

/// How a round's admission waited: for what at first, how long in all, and the holds on the lane when the wait began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Waited {
    /// What kept the admission waiting when the wait began.
    pub reason: Admission,
    /// How long the admission waited.
    pub waited: Duration,
    /// The holds on the lane when the wait began.
    pub holds: u32,
}

/// A round of a lane, admitted by [`Control::begin_round`]: the lane is in a round until this is dropped.
#[must_use = "the lane is in a round until the guard drops: bind it (`let _round = ...`) for the round's length"]
pub struct Round<'a> {
    ctl: &'a Control,
    waited: Option<Waited>,
}

impl Round<'_> {
    /// How the admission waited, or `None` when it was admitted at once.
    pub fn waited(&self) -> Option<Waited> {
        self.waited
    }
}

impl Drop for Round<'_> {
    fn drop(&mut self) {
        let mut own = self.ctl.paused.lock().unwrap_or_else(PoisonError::into_inner);
        own.running = false;
        self.ctl.resumed.notify_all();
    }
}

/// A phase in progress ([`Control::begin`]); dropping it ends the phase.
#[must_use = "the phase ends when the guard is dropped: bind it (`let _phase = ctl.begin(..)`) for the pass's length"]
pub struct PhaseGuard<'a> {
    ctl: &'a Control,
    /// The phase's span in the log: what the phase did, and its pauses, go on it when the guard drops.
    span: tracing::Span,
    /// The span entered for the phase's length, so what the phase's code logs or waits on is in it.
    _entered: EnteredSpan,
}

impl Drop for PhaseGuard<'_> {
    fn drop(&mut self) {
        let (ended, paused) = self.ctl.finish();
        self.span.items(ended.done);
        self.span.failed(ended.failed);
        self.span.bytes(ended.bytes);
        self.span.total(ended.total);
        self.span.paused(paused);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    /// The second a ten-minute pause ends at, in the clock tests that take their times from `at`: it starts at the tenth
    /// second, after ten files a second for ten seconds.
    const PAUSE_ENDS: u64 = 610;

    #[test]
    fn a_progress_read_has_the_time_its_phase_has_run() {
        let ctl = Control::new();
        let _phase = ctl.begin(PassPhase::Import, 4);
        std::thread::sleep(Duration::from_millis(20));
        let first = ctl.snapshot();
        assert!(first.elapsed >= Duration::from_millis(20), "{:?}", first.elapsed);
        std::thread::sleep(Duration::from_millis(5));
        assert!(ctl.snapshot().elapsed > first.elapsed, "read again, later");
    }

    #[test]
    fn the_rate_is_over_the_latest_window_and_the_marks_stay_few() {
        let t0 = Instant::now();
        let mut running = Running::begun(Progress { total: 1000, ..Progress::idle() }, t0);
        for s in 1..=60u64 {
            // 10 files a second for the first 30 s, then 2 a second.
            running.progress.done = if s <= 30 { s * 10 } else { 300 + (s - 30) * 2 };
            running.mark(t0 + Duration::from_secs(s));
        }
        let read = running.read(t0 + Duration::from_secs(60));
        assert_eq!(read.elapsed, Duration::from_secs(60));
        assert_eq!(read.rate(), 2.0, "the last 30 s: 60 files");
        assert_eq!(read.eta(), 320.0, "640 files left at 2 a second");
        assert!(running.marks.len() <= 32, "{} marks", running.marks.len());
    }

    #[test]
    fn early_in_a_phase_the_window_is_the_whole_phase() {
        let t0 = Instant::now();
        let mut running = Running::begun(Progress { total: 100, ..Progress::idle() }, t0);
        running.progress.done = 50;
        running.mark(t0 + Duration::from_secs(5));
        assert_eq!(running.read(t0 + Duration::from_secs(5)).rate(), 10.0);
    }

    #[test]
    fn a_pause_stops_the_clock_and_the_rate_is_the_same_after_it() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut running = Running::begun(Progress { total: 1000, ..Progress::idle() }, t0);
        // 10 files a second for 10 s, then paused for 10 minutes with nothing finished.
        for s in 1..=10 {
            running.change(at(s), |p| p.done += 10);
        }
        let before = running.read(at(10));
        running.set_paused(true, at(10));
        let during = running.read(at(PAUSE_ENDS));
        assert_eq!(during.elapsed, Duration::from_secs(10), "the clock stands still");
        assert_eq!(during.eta(), before.eta(), "the time left doesn't climb during a pause");
        running.set_paused(false, at(PAUSE_ENDS));
        // 10 files a second for 5 s after the pause.
        for s in 1..=5 {
            running.change(at(PAUSE_ENDS + s), |p| p.done += 10);
        }
        let after = running.read(at(615));
        assert_eq!(after.elapsed, Duration::from_secs(15));
        assert_eq!(after.rate(), 10.0, "the pause took no working time");
    }

    #[test]
    fn files_that_finish_while_paused_are_not_in_the_rate() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut running = Running::begun(Progress { total: 1000, ..Progress::idle() }, t0);
        for s in 1..=10 {
            running.change(at(s), |p| p.done += 10);
        }
        running.set_paused(true, at(10));
        // Files already past their checkpoint still finish while paused.
        for _ in 0..40 {
            running.change(at(10), |p| p.done += 1);
        }
        running.set_paused(false, at(PAUSE_ENDS));
        let read = running.read(at(PAUSE_ENDS));
        assert_eq!(read.done, 140);
        assert_eq!(read.rate(), 10.0, "100 files in 10 s of working time, not 140");
    }

    #[test]
    fn a_repeated_pause_or_resume_changes_nothing() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut running = Running::begun(Progress::idle(), t0);
        running.set_paused(true, at(5));
        running.set_paused(true, at(7));
        running.set_paused(false, at(10));
        running.set_paused(false, at(20));
        assert_eq!(running.active(at(20)), Duration::from_secs(15), "only the first pause counts");
    }

    #[test]
    fn a_phase_that_begins_while_paused_starts_its_clock_at_the_resume() {
        let ctl = Control::new();
        ctl.set_paused(true);
        let _phase = ctl.begin(PassPhase::Import, 4);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(ctl.snapshot().elapsed, Duration::ZERO);
        ctl.set_paused(false);
        std::thread::sleep(Duration::from_millis(20));
        assert!(ctl.snapshot().elapsed >= Duration::from_millis(20));
    }

    #[test]
    fn a_paused_checkpoint_waits_for_the_resume() {
        let ctl = Arc::new(Control::new());
        ctl.set_paused(true);
        let (tx, rx) = mpsc::channel();
        let waiting = ctl.clone();
        let worker = std::thread::spawn(move || tx.send(waiting.checkpoint()).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        ctl.set_paused(false);
        assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap());
        worker.join().unwrap();
    }

    #[test]
    fn a_hold_stops_a_lane_at_its_checkpoints_but_is_not_the_users_pause() {
        let root = Control::new();
        let lane = root.lane();
        let hold = lane.hold();
        assert!(!lane.is_paused(), "a hold is not the user's pause");
        let (sent, got) = std::sync::mpsc::channel();
        let waiter = Arc::clone(&lane);
        let worker = std::thread::spawn(move || {
            sent.send(waiter.checkpoint()).unwrap();
        });
        assert!(got.recv_timeout(Duration::from_millis(100)).is_err(), "a held checkpoint waits");
        drop(hold);
        assert_eq!(got.recv_timeout(Duration::from_secs(5)), Ok(true), "the release lets it go on");
        worker.join().unwrap();
    }

    #[test]
    fn a_quit_ends_the_admission_wait_for_a_hold_and_the_hold_still_stands() {
        let root = Control::new();
        let lane = root.lane();
        let hold = lane.hold();
        let quit = AtomicBool::new(true);
        assert!(lane.begin_round(&|| false, &|| quit.load(Ordering::SeqCst)).is_none(), "a quit admits no round");
        assert_eq!(lane.checkpoint_within(Duration::ZERO), Checkpoint::Paused, "the hold still stands");
        drop(hold);
        assert_eq!(lane.checkpoint_within(Duration::ZERO), Checkpoint::Go);
    }

    /// A round waits while the lane is blocked (a park), and a wake after the block clears admits it.
    #[test]
    fn a_blocked_round_is_admitted_by_the_wake_that_follows_the_release() {
        let root = Control::new();
        let lane = root.lane();
        let blocked = Arc::new(AtomicBool::new(true));
        let (tx, rx) = mpsc::channel();
        let (waiting, flag) = (lane.clone(), blocked.clone());
        let worker = std::thread::spawn(move || {
            let admitted = waiting.begin_round(&|| flag.load(Ordering::SeqCst), &|| false).is_some();
            tx.send(admitted).unwrap();
        });
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err(), "a blocked round waits");
        blocked.store(false, Ordering::SeqCst);
        lane.wake();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(true), "the wake after the release admits it");
        worker.join().unwrap();
    }

    /// A hold and a stop issued while a round is being admitted. The admission runs `blocked` under the lane's pause
    /// lock, where a hold or a stop cannot be placed, so the holder's calls are made on a thread that the predicate
    /// starts: they wait for the admission to end. The holder then waits for the round, and sees the lane idle only
    /// after the round has ended; no round starts while its hold stands.
    #[test]
    fn a_hold_and_a_stop_issued_during_admission_are_seen_by_the_holder() {
        let root = Control::new();
        let lane = root.lane();
        let (report_tx, report_rx) = mpsc::channel::<(bool, Hold)>();
        let (holder, reporter) = (lane.clone(), report_tx);
        // The holder's thread is started inside the predicate, and kept until the test joins it.
        let started: std::cell::Cell<Option<std::thread::JoinHandle<()>>> = std::cell::Cell::new(None);
        let round = lane.begin_round(
            &|| {
                let (holder, reporter) = (holder.clone(), reporter.clone());
                let worker = std::thread::spawn(move || {
                    let hold = holder.hold();
                    holder.request_stop();
                    let idle = holder.wait_idle(&Control::new());
                    reporter.send((idle, hold)).unwrap();
                });
                started.set(Some(worker));
                false
            },
            &|| false,
        );
        assert!(round.is_some(), "the lane is admitted");
        assert!(report_rx.recv_timeout(Duration::from_millis(100)).is_err(), "the holder waits while the round runs");
        drop(round);
        let (idle, hold) = report_rx.recv_timeout(Duration::from_secs(5)).expect("the holder's wait ends");
        assert!(idle, "the holder's wait ends at idle, not at a stop");
        assert!(!lane.in_round(), "the round ended");
        let (tx, rx) = mpsc::channel();
        let waiting = lane.clone();
        let worker = std::thread::spawn(move || {
            let admitted = waiting.begin_round(&|| false, &|| false).is_some();
            tx.send(admitted).unwrap();
        });
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err(), "no round starts under the hold");
        drop(hold);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(true), "the release admits the round");
        worker.join().unwrap();
        started.into_inner().expect("the holder's thread was started").join().unwrap();
    }

    /// A stop requested before a round is admitted is that round's own work: admission clears it. A stop after the
    /// admission stops the round at its next checkpoint.
    #[test]
    fn admission_clears_an_earlier_stop_and_a_later_stop_reaches_the_round() {
        let root = Control::new();
        let lane = root.lane();
        lane.request_stop();
        let round = lane.begin_round(&|| false, &|| false).expect("admitted");
        assert!(lane.checkpoint(), "the stop before admission was cleared");
        lane.request_stop();
        assert!(!lane.checkpoint(), "a stop during the round stops it");
        drop(round);
    }

    #[test]
    fn a_stop_wakes_a_paused_checkpoint() {
        let ctl = Arc::new(Control::new());
        ctl.set_paused(true);
        let (tx, rx) = mpsc::channel();
        let waiting = ctl.clone();
        let worker = std::thread::spawn(move || tx.send(waiting.checkpoint()).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        ctl.request_stop();
        assert!(!rx.recv_timeout(Duration::from_secs(5)).unwrap());
        worker.join().unwrap();
    }

    #[test]
    fn waking_a_paused_checkpoint_stops_only_the_one_whose_own_stop_is_set() {
        let ctl = Arc::new(Control::new());
        ctl.set_paused(true);
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (own, other) = (tx.clone(), tx);
        let (waiting, flag) = (ctl.clone(), stop.clone());
        let own_worker = std::thread::spawn(move || own.send(("own", waiting.checkpoint_until(&flag))).unwrap());
        let waiting = ctl.clone();
        let other_worker = std::thread::spawn(move || other.send(("other", waiting.checkpoint())).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        stop.store(true, Ordering::SeqCst);
        ctl.wake();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), ("own", false));
        // The other is still paused: the wake is not a resume.
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        ctl.set_paused(false);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), ("other", true));
        own_worker.join().unwrap();
        other_worker.join().unwrap();
    }

    #[test]
    fn a_bounded_checkpoint_says_paused_after_its_wait_and_goes_or_stops_at_once() {
        let ctl = Control::new();
        assert_eq!(ctl.checkpoint_within(Duration::from_secs(5)), Checkpoint::Go);
        ctl.set_paused(true);
        let began = Instant::now();
        assert_eq!(ctl.checkpoint_within(Duration::from_millis(30)), Checkpoint::Paused);
        assert!(began.elapsed() >= Duration::from_millis(30), "{:?}", began.elapsed());
        ctl.request_stop();
        assert_eq!(ctl.checkpoint_within(Duration::from_secs(5)), Checkpoint::Stop);
    }

    #[test]
    fn a_ledger_change_calls_its_hook_and_nothing_without_one() {
        let ctl = Control::new();
        ctl.ledger_changed();
        // One entry per call of the hook: the hook may run on any thread that announces a change.
        let calls = Arc::new(Mutex::new(Vec::new()));
        let counted = calls.clone();
        ctl.on_ledger_change(move || counted.lock().unwrap().push(())).unwrap();
        ctl.ledger_changed();
        ctl.ledger_changed();
        assert_eq!(calls.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_burst_of_file_changes_reaches_the_hook_a_few_times_and_the_phase_edges_always_do() {
        let ctl = Control::new();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let counted = calls.clone();
        ctl.on_change(move || counted.lock().unwrap().push(())).unwrap();
        let phase = ctl.begin(PassPhase::Import, 1000);
        assert_eq!(calls.lock().unwrap().len(), 1, "the phase's begin always reaches the hook");
        for _ in 0..1000 {
            ctl.add(1, false);
        }
        let during = calls.lock().unwrap().len();
        assert!(during <= 3, "a burst within the notice interval is a notice or two, not {during}");
        drop(phase);
        assert_eq!(calls.lock().unwrap().len(), during + 1, "the phase's end always reaches the hook");
    }

    /// The progress is read from `snapshot` while the phase runs; the phase's span carries the progress it ended with, and
    /// the phase is idle once its guard drops. The total of 25 is this test's own: the resumed phases of the other tests
    /// also make `phase.import` spans while this capture runs (a resumed phase's total is its carried count plus what is
    /// left, 10 among them), so the span is found by a total no other test's phase reaches.
    #[test]
    fn a_dropped_phase_guard_ends_its_span_with_the_progress_and_goes_idle() {
        let ctl = Control::new();
        // The records capture: the phase's counters (items, failed, bytes, total) are events the file layer reads into the
        // span's end record, so the end record is where they are checked.
        let (_, records) = pg_testkit::capture_records(|| {
            let phase = ctl.begin(PassPhase::Import, 25);
            ctl.add(5, false);
            ctl.add(7, true);
            let during = ctl.snapshot();
            assert_eq!((during.phase.clone(), during.done, during.failed, during.bytes), (PassPhase::Import, 2, 1, 12));
            drop(phase);
        });
        assert_eq!(ctl.snapshot().phase, PassPhase::Idle);
        let end = records
            .iter()
            .find(|r| r["kind"] == "end" && r["msg"] == "phase.import" && r["fields"]["total"] == 25)
            .expect("the phase's span end is recorded");
        assert_eq!(end["items"], 2);
        assert_eq!(end["failed"], 1);
        assert_eq!(end["bytes"], 12);
    }

    #[test]
    fn a_pass_that_fails_or_panics_still_ends_its_phase() {
        let ctl = Control::new();
        let pass = |fail: bool| -> Result<(), &'static str> {
            let _phase = ctl.begin(PassPhase::Borders, 3);
            if fail {
                return Err("the pass failed");
            }
            Ok(())
        };
        assert!(pass(true).is_err());
        assert_eq!(ctl.snapshot().phase, PassPhase::Idle);
        let panicked = crate::panics::catch(std::panic::AssertUnwindSafe(|| {
            let _phase = ctl.begin(PassPhase::Crop, 1);
            panic!("the pass panicked");
        }));
        assert!(panicked.is_err());
        assert_eq!(ctl.snapshot().phase, PassPhase::Idle);
    }

    #[test]
    fn since_work_is_none_before_a_phase_ends_then_zero_while_one_runs_then_grows() {
        let ctl = Control::new();
        assert_eq!(ctl.snapshot_since().1, None, "no phase has ended yet");
        let phase = ctl.begin(PassPhase::Import, 10);
        assert_eq!(ctl.snapshot_since().1, Some(Duration::ZERO), "a phase runs");
        drop(phase);
        std::thread::sleep(Duration::from_millis(20));
        let (p, since) = ctl.snapshot_since();
        assert_eq!(p.phase, PassPhase::Idle);
        assert!(since.is_some_and(|s| s >= Duration::from_millis(20)), "the time since the phase ended grows");
        let _again = ctl.begin(PassPhase::Hashes, 1);
        assert_eq!(ctl.snapshot_since().1, Some(Duration::ZERO), "a new phase resets it");
    }

    #[test]
    fn since_work_ends_with_a_panicking_phase_and_a_lane_keeps_its_own() {
        let root = Control::new();
        let (a, b) = (root.lane(), root.lane());
        let panicked = crate::panics::catch(std::panic::AssertUnwindSafe(|| {
            let _phase = a.begin(PassPhase::Import, 1);
            panic!("the pass panicked");
        }));
        assert!(panicked.is_err());
        assert!(a.snapshot_since().1.is_some(), "the panic still ended the phase");
        assert_eq!(b.snapshot_since().1, None, "a sibling that never worked has no time since work");
    }

    #[test]
    fn a_lane_pause_leaves_its_siblings_running() {
        let root = Control::new();
        let (a, b) = (root.lane(), root.lane());
        a.set_paused(true);
        assert!(a.is_paused());
        assert!(!b.is_paused(), "a sibling is not paused");
        let (tx, rx) = mpsc::channel();
        let waiting = a.clone();
        let worker = std::thread::spawn(move || tx.send(waiting.checkpoint()).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err(), "the paused lane waits");
        assert!(b.checkpoint(), "the sibling goes on");
        a.set_paused(false);
        assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap());
        worker.join().unwrap();
    }

    #[test]
    fn a_global_pause_reaches_every_lane_and_stops_their_clocks() {
        let root = Control::new();
        let lane = root.lane();
        let _phase = lane.begin(PassPhase::Import, 4);
        root.set_paused(true);
        assert!(lane.is_paused(), "the lane waits for the global pause");
        let before = lane.snapshot().elapsed;
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(lane.snapshot().elapsed, before, "the lane's clock stands still");
        root.set_paused(false);
        assert!(!lane.is_paused());
    }

    #[test]
    fn a_lane_stop_leaves_its_siblings_and_the_root_stop_reaches_every_lane() {
        let root = Control::new();
        let (a, b) = (root.lane(), root.lane());
        a.request_stop();
        assert!(a.stop_requested());
        assert!(!b.stop_requested(), "a sibling keeps going");
        root.request_stop();
        assert!(b.stop_requested(), "the root's stop reaches every lane");
        assert!(!a.checkpoint(), "a stopped lane's checkpoint says stop");
    }

    /// A lane's phase is its own: the root's progress does not move, and the lane's span is named for its phase. The total
    /// of 7 is this test's own, so its span is told from the other tests' phases.
    #[test]
    fn a_lanes_phase_is_its_own_and_its_span_names_the_phase() {
        let root = Control::new();
        let lane = root.lane();
        let (_, records) = pg_testkit::capture_records(|| {
            let phase = lane.begin(PassPhase::Import, 7);
            // One file done (`add` counts a file, whatever its bytes).
            lane.add(3, false);
            assert_eq!(lane.snapshot().done, 1);
            assert_eq!(root.snapshot().phase, PassPhase::Idle, "a lane's phase is not the root's");
            drop(phase);
        });
        let spans = records
            .iter()
            .filter(|r| r["kind"] == "end" && r["msg"] == "phase.import" && r["fields"]["total"] == 7)
            .count();
        assert_eq!(spans, 1, "one phase, one span");
    }

    /// A change the throttle holds back reaches the hook by a trailing call, with no later change to carry it.
    #[test]
    fn a_held_change_reaches_the_hook_without_a_later_change() {
        let ctl = Control::new();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let counted = calls.clone();
        ctl.on_change(move || counted.lock().unwrap().push(())).unwrap();
        let _phase = ctl.begin(PassPhase::Import, 1000);
        // The phase's begin reaches the hook (1). The first change of the count does at once (2). The second falls within
        // the notice interval, is held back, and no change follows it: its trailing call is the third (3).
        ctl.add(1, false);
        ctl.add(1, false);
        assert_eq!(ctl.snapshot().done, 2, "both changes are in the progress");
        pg_testkit::wait_until(
            Duration::from_secs(5),
            || "the held change reaches the hook",
            || calls.lock().unwrap().len() >= 3,
        );
    }

    #[test]
    fn snapshots_lists_the_root_and_its_held_lanes_in_lane_order() {
        let root = Control::new();
        let first = root.lane();
        let second = root.lane();
        let lanes: Vec<LaneId> = root.snapshots().into_iter().map(|(id, _)| id).collect();
        assert_eq!(lanes, vec![LaneId::ROOT, first.lane_id(), second.lane_id()]);
        drop(second);
        assert_eq!(root.snapshots().len(), 2, "a lane nothing holds is forgotten");
    }

    /// One import file on `volume` run and then stored: it is in the phase's progress and in the volume's carry.
    fn stored(ctl: &Control, volume: u64, failed: bool) {
        ctl.add(0, failed);
        ctl.carry(&PassPhase::Import, volume, failed);
    }

    #[test]
    fn a_file_run_and_not_stored_is_not_carried() {
        let ctl = Control::new();
        stopped_pass(&ctl);
        let guard = ctl.begin_resumed(PassPhase::Import, 7, &[1]);
        ctl.add(0, false);
        assert_eq!(ctl.snapshot().done, 4, "the progress counts it");
        ctl.phase_ends(&PassPhase::Import, &[1], false);
        drop(guard);
        let guard = ctl.begin_resumed(PassPhase::Import, 7, &[1]);
        assert_eq!((ctl.snapshot().done, ctl.snapshot().total), (3, 10), "it is still among the seven left");
        drop(guard);
    }

    /// A pass that settled three files on volume 1 and two on volume 2, then stopped not complete on volume 1 (D13).
    fn stopped_pass(ctl: &Control) {
        let guard = ctl.begin(PassPhase::Import, 10);
        for _ in 0..3 {
            stored(ctl, 1, false);
        }
        for _ in 0..2 {
            stored(ctl, 2, false);
        }
        ctl.phase_ends(&PassPhase::Import, &[1], false);
        drop(guard);
    }

    #[test]
    fn a_resumed_phase_starts_at_what_its_volume_settled() {
        let ctl = Control::new();
        stopped_pass(&ctl);
        let guard = ctl.begin_resumed(PassPhase::Import, 7, &[1]);
        let now = ctl.snapshot();
        assert_eq!((now.done, now.total), (3, 10), "the carried three, and the seven left");
        drop(guard);
    }

    #[test]
    fn a_resumed_phase_rates_only_the_work_after_its_start() {
        let ctl = Control::new();
        stopped_pass(&ctl);
        let guard = ctl.begin_resumed(PassPhase::Import, 7, &[1]);
        let start = ctl.snapshot();
        assert_eq!(start.since.done, start.done, "the window starts at the carried count");
        stored(&ctl, 1, false);
        stored(&ctl, 1, false);
        let later = ctl.snapshot();
        assert_eq!(later.done - later.since.done, 2, "two new files are the window's work, not the carried five");
        drop(guard);
    }

    #[test]
    fn a_phase_that_ends_not_complete_is_carried_into_the_next() {
        let ctl = Control::new();
        stopped_pass(&ctl);
        let guard = ctl.begin_resumed(PassPhase::Import, 7, &[1]);
        stored(&ctl, 1, false);
        ctl.phase_ends(&PassPhase::Import, &[1], false);
        drop(guard);
        let guard = ctl.begin_resumed(PassPhase::Import, 6, &[1]);
        assert_eq!(ctl.snapshot().done, 4, "the three carried and the one settled since");
        drop(guard);
    }

    #[test]
    fn a_complete_end_clears_the_volume_entries_and_the_next_phase_starts_from_zero() {
        let ctl = Control::new();
        stopped_pass(&ctl);
        let guard = ctl.begin_resumed(PassPhase::Import, 7, &[1]);
        ctl.phase_ends(&PassPhase::Import, &[1], true);
        drop(guard);
        let guard = ctl.begin_resumed(PassPhase::Import, 4, &[1]);
        assert_eq!((ctl.snapshot().done, ctl.snapshot().total), (0, 4), "volume 1's entry was cleared");
        drop(guard);
        let guard = ctl.begin_resumed(PassPhase::Import, 3, &[2]);
        assert_eq!(ctl.snapshot().done, 2, "volume 2 was not complete: its entry is kept");
        drop(guard);
    }

    #[test]
    fn a_lane_over_two_volumes_sums_their_entries() {
        let ctl = Control::new();
        stopped_pass(&ctl);
        let guard = ctl.begin_resumed(PassPhase::Import, 1, &[1, 2]);
        let sum = ctl.snapshot();
        assert_eq!((sum.done, sum.total), (5, 6), "three on volume 1 and two on volume 2");
        drop(guard);
    }

    /// Two lanes of one job, each on its own volume, become one lane over both (a merge): the new lane's phase carries what
    /// each settled, since the progress is the volumes', not the lanes' (D13).
    #[test]
    fn a_lane_made_of_two_carries_what_each_settled() {
        let root = Control::new();
        for (volume, files) in [(1, 3), (2, 2)] {
            let lane = root.lane();
            let guard = lane.begin_resumed(PassPhase::Import, 10, &[volume]);
            for file in 0..files {
                stored(&lane, volume, file == 0);
            }
            lane.phase_ends(&PassPhase::Import, &[volume], false);
            drop(guard);
        }
        let merged = root.lane();
        let guard = merged.begin_resumed(PassPhase::Import, 15, &[1, 2]);
        let sum = merged.snapshot();
        assert_eq!((sum.done, sum.failed, sum.total), (5, 2, 20), "both lanes' files, and the fifteen left");
        merged.phase_ends(&PassPhase::Import, &[1, 2], true);
        drop(guard);
        let again = root.lane();
        let guard = again.begin_resumed(PassPhase::Import, 4, &[1, 2]);
        assert_eq!((again.snapshot().done, again.snapshot().total), (0, 4), "its end is both volumes' end");
        drop(guard);
    }

    #[test]
    fn a_resumed_phase_begun_while_paused_keeps_its_carry() {
        let ctl = Control::new();
        stopped_pass(&ctl);
        ctl.set_paused(true);
        let guard = ctl.begin_resumed(PassPhase::Import, 7, &[1]);
        assert_eq!((ctl.snapshot().done, ctl.snapshot().total), (3, 10), "paused does not drop the carry");
        drop(guard);
    }

    #[test]
    fn a_volume_with_no_entries_begins_as_a_fresh_phase() {
        let ctl = Control::new();
        let guard = ctl.begin_resumed(PassPhase::Import, 4, &[9]);
        assert_eq!((ctl.snapshot().done, ctl.snapshot().total), (0, 4));
        drop(guard);
    }
}
