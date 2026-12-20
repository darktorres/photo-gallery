// Everything over the picture (the root hides it in zen mode): the counter, the key hint, the close button, the line
// about the item (its rating, zoom, modes and state) and the rating bar. It asks the root for each action through a
// signal. The key hint comes from the KeyMap facade, the zoom from the Viewport facade.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery
import pg.gallery.view

Item {
    id: hud
    Words {
        id: words
    }

    anchors.fill: parent

    required property int index
    required property int count
    required property int kind
    required property bool hasBorders
    required property bool still
    required property bool zoomable
    required property bool loupe
    // The picture could not be shown: the fit, the full-size original (1:1, the loupe) or a zoomed region of it failed.
    required property bool fitFailed
    required property bool fullFailed
    required property bool regionFailed
    // Why the fit failed, from the window (Rust's FitError codes): 0 none or the original unavailable, 2 undecodable,
    // 3 rewriting (the file was being written past the wait).
    required property int fitError
    // Quarter turns asked for but not yet in the file.
    required property int turns
    required property int rating
    required property bool borderMarked
    // The item's verdict (1 reject, 2 maybe, 3 pick, 0 none) and whether it needs work: the bar's buttons and the line.
    required property int verdict
    required property bool fix
    // A line about the item, from the gallery.
    required property string info
    // The item's drive state (0 online, 1 offline, 2 unavailable, 3 not read yet) and its note: the mark in the line, while
    // the drive is known to be away, and its tooltip.
    required property int volumeState
    required property string volumeNote
    readonly property bool volumeAway: hud.volumeState === 1 || hud.volumeState === 2
    required property string playerError
    required property Settings settings
    required property Viewport viewport

    // The rating bar's height (the root's transport sits above it).
    readonly property real barHeight: ratingBar.height

    signal closeRequested
    signal rateRequested(int r)
    signal turnRequested(int d)
    signal borderMarkRequested
    signal findSimilarRequested
    // A verdict button's click (its verdict, 0 to clear), and the fix toggle.
    signal verdictRequested(int v)
    signal fixRequested

    readonly property bool pictureFailed: fitFailed || fullFailed || regionFailed

    // The line's words for a failed picture: the fit's own cause when the fit failed, else the original (1:1, the loupe)
    // is unavailable, else a zoomed part of it could not be shown.
    function failureText(): string {
        if (hud.fitFailed) {
            switch (hud.fitError) {
            case 2:
                return words.text("ui-fit-undecodable");
            case 3:
                return words.text("ui-fit-rewriting");
            default:
                return words.text("ui-original-unavailable");
            }
        }
        if (hud.fullFailed)
            return words.text("ui-original-unavailable");
        return words.text("ui-region-failed");
    }

    KeyMap {
        id: keymap
    }

    // The counter, the key hint and the close button each sit on a dark backing. The backings take the clicks, so a click on one
    // does not toggle zen (the picture's tap does), and the words stay readable over any picture.
    Rectangle {
        id: counterBacking
        objectName: "hudCounter"
        anchors.left: parent.left
        anchors.top: parent.top
        anchors.margins: 10
        width: counterLabel.implicitWidth + 16
        height: counterLabel.implicitHeight + 8
        radius: Theme.paneRadius
        color: Theme.scrimBacking
        MouseArea {
            anchors.fill: parent
        }
        Label {
            id: counterLabel
            anchors.centerIn: parent
            textFormat: Text.PlainText
            color: Theme.captionText
            style: Text.Outline
            styleColor: Theme.textOutline
            text: words.phrase("ui-viewer-counter", 0, words.count(hud.index + 1), words.count(hud.count))
        }
    }
    // The viewer's key hint: a chip per key, its label beside it, read from the left in the keymap's order (the chips wrap
    // when the window is narrow, and the backing grows with them).
    readonly property int chipCount: keymap.viewerHintCount(hud.kind, hud.hasBorders)

    Rectangle {
        id: hintBacking
        objectName: "hudHint"
        anchors.top: parent.top
        anchors.topMargin: 6
        anchors.left: counterBacking.right
        anchors.leftMargin: 8
        anchors.right: closeBacking.left
        anchors.rightMargin: 8
        height: hintFlow.height + 8
        radius: Theme.paneRadius
        color: Theme.scrimBacking
        visible: hud.chipCount > 0
        MouseArea {
            anchors.fill: parent
        }
        Flow {
            id: hintFlow
            x: 4
            y: 4
            width: hintBacking.width - 8
            height: childrenRect.height
            spacing: 5
            Repeater {
                model: hud.chipCount
                Rectangle {
                    id: chip
                    required property int index
                    // The keymap's order, from the left: the first chip is the keymap's first key.
                    readonly property int source: chip.index
                    height: 22
                    radius: 4
                    color: Theme.chipFill
                    border.color: Theme.chipBorder
                    width: chipRow.implicitWidth + 12
                    Row {
                        id: chipRow
                        anchors.centerIn: parent
                        spacing: 5
                        Text {
                            textFormat: Text.PlainText
                            text: keymap.viewerHintKey(hud.kind, hud.hasBorders, chip.source)
                            color: Theme.chipKeyText
                            // The keys name the turns by their symbols (⟲ ⟳).
                            font.family: Theme.symbolFamily
                        }
                        Text {
                            visible: text !== ""
                            textFormat: Text.PlainText
                            text: keymap.viewerHintLabel(hud.kind, hud.hasBorders, chip.source)
                            color: Theme.chipLabelText
                            font.family: Theme.symbolFamily
                        }
                    }
                }
            }
        }
    }
    Rectangle {
        id: closeBacking
        objectName: "hudCloseBacking"
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: 4
        width: closeButton.implicitWidth + 4
        height: closeButton.implicitHeight + 4
        radius: Theme.paneRadius
        color: Theme.scrimBacking
        MouseArea {
            anchors.fill: parent
        }
        KeyToolButton {
            id: closeButton
            objectName: "hudClose"
            anchors.centerIn: parent
            text: "✕"
            font.family: Theme.symbolFamily
            Accessible.name: words.text("ui-close")
            onClicked: hud.closeRequested()
        }
    }

    // The line's text, in parts: the item, its rating (stars, in the symbol font), its verdict and its fix mark (emoji,
    // each in the emoji font, which lacks letters), a "Rejected" tag, then its zoom, modes and state. The rating, the
    // verdict and the fix mark show only when set, and each leads with a separator when something visible precedes it.
    // Each part takes no more than its width.
    component InfoText: Label {
        textFormat: Text.PlainText
        color: Theme.paletteText
        style: Text.Outline
        styleColor: Theme.textOutline
        Layout.fillWidth: true
        Layout.maximumWidth: implicitWidth
    }
    RowLayout {
        anchors.left: parent.left
        anchors.right: ratingBar.left
        anchors.verticalCenter: ratingBar.verticalCenter
        anchors.margins: 10
        spacing: 0
        InfoText {
            id: infoText
            elide: Text.ElideMiddle
            text: hud.info
        }
        InfoText {
            visible: hud.rating > 0 && infoText.text !== ""
            text: " · "
            Layout.fillWidth: false
        }
        InfoText {
            visible: hud.rating > 0
            text: hud.rating > 0 ? Ratings.symbol(hud.rating) : ""
            font.family: Theme.emojiFamily
            Layout.fillWidth: false
        }
        InfoText {
            visible: hud.verdict > 0 && (infoText.text !== "" || hud.rating > 0)
            text: " · "
            Layout.fillWidth: false
        }
        InfoText {
            visible: hud.verdict > 0
            text: hud.verdict > 0 ? Ratings.verdictSymbol(hud.verdict) : ""
            font.family: Theme.emojiFamily
            Layout.fillWidth: false
        }
        // A rejected photo says so in words too (the emoji alone is easy to miss); it follows the verdict's symbol.
        InfoText {
            visible: hud.verdict === 1
            text: words.text("ui-rejected-tag")
            leftPadding: 4
            Layout.fillWidth: false
        }
        InfoText {
            visible: hud.fix && (infoText.text !== "" || hud.rating > 0 || hud.verdict > 0)
            text: " · "
            Layout.fillWidth: false
        }
        InfoText {
            visible: hud.fix
            text: hud.fix ? Ratings.fixSymbol() : ""
            font.family: Theme.emojiFamily
            Layout.fillWidth: false
        }
        // The drive's mark, when the file's drive isn't connected: a cloud with a slash, with no words. Its note is the
        // tooltip (a plain-text one, since the note holds the drive's label) and its accessible description, so a keyboard
        // user tells offline from unavailable.
        InfoText {
            visible: hud.volumeAway && (infoText.text !== "" || hud.rating > 0 || hud.verdict > 0 || hud.fix)
            text: " · "
            Layout.fillWidth: false
        }
        VolumeOfflineMark {
            id: volumeMark
            objectName: "hudVolumeMark"
            visible: hud.volumeAway
            Layout.fillWidth: false
            Layout.alignment: Qt.AlignVCenter
            Accessible.role: Accessible.Graphic
            Accessible.description: hud.volumeNote
            HoverHandler {
                id: volumeHover
            }
        }
        InfoText {
            elide: Text.ElideRight
            // Real size is a still's mode: a video or an animation does not take it, so the line does not say it.
            text: (hud.zoomable ? " · " + Math.round(hud.viewport.zoom * 100) + "%" : "") + (hud.still && hud.settings.realSize ? " · " + words.text("ui-real-size") : "") + (hud.loupe ? " · " + words.text("ui-loupe") : "") + (hud.turns !== 0 ? " · " + words.text("ui-turning") : "") + (hud.pictureFailed ? " · " + hud.failureText() : "") + (hud.playerError !== "" ? " · " + words.phrase("ui-player-error", 0, hud.playerError, "") : "")
        }
        // The parts keep to the left.
        Item {
            Layout.fillWidth: true
        }
    }

    // The drive mark's tooltip: the note, as plain text (the note holds the drive's label).
    ToolTip {
        parent: volumeMark
        visible: volumeHover.hovered && hud.volumeAway
        contentItem: Label {
            textFormat: Text.PlainText
            text: hud.volumeNote
        }
    }

    RatingBar {
        id: ratingBar
        still: hud.still
        hasBorders: hud.hasBorders
        borderMarked: hud.borderMarked
        rating: hud.rating
        verdict: hud.verdict
        fix: hud.fix
        photo: hud.index
        onRateRequested: r => hud.rateRequested(r)
        onVerdictRequested: v => hud.verdictRequested(v)
        onFixRequested: hud.fixRequested()
        onTurnRequested: d => hud.turnRequested(d)
        onBorderMarkRequested: hud.borderMarkRequested()
        onFindSimilarRequested: hud.findSimilarRequested()
    }
}
