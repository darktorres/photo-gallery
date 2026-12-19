// ModalPanel's own press rule (plan 2.2, F19): a press outside the text entry that has the keys gives them to the panel's home,
// as the page's rule does for the grid. A press inside the entry keeps them there. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "ModalPanelPress"
    // Items created under a non-visible TestCase are not visible, so no press reaches them.
    visible: true
    when: windowShown
    width: 900
    height: 700
    // The press rule reads the window's focus item, as Main.qml gives it (WindowFocus).
    WindowFocusBinding {}

    Component {
        id: panelC
        ModalPanel {
            width: tc.width
            height: tc.height
            shown: true
            // A press outside the content, on the scrim, would close the panel: the test presses on the content.
            scrimDismisses: false
            home: homeItem
            // The owner gives the keys to its home when the panel asks (ModalPanel's homeNeeded): the panel never focuses it itself.
            onHomeNeeded: homeItem.forceActiveFocus()
            Item {
                id: homeItem
                objectName: "home"
                x: 0
                y: 0
                width: 10
                height: 10
            }
            KeyField {
                objectName: "field"
                x: 100
                y: 100
                width: 200
            }
        }
    }

    function test_a_press_outside_a_field_in_a_panel_leaves_it_for_the_panel_home() {
        const p = createTemporaryObject(panelC, tc);
        verify(p !== null);
        tryVerify(() => p.visible, 2000, "the panel is open");
        const field = findChild(p.contentItem, "field");
        verify(field !== null, "the panel has its field");
        field.forceActiveFocus();
        tryVerify(() => field.activeFocus, 2000, "the field has the keys");
        // A press inside the entry keeps the keys there.
        mouseClick(field, 20, 10);
        wait(50);
        verify(field.activeFocus, "a press inside the field keeps the keys");
        // A press on an empty part of the panel gives them to its home.
        mouseClick(p.contentItem, 500, 500);
        tryVerify(() => findChild(p.contentItem, "home").activeFocus, 2000,
            "a press outside the field gives the keys to the panel's home");
    }
}
