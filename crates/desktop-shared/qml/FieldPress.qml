// A press outside a text entry that has the keys leaves it (plan 2.2, F19). This item covers the page and takes no press: its
// PointHandler only watches. When a press lands outside the entry that had the keys, and the entry still has them once the
// event is over, the keys go to `home` (the page's grid). A press inside the entry keeps them there. A wheel is not a press.
// `active` is off while a panel is open (3.1 gives each panel its own, as a popup is drawn over the page).
pragma ComponentBehavior: Bound

import QtQuick

Item {
    id: press

    // The grid (its takeFocus() gives it the keys) that the keys go to when a press leaves the entry.
    required property var home
    // Whether the press rule applies now (off while a panel is open).
    property bool active: true

    anchors.fill: parent

    // The text entry (a KeyField, a KeyNumberBox or a KeyDropDown) that holds the keys, or null: an ancestor of the focused
    // item, the focused item itself included.
    function entryOf(item) {
        for (let i = item; i; i = i.parent) {
            if (i.keyEntry === true)
                return i;
        }
        return null;
    }

    PointHandler {
        id: handler
        enabled: press.active
        onActiveChanged: {
            if (!active)
                return;
            const window = press.Window.window;
            const entry = window ? press.entryOf(window.activeFocusItem) : null;
            if (entry === null)
                return;
            const at = handler.point.scenePosition;
            const origin = entry.mapToItem(null, 0, 0);
            const inside = at.x >= origin.x && at.x < origin.x + entry.width && at.y >= origin.y && at.y < origin.y + entry.height;
            if (inside)
                return;
            // Once the press is over: the entry keeps the keys only if nothing else took them meanwhile.
            Qt.callLater(() => {
                if (window.activeFocusItem !== null && press.entryOf(window.activeFocusItem) === entry)
                    press.home.takeFocus();
            });
        }
    }
}
