//! The readers `pg-driver log steps`, `log units` and `log windows` print (F14): a run file read as a stream, reduced to a
//! text. Each keeps what is bounded by its own output (the newest snapshot, the newest stack samplings, the slowest units
//! asked for, one total per unit class), never the file.
//!
//! - [`steps_report`]: the open steps of the run's newest snapshot, the oldest first, with their threads, units and
//!   items; then, per span, the time its threads spent in each step over the snapshot's interval and the time no
//!   exclusive step covered (`unaccounted`); then the newest stack samplings (`stacks` records) with their top stack and
//!   where the full one is in `<run>.stacks`.
//! - [`units_report`]: the slow units the run reported (`unit` records, one per unit that took at least its class's
//!   outlier threshold, its user's pauses left out): a total per class, then the slowest, each with its label, time, CPU,
//!   pauses and step breakdown.
//! - [`windows_report`]: a span's course over the run, one row per snapshot: its rate over the window, the process's
//!   CPU, memory and I/O, the tallies and gauges asked for, and its threads' waits. It keeps one number between rows.

use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::path::Path;

use pg_model::containers::QueueExt as _;
use pg_model::text::Text;
use serde_json::Value;

use super::read::for_each_record;

/// The stack samplings the steps report lists (the newest).
const STACKS_LISTED: usize = 16;

/// A record's `kind`, if it has one.
fn kind(record: &Value) -> Option<&str> {
    record.get("kind").and_then(Value::as_str)
}

/// A record's fields (an empty object when it has none).
fn fields(record: &Value) -> &Value {
    record.get("fields").unwrap_or(&Value::Null)
}

/// A text field of a value (empty when absent).
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// A count field of a value (0 when absent).
fn int(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

/// A number field of a value (0 when absent or null).
fn num(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// The steps report of the run file at `path`: the open steps at least `older_ms` old in its newest snapshot, the step
/// time of each span over that snapshot's interval, and the newest stack samplings.
pub fn steps_report(path: &Path, older_ms: u64) -> io::Result<String> {
    let mut snapshot: Option<Value> = None;
    let mut stacks: VecDeque<Value> = VecDeque::new();
    for_each_record(path, &mut |record| match kind(&record) {
        Some("snapshot") => snapshot = Some(record),
        Some("stacks") => stacks.push_last(record, STACKS_LISTED),
        _ => {}
    })?;
    let mut out = Text::new();
    match &snapshot {
        Some(snapshot) => write_steps(&mut out, snapshot, older_ms),
        None => out.line(format_args!("no snapshot in the run")),
    }
    if !stacks.is_empty() {
        out.line(format_args!("\nstack samples (newest last):"));
        for record in &stacks {
            let f = fields(record);
            out.line(format_args!(
                "  tid {} {} ({}): {} samples{}{}",
                int(f, "tid"),
                text(f, "name"),
                text(f, "reason"),
                int(f, "samples"),
                f.get("file")
                    .and_then(Value::as_str)
                    .map(|file| format!(", {file} at byte {}", int(f, "offset")))
                    .unwrap_or_default(),
                f.get("error").and_then(Value::as_str).map(|e| format!(", error: {e}")).unwrap_or_default(),
            ));
            if let Some(top) = f.get("top").and_then(Value::as_array).and_then(|top| top.first()) {
                out.line(format_args!("    {} x {}", int(top, "count"), text(top, "stack")));
            }
        }
    }
    Ok(out.finish())
}

/// The open steps and the span step times of one snapshot.
fn write_steps(out: &mut Text, snapshot: &Value, older_ms: u64) {
    let f = fields(snapshot);
    let empty = Vec::new();
    let threads = f.get("threads").and_then(Value::as_array).unwrap_or(&empty);
    let spans = f.get("spans").and_then(Value::as_array).unwrap_or(&empty);
    let span_name: BTreeMap<u64, &str> = spans.iter().map(|s| (int(s, "sid"), text(s, "name"))).collect();
    let mut open: Vec<(u64, String)> = Vec::new();
    for thread in threads {
        let who = match thread.get("name").and_then(Value::as_str) {
            Some(name) => format!("{name} (tid {})", int(thread, "tid")),
            None => format!("tid {}", int(thread, "tid")),
        };
        let span = thread
            .get("frames")
            .and_then(Value::as_array)
            .and_then(|frames| frames.last())
            .and_then(Value::as_u64)
            .and_then(|sid| span_name.get(&sid).copied())
            .unwrap_or("");
        for step in thread.get("steps").and_then(Value::as_array).unwrap_or(&empty) {
            let age = int(step, "age_ms");
            if age < older_ms {
                continue;
            }
            let mut line = Text::new();
            let age_s = pg_model::num::size(age) / 1000.0;
            line.add(format_args!("{age_s:>10.1} s  {:<28} {who}", text(step, "name")));
            if !span.is_empty() {
                line.add(format_args!(" in {span}"));
            }
            if let Some(unit) = step.get("unit").and_then(Value::as_str) {
                line.add(format_args!(", unit {unit}"));
            }
            if let Some(items) = step.get("items").and_then(Value::as_u64) {
                line.add(format_args!(", {items} items"));
            }
            if step.get("nested").is_some() {
                line.add(format_args!(" (nested)"));
            }
            open.push((age, line.finish()));
        }
    }
    open.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    out.line(format_args!(
        "open steps at least {} s old, in the newest snapshot ({} ms interval):",
        older_ms / 1000,
        int(f, "dt_ms")
    ));
    if open.is_empty() {
        out.line(format_args!("  none"));
    }
    for (_, line) in &open {
        out.line(format_args!("  {line}"));
    }
    let mut times = Text::new();
    for span in spans {
        let steps = span.get("steps").and_then(Value::as_object);
        let unaccounted = int(span, "unaccounted_ms");
        if steps.is_none_or(serde_json::Map::is_empty) && unaccounted == 0 {
            continue;
        }
        times.line(format_args!(
            "  {} (sid {}): active {:.1} s, unaccounted {:.1} s",
            text(span, "name"),
            int(span, "sid"),
            pg_model::num::size(int(span, "active_ms")) / 1000.0,
            pg_model::num::size(unaccounted) / 1000.0
        ));
        let mut rows: Vec<(&String, &Value)> = steps.map(|s| s.iter().collect()).unwrap_or_default();
        rows.sort_by_key(|row| std::cmp::Reverse(int(row.1, "wall_ms")));
        for (name, time) in rows {
            times.line(format_args!(
                "    {:<28} wall {:>8.1} s  cpu {:>8.1} s",
                name,
                pg_model::num::size(int(time, "wall_ms")) / 1000.0,
                num(time, "cpu_ms") / 1000.0
            ));
        }
    }
    if !times.is_empty() {
        out.line(format_args!(
            "\nthread time per step over the interval (each thread's innermost step, sampled each second):"
        ));
        out.add(format_args!("{}", times.as_str()));
    }
}

/// One slow unit, as the report lists it.
struct Slow {
    ms: f64,
    line: String,
}

/// One unit class's totals.
#[derive(Default)]
struct ClassTotal {
    count: u64,
    ms: f64,
    max_ms: f64,
}

/// The unit's text of a `unit` record's fields (`file:12`, `identity:3:77`).
fn unit_of(f: &Value) -> String {
    let kind = text(f, "unit_kind");
    if kind == "identity" {
        format!("identity:{}:{}", int(f, "unit"), int(f, "unit2"))
    } else {
        format!("{kind}:{}", int(f, "unit"))
    }
}

/// The units report of the run file at `path`: a total per unit class, then the `top` slowest units.
pub fn units_report(path: &Path, top: usize) -> io::Result<String> {
    let mut classes: BTreeMap<String, ClassTotal> = BTreeMap::new();
    let mut slowest: Vec<Slow> = Vec::new();
    let keep = top.max(1);
    for_each_record(path, &mut |record| {
        if kind(&record) != Some("unit") {
            return;
        }
        let f = fields(&record);
        let ms = num(f, "ms");
        let class = text(&record, "msg").to_string();
        let total = classes.entry(class.clone()).or_default();
        total.count += 1;
        total.ms += ms;
        total.max_ms = total.max_ms.max(ms);
        let cpu =
            f.get("cpu_ms").and_then(Value::as_f64).map_or_else(|| format!("{:>9}", "-"), |c| format!("{c:>9.1}"));
        // A unit's time leaves out the user's pauses inside it (F21); they are named apart, when there were any.
        let paused = num(f, "paused_ms");
        let paused = if paused > 0.0 { format!(" (paused {:.1} s more)", paused / 1000.0) } else { String::new() };
        let line = format!(
            "{:>10.1} {cpu}  {:<24} {:<24} {}{paused}  [{}]",
            ms,
            class,
            unit_of(f),
            text(f, "label"),
            text(f, "steps")
        );
        slowest.push(Slow { ms, line });
        // Trimmed when it doubles, so the list holds at most twice the units asked for.
        if slowest.len() >= keep.saturating_mul(2) {
            slowest.sort_by(|a, b| b.ms.total_cmp(&a.ms));
            slowest.truncate(keep);
        }
    })?;
    slowest.sort_by(|a, b| b.ms.total_cmp(&a.ms));
    slowest.truncate(keep);
    if classes.is_empty() {
        return Ok("no slow units in the run\n".to_string());
    }
    let mut out = Text::new();
    out.line(format_args!("{:<32} {:>8} {:>12} {:>12}", "unit class", "slow", "total s", "max s"));
    for (class, total) in &classes {
        out.line(format_args!(
            "{class:<32} {:>8} {:>12.3} {:>12.3}",
            total.count,
            total.ms / 1000.0,
            total.max_ms / 1000.0
        ));
    }
    out.line(format_args!("\n{:>10} {:>9}  {:<24} {:<24} label  [steps]", "ms", "cpu ms", "class", "unit"));
    for slow in &slowest {
        out.line(format_args!("{}", slow.line));
    }
    Ok(out.finish())
}

/// The windows report of the run file at `path`: one row per snapshot in which a span named `span` was open, its
/// window's figures. Each row has the window's end on the app's clock, the span's items and their rate over the window
/// (its items are a running total, so the rate is the difference over the window's length), the process's CPU cores
/// and private memory, its I/O over the window, and the span's threads' active time in the window with the part no
/// exclusive step covered (`unaccounted`). Then each of `tallies` over the window: a step's or a nested
/// tally's seconds, or a flow's items (a snapshot's tallies are the window's own). Then each of `gauges` as the snapshot
/// read it. Last, the reasons the span's waiting threads gave, with how many gave each. Spans of the same name in one
/// snapshot (two lanes' walks) are summed. A window with no such span is left out.
pub fn windows_report(path: &Path, span: &str, tallies: &[String], gauges: &[String]) -> io::Result<String> {
    let mut out = Text::new();
    out.add(format_args!(
        "{:>8} {:>6} {:>12} {:>8} {:>6} {:>7} {:>7} {:>8} {:>8}",
        "t s", "dt s", "items", "rate/s", "cores", "priv MB", "io MB", "active s", "unacct s"
    ));
    for name in tallies.iter().chain(gauges) {
        out.add(format_args!(" {:>w$}", name, w = name.len().max(9)));
    }
    out.line(format_args!("  waits"));
    let mut last_items: Option<u64> = None;
    let mut rows = 0;
    for_each_record(path, &mut |record| {
        if kind(&record) != Some("snapshot") {
            return;
        }
        let f = fields(&record);
        let empty = Vec::new();
        let spans = f.get("spans").and_then(Value::as_array).unwrap_or(&empty);
        let ours: Vec<&Value> = spans.iter().filter(|s| text(s, "name") == span).collect();
        if ours.is_empty() {
            return;
        }
        let dt_s = num(f, "dt_ms") / 1000.0;
        let items: u64 = ours.iter().map(|s| int(s, "items")).sum();
        let rate = match last_items {
            Some(before) if dt_s > 0.0 => pg_model::num::size(items.saturating_sub(before)) / dt_s,
            _ => 0.0,
        };
        last_items = Some(items);
        let process = f.get("process").unwrap_or(&Value::Null);
        let mb = |bytes: u64| pg_model::num::size(bytes) / 1_000_000.0;
        // The span's threads' active time in the window, and the part of it no exclusive step covered.
        let active_s: f64 = ours.iter().map(|s| num(s, "active_ms")).sum::<f64>() / 1000.0;
        let unaccounted_s: f64 = ours.iter().map(|s| num(s, "unaccounted_ms")).sum::<f64>() / 1000.0;
        out.add(format_args!(
            "{:>8.1} {:>6.1} {:>12} {:>8.0} {:>6.2} {:>7.0} {:>7.0} {:>8.1} {:>8.1}",
            num(&record, "mono_ms") / 1000.0,
            dt_s,
            items,
            rate,
            num(process, "cpu_cores"),
            mb(int(process, "private_bytes")),
            mb(int(process, "io_delta")),
            active_s,
            unaccounted_s,
        ));
        for name in tallies {
            let mut value = 0.0;
            for s in &ours {
                let Some(tally) = s.get("tallies").and_then(|t| t.get(name)) else { continue };
                value += if text(tally, "kind") == "flow" {
                    pg_model::num::size(int(tally, "items"))
                } else {
                    num(tally, "total_ms") / 1000.0
                };
            }
            out.add(format_args!(" {:>w$.1}", value, w = name.len().max(9)));
        }
        let read = f.get("gauges").unwrap_or(&Value::Null);
        for name in gauges {
            out.add(format_args!(" {:>w$.0}", num(read, name), w = name.len().max(9)));
        }
        // The reasons this span's threads waited for, as the snapshot found them.
        let sids: Vec<u64> = ours.iter().map(|s| int(s, "sid")).collect();
        let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
        for thread in f.get("threads").and_then(Value::as_array).unwrap_or(&empty) {
            let inside = thread
                .get("frames")
                .and_then(Value::as_array)
                .is_some_and(|frames| frames.iter().filter_map(Value::as_u64).any(|sid| sids.contains(&sid)));
            if !inside {
                continue;
            }
            let reason = text(thread, "reason");
            let wait = text(thread, "wait");
            let said = if reason.is_empty() { wait } else { reason };
            if !said.is_empty() {
                *reasons.entry(said.to_string()).or_default() += 1;
            }
        }
        let waits: Vec<String> = reasons.iter().map(|(reason, n)| format!("{reason} x{n}")).collect();
        out.line(format_args!("  {}", waits.join(", ")));
        rows += 1;
    })?;
    if rows == 0 {
        return Ok(format!("no snapshot has a span named {span}\n"));
    }
    Ok(out.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch run file with the given lines.
    fn run(name: &str, lines: &[&str]) -> std::path::PathBuf {
        let dir = pg_platform::testing::run_folder("pipeline_reports", name).expect("a scratch folder");
        let path = dir.join("run.log");
        let mut text = String::new();
        for line in lines {
            text.push_str(line);
            text.push('\n');
        }
        std::fs::write(&path, text).expect("the run file");
        path
    }

    #[test]
    fn the_steps_report_lists_the_old_open_steps_oldest_first_and_the_step_times() {
        let path = run(
            "steps",
            &[
                r#"{"kind":"snapshot","fields":{"dt_ms":1,"threads":[]}}"#,
                r#"{"kind":"snapshot","fields":{"dt_ms":30000,"threads":[{"tid":7,"name":"lane-1-scan","frames":[3],"steps":[{"name":"scan.list","age_ms":90000,"items":12},{"name":"scan.hash","age_ms":500}]},{"tid":8,"steps":[{"name":"scan.relist","age_ms":200000,"unit":"folder:5"}]}],"spans":[{"sid":3,"name":"pass.scan","active_ms":60000,"unaccounted_ms":1500,"steps":{"scan.list":{"wall_ms":40000,"cpu_ms":12000.5}}}]}}"#,
                r#"{"kind":"stacks","fields":{"tid":8,"reason":"step scan.relist open for 61 s","samples":20,"file":"run.stacks","offset":0,"top":[{"count":20,"stack":"a;b"}]}}"#,
            ],
        );
        let text = steps_report(&path, 60_000).expect("the report");
        let relist = text.find("scan.relist").expect("the oldest step");
        let list = text.find("scan.list").expect("the minute-old step");
        assert!(relist < list, "oldest first: {text}");
        assert!(!text.contains("scan.hash"), "a young step is left out: {text}");
        assert!(text.contains("lane-1-scan (tid 7) in pass.scan, 12 items"), "{text}");
        assert!(text.contains("unaccounted 1.5 s"), "{text}");
        assert!(text.contains("20 x a;b"), "{text}");
    }

    #[test]
    fn the_units_report_totals_the_classes_and_lists_the_slowest() {
        let unit = |ms: u32, id: u32| {
            format!(
                r#"{{"kind":"unit","msg":"scan.folder.slow","fields":{{"unit_kind":"folder","unit":{id},"unit2":0,"label":"D:/p/{id}","ms":{ms}.0,"cpu_ms":null,"steps":"scan.list=1.0"}}}}"#
            )
        };
        let lines: Vec<String> = (1..=10).map(|i| unit(i * 1000, i)).collect();
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let path = run("units", &refs);
        let text = units_report(&path, 3).expect("the report");
        assert!(text.contains("scan.folder.slow"), "{text}");
        let listed: Vec<&str> = text.lines().filter(|l| l.contains("folder:")).collect();
        assert_eq!(listed.len(), 3, "{text}");
        assert!(listed[0].contains("folder:10") && listed[2].contains("folder:8"), "the slowest first: {text}");
        assert!(text.lines().any(|l| l.starts_with("scan.folder.slow") && l.contains(" 10 ")), "{text}");
        assert!(!text.contains("paused"), "no pause named where there was none: {text}");
    }

    /// A slow unit the user paused in names its pauses apart from its time (F21).
    #[test]
    fn the_units_report_names_a_units_pauses_apart() {
        let path = run(
            "units-paused",
            &[
                r#"{"kind":"unit","msg":"scan.folder.slow","fields":{"unit_kind":"folder","unit":7,"unit2":0,"label":"D:/p/7","ms":1500.0,"cpu_ms":null,"paused_ms":232700.0,"steps":"scan.relist=1400.0"}}"#,
            ],
        );
        let text = units_report(&path, 3).expect("the report");
        let line = text.lines().find(|l| l.contains("folder:7")).expect("the unit's line");
        assert!(line.trim_start().starts_with("1500.0") && line.contains("(paused 232.7 s more)"), "{line}");
    }

    /// A window's row has the span's rate over the window (its items a running total), its tallies as the window's own
    /// (a step's seconds, a flow's items), the gauges read, and its threads' reasons; a snapshot without the span is no
    /// row.
    #[test]
    fn the_windows_report_gives_each_window_its_rate_tallies_gauges_and_waits() {
        let path = run(
            "windows",
            &[
                r#"{"kind":"snapshot","mono_ms":1000,"fields":{"dt_ms":1000,"spans":[],"threads":[]}}"#,
                r#"{"kind":"snapshot","mono_ms":31000,"fields":{"dt_ms":30000,"process":{"cpu_cores":0.5,"private_bytes":300000000,"io_delta":2000000},"gauges":{"scan.pool_held":1200},"spans":[{"sid":9,"name":"scan.walk","items":1000,"active_ms":29000,"unaccounted_ms":1500,"tallies":{"scan.wait_listing":{"kind":"step","count":4,"total_ms":12000.0},"scan.files":{"kind":"flow","count":2,"items":1000}}}],"threads":[{"tid":1,"frames":[9],"wait":"idle","reason":"walk paused"},{"tid":2,"frames":[9],"wait":"idle","reason":"walk paused"},{"tid":3,"frames":[4],"wait":"idle","reason":"wake"}]}}"#,
                r#"{"kind":"snapshot","mono_ms":61000,"fields":{"dt_ms":30000,"process":{"cpu_cores":1.0},"spans":[{"sid":9,"name":"scan.walk","items":61000,"tallies":{"scan.wait_listing":{"kind":"step","count":1,"total_ms":3000.0}}}],"threads":[]}}"#,
            ],
        );
        let tallies = vec!["scan.wait_listing".to_string(), "scan.files".to_string()];
        let text = windows_report(&path, "scan.walk", &tallies, &["scan.pool_held".to_string()]).expect("the report");
        let rows: Vec<&str> = text.lines().skip(1).collect();
        assert_eq!(rows.len(), 2, "the snapshot without the span is no row: {text}");
        let first: Vec<&str> = rows[0].split_whitespace().collect();
        assert_eq!(&first[..4], ["31.0", "30.0", "1000", "0"], "no rate before a window to take it from: {text}");
        assert_eq!(&first[7..9], ["29.0", "1.5"], "the span's active time and the part no step covered: {text}");
        assert_eq!(&first[9..12], ["12.0", "1000.0", "1200"], "a step's seconds, a flow's items, a gauge: {text}");
        assert!(rows[0].ends_with("walk paused x2"), "the span's threads' reasons, not another's: {text}");
        let second: Vec<&str> = rows[1].split_whitespace().collect();
        assert_eq!((second[3], second[9]), ("2000", "3.0"), "60,000 items over 30 s: {text}");
    }
}
