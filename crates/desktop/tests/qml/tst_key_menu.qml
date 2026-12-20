// A menu of the window's set (plan 2.1, 4.1, F46): it is a layer on LayerStack while it is open, so the focus guard and the shell
// know of it; Escape closes the top menu first and gives back the layer under it; the views menu is one of these. Run by
// `just qmltest`.
import QtQuick
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "KeyMenu"
    visible: true
    when: windowShown
    width: 600
    height: 400

    Component {
        id: menuC
        KeyMenu {
            objectName: "menu"
            KeyMenuItem {
                objectName: "first"
                text: "first"
            }
            KeyMenuItem {
                objectName: "second"
                text: "second"
            }
        }
    }

    // How many layers the stack holds, from its top down.
    function depth() {
        let n = 0;
        for (let layer = LayerStack.top; layer; layer = layer.below)
            n++;
        return n;
    }

    function cleanup() {
        while (LayerStack.top)
            LayerStack.remove(LayerStack.top);
    }

    function test_an_open_menu_is_the_top_layer() {
        const m = createTemporaryObject(menuC, tc);
        verify(!LayerStack.contains(m.keyLayer), "a closed menu is on no layer");
        m.popup(tc, 10, 10);
        tryCompare(m, "visible", true);
        compare(LayerStack.top, m.keyLayer, "an open menu is the top layer");
        m.close();
        tryCompare(m, "visible", false);
        verify(!LayerStack.contains(m.keyLayer), "a closed menu leaves the layers");
    }

    function test_the_menu_is_a_layer_with_its_list_as_home() {
        const m = createTemporaryObject(menuC, tc);
        m.popup(tc, 10, 10);
        tryCompare(m, "visible", true);
        verify(m.keyLayer.root !== null, "the menu has a layer root");
        compare(m.keyLayer.home, m.keyLayer.root, "the menu's list takes the keys");
        m.close();
        tryCompare(m, "visible", false);
    }

    // Qt closes a top-level menu when another one opens, so only the newer one is a layer; its closing leaves the stack too.
    function test_a_menu_that_qt_closes_leaves_the_layers_and_escape_leaves_none() {
        const outer = createTemporaryObject(menuC, tc, {
            objectName: "outer"
        });
        const inner = createTemporaryObject(menuC, tc, {
            objectName: "inner"
        });
        outer.popup(tc, 10, 10);
        tryCompare(outer, "visible", true);
        inner.popup(tc, 200, 10);
        tryCompare(inner, "visible", true);
        tryCompare(outer, "visible", false);
        verify(!LayerStack.contains(outer.keyLayer), "the menu Qt closed is no layer");
        compare(LayerStack.top, inner.keyLayer, "the newer menu is on top");
        keyClick(Qt.Key_Escape);
        tryCompare(inner, "visible", false);
        compare(depth(), 0, "Escape leaves no menu on the layers");
    }

    // The views menu of the top bar: opening it puts a layer up, and Escape takes it down again.
    Component {
        id: viewsC
        ViewsMenu {
            savedViews: ["Night", "Trips"]
            hasSavedViews: true
        }
    }

    function test_the_views_menu_is_a_layer_while_it_is_open() {
        const v = createTemporaryObject(viewsC, tc);
        const before = depth();
        v.open();
        tryCompare(v, "menuOpen", true);
        compare(depth(), before + 1, "the open views menu is one more layer");
        compare(LayerStack.top.home, LayerStack.top.root, "its list takes the keys");
        keyClick(Qt.Key_Escape);
        tryCompare(v, "menuOpen", false);
        compare(depth(), 0, "no menu is left on the layers");
    }
}
