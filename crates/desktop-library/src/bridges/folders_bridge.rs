//! The cxx-qt bridge of [`crate::folders`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::folders_state::FolderRust;

/// The `FolderModel` QObject (the `pg.gallery.library` module), and the C++ types its bridge names.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        /// The Qt list-model base class that `FolderModel` derives from, which the view reads its rows through.
        type QAbstractListModel;

        include!("cxx-qt-lib/qhash.h");
        /// The role-name map (role number to role name) that `roleNames` returns to the view.
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qmodelindex.h");
        /// A row and column position in the model, as the view passes it to the model's methods.
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qvariant.h");
        /// A cell's value for one role, as `data` returns it to the view.
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qstring.h");
        /// A Qt string, the text type the bridge passes between Rust and QML.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// A Qt list of strings: the names `pinnedNames` returns for the pinned rows.
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qlist.h");
        /// A Qt list of integers, the row numbers that `pinnedRows` returns.
        type QList_i32 = cxx_qt_lib::QList<i32>;
    }

    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        /// The first tree read failed and no tree is shown: the window says so, and no row is highlighted.
        #[qproperty(bool, failed, READ, WRITE, NOTIFY, FINAL)]
        type FolderModel = super::FolderRust;
    }

    impl cxx_qt::Threading for FolderModel {}

    unsafe extern "RustQt" {
        /// The tree `reload` asked for is shown, or its read failed (`failed`: no tree was shown, so the start is told it failed).
        #[qsignal]
        fn loaded(self: Pin<&mut FolderModel>, failed: bool);

        #[qinvokable]
        #[cxx_override]
        fn data(self: &FolderModel, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &FolderModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &FolderModel, parent: &QModelIndex) -> i32;

        /// Starts a model reset: the view drops its rows until `endResetModel`, so the rows may be replaced in between.
        #[inherit]
        #[cxx_name = "beginResetModel"]
        fn begin_reset_model(self: Pin<&mut FolderModel>);

        /// Ends a reset started by `beginResetModel`, so the view reads the rows again.
        #[inherit]
        #[cxx_name = "endResetModel"]
        fn end_reset_model(self: Pin<&mut FolderModel>);

        /// Announces that rows `first` to `last` under `parent` are about to be inserted; `endInsertRows` follows the insert.
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        fn begin_insert_rows(self: Pin<&mut FolderModel>, parent: &QModelIndex, first: i32, last: i32);

        /// Ends an insertion started by `beginInsertRows`, once the rows are in place.
        #[inherit]
        #[cxx_name = "endInsertRows"]
        fn end_insert_rows(self: Pin<&mut FolderModel>);

        /// Announces that rows `first` to `last` under `parent` are about to be removed; `endRemoveRows` follows the removal.
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        fn begin_remove_rows(self: Pin<&mut FolderModel>, parent: &QModelIndex, first: i32, last: i32);

        /// Ends a removal started by `beginRemoveRows`, once the rows are gone.
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        fn end_remove_rows(self: Pin<&mut FolderModel>);

        /// Tells the view that the cells from `top_left` to `bottom_right` changed, in any role.
        #[inherit]
        #[cxx_name = "dataChanged"]
        fn data_changed(self: Pin<&mut FolderModel>, top_left: &QModelIndex, bottom_right: &QModelIndex);

        /// The model index of the cell at `row` and `column` under `parent`, as the view asks for it.
        #[inherit]
        fn index(self: &FolderModel, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;

        /// Read the tree from the catalog (at the start, after a scan); it is shown when it arrives (`loaded`).
        #[qinvokable]
        fn reload(self: Pin<&mut FolderModel>);

        /// Expand or collapse a row.
        #[qinvokable]
        fn toggle(self: Pin<&mut FolderModel>, row: i32);

        /// The tree arrived (`loaded`): the folders above the listed one open on the first arrival (the start's reveal), and
        /// the tree is placed (`treePlaced`).
        #[qinvokable]
        #[cxx_name = "treeLoaded"]
        fn tree_loaded(self: Pin<&mut FolderModel>);

        /// The tree is placed on its current row (-1: none), and scrolled to it only when `reveal` (the first arrival, with
        /// the listed folder in the tree).
        #[qsignal]
        #[cxx_name = "treePlaced"]
        fn tree_placed(self: Pin<&mut FolderModel>, row: i32, reveal: bool);

        /// The listed folder is shown in the tree after a Reveal: its folders above it open, and the tree is placed on it
        /// (`treePlaced`).
        #[qinvokable]
        #[cxx_name = "revealTree"]
        fn reveal_tree(self: Pin<&mut FolderModel>);

        /// The row of the listed folder once the tree is in: `first` opens the folders above it (the start's reveal).
        /// The row, or -1 for none: a folder under one the user collapsed, or one the tree doesn't have (`listedKnown`
        /// tells those apart).
        #[qinvokable]
        #[cxx_name = "revealListing"]
        fn reveal_listing(self: Pin<&mut FolderModel>, first: bool) -> i32;

        /// Whether the listed folder is in the tree at all, collapsed or not.
        #[qinvokable]
        #[cxx_name = "listedKnown"]
        fn listed_known(self: &FolderModel) -> bool;

        /// The tree's current row for the listed folder, given its `revealListing` row (-1 under a collapsed folder, and
        /// the first row when the tree doesn't have the folder).
        #[qinvokable]
        #[cxx_name = "currentRowOf"]
        fn current_row_of(self: &FolderModel, row: i32) -> i32;

        /// The rows the folder at a row sits in, outermost first: the tree pins them above its top row while that row is
        /// scrolled past (FolderTree.qml).
        #[qinvokable]
        #[cxx_name = "pinnedRows"]
        fn pinned_rows(self: &FolderModel, row: i32) -> QList_i32;

        /// The names of `pinnedRows`, in the same order.
        #[qinvokable]
        #[cxx_name = "pinnedNames"]
        fn pinned_names(self: &FolderModel, row: i32) -> QStringList;

        /// The row the folder at `row` sits in (its parent row), -1 for a top-level row: FolderTree's Left goes there.
        #[qinvokable]
        #[cxx_name = "parentRow"]
        fn parent_row(self: &FolderModel, row: i32) -> i32;

        /// Whether `ancestor` is a row the folder at `row` sits in: a toggle that closes `ancestor` moves the keys inside it.
        #[qinvokable]
        #[cxx_name = "isAncestorRow"]
        fn is_ancestor_row(self: &FolderModel, ancestor: i32, row: i32) -> bool;

        /// The row the listed folder is highlighted on: its own row, or the nearest folder above it when a collapsed folder
        /// holds it (-1: none).
        #[qinvokable]
        #[cxx_name = "listedRow"]
        fn listed_row(self: &FolderModel) -> i32;

        /// Whether toggling a row would open its folder (it is shown closed, with folders in it): FolderTree's Right.
        #[qinvokable]
        #[cxx_name = "toggleOpens"]
        fn toggle_opens(self: &FolderModel, row: i32) -> bool;

        /// Whether toggling a row would close its folder (it is shown open): FolderTree's Left.
        #[qinvokable]
        #[cxx_name = "toggleCloses"]
        fn toggle_closes(self: &FolderModel, row: i32) -> bool;

        /// A row's key, as text: the same for a row while its folder is in the tree, so the tree holds the row by its folder
        /// and not its number (`rowOfKey`). Empty for no row.
        #[qinvokable]
        #[cxx_name = "keyOfRow"]
        fn key_of_row(self: &FolderModel, row: i32) -> QString;

        /// The row a key (`keyOfRow`) is shown on, -1 when it is not shown.
        #[qinvokable]
        #[cxx_name = "rowOfKey"]
        fn row_of_key(self: &FolderModel, key: &QString) -> i32;
    }
}
