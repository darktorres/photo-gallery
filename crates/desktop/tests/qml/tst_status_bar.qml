// The status bar (StatusBar.qml): its line of the selection, the write-back status, the toast and the inbox's button, and the
// background work's line in it (TaskIndicator, tst_task_indicator.qml has its card). An info toast goes by itself unless the
// screenshots hold it. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.library

TestCase {
    id: tc
    name: "StatusBar"
    visible: true
    when: windowShown
    width: 1000
    height: 200

    Component {
        id: barC
        StatusBar {
            selection: ""
            writeStatus: ""
            writeFailed: false
            toast: ""
            toastLevel: 0
            unread: 0
            inboxPasses: 0
            devMode: false
        }
    }

    // The lanes' rows, as the LaneModel's roles, with its summary: a list of them is set per test.
    Component {
        id: laneListC
        ListModel {
            property string summaryText: ""
            property int summaryFailed: 0
            property int summaryKind: -1
        }
    }

    SignalSpy {
        id: pauseSpy
        signalName: "lanePauseRequested"
    }

    // A bar with the given rows and summary, and the rows' pause clicks counted.
    function laneBar(rows: var, summary: string, kind: int): var {
        const model = createTemporaryObject(laneListC, tc);
        verify(model !== null);
        for (const row of rows)
            model.append(row);
        model.summaryText = summary;
        model.summaryKind = kind;
        const b = createTemporaryObject(barC, tc, {
            laneModel: model,
            laneSummary: summary,
            laneSummaryKind: kind
        });
        verify(b !== null);
        pauseSpy.target = b;
        pauseSpy.clear();
        waitForRendering(b);
        return b;
    }

    SignalSpy {
        id: inboxSpy
        signalName: "inboxRequested"
    }

    // The toast is a Tab stop while it shows (F50): Enter and Space open the inbox, as a click does; hidden, it is not a stop.
    function test_the_toast_is_a_tab_stop_that_opens_the_inbox() {
        const b = createTemporaryObject(barC, tc);
        verify(b !== null);
        b.toast = "Cropped copies saved";
        const row = findChild(b, "toastRow");
        verify(row.visible);
        verify(row.activeFocusOnTab, "the message is a Tab stop while it shows");
        inboxSpy.target = b;
        inboxSpy.clear();
        tc.Window.window.requestActivate();
        tryVerify(() => tc.Window.window.active, 3000, "the test window is active");
        row.forceActiveFocus();
        tryVerify(() => row.activeFocus);
        keyClick(Qt.Key_Return);
        compare(inboxSpy.count, 1);
        keyClick(Qt.Key_Space);
        compare(inboxSpy.count, 2);
        b.toast = "";
        verify(!row.visible, "no toast, no stop");
    }

    // An info toast's timer runs, unless the toast is held (the screenshots); a warning's never runs.
    function test_an_info_toast_goes_by_itself_unless_held() {
        const b = createTemporaryObject(barC, tc);
        verify(b !== null);
        const timer = findChild(b, "toastTimer");
        verify(!timer.running);
        b.toast = "Cropped copies saved";
        verify(timer.running);
        b.toastHeld = true;
        verify(!timer.running);
        b.toastHeld = false;
        b.toastLevel = 1;
        verify(!timer.running);
    }

    // The background work's line is in the status row, with its words from the model's summary, and its icon's kind.
    function test_the_background_work_is_one_line_in_the_status_row() {
        const b = laneBar([
            {
                number: 1,
                pausable: true,
                label: "E:",
                line: "Importing 1 of 4",
                detail: "",
                kind: 0,
                failed: "",
                failedPass: -1,
                paused: false,
                working: true,
                progress: 0.25,
                indeterminate: false,
                inboxPasses: 0
            },
        ], "E: · Importing 1 of 4", 0);
        const indicator = findChild(b, "taskIndicator");
        verify(indicator !== null);
        verify(indicator.visible, "a row's work shows the line");
        compare(findChild(indicator, "taskSummary").text, "E: · Importing 1 of 4");
        compare(indicator.iconName, "running.svg");
        const statusRow = findChild(b, "statusRow");
        verify(indicator.mapToItem(b, 0, 0).y >= statusRow.mapToItem(b, 0, 0).y - 1, "the line is in the status row, not above it");
        compare(indicator.width, b.width < 1200 ? 160 : 300, "the line is 160 px in a window under 1200 px, else 300");
    }

    // No work, no line: the indicator is not there.
    function test_no_background_work_shows_no_line() {
        const b = laneBar([], "", -1);
        verify(!findChild(b, "taskIndicator").visible, "no summary, no line");
    }

    // The card's pause and failed link reach the status bar's signals with the lane's number (the card is tested in
    // tst_task_indicator.qml; here the signal is forwarded).
    function test_a_row_pause_is_forwarded_with_its_lane_number() {
        const b = laneBar([], "", -1);
        const indicator = findChild(b, "taskIndicator");
        verify(indicator !== null);
        indicator.pauseRequested(7, true);
        compare(pauseSpy.count, 1);
        compare(pauseSpy.signalArguments[0][0], 7, "the lane's number");
        compare(pauseSpy.signalArguments[0][1], true);
    }
}
