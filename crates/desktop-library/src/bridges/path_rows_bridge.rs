//! The cxx-qt bridge of [`crate::path_rows`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::path_rows_state::PathRowsRust;

/// The `PathRows` QObject (the `pg.gallery.library` module), and the C++ types its bridge names.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        /// The Qt list-model base class that `PathRows` derives from, which the view reads its rows through.
        type QAbstractListModel;

        include!("cxx-qt-lib/qhash.h");
        /// The role-name map (role number to role name) that `roleNames` returns to the view.
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qmodelindex.h");
        /// A row and column position in the model, as the view passes it to the model's methods.
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qstringlist.h");
        /// The list of paths `setPaths` takes.
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qvariant.h");
        /// A cell's value for one role, as `data` returns it to the view.
        type QVariant = cxx_qt_lib::QVariant;
    }

    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        type PathRows = super::PathRowsRust;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &PathRows, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &PathRows) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &PathRows, parent: &QModelIndex) -> i32;

        /// Brings the rows in step with `paths`: a path that stays keeps its row (its delegate, its focus and its place), and
        /// the rows are moved, inserted and removed as the change needs.
        #[qinvokable]
        #[cxx_name = "setPaths"]
        fn set_paths(self: Pin<&mut PathRows>, paths: &QStringList);

        /// Announces that rows `first` to `last` under `parent` are about to be inserted; `endInsertRows` follows the insert.
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        fn begin_insert_rows(self: Pin<&mut PathRows>, parent: &QModelIndex, first: i32, last: i32);

        /// Ends an insertion started by `beginInsertRows`, once the rows are in place.
        #[inherit]
        #[cxx_name = "endInsertRows"]
        fn end_insert_rows(self: Pin<&mut PathRows>);

        /// Announces that rows `first` to `last` under `parent` are about to be removed; `endRemoveRows` follows the removal.
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        fn begin_remove_rows(self: Pin<&mut PathRows>, parent: &QModelIndex, first: i32, last: i32);

        /// Ends a removal started by `beginRemoveRows`, once the rows are gone.
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        fn end_remove_rows(self: Pin<&mut PathRows>);

        /// Announces that the rows from `source_first` to `source_last` under `source_parent` are about to move to
        /// `destination_child`; returns whether the move is allowed.
        #[inherit]
        #[cxx_name = "beginMoveRows"]
        fn begin_move_rows(
            self: Pin<&mut PathRows>,
            source_parent: &QModelIndex,
            source_first: i32,
            source_last: i32,
            destination_parent: &QModelIndex,
            destination_child: i32,
        ) -> bool;

        /// Ends a move started by `beginMoveRows`, once the rows are in their new places.
        #[inherit]
        #[cxx_name = "endMoveRows"]
        fn end_move_rows(self: Pin<&mut PathRows>);
    }
}
