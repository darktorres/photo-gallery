// Empty similar-search model for page-level QML tests.
import QtQuick

ListModel {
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

    function downloadPicked() {}
    function markUnavailable(index) {}
    function pickTo(index) {}
    function searchCommandLine() {}
    function searchFile(fileId) {}
    function setPicked(index, picked) {}
    function showFailure(message) {}
    function stepPreview(direction) {}
    function togglePick(index) {}
}
