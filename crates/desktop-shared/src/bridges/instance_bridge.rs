//! The local name a window answers at, so that a second start of the app shows it (cpp/instance.cpp, over `QLocalServer`).
//! Who has the catalog is `crate::instance`'s.

/// The calls of cpp/instance.cpp.
#[cxx_qt::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("pg-desktop-shared/cpp/instance.h");
        include!("cxx-qt-lib/qstring.h");
        /// The Qt string the name is passed as.
        type QString = cxx_qt_lib::QString;

        /// Answer at `name`: a run that asks there has this run's window shown and brought to the front. `true` when it
        /// answers, also when it did before. Call on the GUI thread, after the application is made.
        #[namespace = "pg"]
        fn instance_listen(name: &QString) -> bool;

        /// Stop answering. Call on the GUI thread.
        #[namespace = "pg"]
        fn instance_close();

        /// Ask the run that answers at `name` to show its window: `false` when none does within `timeout_ms`, for each step of
        /// the exchange. From any thread; it blocks.
        #[namespace = "pg"]
        fn instance_show_other(name: &QString, timeout_ms: i32) -> bool;
    }
}
