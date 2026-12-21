//! The parts of `common` that the tests going on from a scanned library use (`hashes.rs`, `pass_coverage.rs`,
//! `stop_at_batch.rs`): see `mod.rs`. `scanned` needs the location, the mounts, the options, the result and the roots, so
//! those are included too.

#[path = "location.rs"]
mod location;
#[path = "mounts.rs"]
mod mounts;
#[path = "opts.rs"]
mod opts;
#[path = "result.rs"]
mod result;
#[path = "roots.rs"]
mod roots;
#[path = "scanned.rs"]
mod scanned;

pub(crate) use location::location;
pub(crate) use mounts::mounts;
pub(crate) use opts::opts;
pub(crate) use result::Result;
pub(crate) use roots::roots;
pub(crate) use scanned::scanned;
