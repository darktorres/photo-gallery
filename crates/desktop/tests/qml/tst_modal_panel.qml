// A panel over the window (ModalPanel, plan 3.1): a closed panel takes no keys; opening gives them to its home (or its content);
// Escape asks to dismiss; closing gives them back to what had them before (Qt's popup does it).
import QtQuick
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "ModalPanel"
    visible: true
    when: windowShown
    width: 400
    height: 300

    Rectangle {
        id: pageHome
        objectName: "pageHome"
        width: 100
        height: 100
        focus: true
    }

    SignalSpy {
        id: dismissedSpy
        signalName: "dismissed"
    }

    Component {
        id: panelC
        ModalPanel {
            shown: false
            Rectangle {
                id: listItem
                objectName: "listItem"
                width: 100
                height: 50
                focus: true
            }
        }
    }

    function test_a_hidden_panel_does_not_take_focus_when_created() {
        pageHome.forceActiveFocus();
        tryVerify(() => pageHome.activeFocus);
        const panel = createTemporaryObject(panelC, tc);
        verify(panel !== null);
        wait(0);
        verify(pageHome.activeFocus, "a closed panel must leave the keys on the page");
    }

    function test_opening_gives_the_keys_to_the_content_and_escape_asks_to_dismiss() {
        pageHome.forceActiveFocus();
        tryVerify(() => pageHome.activeFocus);
        const panel = createTemporaryObject(panelC, tc);
        verify(panel !== null);
        dismissedSpy.target = panel;
        dismissedSpy.clear();
        panel.shown = true;
        tryVerify(() => panel.visible, 2000, "the panel opens when shown");
        tryVerify(() => panel.contentItem.activeFocus || findChild(panel, "listItem").activeFocus, 2000,
            "the keys go into the panel");
        keyClick(Qt.Key_Escape);
        compare(dismissedSpy.count, 1, "Escape asks the owner to dismiss the panel");
        panel.shown = false;
        tryVerify(() => pageHome.activeFocus, 2000, "closing gives the keys back to the page");
    }
}
