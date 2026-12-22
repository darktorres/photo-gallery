//! Units and correlation (F8, F13, Q4): the file, folder or batch a thread is working on ([`Unit`]), and the thread's
//! current unit ([`current_unit`]), which the subscriber tags the thread's events with and the trace stream tags its
//! records with. A leaf: the step stack, the tallies and the trace stream read the unit from here. The scope that sets it,
//! times the unit and reports a slow one is `unit_scope`; the breakdown of the steps under a unit is `breakdown`.

use std::cell::Cell;

/// What a thread is working on: the correlation id its records carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    /// A file, by its catalog id.
    File(u64),
    /// A file the scan knows only by its identity on a volume, before it has a catalog id.
    Identity {
        /// The volume's id.
        volume: u64,
        /// The file's reference on the volume (the NTFS file reference, the inode).
        file_ref: u64,
    },
    /// A folder, by its catalog id.
    Folder(u64),
    /// A batch, by its number in the pass.
    Batch(u64),
    /// Anything else, by an id its emitter defines.
    Other(u64),
    /// A folder listed ahead of the one that consumes it, by an id its emitter defines (the scan: its hash of the
    /// folder's key, the same for every listing of the folder and for the look-ahead's events about it). A worker's
    /// listing of a folder is this unit; the consumer's own unit of the folder is another, linked to it
    /// ([`link_units`](crate::link_units)) when it takes the folder.
    Listing(u64),
}

impl Unit {
    /// The unit's kind in the records: `file`, `identity`, `folder`, `batch`, `other` or `listing`.
    pub fn kind_name(self) -> &'static str {
        match self {
            Unit::File(_) => "file",
            Unit::Identity { .. } => "identity",
            Unit::Folder(_) => "folder",
            Unit::Batch(_) => "batch",
            Unit::Other(_) => "other",
            Unit::Listing(_) => "listing",
        }
    }

    /// The unit as its kind code (1 file, 2 identity, 3 folder, 4 batch, 5 other, 6 listing; 0 is "no unit" in the
    /// trace stream, and the stream keeps 4 bits of it), its first id and its second id (the file reference of an
    /// identity, else 0).
    pub fn parts(self) -> (u8, u64, u64) {
        match self {
            Unit::File(id) => (1, id, 0),
            Unit::Identity { volume, file_ref } => (2, volume, file_ref),
            Unit::Folder(id) => (3, id, 0),
            Unit::Batch(id) => (4, id, 0),
            Unit::Other(id) => (5, id, 0),
            Unit::Listing(id) => (6, id, 0),
        }
    }

    /// The unit of `parts`' output, or `None` for kind 0 or a kind this version does not know.
    pub fn from_parts(kind: u8, a: u64, b: u64) -> Option<Unit> {
        match kind {
            1 => Some(Unit::File(a)),
            2 => Some(Unit::Identity { volume: a, file_ref: b }),
            3 => Some(Unit::Folder(a)),
            4 => Some(Unit::Batch(a)),
            5 => Some(Unit::Other(a)),
            6 => Some(Unit::Listing(a)),
            _ => None,
        }
    }
}

thread_local! {
    /// The thread's current unit.
    static CURRENT: Cell<Option<Unit>> = const { Cell::new(None) };
}

/// The calling thread's current unit: the innermost open [`UnitScope`](crate::UnitScope)'s, if any.
pub fn current_unit() -> Option<Unit> {
    CURRENT.try_with(Cell::get).ok().flatten()
}

/// Makes `unit` the calling thread's current unit, and returns the one it replaces (`None` at thread teardown too).
pub(crate) fn replace_current(unit: Option<Unit>) -> Option<Unit> {
    CURRENT.try_with(|c| c.replace(unit)).ok().flatten()
}

/// Makes `unit` the calling thread's current unit, for a caller that restores a unit it replaced itself. A thread
/// past its thread-local teardown has no current unit to set, so the call does nothing there, as [`replace_current`]
/// does.
pub(crate) fn set_current(unit: Option<Unit>) {
    CURRENT.try_with(|c| c.set(unit)).unwrap_or_default();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_round_trips_through_its_parts() {
        for unit in [
            Unit::File(7),
            Unit::Identity { volume: 3, file_ref: u64::MAX },
            Unit::Folder(1),
            Unit::Batch(2),
            Unit::Other(9),
            Unit::Listing(u64::MAX - 4),
        ] {
            let (kind, a, b) = unit.parts();
            assert!(kind < 16, "the trace stream keeps 4 bits of the kind: {unit:?}");
            assert_eq!(Unit::from_parts(kind, a, b), Some(unit));
        }
        assert_eq!(Unit::Listing(3).kind_name(), "listing");
        assert_eq!(Unit::from_parts(0, 1, 2), None);
        assert_eq!(Unit::from_parts(15, 1, 2), None, "a kind this version does not know");
    }
}
