// The task indicator: the background work on one line of the status bar, and its card. The line says what the lanes do, in
// words without rates (the LaneModel's summaryText and summaryKind, src/lane_model.rs), with an icon for the most important
// kind at its left. The card lists each lane's row (TaskRow.qml). The card opens when the pointer rests on the line for 150 ms
// and closes 300 ms after the pointer has left both the line and the card. A click (or Enter or Space) pins it open and gives
// its list the keys; Escape closes it. Presses on a row are ignored for 500 ms after the rows change (a row that moved under
// the pointer is not the one the user pressed). The line is the same fill and edge as the Inbox and Log buttons.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Controls.impl
import QtQuick.Layouts
import pg.gallery

KeyButton {
    id: lineButton
    Words {
        id: words
    }

    // The LaneModel's rows (src/lane_model.rs): the card's rows.
    property var laneModel: null
    // The ledgers the inbox lists (Notices' `passes`), for the rows' failed links.
    required property int inboxPasses

    // The line's words and its icon's kind (`RowKind` code, -1 for none): the LaneModel's summaryText and summaryKind, from the
    // status bar. Empty when there is no row.
    required property string summary
    required property int summaryKind
    readonly property string iconName: lineButton.summaryKind === 1 ? "pause.svg" : lineButton.summaryKind === 2 ? "waiting.svg" : lineButton.summaryKind === 3 ? "unavailable.svg" : "running.svg"

    // A row's Pause was pressed: the lane numbered `number` is to be paused (`paused`) or resumed.
    signal pauseRequested(int number, bool paused)
    // A row's failed count was pressed: the ledger `pass` opens in the inbox.
    signal failedRequested(int pass)

    visible: lineButton.summary.length > 0
    flat: true
    Accessible.name: words.text("ui-task-title") + ": " + lineButton.summary

    // The line: the icon, then the words, elided. A Button's text is not used: its contentItem is this row.
    contentItem: RowLayout {
        spacing: 6
        ColorImage {
            Layout.alignment: Qt.AlignVCenter
            source: Theme.iconPath + lineButton.iconName
            color: Theme.paletteText
            sourceSize.width: 14
            sourceSize.height: 14
        }
        Label {
            Layout.fillWidth: true
            objectName: "taskSummary"
            text: lineButton.summary
            textFormat: Text.PlainText
            color: Theme.paletteText
            elide: Text.ElideRight
        }
    }
    padding: 0
    leftPadding: 6
    rightPadding: 6
    topPadding: 2
    bottomPadding: 2

    HoverHandler {
        id: lineHover
        onHoveredChanged: lineButton.pointerMoved()
    }

    // Pointer on the line: the card opens after 150 ms; off both the line and the card, it closes after 300 ms.
    Timer {
        id: openTimer
        objectName: "taskOpenTimer"
        interval: 150
        onTriggered: {
            if (!card.opened && (lineHover.hovered || cardHover.hovered))
                card.open();
        }
    }
    Timer {
        id: closeTimer
        objectName: "taskCloseTimer"
        interval: 300
        onTriggered: {
            if (!card.pinned && !lineHover.hovered && !cardHover.hovered)
                card.close();
        }
    }
    // The pointer moved on or off the line or the card: a card that is not pinned opens or closes after its delay.
    function pointerMoved(): void {
        if (lineHover.hovered || cardHover.hovered) {
            closeTimer.stop();
            if (!card.opened)
                openTimer.restart();
        } else {
            openTimer.stop();
            if (!card.pinned)
                closeTimer.restart();
        }
    }

    // A click or Enter or Space: the card pins open (or, pinned already, closes), and its list takes the keys.
    onClicked: {
        if (card.pinned) {
            card.close();
            return;
        }
        openTimer.stop();
        card.pinned = true;
        card.open();
        cardList.forceActiveFocus();
    }

    // The presses are ignored while the rows are moving: a row changed under the pointer is not the one pressed.
    Timer {
        id: quiet
        objectName: "taskQuietTimer"
        interval: 500
    }
    Connections {
        target: lineButton.laneModel
        ignoreUnknownSignals: true
        function onRowsInserted(): void {
            quiet.restart();
        }
        function onRowsRemoved(): void {
            quiet.restart();
        }
        function onRowsMoved(): void {
            quiet.restart();
        }
    }

    KeyPopup {
        id: card
        objectName: "taskCard"
        // The card is the line's: beside it, above the status bar, and its right edge is the line's.
        parent: lineButton
        x: lineButton.width - width
        y: -height - 6
        width: 460
        home: cardList
        // A card that closes (Escape, or a press outside it) while its list has the keys gives them back to the line.
        Connections {
            target: card
            function onClosed(): void {
                if (cardList.activeFocus)
                    lineButton.forceActiveFocus();
            }
        }

        contentItem: Item {
            implicitWidth: 460
            implicitHeight: heading.implicitHeight + 8 + Math.min(cardList.contentHeight, 5 * 64) + 16

            // The card's title and the line's words, with the same counts.
            Label {
                id: heading
                objectName: "taskHeading"
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.margins: 16
                text: words.text("ui-task-title") + "  ·  " + lineButton.summary
                textFormat: Text.PlainText
                color: Theme.paletteText
                elide: Text.ElideRight
                font.bold: true
            }

            HoverHandler {
                id: cardHover
                onHoveredChanged: lineButton.pointerMoved()
            }

            ListView {
                id: cardList
                objectName: "taskList"
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: heading.bottom
                anchors.topMargin: 8
                height: Math.min(contentHeight, 5 * 64)
                clip: true
                model: lineButton.laneModel
                currentIndex: 0
                activeFocusOnTab: true
                focusPolicy: Qt.StrongFocus
                ScrollBar.vertical: ScrollBar {}

                delegate: TaskRow {
                    id: row
                    width: cardList.width
                    inboxPasses: lineButton.inboxPasses
                    current: ListView.isCurrentItem
                    // A divider below each row but the last.
                    Rectangle {
                        anchors.bottom: parent.bottom
                        anchors.left: parent.left
                        anchors.right: parent.right
                        height: 1
                        color: Theme.divider
                        visible: row.index < cardList.count - 1
                    }
                    onPauseRequested: paused => {
                        if (!quiet.running)
                            lineButton.pauseRequested(row.number, paused);
                    }
                    onFailedRequested: pass => {
                        if (!quiet.running)
                            lineButton.failedRequested(pass);
                    }
                }

                // Up and Down move the card's current row; Escape closes a pinned card and returns the keys to the line.
                Keys.onEscapePressed: {
                    card.close();
                    lineButton.forceActiveFocus();
                }
            }
        }
    }
}
