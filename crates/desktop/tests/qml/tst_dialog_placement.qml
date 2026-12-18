// The confirmation dialogs of the window's page (RemoveFolderDialog, DiscardRemovalDialog, CutBordersDialog, DeleteViewDialog)
// open centred on the window's content, as a dialog should. Made here as the app makes them: in a page that a Loader makes in
// an ApplicationWindow once the app is open (OpeningView, GalleryPage), so a dialog is made before its page is in the window.
// The page is smaller than the window, so a dialog centred on the page would be seen. Run by `just qmltest`.
import QtQuick
import QtQuick.Controls
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "DialogPlacement"
    visible: true
    when: windowShown
    width: 800
    height: 600

    ApplicationWindow {
        id: win
        width: 900
        height: 700
        visible: true

        Loader {
            id: pageLoader
            width: 500
            height: 400
            active: false
            sourceComponent: Item {
                property alias removeDialog: removeItem
                property alias discardDialog: discardItem
                property alias cutDialog: cutItem
                property alias deleteViewDialog: deleteViewItem
                RemoveFolderDialog {
                    id: removeItem
                    folder: "D:/Photos"
                }
                DiscardRemovalDialog {
                    id: discardItem
                    folder: "D:/Photos"
                }
                CutBordersDialog {
                    id: cutItem
                    count: 3
                }
                DeleteViewDialog {
                    id: deleteViewItem
                }
            }
        }
    }

    function initTestCase() {
        pageLoader.active = true;
        verify(pageLoader.item !== null);
    }

    // The dialog is a popup over the window, the size of the window's content; its box is centred in it, to within a pixel.
    function verifyCentred(d) {
        compare(d.width, win.contentItem.width, "the popup covers the window's content");
        const box = d.dialogBox;
        verify(Math.abs(box.x - (d.width - box.width) / 2) < 1, "x is " + box.x + ", the window's centre is " + (d.width - box.width) / 2);
        verify(Math.abs(box.y - (d.height - box.height) / 2) < 1, "y is " + box.y + ", the window's centre is " + (d.height - box.height) / 2);
    }

    function verifyOpensCentred(d) {
        d.shown = true;
        tryVerify(() => d.opened);
        verifyCentred(d);
        d.shown = false;
    }

    function test_remove_folder_dialog_opens_centred() {
        verifyOpensCentred(pageLoader.item.removeDialog);
    }

    function test_discard_removal_dialog_opens_centred() {
        verifyOpensCentred(pageLoader.item.discardDialog);
    }

    function test_cut_borders_dialog_opens_centred() {
        verifyOpensCentred(pageLoader.item.cutDialog);
    }

    function test_delete_view_dialog_opens_centred() {
        verifyOpensCentred(pageLoader.item.deleteViewDialog);
    }
}
