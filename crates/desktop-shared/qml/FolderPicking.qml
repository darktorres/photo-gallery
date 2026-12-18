// A folder pick, declared once for each place that asks for a folder (the library's add, the filter bar's crop and the Yandex
// save). It owns the picker (`FolderPicker`: the system's dialog, where that is used) and the app's own dialog for the systems
// without it (`FolderPickerDialog`, a popup over the window). `purpose` says
// what the folder is for (`FolderPicker.AddFolder` and the others). `pick()` asks for a folder, and `chooseCommandLine()` takes
// the command line's. `chosen` follows a folder the picker chose (its action then takes it); `failed(message)` says why a
// dialog could not open; `shownChanged(shown)` follows the app's dialog opening or closing, and `hidden` follows it being
// hidden (its owner takes the keys back then).
pragma ComponentBehavior: Bound

import QtQuick
import pg.gallery

Item {
    id: picking
    anchors.fill: parent
    // What the folder is for: a `FolderPicker` purpose.
    property int purpose: FolderPicker.AddFolder
    // The app's dialog, for the tests: the picking declares it, and the window's placement is checked on it.
    readonly property alias dialogItem: dialog

    signal chosen
    signal failed(string message)
    signal shownChanged(bool shown)
    signal hidden

    function pick() {
        picker.pick(picking.purpose);
    }

    function chooseCommandLine() {
        picker.chooseCommandLine(picking.purpose);
    }

    FolderPicker {
        id: picker
        onDone: picking.chosen()
        onOpenInApp: dialog.shown = true
        // A dialog that could not open is said by the owner; a folder the app's dialog cannot list is said in the dialog.
        onFailed: (purpose, message) => picking.failed(message)
    }

    // The dialog is a popup over the window: the owner clears its flag on each choice, before the picker takes it.
    FolderPickerDialog {
        id: dialog
        names: picker.names
        here: picker.here
        failure: picker.listError
        focusRow: picker.focusRow
        onGoUp: picker.up()
        onOpenRow: row => picker.enter(row)
        onChooseRow: row => {
            dialog.shown = false;
            picker.choose(row);
        }
        onChooseHere: {
            dialog.shown = false;
            picker.chooseHere();
        }
        onCancelled: {
            dialog.shown = false;
            picker.cancel();
        }
        onVisibleChanged: picking.shownChanged(dialog.visible)
        onClosed: picking.hidden()
    }
}
