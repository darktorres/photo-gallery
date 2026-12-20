// Facet choices for the QML tests: the rows of a list, which a test adds with `append` (the roles key, label, count, chosen,
// pending, failed). The rows are read by position as the Rust model reads them (size, labelAt, countAt, largest).
import QtQuick

ListModel {
    enum ChoiceFacet {
        Types,
        Shapes,
        Status,
        Borders,
        Ratings,
        Verdicts,
        Exts
    }
    property int facet: 0
    function refresh(): void {
    }
    function size(): int {
        return count;
    }
    function labelAt(row: int): string {
        return row >= 0 && row < count ? get(row).label : "";
    }
    function countAt(row: int): int {
        return row >= 0 && row < count ? get(row).count : 0;
    }
    function largest(): int {
        let most = 0;
        for (let i = 0; i < count; i++)
            most = Math.max(most, get(i).count);
        return most;
    }
}
