// GridCell's drive mark: a cloud with a slash for a file whose drive isn't connected. The cell reads its drive's state and note from
// the legend by its volume id (an id the legend does not hold, or no legend, reads online). The mark shows at 48 px wide and
// more, in the bottom-right corner; the badges leave room for it; the note is the cell's accessible description and what the
// grid's tooltip shows; the failed mark waits for the drive, and a failed thumbnail is asked again at once when the drive is
// back. Run by `just qmltest`.
import QtQuick
import QtTest
import pg.gallery
import pg.gallery.view

TestCase {
    id: tc
    name: "GridCellVolume"
    // Items created under a non-visible TestCase are not visible (see tst_wheellistview).
    visible: true
    when: windowShown
    width: 300
    height: 200

    // A signal spy, made per test by its target and signal name.
    Component {
        id: spyC
        SignalSpy {}
    }

    function spyOn(target, signalName) {
        const spy = createTemporaryObject(spyC, tc, {
            target: target,
            signalName: signalName
        });
        verify(spy !== null);
        return spy;
    }

    // The legend: volume 2 is offline, volume 1 is online (an empty note), and volume 3 is unavailable.
    Component {
        id: cellC
        GridCell {
            item: 7
            itemVolumeId: 2
            volumeStates: [0, 0, 1, 2]
            volumeNotes: ["", "", "Photos (D:) isn't connected", "Archive is locked or unreadable"]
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
            itemThumbhashUrl: "image://thumbhash/volume"
            itemThumbUrl: "image://thumb/volume/100"
            showBorders: false
            keysOn: true
            current: -1
        }
    }

    function test_a_file_on_an_offline_drive_shows_the_mark() {
        const cell = createTemporaryObject(cellC, tc);
        verify(cell !== null);
        compare(cell.volumeState, 1);
        const mark = findChild(cell, "volumeMark");
        verify(mark.active, "the mark is made");
        // The mark is loaded asynchronously: its picture is there once the loader is ready.
        tryCompare(mark, "status", Loader.Ready);
        const picture = findChild(mark.item, "volumeOfflinePicture");
        verify(picture !== null);
        // The cloud decodes: a blank picture here means the SVG plugin is missing from the Qt kit.
        tryCompare(picture, "status", Image.Ready);
        compare(picture.sourceSize.width, 22);
        compare(picture.sourceSize.height, 22);
    }

    // The picture's sourceSize is in logical pixels: at any pixel ratio (QT_SCALE_FACTOR=2 runs this too) the picture lays out at 22
    // logical px, and its painted size is its implicit size. The mark does not multiply the size by Screen.devicePixelRatio: Qt
    // loads an SVG for the window's ratio itself (QQuickImageBase::devicePixelRatioForLoading), so a multiplied size would load twice.
    function test_the_mark_picture_is_22_logical_px_at_any_pixel_ratio() {
        const cell = createTemporaryObject(cellC, tc);
        verify(cell !== null);
        const loader = findChild(cell, "volumeMark");
        tryCompare(loader, "status", Loader.Ready);
        const picture = findChild(loader.item, "volumeOfflinePicture");
        verify(picture !== null);
        tryCompare(picture, "status", Image.Ready);
        compare(picture.sourceSize.width, 22);
        compare(picture.implicitWidth, 22);
        compare(picture.paintedWidth, 22);
        compare(picture.paintedWidth, picture.implicitWidth);
    }

    function test_a_file_on_an_online_drive_shows_no_mark() {
        const cell = createTemporaryObject(cellC, tc, {
            itemVolumeId: 1
        });
        verify(cell !== null);
        compare(cell.volumeState, 0);
        compare(findChild(cell, "volumeMark").active, false);
        compare(cell.markSpace, 0);
    }

    // A cell under 48 px wide has no mark (it is too small for one), and a cell of 48 px or more has it.
    function test_the_mark_is_hidden_under_48_wide() {
        const small = createTemporaryObject(cellC, tc, {
            rowHeight: 40
        });
        verify(small !== null);
        compare(small.width, 40);
        compare(findChild(small, "volumeMark").active, false);
        const large = createTemporaryObject(cellC, tc, {
            rowHeight: 48
        });
        verify(large !== null);
        compare(large.width, 48);
        compare(findChild(large, "volumeMark").active, true);
    }

    // The badges' row gives the mark's room while it shows: the mark is 26 px wide and 4 px from the edge.
    function test_the_badges_leave_room_for_the_mark() {
        const cell = createTemporaryObject(cellC, tc);
        verify(cell !== null);
        compare(cell.markSpace, 30);
        const mark = findChild(cell, "volumeMark");
        compare(mark.x + mark.width, cell.width - 4, "the mark sits 4 px in from the right");
        compare(mark.y + mark.height, cell.height - 4, "and 4 px up from the bottom");
    }

    // The bottom-left badges' row stops before the mark while the drive is away: at 60 px the row ends at 26 and the mark starts at
    // 30, so a rating, a verdict and a fix mark cannot run under it. With the drive online the row takes the cell's full width.
    function test_the_badges_row_stops_before_the_mark() {
        const cell = createTemporaryObject(cellC, tc, {
            rowHeight: 60,
            itemRating: 5,
            itemVerdict: 1,
            itemFix: true
        });
        verify(cell !== null);
        compare(cell.width, 60);
        const badges = findChild(cell, "badges");
        verify(badges !== null);
        const mark = findChild(cell, "volumeMark");
        compare(badges.width, cell.width - 8 - cell.markSpace);
        verify(badges.x + badges.width <= mark.x, "the badges end at " + (badges.x + badges.width) + ", the mark starts at " + mark.x);
        compare(badges.clip, true);
        const online = createTemporaryObject(cellC, tc, {
            rowHeight: 60,
            itemVolumeId: 1,
            itemRating: 5,
            itemVerdict: 1,
            itemFix: true
        });
        verify(online !== null);
        compare(findChild(online, "badges").width, 52);
    }

    // A drive id the legend does not hold reads online: the first paint has no legend, and a stale id is no error.
    function test_an_unknown_drive_reads_online() {
        const unknownId = createTemporaryObject(cellC, tc, {
            itemVolumeId: 9
        });
        verify(unknownId !== null);
        compare(unknownId.volumeState, 0);
        compare(unknownId.volumeNote, "");
        const noLegend = createTemporaryObject(cellC, tc, {
            volumeStates: []
        });
        verify(noLegend !== null);
        compare(noLegend.volumeState, 0);
        compare(findChild(noLegend, "volumeMark").active, false);
    }

    // The note is the cell's accessible description while its drive is away; none while it is online.
    function test_the_note_is_the_accessible_description() {
        const cell = createTemporaryObject(cellC, tc);
        verify(cell !== null);
        compare(cell.Accessible.description, "Photos (D:) isn't connected");
        compare(cell.Accessible.role, Accessible.ListItem);
        const online = createTemporaryObject(cellC, tc, {
            itemVolumeId: 1
        });
        verify(online !== null);
        compare(online.Accessible.description, "");
    }

    // A failed thumbnail of a file on an offline drive is not asked again while the drive is away: the failed mark is hidden (the
    // file isn't broken, it is away), and the retry timer would ask every 1 to 15 s and log each time.
    function test_a_failed_thumbnail_is_not_asked_again_while_its_drive_is_away() {
        // The broken URL is one the host's provider answers with no image: its warning is what the test is about.
        ignoreWarning(/Failed to get image from provider/);
        const cell = createTemporaryObject(cellC, tc, {
            itemThumbUrl: "image://thumb/broken/100"
        });
        verify(cell !== null);
        const thumb = findChild(cell, "thumb");
        tryCompare(thumb, "status", Image.Error);
        compare(findChild(cell, "failed").visible, false);
        const statuses = spyOn(thumb, "statusChanged");
        wait(2500);
        compare(statuses.count, 0, "no ask while the drive is away");
    }

    // The drive is back: the failed thumbnail is asked for at once, and the failed mark shows if it still fails.
    function test_a_failed_thumbnail_is_asked_again_when_its_drive_is_back() {
        // The broken URL is one the host's provider answers with no image: its warning is what the test is about. It is asked
        // twice (the first time, then again once the drive is back), and each ignoreWarning covers one of them.
        ignoreWarning(/Failed to get image from provider/);
        ignoreWarning(/Failed to get image from provider/);
        const cell = createTemporaryObject(cellC, tc, {
            itemThumbUrl: "image://thumb/broken/100"
        });
        verify(cell !== null);
        const thumb = findChild(cell, "thumb");
        tryCompare(thumb, "status", Image.Error);
        const statuses = spyOn(thumb, "statusChanged");
        cell.volumeStates = [0, 0, 0, 2];
        tryVerify(() => statuses.count > 0, 5000, "the thumbnail is asked again");
        tryCompare(thumb, "status", Image.Error);
        tryCompare(findChild(cell, "failed"), "visible", true);
    }

    // The drives are not read yet (the app's first moments): the cell says nothing of its drive and nothing of a thumbnail that
    // failed meanwhile, and asks for it again once they are read.
    function test_a_drive_not_read_yet_says_nothing_and_asks_again_once_it_is() {
        // The broken URL is one the host's provider answers with no image: its warning is what the test is about. It is asked
        // twice (while the drive is not read, then once it is), and each ignoreWarning covers one of them.
        ignoreWarning(/Failed to get image from provider/);
        ignoreWarning(/Failed to get image from provider/);
        const cell = createTemporaryObject(cellC, tc, {
            volumeStates: [3, 3, 3, 3],
            volumeNotes: ["", "", "", ""],
            itemThumbUrl: "image://thumb/broken/100"
        });
        verify(cell !== null);
        const thumb = findChild(cell, "thumb");
        tryCompare(thumb, "status", Image.Error);
        compare(findChild(cell, "volumeMark").active, false);
        compare(findChild(cell, "failed").visible, false);
        compare(cell.Accessible.description, "");
        const statuses = spyOn(thumb, "statusChanged");
        wait(1500);
        compare(statuses.count, 0, "no ask while the drives are unread");
        cell.volumeStates = [0, 0, 0, 2];
        tryVerify(() => statuses.count > 0, 5000, "the thumbnail is asked again");
        // The second ask fails too: wait for that, so its warning is in this test (each ignoreWarning covers one of the two).
        tryCompare(thumb, "status", Image.Error);
    }

    // Hovering the mark reports its note and the file, once; leaving it withdraws the report.
    function test_hovering_the_mark_reports_its_note() {
        const cell = createTemporaryObject(cellC, tc);
        verify(cell !== null);
        const mark = findChild(cell, "volumeMark");
        const hovered = spyOn(cell, "volumeHovered");
        const left = spyOn(cell, "volumeLeft");
        mouseMove(cell, mark.x + mark.width / 2, mark.y + mark.height / 2);
        tryCompare(hovered, "count", 1);
        compare(hovered.signalArguments[0][0], 7);
        compare(hovered.signalArguments[0][1], "Photos (D:) isn't connected");
        mouseMove(cell, 2, 2);
        tryCompare(left, "count", 1);
        compare(left.signalArguments[0][0], 7);
    }
}
