// A stub of the FolderPicker (crates/desktop/src/bridges/picker_bridge.rs): its purposes, and the picker's properties, signals
// and invokables, for the tests of the folder pick (FolderPicking). The real one is the Rust picker; these tests ask nothing
// of it, and its purposes are the bridge's enum, in the same order.
import QtQuick

QtObject {
    enum Purpose {
        AddFolder,
        SaveCrops,
        YandexSave
    }

    property var names: []
    property string here: ""
    property string listError: ""
    property int focusRow: -1

    signal done(int purpose)
    signal openInApp(int purpose)
    signal failed(int purpose, string message)

    function pick(purpose) {
    }
    function chooseCommandLine(purpose) {
    }
    function up() {
    }
    function enter(row) {
    }
    function choose(row) {
    }
    function chooseHere() {
    }
    function cancel() {
    }
}
