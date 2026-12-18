// A check box of the window's one set of controls (plan 2.1). It takes the keys by Tab, never by a click, so a click leaves the
// keys where they were. Enter and Space toggle it once per press, however long they are held (a held key's repeats do nothing).
// Everything else goes on to the layer. It shows a ring while it has the keyboard.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

CheckBox {
    id: control

    focusPolicy: Qt.TabFocus

    Keys.onPressed: event => {
        const plain = (event.modifiers & ~Qt.KeypadModifier) === Qt.NoModifier;
        if (!plain || (event.key !== Qt.Key_Return && event.key !== Qt.Key_Enter && event.key !== Qt.Key_Space))
            return;
        // Taken here, so the box's own Space handling (on release) does not toggle it a second time.
        if (!event.isAutoRepeat)
            control.click();
        event.accepted = true;
    }

    // The ring of keyboard focus: shown only while the keys are on this box.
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
