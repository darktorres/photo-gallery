// An item of a KeyMenu (plan 2.1). The menu's list has the keys and moves along its items; this item takes no focus and no
// key of its own. Its press-once rule for Enter and Space is not in place yet (the ledger's 2.1 row says so).
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Fusion

MenuItem {
    id: item
}
