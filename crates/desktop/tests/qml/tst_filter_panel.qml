// The filter panel (FilterPanel) and its seven styles: each style shows the filters, a choice toggles its facet, a clear button
// clears its facet and keeps the keys in the panel (never on the grid), the extensions past the twelve most common wait for
// "Show all", the rejected line shows while it filters, a refused one-of-three puts its box back, the name is typed into the
// query, and the search finds a filter by its choices. Run by `just qmltest`.
import QtQuick
import QtQuick.Controls
import QtTest
import pg.gallery
import pg.gallery.search

TestCase {
    id: tc
    name: "FilterPanel"
    visible: true
    when: windowShown
    width: 420
    height: 820

    SignalSpy {
        id: duplicatesBlockedSpy
        signalName: "duplicatesBlocked"
    }
    SignalSpy {
        id: styleChosenSpy
        signalName: "styleChosen"
    }

    Component {
        id: panelC
        FilterPanel {
            width: 300
            height: 780
        }
    }

    // A panel shown in the test window, with the given style, and the stub's calls cleared.
    function panelWith(style: int): var {
        const panel = createTemporaryObject(panelC, tc);
        verify(panel !== null);
        panel.filterStyle = style;
        panel.filtersModel.calls = [];
        return panel;
    }

    // The first item under `root` (depth first, its children only) that `wanted` accepts, or null.
    function findItem(root: var, wanted: var): var {
        if (root === null || root === undefined)
            return null;
        if (wanted(root))
            return root;
        for (let i = 0; i < root.children.length; i++) {
            const found = findItem(root.children[i], wanted);
            if (found !== null)
                return found;
        }
        return null;
    }

    // The style shown now: the panel's Loader holds it, under its object name.
    function styleOf(panel: var): var {
        return findItem(panel, item => item.objectName === "filterStyle");
    }

    // Whether the keys are on something inside `panel`: the focus item and its parents up to the panel.
    function keysInside(panel: var): bool {
        let at = panel.Window.window.activeFocusItem;
        while (at !== null && at !== undefined) {
            if (at === panel)
                return true;
            at = at.parent;
        }
        return false;
    }

    // The clear button of one facet, or null when it is not in the style shown.
    function clearOf(panel: var, facet: int): var {
        return findItem(panel, item => item.objectName === "facetClear" && item.facet === facet);
    }

    // The choice of a list with the given key, shown or not.
    function choiceOf(panel: var, key: string): var {
        return findItem(panel, item => item.key === key && item.label !== undefined);
    }

    // The first control of every style is shown with each of its filters: the head or the section for each facet.
    function test_every_style_shows_the_filters() {
        for (let style = 0; style < 7; style++) {
            const panel = panelWith(style);
            const shown = styleOf(panel);
            verify(shown !== null, "style " + style + " is shown");
            compare(shown.visible, true);
        }
    }

    function test_a_choice_toggles_its_facet() {
        const panel = panelWith(2);
        panel.choicesOf(0).append({
            key: "image",
            label: "Image",
            count: 3,
            chosen: false,
            pending: false,
            failed: false
        });
        const choice = choiceOf(panel, "image");
        verify(choice !== null, "the Image choice is shown in the bars or icons style");
        choice.click();
        compare(panel.filtersModel.calls, ["toggle 0 image"]);
    }

    function test_a_clear_button_clears_its_facet_and_keeps_the_keys_in_the_panel() {
        const panel = panelWith(0);
        panel.filtersModel.activeFacets = [0];
        panel.refreshFacets();
        const clear = clearOf(panel, 0);
        verify(clear !== null, "the Types line has its clear button");
        compare(clear.visible, true);
        // The keys are in the style's first group before the button is pressed: the press must not drop them.
        panel.Window.window.contentItem.forceActiveFocus();
        clear.click();
        compare(panel.filtersModel.calls, ["clear 0"]);
        verify(tc.keysInside(panel), "the keys stay in the panel after a clear");
        compare(clear.visible, false, "a cleared filter has no clear button");
    }

    function test_clear_all_keeps_the_keys_on_the_style_switch() {
        const panel = panelWith(3);
        panel.filtersModel.activeFacets = [0, 2];
        panel.refreshFacets();
        const clearAll = findItem(panel, item => item.objectName === "clearAll");
        const styleBox = findItem(panel, item => item.objectName === "styleBox");
        verify(clearAll !== null && styleBox !== null);
        clearAll.forceActiveFocus(Qt.TabFocusReason);
        clearAll.click();
        compare(panel.filtersModel.calls, ["clearAll"]);
        verify(styleBox.activeFocus, "the keys go to the style switch when Clear all turns the button off");
    }

    function test_the_style_switch_shows_the_saved_style() {
        const panel = panelWith(0);
        const styleBox = findItem(panel, item => item.objectName === "styleBox");
        compare(styleBox.currentIndex, 0);
        panel.filterStyle = 5;
        compare(styleBox.currentIndex, 5);
        verify(styleOf(panel) !== null, "the menus style is shown");
    }

    function test_the_rejected_line_shows_while_it_filters_and_clears() {
        const panel = panelWith(0);
        const line = findItem(panel, item => item.objectName === "rejectedLine");
        compare(line.parent.visible, false, "the line is off while the rejected files are not shown too");
        panel.filtersModel.activeFacets = [4];
        panel.refreshFacets();
        compare(line.parent.visible, true);
        compare(line.text, "kept 4");
        const clear = clearOf(panel, 4);
        verify(clear !== null);
        clear.click();
        compare(panel.filtersModel.calls, ["clear 4"]);
    }

    function test_an_extension_past_the_twelve_most_common_waits_for_show_all() {
        const panel = panelWith(2);
        // Fourteen extensions, the first the most common: the last two wait.
        for (let i = 0; i < 14; i++)
            panel.choicesOf(1).append({
                key: "e" + i,
                label: "e" + i,
                count: 14 - i,
                chosen: false,
                pending: false,
                failed: false
            });
        compare(choiceOf(panel, "e0").visible, true, "the most common shows");
        compare(choiceOf(panel, "e11").visible, true, "the twelfth shows");
        compare(choiceOf(panel, "e12").visible, false, "the thirteenth most common waits");
        compare(choiceOf(panel, "e13").visible, false, "the fourteenth waits");
        // Every list has a Show all button, shown only for the extensions: the extensions editor's is the one.
        const extensions = findItem(panel, item => item.objectName === "filterEditor" && item.facet === 1);
        verify(extensions !== null, "the extensions are shown");
        const showAll = findItem(extensions, item => String(item.text).indexOf("ui-show-all") === 0);
        verify(showAll !== null, "the Show all button is shown");
        compare(showAll.visible, true, "Show all is shown while some wait");
        showAll.click();
        compare(choiceOf(panel, "e13").visible, true, "Show all shows the rest");
        compare(showAll.visible, false, "Show all goes once everything shows");
    }

    function test_a_chosen_extension_shows_even_past_the_twelve() {
        const panel = panelWith(2);
        for (let i = 0; i < 14; i++)
            panel.choicesOf(1).append({
                key: "x" + i,
                label: "x" + i,
                count: 14 - i,
                chosen: i === 13,
                pending: false,
                failed: false
            });
        compare(choiceOf(panel, "x13").visible, true, "a chosen extension is never hidden");
    }

    function test_a_refused_one_of_three_puts_its_box_back() {
        const panel = panelWith(0);
        duplicatesBlockedSpy.target = panel;
        duplicatesBlockedSpy.clear();
        panel.duplicatesOn = false;
        compare(panel.chooseOneOf(11, 1), false, "a duplicates choice is refused while detection is off");
        compare(duplicatesBlockedSpy.count, 1);
        compare(panel.chooseOneOf(11, 0), true, "any needs no duplicates");
        compare(panel.filtersModel.calls, ["duplicates 0"]);
    }

    function test_the_name_is_typed_into_the_query() {
        const panel = panelWith(2);
        const field = findItem(panel, item => item.placeholderText === "ui-contains");
        verify(field !== null, "the name field is shown");
        field.forceActiveFocus();
        keyClick("a");
        keyClick("b");
        compare(panel.filtersModel.calls[panel.filtersModel.calls.length - 1], "name ab");
    }

    function test_search_finds_a_filter_by_its_choices() {
        const panel = panelWith(6);
        panel.choicesOf(0).append({
            key: "image",
            label: "Image",
            count: 3,
            chosen: false,
            pending: false,
            failed: false
        });
        const style = styleOf(panel);
        style.query = "ima";
        verify(style.matches(0), "Types has an Image choice");
        verify(!style.matches(2), "Ratings has no such word");
        style.query = "";
        verify(style.matches(2), "an empty search shows every filter");
    }

    function test_the_panel_asks_the_facets_again_after_a_change() {
        const panel = panelWith(0);
        compare(panel.filtering(0), false);
        panel.filtersModel.activeFacets = [0];
        panel.filtersModel.edited();
        compare(panel.filtering(0), true, "an edit asks for the facets again");
    }

    // The choices of every shown list whose key starts with `prefix`, that are visible: the ones a person can see.
    function shownChoices(root: var, prefix: string): int {
        let count = 0;
        const walk = (item, shown) => {
            const visibleNow = shown && item.visible;
            if (visibleNow && item.key !== undefined && item.label !== undefined && String(item.key).indexOf(prefix) === 0)
                count++;
            for (let i = 0; i < item.children.length; i++)
                walk(item.children[i], visibleNow);
        };
        walk(root, true);
        return count;
    }

    // The first item under `bounds` that is shown and reaches past its edges, or null. Positions are in `bounds`' coordinates.
    function overflowing(root: var, bounds: var): var {
        for (let i = 0; i < root.children.length; i++) {
            const child = root.children[i];
            if (!child.visible)
                continue;
            const at = child.mapToItem(bounds, 0, 0);
            if (at.x < -0.5 || at.x + child.width > bounds.width + 0.5)
                return child;
            const found = overflowing(child, bounds);
            if (found !== null)
                return found;
        }
        return null;
    }

    // Every style: the keys start on the style switch, and stay in the panel through the keyboard and mouse actions. A key
    // that falls to the grid would rate a photo with the next digit, so the check is after each action, not only at the end.
    function test_the_keys_stay_in_the_panel_after_every_action() {
        for (let style = 0; style < 7; style++) {
            const panel = panelWith(style);
            panel.choicesOf(0).append({
                key: "image",
                label: "Image",
                count: 3,
                chosen: false,
                pending: false,
                failed: false
            });
            panel.choicesOf(1).append({
                key: "jpg",
                label: "jpg",
                count: 2,
                chosen: false,
                pending: false,
                failed: false
            });
            const styleBox = findItem(panel, item => item.objectName === "styleBox");
            verify(styleBox !== null);
            styleBox.forceActiveFocus(Qt.TabFocusReason);
            verify(tc.keysInside(panel), "style " + style + ": the keys start in the panel");

            // A clear from the keyboard: the button has the keys, Space presses it, and the keys stay in the panel.
            panel.filtersModel.activeFacets = [0];
            panel.refreshFacets();
            const clear = clearOf(panel, 0);
            verify(clear !== null && clear.visible, "style " + style + ": the Types filter has its clear button");
            clear.forceActiveFocus(Qt.TabFocusReason);
            keyClick(Qt.Key_Space);
            compare(panel.filtersModel.calls[panel.filtersModel.calls.length - 1], "clear 0", "style " + style + ": Space clears it");
            verify(tc.keysInside(panel), "style " + style + ": the keys stay in the panel after a keyboard clear");

            // A choice toggled by a click, with the keys on the style switch.
            styleBox.forceActiveFocus(Qt.TabFocusReason);
            panel.toggle(0, "image");
            verify(tc.keysInside(panel), "style " + style + ": the keys stay in the panel after a choice");

            // A refused one-of-three, and a name typed into the query.
            panel.duplicatesOn = false;
            panel.chooseOneOf(11, 1);
            verify(tc.keysInside(panel), "style " + style + ": the keys stay in the panel after a refusal");
            panel.setName("ab");
            verify(tc.keysInside(panel), "style " + style + ": the keys stay in the panel after a name");

            // Clear all, from its button, with the keys on it.
            panel.filtersModel.activeFacets = [0, 1];
            panel.refreshFacets();
            const clearAll = findItem(panel, item => item.objectName === "clearAll");
            clearAll.forceActiveFocus(Qt.TabFocusReason);
            clearAll.click();
            verify(tc.keysInside(panel), "style " + style + ": the keys stay in the panel after Clear all");

            // The style switch: the keys stay on the switch when the style changes under them.
            styleBox.forceActiveFocus(Qt.TabFocusReason);
            panel.filterStyle = (style + 1) % 7;
            verify(tc.keysInside(panel), "style " + style + ": the keys stay in the panel after a style change");
        }
    }

    // A hundred extensions, the last one chosen: the twelve most common and the chosen one show, and Show all shows the rest.
    // Checked in the icons and the search styles, which show their lists without opening them.
    function test_a_hundred_extensions_show_twelve_and_the_chosen_one() {
        for (const style of [2, 6]) {
            const panel = panelWith(style);
            for (let i = 0; i < 100; i++)
                panel.choicesOf(1).append({
                    key: "e" + i,
                    label: "e" + i,
                    count: 100 - i,
                    chosen: i === 99,
                    pending: false,
                    failed: false
                });
            panel.refreshFacets();
            compare(shownChoices(panel, "e"), 13, "style " + style + ": twelve most common and the chosen one");
            verify(choiceOf(panel, "e99") !== null && choiceOf(panel, "e99").visible, "style " + style + ": the chosen one shows");
            const extensions = findItem(panel, item => item.objectName === "filterEditor" && item.facet === 1);
            const showAll = findItem(extensions, item => String(item.text).indexOf("ui-show-all") === 0);
            verify(showAll !== null && showAll.visible, "style " + style + ": Show all is shown");
            showAll.click();
            compare(shownChoices(panel, "e"), 100, "style " + style + ": Show all shows every extension");
        }
    }

    // At 760 by 480 the panel is 300 wide: with a very long choice name, nothing in any style runs past the panel's edges.
    function test_every_style_fits_the_panel_at_300_by_480() {
        for (let style = 0; style < 7; style++) {
            const panel = createTemporaryObject(panelC, tc, {
                width: 300,
                height: 480
            });
            verify(panel !== null);
            panel.choicesOf(0).append({
                key: "long",
                label: "A very long lengthened choice name that goes on past any width of the panel",
                count: 123456789,
                chosen: false,
                pending: false,
                failed: false
            });
            panel.refreshFacets();
            panel.filterStyle = style;
            const bad = overflowing(panel, panel);
            verify(bad === null, "style " + style + ": " + (bad !== null ? (bad.objectName || bad.toString()) : "") + " runs past the panel");
        }
    }
}
