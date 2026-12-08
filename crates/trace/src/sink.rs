//! The report of the stages: the anchor that turns each stage's instant into milliseconds since the process was created, and the
//! `startup` event that `report` emits once the window is ready. The anchor is taken at `install`, before the stages the
//! profilers measure, so the anchor's own cost is outside that window.

use std::sync::OnceLock;
use std::time::Instant;

use crate::stages::{
    FIRST_FRAME, FIRST_LANE, INIT_DONE, LIBRARY_STARTED, LIST_SHOWN, MAIN, QML_LOAD, QML_LOADED, READY, ROUND_DONE,
    TREE_SHOWN,
};

/// An instant, with the process's age in milliseconds at that same moment.
struct Anchor {
    at: Instant,
    age_ms: f64,
}

/// The anchor, taken on first use.
static ANCHOR: OnceLock<Anchor> = OnceLock::new();

/// The anchor, taken now if no one has taken it yet.
fn anchor() -> &'static Anchor {
    ANCHOR.get_or_init(|| Anchor { at: Instant::now(), age_ms: pg_platform::clock::process_age_ms() })
}

/// The milliseconds since the process was created at which a stage was first reached, or `None` if it has not been.
fn since_process(mark: &OnceLock<Instant>) -> Option<f64> {
    let instant = *mark.get()?;
    let anchor = anchor();
    let offset_ms = if instant >= anchor.at {
        instant.duration_since(anchor.at).as_secs_f64() * 1e3
    } else {
        -(anchor.at.duration_since(instant).as_secs_f64() * 1e3)
    };
    Some((anchor.age_ms + offset_ms).max(0.0))
}

/// Takes the anchor now. The desktop calls it at its entry point, before the first stage; a later call does nothing.
pub fn install() {
    let _ = anchor();
}

/// Emits the `startup` event: each stage's milliseconds since the process was created, for the stages reached so far (a
/// stage not yet reached is absent from the event). The desktop calls it once the start is done, after `pg_stage_ready`.
pub fn report() {
    tracing::info!(
        main_ms = since_process(&MAIN),
        init_done_ms = since_process(&INIT_DONE),
        qml_load_ms = since_process(&QML_LOAD),
        qml_loaded_ms = since_process(&QML_LOADED),
        first_frame_ms = since_process(&FIRST_FRAME),
        tree_shown_ms = since_process(&TREE_SHOWN),
        list_shown_ms = since_process(&LIST_SHOWN),
        ready_ms = since_process(&READY),
        round_done_ms = since_process(&ROUND_DONE),
        library_started_ms = since_process(&LIBRARY_STARTED),
        first_lane_ms = since_process(&FIRST_LANE),
        "startup"
    );
}

/// A stage was just reached for the first time (`stage` is its function's name, `mark` its instant). When the start's
/// report has been made already (`ready` was reached), the stage is not in it: it is said on its own, as the info event
/// `startup.late`, with its milliseconds since the process was created and since `ready`. The first round of the
/// library's job ending after the window was ready is the common one (`pg_stage_round_done`).
pub(crate) fn late(stage: &'static str, mark: &'static OnceLock<Instant>) {
    if std::ptr::eq(mark, &READY) {
        return;
    }
    let (Some(at), Some(ready)) = (mark.get(), READY.get()) else { return };
    let after_ready_ms = at.saturating_duration_since(*ready).as_secs_f64() * 1e3;
    tracing::info!(stage, ms = since_process(mark), after_ready_ms, "startup.late");
}
