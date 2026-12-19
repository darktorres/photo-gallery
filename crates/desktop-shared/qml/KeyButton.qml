// A button of the window (the one set of controls, plan 2.1). It takes the keys by Tab, never by a click, so a click leaves
// the keys where they were. Enter and Space press it, once per press however long they are held (a held key's repeats do
// nothing). Everything else goes on to the layer. While it is busy it stays enabled, shows that it is busy, and ignores its
// presses: a disabled button would lose the keys (F34). It shows a ring while it has the keyboard.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

Button {
    id: control

    // The button is doing something: it still has the keys, and its presses do nothing.
    property bool busy: false

    focusPolicy: Qt.TabFocus

    // A key group asks this button for the keys by a change of this count (KeyGroup.takeKeys): each change takes them, in the
    // button's own scope, so the group calls nothing on the button.
    final property int keysAsked: 0
    onKeysAskedChanged: control.forceActiveFocus(Qt.TabFocusReason)

    opacity: control.busy ? 0.6 : 1

    Keys.onPressed: event => {
        const plain = (event.modifiers & ~Qt.KeypadModifier) === Qt.NoModifier;
        if (!plain || (event.key !== Qt.Key_Return && event.key !== Qt.Key_Enter && event.key !== Qt.Key_Space))
            return;
        if (!event.isAutoRepeat && !control.busy)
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
