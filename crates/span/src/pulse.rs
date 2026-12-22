//! Each thread's movement: a [`Pulse`] per thread, in a thread-local and in a registry the watchdog reads from.
//!
//! A loop calls [`tick`] (or a tally adds an occurrence, or a SQLite statement steps) and emits nothing: the counter is
//! single-writer (the thread writes it, relaxed), so a bump is a load and a store. The subscriber reads the counters at
//! its own pace and credits the movement to the spans the thread is inside. A thread blocked in a wait marks it with
//! [`idle`], [`paused`] or [`parked`] (or [`idle_for`] and [`parked_for`], which name the reason); the guard counts the
//! depth, so nested waits compose, and the innermost wait's reason is the one shown.
//!
//! The pulse also holds the thread's open steps (the step stack its timers push and pop, read by the watchdog with no
//! lock) and the thread's name, captured when the pulse registers or set with [`set_thread_label`].

use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use crate::names;
use crate::steps::{OpenStep, StepKind, StepToken, Steps};
use crate::unit::Unit;

/// The reason a plain [`idle`], [`paused`] or [`parked`] wait carries.
const UNSPECIFIED: &str = "unspecified";

/// The next pulse's serial: unique in the process, so a thread id that the OS reuses is still a different thread here.
static SERIAL: AtomicU64 = AtomicU64::new(1);

/// Every live thread's pulse, as weak references: the thread-local holds the strong one, and a dead thread's entry is
/// pruned the next time a thread registers or the watchdog reads.
static REGISTRY: Mutex<Vec<Weak<Pulse>>> = Mutex::new(Vec::new());

/// Called once for each pulse as its thread ends (the subscriber credits the movement the thread made since its last
/// tick before the counters go). Set by the subscriber at install; optional.
static EXIT_HOOK: OnceLock<fn(&Pulse)> = OnceLock::new();

thread_local! {
    /// This thread's pulse. Created on first use; dropped with the thread.
    static SLOT: Arc<Pulse> = register_current();
}

/// One thread's movement counters and wait markers. Read through the accessors; written by the owning thread.
pub struct Pulse {
    tid: u64,
    serial: u64,
    loop_progress: AtomicU64,
    sql_ticks: AtomicU64,
    idle: AtomicU32,
    paused: AtomicU32,
    parked: AtomicU32,
    in_sql: AtomicU32,
    /// The `mono_ms` instant the thread entered its current statement, or 0 when it is in none.
    in_sql_since: AtomicU64,
    note: Mutex<Option<String>>,
    frames: Mutex<Vec<u64>>,
    /// The subscriber's own record of the counter values it has already credited (its last reading).
    seen_progress: AtomicU64,
    /// The subscriber's own record of the SQL counter it has already credited.
    seen_sql: AtomicU64,
    /// The thread's open steps.
    steps: Steps,
    /// The innermost wait's reason, as a name code (0: not waiting).
    wait_reason: AtomicU32,
    /// The waits (idle, paused, parked) open now, of every kind: the thread is in a wait while it is above 0.
    wait_depth: AtomicU32,
    /// When the outermost open wait began (`clock::mono_us`, at least 1), or 0 when the thread is in none.
    wait_since_us: AtomicU64,
    /// Microseconds of the waits that have ended, summed (nested waits count once: the outermost's span).
    waited_us: AtomicU64,
    /// The thread's name: its Rust name at registration, or the label it set.
    name: Mutex<Option<String>>,
}

impl Pulse {
    fn new(tid: u64, name: Option<String>) -> Pulse {
        Pulse {
            tid,
            serial: SERIAL.fetch_add(1, Ordering::Relaxed),
            loop_progress: AtomicU64::new(0),
            sql_ticks: AtomicU64::new(0),
            idle: AtomicU32::new(0),
            paused: AtomicU32::new(0),
            parked: AtomicU32::new(0),
            in_sql: AtomicU32::new(0),
            in_sql_since: AtomicU64::new(0),
            note: Mutex::new(None),
            frames: Mutex::new(Vec::new()),
            seen_progress: AtomicU64::new(0),
            seen_sql: AtomicU64::new(0),
            steps: Steps::new(),
            wait_reason: AtomicU32::new(0),
            wait_depth: AtomicU32::new(0),
            wait_since_us: AtomicU64::new(0),
            waited_us: AtomicU64::new(0),
            name: Mutex::new(name),
        }
    }

    /// Milliseconds the thread has spent in waits (idle, paused or parked) since it registered, the wait it is in now
    /// included: exact, from the marks' own starts and ends. The log takes its difference across a span's entry to tell
    /// the entry's active time from its wall time. Read on another thread, a wait that is ending may be seen a moment late.
    pub fn waited_ms(&self) -> f64 {
        let ended = self.waited_us.load(Ordering::Relaxed);
        let open = match self.wait_since_us.load(Ordering::Relaxed) {
            0 => 0,
            since => crate::clock::mono_us().saturating_sub(since),
        };
        crate::clock::ms_of_ns(ended.saturating_add(open).saturating_mul(1_000))
    }

    /// The thread's open steps, innermost last: a lock-free reading of its step stack (the outer
    /// [`STEP_DEPTH`](crate::STEP_DEPTH) of them when it is deeper; [`Pulse::step_depth`] says how deep).
    pub fn open_steps(&self) -> Vec<OpenStep> {
        self.steps.read()
    }

    /// How many steps the thread has open, including those past the recorded frames.
    pub fn step_depth(&self) -> u32 {
        self.steps.depth()
    }

    /// The innermost wait's reason while the thread is in a marked wait (`unspecified` for a plain [`idle`],
    /// [`paused`] or [`parked`]), or `None` when it is not waiting.
    pub fn wait_reason(&self) -> Option<&'static str> {
        match self.wait_reason.load(Ordering::Relaxed) {
            0 => None,
            code => Some(names::name(code).unwrap_or(UNSPECIFIED)),
        }
    }

    /// The thread's name: its Rust name when the pulse registered, or the label set with [`set_thread_label`]. `None`
    /// for a thread with neither (a Qt pool thread that has not labelled itself).
    pub fn name(&self) -> Option<String> {
        lock(&self.name).clone()
    }

    /// The OS thread id (0 where the platform has none).
    pub fn tid(&self) -> u64 {
        self.tid
    }

    /// The pulse's serial: unique per thread in the process.
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// Loop bumps (ticks, tally occurrences, statement starts) so far.
    pub fn loop_progress(&self) -> u64 {
        self.loop_progress.load(Ordering::Relaxed)
    }

    /// SQLite handler steps so far.
    pub fn sql_ticks(&self) -> u64 {
        self.sql_ticks.load(Ordering::Relaxed)
    }

    /// Whether the thread is inside an idle wait (a channel receive, a condvar wait for work).
    pub fn is_idle(&self) -> bool {
        self.idle.load(Ordering::Relaxed) > 0
    }

    /// Whether the thread is inside a user pause (the checkpoint wait).
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed) > 0
    }

    /// Whether the thread is parked by design (a wait under a hold, a removal waiting on an offline volume).
    pub fn is_parked(&self) -> bool {
        self.parked.load(Ordering::Relaxed) > 0
    }

    /// Whether the thread is inside a SQLite statement it started with [`in_statement`].
    pub fn is_in_sql(&self) -> bool {
        self.in_sql.load(Ordering::Relaxed) > 0
    }

    /// The `mono_ms` instant the current statement started, if the thread is in one.
    pub fn in_sql_since(&self) -> Option<u64> {
        match self.in_sql_since.load(Ordering::Relaxed) {
            0 => None,
            since => Some(since),
        }
    }

    /// What the thread is doing, as its owner last said (`note`), if it said anything.
    pub fn note(&self) -> Option<String> {
        lock(&self.note).clone()
    }

    /// The subscriber's stack of entered spans on this thread, innermost last, as it numbers them. Only the subscriber's
    /// span callbacks on this thread write it; the watchdog reads it.
    pub fn with_frames<R>(&self, f: impl FnOnce(&mut Vec<u64>) -> R) -> R {
        f(&mut lock(&self.frames))
    }

    /// The subscriber's own last reading of the loop counter, for crediting a bump once.
    pub fn seen_progress(&self) -> u64 {
        self.seen_progress.load(Ordering::Relaxed)
    }

    /// Records the subscriber's reading of the loop counter.
    pub fn set_seen_progress(&self, value: u64) {
        self.seen_progress.store(value, Ordering::Relaxed);
    }

    /// The subscriber's own last reading of the SQL counter, for crediting a step once.
    pub fn seen_sql(&self) -> u64 {
        self.seen_sql.load(Ordering::Relaxed)
    }

    /// Records the subscriber's reading of the SQL counter.
    pub fn set_seen_sql(&self, value: u64) {
        self.seen_sql.store(value, Ordering::Relaxed);
    }
}

impl Drop for Pulse {
    fn drop(&mut self) {
        if let Some(hook) = EXIT_HOOK.get() {
            hook(self);
        }
    }
}

/// Installs the subscriber's exit hook: called once for each thread's pulse as the thread ends. Later calls are ignored
/// (a `debug` record says so).
pub fn set_exit_hook(hook: fn(&Pulse)) {
    if EXIT_HOOK.set(hook).is_err() {
        tracing::debug!("set_exit_hook: a hook is already installed; this one is ignored");
    }
}

fn register_current() -> Arc<Pulse> {
    let name = std::thread::current().name().map(str::to_string);
    let pulse = Arc::new(Pulse::new(pg_platform::process::current_thread_id(), name));
    let mut registry = lock(&REGISTRY);
    registry.retain(|w| w.strong_count() > 0);
    registry.push(Arc::downgrade(&pulse));
    pulse
}

/// The calling thread's pulse, if the thread is not tearing down.
pub fn current() -> Option<Arc<Pulse>> {
    SLOT.try_with(Arc::clone).ok()
}

/// Every live thread's pulse, cloned out of the registry under its lock, so a reader never holds the lock while it
/// reads a pulse.
pub fn snapshot() -> Vec<Arc<Pulse>> {
    let mut registry = lock(&REGISTRY);
    registry.retain(|w| w.strong_count() > 0);
    registry.iter().filter_map(Weak::upgrade).collect()
}

/// A bump of the calling thread's loop counter: this thread moved. Emits nothing; a thread at teardown is ignored.
pub fn tick() {
    bump(|p| &p.loop_progress);
}

/// A bump of the calling thread's SQL counter: a statement's handler stepped. Called by the SQLite progress handler.
pub fn sql_tick() {
    bump(|p| &p.sql_ticks);
}

/// Adds one to the calling thread's counter. A thread at teardown has no pulse, so its movement is not counted.
fn bump(counter: impl FnOnce(&Pulse) -> &AtomicU64) {
    SLOT.try_with(|p| {
        // Single writer: only this thread writes its own counter, so a load and a store add up.
        let c = counter(p);
        c.store(c.load(Ordering::Relaxed).wrapping_add(1), Ordering::Relaxed);
    })
    .unwrap_or_default();
}

/// Sets the note of the calling thread: what it is doing now (a folder, a file, a statement's name). Cheap, and
/// shown by the watchdog for a stalled thread.
pub fn note(text: &str) {
    SLOT.try_with(|p| {
        *lock(&p.note) = Some(text.to_string());
    })
    .unwrap_or_default();
}

/// Names the calling thread for the records: for a thread with no Rust name (Qt's pool threads), whose records would
/// otherwise show only `tid N`. Replaces the name captured at registration.
pub fn set_thread_label(label: &str) {
    SLOT.try_with(|p| {
        *lock(&p.name) = Some(label.to_string());
    })
    .unwrap_or_default();
}

/// Pushes a step on the calling thread's stack (`None` at thread teardown).
pub(crate) fn push_step(code: u32, kind: StepKind, since_us: u64, unit: Option<Unit>) -> Option<StepToken> {
    SLOT.try_with(|p| p.steps.push(code, kind, since_us, unit)).ok()
}

/// Pops the step of `token` from the calling thread's stack. The timer that popped it hands its time to the unit open
/// around it (`breakdown::child_closed`).
pub(crate) fn pop_step(token: StepToken) {
    SLOT.try_with(|p| p.steps.pop(token)).unwrap_or_default();
}

/// Sets the live items of the step of `token` on the calling thread's stack.
pub(crate) fn set_step_items(token: StepToken, items: u64) {
    SLOT.try_with(|p| p.steps.set_items(token, items)).unwrap_or_default();
}

/// The calling thread's step depth now.
pub(crate) fn step_depth_here() -> u32 {
    SLOT.try_with(|p| p.steps.depth()).unwrap_or(0)
}

/// Which wait a [`Depth`] guard marks.
#[derive(Clone, Copy)]
enum Kind {
    Idle,
    Paused,
    Parked,
}

/// A wait marked on the calling thread. Dropping the guard ends the mark (and restores the reason of the wait around
/// it); nested marks count. The guard is not `Send`: its marks are the thread's own counters, written only by that thread,
/// so it must end on the thread it began on.
pub struct Depth {
    pulse: Option<Arc<Pulse>>,
    kind: Kind,
    /// The reason code before this wait, restored when it ends.
    previous_reason: u32,
    _thread_bound: PhantomData<Rc<()>>,
}

fn mark(kind: Kind, reason: &'static str) -> Depth {
    let pulse = current();
    let mut previous_reason = 0;
    if let Some(p) = &pulse {
        // Single writer: only this thread opens and closes its own waits (the guard is not `Send`), and sets its own
        // reason.
        let counter = counter_of(p, kind);
        counter.store(counter.load(Ordering::Relaxed).wrapping_add(1), Ordering::Relaxed);
        if p.wait_depth.fetch_add(1, Ordering::Relaxed) == 0 {
            p.wait_since_us.store(crate::clock::mono_us().max(1), Ordering::Relaxed);
        }
        previous_reason = p.wait_reason.load(Ordering::Relaxed);
        p.wait_reason.store(names::code(reason), Ordering::Relaxed);
    }
    Depth { pulse, kind, previous_reason, _thread_bound: PhantomData }
}

fn counter_of(p: &Pulse, kind: Kind) -> &AtomicU32 {
    match kind {
        Kind::Idle => &p.idle,
        Kind::Paused => &p.paused,
        Kind::Parked => &p.parked,
    }
}

impl Drop for Depth {
    fn drop(&mut self) {
        if let Some(p) = &self.pulse {
            // Single writer, as in `mark`: this thread ends its own wait.
            let counter = counter_of(p, self.kind);
            counter.store(counter.load(Ordering::Relaxed).wrapping_sub(1), Ordering::Relaxed);
            // The outermost wait ends: its time joins the ended waits before the start is cleared, so a reader on another
            // thread sees it at most twice for a moment, never not at all.
            if p.wait_depth.fetch_sub(1, Ordering::Relaxed) == 1 {
                let since = p.wait_since_us.load(Ordering::Relaxed);
                if since > 0 {
                    let spent = crate::clock::mono_us().saturating_sub(since);
                    p.waited_us.store(p.waited_us.load(Ordering::Relaxed).saturating_add(spent), Ordering::Relaxed);
                }
                p.wait_since_us.store(0, Ordering::Relaxed);
            }
            p.wait_reason.store(self.previous_reason, Ordering::Relaxed);
        }
    }
}

/// The calling thread waits for work or a message: idle. A thread idle with nothing else moving is not stalled, it is
/// waiting. Mark the blocking call's duration with the guard. The reason shown is `unspecified`; prefer [`idle_for`].
pub fn idle() -> Depth {
    mark(Kind::Idle, UNSPECIFIED)
}

/// An idle wait with its reason (`pool.claim`, `channel.recv`): shown by the watchdog as the thread's wait reason while
/// the guard lives.
pub fn idle_for(reason: &'static str) -> Depth {
    mark(Kind::Idle, reason)
}

/// The calling thread waits because the user paused the work: not a stall, whatever the other threads do.
pub fn paused() -> Depth {
    mark(Kind::Paused, UNSPECIFIED)
}

/// The calling thread waits by design, under a hold or on an offline volume: exempt from the stall rule, and named as
/// parked in the snapshot. The reason shown is `unspecified`; prefer [`parked_for`].
pub fn parked() -> Depth {
    mark(Kind::Parked, UNSPECIFIED)
}

/// A parked wait with its reason (`lane.admit`, `removal.offline`): shown by the watchdog while the guard lives.
pub fn parked_for(reason: &'static str) -> Depth {
    mark(Kind::Parked, reason)
}

/// A SQLite statement the calling thread is inside: its name is the thread's note, and the statement's age is shown
/// from its start. Dropping the guard ends it. The statement's handler ticks ([`sql_tick`]) count as its movement. Not
/// `Send`, as [`Depth`] is: it ends on the thread it began on.
pub struct Statement {
    pulse: Option<Arc<Pulse>>,
    previous: Option<String>,
    _thread_bound: PhantomData<Rc<()>>,
}

/// Enters the statement `name` on the calling thread (see [`Statement`]).
pub fn in_statement(name: &str) -> Statement {
    let pulse = current();
    let mut previous = None;
    if let Some(p) = &pulse {
        bump(|p| &p.loop_progress);
        previous = lock(&p.note).replace(name.to_string());
        if p.in_sql.fetch_add(1, Ordering::Relaxed) == 0 {
            p.in_sql_since.store(crate::clock::mono_ms().max(1), Ordering::Relaxed);
        }
    }
    Statement { pulse, previous, _thread_bound: PhantomData }
}

impl Drop for Statement {
    fn drop(&mut self) {
        if let Some(p) = &self.pulse {
            if p.in_sql.fetch_sub(1, Ordering::Relaxed) == 1 {
                p.in_sql_since.store(0, Ordering::Relaxed);
            }
            *lock(&p.note) = self.previous.take();
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tick_moves_the_calling_threads_counter() {
        let before = current().map_or(0, |p| p.loop_progress());
        tick();
        tick();
        let after = current().map_or(0, |p| p.loop_progress());
        assert_eq!(after, before + 2);
    }

    #[test]
    fn a_wait_marks_and_unmarks_the_thread() {
        let me = current();
        let guard = idle();
        assert!(me.as_ref().is_some_and(|p| p.is_idle()));
        let nested = paused();
        assert!(me.as_ref().is_some_and(|p| p.is_paused()));
        drop(nested);
        drop(guard);
        assert!(me.as_ref().is_some_and(|p| !p.is_idle() && !p.is_paused()));
    }

    /// The wait clock is exact: a wait adds its own time, nested waits count once (the outermost's), the wait open now is
    /// included, and work outside a wait adds nothing.
    #[test]
    fn the_wait_clock_adds_each_outermost_wait_once() {
        let me = current().unwrap();
        let start = me.waited_ms();
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(me.waited_ms() - start < 1.0, "time outside a wait is not waited");
        let block = std::time::Instant::now();
        {
            let _outer = idle_for("pulse.test.clock");
            let _inner = parked_for("pulse.test.clock.inner");
            std::thread::sleep(std::time::Duration::from_millis(40));
            assert!(me.waited_ms() - start >= 40.0, "the open wait is counted while it runs");
        }
        let wall = block.elapsed().as_secs_f64() * 1000.0;
        let after = me.waited_ms() - start;
        // Counted twice, the two marks would add up to more than the block's own wall time, however late the sleep woke.
        assert!(after >= 40.0 && after <= wall + 1.0, "the nested waits counted once: {after} ms in {wall} ms");
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(me.waited_ms() - start - after < 1.0, "the clock stops when the wait ends");
    }

    #[test]
    fn a_nested_wait_shows_the_innermost_reason_and_restores_the_outer_one() {
        let me = current().unwrap();
        assert_eq!(me.wait_reason(), None);
        let outer = idle_for("pulse.test.outer");
        assert_eq!(me.wait_reason(), Some("pulse.test.outer"));
        let inner = parked_for("pulse.test.inner");
        assert_eq!(me.wait_reason(), Some("pulse.test.inner"));
        assert!(me.is_idle() && me.is_parked());
        drop(inner);
        assert_eq!(me.wait_reason(), Some("pulse.test.outer"));
        drop(outer);
        assert_eq!(me.wait_reason(), None);
        let plain = paused();
        assert_eq!(me.wait_reason(), Some("unspecified"));
        drop(plain);
    }

    #[test]
    fn a_thread_is_named_at_registration_and_can_be_relabelled() {
        let names = std::thread::Builder::new()
            .name("pulse-name-test".to_string())
            .spawn(|| {
                let me = current().unwrap();
                let first = me.name();
                set_thread_label("qt-pool-1");
                (first, me.name())
            })
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(names, (Some("pulse-name-test".to_string()), Some("qt-pool-1".to_string())));
    }

    #[test]
    fn a_statement_sets_and_restores_the_note() {
        note("folder a");
        {
            let _s = in_statement("seen_volumes");
            assert_eq!(current().and_then(|p| p.note()).as_deref(), Some("seen_volumes"));
            assert!(current().is_some_and(|p| p.is_in_sql()));
        }
        assert_eq!(current().and_then(|p| p.note()).as_deref(), Some("folder a"));
        assert!(current().is_some_and(|p| !p.is_in_sql()));
    }

    #[test]
    fn a_spawned_thread_is_registered_and_its_tick_is_its_own() {
        // Inside the thread: its own pulse is in the registry, and its two ticks are its own (no other thread's movement).
        let seen = std::thread::Builder::new()
            .name("span-test".to_string())
            .spawn(|| {
                tick();
                tick();
                let Some(mine) = current() else { return (false, 0) };
                let registered = snapshot().iter().any(|p| p.serial() == mine.serial());
                (registered, mine.loop_progress())
            })
            .map(|h| h.join().unwrap_or((false, 0)));
        assert_eq!(seen.ok(), Some((true, 2)));
    }
}
