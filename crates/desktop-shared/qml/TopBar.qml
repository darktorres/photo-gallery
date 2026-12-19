// The top bar: the open folder and its file count, Clear filters, the subfolders and sort, the saved views, the size
// slider, the Library button and the Filters button. It shows the state and reports what the user asks for (signals);
// the page makes the calls on the Rust objects. When the window is short it gives things up in a fixed order (`step`),
// and the controls the keys are on are never among them.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery

ToolBar {
    id: bar
    implicitHeight: 46
    background: Rectangle {
        color: Theme.paletteWindow
        Rectangle {
            width: parent.width
            height: 1
            y: parent.height - 1
            color: Theme.divider
        }
    }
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
    signal clearRequested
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

    // The size controls the keys are on stay shown, whatever the step: digits typed in a box are rating keys, and a control
    // that went would hand them to the grid. The bar makes room for them (`need`).
    readonly property bool sizeBoxKeyed: sizeBox.activeFocus
    readonly property bool sliderKeyed: sizeSlider.activeFocus

    anchors.left: parent.left
    anchors.right: parent.right

    // What each part takes in words, whatever it shows now: the bar chooses from these, so showing less never changes the choice.
    component Wide: TextMetrics {
        font.pixelSize: Theme.textSize
    }
    Wide {
        id: countWide
        text: countLabel.text
    }
    Wide {
        id: clearWide
        text: words.text("ui-clear-filters")
    }
    Wide {
        id: hiddenWide
        text: bar.hiddenText
    }
    Wide {
        id: hiddenShort
        text: words.count(bar.hidden)
    }
    Wide {
        id: subfoldersWide
        text: words.text("ui-subfolders")
    }
    Wide {
        id: viewsWide
        text: words.text("ui-views")
    }
    Wide {
        id: libraryWide
        text: words.text("ui-library")
    }
    Wide {
        id: filtersWide
        text: bar.filtersText
    }
    Wide {
        id: filtersShort
        text: words.count(bar.filterActive)
    }
    Wide {
        id: sizeWide
        text: words.text("ui-size")
    }
    Wide {
        id: pxWide
        text: words.text("ui-px")
    }
    readonly property string filtersText: bar.filterActive > 0 ? words.phrase("ui-filters-count", 0, words.count(bar.filterActive), "") : words.text("ui-filters")
    readonly property string hiddenText: words.phrase("ui-rejected-hidden", bar.hidden, words.count(bar.hidden), "")
    // A button with an icon: its padding and icon (22 + 20 + 6) round the words.
    readonly property real iconOnly: 20 + 22
    // The path's room: its own width, up to 320, while the bar only drops what is there twice (the number box) or shrinks; then 120.
    TextMetrics {
        id: pathWide
        font.pixelSize: Theme.titleText
        font.bold: true
        text: pathLabel.text
    }
    function pathRoom(step: int): real {
        return step < 3 ? Math.max(120, Math.min(320, Math.ceil(pathWide.advanceWidth) + 2)) : 120;
    }

    // The width the bar needs at each step of giving way (0 gives nothing up).
    function need(step: int): real {
        const gap = step >= 2 ? 8 : 12;
        const hiddenWidth = bar.hidden === 0 ? 0 : gap + (step >= 3 ? bar.iconOnly + 6 + hiddenShort.advanceWidth : Math.min(240, hiddenWide.advanceWidth + 8));
        const iconic = step >= 4 ? 2 * bar.iconOnly : 2 * (bar.iconOnly + 6) + viewsWide.advanceWidth + libraryWide.advanceWidth;
        const subfolders = step >= 5 ? Theme.controlHeight : 18 + 8 + 6 + subfoldersWide.advanceWidth;
        const size = step >= 6 ? 0 : gap + sizeWide.advanceWidth + gap + (step >= 2 ? 100 : 180) + (step >= 1 ? 0 : 2 * gap + 110 + pxWide.advanceWidth);
        // The keyed size controls, when they are on the keys (see sizeBoxKeyed).
        const keyed = (step >= 1 && bar.sizeBoxKeyed ? 2 * gap + 110 + pxWide.advanceWidth : 0) + (step >= 6 && bar.sliderKeyed ? gap + sizeWide.advanceWidth + gap + 100 : 0);
        const sort = step >= 7 ? 120 : 160;
        // The busy ring's room is always kept, so a load does not move the bar.
        const filters = bar.iconOnly + (step >= 8 ? (bar.filterActive > 0 ? 6 + filtersShort.advanceWidth : 0) : 6 + filtersWide.advanceWidth);
        // The count is measured at the width of the folder's total, so the bar does not move as the count changes.
        const count = step >= 9 ? 0 : countWide.advanceWidth + gap;
        const clear = bar.filterActive === 0 ? 0 : gap + (step >= 3 ? 30 : clearWide.advanceWidth + 8);
        return 2 * Theme.panelPadding + clear + bar.pathRoom(step) + gap + count + hiddenWidth + 20 + gap + subfolders + gap + sort + gap + Theme.controlHeight + gap + iconic + gap + size + keyed + gap + filters + gap;
    }
    readonly property int step: {
        for (let i = 0; i < 9; i++) {
            if (bar.need(i) <= bar.width)
                return i;
        }
        return 9;
    }

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: Theme.panelPadding - bar.leftPadding
        anchors.rightMargin: Theme.panelPadding - bar.rightPadding
        spacing: bar.step >= 2 ? 8 : 12
        Label {
            id: pathLabel
            objectName: "path"
            ToolTip.visible: pathHover.hovered && (truncated || bar.step >= 9)
            ToolTip.text: text + (bar.step >= 9 ? " · " + countLabel.text : "")
            HoverHandler {
                id: pathHover
            }
            textFormat: Text.PlainText
            // The empty folder's name comes from Rust (folderKind), so it matches the tree's row.
            text: bar.folder.length ? bar.folder : bar.folderKind === 1 ? words.text("ui-drive-roots") : words.text("ui-all-folders")
            font.bold: true
            font.pixelSize: Theme.titleText
            elide: Text.ElideLeft
            Layout.fillWidth: true
            Layout.minimumWidth: bar.pathRoom(bar.step)
            Layout.maximumWidth: implicitWidth + 1
        }
        Label {
            id: countLabel
            visible: bar.step < 9
            textFormat: Text.PlainText
            color: Theme.captionText
            elide: Text.ElideRight
            text: bar.loading && bar.fileCount === 0 ? words.text("ui-loading") : bar.filterActive > 0 ? words.phrase("ui-files-of", 0, words.count(bar.fileCount), bar.filterCountsFailed ? words.text("ui-count-failed") : bar.filterCountsPending ? words.text("ui-count-pending") : words.count(bar.filterTotal)) : words.phrase("ui-files", bar.fileCount, words.count(bar.fileCount), "")
        }
        KeyButton {
            objectName: "clearFromBar"
            visible: bar.filterActive > 0
            link: true
            text: bar.step < 3 ? words.text("ui-clear-filters") : ""
            icon.source: bar.step < 3 ? "" : Theme.iconPath + "close.svg"
            Layout.preferredWidth: bar.step < 3 ? implicitWidth : 30
            ToolTip.visible: bar.step >= 3 && (hovered || visualFocus)
            ToolTip.text: words.text("ui-clear-filters")
            Accessible.name: words.text("ui-clear-filters")
            onClicked: bar.clearRequested()
        }
        KeyButton {
            id: hiddenButton
            objectName: "hiddenButton"
            visible: bar.hidden > 0
            link: bar.step < 3
            icon.source: bar.step >= 3 ? Theme.iconPath + "hidden.svg" : ""
            text: bar.step >= 3 ? words.count(bar.hidden) : bar.hiddenText
            Layout.maximumWidth: 240
            onClicked: bar.showRejectedRequested()
            ToolTip.visible: hovered || visualFocus
            ToolTip.text: (bar.step >= 3 ? bar.hiddenText + " · " : "") + words.text("ui-show-rejected-too")
            Accessible.role: Accessible.Link
            Accessible.name: bar.hiddenText
        }
        Item {
            Layout.preferredWidth: 20
            Layout.preferredHeight: 20
            BusyIndicator {
                anchors.fill: parent
                running: bar.loading
                visible: running
            }
        }
        Item {
            Layout.fillWidth: true
            Layout.preferredWidth: 0
        }
        KeyCheckBox {
            objectName: "subfolders"
            visible: bar.step < 5
            text: words.text("ui-subfolders")
            checked: bar.recursive
            onToggled: bar.recursiveToggled(checked)
            ToolTip.visible: hovered || visualFocus
            ToolTip.text: words.text("ui-include-subfolders")
        }
        KeyToolButton {
            objectName: "subfoldersIcon"
            visible: bar.step >= 5
            icon.source: Theme.iconPath + "subfolders.svg"
            highlighted: bar.recursive
            onClicked: bar.recursiveToggled(!bar.recursive)
            ToolTip.visible: hovered || visualFocus
            ToolTip.text: words.text("ui-include-subfolders")
            Accessible.name: ToolTip.text
            Accessible.checkable: true
            Accessible.checked: bar.recursive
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
            Layout.preferredWidth: bar.step >= 7 ? 120 : 160
        }
        KeyToolButton {
            icon.source: Theme.iconPath + (bar.descending ? "sort-descending.svg" : "sort-ascending.svg")
            onClicked: bar.descendingToggled()
            ToolTip.visible: hovered || visualFocus
            ToolTip.text: bar.descending ? words.text("ui-sort-descending") : words.text("ui-sort-ascending")
            Accessible.name: ToolTip.text
        }
        // Saved views (a rating app's bookmarks): a folder with its subfolders, filters and sort, by name.
        ViewsMenu {
            id: viewsMenu
            iconOnly: bar.step >= 4
            savedViews: bar.savedViews
            hasSavedViews: bar.hasSavedViews
            onViewChosen: name => bar.viewChosen(name)
            onViewDeleteRequested: name => bar.viewDeleteRequested(name)
            onSaveViewRequested: bar.saveViewRequested()
        }
        Label {
            visible: bar.step < 6 || bar.sliderKeyed
            text: words.text("ui-size")
            color: Theme.captionText
        }
        KeySlider {
            id: sizeSlider
            objectName: "sizeSlider"
            visible: bar.step < 6 || bar.sliderKeyed
            from: bar.minRowHeight
            to: bar.maxRowHeight
            value: bar.rowHeight
            // One pixel per arrow key (the default 0.1 changes the row height only after about six presses).
            stepSize: 1
            // Taken by Tab, not by a click: dragging it leaves the grid's focus (and Ctrl+plus/minus) where it was.
            focusPolicy: Qt.TabFocus
            onMoved: bar.sizeChosen(value)
            Accessible.name: words.text("ui-size")
            Layout.preferredWidth: bar.step >= 2 ? 100 : 180
        }
        // The row height in pixels, typed in directly; the slider and the keys set it too, and this box follows them.
        KeyNumberBox {
            id: sizeBox
            objectName: "sizeBox"
            visible: bar.step < 1 || bar.sizeBoxKeyed
            from: bar.minRowHeight
            to: bar.maxRowHeight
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
            visible: bar.step < 1 || bar.sizeBoxKeyed
            text: words.text("ui-px")
            color: Theme.captionText
        }
        KeyButton {
            objectName: "library"
            display: bar.step >= 4 ? AbstractButton.IconOnly : AbstractButton.TextBesideIcon
            icon.source: Theme.iconPath + "library.svg"
            text: words.text("ui-library")
            onClicked: bar.libraryRequested()
            ToolTip.visible: bar.step >= 4 && (hovered || visualFocus)
            ToolTip.text: text
        }
        KeyButton {
            id: filtersButton
            objectName: "filtersButton"
            icon.source: Theme.iconPath + "filters.svg"
            text: bar.step < 8 ? bar.filtersText : bar.filterActive > 0 ? words.count(bar.filterActive) : ""
            highlighted: bar.filterActive > 0
            down: pressed || bar.filtersOpen && bar.filterActive === 0
            onClicked: bar.filtersToggled()
            ToolTip.visible: hovered || visualFocus
            ToolTip.text: words.text("ui-filters-tooltip")
            Accessible.checkable: true
            Accessible.checked: bar.filtersOpen
            Accessible.name: bar.filtersText
        }
    }
}
