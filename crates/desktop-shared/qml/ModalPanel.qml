// A panel over the window (plan 3.1): a Popup, so Qt keeps the keys in it while it is open (a Tab stays inside it), gives them back to
// what had them when it closes, and gives a closed panel no focus. Its children are its content; their keys and anchors stay on them,
// not on the popup.
//
// Whoever opened the panel owns the flag: `shown` is set by the page (libraryOpen, logOpen, inboxOpen...) or by the panel's own
// owner (YandexPanel closes itself). The panel never clears it on its own: Escape, or a click on the scrim, asks the owner to close it
// (`dismissed`). `home` is the item that takes the keys when the panel opens: a list or a plain item, never a FocusScope (a scope gives
// the keys to whatever had them last in it). The owner answers `homeNeeded` (the keys asked for: when it opens, or the focus
// guard asks) by giving the keys to its own item on its own id: a panel's home is for the focus guard to recognise, not a
// call the panel makes on it.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

Popup {
    id: panel

    // The page's flag: shown while true. Not `open`, which Popup has as a method.
    property bool shown: false
    // The item the keys belong to in this panel (the focus guard keeps them there); the content's own item when unset. The owner
    // gives them to it in `onHomeNeeded`.
    property Item home: null
    // Escape, or a click on the scrim: the page clears `shown`.
    signal dismissed
    // The keys the content does not take first (a panel's own key map reads them here, before Escape is handled).
    signal contentKey(event: KeyEvent)
    // What is behind the content: the dimmed scrim, or a panel's own fill (the preview's).
    property color scrim: Theme.panelScrim
    // Whether a click on the scrim dismisses the panel (a panel that fills the window has no scrim to click).
    property bool scrimDismisses: true

    parent: Overlay.overlay
    width: parent ? parent.width : 0
    height: parent ? parent.height : 0
    padding: 0
    modal: true
    dim: false
    focus: true
    closePolicy: Popup.NoAutoClose
    visible: panel.shown

    // The layer the focus guard reads (LayerStack): the content, and the home that takes the keys. It is on the stack while it shows.
    Layer {
        id: layer
        root: panel.contentItem
        home: panel.home ?? panel.contentItem
    }
    onVisibleChanged: {
        if (visible)
            LayerStack.push(layer);
        else
            LayerStack.remove(layer);
    }
    Component.onDestruction: LayerStack.remove(layer)

    // The keys go to the home: the owner gives them on its own id (its handler does the focus call).
    signal homeNeeded()
    onOpened: panel.homeNeeded()

    // The focus guard (or the press rule) asks for the keys while this panel is the top layer.
    Connections {
        target: LayerStack
        function onKeysNeeded(): void {
            if (LayerStack.top === layer)
                panel.homeNeeded();
        }
    }

    background: Rectangle {
        color: panel.scrim
        MouseArea {
            anchors.fill: parent
            onClicked: {
                if (panel.scrimDismisses)
                    panel.dismissed();
            }
            onWheel: wheel => wheel.accepted = true
        }
    }

    // Escape that the content did not take closes the panel.
    contentItem: Item {
        id: content
        focus: true
        Keys.onPressed: event => panel.contentKey(event)
        Keys.onEscapePressed: panel.dismissed()
    }

    // The keys go to the content. An owner calls this on its own id (`panel.takeKeys()`): the content is this file's own id.
    function takeKeys(): void {
        content.forceActiveFocus();
    }

    // The press rule for this panel's text entries (2.2, F19): a press outside the entry that has the keys gives them to the
    // panel's home, as the page's rule does for the grid. The page's is off while a panel is open.
    FieldPress {
        active: panel.shown
        onHomeNeeded: panel.homeNeeded()
    }
}
