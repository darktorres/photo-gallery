// RatingBar (the viewer's bar): a press by key on a verdict button picks, and Space picks photo after photo (D7): a second press on
// the same photo within the double-click time is not a second verdict, but a key press on the next photo is taken. A click keeps
// its guard the whole interval, so the second half of a double click is not taken on the next photo. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "RatingBar"
    visible: true
    when: windowShown
    width: 800
    height: 300

    // The bar in a host the size of a window, as the viewer's HUD puts it.
    Component {
        id: hostC
        Item {
            width: 800
            height: 300
            property alias bar: rb
            RatingBar {
                id: rb
                still: false
                hasBorders: false
                borderMarked: false
                rating: 0
                verdict: 0
                fix: false
                photo: 0
            }
        }
    }

    // A signal spy, made per test by its target and signal name.
    Component {
        id: spyC
        SignalSpy {}
    }

    function host() {
        const h = createTemporaryObject(hostC, tc);
        verify(h !== null);
        const picks = createTemporaryObject(spyC, tc, {
            target: h.bar,
            signalName: "verdictRequested"
        });
        verify(picks !== null);
        waitForRendering(h.bar.pickButton);
        return {
            bar: h.bar,
            picks: picks
        };
    }

    function test_a_key_press_picks_and_a_repeat_on_the_same_photo_is_not_taken() {
        const h = host();
        h.bar.pickButton.forceActiveFocus();
        keyClick(Qt.Key_Space);
        compare(h.picks.count, 1);
        compare(h.picks.signalArguments[0][0], 3);
        keyClick(Qt.Key_Space);
        compare(h.picks.count, 1, "a second Space on the same photo is the second half of a double press");
    }

    function test_space_picks_the_next_photo_once_it_is_shown() {
        const h = host();
        h.bar.pickButton.forceActiveFocus();
        keyClick(Qt.Key_Space);
        compare(h.picks.count, 1);
        h.bar.photo = 1;
        keyClick(Qt.Key_Space);
        compare(h.picks.count, 2, "the next photo's Space picks it");
        compare(h.picks.signalArguments[1][0], 3);
    }

    function test_a_click_on_the_next_photo_within_the_double_click_is_not_taken() {
        const h = host();
        mouseClick(h.bar.pickButton);
        compare(h.picks.count, 1);
        h.bar.photo = 1;
        mouseClick(h.bar.pickButton);
        compare(h.picks.count, 1, "the second half of a double click is not a second verdict");
    }

    // Every button of the bar has an accessible name (plan 5.9): the symbols (≈ ▭ ⟲ ☆ ❌ ❔ ✔️ 🔨 ⭐ ⟳) are read by their
    // tooltip, which is what a reader says for them. The bar's buttons are the AbstractButtons it holds.
    function test_every_button_of_the_bar_has_an_accessible_name() {
        const h = host();
        const unnamed = [];
        let buttons = 0;
        function walk(item) {
            for (const child of item.children) {
                if (child.checkable !== undefined && child.text !== undefined) {
                    buttons += 1;
                    if (child.Accessible.name === "" || child.Accessible.name === undefined)
                        unnamed.push(String(child.text));
                }
                walk(child);
            }
        }
        walk(h.bar);
        verify(buttons >= 10, "the bar holds its ten buttons, found " + buttons);
        compare(unnamed.length, 0, "buttons with no name: " + unnamed.join(" "));
    }
}
