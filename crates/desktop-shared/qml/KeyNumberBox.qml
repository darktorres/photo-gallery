// A number box of the window's one set of controls (plan 2.1, D1, D9): a text field (KeyField) between a minus and a plus button
// (KeyToolButtons, with auto-repeat, out of the Tab order: a click on them keeps the field's focus). The field is taken by a click
// and by Tab; its Up and Down step by `stepSize`, as a spin box's keys do, and a held key repeats the steps. Enter applies the
// typed value (clamped to `from` and `to`), and Escape puts back the value shown before the keys move on. A wheel is not a step:
// it goes on to what the box is in (a control takes no wheel by default). The root is the spin-role item: `value`, `from`, `to` and
// `stepSize` are its own, so the accessible spin action (Qt reads and writes those) works on the box, not on the text field.
// `valueModified` is said for a change the user made (a step, or a typed value applied), not for a value set by its owner.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts

Item {
    id: box

    // The value, kept within `from` and `to`; the arrow keys and the buttons move it by `stepSize`.
    property int value: 0
    property int from: 0
    property int to: 99
    property int stepSize: 1
    // The user changed the value (a step, or a typed value applied).
    signal valueModified()

    implicitWidth: row.implicitWidth
    implicitHeight: row.implicitHeight
    Accessible.role: Accessible.SpinBox

    // The value as the field shows it: the locale's digits.
    function shown(): void {
        field.text = Qt.locale().toString(box.value);
    }

    // The field's typed text is applied first (an empty or unread text goes back to the value); a step then moves the value by
    // `by` steps, within the bounds, and says so only when it moved.
    function step(by: int): void {
        box.apply();
        const next = Math.max(box.from, Math.min(box.to, box.value + by * box.stepSize));
        if (next === box.value)
            return;
        box.value = next;
        box.shown();
        box.valueModified();
    }

    // The typed text becomes the value (on Enter, or when the field loses the focus), within the bounds.
    function apply(): void {
        if (field.text.length === 0) {
            box.shown();
            return;
        }
        // The inverse of `shown`: the locale's digits, as the field's validator lets them in.
        const next = Math.max(box.from, Math.min(box.to, box.digitsValue(field.text)));
        const changed = next !== box.value;
        box.value = next;
        box.shown();
        if (changed)
            box.valueModified();
    }

    // The number the text says, in the locale's digits (the inverse of `shown`): each character is looked up among the locale's
    // ten digits, and reading stops at the first character that is none. The box's range is not negative (a row height, a
    // count), so the text has no sign to read.
    function digitsValue(text: string): int {
        let value = 0;
        for (let i = 0; i < text.length; i++) {
            const digit = box.digitOf(text[i]);
            if (digit < 0)
                break;
            value = value * 10 + digit;
        }
        return value;
    }

    // The digit a character of the locale's digits is, or -1 for a character that is none of them.
    function digitOf(character: string): int {
        for (let digit = 0; digit < 10; digit++) {
            if (Qt.locale().toString(digit) === character)
                return digit;
        }
        return -1;
    }

    onValueChanged: box.shown()
    Component.onCompleted: box.shown()

    RowLayout {
        id: row
        anchors.fill: parent
        spacing: 2

        KeyToolButton {
            objectName: "numberLess"
            icon.source: Theme.iconPath + "minus.svg"
            autoRepeat: true
            focusPolicy: Qt.NoFocus
            // The spin role on the box says what the buttons say.
            Accessible.ignored: true
            onClicked: box.step(-1)
        }
        KeyField {
            id: field
            objectName: "numberField"
            Layout.fillWidth: true
            horizontalAlignment: TextInput.AlignHCenter
            inputMethodHints: Qt.ImhDigitsOnly
            validator: IntValidator {
                bottom: box.from
                top: box.to
            }
            onEditingFinished: box.apply()
            onReverting: box.shown()
            Keys.onUpPressed: event => {
                box.step(1);
                event.accepted = true;
            }
            Keys.onDownPressed: event => {
                box.step(-1);
                event.accepted = true;
            }
        }
        KeyToolButton {
            objectName: "numberMore"
            icon.source: Theme.iconPath + "plus.svg"
            autoRepeat: true
            focusPolicy: Qt.NoFocus
            Accessible.ignored: true
            onClicked: box.step(1)
        }
    }
}
