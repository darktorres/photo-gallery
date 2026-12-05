// The base of the confirmation dialogs: the cut, remove, discard and delete-view ones are instances that set only their words
// (`title`, `subject`, `question`, `confirmText`). Each asks before something is lost for good. Cancel has the focus when the
// dialog opens, so Enter does not confirm; Escape, a click outside and Cancel close it without a choice. Only the confirm
// button accepts, and `confirmed()` follows that accept, once. The dialog centres on the window (Main declares it under the
// window, where a dialog has no parent of its own to centre on) and reports as `PanelKind.Confirm` to the shell (Main).
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import pg.gallery

Dialog {
    id: dialog
    Words {
        id: words
    }
    parent: Overlay.overlay
    anchors.centerIn: parent

    // What the dialog is about, in bold above the question (the folder or the view's name); empty for none.
    property string subject: ""
    // The question, as the instance words it.
    property string question: ""
    // The confirm button's words; the cancel button's are the shared "Cancel".
    property string confirmText: ""

    // The user chose the confirm button: the owner acts on it (Main connects it).
    signal confirmed

    // The texts and the buttons, for the tests.
    property alias subjectText: subjectItem.text
    property alias subjectLabelItem: subjectItem
    property alias questionText: questionItem.text
    property alias questionLabel: questionItem
    property alias cancelButton: cancelBtn
    property alias confirmButton: confirmBtn

    modal: true
    width: 420
    // Qt gives the focus to the first enabled button when the dialog shows; Cancel takes it once the dialog is open.
    onOpened: cancelBtn.forceActiveFocus()
    onAccepted: dialog.confirmed()

    // A column, so the question sits under the subject: the dialog sizes to its content, and labels laid over each other at
    // the top would leave the question's lines outside it. An empty subject takes no room (a Column skips what is hidden).
    Column {
        width: dialog.availableWidth
        spacing: 8

        Label {
            id: subjectItem
            visible: dialog.subject !== ""
            width: parent.width
            elide: Text.ElideMiddle
            textFormat: Text.PlainText
            font.bold: true
            text: dialog.subject
        }

        Label {
            id: questionItem
            width: parent.width
            wrapMode: Text.WordWrap
            textFormat: Text.PlainText
            text: dialog.question
        }
    }

    footer: DialogButtonBox {
        Button {
            id: cancelBtn
            text: words.text("ui-cancel")
            DialogButtonBox.buttonRole: DialogButtonBox.RejectRole
        }
        Button {
            id: confirmBtn
            text: dialog.confirmText
            DialogButtonBox.buttonRole: DialogButtonBox.AcceptRole
        }
    }
}
