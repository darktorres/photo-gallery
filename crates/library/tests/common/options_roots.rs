//! The parts of `common` that the video test uses (`video.rs`): the options and the roots. See `mod.rs`.

#[path = "opts.rs"]
mod opts;
#[path = "roots.rs"]
mod roots;

pub(crate) use opts::opts;
pub(crate) use roots::roots;
