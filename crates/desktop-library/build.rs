//! The library's build script: it compiles the library's QML and its cxx-qt bridges into the `pg.gallery.library` Qt module.

use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    // The builder emits the path lines for the sources (rerunning the build when one changes). CI sets
    // PG_DESKTOP_LIBRARY_CONTENT_KEY to a hash of this crate, so the build reruns on the key and not on file times.
    let builder = CxxQtBuilder::new_qml_module(
        QmlModule::new("pg.gallery.library")
            // The folder, failed-files, log, lane and notice models are list models: their base class is declared there.
            .depend("QtQml.Models")
            .qml_files(["qml/FolderTree.qml", "qml/LogPanel.qml"]),
    )
    // Before the files below: the builder emits their path lines when they are added.
    .content_key_env("PG_DESKTOP_LIBRARY_CONTENT_KEY")
    .qt_module("Quick")
    // The bridges only: the `_state.rs` files hold the state they keep and carry no bridge.
    .files([
        "src/bridges/library_bridge.rs",
        "src/bridges/folders_bridge.rs",
        "src/bridges/failed_files_bridge.rs",
        "src/bridges/log_model_bridge.rs",
        "src/bridges/lane_model_bridge.rs",
        "src/bridges/notices_bridge.rs",
        "src/bridges/path_rows_bridge.rs",
    ]);
    builder.build().export();
}
