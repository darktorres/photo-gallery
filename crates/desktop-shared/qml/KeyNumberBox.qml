// A number box of the window's one set of controls (plan 2.1, D1). It is taken by a click and by Tab. Escape and Enter leave it:
// not taken here, so the layer gives the keys back. Escape first puts back the typed text that is not applied: the text
// goes back to the value shown, before the keys move (a spin box applies its typed text when it loses the focus). A held
// Enter or Escape does nothing more than its first press.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

SpinBox {
    id: box

    editable: true
    // Marks a text entry for the press rule (FieldPress).
    readonly property bool keyEntry: true

    Keys.onEscapePressed: event => {
        if (event.isAutoRepeat) {
            event.accepted = true;
            return;
        }
        box.contentItem.text = box.textFromValue(box.value, box.locale);
        // Not taken: the layer leaves the box.
        event.accepted = false;
    }
    Keys.onReturnPressed: event => {
        event.accepted = event.isAutoRepeat;
    }
    Keys.onEnterPressed: event => {
        event.accepted = event.isAutoRepeat;
    }
}
