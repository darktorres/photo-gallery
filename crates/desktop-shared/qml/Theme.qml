// The colours the components name, each written once: the Yandex panel and its parts, the filter bar, the status bar with
// its lane rows, the grid's labels, the inbox and log rows, and the scrims over pictures. Each name says what the colour is
// for. And the fonts of the texts that show symbols and emoji, the control set's sizes, corners and gaps.
// This is the only file with a colour literal: the source test in qml_text.rs refuses one in any other QML file.
pragma Singleton
pragma ComponentBehavior: Bound
import QtQuick

QtObject {
    // The fonts that keep Qt from building its font fallback list. The first time a text needs a glyph its own font lacks,
    // Qt loads every installed font family to build that list: once per process, some 370 ms on the GUI thread, before
    // the first frame when the startup window needs it. Two things need it:
    // - a symbol the window's font (Segoe UI on Windows) lacks: ▾ ▸ ▴ ▭ ▶ ⟲ ⟳ ✓ ✕ ☆. Segoe UI Symbol has each, and its Latin
    //   letters are Segoe UI's, so a whole label of words can use it. It has no bold: a bold label with words keeps the
    //   window's font and a symbol Segoe UI has (the grid's ► badge).
    // - an emoji (the ratings, the verdicts and the fix mark, ⚠️ ⏸️ 🔇 🔊): Qt draws one from a colour font, and the text's own font is
    //   searched first. Segoe UI Emoji is one; with any other font Qt searches the fallback list for one. An emoji's text
    //   is the emoji alone, in this font: it lacks most of the letters. ⚠ and ⏸ carry VS16 (U+FE0F), which asks for the emoji.
    // A family list (font.families) would not help: Qt builds the fallback list for one at once. Where a family isn't
    // installed (Linux), Qt draws with the system's substitute for it (fontconfig's), from that fallback list
    // (QFontDatabasePrivate::findFont, its fallbacks pass). docs/plans/FONT_FALLBACK_PLAN.md is the fix in Qt.
    readonly property string symbolFamily: "Segoe UI Symbol"
    readonly property string emojiFamily: "Segoe UI Emoji"

    // The dimmed window behind the Yandex panel, and the full-size preview's background.
    readonly property color panelScrim: "#b0000000"
    readonly property color previewFill: "#141414"

    // The accent: a picked result's check badge, a chosen row's bar, the dots, the slider's fill and the primary buttons. Its
    // lighter shade is the hover of dots and the slider; a filled button goes darker under the pointer (accentFillHover), so its
    // white words stay readable. accentInk is the words and icons on the accent, and the check marks on it.
    readonly property color accent: "#4a90e2"
    readonly property color accentHover: "#63a2ea"
    readonly property color accentFillHover: "#3b7fd0"
    readonly property color accentInk: "#ffffff"

    // A grid cell's selection outline, and a chosen row in a list (the window's palette highlight is the same blue).
    readonly property color selectionOutline: "#4aa3ff"
    // The selected photo's frame while the grid does not hold the keys (5.8, F26): a paler blue, so the frame shows where the
    // keys are, as in file managers.
    readonly property color selectionOutlineIdle: "#8aa6c4"
    // A chosen row: a dark blue, with a bar of the accent at its left (RowFill).
    readonly property color chosenRow: "#294769"
    readonly property color pickedText: "#ffffff"

    // A result tile's size label, and the dark backing it sits on, so it reads over any picture.
    readonly property color tileCaption: "#ffffff"
    readonly property color captionBacking: "#b3000000"
    // The lighter dark backing behind a control over a picture: a rating bar, the video transport, a grid cell's badges.
    readonly property color scrimBacking: "#a0000000"
    // A rejected grid cell's thumbnail, dimmed under this scrim (the badges and the selection outline stay as they are).
    readonly property color rejectedScrim: "#b3000000"
    // The viewer's key hint over a picture: each key's chip (its fill and border), the key in it and the label beside it.
    readonly property color chipFill: "#d9101010"
    readonly property color chipBorder: "#555555"
    readonly property color chipKeyText: "#ffffff"
    readonly property color chipLabelText: "#bbbbbb"

    // Text. paletteText is the body text, and the words of a row, a list and a button; hintText is quiet text ("No results.",
    // a placeholder); captionText is a caption, a status line and a lane's status (it is as legible as the old status text).
    readonly property color paletteText: "#e6e6e6"
    readonly property color hintText: "#949494"
    readonly property color captionText: "#a8a8a8"
    // A failure's words: a load that failed, a range field that doesn't parse, a red one-line warning, and the error level.
    readonly property color dangerText: "#f08a8a"
    // The status bar's warning text (a failed write, a warning toast, the failed files' count), and the warning level.
    readonly property color statusWarning: "#e0a050"
    // The inbox's info mark: the level's colour, as statusWarning and dangerText are for the other two levels.
    readonly property color infoText: "#6a9fd8"

    // A filled button that deletes, and the same under the pointer: the answer to a question, where the red words are not enough.
    readonly property color dangerFill: "#c44848"
    readonly property color dangerHover: "#b53c3c"

    // The viewer's background behind its picture, and the loupe's: black, so the bars of a letterboxed image read as part of it.
    readonly property color viewerFill: "#000000"
    // The viewer's frame around a picture while its borders are shown: a magenta line, so black bars inside it stand out.
    readonly property color borderFrame: "#ff00ff"
    // The cut borders over a picture, and a grid cell's border mark: magenta, and grey where the borders are marked as not a border.
    readonly property color borderTint: "#ff00c8"
    readonly property color borderMarkedTint: "#a0a0a0"

    // The window's fill, and its palette: the colours Qt's controls draw with. Main binds the palette to these.
    readonly property color windowFill: "#161616"
    readonly property color paletteWindow: "#1e1e1e"
    readonly property color paletteBase: "#121212"
    readonly property color paletteButton: "#2c2c2c"
    readonly property color paletteHighlightedText: "#ffffff"
    readonly property color paletteMid: "#3a3a3a"
    readonly property color paletteDark: "#111111"
    readonly property color paletteLight: "#4a4a4a"
    readonly property color palettePlaceholderText: "#949494"
    // A control's hover and press fills, and the edge of a control that has one.
    readonly property color hoverFill: "#373737"
    readonly property color pressedFill: "#242424"
    readonly property color controlEdge: "#6b6b6b"
    // A divider line between rows, and a panel's separator (decoration only).
    readonly property color divider: "#3a3a3a"
    // A list's alternate row (every other one, and the palette's alternate base), and a log's current row, the keyboard's.
    readonly property color alternateRow: "#242424"
    readonly property color currentRow: "#3a3a3a"

    // A text's outline over a picture: black, so the text reads over any picture.
    readonly property color textOutline: "#000000"
    // A folder's drive names, when the folder is merged from more than one drive.
    readonly property color drivesText: "#6fbf8f"
    // A grid cell's badge over its scrim, and the white an animated image plays over (the still is flattened onto white).
    readonly property color badgeText: "#ffffff"
    readonly property color animatedBacking: "#ffffff"
    // The cross on a thumbnail that failed, drawn over its red circle.
    readonly property color errorMark: "#ffffff"
    // The grid's scrollbar handle: idle, hovered, and dragged.
    readonly property color scrollbarIdle: "#757575"
    readonly property color scrollbarHover: "#9a9a9a"
    readonly property color scrollbarPressed: "#a0a0a0"
    // The grid's readout while the scrollbar is dragged: its fill, its border and its text (paletteText).
    readonly property color popupFill: "#2a2a2a"
    readonly property color popupBorder: "#555555"
    // A rating star under the pointer, and the ring round the rating a picture has.
    readonly property color starHover: "#40ffffff"
    readonly property color starRing: "#ffd24a"
    // The rejected candidates' lines across a picture: where a crop would have cut.
    readonly property color rejectedBorder: "#ffd200"
    // The loupe's border: a white line round the magnified box.
    readonly property color loupeBorder: "#ffffff"
    // The square behind a drive's letter or a level's mark, and the tints behind a warning, an error and an info line.
    readonly property color tileFill: "#3a3a3a"
    readonly property color warningTint: "#3d3019"
    readonly property color dangerTint: "#432727"
    readonly property color infoTint: "#1f3145"

    // The level of a message: info (0), warning (1) or error (2), in the colour its words and mark use.
    function levelColor(level: int): color {
        return level === 2 ? dangerText : level === 1 ? statusWarning : infoText;
    }

    // The sizes, corners and gaps of the one set of rules (docs/plans/UI_RESTYLE_PLAN.md, section 2). Controls are 30 px high
    // (a title-row button) or 26 px (a row's button); their corners 6 px; panes, popups and the backings over a picture 8 px;
    // panels 12 px; check boxes and small tags 4 px.
    readonly property int controlHeight: 30
    readonly property int smallHeight: 26
    readonly property int radius: 6
    readonly property int paneRadius: 8
    readonly property int tagRadius: 4
    readonly property int panelRadius: 12
    // A panel's padding, and how far a control over a picture is from the window's edge.
    readonly property int panelPadding: 16
    readonly property int viewerEdge: 12
    // A control that is off, and how long the pointer rests on one before its tooltip shows (at once for the keys).
    readonly property real offOpacity: 0.45
    readonly property int tipDelay: 500
    // The title of a screen that fills the window (opening, not opened).
    readonly property int screenTitle: 18
    // The text sizes: a body line and a button, a caption, and a title.
    readonly property int textSize: 13
    readonly property int smallText: 12
    readonly property int titleText: 15

    readonly property string iconPath: "qrc:/qt/qml/pg/gallery/resources/icons/"
}
