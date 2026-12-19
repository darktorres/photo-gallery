// A slider of the window's one set of controls (plan 2.1). It takes the keys by Tab, never by a click, so dragging it leaves the
// keys where they were. The arrows move it (a held arrow keeps moving it). Escape and Enter are not taken here: they go on to
// the layer. It shows a ring while it has the keyboard. A site whose keys belong to the viewer sets `focusPolicy` itself.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

Slider {
    id: control

    focusPolicy: Qt.TabFocus
    opacity: control.enabled ? 1 : Theme.offOpacity

    implicitHeight: Theme.controlHeight
    background: Rectangle {
        x: control.leftPadding
        y: (control.height - height) / 2
        width: control.availableWidth
        height: 4
        radius: height / 2
        implicitWidth: 100
        color: Theme.controlEdge
        Rectangle {
            width: control.visualPosition * parent.width
            height: parent.height
            radius: height / 2
            color: Theme.accent
        }
    }
    handle: Rectangle {
        x: control.leftPadding + control.visualPosition * (control.availableWidth - width)
        y: (control.height - height) / 2
        width: 14
        height: 14
        radius: width / 2
        color: control.pressed ? Theme.accentHover : Theme.paletteText
    }

    // The ring of keyboard focus: shown only while the keys are on this slider.
    FocusRing {
        shown: control.visualFocus
    }
}
