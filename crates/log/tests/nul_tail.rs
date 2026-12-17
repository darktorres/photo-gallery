//! A run file whose tail is NUL bytes: a crash can leave zeros after the last record. The readers and the run-file summary skip
//! the NUL tail and read every record before it, whether or not the tail ends in a newline. The file is written directly, so
//! no pipeline is installed here.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "an integration test: a failed read, write or lookup is the test failing, and says so"
)]

use std::path::{Path, PathBuf};

use pg_log::pipeline::{read, summary};
use pg_model::bytes::ByteUnits;

const SESSION: &str = r#"{"kind":"session","t":1,"fields":{"pid":4242}}"#;
const SNAPSHOT: &str = r#"{"kind":"snapshot","t":2,"fields":{"verdict":"progressing","interval_ms":30000}}"#;
const END: &str = r#"{"kind":"end","sid":1,"t":3,"msg":"pass.import","mono_ms":1000,"dur_ms":1000.0,"self_ms":1000.0,"items":3,"bytes":0,"failed":0}"#;

/// A run file in a folder of its own: three whole records, then `nul_tail` as the file's last bytes.
fn run_file(name: &str, nul_tail: &[u8]) -> PathBuf {
    let dir = pg_platform::testing::run_folder("pg_log_tests", name).unwrap();
    let path = dir.join("20260101-000000-000-4242.log");
    let mut bytes = Vec::new();
    for line in [SESSION, SNAPSHOT, END] {
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
    }
    bytes.extend_from_slice(nul_tail);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// The readers and the summary see the three records before the NUL tail, and nothing from the tail.
fn assert_records_before_the_tail(path: &Path) {
    let records = read::parse_lines(&std::fs::read(path).unwrap());
    let kinds: Vec<&str> = records.iter().filter_map(|r| r["kind"].as_str()).collect();
    assert_eq!(kinds, ["session", "snapshot", "end"], "{records:?}");
    assert!(records.iter().all(|r| r.get("text").is_none()), "a NUL line shows as text: {records:?}");

    let tail = read::tail_records(path, 100, u64::MAX).unwrap();
    assert_eq!(tail.len(), 3, "the tail reader keeps the three records: {tail:?}");
    let window = read::window_before(path, u64::MAX, 100, u64::MAX).unwrap();
    assert_eq!(window.records.len(), 3, "the backward window keeps the three records: {:?}", window.records);

    let snapshot = read::last_snapshot(path, u64::MIB).unwrap().expect("the snapshot before the tail is found");
    assert_eq!(snapshot["t"], 2);

    let text = summary::summarize_path(path).unwrap();
    assert!(text.starts_with("run (pid 4242): 3 records"), "{text}");
    let row = text.lines().find(|line| line.starts_with("pass.import")).expect("the span's row");
    assert!(row.contains("1.000"), "the span's time is read: {row}");
}

#[test]
fn a_nul_tail_without_a_newline_is_skipped_and_the_records_before_it_are_read() {
    let path = run_file("nul_tail_bare", &[0; 4096]);
    assert_records_before_the_tail(&path);
}

#[test]
fn a_nul_tail_that_ends_in_a_newline_is_skipped_and_the_records_before_it_are_read() {
    let mut tail = vec![0u8; 512];
    tail.push(b'\n');
    let path = run_file("nul_tail_newline", &tail);
    assert_records_before_the_tail(&path);
}
