// The mark of a level: info (0), warning (1) or error (2). Each has its own shape, so it reads without its colour.
import QtQuick
import QtQuick.Controls.impl

ColorImage {
    id: mark
    property int level: 0
    // On a chosen row the mark takes the text's colour.
    property bool plain: false
    source: Theme.iconPath + (mark.level === 2 ? "error.svg" : mark.level === 1 ? "warning.svg" : "info.svg")
    color: mark.plain ? Theme.paletteText : Theme.levelColor(mark.level)
    sourceSize.width: 16
    sourceSize.height: 16
}
