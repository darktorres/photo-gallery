//! The media crate's build script: it compiles the cxx-qt bridges of the window's media (animation, video, frame sink,
//! GPU device) and their C++ into the `pg.gallery.media` Qt module. The module has no QML files.

use cxx_qt_build::{CxxQtBuilder, QmlModule};

/// The C++ headers the bridges include, named here so that a local build reruns when one changes (the crate's own list
/// of its sources is the builder's; the headers are not in it).
const HEADERS: &[&str] = &[
    "cpp/frame_sink.h",
    "cpp/gpu_device.h",
    "cpp/player_error.h",
    "cpp/video_source.h",
];

/// A failure is an error (cargo prints it and the build stops).
fn main() {
    // With the content key (CI sets PG_DESKTOP_MEDIA_CONTENT_KEY, a hash of this crate), the build reruns on the key, and
    // the files' mtimes do not count. Local builds leave it unset and use the path lines.
    if !has_content_key() {
        for header in HEADERS {
            println!("cargo:rerun-if-changed={header}");
        }
    }
    // Before the files below: the builder emits their path lines when they are added.
    CxxQtBuilder::new_qml_module(QmlModule::new("pg.gallery.media"))
        .content_key_env("PG_DESKTOP_MEDIA_CONTENT_KEY")
        .qt_module("Quick")
        .qt_module("Multimedia")
        .files([
            "src/bridges/animation_bridge.rs",
            "src/bridges/frame_sink_bridge.rs",
            "src/bridges/gpu_device_bridge.rs",
            "src/bridges/video_player_bridge.rs",
            "src/bridges/video_source_bridge.rs",
        ])
        .cpp_file("cpp/frame_sink.cpp")
        .cpp_file("cpp/gpu_device.cpp")
        .cpp_file("cpp/player_error.cpp")
        .cpp_file("cpp/video_source.cpp")
        .build()
        // The headers of this crate that other crates include (the desktop app's live reload includes gpu_device.h) reach
        // them through this export, as cxx-qt's dependency setup gives them (`pg-desktop-media/cpp/...`).
        .export();
}

/// Whether the content key is set (non-empty), as CI sets it: the builder then emits no path lines for the sources.
fn has_content_key() -> bool {
    pg_env::read(pg_env::Var::DesktopMediaContentKey).is_some()
}
