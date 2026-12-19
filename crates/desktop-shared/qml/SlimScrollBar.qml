// A scroll bar of the one set of rules: a 6 px handle that brightens under the pointer and while dragged, shown only when there
// is something to scroll. The grid keeps its own 12 px bar (GalleryGrid).
pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Fusion

ScrollBar {
    id: bar
    padding: 2
    minimumSize: 0.08
    policy: bar.size < 1 ? ScrollBar.AlwaysOn : ScrollBar.AlwaysOff
    contentItem: Rectangle {
        implicitWidth: 6
        implicitHeight: 6
        radius: width / 2
        color: bar.pressed ? Theme.scrollbarPressed : bar.hovered ? Theme.scrollbarHover : Theme.scrollbarIdle
    }
    background: Item {}
}
