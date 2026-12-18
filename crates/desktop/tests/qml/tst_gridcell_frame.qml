// GridCell's selection frame (plan 5.8, F26): the selected cell's frame is the keys' colour while the grid holds the keys, and
// a paler one while it does not, so the frame shows where the keys are. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.view

TestCase {
    id: tc
    name: "GridCellFrame"
    // Items created under a non-visible TestCase are not visible (see tst_wheellistview).
    visible: true
    when: windowShown
    width: 200
    height: 100

    Component {
        id: cellC
        GridCell {
            item: 0
            itemVolumeId: 0
            volumeStates: []
            volumeNotes: []
            itemBadge: ""
            itemRating: 0
            itemVerdict: 0
            itemFix: false
            itemBordersMarked: false
            itemImageAspect: 1
            itemAspect: 1
            itemContentX: 0
            itemContentY: 0
            itemContentWidth: 0
            itemContentHeight: 0
            rowHeight: 100
            itemFileId: 0
            itemAnimated: false
            itemPlayerTurns: 0
            itemPlayerMirrored: false
            itemPlays: false
            itemThumbUrl: ""
            itemThumbhashUrl: "image://thumbhash/frame"
            showBorders: false
            keysOn: true
            current: 0
        }
    }

    function test_the_selected_frame_takes_the_keys_colour_while_the_grid_holds_them() {
        const cell = createTemporaryObject(cellC, tc);
        verify(cell !== null);
        const frame = findChild(cell, "selectionFrame");
        verify(frame.visible, "the selected cell has its frame");
        compare(frame.border.color, Theme.selectionOutline);
    }

    function test_the_selected_frame_is_paler_while_the_grid_does_not_hold_the_keys() {
        const cell = createTemporaryObject(cellC, tc, { keysOn: false });
        verify(cell !== null);
        const frame = findChild(cell, "selectionFrame");
        verify(frame.visible, "the selected cell has its frame");
        compare(frame.border.color, Theme.selectionOutlineIdle);
        cell.keysOn = true;
        compare(frame.border.color, Theme.selectionOutline, "the frame returns to the keys' colour when the grid takes them");
    }
}
