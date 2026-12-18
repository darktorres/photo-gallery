// KeyButton (the window's one set of controls): Tab takes its keys, a click does not; Enter and Space press it once; a busy
// button ignores its presses and keeps the keys; any other key goes on to the layer.
import QtQuick
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "KeyButton"
    visible: true
    when: windowShown
    width: 400
    height: 300

    property int presses: 0
    property int escapes: 0

    FocusScope {
        id: layer
        width: 300
        height: 200
        Keys.onEscapePressed: tc.escapes++

        Rectangle {
            id: other
            objectName: "other"
            x: 200
            y: 0
            width: 40
            height: 40
            focus: true
        }

        Column {
            KeyButton {
                id: plain
                objectName: "plain"
                text: "P"
                onClicked: tc.presses++
            }
            KeyButton {
                id: busy
                objectName: "busy"
                text: "B"
                busy: true
                onClicked: tc.presses++
            }
        }
    }

    function init() {
        presses = 0;
        escapes = 0;
    }

    function test_enter_and_space_press_it_once_each() {
        plain.forceActiveFocus();
        tryVerify(() => plain.activeFocus, 2000, "the button takes the keys by Tab");
        keyClick(Qt.Key_Return);
        keyClick(Qt.Key_Space);
        keyClick(Qt.Key_Enter);
        compare(presses, 3, "each of Enter, Space and the keypad's Enter presses it once");
        verify(plain.activeFocus, "a press leaves the keys on the button");
    }

    function test_a_busy_button_ignores_its_presses_and_keeps_the_keys() {
        busy.forceActiveFocus();
        tryVerify(() => busy.activeFocus, 2000, "the busy button takes the keys");
        keyClick(Qt.Key_Space);
        keyClick(Qt.Key_Return);
        compare(presses, 0, "a busy button presses nothing");
        verify(busy.activeFocus, "a busy button keeps the keys: it is not disabled");
        verify(busy.enabled, "a busy button stays enabled");
    }

    function test_a_click_takes_no_keys() {
        other.forceActiveFocus();
        tryVerify(() => other.activeFocus, 2000, "the other item has the keys");
        mouseClick(plain);
        compare(presses, 1, "the click presses it");
        verify(other.activeFocus, "a click on a button leaves the keys where they were");
    }

    function test_other_keys_go_on_to_the_layer() {
        plain.forceActiveFocus();
        tryVerify(() => plain.activeFocus, 2000);
        keyClick(Qt.Key_Escape);
        compare(escapes, 1, "Escape is not the button's: it goes on to the layer");
        compare(presses, 0, "and presses nothing");
    }
}
