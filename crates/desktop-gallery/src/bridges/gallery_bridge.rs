//! The cxx-qt bridge of [`crate::gallery`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::gallery_state::GalleryRust;

/// The Qt-facing side of `GalleryRust`: the `GalleryModel` QObject the library's QML list view binds to, with its
/// properties, signals and invokable methods.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        /// The Qt base class of `GalleryModel`: a list model whose rows the view reads through `data`, `rowCount` and `roleNames`.
        type QAbstractListModel;

        include!("cxx-qt-lib/qhash.h");
        /// The model's role names: the map from each role number to its name, as `roleNames` returns it.
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qmodelindex.h");
        /// A Qt model index: the position of one item in the model, given to `data`, `index` and `rowCount`.
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qvariant.h");
        /// A Qt variant: the value that `data` returns to the view for one role of one row.
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qstring.h");
        /// A Qt string: the text of the model's string properties and of its status-bar and viewer lines.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// A Qt string list: the keys of the items around the viewer's item (`viewedNeighbourKeys`).
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qrectf.h");
        /// A Qt rectangle of floats: the viewer's item's border box (`viewedBorderBox`).
        type QRectF = cxx_qt_lib::QRectF;
        include!("cxx-qt-lib/qlist.h");
        /// A Qt list of ints: the roles that `dataChanged` reports as changed.
        type QList_i32 = cxx_qt_lib::QList<i32>;
    }

    /// What the viewer shows of its item (`viewedKind`): a still, an animation or a video. QML compares it by name
    /// (`GalleryModel.Video`); the key map reads the int QML passes by these values (`keymap.rs`).
    #[qenum(GalleryModel)]
    enum MediaKind {
        Image,
        Animated,
        Video,
    }

    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        /// How many files the list holds: its row count.
        #[qproperty(i32, count, READ, WRITE, NOTIFY, FINAL)]
        /// How many rejected files the list left out (the hide): the top bar's and the empty list's "rejected hidden".
        #[qproperty(i32, hidden, READ, WRITE, NOTIFY, FINAL)]
        /// The space between the cells and between the rows, in pixels (`pg_client::layout::GAP`): the grid's spacing and
        /// margins. Fixed for the run.
        #[qproperty(f64, gap, READ, CONSTANT, FINAL)]
        /// How many of the listed files have borders found and not marked: what `saveCroppedCopies` crops. Read again
        /// with the revision (`bump_revision`).
        #[qproperty(i32, croppable, READ, WRITE, NOTIFY, FINAL)]
        /// Counts the changes to the rows and their state (`bump_revision`): a reader holding an older value knows its
        /// data is stale.
        #[qproperty(i32, revision, READ, WRITE, NOTIFY, FINAL)]
        /// A list asked for (`openList`) hasn't arrived yet; the one shown stays meanwhile.
        #[qproperty(bool, loading, READ, WRITE, NOTIFY, FINAL)]
        /// The list asked for has arrived, or the first part of it, and waits under the viewer: it is there and not shown, so
        /// it is not "loading" to the user. QML reads `loading && !holding`.
        #[qproperty(bool, holding, READ, WRITE, NOTIFY, FINAL)]
        /// Another list is being read, and nothing of it is shown yet: the one shown is the list before it.
        #[qproperty(bool, list_replacing, cxx_name = "listReplacing", READ, WRITE, NOTIFY, FINAL)]
        /// The list shown is still being read: more photos come after its last one.
        #[qproperty(bool, list_growing, cxx_name = "listGrowing", READ, WRITE, NOTIFY, FINAL)]
        /// The list shown is a part of one whose rest could not be read. It stays so until another list is shown.
        #[qproperty(bool, list_incomplete, cxx_name = "listIncomplete", READ, WRITE, NOTIFY, FINAL)]
        /// The list asked for last is sorted by something else than the name: nothing of it can be shown before all is read.
        #[qproperty(bool, list_sorting, cxx_name = "listSorting", READ, WRITE, NOTIFY, FINAL)]
        /// How much of the list that replaces or grows is read, in hundredths, rounded down; -1 until its length is known.
        #[qproperty(i32, list_progress, cxx_name = "listProgress", READ, WRITE, NOTIFY, FINAL)]
        /// How many files that list has when no filter leaves any out; -1 until that is known.
        #[qproperty(i32, list_total, cxx_name = "listTotal", READ, WRITE, NOTIFY, FINAL)]
        /// The list shown is the one asked for but it could not be read (`open_listing`): QML shows an error, not the
        /// folder's empty state. The photos stay only for a refresh of the folder shown; a list of another folder shows none.
        #[qproperty(bool, listing_failed, cxx_name = "listingFailed", READ, WRITE, NOTIFY, FINAL)]
        /// The selected item (-1: none): it follows its file to a new list. Set through `set_current_item`, which
        /// reads the selection's text again.
        #[qproperty(i32, current, READ, WRITE = set_current_item, NOTIFY, FINAL)]
        /// The status bar's text for the selected item: its info, and its rating's symbol after it. Empty with none.
        /// Read again with the selection and the revision.
        #[qproperty(QString, selection_info, cxx_name = "selectionInfo", READ, WRITE, NOTIFY, FINAL)]
        /// The viewer's item (-1: closed). While it is open, a list that arrives is held, and shown when it closes.
        #[qproperty(i32, viewing, READ, WRITE = set_viewing_holding, NOTIFY, FINAL)]
        /// The item a list read again keeps at the view's top, when the view does not hold the selected one: set in
        /// `aboutToLoad`, -1 else.
        #[qproperty(i32, anchor, READ, WRITE, NOTIFY, FINAL)]
        /// What the viewer shows of its item (`viewing`): set by `refresh_viewed` whenever the item or what it shows
        /// changes, and bound to by the viewer, which asks for none of them one by one.
        #[qproperty(QString, viewed_key, cxx_name = "viewedKey", READ, WRITE, NOTIFY, FINAL)]
        /// The keys of the items around the viewer's item, as `refresh_viewed` sets them.
        #[qproperty(QStringList, viewed_neighbour_keys, cxx_name = "viewedNeighbourKeys", READ, WRITE, NOTIFY, FINAL)]
        /// The viewer's item's quarter turns, as `refresh_viewed` sets them.
        #[qproperty(i32, viewed_turns, cxx_name = "viewedTurns", READ, WRITE, NOTIFY, FINAL)]
        /// The viewer's item's rating, as `refresh_viewed` sets it.
        #[qproperty(i32, viewed_rating, cxx_name = "viewedRating", READ, WRITE, NOTIFY, FINAL)]
        /// The viewer's item's full-size width in pixels.
        #[qproperty(i32, viewed_full_width, cxx_name = "viewedFullWidth", READ, WRITE, NOTIFY, FINAL)]
        /// The viewer's item's full-size height in pixels.
        #[qproperty(i32, viewed_full_height, cxx_name = "viewedFullHeight", READ, WRITE, NOTIFY, FINAL)]
        /// The viewer's item's media kind: an image, an animation or a video.
        #[qproperty(MediaKind, viewed_kind, cxx_name = "viewedKind", READ = read_viewed_kind, NOTIFY, FINAL)]
        /// The quarter turns Qt's player adds to show the viewer's file upright: the catalog rotation, the turns not yet
        /// written and, for an animation, the file's own orientation (`viewed_player_mirrored` says whether it is mirrored).
        #[qproperty(i32, viewed_player_turns, cxx_name = "viewedPlayerTurns", READ, WRITE, NOTIFY, FINAL)]
        /// Whether the viewer's animation is mirrored left-right before its turns (the file's EXIF orientation).
        #[qproperty(bool, viewed_player_mirrored, cxx_name = "viewedPlayerMirrored", READ, WRITE, NOTIFY, FINAL)]
        /// The viewer's item's file id in the catalog.
        #[qproperty(f64, viewed_file_id, cxx_name = "viewedFileId", READ, WRITE, NOTIFY, FINAL)]
        /// The viewer's item's URL at full size.
        #[qproperty(QString, viewed_full_url, cxx_name = "viewedFullUrl", READ, WRITE, NOTIFY, FINAL)]
        /// The viewer's item's status-bar line.
        #[qproperty(QString, viewed_info, cxx_name = "viewedInfo", READ, WRITE, NOTIFY, FINAL)]
        /// What is left of the viewer's item without its borders, as fractions of the image as shown.
        #[qproperty(QRectF, viewed_border_box, cxx_name = "viewedBorderBox", READ, WRITE, NOTIFY, FINAL)]
        /// Where the border detector's first rejected candidate at the top would have cut, as a fraction of the image from
        /// that edge; -1 for none.
        #[qproperty(f64, viewed_rejected_top, cxx_name = "viewedRejectedTop", READ, WRITE, NOTIFY, FINAL)]
        /// As `viewedRejectedTop`, at the bottom edge.
        #[qproperty(f64, viewed_rejected_bottom, cxx_name = "viewedRejectedBottom", READ, WRITE, NOTIFY, FINAL)]
        /// As `viewedRejectedTop`, at the left edge.
        #[qproperty(f64, viewed_rejected_left, cxx_name = "viewedRejectedLeft", READ, WRITE, NOTIFY, FINAL)]
        /// As `viewedRejectedTop`, at the right edge.
        #[qproperty(f64, viewed_rejected_right, cxx_name = "viewedRejectedRight", READ, WRITE, NOTIFY, FINAL)]
        /// Whether the viewer's item's borders are marked as not a border (the review).
        #[qproperty(bool, viewed_border_marked, cxx_name = "viewedBorderMarked", READ, WRITE, NOTIFY, FINAL)]
        /// The viewer's item's verdict as its code (1 reject, 2 maybe, 3 pick), 0 for none, as `refresh_viewed` sets it.
        #[qproperty(i32, viewed_verdict, cxx_name = "viewedVerdict", READ, WRITE, NOTIFY, FINAL)]
        /// Whether the viewer's item is marked as needing work, as `refresh_viewed` sets it.
        #[qproperty(bool, viewed_fix, cxx_name = "viewedFix", READ, WRITE, NOTIFY, FINAL)]
        /// Why the viewer's item's fit failed (`refresh_viewed`, `fit_outcome`): 0 none, 1 the original is unavailable,
        /// 2 it doesn't decode, 3 it was being rewritten past the wait. The viewer's HUD words it.
        #[qproperty(i32, viewed_fit_error, cxx_name = "viewedFitError", READ, WRITE, NOTIFY, FINAL)]
        /// Each volume's state code by its catalog id (0 online, 1 offline, 2 unavailable, 3 not read yet): the legend the
        /// cells look their item's volume up in (`ROLE_VOLUME_IDS`). Set when a mount change changes it (`volumes_changed`);
        /// no row changes.
        #[qproperty(QList_i32, volume_states, cxx_name = "volumeStates", READ, WRITE, NOTIFY, FINAL)]
        /// Each volume's tooltip by its catalog id, empty for an online volume.
        #[qproperty(QStringList, volume_notes, cxx_name = "volumeNotes", READ, WRITE, NOTIFY, FINAL)]
        /// The viewer's item's volume state code, as `refresh_viewed` sets it.
        #[qproperty(i32, viewed_volume_state, cxx_name = "viewedVolumeState", READ, WRITE, NOTIFY, FINAL)]
        /// The viewer's item's volume tooltip, empty while its volume is online, as `refresh_viewed` sets it.
        #[qproperty(QString, viewed_volume_note, cxx_name = "viewedVolumeNote", READ, WRITE, NOTIFY, FINAL)]
        type GalleryModel = super::GalleryRust;
    }

    impl cxx_qt::Threading for GalleryModel {}

    unsafe extern "RustQt" {
        fn set_viewing_holding(self: Pin<&mut GalleryModel>, value: i32);
        fn set_current_item(self: Pin<&mut GalleryModel>, value: i32);
        fn read_viewed_kind(self: &GalleryModel) -> MediaKind;

        /// Another list, or the same one read again, is about to take the place of the one shown: the last moment to set
        /// `anchor`. `partShown` or `loaded` follows.
        #[qsignal]
        #[cxx_name = "aboutToLoad"]
        fn about_to_load(self: Pin<&mut GalleryModel>);

        /// The list read again is shown, whole. `index`: where `anchor`'s item is now (-1: not kept, or gone).
        #[qsignal]
        fn loaded(self: Pin<&mut GalleryModel>, index: i32);

        /// A part of another list is shown: in place of the one before when it is the `first`, else after its last photo.
        #[qsignal]
        #[cxx_name = "partShown"]
        fn part_shown(self: Pin<&mut GalleryModel>, first: bool);

        /// The list shown is as whole as it gets: its last part is shown, or the rest of it could not be read
        /// (`listIncomplete`), or it could not be read again and stays as it was.
        #[qsignal]
        #[cxx_name = "listEnded"]
        fn list_ended(self: Pin<&mut GalleryModel>);

        /// The scroll bar is held, or let go: no part is put in while it is, since a list that grows moves away under it.
        #[qinvokable]
        #[cxx_name = "holdParts"]
        fn hold_parts(self: Pin<&mut GalleryModel>, hold: bool);

        /// The rows are about to be laid out again, at another size or after a turn: the last moment to choose the photo the
        /// view holds.
        #[qsignal]
        #[cxx_name = "aboutToLayOut"]
        fn about_to_lay_out(self: Pin<&mut GalleryModel>);

        /// The rows are laid out again: the window places the view.
        #[qsignal]
        #[cxx_name = "laidOut"]
        fn laid_out(self: Pin<&mut GalleryModel>);

        /// The window asks for the list again: a Reject was written from the viewer while the list hides rejects, and
        /// the viewer has closed. The list read again leaves the rejected file out (`Shell::reload_list`).
        #[qsignal]
        #[cxx_name = "listReloadRequested"]
        fn emit_list_reload_requested(self: Pin<&mut GalleryModel>);

        /// A rating was written for a file (`rating`: the stars, 0 for none). Sent only when the write is made: the
        /// viewer's rating popup shows it then.
        #[qsignal]
        #[cxx_name = "ratingWritten"]
        fn emit_rating_written(self: Pin<&mut GalleryModel>, rating: i32);

        /// A verdict was written for a file (`verdict`: 1 reject, 2 maybe, 3 pick, 0 for none). Sent only when the write is
        /// made: the viewer's popup shows it then.
        #[qsignal]
        #[cxx_name = "verdictWritten"]
        fn emit_verdict_written(self: Pin<&mut GalleryModel>, verdict: i32);

        /// A fix mark was written for a file (`on`: the mark is set). Sent only when the write is made: the viewer's popup
        /// shows it then.
        #[qsignal]
        #[cxx_name = "fixWritten"]
        fn emit_fix_written(self: Pin<&mut GalleryModel>, on: bool);

        #[qinvokable]
        #[cxx_override]
        fn data(self: &GalleryModel, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &GalleryModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &GalleryModel, parent: &QModelIndex) -> i32;

        /// Inherited from `QAbstractListModel`: starts a model reset, called before the rows are replaced.
        #[inherit]
        #[cxx_name = "beginResetModel"]
        fn begin_reset_model(self: Pin<&mut GalleryModel>);

        /// Inherited from `QAbstractListModel`: ends a model reset, called once the rows are replaced.
        #[inherit]
        #[cxx_name = "endResetModel"]
        fn end_reset_model(self: Pin<&mut GalleryModel>);

        /// Inherited from `QAbstractListModel`: starts an insertion of the rows `first` to `last` under `parent`, called before
        /// they are added.
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        fn begin_insert_rows(self: Pin<&mut GalleryModel>, parent: &QModelIndex, first: i32, last: i32);

        /// Inherited from `QAbstractListModel`: ends an insertion of rows, called once the rows are added.
        #[inherit]
        #[cxx_name = "endInsertRows"]
        fn end_insert_rows(self: Pin<&mut GalleryModel>);

        /// Inherited from `QAbstractListModel`: starts a removal of the rows `first` to `last` under `parent`, called before
        /// they are removed.
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        fn begin_remove_rows(self: Pin<&mut GalleryModel>, parent: &QModelIndex, first: i32, last: i32);

        /// Inherited from `QAbstractListModel`: ends a removal of rows, called once the rows are gone.
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        fn end_remove_rows(self: Pin<&mut GalleryModel>);

        /// Inherited from `QAbstractListModel`: tells the view that the data of the rows from `top_left` to `bottom_right`
        /// changed in the `roles` given. No rows are added or removed.
        #[inherit]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut GalleryModel>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QList_i32,
        );

        /// Inherited from `QAbstractListModel`: the model index of the item at `row` and `column` under `parent`.
        #[inherit]
        fn index(self: &GalleryModel, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;

        /// The viewport's width and the target row height (the runtime thumbnail size) are these from now on. The rows follow,
        /// at once or a moment later for a long list, between `aboutToLayOut` and `laidOut`.
        #[qinvokable]
        fn relayout(self: Pin<&mut GalleryModel>, width: f64, row_height: f64);

        /// The list read again is shown: where the view goes (`placeRequested`), given the item that was at its top (-1: it holds
        /// the current one).
        #[qinvokable]
        #[cxx_name = "placeList"]
        fn place_list(self: Pin<&mut GalleryModel>, anchor: i32);

        /// The view goes to `item` (`placeRequested`): contained in the view when `contain`, else with it at the top.
        #[qinvokable]
        #[cxx_name = "placeAt"]
        fn place_at(self: Pin<&mut GalleryModel>, item: i32, contain: bool);

        /// The view goes to `item` (-1: the top of the list): contained in the view when `contain`, else at its top.
        #[qsignal]
        #[cxx_name = "placeRequested"]
        fn place_requested(self: Pin<&mut GalleryModel>, item: i32, contain: bool);

        /// Save cropped copies of the listed files whose borders were found (and not marked) into the folder the picker
        /// chose for them (`FolderPicker`, `FolderPicker.SaveCrops`), in the background (the library's crop pass). Returns how many it
        /// asked for.
        #[qinvokable]
        #[cxx_name = "saveCroppedCopiesPicked"]
        fn save_cropped_copies_picked(self: &GalleryModel) -> i32;

        /// The cut dialog opens: how many files it says its borders come off (the listed files with borders found). Those files
        /// are kept for the answer.
        #[qinvokable]
        #[cxx_name = "askCutBorders"]
        fn ask_cut_borders(self: Pin<&mut GalleryModel>) -> i32;

        /// The user confirmed cutting the borders off the originals (CutBordersDialog): the library rewrites the files
        /// `askCutBorders` counted in place, in the background, whatever the list holds by now. Returns how many it asked for.
        #[qinvokable]
        #[cxx_name = "cutBordersConfirmed"]
        fn cut_borders_confirmed(self: Pin<&mut GalleryModel>) -> i32;

        /// The cut dialog was closed without a choice: the files kept for its answer are let go.
        #[qinvokable]
        #[cxx_name = "dropCutBorders"]
        fn drop_cut_borders(self: Pin<&mut GalleryModel>);

        #[qinvokable]
        #[cxx_name = "rowOf"]
        fn row_of(self: &GalleryModel, item: i32) -> i32;
    }

    // The model's constructor: Qt makes it, and `Initialize` (gallery.rs) registers it as the window's model. Declared
    // here, as cxx-qt requires for a custom constructor.
    impl cxx_qt::Constructor<()> for GalleryModel {}
}
