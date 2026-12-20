// Empty failed-files list for page-level QML tests.
import QtQuick

ListModel {
    property int total: 0
    property bool loading: false
    property string error: ""
    function show(pass) {
    }
}
