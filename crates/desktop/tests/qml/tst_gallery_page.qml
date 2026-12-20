// The real page, composed with the QML harness stubs. The page starts with focus on its grid.
import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Window
import QtTest
import pg.gallery.app

TestCase {
    id: tc
    // The window's focus for WindowFocus (the page's focus guard and drop-downs read it, as Main.qml gives it).
    WindowFocusBinding {}
    name: "GalleryPage"
    visible: true
    when: windowShown
    width: 900
    height: 700

    ApplicationWindow {
        id: win
        width: 900
        height: 700
        visible: true
        title: "GalleryPage test"

        GalleryPage {
            id: page
            anchors.fill: parent
            window: win
            windowActive: true
            pixelRatio: 1
        }
    }

    function test_the_grid_has_focus_when_the_page_starts() {
        win.requestActivate();
        tryVerify(() => win.active, 5000, "the test window is active");
        tryVerify(() => page.shellCore.reloadCalls > 0, 5000, "the page requests its first listing");
        tryVerify(() => page.ready, 5000, "the stub shell completes startup");
        const grid = findChild(page, "grid");
        verify(grid !== null, "the page grid exists");
        const gridView = findChild(grid, "gridView");
        verify(gridView !== null, "the grid's list exists");
        tryVerify(() => gridView.activeFocus, 5000, "the grid owns keyboard focus at startup");
    }

    // The grid's list, found once the page is ready.
    function gridView() {
        return findChild(findChild(page, "grid"), "gridView");
    }

    // An item and each of its parents are visible and enabled (rule 1: the keys are on a visible, enabled item).
    function shownAndEnabled(item) {
        for (let i = item; i; i = i.parent) {
            if (!i.visible || !i.enabled)
                return false;
        }
        return true;
    }

    // Opens a panel by its flag, checks rule 1 and that the grid lost the keys, then Escape closes it and gives them back.
    function checkPanelTakesAndReturnsKeys(name, setOpen, isOpen) {
        tryVerify(() => gridView().activeFocus, 5000, name + ": the grid owns the keys before it opens");
        setOpen(true);
        tryVerify(() => isOpen(), 5000, name + ": the panel is open");
        tryVerify(() => win.activeFocusItem !== null && shownAndEnabled(win.activeFocusItem), 5000, name + ": the keys are on a visible, enabled item");
        verify(!gridView().activeFocus, name + ": the open panel has the keys, not the grid");
        keyClick(Qt.Key_Escape);
        tryVerify(() => !isOpen(), 5000, name + ": Escape closes the panel");
        tryVerify(() => gridView().activeFocus, 5000, name + ": closing the panel gives the keys back to the grid");
    }

    // The name filter sits behind its line in the one-line style (the default): the line is opened, and its field is the one.
    function openNameLine() {
        tryVerify(() => findChild(page, "filterStyle") !== null, 5000, "the filter style is shown");
        // The open lines are a bit set (bit 16 is the name filter); only the name line is open.
        findChild(page, "filterStyle").openMask = 1 << 16;
    }

    // F19: a press outside the name field, with the field holding the keys, gives the keys to the grid.
    function test_a_press_outside_the_name_field_leaves_it_for_the_grid() {
        // The page starts first: the test order is not the file's (the startup test may run later).
        win.requestActivate();
        tryVerify(() => win.active, 5000, "the test window is active");
        tryVerify(() => page.ready, 5000, "the stub shell completes startup");
        tryVerify(() => gridView().activeFocus, 5000, "the grid owns the keys before the filter bar opens");
        page.shellCore.filtersOpen = true;
        openNameLine();
        let name = null;
        tryVerify(() => {
            name = findChild(page, "nameField");
            return name !== null && name.visible;
        }, 5000, "the name field is shown");
        name.forceActiveFocus();
        tryVerify(() => name.activeFocus, 5000, "the name field takes the keys");
        // The top bar's margin: a press there takes no keys itself (the grid takes them only on a cell's click).
        const bar = findChild(page, "topBar");
        verify(bar !== null, "the top bar exists");
        mouseClick(bar, 2, bar.height / 2);
        tryVerify(() => gridView().activeFocus, 5000, "a press outside the field gives the keys to the grid");
    }

    // D3: Escape that no control took goes to the grid. The name field keeps Escape for its own text first (KeyField), then passes it on.
    function test_escape_from_the_name_field_goes_to_the_grid_when_no_layer_is_open() {
        win.requestActivate();
        tryVerify(() => win.active, 5000, "the test window is active");
        tryVerify(() => page.ready, 5000, "the stub shell completes startup");
        page.shellCore.filtersOpen = true;
        openNameLine();
        let name = null;
        tryVerify(() => {
            name = findChild(page, "nameField");
            return name !== null && name.visible;
        }, 5000, "the name field is shown");
        name.forceActiveFocus();
        tryVerify(() => name.activeFocus, 5000, "the name field takes the keys");
        keyClick(Qt.Key_Escape);
        tryVerify(() => gridView().activeFocus, 5000, "Escape goes to the grid from the field");
    }

    // 2.3 and 2.1 (F11): Enter is not taken by the name field (KeyField), so it goes on to the page, and the grid has the keys.
    function test_enter_from_the_name_field_goes_to_the_grid() {
        win.requestActivate();
        tryVerify(() => win.active, 5000, "the test window is active");
        tryVerify(() => page.ready, 5000, "the stub shell completes startup");
        page.shellCore.filtersOpen = true;
        openNameLine();
        let name = null;
        tryVerify(() => {
            name = findChild(page, "nameField");
            return name !== null && name.visible;
        }, 5000, "the name field is shown");
        name.forceActiveFocus();
        tryVerify(() => name.activeFocus, 5000, "the name field takes the keys");
        keyClick(Qt.Key_Return);
        tryVerify(() => gridView().activeFocus, 5000, "Enter leaves the field and the grid takes the keys");
    }

    // 2.4 (F45): the divider is a Tab stop; Right widens the tree column by a step, Left narrows it, and the tree keeps its minimum.
    function test_the_divider_moves_the_tree_column_by_the_keys() {
        win.requestActivate();
        tryVerify(() => win.active, 5000, "the test window is active");
        tryVerify(() => page.ready, 5000, "the stub shell completes startup");
        const divider = findChild(page, "divider");
        verify(divider !== null, "the divider exists");
        const tree = findChild(page, "treeColumn");
        verify(tree !== null, "the tree column exists");
        const before = tree.SplitView.preferredWidth;
        divider.forceActiveFocus();
        tryVerify(() => divider.activeFocus, 5000, "the divider takes the keys");
        keyClick(Qt.Key_Right);
        compare(tree.SplitView.preferredWidth, before + 16, "Right widens the tree by a step");
        keyClick(Qt.Key_Left);
        keyClick(Qt.Key_Left);
        compare(tree.SplitView.preferredWidth, before - 16, "Left narrows it by a step");
        for (let i = 0; i < 40; i++)
            keyClick(Qt.Key_Left);
        compare(tree.SplitView.preferredWidth, tree.SplitView.minimumWidth, "the tree keeps its minimum width");
        tree.SplitView.preferredWidth = before;
    }

    // Each test leaves the filter bar closed, also when it fails (a failed test would otherwise leave it open for the next).
    function cleanup() {
        page.shellCore.filtersOpen = false;
        // The keys go back to the grid, where the page's tests expect them (the divider and the panels may have taken them).
        findChild(page, "grid").takeFocus();
    }

    function test_the_log_takes_the_keys_and_escape_gives_them_back() {
        checkPanelTakesAndReturnsKeys("log", v => page.logOpen = v, () => page.logOpen);
    }

    function test_the_inbox_takes_the_keys_and_escape_gives_them_back() {
        checkPanelTakesAndReturnsKeys("inbox", v => page.inboxOpen = v, () => page.inboxOpen);
    }

    function test_the_library_takes_the_keys_and_escape_gives_them_back() {
        checkPanelTakesAndReturnsKeys("library", v => page.libraryOpen = v, () => page.libraryOpen);
    }

    // The viewer, opened on the first item: it closes on Escape, and the keys go back to the grid.
    function test_the_viewer_takes_the_keys_and_escape_gives_them_back() {
        const viewer = findChild(page, "viewer");
        verify(viewer !== null, "the page has its viewer");
        tryVerify(() => gridView().activeFocus, 5000, "the grid owns the keys before the viewer opens");
        viewer.show(0);
        tryVerify(() => page.layerOpen, 5000, "the viewer is a layer while it is open");
        verify(!gridView().activeFocus, "the open viewer has the keys, not the grid");
        keyClick(Qt.Key_Escape);
        tryVerify(() => !page.layerOpen, 5000, "Escape closes the viewer");
        tryVerify(() => gridView().activeFocus, 5000, "closing the viewer gives the keys back to the grid");
    }

    // The grid holds the keys on the page (plan 5.8): true with no layer open, false while a panel has them, and true again
    // once it closes.
    function test_the_page_says_the_grid_holds_the_keys_only_with_no_layer_open() {
        tryVerify(() => gridView().activeFocus, 5000, "the grid owns the keys before the log opens");
        tryVerify(() => page.keysOnGrid, 5000, "the page says the grid holds the keys");
        page.logOpen = true;
        tryVerify(() => page.logOpen, 5000, "the log is open");
        tryVerify(() => !page.keysOnGrid, 5000, "with the log open, the grid does not hold the keys");
        page.logOpen = false;
        tryVerify(() => !page.logOpen, 5000, "the log is closed");
        tryVerify(() => page.keysOnGrid, 5000, "closing the log gives the grid the keys back");
    }

    // 0.2.2: the grid has the keys, and each key it takes goes to the core with its modifiers (the core decides what it does).
    function test_the_grid_sends_its_keys_to_the_core() {
        win.requestActivate();
        tryVerify(() => win.active, 5000, "the test window is active");
        tryVerify(() => page.ready, 5000, "the stub shell completes startup");
        tryVerify(() => gridView().activeFocus, 5000, "the grid owns the keys");
        page.shellCore.calls = [];
        keyClick(Qt.Key_Right);
        keyClick(Qt.Key_Right, Qt.ShiftModifier);
        keyClick(Qt.Key_Return);
        keyClick(Qt.Key_Space);
        // The Shift press that QTest sends with the chord is a key of its own: the test reads the keys it sends, not it.
        const keys = page.shellCore.calls.filter(c => c[0] === "keyPressed" && c[1] !== Qt.Key_Shift);
        compare(keys.length, 4, "each key the grid takes reaches the core");
        compare(keys[0][1], Qt.Key_Right);
        compare(keys[0][2], 0, "a plain key has no modifiers");
        compare(keys[1][1], Qt.Key_Right);
        compare(keys[1][2], Qt.ShiftModifier, "Shift reaches the core with the key");
        compare(keys[2][1], Qt.Key_Return);
        compare(keys[3][1], Qt.Key_Space);
        verify(gridView().activeFocus, "the core took none of them, so the grid keeps the keys");
    }

    // 0.2.3: the viewer's keys reach the core and the model: a step moves the viewed item (the core clamps it), a digit rates
    // it, a verdict key sets its verdict, and 3 toggles its fix mark. Escape closes it and gives the keys back.
    function test_the_viewers_keys_reach_the_core() {
        const viewer = findChild(page, "viewer");
        verify(viewer !== null, "the page has its viewer");
        page.shellCore.count = 3;
        tryVerify(() => gridView().activeFocus, 5000, "the grid owns the keys before the viewer opens");
        viewer.show(0);
        tryVerify(() => page.layerOpen, 5000, "the viewer is open");
        tryVerify(() => viewer.index === 0, 5000, "the viewer shows the first item");
        page.shellCore.calls = [];

        keyClick(Qt.Key_Right);
        tryVerify(() => viewer.index === 1, 5000, "Right steps to the next item");
        keyClick(Qt.Key_Left);
        tryVerify(() => viewer.index === 0, 5000, "Left steps back");
        keyClick(Qt.Key_5);
        keyClick(Qt.Key_4);
        keyClick(Qt.Key_3);
        const calls = page.shellCore.calls;
        verify(calls.some(c => c[0] === "rate" && c[1] === 0 && c[2] === 5), "the digit 5 rates the shown item 5");
        verify(calls.some(c => c[0] === "setVerdictInViewer" && c[1] === 0 && c[2] === 3), "the digit 4 sets the shown item's pick");
        verify(calls.some(c => c[0] === "toggleFixInViewer" && c[1] === 0), "the digit 3 toggles the shown item's fix mark");
        verify(!calls.some(c => c[0] === "keyPressed"), "the viewer takes its keys: the grid's key path does not see them");

        keyClick(Qt.Key_Escape);
        tryVerify(() => !page.layerOpen, 5000, "Escape closes the viewer");
        tryVerify(() => gridView().activeFocus, 5000, "closing the viewer gives the keys back to the grid");
        page.shellCore.count = 0;
    }

    // A refused action says why in a panel (D6): it takes the keys while it shows, and Escape closes it and gives them back.
    function test_a_refused_action_says_why_and_escape_closes_it() {
        const popup = findChild(page, "featurePopup");
        verify(popup !== null, "the page has its feature panel");
        tryVerify(() => gridView().activeFocus, 5000, "the grid owns the keys before the notice");
        popup.show("Border detection is off.");
        tryVerify(() => popup.shown, 5000, "the refusal opens its panel");
        compare(popup.message, "Border detection is off.", "the panel says why");
        verify(!gridView().activeFocus, "the open panel has the keys, not the grid");
        keyClick(Qt.Key_Escape);
        tryVerify(() => !popup.shown, 5000, "Escape closes the panel");
        tryVerify(() => gridView().activeFocus, 5000, "closing the panel gives the keys back to the grid");
    }

    // Two layers: the log, then the viewer over it. Escape closes the viewer only, and the log keeps the keys; a second
    // Escape closes the log, and the keys go back to the grid.
    function test_escape_closes_the_top_layer_first() {
        const viewer = findChild(page, "viewer");
        tryVerify(() => gridView().activeFocus, 5000, "the grid owns the keys before the layers open");
        page.logOpen = true;
        tryVerify(() => page.logOpen, 5000, "the log is open");
        viewer.show(0);
        tryVerify(() => page.layerOpen, 5000, "the viewer is open over the log");
        keyClick(Qt.Key_Escape);
        tryVerify(() => !viewer.visible, 5000, "Escape closes the viewer");
        verify(page.logOpen, "the log stays open under the viewer");
        verify(!gridView().activeFocus, "the log has the keys after the viewer closes");
        keyClick(Qt.Key_Escape);
        tryVerify(() => !page.logOpen, 5000, "a second Escape closes the log");
        tryVerify(() => gridView().activeFocus, 5000, "closing the log gives the keys back to the grid");
    }

    // The page started, its grid's model, and nothing noted yet of what the page asks the model and the shell.
    function startedModel(): var {
        tryVerify(() => page.ready, 5000, "the stub shell completes startup");
        const gallery = findChild(page, "grid").gallery;
        gallery.calls = [];
        page.shellCore.calls = [];
        return gallery;
    }

    // A list that comes in parts: the shell hears of each part, and that the list is whole (then placed) only at its end. The
    // view goes to the top for the first part and is placed for none.
    function test_a_list_in_parts_is_whole_only_at_its_end() {
        const gallery = startedModel();
        const grid = findChild(page, "grid");
        gallery.aboutToLoad();
        verify(grid.settling, "the rows wait while the list is replaced");
        gallery.partShown(true);
        verify(!grid.settling, "the first part is where it belongs");
        gallery.partShown(false);
        verify(!grid.settling, "a later part moves nothing");
        const said = () => page.shellCore.calls.map(c => c[0]).filter(name => name.startsWith("list"));
        compare(said(), ["listGrew", "listGrew"], "the list is not whole yet");
        gallery.listEnded();
        compare(said(), ["listGrew", "listGrew", "listShown", "listPositioned"]);
        compare(gallery.calls, [], "the view is placed by none of them");
    }

    // A list read again comes whole: the model places the view, and the shell hears of the list, then of its placement.
    function test_a_list_read_again_is_placed_and_whole() {
        const gallery = startedModel();
        gallery.aboutToLoad();
        gallery.loaded(7);
        compare(gallery.calls, [["placeList", 7]]);
        compare(page.shellCore.calls.map(c => c[0]).filter(name => name.startsWith("list")), ["listShown", "listPositioned"]);
        verify(!findChild(page, "grid").settling);
    }

    // Rows laid out again hold the same photo through every step of a resize, until the view is scrolled. The shell hears of
    // the scroll.
    function test_a_layout_holds_one_photo_until_the_view_is_scrolled() {
        const gallery = startedModel();
        const grid = findChild(page, "grid");
        page.resizeHold = 4;
        for (let step = 0; step < 2; step++) {
            gallery.aboutToLayOut();
            verify(grid.settling, "the rows wait while they are laid out");
            gallery.laidOut();
            verify(!grid.settling);
        }
        compare(gallery.calls, [["placeAt", 4, false], ["placeAt", 4, false]]);
        grid.viewMoved();
        compare(page.resizeHold, -1);
        compare(page.shellCore.calls.filter(c => c[0] === "viewMoved").length, 1);
    }

    // "Try again" reads the list again.
    function test_try_again_reads_the_list_again() {
        startedModel();
        const before = page.shellCore.reloadCalls;
        findChild(page, "topBar").readAgainRequested();
        compare(page.shellCore.reloadCalls, before + 1);
    }

    // The crop buttons act on the files listed: they are on only for the list asked for, read to its end.
    function test_the_crop_buttons_wait_for_the_whole_list() {
        const gallery = startedModel();
        page.shellCore.filtersOpen = true;
        const buttons = () => ["saveCrops", "cutOriginals"].map(name => findChild(page, name));
        tryVerify(() => buttons().every(button => button !== null && button.enabled), 5000, "both are on for a whole list");
        for (const state of ["listReplacing", "listGrowing", "listIncomplete"]) {
            gallery[state] = true;
            verify(buttons().every(button => !button.enabled), "both are off: " + state);
            gallery[state] = false;
            verify(buttons().every(button => button.enabled), "both are on again after " + state);
        }
    }

    // "Show rejected too" asks the shell to flip the hide each time: the page's part of the rejected flag (the shell owns the query).
    function test_show_rejected_asks_the_shell_to_flip_the_hide() {
        page.showRejected();
        compare(page.shellCore.rejectedFlips, 1, "the first press shows the rejected files");
        page.showRejected();
        compare(page.shellCore.rejectedFlips, 2, "the second press hides them again");
    }

    // The first shown item under `root` that reaches past `bounds`' edges, or null (positions in `bounds`' coordinates).
    function firstPast(root: var, bounds: var): var {
        for (let i = 0; i < root.children.length; i++) {
            const child = root.children[i];
            if (!child.visible)
                continue;
            const at = child.mapToItem(bounds, 0, 0);
            if (at.x < -0.5 || at.x + child.width > bounds.width + 0.5)
                return child;
            const found = firstPast(child, bounds);
            if (found !== null)
                return found;
        }
        return null;
    }

    // At the window's minimum, 760 by 480, no top bar control runs past the window's edges.
    function test_the_top_bar_fits_the_window_at_its_minimum() {
        win.width = 760;
        win.height = 480;
        try {
            tryVerify(() => page.width === 760 && page.height === 480, 5000, "the page is at 760 by 480");
            const bar = findChild(page, "topBar");
            verify(bar !== null, "the top bar is shown");
            const past = firstPast(bar, page);
            verify(past === null, "a top bar control runs past the window: " + (past !== null ? (past.objectName || past.toString()) : ""));
        } finally {
            win.width = 900;
            win.height = 700;
            tryVerify(() => page.width === 900 && page.height === 700, 5000, "the page is back at 900 by 700");
        }
    }
}
