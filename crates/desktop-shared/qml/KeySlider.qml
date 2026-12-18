// A slider of the window's one set of controls (plan 2.1). It takes the keys by Tab, never by a click, so dragging it leaves the
// keys where they were. The arrows move it (a held arrow keeps moving it). Escape and Enter are not taken here: they go on to
// the layer. It shows a ring while it has the keyboard. A site whose keys belong to the viewer sets `focusPolicy` itself.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

Slider {
    id: control

    focusPolicy: Qt.TabFocus

    // The ring of keyboard focus: shown only while the keys are on this slider.
    Rectangle {
        anchors.fill: parent
        anchors.margins: -2
        visible: control.visualFocus
        color: "transparent"
        border.color: Theme.selectionOutline
        border.width: 2
        radius: 3
        z: 1
    }
}
