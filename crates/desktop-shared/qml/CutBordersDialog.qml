// The confirmation before the borders come off the originals (the filter bar's "Cut borders from originals"): an instance of
// ConfirmDialog. The originals are rewritten in place, with no backup, so this asks first. `count` is how many files (Main
// sets it from GalleryModel.askCutBorders, which keeps those files for the answer).
pragma ComponentBehavior: Bound

import QtQuick
import pg.gallery

ConfirmDialog {
    id: dialog
    Words {
        id: words
    }
    // How many files the borders come off, in the question.
    property int count: 0

    title: words.text("ui-cut-borders-title")
    question: words.phrase("ui-cut-borders-question", dialog.count, words.count(dialog.count), "")
    confirmText: words.text("ui-cut-borders")
}
