//! A pinned run takes its reader count from the command line, and the pipeline's record of the run carries that count. The test runs
//! the built `pg-driver` binary, as a script would, and reads the run's log file under the home: a child process's records are not
//! in this test's own capture (`pg_testkit::capture`), so the file is the record. A missing home is refused unless it is created.

#![expect(clippy::unwrap_used, reason = "an integration test: a failed read or write is the test failing, and says so")]

use std::path::Path;
use std::process::Command;

use pg_testkit::RunFolder;

/// The records of a run file, one JSON object per line.
fn records_of(path: &Path) -> Vec<serde_json::Value> {
    let text = std::fs::read_to_string(path).unwrap();
    text.lines().filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok()).collect()
}

#[test]
fn a_pinned_reader_count_is_the_one_the_pipeline_reads_with() {
    let dir = pg_testkit::run_folder_with("pg_driver_tests", "pin-readers", &["home", "images"]).unwrap();
    let dir = RunFolder::new(dir);
    for name in ["a.png", "b.png", "c.png"] {
        std::fs::write(dir.join("images").join(name), pg_codec::fixtures::png_rgb(8, 8, &[0; 192]).unwrap()).unwrap();
    }
    let home = dir.join("home");
    let output = Command::new(env!("CARGO_BIN_EXE_pg-driver"))
        .arg("run")
        .arg("--home")
        .arg(&home)
        .arg("--create")
        .arg("--add")
        .arg(dir.join("images"))
        .args(["--pin-readers", "2", "--timeout", "120"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));

    // The run's log: one run file under the home's `logs` folder.
    let runs: Vec<_> = std::fs::read_dir(home.join("logs"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "log"))
        .collect();
    assert_eq!(runs.len(), 1, "one run file: {runs:?}");
    let run_file = runs.first().expect("one run file");
    let records = records_of(run_file);
    assert!(records.iter().any(|record| record["kind"] == "session_end"), "the run ended with its session end");

    let readers: Vec<u64> = records
        .iter()
        .filter(|record| record["kind"] == "event" && record["msg"] == "pipeline.report")
        .filter_map(|record| record["fields"]["readers"].as_u64())
        .collect();
    assert!(!readers.is_empty(), "the run's passes record their pipelines in {}", run_file.display());
    assert!(readers.iter().all(|&count| count == 2), "every pipeline reads with the pinned two readers: {readers:?}");
}

#[test]
fn a_missing_home_is_refused_unless_it_is_created() {
    let dir = pg_testkit::run_folder("scratch_driver", "missing-home").unwrap();
    let dir = RunFolder::new(dir);
    let home = dir.join("nowhere");
    let refused =
        Command::new(env!("CARGO_BIN_EXE_pg-driver")).arg("status").arg("--home").arg(&home).output().unwrap();
    assert!(!refused.status.success(), "a missing home is refused");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--create"), "the refusal says how to make it");
    assert!(!home.exists(), "nothing is made without --create");

    let created = Command::new(env!("CARGO_BIN_EXE_pg-driver"))
        .args(["status", "--create", "--home"])
        .arg(&home)
        .output()
        .unwrap();
    assert!(created.status.success(), "{}", String::from_utf8_lossy(&created.stderr));
    assert!(home.join("catalog").is_dir(), "with --create the home is made");
}
