//! Where each volume is mounted now: the mount table. The catalog stores no drive letter
//! (`docs/plans/NTFS_MFT_SCAN_PLAN.md`, Catalog, "Paths relative to their volume"): a folder is a location, its volume and
//! its place on the volume, and a volume keeps its identity (its stable serial, [`crate::dir::Lister::stable_volume`])
//! under whatever letter it is given. The table turns the one into the other at the edges: the location of a path the
//! user gives ([`MountTable::locate`]), and the path the system opens for a location ([`MountTable::full`]). A volume in
//! no mount is offline, or unavailable when the records name it and its mount could not be read. A mount whose volume has
//! no stable identity, or shares one with another device, is refused: the table keeps its points, so a folder under them is
//! located nowhere, rather than on the volume above it (the owner's decision of 2026-12-03). A mount whose identity is not
//! read yet is unready, and is refused the same way until it is. This is also the mounted-volumes listing of
//! `docs/plans/MOUNT_POINTS_PLAN.md` (work package 7).
//!
//! A table is a value: the system's ([`read_system`], read at start and again when a device comes or goes), or one a test
//! makes ([`MountTable::new`]). [`Mounts`] holds the table the app reads, and [`MountsWriter`] is the only way to replace
//! it when the drives change, so every reader sees the new one.

#![cfg_attr(windows, expect(unsafe_code, reason = "FFI: the Windows volume enumeration calls"))]

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use pg_model::location::{Location, ShowLocation};
use pg_model::name::Name;
use pg_model::rules::{Path as RulePath, PathRules};

mod label;
mod points;
mod reader;
mod source;

pub use label::display_label;
pub use points::{Identity, Listed, MountPoint};
pub use reader::{CEILING, DEADLINE, Identify, Listing, Probe, SystemReader};
pub use source::{Event, EventKind, MountSource, ReadKey, Sink, Watching, system_source};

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

/// Why a mount point is refused: a folder under it has no volume to be located on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Refusal {
    /// The volume has no stable identity of its own: a file system without file IDs, or a mount point another mount covers.
    NoIdentity,
    /// The volume's identity is shared with another device (a clone of a disk): both are refused.
    Shared,
    /// An automount point: the system mounts it on first use, so until then it is no volume.
    Automount,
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
    /// ([`MountTable::known`] is `false`). The app's fallback when the system's table can't be read, and a headless
    /// run's default: the catalog's full paths are not placed by a table that is not known.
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
    pub fn rules(&self) -> PathRules {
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

/// A location is shown by the table as it is now: one holder, kept by the words, follows the drives as they come and go.
impl ShowLocation for Mounts {
    fn show(&self, loc: &Location) -> String {
        self.table().show(loc)
    }

    fn rules(&self) -> PathRules {
        self.table().rules()
    }
}

/// The order of a volume's points: the most of the volume shown first, then the shortest mount point, then its bytes.
fn order_key(p: &MountPoint) -> (usize, usize, &[u8], &[Name]) {
    (p.shows.parts.len(), p.at.parts.len(), p.at.anchor.as_bytes(), &p.at.parts)
}

/// The table the app reads. A holder reads through it; the table is replaced only through its [`MountsWriter`], so every
/// reader sees the drives as they are now, and nothing else can change them.
#[derive(Debug)]
pub struct Mounts {
    table: RwLock<Arc<MountTable>>,
    /// Counts the replacements that changed the table. The writer bumps it after each swap, with `Release`; a reader loads it
    /// with `Acquire` before it takes the table, so it never holds a generation older than the table it then reads.
    generation: AtomicU64,
}

impl Mounts {
    /// A holder of `table` that nothing replaces: a test's fixed drives, or the headless default.
    pub fn fixed(table: MountTable) -> Arc<Mounts> {
        Arc::new(Mounts { table: RwLock::new(Arc::new(table)), generation: AtomicU64::new(0) })
    }

    /// A holder of `table`, and the one writer that replaces its table.
    pub fn with_writer(table: MountTable) -> (Arc<Mounts>, MountsWriter) {
        let mounts = Mounts::fixed(table);
        (Arc::clone(&mounts), MountsWriter { mounts })
    }

    /// The app's holder of the system's table, read now (see `read_or_unknown`, which is private), and its writer.
    pub fn open_system() -> (Arc<Mounts>, MountsWriter) {
        Mounts::with_writer(read_or_unknown())
    }

    /// The table now.
    pub fn table(&self) -> Arc<MountTable> {
        self.table.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// The number of replacements of the table so far that changed it.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }
}

/// What a replacement of the table changed: the table it replaced, whether anything differs at all (`differs`: the
/// generation counts it), and whether what consumers read differs (`visible`: the listeners and the bus are told only then).
#[derive(Clone, Debug)]
pub struct Replaced {
    /// The table before the replacement.
    pub old: Arc<MountTable>,
    /// Whether the new table differs from the old one in any field.
    pub differs: bool,
    /// Whether consumers would read something different ([`MountTable::same_for_consumers`]).
    pub visible: bool,
}

/// The one way to replace a [`Mounts`] table: [`MountsWriter::set`] with a table of its own, or [`MountsWriter::refresh`]
/// with the system's, read again (a device came or went).
#[derive(Debug)]
pub struct MountsWriter {
    mounts: Arc<Mounts>,
}

impl MountsWriter {
    /// The table is `table` from now on. The comparison is made under the write lock, so it is the one the swap makes.
    pub fn set(&self, table: MountTable) -> Replaced {
        let (old, differs, visible) = {
            let mut current = self.mounts.table.write().unwrap_or_else(std::sync::PoisonError::into_inner);
            let differs = **current != table;
            let visible = !current.same_for_consumers(&table);
            // The swap is first, then the count: a reader that sees the new generation sees the table it counts.
            let old = std::mem::replace(&mut *current, Arc::new(table));
            (old, differs, visible)
        };
        if differs {
            self.mounts.generation.fetch_add(1, Ordering::Release);
        }
        Replaced { old, differs, visible }
    }

    /// The system's table read again. A failed read keeps the table as it was, and says why.
    pub fn refresh(&self) {
        match read_system() {
            Ok(table) => {
                self.set(table);
            }
            Err(e) => crate::diag::failure("mounts_unreadable", &e.to_string()),
        }
    }
}

/// The system's table as it is read now, or, when it can't be read, [`MountTable::unknown`] (no volume is known to be
/// mounted) with the failure said. The starting table of the app and of a test's system mounts.
pub(crate) fn read_or_unknown() -> MountTable {
    read_system().unwrap_or_else(|e| {
        crate::diag::failure("mounts_unreadable", &e.to_string());
        MountTable::unknown(crate::native::PATH_RULES)
    })
}

/// The system's mounted volumes, each with the stable identity a scan reads from a folder on it, read now by a fresh
/// [`SystemReader`]. A mount whose identity can't be read is unready; one with no stable identity (a file system without
/// file IDs, a Linux file system with no UUID, a mount another covers) is refused; the pseudo file systems (`/proc`,
/// `/sys`) are left out.
pub fn read_system() -> io::Result<MountTable> {
    SystemReader::system().read(&BTreeSet::new(), true)
}

#[cfg(windows)]
use self::windows::{identify, listed};

#[cfg(target_os = "linux")]
use self::linux::{identify, listed};

#[cfg(not(any(windows, target_os = "linux")))]
use self::unsupported::{identify, listed};

/// Windows: every volume (`FindFirstVolumeW`), its mount points (`GetVolumePathNamesForVolumeNameW`), each showing the
/// whole volume. The identity is read from the volume's GUID path (not a letter), so a volume with no letter is read too,
/// and its label with `GetVolumeInformationW`.
#[cfg(windows)]
mod windows {
    use std::io;

    use pg_model::name::Name;
    use pg_model::rules::PathRules;
    use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        FindFirstVolumeW, FindNextVolumeW, FindVolumeClose, GetVolumeInformationW, GetVolumePathNamesForVolumeNameW,
    };
    use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};

    use super::Probe;
    use super::points::{Identity, Listed, MountPoint};
    use super::{ReadKey, display_label};

    pub(super) fn listed() -> io::Result<Vec<Listed>> {
        let mut name = vec![0u16; 64];
        let len = u32::try_from(name.len()).map_err(io::Error::other)?;
        // SAFETY: `name` is writable for its length.
        let find = unsafe { FindFirstVolumeW(name.as_mut_ptr(), len) };
        if find == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut out = Vec::new();
        let result = loop {
            let guid: Vec<u16> = name.iter().copied().take_while(|&u| u != 0).collect();
            let points = match mount_points(&guid) {
                Ok(points) => points,
                Err(e) => break Err(e),
            };
            let guid_path = String::from_utf16_lossy(&guid);
            out.push(Listed {
                key: ReadKey::volume_guid(&guid_path),
                guid_path,
                points,
                device: None,
                fstype: String::new(),
                preset: None,
            });
            // SAFETY: `find` is the open search; `name` is writable for its length.
            if unsafe { FindNextVolumeW(find, name.as_mut_ptr(), len) } == 0 {
                let e = io::Error::last_os_error();
                break if e.raw_os_error() == i32::try_from(ERROR_NO_MORE_FILES).ok() { Ok(out) } else { Err(e) };
            }
        };
        // SAFETY: `find` came from FindFirstVolumeW and is closed only here.
        unsafe { FindVolumeClose(find) };
        result
    }

    /// The identity of the volume at its GUID path: opened as a folder, its serial, its device and its label. A
    /// volume with no stable serial is no volume ([`Probe::NoIdentity`]). Runs on the reader's thread: the mode keeps a
    /// removed disk's "no disk" dialog from waiting for a click.
    pub(super) fn identify(listed: &Listed) -> io::Result<Probe> {
        let mut old = 0;
        // SAFETY: `old` is a valid out-pointer for the previous mode; the new mode is a plain flag.
        unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, &mut old) };
        let mut lister = crate::dir::Lister::new();
        let dir = lister.open(&crate::names::units_of(listed.guid_path.as_bytes()))?;
        let device = lister.device(&dir);
        match lister.stable_volume(&dir)? {
            Some(volume) => Ok(Probe::Identified(Identity { volume, device, label: label(&listed.guid_path) })),
            None => Ok(Probe::NoIdentity),
        }
    }

    /// The mount points of the volume `guid` (its GUID path, with its trailing backslash).
    fn mount_points(guid: &[u16]) -> io::Result<Vec<MountPoint>> {
        let wide: Vec<u16> = guid.iter().copied().chain([0]).collect();
        let mut buf = vec![0u16; 256];
        loop {
            let len = u32::try_from(buf.len()).map_err(io::Error::other)?;
            let mut needed = 0u32;
            // SAFETY: `wide` is NUL-terminated; `buf` is writable for `len`; `needed` is a valid out-pointer.
            if unsafe { GetVolumePathNamesForVolumeNameW(wide.as_ptr(), buf.as_mut_ptr(), len, &mut needed) } != 0 {
                break;
            }
            let e = io::Error::last_os_error();
            if e.raw_os_error() != i32::try_from(ERROR_MORE_DATA).ok() {
                return Err(e);
            }
            buf.resize(usize::try_from(needed).map_err(io::Error::other)?.max(buf.len() * 2), 0);
        }
        // A list of NUL-terminated strings, ended by an empty one.
        Ok(buf
            .split(|&u| u == 0)
            .take_while(|s| !s.is_empty())
            .filter_map(|s| PathRules::Windows.parse_bytes(Name::from_wide(s).as_bytes()))
            .map(MountPoint::whole)
            .collect())
    }

    /// The label of the volume `guid`, cleaned, `None` when it has none or it can't be read.
    fn label(guid: &str) -> Option<String> {
        let wide: Vec<u16> = guid.encode_utf16().chain([0]).collect();
        let mut label = vec![0u16; 261];
        let len = u32::try_from(label.len()).unwrap_or(0);
        // SAFETY: `wide` is NUL-terminated; `label` is writable for `len`; the null pointers are optional outputs.
        let ok = unsafe {
            GetVolumeInformationW(
                wide.as_ptr(),
                label.as_mut_ptr(),
                len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            )
        };
        if ok == 0 {
            return None;
        }
        let text = String::from_utf16_lossy(&label.into_iter().take_while(|&u| u != 0).collect::<Vec<_>>());
        let cleaned = display_label(&text);
        (!cleaned.is_empty()).then_some(cleaned)
    }
}

/// Linux: the mounts of `/proc/self/mountinfo`, each with the place on its file system it shows (the root field: a bind
/// mount of a subfolder shows that subfolder). Two mounts of one file system are merged by its identity
/// ([`MountTable::new`]). The identity is the file system's UUID (or the ext `f_fsid`) read from a folder on the mount, and
/// its label from udev's database.
#[cfg(target_os = "linux")]
mod linux {
    use std::io;
    use std::path::Path;

    use pg_model::rules::PathRules;

    use super::Probe;
    use super::points::{Identity, Listed, packed_from_dev, parse_mountinfo, udev_label};

    /// The file systems a block device backs: the ones whose mounts have a UUID a volume's identity can be read from.
    const BLOCK_FSTYPES: [&str; 15] = [
        "ext2", "ext3", "ext4", "xfs", "btrfs", "vfat", "exfat", "ntfs", "ntfs3", "f2fs", "jfs", "reiserfs", "hfsplus",
        "udf", "iso9660",
    ];

    /// Where udev keeps its database of devices (one file per device, named by its `major:minor`).
    const UDEV_DATA: &str = "/run/udev/data";

    pub(super) fn listed() -> io::Result<Vec<Listed>> {
        Ok(parse_mountinfo(&std::fs::read("/proc/self/mountinfo")?))
    }

    /// The identity of a mount: its point read as the lister opens it, which must be on the mount's own device (a mount
    /// another mount covers is not attributed), on a block-backed file system, with a stable identity.
    pub(super) fn identify(listed: &Listed) -> io::Result<Probe> {
        let rules = PathRules::Posix;
        let Some(first) = listed.points.first() else { return Ok(Probe::NoIdentity) };
        let mut bytes = rules.join(&first.at);
        if bytes.len() > 1 && bytes.last() == Some(&rules.sep_byte()) {
            bytes.pop();
        }
        let units = crate::names::units_of(&bytes);
        if pseudo(&units) {
            return Ok(Probe::Skipped);
        }
        if !BLOCK_FSTYPES.contains(&listed.fstype.as_str()) {
            return Ok(Probe::NoIdentity);
        }
        let mut lister = crate::dir::Lister::new();
        let dir = lister.open(&units)?;
        let device = lister.device(&dir).map(packed_from_dev);
        if listed.device.is_some() && device != listed.device {
            return Ok(Probe::NoIdentity);
        }
        match lister.stable_volume(&dir)? {
            Some(volume) => {
                let label = device.and_then(|d| udev_label(Path::new(UDEV_DATA), d));
                Ok(Probe::Identified(Identity { volume, device, label }))
            }
            None => Ok(Probe::NoIdentity),
        }
    }

    /// Whether the mount at `units` is a pseudo file system (the kernel's own entries, not files).
    fn pseudo(units: &[crate::native::Unit]) -> bool {
        crate::dir::fs_type(units).is_ok_and(|t| matches!(crate::dir::fs_kind(t), Some(crate::dir::FsKind::Pseudo(_))))
    }
}

/// Elsewhere there is no table to read.
#[cfg(not(any(windows, target_os = "linux")))]
mod unsupported {
    use std::io;

    use super::Probe;
    use super::points::Listed;

    pub(super) fn listed() -> io::Result<Vec<Listed>> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "not supported on this platform"))
    }

    pub(super) fn identify(_listed: &Listed) -> io::Result<Probe> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "not supported on this platform"))
    }
}

#[cfg(test)]
mod tests {
    use super::points::parse_mountinfo;
    use super::*;

    fn path(rules: PathRules, text: &str) -> RulePath {
        rules.parse(text).expect("a path")
    }

    fn mount(volume: u64, points: &[&str]) -> Mount {
        Mount {
            volume,
            label: format!("v{volume}"),
            guid_path: String::new(),
            points: points.iter().map(|p| MountPoint::whole(path(PathRules::Windows, p))).collect(),
        }
    }

    #[test]
    fn a_path_is_on_the_deepest_mount_it_is_under_and_comes_back_at_the_first_point() {
        let w = PathRules::Windows;
        let table = MountTable::new(w, vec![mount(1, &[r"C:\mnt\d", "D:"]), mount(2, &["C:"]), mount(3, &[])]);
        assert_eq!(table.mounts().len(), 2, "a volume with no mount point is not mounted");
        let loc = table.locate(&path(w, r"c:\MNT\d\photos\2019")).unwrap();
        assert_eq!((loc.volume(), w.join(loc.place())), (1, br"\photos\2019".to_vec()));
        assert_eq!(table.locate(&path(w, r"C:\mnt")).map(|l| l.volume()), Some(2));
        assert_eq!(table.locate(&path(w, r"E:\x")), None, "no mounted volume holds it");
        // The drive is volume 1's first point, so its paths are made with it.
        assert_eq!(table.full(&loc).map(|p| w.join(&p)), Some(br"D:\photos\2019".to_vec()));
        assert_eq!(table.show(&loc), r"D:\photos\2019");
        let offline = Location::new(3, loc.parts().to_vec());
        assert_eq!(table.full(&offline), None, "offline");
        assert_eq!(table.show(&offline), r"[0000000000000003]\photos\2019");
        assert_eq!(table.full(&Location::volume_root(2)).map(|p| w.join(&p)), Some(br"C:\".to_vec()));
        assert_eq!(
            (table.volume_name(1), table.volume_name(2), table.volume_name(3)),
            ("D:".to_string(), "C:".to_string(), "[0000000000000003]".to_string()),
            "a volume is named where it is mounted first, an offline one by its serial"
        );
    }

    #[test]
    fn two_mounts_of_one_volume_are_one_volume_with_both_points() {
        let w = PathRules::Windows;
        let table = MountTable::new(w, vec![mount(1, &[r"C:\mnt\d"]), mount(2, &["C:"]), mount(1, &["D:"])]);
        assert_eq!(table.mounts().len(), 2);
        let points: Vec<Vec<u8>> = table.mount_of(1).unwrap().points.iter().map(|p| w.join(&p.at)).collect();
        assert_eq!(points, [br"D:\".to_vec(), br"C:\mnt\d".to_vec()], "the drive first");
    }

    /// A bind mount of a subfolder shows that subfolder: a path under it is that subfolder's, and a place under the
    /// subfolder is made through the whole volume's mount when there is one, else through the bind mount.
    #[test]
    fn a_bind_mount_shows_its_subfolder() {
        let p = PathRules::Posix;
        let bind = |at: &str, shows: &str| MountPoint { at: path(p, at), shows: path(p, shows) };
        let whole = MountTable::new(
            p,
            vec![
                Mount { volume: 1, label: String::new(), guid_path: String::new(), points: vec![bind("/", "/")] },
                Mount {
                    volume: 2,
                    label: String::new(),
                    guid_path: String::new(),
                    points: vec![bind("/srv/photos", "/data/photos"), bind("/mnt/x", "/")],
                },
            ],
        );
        let loc = whole.locate(&path(p, "/srv/photos/2019")).unwrap();
        assert_eq!((loc.volume(), p.join(loc.place())), (2, b"/data/photos/2019".to_vec()));
        assert_eq!(whole.full(&loc).map(|q| p.join(&q)), Some(b"/mnt/x/data/photos/2019".to_vec()));
        assert_eq!(whole.locate(&path(p, "/home/a")).map(|l| l.volume()), Some(1));

        let only_bind = MountTable::new(
            p,
            vec![Mount {
                volume: 2,
                label: String::new(),
                guid_path: String::new(),
                points: vec![bind("/srv/photos", "/data/photos")],
            }],
        );
        assert_eq!(only_bind.full(&loc).map(|q| p.join(&q)), Some(b"/srv/photos/2019".to_vec()));
        let other = Location::new(2, vec![Name::from("data"), Name::from("other")]);
        assert_eq!(only_bind.full(&other), None, "no mount shows it");
    }

    #[test]
    fn mountinfo_gives_each_point_with_the_place_it_shows() {
        let text = b"22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n\
                     36 22 8:2 /data/photos /srv/my\\040photos rw - ext4 /dev/sdb1 rw\n\
                     bad line\n";
        let p = PathRules::Posix;
        let listed = parse_mountinfo(text);
        let points: Vec<(Vec<u8>, Vec<u8>)> =
            listed.iter().flat_map(|l| &l.points).map(|m| (p.join(&m.at), p.join(&m.shows))).collect();
        assert_eq!(
            points,
            [(b"/".to_vec(), b"/".to_vec()), (b"/srv/my photos".to_vec(), b"/data/photos".to_vec())],
            "the octal escape read back, the bad line left out"
        );
    }

    #[test]
    fn mountinfo_reads_points_past_any_number_of_optional_fields() {
        let text = b"31 26 0:23 / /y rw - nfs4 host:/export rw\n\
                     30 26 0:22 / /x rw shared:1 master:2 propagate_from:3 unbindable - ext4 /dev/sda1 rw\n\
                     40 26 0:24 / /- rw - tmpfs tmpfs rw\n\
                     41 26 0:25 /a\\040b /c\\040d rw shared:4 - cifs //host/share\\040-\\040x rw\n";
        let p = PathRules::Posix;
        let points: Vec<(Vec<u8>, Vec<u8>)> =
            parse_mountinfo(text).iter().flat_map(|l| &l.points).map(|m| (p.join(&m.at), p.join(&m.shows))).collect();
        assert_eq!(
            points,
            [
                (b"/y".to_vec(), b"/".to_vec()),
                (b"/x".to_vec(), b"/".to_vec()),
                (b"/-".to_vec(), b"/".to_vec()),
                (b"/c d".to_vec(), b"/a b".to_vec()),
            ],
            "zero, one and four optional fields, a point named '-', and a separator-like token in the source"
        );
    }

    /// The system's table and a scan agree on the folder the test runs in. Where the folder's volume has a stable identity,
    /// the table locates the folder on that volume, and gives its folder back as it is. Where it has none (a fuse or
    /// network mount, a container's overlay), the volume is refused, and the table locates the folder nowhere: it is not
    /// placed on the volume above it.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn the_system_table_and_a_scan_agree_on_the_folder_the_test_runs_in() {
        let rules = crate::native::PATH_RULES;
        let here = crate::names::normalize_path(&std::env::current_dir().unwrap()).unwrap();
        let table = read_system().unwrap();
        let mut lister = crate::dir::Lister::new();
        let dir = lister.open(&crate::names::units_of(&rules.join(&here))).unwrap();
        match lister.stable_volume(&dir).unwrap() {
            Some(volume) => {
                let loc = table.locate(&here).expect("an identified folder is on a mounted volume");
                assert_eq!(loc.volume(), volume, "the identity a scan reads");
                let back = table.full(&loc).unwrap();
                assert!(rules.same(&back, &here), "{} is not {}", rules.display(&back), rules.display(&here));
            }
            None => assert_eq!(table.locate(&here), None, "a folder on a volume with no identity is located nowhere"),
        }
    }

    #[test]
    fn a_refused_mount_locates_nothing_under_it_and_the_volume_above_is_not_its_place() {
        let p = PathRules::Posix;
        let root = MountPoint::whole(p.parse("/").unwrap());
        let root_mount = Mount { volume: 1, label: String::new(), guid_path: String::new(), points: vec![root] };
        let table =
            MountTable::new(p, vec![root_mount]).with_refused(vec![(p.parse("/work").unwrap(), Refusal::NoIdentity)]);
        assert_eq!(table.locate(&p.parse("/home/a").unwrap()).map(|l| l.volume()), Some(1));
        assert_eq!(table.locate(&p.parse("/work/photos").unwrap()), None, "under a refused mount: nowhere");
        assert_eq!(table.locate(&p.parse("/work").unwrap()), None, "the refused mount point itself");
    }

    #[test]
    fn an_unready_mount_locates_nothing_under_it_either() {
        let p = PathRules::Posix;
        let root = MountPoint::whole(p.parse("/").unwrap());
        let root_mount = Mount { volume: 1, label: String::new(), guid_path: String::new(), points: vec![root] };
        let unready = Unready { guid_path: String::new(), points: vec![p.parse("/mnt/new").unwrap()] };
        let table = MountTable::new(p, vec![root_mount]).with_unready(vec![unready]);
        assert_eq!(table.locate(&p.parse("/mnt/new/a").unwrap()), None, "not yet read: not the volume above");
        assert_eq!(table.locate(&p.parse("/home/a").unwrap()).map(|l| l.volume()), Some(1));
    }

    #[test]
    fn a_holder_shows_its_new_table_and_each_replacement_counts() {
        let (mounts, writer) = Mounts::with_writer(MountTable::new(PathRules::Windows, vec![mount(1, &["D:"])]));
        assert!(mounts.table().mount_of(1).is_some());
        let before = mounts.generation();
        let replaced = writer.set(MountTable::empty(PathRules::Windows));
        assert!(mounts.table().mount_of(1).is_none(), "the drive was taken away");
        assert_eq!(mounts.generation(), before + 1, "the replacement is counted once");
        assert!(replaced.differs && replaced.visible);
        assert_eq!(replaced.old.mount_of(1).map(|m| m.volume), Some(1), "the old table is returned");
    }

    #[test]
    fn a_replacement_that_changes_nothing_is_not_counted_and_one_that_changes_only_refusals_is_not_visible() {
        let (mounts, writer) = Mounts::with_writer(MountTable::new(PathRules::Windows, vec![mount(1, &["D:"])]));
        let same = writer.set(MountTable::new(PathRules::Windows, vec![mount(1, &["D:"])]));
        assert!(!same.differs && !same.visible);
        assert_eq!(mounts.generation(), 0, "an identical table is not a replacement");

        let refused = MountTable::new(PathRules::Windows, vec![mount(1, &["D:"])])
            .with_refused(vec![(path(PathRules::Windows, r"E:\x"), Refusal::Shared)]);
        let change = writer.set(refused);
        assert!(change.differs, "the refused mount is a difference");
        assert!(!change.visible, "a refused-only change does not reach the consumers");
        assert_eq!(mounts.generation(), 1);
    }

    #[test]
    fn a_fixed_holder_has_no_writer_and_an_unread_table_is_not_known() {
        let fixed = Mounts::fixed(MountTable::empty(PathRules::Windows));
        assert!(fixed.table().known(), "a table made by a test is known");
        assert!(!MountTable::unknown(PathRules::Windows).known(), "no read yet: not known");
        assert_eq!(fixed.generation(), 0, "nothing has replaced the table");
    }

    #[test]
    fn equal_mounts_listed_in_another_order_are_equal_tables() {
        let a = MountTable::new(PathRules::Windows, vec![mount(1, &["D:"]), mount(2, &["E:"])]).with_refused(vec![
            (path(PathRules::Windows, r"F:\x"), Refusal::NoIdentity),
            (path(PathRules::Windows, r"G:\y"), Refusal::Shared),
        ]);
        let b = MountTable::new(PathRules::Windows, vec![mount(2, &["E:"]), mount(1, &["D:"])]).with_refused(vec![
            (path(PathRules::Windows, r"G:\y"), Refusal::Shared),
            (path(PathRules::Windows, r"F:\x"), Refusal::NoIdentity),
        ]);
        assert_eq!(a, b, "order-independent");
        let c = b.clone().with_refused(vec![]);
        assert_ne!(a, c, "equality covers the refusals");
    }

    #[test]
    fn a_name_on_an_offline_volume_is_shown_in_place_of_its_serial() {
        let w = PathRules::Windows;
        let table = MountTable::empty(w).with_overlay(&BTreeSet::new(), &BTreeMap::from([(3, "F:".to_string())]));
        let offline = Location::new(3, vec![Name::from("photos")]);
        assert_eq!(table.show(&offline), r"[F:]\photos", "the drive is named");
        assert_eq!(table.volume_name(3), "F:");
        assert_eq!(table.status_of(3), Status::Offline);
    }

    #[test]
    fn an_overlaid_drive_name_cannot_fake_a_path() {
        let table = MountTable::empty(PathRules::Windows)
            .with_overlay(&BTreeSet::new(), &BTreeMap::from([(3, r"x]\C:\[evil".to_string())]));
        // `]` and `\` and `[` each become `_`: "x", two underscores, "C:", two underscores, "evil".
        assert_eq!(table.volume_name(3), "x__C:__evil");
    }

    #[test]
    fn a_refused_or_unready_mount_is_offline_not_online_and_affects_no_other_volume() {
        let w = PathRules::Windows;
        let table = MountTable::new(w, vec![mount(1, &["D:"])])
            .with_refused(vec![(path(w, r"E:\shared"), Refusal::Shared), (path(w, r"F:"), Refusal::Automount)])
            .with_unready(vec![Unready { guid_path: String::new(), points: vec![path(w, r"G:")] }]);
        assert_eq!(table.status_of(1), Status::Online, "another mount's refusal does not touch it");
        assert_eq!(table.status_of(2), Status::Offline, "a volume with no mount is not made unavailable by refusals");
        assert_eq!(table.locate(&path(w, r"E:\shared\x")), None, "a refused mount locates nothing");
        assert_eq!(table.locate(&path(w, r"G:\x")), None, "an unready mount locates nothing");
        assert_eq!(table.locate(&path(w, r"D:\x")).map(|l| l.volume()), Some(1));
    }

    #[test]
    fn reachability_gives_the_one_answer_for_each_state() {
        let w = PathRules::Windows;
        let table = MountTable::new(w, vec![mount(1, &["D:"])])
            .with_overlay(&BTreeSet::from([2]), &BTreeMap::from([(3, "F:".to_string())]));
        let at = |volume: u64| Location::new(volume, vec![Name::from("photos")]);
        assert_eq!(table.reachability(&at(1)), Reachability::Reachable);
        assert_eq!(table.reachability(&at(2)), Reachability::Unavailable("[0000000000000002]".into()));
        assert_eq!(table.reachability(&at(3)), Reachability::Offline("F:".into()), "named by its drive");
        let unknown = MountTable::unknown(w).with_overlay(&BTreeSet::new(), &BTreeMap::new());
        assert_eq!(unknown.reachability(&at(1)), Reachability::UnknownTable, "an unread table says so, not offline");
        assert_eq!(Reachability::Reachable.reason("x"), None);
        assert_eq!(
            Reachability::Offline("F:".into()).reason("F:\\p").as_deref(),
            Some("F:\\p: its drive isn't connected")
        );
        assert_eq!(
            Reachability::Unavailable("F:".into()).reason("F:\\p").as_deref(),
            Some("F:\\p: the drive is locked or unreadable")
        );
    }

    #[test]
    fn a_volume_the_records_name_with_no_readable_mount_is_unavailable() {
        let w = PathRules::Windows;
        let table = MountTable::new(w, vec![mount(1, &["D:"])]).with_overlay(&BTreeSet::from([1, 2]), &BTreeMap::new());
        assert_eq!(table.status_of(1), Status::Online, "a mounted volume is online, whatever the overlay says");
        assert_eq!(table.status_of(2), Status::Unavailable);
        assert_eq!(table.status_of(3), Status::Offline);
    }

    #[test]
    fn the_fingerprint_changes_with_the_mount_point_the_root_is_opened_through_and_not_with_others() {
        let w = PathRules::Windows;
        let root = Location::new(1, vec![Name::from("photos")]);
        let one = MountTable::new(w, vec![mount(1, &["D:"])]);
        let fp = one.fingerprint(&root);
        assert_eq!(fp, one.fingerprint(&root), "the same table gives the same fingerprint");
        assert!(one.fingerprint(&Location::new(9, vec![])).guid().is_empty(), "total: an unknown volume");
        let elsewhere = MountTable::new(w, vec![mount(1, &["D:", "E:"])]);
        assert_ne!(fp, elsewhere.fingerprint(&root), "an added letter shows the root's place, so the set changed");
        let gone = MountTable::new(w, vec![mount(1, &["E:"])]);
        assert_ne!(fp, gone.fingerprint(&root), "the mount point the root opened through changed");
        let offline = MountTable::empty(w);
        assert_eq!(offline.fingerprint(&root).point, None, "an offline volume has no point");
    }

    #[test]
    fn a_root_still_holds_when_a_letter_is_added_before_or_after_its_own() {
        let w = PathRules::Windows;
        let root = Location::new(1, vec![Name::from("photos")]);
        let own = MountTable::new(w, vec![mount(1, &["E:"])]).fingerprint(&root);
        let before = MountTable::new(w, vec![mount(1, &["D:", "E:"])]).fingerprint(&root);
        let after = MountTable::new(w, vec![mount(1, &["E:", "F:"])]).fingerprint(&root);
        assert!(own.still(&own), "a root is still where it was");
        assert!(own.still(&before), "a letter that sorts before the root's own changes nothing it opens through");
        assert!(own.still(&after), "a letter that sorts after the root's own changes nothing either");
        let gone = MountTable::new(w, vec![mount(1, &["F:"])]).fingerprint(&root);
        assert!(!own.still(&gone), "its own letter gone: the root is opened another way now");
        let offline = MountTable::empty(w).fingerprint(&root);
        assert!(!own.still(&offline), "an online root is not still where it was while its volume is offline");
        assert!(!offline.still(&own), "an offline root is not still offline once its volume is back");
        assert!(offline.still(&MountTable::empty(w).fingerprint(&root)), "offline and offline: the same answer");
    }

    #[test]
    fn a_fingerprint_is_unaffected_by_a_point_that_does_not_show_the_root() {
        let p = PathRules::Posix;
        let bind = |at: &str, shows: &str| MountPoint { at: path(p, at), shows: path(p, shows) };
        let root = Location::new(1, vec![Name::from("data"), Name::from("photos")]);
        let base = MountTable::new(
            p,
            vec![Mount {
                volume: 1,
                label: String::new(),
                guid_path: String::new(),
                points: vec![bind("/srv", "/data")],
            }],
        );
        let with_other = MountTable::new(
            p,
            vec![Mount {
                volume: 1,
                label: String::new(),
                guid_path: String::new(),
                points: vec![bind("/srv", "/data"), bind("/other", "/elsewhere")],
            }],
        );
        assert_eq!(
            base.fingerprint(&root),
            with_other.fingerprint(&root),
            "a point that shows another part changes nothing"
        );
    }

    #[test]
    fn the_display_of_a_label_is_cleaned_before_the_table_holds_it() {
        assert_eq!(display_label("safe\u{202E}name"), "safename");
    }
}
