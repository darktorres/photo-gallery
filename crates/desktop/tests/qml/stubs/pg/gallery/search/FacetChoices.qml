// Empty facet choices for page-level QML tests.
import QtQuick

ListModel {
    enum ChoiceFacet { Types, Shapes, Status, Borders, Ratings, Verdicts, Exts }
    property int facet: 0
    function refresh() {}
}
