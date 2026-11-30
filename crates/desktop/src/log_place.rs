//! Where the log is: the data folder the run's file goes under (set once, at the start), and the place a message names for the
//! log (the run's file once it exists, else the folder). A leaf: the window's start sets the folder, and the messages read it
//! without naming the window's root, so the panic and alert code do not depend on it.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The data folder, set once at the start.
static HOME: OnceLock<PathBuf> = OnceLock::new();

/// Sets the data folder. Once: a later call does nothing.
pub(crate) fn set_home(home: &Path) {
    let _ = HOME.set(home.to_path_buf());
}

/// The data folder, once it is set.
pub(crate) fn home() -> Option<&'static Path> {
    HOME.get().map(PathBuf::as_path)
}

/// Where the log is, for a message to name: the run's file, or the data folder while the log has no file yet.
pub(crate) fn log_location() -> String {
    pg_log::pipeline::path()
        .or_else(|| home().map(Path::to_path_buf))
        .map(|path| path.display().to_string())
        .unwrap_or_default()
}
