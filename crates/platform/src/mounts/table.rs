//! The mount table: the mounted volumes, each once, with the refused and the unready mount points, and what a location is on
//! its volume. It is a leaf below the reader (which builds one) and the holder (which keeps one), so neither is named from
//! here: the table imports only the points and the labels.

use std::collections::{BTreeMap, BTreeSet};

use pg_model::location::{Location, ShowLocation};
use pg_model::name::Name;
use pg_model::rules::{Path as RulePath, PathRules};

use super::label::display_label;
use super::points::{MountPoint, Refusal};

/// One volume, as it is mounted now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    /// The volume's stable identity: its serial, as a scan reads it from a folder on it.
    pub volume: u64,
    /// The volume's label (empty when it has none): what names it while it is offline.
    pub label: String,
    /// The system's name of the volume, whatever its letter (`\\?\Volume{GUID}\` on Windows; empty elsewhere).
    pub guid_path: String,
    /// Where it is mounted, in the order full paths are made with them ([`MountTable::new`]).
    pub points: Vec<MountPoint>,
}

/// A mount whose identity is not read yet, or whose read failed: its volume is not known, so a folder under its points is
/// located nowhere (as for a refused mount), and the reader retries it on its backoff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unready {
    /// The system's name of the volume (empty elsewhere than Windows).
    pub guid_path: String,
    /// Where it is mounted.
    pub points: Vec<RulePath>,
}

/// A volume's status in a table: mounted, not mounted and known to the records (its mount could not be read), or not
/// mounted at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Mounted: its folders can be opened.
    Online,
    /// Not mounted.
    Offline,
    /// Not mounted, and the records name it, but its mount could not be read: it may be there, and is not usable now.
    Unavailable,
}

/// Whether a location can be opened now, and if not, why: the one answer every action on an item that is offline gives.
/// The names are the volume's name ([`MountTable::volume_name`]): a drive letter, or the serial while none is known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reachability {
    /// The system opens the location through a mount.
    Reachable,
    /// Its volume is not mounted: it is not connected.
    Offline(String),
    /// Its volume is named by the records but its mount can't be read: it is locked or unreadable.
    Unavailable(String),
    /// No read of the drives has succeeded, so nothing is known about the volume.
    UnknownTable,
}

impl Reachability {
    /// Why the location at `shown` (its path as the user reads it) can't be opened, or `None` when it can.
    pub fn reason(&self, shown: &str) -> Option<String> {
        match self {
            Reachability::Reachable => None,
            Reachability::Offline(_) => Some(format!("{shown}: its drive isn't connected")),
            Reachability::Unavailable(_) => Some(format!("{shown}: the drive is locked or unreadable")),
            Reachability::UnknownTable => Some("the drives have not been read yet".to_string()),
        }
    }
}

/// What a root folder's place on its volume is, at one table: the volume's GUID, the mount point the system opens the root
/// through (`None` when the volume is offline), and the mount points of the volume that show the root's place, sorted. A
/// root's fingerprint changes only when its mount point or its volume's GUID changes; an added letter that shows another
/// part of the volume changes nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fingerprint {
    guid: String,
    point: Option<Vec<u8>>,
    shows: Vec<Vec<u8>>,
}

/// The mounted volumes, each once, with the rules their mount points are written under. A volume that is in none of them
/// is offline. The refused and the unready mount points are kept apart: a folder under one has no volume to be located on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountTable {
    rules: PathRules,
    /// Sorted by volume, so two tables of the same mounts are equal whatever order they were listed in.
    mounts: Vec<Mount>,
    /// The refused mount points, with why. Sorted.
    refused: Vec<(RulePath, Refusal)>,
    /// The mounts whose identity is not read. Sorted.
    unready: Vec<Unready>,
    /// The volumes the records name, with no mount, whose mount could not be read ([`MountTable::with_overlay`]).
    unavailable: BTreeSet<u64>,
    /// The drive names of the offline volumes the records know ([`MountTable::with_overlay`]), cleaned for display.
    names: BTreeMap<u64, String>,
    /// Whether the table was read (or made by a test): `false` for [`MountTable::unknown`].
    known: bool,
}

impl MountTable {
    /// A table with no volume mounted, under `rules`: a read that found nothing mounted, or a test's known drives.
    pub fn empty(rules: PathRules) -> MountTable {
        MountTable::blank(rules, true)
    }

    /// The table before any read has succeeded, under `rules`: no volume is known to be mounted, and the table says so
    /// ([`MountTable::known`] is `false`). What the app has until its first read ends, or while the system's table can't
    /// be read, and a headless run's default: the catalog's full paths are not placed by a table that is not known.
    pub fn unknown(rules: PathRules) -> MountTable {
        MountTable::blank(rules, false)
    }

    fn blank(rules: PathRules, known: bool) -> MountTable {
        MountTable {
            rules,
            mounts: Vec::new(),
            refused: Vec::new(),
            unready: Vec::new(),
            unavailable: BTreeSet::new(),
            names: BTreeMap::new(),
            known,
        }
    }

    /// Whether the table was read, or made by a test: `false` for [`MountTable::unknown`].
    pub fn known(&self) -> bool {
        self.known
    }

    /// The table with `refused` mount points added: the mounts whose volume has no stable identity, or shares one with
    /// another device. A folder under one of them is located nowhere.
    #[must_use]
    pub fn with_refused(mut self, refused: Vec<(RulePath, Refusal)>) -> MountTable {
        self.refused = refused;
        self.settled()
    }

    /// The table with `unready` mounts: their identity is not read. A folder under one of them is located nowhere.
    #[must_use]
    pub fn with_unready(mut self, unready: Vec<Unready>) -> MountTable {
        self.unready = unready;
        self.settled()
    }

    /// The table with the records' overlay: `unavailable` are the volumes the records name whose mount could not be read,
    /// and `names` the drive names of the volumes the records know (each cleaned with [`display_label`], so a name cannot
    /// fake a path). The table is borrowed and cloned: the worker keeps the raw table and applies the overlay to it.
    #[must_use]
    pub fn with_overlay(&self, unavailable: &BTreeSet<u64>, names: &BTreeMap<u64, String>) -> MountTable {
        let mut table = self.clone();
        table.unavailable = unavailable.clone();
        table.names = names.iter().map(|(volume, name)| (*volume, display_label(name))).collect();
        table
    }

    /// The table of `mounts`, whose points are written under `rules`. Two mounts of one volume (a Linux bind mount, a volume at a drive and a folder) are one,
    /// with every point, its label and GUID path the first non-empty ones. Each volume's points are put in order: those
    /// that show more of the volume first (its root before a folder of it), then the fewest parts (a drive before a folder
    /// mount), then by their bytes, so a location's full path is made the same way whatever order the system listed them
    /// in. A mount with no point is dropped: it is not mounted.
    pub fn new(rules: PathRules, mounts: Vec<Mount>) -> MountTable {
        let mut merged: Vec<Mount> = Vec::new();
        for m in mounts.into_iter().filter(|m| !m.points.is_empty()) {
            match merged.iter_mut().find(|known| known.volume == m.volume) {
                Some(known) => {
                    if known.label.is_empty() {
                        known.label = m.label;
                    }
                    if known.guid_path.is_empty() {
                        known.guid_path = m.guid_path;
                    }
                    known.points.extend(m.points);
                }
                None => merged.push(m),
            }
        }
        for m in &mut merged {
            m.points.sort_by(|a, b| order_key(a).cmp(&order_key(b)));
            m.points.dedup();
        }
        MountTable { mounts: merged, known: true, ..MountTable::blank(rules, true) }.settled()
    }

    /// Puts the lists in their one order, so equal tables compare equal whatever order they were built in.
    fn settled(mut self) -> MountTable {
        self.mounts.sort_by_key(|m| m.volume);
        let rules = self.rules;
        self.refused.sort_by_key(|(at, reason)| (rules.join(at), *reason));
        self.refused.dedup();
        self.unready.sort_by_key(|u| (u.guid_path.clone(), u.points.iter().map(|p| rules.join(p)).collect::<Vec<_>>()));
        self.unready.dedup();
        self
    }

    /// The rules the mount points, and the paths the table makes, are written under.
    pub fn path_rules(&self) -> PathRules {
        self.rules
    }

    /// The mounted volumes, sorted by serial.
    pub fn mounts(&self) -> &[Mount] {
        &self.mounts
    }

    /// The refused mount points, and why.
    pub fn refusals(&self) -> &[(RulePath, Refusal)] {
        &self.refused
    }

    /// The mounts whose identity is not read.
    pub fn unready(&self) -> &[Unready] {
        &self.unready
    }

    /// The full path's bytes (the rules' join) of the file `name` in the folder whose place is stored as `place` on
    /// `volume`: how a pass opens a file of the catalog's work lists. `None` when the volume is mounted nowhere or the
    /// stored place doesn't read.
    pub fn full_bytes(&self, volume: u64, place: &[u8], name: &[u8]) -> Option<Vec<u8>> {
        let file = self.rules.parse_location(volume, place)?.child(&Name::from_raw(name));
        Some(self.rules.join(&self.full(&file)?))
    }

    /// The mount of `volume`, if it is mounted.
    pub fn mount_of(&self, volume: u64) -> Option<&Mount> {
        self.mounts.iter().find(|m| m.volume == volume)
    }

    /// Whether `volume` is mounted, not mounted and known to the records as unavailable, or not mounted at all. A volume
    /// that is mounted is online, whatever the unready list says.
    pub fn status_of(&self, volume: u64) -> Status {
        if self.mount_of(volume).is_some() {
            Status::Online
        } else if self.unavailable.contains(&volume) {
            Status::Unavailable
        } else {
            Status::Offline
        }
    }

    /// The location of the full path `path`: the volume and place of the deepest mount point the path is under (so a
    /// folder mounted inside another volume is its own volume's), the place being what that point shows followed by the
    /// rest of the path. `None` when no mounted volume holds it, or when the deepest mount point is a refused or an unready
    /// one: a volume with no identity (yet) is not placed on the volume above it.
    pub fn locate(&self, path: &RulePath) -> Option<Location> {
        let rules = self.rules;
        // (the volume, where it is mounted, what it shows there): a refused or unready mount has no volume and shows nothing.
        let identified =
            self.mounts.iter().flat_map(|m| m.points.iter().map(move |p| (Some(m.volume), &p.at, Some(&p.shows))));
        let blocked = self.refused.iter().map(|(at, _)| at).chain(self.unready.iter().flat_map(|u| u.points.iter()));
        let blocked = blocked.map(|at| (None, at, None));
        let (volume, at, shows) = identified
            .chain(blocked)
            .filter(|(_, at, _)| rules.is_under(path, at))
            .max_by_key(|(_, at, _)| at.parts.len())?;
        let (volume, shows) = (volume?, shows?);
        let rest = path.parts.get(at.parts.len()..).unwrap_or_default();
        Some(Location::new(volume, shows.parts.iter().chain(rest).cloned().collect()))
    }

    /// The path the system opens for `loc`: through the first of its volume's points that shows its place. `None` when
    /// the volume is offline, or no mount of it shows that place (a Linux volume only bind-mounted elsewhere).
    pub fn full(&self, loc: &Location) -> Option<RulePath> {
        let point = self.mount_of(loc.volume())?.points.iter().find(|p| self.rules.is_under(loc.place(), &p.shows))?;
        let rest = loc.parts().get(point.shows.parts.len()..).unwrap_or_default();
        Some(RulePath { anchor: point.at.anchor.clone(), parts: point.at.parts.iter().chain(rest).cloned().collect() })
    }

    /// Whether `loc` can be opened at this table (see [`Reachability`]). An unknown table answers so, whatever it lists.
    pub fn reachability(&self, loc: &Location) -> Reachability {
        if !self.known {
            return Reachability::UnknownTable;
        }
        if self.full(loc).is_some() {
            return Reachability::Reachable;
        }
        let name = self.volume_name(loc.volume());
        match self.status_of(loc.volume()) {
            Status::Unavailable => Reachability::Unavailable(name),
            Status::Offline | Status::Online => Reachability::Offline(name),
        }
    }

    /// What `loc`'s place is on its volume at this table (see [`Fingerprint`]). Total: an offline volume's fingerprint has
    /// no GUID, no point and no shows.
    pub fn fingerprint(&self, root: &Location) -> Fingerprint {
        let rules = self.rules;
        let Some(mount) = self.mount_of(root.volume()) else {
            return Fingerprint { guid: String::new(), point: None, shows: Vec::new() };
        };
        let place = root.place();
        let point = mount.points.iter().find(|p| rules.is_under(place, &p.shows)).map(|p| rules.join(&p.at));
        let mut shows: Vec<Vec<u8>> =
            mount.points.iter().filter(|p| rules.is_under(place, &p.shows)).map(|p| rules.join(&p.at)).collect();
        shows.sort();
        Fingerprint { guid: mount.guid_path.clone(), point, shows }
    }

    /// Whether the two tables show the same to a consumer: the same mounts, unready mounts, unavailable volumes and drive
    /// names, and the same `known`. A change of the refused mounts alone does not count.
    pub fn same_for_consumers(&self, other: &MountTable) -> bool {
        self.mounts == other.mounts
            && self.unready == other.unready
            && self.unavailable == other.unavailable
            && self.names == other.names
            && self.known == other.known
    }

    /// The path the system opens for `loc`, shown the way a user reads it.
    fn shown_place(&self, loc: &Location) -> String {
        self.rules.display(loc.place())
    }

    /// The name a volume is shown by (a tree row's volumes): where it is mounted first, its drive (`D:`) or its folder
    /// (`/mnt/photos`). While it is offline, its drive name when the records know one, else its serial in hex.
    pub fn volume_name(&self, volume: u64) -> String {
        match self.mount_of(volume).and_then(|m| m.points.first()) {
            Some(point) if point.at.parts.is_empty() => {
                let anchor = self.rules.display(&point.at);
                anchor.trim_end_matches(char::from(self.rules.sep_byte())).to_string()
            }
            Some(point) => self.rules.display(&point.at),
            None => match self.names.get(&volume) {
                Some(name) => name.clone(),
                None => format!("[{volume:016x}]"),
            },
        }
    }
}

impl Fingerprint {
    /// The volume's GUID path at the time of the fingerprint (empty for an offline volume, and on Linux).
    pub fn guid(&self) -> &str {
        &self.guid
    }

    /// Whether a mount point shows the root now: its volume is mounted, with the root's place under one of its points. `false`
    /// for an offline volume.
    pub fn shown_now(&self) -> bool {
        self.point.is_some()
    }

    /// Whether `cur`, the root's fingerprint now, still holds what this one stamped: the same GUID, and this one's mount point
    /// still among the volume's points that show the root (or neither has one). Equality is not the test: an added mount
    /// point that sorts before this one (another letter of the same volume) changes which point `full` picks first, but the
    /// root is still opened through the point it was, so the answer stands.
    pub fn still(&self, cur: &Fingerprint) -> bool {
        if self.guid != cur.guid {
            return false;
        }
        match (&self.point, &cur.point) {
            (None, None) => true,
            (None, Some(_)) => false,
            (Some(point), _) => cur.shows.contains(point),
        }
    }
}

/// A location is shown at the path it is mounted at now; an offline one by its volume's name, or its serial, and its place.
impl ShowLocation for MountTable {
    fn show(&self, loc: &Location) -> String {
        match self.full(loc) {
            Some(path) => self.rules.display(&path),
            None => match self.names.get(&loc.volume()) {
                Some(name) => format!("[{name}]{}", self.shown_place(loc)),
                None => self.rules.display_location(loc),
            },
        }
    }

    fn rules(&self) -> PathRules {
        self.rules
    }
}

/// The order of a volume's points: the most of the volume shown first, then the shortest mount point, then its bytes.
fn order_key(p: &MountPoint) -> (usize, usize, &[u8], &[Name]) {
    (p.shows.parts.len(), p.at.parts.len(), p.at.anchor.as_bytes(), &p.at.parts)
}
