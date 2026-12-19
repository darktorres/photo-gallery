// A press outside a text entry that has the keys leaves it (plan 2.2, F19). This item covers the page and takes no press: its
// PointHandler only watches. When a press lands outside the entry that had the keys, and the entry still has them once the event
// is over, `homeNeeded` asks the owner to give the keys to its home. A press inside the entry keeps them there. A wheel is not a
// press. `active` is off while a panel is open (3.1 gives each panel its own, as a popup is drawn over the page).
pragma ComponentBehavior: Bound

import QtQuick

Item {
    id: press

    // Whether the press rule applies now (off while a panel is open).
    property bool active: true
    // The entry the press left, until the event is over.
    property Item pendingEntry: null
    // The entry has the keys once the event is over, and nothing else took them: the owner gives them to its home (on its own id).
    signal homeNeeded()

    anchors.fill: parent

    // Whether `item` is one of the press-rule entries (D11): the five wrappers that take text or a list's keys.
    function isEntry(item: Item): bool {
        return (item as KeyField) !== null || (item as KeyNumberBox) !== null || (item as KeyTextArea) !== null
            || (item as KeyTextEdit) !== null || (item as KeyDropDown) !== null;
    }

    // The text entry that holds the keys, or null: an ancestor of the focused item, the focused item itself included.
    function entryOf(item: Item): Item {
        for (let i = item; i; i = i.parent) {
            if (isEntry(i))
                return i;
        }
        return null;
    }

    // Once the event is over: the entry keeps the keys only if nothing else took them meanwhile.
    Timer {
        id: later
        interval: 0
        onTriggered: {
            const entry = press.pendingEntry;
            press.pendingEntry = null;
            if (entry !== null && press.entryOf(WindowFocus.item) === entry)
                press.homeNeeded();
        }
    }

    // The box of the entry a press is checked against, in the press's coordinates: `leaveEntry` sets it, then reads it back.
    // A result of a call is not read member by member (the lint flags that), so it is kept in properties first.
    property point boxOrigin
    property real boxWidth: 0
    property real boxHeight: 0

    // A press outside the entry that had the keys: the entry is left until the event is over (`later`).
    // The press is the handler's point (read through its id: a point passed in is read member by member, which the lint flags).
    function leaveEntry(entry: Item): void {
        if (entry === null)
            return;
        press.boxOrigin = press.mapFromItem(entry, 0, 0);
        press.boxWidth = entry.width;
        press.boxHeight = entry.height;
        // A press inside the box keeps the keys in the entry.
        if (handler.point.position.x >= press.boxOrigin.x && handler.point.position.x < press.boxOrigin.x + press.boxWidth
            && handler.point.position.y >= press.boxOrigin.y && handler.point.position.y < press.boxOrigin.y + press.boxHeight)
            return;
        press.pendingEntry = entry;
        later.restart();
    }

    PointHandler {
        id: handler
        enabled: press.active
        onActiveChanged: {
            if (handler.active)
                press.leaveEntry(press.entryOf(WindowFocus.item));
        }
    }
}
