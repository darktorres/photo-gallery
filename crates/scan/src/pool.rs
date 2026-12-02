//! The workers' pool: the folders the walk offers for listing ahead, and what the workers have listed. Only the pool's own
//! state is under its lock: no catalog read or write is made under it.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use pg_jobs::control::Control;

use crate::job::{Job, Key, Outcome};

/// The look-ahead window: the most folders the workers may have offered at once (the pool holds at most this many jobs).
pub(crate) const AHEAD: usize = 50_000;

pub(crate) struct Pool {
    state: Mutex<PoolState>,
    /// Signalled when a folder is offered, a listing is delivered, the walk resumes, or the pool stops.
    pub(crate) changed: Condvar,
}

#[derive(Default)]
pub(crate) struct PoolState {
    /// The offered folders no worker has taken, in walk order.
    pub(crate) pending: BTreeMap<Key, Job>,
    /// The folders a worker is listing, with its progress (the entries it has listed).
    pub(crate) taken: BTreeMap<Key, Arc<AtomicU64>>,
    /// The listings delivered and not yet consumed by the walk.
    pub(crate) results: BTreeMap<Key, Outcome>,
    /// The weight of `results`.
    pub(crate) held: usize,
    pub(crate) stopped: bool,
}

impl Pool {
    pub(crate) fn new() -> Pool {
        Pool { state: Mutex::new(PoolState::default()), changed: Condvar::new() }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, PoolState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Folders the workers may take, offered by the walk.
    pub(crate) fn add(&self, jobs: Vec<Job>) {
        if jobs.is_empty() {
            return;
        }
        let mut st = self.lock();
        for job in jobs {
            st.pending.insert(job.key.clone(), job);
        }
        drop(st);
        self.changed.notify_all();
    }

    /// Withdraws the offers of `keys` that no worker has taken: the walk lists those folders itself. A folder a worker is
    /// listing, or has listed, keeps its listing: the walk takes it when it comes to the folder.
    pub(crate) fn withdraw(&self, keys: &[Key]) {
        let mut st = self.lock();
        for key in keys {
            st.pending.remove(key);
        }
    }

    /// Drops every trace of folders the walk will never take (its frames a failed relist pushed): their offers, their
    /// listings held, and any listing a worker is making (which `deliver` then drops).
    pub(crate) fn discard(&self, keys: &[Key]) {
        let mut st = self.lock();
        for key in keys {
            st.pending.remove(key);
            st.taken.remove(key);
            if let Some(outcome) = st.results.remove(key) {
                st.held = st.held.saturating_sub(outcome.weight());
            }
        }
        drop(st);
        self.changed.notify_all();
    }

    pub(crate) fn pending_len(&self) -> usize {
        self.lock().pending.len()
    }

    /// The next folder for a worker: the first in walk order that no worker has taken, once the walk isn't paused and
    /// the listings held are under [`AHEAD`]. Waits for that. `None` once the pool or the walk has stopped.
    pub(crate) fn claim(&self, ctl: &Control) -> Option<(Job, Arc<AtomicU64>)> {
        let mut st = self.lock();
        loop {
            if st.stopped || ctl.stop_requested() {
                return None;
            }
            if !ctl.is_paused()
                && st.held < AHEAD
                && let Some((key, job)) = st.pending.pop_first()
            {
                let progress = Arc::new(AtomicU64::new(0));
                st.taken.insert(key, Arc::clone(&progress));
                return Some((job, progress));
            }
            let idle = pg_span::idle();
            st = self.changed.wait(st).unwrap_or_else(PoisonError::into_inner);
            drop(idle);
        }
    }

    /// A worker's listing of `key`, for the walk. Dropped once the pool stopped, or when the folder was discarded while it
    /// was listed (`discard` takes its `taken` mark).
    pub(crate) fn deliver(&self, key: &Key, outcome: Outcome) {
        let mut st = self.lock();
        let still_wanted = st.taken.remove(key).is_some();
        if st.stopped || !still_wanted {
            return;
        }
        st.held += outcome.weight();
        st.results.insert(key.clone(), outcome);
        drop(st);
        self.changed.notify_all();
    }

    /// Wakes the workers: the walk resumed, so they may take folders again.
    pub(crate) fn kick(&self) {
        self.changed.notify_all();
    }

    pub(crate) fn stop(&self) {
        self.lock().stopped = true;
        self.changed.notify_all();
    }

    /// The keys of the offers no worker has taken (the tests' reading).
    #[cfg(test)]
    pub(crate) fn offered_keys(&self) -> Vec<Key> {
        self.lock().pending.keys().cloned().collect()
    }
}
