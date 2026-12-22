//! The workers' pool: the folders the walk offers for listing ahead, and what the workers have listed. Only the pool's own
//! state is under its lock: no catalog read or write is made under it.
//!
//! The pool's depths are gauges (`scan.pool_pending`, `scan.pool_taken`, `scan.pool_held`): each pool adds what changed
//! of its own depths to process-wide sums as it changes them, under its lock, and takes its share back when it is dropped
//! (`gauge::Gauge`, which keeps a slot per thread that moves a sum), so the gauges read the walks in flight as their shares.
//!
//! **Nearest first.** Keys sort in walk order (the smallest is the walk's next folder: the walk's module docs), and a
//! worker takes the nearest offer it may. Offers come from two places:
//!
//! - **The walk's** (`pending`): its pending frames nearest the top of its stack, at most [`OFFER_WINDOW`] of them
//!   waiting for a worker (`frames`).
//! - **The workers'** (`found`): a worker's inline listing offers its folder's nearest subfolders, at most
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

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use pg_jobs::control::Control;
use pg_model::rules::Path as RulePath;

use crate::error::{Error, Result};
use crate::gauge::Gauge;
use crate::job::{Job, Key, Outcome};

/// The offer window: the most folders the walk offers the workers at once and no worker has taken, the pending frames
/// nearest the top of its stack (`frames`). Enough to keep the workers busy; the frames below it are offered as workers
/// take these. Also the most subfolders the workers' listings offer at once (`PoolState::found`).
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

#[derive(Default)]
pub(crate) struct PoolState {
    /// The folders the walk offered that no worker has taken, in walk order.
    pub(crate) pending: BTreeMap<Key, Job>,
    /// The folders the workers' listings offered (and the folders whose listings were dropped) that no worker has
    /// taken, in walk order: at most [`OFFER_WINDOW`], the nearest.
    pub(crate) found: BTreeMap<Key, Offer>,
    /// The folders a worker is listing.
    pub(crate) taken: BTreeMap<Key, InProgress>,
    /// The listings delivered and not yet consumed by the walk, each with its folder's job (parked if the listing is
    /// dropped to make room).
    pub(crate) results: BTreeMap<Key, Held>,
    /// The weight of `results`.
    pub(crate) held: usize,
    /// The bound on the weight of the listings held and in progress that a worker takes a folder under (the walk's
    /// pacing: [`AHEAD_ENTRIES`] in production).
    ahead: usize,
    pub(crate) stopped: bool,
    /// Listings dropped to make room for nearer offers, over the pool's life (the walk's flow, `scan.ahead_dropped`).
    pub(crate) dropped: u64,
    /// The depths this pool has added to the gauges' sums (pending, taken, held), as they were last published.
    published: [u64; 3],
    /// `dropped` as last published: the pool's `Pool::dropped`.
    dropped_now: Arc<AtomicU64>,
    /// The first failure of the pool's own bookkeeping (an offer or a listing that was already there), for the walk to
    /// raise ([`Pool::fail`], [`Pool::take_failure`]).
    failure: Option<Error>,
}

/// A folder offered by a worker's listing, or one whose listing was dropped (`PoolState::found`).
pub(crate) struct Offer {
    pub(crate) job: Job,
    /// For a folder whose listing was dropped, that listing's weight: the folder is parked until the walk is within
    /// reach of it ([`PoolState::within_reach`]), and its next listing is kept until the walk takes it. `None` for a
    /// subfolder a listing offered.
    parked: Option<usize>,
}

/// A folder a worker is listing (`PoolState::taken`).
pub(crate) struct InProgress {
    /// The entries the worker has listed so far: the listing's weight until it is delivered, less one.
    progress: Arc<AtomicU64>,
    /// The folder's listing was dropped once ([`Offer::parked`]).
    again: bool,
}

/// A listing a worker delivered, with its folder's job.
pub(crate) struct Held {
    pub(crate) job: Job,
    pub(crate) outcome: Outcome,
    /// The folder's listing was dropped once ([`Offer::parked`]): this one is not dropped.
    again: bool,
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
    /// Takes the listing of `key` out of the pool, its weight with it.
    pub(crate) fn take_result(&mut self, key: &Key) -> Option<Outcome> {
        let held = self.results.remove(key)?;
        self.held = self.held.saturating_sub(held.outcome.weight());
        Some(held.outcome)
    }

    /// The walk comes to folder `key` at `path`: what the pool has for it. Everything under a key below it goes first (the
    /// module docs, "Behind the walk"), and a listing of another path is no listing of this folder (it goes too).
    pub(crate) fn reach(&mut self, key: &Key, path: &RulePath) -> Reached {
        self.pass(key);
        match self.results.get(key).map(|held| held.job.path == *path) {
            Some(true) => return self.take_result(key).map_or(Reached::Here, Reached::Listed),
            Some(false) => {
                if let Some(stale) = self.results.remove(key) {
                    self.held = self.held.saturating_sub(stale.outcome.weight());
                }
                return Reached::Here;
            }
            None => {}
        }
        if self.pending.remove(key).is_some() || self.found.remove(key).is_some() {
            return Reached::Here;
        }
        match self.taken.get(key) {
            Some(listing) => Reached::Listing(listing.progress.load(Ordering::Relaxed)),
            None => Reached::Here,
        }
    }

    /// Drops whatever the pool holds under a key below `key`, which the walk is taking (see the module docs): offers,
    /// listings held, and listings in progress (which `Pool::deliver` then drops). Each goes once, from the front of its
    /// map, so this costs nothing while there is nothing to drop.
    fn pass(&mut self, key: &Key) {
        // Dropping each popped entry is the point of this walk: what the walk has passed is released.
        while self.pending.first_key_value().is_some_and(|(k, _)| k < key) {
            drop(self.pending.pop_first());
        }
        while self.found.first_key_value().is_some_and(|(k, _)| k < key) {
            drop(self.found.pop_first());
        }
        while self.taken.first_key_value().is_some_and(|(k, _)| k < key) {
            drop(self.taken.pop_first());
        }
        while self.results.first_key_value().is_some_and(|(k, _)| k < key) {
            if let Some((_, held)) = self.results.pop_first() {
                self.held = self.held.saturating_sub(held.outcome.weight());
            }
        }
    }

    /// The weight of the listings held and in progress, which the bound is on: each listing in progress weighs the
    /// entries it has listed so far, plus one.
    fn load(&self) -> usize {
        let listing: u64 = self.taken.values().map(|t| t.progress.load(Ordering::Relaxed).saturating_add(1)).sum();
        self.held.saturating_add(usize::try_from(listing).unwrap_or(usize::MAX))
    }

    /// The nearest offer a worker may take: the walk's first, or the nearest of the workers' offers that is not parked
    /// out of reach.
    fn next_offer(&self) -> Option<Key> {
        let walk = self.pending.keys().next();
        let found = self
            .found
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
        let held = self.results.range::<Key, _>(..key).map(|(_, held)| held.outcome.weight());
        let listing = self
            .taken
            .range::<Key, _>(..key)
            .map(|(_, t)| usize::try_from(t.progress.load(Ordering::Relaxed).saturating_add(1)).unwrap_or(usize::MAX));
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
    fn claim_now(&mut self) -> Result<Option<(Job, Arc<AtomicU64>)>> {
        if self.make_room()? {
            self.publish();
        }
        if self.load() >= self.ahead {
            return Ok(None);
        }
        let Some(key) = self.next_offer() else { return Ok(None) };
        let Some((job, again)) = self.take_offer(&key) else { return Ok(None) };
        let progress = Arc::new(AtomicU64::new(0));
        // A folder is taken once: no offer of a folder being listed is made (`offer_found`, `add`), so its key is new here.
        let previous = self.taken.insert(job.key.clone(), InProgress { progress: Arc::clone(&progress), again });
        if previous.is_some() {
            return Err(Error::invalid("a folder was taken for listing while a listing of it was in progress"));
        }
        self.publish();
        Ok(Some((job, progress)))
    }

    /// Takes the offer of `key` for a worker, the walk's or the workers': its job, and whether the folder's listing was
    /// dropped once.
    fn take_offer(&mut self, key: &Key) -> Option<(Job, bool)> {
        if let Some(job) = self.pending.remove(key) {
            return Some((job, false));
        }
        self.found.remove(key).map(|offer| (offer.job, offer.parked.is_some()))
    }

    /// Offers `job`'s folder among the workers' offers (unless it is offered, listed or held already), parked when it is
    /// a dropped folder (with its dropped listing's weight): then the farthest of them goes past [`OFFER_WINDOW`]. A folder
    /// already offered, listed or held is not offered again, so nothing is said of it: the walk takes the one it has.
    fn offer_found(&mut self, job: Job, parked: Option<usize>) -> Result<()> {
        let key = &job.key;
        if self.pending.contains_key(key)
            || self.found.contains_key(key)
            || self.taken.contains_key(key)
            || self.results.contains_key(key)
        {
            return Ok(());
        }
        // The trace's look-ahead event (F19): the folder is offered.
        if pg_span::trace_enabled() {
            pg_span::trace_unit(AHEAD_OFFER, listing_unit(key), 0);
        }
        // The check above holds the key absent from `found`, so the insert is new.
        let previous = self.found.insert(job.key.clone(), Offer { job, parked });
        if previous.is_some() {
            return Err(Error::invalid("a folder was offered for listing twice"));
        }
        // The farthest offers past the window are dropped: dropping them is what makes room.
        while self.found.len() > OFFER_WINDOW {
            drop(self.found.pop_last());
        }
        Ok(())
    }

    /// While the listings held and in progress fill the bound and an offer of the walk's is waiting that comes before an
    /// inline listing held, drops the farthest such listing and parks its folder until the walk is within reach of it (see
    /// the module docs). A listing of a folder dropped once is kept. Returns whether a listing was dropped.
    ///
    /// Only the walk's offers make room: they are folders it will come to next. The workers' offers are a guess ahead of
    /// it, taken with the room the bound has left; one that dropped a listing held would trade a listing the walk will
    /// take for one it may not, and a synthetic tree with nothing to wait on (`first_import_probe`, 1M) dropped 1,862
    /// listings that way, each parked folder then read by every worker's claim under the lock.
    fn make_room(&mut self) -> Result<bool> {
        let mut load = self.load();
        if load < self.ahead {
            return Ok(false);
        }
        let Some(first) = self.pending.keys().next().cloned() else { return Ok(false) };
        let mut dropped = false;
        while load >= self.ahead {
            let farthest = self
                .results
                .iter()
                .rev()
                .take_while(|(key, _)| **key > first)
                .find(|(_, held)| !held.again && matches!(held.outcome, Outcome::Inline(_)))
                .map(|(key, _)| key.clone());
            let Some(key) = farthest else { break };
            let Some(held) = self.results.remove(&key) else { break };
            let weight = held.outcome.weight();
            self.held = self.held.saturating_sub(weight);
            // The trace's look-ahead event (F19): the listing is dropped, its weight with it.
            if pg_span::trace_enabled() {
                pg_span::trace_unit(AHEAD_DROP, listing_unit(&key), count(weight));
            }
            load = load.saturating_sub(weight);
            // Parked among the workers' offers until the walk is within reach of it: the walk's offer of its frame leaves
            // it parked (`Pool::add`).
            self.offer_found(held.job, Some(weight))?;
            self.dropped = self.dropped.saturating_add(1);
            dropped = true;
        }
        Ok(dropped)
    }

    /// Adds what changed of this pool's depths since they were last published to the gauges' sums. Called under the
    /// pool's lock after each change, so the sums never lose a change.
    pub(crate) fn publish(&mut self) {
        let now = [count(self.pending.len() + self.found.len()), count(self.taken.len()), count(self.held)];
        for ((gauge, was), now) in [&PENDING, &TAKEN, &HELD].into_iter().zip(self.published.iter_mut()).zip(now) {
            gauge.change(*was, now);
            *was = now;
        }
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
                ahead: ahead.max(1),
                dropped_now: Arc::clone(&dropped),
                ..PoolState::default()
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
            if let Some(offer) = st.found.get_mut(&job.key) {
                offer.job = job;
                continue;
            }
            if st.results.get(&job.key).is_some_and(|held| held.job.path != job.path)
                && let Some(stale) = st.results.remove(&job.key)
            {
                st.held = st.held.saturating_sub(stale.outcome.weight());
            }
            if st.taken.contains_key(&job.key) || st.results.contains_key(&job.key) {
                continue;
            }
            // The trace's look-ahead event (F19): the folder is offered (not again while its offer stands).
            if traced && !st.pending.contains_key(&job.key) {
                pg_span::trace_unit(AHEAD_OFFER, listing_unit(&job.key), 0);
            }
            // A newer job for the key replaces the offer, as the walk's latest frame for the folder: the replaced job is said.
            if st.pending.insert(job.key.clone(), job).is_some() {
                tracing::debug!("scan: a newer frame replaced a folder's offer");
            }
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
            // Dropping the removed offer is what withdrawing it does: the folder's job is let go with it.
            drop(st.pending.remove(key));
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
        // Each removed offer is dropped: removing the folder's offer is what this does.
        for key in &pending {
            drop(st.pending.remove(key));
        }
        let found: Vec<Key> = st
            .found
            .range(parent.clone()..)
            .map(|(k, _)| k)
            .take_while(|k| k.starts_with(parent))
            .filter(|k| under(k))
            .cloned()
            .collect();
        for key in &found {
            drop(st.found.remove(key));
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
            if let Some(gone) = st.results.remove(key) {
                st.held = st.held.saturating_sub(gone.outcome.weight());
            }
        }
        st.publish();
        drop(st);
        self.changed.notify_all();
    }

    /// The offers no worker has taken, the walk's and the workers' (the walk starts a worker while more than one waits).
    pub(crate) fn pending_len(&self) -> usize {
        let st = self.lock();
        st.pending.len() + st.found.len()
    }

    /// The walk's offers no worker has taken: what its window holds ([`OFFER_WINDOW`], `frames`).
    pub(crate) fn offers_waiting(&self) -> usize {
        self.lock().pending.len()
    }

    /// The next folder for a worker: the nearest in walk order that no worker has taken and that is due (a dropped folder
    /// waits for the walk to come within reach of it), once the walk isn't paused and the listings held and in progress
    /// weigh under the pool's bound (farther listings dropped to make room for it, [`PoolState::make_room`]). Waits for
    /// that, marked idle with the reason it waits ([`idle_reason`]: no folder offered, the walk paused, or the look-ahead
    /// full of nearer listings). `Ok(None)` once the pool or the walk has stopped; an error when the pool's bookkeeping
    /// finds a folder already taken or offered twice. The worker counts its listing's entries in the progress given: they
    /// weigh in the bound while it lists.
    pub(crate) fn claim(&self, ctl: &Control) -> Result<Option<(Job, Arc<AtomicU64>)>> {
        let mut st = self.lock();
        loop {
            if st.stopped || ctl.stop_requested() {
                return Ok(None);
            }
            let paused = ctl.is_paused();
            if !paused && let Some(claimed) = st.claim_now()? {
                return Ok(Some(claimed));
            }
            let idle = pg_span::idle_for(idle_reason(st.next_offer().is_some(), paused, st.load() >= st.ahead));
            st = self.changed.wait(st).unwrap_or_else(PoisonError::into_inner);
            drop(idle);
        }
    }

    /// [`Pool::claim`] that does not wait: the next folder for a worker, if one may be taken now (the tests' workers).
    #[cfg(test)]
    pub(crate) fn try_claim(&self) -> Result<Option<(Job, Arc<AtomicU64>)>> {
        self.lock().claim_now()
    }

    /// A worker's listing of `job`'s folder, for the walk, with the subfolders it offers ahead of the walk (`found`, at
    /// most [`CHILDREN_AHEAD`]: `walk::children_ahead`). Dropped, offers and all, once the pool stopped, or when the folder
    /// was discarded or passed by the walk while it was listed (which takes its `taken` mark).
    pub(crate) fn deliver(&self, job: Job, outcome: Outcome, found: Vec<Job>) -> Result<()> {
        let mut st = self.lock();
        let Some(listing) = st.taken.remove(&job.key) else {
            st.publish();
            return Ok(());
        };
        if st.stopped {
            st.publish();
            return Ok(());
        }
        st.held += outcome.weight();
        // A folder's listing is held once: its key was taken (`claim_now`), and no listing is held for a taken folder.
        let previous = st.results.insert(job.key.clone(), Held { job, outcome, again: listing.again });
        if previous.is_some() {
            return Err(Error::invalid("a folder's listing was delivered while another listing of it was held"));
        }
        for child in found {
            st.offer_found(child, None)?;
        }
        st.publish();
        drop(st);
        self.changed.notify_all();
        Ok(())
    }

    /// Records `error` as the pool's failure, for the walk to raise ([`Pool::take_failure`]), and stops the pool: the workers
    /// take no more folders. The first failure is kept; a later one is said in the log.
    pub(crate) fn fail(&self, error: Error) {
        {
            let mut st = self.lock();
            if st.failure.is_none() {
                st.failure = Some(error);
            } else {
                tracing::warn!(error = %error, "scan: the pool failed again after an earlier failure");
            }
        }
        self.stop();
    }

    /// The pool's failure, if one was recorded ([`Pool::fail`]): the walk ends with it.
    pub(crate) fn take_failure(&self) -> Result<()> {
        let failure = self.lock().failure.take();
        match failure {
            Some(error) => Err(error),
            None => Ok(()),
        }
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
        self.lock().pending.keys().cloned().collect()
    }
}

impl Drop for Pool {
    /// The pool's share of the gauges leaves them with it.
    fn drop(&mut self) {
        let st = self.state.get_mut().unwrap_or_else(PoisonError::into_inner);
        for (gauge, was) in [&PENDING, &TAKEN, &HELD].into_iter().zip(st.published) {
            gauge.change(was, 0);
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
        let (taken, _) = pool.claim(ctl).expect("no failure").expect("a folder is offered");
        assert_eq!(taken.key, vec![key]);
        pool.deliver(taken, outcome, Vec::new()).expect("the listing is delivered");
    }

    /// The keys of the workers' offers.
    fn found_keys(pool: &Pool) -> Vec<Key> {
        pool.lock().found.keys().cloned().collect()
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
        assert!(pool.lock().held >= BOUND);
        // The walk descends: folder 10, nearer than all of them, is offered. Taking it drops 90 only (dropping it is
        // room enough).
        pool.add(vec![job(10)]);
        let (taken, _) = pool.claim(&ctl).expect("no failure").expect("the nearer folder is taken");
        assert_eq!(taken.key, vec![10]);
        let mut st = pool.lock();
        assert_eq!(st.results.keys().cloned().collect::<Vec<_>>(), vec![vec![70], vec![80]], "90 dropped, 70 kept");
        assert_eq!(st.found.keys().cloned().collect::<Vec<_>>(), vec![vec![90]], "90 parked");
        assert_eq!(st.dropped, 1);
        assert!(st.load() < BOUND);
        // 90's listing weighed 51 of the bound's 100: it waits until nothing is held or listed nearer than it.
        assert_eq!(st.next_offer(), None, "90 waits for the walk");
        assert!(st.take_result(&vec![70]).is_some());
        assert!(st.take_result(&vec![80]).is_some());
        assert_eq!(st.next_offer(), None, "10 is still being listed, nearer than 90");
        drop(st);
        pool.deliver(taken, inline(0), Vec::new()).expect("the listing is delivered");
        let mut st = pool.lock();
        assert_eq!(st.next_offer(), None, "10's listing is held, nearer than 90");
        assert!(st.take_result(&vec![10]).is_some());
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
        let mut st = pool.lock();
        assert_eq!(st.found.keys().cloned().collect::<Vec<_>>(), vec![vec![90]], "90 (10 entries) dropped for 10");
        assert_eq!(st.next_offer(), None, "80's 90 entries are nearer than 90");
        assert!(st.take_result(&vec![80]).is_some());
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
        assert!(pool.lock().take_result(&vec![10]).is_some());
        list(&pool, &ctl, 90, inline(BOUND));
        // A nearer folder is offered: the bound is full, and 90's listing is not dropped again for it.
        pool.add(vec![job(20)]);
        let mut st = pool.lock();
        assert!(!st.make_room().expect("no failure"), "90's second listing is kept");
        assert_eq!((st.dropped, st.results.len()), (1, 1));
        assert!(st.take_result(&vec![90]).is_some(), "the walk takes it");
    }

    /// A listing in progress weighs in the bound by the entries it has listed so far: a worker takes no folder while the
    /// listings held and in progress weigh the bound.
    #[test]
    fn a_listing_in_progress_weighs_in_the_bound() {
        let pool = Pool::new(BOUND);
        let ctl = Control::new();
        pool.add(vec![job(10), job(20)]);
        let (_ten, progress) = pool.claim(&ctl).expect("no failure").expect("10 is taken");
        assert_eq!(pool.lock().load(), 1, "a listing just taken weighs one");
        progress.store(u64::try_from(BOUND).unwrap(), Ordering::Relaxed);
        assert!(pool.lock().load() > BOUND, "its entries so far weigh in the bound");
        let mut st = pool.lock();
        assert!(!st.make_room().expect("no failure"), "nothing held to drop");
        assert_eq!(st.pending.len(), 1, "20 waits");
    }

    /// A worker's listing offers its subfolders ahead of the walk, and a worker takes the nearest offer, the walk's or
    /// the workers'; at most the window of the workers' offers wait, the nearest, and the walk's offer of one of them
    /// leaves it among them.
    #[test]
    fn a_workers_listing_offers_its_subfolders_and_the_nearest_offer_is_taken_first() {
        let pool = Pool::new(AHEAD_ENTRIES);
        let ctl = Control::new();
        pool.add(vec![job(10), job(20)]);
        let (ten, _) = pool.claim(&ctl).expect("no failure").expect("10 is taken");
        pool.deliver(ten, inline(1), vec![child(10, 0), child(10, 1)]).expect("the listing is delivered");
        assert_eq!(found_keys(&pool), vec![child(10, 1).key, child(10, 0).key], "the last subfolder is the nearest");
        // 10's subfolders come before 20, its later sibling.
        let (next, _) = pool.claim(&ctl).expect("no failure").expect("an offer is taken");
        assert_eq!(next.key, child(10, 1).key);
        pool.add(vec![child(10, 0)]);
        assert_eq!(pool.offered_keys(), vec![vec![20]], "the walk's offer of a found folder leaves it found");
        // A listing of many subfolders offers the nearest within the window.
        let (sub, _) = pool.claim(&ctl).expect("no failure").expect("an offer is taken");
        let many: Vec<Job> = (0..u64::try_from(OFFER_WINDOW + 10).unwrap()).map(|at| child(30, at)).collect();
        pool.deliver(sub, inline(1), many).expect("the listing is delivered");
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
        let (ten, _) = pool.claim(&ctl).expect("no failure").expect("10 is taken");
        let (twenty, _) = pool.claim(&ctl).expect("no failure").expect("20 is taken");
        pool.deliver(ten, inline(3), vec![child(10, 0)]).expect("the listing is delivered");
        let mut st = pool.lock();
        // The walk comes to 25 (a folder never offered): 10's listing and its subfolder's offer, and 20's listing in
        // progress go; 30 and the rest stay.
        assert!(matches!(st.reach(&vec![25], &job(25).path), Reached::Here));
        assert_eq!((st.held, st.results.len(), st.taken.len(), st.found.len()), (0, 0, 0, 0));
        assert_eq!(st.pending.keys().cloned().collect::<Vec<_>>(), vec![vec![30], vec![40], vec![50]]);
        drop(st);
        pool.deliver(twenty, inline(1), vec![child(20, 0)]).expect("the listing is delivered");
        assert!(pool.lock().results.is_empty() && found_keys(&pool).is_empty(), "a listing passed by is dropped");
        // 30 is listed, and the walk comes to key 30 for another folder: the listing is not taken.
        list(&pool, &ctl, 30, inline(2));
        let mut st = pool.lock();
        assert!(matches!(st.reach(&vec![30], &job(31).path), Reached::Here));
        assert_eq!(st.held, 0);
        assert!(matches!(st.reach(&vec![40], &job(40).path), Reached::Here), "an offer no worker took");
        assert!(!st.pending.contains_key(&vec![40]), "is withdrawn");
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
        assert!(!st.make_room().expect("no failure"), "nothing held is farther than 90");
        assert_eq!((st.results.len(), st.pending.len(), st.dropped), (1, 1, 0));
        // The walk takes 10's listing: the bound has room, and 90 can be taken.
        assert!(st.take_result(&vec![10]).is_some());
        assert_eq!(st.held, 0);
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
        let (nearer, _) = pool.claim(&ctl).expect("no failure").expect("the nearer folder is taken");
        assert_eq!(nearer.key, vec![10], "the nearer folder is taken");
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
