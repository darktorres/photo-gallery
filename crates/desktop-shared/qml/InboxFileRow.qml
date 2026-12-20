// One row of the inbox's failed-files list (a file, or a scan's folder): its path and error, and its Reveal button. The list reveals
// its current row through this row's fields: InboxPanel reads them with a cast, so they are final (plan B5). The row's button asks
// the panel to reveal it (`revealRequested`).
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery

Item {
    id: file

    // The row's data: the ledger's FailedFiles roles.
    final required property int index
    // The file's name, and its folder (the model cuts neither in QML): a scan's folder is named by its path, with no folder.
    final required property string name
    final required property string folder
    final required property string error
    final required property real fileId
    final required property bool isNew
    final required property bool isFolder
    final required property string reason
    // Whether the list has the keys (its current row is then marked), and whether a reveal is being read (the button waits).
    required property bool listFocused
    required property bool revealing
    // Reveal: this row's file, or its folder (a scan's folder), asked of the panel.
    signal revealRequested(bool folder, int index, real fileId)

    Words {
        id: words
    }

    height: 40
    Accessible.role: Accessible.ListItem
    Accessible.name: file.name

    // The current row, while the list has the keys.
    Rectangle {
        anchors.fill: parent
        visible: file.listFocused && file.ListView.isCurrentItem
        color: Theme.currentRow
    }

    RowLayout {
        anchors.fill: parent
        anchors.rightMargin: 8
        spacing: 8
        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0
            // The name first, then the reason and the folder: two labels of their own.
            Label {
                text: file.name
                textFormat: Text.PlainText
                font.bold: file.isNew
                elide: Text.ElideRight
                Layout.fillWidth: true
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: 8
                Label {
                    text: file.isFolder ? file.reason + ": " + file.error : file.error
                    textFormat: Text.PlainText
                    color: Theme.captionText
                    elide: Text.ElideRight
                    // Half the row: the row's own width, not the layout's (the layout sizes itself from its labels, which loops).
                    Layout.maximumWidth: file.width * 0.5
                }
                Label {
                    visible: file.folder.length > 0
                    text: file.folder
                    textFormat: Text.PlainText
                    color: Theme.hintText
                    elide: Text.ElideMiddle
                    Layout.fillWidth: true
                }
            }
        }
        KeyButton {
            objectName: "inboxReveal" + file.index
            text: words.text("ui-inbox-reveal")
            flat: true
            busy: file.revealing
            // A click only: the list's Tab stop and its Enter reveal the rows (F31).
            focusPolicy: Qt.NoFocus
            onClicked: file.revealRequested(file.isFolder, file.index, file.fileId)
        }
    }
}
