//! The change pump: a thread that takes a bus's changes and queues a run of a QObject's handler onto the Qt thread for
//! them. What came in is gathered while a run is queued, so at most one is queued at a time, and the Qt thread runs one
//! per event-loop turn at most. The library's model, the Yandex panel, the log view and the inbox view each start one.

use core::pin::Pin;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use cxx_qt::{CxxQtThread, Threading};

/// The changes the pump has taken and the Qt thread hasn't handled (gathered into `P`), and whether a run is queued
/// for them.
#[derive(Default)]
pub struct Pending<P> {
    /// The changes taken from the bus that the Qt thread hasn't handled yet, gathered by the pump's `add`.
    pub changes: P,
    /// Whether a run is already queued on the Qt thread for these changes, so the next change only joins them.
    pub queued: bool,
}

impl<P: Default> Pending<P> {
    /// What came in since the last run, taken on the Qt thread by the run: the next change queues another.
    pub fn take(shared: &Mutex<Pending<P>>) -> P {
        let mut pending = lock(shared);
        pending.queued = false;
        std::mem::take(&mut pending.changes)
    }
}

/// Queues `f` onto the Qt thread, to run on the object `thread` is for. The queue fails only when that object is gone (the
/// window is closing), and then nothing is left to show the reply in, so the failure is ignored. This is the one place that
/// rule is kept: every reply to the Qt thread goes through here.
pub fn deliver<T: Threading + 'static>(thread: &CxxQtThread<T>, f: impl FnOnce(Pin<&mut T>) + Send + 'static) {
    let _ = thread.queue(f);
}

/// Locks `shared`, the pending changes, for the pump and the Qt thread. A poisoned lock is taken as it is, so the changes
/// survive a panic on the other side.
pub fn lock<P>(shared: &Mutex<Pending<P>>) -> MutexGuard<'_, Pending<P>> {
    // A panic on the other side leaves the changes as they were: the next run handles them.
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts the thread `name`: it waits for the next change (`recv`; `None` when the bus is gone, which ends it), gathers
/// it (`add`), and queues `run` onto `thread`'s object when no run is queued. It ends with the window too (the queue
/// fails then). An error when the thread couldn't start.
pub fn start<T, C, P>(
    name: &str,
    thread: CxxQtThread<T>,
    mut recv: impl FnMut() -> Option<C> + Send + 'static,
    add: impl Fn(&mut P, C) + Send + 'static,
    run: fn(Pin<&mut T>, Arc<Mutex<Pending<P>>>),
) -> io::Result<()>
where
    T: Threading + 'static,
    P: Default + Send + 'static,
{
    let shared: Arc<Mutex<Pending<P>>> = Arc::default();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            // The wait for the bus's next change is idle: the thread has nothing to do until it comes.
            let mut next = move || {
                let _idle = pg_span::idle();
                recv()
            };
            while let Some(change) = next() {
                // Queued only when no run is: a run that is queued reads what this change is added to.
                let queue = {
                    let mut pending = lock(&shared);
                    add(&mut pending.changes, change);
                    !std::mem::replace(&mut pending.queued, true)
                };
                if queue {
                    let pending = Arc::clone(&shared);
                    if thread.queue(move |object| run(object, pending)).is_err() {
                        break;
                    }
                }
            }
        })
        .map(drop)
}
