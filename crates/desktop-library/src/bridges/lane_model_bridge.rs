//! The cxx-qt bridge of [`crate::lane_model`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::lane_model_state::LaneRust;

/// The `LaneModel` QObject (the `pg.gallery.library` module), and the C++ types its bridge names.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        /// The Qt list-model base class that `LaneModel` derives from, which the view reads its rows through.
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
        include!("cxx-qt-lib/qvariant.h");
        /// A cell's value for one role, as `data` returns it to the view.
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qstring.h");
        /// A Qt string: the task indicator's line.
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        /// Whether a row exists only because of the hold: the window asks for a refresh until it has gone.
        #[qproperty(bool, settling, READ, NOTIFY, FINAL)]
        /// Whether a folder's drive is being asked and has not answered: the window asks for a refresh now and then, so its row
        /// comes when the wait is long enough to show, and says how long it has lasted.
        #[qproperty(bool, asking, READ, NOTIFY, FINAL)]
        /// The task indicator's one line (`summary_of`): what the lanes are doing, in words, without rates; empty when none.
        #[qproperty(QString, summary_text, cxx_name = "summaryText", READ, NOTIFY, FINAL)]
        /// The failed files the indicator's line counts, summed over the rows (its link to them).
        #[qproperty(i32, summary_failed, cxx_name = "summaryFailed", READ, NOTIFY, FINAL)]
        /// The kind the indicator's icon shows: the most important row's (`RowKind::code`), -1 for none.
        #[qproperty(i32, summary_kind, cxx_name = "summaryKind", READ, NOTIFY, FINAL)]
        type LaneModel = super::LaneRust;
    }

    impl cxx_qt::Threading for LaneModel {}

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &LaneModel, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &LaneModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &LaneModel, parent: &QModelIndex) -> i32;

        /// The model index of the cell at `row` and `column` under `parent`, as the view asks for it.
        #[inherit]
        fn index(self: &LaneModel, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;

        /// Announces that rows `first` to `last` under `parent` are about to be inserted; `endInsertRows` follows the insert.
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        fn begin_insert_rows(self: Pin<&mut LaneModel>, parent: &QModelIndex, first: i32, last: i32);

        /// Ends an insertion started by `beginInsertRows`, once the rows are in place.
        #[inherit]
        #[cxx_name = "endInsertRows"]
        fn end_insert_rows(self: Pin<&mut LaneModel>);

        /// Announces that rows `first` to `last` under `parent` are about to be removed; `endRemoveRows` follows the removal.
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        fn begin_remove_rows(self: Pin<&mut LaneModel>, parent: &QModelIndex, first: i32, last: i32);

        /// Ends a removal started by `beginRemoveRows`, once the rows are gone.
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        fn end_remove_rows(self: Pin<&mut LaneModel>);

        /// Announces that the rows from `source_first` to `source_last` under `source_parent` are about to move to
        /// `destination_child`; returns whether the move is allowed.
        #[inherit]
        #[cxx_name = "beginMoveRows"]
        fn begin_move_rows(
            self: Pin<&mut LaneModel>,
            source_parent: &QModelIndex,
            source_first: i32,
            source_last: i32,
            destination_parent: &QModelIndex,
            destination_child: i32,
        ) -> bool;

        /// Ends a move started by `beginMoveRows`, once the rows are in their new places.
        #[inherit]
        #[cxx_name = "endMoveRows"]
        fn end_move_rows(self: Pin<&mut LaneModel>);

        /// Tells the view that the cells from `top_left` to `bottom_right` changed, for the listed roles.
        #[inherit]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut LaneModel>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QList_i32,
        );

        /// Bring the rows up to the job now (or the fixture): called on each progress pass, and by the window's timer
        /// while `settling` or `asking`.
        #[qinvokable]
        fn refresh(self: Pin<&mut LaneModel>);
    }
}
