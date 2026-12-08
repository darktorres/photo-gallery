//! The stage functions: each is exported by name (`no_mangle`), so a stage's symbol is findable in a dump. Their lint is
//! allowed on the module, because a lint on a macro call is reported at the call.

#![expect(unsafe_code, reason = "the stage functions are exported by name (`no_mangle`) for a dump to find")]

use std::sync::OnceLock;
use std::time::Instant;

/// Records that a stage was reached, keeping the first instant only. Costs one `Instant` and no I/O. The report (`sink`)
/// reads the marks back; a stage that is never reached has none. `true` when this call reached it first.
pub(crate) fn first_reached(mark: &OnceLock<Instant>) -> bool {
    mark.set(Instant::now()).is_ok()
}

/// A stage was just reached for the first time (`stage` is its function's name, `mark` its instant). When the start's
/// report has been made already (`ready` was reached), the stage is not in it: it is said on its own, as the info event
/// `startup.late`, with its milliseconds since the process was created and since `ready`. The first round of the
/// library's job ending after the window was ready is the common one (`pg_stage_round_done`).
fn late(stage: &'static str, mark: &'static OnceLock<Instant>) {
    if std::ptr::eq(mark, &READY) {
        return;
    }
    let (Some(at), Some(ready)) = (mark.get(), READY.get()) else { return };
    let after_ready_ms = at.saturating_duration_since(*ready).as_secs_f64() * 1e3;
    tracing::info!(stage, ms = crate::anchor::since_process(mark), after_ready_ms, "startup.late");
}

/// Each stage is a function with its own mark, the instant it was first reached. Each body names its mark, so no two are
/// identical and the linker can't fold them into one function. A stage first reached after the start's report (`ready`)
/// is not in the `startup` event: it is a `startup.late` event of its own (`late`).
macro_rules! stages {
    ($($(#[$doc:meta])* $name:ident => $mark:ident),* $(,)?) => {
        $(
            /// When the stage was first reached: set by the first call of its function, and by no later one.
            pub(crate) static $mark: OnceLock<Instant> = OnceLock::new();
        )*
        $(
            $(#[$doc])*
            #[unsafe(no_mangle)]
            #[inline(never)]
            pub extern "C" fn $name() {
                if first_reached(&$mark) {
                    late(stringify!($name), &$mark);
                }
            }
        )*
    };
}

stages! {
    /// `main` runs (the DLLs are loaded).
    pg_stage_main => MAIN,
    /// The catalog and the thumbnail cache are open.
    pg_stage_init_done => INIT_DONE,
    /// The QML engine starts loading the window.
    pg_stage_qml_load => QML_LOAD,
    /// It has (the window is up, not yet painted).
    pg_stage_qml_loaded => QML_LOADED,
    /// The first frame is on screen.
    pg_stage_first_frame => FIRST_FRAME,
    /// A folder tree is shown (the first one is the start's).
    pg_stage_tree_shown => TREE_SHOWN,
    /// A grid list is shown (the first one is the start's).
    pg_stage_list_shown => LIST_SHOWN,
    /// The start is done.
    pg_stage_ready => READY,
    /// The library's background job finished a round (on its thread; the first is the start's import check and
    /// thumbnail pass).
    pg_stage_round_done => ROUND_DONE,
    /// The library has started (its keys, its parks, its services and writer; the window takes its changes from here).
    pg_stage_library_started => LIBRARY_STARTED,
    /// The window first saw a lane of the library's job (the coordinator had probed the roots and made one).
    pg_stage_first_lane => FIRST_LANE,
}
