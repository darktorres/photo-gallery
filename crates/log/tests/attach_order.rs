//! The run file's first record is its session record, and the records buffered before the attach follow it, each with its
//! own time and in the order they were made. One scenario per test binary, since the pipeline's install is process-wide.

use pg_log::pipeline::{Attach, attach, install, path, read, shutdown};

#[test]
fn the_session_record_is_first_and_the_buffered_records_follow_in_their_order() {
    let home = pg_platform::testing::run_folder("pg_log_tests", "attach-order").unwrap();
    install("attach-order test", Attach::Later);
    tracing::info!(target: "pg_attach_order_test", marker = "first", "buffered first");
    tracing::info!(target: "pg_attach_order_test", marker = "second", "buffered second");
    attach(&home).unwrap();
    let run = path().expect("the run file exists once attached");
    shutdown();

    let records = read::parse_lines(&std::fs::read(&run).unwrap());
    assert_eq!(records.first().and_then(|r| r["kind"].as_str()), Some("session"), "the session comes first");
    let markers: Vec<&str> = records
        .iter()
        .filter(|r| r["target"] == "pg_attach_order_test")
        .filter_map(|r| r["fields"]["marker"].as_str())
        .collect();
    assert_eq!(markers, ["first", "second"], "the buffered records follow the session, in order");
}
