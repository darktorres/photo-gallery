// The ring of keyboard focus round a control: 2 px, with a 2 px gap.
import QtQuick

Rectangle {
    id: ring
    property bool shown: false
    property real corner: Theme.radius
    anchors.fill: parent
    anchors.margins: -4
    visible: ring.shown
    color: "transparent"
    border.color: Theme.selectionOutline
    border.width: 2
    radius: ring.corner + 4
    z: 1
}
