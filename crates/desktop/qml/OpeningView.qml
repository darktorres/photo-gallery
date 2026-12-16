// The window's content from the app's start on: how far the app's open is, once that takes longer than a moment; why it did not
// open, with what can be done about it; and the page, made once the app is open. The page is the window's to give (Main), so
// nothing here knows the gallery, and the tests give a page of their own.
pragma ComponentBehavior: Bound

import QtQuick
import pg.gallery
import pg.gallery.app

Item {
    id: view

    // The app's open (Startup, src/startup.rs), which this follows. What it asks of it goes out as the signals below.
    required property Startup startup
    // What is made once the app is open.
    required property Component page
    // The page, once it is made.
    readonly property Item pageItem: pageLoader.item as Item

    // The app is opening: there is no page yet, and no failure to show.
    readonly property bool opening: !startup.opened && !startup.failed
    // The opening has taken long enough to be worth showing (slowStart).
    property bool slow: false
    // One of the screens shown before the page is up.
    readonly property bool shown: preparing.visible || failure.visible

    // The application is to end now, with `status`: the app will not open.
    signal ended(status: int)
    // How far the opening is has to be read again, before this returns (Startup.refresh).
    signal refreshRequested
    // The opening is to stop (Startup.close).
    signal stopRequested
    // The app is to be opened again (Startup.tryAgain).
    signal retryRequested

    // The parts, for the tests.
    property alias preparingScreen: preparing
    property alias failedScreen: failure

    // The window is asked to close before there is a page. True when it can close now. While the app opens it can't: the window
    // stays and says that it is closing, the opening is stopped, and `ended` follows.
    function closeRequested(): bool {
        if (startup.failed) {
            ended(1);
            return true;
        }
        stopRequested();
        return false;
    }

    Connections {
        target: view.startup
        function onOver(status: int) {
            view.ended(status);
        }
    }

    Loader {
        id: pageLoader
        anchors.fill: parent
        // The keys go to the page, which gives them to its grid.
        focus: true
        active: view.startup.opened
        sourceComponent: view.page
    }

    // Most starts are over before this, and show nothing but the page.
    Timer {
        id: slowStart
        interval: 300
        running: view.opening && !view.slow
        onTriggered: {
            view.refreshRequested();
            view.slow = true;
        }
    }
    // How far the opening is, read while it is shown.
    Timer {
        interval: 100
        repeat: true
        running: view.opening && view.slow
        onTriggered: view.refreshRequested()
    }
    // A step that can't be cut short is not waited for longer than this: every step can end at any point, and the next start
    // carries on.
    Timer {
        interval: 2000
        running: view.startup.closing
        onTriggered: view.ended(0)
    }

    Preparing {
        id: preparing
        anchors.fill: parent
        visible: view.opening && (view.slow || view.startup.closing)
        step: view.startup.step
        count: view.startup.count
        fraction: view.startup.fraction
        elapsed: view.startup.elapsed
        closing: view.startup.closing
    }

    OpenFailed {
        id: failure
        anchors.fill: parent
        visible: view.startup.failed
        reason: view.startup.reason
        hasFolder: view.startup.folderUrl.length > 0
        onRetryRequested: view.retryRequested()
        onFolderRequested: Qt.openUrlExternally(view.startup.folderUrl)
        onQuitRequested: view.ended(1)
    }
}
