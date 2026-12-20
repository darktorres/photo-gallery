// Empty lane model for page-level QML tests: the rows are a ListModel's, and the task indicator's summary is set by the page
// tests (summaryText, summaryKind, summaryFailed: the properties the Rust model has, src/lane_model.rs).
import QtQuick

ListModel {
    property bool asking: false
    property bool settling: false
    property string summaryText: ""
    property int summaryFailed: 0
    property int summaryKind: -1
    function refresh() {
    }
}
