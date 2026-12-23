//! The file layer: the subscriber side of spans and events. It gives each enabled span a number, writes its `begin` and `end`
//! records and its events, keeps the live-span table the watchdog reads, and credits each thread's movement to the spans
//! the thread is inside.
//!
//! Movement lives on the threads (`pg_span`'s pulses): a loop bumps a counter and emits nothing. The layer reads the
//! counters at its own points: at each watchdog tick ([`credit_all`]), on enter and exit, and when a thread ends (the
//! exit hook). A counter that moved since the last reading credits `now` to the thread's innermost enabled span and to
//! every ancestor through `parent_sid`, so a span whose children move is not stalled. The thread's frames (the spans it is
//! inside, innermost last) are kept in its pulse, where the watchdog can read them too.
//!
//! Each entry of a thread into a span is timed three ways: its wall time (`thread_ms`), its active time (the wall less the
//! time the thread spent idle, paused or parked meanwhile), and its CPU time (the thread's CPU clock at the enter and at
//! the exit, where the platform has one). The waits are measured, not sampled: each thread's pulse sums the time of its
//! waits from their marks' own starts and ends (`Pulse::waited_ms`), and an entry's waits are that clock's difference
//! between its enter and its exit. A span's `self_ms` is its
//! active time less the active time of the children entered on the same thread, so an adopted worker that waits for work
//! adds nothing to it.
//!
//! At a span's close its own tallies, the tallies rolled up from its children, and its flow counters are written apart
//! (`own`, `rolled`, `flows`), and each balance declared on it (`pg_span::balance`) is checked: a mismatch is a `warn` record
//! `flow imbalance`. An event made while its thread is on a unit of work carries the unit; an event of the target
//! `pg_span::unit` (a slow unit's report) is a `unit` record.
//!
//! Callbacks are panic-free and never emit a `tracing` event: a record is made here and handed to the install module,
//! which queues it for the writer. One mutex (`TABLE`) holds the live-span table; a callback takes it briefly and never
//! while it holds a span's extension lock or calls out. A debug assertion guards against a callback that re-enters another
//! one.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use pg_model::containers::MapExt as _;
use pg_span::Pulse;
use pg_span::{Balance, Class, LiveCounts, Scope, StepKind, TallyData, Totals};
use serde_json::{Map, Value, json};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record as SpanValues};
use tracing::{Event, Subscriber};
use tracing_log::NormalizeEvent;
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

use super::file::lock;
use super::record::{End, Kind, Level, Record, num, set, unit_text};

/// Where the layer's records are routed: the install's routing (the run file, the buffer, or the fallback), or a test
/// capture's. Set once, before the subscriber takes its first record, so the layer does not depend on the install; a
/// record made before that goes nowhere, as it does before the install.
static SUBMIT: OnceLock<fn(Record)> = OnceLock::new();

/// Sets where the layer's records are routed. Called once, by the install or by a test capture.
pub(crate) fn set_submit(route: fn(Record)) {
    if SUBMIT.set(route).is_err() {
        tracing::debug!("set_submit: a route is already set; this one is ignored");
    }
}

/// Routes a record through the install's routing (see [`set_submit`]).
fn submit(record: Record) {
    if let Some(route) = SUBMIT.get() {
        route(record);
    }
}

/// The target of the slow-unit events `pg_span` emits: the layer writes them as `unit` records.
const UNIT_TARGET: &str = "pg_span::unit";

/// The most frames a thread keeps, and the most steps a walk up the tree takes: a guard against a cycle or a runaway
/// depth. A span entered past the cap is still counted in the live table; only its frame is not kept.
const MAX_DEPTH: usize = 256;

/// An entered frame older than this is reported (once) by the watchdog: a span entered and never left.
const STALE_FRAME: Duration = Duration::from_secs(3600);

/// The next span number. Monotonic for the process; registry ids are recycled, so they are never used as a number.
static NEXT_SID: AtomicU64 = AtomicU64::new(1);

/// One thread's entry into a span: the thread, and its clocks at the enter.
#[derive(Debug, Clone, Copy)]
struct Enter {
    /// The thread's pulse serial.
    serial: u64,
    /// When the thread entered.
    at: Instant,
    /// The thread's wait clock at the enter (`Pulse::waited_ms`).
    waited_ms: f64,
    /// The thread's CPU clock at the enter, where the platform has one.
    cpu_ns: Option<u64>,
}

/// What one entry cost when it ended: its wall, active and CPU time, in milliseconds.
#[derive(Debug, Clone, Copy, Default)]
struct Charge {
    /// Wall time inside the span.
    wall_ms: f64,
    /// Wall time less the thread's waits.
    active_ms: f64,
    /// CPU time, when both ends were read.
    cpu_ms: Option<f64>,
}

impl Enter {
    /// The cost of this entry, ending now with the thread's wait clock at `waited_ms` and its CPU clock at `cpu_ns`.
    fn charge(&self, waited_ms: f64, cpu_ns: Option<u64>) -> Charge {
        let wall_ms = self.at.elapsed().as_secs_f64() * 1000.0;
        let waited_ms = (waited_ms - self.waited_ms).max(0.0);
        let cpu_ms = match (self.cpu_ns, cpu_ns) {
            (Some(before), Some(after)) => Some(ns_ms(after.saturating_sub(before))),
            _ => None,
        };
        Charge { wall_ms, active_ms: (wall_ms - waited_ms).max(0.0), cpu_ms }
    }
}

/// Milliseconds of a count of nanoseconds.
fn ns_ms(ns: u64) -> f64 {
    Duration::from_nanos(ns).as_secs_f64() * 1000.0
}

/// One enabled span's live state. Created at `on_new_span`, removed at `on_close`.
struct Live {
    /// The nearest enabled ancestor's number (a disabled span is skipped, so a child still reaches its enabled ancestors).
    parent: Option<u64>,
    /// The span's name.
    name: &'static str,
    /// The span's target.
    target: &'static str,
    /// The span's level.
    level: Level,
    /// The lane: the span's own, or the nearest ancestor's.
    lane: Option<String>,
    /// The pass the span belongs to, if it declares one.
    pass: Option<String>,
    /// The span is resident (`pg_span::resident!`): its threads waiting is its rest, not a stall.
    resident: bool,
    /// When the span was created (ms, monotonic).
    created_ms: u64,
    /// When the span was first entered (ms, monotonic), if it has been.
    first_entered_ms: Option<u64>,
    /// The last movement credited to the span or a descendant (ms, monotonic), propagated up the tree.
    last_moved_ms: u64,
    /// When the span was last left by its last thread (ms, monotonic): the creation time until it is first entered.
    idle_since_ms: u64,
    /// One entry per thread currently inside the span.
    enters: Vec<Enter>,
    /// Milliseconds the span was entered, summed over its entries (the thread time).
    busy_ms: f64,
    /// Milliseconds the span's entries were active (not idle, paused or parked), summed over them.
    active_ms: f64,
    /// CPU milliseconds of the span's entries, summed over those whose CPU was read.
    cpu_ms: Option<f64>,
    /// Active milliseconds of children entered on the same thread, nested inside this span (not its self time).
    child_same_ms: f64,
    /// Items the span has processed (its own counter, as last recorded).
    items: u64,
    /// Bytes the span has processed.
    bytes: u64,
    /// Items the span counted as failed.
    failed: u64,
    /// Milliseconds the span was paused by the user.
    paused_ms: f64,
    /// The total the span will process, where it has been declared.
    total: Option<u64>,
    /// The span's live counters (`pg_span::live`), shared with the span's extension: cheap adds the watchdog reads.
    live: Option<Arc<LiveCounts>>,
    /// The span's own tallies, when it declares `tally_scope` (shared with the span's extension).
    scope: Option<Arc<Scope>>,
    /// The rolled-up totals of the span's children (their rollup-flagged tallies, added at each child's close).
    rolled: BTreeMap<&'static str, Arc<TallyData>>,
    /// The span was exited on a thread that had not entered it (an entered context that moved between threads).
    unattributed: bool,
    /// The fields set after the span began (`pg_span::set_field`), but for the [`COUNTED`] ones: the last value of each,
    /// written into the end record.
    late: Map<String, Value>,
}

impl Live {
    /// Whether some thread is inside the span now.
    fn entered(&self) -> bool {
        !self.enters.is_empty()
    }

    /// Adds an ended entry's cost.
    fn charge(&mut self, charge: Charge) {
        self.busy_ms += charge.wall_ms;
        self.active_ms += charge.active_ms;
        if let Some(cpu) = charge.cpu_ms {
            self.cpu_ms = Some(self.cpu_ms.unwrap_or(0.0) + cpu);
        }
    }

    /// Takes the counters and markers set after the span began: each one given replaces the one kept (the last set wins).
    fn count(&mut self, counters: Counters) {
        if let Some(items) = counters.items {
            self.items = items;
        }
        if let Some(bytes) = counters.bytes {
            self.bytes = bytes;
        }
        if let Some(failed) = counters.failed {
            self.failed = failed;
        }
        if let Some(paused) = counters.paused_ms {
            self.paused_ms = paused;
        }
        self.total = counters.total.or(self.total);
        if counters.lane.is_some() {
            self.lane = counters.lane;
        }
        if counters.pass.is_some() {
            self.pass = counters.pass;
        }
    }

    /// The span's counters: for each, the larger of the recorded one (`pg_span::Counts`) and the live one
    /// (`pg_span::live`).
    fn counts(&self) -> Counted {
        let live = self.live.as_ref().map(|counts| counts.snapshot()).unwrap_or_default();
        Counted {
            items: self.items.max(live.items),
            bytes: self.bytes.max(live.bytes),
            failed: self.failed.max(live.failed),
            total: match (self.total, live.total) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            },
        }
    }
}

/// A span's counters as the records write them: the larger of the recorded and the live value of each.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Counted {
    /// Items processed.
    items: u64,
    /// Bytes processed.
    bytes: u64,
    /// Items failed.
    failed: u64,
    /// The declared total, if any.
    total: Option<u64>,
}

/// The live-span table: every enabled span that is alive, by number.
struct Table {
    /// The live spans.
    spans: BTreeMap<u64, Live>,
}

/// The table. Its lock is held only for the bookkeeping of one callback, never for a write or a call out.
static TABLE: Mutex<Table> = Mutex::new(Table { spans: BTreeMap::new() });

/// One tally of a span as the watchdog reads it: its name, its kind and its totals now.
#[derive(Debug, Clone)]
pub(crate) struct TallyRow {
    /// The tally's name.
    pub(crate) name: &'static str,
    /// `step` (exclusive), `nested` or `flow`.
    pub(crate) kind: &'static str,
    /// Its totals now.
    pub(crate) count: u64,
    /// Items so far.
    pub(crate) items: u64,
    /// Timed milliseconds so far (thread time).
    pub(crate) total_ms: f64,
}

/// The table's view of a live span, for the watchdog (its own copy, taken under the lock).
pub(crate) struct Row {
    /// The span's number.
    pub(crate) sid: u64,
    /// The parent's number (the nearest enabled ancestor).
    pub(crate) parent: Option<u64>,
    /// The span's name.
    pub(crate) name: String,
    /// The lane, if any.
    pub(crate) lane: Option<String>,
    /// The pass, if any.
    pub(crate) pass: Option<String>,
    /// The span is resident (`pg_span::resident!`).
    pub(crate) resident: bool,
    /// When the span was first entered (ms, monotonic), or its creation.
    pub(crate) first_entered_ms: u64,
    /// The last movement in the subtree (ms, monotonic).
    pub(crate) last_moved_ms: u64,
    /// Some thread is inside the span now.
    pub(crate) entered: bool,
    /// The declared total, if any.
    pub(crate) total: Option<u64>,
    /// Items processed so far (the larger of the recorded and the live counter).
    pub(crate) items: u64,
    /// Bytes processed so far.
    pub(crate) bytes: u64,
    /// Items failed so far.
    pub(crate) failed: u64,
    /// The span's own tallies (never the rolled ones: those repeat the children's), by name.
    pub(crate) tallies: Vec<TallyRow>,
    /// Exited on a thread that had not entered it.
    pub(crate) unattributed: bool,
    /// Alive, not entered for the lingering threshold.
    pub(crate) lingering: bool,
}

thread_local! {
    /// Set while a layer callback runs on this thread; a callback that finds it set is a re-entry.
    static IN_CALLBACK: Cell<bool> = const { Cell::new(false) };
}

/// The guard of one callback: marks the thread for the callback's length, and asserts that no other callback is running
/// on it. Dropping it clears the mark (also when the callback returns early).
struct Reentry;

impl Reentry {
    /// Marks the start of a callback.
    fn enter() -> Reentry {
        // A thread at teardown has no flag to set: its callbacks then run unguarded.
        IN_CALLBACK
            .try_with(|flag| {
                debug_assert!(!flag.get(), "a layer callback re-entered another one");
                flag.set(true);
            })
            .unwrap_or_default();
        Reentry
    }
}

impl Drop for Reentry {
    fn drop(&mut self) {
        IN_CALLBACK.try_with(|flag| flag.set(false)).unwrap_or_default();
    }
}

/// The marker a span's extension holds: its number, so a callback can find it from its id.
#[derive(Debug, Clone, Copy)]
struct SpanTag {
    /// The span's number.
    sid: u64,
}

/// A span's or an event's fields as JSON values, with the message taken apart.
#[derive(Default)]
struct Fields {
    /// The fields, by name.
    map: Map<String, Value>,
    /// The message (the `message` field), if there is one.
    message: Option<String>,
}

impl Fields {
    /// Stores a text field, or the message.
    fn text(&mut self, field: &Field, text: String) {
        if field.name() == "message" {
            self.message = Some(text);
        } else {
            set(&mut self.map, field.name(), Value::String(text));
        }
    }

    /// Stores a typed field.
    fn typed(&mut self, field: &Field, value: Value) {
        set(&mut self.map, field.name(), value);
    }
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.text(field, format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.text(field, value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.typed(field, json!(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.typed(field, json!(value));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.typed(field, Value::Bool(value));
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.typed(field, num(value));
    }
}

/// The counters and markers a span carries, read from its creation attributes or a later record.
#[derive(Default)]
struct Counters {
    /// `items`.
    items: Option<u64>,
    /// `bytes`.
    bytes: Option<u64>,
    /// `failed`.
    failed: Option<u64>,
    /// `paused_ms`.
    paused_ms: Option<f64>,
    /// `total`.
    total: Option<u64>,
    /// `lane`, as `lane-N` (an integer) or the text given.
    lane: Option<String>,
    /// `pass`.
    pass: Option<String>,
    /// `tally_scope`: the span owns tallies.
    tally_scope: bool,
    /// `resident`: the span of a thread that lives as long as its service (`pg_span::resident!`).
    resident: bool,
}

impl Visit for Counters {
    fn record_debug(&mut self, _field: &Field, _value: &dyn fmt::Debug) {}

    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "lane" => self.lane = Some(value.to_string()),
            "pass" => self.pass = Some(value.to_string()),
            _ => {}
        }
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        if field.name() == "lane" {
            self.lane = Some(format!("lane-{value}"));
        }
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        match field.name() {
            "items" => self.items = Some(value),
            "bytes" => self.bytes = Some(value),
            "failed" => self.failed = Some(value),
            "total" => self.total = Some(value),
            "lane" => self.lane = Some(format!("lane-{value}")),
            _ => {}
        }
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        match field.name() {
            "tally_scope" => self.tally_scope = value,
            "resident" => self.resident = value,
            _ => {}
        }
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        if field.name() == "paused_ms" {
            self.paused_ms = Some(value);
        }
    }
}

/// The fields of a span that [`Counters`] reads and [`Live::count`] keeps in places of their own. Every other field set
/// after the span began is kept in [`Live::late`].
const COUNTED: [&str; 7] = ["items", "bytes", "failed", "paused_ms", "total", "lane", "pass"];

/// A tally's totals as the layer adds them up (the fields of `pg_span::Totals`, which the layer only reads).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Agg {
    /// Occurrences.
    count: u64,
    /// Items.
    items: u64,
    /// Timed milliseconds (thread time).
    total_ms: f64,
    /// The longest occurrence.
    max_ms: f64,
    /// Thread CPU milliseconds (0 for a class that does not read the CPU).
    cpu_ms: f64,
}

impl Agg {
    /// The fields of a `pg_span` reading.
    fn of(totals: &Totals) -> Agg {
        Agg {
            count: totals.count,
            items: totals.items,
            total_ms: totals.total_ms,
            max_ms: totals.max_ms,
            cpu_ms: totals.cpu_ms,
        }
    }

    /// Adds `other`: counts and items sum, the times sum, the maximum is the larger.
    fn add(&mut self, other: Agg) {
        self.count = self.count.saturating_add(other.count);
        self.items = self.items.saturating_add(other.items);
        self.total_ms += other.total_ms;
        self.max_ms = self.max_ms.max(other.max_ms);
        self.cpu_ms += other.cpu_ms;
    }
}

/// A step kind's name in the records: `step` (exclusive), `nested` or `flow`.
pub(crate) fn kind_name(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Exclusive => "step",
        StepKind::Nested => "nested",
        StepKind::Flow => "flow",
    }
}

/// A tally of a class with its totals, as an `end` record's `own` or `rolled` entry: the totals, the kind, `timed: false`
/// for a count-only tally and `rollup: true` for a tally its ancestors also total. The defaults are left out.
fn tally_json(class: &Class, agg: Agg) -> Value {
    let mut entry = Map::new();
    entry.extend([
        ("count".to_string(), json!(agg.count)),
        ("total_ms".to_string(), num(agg.total_ms)),
        ("max_ms".to_string(), num(agg.max_ms)),
        ("items".to_string(), json!(agg.items)),
        ("kind".to_string(), json!(kind_name(class.kind))),
    ]);
    if agg.cpu_ms > 0.0 {
        set(&mut entry, "cpu_ms", num(agg.cpu_ms));
    }
    if !class.timed {
        set(&mut entry, "timed", Value::Bool(false));
    }
    if class.rollup {
        set(&mut entry, "rollup", Value::Bool(true));
    }
    Value::Object(entry)
}

/// The sections of an `end` record: the own tallies, the rolled ones, and the flows (own and rolled added up), each by
/// name, with the flows' totals kept for the balance check.
struct Sections {
    /// The span's own step tallies.
    own: Map<String, Value>,
    /// The rolled-up step tallies.
    rolled: Map<String, Value>,
    /// The flows, as the record writes them.
    flows: Map<String, Value>,
    /// The flows' totals, by name, for the balances.
    flow_totals: BTreeMap<&'static str, Agg>,
}

/// The `end` record's sections of a span's own tallies and its rolled ones.
fn sections(own: &[(Class, Agg)], rolled: &[(Class, Agg)]) -> Sections {
    let mut out = Sections { own: Map::new(), rolled: Map::new(), flows: Map::new(), flow_totals: BTreeMap::new() };
    for (into_rolled, list) in [(false, own), (true, rolled)] {
        for (class, agg) in list {
            if matches!(class.kind, StepKind::Flow) {
                out.flow_totals.entry(class.name).or_default().add(*agg);
            } else {
                let map = if into_rolled { &mut out.rolled } else { &mut out.own };
                // A name is one tally in its scope, so it is new in its section.
                set(map, class.name, tally_json(class, *agg));
            }
        }
    }
    for (name, agg) in &out.flow_totals {
        set(&mut out.flows, *name, json!({ "count": agg.count, "items": agg.items }));
    }
    out
}

/// A flow's quantity in a balance: its items (`pg_span::Balance` balances items), 0 for a flow never counted.
fn flow_amount(agg: Option<&Agg>) -> u64 {
    agg.map_or(0, |agg| agg.items)
}

/// The balances declared on a span that do not hold: for each, the whole, the parts and the difference, as the
/// `flow imbalance` record's fields.
fn imbalances(balances: &[Balance], flows: &BTreeMap<&'static str, Agg>) -> Vec<Map<String, Value>> {
    let mut out = Vec::new();
    for Balance { whole, parts } in balances {
        let whole_n = flow_amount(flows.get(whole));
        let mut part_map = Map::new();
        let mut sum: u64 = 0;
        for part in *parts {
            let n = flow_amount(flows.get(part));
            sum = sum.saturating_add(n);
            set(&mut part_map, *part, json!(n));
        }
        if sum != whole_n {
            let diff = i128::from(whole_n) - i128::from(sum);
            let mut fields = Map::new();
            fields.extend([
                ("whole".to_string(), json!(whole)),
                ("whole_n".to_string(), json!(whole_n)),
                ("parts".to_string(), Value::Object(part_map)),
                ("parts_n".to_string(), json!(sum)),
                ("difference".to_string(), json!(i64::try_from(diff).unwrap_or(i64::MAX))),
            ]);
            out.push(fields);
        }
    }
    out
}

/// A span's own tallies, as the watchdog reads them (the rolled ones are left out: they repeat the children's).
fn tally_rows(live: &Live) -> Vec<TallyRow> {
    let Some(scope) = &live.scope else { return Vec::new() };
    scope
        .all()
        .iter()
        .map(|data| {
            let class = data.class();
            let totals = data.snapshot();
            TallyRow {
                name: class.name,
                kind: kind_name(class.kind),
                count: totals.count,
                items: totals.items,
                total_ms: totals.total_ms,
            }
        })
        .collect()
}

/// The table's rows for the watchdog: every live span, with its own tallies and live counters, read under the table's lock.
pub(crate) fn view(now: u64, lingering_ms: u64) -> Vec<Row> {
    let table = lock(&TABLE);
    table
        .spans
        .iter()
        .map(|(sid, live)| {
            let counts = live.counts();
            Row {
                sid: *sid,
                parent: live.parent,
                name: live.name.to_string(),
                lane: live.lane.clone(),
                pass: live.pass.clone(),
                resident: live.resident,
                first_entered_ms: live.first_entered_ms.unwrap_or(live.created_ms),
                last_moved_ms: live.last_moved_ms,
                entered: live.entered(),
                total: counts.total,
                items: counts.items,
                bytes: counts.bytes,
                failed: counts.failed,
                tallies: tally_rows(live),
                unattributed: live.unattributed,
                lingering: !live.entered() && now.saturating_sub(live.idle_since_ms) >= lingering_ms,
            }
        })
        .collect()
}

/// The entered spans whose frame is older than an hour: `(number, name)`. The watchdog reports each once.
pub(crate) fn stale_frames() -> Vec<(u64, &'static str)> {
    let table = lock(&TABLE);
    table
        .spans
        .iter()
        .filter(|(_, live)| live.enters.iter().any(|enter| enter.at.elapsed() >= STALE_FRAME))
        .map(|(sid, live)| (*sid, live.name))
        .collect()
}

/// Credits the movement of every thread at `now`. The watchdog calls it at each tick, so a span whose threads are moving is
/// not judged stalled between two of the layer's own readings.
pub(crate) fn credit_all(now: u64) {
    let pulses = pg_span::snapshot();
    {
        let mut table = lock(&TABLE);
        for pulse in &pulses {
            credit_pulse(&mut table.spans, pulse, now);
        }
    }
    // The clones go after the table's lock is released: if one is the last reference, the pulse's exit hook takes the lock.
    drop(pulses);
}

/// Called when a thread's pulse ends: credits the movement it made since its last reading, so a worker that exits between
/// two ticks still counts for its spans, and ends its entries (charging their wall and active time; the CPU of a thread
/// that is gone can't be read here, since the hook may run on another thread).
pub(crate) fn exit_hook(pulse: &Pulse) {
    let now = pg_span::mono_ms();
    let serial = pulse.serial();
    let waited = pulse.waited_ms();
    let mut table = lock(&TABLE);
    credit_pulse(&mut table.spans, pulse, now);
    for live in table.spans.values_mut() {
        let before = live.enters.len();
        let mut ended = Vec::new();
        live.enters.retain(|enter| {
            let mine = enter.serial == serial;
            if mine {
                ended.push(*enter);
            }
            !mine
        });
        for enter in ended {
            live.charge(enter.charge(waited, None));
        }
        if before != 0 && live.enters.is_empty() {
            live.idle_since_ms = now;
        }
    }
}

/// Credits a thread's movement since its last reading to its innermost span and the ancestors. Records the reading
/// either way, so a movement is credited once.
fn credit_pulse(spans: &mut BTreeMap<u64, Live>, pulse: &Pulse, now: u64) {
    let progress = pulse.loop_progress();
    let sql = pulse.sql_ticks();
    let moved = progress != pulse.seen_progress() || sql != pulse.seen_sql();
    pulse.set_seen_progress(progress);
    pulse.set_seen_sql(sql);
    if moved && let Some(top) = pulse.with_frames(|frames| frames.last().copied()) {
        credit_chain(spans, top, now);
    }
}

/// Sets `now` as the last movement of the span `sid` and of each ancestor through `parent`.
fn credit_chain(spans: &mut BTreeMap<u64, Live>, sid: u64, now: u64) {
    let mut cursor = Some(sid);
    let mut steps = 0usize;
    while let Some(id) = cursor {
        if steps >= MAX_DEPTH {
            break;
        }
        steps += 1;
        let Some(live) = spans.get_mut(&id) else { break };
        live.last_moved_ms = live.last_moved_ms.max(now);
        cursor = live.parent;
    }
}

/// The number of the span `id`, if it is an enabled span of this layer. A disabled span has no number and no extension.
fn sid_of<S>(ctx: &Context<'_, S>, id: &Id) -> Option<u64>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    let span = ctx.span(id)?;
    let ext = span.extensions();
    ext.get::<SpanTag>().map(|tag| tag.sid)
}

/// The number of the nearest enabled span at or above `id` (its `parent_sid` for a child created under it).
fn enabled_sid<S>(ctx: &Context<'_, S>, id: &Id) -> Option<u64>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    let mut scope = ctx.span_scope(id)?;
    scope.find_map(|span| {
        let ext = span.extensions();
        ext.get::<SpanTag>().map(|tag| tag.sid)
    })
}

/// The names of the enabled spans at or above `id`, outermost first.
fn span_path<S>(ctx: &Context<'_, S>, id: &Id) -> Vec<String>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    let Some(scope) = ctx.span_scope(id) else { return Vec::new() };
    scope.from_root().map(|span| span.metadata().name().to_string()).collect()
}

/// The unit the calling thread is on, as the records write it.
fn current_unit_text() -> Option<String> {
    pg_span::current_unit().map(|unit| unit_text(&unit))
}

/// The file layer. It holds no state of its own: the table and the counters are process-wide, and the pulses are the
/// threads'. Its records go through the install module's router (or a test capture's).
pub(crate) struct FileLayer;

impl<S> Layer<S> for FileLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let _guard = Reentry::enter();
        let sid = NEXT_SID.fetch_add(1, Ordering::Relaxed);
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        let mut markers = Counters::default();
        attrs.record(&mut markers);
        let parent_id = attrs
            .parent()
            .cloned()
            .or_else(|| if attrs.is_contextual() { ctx.current_span().id().cloned() } else { None });
        let parent = parent_id.as_ref().and_then(|pid| enabled_sid(&ctx, pid));
        let meta = attrs.metadata();
        let scope = markers.tally_scope.then(|| Arc::new(Scope::default()));
        let live_counts = Arc::new(LiveCounts::default());
        if let Some(span) = ctx.span(id) {
            let mut ext = span.extensions_mut();
            ext.insert(SpanTag { sid });
            if let Some(scope) = &scope {
                // A second layer on the same registry (a test capture's) may have given the span its scope already: its
                // scope is replaced by this one, and the replaced one is dropped.
                drop(ext.replace(Arc::clone(scope)));
            }
            // The live counters `pg_span::live` finds, shared with the table for the watchdog. A second layer's are
            // replaced the same way.
            drop(ext.replace(Arc::clone(&live_counts)));
        }
        let now = pg_span::mono_ms();
        let level = Level::from_tracing(meta.level());
        let lane = {
            let mut table = lock(&TABLE);
            let inherited = parent.and_then(|p| table.spans.get(&p)).and_then(|p| p.lane.clone());
            let lane = markers.lane.clone().or(inherited);
            let live = Live {
                parent,
                name: meta.name(),
                target: meta.target(),
                level,
                lane: lane.clone(),
                pass: markers.pass.clone(),
                resident: markers.resident,
                created_ms: now,
                first_entered_ms: None,
                last_moved_ms: now,
                idle_since_ms: now,
                enters: Vec::new(),
                busy_ms: 0.0,
                active_ms: 0.0,
                cpu_ms: None,
                child_same_ms: 0.0,
                items: markers.items.unwrap_or(0),
                bytes: markers.bytes.unwrap_or(0),
                failed: markers.failed.unwrap_or(0),
                paused_ms: markers.paused_ms.unwrap_or(0.0),
                total: markers.total,
                live: Some(live_counts),
                scope,
                rolled: BTreeMap::new(),
                unattributed: false,
                late: Map::new(),
            };
            // The number comes from the process-wide counter.
            table.spans.put_new(sid, live);
            lane
        };
        let mut record = Record::new(Kind::Begin, level, meta.target(), meta.name());
        record.sid = Some(sid);
        record.parent_sid = parent;
        record.lane = lane;
        record.span = span_path(&ctx, id);
        record.fields = fields.map;
        record.unit = current_unit_text();
        submit(record);
    }

    fn on_record(&self, id: &Id, values: &SpanValues<'_>, ctx: Context<'_, S>) {
        let _guard = Reentry::enter();
        let Some(sid) = sid_of(&ctx, id) else { return };
        let mut counters = Counters::default();
        values.record(&mut counters);
        let mut fields = Fields::default();
        values.record(&mut fields);
        let mut table = lock(&TABLE);
        // A span not in the table has closed.
        let Some(live) = table.spans.get_mut(&sid) else { return };
        live.count(counters);
        for (name, value) in fields.map {
            if !COUNTED.contains(&name.as_str()) {
                set(&mut live.late, &name, value);
            }
        }
    }

    fn on_enter(&self, id: &Id, ctx: Context<'_, S>) {
        let _guard = Reentry::enter();
        let Some(sid) = sid_of(&ctx, id) else { return };
        let Some(current) = pg_span::current() else { return };
        let now = pg_span::mono_ms();
        // The CPU clock is read before the table's lock, so the lock is not held across the platform's call.
        let cpu_ns = pg_platform::process::current_thread_cpu_ns();
        let at = Instant::now();
        let enter = Enter { serial: current.serial(), at, waited_ms: current.waited_ms(), cpu_ns };
        let mut table = lock(&TABLE);
        // The movement before this enter belongs to the frame that was innermost before it.
        credit_pulse(&mut table.spans, &current, now);
        current.with_frames(|frames| {
            if frames.len() < MAX_DEPTH {
                frames.push(sid);
            }
        });
        if let Some(live) = table.spans.get_mut(&sid) {
            live.enters.push(enter);
            if live.first_entered_ms.is_none() {
                live.first_entered_ms = Some(now);
            }
        }
        credit_chain(&mut table.spans, sid, now);
    }

    fn on_exit(&self, id: &Id, ctx: Context<'_, S>) {
        let _guard = Reentry::enter();
        let Some(sid) = sid_of(&ctx, id) else { return };
        let Some(current) = pg_span::current() else { return };
        let now = pg_span::mono_ms();
        let cpu = pg_platform::process::current_thread_cpu_ns();
        let waited = current.waited_ms();
        let mut table = lock(&TABLE);
        // The movement inside this frame is credited while it is still the innermost one.
        credit_pulse(&mut table.spans, &current, now);
        let serial = current.serial();
        let top_after = current.with_frames(|frames| {
            if let Some(pos) = frames.iter().rposition(|frame| *frame == sid) {
                // Removing the frame is the effect wanted here: `drop` of the `Drain` is that removal.
                drop(frames.drain(pos..=pos));
            }
            frames.last().copied()
        });
        let mut charged = None;
        if let Some(live) = table.spans.get_mut(&sid) {
            match live.enters.iter().rposition(|enter| enter.serial == serial) {
                Some(pos) => {
                    let enter = live.enters.remove(pos);
                    let charge = enter.charge(waited, cpu);
                    live.charge(charge);
                    charged = Some(charge);
                }
                None => live.unattributed = true,
            }
            if live.enters.is_empty() {
                live.idle_since_ms = now;
            }
        }
        // A child entered on this thread is nested in the frame below it: its active time is not this frame's self time.
        if let (Some(charge), Some(below)) = (charged, top_after)
            && let Some(parent) = table.spans.get_mut(&below)
        {
            parent.child_same_ms += charge.active_ms;
        }
        credit_chain(&mut table.spans, sid, now);
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        let _guard = Reentry::enter();
        let Some(sid) = sid_of(&ctx, &id) else { return };
        let now = pg_span::mono_ms();
        let removed = lock(&TABLE).spans.remove(&sid);
        let Some(live) = removed else { return };
        let balances = live.scope.as_ref().map(|scope| scope.balances()).unwrap_or_default();
        // The own tallies are read outside the table's lock (the scope has its own lock).
        let own: Vec<(Class, Agg)> = live
            .scope
            .as_ref()
            .map(|scope| scope.all())
            .unwrap_or_default()
            .iter()
            .map(|data| (data.class(), Agg::of(&data.snapshot())))
            .collect();
        let rolled: Vec<(Class, Agg)> =
            live.rolled.values().map(|data| (data.class(), Agg::of(&data.snapshot()))).collect();
        // Each child's rollup-flagged totals go to every ancestor once: the child's own tallies only, since its rolled-in
        // totals already reached its ancestors from the grandchildren.
        let rolls: Vec<(Class, Totals)> = live
            .scope
            .as_ref()
            .map(|scope| scope.all())
            .unwrap_or_default()
            .iter()
            .filter(|data| data.class().rollup)
            .map(|data| (data.class(), data.snapshot()))
            .collect();
        if !rolls.is_empty() {
            let mut table = lock(&TABLE);
            let mut cursor = live.parent;
            let mut steps = 0usize;
            while let Some(pid) = cursor {
                if steps >= MAX_DEPTH {
                    break;
                }
                steps += 1;
                let Some(ancestor) = table.spans.get_mut(&pid) else { break };
                for (class, totals) in &rolls {
                    ancestor
                        .rolled
                        .entry(class.name)
                        .or_insert_with(|| Arc::new(TallyData::new(*class)))
                        .absorb(*totals);
                }
                cursor = ancestor.parent;
            }
        }
        let parts = sections(&own, &rolled);
        let counts = live.counts();
        let path = span_path(&ctx, &id);
        let mut record = Record::new(Kind::End, live.level, live.target, live.name);
        record.sid = Some(sid);
        record.parent_sid = live.parent;
        record.lane = live.lane.clone();
        record.span = path.clone();
        record.end = Some(End {
            dur_ms: pg_model::num::size(now.saturating_sub(live.created_ms)),
            self_ms: (live.active_ms - live.child_same_ms).max(0.0),
            thread_ms: live.busy_ms,
            active_ms: live.active_ms,
            cpu_ms: live.cpu_ms,
            items: counts.items,
            bytes: counts.bytes,
            failed: counts.failed,
            paused_ms: live.paused_ms,
            own: parts.own,
            rolled: parts.rolled,
            flows: parts.flows,
        });
        record.fields = live.late;
        if live.unattributed {
            record.set("unattributed", Value::Bool(true));
        }
        if let Some(total) = counts.total {
            record.set("total", json!(total));
        }
        submit(record);
        for fields in imbalances(&balances, &parts.flow_totals) {
            let mut warn = Record::new(Kind::Event, Level::Warn, live.target, "flow imbalance");
            warn.sid = Some(sid);
            warn.lane = live.lane.clone();
            warn.span = path.clone();
            warn.fields = fields;
            warn.set("span_name", json!(live.name));
            submit(warn);
        }
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        let _guard = Reentry::enter();
        // A bridged `log` record is written under its own target and level, not the bridge's.
        let (target, level): (String, Level) = match event.normalized_metadata() {
            Some(meta) => (meta.target().to_string(), Level::from_tracing(meta.level())),
            None => (event.metadata().target().to_string(), Level::from_tracing(event.metadata().level())),
        };
        let mut fields = Fields::default();
        event.record(&mut fields);
        let spans = ctx.event_scope(event).map(|scope| scope.collect::<Vec<_>>()).unwrap_or_default();
        let innermost = spans.first().and_then(|span| {
            let ext = span.extensions();
            ext.get::<SpanTag>().map(|tag| tag.sid)
        });
        let lane = innermost.and_then(|sid| lock(&TABLE).spans.get(&sid).and_then(|live| live.lane.clone()));
        let path: Vec<String> = spans.iter().rev().map(|span| span.metadata().name().to_string()).collect();
        let msg = fields.message.take().unwrap_or_default();
        let kind = if target == UNIT_TARGET { Kind::Unit } else { Kind::Event };
        let mut record = Record::new(kind, level, &target, &msg);
        record.span = path;
        record.lane = lane;
        record.sid = innermost.filter(|_| kind == Kind::Unit);
        record.fields = fields.map;
        record.unit = current_unit_text();
        submit(record);
    }
}

/// The file layer for a test capture: the layer the install puts on the registry, unfiltered (every span and event is
/// recorded), with the pulse exit hook set so an adopted worker's entries end with it. Its records go to `route` (once per
/// process: the first route set stays).
pub(crate) fn capture_layer(route: fn(Record)) -> FileLayer {
    set_submit(route);
    pg_span::set_exit_hook(exit_hook);
    FileLayer
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt;

    #[test]
    fn a_chain_credit_reaches_every_ancestor_and_stops_at_a_gap() {
        let mut spans = BTreeMap::new();
        for (sid, parent) in [(1u64, None), (2, Some(1)), (3, Some(2)), (4, Some(99))] {
            assert!(spans.insert(sid, bare(parent)).is_none());
        }
        credit_chain(&mut spans, 3, 500);
        assert_eq!(spans.get(&3).map(|l| l.last_moved_ms), Some(500));
        assert_eq!(spans.get(&2).map(|l| l.last_moved_ms), Some(500));
        assert_eq!(spans.get(&1).map(|l| l.last_moved_ms), Some(500));
        assert_eq!(spans.get(&4).map(|l| l.last_moved_ms), Some(0), "a span not on the chain is not credited");
        credit_chain(&mut spans, 4, 900);
        assert_eq!(
            spans.get(&4).map(|l| l.last_moved_ms),
            Some(900),
            "a parent that is not in the table ends the walk"
        );
    }

    #[test]
    fn a_time_before_the_last_movement_does_not_move_it_back() {
        let mut spans = BTreeMap::new();
        assert!(spans.insert(1, bare(None)).is_none());
        credit_chain(&mut spans, 1, 800);
        credit_chain(&mut spans, 1, 300);
        assert_eq!(spans.get(&1).map(|l| l.last_moved_ms), Some(800));
    }

    #[test]
    fn a_span_is_entered_while_a_thread_is_inside_it() {
        let mut live = bare(None);
        assert!(!live.entered());
        live.enters.push(Enter { serial: 7, at: Instant::now(), waited_ms: 0.0, cpu_ns: None });
        assert!(live.entered());
        live.enters.clear();
        assert!(!live.entered());
    }

    #[test]
    fn an_entry_charges_its_wall_less_its_waits_and_its_cpu() {
        let enter = Enter {
            serial: 1,
            at: Instant::now().checked_sub(Duration::from_millis(100)).expect("an instant 100 ms back"),
            waited_ms: 5.0,
            cpu_ns: Some(1_000_000),
        };
        let charge = enter.charge(65.0, Some(21_000_000));
        assert!(charge.wall_ms >= 100.0, "{charge:?}");
        assert!((charge.wall_ms - charge.active_ms - 60.0).abs() < 1e-6, "60 ms of waits are not active: {charge:?}");
        assert_eq!(charge.cpu_ms, Some(20.0));
        let unknown = Enter { cpu_ns: None, ..enter }.charge(5.0, Some(9));
        assert_eq!(unknown.cpu_ms, None, "a CPU clock read at one end only is no CPU time");
        let mut live = bare(None);
        live.charge(charge);
        live.charge(unknown);
        assert_eq!(live.cpu_ms, Some(20.0));
        assert!(live.active_ms > charge.active_ms, "both entries' active time adds up");
    }

    #[test]
    fn the_sections_split_own_rolled_and_flows_and_mark_the_untimed_and_rollup_tallies() {
        let step = Class::step("test.sections.list");
        let nested = Class::nested("test.sections.hold").rollup();
        let flow = Class::flow("test.sections.files");
        let agg = |count, items, total_ms| Agg { count, items, total_ms, max_ms: total_ms, cpu_ms: 0.0 };
        let untimed = Class::untimed("test.sections.count");
        let own = vec![(step, agg(2, 10, 5.0)), (flow, agg(3, 7, 0.0)), (untimed, agg(1, 0, 0.0))];
        let rolled = vec![(nested, agg(4, 0, 8.0)), (flow, agg(1, 2, 0.0))];
        let parts = sections(&own, &rolled);
        assert_eq!(parts.own["test.sections.list"]["kind"], json!("step"));
        assert!(parts.own["test.sections.list"].get("timed").is_none(), "a timed tally leaves the default out");
        assert_eq!(parts.own["test.sections.count"]["timed"], json!(false), "an untimed tally says so");
        assert_eq!(parts.rolled["test.sections.hold"]["kind"], json!("nested"));
        assert_eq!(parts.rolled["test.sections.hold"]["rollup"], json!(true));
        assert!(parts.own.get("test.sections.files").is_none(), "a flow is not a step tally");
        assert_eq!(
            parts.flows["test.sections.files"],
            json!({ "count": 4, "items": 9 }),
            "own and rolled flows add up"
        );
    }

    #[test]
    fn a_balance_that_holds_says_nothing_and_one_that_does_not_names_the_difference() {
        let flows: BTreeMap<&'static str, Agg> = BTreeMap::from([
            ("test.entries", Agg { count: 1, items: 10, ..Agg::default() }),
            ("test.files", Agg { count: 1, items: 7, ..Agg::default() }),
            ("test.folders", Agg { count: 1, items: 3, ..Agg::default() }),
            ("test.skipped", Agg { count: 2, items: 0, ..Agg::default() }),
        ]);
        let holds = [Balance { whole: "test.entries", parts: &["test.files", "test.folders"] }];
        assert!(imbalances(&holds, &flows).is_empty());
        let off = [Balance { whole: "test.entries", parts: &["test.files", "test.skipped", "test.missing"] }];
        let found = imbalances(&off, &flows);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["whole_n"], json!(10));
        assert_eq!(found[0]["parts_n"], json!(7), "a balance adds the items; a missing flow is 0");
        assert_eq!(found[0]["difference"], json!(3));
        assert_eq!(found[0]["parts"]["test.missing"], json!(0));
    }

    /// The monotonic clock, read once it has moved past `after`: a bounded wait (the clock moves every millisecond), so a
    /// reading taken after it is strictly later than `after`.
    fn past(after: u64) -> u64 {
        let deadline = Instant::now() + Duration::from_secs(5);
        while pg_span::mono_ms() <= after && Instant::now() < deadline {
            std::thread::yield_now();
        }
        pg_span::mono_ms()
    }

    /// The file layer as the process's default subscriber, as the install sets it (once per process). A thread's last span
    /// releases its parent through the default subscriber when the thread ends, so a worker that adopts a child needs the
    /// global default: a scoped one is gone by then.
    fn global_file_layer() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            if tracing::subscriber::set_global_default(tracing_subscriber::registry().with(FileLayer)).is_err() {
                tracing::debug!("a global subscriber was already set by another test; this one is not");
            }
        });
    }

    /// The records the rollup test's layer routes (`set_submit` is set once, by this module's tests).
    static KEPT: Mutex<Vec<Record>> = Mutex::new(Vec::new());

    fn keep(record: Record) {
        lock(&KEPT).push(record);
    }

    /// A worker that exits between two of the watchdog's readings still credits its spans: the adopted span stays entered
    /// until the thread ends, its tick comes after the enter, and the parent's movement is credited by the thread's exit.
    #[test]
    fn a_worker_that_exits_between_ticks_still_credits_its_ancestors() {
        pg_span::set_exit_hook(exit_hook);
        global_file_layer();
        let (entered_at, parent) = std::thread::spawn(move || {
            let parent = tracing::info_span!("test.exit.parent");
            let child = tracing::info_span!(parent: &parent, "test.exit.child");
            pg_span::adopt(&child);
            let entered_at = pg_span::mono_ms();
            assert!(past(entered_at) > entered_at, "the clock moved past the enter");
            pg_span::tick();
            (entered_at, parent)
        })
        .join()
        .expect("the worker ends normally");
        // The worker's pulse and its entered child are gone; the parent is kept alive here, so its row is still listed.
        let rows = view(pg_span::mono_ms(), 0);
        let row = rows.iter().find(|r| r.name == "test.exit.parent").expect("the parent is live");
        assert!(row.last_moved_ms > entered_at, "the tick after the enter reached the parent: {entered_at}");
        drop(parent);
    }

    /// A span the filter disables has no number and no frame: the thread's movement inside it is credited to the enabled
    /// span it is nested in, so the enabled span is not stalled while its disabled child moves.
    #[test]
    fn a_span_disabled_by_the_filter_still_shows_movement() {
        let filtered =
            FileLayer.with_filter(tracing_subscriber::filter::filter_fn(|meta| meta.name() != "test.filter.disabled"));
        let subscriber = tracing_subscriber::registry().with(filtered);
        tracing::subscriber::with_default(subscriber, || {
            let parent = tracing::info_span!("test.filter.parent");
            let _entered = parent.enter();
            let disabled = tracing::info_span!("test.filter.disabled");
            let _inside = disabled.enter();
            let entered_at = pg_span::mono_ms();
            assert!(past(entered_at) > entered_at, "the clock moved past the enter");
            pg_span::tick();
            credit_all(pg_span::mono_ms());
            let rows = view(pg_span::mono_ms(), 0);
            assert!(rows.iter().all(|r| r.name != "test.filter.disabled"), "the filtered span has no row");
            let row = rows.iter().find(|r| r.name == "test.filter.parent").expect("the enabled parent is live");
            assert!(row.last_moved_ms > entered_at, "the disabled child's movement reached its enabled parent");
        });
    }

    /// The end record of the newest closed span named `name`, among the kept records.
    fn end_of(name: &str) -> Option<Record> {
        lock(&KEPT).iter().rev().find(|r| r.kind == Kind::End && r.msg == name).cloned()
    }

    /// A field set after the span began is in its end record, with the last value set, and a counter is among the end's own
    /// figures and not repeated in the fields. The begin record has neither: they had no value yet.
    #[test]
    fn a_field_set_after_the_span_began_is_in_its_end_record() {
        use pg_span::Counts as _;

        set_submit(keep);
        let subscriber = tracing_subscriber::registry().with(FileLayer);
        tracing::subscriber::with_default(subscriber, || {
            let span = pg_span::pg_span!(
                tracing::Level::INFO,
                "test.late.span",
                given = 1u64,
                pages = tracing::field::Empty,
                stopped = tracing::field::Empty,
                why = tracing::field::Empty,
                unset = tracing::field::Empty,
            );
            pg_span::set_field(&span, "pages", 3u64);
            pg_span::set_field(&span, "pages", 4u64);
            pg_span::set_field(&span, "stopped", true);
            pg_span::set_field(&span, "why", "asked");
            span.items(9);
            span.total(12);
        });
        let end = end_of("test.late.span").expect("the span closed");
        let fields = json!({ "pages": 4, "stopped": true, "why": "asked", "total": 12 });
        assert_eq!(Value::Object(end.fields), fields);
        assert_eq!(end.end.map(|figures| figures.items), Some(9));
        let begin = lock(&KEPT).iter().rev().find(|r| r.kind == Kind::Begin && r.msg == "test.late.span").cloned();
        assert_eq!(begin.map(|r| Value::Object(r.fields)), Some(json!({ "given": 1 })));
    }

    /// Each child's rollup-flagged tally reaches every span above it exactly once: two steps under a batch under a
    /// `pass.scan` total two occurrences at the pass, not four (the batch passes the steps' totals up, and does not
    /// re-add its own). The steps' own tallies stay in `own`, the ancestors' copies in `rolled`.
    #[test]
    fn a_rolled_up_tally_reaches_the_span_above_it_once() {
        set_submit(keep);
        let class = Class::nested("test.rollup.wait").rollup();
        let subscriber = tracing_subscriber::registry().with(FileLayer);
        tracing::subscriber::with_default(subscriber, || {
            let pass = tracing::info_span!("test.rollup.pass", tally_scope = true);
            let _pass = pass.enter();
            let batch = tracing::info_span!("test.rollup.batch", tally_scope = true);
            let _batch = batch.enter();
            for items in [3, 2] {
                let step = tracing::info_span!("test.rollup.step", tally_scope = true);
                let _step = step.enter();
                pg_span::tally_here(class, None, items);
            }
        });
        let rolled = |name: &str| end_of(name).and_then(|r| r.end).map(|e| e.rolled).expect("the span closed");
        let pass = rolled("test.rollup.pass");
        assert_eq!(pass["test.rollup.wait"]["count"], json!(2), "two steps, each rolled up once");
        assert_eq!(pass["test.rollup.wait"]["items"], json!(5), "their items add up");
        let batch = rolled("test.rollup.batch");
        assert_eq!(batch["test.rollup.wait"]["count"], json!(2), "the batch carries the same two occurrences");
        let step = end_of("test.rollup.step").and_then(|r| r.end).expect("a step closed");
        assert!(step.rolled.is_empty(), "a step has no children to roll up");
        assert_eq!(step.own["test.rollup.wait"]["kind"], json!("nested"), "its own tally, with its kind");
    }

    /// A span a thread adopted and never released closes while that thread's thread-locals are being torn down. Its tallies
    /// still reach the span above it.
    #[test]
    fn a_span_that_closes_in_its_threads_teardown_still_rolls_up() {
        set_submit(keep);
        global_file_layer();
        let class = Class::nested("test.teardown.wait").rollup();
        let parent = tracing::info_span!("test.teardown.parent", tally_scope = true);
        let above = parent.clone();
        std::thread::spawn(move || {
            let child = tracing::info_span!(parent: &above, "test.teardown.child", tally_scope = true);
            pg_span::adopt(&child);
            pg_span::tally_here(class, None, 3);
        })
        .join()
        .expect("the worker ends normally");
        drop(parent);
        let rolled = end_of("test.teardown.parent").and_then(|r| r.end).map(|e| e.rolled).expect("the parent closed");
        assert_eq!(rolled["test.teardown.wait"]["items"], json!(3));
    }

    /// A span's self time is its active time: a thread that waits (idle) inside it adds its wall to `thread_ms` but not to
    /// `self_ms`, and a child entered on the same thread takes its active time out of the parent's self time. The waits are
    /// measured by the pulse, so nothing reads the pulses meanwhile: no watchdog tick is needed to see them.
    #[test]
    fn self_time_leaves_out_the_waits_and_the_same_thread_children() {
        set_submit(keep);
        let subscriber = tracing_subscriber::registry().with(FileLayer);
        tracing::subscriber::with_default(subscriber, || {
            let parent = tracing::info_span!("test.self.parent");
            let _parent = parent.enter();
            {
                let _wait = pg_span::idle();
                std::thread::sleep(Duration::from_millis(60));
            }
            let child = tracing::info_span!("test.self.child");
            let _child = child.enter();
            std::thread::sleep(Duration::from_millis(30));
        });
        let parent = end_of("test.self.parent").and_then(|r| r.end).expect("the parent closed");
        let child = end_of("test.self.child").and_then(|r| r.end).expect("the child closed");
        assert!(parent.thread_ms >= 90.0, "the wall includes the wait: {parent:?}");
        assert!(parent.active_ms + 50.0 <= parent.thread_ms, "the wait is not active: {parent:?}");
        assert!(child.self_ms >= 25.0, "the child was busy: {child:?}");
        assert!(
            parent.self_ms + child.active_ms <= parent.active_ms + 1.0,
            "the child is not the parent's self: {parent:?}"
        );
    }

    /// A live span with no movement, entries or tallies, for the table's tests.
    fn bare(parent: Option<u64>) -> Live {
        Live {
            parent,
            name: "test.span",
            target: "pg_test",
            level: Level::Info,
            lane: None,
            pass: None,
            resident: false,
            created_ms: 0,
            first_entered_ms: None,
            last_moved_ms: 0,
            idle_since_ms: 0,
            enters: Vec::new(),
            busy_ms: 0.0,
            active_ms: 0.0,
            cpu_ms: None,
            child_same_ms: 0.0,
            items: 0,
            bytes: 0,
            failed: 0,
            paused_ms: 0.0,
            total: None,
            live: None,
            scope: None,
            rolled: BTreeMap::new(),
            unattributed: false,
            late: Map::new(),
        }
    }
}
