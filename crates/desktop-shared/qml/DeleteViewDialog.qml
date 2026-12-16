// The confirmation before a saved view is deleted (the views menu's Delete view): an instance of ConfirmDialog. The view is
// only its name, folder, query and sort, so nothing in the library changes, but it is gone for good: this asks first.
// `view` is the view's name (the page sets it).
pragma ComponentBehavior: Bound

import QtQuick
import pg.gallery

ConfirmDialog {
    id: dialog
    Words {
        id: words
    }
    // The saved view's name.
    property string view: ""

    subject: dialog.view
    title: words.text("ui-delete-view-title")
    question: words.text("ui-delete-view-question")
    confirmText: words.text("ui-delete")
}
