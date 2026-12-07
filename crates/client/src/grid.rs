//! The grid's list session: the list it shows, the rows it is laid out in, and what a change of the list or of an item
//! sends to the view. The desktop does the Qt part. A change is made in two steps, as Qt wants it: `plan` makes the
//! new rows without touching the state, the desktop opens the model's insert, remove or reset around `commit`, which
//! puts them in and returns the rows that changed in place, and the desktop emits a data change for each of those.
//! The list session (which list is current, which waits for the viewer, which files were edited while it loaded)
//! is here too; where a file has to be read again, the caller gives the read as a closure.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec;
use alloc::vec::Vec;
use core::ops::Range;

use pg_model::grid::{Borders, Entry};
use pg_model::ids::{FileId, LinkId};
use pg_model::turns::Turns;
use pg_model::verdict::Verdict;

use crate::layout::{self, Placement, Row, RowChange, RowUpdate};

/// What changed in the items since the rows were last shown.
#[derive(Clone, Copy, Debug)]
pub enum Changed<'a> {
    /// Nothing: a new size.
    Nothing,
    /// These items (turned, rewritten).
    Items(&'a [usize]),
    /// The list was read again (the same folder): what it was.
    List(&'a [Entry]),
    /// Another list: every row is made again.
    All,
}

/// How the model's rows change, for the desktop to open the matching model change around `commit`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Every row is made again: the view goes back to the top.
    Reset,
    /// These rows are inserted, in the new rows' numbering.
    Insert(Range<usize>),
    /// These rows of the old rows are removed.
    Remove(Range<usize>),
    /// The same rows, some of them changed in place (`Update`).
    Same,
}

/// A row that changed in place, in the new rows' numbering, and which of its roles the view is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    /// The rows the update covers.
    pub rows: Range<usize>,
    /// Its span (its first item and count) changed.
    pub span: bool,
    /// Its items changed (rated, turned, marked, a new list): its cells read their items again.
    pub items: bool,
    /// The height role is sent with the others, unless the row's only change is its items: a row whose span or height
    /// changed is sent its height, and a row whose only change is its items is sent its items alone.
    pub height: bool,
}

/// A layout made but not yet put in. `Grid::commit` puts it in, and it must be committed before the grid changes
/// again: it was made against the rows as they are now.
pub struct Plan {
    rows: Vec<Row>,
    change: RowChange,
    updates: Vec<(Range<usize>, RowUpdate)>,
    reset: bool,
    /// The size the rows are laid out at (width, row height, spacing).
    size: (f64, f64, f64),
}

impl Plan {
    /// How the model's rows change.
    pub fn shape(&self) -> Shape {
        let at = self.change.changed.end;
        if self.reset {
            Shape::Reset
        } else if self.change.inserted > 0 {
            Shape::Insert(at..at + self.change.inserted)
        } else if self.change.removed > 0 {
            Shape::Remove(at..at + self.change.removed)
        } else {
            Shape::Same
        }
    }
}

/// What a refresh of the items still waiting for a turn found (`Grid::refresh_turned`).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Turned {
    /// The items whose entries changed.
    pub changed: Vec<usize>,
    /// Whether one of them changed shape, which changes the rows.
    pub reshaped: bool,
}

/// The quarter turns the user has pressed on one file, as the grid counts them until a read of the file's catalog
/// counter (`Entry::turns_queued`) reaches them. The desktop keeps one for each file with presses in flight or not yet
/// read. Nothing here is counted by timing: a press counts at once, and a read counts exactly the presses its counter
/// reaches, so a press is never counted twice and a read never has to be told which presses it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnCount {
    /// The quarter turns pressed, counted from the catalog's counter when the file was first seen.
    submitted: u64,
    /// The catalog's counter in the last read applied.
    committed: u64,
    /// The presses whose writes are not resolved yet (committed, or refused).
    in_flight: usize,
}

impl TurnCount {
    /// The count of a file first seen at the catalog's counter `read`, with no press made.
    pub fn new(read: u64) -> Self {
        TurnCount { submitted: read, committed: read, in_flight: 0 }
    }

    /// A press of `turns` quarter turns on the file: counted at once, and in flight until its write is resolved.
    pub fn press(&mut self, turns: Turns) {
        self.submitted += u64::from(turns.get());
        self.in_flight += 1;
    }

    /// The press's write is committed: the catalog's counter has its turns, and the next read that reaches the counter
    /// counts them.
    pub fn written(&mut self) {
        self.in_flight = self.in_flight.saturating_sub(1);
    }

    /// The press's write was refused: the catalog's counter did not move, so the press is taken back. The count never
    /// goes below the counter the last read gave.
    pub fn refused(&mut self, turns: Turns) {
        self.submitted = self.submitted.saturating_sub(u64::from(turns.get())).max(self.committed);
        self.in_flight = self.in_flight.saturating_sub(1);
    }

    /// An applied read at the catalog's counter `read`: the presses up to it are in the read's pending turns. A read can
    /// only raise the count, so a read that is older than the last one changes nothing here.
    pub fn read(&mut self, read: u64) {
        self.submitted = self.submitted.max(read);
        self.committed = self.committed.max(read);
    }

    /// The pending turns an entry shows, for the entry as read at its counter (`Entry::turns_queued`): the pending turns
    /// the read found, plus the quarter turns pressed after that counter.
    pub fn pending(&self, read: &Entry) -> Turns {
        let unread = self.submitted.saturating_sub(u64::from(read.turns_queued)) % 4;
        read.pending_turns.plus(Turns::new(u8::try_from(unread).unwrap_or_default()))
    }

    /// Whether the last read counts every press and none is in flight: the count is no longer needed.
    pub fn settled(&self) -> bool {
        self.submitted == self.committed && self.in_flight == 0
    }
}

/// Whether a list asked for has come in (`Grid::arrive`).
#[derive(Debug)]
pub enum Arrival {
    /// A newer list was asked for since: this one is dropped.
    Stale,
    /// The viewer is open: it is shown when the viewer closes (`Grid::release_held`).
    Held,
    /// Show these entries, with the files edited while it loaded read again.
    Ready(Vec<Entry>),
    /// The files edited while it loaded are read again first (on the point lane, not here): `Grid::reloaded` then gives
    /// the list to show. The ids are the files to read.
    Reloading(Vec<FileId>),
}

/// A list whose edited files are being read again (`Arrival::Reloading`): the list, until `Grid::reloaded` finishes it.
#[derive(Default)]
struct Reloading {
    generation: u64,
    entries: Vec<Entry>,
}

/// Where the selection goes once a list is shown (`Grid::selection_after`): the item current and the anchor, if any.
#[derive(Debug, PartialEq, Eq)]
pub struct Selection {
    /// The current item, if one is selected.
    pub current: Option<usize>,
    /// The item the selection's range starts from.
    pub anchor: Option<usize>,
}

/// The grid's items and their layout: which rows they fall in, and which are visible.
#[derive(Default)]
pub struct Grid {
    entries: Vec<Entry>,
    rows: Vec<Row>,
    /// The last layout's rows, kept for their capacity: a layout is made into it, then swapped in.
    spare_rows: Vec<Row>,
    spacing: f64,
    width: f64,
    row_height: f64,
    /// The latest list asked for; older ones arriving are dropped.
    generation: u64,
    /// Whether it keeps the selection: every request since the last list shown was a refresh of the same folder.
    keep: bool,
    /// A list that arrived while the viewer was open (its generation, its entries).
    held: Option<(u64, Vec<Entry>)>,
    /// A list waiting for its edited files to be read again (`Arrival::Reloading`).
    reloading: Option<Reloading>,
    /// Files rated, turned or marked while the list was loading: its snapshot may predate them.
    edited: Vec<FileId>,
    /// Files were turned while the list was loading: the list may predate the turns, so turns are read again.
    turned: bool,
    /// The bordered files (`is_bordered`), each with how many of its entries are bordered, kept as the entries change
    /// (`swap_entries`, `edit`, `refresh_turned`), so the bar's count (the files cropping would cut, a file at two links
    /// once) is not a scan per change.
    bordered: BTreeMap<FileId, usize>,
    /// The size the rows (`rows`) are laid out at: a plan at another size is a resize.
    laid: (f64, f64, f64),
    /// The items whose turns wait to be written (their entries have `pending_turns`), by link, with the item's index.
    /// Kept as the list is shown (`swap_entries`) and as the entries change (`edit`, `refresh_turned`), so a refresh
    /// reads only these.
    pending: BTreeMap<LinkId, usize>,
    /// Counts the changes to the entries (a list shown, an item edited): a read of the entries made at an earlier count
    /// predates them (`turned_request`, `refresh_turned`).
    revision: u64,
    /// The hidden count (R) of the list asked for at a generation, which came with its entries (`note_hidden`). Taken
    /// when the list is shown (`take_hidden`), and dropped by a request.
    hidden: Option<(u64, usize)>,
    /// Whether the list asked for last hides rejects (`set_hides_rejected`).
    hides_rejected: bool,
    /// Whether the list shown hid rejects, as its hidden count was taken (`take_hidden`).
    shown_hides: bool,
}

/// Whether an entry counts as bordered: its borders are found and not marked as not a border, and its file is not
/// rejected (what cropping cuts: a rejected file is never cut).
pub fn is_bordered(entry: &Entry) -> bool {
    entry.borders == Borders::Found && entry.verdict != Some(Verdict::Reject)
}

impl Grid {
    /// The items, in the order the list has them.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The item at an index (`None` outside the list).
    pub fn item(&self, item: usize) -> Option<&Entry> {
        self.entries.get(item)
    }

    /// The number of items.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the list is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The rows the items are laid out in.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The file of an item (`None` outside the list).
    pub fn id_at(&self, item: usize) -> Option<FileId> {
        self.item(item).map(|e| e.id)
    }

    /// The link of an item, which names the item (`None` outside the list).
    pub fn link_at(&self, item: usize) -> Option<LinkId> {
        self.item(item).map(|e| e.link)
    }

    /// The index of a link's item in the list; `None` when it is not there.
    pub fn position_of(&self, link: LinkId) -> Option<usize> {
        self.entries.iter().position(|e| e.link == link)
    }

    /// The indexes of a file's items, in list order: one per link of it the list holds.
    pub fn positions_of(&self, file: FileId) -> Vec<usize> {
        self.entries.iter().enumerate().filter(|(_, e)| e.id == file).map(|(i, _)| i).collect()
    }

    /// The files the list shows, each once (a file at two links has two items), in the order of their first item.
    pub fn files(&self, keep: impl Fn(&Entry) -> bool) -> Vec<FileId> {
        let mut seen = BTreeSet::new();
        self.entries.iter().filter(|e| keep(e) && seen.insert(e.id)).map(|e| e.id).collect()
    }

    /// The layout's rows as they are placed: the items' clamped aspects, read from the entries (1 past them).
    pub fn placement(&self) -> Placement<'_, impl Fn(usize) -> f64 + '_> {
        Placement {
            rows: &self.rows,
            spacing: self.spacing,
            len: self.entries.len(),
            aspect: |i: usize| self.entries.get(i).map_or(1.0, |e| layout::clamp_aspect(e.aspect())),
        }
    }

    /// The row of an item.
    pub fn row_index(&self, item: usize) -> usize {
        self.placement().row_index(item)
    }

    /// The size the rows are laid out at, for the next `plan`.
    pub fn set_size(&mut self, width: f64, row_height: f64, spacing: f64) {
        (self.width, self.row_height, self.spacing) = (width, row_height, spacing);
    }

    /// The new rows for a change. Nothing is changed: the rows are made against the current ones, and `commit` puts
    /// them in.
    pub fn plan(&mut self, changed: Changed) -> Plan {
        let mut rows = core::mem::take(&mut self.spare_rows);
        let size = (self.width, self.row_height, self.spacing);
        if self.width > 0.0 && self.row_height > 0.0 {
            let (width, height, spacing) = size;
            layout::justify_into(&mut rows, self.entries.iter().map(Entry::aspect), width, height, spacing);
        } else {
            rows.clear();
        }
        let change = RowChange::between(&self.rows, &rows);
        let reset = matches!(changed, Changed::All);
        let updates = if reset {
            Vec::new()
        } else if size != self.laid && matches!(changed, Changed::Nothing) {
            // A new size: the rows are all laid out again, so one update names them all, rather than each row being
            // compared with the one before it.
            match rows.len() {
                0 => Vec::new(),
                n => vec![(0..n, RowUpdate { span: true, items: false, height: true })],
            }
        } else {
            change.updates(&self.rows, &rows, |span| match changed {
                Changed::Nothing | Changed::All => false,
                Changed::Items(items) => items.iter().any(|i| span.contains(i)),
                Changed::List(shown) => shown.get(span.clone()) != self.entries.get(span),
            })
        };
        Plan { rows, change, updates, reset, size }
    }

    /// Puts a plan in: the new rows. Returns the rows that changed in place, for the view to be told about; a reset or
    /// an insert or remove has none beyond its own.
    pub fn commit(&mut self, plan: Plan) -> Vec<Update> {
        let Plan { rows, change: _, updates, reset, size } = plan;
        self.spare_rows = core::mem::replace(&mut self.rows, rows);
        self.laid = size;
        if reset {
            return Vec::new();
        }
        updates
            .into_iter()
            .map(|(rows, u)| {
                let height = u.span || !u.items || u.height;
                Update { rows, span: u.span, items: u.items, height }
            })
            .collect()
    }

    /// Items changed (rated, turned, marked) without changing shape: returns their rows, for the view to read their items
    /// again.
    pub fn touch(&mut self, items: &[usize]) -> Vec<usize> {
        if self.rows.is_empty() {
            return Vec::new();
        }
        let last = self.rows.len() - 1;
        let mut rows: Vec<usize> = items.iter().map(|&i| self.row_index(i).min(last)).collect();
        rows.sort_unstable();
        rows.dedup();
        rows
    }

    /// Every row's items must be read again (the thumbnails' height changed): returns the number of rows.
    pub fn touch_all(&mut self) -> usize {
        self.rows.len()
    }

    /// Asks for a list: `generation` is the controller's for it (`Command::OpenList`, newer than any asked before),
    /// which the list must still have to be shown. A refresh of the folder shown keeps the selection, unless a folder
    /// change is still on its way (`loading`): a refresh asked meanwhile mustn't keep a selection made in another
    /// folder.
    pub fn request(&mut self, keep: bool, loading: bool, generation: u64) {
        self.generation = generation;
        self.keep = keep && (self.keep || !loading);
        self.edited.clear();
        self.reloading = None;
        self.turned = false;
        self.hidden = None;
    }

    /// Whether the list asked for last hides rejects: the query's `hides_rejected`, as its request made it.
    pub fn set_hides_rejected(&mut self, hides: bool) {
        self.hides_rejected = hides;
    }

    /// Whether the list asked for last hides rejects (`set_hides_rejected`).
    pub fn hides_rejected(&self) -> bool {
        self.hides_rejected
    }

    /// The hidden count (R) of the list of `generation`, which came with its entries. A count for any other generation
    /// is a stale one and is dropped.
    pub fn note_hidden(&mut self, generation: u64, hidden: usize) {
        if generation == self.generation {
            self.hidden = Some((generation, hidden));
        }
    }

    /// The hidden count the list of `generation` came with, taken as the list is shown. `None` when it came with none
    /// (a failed list). Records whether the list hides rejects, for `keeps_hidden`.
    pub fn take_hidden(&mut self, generation: u64) -> Option<usize> {
        match self.hidden.take() {
            Some((g, hidden)) if g == generation => {
                self.shown_hides = self.hides_rejected;
                Some(hidden)
            }
            _ => None,
        }
    }

    /// Whether a failed list shown in place of the list before keeps that list's hidden count: only when both hid
    /// rejects, since the count of one hide is not the other's.
    pub fn keeps_hidden(&self) -> bool {
        self.shown_hides == self.hides_rejected
    }

    /// The generation of the list asked for last (`request`).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether the selection is kept over the list asked for last (`request`).
    pub fn keep(&self) -> bool {
        self.keep
    }

    /// A list came in. It is dropped if a newer one was asked for since; held while the viewer is open; otherwise
    /// the files edited while it loaded are read again first (`Arrival::Reloading`, then `Grid::reloaded` with their
    /// entries) and it is ready to show. A list with none edited is ready at once.
    pub fn arrive(&mut self, generation: u64, entries: Vec<Entry>, viewing: bool) -> Arrival {
        if generation != self.generation {
            return Arrival::Stale;
        }
        if viewing {
            self.held = Some((generation, entries));
            return Arrival::Held;
        }
        let reads = self.edited_in(&entries);
        if reads.is_empty() {
            return Arrival::Ready(entries);
        }
        self.reloading = Some(Reloading { generation, entries });
        Arrival::Reloading(reads)
    }

    /// The files edited while the list loaded that `entries` hold, each once, in order: they are read again. Taking
    /// them clears them, so an edit is read once.
    fn edited_in(&mut self, entries: &[Entry]) -> Vec<FileId> {
        let mut edited = core::mem::take(&mut self.edited);
        edited.sort_unstable();
        edited.dedup();
        // The edited files the list holds: one pass over the list, each entry looked up among the sorted ids; a file at
        // two links (two entries) is read once.
        let mut reads: Vec<FileId> =
            entries.iter().map(|slot| slot.id).filter(|id| edited.binary_search(id).is_ok()).collect();
        reads.sort_unstable();
        reads.dedup();
        reads
    }

    /// The edited files' entries as the catalog has them now (`fresh`: an entry for each present link of each file read;
    /// none for a file gone or unreadable), for the list `arrive` made waiting: each entry of the list is replaced by its
    /// link's, and kept where there is none. When the list hides rejects, a slot a fresh Reject replaces is dropped
    /// (a snapshot that predates the rejection still holds the file) and counted into the hidden count of the
    /// generation. A file edited since `arrive` took the edits is read again (`Arrival::Reloading`). The list is then
    /// ready, or held while the viewer is open (`viewing`). A list no longer waiting (a newer one was asked for) is
    /// stale.
    pub fn reloaded(&mut self, generation: u64, fresh: Vec<Entry>, viewing: bool) -> Arrival {
        let Some(Reloading { generation: waiting, entries }) = self.reloading.take() else { return Arrival::Stale };
        if waiting != generation || generation != self.generation {
            return Arrival::Stale;
        }
        let fresh: BTreeMap<LinkId, Entry> = fresh.into_iter().map(|entry| (entry.link, entry)).collect();
        let hides = self.hides_rejected;
        let mut dropped = 0_usize;
        // Not a retain over the whole list: with `keep`, a failed list holds entries read under the previous query
        // (`apply_failed`), which can be Rejects, and a retain would drop them uncounted. Only the slots this read
        // replaces are dropped, and each one is counted.
        let entries: Vec<Entry> = entries
            .into_iter()
            .filter_map(|slot| match fresh.get(&slot.link) {
                Some(entry) if hides && entry.verdict == Some(Verdict::Reject) => {
                    dropped += 1;
                    None
                }
                Some(entry) => Some(*entry),
                None => Some(slot),
            })
            .collect();
        if let Some((g, n)) = &mut self.hidden
            && *g == generation
        {
            *n = (*n).saturating_add(dropped);
        }
        let reads = self.edited_in(&entries);
        if !reads.is_empty() {
            self.reloading = Some(Reloading { generation, entries });
            return Arrival::Reloading(reads);
        }
        if viewing {
            self.held = Some((generation, entries));
            return Arrival::Held;
        }
        Arrival::Ready(entries)
    }

    /// The list that arrived while the viewer was open, when the viewer closes: to `arrive` again.
    pub fn release_held(&mut self) -> Option<(u64, Vec<Entry>)> {
        self.held.take()
    }

    /// Whether the list asked for last (`request`) has arrived and waits under the viewer: loaded, not yet shown. A
    /// held list asked for before a newer request doesn't count: that one is still loading.
    pub fn is_held(&self) -> bool {
        matches!(self.held, Some((generation, _)) if generation == self.generation)
    }

    /// Puts a list in as the items, and returns the ones it replaces (the layout compares them, `Changed::List`).
    pub fn swap_entries(&mut self, entries: Vec<Entry>) -> Vec<Entry> {
        self.bordered.clear();
        for e in entries.iter().filter(|e| is_bordered(e)) {
            *self.bordered.entry(e.id).or_default() += 1;
        }
        self.pending = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.pending_turns != Turns::NONE)
            .map(|(i, e)| (e.link, i))
            .collect();
        self.revision += 1;
        core::mem::replace(&mut self.entries, entries)
    }

    /// How many of the listed files are bordered (found and not marked): what cropping them would cut. A file at two
    /// links counts once.
    pub fn bordered(&self) -> usize {
        self.bordered.len()
    }

    /// Changes every item of a file the user edited (rated, turned, marked): the edit is the file's, so each of its links
    /// shows it. While the list loads, the file is noted, so it is read again when the list arrives. Returns the items
    /// changed, in list order (none when the list does not hold the file).
    pub fn edit(&mut self, file: FileId, loading: bool, change: impl Fn(&mut Entry)) -> Vec<usize> {
        let items = self.positions_of(file);
        for &item in &items {
            let Some(e) = self.entries.get_mut(item) else { continue };
            let link = e.link;
            let before = is_bordered(e);
            change(&mut *e);
            let after = is_bordered(e);
            let waiting = e.pending_turns != Turns::NONE;
            self.count_bordered(file, before, after);
            self.note_pending(link, item, waiting);
        }
        if !items.is_empty() {
            self.revision += 1;
            if loading {
                self.edited.push(file);
            }
        }
        items
    }

    /// One entry of `file` went from bordered `before` to `after`.
    fn count_bordered(&mut self, file: FileId, before: bool, after: bool) {
        match (before, after) {
            (false, true) => *self.bordered.entry(file).or_default() += 1,
            (true, false) => {
                if let Some(n) = self.bordered.get_mut(&file) {
                    *n -= 1;
                    if *n == 0 {
                        self.bordered.remove(&file);
                    }
                }
            }
            _ => {}
        }
    }

    /// The item `item` (of link `link`) is in the pending set when its turns wait (`waiting`), and out of it when they
    /// don't.
    fn note_pending(&mut self, link: LinkId, item: usize, waiting: bool) {
        if waiting {
            self.pending.insert(link, item);
        } else {
            self.pending.remove(&link);
        }
    }

    /// Files were turned, while the list loads: the list on its way may predate the turns.
    pub fn note_turns_written(&mut self, loading: bool) {
        if loading {
            self.turned = true;
        }
    }

    /// Whether turns were written while the list loaded, and resets that.
    pub fn take_turned(&mut self) -> bool {
        core::mem::take(&mut self.turned)
    }

    /// The files whose turns still wait to be written (their rotation is queued, not yet written), each once, to be read
    /// again (`refresh_turned`), with the revision the read is made at. `None` when no turn waits.
    pub fn turned_request(&self) -> Option<(Vec<FileId>, u64)> {
        if self.pending.is_empty() {
            return None;
        }
        let files: BTreeSet<FileId> = self.pending.values().filter_map(|&i| self.id_at(i)).collect();
        Some((files.into_iter().collect(), self.revision))
    }

    /// The entries read again for the files `turned_request` named (`fresh`: an entry for each present link of each file
    /// the catalog still has, the rest are gone or unreadable). Applied only when nothing changed the entries since the
    /// read was made at `revision`: otherwise `None`, and the read is made again. Each waiting item takes its link's
    /// entry; only the entries that changed are reported.
    pub fn refresh_turned(&mut self, revision: u64, fresh: Vec<Entry>) -> Option<Turned> {
        if revision != self.revision {
            return None;
        }
        let mut turned = Turned::default();
        // Each changed entry's file and bordered state, before and after, counted once the entries are let go.
        let mut bordered = Vec::new();
        for fresh in fresh {
            let Some(&i) = self.pending.get(&fresh.link) else { continue };
            let Some(entry) = self.entries.get_mut(i) else { continue };
            if fresh == *entry {
                continue;
            }
            turned.reshaped |= fresh.aspect() != entry.aspect();
            bordered.push((fresh.id, is_bordered(entry), is_bordered(&fresh)));
            if fresh.pending_turns == Turns::NONE {
                self.pending.remove(&fresh.link);
            }
            *entry = fresh;
            turned.changed.push(i);
        }
        for (file, before, after) in bordered {
            self.count_bordered(file, before, after);
        }
        turned.changed.sort_unstable();
        // A changed entry is a change to what is listed: the revision counts it, so a read made before it is refused.
        if !turned.changed.is_empty() {
            self.revision += 1;
        }
        Some(turned)
    }

    /// Where the selection goes once the list `self` holds is shown, `old` being the list it replaces (`swap_entries`'s
    /// result): the item that was current (its link, at `old_current` in `old`) when it is still listed, else the
    /// nearest item after it that is, else the nearest before it; none when no item of `old` is listed. The anchor is
    /// kept only when the selection is. `old_current` is `None` when nothing was selected.
    pub fn selection_after(
        &self,
        old: &[Entry],
        keep: bool,
        old_current: Option<usize>,
        anchor: Option<LinkId>,
    ) -> Selection {
        let current = match (keep, old_current) {
            (false, _) | (true, None) => None,
            (true, Some(k)) if old.get(k).is_some() => {
                self.nearest_listed(old, k, true).or_else(|| self.nearest_listed(old, k, false))
            }
            // The current item is not in `old` (no list was shown): the index it had, clamped as before.
            (true, Some(k)) => self.entries.len().checked_sub(1).map(|last| k.min(last)),
        };
        let anchor = if keep { anchor.and_then(|id| self.position_of(id)) } else { None };
        Selection { current, anchor }
    }

    /// The new index of the nearest item of `old`, from `k` on one side of it (after it, from `k` itself, when `after`;
    /// else before it) whose link is still listed. `old` is searched in increments that double in size outward, so a
    /// near survivor costs a small scan; each increment is one pass over the new list.
    fn nearest_listed(&self, old: &[Entry], k: usize, after: bool) -> Option<usize> {
        let mut step = 1;
        let mut edge = k;
        loop {
            let increment = if after {
                if edge >= old.len() {
                    return None;
                }
                let end = edge.saturating_add(step).min(old.len());
                let increment = edge..end;
                edge = end;
                increment
            } else {
                if edge == 0 {
                    return None;
                }
                let start = edge.saturating_sub(step);
                let increment = start..edge;
                edge = start;
                increment
            };
            if let Some(n) = self.listed_in(old, increment, after) {
                return Some(n);
            }
            step = step.saturating_mul(2);
        }
    }

    /// The new index of the listed item among the old items of `increment` (by their links): the one nearest the
    /// current, the least old index when `after`, else the greatest.
    fn listed_in(&self, old: &[Entry], increment: Range<usize>, after: bool) -> Option<usize> {
        let links: BTreeMap<LinkId, usize> =
            old.get(increment.clone())?.iter().zip(increment).map(|(e, o)| (e.link, o)).collect();
        let found = self.entries.iter().enumerate().filter_map(|(n, e)| links.get(&e.link).map(|&o| (o, n)));
        let nearest = if after { found.min() } else { found.max() };
        nearest.map(|(_, n)| n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_model::grid::Borders;
    use pg_model::media::Ext;
    use pg_model::orientation::Orientation;
    use pg_model::rating::Rating;

    /// A landscape image (or portrait, when `h > w`) of file `id`, at its one link (of the same id).
    fn entry(id: i64, w: u32, h: u32) -> Entry {
        Entry {
            link: LinkId::new(id),
            id: FileId::new(id),
            mtime: 0,
            content_gen: 1,
            turns_queued: 0,
            volume: 0,
            width: w,
            height: h,
            duration_ms: Entry::NO_DURATION,
            ext: Ext::of("jpg").unwrap(),
            turns: Turns::NONE,
            pending_turns: Turns::NONE,
            rating: None,
            verdict: None,
            fix: false,
            animated: false,
            orientation: Orientation::UPRIGHT,
            exif_orientation: Orientation::UPRIGHT,
            cut: [0; 4],
            borders: Borders::Unknown,
        }
    }

    /// Lays `entries` out as a list, the way the desktop does: a reset, then committed.
    fn show(g: &mut Grid, entries: Vec<Entry>) {
        g.swap_entries(entries);
        let plan = g.plan(Changed::All);
        assert_eq!(plan.shape(), Shape::Reset);
        assert!(g.commit(plan).is_empty());
    }

    /// Square items, three to a row at this size: 3 items are one row, 4 are two.
    fn square_grid(entries: Vec<Entry>) -> Grid {
        let mut g = Grid::default();
        g.set_size(300.0, 100.0, 0.0);
        show(&mut g, entries);
        g
    }

    #[test]
    fn a_refresh_with_the_same_items_changes_nothing() {
        let mut g = square_grid((1..=4).map(|i| entry(i, 100, 100)).collect());
        let shown = g.entries().to_vec();
        let plan = g.plan(Changed::List(&shown));
        assert_eq!(plan.shape(), Shape::Same);
        assert!(g.commit(plan).is_empty());
    }

    #[test]
    fn a_list_that_grows_inserts_the_rows_it_adds_and_changes_no_other_row() {
        let mut g = square_grid((1..=3).map(|i| entry(i, 100, 100)).collect());
        let shown = g.swap_entries((1..=4).map(|i| entry(i, 100, 100)).collect());
        let plan = g.plan(Changed::List(&shown));
        assert_eq!(plan.shape(), Shape::Insert(1..2));
        assert!(g.commit(plan).is_empty());
        assert_eq!(g.rows().len(), 2);
    }

    #[test]
    fn an_item_turned_into_another_shape_changes_its_row_span_and_height_together() {
        let mut g = square_grid((1..=4).map(|i| entry(i, 100, 100)).collect());
        // Item 1 becomes wide: its row's span changes, so the row's span and height are sent, not its items alone.
        let mut wide = g.entries().to_vec();
        wide[0] = entry(1, 300, 100);
        let shown = g.swap_entries(wide);
        let plan = g.plan(Changed::List(&shown));
        assert_eq!(plan.shape(), Shape::Same);
        let updates = g.commit(plan);
        assert!(updates.iter().any(|u| u.span && u.height && !u.items), "{updates:?}");
    }

    #[test]
    fn an_item_changed_in_place_signals_its_row_items_alone() {
        let mut g = square_grid((1..=4).map(|i| entry(i, 100, 100)).collect());
        let shown = g.entries().to_vec();
        let mut rated = shown.clone();
        rated[3].rating = Rating::new(4);
        g.swap_entries(rated);
        let plan = g.plan(Changed::List(&shown));
        let updates = g.commit(plan);
        assert_eq!(
            updates,
            vec![Update { rows: 1..2, span: false, items: true, height: false }],
            "only the row of the changed item"
        );
    }

    #[test]
    fn touch_returns_the_rows_of_the_items() {
        let mut g = square_grid((1..=4).map(|i| entry(i, 100, 100)).collect());
        assert_eq!(g.touch(&[3, 0]), vec![0, 1]);
        assert!(Grid::default().touch(&[0]).is_empty());
    }

    #[test]
    fn a_request_keeps_the_selection_only_for_a_refresh_of_the_list_shown() {
        let mut g = Grid::default();
        g.request(false, false, 1);
        assert!(!g.keep());
        // A refresh asked while a folder change is still loading doesn't keep the selection made in that folder.
        g.request(true, true, 2);
        assert!(!g.keep());
        // Once nothing is loading, a refresh keeps it.
        g.request(true, false, 3);
        assert!(g.keep());
        // The generation is the one given: the controller's, never one of the grid's own.
        assert_eq!(g.generation(), 3);
    }

    #[test]
    fn a_stale_list_is_dropped_and_a_list_under_the_viewer_is_held_until_it_closes() {
        let mut g = Grid::default();
        let (old, new) = (1, 2);
        g.request(false, false, old);
        g.request(false, false, new);
        assert!(matches!(g.arrive(old, vec![entry(1, 1, 1)], false), Arrival::Stale));
        let list = vec![entry(2, 1, 1)];
        assert!(matches!(g.arrive(new, list.clone(), true), Arrival::Held));
        assert_eq!(g.release_held(), Some((new, list.clone())));
        assert_eq!(g.release_held(), None);
        assert!(matches!(g.arrive(new, list.clone(), false), Arrival::Ready(l) if l == list));
    }

    #[test]
    fn a_held_list_counts_as_held_only_while_it_is_the_newest_request() {
        let mut g = Grid::default();
        let first = 1;
        g.request(false, false, first);
        assert!(!g.is_held());
        assert!(matches!(g.arrive(first, vec![entry(1, 1, 1)], true), Arrival::Held));
        assert!(g.is_held());
        // A newer list is asked for: the held one is stale and the newer one is still loading.
        let second = 2;
        g.request(false, true, second);
        assert!(!g.is_held());
        assert!(matches!(g.arrive(second, vec![entry(2, 1, 1)], false), Arrival::Ready(_)));
        assert!(!g.is_held());
    }

    #[test]
    fn files_edited_while_the_list_loaded_are_read_again_when_it_arrives() {
        let mut g = Grid::default();
        let generation = 7;
        g.request(false, false, generation);
        g.swap_entries(vec![entry(1, 1, 1), entry(2, 1, 1)]);
        // File 2 is rated while the list is still loading (loading is the desktop's flag).
        assert_eq!(g.edit(FileId::new(2), true, |e| e.rating = Rating::new(5)), [1]);
        let fresh = Entry { rating: Rating::new(3), ..entry(2, 1, 1) };
        // Arrival asks for the one edited file's entry; the reload's answer finishes the list.
        let Arrival::Reloading(reads) = g.arrive(generation, vec![entry(1, 1, 1), entry(2, 1, 1)], false) else {
            panic!("the list waits for the edited file");
        };
        assert_eq!(reads, [FileId::new(2)]);
        let Arrival::Ready(list) = g.reloaded(generation, vec![fresh], false) else {
            panic!("the list is ready");
        };
        assert_eq!(list[1], fresh);
        assert_eq!(list[0], entry(1, 1, 1));
    }

    /// A file shown at two links (two entries of one file) is read again once, and each entry takes its own link's read.
    #[test]
    fn a_file_at_two_links_takes_each_links_read() {
        let mut g = Grid::default();
        let generation = 3;
        g.request(false, false, generation);
        let second = Entry { link: LinkId::new(9), ..entry(2, 1, 1) };
        let list = vec![entry(1, 1, 1), entry(2, 1, 1), second];
        g.swap_entries(list.clone());
        assert_eq!(g.edit(FileId::new(2), true, |e| e.rating = Rating::new(5)), [1, 2], "the file's two entries");
        let Arrival::Reloading(reads) = g.arrive(generation, list, false) else {
            panic!("the list waits for the edited file");
        };
        assert_eq!(reads, [FileId::new(2)], "the file is read once for its two entries");
        let fresh = [Entry { rating: Rating::new(5), ..entry(2, 1, 1) }, Entry { rating: Rating::new(5), ..second }];
        let Arrival::Ready(shown) = g.reloaded(generation, fresh.to_vec(), false) else {
            panic!("the list is ready");
        };
        assert_eq!(shown[1..], fresh, "each entry is its own link's");
    }

    #[test]
    fn a_reload_that_a_newer_request_outdates_is_stale() {
        let mut g = Grid::default();
        g.request(false, false, 1);
        g.swap_entries(vec![entry(1, 1, 1)]);
        g.edit(FileId::new(1), true, |e| e.rating = Rating::new(5));
        assert!(matches!(g.arrive(1, vec![entry(1, 1, 1)], false), Arrival::Reloading(_)));
        g.request(false, false, 2);
        assert!(matches!(g.reloaded(1, Vec::new(), false), Arrival::Stale));
    }

    #[test]
    fn a_turn_written_while_loading_is_noted_for_the_next_list() {
        let mut g = Grid::default();
        g.note_turns_written(false);
        assert!(!g.take_turned());
        g.note_turns_written(true);
        assert!(g.take_turned());
        assert!(!g.take_turned());
    }

    #[test]
    fn a_refresh_of_turns_reports_the_items_whose_entries_changed_and_whether_one_changed_shape() {
        // A 100 × 50 file waiting for a quarter turn: the grid already shows it as 50 × 100 (its aspect is 0.5).
        let mut waiting = entry(1, 100, 50);
        waiting.pending_turns = Turns::new(1);
        let mut g = Grid::default();
        g.swap_entries(vec![entry(9, 1, 1), waiting, entry(3, 1, 1)]);
        // Only the file that waits is asked for.
        let (ids, revision) = g.turned_request().expect("one turn waits");
        assert_eq!(ids, vec![FileId::new(1)]);
        // The turn is written: the file is stored turned, so it shows the same shape and no row changes.
        let fresh = Entry { turns: Turns::new(1), ..entry(1, 50, 100) };
        assert_eq!(g.refresh_turned(revision, vec![fresh]), Some(Turned { changed: vec![1], reshaped: false }));
        // Nothing waits any more, so nothing is read.
        assert_eq!(g.turned_request(), None);

        // Another turn that stores the file unturned shows it as 100 × 50 instead: its row changes.
        let mut waiting = entry(2, 100, 50);
        waiting.pending_turns = Turns::new(1);
        g.swap_entries(vec![waiting]);
        let (_, revision) = g.turned_request().expect("the turn waits");
        let turned = g.refresh_turned(revision, vec![entry(2, 100, 50)]);
        assert_eq!(turned, Some(Turned { changed: vec![0], reshaped: true }));
    }

    #[test]
    fn a_refresh_read_before_an_edit_of_the_entries_is_not_applied() {
        let mut waiting = entry(1, 100, 50);
        waiting.pending_turns = Turns::new(1);
        let mut g = Grid::default();
        g.swap_entries(vec![waiting]);
        let (_, revision) = g.turned_request().expect("the turn waits");
        // Rated while the read was on its way: the read predates the rating, so it is not applied, and the read is made
        // again.
        g.edit(FileId::new(1), false, |e| e.rating = Rating::new(4));
        assert_eq!(g.refresh_turned(revision, vec![entry(1, 100, 50)]), None);
        let (_, revision) = g.turned_request().expect("the turn still waits");
        // The turn is stored as well: the file is turned, so it shows the shape the grid already has.
        let fresh = Entry { rating: Rating::new(4), turns: Turns::new(1), ..entry(1, 50, 100) };
        assert_eq!(g.refresh_turned(revision, vec![fresh]), Some(Turned { changed: vec![0], reshaped: false }));
        assert_eq!(g.turned_request(), None);
    }

    /// A press shows on the entry from the moment it is made, and a read whose counter reaches it counts it once: the
    /// read's pending turns already hold it. A refused press is taken back, and the count settles.
    #[test]
    fn a_press_is_counted_once_by_the_read_that_reaches_it_and_a_refused_one_is_taken_back() {
        let mut count = TurnCount::new(4);
        let before = Entry { turns_queued: 4, ..entry(1, 1, 1) };
        count.press(Turns::new(1));
        assert_eq!(count.pending(&before), Turns::new(1), "shown while in flight");
        count.written();
        assert!(!count.settled(), "committed, but no read counts it yet");
        assert_eq!(count.pending(&before), Turns::new(1), "a read from before the commit still shows it");
        // The read after the commit: its counter reaches the press, and its pending turns hold it.
        count.read(5);
        let after = Entry { turns_queued: 5, pending_turns: Turns::new(1), ..entry(1, 1, 1) };
        assert_eq!(count.pending(&after), Turns::new(1), "counted once");
        assert!(count.settled());

        // A counterclockwise press is three quarter turns; refused, it is taken back to none.
        let mut count = TurnCount::new(0);
        count.press(Turns::new(3));
        assert_eq!(count.pending(&entry(1, 1, 1)), Turns::new(3));
        count.refused(Turns::new(3));
        assert_eq!(count.pending(&entry(1, 1, 1)), Turns::NONE);
        assert!(count.settled());
    }

    #[test]
    fn a_new_size_is_one_update_for_every_row() {
        // Four squares: three to a row at 300 px, two at 200 px.
        let mut g = square_grid((1..=4).map(|i| entry(i, 100, 100)).collect());
        assert_eq!(g.rows().len(), 2);
        g.set_size(200.0, 100.0, 0.0);
        let plan = g.plan(Changed::Nothing);
        assert_eq!(plan.shape(), Shape::Same);
        assert_eq!(g.commit(plan), vec![Update { rows: 0..2, span: true, items: false, height: true }]);
        assert_eq!(g.rows().iter().map(|r| r.count).collect::<Vec<_>>(), vec![2, 2]);
    }

    #[test]
    fn the_selection_follows_its_link_or_takes_the_place_of_a_removed_one() {
        let mut g = Grid::default();
        // File 2 at two links (2 and 9): the selection is the second one's item, not the file's first.
        let second = Entry { link: LinkId::new(9), ..entry(2, 1, 1) };
        let first = vec![entry(1, 1, 1), entry(2, 1, 1), entry(3, 1, 1), second];
        g.swap_entries(first.clone());
        // Kept, the link is there: it's selected where it is now; the anchor too.
        assert_eq!(
            g.selection_after(&first, true, Some(3), Some(LinkId::new(1))),
            Selection { current: Some(3), anchor: Some(0) }
        );
        // Kept, the link left the list: the next item listed after it, and no anchor.
        let old = g.swap_entries(vec![entry(1, 1, 1), entry(3, 1, 1)]);
        assert_eq!(
            g.selection_after(&old, true, Some(1), Some(LinkId::new(9))),
            Selection { current: Some(1), anchor: None }
        );
        // Not kept: nothing is selected.
        assert_eq!(g.selection_after(&old, false, Some(1), None), Selection { current: None, anchor: None });
    }

    /// Five hundred items with the first two hundred culled: a selection on a culled item lands on the first survivor
    /// after it, not on the item that many places further on.
    #[test]
    fn a_cull_of_the_first_200_of_500_lands_the_selection_on_the_next_survivor() {
        let mut g = Grid::default();
        g.swap_entries((1..=500).map(|i| entry(i, 1, 1)).collect());
        let old = g.swap_entries((201..=500).map(|i| entry(i, 1, 1)).collect());
        // Item 150 (link 151) was culled: link 201 is the first survivor after it, at the top of the new list.
        assert_eq!(g.selection_after(&old, true, Some(150), None), Selection { current: Some(0), anchor: None });
        // Item 350 (link 351) survives, so it stays selected where it is now.
        assert_eq!(g.selection_after(&old, true, Some(350), None), Selection { current: Some(150), anchor: None });
    }

    /// The last photo is rejected: the selection falls back to the survivor before it, and with none left, to nothing.
    #[test]
    fn the_successor_rule_on_the_last_photo_falls_back_to_the_one_before_it() {
        let mut g = Grid::default();
        g.swap_entries(vec![entry(1, 1, 1), entry(2, 1, 1), entry(3, 1, 1)]);
        let old = g.swap_entries(vec![entry(1, 1, 1), entry(2, 1, 1)]);
        assert_eq!(g.selection_after(&old, true, Some(2), None), Selection { current: Some(1), anchor: None });
        let old = g.swap_entries(Vec::new());
        assert_eq!(g.selection_after(&old, true, Some(1), None), Selection { current: None, anchor: None });
    }

    /// The viewer is open while a refresh loads: the list is held, and applied when the viewer closes. Its selection
    /// follows the item that was current in the list shown before, as it does when the list is shown at once.
    #[test]
    fn a_held_list_applied_on_viewer_close_selects_the_successor() {
        let mut g = Grid::default();
        g.swap_entries(vec![entry(1, 1, 1), entry(2, 1, 1), entry(3, 1, 1)]);
        g.request(true, false, 7);
        assert!(matches!(g.arrive(7, vec![entry(1, 1, 1), entry(3, 1, 1)], true), Arrival::Held));
        // The viewer closes: the held list is applied, and the list it replaces is the one shown before.
        let (_, held) = g.release_held().unwrap();
        let old = g.swap_entries(held);
        assert_eq!(g.selection_after(&old, true, Some(1), None), Selection { current: Some(1), anchor: None });
    }

    /// A file at two links is two items: an edit shows on both, it is bordered once, and a turn waiting on it is read
    /// once and taken by each item from its own link's entry.
    #[test]
    fn a_file_at_two_links_is_edited_counted_and_refreshed_as_one_file() {
        let mut g = Grid::default();
        let second = Entry { link: LinkId::new(9), ..entry(2, 1, 1) };
        g.swap_entries(vec![entry(1, 1, 1), entry(2, 1, 1), second]);
        assert_eq!(g.positions_of(FileId::new(2)), [1, 2]);
        assert_eq!(g.files(|_| true), [FileId::new(1), FileId::new(2)]);
        // Borders found on file 2: both its items, one file to crop.
        assert_eq!(g.edit(FileId::new(2), false, |e| e.borders = Borders::Found), [1, 2]);
        assert_eq!(g.bordered(), 1);
        g.edit(FileId::new(2), false, |e| e.borders = Borders::Marked);
        assert_eq!(g.bordered(), 0);
        // A turn pressed on file 2 waits on both items; the file is read once.
        g.edit(FileId::new(2), false, |e| e.pending_turns = Turns::new(1));
        let (ids, revision) = g.turned_request().expect("the turn waits");
        assert_eq!(ids, [FileId::new(2)]);
        let fresh = [
            Entry { turns: Turns::new(1), borders: Borders::Marked, ..entry(2, 1, 1) },
            Entry { turns: Turns::new(1), borders: Borders::Marked, ..second },
        ];
        let turned = g.refresh_turned(revision, fresh.to_vec()).expect("read at the revision");
        assert_eq!(turned.changed, [1, 2]);
        assert_eq!(g.entries()[1..], fresh, "each item its own link's");
        assert_eq!(g.turned_request(), None);
    }

    /// A rejected file with borders found is not bordered: it is not counted, nor listed to be cut.
    #[test]
    fn a_rejected_file_with_borders_found_is_not_bordered() {
        let mut g = square_grid(vec![entry(1, 100, 100), entry(2, 100, 100)]);
        g.edit(FileId::new(1), false, |e| e.borders = Borders::Found);
        g.edit(FileId::new(2), false, |e| e.borders = Borders::Found);
        assert_eq!(g.bordered(), 2);
        assert_eq!(g.edit(FileId::new(1), false, |e| e.verdict = Some(Verdict::Reject)), [0]);
        assert_eq!(g.bordered(), 1);
        assert_eq!(g.files(is_bordered), [FileId::new(2)]);
        // A maybe is not a reject: the file is cut as before.
        g.edit(FileId::new(1), false, |e| e.verdict = Some(Verdict::Maybe));
        assert_eq!(g.bordered(), 2);
    }

    /// A verdict set while the list loads is read again when the list arrives, as a rating is.
    #[test]
    fn a_verdict_edited_while_the_list_loaded_is_read_again_when_it_arrives() {
        let mut g = Grid::default();
        let generation = 7;
        g.request(false, false, generation);
        g.swap_entries(vec![entry(1, 1, 1), entry(2, 1, 1)]);
        assert_eq!(g.edit(FileId::new(2), true, |e| e.verdict = Some(Verdict::Pick)), [1]);
        let fresh = Entry { verdict: Some(Verdict::Pick), ..entry(2, 1, 1) };
        let Arrival::Reloading(reads) = g.arrive(generation, vec![entry(1, 1, 1), entry(2, 1, 1)], false) else {
            panic!("the list waits for the edited file");
        };
        assert_eq!(reads, [FileId::new(2)]);
        let Arrival::Ready(list) = g.reloaded(generation, vec![fresh], false) else {
            panic!("the list is ready");
        };
        assert_eq!(list[1], fresh);
    }

    /// A Reject edited while the reads of an earlier edit are on their way is read again before the list is shown.
    #[test]
    fn a_reject_edited_between_arrive_and_reloaded_is_read_again() {
        let mut g = Grid::default();
        g.request(false, false, 7);
        g.swap_entries(vec![entry(1, 1, 1), entry(2, 1, 1)]);
        assert_eq!(g.edit(FileId::new(2), true, |e| e.verdict = Some(Verdict::Pick)), [1]);
        let Arrival::Reloading(reads) = g.arrive(7, vec![entry(1, 1, 1), entry(2, 1, 1)], false) else {
            panic!("the list waits for the edited file");
        };
        assert_eq!(reads, [FileId::new(2)]);
        assert_eq!(g.edit(FileId::new(1), true, |e| e.verdict = Some(Verdict::Reject)), [0]);
        let pick = Entry { verdict: Some(Verdict::Pick), ..entry(2, 1, 1) };
        let Arrival::Reloading(again) = g.reloaded(7, vec![pick], false) else {
            panic!("the Reject edited meanwhile is read again");
        };
        assert_eq!(again, [FileId::new(1)]);
        let reject = Entry { verdict: Some(Verdict::Reject), ..entry(1, 1, 1) };
        let Arrival::Ready(list) = g.reloaded(7, vec![reject], false) else {
            panic!("the list is ready");
        };
        assert_eq!(list[0], reject, "the hide is off here: the Reject entry is kept");
    }

    /// A Reject that replaces a slot of a list that hides rejects is dropped, and counted into the list's hidden count:
    /// the read the list came with predates the rejection, so it still holds the file.
    #[test]
    fn a_reject_that_replaces_a_slot_is_dropped_and_counted_into_the_hidden_count() {
        let mut g = Grid::default();
        g.set_hides_rejected(true);
        g.request(false, false, 7);
        g.note_hidden(7, 3);
        g.swap_entries(vec![entry(1, 1, 1), entry(2, 1, 1), entry(3, 1, 1)]);
        assert_eq!(g.edit(FileId::new(2), true, |e| e.verdict = Some(Verdict::Pick)), [1]);
        let Arrival::Reloading(_) = g.arrive(7, vec![entry(1, 1, 1), entry(2, 1, 1), entry(3, 1, 1)], false) else {
            panic!("the list waits for the edited file");
        };
        let rejected = Entry { verdict: Some(Verdict::Reject), ..entry(2, 1, 1) };
        let Arrival::Ready(list) = g.reloaded(7, vec![rejected], false) else {
            panic!("the list is ready");
        };
        assert_eq!(list, [entry(1, 1, 1), entry(3, 1, 1)]);
        assert_eq!(g.take_hidden(7), Some(4), "the dropped Reject is one more hidden");
    }

    /// The same drop reaches a list held under the viewer: it is filtered before it is held, so the list applied
    /// when the viewer closes has no Reject in it, and the count goes with it.
    #[test]
    fn a_reject_under_the_viewer_is_dropped_before_the_list_is_held() {
        let mut g = Grid::default();
        g.set_hides_rejected(true);
        g.request(false, false, 7);
        g.note_hidden(7, 0);
        g.swap_entries(vec![entry(1, 1, 1), entry(2, 1, 1)]);
        assert_eq!(g.edit(FileId::new(2), true, |e| e.verdict = Some(Verdict::Pick)), [1]);
        let Arrival::Reloading(_) = g.arrive(7, vec![entry(1, 1, 1), entry(2, 1, 1)], false) else {
            panic!("the list waits for the edited file");
        };
        let rejected = Entry { verdict: Some(Verdict::Reject), ..entry(2, 1, 1) };
        let Arrival::Held = g.reloaded(7, vec![rejected], true) else {
            panic!("the viewer is open: the list is held");
        };
        let (_, held) = g.release_held().unwrap();
        assert_eq!(held, [entry(1, 1, 1)]);
        assert_eq!(g.take_hidden(7), Some(1));
    }

    /// The hidden count comes with the list of the generation asked for, and is taken once, as the list is shown.
    #[test]
    fn a_hidden_count_is_taken_once_for_the_list_it_came_with() {
        let mut g = Grid::default();
        g.request(false, false, 1);
        g.note_hidden(1, 4);
        g.note_hidden(2, 9);
        assert_eq!(g.take_hidden(1), Some(4));
        assert_eq!(g.take_hidden(1), None);
    }

    /// A request drops the count of the list before, which never arrives with the new one.
    #[test]
    fn a_request_drops_the_hidden_count_of_the_list_before() {
        let mut g = Grid::default();
        g.request(false, false, 1);
        g.note_hidden(1, 4);
        g.request(false, false, 2);
        assert_eq!(g.take_hidden(1), None);
    }

    /// A failed list kept in place of the one shown keeps its count only while the hide is the same.
    #[test]
    fn a_failed_list_keeps_the_hidden_count_only_while_the_hide_is_the_same() {
        let mut g = Grid::default();
        g.set_hides_rejected(true);
        g.request(false, false, 1);
        g.note_hidden(1, 4);
        assert_eq!(g.take_hidden(1), Some(4));
        g.request(true, false, 2);
        assert_eq!(g.take_hidden(2), None, "a failed list brings no count");
        assert!(g.keeps_hidden(), "the hide is the one the count was taken under");
        g.request(true, false, 3);
        g.set_hides_rejected(false);
        assert!(!g.keeps_hidden(), "the hide was turned off: the count is not kept");
    }
}
