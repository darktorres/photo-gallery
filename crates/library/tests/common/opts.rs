//! The options the tests' passes run with.

use pg_jobs::pipeline::Options;
use pg_platform::priority::Priority;

/// The options the tests' passes run with: normal priority.
pub(crate) fn opts() -> Options {
    Options::new(Priority::Normal)
}
