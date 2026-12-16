//! The desktop's shared plumbing: the window's command line, controller, key map, folder pickers, screenshot hook, settings,
//! startup trace, and the words QML shows that Rust makes. Its cxx-qt bridges are in [`bridges`]. The shared QML (the
//! `pg.gallery` module: the dialogs, the panels, the wheel, the theme and the global shortcuts) is in this crate's `qml`
//! folder; the area crates (gallery, search, library, media) and the App name it and add their own.

// The cxx-qt and cxx bridges and the state they hold, one module: cxx-qt-build takes one directory per QML module
// (src/bridges/). Its generated code writes `unsafe` on every item.
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of each bridge")]
pub mod bridges;
pub mod command_line;
pub mod controller;
pub mod deadline;
pub mod gui_app;
pub mod instance;
pub mod keymap;
pub mod picker;
pub mod screenshot;
pub mod settings;
pub mod trace;
pub mod words;

// The QML source reader and the text check are tests only: they read the QML by its syntax tree (tree-sitter).
#[cfg(test)]
mod qml_source;
#[cfg(test)]
mod qml_text;
// The inbox's QML names the ledgers' codes (the core crate holds them): the check of that is here, beside the QML.
#[cfg(test)]
mod inbox_tests;
