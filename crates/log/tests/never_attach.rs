//! A log installed with `Attach::Never` makes no run file: its warnings go to the fallback file and its other records are
//! dropped. One scenario per test binary, since the pipeline's install is process-wide.

mod common;

use std::time::Duration;

use pg_log::pipeline::{Attach, flush, install, path};

#[test]
fn a_never_attached_log_sends_its_warnings_to_the_fallback_and_drops_the_rest() {
    let tag = format!("never-{}", std::process::id());
    install("never-attach test", Attach::Never);
    tracing::info!(target: "pg_never_attach_test", "quiet {tag}");
    tracing::warn!(target: "pg_never_attach_test", "loud {tag}");

    assert!(flush(Duration::from_secs(10)), "the records are written");
    assert!(path().is_none(), "no run file is made");
    assert_eq!(common::fallback_records_with(&format!("loud {tag}")).len(), 1, "the warning goes to the fallback");
    assert!(common::fallback_records_with(&format!("quiet {tag}")).is_empty(), "the info record is dropped");
}
