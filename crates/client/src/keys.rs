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
    /// 0–5 on the selected item.
    Rate(u8),
    /// P, X or Q (pick, reject, maybe) sets the selected item's verdict; U (`None`) clears it.
    SetVerdict(Option<Verdict>),
    /// E: mark or unmark the selected item as needing work.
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
    /// 0–5 rate the shown item.
    Rate(u8),
    /// P, X or Q (pick, reject, maybe) sets the shown item's verdict; U (`None`) clears it.
    SetVerdict(Option<Verdict>),
    /// E: mark or unmark the shown item as needing work.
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
}

/// The hint that names the verdict key that sets `verdict` (`None`: the clear key).
fn verdict_hint(verdict: Option<Verdict>) -> Hint {
    match verdict {
        Some(Verdict::Pick) => Hint::Pick,
        Some(Verdict::Reject) => Hint::Reject,
        Some(Verdict::Maybe) => Hint::Maybe,
        None => Hint::ClearVerdict,
    }
}

impl GridKey {
    /// The hint that names this action's key in the grid's line, or `None` for an action the line does not name (Home
    /// and End: the arrows move the selection, and the line says so).
    pub fn hint(self) -> Option<Hint> {
        match self {
            GridKey::Resize { .. } => Some(Hint::Resize),
            GridKey::Step { .. } => Some(Hint::Arrows),
            GridKey::Open => Some(Hint::View),
            GridKey::Rate(_) => Some(Hint::Rate),
            GridKey::SetVerdict(verdict) => Some(verdict_hint(verdict)),
            GridKey::ToggleFix => Some(Hint::Fix),
            GridKey::Turn { .. } => Some(Hint::Turn),
            GridKey::Filters => Some(Hint::Filters),
            GridKey::Borders => Some(Hint::Borders),
            GridKey::MarkBorder => Some(Hint::NotBorder),
            GridKey::First | GridKey::Last => None,
        }
    }
}

impl Viewer {
    /// The hint that names this action's key in the viewer's line. Up and Down pick and reject, and the line names them
    /// as "↑ P" and "↓ X"; the digits rate by the line's "0–5".
    pub fn hint(self) -> Hint {
        match self {
            Viewer::Close => Hint::Close,
            Viewer::Step { .. } => Hint::Step,
            Viewer::Rate(_) => Hint::Rate,
            Viewer::SetVerdict(verdict) => verdict_hint(verdict),
            Viewer::ToggleFix => Hint::Fix,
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
        }
    }
}

/// The grid's action for a key, given whether an item is selected (the keys that act on it need one).
pub fn grid(key: Key, mods: Mods, has_current: bool) -> Option<GridKey> {
    Some(match key {
        Key::Plus if mods.ctrl => GridKey::Resize { grow: true },
        Key::Minus if mods.ctrl => GridKey::Resize { grow: false },
        Key::Left => GridKey::Step { dx: -1, dy: 0 },
        Key::Right => GridKey::Step { dx: 1, dy: 0 },
        Key::Up => GridKey::Step { dx: 0, dy: -1 },
        Key::Down => GridKey::Step { dx: 0, dy: 1 },
        Key::Home => GridKey::First,
        Key::End => GridKey::Last,
        Key::Enter | Key::Space if has_current => GridKey::Open,
        // A letter or digit acts only when `Mods::plain` holds: a Ctrl, Alt or Meta chord (Ctrl+R, Alt+R, Ctrl+digit) does
        // nothing here.
        Key::Digit(n) if n <= 5 && has_current && mods.plain() => GridKey::Rate(n),
        Key::Letter('P') if has_current && mods.plain() => GridKey::SetVerdict(Some(Verdict::Pick)),
        Key::Letter('X') if has_current && mods.plain() => GridKey::SetVerdict(Some(Verdict::Reject)),
        Key::Letter('Q') if has_current && mods.plain() => GridKey::SetVerdict(Some(Verdict::Maybe)),
        Key::Letter('U') if has_current && mods.plain() => GridKey::SetVerdict(None),
        Key::Letter('E') if has_current && mods.plain() => GridKey::ToggleFix,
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
        Key::Escape | Key::Enter => Viewer::Close,
        Key::Left | Key::Backspace => Viewer::Step { forward: false },
        Key::Right | Key::Space => Viewer::Step { forward: true },
        Key::Up => Viewer::SetVerdict(Some(Verdict::Pick)),
        Key::Down => Viewer::SetVerdict(Some(Verdict::Reject)),
        // As in the grid, a letter or digit acts only under `Mods::plain`.
        Key::Digit(n) if n <= 5 && mods.plain() => Viewer::Rate(n),
        Key::Letter('P') if mods.plain() => Viewer::SetVerdict(Some(Verdict::Pick)),
        Key::Letter('X') if mods.plain() => Viewer::SetVerdict(Some(Verdict::Reject)),
        Key::Letter('Q') if mods.plain() => Viewer::SetVerdict(Some(Verdict::Maybe)),
        Key::Letter('U') if mods.plain() => Viewer::SetVerdict(None),
        Key::Letter('E') if mods.plain() => Viewer::ToggleFix,
        Key::Letter('R') if mods.plain() => Viewer::Turn { forward: mods.shift },
        Key::Letter('Z') if mods.plain() => Viewer::RealSize,
        Key::Plus => Viewer::ZoomIn,
        Key::Minus => Viewer::ZoomOut,
        Key::Letter('L') if mods.plain() => Viewer::Loupe,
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

/// The panels' action for a key and its modifiers (which panel has the focus decides what it does).
pub fn panel(key: Key, mods: Mods) -> Option<Panel> {
    Some(match key {
        Key::Escape => Panel::Close,
        Key::Left => Panel::Step { forward: false },
        Key::Right => Panel::Step { forward: true },
        Key::Space => Panel::Pick,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    /// The grid's hint line.
    Grid,
    /// The viewer's hint line.
    Viewer,
}

impl Line {
    /// Both lines.
    pub const ALL: [Line; 2] = [Line::Grid, Line::Viewer];
}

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
    /// Pick the item (P).
    Pick,
    /// Reject the item (X).
    Reject,
    /// Mark the item as maybe (Q).
    Maybe,
    /// Clear the item's verdict (U).
    ClearVerdict,
    /// Mark or unmark the item as needing work (E).
    Fix,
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
}

impl Hint {
    /// Every label.
    pub const ALL: [Hint; 26] = [
        Hint::Select,
        Hint::View,
        Hint::Rate,
        Hint::Pick,
        Hint::Reject,
        Hint::Maybe,
        Hint::ClearVerdict,
        Hint::Fix,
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
    ];

    /// The entry of `locales/en/ui.ftl` that words this label's key on `line`. Most keys are the same on both lines, so
    /// their arms ignore the line; Pick and Reject differ (the viewer's Up and Down), so each has an arm per line.
    pub fn key_id(self, line: Line) -> &'static str {
        match (self, line) {
            (Hint::Select, _) => "ui-hint-select-key",
            (Hint::View, _) => "ui-hint-view-key",
            (Hint::Rate, _) => "ui-hint-rate-key",
            (Hint::Turn, _) => "ui-hint-turn-key",
            (Hint::Arrows, _) => "ui-hint-arrows-key",
            (Hint::Filters, _) => "ui-hint-filters-key",
            (Hint::Borders, _) => "ui-hint-borders-key",
            (Hint::NotBorder, _) => "ui-hint-not-border-key",
            (Hint::Resize, _) => "ui-hint-resize-key",
            (Hint::Step, _) => "ui-hint-step-key",
            (Hint::Play, _) => "ui-hint-play-key",
            (Hint::Mute, _) => "ui-hint-mute-key",
            (Hint::Pick, Line::Grid) => "ui-hint-pick-key-grid",
            (Hint::Pick, Line::Viewer) => "ui-hint-pick-key-viewer",
            (Hint::Reject, Line::Grid) => "ui-hint-reject-key-grid",
            (Hint::Reject, Line::Viewer) => "ui-hint-reject-key-viewer",
            (Hint::Maybe, _) => "ui-hint-maybe-key",
            (Hint::ClearVerdict, _) => "ui-hint-clear-verdict-key",
            (Hint::Fix, _) => "ui-hint-fix-key",
            (Hint::TurnBack, _) => "ui-hint-turn-back-key",
            (Hint::TurnOn, _) => "ui-hint-turn-on-key",
            (Hint::Zoom, _) => "ui-hint-zoom-key",
            (Hint::OneToOne, _) => "ui-hint-one-to-one-key",
            (Hint::RealSize, _) => "ui-hint-real-size-key",
            (Hint::Loupe, _) => "ui-hint-loupe-key",
            (Hint::FindSimilar, _) => "ui-hint-find-similar-key",
            (Hint::Hide, _) => "ui-hint-hide-key",
            (Hint::Close, _) => "ui-hint-close-key",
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
            Hint::Maybe => "ui-hint-maybe-label",
            Hint::ClearVerdict => "ui-hint-clear-verdict-label",
            Hint::Fix => "ui-hint-fix-label",
            Hint::TurnBack | Hint::TurnOn => return None,
        })
    }
}

/// The labels of the grid's hint line (shown when nothing is selected). The border keys (B, N) are named only while border
/// detection is on (`detection`): with it off they open the "Border detection is off" popup, which is no key to advertise.
pub fn grid_hint(detection: bool) -> Vec<Hint> {
    use Hint::*;
    let mut parts = vec![Select, View, Rate, Pick, Reject, Maybe, ClearVerdict, Fix, Turn, Arrows, Filters];
    if detection {
        parts.extend([Borders, NotBorder]);
    }
    parts.push(Resize);
    parts
}

/// The labels of the viewer's hint line for what it shows.
pub fn viewer_hint(media: Media, shown: Shown) -> Vec<Hint> {
    use Hint::*;
    let mut parts = vec![Step];
    match media {
        Media::Video => parts.extend([Play, Mute]),
        Media::Animated => parts.push(Play),
        Media::Still => {}
    }
    parts.extend([Rate, Pick, Reject, Maybe, ClearVerdict, Fix, TurnBack, TurnOn]);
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
        assert_eq!(grid(Key::Digit(3), NONE, false), None);
        assert_eq!(grid(Key::Digit(3), NONE, true), Some(GridKey::Rate(3)));
        assert_eq!(grid(Key::Letter('N'), NONE, false), None);
    }

    #[test]
    fn a_ctrl_alt_or_meta_chord_is_not_the_plain_letter_or_digit() {
        let bordered = Shown { has_borders: true, ..STILL };
        let video = Shown { has_borders: false, still: false, video: true };
        for mods in [CTRL, ALT, META] {
            for key in [Key::Letter('R'), Key::Letter('N'), Key::Letter('B'), Key::Letter('F'), Key::Digit(3)] {
                assert_eq!(grid(key, mods, true), None, "{key:?} with {mods:?} in the grid");
            }
            for key in [Key::Letter('P'), Key::Letter('X'), Key::Letter('Q'), Key::Letter('U'), Key::Letter('E')] {
                assert_eq!(grid(key, mods, true), None, "{key:?} with {mods:?} in the grid");
                assert_eq!(viewer(key, mods, bordered), None, "{key:?} with {mods:?} in the viewer");
            }
            for key in [Key::Letter('R'), Key::Letter('N'), Key::Letter('B'), Key::Letter('L'), Key::Letter('H')] {
                assert_eq!(viewer(key, mods, bordered), None, "{key:?} with {mods:?} in the viewer");
            }
            assert_eq!(viewer(Key::Digit(3), mods, STILL), None, "a digit with {mods:?} in the viewer");
            assert_eq!(viewer(Key::Letter('Z'), mods, STILL), None, "Z with {mods:?} in the viewer");
            assert_eq!(viewer(Key::Letter('S'), mods, STILL), None, "S with {mods:?} in the viewer");
            assert_eq!(viewer(Key::Letter('K'), mods, video), None, "K with {mods:?} in the viewer");
            assert_eq!(viewer(Key::Letter('M'), mods, video), None, "M with {mods:?} in the viewer");
            assert_eq!(panel(Key::Letter('Z'), mods), None, "Z with {mods:?} in a panel");
        }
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
        assert_eq!(
            grid_hint(true),
            [
                Select,
                View,
                Rate,
                Pick,
                Reject,
                Maybe,
                ClearVerdict,
                Fix,
                Turn,
                Arrows,
                Filters,
                Borders,
                NotBorder,
                Resize,
            ]
        );
        // With detection off, B and N do nothing to advertise.
        assert_eq!(
            grid_hint(false),
            [Select, View, Rate, Pick, Reject, Maybe, ClearVerdict, Fix, Turn, Arrows, Filters, Resize]
        );
    }

    /// The verdict keys act on the grid's selection only, and the viewer's keys need no selection: P, X and Q set a
    /// verdict, U clears it, E toggles the fix mark.
    #[test]
    fn the_verdict_keys_set_the_verdict_and_the_fix_mark() {
        assert_eq!(grid(Key::Letter('P'), NONE, false), None);
        assert_eq!(grid(Key::Letter('P'), NONE, true), Some(GridKey::SetVerdict(Some(Verdict::Pick))));
        assert_eq!(grid(Key::Letter('X'), NONE, true), Some(GridKey::SetVerdict(Some(Verdict::Reject))));
        assert_eq!(grid(Key::Letter('Q'), NONE, true), Some(GridKey::SetVerdict(Some(Verdict::Maybe))));
        assert_eq!(grid(Key::Letter('U'), NONE, true), Some(GridKey::SetVerdict(None)));
        assert_eq!(grid(Key::Letter('E'), NONE, true), Some(GridKey::ToggleFix));
        assert_eq!(viewer(Key::Letter('P'), NONE, STILL), Some(Viewer::SetVerdict(Some(Verdict::Pick))));
        assert_eq!(viewer(Key::Letter('X'), NONE, STILL), Some(Viewer::SetVerdict(Some(Verdict::Reject))));
        assert_eq!(viewer(Key::Letter('U'), NONE, STILL), Some(Viewer::SetVerdict(None)));
        assert_eq!(viewer(Key::Letter('E'), NONE, STILL), Some(Viewer::ToggleFix));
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
                Maybe,
                ClearVerdict,
                Fix,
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
            [
                Step,
                Play,
                Mute,
                Rate,
                Pick,
                Reject,
                Maybe,
                ClearVerdict,
                Fix,
                TurnBack,
                TurnOn,
                Hide,
                Close,
            ]
        );
        assert_eq!(
            viewer_hint(Media::Animated, STILL),
            [Step, Play, Rate, Pick, Reject, Maybe, ClearVerdict, Fix, TurnBack, TurnOn, Hide, Close]
        );
    }

    #[test]
    fn up_and_down_pick_and_reject_in_the_viewer() {
        assert_eq!(viewer(Key::Up, NONE, STILL), Some(Viewer::SetVerdict(Some(Verdict::Pick))));
        assert_eq!(viewer(Key::Down, NONE, STILL), Some(Viewer::SetVerdict(Some(Verdict::Reject))));
        assert_eq!(viewer(Key::Digit(4), NONE, STILL), Some(Viewer::Rate(4)));
        assert_eq!(Viewer::SetVerdict(Some(Verdict::Pick)).hint(), Hint::Pick);
        assert_eq!(Hint::Pick.key_id(Line::Viewer), "ui-hint-pick-key-viewer");
        assert_eq!(Hint::Reject.key_id(Line::Viewer), "ui-hint-reject-key-viewer");
        assert_eq!(Hint::Pick.key_id(Line::Grid), "ui-hint-pick-key-grid");
    }

    #[test]
    fn the_zoom_hint_names_the_keys_that_zoom() {
        // The hint's zoom is the keys' (a pinch zooms too): the wheel is the pictures' step, not a zoom.
        assert_eq!(viewer(Key::Plus, NONE, STILL), Some(Viewer::ZoomIn));
        assert_eq!(viewer(Key::Minus, NONE, STILL), Some(Viewer::ZoomOut));
        assert!(viewer_hint(Media::Still, STILL).contains(&Hint::Zoom));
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
                            produced.push(action.hint());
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
