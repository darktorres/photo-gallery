// A group of items of the window's one set of controls (plan 2.1): one Tab stop for the whole group. The group is the stop; its
// items are not, and take the keys from it. The first time the group gets the keys, and again when the item that had them goes,
// the keys go to the item in the place where they were last (its index, or the nearest). The arrows move between the items and
// stop at the ends; Tab and Shift+Tab leave the group. The items keep `focusPolicy: Qt.NoFocus`, so a click takes no keys.
//
// Its items are its children, in a row: a Repeater of chips goes in it as it would in a row.
pragma ComponentBehavior: Bound

import QtQuick

FocusScope {
    id: group

    // The items, placed in a row in their order.
    default property alias items: row.data
    property int spacing: 4

    // The index, among the items that can take the keys, where the keys were last.
    property int lastIndex: 0

    // The items that can take the keys, in order (a Repeater is not one, and an item that is hidden is not).
    function live() {
        const out = [];
        for (let i = 0; i < row.children.length; i++) {
            const item = row.children[i];
            if (item.focusPolicy !== undefined && item.visible)
                out.push(item);
        }
        return out;
    }

    function takeKeys(index: int, reason: int) {
        const list = group.live();
        if (list.length === 0)
            return;
        const at = Math.max(0, Math.min(index, list.length - 1));
        group.lastIndex = at;
        list[at].forceActiveFocus(reason);
    }

    function step(by: int, event) {
        const list = group.live();
        const current = list.findIndex(item => item.activeFocus);
        if (current < 0) {
            group.takeKeys(group.lastIndex, Qt.TabFocusReason);
        } else if (current + by >= 0 && current + by < list.length) {
            group.takeKeys(current + by, Qt.TabFocusReason);
        }
        // Accepted at the ends too: the arrows stay in the group and do not move the page.
        event.accepted = true;
    }

    // The group takes the keys by Tab (or a call): the item where they were last has them.
    onActiveFocusChanged: {
        if (!activeFocus)
            return;
        if (!group.live().some(item => item.activeFocus))
            group.takeKeys(group.lastIndex, Qt.TabFocusReason);
    }

    activeFocusOnTab: true
    implicitWidth: row.implicitWidth
    implicitHeight: row.implicitHeight

    Keys.onLeftPressed: event => group.step(-1, event)
    Keys.onRightPressed: event => group.step(1, event)

    Row {
        id: row
        spacing: group.spacing
    }
}
