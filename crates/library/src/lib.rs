//! The job (`runner`) that runs the passes over the originals in order, for the app and for the developer's driver (`pg_driver`),
//! where the data folders are (`layout`), and how a catalog folder is opened for them (`open_catalog`, `open_thumbs`,
//! `versions`). What both front ends do around the passes is here too, once: adding a folder (`folders`) and what
//! follows a scan (`scans`). Each lane tunes its reads to its drive (`tuning`), and keeps what it learned in a store the
//! caller gives (`tuning::ProfileStore`). The passes are their own crates, which the caller depends on directly: `pg-scan`, `pg-import`,
//! `pg-thumbs`, `pg-borders`, `pg-crop` and `pg-writeback`.
//!
//! The passes report what they did as values (their stats, the failures they hit), and print nothing: whoever runs
//! them decides what to show, and in what words.

#![forbid(unsafe_code)]

mod coordinator;
pub mod folders;
mod inner;
mod lane;
pub mod lanes;
pub mod layout;
pub mod mask;
mod pair_gate;
mod passes;
pub mod removals;
pub mod runner;
pub mod scans;
pub mod shared;
mod tally;
pub mod tuning;

#[cfg(test)]
mod park_tests;

/// What the library couldn't do: a catalog or thumbnail-cache failure, the failure of a pass or of a lane (a lane that
/// panicked is a failure of class `Panic`), or a step of the library that failed, with the words of the step.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The catalog failed (see `pg_catalog::Error`).
    #[error(transparent)]
    Catalog(#[from] pg_catalog::Error),
    /// The thumbnail cache failed (see `pg_thumbcache::Error`).
    #[error(transparent)]
    Cache(#[from] pg_thumbcache::Error),
    /// The crop failed (see `pg_crop::Error`).
    #[error(transparent)]
    Crop(#[from] pg_crop::Error),
    /// A pass of a round failed, or a lane panicked (see `pg_jobs::failure::Failed`).
    #[error(transparent)]
    Pass(#[from] pg_jobs::failure::Failed),
    /// A step of the library failed: its words, and the error under them.
    #[error("{what}")]
    Step {
        /// The step, in words.
        what: String,
        /// The error under the step.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

/// The library's result.
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// A step of the library that failed on `source`, with the words of the step.
    pub(crate) fn step(what: impl Into<String>, source: impl std::error::Error + Send + Sync + 'static) -> Error {
        Error::Step { what: what.into(), source: Box::new(source) }
    }

    /// The error's class in the log (`class` on a failure's record): which layer failed.
    pub fn class(&self) -> &'static str {
        match self {
            Error::Catalog(_) => "catalog",
            Error::Cache(_) => "cache",
            Error::Crop(_) => "crop",
            Error::Pass(_) => "pass",
            Error::Step { .. } => "step",
        }
    }
}

/// The source of a step that found a state its own invariant rules out: a key that must be new was already there, or a
/// value that is set once was set before. The step's words say what it was.
#[derive(Debug, thiserror::Error)]
#[error("an invariant of the library's state was broken")]
pub(crate) struct Invariant;

impl From<Error> for pg_jobs::failure::Failed {
    /// A failure of a pass: a pass's own failure keeps its class, anything else is an ordinary one.
    fn from(error: Error) -> pg_jobs::failure::Failed {
        match error {
            Error::Pass(failed) => failed,
            other => pg_jobs::failure::Failed::new(pg_jobs::failure::Class::Other, other),
        }
    }
}

/// The catalog of `layout` (one as SQLite opens it, `Layout::for_sqlite`), prepared for this build (`Catalog::preparing`
/// with [`versions`], under the native rules). A catalog this build can't use is moved aside and rebuilt;
/// [`pg_catalog::Catalog::rebuilt`] says so. `drives` is the one that reads the drives (a table will do): an older layout's
/// full paths are placed by its table, which is waited for then, and only then. `watch` is told each step of a preparation
/// that changes the file, and can stop it (`pg_catalog::Error::Cancelled`); [`pg_model::progress::Unwatched`] does neither.
pub fn open_catalog(
    layout: &layout::Layout,
    drives: &dyn pg_catalog::DriveSource,
    watch: &dyn pg_model::progress::PrepareWatch,
) -> pg_catalog::Result<pg_catalog::Catalog> {
    pg_catalog::Catalog::preparing(&layout.catalog_path(), versions(), pg_platform::native::PATH_RULES)
        .drives(drives)
        .watch(watch)
        .run()
}

/// The thumbnail cache of `layout` (as SQLite opens it), not open yet: [`open_thumbs`] opens its file.
pub fn thumbs_of(layout: &layout::Layout) -> pg_thumbcache::ThumbCache {
    pg_thumbcache::ThumbCache::opening(&layout.thumbs_path())
}

/// Opens the file of `thumbs` ([`thumbs_of`]) for the catalog `catalog_id`, holding at most `cap` bytes (`None`: the cache's
/// own cap), for this build's thumbnails (`pg_model::versions::THUMBS_VERSION`). Its events go to `events`. It can wait for
/// another program for as long as that one has the file locked; `ThumbCache::close` ends the wait.
pub fn open_thumbs(
    thumbs: &pg_thumbcache::ThumbCache,
    catalog_id: &str,
    cap: Option<pg_model::cache::ThumbCap>,
    events: std::sync::Arc<pg_jobs::events::Bus<pg_thumbcache::Event>>,
) -> Result<()> {
    thumbs.fill(catalog_id, cap, pg_model::versions::THUMBS_VERSION, events).map_err(Error::from)
}

/// The versions of the analyses this build makes, for `Catalog::prepare`: the library passes them when it prepares a
/// catalog for writing. The registry's (`pg_model::versions`).
pub fn versions() -> pg_catalog::Versions {
    pg_catalog::Versions::current()
}
