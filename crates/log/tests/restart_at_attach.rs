//! The attach starts the background pass: a dead run in the home is marked, and its warning lands in this process's run file,
//! with no watchdog tick waited for. The shutdown waits for that pass (bounded), so a process that exits right after it has
//! marked the dead run. One scenario per process, since the pipeline's install and attach are process-wide: the shutdown
//! scenario runs in a child process of this test binary (see [`shutdown_waits_for_the_pass_so_a_quick_exit_does_not_cut_it_short`]).

use std::path::Path;
use std::process::ExitStatus;

use pg_log::pipeline::{Attach, attach, install, path, shutdown};

#[test]
fn the_attach_starts_the_pass_that_marks_a_dead_run_and_warns_into_the_current_run_file() {
    let home = pg_platform::testing::run_folder("pg_log_tests", "restart-at-attach").unwrap();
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

/// The environment variable that names the home a child process attaches to: its presence makes this test the child's
/// scenario, and its absence makes the test the parent that runs the child. The same name as
/// `pg_testkit::inputs::RESTART_CHILD_HOME`, written out here: pg-log's tests can't depend on pg-testkit, which depends on
/// pg-log (tools/boundaries.py refuses the cycle, dev edges included).
const CHILD_HOME: &str = "PG_LOG_RESTART_SHUTDOWN_HOME";

/// The shutdown waits for the pass, so a quick exit does not cut it short: a dead run is marked by the time `shutdown`
/// returns, with no poll after it. The pipeline is process-wide, so the parent prepares the dead run and runs this same test
/// in a child process, which installs, attaches and shuts down; the child's assertion is made the moment `shutdown` returns.
#[test]
fn shutdown_waits_for_the_pass_so_a_quick_exit_does_not_cut_it_short() {
    match std::env::var_os(CHILD_HOME) {
        Some(home) => {
            let text = child_shutdown(Path::new(&home)).unwrap();
            assert!(text.contains("\"died\":true"), "shutdown returned before the pass marked the dead run: {text}");
        }
        None => {
            let (status, marked) = run_in_child().unwrap();
            assert!(status.success(), "the child's scenario held: {status}");
            assert_eq!(marked.matches("\"kind\":\"session_end\"").count(), 1, "the dead run is marked once");
            assert!(marked.contains("\"died\":true"), "the mark says the run died");
        }
    }
}

/// The parent: a dead run in a fresh home, then this test again in a child process with the home named. Returns the child's
/// exit status, and the dead run's text as the child left it.
fn run_in_child() -> Result<(ExitStatus, String), Box<dyn std::error::Error>> {
    let home = pg_platform::testing::run_folder("pg_log_tests", "restart-shutdown")?;
    let logs = home.join("logs");
    std::fs::create_dir_all(&logs)?;
    let dead = logs.join("20200101-000000-000-1.log");
    std::fs::write(&dead, "{\"kind\":\"snapshot\",\"fields\":{\"spans\":[{\"name\":\"pass.scan\"}]}}\n")?;
    std::fs::write(logs.join("20200101-000000-000-1.live"), "")?;

    let status = std::process::Command::new(std::env::current_exe()?)
        .args(["--exact", "shutdown_waits_for_the_pass_so_a_quick_exit_does_not_cut_it_short", "--nocapture"])
        .env(CHILD_HOME, &home)
        .status()?;
    Ok((status, std::fs::read_to_string(&dead)?))
}

/// The child: attach starts the pass, and shutdown is called at once, with no wait for the pass. Returns the dead run's text
/// as shutdown left it.
fn child_shutdown(home: &Path) -> Result<String, Box<dyn std::error::Error>> {
    install("restart-shutdown test", Attach::Now);
    attach(home)?;
    shutdown();
    Ok(std::fs::read_to_string(home.join("logs").join("20200101-000000-000-1.log"))?)
}
