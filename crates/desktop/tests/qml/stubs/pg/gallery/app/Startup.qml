// A stub of the app's open (crates/desktop/src/startup.rs), with the same names. A test sets what the opening says and reads
// what was asked of it: how many times it was refreshed, tried again and stopped.
import QtQuick

QtObject {
    property bool opened: false
    property bool failed: false
    property string reason: ""
    property bool closing: false
    property string step: ""
    property string count: ""
    property real fraction: -1
    property int elapsed: 0
    property string folderUrl: ""
    property bool posed: false

    property int refreshes: 0
    property int tries: 0
    property int stops: 0

    signal over(status: int)

    function refresh() {
        refreshes++;
    }

    // As the real one: a failure is left, and the opening is in progress again.
    function tryAgain() {
        tries++;
        failed = false;
    }

    function close() {
        stops++;
        closing = true;
    }
}
