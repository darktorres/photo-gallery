// The window's focus, as Main.qml gives it to WindowFocus: a test that has controls asking for the focus (a drop-down's list, the
// search panel, the focus guard) puts this in its TestCase, and it binds WindowFocus to the window the test runs in.
import QtQuick
import pg.gallery

Item {
    id: bridge
    // The window is read through this item: the attached `Window` is only supported on an Item, not on a Binding.
    Binding {
        target: WindowFocus
        property: "item"
        value: bridge.Window.window ? bridge.Window.window.activeFocusItem : null
    }
    Binding {
        target: WindowFocus
        property: "active"
        value: bridge.Window.window ? bridge.Window.window.active : false
    }
}
