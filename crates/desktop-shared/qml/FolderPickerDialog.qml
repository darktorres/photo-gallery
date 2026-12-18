// The app's own folder dialog, for the systems where the folder picker is not the system's (`FolderPicker.native` is false).
// It shows the folders of the folder it is in, by name, and reports each choice; the listing and the choices are the
// picker's (Rust), so the path never crosses to QML. The owner sets `names` and `here` from its picker, opens the dialog
// when the picker asks (`openInApp`), and passes each choice on to the picker (its `done` then ends the choice).
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery

ModalOverlay {
    id: overlay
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

    // The choices: the owner passes each on to its picker.
    signal goUp
    signal openRow(int row)
    signal chooseRow(int row)
    signal chooseHere
    // Closed without a choice (Cancel, Escape, or a click on the backdrop).
    signal cancelled

    onDismissed: {
        overlay.open = false;
        overlay.cancelled();
    }

    // A click on a folder starts this timer: a click within the double-click time is the second half of a double click
    // on the folder that was opened, and does not open the folder the new listing shows under the pointer.
    Timer {
        id: openSettle
        interval: Application.styleHints.mouseDoubleClickInterval
    }
    // The listing is replaced when a folder is opened, which destroys the row that had the keys: they go to the list.
    onNamesChanged: {
        if (overlay.open)
            folderList.forceActiveFocus();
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
                ScrollBar.vertical: ScrollBar {}
                delegate: RowLayout {
                    id: folderRow
                    required property string modelData
                    required property int index
                    width: ListView.view.width
                    // A click opens the folder; Choose takes it.
                    KeyItemDelegate {
                        objectName: "open"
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
                        text: words.text("ui-choose")
                        flat: true
                        onClicked: {
                            overlay.open = false;
                            overlay.chooseRow(folderRow.index);
                        }
                    }
                }
            }
            RowLayout {
                Layout.fillWidth: true
                Item {
                    Layout.fillWidth: true
                }
                KeyButton {
                    objectName: "chooseHere"
                    text: words.text("ui-choose-here")
                    onClicked: {
                        overlay.open = false;
                        overlay.chooseHere();
                    }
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
