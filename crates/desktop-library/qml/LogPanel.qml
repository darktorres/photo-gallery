// The log view (dev mode), over a dimmed window: a window of this run's log file by byte offset (LogModel, src/log_model.rs).
// A row is one line (the time, the level, the target, the message, elided); a click shows the row's whole message and its
// detail below. The window pages: scrolling to its top or bottom reads the records before or after it, and the list keeps its
// place as they join (the rows are the same height, so the model says by how many rows the list moved: `rowsShifted`).
// Home and End show the file's first and newest records; Up, Down, PageUp and PageDown move the current row (a page for the
// last two), and the view follows it. The scroll bar's thumb is the byte
// offset of the top row over the file's length, so its position is approximate, and a drag reads the records at its fraction.
// The view follows the newest record while it is at the end, and stops when the user scrolls away. Above the list: the run
// selector, delete older runs (confirmed in the page's dialog), the session's verbosity, the level filter and the snapshot toggle. Escape or
// Close dismisses it; Tab stays within it. Made the first time it is opened (the page's logLoader), then kept.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery
import pg.gallery.library

ModalPanel {
    objectName: "logPanel"
    // The keys go to the list when the panel opens, or when the focus guard asks for them; the popup keeps Tab inside the panel.
    home: list
    onHomeNeeded: list.forceActiveFocus()

    id: panel
    Words {
        id: words
    }
    // The log model: the window's rows, the selection, the run files, and the calls the view makes of it.
    required property LogModel log
    // The view stays at the newest record as records come, while it is at the end.
    property bool following: true
    // The height of a row, in pixels: the list's delegates are this tall, so a page's shift is counted in rows.
    readonly property int rowHeight: 22
    // The list's contentY when a page was asked for: the page's rows move the view by `rowsShifted` from it.
    property real pageBase: 0
    // The level mask, one bit per level code (error, warn, info, debug, trace): all shown at first.
    property int levelMask: 31
    // The verbosity choices, as the directives they set (none is the file's own: the floor alone).
    readonly property list<string> verbosityDirectives: ["", "debug", "trace"]
    // The level letters, by level code.
    readonly property list<string> levelWords: [words.text("ui-log-level-error"), words.text("ui-log-level-warn"), words.text("ui-log-level-info"), words.text("ui-log-level-debug"), words.text("ui-log-level-trace")]
    // The level's full name, for the check boxes (the records show its letter).
    readonly property list<string> levelNames: [words.text("ui-log-level-name-error"), words.text("ui-log-level-name-warn"), words.text("ui-log-level-name-info"), words.text("ui-log-level-name-debug"), words.text("ui-log-level-name-trace")]
    // A level's colour, for its check box and its letter alike: the table's colours (Theme.levelColor, by the level's code: 0 info, 1
    // warning, 2 error, the reverse of the log's index), and the placeholder colour for debug and trace.
    function levelInk(index: int): color {
        return index <= 2 ? Theme.levelColor(2 - index) : Theme.palettePlaceholderText;
    }
    // The verbosity choices' names, in the verbosity combo box's order.
    readonly property list<string> verbosityNames: [words.text("ui-log-verbosity-default"), words.text("ui-log-verbosity-debug"), words.text("ui-log-verbosity-trace")]
    // The last verbosity change's error: empty when it took.
    property string verbosityError: ""
    // The model's actions. LogPanel asks by signal; the page, which owns the model, makes each call and sets back what it
    // returns (`pageBase`, `verbosityError`, `topRowOffset`, `runNames`), as InboxPanel's requests are answered.
    signal homeRequested()
    signal endRequested()
    signal pageRequested(direction: int, base: real)
    signal fractionRequested(fraction: real)
    signal levelsRequested(mask: int)
    signal runRequested(index: int)
    // Delete older runs: asked for (the page confirms it), then the model deletes.
    signal deleteOlderAskRequested()
    signal deleteOlderRunsRequested()
    signal verbosityRequested(directive: string)
    signal snapshotsRequested(shown: bool)
    signal selectRequested(offset: real)
    signal selectRowRequested(row: int)
    signal topRowRequested(row: int)
    // The byte offset of the list's top row, from the model (-1: no row is at the top). The page sets it.
    property real topRowOffset: -1

    // The user scrolled (a drag, a flick, the wheel): following again only at the end.
    function scrolled() {
        following = list.atYEnd;
    }

    // Opened again: the view is at the newest record and follows it, as when it was first opened.
    onShownChanged: if (panel.shown) {
        following = true;
        list.positionViewAtEnd();
    }

    // The current row, and the view with it: a key that moves the row is the user scrolling, as a wheel or a scroll bar is, so
    // the view follows only while the row is the newest one (no movementEnded comes from a key).
    function setRow(row: int) {
        list.currentIndex = row;
        list.positionViewAtIndex(row, ListView.Contain);
        panel.following = row === list.count - 1;
    }

    // The rows a page holds (PageUp and PageDown move the row by this many).
    function pageRows(): int {
        return Math.max(1, Math.floor(list.height / panel.rowHeight) - 1);
    }

    // The current row moves by `step` rows (Up and Down: 1; PageUp and PageDown: a page). A row past the loaded records is
    // read first: the adjacent window is asked for, and the row is set when its records arrive (`joined`). Up and Down at the
    // file's head or end ask for nothing, and the row stays at the edge (F47, F48).
    function moveRow(step: int) {
        if (list.count === 0)
            return;
        const target = Math.max(0, list.currentIndex) + step;
        if (target >= 0 && target < list.count) {
            panel.setRow(target);
        } else if (target >= list.count && panel.log.windowEnd < panel.log.fileLength) {
            panel.setRow(list.count - 1);
            panel.rowPending = true;
            panel.pendingRow = target;
            panel.pendingBackward = false;
            panel.pageDown(list.contentY);
        } else if (target < 0 && panel.log.windowStart > 0) {
            panel.setRow(0);
            panel.rowPending = true;
            panel.pendingRow = target;
            panel.pendingBackward = true;
            panel.pageUp(list.contentY);
        } else {
            panel.setRow(Math.max(0, Math.min(list.count - 1, target)));
        }
    }

    // The rows a page held at the window's edge: the row is the one the move asked for, once the records are in the list. The
    // rows joined above move the rows below them, so the target moves by the rows joined when they came in above.
    property bool rowPending: false
    property int pendingRow: 0
    property bool pendingBackward: false
    property int countSeen: 0
    function joined() {
        const delta = list.count - panel.countSeen;
        panel.countSeen = list.count;
        // The view says its count again when it lays out, too: only rows that came in are the records the move waits for.
        if (!panel.rowPending || delta === 0)
            return;
        panel.rowPending = false;
        const at = panel.pendingRow + (panel.pendingBackward ? delta : 0);
        panel.setRow(Math.max(0, Math.min(list.count - 1, at)));
    }

    // The wheel's scroll settles a moment after the last notch: then the view is checked for an edge of the window.
    Timer {
        id: edgeTimer
        interval: 250
        onTriggered: panel.edges()
    }

    // Home: the file's first records. End: the newest, which the view follows.
    function goHome() {
        panel.rowPending = false;
        panel.following = false;
        panel.homeRequested();
    }

    function goEnd() {
        panel.rowPending = false;
        panel.following = true;
        panel.endRequested();
    }

    // The adjacent window is read, its rows joining the list; `base` is the list's contentY the rows are joined at. Nothing is
    // asked for while a read is out, or at the file's end or head, and then `base` is not kept.
    function pageUp(base: real) {
        panel.pageRequested(-1, base);
    }

    function pageDown(base: real) {
        panel.pageRequested(1, base);
    }

    // At an edge of the window (its top, or its bottom at the end of the list), the adjacent window is read.
    function edges() {
        if (list.contentY <= 0 && panel.log.windowStart > 0)
            panel.pageUp(list.contentY);
        else if (list.atYEnd && panel.log.windowEnd < panel.log.fileLength)
            panel.pageDown(list.contentY);
    }

    // The byte offset of the list's top row (the window's start where no row is at the top). The list asks the model for it
    // whenever it scrolls or its rows change (`refreshTopRow`), so reading it here makes no call.
    function refreshTopRow() {
        panel.topRowRequested(list.indexAt(list.width / 2, list.contentY + 1));
    }

    function topOffset(): real {
        return panel.topRowOffset >= 0 ? panel.topRowOffset : panel.log.windowStart;
    }

    // The scroll bar dragged to `y` of its track: the window is read at that fraction of the file.
    function dragTo(y: real) {
        const span = Math.max(1, track.height - thumb.height);
        const fraction = Math.max(0, Math.min(1, (y - thumb.height / 2) / span));
        panel.following = false;
        panel.fractionRequested(fraction);
    }

    // A level's check box: its bit in the mask.
    function setLevel(code: int, shown: bool) {
        panel.levelMask = shown ? panel.levelMask | (1 << code) : panel.levelMask & ~(1 << code);
        panel.levelsRequested(panel.levelMask);
    }

    function chooseRun(index: int) {
        panel.following = true;
        panel.runRequested(index);
    }

    function chooseVerbosity(index: int) {
        panel.verbosityRequested(panel.verbosityDirectives[index]);
    }

    // Select the record at `offset`, or none: the log model holds the selection.
    function selectRecord(offset: real) {
        panel.selectRequested(offset);
    }

    // The window was replaced: at its end the view follows it; else it shows the window's first rows. The list's rows moved by
    // a page: the view keeps its place by them (the page's base, which the page asked from).
    Connections {
        target: panel.log
        function onWindowReplaced(atEnd: bool) {
            if (atEnd) {
                panel.following = true;
                list.positionViewAtEnd();
            } else {
                panel.following = false;
                list.positionViewAtBeginning();
            }
        }
        function onRowsShifted(delta: int) {
            list.contentY = Math.max(0, panel.pageBase + delta * panel.rowHeight);
            panel.following = list.atYEnd;
        }
    }

    Pane {
        id: pane
        anchors.centerIn: parent
        width: Math.min(parent.width - 80, 1200)
        height: Math.min(parent.height - 80, 760)
        padding: 16
        // A control is a focus scope too: the focus passes through it to the list.
        focus: true
        MouseArea {
            anchors.fill: parent
        }
        ColumnLayout {
            anchors.fill: parent
            spacing: 10
            // The title row: Close is at the top right, with its tooltip (plan 5).
            RowLayout {
                Layout.fillWidth: true
                Label {
                    text: words.text("ui-log")
                    font.bold: true
                    font.pixelSize: 16
                    Layout.fillWidth: true
                }
                KeyButton {
                    id: closeButton
                    objectName: "logClose"
                    text: words.text("ui-close")
                    activeFocusOnTab: true
                    ToolTip.visible: hovered
                    ToolTip.text: words.text("ui-close-tooltip")
                    onClicked: panel.dismissed()
                }
            }
            // The run selector, and the deletion of the older dead runs (asked twice).
            RowLayout {
                Layout.fillWidth: true
                spacing: 8
                Label {
                    text: words.text("ui-log-run")
                    color: Theme.hintText
                }
                KeyDropDown {
                    objectName: "logRun"
                    Accessible.name: words.text("ui-log-run")
                    Layout.preferredWidth: 360
                    model: panel.log.runNames
                    delegate: KeyItemDelegate {
                        required property string modelData
                        required property int index
                        width: ListView.view ? ListView.view.width : implicitWidth
                        text: modelData + (index === panel.log.currentRun ? " " + words.text("ui-log-run-current") : "")
                        highlighted: ListView.isCurrentItem
                    }
                    currentIndex: panel.log.viewedRun
                    onActivated: index => panel.chooseRun(index)
                }
                // Asks the page, which shows the question in its own confirmation dialog (DeleteRunsDialog).
                KeyButton {
                    objectName: "logDelete"
                    enabled: panel.log.deletableCount > 0
                    text: words.text("ui-log-delete-older")
                    onClicked: panel.deleteOlderAskRequested()
                }
                Item {
                    Layout.fillWidth: true
                }
            }
            // The session's verbosity (the log's directives, this session only), and its error if it had one.
            RowLayout {
                Layout.fillWidth: true
                spacing: 8
                Label {
                    text: words.text("ui-log-verbosity")
                    color: Theme.hintText
                }
                KeyDropDown {
                    objectName: "logVerbosity"
                    Accessible.name: words.text("ui-log-verbosity")
                    model: panel.verbosityNames
                    onActivated: index => panel.chooseVerbosity(index)
                }
                Label {
                    objectName: "logVerbosityError"
                    visible: panel.verbosityError !== ""
                    text: panel.verbosityError
                    textFormat: Text.PlainText
                    color: Theme.dangerText
                }
                Item {
                    Layout.fillWidth: true
                }
            }
            // The level filter (a check box per level) and the snapshot records' toggle (hidden at first).
            RowLayout {
                Layout.fillWidth: true
                spacing: 8
                Label {
                    text: words.text("ui-log-levels")
                    color: Theme.hintText
                }
                Repeater {
                    model: 5
                    KeyCheckBox {
                        required property int index
                        objectName: "logLevel" + index
                        text: panel.levelNames[index]
                        ink: panel.levelInk(index)
                        checked: true
                        onToggled: panel.setLevel(index, checked)
                    }
                }
                KeyCheckBox {
                    objectName: "logSnapshots"
                    text: words.text("ui-log-show-snapshots")
                    checked: false
                    onToggled: panel.snapshotsRequested(checked)
                }
                Item {
                    Layout.fillWidth: true
                }
            }
            RowLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: 4
                WheelListView {
                    id: list
                    objectName: "logList"
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    model: panel.log
                    focus: true
                    activeFocusOnTab: true
                    // The newest record is at the bottom, and the view stays there as records come while it follows them.
                    onCountChanged: {
                        panel.refreshTopRow();
                        panel.joined();
                        if (panel.following)
                            positionViewAtEnd();
                    }
                    onContentYChanged: panel.refreshTopRow()
                    onMovementEnded: {
                        panel.scrolled();
                        panel.edges();
                    }
                    onWheelScrolled: panel.scrolled()
                    // A wheel up, or down, is the user going away from the end at once: the view stops following before the scroll
                    // (which takes a moment) ends, so a record that comes meanwhile does not snap it back. The window's edge is
                    // checked once the wheel settles.
                    WheelHandler {
                        onWheel: ev => {
                            if (ev.angleDelta.y > 0)
                                panel.following = false;
                            edgeTimer.restart();
                        }
                    }
                    // The keys: Home and End show the file's first and newest records; Up and Down move the current row, and PageUp
                    // and PageDown move it a page (the view follows it); Enter or Space select the current row.
                    Keys.onPressed: event => {
                        const plain = (event.modifiers & ~Qt.KeypadModifier) === Qt.NoModifier;
                        if (event.key === Qt.Key_Home) {
                            panel.goHome();
                            event.accepted = true;
                        } else if (event.key === Qt.Key_End) {
                            panel.goEnd();
                            event.accepted = true;
                        } else if (plain && (event.key === Qt.Key_Up || event.key === Qt.Key_Down)) {
                            panel.moveRow(event.key === Qt.Key_Up ? -1 : 1);
                            event.accepted = true;
                        } else if (plain && (event.key === Qt.Key_PageUp || event.key === Qt.Key_PageDown)) {
                            panel.moveRow((event.key === Qt.Key_PageUp ? -1 : 1) * panel.pageRows());
                            event.accepted = true;
                        } else if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter || event.key === Qt.Key_Space) && list.currentIndex >= 0) {
                            panel.selectRowRequested(list.currentIndex);
                            event.accepted = true;
                        }
                    }
                    delegate: Rectangle {
                        id: row
                        required property int index
                        required property real offset
                        required property int level
                        required property string time
                        required property string target
                        required property string message
                        readonly property bool chosen: row.offset === panel.log.selectedOffset
                        // The keyboard's row (the list's current row) is shown too, not only the clicked one.
                        readonly property bool current: row.ListView.isCurrentItem
                        width: list.width
                        height: panel.rowHeight
                        color: row.chosen ? Theme.chosenRow : (row.current ? Theme.currentRow : (row.index % 2 ? Theme.alternateRow : "transparent"))
                        Accessible.role: Accessible.ListItem
                        Accessible.name: row.message
                        Accessible.selected: row.chosen
                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: 6
                            anchors.rightMargin: 6
                            spacing: 10
                            Label {
                                text: row.time
                                textFormat: Text.PlainText
                                color: Theme.hintText
                                font.family: "monospace"
                                elide: Text.ElideRight
                                // Fixed widths: the columns line up from row to row, whatever the words.
                                Layout.preferredWidth: 170
                            }
                            Label {
                                text: panel.levelWords[row.level]
                                textFormat: Text.PlainText
                                color: panel.levelInk(row.level)
                                font.bold: true
                                Layout.preferredWidth: 28
                            }
                            Label {
                                text: row.target
                                textFormat: Text.PlainText
                                color: Theme.captionText
                                elide: Text.ElideRight
                                Layout.preferredWidth: 130
                            }
                            Label {
                                text: row.message
                                textFormat: Text.PlainText
                                elide: Text.ElideRight
                                Layout.fillWidth: true
                            }
                        }
                        // A click makes the row current and gives the list the keys (F20); the detail text keeps them when clicked.
                        TapHandler {
                            onTapped: {
                                list.currentIndex = row.index;
                                list.forceActiveFocus();
                                // A click stops following the newest record, unless the record is the newest.
                                panel.following = row.index === list.count - 1;
                                panel.selectRecord(row.offset);
                            }
                        }
                    }
                    // Said only once the window has been read: until then the list is empty but not empty of records.
                    Label {
                        anchors.centerIn: parent
                        visible: list.count === 0 && panel.log.ready
                        text: words.text("ui-log-empty")
                        color: Theme.hintText
                    }
                }
                // The scroll bar: the thumb at the top row's byte offset over the file's length, dragged to read the window there.
                Rectangle {
                    id: track
                    Layout.fillHeight: true
                    Layout.preferredWidth: 10
                    color: Theme.paletteMid
                    readonly property real topFraction: panel.log.fileLength > 0 ? Math.min(1, Math.max(0, panel.topOffset() / panel.log.fileLength)) : 0
                    Rectangle {
                        id: thumb
                        width: track.width
                        height: 28
                        y: track.topFraction * (track.height - thumb.height)
                        color: dragArea.pressed ? Theme.scrollbarPressed : Theme.scrollbarIdle
                    }
                    MouseArea {
                        id: dragArea
                        anchors.fill: parent
                        onPressed: mouse => panel.dragTo(mouse.y)
                        onPositionChanged: mouse => {
                            if (pressed)
                                panel.dragTo(mouse.y);
                        }
                    }
                }
            }
            // The row clicked, whole: its message and its detail (a backtrace), selectable to copy.
            ScrollView {
                Layout.fillWidth: true
                // At most 160 px, and at most 22% of the panel's height.
                Layout.preferredHeight: Math.min(160, Math.round(pane.height * 0.22))
                visible: panel.log.selectedOffset >= 0
                KeyTextArea {
                    text: panel.log.selectedText
                    textFormat: TextEdit.PlainText
                    readOnly: true
                    wrapMode: TextEdit.Wrap
                    activeFocusOnTab: false
                }
            }
            RowLayout {
                Layout.fillWidth: true
                // The window is a byte range of the file, so its position is approximate; without a session record, times are UTC.
                Label {
                    objectName: "logApproximate"
                    text: words.text("ui-log-approximate")
                    color: Theme.hintText
                }
                Label {
                    visible: !panel.log.hasZone
                    text: words.text("ui-log-times-utc")
                    color: Theme.hintText
                }
                Item {
                    Layout.fillWidth: true
                }
            }
        }
    }
}
