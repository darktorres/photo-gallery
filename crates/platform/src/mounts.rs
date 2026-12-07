//! Where each volume is mounted now: the mount table. The catalog stores no drive letter
//! (`docs/plans/NTFS_MFT_SCAN_PLAN.md`, Catalog, "Paths relative to their volume"): a folder is a location, its volume and
//! its place on the volume, and a volume keeps its identity (its stable serial, [`crate::dir::Lister::stable_volume`])
//! under whatever letter it is given. The table turns the one into the other at the edges: the location of a path the
//! user gives ([`MountTable::locate`]), and the path the system opens for a location ([`MountTable::full`]). A volume in
//! no mount is offline. A mount whose volume has no stable identity, or shares one with another device, is refused: the
//! table keeps its points, so a folder under them is located nowhere, rather than on the volume above it (the owner's
//! decision of 2026-12-03). This is also the mounted-volumes listing of `docs/plans/MOUNT_POINTS_PLAN.md` (work package 7).
//!
//! A table is a value: the system's ([`read_system`], read at start and again when a device comes or goes), or one a test
//! makes ([`MountTable::new`]). [`Mounts`] holds the table the app reads, and [`MountsWriter`] is the only way to replace
//! it when the drives change, so every reader sees the new one.

#![cfg_attr(windows, expect(unsafe_code, reason = "FFI: the Windows volume enumeration calls"))]

use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use pg_model::location::{Location, ShowLocation};
use pg_model::name::Name;
use pg_model::rules::{Path as RulePath, PathRules};

mod points;

use points::Listed;
pub use points::MountPoint;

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

/// The mounted volumes, each once, with the rules their mount points are written under. A volume that is in none of them
/// is offline. The refused mount points are kept apart: a folder under one has no volume to be located on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountTable {
    rules: PathRules,
    mounts: Vec<Mount>,
    refused: Vec<RulePath>,
    /// Whether the table was read (or made by a test): `false` for [`MountTable::unknown`], which is no read yet.
    known: bool,
}

impl MountTable {
    /// A table with no volume mounted, under `rules`: a read that found nothing mounted, or a test's known drives.
    pub fn empty(rules: PathRules) -> MountTable {
        MountTable { rules, mounts: Vec::new(), refused: Vec::new(), known: true }
    }

    /// The table before any read has succeeded, under `rules`: no volume is known to be mounted, and the table says so
    /// ([`MountTable::known`] is `false`). The app's fallback when the system's table can't be read, and a headless
    /// run's default: the catalog's full paths are not placed by a table that is not known.
    pub fn unknown(rules: PathRules) -> MountTable {
        MountTable { rules, mounts: Vec::new(), refused: Vec::new(), known: false }
    }

    /// Whether the table was read, or made by a test: `false` for [`MountTable::unknown`].
    pub fn known(&self) -> bool {
        self.known
    }

    /// The table with `refused` mount points added: the mounts whose volume has no stable identity, or shares one with
    /// another device. A folder under one of them is located nowhere.
    #[must_use]
    pub fn with_refused(mut self, refused: Vec<RulePath>) -> MountTable {
        self.refused = refused;
        self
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
        MountTable { rules, mounts: merged, refused: Vec::new(), known: true }
    }

    /// The rules the mount points, and the paths the table makes, are written under.
    pub fn rules(&self) -> PathRules {
        self.rules
    }

    /// The mounted volumes.
    pub fn mounts(&self) -> &[Mount] {
        &self.mounts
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

    /// The location of the full path `path`: the volume and place of the deepest mount point the path is under (so a
    /// folder mounted inside another volume is its own volume's), the place being what that point shows followed by the
    /// rest of the path. `None` when no mounted volume holds it, or when the deepest mount point is a refused one: a
    /// volume with no stable identity is refused, so a folder under it is not placed on the volume above it.
    pub fn locate(&self, path: &RulePath) -> Option<Location> {
        let rules = self.rules;
        // (the volume, where it is mounted, what it shows there): a refused mount has no volume and shows nothing.
        let identified =
            self.mounts.iter().flat_map(|m| m.points.iter().map(move |p| (Some(m.volume), &p.at, Some(&p.shows))));
        let refused = self.refused.iter().map(|at| (None, at, None));
        let (volume, at, shows) = identified
            .chain(refused)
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

    /// The name a volume is shown by (a tree row's volumes): where it is mounted first, its drive (`D:`) or its folder
    /// (`/mnt/photos`); its serial in hex while it is offline, as [`PathRules::display_location`] shows it.
    pub fn volume_name(&self, volume: u64) -> String {
        match self.mount_of(volume).and_then(|m| m.points.first()) {
            Some(point) if point.at.parts.is_empty() => {
                let anchor = self.rules.display(&point.at);
                anchor.trim_end_matches(char::from(self.rules.sep_byte())).to_string()
            }
            Some(point) => self.rules.display(&point.at),
            None => format!("[{volume:016x}]"),
        }
    }
}

/// A location is shown at the path it is mounted at now; an offline one by its volume's serial and its place
/// ([`PathRules::display_location`]).
impl ShowLocation for MountTable {
    fn show(&self, loc: &Location) -> String {
        self.full(loc).map_or_else(|| self.rules.display_location(loc), |path| self.rules.display(&path))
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
    /// Counts the replacements. The writer bumps it after each swap, with `Release`; a reader loads it with `Acquire`
    /// before it takes the table, so it never holds a generation older than the table it then reads.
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

    /// The app's holder of the system's table, read now (see [`read_or_unknown`]), and its writer.
    pub fn open_system() -> (Arc<Mounts>, MountsWriter) {
        Mounts::with_writer(read_or_unknown())
    }

    /// The table now.
    pub fn table(&self) -> Arc<MountTable> {
        self.table.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// The number of replacements of the table so far: it changes whenever the table does.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }
}

/// The one way to replace a [`Mounts`] table: [`MountsWriter::set`] with a table of its own, or [`MountsWriter::refresh`]
/// with the system's, read again (a device came or went).
#[derive(Debug)]
pub struct MountsWriter {
    mounts: Arc<Mounts>,
}

impl MountsWriter {
    /// The table is `table` from now on.
    pub fn set(&self, table: MountTable) {
        let old = {
            let mut current = self.mounts.table.write().unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::replace(&mut *current, Arc::new(table))
        };
        // The replacements' generation is bumped after the swap, so a reader that sees it sees the table it counts.
        self.mounts.generation.fetch_add(1, Ordering::Release);
        drop(old);
    }

    /// The system's table read again. A failed read keeps the table as it was, and says why.
    pub fn refresh(&self) {
        match read_system() {
            Ok(table) => self.set(table),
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

/// The system's mounted volumes, each with the stable identity a scan reads from a folder on it. A mount whose identity
/// can't be read (a file system without file IDs, a drive not ready, a mount point that is a file) or is not stable (a
/// Linux file system with no UUID: no root can be on it) is left out, as are the pseudo file systems (`/proc`, `/sys`).
pub fn read_system() -> io::Result<MountTable> {
    let rules = crate::native::PATH_RULES;
    let mut lister = crate::dir::Lister::new();
    // Each identified mount, with the device it is on, and the mount points of the refused ones.
    let mut found: Vec<(Option<u64>, Mount)> = Vec::new();
    let mut refused: Vec<RulePath> = Vec::new();
    for Listed { guid_path, label, points } in listed()? {
        let Some(first) = points.first() else { continue };
        // The point as the lister opens a folder: without a trailing separator (`D:` for `D:\`, which it adds back),
        // except the POSIX root, which is only its separator.
        let mut bytes = rules.join(&first.at);
        if bytes.len() > 1 && bytes.last() == Some(&rules.sep_byte()) {
            bytes.pop();
        }
        let units = crate::names::units_of(&bytes);
        if pseudo(&units) {
            continue;
        }
        let identity = lister.open(&units).and_then(|dir| Ok((lister.device(&dir), lister.stable_volume(&dir)?)));
        match identity {
            Ok((device, Some(volume))) => found.push((device, Mount { volume, label, guid_path, points })),
            Ok((_, None)) => {
                tracing::trace!(point = %rules.display(&first.at), "mounts.no_stable_identity");
                refused.extend(points.into_iter().map(|p| p.at));
            }
            Err(e) => {
                tracing::trace!(point = %rules.display(&first.at), error = %e, "mounts.identity_unreadable");
                refused.extend(points.into_iter().map(|p| p.at));
            }
        }
    }
    // Two devices with one identity (a clone of a disk) are refused, both of them, so the table does not depend on the
    // order the system lists them in. The mounts of one device (a bind mount) are one volume, merged by the table.
    let mut mounts = Vec::new();
    for (device, mount) in &found {
        let shared = found.iter().any(|(other, m)| m.volume == mount.volume && other != device);
        if shared {
            tracing::trace!(volume = mount.volume, "mounts.shared_identity");
            refused.extend(mount.points.iter().map(|p| p.at.clone()));
        } else {
            mounts.push(mount.clone());
        }
    }
    Ok(MountTable::new(rules, mounts).with_refused(refused))
}

/// Whether the mount at `units` is a pseudo file system (Linux: the kernel's own entries, not files).
#[cfg(target_os = "linux")]
fn pseudo(units: &[crate::native::Unit]) -> bool {
    crate::dir::fs_type(units).is_ok_and(|t| matches!(crate::dir::fs_kind(t), Some(crate::dir::FsKind::Pseudo(_))))
}

/// Elsewhere every mount the system lists is a volume.
#[cfg(not(target_os = "linux"))]
fn pseudo(_units: &[crate::native::Unit]) -> bool {
    false
}

#[cfg(windows)]
use self::windows::listed;

#[cfg(target_os = "linux")]
use self::linux::listed;

#[cfg(not(any(windows, target_os = "linux")))]
use self::unsupported::listed;

/// Windows: every volume (`FindFirstVolumeW`), its mount points (`GetVolumePathNamesForVolumeNameW`), each showing the
/// whole volume, and its label (`GetVolumeInformationW`).
#[cfg(windows)]
mod windows {
    use std::io;

    use pg_model::name::Name;
    use pg_model::rules::PathRules;
    use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        FindFirstVolumeW, FindNextVolumeW, FindVolumeClose, GetVolumeInformationW, GetVolumePathNamesForVolumeNameW,
    };

    use super::points::{Listed, MountPoint};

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
            out.push(Listed { guid_path: String::from_utf16_lossy(&guid), label: label(&guid), points });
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

    /// The label of the volume `guid`, empty when it has none or it can't be read.
    fn label(guid: &[u16]) -> String {
        let wide: Vec<u16> = guid.iter().copied().chain([0]).collect();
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
            return String::new();
        }
        String::from_utf16_lossy(&label.into_iter().take_while(|&u| u != 0).collect::<Vec<_>>())
    }
}

/// Linux: the mounts of `/proc/self/mountinfo`, each with the place on its file system it shows (the root field: a bind
/// mount of a subfolder shows that subfolder). Two mounts of one file system are merged by its identity
/// ([`MountTable::new`]). No GUID path and no label.
#[cfg(target_os = "linux")]
mod linux {
    use std::io;

    use super::points::{Listed, parse_mountinfo};

    pub(super) fn listed() -> io::Result<Vec<Listed>> {
        Ok(parse_mountinfo(&std::fs::read("/proc/self/mountinfo")?))
    }
}

/// Elsewhere there is no table to read.
#[cfg(not(any(windows, target_os = "linux")))]
mod unsupported {
    use std::io;

    use super::points::Listed;

    pub(super) fn listed() -> io::Result<Vec<Listed>> {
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
        let table = MountTable::new(p, vec![root_mount]).with_refused(vec![p.parse("/work").unwrap()]);
        assert_eq!(table.locate(&p.parse("/home/a").unwrap()).map(|l| l.volume()), Some(1));
        assert_eq!(table.locate(&p.parse("/work/photos").unwrap()), None, "under a refused mount: nowhere");
        assert_eq!(table.locate(&p.parse("/work").unwrap()), None, "the refused mount point itself");
    }

    #[test]
    fn a_holder_shows_its_new_table_and_each_replacement_counts() {
        let (mounts, writer) = Mounts::with_writer(MountTable::new(PathRules::Windows, vec![mount(1, &["D:"])]));
        assert!(mounts.table().mount_of(1).is_some());
        let before = mounts.generation();
        writer.set(MountTable::empty(PathRules::Windows));
        assert!(mounts.table().mount_of(1).is_none(), "the drive was taken away");
        assert_eq!(mounts.generation(), before + 1, "the replacement is counted once");
    }

    #[test]
    fn a_fixed_holder_has_no_writer_and_an_unread_table_is_not_known() {
        let fixed = Mounts::fixed(MountTable::empty(PathRules::Windows));
        assert!(fixed.table().known(), "a table made by a test is known");
        assert!(!MountTable::unknown(PathRules::Windows).known(), "no read yet: not known");
        assert_eq!(fixed.generation(), 0, "nothing has replaced the table");
    }
}
