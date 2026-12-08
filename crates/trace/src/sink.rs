//! The report of the stages: the `startup` event that `report` emits once the window is ready, with each stage's
//! milliseconds since the process was created (`anchor`).

use crate::anchor::{self, since_process};
use crate::stages::{
    FIRST_FRAME, FIRST_LANE, INIT_DONE, LIBRARY_STARTED, LIST_SHOWN, MAIN, QML_LOAD, QML_LOADED, READY, ROUND_DONE,
    TREE_SHOWN,
};

/// Takes the anchor now. The desktop calls it at its entry point, before the first stage; a later call does nothing.
pub fn install() {
    anchor::take();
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
