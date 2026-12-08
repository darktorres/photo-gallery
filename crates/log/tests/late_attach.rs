//! A late attach after a detach writes one warning with the number of records dropped, and does not copy the fallback file
//! into the run file. One scenario per test binary, since the pipeline's install is process-wide.

mod common;

use pg_log::pipeline::{Attach, attach, install, path, read, shutdown};

#[test]
fn a_late_attach_after_a_detach_writes_one_dropped_count_and_does_not_copy_the_fallback() {
    let home = pg_platform::testing::run_folder("pg_log_tests", "late-attach").unwrap();
    let tag = format!("late-{}", std::process::id());
    install("late-attach test", Attach::Later);
    tracing::info!(target: "pg_late_attach_test", "quiet {tag}");
    tracing::warn!(target: "pg_late_attach_test", "loud {tag}");
    // The exit path first: the unattached buffer detaches, its warning goes to the fallback, and the count is kept.
    shutdown();
    attach(&home).unwrap();
    let run = path().expect("the run file exists once attached");
    shutdown();

    let records = read::parse_lines(&std::fs::read(&run).unwrap());
    assert_eq!(records.first().and_then(|r| r["kind"].as_str()), Some("session"), "the session comes first");
    let drops: Vec<&serde_json::Value> =
        records.iter().filter(|r| r["msg"] == "log records dropped before attach").collect();
    assert_eq!(drops.len(), 1, "one warning for the drop");
    assert!(
        drops[0]["fields"]["dropped"].as_u64().is_some_and(|n| n >= 2),
        "the count covers the two buffered records: {:?}",
        drops[0]
    );
    assert!(records.iter().all(|r| !r.to_string().contains(&tag)), "the fallback's records are not copied");
    assert_eq!(common::fallback_records_with(&format!("loud {tag}")).len(), 1, "the warning is in the fallback file");
}
