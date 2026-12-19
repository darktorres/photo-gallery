// A level's mark on a square of its tint: info (0), warning (1) or error (2).
import QtQuick

Rectangle {
    id: tile
    property int level: 0
    implicitWidth: 32
    implicitHeight: 32
    radius: Theme.paneRadius
    color: tile.level === 2 ? Theme.dangerTint : tile.level === 1 ? Theme.warningTint : Theme.infoTint
    LevelIcon {
        anchors.centerIn: parent
        level: tile.level
        sourceSize.width: 18
        sourceSize.height: 18
    }
}
