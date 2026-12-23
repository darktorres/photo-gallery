//! A gate that holds a thread where a test wants it: a job, a reader or a worker reaches the gate and waits there until
//! the test opens it. The test knows when a thread has reached it, so it needs no sleep, and a test that fails opens the
//! gate as it unwinds, so no held thread keeps the process from ending.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How long [`Gate::reached`] waits before the test fails.
const REACHED_WITHIN: Duration = Duration::from_secs(30);

/// A gate's state: how many threads have reached it, and whether it is open.
#[derive(Debug, Default)]
struct State {
    reached: usize,
    open: bool,
}

#[derive(Debug, Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The test's side of a gate: it opens it. Dropping it opens it too.
#[derive(Debug)]
pub struct Gate(Arc<Shared>);

/// The held thread's side of a gate, one for each place that waits at it.
#[derive(Clone, Debug)]
pub struct GateWait(Arc<Shared>);

/// A closed gate: the side that opens it, and the side a thread waits at.
pub fn gate() -> (Gate, GateWait) {
    let shared = Arc::new(Shared::default());
    (Gate(Arc::clone(&shared)), GateWait(shared))
}

impl Gate {
    /// Waits until `threads` threads have reached the gate, now or before. Fails the test when they do not within a
    /// generous limit.
    #[track_caller]
    pub fn reached(&self, threads: usize) {
        let (state, _) = self
            .0
            .changed
            .wait_timeout_while(self.0.state(), REACHED_WITHIN, |state| state.reached < threads)
            .unwrap_or_else(PoisonError::into_inner);
        assert!(state.reached >= threads, "{} of {threads} threads reached the gate", state.reached);
    }

    /// Opens the gate for good: the threads at it go on, and a later one does not wait.
    pub fn open(&self) {
        self.0.state().open = true;
        self.0.changed.notify_all();
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.open();
    }
}

impl GateWait {
    /// Reaches the gate and waits until it is open.
    pub fn wait(&self) {
        let mut state = self.0.state();
        state.reached += 1;
        self.0.changed.notify_all();
        while !state.open {
            state = self.0.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_waits_at_the_gate_until_it_opens() {
        let (gate, wait) = gate();
        let held = std::thread::spawn(move || {
            wait.wait();
            wait.wait();
        });
        gate.reached(1);
        assert!(!held.is_finished());
        gate.open();
        gate.reached(2);
        held.join().unwrap();
    }

    #[test]
    fn a_dropped_gate_lets_its_threads_go() {
        let (gate, wait) = gate();
        let held = std::thread::spawn(move || wait.wait());
        drop(gate);
        held.join().unwrap();
    }
}
