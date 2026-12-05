// A stub of the KeyMap facade (pg_client's keys): the viewer's action codes, in the order of Viewer.ViewerAction
// (Close 0, StepBack 1, StepForward 2, Rate 3, SetVerdict 16, ToggleFix 17). The real map is pg_client's keys, read
// through keymap.rs.
import QtQuick

QtObject {
    function viewerAction(key, modifiers, kind, hasBorders) {
        if (key === Qt.Key_Escape)
            return 0;
        if (key === Qt.Key_Left)
            return 1;
        if (key === Qt.Key_Right)
            return 2;
        if (key === Qt.Key_0 || key === Qt.Key_5)
            return 3;
        // Up picks and Down rejects; the digits 1, 2 and 4 set reject, maybe and pick, and 3 toggles the fix mark.
        if (key === Qt.Key_Up || key === Qt.Key_Down || key === Qt.Key_1 || key === Qt.Key_2 || key === Qt.Key_4)
            return 16;
        if (key === Qt.Key_3)
            return 17;
        return -1;
    }
    // The argument: the rating, or for a verdict key the verdict (Up 3 pick, Down 1 reject, 1 reject, 2 maybe, 4 pick).
    function viewerArg(key, modifiers, kind, hasBorders) {
        if (key === Qt.Key_Up || key === Qt.Key_4)
            return 3;
        if (key === Qt.Key_Down || key === Qt.Key_1)
            return 1;
        if (key === Qt.Key_2)
            return 2;
        return key === Qt.Key_5 ? 5 : 0;
    }
    // The hint texts and the Yandex panels' action: the real ones come from keymap.rs. No test reads their values, so
    // the stub gives an empty hint and no action, and the QML that calls them runs without a TypeError.
    function gridHint(detection) {
        return "";
    }
    function viewerHintCount(kind, hasBorders) {
        return 0;
    }
    function viewerHintKey(kind, hasBorders, index) {
        return "";
    }
    function viewerHintLabel(kind, hasBorders, index) {
        return "";
    }
    function panelAction(key, modifiers) {
        return -1;
    }
    // The window's shortcuts' sequences, as pg_client's Global has them (GlobalShortcuts.GlobalAction's order).
    function globalSequence(code) {
        return ["Ctrl+Shift+N", "Ctrl+Shift+L", "Ctrl+Shift+D"][code] || "";
    }
}
