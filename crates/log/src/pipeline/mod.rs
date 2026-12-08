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
pub mod reports;
pub mod stacks;
pub mod summary;
pub mod trace;
pub mod watch;

pub use driver::{FreeSpace, SystemClock, VolumeSpace, WatchdogClock};
pub use file::take_write_failures;
pub use filter::set_filter;
pub use install::{Attach, session_end_died};
pub use panic::on_panic;
pub use record::{End, Kind, Level, Record, SCHEMA, parse_unit, unit_text};

use std::time::Duration;

use tracing::Subscriber;
use tracing_subscriber::Layer;
use tracing_subscriber::registry::{LookupSpan, Registry};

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

/// The bound on the trace drain's last drain at shutdown.
const TRACE_STOP_MS: u64 = 2_000;

/// Ends the run cleanly: turns the trace stream off and lets its drain write what is left (for at most two seconds), then
/// writes the session end (see `install::shutdown`), then waits for the restart pass for at most
/// `install::SHUTDOWN_WAIT_MS` (`driver::wait_background`), so a process that exits right after this call has marked its
/// dead runs, and last waits (at most two seconds) for the writer to write the pass's warnings.
pub fn shutdown() {
    trace::stop(Duration::from_millis(TRACE_STOP_MS));
    install::shutdown();
    driver::wait_background(std::time::Duration::from_millis(install::SHUTDOWN_WAIT_MS));
    // The pass's warnings went to the writer's queue after the session end: they are written before the process exits.
    let _ = install::flush(Duration::from_millis(TRACE_STOP_MS));
}

/// The path of this run's log file, once it exists (after the attach), or `None` before it.
pub fn path() -> Option<std::path::PathBuf> {
    file::run_path()
}

/// Waits until the records submitted so far are written to the run file by the writer thread, for at most `bound`.
/// Returns whether they are. For a reader of the run file in the same process (a test).
pub fn flush(bound: Duration) -> bool {
    install::flush(bound)
}

/// How many times an emitter has waited for room in the writer's queue since the process started (the queue never drops
/// a record: a full queue makes its emitter wait).
pub fn queue_waits() -> u64 {
    file::queue_waits()
}

/// The real file layer for a test capture (`pg_testkit::capture_records`): the layer the install uses, with its records
/// handed to `route` instead of the run file, and the pulses' exit hook set as the install sets it. The route is set once
/// per process (a later call keeps the first route); the caller installs the layer on its own subscriber.
pub fn capture_layer<S>(route: fn(Record)) -> impl Layer<S> + Send + Sync + 'static
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    layer::capture_layer(route)
}
