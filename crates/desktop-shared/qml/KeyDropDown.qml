// A drop-down of the window's one set of controls (plan 2.1). Its list takes the keys when it opens, however it was opened
// (a click or a key), and the keys go back where they were when it closes, unless something else took them. A repeated
// Space or Enter does nothing (a held key picks at each repeat otherwise). Taken by Tab, not by a click, so a pick with the
// mouse leaves the keys where they were. Escape closes the list, and only the list (its popup takes it).
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

ComboBox {
    id: control

    // Taken by Tab, not by a click (a pick with the mouse leaves the keys where they were).
    focusPolicy: Qt.TabFocus
    // Marks a drop-down for the press rule (FieldPress): a press outside it leaves its list's keys where they were.
    readonly property bool keyEntry: true

    // The item that had the keys when the list opened: they go back there when it closes.
    property Item keysBefore: null

    // Whether `item` is `root` or one of its children.
    function within(item, root) {
        for (let i = item; i; i = i.parent) {
            if (i === root)
                return true;
        }
        return false;
    }

    popup.onOpened: {
        const window = control.Window.window;
        control.keysBefore = window ? window.activeFocusItem : null;
        control.popup.contentItem.forceActiveFocus();
    }
    popup.onClosed: {
        const window = control.Window.window;
        const held = window ? window.activeFocusItem : null;
        const back = control.keysBefore;
        control.keysBefore = null;
        // Only when the list still had them: something else that took them keeps them.
        if (held !== null && !control.within(held, control.popup.contentItem))
            return;
        if (back && back.visible && back.enabled)
            back.forceActiveFocus();
        else
            control.forceActiveFocus();
    }

    Keys.onPressed: event => {
        // A held Space or Enter opens the list once: the repeats do nothing.
        if (event.isAutoRepeat && (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter))
            event.accepted = true;
    }
}
