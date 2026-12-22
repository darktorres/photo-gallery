//! Capturing `tracing` output in tests.
//!
//! One subscriber serves the whole test binary: a registry with a capture layer, installed as the global default on first
//! use. [`capture`] runs a closure while the layer collects every event and every span close the process emits, then
//! returns them. Captures are serialised, so one collects at a time. Events from other threads go to the active capture
//! too (a test cannot tell its threads' records apart by scope), so a test filters its own by target and by a field only
//! it uses.
//!
//! The same subscriber carries pg-log's real file layer (`pg_log::pipeline::capture_layer`), so the spans get what the
//! app's subscriber gives them (the tally scope of a `tally_scope = true` span, the live counters, the step and unit
//! bookkeeping), and [`capture_records`] returns the records the run file would hold, as JSON: `begin` and `end` records
//! with their own and rolled tallies, flows, `active_ms`, `self_ms` and `cpu_ms`, events with their `unit`, the `unit`
//! records of slow units. [`assert_coverage`] checks a span's exclusive steps against its active time.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard, Once, PoisonError};

use serde_json::Value;

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Record};
use tracing::subscriber::Interest;
use tracing::{Event, Id, Level, Metadata, Subscriber};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};
use tracing_subscriber::registry::{LookupSpan, Registry};

/// What a captured record is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An event.
    Event,
    /// A span that closed.
    Close,
}

/// One record the capture collected: an event, or a span that closed, with its fields as text.
#[derive(Debug, Clone)]
pub struct Captured {
    /// Whether it is an event or a span close.
    pub kind: Kind,
    /// Its level.
    pub level: Level,
    /// Its target (the module path of the emitting code, or a target the call gave).
    pub target: String,
    /// The span's name for a close; empty for an event.
    pub name: String,
    /// Its fields (an event's `message` is one of them), as text.
    pub fields: BTreeMap<String, String>,
}

impl Captured {
    /// The value of the field `key`, if the record has it.
    pub fn field(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(String::as_str)
    }
}

/// The records of the active capture, if one is running.
static SINK: Mutex<Option<Vec<Captured>>> = Mutex::new(None);
/// The file layer's records of the active records capture, if one is running.
static RECORDS: Mutex<Option<Vec<Value>>> = Mutex::new(None);
/// Serialises captures: one collects at a time.
static CAPTURING: Mutex<()> = Mutex::new(());
/// Installs the global subscriber once per test binary.
static INSTALLED: Once = Once::new();

/// The fields a span was created and recorded with, kept in its extensions until it closes.
struct SpanFields {
    name: &'static str,
    fields: BTreeMap<String, String>,
}

/// The layer that collects: it stores each span's fields and pushes events and closes into the active capture.
struct CaptureLayer;

impl<S> Layer<S> for CaptureLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn register_callsite(&self, _metadata: &'static Metadata<'static>) -> Interest {
        Interest::always()
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::TRACE)
    }

    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let mut visit = Collect::default();
        attrs.record(&mut visit);
        if let Some(span) = ctx.span(id) {
            // The file layer, after this one, gives a `tally_scope` span its scope, as the app's subscriber does.
            span.extensions_mut().insert(SpanFields { name: attrs.metadata().name(), fields: visit.fields });
        }
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, ctx: Context<'_, S>) {
        let mut visit = Collect::default();
        values.record(&mut visit);
        if let Some(span) = ctx.span(id) {
            let mut extensions = span.extensions_mut();
            if let Some(stored) = extensions.get_mut::<SpanFields>() {
                stored.fields.extend(visit.fields);
            }
        }
    }

    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let mut visit = Collect::default();
        event.record(&mut visit);
        let meta = event.metadata();
        push(Captured {
            kind: Kind::Event,
            level: *meta.level(),
            target: meta.target().to_string(),
            name: String::new(),
            fields: visit.fields,
        });
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(&id) else { return };
        let extensions = span.extensions();
        let Some(stored) = extensions.get::<SpanFields>() else { return };
        let meta = span.metadata();
        push(Captured {
            kind: Kind::Close,
            level: *meta.level(),
            target: meta.target().to_string(),
            name: stored.name.to_string(),
            fields: stored.fields.clone(),
        });
    }
}

/// The field collector: every field as text, the way a test reads it.
#[derive(Default)]
struct Collect {
    fields: BTreeMap<String, String>,
}

impl Collect {
    /// Keeps a field's value as text. A field recorded again keeps its last value.
    fn put(&mut self, field: &Field, value: String) {
        *self.fields.entry(field.name().to_string()).or_default() = value;
    }
}

impl Visit for Collect {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.put(field, format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.put(field, value.to_string());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.put(field, value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.put(field, value.to_string());
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.put(field, value.to_string());
    }
}

fn push(record: Captured) {
    if let Some(sink) = lock(&SINK).as_mut() {
        sink.push(record);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Installs the capture subscriber for this test binary, once: the capture layer, then pg-log's file layer with its records
/// routed to [`route`]. A binary that already set a global subscriber keeps its own, and its captures are empty.
fn install() {
    INSTALLED.call_once(|| {
        let subscriber = Registry::default().with(CaptureLayer).with(pg_log::pipeline::capture_layer(route));
        // A binary that set its own global subscriber first keeps it: the error is said once, and its captures stay empty.
        if let Err(error) = tracing::subscriber::set_global_default(subscriber) {
            pg_platform::testing::say(&format!("the capture subscriber is not installed: {error}"));
        }
    });
}

/// The file layer's route: a record goes to the active records capture as its JSON, and is dropped when none runs.
fn route(record: pg_log::pipeline::Record) {
    let mut records = lock(&RECORDS);
    if let Some(sink) = records.as_mut()
        && let Ok(value) = serde_json::from_slice::<Value>(&record.into_line())
    {
        sink.push(value);
    }
}

/// Runs `f` while collecting what the process emits, then returns its result and the records collected (in the order
/// they were emitted). One capture runs at a time; a panic in `f` ends the capture and leaves the next one clean.
pub fn capture<T>(f: impl FnOnce() -> T) -> (T, Vec<Captured>) {
    install();
    let _one = lock(&CAPTURING);
    *lock(&SINK) = Some(Vec::new());
    let out = f();
    let records = lock(&SINK).take().unwrap_or_default();
    (out, records)
}

/// Runs `f` under the real file layer (tallies, units and flows included) and returns its result and the records the
/// layer made meanwhile, as the run file would hold them (one JSON object per record, in order). `active_ms` and `self_ms`
/// leave out the threads' waits exactly, as in the app (each pulse measures its own). Captures are serialised with
/// [`capture`]'s; records of other threads of the process go
/// to the active capture too, so a test picks its own by span name or target. A span still open when `f` returns has
/// its `begin` but no `end` here.
pub fn capture_records<R>(f: impl FnOnce() -> R) -> (R, Vec<Value>) {
    install();
    let _one = lock(&CAPTURING);
    *lock(&RECORDS) = Some(Vec::new());
    let out = f();
    let records = lock(&RECORDS).take().unwrap_or_default();
    (out, records)
}

/// The coverage of each closed span named `span` in `records`: the share of its active thread time (`active_ms`: not
/// idle, paused or parked) that its exclusive steps cover (its own and rolled-up tallies of kind `step`, by
/// `total_ms`), with the tallies that make it up. A span with no active time is left out.
pub fn coverage(records: &[Value], span: &str) -> Vec<(f64, Vec<(String, f64)>)> {
    records
        .iter()
        .filter(|r| r.get("kind").and_then(Value::as_str) == Some("end"))
        .filter(|r| r.get("msg").and_then(Value::as_str) == Some(span))
        .filter_map(|r| {
            let active = r.get("active_ms").and_then(Value::as_f64).filter(|ms| *ms > 0.0)?;
            let mut steps = Vec::new();
            for section in ["own", "rolled"] {
                let Some(map) = r.get(section).and_then(Value::as_object) else { continue };
                for (name, tally) in map {
                    if tally.get("kind").and_then(Value::as_str) == Some("step") {
                        steps.push((name.clone(), tally.get("total_ms").and_then(Value::as_f64).unwrap_or(0.0)));
                    }
                }
            }
            let covered: f64 = steps.iter().map(|(_, ms)| ms).sum();
            Some((covered / active, steps))
        })
        .collect()
}

/// The records of the span trees begun on the calling thread: each span opened on it (its `begin` record's `thread`), and
/// every span under one, however deep and on whichever thread (a worker's span names its parent's number). A capture
/// holds what every thread of the process emitted meanwhile, other tests' included; these are the calling test's own,
/// since the test harness names each test's thread after the test. A parent begins before its children, so one pass in
/// record order finds them.
pub fn own_records(records: &[Value]) -> Vec<Value> {
    let me = std::thread::current().name().map(str::to_string);
    let mut mine = BTreeSet::new();
    for record in records.iter().filter(|r| r.get("kind").and_then(Value::as_str) == Some("begin")) {
        let Some(sid) = record.get("sid").and_then(Value::as_u64) else { continue };
        let on_me = me.is_some() && record.get("thread").and_then(Value::as_str) == me.as_deref();
        let under_mine = record.get("parent_sid").and_then(Value::as_u64).is_some_and(|parent| mine.contains(&parent));
        if on_me || under_mine {
            assert!(mine.insert(sid), "span {sid} began twice in one capture");
        }
    }
    records
        .iter()
        .filter(|r| r.get("sid").and_then(Value::as_u64).is_some_and(|sid| mine.contains(&sid)))
        .cloned()
        .collect()
}

/// Asserts that every closed span named `span` among the calling test's own records ([`own_records`]: other tests running
/// meanwhile make spans of the same name) has at least `min` (0 to 1) of its active thread time covered by its exclusive
/// steps (see [`coverage`]), and that there is at least one. On failure the message names the span, its covered and
/// uncovered shares and the steps that make up the covered part.
#[track_caller]
pub fn assert_coverage(records: &[Value], span: &str, min: f64) {
    let found = coverage(&own_records(records), span);
    assert!(!found.is_empty(), "no closed `{span}` span with active time in the {} records captured", records.len());
    for (share, steps) in found {
        assert!(
            share + 1e-9 >= min,
            "`{span}`: the exclusive steps cover {:.1}% of its active time, under {:.1}%; {:.1}% is uncovered (steps: {})",
            share * 100.0,
            min * 100.0,
            (1.0 - share).max(0.0) * 100.0,
            describe_steps(&steps)
        );
    }
}

/// The steps of a coverage, as `name ms`, or `none`: the message of [`assert_coverage`].
fn describe_steps(steps: &[(String, f64)]) -> String {
    if steps.is_empty() {
        return "none".to_string();
    }
    steps.iter().map(|(name, ms)| format!("{name} {ms:.1} ms")).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    use pg_span::Counts;

    #[test]
    fn an_event_and_a_span_close_are_collected_with_their_fields() {
        let (_, records) = capture(|| {
            let span = pg_span::pg_span!(tracing::Level::INFO, "capture.test.span", pass = "capture-test");
            span.items(3);
            tracing::info!(target: "pg_span_capture_test", unique = "a7f1", "hello");
            drop(span);
        });
        let event = records.iter().find(|r| r.kind == Kind::Event && r.field("unique") == Some("a7f1"));
        assert!(event.is_some());
        // A field given at the span's creation is kept on its close; a counter (`Counts::items`) is an event of its own,
        // which the file layer reads into the span's end record (see `capture_records`).
        let close = records.iter().find(|r| r.kind == Kind::Close && r.name == "capture.test.span");
        assert_eq!(close.and_then(|c| c.field("pass")), Some("capture-test"));
        let count = records.iter().find(|r| r.kind == Kind::Event && r.target == pg_span::COUNT_TARGET);
        assert_eq!(count.and_then(|c| c.field("items")), Some("3"));
    }

    #[test]
    fn a_tally_on_a_scope_span_reaches_the_scope() {
        let (totals, records) = capture(|| {
            let span = pg_span::pg_span!(tracing::Level::INFO, "capture.test.scope", tally_scope = true);
            let class = pg_span::Class::step("capture.test.tally");
            let handle = pg_span::tally_handle(&span, class);
            handle.add(Some(std::time::Duration::from_millis(2)), 5);
            handle.totals()
        });
        assert_eq!(totals.map(|t| t.items), Some(5));
        assert!(
            records.iter().any(|r| r.kind == Kind::Close && r.name == "capture.test.scope"),
            "the scope span closed"
        );
    }

    /// The records capture gives the file layer's records: a span's end with its own step tally, and the coverage check
    /// passes for a span whose time is one step and fails, naming the share, for one with an uncovered sleep.
    #[test]
    fn the_records_capture_gives_the_end_records_and_checks_the_coverage() {
        const STEP: pg_span::Class = pg_span::Class::step("capture.test.covered");
        let (_, records) = capture_records(|| {
            let span = pg_span::pg_span!(tracing::Level::INFO, "capture.test.records", tally_scope = true);
            let _entered = span.enter();
            {
                let _timer = pg_span::tally_timer(STEP);
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
        });
        let end = records
            .iter()
            .find(|r| r["kind"] == "end" && r["msg"] == "capture.test.records")
            .expect("the span's end record");
        assert_eq!(end["own"]["capture.test.covered"]["kind"], "step", "{end}");
        assert_coverage(&records, "capture.test.records", 0.8);

        let (_, records) = capture_records(|| {
            let span = pg_span::pg_span!(tracing::Level::INFO, "capture.test.uncovered", tally_scope = true);
            let _entered = span.enter();
            std::thread::sleep(std::time::Duration::from_millis(40));
        });
        let failed = std::panic::catch_unwind(|| assert_coverage(&records, "capture.test.uncovered", 0.5));
        let message = failed.err().and_then(|e| e.downcast_ref::<String>().cloned()).unwrap_or_default();
        assert!(message.contains("uncovered") && message.contains("steps: none"), "{message}");
    }
}
