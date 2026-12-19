// A small popup of the window's one set of controls: it shows beside the item it belongs to, and takes the keys only when its
// owner pins it. While pinned it is a layer (LayerStack), as a menu is, so the focus guard keeps the keys in it.
pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Fusion

Popup {
    id: popup

    // It has the keys: a layer of the window. Not pinned, it only shows.
    property bool pinned: false
    // The item the keys go to while it is pinned.
    property Item home: null
    readonly property bool hovered: hover.hovered
    // The owner gives the keys to the home, on its own id.
    signal homeNeeded

    modal: false
    dim: false
    focus: popup.pinned
    padding: 0
    closePolicy: popup.pinned ? Popup.CloseOnEscape | Popup.CloseOnPressOutsideParent : Popup.CloseOnPressOutsideParent
    background: Rectangle {
        color: Theme.popupFill
        border.color: Theme.popupBorder
        radius: Theme.paneRadius
        HoverHandler {
            id: hover
        }
    }

    Layer {
        id: layer
        root: popup.contentItem
        home: popup.home ?? popup.contentItem
    }
    readonly property Layer keyLayer: layer
    readonly property bool layered: popup.pinned && popup.visible
    onLayeredChanged: {
        if (popup.layered) {
            LayerStack.push(layer);
            popup.homeNeeded();
        } else {
            LayerStack.remove(layer);
        }
    }
    onClosed: popup.pinned = false
    Component.onDestruction: LayerStack.remove(layer)

    Connections {
        target: LayerStack
        function onKeysNeeded(): void {
            if (LayerStack.top === layer)
                popup.homeNeeded();
        }
        // Another layer opened (a panel, a menu): the popup gives way.
        function onStackChanged(): void {
            if (popup.visible && popup.pinned && LayerStack.top !== layer)
                popup.close();
        }
    }
}
