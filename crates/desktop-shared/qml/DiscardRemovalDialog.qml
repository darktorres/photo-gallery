// The confirmation before a removal kept for its unfinished writes is given up (the library panel's Discard): an instance of
// ConfirmDialog. The changes not yet written into the folder's files are dropped and their temporary copies deleted, and the
// originals they were being written into may be left partly written, so this asks first. `folder` is the folder's text,
// which the page takes from the library's `askDiscard`; the library keeps which removal that is.
pragma ComponentBehavior: Bound

import QtQuick
import pg.gallery

ConfirmDialog {
    id: dialog
    Words {
        id: words
    }
    // The folder shown.
    property string folder: ""

    subject: dialog.folder
    title: words.text("ui-discard-removal-title")
    question: words.text("ui-discard-removal-question")
    confirmText: words.text("ui-discard-removal-confirm")
}
