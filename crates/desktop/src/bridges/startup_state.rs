//! The state of the `Startup` QObject: the bridge's backing struct.

use cxx_qt_lib::QString;

/// What the window shows of the app's open (see `startup_bridge.rs` for each property).
pub struct StartupRust {
    pub(crate) opened: bool,
    pub(crate) failed: bool,
    pub(crate) reason: QString,
    pub(crate) closing: bool,
    pub(crate) step: QString,
    pub(crate) count: QString,
    pub(crate) fraction: f64,
    pub(crate) elapsed: i32,
    pub(crate) folder_url: QString,
    pub(crate) posed: bool,
}
