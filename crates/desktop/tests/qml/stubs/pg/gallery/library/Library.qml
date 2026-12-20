// Test double for the library job. Its generated API is described by pg.gallery.library/plugin.qmltypes.
import QtQuick

QtObject {
    property list<string> roots: []
    property list<string> keptRemovals: []
    property list<string> removingRemovals: []
    property bool busy: false
    property bool scanPending: false
    property string writeStatus: ""
    property bool writeFailed: false

    signal scanned
    signal imported
    signal progressed
    signal filesChanged

    function start() {
    }
    function addPicked() {
    }
    function refreshDrives() {
    }
    function askRemove(row) {
        return "";
    }
    function confirmRemove() {
    }
    function askDiscard(row) {
        return "";
    }
    function confirmDiscard() {
    }
    function rescan() {
    }
    function rescanRoot(row) {
    }
    function setLanePaused(number, paused) {
    }
}
