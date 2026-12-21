//! The cxx-qt bridges of the search and the state each one's QObject holds: each `<name>_bridge` is the bridge of `crate::<name>`,
//! and each `<name>_state` is the state that bridge's QObject holds (the struct its generated code names in a public
//! interface, so it is `pub` and lives here with it). build.rs lists the bridge files: cxx-qt-build takes one directory per
//! QML module, so these sit together.

// cxx-qt generates each qenum's Rust type in a private module, and its bridge macro takes no `expect` on the item.
#[expect(
    unnameable_types,
    reason = "the bridge's qenums: QML names their values, and the qobject module re-exports the types"
)]
pub mod facet_choices_bridge;
pub mod facet_choices_state;
#[expect(
    unnameable_types,
    reason = "the bridge's qenums: QML names their values, and the qobject module re-exports the types"
)]
pub mod filters_bridge;
pub mod filters_state;
pub mod providers_bridge;
pub mod yandex_bridge;
pub mod yandex_state;
