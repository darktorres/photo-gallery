//! The state of the `Library` QObject: the bridge's backing struct (the roots, the job's progress and the writer's line).

use cxx_qt_lib::{QString, QStringList};
use pg_client::revision::Revisions;
use pg_desktop_core::mount_events::Registration;
use pg_model::ids::RootId;
use pg_model::location::Location;

/// The state of the `Library` QObject: the folders, the removals and the writer's line the window shows.
#[derive(Default)]
pub struct LibraryRust {
    /// The revision of the last folders' read asked for: a read that arrives after a newer one (or a change that asked for
    /// it) is dropped, so an older list never lands over a removal's.
    pub root_reads: Revisions,
    /// The revision of the last removals' read asked for, as `root_reads` is for the folders: an older list never lands
    /// over a newer one.
    pub removal_reads: Revisions,
    /// The library's folders as paths, one row each (`roots`).
    pub roots: QStringList,
    /// The folders whose removal is not finished and waits for an unfinished write (`keptRemovals`).
    pub kept_removals: QStringList,
    /// The folders whose removal is not finished and is still going (`removingRemovals`).
    pub removing_removals: QStringList,
    /// The catalog's id of each folder in `roots`, row for row: what removing a row removes.
    pub root_ids: Vec<RootId>,
    /// The folder of each row, as the catalog has it: what the removal is asked for (`Catalog::begin_removal` checks it).
    pub root_paths: Vec<Location>,
    /// The exact path of each folder in `kept_removals`, row for row: what Discard is asked for by its row. The list's text
    /// is lossy, so two removals can show the same text; the path is not.
    pub kept_removal_paths: Vec<Location>,
    /// The removal the window asked about (`askRemove`), which `confirmRemove` acts on: the folder's id and exact path. The
    /// dialog holds no row, so a list that changed since it was asked is refused by `begin_removal`, not by a position.
    pub asked_removal: Option<(RootId, Location)>,
    /// The kept removal the window asked about (`askDiscard`), which `confirmDiscard` acts on: its exact path.
    pub asked_discard: Option<Location>,
    /// Whether a job is running (`busy`).
    pub busy: bool,
    /// A scan was asked for and its job has not shown its progress, or ended, yet (see `scanPending`).
    pub scan_pending: bool,
    /// Ratings and turns still to be written into the files, and the latest failure (`writeStatus`); empty when none.
    pub writes: QString,
    /// Whether the latest write failed (`writeFailed`: the status says why).
    pub write_failed: bool,
    /// Whether this object has started the library (`start`). The library itself lives on past a window made again (live
    /// reload), so the window's own object keys its start on this, not on the library being running.
    pub started: bool,
    /// The drives' registration: a change of the mount table reads the folders and the removals again, which show the drive
    /// names. Made at the first read of the folders, and dropped with the object.
    pub drives: Option<Registration>,
}
