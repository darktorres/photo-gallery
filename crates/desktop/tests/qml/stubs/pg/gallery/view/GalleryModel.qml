// A stub of the GalleryModel (crates/desktop-gallery/src/bridges/gallery_bridge.rs) for the QML tests: the viewed item's values,
// as the viewer reads them. The real one is the Rust side of the window, a list model, so the stub is a list model too, with no
// rows: its count is 0, and a view made on it has no delegates (a plain object would be read as one row).
import QtQuick

ListModel {
    // The media kinds, as the real enum (gallery.rs MediaKind) names them.
    enum MediaKind {
        Image,
        Animated,
        Video
    }

    // The space between the cells, in pixels: the real one is the constant `pg_client::layout::GAP`.
    readonly property real gap: 4
    property int current: -1
    property int anchor: -1
    property int hidden: 0
    property bool holding: false
    property bool croppable: false
    property string selectionInfo: ""

    property string viewedKey: ""
    property var viewedNeighbourKeys: []
    property int viewedTurns: 0
    property int viewedRating: 0
    property int viewedFullWidth: 0
    property int viewedFullHeight: 0
    property int viewedKind: GalleryModel.Image
    property int viewedPlayerTurns: 0
    // The item the viewer shows (-1: none, and the viewer is closed).
    property int viewing: -1
    property bool viewedPlayerMirrored: false
    property real viewedFileId: 0
    property string viewedInfo: ""
    property rect viewedBorderBox: Qt.rect(0, 0, 0, 0)
    property real viewedRejectedTop: 0
    property real viewedRejectedBottom: 0
    property real viewedRejectedLeft: 0
    property real viewedRejectedRight: 0
    property bool viewedBorderMarked: false
    // The viewed item's verdict as a number (0 none), and whether it is marked as needing work.
    property int viewedVerdict: 0
    property bool viewedFix: false
    // Why the viewed item's fit failed (the window's FitError codes: 0 none).
    property int viewedFitError: 0
    // The viewed item's drive: its state (0 online, 1 offline, 2 unavailable, 3 not read yet) and its note (empty when online).
    property int viewedVolumeState: 0
    property string viewedVolumeNote: ""
    // The drives' legend, by volume id: each drive's state and note (the real ones are the model's volumeStates and volumeNotes).
    property list<int> volumeStates: []
    property list<string> volumeNotes: []
    // The list shown was asked for and could not be read (its rows are kept).
    property bool listingFailed: false
    // Whether the list is being read (GalleryGrid's empty-list message shows for no rows and no read).
    property bool loading: false
    // A rating was written for an item (the real one is emitted once the catalog and the file hold it).
    signal ratingWritten(int rating)
    // A verdict was written (its code, 0 for a clear), and the fix mark (whether it is now marked).
    signal verdictWritten(int verdict)
    signal fixWritten(bool on)
    // The list's read: another list is read and not shown yet, the one shown still grows, the rest of it could not be read;
    // whether the list read is sorted, and how much of it is read (-1: not known yet).
    property bool listReplacing: false
    property bool listGrowing: false
    property bool listIncomplete: false
    property bool listSorting: false
    property int listProgress: -1
    property int listTotal: -1
    signal aboutToLoad
    signal loaded(int index)
    signal partShown(bool first)
    signal listEnded
    signal aboutToLayOut
    signal laidOut

    // The calls that place the view or hold the parts, in order, each as [name, arguments...].
    property var calls: []
    signal listReloadRequested
    signal placeRequested(int item, bool contain)
    // The full-size image's URL (the real one comes from the Rust grammar: pg_client::image).
    property string viewedFullUrl: ""

    // The cut-borders calls of the page (askCutBorders, the dialog's confirmed): the real ones are the Rust invokables.
    function askCutBorders() {
        return 0;
    }
    function cutBordersConfirmed() {
        return 0;
    }
    function dropCutBorders() {
    }
    function saveCroppedCopiesPicked() {
        return 0;
    }
    function rowOf(index) {
        return -1;
    }
    function relayout(width, rowHeight) {
    }
    function placeList(index) {
        calls = calls.concat([["placeList", index]]);
    }
    function placeAt(item, contain) {
        calls = calls.concat([["placeAt", item, contain]]);
    }
    function holdParts(hold) {
        calls = calls.concat([["holdParts", hold]]);
    }
}
