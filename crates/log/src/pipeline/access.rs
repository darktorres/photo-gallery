//! What the rest of the process asks of the pipeline once it is installed: the run file's path, a wait for the records to be
//! written, the writer's queue waits, and the capture layer a test installs. `pipeline` re-exports them.

use std::time::Duration;

use tracing::Subscriber;
use tracing_subscriber::Layer;
use tracing_subscriber::registry::LookupSpan;

use super::file;
use super::install;
use super::layer;
use super::record::Record;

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
