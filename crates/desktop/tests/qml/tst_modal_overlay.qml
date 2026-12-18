// A closed overlay is constructed with the page and must not take its keys.
import QtQuick
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "ModalOverlay"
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

    function test_a_hidden_overlay_does_not_take_focus_when_created() {
        pageHome.forceActiveFocus();
        tryVerify(() => pageHome.activeFocus);
        const overlay = createTemporaryObject(overlayC, tc);
        verify(overlay !== null);
        wait(0);
        verify(pageHome.activeFocus, "the hidden overlay must leave focus on the page");
    }

    Component {
        id: overlayC
        ModalOverlay {
            width: 200
            height: 150
            open: false
        }
    }
}
