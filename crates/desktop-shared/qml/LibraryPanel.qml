// The library's folders over the window: added, removed and rescanned here; the background job imports them. Made the
// first time it is opened (the page's libraryLoader), then kept. Its actions are signals: the page makes the library calls.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery
import pg.gallery.library

ModalPanel {
    id: panel
    // The folders' list has the keys when the panel opens (its Up and Down move the row; Tab goes on to the row's buttons).
    home: rootList
    // The folders' list takes the keys when the panel opens or the focus guard asks for them (the list is its own).
    onHomeNeeded: rootList.forceActiveFocus()
    Words {
        id: words
    }
    // The folders' rows, the paths of `roots`: the model brings its rows in step with each list it is given (`setPaths`), so a
    // row whose folder stays keeps its delegate, its focus and its place, instead of making every row again at each change (F38).
    PathRows {
        id: rootRows
    }
    // The removals' rows (plan 5.3.4): the same, for the folders being removed for good, kept or still going, so a removal that
    // stays keeps its delegate and its Discard button's focus.
    PathRows {
        id: keptRows
    }
    PathRows {
        id: removingRows
    }
    onRootsChanged: rootRows.setPaths(panel.roots)
    onKeptRemovalsChanged: keptRows.setPaths(panel.keptRemovals)
    onRemovingRemovalsChanged: removingRows.setPaths(panel.removingRemovals)
    Component.onCompleted: {
        rootRows.setPaths(panel.roots);
        keptRows.setPaths(panel.keptRemovals);
        removingRows.setPaths(panel.removingRemovals);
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

    PanelFrame {
        anchors.centerIn: parent
        // At most the window less 32 px (plan 5): 720 by 640 where there is room for it.
        width: Math.min(720, parent.width - 32)
        height: Math.min(640, parent.height - 32)
        title: words.text("ui-library-folders")
        bodySpacing: 10
        // Close is at the top right, with its tooltip (plan 5).
        actions: [
            KeyButton {
                objectName: "libraryClose"
                text: words.text("ui-close")
                ToolTip.visible: hovered
                ToolTip.text: words.text("ui-close-tooltip")
                onClicked: panel.dismissed()
            }
        ]

        Label {
            text: words.text("ui-library-intro")
            color: Theme.captionText
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
        // The folders sit in an inset pane, the list's own (plan 5): the rows and the edge of the pane are the list's.
        ListPane {
            Layout.fillWidth: true
            Layout.fillHeight: true
            // The folders: one Tab stop and the panel's home (F43). Up and Down move the current row, and the view follows it;
            // Tab goes on to the current row's two buttons, and no other row's are stops.
            WheelListView {
                id: rootList
                objectName: "rootList"
                anchors.fill: parent
                clip: true
                model: rootRows
                activeFocusOnTab: true
                focusPolicy: Qt.ClickFocus
                currentIndex: 0
                onCountChanged: currentIndex = Math.max(0, Math.min(count - 1, currentIndex))
                // The list has the keys before its row moves, so the button that had them leaves the Tab order (the row's
                // buttons are stops only in the current row).
                Keys.onPressed: event => {
                    if ((event.modifiers & ~Qt.KeypadModifier) !== Qt.NoModifier || rootList.count === 0)
                        return;
                    if (event.key !== Qt.Key_Up && event.key !== Qt.Key_Down)
                        return;
                    rootList.forceActiveFocus();
                    rootList.currentIndex = event.key === Qt.Key_Up ? Math.max(0, rootList.currentIndex - 1) : Math.min(rootList.count - 1, rootList.currentIndex + 1);
                    rootList.positionViewAtIndex(rootList.currentIndex, ListView.Contain);
                    event.accepted = true;
                }
                ScrollBar.vertical: ScrollBar {}
                delegate: Item {
                    id: rootRow
                    required property string path
                    required property int index
                    readonly property bool current: rootRow.ListView.isCurrentItem
                    width: ListView.view.width
                    // Plan 5: a folder row is 40 px.
                    implicitHeight: 40
                    // The current row, while the list has the keys.
                    Rectangle {
                        anchors.fill: parent
                        visible: rootList.activeFocus && rootRow.current
                        color: Theme.currentRow
                    }
                    // A click on the row makes it current and gives the list the keys.
                    TapHandler {
                        onTapped: {
                            rootList.currentIndex = rootRow.index;
                            rootList.forceActiveFocus();
                        }
                    }
                    RowLayout {
                        id: rootLine
                        anchors.fill: parent
                        anchors.leftMargin: 8
                        anchors.rightMargin: 8
                        Label {
                            text: rootRow.path
                            textFormat: Text.PlainText
                            elide: Text.ElideMiddle
                            Layout.fillWidth: true
                        }
                        // Tab stops only in the current row: the list's Tab goes to them, in order, then on to the next control.
                        // Other rows' buttons take no focus, and a click does not take the keys from the list.
                        KeyButton {
                            objectName: "rescanRoot"
                            text: words.text("ui-rescan-folder")
                            flat: true
                            focusPolicy: rootList.currentIndex === rootRow.index ? Qt.TabFocus : Qt.NoFocus
                            onClicked: panel.rescanRootRequested(rootRow.index)
                        }
                        KeyButton {
                            objectName: "removeRoot"
                            text: words.text("ui-remove")
                            flat: true
                            focusPolicy: rootList.currentIndex === rootRow.index ? Qt.TabFocus : Qt.NoFocus
                            onClicked: panel.removeRequested(rootRow.index)
                        }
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
        // The folders being removed for good (their files are going, or kept for a write not yet finished). They sit in a scroll
        // area of their own, so that a focused Discard can be scrolled to (plan 5): at most 120 px high, the rest is scrolled to.
        WheelFlickable {
            id: removalsFlick
            objectName: "removalsFlick"
            visible: panel.hasRemovals
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(120, removalsColumn.implicitHeight)
            clip: true
            contentWidth: width
            contentHeight: removalsColumn.implicitHeight
            ScrollBar.vertical: SlimScrollBar {}
            ColumnLayout {
                id: removalsColumn
                width: removalsFlick.width
                Label {
                    text: words.text("ui-removal-heading") + " (" + (keptRepeater.count + removingRepeater.count) + ")"
                    textFormat: Text.PlainText
                    color: Theme.captionText
                    font.bold: true
                }
                Repeater {
                    id: keptRepeater
                    objectName: "keptRemovals"
                    model: keptRows
                    delegate: RowLayout {
                        id: keptRow
                        required property int index
                        required property string path
                        Layout.fillWidth: true
                        Label {
                            text: keptRow.path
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
                            id: discardButton
                            text: words.text("ui-discard-removal")
                            flat: true
                            onClicked: panel.discardRequested(keptRow.index)
                            // A focused Discard is scrolled to: its row is shown in the removals' scroll area (plan 5).
                            onActiveFocusChanged: {
                                if (activeFocus)
                                    removalsFlick.showItem(discardButton);
                            }
                        }
                    }
                }
                Repeater {
                    id: removingRepeater
                    objectName: "removingRemovals"
                    model: removingRows
                    delegate: RowLayout {
                        id: removingRow
                        required property string path
                        Layout.fillWidth: true
                        Label {
                            text: removingRow.path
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
        }
        Label {
            text: words.text("ui-settings-heading")
            color: Theme.captionText
            font.bold: true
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
                objectName: "addFolder"
                text: words.text("ui-add-folder")
                primary: true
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
        }
    }
}
