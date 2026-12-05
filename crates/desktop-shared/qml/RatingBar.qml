// Rating bar: a rating app's symbols, the current rating ringed; clicking one rates and moves on. It also holds the
// find-similar button, the border mark (N) and the turns (R, Shift+R). It asks for each change through a signal; the
// Viewer does it.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery

Rectangle {
    id: bar
    Words {
        id: words
    }

    required property bool still
    required property bool hasBorders
    required property bool borderMarked
    required property int rating

    signal rateRequested(int r)
    signal turnRequested(int d)
    // The border mark is toggled by the window's toggle (Shell.toggleBorderMark), which reads the mark the writes queued
    // before this press leave, so the button asks for the toggle and no value.
    signal borderMarkRequested
    signal findSimilarRequested

    anchors.horizontalCenter: parent.horizontalCenter
    anchors.bottom: parent.bottom
    anchors.bottomMargin: 12
    width: barRow.implicitWidth + 16
    height: barRow.implicitHeight + 8
    radius: height / 2
    color: Theme.scrimBacking

    // A second click on the same star within the double-click time is the second half of a double click: it is not a second
    // rating (the viewer has moved on to the next picture by then).
    property int lastStar: -1
    Timer {
        id: starGuard
        interval: Application.styleHints.mouseDoubleClickInterval
    }

    // The bar takes the clicks that miss its buttons: one between them must not reach the viewer, where a tap toggles zen
    // and a double tap fit ↔ 1:1. Below the row, so the buttons still take theirs.
    MouseArea {
        anchors.fill: parent
    }

    // Every button of the bar is round: lit while hovered or focused by Tab, ringed while on (the current rating, the
    // border mark).
    component BarButton: ToolButton {
        id: barButton
        property bool ringed: false
        font.pixelSize: 22
        // The buttons take the keyboard by Tab only, not by a click: a click must not leave the focus on a button, where
        // Space would press it (on the next picture) instead of the viewer stepping.
        focusPolicy: Qt.TabFocus
        ToolTip.visible: hovered
        background: Rectangle {
            radius: width / 2
            color: barButton.hovered || barButton.visualFocus ? Theme.starHover : "transparent"
            border.color: Theme.starRing
            border.width: barButton.ringed ? 2 : 0
        }
    }

    RowLayout {
        id: barRow
        anchors.centerIn: parent
        spacing: 4
        BarButton {
            text: "≈"
            visible: bar.still
            ToolTip.text: words.text("ui-find-similar-tooltip")
            onClicked: bar.findSimilarRequested()
        }
        // Borders found: marked as not a border while ringed. The ring is the query's state, not the button's own: a
        // refused or failed mark leaves the button as the photo is.
        BarButton {
            text: "▭"
            visible: bar.hasBorders
            ringed: bar.borderMarked
            font.family: Theme.symbolFamily
            font.strikeout: bar.borderMarked
            ToolTip.text: bar.borderMarked ? words.text("ui-unmark-not-border") : words.text("ui-not-a-border")
            onClicked: bar.borderMarkRequested()
        }
        BarButton {
            text: "⟲"
            font.family: Theme.symbolFamily
            ToolTip.text: words.text("ui-turn-left")
            onClicked: bar.turnRequested(-1)
        }
        Repeater {
            model: 6
            BarButton {
                id: star
                required property int index
                // A compact label: ☆ for no rating, then the star count ("3 ★"), so the bar stays narrow.
                text: index === 0 ? Ratings.symbol(0) : index + " ★"
                font.family: Theme.symbolFamily
                ringed: bar.rating === index
                ToolTip.text: words.phrase("ui-stars", index, words.count(index), "")
                onClicked: {
                    if (starGuard.running && bar.lastStar === star.index)
                        return;
                    starGuard.restart();
                    bar.lastStar = star.index;
                    bar.rateRequested(star.index);
                }
            }
        }
        BarButton {
            text: "⟳"
            font.family: Theme.symbolFamily
            ToolTip.text: words.text("ui-turn-right")
            onClicked: bar.turnRequested(1)
        }
    }
}
