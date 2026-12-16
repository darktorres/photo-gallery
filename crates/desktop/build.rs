//! The desktop app's build script: it compiles the app's own QML (`pg.gallery.app`: the window, its page and the test
//! hooks) and the cxx-qt bridges of the app's open and the shell into the Qt module. The other QML modules and bridges are
//! built by the area crates (`pg-desktop-shared`, `pg-desktop-media`, `pg-desktop-gallery`, `pg-desktop-search`,
//! `pg-desktop-library`), and the static Qt's link libraries by the shared crate, which the app links with them.

use cxx_qt_build::{CxxQtBuilder, QmlModule};

/// A failure is an error (cargo prints it and the build stops).
fn main() -> Result<(), String> {
    let mut builder = CxxQtBuilder::new_qml_module(
        QmlModule::new("pg.gallery.app")
            // The models' base class (QAbstractListModel) is declared there, as in the other QML modules.
            .depend("QtQml.Models")
            .qml_files(["qml/GalleryPage.qml", "qml/Main.qml", "qml/OpeningView.qml", "qml/TestHooks.qml"]),
    )
    // Before the files below: the builder emits their path lines when they are added. CI sets PG_DESKTOP_CONTENT_KEY to a
    // hash of this crate, so the build reruns when the crate changes and not when a checkout makes its files newer. Local
    // builds leave it unset and use the path lines.
    .content_key_env("PG_DESKTOP_CONTENT_KEY")
    .qt_module("Quick")
    .qt_module("Multimedia")
    .files(["src/bridges/shell_bridge.rs", "src/bridges/startup_bridge.rs"])
    .cpp_file("cpp/posted_events.cpp");
    // Debug builds read the QML from the source folders and reload it when it changes (src/bridges/live_reload.rs).
    if std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some() {
        builder = builder.file("src/bridges/live_reload.rs").cpp_file("cpp/live_reload.cpp");
    }
    // The Qt thread seam (tests/qt_thread.rs) is compiled only with its feature, which cargo announces as
    // CARGO_FEATURE_QT_THREAD_TEST (the same kind of check as the debug build's above). No build without it carries the seam.
    if std::env::var_os("CARGO_FEATURE_QT_THREAD_TEST").is_some() {
        builder = builder.cpp_file("cpp/qt_thread_test.cpp");
    }
    builder.build();
    Ok(())
}
