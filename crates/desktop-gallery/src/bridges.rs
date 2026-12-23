//! The cxx-qt bridges of the gallery's QML module (`pg.gallery.view`): the grid model and the viewer's view. Each
//! `<name>_bridge` is the bridge of `crate::<name>`, and each `<name>_state` is the state that bridge's QObject holds
//! (the struct its generated code names in a public interface, so it is `pub` and lives here with it). They sit in one
//! directory because cxx-qt-build takes one directory per QML module (build.rs lists the bridge files).
//!
//! What a bridge's generated code needs expected is on that bridge's line here, since the macro takes no `expect` on
//! the module it is written on. The states, written by hand, are not covered.

// cxx-qt generates each qenum's Rust type in a private module, and its bridge macro takes no `expect` on the item.
#[expect(
    unnameable_types,
    reason = "the bridge's qenums: QML names their values, and the qobject module re-exports the types"
)]
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
#[expect(
    clippy::float_cmp,
    reason = "cxx-qt's generated setters compare each f64 property exactly, to skip a set that changes nothing"
)]
pub mod gallery_bridge;
pub mod gallery_state;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
#[expect(
    clippy::float_cmp,
    reason = "cxx-qt's generated setters compare each f64 property exactly, to skip a set that changes nothing"
)]
pub mod viewport_bridge;
pub mod viewport_state;
