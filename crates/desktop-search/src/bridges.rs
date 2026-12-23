//! The cxx-qt bridges of the search and the state each one's QObject holds: each `<name>_bridge` is the bridge of `crate::<name>`,
//! and each `<name>_state` is the state that bridge's QObject holds (the struct its generated code names in a public
//! interface, so it is `pub` and lives here with it). build.rs lists the bridge files: cxx-qt-build takes one directory per
//! QML module, so these sit together.
//!
//! What a bridge's generated code needs expected is on that bridge's line here, since the macro takes no `expect` on
//! the module it is written on. The states, written by hand, are not covered.

// cxx-qt generates each qenum's Rust type in a private module, and its bridge macro takes no `expect` on the item.
#[expect(
    unnameable_types,
    reason = "the bridge's qenums: QML names their values, and the qobject module re-exports the types"
)]
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod facet_choices_bridge;
pub mod facet_choices_state;
#[expect(
    unnameable_types,
    reason = "the bridge's qenums: QML names their values, and the qobject module re-exports the types"
)]
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod filters_bridge;
pub mod filters_state;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod providers_bridge;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
#[expect(
    clippy::float_cmp,
    reason = "cxx-qt's generated setters compare each f64 property exactly, to skip a set that changes nothing"
)]
pub mod yandex_bridge;
pub mod yandex_state;
