//! The readers `pg-driver log steps` and `pg-driver log units` print (F14): a run file read as a stream, reduced to a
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

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::io;
use std::path::Path;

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
        Some("stacks") => {
            stacks.push_back(record);
            if stacks.len() > STACKS_LISTED {
                let _ = stacks.pop_front();
            }
        }
        _ => {}
    })?;
    let mut out = String::new();
    match &snapshot {
        Some(snapshot) => write_steps(&mut out, snapshot, older_ms),
        None => out.push_str("no snapshot in the run\n"),
    }
    if !stacks.is_empty() {
        out.push_str("\nstack samples (newest last):\n");
        for record in &stacks {
            let f = fields(record);
            let _ = writeln!(
                out,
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
            );
            if let Some(top) = f.get("top").and_then(Value::as_array).and_then(|top| top.first()) {
                let _ = writeln!(out, "    {} x {}", int(top, "count"), text(top, "stack"));
            }
        }
    }
    Ok(out)
}

/// The open steps and the span step times of one snapshot.
fn write_steps(out: &mut String, snapshot: &Value, older_ms: u64) {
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
            let mut line = format!("{:>10.1} s  {:<28} {who}", pg_model::num::size(age) / 1000.0, text(step, "name"));
            if !span.is_empty() {
                let _ = write!(line, " in {span}");
            }
            if let Some(unit) = step.get("unit").and_then(Value::as_str) {
                let _ = write!(line, ", unit {unit}");
            }
            if let Some(items) = step.get("items").and_then(Value::as_u64) {
                let _ = write!(line, ", {items} items");
            }
            if step.get("nested").is_some() {
                line.push_str(" (nested)");
            }
            open.push((age, line));
        }
    }
    open.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    let _ = writeln!(
        out,
        "open steps at least {} s old, in the newest snapshot ({} ms interval):",
        older_ms / 1000,
        int(f, "dt_ms")
    );
    if open.is_empty() {
        out.push_str("  none\n");
    }
    for (_, line) in &open {
        let _ = writeln!(out, "  {line}");
    }
    let mut times = String::new();
    for span in spans {
        let steps = span.get("steps").and_then(Value::as_object);
        let unaccounted = int(span, "unaccounted_ms");
        if steps.is_none_or(serde_json::Map::is_empty) && unaccounted == 0 {
            continue;
        }
        let _ = writeln!(
            times,
            "  {} (sid {}): active {:.1} s, unaccounted {:.1} s",
            text(span, "name"),
            int(span, "sid"),
            pg_model::num::size(int(span, "active_ms")) / 1000.0,
            pg_model::num::size(unaccounted) / 1000.0
        );
        let mut rows: Vec<(&String, &Value)> = steps.map(|s| s.iter().collect()).unwrap_or_default();
        rows.sort_by_key(|row| std::cmp::Reverse(int(row.1, "wall_ms")));
        for (name, time) in rows {
            let _ = writeln!(
                times,
                "    {:<28} wall {:>8.1} s  cpu {:>8.1} s",
                name,
                pg_model::num::size(int(time, "wall_ms")) / 1000.0,
                num(time, "cpu_ms") / 1000.0
            );
        }
    }
    if !times.is_empty() {
        out.push_str("\nthread time per step over the interval (each thread's innermost step, sampled each second):\n");
        out.push_str(&times);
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
    let mut out = format!("{:<32} {:>8} {:>12} {:>12}\n", "unit class", "slow", "total s", "max s");
    for (class, total) in &classes {
        let _ =
            writeln!(out, "{class:<32} {:>8} {:>12.3} {:>12.3}", total.count, total.ms / 1000.0, total.max_ms / 1000.0);
    }
    let _ = writeln!(out, "\n{:>10} {:>9}  {:<24} {:<24} label  [steps]", "ms", "cpu ms", "class", "unit");
    for slow in &slowest {
        out.push_str(&slow.line);
        out.push('\n');
    }
    Ok(out)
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
}
