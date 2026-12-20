// The window's content when the app did not open: why, and what can be done about it (Try again, the catalog's folder, Quit). The
// reason can be selected and copied. Try again has the focus, so Enter tries. The root fills the window (OpeningView anchors it);
// the frame is a PanelFrame centred in it, 560 px wide at most: the heading, the reason as the body, and the answers in the footer.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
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

    PanelFrame {
        id: box
        anchors.centerIn: parent
        // At most 560 px, and the window less 32 px.
        width: Math.min(560, failed.width - 32)
        title: words.text("ui-open-failed")
        bodySpacing: 16

        KeyTextArea {
            id: reasonItem
            Layout.fillWidth: true
            readOnly: true
            wrapMode: TextEdit.Wrap
            textFormat: TextEdit.PlainText
            text: failed.reason
        }

        footer: [
            Item {
                Layout.fillWidth: true
            },
            KeyButton {
                id: retryItem
                primary: true
                text: words.text("ui-try-again")
                focus: true
                Keys.onReturnPressed: clicked()
                Keys.onEnterPressed: clicked()
                onClicked: failed.retryRequested()
            },
            KeyButton {
                id: folderItem
                visible: failed.hasFolder
                text: words.text("ui-open-folder")
                onClicked: failed.folderRequested()
            },
            KeyButton {
                id: quitItem
                text: words.text("ui-quit")
                onClicked: failed.quitRequested()
            }
        ]
    }
}
