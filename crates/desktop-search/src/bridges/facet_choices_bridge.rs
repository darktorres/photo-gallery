//! The cxx-qt bridge of [`crate::facet_choices`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::facet_choices_state::FacetChoicesRust;

/// The `FacetChoices` QObject (one list facet's rows in the filter bar) and its bridge to Qt.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        /// Qt's list model base class, which `FacetChoices` derives from (its `#[base]`).
        type QAbstractListModel;

        include!("cxx-qt-lib/qhash.h");
        /// The model's role names, as `roleNames` returns them: each role's number and its name.
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qmodelindex.h");
        /// A position in the model (a row and column under a parent), as the model's methods take it.
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qvariant.h");
        /// One role's value of a row, as `data` returns it to QML.
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qstring.h");
        /// A Qt string, for the text the QML side passes in and reads back.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qlist.h");
        /// A list of role numbers, for `dataChanged` to say which roles changed.
        type QList_i32 = cxx_qt_lib::QList<i32>;
    }

    /// A list facet of the filter bar, as QML names it (`FacetChoices.Types`); maps to `pg_model::query::ListFacet` in
    /// `facet_choices::list_facet`. Its values are in the bar's order (`pg_client::facets::ALL`).
    #[qenum(FacetChoices)]
    enum ChoiceFacet {
        /// The media types.
        Types,
        /// The shapes.
        Shapes,
        /// The import statuses.
        Status,
        /// The borders values.
        Borders,
        /// The ratings.
        Ratings,
        /// The verdicts: unjudged, then reject, maybe and pick.
        Verdicts,
        /// The extensions of the folder.
        Exts,
    }

    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        /// Which list the rows are. Set it once.
        #[qproperty(ChoiceFacet, facet, READ = get_facet, WRITE = set_facet, FINAL)]
        type FacetChoices = super::FacetChoicesRust;
    }

    unsafe extern "RustQt" {
        fn set_facet(self: Pin<&mut FacetChoices>, value: ChoiceFacet);
        fn get_facet(self: &FacetChoices) -> ChoiceFacet;

        /// Rebuild the rows from the listing's query and the counts (after a change to either).
        #[qinvokable]
        fn refresh(self: Pin<&mut FacetChoices>);

        #[qinvokable]
        #[cxx_override]
        fn data(self: &FacetChoices, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &FacetChoices) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &FacetChoices, parent: &QModelIndex) -> i32;

        /// The largest count among the rows whose count is current: a count bar's full length (0 when none is).
        #[qinvokable]
        fn largest(self: &FacetChoices) -> i32;

        /// How many rows the list has: the choices QML counts, and reads by position (`labelAt`, `countAt`).
        #[qinvokable]
        fn size(self: &FacetChoices) -> i32;

        /// The label of the row at `row` ("" when there is none): a search among the choices reads it.
        #[qinvokable]
        #[cxx_name = "labelAt"]
        fn label_at(self: &FacetChoices, row: i32) -> QString;

        /// The count of the row at `row` (0 when there is none).
        #[qinvokable]
        #[cxx_name = "countAt"]
        fn count_at(self: &FacetChoices, row: i32) -> i32;

        /// Starts a model reset: the views drop their rows until `endResetModel` says the new rows are in.
        #[inherit]
        #[cxx_name = "beginResetModel"]
        fn begin_reset_model(self: Pin<&mut FacetChoices>);

        /// Ends a model reset started by `beginResetModel`, once the rows are in place.
        #[inherit]
        #[cxx_name = "endResetModel"]
        fn end_reset_model(self: Pin<&mut FacetChoices>);

        /// The index of the item at `row` and `column` under `parent`, as the views ask for it.
        #[inherit]
        fn index(self: &FacetChoices, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;

        /// Tells the views the data changed in the rows from `top_left` to `bottom_right`, for the `roles` given.
        #[inherit]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut FacetChoices>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QList_i32,
        );
    }
}
