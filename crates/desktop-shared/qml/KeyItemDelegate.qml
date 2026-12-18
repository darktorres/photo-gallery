// A row of a list in a dialog, of the window's one set of controls (plan 2.1). It is clicked by a click and by Enter or Space
// (once per press; a held key's repeats do nothing). It takes the keys by Tab, and shows a ring while it has them.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

ItemDelegate {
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
