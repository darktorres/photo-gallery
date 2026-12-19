// A progress bar (4 px, or as high as its place asks): the share done, or (indeterminate) a segment that moves along.
pragma ComponentBehavior: Bound
import QtQuick

Item {
    id: bar
    property real value: 0
    property bool indeterminate: false
    implicitWidth: 120
    implicitHeight: 4
    readonly property real round: Math.min(5, bar.height / 2)
    Accessible.role: Accessible.ProgressBar

    Rectangle {
        anchors.fill: parent
        radius: bar.round
        color: Theme.divider
        clip: true
        Rectangle {
            id: done
            height: parent.height
            radius: bar.round
            color: Theme.accent
            width: bar.indeterminate ? bar.width * 0.3 : bar.width * Math.max(0, Math.min(1, bar.value))
            NumberAnimation on x {
                running: bar.indeterminate && bar.visible
                from: -bar.width * 0.3
                to: bar.width
                duration: 1400
                loops: Animation.Infinite
                onStopped: done.x = 0
            }
        }
    }
}
