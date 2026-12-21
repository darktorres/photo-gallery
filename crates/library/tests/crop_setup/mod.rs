//! The setup the crop tests (`crop*.rs`) share beyond `common`: the size of their letterboxed picture, and the library of
//! written files scanned, imported and with its borders found. Each crop test file includes it with `mod crop_setup;`
//! (and the parts of `common` it uses: the options, the mounts, the location and the tests' result), and the other library
//! tests do not compile it.

mod library;
mod picture;

pub(crate) use library::with_borders;
pub(crate) use picture::{BAR, H, W};
