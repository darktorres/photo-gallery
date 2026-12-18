// Default filter state for page-level QML tests.
import QtQuick

QtObject {
    enum ListFacetKind { Types, Shapes, Status, Borders, Ratings, Verdicts, Exts }
    property int active: 0
    property string name: ""
    property int duplicatesIndex: -1
    property int borderMarkedIndex: -1
    property int fixIndex: -1
    property int total: 0
    property int matching: 0
    property bool countsPending: false
    property bool countsFailed: false
    signal edited
    function toggle(facet, key) {}
}
