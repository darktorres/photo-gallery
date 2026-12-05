//! The search's build script: it compiles the search's QML and its cxx-qt bridges into the `pg.gallery.search` Qt module, and
//! the image providers' C++ (cpp/providers.cpp).

use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    let builder = CxxQtBuilder::new_qml_module(
        QmlModule::new("pg.gallery.search")
            // The list models' base class (QAbstractListModel) is declared there: without it in the qmldir, the QML compiler
            // can't resolve Filters, FacetChoices and YandexSearch, and compiles nothing that uses them.
            .depend("QtQml.Models")
            .qml_files([
                "qml/FilterBar.qml",
                "qml/YandexPanel.qml",
                "qml/ResultTile.qml",
                "qml/YandexPreview.qml",
            ]),
    )
    // Before the files and the C++ below: the builder emits their path lines when they are added. CI sets
    // PG_DESKTOP_SEARCH_CONTENT_KEY to a hash of this crate, so the build reruns when the crate changes and not when a
    // checkout makes its files newer. Local builds leave it unset and use the path lines.
    .content_key_env("PG_DESKTOP_SEARCH_CONTENT_KEY")
    .qt_module("Quick")
    .qt_module("Multimedia")
    .files([
        "src/bridges/facet_choices_bridge.rs",
        "src/bridges/filters_bridge.rs",
        "src/bridges/providers_bridge.rs",
        "src/bridges/yandex_bridge.rs",
    ])
    .cpp_file("cpp/providers.cpp");
    builder.build();
}
