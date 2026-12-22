//! The gallery's build script: it compiles the gallery's QML and its cxx-qt bridges into the `pg.gallery.view` Qt module.

use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    let builder = CxxQtBuilder::new_qml_module(
        QmlModule::new("pg.gallery.view")
            // The models' base class (QAbstractListModel) is declared there: without it in the qmldir, the QML
            // compiler can't resolve GalleryModel, and compiles nothing that uses it.
            .depend("QtQml.Models")
            .qml_files([
                "qml/GalleryGrid.qml",
                "qml/GridRow.qml",
                "qml/GridCell.qml",
                "qml/Hud.qml",
                "qml/ImageLayers.qml",
                "qml/Loupe.qml",
                "qml/MediaView.qml",
                "qml/Viewer.qml",
            ]),
    )
    // Before the files below: the builder emits their path lines when they are added. CI sets
    // PG_DESKTOP_GALLERY_CONTENT_KEY to a hash of this crate, so the build reruns when the crate changes and not when a
    // checkout makes its files newer. Local builds leave it unset and use the path lines.
    .content_key_env("PG_DESKTOP_GALLERY_CONTENT_KEY")
    .qt_module("Quick")
    .qt_module("Multimedia")
    .files(["src/bridges/gallery_bridge.rs", "src/bridges/viewport_bridge.rs"]);
    builder.build().export();
}
