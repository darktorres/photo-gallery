//! The key map's Qt glue (`pg_client::keys`): Qt's key codes and modifiers become the front end's `Key` and `Mods`. The grid's
//! keys are decided in `Shell` (`grid_key`: the grid's action for a key, which the controller carries out).
//! The viewer's and the Yandex panels' actions come back as codes the QML switches on, with the argument (a rating) from a
//! second call. The codes are the positions in each QML file's `enum` of the same name, so the two lists are kept in the
//! same order: the viewer's and the panels' actions, the window's shortcuts (`GlobalAction` in GlobalShortcuts.qml, with
//! their sequences from here) and the modal panels' kinds (`Kind` in PanelKind.qml). The map and the hint lines are
//! pg-client's.

use crate::bridges::keymap_bridge::qobject;
use pg_desktop_core::rows::{qt_int, to_row};

use cxx_qt_lib::QString;
use pg_client::controller::panels::PanelKind;
use pg_client::keys::{self, Global, GridKey, Key, Media, Mods, Panel, Shown, Viewer};

// Qt's key codes (`Qt::Key`) and modifier flags (`Qt::KeyboardModifier`): the values of Qt's stable ABI.
const KEY_ESCAPE: i32 = 0x0100_0000;
const KEY_BACKSPACE: i32 = 0x0100_0003;
const KEY_RETURN: i32 = 0x0100_0004;
const KEY_ENTER: i32 = 0x0100_0005;
const KEY_HOME: i32 = 0x0100_0010;
const KEY_END: i32 = 0x0100_0011;
/// Qt's Left arrow key code.
pub const KEY_LEFT: i32 = 0x0100_0012;
/// Qt's Up arrow key code.
pub const KEY_UP: i32 = 0x0100_0013;
/// Qt's Right arrow key code.
pub const KEY_RIGHT: i32 = 0x0100_0014;
/// Qt's Down arrow key code.
pub const KEY_DOWN: i32 = 0x0100_0015;
const KEY_SPACE: i32 = 0x20;
const KEY_PLUS: i32 = 0x2B;
const KEY_MINUS: i32 = 0x2D;
const KEY_0: i32 = 0x30;
const KEY_9: i32 = 0x39;
const KEY_EQUAL: i32 = 0x3D;
const KEY_A: i32 = 0x41;
const KEY_Z: i32 = 0x5A;
const MOD_SHIFT: i32 = 0x0200_0000;
const MOD_CTRL: i32 = 0x0400_0000;
const MOD_ALT: i32 = 0x0800_0000;
const MOD_META: i32 = 0x1000_0000;

/// The front end's key for a Qt key code, if the map has one.
fn key_of(code: i32) -> Option<Key> {
    Some(match code {
        KEY_ESCAPE => Key::Escape,
        KEY_BACKSPACE => Key::Backspace,
        KEY_RETURN | KEY_ENTER => Key::Enter,
        KEY_HOME => Key::Home,
        KEY_END => Key::End,
        KEY_LEFT => Key::Left,
        KEY_UP => Key::Up,
        KEY_RIGHT => Key::Right,
        KEY_DOWN => Key::Down,
        KEY_SPACE => Key::Space,
        KEY_PLUS | KEY_EQUAL => Key::Plus,
        KEY_MINUS => Key::Minus,
        KEY_0..=KEY_9 => Key::Digit(u8::try_from(code - KEY_0).ok()?),
        KEY_A..=KEY_Z => Key::Letter(char::from(u8::try_from(code).ok()?)),
        _ => return None,
    })
}

/// The modifiers of a Qt modifier value (the `Qt::KeyboardModifier` flags the map reads: Shift, Ctrl, Alt and Meta).
fn mods_of(modifiers: i32) -> Mods {
    Mods {
        ctrl: modifiers & MOD_CTRL != 0,
        shift: modifiers & MOD_SHIFT != 0,
        alt: modifiers & MOD_ALT != 0,
        meta: modifiers & MOD_META != 0,
    }
}

/// The `GalleryModel.MediaKind` value of a still (QML passes the enum's value as an int). The enum is the gallery crate's,
/// which this crate cannot name: the gallery's `keymap_tests` checks each of these three against it, so a reordering of
/// the enum fails there.
pub const MEDIA_IMAGE: i32 = 0;
/// The `GalleryModel.MediaKind` value of an animation (see [`MEDIA_IMAGE`]).
pub const MEDIA_ANIMATED: i32 = 1;
/// The `GalleryModel.MediaKind` value of a video (see [`MEDIA_IMAGE`]).
pub const MEDIA_VIDEO: i32 = 2;

/// The media a `GalleryModel.MediaKind` value is, by [`MEDIA_IMAGE`] and the others. An unknown value is a still.
fn media_of(kind: i32) -> Media {
    match kind {
        MEDIA_ANIMATED => Media::Animated,
        MEDIA_VIDEO => Media::Video,
        _ => Media::Still,
    }
}

fn shown_of(kind: i32, has_borders: bool) -> Shown {
    let media = media_of(kind);
    Shown { has_borders, still: media == Media::Still, video: media == Media::Video }
}

// The codes: `ViewerAction` in Viewer.qml and `PanelAction` in YandexPanel.qml list these
// names in this order, and YandexPreview.qml switches on `PanelAction` by name. Each action's argument is its rating or
// its verdict (0 for the actions without one, and for a clear).

/// The Yandex panels' action as its code.
fn panel_code(action: Panel) -> i32 {
    match action {
        Panel::Close => 0,
        Panel::Step { forward } => {
            if forward {
                2
            } else {
                1
            }
        }
        Panel::Pick => 3,
        Panel::OneToOne => 4,
    }
}

/// The viewer's action as its code, with the argument.
fn viewer_code(action: Viewer) -> (i32, i32) {
    match action {
        Viewer::Close => (0, 0),
        Viewer::Step { forward } => (if forward { 2 } else { 1 }, 0),
        Viewer::Rate(n) => (3, i32::from(n)),
        Viewer::Turn { forward } => (if forward { 4 } else { 5 }, 0),
        Viewer::RealSize => (6, 0),
        Viewer::ZoomIn => (7, 0),
        Viewer::ZoomOut => (8, 0),
        Viewer::Loupe => (9, 0),
        Viewer::Borders => (10, 0),
        Viewer::MarkBorder => (11, 0),
        Viewer::Hide => (12, 0),
        Viewer::PlayPause => (13, 0),
        Viewer::Mute => (14, 0),
        Viewer::FindSimilar => (15, 0),
        Viewer::SetVerdict(verdict) => (16, verdict.map_or(0, |v| i32::from(v.code()))),
        Viewer::ToggleFix => (17, 0),
        Viewer::Seek { forward: false } => (18, 0),
        Viewer::Seek { forward: true } => (19, 0),
        Viewer::Volume { up: false } => (20, 0),
        Viewer::Volume { up: true } => (21, 0),
    }
}

/// The window shortcut of a `GlobalAction` code.
pub fn global_of(code: i32) -> Option<Global> {
    usize::try_from(code).ok().and_then(|i| Global::ALL.get(i).copied())
}

/// The modal panel of a `PanelKind.Kind` code.
pub fn panel_kind_of(code: i32) -> Option<PanelKind> {
    usize::try_from(code).ok().and_then(|i| PanelKind::ALL.get(i).copied())
}

/// A modal panel's `PanelKind.Kind` code.
pub fn panel_kind_code(kind: PanelKind) -> i32 {
    to_row(PanelKind::ALL.iter().position(|k| *k == kind))
}

/// The grid's action for a key press, as the key map decides it (`None` when the grid doesn't use the key).
pub fn grid_key(key: i32, modifiers: i32, has_current: bool) -> Option<GridKey> {
    key_of(key).and_then(|k| keys::grid(k, mods_of(modifiers), has_current))
}

/// Whether a held key repeats the viewer action with this code: the codes of `Viewer::repeats` (the steps and the zoom), as
/// the test `the_repeating_codes_are_the_repeating_actions` checks against each action.
fn viewer_code_repeats(code: i32) -> bool {
    matches!(code, 1 | 2 | 7 | 8 | 18 | 19 | 20 | 21)
}

/// Whether a held key repeats the panel action with this code: the codes of `Panel::repeats` (the steps).
fn panel_code_repeats(code: i32) -> bool {
    matches!(code, 1 | 2)
}

/// The viewer's code and argument for a key press; (-1, 0) when the viewer doesn't use it.
fn viewer_of(key: i32, modifiers: i32, kind: i32, has_borders: bool) -> (i32, i32) {
    let shown = shown_of(kind, has_borders);
    key_of(key).and_then(|k| keys::viewer(k, mods_of(modifiers), shown)).map_or((-1, 0), viewer_code)
}

/// The viewer's hint line as chips: its keys and labels (`pg_wording::hint_chips`), at the same indices.
fn viewer_chips(kind: i32, has_borders: bool) -> (Vec<String>, Vec<String>) {
    pg_wording::hint_chips(&keys::viewer_hint(media_of(kind), shown_of(kind, has_borders)))
}

/// The word at `index` as a Qt string; empty when there is none there.
fn chip_at(words: &[String], index: i32) -> QString {
    usize::try_from(index)
        .ok()
        .and_then(|i| words.get(i))
        .map_or_else(QString::default, |word| QString::from(word.as_str()))
}

impl qobject::KeyMap {
    /// The viewer's action code for a key press (-1 when the viewer doesn't use it); `viewer_arg` is its argument.
    pub fn viewer_action(&self, key: i32, modifiers: i32, kind: i32, has_borders: bool) -> i32 {
        viewer_of(key, modifiers, kind, has_borders).0
    }

    /// The argument of the viewer's action for a key press (its rating, 0 for the actions without one).
    pub fn viewer_arg(&self, key: i32, modifiers: i32, kind: i32, has_borders: bool) -> i32 {
        viewer_of(key, modifiers, kind, has_borders).1
    }

    /// Whether a held key repeats the viewer action with this `ViewerAction` code. A repeat of one that doesn't is taken
    /// and does nothing.
    pub fn viewer_repeats(&self, code: i32) -> bool {
        viewer_code_repeats(code)
    }

    /// Whether a held key repeats the panel action with this `PanelAction` code.
    pub fn panel_repeats(&self, code: i32) -> bool {
        panel_code_repeats(code)
    }

    /// The grid's hint line, from `keys::grid_hint` and worded by `pg_wording::hint`.
    pub fn grid_hint(&self, detection: bool) -> QString {
        QString::from(&pg_wording::hint(&keys::grid_hint(detection)))
    }

    /// The Yandex panels' action code for a key press (-1 when the panel doesn't use it).
    pub fn panel_action(&self, key: i32, modifiers: i32) -> i32 {
        key_of(key).and_then(|k| keys::panel(k, mods_of(modifiers))).map_or(-1, panel_code)
    }

    /// How many chips the viewer's hint line has; `viewer_hint_key` and `viewer_hint_label` take an index below it.
    pub fn viewer_hint_count(&self, kind: i32, has_borders: bool) -> i32 {
        qt_int(viewer_chips(kind, has_borders).0.len())
    }

    /// The viewer's hint chip `index`: its key, in the line's order.
    pub fn viewer_hint_key(&self, kind: i32, has_borders: bool, index: i32) -> QString {
        chip_at(&viewer_chips(kind, has_borders).0, index)
    }

    /// The label after the viewer's hint chip `index` ("" for a key alone).
    pub fn viewer_hint_label(&self, kind: i32, has_borders: bool, index: i32) -> QString {
        chip_at(&viewer_chips(kind, has_borders).1, index)
    }

    /// The window shortcut's key sequence for a `GlobalAction` code ("" when the code names none).
    pub fn global_sequence(&self, code: i32) -> QString {
        global_of(code).map_or_else(QString::default, |g| QString::from(g.sequence()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qml_source::Qml;

    /// The names of the enum `name` in a QML file, in order: `enum <name> { A, B, … }`, read from its syntax tree.
    fn qml_enum(source: &str, name: &str) -> Vec<String> {
        let members = Qml::parse(source).enum_members(name);
        members.expect("the enum is in the file").into_iter().map(String::from).collect()
    }

    /// The codes are the QML enums' positions, so each action's code must name it in the QML list.
    #[test]
    fn the_viewer_codes_are_the_qml_enum() {
        let expected = [
            ("Close", Viewer::Close),
            ("StepBack", Viewer::Step { forward: false }),
            ("StepForward", Viewer::Step { forward: true }),
            ("Rate", Viewer::Rate(0)),
            ("TurnForward", Viewer::Turn { forward: true }),
            ("TurnBack", Viewer::Turn { forward: false }),
            ("RealSize", Viewer::RealSize),
            ("ZoomIn", Viewer::ZoomIn),
            ("ZoomOut", Viewer::ZoomOut),
            ("Loupe", Viewer::Loupe),
            ("Borders", Viewer::Borders),
            ("MarkBorder", Viewer::MarkBorder),
            ("Hide", Viewer::Hide),
            ("PlayPause", Viewer::PlayPause),
            ("Mute", Viewer::Mute),
            ("FindSimilar", Viewer::FindSimilar),
            ("SetVerdict", Viewer::SetVerdict(None)),
            ("ToggleFix", Viewer::ToggleFix),
            ("SeekBack", Viewer::Seek { forward: false }),
            ("SeekForward", Viewer::Seek { forward: true }),
            ("VolumeDown", Viewer::Volume { up: false }),
            ("VolumeUp", Viewer::Volume { up: true }),
        ];
        let names = qml_enum(include_str!("../../desktop-gallery/qml/Viewer.qml"), "ViewerAction");
        assert_eq!(names, expected.iter().map(|(n, _)| n.to_string()).collect::<Vec<_>>());
        for (name, action) in expected {
            assert_eq!(names[usize::try_from(viewer_code(action).0).unwrap()], name);
        }
    }

    /// Up picks (verdict 3) and Down rejects (verdict 1), as the verdict's argument; the digits 1, 2 and 4 set reject,
    /// maybe and pick, and 3 toggles the fix mark. The letters do nothing.
    #[test]
    fn up_down_and_the_digits_one_to_four_are_the_verdict_and_fix_keys() {
        assert_eq!(viewer_of(KEY_UP, 0, MEDIA_IMAGE, false), (16, 3));
        assert_eq!(viewer_of(KEY_DOWN, 0, MEDIA_IMAGE, false), (16, 1));
        assert_eq!(viewer_of(i32::from(b'1'), 0, MEDIA_IMAGE, false), (16, 1));
        assert_eq!(viewer_of(i32::from(b'2'), 0, MEDIA_IMAGE, false), (16, 2));
        assert_eq!(viewer_of(i32::from(b'3'), 0, MEDIA_IMAGE, false), (17, 0));
        assert_eq!(viewer_of(i32::from(b'4'), 0, MEDIA_IMAGE, false), (16, 3));
        assert_eq!(viewer_of(i32::from(b'5'), 0, MEDIA_IMAGE, false), (3, 5));
    }

    #[test]
    fn the_panel_codes_are_the_qml_enums() {
        let expected = [
            ("Close", Panel::Close),
            ("StepBack", Panel::Step { forward: false }),
            ("StepForward", Panel::Step { forward: true }),
            ("Pick", Panel::Pick),
            ("OneToOne", Panel::OneToOne),
        ];
        // YandexPanel.qml declares the enum; YandexPreview.qml uses it as `YandexPanel.PanelAction`.
        let source = include_str!("../../desktop-search/qml/YandexPanel.qml");
        assert!(include_str!("../../desktop-search/qml/YandexPreview.qml").contains("YandexPanel.PanelAction"));
        let names = qml_enum(source, "PanelAction");
        assert_eq!(names, expected.iter().map(|(n, _)| n.to_string()).collect::<Vec<_>>());
        for (name, action) in expected {
            assert_eq!(names[usize::try_from(panel_code(action)).unwrap()], name);
        }
    }

    #[test]
    fn the_global_codes_are_the_qml_enum() {
        let names = qml_enum(include_str!("../qml/GlobalShortcuts.qml"), "GlobalAction");
        assert_eq!(names, Global::ALL.iter().map(|g| format!("{g:?}")).collect::<Vec<_>>());
        for (i, global) in Global::ALL.into_iter().enumerate() {
            assert_eq!(global_of(i32::try_from(i).unwrap()), Some(global));
        }
        assert_eq!(global_of(-1), None);
        assert_eq!(global_of(i32::try_from(Global::ALL.len()).unwrap()), None);
    }

    #[test]
    fn the_panel_kind_codes_are_the_qml_enum() {
        let names = qml_enum(include_str!("../qml/PanelKind.qml"), "Kind");
        assert_eq!(names, PanelKind::ALL.iter().map(|k| format!("{k:?}")).collect::<Vec<_>>());
        for kind in PanelKind::ALL {
            assert_eq!(panel_kind_of(panel_kind_code(kind)), Some(kind));
        }
        assert_eq!(panel_kind_of(-1), None);
    }

    /// Each media code is the media it names; an unknown code is a still.
    #[test]
    fn a_media_kind_code_is_its_media() {
        assert_eq!(media_of(MEDIA_IMAGE), Media::Still);
        assert_eq!(media_of(MEDIA_ANIMATED), Media::Animated);
        assert_eq!(media_of(MEDIA_VIDEO), Media::Video);
        assert_eq!(media_of(-1), Media::Still);
    }

    /// The codes that repeat are the actions that repeat (`Viewer::repeats`, `Panel::repeats`), for every action.
    #[test]
    fn the_repeating_codes_are_the_repeating_actions() {
        let viewer_actions = [
            Viewer::Close,
            Viewer::Step { forward: false },
            Viewer::Step { forward: true },
            Viewer::Rate(0),
            Viewer::Turn { forward: true },
            Viewer::Turn { forward: false },
            Viewer::RealSize,
            Viewer::ZoomIn,
            Viewer::ZoomOut,
            Viewer::Loupe,
            Viewer::Borders,
            Viewer::MarkBorder,
            Viewer::Hide,
            Viewer::PlayPause,
            Viewer::Mute,
            Viewer::FindSimilar,
            Viewer::SetVerdict(None),
            Viewer::ToggleFix,
            Viewer::Seek { forward: false },
            Viewer::Seek { forward: true },
            Viewer::Volume { up: false },
            Viewer::Volume { up: true },
        ];
        for action in viewer_actions {
            let code = viewer_code(action).0;
            assert_eq!(viewer_code_repeats(code), action.repeats(), "{action:?} (code {code})");
        }
        for action in
            [Panel::Close, Panel::Step { forward: false }, Panel::Step { forward: true }, Panel::Pick, Panel::OneToOne]
        {
            assert_eq!(panel_code_repeats(panel_code(action)), action.repeats(), "{action:?}");
        }
    }

    /// Alt and Meta are read as modifiers, so an Alt or Meta chord on a letter does nothing (`Mods::plain`).
    #[test]
    fn alt_and_meta_chords_do_nothing_on_a_letter() {
        assert_eq!(mods_of(MOD_ALT), Mods { alt: true, ..Mods::default() });
        assert_eq!(mods_of(MOD_META), Mods { meta: true, ..Mods::default() });
        assert_eq!(mods_of(MOD_SHIFT), Mods { shift: true, ..Mods::default() });
        let r = i32::from(b'R');
        assert_eq!(grid_key(r, MOD_ALT, true), None, "Alt+R turns nothing");
        assert_eq!(grid_key(r, MOD_META, true), None, "Meta+R turns nothing");
        assert_eq!(grid_key(r, MOD_SHIFT, true), Some(GridKey::Turn { forward: true }));
    }
}
