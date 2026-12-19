// The app's own folder dialog, for the systems where the folder picker is not the system's (`FolderPicker.native` is false).
// It shows the folders of the folder it is in, by name, and reports each choice; the listing and the choices are the
// picker's (Rust), so the path never crosses to QML. The owner sets `names` and `here` from its picker, opens the dialog
// when the picker asks (`openInApp`), and passes each choice on to the picker (its `done` then ends the choice).
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery

ModalPanel {
    id: overlay
    // The list takes the keys when the dialog opens, or when the focus guard asks for them (`placeKeys`).
    home: folderList
    onHomeNeeded: overlay.placeKeys()
    Words {
        id: words
    }
    // The folders listed (display names, in order) and the folder they are in (display text).
    property var names: null
    property string here: ""
    // A folder the dialog could not list (Up, or a folder opened): the owner binds this to its picker's listError, which
    // the picker says why and clears when a listing is shown, so the dialog shows it in itself, where the owner's status
    // line is under the dialog's dimmed scrim.
    property string failure: ""
    // The row the keys go to when the listing is shown: the folder the dialog came from when it went up (the owner sets it
    // before `names`, which the listing reacts to), else the first row.
    property int focusRow: -1

    // The choices: the owner passes each on to its picker.
    signal goUp
    signal openRow(int row)
    signal chooseRow(int row)
    signal chooseHere
    // Closed without a choice (Cancel, Escape, or a click on the backdrop). The owner clears `shown` on each of these.
    signal cancelled

    onDismissed: overlay.cancelled()

    // A click on a folder starts this timer: a click within the double-click time is the second half of a double click
    // on the folder that was opened, and does not open the folder the new listing shows under the pointer.
    Timer {
        id: openSettle
        interval: Application.styleHints.mouseDoubleClickInterval
    }
    // The listing is replaced when a folder is opened, which destroys the row that had the keys: they go to the list, on its
    // focus row. The list also takes them when the dialog opens (the owner's home call).
    // (The listing's model takes the new names after this handler, and resets the current row, so the placing waits for it,
    // one turn later: a Timer, as the Qt.callLater it was.)
    onNamesChanged: placeLater.restart()
    Timer {
        id: placeLater
        interval: 0
        onTriggered: overlay.placeKeys()
    }

    function placeKeys(): void {
        if (!overlay.shown)
            return;
        folderList.currentIndex = overlay.rowAt(overlay.focusRow);
        folderList.forceActiveFocus();
    }

    // A row of the listing, clamped to it (-1 when it lists nothing).
    function rowAt(row: int): int {
        return Math.min(folderList.count - 1, Math.max(0, row));
    }

    // The list's keys: Up and Down move the row, Home and End go to its ends, Enter opens the row (a held Enter opens one
    // folder), Backspace goes up, and Tab goes to "Choose this folder": the rows' own buttons are out of the Tab order.
    function listKey(event: KeyEvent): void {
        switch (event.key) {
        case Qt.Key_Up:
            folderList.currentIndex = overlay.rowAt(folderList.currentIndex - 1);
            break;
        case Qt.Key_Down:
            folderList.currentIndex = overlay.rowAt(folderList.currentIndex + 1);
            break;
        case Qt.Key_Home:
            folderList.currentIndex = overlay.rowAt(0);
            break;
        case Qt.Key_End:
            folderList.currentIndex = overlay.rowAt(folderList.count - 1);
            break;
        case Qt.Key_Return:
        case Qt.Key_Enter:
            if (!event.isAutoRepeat && folderList.currentIndex >= 0)
                overlay.openRow(folderList.currentIndex);
            break;
        case Qt.Key_Backspace:
            overlay.goUp();
            break;
        case Qt.Key_Tab:
            chooseHereButton.forceActiveFocus();
            break;
        default:
            return;
        }
        event.accepted = true;
    }

    Pane {
        anchors.centerIn: parent
        width: 560
        height: 460
        padding: 16
        // Clicks inside the dialog don't reach the dimmed background.
        MouseArea {
            anchors.fill: parent
        }

        ColumnLayout {
            anchors.fill: parent
            spacing: 10
            Label {
                text: words.text("ui-choose-folder-title")
                font.bold: true
                font.pixelSize: 16
            }
            RowLayout {
                Layout.fillWidth: true
                KeyButton {
                    objectName: "up"
                    text: words.text("ui-folder-up")
                    onClicked: overlay.goUp()
                }
                Label {
                    textFormat: Text.PlainText
                    objectName: "here"
                    text: overlay.here
                    elide: Text.ElideMiddle
                    Layout.fillWidth: true
                }
            }
            Label {
                objectName: "failure"
                Layout.fillWidth: true
                visible: overlay.failure !== ""
                text: overlay.failure
                textFormat: Text.PlainText
                wrapMode: Text.WordWrap
                color: Theme.invalidText
            }
            WheelListView {
                id: folderList
                objectName: "folders"
                Layout.fillWidth: true
                Layout.fillHeight: true
                clip: true
                model: overlay.names
                // The list is the Tab stop for the rows; its keys are `listKey`'s.
                activeFocusOnTab: true
                Keys.onPressed: event => overlay.listKey(event)
                ScrollBar.vertical: ScrollBar {}
                delegate: RowLayout {
                    id: folderRow
                    required property string modelData
                    required property int index
                    width: ListView.view.width
                    // A click opens the folder; Choose takes it. Neither is a Tab stop: the list has the keys.
                    KeyItemDelegate {
                        objectName: "open"
                        focusPolicy: Qt.NoFocus
                        Layout.fillWidth: true
                        text: folderRow.modelData
                        onClicked: {
                            if (!openSettle.running) {
                                openSettle.restart();
                                overlay.openRow(folderRow.index);
                            }
                        }
                    }
                    KeyButton {
                        objectName: "choose"
                        focusPolicy: Qt.NoFocus
                        text: words.text("ui-choose")
                        flat: true
                        onClicked: overlay.chooseRow(folderRow.index)
                    }
                }
            }
            RowLayout {
                Layout.fillWidth: true
                Item {
                    Layout.fillWidth: true
                }
                KeyButton {
                    id: chooseHereButton
                    objectName: "chooseHere"
                    text: words.text("ui-choose-here")
                    onClicked: overlay.chooseHere()
                }
                KeyButton {
                    objectName: "cancel"
                    text: words.text("ui-cancel")
                    onClicked: overlay.dismissed()
                }
            }
        }
    }
}
