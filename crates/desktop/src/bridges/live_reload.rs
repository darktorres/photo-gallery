//! Debug builds read the QML from each desktop crate's `qml` folder instead of the copy compiled into the program, and reload the
//! window whenever a file there changes (cpp/live_reload.cpp): QML edits show in the running app without a
//! rebuild. Release builds leave this out (build.rs).

#[cxx_qt::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qqmlapplicationengine.h");
        type QQmlApplicationEngine = cxx_qt_lib::QQmlApplicationEngine;
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qurl.h");
        type QUrl = cxx_qt_lib::QUrl;
        include!("pg-desktop-media/cpp/gpu_device.h");
        #[namespace = "pg"]
        type GpuDevice = pg_desktop_media::bridges::gpu_device_bridge::ffi::GpuDevice;

        include!("cxx-qt-lib/qstringlist.h");
        type QStringList = cxx_qt_lib::QStringList;

        include!("pg-desktop/cpp/live_reload.h");
        /// Fetch the QML files in `main`'s qrc: folder from `source_dir` instead. Call before the first load.
        #[namespace = "pg"]
        fn read_qml_from_source(engine: Pin<&mut QQmlApplicationEngine>, main: &QUrl, source_dir: &QString);

        /// Fetch the QML files in the qrc: folder `qrc_folder` (a module's `qml/` folder, ending in `/`) from `source_dir`
        /// instead. Call for each module besides the app's own, before the first load.
        #[namespace = "pg"]
        fn map_qml_folder(engine: Pin<&mut QQmlApplicationEngine>, qrc_folder: &QString, source_dir: &QString);

        /// Load `main` again whenever a file in one of `source_dirs` changes; each new window is shown with
        /// `gpu_device_bridge::ffi::show_windows`.
        ///
        /// # Safety
        ///
        /// `gpu` outlives the engine: the reloads use it.
        #[namespace = "pg"]
        unsafe fn reload_on_change(
            engine: Pin<&mut QQmlApplicationEngine>,
            main: &QUrl,
            source_dirs: &QStringList,
            gpu: Pin<&mut GpuDevice>,
        );
    }
}
