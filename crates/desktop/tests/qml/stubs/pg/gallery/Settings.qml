// A stub of the Settings object (the window's preferences): what the viewer and the filter panel read.
import QtQuick

QtObject {
    property bool realSize: false
    // The filter panel's style (the index in FilterStyle::ALL), which the panel's switch sets.
    property int filterStyle: 0
    // The rest of the real Settings (crates/desktop-shared/src/bridges/settings_bridge.rs), at their defaults: the page binds
    // them, and a test sets the ones it needs.
    property bool writeBack: false
    property bool detectBorders: false
    property bool detectDuplicates: false
    property bool thumbCache: false
    property int yandexMarkCount: 0
    property string yandexMarksFolder: ""
    property string yandexMarksFolderUrl: ""

    function refreshYandexMarkCount() {
    }
    function clearYandexMarks() {
    }
}
