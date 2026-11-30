//! The summary of a run file: the table `log summary` prints, one row per span name (count, total and self seconds, share,
//! items and items per second, bytes per second, failures), sorted by total time, largest first. The tallies follow in
//! their own table.
//!
//! It reads the `end` records only: the spans that closed, with their duration, self time, items, bytes, failures and
//! tallies. Every other record (events, begins, snapshots, the session) is ignored. It does not read the file itself
//! beyond [`summarize_path`]'s whole-file read, does not decide verdicts (those are the watchdog's), and does not
//! print: the caller writes the returned text.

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

    let mut by_name: BTreeMap<String, Agg> = BTreeMap::new();
    for &v in &ends {
        let agg = by_name.entry(name_of(v).to_string()).or_default();
        agg.count += 1;
        agg.dur_ms += num(v, "dur_ms");
        agg.self_ms += num(v, "self_ms");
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
            vec!["pass.import", "2", "2.000", "1.000", "100.0%", "300", "150", "0", "1"],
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
        assert_eq!(fields.get(3), Some(&"1.000"), "self s");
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
}
