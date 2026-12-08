//! A panic before the attach goes to the fallback file, marked so it is not written again, and the attach does not copy it
//! into the run file. One scenario per test binary, since the pipeline's install is process-wide.

mod common;

use pg_log::pipeline::{Attach, attach, install, path, read, shutdown};

#[test]
fn a_panic_before_attach_is_in_the_fallback_once_and_not_copied_into_the_run_file() {
    let home = pg_platform::testing::run_folder("pg_log_tests", "panic-before-attach").unwrap();
    let message = format!("before attach {}", std::process::id());
    install("panic-before-attach test", Attach::Later);

    let caught = std::panic::catch_unwind(|| std::panic::panic_any(message.clone()));
    assert!(caught.is_err(), "the panic unwound to the caller");
    let early = common::fallback_records_with(&message);
    assert_eq!(early.len(), 1, "the panic is in the fallback file once");
    assert_eq!(early.first().map(|r| r["fields"]["fallback"].clone()), Some(serde_json::json!(true)));

    attach(&home).unwrap();
    let run = path().expect("the run file exists once attached");
    shutdown();
    let records = read::parse_lines(&std::fs::read(&run).unwrap());
    let copied = records.iter().any(|r| r.to_string().contains(&message));
    assert!(!copied, "the early panic is not copied into the run file");
}
