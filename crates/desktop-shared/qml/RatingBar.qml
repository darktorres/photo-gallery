// Rating bar: six icons, the current ones ringed: ☆ (no rating) and ⭐ (the favorite) set the rating and stay on the
// picture; ❌ (reject), ❔ (maybe), ✔️ (pick) set the verdict and 🔨 toggles the fix mark, and an unlit one of those moves on
// to the next picture (a lit verdict clears and stays). It also holds the find-similar button, the border mark (N) and the
// turns (R, Shift+R). It asks for each change through a signal; the Viewer does it.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Controls.impl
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
    // The shown photo (its index in the viewer's list): a press by key ends its double-click guard when it changes.
    required property int photo

    // The pick button, for the tests.
    property alias pickButton: pickButton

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

    // A second press on the same advancing or clearing button within the double-click time is not a second verdict: a click
    // is the second half of a double click, and a key press may be the first Space on the next picture (D7). `lastClick` names
    // the button by its verdict's code, 4 for the fix toggle. A press by key ends the guard when the photo changes, so Space
    // picks photo after photo; a click keeps it the whole interval, so the second half of a double click does not land on the
    // next photo as a second verdict.
    property int lastClick: 0
    property bool lastByKey: false
    Timer {
        id: clickGuard
        interval: Application.styleHints.mouseDoubleClickInterval
    }

    onPhotoChanged: {
        if (bar.lastByKey)
            clickGuard.stop();
    }

    // Whether a press on the button `key` is taken: a second one on the same button within the interval is not. `byKey` says
    // the press came by the keyboard (the button had the keys).
    function takeClick(key: int, byKey: bool): bool {
        if (clickGuard.running && bar.lastClick === key)
            return false;
        clickGuard.restart();
        bar.lastClick = key;
        bar.lastByKey = byKey;
        return true;
    }

    // A verdict button's press: a lit one clears (and stays on the picture), an unlit one sets its verdict (and moves on).
    function verdictClicked(v: int, byKey: bool) {
        if (!bar.takeClick(v, byKey))
            return;
        bar.verdictRequested(bar.verdict === v ? 0 : v);
    }

    function fixClicked(byKey: bool) {
        if (bar.takeClick(4, byKey))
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
    component BarButton: KeyToolButton {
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
            text: ""
            visible: bar.still
            ColorImage {
                anchors.centerIn: parent
                source: Theme.iconPath + "similar.svg"
                color: Theme.paletteText
                sourceSize.width: 22
                sourceSize.height: 22
            }
            ToolTip.text: words.text("ui-find-similar-tooltip")
            Accessible.name: ToolTip.text
            onClicked: bar.findSimilarRequested()
        }
        // Borders found: marked as not a border while ringed. The ring is the query's state, not the button's own: a
        // refused or failed mark leaves the button as the photo is.
        BarButton {
            text: ""
            visible: bar.hasBorders
            ringed: bar.borderMarked
            ColorImage {
                anchors.centerIn: parent
                source: Theme.iconPath + "border.svg"
                color: Theme.paletteText
                sourceSize.width: 22
                sourceSize.height: 22
            }
            ToolTip.text: bar.borderMarked ? words.text("ui-unmark-not-border") : words.text("ui-not-a-border")
            Accessible.name: ToolTip.text
            Accessible.checkable: true
            Accessible.checked: ringed
            onClicked: bar.borderMarkRequested()
        }
        BarButton {
            text: ""
            ColorImage {
                anchors.centerIn: parent
                source: Theme.iconPath + "turn-left.svg"
                color: Theme.paletteText
                sourceSize.width: 22
                sourceSize.height: 22
            }
            ToolTip.text: words.text("ui-turn-left")
            Accessible.name: ToolTip.text
            onClicked: bar.turnRequested(-1)
        }
        // The six icons, in their old order. ☆ and ⭐ set the rating (none, and the favorite); ❌ ❔ ✔️ set the verdict
        // (reject, maybe, pick; a lit one clears) and 🔨 toggles the fix mark. Only those four move on to the next picture.
        BarButton {
            // The empty star is the star icon, as big as the emoji beside it (the font's 22 px).
            ColorImage {
                anchors.centerIn: parent
                source: Theme.iconPath + "star.svg"
                color: Theme.paletteText
                sourceSize.width: 22
                sourceSize.height: 22
            }
            ringed: bar.rating === 0
            ToolTip.text: words.phrase("ui-stars", 0, words.count(0), "")
            Accessible.name: ToolTip.text
            Accessible.checkable: true
            Accessible.checked: ringed
            onClicked: bar.rateRequested(0)
        }
        BarButton {
            id: rejectButton
            text: Ratings.verdictSymbol(1)
            font.family: Theme.emojiFamily
            ringed: bar.verdict === 1
            ToolTip.text: bar.verdictTip(1, rejectButton.ringed)
            Accessible.name: ToolTip.text
            Accessible.checkable: true
            Accessible.checked: ringed
            onClicked: bar.verdictClicked(1, rejectButton.activeFocus)
        }
        BarButton {
            id: maybeButton
            text: Ratings.verdictSymbol(2)
            font.family: Theme.emojiFamily
            ringed: bar.verdict === 2
            ToolTip.text: bar.verdictTip(2, maybeButton.ringed)
            Accessible.name: ToolTip.text
            Accessible.checkable: true
            Accessible.checked: ringed
            onClicked: bar.verdictClicked(2, maybeButton.activeFocus)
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
            onClicked: bar.fixClicked(fixButton.activeFocus)
        }
        BarButton {
            id: pickButton
            objectName: "pick"
            text: Ratings.verdictSymbol(3)
            font.family: Theme.emojiFamily
            ringed: bar.verdict === 3
            ToolTip.text: bar.verdictTip(3, pickButton.ringed)
            Accessible.name: ToolTip.text
            Accessible.checkable: true
            Accessible.checked: ringed
            onClicked: bar.verdictClicked(3, pickButton.activeFocus)
        }
        BarButton {
            text: Ratings.symbol(5)
            font.family: Theme.emojiFamily
            ringed: bar.rating === 5
            ToolTip.text: words.phrase("ui-stars", 5, words.count(5), "")
            Accessible.name: ToolTip.text
            Accessible.checkable: true
            Accessible.checked: ringed
            onClicked: bar.rateRequested(5)
        }
        BarButton {
            text: ""
            ColorImage {
                anchors.centerIn: parent
                source: Theme.iconPath + "turn-right.svg"
                color: Theme.paletteText
                sourceSize.width: 22
                sourceSize.height: 22
            }
            ToolTip.text: words.text("ui-turn-right")
            Accessible.name: ToolTip.text
            onClicked: bar.turnRequested(1)
        }
    }
}
