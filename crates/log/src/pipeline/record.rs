//! The record: one strict JSON line of the run file. This module builds the record and serialises it; it does not decide
//! where a record goes (the install module routes it), what it says (the layer and the watchdog do), or how a file is
//! named (the file module).
//!
//! Every line is one JSON object with the same keys (`t`, `mono_ms`, `level`, `target`, `thread`, `tid`, `lane`, `span`,
//! `msg`, `fields`, `kind`, `sid`, `parent_sid`), and an `end` record adds its timings and tallies. A record made while the
//! thread was on a unit of work (`pg_span::current_unit`) also has `unit`. A value that the record can't hold as strict
//! JSON is never written: a non-finite float becomes `null`. Two limits keep one record from taking the file: a field whose
//! value is over [`FIELD_CAP`] bytes is replaced by the text `<elided N bytes>` (and the record is marked
//! `"elided": true`), and a line still over [`LINE_CAP`] has its largest fields elided one at a time.
//!
//! A record is serialised once ([`Record::into_line`]): only a line longer than [`FIELD_CAP`], which is the only kind that
//! can hold a field over the cap, is measured field by field and serialised again. The writer thread does this, not the
//! thread that emitted the record.
//!
//! No URL query, cookie or token may be put in a field. The emitters (the crates that call `tracing`) own that rule: this
//! module writes what it is given, and it does not look for secrets.

use pg_model::bytes::ByteUnits;
use serde_json::{Map, Number, Value, json};

/// The version of the record's shape, as the `session` record's `schema` field carries it. Version 1 (no field) had a
/// span's thread list in every snapshot span and one merged `tallies` map on an `end`; version 2 lists the threads once per
/// snapshot, gives the spans interval deltas and live counters, and splits an `end`'s tallies into `own`, `rolled` and
/// `flows`. The readers take both.
pub const SCHEMA: u64 = 2;

/// A field value (or the message) over this many bytes, serialised, is replaced by its elided text.
pub(crate) const FIELD_CAP: usize = 64 * usize::KIB;

/// A record line over this many bytes has its largest fields elided until it is under the cap.
pub(crate) const LINE_CAP: usize = usize::MIB;

/// A record's level, as the file holds it. Ordered from the most severe: `Level::Error < Level::Warn` and so on, so
/// `level <= Level::Warn` means "warn or error".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// Something failed that the user may need to act on.
    Error,
    /// Something went wrong that the app recovered from, or a stall the watchdog saw.
    Warn,
    /// Progress and outcomes: rounds, passes, snapshots.
    Info,
    /// Per-batch and per-decision detail, enabled by `PG_LOG` or a session filter.
    Debug,
    /// Per-file and per-folder detail.
    Trace,
}

impl Level {
    /// The level's name in the file: `error`, `warn`, `info`, `debug` or `trace`.
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Error => "error",
            Level::Warn => "warn",
            Level::Info => "info",
            Level::Debug => "debug",
            Level::Trace => "trace",
        }
    }

    /// The level of a `tracing` level. The two sets are the same five, so this is a direct map.
    pub fn from_tracing(level: &tracing::Level) -> Level {
        if *level == tracing::Level::ERROR {
            Level::Error
        } else if *level == tracing::Level::WARN {
            Level::Warn
        } else if *level == tracing::Level::INFO {
            Level::Info
        } else if *level == tracing::Level::DEBUG {
            Level::Debug
        } else {
            Level::Trace
        }
    }
}

/// What a record is: an event, a span's begin or end, a watchdog snapshot, a slow unit of work, a stack sample, the
/// session's start or its clean end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A `tracing` event (a message with fields).
    Event,
    /// A span was created (written at creation, so a span that never closes still shows).
    Begin,
    /// A span closed: its timings, counters and tallies.
    End,
    /// The watchdog's periodic state of every entered span and busy thread.
    Snapshot,
    /// A unit of work (a file, a folder, a batch) that took at least its class's outlier time: the event `pg_span` emits
    /// under the target `pg_span::unit`, with its step breakdown.
    Unit,
    /// A stack sample of one thread: the watchdog's, for a step open too long or a busy-quiet span (the folded stacks are
    /// in `<run>.stacks`).
    Stacks,
    /// The start of a run: the build, the data folder, the process, the local UTC offset and the record schema.
    Session,
    /// The clean end of a run. A run without it died (or is still running).
    SessionEnd,
}

impl Kind {
    /// The kind's name in the file.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Event => "event",
            Kind::Begin => "begin",
            Kind::End => "end",
            Kind::Snapshot => "snapshot",
            Kind::Unit => "unit",
            Kind::Stacks => "stacks",
            Kind::Session => "session",
            Kind::SessionEnd => "session_end",
        }
    }
}

/// The timings and counters of an `end` record.
#[derive(Debug, Clone, PartialEq)]
pub struct End {
    /// Milliseconds from the span's creation to its close (wall time).
    pub dur_ms: f64,
    /// Milliseconds the span's threads were active in it (entered, and not idle, paused or parked), less the active time of
    /// the children entered on the same thread. An adopted worker's waits are not in it.
    pub self_ms: f64,
    /// Milliseconds the span was entered, summed over the threads that entered it (waits included).
    pub thread_ms: f64,
    /// Milliseconds the span's threads were active in it, summed over them: `thread_ms` less the time they were idle,
    /// paused or parked while entered. The coverage check measures the exclusive steps against it.
    pub active_ms: f64,
    /// CPU time the span's threads used while entered in it, summed over them, when the platform reads a thread's CPU.
    pub cpu_ms: Option<f64>,
    /// Items the span processed.
    pub items: u64,
    /// Bytes the span processed.
    pub bytes: u64,
    /// Items the span counted as failed.
    pub failed: u64,
    /// Milliseconds the span was paused by the user.
    pub paused_ms: f64,
    /// The span's own tallies (the steps counted into its scope): name to `{count, total_ms, max_ms, items}`, with `kind`
    /// (`step` or `nested`), `timed: false` for a count-only tally and `rollup: true` for one its ancestors also total.
    pub own: Map<String, Value>,
    /// The tallies rolled up from the span's children at their close, by name: the same shape as `own`.
    pub rolled: Map<String, Value>,
    /// The span's flow counters (count-only, never timed): name to `{count, items}`, own and rolled together.
    pub flows: Map<String, Value>,
}

/// One record: the fields every line has, the span path and lane, the kind, and the `end` figures when it is an end.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// Milliseconds since 1970, UTC, when the record was made.
    pub t: u64,
    /// Milliseconds since the process's anchor instant, monotonic: for ages and intervals within one run.
    pub mono_ms: u64,
    /// The record's level.
    pub level: Level,
    /// The record's target: the module path that made it, or the watchdog's `pg_log::watchdog`.
    pub target: String,
    /// The thread's name if it has one, else `tid N`.
    pub thread: String,
    /// The OS thread id (0 where the platform has none).
    pub tid: u64,
    /// The lane of the nearest span that has one (`lane-2`), if any.
    pub lane: Option<String>,
    /// The names of the spans the record is in, outermost first.
    pub span: Vec<String>,
    /// The message: the event's message, a span's name, a verdict.
    pub msg: String,
    /// The record's fields: typed values as JSON, with a text for anything else.
    pub fields: Map<String, Value>,
    /// What the record is.
    pub kind: Kind,
    /// The span's number (the layer's, monotonic; registry ids are recycled), for a span record.
    pub sid: Option<u64>,
    /// The parent span's number, for a span record whose parent is enabled.
    pub parent_sid: Option<u64>,
    /// The unit of work the thread was on when the record was made (`file:12`, `identity:3:4096`, see [`unit_text`]), if
    /// any. Written as the top-level key `unit`, and only when set.
    pub unit: Option<String>,
    /// The timings of an `end` record.
    pub end: Option<End>,
}

impl Record {
    /// A record made now on the calling thread, with no fields, span path or ids.
    pub fn new(kind: Kind, level: Level, target: &str, msg: &str) -> Record {
        Record {
            t: pg_platform::clock::unix_now_ms(),
            mono_ms: pg_span::mono_ms(),
            level,
            target: target.to_string(),
            thread: thread_label(),
            tid: pg_platform::process::current_thread_id(),
            lane: None,
            span: Vec::new(),
            msg: msg.to_string(),
            fields: Map::new(),
            kind,
            sid: None,
            parent_sid: None,
            unit: None,
            end: None,
        }
    }

    /// Sets the field `key` to `value`, in place of any value it had.
    pub(crate) fn set(&mut self, key: &str, value: Value) {
        set(&mut self.fields, key, value);
    }

    /// The record as one strict JSON line, with its newline: [`Record::into_line`] on a copy.
    pub fn to_line(&self) -> Vec<u8> {
        self.clone().into_line()
    }

    /// The record as one strict JSON line, with its newline. The record is serialised once; a line longer than
    /// `FIELD_CAP` (the only kind that can hold a value over the cap) has its values over the cap elided, then its
    /// largest fields while it is over `LINE_CAP`, and is serialised again. The line is serialised from a JSON value, so
    /// it has no raw newline and no non-finite number.
    pub fn into_line(self) -> Vec<u8> {
        let mut root = self.into_root();
        let mut line = serde_json::to_vec(&root).unwrap_or_default();
        if line.len() > FIELD_CAP {
            let mut elided = false;
            if let Some(msg) = root.get_mut("msg") {
                let n = msg.as_str().map_or(0, str::len);
                if n > FIELD_CAP {
                    *msg = elided_value(n);
                    elided = true;
                }
            }
            if let Some(Value::Object(fields)) = root.get_mut("fields") {
                for value in fields.values_mut() {
                    let n = value_len(value);
                    if n > FIELD_CAP {
                        *value = elided_value(n);
                        elided = true;
                    }
                }
            }
            loop {
                if serialized_len(&root) <= LINE_CAP {
                    break;
                }
                let Some(Value::Object(fields)) = root.get_mut("fields") else { break };
                let Some((n, key)) = largest_unelided(fields) else { break };
                set(fields, key, elided_value(n));
                elided = true;
            }
            if elided {
                set(&mut root, "elided", Value::Bool(true));
                line = serde_json::to_vec(&root).unwrap_or_default();
            }
        }
        line.push(b'\n');
        line
    }

    /// The record's keys and values, before the size limits. The fields and the tallies are moved, not copied.
    fn into_root(self) -> Map<String, Value> {
        let mut root = Map::new();
        root.extend([
            ("t".to_string(), json!(self.t)),
            ("mono_ms".to_string(), json!(self.mono_ms)),
            ("level".to_string(), json!(self.level.as_str())),
            ("target".to_string(), Value::String(self.target)),
            ("thread".to_string(), Value::String(self.thread)),
            ("tid".to_string(), json!(self.tid)),
            ("lane".to_string(), self.lane.map_or(Value::Null, Value::String)),
            ("span".to_string(), Value::Array(self.span.into_iter().map(Value::String).collect())),
            ("msg".to_string(), Value::String(self.msg)),
            ("fields".to_string(), Value::Object(self.fields)),
            ("kind".to_string(), json!(self.kind.as_str())),
            ("sid".to_string(), json!(self.sid)),
            ("parent_sid".to_string(), json!(self.parent_sid)),
        ]);
        if let Some(unit) = self.unit {
            set(&mut root, "unit", Value::String(unit));
        }
        if let Some(end) = self.end {
            root.extend([
                ("dur_ms".to_string(), num(end.dur_ms)),
                ("self_ms".to_string(), num(end.self_ms)),
                ("thread_ms".to_string(), num(end.thread_ms)),
                ("active_ms".to_string(), num(end.active_ms)),
            ]);
            if let Some(cpu) = end.cpu_ms {
                set(&mut root, "cpu_ms", num(cpu));
            }
            root.extend([
                ("items".to_string(), json!(end.items)),
                ("bytes".to_string(), json!(end.bytes)),
                ("failed".to_string(), json!(end.failed)),
                ("paused_ms".to_string(), num(end.paused_ms)),
            ]);
            for (key, map) in [("own", end.own), ("rolled", end.rolled), ("flows", end.flows)] {
                if !map.is_empty() {
                    set(&mut root, key, Value::Object(map));
                }
            }
        }
        root
    }
}

/// Sets `key` of a JSON object to `value`, in place of any value it had.
pub(crate) fn set(map: &mut Map<String, Value>, key: impl Into<String>, value: Value) {
    drop(map.insert(key.into(), value));
}

/// A finite float as a JSON number, and `null` for a value JSON has no form for (NaN, infinity).
pub(crate) fn num(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

/// A unit of work as the records and the trace reader write it: `file:<id>`, `identity:<volume>:<file ref>`,
/// `folder:<id>`, `batch:<n>`, `other:<n>` or `listing:<id>` (a folder listed ahead of the walk, by the scan's id of its
/// key). `log trace --unit` takes the same text ([`parse_unit`]).
pub fn unit_text(unit: &pg_span::Unit) -> String {
    match unit {
        pg_span::Unit::File(id) => format!("file:{id}"),
        pg_span::Unit::Identity { volume, file_ref } => format!("identity:{volume}:{file_ref}"),
        pg_span::Unit::Folder(id) => format!("folder:{id}"),
        pg_span::Unit::Batch(n) => format!("batch:{n}"),
        pg_span::Unit::Other(n) => format!("other:{n}"),
        pg_span::Unit::Listing(id) => format!("listing:{id}"),
    }
}

/// The unit a text names, as `(kind, first, second)`: the inverse of [`unit_text`] over plain numbers, so a reader needs no
/// `pg_span::Unit`. `None` for a text that is not a unit.
pub fn parse_unit(text: &str) -> Option<(&str, u64, u64)> {
    let mut parts = text.split(':');
    let kind = parts.next()?;
    let first: u64 = parts.next()?.parse().ok()?;
    let second: u64 = match (kind, parts.next()) {
        ("identity", Some(second)) => second.parse().ok()?,
        ("identity", None) => return None,
        (_, Some(_)) => return None,
        (_, None) => 0,
    };
    if parts.next().is_some() || !matches!(kind, "file" | "identity" | "folder" | "batch" | "other" | "listing") {
        return None;
    }
    Some((kind, first, second))
}

/// The text of a thread for a record: its name, the label its pulse was given (`pg_span::set_thread_label`, for a thread
/// with no Rust name), or `tid N`.
fn thread_label() -> String {
    match std::thread::current().name() {
        Some(name) => name.to_string(),
        None => pg_span::current()
            .and_then(|pulse| pulse.name())
            .unwrap_or_else(|| format!("tid {}", pg_platform::process::current_thread_id())),
    }
}

/// The text that stands for an elided value of `n` bytes.
fn elided_text(n: usize) -> String {
    format!("<elided {n} bytes>")
}

/// The elided value that stands for a value of `n` bytes.
fn elided_value(n: usize) -> Value {
    Value::String(elided_text(n))
}

/// Whether a value is already the elided text (so it is not elided twice).
fn is_elided(value: &Value) -> bool {
    value.as_str().is_some_and(|s| s.starts_with("<elided "))
}

/// The serialised size of a value, in bytes.
fn value_len(value: &Value) -> usize {
    serde_json::to_vec(value).map_or(0, |bytes| bytes.len())
}

/// The serialised size of a map, in bytes (the elision path only: a line is measured this way only while it is over a
/// cap).
fn serialized_len(map: &Map<String, Value>) -> usize {
    serde_json::to_vec(map).map_or(0, |bytes| bytes.len())
}

/// The field with the largest serialised value that is not already elided: its size and key.
fn largest_unelided(fields: &Map<String, Value>) -> Option<(usize, String)> {
    fields
        .iter()
        .filter(|(_, value)| !is_elided(value))
        .map(|(key, value)| (value_len(value), key.clone()))
        .filter(|(n, _)| *n > 0)
        .max_by_key(|(n, _)| *n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_of(record: &Record) -> Value {
        let line = record.to_line();
        assert_eq!(line.last(), Some(&b'\n'), "a record ends its line");
        let body = line.get(..line.len() - 1).unwrap_or_default();
        assert!(!body.contains(&b'\n'), "one record is one line");
        serde_json::from_slice(body).expect("a record is strict JSON")
    }

    #[test]
    fn a_plain_event_has_the_fixed_keys_and_no_end_figures() {
        let mut record = Record::new(Kind::Event, Level::Info, "pg_scan::walk", "folder done");
        assert!(record.fields.insert("count".to_string(), json!(3)).is_none());
        let value = line_of(&record);
        for key in ["t", "mono_ms", "level", "target", "thread", "tid", "lane", "span", "msg", "fields", "kind", "sid"]
        {
            assert!(value.get(key).is_some(), "the key {key} is always there");
        }
        assert_eq!(value["level"], json!("info"));
        assert_eq!(value["kind"], json!("event"));
        assert_eq!(value["msg"], json!("folder done"));
        assert_eq!(value["fields"]["count"], json!(3));
        assert!(value.get("dur_ms").is_none(), "only an end record has the timings");
        assert!(value.get("elided").is_none(), "nothing is elided");
    }

    #[test]
    fn an_end_record_carries_its_timings_and_tallies() {
        let mut record = Record::new(Kind::End, Level::Info, "pg_scan", "pass.scan");
        record.sid = Some(4);
        record.parent_sid = Some(1);
        record.end = Some(End {
            dur_ms: 12.5,
            self_ms: 3.0,
            thread_ms: 9.0,
            active_ms: 4.0,
            cpu_ms: Some(2.5),
            items: 7,
            bytes: 100,
            failed: 1,
            paused_ms: 0.0,
            own: Map::from_iter([("scan.list".to_string(), json!({ "count": 1 }))]),
            rolled: Map::from_iter([("catalog.tx.wait".to_string(), json!({ "count": 2 }))]),
            flows: Map::new(),
        });
        let value = line_of(&record);
        assert_eq!(value["kind"], json!("end"));
        assert_eq!((value["sid"].clone(), value["parent_sid"].clone()), (json!(4), json!(1)));
        assert_eq!(value["dur_ms"], json!(12.5));
        assert_eq!(value["active_ms"], json!(4.0));
        assert_eq!(value["cpu_ms"], json!(2.5));
        assert_eq!(value["own"]["scan.list"]["count"], json!(1));
        assert_eq!(value["rolled"]["catalog.tx.wait"]["count"], json!(2));
        assert!(value.get("flows").is_none(), "an empty section is left out");
        assert!(value.get("tallies").is_none(), "schema 2 splits the tallies");
    }

    #[test]
    fn a_unit_is_written_only_when_the_record_has_one_and_its_text_parses_back() {
        let mut record = Record::new(Kind::Event, Level::Info, "pg_scan", "x");
        assert!(line_of(&record).get("unit").is_none());
        record.unit = Some(unit_text(&pg_span::Unit::Identity { volume: 3, file_ref: 4096 }));
        assert_eq!(line_of(&record)["unit"], json!("identity:3:4096"));
        assert_eq!(parse_unit("identity:3:4096"), Some(("identity", 3, 4096)));
        assert_eq!(parse_unit(&unit_text(&pg_span::Unit::File(12))), Some(("file", 12, 0)));
        assert_eq!(parse_unit(&unit_text(&pg_span::Unit::Listing(u64::MAX))), Some(("listing", u64::MAX, 0)));
        assert_eq!(parse_unit("identity:3"), None);
        assert_eq!(parse_unit("file:1:2"), None);
        assert_eq!(parse_unit("planet:1"), None);
    }

    #[test]
    fn a_short_line_is_serialised_as_it_is_and_a_long_message_is_elided() {
        let record = Record::new(Kind::Event, Level::Info, "pg_scan", &"m".repeat(FIELD_CAP + 1));
        let value = line_of(&record);
        assert_eq!(value["msg"], json!(format!("<elided {} bytes>", FIELD_CAP + 1)));
        assert_eq!(value["elided"], json!(true));
    }

    #[test]
    fn a_non_finite_float_is_null_not_nan() {
        assert_eq!(num(f64::NAN), Value::Null);
        assert_eq!(num(f64::INFINITY), Value::Null);
        let mut record = Record::new(Kind::Event, Level::Debug, "pg_scan", "x");
        assert!(record.fields.insert("ratio".to_string(), num(f64::NAN)).is_none());
        assert_eq!(line_of(&record)["fields"]["ratio"], Value::Null);
    }

    #[test]
    fn a_field_over_the_cap_is_elided_and_the_record_says_so() {
        let mut record = Record::new(Kind::Event, Level::Warn, "pg_scan", "big");
        let big = "a".repeat(FIELD_CAP + 10);
        assert!(record.fields.insert("blob".to_string(), json!(big)).is_none());
        assert!(record.fields.insert("small".to_string(), json!("kept")).is_none());
        let value = line_of(&record);
        assert_eq!(value["fields"]["blob"], json!(format!("<elided {} bytes>", FIELD_CAP + 12)));
        assert_eq!(value["fields"]["small"], json!("kept"));
        assert_eq!(value["elided"], json!(true));
    }

    #[test]
    fn a_field_just_under_the_cap_is_kept() {
        let mut record = Record::new(Kind::Event, Level::Warn, "pg_scan", "under");
        assert!(record.fields.insert("text".to_string(), json!("b".repeat(FIELD_CAP / 2))).is_none());
        let value = line_of(&record);
        assert!(value.get("elided").is_none());
        assert!(value["fields"]["text"].as_str().is_some_and(|s| s.len() == FIELD_CAP / 2));
    }

    #[test]
    fn a_line_over_one_mebibyte_elides_its_largest_fields_first() {
        let mut record = Record::new(Kind::Event, Level::Warn, "pg_scan", "many");
        for (i, size) in [60_000usize, 300_000, 500_000, 900_000].into_iter().enumerate() {
            assert!(record.fields.insert(format!("f{i}"), json!("c".repeat(size))).is_none());
        }
        let line = record.to_line();
        assert!(line.len() <= LINE_CAP, "the line is under the cap: {}", line.len());
        let value: Value = serde_json::from_slice(line.get(..line.len() - 1).unwrap_or_default()).expect("strict JSON");
        assert!(value["fields"]["f3"].as_str().is_some_and(|s| s.starts_with("<elided ")), "the largest goes first");
        assert_eq!(value["fields"]["f0"], json!("c".repeat(60_000)), "a small field survives");
        assert_eq!(value["elided"], json!(true));
    }

    #[test]
    fn levels_order_from_the_most_severe_and_map_from_tracing() {
        assert!(Level::Error < Level::Warn && Level::Warn < Level::Info && Level::Info < Level::Trace);
        assert_eq!(Level::from_tracing(&tracing::Level::WARN), Level::Warn);
        assert_eq!(Level::from_tracing(&tracing::Level::TRACE).as_str(), "trace");
        assert_eq!(Kind::SessionEnd.as_str(), "session_end");
        assert_eq!((Kind::Unit.as_str(), Kind::Stacks.as_str()), ("unit", "stacks"));
    }
}
