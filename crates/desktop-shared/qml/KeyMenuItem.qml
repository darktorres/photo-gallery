// An item of a KeyMenu (plan 2.1). The menu's list has the keys and moves along its items: the current item has the focus,
// and a key goes to it. Its press-once rule needs no code here: Qt's AbstractButton triggers on the release of Enter or
// Space, once per press, and a held key's repeats only press it again (QQuickAbstractButton::keyReleaseEvent, Qt 6.12).
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

MenuItem {
    id: item
}
