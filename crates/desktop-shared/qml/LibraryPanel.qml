// The library's folders over the window: added, removed and rescanned here; the background job imports them. Made the
// first time it is opened (the page's libraryLoader), then kept. Its actions are signals: the page makes the library calls.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery

ModalPanel {
    id: panel
    // The folders' list has the keys when the panel opens (its Up and Down move the row; Tab goes on to the row's buttons).
    home: rootList
    Words {
        id: words
    }
    // The folders' rows: kept in step with `roots` by `syncRoots`, which moves, inserts and removes rows (a row whose folder
    // stays keeps its delegate, its focus and its place), instead of making every row again at each change (F38).
    ListModel {
        id: rootRows
    }
    // The removals' rows (plan 5.3.4): the same, for the folders being removed for good, kept or still going, so a removal that
    // stays keeps its delegate and its Discard button's focus.
    ListModel {
        id: keptRows
    }
    ListModel {
        id: removingRows
    }
    // Brings the rows in step with the list `want` of paths: a row that stays is moved, not made again.
    function syncRows(rows, want) {
        for (let i = 0; i < want.length; i++) {
            if (i < rows.count && rows.get(i).path === want[i])
                continue;
            let found = -1;
            for (let j = i + 1; j < rows.count; j++) {
                if (rows.get(j).path === want[i]) {
                    found = j;
                    break;
                }
            }
            if (found >= 0)
                rows.move(found, i, 1);
            else
                rows.insert(i, {path: want[i]});
        }
        while (rows.count > want.length)
            rows.remove(rows.count - 1);
    }
    function syncRoots() {
        syncRows(rootRows, panel.roots);
    }
    function syncRemovals() {
        syncRows(keptRows, panel.keptRemovals);
        syncRows(removingRows, panel.removingRemovals);
    }
    onRootsChanged: syncRoots()
    onKeptRemovalsChanged: syncRemovals()
    onRemovingRemovalsChanged: syncRemovals()
    Component.onCompleted: {
        syncRoots();
        syncRemovals();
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
                    // Tab goes on to the current row's Rescan (the Tab from its Remove leaves the row, see the buttons).
                    Keys.onTabPressed: event => {
                        const row = rootList.currentItem;
                        if (row && row.rescanKey) {
                            row.rescanKey.forceActiveFocus();
                            event.accepted = true;
                        }
                    }
                    ScrollBar.vertical: ScrollBar {}
                    delegate: Item {
                        id: rootRow
                        required property string path
                        required property int index
                        readonly property bool current: rootRow.ListView.isCurrentItem
                        // The row's buttons, for the list's Tab.
                        readonly property Item rescanKey: rescanButton
                        readonly property Item removeKey: removeButton
                        width: ListView.view.width
                        implicitHeight: rootLine.implicitHeight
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
                            Label {
                                text: rootRow.path
                                textFormat: Text.PlainText
                                elide: Text.ElideMiddle
                                Layout.fillWidth: true
                            }
                            // Not Tab stops of their own: the list takes Tab to the current row's buttons (see its Keys), so no
                            // other row's button is reached, and a click does not take the keys from the list.
                            KeyButton {
                                id: rescanButton
                                objectName: "rescanRoot"
                                text: words.text("ui-rescan-folder")
                                flat: true
                                focusPolicy: Qt.NoFocus
                                onClicked: panel.rescanRootRequested(rootRow.index)
                                // Tab goes on to Remove; Shift+Tab goes back to the list.
                                Keys.onTabPressed: event => {
                                    rootRow.removeKey.forceActiveFocus();
                                    event.accepted = true;
                                }
                            }
                            KeyButton {
                                id: removeButton
                                objectName: "removeRoot"
                                text: words.text("ui-remove")
                                flat: true
                                focusPolicy: Qt.NoFocus
                                onClicked: panel.removeRequested(rootRow.index)
                                // Tab leaves the row (the next control in the panel's order); Shift+Tab is the list's (below).
                                Keys.onTabPressed: event => {
                                    event.accepted = true;
                                    removeButton.nextItemInFocusChain(true).forceActiveFocus();
                                }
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
                            text: words.text("ui-discard-removal")
                            flat: true
                            onClicked: panel.discardRequested(keptRow.index)
                        }
                    }
                }
                Repeater {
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
