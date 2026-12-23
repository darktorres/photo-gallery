//! The cxx-qt bridge of [`crate::notices`]: the declarations alone, so that the allow the macro's output needs is on
//! this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::notices_state::NoticesRust;

/// The `Notices` QObject (the `pg.gallery.library` module), and the C++ types its bridge names.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        /// The Qt list-model base class that `Notices` derives from, which the view reads its rows through.
        type QAbstractListModel;

        include!("cxx-qt-lib/qhash.h");
        /// The role-name map (role number to role name) that `roleNames` returns to the view.
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qlist.h");
        /// A Qt list of integer role numbers, the roles that `dataChanged` names.
        type QList_i32 = cxx_qt_lib::QList<i32>;
        include!("cxx-qt-lib/qmodelindex.h");
        /// A row and column position in the model, as the view passes it to the model's methods.
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qstring.h");
        /// A Qt string, the text type the bridge passes between Rust and QML.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        /// A cell's value for one role, as `data` returns it to the view.
        type QVariant = cxx_qt_lib::QVariant;
    }

    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        /// How many entries are unread: the bell's badge.
        #[qproperty(i32, unread, READ, NOTIFY, FINAL)]
        /// The ledgers the inbox lists something about, a bit each (bit `pass`: 0 the thumbnails, 1 the borders, 2 the
        /// import, 3 the scans' folders): a ledger's own entry, or a pass's unreadable files. The status bar links a
        /// pass's "N failed" only while its bit is set (a binding to a call would not follow it).
        #[qproperty(i32, passes, READ, NOTIFY, FINAL)]
        /// The toast's words (a notice's title), empty when no toast is up.
        #[qproperty(QString, toast, READ, NOTIFY, FINAL)]
        /// The toast's level: 0 info (it goes by itself), 1 warning, 2 error (they stay until dismissed or replaced).
        #[qproperty(i32, toast_level, cxx_name = "toastLevel", READ, NOTIFY, FINAL)]
        /// The selected entry's row in the list (-1: none). The selection is held here, by the entry's key, so it follows
        /// its entry as the rows move; the panel reads what it shows from these properties.
        #[qproperty(i32, selected_row, cxx_name = "selectedRow", READ, NOTIFY, FINAL)]
        /// The selected entry's key (its `key` role), empty when none is selected.
        #[qproperty(QString, selected_key, cxx_name = "selectedKey", READ, NOTIFY, FINAL)]
        /// The selected entry's body (its details), empty when none is selected.
        #[qproperty(QString, selected_text, cxx_name = "selectedText", READ, NOTIFY, FINAL)]
        /// The selected entry's title (its header in the details), empty when none is selected.
        #[qproperty(QString, selected_title, cxx_name = "selectedTitle", READ, NOTIFY, FINAL)]
        /// The selected entry's source, as the list shows it, empty when none is selected.
        #[qproperty(QString, selected_source, cxx_name = "selectedSource", READ, NOTIFY, FINAL)]
        /// The selected entry's level (its `level` role; -1 when none is selected).
        #[qproperty(i32, selected_level, cxx_name = "selectedLevel", READ, NOTIFY, FINAL)]
        /// The selected entry's last posting, in Unix seconds (0 when none is selected).
        #[qproperty(f64, selected_updated, cxx_name = "selectedUpdated", READ, NOTIFY, FINAL)]
        /// The selected entry's pass (a ledger's; -1 for a kept notice).
        #[qproperty(i32, selected_pass, cxx_name = "selectedPass", READ, NOTIFY, FINAL)]
        /// The selected ledger's newest failure as listed (0 for a kept notice).
        #[qproperty(f64, selected_serial, cxx_name = "selectedSerial", READ, NOTIFY, FINAL)]
        /// The selected ledger's rows in all: its failed-file list is read again when this changes, not only the newest serial.
        #[qproperty(f64, selected_count, cxx_name = "selectedCount", READ, NOTIFY, FINAL)]
        /// The selected entry can be retried.
        #[qproperty(bool, selected_can_retry, cxx_name = "selectedCanRetry", READ, NOTIFY, FINAL)]
        /// The selected entry's failed files can be listed.
        #[qproperty(bool, selected_can_show_files, cxx_name = "selectedCanShowFiles", READ, NOTIFY, FINAL)]
        /// The selected entry's details are open.
        #[qproperty(bool, details_open, cxx_name = "detailsOpen", READ, NOTIFY, FINAL)]
        /// A ledger's Copy is reading its files, and the clipboard is not written yet: the Copy button is busy meanwhile.
        #[qproperty(bool, copying, READ, WRITE, NOTIFY, FINAL)]
        type Notices = super::NoticesRust;
    }

    impl cxx_qt::Threading for Notices {}

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Notices, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Notices) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Notices, parent: &QModelIndex) -> i32;

        /// The model index of the cell at `row` and `column` under `parent`, as the view asks for it.
        #[inherit]
        fn index(self: &Notices, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;

        /// Starts a model reset: the view drops its rows until `endResetModel`, so the rows may be replaced in between.
        #[inherit]
        #[cxx_name = "beginResetModel"]
        fn begin_reset_model(self: Pin<&mut Notices>);

        /// Ends a reset started by `beginResetModel`, so the view reads the rows again.
        #[inherit]
        #[cxx_name = "endResetModel"]
        fn end_reset_model(self: Pin<&mut Notices>);

        /// Announces that rows `first` to `last` under `parent` are about to be inserted; `endInsertRows` follows the insert.
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        fn begin_insert_rows(self: Pin<&mut Notices>, parent: &QModelIndex, first: i32, last: i32);

        /// Ends an insertion started by `beginInsertRows`, once the rows are in place.
        #[inherit]
        #[cxx_name = "endInsertRows"]
        fn end_insert_rows(self: Pin<&mut Notices>);

        /// Announces that rows `first` to `last` under `parent` are about to be removed; `endRemoveRows` follows the removal.
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        fn begin_remove_rows(self: Pin<&mut Notices>, parent: &QModelIndex, first: i32, last: i32);

        /// Ends a removal started by `beginRemoveRows`, once the rows are gone.
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        fn end_remove_rows(self: Pin<&mut Notices>);

        /// Announces that the rows from `source_first` to `source_last` under `source_parent` are about to move to
        /// `destination_child`; returns whether the move is allowed.
        #[inherit]
        #[cxx_name = "beginMoveRows"]
        fn begin_move_rows(
            self: Pin<&mut Notices>,
            source_parent: &QModelIndex,
            source_first: i32,
            source_last: i32,
            destination_parent: &QModelIndex,
            destination_child: i32,
        ) -> bool;

        /// Ends a move started by `beginMoveRows`, once the rows are in their new places.
        #[inherit]
        #[cxx_name = "endMoveRows"]
        fn end_move_rows(self: Pin<&mut Notices>);

        /// Tells the view that the cells from `top_left` to `bottom_right` changed, for the listed roles.
        #[inherit]
        #[cxx_name = "dataChanged"]
        fn data_changed(self: Pin<&mut Notices>, top_left: &QModelIndex, bottom_right: &QModelIndex, roles: &QList_i32);

        /// Follow the inbox: what it lists, and its toasts. Once; later calls do nothing.
        #[qinvokable]
        fn start(self: Pin<&mut Notices>);

        /// The inbox panel is `open` or shut, in a window `active` or not: while it is open the ledgers' counts are read;
        /// while it is open in an active window, what is shown is marked read as it is shown.
        #[qinvokable]
        #[cxx_name = "setViewing"]
        fn set_viewing(self: Pin<&mut Notices>, open: bool, active: bool);

        /// Dismiss the entry at `row`, as it was displayed.
        #[qinvokable]
        fn dismiss(self: Pin<&mut Notices>, row: i32);

        /// Dismiss the entries shown ("clear all"), as they were displayed.
        #[qinvokable]
        #[cxx_name = "dismissAll"]
        fn dismiss_all(self: Pin<&mut Notices>);

        /// Put the entry at `row` on the clipboard: its words, and a ledger's files or folders (read off the window's
        /// thread first). A toast confirms the write.
        #[qinvokable]
        fn copy(self: Pin<&mut Notices>, row: i32);

        /// Take the toast down.
        #[qinvokable]
        #[cxx_name = "dismissToast"]
        fn dismiss_toast(self: Pin<&mut Notices>);

        /// Look for what another process changed (the window was activated).
        #[qinvokable]
        fn poke(self: &Notices);

        /// The row of the entry with this `key` (the `key` role), -1 when none is listed.
        #[qinvokable]
        #[cxx_name = "rowOfKey"]
        fn row_of_key(self: &Notices, key: &QString) -> i32;

        /// The key of a ledger's entry (a `pass` code: 0 the thumbnails, 1 the borders, 2 the import, 3 the scans'
        /// folders), "" for none.
        #[qinvokable]
        #[cxx_name = "passKey"]
        fn pass_key(self: &Notices, pass: i32) -> QString;

        /// The `pass` code of a ledger's code (`thumbs`, `borders`, `import`, `scan-folders`), -1 for none.
        #[qinvokable]
        #[cxx_name = "passOfCode"]
        fn pass_of_code(self: &Notices, code: &QString) -> i32;

        /// Try the failed files of the entry at `row` again (a ledger's entry whose `canRetry`).
        #[qinvokable]
        fn retry(self: &Notices, row: i32);

        /// Select the entry at `row` (-1 or a row past the list: none). Its details are what the panel shows.
        #[qinvokable]
        fn select(self: Pin<&mut Notices>, row: i32);

        /// Clear the selection, and close its details.
        #[qinvokable]
        fn unselect(self: Pin<&mut Notices>);

        /// Open or close the selected entry's details.
        #[qinvokable]
        #[cxx_name = "setDetailsOpen"]
        fn set_details_open(self: Pin<&mut Notices>, open: bool);

        /// Dismiss the selected entry (and clear the selection).
        #[qinvokable]
        #[cxx_name = "dismissSelected"]
        fn dismiss_selected(self: Pin<&mut Notices>);

        /// Try the selected entry's failed files again, when it can be retried.
        #[qinvokable]
        #[cxx_name = "retrySelected"]
        fn retry_selected(self: &Notices);

        /// The failed files of a ledger are to be listed: `pass` (the ledger's), asked once per entry and newest failure.
        #[qsignal]
        #[cxx_name = "filesRequested"]
        fn files_requested(self: Pin<&mut Notices>, pass: i32);
    }
}
