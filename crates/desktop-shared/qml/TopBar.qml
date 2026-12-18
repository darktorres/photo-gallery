// The top bar: the open folder and its file count, the subfolders and filters, the sort, the saved views and the size
// slider. It shows the state and reports what the user asks for (signals); the page makes the calls on the Rust objects.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery

ToolBar {
    id: bar
    Words {
        id: words
    }
    // The open folder ("" for all folders), whether subfolders are in, the sort's direction, and the saved views.
    required property string folder
    required property bool recursive
    // What the empty folder is: 0 all folders, 1 the drive roots' own files, 2 a folder (the shell's folderKind).
    required property int folderKind
    required property bool descending
    required property var savedViews
    required property bool hasSavedViews
    // The gallery: whether a list is loading, the files shown, the filter counts, and whether the filter bar is open.
    required property bool loading
    required property int fileCount
    required property int filterActive
    required property int filterTotal
    // The rejected files the hide leaves out of the list (R): the button after the count lists them.
    required property int hidden
    // The folder's total is not counted yet (Filters.countsPending): the total reads as pending, not as 0 or the last folder's.
    required property bool filterCountsPending
    required property bool filterCountsFailed
    required property bool filtersOpen
    // The grid's row height, which the size slider shows.
    required property real rowHeight
    // The row heights the grid takes (the shell's bounds, the same the controller clamps to).
    required property int minRowHeight
    required property int maxRowHeight

    // The sort box's names (its keys are pg_client::sort::KEYS, in the same order).
    readonly property list<string> sortNames: [words.text("ui-sort-name"), words.text("ui-sort-file-type"), words.text("ui-sort-file-size"), words.text("ui-sort-modified"), words.text("ui-sort-taken"), words.text("ui-sort-created"), words.text("ui-sort-rating"), words.text("ui-sort-megapixels"), words.text("ui-sort-width"), words.text("ui-sort-height"), words.text("ui-sort-aspect-ratio"), words.text("ui-sort-duration"), words.text("ui-sort-frames"), words.text("ui-sort-verdict"), words.text("ui-sort-border-depth")]
    // The sort box's index, and its text (the save-view dialog says it).
    property alias sortIndex: sortBox.currentIndex
    readonly property string sortText: sortBox.currentText
    // The saved views menu is open.
    readonly property bool viewsMenuOpen: viewsMenu.menuOpen

    signal filtersToggled
    signal recursiveToggled(bool on)
    signal sortActivated(int index)
    signal descendingToggled
    signal viewChosen(string name)
    signal viewDeleteRequested(string name)
    signal saveViewRequested
    signal libraryRequested
    signal sizeChosen(real size)
    signal showRejectedRequested

    // Opens the saved views menu (the test hook --menu=views).
    function openViewsMenu() {
        viewsMenu.open();
    }

    anchors.left: parent.left
    anchors.right: parent.right

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        spacing: 12
        Label {
            textFormat: Text.PlainText
            // The empty folder's name comes from Rust (folderKind), so it matches the tree's row.
            text: bar.folder.length ? bar.folder : bar.folderKind === 1 ? words.text("ui-drive-roots") : words.text("ui-all-folders")
            font.bold: true
            elide: Text.ElideMiddle
            Layout.maximumWidth: 600
        }
        Label {
            textFormat: Text.PlainText
            color: Theme.captionText
            text: (bar.loading && bar.fileCount === 0 ? words.text("ui-loading") : bar.filterActive > 0 ? words.phrase("ui-files-of", 0, words.count(bar.fileCount), bar.filterCountsFailed ? words.text("ui-count-failed") : bar.filterCountsPending ? words.text("ui-count-pending") : words.count(bar.filterTotal)) : words.phrase("ui-files", bar.fileCount, words.count(bar.fileCount), "")) + (bar.hidden > 0 ? " · " : "")
        }
        // The rejected files the hide leaves out: a flat button that lists them (the hide off), elided to its width.
        KeyButton {
            id: hiddenButton
            visible: bar.hidden > 0
            flat: true
            text: words.phrase("ui-rejected-hidden", bar.hidden, words.count(bar.hidden), "")
            contentItem: Label {
                textFormat: Text.PlainText
                text: hiddenButton.text
                color: hiddenButton.palette.buttonText
                elide: Text.ElideRight
                verticalAlignment: Text.AlignVCenter
            }
            implicitWidth: Math.max(80, implicitContentWidth + leftPadding + rightPadding)
            Layout.maximumWidth: 240
            onClicked: bar.showRejectedRequested()
            ToolTip.visible: hovered
            ToolTip.text: words.text("ui-show-rejected-too")
            Accessible.role: Accessible.Link
            Accessible.name: hiddenButton.text
        }
        BusyIndicator {
            running: bar.loading
            visible: running
            Layout.preferredWidth: 20
            Layout.preferredHeight: 20
        }
        KeyCheckBox {
            text: words.text("ui-include-subfolders")
            checked: bar.recursive
            onToggled: bar.recursiveToggled(checked)
        }
        KeyButton {
            text: (bar.filterActive > 0 ? words.phrase("ui-filters-count", 0, words.count(bar.filterActive), "") : words.text("ui-filters")) + (bar.filtersOpen ? " ▴" : " ▾")
            font.family: Theme.symbolFamily
            highlighted: bar.filterActive > 0
            onClicked: bar.filtersToggled()
            ToolTip.visible: hovered
            ToolTip.text: words.text("ui-filters-tooltip")
        }
        KeyDropDown {
            id: sortBox
            objectName: "sortBox"
            Accessible.name: words.text("ui-sort")
            model: bar.sortNames
            // Taken by Tab, not by a click: a pick with the mouse leaves the focus where it was, and the arrow keys step
            // the box as they should (the keys go to it once it is tabbed to).
            focusPolicy: Qt.TabFocus
            // Name reads A→Z; the others start with the largest, newest or longest.
            onActivated: i => bar.sortActivated(i)
            Layout.preferredWidth: 160
        }
        KeyButton {
            text: bar.descending ? "↓" : "↑"
            onClicked: bar.descendingToggled()
            ToolTip.visible: hovered
            ToolTip.text: bar.descending ? words.text("ui-sort-descending") : words.text("ui-sort-ascending")
            Accessible.name: ToolTip.text
            Layout.preferredWidth: 32
        }
        // Saved views (a rating app's bookmarks): a folder with its subfolders, filters and sort, by name.
        ViewsMenu {
            id: viewsMenu
            savedViews: bar.savedViews
            hasSavedViews: bar.hasSavedViews
            onViewChosen: name => bar.viewChosen(name)
            onViewDeleteRequested: name => bar.viewDeleteRequested(name)
            onSaveViewRequested: bar.saveViewRequested()
        }
        Item {
            Layout.fillWidth: true
        }
        KeyButton {
            objectName: "library"
            text: words.text("ui-library")
            onClicked: bar.libraryRequested()
        }
        Label {
            text: words.text("ui-size")
        }
        KeySlider {
            from: bar.minRowHeight
            to: bar.maxRowHeight
            value: bar.rowHeight
            // One pixel per arrow key (the default 0.1 changes the row height only after about six presses).
            stepSize: 1
            // Taken by Tab, not by a click: dragging it leaves the grid's focus (and Ctrl+plus/minus) where it was.
            focusPolicy: Qt.TabFocus
            onMoved: bar.sizeChosen(value)
            Accessible.name: words.text("ui-size")
            Layout.preferredWidth: 220
        }
        // The row height in pixels, typed in directly; the slider and the keys set it too, and this box follows them.
        KeyNumberBox {
            id: sizeBox
            from: bar.minRowHeight
            to: bar.maxRowHeight
            editable: true
            Accessible.name: words.text("ui-size")
            onValueModified: bar.sizeChosen(value)
            Layout.preferredWidth: 110
            // Follows the row height whatever set it (a typed value would otherwise break a plain binding).
            Binding on value {
                value: Math.round(bar.rowHeight)
                restoreMode: Binding.RestoreNone
            }
        }
        Label {
            text: words.text("ui-px")
        }
    }
}
