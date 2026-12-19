// The focus guard (plan 4.2): one in the window. Qt leaves the keys on an item that is hidden, and on one that is no longer in
// the top layer, and there the keys go nowhere. The guard looks at the window's focus (WindowFocus) and, when the item has no use
// for the keys, asks for them to go to the top layer's home (LayerStack.needKeys: the owner of that layer answers). It looks again
// once the event is over (a Timer at zero), since a popup drops the keys a moment before it gives them back. It acts only while
// the window is active, and rests while a popup that is no layer is open (a menu, a drop-down's list, a tooltip): those take the
// keys themselves.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

Item {
    id: guard
    // The rescues it has made. A rescue is an owner that left the keys where they go nowhere: a test can fail on one.
    property int rescues: 0

    // Looks at the focus again once the event is over.
    Timer {
        id: later
        interval: 0
        onTriggered: guard.check()
    }

    // Asks for the keys to go to the top layer's home when the focus item cannot keep them.
    function check(): void {
        const top = LayerStack.top;
        if (!WindowFocus.active || top === null)
            return;
        const item = WindowFocus.item;
        if (item !== null && guard.keepsKeys(item, top))
            return;
        guard.rescues++;
        LayerStack.needKeys();
    }

    // Whether the focus item may keep the keys. Inside the top layer: it is visible up to the layer, and it is the layer's home,
    // a Tab stop (itself or within a group or a list that is one), or a text field. Inside a popup that is no layer: yes, the
    // guard rests. Anywhere else (another layer under the top one, or the page under a popup): no.
    function keepsKeys(item: Item, top: Layer): bool {
        let hidden = false;
        let stop = false;
        for (let i = item; i; i = i.parent) {
            if (!i.visible)
                hidden = true;
            if (i.activeFocusOnTab)
                stop = true;
            if (i === top.root)
                return !hidden && (item === top.home || stop || isTextField(item));
            if (isLowerRoot(i, top))
                return false;
        }
        // Not in the top layer: in a popup that is no layer (its item's chain goes up through the overlay)?
        const overlay = Overlay.overlay;
        for (let i = item; i; i = i.parent) {
            if (i.parent === overlay)
                return true;
        }
        return false;
    }

    // A text field: a TextInput, or a TextEdit (a TextArea is one).
    function isTextField(item: Item): bool {
        return (item as TextInput) !== null || (item as TextEdit) !== null;
    }

    // Whether `i` is the root of a layer under the top one.
    function isLowerRoot(i: Item, top: Layer): bool {
        for (let l = top.below; l; l = l.below) {
            if (l.root === i)
                return true;
        }
        return false;
    }

    // The window's focus changes, or its activity, or the top layer: the focus is looked at again.
    Connections {
        target: WindowFocus
        function onItemChanged(): void {
            later.restart();
        }
        function onActiveChanged(): void {
            later.restart();
        }
    }

    Connections {
        target: LayerStack
        function onTopChanged(): void {
            later.restart();
        }
    }

    // A change of visibility on the focus item (a hidden ancestor reaches it too): the focus is looked at again.
    Connections {
        target: WindowFocus.item
        function onVisibleChanged(): void {
            later.restart();
        }
    }
}
