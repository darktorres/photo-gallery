// A mascot for the empty space under the folder tree, anchored to the bottom. A different one each time it is made
// (each time the window opens): the files in resources/mascots, registered by build.rs. A left click shows the next
// one, a right click the previous one, both wrapping around.
pragma ComponentBehavior: Bound

import QtQuick
import pg.gallery

Image {
    id: mascot
    // The number of mascots: counted by build.rs, and the same number the `--mascot` range takes.
    Mascots {
        id: mascots
    }
    readonly property int count: mascots.count
    // The mascot shown: 1 to count.
    property int number: 1
    // The mascot to show from the start, instead of a random one (the screenshots pin one with --mascot=<n>). -1, or a
    // number out of 1 to count, is random.
    property int pinned: -1

    // Shows the mascot `d` places on (-1 the previous one, 1 the next), wrapping around.
    function step(d: int): void {
        number = (number - 1 + d + count) % count + 1;
    }

    height: 200
    fillMode: Image.PreserveAspectFit
    horizontalAlignment: Image.AlignHCenter
    verticalAlignment: Image.AlignBottom
    asynchronous: true
    // The picture shown stays until the next one has decoded, so a click does not blank the area for the decode.
    retainWhileLoading: true
    smooth: true
    mipmap: true
    source: "qrc:/qt/qml/pg/gallery/resources/mascots/" + (number < 10 ? "0" + number : "" + number) + ".png"

    Component.onCompleted: number = pinned >= 1 && pinned <= count ? pinned : Math.floor(Math.random() * count) + 1

    MouseArea {
        anchors.fill: parent
        cursorShape: Qt.PointingHandCursor
        acceptedButtons: Qt.LeftButton | Qt.RightButton
        onClicked: mouse => mascot.step(mouse.button === Qt.RightButton ? -1 : 1)
    }
}
