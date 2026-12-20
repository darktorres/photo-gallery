// VideoTransport: its buttons (play and pause, mute) have accessible names, so a screen reader says what they do (plan 5.9).
// Each is named by its tooltip, the words the mouse user sees. Its seek slider follows the playback, and is the user's while
// held. Run by `just qmltest`.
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

    // The seek slider follows the playback, except while it is held: a press takes the handle to the pointer at once (it
    // once went to 0 first), the playback moving on does not take it back while held, and a release leaves it at the seek
    // (it once went back to the old place) until the player reports the seek.
    function test_the_seek_slider_is_the_users_while_held() {
        const transport = createTemporaryObject(transportC, tc, {
            playing: true,
            position: 42000
        });
        verify(transport !== null);
        const seek = findChild(transport, "seekSlider");
        verify(seek !== null);
        waitForRendering(seek);
        compare(seek.value, 42000, "the slider shows the playback");
        const seen = [];
        seek.valueChanged.connect(() => seen.push(Math.round(seek.value)));
        const asked = [];
        transport.seekRequested.connect(ms => asked.push(ms));
        mousePress(seek, seek.width / 4, seek.height / 2);
        compare(asked.length, 1, "the press asks for the seek");
        const target = asked[0];
        verify(target > 10000 && target < 20000, "the press is a quarter in: " + target);
        compare(seek.value, target);
        transport.position = 43000;
        compare(seek.value, target, "the playback does not take the held handle");
        mouseRelease(seek, seek.width / 4, seek.height / 2);
        compare(seek.value, target, "the release leaves the handle at the seek");
        compare(JSON.stringify(seen), JSON.stringify([Math.round(target)]), "the handle went straight to the seek and stayed");
        transport.position = target + 40;
        compare(seek.value, target + 40, "the player's report of the seek takes over");
    }

    // A position that comes before the duration is shown once the duration comes: the slider's range clamps the value, and
    // a longer range does not give it back.
    function test_a_late_duration_shows_the_position() {
        const transport = createTemporaryObject(transportC, tc, {
            duration: 0
        });
        verify(transport !== null);
        const seek = findChild(transport, "seekSlider");
        transport.position = 30000;
        compare(seek.value, 1, "the range is 0 to 1 before the duration");
        transport.duration = 60000;
        compare(seek.value, 30000);
    }
}
