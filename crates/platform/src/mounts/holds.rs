//! For tests: listings and identity reads held at a gate, and a read's expiry decided by what is held, not by the clock.
//! A test's listing or identity closure calls [`Holds::hold`]; the reader is given [`Holds::expiry`], so a read expires
//! once everything it still waits for is held, however slow the machine runs the rest.

use std::collections::BTreeSet;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::reader::{Expiry, Waiting};
use super::source::ReadKey;

/// What a test holds.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Held {
    /// The listing of the mounts.
    Listing,
    /// The identity read of a key.
    Identity(ReadKey),
}

#[derive(Default)]
struct State {
    /// What waits at its gate now.
    parked: BTreeSet<Held>,
    /// What has been released: it passes from then on.
    released: BTreeSet<Held>,
}

/// The gates of one test.
#[derive(Default)]
pub struct Holds {
    state: Mutex<State>,
    changed: Condvar,
}

impl Holds {
    /// Waits here until `item` is released; returns at once when it has been.
    pub fn hold(&self, item: Held) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.released.contains(&item) {
            return;
        }
        let new = state.parked.insert(item.clone());
        tracing::trace!(new, "mounts.holds: held");
        while !state.released.contains(&item) {
            state = self.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Lets `item` pass, now and from now on.
    pub fn release(&self, item: Held) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let parked = state.parked.remove(&item);
        let new = state.released.insert(item);
        tracing::trace!(parked, new, "mounts.holds: released");
        self.changed.notify_all();
    }

    /// Whether everything a read waits for is held at its gate now.
    pub fn holds_all(&self, waiting: Waiting<'_>) -> bool {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match waiting {
            Waiting::Listing => state.parked.contains(&Held::Listing),
            Waiting::Identities(keys) => keys.iter().all(|key| state.parked.contains(&Held::Identity(key.clone()))),
        }
    }

    /// The expiry that ends a read once [`Holds::holds_all`] what it waits for. The read's own deadline stays the backstop,
    /// so a test gives its reader a long one.
    #[must_use]
    pub fn expiry(self: &Arc<Holds>) -> Expiry {
        let holds = Arc::clone(self);
        Arc::new(move |until: Instant, waiting: Waiting<'_>| {
            (!holds.holds_all(waiting) && Instant::now() < until).then_some(Duration::from_millis(1))
        })
    }
}
