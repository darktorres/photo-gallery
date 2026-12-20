// Reverse image search on Yandex for the photo in the viewer: its other sizes, and the images that look like it.
// Pick any of them (a click, Shift-click for a range, or a group's Select all), look at one at full size
// (double-click), and save the picks into a folder. The search, the results, the picks and the saving are the
// YandexSearch object's (src/yandex.rs), which works on background threads and announces each change: its rows are
// the results, so each ResultTile reads its roles, and the preview shows the item this file sets it to.
// Over a dimmed window, like the library panel. The results are ResultTile, the full-size view YandexPreview.
// The keys: each group (the other sizes, the similar images) is one Tab stop, and holds the keys on one result: the arrows
// step to the neighbour in the layout (YandexSearch.neighbor), Space picks, Enter shows it at full size. A click makes its
// result the current one, and the preview's close gives the keys back to the result it showed.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery
import pg.gallery.search

ModalPanel {
    id: panel
    Words {
        id: words
    }

    // A result is shown at full size (a modal panel over this one: the page reports it, PanelKind.YandexPreview).
    readonly property bool previewOpen: preview.shown

    // The keyboard's place: the result (its index in the search) the keys are on, -1 for none. Each group holds the keys for
    // its own results, and the result it holds them on is drawn with a frame. The keys' home is the group holding that result:
    // the panel itself while there is none (the first results take the keys when they arrive, `firstResults`).
    property int current: -1
    home: panel.current < 0 ? null : (panel.current < yandex.otherCount ? otherBlock : similarBlock)
    // The keys are asked for (the panel opened, or the focus guard asks): on the current result, or on the panel's content.
    onHomeNeeded: panel.giveKeys()

    // The window's pixel ratio, for the preview (YandexPreview).
    required property real dpr

    // The viewer's photo: the catalog's file, by its id.
    function show(fileId: real) {
        openPanel();
        yandex.searchFile(fileId);
    }

    // The command line's photo (`--find-similar`).
    function showCommandLine() {
        openPanel();
        yandex.searchCommandLine();
    }

    function openPanel(): void {
        preview.shown = false;
        // A new search replaces the results: the keys start on the panel, not on a result of the last one.
        panel.current = -1;
        // The popup gives the keys to its content when it opens (Escape closes), not to the viewer's photo stepping behind.
        panel.shown = true;
        openGuard.restart();
    }

    // The keys go to the current result's group, or to the panel's content while there is no result.
    // (Not `takeKeys`: that is ModalPanel's, the panel's content, which this calls when there is no result.)
    function giveKeys(): void {
        if (panel.current < 0)
            panel.takeKeys();
        else
            panel.focusResult(panel.current);
    }

    // The second click of a double click on the button that opened the panel lands here: it is not a click on the
    // background, so it does not close the panel the first click opened.
    Timer {
        id: openGuard
        interval: Application.styleHints.mouseDoubleClickInterval
    }

    function close(): void {
        panel.shown = false;
    }

    // A result takes the keys: its group holds them (a click on it, a step, the preview's close), and the list shows it. The
    // group is the other sizes' first, then the similar images': each is focused on its own id.
    function focusResult(i: int): void {
        if (i < 0 || i >= yandex.otherCount + yandex.similarCount)
            return;
        panel.current = i;
        if (i < yandex.otherCount)
            otherBlock.forceActiveFocus();
        else
            similarBlock.forceActiveFocus();
        panel.reveal(i);
    }

    // A step of the keys (0 left, 1 right, 2 up, 3 down): the result it takes them to, in the layout (YandexSearch.neighbor).
    function stepTo(step: int): void {
        const to = yandex.neighbor(panel.current, step, similarBlock.y - otherBlock.y);
        if (to >= 0)
            panel.focusResult(to);
    }

    // The keys a group takes on its result: Space picks (Shift+Space picks the range), Enter shows it at full size, and the
    // arrows step to the neighbour. A key repeat does not pick or open again (F41).
    function blockKey(e: KeyEvent): void {
        if (panel.current < 0)
            return;
        const mods = e.modifiers & ~Qt.KeypadModifier;
        const plain = mods === Qt.NoModifier && !e.isAutoRepeat;
        if (e.key === Qt.Key_Space && !e.isAutoRepeat && mods === Qt.ShiftModifier)
            yandex.pickTo(panel.current);
        else if (e.key === Qt.Key_Space && plain)
            yandex.togglePick(panel.current);
        else if ((e.key === Qt.Key_Return || e.key === Qt.Key_Enter) && plain)
            preview.open(panel.current);
        else if (e.key === Qt.Key_Left)
            panel.stepTo(0);
        else if (e.key === Qt.Key_Right)
            panel.stepTo(1);
        else if (e.key === Qt.Key_Up)
            panel.stepTo(2);
        else if (e.key === Qt.Key_Down)
            panel.stepTo(3);
        else
            return;
        e.accepted = true;
    }

    // A group took the keys (a Tab into it): its current result is kept when it is its own, else its first result is.
    function groupTook(first: int, count: int): void {
        if (count <= 0)
            return;
        if (panel.current >= first && panel.current < first + count)
            panel.reveal(panel.current);
        else
            panel.focusResult(first);
    }

    // The tile of result `i`, or null while it has none (the Repeater of its group, cast to the tile).
    function tileAt(i: int): ResultTile {
        if (i < yandex.otherCount)
            return otherRepeater.itemAt(i) as ResultTile;
        return similarRepeater.itemAt(i) as ResultTile;
    }

    // The list scrolls so the result's frame is on screen (its top, or its bottom, edge).
    function reveal(i: int): void {
        const tile = panel.tileAt(i);
        if (tile === null)
            return;
        const top = tile.contentTop;
        const bottom = top + tile.frameHeight;
        if (top < resultsFlick.contentY)
            resultsFlick.contentY = top;
        else if (bottom > resultsFlick.contentY + resultsFlick.height)
            resultsFlick.contentY = bottom - resultsFlick.height;
    }

    // A result is marked unavailable: it is gone, and the keys go to the result that takes its place in its group, or the last
    // of the group when it was the last; the panel when the group is empty.
    function markTile(i: int): void {
        const wasOther = i < yandex.otherCount;
        yandex.markUnavailable(i);
        const first = wasOther ? 0 : yandex.otherCount;
        const count = wasOther ? yandex.otherCount : yandex.similarCount;
        if (count > 0) {
            panel.focusResult(Math.min(i, first + count - 1));
        } else {
            panel.current = -1;
            panel.giveKeys();
        }
    }

    // The preview closed on a result: the keys go back to its tile.
    function closedPreview(i: int): void {
        if (panel.shown && i >= 0)
            panel.focusResult(i);
    }

    // Whether `item` is `root` or one of its children.
    function within(item: Item, root: Item): bool {
        for (let i = item; i; i = i.parent) {
            if (i === root)
                return true;
        }
        return false;
    }

    // Whether the panel has the keys, so that results arriving may take them: nothing has them, or they are on the popup or
    // something in it (the popup gets them when it opens, after its transition, so the first results may come before that).
    // The panel is a popup: its items hang from the popup's own item (the contentItem's parent), not from the popup object.
    function holdsKeys(): bool {
        if (WindowFocus.item === null)
            return true;
        return panel.within(WindowFocus.item, panel.contentItem.parent ?? panel.contentItem);
    }

    // The first results arrive while the panel holds the keys with no result: the first one takes them.
    function firstResults(): void {
        if (panel.current >= 0 || !panel.shown || panel.previewOpen || !panel.holdsKeys())
            return;
        if (yandex.otherCount > 0)
            panel.focusResult(0);
        else if (yandex.similarCount > 0)
            panel.focusResult(yandex.otherCount);
    }

    // For the test hook --yandex-preview: show result `item` at full size once the search has its results.
    property int previewWhenFound: -1
    Connections {
        target: yandex
        function onBusyChanged(): void {
            if (!yandex.busy && panel.previewWhenFound >= 0) {
                preview.open(panel.previewWhenFound);
                panel.previewWhenFound = -1;
            }
        }
    }

    // A group's title with its count, and a button that picks all of it, or none once all are picked.
    component GroupHeader: RowLayout {
        id: header
        property string title
        property int first: 0
        property int count: 0
        // The group's picked results, which the search counts on each change.
        property int picked: 0

        visible: count > 0
        spacing: 12
        Label {
            textFormat: Text.PlainText
            text: words.phrase("ui-group-count", 0, header.title, words.count(header.count))
            font.bold: true
        }
        KeyButton {
            text: header.picked === header.count ? words.text("ui-select-none") : words.text("ui-select-all")
            flat: true
            // Busy while a search or a save runs: the save works on its snapshot, so a change now would not reach it.
            busy: yandex.busy
            onClicked: yandex.setPicked(header.first, header.count, header.picked !== header.count)
        }
    }

    // A click on the scrim closes it, but not while the open's double click is still going (the second click lands here).
    scrimDismisses: !openGuard.running
    // The panel's actions, as the codes keymap.panelAction returns (the Rust side lists them in the same order).
    enum PanelAction {
        Close,
        StepBack,
        StepForward,
        Pick,
        OneToOne
    }

    // The panel's keys: the key map (pg-client's keys) names the action.
    KeyMap {
        id: keymap
    }

    onContentKey: e => {
        if (keymap.panelAction(e.key, e.modifiers) !== YandexPanel.PanelAction.Close)
            return;
        close();
        e.accepted = true;
    }
    // Escape (that the key map did not take) and a click on the scrim close it. No click or wheel reaches the viewer below: the
    // scrim takes both, and the results' Flickable passes the wheel on at its ends, so the viewer would step to the next picture.
    onDismissed: {
        if (panel.shown)
            panel.close();
    }

    // The results are its rows, and its state comes across when it changes (the change pump, src/yandex.rs). They are
    // laid out in the width of the list they are in, at the gallery's gap (their frames, `layout::GAP`).
    YandexSearch {
        id: yandex
        objectName: "search"
        layoutWidth: sections.width
    }

    // Where the picked results are saved: the picker asks for the folder, then they are saved into it (`done`).
    // The save's folder pick. A dialog that could not open is said on the status line (this pick is only the save's); a folder
    // the dialog cannot list is said in the dialog itself. Closed, the keys go back to the panel (its popup).
    FolderPicking {
        id: savePicking
        purpose: FolderPicker.YandexSave
        onChosen: yandex.downloadPicked()
        onFailed: message => yandex.showFailure(message)
    }

    Pane {
        anchors.centerIn: parent
        // Most of the window, not all of it, as a modal is: it follows the window's size.
        width: Math.round(parent.width * 0.9)
        height: Math.round(parent.height * 0.9)
        padding: 16
        // Clicks inside the panel don't reach the dimmed background.
        MouseArea {
            anchors.fill: parent
        }

        ColumnLayout {
            anchors.fill: parent
            spacing: 10

            RowLayout {
                Layout.fillWidth: true
                spacing: 10
                Label {
                    text: words.text("ui-find-similar-yandex")
                    font.bold: true
                    font.pixelSize: 16
                }
                BusyIndicator {
                    running: yandex.busy
                    visible: running
                    implicitWidth: 28
                    implicitHeight: 28
                }
                Item {
                    Layout.fillWidth: true
                }
                // The search's results page on Yandex, in the browser: the same search, to look at it there.
                KeyButton {
                    text: words.text("ui-open-in-browser")
                    enabled: yandex.searchPageUrl !== ""
                    onClicked: Qt.openUrlExternally(yandex.searchPageUrl)
                }
                KeyButton {
                    primary: true
                    text: words.phrase("ui-save-picked", yandex.pickedCount, words.count(yandex.pickedCount), "")
                    enabled: yandex.pickedCount > 0
                    busy: yandex.busy
                    onClicked: {
                        // The picker opens in the folder saved into last, or the photo's.
                        savePicking.pick();
                    }
                }
                KeyButton {
                    text: words.text("ui-close")
                    ToolTip.visible: hovered
                    ToolTip.text: words.text("ui-close-tooltip")
                    onClicked: panel.close()
                }
            }

            // How to see a result at full size, shown while there are results to see.
            Label {
                Layout.fillWidth: true
                visible: yandex.otherCount + yandex.similarCount > 0
                text: words.text("ui-yandex-hint")
                color: Theme.hintText
                font.pixelSize: 13
            }

            // The status in full: wrapped, so nothing is cut off, and selectable, so it can be copied.
            KeyTextEdit {
                Layout.fillWidth: true
                visible: yandex.status !== ""
                text: yandex.status
                color: Theme.paletteText
                font.pixelSize: 13
                wrapMode: TextEdit.Wrap
                readOnly: true
                selectByMouse: true
            }

            WheelFlickable {
                id: resultsFlick
                Layout.fillWidth: true
                Layout.fillHeight: true
                clip: true
                contentWidth: width
                contentHeight: sections.height
                ScrollBar.vertical: ScrollBar {}

                ColumnLayout {
                    id: sections
                    width: parent.width
                    spacing: 12

                    GroupHeader {
                        title: words.text("ui-other-sizes")
                        count: yandex.otherCount
                        picked: yandex.otherPicked
                    }
                    // The group's block: its results at their frames, which YandexSearch lays out in the panel's width.
                    // The group is one Tab stop: it holds the keys on the current result (`panel.current`) when that is its own.
                    Item {
                        id: otherBlock
                        objectName: "otherGroup"
                        Layout.fillWidth: true
                        Layout.preferredHeight: yandex.otherHeight
                        activeFocusOnTab: true
                        Keys.onPressed: e => panel.blockKey(e)
                        onActiveFocusChanged: {
                            if (activeFocus)
                                panel.groupTook(0, yandex.otherCount);
                        }
                        Repeater {
                            id: otherRepeater
                            objectName: "otherRepeater"
                            model: yandex
                            ResultTile {
                                visible: isOther
                                keyed: otherBlock.activeFocus && index === panel.current
                                // Animations play only while the list is at rest and the preview is closed.
                                mayPlay: !resultsFlick.moving && !preview.shown
                                blockY: otherBlock.y
                                viewTop: resultsFlick.contentY
                                viewHeight: resultsFlick.height
                                onToggled: chosen => {
                                    panel.focusResult(chosen);
                                    yandex.togglePick(chosen);
                                }
                                onRangeTo: chosen => {
                                    panel.focusResult(chosen);
                                    yandex.pickTo(chosen);
                                }
                                onPreviewRequested: chosen => {
                                    panel.focusResult(chosen);
                                    preview.open(chosen);
                                }
                                onMarkRequested: chosen => panel.markTile(chosen)
                            }
                        }
                    }

                    GroupHeader {
                        title: words.text("ui-similar-images")
                        first: yandex.otherCount
                        count: yandex.similarCount
                        picked: yandex.similarPicked
                    }
                    Item {
                        id: similarBlock
                        objectName: "similarGroup"
                        Layout.fillWidth: true
                        Layout.preferredHeight: yandex.similarHeight
                        activeFocusOnTab: true
                        Keys.onPressed: e => panel.blockKey(e)
                        onActiveFocusChanged: {
                            if (activeFocus)
                                panel.groupTook(yandex.otherCount, yandex.similarCount);
                        }
                        Repeater {
                            id: similarRepeater
                            objectName: "similarRepeater"
                            model: yandex
                            ResultTile {
                                visible: !isOther
                                keyed: similarBlock.activeFocus && index === panel.current
                                mayPlay: !resultsFlick.moving && !preview.shown
                                blockY: similarBlock.y
                                viewTop: resultsFlick.contentY
                                viewHeight: resultsFlick.height
                                onToggled: chosen => {
                                    panel.focusResult(chosen);
                                    yandex.togglePick(chosen);
                                }
                                onRangeTo: chosen => {
                                    panel.focusResult(chosen);
                                    yandex.pickTo(chosen);
                                }
                                onPreviewRequested: chosen => {
                                    panel.focusResult(chosen);
                                    preview.open(chosen);
                                }
                                onMarkRequested: chosen => panel.markTile(chosen)
                            }
                        }
                    }

                    Label {
                        text: words.text("ui-no-results")
                        color: Theme.hintText
                        visible: !yandex.busy && yandex.otherCount === 0 && yandex.similarCount === 0 && yandex.status === ""
                    }
                }
            }
        }
    }

    // One result at full size: see YandexPreview.
    YandexPreview {
        id: preview
        objectName: "preview"
        dpr: panel.dpr
        otherCount: yandex.otherCount
        similarCount: yandex.similarCount
        imageUrl: yandex.previewUrl
        prevUrl: yandex.previewPrevUrl
        nextUrl: yandex.previewNextUrl
        // The item's animation ("" for a still), set after its turn: the turn is the file's own (Orientation::parts).
        animationUrl: yandex.previewAnimationUrl
        flipped: yandex.previewMirrored
        turns: yandex.previewTurns
        onStepRequested: by => yandex.stepPreview(by)
        sizeText: yandex.previewWidth > 0 ? yandex.previewWidth + "×" + yandex.previewHeight : ""
        picked: yandex.previewPicked
        onPickRequested: chosen => yandex.togglePick(chosen)
        onMarkRequested: chosen => panel.markTile(chosen)
        // Closed, the keys go back to the result it showed last.
        onClosedShowing: item => panel.closedPreview(item)
    }
    // The first results that arrive may take the keys (`firstResults`).
    Connections {
        target: yandex
        function onOtherCountChanged(): void {
            panel.firstResults();
        }
        function onSimilarCountChanged(): void {
            panel.firstResults();
        }
    }
    // The search previews the item the preview is open on, and none while it is closed.
    Binding {
        target: yandex
        property: "previewItem"
        value: preview.shown ? preview.item : -1
    }
    // The results changed under the preview (a dead result went, so the picture moved up or died): the search says where
    // the picture is now. One change, not one per removed row, so the preview follows the search's index.
    Connections {
        target: yandex
        function onPreviewItemChanged(): void {
            if (yandex.previewItem < 0) {
                if (preview.shown)
                    preview.close();
            } else if (preview.item !== yandex.previewItem) {
                preview.item = yandex.previewItem;
            }
        }
    }
}
