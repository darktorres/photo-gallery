//! The window's drive events: one thread takes each change of the mount table and queues each registered model's re-render
//! for it. A model registers once and keeps its [`Registration`]; dropping that ends the registration with the model. What a
//! model is told is only that the table changed: its run reads the table itself (the app's `Snapshot`), so a change that
//! lands while a run waits is read by that run, and one that lands during a read queues one more run.
//!
//! Each model has a [`Gate`]. The thread queues a run only when the gate is idle, and the run clears the gate on the Qt
//! thread before it reads the table, which is what makes the coalescing safe: a change never comes between a read and the
//! clear unseen.

use std::collections::BTreeMap;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

/// A model's run gate: set while a run is queued for it, and cleared by the run before it reads the table.
#[derive(Clone, Default)]
pub struct Gate(Arc<AtomicBool>);

impl Gate {
    /// A gate with no run queued.
    pub fn new() -> Gate {
        Gate::default()
    }

    /// Called by a queued run on the Qt thread, before it reads the table: a change after this queues another run.
    pub fn taken(&self) {
        self.0.store(false, Ordering::SeqCst);
    }

    /// Sets the gate, and whether it was idle (so a run should be queued).
    fn queue_if_idle(&self) -> bool {
        !self.0.swap(true, Ordering::SeqCst)
    }
}

/// What a registered model queues: called on the events thread, it must only hand the run to the Qt thread.
type Queue = Box<dyn Fn() + Send + Sync>;

struct Entry {
    gate: Gate,
    queue: Queue,
}

#[derive(Default)]
struct Registry {
    next: AtomicU64,
    entries: Mutex<BTreeMap<u64, Arc<Entry>>>,
}

/// The registered models, and the thread that queues their runs for each change of the table.
#[derive(Clone, Default)]
pub struct MountEvents(Arc<Registry>);

impl MountEvents {
    /// Starts the thread that takes the table's changes: `recv` waits for the next one, and returns `None` when the watch
    /// is stopped, which ends the thread. An error when the thread can't be started.
    pub fn start(mut recv: impl FnMut() -> Option<()> + Send + 'static) -> io::Result<MountEvents> {
        let events = MountEvents::default();
        let thread_events = events.clone();
        // Named apart from the platform's `mount-events` helper: this thread hands the table's changes to the models.
        let worker = std::thread::Builder::new().name("mount-models".into()).spawn(move || {
            // The wait for the next change is idle: the thread has nothing to do until it comes.
            let mut next = move || {
                let _idle = pg_span::idle_for("mount_change");
                recv()
            };
            while next().is_some() {
                thread_events.dispatch();
            }
        })?;
        // The thread runs until the watch stops and nothing joins it: dropping its handle detaches it.
        drop(worker);
        Ok(events)
    }

    /// Registers a model. `queue` runs on the events thread when the model's gate was idle at a change, and once now, when
    /// the model registers (so the model renders what is there when it starts). `queue` must only hand the run on.
    pub fn register(&self, gate: Gate, queue: impl Fn() + Send + Sync + 'static) -> Registration {
        let id = self.0.next.fetch_add(1, Ordering::Relaxed);
        let entry = Arc::new(Entry { gate, queue: Box::new(queue) });
        let previous = lock(&self.0.entries).insert(id, Arc::clone(&entry));
        debug_assert!(previous.is_none(), "a registration's id is taken once");
        if entry.gate.queue_if_idle() {
            (entry.queue)();
        }
        Registration { registry: Arc::downgrade(&self.0), id }
    }

    /// Queues a run for each registered model whose gate is idle. The models are taken out of the lock first, so a `queue`
    /// that registers or drops a model does not deadlock.
    fn dispatch(&self) {
        let entries: Vec<Arc<Entry>> = lock(&self.0.entries).values().cloned().collect();
        for entry in entries {
            if entry.gate.queue_if_idle() {
                (entry.queue)();
            }
        }
    }
}

/// A model's registration: it lasts while this value does, and dropping it removes the model from the events.
pub struct Registration {
    registry: Weak<Registry>,
    id: u64,
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(registry) = self.registry.upgrade() {
            let removed = lock(&registry.entries).remove(&self.id);
            debug_assert!(removed.is_some(), "a registration's entry is there until it drops");
        }
    }
}

/// The lock of a registry, past a poison (its state is the map, which a panicking model did not leave half-changed).
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The runs a model's queue was asked for: the registering thread and the events thread both count them.
    #[derive(Default)]
    struct Runs {
        asked: usize,
    }

    /// A model's queue that counts the runs it is asked for, and the gate it runs with.
    fn counting(events: &MountEvents) -> (Registration, Gate, Arc<Mutex<Runs>>) {
        let gate = Gate::new();
        let runs = Arc::new(Mutex::new(Runs::default()));
        let queued = Arc::clone(&runs);
        let registration = events.register(gate.clone(), move || {
            lock(&queued).asked += 1;
        });
        (registration, gate, runs)
    }

    /// The runs asked for so far.
    fn runs_asked(runs: &Mutex<Runs>) -> usize {
        lock(runs).asked
    }

    #[test]
    fn a_new_registration_is_queued_once_when_it_registers() {
        let events = MountEvents::default();
        let (_model, _gate, runs) = counting(&events);
        assert_eq!(runs_asked(&runs), 1, "a model renders what is there when it starts");
    }

    #[test]
    fn a_change_queues_one_run_until_that_run_takes_the_gate() {
        let events = MountEvents::default();
        let (_model, gate, runs) = counting(&events);
        // Changes that come while the run is still queued join it: nothing more is queued.
        events.dispatch();
        events.dispatch();
        events.dispatch();
        assert_eq!(runs_asked(&runs), 1, "the queued run reads the table for all of them");
        // The run takes the gate before it reads; a change after that queues the next run.
        gate.taken();
        events.dispatch();
        assert_eq!(runs_asked(&runs), 2);
    }

    #[test]
    fn every_registered_model_is_queued_for_each_change() {
        let events = MountEvents::default();
        let (_a, gate_a, runs_a) = counting(&events);
        let (_b, _gate_b, runs_b) = counting(&events);
        gate_a.taken();
        events.dispatch();
        assert_eq!(runs_asked(&runs_a), 2);
        assert_eq!(runs_asked(&runs_b), 1, "the other model's run is still the one queued");
    }

    #[test]
    fn dropping_a_registration_ends_its_runs() {
        let events = MountEvents::default();
        let (model, gate, runs) = counting(&events);
        drop(model);
        gate.taken();
        events.dispatch();
        assert_eq!(runs_asked(&runs), 1, "a dropped model is not queued again");
    }

    #[test]
    fn a_registration_whose_events_are_gone_drops_cleanly() {
        // The events can be dropped before the registration: it then has nothing to remove, and must not panic.
        let events = MountEvents::default();
        let (model, _gate, _runs) = counting(&events);
        drop(events);
        drop(model);
    }

    #[test]
    fn the_thread_queues_a_run_for_each_change_it_takes() {
        let (send, changes) = std::sync::mpsc::channel::<()>();
        let events = MountEvents::start(move || changes.recv().ok()).unwrap();
        let (_model, gate, runs) = counting(&events);
        // The registration's own run is queued; the run takes the gate, so the next change queues another.
        gate.taken();
        send.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while runs_asked(&runs) < 2 {
            assert!(std::time::Instant::now() < deadline, "the change was not dispatched");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // Dropping the sender ends the thread: the watch being stopped looks the same to it.
        drop(send);
    }
}
