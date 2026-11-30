//! The emitting side of the logging pipeline.
//!
//! - [`pg_span!`]: a span with the standard counters declared (`items`, `bytes`, `failed`, `paused_ms`, `total`), so the
//!   subscriber can record them and read them at close. Other fields (`pass = "scan"`, `lane = 2`, `tally_scope = true`,
//!   `rollup = true`) are ordinary fields the caller passes. The counters are set with [`Counts`].
//! - [`tick`]: each thread's movement counters. Loops call it and emit nothing; the watchdog in `pg-log` reads the
//!   counters from live state and decides whether a stalled span is stalled.
//! - [`tally_here`] and [`TallyHandle`]: a step repeated many times, totalled across the threads that run it, attached
//!   to the span that owns it.
//! - [`read_gauges`]: named numbers the watchdog reads on each snapshot (database sizes, allocator use); registered with
//!   [`gauge()`](crate::gauge()).
//! - [`adopt`]: keeps a span entered on a thread that was spawned inside it, until that thread ends.
//!
//! Emitters use `tracing`'s own macros for events and for spans without counters; this crate adds only what `tracing`
//! lacks. Nothing here writes a record or keeps a file, and nothing here decides a verdict.

#![forbid(unsafe_code)]

mod clock;
mod gauge;
mod holder;
mod pulse;
mod tally;

use std::time::Duration;

// Every item has one public path: the root. The modules are private; their items are re-exported here.
pub use clock::{mono_ms, set_timing, timing};
pub use gauge::{gauge, read_all as read_gauges};
pub use holder::{set_write_lock_holder, write_lock_holders};
pub use pulse::{
    Depth, Pulse, Statement, current, idle, in_statement, note, parked, paused, set_exit_hook, snapshot, sql_tick, tick,
};
pub use tally::{Class, Scope, TallyData, TallyHandle, Timer, Totals, handle as tally_handle, tally_here, tally_timer};

/// Declares a span with the standard counters (`items`, `bytes`, `failed`, `paused_ms`, `total`) as Empty fields, then
/// the caller's fields. The level may be a runtime value, as `tracing`'s macros accept.
///
/// ```ignore
/// let span = pg_span::pg_span!(tracing::Level::INFO, "pass.scan", pass = "scan", tally_scope = true);
/// let _enter = span.enter();
/// span.items(12);
/// ```
#[macro_export]
macro_rules! pg_span {
    ($level:expr, $name:expr $(, $($rest:tt)*)?) => {
        ::tracing::span!(
            $level,
            $name,
            items = ::tracing::field::Empty,
            bytes = ::tracing::field::Empty,
            failed = ::tracing::field::Empty,
            paused_ms = ::tracing::field::Empty,
            total = ::tracing::field::Empty,
            $($($rest)*)?
        )
    };
}

/// The standard counters of a span, set while it is open. A disabled span ignores them.
pub trait Counts {
    /// Items this step processed.
    fn items(&self, n: u64);
    /// Bytes this step processed.
    fn bytes(&self, n: u64);
    /// Items that failed in this step.
    fn failed(&self, n: u64);
    /// Time this step was paused by the user (its wall time includes it).
    fn paused(&self, d: Duration);
    /// The total of what this step will process, where it is known in O(1). Set it before the loop, or as soon as it
    /// is known: the snapshot shows the rate against it.
    fn total(&self, n: u64);
}

impl Counts for tracing::Span {
    fn items(&self, n: u64) {
        self.record("items", n);
    }

    fn bytes(&self, n: u64) {
        self.record("bytes", n);
    }

    fn failed(&self, n: u64) {
        self.record("failed", n);
    }

    fn paused(&self, d: Duration) {
        self.record("paused_ms", d.as_secs_f64() * 1000.0);
    }

    fn total(&self, n: u64) {
        self.record("total", n);
    }
}

/// Holds `span` entered on the calling thread until the thread ends. For a thread spawned inside a span (the pipeline's
/// workers, `pg-dedup`'s joins): its records and movement belong to that span, and without this the span would look
/// stalled as soon as the spawner leaves it.
pub fn adopt(span: &tracing::Span) {
    thread_local! {
        static ADOPTED: std::cell::RefCell<Vec<tracing::span::EnteredSpan>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let entered = span.clone().entered();
    // A thread already tearing down cannot hold anything: the span is then simply not entered there.
    let _ = ADOPTED.try_with(|held| held.borrow_mut().push(entered));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_ms_does_not_go_back() {
        let a = mono_ms();
        let b = mono_ms();
        assert!(b >= a);
    }

    #[test]
    fn timing_flag_round_trips() {
        let before = timing();
        set_timing(true);
        assert!(timing());
        set_timing(before);
        assert_eq!(timing(), before);
    }
}
