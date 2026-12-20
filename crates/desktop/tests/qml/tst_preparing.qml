// The window's content while the app opens (OpeningView, with Preparing and OpenFailed), over a stub of the opening: a quick
// start shows nothing before the page, a slow one shows its steps after a moment, a failed one says why and can be tried again,
// and a window closed meanwhile says that it is closing and ends. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.app

TestCase {
    id: tc
    name: "Preparing"
    visible: true
    when: windowShown
    width: 800
    height: 600

    Component {
        id: pageC
        Item {
            objectName: "thePage"
        }
    }
    // A view over an opening, whose first state is the rig's: a window is made in the middle of an opening, or after it.
    Component {
        id: rigC
        Item {
            id: rig
            property bool opened: false
            property bool failed: false
            property string reason: ""
            property string step: ""
            property string count: ""
            property real fraction: -1
            property int elapsed: 0
            property alias view: viewItem
            width: 800
            height: 600
            Startup {
                id: stub
                opened: rig.opened
                failed: rig.failed
                reason: rig.reason
                step: rig.step
                count: rig.count
                fraction: rig.fraction
                elapsed: rig.elapsed
            }
            OpeningView {
                id: viewItem
                anchors.fill: parent
                startup: stub
                page: pageC
                // As the window answers them (Main.qml).
                onRefreshRequested: stub.refresh()
                onStopRequested: stub.close()
                onRetryRequested: stub.tryAgain()
            }
        }
    }
    SignalSpy {
        id: ended
        signalName: "ended"
    }

    // A view over an opening in the state `state` gives it.
    function make(state) {
        const rig = createTemporaryObject(rigC, tc, state || {});
        verify(rig !== null);
        const view = rig.view;
        ended.target = view;
        ended.clear();
        return view;
    }

    function test_an_app_that_is_open_has_its_page_at_once() {
        const view = make({
            opened: true
        });
        compare(view.pageItem.objectName, "thePage");
        compare(view.pageItem.width, 800);
        verify(!view.shown);
    }

    function test_a_quick_open_never_shows_the_steps() {
        const view = make();
        compare(view.pageItem, null);
        wait(100);
        verify(!view.shown, "nothing is shown yet");
        view.startup.opened = true;
        compare(view.pageItem.objectName, "thePage");
        wait(400);
        verify(!view.shown, "and nothing is shown later");
        compare(view.startup.refreshes, 0);
    }

    function test_a_slow_open_shows_its_steps_then_the_page() {
        const view = make({
            step: "Making a safety copy",
            count: "1.5 GB of 47.1 GB",
            fraction: 0.25,
            elapsed: 65
        });
        verify(!view.shown);
        tryCompare(view, "shown", true, 2000);
        const screen = view.preparingScreen;
        compare(screen.stepLabel.text, "Making a safety copy");
        compare(screen.countLabel.text, "1.5 GB of 47.1 GB");
        compare(screen.elapsedLabel.text, "ui-preparing-elapsed:1:05");
        verify(!screen.bar.indeterminate);
        compare(screen.bar.value, 0.25);
        // Plan 5 says the bar keeps today's height, "22 px"; the bar as it is measures 24 px (the style's own), and it keeps that.
        compare(screen.bar.height, 24, "the progress bar keeps its height");
        verify(screen.safeLabel.visible);
        // How far it is is read again while it is shown.
        const read = view.startup.refreshes;
        tryVerify(() => view.startup.refreshes > read + 1, 2000);
        view.startup.fraction = -1;
        verify(screen.bar.indeterminate, "a step that can't tell how far it is moves without a share");

        view.startup.opened = true;
        verify(!view.shown);
        compare(view.pageItem.objectName, "thePage");
    }

    function test_a_failed_open_says_why_and_can_be_tried_again() {
        const view = make({
            failed: true,
            reason: "the folder <b>is</b> gone"
        });
        const screen = view.failedScreen;
        verify(view.shown && screen.visible && !view.preparingScreen.visible);
        compare(screen.reasonText.text, "the folder <b>is</b> gone");
        verify(!screen.folderButton.visible, "there is no folder to open");
        verify(screen.retryButton.activeFocus, "Enter tries again");
        keyClick(Qt.Key_Return);
        compare(view.startup.tries, 1);
        verify(!screen.visible && view.opening);
        // It fails again: the screen is back, and the button quits with a failure's status.
        view.startup.folderUrl = "file:///C:/catalog";
        view.startup.failed = true;
        verify(screen.visible && screen.folderButton.visible);
        mouseClick(screen.quitButton);
        compare(ended.count, 1);
        compare(ended.signalArguments[0][0], 1);
    }

    function test_a_window_closed_meanwhile_says_so_and_ends_when_the_opening_has() {
        const view = make({
            step: "Moving your library"
        });
        verify(!view.closeRequested(), "the window stays until the opening has ended");
        compare(view.startup.stops, 1);
        const screen = view.preparingScreen;
        verify(screen.visible, "at once, also before the steps are shown");
        compare(screen.stepLabel.text, "ui-closing");
        verify(screen.bar.indeterminate && !screen.safeLabel.visible && !screen.countLabel.visible);
        compare(ended.count, 0);
        view.startup.over(0);
        compare(ended.count, 1);
        compare(ended.signalArguments[0][0], 0);
    }

    function test_a_window_closed_meanwhile_does_not_wait_for_a_step_that_goes_on() {
        const view = make();
        view.closeRequested();
        wait(1000);
        compare(ended.count, 0, "the opening has two seconds");
        tryCompare(ended, "count", 1, 3000);
        compare(ended.signalArguments[0][0], 0);
    }

    function test_a_window_closed_after_a_failure_closes() {
        const view = make({
            failed: true,
            reason: "why"
        });
        verify(view.closeRequested());
        compare(view.startup.stops, 0, "there is nothing to stop");
        compare(ended.signalArguments[0][0], 1);
    }
}
