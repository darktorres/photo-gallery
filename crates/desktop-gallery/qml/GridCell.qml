// One thumbnail of a grid row: the ThumbHash placeholder until the thumbnail arrives, the borders (B), the rating, the
// badge of an animated image, and the selection frame. Its values come from the row (GridRow, from the model's row, by
// index): it calls no method of the model.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtMultimedia
import pg.gallery
import pg.gallery.media

Item {
    id: cell
    // The item this cell shows, and its values (the row's value, see GalleryModel's row role): the badge, the
    // rating, whether the borders are marked, the aspect of the image as shown and of the tile, and the borders' box
    // (left as fractions of the image: x, y, width, height).
    required property int item
    required property string itemBadge
    required property int itemRating
    // The verdict (0 for none) and the fix mark (whether the file needs work): badges beside the rating.
    required property int itemVerdict
    required property bool itemFix
    required property bool itemBordersMarked
    required property real itemImageAspect
    required property real itemAspect
    required property real itemContentX
    required property real itemContentY
    required property real itemContentWidth
    required property real itemContentHeight
    required property real rowHeight
    // The file the cell shows (its id), and its animation: whether it is one, the turns and mirror it is shown with, and
    // whether its row may play it now (GridRow.plays).
    required property real itemFileId
    required property bool itemAnimated
    required property int itemPlayerTurns
    required property bool itemPlayerMirrored
    required property bool itemPlays
    // The image URLs, made by the model (the grammar is Rust's: pg_client::image): the thumbnail at the thumbnail height,
    // and the placeholder (the row's thumbUrls and thumbhashUrls). Their image key (GalleryModel's image_key) changes
    // when the file is rewritten or turned, so the cell shows the new image.
    required property string itemThumbUrl
    required property string itemThumbhashUrl
    required property bool showBorders
    required property int current
    // The wording facade, for the cell's name (plan 5.9).
    required property var words
    // Whether the grid holds the keys: the selected frame is drawn in the keys' colour, and in a paler one while it does not.
    required property bool keysOn
    // The drive the file is on (its volume id; 0 for none), and the legend of the drives from the model: each drive's state
    // (0 online, 1 offline, 2 unavailable, 3 not read yet) and its note (empty when online or not read yet). The cell reads
    // its own by id, so an id the legend does not hold reads online (the first paint, before the records are in).
    required property int itemVolumeId
    required property list<int> volumeStates
    required property list<string> volumeNotes
    // The drive state of the cell's file, and its note.
    readonly property int volumeState: cell.volumeStates[cell.itemVolumeId] ?? 0
    // Whether the drive is known to be away: the mark says so. A drive not read yet (the app's first moments) has no mark.
    readonly property bool volumeAway: cell.volumeState === 1 || cell.volumeState === 2
    readonly property string volumeNote: cell.volumeNotes[cell.itemVolumeId] ?? ""
    // Whether the cell's pictures may be asked for now (GridRow.loadStarted). Until they may, the images have no source, so
    // the loader's queue is not filled from the bottom of the grid up.
    property bool loadNow: true
    // The thumbnail's source while the cell loads it: nothing when the row is pooled. A named function, so the retry can bind
    // to it without a closure.
    function thumbSource(): string {
        return cell.loadNow ? cell.itemThumbUrl : "";
    }
    // True while a retry sets the thumbnail's source by hand (the binding below is off then).
    property bool retrying: false
    Binding {
        target: thumb
        property: "source"
        value: cell.thumbSource()
        when: !cell.retrying
    }

    // Which use of its row the cell is in (GridRow.use): another number once the row has been in the view's pool.
    property int rowUse: 0

    signal cellClicked(int itemIndex)
    signal cellDoubleClicked(int itemIndex)
    // The mark's note, for the grid's tooltip (GalleryGrid shows one for all the cells): the pointer came onto the mark (the
    // cell's file and the note, and the mark's place in the scene), or left it.
    signal volumeHovered(int shown, string note, real sceneX, real sceneY)
    signal volumeLeft(int shown)

    readonly property int rating: cell.itemRating
    readonly property int verdict: cell.itemVerdict
    readonly property bool fix: cell.itemFix
    readonly property string badge: cell.itemBadge
    // What is left without the borders (an empty rectangle: none found).
    readonly property rect content: Qt.rect(cell.itemContentX, cell.itemContentY, cell.itemContentWidth, cell.itemContentHeight)
    readonly property bool bordersMarked: cell.itemBordersMarked
    // The image's aspect as shown; the tile's may be narrower (clamped panoramas), and the thumbnail is then cropped to it.
    readonly property real imageAspect: cell.itemImageAspect
    // The thumbnail is still to come: it has a URL, and is neither ready nor failed (GridRow counts these).
    final readonly property bool thumbPending: cell.itemThumbUrl !== "" && thumb.status !== Image.Ready && thumb.status !== Image.Error
    // A turn changes the item's shape.
    width: cell.itemAspect * cell.rowHeight
    height: cell.rowHeight

    // ThumbHash placeholder (made after the thumbnail) until the thumbnail is opaque. It stays under the thumbnail while the
    // thumbnail fades in: hiding it as soon as the thumbnail is ready would show the empty frame behind it for the fade.
    Image {
        anchors.fill: parent
        // Cropped as the thumbnail is, so the two line up when they swap.
        fillMode: Image.PreserveAspectCrop
        source: cell.loadNow ? cell.itemThumbhashUrl : ""
        asynchronous: true
        smooth: true
        visible: thumb.opacity < 1
    }
    Image {
        id: thumb
        // Found by tst_gridcell_fade.qml, which sets the fade.
        objectName: "thumb"
        anchors.fill: parent
        // Files not imported yet have no size: their cell is square until they are.
        fillMode: Image.PreserveAspectCrop
        clip: true
        asynchronous: true
        retainWhileLoading: true
        smooth: true
        mipmap: true
        // A thumbnail on show: ready, and not failed or cleared since. A thumbnail that is replaced keeps its place while the
        // new one loads (retainWhileLoading), so the fade stays at 1 for it: the old picture does not fade out.
        property bool shown: false
        // A failed thumbnail is asked for again (retryTimer), for as long as it fails; a ready one resets the count.
        property int retries: 0
        onStatusChanged: {
            if (status === Image.Ready) {
                shown = true;
                retries = 0;
                retryTimer.stop();
            } else if (status === Image.Error) {
                shown = false;
                // A drive that isn't connected, or isn't read yet, is not asked again until it is online (see volumeState): the
                // timer would ask every 1 to 15 s, and log each time.
                if (cell.volumeState === 0)
                    retryTimer.restart();
            } else if (status === Image.Null) {
                shown = false;
                retryTimer.stop();
            }
        }
        // The fade in, from 0 to 1 once the thumbnail is ready.
        property real fade: shown ? 1 : 0
        Behavior on fade {
            NumberAnimation {
                duration: 120
                easing.type: Easing.OutCubic
            }
        }
        // The fade's last stretch shows as 1. Qt's software renderer (offscreen runs and the screenshots) ignores an
        // opacity within 1e-5 of the one it has (qFuzzyCompare in QSGSoftwareRenderableNode::setOpacity, Qt 6.12): a
        // frame of the fade at 0.999996 kept it there, under QML's final 1, and the thumbnail was drawn at alpha 254
        // (every channel from 128 one lower) in about one run in ten. From 0.999 the final 1 is far outside that
        // tolerance, and the step is invisible.
        opacity: fade < 0.999 ? fade : 1
    }
    // An animated image plays over its still while its row plays it (and only then: the player is made and dropped with
    // it). Over a white backing, as the still is flattened onto white, once a frame is drawn.
    Loader {
        id: animated
        anchors.fill: parent
        active: cell.itemAnimated && cell.itemPlays && cell.itemFileId > 0
        sourceComponent: Component {
            Item {
                id: anim
                anchors.fill: parent
                property bool drawn: false
                Rectangle {
                    anchors.fill: parent
                    color: Theme.animatedBacking
                    visible: anim.drawn
                }
                TurnedVideoOutput {
                    id: video
                    anchors.fill: parent
                    swapsAxes: cell.itemPlayerTurns % 2 === 1
                    turns: cell.itemPlayerTurns
                    mirrored: cell.itemPlayerMirrored
                    fillMode: VideoOutput.PreserveAspectCrop
                }
                AnimationPlayer {
                    objectName: "cellAnimation"
                    fileId: cell.itemFileId
                    // The thumbnail's height: the frames are as sharp as the still, and small in memory.
                    height: Math.round(cell.rowHeight)
                    Component.onCompleted: setSink(video.videoSink)
                }
                Connections {
                    target: video.videoSink
                    function onVideoFrameChanged() {
                        anim.drawn = true;
                    }
                }
            }
        }
    }
    // A rejected photo looks rejected: its thumbnail is dimmed under a scrim, a separate rectangle and not the thumbnail's
    // opacity (see the fade above). It is declared before the failed mark, the borders, the outline and the badges, so
    // those stay undimmed. 1 is the reject's verdict code.
    Rectangle {
        anchors.fill: parent
        color: Theme.rejectedScrim
        visible: cell.verdict === 1
    }
    // Asks again for a thumbnail that failed. Qt does not request an unchanged source again after an error (setSource
    // returns when the URL is the same), so the source is set again: a file that was unreadable for a moment (an offline
    // drive, a file another process holds) is read once it is. Qt does re-request on a device pixel ratio change by itself
    // (QQuickImageBase::itemChange calls load()). The wait is 1 s, doubling, capped at 15 s, and it goes on while the
    // thumbnail fails; a row that is pooled (off the view) has no source, so it stops there. A new URL starts over (the
    // Connections below).
    Timer {
        id: retryTimer
        repeat: false
        interval: Math.min(1000 * Math.pow(2, Math.min(thumb.retries, 4)), 15000)
        onTriggered: {
            thumb.retries++;
            cell.askAgain();
        }
    }
    // Asks for the thumbnail again: the binding to the source is off while it is set by hand, so the same URL is asked for
    // again (the source is cleared first, or Qt keeps the error).
    function askAgain() {
        cell.retrying = true;
        thumb.source = "";
        thumb.source = cell.thumbSource();
        cell.retrying = false;
    }
    // The drive came back, or was read: a thumbnail that failed before is asked for at once, and its retries start over. Away
    // again, the retries stop (see thumb's status).
    onVolumeStateChanged: {
        if (cell.volumeState === 0) {
            if (thumb.status === Image.Error) {
                thumb.retries = 0;
                retryTimer.stop();
                cell.askAgain();
            }
        } else {
            retryTimer.stop();
        }
    }
    Connections {
        target: cell
        function onItemThumbUrlChanged() {
            thumb.retries = 0;
            retryTimer.stop();
        }
    }
    // A thumbnail that won't load (it doesn't decode, or its original can't be read): an error mark in its place, a red
    // circle with a white cross, drawn with shapes so no font is needed. The placeholder under it is blank for such a file
    // (no ThumbHash, so a transparent image), so the cell would be empty.
    Item {
        objectName: "failed"
        anchors.centerIn: parent
        // Not for a drive that isn't connected: the file isn't broken, it is away (the cell's mark says so). Nor for one that
        // isn't read yet.
        visible: thumb.status === Image.Error && cell.volumeState === 0
        width: Math.round(Math.min(cell.width, cell.height) / 3)
        height: width
        Rectangle {
            anchors.fill: parent
            radius: width / 2
            color: Theme.errorText
        }
        Rectangle {
            anchors.centerIn: parent
            width: parent.width * 0.5
            height: Math.max(2, parent.width * 0.12)
            radius: height / 2
            color: Theme.errorMark
            rotation: 45
        }
        Rectangle {
            anchors.centerIn: parent
            width: parent.width * 0.5
            height: Math.max(2, parent.width * 0.12)
            radius: height / 2
            color: Theme.errorMark
            rotation: -45
        }
    }
    // B: the borders over the thumbnail, placed as PreserveAspectCrop paints it.
    Item {
        anchors.fill: parent
        clip: true
        visible: cell.showBorders && cell.content.width > 0
        BorderOverlay {
            readonly property bool wider: cell.imageAspect > cell.width / cell.height
            width: wider ? cell.height * cell.imageAspect : cell.width
            height: wider ? cell.height : cell.width / cell.imageAspect
            x: (cell.width - width) / 2
            y: (cell.height - height) / 2
            kept: cell.content
            marked: cell.bordersMarked
            lineWidth: 1
        }
    }
    Rectangle {
        anchors.fill: parent
        color: "transparent"
        objectName: "selectionFrame"
        border.color: cell.keysOn ? Theme.selectionOutline : Theme.selectionOutlineIdle
        border.width: 3
        visible: cell.item === cell.current
    }
    // Borders found (grey: marked as not a border).
    Label {
        anchors.left: parent.left
        anchors.top: parent.top
        anchors.margins: 4
        visible: cell.content.width > 0
        text: "▭"
        font.family: Theme.symbolFamily
        font.pixelSize: 12
        font.bold: true
        font.strikeout: cell.bordersMarked
        color: cell.bordersMarked ? Theme.borderMarkedTint : Theme.borderTint
        padding: 1
        leftPadding: 4
        rightPadding: 4
        background: Rectangle {
            color: Theme.scrimBacking
            radius: 3
        }
    }
    // The bottom-left badges: the rating, the verdict and the fix mark, in one row. A hidden badge takes no room in it, and
    // the row is clipped to the cell, so the three together stay in a narrow cell.
    Row {
        objectName: "badges"
        anchors.left: parent.left
        anchors.bottom: parent.bottom
        anchors.margins: 4
        // Narrowed by the drive's mark while it shows, which sits in the bottom-right corner (the badges would run under it).
        width: Math.max(0, cell.width - 8 - cell.markSpace)
        clip: true
        spacing: 2
        Text {
            textFormat: Text.PlainText
            visible: cell.rating > 0
            // No text for no rating: a hidden text is laid out all the same, and ☆ (no rating) is no emoji. The ratings shown
            // are emoji, in the emoji font (Theme.emojiFamily).
            text: cell.rating > 0 ? Ratings.symbol(cell.rating) : ""
            font.family: Theme.emojiFamily
            style: Text.Outline
            styleColor: Theme.textOutline
            font.pixelSize: 16
        }
        // The verdict and the fix mark are emoji (Theme.emojiFamily), capped to the cell's width.
        Text {
            textFormat: Text.PlainText
            visible: cell.verdict > 0
            text: cell.verdict > 0 ? Ratings.verdictSymbol(cell.verdict) : ""
            font.family: Theme.emojiFamily
            width: Math.max(0, Math.min(implicitWidth, cell.width - 8))
            fontSizeMode: Text.HorizontalFit
            minimumPixelSize: 10
            style: Text.Outline
            styleColor: Theme.textOutline
            font.pixelSize: 16
        }
        Text {
            textFormat: Text.PlainText
            visible: cell.fix
            text: cell.fix ? Ratings.fixSymbol() : ""
            font.family: Theme.emojiFamily
            width: Math.max(0, Math.min(implicitWidth, cell.width - 8))
            fontSizeMode: Text.HorizontalFit
            minimumPixelSize: 10
            style: Text.Outline
            styleColor: Theme.textOutline
            font.pixelSize: 16
        }
    }
    // Animated images (and, later, videos) say so.
    Label {
        textFormat: Text.PlainText
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: 4
        visible: cell.badge.length > 0
        text: cell.badge
        font.pixelSize: 11
        font.bold: true
        color: Theme.badgeText
        padding: 2
        leftPadding: 4
        rightPadding: 4
        background: Rectangle {
            color: Theme.scrimBacking
            radius: 3
        }
    }
    // The drive's mark, in the bottom-right corner: a cloud with a slash, for a file whose drive isn't connected. It is hidden
    // under 48 px wide (too small for it), and made asynchronously (a mount change can show it on hundreds of cells at once).
    // Its place is pixel-snapped, so the picture's edges fall on pixels.
    Loader {
        id: volumeMark
        objectName: "volumeMark"
        asynchronous: true
        active: cell.volumeAway && cell.width >= 48
        // The mark's size (VolumeOfflineMark: a 22 px picture in its scrim), fixed here so the room the badges leave does not wait
        // for the mark to load.
        width: 26
        height: 26
        x: Math.round(cell.width - width - 4)
        y: Math.round(cell.height - height - 4)
        sourceComponent: VolumeOfflineMark {}
    }
    // The room the mark takes from the badges' row (see that row), while it shows.
    readonly property real markSpace: volumeMark.active ? volumeMark.width + 4 : 0
    // The mark's note: reported when the pointer comes onto the mark, and withdrawn when it leaves the mark or the cell. The
    // mark is found by its geometry, not by a handler of its own: the cell's MouseArea is the last item, over everything.
    HoverHandler {
        id: cellHover
        readonly property bool onMark: cellHover.hovered && volumeMark.active && cellHover.point.position.x >= volumeMark.x
            && cellHover.point.position.x < volumeMark.x + volumeMark.width && cellHover.point.position.y >= volumeMark.y
            && cellHover.point.position.y < volumeMark.y + volumeMark.height
        onOnMarkChanged: {
            if (cellHover.onMark) {
                const at = volumeMark.mapToItem(null, 0, 0);
                cell.volumeHovered(cell.item, cell.volumeNote, at.x, at.y);
            } else {
                cell.volumeLeft(cell.item);
            }
        }
    }
    // The cell's name for a screen reader (plan 5.9): its rating, verdict and fix mark in words, joined. The file's name is
    // not in the row's values yet, so it is not read. Its drive's note is the description (while the drive isn't connected).
    readonly property var verdictWords: ["", "ui-verdict-reject", "ui-verdict-maybe", "ui-verdict-pick"]
    readonly property string photoName: {
        const parts = [];
        if (cell.itemRating > 0)
            parts.push(cell.words.phrase("ui-stars", cell.itemRating, cell.words.count(cell.itemRating), ""));
        if (cell.itemVerdict > 0 && cell.itemVerdict < cell.verdictWords.length)
            parts.push(cell.words.text(cell.verdictWords[cell.itemVerdict]));
        if (cell.itemFix)
            parts.push(cell.words.text("ui-fix"));
        return parts.join(", ");
    }
    readonly property bool isCurrent: cell.item === cell.current
    Accessible.role: Accessible.ListItem
    Accessible.name: cell.photoName
    Accessible.selected: cell.isCurrent
    // A change of photo is announced: an arrow moves no focus, so a reader would otherwise say nothing (plan 5.9). The cell that
    // becomes the current one says its name. Not checked by a harness: Qt does not report an announcement to the tests.
    onIsCurrentChanged: {
        if (cell.isCurrent)
            Accessible.announce(cell.photoName);
    }
    Accessible.description: cell.volumeNote

    // A press counts only for the use of the row it was made in (rowUse): a row can be taken out of the view with the mouse held
    // on it, and used again elsewhere.
    MouseArea {
        property int pressedUse: -1
        anchors.fill: parent
        onPressed: pressedUse = cell.rowUse
        onClicked: if (pressedUse === cell.rowUse)
            cell.cellClicked(cell.item)
        onDoubleClicked: if (pressedUse === cell.rowUse)
            cell.cellDoubleClicked(cell.item)
    }
}
