// FolderPicking, the one folder pick each place declares (the add, the crop and the Yandex save): declared as Main declares it,
// inside the window's page, its dialog fills that page and sits above it, and it carries its purpose. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "FolderPicking"
    visible: true
    when: windowShown
    width: 800
    height: 700

    // The page the pick is declared in (Main's window content), at the size of the window.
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

    function test_the_dialog_fills_the_page_it_is_declared_in() {
        const page = createTemporaryObject(pageC, tc);
        verify(page !== null);
        const picking = page.children[0];
        compare(picking.dialogItem.width, page.width);
        compare(picking.dialogItem.height, page.height);
    }

    function test_the_dialog_sits_above_the_page() {
        const page = createTemporaryObject(pageC, tc);
        verify(page !== null);
        verify(page.children[0].dialogItem.z > 0);
    }

    function test_the_pick_carries_its_purpose() {
        const page = createTemporaryObject(pageC, tc);
        verify(page !== null);
        compare(page.children[0].purpose, FolderPicker.SaveCrops);
    }
}
