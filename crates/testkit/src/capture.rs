//! Capturing `tracing` output in tests.
//!
//! One subscriber serves the whole test binary: a registry with a capture layer, installed as the global default on first
//! use. [`capture`] runs a closure while the layer collects every event and every span close the process emits, then
//! returns them. Captures are serialised, so one collects at a time. Events from other threads go to the active capture
//! too (a test cannot tell its threads' records apart by scope), so a test filters its own by target and by a field only
//! it uses.
//!
//! The layer also gives each span declared with `tally_scope = true` the `pg_span` tally scope a tally needs, so the span
//! tallies work under it as they do under the app's subscriber.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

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
/// Serialises captures: one collects at a time.
static CAPTURING: Mutex<()> = Mutex::new(());
/// Installs the global subscriber once per test binary.
static INSTALLED: OnceLock<()> = OnceLock::new();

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
            // The layer gives a `tally_scope` span its scope, as the app's subscriber does.
            if visit.fields.contains_key("tally_scope") {
                span.extensions_mut().insert(Arc::new(pg_span::Scope::default()));
            }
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

impl Visit for Collect {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.fields.insert(field.name().to_string(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.fields.insert(field.name().to_string(), value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.fields.insert(field.name().to_string(), value.to_string());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.fields.insert(field.name().to_string(), value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.fields.insert(field.name().to_string(), value.to_string());
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.fields.insert(field.name().to_string(), value.to_string());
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

/// Installs the capture subscriber for this test binary, once. A binary that already set a global subscriber keeps
/// its own, and its captures are empty.
fn install() {
    INSTALLED.get_or_init(|| {
        let _ = tracing::subscriber::set_global_default(Registry::default().with(CaptureLayer));
    });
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
        let close = records.iter().find(|r| r.kind == Kind::Close && r.name == "capture.test.span");
        assert_eq!(close.and_then(|c| c.field("items")), Some("3"));
    }

    #[test]
    fn a_tally_on_a_scope_span_reaches_the_scope() {
        let (_, _) = capture(|| {
            let span = pg_span::pg_span!(tracing::Level::INFO, "capture.test.scope", tally_scope = true);
            let class = pg_span::Class { name: "capture.test.tally", timed: true, rollup: false };
            let handle = pg_span::tally_handle(&span, class);
            handle.add(Some(std::time::Duration::from_millis(2)), 5);
            let totals = handle.totals();
            assert_eq!(totals.map(|t| t.items), Some(5));
        });
    }
}
