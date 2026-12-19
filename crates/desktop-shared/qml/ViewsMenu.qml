// The saved views menu (a rating app's bookmarks): the views by name, to apply one; the save of the current view; and
// the delete. It reports what the user asks for (signals); TopBar passes them on, and the page makes the calls.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import pg.gallery

KeyButton {
    id: views
    Words {
        id: words
    }

    // The saved views, by name, and whether there are any (the delete menu is off without).
    required property var savedViews
    required property bool hasSavedViews

    // The menu is open (a modal panel: the page reports it, PanelKind.ViewsMenu).
    readonly property bool menuOpen: viewsMenu.visible

    signal viewChosen(string name)
    signal viewDeleteRequested(string name)
    signal saveViewRequested

    // Opens the menu (the test hook --menu=views).
    function open() {
        views.clicked();
    }

    // The icon alone when the top bar is short of room for the word (the word is then in the tooltip).
    property bool iconOnly: false
    text: words.text("ui-views")
    display: views.iconOnly ? AbstractButton.IconOnly : AbstractButton.TextBesideIcon
    icon.source: Theme.iconPath + "views.svg"
    ToolTip.visible: views.iconOnly && (hovered || visualFocus) && !views.menuOpen
    ToolTip.text: views.text
    onClicked: viewsMenu.popup(views, 0, views.height)

    KeyMenu {
        id: viewsMenu
        Instantiator {
            model: views.savedViews
            delegate: KeyMenuItem {
                required property string modelData
                text: modelData
                onTriggered: views.viewChosen(modelData)
            }
            onObjectAdded: (i, o) => viewsMenu.insertItem(i, o as MenuItem)
            onObjectRemoved: (i, o) => viewsMenu.removeItem(o as MenuItem)
        }
        MenuSeparator {}
        KeyMenuItem {
            text: words.text("ui-save-current-view")
            onTriggered: views.saveViewRequested()
        }
        KeyMenu {
            id: deleteMenu
            title: words.text("ui-delete-view")
            enabled: views.hasSavedViews
            Instantiator {
                model: views.savedViews
                delegate: KeyMenuItem {
                    required property string modelData
                    text: modelData
                    // The delete removes this item while it is triggered, which can stop the menu closing by itself: it is closed here.
                    onTriggered: {
                        views.viewDeleteRequested(modelData);
                        viewsMenu.dismiss();
                    }
                }
                onObjectAdded: (i, o) => deleteMenu.insertItem(i, o as MenuItem)
                onObjectRemoved: (i, o) => deleteMenu.removeItem(o as MenuItem)
            }
        }
    }
}
