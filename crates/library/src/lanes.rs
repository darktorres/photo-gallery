//! Which library roots share a lane. A lane is a thread of the background job that walks and processes its roots' files;
//! the lanes run at once, one per physical drive, so folders on two drives make progress together, and folders on one
//! drive go one after the other, since two readers on one spindle fight over its head.
//!
//! A root gets a lane only when its drive is known and supported: a root whose drive is unknown, unsupported, unplugged or
//! whose folder is missing forms no group and merges with nothing (`LANE_FORMATION_PLAN.md`, the rule "act only when
//! certain"). The grouping (`plan`, `assign`) is pure, so it is tested without a disk. The probes that ask the disks are
//! `probe_place` (the root's folder where the mount table puts its volume, its drive through a `Drives`).

use std::collections::{BTreeMap, BTreeSet};

use pg_model::location::Location;
use pg_model::refusal::{Fact, RefusedReason};
use pg_model::rules::PathRules;
use pg_platform::drive::{Drive, DriveKey, Drives, Unsupported, same_drive, unplugged};
use pg_platform::mounts::MountTable;

/// What a root's probe found: its volume and drive, that it is not there, or that it can't be told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// On a volume (as the catalog stores it), on a drive that is known and supported.
    Mounted {
        /// The volume's number, as the catalog stores it.
        volume: u64,
        /// The drive the volume is on, as it could be told.
        drive: Drive,
    },
    /// Not there: its volume is mounted nowhere, or its drive is unplugged or not ready. No lane until it is back.
    Unplugged,
    /// Its volume is mounted and its folder is not there (D-L19). No lane, and the folder is not read. Its refusal, with the
    /// reason the folder's read gave (as the scan words an unreadable folder), goes in the folder ledger at once
    /// (`coordinator`'s `route`); its scans wait for the folder to come back, and the root is probed again on the backoff.
    FolderMissing {
        /// The refusal the ledger records for the folder.
        reason: RefusedReason,
    },
    /// Can't be told: a probe's error that is not `Unplugged` (D-L4). No lane; retried on the backoff.
    Unknown {
        /// The error, as text.
        error: String,
    },
    /// A drive no lane reads (D-L9, D-L10, D-L18). Its refusal goes in the folder ledger as a missing folder's does (D-L28),
    /// and its scans wait for the folder to be on a drive that is read.
    Unsupported {
        /// The refusal the ledger records for the folder.
        reason: RefusedReason,
    },
}

impl Place {
    /// The refusal of a folder that is not read where it is: a missing folder's, and one on a drive no lane reads. Its scans
    /// are work nothing can do now, so they do not keep the job busy (`coordinator`'s `Registry::unread`).
    pub(crate) fn refusal(&self) -> Option<&RefusedReason> {
        match self {
            Place::FolderMissing { reason } | Place::Unsupported { reason } => Some(reason),
            Place::Mounted { .. } | Place::Unplugged | Place::Unknown { .. } => None,
        }
    }
}

/// The refusal of a folder on a drive no lane reads, as the scan's check words it.
fn unsupported(why: Unsupported) -> RefusedReason {
    match why {
        Unsupported::NetworkShare => RefusedReason::NetworkDrive,
        Unsupported::FileBacked | Unsupported::Opaque => RefusedReason::OpaqueDisk,
        Unsupported::NoBlockDevice => RefusedReason::UnsupportedDrive,
    }
}

/// A group of roots that make one lane: its roots in order, and the key of the disks they are on (the union of their drives).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group<R> {
    /// The roots, in the order they were given.
    pub roots: Vec<R>,
    /// The disks of the roots' drives together: a lane with any of these disks is this group's lane (`shares_disk`).
    pub key: DriveKey,
}

/// The lanes the roots make, in the order of their first root (`assign`). Only a root whose place is [`Place::Mounted`] has
/// a lane: every other root forms no group and merges with nothing (D-L1).
pub fn plan<R: Clone>(roots: &[(R, Option<Place>)]) -> Vec<Group<R>> {
    let mounted: Vec<(&R, &Drive)> = roots
        .iter()
        .filter_map(|(root, place)| match place {
            Some(Place::Mounted { drive, .. }) => Some((root, drive)),
            _ => None,
        })
        .collect();
    let drives: Vec<Drive> = mounted.iter().map(|(_, drive)| (*drive).clone()).collect();
    let lane_of = assign(&drives);
    let count = lane_of.iter().copied().max().map_or(0, |most| most + 1);
    let mut groups: Vec<Group<R>> =
        (0..count).map(|_| Group { roots: Vec::new(), key: DriveKey::Disks(BTreeSet::new()) }).collect();
    for ((root, drive), lane) in mounted.iter().zip(lane_of) {
        if let Some(group) = groups.get_mut(lane) {
            group.roots.push((*root).clone());
            group.key = group.key.union(&drive.key);
        }
    }
    groups
}

/// The volume set of a lane, derived from its roots: the volumes they are on, always `Only` (D-L3, D18). It is what the parks
/// and the round's span key on (`Shared::set_lane_volumes`); the lane reads its roots, not this set.
pub(crate) fn lane_volumes(volumes: impl Iterator<Item = u64>) -> pg_catalog::VolumeSet {
    let mut set: Vec<u64> = volumes.collect();
    set.sort_unstable();
    set.dedup();
    pg_catalog::VolumeSet::Only(set)
}

/// The drive for people of a lane's roots: the drive of the first of them whose place is mounted (`E:`), empty when none
/// is. The one rule the planner and the coordinator both apply.
pub(crate) fn drive_label<'a, R: 'a>(
    roots: impl IntoIterator<Item = &'a R>,
    place_of: impl Fn(&R) -> Option<Place>,
) -> String {
    roots
        .into_iter()
        .find_map(|root| match place_of(root) {
            Some(Place::Mounted { drive, .. }) => Some(drive.label),
            _ => None,
        })
        .unwrap_or_default()
}

/// The drive of a lane's roots, as its tuners are bound to it: the drive of the first of them whose place is mounted,
/// `None` when none is. The lane's roots are on one drive (`assign`), so the first mounted one is the lane's.
pub(crate) fn lane_drive<'a, R: 'a>(
    roots: impl IntoIterator<Item = &'a R>,
    place_of: impl Fn(&R) -> Option<Place>,
) -> Option<Drive> {
    roots.into_iter().find_map(|root| match place_of(root) {
        Some(Place::Mounted { drive, .. }) => Some(drive),
        _ => None,
    })
}

/// The lane of each drive, by index: drives that share a disk share a number, and the numbers run from 0 in the order the
/// drives first appear. Two drives share a lane when they have a disk in common (`same_drive`), so a volume spanning two
/// disks and a volume on one of them are one lane. A drive that no lane reads is not passed here (`probe_place`).
pub fn assign(drives: &[Drive]) -> Vec<usize> {
    let keys: Vec<DriveKey> = drives.iter().map(|drive| drive.key.clone()).collect();
    let firsts = same_drive(&keys);
    let mut lane_of: BTreeMap<usize, usize> = BTreeMap::new();
    firsts
        .into_iter()
        .map(|first| {
            let next = lane_of.len();
            *lane_of.entry(first).or_insert(next)
        })
        .collect()
}

/// Where `root` is, as the lanes need it: its volume (its location's) and its drive, or that it is not there (its volume
/// mounted nowhere, or its drive not there), that its folder is missing from a mounted volume, that its drive is not one a
/// lane reads, or that it can't be told.
///
/// Each call that can block on a drive is a child span of the caller's `drive.probe`: `drive.probe.metadata` (the folder's,
/// or its mount folder's, `of`) and `drive.probe.disks` (the drive's queries, `Drives::of`). A probe waits for the OS's
/// answer or error; there is no deadline (D-L2).
pub(crate) fn probe_place(rules: PathRules, root: &Location, mounts: &MountTable, drives: &dyn Drives) -> Place {
    let failed =
        |e: &std::io::Error| if unplugged(e) { Place::Unplugged } else { Place::Unknown { error: e.to_string() } };
    let Some(full) = mounts.full(root) else { return Place::Unplugged };
    let folder = pg_platform::names::disk_path(rules, &full);
    let found = {
        let _metadata = pg_span::pg_span!(tracing::Level::INFO, "drive.probe.metadata", of = "folder").entered();
        std::fs::metadata(&folder)
    };
    let probed = match found {
        Ok(_) => folder,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // The folder is gone. Its volume's mount folder tells whether the volume is still there (D-L19). The refusal is the one
            // the scan gives an unreadable folder, so the ledger reads the same whichever of them refused it.
            return if mount_folder(rules, root, mounts).is_some() {
                Place::FolderMissing { reason: RefusedReason::Unreadable { fact: Fact::Folder, error: e.to_string() } }
            } else {
                Place::Unplugged
            };
        }
        Err(e) => return failed(&e),
    };
    let volume = root.volume();
    let asked = {
        let _disks = pg_span::pg_span!(tracing::Level::INFO, "drive.probe.disks").entered();
        drives.of(&probed)
    };
    match asked {
        Ok(Drive { key: DriveKey::Unsupported(why), .. }) => Place::Unsupported { reason: unsupported(why) },
        Ok(drive) => Place::Mounted { volume, drive },
        Err(e) => failed(&e),
    }
}

/// The folder the root's volume is mounted at, where its volume is shown: the mount point it is read through, when that
/// folder is there.
fn mount_folder(rules: PathRules, root: &Location, mounts: &MountTable) -> Option<std::path::PathBuf> {
    let mount = mounts.mount_of(root.volume())?;
    let point = mount.points.iter().find(|p| rules.is_under(root.place(), &p.shows))?;
    let at = pg_platform::names::disk_path(rules, &point.at);
    let _metadata = pg_span::pg_span!(tracing::Level::INFO, "drive.probe.metadata", of = "mount").entered();
    std::fs::metadata(&at).is_ok().then_some(at)
}

/// The place's kind, as the log names it (`drive.probe`'s `place`, `coord.plan`'s roots).
pub(crate) fn place_name(place: Option<&Place>) -> &'static str {
    match place {
        Some(Place::Mounted { .. }) => "mounted",
        Some(Place::Unplugged) => "unplugged",
        Some(Place::FolderMissing { .. }) => "folder_missing",
        Some(Place::Unknown { .. }) => "unknown",
        Some(Place::Unsupported { .. }) => "unsupported",
        None => "unprobed",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use pg_platform::drive::{DiskId, Kind};

    use super::*;

    fn disks(numbers: &[u64]) -> Drive {
        Drive {
            key: DriveKey::Disks(numbers.iter().map(|&n| DiskId::Identity(n)).collect::<BTreeSet<DiskId>>()),
            kind: Kind::Rotational,
            label: format!("{numbers:?}"),
            identity: None,
        }
    }

    fn unsupported() -> Drive {
        Drive {
            key: DriveKey::Unsupported(Unsupported::Opaque),
            kind: Kind::Unknown,
            label: "virtual".to_string(),
            identity: None,
        }
    }

    #[test]
    fn roots_on_different_drives_are_different_lanes() {
        assert_eq!(assign(&[disks(&[1]), disks(&[2])]), vec![0, 1]);
    }

    #[test]
    fn roots_on_one_drive_share_a_lane_and_lanes_number_from_the_first_root() {
        assert_eq!(assign(&[disks(&[1]), disks(&[2]), disks(&[1])]), vec![0, 1, 0]);
    }

    #[test]
    fn a_spanned_volume_and_a_volume_on_one_of_its_disks_are_one_lane() {
        assert_eq!(assign(&[disks(&[1, 2]), disks(&[3]), disks(&[2])]), vec![0, 1, 0]);
    }

    #[test]
    fn an_unsupported_drive_is_a_lane_of_its_own_and_never_shares_one() {
        assert_eq!(assign(&[unsupported(), disks(&[1]), unsupported()]), vec![0, 1, 2]);
    }

    #[test]
    fn no_drives_is_no_lanes() {
        assert!(assign(&[]).is_empty());
    }

    fn plan_of(roots: &[(Location, Option<Place>)]) -> Vec<Vec<Location>> {
        plan(roots).into_iter().map(|group| group.roots).collect()
    }

    /// A root on volume 1, named `name`: the tests need only that roots differ.
    fn root(name: &str) -> Location {
        Location::new(1, vec![pg_model::name::Name::from(name)])
    }

    fn mounted(volume: u64, numbers: &[u64]) -> Place {
        Place::Mounted { volume, drive: disks(numbers) }
    }

    #[test]
    fn a_plan_has_one_lane_per_drive_in_the_order_of_their_roots() {
        let roots = [
            (root("/a"), Some(mounted(1, &[1]))),
            (root("/b"), Some(mounted(2, &[2]))),
            (root("/c"), Some(mounted(3, &[1]))),
        ];
        assert_eq!(plan_of(&roots), vec![vec![root("/a"), root("/c")], vec![root("/b")]]);
    }

    #[test]
    fn an_unplugged_root_has_no_lane_and_the_others_keep_theirs() {
        let roots = [(root("/a"), Some(mounted(1, &[1]))), (root("/b"), Some(Place::Unplugged))];
        assert_eq!(plan_of(&roots), vec![vec![root("/a")]]);
    }

    #[test]
    fn a_root_not_probed_yet_has_no_lane_until_it_is() {
        let roots = [(root("/a"), Some(mounted(1, &[1]))), (root("/b"), None)];
        assert_eq!(plan_of(&roots), vec![vec![root("/a")]]);
    }

    #[test]
    fn an_unknown_root_forms_no_lane_and_merges_with_nothing() {
        let roots = [
            (root("/a"), Some(mounted(1, &[1]))),
            (root("/b"), Some(Place::Unknown { error: "no answer".into() })),
            (root("/c"), Some(mounted(3, &[2]))),
            (root("/d"), Some(Place::Unplugged)),
            (root("/e"), None),
        ];
        assert_eq!(plan_of(&roots), vec![vec![root("/a")], vec![root("/c")]]);
    }

    #[test]
    fn a_folder_missing_or_unsupported_root_forms_no_lane() {
        let roots = [
            (root("/a"), Some(mounted(1, &[1]))),
            (root("/b"), Some(Place::FolderMissing { reason: RefusedReason::NetworkPath })),
            (root("/c"), Some(Place::Unsupported { reason: RefusedReason::NetworkDrive })),
        ];
        assert_eq!(plan_of(&roots), vec![vec![root("/a")]]);
    }

    #[test]
    fn no_root_is_no_lane_when_all_are_unplugged() {
        assert!(plan_of(&[(root("/a"), Some(Place::Unplugged))]).is_empty());
        assert!(plan_of(&[]).is_empty());
    }

    #[test]
    fn a_volume_id_above_i64_max_is_mounted_as_the_catalog_stores_it() {
        let place = Place::Mounted { volume: u64::MAX, drive: disks(&[1]) };
        assert!(matches!(place, Place::Mounted { volume: u64::MAX, .. }));
    }

    /// A group's key is the disks of all its roots: a root on disks {1, 2} and one on {2} are one group, and the group holds
    /// both disks, so a lane still on disk 1 is that group's lane (admission and matching use the key).
    #[test]
    fn a_group_holds_the_disks_of_all_its_roots() {
        let roots = [(root("a"), Some(mounted(1, &[1, 2]))), (root("b"), Some(mounted(2, &[2])))];
        let groups = plan(&roots);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].roots, vec![root("a"), root("b")]);
        let both = DriveKey::Disks([DiskId::Identity(1), DiskId::Identity(2)].into_iter().collect());
        assert_eq!(groups[0].key, both);
        assert!(groups[0].key.shares_disk(&disks(&[1]).key), "a lane on disk 1 is this group's");
    }

    #[test]
    fn a_lane_reads_only_its_volumes_as_an_only_set() {
        let set = lane_volumes([3, 1, 3].into_iter());
        assert_eq!(set, pg_catalog::VolumeSet::Only(vec![1, 3]));
    }
}
