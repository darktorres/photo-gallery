// The filter panel (FilterPanel) and its seven styles: each style shows the filters, a choice toggles its facet, a clear button
// clears its facet and keeps the keys in the panel (never on the grid), the extensions past the twelve most common wait for
// "Show all", the rejected line shows while it filters, a refused one-of-three puts its box back, the name is typed into the
// query, and the search finds a filter by its choices. Also: every list facet chooses and unchooses, the one-of-three facets
// refuse while their detection is off, a bad range or date shows and Escape puts it back, pending and failed counts show their
// marks, Clear all works by the keys, the arrows move along a list and Tab leaves it, and Down from the search box takes the
// first shown filter. Run by `just qmltest`.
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

    // Every list facet: a choice is chosen and unchosen by its click, one toggle each (the icons style shows every list).
    // `choicesOf` takes the panel's list index; the toggle names the facet the list is for (its FacetChoices.facet).
    function test_every_list_facet_chooses_and_unchooses() {
        for (const index of [0, 1, 2, 3, 7]) {
            const panel = panelWith(2);
            const facet = panel.choicesOf(index).facet;
            panel.choicesOf(index).append({
                key: "k",
                label: "K",
                count: 1,
                chosen: false,
                pending: false,
                failed: false
            });
            const choice = choiceOf(panel, "k");
            verify(choice !== null && choice.visible, "facet " + facet + ": its choice is shown");
            choice.click();
            panel.choicesOf(index).setProperty(0, "chosen", true);
            choice.click();
            compare(panel.filtersModel.calls, ["toggle " + facet + " k", "toggle " + facet + " k"], "list " + index + ": chosen, then unchosen");
        }
    }

    // The one-of-three facets: each choice is set, and "any" puts it back. A choice that needs duplicates or borders is refused
    // while that detection is off, and the box is refused (the signal says so) and nothing is called.
    function test_one_of_three_facets_set_each_choice_and_refuse_while_detection_is_off() {
        const panel = panelWith(0);
        duplicatesBlockedSpy.target = panel;
        duplicatesBlockedSpy.clear();
        panel.duplicatesOn = false;
        compare(panel.chooseOneOf(11, 1), false, "duplicates: refused while detection is off");
        compare(panel.chooseOneOf(11, 0), true, "duplicates: any is always allowed");
        panel.duplicatesOn = true;
        compare(panel.chooseOneOf(11, 2), true, "duplicates: a choice is set once detection is on");
        compare(duplicatesBlockedSpy.count, 1, "one refusal was reported");
        compare(panel.filtersModel.calls, ["duplicates 0", "duplicates 2"]);

        panel.filtersModel.calls = [];
        panel.bordersOn = false;
        compare(panel.chooseOneOf(14, 1), false, "borders: refused while borders are off");
        compare(panel.chooseOneOf(14, 0), true, "borders: any is always allowed");
        panel.bordersOn = true;
        compare(panel.chooseOneOf(14, 1), true, "borders: a choice is set once borders are on");
        compare(panel.chooseOneOf(15, 2), true, "fix marks take any choice");
        compare(panel.filtersModel.calls, ["review 0", "review 1", "fix 2"]);
    }

    // A range that is not a value is shown in the danger colour, and Escape puts back the bound in force (the stub's bound is "").
    function test_a_bad_range_is_shown_and_escape_puts_it_back() {
        const panel = panelWith(2);
        const low = findItem(panel, item => item.end === 0 && item.owner !== undefined && item.owner.facet === 5);
        verify(low !== null, "the Size low bound is shown");
        low.forceActiveFocus(Qt.TabFocusReason);
        keyClick("b");
        keyClick("a");
        keyClick("d");
        compare(low.text, "bad");
        compare(low.bad, true, "a value that is not one is bad");
        compare(low.color, Theme.dangerText, "a bad bound is in the danger colour");
        verify(panel.filtersModel.calls.indexOf("bound 0 0 bad") >= 0, "the bad text is sent to the query");
        keyClick(Qt.Key_Escape);
        compare(low.text, "", "Escape puts the bound in force back");
        compare(low.bad, false, "the restored bound is not bad");
    }

    // A choice whose counts are still coming shows a pending mark, and one whose counts failed shows a failed mark, not a count.
    function test_pending_and_failed_counts_show_their_marks() {
        const panel = panelWith(2);
        panel.choicesOf(0).append({
            key: "waiting",
            label: "Waiting",
            count: 0,
            chosen: false,
            pending: true,
            failed: false
        });
        panel.choicesOf(0).append({
            key: "broken",
            label: "Broken",
            count: 0,
            chosen: false,
            pending: false,
            failed: true
        });
        panel.choicesOf(0).append({
            key: "counted",
            label: "Counted",
            count: 7,
            chosen: false,
            pending: false,
            failed: false
        });
        compare(choiceOf(panel, "waiting").countText, "ui-count-pending", "a pending choice shows the pending mark");
        compare(choiceOf(panel, "broken").countText, "ui-count-failed", "a failed choice shows the failed mark");
        verify(choiceOf(panel, "counted").countText !== "ui-count-pending" && choiceOf(panel, "counted").countText !== "ui-count-failed", "a counted choice shows its count");
    }

    // The clear all button, by the keys: Space presses it, and the keys stay in the panel.
    function test_clear_all_by_the_keys() {
        const panel = panelWith(3);
        panel.filtersModel.activeFacets = [0, 2];
        panel.refreshFacets();
        const clearAll = findItem(panel, item => item.objectName === "clearAll");
        const styleBox = findItem(panel, item => item.objectName === "styleBox");
        verify(clearAll !== null && styleBox !== null);
        clearAll.forceActiveFocus(Qt.TabFocusReason);
        keyClick(Qt.Key_Space);
        compare(panel.filtersModel.calls, ["clearAll"], "Space clears every filter");
        verify(tc.keysInside(panel), "the keys stay in the panel after a keyboard Clear all");
    }

    // Down from the search box: the keys go to the first shown filter's choices, not to the grid (the search style).
    function test_down_from_the_search_box_takes_the_first_shown_filter() {
        const panel = panelWith(6);
        panel.choicesOf(0).append({
            key: "image",
            label: "Image",
            count: 3,
            chosen: false,
            pending: false,
            failed: false
        });
        panel.refreshFacets();
        const search = findItem(panel, item => item.placeholderText === "ui-search-filters");
        verify(search !== null, "the search box is shown");
        search.forceActiveFocus(Qt.TabFocusReason);
        keyClick(Qt.Key_Down);
        verify(!search.activeFocus, "Down leaves the search box");
        verify(tc.keysInside(panel), "the keys went to a filter in the panel");
    }

    // The editor of one filter (its body's keys are its `keys`), or null.
    function editorOf(panel: var, facet: int): var {
        return findItem(panel, item => item.objectName === "filterEditor" && item.facet === facet);
    }

    // The arrows move along a list's choices, and stop at its ends (the icons style, the Types list of three).
    function test_the_arrows_move_along_a_list_and_stop_at_its_ends() {
        const panel = panelWith(2);
        for (let i = 0; i < 3; i++)
            panel.choicesOf(0).append({
                key: "t" + i,
                label: "T" + i,
                count: 3 - i,
                chosen: false,
                pending: false,
                failed: false
            });
        const group = editorOf(panel, 0).keys;
        verify(group !== null, "the Types list has its keys");
        group.forceActiveFocus(Qt.TabFocusReason);
        compare(group.focusedLive(), 0, "the first choice has the keys");
        keyClick(Qt.Key_Right);
        compare(group.focusedLive(), 1, "Right moves to the next choice");
        keyClick(Qt.Key_Right);
        compare(group.focusedLive(), 2, "Right moves to the last choice");
        keyClick(Qt.Key_Right);
        compare(group.focusedLive(), 2, "Right at the last choice stays there");
        keyClick(Qt.Key_Left);
        compare(group.focusedLive(), 1, "Left moves back");
        verify(tc.keysInside(panel), "the arrows keep the keys in the panel");
    }

    // Tab leaves a list's choices for the next control, and the keys stay in the panel.
    function test_tab_leaves_a_list_and_the_keys_stay_in_the_panel() {
        const panel = panelWith(2);
        panel.choicesOf(0).append({
            key: "t0",
            label: "T0",
            count: 1,
            chosen: false,
            pending: false,
            failed: false
        });
        const group = editorOf(panel, 0).keys;
        group.forceActiveFocus(Qt.TabFocusReason);
        verify(group.activeFocus, "the list has the keys");
        keyClick(Qt.Key_Tab);
        verify(!group.activeFocus, "Tab moves the keys off the list");
        verify(tc.keysInside(panel), "the keys went to another control in the panel");
    }

    // A date bound that is not a date is shown in the danger colour, and Escape puts back the bound in force (the Date added).
    function test_a_bad_date_bound_is_shown_and_escape_puts_it_back() {
        const panel = panelWith(2);
        const from = findItem(panel, item => item.end === 0 && item.owner !== undefined && item.owner.facet === 8);
        verify(from !== null, "the first date bound is shown");
        from.forceActiveFocus(Qt.TabFocusReason);
        keyClick("b");
        keyClick("a");
        keyClick("d");
        compare(from.bad, true, "a date that is not one is bad");
        compare(from.color, Theme.dangerText);
        verify(panel.filtersModel.calls.indexOf("bound 3 0 bad") >= 0, "the bad text goes to the query as the date field");
        keyClick(Qt.Key_Escape);
        compare(from.text, "", "Escape puts the date back");
        compare(from.bad, false);
    }

    // Escape in a list changes no filter and keeps the keys on the list: the panel does not take Escape, so it goes up to the
    // page, which closes its top layer (tst_gallery_page).
    function test_escape_in_a_list_changes_no_filter_and_keeps_the_keys() {
        const panel = panelWith(2);
        panel.choicesOf(0).append({
            key: "t0",
            label: "T0",
            count: 1,
            chosen: false,
            pending: false,
            failed: false
        });
        const group = editorOf(panel, 0).keys;
        group.forceActiveFocus(Qt.TabFocusReason);
        verify(group.activeFocus, "the list has the keys");
        keyClick(Qt.Key_Escape);
        verify(group.activeFocus, "Escape leaves the keys on the list");
        verify(tc.keysInside(panel), "the keys stay in the panel");
        compare(panel.filtersModel.calls, [], "Escape changes no filter");
    }
}
