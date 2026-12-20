//! The grid's list session: the list it shows (`shown`), which list is wanted, and what a change of the list or of an item sends
//! to the view. The desktop does the Qt part. A change of the rows is made in two steps, as Qt wants it: a `plan_…` makes the
//! new rows without touching the state, and the desktop opens the model's insert, remove or reset around `commit`, which puts
//! them in and returns the rows that changed in place, for a data change each.
//!
//! What grows with the list is not done here but on a copy of the list, by the desktop's workers: a layout (`layout_job`), a
//! refresh (`Coming`), and the search for an edited file's other items (`search_job`). Each answer is checked here against what
//! changed meanwhile. A list that replaces the one shown comes in parts (`stream`), and is put in with `plan_first` and
//! `plan_part`.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::ops::Range;

use pg_model::grid::{Borders, Entry};
use pg_model::ids::{FileId, LinkId};
use pg_model::rating::Rating;
use pg_model::turns::Turns;
use pg_model::verdict::Verdict;

use crate::chunks::Chunks;
use crate::layout::{self, Placement, Row};
use crate::refresh::{Changes, Refresh};
use crate::shown::{NearRows, Relaid, Shown, Size, Tail};

/// The most rows laid out at once for a photo that changed its shape. Photos all of one shape may never fall into step again.
pub(crate) const NEAR_ROWS: usize = 1000;
/// How often a refresh that came too late is handed back to the worker, before it is put in as it is.
const TRIES: u32 = 3;
/// How many files' items are remembered from the last searches.
const KNOWN: usize = 8;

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

impl Shape {
    /// The change of `was` rows at `at` into `now` others: those both have are changed in place, the rest come after them.
    fn of(at: usize, was: usize, now: usize) -> Shape {
        match now.cmp(&was) {
            Ordering::Greater => Shape::Insert(at + was..at + now),
            Ordering::Less => Shape::Remove(at + now..at + was),
            Ordering::Equal => Shape::Same,
        }
    }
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

impl Update {
    /// Whether the two tell their rows the same.
    pub(crate) fn same_roles(&self, other: &Update) -> bool {
        (self.span, self.items, self.height) == (other.span, other.items, other.height)
    }

    /// These rows were laid out again; none for no row.
    fn laid(rows: Range<usize>) -> Vec<Update> {
        if rows.is_empty() { Vec::new() } else { vec![Update { rows, span: true, items: false, height: true }] }
    }
}

/// A change made ready and not yet put in. `Grid::commit` puts it in, before the grid changes again: it was made for the rows as
/// they are now.
pub struct Plan {
    changes: Changes,
    put: Put,
}

/// What a plan puts in.
enum Put {
    /// Another list, or the same one read again.
    List(Box<Shown>),
    /// A part after the last item.
    Part(Vec<Entry>, Tail),
    /// The rows of another size.
    Layout(Relaid),
    /// A few rows around a photo that changed its shape.
    Near(NearRows),
}

impl Plan {
    /// How the model's rows change.
    pub fn shape(&self) -> &Shape {
        &self.changes.shape
    }
}

/// What `Grid::commit` did.
pub struct Committed {
    /// The rows that changed in place. Each is sent to the view.
    pub updates: Vec<Update>,
    /// The rows that hold the photos they held, at other numbers: the view is told their numbers and nothing else.
    pub renumbered: Range<usize>,
    /// What was replaced. Letting go of a whole list takes long, so it is done off the window's thread.
    pub replaced: Replaced,
}

/// What a change replaced, kept only to be let go elsewhere.
#[derive(Default)]
pub struct Replaced {
    list: Option<Box<Shown>>,
    rows: Option<Chunks<Row>>,
}

impl Replaced {
    /// Whether nothing was replaced.
    pub fn is_empty(&self) -> bool {
        self.list.is_none() && self.rows.is_none()
    }
}

/// An edit of a file, made on each of its items.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit {
    /// Its rating, `None` for none.
    Rated(Option<Rating>),
    /// Its verdict, `None` for none.
    Judged(Option<Verdict>),
    /// What is known of its borders.
    Bordered(Borders),
    /// Its fix mark.
    Fixed(bool),
    /// Quarter turns pressed, which wait to be written.
    Pressed(Turns),
    /// Quarter turns pressed whose write was refused.
    TakenBack(Turns),
    /// The entry of one of its links, read again.
    Read(Entry),
}

impl Edit {
    /// Makes the edit on an item of the file.
    fn make(&self, entry: &mut Entry) {
        match *self {
            Edit::Rated(rating) => entry.rating = rating,
            Edit::Judged(verdict) => entry.verdict = verdict,
            Edit::Bordered(borders) => entry.borders = borders,
            Edit::Fixed(fix) => entry.fix = fix,
            Edit::Pressed(turns) => entry.pending_turns = entry.pending_turns.plus(turns),
            Edit::TakenBack(turns) => entry.pending_turns = entry.pending_turns.plus(Turns::new(4 - turns.get())),
            Edit::Read(now) if now.link == entry.link => *entry = now,
            Edit::Read(_) => {}
        }
    }
}

/// The items an edit was made on.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Edited {
    /// Them, in the list's order. Their rows are sent to the view (`touch`).
    pub items: Vec<usize>,
    /// One of them changed its shape, which changes the rows (`plan_near` for each).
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

/// A refresh on its way to the window: made ready by a worker, and handed back to it when the window went on meanwhile
/// (`Grid::arrive`).
pub struct Coming {
    generation: u64,
    refresh: Refresh,
    /// How many rejects the list hides.
    hidden: usize,
    /// The edits up to this one are in it: their files were read after them.
    seen: u64,
    tries: u32,
}

impl Coming {
    /// The refresh asked for as `generation`, which hides `hidden` rejects.
    pub fn new(generation: u64, refresh: Refresh, hidden: usize) -> Coming {
        Coming { generation, refresh, hidden, seen: 0, tries: 0 }
    }

    /// Which list it is.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// How many rejects the list hides.
    pub fn hidden(&self) -> usize {
        self.hidden
    }

    /// Where the selection goes.
    pub fn selection(&self) -> Option<usize> {
        self.refresh.selection()
    }

    /// Brings it up to what the window shows by now, after it was handed back (`Arrival::Late`): `fresh` are its late files'
    /// entries, read again, and one rejected since is taken out of a list that `hides` rejects. Work for a worker.
    pub fn catch_up(&mut self, shown: &Shown, fresh: &[Entry], hides: bool, size: Size, current: Option<usize>) {
        let rejected = |e: &&Entry| hides && e.verdict == Some(Verdict::Reject);
        let gone: BTreeSet<LinkId> = fresh.iter().filter(rejected).map(|e| e.link).collect();
        self.refresh.patch(fresh);
        let taken = if gone.is_empty() { 0 } else { self.refresh.take_out(|e| gone.contains(&e.link)) };
        self.hidden += taken;
        if taken > 0 {
            self.refresh = Refresh::new(shown, self.refresh.items().clone(), size, current);
        } else {
            self.refresh.relay(size);
            self.refresh.compare_again(shown, current);
        }
    }
}

/// What to do with a refresh that came (`Grid::arrive`).
pub enum Arrival {
    /// A newer list was asked for since: it is let go, off the window's thread.
    Stale(Box<Coming>),
    /// The viewer is open: it waits for the viewer to close (`Grid::release_held`).
    Held,
    /// The window went on since it was made. These files are read again, and a worker brings it up to date
    /// (`Coming::catch_up`).
    Late(Box<Coming>, Vec<FileId>),
    /// It is put in (`Grid::plan_refresh`). The files named are behind what the window showed, which happens only to a refresh
    /// that came too late each time: they are read again once it is in, and made as edits (`Edit::Read`).
    Ready(Box<Coming>, Vec<FileId>),
}

/// A search for the items of files, over a copy of the list: work for a worker, in ranges if it likes.
pub struct Search {
    items: Chunks<Entry>,
    list: u64,
    /// In order.
    files: Vec<FileId>,
}

impl Search {
    /// How many items there are to look at.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether there is nothing to look at.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The files' items in `range`, in order.
    pub fn find(&self, range: Range<usize>) -> Vec<usize> {
        let wanted = |e: &Entry| self.files.binary_search(&e.id).is_ok();
        let items = self.items.iter_from(range.start).zip(range);
        items.filter(|(e, _)| wanted(e)).map(|(_, item)| item).collect()
    }
}

/// An edit of a file whose items are not all known.
struct Sought {
    edit: Edit,
    /// The items before this one are the edit's to change. One that came later was read after the edit, and has it.
    upto: usize,
    /// The items that have it.
    done: BTreeSet<usize>,
}

/// The items of a file, as a search found them.
struct Known {
    file: FileId,
    /// The items before this one were looked at.
    upto: usize,
    items: Vec<usize>,
}

/// The grid's items and their layout: which rows they fall in, and which are visible.
#[derive(Default)]
pub struct Grid {
    shown: Shown,
    /// The size the rows are wanted at; `shown` has the one they have.
    wanted: Size,
    /// A worker is making a layout.
    laying: bool,
    /// The edits of each file whose items are not all known yet, in the order they were made.
    seeking: BTreeMap<FileId, Vec<Sought>>,
    /// A worker is looking for items.
    searching: bool,
    /// The items of the files looked for last, so a burst of edits of one file is one search.
    known: VecDeque<Known>,
    /// The latest list asked for; older ones arriving are dropped.
    generation: u64,
    /// Whether it keeps the selection: every request since the last list shown was a refresh of the same folder.
    keep: bool,
    /// A refresh that arrived while the viewer was open.
    held: Option<Box<Coming>>,
    /// The files edited since the refresh on its way was asked for, each with the number of its latest edit: what the refresh
    /// read may be older. `None` while no refresh is on its way.
    noted: Option<BTreeMap<FileId, u64>>,
    /// The number of the last edit noted.
    edits: u64,
    /// Files were turned while the list was loading: the list may predate the turns, so turns are read again.
    turned: bool,
    /// Counts the changes to the entries (a list shown, an item edited): a read of the entries made at an earlier count
    /// predates them (`turned_request`, `refresh_turned`).
    revision: u64,
    /// Whether the list asked for last hides rejects (`set_hides_rejected`).
    hides_rejected: bool,
    /// Whether the list shown hides rejects.
    shown_hides: bool,
}

/// Whether an entry counts as bordered: its borders are found and not marked as not a border, and its file is not
/// rejected (what cropping cuts: a rejected file is never cut).
pub fn is_bordered(entry: &Entry) -> bool {
    entry.borders == Borders::Found && entry.verdict != Some(Verdict::Reject)
}

impl Grid {
    /// The list shown. A copy of it, for a worker, costs a pointer for each chunk.
    pub fn shown(&self) -> &Shown {
        &self.shown
    }

    /// The items, in the order the list has them.
    pub fn items(&self) -> &Chunks<Entry> {
        self.shown.items()
    }

    /// The item at an index (`None` outside the list).
    pub fn item(&self, item: usize) -> Option<&Entry> {
        self.items().get(item)
    }

    /// The number of items.
    pub fn len(&self) -> usize {
        self.items().len()
    }

    /// Whether the list is empty.
    pub fn is_empty(&self) -> bool {
        self.items().is_empty()
    }

    /// The rows the items are laid out in.
    pub fn rows(&self) -> &Chunks<Row> {
        self.shown.rows()
    }

    /// The file of an item (`None` outside the list).
    pub fn id_at(&self, item: usize) -> Option<FileId> {
        self.item(item).map(|e| e.id)
    }

    /// The files the list shows, each once (a file at two links has two items), in the order of their first item. The whole list
    /// is looked through.
    pub fn files(&self, keep: impl Fn(&Entry) -> bool) -> Vec<FileId> {
        let mut seen = BTreeSet::new();
        self.items().iter().filter(|e| keep(e) && seen.insert(e.id)).map(|e| e.id).collect()
    }

    /// A search for a file's items in the list shown.
    pub fn look_for(&self, file: FileId) -> Search {
        Search { items: self.items().clone(), list: self.shown.list(), files: vec![file] }
    }

    /// The layout's rows as they are placed: the items' clamped aspects, read from the entries (1 past them).
    pub fn placement(&self) -> Placement<'_, impl Fn(usize) -> f64 + '_> {
        Placement {
            rows: self.rows(),
            spacing: self.shown.size().spacing,
            len: self.len(),
            aspect: |i: usize| self.item(i).map_or(1.0, |e| layout::clamp_aspect(e.aspect())),
        }
    }

    /// The row of an item.
    pub fn row_index(&self, item: usize) -> usize {
        self.shown.row_of(item)
    }

    /// The size the rows are wanted at, for the next layout, and for every list put in from now on.
    pub fn set_size(&mut self, size: Size) {
        self.wanted = size;
    }

    /// The size the rows are wanted at (`set_size`).
    pub fn wanted(&self) -> Size {
        self.wanted
    }

    /// A layout for a worker to make (`Shown::relay`), when the rows are not those of the size wanted or of the photos' shapes.
    /// One is made at a time: `None` too while one is on its way.
    pub fn layout_job(&mut self) -> Option<(Shown, Size)> {
        let wanted = self.shown.size() != self.wanted || self.shown.is_stale();
        if self.laying || !wanted {
            return None;
        }
        self.laying = true;
        Some((self.shown.clone(), self.wanted))
    }

    /// The layout `layout_job` gave out is made. It is put in by `plan_layout`, and then the next one may be wanted.
    pub fn layout_done(&mut self) {
        self.laying = false;
    }

    /// The first part of a list that replaces the one shown.
    pub fn plan_first(&self, part: Vec<Entry>) -> Plan {
        let mut next = Shown::new(self.shown.list() + 1, self.wanted);
        next.append(part);
        let rows = next.rows().len();
        let changes = Changes { shape: Shape::Reset, updates: Vec::new(), renumbered: rows..rows };
        Plan { changes, put: Put::List(Box::new(next)) }
    }

    /// A part after the last item: rows are added at the end, and the one that was open may take more items.
    pub fn plan_part(&self, part: Vec<Entry>) -> Plan {
        let tail = self.shown.lay_part(&part);
        let added = tail.said.inserted.clone();
        let updates = tail.said.changed.map_or_else(Vec::new, |row| Update::laid(row..row + 1));
        let renumbered = added.end..added.end;
        let shape = if added.is_empty() { Shape::Same } else { Shape::Insert(added) };
        Plan { changes: Changes { shape, updates, renumbered }, put: Put::Part(part, tail) }
    }

    /// The rows of a layout a worker made. The items that came since are laid out here. `None`: it is of another list.
    pub fn plan_layout(&self, mut relaid: Relaid) -> Option<Plan> {
        if !relaid.is_of(&self.shown) {
            return None;
        }
        relaid.catch_up(&self.shown);
        let (was, now) = (self.rows().len(), relaid.rows());
        let (shape, updates) = (Shape::of(0, was, now), Update::laid(0..was.min(now)));
        Some(Plan { changes: Changes { shape, updates, renumbered: now..now }, put: Put::Layout(relaid) })
    }

    /// The rows around an item that changed its shape (`Edited::reshaped`). `None` when it is in no row.
    pub fn plan_near(&self, item: usize) -> Option<Plan> {
        let rows = self.shown.lay_near(item, NEAR_ROWS)?;
        let near = rows.near;
        let shape = Shape::of(near.at, near.removed, near.inserted);
        let updates = Update::laid(near.at..near.at + near.removed.min(near.inserted));
        let end = self.rows().len() + near.inserted - near.removed;
        Some(Plan { changes: Changes { shape, updates, renumbered: end..end }, put: Put::Near(rows) })
    }

    /// A refresh that is ready (`Arrival::Ready`).
    pub fn plan_refresh(&self, coming: Coming) -> Plan {
        let (next, changes) = coming.refresh.into_parts();
        Plan { changes, put: Put::List(Box::new(next.numbered(self.shown.list() + 1))) }
    }

    /// Where the item at the view's top is in a refresh, or the nearest one still listed.
    pub fn top_in(&self, coming: &Coming, top: usize) -> Option<usize> {
        coming.refresh.top(&self.shown, top)
    }

    /// Puts a plan in.
    pub fn commit(&mut self, plan: Plan) -> Committed {
        let Plan { changes: Changes { shape: _, updates, renumbered }, put } = plan;
        let mut replaced = Replaced::default();
        match put {
            Put::List(next) => {
                replaced.list = Some(Box::new(core::mem::replace(&mut self.shown, *next)));
                // What was edited is in what was read, or is read again (`Arrival`, `stream`).
                self.seeking.clear();
                self.known.clear();
                self.noted = None;
                self.shown_hides = self.hides_rejected;
                self.revision += 1;
            }
            Put::Part(part, tail) => self.shown.put_part(part, tail),
            Put::Layout(relaid) => replaced.rows = Some(self.shown.put_relaid(relaid)),
            Put::Near(rows) => self.shown.put_near(&rows),
        }
        Committed { updates, renumbered, replaced }
    }

    /// The rows of these items, each once: the view reads their items again.
    pub fn touch(&self, items: &[usize]) -> Vec<usize> {
        let rows: BTreeSet<usize> = items.iter().map(|&i| self.row_index(i)).collect();
        rows.into_iter().filter(|&row| row < self.rows().len()).collect()
    }

    /// Asks for a list: `generation` is the controller's for it (`Command::OpenList`, newer than any asked before),
    /// which the list must still have to be shown. A refresh of the folder shown keeps the selection, unless a folder
    /// change is still on its way (`loading`): a refresh asked meanwhile mustn't keep a selection made in another
    /// folder. Gives back a refresh that waited for the viewer, which is stale now, to be let go off the window's thread.
    pub fn request(&mut self, keep: bool, loading: bool, generation: u64) -> Option<Box<Coming>> {
        self.generation = generation;
        self.keep = keep && (self.keep || !loading);
        self.turned = false;
        // An edit before this is in what the list is read from.
        self.edits = 0;
        self.noted = self.refreshes().then(BTreeMap::new);
        self.held.take()
    }

    /// Whether the list asked for last is the one shown, read again: it is put in whole (`arrive`). Any other comes in parts, and
    /// so does a refresh with nothing on screen.
    pub fn refreshes(&self) -> bool {
        self.keep && !self.is_empty()
    }

    /// Whether the list asked for last hides rejects: the query's `hides_rejected`, as its request made it.
    pub fn set_hides_rejected(&mut self, hides: bool) {
        self.hides_rejected = hides;
    }

    /// Whether the list asked for last hides rejects (`set_hides_rejected`).
    pub fn hides_rejected(&self) -> bool {
        self.hides_rejected
    }

    /// Whether the list shown keeps its hidden count when the one asked for fails: only when both hide rejects or neither does,
    /// since the count of one is not the other's.
    pub fn keeps_hidden(&self) -> bool {
        self.shown_hides == self.hides_rejected
    }

    /// The generation of the list asked for last (`request`).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Counts the changes to the entries: what was read of them at one count may be older than what is shown at the next.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether the selection is kept over the list asked for last (`request`).
    pub fn keep(&self) -> bool {
        self.keep
    }

    /// A refresh came, from a worker or from `release_held`. It is put in when it was made for what the window shows, with
    /// `current` selected, and no file was edited since it was read. `pressed` are the files with turns that are not written
    /// yet: what was read of them lacks those. After a few tries it is put in all the same, so that it ends.
    pub fn arrive(
        &mut self,
        mut coming: Box<Coming>,
        viewing: bool,
        current: Option<usize>,
        pressed: impl IntoIterator<Item = FileId>,
    ) -> Arrival {
        if coming.generation != self.generation {
            return Arrival::Stale(coming);
        }
        if viewing {
            self.held = Some(coming);
            return Arrival::Held;
        }
        let noted = self.noted.iter().flatten().filter(|&(_, &edit)| edit > coming.seen);
        let mut late: BTreeSet<FileId> = noted.map(|(&file, _)| file).collect();
        if coming.tries == 0 {
            late.extend(pressed);
        }
        if late.is_empty() && coming.refresh.fits(&self.shown, current) {
            return Arrival::Ready(coming, Vec::new());
        }
        if coming.tries < TRIES {
            coming.tries += 1;
            coming.seen = self.edits;
            return Arrival::Late(coming, late.into_iter().collect());
        }
        coming.refresh.compare_again(&self.shown, current);
        if let Some(mine) = current.and_then(|at| self.item(at)).filter(|e| late.contains(&e.id)) {
            coming.refresh.keep(mine);
            coming.refresh.compare_again(&self.shown, current);
        }
        Arrival::Ready(coming, late.into_iter().collect())
    }

    /// The refresh that arrived while the viewer was open, when the viewer closes: to `arrive` again.
    pub fn release_held(&mut self) -> Option<Box<Coming>> {
        self.held.take()
    }

    /// Whether the refresh asked for last has arrived and waits under the viewer: loaded, not yet shown.
    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// How many of the listed files are bordered (found and not marked): what cropping them would cut. A file at two
    /// links counts once.
    pub fn bordered(&self) -> usize {
        self.shown.bordered()
    }

    /// A file's edit: noted for the refresh on its way, and for the reads of the entries.
    fn note(&mut self, file: FileId) {
        self.revision += 1;
        if let Some(noted) = &mut self.noted {
            self.edits += 1;
            noted.insert(file, self.edits);
        }
    }

    /// An edit of a file. It shows at once on those of the items `at` that are the file's, and on all of them when they are
    /// known; a worker looks for the others (`search_job`).
    pub fn edit(&mut self, file: FileId, at: &[usize], edit: Edit) -> Edited {
        self.note(file);
        let upto = self.len();
        let known = self.known.iter().find(|k| k.file == file && k.upto == upto).map(|k| k.items.clone());
        let search = known.is_none();
        let at = known.unwrap_or_else(|| at.iter().copied().filter(|&i| self.id_at(i) == Some(file)).collect());
        self.seeking.entry(file).or_default().push(Sought { edit, upto, done: BTreeSet::new() });
        let edited = self.catch_up(file, &at);
        // Every item has it. Older edits of the file, if any wait, are waiting for a search that is on its way.
        if !search && self.seeking.get(&file).is_some_and(|all| all.len() == 1) {
            self.seeking.remove(&file);
        }
        edited
    }

    /// The items take the edits of their file that they lack, in order, so none gets an older edit after a newer one.
    fn catch_up(&mut self, file: FileId, at: &[usize]) -> Edited {
        let (mut items, mut reshaped) = (BTreeSet::new(), false);
        for sought in self.seeking.get_mut(&file).into_iter().flatten() {
            for &item in at {
                if item < sought.upto && sought.done.insert(item) {
                    reshaped |= self.shown.apply(&[item], |e| sought.edit.make(e));
                    items.insert(item);
                }
            }
        }
        Edited { items: items.into_iter().collect(), reshaped }
    }

    /// A search for the items of every file that waits. One is made at a time: `None` too while one is on its way.
    pub fn search_job(&mut self) -> Option<Search> {
        if self.searching || self.seeking.is_empty() {
            return None;
        }
        self.searching = true;
        Some(Search {
            items: self.items().clone(),
            list: self.shown.list(),
            files: self.seeking.keys().copied().collect(),
        })
    }

    /// What a search found: its files' items take the edits they lack. Another list may be shown by now, and then nothing is
    /// done: what waits is looked for in that one.
    pub fn found(&mut self, search: &Search, items: &[usize]) -> Edited {
        self.searching = false;
        let mut all = Edited::default();
        if search.list != self.shown.list() {
            return all;
        }
        let mut of_file: BTreeMap<FileId, Vec<usize>> = search.files.iter().map(|&file| (file, Vec::new())).collect();
        for &item in items {
            if let Some(its) = self.id_at(item).and_then(|file| of_file.get_mut(&file)) {
                its.push(item);
            }
        }
        for (file, items) in of_file {
            let edited = self.catch_up(file, &items);
            all.reshaped |= edited.reshaped;
            all.items.extend(edited.items);
            // An edit made after more items came has those to look at too.
            if let Some(waiting) = self.seeking.get_mut(&file) {
                waiting.retain(|sought| sought.upto > search.len());
                if waiting.is_empty() {
                    self.seeking.remove(&file);
                }
            }
            self.known.retain(|k| k.file != file);
            self.known.push_back(Known { file, upto: search.len(), items });
            if self.known.len() > KNOWN {
                self.known.pop_front();
            }
        }
        all.items.sort_unstable();
        if !all.items.is_empty() {
            self.revision += 1;
        }
        all
    }

    /// Whether edits still wait for their files' other items.
    pub fn is_seeking(&self) -> bool {
        !self.seeking.is_empty()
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

    /// The item of a link whose turns wait to be written; `None` for any other.
    pub fn waiting(&self, link: LinkId) -> Option<&Entry> {
        self.shown.pending().get(&link).and_then(|&item| self.item(item))
    }

    /// The files whose turns still wait to be written (their rotation is queued, not yet written), each once, to be read
    /// again (`refresh_turned`), with the revision the read is made at. `None` when no turn waits.
    pub fn turned_request(&self) -> Option<(Vec<FileId>, u64)> {
        let files: BTreeSet<FileId> = self.shown.pending().values().filter_map(|&i| self.id_at(i)).collect();
        (!files.is_empty()).then(|| (files.into_iter().collect(), self.revision))
    }

    /// The entries read again for the files `turned_request` named (`fresh`: an entry for each present link of each file
    /// the catalog still has, the rest are gone or unreadable). Applied only when nothing changed the entries since the
    /// read was made at `revision`: otherwise `None`, and the read is made again. Each waiting item takes its link's
    /// entry; only the entries that changed are reported.
    pub fn refresh_turned(&mut self, revision: u64, fresh: Vec<Entry>) -> Option<Edited> {
        if revision != self.revision {
            return None;
        }
        let mut turned = Edited::default();
        for now in fresh {
            let Some(&item) = self.shown.pending().get(&now.link) else { continue };
            if self.item(item).is_none_or(|was| *was == now) {
                continue;
            }
            turned.reshaped |= self.shown.apply(&[item], |slot| *slot = now);
            turned.items.push(item);
            self.note(now.id);
        }
        turned.items.sort_unstable();
        Some(turned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{View, entry, see, shows, tell};
    use crate::refresh::Sharer;
    use proptest::prelude::*;

    /// Three squares are a row at this size: 3 items are one row, 4 are two.
    const SQUARES: Size = Size { width: 300.0, row_height: 100.0, spacing: 0.0 };

    fn file(id: i64) -> FileId {
        FileId::new(id)
    }

    /// A grid that shows `entries`.
    fn grid(entries: Vec<Entry>) -> Grid {
        let mut g = Grid::default();
        g.set_size(SQUARES);
        let plan = g.plan_first(entries);
        assert_eq!(plan.shape(), &Shape::Reset);
        assert!(g.commit(plan).updates.is_empty());
        g
    }

    fn squares(ids: Range<i64>) -> Vec<Entry> {
        ids.map(|id| entry(id, 100, 100)).collect()
    }

    fn all(g: &Grid) -> Vec<Entry> {
        g.items().iter().copied().collect()
    }

    /// A worker's search, and its answer.
    fn search(g: &mut Grid) -> Edited {
        let search = g.search_job().expect("a file is looked for");
        let found = search.find(0..search.len());
        g.found(&search, &found)
    }

    /// The refresh a worker makes of `entries`, for the list asked for last.
    fn refresh(g: &Grid, entries: &[Entry], hidden: usize, current: Option<usize>) -> Box<Coming> {
        let mut sharer = Sharer::new(g.items());
        sharer.part(entries.to_vec());
        Box::new(Coming::new(
            g.generation(),
            Refresh::new(g.shown(), sharer.finish(), g.wanted(), current),
            hidden,
        ))
    }

    fn put(g: &mut Grid, arrival: Arrival) -> Option<usize> {
        let Arrival::Ready(coming, late) = arrival else { panic!("the refresh is ready") };
        assert!(late.is_empty(), "{late:?}");
        let selection = coming.selection();
        let plan = g.plan_refresh(*coming);
        g.commit(plan);
        selection
    }

    #[test]
    fn a_part_inserts_the_rows_it_adds_and_sends_the_row_that_was_open() {
        let mut g = grid(squares(1..5));
        let plan = g.plan_part(squares(5..9));
        assert_eq!(plan.shape(), &Shape::Insert(2..3));
        let done = g.commit(plan);
        assert_eq!(done.updates, [Update { rows: 1..2, span: true, items: false, height: true }]);
        assert_eq!(g.rows().iter().map(|r| r.count).collect::<Vec<_>>(), [3, 3, 2]);
    }

    #[test]
    fn a_new_size_is_one_update_for_every_row() {
        let mut g = grid(squares(1..5));
        assert!(g.layout_job().is_none(), "the rows are of the size wanted");
        g.set_size(Size { width: 200.0, ..SQUARES });
        let (shown, size) = g.layout_job().unwrap();
        assert!(g.layout_job().is_none(), "one at a time");
        let plan = g.plan_layout(shown.relay(size)).unwrap();
        assert_eq!(plan.shape(), &Shape::Same);
        assert_eq!(g.commit(plan).updates, [Update { rows: 0..2, span: true, items: false, height: true }]);
        assert_eq!(g.rows().iter().map(|r| r.count).collect::<Vec<_>>(), [2, 2]);
        g.layout_done();
        assert!(g.layout_job().is_none());
    }

    #[test]
    fn touch_returns_the_rows_of_the_items() {
        let g = grid(squares(1..5));
        assert_eq!(g.touch(&[3, 0]), [0, 1]);
        assert!(Grid::default().touch(&[0]).is_empty());
    }

    #[test]
    fn a_request_keeps_the_selection_only_for_a_refresh_of_the_list_shown() {
        let mut g = grid(squares(1..3));
        g.request(false, false, 1);
        assert!(!g.keep() && !g.refreshes());
        // A refresh asked while a folder change is still loading doesn't keep the selection made in that folder.
        g.request(true, true, 2);
        assert!(!g.keep());
        // Once nothing is loading, a refresh keeps it.
        g.request(true, false, 3);
        assert!(g.keep() && g.refreshes());
        // The generation is the one given: the controller's, never one of the grid's own.
        assert_eq!(g.generation(), 3);
        // With nothing on screen a refresh comes in parts, as any list does.
        let mut empty = grid(Vec::new());
        empty.request(true, false, 1);
        assert!(empty.keep() && !empty.refreshes());
    }

    #[test]
    fn a_stale_refresh_is_dropped_and_one_under_the_viewer_is_held_until_it_closes() {
        let mut g = grid(squares(1..5));
        g.request(true, false, 1);
        let old = refresh(&g, &squares(1..4), 0, None);
        g.request(true, true, 2);
        assert!(matches!(g.arrive(old, false, None, []), Arrival::Stale(_)));
        let new = refresh(&g, &squares(1..6), 0, None);
        assert!(!g.is_held());
        assert!(matches!(g.arrive(new, true, None, []), Arrival::Held));
        assert!(g.is_held());
        let held = g.release_held().unwrap();
        assert!(!g.is_held() && g.release_held().is_none());
        let arrival = g.arrive(held, false, None, []);
        put(&mut g, arrival);
        assert_eq!(all(&g), squares(1..6));
        // A newer list is asked for: the held one is stale, and given back.
        g.request(true, false, 3);
        let held = refresh(&g, &squares(1..4), 0, None);
        assert!(matches!(g.arrive(held, true, None, []), Arrival::Held));
        assert!(g.request(true, false, 4).is_some() && !g.is_held());
    }

    /// The viewer is open while a refresh loads: applied when it closes, the selection goes to the next photo still listed.
    #[test]
    fn a_refresh_selects_the_photo_after_one_that_is_gone() {
        let mut g = grid(squares(1..4));
        g.request(true, false, 7);
        let mut left = squares(1..4);
        left.remove(1);
        let coming = refresh(&g, &left, 0, Some(1));
        let arrival = g.arrive(coming, false, Some(1), []);
        assert_eq!(put(&mut g, arrival), Some(1), "link 3");
        assert_eq!(g.item(1).map(|e| e.link), Some(LinkId::new(3)));
    }

    /// Another photo selected while the refresh was made: the worker looks for that one.
    #[test]
    fn a_selection_made_meanwhile_is_the_one_kept() {
        let mut g = grid(squares(1..9));
        g.request(true, false, 7);
        let coming = refresh(&g, &squares(3..9), 0, Some(4));
        let Arrival::Late(mut coming, files) = g.arrive(coming, false, Some(6), []) else { panic!("it is handed back") };
        assert!(files.is_empty());
        coming.catch_up(g.shown(), &[], false, g.wanted(), Some(6));
        let arrival = g.arrive(coming, false, Some(6), []);
        assert_eq!(put(&mut g, arrival), Some(4), "link 7");
    }

    /// Files edited while the refresh loaded are read again before it is shown; one edited meanwhile, once more.
    #[test]
    fn files_edited_while_a_refresh_loads_are_read_again_before_it_is_shown() {
        let mut g = grid(squares(1..4));
        g.request(true, false, 7);
        let coming = refresh(&g, &squares(1..4), 0, None);
        assert_eq!(g.edit(file(2), &[1], Edit::Rated(Rating::new(5))).items, [1]);
        let Arrival::Late(mut coming, files) = g.arrive(coming, false, None, []) else { panic!("it is handed back") };
        assert_eq!(files, [file(2)]);
        g.edit(file(1), &[0], Edit::Judged(Some(Verdict::Pick)));
        let rated = Entry { rating: Rating::new(5), ..entry(2, 100, 100) };
        coming.catch_up(g.shown(), &[rated], false, g.wanted(), None);
        let Arrival::Late(mut coming, files) = g.arrive(coming, false, None, []) else { panic!("handed back again") };
        assert_eq!(files, [file(1)], "only what was edited since");
        let picked = Entry { verdict: Some(Verdict::Pick), ..entry(1, 100, 100) };
        coming.catch_up(g.shown(), &[picked], false, g.wanted(), None);
        let arrival = g.arrive(coming, false, None, []);
        put(&mut g, arrival);
        assert_eq!(all(&g), [picked, rated, entry(3, 100, 100)]);
    }

    /// What was read of a file with a turn on its way lacks the turn: it is read again, once.
    #[test]
    fn a_file_with_a_turn_on_its_way_is_read_again_for_a_refresh() {
        let mut g = grid(squares(1..4));
        g.request(true, false, 7);
        let coming = refresh(&g, &squares(1..4), 0, None);
        let Arrival::Late(mut coming, files) = g.arrive(coming, false, None, [file(3)]) else { panic!("handed back") };
        assert_eq!(files, [file(3)]);
        coming.catch_up(g.shown(), &[], false, g.wanted(), None);
        assert!(matches!(g.arrive(coming, false, None, [file(3)]), Arrival::Ready(_, late) if late.is_empty()));
    }

    /// A file rejected while a refresh that hides rejects was read is taken out of it, and counted as hidden.
    #[test]
    fn a_file_rejected_meanwhile_is_taken_out_and_counted_as_hidden() {
        for hides in [true, false] {
            let mut g = grid(squares(1..4));
            g.set_hides_rejected(hides);
            g.request(true, false, 7);
            let coming = refresh(&g, &squares(1..4), 3, None);
            g.edit(file(2), &[1], Edit::Judged(Some(Verdict::Reject)));
            let Arrival::Late(mut coming, _) = g.arrive(coming, false, None, []) else { panic!("handed back") };
            let reject = Entry { verdict: Some(Verdict::Reject), ..entry(2, 100, 100) };
            coming.catch_up(g.shown(), &[reject], hides, g.wanted(), None);
            assert_eq!(coming.hidden(), if hides { 4 } else { 3 });
            let arrival = g.arrive(coming, false, None, []);
            put(&mut g, arrival);
            assert_eq!(all(&g).contains(&reject), !hides);
        }
    }

    /// An edit at every try: the refresh is put in all the same, with the selected photo as the window has it, and the late
    /// files are named to be read again.
    #[test]
    fn a_refresh_that_is_late_each_time_is_put_in_and_ends() {
        let mut g = grid(squares(1..9));
        g.request(true, false, 7);
        let mut coming = refresh(&g, &squares(1..9), 0, Some(3));
        for stars in 1..=3 {
            g.edit(file(4), &[3], Edit::Rated(Rating::new(stars)));
            let Arrival::Late(mut back, files) = g.arrive(coming, false, Some(3), []) else { panic!("try {stars}") };
            assert_eq!(files, [file(4)]);
            let read = Entry { rating: Rating::new(stars), ..entry(4, 100, 100) };
            back.catch_up(g.shown(), &[read], false, g.wanted(), Some(3));
            coming = back;
        }
        g.edit(file(4), &[3], Edit::Rated(Rating::new(5)));
        let Arrival::Ready(coming, late) = g.arrive(coming, false, Some(3), []) else { panic!("it ends") };
        assert_eq!(late, [file(4)]);
        let plan = g.plan_refresh(*coming);
        assert!(g.commit(plan).updates.is_empty(), "the photo stays as the window had it");
        assert_eq!(g.item(3).and_then(|e| e.rating), Rating::new(5));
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
        let waiting = Entry { pending_turns: Turns::new(1), ..entry(1, 100, 50) };
        let mut g = grid(vec![entry(9, 1, 1), waiting, entry(3, 1, 1)]);
        assert_eq!(g.waiting(LinkId::new(1)), Some(&waiting));
        assert_eq!(g.waiting(LinkId::new(3)), None);
        // Only the file that waits is asked for.
        let (ids, revision) = g.turned_request().expect("one turn waits");
        assert_eq!(ids, [file(1)]);
        // The turn is written: the file is stored turned, so it shows the same shape and no row changes.
        let fresh = Entry { turns: Turns::new(1), ..entry(1, 50, 100) };
        assert_eq!(g.refresh_turned(revision, vec![fresh]), Some(Edited { items: vec![1], reshaped: false }));
        // Nothing waits any more, so nothing is read.
        assert_eq!(g.turned_request(), None);

        // Another turn that stores the file unturned shows it as 100 × 50 instead: its row changes.
        let mut g = grid(vec![Entry { pending_turns: Turns::new(1), ..entry(2, 100, 50) }]);
        let (_, revision) = g.turned_request().expect("the turn waits");
        let turned = g.refresh_turned(revision, vec![entry(2, 100, 50)]);
        assert_eq!(turned, Some(Edited { items: vec![0], reshaped: true }));
    }

    #[test]
    fn a_refresh_read_before_an_edit_of_the_entries_is_not_applied() {
        let mut g = grid(vec![Entry { pending_turns: Turns::new(1), ..entry(1, 100, 50) }]);
        let (_, revision) = g.turned_request().expect("the turn waits");
        // Rated while the read was on its way: the read predates the rating, so it is not applied, and the read is made
        // again.
        g.edit(file(1), &[0], Edit::Rated(Rating::new(4)));
        assert_eq!(g.refresh_turned(revision, vec![entry(1, 100, 50)]), None);
        let (_, revision) = g.turned_request().expect("the turn still waits");
        // The turn is stored as well: the file is turned, so it shows the shape the grid already has.
        let fresh = Entry { rating: Rating::new(4), turns: Turns::new(1), ..entry(1, 50, 100) };
        assert_eq!(g.refresh_turned(revision, vec![fresh]), Some(Edited { items: vec![0], reshaped: false }));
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
    fn a_press_taken_back_leaves_the_turns_there_were() {
        for (were, pressed) in (0..4).flat_map(|a| (0..4).map(move |b| (Turns::new(a), Turns::new(b)))) {
            let mut e = Entry { pending_turns: were, ..entry(1, 1, 1) };
            Edit::Pressed(pressed).make(&mut e);
            assert_eq!(e.pending_turns, were.plus(pressed));
            Edit::TakenBack(pressed).make(&mut e);
            assert_eq!(e.pending_turns, were);
        }
    }

    /// A file at two links is two items: the one edited shows it at once and the other when it is found, it is bordered once,
    /// and a turn waiting on it is read once and taken by each item from its own link's entry.
    #[test]
    fn a_file_at_two_links_is_edited_counted_and_refreshed_as_one_file() {
        let second = Entry { link: LinkId::new(9), ..entry(2, 1, 1) };
        let mut g = grid(vec![entry(1, 1, 1), entry(2, 1, 1), second]);
        assert_eq!(g.files(|_| true), [file(1), file(2)]);
        let look = g.look_for(file(2));
        assert_eq!((look.find(0..3), look.find(2..3), look.find(0..1)), (vec![1, 2], vec![2], vec![]));
        // Borders found on file 2: both its items, one file to crop. Item 0 is another file's.
        assert_eq!(g.edit(file(2), &[0, 2], Edit::Bordered(Borders::Found)).items, [2]);
        assert!(g.is_seeking());
        assert_eq!(search(&mut g).items, [1]);
        assert!(!g.is_seeking());
        assert_eq!(g.bordered(), 1);
        // Its items are known now, so the next edits need no search.
        assert_eq!(g.edit(file(2), &[1], Edit::Bordered(Borders::Marked)).items, [1, 2]);
        assert_eq!(g.bordered(), 0);
        g.edit(file(2), &[1], Edit::Pressed(Turns::new(1)));
        assert!(!g.is_seeking() && g.search_job().is_none());
        let (ids, revision) = g.turned_request().expect("the turn waits");
        assert_eq!(ids, [file(2)]);
        let fresh = [
            Entry { turns: Turns::new(1), borders: Borders::Marked, ..entry(2, 1, 1) },
            Entry { turns: Turns::new(1), borders: Borders::Marked, ..second },
        ];
        let turned = g.refresh_turned(revision, fresh.to_vec()).expect("read at the revision");
        assert_eq!(turned.items, [1, 2]);
        assert_eq!(all(&g)[1..], fresh, "each item its own link's");
        assert_eq!(g.turned_request(), None);
    }

    /// Edits made while a search is on its way reach every item, in their order, and a part that comes meanwhile keeps what it
    /// was read with: a turn pressed before it came is in it.
    #[test]
    fn items_take_the_edits_they_lack_in_order_and_later_items_take_none() {
        let link = |link| Entry { link: LinkId::new(link), ..entry(2, 100, 50) };
        let mut g = grid(vec![link(2), link(3)]);
        g.edit(file(2), &[0], Edit::Pressed(Turns::new(1)));
        let first = g.search_job().unwrap();
        assert!(g.search_job().is_none(), "one at a time");
        let part = Entry { pending_turns: Turns::new(1), ..link(4) };
        let plan = g.plan_part(vec![part]);
        g.commit(plan);
        g.edit(file(2), &[0], Edit::Rated(Rating::new(2)));
        g.edit(file(2), &[0], Edit::Rated(Rating::new(3)));
        assert_eq!(g.found(&first, &first.find(0..first.len())).items, [1]);
        assert!(g.is_seeking(), "the ratings are the third item's too");
        assert_eq!(search(&mut g).items, [2]);
        assert!(!g.is_seeking());
        let done = |e| Entry { pending_turns: Turns::new(1), rating: Rating::new(3), ..e };
        assert_eq!(all(&g), [done(link(2)), done(link(3)), done(link(4))]);
    }

    /// Another list came while the search was on its way: its answer says nothing about the new one.
    #[test]
    fn a_search_of_another_list_changes_nothing() {
        let mut g = grid(squares(1..4));
        g.edit(file(2), &[], Edit::Fixed(true));
        let search = g.search_job().unwrap();
        let plan = g.plan_first(squares(2..6));
        g.commit(plan);
        assert_eq!(g.found(&search, &search.find(0..3)), Edited::default());
        assert!(!g.is_seeking() && g.search_job().is_none(), "the new list was read with the edit");
        assert_eq!(all(&g), squares(2..6));
    }

    /// A rejected file with borders found is not bordered: it is not counted, nor listed to be cut.
    #[test]
    fn a_rejected_file_with_borders_found_is_not_bordered() {
        let mut g = grid(squares(1..3));
        g.edit(file(1), &[0], Edit::Bordered(Borders::Found));
        g.edit(file(2), &[1], Edit::Bordered(Borders::Found));
        assert_eq!(g.bordered(), 2);
        assert_eq!(g.edit(file(1), &[0], Edit::Judged(Some(Verdict::Reject))).items, [0]);
        assert_eq!(g.bordered(), 1);
        assert_eq!(g.files(is_bordered), [file(2)]);
        // A maybe is not a reject: the file is cut as before.
        g.edit(file(1), &[0], Edit::Judged(Some(Verdict::Maybe)));
        assert_eq!(g.bordered(), 2);
    }

    /// A list that stays when its refresh failed keeps its hidden count only while the hide is the same.
    #[test]
    fn the_list_that_stays_keeps_its_hidden_count_only_while_the_hide_is_the_same() {
        let mut g = Grid::default();
        g.set_hides_rejected(true);
        g.request(false, false, 1);
        let plan = g.plan_first(squares(1..4));
        g.commit(plan);
        g.request(true, false, 2);
        assert!(g.keeps_hidden(), "the hide is the one the count was taken under");
        g.set_hides_rejected(false);
        assert!(!g.keeps_hidden(), "the hide was turned off: the count is not kept");
    }

    /// A refresh on its way in the random test: what the worker or the catalog has of it.
    enum Way {
        Read(Vec<Entry>),
        Made(Box<Coming>),
        Back(Box<Coming>, Vec<Entry>),
    }

    /// The window, its workers and the catalog, one step at a time.
    struct Desk {
        g: Grid,
        /// What the view was told, and nothing else.
        view: View,
        catalog: Vec<Entry>,
        current: Option<usize>,
        layout: Option<Relaid>,
        search: Option<(Search, Vec<usize>)>,
        way: Option<Way>,
        generation: u64,
        links: i64,
    }

    impl Desk {
        fn show(&mut self, plan: Plan) {
            let shape = plan.shape().clone();
            let Committed { updates, renumbered, .. } = self.g.commit(plan);
            tell(&mut self.view, &Changes { shape, updates, renumbered }, self.g.shown());
            shows(&self.view, self.g.shown());
        }

        fn show_edit(&mut self, edited: &Edited) {
            if edited.reshaped {
                for &item in &edited.items {
                    let plan = self.g.plan_near(item).unwrap();
                    self.show_unchecked(plan);
                }
            }
            for row in self.g.touch(&edited.items) {
                self.view[row] = see(self.g.shown())[row].clone();
            }
            shows(&self.view, self.g.shown());
        }

        /// One of several photos turned at once: the view has all of them only at the end.
        fn show_unchecked(&mut self, plan: Plan) {
            let shape = plan.shape().clone();
            let Committed { updates, renumbered, .. } = self.g.commit(plan);
            tell(&mut self.view, &Changes { shape, updates, renumbered }, self.g.shown());
        }

        fn entries(&self, files: &[FileId]) -> Vec<Entry> {
            self.catalog.iter().filter(|e| files.contains(&e.id)).copied().collect()
        }

        fn step(&mut self, step: u8, at: usize, n: u8) {
            match step {
                // An edit, written to the catalog, of the item pointed at.
                0..=2 if !self.g.is_empty() => {
                    let at = at % self.g.len();
                    let edit = match n % 3 {
                        0 => Edit::Rated(Rating::new(n % 6)),
                        1 => Edit::Pressed(Turns::new(n % 4)),
                        _ => Edit::Bordered(if n % 2 == 0 { Borders::Found } else { Borders::Marked }),
                    };
                    let file = self.g.id_at(at).unwrap();
                    self.catalog.iter_mut().filter(|e| e.id == file).for_each(|e| edit.make(e));
                    let edited = self.g.edit(file, &[at], edit);
                    self.show_edit(&edited);
                }
                3 => self.current = (!self.g.is_empty()).then(|| at % self.g.len()),
                4 => match self.search.take() {
                    None => {
                        self.search = self.g.search_job().map(|s| {
                            let found = s.find(0..s.len());
                            (s, found)
                        });
                    }
                    Some((search, found)) => {
                        let edited = self.g.found(&search, &found);
                        self.show_edit(&edited);
                    }
                },
                5 => self.g.set_size(Size { width: 400.0 + 150.0 * f64::from(n % 12), ..self.g.wanted() }),
                6 => match self.layout.take() {
                    None => self.layout = self.g.layout_job().map(|(shown, size)| shown.relay(size)),
                    Some(relaid) => {
                        self.g.layout_done();
                        if let Some(plan) = self.g.plan_layout(relaid) {
                            self.show(plan);
                        }
                    }
                },
                // Photos come and go in the catalog, and the list is read again.
                7 if self.way.is_none() => {
                    if n % 2 == 0 && !self.catalog.is_empty() {
                        self.catalog.remove(at % self.catalog.len());
                    } else {
                        self.links += 1;
                        let at = at % (self.catalog.len() + 1);
                        self.catalog.insert(at, entry(self.links, 300 + 100 * u32::from(n), 600));
                    }
                    self.generation += 1;
                    self.g.request(true, false, self.generation);
                    if self.g.refreshes() {
                        self.way = Some(Way::Read(self.catalog.clone()));
                    } else {
                        let plan = self.g.plan_first(self.catalog.clone());
                        self.show(plan);
                        self.current = None;
                    }
                }
                8 | 9 => self.refresh_on(),
                _ => {}
            }
        }

        fn refresh_on(&mut self) {
            self.way = match self.way.take() {
                None => None,
                Some(Way::Read(read)) => Some(Way::Made(refresh(&self.g, &read, 0, self.current))),
                Some(Way::Back(mut coming, fresh)) => {
                    coming.catch_up(self.g.shown(), &fresh, false, self.g.wanted(), self.current);
                    Some(Way::Made(coming))
                }
                Some(Way::Made(coming)) => match self.g.arrive(coming, false, self.current, []) {
                    Arrival::Late(coming, files) => Some(Way::Back(coming, self.entries(&files))),
                    Arrival::Ready(coming, late) => {
                        self.current = coming.selection();
                        let plan = self.g.plan_refresh(*coming);
                        self.show(plan);
                        for now in self.entries(&late) {
                            let edited = self.g.edit(now.id, self.current.as_slice(), Edit::Read(now));
                            self.show_edit(&edited);
                        }
                        None
                    }
                    Arrival::Stale(_) | Arrival::Held => panic!("the newest, and no viewer"),
                },
            };
        }
    }

    proptest! {
        /// Edits, searches, layouts, refreshes and selections in any order: the view, told of each change alone, always shows
        /// the grid, and once everything on its way is in, the grid is the catalog's list, laid out whole.
        #[test]
        fn whatever_comes_between_the_view_shows_the_list(
            shapes in prop::collection::vec((200u32..4000, 200u32..3000, 0u8..5), 1..120),
            steps in prop::collection::vec((0u8..10, any::<usize>(), any::<u8>()), 0..80),
        ) {
            let catalog: Vec<Entry> = (1..)
                .zip(shapes)
                .map(|(id, (w, h, kind))| Entry {
                    link: LinkId::new(id),
                    ..entry(if kind == 0 { (id - 1).max(1) } else { id }, w, h)
                })
                .collect();
            let mut g = grid(Vec::new());
            g.set_size(Size { width: 1000.0, row_height: 150.0, spacing: 4.0 });
            let plan = g.plan_first(catalog.clone());
            let links = 1000;
            g.commit(plan);
            let view = see(g.shown());
            let mut desk = Desk {
                g, view, catalog, current: None, layout: None, search: None, way: None, generation: 1, links,
            };
            for (step, at, n) in steps {
                desk.step(step, at, n);
            }
            for _ in 0..12 {
                for step in [4, 6, 8] {
                    desk.step(step, 0, 0);
                }
            }
            prop_assert!(desk.way.is_none() && !desk.g.is_seeking() && desk.layout.is_none());
            prop_assert_eq!(all(&desk.g), desk.catalog.clone());
            let mut whole = Shown::new(0, desk.g.wanted());
            whole.append(desk.catalog);
            prop_assert_eq!(see(desk.g.shown()), see(&whole), "laid out as a new list is");
            prop_assert_eq!(desk.g.bordered(), whole.bordered());
            prop_assert_eq!(desk.g.shown().pending(), whole.pending());
        }
    }
}
