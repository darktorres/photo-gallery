// The confirmation before the older run files of the log are deleted (the log's Delete older runs): an instance of ConfirmDialog.
// The run files it removes are dead ones (no process has them open), but they are gone for good, so this asks first, and the
// question says how many. `count` is how many would go (the page sets it from the log model's deletableCount).
pragma ComponentBehavior: Bound

import QtQuick
import pg.gallery

ConfirmDialog {
    id: dialog
    Words {
        id: words
    }
    // How many run files would be deleted, in the question.
    property int count: 0

    title: words.text("ui-log-delete-older")
    question: words.phrase("ui-log-delete-confirm", 0, words.count(dialog.count), "")
    confirmText: words.text("ui-delete")
}
