// Default filter state for the QML tests of the page and the filter panel. Which facets filter is `activeFacets` (a test sets it);
// the calls the panel makes are recorded in `calls` ("toggle 0 image", "clear 5", ...), in order.
import QtQuick

QtObject {
    enum ListFacetKind {
        Types,
        Shapes,
        Status,
        Borders,
        Ratings,
        Verdicts,
        Exts
    }
    property string name: ""
    property int duplicatesIndex: -1
    property int borderMarkedIndex: -1
    property int fixIndex: -1
    property int total: 0
    property int matching: 0
    property bool countsPending: false
    property bool countsFailed: false
    property string description: ""
    property var activeFacets: []
    // How many facets filter: the count of the facets set.
    readonly property int active: activeFacets.length
    property var calls: []
    // The kind of each QueryFacet, by index: 0 list, 1 one of three, 2 range, 3 dates, 4 text, 5 flag (filters.rs panel_kind).
    readonly property var kinds: [0, 0, 0, 0, 5, 2, 2, 0, 3, 3, 2, 1, 0, 0, 1, 1, 4]

    signal edited
    signal loaded
    signal counted

    function facetCount(): int {
        return kinds.length;
    }
    function facetKind(index: int): int {
        return kinds[index];
    }
    function facetActive(index: int): bool {
        return activeFacets.indexOf(index) >= 0;
    }
    function facetSummary(index: int): string {
        return facetActive(index) ? "kept " + index : "";
    }
    function clearFacet(index: int): void {
        calls.push("clear " + index);
        activeFacets = activeFacets.filter(f => f !== index);
        edited();
    }
    function clear(): void {
        calls.push("clearAll");
        activeFacets = [];
        edited();
    }
    function reload(): void {
        loaded();
    }
    function setBarOpen(open: bool): void {
    }
    function countIfNeeded(): void {
    }
    function toggle(facet: int, key: string): void {
        calls.push("toggle " + facet + " " + key);
        edited();
    }
    function editName(text: string): void {
        calls.push("name " + text);
        name = text;
        edited();
    }
    function bound(field: int, end: int): string {
        return "";
    }
    function setBound(field: int, end: int, text: string): void {
        calls.push("bound " + field + " " + end + " " + text);
    }
    function boundValid(field: int, text: string): bool {
        return text.indexOf("bad") < 0;
    }
    // As the Rust object folds and matches a search (filters.rs: fold_text, contains_folded).
    function folded(text: string): string {
        return text.trim().toLowerCase();
    }
    function textMatches(text: string, wanted: string): bool {
        return text.toLowerCase().includes(wanted);
    }
    function chooseDuplicates(index: int): void {
        calls.push("duplicates " + index);
        duplicatesIndex = index;
        edited();
    }
    function chooseBorderMarked(index: int): void {
        calls.push("review " + index);
        borderMarkedIndex = index;
        edited();
    }
    function chooseFix(index: int): void {
        calls.push("fix " + index);
        fixIndex = index;
        edited();
    }
}
