// The rating, verdict or fix mark just given, for half a second (over the next picture when a verdict or fix has moved
// on; a rating stays on its picture). The root calls show() on each
// rating, showVerdict() on each verdict and showFix() on each fix toggle, once the write is made.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import pg.gallery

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
    font.pixelSize: 120
    style: Text.Outline
    styleColor: Theme.textOutline

    // The wording: a screen reader says what the popup shows, the symbol being no words (plan 5.9).
    Words {
        id: words
    }
    readonly property list<string> verdictWords: ["", "ui-verdict-reject", "ui-verdict-maybe", "ui-verdict-pick"]

    // A rating's symbol: ☆ (no rating) is a symbol; the other ratings are emoji.
    function show(r: int) {
        text = Ratings.symbol(r);
        font.family = r === 0 ? Theme.symbolFamily : Theme.emojiFamily;
        font.strikeout = false;
        Accessible.announce(words.phrase("ui-stars", r, words.count(r), ""));
        fade.restart();
    }

    // A verdict's symbol (1 reject, 2 maybe, 3 pick), in the emoji font.
    function showVerdict(v: int) {
        text = Ratings.verdictSymbol(v);
        font.family = Theme.emojiFamily;
        font.strikeout = false;
        Accessible.announce(words.text(popup.verdictWords[v]));
        fade.restart();
    }

    // The fix mark, struck through when it was cleared, so the two states read apart.
    function showFix(on: bool) {
        text = Ratings.fixSymbol();
        font.family = Theme.emojiFamily;
        font.strikeout = !on;
        Accessible.announce(words.text(on ? "ui-fix" : "ui-clear-fix-tooltip"));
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
