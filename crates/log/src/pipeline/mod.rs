//! The subscriber side of the logging pipeline (`pg-log`), reached as `pg_log::pipeline`: the file layer and its filter, the
//! run file and its writer, the install and attach, the panic hook, the watchdog thread and its classifier, and the readers
//! of the run files. The emitting side (spans, pulses, tallies, gauges) is `pg-span`, and the crates that do the work emit
//! through `tracing`.
//!
//! This module holds the public surface only; each file says what it is and what it is not.

mod access;
mod console;
mod driver;
mod file;
mod filter;
mod install;
mod layer;
mod lifecycle;
mod panic;
mod record;

pub mod read;
pub mod reports;
pub mod stacks;
pub mod summary;
pub mod trace;
pub mod watch;

pub use access::{capture_layer, flush, path, queue_waits};
pub use driver::{FreeSpace, SystemClock, VolumeSpace, WatchdogClock};
pub use file::take_write_failures;
pub use filter::set_filter;
pub use install::{Attach, session_end_died};
pub use lifecycle::{attach, install, install_with_console, install_with_stderr, shutdown};
pub use panic::on_panic;
pub use record::{End, Kind, Level, Record, SCHEMA, parse_unit, unit_text};
