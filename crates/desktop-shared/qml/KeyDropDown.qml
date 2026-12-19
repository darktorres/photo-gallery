// A drop-down of the window's one set of controls (plan 2.1). Its list takes the keys when it opens, however it was opened
// (a click or a key), and the keys go back where they were when it closes: the popup is `focus`, so Qt keeps the window's focus
// item and restores it on close. Space opens a closed box on its release (Qt's button-press keys); Enter picks from the open
// list and does nothing on a closed box (Qt accepts it only while the list is open); a repeated Space or Enter does nothing.
// Taken by Tab, not by a click, so a pick with the mouse leaves the keys where they were. Escape closes the list, and only the
// list (its popup takes it). The list is declared with an id here (the popup's contentItem, as Fusion's), so the focus call is
// on an id (plan B4, D11).
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

ComboBox {
    id: control

    // Taken by Tab, not by a click (a pick with the mouse leaves the keys where they were).
    focusPolicy: Qt.TabFocus

    // The list: Fusion's, with an id for the focus call.
    popup.contentItem: ListView {
        id: dropList
        clip: true
        implicitHeight: contentHeight
        model: control.delegateModel
        currentIndex: control.highlightedIndex
        highlightRangeMode: ListView.ApplyRange
        highlightMoveDuration: 0

        ScrollBar.vertical: ScrollBar {}
    }

    // The popup takes the focus while it is open, and gives back what had it when it closes (Qt's own save and restore).
    popup.focus: true
    popup.onOpened: dropList.forceActiveFocus()

    Keys.onPressed: event => {
        // A held Space or Enter does nothing on its repeats (the list opens or picks once, on the release).
        if (event.isAutoRepeat && (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter))
            event.accepted = true;
    }
}
