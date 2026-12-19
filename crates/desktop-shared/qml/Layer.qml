// One layer of the window's stack (plan 4.1, D3): the page, and each panel or menu while it shows. Its owner declares one and
// pushes it on LayerStack. `root` is the item the layer's content is in: the focus walk stops there. `home` is the item the
// owner gives the keys to (the owner does the focus call itself, on its own id, when LayerStack asks). `below` is the layer
// under this one, set by LayerStack while this layer is in the stack.
import QtQuick

QtObject {
    final required property Item root
    final required property Item home
    final property Layer below: null
}
