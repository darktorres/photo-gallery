//! The grid's input policy: which item is current, and what a grid key does with it. The key map decides what a
//! key means (`keys::grid`); this says what the desktop must do about it. A step to a neighbour needs the model's layout,
//! so it is a command the desktop resolves; the first and the last item are known from the count, so they are resolved
//! here. Facts about the list come in as events. Nothing here calls Qt.

use alloc::vec;
use alloc::vec::Vec;

use crate::keys::GridKey;
use serde::{Deserialize, Serialize};

/// A fact about the grid, reported by the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// A grid key, already decided by the key map (`keys::grid`) against the current item.
    Key(GridKey),
    /// The current item changed (`None`: no item is current).
    CurrentChanged(Option<usize>),
    /// A list of `count` items is shown.
    ListShown {
        /// How many items are shown.
        count: usize,
    },
}

/// What the desktop does for a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    /// Select this item and scroll it into view.
    Select(usize),
    /// Select the neighbour of the current item `dx` columns and `dy` rows away: the model's layout resolves it.
    Step {
        /// Columns away.
        dx: i32,
        /// Rows away.
        dy: i32,
    },
    /// An action on the current item (rate, turn, mark its border, open the viewer): the controller resolves it on the
    /// model's lane (`Command::OnCurrent`), since the current item here may lag a step that is still queued.
    Act(GridKey),
    /// Not the grid's to decide: the size or the panels take it (`Shell` passes it on).
    Forward(GridKey),
}

/// The grid's current item and the list's count, as the core knows them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Input {
    current: Option<usize>,
    count: usize,
}

impl Input {
    /// The current item, if one is selected.
    pub fn current(&self) -> Option<usize> {
        self.current
    }

    /// Whether a grid key that acts on the current item applies (the key map asks this).
    pub fn has_current(&self) -> bool {
        self.current.is_some()
    }

    /// Whether the list shown has no items.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The item a viewer step from `from` by `d` lands on, clamped to the list.
    pub fn viewer_step(&self, from: usize, d: i32) -> usize {
        let last = i64::try_from(self.count.saturating_sub(1)).unwrap_or(i64::MAX);
        let from = i64::try_from(from).unwrap_or(i64::MAX);
        usize::try_from(from.saturating_add(i64::from(d)).clamp(0, last)).unwrap_or(usize::MAX)
    }

    /// Apply `event` and return what the desktop does for it, in order.
    pub fn update(&mut self, event: Event) -> Vec<Command> {
        match event {
            Event::Key(grid) => self.key(grid),
            Event::CurrentChanged(current) => {
                self.current = current;
                Vec::new()
            }
            Event::ListShown { count } => {
                self.count = count;
                if self.current.is_some_and(|i| i >= count) {
                    self.current = None;
                }
                Vec::new()
            }
        }
    }

    fn key(&self, grid: GridKey) -> Vec<Command> {
        match grid {
            GridKey::Step { dx, dy } => vec![Command::Step { dx, dy }],
            GridKey::First if self.count > 0 => vec![Command::Select(0)],
            GridKey::Last if self.count > 0 => vec![Command::Select(self.count - 1)],
            GridKey::First | GridKey::Last => Vec::new(),
            GridKey::Rate(_)
            | GridKey::SetVerdict(_)
            | GridKey::ToggleFix
            | GridKey::Turn { .. }
            | GridKey::MarkBorder
            | GridKey::Open => {
                if self.current.is_some() {
                    vec![Command::Act(grid)]
                } else {
                    Vec::new()
                }
            }
            GridKey::Resize { .. } | GridKey::Filters | GridKey::Borders => vec![Command::Forward(grid)],
        }
    }
}
