// One Yandex result at full size (a result tile's double-click), loaded from its URL: fitted to the window, enlarged when
// it is smaller, or 1:1 (one file pixel per screen pixel) by a click on it or the button. ←/→ step through all the
// results, Space picks or unpicks (`pickRequested`), Escape goes back to the list (the popup closes). The panel owns the search:
// it passes the URL, the size text and the pick state of the item shown.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import QtQuick.Window
import QtMultimedia
import pg.gallery
import pg.gallery.media

ModalPanel {
    id: preview
    Words {
        id: words
    }

    // The result shown (its index in the search), -1 when none.
    property int item: -1
    property bool actual: false

    // The results: the other sizes first, then the similar images.
    // The window's pixel ratio: the full picture's logical size is its pixels over it.
    required property real dpr
    required property int otherCount
    required property int similarCount
    // The item shown: its picture's URL (`""` while hidden), its file's size as text (`""` until the file is in), and
    // whether it is picked.
    required property string imageUrl
    required property string sizeText
    required property bool picked
    // The pictures of the previous and the next result ("" for none), loaded hidden so a step shows its picture at once.
    required property string prevUrl
    required property string nextUrl
    // The item's animation URL (`""` for a still), and its file's EXIF orientation: the mirror and the quarter turns the
    // still and the animation are shown with (Orientation::parts; the file's own tag, as a result's has no catalog turns).
    required property string animationUrl
    // (Not `mirrored`: a popup's own, read-only property.)
    required property bool flipped
    required property int turns
    // Whether the animation has drawn a frame: the still then gives way to it, until the item changes.
    property bool framesShown: false
    // A new item (a step, a close, another result) shows its still until its own animation draws.
    onImageUrlChanged: framesShown = false
    // Quarter turns swap the picture's sides.
    readonly property bool swapped: preview.turns % 2 === 1

    // The user asked to pick or unpick an item (`-1` for none).
    signal pickRequested(int item)
    // The user asked to mark the item's picture unavailable: it leaves the results, here and in every later search.
    signal markRequested(int item)

    readonly property int total: preview.otherCount + preview.similarCount

    // The keys: the key map (pg-client's keys) names the action.
    KeyMap {
        id: keymap
    }

    // Only an index that is a result opens: after a failed or empty search there is none, so the preview stays closed.
    function open(i: int): void {
        if (i < 0 || i >= preview.total)
            return;
        preview.item = i;
        preview.actual = false;
        wheelSteps.reset();
        preview.shown = true;
    }

    function close(): void {
        preview.shown = false;
        preview.item = -1;
    }

    // The keys are asked for (the preview opened, or the focus guard asks): the content takes them, where the arrows, Space and
    // Escape are read (`contentKey`).
    onHomeNeeded: preview.takeKeys()

    // The result shown when the preview last closed: the list gives the keys back to its tile (YandexPanel). Kept while it
    // is shown, since `item` is cleared when it closes (by Escape, by close(), or when its result is marked away).
    property int lastItem: -1
    onItemChanged: {
        if (preview.item >= 0)
            preview.lastItem = preview.item;
    }
    // Closed (by any way): says which result it showed last, so the keys go back to that tile. (Not `closed`: the popup's own
    // signal, with no item, which an override of it would clash with.)
    signal closedShowing(int item)
    onShownChanged: {
        if (!preview.shown)
            preview.closedShowing(preview.lastItem);
    }

    // The previous (-1) or next (1) result: the search wraps round its results, and says which one is shown now.
    signal stepRequested(int by)
    function step(by: int): void {
        preview.stepRequested(by);
        preview.actual = false;
    }

    // 1:1 opens on the image's middle; fitted, the content is the view, scrolled to its start. Done once the
    // content has its new size, on the next event-loop pass.
    Timer {
        id: centre
        interval: 0
        onTriggered: {
            previewView.contentX = Math.max(0, (previewView.contentWidth - previewView.width) / 2);
            previewView.contentY = Math.max(0, (previewView.contentHeight - previewView.height) / 2);
        }
    }
    onActualChanged: centre.restart()

    // The full-window fill is the preview's own, and a click on it does nothing: only Close leaves it.
    scrim: Theme.previewFill
    scrimDismisses: false
    onContentKey: e => {
        const action = keymap.panelAction(e.key, e.modifiers);
        if (action < 0)
            return;
        // A held key repeats only the actions the key map says repeat (the steps); the pick and the rest act once per press.
        if (e.isAutoRepeat && !keymap.panelRepeats(action)) {
            e.accepted = true;
            return;
        }
        switch (action) {
        case YandexPanel.PanelAction.Close:
            preview.close();
            break;
        case YandexPanel.PanelAction.StepBack:
            preview.step(-1);
            break;
        case YandexPanel.PanelAction.StepForward:
            preview.step(1);
            break;
        case YandexPanel.PanelAction.Pick:
            preview.pickRequested(preview.item);
            break;
        case YandexPanel.PanelAction.OneToOne:
            // The 1:1 button's key: the same toggle, where the picture can be zoomed (the button is off where it cannot).
            if (picture.zoomable)
                preview.actual = !preview.actual;
            break;
        }
        e.accepted = true;
    }
    // Nothing reaches the list below.
    MouseArea {
        anchors.fill: parent
        onWheel: wheel => wheel.accepted = true
    }

    RowLayout {
        id: previewBar
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: 12
        spacing: 10

        Label {
            textFormat: Text.PlainText
            text: preview.item < 0 ? "" : preview.item < preview.otherCount ? words.phrase("ui-other-size", 0, words.count(preview.item + 1), words.count(preview.otherCount)) : words.phrase("ui-similar-image", 0, words.count(preview.item - preview.otherCount + 1), words.count(preview.similarCount))
            font.bold: true
        }
        // The file's own size, upright, as the search decoded it (the tiles' size); Qt's of the loaded picture in the
        // moment before the search has it. Yandex's stated size is never shown.
        Label {
            textFormat: Text.PlainText
            text: preview.sizeText !== "" ? preview.sizeText : full.status === Image.Ready ? picture.uprightWidth + "×" + picture.uprightHeight : ""
            color: Theme.paletteText
        }
        Label {
            objectName: "stillStatus"
            textFormat: Text.PlainText
            // A failed animation says so, and the still stays: the animation player's error (its file is not kept, or
            // it decodes no frames) is shown where the still's loading and decode errors are.
            text: full.status === Image.Loading ? words.phrase("ui-loading-percent", 0, words.count(Math.round(full.progress * 100)), "") : full.status === Image.Error ? words.text("ui-cannot-decode") : animation.playerError !== "" ? words.text("ui-animation-error") : ""
            color: full.status === Image.Error || animation.playerError !== "" ? Theme.dangerText : Theme.captionText
            Layout.fillWidth: true
            elide: Text.ElideRight
        }
        // No focus for the buttons: the arrow keys and Space stay the preview's.
        KeyButton {
            // "Picked ✓": the symbol's font.
            text: preview.picked ? words.text("ui-picked") : words.text("ui-pick")
            font.family: Theme.symbolFamily
            highlighted: preview.picked
            focusPolicy: Qt.NoFocus
            onClicked: preview.pickRequested(preview.item)
        }
        KeyButton {
            text: words.text("ui-mark-unavailable")
            enabled: preview.item >= 0
            focusPolicy: Qt.NoFocus
            onClicked: preview.markRequested(preview.item)
        }
        KeyButton {
            text: preview.actual ? words.text("ui-fit") : words.text("ui-one-to-one")
            enabled: picture.zoomable
            focusPolicy: Qt.NoFocus
            onClicked: preview.actual = !preview.actual
        }
        KeyButton {
            text: words.text("ui-back")
            focusPolicy: Qt.NoFocus
            onClicked: preview.close()
        }
    }

    Flickable {
        id: previewView
        anchors.fill: parent
        anchors.topMargin: previewBar.height + 24
        anchors.leftMargin: 12
        anchors.rightMargin: 12
        anchors.bottomMargin: 12
        clip: true
        contentWidth: Math.max(width, picture.width)
        contentHeight: Math.max(height, picture.height)
        ScrollBar.vertical: ScrollBar {}
        ScrollBar.horizontal: ScrollBar {}

        // The wheel steps through the results and never scrolls the picture. Declared in the Flickable, its handler takes
        // the wheel before the Flickable scrolls (blocking by default); the content is at least the view, so it covers the
        // whole picture area in fit mode too.
        WheelStepper {
            id: wheelSteps
            onStepped: steps => preview.step(steps)
        }

        // The picture's box is upright: a quarter turn swaps its sides. The still is drawn turned inside it, as the
        // animation is (TurnedVideoOutput): the stored image is sized by its own pixels, turned and mirrored about its centre.
        Item {
            id: picture
            // Its size in logical pixels at 1:1, upright, and the scale that fits it to the view, up or down.
            readonly property int uprightWidth: preview.swapped ? full.sourceSize.height : full.sourceSize.width
            readonly property int uprightHeight: preview.swapped ? full.sourceSize.width : full.sourceSize.height
            readonly property real naturalWidth: uprightWidth / preview.dpr
            readonly property real naturalHeight: uprightHeight / preview.dpr
            readonly property real fit: naturalWidth > 0 ? Math.min(previewView.width / naturalWidth, previewView.height / naturalHeight) : 1
            // 1:1 differs from the fit: it is worth a button and a click.
            readonly property bool zoomable: Math.abs(fit - 1) > 0.01
            readonly property real zoom: preview.actual ? 1 : fit
            width: naturalWidth * zoom
            height: naturalHeight * zoom
            x: Math.max(0, (previewView.width - width) / 2)
            y: Math.max(0, (previewView.height - height) / 2)

            TapHandler {
                onTapped: if (picture.zoomable)
                    preview.actual = !preview.actual
            }

            Image {
                id: full
                // The stored picture at the picture's zoom, centred, and turned about its centre (the same rule as
                // TurnedVideoOutput: the mirror, then the turns, with the inverse turn when mirrored).
                anchors.centerIn: parent
                width: sourceSize.width / preview.dpr * picture.zoom
                height: sourceSize.height / preview.dpr * picture.zoom
                rotation: (preview.flipped ? (4 - ((preview.turns % 4) + 4) % 4) % 4 : ((preview.turns % 4) + 4) % 4) * 90
                transform: Scale {
                    origin.x: full.width / 2
                    origin.y: full.height / 2
                    xScale: preview.flipped ? -1 : 1
                }
                source: preview.imageUrl
                asynchronous: true
                // Across a step the previous picture stays until the next one is decoded (no black flash while it loads).
                retainWhileLoading: true
                smooth: true
                mipmap: true
                // Gives way to the animation's frames once they are drawn.
                visible: !preview.framesShown
            }
            // The animation's frames, turned as the still is, drawn over it once the player has a frame.
            TurnedVideoOutput {
                id: video
                anchors.fill: parent
                // Only while the animation's frames show: a frame it kept from the last item must not cover this one's still.
                visible: preview.framesShown
                swapsAxes: preview.swapped
                turns: preview.turns
                mirrored: preview.flipped
                fillMode: VideoOutput.PreserveAspectFit
            }
            ResultAnimationPlayer {
                id: animation
                objectName: "animation"
                url: preview.animationUrl
                Component.onCompleted: setSink(video.videoSink)
            }
            Connections {
                target: video.videoSink
                function onVideoFrameChanged(): void {
                    preview.framesShown = true;
                }
            }
        }
    }
    BusyIndicator {
        anchors.centerIn: previewView
        running: full.status === Image.Loading
        visible: running
    }
    // The neighbours, decoded while hidden: the same URL and cache entry as `full` (no sourceSize), so a step finds it ready.
    Image {
        visible: false
        asynchronous: true
        cache: true
        source: preview.prevUrl
    }
    Image {
        visible: false
        asynchronous: true
        cache: true
        source: preview.nextUrl
    }

    // A right press on the preview is taken here, so it never reaches a grid tile under the preview (which would mark that
    // tile's picture instead). It opens nothing itself: the menu with the one action is its ContextMenu (Qt's: the right
    // button's context menu, and the menu key), for the item shown. (The popup itself cannot carry a ContextMenu: it is
    // not an item.)
    MouseArea {
        objectName: "previewRightClick"
        anchors.fill: parent
        acceptedButtons: Qt.RightButton
        ContextMenu.menu: markMenu
    }
    KeyMenu {
        id: markMenu
        objectName: "previewMarkMenu"
        KeyMenuItem {
            text: words.text("ui-mark-unavailable")
            onTriggered: preview.markRequested(preview.item)
        }
    }
}
