// VideoTransport: its buttons (play and pause, mute) have accessible names, so a screen reader says what they do (plan 5.9).
// Each is named by its tooltip, the words the mouse user sees. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "VideoTransport"
    visible: true
    when: windowShown
    width: 400
    height: 100

    Component {
        id: transportC
        VideoTransport {
            playing: false
            position: 0
            duration: 60000
            seekable: true
            showTransport: true
            barHeight: 0
            muted: false
            volume: 0.5
        }
    }

    function test_play_and_mute_have_accessible_names() {
        const transport = createTemporaryObject(transportC, tc);
        verify(transport !== null);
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
        walk(transport);
        verify(buttons >= 2, "the transport holds its play and mute buttons, found " + buttons);
        compare(unnamed.length, 0, "buttons with no name: " + unnamed.join(" "));
    }

    // The keys' Tab stops (plan 5.7.2): play and mute are Tab stops; the sliders are not (a focused slider takes the arrows,
    // which step the viewer), so Tab goes from the buttons on to the next control.
    function test_play_and_mute_are_tab_stops_and_the_sliders_are_not() {
        const transport = createTemporaryObject(transportC, tc);
        verify(transport !== null);
        const buttons = [];
        const sliders = [];
        function walk(item) {
            for (const child of item.children) {
                if (child.checkable !== undefined && child.text !== undefined)
                    buttons.push(child);
                if (child.from !== undefined && child.to !== undefined && child.value !== undefined)
                    sliders.push(child);
                walk(child);
            }
        }
        walk(transport);
        compare(buttons.length, 2, "the play and mute buttons");
        for (const button of buttons)
            compare(button.focusPolicy, Qt.TabFocus, "a button is a Tab stop: " + button.text);
        compare(sliders.length, 2, "the position and volume sliders");
        for (const slider of sliders)
            compare(slider.focusPolicy, Qt.NoFocus, "a slider is kept out of the Tab order");
    }
}
