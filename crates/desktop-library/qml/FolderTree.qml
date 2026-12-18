// The merged folder tree on the left of the window: a folder on several drives is one node. A click shows the folder (the
// page opens it), the arrow or a double click expands or collapses it (the page calls the FolderModel).
// The keys: one Tab stop. Up, Down, Home and End move the keys' row (`currentIndex`); Right opens a closed folder or goes
// to the first folder inside an open one; Left closes an open folder or goes to the folder it is in; Enter and Space list
// the row's folder and the keys stay here. The listed folder (`listedRow`) is the highlighted row, or the nearest shown
// folder above it when a collapsed folder holds it.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery
import pg.gallery.library

WheelListView {
    id: tree
    // The folders: the tree's rows.
    required property FolderModel folders

    // Row `row` was listed: a click lists it (`keepKeys` false: the grid takes the keys); Enter and Space list the keys' row
    // and keep the keys here (`keepKeys` true).
    signal folderOpened(int row, bool keepKeys)
    // Row `row` was asked to expand or collapse.
    signal toggleRequested(int row)

    // The words of the first rows ("All folders", "Drive roots"): the model gives a row's kind, not its words.
    Words {
        id: words
    }

    // A row's height; the pinned rows are as tall, so their count is the height they cover at the top.
    readonly property int rowHeight: 26
    // The listed folder's row (`FolderModel.listedRow`), -1 for none. Read again when the rows or the listing change.
    property int listedRow: -1
    // The keys' folder: the keys' row (`currentIndex`) is held by it, so the keys stay on their folder when the rows change
    // (a folder above opens, a scan makes the tree again). Set with `setKey`, which every move of the keys goes through.
    property string keyFolder: ""

    clip: true
    model: folders
    currentIndex: 0
    activeFocusOnTab: true
    focusPolicy: Qt.ClickFocus
    ScrollBar.vertical: ScrollBar {}
    // The first read of the tree failed (`folders.failed`): the failure is said above the rows, and no row is highlighted.
    header: Label {
        width: tree.width
        padding: 8
        wrapMode: Text.WordWrap
        textFormat: Text.PlainText
        color: Theme.errorText
        text: words.text("ui-folders-unreadable")
        visible: tree.folders.failed
        height: visible ? implicitHeight : 0
    }

    // Moves the keys to a row, and holds it by its folder.
    function setKey(row) {
        currentIndex = row;
        keyFolder = folders.keyOfRow(row);
    }

    // The rows changed (a toggle, a scan): the keys stay on their folder's row, the listed folder is highlighted again.
    function keepKey() {
        const row = folders.rowOfKey(keyFolder);
        if (row >= 0) {
            if (row !== currentIndex)
                currentIndex = row;
        } else {
            keyFolder = folders.keyOfRow(currentIndex);
        }
    }

    function refreshListed() {
        listedRow = folders.listedRow();
    }

    // Opens or closes a row's folder (its arrow, a double click, Right or Left). Closing a folder that holds the keys moves
    // them to the folder, so they are not left on a row that is going away.
    function requestToggle(row) {
        if (folders.toggleCloses(row) && folders.pinnedRows(currentIndex).indexOf(row) >= 0)
            setKey(row);
        toggleRequested(row);
    }

    // Moves the keys to a row and shows it. Up goes to a row under the pinned rows at the top: it is shown below them.
    function moveTo(row) {
        if (row < 0 || row >= count || row === currentIndex)
            return;
        const up = row < currentIndex;
        setKey(row);
        if (up) {
            positionViewAtIndex(row, ListView.Beginning);
            contentY = Math.max(0, contentY - pinnedRows.length * rowHeight);
        } else {
            positionViewAtIndex(row, ListView.Contain);
        }
    }

    Keys.onPressed: event => {
        if (event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))
            return;
        const row = tree.currentIndex;
        switch (event.key) {
        case Qt.Key_Up:
            tree.moveTo(Math.max(0, row - 1));
            break;
        case Qt.Key_Down:
            tree.moveTo(row < 0 ? 0 : Math.min(tree.count - 1, row + 1));
            break;
        case Qt.Key_Home:
            tree.moveTo(0);
            break;
        case Qt.Key_End:
            tree.moveTo(tree.count - 1);
            break;
        case Qt.Key_Right:
            if (folders.toggleOpens(row))
                tree.requestToggle(row);
            else if (folders.toggleCloses(row) && row + 1 < tree.count)
                tree.moveTo(row + 1);
            break;
        case Qt.Key_Left:
            if (folders.toggleCloses(row)) {
                tree.requestToggle(row);
            } else {
                const holders = folders.pinnedRows(row);
                if (holders.length > 0)
                    tree.moveTo(holders[holders.length - 1]);
            }
            break;
        case Qt.Key_Return:
        case Qt.Key_Enter:
        case Qt.Key_Space:
            if (row >= 0)
                tree.folderOpened(row, true);
            break;
        default:
            return;
        }
        event.accepted = true;
    }

    // The rows changed under the keys and the listing: the view's top row, the listed row, and the keys' row.
    Connections {
        target: tree.folders
        function onRowsInserted() {
            tree.refreshTop();
            tree.refreshListed();
            tree.keepKey();
        }
        function onRowsRemoved() {
            tree.refreshTop();
            tree.refreshListed();
            tree.keepKey();
        }
        function onModelReset() {
            tree.refreshTop();
            tree.refreshListed();
            tree.keepKey();
        }
    }

    delegate: Item {
        id: node
        required property int index
        required property string name
        required property int depth
        required property bool expandable
        required property bool expanded
        required property double total
        required property string drives
        required property bool merged
        // 0: "All" (every folder, with subfolders), 1: "Drive roots" (their own files only), 2: a folder.
        required property int kind
        width: ListView.view.width
        height: tree.rowHeight
        // The listed folder's row is highlighted, as a chosen row of a list. The rows answer only the mouse: the keys are the
        // tree's (one Tab stop, D2), so a row takes no focus and no key.
        readonly property bool highlighted: node.index === tree.listedRow && !tree.folders.failed
        // A reader names the row as the row shows it, and says whether it is the listed folder (plan 5.9).
        Accessible.role: Accessible.TreeItem
        Accessible.name: node.kind === 0 ? words.text("ui-all-folders") : node.kind === 1 ? words.text("ui-drive-roots") : node.name
        Accessible.selected: node.highlighted
        Rectangle {
            anchors.fill: parent
            color: node.highlighted ? Theme.chosenRow : rowMouse.containsMouse ? Theme.currentRow : "transparent"
        }
        // Under the content, so the arrow's own handlers get their presses (see the arrow).
        MouseArea {
            id: rowMouse
            anchors.fill: parent
            hoverEnabled: true
            acceptedButtons: Qt.LeftButton
            onClicked: {
                if (arrowHover.hovered)
                    return;
                tree.setKey(node.index);
                tree.folderOpened(node.index, false);
            }
            onDoubleClicked: {
                if (!arrowHover.hovered)
                    tree.requestToggle(node.index);
            }
        }
        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: 8
            anchors.rightMargin: 18  // clear of the scrollbar
            spacing: 4
            Item {
                Layout.preferredWidth: node.depth * 14
            }
            Label {
                textFormat: Text.PlainText
                text: node.expandable ? (node.expanded ? "▾" : "▸") : ""
                font.family: Theme.symbolFamily
                Layout.preferredWidth: 12
                // The arrow over the row: a press here expands or collapses, and the row does not list the folder. A double
                // tap is the double click, which the row answers (onDoubleClicked): one toggle for it, not two.
                HoverHandler {
                    id: arrowHover
                }
                TapHandler {
                    onTapped: {
                        if (tapCount === 1)
                            tree.requestToggle(node.index);
                    }
                }
            }
            Label {
                textFormat: Text.PlainText
                text: node.kind === 0 ? words.text("ui-all-folders") : node.kind === 1 ? words.text("ui-drive-roots") : node.name
                elide: Text.ElideRight
                Layout.fillWidth: true
            }
            // Folders present on more than one drive are merged into this one node.
            Label {
                textFormat: Text.PlainText
                text: node.drives
                color: Theme.drivesText
                visible: node.merged
                font.pixelSize: 11
            }
            Label {
                textFormat: Text.PlainText
                text: words.count(node.total)
                color: Theme.hintText
                font.pixelSize: 11
            }
        }
        // The keys' row, when the tree has the keys.
        Rectangle {
            anchors.fill: parent
            color: "transparent"
            border.color: Theme.selectionOutline
            border.width: 1
            visible: tree.activeFocus && node.ListView.isCurrentItem
        }
    }

    // The folders the top row sits in, outermost first, pinned over the top of the view while the rows under them scroll
    // past: a folder with many subfolders stays shown as its children are scrolled. The model is read by the window
    // (`pinnedRows(topRow)`, `pinnedNames(topRow)`), so the pinned rows are its rows by number.
    required property var pinnedRows
    required property list<string> pinnedNames

    // The row at the top of the view, -1 for none. Read again as the view scrolls and as the rows change.
    property int topRow: -1
    function refreshTop() {
        topRow = indexAt(1, contentY);
    }

    onContentYChanged: refreshTop()

    // A child of the view itself, not of its content, so y 0 is the top of the view: the rows scroll under it.
    Column {
        id: pinned
        z: 1
        y: 0
        width: tree.width

        Repeater {
            model: tree.pinnedRows
            delegate: Item {
                id: pin
                // The row's depth: the pinned rows run from the outermost, at depth 0.
                required property int index
                required property int modelData
                width: pinned.width
                height: tree.rowHeight
                // Highlighted and keyed as the rows are; the pinned rows take no focus and no key (D2).
                readonly property bool highlighted: pin.modelData === tree.listedRow && !tree.folders.failed
                Rectangle {
                    anchors.fill: parent
                    color: pin.highlighted ? Theme.chosenRow : pinMouse.containsMouse ? Theme.currentRow : "transparent"
                }
                // Under the content, so the arrow's own tap handler gets its presses.
                MouseArea {
                    id: pinMouse
                    anchors.fill: parent
                    hoverEnabled: true
                    acceptedButtons: Qt.LeftButton
                    // A click shows the folder, as a click on its row does.
                    onClicked: {
                        tree.setKey(pin.modelData);
                        tree.folderOpened(pin.modelData, false);
                    }
                }
                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: 8
                    anchors.rightMargin: 18  // clear of the scrollbar
                    spacing: 4
                    Item {
                        Layout.preferredWidth: pin.index * 14
                    }
                    Label {
                        textFormat: Text.PlainText
                        text: "▾"
                        font.family: Theme.symbolFamily
                        Layout.preferredWidth: 12
                        // The arrow collapses the folder, as the row's arrow does.
                        TapHandler {
                            onTapped: {
                                if (tapCount === 1)
                                    tree.requestToggle(pin.modelData);
                            }
                        }
                    }
                    Label {
                        textFormat: Text.PlainText
                        // Empty for the moment a pinned row is made before the names are read again.
                        text: tree.pinnedNames[pin.index] ?? ""
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                }
                Rectangle {
                    anchors.fill: parent
                    color: "transparent"
                    border.color: Theme.selectionOutline
                    border.width: 1
                    visible: tree.activeFocus && pin.modelData === tree.currentIndex
                }
            }
        }
    }
}
