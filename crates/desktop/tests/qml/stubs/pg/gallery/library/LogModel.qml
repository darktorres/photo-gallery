// A stub of the log view's model (crates/desktop/src/log_model.rs): the rows' roles, as a ListModel has them, with the window's
// properties, the calls the panel makes (counted or kept, so a test can tell what it asked for) and the two signals the window
// emits. The selection is answered from the rows, as the model answers it; the rest is the test's to set.
import QtQuick

ListModel {
    property bool ready: false
    property real windowStart: 0
    property real windowEnd: 0
    property real fileLength: 0
    property real selectedOffset: -1
    property string selectedText: ""
    property bool hasZone: true
    property int runCount: 0
    // The run selector's entries (the model's list of file names) and the index of this process's own run (-1: none).
    property var runNames: []
    property int currentRun: -1
    property int viewedRun: -1
    property int deletableCount: 0
    // Whether a page is read when it is asked for (the model answers true when one is).
    property bool canPage: true
    // The answer of the verbosity change: empty when it took.
    property string verbosityError: ""
    // What the panel asked for, kept or counted.
    property int headRequests: 0
    property int tailRequests: 0
    property int fractionRequests: 0
    property int previousRequests: 0
    property int nextRequests: 0
    property int deleteRequests: 0
    property int levelMask: 31
    property bool showSnapshots: false
    property string verbosityDirectives: ""
    property int openedRun: -1

    signal rowsShifted(delta: int)
    signal windowReplaced(atEnd: bool)

    function start() {
    }

    function showHead() {
        headRequests++;
    }

    function showTail() {
        tailRequests++;
    }

    function showFraction(fraction) {
        fractionRequests++;
    }

    function previousWindow() {
        previousRequests++;
        return canPage;
    }

    function nextWindow() {
        nextRequests++;
        return canPage;
    }

    function select(offset) {
        for (let i = 0; i < count; i++) {
            const r = get(i);
            if (r.offset === offset) {
                selectedOffset = offset;
                selectedText = r.detail !== "" ? r.message + "\n\n" + r.detail : r.message;
                return;
            }
        }
        unselect();
    }

    function unselect() {
        selectedOffset = -1;
        selectedText = "";
    }

    function offsetAt(row) {
        return row >= 0 && row < count ? get(row).offset : -1;
    }

    function setLevels(mask) {
        levelMask = mask;
    }

    function setShowSnapshots(show) {
        showSnapshots = show;
    }

    function runName(index) {
        return "run-" + index;
    }

    function runIsCurrent(index) {
        return index === 0;
    }

    function openRun(index) {
        openedRun = index;
    }

    function deleteOlderRuns() {
        deleteRequests++;
    }

    function setVerbosity(directives) {
        verbosityDirectives = directives;
        return verbosityError;
    }
}
