// DeleteRunsDialog (the log's Delete older runs): it says how many run files go, and only its Delete button confirms. Cancel
// has the focus when it opens, so Enter does not confirm; Escape and Cancel close it with no choice. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "DeleteRunsDialog"
    visible: true
    when: windowShown
    width: 800
    height: 600

    Component {
        id: dialogC
        DeleteRunsDialog {}
    }

    // A signal spy, made per test by its target and signal name.
    Component {
        id: spyC
        SignalSpy {}
    }

    // The dialog for `count` run files, open and with its focus where it opens.
    function shown(count) {
        const d = createTemporaryObject(dialogC, tc, {
            count: count
        });
        verify(d !== null);
        d.shown = true;
        tryVerify(() => d.opened);
        return d;
    }

    function test_the_question_says_how_many_run_files_go() {
        const d = shown(3);
        verify(d.questionText.indexOf("3") !== -1, "the question holds the count: " + d.questionText);
        compare(d.confirmButton.text, "ui-delete");
    }

    function test_cancel_has_the_focus_when_it_opens() {
        const d = shown(3);
        tryVerify(() => d.cancelButton.activeFocus);
        verify(!d.confirmButton.activeFocus);
    }

    function test_enter_does_not_confirm() {
        const d = shown(3);
        const confirmed = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "confirmed"
        });
        tryVerify(() => d.cancelButton.activeFocus);
        keyClick(Qt.Key_Return);
        compare(confirmed.count, 0);
    }

    function test_escape_closes_it_without_a_choice() {
        const d = shown(3);
        const confirmed = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "confirmed"
        });
        tryVerify(() => d.cancelButton.activeFocus);
        keyClick(Qt.Key_Escape);
        tryVerify(() => !d.opened);
        compare(confirmed.count, 0);
    }

    function test_the_delete_button_confirms_exactly_once() {
        const d = shown(3);
        const confirmed = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "confirmed"
        });
        waitForRendering(d.confirmButton);
        mouseClick(d.confirmButton);
        tryVerify(() => !d.opened);
        compare(confirmed.count, 1);
    }
}
