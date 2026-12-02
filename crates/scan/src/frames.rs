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

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pg_model::name::Name;
use pg_model::rules::Path as RulePath;
use pg_spill::owner::Owner;
use pg_spill::scratch::{Priority, ScratchRoot};
use pg_spill::{SpillDir, SpillStack};

use crate::error::{Error, Result};
use crate::job::{Frame, Job, Key};
use crate::pool::Pool;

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
        }
    }

    /// The frames pending, in RAM and spilled.
    pub(crate) fn count(&self) -> u64 {
        let spilled = self.spilled.as_ref().map_or(0, SpillStack::len);
        u64::try_from(self.ram.len()).unwrap_or(u64::MAX).saturating_add(spilled)
    }

    /// Pushes `frame` on the top. A full RAM part spills first. A pooled frame is offered to the pool at once, as the new
    /// top, and the oldest offer past the window is withdrawn.
    pub(crate) fn push(&mut self, pool: &Pool, frame: Frame<D>) -> Result<()> {
        if self.ram.len() >= self.limit {
            self.spill_all(pool)?;
        }
        let offer = frame.pooled.then(|| frame.job.clone());
        self.ram.push(frame);
        if let Some(job) = offer {
            pool.add(vec![job]);
            self.offered += 1;
            self.trim(pool);
        }
        Ok(())
    }

    /// Pops the top frame, or `None` when none is pending. The window is filled again from below the offers.
    pub(crate) fn pop(&mut self, pool: &Pool) -> Result<Option<Frame<D>>> {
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
            None => match self.spilled.as_mut() {
                Some(stack) => match stack.pop()? {
                    Some(bytes) => Some(decode::<D>(&bytes)?),
                    None => None,
                },
                None => None,
            },
        };
        self.grow(pool);
        Ok(frame)
    }

    /// Pops frames until `count` remain: the frames a failed relist pushed are dropped, and the ones before it stay. A
    /// dropped frame's offer and any listing of it are discarded from the pool, as the walk will not take it.
    pub(crate) fn truncate_to(&mut self, pool: &Pool, count: u64) -> Result<()> {
        while self.count() > count {
            let Some(frame) = self.pop(pool)? else {
                break;
            };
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

    /// Moves the RAM part to the spill, oldest first, and withdraws its offers: a spilled frame is taken by the walk itself.
    fn spill_all(&mut self, pool: &Pool) -> Result<()> {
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
