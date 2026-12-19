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
    // The button's role: the place's main action (filled), one that deletes (red words, as it asks first; with `primary`, the
    // answer that deletes, a red fill), or a link; none of them is the plain button.
    property bool primary: false
    property bool danger: false
    property bool link: false
    // A chip or a row's button: 26 px high with 12 px text.
    property bool small: false

    readonly property bool filled: control.highlighted || control.primary && control.enabled
    readonly property color ink: control.filled ? (control.danger ? Theme.paletteHighlightedText : Theme.accentInk) : control.danger ? Theme.dangerText : Theme.paletteText

    focusPolicy: Qt.TabFocus
    ToolTip.delay: control.visualFocus ? 0 : Theme.tipDelay

    // A key group asks this button for the keys by a change of this count (KeyGroup.takeKeys): each change takes them, in the
    // button's own scope, so the group calls nothing on the button.
    final property int keysAsked: 0
    onKeysAskedChanged: control.forceActiveFocus(Qt.TabFocusReason)

    opacity: control.enabled && !control.busy ? 1 : Theme.offOpacity
    palette.buttonText: control.ink
    icon.color: control.ink
    icon.width: 20
    icon.height: 20
    spacing: 6
    font.pixelSize: control.small ? Theme.smallText : Theme.textSize
    font.underline: control.link
    leftPadding: control.link ? 4 : control.small ? 9 : 11
    rightPadding: control.leftPadding
    topPadding: 2
    bottomPadding: 2
    implicitWidth: Math.max(control.implicitHeight, implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: control.small ? Theme.smallHeight : Theme.controlHeight

    background: Rectangle {
        radius: Theme.radius
        color: control.link ? (control.hovered ? Theme.hoverFill : "transparent") : control.filled ? (control.danger ? (control.hovered && !control.down ? Theme.dangerHover : Theme.dangerFill) : control.hovered && !control.down ? Theme.accentFillHover : Theme.accent) : control.down ? Theme.pressedFill : control.hovered ? Theme.hoverFill : Theme.paletteButton
        border.width: control.link || control.filled ? 0 : 1
        border.color: Theme.controlEdge
    }

    Keys.onPressed: event => {
        const plain = (event.modifiers & ~Qt.KeypadModifier) === Qt.NoModifier;
        if (!plain || (event.key !== Qt.Key_Return && event.key !== Qt.Key_Enter && event.key !== Qt.Key_Space))
            return;
        if (!event.isAutoRepeat && !control.busy)
            control.click();
        event.accepted = true;
    }

    // The ring of keyboard focus: shown only while the keys are on this button.
    FocusRing {
        shown: control.visualFocus
    }
}
