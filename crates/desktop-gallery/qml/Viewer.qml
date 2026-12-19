// Full-window viewer and triage (a rating app's): fit to the window, up or down, with an antialiased
// (Lanczos3) resample made in Rust; zoom from fit to 32× around the cursor (pinch) or the window's centre (+ −) and pan by dragging; the wheel
// steps to the previous or next picture. Between
// fit and 1:1 Rust renders the visible part with Lanczos as the view moves, and the last part shown stays until the
// next is ready, so the picture stays sharp; from 1:1 up the original is shown with nearest neighbour, to judge pixels. A 10× loupe; borders (B): a
// bright frame around the image to reveal black bars, and over it what cropping the borders found would cut, with
// N to mark them as not a border. A verdict or fix toggle moves on to the next one; a rating stays on its picture.
//
// This file is the composition root. What it shows is made when it is first opened (the content Loader); the
// video and animation player (MediaView) with the first one shown (the media Loader, inside it): until then the
// window has neither, nor Qt Multimedia's audio output, whose device probe runs on threads of its own. Both stay
// once made. The parts: ImageLayers (the picture, from Rust), MediaView with VideoTransport (the players), Loupe, the
// frame and borders (here), Hud (the labels and the RatingBar) and RatingPopup. The zoom and pan numbers come from
// the Viewport facade (`viewportItem`); the gallery's items are the page's (GalleryPage.qml), which gives the one shown by the
// properties below and does the ratings, turns and border marks asked for (rated(), turned(), borderMarkToggled()).
// The root keeps the state and the API; the parts report through signals, and the root reads what the media made
// through its properties (videoStarted, playerError).
//
// The root is a ModalPanel (plan 3.1): shown while an item is, so Tab stays in the viewer and the keys come back to what had
// them when it closes. Its keys are its content's (onContentKey).
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Window
import pg.gallery
import pg.gallery.view

ModalPanel {
    id: viewer

    // The item shown (-1: none, and the viewer is closed), of `count`: the gallery's (it follows the file when the
    // list is refreshed). Showing another asks the window (`moved`).
    final required property int index
    required property int count
    // The gallery the item comes from. What the viewer shows of the item is the gallery's viewed* properties, which
    // it sets again when it changes the item in place (a rating, a turn): read here, not asked for.
    required property GalleryModel gallery
    // The shown item, from the gallery. Its image's key (image://full/<key>/…); the keys of the items around it,
    // preloaded.
    readonly property string key: gallery.viewedKey
    readonly property list<string> neighbourKeys: gallery.viewedNeighbourKeys
    // Quarter turns asked for but not yet in the file; its rating.
    readonly property int turns: gallery.viewedTurns
    readonly property int rating: gallery.viewedRating
    // Its verdict as a number (1 reject, 2 maybe, 3 pick), 0 for none.
    readonly property int verdict: gallery.viewedVerdict
    // Whether it is marked as needing work.
    readonly property bool fix: gallery.viewedFix
    // Why the shown item's fit failed, from the window's record of it (Rust's FitError codes; 0 when it did not).
    readonly property int fitError: gallery.viewedFitError
    // Upright size in image pixels (pending turns included); 0 before the import, which leaves only the fit.
    readonly property int fw: gallery.viewedFullWidth
    readonly property int fh: gallery.viewedFullHeight
    // image, animated or video (query::MediaType). Only still images zoom.
    readonly property int kind: gallery.viewedKind
    // Videos and animations: Qt's players show the file as stored, so the catalog's turns are added here.
    readonly property int playerTurns: gallery.viewedPlayerTurns
    readonly property bool playerMirrored: gallery.viewedPlayerMirrored
    // The file (its catalog id), for the players and the Yandex search; a line about it for the bar.
    readonly property real fileId: gallery.viewedFileId
    readonly property string info: gallery.viewedInfo
    // The shown file's drive: its state (0 online, 1 offline, 2 unavailable, 3 not read yet) and its note, for the Hud's mark.
    readonly property int volumeState: gallery.viewedVolumeState
    readonly property string volumeNote: gallery.viewedVolumeNote
    // Its borders: what is left without them, as fractions of the image as shown (empty: none found); where a
    // rejected candidate would have cut at each edge (a fraction from that edge, -1: none); whether they are marked as
    // not a border. Whether to show them (B, the window's).
    readonly property rect borderBox: gallery.viewedBorderBox
    readonly property real rejectedTop: gallery.viewedRejectedTop
    readonly property real rejectedBottom: gallery.viewedRejectedBottom
    readonly property real rejectedLeft: gallery.viewedRejectedLeft
    readonly property real rejectedRight: gallery.viewedRejectedRight
    readonly property bool borderMarked: gallery.viewedBorderMarked
    required property bool showBorders
    // Real Size (Z): open images at 1:1 instead of fitted.
    required property Settings settings
    // The full-size image's URL (GalleryModel.viewedFullUrl, given by the page): the loupe's and the 1:1 view's.
    required property string fullUrl

    final property bool loupe: false    // L: 10× loupe under the cursor
    final property bool zen: false      // H or a tap: nothing over the picture
    // The window's pixel ratio (the page passes the window's, which follows the window to another screen).
    required property real dpr
    // A window moved to a screen with another pixel ratio: the view, and the fit's size in device pixels, follow it.
    onDprChanged: pushWindow()

    readonly property bool still: kind === GalleryModel.Image
    readonly property bool hasBorders: still && borderBox.width > 0
    readonly property bool zoomable: fw > 0 && fh > 0 && still
    readonly property bool playsVideo: visible && kind === GalleryModel.Video
    readonly property bool playsAnimation: visible && kind === GalleryModel.Animated
    // Sound, for the session.
    property bool muted: false
    property real volume: 1
    // Made once needed, then kept: the content at the first show, the players at the first video or animation. (Not
    // `opened`, which the popup has.)
    property bool everShown: false
    property bool mediaOpened: false
    // Opening the viewer, or another item, renders the fit at the window's size at once (settleFit).
    onVisibleChanged: {
        if (visible) {
            everShown = true;
            settleFit();
        }
    }
    onKeyChanged: {
        settleFit();
        viewer.noteVolume();
    }

    // The item whose drive is away or not read yet (its state is not online), while it is shown: once it is online, its pictures are asked
    // for again (recoverPictures). The state and the key are set in either order by the gallery, so each change notes the
    // pair as it is; a stale state for the old item can only ask for an item again, which is harmless.
    property string awayKey: ""
    function noteVolume() {
        if (viewer.volumeState !== 0) {
            viewer.awayKey = viewer.key;
        } else if (viewer.awayKey !== "") {
            const back = viewer.awayKey === viewer.key;
            viewer.awayKey = "";
            if (back)
                viewer.recoverPictures();
        }
    }
    // The shown item's drive came back: its pictures are asked for again (the fit, the original, the region), the neighbours'
    // preloads too (a preload that failed while the drive was away keeps its error in the pixmap cache, so the Repeater is made
    // again), and the video or animation is started again.
    function recoverPictures() {
        viewer.preloadsOn = false;
        viewer.preloadsOn = true;
        viewer.recoveries++;
        viewer.picturesBack();
    }
    // Each change makes the shown media start again (MediaView's onRecoveriesChanged), as the drive's return asks for it.
    property int recoveries: 0
    // The picture's own parts answer it (their ids are in the picture's component, so the root cannot name them): the layers ask
    // again (see the Connections beside the layers).
    signal picturesBack
    // Whether the neighbours are preloaded (off for a moment, when recoverPictures makes them again).
    property bool preloadsOn: true

    onPlaysVideoChanged: if (playsVideo)
        mediaOpened = true
    onPlaysAnimationChanged: if (playsAnimation)
        mediaOpened = true
    // From the media: a frame of the shown video or animation was drawn (the poster gives way); the player's error.
    property bool videoStarted: false
    property string playerError: ""
    // The player's error is the shown item's: another item clears the last one's, before its own player reports.
    onIndexChanged: playerError = ""

    // To what the parts made: the view moved (render the visible part again, at once and then at most every 50 ms), a new image opened
    // (drop the old part), play or pause asked for.
    signal viewMoved
    signal viewReset
    // Play or pause asked: each change makes MediaView toggle its player (its togglePlay).
    property int playRequests: 0
    // Seeks asked by the keys (J and L on a video): each change makes MediaView seek its player by `seekBy` ms.
    property int seekRequests: 0
    property real seekBy: 0

    // Show another item (-1: close), rate the shown one, turn it by quarter turns (1 = clockwise): the window does it.
    signal moved(int index)
    // A step by d through the list: the window answers with where it lands (the core clamps it, Shell.viewerStep),
    // which comes back to `stepTo`.
    signal stepRequested(int d)
    signal rated(int index, int rating)
    signal turned(int index, int turns)
    // B: show or hide the borders (the window keeps the setting); N: toggle the shown item's mark as not a border. The
    // window toggles it (Shell.toggleBorderMark), from the mark the writes queued before this press leave.
    signal bordersToggled
    signal borderMarkToggled(int index)
    // The rating bar's verdict buttons (0 clears a lit one) and fix toggle: the window sets the shown item's verdict, or
    // toggles its mark (GalleryPage.qml, Shell.setVerdict and Shell.toggleFixInViewer).
    signal verdictSet(int index, int verdict)
    signal fixToggled(int index)
    // The bar's "find similar" button: the photo's file (its id), for the Yandex panel (GalleryPage.qml).
    signal findSimilar(real fileId)

    // The view (Rust: pg_client's View, behind the Viewport object): `zoom` device pixels per image pixel, the image's
    // top-left corner at (ox, oy) in logical pixels, fitted to the window or not. The numbers are the Viewport's; this
    // file makes the gestures and the signals.
    final readonly property real zoom: viewportItem.zoom
    readonly property real ox: viewportItem.ox
    readonly property real oy: viewportItem.oy
    readonly property bool zoomed: viewportItem.zoomed

    Viewport {
        id: viewportItem
        // The window's size in device pixels changed: render the fit again once it has settled (a resize drags
        // through many sizes, and each render is a Lanczos resample in Rust).
        onFitWidthChanged: fitSettle.restart()
        onFitHeightChanged: fitSettle.restart()
    }

    // The size the fitted image is rendered at, in device pixels: the Viewport's fitWidth and fitHeight, taken at
    // once when the viewer opens or shows another item, and ~120 ms after the last change while a window is resized.
    // Until the new render is ready the fit keeps its old pixels and size (ImageLayers' retainWhileLoading).
    property int fitW: 0
    property int fitH: 0

    function settleFit() {
        fitSettle.stop();
        fitW = viewportItem.fitWidth;
        fitH = viewportItem.fitHeight;
    }

    Timer {
        id: fitSettle
        interval: 120
        onTriggered: viewer.settleFit()
    }

    // Closed, from the item it was on (the list it showed is still the one it had): closing may show a list that waited.
    signal closedAt(int index)

    // Shown while an item is (-1: closed). Its fill is the scrim, and a click on it does nothing: only Close leaves.
    shown: viewer.index >= 0
    scrim: Theme.viewerFill
    scrimDismisses: false
    onDismissed: viewer.close()

    // The popup gives the keys to the viewer when it opens (ModalPanel's homeNeeded), not each time an item is shown; the focus
    // guard asks again when another layer closes over it. The content takes them: its keys are `onContentKey`.
    onHomeNeeded: viewer.takeKeys()

    function show(i: int) {
        moved(i);
        resetView();
    }

    // The item it was on first, while the list is still the one it showed: closing may show a list that waited.
    function close() {
        closedAt(index);
        moved(-1);
    }

    // The item the step lands on (`n`): the viewer moves there, unless the step stays on the item it is on.
    function stepTo(n: int) {
        if (n !== index) {
            moved(n);
            resetView();
        }
    }

    // Rate the picture (a rating stays on it: the controller's rule). The rating's symbol shows for a moment once it is
    // written (the gallery's ratingWritten, below), not on `rated`.
    function rate(r: int) {
        if (index < 0)
            return;
        rated(index, r);
    }

    // Set the picture's verdict (0 clears it), or toggle its fix mark: the window does it, and moves on for a pick, a
    // reject, a maybe and the mark (not for a clear).
    function setVerdict(v: int) {
        if (index < 0)
            return;
        verdictSet(index, v);
    }

    function toggleFix() {
        if (index < 0)
            return;
        fixToggled(index);
    }

    function turn(d: int) {
        turned(index, d);
        resetView();
    }

    function togglePlay() {
        playRequests++;
    }

    // Seeks the video by `ms`, five seconds for a key press. The player keeps it within the video.
    function seek(ms: real) {
        seekBy = ms;
        seekRequests++;
    }

    // The volume moves in steps of 5%, from silent to full, and stops at its ends.
    function changeVolume(up: bool) {
        const v = Math.max(0, Math.min(1, volume + (up ? 0.05 : -0.05)));
        volume = Math.round(v * 20) / 20;
    }

    // Zoom to `z` keeping the image point under (px, py) where it is (the view limits it).
    function setZoom(z: real, px: real, py: real) {
        if (!zoomable)
            return;
        viewportItem.setZoom(z, px, py);
        viewMoved();
    }

    // Pan the image's corner (a drag or a swipe), kept on screen.
    function pan(x: real, y: real) {
        viewportItem.pan(x, y);
        viewMoved();
    }

    // How a new image opens: fitted, or 1:1 in Real Size mode (Z), which is the fit when the two are the same.
    function resetView() {
        viewportItem.resetView(settings.realSize);
        viewMoved();
        viewReset();
    }

    // Double-click: fit ↔ 1:1 at the point clicked.
    function toggleOneToOne(px: real, py: real) {
        if (!zoomable)
            return;
        viewportItem.toggleOneToOne(px, py);
        viewMoved();
    }

    // The window's size or pixel ratio changed: a fitted view follows it (reopened fitted), another is kept and
    // clamped. The fitted image is rendered again at the new size once the size has settled (fitSettle).
    function pushWindow() {
        const reset = viewportItem.setWindow(width, height, dpr, settings.realSize);
        viewMoved();
        if (reset)
            viewReset();
    }

    // The image's size changed: a fitted view opens it again, fitted (or 1:1 in Real Size mode).
    function pushMedia() {
        if (viewportItem.setMedia(fw, fh, settings.realSize)) {
            viewMoved();
            viewReset();
        }
    }

    onWidthChanged: pushWindow()
    onHeightChanged: pushWindow()
    onFwChanged: pushMedia()
    onFhChanged: pushMedia()
    onStillChanged: viewportItem.setStill(still)

    // The view starts from the values the properties have when the viewer is made, without the signals. A drive away for the
    // shown item at the start has no change signal either: it is noted here (noteVolume).
    Component.onCompleted: {
        viewer.noteVolume();
        viewportItem.setStill(still);
        viewportItem.setMedia(fw, fh, settings.realSize);
        viewportItem.setWindow(width, height, dpr, settings.realSize);
        settleFit();
    }

    // The key map (pg-client's keys, through the KeyMap facade) names the viewer's action for a key; this carries it out.
    KeyMap {
        id: keymap
    }

    // The viewer's actions, as the codes keymap.viewerAction returns (the Rust side lists them in the same order).
    enum ViewerAction {
        Close,
        StepBack,
        StepForward,
        Rate,
        TurnForward,
        TurnBack,
        RealSize,
        ZoomIn,
        ZoomOut,
        Loupe,
        Borders,
        MarkBorder,
        Hide,
        PlayPause,
        Mute,
        FindSimilar,
        SetVerdict,
        ToggleFix,
        SeekBack,
        SeekForward,
        VolumeDown,
        VolumeUp
    }

    onContentKey: e => {
        const action = keymap.viewerAction(e.key, e.modifiers, kind, hasBorders);
        if (action < 0)
            return;
        // A held key repeats only the actions the key map says repeat (the steps and the zoom); the others act once per press.
        if (e.isAutoRepeat && !keymap.viewerRepeats(action)) {
            e.accepted = true;
            return;
        }
        const arg = keymap.viewerArg(e.key, e.modifiers, kind, hasBorders);
        switch (action) {
        case Viewer.ViewerAction.Close:
            close();
            break;
        case Viewer.ViewerAction.StepBack:
            stepRequested(-1);
            break;
        case Viewer.ViewerAction.StepForward:
            stepRequested(1);
            break;
        case Viewer.ViewerAction.Rate:
            rate(arg);
            break;
        case Viewer.ViewerAction.TurnForward:
            turn(1);
            break;
        case Viewer.ViewerAction.TurnBack:
            turn(-1);
            break;
        case Viewer.ViewerAction.RealSize:
            settings.realSize = !settings.realSize;
            resetView();
            break;
        case Viewer.ViewerAction.ZoomIn:
            setZoom(zoom * 1.25, width / 2, height / 2);
            break;
        case Viewer.ViewerAction.ZoomOut:
            setZoom(zoom / 1.25, width / 2, height / 2);
            break;
        case Viewer.ViewerAction.Loupe:
            // The loupe shows on stills only (a video or an animation has none): the key does nothing for the others.
            if (still)
                loupe = !loupe;
            break;
        case Viewer.ViewerAction.Borders:
            bordersToggled();
            break;
        case Viewer.ViewerAction.MarkBorder:
            borderMarkToggled(index);
            break;
        case Viewer.ViewerAction.Hide:
            zen = !zen;
            break;
        case Viewer.ViewerAction.PlayPause:
            togglePlay();
            break;
        case Viewer.ViewerAction.Mute:
            muted = !muted;
            break;
        case Viewer.ViewerAction.FindSimilar:
            // The find-similar search is for a still picture (its button's), as the key map says (S).
            if (still)
                findSimilar(fileId);
            break;
        case Viewer.ViewerAction.SetVerdict:
            setVerdict(arg);
            break;
        case Viewer.ViewerAction.ToggleFix:
            toggleFix();
            break;
        case Viewer.ViewerAction.SeekBack:
            seek(-5000);
            break;
        case Viewer.ViewerAction.SeekForward:
            seek(5000);
            break;
        case Viewer.ViewerAction.VolumeDown:
            changeVolume(false);
            break;
        case Viewer.ViewerAction.VolumeUp:
            changeVolume(true);
            break;
        }
        e.accepted = true;
    }

    // What it shows: made at the first show (`everShown`), then kept.
    Loader {
        anchors.fill: parent
        active: viewer.everShown
        sourceComponent: Component {
            Item {
                id: content

                // The wheel steps through the pictures: a notch is one step, up for the previous.
                WheelStepper {
                    id: wheelStep
                    onStepped: steps => viewer.stepRequested(steps)
                }
                PinchHandler {
                    id: pinch
                    target: null
                    property real start: 1
                    onActiveChanged: if (active)
                        start = viewer.zoom
                    onActiveScaleChanged: viewer.setZoom(start * activeScale, centroid.position.x, centroid.position.y)
                }
                // Mouse: drag pans a zoomed image.
                DragHandler {
                    id: mouseDrag
                    target: null
                    acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad | PointerDevice.Stylus
                    property point start
                    onActiveChanged: if (active)
                        start = Qt.point(viewer.ox, viewer.oy)
                    onActiveTranslationChanged: if (active && viewer.zoomed)
                        viewer.pan(start.x + activeTranslation.x, start.y + activeTranslation.y)
                }
                // Touch: a zoomed image pans; a fitted one swipes (left/right steps, up picks, down rejects).
                DragHandler {
                    target: null
                    acceptedDevices: PointerDevice.TouchScreen
                    property point start
                    property bool panning
                    onActiveChanged: {
                        if (active) {
                            start = Qt.point(viewer.ox, viewer.oy);
                            panning = viewer.zoomed;
                            return;
                        }
                        if (panning)
                            return;
                        const t = activeTranslation;
                        if (Math.abs(t.x) > Math.abs(t.y) && Math.abs(t.x) > 60)
                            viewer.stepRequested(t.x < 0 ? 1 : -1);
                        else if (Math.abs(t.y) > 60)
                            viewer.setVerdict(t.y < 0 ? 3 : 1);
                    }
                    onActiveTranslationChanged: if (active && panning) {
                        viewer.pan(start.x + activeTranslation.x, start.y + activeTranslation.y);
                    }
                }
                // A tap shows or hides the overlays (zen); a double tap toggles fit ↔ 1:1.
                TapHandler {
                    onTapped: (ev, button) => {
                        if (tapCount === 2) {
                            zenTimer.stop();
                            viewer.toggleOneToOne(point.position.x, point.position.y);
                        } else {
                            zenTimer.restart();
                        }
                    }
                }
                Timer {
                    id: zenTimer
                    interval: Application.styleHints.mouseDoubleClickInterval
                    onTriggered: viewer.zen = !viewer.zen
                }

                // The picture: fitted, the region between fit and 1:1, the original at 1:1 and for the loupe.
                ImageLayers {
                    id: layers
                    viewport: viewportItem
                    fitSource: viewer.visible ? viewportItem.fitSource(viewer.key, viewer.fitW, viewer.fitH) : ""
                    fullUrl: viewer.fullUrl
                    showing: viewer.visible
                    key: viewer.key
                    still: viewer.still
                    zoomable: viewer.zoomable
                    loupe: viewer.loupe
                    videoStarted: viewer.videoStarted
                    dpr: viewer.dpr
                    // The part on screen, as the view moves: Rust works it out and renders it; "" when none shows.
                    onRegionDue: {
                        if (!viewer.visible || !viewportItem.zoomed || viewportItem.pixels)
                            return;
                        const source = viewportItem.regionSource(viewer.key);
                        if (source === "")
                            return;
                        layers.showRegion(source, Qt.rect(viewportItem.regionX(), viewportItem.regionY(), viewportItem.regionW(), viewportItem.regionH()));
                    }
                }

                // Neighbours, preloaded so stepping is instant (same URLs, so the pixmap cache serves them). Made again by the
                // recovery (recoverPictures), since a preload that failed keeps its error in the cache.
                Repeater {
                    model: viewer.preloadsOn ? viewer.neighbourKeys : null
                    Image {
                        required property string modelData
                        visible: false
                        asynchronous: true
                        source: viewportItem.fitSource(modelData, viewer.fitW, viewer.fitH)
                    }
                }

                // Videos and animations: made with the first one shown (`mediaOpened`), then kept.
                Loader {
                    id: mediaLoader
                    anchors.fill: parent
                    active: viewer.mediaOpened
                    sourceComponent: MediaView {
                        swapsAxes: viewportItem.swapsAxes(viewer.playerTurns)
                        playRequests: viewer.playRequests
                        seekRequests: viewer.seekRequests
                        seekBy: viewer.seekBy
                        recoveries: viewer.recoveries
                        kind: viewer.kind
                        still: viewer.still
                        zen: viewer.zen
                        playsVideo: viewer.playsVideo
                        playsAnimation: viewer.playsAnimation
                        fw: viewer.fw
                        fh: viewer.fh
                        playerTurns: viewer.playerTurns
                        playerMirrored: viewer.playerMirrored
                        fileId: viewer.fileId
                        muted: viewer.muted
                        volume: viewer.volume
                        barHeight: hud.barHeight
                        onFrameDrawn: viewer.videoStarted = true
                        onSourceSwitched: viewer.videoStarted = false
                        onPlayerFailed: text => viewer.playerError = text
                        onPlayRequested: viewer.togglePlay()
                        onMuteRequested: viewer.muted = !viewer.muted
                        onVolumeRequested: value => viewer.volume = value
                    }
                }

                // The shown item's drive came back (Viewer.recoverPictures): the layers ask for their pictures again (the media
                // starts again by Viewer.recoveries).
                Connections {
                    target: viewer
                    function onPicturesBack() {
                        layers.retry();
                    }
                }

                // Frame: a 1 px magenta line just outside the image, so black bars inside it stand out.
                Rectangle {
                    visible: viewer.showBorders && layers.fitStatus === Image.Ready
                    x: (viewportItem.zoomed ? viewportItem.ox : layers.fitImage.x) - 1
                    y: (viewportItem.zoomed ? viewportItem.oy : layers.fitImage.y) - 1
                    width: (viewportItem.zoomed ? viewportItem.dw : layers.fitImage.width) + 2
                    height: (viewportItem.zoomed ? viewportItem.dh : layers.fitImage.height) + 2
                    color: "transparent"
                    border.color: Theme.borderFrame
                    border.width: 1
                }

                // The borders found, over the image wherever it is (fitted or zoomed). Hovering over the cut hides
                // them, to see what is there.
                BorderOverlay {
                    id: borders
                    // The cursor's place in the image, as fractions.
                    readonly property real u: (hover.point.position.x - x) / Math.max(1, width)
                    readonly property real v: (hover.point.position.y - y) / Math.max(1, height)
                    readonly property bool peek: hover.hovered && u >= 0 && u <= 1 && v >= 0 && v <= 1 && !(u >= kept.x && u < kept.x + kept.width && v >= kept.y && v < kept.y + kept.height)
                    visible: viewer.showBorders && viewer.hasBorders && layers.fitStatus === Image.Ready && !peek
                    x: viewportItem.zoomed ? viewportItem.ox : layers.fitImage.x
                    y: viewportItem.zoomed ? viewportItem.oy : layers.fitImage.y
                    width: viewportItem.zoomed ? viewportItem.dw : layers.fitImage.width
                    height: viewportItem.zoomed ? viewportItem.dh : layers.fitImage.height
                    kept: viewer.borderBox
                    rejectedTop: viewer.rejectedTop
                    rejectedBottom: viewer.rejectedBottom
                    rejectedLeft: viewer.rejectedLeft
                    rejectedRight: viewer.rejectedRight
                    marked: viewer.borderMarked
                }

                HoverHandler {
                    id: hover
                }

                // Loupe: the full-resolution image at 10× (nearest neighbour), centred on the point under the cursor.
                Loupe {
                    viewport: viewportItem
                    fit: layers.fitImage
                    fullSource: layers.fullSource
                    fullReady: layers.fullReady
                    fullWidth: layers.fullWidth
                    fullHeight: layers.fullHeight
                    cursorX: hover.point.position.x
                    cursorY: hover.point.position.y
                    hovered: hover.hovered
                    requested: viewer.loupe && viewer.still
                    dpr: viewer.dpr
                }

                // Everything over the picture; hidden in zen mode.
                Hud {
                    id: hud
                    objectName: "hud"
                    visible: !viewer.zen
                    index: viewer.index
                    count: viewer.count
                    kind: viewer.kind
                    hasBorders: viewer.hasBorders
                    still: viewer.still
                    zoomable: viewer.zoomable
                    loupe: viewer.loupe
                    fitFailed: layers.fitStatus === Image.Error
                    fitError: viewer.fitError
                    fullFailed: layers.fullFailed
                    regionFailed: layers.regionFailed
                    turns: viewer.turns
                    rating: viewer.rating
                    verdict: viewer.verdict
                    fix: viewer.fix
                    borderMarked: viewer.borderMarked
                    info: viewer.info
                    volumeState: viewer.volumeState
                    volumeNote: viewer.volumeNote
                    playerError: viewer.playerError
                    settings: viewer.settings
                    viewport: viewportItem
                    onCloseRequested: viewer.close()
                    onRateRequested: r => viewer.rate(r)
                    onVerdictRequested: v => viewer.setVerdict(v)
                    onFixRequested: viewer.toggleFix()
                    onTurnRequested: d => viewer.turn(d)
                    onBorderMarkRequested: viewer.borderMarkToggled(viewer.index)
                    onFindSimilarRequested: viewer.findSimilar(viewer.fileId)
                }

                // The rating, verdict or fix mark just given, for half a second. A verdict or fix moves on first, so its
                // popup is over the next picture; a rating stays on its own. It shows once the write is made (the
                // gallery's ratingWritten, verdictWritten and fixWritten), not when it is asked for: a failed write shows
                // no success.
                RatingPopup {
                    id: ratingPopup
                }
                // The verdict and the fix mark show the same way, once written. A clear shows nothing: the popup says what
                // was set, and a cleared verdict has no symbol to show.
                Connections {
                    target: viewer.gallery
                    // The shown item's drive came or went (see noteVolume).
                    function onViewedVolumeStateChanged() {
                        viewer.noteVolume();
                    }
                    function onRatingWritten(r: int) {
                        if (viewer.visible)
                            ratingPopup.show(r);
                    }
                    function onVerdictWritten(v: int) {
                        if (viewer.visible && v > 0)
                            ratingPopup.showVerdict(v);
                    }
                    function onFixWritten(on: bool) {
                        if (viewer.visible)
                            ratingPopup.showFix(on);
                    }
                }

                // What the root asks of it.
                Connections {
                    target: viewer
                    function onViewMoved() {
                        layers.restartRegion();
                    }
                    function onViewReset() {
                        layers.dropRegion();
                    }
                    // A tap just before closing must not flip the overlays after the viewer is hidden.
                    function onVisibleChanged() {
                        if (!viewer.visible)
                            zenTimer.stop();
                    }
                    // The file changed under the same item: the zoomed part is the old file's pixels, so it is dropped
                    // and rendered again from the new one.
                    function onKeyChanged() {
                        layers.dropRegion();
                        layers.restartRegion();
                    }
                }
            }
        }
    }
}
