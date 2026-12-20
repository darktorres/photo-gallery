// The grid of the open list: the justified rows of the gallery model in a WheelListView, with its own scrollbar and the
// drag readout, and the message when the list is empty. The page owns the model and the start; this reports the clicks, the
// keys and the size steps (signals) and takes the calls it is asked for (settling, positionAt, takeFocus).
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import pg.gallery
import pg.gallery.view

Item {
    id: root
    Words {
        id: words
    }
    // The gallery model (made by the page, which also gives it the thumbnail height), the selection and the borders. The gap
    // between the cells is the model's constant (`GalleryModel.gap`).
    required property GalleryModel gallery
    readonly property real gap: root.gallery.gap
    // The drives' states as the gallery holds them (a QList<int>): a var here, so it binds to the rows' list<int> with no
    // static type to convert (the gallery's list type is cxx-qt's alias, not list<int>).
    readonly property var volumeStatesOfGallery: root.gallery.volumeStates
    required property int current
    required property bool showBorders
    // Whether the grid holds the keys (the page's keysOnGrid): the selected frame's colour (GridCell).
    required property bool keysOn
    // The empty-list message: no library folders, a filter that matches nothing, or an import under way.
    required property bool noFolders
    required property bool filtering
    required property bool importing
    // The rejected files the hide leaves out of the list (R): an empty list that hides some offers to show them.
    required property int hidden

    // True while the list is reloaded, laid out again or positioned (set by GalleryPage.qml): its rows are made without their
    // cells until it is where it is going (see GridRow). Scrolling does not set it.
    property bool settling: false
    // Whether animated images may play at all. The screenshots turn this off: a playing animation draws a frame every
    // tick, so the window would never settle (the settle check: no animation), and each cell shows its still instead.
    property bool animate: true
    // The width the rows are laid out for (the list's, inside its margins).
    readonly property real gridWidth: grid.width

    signal keyPressed(event: KeyEvent)
    signal cellClicked(int itemIndex)
    signal cellDoubleClicked(int itemIndex)
    // The wheel with Ctrl: the row height is multiplied by `factor`.
    signal sizeStepped(real factor)
    // The list's width changed: the rows are laid out again.
    signal gridResized(real width)
    // The button under the empty-list message asks for the rejected files too (the hide off).
    signal showRejectedRequested
    // The button under the message for an empty library ("Add folder…"): the page opens the folder picker.
    signal addFolderRequested
    // The view moved outside a settle (the user scrolled it, or it was moved): a resize holds no photo across that.
    signal viewMoved

    // The topmost visible row (-1: none). A probe in the gap between two rows finds no row, so the probe moves down past the gap.
    function topRow(): int {
        const row = grid.indexAt(10, grid.contentY + 1);
        return row >= 0 ? row : grid.indexAt(10, grid.contentY + 1 + grid.spacing);
    }

    // The first item of the topmost visible row, to keep the view anchored across relayouts.
    function topItem(): int {
        const row = root.topRow();
        const del = row >= 0 ? grid.itemAtIndex(row) as GridRow : null;
        return del ? del.firstItem : -1;
    }

    // Whether the row `row` is on screen now (-1 for none): its delegate is made and lies in the view. The page gives the row
    // (GalleryModel.rowOf): a model's call is made by the file that declares the model.
    function showsRow(row: int): bool {
        const del = row >= 0 ? grid.itemAtIndex(row) as Item : null;
        return del !== null && del.y + del.height > grid.contentY && del.y < grid.contentY + grid.height;
    }

    // Whether `row` is the topmost visible row, after the model's last change: the view takes a change in before its next frame,
    // so it is asked to take it in now.
    function isAtTop(row: int): bool {
        grid.forceLayout();
        return row >= 0 && root.topRow() === row;
    }

    // The scroll bar is being dragged: the view follows the drag, not the list's placement.
    readonly property bool dragging: gridBar.pressed

    // Whether the row above `row` still waits for its pictures: a row asks for its own only after that one has them (see
    // GridRow.aboveWaiting). A row above that is not made (out of the view's cache) waits for nothing. Asked when something
    // changes, and not bound: see passTurns.
    function waitsForAbove(row: int): bool {
        const above = row > 0 ? grid.itemAtIndex(row - 1) as GridRow : null;
        return above !== null && above.pendingLoad;
    }

    // Looks again at the rows `from` to `to`, whose turn to load may have changed. A row whose pictures are at hand has them as
    // soon as it has its turn, and passes it on from inside that assignment, so a pass under way only takes the new rows into
    // its range: done by each row's binding on the row above, the rows ran inside each other down the view, which Qt cuts short
    // (a binding loop), and a tall view of small rows ran out of stack. The view does not find a row it is still making, so a
    // row looks at its own turn itself then (the delegate's handlers).
    property int turnFrom: -1
    property int turnTo: -1
    property bool turning: false
    function passTurns(from: int, to: int) {
        const first = Math.max(0, from);
        if (to < first)
            return;
        root.turnFrom = root.turnFrom < 0 ? first : Math.min(root.turnFrom, first);
        root.turnTo = Math.max(root.turnTo, to);
        if (root.turning)
            return;
        root.turning = true;
        while (root.turnFrom >= 0) {
            const row = root.turnFrom;
            const last = row >= root.turnTo;
            root.turnFrom = last ? -1 : row + 1;
            if (last)
                root.turnTo = -1;
            const item = grid.itemAtIndex(row) as GridRow;
            if (item !== null)
                item.aboveWaiting = !item.placed || root.waitsForAbove(row);
        }
        root.turning = false;
    }

    // Every made row's turn: the rows around the view's top, up and down to where none is made.
    function passAllTurns() {
        const top = root.topRow();
        if (top < 0)
            return;
        let from = top;
        while (from > 0 && grid.itemAtIndex(from - 1) !== null)
            from--;
        let to = top;
        while (grid.itemAtIndex(to + 1) !== null)
            to++;
        root.passTurns(from, to);
    }

    function positionAt(row: int, mode: int) {
        grid.positionViewAtIndex(row, mode);
    }

    function positionAtBeginning() {
        grid.positionViewAtBeginning();
    }

    // The item that takes the keys (the list): the page's layer home (LayerStack) and the focus guard give them here.
    readonly property Item keyHome: grid

    function takeFocus() {
        grid.forceActiveFocus();
    }

    WheelListView {
        id: grid
        objectName: "gridView"
        // The photos are a Tab stop: Tab reaches them from the filter bar and the top bar (plan 2.3).
        activeFocusOnTab: true
        anchors.fill: parent
        anchors.margins: root.gap
        // The scrollbar's lane: on the right of the grid, not over the rows (its 16 px, and a gap).
        anchors.rightMargin: root.gap + 16
        clip: true
        focus: true
        model: root.gallery
        spacing: root.gap
        cacheBuffer: 1500
        reuseItems: true
        boundsBehavior: Flickable.StopAtBounds
        onWidthChanged: root.gridResized(width)
        // Rows dropped by a change of the model: the rows under them wait for nothing now.
        onCountChanged: root.passAllTurns()
        Keys.onPressed: e => root.keyPressed(e)

        // Ctrl+wheel: a notch (120 units of angleDelta) is one step of 1.1, a finer wheel a part of one. A wheel with no
        // vertical turn (a sideways scroll) changes nothing.
        WheelHandler {
            acceptedModifiers: Qt.ControlModifier
            onWheel: ev => {
                if (ev.angleDelta.y !== 0)
                    root.sizeStepped(Math.pow(1.1, ev.angleDelta.y / 120));
            }
        }

        // Where the rows' cells are drawn (see GridRow.cellRow): a child of the view itself, beside its content item, so it does
        // not scroll. An Item declared in a ListView goes into the content item, hence the parent set here. Inside the view, so
        // the view clips the cells, and takes the drags and wheels that start on them.
        Item {
            id: rowLayer
            parent: grid
            anchors.fill: parent
        }

        delegate: GridRow {
            cellLayer: rowLayer
            gap: root.gap
            showBorders: root.showBorders
            keysOn: root.keysOn
            current: root.current
            settling: root.settling
            // Animations play only with the viewer closed, the list settled and at rest (a scroll stops them).
            viewTop: grid.contentY
            viewHeight: grid.height
            mayPlay: root.animate && root.gallery.viewing < 0 && !root.settling && !grid.moving
            // The row's turn to load (see passTurns). It waits until it has looked at the row above: when it is made, when the view
            // places it (the row above may have got its pictures while this one was made), and when it is used again.
            aboveWaiting: true
            onPendingLoadChanged: root.passTurns(index + 1, index + 1)
            onIndexChanged: root.passTurns(index, index + 1)
            onPlacedChanged: aboveWaiting = !placed || pooled || root.waitsForAbove(index)
            onPooledChanged: {
                aboveWaiting = pooled || !placed || root.waitsForAbove(index);
                root.passTurns(index + 1, index + 1);
            }
            Component.onCompleted: {
                aboveWaiting = !placed || pooled || root.waitsForAbove(index);
                root.passTurns(index + 1, index + 1);
            }
            // The drives' legend: each cell reads its own by its file's volume id.
            volumeStates: root.volumeStatesOfGallery
            volumeNotes: root.gallery.volumeNotes
            onCellClicked: itemIndex => {
                root.cellClicked(itemIndex);
                grid.forceActiveFocus();
            }
            onCellDoubleClicked: itemIndex => root.cellDoubleClicked(itemIndex)
            onVolumeHovered: (shown, note, sceneX, sceneY) => root.showVolumeNote(shown, note, sceneX, sceneY)
            onVolumeLeft: shown => root.hideVolumeNote(shown)
        }
        // The list's moves take the tooltip away: the cell it was for may have moved from under the pointer.
        onContentYChanged: {
            root.clearVolumeNote();
            if (!root.settling)
                root.viewMoved();
        }

        // The grid's scrollbar: the view's own bar (Qt keeps the two in step, both ways, by the view's exact extents), placed
        // in its own lane to the right of the grid rather than over the rows' right edge. Its parent is the grid's root, out
        // of the view's clip; an attached bar given another parent is no longer placed by Qt, so the anchors place it, and
        // they read `parent` (anchored to the root by its id, the bar was left out of its lane). Qt's style makes the handle a
        // 6 px nub, as long as it is wide at least: on a big library it is all but impossible to grab, so this one is 12 px
        // wide and at least 48 px long, and brightens as it is hovered and dragged.
        ScrollBar.vertical: ScrollBar {
            id: gridBar
            objectName: "gridBar"
            parent: root
            policy: ScrollBar.AlwaysOn
            anchors.top: parent.top
            anchors.bottom: parent.bottom
            anchors.right: parent.right
            anchors.topMargin: root.gap
            anchors.bottomMargin: root.gap
            anchors.rightMargin: root.gap
            minimumSize: height > 0 ? Math.min(1, 48 / height) : 0
            contentItem: Rectangle {
                implicitWidth: 12
                radius: width / 2
                color: gridBar.pressed ? Theme.scrollbarPressed : gridBar.hovered ? Theme.scrollbarHover : Theme.scrollbarIdle
            }
        }
    }

    // The note of the drive a cell's mark is on, shown beside the mark. One tooltip for the whole grid: a popup for each cell would
    // cost several KB, and a mount change can flip about 300 cached cells at once. Plain text, because the note holds the drive's
    // label (a `<b>` in it shows as typed). `volumeNoteShown` is the cell it is for (-1: none).
    property int volumeNoteShown: -1
    function showVolumeNote(shown: int, note: string, sceneX: real, sceneY: real) {
        // Every read comes before the first write: the tooltip's size and the point it is placed by.
        const at = root.mapFromItem(null, sceneX, sceneY);
        const atX = at.x;
        const atY = at.y;
        const rootWidth = root.width;
        const tipWidth = volumeTip.width;
        const tipHeight = volumeTip.height;
        volumeTipText.text = note;
        volumeTip.x = Math.max(0, Math.min(rootWidth - tipWidth, atX + 22 - tipWidth));
        volumeTip.y = Math.max(0, atY - tipHeight - 4);
        root.volumeNoteShown = shown;
    }
    // The cell `shown` let go of its mark: its tooltip goes (another cell's, which has been shown since, stays).
    function hideVolumeNote(shown: int) {
        if (shown === root.volumeNoteShown)
            root.volumeNoteShown = -1;
    }
    function clearVolumeNote() {
        root.volumeNoteShown = -1;
    }

    // A sorted list is on its way and the grid is empty: how much of it is read, in hundredths, else -1. Nothing of it can be
    // shown before all is read, so the message says what the wait is for.
    readonly property int sortProgress: root.gallery.count === 0 && root.gallery.listReplacing && root.gallery.listSorting ? root.gallery.listProgress : -1

    // The empty-list message, or the error when the list could not be read: a failed read keeps the rows it had (the
    // notice says why), and an empty list that failed is not an empty folder.
    // The message wraps inside the grid (it is as wide as the text, up to the grid's width less a margin each side).
    Label {
        id: emptyLabel
        objectName: "emptyLabel"
        textFormat: Text.PlainText
        anchors.centerIn: parent
        width: Math.min(implicitWidth, root.width - 32)
        wrapMode: Text.WordWrap
        visible: root.gallery.count === 0 && (!root.gallery.loading || root.sortProgress >= 0)
        text: root.sortProgress >= 0 ? words.phrase("ui-reading-to-sort", 0, words.count(root.sortProgress), "") : root.gallery.listingFailed ? words.text("ui-listing-failed") : root.noFolders ? words.text("ui-no-folders") : root.filtering ? words.text("ui-nothing-matches") : root.importing ? words.text("ui-nothing-importing") : words.text("ui-no-images")
        horizontalAlignment: Text.AlignHCenter
        color: root.gallery.listingFailed && root.sortProgress < 0 ? Theme.dangerText : Theme.hintText
    }

    // An empty library offers the folder picker: the library may be only an icon in a narrow window, so the words are here too.
    KeyButton {
        id: emptyAddFolder
        objectName: "emptyAddFolder"
        visible: root.gallery.count === 0 && !root.gallery.loading && root.noFolders
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: emptyLabel.bottom
        anchors.topMargin: 12
        text: words.text("ui-add-folder")
        onClicked: root.addFolderRequested()
    }

    // An empty list that the hide leaves rejects out says so, and offers to show them (as the top bar's button does).
    KeyButton {
        flat: true
        visible: root.gallery.count === 0 && !root.gallery.loading && root.hidden > 0
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: emptyAddFolder.visible ? emptyAddFolder.bottom : emptyLabel.bottom
        anchors.topMargin: 8
        text: words.phrase("ui-rejected-hidden", root.hidden, words.count(root.hidden), "")
        onClicked: root.showRejectedRequested()
        ToolTip.visible: hovered
        ToolTip.text: words.text("ui-show-rejected-too")
        Accessible.role: Accessible.Link
    }

    // While the scrollbar is dragged: about where in the library the grid is, in files. The bar spans the files loaded, so while
    // the list still loads it says so.
    Rectangle {
        visible: gridBar.pressed && root.gallery.count > 0
        width: readout.implicitWidth + 16
        height: readout.implicitHeight + 8
        x: parent.width - width - 24
        // Centred on the handle as it is drawn (visualPosition, visualSize: the bar's minimum length included); the number
        // below is the logical position's.
        y: Math.max(0, Math.min(parent.height - height, gridBar.y + (gridBar.visualPosition + gridBar.visualSize / 2) * gridBar.height - height / 2))
        radius: 4
        color: Theme.popupFill
        border.color: Theme.popupBorder
        Label {
            id: readout
            textFormat: Text.PlainText
            anchors.centerIn: parent
            color: Theme.paletteText
            font.pixelSize: 12
            text: {
                const f = gridBar.size < 1 ? Math.min(1, gridBar.position / (1 - gridBar.size)) : 0;
                const at = words.count(Math.round(f * (root.gallery.count - 1)) + 1);
                const count = words.count(root.gallery.count);
                return root.gallery.listGrowing ? words.phrase("ui-grid-position-growing", 0, at, count) : words.phrase("ui-grid-position", 0, at, count);
            }
        }
    }

    // The drive's note for the hovered cell's mark (see showVolumeNote): plain text, wrapped at 260 px.
    Rectangle {
        id: volumeTip
        objectName: "volumeTip"
        visible: root.volumeNoteShown >= 0
        z: 20
        width: volumeTipText.width + 12
        height: volumeTipText.height + 8
        radius: 4
        color: Theme.popupFill
        border.color: Theme.popupBorder
        Text {
            id: volumeTipText
            objectName: "volumeTipText"
            x: 6
            y: 4
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            width: Math.min(implicitWidth, 260)
            color: Theme.paletteText
            font.pixelSize: 12
        }
    }
}
