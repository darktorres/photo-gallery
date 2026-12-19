// The similar search's panel (YandexPanel.qml): each group is one Tab stop and holds the keys on one result; the first results
// take the keys when they arrive; the arrows step through the layout and into the other group; Space picks, Shift+Space picks a
// range and Enter shows the result; a click makes its result current; Mark unavailable gives the keys to the result that takes
// its place (or the group's last, or the panel); the preview's close gives them back to the result it showed. The search is
// the stub (tests/qml/stubs/pg/gallery/search/YandexSearch.qml), which lays its results out as the desktop does and records
// the picks and marks. Run by `just qmltest`.
import QtQuick
import QtTest
import QtQuick.Controls.Basic
import pg.gallery
import pg.gallery.search

TestCase {
    id: tc
    // The window's focus for WindowFocus (the panel asks whether the keys are its own).
    WindowFocusBinding {}
    name: "YandexPanel"
    // Items created under a non-visible TestCase are not visible, so no key reaches them (see tst_wheellistview).
    visible: true
    when: windowShown
    width: 1000
    height: 800

    Component {
        id: panelC
        YandexPanel {
            width: tc.width
            height: tc.height
            dpr: 1
        }
    }

    // The panel as the app opens it (the command line's photo): it is shown, and the keys go to it.
    function panel() {
        const p = createTemporaryObject(panelC, tc);
        verify(p !== null);
        p.showCommandLine();
        tryVerify(() => p.shown, 2000, "the panel opened");
        return p;
    }

    // Results for a panel: `others` of the other sizes, then `similars` similar images.
    function addResults(p, others, similars) {
        const search = findChild(p, "search");
        for (let i = 0; i < others; i++)
            search.addResult(true);
        for (let i = 0; i < similars; i++)
            search.addResult(false);
        return search;
    }

    function group(p, name) {
        return findChild(p, name);
    }

    function test_the_first_result_takes_the_keys_when_results_arrive() {
        const p = panel();
        // No result yet: the panel has the keys and nothing is current.
        compare(p.current, -1);
        addResults(p, 3, 2);
        tryCompare(p, "current", 0);
        tryVerify(() => group(p, "otherGroup").activeFocus, 2000, "the other sizes hold the keys");
    }

    function test_the_groups_are_tab_stops_and_the_arrows_step_through_the_layout_into_the_other_group() {
        const p = panel();
        verify(group(p, "otherGroup").activeFocusOnTab, "the other sizes are a Tab stop");
        verify(group(p, "similarGroup").activeFocusOnTab, "the similar images are a Tab stop");
        addResults(p, 3, 2);
        tryCompare(p, "current", 0);
        // The other sizes are two to a row: 0 1 / 2. Down from 0 is 2, right goes along the order into the similar images, and
        // left comes back.
        keyClick(Qt.Key_Down);
        compare(p.current, 2, "down from the first row's first column is the second row's");
        keyClick(Qt.Key_Right);
        compare(p.current, 3, "right goes on into the similar images");
        tryVerify(() => group(p, "similarGroup").activeFocus, 2000, "the similar images hold the keys now");
        keyClick(Qt.Key_Left);
        compare(p.current, 2);
        tryVerify(() => group(p, "otherGroup").activeFocus, 2000);
        // Up from the other sizes' second row is the first row, and right from there is the first row's second column.
        keyClick(Qt.Key_Up);
        compare(p.current, 0);
        keyClick(Qt.Key_Right);
        compare(p.current, 1);
        // Down from the first row's second column leaves the other sizes into the similar images' second column.
        keyClick(Qt.Key_Down);
        compare(p.current, 4, "down out of the other sizes goes into the similar images, in the column");
        tryVerify(() => group(p, "similarGroup").activeFocus, 2000);
        // Up from the similar images' first row goes back to the other sizes' last row in the same column.
        keyClick(Qt.Key_Left);
        compare(p.current, 3);
        keyClick(Qt.Key_Up);
        compare(p.current, 2, "up out of the similar images goes to the other sizes' last row");
    }

    function test_space_picks_shift_space_picks_the_range_and_enter_shows_the_result() {
        const p = panel();
        const search = addResults(p, 3, 2);
        tryCompare(p, "current", 0);
        keyClick(Qt.Key_Right);
        keyClick(Qt.Key_Space);
        compare(search.calls, ["pick 1"]);
        keyClick(Qt.Key_Space, Qt.ShiftModifier);
        compare(search.calls, ["pick 1", "pickTo 1"]);
        keyClick(Qt.Key_Return);
        verify(p.previewOpen, "Enter shows the result at full size");
        compare(findChild(p, "preview").item, 1);
    }

    function test_a_click_makes_its_result_current_and_gives_it_the_keys() {
        const p = panel();
        const search = addResults(p, 3, 2);
        tryCompare(p, "current", 0);
        const repeater = findChild(p, "otherRepeater");
        tryVerify(() => repeater.itemAt(2) !== null);
        const tile = repeater.itemAt(2);
        mouseClick(tile, tile.width / 2, tile.height / 2);
        compare(p.current, 2, "the click made it current");
        compare(search.calls, ["pick 2"], "and the click picked it");
        tryVerify(() => group(p, "otherGroup").activeFocus, 2000);
    }

    function test_mark_unavailable_gives_the_keys_to_the_result_that_takes_the_place() {
        const p = panel();
        const search = addResults(p, 3, 2);
        tryCompare(p, "current", 0);
        // The menu of the keyed result's tile marks it: the next other size takes its place.
        const repeater = findChild(p, "otherRepeater");
        tryVerify(() => repeater.itemAt(0) !== null);
        repeater.itemAt(0).ContextMenu.menu.itemAt(0).click();
        compare(search.calls, ["mark 0"]);
        compare(search.otherCount, 2);
        compare(p.current, 0, "the result that took its place has the keys");
        tryVerify(() => group(p, "otherGroup").activeFocus, 2000);
    }

    function test_mark_unavailable_of_the_last_result_gives_the_keys_to_the_last_of_its_group() {
        const p = panel();
        const search = addResults(p, 3, 2);
        tryCompare(p, "current", 0);
        for (let i = 0; i < 4; i++)
            keyClick(Qt.Key_Right);
        compare(p.current, 4, "the similar images' last result");
        // Marked: the group's last is the one before it. (The similar repeater runs over every result: its row is the global one.)
        const repeater = findChild(p, "similarRepeater");
        tryVerify(() => repeater.itemAt(4) !== null);
        repeater.itemAt(4).ContextMenu.menu.itemAt(0).click();
        compare(search.similarCount, 1);
        compare(p.current, 3, "the group's last result has the keys");
    }

    function test_mark_unavailable_of_a_groups_only_result_gives_the_keys_to_the_panel() {
        const p = panel();
        const search = addResults(p, 3, 1);
        tryCompare(p, "current", 0);
        keyClick(Qt.Key_Right);
        keyClick(Qt.Key_Right);
        keyClick(Qt.Key_Right);
        compare(p.current, 3, "the similar images' only result");
        const repeater = findChild(p, "similarRepeater");
        tryVerify(() => repeater.itemAt(3) !== null);
        repeater.itemAt(3).ContextMenu.menu.itemAt(0).click();
        compare(search.similarCount, 0);
        compare(p.current, -1, "the group is empty: the keys go to the panel");
    }

    function test_closing_the_preview_gives_the_keys_back_to_the_result_it_showed() {
        const p = panel();
        addResults(p, 3, 2);
        tryCompare(p, "current", 0);
        keyClick(Qt.Key_Right);
        keyClick(Qt.Key_Right);
        compare(p.current, 2);
        keyClick(Qt.Key_Return);
        verify(p.previewOpen);
        findChild(p, "preview").close();
        compare(p.current, 2, "the preview closed on the result it showed");
        tryVerify(() => group(p, "otherGroup").activeFocus, 2000);
    }
}
