// YandexPreview: a still has no animation player; an animated item gives its player the original's URL; a quarter turn
// swaps the picture's sides; a new item shows its still again until its own animation draws. The stubs stand in for the
// Rust types (the search, the players, the key map): the tests check what the preview does with them.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.search

TestCase {
    id: tc
    name: "YandexPreview"
    visible: true
    when: windowShown

    Component {
        id: previewC
        YandexPreview {
            width: 800
            height: 600
            dpr: 1
            otherCount: 2
            similarCount: 1
            imageUrl: "image://yandex/1/original"
            sizeText: ""
            picked: false
            prevUrl: ""
            nextUrl: ""
            animationUrl: ""
            flipped: false
            turns: 0
        }
    }

    function test_a_still_has_no_player_url() {
        const p = createTemporaryObject(previewC, tc);
        verify(p !== null);
        const player = findChild(p, "animation");
        verify(player !== null);
        compare(player.url, "");
    }

    function test_an_animated_item_gives_its_player_the_original() {
        const p = createTemporaryObject(previewC, tc);
        verify(p !== null);
        const player = findChild(p, "animation");
        verify(player !== null);
        p.animationUrl = "image://yandex/1/original";
        compare(player.url, "image://yandex/1/original");
        p.animationUrl = "";
        compare(player.url, "");
    }

    function test_a_quarter_turn_swaps_the_sides() {
        const p = createTemporaryObject(previewC, tc);
        verify(p !== null);
        compare(p.swapped, false);
        p.turns = 1;
        compare(p.swapped, true);
        p.turns = 2;
        compare(p.swapped, false);
        p.turns = 3;
        compare(p.swapped, true);
    }

    function test_a_new_item_shows_its_still_again() {
        const p = createTemporaryObject(previewC, tc);
        verify(p !== null);
        p.framesShown = true;
        p.imageUrl = "image://yandex/2/original";
        compare(p.framesShown, false);
    }

    // A failed animation is said in the status line, and the still is left to show (the words are their ids here).
    function test_a_failed_animation_is_said_and_the_still_stays() {
        const p = createTemporaryObject(previewC, tc);
        verify(p !== null);
        const status = findChild(p, "stillStatus");
        verify(status !== null);
        // No still loading (its status is then the loading text, which comes first): the animation's error is the line.
        p.imageUrl = "";
        compare(status.text, "");
        const player = findChild(p, "animation");
        player.playerError = "the result's file is not kept";
        compare(status.text, "ui-animation-error");
    }

    // A grid tile under the preview has its own right-click menu. A right click on the preview must open the preview's menu
    // for the item shown, and must not reach what is under it.
    Component {
        id: overC
        Item {
            width: 800
            height: 600
            property int rightPresses: 0
            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.RightButton
                onClicked: parent.rightPresses++
            }
            YandexPreview {
                objectName: "overPreview"
                width: 800
                height: 600
                dpr: 1
                otherCount: 2
                similarCount: 1
                imageUrl: "image://yandex/1/original"
                sizeText: ""
                picked: false
                prevUrl: ""
                nextUrl: ""
                animationUrl: ""
                flipped: false
                turns: 0
            }
        }
    }

    function test_a_right_click_on_the_preview_marks_its_item_and_nothing_under_it() {
        const w = createTemporaryObject(overC, tc);
        verify(w !== null);
        const p = findChild(w, "overPreview");
        verify(p !== null);
        p.open(1);
        const marked = [];
        p.markRequested.connect(i => marked.push(i));
        mouseClick(p.contentItem, 400, 300, Qt.RightButton);
        compare(w.rightPresses, 0, "the right press reached the item under the preview");
        const menu = findChild(p, "previewMarkMenu");
        verify(menu !== null);
        verify(menu.visible, "the preview's menu did not open");
        menu.itemAt(0).click();
        compare(marked, [1]);
    }
}
