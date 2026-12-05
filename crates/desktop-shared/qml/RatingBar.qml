// Rating bar: a rating app's symbols, the current rating ringed; clicking one rates it and stays on the picture. It also
// holds the find-similar button, the border mark (N), the turns (R, Shift+R), the fix toggle (E) and the verdict buttons
// (reject, maybe, pick). An unlit verdict button sets its verdict and moves on, a lit one clears it and stays; the fix
// toggle moves on. It asks for each change through a signal; the Viewer does it.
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
    // The shown item's verdict (1 reject, 2 maybe, 3 pick, 0 none) and whether it needs work: the buttons show them.
    required property int verdict
    required property bool fix

    signal rateRequested(int r)
    // A verdict button's click: its verdict (1 reject, 2 maybe, 3 pick), or 0 to clear the verdict that is lit.
    signal verdictRequested(int v)
    signal turnRequested(int d)
    // The border mark is toggled by the window's toggle (Shell.toggleBorderMark), which reads the mark the writes queued
    // before this press leave, so the button asks for the toggle and no value.
    signal borderMarkRequested
    // The fix toggle is likewise the window's (Shell.toggleFixInViewer), so it asks for the toggle with no value.
    signal fixRequested
    signal findSimilarRequested

    anchors.horizontalCenter: parent.horizontalCenter
    anchors.bottom: parent.bottom
    anchors.bottomMargin: 12
    width: barRow.implicitWidth + 16
    height: barRow.implicitHeight + 8
    radius: height / 2
    color: Theme.scrimBacking

    // A second click on the same advancing or clearing button within the double-click time is the second half of a double
    // click: it is not a second verdict (the viewer has moved on to the next picture by then). `lastClick` names the button
    // by its verdict's code, 4 for the fix toggle.
    property int lastClick: 0
    Timer {
        id: clickGuard
        interval: Application.styleHints.mouseDoubleClickInterval
    }

    // Whether a click on the button `key` is taken: a second one on the same button within the interval is not.
    function takeClick(key: int): bool {
        if (clickGuard.running && bar.lastClick === key)
            return false;
        clickGuard.restart();
        bar.lastClick = key;
        return true;
    }

    // A verdict button's click: a lit one clears (and stays on the picture), an unlit one sets its verdict (and moves on).
    function verdictClicked(v: int) {
        if (!bar.takeClick(v))
            return;
        bar.verdictRequested(bar.verdict === v ? 0 : v);
    }

    function fixClicked() {
        if (bar.takeClick(4))
            bar.fixRequested();
    }

    // The tooltip of a verdict button: what it does, with its key. A lit one clears.
    function verdictTip(v: int, lit: bool): string {
        if (lit)
            return words.text("ui-clear-verdict-tooltip");
        switch (v) {
        case 1:
            return words.text("ui-reject-tooltip");
        case 2:
            return words.text("ui-maybe-tooltip");
        default:
            return words.text("ui-pick-tooltip");
        }
    }

    // The bar takes the clicks that miss its buttons: one between them must not reach the viewer, where a tap toggles zen
    // and a double tap fit ↔ 1:1. Below the row, so the buttons still take theirs.
    MouseArea {
        anchors.fill: parent
    }

    // Every button of the bar is round: lit while hovered or focused by Tab, ringed while on (the current rating, the
    // border mark, the verdict, the fix mark). Its tooltip shows for the focus as well as the pointer.
    component BarButton: ToolButton {
        id: barButton
        property bool ringed: false
        font.pixelSize: 22
        // The buttons take the keyboard by Tab only, not by a click: a click must not leave the focus on a button, where
        // Space would press it (on the next picture) instead of the viewer stepping.
        focusPolicy: Qt.TabFocus
        ToolTip.visible: hovered || visualFocus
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
        // The fix mark: ringed while the item needs work. It moves on, lit or not.
        BarButton {
            id: fixButton
            text: Ratings.fixSymbol()
            font.family: Theme.emojiFamily
            ringed: bar.fix
            ToolTip.text: bar.fix ? words.text("ui-clear-fix-tooltip") : words.text("ui-fix-tooltip")
            Accessible.name: ToolTip.text
            Accessible.checkable: true
            Accessible.checked: ringed
            onClicked: bar.fixClicked()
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
                onClicked: bar.rateRequested(star.index)
            }
        }
        // The verdict buttons, by their codes: 1 reject, 2 maybe, 3 pick. Ringed while the shown item has that verdict.
        Repeater {
            model: 3
            BarButton {
                id: verdictButton
                required property int index
                // The verdict's code is the index plus one: 1 reject, 2 maybe, 3 pick.
                readonly property int verdictCode: verdictButton.index + 1
                text: Ratings.verdictSymbol(verdictButton.verdictCode)
                font.family: Theme.emojiFamily
                ringed: bar.verdict === verdictButton.verdictCode
                ToolTip.text: bar.verdictTip(verdictButton.verdictCode, verdictButton.ringed)
                Accessible.name: ToolTip.text
                Accessible.checkable: true
                Accessible.checked: ringed
                onClicked: bar.verdictClicked(verdictButton.verdictCode)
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
