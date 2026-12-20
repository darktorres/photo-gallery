// A row of the grid: the delegate logic of the list's rows, kept in QML because it is about ListView's delegate pooling.
// The row's values come from the model, one role per field: its items (first, count), the file each item is (ids), and
// the values its cells show, one list per field with an entry per item of the row. The cells are GridCell. A component
// with a name, so GalleryGrid.topItem() can read its firstItem typed (and final, so the QML compiler can trust it
// through the cast).
pragma ComponentBehavior: Bound

import QtQuick

Item {
    id: rowItem
    // The row's items: the first one, and their number.
    required property int first
    required property int count
    // The file each item is. A cell keeps its place only while it shows the same file in it (see take).
    required property list<real> ids
    // The values the cells show, one list per field (the model's roles), each with an entry per item of the row.
    required property list<string> thumbUrls
    required property list<string> thumbhashUrls
    required property list<string> badges
    required property list<int> ratings
    // The verdict of each item (0 for none), and whether each is marked as needing work (the fix mark).
    required property list<int> verdicts
    required property list<bool> fixes
    // The name each item's cell says for a screen reader: its rating, verdict and fix mark in words (the model's).
    required property list<string> spokenNames
    required property list<bool> bordersMarked
    // Each item's animation: whether it is one, and the turns and mirror it is shown with (the viewer's rule).
    required property list<bool> animated
    required property list<int> playerTurns
    required property list<bool> playerMirrored
    // The drive each item's file is on (its volume id, 0 for none), and the legend of the drives from the grid: each drive's
    // state and its note (see GridCell).
    required property list<int> volumeIds
    required property list<int> volumeStates
    required property list<string> volumeNotes
    // The list's scroll (its top and height), and whether the grid lets animations play now (see GalleryGrid).
    required property real viewTop
    required property real viewHeight
    required property bool mayPlay
    required property list<real> imageAspects
    required property list<real> aspects
    required property list<real> contentX
    required property list<real> contentY
    required property list<real> contentWidth
    required property list<real> contentHeight
    // The row's height (the model's rowHeight role), made from the thumbnail height.
    required property real rowHeight
    // From the grid: the gap, the borders and selection, and whether the list is settling (see GalleryGrid).
    required property real gap
    // The item the cells are drawn in: over the view, and not scrolled with its rows (see cellRow).
    required property Item cellLayer
    required property bool showBorders
    required property bool keysOn
    required property int current
    required property bool settling
    // The row's place in the view (the delegate's index). The image loader serves queued requests newest first, so the
    // pictures are asked for one row at a time, from the top: a row asks once the row above has its pictures (aboveWaiting,
    // from GalleryGrid), and then goes on asking (loadStarted).
    final required property int index
    final property bool aboveWaiting: false

    final readonly property int firstItem: rowItem.shownFirst
    width: ListView.view.width
    height: rowHeight
    // The view made this row ahead of its scroll but has not placed it yet (see GalleryGrid's loading turn).
    final readonly property bool placed: rowItem.y > -1e14
    // Far above any view until the view places the row. A row made ahead of the scroll is built over several frames before it
    // is placed, and the view hides it meanwhile, but not its cells, which are in cellLayer: at 0 they would show over the first row.
    y: -1e15

    signal cellClicked(int itemIndex)
    signal cellDoubleClicked(int itemIndex)
    // A cell's drive mark, for the grid's tooltip (see GridCell).
    signal volumeHovered(int shown, string note, real sceneX, real sceneY)
    signal volumeLeft(int shown)

    // What the cells show: the row as it was taken, while it is live (not in the view's pool, and the list not settling).
    // A view on its way makes no cells for a row it is passing, so a settling row keeps the items it has. The model's
    // values reach the row one role at a time, each changing a property that takes the row again (`onXChanged` below),
    // and the last take, on the last of them, reads them all as they now are: no cell shows a mix of two rows.
    property int shownFirst: 0
    property int shownCount: 0
    property list<real> shownIds: []
    property list<string> shownThumbUrls: []
    property list<string> shownThumbhashUrls: []
    property list<string> shownBadges: []
    property list<int> shownRatings: []
    property list<int> shownVerdicts: []
    property list<bool> shownFixes: []
    property list<string> shownSpokenNames: []
    property list<bool> shownBordersMarked: []
    property list<bool> shownAnimated: []
    property list<int> shownPlayerTurns: []
    property list<bool> shownPlayerMirrored: []
    property list<int> shownVolumeIds: []
    // The row's cells play their animations: on screen (a row's margin either side), live and with their pictures asked
    // for (not pooled), and the grid letting them play. A cell plays while its row does.
    readonly property bool onScreen: rowItem.y + rowItem.height >= rowItem.viewTop - rowItem.height && rowItem.y <= rowItem.viewTop + rowItem.viewHeight + rowItem.height
    readonly property bool plays: rowItem.mayPlay && rowItem.onScreen && rowItem.loadStarted && !rowItem.pooled
    property list<real> shownImageAspects: []
    property list<real> shownAspects: []
    property list<real> shownContentX: []
    property list<real> shownContentY: []
    property list<real> shownContentWidth: []
    property list<real> shownContentHeight: []
    property bool pooled: false
    // Counts the row's uses: one more each time it goes into the view's pool (see GridCell.rowUse).
    property int use: 0
    readonly property bool live: !rowItem.pooled && !rowItem.settling
    // The number of cells: the shown count (see take for when the cells are made anew).
    property int cellCount: 0
    // Whether the row's pictures are asked for: from the first time the row is not waiting behind the one above, until it
    // is pooled (a row made again starts its turn over). Once asked, it keeps asking, so a row made above it later does not
    // take its pictures away.
    property bool loadStarted: false
    readonly property bool loadTurn: !rowItem.pooled && !rowItem.aboveWaiting
    // The cells whose thumbnails are still to come (GridCell.thumbPending), and whether the row waits for any. A pooled row
    // waits for none.
    property int pendingCells: 0
    final readonly property bool pendingLoad: !rowItem.pooled && rowItem.cellCount > 0 && rowItem.pendingCells > 0

    function recountPending() {
        let waiting = 0;
        for (let i = 0; i < cells.count; ++i) {
            const cell = cells.itemAt(i) as GridCell;
            if (cell && cell.thumbPending)
                waiting++;
        }
        rowItem.pendingCells = waiting;
    }

    // Whether two rows' cells show the same files, in the same places.
    function sameFiles(a: list<real>, b: list<real>): bool {
        if (a.length !== b.length)
            return false;
        for (let i = 0; i < a.length; ++i) {
            if (a[i] !== b[i])
                return false;
        }
        return true;
    }

    // The same, for the drives' ids (a list of integers).
    function sameInts(a: list<int>, b: list<int>): bool {
        if (a.length !== b.length)
            return false;
        for (let i = 0; i < a.length; ++i) {
            if (a[i] !== b[i])
                return false;
        }
        return true;
    }

    // Whether the cells show what the list has in their places now. They can be behind it: a row taken out of the list stays on
    // screen until the view's next layout (its index is -1 by then), and a settling row keeps the items it had. A click goes by
    // the item's place in the list, so on such a row it would reach another file, and is dropped.
    function showsTheList(): bool {
        return rowItem.index >= 0 && rowItem.shownFirst === rowItem.first && rowItem.sameFiles(rowItem.shownIds, rowItem.ids);
    }

    function take() {
        if (!rowItem.live)
            return;
        // A cell keeps its place only while it shows the same file in it: a kept cell would show another file's image
        // until the new one loads. A row whose files change makes new cells; a row given again with the same files keeps
        // them, also at another place in the list (a file was added above it), and each cell reads its item's values again.
        if (!rowItem.sameFiles(rowItem.shownIds, rowItem.ids))
            rowItem.cellCount = 0;
        rowItem.shownFirst = rowItem.first;
        rowItem.shownCount = rowItem.count;
        rowItem.shownIds = rowItem.ids;
        rowItem.shownThumbUrls = rowItem.thumbUrls;
        rowItem.shownThumbhashUrls = rowItem.thumbhashUrls;
        rowItem.shownBadges = rowItem.badges;
        rowItem.shownRatings = rowItem.ratings;
        rowItem.shownVerdicts = rowItem.verdicts;
        rowItem.shownFixes = rowItem.fixes;
        rowItem.shownSpokenNames = rowItem.spokenNames;
        rowItem.shownBordersMarked = rowItem.bordersMarked;
        rowItem.shownAnimated = rowItem.animated;
        rowItem.shownPlayerTurns = rowItem.playerTurns;
        rowItem.shownPlayerMirrored = rowItem.playerMirrored;
        // Not a take of its own when only the drives change (see onVolumeIdsChanged): assigned here only when they differ.
        if (!rowItem.sameInts(rowItem.shownVolumeIds, rowItem.volumeIds))
            rowItem.shownVolumeIds = rowItem.volumeIds;
        rowItem.shownImageAspects = rowItem.imageAspects;
        rowItem.shownAspects = rowItem.aspects;
        rowItem.shownContentX = rowItem.contentX;
        rowItem.shownContentY = rowItem.contentY;
        rowItem.shownContentWidth = rowItem.contentWidth;
        rowItem.shownContentHeight = rowItem.contentHeight;
        rowItem.cellCount = rowItem.count;
    }

    Component.onCompleted: {
        take();
        if (rowItem.loadTurn)
            rowItem.loadStarted = true;
    }
    onLoadTurnChanged: if (rowItem.loadTurn)
        rowItem.loadStarted = true
    onLiveChanged: take()
    onFirstChanged: take()
    onCountChanged: take()
    onIdsChanged: take()
    onThumbUrlsChanged: take()
    onThumbhashUrlsChanged: take()
    onBadgesChanged: take()
    onRatingsChanged: take()
    onVerdictsChanged: take()
    onFixesChanged: take()
    onBordersMarkedChanged: take()
    onAnimatedChanged: take()
    onPlayerTurnsChanged: take()
    onPlayerMirroredChanged: take()
    // The drives change with no other value, usually (a rating does not): a light update of the one list, and not a take (which
    // assigns every list of the row), so a rating does not make the cells read their drives again.
    onVolumeIdsChanged: if (rowItem.live && !rowItem.sameInts(rowItem.shownVolumeIds, rowItem.volumeIds))
        rowItem.shownVolumeIds = rowItem.volumeIds
    onImageAspectsChanged: take()
    onAspectsChanged: take()
    onContentXChanged: take()
    onContentYChanged: take()
    onContentWidthChanged: take()
    onContentHeightChanged: take()
    ListView.onPooled: {
        rowItem.use++;
        rowItem.pooled = true;
        rowItem.loadStarted = false;
    }
    ListView.onReused: rowItem.pooled = false
    // A pooled row is out of the view: the view keeps its delegate but does not hide it, so it is hidden here (and is
    // not a row on screen, with its values held back, until it is reused).
    visible: !rowItem.pooled

    // The row's cells. They are in cellLayer, placed by the row's distance from the view's top, and not in the row: the scene
    // graph adds up positions in 32-bit floats, and in a long list the row's place and the scroll are too big for them (past
    // 2^24 px they lose whole pixels; at 1e9 px, rows overlap or leave gaps of 64 px). The difference is taken here, in 64 bits,
    // and is small.
    //
    // The view hides and drops its rows, so each way it does is followed here. These are not interchangeable:
    // - A row it drops has no parent any more: the cells go back to the row, and Qt ends their mouse press as it does for any
    //   item that leaves the window. Hidden with `visible` in the layer instead, the press's end reaches the view while it is
    //   still dropping its rows, and it makes row after row down the list (in a long one, a hang); not hidden, a release
    //   then clicks an item of the new list.
    // - A pooled row, and a row out of the view (the view's cache), hide them with `opacity`, which keeps a press. `visible` would
    //   end it, and that can move the view (to a whole pixel), which uses pooled rows again: this one, while it is being hidden.
    //   The press does not count once the row has been pooled (GridCell.rowUse).
    //
    // Hidden cells are kept at 1e5 px above the view at most: a screen reader is still told of them (Qt goes by a cell's own
    // opacity, not its row's), with their place as an integer, and a bigger number comes out as a place on the screen.
    final readonly property Item cellRow: cellRowItem
    Row {
        id: cellRowItem
        parent: rowItem.parent !== null ? rowItem.cellLayer : rowItem
        y: rowItem.pooled ? -1e5 : Math.max(-1e5, rowItem.y - rowItem.viewTop)
        opacity: cellRowItem.y + rowItem.height > 0 && cellRowItem.y < rowItem.viewHeight ? 1 : 0
        spacing: rowItem.gap
        Repeater {
            id: cells
            model: rowItem.cellCount
            onItemAdded: rowItem.recountPending()
            onItemRemoved: rowItem.recountPending()
            delegate: GridCell {
                required property int index
                item: rowItem.shownFirst + index
                loadNow: rowItem.loadStarted
                onThumbPendingChanged: rowItem.recountPending()
                // A cell the Repeater has taken away may outlive its removal for a moment, and then reads the new,
                // shorter lists past its index: it reads the empty value then, which nothing shows.
                itemBadge: rowItem.shownBadges[index] ?? ""
                itemRating: rowItem.shownRatings[index] ?? 0
                itemVerdict: rowItem.shownVerdicts[index] ?? 0
                itemFix: rowItem.shownFixes[index] ?? false
                itemSpokenName: rowItem.shownSpokenNames[index] ?? ""
                itemBordersMarked: rowItem.shownBordersMarked[index] ?? false
                itemImageAspect: rowItem.shownImageAspects[index] ?? 1
                itemAspect: rowItem.shownAspects[index] ?? 1
                itemContentX: rowItem.shownContentX[index] ?? 0
                itemContentY: rowItem.shownContentY[index] ?? 0
                itemContentWidth: rowItem.shownContentWidth[index] ?? 0
                itemContentHeight: rowItem.shownContentHeight[index] ?? 0
                rowHeight: rowItem.rowHeight
                itemThumbUrl: rowItem.shownThumbUrls[index] ?? ""
                itemThumbhashUrl: rowItem.shownThumbhashUrls[index] ?? ""
                itemFileId: rowItem.shownIds[index] ?? 0
                itemAnimated: rowItem.shownAnimated[index] ?? false
                itemPlayerTurns: rowItem.shownPlayerTurns[index] ?? 0
                itemPlayerMirrored: rowItem.shownPlayerMirrored[index] ?? false
                itemPlays: rowItem.plays
                itemVolumeId: rowItem.shownVolumeIds[index] ?? 0
                volumeStates: rowItem.volumeStates
                volumeNotes: rowItem.volumeNotes
                showBorders: rowItem.showBorders
                keysOn: rowItem.keysOn
                current: rowItem.current
                rowUse: rowItem.use
                onCellClicked: itemIndex => {
                    if (rowItem.showsTheList())
                        rowItem.cellClicked(itemIndex);
                }
                onCellDoubleClicked: itemIndex => {
                    if (rowItem.showsTheList())
                        rowItem.cellDoubleClicked(itemIndex);
                }
                onVolumeHovered: (shown, note, sceneX, sceneY) => rowItem.volumeHovered(shown, note, sceneX, sceneY)
                onVolumeLeft: shown => rowItem.volumeLeft(shown)
            }
        }
    }
}
