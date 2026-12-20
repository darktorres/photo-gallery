// The window's content when the app did not open: why, and what can be done about it (Try again, the catalog's folder, Quit). The
// reason can be selected and copied. Try again has the focus, so Enter tries.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import pg.gallery

FocusScope {
    id: failed
    Words {
        id: words
    }

    // Why it did not open, in words.
    property string reason: ""
    // The catalog's folder is there to be opened.
    property bool hasFolder: false

    signal retryRequested
    signal folderRequested
    signal quitRequested

    // The parts, for the tests.
    property alias reasonText: reasonItem
    property alias retryButton: retryItem
    property alias folderButton: folderItem
    property alias quitButton: quitItem

    // Shown (also when it is made already shown): the keys go to the button that tries again.
    function takeFocus() {
        if (visible)
            retryItem.forceActiveFocus();
    }
    onVisibleChanged: takeFocus()
    Component.onCompleted: takeFocus()

    Column {
        anchors.centerIn: parent
        width: Math.min(560, failed.width - 64)
        spacing: 16

        Label {
            width: parent.width
            wrapMode: Text.WordWrap
            font.pixelSize: 20
            text: words.text("ui-open-failed")
        }

        KeyTextArea {
            id: reasonItem
            width: parent.width
            readOnly: true
            wrapMode: TextEdit.Wrap
            textFormat: TextEdit.PlainText
            text: failed.reason
        }

        Row {
            anchors.right: parent.right
            spacing: 8

            KeyButton {
                id: retryItem
                primary: true
                text: words.text("ui-try-again")
                focus: true
                Keys.onReturnPressed: clicked()
                Keys.onEnterPressed: clicked()
                onClicked: failed.retryRequested()
            }
            KeyButton {
                id: folderItem
                visible: failed.hasFolder
                text: words.text("ui-open-folder")
                onClicked: failed.folderRequested()
            }
            KeyButton {
                id: quitItem
                text: words.text("ui-quit")
                onClicked: failed.quitRequested()
            }
        }
    }
}
