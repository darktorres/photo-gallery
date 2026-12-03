//! Where each volume is mounted now: the mount table. The catalog stores no drive letter
//! (`docs/plans/NTFS_MFT_SCAN_PLAN.md`, Catalog, "Paths relative to their volume"): a folder is its volume and its place
//! on it, and a volume keeps its identity (its serial, as [`crate::dir::Lister::folder_volume`] reads it from a folder on
//! it) under whatever letter it is given. The table turns the one into the other: the volume and place of a path the user
//! gives ([`MountTable::locate`]), and the path the system opens for a place on a volume ([`MountTable::full`]). A volume
//! in no mount is offline.
//!
//! A table is a value: the system's ([`read_system`], read at start and again when a device comes or goes), or one a test
//! makes ([`MountTable::new`]). [`Mounts`] holds the table a catalog reads, and is changed in place when the drives
//! change, so every reader sees the new one.

#![cfg_attr(windows, expect(unsafe_code, reason = "FFI: the Windows volume enumeration calls"))]

use std::io;
use std::sync::{Arc, OnceLock, RwLock};

use pg_model::name::Name;
use pg_model::rules::{Path as RulePath, PathRules};

/// One volume, as it is mounted now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    /// The volume's serial: its identity, as a scan reads it from a folder on it.
    pub volume: u64,
    /// The volume's label (empty when it has none): what names it while it is offline.
    pub label: String,
    /// The system's name of the volume, whatever its letter (`\\?\Volume{GUID}\` on Windows; empty elsewhere).
    pub guid_path: String,
    /// Where it is mounted: a drive (`D:`, no parts) or a folder of another volume. The first is the one full paths are
    /// made with: [`MountTable::new`] puts the shortest first.
    pub points: Vec<RulePath>,
}

/// The mounted volumes. A volume that is in none of them is offline.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MountTable {
    mounts: Vec<Mount>,
}

impl MountTable {
    /// The table of `mounts`. Each mount's points are put in order, the fewest parts first (a drive before a folder mount),
    /// then by their bytes, so a volume's full paths are made the same way whatever order the system listed them in. A
    /// mount with no point is dropped: it is not mounted.
    pub fn new(mounts: Vec<Mount>) -> MountTable {
        let mounts = mounts
            .into_iter()
            .filter(|m| !m.points.is_empty())
            .map(|mut m| {
                m.points.sort_by(|a, b| {
                    (a.parts.len(), a.anchor.as_bytes(), &a.parts).cmp(&(b.parts.len(), b.anchor.as_bytes(), &b.parts))
                });
                m
            })
            .collect();
        MountTable { mounts }
    }

    /// The mounted volumes.
    pub fn mounts(&self) -> &[Mount] {
        &self.mounts
    }

    /// The mount of `volume`, if it is mounted.
    pub fn mount_of(&self, volume: u64) -> Option<&Mount> {
        self.mounts.iter().find(|m| m.volume == volume)
    }

    /// The volume `path` is on and its place on it (a path with no anchor), under `rules`: the deepest mount point the path
    /// is under, so a folder mounted inside another volume is its own volume's. `None` when no mounted volume holds it.
    pub fn locate(&self, rules: PathRules, path: &RulePath) -> Option<(u64, RulePath)> {
        let (volume, point) = self
            .mounts
            .iter()
            .flat_map(|m| m.points.iter().map(move |p| (m.volume, p)))
            .filter(|(_, p)| rules.is_under(path, p))
            .max_by_key(|(_, p)| p.parts.len())?;
        let parts = path.parts.get(point.parts.len()..).unwrap_or_default().to_vec();
        Some((volume, RulePath { anchor: Name::from_raw(b""), parts }))
    }

    /// The path the system opens for the place `place` (a path with no anchor) on `volume`, at the volume's first mount
    /// point. `None` when the volume is offline.
    pub fn full(&self, volume: u64, place: &RulePath) -> Option<RulePath> {
        let point = self.mount_of(volume)?.points.first()?;
        Some(RulePath {
            anchor: point.anchor.clone(),
            parts: point.parts.iter().chain(&place.parts).cloned().collect(),
        })
    }
}

/// The table a catalog reads: the system's ([`Mounts::system`]), or one a test holds. Changed in place ([`Mounts::set`]),
/// so every connection that reads it sees the drives as they are now.
#[derive(Debug, Default)]
pub struct Mounts {
    table: RwLock<Arc<MountTable>>,
}

impl Mounts {
    /// A holder of `table`, which only [`Mounts::set`] changes: a test's drives.
    pub fn fixed(table: MountTable) -> Arc<Mounts> {
        Arc::new(Mounts { table: RwLock::new(Arc::new(table)) })
    }

    /// The process's holder of the system's table, read when it is first asked for. A table that can't be read is
    /// empty (every volume offline) and says why; the next [`Mounts::refresh`] reads it again.
    pub fn system() -> Arc<Mounts> {
        static SYSTEM: OnceLock<Arc<Mounts>> = OnceLock::new();
        SYSTEM
            .get_or_init(|| {
                let mounts = Mounts::fixed(MountTable::default());
                mounts.refresh();
                mounts
            })
            .clone()
    }

    /// The table now.
    pub fn table(&self) -> Arc<MountTable> {
        self.table.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// The table is `table` from now on.
    pub fn set(&self, table: MountTable) {
        *self.table.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(table);
    }

    /// The system's table read again (a device came or went). A failed read keeps the table as it was, and says why.
    pub fn refresh(&self) {
        match read_system() {
            Ok(table) => self.set(table),
            Err(e) => crate::diag::failure("mounts_unreadable", &e.to_string()),
        }
    }
}

/// The system's mounted volumes, each with the serial a scan reads from a folder on it. A volume whose serial can't be
/// read (a file system without file IDs, a drive not ready) is left out: no catalog folder can be on it.
pub fn read_system() -> io::Result<MountTable> {
    let rules = crate::native::PATH_RULES;
    let mut lister = crate::dir::Lister::new();
    let mut mounts = Vec::new();
    for (guid_path, label, points) in volumes()? {
        let Some(first) = points.first() else { continue };
        // The point as the lister opens a folder: without a trailing separator (`D:` for `D:\`, which it adds back),
        // except the POSIX root, which is only its separator.
        let mut bytes = rules.join(first);
        if bytes.len() > 1 && bytes.last() == Some(&rules.sep_byte()) {
            bytes.pop();
        }
        let volume = match lister.open(&crate::names::units_of(&bytes)).and_then(|dir| lister.folder_volume(&dir)) {
            Ok(volume) => volume,
            Err(e) => {
                tracing::trace!(volume = %guid_path, error = %e, "mounts.serial_unreadable");
                continue;
            }
        };
        mounts.push(Mount { volume, label, guid_path, points });
    }
    Ok(MountTable::new(mounts))
}

#[cfg(windows)]
use self::windows::volumes;

#[cfg(target_os = "linux")]
use self::linux::volumes;

#[cfg(not(any(windows, target_os = "linux")))]
use self::unsupported::volumes;

/// Windows: every volume (`FindFirstVolumeW`), its mount points (`GetVolumePathNamesForVolumeNameW`) and its label
/// (`GetVolumeInformationW`).
#[cfg(windows)]
mod windows {
    use std::io;

    use pg_model::name::Name;
    use pg_model::rules::{Path as RulePath, PathRules};
    use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        FindFirstVolumeW, FindNextVolumeW, FindVolumeClose, GetVolumeInformationW, GetVolumePathNamesForVolumeNameW,
    };

    /// Each volume as `(GUID path, label, mount points)`.
    pub(super) fn volumes() -> io::Result<Vec<(String, String, Vec<RulePath>)>> {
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
            out.push((String::from_utf16_lossy(&guid), label(&guid), points));
            // SAFETY: `find` is the open search; `name` is writable for its length.
            if unsafe { FindNextVolumeW(find, name.as_mut_ptr(), len) } == 0 {
                let e = io::Error::last_os_error();
                break if e.raw_os_error() == Some(i32::try_from(ERROR_NO_MORE_FILES).unwrap_or(18)) {
                    Ok(out)
                } else {
                    Err(e)
                };
            }
        };
        // SAFETY: `find` came from FindFirstVolumeW and is closed only here.
        unsafe { FindVolumeClose(find) };
        result
    }

    /// The mount points of the volume `guid` (its GUID path, with its trailing backslash), as paths.
    fn mount_points(guid: &[u16]) -> io::Result<Vec<RulePath>> {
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
            if e.raw_os_error() != Some(i32::try_from(ERROR_MORE_DATA).unwrap_or(234)) {
                return Err(e);
            }
            buf.resize(usize::try_from(needed).map_err(io::Error::other)?.max(buf.len() * 2), 0);
        }
        // A list of NUL-terminated strings, ended by an empty one.
        Ok(buf
            .split(|&u| u == 0)
            .take_while(|s| !s.is_empty())
            .filter_map(|s| PathRules::Windows.parse_bytes(Name::from_wide(s).as_bytes()))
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

/// Linux: the mount points of `/proc/self/mountinfo`, each its own volume's (two mounts of one device are one volume,
/// as the serial says). No GUID path and no label.
#[cfg(target_os = "linux")]
mod linux {
    use std::io;

    use pg_model::rules::{Path as RulePath, PathRules};

    /// Each mount point as `(GUID path, label, mount points)`: both empty, one point each.
    pub(super) fn volumes() -> io::Result<Vec<(String, String, Vec<RulePath>)>> {
        let text = std::fs::read("/proc/self/mountinfo")?;
        Ok(text
            .split(|&b| b == b'\n')
            .filter_map(|line| line.split(|&b| b == b' ').nth(4))
            .filter_map(|point| PathRules::Posix.parse_bytes(&unescape(point)))
            .map(|point| (String::new(), String::new(), vec![point]))
            .collect())
    }

    /// A mountinfo field with its octal escapes (`\040` for a space) read back.
    fn unescape(field: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(field.len());
        let mut i = 0;
        while let Some(&b) = field.get(i) {
            let code = field.get(i + 1..i + 4).filter(|d| d.iter().all(|c| (b'0'..=b'7').contains(c)));
            match code {
                Some(d) if b == b'\\' => {
                    out.push(d.iter().fold(0u8, |acc, c| acc.wrapping_mul(8).wrapping_add(c - b'0')));
                    i += 4;
                }
                _ => {
                    out.push(b);
                    i += 1;
                }
            }
        }
        out
    }
}

/// Elsewhere there is no table to read.
#[cfg(not(any(windows, target_os = "linux")))]
mod unsupported {
    use std::io;

    use pg_model::rules::Path as RulePath;

    pub(super) fn volumes() -> io::Result<Vec<(String, String, Vec<RulePath>)>> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "not supported on this platform"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(rules: PathRules, text: &str) -> RulePath {
        rules.parse(text).expect("a path")
    }

    fn mount(volume: u64, points: &[&str]) -> Mount {
        Mount {
            volume,
            label: format!("v{volume}"),
            guid_path: String::new(),
            points: points.iter().map(|p| path(PathRules::Windows, p)).collect(),
        }
    }

    #[test]
    fn a_path_is_on_the_deepest_mount_it_is_under_and_comes_back_at_the_first_point() {
        let w = PathRules::Windows;
        let table = MountTable::new(vec![mount(1, &[r"C:\mnt\d", "D:"]), mount(2, &["C:"]), mount(3, &[])]);
        assert_eq!(table.mounts().len(), 2, "a volume with no mount point is not mounted");
        let (volume, place) = table.locate(w, &path(w, r"c:\MNT\d\photos\2019")).unwrap();
        assert_eq!((volume, w.join(&place)), (1, br"\photos\2019".to_vec()));
        assert_eq!(table.locate(w, &path(w, r"C:\mnt")).map(|(v, _)| v), Some(2));
        assert_eq!(table.locate(w, &path(w, r"E:\x")), None, "no mounted volume holds it");
        // The drive is volume 1's first point, so its paths are made with it.
        assert_eq!(table.full(1, &place).map(|p| w.join(&p)), Some(br"D:\photos\2019".to_vec()));
        assert_eq!(table.full(3, &place), None, "offline");
        let root = RulePath { anchor: Name::from_raw(b""), parts: Vec::new() };
        assert_eq!(table.full(2, &root).map(|p| w.join(&p)), Some(br"C:\".to_vec()));
    }

    #[test]
    fn a_posix_path_is_on_the_deepest_mount_point() {
        let p = PathRules::Posix;
        let table = MountTable::new(vec![
            Mount { volume: 1, label: String::new(), guid_path: String::new(), points: vec![path(p, "/")] },
            Mount { volume: 2, label: String::new(), guid_path: String::new(), points: vec![path(p, "/mnt/x")] },
        ]);
        let (volume, place) = table.locate(p, &path(p, "/mnt/x/a")).unwrap();
        assert_eq!((volume, p.join(&place)), (2, b"/a".to_vec()));
        assert_eq!(table.locate(p, &path(p, "/home/a")).map(|(v, _)| v), Some(1));
        assert_eq!(table.full(2, &place).map(|q| p.join(&q)), Some(b"/mnt/x/a".to_vec()));
    }

    /// The system's table holds the volume the test runs on, and gives its folder back as it is.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn the_system_table_holds_the_folder_the_test_runs_in() {
        let rules = crate::native::PATH_RULES;
        let here = crate::names::rule_path_of(&std::env::current_dir().unwrap()).unwrap();
        let table = read_system().unwrap();
        let (volume, place) = table.locate(rules, &here).expect("the test's folder is on a mounted volume");
        let mut lister = crate::dir::Lister::new();
        let dir = lister.open(&crate::names::units_of(&rules.join(&here))).unwrap();
        assert_eq!(lister.folder_volume(&dir).unwrap(), volume, "the serial a scan reads");
        let back = table.full(volume, &place).unwrap();
        assert!(rules.same(&back, &here), "{} is not {}", rules.display(&back), rules.display(&here));
    }

    #[test]
    fn a_holder_shows_its_new_table() {
        let mounts = Mounts::fixed(MountTable::new(vec![mount(1, &["D:"])]));
        assert!(mounts.table().mount_of(1).is_some());
        mounts.set(MountTable::default());
        assert!(mounts.table().mount_of(1).is_none(), "the drive was taken away");
    }
}
