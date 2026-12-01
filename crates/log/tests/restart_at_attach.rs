//! The attach starts the background pass: a dead run in the home is marked, and its warning lands in this process's run file,
//! with no watchdog tick waited for. One scenario per test binary, since the pipeline's install is process-wide.

use pg_log::pipeline::{Attach, attach, install, path, shutdown};

#[test]
fn the_attach_starts_the_pass_that_marks_a_dead_run_and_warns_into_the_current_run_file() {
    let home = pg_testkit::run_folder("pg_log_tests", "restart-at-attach").unwrap();
    let logs = home.join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    let dead = logs.join("20200101-000000-000-1.log");
    std::fs::write(&dead, "{\"kind\":\"snapshot\",\"fields\":{\"spans\":[{\"name\":\"pass.scan\"}]}}\n").unwrap();
    std::fs::write(logs.join("20200101-000000-000-1.live"), "").unwrap();

    install("restart-at-attach test", Attach::Now);
    attach(&home).unwrap();
    let current = path().expect("the run file exists once attached");

    // Bounded poll: the pass runs on its own thread, so the warning (written after the mark) is what the poll waits for.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let warned = loop {
        let text = std::fs::read_to_string(&current).unwrap_or_default();
        if text.contains("previous run ended with these spans open") {
            break true;
        }
        if std::time::Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    shutdown();

    assert!(warned, "the attach's pass wrote its warning within 10 s, with no watchdog tick");
    let marked = std::fs::read_to_string(&dead).unwrap();
    assert_eq!(marked.matches("\"kind\":\"session_end\"").count(), 1, "the dead run is marked once");
    assert!(marked.contains("\"died\":true"), "the mark says the run died");
    let text = std::fs::read_to_string(&current).unwrap();
    assert_eq!(text.matches("previous run ended with these spans open").count(), 1, "one warning for the one dead run");
}
