// The media view's video source: a video plays by its file's id, a new file replaces it, and an item
// that isn't a video stops it. The VideoSource is a stub (tests/qml/stubs) whose state is in VideoLog; the players and
// the decoder are not run here. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.media
import pg.gallery.view

TestCase {
    id: tc
    name: "MediaView"
    visible: true
    when: windowShown

    // A video of file 7, as the viewer makes it; each test changes what it needs.
    Component {
        id: mediaC
        MediaView {
            width: 800
            height: 600
            swapsAxes: false
            kind: GalleryModel.Video
            still: false
            zen: false
            playsVideo: true
            playsAnimation: false
            fw: 640
            fh: 480
            playerTurns: 0
            playerMirrored: false
            playRequests: 0
            seekRequests: 0
            seekBy: 0
            fileId: 7
            muted: false
            volume: 1
            barHeight: 0
        }
    }

    function init() {
        VideoLog.reset();
    }

    function test_a_video_plays_its_file() {
        const m = createTemporaryObject(mediaC, tc);
        verify(m !== null);
        compare(VideoLog.playing, true);
        compare(VideoLog.playingFileId, 7);
    }

    function test_a_new_file_plays_the_new_video() {
        const m = createTemporaryObject(mediaC, tc);
        verify(m !== null);
        m.fileId = 9;
        compare(VideoLog.playing, true);
        compare(VideoLog.playingFileId, 9);
    }

    function test_leaving_video_stops_it() {
        const m = createTemporaryObject(mediaC, tc);
        verify(m !== null);
        compare(VideoLog.playing, true);
        m.playsVideo = false;
        compare(VideoLog.playing, false);
    }

    function test_an_animation_replaces_the_video() {
        const m = createTemporaryObject(mediaC, tc);
        verify(m !== null);
        compare(VideoLog.playing, true);
        m.kind = GalleryModel.Animated;
        m.playsVideo = false;
        m.playsAnimation = true;
        compare(VideoLog.playing, false);
    }

    // A video opened before its import has no size yet (fw, fh 0): its picture shows anyway, over the whole view, and
    // the VideoOutput fits the frame in it.
    function test_a_video_without_a_size_shows_at_the_view_size() {
        const m = createTemporaryObject(mediaC, tc, {
            fw: 0,
            fh: 0
        });
        verify(m !== null);
        const box = findChild(m, "videoBox");
        verify(box !== null);
        compare(box.visible, true);
        compare(box.width, 800);
        compare(box.height, 600);
    }

    // With a size, the picture is fitted to the view: 640×480 in 800×600 is scaled by 1.25.
    function test_a_video_with_a_size_is_fitted() {
        const m = createTemporaryObject(mediaC, tc);
        verify(m !== null);
        const box = findChild(m, "videoBox");
        verify(box !== null);
        compare(box.visible, true);
        compare(box.width, 800);
        compare(box.height, 600);
        m.fw = 1600;
        compare(box.width, 800);
        compare(box.height, 240);
    }

    // An animation's turn and mirror (its file's orientation, the viewer's rule) reach the turned output that shows its
    // frames, and a video's stay the catalog's turns alone (the mirror is only for animations).
    function test_an_animations_turn_and_mirror_reach_its_frames() {
        const m = createTemporaryObject(mediaC, tc, {
            kind: GalleryModel.Animated,
            playsVideo: false,
            playsAnimation: true,
            playerTurns: 3,
            playerMirrored: true
        });
        verify(m !== null);
        const out = findChild(m, "turnedOutput");
        verify(out !== null);
        compare(out.turns, 3);
        compare(out.mirrored, true);
        m.playerMirrored = false;
        compare(out.mirrored, false);
    }

    // The drive came back: a video is opened again, from its file (the device is asked for it again).
    function test_recovery_plays_the_video_again() {
        const m = createTemporaryObject(mediaC, tc);
        verify(m !== null);
        VideoLog.playing = false;
        m.recover();
        compare(VideoLog.playing, true);
        compare(VideoLog.playingFileId, 7);
    }

    // The drive came back: an animation is started again (its restart), and a video is not.
    function test_recovery_restarts_the_animation() {
        const m = createTemporaryObject(mediaC, tc, {
            kind: GalleryModel.Animated,
            playsVideo: false,
            playsAnimation: true
        });
        verify(m !== null);
        const animation = findChild(m, "mediaAnimation");
        verify(animation !== null);
        compare(animation.restarts, 0);
        m.recover();
        compare(animation.restarts, 1);
        compare(VideoLog.playing, false);
    }

    // A still image is not the players': the video's place stays hidden.
    function test_a_still_hides_the_video() {
        const m = createTemporaryObject(mediaC, tc, {
            kind: GalleryModel.Image,
            still: true,
            playsVideo: false,
            fw: 0,
            fh: 0
        });
        verify(m !== null);
        const box = findChild(m, "videoBox");
        verify(box !== null);
        compare(box.visible, false);
    }
}
