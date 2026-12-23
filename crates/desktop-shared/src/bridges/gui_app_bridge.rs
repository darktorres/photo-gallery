//! The cxx-qt bridge of [`crate::gui_app`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

/// The GUI application's C++ call (cpp/gui_app.cpp).
#[cxx_qt::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qguiapplication.h");
        /// The Qt application object that `new_gui_application` creates.
        type QGuiApplication = cxx_qt_lib::QGuiApplication;

        include!("pg-desktop-shared/cpp/gui_app.h");

        /// A QGuiApplication whose argc and argv are these arguments: NUL-terminated, one after another.
        #[namespace = "pg"]
        fn new_gui_application(args: &[u8]) -> UniquePtr<QGuiApplication>;
    }
}
