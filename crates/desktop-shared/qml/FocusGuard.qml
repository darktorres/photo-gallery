// The focus guard (plan 4.2): one in the window, made by the page. Qt leaves the keys on an item that is hidden or disabled, and on
// one that is no longer in the top layer, and there the keys go nowhere. The guard watches the window's active focus item (and the
// items above it, for a change of their visibility) and, when the item has no use for the keys, gives them to the top layer's
// home (LayerStack). It looks again once the event is over (Qt.callLater), since a popup drops the keys a moment before it gives
// them back. It acts only while the window is active, and rests while a popup that is no layer is open (a menu, a drop-down's
// list, a tooltip): those take the keys themselves.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls

Item {
    id: guard
    // The window whose focus it watches (an ApplicationWindow in the app; a test's window is another type, so it is not named).
    required property var window
    // The rescues it has made. A rescue is an owner that left the keys where they go nowhere: a test can fail on one.
    property int rescues: 0
    // The focus item and the items above it, which the visibility watchers follow.
    property var chain: []

    // Looks at the focus again once the event is over.
    function later() {
        Qt.callLater(guard.check);
    }

    // Gives the keys to the top layer's home when the focus item cannot keep them.
    function check() {
        const top = LayerStack.top;
        if (!guard.window || !guard.window.active || !top || !top.layerHome)
            return;
        const item = guard.window.activeFocusItem;
        if (item && guard.keepsKeys(item, top))
            return;
        top.layerHome.forceActiveFocus();
        guard.rescues++;
    }

    // Whether the focus item may keep the keys. Inside the top layer: it is visible and enabled up to the layer, and it is the
    // layer's home, a Tab stop (itself or within a group or a list that is one), or a text field. Inside a popup that is no
    // layer: yes, the guard rests. Anywhere else (another layer under the top one, or the page under a popup): no.
    function keepsKeys(item, top) {
        let hidden = false;
        let stop = false;
        for (let i = item; i; i = i.parent) {
            if (!i.visible || !i.enabled)
                hidden = true;
            if (i.activeFocusOnTab || (i.focusPolicy & Qt.TabFocus) !== 0)
                stop = true;
            if (i === top.layerRoot)
                return !hidden && (item === top.layerHome || stop || item.selectByMouse !== undefined);
            if (LayerStack.stack.some(layer => layer.layerRoot === i))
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

    // The item and the items above it, up to the window.
    function ancestorsOf(item) {
        const out = [];
        for (let i = item; i; i = i.parent)
            out.push(i);
        return out;
    }

    Connections {
        target: guard.window
        function onActiveFocusItemChanged() {
            guard.chain = guard.ancestorsOf(guard.window.activeFocusItem);
            guard.later();
        }
        function onActiveChanged() {
            guard.later();
        }
    }

    Connections {
        target: LayerStack
        function onTopChanged() {
            guard.later();
        }
    }

    // A change of visibility or of enabling on the focus item or above it: the focus is looked at again.
    Instantiator {
        model: guard.chain
        delegate: Connections {
            required property var modelData
            target: modelData
            function onVisibleChanged() {
                guard.later();
            }
            function onEnabledChanged() {
                guard.later();
            }
        }
    }
}
