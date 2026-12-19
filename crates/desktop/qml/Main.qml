// The window, from the app's start to its end. It shows the app's open while that takes a while (OpeningView), and then its page
// (GalleryPage), which is the gallery. Nothing here needs the open app: everything that does is in the page, which is made only
// once the app is open.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Window
import pg.gallery
import pg.gallery.app

ApplicationWindow {
    id: win
    Words {
        id: words
    }
    width: 1600
    height: 1000
    // The smallest window the layout is drawn for: the grid, the tree and the filter panel at their minimum widths (760 x 480).
    minimumWidth: 760
    minimumHeight: 480
    // Shown after the load, once it can be handed the app's D3D11 device (src/gpu_device.rs).
    visible: false
    title: win.page ? win.page.title : words.text("ui-app-name")
    color: Theme.windowFill
    // The text size of every label that does not set its own (the one set of rules: 13 px body text).
    font.pixelSize: Theme.textSize
    palette {
        window: Theme.paletteWindow
        windowText: Theme.paletteText
        base: Theme.paletteBase
        alternateBase: Theme.alternateRow
        text: Theme.paletteText
        button: Theme.paletteButton
        buttonText: Theme.paletteText
        highlight: Theme.chosenRow
        highlightedText: Theme.paletteHighlightedText
        mid: Theme.paletteMid
        dark: Theme.paletteDark
        light: Theme.paletteLight
        placeholderText: Theme.palettePlaceholderText
    }

    // The window's focus, for the focus guard and the press rule (WindowFocus): the window is the one that reports it (plan D4).
    Binding {
        target: WindowFocus
        property: "item"
        value: win.activeFocusItem
    }
    Binding {
        target: WindowFocus
        property: "active"
        value: win.active
    }

    // The page, once the app is open.
    readonly property GalleryPage page: view.pageItem as GalleryPage
    // What the screenshot hook reads (cpp/screenshot.cpp): the window is as the command line asked for it. That is the page's
    // to say, or it is the screen of the opening that the command line holds.
    readonly property bool ready: win.page ? win.page.ready : appStart.posed && view.shown
    // The page's core, for the screenshot hook's settle check: its pending pauses are asked (cpp/screenshot.cpp). And for the
    // live reload, which tells it that the window was made again (cpp/live_reload.cpp).
    readonly property var shellCore: win.page ? win.page.shellCore : null

    // The app's open, followed from its start (src/startup.rs). An app that is open by now is so from here on, and the page is
    // made with the window: a quick start shows nothing before it.
    Startup {
        id: appStart
    }

    // The GUI thread's heartbeat (src/trace.rs in desktop-shared, `HEARTBEAT`): the watchdog's pulse of this thread, and the
    // gauge of how late each beat came (`ui.lag_ms`).
    Stages {
        id: stages
    }
    Timer {
        interval: 1000
        repeat: true
        running: true
        onTriggered: stages.heartbeat()
    }

    OpeningView {
        id: view
        anchors.fill: parent
        focus: true
        startup: appStart
        page: Component {
            GalleryPage {
                window: win
                windowActive: win.active
                pixelRatio: win.devicePixelRatio
            }
        }
        onEnded: status => Qt.exit(status)
        onRefreshRequested: appStart.refresh()
        onStopRequested: appStart.close()
        onRetryRequested: appStart.tryAgain()
    }

    // Closed with the page: the page hears it too, and saves what waits to be saved. Before it, the opening has the say.
    onClosing: close => {
        if (!win.page)
            close.accepted = view.closeRequested();
    }
}
