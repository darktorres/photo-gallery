// A result of the Yandex search, in YandexPanel's justified layout: its picture with its size, and a check badge when
// it is picked. The tile is a delegate of the search's results model (YandexSearch), so its roles are what it shows,
// its frame (where and how big it is in its group's block) included. A click toggles the pick, Shift-click gives every
// result from the last one clicked to this one that one's state (`rangeTo`). A click picks at once; a double-click shows
// it at full size (`previewRequested`) and takes back the pick its first click made. The keys are the group's, not the
// tile's (YandexPanel): a group is one Tab stop, and the result it holds the keys on is drawn with a frame (`keyed`). The
// menu (Mark unavailable) opens where Qt's ContextMenu asks: the right button and the menu key.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtMultimedia
import pg.gallery
import pg.gallery.media

Item {
    id: tile

    Words {
        id: words
    }
    // The result holds the group's keys: a frame, as the keyboard's place.
    property bool keyed: false

    // The result's index in the search (its row): the other sizes first, then the similar images.
    required property int index
    // The roles: whether it is picked, its picture's URL (`""` until the search has it), and its size in pixels: its
    // file's, as it decodes (0 until the file is in; Yandex's stated size is never shown).
    required property bool picked
    required property string thumb
    required property int imageWidth
    required property int imageHeight
    // The frame the layout gave it (YandexSearch's frame roles): its place in its group's block, and its size.
    required property real frameX
    required property real frameY
    required property real frameWidth
    final required property real frameHeight
    // Whether it is one of the other sizes (the first group); the panel shows each group's tiles by it.
    required property bool isOther

    // The animation: the result's original URL ("" for a still), its file's turn and mirror (Orientation::parts), and
    // whether the panel lets tiles play now (the list is at rest, and the preview is closed).
    required property string animationUrl
    required property bool mirrored
    required property int turns
    required property bool mayPlay
    // The tile's block in the list's content (its group's top), and the list's scroll and height: a tile plays only while
    // it is on screen (or a row's height from it).
    required property real blockY
    required property real viewTop
    required property real viewHeight

    // The tile's top in the list's content, and whether it is on screen with a row's margin either side. The panel reads the top
    // and the frame's height through its cast of the tile (`final`, as the frame's size is a role).
    final readonly property real contentTop: tile.blockY + tile.frameY
    readonly property bool onScreen: tile.contentTop + tile.frameHeight >= tile.viewTop - tile.frameHeight && tile.contentTop <= tile.viewTop + tile.viewHeight + tile.frameHeight
    // The tile plays its animation: an animated result, shown, on screen, with the panel allowing it.
    readonly property bool playing: tile.visible && tile.animationUrl !== "" && tile.mayPlay && tile.onScreen

    // The result for a screen reader (plan 5.9): its size, once the file is in, and whether it is picked. Its picture is not
    // read; a click toggles the pick, which is what the state says.
    readonly property string resultName: tile.nameOf()
    function nameOf(): string {
        const size = tile.imageWidth > 0 ? tile.imageWidth + "×" + tile.imageHeight : "";
        const picked = tile.picked ? words.text("ui-picked") : "";
        // The size and the state, comma-separated where both are said.
        return size !== "" && picked !== "" ? size + ", " + picked : size + picked;
    }
    Accessible.role: Accessible.ListItem
    Accessible.name: tile.resultName
    Accessible.checkable: true
    Accessible.checked: tile.picked

    signal toggled(int item)
    signal rangeTo(int item)
    signal previewRequested(int item)
    // The menu's "Mark as unavailable": the picture is taken off the grid here and in every later search.
    signal markRequested(int item)

    x: tile.frameX
    y: tile.frameY
    width: tile.frameWidth
    height: tile.frameHeight

    Image {
        objectName: "thumb"
        anchors.fill: parent
        // The panel shows each group with its own Repeater over the whole model, so a tile of the other group is hidden
        // here and loads no picture. The picture is asked for once the result's file is in (`thumb` is "" until then), and
        // the provider answers a request for a kept file at once: no tile waits for another tile's download.
        source: tile.visible ? tile.thumb : ""
        sourceSize.width: 320
        sourceSize.height: 320
        fillMode: Image.PreserveAspectFit
        asynchronous: true
    }
    // An animated result plays over its still while the tile `playing` (the loader's player and output are made then and
    // dropped after, so only the tiles on screen hold a player). Over a white backing, as the still is flattened onto
    // white, once a frame is drawn: the still then gives way to the animation.
    Loader {
        id: animated
        anchors.fill: parent
        active: tile.playing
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
                    swapsAxes: tile.turns % 2 === 1
                    turns: tile.turns
                    mirrored: tile.mirrored
                    fillMode: VideoOutput.PreserveAspectCrop
                }
                ResultAnimationPlayer {
                    url: tile.animationUrl
                    height: Math.round(tile.frameHeight)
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
    // The keyboard's place: a frame while the group holds the keys on this result.
    Rectangle {
        anchors.fill: parent
        color: "transparent"
        border.color: Theme.pickedBadge
        border.width: 2
        visible: tile.keyed
    }
    // Picked: a check in the accent colour, in the top-right corner.
    Rectangle {
        anchors.top: parent.top
        anchors.right: parent.right
        anchors.margins: 6
        width: 22
        height: 22
        radius: 11
        color: Theme.pickedBadge
        visible: tile.picked
        Label {
            anchors.centerIn: parent
            text: "✓"
            font.family: Theme.symbolFamily
            color: Theme.pickedText
            font.pixelSize: 13
            font.bold: true
        }
    }
    // The size, on a dark backing: the picture under it may be light or dark.
    Rectangle {
        anchors.left: parent.left
        anchors.bottom: parent.bottom
        anchors.margins: 6
        width: caption.implicitWidth + 10
        height: caption.implicitHeight + 4
        radius: 3
        color: Theme.captionBacking
        visible: caption.text !== ""
        Label {
            id: caption
            textFormat: Text.PlainText
            anchors.centerIn: parent
            text: tile.imageWidth > 0 ? tile.imageWidth + "×" + tile.imageHeight : ""
            color: Theme.tileCaption
            font.pixelSize: 11
        }
    }
    // A plain click picks at once. Qt emits `clicked` for the first click of a double click only, so a double click (which
    // opens the preview) takes back the pick that first click made, and `firstClick` marks the time in which the second
    // click can come: the double-click time.
    Timer {
        id: firstClick
        interval: Application.styleHints.mouseDoubleClickInterval
    }
    // A Shift-click range-picks, which a double click can't take back, so it waits out the double-click time; a double click
    // (whose modifiers may differ from the first click's) cancels it.
    Timer {
        id: shiftSettle
        interval: Application.styleHints.mouseDoubleClickInterval
        onTriggered: tile.rangeTo(tile.index)
    }
    MouseArea {
        anchors.fill: parent
        cursorShape: Qt.PointingHandCursor
        onClicked: mouse => {
            if ((mouse.modifiers & Qt.ShiftModifier) !== 0) {
                shiftSettle.restart();
            } else {
                tile.toggled(tile.index);
                firstClick.restart();
            }
        }
        onDoubleClicked: mouse => {
            if (firstClick.running)
                tile.toggled(tile.index);
            firstClick.stop();
            shiftSettle.stop();
            tile.previewRequested(tile.index);
        }
    }
    // The menu with the one action, so a stray click cannot mark a picture: Qt's ContextMenu opens it for the right button
    // and the menu key (and Shift+F10, which no key handler sees on Windows).
    KeyMenu {
        id: tileMenu
        KeyMenuItem {
            text: words.text("ui-mark-unavailable")
            onTriggered: tile.markRequested(tile.index)
        }
    }
    ContextMenu.menu: tileMenu
}
