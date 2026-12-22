//! The change pump: a thread that takes a bus's changes and queues a run of a QObject's handler onto the Qt thread for
//! them. What came in is gathered while a run is queued, so at most one is queued at a time, and the Qt thread runs one
//! per event-loop turn at most. The library's model, the Yandex panel, the log view and the inbox view each start one.

use core::pin::Pin;
use std::io;
use std::panic::Location;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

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
/// window is closing), and then nothing is left to show the reply in: the reply is dropped, and the drop is logged at debug.
/// This is the one place that rule is kept: every reply to the Qt thread goes through here.
///
/// So each handler that runs on the Qt thread is a span there (`ui.dispatch`, debug, owning its transactions' tallies): the
/// object it is for, the call that queued it (`call`: the caller's file, line and column, which `#[track_caller]` gives,
/// since one object has many: the library's model alone queues from ten places), how long it waited in the Qt thread's
/// queue (`queued_ms`), and its own time. A handler that holds the GUI thread for [`SLOW_DISPATCH`] or more is an info
/// record (`ui.dispatch_slow`), whatever the level, with the same fields: two stalls on `Library` (823 and 144 ms) once
/// named no call. Each handler's time is folded into [`take_longest_held_ms`] too.
#[track_caller]
pub fn deliver<T: Threading + 'static>(thread: &CxxQtThread<T>, f: impl FnOnce(Pin<&mut T>) + Send + 'static) {
    deliver_from(Location::caller(), thread, f);
}

/// [`deliver`], its `call` given: for a wrapper that reaches `deliver` from inside a closure, where `#[track_caller]`
/// does not reach (it takes `Location::caller()` at its own top, under its own `#[track_caller]`, and passes it here).
pub fn deliver_from<T: Threading + 'static>(
    call: &'static Location<'static>,
    thread: &CxxQtThread<T>,
    f: impl FnOnce(Pin<&mut T>) + Send + 'static,
) {
    let queued = Instant::now();
    if thread.queue(move |object: Pin<&mut T>| dispatched(queued, call, object, f)).is_err() {
        tracing::debug!(call = %call, "a reply to the Qt thread found its window gone; it is dropped");
    }
}

/// Runs `f` on the Qt thread's `object` as the `ui.dispatch` span says ([`deliver`]); `queued` is when it was queued, and
/// `call` the code that queued it.
fn dispatched<T: 'static>(
    queued: Instant,
    call: &'static Location<'static>,
    object: Pin<&mut T>,
    f: impl FnOnce(Pin<&mut T>),
) {
    let began = Instant::now();
    let object_name = short_type_name::<T>();
    let queued_ms = millis(began.saturating_duration_since(queued));
    let span = pg_span::pg_span!(
        tracing::Level::DEBUG,
        "ui.dispatch",
        object = object_name,
        call = %call,
        queued_ms,
        tally_scope = true
    );
    span.in_scope(|| f(object));
    let ran = began.elapsed();
    let ran_ms = millis(ran);
    // Only the Qt thread writes this mark (`dispatched` runs there alone), so no other write can come between this load
    // and the store: the mark is raised exactly as `fetch_max` raises it.
    if ran_ms > LONGEST_HELD_MS.load(Ordering::Relaxed) {
        LONGEST_HELD_MS.store(ran_ms, Ordering::Relaxed);
    }
    if ran >= SLOW_DISPATCH {
        tracing::info!(object = object_name, call = %call, queued_ms, ran_ms, "ui.dispatch_slow");
    }
}

/// A handler on the Qt thread this slow is said (`ui.dispatch_slow`): the window did not paint meanwhile.
pub const SLOW_DISPATCH: Duration = Duration::from_millis(100);

/// The longest one handler held the Qt thread since the last [`take_longest_held_ms`], in milliseconds.
static LONGEST_HELD_MS: AtomicU64 = AtomicU64::new(0);

/// The longest one handler ([`deliver`]'s or a pump's) held the Qt thread since the last take, in milliseconds; the take
/// starts the next period. For the window's lag gauge (`ui.lag_ms`), which folds it in: its heartbeat (a one-second
/// timer) sees a stall only where the stall covers a beat's due time, and is late by that overlap alone, so a handler
/// that held the thread between two beats left the gauge at 0-1 ms (the 823 and 144 ms stalls on `Library`). The time a
/// handler runs is the time the thread could do nothing else, which is the lag those beats could not see.
pub fn take_longest_held_ms() -> u64 {
    LONGEST_HELD_MS.swap(0, Ordering::Relaxed)
}

/// The last segment of `T`'s path (`GalleryModel`, not the module path), for the records.
fn short_type_name<T>() -> &'static str {
    let full = std::any::type_name::<T>();
    full.rsplit("::").next().unwrap_or(full)
}

/// Milliseconds of `d`, saturated, for the records.
fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// Locks `shared`, the pending changes, for the pump and the Qt thread. A poisoned lock is taken as it is, so the changes
/// survive a panic on the other side.
pub fn lock<P>(shared: &Mutex<Pending<P>>) -> MutexGuard<'_, Pending<P>> {
    // A panic on the other side leaves the changes as they were: the next run handles them.
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts the thread `name`: it waits for the next change (`recv`; `None` when the bus is gone, which ends it), gathers
/// it (`add`), and queues `run` onto `thread`'s object when no run is queued. It ends with the window too (the queue
/// fails then). An error when the thread couldn't start. Each run is a `ui.dispatch` as [`deliver`]'s handlers are, its
/// `call` the code that started the pump (`#[track_caller]`), which names the pump's `run`.
#[track_caller]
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
    let call = Location::caller();
    let shared: Arc<Mutex<Pending<P>>> = Arc::default();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            // The wait for the bus's next change is idle: the thread has nothing to do until it comes.
            let mut next = move || {
                let _idle = pg_span::idle_for("pump_wait");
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
                    let queued = Instant::now();
                    let handle =
                        move |object: Pin<&mut T>| dispatched(queued, call, object, |object| run(object, pending));
                    if thread.queue(handle).is_err() {
                        break;
                    }
                }
            }
        })
        .map(drop)
}

#[cfg(test)]
mod tests {
    use std::fmt::Debug;

    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata, Subscriber};

    use super::*;

    /// An event as the test's subscriber took it: its fields by name, as text (the message is `message`).
    struct Taken(Vec<(String, String)>);

    impl Taken {
        fn field(&self, name: &str) -> Option<&str> {
            self.0.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
        }
    }

    impl Visit for Taken {
        fn record_str(&mut self, field: &Field, value: &str) {
            self.0.push((field.name().to_string(), value.to_string()));
        }
        fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
            self.0.push((field.name().to_string(), format!("{value:?}")));
        }
    }

    /// A subscriber that keeps every event, for the test that runs under it (`with_default`); spans are taken and
    /// ignored.
    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Vec<Taken>>>);

    impl Subscriber for Recorder {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, event: &Event<'_>) {
            let mut taken = Taken(Vec::new());
            event.record(&mut taken);
            self.0.lock().unwrap().push(taken);
        }
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
    }

    /// The object a handler runs on, as a Qt object would be.
    struct Model;

    // A handler that holds the Qt thread past `SLOW_DISPATCH` is said with the object and the call that queued it; a quick
    // one is not. Its time is the longest hold the lag gauge takes, and the take starts the next period.
    #[test]
    fn a_slow_handler_names_its_call_and_is_the_longest_hold_the_gauge_takes() {
        let recorder = Recorder::default();
        let events = Arc::clone(&recorder.0);
        let call = Location::caller();
        let mut model = Model;
        tracing::subscriber::with_default(recorder, || {
            // The take starts this test's period; what held the thread before it is not this test's.
            let before = take_longest_held_ms();
            tracing::debug!(before_ms = before, "the period before this test's");
            dispatched(Instant::now(), call, Pin::new(&mut model), |_| {
                std::thread::sleep(SLOW_DISPATCH + Duration::from_millis(20));
            });
            dispatched(Instant::now(), call, Pin::new(&mut model), |_| {});
        });
        let events = events.lock().unwrap();
        let slow: Vec<&Taken> = events.iter().filter(|e| e.field("message") == Some("ui.dispatch_slow")).collect();
        assert_eq!(slow.len(), 1, "only the slow handler is said");
        assert_eq!(slow[0].field("object"), Some("Model"));
        assert_eq!(slow[0].field("call"), Some(call.to_string().as_str()), "the record names the call that queued it");
        assert!(slow[0].field("ran_ms").and_then(|ms| ms.parse::<u64>().ok()).is_some_and(|ms| ms >= 120));
        let held = take_longest_held_ms();
        assert!(held >= 120, "the slow handler is the longest hold: {held} ms");
        assert_eq!(take_longest_held_ms(), 0, "the take starts the next period");
    }
}
