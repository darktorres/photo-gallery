//! The cxx-qt bridge of [`crate::yandex`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::yandex_state::YandexSearchRust;

/// The `YandexSearch` QObject (the reverse image search's results and preview) and its bridge to Qt.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        /// Qt's list model base class, which `YandexSearch` derives from (its `#[base]`).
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
        include!("cxx-qt-lib/qlist.h");
        /// A list of role numbers, for `dataChanged` to say which roles changed.
        type QList_i32 = cxx_qt_lib::QList<i32>;
        include!("cxx-qt-lib/qstring.h");
        /// A Qt string, for the text the QML side passes in and reads back.
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qproperty(bool, busy, READ, WRITE, NOTIFY, FINAL)]
        #[qproperty(QString, status, READ, WRITE, NOTIFY, FINAL)]
        /// Yandex's results page for the search on screen, as a browser opens it (`""` while there are no results).
        #[qproperty(QString, search_page_url, cxx_name = "searchPageUrl", READ, WRITE, NOTIFY, FINAL)]
        /// The results are the model's rows: the other sizes first, then the similar images.
        #[qproperty(i32, other_count, cxx_name = "otherCount", READ, WRITE, NOTIFY, FINAL)]
        #[qproperty(i32, similar_count, cxx_name = "similarCount", READ, WRITE, NOTIFY, FINAL)]
        /// Results picked to be saved, and how many of each group are (its header's count).
        #[qproperty(i32, picked_count, cxx_name = "pickedCount", READ, WRITE, NOTIFY, FINAL)]
        #[qproperty(i32, other_picked, cxx_name = "otherPicked", READ, WRITE, NOTIFY, FINAL)]
        #[qproperty(i32, similar_picked, cxx_name = "similarPicked", READ, WRITE, NOTIFY, FINAL)]
        /// The width the results are laid out in: the panel sets it to its list's width, and they are laid out again.
        #[qproperty(f64, layout_width, cxx_name = "layoutWidth", READ, WRITE = set_layout_width, NOTIFY, FINAL)]
        /// The height of each group's block of frames: the other sizes', and the similar images'.
        #[qproperty(f64, other_height, cxx_name = "otherHeight", READ, WRITE, NOTIFY, FINAL)]
        #[qproperty(f64, similar_height, cxx_name = "similarHeight", READ, WRITE, NOTIFY, FINAL)]
        /// The result the preview shows (-1: none). Setting it refreshes the four properties below.
        #[qproperty(i32, preview_item, cxx_name = "previewItem", READ, WRITE = set_preview_item, NOTIFY, FINAL)]
        /// What the preview shows of its item: its picture's URL (`""` for none), its file's size in pixels as it
        /// decodes (0 until the file is in), and whether it is picked.
        #[qproperty(QString, preview_url, cxx_name = "previewUrl", READ, WRITE, NOTIFY, FINAL)]
        /// The pictures of the previous and the next result (`""` when there is no other one): the preview loads them
        /// hidden, so a step shows its picture at once.
        #[qproperty(QString, preview_prev_url, cxx_name = "previewPrevUrl", READ, WRITE, NOTIFY, FINAL)]
        #[qproperty(QString, preview_next_url, cxx_name = "previewNextUrl", READ, WRITE, NOTIFY, FINAL)]
        #[qproperty(i32, preview_width, cxx_name = "previewWidth", READ, WRITE, NOTIFY, FINAL)]
        #[qproperty(i32, preview_height, cxx_name = "previewHeight", READ, WRITE, NOTIFY, FINAL)]
        #[qproperty(bool, preview_picked, cxx_name = "previewPicked", READ, WRITE, NOTIFY, FINAL)]
        /// The URL of the preview's item's original when the item is an animation, `""` otherwise: the animation player
        /// plays it, so "animated" and its URL are one value. Set last (after the turn below) when the preview refreshes.
        #[qproperty(QString, preview_animation_url, cxx_name = "previewAnimationUrl", READ, WRITE, NOTIFY, FINAL)]
        /// The mirror and the quarter turns of the preview's item's file (its EXIF orientation, `Orientation::parts`): how
        /// the animation's frames are turned, as the still is.
        #[qproperty(bool, preview_mirrored, cxx_name = "previewMirrored", READ, WRITE, NOTIFY, FINAL)]
        #[qproperty(i32, preview_turns, cxx_name = "previewTurns", READ, WRITE, NOTIFY, FINAL)]
        type YandexSearch = super::YandexSearchRust;
    }

    impl cxx_qt::Threading for YandexSearch {}

    unsafe extern "RustQt" {
        fn set_preview_item(self: Pin<&mut YandexSearch>, value: i32);

        /// The preview's previous (-1) or next (1) result, wrapping round the results.
        #[qinvokable]
        #[cxx_name = "stepPreview"]
        fn step_preview(self: Pin<&mut YandexSearch>, by: i32);

        /// The result a key step takes the keys to from `item`: 0 left, 1 right, 2 up, 3 down, in the panel's layout, with the
        /// similar images' block `secondTop` below the other sizes'. -1 where the step leaves the results.
        #[qinvokable]
        #[cxx_name = "neighbor"]
        fn neighbor(self: &YandexSearch, item: i32, step: i32, second_top: f64) -> i32;

        fn set_layout_width(self: Pin<&mut YandexSearch>, value: f64);

        /// Upload the catalog's file `file_id` (a real, as QML holds file ids) and read its other sizes and similar images.
        #[qinvokable]
        #[cxx_name = "searchFile"]
        fn search_file(self: Pin<&mut YandexSearch>, file_id: f64);

        /// Upload the photo the command line names (`--find-similar=<path>`), as `searchFile` does for a catalog file.
        #[qinvokable]
        #[cxx_name = "searchCommandLine"]
        fn search_command_line(self: Pin<&mut YandexSearch>);

        #[qinvokable]
        #[cxx_override]
        fn data(self: &YandexSearch, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &YandexSearch) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &YandexSearch, parent: &QModelIndex) -> i32;

        /// Starts a model reset: the views drop their rows until `endResetModel` says the new rows are in.
        #[inherit]
        #[cxx_name = "beginResetModel"]
        fn begin_reset_model(self: Pin<&mut YandexSearch>);

        /// Ends a model reset started by `beginResetModel`, once the rows are in place.
        #[inherit]
        #[cxx_name = "endResetModel"]
        fn end_reset_model(self: Pin<&mut YandexSearch>);

        /// Remove the rows `first..=last` (the model's own signal: the state changes between this and `endRemoveRows`).
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        fn begin_remove_rows(self: Pin<&mut YandexSearch>, parent: &QModelIndex, first: i32, last: i32);

        /// Ends a row removal started by `beginRemoveRows`, once the rows are gone from the model.
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        fn end_remove_rows(self: Pin<&mut YandexSearch>);

        /// Tells the views the data changed in the rows from `top_left` to `bottom_right`, for the `roles` given.
        #[inherit]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut YandexSearch>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QList_i32,
        );

        /// The index of the item at `row` and `column` under `parent`, as the views ask for it.
        #[inherit]
        fn index(self: &YandexSearch, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;

        /// Pick a result to be saved, or unpick it. It becomes the anchor of the next `pickTo`.
        #[qinvokable]
        #[cxx_name = "togglePick"]
        fn toggle_pick(self: Pin<&mut YandexSearch>, item: i32);

        /// Shift-click: every result from the anchor (the last one toggled) to `item` takes the anchor's state, picked
        /// or not. Without an anchor, toggles `item`.
        #[qinvokable]
        #[cxx_name = "pickTo"]
        fn pick_to(self: Pin<&mut YandexSearch>, item: i32);

        /// Pick (or unpick) the `count` results from `first`: a group's Select all and Select none.
        #[qinvokable]
        #[cxx_name = "setPicked"]
        fn set_picked(self: Pin<&mut YandexSearch>, first: i32, count: i32, picked: bool);

        /// Show `text` as the status line: the save's folder dialog failed (the picker's `failed`), and says why.
        #[qinvokable]
        #[cxx_name = "showFailure"]
        fn show_failure(self: Pin<&mut YandexSearch>, text: &QString);

        /// Save the picked results into the folder the picker chose for them (`FolderPicker`, purpose 2).
        #[qinvokable]
        #[cxx_name = "downloadPicked"]
        fn download_picked(self: Pin<&mut YandexSearch>);

        /// Mark the picture of the result `item` unavailable: its results come off the grid, here and in every later search.
        #[qinvokable]
        #[cxx_name = "markUnavailable"]
        fn mark_unavailable(self: Pin<&mut YandexSearch>, item: i32);
    }
}
