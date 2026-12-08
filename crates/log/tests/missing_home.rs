//! A home that is missing is never fabricated: attaching to it fails, and no run folder or file is made under it. One scenario
//! per test binary, since the pipeline's install is process-wide.

use pg_log::pipeline::{Attach, attach, install, path};

#[test]
fn attaching_to_a_missing_home_fails_and_makes_nothing() {
    let scratch = pg_platform::testing::run_folder("pg_log_tests", "missing-home").unwrap();
    let home = scratch.join("not-made-yet");
    install("missing-home test", Attach::Later);
    assert!(attach(&home).is_err(), "a home that is not a folder cannot take the run file");
    assert!(!home.exists(), "the home is not created by the attach");
    assert!(path().is_none(), "no run file exists for a home that was never there");
}
