//! The workers' pool: the folders the walk offers for listing ahead, and what the workers have listed. Only the pool's own
//! state is under its lock: no catalog read or write is made under it.
//!
//! The pool's depths are gauges (`scan.pool_pending`, `scan.pool_taken`, `scan.pool_held`): each pool adds what changed
//! of its own depths to process-wide sums as it changes them, under its lock, and takes its share back when it is dropped,
//! so the gauges read the walks in flight with one atomic load each.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use pg_jobs::control::Control;

use crate::job::{Job, Key, Outcome};

/// The look-ahead window: the most folders the workers may have offered at once (the pool holds at most this many jobs).
pub(crate) const AHEAD: usize = 50_000;

/// The offers no worker has taken, summed over the pools in flight: the gauge `scan.pool_pending`.
pub(crate) static PENDING: AtomicU64 = AtomicU64::new(0);
/// The folders the workers are listing, summed over the pools: the gauge `scan.pool_taken`.
pub(crate) static TAKEN: AtomicU64 = AtomicU64::new(0);
/// The weight of the listings delivered and not yet consumed (their entries), summed over the pools: `scan.pool_held`.
pub(crate) static HELD: AtomicU64 = AtomicU64::new(0);

pub(crate) struct Pool {
    state: Mutex<PoolState>,
    /// Signalled when a folder is offered, a listing is delivered, the walk resumes, or the pool stops.
    pub(crate) changed: Condvar,
    /// Set with `PoolState::stopped`, for the workers' listings to read per entry without the lock (D-8: a worker breaks
    /// its listing once the walk has stopped).
    stopping: AtomicBool,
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
    /// The depths this pool has added to the gauges' sums (pending, taken, held), as they were last published.
    published: [u64; 3],
}

impl PoolState {
    /// Adds what changed of this pool's depths since they were last published to the gauges' sums. Called under the
    /// pool's lock after each change, so the sums never lose a change.
    pub(crate) fn publish(&mut self) {
        let now = [count(self.pending.len()), count(self.taken.len()), count(self.held)];
        for ((gauge, was), now) in [&PENDING, &TAKEN, &HELD].into_iter().zip(self.published.iter_mut()).zip(now) {
            move_gauge(gauge, *was, now);
            *was = now;
        }
    }
}

/// A count as the gauges hold it.
fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// Moves `gauge` from this owner's share `was` to `now`.
fn move_gauge(gauge: &AtomicU64, was: u64, now: u64) {
    if now >= was {
        gauge.fetch_add(now - was, Ordering::Relaxed);
    } else {
        gauge.fetch_sub(was - now, Ordering::Relaxed);
    }
}

impl Pool {
    pub(crate) fn new() -> Pool {
        Pool { state: Mutex::new(PoolState::default()), changed: Condvar::new(), stopping: AtomicBool::new(false) }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, PoolState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Folders the workers may take, offered by the walk. A folder a worker is listing or has listed already (offered
    /// again after its frame came back from the spill, D-1) is not offered twice: its listing is the one the walk takes.
    pub(crate) fn add(&self, jobs: Vec<Job>) {
        if jobs.is_empty() {
            return;
        }
        let mut st = self.lock();
        for job in jobs {
            if st.taken.contains_key(&job.key) || st.results.contains_key(&job.key) {
                continue;
            }
            st.pending.insert(job.key.clone(), job);
        }
        st.publish();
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
        st.publish();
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
        st.publish();
        drop(st);
        self.changed.notify_all();
    }

    pub(crate) fn pending_len(&self) -> usize {
        self.lock().pending.len()
    }

    /// The next folder for a worker: the first in walk order that no worker has taken, once the walk isn't paused and
    /// the listings held are under [`AHEAD`]. Waits for that, marked idle with the reason it waits (the walk paused, the
    /// look-ahead full, or no folder offered). `None` once the pool or the walk has stopped.
    pub(crate) fn claim(&self, ctl: &Control) -> Option<(Job, Arc<AtomicU64>)> {
        let mut st = self.lock();
        loop {
            if st.stopped || ctl.stop_requested() {
                return None;
            }
            let paused = ctl.is_paused();
            if !paused
                && st.held < AHEAD
                && let Some((key, job)) = st.pending.pop_first()
            {
                let progress = Arc::new(AtomicU64::new(0));
                st.taken.insert(key, Arc::clone(&progress));
                st.publish();
                return Some((job, progress));
            }
            let reason = if paused {
                "walk paused"
            } else if st.held >= AHEAD {
                "look-ahead full"
            } else {
                "no folder offered"
            };
            let idle = pg_span::idle_for(reason);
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
            st.publish();
            return;
        }
        st.held += outcome.weight();
        st.results.insert(key.clone(), outcome);
        st.publish();
        drop(st);
        self.changed.notify_all();
    }

    /// Wakes the workers: the walk resumed, so they may take folders again.
    pub(crate) fn kick(&self) {
        self.changed.notify_all();
    }

    pub(crate) fn stop(&self) {
        self.stopping.store(true, Ordering::Relaxed);
        self.lock().stopped = true;
        self.changed.notify_all();
    }

    /// Whether the pool has stopped (the walk ended, however it ended): one relaxed load, which a worker's listing reads
    /// per entry to break off a listing the walk will not take (D-8).
    pub(crate) fn is_stopped(&self) -> bool {
        self.stopping.load(Ordering::Relaxed)
    }

    /// The keys of the offers no worker has taken (the tests' reading).
    #[cfg(test)]
    pub(crate) fn offered_keys(&self) -> Vec<Key> {
        self.lock().pending.keys().cloned().collect()
    }
}

impl Drop for Pool {
    /// The pool's share of the gauges leaves them with it.
    fn drop(&mut self) {
        let st = self.state.get_mut().unwrap_or_else(PoisonError::into_inner);
        for (gauge, was) in [&PENDING, &TAKEN, &HELD].into_iter().zip(st.published) {
            move_gauge(gauge, was, 0);
        }
        st.published = [0; 3];
    }
}
