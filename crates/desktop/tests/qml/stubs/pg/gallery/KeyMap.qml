// A stub of the KeyMap facade (pg_client's keys): the viewer's action codes, in the order of Viewer.ViewerAction
// (Close 0, StepBack 1, StepForward 2, Rate 3, SetVerdict 16, ToggleFix 17, SeekBack 18 to VolumeUp 21). The real map is pg_client's keys, read
// through keymap.rs.
import QtQuick

QtObject {
    // The modifiers as the real map reads them: an arrow, Enter, Space or Backspace is the plain key only (Mods::none).
    function noModifiers(modifiers) {
        return (modifiers & (Qt.ShiftModifier | Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier)) === 0;
    }
    function viewerAction(key, modifiers, kind, hasBorders) {
        if (key === Qt.Key_Escape)
            return 0;
        if (key === Qt.Key_Enter && noModifiers(modifiers))
            return 0;
        if ((key === Qt.Key_Left || key === Qt.Key_Backspace) && noModifiers(modifiers))
            return 1;
        if ((key === Qt.Key_Right || key === Qt.Key_Space) && noModifiers(modifiers))
            return 2;
        // By the media kind (GalleryModel: Image 0, Animated 1, Video 2): J and L seek a video, + and - change its volume; on a
        // still, L is the loupe and + and - zoom; an animation has none of these. Alt and the Windows key are refused.
        const video = kind === 2;
        const still = kind === 0;
        if (key === Qt.Key_J && video && noModifiers(modifiers))
            return 18;
        if (key === Qt.Key_L && noModifiers(modifiers))
            return video ? 19 : still ? 9 : -1;
        if ((key === Qt.Key_Plus || key === Qt.Key_Equal || key === Qt.Key_Minus) && !(modifiers & (Qt.AltModifier | Qt.MetaModifier))) {
            if (video)
                return key === Qt.Key_Minus ? 20 : 21;
            if (still)
                return key === Qt.Key_Minus ? 8 : 7;
            return -1;
        }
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
    // The Yandex panels' actions as the real map has them (Close 0, StepBack 1, StepForward 2, Pick 3, OneToOne 4).
    function panelAction(key, modifiers) {
        if (key === Qt.Key_Escape)
            return 0;
        if (key === Qt.Key_Left && noModifiers(modifiers))
            return 1;
        if (key === Qt.Key_Right && noModifiers(modifiers))
            return 2;
        if (key === Qt.Key_Space && noModifiers(modifiers))
            return 3;
        return -1;
    }
    // Whether a held key repeats the action: the steps, the zoom, the seeks and the volume (ViewerAction 1, 2, 7, 8, 18 to 21;
    // PanelAction 1 and 2).
    function viewerRepeats(code) {
        return code === 1 || code === 2 || code === 7 || code === 8 || (code >= 18 && code <= 21);
    }
    function panelRepeats(code) {
        return code === 1 || code === 2;
    }
    // The window's shortcuts' sequences, as pg_client's Global has them (GlobalShortcuts.GlobalAction's order).
    function globalSequence(code) {
        return ["Ctrl+Shift+N", "Ctrl+Shift+L", "Ctrl+Shift+D"][code] || "";
    }
}
