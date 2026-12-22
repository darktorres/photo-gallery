//! The gallery: the grid model of the open folder's files (`gallery`), the viewer's view of the image it shows
//! (`viewport`), and the cxx-qt bridges of both (`bridges`), which make the `pg.gallery.view` QML module. The shell
//! reaches the grid model through `gallery::post`.

// The cxx-qt bridges and the state they hold, one module: cxx-qt-build takes one directory per QML module
// (src/bridges/). Its generated code writes `unsafe`, so the allow sits on the module, not on anything written there.
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of each bridge")]
#[expect(
    clippy::float_cmp,
    reason = "cxx-qt's generated setters compare each f64 property exactly, to skip a set that changes nothing"
)]
pub mod bridges;
pub mod gallery;
pub mod viewport;

// The gallery's test of the key map's media codes against the gallery's own media kind (the key map is the shared
// crate's, and holds the codes as constants).
#[cfg(test)]
mod keymap_tests;
