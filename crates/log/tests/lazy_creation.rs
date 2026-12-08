//! Lazy creation: an install that may attach late makes neither the run file nor its logs folder. Both are made by the attach
//! (`<home>/logs/<start>-<pid>.log`). One scenario per test binary, since the pipeline's install is process-wide.

use pg_log::pipeline::{Attach, attach, install, path, shutdown};

#[test]
fn install_makes_no_logs_folder_and_the_attach_makes_the_run_file() {
    let home = pg_platform::testing::run_folder("pg_log_tests", "lazy-creation").unwrap();
    let logs = home.join("logs");
    install("lazy-creation test", Attach::Later);
    assert!(!logs.exists(), "the install makes no logs folder: {}", logs.display());
    assert!(path().is_none(), "the install makes no run file");
    attach(&home).unwrap();
    assert!(logs.is_dir(), "the attach makes the logs folder: {}", logs.display());
    let run = path().expect("the run file exists once attached");
    assert!(run.starts_with(&logs) && run.is_file(), "the run file is in the logs folder: {}", run.display());
    shutdown();
}
