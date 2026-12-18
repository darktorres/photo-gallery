// Selectable text of the window's one set of controls (plan 2.1, F20, F24): a TextEdit that takes the keys by a click, never by
// Tab, so Ctrl+C copies its selection. A press anywhere else leaves it (FieldPress), and Escape and Enter go on to the layer.
pragma ComponentBehavior: Bound

import QtQuick

TextEdit {
    id: control

    focusPolicy: Qt.ClickFocus
    // Marks a text entry for the press rule (FieldPress): a press outside it gives the keys back to the grid.
    readonly property bool keyEntry: true

    selectByMouse: true
}
