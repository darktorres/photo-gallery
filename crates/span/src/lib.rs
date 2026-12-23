//! The emitting side of the logging pipeline.
//!
//! - [`pg_span!`]: a span with the standard counters declared (`items`, `bytes`, `failed`, `paused_ms`, `total`), which
//!   [`Counts`] sets. Other fields (`pass = "scan"`, `lane = 2`, `tally_scope = true`, `rollup = true`) are ordinary
//!   fields the caller passes; [`set_field`] sets one whose value is known only later.
//! - [`tick`]: each thread's movement counters. Loops call it and emit nothing; the watchdog in `pg-log` reads the
//!   counters from live state and decides whether a stalled span is stalled.
//! - [`tally_here`] and [`TallyHandle`]: a step repeated many times, totalled across the threads that run it, attached
//!   to the span that owns it.
//! - [`read_gauges`]: named numbers the watchdog reads on each snapshot (database sizes, allocator use); registered with
//!   [`gauge()`](crate::gauge()).
//! - [`resident!`]: the root span of a thread that lives as long as its service and waits for work between jobs, which
//!   the watchdog does not call stalled for waiting.
//! - [`adopt`]: keeps a span entered on a thread that was spawned inside it, until that thread ends.
//! - Open steps ([`Pulse::open_steps`]): every timer of an exclusive or nested [`Class`] is a step on its thread's
//!   fixed-depth stack while it runs, so the watchdog sees a long step before it ends. Waits name their reason
//!   ([`idle_for`], [`parked_for`]).
//! - Units ([`UnitScope`], [`unit_here`], [`current_unit`], [`link_units`]): the file, folder or batch a thread works
//!   on, its step breakdown, and the outlier event of a slow one. A user's pause ([`unit_paused`]) is kept out of a
//!   unit's time.
//! - [`live()`]: a span's `items`, `bytes`, `failed` and `total` as cheap atomic adds the watchdog reads while it runs.
//! - Flows ([`Class::flow`], [`balance`]): counts through a stage, with a balance the subscriber checks at close.
//! - The trace stream ([`trace()`], [`trace_unit`], [`drain_traces`]): fixed-width binary records per file, in
//!   per-thread rings.
//! - [`sql_stat`]: the per-statement SQL profile, as nested tallies; [`sql_reprepared`]: the recompiles before a run, as
//!   flows.
//!
//! Emitters use `tracing`'s own macros for events and for spans without counters; this crate adds only what `tracing`
//! lacks. Nothing here writes a record or keeps a file, and nothing here decides a verdict (the one event it emits is a
//! slow unit's outlier record, which the subscriber writes like any other event).

#![forbid(unsafe_code)]

mod breakdown;
mod clock;
mod gauge;
mod holder;
mod live;
mod names;
mod pulse;
mod sql;
mod steps;
mod tally;
mod trace;
mod unit;
mod unit_scope;

use std::time::Duration;

// Every item has one public path: the root. The modules are private; their items are re-exported here.
pub use breakdown::{BREAKDOWN, UNIT_DEPTH};
pub use clock::{mono_ms, set_timing, timing};
pub use gauge::{gauge, read_all as read_gauges};
pub use holder::{set_write_lock_holder, write_lock_holders};
pub use live::{Live, LiveCounts, LiveSnapshot, live};
pub use pulse::{
    Depth, Pulse, Statement, current, idle, idle_for, in_statement, note, parked, parked_for, paused, set_exit_hook,
    set_thread_label, snapshot, sql_tick, tick,
};
pub use sql::{MAX_KEY as SQL_MAX_KEY, sql_reprepared, sql_stat};
pub use steps::{OpenStep, STEP_DEPTH, StepKind};
pub use tally::{
    Balance, Batched, BatchedTimer, Class, FLUSH_EVERY, Scope, TallyData, TallyHandle, Timer, Totals, balance,
    handle as tally_handle, scope_of, tally_here, tally_timer,
};
pub use trace::{
    RING_RECORDS, TRACE_RECORD_BYTES, TraceChunk, TraceOp, TraceRecord, TraceRecords, decode_trace, drain_traces,
    set_trace_enabled, trace, trace_enabled, trace_names, trace_unit, trace_waits, wait_traces,
};
pub use unit::{Unit, current_unit};
pub use unit_scope::{UnitScope, link_units, unit_here, unit_paused};

/// Declares a span with the standard counters (`items`, `bytes`, `failed`, `paused_ms`, `total`) as Empty fields, which
/// [`Counts`] sets, then the caller's fields. The level may be a runtime value, as `tracing`'s macros accept. A field whose
/// value is known only later is declared `Empty` and set with [`set_field`].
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

/// Declares a resident span: the span of a thread that lives as long as the service it runs (a `pg_jobs::Service`'s
/// body, such as the thumbnail cache's writer or a lane's rounds) and waits for work between its jobs. It is a root
/// (`parent: None`), so it never keeps open the span its thread was started in (a step of the app's open, a round), and it
/// is the scope of its own tallies (`tally_scope`). `resident = true` tells the watchdog that its threads all waiting is
/// the span at rest, not a stall: it is not given the `stalled (all idle)` verdict, while the spans of its work below it
/// still are. The standard counters are declared as with [`pg_span!`], and other fields follow the name.
///
/// ```ignore
/// let span = pg_span::resident!("service.mounts");
/// ```
#[macro_export]
macro_rules! resident {
    ($name:expr $(, $($rest:tt)*)?) => {
        ::tracing::span!(
            parent: None,
            ::tracing::Level::INFO,
            $name,
            items = ::tracing::field::Empty,
            bytes = ::tracing::field::Empty,
            failed = ::tracing::field::Empty,
            paused_ms = ::tracing::field::Empty,
            total = ::tracing::field::Empty,
            resident = true,
            tally_scope = true,
            $($($rest)*)?
        )
    };
}

/// Sets the field `name` of `span`, which the span declared (`name = tracing::field::Empty`). The last value set is the one
/// its end record has. A disabled span ignores it.
///
/// `tracing` ignores a field the span did not declare, so its value would be lost in silence: that is a mistake in the
/// program, and a debug build stops on it.
#[track_caller]
pub fn set_field(span: &tracing::Span, name: &'static str, value: impl tracing::field::Value) {
    /// Ends the borrow the span gives back for a chain of calls.
    fn done(_: &tracing::Span) {}
    // A span the filter turned off has no metadata, and declares nothing.
    debug_assert!(
        span.metadata().is_none_or(|meta| meta.fields().field(name).is_some()),
        "the span does not declare the field `{name}`"
    );
    done(span.record(name, value));
}

/// The standard counters of a span, set while it is open: the last value set of each is the one its end record has. A
/// disabled span ignores them. The span declares them ([`pg_span!`], [`resident!`]). A value known when the span is created
/// is better given there.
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
        set_field(self, "items", n);
    }

    fn bytes(&self, n: u64) {
        set_field(self, "bytes", n);
    }

    fn failed(&self, n: u64) {
        set_field(self, "failed", n);
    }

    fn paused(&self, d: Duration) {
        set_field(self, "paused_ms", d.as_secs_f64() * 1000.0);
    }

    fn total(&self, n: u64) {
        set_field(self, "total", n);
    }
}

/// Holds `span` entered on the calling thread until the thread ends. For a thread spawned inside a span (the pipeline's
/// workers, `pg-dedup`'s joins): its records and movement belong to that span, and without this the span would look
/// stalled as soon as the spawner leaves it.
pub fn adopt(span: &tracing::Span) {
    let entered = span.clone().entered();
    // A thread already tearing down cannot hold anything: the span is then simply not entered there (the guard drops
    // with the closure, which exits the span at once).
    ADOPTED.try_with(|held| held.borrow_mut().push(entered)).unwrap_or_default();
}

/// Releases what [`adopt`] held on the calling thread. A spawner that joins its thread waits for the thread's work, not for
/// its thread-local destructors, which run after the join: without this, the span stays open until then, and its end is
/// recorded after the spawner has moved on. A thread that adopts a span calls this when its work is done.
pub fn release_adopted() {
    let held = ADOPTED.try_with(|held| std::mem::take(&mut *held.borrow_mut())).unwrap_or_default();
    drop(held);
}

thread_local! {
    /// The spans [`adopt`] holds entered on this thread, until [`release_adopted`] or the thread's end.
    static ADOPTED: std::cell::RefCell<Vec<tracing::span::EnteredSpan>> = const { std::cell::RefCell::new(Vec::new()) };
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

    /// A span with no metadata (one the filter turned off) takes any field and stops nothing.
    #[test]
    fn a_disabled_span_ignores_its_fields_and_counters() {
        let off = tracing::Span::none();
        set_field(&off, "anything", 1u64);
        off.items(1);
        off.paused(Duration::from_millis(1));
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "does not declare the field `late`")]
    fn a_field_the_span_does_not_declare_stops_a_debug_build() {
        tracing::subscriber::with_default(tracing_subscriber::registry(), || {
            let span = tracing::info_span!("test.fields.undeclared");
            set_field(&span, "late", 1u64);
        });
    }
}

/// Tests across the modules, under a subscriber that gives `tally_scope` spans a [`Scope`] as the real one does, and
/// that keeps the events it sees.
#[cfg(test)]
mod integration {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id};
    use tracing_subscriber::Layer;
    use tracing_subscriber::layer::{Context, SubscriberExt};
    use tracing_subscriber::registry::LookupSpan;

    use super::*;

    /// One event the test layer saw: its target, its message and its fields as text.
    #[derive(Debug, Clone, Default)]
    struct Seen {
        target: String,
        message: String,
        fields: Vec<(String, String)>,
    }

    impl Seen {
        fn field(&self, name: &str) -> Option<&str> {
            self.fields.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
        }
    }

    impl Visit for Seen {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                self.message = format!("{value:?}");
            } else {
                self.fields.push((field.name().to_string(), format!("{value:?}")));
            }
        }

        fn record_str(&mut self, field: &Field, value: &str) {
            self.fields.push((field.name().to_string(), value.to_string()));
        }
    }

    /// The test layer: a scope for each `tally_scope` span, and a copy of each event.
    struct TestLayer {
        events: Arc<Mutex<Vec<Seen>>>,
    }

    impl<S: tracing::Subscriber + for<'a> LookupSpan<'a>> Layer<S> for TestLayer {
        fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
            if attrs.metadata().fields().field("tally_scope").is_some()
                && let Some(span) = ctx.span(id)
            {
                span.extensions_mut().insert(Arc::new(Scope::default()));
            }
        }

        fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
            let mut seen = Seen { target: event.metadata().target().to_string(), ..Seen::default() };
            event.record(&mut seen);
            self.events.lock().unwrap().push(seen);
        }
    }

    /// Runs `f` under the test layer and returns the events it saw.
    fn with_layer(f: impl FnOnce()) -> Vec<Seen> {
        let events = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(TestLayer { events: Arc::clone(&events) });
        tracing::subscriber::with_default(subscriber, f);
        std::mem::take(&mut *events.lock().unwrap())
    }

    /// The totals of `name` in `span`'s scope.
    fn totals_of(span: &tracing::Span, name: &'static str) -> Option<Totals> {
        span.with_subscriber(|(id, dispatch)| {
            let registry = dispatch.downcast_ref::<tracing_subscriber::Registry>()?;
            let span_ref = registry.span(id)?;
            let scope = span_ref.extensions().get::<Arc<Scope>>().cloned()?;
            scope.all().into_iter().find(|t| t.class().name == name).map(|t| t.snapshot())
        })
        .flatten()
    }

    #[test]
    fn a_slow_unit_reports_its_steps_and_a_fast_one_runs_no_label() {
        const UNIT: Class = Class::step("test.unit.folder").outlier_ms(20);
        const LIST: Class = Class::step("test.unit.list");
        const CLAIM: Class = Class::nested("test.unit.claim");
        let labels = std::sync::atomic::AtomicU32::new(0);
        let label = || {
            assert_eq!(labels.fetch_add(1, std::sync::atomic::Ordering::Relaxed), 0, "the label runs once");
            "folder a".to_string()
        };
        let events = with_layer(|| {
            let pass = tracing::info_span!("test.unit.pass", tally_scope = true);
            let _entered = pass.enter();
            {
                let _fast = unit_here(UNIT, Unit::Folder(1), &label);
            }
            {
                let mut slow = unit_here(UNIT, Unit::Folder(2), &label);
                // The list is the longest step by far, so a loaded machine's late wakes can't reorder the two.
                {
                    let _list = tally_timer(LIST);
                    std::thread::sleep(Duration::from_millis(60));
                }
                for _ in 0..2 {
                    let _claim = tally_timer(CLAIM);
                    std::thread::sleep(Duration::from_millis(1));
                }
                slow.add_items(3);
            }
            assert_eq!(totals_of(&pass, "test.unit.folder").map(|t| (t.count, t.items)), Some((2, 3)));
            assert_eq!(totals_of(&pass, "test.unit.claim").map(|t| t.count), Some(2));
        });
        assert_eq!(labels.load(std::sync::atomic::Ordering::Relaxed), 1, "the label runs only for the outlier");
        let slow: Vec<&Seen> = events.iter().filter(|e| e.target == "pg_span::unit").collect();
        assert_eq!(slow.len(), 1, "{events:?}");
        let event = slow[0];
        assert_eq!(event.message, "test.unit.folder.slow");
        assert_eq!(event.field("unit_kind"), Some("folder"));
        assert_eq!(event.field("unit"), Some("2"));
        assert_eq!(event.field("unit2"), Some("0"));
        assert_eq!(event.field("label"), Some("folder a"));
        let steps = event.field("steps").unwrap();
        assert!(steps.starts_with("test.unit.list="), "the longest step first: {steps}");
        assert!(steps.contains("test.unit.claim="), "{steps}");
        let ms: f64 = event.field("ms").unwrap().parse().unwrap();
        assert!(ms >= 20.0);
        assert_eq!(event.field("cpu_ms"), Some("NaN"), "a class that does not read CPU has no CPU time");
    }

    /// A user's pause inside a unit is not the unit's time (F21): a unit whose time is mostly a pause is not reported
    /// slow, its tally leaves the pause out, and an outer unit leaves it out too; a slow unit names its pauses apart.
    #[test]
    fn a_pause_inside_a_unit_is_kept_out_of_its_time() {
        const UNIT: Class = Class::nested("test.pause.folder").outlier_ms(40);
        const OUTER: Class = Class::nested("test.pause.outer").outlier_ms(1_000);
        let pause = Duration::from_millis(80);
        let events = with_layer(|| {
            let pass = tracing::info_span!("test.pause.pass", tally_scope = true);
            let _entered = pass.enter();
            {
                let _outer = unit_here(OUTER, Unit::Batch(1), &String::new);
                let _paused = unit_here(UNIT, Unit::Folder(1), &String::new);
                let began = std::time::Instant::now();
                std::thread::sleep(pause);
                unit_paused(began.elapsed());
            }
            {
                let _slow = unit_here(UNIT, Unit::Folder(2), &String::new);
                std::thread::sleep(pause);
                unit_paused(Duration::from_millis(20));
            }
            let paused = totals_of(&pass, "test.pause.folder").unwrap();
            assert_eq!(paused.count, 2);
            // The slow unit is the longest (60 ms of work at least), so the other is the total less the longest.
            assert!(paused.total_ms - paused.max_ms < 40.0, "the paused unit's time leaves its pause out: {paused:?}");
            let outer = totals_of(&pass, "test.pause.outer").unwrap();
            assert!(outer.total_ms < 40.0, "the outer unit leaves the inner one's pause out too: {outer:?}");
        });
        let slow: Vec<&Seen> = events.iter().filter(|e| e.target == "pg_span::unit").collect();
        assert_eq!(slow.len(), 1, "only the unit that worked 60 ms is slow: {events:?}");
        assert_eq!(slow[0].field("unit"), Some("2"));
        let paused_ms: f64 = slow[0].field("paused_ms").unwrap().parse().unwrap();
        assert!((paused_ms - 20.0).abs() < 1e-6, "its pause is given apart: {paused_ms}");
        let ms: f64 = slow[0].field("ms").unwrap().parse().unwrap();
        assert!(ms >= 40.0, "its time is its work: {ms}");
    }

    #[test]
    fn tally_here_follows_the_current_span_to_its_scope() {
        const STEP: Class = Class::nested("test.here.step");
        let events = with_layer(|| {
            let a = tracing::info_span!("test.here.a", tally_scope = true);
            let b = tracing::info_span!("test.here.b", tally_scope = true);
            {
                let _a = a.enter();
                let inner = tracing::info_span!("test.here.inner");
                let _inner = inner.enter();
                tally_here(STEP, Some(Duration::from_millis(1)), 1);
                tally_here(STEP, None, 1);
            }
            {
                let _b = b.enter();
                tally_here(STEP, None, 5);
            }
            {
                let _a = a.enter();
                tally_here(STEP, None, 1);
            }
            assert_eq!(totals_of(&a, "test.here.step").map(|t| (t.count, t.items)), Some((3, 3)));
            assert_eq!(totals_of(&b, "test.here.step").map(|t| (t.count, t.items)), Some((1, 5)));
        });
        assert!(events.is_empty(), "a tally writes no record: {events:?}");
    }

    #[test]
    fn a_closed_scope_is_not_used_again() {
        const STEP: Class = Class::nested("test.closed.step");
        let events = with_layer(|| {
            {
                let first = tracing::info_span!("test.closed.first", tally_scope = true);
                let _first = first.enter();
                tally_here(STEP, None, 1);
            }
            let second = tracing::info_span!("test.closed.second", tally_scope = true);
            let _second = second.enter();
            tally_here(STEP, None, 2);
            assert_eq!(totals_of(&second, "test.closed.step").map(|t| t.items), Some(2));
        });
        assert!(events.is_empty(), "a tally writes no record: {events:?}");
    }

    #[test]
    fn a_balance_and_sql_statements_land_on_the_scope() {
        let events = with_layer(|| {
            let pass = tracing::info_span!("test.flow.pass", tally_scope = true);
            balance(&pass, "test.flow.entries", &["test.flow.kept", "test.flow.ignored"]);
            let _entered = pass.enter();
            tally_here(Class::flow("test.flow.entries"), None, 10);
            sql_stat("SELECT x FROM t WHERE id = ?", Duration::from_micros(30), 1);
            sql_stat("SELECT x FROM t WHERE id = ?", Duration::from_micros(20), 0);
            sql_reprepared("SELECT x FROM t WHERE id = ?", 3);
            sql_reprepared("SELECT x FROM t WHERE id = ?", 0);
            let scope = pass
                .with_subscriber(|(id, dispatch)| {
                    let registry = dispatch.downcast_ref::<tracing_subscriber::Registry>()?;
                    let span_ref = registry.span(id)?;
                    span_ref.extensions().get::<Arc<Scope>>().cloned()
                })
                .flatten()
                .unwrap();
            let declared = Balance { whole: "test.flow.entries", parts: &["test.flow.kept", "test.flow.ignored"] };
            assert_eq!(scope.balances(), vec![declared]);
            let named = |name: &str| scope.all().into_iter().find(|t| t.class().name == name);
            let sql = named("sql:SELECT x FROM t WHERE id = ?").unwrap();
            assert_eq!(sql.class().kind, StepKind::Nested);
            let totals = sql.snapshot();
            assert_eq!((totals.count, totals.items), (2, 1));
            assert!((totals.total_ms - 0.05).abs() < 1e-6);
            let recompiled = named("sql.reprepare:SELECT x FROM t WHERE id = ?").unwrap();
            assert_eq!(recompiled.class().kind, StepKind::Flow);
            let recompiled = recompiled.snapshot();
            assert_eq!((recompiled.count, recompiled.items), (1, 3), "a count of 0 adds nothing");
            let flow = named("test.flow.entries").unwrap().snapshot();
            assert_eq!((flow.count, flow.items), (1, 10));
            assert!(flow.total_ms.abs() < 1e-12, "a flow is never timed");
        });
        assert!(events.is_empty(), "a tally writes no record: {events:?}");
    }

    #[test]
    fn a_unit_writes_its_trace_records() {
        let stream = trace::tests::Stream::on();
        let serial = std::thread::spawn(|| {
            {
                let _unit = unit_here(Class::step("test.trace.unit"), Unit::File(77), &String::new);
                let _step = tally_timer(Class::step("test.trace.child"));
                trace("test.trace.event", 5);
            }
            link_units(Unit::Identity { volume: 1, file_ref: 2 }, Unit::File(77));
            current().map(|p| p.serial())
        })
        .join()
        .unwrap();
        // The drain runs on a thread of its own: the draining thread's own trace calls are no-ops from then on.
        let drained: Vec<TraceRecord> = std::thread::spawn(move || {
            let mut records = Vec::new();
            drain_traces(&mut |chunk| {
                if Some(chunk.thread) == serial {
                    records.extend(chunk.decode());
                }
            });
            records
        })
        .join()
        .unwrap();
        drop(stream);
        let names = trace_names();
        let name_of = |code: u32| names.iter().find(|(c, _)| *c == code).map(|(_, n)| *n);
        let ops: Vec<(TraceOp, Option<&str>, Option<Unit>)> =
            drained.iter().map(|r| (r.op, name_of(r.name), r.unit)).collect();
        let file = Some(Unit::File(77));
        assert_eq!(
            ops,
            vec![
                (TraceOp::UnitBegin, Some("test.trace.unit"), file),
                (TraceOp::Event, Some("test.trace.event"), file),
                (TraceOp::Step, Some("test.trace.child"), file),
                (TraceOp::UnitEnd, Some("test.trace.unit"), file),
                (TraceOp::LinkFrom, None, Some(Unit::Identity { volume: 1, file_ref: 2 })),
                (TraceOp::LinkTo, None, file),
            ]
        );
        assert!(drained.windows(2).all(|w| w[0].mono_us <= w[1].mono_us), "times only move forward");
    }
}
