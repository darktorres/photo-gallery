// The fill of a list's row, one look for every list: the chosen row (blue, with a bar at its left), the chosen row while the keys
// are elsewhere (grey), the row under the pointer, and a ring for the keys' row in a list that marks another row as chosen.
import QtQuick

Rectangle {
    id: fill
    property bool chosen: false
    property bool idle: false
    property bool hovered: false
    property bool keyed: false
    // What an unmarked row is drawn with: nothing, a list's alternate row, or a pinned row's opaque fill.
    property color rest: "transparent"
    anchors.fill: parent
    radius: Theme.radius
    color: fill.chosen ? Theme.chosenRow : fill.idle ? Theme.currentRow : fill.hovered ? Theme.hoverFill : fill.rest
    border.width: fill.keyed ? 2 : 0
    border.color: Theme.selectionOutline
    Rectangle {
        visible: fill.chosen
        width: 3
        height: parent.height - 8
        y: 4
        radius: width / 2
        color: Theme.accent
    }
}
