// A stub of the inbox's model (crates/desktop/src/notices.rs): its roles are a ListModel's, and the properties and calls
// the QML uses are here. The calls do nothing; a test sets the properties it needs.
import QtQuick

ListModel {
    property int unread: 0
    property int passes: 0
    property string toast: ""
    property int toastLevel: 0
    // A copy's text is being read for the clipboard.
    property bool copying: false
    // The selected entry (the real model holds the selection by its key): none at first.
    property int selectedRow: -1
    property string selectedKey: ""
    property string selectedText: ""
    property string selectedTitle: ""
    property string selectedSource: ""
    property int selectedLevel: -1
    property real selectedUpdated: 0
    property int selectedPass: -1
    property real selectedSerial: 0
    property real selectedCount: 0
    property bool selectedCanRetry: false
    property bool selectedCanShowFiles: false
    property bool detailsOpen: false
    // A ledger's failed files are to be read again (the pass whose ledger entry was opened).
    signal filesRequested(int pass)

    function select(row) {
    }
    function unselect() {
    }
    function setDetailsOpen(open) {
    }
    function dismissSelected() {
    }
    function retrySelected() {
    }

    function start() {
    }
    function setViewing(open, active) {
    }
    function dismiss(row) {
    }
    function dismissAll() {
    }
    function copy(row) {
    }
    function dismissToast() {
    }
    function poke() {
    }
    function rowOfKey(key) {
        return -1;
    }
    function passKey(pass) {
        return "";
    }
    function passOfCode(code) {
        return -1;
    }
    function retry(row) {
    }
}
