//! The data the cache's layers pass between them: the thumbnails and the work for them, the snapshot a pass read
//! against, the events the writer reports and the usage. A leaf (the reason a file was started over is the model's, for the notice it becomes).

use std::path::PathBuf;

use pg_model::ids::FileId;
use pg_model::notice::{ERROR_CAP, Notice, Op, StartOverReason, Trigger, tidy};
use pg_model::size::ThumbHeight;
use pg_model::turns::Turns;

/// The format name of a JPEG thumbnail, as the cache stores it.
pub const FORMAT_JPEG: &str = "jpeg";

/// What a thumbnail was made from: the file's mtime, its catalog turns (`files.turns`) and its content generation
/// (`files.content_gen`). A thumbnail is current while all three still match the file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Source {
    /// The file's modification time, as the catalog stores it.
    pub mtime: i64,
    /// The file's quarter turns in the catalog.
    pub turns: Turns,
    /// The file's content generation in the catalog.
    pub content_gen: i64,
}

/// The file's mtime and content generation a thumbnail was made at, without its turns: what a rewrite that keeps the
/// pixels moves the thumbnails between (`ThumbCache::retag`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Made {
    /// The file's modification time, as the catalog stores it.
    pub mtime: i64,
    /// The file's content generation in the catalog.
    pub content_gen: i64,
}

/// One entry of the cache at a height, as `ThumbCache::with_entries` streams it (section 10, D10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryRow {
    /// An entry made from its file at this time, these turns and this content generation.
    Current {
        /// The file.
        file_id: FileId,
        /// The file's time the thumbnail was made at.
        mtime: i64,
        /// The file's turns the thumbnail was made at.
        rotation: i64,
        /// The file's content generation the thumbnail was made at.
        content_gen: i64,
    },
    /// An entry whose stored values a column can't hold: a miss for its file, which is forgotten (D8).
    Bad {
        /// The file.
        file_id: FileId,
    },
}

impl EntryRow {
    /// The entry's file.
    pub fn file_id(&self) -> FileId {
        match *self {
            EntryRow::Current { file_id, .. } | EntryRow::Bad { file_id } => file_id,
        }
    }
}

/// A thumbnail to store: the file, the height it is for, what it was made from, and its bytes.
pub struct Thumb {
    /// The file the thumbnail is of.
    pub file_id: FileId,
    /// The requested grid height (the image may be smaller).
    pub height: ThumbHeight,
    /// What the thumbnail was made from.
    pub source: Source,
    /// The thumbnail's bytes, as the cache stores them.
    pub data: Vec<u8>,
}

/// A file the background task still has to thumbnail at the current height. It owns its location (its folder's volume,
/// and its folder's place and its name's bytes), so a page of work is read and passed on without a list it must stay in.
pub struct ThumbWork {
    /// The file's id in the catalog.
    pub id: FileId,
    /// Its folder's volume (the serial).
    pub folder_volume: u64,
    /// Its folder's place on that volume, as stored.
    pub folder: Box<[u8]>,
    /// Its name, as stored.
    pub name: Box<[u8]>,
    /// What the file's thumbnail would be made from.
    pub source: Source,
    /// The file's size when the work was listed: a thumbnail is kept only if the file still has it.
    pub size: u64,
    /// For a video, the time of its poster frame (`video::poster_ms`).
    pub poster_ms: Option<i64>,
    /// The catalog's change number for it (`files.seq`).
    pub seq: i64,
}

impl ThumbWork {
    /// The file's full path's bytes where `mounts` has its volume (a read opens the file by them); `None` when its volume
    /// is mounted nowhere.
    pub fn full(&self, mounts: &pg_platform::mounts::MountTable) -> Option<Vec<u8>> {
        mounts.full_bytes(self.folder_volume, &self.folder, &self.name)
    }

    /// The file's place on its volume, joined by `sep` (the separator of the catalog's rules): with `folder_volume`, its
    /// location, for messages.
    pub fn place(&self, sep: u8) -> Vec<u8> {
        [&self.folder[..], std::slice::from_ref(&sep), &self.name[..]].concat()
    }
}

/// The key a walk of a volume reads up to, as the `checkpoints` row keeps it: the file's place on its volume and its id, each
/// as an order-preserving big-endian word (16 bytes). The walk resumes after it.
pub type WalkKey = [u8; 16];

/// A volume's walk at a height that stopped before it finished (a `checkpoints` row whose `walk` is set): the change number it
/// started at (the checkpoint it makes when a round completes), and the key it read up to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Walk {
    /// The catalog volume (its serial).
    pub volume: i64,
    /// The change number the walk started at.
    pub seq: i64,
    /// The key the walk read up to; the next read starts after it.
    pub after: WalkKey,
}

/// The marks a pass starts from at a height (`ThumbCache::pending_marks`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marks {
    /// The change number every volume was checked up to, when every one has a checkpoint (`None`: the height is looked at
    /// whole).
    pub since: Option<i64>,
    /// The height's eviction count when the marks were read.
    pub evictions: i64,
    /// The volumes whose walks stopped before they finished, for the walks to resume.
    pub walks: Vec<Walk>,
}

/// The cache's state the memo of a rejected batch is kept under (`ThumbCache::full_memo_matches`): its bytes and entries, and
/// its cap. Any change to the cache changes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheState {
    /// The bytes held.
    pub bytes: i64,
    /// The entries held.
    pub count: i64,
    /// The cap.
    pub cap: i64,
}

/// Where a pass's work list was read: the catalog's change sequence and the height's evictions at that moment.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Snapshot {
    /// The height the list is for.
    pub height: ThumbHeight,
    /// The catalog's change sequence when the list was read.
    pub seq: i64,
    /// The height's eviction count when the list was read.
    pub evictions: i64,
    /// Only the files changed since the last complete pass were read (`false`: every file).
    pub since_checked: bool,
    /// The catalog volumes the pass read: its checkpoint is stored for each of them.
    pub volumes: Vec<i64>,
}

/// What the cache's writer reports. Nothing waits for these (the thumbnail was shown anyway, the totals were fixed),
/// so they are events on a bus, not results: a subscriber prints them, or counts them. `error` is the error chain as
/// `{:#}` prints it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The totals were off when the day's check ran (queued by an open, run by the writer), and were fixed: what they were,
    /// and what the entries hold. Published when the writer makes the fix, which may be after the open returned.
    TotalsFixed {
        /// The totals the file recorded, as (bytes, count).
        kept: (i64, i64),
        /// The totals the entries hold, as (bytes, count).
        actual: (i64, i64),
    },
    /// The times entries were shown could not be written; they stay queued for the next try.
    TouchesNotWritten {
        /// The error that stopped the write, as text.
        error: String,
    },
    /// The times entries were shown were written, the first time after [`Event::TouchesNotWritten`].
    TouchesWritten,
    /// An on-demand thumbnail could not be stored (it was shown anyway).
    NotStored {
        /// The error that stopped the store, as text.
        error: String,
    },
    /// An on-demand read of the cache failed. The thumbnail is shown from the file instead (a miss), and the notice stays
    /// until the next good read.
    NotRead {
        /// The error that stopped the read, as text.
        error: String,
    },
    /// A read the cache serves again: the first good one after [`Event::NotRead`].
    Read,
    /// A thumbnail was stored, the first time after [`Event::NotStored`].
    Stored,
    /// The WAL could not be merged when the writer closed.
    WalNotMerged {
        /// The error that stopped the merge, as text.
        error: String,
    },
    /// The cache file was started over when it was opened, for `reason`: because this build can't use it (made for
    /// another catalog, or by another build), or because it was damaged or not a database. `path` is where the old
    /// file is now for a damaged one, which is moved aside (`thumbs.sqlite.bad`), and the cache file itself, made
    /// anew, for one this build can't use, which is deleted. `detail` is the technical account (the first difference,
    /// SQLite's error), for a log: the words a person reads come from `reason` and `path`. Its thumbnails are made
    /// again; the cap it had is kept, except a damaged file's, which can't be read (the cap given, or the default).
    StartedOver {
        /// Why the file was started over.
        reason: StartOverReason,
        /// Where the old file is now.
        path: PathBuf,
        /// The technical account of the cause, for a log.
        detail: String,
    },
}

/// What an [`Event`] does to the user's notices ([`Event::effect`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Tell the user this notice.
    Post(Notice),
    /// What the writer's recovery clears: the kept notices its trigger names ([`Trigger`]).
    Resolve(Trigger),
}

impl Event {
    /// What the event does to the user's notices (the app's inbox; the command line prints only a [`Effect::Post`]):
    /// a failure is a notice, and the writer's first success after one clears that failure's kept notice, and no other.
    pub fn effect(&self) -> Option<Effect> {
        let error = |e: &str| tidy(e, ERROR_CAP);
        let post = |notice| Some(Effect::Post(notice));
        match self {
            Event::TotalsFixed { kept: (kept_bytes, kept_count), actual: (bytes, count) } => {
                post(Notice::CacheTotalsFixed {
                    kept_bytes: *kept_bytes,
                    kept_count: *kept_count,
                    bytes: *bytes,
                    count: *count,
                })
            }
            Event::TouchesNotWritten { error: e } => post(Notice::CacheTouchesNotWritten { error: error(e) }),
            Event::TouchesWritten => Some(Effect::Resolve(Trigger::TouchesRecovered)),
            Event::NotStored { error: e } => post(Notice::CacheNotStored { error: error(e) }),
            Event::Stored => Some(Effect::Resolve(Trigger::StoreRecovered)),
            Event::NotRead { error: e } => post(Notice::CacheNotRead { error: error(e) }),
            Event::Read => Some(Effect::Resolve(Trigger::Op(Op::CacheRead))),
            Event::WalNotMerged { error: e } => post(Notice::CacheWalNotMerged { error: error(e) }),
            Event::StartedOver { reason, path, detail } => post(Notice::CacheStartedOver {
                reason: *reason,
                path: path.display().to_string(),
                detail: error(detail),
            }),
        }
    }
}

/// What a cache holds (bytes, entries) and may hold (`cap`, bytes).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Usage {
    /// The bytes the cache holds.
    pub bytes: i64,
    /// The entries it holds.
    pub count: i64,
    /// The most bytes it may hold.
    pub cap: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A failure posts its notice, and the recovery after it is a trigger the notice's own resolver answers to.
    #[test]
    fn a_recovery_is_the_trigger_that_clears_its_failure() {
        for (failure, recovery) in [
            (Event::TouchesNotWritten { error: "busy".into() }, Event::TouchesWritten),
            (Event::NotStored { error: "busy".into() }, Event::Stored),
            (Event::NotRead { error: "busy".into() }, Event::Read),
        ] {
            let Some(Effect::Post(notice)) = failure.effect() else { panic!("{failure:?} posts") };
            let Some(Effect::Resolve(trigger)) = recovery.effect() else { panic!("{recovery:?} resolves") };
            let cleared = notice.resolvers().into_iter().any(|r| pg_model::notice::resolves(r, trigger));
            assert!(cleared, "{notice:?} is not cleared by {trigger:?}");
        }
    }

    /// Each recovery clears the notice of its own failure and no other: a touch success does not clear a not-stored
    /// notice, a store success does not clear a touch failure's, and each still clears its own.
    #[test]
    fn each_recovery_clears_only_its_own_failure() {
        let failures = [Event::TouchesNotWritten { error: "busy".into() }, Event::NotStored { error: "busy".into() }];
        let recoveries = [Event::TouchesWritten, Event::Stored];
        let notices: Vec<Notice> = failures
            .iter()
            .map(|failure| match failure.effect() {
                Some(Effect::Post(notice)) => notice,
                _ => panic!("{failure:?} posts a notice"),
            })
            .collect();
        let triggers: Vec<Trigger> = recoveries
            .iter()
            .map(|recovery| match recovery.effect() {
                Some(Effect::Resolve(trigger)) => trigger,
                _ => panic!("{recovery:?} resolves a notice"),
            })
            .collect();
        for (i, notice) in notices.iter().enumerate() {
            for (j, trigger) in triggers.iter().enumerate() {
                let cleared = notice.resolvers().into_iter().any(|r| pg_model::notice::resolves(r, *trigger));
                assert_eq!(cleared, i == j, "{notice:?} is cleared by {trigger:?}");
            }
        }
    }
}
