// The inset pane a list stands in: darker than the panel, with an edge. What it holds stands clear of the edge.
import QtQuick

Rectangle {
    default property alias inside: inner.data
    radius: Theme.paneRadius
    color: Theme.paletteBase
    border.color: Theme.divider
    Item {
        id: inner
        anchors.fill: parent
        anchors.margins: 4
    }
}
