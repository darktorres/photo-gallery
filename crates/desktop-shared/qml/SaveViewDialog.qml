// Names the current view (its folder, subfolders, filters and sort) and saves it under that name. Made the first time it
// is asked for (the page's saveViewLoader), then kept: each rise of `requests` opens it. Saving is a signal; the page saves.
// A ModalPanel: the name field takes the keys when it opens; Escape and a click on the scrim close it without a save.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery

ModalPanel {
    id: dialog
    Words {
        id: words
    }
    // Opens the dialog each time it rises (the page counts the asks).
    required property int requests
    // The view being saved, as the dialog's line describes it.
    required property string folder
    required property bool recursive
    // What the empty folder is: 0 all folders, 1 the drive roots' own files, 2 a folder (the shell's folderKind).
    required property int folderKind
    required property bool descending
    required property string filters
    required property string sortName
    // Whether the name field draws its caret. Off when the window is photographed (--screenshot): the caret blinks, so a
    // shot would have it or not.
    property bool caret: true

    // The name typed, when the dialog is saved.
    signal saved(string name)

    // The name field and the Save button, for the tests.
    property alias nameField: viewName
    property alias saveButton: saveBtn

    home: viewName
    onHomeNeeded: viewName.forceActiveFocus()
    onDismissed: dialog.shown = false
    onRequestsChanged: {
        viewName.text = "";
        dialog.shown = true;
    }

    // A view needs a name: with none the dialog stays open. (Spaces alone are not checked here.)
    function save() {
        if (viewName.text.length === 0)
            return;
        dialog.shown = false;
        dialog.saved(viewName.text);
    }

    Pane {
        id: box
        anchors.centerIn: parent
        width: 440
        padding: 16

        ColumnLayout {
            width: box.width - box.padding * 2
            spacing: 8

            Label {
                Layout.fillWidth: true
                textFormat: Text.PlainText
                font.bold: true
                text: words.text("ui-save-view-title")
            }
            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                textFormat: Text.PlainText
                text: (dialog.folder.length ? dialog.folder : dialog.folderKind === 1 ? words.text("ui-drive-roots") : words.text("ui-all-folders")) + (dialog.recursive ? " " + words.text("ui-and-subfolders") : "") + " · " + dialog.filters + " · " + dialog.sortName + (dialog.descending ? " ↓" : " ↑")
                color: Theme.captionText
            }
            KeyField {
                id: viewName
                // Without a caret, a photographed window has nothing that blinks. (cursorVisible can't carry this: the field
                // sets it itself when it gains focus.) Null is the default caret.
                cursorDelegate: dialog.caret ? null : noCaret
                Component {
                    id: noCaret
                    Item {}
                }
                placeholderText: words.text("ui-view-name")
                Accessible.name: words.text("ui-view-name")
                Layout.fillWidth: true
                // Enter saves only with a name, as the Save button does.
                onAccepted: dialog.save()
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: 8

                Item {
                    Layout.fillWidth: true
                }
                KeyButton {
                    text: words.text("ui-cancel")
                    onClicked: dialog.shown = false
                }
                KeyButton {
                    id: saveBtn
                    primary: true
                    text: words.text("ui-save")
                    // A view needs a name: with none the dialog stays open.
                    enabled: viewName.text.length > 0
                    onClicked: dialog.save()
                }
            }
        }
    }
}
