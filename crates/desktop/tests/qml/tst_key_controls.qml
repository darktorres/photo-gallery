// The drop-down, the field and the number box of the window's one set of controls (plan 2.1, D1): the list of a drop-down takes
// the keys when it opens and gives them back when it closes; Escape in a field or a number box puts back the text that is not
// applied, and then leaves the keys to the layer. A group is one Tab stop, and wraps its items only while asked to.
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

        KeyCheckBox {
            id: check
            y: 80
            text: "option"
            checked: false
        }
    }

    // A row of controls with a group between two buttons: the group is one Tab stop, and its items take the keys from it.
    Column {
        x: 0
        y: 220
        spacing: 4

        KeyButton {
            id: beforeGroup
            text: "before"
        }
        KeyGroup {
            id: chips

            KeyButton {
                id: chipA
                text: "a"
                focusPolicy: Qt.NoFocus
            }
            KeyButton {
                id: chipB
                text: "b"
                focusPolicy: Qt.NoFocus
            }
            KeyButton {
                id: chipC
                text: "c"
                focusPolicy: Qt.NoFocus
            }
        }
        KeyButton {
            id: afterGroup
            text: "after"
        }
    }

    // A group of five 50 px buttons, wrapping in 120 px.
    Component {
        id: wrappingGroupC
        KeyGroup {
            width: 120
            wraps: true
            Repeater {
                model: 5
                KeyButton {
                    text: "x"
                    implicitWidth: 50
                    focusPolicy: Qt.NoFocus
                }
            }
        }
    }

    // A group that stops wrapping puts its items back in one line: its Flow's width is reset, not left at what it was before
    // the group's width was given to it (0, which stacked the items in a column).
    function test_a_group_that_stops_wrapping_is_one_line() {
        const group = createTemporaryObject(wrappingGroupC, tc);
        verify(group !== null);
        const line = Array.from(group.children[0].children).find(child => child.text !== undefined).height;
        verify(line > 0, "a button's height");
        tryVerify(() => group.implicitHeight > line, 2000, "the five wrap in 120 px: " + group.implicitHeight);
        group.wraps = false;
        tryVerify(() => group.implicitHeight === line, 2000, "one line: " + group.implicitHeight + ", a button is " + line);
        compare(group.implicitWidth, 5 * 50 + 4 * group.spacing);
    }

    // Tab into the group gives the keys to the item that had them last (Qt's focus scope keeps it), so each test first moves
    // to a known item with the arrows: Left stops at the first.
    function enterGroupAtFirst() {
        beforeGroup.forceActiveFocus(Qt.TabFocusReason);
        tryVerify(() => beforeGroup.activeFocus, 2000, "the control before the group has the keys");
        keyClick(Qt.Key_Tab);
        tryVerify(() => chips.activeFocus, 2000, "Tab gives the keys to the group");
        for (let i = 0; i < 3; i++)
            keyClick(Qt.Key_Left);
        tryVerify(() => chipA.activeFocus, 2000, "the arrows reach the group's first item");
    }

    function test_a_group_is_one_tab_stop_and_the_arrows_move_inside_it() {
        enterGroupAtFirst();
        keyClick(Qt.Key_Right);
        verify(chipB.activeFocus, "Right moves to the next item");
        keyClick(Qt.Key_Right);
        verify(chipC.activeFocus, "Right moves to the last item");
        keyClick(Qt.Key_Right);
        verify(chipC.activeFocus, "Right stops at the group's end");
        keyClick(Qt.Key_Left);
        verify(chipB.activeFocus, "Left moves back");
        keyClick(Qt.Key_Tab);
        tryVerify(() => afterGroup.activeFocus, 2000, "Tab leaves the group for the next control");
    }

    function test_shift_tab_returns_to_the_item_the_keys_were_on() {
        enterGroupAtFirst();
        keyClick(Qt.Key_Right);
        verify(chipB.activeFocus, "the keys are on the middle item");
        keyClick(Qt.Key_Tab);
        tryVerify(() => afterGroup.activeFocus, 2000, "Tab leaves the group");
        keyClick(Qt.Key_Tab, Qt.ShiftModifier);
        tryVerify(() => chipB.activeFocus, 2000, "Shift+Tab gives the keys back to the item they were on");
    }

    function init() {
        escapes = 0;
        box.value = 5;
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
        const typed = findChild(box, "numberField");
        typed.forceActiveFocus();
        tryVerify(() => typed.activeFocus, 2000, "the box's field takes the keys");
        typed.text = "9";
        keyClick(Qt.Key_Escape);
        compare(typed.text, "5", "Escape shows the value again");
        compare(box.value, 5, "the value is unchanged");
        compare(escapes, 1, "Escape goes on to the layer");
    }

    function test_up_and_down_step_the_number_and_show_it() {
        const typed = findChild(box, "numberField");
        typed.forceActiveFocus();
        tryVerify(() => typed.activeFocus, 2000, "the box's field takes the keys");
        keyClick(Qt.Key_Up);
        compare(box.value, 6, "Up steps it up");
        compare(typed.text, "6", "the field shows the stepped value");
        keyClick(Qt.Key_Down);
        keyClick(Qt.Key_Down);
        compare(box.value, 4, "Down steps it down");
        compare(typed.text, "4");
    }

    function test_enter_applies_the_typed_number() {
        const typed = findChild(box, "numberField");
        typed.forceActiveFocus();
        tryVerify(() => typed.activeFocus, 2000, "the box's field takes the keys");
        typed.text = "42";
        keyClick(Qt.Key_Return);
        compare(box.value, 42, "Enter applies the typed number");
        compare(typed.text, "42", "the field shows the applied number");
    }

    function test_enter_and_space_toggle_the_check_box_once_each() {
        check.forceActiveFocus();
        tryVerify(() => check.activeFocus, 2000, "the check box takes the keys by Tab or a call");
        keyClick(Qt.Key_Return);
        compare(check.checked, true, "Enter toggles it once");
        keyClick(Qt.Key_Space);
        compare(check.checked, false, "Space toggles it once, not again on release");
    }

    function test_escape_leaves_the_check_box_to_the_layer() {
        check.forceActiveFocus();
        tryVerify(() => check.activeFocus, 2000);
        keyClick(Qt.Key_Escape);
        compare(escapes, 1, "Escape goes on to the layer");
        compare(check.checked, false, "Escape does not toggle it");
    }

    function test_enter_leaves_the_field_to_the_layer() {
        field.forceActiveFocus();
        tryVerify(() => field.activeFocus, 2000);
        keyClick(Qt.Key_Return);
        compare(escapes, 0, "Enter is not Escape");
        compare(field.text, "applied", "Enter keeps the text");
    }
}
