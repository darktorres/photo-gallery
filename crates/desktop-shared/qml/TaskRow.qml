// One task's row in the task indicator's card (TaskIndicator.qml): its drive's badge, what its pass does and how far it is, the
// bar across the row, the rate and the time left, its failed link, and its own Pause. A folder no lane reads has a row too: its
// badge warns, its line says why it has no lane, and it has no bar and no Pause. The row is the LaneModel's (src/lane_model.rs):
// each role is a required property, and a change of one is a change of this row in place, so the bar and a press in flight
// are not rebuilt. The Pause and the failed link are Tab stops only on the card's current row (`current`).
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Controls.impl
import QtQuick.Layouts
import pg.gallery

Item {
    id: taskRow
    Words {
        id: words
    }
    required property int index
    // The lane's number (-1 for the crop row and a folder with no lane, which have no Pause of their own).
    required property int number
    required property bool pausable
    // The drive's label, empty when it can't be told and for the crop row.
    required property string label
    // What the pass does and how far it is, without its rate; for a folder with no lane, why it has none.
    required property string line
    // The pass's rate and time left; empty when there is none to tell.
    required property string detail
    // What the row is doing (`RowKind` code): 0 running, 1 paused, 2 waiting, 3 unavailable.
    required property int kind
    // The pass's failed count ("2 failed"; empty when none), and the ledger its failed files are listed under (-1: none).
    required property string failed
    required property int failedPass
    required property bool paused
    // The lane is in a phase now: its bar shows.
    required property bool working
    required property real progress
    // The total is unknown.
    required property bool indeterminate
    // The ledgers the inbox lists (Notices' `passes`): the failed count is a link only when its ledger has its bit.
    required property int inboxPasses
    // The card's current row: only its Pause and failed link are Tab stops.
    property bool current: false

    readonly property bool failedLinked: failedPass >= 0 && (inboxPasses & (1 << failedPass)) !== 0
    // The Pause or Resume was pressed: the lane's own pause is to be `paused` (the opposite of what this row shows).
    signal pauseRequested(bool paused)
    // The failed count was pressed (a link only when `failedLinked`): the ledger `pass` opens in the inbox.
    signal failedRequested(int pass)

    implicitHeight: 64
    implicitWidth: 436

    // The badge's colour is the row's kind's: running is the accent, paused the warning, waiting grey, unavailable red.
    readonly property color badgeFill: kind === 0 ? Theme.accent : kind === 1 ? Theme.statusWarning : kind === 3 ? Theme.dangerFill : Theme.controlEdge

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: 12
        anchors.rightMargin: 12
        spacing: 10

        // The drive, in a square badge; a row with no label (the crop) shows a dot.
        Rectangle {
            Layout.preferredWidth: 28
            Layout.preferredHeight: 28
            Layout.alignment: Qt.AlignVCenter
            radius: Theme.tagRadius
            color: taskRow.badgeFill
            Label {
                objectName: "taskBadge"
                anchors.centerIn: parent
                text: taskRow.label.length > 0 ? taskRow.label : "•"
                textFormat: Text.PlainText
                color: Theme.badgeText
                font.pixelSize: 11
                elide: Text.ElideRight
                width: parent.width - 4
                horizontalAlignment: Text.AlignHCenter
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 4

            // A line too long for its place is whole in its tooltip.
            Label {
                id: lineLabel
                objectName: "taskLine"
                Layout.fillWidth: true
                text: taskRow.line
                textFormat: Text.PlainText
                color: Theme.paletteText
                elide: Text.ElideRight
                ToolTip.visible: lineHover.hovered && lineLabel.truncated
                ToolTip.text: taskRow.line
                HoverHandler {
                    id: lineHover
                }
            }
            // The bar across the row, while the lane works; indeterminate only for a running lane with no known total.
            ProgressBar {
                id: taskBar
                objectName: "taskBar"
                Layout.fillWidth: true
                Layout.preferredHeight: 6
                visible: taskRow.working
                value: taskRow.progress
                indeterminate: taskRow.indeterminate && !taskRow.paused
            }
            Label {
                objectName: "taskDetail"
                Layout.fillWidth: true
                visible: text.length > 0
                text: taskRow.detail
                textFormat: Text.PlainText
                color: Theme.captionText
                font.pixelSize: 11
                elide: Text.ElideRight
            }
        }

        // The pass's failed count: a link to the inbox's ledger of its files while the inbox lists it, else plain text with a
        // tooltip saying it isn't recorded yet.
        Label {
            objectName: "taskFailed"
            visible: taskRow.failed.length > 0
            text: taskRow.failed
            textFormat: Text.PlainText
            color: Theme.statusWarning
            font.underline: taskRow.failedLinked
            Accessible.role: taskRow.failedLinked ? Accessible.Link : Accessible.StaticText
            Accessible.name: taskRow.failedLinked ? words.text("ui-inbox-show-files") : taskRow.failed
            Accessible.description: taskRow.failedLinked ? "" : words.text("ui-failed-not-listed")
            ToolTip.visible: failedHover.hovered && !taskRow.failedLinked
            ToolTip.text: words.text("ui-failed-not-listed")
            HoverHandler {
                id: failedHover
                cursorShape: taskRow.failedLinked ? Qt.PointingHandCursor : Qt.ArrowCursor
            }
            TapHandler {
                objectName: "taskFailedTap"
                enabled: taskRow.failedLinked
                onTapped: taskRow.failedRequested(taskRow.failedPass)
            }
            // The link by the keyboard too, on the current row only.
            activeFocusOnTab: taskRow.failedLinked && taskRow.current
            // Once per press, and the plain key only (F41): a held Enter opens the ledger once.
            Keys.onPressed: event => {
                if (taskRow.failedLinked && (event.key === Qt.Key_Return || event.key === Qt.Key_Enter || event.key === Qt.Key_Space)) {
                    if (!event.isAutoRepeat && (event.modifiers & ~Qt.KeypadModifier) === Qt.NoModifier)
                        taskRow.failedRequested(taskRow.failedPass);
                    event.accepted = true;
                }
            }
        }

        // The Pause, or the Resume while paused: an icon, named for its drive.
        KeyButton {
            id: taskToggle
            objectName: "taskToggle"
            Layout.preferredWidth: 32
            Layout.preferredHeight: 32
            Layout.alignment: Qt.AlignVCenter
            visible: taskRow.pausable
            flat: true
            padding: 0
            activeFocusOnTab: taskRow.current
            Accessible.name: taskRow.label.length === 0 ? (taskRow.paused ? words.text("ui-resume") : words.text("ui-pause")) : (taskRow.paused ? words.phrase("ui-resume-lane", 0, taskRow.label, "") : words.phrase("ui-pause-lane", 0, taskRow.label, ""))
            contentItem: ColorImage {
                source: Theme.iconPath + (taskRow.paused ? "play.svg" : "pause.svg")
                color: Theme.paletteText
                sourceSize.width: 16
                sourceSize.height: 16
            }
            onClicked: taskRow.pauseRequested(!taskRow.paused)
        }
    }
}
