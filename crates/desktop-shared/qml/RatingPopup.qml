// The rating, verdict or fix mark just given, for half a second (over the next picture when a verdict or fix has moved
// on; a rating stays on its picture). The root calls show() on each
// rating, showVerdict() on each verdict and showFix() on each fix toggle, once the write is made.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

Label {
    id: popup

    anchors.centerIn: parent
    opacity: 0
    // Bounded by the window: five stars, or one emoji, shrink to fit the width rather than run off the picture.
    width: parent.width - 32
    horizontalAlignment: Text.AlignHCenter
    fontSizeMode: Text.Fit
    minimumPixelSize: 24
    // The text is a symbol, never markup.
    textFormat: Text.PlainText
    // The rating shown: its stars (☆ for no rating), all in the symbol font.
    property int rating: 0
    font.family: Theme.symbolFamily
    font.pixelSize: 120
    // ★ is monochrome in the symbol font: it takes the star colour (the emoji keep their own).
    color: Theme.starRing
    style: Text.Outline
    styleColor: Theme.textOutline

    function show(r: int) {
        popup.rating = r;
        text = Ratings.symbol(r);
        font.family = Theme.symbolFamily;
        font.strikeout = false;
        fade.restart();
    }

    // A verdict's symbol (1 reject, 2 maybe, 3 pick), in the emoji font.
    function showVerdict(v: int) {
        text = Ratings.verdictSymbol(v);
        font.family = Theme.emojiFamily;
        font.strikeout = false;
        fade.restart();
    }

    // The fix mark, struck through when it was cleared, so the two states read apart.
    function showFix(on: bool) {
        text = Ratings.fixSymbol();
        font.family = Theme.emojiFamily;
        font.strikeout = !on;
        fade.restart();
    }

    SequentialAnimation {
        id: fade
        PropertyAction {
            target: popup
            property: "opacity"
            value: 1
        }
        PauseAnimation {
            duration: 350
        }
        NumberAnimation {
            target: popup
            property: "opacity"
            to: 0
            duration: 150
        }
    }
}
