//! The cxx-qt bridges of the app's own QML module (`pg.gallery.app`): the app's open, the shell, and the live reload of debug
//! builds. The other bridges are in the area crates (`pg-desktop-shared`, `pg-desktop-media`, `pg-desktop-gallery`,
//! `pg-desktop-search`, `pg-desktop-library`), each with its own `bridges` module.
//!
//! Each `<name>_bridge` is the bridge of `crate::<name>`, and each `<name>_state` is the state that bridge's QObject holds
//! (the struct its generated code names in a public interface, so it is `pub` and lives here with it). `live_reload` is
//! the window's own debug-build C++ call. They sit in one directory because cxx-qt-build takes one directory per QML
//! module (build.rs lists the files).
//!
//! What a bridge's generated code needs expected is on that bridge's line here, since the macro takes no `expect` on
//! the module it is written on. The states and the rest of the code written by hand are not covered.

#[cfg(debug_assertions)]
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod live_reload;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod shell_bridge;
pub mod shell_state;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
#[expect(
    clippy::float_cmp,
    reason = "cxx-qt's generated setters compare each f64 property exactly, to skip a set that changes nothing"
)]
pub mod startup_bridge;
pub mod startup_state;
