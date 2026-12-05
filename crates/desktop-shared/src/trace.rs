//! The startup stages as the QML sees them: Main.qml calls `Stages.firstFrame()` and `Stages.ready()`. The stages themselves are
//! `pg-trace`'s: this module is the bridge. `ready` is the last stage, and it emits the `startup` report (the stage times from
//! process creation, in the log).

use crate::bridges::trace_bridge::qobject;

use pg_trace::{pg_stage_first_frame, pg_stage_ready};

impl qobject::Stages {
    /// The first frame is on the screen (`Stages.firstFrame()`).
    pub fn first_frame(&self) {
        pg_stage_first_frame();
    }

    /// The window is ready (`Stages.ready()`): the last stage, which writes the `startup` report.
    pub fn ready(&self) {
        pg_stage_ready();
        pg_trace::report();
    }
}

/// Takes the trace's anchor before the first stage.
pub fn install() {
    pg_trace::install();
}
