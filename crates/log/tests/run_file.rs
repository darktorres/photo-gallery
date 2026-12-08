//! One run, end to end: the run file starts with the session record, holds the events written under the attached home, and
//! ends with the session's end. One scenario per test binary, since the pipeline's install is process-wide.

use pg_log::pipeline::{Attach, attach, install, path, read, shutdown};

#[test]
fn a_run_file_starts_with_its_session_holds_the_events_and_ends_with_session_end() {
    let home = pg_platform::testing::run_folder("pg_log_tests", "run-file").unwrap();
    install("run-file test", Attach::Now);
    attach(&home).unwrap();
    tracing::info!(target: "pg_run_file_test", marker = "a7f1", "hello from the run file");
    let run = path().expect("the run file exists once attached");
    shutdown();

    let records = read::parse_lines(&std::fs::read(&run).unwrap());
    let kinds: Vec<&str> = records.iter().filter_map(|r| r["kind"].as_str()).collect();
    assert_eq!(kinds.first(), Some(&"session"), "the session record comes first: {kinds:?}");
    assert_eq!(kinds.last(), Some(&"session_end"), "the session ends last: {kinds:?}");

    let event = records
        .iter()
        .find(|r| r["kind"] == "event" && r["fields"]["marker"] == "a7f1")
        .expect("the event written under the attached home is in the file");
    assert_eq!(event["target"], "pg_run_file_test");
    assert_eq!(event["msg"], "hello from the run file");
}
