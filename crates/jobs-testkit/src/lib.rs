//! Test helpers over the job layer. A bus that fails its test when the test ends, if anything was published on it
//! ([`Quiet`]): the code under test that reports through a bus (the thumbnail cache's events) gets one from here, an
//! event a test expects is read from its own subscription, and any other fails the test, as the panicking report it
//! replaces did. And a notice sink that records what it is told ([`RecordingSink`]), for the tests of the workers that
//! post through one (the job, the writer).

#![forbid(unsafe_code)]

use std::fmt::Debug;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use pg_jobs::NoticeSink;
use pg_jobs::events::{Bus, Subscription};
use pg_model::notice::{KeyBuf, Notice, Trigger};

/// What a [`RecordingSink`] was told, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    /// A notice posted.
    Post(Notice),
    /// The notices under a key replaced by these.
    Replace(KeyBuf, Vec<Notice>),
    /// A trigger resolved.
    Resolve(Trigger),
}

/// A notice sink that keeps every call, for a test to look at ([`RecordingSink::take`]), and counts the pokes.
#[derive(Default)]
pub struct RecordingSink {
    log: Mutex<Log>,
}

/// What a [`RecordingSink`] has kept: the calls since its last take, and the pokes so far.
#[derive(Default)]
struct Log {
    calls: Vec<Call>,
    pokes: usize,
}

impl RecordingSink {
    /// A recording sink, shared the way the jobs take it.
    pub fn new() -> Arc<RecordingSink> {
        Arc::new(RecordingSink::default())
    }

    fn log(&self) -> MutexGuard<'_, Log> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The calls since the last take, in order.
    pub fn take(&self) -> Vec<Call> {
        std::mem::take(&mut self.log().calls)
    }

    /// The calls since the last take, left in place.
    pub fn calls(&self) -> Vec<Call> {
        self.log().calls.clone()
    }

    /// The notices posted since the last take, in order (the replaces and clears left out).
    pub fn posted(&self) -> Vec<Notice> {
        self.calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::Post(notice) => Some(notice),
                Call::Replace(..) | Call::Resolve(_) => None,
            })
            .collect()
    }

    /// The pokes so far.
    pub fn pokes(&self) -> usize {
        self.log().pokes
    }

    fn push(&self, call: Call) {
        self.log().calls.push(call);
    }
}

impl NoticeSink for RecordingSink {
    fn post(&self, notice: Notice) {
        self.push(Call::Post(notice));
    }

    fn replace(&self, scope: KeyBuf, notices: Vec<Notice>) {
        self.push(Call::Replace(scope, notices));
    }

    fn resolve(&self, trigger: Trigger) {
        self.push(Call::Resolve(trigger));
    }

    fn poke(&self) {
        self.log().pokes += 1;
    }
}

/// The watch on a bus: dropped at the end of its test, it fails the test if anything was published and not taken.
pub struct Quiet<E: Clone + Debug> {
    events: Subscription<E>,
}

impl<E: Clone + Debug> Quiet<E> {
    /// A bus to give the code under test, and the watch on it. Declare the watch before what publishes on the bus, so
    /// the watch is dropped after it (locals drop in reverse order).
    pub fn bus() -> (Arc<Bus<E>>, Quiet<E>) {
        let bus = Arc::new(Bus::new(64));
        let events = bus.subscribe();
        (bus, Quiet { events })
    }
}

impl<E: Clone + Debug> Quiet<E> {
    /// Fails the test if anything was published and not taken. A test whose cache is leaked (never dropped) calls this
    /// last; the drop does it otherwise.
    pub fn check(&self) {
        let taken = self.events.take();
        assert!(taken.items.is_empty(), "events nobody expected: {:?}", taken.items);
    }
}

impl<E: Clone + Debug> Drop for Quiet<E> {
    fn drop(&mut self) {
        // A test that already failed keeps its own message.
        if !std::thread::panicking() {
            self.check();
        }
    }
}
