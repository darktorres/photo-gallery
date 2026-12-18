// Names the current view (its folder, subfolders, filters and sort) and saves it under that name. Made the first time it
// is asked for (the page's saveViewLoader), then kept: each rise of `requests` opens it. Saving is a signal; the page saves.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery

Dialog {
    id: dialog
    Words {
        id: words
    }
    // The item the dialog is centred over (the page's content): a Loader doesn't parent a popup to an item.
    required property Item host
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

    // The name typed, when the dialog is accepted.
    signal saved(string name)

    parent: host
    anchors.centerIn: parent
    title: words.text("ui-save-view-title")
    modal: true
    footer: DialogButtonBox {
        KeyButton {
            text: words.text("ui-save")
            // A view needs a name: with none the dialog stays open. (Spaces alone are not checked here.)
            enabled: viewName.text.length > 0
            DialogButtonBox.buttonRole: DialogButtonBox.AcceptRole
        }
        KeyButton {
            text: words.text("ui-cancel")
            DialogButtonBox.buttonRole: DialogButtonBox.RejectRole
        }
    }
    onRequestsChanged: dialog.open()
    onAboutToShow: {
        viewName.text = "";
        viewName.forceActiveFocus();
    }
    onAccepted: dialog.saved(viewName.text)

    ColumnLayout {
        Label {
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
            Layout.preferredWidth: 400
            // Enter saves only with a name, as the Save button does.
            onAccepted: {
                if (viewName.text.length > 0)
                    dialog.accept();
            }
        }
    }
}
