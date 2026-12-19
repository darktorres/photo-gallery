// The window's content while the app opens, when that takes a while (OpeningView shows it after a moment): the step in plain
// words, a bar (moving without a share when the step can't tell how far it is), the count, the time so far, and that closing the window
// is safe. Once the window was closed it says only that it is closing. Display only: the values are the opening's (Startup).
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import pg.gallery

Item {
    id: preparing
    Words {
        id: words
    }

    // The step in progress, in words.
    property string step: ""
    // How far the step is, in words; empty when it can't tell.
    property string count: ""
    // How far the step is, from 0 to 1; below 0 when it can't tell.
    property real fraction: -1
    // The whole seconds since the opening began.
    property int elapsed: 0
    // The window was closed: the opening is being stopped.
    property bool closing: false

    // The parts, for the tests.
    property alias stepLabel: stepItem
    property alias bar: barItem
    property alias countLabel: countItem
    property alias elapsedLabel: elapsedItem
    property alias safeLabel: safeItem

    Column {
        anchors.centerIn: parent
        width: Math.min(560, preparing.width - 64)
        spacing: 14

        Label {
            id: stepItem
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            textFormat: Text.PlainText
            font.pixelSize: 20
            text: preparing.closing ? words.text("ui-closing") : preparing.step
            Accessible.role: Accessible.StatusBar
        }

        ProgressBar {
            id: barItem
            width: parent.width
            indeterminate: preparing.closing || preparing.fraction < 0
            value: Math.max(0, preparing.fraction)
        }

        Item {
            width: parent.width
            height: Math.max(countItem.implicitHeight, elapsedItem.implicitHeight)
            visible: !preparing.closing

            Label {
                id: countItem
                anchors.left: parent.left
                textFormat: Text.PlainText
                color: Theme.paletteText
                text: preparing.count
            }
            Label {
                id: elapsedItem
                anchors.right: parent.right
                textFormat: Text.PlainText
                color: Theme.hintText
                text: words.phrase("ui-preparing-elapsed", 0, words.timecode(preparing.elapsed), "")
            }
        }

        Label {
            id: safeItem
            width: parent.width
            visible: !preparing.closing
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            color: Theme.captionText
            text: words.text("ui-preparing-safe")
        }
    }
}
