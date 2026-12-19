//! The window's panels: whether the filter bar is open, whether the borders are shown, whether the viewer is
//! open (the grid's keys are the viewer's while it is), whether dev mode is on (the log view's button and key), and which
//! modal panels are open, in the order they opened. A change reports what changed, so the desktop shows it and
//! remembers the borders' setting; setting a flag to the value it has is no change. Nothing here calls Qt.
//!
//! The modal panels' open state is the QML's: each panel reports its opening and its closing (`PanelOpened`,
//! `PanelClosed`), and this only mirrors them, for the global keys' rule (`Controller`'s `Global`). The mirror is an
//! ordered set: a kind is in it at most once, so it holds at most [`PanelKind::ALL`]'s length by construction, whatever
//! the QML reports twice or never.
use alloc::vec;
use alloc::vec::Vec;

use pg_model::filter_style::FilterStyle;
use serde::{Deserialize, Serialize};

/// A modal panel: one that takes the keys while it is open (a dialog, a menu, an overlay; not the viewer, whose keys are
/// its own by `SetViewerOpen`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PanelKind {
    /// The inbox panel.
    Inbox,
    /// The log panel.
    Log,
    /// The library panel.
    Library,
    /// The dialog that saves a view.
    SaveViewDialog,
    /// The views menu.
    ViewsMenu,
    /// The folder picker.
    FolderPicker,
    /// The Yandex panel.
    Yandex,
    /// The Yandex preview panel.
    YandexPreview,
    /// A confirmation dialog: the cut, remove, discard and delete-view ones (`ConfirmDialog.qml`). Each asks before
    /// something is lost, and takes the keys while it is open, as the other dialogs do.
    Confirm,
}

impl PanelKind {
    /// Every kind, in the order of the enum `Kind` in PanelKind.qml (its codes are these positions).
    pub const ALL: [PanelKind; 9] = [
        PanelKind::Inbox,
        PanelKind::Log,
        PanelKind::Library,
        PanelKind::SaveViewDialog,
        PanelKind::ViewsMenu,
        PanelKind::FolderPicker,
        PanelKind::Yandex,
        PanelKind::YandexPreview,
        PanelKind::Confirm,
    ];

    /// Whether the global keys switch between it and its sibling (the inbox and the log view); the other modals take
    /// every key while they are open.
    pub fn is_switchable(self) -> bool {
        matches!(self, PanelKind::Inbox | PanelKind::Log)
    }
}

/// A request about a panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// The user toggled the filter bar. (The start's state is `Start`, never an event.)
    ToggleFilters,
    /// The user toggled the borders: the controller saves the choice (`Command::SaveShowBorders`).
    ToggleBorders,
    /// The viewer opened or closed.
    SetViewerOpen(bool),
    /// Dev mode on or off, set by the global shortcut (the start's state is `Start`). The shortcut's own command saves it
    /// (`Command::SaveDevMode`); this event alone saves nothing.
    SetDevMode(bool),
    /// A modal panel opened. One of a kind already open moves to the top (it is the newest open), never in twice.
    PanelOpened(PanelKind),
    /// A modal panel closed: that kind leaves the panels open, wherever it is among them.
    PanelClosed(PanelKind),
    /// The QML window was reloaded (a dev build's live reload). The new window has no modal panel open, and teardown
    /// reports no close, so the mirror is cleared to that: each panel the new window opens reports itself again.
    WindowReloaded,
    /// The user chose a filter style (the panel's style menu). The window saves the choice itself; this event sets the
    /// style the core holds for the run, which a start's `--filter-style` may have set and the choice replaces.
    SetFilterStyle(FilterStyle),
}

/// A panel's flag that changed, with its new value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    /// The filter bar opened or closed.
    FiltersOpen(bool),
    /// The borders are shown or hidden.
    ShowBorders(bool),
    /// The viewer is open or closed.
    ViewerOpen(bool),
    /// Developer mode is on or off.
    DevMode(bool),
    /// The filter panel's style is now this one.
    FilterStyle(FilterStyle),
}

/// The panels' flags, as the core holds them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Panels {
    filters_open: bool,
    show_borders: bool,
    viewer_open: bool,
    dev_mode: bool,
    filter_style: FilterStyle,
    /// The modal panels open, oldest first: an ordered set, each kind at most once.
    modals: Vec<PanelKind>,
}

impl Panels {
    /// Whether the filter bar is open.
    pub fn filters_open(&self) -> bool {
        self.filters_open
    }

    /// Whether the borders are shown.
    pub fn show_borders(&self) -> bool {
        self.show_borders
    }

    /// Whether the viewer is open.
    pub fn viewer_open(&self) -> bool {
        self.viewer_open
    }

    /// Whether dev mode is on: the log view can be opened.
    pub fn dev_mode(&self) -> bool {
        self.dev_mode
    }

    /// The filter panel's style for this run (the preferences', or a start's `--filter-style`).
    pub fn filter_style(&self) -> FilterStyle {
        self.filter_style
    }

    /// The modal panels open, oldest first, each kind once.
    pub fn modals(&self) -> &[PanelKind] {
        &self.modals
    }

    /// Whether a modal panel of this kind is open.
    pub fn is_open(&self, kind: PanelKind) -> bool {
        self.modals.contains(&kind)
    }

    /// The panels as a window starts with them: the filter bar, the borders, dev mode and the filter style as the start says
    /// (no change is reported for the start's own state).
    pub fn starting(filters_open: bool, show_borders: bool, dev_mode: bool, filter_style: FilterStyle) -> Panels {
        Panels { filters_open, show_borders, dev_mode, filter_style, ..Panels::default() }
    }

    /// Apply `event`; the changes it makes, in order (none when a flag already has the value).
    pub fn update(&mut self, event: Event) -> Vec<Change> {
        match event {
            Event::ToggleFilters => self.set_filters(!self.filters_open),
            Event::ToggleBorders => self.set_borders(!self.show_borders),
            Event::SetViewerOpen(on) => self.set_viewer(on),
            Event::SetDevMode(on) => self.set_dev_mode(on),
            Event::SetFilterStyle(style) => self.set_filter_style(style),
            Event::PanelOpened(kind) => {
                self.modals.retain(|k| *k != kind);
                self.modals.push(kind);
                Vec::new()
            }
            Event::PanelClosed(kind) => {
                self.modals.retain(|k| *k != kind);
                Vec::new()
            }
            Event::WindowReloaded => {
                self.modals.clear();
                Vec::new()
            }
        }
    }

    fn set_viewer(&mut self, on: bool) -> Vec<Change> {
        if self.viewer_open == on {
            return Vec::new();
        }
        self.viewer_open = on;
        vec![Change::ViewerOpen(on)]
    }

    fn set_filters(&mut self, on: bool) -> Vec<Change> {
        if self.filters_open == on {
            return Vec::new();
        }
        self.filters_open = on;
        vec![Change::FiltersOpen(on)]
    }

    fn set_borders(&mut self, on: bool) -> Vec<Change> {
        if self.show_borders == on {
            return Vec::new();
        }
        self.show_borders = on;
        vec![Change::ShowBorders(on)]
    }

    fn set_dev_mode(&mut self, on: bool) -> Vec<Change> {
        if self.dev_mode == on {
            return Vec::new();
        }
        self.dev_mode = on;
        vec![Change::DevMode(on)]
    }

    fn set_filter_style(&mut self, style: FilterStyle) -> Vec<Change> {
        if self.filter_style == style {
            return Vec::new();
        }
        self.filter_style = style;
        vec![Change::FilterStyle(style)]
    }
}
