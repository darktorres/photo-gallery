//! The key map: what a key does in the grid and in the viewer, as actions the front end carries out, and the hint lines
//! shown with them. The keys are the front end's own (`Key`), not a toolkit's codes: the desktop turns its codes into
//! these. Each hint line is made from the same labels as the map's documentation, so they are written once.
use alloc::vec;
use alloc::vec::Vec;

use pg_model::verdict::Verdict;
use serde::{Deserialize, Serialize};

/// A key the front end can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// The left arrow.
    Left,
    /// The right arrow.
    Right,
    /// The up arrow.
    Up,
    /// The down arrow.
    Down,
    /// Home.
    Home,
    /// End.
    End,
    /// Return and Enter.
    Enter,
    /// Escape.
    Escape,
    /// Backspace.
    Backspace,
    /// Space.
    Space,
    /// `+` and `=`.
    Plus,
    /// `-`.
    Minus,
    /// `0` to `9`.
    Digit(u8),
    /// A letter, upper case.
    Letter(char),
}

/// The modifier keys held with a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    /// Whether Ctrl is held.
    pub ctrl: bool,
    /// Whether Shift is held.
    pub shift: bool,
    /// Whether Alt is held.
    pub alt: bool,
    /// Whether Meta (the Windows or Command key) is held.
    pub meta: bool,
}

impl Mods {
    /// The rule for a letter or digit: no Ctrl, Alt or Meta is held. Shift may be (Shift+R turns forward). A chord with
    /// one of those belongs to the window or the system, so the letters and digits of the grid, the viewer and the
    /// panels all ask this one rule.
    pub fn plain(self) -> bool {
        !self.ctrl && !self.alt && !self.meta
    }

    /// No modifier at all. The arrows, Home, End, Enter, Space and Backspace act only then: Shift+Space or Ctrl+Left is
    /// not the plain key, and does nothing in the grid, the viewer or a panel.
    pub fn none(self) -> bool {
        !self.ctrl && !self.shift && !self.alt && !self.meta
    }
}

/// A grid action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridKey {
    /// Ctrl +/−: the rows grow or shrink.
    Resize {
        /// Whether the rows grow (`+`) or shrink (`-`).
        grow: bool,
    },
    /// The arrows: the selection moves by one cell.
    Step {
        /// Columns away.
        dx: i32,
        /// Rows away.
        dy: i32,
    },
    /// Home: the first item.
    First,
    /// End: the last item.
    Last,
    /// Enter or Space on the selected item: view it.
    Open,
    /// 0 or 5 on the selected item: clear the rating, or make it the favorite. The other ratings are set by no key.
    Rate(u8),
    /// 1, 2 or 4 on the selected item: set its verdict (reject, maybe, pick), as the rating bar's icon of that verdict
    /// does. The key sets and never clears: the icon's clear is the button's alone.
    SetVerdict(Verdict),
    /// 3 on the selected item: toggle its fix mark, as the rating bar's 🔨 does.
    ToggleFix,
    /// R (back) or Shift+R (forward) on the selected item.
    Turn {
        /// Whether the turn is forward (Shift) or back.
        forward: bool,
    },
    /// F: show or hide the filters.
    Filters,
    /// B: show or hide the borders.
    Borders,
    /// N: mark or unmark the selected item as not a border.
    MarkBorder,
}

/// What the viewer shows, for its key map and its hint line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    /// Whether the shown item has borders.
    pub has_borders: bool,
    /// Whether it is a still image.
    pub still: bool,
    /// Whether it is a video.
    pub video: bool,
}

/// A viewer action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Viewer {
    /// Escape: close the viewer.
    Close,
    /// Left and Backspace back, Right and Space on.
    Step {
        /// Whether the step is forward.
        forward: bool,
    },
    /// 0 or 5 rate the shown item: clear the rating, or make it the favorite.
    Rate(u8),
    /// Up and Down set the shown item's verdict, pick and reject, and 1, 2 and 4 set reject, maybe and pick, as the rating
    /// bar's icons do. A lit icon's button clears (`None`); the keys only set.
    SetVerdict(Option<Verdict>),
    /// 3 toggles the shown item's fix mark, and moves on, as the rating bar's 🔨 does.
    ToggleFix,
    /// R (back) or Shift+R (forward) on the shown item.
    Turn {
        /// Whether the turn is forward.
        forward: bool,
    },
    /// Z: the real size mode, which opens images at 1:1.
    RealSize,
    /// `+`: zoom in.
    ZoomIn,
    /// `-`: zoom out.
    ZoomOut,
    /// L: the 10× loupe.
    Loupe,
    /// B: show or hide the borders.
    Borders,
    /// N: mark or unmark the shown item as not a border.
    MarkBorder,
    /// H: hide the overlays.
    Hide,
    /// K: play or pause a video or an animation.
    PlayPause,
    /// M: mute a video.
    Mute,
    /// S: search for pictures similar to the shown still image (the viewer's find-similar button's key).
    FindSimilar,
    /// J (back) or L (on) on a video: seek 5 seconds. On a still, L is the loupe.
    Seek {
        /// Whether the seek is forward.
        forward: bool,
    },
    /// `+` (up) or `-` (down) on a video: the volume, in steps of 5%. On a still they zoom.
    Volume {
        /// Whether the volume goes up.
        up: bool,
    },
}

/// The hint that names the arrow key that sets `verdict`: Up picks, Down rejects. A verdict no arrow sets (maybe, or the
/// clear) has none: the digits and the rating bar's buttons name it.
fn verdict_hint(verdict: Option<Verdict>) -> Option<Hint> {
    match verdict {
        Some(Verdict::Pick) => Some(Hint::Pick),
        Some(Verdict::Reject) => Some(Hint::Reject),
        Some(Verdict::Maybe) | None => None,
    }
}

impl GridKey {
    /// Whether a key held down repeats this action: the steps and the row size only. Everything else acts once per press,
    /// so a held key never does more than the user meant (a held F would open and close the filters at each repeat).
    pub fn repeats(self) -> bool {
        match self {
            GridKey::Step { .. } | GridKey::Resize { .. } => true,
            GridKey::Open
            | GridKey::Rate(_)
            | GridKey::SetVerdict(_)
            | GridKey::ToggleFix
            | GridKey::Turn { .. }
            | GridKey::Filters
            | GridKey::Borders
            | GridKey::MarkBorder
            | GridKey::First
            | GridKey::Last => false,
        }
    }

    /// The hint that names this action's key in the grid's line, or `None` for an action the line does not name (Home
    /// and End: the arrows move the selection, and the line says so).
    pub fn hint(self) -> Option<Hint> {
        match self {
            GridKey::Resize { .. } => Some(Hint::Resize),
            GridKey::Step { .. } => Some(Hint::Arrows),
            GridKey::Open => Some(Hint::View),
            GridKey::Rate(_) => Some(Hint::Rate),
            GridKey::Turn { .. } => Some(Hint::Turn),
            GridKey::Filters => Some(Hint::Filters),
            GridKey::Borders => Some(Hint::Borders),
            GridKey::MarkBorder => Some(Hint::NotBorder),
            GridKey::SetVerdict(_) | GridKey::ToggleFix | GridKey::First | GridKey::Last => None,
        }
    }
}

impl Viewer {
    /// Whether a key held down repeats this action: a step to the neighbour, the zoom, a seek and a volume step. The others
    /// act once per press.
    pub fn repeats(self) -> bool {
        match self {
            Viewer::Step { .. } | Viewer::ZoomIn | Viewer::ZoomOut | Viewer::Seek { .. } | Viewer::Volume { .. } => {
                true
            }
            Viewer::Close
            | Viewer::Rate(_)
            | Viewer::SetVerdict(_)
            | Viewer::ToggleFix
            | Viewer::Turn { .. }
            | Viewer::RealSize
            | Viewer::Loupe
            | Viewer::Borders
            | Viewer::MarkBorder
            | Viewer::Hide
            | Viewer::PlayPause
            | Viewer::Mute
            | Viewer::FindSimilar => false,
        }
    }

    /// The hint that names this action's key in the viewer's line: Up and Down pick and reject, and the line names them as
    /// "↑" and "↓"; the digits 0 and 5 rate. `None` for an action no key does (a verdict the buttons set).
    pub fn hint(self) -> Option<Hint> {
        Some(match self {
            Viewer::Close => Hint::Close,
            Viewer::Step { .. } => Hint::Step,
            Viewer::Rate(_) => Hint::Rate,
            Viewer::SetVerdict(verdict) => return verdict_hint(verdict),
            Viewer::ToggleFix => return None,
            Viewer::Turn { forward: true } => Hint::TurnOn,
            Viewer::Turn { forward: false } => Hint::TurnBack,
            Viewer::RealSize => Hint::RealSize,
            Viewer::ZoomIn | Viewer::ZoomOut => Hint::Zoom,
            Viewer::Loupe => Hint::Loupe,
            Viewer::Borders => Hint::Borders,
            Viewer::MarkBorder => Hint::NotBorder,
            Viewer::Hide => Hint::Hide,
            Viewer::PlayPause => Hint::Play,
            Viewer::Mute => Hint::Mute,
            Viewer::FindSimilar => Hint::FindSimilar,
            Viewer::Seek { .. } => Hint::Seek,
            Viewer::Volume { .. } => Hint::Volume,
        })
    }
}

/// The grid's action for a key, given whether an item is selected (the keys that act on it need one).
pub fn grid(key: Key, mods: Mods, has_current: bool) -> Option<GridKey> {
    Some(match key {
        Key::Plus if mods.ctrl => GridKey::Resize { grow: true },
        Key::Minus if mods.ctrl => GridKey::Resize { grow: false },
        Key::Left if mods.none() => GridKey::Step { dx: -1, dy: 0 },
        Key::Right if mods.none() => GridKey::Step { dx: 1, dy: 0 },
        Key::Up if mods.none() => GridKey::Step { dx: 0, dy: -1 },
        Key::Down if mods.none() => GridKey::Step { dx: 0, dy: 1 },
        Key::Home if mods.none() => GridKey::First,
        Key::End if mods.none() => GridKey::Last,
        Key::Enter | Key::Space if has_current && mods.none() => GridKey::Open,
        // A letter or digit acts only when `Mods::plain` holds: a Ctrl, Alt or Meta chord (Ctrl+R, Alt+R, Ctrl+digit) does
        // nothing here.
        Key::Digit(n @ (0 | 5)) if has_current && mods.plain() => GridKey::Rate(n),
        Key::Digit(1) if has_current && mods.plain() => GridKey::SetVerdict(Verdict::Reject),
        Key::Digit(2) if has_current && mods.plain() => GridKey::SetVerdict(Verdict::Maybe),
        Key::Digit(3) if has_current && mods.plain() => GridKey::ToggleFix,
        Key::Digit(4) if has_current && mods.plain() => GridKey::SetVerdict(Verdict::Pick),
        Key::Letter('R') if has_current && mods.plain() => GridKey::Turn { forward: mods.shift },
        Key::Letter('F') if mods.plain() => GridKey::Filters,
        Key::Letter('B') if mods.plain() => GridKey::Borders,
        Key::Letter('N') if has_current && mods.plain() => GridKey::MarkBorder,
        _ => return None,
    })
}

/// The viewer's action for a key, given what it shows.
pub fn viewer(key: Key, mods: Mods, shown: Shown) -> Option<Viewer> {
    Some(match key {
        // Escape has no modifier rule: it closes the viewer whatever is held. Enter is the plain key only.
        Key::Escape => Viewer::Close,
        Key::Enter if mods.none() => Viewer::Close,
        Key::Left | Key::Backspace if mods.none() => Viewer::Step { forward: false },
        Key::Right | Key::Space if mods.none() => Viewer::Step { forward: true },
        Key::Up if mods.none() => Viewer::SetVerdict(Some(Verdict::Pick)),
        Key::Down if mods.none() => Viewer::SetVerdict(Some(Verdict::Reject)),
        // As in the grid, a letter or digit acts only under `Mods::plain`.
        Key::Digit(n @ (0 | 5)) if mods.plain() => Viewer::Rate(n),
        Key::Digit(1) if mods.plain() => Viewer::SetVerdict(Some(Verdict::Reject)),
        Key::Digit(2) if mods.plain() => Viewer::SetVerdict(Some(Verdict::Maybe)),
        Key::Digit(3) if mods.plain() => Viewer::ToggleFix,
        Key::Digit(4) if mods.plain() => Viewer::SetVerdict(Some(Verdict::Pick)),
        Key::Letter('R') if mods.plain() => Viewer::Turn { forward: mods.shift },
        Key::Letter('Z') if mods.plain() => Viewer::RealSize,
        // Ctrl and Shift are allowed (Ctrl sizes the grid's rows with them, and Shift is part of many keyboards' +). Alt and
        // the Windows key are not.
        // On a still, + and - zoom and L is the loupe. On a video, + and - change the volume and J and L seek. An animation has
        // none of these.
        Key::Plus if !mods.alt && !mods.meta && shown.still => Viewer::ZoomIn,
        Key::Minus if !mods.alt && !mods.meta && shown.still => Viewer::ZoomOut,
        Key::Plus if !mods.alt && !mods.meta && shown.video => Viewer::Volume { up: true },
        Key::Minus if !mods.alt && !mods.meta && shown.video => Viewer::Volume { up: false },
        Key::Letter('J') if shown.video && mods.plain() => Viewer::Seek { forward: false },
        Key::Letter('L') if shown.video && mods.plain() => Viewer::Seek { forward: true },
        Key::Letter('L') if shown.still && mods.plain() => Viewer::Loupe,
        Key::Letter('B') if mods.plain() => Viewer::Borders,
        Key::Letter('N') if shown.has_borders && mods.plain() => Viewer::MarkBorder,
        Key::Letter('H') if mods.plain() => Viewer::Hide,
        Key::Letter('K') if !shown.still && mods.plain() => Viewer::PlayPause,
        Key::Letter('M') if shown.video && mods.plain() => Viewer::Mute,
        Key::Letter('S') if shown.still && mods.plain() => Viewer::FindSimilar,
        _ => return None,
    })
}

/// A window shortcut: it works wherever the focus is (Qt matches a shortcut before the focused item sees the key), and
/// the controller decides what it does (`Controller`'s rule for the modal panels).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Global {
    /// Open or close the inbox.
    Inbox,
    /// Open or close the log view (in dev mode).
    Log,
    /// Turn dev mode on or off.
    DevMode,
}

impl Global {
    /// Every shortcut, in the order of `GlobalAction` in GlobalShortcuts.qml (its codes are these positions).
    pub const ALL: [Global; 3] = [Global::Inbox, Global::Log, Global::DevMode];

    /// Its key sequence, as Qt's `Shortcut.sequence` reads it (one sequence per shortcut: Qt does not fire a sequence two
    /// shortcuts share).
    pub fn sequence(self) -> &'static str {
        match self {
            Global::Inbox => "Ctrl+Shift+N",
            Global::Log => "Ctrl+Shift+L",
            Global::DevMode => "Ctrl+Shift+D",
        }
    }
}

/// A key in the Yandex panels: the background closes; the preview also steps to a neighbour and picks the shown result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    /// Escape: close the panel.
    Close,
    /// Left and right step through the results.
    Step {
        /// Whether the step is forward.
        forward: bool,
    },
    /// Space picks the shown result.
    Pick,
    /// Z: the shown picture at 1:1, the real size the viewer's Z gives too (the preview's 1:1 button's key).
    OneToOne,
}

impl Panel {
    /// Whether a key held down repeats this action: the steps through the results. Close, Pick and 1:1 act once.
    pub fn repeats(self) -> bool {
        match self {
            Panel::Step { .. } => true,
            Panel::Close | Panel::Pick | Panel::OneToOne => false,
        }
    }
}

/// The panels' action for a key and its modifiers (which panel has the focus decides what it does).
pub fn panel(key: Key, mods: Mods) -> Option<Panel> {
    Some(match key {
        Key::Escape => Panel::Close,
        Key::Left if mods.none() => Panel::Step { forward: false },
        Key::Right if mods.none() => Panel::Step { forward: true },
        Key::Space if mods.none() => Panel::Pick,
        Key::Letter('Z') if mods.plain() => Panel::OneToOne,
        _ => return None,
    })
}

/// The kind of item the viewer shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Media {
    /// A still image.
    Still,
    /// An animated image.
    Animated,
    /// A video.
    Video,
}

/// Which key hint line a label is worded for: the grid's or the viewer's. A label's key can differ between the two lines
/// (`Hint::key_id` takes the line).
/// A label of a key hint line: a key and, for most, what it does. Each part's words are an entry of `locales/en/ui.ftl`
/// (`key_id`, `label_id`); a hint line's text joins a key and its label with a space (`pg_wording::hint`), and the viewer's
/// line shows each one as a chip (`pg_wording::hint_chips`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    /// Select an item.
    Select,
    /// View an item.
    View,
    /// Rate an item.
    Rate,
    /// Turn an item.
    Turn,
    /// Move with the arrows.
    Arrows,
    /// Show or hide the filters.
    Filters,
    /// Show or hide the borders.
    Borders,
    /// Mark an item as not a border.
    NotBorder,
    /// Grow or shrink the rows.
    Resize,
    /// Step to the neighbour.
    Step,
    /// Play or pause.
    Play,
    /// Mute the sound.
    Mute,
    /// Pick the item (Up, in the viewer).
    Pick,
    /// Reject the item (Down, in the viewer).
    Reject,
    /// Turn back.
    TurnBack,
    /// Turn on (forward).
    TurnOn,
    /// Zoom: a pinch, or `+` and `-` (the wheel steps the pictures, it does not zoom).
    Zoom,
    /// Show at 1:1.
    OneToOne,
    /// The real size.
    RealSize,
    /// The loupe.
    Loupe,
    /// Find pictures similar to the shown still image.
    FindSimilar,
    /// Hide the overlays.
    Hide,
    /// Close.
    Close,
    /// Seek 5 seconds back or on (J and L, on a video).
    Seek,
    /// Volume up or down (+ and -, on a video).
    Volume,
}

impl Hint {
    /// Every label.
    pub const ALL: [Hint; 25] = [
        Hint::Select,
        Hint::View,
        Hint::Rate,
        Hint::Pick,
        Hint::Reject,
        Hint::Turn,
        Hint::Arrows,
        Hint::Filters,
        Hint::Borders,
        Hint::NotBorder,
        Hint::Resize,
        Hint::Step,
        Hint::Play,
        Hint::Mute,
        Hint::TurnBack,
        Hint::TurnOn,
        Hint::Zoom,
        Hint::OneToOne,
        Hint::RealSize,
        Hint::Loupe,
        Hint::FindSimilar,
        Hint::Hide,
        Hint::Close,
        Hint::Seek,
        Hint::Volume,
    ];

    /// The entry of `locales/en/ui.ftl` that words this label's key. Up and Down are the only arrows a hint names by
    /// direction, and only the viewer's line names them.
    pub fn key_id(self) -> &'static str {
        match self {
            Hint::Select => "ui-hint-select-key",
            Hint::View => "ui-hint-view-key",
            Hint::Rate => "ui-hint-rate-key",
            Hint::Turn => "ui-hint-turn-key",
            Hint::Arrows => "ui-hint-arrows-key",
            Hint::Filters => "ui-hint-filters-key",
            Hint::Borders => "ui-hint-borders-key",
            Hint::NotBorder => "ui-hint-not-border-key",
            Hint::Resize => "ui-hint-resize-key",
            Hint::Step => "ui-hint-step-key",
            Hint::Play => "ui-hint-play-key",
            Hint::Mute => "ui-hint-mute-key",
            Hint::Pick => "ui-hint-pick-key-viewer",
            Hint::Reject => "ui-hint-reject-key-viewer",
            Hint::TurnBack => "ui-hint-turn-back-key",
            Hint::TurnOn => "ui-hint-turn-on-key",
            Hint::Zoom => "ui-hint-zoom-key",
            Hint::OneToOne => "ui-hint-one-to-one-key",
            Hint::RealSize => "ui-hint-real-size-key",
            Hint::Loupe => "ui-hint-loupe-key",
            Hint::FindSimilar => "ui-hint-find-similar-key",
            Hint::Hide => "ui-hint-hide-key",
            Hint::Close => "ui-hint-close-key",
            Hint::Seek => "ui-hint-seek-key",
            Hint::Volume => "ui-hint-volume-key",
        }
    }

    /// The entry that words the text after the key, or `None` for a key alone (the turn keys).
    pub fn label_id(self) -> Option<&'static str> {
        Some(match self {
            Hint::Select => "ui-hint-select-label",
            Hint::View => "ui-hint-view-label",
            Hint::Rate => "ui-hint-rate-label",
            Hint::Turn => "ui-hint-turn-label",
            Hint::Arrows => "ui-hint-arrows-label",
            Hint::Filters => "ui-hint-filters-label",
            Hint::Borders => "ui-hint-borders-label",
            Hint::NotBorder => "ui-hint-not-border-label",
            Hint::Resize => "ui-hint-resize-label",
            Hint::Step => "ui-hint-step-label",
            Hint::Play => "ui-hint-play-label",
            Hint::Mute => "ui-hint-mute-label",
            Hint::Zoom => "ui-hint-zoom-label",
            Hint::OneToOne => "ui-hint-one-to-one-label",
            Hint::RealSize => "ui-hint-real-size-label",
            Hint::Loupe => "ui-hint-loupe-label",
            Hint::FindSimilar => "ui-hint-find-similar-label",
            Hint::Hide => "ui-hint-hide-label",
            Hint::Close => "ui-hint-close-label",
            Hint::Pick => "ui-hint-pick-label",
            Hint::Reject => "ui-hint-reject-label",
            Hint::Seek => "ui-hint-seek-label",
            Hint::Volume => "ui-hint-volume-label",
            Hint::TurnBack | Hint::TurnOn => return None,
        })
    }
}

/// The labels of the grid's hint line (shown when nothing is selected). The border keys (B, N) are named only while border
/// detection is on (`detection`): with it off they open the "Border detection is off" popup, which is no key to advertise.
pub fn grid_hint(detection: bool) -> Vec<Hint> {
    use Hint::{Arrows, Borders, Filters, NotBorder, Rate, Resize, Select, Turn, View};
    let mut parts = vec![Select, View, Rate, Turn, Arrows, Filters];
    if detection {
        parts.extend([Borders, NotBorder]);
    }
    parts.push(Resize);
    parts
}

/// The labels of the viewer's hint line for what it shows.
pub fn viewer_hint(media: Media, shown: Shown) -> Vec<Hint> {
    use Hint::{
        Borders, Close, FindSimilar, Hide, Loupe, Mute, NotBorder, OneToOne, Pick, Play, Rate, RealSize, Reject, Seek,
        Step, TurnBack, TurnOn, Volume, Zoom,
    };
    let mut parts = vec![Step];
    match media {
        Media::Video => parts.extend([Play, Mute, Seek, Volume]),
        Media::Animated => parts.push(Play),
        Media::Still => {}
    }
    parts.extend([Rate, Pick, Reject, TurnBack, TurnOn]);
    if media == Media::Still {
        parts.extend([Zoom, OneToOne, RealSize, Loupe, Borders, FindSimilar]);
        if shown.has_borders {
            parts.push(NotBorder);
        }
    }
    parts.extend([Hide, Close]);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Mods = Mods { ctrl: false, shift: false, alt: false, meta: false };
    const CTRL: Mods = Mods { ctrl: true, ..NONE };
    const SHIFT: Mods = Mods { shift: true, ..NONE };
    const ALT: Mods = Mods { alt: true, ..NONE };
    const META: Mods = Mods { meta: true, ..NONE };
    const STILL: Shown = Shown { has_borders: false, still: true, video: false };

    #[test]
    fn the_arrows_move_the_grid_with_or_without_a_selection() {
        assert_eq!(grid(Key::Left, NONE, false), Some(GridKey::Step { dx: -1, dy: 0 }));
        assert_eq!(grid(Key::Down, NONE, true), Some(GridKey::Step { dx: 0, dy: 1 }));
    }

    #[test]
    fn keys_that_act_on_the_selection_need_one() {
        assert_eq!(grid(Key::Enter, NONE, false), None);
        assert_eq!(grid(Key::Enter, NONE, true), Some(GridKey::Open));
        assert_eq!(grid(Key::Digit(5), NONE, false), None);
        assert_eq!(grid(Key::Digit(5), NONE, true), Some(GridKey::Rate(5)));
        assert_eq!(grid(Key::Letter('N'), NONE, false), None);
    }

    #[test]
    fn a_ctrl_alt_or_meta_chord_is_not_the_plain_letter_or_digit() {
        let bordered = Shown { has_borders: true, ..STILL };
        let video = Shown { has_borders: false, still: false, video: true };
        for mods in [CTRL, ALT, META] {
            for key in [Key::Letter('R'), Key::Letter('N'), Key::Letter('B'), Key::Letter('F'), Key::Digit(5)] {
                assert_eq!(grid(key, mods, true), None, "{key:?} with {mods:?} in the grid");
            }
            for key in [Key::Letter('P'), Key::Letter('X'), Key::Letter('Q'), Key::Letter('U'), Key::Letter('E')] {
                assert_eq!(grid(key, mods, true), None, "{key:?} with {mods:?} in the grid");
                assert_eq!(viewer(key, mods, bordered), None, "{key:?} with {mods:?} in the viewer");
            }
            for key in [Key::Letter('R'), Key::Letter('N'), Key::Letter('B'), Key::Letter('L'), Key::Letter('H')] {
                assert_eq!(viewer(key, mods, bordered), None, "{key:?} with {mods:?} in the viewer");
            }
            assert_eq!(viewer(Key::Digit(5), mods, STILL), None, "a digit with {mods:?} in the viewer");
            assert_eq!(viewer(Key::Letter('Z'), mods, STILL), None, "Z with {mods:?} in the viewer");
            assert_eq!(viewer(Key::Letter('S'), mods, STILL), None, "S with {mods:?} in the viewer");
            assert_eq!(viewer(Key::Letter('K'), mods, video), None, "K with {mods:?} in the viewer");
            assert_eq!(viewer(Key::Letter('M'), mods, video), None, "M with {mods:?} in the viewer");
            assert_eq!(panel(Key::Letter('Z'), mods), None, "Z with {mods:?} in a panel");
        }
    }

    #[test]
    fn j_l_and_the_signs_seek_and_change_the_volume_on_a_video_and_zoom_or_loupe_on_a_still() {
        let video = Shown { has_borders: false, still: false, video: true };
        let animated = Shown { has_borders: false, still: false, video: false };
        assert_eq!(viewer(Key::Letter('J'), NONE, video), Some(Viewer::Seek { forward: false }));
        assert_eq!(viewer(Key::Letter('L'), NONE, video), Some(Viewer::Seek { forward: true }));
        assert_eq!(viewer(Key::Plus, NONE, video), Some(Viewer::Volume { up: true }));
        assert_eq!(viewer(Key::Minus, SHIFT, video), Some(Viewer::Volume { up: false }));
        assert_eq!(viewer(Key::Letter('L'), NONE, STILL), Some(Viewer::Loupe));
        assert_eq!(viewer(Key::Plus, NONE, STILL), Some(Viewer::ZoomIn));
        assert_eq!(viewer(Key::Letter('J'), NONE, STILL), None, "J seeks a video only");
        assert_eq!(viewer(Key::Letter('J'), NONE, animated), None, "an animation has no seek");
        assert_eq!(viewer(Key::Plus, NONE, animated), None, "an animation has no zoom or volume");
        assert_eq!(viewer(Key::Letter('L'), CTRL, video), None, "a Ctrl chord on L is not the seek");
        assert!(Viewer::Seek { forward: true }.repeats());
        assert!(Viewer::Volume { up: false }.repeats());
    }

    #[test]
    fn shift_is_not_a_chord_for_a_letter() {
        assert_eq!(grid(Key::Letter('F'), SHIFT, true), Some(GridKey::Filters));
        assert_eq!(panel(Key::Letter('Z'), SHIFT), Some(Panel::OneToOne));
    }

    #[test]
    fn digits_past_five_are_not_ratings() {
        assert_eq!(grid(Key::Digit(7), NONE, true), None);
        assert_eq!(viewer(Key::Digit(7), NONE, STILL), None);
    }

    #[test]
    fn ctrl_plus_and_minus_resize_the_grid_and_plain_ones_do_nothing() {
        assert_eq!(grid(Key::Plus, CTRL, false), Some(GridKey::Resize { grow: true }));
        assert_eq!(grid(Key::Minus, CTRL, false), Some(GridKey::Resize { grow: false }));
        assert_eq!(grid(Key::Plus, NONE, false), None);
    }

    #[test]
    fn r_turns_back_or_forward_by_shift() {
        assert_eq!(grid(Key::Letter('R'), NONE, true), Some(GridKey::Turn { forward: false }));
        assert_eq!(grid(Key::Letter('R'), SHIFT, true), Some(GridKey::Turn { forward: true }));
        assert_eq!(viewer(Key::Letter('R'), SHIFT, STILL), Some(Viewer::Turn { forward: true }));
    }

    #[test]
    fn the_viewer_keys_that_depend_on_the_item() {
        let video = Shown { has_borders: false, still: false, video: true };
        assert_eq!(viewer(Key::Letter('K'), NONE, STILL), None);
        assert_eq!(viewer(Key::Letter('K'), NONE, video), Some(Viewer::PlayPause));
        assert_eq!(viewer(Key::Letter('M'), NONE, STILL), None);
        assert_eq!(viewer(Key::Letter('M'), NONE, video), Some(Viewer::Mute));
        assert_eq!(viewer(Key::Letter('N'), NONE, STILL), None);
        let bordered = Shown { has_borders: true, ..STILL };
        assert_eq!(viewer(Key::Letter('N'), NONE, bordered), Some(Viewer::MarkBorder));
        // Find similar is the still image's: the mouse's button for it has a key too.
        assert_eq!(viewer(Key::Letter('S'), NONE, STILL), Some(Viewer::FindSimilar));
        assert_eq!(viewer(Key::Letter('S'), NONE, video), None);
    }

    #[test]
    fn enter_and_escape_close_the_viewer_and_space_steps_on() {
        assert_eq!(viewer(Key::Escape, NONE, STILL), Some(Viewer::Close));
        assert_eq!(viewer(Key::Enter, NONE, STILL), Some(Viewer::Close));
        assert_eq!(viewer(Key::Space, NONE, STILL), Some(Viewer::Step { forward: true }));
        assert_eq!(viewer(Key::Backspace, NONE, STILL), Some(Viewer::Step { forward: false }));
    }

    #[test]
    fn the_grid_hint_names_every_key_it_handles() {
        use Hint::*;
        assert_eq!(grid_hint(true), [Select, View, Rate, Turn, Arrows, Filters, Borders, NotBorder, Resize]);
        // With detection off, B and N do nothing to advertise.
        assert_eq!(grid_hint(false), [Select, View, Rate, Turn, Arrows, Filters, Resize]);
    }

    /// The verdict and the fix mark have no letter keys: the rating bar's buttons set them, in the viewer and the grid.
    /// The letters do nothing in either, and the digits rate only 0 and 5.
    #[test]
    fn the_digits_one_to_four_are_the_rating_bar_icons_and_zero_and_five_rate() {
        for rating in [0, 5] {
            assert_eq!(grid(Key::Digit(rating), NONE, true), Some(GridKey::Rate(rating)));
            assert_eq!(viewer(Key::Digit(rating), NONE, STILL), Some(Viewer::Rate(rating)));
        }
        // 1 is ❌ (reject), 2 is ❔ (maybe), 3 is 🔨 (the fix mark), 4 is ✔️ (pick).
        assert_eq!(grid(Key::Digit(1), NONE, true), Some(GridKey::SetVerdict(Verdict::Reject)));
        assert_eq!(grid(Key::Digit(2), NONE, true), Some(GridKey::SetVerdict(Verdict::Maybe)));
        assert_eq!(grid(Key::Digit(3), NONE, true), Some(GridKey::ToggleFix));
        assert_eq!(grid(Key::Digit(4), NONE, true), Some(GridKey::SetVerdict(Verdict::Pick)));
        assert_eq!(viewer(Key::Digit(1), NONE, STILL), Some(Viewer::SetVerdict(Some(Verdict::Reject))));
        assert_eq!(viewer(Key::Digit(2), NONE, STILL), Some(Viewer::SetVerdict(Some(Verdict::Maybe))));
        assert_eq!(viewer(Key::Digit(3), NONE, STILL), Some(Viewer::ToggleFix));
        assert_eq!(viewer(Key::Digit(4), NONE, STILL), Some(Viewer::SetVerdict(Some(Verdict::Pick))));
        // Without a selected item the grid's icon keys do nothing; the viewer always has one.
        for digit in 1..=4 {
            assert_eq!(grid(Key::Digit(digit), NONE, false), None, "{digit} in the grid with no item");
        }
    }

    #[test]
    fn each_global_shortcut_has_its_own_sequence_with_ctrl_and_shift() {
        let sequences: alloc::collections::BTreeSet<&str> = Global::ALL.iter().map(|g| g.sequence()).collect();
        assert_eq!(sequences.len(), Global::ALL.len());
        assert!(sequences.iter().all(|s| s.starts_with("Ctrl+Shift+")));
    }

    #[test]
    fn the_panel_keys_close_step_and_pick() {
        assert_eq!(panel(Key::Escape, NONE), Some(Panel::Close));
        assert_eq!(panel(Key::Left, NONE), Some(Panel::Step { forward: false }));
        assert_eq!(panel(Key::Space, NONE), Some(Panel::Pick));
        assert_eq!(panel(Key::Letter('Z'), NONE), Some(Panel::OneToOne));
        assert_eq!(panel(Key::Letter('R'), NONE), None);
    }

    #[test]
    fn the_viewer_hint_follows_the_media() {
        use Hint::*;
        assert_eq!(
            viewer_hint(Media::Still, STILL),
            [
                Step,
                Rate,
                Pick,
                Reject,
                TurnBack,
                TurnOn,
                Zoom,
                OneToOne,
                RealSize,
                Loupe,
                Borders,
                FindSimilar,
                Hide,
                Close
            ]
        );
        let bordered = Shown { has_borders: true, ..STILL };
        assert!(viewer_hint(Media::Still, bordered).windows(2).any(|w| w == [NotBorder, Hide]));
        assert_eq!(
            viewer_hint(Media::Video, STILL),
            [Step, Play, Mute, Seek, Volume, Rate, Pick, Reject, TurnBack, TurnOn, Hide, Close]
        );
        assert_eq!(
            viewer_hint(Media::Animated, STILL),
            [Step, Play, Rate, Pick, Reject, TurnBack, TurnOn, Hide, Close]
        );
    }

    #[test]
    fn up_and_down_pick_and_reject_in_the_viewer() {
        assert_eq!(viewer(Key::Up, NONE, STILL), Some(Viewer::SetVerdict(Some(Verdict::Pick))));
        assert_eq!(viewer(Key::Down, NONE, STILL), Some(Viewer::SetVerdict(Some(Verdict::Reject))));
        // The verdicts with no arrow (maybe, the clear) have no key to name, so no hint.
        assert_eq!(Viewer::SetVerdict(Some(Verdict::Maybe)).hint(), None);
        assert_eq!(Viewer::SetVerdict(None).hint(), None);
        assert_eq!(Viewer::SetVerdict(Some(Verdict::Pick)).hint(), Some(Hint::Pick));
        assert_eq!(Hint::Pick.key_id(), "ui-hint-pick-key-viewer");
        assert_eq!(Hint::Reject.key_id(), "ui-hint-reject-key-viewer");
    }

    #[test]
    fn the_zoom_hint_names_the_keys_that_zoom() {
        // The hint's zoom is the keys' (a pinch zooms too): the wheel is the pictures' step, not a zoom.
        assert_eq!(viewer(Key::Plus, NONE, STILL), Some(Viewer::ZoomIn));
        assert_eq!(viewer(Key::Minus, NONE, STILL), Some(Viewer::ZoomOut));
        assert!(viewer_hint(Media::Still, STILL).contains(&Hint::Zoom));
    }

    #[test]
    fn an_arrow_space_enter_or_backspace_with_any_modifier_is_not_the_plain_key() {
        let arrows =
            [Key::Left, Key::Right, Key::Up, Key::Down, Key::Home, Key::End, Key::Enter, Key::Space, Key::Backspace];
        let bordered = Shown { has_borders: true, ..STILL };
        for mods in every_mods().into_iter().filter(|m| *m != NONE) {
            for key in arrows {
                assert_eq!(grid(key, mods, true), None, "{key:?} with {mods:?} in the grid");
                assert_eq!(viewer(key, mods, bordered), None, "{key:?} with {mods:?} in the viewer");
                assert_eq!(panel(key, mods), None, "{key:?} with {mods:?} in a panel");
            }
        }
    }

    #[test]
    fn escape_closes_the_viewer_with_any_modifier_and_enter_only_plain() {
        for mods in every_mods() {
            assert_eq!(viewer(Key::Escape, mods, STILL), Some(Viewer::Close), "Escape with {mods:?}");
        }
        assert_eq!(viewer(Key::Enter, CTRL, STILL), None);
        assert_eq!(viewer(Key::Enter, SHIFT, STILL), None);
        assert_eq!(viewer(Key::Enter, NONE, STILL), Some(Viewer::Close));
    }

    #[test]
    fn the_viewer_zoom_takes_ctrl_and_shift_but_not_alt_or_the_windows_key() {
        for mods in [NONE, CTRL, SHIFT] {
            assert_eq!(viewer(Key::Plus, mods, STILL), Some(Viewer::ZoomIn), "+ with {mods:?}");
            assert_eq!(viewer(Key::Minus, mods, STILL), Some(Viewer::ZoomOut), "- with {mods:?}");
        }
        for mods in [ALT, META] {
            assert_eq!(viewer(Key::Plus, mods, STILL), None, "+ with {mods:?}");
            assert_eq!(viewer(Key::Minus, mods, STILL), None, "- with {mods:?}");
        }
    }

    #[test]
    fn only_steps_and_row_size_repeat_in_the_grid() {
        let repeating =
            [GridKey::Step { dx: 1, dy: 0 }, GridKey::Resize { grow: true }, GridKey::Resize { grow: false }];
        for action in repeating {
            assert!(action.repeats(), "{action:?} repeats");
        }
        let once = [
            GridKey::Open,
            GridKey::Rate(5),
            GridKey::SetVerdict(Verdict::Pick),
            GridKey::ToggleFix,
            GridKey::Turn { forward: true },
            GridKey::Filters,
            GridKey::Borders,
            GridKey::MarkBorder,
            GridKey::First,
            GridKey::Last,
        ];
        for action in once {
            assert!(!action.repeats(), "{action:?} acts once per press");
        }
    }

    #[test]
    fn only_steps_and_zoom_repeat_in_the_viewer_and_panels() {
        let repeating =
            [Viewer::Step { forward: true }, Viewer::Step { forward: false }, Viewer::ZoomIn, Viewer::ZoomOut];
        for action in repeating {
            assert!(action.repeats(), "{action:?} repeats");
        }
        let once = [
            Viewer::Close,
            Viewer::Rate(0),
            Viewer::SetVerdict(Some(Verdict::Reject)),
            Viewer::SetVerdict(None),
            Viewer::ToggleFix,
            Viewer::Turn { forward: false },
            Viewer::RealSize,
            Viewer::Loupe,
            Viewer::Borders,
            Viewer::MarkBorder,
            Viewer::Hide,
            Viewer::PlayPause,
            Viewer::Mute,
            Viewer::FindSimilar,
        ];
        for action in once {
            assert!(!action.repeats(), "{action:?} acts once per press");
        }
        assert!(Panel::Step { forward: false }.repeats());
        for action in [Panel::Close, Panel::Pick, Panel::OneToOne] {
            assert!(!action.repeats(), "{action:?} acts once per press");
        }
    }

    /// Every key the maps read, and each `Key::Digit` and `Key::Letter` the keys can make.
    fn every_key() -> Vec<Key> {
        let mut keys = vec![
            Key::Left,
            Key::Right,
            Key::Up,
            Key::Down,
            Key::Home,
            Key::End,
            Key::Enter,
            Key::Escape,
            Key::Backspace,
            Key::Space,
            Key::Plus,
            Key::Minus,
        ];
        keys.extend((0..=9u8).map(Key::Digit));
        keys.extend(('A'..='Z').map(Key::Letter));
        keys
    }

    /// Every combination of the four modifiers.
    fn every_mods() -> Vec<Mods> {
        (0..16u8)
            .map(|bits| Mods { ctrl: bits & 1 != 0, shift: bits & 2 != 0, alt: bits & 4 != 0, meta: bits & 8 != 0 })
            .collect()
    }

    /// The grid's line is the keys' hints: every action a key produces has its label listed, and every listed label
    /// is produced by a key, except the pointer's (a click selects). Swept over every key, modifier and state.
    #[test]
    fn the_grid_line_names_every_key_and_only_those() {
        use Hint::*;
        let listed = grid_hint(true);
        let mut produced = Vec::new();
        for key in every_key() {
            for mods in every_mods() {
                for has_current in [false, true] {
                    // Home and End produce an action the line does not name, as the `GridKey::hint` doc says.
                    if let Some(hint) = grid(key, mods, has_current).and_then(GridKey::hint) {
                        produced.push(hint);
                    }
                }
            }
        }
        for hint in &produced {
            assert!(listed.contains(hint), "{hint:?} is a grid key's label, but the line does not name it");
        }
        for hint in &listed {
            assert!(
                produced.contains(hint) || *hint == Select,
                "{hint:?} is named in the line, but no key produces it"
            );
        }
    }

    /// The viewer's line is the keys' hints for each media and border state. A key's label must be listed; a listed
    /// label must be produced. Two kinds are exempt, each named here: the pointer's (a double-click views at 1:1), and
    /// Borders, Loupe, Zoom and RealSize, whose keys still work on a video or an animation, which the line names for
    /// stills only.
    #[test]
    fn the_viewer_line_names_every_key_and_only_those() {
        use Hint::*;
        let pointer_only = [OneToOne];
        let named_for_stills_only = [Borders, Loupe, Zoom, RealSize];
        for media in [Media::Still, Media::Animated, Media::Video] {
            // Only a still has borders (the viewer's `hasBorders` is still-only), so only a still is swept with them.
            let border_states: &[bool] = if media == Media::Still { &[false, true] } else { &[false] };
            for &has_borders in border_states {
                let shown = Shown { has_borders, still: media == Media::Still, video: media == Media::Video };
                let line = viewer_hint(media, shown);
                let mut produced = Vec::new();
                for key in every_key() {
                    for mods in every_mods() {
                        if let Some(action) = viewer(key, mods, shown) {
                            produced.extend(action.hint());
                        }
                    }
                }
                for hint in &produced {
                    let exempt = media != Media::Still && named_for_stills_only.contains(hint);
                    assert!(
                        line.contains(hint) || exempt,
                        "{hint:?} is a viewer key for {media:?} (borders {has_borders}), but the line does not name it"
                    );
                }
                for hint in &line {
                    assert!(
                        produced.contains(hint) || pointer_only.contains(hint),
                        "{hint:?} is named for {media:?} (borders {has_borders}), but no key produces it"
                    );
                }
            }
        }
    }
}
