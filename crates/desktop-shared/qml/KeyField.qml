// A text field of the window's one set of controls (plan 2.1, D1). A field is taken by a click and by Tab. Escape and Enter
// leave it: they are not taken here, so the layer (the page, a panel) gives the keys back. Escape first puts back any text
// that is not applied (a half-typed date, say): the owner answers `reverting` by setting the text back to what is applied,
// before the keys move. A held Enter or Escape does nothing more than its first press.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

TextField {
    id: field

    // The owner puts the field's text back to what is applied. Escape sends it before the keys move on.
    signal reverting

    selectByMouse: true
    // The text does not parse: the edge says it as well as the text's colour.
    property bool invalid: false
    implicitHeight: Theme.controlHeight
    leftPadding: 11
    rightPadding: 11
    color: field.invalid ? Theme.dangerText : Theme.paletteText
    placeholderTextColor: Theme.palettePlaceholderText
    background: Rectangle {
        implicitWidth: 60
        radius: Theme.radius
        color: Theme.paletteBase
        border.width: field.activeFocus || field.invalid ? 2 : 1
        border.color: field.invalid ? Theme.dangerText : field.activeFocus ? Theme.selectionOutline : Theme.controlEdge
    }

    Keys.onEscapePressed: event => {
        // A repeat is the held key's: it goes nowhere.
        if (event.isAutoRepeat) {
            event.accepted = true;
            return;
        }
        field.reverting();
        // Not taken: the layer leaves the field.
        event.accepted = false;
    }
    Keys.onReturnPressed: event => {
        event.accepted = event.isAutoRepeat;
    }
    Keys.onEnterPressed: event => {
        event.accepted = event.isAutoRepeat;
    }
}
