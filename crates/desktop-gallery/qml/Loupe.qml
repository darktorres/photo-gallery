// Loupe: the full-resolution image at 10× (nearest neighbour), centred on the point under the cursor. Shown for a still
// (L), at the fit. With the pointer off the picture (or no pointer yet, the keys alone), it is centred on the place the
// pointer was last over the picture (on this picture or one before), else the picture's centre, so L shows it the same
// way with the keys. The zoom comes from the Viewport facade.
pragma ComponentBehavior: Bound

import QtQuick
import pg.gallery
import pg.gallery.view

Rectangle {
    id: loupeBox

    required property Viewport viewport
    // The fitted image (its place is the loupe's frame of reference) and the original (its source and size).
    required property Image fit
    // The original as ImageLayers has it: its source, whether it is ready, and its size.
    required property url fullSource
    required property bool fullReady
    required property real fullWidth
    required property real fullHeight
    // The cursor's place over the viewer, and whether it is over it (the viewer's HoverHandler). One point, so its x and y
    // change together: the place it is last over the picture is kept as it changes.
    required property point cursor
    required property bool hovered
    // L is on, and the shown item is a still.
    required property bool requested
    required property real dpr

    // Where the pointer last moved over the picture, as fractions of it (the picture's centre before it has been there). As
    // fractions, the place holds when the picture is fitted again: a resized window, the next item. Kept by hand, as the
    // cursor moves or comes in, from the cursor and the picture themselves (a binding made of them may not have caught up
    // yet when the handler runs): a Binding that let go as the pointer left gave back the centre, its value from before.
    property real lastU: 0.5
    property real lastV: 0.5
    function keepLast(): void {
        if (!loupeBox.hovered)
            return;
        const u = (loupeBox.cursor.x - loupeBox.fit.x) / Math.max(1, loupeBox.fit.width);
        const v = (loupeBox.cursor.y - loupeBox.fit.y) / Math.max(1, loupeBox.fit.height);
        if (u < 0 || u > 1 || v < 0 || v > 1)
            return;
        loupeBox.lastU = u;
        loupeBox.lastV = v;
    }
    onCursorChanged: loupeBox.keepLast()
    onHoveredChanged: loupeBox.keepLast()
    // Where the loupe is centred: the pointer's place while it is over the viewer, else where it last moved over the
    // picture, so L with the keys alone shows it.
    readonly property real px: hovered ? cursor.x : fit.x + lastU * fit.width
    readonly property real py: hovered ? cursor.y : fit.y + lastV * fit.height
    readonly property real u: (px - fit.x) / Math.max(1, fit.width)
    readonly property real v: (py - fit.y) / Math.max(1, fit.height)

    visible: requested && !viewport.zoomed && fullReady && u >= 0 && u <= 1 && v >= 0 && v <= 1
    width: 400
    height: 400
    x: px - width / 2
    y: py - height / 2
    color: Theme.viewerFill
    clip: true

    Image {
        source: loupeBox.fullSource
        width: loupeBox.fullWidth * 10 / loupeBox.dpr
        height: loupeBox.fullHeight * 10 / loupeBox.dpr
        x: loupeBox.width / 2 - loupeBox.u * width
        y: loupeBox.height / 2 - loupeBox.v * height
        asynchronous: true
        smooth: false
    }

    Rectangle {
        anchors.fill: parent
        color: "transparent"
        border.color: Theme.loupeBorder
        border.width: 1
    }
}
