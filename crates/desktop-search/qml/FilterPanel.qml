// The filter panel, at the right of the grid: a header (the style switch and Clear all), the rejected line while it is on, the
// chosen style's controls, and the crop buttons below. It owns the query's Filters object, the seven FacetChoices of the list
// facets, and the facets' states; the styles see the query only through this panel's functions, by QueryFacet index
// (pg_model::query::QueryFacet::ALL). Every change asks the states and the choices again (refreshFacets): the choices refresh
// in place, so a control with the keys is not destroyed by a count.
//
// The window sees the panel only through its properties, signals and functions. The QML compiler compiles a call into a Rust
// object (or a function) to C++ only where the object is named by its id, in the file that makes it: so the styles and the
// editors are in this file, and reach the panel and each other by their ids.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import pg.gallery
import pg.gallery.search

Pane {
    id: panelRoot
    Words {
        id: words
    }

    // How many facets filter, how many files the folder has unfiltered, and what the query keeps in one line.
    final readonly property int active: filters.active
    final readonly property int total: filters.total
    // The folder's counts for what is shown are not in yet (Filters.countsPending): the choices show a pending mark, not a 0.
    final readonly property bool countsPending: filters.countsPending
    // The folder's counts could not be read (Filters.countsFailed): the choices show a failed mark, not a count.
    final readonly property bool countsFailed: filters.countsFailed
    final readonly property string description: filters.description
    // The name the query keeps (trimmed): read again when the query is reloaded, not bound, as a typed space must stay.
    final readonly property string queryName: filters.name

    // The user changed the query.
    signal edited
    // Listed files with borders to crop off (GalleryModel.croppable), and the user asking to save them cropped.
    final property int croppable: 0
    // The list shown is the one asked for, to its end. Until then the crop buttons are off: they act on the files listed.
    final property bool listWhole: true
    signal saveCropsRequested
    // Border detection is on: the borders controls act only then. Used while it is off, they say so (bordersBlocked), and the
    // crop and cut buttons with nothing to cut say so too (nothingToCrop).
    final property bool bordersOn: true
    signal bordersBlocked
    signal nothingToCrop
    // The user asking to cut the borders off the listed originals (the window asks first: CutBordersDialog).
    signal cutBordersRequested
    // Duplicate detection is on: the duplicates choices that need it act only then, and are refused (duplicatesBlocked) while
    // it is off, as the review choices are while borders are.
    final property bool duplicatesOn: true
    signal duplicatesBlocked
    // A cut is under way (the library is busy): the cut button is off until it is done.
    final property bool busy: false
    // The style in use (an index into `styleNames`, the setting's filter_style), and the user's choice of another. The window
    // keeps the choice; the panel shows whichever style it names.
    final property int filterStyle: 0
    signal styleChosen(int index)
    // The query was loaded again (a saved view, the folder, a closed panel): the controls show it again.
    signal queryReloaded

    // The bar opened or closed (the window reports it). The model counts the choices while the panel is open.
    function setBarOpen(open: bool) {
        filters.setBarOpen(open);
    }
    // The choices are shown again (the listing changed): the model counts them when they are needed.
    function countIfNeeded() {
        filters.countIfNeeded();
    }
    // Clears every filter: the top bar's Clear filters, and the header's Clear all.
    function clearAll() {
        filters.clear();
    }
    // The listing's query changed outside the panel (a saved view was applied): the controls show it again.
    function reloadQuery() {
        filters.reload();
    }

    // The query's Filters object: the edits, the counts, the bounds and the name. Every edit and every load asks the facets
    // again, after the query is stored (Filters.setQuery stores it before `edited`). `filtersModel` is the same object, for the
    // tests that read what the panel asked of it.
    final readonly property var filtersModel: filters
    Filters {
        id: filters
        onEdited: {
            panelRoot.refreshFacets();
            panelRoot.edited();
        }
        onLoaded: {
            panelRoot.refreshFacets();
            panelRoot.queryReloaded();
        }
        onCounted: panelRoot.refreshFacets()
    }

    // The rows of each list facet (facet_choices.rs), one model each. A style reads them through `choicesOf`.
    FacetChoices {
        id: typeChoices
        facet: FacetChoices.Types
    }
    FacetChoices {
        id: ratingChoices
        facet: FacetChoices.Ratings
    }
    FacetChoices {
        id: verdictChoices
        facet: FacetChoices.Verdicts
    }
    FacetChoices {
        id: extChoices
        facet: FacetChoices.Exts
    }
    FacetChoices {
        id: shapeChoices
        facet: FacetChoices.Shapes
    }
    FacetChoices {
        id: statusChoices
        facet: FacetChoices.Status
    }
    FacetChoices {
        id: borderChoices
        facet: FacetChoices.Borders
    }

    // The facets in the panel's order, by QueryFacet index. The rejected flag is not one of them: its line is at the top.
    final readonly property list<int> order: [0, 2, 3, 1, 7, 5, 6, 10, 8, 9, 11, 12, 13, 14, 15, 16]
    final readonly property int rejectedFacet: 4
    // Bumped whenever the counts are read again: the count bars are scaled to the largest count again.
    final property int countsRevision: 0

    // Each facet's head, then its clear button, as rows of one list in `order` (`clear` tells them apart). The styles repeat over
    // it: a row is made once and kept, so a change to the query does not destroy the control that has the keys.
    property alias pairRows: pairs
    ListModel {
        id: pairs
        ListElement {
            facet: 0
            clear: false
        }
        ListElement {
            facet: 0
            clear: true
        }
        ListElement {
            facet: 2
            clear: false
        }
        ListElement {
            facet: 2
            clear: true
        }
        ListElement {
            facet: 3
            clear: false
        }
        ListElement {
            facet: 3
            clear: true
        }
        ListElement {
            facet: 1
            clear: false
        }
        ListElement {
            facet: 1
            clear: true
        }
        ListElement {
            facet: 7
            clear: false
        }
        ListElement {
            facet: 7
            clear: true
        }
        ListElement {
            facet: 5
            clear: false
        }
        ListElement {
            facet: 5
            clear: true
        }
        ListElement {
            facet: 6
            clear: false
        }
        ListElement {
            facet: 6
            clear: true
        }
        ListElement {
            facet: 10
            clear: false
        }
        ListElement {
            facet: 10
            clear: true
        }
        ListElement {
            facet: 8
            clear: false
        }
        ListElement {
            facet: 8
            clear: true
        }
        ListElement {
            facet: 9
            clear: false
        }
        ListElement {
            facet: 9
            clear: true
        }
        ListElement {
            facet: 11
            clear: false
        }
        ListElement {
            facet: 11
            clear: true
        }
        ListElement {
            facet: 12
            clear: false
        }
        ListElement {
            facet: 12
            clear: true
        }
        ListElement {
            facet: 13
            clear: false
        }
        ListElement {
            facet: 13
            clear: true
        }
        ListElement {
            facet: 14
            clear: false
        }
        ListElement {
            facet: 14
            clear: true
        }
        ListElement {
            facet: 15
            clear: false
        }
        ListElement {
            facet: 15
            clear: true
        }
        ListElement {
            facet: 16
            clear: false
        }
        ListElement {
            facet: 16
            clear: true
        }
    }

    // The choices of a list facet, by QueryFacet index: the panel's own calls into each FacetChoices. A binding does not follow a
    // model's call, so the counts that change are read through `countsRevision` (`largestOf`), and the rows that come and go
    // through the repeaters.
    function sizeOf(index: int): int {
        switch (index) {
        case 0:
            return typeChoices.size();
        case 1:
            return extChoices.size();
        case 2:
            return ratingChoices.size();
        case 3:
            return verdictChoices.size();
        case 7:
            return shapeChoices.size();
        case 12:
            return statusChoices.size();
        case 13:
            return borderChoices.size();
        }
        return 0;
    }
    function largestOf(index: int): int {
        switch (index) {
        case 0:
            return typeChoices.largest();
        case 1:
            return extChoices.largest();
        case 2:
            return ratingChoices.largest();
        case 3:
            return verdictChoices.largest();
        case 7:
            return shapeChoices.largest();
        case 12:
            return statusChoices.largest();
        case 13:
            return borderChoices.largest();
        }
        return 0;
    }
    function countAt(index: int, row: int): int {
        switch (index) {
        case 0:
            return typeChoices.countAt(row);
        case 1:
            return extChoices.countAt(row);
        case 2:
            return ratingChoices.countAt(row);
        case 3:
            return verdictChoices.countAt(row);
        case 7:
            return shapeChoices.countAt(row);
        case 12:
            return statusChoices.countAt(row);
        case 13:
            return borderChoices.countAt(row);
        }
        return 0;
    }
    function labelAt(index: int, row: int): string {
        switch (index) {
        case 0:
            return typeChoices.labelAt(row);
        case 1:
            return extChoices.labelAt(row);
        case 2:
            return ratingChoices.labelAt(row);
        case 3:
            return verdictChoices.labelAt(row);
        case 7:
            return shapeChoices.labelAt(row);
        case 12:
            return statusChoices.labelAt(row);
        case 13:
            return borderChoices.labelAt(row);
        }
        return "";
    }

    function refreshFacets(): void {
        typeChoices.refresh();
        ratingChoices.refresh();
        verdictChoices.refresh();
        extChoices.refresh();
        shapeChoices.refresh();
        statusChoices.refresh();
        borderChoices.refresh();
        panelRoot.countsRevision++;
    }

    // What a facet is, whether it filters, and what it keeps, asked of the query. Each reads the counts' revision, so a binding on
    // one is asked again when the counts change (refreshFacets bumps it).
    function kindOf(index: int): int {
        return panelRoot.countsRevision >= 0 && index >= 0 ? filters.facetKind(index) : -1;
    }
    function filtering(index: int): bool {
        return panelRoot.countsRevision >= 0 && index >= 0 && filters.facetActive(index);
    }
    function summaryOf(index: int): string {
        return panelRoot.countsRevision >= 0 && index >= 0 ? filters.facetSummary(index) : "";
    }

    // The search's text as the search matches it (trimmed, in lower case), and whether a text contains it (an empty one matches all).
    function foldedText(text: string): string {
        return filters.folded(text);
    }
    function textMatches(text: string, wanted: string): bool {
        return filters.textMatches(text, wanted);
    }

    // The words of a facet: its caption in the panel, and its clear button's name ("Clear Type").
    function captionOf(index: int): string {
        switch (index) {
        case 0:
            return words.text("ui-type");
        case 1:
            return words.text("ui-extension");
        case 2:
            return words.text("ui-rating");
        case 3:
            return words.text("ui-verdict");
        case 4:
            return words.text("ui-rejected-shown-too");
        case 5:
            return words.text("ui-size-mb");
        case 6:
            return words.text("ui-megapixels");
        case 7:
            return words.text("ui-shape");
        case 8:
            return words.text("ui-taken");
        case 9:
            return words.text("ui-modified");
        case 10:
            return words.text("ui-duration-s");
        case 11:
            return words.text("ui-duplicates");
        case 12:
            return words.text("ui-import");
        case 13:
            return words.text("ui-borders");
        case 14:
            return words.text("ui-review");
        case 15:
            return words.text("ui-fix");
        case 16:
            return words.text("ui-name");
        }
        return "";
    }
    function clearNameOf(index: int): string {
        return words.phrase("ui-clear-named", 0, panelRoot.captionOf(index), "");
    }

    // The rows of a list facet (its FacetChoices), by QueryFacet index; null for the others.
    function choicesOf(index: int): FacetChoices {
        switch (index) {
        case 0:
            return typeChoices;
        case 1:
            return extChoices;
        case 2:
            return ratingChoices;
        case 3:
            return verdictChoices;
        case 7:
            return shapeChoices;
        case 12:
            return statusChoices;
        case 13:
            return borderChoices;
        }
        return null;
    }

    // A choice of a list facet is toggled in its facet (Filters.toggle takes the ListFacetKind's value). The borders choices
    // are refused while border detection is off.
    function listKindOf(index: int): int {
        switch (index) {
        case 0:
            return Filters.Types;
        case 1:
            return Filters.Exts;
        case 2:
            return Filters.Ratings;
        case 3:
            return Filters.Verdicts;
        case 7:
            return Filters.Shapes;
        case 12:
            return Filters.Status;
        case 13:
            return Filters.Borders;
        }
        return -1;
    }
    function toggle(index: int, key: string): void {
        if (index === 13 && !panelRoot.bordersOn) {
            panelRoot.bordersBlocked();
            return;
        }
        filters.toggle(panelRoot.listKindOf(index), key);
    }

    // The one-of-three facets: duplicates, the review of borders, and the fix mark. Their boxes' choices, the choice in force,
    // and the choosing (false when it is refused: the box shows the choice in force again).
    final readonly property list<string> duplicateChoices: [words.text("ui-any"), words.text("ui-with-duplicates"), words.text("ui-without-duplicates")]
    final readonly property list<string> reviewChoices: [words.text("ui-any"), words.text("ui-not-marked"), words.text("ui-marked-not-a-border")]
    final readonly property list<string> fixChoices: [words.text("ui-any"), words.text("ui-needs-work"), words.text("ui-not-marked-for-work")]
    function oneOfChoices(index: int): list<string> {
        switch (index) {
        case 11:
            return panelRoot.duplicateChoices;
        case 14:
            return panelRoot.reviewChoices;
        case 15:
            return panelRoot.fixChoices;
        }
        return [];
    }
    function oneOfIndex(index: int): int {
        switch (index) {
        case 11:
            return filters.duplicatesIndex;
        case 14:
            return filters.borderMarkedIndex;
        case 15:
            return filters.fixIndex;
        }
        return -1;
    }
    function chooseOneOf(index: int, choice: int): bool {
        switch (index) {
        case 11:
            // "Any" needs no duplicates; the others are refused while detection is off.
            if (choice === 0 || panelRoot.duplicatesOn) {
                filters.chooseDuplicates(choice);
                return true;
            }
            panelRoot.duplicatesBlocked();
            return false;
        case 14:
            // Index 0 is "any", which needs no borders.
            if (choice === 0 || panelRoot.bordersOn) {
                filters.chooseBorderMarked(choice);
                return true;
            }
            panelRoot.bordersBlocked();
            return false;
        case 15:
            filters.chooseFix(choice);
            return true;
        }
        return false;
    }

    // The range facets' fields, by QueryFacet index: the order of pg_client::input::Field::ALL (pinned by its test).
    function fieldOf(index: int): int {
        switch (index) {
        case 5:
            return 0;
        case 6:
            return 1;
        case 10:
            return 2;
        case 8:
            return 3;
        case 9:
            return 4;
        }
        return -1;
    }
    // One end of a range (`end`: 0 the low end, 1 the high end): its text, whether the text is a value, and the edit.
    function boundText(index: int, end: int): string {
        return filters.bound(panelRoot.fieldOf(index), end);
    }
    function boundValid(index: int, text: string): bool {
        return filters.boundValid(panelRoot.fieldOf(index), text);
    }
    function setBound(index: int, end: int, text: string): void {
        filters.setBound(panelRoot.fieldOf(index), end, text);
    }

    // The name filter's edit, and the clear of one facet or of all.
    function setName(text: string): void {
        filters.editName(text);
    }
    function clearFacet(index: int): void {
        filters.clearFacet(index);
    }

    // The styles, in the setting's order (FilterStyle::ALL), and their names.
    final readonly property list<string> styleNames: [words.text("ui-style-lines"), words.text("ui-style-split"), words.text("ui-style-icons"), words.text("ui-style-bars"), words.text("ui-style-rows"), words.text("ui-style-menus"), words.text("ui-style-search")]
    // The × that clears one filter, the head of a filter in a list (FilterHead), the controls of a filter (FilterEditor) and
    // their helpers. The helpers are roots of this file, as QML allows only there, and read the editor they belong to.
    component FilterClear: KeyButton {
        id: clear

        // The panel (FilterPanel) and the QueryFacet index of the filter cleared.
        required property int facet
        // Asked before the filter is cleared: whoever holds the keys takes them, so they never fall to the grid.
        signal beforeClear

        objectName: "facetClear"
        visible: panelRoot.filtering(clear.facet)
        text: "×"
        small: true
        width: 30
        Accessible.name: panelRoot.clearNameOf(clear.facet)
        ToolTip.text: panelRoot.clearNameOf(clear.facet)
        onClicked: {
            clear.beforeClear();
            panelRoot.clearFacet(clear.facet);
        }
    }

    component FilterHead: KeyButton {
        id: head

        // The panel (FilterPanel) and the QueryFacet index of the filter.
        required property int facet
        // The width of the list the head is in: the head gives way to its clear button (30 px and a gap) while it filters.
        property real fullWidth: 0
        // Only the name (the two-part style's list), not what it keeps.
        property bool compact: false
        // Its controls are open: the head is highlighted, and its mark turns.
        property bool open: false

        readonly property bool filtering: panelRoot.filtering(head.facet)
        readonly property string caption: panelRoot.captionOf(head.facet)

        text: head.caption
        focusPolicy: Qt.NoFocus
        highlighted: head.open
        width: Math.max(0, head.fullWidth - (head.filtering ? 32 : 0))
        implicitHeight: Theme.controlHeight
        contentItem: RowLayout {
            spacing: 6

            Label {
                textFormat: Text.PlainText
                text: head.caption
                font.bold: head.filtering
                color: head.palette.buttonText
                elide: Text.ElideRight
                Layout.fillWidth: head.compact || !head.filtering
                Layout.maximumWidth: head.compact ? head.width : head.width * 0.5
            }
            Label {
                textFormat: Text.PlainText
                visible: !head.compact && head.filtering
                text: panelRoot.summaryOf(head.facet)
                color: Theme.captionText
                font.pixelSize: 12
                elide: Text.ElideRight
                horizontalAlignment: Text.AlignRight
                Layout.fillWidth: true
            }
            Label {
                textFormat: Text.PlainText
                text: head.open ? "▴" : "▾"
                color: Theme.captionText
                font.pixelSize: 10
            }
        }
    }

    // One filter's block in the search style: its caption and clear, then its editor (the "tag" look). Shown while `shown`
    // (the search narrows the filters shown). `takeKeys` gives the keys to its editor's body, as its clear button does.
    component FilterSection: ColumnLayout {
        id: section
        required property int modelData
        required property bool shown
        Layout.fillWidth: true
        spacing: 4
        visible: section.shown

        RowLayout {
            Layout.fillWidth: true
            spacing: 6

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: panelRoot.captionOf(section.modelData)
                color: Theme.captionText
                font.pixelSize: 12
            }
            FilterClear {
                facet: section.modelData
                onBeforeClear: editor.keepKeys()
            }
        }
        FilterEditor {
            id: editor
            Layout.fillWidth: true
            facet: section.modelData
            look: "tag"
        }
        // Whether this filter is shown and has keys to take (its choices' group, or its field).
        readonly property bool takesKeys: section.visible && editor.keys !== null

        function takeKeys(): void {
            editor.keepKeys();
        }
    }

    component FilterEditor: Item {
        id: editor
        objectName: "filterEditor"
        // The panel (FilterPanel) and the QueryFacet index of the filter edited.
        final required property int facet
        // How a list's choices look: "chip" (words in a wrapping row), "tile" (a square with its word over its count), "bar" (a full-width
        // row with a bar along its foot for its share of the largest count), "row" (a full-width row, the chosen one highlighted),
        // "check" (a box that says it is ticked) or "tag" (a chosen one says it can be removed).
        final property string look: "chip"
        // The extensions: the most common this many show; the rest only once `showAll` is asked for, or when chosen. Search finds all.
        final readonly property int shownExtensions: 12
        final property bool showAll: false

        final readonly property int kind: panelRoot.kindOf(editor.facet)
        // The list's rows (the panel's FacetChoices); the repeaters use them as their model.
        final readonly property FacetChoices choices: panelRoot.choicesOf(editor.facet)
        // The largest count among the choices (the bars' full length), read again with the counts (the revision).
        final readonly property int largest: panelRoot.countsRevision >= 0 ? panelRoot.largestOf(editor.facet) : 0
        // The item the keys go to: the body that is shown sets it when it is made, and clears it when it goes.
        final property Item keysItem: null
        final readonly property Item keys: editor.keysItem
        // The keys are asked for (a × that clears this filter, or the menu's close): the body that has them takes them.
        signal keysAsked
        function keepKeys(): void {
            editor.keysAsked();
        }

        implicitWidth: body.implicitWidth
        implicitHeight: body.height

        Loader {
            id: body
            width: editor.width
            height: implicitHeight
            sourceComponent: editor.kind === 0 && editor.choices !== null ? listBody : editor.kind === 1 ? oneOfBody : editor.kind === 2 || editor.kind === 3 ? rangeBody : editor.kind === 4 ? nameBody : null
        }

        // One end of a range (`end`: 0 the low end, 1 the high end). Its text is the bound in force; a typed value that is not one is
        // shown in the danger colour, and Escape puts the bound in force back (D1).

        // One choice of a list facet: its label, its count (or a pending or failed mark), and whether it is chosen. A count bar lies
        // along its foot in the bars look.

        // The choices of a list facet, in the style's look. The extensions past the twelve most common stay hidden (their rank is
        // read from the rows' counts) until `Show all` asks for them; a chosen one always shows.

        // A one-of-three facet's box. A pick the panel refuses puts back the choice in force.

        // A range's two ends (the sizes, the megapixels, the durations) or a dates range's (taken, modified).

        // A name's text: the query's name, as it was loaded (not as typed, which the query trims).

        Component {
            id: listBody
            ListBody {
                owner: editor
            }
        }
        Component {
            id: oneOfBody
            OneOfBody {
                owner: editor
            }
        }
        Component {
            id: rangeBody
            RangeBody {
                owner: editor
            }
        }
        Component {
            id: nameBody
            NameBody {
                owner: editor
            }
        }
    }

    component Bound: KeyField {
        id: field
        required property FilterEditor owner
        required property int end
        property bool isDate: false
        readonly property bool bad: !panelRoot.boundValid(owner.facet, field.text)
        function reload(): void {
            field.text = panelRoot.boundText(owner.facet, field.end);
        }
        Accessible.name: panelRoot.captionOf(owner.facet) + ", " + words.text(field.end === 0 ? "ui-range-from" : "ui-range-to")
        Layout.preferredWidth: field.isDate ? 96 : 60
        placeholderText: field.isDate ? words.text("ui-date-format") : field.end === 0 ? words.text("ui-min") : words.text("ui-max")
        selectByMouse: true
        font.pixelSize: 12
        color: field.bad ? Theme.dangerText : palette.text
        onTextEdited: panelRoot.setBound(owner.facet, field.end, field.text)
        onReverting: field.reload()
        Component.onCompleted: field.reload()
        Connections {
            target: panelRoot
            function onQueryReloaded(): void {
                field.reload();
            }
        }
    }

    component Choice: KeyButton {
        id: choice
        required property FilterEditor owner
        required property string key
        required property string label
        required property int count
        required property bool chosen
        required property bool pending
        required property bool failed
        required property int index
        // The style's look, and the group's width for the rows that take the whole line.
        property string look: "chip"
        property real fullWidth: 0
        // The face of a rating's symbol and emoji (ratings only), else the app's own.
        property string family: ""
        // The largest count among the choices, and this one's share of it (bars).
        property int largest: 0
        // Hidden by the list (an extension past the shown ones).
        property bool hidden: false

        readonly property string countText: choice.failed ? words.text("ui-count-failed") : choice.pending ? words.text("ui-count-pending") : words.count(choice.count)
        readonly property real share: choice.largest > 0 ? choice.count / choice.largest : 0
        readonly property bool wholeLine: choice.look === "row" || choice.look === "bar"

        text: choice.look === "tile" ? choice.label + "\n" + choice.countText : choice.look === "check" ? (choice.chosen ? "☑ " : "☐ ") + choice.label + " · " + choice.countText : choice.look === "tag" && choice.chosen ? choice.label + " · " + choice.countText + "  ×" : choice.label + " · " + choice.countText
        visible: !choice.hidden
        // A click takes no keys: the group does (KeyGroup), so the arrows keep moving among the choices.
        focusPolicy: Qt.NoFocus
        highlighted: choice.chosen && choice.look !== "check"
        opacity: choice.pending ? 0.5 : 1
        small: choice.look !== "tile"
        // A chip is as wide as its text, but never wider than the list it is in (its label then elides): a long name must not run past the panel.
        implicitWidth: choice.look === "tile" ? 88 : choice.wholeLine ? choice.fullWidth : choice.fullWidth > 0 ? Math.min(implicitContentWidth + leftPadding + rightPadding, choice.fullWidth) : implicitContentWidth + leftPadding + rightPadding
        implicitHeight: choice.look === "tile" ? 58 : Theme.smallHeight
        contentItem: Label {
            textFormat: Text.PlainText
            text: choice.text
            color: choice.palette.buttonText
            font.pixelSize: choice.font.pixelSize
            font.family: choice.family
            elide: Text.ElideRight
            horizontalAlignment: choice.look === "row" || choice.look === "bar" || choice.look === "check" ? Text.AlignLeft : Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            lineHeight: choice.look === "tile" ? 1.1 : 1
        }
        // The bars look's count bar, along the foot.
        Rectangle {
            visible: choice.look === "bar"
            anchors.left: parent.left
            anchors.bottom: parent.bottom
            anchors.leftMargin: 6
            width: Math.max(0, (choice.width - 12) * choice.share)
            height: 3
            radius: 1.5
            color: choice.chosen ? Theme.accentInk : Theme.accent
        }
    }

    component ListBody: ColumnLayout {
        id: list
        required property FilterEditor owner
        property Item keys: group
        spacing: 4
        Component.onCompleted: list.owner.keysItem = list.keys
        Component.onDestruction: list.owner.keysItem = null
        Connections {
            target: list.owner
            function onKeysAsked(): void {
                group.forceActiveFocus(Qt.TabFocusReason);
            }
        }
        // The choices' number, read from the repeater (a property, so a change to the rows reaches the bindings on it).
        readonly property int rows: choicesRepeater.count

        // The rank of a row by count (the most common first, the earlier first among equals), from the panel's rows.
        function rankOf(row: int, count: int, rows: int): int {
            let rank = 0;
            for (let i = 0; i < rows; i++) {
                if (i === row)
                    continue;
                const other = panelRoot.countAt(list.owner.facet, i);
                if (other > count || other === count && i < row)
                    rank++;
            }
            return rank;
        }
        // The rows' number is the repeater's count, a property: a call into the model (size()) is not followed by a binding, so the
        // rows that come and go would not be seen. Read first here, so the delegates' bindings follow it.
        function hiddenRow(row: int, chosen: bool, count: int): bool {
            const rows = choicesRepeater.count;
            if (list.owner.facet !== 1 || list.owner.showAll || chosen || rows <= list.owner.shownExtensions)
                return false;
            return list.rankOf(row, count, rows) >= list.owner.shownExtensions;
        }

        KeyGroup {
            id: group
            Layout.fillWidth: true
            wraps: true
            spacing: list.owner.look === "chip" || list.owner.look === "tile" || list.owner.look === "tag" ? 4 : 2
            Repeater {
                id: choicesRepeater
                model: list.owner.choices
                delegate: Choice {
                    owner: list.owner
                    look: list.owner.look
                    fullWidth: list.width
                    family: list.owner.facet === 2 ? (index === 0 ? Theme.symbolFamily : Theme.emojiFamily) : ""
                    largest: list.owner.largest
                    hidden: list.hiddenRow(index, chosen, count)
                    onClicked: panelRoot.toggle(list.owner.facet, key)
                }
            }
        }
        KeyButton {
            id: showAllButton
            Layout.alignment: Qt.AlignLeft
            small: true
            visible: list.owner.facet === 1 && !list.owner.showAll && list.rows > list.owner.shownExtensions
            text: words.phrase("ui-show-all", 0, words.count(list.rows), "")
            onClicked: list.owner.showAll = true
        }
    }

    component OneOfBody: KeyDropDown {
        id: box
        required property FilterEditor owner
        property Item keys: box
        Component.onCompleted: owner.keysItem = box.keys
        Component.onDestruction: owner.keysItem = null
        Connections {
            target: box.owner
            function onKeysAsked(): void {
                box.forceActiveFocus(Qt.TabFocusReason);
            }
        }
        Accessible.name: panelRoot.captionOf(owner.facet)
        model: panelRoot.oneOfChoices(owner.facet)
        currentIndex: panelRoot.oneOfIndex(owner.facet)
        // Tabbed to, not clicked to: a pick leaves the focus where it was, and the arrow keys keep the box's own steps.
        focusPolicy: Qt.TabFocus
        font.pixelSize: 12
        onActivated: index => {
            if (!panelRoot.chooseOneOf(owner.facet, index))
                box.currentIndex = panelRoot.oneOfIndex(owner.facet);
        }
    }

    component RangeBody: RowLayout {
        id: range
        required property FilterEditor owner
        property Item keys: low
        spacing: 4
        Component.onCompleted: owner.keysItem = range.keys
        Component.onDestruction: owner.keysItem = null
        Connections {
            target: range.owner
            function onKeysAsked(): void {
                low.forceActiveFocus(Qt.TabFocusReason);
            }
        }
        Bound {
            id: low
            owner: range.owner
            end: 0
            isDate: owner.kind === 3
        }
        Label {
            text: "–"
            color: Theme.captionText
        }
        Bound {
            owner: range.owner
            end: 1
            isDate: owner.kind === 3
        }
    }

    component NameBody: KeyField {
        id: nameField
        required property FilterEditor owner
        objectName: "nameField"
        property Item keys: nameField
        Accessible.name: panelRoot.captionOf(owner.facet)
        placeholderText: words.text("ui-contains")
        selectByMouse: true
        font.pixelSize: 12
        function reload(): void {
            nameField.text = panelRoot.queryName;
        }
        onTextEdited: panelRoot.setName(nameField.text)
        onReverting: nameField.reload()
        Component.onCompleted: {
            nameField.reload();
            owner.keysItem = nameField.keys;
        }
        Component.onDestruction: owner.keysItem = null
        Connections {
            target: nameField.owner
            function onKeysAsked(): void {
                nameField.forceActiveFocus(Qt.TabFocusReason);
            }
        }
        Connections {
            target: panelRoot
            function onQueryReloaded(): void {
                nameField.reload();
            }
        }
    }

    Component {
        id: linesStyle
        Item {
            id: styleRoot
            objectName: "filterStyle"

            // The panel (FilterPanel) the style shows.
            // The facets whose controls are open below the lines, as a bit per QueryFacet index (bit 3 is facet 3); several can
            // be open at once. A bit set, not an array: a JS array is not stored in a non-sequence property.
            property int openMask: 0

            function isOpen(facet: int): bool {
                return ((openMask >> facet) & 1) === 1;
            }

            function toggleOpen(facet: int): void {
                openMask = openMask ^ (1 << facet);
            }

            implicitHeight: column.implicitHeight

            ColumnLayout {
                id: column
                width: styleRoot.width
                spacing: 6

                KeyGroup {
                    id: lines
                    Layout.fillWidth: true
                    wraps: true
                    spacing: 2

                    Repeater {
                        model: panelRoot.pairRows
                        delegate: DelegateChooser {
                            role: "clear"
                            DelegateChoice {
                                roleValue: false
                                FilterHead {
                                    id: head
                                    fullWidth: lines.width
                                    open: styleRoot.isOpen(head.facet)
                                    onClicked: styleRoot.toggleOpen(head.facet)
                                }
                            }
                            DelegateChoice {
                                roleValue: true
                                FilterClear {
                                    onBeforeClear: lines.forceActiveFocus(Qt.TabFocusReason)
                                }
                            }
                        }
                    }
                }

                // One controls block per facet, in the panel's order: each shown while its line is open. The blocks stay alive
                // while hidden, so an open block keeps its focus when another line opens or closes.
                Repeater {
                    model: panelRoot.pairRows
                    delegate: DelegateChooser {
                        role: "clear"
                        DelegateChoice {
                            roleValue: false
                            FilterEditor {
                                visible: styleRoot.isOpen(facet)
                                look: "chip"
                                width: column.width
                                Layout.fillWidth: true
                            }
                        }
                        DelegateChoice {
                            roleValue: true
                            Item {
                                visible: false
                            }
                        }
                    }
                }
            }

        }
    }

    Component {
        id: splitStyle
        Row {
            id: styleRoot
            objectName: "filterStyle"

            // The panel (FilterPanel) the style shows.
            // The facet whose controls are at the right (a QueryFacet index): the first of the panel's order at first.
            property int selected: panelRoot.order[0]

            spacing: 10

            KeyGroup {
                id: names
                width: 128
                wraps: true
                spacing: 2

                Repeater {
                    model: panelRoot.pairRows
                    delegate: DelegateChooser {
                        role: "clear"
                        DelegateChoice {
                            roleValue: false
                            FilterHead {
                                id: nameHead
                                fullWidth: names.width
                                compact: true
                                open: styleRoot.selected === nameHead.facet
                                onClicked: styleRoot.selected = nameHead.facet
                                // The keys on a name choose its filter: the controls at the right are its.
                                onActiveFocusChanged: if (activeFocus)
                                    styleRoot.selected = nameHead.facet
                            }
                        }
                        DelegateChoice {
                            roleValue: true
                            FilterClear {
                                onBeforeClear: names.forceActiveFocus(Qt.TabFocusReason)
                            }
                        }
                    }
                }
            }

            ColumnLayout {
                width: styleRoot.width - names.width - styleRoot.spacing
                spacing: 6

                Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    text: panelRoot.captionOf(styleRoot.selected)
                    font.pixelSize: 13
                    font.bold: true
                    color: Theme.paletteText
                }
                FilterEditor {
                    id: editor
                    Layout.fillWidth: true
                    facet: styleRoot.selected
                    look: "chip"
                }
            }
        }
    }

    Component {
        id: iconsStyle
        Item {
            id: styleRoot
            objectName: "filterStyle"

            // The panel (FilterPanel) the style shows.

            implicitHeight: sections.implicitHeight

            ColumnLayout {
                id: sections
                width: styleRoot.width
                spacing: 12

                Repeater {
                    model: panelRoot.order
                    delegate: ColumnLayout {
                        id: section
                        required property int modelData
                        Layout.fillWidth: true
                        spacing: 4

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 6

                            Label {
                                textFormat: Text.PlainText
                                Layout.fillWidth: true
                                text: panelRoot.captionOf(section.modelData)
                                color: Theme.captionText
                                font.pixelSize: 12
                            }
                            FilterClear {
                                facet: section.modelData
                                onBeforeClear: editor.keepKeys()
                            }
                        }
                        FilterEditor {
                            id: editor
                            Layout.fillWidth: true
                            facet: section.modelData
                            look: "tile"
                        }
                    }
                }
            }
        }
    }

    Component {
        id: barsStyle
        Item {
            id: styleRoot
            objectName: "filterStyle"

            // The panel (FilterPanel) the style shows.

            implicitHeight: sections.implicitHeight

            ColumnLayout {
                id: sections
                width: styleRoot.width
                spacing: 12

                Repeater {
                    model: panelRoot.order
                    delegate: ColumnLayout {
                        id: section
                        required property int modelData
                        Layout.fillWidth: true
                        spacing: 4

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 6

                            Label {
                                textFormat: Text.PlainText
                                Layout.fillWidth: true
                                text: panelRoot.captionOf(section.modelData)
                                color: Theme.captionText
                                font.pixelSize: 12
                            }
                            FilterClear {
                                facet: section.modelData
                                onBeforeClear: editor.keepKeys()
                            }
                        }
                        FilterEditor {
                            id: editor
                            Layout.fillWidth: true
                            facet: section.modelData
                            look: "bar"
                        }
                    }
                }
            }
        }
    }

    Component {
        id: rowsStyle
        Item {
            id: styleRoot
            objectName: "filterStyle"

            // The panel (FilterPanel) the style shows.

            implicitHeight: sections.implicitHeight

            ColumnLayout {
                id: sections
                width: styleRoot.width
                spacing: 8

                Repeater {
                    model: panelRoot.order
                    delegate: ColumnLayout {
                        id: section
                        required property int modelData
                        Layout.fillWidth: true
                        spacing: 2

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 6

                            Label {
                                textFormat: Text.PlainText
                                Layout.fillWidth: true
                                text: panelRoot.captionOf(section.modelData)
                                color: Theme.captionText
                                font.pixelSize: 12
                            }
                            FilterClear {
                                facet: section.modelData
                                onBeforeClear: editor.keepKeys()
                            }
                        }
                        FilterEditor {
                            id: editor
                            Layout.fillWidth: true
                            facet: section.modelData
                            look: "row"
                        }
                    }
                }
            }
        }
    }

    Component {
        id: menusStyle
        Item {
            id: styleRoot
            objectName: "filterStyle"

            // The panel (FilterPanel) the style shows.

            implicitHeight: lines.implicitHeight

            KeyGroup {
                id: lines
                width: styleRoot.width
                wraps: true
                spacing: 2

                Repeater {
                    model: panelRoot.pairRows
                    delegate: DelegateChooser {
                        role: "clear"
                        DelegateChoice {
                            roleValue: false
                            FilterHead {
                                id: menuHead
                                fullWidth: lines.width
                                open: menu.visible
                                onClicked: {
                                    menu.pinned = true;
                                    menu.open();
                                }

                                KeyPopup {
                                    id: menu
                                    y: menuHead.height + 4
                                    width: 280
                                    padding: 8
                                    home: menuEditor.keys
                                    onHomeNeeded: menuEditor.keepKeys()
                                    FilterEditor {
                                        id: menuEditor
                                        facet: menuHead.facet
                                        look: "check"
                                        width: menu.width - menu.padding * 2
                                    }
                                }
                            }
                        }
                        DelegateChoice {
                            roleValue: true
                            FilterClear {
                                onBeforeClear: lines.forceActiveFocus(Qt.TabFocusReason)
                            }
                        }
                    }
                }
            }
        }
    }

    Component {
        id: searchStyle
        Item {
            id: styleRoot
            objectName: "filterStyle"
            // The panel (FilterPanel) the style shows.
            // The text searched for (trimmed, any case); "" shows every filter.
            property string query: ""

            implicitHeight: column.implicitHeight

            // Whether a filter matches the search: its name, what it keeps, or one of its choices' words.
            // Down from the search box: each shown filter, in order, takes the keys if it has them, and the first one does.
            // `keysTaken` says whether one did.
            property bool keysTaken: false
            signal downFromSearch()

            function matches(facet: int): bool {
                const wanted = panelRoot.foldedText(styleRoot.query);
                if (panelRoot.textMatches(panelRoot.captionOf(facet), wanted))
                    return true;
                if (panelRoot.textMatches(panelRoot.summaryOf(facet), wanted))
                    return true;
                for (let i = 0; i < panelRoot.sizeOf(facet); i++) {
                    if (panelRoot.textMatches(panelRoot.labelAt(facet, i), wanted))
                        return true;
                }
                return false;
            }

            ColumnLayout {
                id: column
                width: styleRoot.width
                spacing: 8

                KeyField {
                    id: search
                    Layout.fillWidth: true
                    Accessible.name: words.text("ui-search-filters")
                    placeholderText: words.text("ui-search-filters")
                    selectByMouse: true
                    font.pixelSize: 12
                    onTextEdited: styleRoot.query = search.text
                    // Down from the box: the keys go to the first shown filter's choices. Tags take no focus (they are NoFocus).
                    Keys.onDownPressed: event => {
                        styleRoot.keysTaken = false;
                        styleRoot.downFromSearch();
                        event.accepted = styleRoot.keysTaken;
                    }
                }

                // The filters in use, each a tag: a click clears its filter, and the keys stay in the search box.
                KeyGroup {
                    id: tags
                    Layout.fillWidth: true
                    visible: panelRoot.active > 0
                    wraps: true
                    spacing: 4

                    Repeater {
                        model: panelRoot.order
                        delegate: KeyButton {
                            id: tag
                            required property int modelData
                            visible: panelRoot.filtering(tag.modelData)
                            small: true
                            focusPolicy: Qt.NoFocus
                            highlighted: true
                            text: panelRoot.captionOf(tag.modelData) + ": " + panelRoot.summaryOf(tag.modelData) + "  ×"
                            onClicked: {
                                search.forceActiveFocus(Qt.TabFocusReason);
                                panelRoot.clearFacet(tag.modelData);
                            }
                        }
                    }
                }

                Repeater {
                    id: sectionRepeater
                    model: panelRoot.order
                    delegate: FilterSection {
                        id: sectionItem
                        // The counts' revision is in it too: a choice's label is read again when the rows change.
                        shown: panelRoot.countsRevision >= 0 && styleRoot.matches(modelData)
                        // Down from the search box: the first shown filter with keys takes them (the delegates run in order).
                        Connections {
                            target: styleRoot
                            function onDownFromSearch(): void {
                                if (!styleRoot.keysTaken && sectionItem.takesKeys) {
                                    styleRoot.keysTaken = true;
                                    sectionItem.takeKeys();
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // The component of a style, by its index (the setting's order); null for none of them.
    function styleComponent(index: int): Component {
        switch (index) {
        case 0:
            return linesStyle;
        case 1:
            return splitStyle;
        case 2:
            return iconsStyle;
        case 3:
            return barsStyle;
        case 4:
            return rowsStyle;
        case 5:
            return menusStyle;
        case 6:
            return searchStyle;
        }
        return null;
    }

    padding: 6

    // Shown once: the controls are made then (the window starts with the panel closed), and kept.
    final property bool opened: false
    onVisibleChanged: if (visible)
        opened = true
    // Made already visible (the start's --filters): no visibleChanged comes, so the controls are asked for here.
    Component.onCompleted: {
        panelRoot.refreshFacets();
        if (visible)
            opened = true;
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 8

        RowLayout {
            Layout.fillWidth: true
            spacing: 6

            Label {
                text: words.text("ui-filters")
                font.pixelSize: 15
                font.bold: true
                color: Theme.paletteText
            }
            Item {
                Layout.fillWidth: true
            }
            KeyButton {
                id: clearAllButton
                objectName: "clearAll"
                text: words.text("ui-clear-all")
                small: true
                enabled: filters.active > 0
                // Clearing turns the button off, which would drop the keys it has: they go to the style switch first.
                onClicked: {
                    styleBox.forceActiveFocus(Qt.TabFocusReason);
                    panelRoot.clearAll();
                }
                ToolTip.visible: hovered
                ToolTip.text: words.text("ui-clear-all")
            }
        }

        // The style switch: the keys stay here whichever style is shown, so a change of style does not drop them.
        KeyDropDown {
            id: styleBox
            objectName: "styleBox"
            Accessible.name: words.text("ui-filter-style")
            model: panelRoot.styleNames
            currentIndex: panelRoot.filterStyle
            focusPolicy: Qt.TabFocus
            font.pixelSize: 12
            Layout.fillWidth: true
            onActivated: index => panelRoot.styleChosen(index)
        }

        // The rejected flag is not a filter the styles show: while it is on, its line is here, with its clear button.
        RowLayout {
            Layout.fillWidth: true
            spacing: 4
            visible: panelRoot.filtering(panelRoot.rejectedFacet)

            KeyButton {
                id: rejectedLine
                objectName: "rejectedLine"
                Layout.fillWidth: true
                small: true
                highlighted: true
                text: panelRoot.summaryOf(panelRoot.rejectedFacet)
            }
            FilterClear {
                facet: panelRoot.rejectedFacet
                onBeforeClear: rejectedLine.forceActiveFocus(Qt.TabFocusReason)
            }
        }

        // The style's controls, scrolled when they are taller than the panel. The focused control is brought into view.
        WheelFlickable {
            id: scroller
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            contentWidth: width
            contentHeight: styleHolder.height
            ScrollBar.vertical: SlimScrollBar {}

            Connections {
                target: WindowFocus
                function onItemChanged(): void {
                    if (panelRoot.isInside(scroller, WindowFocus.item))
                        scroller.showItem(WindowFocus.item);
                }
            }

            // A gutter at the right for the scroll bar, so the rows and the fields of a style do not run under it.
            Loader {
                id: styleHolder
                width: scroller.width - 12
                height: implicitHeight
                active: panelRoot.opened
                sourceComponent: panelRoot.styleComponent(panelRoot.filterStyle)
            }
        }

        // The crop buttons: they act on the listed files (the window asks first, for the ones that change the originals). Stacked,
        // each the panel's width, so a long name fits the panel. The footer is shown only while a listed file has borders to cut.
        ColumnLayout {
            Layout.fillWidth: true
            spacing: 6
            visible: panelRoot.croppable > 0

            KeyButton {
                objectName: "saveCrops"
                Layout.fillWidth: true
                enabled: panelRoot.listWhole
                text: words.phrase("ui-save-crops", 0, words.count(panelRoot.croppable), "")
                small: true
                onClicked: {
                    if (!panelRoot.bordersOn)
                        panelRoot.bordersBlocked();
                    else if (panelRoot.croppable > 0)
                        panelRoot.saveCropsRequested();
                    else
                        panelRoot.nothingToCrop();
                }
                ToolTip.visible: hovered
                ToolTip.delay: 500
                ToolTip.text: words.text("ui-crop-tooltip")
            }
            KeyButton {
                objectName: "cutOriginals"
                Layout.fillWidth: true
                enabled: panelRoot.listWhole
                text: words.text("ui-cut-originals")
                small: true
                // Busy while a job runs: a second cut would queue the same originals again. It keeps the keys (F34).
                busy: panelRoot.busy
                onClicked: {
                    if (!panelRoot.bordersOn)
                        panelRoot.bordersBlocked();
                    else if (panelRoot.croppable > 0)
                        panelRoot.cutBordersRequested();
                    else
                        panelRoot.nothingToCrop();
                }
                ToolTip.visible: hovered
                ToolTip.delay: 500
                ToolTip.text: words.text("ui-cut-tooltip")
            }
        }
    }

    // Whether `item` is in `flick`'s content: the focus moves within the style only, not to the grid or the tree.
    function isInside(flick: Item, item: Item): bool {
        if (item === null)
            return false;
        if (item === flick)
            return true;
        return panelRoot.isInside(flick, item.parent);
    }
}
