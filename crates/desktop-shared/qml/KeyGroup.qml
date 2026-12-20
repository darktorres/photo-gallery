// A group of items of the window's one set of controls (plan 2.1): one Tab stop for the whole group. The group is the stop; its
// items are not, and take the keys from it. The first time the group gets the keys, and again when the item that had them goes,
// the keys go to the item in the place where they were last (its index, or the nearest). The arrows move between the items and
// stop at the ends; Tab and Shift+Tab leave the group. The items keep `focusPolicy: Qt.NoFocus`, so a click takes no keys.
//
// Its items are its children, in a row: a Repeater of chips goes in it as it would in a row. The live items (the ones that can
// take the keys, shown) are counted and found by typed helpers over the row's children, not by a list of them (plan B5, B10).
pragma ComponentBehavior: Bound

import QtQuick

FocusScope {
    id: group

    // The items, placed in a row in their order.
    default property alias items: row.data
    property int spacing: 4
    // The items wrap onto more lines at the group's width (the site gives it one); Up and Down then move between the lines.
    property bool wraps: false

    // The index, among the items that can take the keys, where the keys were last.
    property int lastIndex: 0

    // The key button a child is, if it can take the keys now: a KeyButton that is shown. The group's items are key buttons
    // (Chip is one); a Repeater or any other child is not, so it is not counted (null).
    function liveButton(child: Item): KeyButton {
        const button = child as KeyButton;
        return button !== null && button.visible ? button : null;
    }

    // How many items can take the keys now.
    function liveCount(): int {
        let n = 0;
        for (let i = 0; i < row.children.length; i++) {
            if (group.liveButton(row.children[i]) !== null)
                n++;
        }
        return n;
    }

    // The item at `n` among those that can take the keys (null when there is none).
    function liveItem(n: int): KeyButton {
        let seen = 0;
        for (let i = 0; i < row.children.length; i++) {
            const button = group.liveButton(row.children[i]);
            if (button === null)
                continue;
            if (seen === n)
                return button;
            seen++;
        }
        return null;
    }

    // The index, among those that can take the keys, of the one that has the keys now (-1: none of them).
    function focusedLive(): int {
        let seen = 0;
        for (let i = 0; i < row.children.length; i++) {
            const button = group.liveButton(row.children[i]);
            if (button === null)
                continue;
            if (button.activeFocus)
                return seen;
            seen++;
        }
        return -1;
    }

    // Gives the keys to the item at `index` (clamped to the live items), and remembers it for the next time they come in.
    function takeKeys(index: int): void {
        const count = group.liveCount();
        if (count === 0)
            return;
        const at = Math.max(0, Math.min(index, count - 1));
        group.lastIndex = at;
        group.liveItem(at).keysAsked += 1;
    }

    function step(by: int, event: KeyEvent): void {
        const current = group.focusedLive();
        if (current < 0) {
            group.takeKeys(group.lastIndex);
        } else if (current + by >= 0 && current + by < group.liveCount()) {
            group.takeKeys(current + by);
        }
        // Accepted at the ends too: the arrows stay in the group and do not move the page.
        event.accepted = true;
    }

    // The group takes the keys by Tab (or a call): the item where they were last has them.
    onActiveFocusChanged: {
        if (!activeFocus)
            return;
        if (group.focusedLive() < 0)
            group.takeKeys(group.lastIndex);
    }

    // The item on the nearest line above (`by` -1) or below (1) whose centre is nearest to this one's: -1 for no such line.
    function lineStep(from: int, by: int): int {
        const start = group.liveItem(from);
        const middle = start.x + start.width / 2;
        let best = -1;
        let line = 0;
        let off = 0;
        for (let i = from + by; i >= 0 && i < group.liveCount(); i += by) {
            const item = group.liveItem(i);
            if (item.y === start.y)
                continue;
            if (best >= 0 && item.y !== line)
                break;
            const away = Math.abs(item.x + item.width / 2 - middle);
            if (best < 0 || away < off) {
                best = i;
                line = item.y;
                off = away;
            }
        }
        return best;
    }

    // Up and Down are the group's only while it has more than one line: else they go on, as they do now.
    function stepLine(by: int, event: KeyEvent): void {
        const current = group.focusedLive();
        if (!group.wraps || current < 0 || group.liveItem(group.liveCount() - 1).y === group.liveItem(0).y) {
            event.accepted = false;
            return;
        }
        const next = group.lineStep(current, by);
        if (next >= 0)
            group.takeKeys(next);
        event.accepted = true;
    }

    activeFocusOnTab: true
    implicitWidth: row.implicitWidth
    implicitHeight: row.implicitHeight

    Keys.onLeftPressed: event => group.step(-1, event)
    Keys.onRightPressed: event => group.step(1, event)
    Keys.onUpPressed: event => group.stepLine(-1, event)
    Keys.onDownPressed: event => group.stepLine(1, event)

    // A Flow: with `wraps` it takes the group's width and its items wrap; without it, the items sit in one line, as in a Row.
    // Without `wraps` the width is reset (undefined), not set: a Flow wraps at a width it is given, and one in a line has
    // none. A Binding that let go when `wraps` was turned off gave the width back its value from before (0), and the items
    // stacked in a column.
    Flow {
        id: row
        spacing: group.spacing
        width: group.wraps ? group.width : undefined
    }
}
