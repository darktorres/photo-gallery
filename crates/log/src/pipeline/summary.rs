//! The summary of a run file: the table `log summary` prints, one row per span name (count, total and self seconds, share,
//! items and items per second, bytes per second, failures), sorted by total time, largest first. The tallies and the flows
//! follow in their own tables.
//!
//! It reads the file as a stream ([`summarize_path`]), one record at a time: the session (its pid and record schema),
//! the `begin` records (which spans are open, and which open spans are whose children) and the `end` records (the spans
//! that closed, with their duration, `sid` and `parent_sid`, items, bytes, failures, tallies and flows). Every other
//! record is ignored. What it keeps is bounded by the span names, the tally names and the spans open at once, never by
//! the file's length, so a run that died half way, or one of many gigabytes, is summarised as far as it got. It does not
//! decide verdicts (those are the watchdog's), and does not print: the caller writes the returned text.
//!
//! The tallies table lists, per span name, each tally's totals. Schema 2 records split a span's tallies into `own` (its
//! own occurrences) and `rolled` (its descendants' rollup classes): the table sums the `own` ones of every instance, and
//! the `rolled` ones (marked `rolled`) only of the instances without an ancestor of the same name, which already hold
//! them. Schema 1 records have one `tallies` map that mixes the two: an instance with an ancestor of its own name is
//! left out there, as the time columns leave it out. Flows (`flows`, schema 2) get their own table: each flow's items
//! per span name, from the instances without a same-name ancestor (a flow is the sum of its span's subtree already).
//!
//! The time columns are wall time, not thread time. A span can run on several threads at once, so its record's
//! `self_ms` (thread time summed over its threads) is not used: summed over threads it can exceed the span's own wall
//! time. The definitions:
//!
//! - `count`: every closed instance of the span name.
//! - `total s`: the sum of the wall time (creation to close) of the name's instances. An instance with an ancestor of the
//!   same name (a `parent_sid` chain reaches one) is already inside that ancestor's wall, so it adds nothing here.
//! - `self s`: for each instance, its wall time less the wall time its children cover, with the children's intervals
//!   clipped to its own and overlaps counted once. It is never below zero and never above the instance's own wall. A
//!   span whose instances do not overlap in time has self at most its total. (This is wall time; the record's own
//!   `self_ms` is thread time: the active time of its threads less their same-thread children's.) The children's
//!   intervals are kept per open parent as a merged set; the part that ends before every open child of that parent began
//!   is final and is kept as a sum, so the set stays as small as the children that overlap the open ones.
//! - `share`: the total over the run's wall time (the first span's creation to the last span's close). It exceeds 100%
//!   only when instances of the span overlap in time, that is, run on several threads at once, and then total and self
//!   can both exceed the wall.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;

use pg_model::containers::{MapExt as _, SetExt as _};
use pg_model::text::Text;
use serde_json::{Map, Value};

use super::read::for_each_record;

/// One tally's totals over a span name's records.
#[derive(Default)]
struct TallyAgg {
    count: u64,
    items: u64,
    total_ms: f64,
    max_ms: f64,
}

impl TallyAgg {
    /// Adds one record's tally (`count`, `items`, `total_ms`, `max_ms`).
    fn add(&mut self, t: &Value) {
        self.count = self.count.saturating_add(int(t, "count"));
        self.items = self.items.saturating_add(int(t, "items"));
        self.total_ms += num(t, "total_ms");
        self.max_ms = self.max_ms.max(num(t, "max_ms"));
    }
}

/// What the summary keeps of one span name's records: their count, time, items, bytes, failures, tallies and flows.
#[derive(Default)]
struct Agg {
    count: u64,
    dur_ms: f64,
    self_ms: f64,
    items: u64,
    bytes: u64,
    failed: u64,
    /// The tallies, by name and whether they are rolled up from descendants.
    tallies: BTreeMap<(String, bool), TallyAgg>,
    /// The flows' items, by flow name.
    flows: BTreeMap<String, u64>,
}

/// The wall time a parent's closed children cover: a final sum, and the merged intervals that may still overlap a child
/// that is open (sorted, disjoint).
#[derive(Debug, Default)]
struct Coverage {
    frozen_ms: f64,
    segments: Vec<(f64, f64)>,
}

impl Coverage {
    /// Adds a child's interval, merged with the ones it overlaps or touches.
    fn add(&mut self, start: f64, end: f64) {
        if end <= start {
            return;
        }
        let (mut lo, mut hi) = (start, end);
        self.segments.retain(|&(a, b)| {
            if b >= lo && a <= hi {
                lo = lo.min(a);
                hi = hi.max(b);
                false
            } else {
                true
            }
        });
        let at = self.segments.partition_point(|seg| seg.0 < lo);
        self.segments.insert(at, (lo, hi));
    }

    /// Moves the intervals that end at or before `t` into the final sum: no child still to close began before `t`.
    fn freeze_before(&mut self, t: f64) {
        let done = self.segments.partition_point(|seg| seg.1 <= t);
        for (a, b) in self.segments.drain(..done) {
            self.frozen_ms += b - a;
        }
    }

    /// The time covered within `[lo, hi]` (the final sum was inside the parent's wall when it was frozen).
    fn covered(&self, lo: f64, hi: f64) -> f64 {
        let open: f64 = self.segments.iter().map(|&(a, b)| (b.min(hi) - a.max(lo)).max(0.0)).sum();
        self.frozen_ms + open
    }
}

/// An open span, from its `begin` record.
struct Open {
    name: String,
    parent: Option<u64>,
}

/// The summary's state while it reads a run.
#[derive(Default)]
struct Summary {
    records: u64,
    pid: Option<u64>,
    schema: u64,
    /// The spans begun and not yet closed.
    open: BTreeMap<u64, Open>,
    /// The begin times of each open parent's open children.
    open_children: BTreeMap<u64, BTreeSet<(u64, u64)>>,
    /// The closed children's coverage of each open parent.
    coverage: BTreeMap<u64, Coverage>,
    by_name: BTreeMap<String, Agg>,
    /// Every instance's wall per name (same-name nesting included), for the scan's post-walk line.
    wall_by_name: BTreeMap<String, f64>,
    start_ms: f64,
    end_ms: f64,
    ends: u64,
    /// The `begin` records whose span number was already open: a span's number is unique in a run, so these are corrupt.
    repeated_begins: u64,
}

impl Summary {
    /// A summary that has read nothing.
    fn new() -> Summary {
        Summary { schema: 1, start_ms: f64::INFINITY, end_ms: f64::NEG_INFINITY, ..Summary::default() }
    }

    /// Reads one record.
    fn add(&mut self, v: &Value) {
        self.records += 1;
        match kind(v) {
            Some("session") => {
                let fields = v.get("fields");
                if self.pid.is_none() {
                    self.pid = fields.and_then(|f| f.get("pid")).and_then(Value::as_u64);
                }
                self.schema = fields.and_then(|f| f.get("schema")).and_then(Value::as_u64).unwrap_or(1);
            }
            Some("begin") => self.begin(v),
            Some("end") => self.end(v),
            _ => {}
        }
    }

    /// A span opened: kept until its end, and listed under its parent's open children.
    fn begin(&mut self, v: &Value) {
        let Some(sid) = v.get("sid").and_then(Value::as_u64) else { return };
        let parent = v.get("parent_sid").and_then(Value::as_u64);
        if let Some(parent) = parent {
            self.open_children.entry(parent).or_default().put((int(v, "mono_ms"), sid));
        }
        // The later begin replaces the earlier one; the count shows the file is corrupt.
        if self.open.insert(sid, Open { name: name_of(v).to_string(), parent }).is_some() {
            self.repeated_begins += 1;
        }
    }

    /// Whether an ancestor of the closing span (through the open spans) has its name. The walk is cut after as many steps
    /// as there are open spans.
    fn has_same_name_ancestor(&self, name: &str, parent: Option<u64>) -> bool {
        std::iter::successors(parent, |pid| self.open.get(pid).and_then(|open| open.parent))
            .take(self.open.len())
            .any(|pid| self.open.get(&pid).is_some_and(|open| open.name == name))
    }

    /// A span closed: its row, its coverage of its parent, and its own children's coverage of it.
    fn end(&mut self, v: &Value) {
        self.ends += 1;
        let name = name_of(v).to_string();
        let sid = v.get("sid").and_then(Value::as_u64);
        let parent = v.get("parent_sid").and_then(Value::as_u64);
        let dur = num(v, "dur_ms");
        let closed = num(v, "mono_ms");
        let opened = closed - dur;
        self.start_ms = self.start_ms.min(opened);
        self.end_ms = self.end_ms.max(closed);
        let nested = self.has_same_name_ancestor(&name, parent);
        let covered = match sid.and_then(|sid| self.coverage.remove(&sid)) {
            Some(coverage) => coverage.covered(opened, closed),
            None => 0.0,
        };
        // A span whose begin was not read is normal (a partial file), so either entry may be missing.
        if let Some(sid) = sid {
            self.open.forget(&sid);
            self.open_children.forget(&sid);
        }
        if let Some(parent) = parent {
            // The earliest begin of the parent's children still open: no interval still to come starts before it.
            let earliest_open = self.open_children.get_mut(&parent).and_then(|set| {
                if let Some(sid) = sid {
                    set.retain(|&(_, child)| child != sid);
                }
                set.first().map(|&(at, _)| at)
            });
            // A parent whose begin was not read still gets its children's coverage, kept until it closes.
            let coverage = self.coverage.entry(parent).or_default();
            coverage.add(opened, closed);
            let frontier = earliest_open.map_or(closed, |at| pg_model::num::size(at).min(closed));
            coverage.freeze_before(frontier);
        }
        *self.wall_by_name.entry(name.clone()).or_default() += dur;
        let schema = self.schema;
        let agg = self.by_name.entry(name).or_default();
        agg.count += 1;
        if !nested {
            agg.dur_ms += dur;
        }
        agg.self_ms += (dur - covered).max(0.0);
        // The counts come from the file, so a corrupt one saturates rather than overflowing the sum.
        agg.items = agg.items.saturating_add(int(v, "items"));
        agg.bytes = agg.bytes.saturating_add(int(v, "bytes"));
        agg.failed = agg.failed.saturating_add(int(v, "failed"));
        let section = |key: &str| v.get(key).and_then(Value::as_object);
        if schema >= 2 || v.get("own").is_some() || v.get("rolled").is_some() {
            for (tally, t) in section("own").into_iter().flat_map(Map::iter) {
                agg.tallies.entry((tally.clone(), false)).or_default().add(t);
            }
            if !nested {
                for (tally, t) in section("rolled").into_iter().flat_map(Map::iter) {
                    agg.tallies.entry((tally.clone(), true)).or_default().add(t);
                }
                for (flow, f) in section("flows").into_iter().flat_map(Map::iter) {
                    let items = agg.flows.entry(flow.clone()).or_default();
                    *items = items.saturating_add(int(f, "items"));
                }
            }
        } else if !nested {
            for (tally, t) in section("tallies").into_iter().flat_map(Map::iter) {
                agg.tallies.entry((tally.clone(), false)).or_default().add(t);
            }
        }
    }

    /// The text of the summary.
    fn text(self) -> String {
        if self.ends == 0 {
            return "no span records\n".to_string();
        }
        let top_ms = if self.end_ms > self.start_ms { self.end_ms - self.start_ms } else { 0.0 };
        let mut rows: Vec<(String, Agg)> = self.by_name.into_iter().collect();
        rows.sort_by(|a, b| b.1.dur_ms.total_cmp(&a.1.dur_ms));

        let pid = self.pid.unwrap_or(0);
        let mut out = Text::new();
        out.line(format_args!("run (pid {pid}): {} records, wall {:.1} s", self.records, top_ms / 1e3));
        if self.repeated_begins > 0 {
            out.line(format_args!(
                "{} repeated begin records (a span number seen twice: a corrupt run file)",
                self.repeated_begins
            ));
        }
        out.line(format_args!(
            "{:<28} {:>6} {:>12} {:>12} {:>7} {:>10} {:>10} {:>12} {:>8}",
            "step", "count", "total s", "self s", "share", "items", "items/s", "bytes/s", "failed"
        ));
        for (name, agg) in &rows {
            let share = if top_ms > 0.0 { 100.0 * agg.dur_ms / top_ms } else { 0.0 };
            let secs = agg.dur_ms / 1e3;
            let per = |n: u64| if secs > 0.0 { pg_model::num::size(n) / secs } else { 0.0 };
            out.line(format_args!(
                "{:<28} {:>6} {:>12.3} {:>12.3} {:>6.1}% {:>10} {:>10.0} {:>12.0} {:>8}",
                name,
                agg.count,
                secs,
                agg.self_ms / 1e3,
                share,
                agg.items,
                per(agg.items),
                per(agg.bytes),
                agg.failed
            ));
        }
        let wall = |name: &str| self.wall_by_name.get(name).copied().unwrap_or(0.0);
        let (phase, walk) = (wall("phase.scan"), wall("scan.walk"));
        if phase > 0.0 {
            out.line(format_args!(
                "scan: {:.3} s of its phase is outside the walk loop (post-walk: pairing, missing marks, finish)",
                (phase - walk).max(0.0) / 1e3
            ));
        }
        let mut tallies = Text::new();
        for (name, agg) in &rows {
            for ((tally, rolled), t) in &agg.tallies {
                let label = if *rolled { format!("{tally} (rolled)") } else { tally.clone() };
                tallies.line(format_args!(
                    "{:<28} {:<26} {:>6} {:>10} {:>12.3} {:>12.3}",
                    name,
                    label,
                    t.count,
                    t.items,
                    t.total_ms / 1e3,
                    t.max_ms / 1e3
                ));
            }
        }
        if !tallies.is_empty() {
            out.line(format_args!(
                "{:<28} {:<26} {:>6} {:>10} {:>12} {:>12}",
                "span", "tally", "count", "items", "total s", "max s"
            ));
            out.add(format_args!("{}", tallies.as_str()));
        }
        let mut flows = Text::new();
        for (name, agg) in &rows {
            for (flow, items) in &agg.flows {
                flows.line(format_args!("{name:<28} {flow:<26} {items:>12}"));
            }
        }
        if !flows.is_empty() {
            out.line(format_args!("{:<28} {:<26} {:>12}", "span", "flow", "items"));
            out.add(format_args!("{}", flows.as_str()));
        }
        out.finish()
    }
}

/// The summary table of the run file at `path`, read as a stream; the torn last line and any line that is not a record
/// are skipped, as [`super::read::parse_lines`] skips them.
pub fn summarize_path(path: &Path) -> io::Result<String> {
    let mut summary = Summary::new();
    for_each_record(path, &mut |record| summary.add(&record))?;
    Ok(summary.text())
}

/// The summary table of a run's records, in file order. Only `begin`, `end` and `session` records count; with no `end`,
/// the text says so.
pub fn summarize_records(records: &[Value]) -> String {
    let mut summary = Summary::new();
    for record in records {
        summary.add(record);
    }
    summary.text()
}

/// A number field of a record (0 when absent).
fn num(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// A count field of a record (0 when absent).
fn int(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

/// The name of a span record: its `msg`, else its `span` path.
fn name_of(v: &Value) -> &str {
    v.get("msg").and_then(Value::as_str).or_else(|| v.get("span").and_then(Value::as_str)).unwrap_or("?")
}

/// A record's `kind`, if it has one.
fn kind(v: &Value) -> Option<&str> {
    v.get("kind").and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A closed span's record: its name, the monotonic time it closed, and its counters.
    fn end(name: &str, closed_ms: u64, dur_ms: f64, self_ms: f64, items: u64, bytes: u64, failed: u64) -> Value {
        json!({
            "kind": "end", "msg": name, "mono_ms": closed_ms, "dur_ms": dur_ms, "self_ms": self_ms,
            "items": items, "bytes": bytes, "failed": failed,
        })
    }

    /// Three spans: `pass.import` twice (the larger total), `scan.walk` once.
    fn sample() -> Vec<Value> {
        vec![
            json!({ "kind": "session", "t": 1, "fields": { "pid": 4242 } }),
            json!({ "kind": "begin", "sid": 1, "msg": "pass.import" }),
            end("pass.import", 1_000, 1_000.0, 400.0, 100, 0, 1),
            end("pass.import", 2_000, 1_000.0, 600.0, 200, 0, 0),
            end("scan.walk", 1_500, 500.0, 500.0, 0, 4_096, 0),
        ]
    }

    #[test]
    fn the_table_has_the_old_columns_in_the_old_order() {
        let text = summarize_records(&sample());
        let lines: Vec<&str> = text.lines().collect();
        let header = lines.get(1).expect("a header line");
        let names: Vec<&str> = header.split_whitespace().collect();
        assert_eq!(
            names,
            ["step", "count", "total", "s", "self", "s", "share", "items", "items/s", "bytes/s", "failed"]
        );
        let row = lines.get(2).expect("a row");
        assert_eq!(header.len(), row.len(), "the rows align under the header");
    }

    #[test]
    fn the_rows_sort_by_total_time_largest_first() {
        let text = summarize_records(&sample());
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.get(2).is_some_and(|l| l.starts_with("pass.import")), "{text}");
        assert!(lines.get(3).is_some_and(|l| l.starts_with("scan.walk")), "{text}");
    }

    /// The same spans as the old perf table's summary test gave it (its step, count, times, items, bytes, failures and
    /// share of the run's wall time): every row's cells, in the old order, from the records of the new format.
    #[test]
    fn the_rows_carry_the_old_tables_cells_in_the_old_order() {
        let text = summarize_records(&sample());
        let rows: Vec<Vec<&str>> =
            text.lines().skip(2).take(2).map(|line| line.split_whitespace().collect::<Vec<&str>>()).collect();
        let expected = [
            vec!["pass.import", "2", "2.000", "2.000", "100.0%", "300", "150", "0", "1"],
            vec!["scan.walk", "1", "0.500", "0.500", "25.0%", "0", "0", "8192", "0"],
        ];
        assert_eq!(rows, expected, "{text}");
    }

    #[test]
    fn a_row_totals_its_count_time_items_bytes_and_failures() {
        let text = summarize_records(&sample());
        let import = text.lines().find(|l| l.starts_with("pass.import")).expect("the import row");
        let fields: Vec<&str> = import.split_whitespace().collect();
        // step, count, total, self, share, items, items/s, bytes/s, failed
        assert_eq!(fields.get(1), Some(&"2"), "count");
        assert_eq!(fields.get(2), Some(&"2.000"), "total s");
        assert_eq!(fields.get(3), Some(&"2.000"), "self s: no children in the file, so self is the wall");
        assert_eq!(fields.get(4), Some(&"100.0%"), "the share of the 2 s wall");
        assert_eq!(fields.get(5), Some(&"300"), "items");
        assert_eq!(fields.get(6), Some(&"150"), "items per second");
        assert_eq!(fields.get(8), Some(&"1"), "failed");
        let walk = text.lines().find(|l| l.starts_with("scan.walk")).expect("the walk row");
        assert!(walk.contains("25.0%"), "{walk}");
        assert!(walk.contains("8192"), "4096 bytes over 0.5 s: {walk}");
    }

    #[test]
    fn the_header_names_the_wall_time_and_the_pid() {
        let text = summarize_records(&sample());
        assert!(text.starts_with("run (pid 4242): 5 records, wall 2.0 s\n"), "{text}");
    }

    #[test]
    fn only_end_records_count_and_no_end_says_so() {
        let text = summarize_records(&[json!({ "kind": "event", "msg": "x" }), json!({ "kind": "snapshot" })]);
        assert_eq!(text, "no span records\n");
    }

    #[test]
    fn tallies_come_after_the_table_under_their_own_header() {
        let mut records = sample();
        records.push(json!({
            "kind": "end", "msg": "pass.import", "mono_ms": 2_500, "dur_ms": 100.0, "self_ms": 0.0,
            "items": 0, "bytes": 0, "failed": 0,
            "tallies": { "catalog.tx.gate": { "count": 3, "items": 0, "total_ms": 40.0, "max_ms": 20.0 } },
        }));
        let text = summarize_records(&records);
        let header = text.lines().position(|l| l.starts_with("span ")).expect("the tally header");
        let last_step_row = text.lines().position(|l| l.starts_with("scan.walk")).expect("the walk row");
        assert!(header > last_step_row, "the tallies follow the step table: {text}");
        let tally = text.lines().find(|l| l.contains("catalog.tx.gate")).expect("the tally row");
        assert!(tally.contains("0.040"), "{tally}");
    }

    #[test]
    fn a_torn_file_is_summarised_from_its_whole_lines() {
        let mut bytes = Vec::new();
        for record in sample() {
            bytes.extend_from_slice(record.to_string().as_bytes());
            bytes.push(b'\n');
        }
        bytes.extend_from_slice(b"{\"kind\":\"end\",\"msg\":\"torn");
        let dir = pg_platform::testing::run_folder("pipeline_summary", "torn").expect("a scratch folder");
        let path = dir.join("run.log");
        std::fs::write(&path, &bytes).expect("the run file");
        let text = summarize_path(&path).expect("the summary");
        assert!(text.contains("pass.import"), "{text}");
        assert!(text.starts_with("run (pid 4242): 5 records"), "{text}");
    }

    /// A span's `begin` record, as the layer writes it: its number, its parent's, and the time it opened.
    fn begin(name: &str, sid: u64, parent: Option<u64>, opened_ms: u64) -> Value {
        let mut v = json!({ "kind": "begin", "msg": name, "sid": sid, "mono_ms": opened_ms });
        if let Some(parent) = parent {
            v["parent_sid"] = json!(parent);
        }
        v
    }

    /// A closed span with its number and its parent's, as the layer writes it: its wall interval is
    /// `[closed_ms - dur_ms, closed_ms]`, and `self_ms` is its busy time on its threads (summed over them).
    fn nested_end(name: &str, sid: u64, parent: Option<u64>, closed_ms: u64, dur_ms: f64, self_ms: f64) -> Value {
        let mut v = end(name, closed_ms, dur_ms, self_ms, 0, 0, 0);
        v["sid"] = json!(sid);
        if let Some(parent) = parent {
            v["parent_sid"] = json!(parent);
        }
        v
    }

    /// The step row of `name` in the summary's table, split into its cells.
    fn row_of<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
        let line = text.lines().find(|l| l.starts_with(name)).unwrap_or_else(|| panic!("the {name} row: {text}"));
        line.split_whitespace().collect()
    }

    #[test]
    fn a_parent_with_overlapping_children_on_two_threads_keeps_self_within_total() {
        // The parent runs [0, 1000] ms and its busy time across its threads is 1500 ms. Two children overlap on two
        // threads, [100, 600] and [400, 900] ms, so they cover [100, 900] of the parent's wall: self is 1000 - 800 = 200.
        let records = vec![
            begin("phase", 1, None, 0),
            begin("child.a", 2, Some(1), 100),
            begin("child.b", 3, Some(1), 400),
            nested_end("child.a", 2, Some(1), 600, 500.0, 500.0),
            nested_end("child.b", 3, Some(1), 900, 500.0, 500.0),
            nested_end("phase", 1, None, 1_000, 1_000.0, 1_500.0),
        ];
        let text = summarize_records(&records);
        let row = row_of(&text, "phase");
        assert_eq!(row.get(2), Some(&"1.000"), "total s: {text}");
        assert_eq!(row.get(3), Some(&"0.200"), "self s is the wall time not covered by children: {text}");
        assert_eq!(row.get(4), Some(&"100.0%"), "the parent is the run's whole wall: {text}");
    }

    #[test]
    fn a_single_thread_span_has_self_equal_to_total_less_its_children() {
        // The parent runs [0, 1000] ms on one thread, with children [100, 400] and [500, 600]: self is 1000 - 300 - 100.
        let records = vec![
            begin("parent", 1, None, 0),
            begin("child.a", 2, Some(1), 100),
            nested_end("child.a", 2, Some(1), 400, 300.0, 300.0),
            begin("child.b", 3, Some(1), 500),
            nested_end("child.b", 3, Some(1), 600, 100.0, 100.0),
            nested_end("parent", 1, None, 1_000, 1_000.0, 600.0),
        ];
        let text = summarize_records(&records);
        let row = row_of(&text, "parent");
        assert_eq!(row.get(2), Some(&"1.000"), "total s: {text}");
        assert_eq!(row.get(3), Some(&"0.600"), "self s: {text}");
    }

    /// The children's coverage is final once no open child began before it: a long child that closes after many short
    /// ones still counts its overlap once.
    #[test]
    fn a_long_child_open_across_short_ones_is_covered_once() {
        // The parent runs [0, 1000]; a long child [50, 950] is open while short ones [100, 200], [300, 400] close.
        let records = vec![
            begin("parent", 1, None, 0),
            begin("long", 2, Some(1), 50),
            begin("short", 3, Some(1), 100),
            nested_end("short", 3, Some(1), 200, 100.0, 100.0),
            begin("short", 4, Some(1), 300),
            nested_end("short", 4, Some(1), 400, 100.0, 100.0),
            nested_end("long", 2, Some(1), 950, 900.0, 900.0),
            nested_end("parent", 1, None, 1_000, 1_000.0, 1_000.0),
        ];
        let text = summarize_records(&records);
        assert_eq!(row_of(&text, "parent").get(3), Some(&"0.100"), "1000 - 900 covered: {text}");
    }

    #[test]
    fn a_span_nested_in_one_of_its_own_name_counts_its_wall_once() {
        // pass.import runs [0, 1000] ms, and another pass.import runs inside it on the same thread, [100, 900] ms. The
        // run's wall is 1000 ms: the name's total is its outer instance's 1000 ms, not 1800, and its share is 100%.
        let records = vec![
            begin("pass.import", 1, None, 0),
            begin("pass.import", 2, Some(1), 100),
            nested_end("pass.import", 2, Some(1), 900, 800.0, 800.0),
            nested_end("pass.import", 1, None, 1_000, 1_000.0, 0.0),
        ];
        let text = summarize_records(&records);
        let row = row_of(&text, "pass.import");
        assert_eq!(row.get(1), Some(&"2"), "both instances are counted: {text}");
        assert_eq!(row.get(2), Some(&"1.000"), "total s counts the outer instance's wall once: {text}");
        assert_eq!(row.get(3), Some(&"1.000"), "self s: the outer 200 ms and the inner 800 ms: {text}");
        assert_eq!(row.get(4), Some(&"100.0%"), "share: {text}");
    }

    /// Schema 1: a nested same-name instance's mixed tallies are left out. Schema 2: every instance's own tallies count,
    /// the rolled ones only from the outermost, and the flows too.
    #[test]
    fn nested_same_name_tallies_are_counted_once() {
        let tally = json!({ "count": 2, "items": 0, "total_ms": 10.0, "max_ms": 5.0 });
        let mut inner = nested_end("pass.import", 2, Some(1), 900, 800.0, 800.0);
        inner["tallies"] = json!({ "test.wait": tally });
        let mut outer = nested_end("pass.import", 1, None, 1_000, 1_000.0, 0.0);
        outer["tallies"] = json!({ "test.wait": tally });
        let v1 = vec![begin("pass.import", 1, None, 0), begin("pass.import", 2, Some(1), 100), inner, outer];
        let text = summarize_records(&v1);
        let row = text.lines().find(|l| l.contains("test.wait")).expect("the tally row");
        assert_eq!(row.split_whitespace().nth(2), Some("2"), "schema 1: the outer instance's only: {text}");

        let own = json!({ "count": 1, "items": 0, "total_ms": 1.0, "max_ms": 1.0, "kind": "step" });
        let mut inner = nested_end("pass.import", 2, Some(1), 900, 800.0, 800.0);
        inner["own"] = json!({ "test.list": own });
        inner["rolled"] = json!({ "test.hold": tally });
        inner["flows"] = json!({ "test.files": { "count": 1, "items": 4 } });
        let mut outer = nested_end("pass.import", 1, None, 1_000, 1_000.0, 0.0);
        outer["own"] = json!({ "test.list": own });
        outer["rolled"] = json!({ "test.hold": tally });
        outer["flows"] = json!({ "test.files": { "count": 1, "items": 4 } });
        let v2 = vec![
            json!({ "kind": "session", "fields": { "pid": 1, "schema": 2 } }),
            begin("pass.import", 1, None, 0),
            begin("pass.import", 2, Some(1), 100),
            inner,
            outer,
        ];
        let text = summarize_records(&v2);
        let own_row = text.lines().find(|l| l.contains("test.list")).expect("the own row");
        assert_eq!(own_row.split_whitespace().nth(2), Some("2"), "every instance's own: {text}");
        let rolled_row = text.lines().find(|l| l.contains("test.hold (rolled)")).expect("the rolled row");
        assert_eq!(rolled_row.split_whitespace().nth(3), Some("2"), "the outermost's rolled only: {text}");
        let flow_row = text.lines().find(|l| l.contains("test.files")).expect("the flow row");
        assert!(flow_row.trim_end().ends_with(" 4"), "the outermost's flow only: {text}");
    }
}
