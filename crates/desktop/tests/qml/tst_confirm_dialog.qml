// ConfirmDialog, the base of the confirmation dialogs: Cancel has the focus when it opens, so Enter does not confirm; Escape
// and Cancel close it with no choice, and say so once; the confirm button accepts exactly once, and is no cancel; an empty
// subject takes no line. The instances
// (RemoveFolderDialog and the others) set only their words, so their tests pin the words. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "ConfirmDialog"
    // Items created under a non-visible TestCase are not visible, so no key or click reaches them (see
    // tst_folder_picker_dialog).
    visible: true
    when: windowShown
    width: 800
    height: 600

    Component {
        id: dialogC
        ConfirmDialog {
            question: "Really?"
            confirmText: "Yes"
        }
    }

    // A signal spy, made per test by its target and signal name.
    Component {
        id: spyC
        SignalSpy {}
    }

    // A spy on the dialog's `name` signal.
    function spy(d, name) {
        return createTemporaryObject(spyC, tc, {
            target: d,
            signalName: name
        });
    }

    // The dialog, open and with its focus where it opens.
    function shown(props) {
        const d = createTemporaryObject(dialogC, tc, props);
        verify(d !== null);
        d.shown = true;
        tryVerify(() => d.opened);
        return d;
    }

    function test_the_question_and_the_confirm_words_are_shown() {
        const d = shown({});
        compare(d.questionText, "Really?");
        compare(d.confirmButton.text, "Yes");
    }

    function test_an_empty_subject_takes_no_line() {
        const d = shown({
            subject: ""
        });
        verify(!d.subjectLabelItem.visible);
        verify(d.questionLabel.y <= d.subjectLabelItem.y + 1, "the question starts where the subject would");
    }

    function test_a_subject_is_shown_above_the_question() {
        const d = shown({
            subject: "D:\\Photos"
        });
        compare(d.subjectText, "D:\\Photos");
        verify(d.subjectLabelItem.visible);
        verify(d.questionLabel.y >= d.subjectLabelItem.y + d.subjectLabelItem.height);
    }

    function test_cancel_has_the_focus_when_it_opens() {
        const d = shown({});
        tryVerify(() => d.cancelButton.activeFocus);
        verify(!d.confirmButton.activeFocus);
    }

    function test_enter_does_not_confirm() {
        const d = shown({});
        const confirmed = createTemporaryObject(spyC, tc, {
            target: d,
            signalName: "confirmed"
        });
        tryVerify(() => d.cancelButton.activeFocus);
        keyClick(Qt.Key_Return);
        keyClick(Qt.Key_Enter);
        compare(confirmed.count, 0);
    }

    function test_cancel_closes_it_without_a_choice() {
        const d = shown({});
        const confirmed = spy(d, "confirmed");
        const cancelled = spy(d, "cancelled");
        waitForRendering(d.cancelButton);
        mouseClick(d.cancelButton);
        tryVerify(() => !d.opened);
        compare(confirmed.count, 0);
        compare(cancelled.count, 1);
    }

    function test_escape_closes_it_without_a_choice() {
        const d = shown({});
        const confirmed = spy(d, "confirmed");
        const cancelled = spy(d, "cancelled");
        tryVerify(() => d.cancelButton.activeFocus);
        keyClick(Qt.Key_Escape);
        tryVerify(() => !d.opened);
        compare(confirmed.count, 0);
        compare(cancelled.count, 1);
    }

    function test_the_confirm_button_confirms_exactly_once() {
        const d = shown({});
        const confirmed = spy(d, "confirmed");
        const cancelled = spy(d, "cancelled");
        waitForRendering(d.confirmButton);
        mouseClick(d.confirmButton);
        tryVerify(() => !d.opened);
        compare(confirmed.count, 1);
        compare(cancelled.count, 0);
    }

    // Its owner closing it is no answer, and no cancel.
    function test_a_close_by_its_owner_is_no_cancel() {
        const d = shown({});
        const cancelled = spy(d, "cancelled");
        d.shown = false;
        tryVerify(() => !d.opened);
        compare(cancelled.count, 0);
    }
}
