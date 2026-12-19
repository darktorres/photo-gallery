// A check box of the window's one set of controls (plan 2.1). It takes the keys by Tab, never by a click, so a click leaves the
// keys where they were. Enter and Space toggle it once per press, however long they are held (a held key's repeats do nothing).
// Everything else goes on to the layer. It shows a ring while it has the keyboard.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Controls.impl

CheckBox {
    id: control

    focusPolicy: Qt.TabFocus
    ToolTip.delay: control.visualFocus ? 0 : Theme.tipDelay
    // The words' colour: the text's own, or the one a site gives (a level's name in the log, in its table's colour).
    property color ink: Theme.paletteText
    opacity: control.enabled ? 1 : Theme.offOpacity
    spacing: 8
    padding: 3
    leftPadding: 0

    FontMetrics {
        id: metrics
        font: control.font
    }

    // The box: 18 px, filled with the accent when it is checked, with a check mark in it.
    indicator: Rectangle {
        x: control.leftPadding
        y: control.topPadding
        width: 18
        height: 18
        radius: Theme.tagRadius
        color: control.checked ? Theme.accent : control.hovered ? Theme.hoverFill : Theme.paletteBase
        border.width: control.checked ? 0 : 1
        border.color: Theme.controlEdge
        ColorImage {
            anchors.centerIn: parent
            visible: control.checked
            source: Theme.iconPath + "check.svg"
            color: Theme.pickedText
            sourceSize.width: 16
            sourceSize.height: 16
        }
    }
    contentItem: Text {
        leftPadding: 18 + control.spacing
        text: control.text
        textFormat: Text.PlainText
        font: control.font
        color: control.ink
        wrapMode: Text.Wrap
        // The box stands beside the first line, its middle at the line's.
        topPadding: Math.max(0, (18 - metrics.height) / 2)
        bottomPadding: topPadding
    }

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
    FocusRing {
        shown: control.visualFocus
    }
}
