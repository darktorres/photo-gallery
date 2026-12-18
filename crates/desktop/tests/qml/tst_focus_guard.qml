// FocusGuard and LayerStack (plan 4.2): the keys go to the top layer's home when the focus item is hidden, disabled or hidden
// above it (F05), or outside the top layer; a popup that is no layer rests the guard (a menu, a drop-down's list). Run by
// `just qmltest`.
import QtQuick
import QtQuick.Controls.Fusion
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "FocusGuard"
    visible: true
    when: windowShown
    width: 800
    height: 600

    // A page-like base: a home, a box that holds a button (for hiding), and the guard, which watches this window.
    Component {
        id: hostC
        Item {
            width: 800
            height: 300
            property alias baseRoot: baseItem
            property alias homeButton: homeBtn
            property alias container: box
            property alias hideButton: hideBtn
            property alias topRoot: topItem
            property alias topButton: topBtn
            property alias guard: focusGuard

            Item {
                id: baseItem
                anchors.fill: parent
                Button {
                    id: homeBtn
                    focusPolicy: Qt.TabFocus
                    text: "home"
                }
                Item {
                    id: box
                    x: 200
                    Button {
                        id: hideBtn
                        focusPolicy: Qt.TabFocus
                        text: "hide"
                    }
                }
            }
            // A layer put on top in a test: a home of its own.
            Item {
                id: topItem
                anchors.fill: parent
                Button {
                    id: topBtn
                    focusPolicy: Qt.TabFocus
                    text: "top"
                }
            }
            FocusGuard {
                id: focusGuard
                window: tc.Window.window
            }
        }
    }

    // A layer for LayerStack: its content and its home.
    Component {
        id: layerC
        QtObject {
            required property Item layerRoot
            required property Item layerHome
        }
    }

    Component {
        id: signalSpyC
        SignalSpy {}
    }

    // A popup that is no layer: its button is found by its objectName.
    Component {
        id: popupC
        Popup {
            parent: Overlay.overlay
            modal: false
            closePolicy: Popup.NoAutoClose
            Button {
                objectName: "popupButton"
                text: "in the popup"
            }
        }
    }

    function activate() {
        tc.Window.window.requestActivate();
        tryVerify(() => tc.Window.window.active, 3000, "the window is active");
    }

    // The host, with its base layer on the stack and its home holding the keys.
    function setup() {
        activate();
        const h = createTemporaryObject(hostC, tc);
        verify(h !== null);
        const base = createTemporaryObject(layerC, tc, {
            layerRoot: h.baseRoot,
            layerHome: h.homeButton
        });
        LayerStack.push(base);
        h.homeButton.forceActiveFocus();
        tryVerify(() => h.homeButton.activeFocus);
        return h;
    }

    function cleanup() {
        LayerStack.stack = [];
    }

    function test_a_focus_item_that_is_hidden_gives_the_keys_to_the_layer_home() {
        const h = setup();
        h.hideButton.forceActiveFocus();
        tryVerify(() => h.hideButton.activeFocus);
        wait(10);
        compare(h.guard.rescues, 0, "a visible focus item keeps the keys");
        h.hideButton.visible = false;
        tryVerify(() => h.homeButton.activeFocus, 2000, "the keys went to the layer's home");
        compare(h.guard.rescues, 1);
    }

    function test_a_focus_item_that_is_disabled_gives_the_keys_to_the_layer_home() {
        const h = setup();
        h.hideButton.forceActiveFocus();
        tryVerify(() => h.hideButton.activeFocus);
        h.hideButton.enabled = false;
        tryVerify(() => h.homeButton.activeFocus, 2000, "the keys went to the layer's home");
        compare(h.guard.rescues, 1);
    }

    // The bar's buttons under a hidden H-bar (F05): the item itself stays visible, its container does not.
    function test_a_focus_item_under_a_hidden_container_gives_the_keys_to_the_layer_home() {
        const h = setup();
        h.hideButton.forceActiveFocus();
        tryVerify(() => h.hideButton.activeFocus);
        h.container.visible = false;
        tryVerify(() => h.homeButton.activeFocus, 2000, "the keys went to the layer's home");
        compare(h.guard.rescues, 1);
    }

    // A layer above the base: the keys in the base are outside it, so they move to the top layer's home.
    function test_keys_outside_the_top_layer_go_to_its_home() {
        const h = setup();
        const top = createTemporaryObject(layerC, tc, {
            layerRoot: h.topRoot,
            layerHome: h.topButton
        });
        LayerStack.push(top);
        tryVerify(() => h.topButton.activeFocus, 2000, "the top layer's home has the keys");
        verify(h.guard.rescues >= 1);
    }

    // The register (LayerStack): a layer is in it once, and each change of the stack is reported once.
    function test_the_register_keeps_each_layer_once_and_reports_each_change() {
        const layer = createTemporaryObject(layerC, tc, {
            layerRoot: tc,
            layerHome: tc
        });
        const spy = createTemporaryObject(signalSpyC, tc, {
            target: LayerStack,
            signalName: "stackChanged"
        });
        LayerStack.push(layer);
        LayerStack.push(layer);
        compare(LayerStack.stack.length, 1, "a layer pushed twice is in the stack once");
        compare(LayerStack.top, layer);
        LayerStack.remove(layer);
        compare(LayerStack.stack.length, 0);
        compare(spy.count, 2, "each change of the stack is reported once: the push, then the remove");
        LayerStack.remove(layer);
        compare(spy.count, 2, "a layer that is not in the stack changes nothing");
    }

    // A popup that is no layer (a menu, a drop-down's list) takes the keys itself: the guard rests.
    function test_a_popup_that_is_no_layer_rests_the_guard() {
        const h = setup();
        const p = createTemporaryObject(popupC, tc);
        verify(p !== null);
        p.open();
        tryVerify(() => p.opened);
        const button = findChild(p, "popupButton");
        verify(button !== null);
        button.forceActiveFocus();
        tryVerify(() => button.activeFocus);
        wait(10);
        compare(h.guard.rescues, 0, "the popup's own item keeps the keys");
        verify(button.activeFocus);
    }
}
