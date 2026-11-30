//! An exit with an unattached buffer keeps its warnings (they go to the fallback file) and drops the rest, and makes no run
//! file. One scenario per test binary, since the pipeline's install is process-wide.

mod common;

use pg_log::pipeline::{Attach, install, path, shutdown};

#[test]
fn an_unattached_exit_keeps_the_warnings_and_drops_the_rest() {
    let tag = format!("exit-{}", std::process::id());
    install("unattached-exit test", Attach::Later);
    tracing::info!(target: "pg_unattached_exit_test", "quiet {tag}");
    tracing::warn!(target: "pg_unattached_exit_test", "loud {tag}");
    shutdown();

    assert!(path().is_none(), "no run file is made without an attach");
    assert_eq!(common::fallback_records_with(&format!("loud {tag}")).len(), 1, "the warning is kept once");
    assert!(common::fallback_records_with(&format!("quiet {tag}")).is_empty(), "the info record is dropped");
}
