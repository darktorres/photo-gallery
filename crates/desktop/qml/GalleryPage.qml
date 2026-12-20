// The window's page, which the window makes once the app is open (Main): the composition of the top bar, the folder tree and
// the grid, the status bar, the filters and the viewer, and the panels made when first needed. It owns the Rust objects (the
// gallery, the folders, the library, the shell) and makes their calls; the components report what the user asks for through
// signals. The window's policy, the start and the listing included, is in Shell (the controller in pg-client); what is here is
// what it asks for, the positions and the test hooks (TestHooks).
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import QtQuick.Window
import pg.gallery
import pg.gallery.app
import pg.gallery.library
import pg.gallery.search
import pg.gallery.view

Item {
    id: page
    Words {
        id: words
    }

    // A layer is open over the page: a panel, or the viewer. Its own Escape closes it; the page's keys wait for it.
    // The Yandex search's panel, once made (the loader's item, typed here for its `visible`).
    readonly property YandexPanel yandexPanelItem: yandexLoader.item as YandexPanel
    readonly property bool layerOpen: libraryOpen || logOpen || inboxOpen || viewerItem.visible || (yandexPanelItem !== null && yandexPanelItem.visible)

    // The page is the window's lowest layer (plan 4.1, LayerStack): made, it is on the stack, with the grid as its home. The
    // focus guard keeps the keys in the top layer, so a layer that closes or hides under them gives them to its own home.
    Layer {
        id: pageLayer
        root: page
        home: grid.keyHome
    }
    Component.onDestruction: LayerStack.remove(pageLayer)
    FocusGuard {
        id: focusGuard
    }
    // The guard asks for the keys while the page is the top layer: the grid takes them (the page's call, on its own id).
    Connections {
        target: LayerStack
        function onKeysNeeded(): void {
            if (LayerStack.top === pageLayer)
                grid.takeFocus();
        }
    }
    // A layer opened or closed: the window's key filter is told once, here (the keys held now are spent).
    Connections {
        target: LayerStack
        function onStackChanged(): void {
            shell.layersChanged();
        }
    }

    // Escape and Enter that no control took (a field, a button, the tree, the divider) go to the grid, from anywhere on the page
    // (D3, 2.3). With a layer open, that layer's keys come first and this one is not reached.
    function keysToGrid(event: KeyEvent): void {
        if (!event.isAutoRepeat && !page.layerOpen)
            grid.takeFocus();
        event.accepted = true;
    }

    // The tree column's width moves by `by` pixels, within the tree's minimum and the grid's (2.4).
    function resizeTree(by: real, event: KeyEvent): void {
        const wanted = treeColumn.SplitView.preferredWidth + by;
        treeColumn.SplitView.preferredWidth = Math.max(treeColumn.SplitView.minimumWidth, Math.min(wanted, split.width - 160));
        event.accepted = true;
    }
    Keys.onEscapePressed: event => page.keysToGrid(event)
    Keys.onReturnPressed: event => page.keysToGrid(event)
    Keys.onEnterPressed: event => page.keysToGrid(event)

    // The window the page is in, for its signals: its frames and its closing.
    required property ApplicationWindow window
    // Whether that window is active, and its screen's pixel ratio.
    required property bool windowActive
    required property real pixelRatio
    // The window's title while it shows this page.
    final readonly property string title: shell.folder.length ? words.phrase("ui-window-title", 0, shell.folder, "") : words.text("ui-app-name")

    Settings {
        id: appSettings
    }

    // The grid's row height in logical px: the thumbnail size, adjustable at any time (slider, Ctrl+wheel,
    // Ctrl +/-). The layout follows it at once; the thumbnails re-requested at the new size follow after a short
    // pause, and meanwhile the old ones are scaled. Remembered across runs, by the shell.
    // The size, the filter bar's and the borders' flags are Shell's: read here, changed by its invokables.
    readonly property real rowHeight: shell.rowHeight
    // The selected item (-1: none): the gallery's, so it stays with its file when the list is refreshed.
    property alias current: galleryModel.current
    readonly property bool filtersOpen: shell.filtersOpen
    // The filter panel's width, at the right of the grid while it is open.
    readonly property int filterWidth: 300
    // The photo a resize holds in view (-1: none yet), see relayout().
    property int resizeHold: -1
    // B: the grid and the viewer show what cropping the borders would cut. The window starts with the prefs' (or
    // --borders), and the controller saves the user's toggles.
    readonly property bool showBorders: shell.showBorders
    // The grid holds the keys (plan 5.8): no layer is open over the page, the window is active, and the grid has the focus.
    // (`grid.keyHome` is the list that takes the keys; the GalleryGrid around it never has the focus itself.)
    readonly property bool keysOnGrid: LayerStack.top === pageLayer && grid.keyHome.activeFocus && page.windowActive
    // Border detection is on (the Library panel's choice): the borders controls act only then.
    readonly property bool bordersOn: appSettings.detectBorders
    // The library panel is shown; made the first time (libraryLoader).
    property bool libraryOpen: false
    onLibraryOpenChanged: if (libraryOpen) {
        libraryLoader.active = true;
        // The Yandex panel may have marked pictures since the count was read.
        appSettings.refreshYandexMarkCount();
    }
    // The log view is shown (dev mode); made the first time (logLoader).
    property bool logOpen: false
    onLogOpenChanged: if (logOpen)
        logLoader.active = true
    // The inbox is shown; made the first time (inboxLoader). While it is open the inbox reads its ledgers' counts, and
    // while it is open in the active window what it shows is marked read (Notices.setViewing).
    property bool inboxOpen: false
    onInboxOpenChanged: {
        if (inboxOpen)
            inboxLoader.active = true;
        else
            inboxExpandPass = -1;
        // A toast about a notice the inbox showed is gone with the inbox: what it showed is read.
        inboxModel.dismissToast();
        inboxModel.setViewing(inboxOpen, page.windowActive);
    }
    // The ledger whose entry opens with the inbox, and again when it appears (a lane row's "N failed": its pass's
    // ledger; --inbox-expand; -1: none): a `pass` code, a bit of Notices.passes. The pass belongs to the open it was given
    // with (openPanel, or the test hook before the inbox opens): the inbox spends it when it expands the entry
    // (InboxPanel.expandApplied), and whatever the open did not spend is dropped when the inbox closes, so it never
    // expands a later open's entry.
    property int inboxExpandPass: -1
    // The start is over (Shell.started, the test hooks have run): the --screenshot hook waits for it.
    final property bool ready: false
    // The folder the tree's keys are on: the keys stay on it when the rows change (treeRowsChanged).
    property string treeKeyFolder: ""

    // Both read the catalog off the GUI thread: what they were asked for arrives later (onLoaded).
    FolderModel {
        id: folderModel
        objectName: "folderModel"
        onLoaded: failed => page.treeLoaded(failed)
    }
    GalleryModel {
        id: galleryModel
        // A refreshed list keeps the view where it is, as a resize does (heldPhoto). The rows change (all of them for another
        // list), then gridLoaded, or the first part, moves the view to where it belongs.
        onAboutToLoad: {
            const held = page.heldPhoto();
            page.resizeHold = -1;
            galleryModel.anchor = held === page.current ? -1 : held;
            grid.settling = true;
        }
        onLoaded: index => page.gridLoaded(index)
        // Another list comes in parts: the first takes the old one's place, at the top, and the rest goes after it without
        // moving the view.
        onPartShown: first => {
            if (first) {
                grid.positionAtBeginning();
                grid.settling = false;
            }
            shell.listGrew(galleryModel.count);
        }
        onListEnded: page.listWhole()
        // The rows are laid out again: the view holds a photo across it.
        onAboutToLayOut: {
            grid.settling = true;
            if (page.resizeHold < 0)
                page.resizeHold = page.heldPhoto();
        }
        onLaidOut: {
            if (page.resizeHold >= 0)
                galleryModel.placeAt(page.resizeHold, page.resizeHold === page.current);
            grid.settling = false;
        }
        // A Reject written in the viewer leaves the list when it is read again (asked for when the viewer closes).
        onListReloadRequested: shell.reloadList()
    }
    // The start's stages, for measuring it (src/trace.rs).
    Stages {
        id: stages
    }
    // The window's policy is the controller's (pg-client, held by Shell in src/shell.rs): the start, what the first list
    // selects, the listing (where the grid looks, with or without subfolders, in what order, with the filter bar's
    // query), the keys, the size and the pauses. Its commands come back as these signals; what is here is how each is
    // shown. The shell emits them after its call (Shell.later), so a handler may call the shell back.
    Shell {
        id: shell
        onListingChanged: page.showListing()
        onStarted: {
            page.ready = true;
            page.startHooks();
        }
        // A reloaded window: the start is already over, so its own library starts here.
        onLibraryStartDue: {
            page.ready = true;
            library.start();
        }
        onRelayoutDue: page.relayout()
        onSelectRequested: i => page.scrollTo(i)
        // A test hook the window performs (the shell ran the rest, in order: TestHooks.perform).
        onTestStep: (kind, index, value, text) => testHooks.perform(kind, index, value, text)
        // The library was scanned: the tree is read again, then the open folder's files (Shell.reloadAll).
        onFoldersReloadRequested: folderModel.reload()
        // The controller asked for a similar-search panel: it is made (its loader) and the panel searches.
        onSimilarRequested: fileId => {
            yandexLoader.active = true;
            page.similarSearchRequested(fileId);
        }
        onSimilarCommandLineRequested: {
            yandexLoader.active = true;
            page.similarCommandLineRequested();
        }
        onViewerRequested: i => viewerItem.show(i)
        // The controller accepted the open; `expandPass` is the ledger to expand with an inbox opened from a lane row (-1: none).
        onPanelOpenRequested: (kind, expandPass) => page.openPanel(kind, expandPass)
        onPanelCloseRequested: kind => page.closePanel(kind)
        // A listing that shows a reveal or the failed files takes the viewer away (the controller's CloseViewer).
        onViewerCloseRequested: {
            if (viewerItem.visible)
                viewerItem.close();
        }
        // A Reveal's folder is read and listed (Shell.reveal, Shell.revealFolder).
        onRevealShown: page.showAsked()
    }
    // The core, which the window hands to the hooks that ask for it (Main.shellCore).
    final readonly property var shellCore: shell
    // The page's first frame on the screen, for the start's stages. The window may have shown frames before the page (the
    // opening's), whose signals can still be on their way from the render thread when the page is made. So it listens once the
    // events posted until now are past, and the frame counted is one whose scene was taken after that.
    Connections {
        id: firstFrame
        property bool taken: false
        enabled: false
        target: page.window
        function onAfterSynchronizing(): void {
            firstFrame.taken = true;
        }
        function onFrameSwapped(): void {
            if (!firstFrame.taken)
                return;
            firstFrame.enabled = false;
            stages.firstFrame();
        }
    }
    Timer {
        interval: 0
        running: true
        onTriggered: firstFrame.enabled = true
    }
    Library {
        id: library
        onScanned: shell.reloadAll()
        onImported: shell.reloadList()
        // The job's progress was read again: the status bar's rows follow it (LaneModel).
        onProgressed: laneRows.refresh()
        // Turned files changed in place: no renumbering, so the viewer can stay open (the controller reads them again).
        onFilesChanged: shell.filesChanged()
    }
    // Where the view and the tree go is the model's choice; these only scroll them to it (GalleryModel.placeRequested,
    // FolderModel.treePlaced).
    Connections {
        target: galleryModel
        function onPlaceRequested(item: int, contain: bool): void {
            if (item >= 0)
                grid.positionAt(galleryModel.rowOf(item), contain ? ListView.Contain : ListView.Beginning);
            else
                grid.positionAtBeginning();
        }
    }
    Connections {
        target: folderModel
        function onTreePlaced(row: int, reveal: bool): void {
            page.highlightTree(row);
            if (reveal)
                tree.positionViewAtIndex(row, ListView.Contain);
        }
        function onRowsInserted(): void {
            page.treeRowsChanged();
        }
        function onRowsRemoved(): void {
            page.treeRowsChanged();
        }
        function onModelReset(): void {
            page.treeRowsChanged();
        }
    }

    // The pauses (the thumbnails, the saved selection, the layout, the list after a query) are the controller's
    // (Shell.currentChanged, gridResized, queryEdited); their commands come back as Shell's signals above.
    onCurrentChanged: {
        // A new selection is the user's choice: a resize holds a photo again from it (relayout).
        resizeHold = -1;
        shell.currentChanged(current);
    }
    // The window is closing: what waits to be saved is saved now.
    Connections {
        target: page.window
        function onClosing(): void {
            shell.flush();
        }
    }

    // The filters changed: the list is shown after a short pause (Shell.queryEdited; the controller's pause opens the list), so typing a number
    // doesn't re-list at every key. The counts next to the filter choices are the filter bar's model's to keep: it counts
    // them while the bar is open or a filter is set.
    onFiltersOpenChanged: filterPanel.setBarOpen(filtersOpen)

    // The folder picks: the system's dialog where it is used, else the app's own. Each pick is told when its folder is chosen
    // (`chosen`), and then its action takes the folder. A dialog that could not open is said on the window (a folder the
    // app's dialog cannot list is said in the dialog itself).
    FolderPicking {
        id: addPicking
        purpose: FolderPicker.AddFolder
        onChosen: library.addPicked()
        onFailed: message => featurePopup.show(message)
        onShownChanged: shown => shell.setPanelShown(PanelKind.FolderPicker, shown)
    }
    FolderPicking {
        id: cropPicking
        purpose: FolderPicker.SaveCrops
        // Nothing was queued (no listed file has borders found any more): said here, as the filter bar's button says it.
        onChosen: {
            if (galleryModel.saveCroppedCopiesPicked() === 0)
                featurePopup.show(words.text("ui-nothing-to-crop"));
        }
        onFailed: message => featurePopup.show(message)
        onShownChanged: shown => shell.setPanelShown(PanelKind.FolderPicker, shown)
    }

    // Where the filter bar's "Save cropped copies" puts them: the folder is asked for, then they are made.
    function askSaveCrops(): void {
        cropPicking.pick();
    }

    // Where the filter bar's "Cut borders from originals" starts: the model keeps the files and counts them, then the dialog
    // confirms. The cut takes those files, so a list that comes while the dialog is open changes nothing in it.
    function askCutBorders(): void {
        cutDialog.count = galleryModel.askCutBorders();
        cutDialog.shown = true;
    }

    // The cut dialog's confirmation is the only way the originals are rewritten. The confirmation dialogs report as
    // PanelKind.Confirm to the shell, so the shortcuts know a modal one has the keys.
    CutBordersDialog {
        id: cutDialog
        onConfirmed: {
            // Nothing to cut (no listed file had borders found when it was asked): said, not silently dropped.
            if (galleryModel.cutBordersConfirmed() === 0)
                featurePopup.show(words.text("ui-nothing-to-crop"));
        }
        // The dialog hides itself before it says it was confirmed, so the files are let go after that.
        onShownChanged: if (!shown)
            Qt.callLater(galleryModel.dropCutBorders)
        onVisibleChanged: shell.setPanelShown(PanelKind.Confirm, visible)
    }

    // Where the library panel's Remove starts: the folder is named, then the dialog confirms. The folder leaves the library
    // for good (its images and their ratings), so nothing is removed before the user's confirmation.
    function askRemoveFolder(row: int): void {
        removeDialog.folder = library.askRemove(row);
        removeDialog.shown = true;
    }

    RemoveFolderDialog {
        id: removeDialog
        // The library keeps the folder it was asked about, by its id and path: the dialog holds only its name.
        onConfirmed: library.confirmRemove()
        onVisibleChanged: shell.setPanelShown(PanelKind.Confirm, visible)
    }

    // Where the views menu's Delete view starts: the view is named, then the dialog confirms. A saved view leaves for good,
    // so nothing is deleted before the user's confirmation.
    function askDeleteView(name: string): void {
        deleteViewDialog.view = name;
        deleteViewDialog.shown = true;
    }

    DeleteViewDialog {
        id: deleteViewDialog
        onConfirmed: shell.deleteView(deleteViewDialog.view)
        onVisibleChanged: shell.setPanelShown(PanelKind.Confirm, visible)
    }

    // Where the log's Delete older runs starts: the count is asked for, then the dialog confirms. The run files are dead ones,
    // and the question says how many go; nothing is deleted before the user's confirmation.
    function askDeleteRuns(): void {
        deleteRunsDialog.count = logModel.deletableCount;
        deleteRunsDialog.shown = true;
    }

    DeleteRunsDialog {
        id: deleteRunsDialog
        onConfirmed: logModel.deleteOlderRuns()
        onVisibleChanged: shell.setPanelShown(PanelKind.Confirm, visible)
    }

    // Where the library panel's Discard starts: the removal is named (its row of the kept removals, and that row's folder),
    // then the dialog confirms. Its changes are given up for good, so nothing is dropped before the user's confirmation.
    function askDiscardRemoval(row: int): void {
        discardDialog.folder = library.askDiscard(row);
        discardDialog.shown = true;
    }

    DiscardRemovalDialog {
        id: discardDialog
        // The library keeps the removal it was asked about, by its exact path: the dialog holds only its name.
        onConfirmed: library.confirmDiscard()
        onVisibleChanged: shell.setPanelShown(PanelKind.Confirm, visible)
    }

    // A resize holds one photo in view: the selected one when its row is on screen, else the one at the top of the view (-1:
    // neither). It is chosen once and kept (resizeHold) until the view is scrolled, the selection moves, or a list is shown.
    // Choosing it again at each step let a drag of the size slider creep up the list, and a selected photo far off was scrolled
    // to. A refreshed list holds the view the same way.
    function heldPhoto(): int {
        return page.current >= 0 && grid.showsRow(galleryModel.rowOf(page.current)) ? page.current : grid.topItem();
    }

    // The grid's width or the rows' height changed: the model lays the rows out, at once or a moment later for a long list
    // (aboutToLayOut, laidOut).
    function relayout(): void {
        galleryModel.relayout(grid.gridWidth, rowHeight);
    }

    // The list read again is shown: the view holds the selected photo, else the one that was at its top (`index`).
    function gridLoaded(index: int): void {
        resizeHold = -1;
        // Where the view goes is the model's (placeRequested). Not while the scroll bar is dragged: the drag holds the view. And
        // not when the photo at the top is there still: the view would go up to the start of its row.
        if (!grid.dragging && (index < 0 || !grid.isAtTop(galleryModel.rowOf(index))))
            galleryModel.placeList(index);
        grid.settling = false;
        listWhole();
    }

    // The list shown is whole, or as whole as it gets. The gate hears of the list first (Shell.listShown: the file the last
    // session left is selected before the start), then of its placement (Shell.listPositioned, which can finish the start).
    function listWhole(): void {
        shell.listShown(galleryModel.count);
        shell.listPositioned();
    }

    // The folder tree is in. At the start, the open folder is shown in it (its parents expanded); after a scan it
    // is only found again, the tree left as the user left it. The folder listed is the view's (the saved one, or the
    // applied view's): when the tree doesn't have it, the controller lists all folders.
    // The folder model works out the listed folder's row (-1: under a folder the user collapsed, or not in the tree).
    // The shell keeps the folder as the tree spells it and works out whether the listed folder is known.
    function treeLoaded(failed: bool): void {
        // The model places the tree (treePlaced), then the shell is told the tree is in, or that its first read failed.
        folderModel.treeLoaded();
        shell.treeLoaded(failed);
    }

    // The listing moved to a row: the keys go there (when it has one), and the listed folder is highlighted again (the
    // model's listedRow: its row, or the nearest folder above it when a collapsed one holds it).
    function highlightTree(row: int): void {
        if (row >= 0)
            tree.setKeyRow(row);
        treeRefreshListed();
    }

    // The listed folder is highlighted again: the model's listedRow.
    function treeRefreshListed(): void {
        tree.listedRow = folderModel.listedRow();
    }

    // The rows changed (a toggle, a scan): the view's top row and the listed row are read again, and the keys stay on their
    // folder's row, or, when the folder is gone, hold the row they are on.
    function treeRowsChanged(): void {
        tree.refreshTop();
        treeRefreshListed();
        const row = folderModel.rowOfKey(treeKeyFolder);
        if (row >= 0) {
            if (row !== tree.currentIndex)
                tree.currentIndex = row;
        } else {
            treeKeyFolder = folderModel.keyOfRow(tree.currentIndex);
        }
    }

    // Right opens a closed folder, or goes to the first folder inside an open one: the model says which the row is.
    function treeExpand(row: int): void {
        if (folderModel.toggleOpens(row))
            treeToggle(row);
        else if (folderModel.toggleCloses(row) && row + 1 < tree.count)
            tree.moveTo(row + 1);
    }

    // Left closes an open folder, or goes to the folder the row is in.
    function treeCollapse(row: int): void {
        if (folderModel.toggleCloses(row)) {
            treeToggle(row);
        } else {
            const holder = folderModel.parentRow(row);
            if (holder >= 0)
                tree.moveTo(holder);
        }
    }

    // Opens or closes a row's folder. Closing a folder that holds the keys moves them to the folder first, so they are not
    // left on a row that is going away.
    function treeToggle(row: int): void {
        if (folderModel.toggleCloses(row) && folderModel.isAncestorRow(row, tree.currentIndex))
            tree.setKeyRow(row);
        folderModel.toggle(row);
    }

    // The subfolders were switched: for the empty folder that moves the listing between "All" (with them) and "Drive
    // roots" (without), so the tree's current row follows the listing (currentRowOf).
    function followListedRow(): void {
        page.highlightTree(folderModel.currentRowOf(folderModel.revealListing(false)));
    }

    // The list the controller asked for is loading (the shell announces it: listingChanged). The facets and the sort box
    // follow it; the session is saved by the controller.
    function showListing(): void {
        filterPanel.countIfNeeded();
        topBar.sortIndex = shell.sortIndex();
    }

    // A saved view's listing is the shell's (it has announced it); the filter bar shows its query, the tree its folder.
    function applyView(name: string): void {
        if (!shell.applyView(name)) {
            grid.takeFocus();
            return;
        }
        filterPanel.reloadQuery();
        // The applied view's folder is shown in the tree (its parents expanded), when the tree has it.
        const row = folderModel.revealListing(true);
        page.highlightTree(row);
        if (row >= 0)
            tree.positionViewAtIndex(row, ListView.Contain);
        grid.takeFocus();
    }

    // "Show rejected too" (or hide them again): the shell flips the hide and lists the same files with the selection
    // and the scroll kept; the filter bar shows the query it leaves.
    function showRejected(): void {
        shell.showRejected();
        filterPanel.reloadQuery();
    }

    // The inbox asked for a list of its own (a failed file's folder, the failed imports), which the shell has announced:
    // the inbox and the viewer close, the filter bar shows the query, the tree the folder.
    // The listing that shows a reveal or the failed files: the inbox and the viewer are closed by the controller
    // (ClosePanel, CloseViewer); here the filters, the tree and the focus follow the listing.
    function showAsked(): void {
        filterPanel.reloadQuery();
        folderModel.revealTree();
        grid.takeFocus();
    }

    // Show item i in the grid: its row, brought into view. The selection is the model's (the shell sets it).
    function scrollTo(i: int): void {
        const row = galleryModel.rowOf(i);
        if (row >= 0)
            grid.positionAt(row, ListView.Contain);
    }

    // To the panel made when first needed (Yandex's Loader, below): what it is asked to do comes as a signal once it
    // is made (a Loader not loading asynchronously makes its item at once).
    signal similarSearchRequested(fileId: real)
    // The command line's `--find-similar`: the photo is the path it names, not a catalog file.
    signal similarCommandLineRequested

    // The save-view dialog (saveViewLoader) opens each time this rises: made at the first ask, then kept.
    property int saveViewRequests: 0
    function askSaveView(): void {
        saveViewLoader.active = true;
        saveViewRequests++;
    }

    // The key map (pg-client's keys, through the KeyMap facade) names the grid's action for a key; this carries it out.
    KeyMap {
        id: keymap
    }
    // The window's shortcuts (the inbox, the log view, dev mode): matched before any item's keys, decided by the controller.
    GlobalShortcuts {
        onActivated: code => shell.globalAction(code)
    }
    // The log's records, for the log view; read when it first opens (LogModel.start).
    LogModel {
        id: logModel
    }
    // The lanes the status bar shows, one row each (LaneModel), and the folders no lane reads. Refreshed as the job's progress
    // is read; while a row only waits out its hold, the timer asks again, so the row goes when it should, and while a
    // folder's drive is being asked it asks once a second, so the row says how long.
    LaneModel {
        id: laneRows
        Component.onCompleted: refresh()
    }
    Timer {
        interval: laneRows.settling ? 250 : 1000
        repeat: true
        running: laneRows.settling || laneRows.asking
        onTriggered: laneRows.refresh()
    }
    // The inbox: its entries, the bell's count and the toast. Followed from the start, so the opening's notices toast.
    Notices {
        id: inboxModel
        Component.onCompleted: start()
    }
    // A ledger's entry is open: its failed files are to be read (-1: none), once per entry and newest failure (Notices).
    Connections {
        target: inboxModel
        function onFilesRequested(pass: int): void {
            failedFilesModel.show(pass);
        }
    }
    // The failed files of the inbox's ledger entry shown.
    FailedFiles {
        id: failedFilesModel
    }
    // What another process changed in the inbox shows when the window comes back; what the open inbox shows is read
    // once the window is active again. The drives are read again too, when the system doesn't notify the app of them
    // (the library asks, and doesn't wait). Connections, not handlers of the page's own: those would run as the page is made,
    // when the window's values first reach it.
    Connections {
        target: page
        function onWindowActiveChanged(): void {
            if (page.windowActive) {
                inboxModel.poke();
                library.refreshDrives();
            }
            inboxModel.setViewing(page.inboxOpen, page.windowActive);
        }
        // A window moved to a screen with another pixel ratio: the thumbnails are made at the new size (the controller's
        // scale).
        function onPixelRatioChanged(): void {
            shell.setScale(page.pixelRatio);
        }
    }

    // A shortcut asked for a panel (Shell.panelOpenRequested, panelCloseRequested). The inbox opens with the ledger to
    // expand given with the open (-1: none), which is applied only because the open was accepted.
    // The run selector's entries: each run's file name, with the current run marked by the window's word for it.
    function openPanel(kind: int, expandPass: int): void {
        if (kind === PanelKind.Log) {
            logModel.start();
            page.logOpen = true;
        } else if (kind === PanelKind.Inbox) {
            if (expandPass >= 0)
                page.inboxExpandPass = expandPass;
            page.inboxOpen = true;
        }
    }
    function closePanel(kind: int): void {
        if (kind === PanelKind.Log)
            page.logOpen = false;
        else if (kind === PanelKind.Inbox)
            page.inboxOpen = false;
    }

    // The status bar's selection: the item's info and rating, or the key hints with none selected.
    // With border detection off, the grid's hint leaves out B and N (they do nothing then).
    readonly property string selectionInfo: page.current >= 0 ? galleryModel.selectionInfo : keymap.gridHint(page.bordersOn)

    // The test hooks (command-line options): the shell runs them in order (Shell.runTestHooks), and hands the window
    // each one it performs (Shell.testStep, TestHooks.perform).
    TestHooks {
        id: testHooks
        viewer: viewerItem
        onBorderMarkToggled: i => {
            if (page.bordersOn)
                shell.toggleBorderMark(i);
            else
                featurePopup.show(words.text("ui-borders-disabled"));
        }
        // The user's B, as the test hook asks for it: the toggle, so the controller saves it as the user's key does.
        // Refused as the user's B is while border detection is off (the popup says why).
        onBordersRequested: {
            if (page.bordersOn)
                shell.toggleBorders();
            else
                featurePopup.show(words.text("ui-borders-disabled"));
        }
        onViewsMenuRequested: topBar.openViewsMenu()
        onLibraryPanelRequested: {
            page.libraryOpen = true;
        }
        onSaveViewDialogRequested: page.askSaveView()
        onAddFolderRequested: addPicking.chooseCommandLine()
        onSaveCropsRequested: {
            if (page.bordersOn)
                cropPicking.chooseCommandLine();
            else
                featurePopup.show(words.text("ui-borders-disabled"));
        }
        // An index past the list has no item: the viewer would open on nothing.
        onViewerShowRequested: index => {
            if (index >= 0 && index < galleryModel.count)
                viewerItem.show(index);
        }
        onViewerPlayRequested: viewerItem.togglePlay()
        onViewerSetZoomRequested: (z, px, py) => viewerItem.setZoom(z, px, py)
        onViewerTurnRequested: turns => viewerItem.turn(turns)
        onViewerRateRequested: rating => viewerItem.rate(rating)
        onViewerVerdictRequested: verdict => viewerItem.setVerdict(verdict)
        onViewerFixRequested: viewerItem.toggleFix()
        onLogPanelRequested: shell.globalAction(GlobalShortcuts.Log)
        onInboxPanelRequested: shell.globalAction(GlobalShortcuts.Inbox)
        onInboxExpandRequested: code => page.inboxExpandPass = inboxModel.passOfCode(code)
    }

    // What the page shows, over one another in this order. The dialogs and the models above are not among it.
    Item {
        id: content
        anchors.fill: parent

        TopBar {
            id: topBar
            objectName: "topBar"
            folder: shell.folder
            recursive: shell.recursive
            folderKind: shell.folderKind
            descending: shell.descending
            savedViews: shell.savedViews
            hasSavedViews: shell.savedViews.length > 0
            // A list held under the viewer is loaded: it is not loading to the user until it shows.
            loading: galleryModel.loading && !galleryModel.holding
            listReplacing: galleryModel.listReplacing && !galleryModel.holding
            // The rest of a list that failed is being read again, with the whole list.
            listGrowing: galleryModel.listGrowing || (galleryModel.listIncomplete && galleryModel.loading)
            listIncomplete: galleryModel.listIncomplete
            listSorting: galleryModel.listSorting
            listProgress: galleryModel.listProgress
            listTotal: galleryModel.listTotal
            onReadAgainRequested: shell.reloadList()
            fileCount: galleryModel.count
            filterActive: filterPanel.active
            filterTotal: filterPanel.total
            hidden: galleryModel.hidden
            filterCountsPending: filterPanel.countsPending
            filterCountsFailed: filterPanel.countsFailed
            filtersOpen: page.filtersOpen
            onShowRejectedRequested: page.showRejected()
            rowHeight: page.rowHeight
            minRowHeight: shell.minRowHeight
            maxRowHeight: shell.maxRowHeight
            onFiltersToggled: shell.toggleFilters()
            onClearRequested: filterPanel.clearAll()
            onRecursiveToggled: on => {
                shell.setRecursive(on);
                page.followListedRow();
            }
            // The sort box keeps its own focus (TopBar: TabFocus), so stepping it by keys does not leave it.
            onSortActivated: i => {
                // The last sort is by border depth: with border detection off it is not applied, and the box shows the
                // sort that is in force again.
                if (i === topBar.sortNames.length - 1 && !page.bordersOn) {
                    featurePopup.show(words.text("ui-borders-disabled"));
                    topBar.sortIndex = shell.sortIndex();
                    return;
                }
                // The sort in force picked again: nothing changes (a new pick would reset the direction to its default).
                if (i === shell.sortIndex())
                    return;
                shell.sortBy(i);
            }
            onDescendingToggled: shell.toggleDescending()
            onViewChosen: name => page.applyView(name)
            onViewDeleteRequested: name => page.askDeleteView(name)
            onSaveViewRequested: page.askSaveView()
            onLibraryRequested: {
                page.libraryOpen = true;
            }
            onSizeChosen: h => shell.sizeChosen(h)
            onViewsMenuOpenChanged: shell.setPanelShown(PanelKind.ViewsMenu, viewsMenuOpen)
        }

        FilterPanel {
            id: filterPanel
            // The style the settings keep (Settings.filterStyle): a switch in the panel saves the new one.
            filterStyle: appSettings.filterStyle
            onStyleChosen: index => appSettings.filterStyle = index
            onEdited: shell.queryEdited()
            croppable: galleryModel.croppable
            // They take the photos of the list shown, so it has to be the one asked for, to its end.
            listWhole: !galleryModel.listReplacing && !galleryModel.listGrowing && !galleryModel.listIncomplete
            bordersOn: page.bordersOn
            duplicatesOn: appSettings.detectDuplicates
            busy: library.busy
            onDuplicatesBlocked: featurePopup.show(words.text("ui-duplicates-disabled"))
            onBordersBlocked: featurePopup.show(words.text("ui-borders-disabled"))
            onNothingToCrop: featurePopup.show(words.text("ui-nothing-to-crop"))
            onSaveCropsRequested: page.askSaveCrops()
            onCutBordersRequested: page.askCutBorders()
            // At the right of the grid: the split stops at its left while it is open.
            width: page.filterWidth
            anchors.top: topBar.bottom
            anchors.bottom: bottomBar.top
            anchors.right: parent.right
            visible: page.filtersOpen
        }

        SplitView {
            id: split
            anchors.left: parent.left
            anchors.right: filterPanel.visible ? filterPanel.left : parent.right
            anchors.top: topBar.bottom
            anchors.bottom: bottomBar.top

            // The divider between the tree and the grid (2.4, F45): a Tab stop with a ring. Left and Right move it by a step; a held
            // key keeps moving it. Qt's SplitView has no keys of its own. The grid keeps at least as much as the tree's minimum.
            handle: Rectangle {
                id: divider
                objectName: "divider"
                implicitWidth: 6
                color: divider.activeFocus ? Theme.selectionOutline : "transparent"
                activeFocusOnTab: true
                Keys.onLeftPressed: event => page.resizeTree(-16, event)
                Keys.onRightPressed: event => page.resizeTree(16, event)
            }

            Item {
                id: treeColumn
                objectName: "treeColumn"
                SplitView.preferredWidth: 320
                SplitView.minimumWidth: 160

                FolderTree {
                    id: tree
                    objectName: "folderTree"
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.top: parent.top
                    anchors.bottom: mascot.top
                    folders: folderModel
                    failed: folderModel.failed
                    listedRow: -1
                    pinnedRows: folderModel.pinnedRows(tree.topRow)
                    pinnedNames: folderModel.pinnedNames(tree.topRow)
                    onKeysMoved: row => {
                        page.treeKeyFolder = folderModel.keyOfRow(row);
                    }
                    onToggleRequested: row => page.treeToggle(row)
                    onExpandKey: row => page.treeExpand(row)
                    onCollapseKey: row => page.treeCollapse(row)
                    // A click gives the keys to the grid; Enter and Space keep them in the tree.
                    onFolderOpened: (row, keepKeys) => {
                        shell.openFolderRow(row);
                        page.treeRefreshListed();
                        if (!keepKeys)
                            grid.takeFocus();
                    }
                }

                // Under the tree, at the bottom of the column.
                Mascot {
                    id: mascot
                    pinned: testHooks.mascot
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.bottom: parent.bottom
                }
            }

            GalleryGrid {
                id: grid
                // The screenshots photograph the stills: a playing animation would never let the window settle.
                animate: !testHooks.screenshot
                objectName: "grid"
                SplitView.fillWidth: true
                // The grid keeps at least 280 px (the window's minimum is 760: tree 160, grid 280, the filter panel 300).
                SplitView.minimumWidth: 280
                gallery: galleryModel
                current: page.current
                keysOn: page.keysOnGrid
                showBorders: page.showBorders && page.bordersOn
                // Only once the library has started: before that the roots are not read, and the text would say there are none.
                noFolders: page.ready && library.roots.length === 0
                filtering: filterPanel.active > 0
                hidden: galleryModel.hidden
                importing: library.busy
                onShowRejectedRequested: page.showRejected()
                onAddFolderRequested: addPicking.chooseCommandLine()
                onKeyPressed: e => e.accepted = shell.keyPressed(e.key, e.modifiers, e.isAutoRepeat)
                onCellClicked: i => {
                    page.current = i;
                }
                onCellDoubleClicked: i => viewerItem.show(i)
                onSizeStepped: factor => shell.sizeStepped(factor)
                onGridResized: width => shell.gridResized(width)
                // Scrolled by the user (or moved): a resize no longer holds the photo it held (relayout), and nothing that
                // waits for more of the list takes the view away.
                onViewMoved: {
                    page.resizeHold = -1;
                    shell.viewMoved();
                }
                onDraggingChanged: galleryModel.holdParts(dragging)
            }
        }

        // Last among the page's parts: Tab goes top bar, filter bar, tree, grid, then the status bar (plan 2.3, F29). Its place
        // in the stacking does not matter: it sits at the bottom and nothing covers it.
        StatusBar {
            id: bottomBar
            selection: page.selectionInfo
            writeStatus: library.writeStatus
            writeFailed: library.writeFailed
            toast: inboxModel.toast
            toastLevel: inboxModel.toastLevel
            unread: inboxModel.unread
            laneModel: laneRows
            laneSummary: laneRows.summaryText
            laneSummaryKind: laneRows.summaryKind
            inboxPasses: inboxModel.passes
            devMode: shell.devMode
            // The screenshots: an info toast stays up while the window settles (no timer runs).
            toastHeld: testHooks.screenshot
            onLogRequested: shell.globalAction(GlobalShortcuts.Log)
            onToastExpired: inboxModel.dismissToast()
            onInboxRequested: shell.globalAction(GlobalShortcuts.Inbox)
            // An open inbox expands the lane's ledger now. Otherwise the pass goes with the open, which the controller may
            // refuse (a non-switchable modal is open): the pass is applied only once the open is accepted (openPanel).
            onLaneFailedRequested: pass => {
                if (page.inboxOpen)
                    page.inboxExpandPass = pass;
                else
                    shell.globalActionExpanding(GlobalShortcuts.Inbox, pass);
            }
            onLanePauseRequested: (number, paused) => library.setLanePaused(number, paused)
        }

        Viewer {
            id: viewerItem
            objectName: "viewer"
            dpr: page.pixelRatio
            gallery: galleryModel
            fullUrl: galleryModel.viewedFullUrl
            index: galleryModel.viewing
            count: galleryModel.count
            // Drawn only while border detection is on, as the grid draws them (the Library panel's choice).
            showBorders: page.showBorders && page.bordersOn
            settings: appSettings
            onMoved: i => galleryModel.viewing = i
            onStepRequested: d => stepTo(shell.viewerStep(index, d))
            // Opened or closed: the core knows (its keys are the viewer's while it is open); closed, the keys go back to
            // the grid.
            onVisibleChanged: {
                shell.setViewerOpen(visible);
                if (!visible)
                    grid.takeFocus();
            }
            onRated: (i, r) => shell.rate(i, r)
            // A clear (0) keeps the viewer on the picture; a pick, a reject or a maybe moves on (the controller's rule).
            onVerdictSet: (i, v) => v === 0 ? shell.setVerdict(i, 0) : shell.setVerdictInViewer(i, v)
            onFixToggled: i => shell.toggleFixInViewer(i)
            onTurned: (i, d) => shell.turn(i, d)
            onBordersToggled: {
                if (page.bordersOn)
                    shell.toggleBorders();
                else
                    featurePopup.show(words.text("ui-borders-disabled"));
            }
            onBorderMarkToggled: i => {
                if (page.bordersOn)
                    shell.toggleBorderMark(i);
                else
                    featurePopup.show(words.text("ui-borders-disabled"));
            }
            // The file the viewer is on is the one a session remembers (the shell reads it, `gallery::shown_file`).
            onIndexChanged: if (index >= 0)
                shell.currentChanged(index)
            onFindSimilar: fileId => shell.findSimilar(fileId)
            onClosedAt: i => shell.select(i)
        }

        // The library folders, over a dimmed window (a ModalPanel).
        // Made the first time it is opened (libraryOpen), with its folder dialog, then kept.
        Loader {
            id: libraryLoader
            anchors.fill: parent
            active: false
            sourceComponent: Component {
                LibraryPanel {
                    shown: page.libraryOpen
                    roots: library.roots
                    keptRemovals: library.keptRemovals
                    removingRemovals: library.removingRemovals
                    hasRemovals: library.keptRemovals.length + library.removingRemovals.length > 0
                    hasRoots: library.roots.length > 0
                    writeBack: appSettings.writeBack
                    detectBorders: appSettings.detectBorders
                    detectDuplicates: appSettings.detectDuplicates
                    thumbCache: appSettings.thumbCache
                    yandexMarkCount: appSettings.yandexMarkCount
                    onOpenUnavailableFolderRequested: Qt.openUrlExternally(appSettings.yandexMarksFolderUrl)
                    onDismissed: {
                        page.libraryOpen = false;
                    }
                    onVisibleChanged: shell.setPanelShown(PanelKind.Library, visible)
                    // Made already open: no visibleChanged comes, so the shell is told here.
                    Component.onCompleted: shell.setPanelShown(PanelKind.Library, visible)
                    onAddRequested: addPicking.pick()
                    onRemoveRequested: row => page.askRemoveFolder(row)
                    onDiscardRequested: row => page.askDiscardRemoval(row)
                    onRescanRequested: library.rescan()
                    onRescanRootRequested: row => library.rescanRoot(row)
                    onWriteBackToggled: on => {
                        appSettings.writeBack = on;
                    }
                    onDetectBordersToggled: on => {
                        appSettings.detectBorders = on;
                        // Off: the listing drops what borders give, as it would have had them never been used, and the
                        // filter bar shows the query the listing now has.
                        if (!on) {
                            shell.bordersTurnedOff();
                            filterPanel.reloadQuery();
                        }
                    }
                    onDetectDuplicatesToggled: on => {
                        appSettings.detectDuplicates = on;
                    }
                    onThumbCacheToggled: on => {
                        appSettings.thumbCache = on;
                    }
                }
            }
        }

        // A refused action says why (a control that needs borders, nothing to crop, a shortcut the open panel blocks): the text,
        // over the page, in a panel that Close, Escape and a click on the scrim close (plan 2.5, D6). It is a panel, so it takes
        // the keys while it shows and gives them back when it closes, as the other panels do.
        ModalPanel {
            id: featurePopup
            objectName: "featurePopup"
            property string message: ""
            home: featureClose
            onHomeNeeded: featureClose.forceActiveFocus()
            onDismissed: featurePopup.shown = false
            function show(text: string): void {
                message = text;
                shown = true;
                // A reader says what was refused, as the panel shows it (plan 5.9). The announcement is made from the panel's
                // box: a Popup takes no attached Accessible.
                featureBox.Accessible.announce(text);
            }
            // A PanelFrame like the other dialogs: the message is the body, and Close is the footer's one answer.
            PanelFrame {
                id: featureBox
                anchors.centerIn: parent
                width: Math.min(400, page.width - 32)
                Label {
                    text: featurePopup.message
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                    Layout.fillWidth: true
                }
                footer: [
                    Item {
                        Layout.fillWidth: true
                    },
                    KeyButton {
                        id: featureClose
                        text: words.text("ui-close")
                        onClicked: featurePopup.shown = false
                    }
                ]
            }
        }
        Connections {
            target: shell
            function onBordersRefused(): void {
                featurePopup.show(words.text("ui-borders-disabled"));
            }
            function onOptionsRefused(): void {
                featurePopup.show(words.text("ui-options-borders-disabled"));
            }
        }

        // Reverse image search for the viewer's photo (over the viewer, so it comes after it). Made with the first
        // search (findSimilar), then kept.
        Loader {
            id: yandexLoader
            anchors.fill: parent
            active: false
            sourceComponent: Component {
                YandexPanel {
                    id: yandexPanel
                    dpr: page.pixelRatio
                    previewWhenFound: testHooks.yandexPreview
                    onVisibleChanged: shell.setPanelShown(PanelKind.Yandex, visible)
                    onPreviewOpenChanged: shell.setPanelShown(PanelKind.YandexPreview, previewOpen)
                    Connections {
                        target: page
                        function onSimilarSearchRequested(fileId: real): void {
                            yandexPanel.show(fileId);
                        }
                        function onSimilarCommandLineRequested(): void {
                            yandexPanel.showCommandLine();
                        }
                    }
                }
            }
        }

        // Made the first time it is asked for (askSaveView), then kept.
        Loader {
            id: saveViewLoader
            active: false
            sourceComponent: Component {
                SaveViewDialog {
                    requests: page.saveViewRequests
                    folder: shell.folder
                    recursive: shell.recursive
                    folderKind: shell.folderKind
                    descending: shell.descending
                    filters: filterPanel.description
                    sortName: topBar.sortText
                    caret: !testHooks.screenshot
                    onSaved: name => shell.saveView(name)
                    onVisibleChanged: shell.setPanelShown(PanelKind.SaveViewDialog, visible)
                }
            }
        }

        // The log view (dev mode), over the rest. Made the first time it is opened (logOpen), then kept.
        Loader {
            id: logLoader
            anchors.fill: parent
            active: false
            sourceComponent: Component {
                LogPanel {
                    shown: page.logOpen
                    log: logModel
                    // The model's calls are made here, where the model is owned; each result is set back on the panel.
                    onHomeRequested: logModel.showHead()
                    onEndRequested: logModel.showTail()
                    onPageRequested: (direction, base) => {
                        if (direction < 0 ? logModel.previousWindow() : logModel.nextWindow())
                            pageBase = base;
                    }
                    onFractionRequested: fraction => logModel.showFraction(fraction)
                    onLevelsRequested: mask => logModel.setLevels(mask)
                    onRunRequested: index => logModel.openRun(index)
                    onDeleteOlderAskRequested: page.askDeleteRuns()
                    onVerbosityRequested: directive => verbosityError = logModel.setVerbosity(directive)
                    onSnapshotsRequested: shown => logModel.setShowSnapshots(shown)
                    onSelectRequested: offset => logModel.select(offset)
                    onSelectRowRequested: row => logModel.select(logModel.offsetAt(row))
                    onTopRowRequested: row => topRowOffset = row >= 0 ? logModel.offsetAt(row) : -1
                    onDismissed: page.logOpen = false
                    onVisibleChanged: shell.setPanelShown(PanelKind.Log, visible)
                    Component.onCompleted: shell.setPanelShown(PanelKind.Log, visible)
                }
            }
        }

        // The inbox, over the rest. Made the first time it is opened (inboxOpen), then kept.
        Loader {
            id: inboxLoader
            anchors.fill: parent
            active: false
            sourceComponent: Component {
                InboxPanel {
                    shown: page.inboxOpen
                    notices: inboxModel
                    selected: inboxModel.selectedRow
                    selectedKey: inboxModel.selectedKey
                    selectedText: inboxModel.selectedText
                    selectedTitle: inboxModel.selectedTitle
                    selectedSource: inboxModel.selectedSource
                    selectedLevel: inboxModel.selectedLevel
                    selectedUpdated: inboxModel.selectedUpdated
                    selectedPass: inboxModel.selectedPass
                    selectedSerial: inboxModel.selectedSerial
                    selectedCanRetry: inboxModel.selectedCanRetry
                    selectedCanShowFiles: inboxModel.selectedCanShowFiles
                    detailsOpen: inboxModel.detailsOpen
                    failedFiles: failedFilesModel
                    failedTotal: failedFilesModel.total
                    failedLoading: failedFilesModel.loading
                    failedError: failedFilesModel.error
                    copying: inboxModel.copying
                    revealing: shell.revealing
                    revealError: shell.revealError
                    // The pass's ledger entry, once the inbox lists it (its bit of `passes`): this follows it appearing.
                    expandRow: page.inboxExpandPass >= 0 && (inboxModel.passes & (1 << page.inboxExpandPass)) !== 0 ? inboxModel.rowOfKey(inboxModel.passKey(page.inboxExpandPass)) : -1
                    onCopyRequested: row => inboxModel.copy(row)
                    // A dismissal spends the request to expand a ledger: the entry must not come back expanded with its details.
                    onDismissRequested: row => {
                        page.inboxExpandPass = -1;
                        inboxModel.dismiss(row);
                    }
                    onRetryRequested: row => inboxModel.retry(row)
                    onSelectRequested: row => inboxModel.select(row)
                    onUnselectRequested: inboxModel.unselect()
                    onDetailsOpenRequested: open => inboxModel.setDetailsOpen(open)
                    onDismissSelectedRequested: {
                        page.inboxExpandPass = -1;
                        inboxModel.dismissSelected();
                    }
                    onRetrySelectedRequested: inboxModel.retrySelected()
                    // An inbox entry's Reveal: the file in its folder, selected once shown; a file the library no longer
                    // has toasts. The folder is read off the window's thread: the window follows when it is listed
                    // (Shell.revealShown).
                    onRevealRequested: fileId => shell.reveal(fileId)
                    onFolderRevealRequested: row => shell.revealFolder(row)
                    onShowFilesRequested: {
                        shell.showFailedImports();
                        page.showAsked();
                    }
                    onClearRequested: {
                        page.inboxExpandPass = -1;
                        inboxModel.dismissAll();
                    }
                    onDismissed: page.inboxOpen = false
                    // The pass is one-shot: spent by the entry it expanded.
                    onExpandApplied: page.inboxExpandPass = -1
                    onVisibleChanged: shell.setPanelShown(PanelKind.Inbox, visible)
                    // Made already open (the first open of the session): no visibleChanged comes, so the shell is told here.
                    Component.onCompleted: shell.setPanelShown(PanelKind.Inbox, visible)
                }
            }
        }
    }

    // A press outside a text entry that has the keys leaves it, and the grid has them (F19). It sits over the page and takes no
    // press. It is off while a panel or the viewer is open: each panel has its own from 3.1.
    FieldPress {
        active: !page.layerOpen
        onHomeNeeded: grid.takeFocus()
    }

    // The page is made: ask for where the user was. Nothing here waits for the catalog;
    // the tree and the files arrive later, in either order (treeLoaded, gridLoaded), and the second of them
    // finishes the start (started).
    Component.onCompleted: {
        LayerStack.push(pageLayer);
        grid.takeFocus();
        // The folder, subfolders, sort and query are the listing's and the filter bar's as they start (the controller's
        // start: the session's, then the test hooks' --sort, --query and --apply-view).
        // The start's size, borders, dev mode and filter bar are the controller's, from the prefs and the options. The
        // scale is the window's, and follows the window to another screen; the thumbnails are sized from it before the
        // library starts (startHooks).
        shell.setScale(page.pixelRatio);
        topBar.sortIndex = shell.sortIndex();
        relayout();
        folderModel.reload();
        // As it was left: whether the folder still exists is known once the tree is in (treeLoaded).
        shell.reloadList();
    }

    // The gate let the start through (Shell.started): run the test hooks, then start the background job (after the
    // first reads, which it would compete with for the disk).
    function startHooks(): void {
        stages.ready();
        shell.runTestHooks();
        library.start();
        shell.runLibraryHooks();
    }
}
