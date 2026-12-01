//! The summary of a run file: the table `log summary` prints, one row per span name (count, total and self seconds, share,
//! items and items per second, bytes per second, failures), sorted by total time, largest first. The tallies follow in
//! their own table.
//!
//! It reads the `end` records only: the spans that closed, with their duration, `sid` and `parent_sid`, items, bytes,
//! failures and tallies. Every other record (events, begins, snapshots, the session) is ignored. It does not read the
//! file itself beyond [`summarize_path`]'s whole-file read, does not decide verdicts (those are the watchdog's), and does
//! not print: the caller writes the returned text.
//!
//! The time columns are wall time, not thread time. A span can run on several threads at once, so its record's
//! `self_ms` (busy time summed over its threads) is not used: summed over threads it can exceed the span's own wall time.
//! The definitions:
//!
//! - `count`: every closed instance of the span name.
//! - `total s`: the sum of the wall time (creation to close) of the name's instances. An instance with an ancestor of the
//!   same name (a `parent_sid` chain reaches one) is already inside that ancestor's wall, so it adds nothing here.
//! - `self s`: for each instance, its wall time less the wall time its children cover, with the children's intervals
//!   clipped to its own and overlaps counted once. It is never below zero and never above the instance's own wall. A
//!   span whose instances do not overlap in time has self at most its total.
//! - `share`: the total over the run's wall time (the first span's creation to the last span's close). It exceeds 100%
//!   only when instances of the span overlap in time, that is, run on several threads at once, and then total and self
//!   can both exceed the wall.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use serde_json::Value;

use super::read::parse_lines;

/// One tally's totals over a span name's records.
#[derive(Default)]
struct TallyAgg {
    count: u64,
    items: u64,
    total_ms: f64,
    max_ms: f64,
}

/// What the summary keeps of one span name's records: their count, time, items, bytes, failures and tallies.
#[derive(Default)]
struct Agg {
    count: u64,
    dur_ms: f64,
    self_ms: f64,
    items: u64,
    bytes: u64,
    failed: u64,
    tallies: BTreeMap<String, TallyAgg>,
}

/// The summary table of the run file at `path`. Reads the whole file (a run file is read once for a summary); the torn
/// last line and any line that is not a record are skipped, as [`parse_lines`] skips them.
pub fn summarize_path(path: &Path) -> io::Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(summarize_records(&parse_lines(&bytes)))
}

/// The summary table of a run's records. Only `end` records count; with none, the text says so.
pub fn summarize_records(records: &[Value]) -> String {
    let ends: Vec<&Value> = records.iter().filter(|v| kind(v) == Some("end")).collect();
    if ends.is_empty() {
        return "no span records\n".to_string();
    }
    let num = |v: &Value, key: &str| v.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    let int = |v: &Value, key: &str| v.get(key).and_then(Value::as_u64).unwrap_or(0);
    // The process is the session record's (`fields.pid`), the first session the file has.
    let pid = records
        .iter()
        .filter(|v| kind(v) == Some("session"))
        .find_map(|v| v.get("fields")?.get("pid")?.as_u64())
        .unwrap_or(0);
    // The run's wall time: from the first span opened (its close less its duration) to the last one closed.
    let start = ends.iter().copied().map(|v| num(v, "mono_ms") - num(v, "dur_ms")).fold(f64::INFINITY, f64::min);
    let end = ends.iter().copied().map(|v| num(v, "mono_ms")).fold(f64::NEG_INFINITY, f64::max);
    let top_ms = if end > start { end - start } else { 0.0 };

    // The tree: each closed span's name and parent, by its number. The children's wall intervals, by their parent's number,
    // sorted by start for `covered_ms`. A span's interval is [closed - duration, closed].
    let tree: BTreeMap<u64, (&str, Option<u64>)> = ends
        .iter()
        .filter_map(|&v| Some((v.get("sid")?.as_u64()?, (name_of(v), v.get("parent_sid").and_then(Value::as_u64)))))
        .collect();
    let mut children: BTreeMap<u64, Vec<(f64, f64)>> = BTreeMap::new();
    for &v in &ends {
        if let Some(parent) = v.get("parent_sid").and_then(Value::as_u64) {
            let closed = num(v, "mono_ms");
            children.entry(parent).or_default().push((closed - num(v, "dur_ms"), closed));
        }
    }
    for spans in children.values_mut() {
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    }

    let mut by_name: BTreeMap<String, Agg> = BTreeMap::new();
    for &v in &ends {
        let agg = by_name.entry(name_of(v).to_string()).or_default();
        agg.count += 1;
        let dur = num(v, "dur_ms");
        if !has_same_name_ancestor(v, &tree) {
            agg.dur_ms += dur;
        }
        let closed = num(v, "mono_ms");
        let covered = match v.get("sid").and_then(Value::as_u64).and_then(|sid| children.get(&sid)) {
            Some(spans) => covered_ms(spans, closed - dur, closed),
            None => 0.0,
        };
        agg.self_ms += (dur - covered).max(0.0);
        // The counts come from the file, so a corrupt one saturates rather than overflowing the sum.
        agg.items = agg.items.saturating_add(int(v, "items"));
        agg.bytes = agg.bytes.saturating_add(int(v, "bytes"));
        agg.failed = agg.failed.saturating_add(int(v, "failed"));
        if let Some(tallies) = v.get("tallies").and_then(Value::as_object) {
            for (tally, t) in tallies {
                let row = agg.tallies.entry(tally.clone()).or_default();
                row.count = row.count.saturating_add(int(t, "count"));
                row.items = row.items.saturating_add(int(t, "items"));
                row.total_ms += num(t, "total_ms");
                row.max_ms = row.max_ms.max(num(t, "max_ms"));
            }
        }
    }
    let mut rows: Vec<(String, Agg)> = by_name.into_iter().collect();
    rows.sort_by(|a, b| b.1.dur_ms.total_cmp(&a.1.dur_ms));

    let mut out = format!("run (pid {pid}): {} records, wall {:.1} s\n", records.len(), top_ms / 1e3);
    out.push_str(&format!(
        "{:<28} {:>6} {:>12} {:>12} {:>7} {:>10} {:>10} {:>12} {:>8}\n",
        "step", "count", "total s", "self s", "share", "items", "items/s", "bytes/s", "failed"
    ));
    for (name, agg) in &rows {
        let share = if top_ms > 0.0 { 100.0 * agg.dur_ms / top_ms } else { 0.0 };
        let secs = agg.dur_ms / 1e3;
        let per = |n: u64| if secs > 0.0 { pg_model::num::size(n) / secs } else { 0.0 };
        out.push_str(&format!(
            "{:<28} {:>6} {:>12.3} {:>12.3} {:>6.1}% {:>10} {:>10.0} {:>12.0} {:>8}\n",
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
    let total = |name: &str| ends.iter().copied().filter(|v| name_of(v) == name).map(|v| num(v, "dur_ms")).sum::<f64>();
    let (phase, walk) = (total("phase.scan"), total("scan.walk"));
    if phase > 0.0 {
        out.push_str(&format!(
            "scan: {:.3} s of its phase is outside the walk loop (post-walk: pairing, missing marks, finish)\n",
            (phase - walk).max(0.0) / 1e3
        ));
    }
    let mut tallies = String::new();
    for (name, agg) in &rows {
        for (tally, t) in &agg.tallies {
            tallies.push_str(&format!(
                "{:<28} {:<26} {:>6} {:>10} {:>12.3} {:>12.3}\n",
                name,
                tally,
                t.count,
                t.items,
                t.total_ms / 1e3,
                t.max_ms / 1e3
            ));
        }
    }
    if !tallies.is_empty() {
        out.push_str(&format!(
            "{:<28} {:<26} {:>6} {:>10} {:>12} {:>12}\n",
            "span", "tally", "count", "items", "total s", "max s"
        ));
        out.push_str(&tallies);
    }
    out
}

/// The name of a span record: its `msg`, else its `span` path.
fn name_of(v: &Value) -> &str {
    v.get("msg").and_then(Value::as_str).or_else(|| v.get("span").and_then(Value::as_str)).unwrap_or("?")
}

/// A record's `kind`, if it has one.
fn kind(v: &Value) -> Option<&str> {
    v.get("kind").and_then(Value::as_str)
}

/// Whether the span has an ancestor of its own name: the `parent_sid` chain, through the closed spans in `tree` (number to
/// name and parent). The chain stops at a span that did not close, and is cut after as many steps as there are spans.
fn has_same_name_ancestor(v: &Value, tree: &BTreeMap<u64, (&str, Option<u64>)>) -> bool {
    let name = name_of(v);
    let parent = v.get("parent_sid").and_then(Value::as_u64);
    std::iter::successors(parent, |pid| tree.get(pid).and_then(|&(_, up)| up))
        .take(tree.len())
        .any(|pid| tree.get(&pid).is_some_and(|&(ancestor, _)| ancestor == name))
}

/// The wall time the intervals cover within `[lo, hi]`, each stretch counted once. `spans` is sorted by start, and each
/// interval is `(start, end)` in ms.
fn covered_ms(spans: &[(f64, f64)], lo: f64, hi: f64) -> f64 {
    let mut covered = 0.0;
    let mut cursor = lo;
    for &(start, end) in spans {
        let start = start.max(cursor);
        let end = end.min(hi);
        if end > start {
            covered += end - start;
            cursor = end;
        }
    }
    covered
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
            "tallies": { "catalog.tx.wait": { "count": 3, "items": 0, "total_ms": 40.0, "max_ms": 20.0 } },
        }));
        let text = summarize_records(&records);
        let header = text.lines().position(|l| l.starts_with("span ")).expect("the tally header");
        let last_step_row = text.lines().position(|l| l.starts_with("scan.walk")).expect("the walk row");
        assert!(header > last_step_row, "the tallies follow the step table: {text}");
        let tally = text.lines().find(|l| l.contains("catalog.tx.wait")).expect("the tally row");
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
        let text = summarize_records(&parse_lines(&bytes));
        assert!(text.contains("pass.import"), "{text}");
        assert!(text.starts_with("run (pid 4242): 5 records"), "{text}");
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
            nested_end("phase", 1, None, 1_000, 1_000.0, 1_500.0),
            nested_end("child.a", 2, Some(1), 600, 500.0, 500.0),
            nested_end("child.b", 3, Some(1), 900, 500.0, 500.0),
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
            nested_end("parent", 1, None, 1_000, 1_000.0, 600.0),
            nested_end("child.a", 2, Some(1), 400, 300.0, 300.0),
            nested_end("child.b", 3, Some(1), 600, 100.0, 100.0),
        ];
        let text = summarize_records(&records);
        let row = row_of(&text, "parent");
        assert_eq!(row.get(2), Some(&"1.000"), "total s: {text}");
        assert_eq!(row.get(3), Some(&"0.600"), "self s: {text}");
    }

    #[test]
    fn a_span_nested_in_one_of_its_own_name_counts_its_wall_once() {
        // pass.import runs [0, 1000] ms, and another pass.import runs inside it on the same thread, [100, 900] ms. The
        // run's wall is 1000 ms: the name's total is its outer instance's 1000 ms, not 1800, and its share is 100%.
        let records = vec![
            nested_end("pass.import", 1, None, 1_000, 1_000.0, 0.0),
            nested_end("pass.import", 2, Some(1), 900, 800.0, 800.0),
        ];
        let text = summarize_records(&records);
        let row = row_of(&text, "pass.import");
        assert_eq!(row.get(1), Some(&"2"), "both instances are counted: {text}");
        assert_eq!(row.get(2), Some(&"1.000"), "total s counts the outer instance's wall once: {text}");
        assert_eq!(row.get(3), Some(&"1.000"), "self s: the outer 200 ms and the inner 800 ms: {text}");
        assert_eq!(row.get(4), Some(&"100.0%"), "share: {text}");
    }
}
