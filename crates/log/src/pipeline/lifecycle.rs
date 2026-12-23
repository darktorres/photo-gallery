//! The process's entry points to the log: the install (with no stderr layer, with a given one, or with the console's), the
//! attach to a home folder, and the shutdown that ends the run. `pipeline` re-exports them, so callers use
//! `pg_log::pipeline::install` and the rest.

use std::time::Duration;

use tracing_subscriber::Layer;
use tracing_subscriber::registry::Registry;

use super::console;
use super::driver;
use super::file;
use super::install::{self, Attach};
use super::record::{Kind, Level, Record};
use super::trace;

/// The bound on the trace drain's last drain at shutdown.
const TRACE_STOP_MS: u64 = 2_000;

/// The bound on the fallback file's last writes at shutdown.
const FALLBACK_STOP_MS: u64 = 1_000;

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

/// Attaches the log to `home` (see `install::attach`). Once it has attached, the background pass starts on its own thread
/// (the retention sweeps and the restart story, `driver::start_background`), and the trace stream's drain starts and turns
/// the stream on (`trace::start`, writing `<run>.trace`). Both are started here, not in the install, so the install does
/// not depend on the driver.
pub fn attach(home: &std::path::Path) -> std::io::Result<()> {
    install::attach(home)?;
    if file::run_path().is_some() {
        driver::start_background();
        trace::start();
    }
    Ok(())
}

/// Ends the run cleanly: turns the trace stream off and lets its drain write what is left (for at most two seconds),
/// then writes the session end (see `install::shutdown`), then waits for the restart pass for at most
/// `install::SHUTDOWN_WAIT_MS` (`driver::wait_background`), so a process that exits right after this call has marked its
/// dead runs, then waits (at most two seconds) for the writer to write the pass's warnings, and last (at most one) for
/// the fallback file's lines. Every wait is bounded, so a writer that is stuck does not keep the process from exiting;
/// the fallback file then says so.
pub fn shutdown() {
    trace::stop(Duration::from_millis(TRACE_STOP_MS));
    let ended = install::shutdown();
    driver::wait_background(Duration::from_millis(install::SHUTDOWN_WAIT_MS));
    // The pass's warnings went to the writer's queue after the session end: they are written before the process exits.
    let written = install::flush(Duration::from_millis(TRACE_STOP_MS));
    if !(ended && written) {
        // The run file can't take this warning: its writer is the thing that is stuck.
        let record =
            Record::new(Kind::Event, Level::Warn, "pg_log::lifecycle", "the log did not finish writing at shutdown");
        file::write_fallback(record.into_line());
    }
    // The fallback file's lines are written by a thread of its own, which ends with the process.
    if !file::flush_fallback(Duration::from_millis(FALLBACK_STOP_MS)) {
        file::post_failure("the fallback file's last writes did not finish within the exit wait".to_string());
    }
}
