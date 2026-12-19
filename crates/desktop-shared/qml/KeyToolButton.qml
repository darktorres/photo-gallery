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
    ToolTip.delay: control.visualFocus ? 0 : Theme.tipDelay
    opacity: control.enabled ? 1 : Theme.offOpacity
    icon.color: control.checked || control.highlighted ? Theme.accentInk : Theme.paletteText
    icon.width: 20
    icon.height: 20
    implicitWidth: Math.max(Theme.controlHeight, implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Theme.controlHeight
    padding: 4

    background: Rectangle {
        radius: Theme.radius
        color: control.checked || control.highlighted ? Theme.accent : control.down ? Theme.pressedFill : control.hovered ? Theme.hoverFill : "transparent"
    }

    Keys.onPressed: event => {
        const plain = (event.modifiers & ~Qt.KeypadModifier) === Qt.NoModifier;
        if (!plain || (event.key !== Qt.Key_Return && event.key !== Qt.Key_Enter && event.key !== Qt.Key_Space))
            return;
        if (!event.isAutoRepeat)
            control.click();
        event.accepted = true;
    }

    // The ring of keyboard focus: shown only while the keys are on this button.
    FocusRing {
        shown: control.visualFocus
    }
}
