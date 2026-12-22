//! The front end's policy, in one entry: `Controller::update(now_ms, event)` takes what the desktop reports, with the time
//! it happened, and returns the commands to carry out, in order. The controller holds the sub-machines (the start gate,
//! the listing, the grid's input, the panels, the size and the pauses) and routes each event to one of them; nothing here
//! calls Qt or reads a clock. Time is an input: a `now_ms` with each event, so a recorded session replays exactly
//! (tests/replay.rs). The desktop keeps the one controller on the GUI thread and carries the commands out (desktop
//! `controller.rs`, `shell.rs`).

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use pg_model::filter_style::FilterStyle;
use pg_model::ids::FileId;
use pg_model::rating::Rating;
use pg_model::rules::Merged;
use pg_model::size::{GridWidth, RowHeight};
use pg_model::turns::Turns;
use pg_model::verdict::Verdict;
use pg_model::view::{Listing, SavedView};
use serde::{Deserialize, Serialize};

use crate::keys::{Global, GridKey};

pub mod deadlines;
pub mod input;
pub mod listing;
pub mod panels;
pub mod replay;
pub mod size;
pub mod start;

use deadlines::{Deadlines, Timer};
use input::Input;
use panels::{PanelKind, Panels};
use size::GridSize;
use start::StartGate;

/// The state a window starts with: the listing it shows, the row heights (the one it shows, and the one the prefs saved),
/// and the panels' flags. Nothing here is a save: a start's values (a `--size`, `--borders=1`, `--dev=1`) hold for the
/// run, and the controller saves only what the user changes afterwards.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Start {
    /// The grid's listing: the folder, the query and the sort.
    pub listing: Listing,
    /// The grid's row height for this run.
    pub row: RowHeight,
    /// The row height saved for the next start.
    pub saved_row: RowHeight,
    /// Whether the filter bar is open.
    pub filters_open: bool,
    /// Whether the borders are shown.
    pub show_borders: bool,
    /// Whether developer mode is on.
    pub dev_mode: bool,
    /// The filter panel's style for this run (the prefs', or a start's `--filter-style`). A recording made before the style
    /// existed has none, and replays as the default.
    #[serde(default)]
    pub filter_style: FilterStyle,
    /// The session's last file, selected in the first list (the prefs'). `None` when none was remembered.
    pub last_file: Option<FileId>,
    /// The listing came from a saved view a start applied (`--apply-view`): the controller remembers it as the session
    /// once the start is over, since that is what applying a view leaves.
    pub apply_view: bool,
}

impl Start {
    /// A start with the listing and the rows, and every panel off, no last file, and no view applied.
    pub fn new(listing: Listing, row: RowHeight, saved_row: RowHeight) -> Start {
        Start {
            listing,
            row,
            saved_row,
            filters_open: false,
            show_borders: false,
            dev_mode: false,
            filter_style: FilterStyle::default(),
            last_file: None,
            apply_view: false,
        }
    }
}

/// What the desktop reports. The listing's events carry a whole saved view, which is larger than the rest, so they are
/// boxed: each event is the size of its largest variant, and the listing's are rare (a user's choice). A box serialises
/// as its contents.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// The folder tree was loaded (at the start, and after each scan). A folder the tree doesn't have is listed as it is.
    TreeLoaded,
    /// The folder tree couldn't be read: the start goes on with the listing it has (see the start gate).
    TreeFailed,
    /// A part of the list is shown, and more is to come: `ListShown` is its end.
    ListGrew {
        /// How many items are shown so far.
        count: usize,
        /// The list's generation, as the command named it.
        generation: u64,
    },
    /// The user scrolled the grid. Reported while something waits that would move it (`Controller::waits_to_move`).
    ViewMoved,
    /// The viewer's step from the item `from` by `by`, which the window makes with `Controller::viewer_step`. A step past the
    /// last photo loaded, while the list loads, goes on when the next one comes.
    ViewerStep {
        /// The item the viewer is on.
        from: usize,
        /// How far it goes.
        by: i32,
    },
    /// The whole list is shown, with `count` items. `generation` is the [`Command::OpenList`] whose list it is (the one the
    /// model applied last); `None` when no list was applied yet, and in a recording made before it was reported.
    ListShown {
        /// How many rows the list has.
        count: usize,
        /// The list's generation, as the command named it.
        #[serde(default)]
        generation: Option<u64>,
    },
    /// The list shown is placed in the view: the start's last part.
    ListPositioned,
    /// The selection (the current item) changed, or none is selected now.
    CurrentChanged(Option<usize>),
    /// The window selects an item (a test hook, or the viewer closing on it).
    Select(usize),
    /// Search for similar pictures of a catalog file (the viewer's button).
    FindSimilar(FileId),
    /// Search for similar pictures of the command line's photo (`--find-similar`).
    FindSimilarCommandLine,
    /// A grid key, already decided by the key map against the current item.
    Key(GridKey),
    /// The grid's width changed, in pixels. `None` when the list has no width yet (the shell's width of zero or less). The grid
    /// is laid out after a short rest, or at once while it shows nothing.
    GridResized(Option<GridWidth>),
    /// The filter bar's query was typed: the list is shown once the typing rests.
    QueryEdited,
    /// A panel opened, closed or toggled: the filter bar, the borders shown, the viewer, dev mode as the window starts
    /// with it, a modal panel (the desktop's menus, bars, keys and panels).
    Panel(panels::Event),
    /// A window shortcut (`GlobalShortcuts.qml`): the log view, dev mode.
    Global(Global),
    /// A size request: the grid's row height stepped, scaled or chosen, or the screen's scale changed.
    Size(size::Event),
    /// Where the grid looks changed by the user: the folder, the recursion, the sort, the query, a saved view.
    Listing(Box<listing::Event>),
    /// A rating, a verdict, a quarter turn, or a border mark, asked for by the user (the viewer's or the grid's keys).
    Rate {
        /// The item rated.
        item: usize,
        /// `None` takes the rating away (unrated).
        rating: Option<Rating>,
    },
    /// A verdict set on an item, asked for by the user, which keeps the viewer on the picture: a clear, or a verdict
    /// set through the viewer's lit button.
    SetVerdict {
        /// The item whose verdict is set.
        item: usize,
        /// The verdict set, or `None` to clear it.
        verdict: Option<Verdict>,
    },
    /// A verdict set in the viewer: the item is set, and the viewer moves on to the next one (none on the last). A clear
    /// (`None`) does not move on.
    SetVerdictInViewer {
        /// The item whose verdict is set.
        item: usize,
        /// The verdict set, or `None` to clear it.
        verdict: Option<Verdict>,
    },
    /// The fix mark of an item toggled in the viewer: the viewer moves on to the next one (none on the last).
    ToggleFixInViewer(usize),
    /// A quarter turn of an item, asked for by the user.
    Turn {
        /// The item turned.
        item: usize,
        /// Quarter turns clockwise (a counterclockwise turn is three).
        turns: Turns,
    },
    /// Toggles an item's border mark, asked for by the user.
    ToggleBorderMark(usize),
    /// An item's border mark is set (the viewer's own state, as the window reports it).
    SetBorderMark {
        /// The item whose mark is set.
        item: usize,
        /// Whether it is marked.
        marked: bool,
    },
    /// The folder the window spelled (its canonical name): the listing's folder is replaced, nothing is listed, and the
    /// session is remembered.
    FolderSpelled(Merged),
    /// Show the file `file` (an inbox entry's Reveal): its folder, `folder`, is listed with nothing filtered, and the file
    /// is selected once the list is shown ([`Command::Reveal`]).
    Reveal {
        /// The file to show.
        file: FileId,
        /// Its folder, as the window spells it.
        folder: Merged,
    },
    /// The list is read again, the selection kept (the files changed on disk).
    Reload,
    /// Files were turned in place on disk: their rows are read again (no renumbering).
    FilesChanged,
    /// Time has passed: the host's deadline timer fired (or was asked to check). Runs the pauses that are due.
    Timeout,
    /// The window is closing: the pauses that are waiting run now, so no save is lost.
    Flush,
}

/// What the desktop carries out, in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Command {
    /// Select this item of the list: a key's, or the grid's own (Select for the session's last file at the start).
    Select(usize),
    /// The session's last file is selected, at the start, if it is among the items that came since the model last looked for a
    /// file (the items are shown, then this).
    RestoreSelection(FileId),
    /// The file a reveal asked for is selected, if it is among the items that came since the model last looked for a file. The
    /// list is still loading, so one that is not there may still come: [`Command::Reveal`] is the last word.
    RevealInPart(FileId),
    /// The start is over: the tree and the first list are in.
    Started,
    /// Move the selection to the neighbour `dx` columns and `dy` rows away (the grid's layout resolves it).
    Step {
        /// Columns away.
        dx: i32,
        /// Rows away.
        dy: i32,
    },
    /// Show the viewer at this item.
    ShowViewer(usize),
    /// List the files of this listing (model: the grid model executes it). keep: the selection is kept, else the list
    /// shows from the top. `generation` names the list: each `OpenList` has a newer one than any before (one counter, the
    /// controller's), the grid shows only the newest it asked for, and the window reports it back when the list is
    /// shown (`Event::ListShown`).
    OpenList {
        /// The listing to show.
        listing: Listing,
        /// Whether the selection is kept.
        keep: bool,
        /// The list's generation, the newest one asked for.
        generation: u64,
    },
    /// Set the rating of an item (model).
    Rate {
        /// The item to rate.
        item: usize,
        /// The rating to set, or `None` to take it away.
        rating: Option<Rating>,
    },
    /// Set the verdict of an item, or clear it (model).
    SetVerdict {
        /// The item whose verdict is set.
        item: usize,
        /// The verdict set, or `None` to clear it.
        verdict: Option<Verdict>,
    },
    /// Toggle an item's fix mark (model).
    ToggleFix(usize),
    /// Turn an item by quarter turns (model).
    Turn {
        /// The item to turn.
        item: usize,
        /// The quarter turns.
        turns: Turns,
    },
    /// Toggle an item's border mark (model).
    ToggleBorderMark(usize),
    /// Set an item's border mark (model).
    SetBorderMark {
        /// The item whose mark is set.
        item: usize,
        /// Whether it is marked.
        marked: bool,
    },
    /// Read again the rows of the files turned in place (model).
    RefreshTurned,
    /// Remember the listing for the next start.
    SaveSession(Listing),
    /// Remember the file the session is on (the desktop reads it from the model).
    SaveLastFile,
    /// Lay the grid out again at this width and row height (presentation: the view keeps its place). Only once a width is
    /// known: a layout with no width is not asked for.
    Relayout {
        /// The width the grid is laid out at.
        width: GridWidth,
        /// The row height the grid is laid out at.
        row_height: RowHeight,
    },
    /// A panel changed.
    Panel(panels::Change),
    /// Open this modal panel (a global shortcut).
    OpenPanel(PanelKind),
    /// Close this modal panel (a global shortcut, or a listing that shows a reveal).
    ClosePanel(PanelKind),
    /// Close the viewer: a listing that shows a reveal or the failed files takes it away, as the window's picture of the
    /// list is the grid's.
    CloseViewer,
    /// Remember dev mode for the next start: the user turned it on or off (a start's `--dev=1` is not saved).
    SaveDevMode(bool),
    /// Remember the borders for the next start: the user toggled them (a start's `--borders` is not saved).
    SaveShowBorders(bool),
    /// The size changed: the thumbnails, or the saved row height.
    Size(size::Change),
    /// Select the file `file` in the list just shown, the one a reveal asked for (the model knows its item), or say it is
    /// no longer in the library.
    Reveal(FileId),
    /// The window searches for similar pictures of a catalog file (the window opens its panel).
    FindSimilar(FileId),
    /// The window searches for the command line's photo.
    FindSimilarCommandLine,
    /// An action on the grid's current item, which the desktop resolves on the model's lane, after the commands queued
    /// before it: a key acts on the item the model holds then (a step queued before it has moved the selection), not on
    /// the item the controller last heard of (its `CurrentChanged` comes back after the step).
    OnCurrent(CurrentAct),
    /// A window shortcut the controller refused: a modal panel is open (other than the inbox and the log view), or the log
    /// view is asked for without dev mode. Named, so the window can say why nothing opened.
    GlobalRefused(Global),
}

/// What a grid key does to the current item, as the desktop carries it out on the model's lane (`Command::OnCurrent`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CurrentAct {
    /// Rate the item; `None` takes the rating away.
    Rate(Option<Rating>),
    /// Set the item's verdict (a key's: it never clears).
    SetVerdict(Verdict),
    /// Toggle the item's fix mark.
    ToggleFix,
    /// Turn the item by these quarter turns.
    Turn(Turns),
    /// Toggle the item's border mark.
    ToggleBorderMark,
    /// Show the viewer at the item.
    ShowViewer,
}

/// The one controller: every sub-machine, and the pauses.
#[derive(Clone, Debug, PartialEq)]
pub struct Controller {
    start: StartGate,
    listing: Listing,
    input: Input,
    panels: Panels,
    grid_size: GridSize,
    deadlines: Deadlines,
    grid_width: Option<GridWidth>,
    /// The last `OpenList`'s generation: the next one is one more.
    generation: u64,
    /// The file a reveal waits to select, and the generation of the list it waits for: only that list's `ListShown`
    /// selects it, and a newer list's drops it (the user went elsewhere).
    reveal: Option<(FileId, u64)>,
    /// Whether the listing is the session's to save: the user changed it, or a view applied at the start is the session.
    /// Until then a selection's save writes the last file alone, so the start's own options never become the session's.
    session_listing: bool,
    /// A selection's save came due before the start was over (and was held back): it is made when the start is over.
    selection_pending: bool,
    /// A listing's save (the user's change, or a query's pause) came before the start was over: it is held back, and
    /// made when the start is over, so a start's listing is never saved by a change that happens during the start.
    listing_save_pending: bool,
    /// The list asked for last has not ended: no `ListShown` of its generation came yet.
    reading: bool,
    /// Parts of it are shown, so the list on screen goes on (`ListGrew`).
    growing: bool,
    /// A refresh was asked for while the list loads: it is made when the list has ended, and several are one. A refresh at once
    /// would begin the read again, and during an import no list would end.
    refresh_waits: bool,
    /// The viewer stepped on from this item, the last one loaded: it goes on when the next one comes.
    next_waits: Option<usize>,
    /// End was pressed while the list loads: the last item is selected when it is known.
    end_waits: bool,
    /// The start the controller was made from: the recording's `Init`, which replays it.
    initial: Start,
}

impl Controller {
    /// A controller for a window that starts in `start`. The screen's scale arrives as an event.
    pub fn new(start: Start) -> Controller {
        Controller {
            start: StartGate::new(start.last_file),
            listing: start.listing.clone(),
            input: Input::default(),
            panels: Panels::starting(start.filters_open, start.show_borders, start.dev_mode, start.filter_style),
            grid_size: GridSize::new(start.row, start.saved_row),
            deadlines: Deadlines::default(),
            grid_width: None,
            generation: 0,
            reveal: None,
            session_listing: start.apply_view,
            selection_pending: false,
            listing_save_pending: false,
            reading: false,
            growing: false,
            refresh_waits: false,
            next_waits: None,
            end_waits: false,
            initial: start,
        }
    }

    /// The start the controller was made from.
    pub fn initial(&self) -> &Start {
        &self.initial
    }

    /// The listing as it is now.
    pub fn listing(&self) -> &Listing {
        &self.listing
    }

    /// The panels' flags, as they are now.
    pub fn panels(&self) -> &Panels {
        &self.panels
    }

    /// The grid's current item, if one is selected.
    pub fn current(&self) -> Option<usize> {
        self.input.current()
    }

    /// Whether a grid key that acts on the current item applies.
    pub fn has_current(&self) -> bool {
        self.input.has_current()
    }

    /// The size, as it is now.
    pub fn grid_size(&self) -> &GridSize {
        &self.grid_size
    }

    /// Whether the start is over.
    pub fn started(&self) -> bool {
        self.start.is_started()
    }

    /// The item a viewer step from `from` by `d` lands on.
    pub fn viewer_step(&self, from: usize, d: i32) -> usize {
        self.input.viewer_step(from, d)
    }

    /// Whether something waits that would move the view when more of the list comes, and is dropped when the user scrolls
    /// (`Event::ViewMoved`): the End key, the last session's photo, a reveal's.
    pub fn waits_to_move(&self) -> bool {
        self.end_waits || self.start.is_restoring() || (self.growing && self.reveal.is_some())
    }

    /// Whether any pause is running (the screenshot waits for none).
    pub fn pending(&self) -> bool {
        self.deadlines.pending()
    }

    /// The earliest pause's deadline (ms on the host's clock): the host sets its timer to it.
    pub fn next_deadline(&self) -> Option<u64> {
        self.deadlines.next_deadline()
    }

    /// Apply `event` at `now_ms`, and return the commands, in order.
    pub fn update(&mut self, now_ms: u64, event: Event) -> Vec<Command> {
        match event {
            Event::TreeLoaded => self.start(start::Event::TreeLoaded),
            Event::TreeFailed => self.start(start::Event::TreeFailed),
            Event::ListShown { count, generation } => {
                let mut out = self.input_update(input::Event::ListShown { count });
                out.extend(self.start(start::Event::ListShown));
                out.extend(self.reveal_shown(generation));
                out.extend(self.next_came(count));
                if generation.is_none_or(|g| g == self.generation) {
                    out.extend(self.list_ended(now_ms));
                }
                out
            }
            Event::ListGrew { count, generation } => {
                if generation != self.generation {
                    return Vec::new();
                }
                self.growing = true;
                let mut out = self.input_update(input::Event::ListShown { count });
                out.extend(self.next_came(count));
                out.extend(self.start(start::Event::ListGrew));
                let revealed = self.reveal.filter(|&(_, wanted)| wanted == generation);
                out.extend(revealed.map(|(file, _)| Command::RevealInPart(file)));
                out
            }
            Event::ListPositioned => self.start(start::Event::ListPositioned),
            Event::CurrentChanged(current) => {
                self.deadlines.arm(Timer::SaveSession, now_ms);
                let mut out = if current.is_some() { self.user_moved() } else { Vec::new() };
                out.extend(self.input_update(input::Event::CurrentChanged(current)));
                out
            }
            Event::ViewMoved => self.user_moved(),
            Event::ViewerStep { from, by } => {
                let stays = by > 0 && self.viewer_step(from, by) == from;
                self.next_waits = (stays && self.growing).then_some(from);
                Vec::new()
            }
            Event::Key(grid) => {
                let mut out = if matches!(grid, GridKey::Step { .. } | GridKey::First | GridKey::Last | GridKey::Open) {
                    self.user_moved()
                } else {
                    Vec::new()
                };
                // The End key waits for the list's end; any other key is something else the user wants.
                self.end_waits = grid == GridKey::Last && self.growing;
                if !self.end_waits {
                    out.extend(self.key(now_ms, grid));
                }
                out
            }
            Event::GridResized(width) => {
                self.grid_width = width;
                // The pause keeps the photos on screen from being laid out at every step of a drag. With none there, the width
                // counts at once: the window starts with a few, and its first photos are laid out at the last of them.
                if self.input.is_empty() {
                    self.deadlines.cancel(Timer::Layout);
                    return self.relayout(self.grid_size.row_height()).into_iter().collect();
                }
                self.deadlines.arm(Timer::Layout, now_ms);
                Vec::new()
            }
            Event::QueryEdited => {
                self.deadlines.arm(Timer::ApplyQuery, now_ms);
                Vec::new()
            }
            Event::Panel(event) => {
                // The viewer closed, or a panel came over it: its step no longer waits.
                self.next_waits = None;
                let mut out = match event {
                    panels::Event::SetViewerOpen(true) => self.user_moved(),
                    // The window is made again, and asks for its list again: the old one's never ends.
                    panels::Event::WindowReloaded => {
                        (self.reading, self.growing) = (false, false);
                        Vec::new()
                    }
                    _ => Vec::new(),
                };
                out.extend(self.panel(event));
                out
            }
            Event::Global(global) => self.global(global),
            Event::Size(event) => self.size(now_ms, event),
            Event::Listing(event) => {
                let shows_failures = matches!(*event, listing::Event::FailedImports);
                let out = self.listing_event(*event);
                if shows_failures { self.closed_for_listing(out) } else { out }
            }
            // A selection made by the window is the selection the session is on: its save is due as a key's is.
            Event::Select(item) => {
                self.deadlines.arm(Timer::SaveSession, now_ms);
                vec![Command::Select(item)]
            }
            Event::FindSimilar(file) => vec![Command::FindSimilar(file)],
            Event::FindSimilarCommandLine => vec![Command::FindSimilarCommandLine],
            Event::Rate { item, rating } => vec![Command::Rate { item, rating }],
            Event::SetVerdict { item, verdict } => vec![Command::SetVerdict { item, verdict }],
            // A verdict made in the viewer moves on to the next picture; a clear stays on the picture it clears.
            Event::SetVerdictInViewer { item, verdict } => {
                let mut out = vec![Command::SetVerdict { item, verdict }];
                out.extend(self.viewer_next(item, verdict.is_some()));
                out
            }
            Event::ToggleFixInViewer(item) => {
                let mut out = vec![Command::ToggleFix(item)];
                out.extend(self.viewer_next(item, true));
                out
            }
            Event::Turn { item, turns } => vec![Command::Turn { item, turns }],
            Event::ToggleBorderMark(item) => vec![Command::ToggleBorderMark(item)],
            Event::SetBorderMark { item, marked } => vec![Command::SetBorderMark { item, marked }],
            Event::FolderSpelled(folder) => {
                self.listing.folder = folder;
                // Remembered only once the start is over, and with the session's listing: until then the listing is the
                // start's, and a spelling the tree gives at the start is not a save (`fire`).
                if self.started() && self.session_listing {
                    vec![Command::SaveSession(self.listing.clone())]
                } else {
                    Vec::new()
                }
            }
            Event::Reveal { file, folder } => {
                let out = self.listing_event(listing::Event::Reveal(folder));
                // The reveal waits for the list it just asked for (always one: a reveal is a listing change).
                self.reveal = out.iter().find_map(|c| match c {
                    Command::OpenList { generation, .. } => Some((file, *generation)),
                    _ => None,
                });
                self.closed_for_listing(out)
            }
            Event::Reload if self.reading => {
                self.refresh_waits = true;
                Vec::new()
            }
            Event::Reload => vec![self.open_list(true)],
            Event::FilesChanged => vec![Command::RefreshTurned],
            Event::Timeout => self.run_due(now_ms),
            Event::Flush => self.flush(),
        }
    }

    /// An `OpenList` of the listing as it is now, with the next generation: every `OpenList` is made here.
    fn open_list(&mut self, keep: bool) -> Command {
        self.generation += 1;
        // It reads what a refresh that waits would have, and the list that was loading is over.
        (self.reading, self.growing, self.refresh_waits) = (true, false, false);
        (self.next_waits, self.end_waits) = (None, false);
        Command::OpenList { listing: self.listing.clone(), keep, generation: self.generation }
    }

    /// The list asked for last is shown whole, or failed: what waited for its end is done.
    fn list_ended(&mut self, now_ms: u64) -> Vec<Command> {
        (self.reading, self.growing, self.next_waits) = (false, false, None);
        let mut out = Vec::new();
        if core::mem::take(&mut self.end_waits) {
            out.extend(self.key(now_ms, GridKey::Last));
        }
        if core::mem::take(&mut self.refresh_waits) {
            out.push(self.open_list(true));
        }
        out
    }

    /// The viewer's step that waited at the last item loaded, once there is one after it.
    fn next_came(&mut self, count: usize) -> Option<Command> {
        let next = self.next_waits? + 1;
        (next < count).then(|| {
            self.next_waits = None;
            Command::ShowViewer(next)
        })
    }

    /// The user went somewhere in the list: nothing that waited for more of it takes them away from there.
    fn user_moved(&mut self) -> Vec<Command> {
        self.end_waits = false;
        let out = self.start(start::Event::Acted);
        // A reveal whose list is not shown yet goes on: the user moved in the list before it.
        if self.growing {
            self.reveal = None;
        }
        out
    }

    /// The reveal's `Command::Reveal` when the list shown is the one it waits for; a newer list drops it, an older one
    /// (still shown before the reveal's arrives) leaves it waiting.
    fn reveal_shown(&mut self, generation: Option<u64>) -> Option<Command> {
        let (file, wanted) = self.reveal?;
        // A list shown before any was applied is no list of the reveal's: it waits, as an older list does.
        let generation = generation?;
        if generation < wanted {
            return None;
        }
        self.reveal = None;
        (generation == wanted).then_some(Command::Reveal(file))
    }

    /// The gate's commands for `event`.
    fn start(&mut self, event: start::Event) -> Vec<Command> {
        let mut out = Vec::new();
        for command in self.start.update(event) {
            match command {
                start::Command::RestoreSelection(file) => out.push(Command::RestoreSelection(file)),
                start::Command::Started => {
                    // A view applied at the start is what the session is from now on, and a listing save held back
                    // before the start was over is made now: remembered once, here.
                    let held = core::mem::take(&mut self.listing_save_pending);
                    if held || self.initial.apply_view {
                        out.push(Command::SaveSession(self.listing.clone()));
                    }
                    // A selection held back before the start was over is remembered now.
                    if core::mem::take(&mut self.selection_pending) {
                        out.push(Command::SaveLastFile);
                    }
                    out.push(Command::Started);
                }
            }
        }
        out
    }

    /// The command that saves the listing, once the start is over. Before that the listing may be the start's own, so the
    /// save is held back (`listing_save_pending`) and made when the start is over (`start`).
    fn save_listing(&mut self) -> Option<Command> {
        if self.started() {
            Some(Command::SaveSession(self.listing.clone()))
        } else {
            self.listing_save_pending = true;
            None
        }
    }

    fn input_update(&mut self, event: input::Event) -> Vec<Command> {
        let commands = self.input.update(event);
        commands.into_iter().filter_map(input_command).collect()
    }

    fn key(&mut self, now_ms: u64, grid: GridKey) -> Vec<Command> {
        match grid {
            GridKey::Resize { grow } => self.size(now_ms, size::Event::Resize { grow }),
            GridKey::Filters => self.panel(panels::Event::ToggleFilters),
            GridKey::Borders => self.panel(panels::Event::ToggleBorders),
            // A key that moves the selection is a selection the session is on: its save is due, so a close before the
            // move lands is saved as well (the flush reads the model's selection).
            GridKey::Step { .. } | GridKey::First | GridKey::Last => {
                self.deadlines.arm(Timer::SaveSession, now_ms);
                self.input_update(input::Event::Key(grid))
            }
            _ => self.input_update(input::Event::Key(grid)),
        }
    }

    /// A panel's event: its changes, then the saves the user's own toggle asks for (the borders are remembered for the
    /// next start; the filter bar is not saved).
    fn panel(&mut self, event: panels::Event) -> Vec<Command> {
        let user_borders = event == panels::Event::ToggleBorders;
        let changes = self.panels.update(event);
        let saves: Vec<Command> = changes
            .iter()
            .filter_map(|change| match change {
                panels::Change::ShowBorders(on) if user_borders => Some(Command::SaveShowBorders(*on)),
                _ => None,
            })
            .collect();
        let mut out: Vec<Command> = changes.into_iter().map(Command::Panel).collect();
        out.extend(saves);
        out
    }

    /// A window shortcut. While a modal panel other than the inbox and the log view is open, it is that panel's (a dialog,
    /// a menu): the shortcut is refused. Otherwise the log view's key closes it when it is open, else opens it, closing
    /// its sibling first (only in dev mode); dev mode's key turns it on or off, and saves it, and closes the log view when
    /// it turns off. A refusal is `Command::GlobalRefused`, so the window can say what was refused.
    fn global(&mut self, global: Global) -> Vec<Command> {
        if self.panels.modals().iter().any(|k| !k.is_switchable()) {
            return vec![Command::GlobalRefused(global)];
        }
        match global {
            Global::Inbox => self.switch_to(PanelKind::Inbox),
            Global::Log if self.panels.dev_mode() => self.switch_to(PanelKind::Log),
            Global::Log => vec![Command::GlobalRefused(global)],
            Global::DevMode => {
                let on = !self.panels.dev_mode();
                let mut out = self.panel(panels::Event::SetDevMode(on));
                out.push(Command::SaveDevMode(on));
                if !on && self.panels.is_open(PanelKind::Log) {
                    out.push(Command::ClosePanel(PanelKind::Log));
                }
                out
            }
        }
    }

    /// Close `kind` when it is open; else open it, closing the other switchable panel first.
    fn switch_to(&self, kind: PanelKind) -> Vec<Command> {
        if self.panels.is_open(kind) {
            return vec![Command::ClosePanel(kind)];
        }
        let mut out: Vec<Command> = self
            .panels
            .modals()
            .iter()
            .filter(|k| k.is_switchable() && **k != kind)
            .map(|k| Command::ClosePanel(*k))
            .collect();
        out.push(Command::OpenPanel(kind));
        out
    }

    fn size(&mut self, now_ms: u64, event: size::Event) -> Vec<Command> {
        let changes = self.grid_size.update(event);
        let mut out = Vec::new();
        for change in changes {
            match change {
                size::Change::RowHeight(height) => {
                    self.deadlines.arm(Timer::Size, now_ms);
                    out.push(Command::Size(change));
                    out.extend(self.relayout(height));
                }
                other => out.push(Command::Size(other)),
            }
        }
        out
    }

    /// The relayout at `row_height`, once the grid has a width (none before the list is laid out).
    fn relayout(&self, row_height: RowHeight) -> Option<Command> {
        Some(Command::Relayout { width: self.grid_width?, row_height })
    }

    /// A listing that shows a reveal or the failed files takes the inbox away, and the viewer when it is open: the window
    /// closes them, after the list's own commands.
    fn closed_for_listing(&self, mut out: Vec<Command>) -> Vec<Command> {
        out.push(Command::ClosePanel(PanelKind::Inbox));
        if self.panels.viewer_open() {
            out.push(Command::CloseViewer);
        }
        out
    }

    /// A listing change: applied, then the listing's commands. A query typed is applied at once and shown after its
    /// pause (`QueryEdited`), so the filter bar's changes are not listed one by one.
    fn listing_event(&mut self, event: listing::Event) -> Vec<Command> {
        let query_only = matches!(event, listing::Event::QueryChanged(_));
        // The same listing, refreshed: the selection and the scroll stay where they are (the toggle of rejects).
        let keep = matches!(event, listing::Event::ShowRejected);
        let commands = listing::update(&mut self.listing, event);
        // A change made is the session's to save from now on (`fire`).
        self.session_listing |= !commands.is_empty();
        if query_only {
            return Vec::new();
        }
        // The list that is opened now shows the listing as it is: a query's pause still waiting would open the same one.
        if commands.contains(&listing::Command::OpenList) {
            self.deadlines.cancel(Timer::ApplyQuery);
        }
        let mut out = Vec::new();
        for c in commands {
            match c {
                listing::Command::OpenList => out.push(self.open_list(keep)),
                listing::Command::SaveSession => out.extend(self.save_listing()),
            }
        }
        out
    }

    /// The viewer's step to the next item after `item`, when `advance` holds and there is one (none on the last item). On the
    /// last one loaded, while the list loads, it waits for the next.
    fn viewer_next(&mut self, item: usize, advance: bool) -> Option<Command> {
        let next = self.viewer_step(item, 1);
        self.next_waits = (advance && next == item && self.growing).then_some(item);
        (advance && next != item).then_some(Command::ShowViewer(next))
    }

    /// The pauses that are due at `now_ms`, carried out in the order they were due.
    fn run_due(&mut self, now_ms: u64) -> Vec<Command> {
        let due = self.deadlines.handle_timeout(now_ms);
        self.fire(due)
    }

    /// The shutdown: the saves that wait run now, each once. A query's pause (`ApplyQuery`) saves the session when it
    /// ends, so it waiting is a session to save too: it becomes the session's save (`SaveSession`, which saves the last
    /// file as well), never a list shown (`listing_now`) for a window that is closing. A layout's pause is dropped.
    fn flush(&mut self) -> Vec<Command> {
        let mut save = false;
        let mut due = Vec::new();
        for timer in self.deadlines.drain() {
            match timer {
                Timer::ApplyQuery | Timer::SaveSession => save = true,
                Timer::Size => due.push(timer),
                Timer::Layout => {}
            }
        }
        if save {
            due.push(Timer::SaveSession);
        }
        self.fire(due)
    }

    fn fire(&mut self, due: Vec<Timer>) -> Vec<Command> {
        let mut out = Vec::new();
        for timer in due {
            match timer {
                Timer::ApplyQuery => out.extend(self.listing_now()),
                // Saved only once the start is over: until then the listing is the start's (its options, the remembered
                // file's selection), not the user's, and a save would make a start option the session's. Once it is, the
                // listing is saved only when it is the session's (`session_listing`), and the last file always.
                Timer::SaveSession if self.start.is_started() => {
                    if self.session_listing {
                        out.push(Command::SaveSession(self.listing.clone()));
                    }
                    out.push(Command::SaveLastFile);
                }
                // Held back, and made when the start is over (`start`).
                Timer::SaveSession => self.selection_pending = true,
                Timer::Layout => out.extend(self.relayout(self.grid_size.row_height())),
                Timer::Size => {
                    for change in self.grid_size.settled() {
                        out.push(Command::Size(change));
                    }
                }
            }
        }
        out
    }

    /// The listing's commands for its current state (the query's pause ended).
    fn listing_now(&mut self) -> Vec<Command> {
        let mut out = vec![self.open_list(false)];
        out.extend(self.save_listing());
        out
    }

    /// A saved view, applied (the listing's change, as the window reports it).
    pub fn apply_view(&mut self, view: SavedView) -> Vec<Command> {
        self.listing_event(listing::Event::ViewApplied(view))
    }
}

/// The desktop's command for an input command. A model action is on the current item, and is resolved by the desktop on
/// the model's lane (`Command::OnCurrent`), not with the item the input holds: the input's current lags a step. `Forward`
/// never gets here (`Controller::key` routes the size and the panels itself).
fn input_command(command: input::Command) -> Option<Command> {
    Some(match command {
        input::Command::Select(i) => Command::Select(i),
        input::Command::Step { dx, dy } => Command::Step { dx, dy },
        input::Command::Act(grid) => Command::OnCurrent(match grid {
            // The key map rates 0 to 5 only, and 0 takes the rating away (`Rating::new` gives `None`).
            GridKey::Rate(stars) => CurrentAct::Rate(Rating::new(stars)),
            GridKey::SetVerdict(verdict) => CurrentAct::SetVerdict(verdict),
            GridKey::ToggleFix => CurrentAct::ToggleFix,
            GridKey::Turn { forward } => CurrentAct::Turn(Turns::of(if forward { 1 } else { -1 })),
            GridKey::MarkBorder => CurrentAct::ToggleBorderMark,
            GridKey::Open => CurrentAct::ShowViewer,
            // The input passes on only the actions above as actions on the item (`Input::key`).
            GridKey::Step { .. }
            | GridKey::First
            | GridKey::Last
            | GridKey::Resize { .. }
            | GridKey::Filters
            | GridKey::Borders => return None,
        }),
        input::Command::Forward(_) => return None,
    })
}
