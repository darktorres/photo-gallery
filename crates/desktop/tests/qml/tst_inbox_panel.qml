// The inbox (InboxPanel.qml): the list has the keys when it opens, and they drive it (Up, Down, Home, End, Page Up and
// Page Down move; Enter and Space open and close the details; Delete dismisses; Ctrl+C copies; R retries); a row's click
// shows its details; Copy, Dismiss and Clear ask the window (the panel's signals); a ledger's row offers Retry and its
// files with Reveal (loading until they are read); a ledger's entry to expand opens when the panel opens and when it
// appears later; Tab wraps within the panel; Escape and Close dismiss it. The window owns the selection (the notice
// model, src/notices.rs): the panel is given what it shows, and a test plays the window through answer(). Run by
// `just qmltest`.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.library

TestCase {
    id: tc
    name: "InboxPanel"
    // Items created under a non-visible TestCase are not visible, so no key reaches them (see tst_wheellistview).
    visible: true
    when: windowShown
    width: 1000
    height: 800

    // The model's roles, as Notices has them (src/notices.rs).
    ListModel {
        id: entries
    }
    // The rows each test starts from.
    function fill() {
        entries.clear();
        entries.append({
            title: "A rating couldn't be saved",
            body: "database is locked",
            source: "Edits",
            level: 2,
            updated: 1762790400,
            count: 3,
            read: false,
            pass: -1,
            canRetry: false,
            canShowFiles: false,
            key: "row:1:1",
            sinceDismissed: "",
            serial: 0
        });
        entries.append({
            title: "Cropped copies saved",
            body: "2 saved in <b>D:/out</b>",
            source: "Cropping",
            level: 0,
            updated: 1762790300,
            count: 1,
            read: true,
            pass: -1,
            canRetry: false,
            canShowFiles: false,
            key: "row:2:2",
            sinceDismissed: "",
            serial: 0
        });
        entries.append({
            title: "Thumbnails couldn't be made",
            body: "1 new, 1 earlier",
            source: "Thumbnails",
            level: 1,
            updated: 1762790200,
            count: 2,
            read: false,
            pass: 0,
            canRetry: true,
            canShowFiles: false,
            key: "ledger:thumbs",
            sinceDismissed: "1 since you dismissed it",
            serial: 40
        });
    }
    // The failed files, as FailedFiles has them (src/failed_files.rs).
    ListModel {
        id: files
        ListElement {
            name: "a.jpg"
            folder: "D:/photos"
            error: "not a JPEG"
            fileId: 7
            firstSeen: 1762790200
            isNew: true
            retried: true
            root: ""
            reason: ""
            isFolder: false
        }
    }

    // The window's answer to the panel's selection requests: the notice model holds the selection, and says what it
    // shows (its row, its entry's key, text, pass, serial and what it offers). Here the entries stand in for it.
    function answer(p, row) {
        const e = row >= 0 && row < entries.count ? entries.get(row) : null;
        p.selected = e ? row : -1;
        p.selectedKey = e ? e.key : "";
        p.selectedText = e ? e.body : "";
        p.selectedPass = e ? e.pass : -1;
        p.selectedSerial = e ? e.serial : 0;
        p.selectedCanRetry = e ? e.canRetry : false;
        p.selectedCanShowFiles = e ? e.canShowFiles : false;
        if (!e)
            p.detailsOpen = false;
    }

    Component {
        id: panelC
        InboxPanel {
            id: inbox
            width: tc.width
            height: tc.height
            shown: true
            notices: entries
            failedFiles: files
            failedTotal: 2
            failedLoading: false
            failedError: ""
            copying: false
            revealing: false
            revealError: ""
            selected: -1
            selectedKey: ""
            selectedText: ""
            selectedPass: -1
            selectedSerial: 0
            selectedCanRetry: false
            selectedCanShowFiles: false
            detailsOpen: false
            onSelectRequested: row => tc.answer(inbox, row)
            onUnselectRequested: tc.answer(inbox, -1)
            onDetailsOpenRequested: open => inbox.detailsOpen = open
        }
    }

    SignalSpy {
        id: dismissedSpy
        signalName: "dismissed"
    }
    SignalSpy {
        id: copySpy
        signalName: "copyRequested"
    }
    SignalSpy {
        id: dismissSelectedSpy
        signalName: "dismissSelectedRequested"
    }
    SignalSpy {
        id: clearSpy
        signalName: "clearRequested"
    }
    SignalSpy {
        id: retrySelectedSpy
        signalName: "retrySelectedRequested"
    }
    SignalSpy {
        id: revealSpy
        signalName: "revealRequested"
    }
    SignalSpy {
        id: selectSpy
        signalName: "selectRequested"
    }
    SignalSpy {
        id: detailsSpy
        signalName: "detailsOpenRequested"
    }

    function panel() {
        fill();
        const p = createTemporaryObject(panelC, tc);
        verify(p !== null);
        for (const spy of [dismissedSpy, copySpy, dismissSelectedSpy, clearSpy, retrySelectedSpy, revealSpy, selectSpy, detailsSpy])
            spy.target = p;
        for (const spy of [dismissedSpy, copySpy, dismissSelectedSpy, clearSpy, retrySelectedSpy, revealSpy, selectSpy, detailsSpy])
            spy.clear();
        tryVerify(() => findChild(p.contentItem, "inboxList").activeFocus);
        return p;
    }

    function lastSelected() {
        return selectSpy.signalArguments[selectSpy.count - 1][0];
    }

    function test_the_list_has_the_keys_when_it_opens() {
        const p = panel();
        const list = findChild(p.contentItem, "inboxList");
        compare(list.count, 3);
        compare(p.selected, -1, "nothing is selected until the user moves");
    }

    function test_escape_and_close_dismiss_it() {
        const p = panel();
        keyClick(Qt.Key_Escape);
        compare(dismissedSpy.count, 1);
        mouseClick(findChild(p.contentItem, "inboxClose"));
        compare(dismissedSpy.count, 2);
    }

    // The popup keeps Tab inside the panel (F16): Tab and Shift+Tab move between its controls and never leave it.
    function test_tab_stays_inside_the_panel() {
        const p = panel();
        const list = findChild(p.contentItem, "inboxList");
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

    // A click asks the window for the row and for its details; the window's answer shows them.
    function test_a_click_asks_for_the_row_and_shows_its_details() {
        const p = panel();
        const list = findChild(p.contentItem, "inboxList");
        tryVerify(() => list.itemAtIndex(1) !== null);
        mouseClick(list.itemAtIndex(1));
        compare(lastSelected(), 1);
        compare(detailsSpy.signalArguments[detailsSpy.count - 1][0], true);
        compare(p.selected, 1);
        verify(p.detailsOpen);
        compare(p.selectedKey, "row:2:2");
        compare(p.selectedText, "2 saved in <b>D:/out</b>");
        verify(findChild(p.contentItem, "inboxDetails").visible);
        mouseClick(findChild(p.contentItem, "inboxCopy"));
        compare(copySpy.count, 1);
        compare(copySpy.signalArguments[0][0], 1);
        mouseClick(findChild(p.contentItem, "inboxDismiss"));
        compare(dismissSelectedSpy.count, 1);
        mouseClick(findChild(p.contentItem, "inboxClear"));
        compare(clearSpy.count, 0, "Clear all asks first");
        verify(p.clearAsked);
        mouseClick(findChild(p.contentItem, "inboxClearConfirm"));
        compare(clearSpy.count, 1);
    }

    // Clear all asks first: Keep answers the question without clearing, and the question is asked afresh when the panel opens.
    function test_clear_all_asks_first_and_keep_leaves_the_notices() {
        clearSpy.clear();
        const p = panel();
        mouseClick(findChild(p.contentItem, "inboxClear"));
        verify(findChild(p.contentItem, "inboxClearQuestion").visible);
        verify(!findChild(p.contentItem, "inboxClear").visible, "the question takes the button's place");
        // The row reflows when the question appears: the click waits for its place.
        waitForRendering(p.contentItem);
        mouseClick(findChild(p.contentItem, "inboxClearKeep"));
        compare(clearSpy.count, 0, "Keep clears nothing");
        verify(!p.clearAsked);
        verify(findChild(p.contentItem, "inboxClear").visible);
    }

    // The keys move the selection and stop at the ends; Enter and Space open and close the details.
    function test_the_keys_move_the_selection_and_open_the_details() {
        const p = panel();
        keyClick(Qt.Key_Down);
        compare(p.selected, 0);
        compare(p.selectedKey, "row:1:1");
        keyClick(Qt.Key_Down);
        keyClick(Qt.Key_Down);
        keyClick(Qt.Key_Down);
        compare(p.selected, 2, "the last row stays the last");
        keyClick(Qt.Key_Home);
        compare(p.selected, 0);
        keyClick(Qt.Key_End);
        compare(p.selected, 2);
        keyClick(Qt.Key_Up);
        compare(p.selected, 1);
        keyClick(Qt.Key_PageUp);
        compare(p.selected, 0);
        keyClick(Qt.Key_PageDown);
        compare(p.selected, 2);
        verify(!p.detailsOpen);
        keyClick(Qt.Key_Return);
        verify(p.detailsOpen);
        keyClick(Qt.Key_Space);
        verify(!p.detailsOpen);
        keyClick(Qt.Key_Enter);
        verify(p.detailsOpen);
    }

    // Delete dismisses the selected row, Ctrl+C copies it, R retries it when its entry can be retried.
    function test_the_keys_dismiss_copy_and_retry() {
        const p = panel();
        keyClick(Qt.Key_R);
        compare(retrySelectedSpy.count, 0, "nothing selected: nothing to retry");
        keyClick(Qt.Key_End);
        keyClick(Qt.Key_C, Qt.ControlModifier);
        compare(copySpy.count, 1);
        compare(copySpy.signalArguments[0][0], 2);
        keyClick(Qt.Key_R);
        compare(retrySelectedSpy.count, 1);
        keyClick(Qt.Key_Home);
        keyClick(Qt.Key_R);
        compare(retrySelectedSpy.count, 1, "a row that can't be retried");
        keyClick(Qt.Key_Delete);
        compare(dismissSelectedSpy.count, 1);
    }

    // A ledger's row offers Retry, and its files with Reveal; the files' list is asked for by the window, not here.
    function test_a_ledger_lists_its_files_with_reveal_and_offers_retry() {
        const p = panel();
        const list = findChild(p.contentItem, "inboxList");
        tryVerify(() => list.itemAtIndex(2) !== null);
        verify(!findChild(p.contentItem, "inboxRetry").visible);
        mouseClick(list.itemAtIndex(2));
        compare(p.selectedPass, 0);
        verify(findChild(p.contentItem, "inboxLedger").visible);
        verify(findChild(p.contentItem, "inboxRetry").visible);
        verify(!findChild(p.contentItem, "inboxShowFiles").visible);
        // The files' list is laid out once it shows.
        tryVerify(() => findChild(p.contentItem, "inboxReveal0") !== null && findChild(p.contentItem, "inboxReveal0").width > 0);
        waitForRendering(p.contentItem);
        mouseClick(findChild(p.contentItem, "inboxReveal0"));
        compare(revealSpy.count, 1);
        compare(revealSpy.signalArguments[0][0], 7);
        mouseClick(findChild(p.contentItem, "inboxRetry"));
        compare(retrySelectedSpy.count, 1);
    }

    // The files past the fixture's first are removed after each test (the fixture's `files` is shared).
    function cleanup() {
        while (files.count > 1)
            files.remove(1);
    }

    // F31: the failed files are one Tab stop. Its Reveal buttons are not stops; Up and Down move its current row, and
    // Enter or Space reveals that row's file.
    function test_the_failed_files_are_one_tab_stop_and_the_keys_reveal_the_current_one() {
        for (const [index, id] of [[1, 8], [2, 9]])
            files.append({
                name: id + ".jpg",
                folder: "D:/photos",
                error: "not a JPEG",
                fileId: id,
                firstSeen: 1762790200,
                isNew: false,
                retried: false,
                root: "",
                reason: "",
                isFolder: false
            });
        const p = panel();
        const list = findChild(p.contentItem, "inboxList");
        tryVerify(() => list.itemAtIndex(2) !== null);
        mouseClick(list.itemAtIndex(2));
        const fl = findChild(p.contentItem, "inboxFiles");
        tryVerify(() => fl.visible && fl.count === 3);
        verify(fl.activeFocusOnTab, "the files list is a Tab stop");
        compare(findChild(p.contentItem, "inboxReveal1").focusPolicy, Qt.NoFocus, "a Reveal button is not a Tab stop");
        compare(findChild(p.contentItem, "inboxReveal2").focusPolicy, Qt.NoFocus);
        fl.forceActiveFocus();
        tryVerify(() => fl.activeFocus);
        compare(fl.currentIndex, 0);
        keyClick(Qt.Key_Down);
        compare(fl.currentIndex, 1);
        keyClick(Qt.Key_Down);
        keyClick(Qt.Key_Down);
        compare(fl.currentIndex, 2, "the last file stays current");
        keyClick(Qt.Key_Return);
        compare(revealSpy.count, 1);
        compare(revealSpy.signalArguments[0][0], 9);
        keyClick(Qt.Key_Up);
        keyClick(Qt.Key_Space);
        compare(revealSpy.count, 2);
        compare(revealSpy.signalArguments[1][0], 8);
        verify(fl.activeFocus, "the keys stay on the list");
    }

    // A click on Dismiss is taken once per double-click time: the next notice takes the selection, so the second click of a
    // double click would dismiss it too (F09's Dismiss, F44's rule for clicks).
    function test_a_double_click_on_dismiss_dismisses_one() {
        const p = panel();
        const list = findChild(p.contentItem, "inboxList");
        tryVerify(() => list.itemAtIndex(0) !== null);
        mouseClick(list.itemAtIndex(0));
        const dismiss = findChild(p.contentItem, "inboxDismiss");
        mouseClick(dismiss);
        mouseClick(dismiss);
        compare(dismissSelectedSpy.count, 1, "the second click within the double-click time is not taken");
        wait(Application.styleHints.mouseDoubleClickInterval + 50);
        mouseClick(dismiss);
        compare(dismissSelectedSpy.count, 2, "a click after the interval is taken");
    }

    // Ctrl+C copies the selected part of the details when there is one, else the whole notice; the list keeps the keys.
    function test_ctrl_c_copies_the_selected_part_of_the_details_else_the_notice() {
        const p = panel();
        const list = findChild(p.contentItem, "inboxList");
        tryVerify(() => list.itemAtIndex(0) !== null);
        mouseClick(list.itemAtIndex(0));
        const details = findChild(p.contentItem, "inboxDetails");
        verify(details.visible);
        list.forceActiveFocus();
        tryVerify(() => list.activeFocus);
        details.select(0, 4);
        keyClick(Qt.Key_C, Qt.ControlModifier);
        compare(copySpy.count, 0, "the selected part goes to the clipboard, not the notice");
        details.deselect();
        keyClick(Qt.Key_C, Qt.ControlModifier);
        compare(copySpy.count, 1, "no selection: the whole notice is copied");
        verify(list.activeFocus, "the list keeps the keys");
    }

    // "Loading" shows until the ledger's list is delivered, and an error when its read fails.
    function test_a_ledgers_list_says_it_is_loading_and_why_it_failed() {
        const p = panel();
        const list = findChild(p.contentItem, "inboxList");
        tryVerify(() => list.itemAtIndex(2) !== null);
        mouseClick(list.itemAtIndex(2));
        verify(!findChild(p.contentItem, "inboxLoading").visible);
        p.failedLoading = true;
        verify(findChild(p.contentItem, "inboxLoading").visible);
        p.failedLoading = false;
        p.failedError = "database is locked";
        const error = findChild(p.contentItem, "inboxFilesError");
        verify(error.visible);
        // The read's error, worded (the stub of Words answers with the id and the value it was given).
        compare(error.text, "ui-inbox-unreadable:database is locked");
    }

    function test_an_expanded_row_is_shown_when_it_opens() {
        const p = panel();
        p.expandRow = 2;
        compare(p.selected, 2);
        verify(p.detailsOpen);
        // The row tells its pass once its delegate is made.
        tryCompare(p, "selectedPass", 0);
    }

    // The expansion is once per opening (B7): a panel closed while its row is still held is spent by the closing, and the row
    // opens again when the panel is shown again.
    function test_a_held_row_opens_again_when_the_panel_is_shown_again() {
        const p = panel();
        p.expandRow = 2;
        compare(p.selected, 2);
        tryVerify(() => p.expanded, 2000, "the held row is expanded in this opening");
        p.shown = false;
        tryVerify(() => !p.expanded, 2000, "closing the panel spends the expansion");
        p.detailsOpen = false;
        p.selected = -1;
        p.shown = true;
        compare(p.selected, 2, "the held row opens again when the panel is shown again");
        verify(p.detailsOpen);
        tryVerify(() => p.expanded, 2000);
    }

    // The entry to expand is not listed yet: nothing opens; when it appears (the page finds its row then), it opens.
    function test_an_entry_to_expand_opens_when_it_appears() {
        const p = panel();
        p.expandRow = -1;
        compare(p.selected, -1);
        entries.append({
            title: "Files couldn't be imported",
            body: "1 new, 0 earlier",
            source: "Import",
            level: 1,
            updated: 1762790100,
            count: 1,
            read: false,
            pass: 2,
            canRetry: false,
            canShowFiles: true,
            key: "ledger:import",
            sinceDismissed: "",
            serial: 9
        });
        p.expandRow = 3;
        compare(p.selected, 3);
        tryCompare(p, "selectedPass", 2);
        verify(findChild(p.contentItem, "inboxShowFiles").visible);
    }
}
