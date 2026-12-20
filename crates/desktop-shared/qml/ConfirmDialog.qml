// The base of the confirmation dialogs: the cut, remove, discard and delete-view ones are instances that set only their words
// (`title`, `subject`, `question`, `confirmText`). Each asks before something is lost for good. Cancel has the focus when the
// dialog opens, so Enter does not confirm; Escape, a click on the scrim and Cancel close it without a choice. Only the confirm
// button accepts, and `confirmed()` follows that press, once. The dialog is a ModalPanel (a popup over the window, centred on
// it), so its owner opens it by setting `shown`, and the dialog clears `shown` itself on any choice.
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

    // The dialog's heading, in bold; empty for none.
    property string title: ""
    // What the dialog is about, in bold above the question (the folder or the view's name); empty for none.
    property string subject: ""
    // The question, as the instance words it.
    property string question: ""
    // The confirm button's words; the cancel button's are the shared "Cancel".
    property string confirmText: ""

    // The user chose the confirm button: the owner acts on it (the page connects it).
    signal confirmed

    // The texts and the buttons, for the tests; the box is what is centred on the window.
    property alias titleText: titleItem.text
    property alias subjectText: subjectItem.text
    property alias subjectLabelItem: subjectItem
    property alias questionText: questionItem.text
    property alias questionLabel: questionItem
    property alias cancelButton: cancelBtn
    property alias confirmButton: confirmBtn
    property alias dialogBox: box

    // Cancel takes the keys when the dialog opens, so Enter cancels rather than confirms (on its own id, when asked).
    home: cancelBtn
    onHomeNeeded: cancelBtn.forceActiveFocus()
    // Escape and a click on the scrim: no choice.
    onDismissed: dialog.shown = false

    Pane {
        id: box
        anchors.centerIn: parent
        width: 420
        padding: 16

        ColumnLayout {
            width: box.availableWidth
            spacing: 8

            Label {
                id: titleItem
                visible: dialog.title !== ""
                Layout.fillWidth: true
                elide: Text.ElideRight
                textFormat: Text.PlainText
                font.bold: true
                text: dialog.title
            }

            // A column, so the question sits under the subject: the dialog sizes to its content, and labels laid over each other at
            // the top would leave the question's lines outside it. An empty subject takes no room (a layout skips what is hidden).
            // The whole path: it wraps, where it can, and is not cut.
            Label {
                id: subjectItem
                visible: dialog.subject !== ""
                Layout.fillWidth: true
                wrapMode: Text.WrapAnywhere
                textFormat: Text.PlainText
                font.bold: true
                text: dialog.subject
            }

            Label {
                id: questionItem
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                textFormat: Text.PlainText
                text: dialog.question
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: 8

                Item {
                    Layout.fillWidth: true
                }
                KeyButton {
                    id: cancelBtn
                    text: words.text("ui-cancel")
                    onClicked: dialog.shown = false
                }
                KeyButton {
                    id: confirmBtn
                    primary: true
                    text: dialog.confirmText
                    onClicked: {
                        dialog.shown = false;
                        dialog.confirmed();
                    }
                }
            }
        }
    }
}
