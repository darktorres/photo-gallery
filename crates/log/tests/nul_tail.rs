//! A run file whose tail is NUL bytes: a crash can leave zeros after the last record. The readers and the run-file summary skip
//! the NUL tail and read every record before it, whether or not the tail ends in a newline. The file is written directly, so
//! no pipeline is installed here.

use std::path::{Path, PathBuf};

use pg_log::pipeline::{read, summary};
use pg_model::bytes::ByteUnits;
use serde_json::Value;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const SESSION: &str = r#"{"kind":"session","t":1,"fields":{"pid":4242}}"#;
const SNAPSHOT: &str = r#"{"kind":"snapshot","t":2,"fields":{"verdict":"progressing","interval_ms":30000}}"#;
const END: &str = r#"{"kind":"end","sid":1,"t":3,"msg":"pass.import","mono_ms":1000,"dur_ms":1000.0,"self_ms":1000.0,"items":3,"bytes":0,"failed":0}"#;

/// A run file in a folder of its own: three whole records, then `nul_tail` as the file's last bytes.
fn run_file(name: &str, nul_tail: &[u8]) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let dir = pg_platform::testing::run_folder("pg_log_tests", name)?;
    let path = dir.join("20260101-000000-000-4242.log");
    let mut bytes = Vec::new();
    for line in [SESSION, SNAPSHOT, END] {
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
    }
    bytes.extend_from_slice(nul_tail);
    std::fs::write(&path, bytes)?;
    Ok(path)
}

/// What the readers and the summary make of a run file, for [`check_read`] to assert on.
struct Read {
    records: Vec<Value>,
    tail_len: usize,
    window_len: usize,
    snapshot_t: Option<u64>,
    summary: String,
}

/// Reads a run file through the readers and the summary.
fn read_back(path: &Path) -> Result<Read, Box<dyn std::error::Error>> {
    let records = read::parse_lines(&std::fs::read(path)?);
    let tail_len = read::tail_records(path, 100, u64::MAX)?.len();
    let window_len = read::window_before(path, u64::MAX, 100, u64::MAX)?.records.len();
    let snapshot_t = read::last_snapshot(path, u64::MIB)?.and_then(|s| s.get("t").and_then(Value::as_u64));
    let summary = summary::summarize_path(path)?;
    Ok(Read { records, tail_len, window_len, snapshot_t, summary })
}

/// The readers and the summary see the three records before the NUL tail, and nothing from the tail.
fn check_read(read: &Read) {
    let kinds: Vec<&str> = read.records.iter().filter_map(|r| r["kind"].as_str()).collect();
    assert_eq!(kinds, ["session", "snapshot", "end"], "{:?}", read.records);
    assert!(read.records.iter().all(|r| r.get("text").is_none()), "a NUL line shows as text: {:?}", read.records);
    assert_eq!(read.tail_len, 3, "the tail reader keeps the three records");
    assert_eq!(read.window_len, 3, "the backward window keeps the three records");
    assert_eq!(read.snapshot_t, Some(2), "the snapshot before the tail is found");
    assert!(read.summary.starts_with("run (pid 4242): 3 records"), "{}", read.summary);
    let row = read.summary.lines().find(|line| line.starts_with("pass.import"));
    assert!(row.is_some_and(|row| row.contains("1.000")), "the span's time is read: {row:?}");
}

#[test]
fn a_nul_tail_without_a_newline_is_skipped_and_the_records_before_it_are_read() -> TestResult {
    let path = run_file("nul_tail_bare", &[0; 4096])?;
    check_read(&read_back(&path)?);
    Ok(())
}

#[test]
fn a_nul_tail_that_ends_in_a_newline_is_skipped_and_the_records_before_it_are_read() -> TestResult {
    let mut tail = vec![0u8; 512];
    tail.push(b'\n');
    let path = run_file("nul_tail_newline", &tail)?;
    check_read(&read_back(&path)?);
    Ok(())
}
