// The library's folders (LibraryPanel.qml): the folders' list has the keys when the panel opens; Up and Down move its current row
// and the view follows it; Tab goes from the list to the current row's Rescan and Remove, and no other row's buttons are reached
// (F43); a click on a row makes it current; Rescan and Remove ask for the row they are on. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "LibraryPanel"
    // Items created under a non-visible TestCase are not visible, so no key reaches them (see tst_wheellistview).
    visible: true
    when: windowShown
    width: 1000
    height: 800

    Component {
        id: panelC
        LibraryPanel {
            width: tc.width
            height: tc.height
            shown: true
            roots: ["D:/photos", "D:/archive", "E:/scans"]
            keptRemovals: []
            removingRemovals: []
            hasRemovals: false
            hasRoots: true
            writeBack: false
            detectBorders: true
            detectDuplicates: true
            thumbCache: true
            yandexMarkCount: 0
        }
    }

    SignalSpy {
        id: rescanSpy
        signalName: "rescanRootRequested"
    }
    SignalSpy {
        id: removeSpy
        signalName: "removeRequested"
    }

    function panel() {
        const p = createTemporaryObject(panelC, tc);
        verify(p !== null);
        rescanSpy.target = p;
        removeSpy.target = p;
        rescanSpy.clear();
        removeSpy.clear();
        tryVerify(() => findChild(p, "rootList").activeFocus, 3000, "the folders' list has the keys when the panel opens");
        return p;
    }

    function rowButton(list, row, name) {
        return findChild(list.itemAtIndex(row), name);
    }

    function test_the_list_has_the_keys_when_it_opens() {
        const p = panel();
        const list = findChild(p, "rootList");
        verify(list.activeFocusOnTab, "the list is a Tab stop");
        compare(list.currentIndex, 0);
    }

    // Tab from the list goes to the current row's Rescan, then its Remove, and then leaves the row. No other row's buttons are reached.
    function test_tab_goes_to_the_current_rows_buttons_only() {
        const p = panel();
        const list = findChild(p, "rootList");
        tryVerify(() => list.itemAtIndex(2) !== null);
        keyClick(Qt.Key_Down);
        compare(list.currentIndex, 1);
        verify(list.activeFocus, "Up and Down keep the keys on the list");
        keyClick(Qt.Key_Tab);
        tryVerify(() => rowButton(list, 1, "rescanRoot").activeFocus, 2000, "Tab goes on to the current row's Rescan");
        keyClick(Qt.Key_Tab);
        tryVerify(() => rowButton(list, 1, "removeRoot").activeFocus, 2000, "and then to its Remove");
        keyClick(Qt.Key_Tab);
        verify(!rowButton(list, 1, "removeRoot").activeFocus, "Tab from Remove leaves the row");
        verify(!rowButton(list, 0, "rescanRoot").activeFocus && !rowButton(list, 2, "rescanRoot").activeFocus,
            "no other row's button has the focus");
    }

    // An arrow pressed on a row's button gives the keys to the list, and the row moves; Tab from the list then goes to the new row.
    function test_an_arrow_on_a_row_button_takes_the_keys_back_to_the_list() {
        const p = panel();
        const list = findChild(p, "rootList");
        tryVerify(() => list.itemAtIndex(2) !== null);
        keyClick(Qt.Key_Down);
        rowButton(list, 1, "rescanRoot").forceActiveFocus();
        tryVerify(() => rowButton(list, 1, "rescanRoot").activeFocus);
        keyClick(Qt.Key_Down);
        compare(list.currentIndex, 2);
        verify(list.activeFocus, "the list has the keys after the arrow");
        tryVerify(() => rowButton(list, 1, "rescanRoot").focusPolicy === Qt.NoFocus, 2000, "the row left behind lets go of Tab");
        keyClick(Qt.Key_Tab);
        tryVerify(() => rowButton(list, 2, "rescanRoot").activeFocus, 2000, "Tab goes to the new current row, not the one left behind");
    }

    // F38: a change of the folders keeps the rows of the folders that stay (the same delegates, in their new places); only the
    // folders added and removed make rows.
    function test_a_change_of_folders_keeps_the_rows_that_stay() {
        const p = panel();
        const list = findChild(p, "rootList");
        tryVerify(() => list.itemAtIndex(2) !== null);
        const archive = list.itemAtIndex(1);
        const scans = list.itemAtIndex(2);
        p.roots = ["G:/new", "D:/photos", "D:/archive", "E:/scans"];
        tryVerify(() => list.count === 4);
        tryVerify(() => list.itemAtIndex(2) === archive, 2000, "the archive's row is the same row, moved down by the new folder");
        verify(list.itemAtIndex(3) === scans, "the scans' row is the same row too");
        compare(list.itemAtIndex(0).path, "G:/new");
        p.roots = ["D:/photos", "E:/scans"];
        tryVerify(() => list.count === 2);
        tryVerify(() => list.itemAtIndex(1) === scans, 2000, "the scans' row stays when the archive goes");
        compare(rowButton(list, 1, "rescanRoot") !== null, true);
    }

    // The removals' rows (plan 5.3.4): a removal that stays keeps its row when another is added above it, as the folders do.
    function test_a_removal_that_stays_keeps_its_row() {
        const p = panel();
        p.hasRemovals = true;
        p.keptRemovals = ["D:/old", "D:/kept"];
        const kept = findChild(p, "keptRemovals");
        tryVerify(() => kept.count === 2);
        const stays = kept.itemAt(1);
        compare(stays.path, "D:/kept");
        p.keptRemovals = ["D:/new", "D:/old", "D:/kept"];
        tryVerify(() => kept.count === 3);
        tryVerify(() => kept.itemAt(2) === stays, 2000, "the removal that stays is the same row, moved down");
        compare(kept.itemAt(0).path, "D:/new");
        p.hasRemovals = false;
        p.keptRemovals = [];
    }

    // A click on a row makes it the current row and gives the list the keys.
    function test_a_click_on_a_row_makes_it_current_and_takes_the_keys() {
        const p = panel();
        const list = findChild(p, "rootList");
        tryVerify(() => list.itemAtIndex(2) !== null);
        mouseClick(list.itemAtIndex(2));
        compare(list.currentIndex, 2);
        verify(list.activeFocus);
    }

    // Rescan and Remove ask for the row they are on.
    function test_rescan_and_remove_ask_for_their_row() {
        const p = panel();
        const list = findChild(p, "rootList");
        tryVerify(() => list.itemAtIndex(1) !== null);
        mouseClick(rowButton(list, 1, "rescanRoot"));
        compare(rescanSpy.count, 1);
        compare(rescanSpy.signalArguments[0][0], 1);
        mouseClick(rowButton(list, 2, "removeRoot"));
        compare(removeSpy.count, 1);
        compare(removeSpy.signalArguments[0][0], 2);
    }
}
