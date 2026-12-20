// The status bar at the bottom, one line: the selected file's info and rating (or the key hints), the write-back status, the
// inbox's toast (a click opens the inbox; an info goes by itself), the background work (TaskIndicator: one line of words, and
// its card with each lane's row), the inbox's button with its unread count, and in dev mode the log view's button. The
// selection, the write-back status and the toast give way first when the window is short, in that order, each to 120 px; the inbox
// and the log never move.
// The library calls are signals: the page makes them. A name, a path or an error is plain text: one holding markup (`<b>`)
// is shown as written, never as rich text.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery

ToolBar {
    id: bar
    Words {
        id: words
    }
    // The selection's text (the page's selectionInfo).
    required property string selection
    // The library's write-back status, and whether it failed.
    required property string writeStatus
    required property bool writeFailed
    // The inbox's toast (a notice's title; empty: none) and its level (0 info, 1 warning, 2 error), and how many of its
    // entries are unread.
    required property string toast
    required property int toastLevel
    // A new notice is announced to a screen reader as it appears (plan 5.9); the toast shows it, and it is not read twice.
    onToastChanged: {
        if (toast !== "")
            Accessible.announce(toast);
    }
    required property int unread
    // The rows of the lanes (LaneModel, src/lane_model.rs), and the task indicator's line from it: its words and its kind.
    property var laneModel: null
    property string laneSummary: ""
    property int laneSummaryKind: -1
    // The ledgers the inbox lists (Notices' `passes`): a row's failed count is a link only when its ledger has its bit.
    required property int inboxPasses
    // Dev mode is on: the log view's button shows.
    required property bool devMode
    // An info toast stays up instead of going by itself (the screenshots: no timer runs while the window settles).
    property bool toastHeld: false

    // The toast went by itself (an info, after a while).
    signal toastExpired
    signal inboxRequested
    // A row's Pause was pressed: the lane numbered `number` is to be paused (`paused`) or resumed.
    signal lanePauseRequested(int number, bool paused)
    // A row's failed count was pressed: the ledger `pass` (a LedgerKind code) opens in the inbox.
    signal laneFailedRequested(int pass)
    signal logRequested

    anchors.left: parent.left
    anchors.right: parent.right
    anchors.bottom: parent.bottom

    // The row's gap (12 px), and the room the selection, the write-back status and the toast share: the row less its margins
    // (8 px each side), the Inbox, the Log and the indicator (when they show), and the gaps between the shown items.
    readonly property real rowSpacing: 12
    // The indicator is 300 px; 160 px in a window under 1200 px.
    readonly property real indicatorWidth: bar.width < 1200 ? 160 : 300
    readonly property bool writeShown: bar.writeStatus.length > 0
    readonly property bool toastShown: bar.toast.length > 0
    readonly property bool indicatorShown: bar.laneSummary.length > 0
    readonly property bool logShown: bar.devMode
    readonly property int shownCount: 2 + (writeShown ? 1 : 0) + (toastShown ? 1 : 0) + (indicatorShown ? 1 : 0) + (logShown ? 1 : 0)
    readonly property real shareRoom: bar.availableWidth - 16 - (indicatorShown ? indicatorWidth : 0) - inboxButton.implicitWidth - (logShown ? logButton.implicitWidth : 0) - rowSpacing * (shownCount - 1)
    // What each takes in words (the write status and the toast at most 500 px, their maximum).
    readonly property real selectionNatural: selectionLabel.implicitWidth
    readonly property real writeNatural: writeShown ? Math.min(writeLabel.implicitWidth, 500) : 0
    readonly property real toastNatural: toastShown ? Math.min(toastRow.implicitWidth, 500) : 0
    // The window is short by `deficit`. The selection gives way first, then the write status, then the toast, each down to 120 px
    // (or to its words, when they are shorter); what is left of the deficit goes on to the next.
    readonly property real deficit: Math.max(0, selectionNatural + writeNatural + toastNatural - shareRoom)
    readonly property real selectionGives: Math.min(deficit, Math.max(0, selectionNatural - 120))
    readonly property real writeGives: Math.min(deficit - selectionGives, Math.max(0, writeNatural - 120))
    readonly property real toastGives: Math.min(deficit - selectionGives - writeGives, Math.max(0, toastNatural - 120))

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        RowLayout {
            objectName: "statusRow"
            Layout.fillWidth: true
            Layout.leftMargin: 8
            Layout.rightMargin: 8
            spacing: 12
            Label {
                id: selectionLabel
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.preferredWidth: bar.selectionNatural - bar.selectionGives
                elide: Text.ElideMiddle
                color: Theme.captionText
                text: bar.selection
                textFormat: Text.PlainText
            }
            // Ratings and turns on their way into the files, or why they aren't. Short windows give it 120 px, after the selection.
            Label {
                id: writeLabel
                visible: bar.writeStatus.length > 0
                text: bar.writeStatus
                textFormat: Text.PlainText
                color: bar.writeFailed ? Theme.statusWarning : Theme.captionText
                elide: Text.ElideMiddle
                Layout.minimumWidth: 0
                Layout.preferredWidth: bar.writeNatural - bar.writeGives
                Layout.maximumWidth: 500
            }
            // The newest notice, as a toast: a warning or an error stays until it is dismissed or replaced. A click, or Enter or
            // Space on it, opens the inbox: the message is a Tab stop while it shows (F50).
            Item {
                id: toastRow
                objectName: "toastRow"
                visible: bar.toast.length > 0
                Layout.minimumWidth: 0
                Layout.preferredWidth: bar.toastNatural - bar.toastGives
                Layout.maximumWidth: 500
                implicitWidth: messageRow.implicitWidth
                implicitHeight: messageRow.implicitHeight
                activeFocusOnTab: true
                Keys.onReturnPressed: bar.inboxRequested()
                Keys.onEnterPressed: bar.inboxRequested()
                Keys.onSpacePressed: bar.inboxRequested()
                Accessible.role: Accessible.Button
                Accessible.name: bar.toast
                Accessible.onPressAction: bar.inboxRequested()
                Rectangle {
                    anchors.fill: parent
                    visible: toastRow.activeFocus
                    color: "transparent"
                    border.color: Theme.selectionOutline
                }
                RowLayout {
                    id: messageRow
                    anchors.fill: parent
                    spacing: 4
                    // A warning's or an error's mark: ⚠ with VS16 (U+FE0F), the emoji, alone in the emoji font
                    // (Theme.emojiFamily).
                    Label {
                        visible: bar.toastLevel > 0
                        text: "⚠️"
                        font.family: Theme.emojiFamily
                        textFormat: Text.PlainText
                    }
                    Label {
                        text: bar.toast
                        textFormat: Text.PlainText
                        color: bar.toastLevel > 0 ? Theme.statusWarning : Theme.captionText
                        elide: Text.ElideMiddle
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        Layout.maximumWidth: implicitWidth
                    }
                    TapHandler {
                        onTapped: bar.inboxRequested()
                    }
                }
            }
            // The background work: one line of words (300 px; 160 px in a window under 1200 px), and its card above the bar.
            TaskIndicator {
                id: taskIndicator
                objectName: "taskIndicator"
                laneModel: bar.laneModel
                summary: bar.laneSummary
                summaryKind: bar.laneSummaryKind
                inboxPasses: bar.inboxPasses
                Layout.preferredWidth: bar.indicatorWidth
                onPauseRequested: (number, paused) => bar.lanePauseRequested(number, paused)
                onFailedRequested: pass => bar.laneFailedRequested(pass)
            }
            Timer {
                id: toastTimer
                objectName: "toastTimer"
                interval: 6000
                running: bar.toast.length > 0 && bar.toastLevel === 0 && !bar.toastHeld
                onTriggered: bar.toastExpired()
            }
            // A new info toast replaces the shown one while the timer runs: it goes by its own interval, not the old one's.
            Connections {
                target: bar
                function onToastChanged() {
                    if (bar.toast.length > 0 && bar.toastLevel === 0 && !bar.toastHeld)
                        toastTimer.restart();
                }
            }
            KeyButton {
                id: inboxButton
                Accessible.name: words.text("ui-inbox-title")
                flat: true
                highlighted: bar.unread > 0
                onClicked: bar.inboxRequested()
                // Fusion's background is 80 by 24 at least, even when flat and hidden: the button is only the content and its padding.
                padding: 0
                leftPadding: 6
                rightPadding: 6
                topPadding: 2
                bottomPadding: 2
                implicitWidth: implicitContentWidth + leftPadding + rightPadding
                implicitHeight: implicitContentHeight + topPadding + bottomPadding
                contentItem: RowLayout {
                    spacing: 4
                    // The bell, in the emoji font (Theme.emojiFamily); how many are unread beside it, when any are.
                    Label {
                        text: "🔔"
                        font.family: Theme.emojiFamily
                        textFormat: Text.PlainText
                        color: inboxButton.palette.buttonText
                    }
                    Label {
                        visible: bar.unread > 0
                        text: words.count(bar.unread)
                        textFormat: Text.PlainText
                        color: inboxButton.palette.buttonText
                    }
                }
            }
            KeyButton {
                id: logButton
                visible: bar.devMode
                text: words.text("ui-log")
                flat: true
                onClicked: bar.logRequested()
            }
        }
    }
}
