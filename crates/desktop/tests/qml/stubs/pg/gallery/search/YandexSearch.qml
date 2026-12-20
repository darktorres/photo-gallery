// The similar search for the QML tests: its rows are the results (other sizes first, then similar images), with the roles the
// tiles read. A test adds rows with `addResult`, which lays them out two to a row in each group, as the layout gives them;
// `neighbor` takes the keys' steps on that layout, as YandexSearch.neighbor does for it. The picks and the marks are recorded
// in `calls` (a test checks them); markUnavailable takes the row away and updates the group's count.
import QtQuick

ListModel {
    id: stub
    property int layoutWidth: 0
    property bool busy: false
    property int otherCount: 0
    property int otherHeight: 0
    property int otherPicked: 0
    property int pickedCount: 0
    property string previewAnimationUrl: ""
    property int previewHeight: 0
    property int previewItem: -1
    property bool previewMirrored: false
    property string previewNextUrl: ""
    property int previewPicked: 0
    property string previewPrevUrl: ""
    property int previewTurns: 0
    property string previewUrl: ""
    property int previewWidth: 0
    property string searchPageUrl: ""
    property int similarCount: 0
    property int similarHeight: 0
    property int similarPicked: 0
    property string status: ""
    // What the panel asked for, in order: "pick 3", "pickTo 4", "mark 2", "preview 1".
    property var calls: []

    // A result: `other` for the other sizes' group. Its frame: two to a row, 100 apart, 90 square, from its group's top.
    function addResult(other) {
        const in_group = other ? otherCount : similarCount;
        const x = (in_group % 2) * 100;
        const y = Math.floor(in_group / 2) * 100;
        const index = other ? otherCount : otherCount + similarCount;
        insert(index, {
            isOther: other,
            picked: false,
            thumb: "",
            imageWidth: 0,
            imageHeight: 0,
            frameX: x,
            frameY: y,
            frameWidth: 90,
            frameHeight: 90,
            animationUrl: "",
            mirrored: false,
            turns: 0
        });
        if (other)
            otherCount++;
        else
            similarCount++;
    }

    // The next result for a step (0 left, 1 right, 2 up, 3 down), or -1: the layout of `addResult`, the similar images lying
    // `secondTop` below the other sizes.
    function neighbor(item, step, secondTop) {
        const total = otherCount + similarCount;
        if (item < 0 || item >= total)
            return -1;
        if (step === 0)
            return item > 0 ? item - 1 : -1;
        if (step === 1)
            return item + 1 < total ? item + 1 : -1;
        const first = item < otherCount ? 0 : otherCount;
        const size = item < otherCount ? otherCount : similarCount;
        const col = (item - first) % 2;
        const row = Math.floor((item - first) / 2);
        if (step === 2) {
            if (row > 0)
                return first + (row - 1) * 2 + col;
            if (first === 0)
                return -1;
            // The similar images' first row: the other sizes' last row, in the same column.
            let last = -1;
            for (let i = 0; i < otherCount; i++) {
                if (i % 2 === col)
                    last = i;
            }
            return last;
        }
        // Down: the next row of the group, or from the other sizes' last row, the similar images' first row.
        if (first + (row + 1) * 2 + col < first + size)
            return first + (row + 1) * 2 + col;
        if (first === 0) {
            const target = otherCount + col;
            return target < total ? target : -1;
        }
        return -1;
    }

    function downloadPicked() {
    }
    function searchCommandLine() {
    }
    function searchFile(fileId) {
    }
    function showFailure(message) {
    }
    function stepPreview(direction) {
    }
    function setPicked(index, picked) {
    }

    function togglePick(index) {
        calls.push("pick " + index);
    }

    function pickTo(index) {
        calls.push("pickTo " + index);
    }

    // The result is taken off the grid: its row goes, and its group counts one less.
    function markUnavailable(index) {
        calls.push("mark " + index);
        const other = index < otherCount;
        remove(index);
        if (other)
            otherCount--;
        else
            similarCount--;
    }
}
