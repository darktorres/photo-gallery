//! The folders the workers' pool knows (`pool`), each in one state: offered by the walk, offered by a worker's listing,
//! being listed, or listed. A folder's state is set with [`Folders::set`], which takes the one it had, and it leaves
//! with [`Folders::release`], so a folder is never in two states, and the weight of the listings held is added and
//! taken off in one place each.
//!
//! Each state has a map of its own, in walk order, as the pool asks each for what one map could answer only by scanning
//! past the listings held: the walk's first offer, the workers' farthest one, and how many wait or are being listed.

use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::Arc;

use pg_model::containers::MapExt as _;
use pg_model::meter::Counter;

use crate::job::{Job, Key, Outcome};

/// A folder offered by a worker's listing, or one whose listing was dropped.
pub(crate) struct Offer {
    pub(crate) job: Job,
    /// For a folder whose listing was dropped, that listing's weight: the folder is parked until the walk is within
    /// reach of it (`PoolState::within_reach`), and its next listing is kept until the walk takes it. `None` for a
    /// subfolder a listing offered.
    pub(crate) parked: Option<usize>,
}

/// A folder a worker is listing.
pub(crate) struct InProgress {
    /// The entries the worker has listed so far: the listing's weight until it is delivered, less one. Each claim makes
    /// its own, so it also tells one listing of the folder from another (`Pool::deliver`).
    pub(crate) progress: Arc<Counter>,
    /// The folder's listing was dropped once ([`Offer::parked`]).
    pub(crate) again: bool,
}

/// A listing a worker delivered, with its folder's job (parked if the listing is dropped to make room).
pub(crate) struct Held {
    pub(crate) job: Job,
    pub(crate) outcome: Outcome,
    /// The folder's listing was dropped once ([`Offer::parked`]): this one is not dropped.
    pub(crate) again: bool,
}

/// What the pool has of a folder.
pub(crate) enum State {
    /// The walk offered it, and no worker has taken it.
    Offered(Job),
    /// A worker's listing offered it (or its own listing was dropped), and no worker has taken it.
    Found(Offer),
    /// A worker is listing it.
    Taken(InProgress),
    /// Its listing waits for the walk.
    Held(Held),
}

/// The folders of a pool (see the module docs).
#[derive(Default)]
pub(crate) struct Folders {
    offered: BTreeMap<Key, Job>,
    found: BTreeMap<Key, Offer>,
    taken: BTreeMap<Key, InProgress>,
    held: BTreeMap<Key, Held>,
    /// The weight of `held`.
    weight: usize,
}

impl Folders {
    /// Puts folder `key` in `state`, in place of any state it had.
    pub(crate) fn set(&mut self, key: Key, state: State) {
        drop(self.release(&key));
        match state {
            State::Offered(job) => self.offered.put_new(key, job),
            State::Found(offer) => self.found.put_new(key, offer),
            State::Taken(listing) => self.taken.put_new(key, listing),
            State::Held(held) => {
                self.weight = self.weight.saturating_add(held.outcome.weight());
                self.held.put_new(key, held);
            }
        }
    }

    /// Takes folder `key` out: the state it had, if the pool knew it.
    pub(crate) fn release(&mut self, key: &Key) -> Option<State> {
        if let Some(job) = self.offered.remove(key) {
            return Some(State::Offered(job));
        }
        if let Some(offer) = self.found.remove(key) {
            return Some(State::Found(offer));
        }
        if let Some(listing) = self.taken.remove(key) {
            return Some(State::Taken(listing));
        }
        let held = self.held.remove(key)?;
        self.weight = self.weight.saturating_sub(held.outcome.weight());
        Some(State::Held(held))
    }

    /// Releases every folder whose key is below `key`. Each goes once, from the front of its map, so this costs nothing
    /// while there is none.
    pub(crate) fn release_before(&mut self, key: &Key) {
        while let Some(first) = self.first().filter(|first| *first < key).cloned() {
            drop(self.release(&first));
        }
    }

    /// Releases every folder below folder `parent`: those whose keys begin with its key, itself left out.
    pub(crate) fn release_under(&mut self, parent: &Key) {
        let mut under: Vec<Key> = keys_under(&self.offered, parent).cloned().collect();
        under.extend(keys_under(&self.found, parent).cloned());
        under.extend(keys_under(&self.taken, parent).cloned());
        under.extend(keys_under(&self.held, parent).cloned());
        for key in &under {
            drop(self.release(key));
        }
    }

    /// Whether the pool has folder `key`, in any state.
    pub(crate) fn contains(&self, key: &Key) -> bool {
        self.offered.contains_key(key)
            || self.found.contains_key(key)
            || self.taken.contains_key(key)
            || self.held.contains_key(key)
    }

    /// The folders the walk offered that no worker has taken, in walk order.
    pub(crate) fn offered(&self) -> &BTreeMap<Key, Job> {
        &self.offered
    }

    /// The folders the workers' listings offered (and the folders whose listings were dropped) that no worker has
    /// taken, in walk order.
    pub(crate) fn found(&self) -> &BTreeMap<Key, Offer> {
        &self.found
    }

    /// The folders a worker is listing, in walk order.
    pub(crate) fn taken(&self) -> &BTreeMap<Key, InProgress> {
        &self.taken
    }

    /// The listings delivered that the walk has not taken yet, in walk order.
    pub(crate) fn held(&self) -> &BTreeMap<Key, Held> {
        &self.held
    }

    /// The weight of the listings held ([`Outcome::weight`]).
    pub(crate) fn weight(&self) -> usize {
        self.weight
    }

    /// The first key in walk order, of every state.
    fn first(&self) -> Option<&Key> {
        let first =
            [self.offered.keys().next(), self.found.keys().next(), self.taken.keys().next(), self.held.keys().next()];
        first.into_iter().flatten().min()
    }
}

/// The keys of `map` that begin with `parent` and are longer: they sort together, right after it.
fn keys_under<'a, T>(map: &'a BTreeMap<Key, T>, parent: &'a Key) -> impl Iterator<Item = &'a Key> {
    map.range::<Key, _>((Bound::Excluded(parent), Bound::Unbounded))
        .map(|(key, _)| key)
        .take_while(move |key| key.starts_with(parent))
}

#[cfg(test)]
mod tests {
    use pg_model::name::Name;
    use pg_model::rules::Path as RulePath;

    use super::*;
    use crate::job::Listed;

    fn job(key: &[u64]) -> Job {
        Job {
            key: key.to_vec(),
            path: RulePath { anchor: Name::from("D:"), parts: vec![Name::from(format!("{key:?}").as_str())] },
            device: None,
            volume: 1,
            chain: Vec::new(),
        }
    }

    fn offered(key: &[u64]) -> State {
        State::Offered(job(key))
    }

    fn found(key: &[u64]) -> State {
        State::Found(Offer { job: job(key), parked: None })
    }

    fn taken() -> State {
        State::Taken(InProgress { progress: Arc::default(), again: false })
    }

    /// A folder listed with no entries: it weighs one.
    fn held(key: &[u64]) -> State {
        let listed = Listed { rows: pg_catalog::FolderRows::default(), entries: Vec::new(), ignored: 0 };
        State::Held(Held { job: job(key), outcome: Outcome::Inline(listed), again: false })
    }

    /// The folders in each state (offered, found, taken, held), and the weight held.
    fn counts(folders: &Folders) -> ([usize; 4], usize) {
        let counts = [folders.offered.len(), folders.found.len(), folders.taken.len(), folders.held.len()];
        (counts, folders.weight())
    }

    #[test]
    fn a_folder_is_in_one_state_and_its_weight_goes_with_its_listing() {
        let mut folders = Folders::default();
        let key = vec![1];
        folders.set(key.clone(), offered(&key));
        assert_eq!(counts(&folders), ([1, 0, 0, 0], 0));
        folders.set(key.clone(), found(&key));
        assert_eq!(counts(&folders), ([0, 1, 0, 0], 0));
        folders.set(key.clone(), taken());
        assert_eq!(counts(&folders), ([0, 0, 1, 0], 0));
        folders.set(key.clone(), held(&key));
        assert_eq!(counts(&folders), ([0, 0, 0, 1], 1));
        folders.set(key.clone(), held(&key));
        assert_eq!(counts(&folders), ([0, 0, 0, 1], 1), "a second listing replaces the first, its weight too");
        assert!(folders.contains(&key));
        assert!(matches!(folders.release(&key), Some(State::Held(_))));
        assert_eq!(counts(&folders), ([0; 4], 0));
        assert!(folders.release(&key).is_none() && !folders.contains(&key));
    }

    #[test]
    fn what_is_before_a_key_or_under_a_folder_is_released_in_every_state() {
        let filled = || {
            let mut folders = Folders::default();
            folders.set(vec![1], held(&[1]));
            folders.set(vec![2], offered(&[2]));
            folders.set(vec![2, 1], offered(&[2, 1]));
            folders.set(vec![2, 2], found(&[2, 2]));
            folders.set(vec![2, 3], taken());
            folders.set(vec![2, 4, 1], held(&[2, 4, 1]));
            folders.set(vec![3], offered(&[3]));
            folders
        };
        let mut folders = filled();
        folders.release_before(&vec![2, 3]);
        assert_eq!(counts(&folders), ([1, 0, 1, 1], 1), "2,3 itself and what follows it stay");
        let mut folders = filled();
        folders.release_under(&vec![2]);
        assert_eq!(counts(&folders), ([2, 0, 0, 1], 1), "the folder itself and its siblings stay");
        assert!(folders.contains(&vec![1]) && folders.contains(&vec![2]) && folders.contains(&vec![3]));
    }
}
