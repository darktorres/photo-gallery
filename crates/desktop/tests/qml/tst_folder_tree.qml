// The folder tree (FolderTree.qml, the view) and its keys: one Tab stop; Up, Down, Home and End move the keys' row; Right and
// Left are asked of the page (`expandKey`, `collapseKey`), which decides them (tst_folder_keys); Enter and Space list the row and
// keep the keys; a click lists it and gives them to the grid. The listed folder is highlighted, on its nearest shown folder when
// a collapsed one holds it; moving up under the pinned rows shows the row below them. The model is the stub
// (tests/qml/stubs/pg/gallery/library/FolderModel.qml), which opens and closes its folders as the desktop does. Run by
// `just qmltest`.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.library

TestCase {
    id: tc
    name: "FolderTree"
    // Items created under a non-visible TestCase are not visible, so no key reaches them (see tst_wheellistview).
    visible: true
    when: windowShown
    width: 400
    height: 300

    FolderModel {
        id: folders
    }

    FolderTree {
        id: tree
        objectName: "tree"
        width: 300
        height: 260
        folders: folders
        failed: folders.failed
        listedRow: -1
        pinnedRows: folders.pinnedRows(tree.topRow)
        pinnedNames: folders.pinnedNames(tree.topRow)
    }

    SignalSpy {
        id: openedSpy
        target: tree
        signalName: "folderOpened"
    }
    SignalSpy {
        id: expandSpy
        target: tree
        signalName: "expandKey"
    }
    SignalSpy {
        id: collapseSpy
        target: tree
        signalName: "collapseKey"
    }
    SignalSpy {
        id: keysSpy
        target: tree
        signalName: "keysMoved"
    }

    // "All", then two folders with children (photos, archive) and a leaf under archive: photos' children are 2020 and 2021.
    function sampleTree() {
        return [
            {
                key: "a",
                name: "",
                kind: 0,
                depth: 0,
                parent: ""
            },
            {
                key: "p",
                name: "photos",
                kind: 2,
                depth: 0,
                parent: ""
            },
            {
                key: "p20",
                name: "2020",
                kind: 2,
                depth: 1,
                parent: "p"
            },
            {
                key: "p21",
                name: "2021",
                kind: 2,
                depth: 1,
                parent: "p"
            },
            {
                key: "ar",
                name: "archive",
                kind: 2,
                depth: 0,
                parent: ""
            },
            {
                key: "ar1",
                name: "old",
                kind: 2,
                depth: 1,
                parent: "ar"
            },
            {
                key: "ar1x",
                name: "deep",
                kind: 2,
                depth: 2,
                parent: "ar1"
            }
        ];
    }

    // "All", then photos with thirty children, then archive: enough rows to scroll.
    function longTree() {
        const nodes = [
            {
                key: "a",
                name: "",
                kind: 0,
                depth: 0,
                parent: ""
            },
            {
                key: "p",
                name: "photos",
                kind: 2,
                depth: 0,
                parent: ""
            }
        ];
        for (let i = 0; i < 30; i++)
            nodes.push({
                key: "c" + i,
                name: "child " + i,
                kind: 2,
                depth: 1,
                parent: "p"
            });
        nodes.push({
            key: "ar",
            name: "archive",
            kind: 2,
            depth: 0,
            parent: ""
        });
        return nodes;
    }

    // The tree shows `nodes` closed, with the keys on "All" and nothing listed.
    function reset(nodes) {
        folders.setTree(nodes ?? sampleTree());
        folders.listed = "";
        tree.setKeyRow(0);
        tree.listedRow = folders.listedRow();
        openedSpy.clear();
        expandSpy.clear();
        collapseSpy.clear();
        keysSpy.clear();
    }

    // The keys are the tree's: the active focus item is the tree or one of its rows (the view gives its current row the
    // active focus, and the key events reach the tree through it).
    function treeHasKeys() {
        let f = tc.Window.window.activeFocusItem;
        while (f) {
            if (f === tree)
                return true;
            f = f.parent;
        }
        return false;
    }

    function test_the_tree_is_one_tab_stop_and_the_keys_move_its_row() {
        reset();
        verify(tree.activeFocusOnTab, "the tree is a Tab stop");
        tree.forceActiveFocus();
        tryVerify(() => treeHasKeys(), 2000, "the tree has the keys");
        compare(tree.currentIndex, 0);
        keyClick(Qt.Key_Down);
        compare(tree.currentIndex, 1);
        keyClick(Qt.Key_End);
        compare(tree.currentIndex, 2, "End is the last row");
        keyClick(Qt.Key_Home);
        compare(tree.currentIndex, 0);
        keyClick(Qt.Key_Up);
        compare(tree.currentIndex, 0, "Up stops at the first row");
    }

    // Right and Left are the page's: the tree says which row they were pressed on, and keeps the keys where they are.
    function test_right_and_left_are_asked_of_the_page_on_the_keys_row() {
        reset();
        tree.forceActiveFocus();
        keyClick(Qt.Key_Down);
        keyClick(Qt.Key_Right);
        compare(expandSpy.count, 1);
        compare(expandSpy.signalArguments[0][0], 1, "Right is asked on the keys' row");
        compare(tree.currentIndex, 1, "the tree itself does not move the keys for Right");
        keyClick(Qt.Key_Left);
        compare(collapseSpy.count, 1);
        compare(collapseSpy.signalArguments[0][0], 1, "Left is asked on the keys' row");
        compare(folders.count, 3, "the tree does not open or close a folder itself");
    }

    function test_enter_lists_the_row_and_keeps_the_keys_and_a_click_gives_them_away() {
        reset();
        tree.forceActiveFocus();
        keyClick(Qt.Key_Down);
        keyClick(Qt.Key_Return);
        compare(openedSpy.count, 1);
        compare(openedSpy.signalArguments[0][0], 1);
        compare(openedSpy.signalArguments[0][1], true, "Enter keeps the keys in the tree");
        keyClick(Qt.Key_Space);
        compare(openedSpy.count, 2);
        compare(openedSpy.signalArguments[1][1], true, "Space keeps the keys in the tree too");
        tryVerify(() => tree.itemAtIndex(2) !== null);
        mouseClick(tree.itemAtIndex(2), 100, 13);
        compare(openedSpy.count, 3);
        compare(openedSpy.signalArguments[2][0], 2);
        compare(openedSpy.signalArguments[2][1], false, "a click gives the keys to the grid");
        compare(tree.currentIndex, 2, "the click moved the keys to the row");
    }

    function test_the_listed_folder_is_highlighted_on_its_nearest_shown_folder_above() {
        reset();
        // 2021 is under photos, which is closed: the highlight is on photos.
        folders.listed = "p21";
        tree.listedRow = folders.listedRow();
        compare(tree.listedRow, 1);
        tryVerify(() => tree.itemAtIndex(1) !== null);
        verify(tree.itemAtIndex(1).highlighted, "photos is highlighted");
        // Open photos: 2021 has its own row, and that row is highlighted.
        folders.toggle(1);
        tree.listedRow = folders.listedRow();
        compare(tree.listedRow, 3);
        tryVerify(() => tree.itemAtIndex(3) !== null);
        verify(tree.itemAtIndex(3).highlighted, "2021 is highlighted once shown");
        verify(!tree.itemAtIndex(1).highlighted, "photos is not highlighted any more");
    }

    // The tree's keys hold their row by the folder: the view says when the keys move, so the page can hold them.
    function test_moving_the_keys_says_so() {
        reset();
        tree.forceActiveFocus();
        keyClick(Qt.Key_Down);
        compare(keysSpy.count, 1, "the key move is said");
        compare(keysSpy.signalArguments[0][0], 1);
        tree.setKeyRow(2);
        compare(keysSpy.count, 2);
        compare(keysSpy.signalArguments[1][0], 2);
    }

    function test_moving_up_under_the_pinned_rows_shows_the_row_below_them() {
        reset(longTree());
        folders.toggle(1);
        tree.listedRow = folders.listedRow();
        compare(folders.count, 33);
        tree.forceActiveFocus();
        tree.setKeyRow(20);
        tree.positionViewAtIndex(20, ListView.Contain);
        tryVerify(() => tree.topRow >= 2, 2000, "the view's top row is one of photos' children");
        // Up three rows: each is shown below the pinned row (photos), not under it.
        for (let i = 0; i < 3; i++)
            keyClick(Qt.Key_Up);
        compare(tree.currentIndex, 17);
        tryVerify(() => tree.itemAtIndex(17) !== null);
        const item = tree.itemAtIndex(17);
        verify(item.y - tree.contentY >= tree.rowHeight * folders.pinnedRows(tree.topRow).length - 0.5, "the row is clear of the pinned rows");
        // The view goes back to the top, and the rows it was still creating below get finished here: a tree that shrinks under
        // them makes the view cancel rows it no longer has, and Qt warns about each.
        tree.positionViewAtBeginning();
        wait(200);
    }

    // A row is a tree item for a reader, named as it shows: the folder's name, and "All" and the drive roots by their words
    // (plan 5.9).
    function test_a_row_is_a_named_tree_item() {
        reset();
        const photos = tree.itemAtIndex(1);
        verify(photos !== null, "the photos row is shown");
        compare(photos.Accessible.role, Accessible.TreeItem);
        compare(photos.Accessible.name, "photos");
        verify(tree.itemAtIndex(0).Accessible.name !== "", "the All row has a name");
    }
}
