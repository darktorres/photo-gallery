// The library's folders over the window: added, removed and rescanned here; the background job imports them. Made the
// first time it is opened (the page's libraryLoader), then kept. Its actions are signals: the page makes the library calls.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery

ModalOverlay {
    id: panel
    Words {
        id: words
    }
    // The library's folders (library.roots), whether there are any, and whether the write-back setting is on.
    required property var roots
    // The removals not finished: those waiting for an unfinished write (Discard gives them up), and those still going.
    required property var keptRemovals
    required property var removingRemovals
    required property bool hasRemovals
    required property bool hasRoots
    required property bool writeBack
    // Whether the borders and the duplicates are detected (the preferences; on by default).
    required property bool detectBorders
    required property bool detectDuplicates
    // Whether the thumbnail cache is kept (the preference; on by default).
    required property bool thumbCache
    // How many pictures are hidden as unavailable in Yandex searches (the settings' count; 0 hides the button).
    required property int yandexMarkCount

    // Add a folder (the page asks the picker, then the library takes what it chose).
    signal addRequested
    // Open the folder of the pictures marked unavailable in Yandex searches (the page opens it in the file manager).
    signal openUnavailableFolderRequested
    signal removeRequested(int row)
    // The kept removal to be given up, by its row of keptRemovals (the library finds it by that row's exact path).
    signal discardRequested(int row)
    signal rescanRequested
    // Scan the folder at this row of roots again (the page calls the library; the library finds it by its id).
    signal rescanRootRequested(int row)
    signal writeBackToggled(bool on)
    signal detectBordersToggled(bool on)
    signal detectDuplicatesToggled(bool on)
    signal thumbCacheToggled(bool on)

    Pane {
        anchors.centerIn: parent
        width: 680
        height: 540
        padding: 16
        MouseArea {
            anchors.fill: parent
        }
        ColumnLayout {
            anchors.fill: parent
            spacing: 10
            Label {
                text: words.text("ui-library-folders")
                font.bold: true
                font.pixelSize: 16
            }
            Label {
                text: words.text("ui-library-intro")
                color: Theme.captionText
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }
            Item {
                Layout.fillWidth: true
                Layout.fillHeight: true
                WheelListView {
                    anchors.fill: parent
                    clip: true
                    model: panel.roots
                    ScrollBar.vertical: ScrollBar {}
                    delegate: RowLayout {
                        id: rootRow
                        required property string modelData
                        required property int index
                        width: ListView.view.width
                        Label {
                            text: rootRow.modelData
                            textFormat: Text.PlainText
                            elide: Text.ElideMiddle
                            Layout.fillWidth: true
                        }
                        KeyButton {
                            text: words.text("ui-rescan-folder")
                            flat: true
                            onClicked: panel.rescanRootRequested(rootRow.index)
                        }
                        KeyButton {
                            text: words.text("ui-remove")
                            flat: true
                            onClicked: panel.removeRequested(rootRow.index)
                        }
                    }
                }
                // Beside the list, not in it: a child of the list is placed in its content, which is not centred.
                Label {
                    anchors.centerIn: parent
                    visible: !panel.hasRoots
                    text: words.text("ui-no-folders-yet")
                    color: Theme.hintText
                }
            }
            // The folders being removed for good (their files are going, or kept for a write not yet finished).
            ColumnLayout {
                Layout.fillWidth: true
                visible: panel.hasRemovals
                Label {
                    text: words.text("ui-removal-heading")
                    color: Theme.captionText
                    font.bold: true
                }
                Repeater {
                    model: panel.keptRemovals
                    delegate: RowLayout {
                        id: keptRow
                        required property int index
                        required property string modelData
                        Layout.fillWidth: true
                        Label {
                            text: keptRow.modelData
                            textFormat: Text.PlainText
                            elide: Text.ElideMiddle
                            color: Theme.captionText
                            Layout.fillWidth: true
                        }
                        Label {
                            text: words.text("ui-removal-kept")
                            color: Theme.captionText
                        }
                        KeyButton {
                            text: words.text("ui-discard-removal")
                            flat: true
                            onClicked: panel.discardRequested(keptRow.index)
                        }
                    }
                }
                Repeater {
                    model: panel.removingRemovals
                    delegate: RowLayout {
                        id: removingRow
                        required property string modelData
                        Layout.fillWidth: true
                        Label {
                            text: removingRow.modelData
                            textFormat: Text.PlainText
                            elide: Text.ElideMiddle
                            color: Theme.captionText
                            Layout.fillWidth: true
                        }
                        Label {
                            text: words.text("ui-removal-removing")
                            color: Theme.captionText
                        }
                    }
                }
            }
            KeyCheckBox {
                text: words.text("ui-write-files")
                checked: panel.writeBack
                onToggled: panel.writeBackToggled(checked)
                ToolTip.visible: hovered
                ToolTip.text: words.text("ui-write-files-tooltip")
            }
            KeyCheckBox {
                text: words.text("ui-detect-borders")
                checked: panel.detectBorders
                onToggled: panel.detectBordersToggled(checked)
                ToolTip.visible: hovered
                ToolTip.text: words.text("ui-detect-borders-tooltip")
            }
            KeyCheckBox {
                text: words.text("ui-detect-duplicates")
                checked: panel.detectDuplicates
                onToggled: panel.detectDuplicatesToggled(checked)
                ToolTip.visible: hovered
                ToolTip.text: words.text("ui-detect-duplicates-tooltip")
            }
            KeyCheckBox {
                text: words.text("ui-thumb-cache")
                checked: panel.thumbCache
                onToggled: panel.thumbCacheToggled(checked)
                ToolTip.visible: hovered
                ToolTip.text: words.text("ui-thumb-cache-tooltip")
            }
            RowLayout {
                KeyButton {
                    text: words.text("ui-add-folder")
                    onClicked: panel.addRequested()
                }
                KeyButton {
                    text: words.text("ui-rescan-all")
                    enabled: panel.hasRoots
                    onClicked: panel.rescanRequested()
                }
                KeyButton {
                    text: words.text("ui-open-unavailable-folder")
                    visible: panel.yandexMarkCount > 0
                    onClicked: panel.openUnavailableFolderRequested()
                }
                Item {
                    Layout.fillWidth: true
                }
                KeyButton {
                    text: words.text("ui-close")
                    onClicked: panel.dismissed()
                }
            }
        }
    }
}
