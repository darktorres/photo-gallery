//! The walk's pending frames (3.1, "Frames"): the folders the walk has yet to take, last in, first out.
//!
//! **Relative to their parent** (3.1.6). A pending frame holds only what differs from its parent ([`Child`]): its name, its
//! file ID and volume, its place in the parent's listing, its device when that differs from the parent's, and whether a
//! worker may list it. The frames keep an **ancestor stack**: the folders on the walk's path, each with its whole job and
//! its count of pending children. The pending frames are those children in stack order, the deepest ancestor's on top,
//! then the next one's, and so on down; so a frame's parent is found from the counts, and its job (key, path, chain,
//! device) is rebuilt from the parent's ([`Child::job_under`]). Popping a frame first drops the ancestors with no pending
//! children left; the top one left is its parent, and the frame becomes the deepest ancestor (the folder the walk is in).
//! The ancestor stack is as deep as the path, and a frame's size does not grow with its depth.
//!
//! **RAM and spill** (3.1.4). The newest `limit` frames are held in RAM. When that part is full, its older half goes to a
//! `pg_spill::SpillStack` on the scratch disk, as codec blocks (`pg_spill::codec`) of at most a quarter of the limit each,
//! so RAM holds at most `limit` frames however many folders are pending, and the frames nearest the top stay. When no
//! more than a quarter of the limit are left in RAM, a pop first loads the newest spilled blocks back under them until
//! more are (one block, at production sizes), so the window ahead of the walk is filled from below as the walk drains
//! it, and the frame under the top is there to offer; a frame is written to the spill about once or twice.
//!
//! **Offers.** The workers' look-ahead (`pool::Pool`) holds jobs for the frames nearest the top of the RAM part only: a
//! pooled frame is offered when it is pushed, and the oldest offers are withdrawn while more than `window` of them wait
//! for a worker; the frames below are offered downward as the window frees up, frames loaded back from the spill
//! included (D-1). The window counts the offers still waiting, not those a worker has taken: a frame a worker is listing,
//! or has listed, leaves room for the next one down, so the workers are not held to the `window` frames nearest the top
//! while the bound on their listings has room. A spill withdraws the offers of the frames it moves (none while the window
//! lies in the newer half). The walk takes frames in the same order whoever lists them: the pool only changes who lists
//! a folder.
//!
//! **Relist mark.** A relist pushes its folder's children as it streams the folder; if it fails, they are dropped
//! ([`Frames::truncate_to`]). The mark it takes first ([`Frames::relist_mark`]) makes a spill close its block at the mark,
//! so the spilled part above the mark is dropped with one `SpillStack::truncate_to`, without being read back, and the
//! dropped children's offers and listings are discarded from the pool by their parent's key.
//!
//! The frames' depths are gauges (`scan.frames_ram`, `scan.frames_spilled`): [`Frames::publish`] adds what changed of this
//! walk's depths to process-wide sums, at most once per folder, and the walk's share leaves the sums when it is dropped.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use pg_model::name::Name;
use pg_platform::names::{name_from_native, units_from_utf16, units_of, units_to_utf16};
use pg_platform::native::Unit;
use pg_span::{Class, TallyHandle};
use pg_spill::codec::{BlockEncoder, decode_block};
use pg_spill::owner::Owner;
use pg_spill::scratch::{Priority, ScratchRoot};
use pg_spill::{SpillDir, SpillStack};

use crate::error::{Error, Result};
use crate::gauge::Gauge;
use crate::job::{Frame, Job, Key};
use crate::listing::DirEntry;
use crate::pool::Pool;

/// The share of the RAM limit a spilled block holds at most, and the low-water mark below which a pop loads one back: a
/// quarter, so a block loaded back fits under the frames left with room to spare.
const QUARTER: usize = 4;

/// A spilled frame's flag: a worker may list it (the codec's caller flags).
const POOLED: u8 = 1;

/// The frames held in RAM by the walks in flight, summed: the gauge `scan.frames_ram`.
pub(crate) static RAM_NOW: Gauge = Gauge::new();
/// The frames spilled by the walks in flight, summed: the gauge `scan.frames_spilled`.
pub(crate) static SPILLED_NOW: Gauge = Gauge::new();

/// The spill's writes: each spill of the RAM part (items: the frames written). Nested in the step that pushed the frame.
const SPILL: Class = Class::nested("scan.spill");
/// The spill's reads: each block loaded back (items: the frames read). Nested in the walk's `scan.pop`.
const UNSPILL: Class = Class::nested("scan.unspill");

/// The frames' tallies, of the walk's span: the spill's writes and its reads.
pub(crate) struct FrameTallies {
    spill: TallyHandle,
    unspill: TallyHandle,
}

impl FrameTallies {
    /// The tallies of the walk span `walk` (a tally scope).
    pub(crate) fn new(walk: &tracing::Span) -> FrameTallies {
        FrameTallies { spill: pg_span::tally_handle(walk, SPILL), unspill: pg_span::tally_handle(walk, UNSPILL) }
    }
}

/// What the frames have done in a walk, for its count flow (`scan.frames_*`, `scan.spilled`, `scan.unspilled`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FrameCounts {
    /// Frames pushed (the root included).
    pub(crate) pushed: u64,
    /// Frames popped for the walk to take.
    pub(crate) popped: u64,
    /// Frames dropped by a failed relist (`truncate_to`).
    pub(crate) dropped: u64,
    /// Frames written to the spill (a frame loaded back and spilled again counts each time).
    pub(crate) spilled: u64,
    /// Frames read back from the spill.
    pub(crate) unspilled: u64,
    /// Spilled frames dropped by a failed relist without being read back (`truncate_to`).
    pub(crate) spill_dropped: u64,
    /// Spills of the RAM part.
    pub(crate) spills: u64,
}

/// A pending folder as the frames hold it: what differs from its parent, whose job the rest is rebuilt from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Child {
    /// The folder's name in its parent.
    pub(crate) name: Name,
    /// The folder's file ID.
    pub(crate) id: u64,
    /// The folder's volume.
    pub(crate) volume: u64,
    /// The folder's place in its parent's listing.
    pub(crate) at: u64,
    /// The folder's device as its listing numbers it, when it differs from the parent's.
    pub(crate) device: Option<u64>,
    /// A worker may list the folder (it is not on another device, whose mount is checked first).
    pub(crate) pooled: bool,
}

impl Child {
    /// The child `e` (entry `at` of its folder's listing) of folder `parent`, on `volume`; a worker may list it when
    /// `pooled`.
    pub(crate) fn of(parent: &Job, e: &DirEntry, at: u64, volume: u64, pooled: bool) -> Child {
        let device = e.device.filter(|device| Some(*device) != parent.device);
        Child { name: e.name.clone(), id: e.file_id, volume, at, device, pooled }
    }

    /// The folder's key under `parent`: the parent's, then its place, `u64::MAX - at`, so the last entry sorts first.
    pub(crate) fn key_under(&self, parent: &Job) -> Key {
        let mut key = parent.key.clone();
        key.push(u64::MAX.saturating_sub(self.at));
        key
    }

    /// The folder's whole job under `parent`: its key, its path, its device (the parent's unless its own differs) and its
    /// chain (the parent's, then itself).
    pub(crate) fn job_under(&self, parent: &Job) -> Job {
        let mut chain = parent.chain.clone();
        chain.push((self.volume, self.id));
        Job {
            key: self.key_under(parent),
            path: parent.path.child(&self.name),
            device: self.device.or(parent.device),
            volume: self.volume,
            chain,
        }
    }
}

/// A folder on the walk's path: its job, and how many of its children are pending.
struct Ancestor {
    job: Job,
    pending: u64,
}

/// A relist's mark ([`Frames::relist_mark`]): the frames pending when the relist began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RelistMark {
    frames: u64,
}

/// The relist in progress: its mark, and the spill's position once a spill has moved every frame below the mark (the
/// block is closed there, so the position holds exactly those frames).
struct Relist {
    frames: u64,
    spill: Option<pg_spill::Mark>,
}

/// The frames of a walk: the root until it is taken, the ancestor stack, the RAM part (from `lo` up offered, within the
/// window) and the spilled part below it.
pub(crate) struct Frames<D> {
    /// The root's frame, whole (its listing is open), until the walk takes it.
    root: Option<Frame<D>>,
    /// The folders on the walk's path, the deepest last.
    ancestors: Vec<Ancestor>,
    /// The newest frames, the top at the end.
    ram: Vec<Child>,
    /// The most frames held in RAM before they spill.
    limit: usize,
    /// The most offers of pooled frames waiting for a worker at once (the look-ahead window).
    window: usize,
    /// The lowest RAM index that is offered: every pooled frame at or above it was offered to the pool (its offer is
    /// waiting, or a worker took it), and none below it is.
    lo: usize,
    /// The spilled frames' blocks, made on the first spill (`stack`).
    spilled: Option<SpillStack>,
    /// The frames in the spilled blocks.
    spilled_frames: u64,
    /// The relist in progress, if any.
    relist: Option<Relist>,
    /// The catalog's file, whose scratch root holds the spill; `None` for a catalog in memory (the system's temporary folder).
    catalog: Option<PathBuf>,
    /// The walk's tallies of the spill; `None` in the tests that drive the frames alone.
    tallies: Option<FrameTallies>,
    /// What the frames have done ([`Frames::counts`]).
    counts: FrameCounts,
    /// The depths this walk has added to the gauges' sums (RAM, spilled), as [`Frames::publish`] last left them.
    published: [u64; 2],
}

impl<D> Frames<D> {
    /// No frames, with at most `limit` in RAM, `window` of them offered, and the spill beside `catalog` (its file).
    pub(crate) fn new(limit: usize, window: usize, catalog: Option<&str>) -> Frames<D> {
        Frames {
            root: None,
            ancestors: Vec::new(),
            ram: Vec::new(),
            limit: limit.max(1),
            window,
            lo: 0,
            spilled: None,
            spilled_frames: 0,
            relist: None,
            catalog: catalog.map(PathBuf::from),
            tallies: None,
            counts: FrameCounts::default(),
            published: [0; 2],
        }
    }

    /// The same frames, with the spill's writes and reads timed in `tallies` (the walk's).
    pub(crate) fn with_tallies(mut self, tallies: FrameTallies) -> Frames<D> {
        self.tallies = Some(tallies);
        self
    }

    /// The frames pending: the root until it is taken, and the frames in RAM and spilled.
    pub(crate) fn count(&self) -> u64 {
        u64::from(self.root.is_some()).saturating_add(count(self.ram.len())).saturating_add(self.spilled_frames)
    }

    /// The frames in the spill now.
    pub(crate) fn spilled_len(&self) -> u64 {
        self.spilled_frames
    }

    /// What the frames have done so far in the walk.
    pub(crate) fn counts(&self) -> FrameCounts {
        self.counts
    }

    /// Adds what changed of this walk's depths (frames in RAM, frames spilled) to the gauges' sums since the last call.
    /// The walk calls it once per folder.
    pub(crate) fn publish(&mut self) {
        let now = [count(self.ram.len()), self.spilled_frames];
        for ((gauge, was), now) in [&RAM_NOW, &SPILLED_NOW].into_iter().zip(self.published.iter_mut()).zip(now) {
            gauge.change(*was, now);
            *was = now;
        }
    }

    /// Pushes the root's frame: the first the walk takes, whole (its listing is open).
    pub(crate) fn push_root(&mut self, frame: Frame<D>) {
        self.root = Some(frame);
        self.counts.pushed = self.counts.pushed.saturating_add(1);
    }

    /// Pushes `child` on the top, a child of the folder the walk is in (the deepest ancestor). A full RAM part spills its
    /// older half first. A pooled frame is offered to the pool at once, as the new top, and the oldest offers are
    /// withdrawn while more than the window wait.
    pub(crate) fn push(&mut self, pool: &Pool, child: Child) -> Result<()> {
        if self.ram.len() >= self.limit {
            self.spill_older_half(pool)?;
        }
        let parent = self.ancestors.last_mut().ok_or_else(no_parent)?;
        parent.pending = parent.pending.saturating_add(1);
        let offer = child.pooled.then(|| child.job_under(&parent.job));
        self.ram.push(child);
        self.counts.pushed = self.counts.pushed.saturating_add(1);
        if let Some(job) = offer {
            pool.add(vec![job]);
            self.trim(pool);
        }
        Ok(())
    }

    /// Pops the top frame, with its whole job, or `None` when none is pending; the folder becomes the deepest ancestor. A
    /// RAM part at or below the low-water mark first loads spilled blocks back under it until it is above the mark, and the
    /// window is filled again from below the offers, so the frames under the top are offered whichever part they came from.
    pub(crate) fn pop(&mut self, pool: &Pool) -> Result<Option<Frame<D>>> {
        if let Some(root) = self.root.take() {
            self.ancestors.push(Ancestor { job: root.job.clone(), pending: 0 });
            self.counts.popped = self.counts.popped.saturating_add(1);
            return Ok(Some(root));
        }
        while self.ram.len() <= self.low_water() && self.refill()? {}
        let Some(child) = self.ram.pop() else { return Ok(None) };
        self.lo = self.lo.min(self.ram.len());
        // Each finished ancestor is dropped: leaving the stack is what a folder whose subtree is done needs.
        while self.ancestors.last().is_some_and(|a| a.pending == 0) {
            drop(self.ancestors.pop());
        }
        let parent = self.ancestors.last_mut().ok_or_else(no_parent)?;
        parent.pending -= 1;
        let job = child.job_under(&parent.job);
        self.ancestors.push(Ancestor { job: job.clone(), pending: 0 });
        self.counts.popped = self.counts.popped.saturating_add(1);
        self.grow(pool);
        Ok(Some(Frame { job, dir: None, pooled: child.pooled }))
    }

    /// Marks the frames pending as a relist of the folder the walk is in begins: the children it pushes are above the
    /// mark, and [`truncate_to`](Self::truncate_to) drops them if it fails. A spill closes its block at the mark.
    pub(crate) fn relist_mark(&mut self) -> RelistMark {
        let frames = self.count();
        self.relist = Some(Relist { frames, spill: None });
        RelistMark { frames }
    }

    /// The relist ended (it does not truncate): spills no longer close their blocks at its mark.
    pub(crate) fn end_relist(&mut self) {
        self.relist = None;
    }

    /// Drops the frames pushed since `mark` (a failed relist's children; the frames before it stay), with their offers
    /// and any listings of them. The spilled part above the mark goes in O(1), as a spill closed its block at the mark.
    pub(crate) fn truncate_to(&mut self, pool: &Pool, mark: RelistMark) -> Result<()> {
        let relist = self.relist.take().filter(|r| r.frames == mark.frames);
        let total = self.count();
        if total <= mark.frames {
            return Ok(());
        }
        let dropped = total - mark.frames;
        match relist.and_then(|r| r.spill) {
            // A spill moved every frame below the mark: the spill keeps those, and every frame in RAM is above the mark.
            Some(spill_mark) => {
                self.stack()?.truncate_to(spill_mark)?;
                let unread = self.spilled_frames.saturating_sub(mark.frames);
                self.counts.spill_dropped = self.counts.spill_dropped.saturating_add(unread);
                self.spilled_frames = mark.frames;
                self.ram.clear();
            }
            // No spill crossed the mark: every frame above it is in RAM.
            None => {
                let keep = mark
                    .frames
                    .checked_sub(self.spilled_frames)
                    .and_then(|keep| usize::try_from(keep).ok())
                    .ok_or_else(|| Error::invalid("a relist's frames were spilled past its mark"))?;
                self.ram.truncate(keep);
            }
        }
        self.lo = self.lo.min(self.ram.len());
        let parent = self.ancestors.last_mut().ok_or_else(no_parent)?;
        parent.pending = parent.pending.saturating_sub(dropped);
        pool.discard_children(&parent.job.key);
        self.counts.dropped = self.counts.dropped.saturating_add(dropped);
        self.grow(pool);
        Ok(())
    }

    /// The RAM part's low-water mark: at or below it, a pop loads spilled blocks back first.
    fn low_water(&self) -> usize {
        (self.limit / QUARTER).max(1)
    }

    /// The job of the parent of the RAM frame at `index`: its place from the top of all pending frames, counted down
    /// through the ancestors' pending children (the deepest's are on top).
    fn parent_of(&self, index: usize) -> Option<&Job> {
        let mut from_top = count(self.ram.len().checked_sub(index.checked_add(1)?)?);
        for ancestor in self.ancestors.iter().rev() {
            if from_top < ancestor.pending {
                return Some(&ancestor.job);
            }
            from_top -= ancestor.pending;
        }
        None
    }

    /// The key of the RAM frame at `index`.
    fn key_at(&self, index: usize) -> Option<Key> {
        Some(self.ram.get(index)?.key_under(self.parent_of(index)?))
    }

    /// Withdraws the oldest offers while more than `window` wait for a worker: the pooled frame nearest `lo` is no longer
    /// offered (one a worker has taken keeps its listing, and the next is withdrawn in its place).
    fn trim(&mut self, pool: &Pool) {
        // The offers waiting are read again each time: a worker may take one meanwhile, and that one needs no withdrawing.
        while pool.offers_waiting() > self.window {
            let Some(at) = (self.lo..self.ram.len()).find(|&i| self.ram.get(i).is_some_and(|f| f.pooled)) else {
                break;
            };
            if let Some(key) = self.key_at(at) {
                pool.withdraw(std::slice::from_ref(&key));
            }
            self.lo = at + 1;
        }
    }

    /// Offers the pooled frames below `lo`, downward, until `window` offers wait for a worker or no frame is left in RAM.
    /// A frame a worker has listed already is passed over (the pool keeps its listing), and the next one offered.
    fn grow(&mut self, pool: &Pool) {
        loop {
            let room = self.window.saturating_sub(pool.offers_waiting());
            if room == 0 || self.lo == 0 {
                return;
            }
            let mut jobs = Vec::new();
            while jobs.len() < room && self.lo > 0 {
                self.lo -= 1;
                if let (Some(child), Some(parent)) = (self.ram.get(self.lo), self.parent_of(self.lo))
                    && child.pooled
                {
                    jobs.push(child.job_under(parent));
                }
            }
            pool.add(jobs);
        }
    }

    /// Loads the newest spilled block back under the RAM frames, in stack order; whether there was one. None of it is
    /// offered yet (`lo` moves up with the frames above it), and `grow` offers it downward within the window.
    fn refill(&mut self) -> Result<bool> {
        let began = Instant::now();
        let Some(stack) = self.spilled.as_mut() else { return Ok(false) };
        let Some(block) = stack.pop()? else { return Ok(false) };
        let mut back = decode_block(&block)?.into_iter().map(child_of).collect::<Result<Vec<Child>>>()?;
        let n = back.len();
        back.append(&mut self.ram);
        self.ram = back;
        self.lo += n;
        self.spilled_frames = self.spilled_frames.saturating_sub(count(n));
        self.counts.unspilled = self.counts.unspilled.saturating_add(count(n));
        if let Some(tallies) = &self.tallies {
            tallies.unspill.add(Some(began.elapsed()), count(n));
        }
        Ok(true)
    }

    /// Moves the older half of the RAM part to the spill, oldest first, as blocks of at most a quarter of the limit (every
    /// spilled frame is older than every RAM frame, so the stack order holds), and withdraws the offers among them: a
    /// spilled frame is offered again when it is loaded back (`refill`). A block closes at a relist's mark, and the
    /// spill's position there is kept for its truncation. The newer half stays, with its offers. The walk's first spill
    /// is said at info, with the limit it crossed.
    fn spill_older_half(&mut self, pool: &Pool) -> Result<()> {
        let began = Instant::now();
        if self.counts.spills == 0 {
            tracing::info!(
                limit = count(self.limit),
                "scan.first_spill: the walk's pending folders spill to the scratch disk"
            );
        }
        let half = (self.ram.len() / 2).max(1).min(self.ram.len());
        let keys: Vec<Key> = (self.lo.min(half)..half)
            .filter(|&i| self.ram.get(i).is_some_and(|c| c.pooled))
            .filter_map(|i| self.key_at(i))
            .collect();
        pool.withdraw(&keys);
        self.lo = self.lo.saturating_sub(half);
        // Where the relist's mark falls in the frames moved, if it does: the block closes there.
        let boundary = self
            .relist
            .as_ref()
            .filter(|r| r.spill.is_none())
            .and_then(|r| r.frames.checked_sub(self.spilled_frames))
            .filter(|&at| at <= count(half));
        let older: Vec<Child> = self.ram.drain(..half).collect();
        let block_frames = (self.limit / QUARTER).max(1);
        let stack = self.stack()?;
        let mut encoder = BlockEncoder::with_max_frames(block_frames);
        let mut spill_mark = None;
        for (i, child) in older.iter().enumerate() {
            if boundary == Some(count(i)) {
                if let Some(block) = encoder.close() {
                    stack.push(&block)?;
                }
                spill_mark = Some(stack.mark());
            }
            if let Some(block) = encoder.push(&frame_of(child))? {
                stack.push(&block)?;
            }
        }
        if let Some(block) = encoder.finish() {
            stack.push(&block)?;
        }
        if boundary == Some(count(half)) {
            spill_mark = Some(stack.mark());
        }
        if let (Some(mark), Some(relist)) = (spill_mark, self.relist.as_mut()) {
            relist.spill = Some(mark);
        }
        let n = count(half);
        self.spilled_frames = self.spilled_frames.saturating_add(n);
        self.counts.spilled = self.counts.spilled.saturating_add(n);
        self.counts.spills = self.counts.spills.saturating_add(1);
        if let Some(tallies) = &self.tallies {
            tallies.spill.add(Some(began.elapsed()), n);
        }
        Ok(())
    }

    /// The spill, made on first use.
    fn stack(&mut self) -> Result<&mut SpillStack> {
        if self.spilled.is_none() {
            let dir = self.dir()?;
            self.spilled = Some(SpillStack::new(dir)?);
        }
        match self.spilled.as_mut() {
            Some(stack) => Ok(stack),
            None => Err(Error::invalid("the walk's frame spill is missing")),
        }
    }

    /// A folder for the spill: claimed on the catalog's scratch root (the disk's room is checked, and a full disk is
    /// `ScanError::OutOfSpace`), or in the system's temporary folder for a catalog in memory.
    fn dir(&self) -> Result<SpillDir> {
        match &self.catalog {
            Some(file) => {
                let root = ScratchRoot::open(Path::new(file))?;
                Ok(root.claim(Owner::ScanFrames, 0, Priority::Pass)?)
            }
            None => {
                static SEQ: AtomicU64 = AtomicU64::new(0);
                let n = SEQ.fetch_add(1, Ordering::Relaxed);
                let path = pg_platform::dirs::temp_folder().join(format!("pg-scan-frames-{}-{n}", std::process::id()));
                // A folder an earlier process left under this name is removed first.
                match std::fs::remove_dir_all(&path) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.into()),
                }
                Ok(SpillDir::create(&path)?)
            }
        }
    }
}

impl<D> Drop for Frames<D> {
    /// The walk's share of the gauges leaves them with its frames.
    fn drop(&mut self) {
        for (gauge, was) in [&RAM_NOW, &SPILLED_NOW].into_iter().zip(self.published) {
            gauge.change(was, 0);
        }
        self.published = [0; 2];
    }
}

/// A count as the gauges and the counts hold it.
fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// The error of a frame pushed or popped with no folder above it: the walk pushes children only of the folder it is in.
fn no_parent() -> Error {
    Error::invalid("a walk frame has no parent on the ancestor stack")
}

/// A frame as the spill's codec writes it: the folder's volume, file ID and name, its place in its parent's listing as
/// the extra field (siblings are pushed in listing order, so the difference is small), its device as the aux value when
/// it differs from the parent's, and whether a worker may list it as a caller flag.
fn frame_of(child: &Child) -> pg_spill::codec::Frame {
    pg_spill::codec::Frame {
        volume: child.volume,
        id: child.id,
        name: wide(units_of(child.name.as_bytes())),
        flags: if child.pooled { POOLED } else { 0 },
        extra: child.at,
        aux: child.device,
    }
}

/// The frame a spilled codec frame holds ([`frame_of`]'s inverse).
fn child_of(frame: pg_spill::codec::Frame) -> Result<Child> {
    Ok(Child {
        name: name_from_native(&narrow(frame.name)?),
        id: frame.id,
        volume: frame.volume,
        at: frame.extra,
        device: frame.aux,
        pooled: frame.flags & POOLED != 0,
    })
}

/// A name's native units as the codec's UTF-16 units (`pg_platform::names::units_to_utf16`).
fn wide(units: Vec<Unit>) -> Vec<u16> {
    units_to_utf16(units)
}

/// The codec's units as the name's native units ([`wide`]'s inverse): one that can't be a native unit is corrupt.
fn narrow(units: Vec<u16>) -> Result<Vec<Unit>> {
    units_from_utf16(units).ok_or_else(|| Error::invalid("a walk frame in the spill is corrupt"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::{Listed, Outcome};
    use crate::pool::{AHEAD_ENTRIES, OFFER_WINDOW, Reached};
    use pg_model::rules::Path as RulePath;

    /// The root's frame: D:\r, on volume 3, device 7.
    fn root() -> Frame<()> {
        let path = RulePath { anchor: Name::from("D:"), parts: vec![Name::from("r")] };
        Frame {
            job: Job { key: Vec::new(), path, device: Some(7), volume: 3, chain: Vec::new() },
            dir: None,
            pooled: false,
        }
    }

    /// The child `name` (file ID `id`, place `at`) of the folder the walk is in, on volume 3, pooled.
    fn child(name: &str, id: u64, at: u64) -> Child {
        Child { name: Name::from(name), id, volume: 3, at, device: None, pooled: true }
    }

    /// Frames of `limit` in RAM and a window of `window`, with the root pushed and taken.
    fn walking(pool: &Pool, limit: usize, window: usize) -> Frames<()> {
        let mut frames: Frames<()> = Frames::new(limit, window, None);
        frames.push_root(root());
        assert!(frames.pop(pool).unwrap().is_some_and(|f| f.job.key.is_empty()), "the root comes first");
        frames
    }

    /// The last name of a popped frame's path.
    fn last(frame: &Frame<()>) -> String {
        frame.job.path.parts.last().map(|n| n.display().into_owned()).unwrap_or_default()
    }

    /// Past the RAM limit the frames spill and come back in LIFO order, the same as with no spill, whatever the limit.
    #[test]
    fn frames_past_the_ram_limit_spill_and_pop_last_in_first_out() {
        for limit in [1, 2, 3, 8, 100] {
            let pool = Pool::new(AHEAD_ENTRIES);
            let mut frames = walking(&pool, limit, 1);
            for i in 0..21u64 {
                let mut c = child(&format!("f{i}"), 100 + i, i);
                c.pooled = i % 2 == 0;
                frames.push(&pool, c).unwrap();
            }
            assert_eq!(frames.count(), 21);
            let mut order = Vec::new();
            while let Some(frame) = frames.pop(&pool).unwrap() {
                order.push(last(&frame));
            }
            let want: Vec<String> = (0..21).rev().map(|i| format!("f{i}")).collect();
            assert_eq!(order, want, "limit {limit}");
            if limit < 21 {
                assert!(frames.counts().spills > 0, "limit {limit} spilled");
                assert_eq!(
                    frames.counts().spilled,
                    frames.counts().unspilled,
                    "limit {limit}: every spilled frame came back"
                );
            }
        }
    }

    /// A frame's job is rebuilt from its parent's: the key, the path, the chain and the device, at every depth and
    /// through the spill (a name that is not ASCII, and a device of its own, come back as they went).
    #[test]
    fn a_frame_is_rebuilt_from_its_parent_at_every_depth_and_through_the_spill() {
        for limit in [1, 2, 100] {
            let pool = Pool::new(AHEAD_ENTRIES);
            let mut frames = walking(&pool, limit, 4);
            frames.push(&pool, child("a", 10, 0)).unwrap();
            frames.push(&pool, Child { device: Some(9), ..child("bé😀", 11, 1) }).unwrap();
            let b = frames.pop(&pool).unwrap().unwrap();
            assert_eq!(b.job.key, vec![u64::MAX - 1]);
            assert_eq!(last(&b), "bé😀");
            assert_eq!((b.job.device, b.job.volume, b.job.chain), (Some(9), 3, vec![(3, 11)]));
            frames.push(&pool, child("x", 20, 0)).unwrap();
            frames.push(&pool, child("y", 21, 1)).unwrap();
            let y = frames.pop(&pool).unwrap().unwrap();
            assert_eq!(y.job.key, vec![u64::MAX - 1, u64::MAX - 1]);
            assert_eq!(
                y.job.path.parts.iter().map(|n| n.display().into_owned()).collect::<Vec<_>>(),
                ["r", "bé😀", "y"]
            );
            assert_eq!((y.job.device, y.job.chain), (Some(9), vec![(3, 11), (3, 21)]), "the device is inherited");
            let x = frames.pop(&pool).unwrap().unwrap();
            assert_eq!((x.job.key, x.job.chain), (vec![u64::MAX - 1, u64::MAX], vec![(3, 11), (3, 20)]));
            // b and its children are done: a's parent is the root again.
            let a = frames.pop(&pool).unwrap().unwrap();
            assert_eq!(
                (a.job.key, a.job.device, a.job.chain),
                (vec![u64::MAX], Some(7), vec![(3, 10)]),
                "limit {limit}"
            );
            assert!(frames.pop(&pool).unwrap().is_none());
        }
    }

    /// The pool holds at most the window's offers, and they are the frames nearest the top.
    #[test]
    fn the_pool_holds_the_window_nearest_the_top() {
        let pool = Pool::new(AHEAD_ENTRIES);
        let mut frames = walking(&pool, 100, 3);
        for i in 0..10u64 {
            frames.push(&pool, child(&format!("f{i}"), 100 + i, i)).unwrap();
        }
        assert_eq!(pool.offered_keys(), vec![vec![u64::MAX - 9], vec![u64::MAX - 8], vec![u64::MAX - 7]]);
    }

    /// The frame the walk takes next is offered whenever one is pending, spilled or not: the RAM part keeps its newer
    /// half with its offers when it spills, and a block is loaded back under it before it runs dry, then offered (D-1).
    #[test]
    fn the_next_frame_is_offered_through_spills_and_refills() {
        let pool = Pool::new(AHEAD_ENTRIES);
        let mut frames = walking(&pool, 8, 2);
        for i in 0..40u64 {
            frames.push(&pool, child(&format!("f{i}"), 100 + i, i)).unwrap();
        }
        assert!(frames.counts().spills > 0, "the frames spilled");
        assert!(pool.offered_keys().len() <= 2, "the window bounds the offers");
        let mut popped = 0;
        while frames.count() > 0 {
            let top = frames.key_at(frames.ram.len() - 1).unwrap();
            assert!(pool.offered_keys().contains(&top), "the next frame {top:?} is offered (after {popped} pops)");
            let frame = frames.pop(&pool).unwrap().unwrap();
            assert_eq!(frame.job.key, top);
            // The walk takes the offer with the folder.
            pool.withdraw(&[top]);
            popped += 1;
        }
        assert_eq!(popped, 40);
        assert!(frames.counts().unspilled > 0, "frames came back from the spill");
    }

    /// A frame a worker listed before it was spilled is not offered again when it comes back: its listing is the one the
    /// walk takes.
    #[test]
    fn a_frame_listed_before_its_spill_is_not_offered_twice() {
        let pool = Pool::new(AHEAD_ENTRIES);
        let control = pg_jobs::control::Control::new();
        let mut frames = walking(&pool, 4, 4);
        for i in 0..4u64 {
            frames.push(&pool, child(&format!("f{i}"), 100 + i, i)).unwrap();
        }
        // A worker takes f0 (the others' offers are withdrawn first) and delivers its listing.
        let f0 = vec![u64::MAX];
        pool.withdraw(&[vec![u64::MAX - 1], vec![u64::MAX - 2], vec![u64::MAX - 3]]);
        let (taken, _) = pool.claim(&control).expect("no failure").expect("a folder is offered");
        assert_eq!(taken.key, f0);
        pool.deliver(taken, crate::job::Outcome::Streamed, Vec::new()).expect("the listing is delivered");
        for i in 4..9u64 {
            frames.push(&pool, child(&format!("f{i}"), 100 + i, i)).unwrap();
        }
        assert!(frames.counts().spills > 0);
        let mut order = Vec::new();
        while let Some(frame) = frames.pop(&pool).unwrap() {
            assert!(!pool.offered_keys().contains(&f0), "f0 has its listing already: it is not offered again");
            pool.withdraw(std::slice::from_ref(&frame.job.key));
            order.push(last(&frame));
        }
        assert_eq!(order, (0..9).rev().map(|i| format!("f{i}")).collect::<Vec<_>>());
        assert!(pool.lock().results.contains_key(&f0), "its listing is still held for the walk");
    }

    /// A failed relist's children are dropped back to its mark, with their offers and listings, and the frames before
    /// the mark stay: in RAM, and across a spill that crossed the mark (dropped without reading the spill back).
    #[test]
    fn a_failed_relists_children_are_dropped_to_its_mark() {
        for limit in [100, 4, 1] {
            let pool = Pool::new(AHEAD_ENTRIES);
            let control = pg_jobs::control::Control::new();
            let mut frames = walking(&pool, limit, 2);
            frames.push(&pool, child("before", 10, 0)).unwrap();
            frames.push(&pool, child("relisted", 11, 1)).unwrap();
            let relisted = frames.pop(&pool).unwrap().unwrap();
            pool.withdraw(std::slice::from_ref(&relisted.job.key));
            let mark = frames.relist_mark();
            assert_eq!(frames.count(), 1);
            for i in 0..12u64 {
                frames.push(&pool, child(&format!("c{i}"), 100 + i, i)).unwrap();
            }
            // A worker is listing the nearest child as the relist fails.
            let (taken, _) = pool.claim(&control).expect("no failure").expect("a child is offered");
            assert!(taken.key.starts_with(&relisted.job.key));
            frames.truncate_to(&pool, mark).unwrap();
            pool.deliver(taken, crate::job::Outcome::Streamed, Vec::new()).expect("the listing is delivered");
            assert_eq!(frames.count(), 1, "limit {limit}");
            assert_eq!(frames.counts().dropped, 12);
            let c = frames.counts();
            assert_eq!(
                c.spilled,
                c.unspilled + c.spill_dropped + frames.spilled_len(),
                "limit {limit}: the spill balances"
            );
            if limit < 12 {
                assert!(c.spill_dropped > 0, "limit {limit}: spilled children were dropped unread");
            }
            assert!(pool.lock().results.is_empty(), "the child's listing is dropped as it is delivered");
            assert!(
                pool.offered_keys().iter().all(|k| !k.starts_with(&relisted.job.key)),
                "limit {limit}: no child is offered"
            );
            let next = frames.pop(&pool).unwrap().unwrap();
            assert_eq!((last(&next), next.job.chain), ("before".to_string(), vec![(3, 10)]), "limit {limit}");
            assert!(frames.pop(&pool).unwrap().is_none());
        }
    }

    /// Every offer names its folder as the walk takes it: over a tree of several levels walked as the walk does (each
    /// popped folder's subfolders pushed, its offer taken or withdrawn), at every RAM limit and window, each key offered is
    /// a folder the walk pops later, with the same path. A wrong parent for a frame would offer a key the walk never takes,
    /// and its listing would be held for good.
    #[test]
    fn every_offer_is_a_folder_the_walk_takes_with_its_path() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        // Each folder's subfolder count, by its path below the root.
        let mut children: std::collections::BTreeMap<Vec<String>, u64> = std::collections::BTreeMap::new();
        let mut open = vec![Vec::<String>::new()];
        while let Some(path) = open.pop() {
            let n = if path.len() >= 5 { 0 } else { next(7) };
            for i in 0..n {
                let mut child = path.clone();
                child.push(format!("d{i}"));
                open.push(child);
            }
            assert!(children.insert(path, n).is_none(), "a folder is listed once");
        }
        for limit in [1, 2, 3, 5, 8, 100] {
            for window in [1, 3, 1_024] {
                let pool = Pool::new(AHEAD_ENTRIES);
                let mut frames: Frames<()> = Frames::new(limit, window, None);
                frames.push_root(root());
                let mut offered: std::collections::BTreeMap<Key, Vec<String>> = std::collections::BTreeMap::new();
                let mut taken: std::collections::BTreeMap<Key, Vec<String>> = std::collections::BTreeMap::new();
                let below_root =
                    |job: &Job| job.path.parts.iter().skip(1).map(|n| n.display().into_owned()).collect::<Vec<_>>();
                let note = |pool: &Pool, offered: &mut std::collections::BTreeMap<Key, Vec<String>>| {
                    for (key, job) in &pool.lock().pending {
                        let path = below_root(job);
                        if let Some(earlier) = offered.insert(key.clone(), path.clone()) {
                            assert_eq!(earlier, path, "a folder's key is offered with its own path");
                        }
                    }
                };
                while let Some(frame) = frames.pop(&pool).unwrap() {
                    note(&pool, &mut offered);
                    // The walk takes the folder: its offer leaves the pool.
                    pool.withdraw(std::slice::from_ref(&frame.job.key));
                    let path = below_root(&frame.job);
                    assert!(taken.insert(frame.job.key, path.clone()).is_none(), "a folder is taken once");
                    for i in 0..children[&path] {
                        let id = 1_000 + next(1_000_000);
                        frames.push(&pool, Child { pooled: i % 4 != 3, ..child(&format!("d{i}"), id, i) }).unwrap();
                        note(&pool, &mut offered);
                    }
                }
                assert_eq!(taken.len(), children.len(), "limit {limit}, window {window}: every folder taken once");
                for (key, path) in &offered {
                    assert_eq!(
                        taken.get(key),
                        Some(path),
                        "limit {limit}, window {window}: offer {key:?} is taken as offered"
                    );
                }
            }
        }
    }

    /// An inline listing of `entries` entries: it weighs `entries + 1`.
    fn listing(entries: usize) -> Outcome {
        let entry = |i: usize| DirEntry {
            name: Name::from(format!("e{i}").as_str()),
            ext: None,
            file_id: 1,
            size: 0,
            mtime: 0,
            reparse: false,
            device: None,
            created: None,
        };
        Outcome::Inline(Listed {
            rows: pg_catalog::FolderRows::default(),
            entries: (0..entries).map(entry).collect(),
            ignored: 0,
        })
    }

    /// Under a folder of 100,000 subfolders, the look-ahead stays bounded however many frames are pending and spilled.
    /// The walk takes the subfolders while workers list ahead of it between its folders, each listing of a subfolder
    /// offering three of its own, which the walk never takes (the folder changed after its listing): the offers waiting
    /// stay within the window of each kind, the listings held within the bound, and the workers' listings are the walk's
    /// for most subfolders.
    #[test]
    fn the_look_ahead_stays_bounded_under_a_folder_of_100_000_subfolders() {
        const SUBFOLDERS: u64 = 100_000;
        const AHEAD: usize = 2_000;
        const WEIGHT: usize = 5;
        let pool = Pool::new(AHEAD);
        let mut frames = walking(&pool, 16_384, OFFER_WINDOW);
        frames.push(&pool, child("big", 10, 0)).unwrap();
        let big = frames.pop(&pool).unwrap().unwrap();
        pool.withdraw(std::slice::from_ref(&big.job.key));
        let bounded = |pool: &Pool, at: &str| {
            let st = pool.lock();
            assert!(st.pending.len() <= OFFER_WINDOW, "{at}: {} of the walk's offers wait", st.pending.len());
            assert!(st.found.len() <= OFFER_WINDOW, "{at}: {} of the workers' offers wait", st.found.len());
            assert!(st.held < AHEAD + WEIGHT, "{at}: the listings held weigh {}", st.held);
        };
        for i in 0..SUBFOLDERS {
            frames.push(&pool, child(&format!("d{i}"), 100 + i, i)).unwrap();
            if i % 1_000 == 0 {
                bounded(&pool, "pushing");
            }
        }
        assert!(frames.spilled_len() > 0, "the subfolders spilled");
        let mut from_workers = 0u64;
        while let Some(frame) = frames.pop(&pool).unwrap() {
            for _ in 0..6 {
                let Some((job, _)) = pool.try_claim().expect("no failure") else { break };
                let found = if job.key.len() == 2 {
                    (0..3).map(|at| child(&format!("p{at}"), 1, at).job_under(&job)).collect()
                } else {
                    Vec::new()
                };
                pool.deliver(job, listing(WEIGHT - 1), found).expect("the listing is delivered");
            }
            bounded(&pool, "walking");
            let reached = pool.lock().reach(&frame.job.key, &frame.job.path);
            match reached {
                Reached::Listed(_) => from_workers += 1,
                Reached::Here => {}
                Reached::Listing(_) => panic!("no listing is in progress"),
            }
        }
        assert_eq!(frames.counts().popped, SUBFOLDERS + 2, "the root, the folder and its subfolders");
        assert!(from_workers > SUBFOLDERS / 2, "the workers listed {from_workers} subfolders ahead of the walk");
    }

    /// A relist that did not fail leaves its children, whatever spilled while it ran.
    #[test]
    fn an_ended_relist_keeps_its_children() {
        let pool = Pool::new(AHEAD_ENTRIES);
        let mut frames = walking(&pool, 2, 1);
        frames.push(&pool, child("relisted", 11, 0)).unwrap();
        let relisted = frames.pop(&pool).unwrap().unwrap();
        assert_eq!(last(&relisted), "relisted");
        let pending = frames.count();
        let mark = frames.relist_mark();
        assert_eq!(mark.frames, pending, "the mark is the frames pending when the relist begins");
        for i in 0..6u64 {
            frames.push(&pool, child(&format!("c{i}"), 100 + i, i)).unwrap();
        }
        frames.end_relist();
        let mut order = Vec::new();
        while let Some(frame) = frames.pop(&pool).unwrap() {
            order.push(last(&frame));
        }
        assert_eq!(order, (0..6).rev().map(|i| format!("c{i}")).collect::<Vec<_>>());
    }
}
