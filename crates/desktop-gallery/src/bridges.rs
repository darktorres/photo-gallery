//! The cxx-qt bridges of the gallery's QML module (`pg.gallery.view`): the grid model and the viewer's view. Each
//! `<name>_bridge` is the bridge of `crate::<name>`, and each `<name>_state` is the state that bridge's QObject holds
//! (the struct its generated code names in a public interface, so it is `pub` and lives here with it). They sit in one
//! directory because cxx-qt-build takes one directory per QML module (build.rs lists the bridge files).

pub mod gallery_bridge;
pub mod gallery_state;
pub mod viewport_bridge;
pub mod viewport_state;
