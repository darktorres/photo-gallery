// The window's layers, bottom first (plan 4.1, the register): the page, and each panel while it shows (ModalPanel). A layer is an
// object with `layerRoot` (the Item its content is in) and `layerHome` (the Item that takes the keys). The layers add and remove
// themselves; the focus guard (FocusGuard) reads the top one and gives the keys to its home when they have no use where they are.
pragma Singleton

import QtQuick

QtObject {
    // The layers, bottom first.
    property var stack: []
    // The top layer, which has the keys, or null.
    readonly property var top: stack.length > 0 ? stack[stack.length - 1] : null

    // A layer that opens is put on top; one that is already in the stack stays where it is.
    function push(layer) {
        if (stack.indexOf(layer) < 0)
            stack = stack.concat([layer]);
    }

    // A layer that closes or is destroyed leaves the stack.
    function remove(layer) {
        if (stack.indexOf(layer) >= 0)
            stack = stack.filter(l => l !== layer);
    }
}
