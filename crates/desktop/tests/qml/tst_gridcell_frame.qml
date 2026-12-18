// GridCell's selection frame (plan 5.8, F26): the selected cell's frame is the keys' colour while the grid holds the keys, and
// a paler one while it does not, so the frame shows where the keys are. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.view

TestCase {
    id: tc
    // The wording facade the cells read their names with (the test stub).
    Words {
        id: wordsFacade
    }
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
            words: wordsFacade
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

    // A cell's name for a screen reader (plan 5.9): its rating, verdict and fix mark in words, and whether it is selected.
    // The file's name is not read yet (it is not in the row's values).
    function test_a_cell_is_named_by_its_rating_verdict_and_fix_mark_and_says_if_selected() {
        const cell = createTemporaryObject(cellC, tc, {
            itemRating: 3,
            itemVerdict: 3,
            itemFix: true
        });
        verify(cell !== null);
        const expected = [
            wordsFacade.phrase("ui-stars", 3, wordsFacade.count(3), ""),
            wordsFacade.text("ui-verdict-pick"),
            wordsFacade.text("ui-fix")
        ].join(", ");
        compare(cell.Accessible.name, expected);
        compare(cell.Accessible.selected, true, "the current cell is selected");
        cell.current = -1;
        compare(cell.Accessible.selected, false, "a cell that is not current is not selected");
        compare(cell.Accessible.name, expected, "its name stays the same");
    }

    function test_an_unjudged_unrated_cell_has_no_name_beyond_its_state() {
        const cell = createTemporaryObject(cellC, tc, {
            itemRating: 0,
            itemVerdict: 0,
            itemFix: false
        });
        verify(cell !== null);
        compare(cell.Accessible.name, "", "no rating, verdict or fix mark: no words");
    }
}
