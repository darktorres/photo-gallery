// GalleryGrid's volume note: the one tooltip for the grid's marks. The note holds the drive's label as the user typed it, so the
// tooltip is plain text: a `<b>` in a label shows as typed, not as bold. The grid's model is a stub with no rows, so the test
// calls the grid's showVolumeNote, the call a cell's hover makes. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.view

TestCase {
    id: tc
    name: "GalleryGrid"
    // Items created under a non-visible TestCase are not visible (see tst_wheellistview).
    visible: true
    when: windowShown
    width: 400
    height: 300

    GalleryModel {
        id: galleryStub
    }

    Component {
        id: gridC
        GalleryGrid {
            width: 400
            height: 300
            gallery: galleryStub
            current: -1
            showBorders: false
            keysOn: true
            noFolders: false
            filtering: false
            importing: false
            hidden: 0
        }
    }

    // A row's values, as the gallery's roles give them: 60 px high, with two items and their thumbnails.
    Component {
        id: rowC
        QtObject {
            property int first: 0
            property int count: 2
            property list<real> ids: [first, first + 1]
            property list<string> thumbUrls: ["image://thumb/turns" + first + "/60", "image://thumb/turns" + (first + 1) + "/60"]
            property list<string> thumbhashUrls: ["", ""]
            property list<string> badges: ["", ""]
            property list<int> ratings: [0, 0]
            property list<int> verdicts: [0, 0]
            property list<bool> fixes: [false, false]
            property list<string> spokenNames: ["", ""]
            property list<bool> bordersMarked: [false, false]
            property list<bool> animated: [false, false]
            property list<int> playerTurns: [0, 0]
            property list<bool> playerMirrored: [false, false]
            property list<int> volumeIds: [0, 0]
            property list<real> imageAspects: [1, 1]
            property list<real> aspects: [1, 1]
            property list<real> contentX: [0, 0]
            property list<real> contentY: [0, 0]
            property list<real> contentWidth: [1, 1]
            property list<real> contentHeight: [1, 1]
            property real rowHeight: 60
        }
    }

    // The rows load from the top, each once the one above it has its pictures. Rows whose pictures are at hand pass the turn on
    // at once: down a tall view of small rows that is a long chain, which must not run as bindings inside each other (Qt cuts
    // those short, with a warning, and they ran out of stack).
    function test_the_turn_to_load_goes_down_a_tall_view() {
        failOnWarning(/Binding loop|call stack/);
        const grid = createTemporaryObject(gridC, tc, {
            height: 2160
        });
        verify(grid !== null);
        const view = Array.from(grid.children).find(child => child.positionViewAtIndex !== undefined);
        verify(view !== undefined);
        const rows = Array.from({
            length: 200
        }, (_, i) => createTemporaryObject(rowC, tc, {
                first: i * 2
            }));
        const made = () => Array.from(view.contentItem.children).filter(r => r.loadStarted !== undefined && !r.pooled && r.index >= 0).sort((a, b) => a.index - b.index);
        view.model = rows;
        view.forceLayout();
        verify(made().length >= 30, "the view made its rows");
        compare(made().filter(r => r.loadStarted).length, 1, "only the first row has its turn at first");
        for (let step = 0; step < 4; step++) {
            tryVerify(() => made().every(r => r.loadStarted && !r.pendingLoad), 5000, "step " + step + ": every row has its pictures");
            // The list given again, with a new picture in the first row only: the rows under it have theirs at hand, and wait
            // for that one.
            rows[0].thumbUrls = ["image://thumb/new" + step + "/60", "image://thumb/turns1/60"];
            view.model = [];
            view.model = rows;
            view.forceLayout();
            compare(made().filter(r => r.loadStarted).length, 1, "step " + step + ": the rows wait for the first one");
        }
    }

    // The same text read two ways, to tell the tooltip's reading from a bold one: the widths differ when the markup is read.
    Component {
        id: refC
        Text {
            font.pixelSize: 12
        }
    }

    function test_the_volume_note_is_plain_text() {
        const grid = createTemporaryObject(gridC, tc);
        verify(grid !== null);
        const tip = findChild(grid, "volumeTip");
        const tipText = findChild(grid, "volumeTipText");
        verify(tip !== null && tipText !== null);
        compare(tip.visible, false);
        const note = "<b>Photos</b> (D:) isn't connected";
        grid.showVolumeNote(7, note, 20, 20);
        compare(tip.visible, true);
        compare(grid.volumeNoteShown, 7);
        compare(tipText.textFormat, Text.PlainText);
        compare(tipText.text, note);
        // The markup is shown as typed: the tooltip is as wide as the plain reading, not the rich one.
        const plain = createTemporaryObject(refC, tc, {
            textFormat: Text.PlainText,
            text: note
        });
        const rich = createTemporaryObject(refC, tc, {
            textFormat: Text.RichText,
            text: note
        });
        verify(plain !== null && rich !== null);
        verify(plain.implicitWidth !== rich.implicitWidth, "the two readings differ, so the width tells them apart");
        compare(tipText.implicitWidth, plain.implicitWidth);
    }

    // The empty-library message wraps inside a narrow grid. The grid keeps at least 280 px in the window; this one is 60 px, and
    // the test's words are their ids (no translation), so the text is 52 px and the grid's margins make it wrap.
    function test_the_empty_message_wraps_inside_a_narrow_grid() {
        const grid = createTemporaryObject(gridC, tc, {
            width: 60,
            noFolders: true
        });
        verify(grid !== null);
        const label = findChild(grid, "emptyLabel");
        verify(label !== null);
        tryVerify(() => label.visible);
        verify(label.width <= grid.width - 32, "the message leaves a margin each side: " + label.width);
        tryVerify(() => label.lineCount >= 2, 2000, "the message wraps onto two lines: width " + label.width + ", lines " + label.lineCount);
    }

    // An empty grid says what it waits for while a sorted list is read, and says nothing of any other read.
    function test_an_empty_grid_says_a_sorted_list_is_being_read() {
        const model = sortedStub;
        const grid = createTemporaryObject(gridC, tc, {
            gallery: model
        });
        verify(grid !== null);
        const label = findChild(grid, "emptyLabel");
        tryVerify(() => label.visible);
        model.loading = true;
        model.listReplacing = true;
        model.listProgress = 40;
        compare(label.visible, false, "a list by name shows as soon as it starts");
        model.listSorting = true;
        compare(label.visible, true);
        compare(label.text, "ui-reading-to-sort:40");
        // The list before it could not be read: this one is another.
        model.listingFailed = true;
        compare(label.text, "ui-reading-to-sort:40");
        compare(label.color, Theme.hintText);
        model.listReplacing = false;
        model.loading = false;
        compare(label.text, "ui-listing-failed");
        compare(label.color, Theme.dangerText);
    }
    GalleryModel {
        id: sortedStub
    }

    // An empty library offers the folder picker, and the button asks for it.
    function test_an_empty_library_offers_add_folder() {
        const grid = createTemporaryObject(gridC, tc, {
            noFolders: true
        });
        verify(grid !== null);
        const button = findChild(grid, "emptyAddFolder");
        verify(button !== null);
        tryVerify(() => button.visible);
        const spy = createTemporaryObject(addFolderSpyC, tc, {
            target: grid
        });
        verify(spy !== null);
        mouseClick(button);
        compare(spy.count, 1);
    }

    // Counts the grid's addFolderRequested signal.
    Component {
        id: addFolderSpyC
        SignalSpy {
            signalName: "addFolderRequested"
        }
    }

    // A mark's tooltip is withdrawn by its own cell's leaving, and not by another's.
    function test_the_volume_note_is_withdrawn_for_its_own_cell_only() {
        const grid = createTemporaryObject(gridC, tc);
        verify(grid !== null);
        grid.showVolumeNote(7, "Archive is locked or unreadable", 20, 20);
        grid.hideVolumeNote(3);
        compare(grid.volumeNoteShown, 7);
        grid.hideVolumeNote(7);
        compare(grid.volumeNoteShown, -1);
        compare(findChild(grid, "volumeTip").visible, false);
    }

    // A click on the scroll bar's track, outside the handle, takes the view to where it was clicked (Qt's ScrollBar puts the
    // handle's middle there), from wherever the view was, and a drag of the handle moves the view with it. The bar once
    // followed the view through a Binding that held only while the bar was not pressed: a press gave the position back its
    // value from before the Binding (0), and the view went to the top. The bar is the view's own now, in its lane beside the
    // view, out of the rows.
    function test_a_click_on_the_scroll_bars_track_goes_where_it_was_clicked() {
        const grid = createTemporaryObject(gridC, tc, {
            height: 600
        });
        verify(grid !== null);
        const view = Array.from(grid.children).find(child => child.positionViewAtIndex !== undefined);
        const bar = findChild(grid, "gridBar");
        verify(view !== undefined && bar !== null);
        compare(bar.parent, grid, "the bar is out of the view's clip");
        verify(bar.x >= view.x + view.width && bar.x + bar.width <= grid.width, "the bar is in its lane: " + bar.x + ", the view ends at " + (view.x + view.width));
        compare(bar.y, view.y);
        compare(bar.height, view.height);
        // No pictures: the thumbnails stay out of the image cache the other tests' rows load from.
        const rows = Array.from({
            length: 3000
        }, (_, i) => createTemporaryObject(rowC, tc, {
                first: i * 2,
                thumbUrls: ["", ""]
            }));
        view.model = rows;
        view.forceLayout();
        grid.positionAt(1500, ListView.Beginning);
        waitForRendering(view);
        verify(bar.position > 0.4 && bar.position < 0.6, "the view is in the middle: " + bar.position);
        mouseClick(bar, bar.width / 2, bar.height * 0.9);
        tryVerify(() => !bar.pressed);
        verify(bar.position > 0.8, "the view went to the click, near the end: " + bar.position);
        const top = view.indexAt(10, view.contentY + 10);
        verify(top > 2400, "the row at the view's top: " + top);
        // The handle dragged up by half the track: the view goes up by about half the list.
        const handleY = (bar.visualPosition + bar.visualSize / 2) * bar.height;
        mousePress(bar, bar.width / 2, handleY);
        mouseMove(bar, bar.width / 2, handleY - bar.height / 4);
        mouseMove(bar, bar.width / 2, handleY - bar.height / 2);
        mouseRelease(bar, bar.width / 2, handleY - bar.height / 2);
        verify(bar.position > 0.3 && bar.position < 0.5, "the drag took the view up by half: " + bar.position);
        const dragged = view.indexAt(10, view.contentY + 10);
        verify(dragged > 900 && dragged < 1500, "the row at the view's top after the drag: " + dragged);
    }
}
