//! The cxx-qt bridge of [`crate::library`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::library_state::LibraryRust;

/// The `Library` QObject (the `pg.gallery.library` module), and the C++ types its bridge names.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// A Qt string, the text type the bridge passes between Rust and QML.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// A Qt list of strings: the library's folder paths and the removals waiting on a write.
        type QStringList = cxx_qt_lib::QStringList;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        /// The library's folders as paths, one row each; `load_roots` fills it, and the catalog ids run alongside.
        #[qproperty(QStringList, roots, READ, WRITE, NOTIFY, FINAL)]
        /// The folders whose removal is not finished and waits for an unfinished write (Discard gives it up).
        #[qproperty(QStringList, kept_removals, cxx_name = "keptRemovals", READ, WRITE, NOTIFY, FINAL)]
        /// The folders whose removal is not finished and is still going.
        #[qproperty(QStringList, removing_removals, cxx_name = "removingRemovals", READ, WRITE, NOTIFY, FINAL)]
        #[qproperty(bool, busy, READ, WRITE, NOTIFY, FINAL)]
        /// A scan was asked for (a rescan, a folder added) and the job has not shown its first progress, or ended, yet: true
        /// from the request, so the window's picture (the screenshot's settle) waits for the job the request starts.
        #[qproperty(bool, scan_pending, cxx_name = "scanPending", READ, WRITE, NOTIFY, FINAL)]
        /// Ratings and turns still to be written into the files, and the latest failure; empty when none.
        #[qproperty(QString, writes, cxx_name = "writeStatus", READ, WRITE, NOTIFY, FINAL)]
        /// Whether the latest write failed (the status says why).
        #[qproperty(bool, write_failed, cxx_name = "writeFailed", READ, WRITE, NOTIFY, FINAL)]
        type Library = super::LibraryRust;
    }

    impl cxx_qt::Threading for Library {}

    unsafe extern "RustQt" {
        /// A library scan has ended, or a folder was removed: the window reads its lists again.
        #[qsignal]
        fn scanned(self: Pin<&mut Library>);

        /// An import has finished: the window reads what it brought in.
        #[qsignal]
        fn imported(self: Pin<&mut Library>);

        /// The job's progress was read again (a pass, a pause): the lane rows (`LaneModel`) refresh from it.
        #[qsignal]
        fn progressed(self: Pin<&mut Library>);

        /// Files were turned (rewritten or turned in the catalog): their images and sizes changed.
        #[qsignal]
        #[cxx_name = "filesChanged"]
        fn files_changed(self: Pin<&mut Library>);

        /// Start the background job and the writer; they first finish whatever is pending.
        #[qinvokable]
        fn start(self: Pin<&mut Library>);

        /// Add the folder the picker chose for adding a folder (`FolderPicker`, purpose 0). The choice is taken here, not
        /// passed through QML.
        #[qinvokable]
        #[cxx_name = "addPicked"]
        fn add_picked(self: Pin<&mut Library>);

        /// The window was activated: the drives are read again when the system gives the app no device notifications, so a
        /// drive that came while the window was away is seen. Asked for, not waited for.
        #[qinvokable]
        #[cxx_name = "refreshDrives"]
        fn refresh_drives(self: Pin<&mut Library>);

        /// The Remove button, after the window asks: the folder at `row` of `roots` is the one a `confirmRemove` removes. Returns
        /// the folder's text for the dialog (`""` for none). The folder is kept by its id and exact path, not by the row.
        #[qinvokable]
        #[cxx_name = "askRemove"]
        fn ask_remove(self: Pin<&mut Library>, row: i32) -> QString;

        /// The dialog's "Remove": removes the folder `askRemove` named (a folder that changed since is refused, and said).
        #[qinvokable]
        #[cxx_name = "confirmRemove"]
        fn confirm_remove(self: Pin<&mut Library>);

        /// The Discard button, after the window asks: the kept removal at `row` of `keptRemovals` (it waits for unfinished
        /// writes) is the one a `confirmDiscard` gives up. Returns its text for the dialog (`""` for none).
        #[qinvokable]
        #[cxx_name = "askDiscard"]
        fn ask_discard(self: Pin<&mut Library>, row: i32) -> QString;

        /// The dialog's "Discard changes": gives up the removal `askDiscard` named. The removal is found by its exact path.
        #[qinvokable]
        #[cxx_name = "confirmDiscard"]
        fn confirm_discard(self: Pin<&mut Library>);

        /// Scan every library folder again (new, changed, moved and deleted files).
        #[qinvokable]
        fn rescan(self: Pin<&mut Library>);

        /// Scan the library folder at `row` of `roots` again (its new, changed, moved and deleted files). The folder is found in a
        /// fresh read by its id and exact path, so a list that changed since it was shown scans nothing (it is read again, and said).
        #[qinvokable]
        #[cxx_name = "rescanRoot"]
        fn rescan_root(self: Pin<&mut Library>, row: i32);

        /// Pauses (`paused`) or resumes the lane numbered `number` (a row's `number`), leaving the other drives running.
        #[qinvokable]
        #[cxx_name = "setLanePaused"]
        fn set_lane_paused(self: Pin<&mut Library>, number: i32, paused: bool);
    }
}
