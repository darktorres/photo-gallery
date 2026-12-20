// The top bar (TopBar.qml): what it gives up as the window narrows, in its fixed order, and the controls the keys are on are
// never among what it gives up. The clear link reports the clear. Run by `just qmltest`.
import QtQuick
import QtQuick.Controls
import QtTest
import pg.gallery

TestCase {
    id: tc
    name: "TopBar"
    visible: true
    when: windowShown
    width: 1600
    height: 100

    Component {
        id: hostC
        Item {
            height: 46
        }
    }

    Component {
        id: barC
        TopBar {
            folder: "D:/photos"
            recursive: false
            folderKind: 2
            descending: false
            savedViews: []
            hasSavedViews: false
            loading: false
            fileCount: 24
            filterActive: 2
            filterTotal: 40
            hidden: 3
            filterCountsPending: false
            filterCountsFailed: false
            filtersOpen: true
            rowHeight: 220
            minRowHeight: 80
            maxRowHeight: 600
        }
    }

    SignalSpy {
        id: clearSpy
        signalName: "clearRequested"
    }

    // A bar in a host of the given width (the bar fills the host, as the page's top bar does).
    function barAt(width: real): var {
        const host = createTemporaryObject(hostC, tc, {
            width: width
        });
        verify(host !== null);
        const bar = createTemporaryObject(barC, host);
        verify(bar !== null);
        return bar;
    }

    // Narrows the bar's host to `width`: the bar's step follows.
    function resize(bar: var, width: real) {
        bar.parent.width = width;
    }

    function test_nothing_is_given_up_when_the_bar_is_wide() {
        const bar = barAt(2400);
        compare(bar.step, 0);
        verify(bar.need(0) <= 2400);
        verify(findChild(bar, "sizeBox").visible);
        verify(findChild(bar, "sizeSlider").visible);
        verify(findChild(bar, "clearFromBar").visible);
        compare(findChild(bar, "library").display, AbstractButton.TextBesideIcon);
    }

    // The number box goes first, then the rest of its step: the slider stays until the later steps.
    function test_the_number_box_goes_first_and_the_slider_stays() {
        const bar = barAt(2400);
        resize(bar, bar.need(1));
        compare(bar.step, 1);
        compare(findChild(bar, "sizeBox").visible, false);
        verify(findChild(bar, "sizeSlider").visible);
    }

    // A number box with the keys is not given up: digits typed in it are rating keys, and the grid would take them.
    function test_a_number_box_with_the_keys_stays_when_the_bar_narrows() {
        const bar = barAt(2400);
        const box = findChild(bar, "sizeBox");
        box.forceActiveFocus();
        verify(box.activeFocus);
        // Narrowed past the step that gives the box up when it is not on the keys: it stays, with its focus.
        resize(bar, bar.need(3));
        verify(bar.step >= 1);
        verify(box.visible);
        verify(box.activeFocus);
    }

    // The size box follows the row height whatever set it, also after the user typed and stepped in it (the box sets its own
    // value then, which would end a plain binding).
    function test_the_size_box_follows_the_row_height_after_a_typed_value() {
        const bar = barAt(2400);
        const box = findChild(bar, "sizeBox");
        compare(box.value, 220);
        const field = findChild(box, "numberField");
        field.forceActiveFocus();
        field.selectAll();
        keyClick(Qt.Key_3);
        keyClick(Qt.Key_0);
        keyClick(Qt.Key_0);
        keyClick(Qt.Key_Return);
        compare(box.value, 300, "the typed value is applied");
        keyClick(Qt.Key_Up);
        compare(box.value, 301, "a step");
        bar.rowHeight = 250.4;
        compare(box.value, 250, "the box follows the row height again");
    }

    // A slider with the keys is not given up either.
    function test_a_slider_with_the_keys_stays_when_the_bar_narrows() {
        const bar = barAt(2400);
        const slider = findChild(bar, "sizeSlider");
        slider.forceActiveFocus();
        verify(slider.activeFocus);
        resize(bar, bar.need(6));
        verify(slider.visible);
        verify(slider.activeFocus);
    }

    // At the fourth step the Library button shows its icon alone, and its word is in the tooltip.
    function test_the_library_button_is_icon_only_from_the_fourth_step() {
        const bar = barAt(2400);
        resize(bar, bar.need(4));
        compare(bar.step, 4);
        compare(findChild(bar, "library").display, AbstractButton.IconOnly);
    }

    // The clear link is the bar's to report: a click asks for the clear, and the bar does not clear the filters itself.
    function test_the_clear_link_asks_for_the_clear() {
        const bar = barAt(2400);
        clearSpy.target = bar;
        clearSpy.clear();
        // The bar is wider than the test window, so its link is not under a mouse click: the link's clicked is emitted instead.
        findChild(bar, "clearFromBar").clicked();
        compare(clearSpy.count, 1);
    }

    // The count says how far the list's read is. Each row: the read's state, then the text with no filter and with one.
    function test_the_count_says_how_far_the_read_is_data() {
        return [
            {
                tag: "whole",
                state: {},
                plain: "ui-files:24 24",
                filtered: "ui-files-of:24"
            },
            {
                // A list read again with nothing new to show: the count stands.
                tag: "read again",
                state: {
                    loading: true
                },
                plain: "ui-files:24 24",
                filtered: "ui-files-of:24"
            },
            {
                tag: "another list",
                state: {
                    loading: true,
                    listReplacing: true,
                    listProgress: 30
                },
                plain: "ui-loading",
                filtered: "ui-loading"
            },
            {
                tag: "another list, sorted",
                state: {
                    loading: true,
                    listReplacing: true,
                    listSorting: true,
                    listProgress: 30
                },
                plain: "ui-reading-to-sort:30",
                filtered: "ui-reading-to-sort:30"
            },
            {
                tag: "growing, its length not known",
                state: {
                    loading: true,
                    listGrowing: true
                },
                plain: "ui-files-reading-unknown",
                filtered: "ui-matches-reading-unknown:24"
            },
            {
                tag: "growing",
                state: {
                    loading: true,
                    listGrowing: true,
                    listProgress: 0,
                    listTotal: 3000
                },
                plain: "ui-files-reading:3,000",
                filtered: "ui-matches-reading:24"
            },
            {
                tag: "failed",
                state: {
                    listIncomplete: true,
                    listTotal: 3000
                },
                plain: "ui-files-incomplete:24",
                filtered: "ui-matches-incomplete:24"
            },
            {
                tag: "failed, its length not known",
                state: {
                    listIncomplete: true
                },
                plain: "ui-files-incomplete-unknown:24",
                filtered: "ui-matches-incomplete:24"
            }
        ];
    }
    function test_the_count_says_how_far_the_read_is(row) {
        const bar = barAt(2400);
        for (const name in row.state)
            bar[name] = row.state[name];
        const count = findChild(bar, "count");
        compare(count.text, row.filtered);
        bar.filterActive = 0;
        compare(count.text, row.plain);
        const failed = row.tag.startsWith("failed");
        compare(findChild(bar, "readAgain").visible, failed, "only a list that failed offers to be read again");
        compare(count.color, failed ? Theme.dangerText : Theme.captionText);
    }

    // The bar gives nothing more up while a list is read, however long the count's text is.
    function test_a_read_does_not_move_the_bar() {
        const bar = barAt(2400);
        for (let step = 0; step < 9; step++) {
            resize(bar, bar.need(step));
            const before = bar.step;
            bar.listGrowing = true;
            compare(bar.step, before, "step " + step);
            bar.listGrowing = false;
        }
    }

    // "Try again" stays when the count has gone, as the only way to read the rest, and the bar only reports it.
    function test_try_again_stays_in_a_narrow_bar() {
        const bar = barAt(2400);
        bar.listIncomplete = true;
        resize(bar, bar.need(9));
        compare(bar.step, 9);
        compare(findChild(bar, "count").visible, false);
        const again = findChild(bar, "readAgain");
        verify(again.visible);
        againSpy.target = bar;
        againSpy.clear();
        again.clicked();
        compare(againSpy.count, 1);
    }

    SignalSpy {
        id: againSpy
        signalName: "readAgainRequested"
    }

    // With no filter on, the clear link is not there.
    function test_the_clear_link_is_off_with_no_filter() {
        const bar = barAt(2400);
        bar.filterActive = 0;
        compare(findChild(bar, "clearFromBar").visible, false);
    }
}
