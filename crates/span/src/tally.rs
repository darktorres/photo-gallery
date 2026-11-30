//! Tallies: a step repeated many times (a batch's write, a tier's query, a worker's wait), totalled across the threads
//! that run it. A tally's times are thread time (the sum over threads), so they can exceed the wall time of the span
//! that owns them.
//!
//! A tally belongs to a span that declares `tally_scope = true` (the subscriber gives that span a [`Scope`]). There are
//! two ways to reach one:
//!
//! - [`TallyHandle`]: created for a span the caller holds (the scan's walk span owns its twelve counters this way).
//! - [`tally_here`] and [`tally_timer`]: a call from anywhere on the thread, credited to the nearest enabled scope
//!   above the thread's current span (a transaction's wait, hold and commit, which many callers reach).
//!
//! A [`Class`] says what a tally is: its name, whether it always times (a per-folder or per-batch step) or times only
//! under [`set_timing`](crate::set_timing) (a per-file or per-row one), and whether its totals roll up into the enclosing
//! spans' at each close. A tally of a span the filter disabled is inert but still counts the thread's movement.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tracing_subscriber::registry::{LookupSpan, Registry};

use crate::pulse;

/// What a tally is: its name in the records, whether it always times, and whether its totals roll up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Class {
    /// The tally's name in the records (`catalog.tx.wait`).
    pub name: &'static str,
    /// True: the tally times each occurrence. False: it counts always and times only while [`crate::timing`] is on.
    pub timed: bool,
    /// True: at each child span's close, the child's totals are added to every enclosing span's totals too, so a pass
    /// that includes its transactions' waits reports them without a walk.
    pub rollup: bool,
}

/// One tally's totals, shared by every handle and every thread that adds to it.
pub struct TallyData {
    class: Class,
    count: AtomicU64,
    total_ns: AtomicU64,
    max_ns: AtomicU64,
    items: AtomicU64,
}

/// A point-in-time reading of a tally's totals.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Totals {
    /// Occurrences so far.
    pub count: u64,
    /// The sum of the timed occurrences, in milliseconds (thread time).
    pub total_ms: f64,
    /// The longest timed occurrence, in milliseconds.
    pub max_ms: f64,
    /// Items the occurrences processed.
    pub items: u64,
}

impl TallyData {
    /// A tally with nothing added yet.
    pub fn new(class: Class) -> TallyData {
        TallyData {
            class,
            count: AtomicU64::new(0),
            total_ns: AtomicU64::new(0),
            max_ns: AtomicU64::new(0),
            items: AtomicU64::new(0),
        }
    }

    /// The tally's class.
    pub fn class(&self) -> Class {
        self.class
    }

    /// Adds one occurrence that took `dur` (if it was timed) and processed `items`. Bumps the calling thread's movement.
    pub fn add(&self, dur: Option<Duration>, items: u64) {
        self.count.fetch_add(1, Ordering::Relaxed);
        self.items.fetch_add(items, Ordering::Relaxed);
        if let Some(dur) = dur {
            let ns = u64::try_from(dur.as_nanos()).unwrap_or(u64::MAX);
            self.total_ns.fetch_add(ns, Ordering::Relaxed);
            self.max_ns.fetch_max(ns, Ordering::Relaxed);
        }
        pulse::tick();
    }

    /// Adds a child's totals (a rollup): counts, times and items, the maximum kept as the larger.
    pub fn absorb(&self, other: Totals) {
        self.count.fetch_add(other.count, Ordering::Relaxed);
        self.items.fetch_add(other.items, Ordering::Relaxed);
        let total_ns = u64::try_from(from_ms(other.total_ms).as_nanos()).unwrap_or(u64::MAX);
        self.total_ns.fetch_add(total_ns, Ordering::Relaxed);
        let max_ns = u64::try_from(from_ms(other.max_ms).as_nanos()).unwrap_or(u64::MAX);
        self.max_ns.fetch_max(max_ns, Ordering::Relaxed);
    }

    /// The totals now.
    pub fn snapshot(&self) -> Totals {
        Totals {
            count: self.count.load(Ordering::Relaxed),
            total_ms: ms(self.total_ns.load(Ordering::Relaxed)),
            max_ms: ms(self.max_ns.load(Ordering::Relaxed)),
            items: self.items.load(Ordering::Relaxed),
        }
    }
}

/// Milliseconds of a count of nanoseconds, for the records (a float, as the records hold times).
fn ms(ns: u64) -> f64 {
    Duration::from_nanos(ns).as_secs_f64() * 1000.0
}

/// A duration from milliseconds, clamped to zero for a value that is negative or not finite.
fn from_ms(ms: f64) -> Duration {
    Duration::try_from_secs_f64(ms / 1000.0).unwrap_or_default()
}

/// The tallies a scope span owns, by name: the subscriber inserts one for each span with `tally_scope = true`.
#[derive(Default)]
pub struct Scope {
    tallies: Mutex<BTreeMap<&'static str, Arc<TallyData>>>,
}

impl Scope {
    /// The tally named by `class`, created on first use. The scope lock is held only for the lookup.
    fn get_or_insert(&self, class: Class) -> Arc<TallyData> {
        let mut tallies = lock(&self.tallies);
        Arc::clone(tallies.entry(class.name).or_insert_with(|| Arc::new(TallyData::new(class))))
    }

    /// Every tally of this scope, for the subscriber's close and rollup, cloned out under the lock.
    pub fn all(&self) -> Vec<Arc<TallyData>> {
        lock(&self.tallies).values().cloned().collect()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A tally of a span the caller holds. Adds go to the span's scope when the span is enabled; a disabled span's handle is
/// inert, but its adds still bump the thread's movement, so a filtered span's loop still shows progress.
pub struct TallyHandle {
    data: Option<Arc<TallyData>>,
    class: Class,
}

/// Creates the handle of `class` on `span`. The span must have been created with `tally_scope = true` by a subscriber
/// that gives scopes; otherwise (or when the span is disabled) the handle is inert.
pub fn handle(span: &tracing::Span, class: Class) -> TallyHandle {
    let data = span.with_subscriber(|(id, dispatch)| {
        let registry = dispatch.downcast_ref::<Registry>()?;
        let span_ref = registry.span(id)?;
        let scope = span_ref.extensions().get::<Arc<Scope>>().cloned()?;
        Some(scope.get_or_insert(class))
    });
    TallyHandle { data: data.flatten(), class }
}

impl TallyHandle {
    /// Adds one occurrence that processed `items`, timed by the caller (`dur` only if the class times it).
    pub fn add(&self, dur: Option<Duration>, items: u64) {
        let dur = dur.filter(|_| self.class.timed || crate::timing());
        match &self.data {
            Some(data) => data.add(dur, items),
            None => pulse::tick(),
        }
    }

    /// The totals of this handle's tally now, or `None` when the handle is inert (its span is disabled).
    pub fn totals(&self) -> Option<Totals> {
        self.data.as_ref().map(|data| data.snapshot())
    }

    /// Times one occurrence: the timer adds it when dropped. Inert (no clock read) when the class does not time now.
    pub fn timer(&self) -> Timer<'_> {
        Timer { owner: Owner::Handle(self), start: self.starts_timing().then(Instant::now), items: 0 }
    }

    fn starts_timing(&self) -> bool {
        self.class.timed || crate::timing()
    }
}

/// Adds one occurrence of `class` to the nearest enabled scope above the calling thread's current span. A thread with
/// no enabled scope above it counts nothing (its movement still counts).
pub fn tally_here(class: Class, dur: Option<Duration>, items: u64) {
    match scope_here(class) {
        Some(data) => data.add(dur.filter(|_| class.timed || crate::timing()), items),
        None => pulse::tick(),
    }
}

/// Times one occurrence of `class` on the calling thread: added to the nearest enabled scope when the timer drops.
pub fn tally_timer(class: Class) -> Timer<'static> {
    let start = (class.timed || crate::timing()).then(Instant::now);
    Timer { owner: Owner::Here(class), start, items: 0 }
}

/// The tally of `class` in the nearest enabled scope above the thread's current span.
fn scope_here(class: Class) -> Option<Arc<TallyData>> {
    let current = tracing::Span::current();
    current.with_subscriber(|(id, dispatch)| {
        let registry = dispatch.downcast_ref::<Registry>()?;
        let span_ref = registry.span(id)?;
        span_ref.scope().find_map(|s| {
            let scope = s.extensions().get::<Arc<Scope>>().cloned()?;
            Some(scope.get_or_insert(class))
        })
    })?
}

/// Where a timer's occurrence goes: a handle's tally, or the nearest scope above the thread.
enum Owner<'a> {
    Handle(&'a TallyHandle),
    Here(Class),
}

/// A timed occurrence, added when dropped. Set the items it processed with [`Timer::items`].
pub struct Timer<'a> {
    owner: Owner<'a>,
    start: Option<Instant>,
    items: u64,
}

impl Timer<'_> {
    /// The items this occurrence processed.
    pub fn items(&mut self, n: u64) {
        self.items = n;
    }
}

impl Drop for Timer<'_> {
    fn drop(&mut self) {
        let dur = self.start.map(|s| s.elapsed());
        match &self.owner {
            Owner::Handle(handle) => handle.add(dur, self.items),
            Owner::Here(class) => tally_here(*class, dur, self.items),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLASS: Class = Class { name: "test.tally", timed: true, rollup: false };

    #[test]
    fn adds_accumulate_counts_items_and_times() {
        let data = TallyData::new(CLASS);
        data.add(Some(Duration::from_millis(3)), 2);
        data.add(Some(Duration::from_millis(5)), 1);
        data.add(None, 4);
        let t = data.snapshot();
        assert_eq!(t.count, 3);
        assert_eq!(t.items, 7);
        assert!((t.total_ms - 8.0).abs() < 1e-6);
        assert!((t.max_ms - 5.0).abs() < 1e-6);
    }

    #[test]
    fn a_rollup_absorbs_a_child_total() {
        let parent = TallyData::new(CLASS);
        parent.absorb(Totals { count: 2, total_ms: 10.0, max_ms: 7.0, items: 3 });
        let t = parent.snapshot();
        assert_eq!((t.count, t.items), (2, 3));
        assert!((t.max_ms - 7.0).abs() < 1e-6);
    }

    #[test]
    fn a_tally_with_no_scope_counts_nothing_but_does_not_panic() {
        tally_here(CLASS, Some(Duration::from_millis(1)), 1);
        let _t = tally_timer(CLASS);
    }
}
