//! The parts of `common` that the crop test and the writeback tests use (`crop.rs`, `writeback.rs`): the roots and the
//! location, with what they need. See `mod.rs`.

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

pub(crate) use location::location;
pub(crate) use mounts::mounts;
pub(crate) use opts::opts;
pub(crate) use result::Result;
pub(crate) use roots::roots;
