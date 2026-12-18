// Empty folder tree for page-level QML tests.
import QtQuick

ListModel {
    property bool failed: false
    signal loaded(bool failed)
    signal treePlaced(int row, bool reveal)
    function reload() {}
    function toggle(row) {}
    function treeLoaded() {}
    function revealTree() {}
    function revealListing(first) { return -1; }
    function listedKnown() { return false; }
    function currentRowOf(row) { return -1; }
    function pinnedRows(row) { return []; }
    function pinnedNames(row) { return []; }
}
