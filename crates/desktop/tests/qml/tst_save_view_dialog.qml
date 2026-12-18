// SaveViewDialog (names the current view and saves it): it opens with its name field taking the keys and empty; Enter saves
// only with a name, once; Escape closes it without a save; each rise starts it empty again. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "SaveViewDialog"
    visible: true
    when: windowShown
    width: 800
    height: 600

    Component {
        id: dialogC
        SaveViewDialog {
            folder: "D:/Photos"
            recursive: false
            folderKind: 2
            descending: false
            filters: ""
            sortName: "Name"
            caret: false
        }
    }

    // A signal spy, made per test by its target and signal name.
    Component {
        id: spyC
        SignalSpy {}
    }

    // The dialog as the page asks for it: one rise, then open with the name field's focus.
    function risen() {
        const d = createTemporaryObject(dialogC, tc, {
            requests: 0
        });
        verify(d !== null);
        d.requests = 1;
        tryVerify(() => d.opened);
        tryVerify(() => d.nameField.activeFocus);
        return d;
    }

    function test_a_rise_opens_it_with_an_empty_name_field_focused() {
        const d = risen();
        compare(d.nameField.text, "");
    }

    function test_enter_with_no_name_does_not_save() {
        const d = risen();
        const saved = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "saved"
        });
        keyClick(Qt.Key_Return);
        compare(saved.count, 0);
        verify(d.opened, "the dialog stays open without a name");
    }

    function test_enter_with_a_name_saves_it_once_and_closes() {
        const d = risen();
        const saved = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "saved"
        });
        d.nameField.text = "Mine";
        keyClick(Qt.Key_Return);
        compare(saved.count, 1);
        compare(saved.signalArguments[0][0], "Mine");
        tryVerify(() => !d.opened);
    }

    function test_the_save_button_saves_the_name() {
        const d = risen();
        const saved = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "saved"
        });
        d.nameField.text = "Mine";
        waitForRendering(d.saveButton);
        mouseClick(d.saveButton);
        tryVerify(() => !d.opened);
        compare(saved.count, 1);
    }

    function test_the_save_button_is_off_without_a_name() {
        const d = risen();
        compare(d.saveButton.enabled, false);
        d.nameField.text = "Mine";
        compare(d.saveButton.enabled, true);
    }

    function test_escape_closes_without_a_save() {
        const d = risen();
        const saved = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "saved"
        });
        d.nameField.text = "Mine";
        keyClick(Qt.Key_Escape);
        tryVerify(() => !d.opened);
        compare(saved.count, 0);
    }

    function test_each_rise_starts_with_an_empty_name() {
        const d = risen();
        d.nameField.text = "Mine";
        keyClick(Qt.Key_Escape);
        tryVerify(() => !d.opened);
        d.requests = 2;
        tryVerify(() => d.opened);
        compare(d.nameField.text, "");
    }
}
