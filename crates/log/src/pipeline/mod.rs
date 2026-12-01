//! The subscriber side of the logging pipeline (`pg-log`), reached as `pg_log::pipeline`: the file layer and its filter, the
//! run file and its writer, the install and attach, the panic hook, the watchdog thread and its classifier, and the readers
//! of the run files. The emitting side (spans, pulses, tallies, gauges) is `pg-span`, and the crates that do the work emit
//! through `tracing`.
//!
//! This module holds the public surface only; each file says what it is and what it is not.

mod console;
mod driver;
mod file;
mod filter;
mod install;
mod layer;
mod panic;
mod record;

pub mod read;
pub mod summary;
pub mod watch;

pub use driver::{FreeSpace, SystemClock, VolumeSpace, WatchdogClock};
pub use file::take_write_failures;
pub use filter::set_filter;
pub use install::{Attach, session_end_died};
pub use panic::on_panic;
pub use record::{End, Kind, Level, Record};

use tracing_subscriber::Layer;
use tracing_subscriber::registry::Registry;

/// Installs the log with no stderr layer (see `install::install`). The watchdog thread starts with it, once per process.
pub fn install(about: &str, attach: Attach) {
    install::install(about, attach);
    driver::start();
}

/// Installs the log with an optional stderr layer (see `install::install_with_stderr`). The watchdog thread starts with it,
/// once per process.
pub fn install_with_stderr<L>(about: &str, attach: Attach, stderr: Option<L>)
where
    L: Layer<Registry> + Send + Sync + 'static,
{
    install::install_with_stderr(about, attach, stderr);
    driver::start();
}

/// Installs the log with the driver's console layer (see `console`): events to stderr, at `info` unless `PG_LOG` says
/// otherwise. The watchdog thread starts with it, once per process.
pub fn install_with_console(about: &str, attach: Attach) {
    install_with_stderr(about, attach, Some(console::layer()));
}

/// Attaches the log to `home` (see `install::attach`). Once it has attached, the background pass starts on its own thread:
/// the retention sweep and the restart story (`driver::start_background`). The pass is started here, not in the install,
/// so the install does not depend on the driver.
pub fn attach(home: &std::path::Path) -> std::io::Result<()> {
    install::attach(home)?;
    if file::run_path().is_some() {
        driver::start_background();
    }
    Ok(())
}

/// Ends the run cleanly (see `install::shutdown`), then waits for the restart pass for at most
/// `install::SHUTDOWN_WAIT_MS` (`driver::wait_background`), so a process that exits right after this call has marked its
/// dead runs.
pub fn shutdown() {
    install::shutdown();
    driver::wait_background(std::time::Duration::from_millis(install::SHUTDOWN_WAIT_MS));
}

/// The path of this run's log file, once it exists (after the attach), or `None` before it.
pub fn path() -> Option<std::path::PathBuf> {
    file::run_path()
}
