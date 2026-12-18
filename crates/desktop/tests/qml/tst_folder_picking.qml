// FolderPicking, the one folder pick each place declares (the add, the crop and the Yandex save): declared as GalleryPage
// declares it, inside the window's page, its dialog is a popup over the window, and it carries its purpose. Run by `just qmltest`.
import QtQuick
import QtTest
import QtQuick.Controls
import pg.gallery

TestCase {
    id: tc
    name: "FolderPicking"
    visible: true
    when: windowShown
    width: 800
    height: 700

    // The page the pick is declared in (GalleryPage), at the size of the window.
    Component {
        id: pageC
        Item {
            width: 800
            height: 700
            FolderPicking {
                id: picking
                purpose: FolderPicker.SaveCrops
            }
        }
    }

    // The dialog is a popup: it is drawn over the window (the overlay), not over the place it is declared in, and fills it.
    function test_the_dialog_is_a_popup_over_the_window() {
        const page = createTemporaryObject(pageC, tc);
        verify(page !== null);
        const dialog = page.children[0].dialogItem;
        verify(dialog.parent === Overlay.overlay, "the dialog's parent is the window's overlay");
        compare(dialog.width, Overlay.overlay.width);
        compare(dialog.height, Overlay.overlay.height);
    }

    function test_the_pick_carries_its_purpose() {
        const page = createTemporaryObject(pageC, tc);
        verify(page !== null);
        compare(page.children[0].purpose, FolderPicker.SaveCrops);
    }
}
