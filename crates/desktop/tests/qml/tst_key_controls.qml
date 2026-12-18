// The drop-down, the field and the number box of the window's one set of controls (plan 2.1, D1): the list of a drop-down takes
// the keys when it opens and gives them back when it closes; Escape in a field or a number box puts back the text that is not
// applied, and then leaves the keys to the layer.
import QtQuick
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "KeyControls"
    visible: true
    when: windowShown
    width: 400
    height: 300

    property int escapes: 0

    Rectangle {
        id: home
        objectName: "home"
        x: 300
        y: 0
        width: 20
        height: 20
        focus: true
    }

    KeyDropDown {
        id: combo
        x: 0
        y: 0
        width: 120
        model: ["first", "second"]
    }

    FocusScope {
        id: layer
        x: 0
        y: 100
        width: 380
        height: 180
        Keys.onEscapePressed: tc.escapes++

        KeyField {
            id: field
            width: 160
            text: "applied"
            property string applied: "applied"
            onReverting: text = applied
        }

        KeyNumberBox {
            id: box
            y: 40
            from: 0
            to: 100
            value: 5
        }
    }

    function init() {
        escapes = 0;
        home.forceActiveFocus();
        tryVerify(() => home.activeFocus, 2000, "the page's item has the keys");
    }

    function test_the_list_takes_the_keys_when_it_opens_and_gives_them_back() {
        combo.popup.open();
        tryVerify(() => combo.popup.contentItem.activeFocus, 2000, "the open list has the keys");
        verify(!home.activeFocus, "the item behind the list lost the keys");
        combo.popup.close();
        tryVerify(() => home.activeFocus, 2000, "closing the list gives the keys back where they were");
    }

    function test_escape_puts_back_the_unapplied_text_then_leaves_the_field() {
        field.forceActiveFocus();
        tryVerify(() => field.activeFocus, 2000, "the field takes the keys by a click or Tab");
        field.text = "typed";
        keyClick(Qt.Key_Escape);
        compare(field.text, "applied", "Escape puts the applied text back first");
        compare(escapes, 1, "then Escape goes on to the layer");
    }

    function test_escape_puts_back_the_typed_number_then_leaves_the_box() {
        box.forceActiveFocus();
        tryVerify(() => box.activeFocus, 2000, "the box takes the keys");
        box.contentItem.text = "9";
        keyClick(Qt.Key_Escape);
        compare(box.contentItem.text, "5", "Escape shows the value again");
        compare(box.value, 5, "the value is unchanged");
        compare(escapes, 1, "Escape goes on to the layer");
    }

    function test_enter_leaves_the_field_to_the_layer() {
        field.forceActiveFocus();
        tryVerify(() => field.activeFocus, 2000);
        keyClick(Qt.Key_Return);
        compare(escapes, 0, "Enter is not Escape");
        compare(field.text, "applied", "Enter keeps the text");
    }
}
