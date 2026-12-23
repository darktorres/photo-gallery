//! The cxx-qt and cxx bridges of this crate, and the state they hold, in `bridges/`. Each `<name>_bridge` is the bridge of
//! `crate::<name>`, and each `<name>_state` is the state that bridge's QObject holds (the struct its generated code names
//! in a public interface, so it is `pub` and lives here with it). `app_icon`, `clipboard`, `gui_app_bridge` and
//! `instance_bridge` are the window's own C++ calls. They sit in one directory because cxx-qt-build takes one directory
//! per QML module (build.rs lists the files).
//!
//! What a bridge's generated code needs expected is on that bridge's line here, since the macro takes no `expect` on
//! the module it is written on. The states, written by hand, are not covered.

#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod app_icon;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod clipboard;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod command_line_bridge;
pub mod command_line_state;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod deadline_bridge;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod gui_app_bridge;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod held_keys;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod instance_bridge;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod keymap_bridge;
pub mod keymap_state;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod mascots_bridge;
pub mod mascots_state;
// cxx-qt generates each qenum's Rust type in a private module, and its bridge macro takes no `expect` on the item.
#[expect(
    unnameable_types,
    reason = "the bridge's qenums: QML names their values, and the qobject module re-exports the types"
)]
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod picker_bridge;
pub mod picker_state;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod screenshot_bridge;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod settings_bridge;
pub mod settings_state;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod trace_bridge;
pub mod trace_state;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod words_bridge;
pub mod words_state;
