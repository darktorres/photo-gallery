// The folder tree's keys, decided by the page (GalleryPage: the model answers, the tree is moved): Right opens a closed folder or
// goes to its first child, Left closes an open folder or goes to the folder it is in; closing a folder that holds the keys moves
// them to it; the keys stay on their folder when a folder above it opens. The page is the real one, composed with the harness
// stubs (the model is the stub FolderModel, found by its objectName). Run by `just qmltest`.
import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Window
import QtTest
import pg.gallery.app

TestCase {
    id: tc
    name: "FolderKeys"
    // The window's focus for WindowFocus (the page's focus guard reads it, as Main.qml gives it).
    WindowFocusBinding {}
    visible: true
    when: windowShown
    width: 900
    height: 700

    ApplicationWindow {
        id: win
        width: 900
        height: 700
        visible: true
        title: "FolderKeys test"

        GalleryPage {
            id: page
            anchors.fill: parent
            window: win
            windowActive: true
            pixelRatio: 1
        }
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

    // The page's folder model and tree, once the page is ready, with the sample tree closed and the keys on "All".
    function setup() {
        win.requestActivate();
        tryVerify(() => win.active, 5000, "the test window is active");
        tryVerify(() => page.ready, 5000, "the stub shell completes startup");
        const model = findChild(page, "folderModel");
        verify(model !== null, "the page's folder model exists");
        model.setTree(sampleTree());
        const tree = findChild(page, "folderTree");
        verify(tree !== null, "the page's folder tree exists");
        tryVerify(() => tree.count === 3, 2000, "the tree shows its three top rows");
        tree.forceActiveFocus();
        tryVerify(() => tree.activeFocus, 2000, "the tree has the keys");
        // The page keeps the keys on their folder (by its key) when the rows change, so the folder the last test left them on
        // is still held: Home takes them to the top row, as a user does.
        keyClick(Qt.Key_Home);
        compare(tree.currentIndex, 0, "Home takes the keys to the top row");
        return {
            model: model,
            tree: tree
        };
    }

    function test_right_opens_a_folder_then_goes_to_its_first_child_and_left_goes_back() {
        const s = setup();
        keyClick(Qt.Key_Down);
        // photos opens: its two children show, and the keys stay on photos.
        keyClick(Qt.Key_Right);
        compare(s.model.count, 5);
        compare(s.tree.currentIndex, 1, "the keys stay on the folder they opened");
        // Right again goes to its first child.
        keyClick(Qt.Key_Right);
        compare(s.tree.currentIndex, 2);
        // Left on a leaf goes to the folder it is in.
        keyClick(Qt.Key_Left);
        compare(s.tree.currentIndex, 1);
        // Left on an open folder closes it.
        keyClick(Qt.Key_Left);
        compare(s.model.count, 3);
        compare(s.tree.currentIndex, 1);
        // Right on a closed folder with a child opens it.
        keyClick(Qt.Key_Down);
        keyClick(Qt.Key_Right);
        compare(s.model.count, 4, "archive opens its one child");
        compare(s.tree.currentIndex, 2);
    }

    function test_closing_a_folder_that_holds_the_keys_moves_them_to_the_folder() {
        const s = setup();
        // photos opens by its arrow (the page's toggle), and the keys go to 2021.
        page.treeToggle(1);
        s.tree.setKeyRow(3);
        // 2021 is the keys' row; closing photos takes them to photos.
        page.treeToggle(1);
        compare(s.model.count, 3);
        compare(s.tree.currentIndex, 1, "the keys went to photos");
        // Closing a folder that does not hold the keys leaves them on their own folder, whichever row it is now.
        page.treeToggle(1);
        compare(s.model.count, 5);
        s.tree.setKeyRow(4);
        page.treeToggle(1);
        compare(s.model.count, 3);
        compare(s.tree.currentIndex, 2, "archive is row 2 once photos is closed");
        compare(s.model.keyOfRow(s.tree.currentIndex), "ar");
    }

    function test_the_keys_stay_on_their_folder_when_a_folder_above_opens() {
        const s = setup();
        s.tree.setKeyRow(2);
        compare(s.model.keyOfRow(s.tree.currentIndex), "ar");
        // photos opens above archive: archive is now row 4, and the keys go with it.
        s.model.toggle(1);
        compare(s.model.count, 5);
        compare(s.tree.currentIndex, 4);
        compare(s.model.keyOfRow(s.tree.currentIndex), "ar");
    }
}
