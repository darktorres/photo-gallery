// The log view (LogPanel.qml): a row's click selects it by its byte offset and shows its whole message and detail; Escape and
// Close dismiss it, and Tab stays within it. The view follows the newest record until the user scrolls away from the end, and
// again once they scroll back. Home and End ask the model for the file's first and newest records; the window's top asks for
// the records before it; the level check boxes, the snapshot toggle, the run selector, the verbosity and the two-step delete
// each make their call. The model is the stub (tests/qml/stubs/pg/gallery/LogModel.qml), which answers as the window does.
// Run by `just qmltest`.
// Known: a run prints Qt's "QUnifiedTimer::stopAnimationDriver: driver is not running" (about eight times) with every test
// that moves the list (a wheel, a click). It is Qt's own animation-timer message, not a failure, and its cause is not found:
// no QML animation is still running when a test ends, and the message is queued by Qt's timer after the driver has stopped.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.library

TestCase {
    id: tc
    name: "LogPanel"
    // Items created under a non-visible TestCase are not visible, so no key reaches them (see tst_wheellistview).
    visible: true
    when: windowShown
    width: 1000
    height: 800

    // The model's rows, as LogModel has them (src/log_model.rs): each row's offset is its record's line in the file.
    LogModel {
        id: logRecords
    }

    function record(message: string, detail: string) {
        logRecords.append({
            offset: logRecords.count * 100,
            time: "2026-11-10 12:00:00.000",
            level: 2,
            target: "session",
            message: message,
            detail: detail
        });
    }

    function fill(count: int) {
        logRecords.clear();
        record("start", "gallery 0.1.0");
        logRecords.append({
            offset: 100,
            time: "2026-11-10 12:00:01.000",
            level: 0,
            target: "panic",
            message: "panicked at <b>x</b>",
            detail: "   0: main"
        });
        for (let i = 2; i < count; i++)
            record("record " + i, "");
    }

    // The model's answers and counters back to their start, for a test that reads them.
    function resetModel() {
        logRecords.windowStart = 0;
        logRecords.windowEnd = 0;
        logRecords.fileLength = 0;
        logRecords.canPage = true;
        logRecords.selectedOffset = -1;
        logRecords.selectedText = "";
        logRecords.runCount = 0;
        logRecords.deletableCount = 0;
        logRecords.verbosityError = "";
        logRecords.headRequests = 0;
        logRecords.tailRequests = 0;
        logRecords.previousRequests = 0;
        logRecords.nextRequests = 0;
        logRecords.deleteRequests = 0;
        logRecords.levelMask = 31;
        logRecords.showSnapshots = false;
        logRecords.verbosityDirectives = "";
        logRecords.openedRun = -1;
        logRecords.runNames = [];
        logRecords.currentRun = -1;
    }

    Component {
        id: panelC
        LogPanel {
            id: log
            width: tc.width
            height: tc.height
            shown: true
            log: logRecords
        }
    }

    SignalSpy {
        id: dismissedSpy
        signalName: "dismissed"
    }

    SignalSpy {
        id: deleteAskSpy
        signalName: "deleteOlderAskRequested"
    }

    // The panel's requests answered as the page answers them (crates/desktop/qml/GalleryPage.qml): each call goes to the model, and a
    // call's result goes back on the panel. The model is the stub, which keeps what it was asked for.
    function answer(p) {
        p.homeRequested.connect(() => logRecords.showHead());
        p.endRequested.connect(() => logRecords.showTail());
        p.pageRequested.connect((direction, base) => {
            if (direction < 0 ? logRecords.previousWindow() : logRecords.nextWindow())
                p.pageBase = base;
        });
        p.fractionRequested.connect(fraction => logRecords.showFraction(fraction));
        p.levelsRequested.connect(mask => logRecords.setLevels(mask));
        p.runRequested.connect(index => logRecords.openRun(index));
        p.deleteOlderRunsRequested.connect(() => logRecords.deleteOlderRuns());
        p.verbosityRequested.connect(directive => p.verbosityError = logRecords.setVerbosity(directive));
        p.snapshotsRequested.connect(shown => logRecords.setShowSnapshots(shown));
        p.selectRequested.connect(offset => logRecords.select(offset));
        p.selectRowRequested.connect(row => logRecords.select(logRecords.offsetAt(row)));
        p.topRowRequested.connect(row => p.topRowOffset = row >= 0 ? logRecords.offsetAt(row) : -1);
    }

    // A panel over `count` records (2 when not given).
    function panel(count) {
        resetModel();
        fill(count || 2);
        const p = createTemporaryObject(panelC, tc);
        verify(p !== null);
        answer(p);
        dismissedSpy.target = p;
        dismissedSpy.clear();
        // The layout settles on a frame after the panel opens (its rows are measured, and a row that wraps moves its
        // items): every test reads the panel after that frame.
        waitForRendering(tc);
        return p;
    }

    function test_the_list_has_the_keys_when_it_opens() {
        const p = panel();
        const list = findChild(p.contentItem, "logList");
        tryVerify(() => list.activeFocus);
        compare(list.count, 2);
        compare(logRecords.selectedOffset, -1);
    }

    function test_escape_dismisses_it() {
        const p = panel();
        tryVerify(() => findChild(p.contentItem, "logList").activeFocus);
        keyClick(Qt.Key_Escape);
        compare(dismissedSpy.count, 1);
    }

    function test_close_dismisses_it() {
        const p = panel();
        mouseClick(findChild(p.contentItem, "logClose"));
        compare(dismissedSpy.count, 1);
    }

    // The popup keeps Tab inside the panel (F16): Tab and Shift+Tab move between its controls and never leave it.
    function test_tab_stays_inside_the_panel() {
        const p = panel();
        const list = findChild(p.contentItem, "logList");
        tryVerify(() => list.activeFocus);
        for (let i = 0; i < 10; i++) {
            keyClick(Qt.Key_Tab);
            verify(within(list.Window.window.activeFocusItem, p.contentItem), "Tab left the panel");
        }
        for (let i = 0; i < 10; i++) {
            keyClick(Qt.Key_Backtab);
            verify(within(list.Window.window.activeFocusItem, p.contentItem), "Shift+Tab left the panel");
        }
    }

    // Whether `item` is `root` or one of its descendants.
    function within(item, root) {
        for (let i = item; i; i = i.parent) {
            if (i === root)
                return true;
        }
        return false;
    }

    // A click selects the row by its offset, and the panel shows the row's whole message with its detail below.
    function test_a_click_on_a_row_selects_it_by_its_offset() {
        const p = panel();
        const list = findChild(p.contentItem, "logList");
        tryVerify(() => list.activeFocus);
        tryVerify(() => list.itemAtIndex(1) !== null);
        mouseClick(list.itemAtIndex(1));
        compare(logRecords.selectedOffset, 100);
        compare(logRecords.selectedText, "panicked at <b>x</b>\n\n   0: main");
    }

    // The view follows the end as records come; a scroll up stops it (records keep coming, the view stays), and a scroll back
    // to the end follows again.
    function test_it_follows_the_end_until_the_user_scrolls_away() {
        const p = panel(200);
        const list = findChild(p.contentItem, "logList");
        tryVerify(() => list.atYEnd);
        verify(p.following);
        record("one more", "");
        tryVerify(() => list.atYEnd, 2000, "a new record keeps the view at the end");
        // The wheel, up: away from the end.
        list.wheelBy(1200, 0, Qt.NoScrollPhase);
        tryVerify(() => !p.following, 2000);
        tryVerify(() => !list.wheelScrolling, 2000, "the wheel's scroll came to rest");
        const at = list.contentY;
        record("while away", "");
        record("while away again", "");
        wait(50);
        verify(!list.atYEnd, "the view stays where the user put it");
        fuzzyCompare(list.contentY, at, 1);
        // Back to the end: following again.
        list.wheelBy(-120000, 0, Qt.NoScrollPhase);
        tryVerify(() => p.following, 2000);
        record("back", "");
        tryVerify(() => list.atYEnd, 2000);
    }

    // A key that moves the view away from the end stops it following, as a wheel does: when the next record comes the view
    // stays where the key put it. (A keyboard move from rest has no movementEnded, so the key itself has to say so.)
    function test_a_key_that_moves_the_view_away_stops_it_following() {
        const p = panel(200);
        const list = findChild(p.contentItem, "logList");
        tryVerify(() => list.atYEnd);
        tryVerify(() => list.activeFocus);
        verify(p.following);
        // The current row is 0, above the view: Down moves to row 1, and the view moves with it.
        keyClick(Qt.Key_Down);
        tryVerify(() => !p.following, 2000, "a key that moves the view away stops it following");
        const at = list.contentY;
        record("while away", "");
        wait(50);
        verify(!list.atYEnd, "the view stays where the key put it");
        fuzzyCompare(list.contentY, at, 1);
    }

    // Home and End are the file's first and newest records: the model is asked for each, and End follows the newest again.
    function test_home_and_end_ask_for_the_first_and_newest_records() {
        const p = panel(200);
        const list = findChild(p.contentItem, "logList");
        tryVerify(() => list.activeFocus);
        keyClick(Qt.Key_Home);
        compare(logRecords.headRequests, 1);
        verify(!p.following, "the first records are not followed");
        keyClick(Qt.Key_End);
        compare(logRecords.tailRequests, 1);
        verify(p.following);
    }

    // The window's top: scrolled to it, the records before the window are asked for, and PageUp at the file's head asks for none.
    function test_the_window_top_asks_for_the_records_before_it() {
        const p = panel(200);
        const list = findChild(p.contentItem, "logList");
        tryVerify(() => list.activeFocus);
        logRecords.windowStart = 500;
        p.following = false;
        list.positionViewAtBeginning();
        p.edges();
        compare(logRecords.previousRequests, 1, "at the top of a window that does not start the file, the records before are asked for");
        logRecords.windowStart = 0;
        keyClick(Qt.Key_PageUp);
        compare(logRecords.previousRequests, 1, "at the file's head, nothing is asked for");
    }

    // A page that joins the rows above the view keeps the view on its rows: the list moves by the rows the model says it added.
    function test_a_page_keeps_the_view_on_its_rows() {
        const p = panel(200);
        const list = findChild(p.contentItem, "logList");
        tryVerify(() => list.atYEnd);
        logRecords.windowStart = 500;
        logRecords.canPage = true;
        p.following = false;
        list.positionViewAtBeginning();
        p.edges();
        logRecords.rowsShifted(3);
        compare(list.contentY, 3 * p.rowHeight, "three rows were added above the view, so it moves down by three rows");
        verify(!p.following);
    }

    // F47: PageDown moves the current row a page, and the next arrow goes on from it (the view moved with the row, so the arrow does
    // not jump back to the old row).
    function test_page_down_moves_the_current_row_a_page_and_down_goes_on_from_it() {
        const p = panel(200);
        const list = findChild(p.contentItem, "logList");
        tryVerify(() => list.activeFocus);
        list.currentIndex = 10;
        const page = p.pageRows();
        keyClick(Qt.Key_PageDown);
        compare(list.currentIndex, 10 + page, "a page down moves the row a page");
        keyClick(Qt.Key_Down);
        compare(list.currentIndex, 11 + page, "the next arrow goes on from that row");
        keyClick(Qt.Key_PageUp);
        compare(list.currentIndex, 11, "a page up moves it back a page");
    }

    // F48: Down at the loaded end asks for the next window and goes on to its first record when it arrives; nothing is asked for
    // at the file's end.
    function test_down_at_the_loaded_end_reads_the_next_window_and_goes_on_when_it_arrives() {
        const p = panel(20);
        const list = findChild(p.contentItem, "logList");
        tryVerify(() => list.activeFocus);
        logRecords.windowEnd = 100;
        logRecords.fileLength = 500;
        list.currentIndex = 19;
        keyClick(Qt.Key_Down);
        compare(logRecords.nextRequests, 1, "the next window is asked for");
        compare(list.currentIndex, 19, "the row stays at the loaded end until the records come");
        record("next 1", "");
        record("next 2", "");
        tryCompare(list, "currentIndex", 20, 2000, "the row goes on to the first record that came");
        logRecords.windowEnd = 500;
        keyClick(Qt.Key_Down);
        keyClick(Qt.Key_Down);
        keyClick(Qt.Key_Down);
        compare(logRecords.nextRequests, 1, "at the file's end, nothing more is asked for");
    }

    // F48: Up at the loaded start asks for the window before it; the row goes to the record above the old first one when the
    // records come in above (the rows joined above move the row with them).
    function test_up_at_the_loaded_start_reads_the_window_before_and_goes_on_when_it_arrives() {
        const p = panel(20);
        const list = findChild(p.contentItem, "logList");
        tryVerify(() => list.activeFocus);
        logRecords.windowStart = 500;
        list.currentIndex = 0;
        keyClick(Qt.Key_Up);
        compare(logRecords.previousRequests, 1, "the window before is asked for");
        compare(list.currentIndex, 0, "the row stays at the loaded start until the records come");
        for (let i = 0; i < 2; i++)
            logRecords.insert(0, {
                offset: 50 + i,
                time: "2026-11-10 11:59:59.000",
                level: 2,
                target: "session",
                message: "before " + i,
                detail: ""
            });
        tryCompare(list, "currentIndex", 1, 2000, "the row is the record above the old first one, which moved down by the two joined above");
    }

    // A click on a row makes it the current row and gives the list the keys.
    function test_a_click_makes_the_row_current_and_takes_the_keys() {
        const p = panel(20);
        const list = findChild(p.contentItem, "logList");
        tryVerify(() => list.itemAtIndex(3) !== null);
        mouseClick(list.itemAtIndex(3));
        compare(list.currentIndex, 3);
        verify(list.activeFocus, "the list has the keys after the click");
    }

    // The level check boxes: a click on one clears its bit (debug is bit 3), and the snapshot toggle asks for the snapshots.
    function test_the_level_check_boxes_and_the_snapshot_toggle_answer_the_model() {
        const p = panel();
        mouseClick(findChild(p.contentItem, "logLevel3"));
        compare(logRecords.levelMask, 23, "all levels less debug");
        mouseClick(findChild(p.contentItem, "logSnapshots"));
        compare(logRecords.showSnapshots, true);
    }

    // Delete older runs is confirmed by the page's dialog (DeleteRunsDialog): the panel's click only asks for it, and deletes nothing.
    function test_delete_older_runs_asks_the_page_and_deletes_nothing() {
        const p = panel();
        logRecords.deletableCount = 2;
        deleteAskSpy.target = p;
        deleteAskSpy.clear();
        mouseClick(findChild(p.contentItem, "logDelete"));
        compare(deleteAskSpy.count, 1, "the click asks the page");
        compare(logRecords.deleteRequests, 0, "the panel deletes nothing");
    }

    // The run selector lists the runs, this run marked, and a choice opens that run.
    function test_the_run_selector_lists_the_runs_and_opens_one() {
        const p = panel();
        logRecords.runCount = 2;
        logRecords.runNames = ["run-0", "run-1"];
        logRecords.currentRun = 0;
        compare(findChild(p.contentItem, "logRun").count, 2, "one entry per run");
        compare(findChild(p.contentItem, "logRun").model[logRecords.currentRun], "run-0", "this run is the marked one");
        p.chooseRun(1);
        compare(logRecords.openedRun, 1);
    }

    // A run clicked in the open selector opens that run: its rows are the set's rows (KeyItemDelegate), and a click picks one.
    function test_a_run_clicked_in_the_open_selector_opens_it() {
        const p = panel();
        logRecords.runCount = 2;
        logRecords.runNames = ["run-0", "run-1"];
        logRecords.currentRun = 0;
        const selector = findChild(p.contentItem, "logRun");
        selector.popup.open();
        tryVerify(() => selector.popup.visible, 2000, "the selector opens");
        tryVerify(() => selector.popup.contentItem.itemAtIndex(1) !== null, 2000, "its second run is drawn");
        mouseClick(selector.popup.contentItem.itemAtIndex(1));
        tryCompare(logRecords, "openedRun", 1, 2000, "the click opens the second run");
    }

    // The verbosity is the session's: a choice sends its directives, and an error the model gives is shown.
    function test_the_verbosity_sends_its_directives_and_shows_an_error() {
        const p = panel();
        p.chooseVerbosity(2);
        compare(logRecords.verbosityDirectives, "trace");
        logRecords.verbosityError = "invalid directive";
        p.chooseVerbosity(1);
        verify(findChild(p.contentItem, "logVerbosityError").visible);
        compare(findChild(p.contentItem, "logVerbosityError").text, "invalid directive");
    }
}
