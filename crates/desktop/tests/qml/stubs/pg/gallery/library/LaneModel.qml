// Empty lane model for page-level QML tests.
import QtQuick

ListModel {
    property bool asking: false
    property bool settling: false
    function refresh() {}
}
