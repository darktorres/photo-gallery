// The merged folder tree on the left of the window: a folder on several drives is one node. A click shows the folder, the
// arrow or a double click expands or collapses it. This file is the view and its motion: the rows, the highlight, the pinned
// rows and where the keys are on the view. It asks the FolderModel for nothing: the page (GalleryPage) asks the model, and
// calls back here, so each decision is the page's and a key press goes out as a signal.
// The keys: one Tab stop. Up, Down, Home and End move the keys' row (`currentIndex`); Right and Left are the page's to decide
// (`expandKey`, `collapseKey`); Enter and Space list the row's folder and the keys stay here. The listed folder (`listedRow`)
// is the highlighted row, or the nearest shown folder above it when a collapsed folder holds it.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Controls.impl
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
    // Row `row` was asked to expand or collapse: its arrow, a double click, or a pinned row's arrow.
    signal toggleRequested(int row)
    // The keys asked to open (Right) or close (Left) their row `row`: the page decides what that does.
    signal expandKey(int row)
    signal collapseKey(int row)
    // The keys moved to row `row` (`setKeyRow`): the page holds the row by its folder.
    signal keysMoved(int row)

    // The words of the first rows ("All folders", "Drive roots"): the model gives a row's kind, not its words.
    Words {
        id: words
    }

    // A row's height; the pinned rows are as tall, so their count is the height they cover at the top.
    readonly property int rowHeight: 26
    // The first read of the tree failed: the failure is said above the rows, and no row is highlighted. The page sets it.
    required property bool failed
    // The listed folder's row, -1 for none. The page sets it when the rows or the listing change.
    required property int listedRow
    // The folders the top row sits in, outermost first, pinned over the top of the view while the rows under them scroll
    // past, and their names. The page sets both, from the model, for `topRow`.
    required property var pinnedRows
    required property list<string> pinnedNames

    // The row at the top of the view, -1 for none. Read again as the view scrolls and as the rows change.
    property int topRow: -1

    clip: true
    model: folders
    currentIndex: 0
    activeFocusOnTab: true
    focusPolicy: Qt.ClickFocus
    ScrollBar.vertical: ScrollBar {}
    header: Label {
        width: tree.width
        padding: 8
        wrapMode: Text.WordWrap
        textFormat: Text.PlainText
        color: Theme.dangerText
        text: words.text("ui-folders-unreadable")
        visible: tree.failed
        height: visible ? implicitHeight : 0
    }

    // Moves the keys to a row. The page holds the row by its folder (`keysMoved`).
    function setKeyRow(row: int): void {
        currentIndex = row;
        tree.keysMoved(row);
    }

    // Moves the keys to a row and shows it. Up goes to a row under the pinned rows at the top: it is shown below them.
    function moveTo(row: int): void {
        if (row < 0 || row >= count || row === currentIndex)
            return;
        const up = row < currentIndex;
        setKeyRow(row);
        if (up) {
            positionViewAtIndex(row, ListView.Beginning);
            contentY = Math.max(0, contentY - pinnedRepeater.count * rowHeight);
        } else {
            positionViewAtIndex(row, ListView.Contain);
        }
    }

    // The row at the top of the view is read again: the pinned rows follow it.
    function refreshTop(): void {
        topRow = indexAt(1, contentY);
    }

    onContentYChanged: refreshTop()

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
            if (row >= 0)
                tree.expandKey(row);
            break;
        case Qt.Key_Left:
            if (row >= 0)
                tree.collapseKey(row);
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
        readonly property bool highlighted: node.index === tree.listedRow && !tree.failed
        // A reader names the row as the row shows it, and says whether it is the listed folder (plan 5.9).
        Accessible.role: Accessible.TreeItem
        Accessible.name: node.kind === 0 ? words.text("ui-all-folders") : node.kind === 1 ? words.text("ui-drive-roots") : node.name
        Accessible.selected: node.highlighted
        // A rounded highlight, inset from the row's edges so that rows next to each other do not run together.
        Rectangle {
            anchors.fill: parent
            anchors.margins: 2
            radius: Theme.radius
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
                tree.setKeyRow(node.index);
                tree.folderOpened(node.index, false);
            }
            onDoubleClicked: {
                if (!arrowHover.hovered)
                    tree.toggleRequested(node.index);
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
            Item {
                Layout.preferredWidth: 12
                Layout.fillHeight: true
                // The chevron, right when the folder is shut and down when it is open; none for a folder with nothing under it.
                ColorImage {
                    anchors.centerIn: parent
                    visible: node.expandable
                    source: Theme.iconPath + (node.expanded ? "chevron-down.svg" : "chevron-right.svg")
                    color: Theme.paletteText
                    sourceSize.width: 12
                    sourceSize.height: 12
                }
                // The arrow over the row: a press here expands or collapses, and the row does not list the folder. A double
                // tap is the double click, which the row answers (onDoubleClicked): one toggle for it, not two.
                HoverHandler {
                    id: arrowHover
                }
                TapHandler {
                    onTapped: {
                        if (tapCount === 1)
                            tree.toggleRequested(node.index);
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
            anchors.margins: 2
            radius: Theme.radius
            color: "transparent"
            border.color: Theme.selectionOutline
            border.width: 1
            visible: tree.activeFocus && node.ListView.isCurrentItem
        }
    }

    // A child of the view itself, not of its content, so y 0 is the top of the view: the rows scroll under it.
    Column {
        id: pinned
        z: 1
        y: 0
        width: tree.width

        Repeater {
            id: pinnedRepeater
            model: tree.pinnedRows
            delegate: Item {
                id: pin
                // The row's depth: the pinned rows run from the outermost, at depth 0.
                required property int index
                required property int modelData
                width: pinned.width
                height: tree.rowHeight
                // Highlighted and keyed as the rows are; the pinned rows take no focus and no key (D2).
                readonly property bool highlighted: pin.modelData === tree.listedRow && !tree.failed
                // Opaque, so the rows scrolling under the pinned rows do not show through them.
                Rectangle {
                    anchors.fill: parent
                    color: Theme.windowFill
                }
                Rectangle {
                    anchors.fill: parent
                    anchors.margins: 2
                    radius: Theme.radius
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
                        tree.setKeyRow(pin.modelData);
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
                    Item {
                        Layout.preferredWidth: 12
                        Layout.fillHeight: true
                        ColorImage {
                            anchors.centerIn: parent
                            source: Theme.iconPath + "chevron-down.svg"
                            color: Theme.paletteText
                            sourceSize.width: 12
                            sourceSize.height: 12
                        }
                        // The arrow collapses the folder, as the row's arrow does.
                        TapHandler {
                            onTapped: {
                                if (tapCount === 1)
                                    tree.toggleRequested(pin.modelData);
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
                    anchors.margins: 2
                    radius: Theme.radius
                    color: "transparent"
                    border.color: Theme.selectionOutline
                    border.width: 1
                    visible: tree.activeFocus && pin.modelData === tree.currentIndex
                }
            }
        }
    }
}
