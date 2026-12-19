// The window's layers, top first in the chain (plan 4.1, the register): the page, and each panel or menu while it shows. Each is a
// Layer, and the stack is a linked chain through `below`. The focus guard (FocusGuard) reads the top layer and, when the focus
// has no use for the keys, asks for them with `needKeys()`; each owner answers on its own id, if it is the top layer.
// The chain is walked by functions with typed layers, not by locals: a typed local is not valid QML, and an untyped one is
// not compiled (the lint).
pragma Singleton

import QtQuick

QtObject {
    // The top layer, which has the keys, or null.
    property Layer top: null
    // A change of the layers: the top one or the order of the rest (the shell is told of it).
    signal stackChanged()
    // The keys must go to the top layer's home: each owner that is the top layer gives them on its own id.
    signal keysNeeded()

    // Whether the layer is in the stack.
    function contains(layer: Layer): bool {
        return holdsFrom(top, layer);
    }

    // Whether `layer` is `start` or is below it.
    function holdsFrom(start: Layer, layer: Layer): bool {
        if (start === null)
            return false;
        return start === layer || holdsFrom(start.below, layer);
    }

    // A layer that opens is put on top; one that is already in the stack stays where it is.
    function push(layer: Layer): void {
        if (layer === null || contains(layer))
            return;
        layer.below = top;
        top = layer;
        stackChanged();
    }

    // A layer that closes or is destroyed leaves the stack.
    function remove(layer: Layer): void {
        if (top === null)
            return;
        if (top === layer) {
            top = layer.below;
        } else if (!unlinkBelow(top, layer)) {
            return;
        }
        layer.below = null;
        stackChanged();
    }

    // Takes `layer` out of the chain below `above`: true when it was there.
    function unlinkBelow(above: Layer, layer: Layer): bool {
        if (above.below === null)
            return false;
        if (above.below === layer) {
            above.below = layer.below;
            return true;
        }
        return unlinkBelow(above.below, layer);
    }

    function needKeys(): void {
        keysNeeded();
    }
}
