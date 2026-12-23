//! The cxx-qt bridge of [`crate::startup`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::startup_state::StartupRust;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// The Qt string the words are passed as.
        type QString = cxx_qt_lib::QString;
    }

    // The properties are written by `crate::startup` alone; the window reads them.
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        /// The app is open: the window makes its page.
        #[qproperty(bool, opened, READ, WRITE, NOTIFY, FINAL)]
        /// The app did not open, for `reason`.
        #[qproperty(bool, failed, READ, WRITE, NOTIFY, FINAL)]
        /// Why the app did not open, in words.
        #[qproperty(QString, reason, READ, WRITE, NOTIFY, FINAL)]
        /// The window was closed while the app opened: the opening is being stopped, and `over` follows.
        #[qproperty(bool, closing, READ, WRITE, NOTIFY, FINAL)]
        /// The step the opening is in, in words (`refresh`).
        #[qproperty(QString, step, READ, WRITE, NOTIFY, FINAL)]
        /// How far the step is, in words; empty when it can't tell (`refresh`).
        #[qproperty(QString, count, READ, WRITE, NOTIFY, FINAL)]
        /// How far the step is, from 0 to 1; -1 when it can't tell (`refresh`).
        #[qproperty(f64, fraction, READ, WRITE, NOTIFY, FINAL)]
        /// The whole seconds since the opening began (`refresh`).
        #[qproperty(i32, elapsed, READ, WRITE, NOTIFY, FINAL)]
        /// The catalog's folder as a file URL, for `Qt.openUrlExternally` after a failure; empty when it is not there.
        #[qproperty(QString, folder_url, cxx_name = "folderUrl", READ, WRITE, NOTIFY, FINAL)]
        /// The command line holds a screen of the opening for a look at it (`--opening`), so that screen is what a screenshot
        /// takes.
        #[qproperty(bool, posed, READ, CONSTANT, FINAL)]
        type Startup = super::StartupRust;
    }

    impl cxx_qt::Threading for Startup {}

    // The object's constructor: Qt makes it, and `Initialize` (startup.rs) has it follow the opening in progress. Declared
    // here, as cxx-qt requires for a custom constructor.
    impl cxx_qt::Constructor<()> for Startup {}

    unsafe extern "RustQt" {
        /// Reads how far the opening is. The window asks while it shows it.
        #[qinvokable]
        fn refresh(self: Pin<&mut Startup>);

        /// Opens the app again after a failure, with the settings as they are now.
        #[qinvokable]
        #[cxx_name = "tryAgain"]
        fn try_again(self: Pin<&mut Startup>);

        /// The window was closed before the app was open: stop the opening. `over` follows once it has ended.
        #[qinvokable]
        fn close(self: Pin<&mut Startup>);

        /// The application is to end now, with `status`: the app will not open.
        #[qsignal]
        fn over(self: Pin<&mut Startup>, status: i32);
    }
}
