//! Each thread's movement: a [`Pulse`] per thread, in a thread-local and in a registry the watchdog reads from.
//!
//! A loop calls [`tick`] (or a tally adds an occurrence, or a SQLite statement steps) and emits nothing: the counter is
//! single-writer (the thread writes it, relaxed), so a bump is a load and a store. The subscriber reads the counters at
//! its own pace and credits the movement to the spans the thread is inside. A thread blocked in a wait marks it with
//! [`idle`], [`paused`] or [`parked`]; the guard counts the depth, so nested waits compose.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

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
    /// The [`mono_ms`](crate::mono_ms) instant the thread entered its current statement, or 0 when it is in none.
    in_sql_since: AtomicU64,
    note: Mutex<Option<String>>,
    frames: Mutex<Vec<u64>>,
    /// The subscriber's own record of the counter values it has already credited (its last reading).
    seen_progress: AtomicU64,
    /// The subscriber's own record of the SQL counter it has already credited.
    seen_sql: AtomicU64,
}

impl Pulse {
    fn new(tid: u64) -> Pulse {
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
        }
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

    /// The [`mono_ms`](crate::mono_ms) instant the current statement started, if the thread is in one.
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

/// Installs the subscriber's exit hook: called once for each thread's pulse as the thread ends. Later calls are ignored.
pub fn set_exit_hook(hook: fn(&Pulse)) {
    let _ = EXIT_HOOK.set(hook);
}

fn register_current() -> Arc<Pulse> {
    let pulse = Arc::new(Pulse::new(pg_platform::process::current_thread_id()));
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

fn bump(counter: impl FnOnce(&Pulse) -> &AtomicU64) {
    let _ = SLOT.try_with(|p| {
        // Single writer: only this thread writes its own counter, so a load and a store add up.
        let c = counter(p);
        c.store(c.load(Ordering::Relaxed).wrapping_add(1), Ordering::Relaxed);
    });
}

/// Sets the note of the calling thread: what it is doing now (a folder, a file, a statement's name). Cheap, and
/// shown by the watchdog for a stalled thread.
pub fn note(text: &str) {
    let _ = SLOT.try_with(|p| {
        *lock(&p.note) = Some(text.to_string());
    });
}

/// Which wait a [`Depth`] guard marks.
#[derive(Clone, Copy)]
enum Kind {
    Idle,
    Paused,
    Parked,
}

/// A wait marked on the calling thread. Dropping the guard ends the mark; nested marks count.
pub struct Depth {
    pulse: Option<Arc<Pulse>>,
    kind: Kind,
}

fn mark(kind: Kind) -> Depth {
    let pulse = current();
    if let Some(p) = &pulse {
        counter_of(p, kind).fetch_add(1, Ordering::Relaxed);
    }
    Depth { pulse, kind }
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
            counter_of(p, self.kind).fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// The calling thread waits for work or a message: idle. A thread idle with nothing else moving is not stalled, it is
/// waiting. Mark the blocking call's duration with the guard.
pub fn idle() -> Depth {
    mark(Kind::Idle)
}

/// The calling thread waits because the user paused the work: not a stall, whatever the other threads do.
pub fn paused() -> Depth {
    mark(Kind::Paused)
}

/// The calling thread waits by design, under a hold or on an offline volume: exempt from the stall rule, and named as
/// parked in the snapshot.
pub fn parked() -> Depth {
    mark(Kind::Parked)
}

/// A SQLite statement the calling thread is inside: its name is the thread's note, and the statement's age is shown
/// from its start. Dropping the guard ends it. The statement's handler ticks ([`sql_tick`]) count as its movement.
pub struct Statement {
    pulse: Option<Arc<Pulse>>,
    previous: Option<String>,
}

/// Enters the statement `name` on the calling thread (see [`Statement`]).
pub fn in_statement(name: &str) -> Statement {
    let pulse = current();
    let mut previous = None;
    if let Some(p) = &pulse {
        bump(|p| &p.loop_progress);
        previous = lock(&p.note).replace(name.to_string());
        if p.in_sql.fetch_add(1, Ordering::Relaxed) == 0 {
            p.in_sql_since.store(crate::mono_ms().max(1), Ordering::Relaxed);
        }
    }
    Statement { pulse, previous }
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
