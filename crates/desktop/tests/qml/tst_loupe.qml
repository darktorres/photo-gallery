// The loupe (Loupe.qml): centred on the pointer while it is over the viewer, else on the place the pointer was last over the
// picture, else the picture's centre. The cursor comes in as the viewer's HoverHandler gives it (one point); here it is set by
// hand. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.view

TestCase {
    id: tc
    name: "Loupe"
    visible: true
    when: windowShown
    width: 800
    height: 600

    Viewport {
        id: viewportStub
    }

    // The fitted picture: 400 by 300 at (100, 50), its centre at (300, 200).
    Image {
        id: fitImage
        x: 100
        y: 50
        width: 400
        height: 300
    }

    Component {
        id: loupeC
        Loupe {
            viewport: viewportStub
            fit: fitImage
            fullSource: ""
            fullReady: true
            fullWidth: 4000
            fullHeight: 3000
            cursor: Qt.point(0, 0)
            hovered: false
            requested: true
            dpr: 1
        }
    }

    function init() {
        fitImage.width = 400;
        fitImage.height = 300;
    }

    function test_the_centre_before_the_pointer_was_over_the_picture() {
        const loupe = createTemporaryObject(loupeC, tc);
        verify(loupe !== null);
        compare(loupe.px, 300);
        compare(loupe.py, 200);
        verify(loupe.visible, "L with the keys alone shows the loupe");
    }

    // The pointer leaving the viewer leaves the loupe where it was last over the picture (it once went back to the centre).
    function test_the_last_place_over_the_picture_stays_when_the_pointer_leaves() {
        const loupe = createTemporaryObject(loupeC, tc);
        loupe.hovered = true;
        loupe.cursor = Qt.point(450, 100);
        compare(loupe.px, 450);
        loupe.hovered = false;
        compare(loupe.px, 450);
        compare(loupe.py, 100);
        verify(loupe.visible);
    }

    // The pointer coming in already over the picture (the hover's point is set before `hovered`) is kept too.
    function test_a_pointer_that_comes_in_over_the_picture_is_kept() {
        const loupe = createTemporaryObject(loupeC, tc);
        loupe.cursor = Qt.point(150, 300);
        loupe.hovered = true;
        loupe.hovered = false;
        compare(loupe.px, 150);
        compare(loupe.py, 300);
    }

    // Leaving across the picture's edge: x and y move together, so a place off the picture is never kept, even when its x
    // alone would be on it (the corner).
    function test_a_move_off_the_corner_keeps_the_place_before_it() {
        const loupe = createTemporaryObject(loupeC, tc);
        loupe.hovered = true;
        loupe.cursor = Qt.point(490, 340);
        loupe.cursor = Qt.point(495, 360);
        loupe.hovered = false;
        compare(loupe.px, 490);
        compare(loupe.py, 340);
    }

    // Off the picture, over the viewer: the loupe follows the pointer (and hides, being off the picture), and the last place
    // stays the last one over the picture.
    function test_the_pointer_off_the_picture_keeps_the_last_place_over_it() {
        const loupe = createTemporaryObject(loupeC, tc);
        loupe.hovered = true;
        loupe.cursor = Qt.point(450, 100);
        loupe.cursor = Qt.point(700, 100);
        compare(loupe.px, 700);
        compare(loupe.visible, false, "off the picture");
        loupe.hovered = false;
        compare(loupe.px, 450);
        compare(loupe.py, 100);
    }

    // The last place is a place on the picture: fitted again (a resized window), the picture keeps it where it was on it.
    function test_the_last_place_holds_on_a_picture_fitted_again() {
        const loupe = createTemporaryObject(loupeC, tc);
        loupe.hovered = true;
        loupe.cursor = Qt.point(450, 125);
        loupe.hovered = false;
        fitImage.width = 200;
        fitImage.height = 150;
        compare(loupe.u, 0.875);
        compare(loupe.v, 0.25);
        compare(loupe.px, 100 + 0.875 * 200);
    }
}
