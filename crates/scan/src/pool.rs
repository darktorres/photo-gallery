//! The workers' pool: the folders the walk offers for listing ahead, and what the workers have listed. Only the pool's own
//! state is under its lock: no catalog read or write is made under it.
//!
//! The pool's depths are gauges (`scan.pool_pending`, `scan.pool_taken`, `scan.pool_held`): each pool holds a share of
//! each, in its state, and sets it to its own depth as that changes, under its lock. A dropped pool gives its shares
//! back, so the gauges read the walks in flight.
//!
//! Which folders the pool has, and each one's state, is `folders`.
//!
//! **Nearest first.** Keys sort in walk order (the smallest is the walk's next folder: the walk's module docs), and a
//! worker takes the nearest offer it may. Offers come from two places:
//!
//! - **The walk's** (`Folders::offered`): its pending frames nearest the top of its stack, at most [`OFFER_WINDOW`] of
//!   them waiting for a worker (`frames`).
//! - **The workers'** (`Folders::found`): a worker's inline listing offers its folder's nearest subfolders, at most
//!   [`CHILDREN_AHEAD`], under the keys the walk will give them (`walk::children_ahead`). So the listings run ahead down
//!   the tree: the walk, stepping into a folder, finds its listing made while it was above it. Before, a folder's
//!   children were offered only when the walk took the folder, and the walk took the nearest of them at once, so each
//!   step down waited for a listing. At most `OFFER_WINDOW` of these wait, the nearest: a farther one is let go, and the
//!   walk offers it when it pushes its frame.
//!
//! **The bound.** The listings held and those in progress are bounded by their weight ([`AHEAD_ENTRIES`]; a listing in
//! progress weighs the entries it has listed so far, plus one): a worker takes a folder only while they weigh less. A
//! listing taken under the bound grows past it by at most the inline bound, so the look-ahead holds at most
//! `AHEAD_ENTRIES` plus the inline bound per worker.
//!
//! **Drops.** The walk consumes the listings in key order, so listings far ahead (taken while nothing nearer was
//! offered: a folder's later siblings, or the folders after a subfolder no worker offered) could fill the bound while
//! nearer offers wait: the workers would idle and the walk list those folders itself. So a full bound with a nearer offer
//! of the walk's waiting drops the farthest inline listings ([`PoolState::make_room`]); the workers' offers, a guess
//! ahead of the walk, only take the room the bound has left. A dropped folder is parked among the workers'
//! offers until the walk is within reach of it again: until listing it again would take, with the listings held and in
//! progress nearer than it, half the bound or less ([`PoolState::within_reach`]). Before, it was offered again at once,
//! and a far folder could be listed, dropped and listed again as nearer folders came. Its next listing is kept until
//! the walk takes it, so a folder is dropped at most once. A streamed or unreadable listing weighs one and is never
//! dropped.
//!
//! **Behind the walk.** The walk takes its folders in key order, so whatever the pool holds under a key below the one the
//! walk comes to is a folder the walk will not take (a worker's offer from a listing other than the one the walk
//! consumed, a failed relist's child), and goes then ([`PoolState::reach`]). A listing is the walk's only if it is of
//! the folder's path: a key the walk gives another folder (its parent listed again after a change) takes no stale
//! listing, and a listing the walk never takes holds no room for long.
//!
//! So the pool holds at most `OFFER_WINDOW` offers of each kind, a listing in progress per worker, and the listings held
//! within the bound, whatever the library's size.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use pg_jobs::control::Control;
use pg_model::meter::{Counter, Gauge, Share};
use pg_model::rules::Path as RulePath;

use crate::folders::{Folders, Held, InProgress, Offer, State};
use crate::job::{Job, Key, Outcome};

/// The offer window: the most folders the walk offers the workers at once and no worker has taken, the pending frames
/// nearest the top of its stack (`frames`). Enough to keep the workers busy; the frames below it are offered as workers
/// take these. Also the most subfolders the workers' listings offer at once (`Folders::found`).
pub(crate) const OFFER_WINDOW: usize = 1_024;

/// The most subfolders a worker's listing offers ahead of the walk: the nearest (the last in the listing, which the walk
/// takes first). Enough that a folder's listing is ready when the walk steps into it, in all but folders of more
/// subfolders; those are offered by the walk when it takes the folder.
pub(crate) const CHILDREN_AHEAD: usize = 64;

/// The bound on the listings held ahead of the walk and in progress, by weight (their entries, [`Outcome::weight`]): a
/// worker takes a folder only while they weigh less, nearer offers making room by dropping farther listings.
pub(crate) const AHEAD_ENTRIES: usize = 50_000;

/// The offers no worker has taken, summed over the pools in flight: the gauge `scan.pool_pending`.
pub(crate) static PENDING: Gauge = Gauge::new();
/// The folders the workers are listing, summed over the pools: the gauge `scan.pool_taken`.
pub(crate) static TAKEN: Gauge = Gauge::new();
/// The weight of the listings delivered and not yet consumed (their entries), summed over the pools: `scan.pool_held`.
pub(crate) static HELD: Gauge = Gauge::new();

pub(crate) struct Pool {
    state: Mutex<PoolState>,
    /// Signalled when a folder is offered, a listing is delivered, the walk resumes or pauses, or the pool stops.
    pub(crate) changed: Condvar,
    /// Set with `PoolState::stopped`, for the workers' listings to read per entry without the lock (D-8: a worker breaks
    /// its listing once the walk has stopped).
    stopping: AtomicBool,
    /// `PoolState::dropped` as last published (F18), for the walk to publish its flow `scan.ahead_dropped` each window
    /// without taking the lock.
    dropped: Arc<AtomicU64>,
}

pub(crate) struct PoolState {
    /// The folders offered, being listed and listed: at most [`OFFER_WINDOW`] found ones, the nearest.
    pub(crate) folders: Folders,
    /// The bound on the weight of the listings held and in progress that a worker takes a folder under (the walk's
    /// pacing: [`AHEAD_ENTRIES`] in production).
    ahead: usize,
    pub(crate) stopped: bool,
    /// Listings dropped to make room for nearer offers, over the pool's life (the walk's flow, `scan.ahead_dropped`).
    pub(crate) dropped: u64,
    /// This pool's shares of the gauges, its depths as they were last published: the offers waiting, the folders being
    /// listed and the weight held.
    pending: Share<'static>,
    taken: Share<'static>,
    held: Share<'static>,
    /// `dropped` as last published: the pool's `Pool::dropped`.
    dropped_now: Arc<AtomicU64>,
}

/// A folder a worker has taken ([`Pool::claim`]). The worker hands it back with its listing ([`Pool::deliver`]).
pub(crate) struct Claim {
    pub(crate) job: Job,
    /// The entries listed so far, which the worker counts: they weigh in the pool's bound while it lists. Each claim
    /// has a counter of its own, which says whose listing a delivered one is.
    pub(crate) progress: Arc<Counter>,
}

/// What the walk finds in the pool for the folder it comes to ([`PoolState::reach`]).
pub(crate) enum Reached {
    /// A worker's listing of the folder: the walk takes it.
    Listed(Outcome),
    /// A worker is listing the folder, and has listed this many entries so far: the walk waits for its listing.
    Listing(u64),
    /// No listing of the folder is held or in progress (an offer of it no worker has taken is withdrawn): the walk lists
    /// it itself.
    Here,
}

impl PoolState {
    /// The walk comes to folder `key` at `path`: what the pool has for it. Everything under a key below it goes first (the
    /// module docs, "Behind the walk"; a listing in progress that goes is dropped when it is delivered), and a listing
    /// of another path is no listing of this folder (it goes too).
    pub(crate) fn reach(&mut self, key: &Key, path: &RulePath) -> Reached {
        self.folders.release_before(key);
        if let Some(listing) = self.folders.taken().get(key) {
            return Reached::Listing(listing.progress.get());
        }
        match self.folders.release(key) {
            Some(State::Held(held)) if held.job.path == *path => Reached::Listed(held.outcome),
            _ => Reached::Here,
        }
    }

    /// The weight of the listings held and in progress, which the bound is on: each listing in progress weighs the
    /// entries it has listed so far, plus one.
    fn load(&self) -> usize {
        let listing: u64 = self.folders.taken().values().map(|t| t.progress.get().saturating_add(1)).sum();
        self.folders.weight().saturating_add(usize::try_from(listing).unwrap_or(usize::MAX))
    }

    /// The nearest offer a worker may take: the walk's first, or the nearest of the workers' offers that is not parked
    /// out of reach.
    fn next_offer(&self) -> Option<Key> {
        let walk = self.folders.offered().keys().next();
        let found = self
            .folders
            .found()
            .iter()
            .find(|(key, offer)| offer.parked.is_none_or(|weight| self.within_reach(key, weight)))
            .map(|(key, _)| key);
        match (walk, found) {
            (Some(walk), Some(found)) => Some(walk.min(found).clone()),
            (walk, found) => walk.or(found).cloned(),
        }
    }

    /// Whether the walk is within reach of the dropped folder `key`, whose dropped listing weighed `weight`: nothing is
    /// held or listed nearer than it, or listing it again would take, with the listings held and in progress nearer than
    /// it, half the bound or less. So its next listing (kept until the walk takes it) does not fill the bound ahead of
    /// nearer folders. The listings nearer than it are summed only until they pass that.
    fn within_reach(&self, key: &Key, weight: usize) -> bool {
        // A listing over half the bound has no room beside anything nearer: it waits for nothing nearer to be held.
        let reach = (self.ahead / 2).saturating_sub(weight);
        let held = self.folders.held().range::<Key, _>(..key).map(|(_, held)| held.outcome.weight());
        let listing = self
            .folders
            .taken()
            .range::<Key, _>(..key)
            .map(|(_, t)| usize::try_from(t.progress.get().saturating_add(1)).unwrap_or(usize::MAX));
        let mut nearer: usize = 0;
        for w in held.chain(listing) {
            nearer = nearer.saturating_add(w);
            if nearer > reach {
                return false;
            }
        }
        true
    }

    /// The next folder for a worker, if one may be taken now ([`Pool::claim`], the walk running): farther listings
    /// dropped to make room for the nearest offer, then that offer taken while the listings held and in progress weigh
    /// under the bound. Its progress is the listing's entries so far, which weigh in the bound while it lists.
    fn claim_now(&mut self) -> Option<Claim> {
        if self.make_room() {
            self.publish();
        }
        if self.load() >= self.ahead {
            return None;
        }
        let key = self.next_offer()?;
        let (job, again) = match self.folders.release(&key)? {
            State::Offered(job) => (job, false),
            State::Found(offer) => (offer.job, offer.parked.is_some()),
            // Neither is an offer, so `next_offer` names no such folder.
            State::Taken(_) | State::Held(_) => return None,
        };
        let progress = Arc::new(Counter::new());
        self.folders.set(key, State::Taken(InProgress { progress: Arc::clone(&progress), again }));
        self.publish();
        Some(Claim { job, progress })
    }

    /// Offers `job`'s folder among the workers' offers (unless it is offered, listed or held already), parked when it is
    /// a dropped folder (with its dropped listing's weight): then the farthest of them goes past [`OFFER_WINDOW`].
    fn offer_found(&mut self, job: Job, parked: Option<usize>) {
        if self.folders.contains(&job.key) {
            return;
        }
        // The trace's look-ahead event (F19): the folder is offered.
        if pg_span::trace_enabled() {
            pg_span::trace_unit(AHEAD_OFFER, listing_unit(&job.key), 0);
        }
        self.folders.set(job.key.clone(), State::Found(Offer { job, parked }));
        while self.folders.found().len() > OFFER_WINDOW
            && let Some(farthest) = self.folders.found().keys().next_back().cloned()
        {
            drop(self.folders.release(&farthest));
        }
    }

    /// While the listings held and in progress fill the bound and an offer of the walk's is waiting that comes before an
    /// inline listing held, drops the farthest such listing and parks its folder until the walk is within reach of it (see
    /// the module docs). A listing of a folder dropped once is kept. Returns whether a listing was dropped.
    ///
    /// Only the walk's offers make room: they are folders it will come to next. The workers' offers are a guess ahead of
    /// it, taken with the room the bound has left; one that dropped a listing held would trade a listing the walk will
    /// take for one it may not, and a synthetic tree with nothing to wait on (`first_import_probe`, 1M) dropped 1,862
    /// listings that way, each parked folder then read by every worker's claim under the lock.
    fn make_room(&mut self) -> bool {
        let mut load = self.load();
        if load < self.ahead {
            return false;
        }
        let Some(first) = self.folders.offered().keys().next().cloned() else { return false };
        let mut dropped = false;
        while load >= self.ahead {
            let farthest = self
                .folders
                .held()
                .iter()
                .rev()
                .take_while(|(key, _)| **key > first)
                .find(|(_, held)| !held.again && matches!(held.outcome, Outcome::Inline(_)))
                .map(|(key, _)| key.clone());
            let Some(key) = farthest else { break };
            let Some(State::Held(held)) = self.folders.release(&key) else { break };
            let weight = held.outcome.weight();
            // The trace's look-ahead event (F19): the listing is dropped, its weight with it.
            if pg_span::trace_enabled() {
                pg_span::trace_unit(AHEAD_DROP, listing_unit(&key), count(weight));
            }
            load = load.saturating_sub(weight);
            // Parked among the workers' offers until the walk is within reach of it: the walk's offer of its frame leaves
            // it parked (`Pool::add`).
            self.offer_found(held.job, Some(weight));
            self.dropped = self.dropped.saturating_add(1);
            dropped = true;
        }
        dropped
    }

    /// Sets this pool's shares of the gauges to its depths now. Called under the pool's lock after each change.
    pub(crate) fn publish(&self) {
        self.pending.set(count(self.folders.offered().len() + self.folders.found().len()));
        self.taken.set(count(self.folders.taken().len()));
        self.held.set(count(self.folders.weight()));
        self.dropped_now.store(self.dropped, Ordering::Relaxed);
    }
}

/// Why a worker waits for a folder (F20), from the pool's state, the first that holds of: no folder offered (there is
/// nothing to take, paused or not), the walk paused (it would take an offer once resumed), the look-ahead full (the
/// listings held weigh the bound, and no nearer offer makes room). A pause is named before the bound because it is what
/// keeps the worker waiting until the user resumes; the walk wakes the workers when it pauses, so they name it then.
pub(crate) fn idle_reason(offered: bool, paused: bool, full: bool) -> &'static str {
    if !offered {
        "no folder offered"
    } else if paused {
        "walk paused"
    } else if full {
        "look-ahead full"
    } else {
        // An offer under the bound with the walk running is taken, not waited for: only a race can come here.
        "no folder offered"
    }
}

/// The trace's events of the look-ahead (F19), each tagged with the folder's [`listing_unit`]: a folder offered to the
/// workers, a listing dropped to make room for a nearer offer (its weight), and the walk's need of the folder (how it
/// found it, `walk::Need`). A worker's listing of the folder is a unit of the same id (`scan.worker_folder`), and the
/// walk links the id to its folder's unit when it takes the folder.
pub(crate) const AHEAD_OFFER: &str = "scan.ahead_offer";
/// See [`AHEAD_OFFER`].
pub(crate) const AHEAD_DROP: &str = "scan.ahead_drop";
/// See [`AHEAD_OFFER`].
pub(crate) const AHEAD_NEED: &str = "scan.ahead_need";

/// The trace's unit of folder `key` in the look-ahead (F19): `Unit::Listing` of a 64-bit hash of the key, the same for
/// every listing of the folder and every event about it. The key itself has the folder's depth in words, which a 32-byte
/// trace record can't hold; a hash collision between two folders of one run is about one in 2^64 / folders^2.
pub(crate) fn listing_unit(key: &Key) -> pg_span::Unit {
    let mut id: u64 = 0x9E37_79B9_7F4A_7C15 ^ count(key.len());
    for &word in key {
        id = (id ^ word).wrapping_mul(0x0000_0100_0000_01B3).rotate_left(29);
    }
    // SplitMix64's finaliser: every bit of the key moves every bit of the id.
    id ^= id >> 30;
    id = id.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    id ^= id >> 27;
    id = id.wrapping_mul(0x94D0_49BB_1331_11EB);
    pg_span::Unit::Listing(id ^ (id >> 31))
}

/// A count as the gauges hold it.
fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

impl Pool {
    /// An empty pool whose workers take folders while the listings held weigh under `ahead` (the walk's pacing).
    pub(crate) fn new(ahead: usize) -> Pool {
        let dropped = Arc::new(AtomicU64::new(0));
        Pool {
            state: Mutex::new(PoolState {
                folders: Folders::default(),
                ahead: ahead.max(1),
                stopped: false,
                dropped: 0,
                pending: PENDING.share(0),
                taken: TAKEN.share(0),
                held: HELD.share(0),
                dropped_now: Arc::clone(&dropped),
            }),
            changed: Condvar::new(),
            stopping: AtomicBool::new(false),
            dropped,
        }
    }

    /// The listings dropped to make room for nearer offers so far, as last published (each change publishes): one
    /// relaxed load, no lock (F18). The walk's end reads `PoolState::dropped` under the lock instead, for the exact count.
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, PoolState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Folders the workers may take, offered by the walk. A folder a worker is listing or has listed already (offered
    /// again after its frame came back from the spill, D-1, or found ahead of the walk) is not offered twice: its listing
    /// is the one the walk takes. One a worker's listing offered stays among those (a dropped one stays parked), with the
    /// walk's job. A listing held of another path under the same key is not this folder's (its parent was listed again
    /// after a change): it goes, and the folder is offered.
    pub(crate) fn add(&self, jobs: Vec<Job>) {
        if jobs.is_empty() {
            return;
        }
        let traced = pg_span::trace_enabled();
        let mut st = self.lock();
        for job in jobs {
            let key = job.key.clone();
            let listed = st.folders.held().get(&key).is_some_and(|held| held.job.path == job.path);
            if listed || st.folders.taken().contains_key(&key) {
                continue;
            }
            let state = match st.folders.release(&key) {
                Some(State::Found(offer)) => State::Found(Offer { job, parked: offer.parked }),
                was => {
                    // The trace's look-ahead event (F19): the folder is offered (not again while its offer stands).
                    if traced && !matches!(was, Some(State::Offered(_))) {
                        pg_span::trace_unit(AHEAD_OFFER, listing_unit(&key), 0);
                    }
                    State::Offered(job)
                }
            };
            st.folders.set(key, state);
        }
        st.publish();
        drop(st);
        self.changed.notify_all();
    }

    /// Withdraws the walk's offers of `keys` that no worker has taken: the walk offers those folders again when its window
    /// comes back to them, or lists them itself. A folder a worker is listing, or has listed, keeps its listing: the walk
    /// takes it when it comes to the folder; one a worker's listing offered stays offered.
    pub(crate) fn withdraw(&self, keys: &[Key]) {
        let mut st = self.lock();
        for key in keys {
            if st.folders.offered().contains_key(key) {
                drop(st.folders.release(key));
            }
        }
        st.publish();
    }

    /// Drops every trace of the children of folder `parent`, which the walk will never take (the frames a failed relist of
    /// it pushed, `Frames::truncate_to`): their offers, their listings held, and any listing a worker is making (which
    /// `deliver` then drops). They are found by their keys, which begin with the parent's (and sort together), so the
    /// frames dropped need not be read back.
    pub(crate) fn discard_children(&self, parent: &Key) {
        let mut st = self.lock();
        st.folders.release_under(parent);
        st.publish();
        drop(st);
        self.changed.notify_all();
    }

    /// The offers no worker has taken, the walk's and the workers' (the walk starts a worker while more than one waits).
    pub(crate) fn pending_len(&self) -> usize {
        let st = self.lock();
        st.folders.offered().len() + st.folders.found().len()
    }

    /// The walk's offers no worker has taken: what its window holds ([`OFFER_WINDOW`], `frames`).
    pub(crate) fn offers_waiting(&self) -> usize {
        self.lock().folders.offered().len()
    }

    /// The next folder for a worker: the nearest in walk order that no worker has taken and that is due (a dropped folder
    /// waits for the walk to come within reach of it), once the walk isn't paused and the listings held and in progress
    /// weigh under the pool's bound (farther listings dropped to make room for it, [`PoolState::make_room`]). Waits for
    /// that, marked idle with the reason it waits ([`idle_reason`]: no folder offered, the walk paused, or the look-ahead
    /// full of nearer listings). `None` once the pool or the walk has stopped. The worker counts its listing's entries
    /// in the claim's progress: they weigh in the bound while it lists.
    pub(crate) fn claim(&self, ctl: &Control) -> Option<Claim> {
        let mut st = self.lock();
        loop {
            if st.stopped || ctl.stop_requested() {
                return None;
            }
            let paused = ctl.is_paused();
            if !paused && let Some(claimed) = st.claim_now() {
                return Some(claimed);
            }
            let idle = pg_span::idle_for(idle_reason(st.next_offer().is_some(), paused, st.load() >= st.ahead));
            st = self.changed.wait(st).unwrap_or_else(PoisonError::into_inner);
            drop(idle);
        }
    }

    /// [`Pool::claim`] that does not wait: the next folder for a worker, if one may be taken now (the tests' workers).
    #[cfg(test)]
    pub(crate) fn try_claim(&self) -> Option<Claim> {
        self.lock().claim_now()
    }

    /// A worker's listing of the folder it claimed, for the walk, with the subfolders it offers ahead of the walk
    /// (`found`, at most [`CHILDREN_AHEAD`]: `walk::children_ahead`). Dropped, offers and all, once the pool stopped,
    /// or when the folder was discarded or passed by the walk while it was listed (which takes its `taken` mark). A
    /// folder discarded, offered again and taken by another worker holds that worker's claim: this listing is older,
    /// and is dropped too.
    pub(crate) fn deliver(&self, claim: Claim, outcome: Outcome, found: Vec<Job>) {
        let Claim { job, progress } = claim;
        let mut st = self.lock();
        let claimed = st.folders.taken().get(&job.key).filter(|listing| Arc::ptr_eq(&listing.progress, &progress));
        let Some(again) = claimed.map(|listing| listing.again) else { return };
        if st.stopped {
            drop(st.folders.release(&job.key));
            st.publish();
            return;
        }
        st.folders.set(job.key.clone(), State::Held(Held { job, outcome, again }));
        for child in found {
            st.offer_found(child, None);
        }
        st.publish();
        drop(st);
        self.changed.notify_all();
    }

    /// Wakes the workers: the walk resumed, so they may take folders again, or it paused, so they wait for that (and
    /// name it as their wait's reason, [`idle_reason`]).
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
        self.lock().folders.offered().keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::Listed;
    use crate::listing::DirEntry;
    use pg_model::name::Name;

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

    /// The job of subfolder `at` of the folder with key `parent` (its key as the walk gives it, `Child::key_under`).
    fn child(parent: u64, at: u64) -> Job {
        let mut job = job(parent);
        job.key.push(u64::MAX - at);
        job.path = job.path.child(&Name::from(format!("c{at}").as_str()));
        job
    }

    /// A worker's claim of the next folder, which must be `key`, and its delivery of `outcome`.
    fn list(pool: &Pool, ctl: &Control, key: u64, outcome: Outcome) {
        let taken = pool.claim(ctl).expect("a folder is offered");
        assert_eq!(taken.job.key, vec![key]);
        pool.deliver(taken, outcome, Vec::new());
    }

    /// The keys of the workers' offers.
    fn found_keys(pool: &Pool) -> Vec<Key> {
        pool.lock().folders.found().keys().cloned().collect()
    }

    /// The keys of the listings held.
    fn held_keys(pool: &Pool) -> Vec<Key> {
        pool.lock().folders.held().keys().cloned().collect()
    }

    /// Takes the listing held of folder `key` out of the pool, as the walk does; whether there was one.
    fn take_listing(st: &mut PoolState, key: u64) -> bool {
        matches!(st.folders.release(&vec![key]), Some(State::Held(_)))
    }

    /// The tests' bound on the listings held.
    const BOUND: usize = 100;

    /// Listings far ahead that fill the bound make room for a nearer offer: the farthest inline listing is dropped, a
    /// streamed one is kept, and the nearer folder is taken. The dropped folder is parked: no worker takes it until its
    /// listing would take, with the listings nearer than it, half the bound or less.
    #[test]
    fn a_nearer_offer_drops_the_farthest_inline_listing_and_parks_its_folder() {
        let pool = Pool::new(BOUND);
        let ctl = Control::new();
        let half = BOUND / 2;
        // Far folders 70, 80 and 90 (90 the farthest) are listed while nothing nearer is offered: 80 and 90 fill the bound.
        pool.add(vec![job(70), job(80), job(90)]);
        list(&pool, &ctl, 70, Outcome::Streamed);
        list(&pool, &ctl, 80, inline(half));
        list(&pool, &ctl, 90, inline(half));
        assert!(pool.lock().folders.weight() >= BOUND);
        // The walk descends: folder 10, nearer than all of them, is offered. Taking it drops 90 only (dropping it is
        // room enough).
        pool.add(vec![job(10)]);
        let taken = pool.claim(&ctl).expect("the nearer folder is taken");
        assert_eq!(taken.job.key, vec![10]);
        assert_eq!(held_keys(&pool), vec![vec![70], vec![80]], "90 dropped, 70 kept");
        assert_eq!(found_keys(&pool), vec![vec![90]], "90 parked");
        let mut st = pool.lock();
        assert_eq!(st.dropped, 1);
        assert!(st.load() < BOUND);
        // 90's listing weighed 51 of the bound's 100: it waits until nothing is held or listed nearer than it.
        assert_eq!(st.next_offer(), None, "90 waits for the walk");
        assert!(take_listing(&mut st, 70));
        assert!(take_listing(&mut st, 80));
        assert_eq!(st.next_offer(), None, "10 is still being listed, nearer than 90");
        drop(st);
        pool.deliver(taken, inline(0), Vec::new());
        let mut st = pool.lock();
        assert_eq!(st.next_offer(), None, "10's listing is held, nearer than 90");
        assert!(take_listing(&mut st, 10));
        assert_eq!(st.next_offer(), Some(vec![90]), "within reach: 90 is offered again");
    }

    /// A dropped folder whose listing weighs half the bound or less is within reach while the listings nearer than it
    /// leave room for it in half the bound.
    #[test]
    fn a_small_dropped_folder_is_within_reach_beside_nearer_listings() {
        let pool = Pool::new(BOUND);
        let ctl = Control::new();
        pool.add(vec![job(80), job(90)]);
        list(&pool, &ctl, 80, inline(BOUND - 11));
        list(&pool, &ctl, 90, inline(9));
        pool.add(vec![job(10)]);
        list(&pool, &ctl, 10, inline(0));
        assert_eq!(found_keys(&pool), vec![vec![90]], "90 (10 entries) dropped for 10");
        let mut st = pool.lock();
        assert_eq!(st.next_offer(), None, "80's 90 entries are nearer than 90");
        assert!(take_listing(&mut st, 80));
        assert_eq!(st.next_offer(), Some(vec![90]), "10's listing and 90's fit in half the bound");
    }

    /// A folder whose listing was dropped is dropped once only: its next listing is kept until the walk takes it, even
    /// when a nearer offer waits on a full bound.
    #[test]
    fn a_folder_listed_again_after_a_drop_is_not_dropped_twice() {
        let pool = Pool::new(BOUND);
        let ctl = Control::new();
        pool.add(vec![job(90)]);
        list(&pool, &ctl, 90, inline(BOUND));
        pool.add(vec![job(10)]);
        list(&pool, &ctl, 10, inline(0));
        assert_eq!(found_keys(&pool), vec![vec![90]], "90 was dropped for 10");
        // The walk takes 10: 90 is within reach, and is listed again (a full bound's worth).
        assert!(take_listing(&mut pool.lock(), 10));
        list(&pool, &ctl, 90, inline(BOUND));
        // A nearer folder is offered: the bound is full, and 90's listing is not dropped again for it.
        pool.add(vec![job(20)]);
        let mut st = pool.lock();
        assert!(!st.make_room(), "90's second listing is kept");
        assert_eq!((st.dropped, st.folders.held().len()), (1, 1));
        assert!(take_listing(&mut st, 90), "the walk takes it");
    }

    /// A listing in progress weighs in the bound by the entries it has listed so far: a worker takes no folder while the
    /// listings held and in progress weigh the bound.
    #[test]
    fn a_listing_in_progress_weighs_in_the_bound() {
        let pool = Pool::new(BOUND);
        let ctl = Control::new();
        pool.add(vec![job(10), job(20)]);
        let ten = pool.claim(&ctl).expect("10 is taken");
        assert_eq!(pool.lock().load(), 1, "a listing just taken weighs one");
        ten.progress.add(u64::try_from(BOUND).unwrap());
        assert!(pool.lock().load() > BOUND, "its entries so far weigh in the bound");
        let mut st = pool.lock();
        assert!(!st.make_room(), "nothing held to drop");
        assert_eq!(st.folders.offered().len(), 1, "20 waits");
    }

    /// A worker's listing counts only for the claim it was made for: a folder discarded while it is listed, offered
    /// again and taken by a second worker waits for the second's listing, which the walk gets, not the first's.
    #[test]
    fn a_late_listing_of_a_folder_taken_again_is_dropped() {
        let pool = Pool::new(AHEAD_ENTRIES);
        let ctl = Control::new();
        pool.add(vec![child(10, 0)]);
        let first = pool.claim(&ctl).expect("the folder is taken");
        pool.discard_children(&vec![10]);
        pool.add(vec![child(10, 0)]);
        let second = pool.claim(&ctl).expect("the folder is taken again");
        assert_eq!(first.job.key, second.job.key);
        pool.deliver(first, inline(1), vec![child(20, 0)]);
        let Job { key, path, .. } = child(10, 0);
        let reached = pool.lock().reach(&key, &path);
        assert!(matches!(reached, Reached::Listing(0)), "the second listing is waited for");
        assert!(found_keys(&pool).is_empty(), "the late listing's subfolders are not offered");
        pool.deliver(second, inline(2), Vec::new());
        let reached = pool.lock().reach(&key, &path);
        assert!(matches!(reached, Reached::Listed(outcome) if outcome.weight() == 3), "the second worker's listing");
    }

    /// A pool's shares of the gauges are its depths: the offers waiting, the folders being listed and the weight held.
    #[test]
    fn a_pools_shares_follow_its_depths() {
        let pool = Pool::new(AHEAD_ENTRIES);
        let ctl = Control::new();
        let shares = |pool: &Pool| {
            let st = pool.lock();
            [st.pending.held(), st.taken.held(), st.held.held()]
        };
        pool.add(vec![job(10), job(20), job(30)]);
        assert_eq!(shares(&pool), [3, 0, 0]);
        list(&pool, &ctl, 10, inline(4));
        assert_eq!(shares(&pool), [2, 0, 5]);
        let twenty = pool.claim(&ctl).expect("20 is taken");
        assert_eq!(shares(&pool), [1, 1, 5]);
        pool.stop();
        pool.deliver(twenty, inline(4), Vec::new());
        assert_eq!(shares(&pool), [1, 0, 5], "a listing delivered after the stop is dropped");
    }

    /// A worker's listing offers its subfolders ahead of the walk, and a worker takes the nearest offer, the walk's or
    /// the workers'; at most the window of the workers' offers wait, the nearest, and the walk's offer of one of them
    /// leaves it among them.
    #[test]
    fn a_workers_listing_offers_its_subfolders_and_the_nearest_offer_is_taken_first() {
        let pool = Pool::new(AHEAD_ENTRIES);
        let ctl = Control::new();
        pool.add(vec![job(10), job(20)]);
        let ten = pool.claim(&ctl).expect("10 is taken");
        pool.deliver(ten, inline(1), vec![child(10, 0), child(10, 1)]);
        assert_eq!(found_keys(&pool), vec![child(10, 1).key, child(10, 0).key], "the last subfolder is the nearest");
        // 10's subfolders come before 20, its later sibling.
        let next = pool.claim(&ctl).expect("an offer is taken");
        assert_eq!(next.job.key, child(10, 1).key);
        pool.add(vec![child(10, 0)]);
        assert_eq!(pool.offered_keys(), vec![vec![20]], "the walk's offer of a found folder leaves it found");
        // A listing of many subfolders offers the nearest within the window.
        let sub = pool.claim(&ctl).expect("an offer is taken");
        let many: Vec<Job> = (0..u64::try_from(OFFER_WINDOW + 10).unwrap()).map(|at| child(30, at)).collect();
        pool.deliver(sub, inline(1), many);
        let found = found_keys(&pool);
        assert_eq!(found.len(), OFFER_WINDOW);
        assert_eq!(found.first(), Some(&child(30, u64::try_from(OFFER_WINDOW + 9).unwrap()).key), "the nearest kept");
    }

    /// The walk takes its folders in key order: what the pool holds under a key below the one it comes to goes (offers,
    /// listings held and in progress), and a listing of another path under its key is no listing of its folder.
    #[test]
    fn the_walk_leaves_nothing_behind_it_and_takes_only_its_folders_listing() {
        let pool = Pool::new(AHEAD_ENTRIES);
        let ctl = Control::new();
        pool.add(vec![job(10), job(20), job(30), job(40), job(50)]);
        let ten = pool.claim(&ctl).expect("10 is taken");
        let twenty = pool.claim(&ctl).expect("20 is taken");
        pool.deliver(ten, inline(3), vec![child(10, 0)]);
        // The walk comes to 25 (a folder never offered): 10's listing and its subfolder's offer, and 20's listing in
        // progress go; 30 and the rest stay.
        let reached = pool.lock().reach(&vec![25], &job(25).path);
        assert!(matches!(reached, Reached::Here));
        assert!(held_keys(&pool).is_empty() && found_keys(&pool).is_empty());
        assert!(pool.lock().folders.taken().is_empty());
        assert_eq!(pool.offered_keys(), vec![vec![30], vec![40], vec![50]]);
        pool.deliver(twenty, inline(1), vec![child(20, 0)]);
        assert!(held_keys(&pool).is_empty() && found_keys(&pool).is_empty(), "a listing passed by is dropped");
        // 30 is listed, and the walk comes to key 30 for another folder: the listing is not taken.
        list(&pool, &ctl, 30, inline(2));
        let mut st = pool.lock();
        assert!(matches!(st.reach(&vec![30], &job(31).path), Reached::Here));
        assert_eq!(st.folders.weight(), 0);
        assert!(matches!(st.reach(&vec![40], &job(40).path), Reached::Here), "an offer no worker took");
        assert!(!st.folders.contains(&vec![40]), "is withdrawn");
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
        assert_eq!((st.folders.held().len(), st.folders.offered().len(), st.dropped), (1, 1, 0));
        // The walk takes 10's listing: the bound has room, and 90 can be taken.
        assert!(take_listing(&mut st, 10));
        assert_eq!(st.folders.weight(), 0);
    }

    /// A worker's wait names what holds it (F20): nothing offered first (paused or not, full or not), then the walk's
    /// pause, then the full look-ahead.
    #[test]
    fn a_workers_wait_names_nothing_offered_then_the_pause_then_the_full_look_ahead() {
        for paused in [false, true] {
            for full in [false, true] {
                assert_eq!(idle_reason(false, paused, full), "no folder offered", "paused {paused}, full {full}");
            }
        }
        assert_eq!(idle_reason(true, true, true), "walk paused", "a pause holds the worker until the user resumes");
        assert_eq!(idle_reason(true, true, false), "walk paused");
        assert_eq!(idle_reason(true, false, true), "look-ahead full");
    }

    /// The drops are published with the pool's depths, for the walk to read without the lock (F18).
    #[test]
    fn the_drops_are_read_without_the_lock_as_they_are_published() {
        let pool = Pool::new(BOUND);
        let ctl = Control::new();
        pool.add(vec![job(80), job(90)]);
        list(&pool, &ctl, 80, inline(BOUND / 2));
        list(&pool, &ctl, 90, inline(BOUND / 2));
        assert_eq!(pool.dropped(), 0);
        pool.add(vec![job(10)]);
        let nearer = pool.claim(&ctl).expect("the nearer folder is taken");
        assert_eq!(nearer.job.key, vec![10], "the nearer folder is taken");
        assert_eq!(pool.dropped(), 1, "the drop that made room is published");
        assert_eq!(pool.dropped(), pool.lock().dropped);
    }

    /// A folder's listing unit is the same for every listing of it, and another folder's is another.
    #[test]
    fn a_folders_listing_unit_is_its_keys_alone() {
        let a = listing_unit(&vec![u64::MAX, u64::MAX - 3]);
        assert_eq!(a, listing_unit(&vec![u64::MAX, u64::MAX - 3]));
        assert_ne!(a, listing_unit(&vec![u64::MAX - 3, u64::MAX]), "the order of the words counts");
        assert_ne!(a, listing_unit(&vec![u64::MAX]), "a parent is not its child");
        assert_ne!(listing_unit(&Vec::new()), listing_unit(&vec![0]), "the root is not a child of index MAX");
    }
}
