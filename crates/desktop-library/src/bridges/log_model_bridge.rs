//! The cxx-qt bridge of [`crate::log_model`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::log_model_state::LogRust;

/// The `LogModel` QObject (the `pg.gallery.library` module), and the C++ types its bridge names.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        /// The Qt list-model base class that `LogModel` derives from, which the view reads its rows through.
        type QAbstractListModel;

        include!("cxx-qt-lib/qhash.h");
        /// The role-name map (role number to role name) that `roleNames` returns to the view.
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qmodelindex.h");
        /// A row and column position in the model, as the view passes it to the model's methods.
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qstring.h");
        /// A Qt string, the text type the bridge passes between Rust and QML.
        type QString = cxx_qt_lib::QString;
        /// A Qt list of strings: the run files' names, for the run selector.
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qvariant.h");
        /// A cell's value for one role, as `data` returns it to the view.
        type QVariant = cxx_qt_lib::QVariant;
    }

    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        /// The window has been read: the view shows its rows (or that there is nothing to show) from then on.
        #[qproperty(bool, ready, READ, NOTIFY, FINAL)]
        /// The window's start and end, and the file's length, as numbers (exact below 2^53): the scroll bar's thumb is the
        /// byte offset of its top row over the file's length.
        #[qproperty(f64, window_start, cxx_name = "windowStart", READ, NOTIFY, FINAL)]
        #[qproperty(f64, window_end, cxx_name = "windowEnd", READ, NOTIFY, FINAL)]
        #[qproperty(f64, file_length, cxx_name = "fileLength", READ, NOTIFY, FINAL)]
        /// The selected record's byte offset (-1: none), and its text: its message, with its detail below it.
        #[qproperty(f64, selected_offset, cxx_name = "selectedOffset", READ, NOTIFY, FINAL)]
        #[qproperty(QString, selected_text, cxx_name = "selectedText", READ, NOTIFY, FINAL)]
        /// Whether the times are in the zone the file's session record gives; else they are UTC.
        #[qproperty(bool, has_zone, cxx_name = "hasZone", READ, NOTIFY, FINAL)]
        /// The run files listed, the viewed one's index (-1: none), and how many older dead runs would be deleted.
        #[qproperty(i32, run_count, cxx_name = "runCount", READ, NOTIFY, FINAL)]
        #[qproperty(i32, viewed_run, cxx_name = "viewedRun", READ, NOTIFY, FINAL)]
        #[qproperty(i32, deletable_count, cxx_name = "deletableCount", READ, NOTIFY, FINAL)]
        /// The run selector's entries: each run's file name, newest first.
        #[qproperty(QStringList, run_names, cxx_name = "runNames", READ, NOTIFY, FINAL)]
        /// The index of this process's own run in runNames (-1: none). The window marks that entry.
        #[qproperty(i32, current_run, cxx_name = "currentRun", READ, NOTIFY, FINAL)]
        type LogModel = super::LogRust;
    }

    impl cxx_qt::Threading for LogModel {}

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &LogModel, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &LogModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &LogModel, parent: &QModelIndex) -> i32;

        /// Starts a model reset: the view drops its rows until `endResetModel`, so the rows may be replaced in between.
        #[inherit]
        #[cxx_name = "beginResetModel"]
        fn begin_reset_model(self: Pin<&mut LogModel>);

        /// Ends a reset started by `beginResetModel`, so the view reads the rows again.
        #[inherit]
        #[cxx_name = "endResetModel"]
        fn end_reset_model(self: Pin<&mut LogModel>);

        /// Announces that rows `first` to `last` under `parent` are about to be inserted; `endInsertRows` follows the insert.
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        fn begin_insert_rows(self: Pin<&mut LogModel>, parent: &QModelIndex, first: i32, last: i32);

        /// Ends an insertion started by `beginInsertRows`, once the rows are in place.
        #[inherit]
        #[cxx_name = "endInsertRows"]
        fn end_insert_rows(self: Pin<&mut LogModel>);

        /// Announces that rows `first` to `last` under `parent` are about to be removed; `endRemoveRows` follows the removal.
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        fn begin_remove_rows(self: Pin<&mut LogModel>, parent: &QModelIndex, first: i32, last: i32);

        /// Ends a removal started by `beginRemoveRows`, once the rows are gone.
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        fn end_remove_rows(self: Pin<&mut LogModel>);

        /// The rows moved by `delta` rows: rows were added before them (positive) or removed from before them (negative), by a
        /// page. The view keeps its place by it, as the rows are the same height.
        #[qsignal]
        #[cxx_name = "rowsShifted"]
        fn rows_shifted(self: Pin<&mut LogModel>, delta: i32);

        /// The window was replaced: at its end (the tail), or at its start.
        #[qsignal]
        #[cxx_name = "windowReplaced"]
        fn window_replaced(self: Pin<&mut LogModel>, at_end: bool);

        /// Read the log's window and the run files, and follow the file as it is written. Once; later calls do nothing.
        #[qinvokable]
        fn start(self: Pin<&mut LogModel>);

        /// Show the file's first records (the window replaced).
        #[qinvokable]
        #[cxx_name = "showHead"]
        fn show_head(self: Pin<&mut LogModel>);

        /// Show the file's newest records (the window replaced), and follow them.
        #[qinvokable]
        #[cxx_name = "showTail"]
        fn show_tail(self: Pin<&mut LogModel>);

        /// Show the records at a fraction (0 to 1) of the file's length (the window replaced).
        #[qinvokable]
        #[cxx_name = "showFraction"]
        fn show_fraction(self: Pin<&mut LogModel>, fraction: f64);

        /// Read the records before the window's first row (prepended): true when a read was asked for.
        #[qinvokable]
        #[cxx_name = "previousWindow"]
        fn previous_window(self: Pin<&mut LogModel>) -> bool;

        /// Read the records after the window's last row (appended): true when a read was asked for.
        #[qinvokable]
        #[cxx_name = "nextWindow"]
        fn next_window(self: Pin<&mut LogModel>) -> bool;

        /// Select the row at a byte offset (-1 or none in the window: none).
        #[qinvokable]
        fn select(self: Pin<&mut LogModel>, offset: f64);

        /// Clear the selection.
        #[qinvokable]
        fn unselect(self: Pin<&mut LogModel>);

        /// The byte offset of the row at `row` (-1 for a row past the list).
        #[qinvokable]
        #[cxx_name = "offsetAt"]
        fn offset_at(self: &LogModel, row: i32) -> f64;

        /// The levels shown, as a mask (bit per level code: error, warn, info, debug, trace).
        #[qinvokable]
        #[cxx_name = "setLevels"]
        fn set_levels(self: Pin<&mut LogModel>, mask: i32);

        /// Whether the `snapshot` records are shown.
        #[qinvokable]
        #[cxx_name = "setShowSnapshots"]
        fn set_show_snapshots(self: Pin<&mut LogModel>, show: bool);

        /// The file name of the run at `index` in the run selector (newest first).
        #[qinvokable]
        #[cxx_name = "runName"]
        fn run_name(self: &LogModel, index: i32) -> QString;

        /// Whether the run at `index` is this process's own run.
        #[qinvokable]
        #[cxx_name = "runIsCurrent"]
        fn run_is_current(self: &LogModel, index: i32) -> bool;

        /// Open the run at `index` in the run selector: its file is shown from its tail.
        #[qinvokable]
        #[cxx_name = "openRun"]
        fn open_run(self: Pin<&mut LogModel>, index: i32);

        /// Delete the older dead run files (never a live or unknown one, nor this run), then list the runs again.
        #[qinvokable]
        #[cxx_name = "deleteOlderRuns"]
        fn delete_older_runs(self: Pin<&mut LogModel>);

        /// Set the log's directives for this session (`pg_log::pipeline::set_filter`): the error text, or empty when they took.
        #[qinvokable]
        #[cxx_name = "setVerbosity"]
        fn set_verbosity(self: &LogModel, directives: &QString) -> QString;
    }
}
