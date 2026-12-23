//! The cxx-qt bridge of [`crate::failed_files`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::failed_files_state::FailedFilesRust;

/// The `FailedFiles` QObject (the `pg.gallery.library` module), and the C++ types its bridge names.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        /// The Qt list-model base class that `FailedFiles` derives from, which the view reads its rows through.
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
        include!("cxx-qt-lib/qvariant.h");
        /// A cell's value for one role, as `data` returns it to the view.
        type QVariant = cxx_qt_lib::QVariant;
    }

    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        /// How many rows the ledger shown holds (the list shows the newest of them), as its read counted them.
        #[qproperty(i32, total, READ, NOTIFY, FINAL)]
        /// The list asked for is being read (off the window's thread): the list says so until it is delivered.
        #[qproperty(bool, loading, READ, NOTIFY, FINAL)]
        /// Why the list couldn't be read, worded; empty when it was (or is being read).
        #[qproperty(QString, error, READ, NOTIFY, FINAL)]
        type FailedFiles = super::FailedFilesRust;
    }

    impl cxx_qt::Threading for FailedFiles {}

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &FailedFiles, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &FailedFiles) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &FailedFiles, parent: &QModelIndex) -> i32;

        /// Starts a model reset: the view drops its rows until `endResetModel`, so the rows may be replaced in between.
        #[inherit]
        #[cxx_name = "beginResetModel"]
        fn begin_reset_model(self: Pin<&mut FailedFiles>);

        /// Ends a reset started by `beginResetModel`, so the view reads the rows again.
        #[inherit]
        #[cxx_name = "endResetModel"]
        fn end_reset_model(self: Pin<&mut FailedFiles>);

        /// The model index of the cell at `row` and `column` under `parent`, as the view asks for it.
        #[inherit]
        fn index(self: &FailedFiles, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;

        /// Tells the view that the cells from `top_left` to `bottom_right` changed, in any role.
        #[inherit]
        #[cxx_name = "dataChanged"]
        fn data_changed(self: Pin<&mut FailedFiles>, top_left: &QModelIndex, bottom_right: &QModelIndex);

        /// Show what a ledger lists (an index into `LedgerKind::ALL`, mapped by `ledgers::kind_of`: 0 the thumbnails, 1 the
        /// borders, 2 the import, 3 the scans' folders): asked for now, shown when its read is delivered (`loading` meanwhile); -1 shows none. Asked again
        /// for the ledger shown, it is read again (its newest failure changed) and its rows stay until then.
        #[qinvokable]
        fn show(self: Pin<&mut FailedFiles>, pass: i32);
    }
}
