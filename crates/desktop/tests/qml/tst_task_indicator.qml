// The task indicator (TaskIndicator.qml) and its card's rows (TaskRow.qml), with the LaneModel's rows and summary set by the test.
// The line shows the summary with its icon; the card opens on a rest of the pointer and closes after it leaves, a click pins it
// open until Escape; a row's Pause sends the state it is not showing; only the current row's Pause and failed link are Tab
// stops; and presses are ignored for 500 ms after the rows change. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.library

TestCase {
    id: tc
    name: "TaskIndicator"
    visible: true
    when: windowShown
    width: 1000
    height: 600

    Component {
        id: modelC
        ListModel {
            property string summaryText: ""
            property int summaryFailed: 0
            property int summaryKind: -1
        }
    }

    Component {
        id: indicatorC
        TaskIndicator {
            width: 300
            inboxPasses: 0
        }
    }

    Component {
        id: rowC
        TaskRow {
            index: 0
            number: 1
            pausable: true
            label: "E:"
            line: "Importing 1 of 4"
            detail: "3/s · 1 min"
            kind: 0
            failed: ""
            failedPass: -1
            paused: false
            working: true
            progress: 0.25
            indeterminate: false
            inboxPasses: 0
        }
    }

    // A row's values, as the LaneModel's roles give them.
    function rowData(number: int, label: string, kind: int, extra: var): var {
        return Object.assign({
            number: number,
            pausable: kind !== 3 && number >= 0,
            label: label,
            line: "Importing 1 of 4",
            detail: kind === 0 ? "3/s · 1 min" : "",
            kind: kind,
            failed: "",
            failedPass: -1,
            paused: kind === 1,
            working: kind === 0,
            progress: kind === 0 ? 0.25 : 0,
            indeterminate: false,
            inboxPasses: 0
        }, extra ?? {});
    }

    // An indicator with the given rows and summary: { indicator, model }.
    function indicatorWith(rows: var, summary: string, kind: int): var {
        const model = createTemporaryObject(modelC, tc);
        verify(model !== null);
        for (const row of rows)
            model.append(row);
        model.summaryText = summary;
        model.summaryKind = kind;
        // The status bar passes the model's summary on: the line takes it as its own.
        const indicator = createTemporaryObject(indicatorC, tc, {
            laneModel: model,
            summary: summary,
            summaryKind: kind
        });
        verify(indicator !== null);
        waitForRendering(indicator);
        return {
            indicator: indicator,
            model: model
        };
    }

    // The card's list, opened by a click on the line (which pins it), with its rows made.
    function pinnedCard(indicator: var): var {
        mouseClick(indicator);
        const card = findChild(indicator, "taskCard");
        tryVerify(() => card.opened, 2000, "a click opens the card");
        const list = findChild(indicator, "taskList");
        tryVerify(() => list.count === list.model.count && list.itemAtIndex(0) !== null, 2000, "its rows are made");
        return list;
    }

    // A row alone: its Pause sends the state it is not showing.
    function test_a_row_pause_sends_the_state_it_is_not_showing() {
        const running = createTemporaryObject(rowC, tc);
        verify(running !== null);
        const spy = createTemporaryObject(pauseSpyC, tc, {
            target: running
        });
        mouseClick(findChild(running, "taskToggle"));
        compare(spy.count, 1);
        compare(spy.signalArguments[0][0], true, "a running lane is to be paused");
        const paused = createTemporaryObject(rowC, tc, {
            paused: true,
            working: false
        });
        spy.target = paused;
        spy.clear();
        mouseClick(findChild(paused, "taskToggle"));
        compare(spy.count, 1);
        compare(spy.signalArguments[0][0], false, "a paused lane is to be resumed");
        compare(findChild(paused, "taskBar").visible, false, "a paused lane with no pass has no bar");
    }

    Component {
        id: pauseSpyC
        SignalSpy {
            signalName: "pauseRequested"
        }
    }

    // The bar is indeterminate only for a running lane with no known total, never for a paused one.
    function test_the_bar_is_indeterminate_only_for_a_running_unknown_total() {
        const running = createTemporaryObject(rowC, tc, {
            indeterminate: true
        });
        verify(findChild(running, "taskBar").indeterminate);
        const paused = createTemporaryObject(rowC, tc, {
            indeterminate: true,
            paused: true
        });
        verify(!findChild(paused, "taskBar").indeterminate);
    }

    // The crop has no Pause and no bar of its own unless it works; a folder with no lane has neither.
    function test_a_row_with_no_lane_has_no_pause() {
        const folder = createTemporaryObject(rowC, tc, {
            number: -1,
            pausable: false,
            label: "",
            kind: 3,
            working: false,
            line: "Folder not found · D:\\Photos · no such folder"
        });
        verify(!findChild(folder, "taskToggle").visible);
        verify(!findChild(folder, "taskBar").visible);
        compare(findChild(folder, "taskBadge").text, "•", "a row with no drive shows a dot");
    }

    // The failed link is a Tab stop only on the current row, and it opens the ledger when linked.
    function test_the_failed_link_is_a_tab_stop_on_the_current_row_only() {
        const row = createTemporaryObject(rowC, tc, {
            failed: "2 failed",
            failedPass: 0,
            inboxPasses: 1
        });
        const link = findChild(row, "taskFailed");
        const spy = createTemporaryObject(failedSpyC, tc, {
            target: row
        });
        verify(link.visible);
        verify(!link.activeFocusOnTab, "not current: not a stop");
        row.current = true;
        verify(link.activeFocusOnTab, "the current row's link is a stop");
        mouseClick(link);
        compare(spy.count, 1);
        compare(spy.signalArguments[0][0], 0, "the ledger of the pass");
    }

    Component {
        id: failedSpyC
        SignalSpy {
            signalName: "failedRequested"
        }
    }

    // The line shows the summary, with the icon of its most important kind.
    function test_the_line_says_the_summary_with_its_icon() {
        const made = indicatorWith([rowData(1, "D:", 1)], "Paused: D:", 1);
        const indicator = made.indicator;
        verify(indicator.visible);
        compare(findChild(indicator, "taskSummary").text, "Paused: D:");
        compare(indicator.iconName, "pause.svg");
        const none = indicatorWith([], "", -1);
        verify(!none.indicator.visible, "no summary, no line");
    }

    // The pointer resting on the line opens the card; leaving the line and the card closes it.
    function test_the_card_opens_on_a_rest_and_closes_after_the_pointer_leaves() {
        const made = indicatorWith([rowData(1, "D:", 0)], "D: · Importing 1 of 4", 0);
        const indicator = made.indicator;
        const card = findChild(indicator, "taskCard");
        verify(!card.opened);
        mouseMove(indicator, indicator.width / 2, indicator.height / 2);
        tryVerify(() => card.opened, 2000, "the card opens after the pointer rests on the line");
        mouseMove(tc, tc.width - 4, tc.height - 4);
        tryVerify(() => !card.opened, 3000, "and it closes after the pointer leaves");
    }

    // A click pins the card: it stays open with the pointer elsewhere, and Escape closes it.
    function test_a_click_pins_the_card_until_escape() {
        const made = indicatorWith([rowData(1, "D:", 0)], "D: · Importing 1 of 4", 0);
        const indicator = made.indicator;
        const list = pinnedCard(indicator);
        const card = findChild(indicator, "taskCard");
        verify(card.pinned);
        mouseMove(tc, tc.width - 4, tc.height - 4);
        wait(500);
        verify(card.opened, "a pinned card stays open");
        tryVerify(() => list.activeFocus, 2000, "the list has the keys");
        keyClick(Qt.Key_Escape);
        tryVerify(() => !card.opened, 2000, "Escape closes it");
        verify(!card.pinned);
    }

    // Only the current row's Pause is a Tab stop: Up and Down move the stop with the current row.
    function test_only_the_current_rows_pause_is_a_tab_stop() {
        const made = indicatorWith([rowData(1, "D:", 0), rowData(2, "F:", 1)], "2 lanes", -1);
        const list = pinnedCard(made.indicator);
        tryVerify(() => list.itemAtIndex(1) !== null, 2000);
        const first = findChild(list.itemAtIndex(0), "taskToggle");
        const second = findChild(list.itemAtIndex(1), "taskToggle");
        verify(first.activeFocusOnTab, "the current row's Pause is a stop");
        verify(!second.activeFocusOnTab, "another row's Pause is not");
        list.currentIndex = 1;
        tryVerify(() => second.activeFocusOnTab && !first.activeFocusOnTab, 2000, "the stop moves with the current row");
    }

    // The rows are moving for 500 ms after a change: a press then goes nowhere; afterwards it does.
    function test_presses_wait_for_the_rows_to_settle_after_a_change() {
        const made = indicatorWith([rowData(1, "D:", 0)], "D: · Importing 1 of 4", 0);
        const indicator = made.indicator;
        const spy = createTemporaryObject(pauseSpyC, tc, {
            target: indicator
        });
        const list = pinnedCard(indicator);
        const quiet = findChild(indicator, "taskQuietTimer");
        verify(!quiet.running, "nothing changed yet");
        made.model.append(rowData(2, "F:", 1));
        verify(quiet.running, "a row was added: presses wait");
        mouseClick(findChild(list.itemAtIndex(0), "taskToggle"));
        compare(spy.count, 0, "a press during the change goes nowhere");
        tryVerify(() => !quiet.running, 2000, "the wait ends");
        mouseClick(findChild(list.itemAtIndex(0), "taskToggle"));
        compare(spy.count, 1, "after the wait the press is the row's");
        compare(spy.signalArguments[0][0], 1, "the Pause names the lane");
    }
}
