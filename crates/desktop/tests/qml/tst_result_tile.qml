// ResultTile: an animated result plays only while the tile is shown, on screen and the panel lets tiles play; a still never
// does. The tile's values are the model's roles and the panel's scroll, set here as the panel sets them.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.search

TestCase {
    id: tc
    name: "ResultTile"
    visible: true
    when: windowShown

    Component {
        id: tileC
        ResultTile {
            width: 100
            height: 100
            index: 0
            picked: false
            thumb: ""
            imageWidth: 4
            imageHeight: 4
            frameX: 0
            frameY: 0
            frameWidth: 100
            frameHeight: 100
            isOther: true
            animationUrl: "image://yandex/1/original"
            mirrored: false
            turns: 0
            mayPlay: true
            blockY: 0
            viewTop: 0
            viewHeight: 300
        }
    }

    function test_an_animated_tile_on_screen_plays() {
        const t = createTemporaryObject(tileC, tc);
        verify(t !== null);
        compare(t.playing, true);
    }

    function test_a_still_does_not_play() {
        const t = createTemporaryObject(tileC, tc, {
            animationUrl: ""
        });
        verify(t !== null);
        compare(t.playing, false);
    }

    function test_a_tile_off_screen_does_not_play_until_it_comes_on() {
        const t = createTemporaryObject(tileC, tc, {
            blockY: 900
        });
        verify(t !== null);
        compare(t.playing, false);
        // The list scrolls it into view: it starts.
        t.viewTop = 850;
        compare(t.playing, true);
        // And out again: it stops.
        t.viewTop = 0;
        compare(t.playing, false);
    }

    function test_a_moving_list_or_an_open_preview_stops_every_tile() {
        const t = createTemporaryObject(tileC, tc, {
            mayPlay: false
        });
        verify(t !== null);
        compare(t.playing, false);
        t.mayPlay = true;
        compare(t.playing, true);
    }

    function test_a_hidden_tile_does_not_play() {
        const t = createTemporaryObject(tileC, tc, {
            visible: false
        });
        verify(t !== null);
        compare(t.playing, false);
    }

    // The grid picture: a tile asks for it only once its thumb is set (the file is in), and a tile without one loads nothing.
    function test_a_tile_without_its_file_loads_no_picture() {
        const t = createTemporaryObject(tileC, tc, {
            animationUrl: ""
        });
        verify(t !== null);
        const image = findChild(t, "thumb");
        verify(image !== null);
        compare(image.source, "");
        compare(image.status, Image.Null);
    }

    function test_a_tile_with_its_thumb_loads_the_picture() {
        const t = createTemporaryObject(tileC, tc, {
            animationUrl: "",
            thumb: "image://yandex/7"
        });
        verify(t !== null);
        const image = findChild(t, "thumb");
        verify(image !== null);
        tryCompare(image, "status", Image.Ready);
    }

    // The picks: a click picks at once, and a double click (the preview) leaves the pick as it was.
    Component {
        id: spyC
        SignalSpy {}
    }

    // A result's name for a screen reader (plan 5.9): its size, and that it is picked (the wording stub answers with the id).
    function test_a_result_is_named_by_its_size_and_its_pick() {
        const t = createTemporaryObject(tileC, tc, {
            picked: false
        });
        verify(t !== null);
        compare(t.Accessible.name, "4 × 4", "an unpicked result says its size");
        compare(t.Accessible.checked, false);
        t.picked = true;
        compare(t.Accessible.name, "4 × 4, ui-picked", "a picked result says it is picked");
        compare(t.Accessible.checked, true);
        t.imageWidth = 0;
        t.imageHeight = 0;
        compare(t.Accessible.name, "ui-picked", "a result whose file is not in has no size to say");
    }

    function test_a_click_picks_at_once() {
        const t = createTemporaryObject(tileC, tc, {
            animationUrl: ""
        });
        verify(t !== null);
        const toggled = createTemporaryObject(spyC, tc, {
            target: t,
            signalName: "toggled"
        });
        mouseClick(t, 50, 50);
        compare(toggled.count, 1);
        compare(toggled.signalArguments[0][0], 0);
    }

    function test_a_double_click_opens_the_preview_and_takes_back_its_pick() {
        const t = createTemporaryObject(tileC, tc, {
            animationUrl: ""
        });
        verify(t !== null);
        const toggled = createTemporaryObject(spyC, tc, {
            target: t,
            signalName: "toggled"
        });
        const preview = createTemporaryObject(spyC, tc, {
            target: t,
            signalName: "previewRequested"
        });
        mouseDoubleClickSequence(t, 50, 50);
        compare(preview.count, 1);
        // The first click's pick, and the double click's take-back of it: the pick ends as it began.
        compare(toggled.count, 2);
    }

    function test_a_shift_click_range_picks_after_the_double_click_time() {
        const t = createTemporaryObject(tileC, tc, {
            animationUrl: ""
        });
        verify(t !== null);
        const range = createTemporaryObject(spyC, tc, {
            target: t,
            signalName: "rangeTo"
        });
        mouseClick(t, 50, 50, Qt.LeftButton, Qt.ShiftModifier);
        compare(range.count, 0);
        tryCompare(range, "count", 1);
    }

    function test_a_shift_double_click_cancels_the_range_pick() {
        const t = createTemporaryObject(tileC, tc, {
            animationUrl: ""
        });
        verify(t !== null);
        const range = createTemporaryObject(spyC, tc, {
            target: t,
            signalName: "rangeTo"
        });
        const preview = createTemporaryObject(spyC, tc, {
            target: t,
            signalName: "previewRequested"
        });
        mouseDoubleClickSequence(t, 50, 50, Qt.LeftButton, Qt.ShiftModifier);
        compare(preview.count, 1);
        wait(Application.styleHints.mouseDoubleClickInterval + 50);
        compare(range.count, 0);
    }
}
