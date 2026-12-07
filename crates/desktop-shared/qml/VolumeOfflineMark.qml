// The mark of a file whose drive isn't connected: a white cloud with a slash (resources/volume-offline.svg), on the scrim of a
// badge. It is one size everywhere (22 px, in a 26 px square with the scrim), so every cell and the viewer share one
// decoded picture: the integer sourceSize is one pixmap-cache entry for all of them. The picture is a bitmap of the SVG, so
// the glyph needs no font (Segoe UI Symbol has no bold, and Linux has no fallback for it).
pragma ComponentBehavior: Bound

import QtQuick
import pg.gallery

Item {
    id: mark
    // The mark's picture, in logical pixels: the one size, and the scrim around it.
    readonly property int pictureSize: 22
    width: mark.pictureSize + 4
    height: mark.pictureSize + 4
    implicitWidth: width
    implicitHeight: height

    Rectangle {
        anchors.fill: parent
        color: Theme.scrimBacking
        radius: 3
    }
    Image {
        id: picture
        objectName: "volumeOfflinePicture"
        anchors.centerIn: parent
        width: mark.pictureSize
        height: mark.pictureSize
        // The same integer size for every use: the picture is decoded once (see above).
        sourceSize: Qt.size(mark.pictureSize, mark.pictureSize)
        source: "qrc:/qt/qml/pg/gallery/resources/volume-offline.svg"
        fillMode: Image.PreserveAspectFit
        asynchronous: true
        smooth: true
    }
}
