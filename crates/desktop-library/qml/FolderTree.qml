// The merged folder tree on the left of the window: a folder on several drives is one node. A click shows the folder (the
// page opens it), the arrow or a double click expands or collapses it (the page calls the FolderModel).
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

    // Row `row` was clicked: it is the current row here; the page opens its folder.
    signal folderOpened(int row)
    // Row `row` was asked to expand or collapse.
    signal toggleRequested(int row)

    // The words of the first rows ("All folders", "Drive roots"): the model gives a row's kind, not its words.
    Words {
        id: words
    }

    clip: true
    model: folders
    currentIndex: 0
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
    delegate: ItemDelegate {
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
        height: 26
        rightPadding: 18  // clear of the scrollbar
        highlighted: ListView.isCurrentItem && !tree.folders.failed
        contentItem: RowLayout {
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
        // The arrow's own press is answered by the arrow (above): the row only takes presses on its name.
        onClicked: {
            if (arrowHover.hovered)
                return;
            tree.currentIndex = node.index;
            tree.folderOpened(node.index);
        }
        onDoubleClicked: {
            if (!arrowHover.hovered)
                tree.toggleRequested(node.index);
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
    Connections {
        target: tree.folders
        function onRowsInserted() {
            tree.refreshTop();
        }
        function onRowsRemoved() {
            tree.refreshTop();
        }
        function onModelReset() {
            tree.refreshTop();
        }
    }

    // A child of the view itself, not of its content, so y 0 is the top of the view: the rows scroll under it.
    Column {
        id: pinned
        z: 1
        y: 0
        width: tree.width

        Repeater {
            model: tree.pinnedRows
            delegate: ItemDelegate {
                id: pin
                // The row's depth: the pinned rows run from the outermost, at depth 0.
                required property int index
                required property int modelData
                width: pinned.width
                height: 26
                rightPadding: 18  // clear of the scrollbar
                highlighted: tree.currentIndex === pin.modelData
                contentItem: RowLayout {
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
                                    tree.toggleRequested(pin.modelData);
                            }
                        }
                    }
                    Label {
                        textFormat: Text.PlainText
                        text: tree.pinnedNames[pin.index]
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                }
                // A click shows the folder, as a click on its row does.
                onClicked: {
                    tree.currentIndex = pin.modelData;
                    tree.folderOpened(pin.modelData);
                }
            }
        }
    }
}
