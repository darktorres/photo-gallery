// The viewer's gesture rules: stepping stops at the ends of the list, a verdict moves on and a rating stays, turning
// and closing signal the window, and the keys reach those calls. The Rust types the viewer needs (pg.gallery) are stubs
// (tests/qml/stubs), so these tests check Viewer.qml, not the decoder or the catalog. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.app
import pg.gallery.view

TestCase {
    id: tc
    name: "Viewer"
    // Items created under a non-visible TestCase are not visible, so no key or wheel reaches them (see tst_wheellistview).
    visible: true
    when: windowShown

    Settings {
        id: settingsStub
    }
    GalleryModel {
        id: galleryStub
    }
    Shell {
        id: shellStub
    }

    Component {
        id: viewerC
        Viewer {
            width: 800
            height: 600
            dpr: Screen.devicePixelRatio
            gallery: galleryStub
            onStepRequested: d => stepTo(shellStub.viewerStep(index, d))
            settings: settingsStub
            fullUrl: ""
            showBorders: false
        }
    }

    // The viewer's signals, spied on each test's viewer.
    SignalSpy {
        id: movedSpy
        signalName: "moved"
    }
    SignalSpy {
        id: ratedSpy
        signalName: "rated"
    }
    SignalSpy {
        id: turnedSpy
        signalName: "turned"
    }
    SignalSpy {
        id: closedSpy
        signalName: "closedAt"
    }
    SignalSpy {
        id: similarSpy
        signalName: "findSimilar"
    }

    // A signal spy made per test (the status of a picture).
    Component {
        id: statusSpyC
        SignalSpy {}
    }

    // A viewer showing `index` of `count` items, with its signals spied on.
    function viewer(index, count) {
        shellStub.count = count;
        const v = createTemporaryObject(viewerC, tc, {
            index: index,
            count: count
        });
        verify(v !== null);
        movedSpy.target = v;
        ratedSpy.target = v;
        turnedSpy.target = v;
        closedSpy.target = v;
        movedSpy.clear();
        ratedSpy.clear();
        turnedSpy.clear();
        closedSpy.clear();
        return v;
    }

    function test_stepping_moves_within_the_list() {
        const v = viewer(1, 3);
        v.stepRequested(1);
        compare(movedSpy.count, 1);
        compare(movedSpy.signalArguments[0][0], 2);
        v.stepRequested(-1);
        compare(movedSpy.count, 2);
        compare(movedSpy.signalArguments[1][0], 0);
    }

    function test_stepping_stops_at_the_ends() {
        const first = viewer(0, 3);
        first.stepRequested(-1);
        compare(movedSpy.count, 0);
        const last = viewer(2, 3);
        last.stepRequested(1);
        compare(movedSpy.count, 0);
    }

    function test_a_rating_is_signalled() {
        const v = viewer(0, 3);
        v.rate(4);
        compare(ratedSpy.count, 1);
        compare(ratedSpy.signalArguments[0][0], 0);
        compare(ratedSpy.signalArguments[0][1], 4);
        compare(movedSpy.count, 0);
    }

    function test_turning_asks_the_window_for_the_quarter_turns() {
        const v = viewer(1, 3);
        v.turn(1);
        compare(turnedSpy.count, 1);
        compare(turnedSpy.signalArguments[0][0], 1);
        compare(turnedSpy.signalArguments[0][1], 1);
        v.turn(-1);
        compare(turnedSpy.signalArguments[1][1], -1);
    }

    function test_closing_signals_the_item_then_moves_off() {
        const v = viewer(1, 3);
        v.close();
        compare(closedSpy.count, 1);
        compare(closedSpy.signalArguments[0][0], 1);
        compare(movedSpy.count, 1);
        compare(movedSpy.signalArguments[0][0], -1);
    }

    // Whether `item` is `root` or one of its descendants.
    function within(item, root) {
        for (let i = item; i; i = i.parent) {
            if (i === root)
                return true;
        }
        return false;
    }

    // The viewer is a popup (ModalPanel): once it opens, Tab moves between its controls and never out to the page behind it (F02).
    function test_tab_stays_inside_the_viewer() {
        const v = viewer(1, 3);
        tryVerify(() => within(tc.Window.window.activeFocusItem, v.contentItem), 2000, "the keys are the viewer's when it opens");
        for (let i = 0; i < 12; i++) {
            keyClick(Qt.Key_Tab);
            verify(within(tc.Window.window.activeFocusItem, v.contentItem), "Tab left the viewer");
        }
    }

    // Escape closes the viewer from its content: the item it was on is signalled, then the list is moved off it.
    function test_escape_closes_it_from_its_content() {
        const v = viewer(1, 3);
        tryVerify(() => within(tc.Window.window.activeFocusItem, v.contentItem), 2000, "the keys are the viewer's when it opens");
        keyClick(Qt.Key_Escape);
        compare(closedSpy.count, 1);
        compare(closedSpy.signalArguments[0][0], 1);
        compare(movedSpy.signalArguments[movedSpy.count - 1][0], -1);
    }

    function test_keys_reach_the_viewer_actions() {
        const v = viewer(1, 3);
        v.forceActiveFocus();
        keyClick(Qt.Key_Right);
        compare(movedSpy.signalArguments[movedSpy.count - 1][0], 2);
        keyClick(Qt.Key_Left);
        compare(movedSpy.signalArguments[movedSpy.count - 1][0], 0);
    }

    // J and L seek a video by five seconds, and + and - change its volume by five percent, stopping at silent and full. The
    // video is the viewed kind (GalleryModel.Video), so the keys are the video's.
    function test_j_and_l_seek_a_video_and_the_signs_change_its_volume() {
        galleryStub.viewedKind = GalleryModel.Video;
        const v = viewer(0, 2);
        v.forceActiveFocus();
        const start = v.seekRequests;
        keyClick(Qt.Key_L);
        compare(v.seekRequests, start + 1, "L asks for a seek");
        compare(v.seekBy, 5000, "L seeks five seconds on");
        keyClick(Qt.Key_J);
        keyClick(Qt.Key_J);
        compare(v.seekRequests, start + 3, "each J asks for a seek");
        compare(v.seekBy, -5000, "J seeks five seconds back");
        v.volume = 0.5;
        keyClick(Qt.Key_Plus);
        compare(v.volume, 0.55, "+ raises the volume by five percent");
        keyClick(Qt.Key_Minus);
        keyClick(Qt.Key_Minus);
        compare(v.volume, 0.45, "- lowers it by five percent");
        v.volume = 1;
        keyClick(Qt.Key_Plus);
        compare(v.volume, 1, "the volume stops at full");
        v.volume = 0;
        keyClick(Qt.Key_Minus);
        compare(v.volume, 0, "the volume stops at silent");
        galleryStub.viewedKind = GalleryModel.Image;
    }

    // The players and the Yandex search go by the file's id, which the gallery gives the viewer (no path text).
    function test_the_viewer_takes_its_file_id_from_the_gallery() {
        galleryStub.viewedFileId = 42;
        const v = viewer(0, 3);
        compare(v.fileId, 42);
        galleryStub.viewedFileId = 0;
    }

    // The bar's "find similar" asks for the shown file by its id (GalleryPage.qml hands it to the Yandex panel), not a path.
    function test_find_similar_carries_the_shown_file_id() {
        galleryStub.viewedFileId = 42;
        const v = viewer(-1, 3);
        v.index = 0;
        const hud = findChild(v, "hud");
        verify(hud !== null);
        similarSpy.target = v;
        similarSpy.clear();
        hud.findSimilarRequested();
        compare(similarSpy.count, 1);
        compare(similarSpy.signalArguments[0][0], 42);
        galleryStub.viewedFileId = 0;
    }

    // The shown file's drive is away: the HUD's mark shows, with the drive's note as its accessible description, and goes
    // when the drive is back.
    function test_the_hud_shows_the_mark_while_the_drive_is_away() {
        galleryStub.viewedKey = "k";
        galleryStub.viewedVolumeState = 1;
        galleryStub.viewedVolumeNote = "Photos (D:) isn't connected";
        const v = viewer(-1, 3);
        v.index = 0;
        const mark = findChild(v, "hudVolumeMark");
        verify(mark !== null);
        compare(mark.visible, true);
        compare(mark.Accessible.description, "Photos (D:) isn't connected");
        galleryStub.viewedVolumeState = 0;
        compare(mark.visible, false);
        galleryStub.viewedVolumeNote = "";
        galleryStub.viewedKey = "";
    }

    // The counter, the key hint and the close button sit on backings that take the clicks: a click on one does not toggle zen
    // (the picture's tap does); the close button still closes.
    function test_the_overlays_take_their_clicks_so_zen_stays() {
        const v = viewer(0, 3);
        compare(v.zen, false);
        // A corner of each backing: the close button fills the middle of its own.
        for (const name of ["hudCounter", "hudHint", "hudCloseBacking"]) {
            const backing = findChild(v, name);
            verify(backing !== null, name);
            mouseClick(backing, 1, 1);
            compare(v.zen, false, name + " takes the click");
        }
        compare(closedSpy.count, 0, "no backing closes the viewer");
        mouseClick(findChild(v, "hudClose"));
        compare(closedSpy.count, 1, "the close button closes");
    }

    // The shown file's drive comes back: its fitted picture is asked for again (the viewer was made while the drive was away,
    // so the recovery is noted from its start).
    function test_the_drive_coming_back_asks_the_shown_picture_again() {
        galleryStub.viewedKey = "k";
        galleryStub.viewedVolumeState = 1;
        const v = viewer(-1, 3);
        v.index = 0;
        const fit = findChild(v, "fitImage");
        verify(fit !== null);
        const statuses = createTemporaryObject(statusSpyC, tc, {
            target: fit,
            signalName: "statusChanged"
        });
        galleryStub.viewedVolumeState = 0;
        tryVerify(() => statuses.count > 0, 5000, "the picture is asked again");
        galleryStub.viewedKey = "";
        galleryStub.viewedVolumeState = 0;
    }

    // A resize renders the fit again at the window's new size, once the size has settled, not at each step of
    // the drag. Opened from closed, as the window does it, so the content is made.
    function test_a_resize_renders_the_fit_again_once_it_settles() {
        galleryStub.viewedKey = "k";
        const v = viewer(-1, 3);
        v.index = 0;
        const fit = findChild(v, "fitImage");
        verify(fit !== null);
        const opened = "image://full/k/" + Math.round(800 * v.dpr) + "x" + Math.round(600 * v.dpr);
        compare(String(fit.source), opened);
        v.width = 500;
        v.width = 400;
        compare(String(fit.source), opened);
        const resized = "image://full/k/" + Math.round(400 * v.dpr) + "x" + Math.round(600 * v.dpr);
        tryVerify(() => String(fit.source) === resized, 2000);
        galleryStub.viewedKey = "";
    }

    // A pixel-ratio change (the window moved to a screen with another ratio) hands the ratio to the view, and the fit
    // is rendered at the new device size once it has settled.
    function test_a_pixel_ratio_change_renders_the_fit_at_the_new_size() {
        galleryStub.viewedKey = "k";
        const v = viewer(-1, 3);
        v.index = 0;
        const fit = findChild(v, "fitImage");
        verify(fit !== null);
        const dpr = v.dpr * 2;
        v.dpr = dpr;
        tryCompare(v, "fitW", Math.round(800 * dpr), 2000);
        tryCompare(v, "fitH", Math.round(600 * dpr), 2000);
        const resized = "image://full/k/" + Math.round(800 * dpr) + "x" + Math.round(600 * dpr);
        tryVerify(() => String(fit.source) === resized, 2000);
        galleryStub.viewedKey = "";
    }

    // The shown file's drive came back after its picture failed: the picture is asked again (recoverPictures), and the step to a
    // neighbour on that drive shows the neighbour's picture (the layers' bindings survived the retry).
    function test_a_neighbour_step_after_a_reconnect_shows_its_picture() {
        // The broken URL is one the host's provider answers with no image: its warning is what the test is about.
        ignoreWarning(/Failed to get image from provider/);
        galleryStub.viewedKey = "broken";
        galleryStub.viewedVolumeState = 1;
        const v = viewer(-1, 3);
        v.index = 0;
        const fit = findChild(v, "fitImage");
        verify(fit !== null);
        tryCompare(fit, "status", Image.Error);
        galleryStub.viewedVolumeState = 0;
        compare(v.recoveries, 1, "the drive's return asks for the shown picture again");
        // The gallery's step: the key moves to the neighbour, and the viewer shows its picture.
        galleryStub.viewedKey = "n";
        const neighbour = "image://full/n/" + Math.round(800 * v.dpr) + "x" + Math.round(600 * v.dpr);
        tryVerify(() => String(fit.source) === neighbour, 2000, "the neighbour's picture is asked for");
        tryCompare(fit, "status", Image.Ready);
        galleryStub.viewedKey = "";
    }

    // The drive comes back when the gallery sets the drive's state first, with the key still on the item that was away: that item
    // is recovered once, and the viewer's away mark is cleared.
    function test_a_drive_back_is_recovered_once_when_its_state_is_set_first() {
        galleryStub.viewedKey = "k1";
        galleryStub.viewedVolumeState = 1;
        const v = viewer(-1, 3);
        v.index = 0;
        compare(v.awayKey, "k1");
        compare(v.recoveries, 0);
        galleryStub.viewedVolumeState = 0;
        compare(v.recoveries, 1);
        compare(v.awayKey, "");
        galleryStub.viewedKey = "k2";
        compare(v.recoveries, 1, "a step on a drive that is back asks for nothing");
        galleryStub.viewedKey = "";
        galleryStub.viewedVolumeState = 0;
    }

    // The drive comes back when the gallery sets the key first, to an item on the away drive, and then the state: the key is noted
    // with the away state, and the return recovers that item once.
    function test_a_drive_back_is_recovered_once_when_its_key_is_set_first() {
        galleryStub.viewedKey = "k1";
        galleryStub.viewedVolumeState = 1;
        const v = viewer(-1, 3);
        v.index = 0;
        compare(v.awayKey, "k1");
        galleryStub.viewedKey = "k2";
        compare(v.awayKey, "k2", "the key is noted with the drive still away");
        compare(v.recoveries, 0);
        galleryStub.viewedVolumeState = 0;
        compare(v.recoveries, 1);
        compare(v.awayKey, "");
        galleryStub.viewedKey = "";
        galleryStub.viewedVolumeState = 0;
    }
}
