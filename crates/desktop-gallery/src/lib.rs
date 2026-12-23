//! The gallery: the grid model of the open folder's files (`gallery`), the viewer's view of the image it shows
//! (`viewport`), and the cxx-qt bridges of both (`bridges`), which make the `pg.gallery.view` QML module. The shell
//! reaches the grid model through `gallery::post`.

// The cxx-qt bridges and the state they hold, one module: cxx-qt-build takes one directory per QML module
// (src/bridges/).
pub mod bridges;
pub mod gallery;
pub mod viewport;

// The gallery's test of the key map's media codes against the gallery's own media kind (the key map is the shared
// crate's, and holds the codes as constants).
#[cfg(test)]
mod keymap_tests;
