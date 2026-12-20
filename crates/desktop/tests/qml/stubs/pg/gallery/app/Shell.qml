// A stub of the Shell QObject (crates/desktop/src/shell.rs). Only what the viewer and the page call: `viewerStep` clamps a
// step to the list, as pg_client's Input does (`viewer_step`); the list's length is `count`, which a test sets.
// `devMode` and `globalAction` are the page's (its shortcuts and the log view's button).
import QtQuick

QtObject {
    property int count: 0
    // Dev mode is on (the log view's button shows); the window's global actions do nothing here.
    property bool devMode: false
    property string folder: ""
    property int rowHeight: 100
    property int minRowHeight: 40
    property int maxRowHeight: 400
    property bool filtersOpen: false
    property bool showBorders: false
    property bool recursive: false
    property int folderKind: 0
    property bool descending: false
    property var savedViews: []
    property var rs: ({})
    property int reloadCalls: 0
    property int startCalls: 0

    signal listingChanged
    signal started
    signal libraryStartDue
    signal relayoutDue
    signal selectRequested(int index)
    signal testStep(int kind, int index, real value, string text)
    signal foldersReloadRequested
    signal similarRequested(real fileId)
    signal similarCommandLineRequested
    signal viewerRequested(int index)
    signal panelOpenRequested(int kind, int expandPass)
    signal panelCloseRequested(int kind)
    signal viewerCloseRequested
    signal revealShown

    // The calls the page makes on the core, in order, each as [name, arguments...]: the grid's keys, and the viewer's
    // gestures (rating, verdict, fix mark). A test reads them and clears them. The core decides the keys: this stub takes none.
    property var calls: []
    // Reveal in the file manager: under way, and its last error.
    property bool revealing: false
    property string revealError: ""
    // The page shows a notice when a refused action is asked for (the borders, the options).
    signal bordersRefused
    signal optionsRefused

    function keyPressed(key, modifiers, autoRepeat) {
        calls = calls.concat([["keyPressed", key, modifiers, autoRepeat]]);
        return false;
    }
    function rate(item, rating) {
        calls = calls.concat([["rate", item, rating]]);
    }
    function setVerdict(item, verdict) {
        calls = calls.concat([["setVerdict", item, verdict]]);
    }
    function setVerdictInViewer(item, verdict) {
        calls = calls.concat([["setVerdictInViewer", item, verdict]]);
    }
    function toggleFixInViewer(item) {
        calls = calls.concat([["toggleFixInViewer", item]]);
    }
    function select(index) {
        calls = calls.concat([["select", index]]);
    }

    function globalAction(code) {
    }

    function sortIndex() {
        return 0;
    }

    function viewerStep(from, d) {
        return Math.max(0, Math.min(count - 1, from + d));
    }
    function setScale(scale) {
    }
    function gridResized(width) {
    }
    // What the page says of the list it shows, in order with the other calls.
    function listGrew(count) {
        calls = calls.concat([["listGrew", count]]);
    }
    function listShown(count) {
        calls = calls.concat([["listShown", count]]);
    }
    function listPositioned() {
        calls = calls.concat([["listPositioned"]]);
    }
    function viewMoved() {
        calls = calls.concat([["viewMoved"]]);
    }
    function reloadList() {
        reloadCalls++;
        Qt.callLater(() => started());
    }
    function currentChanged(index) {
    }
    function flush() {
    }
    function runTestHooks() {
    }
    function runLibraryHooks() {
    }
    // How many times the page asked to flip the hide of the rejected files ("Show rejected too").
    property int rejectedFlips: 0
    function showRejected() {
        rejectedFlips++;
    }
    function setPanelShown(kind, shown) {
    }
    function setViewerOpen(open) {
    }
    function layersChanged() {
    }
}
