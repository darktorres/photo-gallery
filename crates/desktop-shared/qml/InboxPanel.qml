// The inbox, over a dimmed window: what the app told the user, newest first (Notices, src/notices.rs). A row is the
// notice's title, where it comes from, when it was last posted, and how many times; the selected row's details open
// below it, with Copy and Dismiss, which the panel asks of the page (its signals), as Clear all. A ledger is one row: its
// details are what it lists (FailedFiles, src/failed_files.rs: a pass's failed files, or the folders the scans couldn't
// take, under their library folders), "loading" until the list's read is delivered, each with Reveal; the row has Retry
// (the thumbnails) or "Show the failed files" (the import). Opening it marks what it shows read (the page: Notices'
// setViewing). Made the first time it is opened (the page's inboxLoader), then kept. Escape or Close dismisses it; Tab stays
// within it.
//
// The selection is an entry (its `key` role) at its row, which the panel follows as rows are inserted, moved and removed:
// the model moves rows rather than resetting them (list_diff), so a new notice keeps the selection and the details open. The keys, on the list: Up, Down, Home, End,
// Page Up and Page Down move; Enter or Space open and close the details; Delete dismisses; Ctrl+C copies; R retries.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery

ModalPanel {
    // The keys go to the list when the panel opens, or when the focus guard asks; the popup keeps Tab inside the panel.
    home: list
    onHomeNeeded: list.forceActiveFocus()

    id: panel
    Words {
        id: words
    }
    // The entries (the page's Notices), and what the ledger's entry shown lists (its FailedFiles), of which the ledger
    // holds `failedTotal`; whether that list is being read, and the error its read failed with ("": it didn't).
    required property var notices
    required property var failedFiles
    required property int failedTotal
    required property bool failedLoading
    required property string failedError
    // Copy: the entry's text is being read for the clipboard (the button waits; the clipboard is written from that read).
    required property bool copying
    // Reveal: the file's folder is being read (its buttons wait), and why the last reveal could not show the file (the
    // window's text, through its outcome path; "" when it did or none was asked).
    required property bool revealing
    required property string revealError
    // The selection is the notice model's, and the window gives the panel what it shows: the selected row, its key, its
    // text, its pass, its newest failure, what it offers, and whether its details are open. The panel asks for each change
    // (the signals below): the model holds the selection, so it follows its entry as the entries move.
    required property int selected
    required property string selectedKey
    required property string selectedText
    required property int selectedPass
    required property real selectedSerial
    required property bool selectedCanRetry
    required property bool selectedCanShowFiles
    required property bool detailsOpen
    // The selected entry's header: its title, where it comes from, its level and last posting (the window's Notices).
    property string selectedTitle: ""
    property string selectedSource: ""
    property int selectedLevel: -1
    property real selectedUpdated: 0
    // Clear all asks first: the question is shown in the title row until it is answered (and again each time the panel opens).
    property bool clearAsked: false
    // The row to open when the panel opens, or when it appears (the status bar's "N failed": the page finds the pass's
    // ledger; -1: none).
    property int expandRow: -1
    // The ledger code of the scans' folders (`ledgers::kind_code` on Rust's `LedgerKind::ScanFolders`, which the ledgers'
    // test pins to this value): its entry lists folders, not files.
    readonly property int scanFoldersCode: 3

    // The entry at `row` is to be copied, dismissed or retried; every entry shown is to be dismissed.
    signal copyRequested(int row)
    signal dismissRequested(int row)
    signal retryRequested(int row)
    signal clearRequested
    // A failed file is to be shown in its folder; a failed folder's parent (its row of the list); the import's failed
    // files are to be listed in the grid.
    signal revealRequested(real fileId)
    signal folderRevealRequested(int row)
    signal showFilesRequested
    // The selection and the details are the notices' (the page's Notices), so the panel asks the window for each change.
    signal selectRequested(int row)
    signal unselectRequested
    signal detailsOpenRequested(bool open)
    signal dismissSelectedRequested
    signal retrySelectedRequested
    // The entry at `expandRow` was expanded: the request is spent, so the window drops it (the page: inboxExpandPass).
    signal expandApplied

    // Select `row` (none for a row past the list). The notice model holds the selection, and its details.
    function select(row: int) {
        panel.selectRequested(row);
    }

    // Select `row` and bring it into view (a row past the list selects the nearest). forceLayout applies the model's
    // changes and creates the row's delegate now, so the row is there to be selected.
    function moveTo(row: int) {
        if (list.count === 0)
            return;
        const at = Math.max(0, Math.min(list.count - 1, row));
        list.positionViewAtIndex(at, ListView.Contain);
        list.forceLayout();
        select(at);
    }

    // The window acts on the selected entry: nothing is asked for with no selection, and a retry only for an entry that
    // offers one (the button shows for the same case).
    function dismissSelected() {
        if (panel.selected >= 0)
            panel.dismissSelectedRequested();
    }

    // A click on Dismiss is taken once per double-click time: the next notice takes the selection, so a second click would
    // dismiss it as well (as the rating bar's clicks are). A key press is not held back.
    Timer {
        id: dismissGuard
        interval: Application.styleHints.mouseDoubleClickInterval
    }
    function dismissClicked(byKey: bool) {
        if (!byKey) {
            if (dismissGuard.running)
                return;
            dismissGuard.restart();
        }
        panel.dismissSelected();
    }

    function retrySelected() {
        if (panel.selected >= 0 && panel.selectedCanRetry)
            panel.retrySelectedRequested();
    }

    // Reveal a failed file (or a scan's folder, by its row) in the file manager: the list's Enter and the row's button.
    function revealRow(folder: bool, row: int, fileId: real): void {
        if (folder)
            panel.folderRevealRequested(row);
        else
            panel.revealRequested(fileId);
    }

    // The entry to expand was opened: once per opening of the panel and per appearance of the entry, so its row moving
    // later (a notice coming in above it) doesn't take the user's selection back to it.
    property bool expanded: false
    function expand(): void {
        if (!shown || expandRow < 0) {
            expanded = false;
            return;
        }
        if (expanded || expandRow >= list.count)
            return;
        moveTo(expandRow);
        panel.detailsOpenRequested(true);
        expanded = true;
        panel.expandApplied();
    }
    onShownChanged: {
        panel.clearAsked = false;
        panel.expand();
    }
    onExpandRowChanged: expand()
    Component.onCompleted: expand()

    // Two panes side by side when the pane is wide enough (868 px, plan 5), else the details under the list.
    readonly property bool sideBySide: pane.width >= 868

    Pane {
        id: pane
        anchors.centerIn: parent
        width: Math.min(parent.width - 80, 1040)
        height: Math.min(parent.height - 80, 700)
        padding: 16
        // A control is a focus scope too: the focus passes through it to the list.
        focus: true
        MouseArea {
            anchors.fill: parent
        }
        ColumnLayout {
            anchors.fill: parent
            spacing: 10
            // The title row: Clear all is here, as Clear filters is in the filters' title. It asks first: the question and Keep
            // take the button's place until the question is answered. Close is at the top right, with its tooltip.
            RowLayout {
                Layout.fillWidth: true
                spacing: 8
                Label {
                    text: words.text("ui-inbox-title")
                    font.bold: true
                    font.pixelSize: 16
                    Layout.fillWidth: true
                }
                Label {
                    objectName: "inboxClearQuestion"
                    visible: panel.clearAsked
                    text: words.text("ui-inbox-clear-question")
                    textFormat: Text.PlainText
                    color: Theme.captionText
                }
                KeyButton {
                    id: clearKeep
                    objectName: "inboxClearKeep"
                    visible: panel.clearAsked
                    text: words.text("ui-inbox-clear-keep")
                    focusPolicy: Qt.TabFocus
                    onClicked: panel.clearAsked = false
                }
                KeyButton {
                    objectName: "inboxClearConfirm"
                    visible: panel.clearAsked
                    danger: true
                    text: words.text("ui-inbox-clear")
                    focusPolicy: Qt.TabFocus
                    onClicked: {
                        panel.clearAsked = false;
                        panel.unselectRequested();
                        panel.clearRequested();
                    }
                }
                KeyButton {
                    objectName: "inboxClear"
                    visible: !panel.clearAsked
                    text: words.text("ui-inbox-clear")
                    enabled: list.count > 0
                    focusPolicy: Qt.TabFocus
                    onClicked: {
                        panel.clearAsked = true;
                        clearKeep.forceActiveFocus();
                    }
                }
                KeyButton {
                    id: closeButton
                    objectName: "inboxClose"
                    text: words.text("ui-close")
                    activeFocusOnTab: true
                    ToolTip.visible: hovered
                    ToolTip.text: words.text("ui-close-tooltip")
                    onClicked: panel.dismissed()
                }
            }
            GridLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                columns: panel.sideBySide ? 2 : 1
                columnSpacing: 12
                rowSpacing: 10
                // The list: an inset pane of its own, as the folders' are.
                ListPane {
                    Layout.preferredWidth: panel.sideBySide ? 400 : -1
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Layout.minimumHeight: panel.sideBySide ? 0 : 200
                    WheelListView {
                        id: list
                        objectName: "inboxList"
                        anchors.fill: parent
                        clip: true
                        model: panel.notices
                        // An entry to expand that was past the list's end is expanded once the list has it.
                        onCountChanged: panel.expand()
                        // The selection is the panel's (`selected`), not the view's current row.
                        currentIndex: -1
                        focus: true
                        activeFocusOnTab: true
                        ScrollBar.vertical: ScrollBar {}
                        Accessible.role: Accessible.List
                        Accessible.name: words.text("ui-inbox-title")
                        readonly property int rowHeight: 56
                        // The moves repeat, so a held arrow goes on through the list. Nothing else repeats: a held Delete would
                        // dismiss a notice at each repeat. A modifier on an arrow, Enter or Space does nothing (F41); Ctrl+C copies.
                        Keys.onPressed: event => {
                            const page = Math.max(1, Math.floor(list.height / list.rowHeight) - 1);
                            const at = panel.selected;
                            const mods = event.modifiers & ~Qt.KeypadModifier;
                            const plain = mods === Qt.NoModifier;
                            const moving = [Qt.Key_Up, Qt.Key_Down, Qt.Key_Home, Qt.Key_End, Qt.Key_PageUp, Qt.Key_PageDown].includes(event.key);
                            if (moving && plain) {
                                if (event.key === Qt.Key_Up)
                                    panel.moveTo(at - 1);
                                else if (event.key === Qt.Key_Down)
                                    panel.moveTo(at + 1);
                                else if (event.key === Qt.Key_Home)
                                    panel.moveTo(0);
                                else if (event.key === Qt.Key_End)
                                    panel.moveTo(list.count - 1);
                                else if (event.key === Qt.Key_PageUp)
                                    panel.moveTo(at - page);
                                else
                                    panel.moveTo(Math.max(at, 0) + page);
                            } else if (event.isAutoRepeat) {
                                // A held key that acts once does nothing more.
                            } else if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter || event.key === Qt.Key_Space) && plain) {
                                panel.detailsOpenRequested(at >= 0 && !panel.detailsOpen);
                            } else if (event.key === Qt.Key_Delete) {
                                panel.dismissSelected();
                            } else if (event.key === Qt.Key_C && mods === Qt.ControlModifier) {
                                // The part of the details that is selected, when there is one; else the whole notice (F44).
                                if (detailsText.selectedText.length > 0)
                                    detailsText.copy();
                                else if (at >= 0 && !panel.copying)
                                    panel.copyRequested(at);
                            } else if (event.key === Qt.Key_R && plain) {
                                panel.retrySelected();
                            } else if (!moving && event.key !== Qt.Key_Return && event.key !== Qt.Key_Enter && event.key !== Qt.Key_Space) {
                                return;
                            }
                            // Otherwise a key with a modifier, which does nothing here.
                            event.accepted = true;
                        }
                        delegate: Rectangle {
                            id: row
                            required property int index
                            required property string title
                            required property string body
                            required property string source
                            required property int level
                            required property real updated
                            required property int count
                            required property bool read
                            required property int pass
                            required property bool canRetry
                            required property bool canShowFiles
                            required property string key
                            required property string sinceDismissed
                            required property real serial
                            // The selected entry's row: by its key, which a stale row number can't confuse.
                            readonly property bool chosen: panel.selectedKey.length > 0 && row.key === panel.selectedKey
                            width: list.width
                            height: list.rowHeight
                            color: row.chosen ? Theme.chosenRow : (row.index % 2 ? Theme.alternateRow : "transparent")
                            Accessible.role: Accessible.ListItem
                            Accessible.name: row.title
                            Accessible.description: row.source
                            Accessible.selected: row.chosen
                            RowLayout {
                                anchors.fill: parent
                                anchors.leftMargin: 8
                                anchors.rightMargin: 8
                                spacing: 10
                                // The level's mark on its tint, and a dot while the entry is unread.
                                LevelTile {
                                    level: row.level
                                }
                                ColumnLayout {
                                    Layout.fillWidth: true
                                    spacing: 0
                                    RowLayout {
                                        Layout.fillWidth: true
                                        spacing: 6
                                        Dot {
                                            visible: !row.read
                                            Layout.alignment: Qt.AlignVCenter
                                        }
                                        Label {
                                            text: row.title
                                            textFormat: Text.PlainText
                                            font.bold: !row.read
                                            elide: Text.ElideRight
                                            Layout.fillWidth: true
                                        }
                                        // A ledger back after a dismissal: how many came since.
                                        Label {
                                            visible: row.sinceDismissed.length > 0
                                            text: row.sinceDismissed
                                            textFormat: Text.PlainText
                                            color: Theme.statusWarning
                                        }
                                        // Not counted (-1: a ledger's counts while the inbox isn't viewed) shows nothing.
                                        Label {
                                            visible: row.count > 1
                                            text: "×" + words.count(row.count)
                                            textFormat: Text.PlainText
                                            color: Theme.captionText
                                        }
                                    }
                                    RowLayout {
                                        Layout.fillWidth: true
                                        spacing: 8
                                        Label {
                                            text: row.source
                                            textFormat: Text.PlainText
                                            color: Theme.captionText
                                            elide: Text.ElideRight
                                            Layout.fillWidth: true
                                        }
                                        Label {
                                            text: Qt.formatDateTime(new Date(row.updated * 1000), "yyyy-MM-dd hh:mm")
                                            textFormat: Text.PlainText
                                            color: Theme.hintText
                                        }
                                    }
                                }
                            }
                            TapHandler {
                                onTapped: {
                                    list.forceActiveFocus();
                                    panel.select(row.index);
                                    panel.detailsOpenRequested(true);
                                }
                            }
                        }
                        Label {
                            anchors.centerIn: parent
                            visible: list.count === 0
                            text: words.text("ui-inbox-empty")
                            color: Theme.hintText
                        }
                    }
                }
                // The selected entry: its header (beside the list only; under it, the row has these), its actions, then its text
                // or its failed files, and why the last reveal could not show its file.
                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    spacing: 8
                    RowLayout {
                        visible: panel.sideBySide && panel.selected >= 0
                        Layout.fillWidth: true
                        spacing: 10
                        LevelTile {
                            level: panel.selectedLevel
                        }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 0
                            Label {
                                objectName: "inboxTitle"
                                text: panel.selectedTitle
                                textFormat: Text.PlainText
                                font.bold: true
                                elide: Text.ElideRight
                                Layout.fillWidth: true
                            }
                            Label {
                                text: panel.selectedSource + "  ·  " + Qt.formatDateTime(new Date(panel.selectedUpdated * 1000), "yyyy-MM-dd hh:mm")
                                textFormat: Text.PlainText
                                color: Theme.captionText
                                elide: Text.ElideRight
                                Layout.fillWidth: true
                            }
                        }
                    }
                    // The action buttons are taken by Tab, not by a click: a click on one (which then hides or disables it) would
                    // leave the keys with no receiver, where the list has them when the panel opens. Retry is the primary action.
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8
                        KeyButton {
                            objectName: "inboxRetry"
                            visible: panel.selectedCanRetry
                            primary: true
                            small: !panel.sideBySide
                            focusPolicy: Qt.TabFocus
                            text: words.text("ui-inbox-retry")
                            onClicked: panel.retrySelected()
                        }
                        KeyButton {
                            objectName: "inboxShowFiles"
                            visible: panel.selectedCanShowFiles
                            small: !panel.sideBySide
                            focusPolicy: Qt.TabFocus
                            text: words.text("ui-inbox-show-files")
                            onClicked: panel.showFilesRequested()
                        }
                        KeyButton {
                            objectName: "inboxCopy"
                            text: words.text("ui-inbox-copy")
                            small: !panel.sideBySide
                            enabled: panel.selected >= 0
                            busy: panel.copying
                            focusPolicy: Qt.TabFocus
                            onClicked: panel.copyRequested(panel.selected)
                        }
                        KeyButton {
                            objectName: "inboxDismiss"
                            text: words.text("ui-inbox-dismiss")
                            small: !panel.sideBySide
                            enabled: panel.selected >= 0
                            focusPolicy: Qt.TabFocus
                            // Dismiss stays on: the next notice takes the selection (D7), so a second click is the first one's again.
                            onClicked: panel.dismissClicked(activeFocus)
                        }
                        // Busy while the copy's read (Copy) or the folder's read (Reveal) is under way.
                        BusyIndicator {
                            objectName: "inboxBusy"
                            running: panel.copying || panel.revealing
                            visible: running
                            implicitWidth: 22
                            implicitHeight: 22
                        }
                        Item {
                            Layout.fillWidth: true
                        }
                    }
                    // The selected row's details, selectable; a ledger's, what it lists.
                    ScrollView {
                        Layout.fillWidth: true
                        Layout.preferredHeight: 110
                        visible: panel.detailsOpen && panel.selected >= 0 && panel.selectedPass < 0
                        KeyTextArea {
                            objectName: "inboxDetails"
                            id: detailsText
                            text: panel.selectedText
                            textFormat: TextEdit.PlainText
                            readOnly: true
                            wrapMode: TextEdit.Wrap
                            // Read-only text does not take the focus on a click: the list keeps the keys (Ctrl+C, Delete, the arrows).
                            activeFocusOnPress: false
                            activeFocusOnTab: false
                        }
                    }
                    ColumnLayout {
                        objectName: "inboxLedger"
                        visible: panel.detailsOpen && panel.selected >= 0 && panel.selectedPass >= 0
                        Layout.fillWidth: true
                        spacing: 4
                        Label {
                            text: panel.selectedText
                            textFormat: Text.PlainText
                            color: Theme.captionText
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                        }
                        // Until the list's read is delivered (off the window's thread).
                        Label {
                            objectName: "inboxLoading"
                            visible: panel.failedLoading
                            text: words.text("ui-loading")
                            textFormat: Text.PlainText
                            color: Theme.hintText
                        }
                        Label {
                            objectName: "inboxFilesError"
                            visible: panel.failedError.length > 0
                            text: words.phrase("ui-inbox-unreadable", 0, panel.failedError, "")
                            textFormat: Text.PlainText
                            color: Theme.dangerText
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                        }
                        WheelListView {
                            id: files
                            objectName: "inboxFiles"
                            Layout.fillWidth: true
                            Layout.preferredHeight: 180
                            clip: true
                            model: panel.failedFiles
                            // While the list can't be read, its rows are the previous read's: they are not shown under the error.
                            visible: panel.failedError.length === 0
                            // One Tab stop for all the files (F31): Up and Down move its current row, Enter or Space reveals that row's
                            // file. Its Reveal buttons are not Tab stops, so Tab reaches the list whatever the view shows.
                            activeFocusOnTab: true
                            focusPolicy: Qt.ClickFocus
                            currentIndex: 0
                            onCountChanged: currentIndex = Math.max(0, Math.min(count - 1, currentIndex))
                            Keys.onPressed: event => {
                                if (files.count === 0 || (event.modifiers & ~Qt.KeypadModifier) !== Qt.NoModifier)
                                    return;
                                if (event.key === Qt.Key_Up)
                                    files.currentIndex = Math.max(0, files.currentIndex - 1);
                                else if (event.key === Qt.Key_Down)
                                    files.currentIndex = Math.min(files.count - 1, files.currentIndex + 1);
                                else if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter || event.key === Qt.Key_Space) && !event.isAutoRepeat) {
                                    const current = files.currentItem as InboxFileRow;
                                    if (current !== null)
                                        panel.revealRow(current.isFolder, current.index, current.fileId);
                                } else
                                    return;
                                files.positionViewAtIndex(files.currentIndex, ListView.Contain);
                                event.accepted = true;
                            }
                            ScrollBar.vertical: ScrollBar {}
                            // The scans' folders, under the library folder that holds each (a file has none).
                            section.property: "root"
                            section.delegate: Label {
                                required property string section
                                visible: section.length > 0
                                height: visible ? implicitHeight + 4 : 0
                                text: section
                                textFormat: Text.PlainText
                                color: Theme.captionText
                                font.bold: true
                            }
                            delegate: InboxFileRow {
                                width: files.width
                                listFocused: files.activeFocus
                                revealing: panel.revealing
                                onRevealRequested: (folder, row, fileId) => panel.revealRow(folder, row, fileId)
                            }
                        }
                        Label {
                            visible: panel.failedTotal > files.count && !panel.failedLoading && panel.failedError.length === 0
                            // The scans' folders, or a pass's files.
                            text: panel.selectedPass === panel.scanFoldersCode ? words.phrase("ui-inbox-more-folders", 0, words.count(panel.failedTotal), words.count(files.count)) : words.phrase("ui-inbox-more", 0, words.count(panel.failedTotal), words.count(files.count))
                            textFormat: Text.PlainText
                            color: Theme.hintText
                        }
                    }
                    // Why the last reveal could not show its file: in the panel, where the user is looking.
                    Label {
                        objectName: "inboxRevealError"
                        visible: panel.revealError.length > 0
                        text: panel.revealError
                        textFormat: Text.PlainText
                        color: Theme.captionText
                        Layout.fillWidth: true
                        wrapMode: Text.WordWrap
                    }
                    Item {
                        Layout.fillHeight: true
                    }
                }
            }
        }
    }
}
