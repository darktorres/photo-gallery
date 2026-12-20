// FolderPickerDialog (the app's own folder dialog, on the systems without the system's): it shows the folders and the
// folder it is in that its owner gives it, and reports each choice as its signal; its owner closes it. The
// choices themselves are the picker's (Rust); these tests check only what the dialog shows and reports. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "FolderPickerDialog"
    // Items created under a non-visible TestCase are not visible: the list would make no delegates.
    visible: true
    when: windowShown

    Component {
        id: dialogC
        FolderPickerDialog {
            width: 800
            height: 700
            shown: true
            names: ["Alpha", "Beta"]
            here: "C:\\Pics"
        }
    }

    // A signal spy, made per test by its target and signal name.
    Component {
        id: spyC
        SignalSpy {}
    }

    // The first item under `item` with this objectName, or null.
    function find(item, name) {
        if (!item)
            return null;
        if (item.objectName === name)
            return item;
        const kids = (item.children || []).concat(item.contentItem ? [item.contentItem] : []);
        for (const kid of kids) {
            const found = find(kid, name);
            if (found)
                return found;
        }
        return null;
    }

    // The dialog as the test needs it: shown, laid out, with its listing made.
    function shown() {
        const d = createTemporaryObject(dialogC, tc);
        waitForRendering(d.contentItem);
        return d;
    }

    function test_the_folder_it_is_in_and_its_folders_are_shown() {
        const d = shown();
        compare(find(d, "here").text, "C:\\Pics");
        const list = find(d, "folders");
        compare(list.count, 2);
        compare(find(list.itemAtIndex(0), "open").text, "Alpha");
        compare(find(list.itemAtIndex(1), "open").text, "Beta");
    }

    // The dialog reports each choice and leaves it open: its owner clears `shown` (FolderPicking does).
    function test_choosing_here_reports_it() {
        const d = shown();
        const chosen = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "chooseHere"
        });
        mouseClick(find(d, "chooseHere"));
        compare(chosen.count, 1);
        compare(d.shown, true, "the owner closes it");
    }

    function test_a_folder_opens_by_its_row_and_stays_open() {
        const d = shown();
        const opened = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "openRow"
        });
        mouseClick(find(find(d, "folders").itemAtIndex(1), "open"));
        compare(opened.count, 1);
        compare(opened.signalArguments[0][0], 1, "the row that was clicked");
        compare(d.shown, true, "opening a folder does not close the dialog");
    }

    function test_choose_on_a_row_reports_that_row() {
        const d = shown();
        const chosen = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "chooseRow"
        });
        mouseClick(find(find(d, "folders").itemAtIndex(0), "choose"));
        compare(chosen.count, 1);
        compare(chosen.signalArguments[0][0], 0);
        compare(d.shown, true, "the owner closes it");
    }

    function test_up_goes_up_and_cancel_is_no_choice() {
        const d = shown();
        const up = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "goUp"
        });
        const cancelled = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "cancelled"
        });
        const chosen = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "chooseHere"
        });
        mouseClick(find(d, "up"));
        compare(up.count, 1);
        compare(d.shown, true, "going up does not close the dialog");
        mouseClick(find(d, "cancel"));
        compare(cancelled.count, 1);
        compare(chosen.count, 0, "a cancel is no choice");
        compare(d.shown, true, "the owner closes it");
    }

    function test_dismissing_the_dialog_is_a_cancel() {
        const d = shown();
        const cancelled = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "cancelled"
        });
        d.dismissed();
        compare(cancelled.count, 1);
        compare(d.shown, true, "the owner closes it");
    }

    // The list has the keys when the window's focus is inside it (its current row's delegate holds them, under the list).
    function onList(d) {
        const list = find(d, "folders");
        let f = tc.Window.window.activeFocusItem;
        while (f) {
            if (f === list)
                return true;
            f = f.parent;
        }
        return false;
    }

    // The list takes the keys when the dialog opens, on its first row; Down and Up move the row (clamped to the listing),
    // and Enter opens the row, once.
    function test_the_keys_move_the_row_and_enter_opens_it() {
        const d = shown();
        const list = find(d, "folders");
        tryVerify(() => onList(d), 2000, "the list has the keys when the dialog opens");
        compare(list.currentIndex, 0);
        const opened = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "openRow"
        });
        keyClick(Qt.Key_Down);
        compare(list.currentIndex, 1);
        keyClick(Qt.Key_Down);
        compare(list.currentIndex, 1, "Down stops at the last row");
        keyClick(Qt.Key_Up);
        compare(list.currentIndex, 0);
        keyClick(Qt.Key_Down);
        keyClick(Qt.Key_Return);
        compare(opened.count, 1);
        compare(opened.signalArguments[0][0], 1, "the row that had the keys");
        compare(d.shown, true, "opening a folder does not close the dialog");
    }

    // Tab goes from the list to Cancel, the first of the two buttons (plan 5); the rows' own buttons are not Tab stops. Choose
    // this folder, the primary, is the next stop.
    function test_tab_goes_to_cancel_and_the_rows_buttons_are_not_tab_stops() {
        const d = shown();
        tryVerify(() => onList(d), 2000);
        const row = find(d, "folders").itemAtIndex(0);
        compare(find(row, "choose").focusPolicy, Qt.NoFocus);
        compare(find(row, "open").focusPolicy, Qt.NoFocus);
        keyClick(Qt.Key_Tab);
        tryVerify(() => find(d, "cancel").activeFocus, 2000, "Tab goes to Cancel");
        keyClick(Qt.Key_Tab);
        tryVerify(() => find(d, "chooseHere").activeFocus, 2000, "and then to Choose this folder");
    }

    function test_backspace_goes_up() {
        const d = shown();
        tryVerify(() => onList(d), 2000);
        const up = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "goUp"
        });
        keyClick(Qt.Key_Backspace);
        compare(up.count, 1);
        compare(d.shown, true, "going up does not close the dialog");
    }

    // Going up puts the keys on the folder it came from: the owner sets the focus row before the listing, and the list shows
    // that row as current, with the keys.
    function test_going_up_puts_the_keys_on_the_folder_it_came_from() {
        const d = shown();
        d.focusRow = 1;
        d.names = ["Gamma", "Delta", "Epsilon"];
        const list = find(d, "folders");
        compare(list.count, 3);
        tryCompare(list, "currentIndex", 1);
        tryVerify(() => onList(d), 2000);
    }

    // A listing with no focus row (a folder entered) puts the keys on its first row.
    function test_a_listing_without_a_focus_row_puts_the_keys_on_the_first() {
        const d = shown();
        d.focusRow = -1;
        d.names = ["Gamma"];
        tryCompare(find(d, "folders"), "currentIndex", 0);
    }
}
