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
            noFolders: false
            filtering: false
            importing: false
            hidden: 0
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
}
