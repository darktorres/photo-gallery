// A menu of the window's one set of controls (plan 2.1, 4.1). It is a layer while it is open: it is on LayerStack, so the focus
// guard and the window's key filter know it is there. Qt's menu opens in a window of its own, which nothing reported before
// (F46), so a menu left open under a panel or a field was not seen. Escape closes it, as Qt's menu does, and the keys go back to
// what had them before it opened.
//
// Its content (the list of items) is its home: a menu takes the keys when it opens, as a panel does.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

Menu {
    id: menu

    // The layer the focus guard reads (LayerStack): the list of items, which takes the keys.
    readonly property Item layerRoot: menu.contentItem
    readonly property Item layerHome: menu.contentItem

    onVisibleChanged: {
        if (visible)
            LayerStack.push(menu);
        else
            LayerStack.remove(menu);
    }
    Component.onDestruction: LayerStack.remove(menu)
}
