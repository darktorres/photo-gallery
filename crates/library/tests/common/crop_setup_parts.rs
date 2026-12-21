//! The parts of `common` that the crop tests with the shared crop setup use (`crop_folders.rs`, `crop_roots.rs`,
//! `crop_tags.rs`, through `crop_setup`): see `mod.rs`.

#[path = "location.rs"]
mod location;
#[path = "mounts.rs"]
mod mounts;
#[path = "opts.rs"]
mod opts;
#[path = "result.rs"]
mod result;

pub(crate) use location::location;
pub(crate) use mounts::mounts;
pub(crate) use opts::opts;
pub(crate) use result::Result;
