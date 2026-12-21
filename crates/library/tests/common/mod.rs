//! The setup the library's integration tests share. A test file that uses all of it includes this with `mod common;`. A
//! test file that uses some of it includes one of the selections beside this file (`roots_location.rs` and the like) with
//! `#[path]`, so that it compiles only the parts it names: an item a binary does not use is not compiled into it.

mod location;
mod mounts;
mod opts;
mod result;
mod roots;
mod scanned;

pub(crate) use location::location;
pub(crate) use mounts::mounts;
pub(crate) use opts::opts;
pub(crate) use result::Result;
pub(crate) use roots::roots;
pub(crate) use scanned::scanned;
