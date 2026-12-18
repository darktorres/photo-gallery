// A tool button of the window's one set of controls (plan 2.1): the same keys as KeyButton. It takes the keys by Tab, never by a
// click. Enter and Space press it once per press (a held key's repeats do nothing). Everything else goes on to the layer. A
// site that must stay out of the focus chain sets `focusPolicy` itself (the viewer's transport does). It shows a ring while it
// has the keyboard.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

ToolButton {
    id: control

    focusPolicy: Qt.TabFocus

    Keys.onPressed: event => {
        const plain = (event.modifiers & ~Qt.KeypadModifier) === Qt.NoModifier;
        if (!plain || (event.key !== Qt.Key_Return && event.key !== Qt.Key_Enter && event.key !== Qt.Key_Space))
            return;
        if (!event.isAutoRepeat)
            control.click();
        event.accepted = true;
    }

    // The ring of keyboard focus: shown only while the keys are on this button.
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
