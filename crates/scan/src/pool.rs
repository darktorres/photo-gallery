//! The workers' pool: the folders the walk offers for listing ahead, and what the workers have listed. Only the pool's own
//! state is under its lock: no catalog read or write is made under it.
//!
//! The pool's depths are gauges (`scan.pool_pending`, `scan.pool_taken`, `scan.pool_held`): each pool adds what changed
//! of its own depths to process-wide sums as it changes them, under its lock, and takes its share back when it is dropped,
//! so the gauges read the walks in flight with one atomic load each.
//!
//! **Nearest first.** Keys sort in walk order (the smallest is the walk's next folder), and a worker takes the first
//! offer. The listings held are bounded by their weight ([`AHEAD_ENTRIES`]), and the walk consumes them in key order, so
//! listings far ahead (a folder's later siblings, listed while the walk was above them) could fill the bound while the
//! folders the walk needs next (the children of the folder it is in, offered after them) wait: the workers would idle
//! and the walk list those folders itself. So a full bound with a nearer offer waiting drops the farthest inline
//! listings and offers their folders again ([`PoolState::make_room`]): they are listed again when they come near. A
//! listing is dropped only for an offer nearer than it, so the drops end; a streamed or unreadable listing weighs one
//! and is kept. The listings held stay within `AHEAD_ENTRIES` plus what the workers are listing (at most the inline
//! bound each).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use pg_jobs::control::Control;

use crate::job::{Job, Key, Outcome};

/// The offer window: the most folders the walk offers the workers at once, the pending frames nearest the top of its
/// stack (`frames`). Enough to keep the workers busy; the frames below it are listed when the window reaches them.
pub(crate) const OFFER_WINDOW: usize = 1_024;

/// The bound on the listings held ahead of the walk, by weight (their entries, [`Outcome::weight`]): a worker takes a
/// folder only while the held listings weigh less, nearer offers making room by dropping farther listings.
pub(crate) const AHEAD_ENTRIES: usize = 50_000;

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
    /// The listings delivered and not yet consumed by the walk, each with its folder's job (offered again if the listing
    /// is dropped to make room).
    pub(crate) results: BTreeMap<Key, Held>,
    /// The weight of `results`.
    pub(crate) held: usize,
    /// The bound on `held` a worker takes a folder under (the walk's pacing: [`AHEAD_ENTRIES`] in production).
    ahead: usize,
    pub(crate) stopped: bool,
    /// Listings dropped to make room for nearer offers, over the pool's life (the walk's flow, `scan.ahead_dropped`).
    pub(crate) dropped: u64,
    /// The depths this pool has added to the gauges' sums (pending, taken, held), as they were last published.
    published: [u64; 3],
}

/// A listing a worker delivered, with its folder's job.
pub(crate) struct Held {
    pub(crate) job: Job,
    pub(crate) outcome: Outcome,
}

impl PoolState {
    /// Takes the listing of `key` out of the pool, its weight with it.
    pub(crate) fn take_result(&mut self, key: &Key) -> Option<Outcome> {
        let held = self.results.remove(key)?;
        self.held = self.held.saturating_sub(held.outcome.weight());
        Some(held.outcome)
    }

    /// While the listings held fill the bound and an offer is waiting that comes before an inline listing held, drops the
    /// farthest such listing and offers its folder again (see the module docs). Returns whether a listing was dropped.
    fn make_room(&mut self) -> bool {
        let mut dropped = false;
        while self.held >= self.ahead {
            let Some(first) = self.pending.keys().next().cloned() else { break };
            let farthest = self
                .results
                .iter()
                .rev()
                .take_while(|(key, _)| **key > first)
                .find(|(_, held)| matches!(held.outcome, Outcome::Inline(_)))
                .map(|(key, _)| key.clone());
            let Some(key) = farthest else { break };
            let Some(held) = self.results.remove(&key) else { break };
            self.held = self.held.saturating_sub(held.outcome.weight());
            self.pending.insert(key, held.job);
            self.dropped = self.dropped.saturating_add(1);
            dropped = true;
        }
        dropped
    }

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
    /// An empty pool whose workers take folders while the listings held weigh under `ahead` (the walk's pacing).
    pub(crate) fn new(ahead: usize) -> Pool {
        Pool {
            state: Mutex::new(PoolState { ahead: ahead.max(1), ..PoolState::default() }),
            changed: Condvar::new(),
            stopping: AtomicBool::new(false),
        }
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

    /// Drops every trace of the children of folder `parent`, which the walk will never take (the frames a failed relist of
    /// it pushed, `Frames::truncate_to`): their offers, their listings held, and any listing a worker is making (which
    /// `deliver` then drops). They are found by their keys, which begin with the parent's (and sort together), so the
    /// frames dropped need not be read back.
    pub(crate) fn discard_children(&self, parent: &Key) {
        let under = |key: &Key| key.len() > parent.len() && key.starts_with(parent);
        let mut st = self.lock();
        let pending: Vec<Key> = st
            .pending
            .range(parent.clone()..)
            .map(|(k, _)| k)
            .take_while(|k| k.starts_with(parent))
            .filter(|k| under(k))
            .cloned()
            .collect();
        for key in &pending {
            st.pending.remove(key);
        }
        st.taken.retain(|key, _| !under(key));
        let held: Vec<Key> = st
            .results
            .range(parent.clone()..)
            .map(|(k, _)| k)
            .take_while(|k| k.starts_with(parent))
            .filter(|k| under(k))
            .cloned()
            .collect();
        for key in &held {
            st.take_result(key);
        }
        st.publish();
        drop(st);
        self.changed.notify_all();
    }

    pub(crate) fn pending_len(&self) -> usize {
        self.lock().pending.len()
    }

    /// The next folder for a worker: the first in walk order that no worker has taken, once the walk isn't paused and
    /// the listings held weigh under the pool's bound (farther listings dropped to make room for it,
    /// [`PoolState::make_room`]). Waits for that, marked idle with the reason it waits (the walk paused, the look-ahead
    /// full of nearer listings, or no folder offered). `None` once the pool or the walk has stopped.
    pub(crate) fn claim(&self, ctl: &Control) -> Option<(Job, Arc<AtomicU64>)> {
        let mut st = self.lock();
        loop {
            if st.stopped || ctl.stop_requested() {
                return None;
            }
            let paused = ctl.is_paused();
            if !paused && st.make_room() {
                st.publish();
            }
            if !paused
                && st.held < st.ahead
                && let Some((key, job)) = st.pending.pop_first()
            {
                let progress = Arc::new(AtomicU64::new(0));
                st.taken.insert(key, Arc::clone(&progress));
                st.publish();
                return Some((job, progress));
            }
            let reason = if paused {
                "walk paused"
            } else if st.held >= st.ahead {
                "look-ahead full"
            } else {
                "no folder offered"
            };
            let idle = pg_span::idle_for(reason);
            st = self.changed.wait(st).unwrap_or_else(PoisonError::into_inner);
            drop(idle);
        }
    }

    /// A worker's listing of `job`'s folder, for the walk. Dropped once the pool stopped, or when the folder was discarded
    /// while it was listed (`discard` takes its `taken` mark).
    pub(crate) fn deliver(&self, job: Job, outcome: Outcome) {
        let mut st = self.lock();
        let still_wanted = st.taken.remove(&job.key).is_some();
        if st.stopped || !still_wanted {
            st.publish();
            return;
        }
        st.held += outcome.weight();
        st.results.insert(job.key.clone(), Held { job, outcome });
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::Listed;
    use crate::listing::DirEntry;
    use pg_model::name::Name;
    use pg_model::rules::Path as RulePath;

    /// The job of the folder with key `key`.
    fn job(key: u64) -> Job {
        Job {
            key: vec![key],
            path: RulePath { anchor: Name::from("D:"), parts: vec![Name::from(format!("f{key}").as_str())] },
            device: None,
            volume: 1,
            chain: Vec::new(),
        }
    }

    /// An inline listing of `entries` files: it weighs `entries + 1`.
    fn inline(entries: usize) -> Outcome {
        let entry = |i: usize| DirEntry {
            name: Name::from(format!("{i}.jpg").as_str()),
            ext: None,
            file_id: 1,
            size: 0,
            mtime: 0,
            reparse: false,
            device: None,
            created: None,
        };
        Outcome::Inline(Listed {
            rows: pg_catalog::FolderRows::default(),
            entries: (0..entries).map(entry).collect(),
            ignored: 0,
        })
    }

    /// A worker's claim of the next folder, which must be `key`, and its delivery of `outcome`.
    fn list(pool: &Pool, ctl: &Control, key: u64, outcome: Outcome) {
        let (taken, _) = pool.claim(ctl).expect("a folder is offered");
        assert_eq!(taken.key, vec![key]);
        pool.deliver(taken, outcome);
    }

    /// The tests' bound on the listings held.
    const BOUND: usize = 100;

    /// Listings far ahead that fill the bound make room for a nearer offer: the farthest inline listing is dropped and
    /// its folder offered again, a streamed one is kept, and the nearer folder is taken.
    #[test]
    fn a_nearer_offer_drops_the_farthest_inline_listings_held() {
        let pool = Pool::new(BOUND);
        let ctl = Control::new();
        let half = BOUND / 2;
        // Far folders 70, 80 and 90 (90 the farthest) are listed while nothing nearer is offered: 80 and 90 fill the bound.
        pool.add(vec![job(70), job(80), job(90)]);
        list(&pool, &ctl, 70, Outcome::Streamed);
        list(&pool, &ctl, 80, inline(half));
        list(&pool, &ctl, 90, inline(half));
        assert!(pool.lock().held >= BOUND);
        // The walk descends: folder 10, nearer than all of them, is offered. Taking it drops 90 only (dropping it is
        // room enough), and 90 is offered again, after 10.
        pool.add(vec![job(10)]);
        let (taken, _) = pool.claim(&ctl).expect("the nearer folder is taken");
        assert_eq!(taken.key, vec![10]);
        let st = pool.lock();
        assert_eq!(st.results.keys().cloned().collect::<Vec<_>>(), vec![vec![70], vec![80]], "90 dropped, 70 kept");
        assert_eq!(st.pending.keys().cloned().collect::<Vec<_>>(), vec![vec![90]], "90 offered again");
        assert_eq!(st.dropped, 1);
        assert!(st.held < BOUND);
    }

    /// No listing is dropped for an offer farther than every listing held: the bound holds, and the offer waits for the
    /// walk to take a listing.
    #[test]
    fn a_farther_offer_drops_nothing() {
        let pool = Pool::new(BOUND);
        let ctl = Control::new();
        pool.add(vec![job(10)]);
        list(&pool, &ctl, 10, inline(BOUND));
        pool.add(vec![job(90)]);
        let mut st = pool.lock();
        assert!(!st.make_room(), "nothing held is farther than 90");
        assert_eq!((st.results.len(), st.pending.len(), st.dropped), (1, 1, 0));
        // The walk takes 10's listing: the bound has room, and 90 can be taken.
        assert!(st.take_result(&vec![10]).is_some());
        assert_eq!(st.held, 0);
    }
}
