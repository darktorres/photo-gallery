//! A panic is recorded once in the run file, and the thread that panicked carries on. One scenario per test binary, since the
//! pipeline's install is process-wide.

use pg_log::pipeline::{Attach, attach, install, path, read, shutdown};

#[test]
fn a_panic_is_recorded_once_in_the_run_file() {
    let home = pg_platform::testing::run_folder("pg_log_tests", "panic-once").unwrap();
    let message = format!("panic once {}", std::process::id());
    install("panic-once test", Attach::Now);
    attach(&home).unwrap();
    let run = path().expect("the run file exists once attached");

    let caught = std::panic::catch_unwind(|| std::panic::panic_any(message.clone()));
    assert!(caught.is_err(), "the panic unwound to the caller");
    shutdown();

    let records = read::parse_lines(&std::fs::read(&run).unwrap());
    let panics = records
        .iter()
        .filter(|r| r["msg"] == "panic" && r["fields"]["message"].as_str() == Some(message.as_str()))
        .count();
    assert_eq!(panics, 1, "the panic is recorded once");
}
