// A menu of the window's one set of controls (plan 2.1, 4.1). It is a layer while it is open: it is on LayerStack, so the focus
// guard and the window's key filter know it is there. Qt's menu opens in a window of its own, which nothing reported before
// (F46), so a menu left open under a panel or a field was not seen. Escape closes it, as Qt's menu does, and the keys go back to
// what had them before it opened.
//
// Its content (the list of items) is its home: a menu takes the keys when it opens, as a panel does. The list is declared here
// with an id, the same as the Fusion menu's own (its contentItem), so the focus call is made on that id.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

Menu {
    id: menu
    padding: 4
    background: Rectangle {
        implicitWidth: 200
        radius: Theme.paneRadius
        color: Theme.popupFill
        border.color: Theme.popupBorder
    }

    contentItem: ListView {
        id: items
        implicitHeight: contentHeight
        model: menu.contentModel
        interactive: Window.window
                     ? contentHeight + menu.topPadding + menu.bottomPadding > menu.height
                     : false
        clip: true
        currentIndex: menu.currentIndex

        ScrollBar.vertical: SlimScrollBar {}
    }

    // The layer the focus guard reads (LayerStack): the list of items, which takes the keys. Its layer is read by the tests
    // (LayerStack.top is this layer while the menu is open).
    Layer {
        id: layer
        root: items
        home: items
    }
    readonly property Layer keyLayer: layer

    onVisibleChanged: {
        if (visible)
            LayerStack.push(layer);
        else
            LayerStack.remove(layer);
    }
    Component.onDestruction: LayerStack.remove(layer)

    // The keys go to the list when the focus guard asks and this menu is the top layer.
    Connections {
        target: LayerStack
        function onKeysNeeded(): void {
            if (LayerStack.top === layer)
                items.forceActiveFocus();
        }
    }
}
