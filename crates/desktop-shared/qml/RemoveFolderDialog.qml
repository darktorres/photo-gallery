// The confirmation before a folder leaves the library for good (the library panel's Remove): an instance of ConfirmDialog,
// which holds the behaviour (Cancel first, one confirm). Its images are deleted from the catalog with their ratings,
// analyses and thumbnails, so this asks first; the files on disk are not touched. `folder` is the folder's text, which
// the page takes from the library's `askRemove`; the library keeps which folder that is.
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
    title: words.text("ui-remove-folder-title")
    question: words.text("ui-remove-folder-question")
    confirmText: words.text("ui-remove")
}
