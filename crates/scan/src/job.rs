//! What the walk hands between its folders: a folder's [`Job`] and its [`Key`] (its place in the walk), a pending [`Frame`],
//! and a folder's listing as a worker or the walk gives it ([`Listed`], [`Outcome`]). The frames (`frames`) and the pool
//! of workers (`pool`) both hold these, so they are their own module.

use std::io;

use pg_catalog::FolderRows;
use pg_model::rules::Path as RulePath;

use crate::error::Error;
use crate::listing::DirEntry;

/// A folder's key in the walk: its place (see the walk's module docs).
pub(crate) type Key = Vec<u64>;

/// A folder to list: its place in the walk, its path, its device and volume as the walk has them, and the folders it is
/// under (with itself last), as `(volume, file ID)`, which a folder met again is looked for in (a cycle).
#[derive(Clone)]
pub(crate) struct Job {
    /// The folder's key (see the walk's module docs).
    pub(crate) key: Key,
    /// The folder's path.
    pub(crate) path: RulePath,
    /// The folder's device as its listing numbers it (`None` where there is one volume per folder).
    pub(crate) device: Option<u64>,
    /// The folder's volume.
    pub(crate) volume: u64,
    /// The folders above it, with itself last, as `(volume, file ID)`.
    pub(crate) chain: Vec<(u64, u64)>,
}

/// A folder the walk has yet to consume: its job, its listing when it is already open (the root's), and whether a worker
/// may list it (it was not on another device, whose mount is checked first).
pub(crate) struct Frame<D> {
    /// The folder's job.
    pub(crate) job: Job,
    /// The folder's open listing: the root's, which the walk lists without opening it again.
    pub(crate) dir: Option<D>,
    /// Whether a worker may list the folder.
    pub(crate) pooled: bool,
}

/// A folder's listing kept inline: its rows read before the listing, its entries in listing order, and the count of the
/// entries the listing gave that the walk does not keep (dot folders, files the library doesn't hold), for the walk's count
/// flow.
pub(crate) struct Listed {
    pub(crate) rows: FolderRows,
    pub(crate) entries: Vec<DirEntry>,
    pub(crate) ignored: u64,
}

/// What listing a folder gave.
pub(crate) enum Outcome {
    /// The folder's rows and entries, both within the inline bound.
    Inline(Listed),
    /// The folder is too big to keep: its listing stopped at the first entry past the inline bound (or it was not listed,
    /// its rows being past the bound), and the walk relists it, meeting any failure after that itself.
    Streamed,
    /// The folder can't be opened or listed: it is unreadable, and the walk records it, with the step that failed (`open`,
    /// `list`, or `no_id` for an entry with no file ID), met within the inline bound.
    Unreadable(io::Error, &'static str),
    /// The catalog couldn't be read for the folder: the walk fails.
    Failed(Error),
    /// The listing panicked: the walk raises the panic again, with its payload.
    Panicked(Box<dyn std::any::Any + Send>),
    /// The walk was stopped inside the listing.
    Stopped,
}

impl Outcome {
    /// How much of the bound on the listing ahead a delivered outcome holds: its entries.
    pub(crate) fn weight(&self) -> usize {
        match self {
            Outcome::Inline(listed) => listed.entries.len() + 1,
            _ => 1,
        }
    }
}
