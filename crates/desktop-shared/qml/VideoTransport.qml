// Video transport: play/pause, position (drag to seek), sound; just above the rating bar, which is not a sibling to
// anchor to (both are 12 px plus their height from the bottom). It reads the time through its own Words facade.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery

Rectangle {
    id: transport

    // The player's state (MediaView's player): whether it plays, its position and duration (ms), and whether it seeks.
    required property bool playing
    required property real position
    required property real duration
    required property bool seekable
    required property bool showTransport
    // The rating bar's height (the transport sits above it).
    required property real barHeight
    required property bool muted
    required property real volume

    signal playRequested
    signal muteRequested
    signal volumeRequested(real value)
    // A position dragged to (ms).
    signal seekRequested(real ms)

    Words {
        id: words
    }

    // A playback position: m:ss, or h:mm:ss from an hour.
    function time(ms: real): string {
        return words.timecode(Math.floor(ms / 1000));
    }

    onPositionChanged: seek.follow()

    visible: showTransport
    anchors.horizontalCenter: parent.horizontalCenter
    anchors.bottom: parent.bottom
    anchors.bottomMargin: 12 + barHeight + 8
    width: Math.min(parent.width - 40, 900)
    height: transportRow.implicitHeight + 8
    radius: 8
    color: Theme.scrimBacking

    // The transport takes the clicks that miss its controls (the times, the gaps, a seek bar that cannot seek): they must
    // not reach the viewer, where a tap toggles zen. Below the row, so the controls still take theirs.
    MouseArea {
        anchors.fill: parent
    }

    RowLayout {
        id: transportRow
        anchors.fill: parent
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        spacing: 8
        KeyToolButton {
            // ⏸ with VS16 (U+FE0F), the emoji; ▶ a symbol.
            text: transport.playing ? "⏸️" : "▶"
            font.family: transport.playing ? Theme.emojiFamily : Theme.symbolFamily
            font.pixelSize: 18
            // A Tab stop. The transport hides (zen), and the focus guard gives the keys back when the button that has them
            // hides. K plays and pauses from the keys, and the sliders stay out of the chain: a focused slider takes the
            // arrows, which step the viewer.
            focusPolicy: Qt.TabFocus
            onClicked: transport.playRequested()
            ToolTip.visible: hovered
            ToolTip.text: words.text("ui-play-pause")
            Accessible.name: ToolTip.text
        }
        Label {
            textFormat: Text.PlainText
            text: transport.time(transport.position)
            color: Theme.paletteText
        }
        KeySlider {
            id: seek
            objectName: "seekSlider"
            Accessible.name: words.text("ui-position")
            Layout.fillWidth: true
            from: 0
            to: Math.max(1, transport.duration)
            enabled: transport.seekable
            // See the play button: the arrow keys step the viewer, not this slider.
            focusPolicy: Qt.NoFocus
            onMoved: transport.seekRequested(value)
            // Follows the playback, except while it is held: the press and the drag are the user's, and the player's report
            // of the seek takes over from them. A Binding that let go of `value` while held put back what it had before (0)
            // as the press began, and the old place as it ended, until the player caught up. The duration follows too: a new
            // `to` clamps the value, and a later, longer one does not give it back.
            function follow(): void {
                if (!seek.pressed)
                    seek.value = transport.position;
            }
            Component.onCompleted: seek.follow()
            onToChanged: seek.follow()
        }
        Label {
            textFormat: Text.PlainText
            text: transport.time(transport.duration)
            color: Theme.paletteText
        }
        KeyToolButton {
            // Muted, or silent at zero volume: the mute flag decides the icon, so a mute at zero volume shows.
            text: transport.muted ? "🔇" : transport.volume === 0 ? "🔈" : "🔊"
            font.family: Theme.emojiFamily
            font.pixelSize: 16
            focusPolicy: Qt.TabFocus
            onClicked: transport.muteRequested()
            ToolTip.visible: hovered
            ToolTip.text: words.text("ui-mute")
            Accessible.name: ToolTip.text
        }
        KeySlider {
            Accessible.name: words.text("ui-volume")
            from: 0
            to: 1
            value: transport.volume
            focusPolicy: Qt.NoFocus
            onMoved: transport.volumeRequested(value)
            Layout.preferredWidth: 100
        }
    }
}
