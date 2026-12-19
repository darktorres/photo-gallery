// The window's focus, as the window reports it (Main, the window's own root): the active focus item and whether the window is
// active. The focus guard (FocusGuard) and the press rule (FieldPress) read it here, since a window's own properties cannot be
// read through another object without the compiler flagging them (plan D4). The one window of the app writes it.
pragma Singleton

import QtQuick

QtObject {
    property Item item: null
    property bool active: false
}
