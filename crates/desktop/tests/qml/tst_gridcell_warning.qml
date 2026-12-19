// GridCell's error mark: a thumbnail that won't load shows one in its place, and a loaded thumbnail does not. The
// broken URL is one the test host's stub provider answers with no image (tests/qml_host/main.cpp). Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.view

TestCase {
    id: tc
    name: "GridCellWarning"
    // Items created under a non-visible TestCase are not visible (see tst_wheellistview).
    visible: true
    when: windowShown
    width: 200
    height: 100

    Component {
        id: cellC
        GridCell {
            item: 0
            itemVolumeId: 0
            volumeStates: []
            volumeNotes: []
            itemBadge: ""
            itemRating: 0
            itemVerdict: 0
            itemFix: false
            itemSpokenName: ""
            itemBordersMarked: false
            itemImageAspect: 1
            itemAspect: 1
            itemContentX: 0
            itemContentY: 0
            itemContentWidth: 0
            itemContentHeight: 0
            rowHeight: 100
            itemFileId: 0
            itemAnimated: false
            itemPlayerTurns: 0
            itemPlayerMirrored: false
            itemPlays: false
            itemThumbhashUrl: "image://thumbhash/warning"
            showBorders: false
            keysOn: true
            current: -1
        }
    }

    function test_a_failed_thumbnail_shows_the_warning() {
        // The broken URL is one the host's provider answers with no image: its warning is what the test is about.
        ignoreWarning(/Failed to get image from provider/);
        const cell = createTemporaryObject(cellC, tc, {
            itemThumbUrl: "image://thumb/broken/100"
        });
        verify(cell !== null);
        const thumb = findChild(cell, "thumb");
        tryCompare(thumb, "status", Image.Error);
        compare(findChild(cell, "failed").visible, true);
    }

    function test_a_loaded_thumbnail_shows_no_warning() {
        const cell = createTemporaryObject(cellC, tc, {
            itemThumbUrl: "image://thumb/warning/100"
        });
        verify(cell !== null);
        const thumb = findChild(cell, "thumb");
        tryCompare(thumb, "status", Image.Ready);
        compare(findChild(cell, "failed").visible, false);
    }
}
