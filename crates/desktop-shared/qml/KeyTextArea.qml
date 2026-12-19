// Selectable text of the window's one set of controls (plan 2.1, F20, F24): a read-only TextArea that takes the keys by a click,
// never by Tab, so Ctrl+C copies its selection. A press anywhere else leaves it (FieldPress), and Escape and Enter go on to the
// layer. A site that must keep the keys where they are sets `activeFocusOnPress: false` itself (the inbox does).
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

TextArea {
    id: control

    focusPolicy: Qt.ClickFocus
    selectByMouse: true
    color: Theme.paletteText
    padding: 12
    background: Rectangle {
        radius: Theme.paneRadius
        color: Theme.paletteBase
        border.color: control.activeFocus ? Theme.selectionOutline : Theme.divider
    }
}
