//! The walk's pending frames (3.1, "Frames"): the folders the walk has yet to take, last in, first out.
//!
//! The newest `limit` frames are held in RAM. When that part is full, all of it goes to a `pg_spill::SpillStack` on the
//! scratch disk, so RAM holds at most `limit` frames however many folders are pending. A spilled frame is one record: its
//! job (the walk key, the chain of folders above it, the path, the volume and the device) and whether a worker may take
//! it. The record carries the whole job, so it is larger than the 8-20 B the plan estimates for a frame; that estimate
//! needs one record per group of siblings, which this does not build.
//!
//! The workers' look-ahead (the pool, `pool::Pool`) holds jobs for the frames nearest the top of the RAM part only. A
//! pooled frame is offered when it is pushed and withdrawn once `window` newer offers sit above it, so the pool holds at
//! most `window` jobs however many folders are pending: the look-ahead holds the next frames, not a second copy of every
//! pending folder (3.1). The walk takes frames in the same order either way: the pool only changes who lists a folder.
//!
//! A spill withdraws the offers of the frames it moves. When the RAM part is empty and frames are spilled, the next pop
//! first loads a window of them back ([`RELOAD`] of the RAM limit, the newest spilled first, kept in stack order), and the
//! window is offered again from the top (D-1): the folders that come back from the spill are listed ahead as the others
//! are. The order the walk takes frames in does not change (the walk's R3), and RAM still holds at most the limit: the
//! reload is half of it, so the children the reloaded frames push have room before the next spill, and a spill rewrites
//! the RAM part only after as many pushes as it reloaded.
//!
//! The frames' depths are gauges (`scan.frames_ram`, `scan.frames_spilled`): [`Frames::publish`] adds what changed of this
//! walk's depths to process-wide sums, at most once per folder, and the walk's share leaves the sums when it is dropped.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use pg_model::name::Name;
use pg_model::rules::Path as RulePath;
use pg_span::{Class, TallyHandle};
use pg_spill::owner::Owner;
use pg_spill::scratch::{Priority, ScratchRoot};
use pg_spill::{SpillDir, SpillStack};

use crate::error::{Error, Result};
use crate::job::{Frame, Job, Key};
use crate::pool::Pool;

/// The share of the RAM limit a pop loads back from the spill when the RAM part is empty: half, so the reloaded frames'
/// children fit before the next spill.
const RELOAD: usize = 2;

/// The frames held in RAM by the walks in flight, summed: the gauge `scan.frames_ram`.
pub(crate) static RAM_NOW: AtomicU64 = AtomicU64::new(0);
/// The frames spilled by the walks in flight, summed: the gauge `scan.frames_spilled`.
pub(crate) static SPILLED_NOW: AtomicU64 = AtomicU64::new(0);

/// The spill's writes: each spill of the RAM part (items: the frames written). Nested in the step that pushed the frame.
const SPILL: Class = Class::nested("scan.spill");
/// The spill's reads: each window loaded back (items: the frames read). Nested in the walk's `scan.pop`.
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
    /// Frames written to the spill (a frame reloaded and spilled again counts each time).
    pub(crate) spilled: u64,
    /// Frames read back from the spill.
    pub(crate) unspilled: u64,
    /// Spills of the RAM part.
    pub(crate) spills: u64,
}

/// The frames of a walk: the RAM part (`ram`, from `lo` up offered, within the window) and the spilled part below it.
pub(crate) struct Frames<D> {
    /// The newest frames, the top at the end.
    ram: Vec<Frame<D>>,
    /// The most frames held in RAM before they spill.
    limit: usize,
    /// The most pooled frames offered to the workers at once (the look-ahead window).
    window: usize,
    /// The lowest RAM index that is offered: every pooled frame at or above it is in the pool, and none below it is.
    lo: usize,
    /// The pooled frames at or above `lo`: the offers the pool holds for this walk's RAM part.
    offered: usize,
    /// The spilled frames, made on the first spill (`stack`).
    spilled: Option<SpillStack>,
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
            ram: Vec::new(),
            limit: limit.max(1),
            window,
            lo: 0,
            offered: 0,
            spilled: None,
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

    /// The frames pending, in RAM and spilled.
    pub(crate) fn count(&self) -> u64 {
        u64::try_from(self.ram.len()).unwrap_or(u64::MAX).saturating_add(self.spilled_len())
    }

    /// The frames in the spill now.
    pub(crate) fn spilled_len(&self) -> u64 {
        self.spilled.as_ref().map_or(0, SpillStack::len)
    }

    /// What the frames have done so far in the walk.
    pub(crate) fn counts(&self) -> FrameCounts {
        self.counts
    }

    /// Adds what changed of this walk's depths (frames in RAM, frames spilled) to the gauges' sums since the last call.
    /// The walk calls it once per folder.
    pub(crate) fn publish(&mut self) {
        let now = [u64::try_from(self.ram.len()).unwrap_or(u64::MAX), self.spilled_len()];
        for ((gauge, was), now) in [&RAM_NOW, &SPILLED_NOW].into_iter().zip(self.published.iter_mut()).zip(now) {
            move_gauge(gauge, *was, now);
            *was = now;
        }
    }

    /// Pushes `frame` on the top. A full RAM part spills first. A pooled frame is offered to the pool at once, as the new
    /// top, and the oldest offer past the window is withdrawn.
    pub(crate) fn push(&mut self, pool: &Pool, frame: Frame<D>) -> Result<()> {
        if self.ram.len() >= self.limit {
            self.spill_all(pool)?;
        }
        let offer = frame.pooled.then(|| frame.job.clone());
        self.ram.push(frame);
        self.counts.pushed = self.counts.pushed.saturating_add(1);
        if let Some(job) = offer {
            pool.add(vec![job]);
            self.offered += 1;
            self.trim(pool);
        }
        Ok(())
    }

    /// Pops the top frame, or `None` when none is pending. A RAM part that is empty is first loaded back from the spill
    /// (`reload`, D-1), and the window is filled again from below the offers, so the frames under the top are offered
    /// whichever part they came from.
    pub(crate) fn pop(&mut self, pool: &Pool) -> Result<Option<Frame<D>>> {
        let frame = self.take_top(pool)?;
        if frame.is_some() {
            self.counts.popped = self.counts.popped.saturating_add(1);
        }
        Ok(frame)
    }

    /// The top frame, the RAM part loaded back from the spill first when it is empty, and the window filled again.
    fn take_top(&mut self, pool: &Pool) -> Result<Option<Frame<D>>> {
        if self.ram.is_empty() {
            self.reload()?;
        }
        let frame = match self.ram.pop() {
            Some(frame) => {
                // The popped frame sat at the index the RAM part now has as its length.
                if frame.pooled && self.ram.len() >= self.lo {
                    self.offered = self.offered.saturating_sub(1);
                }
                if self.lo > self.ram.len() {
                    self.lo = self.ram.len();
                }
                Some(frame)
            }
            None => None,
        };
        self.grow(pool);
        Ok(frame)
    }

    /// Loads the newest spilled frames back into the empty RAM part, up to half the RAM limit, in stack order (the oldest
    /// of them at the bottom). None of them is offered yet: the RAM part's offers start at its top (`lo` at its length),
    /// and `grow` offers them downward within the window. A walk that never spilled loads nothing.
    fn reload(&mut self) -> Result<()> {
        let want = (self.limit / RELOAD).max(1);
        let began = Instant::now();
        let Some(stack) = self.spilled.as_mut() else { return Ok(()) };
        if stack.is_empty() {
            return Ok(());
        }
        let mut back: Vec<Frame<D>> = Vec::with_capacity(want.min(usize::try_from(stack.len()).unwrap_or(want)));
        while back.len() < want {
            match stack.pop()? {
                Some(bytes) => back.push(decode::<D>(&bytes)?),
                None => break,
            }
        }
        // Popped newest first: reversed, the newest is the top again.
        back.reverse();
        let n = u64::try_from(back.len()).unwrap_or(u64::MAX);
        self.ram = back;
        self.lo = self.ram.len();
        self.offered = 0;
        self.counts.unspilled = self.counts.unspilled.saturating_add(n);
        if let Some(tallies) = &self.tallies {
            tallies.unspill.add(Some(began.elapsed()), n);
        }
        Ok(())
    }

    /// Pops frames until `count` remain: the frames a failed relist pushed are dropped, and the ones before it stay. A
    /// dropped frame's offer and any listing of it are discarded from the pool, as the walk will not take it.
    pub(crate) fn truncate_to(&mut self, pool: &Pool, count: u64) -> Result<()> {
        while self.count() > count {
            let Some(frame) = self.take_top(pool)? else {
                break;
            };
            self.counts.dropped = self.counts.dropped.saturating_add(1);
            if frame.pooled {
                pool.discard(&[frame.job.key]);
            }
        }
        Ok(())
    }

    /// Withdraws the oldest offers while more than `window` are held: the pooled frame nearest `lo` is no longer offered.
    fn trim(&mut self, pool: &Pool) {
        while self.offered > self.window {
            let Some(at) = (self.lo..self.ram.len()).find(|&i| self.ram.get(i).is_some_and(|f| f.pooled)) else {
                break;
            };
            if let Some(frame) = self.ram.get(at) {
                pool.withdraw(std::slice::from_ref(&frame.job.key));
            }
            self.offered = self.offered.saturating_sub(1);
            self.lo = at + 1;
        }
    }

    /// Offers the pooled frames below `lo`, downward, until the window holds `window` offers or no frame is left in RAM.
    fn grow(&mut self, pool: &Pool) {
        while self.offered < self.window && self.lo > 0 {
            self.lo -= 1;
            if let Some(frame) = self.ram.get(self.lo)
                && frame.pooled
            {
                pool.add(vec![frame.job.clone()]);
                self.offered += 1;
            }
        }
    }

    /// Moves the RAM part to the spill, oldest first, and withdraws its offers: a spilled frame is offered again when it is
    /// loaded back (`reload`). The walk's first spill is said at info, with the limit it crossed.
    fn spill_all(&mut self, pool: &Pool) -> Result<()> {
        let began = Instant::now();
        if self.counts.spills == 0 {
            tracing::info!(
                limit = u64::try_from(self.limit).unwrap_or(u64::MAX),
                "scan.first_spill: the walk's pending folders spill to the scratch disk"
            );
        }
        let keys: Vec<Key> = self
            .ram
            .get(self.lo..)
            .unwrap_or(&[])
            .iter()
            .filter(|frame| frame.pooled)
            .map(|frame| frame.job.key.clone())
            .collect();
        pool.withdraw(&keys);
        self.offered = 0;
        self.lo = 0;
        let ram = std::mem::take(&mut self.ram);
        for frame in &ram {
            let bytes = encode(frame)?;
            self.stack()?.push(&bytes)?;
        }
        let n = u64::try_from(ram.len()).unwrap_or(u64::MAX);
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
                let _ = std::fs::remove_dir_all(&path);
                Ok(SpillDir::create(&path)?)
            }
        }
    }
}

impl<D> Drop for Frames<D> {
    /// The walk's share of the gauges leaves them with its frames.
    fn drop(&mut self) {
        for (gauge, was) in [&RAM_NOW, &SPILLED_NOW].into_iter().zip(self.published) {
            move_gauge(gauge, was, 0);
        }
        self.published = [0; 2];
    }
}

/// Moves `gauge` from this walk's share `was` to `now`.
fn move_gauge(gauge: &AtomicU64, was: u64, now: u64) {
    if now >= was {
        gauge.fetch_add(now - was, Ordering::Relaxed);
    } else {
        gauge.fetch_sub(was - now, Ordering::Relaxed);
    }
}

/// The corrupt-record error of a spilled frame.
fn corrupt() -> Error {
    Error::invalid("a walk frame in the spill is corrupt")
}

/// Encodes a frame as one spill record: the job's key, volume, device, chain and path, then whether a worker may take it.
/// A frame whose listing is open is never spilled (only the root's is, and it is popped first).
fn encode<D>(frame: &Frame<D>) -> Result<Vec<u8>> {
    if frame.dir.is_some() {
        return Err(Error::invalid("a folder whose listing is open is never spilled"));
    }
    let job = &frame.job;
    let mut out = Vec::new();
    put_count(&mut out, job.key.len())?;
    for part in &job.key {
        out.extend_from_slice(&part.to_le_bytes());
    }
    out.extend_from_slice(&job.volume.to_le_bytes());
    match job.device {
        Some(device) => {
            out.push(1);
            out.extend_from_slice(&device.to_le_bytes());
        }
        None => out.push(0),
    }
    put_count(&mut out, job.chain.len())?;
    for (volume, id) in &job.chain {
        out.extend_from_slice(&volume.to_le_bytes());
        out.extend_from_slice(&id.to_le_bytes());
    }
    put_bytes(&mut out, job.path.anchor.as_bytes())?;
    put_count(&mut out, job.path.parts.len())?;
    for part in &job.path.parts {
        put_bytes(&mut out, part.as_bytes())?;
    }
    out.push(u8::from(frame.pooled));
    Ok(out)
}

/// Decodes a spill record written by [`encode`]; a record that doesn't decode is corrupt.
fn decode<D>(bytes: &[u8]) -> Result<Frame<D>> {
    let mut reader = Reader { rest: bytes };
    let keys = reader.count()?;
    let mut key = Vec::with_capacity(keys.min(64));
    for _ in 0..keys {
        key.push(reader.u64()?);
    }
    let volume = reader.u64()?;
    let device = match reader.u8()? {
        0 => None,
        1 => Some(reader.u64()?),
        _ => return Err(corrupt()),
    };
    let links = reader.count()?;
    let mut chain = Vec::with_capacity(links.min(64));
    for _ in 0..links {
        let volume = reader.u64()?;
        let id = reader.u64()?;
        chain.push((volume, id));
    }
    let anchor = Name::from_raw(reader.bytes()?);
    let parts_n = reader.count()?;
    let mut parts = Vec::with_capacity(parts_n.min(64));
    for _ in 0..parts_n {
        parts.push(Name::from_raw(reader.bytes()?));
    }
    let pooled = match reader.u8()? {
        0 => false,
        1 => true,
        _ => return Err(corrupt()),
    };
    Ok(Frame { job: Job { key, path: RulePath { anchor, parts }, device, volume, chain }, dir: None, pooled })
}

/// A count as the record stores it: a `u32`.
fn put_count(out: &mut Vec<u8>, n: usize) -> Result<()> {
    let n = u32::try_from(n).map_err(|_| Error::invalid("a walk frame is too long to spill"))?;
    out.extend_from_slice(&n.to_le_bytes());
    Ok(())
}

/// Bytes with their count before them.
fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) -> Result<()> {
    put_count(out, bytes.len())?;
    out.extend_from_slice(bytes);
    Ok(())
}

/// Reads a spill record's fields in order, each checked against what is left.
struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    /// The next `n` bytes.
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let rest = self.rest;
        let head = rest.get(..n).ok_or_else(corrupt)?;
        self.rest = rest.get(n..).unwrap_or(&[]);
        Ok(head)
    }

    /// One byte.
    fn u8(&mut self) -> Result<u8> {
        self.take(1)?.first().copied().ok_or_else(corrupt)
    }

    /// A `u32`, little-endian.
    fn u32(&mut self) -> Result<u32> {
        let bytes: [u8; 4] = self.take(4)?.try_into().map_err(|_| corrupt())?;
        Ok(u32::from_le_bytes(bytes))
    }

    /// A `u64`, little-endian.
    fn u64(&mut self) -> Result<u64> {
        let bytes: [u8; 8] = self.take(8)?.try_into().map_err(|_| corrupt())?;
        Ok(u64::from_le_bytes(bytes))
    }

    /// A count (a `u32`, as a `usize`).
    fn count(&mut self) -> Result<usize> {
        usize::try_from(self.u32()?).map_err(|_| corrupt())
    }

    /// Bytes with their count before them.
    fn bytes(&mut self) -> Result<&'a [u8]> {
        let n = self.count()?;
        self.take(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn job(key: Vec<u64>, parts: &[&str], pooled: bool) -> Frame<()> {
        Frame {
            job: Job {
                key,
                path: RulePath { anchor: Name::from("D:"), parts: parts.iter().map(|p| Name::from(*p)).collect() },
                device: Some(7),
                volume: 3,
                chain: vec![(3, 11), (3, 12)],
            },
            dir: None,
            pooled,
        }
    }

    /// A frame spilled and popped back is the frame that was pushed: its key, path, chain, device and pooled flag.
    #[test]
    fn a_spilled_frame_decodes_as_it_was_pushed() {
        let frame = job(vec![u64::MAX, 4], &["Pics", "2026"], true);
        let bytes = encode(&frame).expect("encodes");
        let back: Frame<()> = decode(&bytes).expect("decodes");
        assert_eq!(back.job.key, frame.job.key);
        assert_eq!(back.job.path, frame.job.path);
        assert_eq!(back.job.chain, frame.job.chain);
        assert_eq!((back.job.volume, back.job.device), (3, Some(7)));
        assert!(back.pooled);
        assert!(back.dir.is_none());
    }

    /// A record cut short is corrupt, not a panic.
    #[test]
    fn a_truncated_record_is_corrupt() {
        let bytes = encode(&job(vec![1], &["a"], false)).expect("encodes");
        let cut = bytes.get(..bytes.len() - 1).unwrap_or(&[]);
        assert!(decode::<()>(cut).is_err());
    }

    /// Past the RAM limit the frames spill and come back in LIFO order, the same as with no spill.
    #[test]
    fn frames_past_the_ram_limit_spill_and_pop_last_in_first_out() {
        let pool = Pool::new();
        let mut frames: Frames<()> = Frames::new(2, 1, None);
        for i in 0..7u64 {
            frames.push(&pool, job(vec![i], &["f"], i % 2 == 0)).expect("pushes");
        }
        assert_eq!(frames.count(), 7);
        let mut order = Vec::new();
        while let Some(frame) = frames.pop(&pool).expect("pops") {
            order.push(frame.job.key.first().copied().unwrap_or(u64::MAX));
        }
        assert_eq!(order, vec![6, 5, 4, 3, 2, 1, 0]);
    }

    /// The pool holds at most the window's offers, and they are the frames nearest the top.
    #[test]
    fn the_pool_holds_the_window_nearest_the_top() {
        let pool = Pool::new();
        let mut frames: Frames<()> = Frames::new(100, 3, None);
        for i in 0..10u64 {
            frames.push(&pool, job(vec![i], &["f"], true)).expect("pushes");
        }
        let offered: BTreeMap<Key, ()> = pool.offered_keys().into_iter().map(|k| (k, ())).collect();
        let keys: Vec<Key> = offered.into_keys().collect();
        assert_eq!(keys, vec![vec![7], vec![8], vec![9]]);
    }

    /// A frame that comes back from the spill is offered to the workers again (D-1): once the RAM part is empty, a pop
    /// loads a window of the spilled frames back, takes the top one, and offers the ones under it.
    #[test]
    fn frames_back_from_the_spill_are_offered_again() {
        let pool = Pool::new();
        let mut frames: Frames<()> = Frames::new(4, 10, None);
        for i in 0..10u64 {
            frames.push(&pool, job(vec![i], &["f"], true)).expect("pushes");
        }
        assert!(frames.counts().spills > 0, "the frames spilled");
        // The walk takes 9 and 8 (their offers leave the pool as it takes them); 0 to 7 are spilled, none offered.
        for want in [9u64, 8] {
            let top = frames.pop(&pool).expect("pops").map(|f| f.job.key);
            assert_eq!(top, Some(vec![want]));
            pool.withdraw(&[vec![want]]);
        }
        assert!(pool.offered_keys().is_empty(), "the spilled frames' offers were withdrawn");
        // The next pop loads 6 and 7 back (half the limit), takes 7, and offers 6.
        let top = frames.pop(&pool).expect("pops").map(|f| f.job.key);
        assert_eq!(top, Some(vec![7]));
        assert_eq!(pool.offered_keys(), vec![vec![6]], "the frame under the top is offered again");
        let counts = frames.counts();
        assert_eq!((counts.pushed, counts.popped, counts.unspilled), (10, 3, 2));
    }

    /// A frame a worker listed before it was spilled is not offered again when it comes back: its listing is the one the
    /// walk takes.
    #[test]
    fn a_frame_listed_before_its_spill_is_not_offered_twice() {
        let pool = Pool::new();
        let control = pg_jobs::control::Control::new();
        let mut frames: Frames<()> = Frames::new(4, 10, None);
        for i in 0..4u64 {
            frames.push(&pool, job(vec![i], &["f"], true)).expect("pushes");
        }
        // A worker takes 2 (the others' offers are withdrawn first) and delivers its listing.
        pool.withdraw(&[vec![0], vec![1], vec![3]]);
        let (taken, _) = pool.claim(&control).expect("a folder is offered");
        assert_eq!(taken.key, vec![2]);
        pool.deliver(&taken.key, crate::job::Outcome::Streamed);
        // 4 spills 0 to 3; the walk takes 5 and 4; then 2 and 3 come back, and the walk takes 3.
        for i in 4..6u64 {
            frames.push(&pool, job(vec![i], &["f"], true)).expect("pushes");
        }
        for want in [5u64, 4] {
            assert_eq!(frames.pop(&pool).expect("pops").map(|f| f.job.key), Some(vec![want]));
            pool.withdraw(&[vec![want]]);
        }
        assert_eq!(frames.pop(&pool).expect("pops").map(|f| f.job.key), Some(vec![3]));
        assert!(pool.offered_keys().is_empty(), "2 has its listing already: it is not offered again");
    }

    /// Truncating to a count drops the frames pushed after it, and keeps the ones before.
    #[test]
    fn truncate_drops_the_frames_pushed_after_the_mark() {
        let pool = Pool::new();
        let mut frames: Frames<()> = Frames::new(2, 1, None);
        frames.push(&pool, job(vec![0], &["a"], false)).expect("pushes");
        frames.push(&pool, job(vec![1], &["a"], false)).expect("pushes");
        let mark = frames.count();
        for i in 2..6u64 {
            frames.push(&pool, job(vec![i], &["a"], false)).expect("pushes");
        }
        frames.truncate_to(&pool, mark).expect("truncates");
        assert_eq!(frames.count(), 2);
        let top = frames.pop(&pool).expect("pops").map(|f| f.job.key);
        assert_eq!(top, Some(vec![1]));
    }
}
