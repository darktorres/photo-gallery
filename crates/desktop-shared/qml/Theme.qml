// The colours the components name, each written once: the Yandex panel and its parts, the filter bar, the status bar with
// its lane rows, the grid's labels, the inbox and log rows, and the scrims over pictures. Each name says what the colour is
// for; the values are the ones those components used as literals. And the fonts of the texts that show symbols and emoji.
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
    // The dimmed window behind the Yandex panel.
    readonly property color panelScrim: "#b0000000"
    // The full-size preview's background.
    readonly property color previewFill: "#141414"
    // A picked result's check badge (the accent) and the check on it.
    readonly property color pickedBadge: "#4a90e2"
    // A grid cell's selection outline, and a chosen row in a list (the window's palette highlight is the same blue).
    readonly property color selectionOutline: "#4aa3ff"
    // The selected photo's frame while the grid does not hold the keys (5.8, F26): a paler blue, so the frame shows where the
    // keys are, as in file managers.
    readonly property color selectionOutlineIdle: "#8aa6c4"
    readonly property color chosenRow: "#2f5f93"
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
    // The panel's status line and the preview's size.
    readonly property color bodyText: "#cccccc"
    // Quiet text: "No results.", and a caption or a loading line.
    readonly property color hintText: "#888888"
    readonly property color captionText: "#999999"
    // A load that failed.
    readonly property color errorText: "#e57373"
    // A range field's text that doesn't parse.
    readonly property color invalidText: "#e06060"
    // The status bar's quiet text (the selection, the status line, a lane's status), and its warning text (a failed write,
    // a warning toast, the failed files' count).
    readonly property color statusText: "#aaaaaa"
    readonly property color statusWarning: "#e0a050"
    // The viewer's background behind its picture, and the loupe's: black, so the bars of a letterboxed image read as part of it.
    readonly property color viewerFill: "#000000"
    // The viewer's frame around a picture while its borders are shown: a magenta line, so black bars inside it stand out.
    readonly property color borderFrame: "#ff00ff"
    // The cut borders over a picture, and a grid cell's border mark: magenta, and grey where the borders are marked as not a border.
    readonly property color borderTint: "#ff00c8"
    readonly property color borderMarkedTint: "#a0a0a0"
    // The window's fill, and its palette: the colours Qt's controls draw with. Main binds the palette to these.
    readonly property color windowFill: "#181818"
    readonly property color paletteWindow: "#202020"
    readonly property color paletteText: "#dddddd"
    readonly property color paletteBase: "#1c1c1c"
    readonly property color paletteButton: "#2d2d2d"
    readonly property color paletteHighlightedText: "#ffffff"
    readonly property color paletteMid: "#3a3a3a"
    readonly property color paletteDark: "#111111"
    readonly property color paletteLight: "#4a4a4a"
    readonly property color palettePlaceholderText: "#777777"
    // A list's alternate row (every other one, and the palette's alternate base), and a log's current row, the keyboard's.
    readonly property color alternateRow: "#242424"
    readonly property color currentRow: "#3a3a3a"
    // A text's outline over a picture: black, so the text reads over any picture.
    readonly property color textOutline: "#000000"
    // A folder's drive names, when the folder is merged from more than one drive.
    readonly property color drivesText: "#6fbf8f"
    // The inbox's info mark: the level's colour, as statusWarning and invalidText are for the other two levels.
    readonly property color infoText: "#6a9fd8"
    // A grid cell's badge over its scrim, and the white an animated image plays over (the still is flattened onto white).
    readonly property color badgeText: "#ffffff"
    readonly property color animatedBacking: "#ffffff"
    // The cross on a thumbnail that failed, drawn over its red circle.
    readonly property color errorMark: "#ffffff"
    // The grid's scrollbar handle: idle, hovered, and dragged.
    readonly property color scrollbarIdle: "#5a5a5a"
    readonly property color scrollbarHover: "#808080"
    readonly property color scrollbarPressed: "#a0a0a0"
    // The grid's readout while the scrollbar is dragged: its fill, its border and its text.
    readonly property color popupFill: "#2a2a2a"
    readonly property color popupBorder: "#555555"
    readonly property color popupText: "#dddddd"
    // A rating star under the pointer, and the ring round the rating a picture has.
    readonly property color starHover: "#40ffffff"
    readonly property color starRing: "#ffd24a"
    // The rejected candidates' lines across a picture: where a crop would have cut.
    readonly property color rejectedBorder: "#ffd200"
    // The loupe's border: a white line round the magnified box.
    readonly property color loupeBorder: "#ffffff"
}
