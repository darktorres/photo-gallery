//! The cxx-qt bridge of [`crate::trace`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::trace_state::StagesRust;

/// The `Stages` QObject: the startup stages the QML marks.
#[cxx_qt::bridge]
pub mod qobject {
    extern "RustQt" {
        /// The stages only the QML sees.
        #[qobject]
        #[qml_element]
        type Stages = super::StagesRust;
    }

    unsafe extern "RustQt" {
        /// The window showed its first frame.
        #[qinvokable]
        #[cxx_name = "firstFrame"]
        fn first_frame(self: &Stages);

        /// The start is done: the list and the tree are in (GalleryPage.qml `started`, before it selects the last file
        /// and runs the test hooks).
        #[qinvokable]
        fn ready(self: &Stages);

        /// The window's heartbeat (Main.qml's one-second timer, on the GUI thread): the watchdog's pulse of the GUI
        /// thread, and the gauge `ui.lag_ms` of how late it came.
        #[qinvokable]
        fn heartbeat(self: &Stages);
    }
}
