//! A location: a volume and a place on it. The catalog stores no drive letter (`docs/plans/NTFS_MFT_SCAN_PLAN.md`,
//! Catalog, "Paths relative to their volume"): a library folder, a folder, a file's folder and every record that names
//! one hold its volume's stable identity (its serial, as a scan reads it) and its place on the volume, a path with no
//! anchor. A drive given another letter, or mounted at another folder, keeps every location. The path the system opens
//! is made from a location only where a file or folder is opened or shown (`pg_platform::mounts::MountTable::full`); a
//! volume that is mounted nowhere is offline, and its locations stay as they are.
//!
//! Two locations are one when their volumes are one and their places are one path under the rules; one is under another
//! when their volumes are one and its place is under the other's ([`PathRules::is_under`]). The keys of a place are
//! [`PathRules::path_key`]'s, and the catalog's keys join the volume to them.

use alloc::string::String;
use alloc::vec::Vec;

use crate::name::Name;
use crate::rules::{Path, PathRules};

/// A volume (its stable identity) and a place on it (the path from the volume's root, no anchor). Serialises as
/// `{"volume": serial, "parts": [name, ...]}`, each part a [`Name`].
#[derive(Clone, PartialEq, Eq, Hash, Debug, serde::Serialize, serde::Deserialize)]
#[serde(from = "Repr", into = "Repr")]
pub struct Location {
    volume: u64,
    place: Path,
}

/// The stored form of a [`Location`].
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Repr {
    volume: u64,
    parts: Vec<Name>,
}

impl From<Repr> for Location {
    fn from(r: Repr) -> Location {
        Location::new(r.volume, r.parts)
    }
}

impl From<Location> for Repr {
    fn from(l: Location) -> Repr {
        Repr { volume: l.volume, parts: l.place.parts }
    }
}

impl Location {
    /// The place `parts` (from the volume's root) on `volume`.
    pub fn new(volume: u64, parts: Vec<Name>) -> Location {
        Location { volume, place: Path { anchor: Name::from_raw(b""), parts } }
    }

    /// The root of `volume`.
    pub fn volume_root(volume: u64) -> Location {
        Location::new(volume, Vec::new())
    }

    /// The place `place` on `volume`; `None` when `place` has an anchor (a drive or a share: a full path, not a place).
    pub fn at(volume: u64, place: Path) -> Option<Location> {
        place.anchor.as_bytes().is_empty().then_some(Location { volume, place })
    }

    /// The volume's stable identity.
    pub fn volume(&self) -> u64 {
        self.volume
    }

    /// The place on the volume: a path with no anchor.
    pub fn place(&self) -> &Path {
        &self.place
    }

    /// The place's parts, from the volume's root.
    pub fn parts(&self) -> &[Name] {
        &self.place.parts
    }

    /// This location extended by one name.
    pub fn child(&self, name: &Name) -> Location {
        Location { volume: self.volume, place: self.place.child(name) }
    }

    /// This location extended by `names`, in order.
    pub fn descendant<'n>(&self, names: impl IntoIterator<Item = &'n Name>) -> Location {
        let mut place = self.place.clone();
        place.parts.extend(names.into_iter().cloned());
        Location { volume: self.volume, place }
    }

    /// The folder a file's location is in, and its name. `None` for a volume's root.
    pub fn split_last(&self) -> Option<(Location, Name)> {
        let (name, folder) = self.place.parts.split_last()?;
        Some((Location::new(self.volume, folder.to_vec()), name.clone()))
    }
}

/// How a location is shown to the user: the path it is mounted at now, or, for a volume that is mounted nowhere, the
/// volume's name and the place on it. The mount table is the platform's (`pg_platform::mounts::MountTable` implements
/// this), so the crates that word messages take a `&dyn ShowLocation` and need none.
pub trait ShowLocation {
    /// `loc` as text, for display only.
    fn show(&self, loc: &Location) -> String;

    /// The rules a full path is shown under (a folder the user picked, which is a path until it is located).
    fn rules(&self) -> PathRules;
}

/// Shows a location with no mount table ([`PathRules::display_location`]): for a log line or a test.
impl ShowLocation for PathRules {
    fn show(&self, loc: &Location) -> String {
        self.display_location(loc)
    }

    fn rules(&self) -> PathRules {
        *self
    }
}

impl PathRules {
    /// Whether `loc` is `root` or inside it: one volume, and the place under the root's ([`PathRules::is_under`]).
    pub fn location_under(self, loc: &Location, root: &Location) -> bool {
        loc.volume == root.volume && self.is_under(&loc.place, &root.place)
    }

    /// Whether `a` and `b` are one location under these rules.
    pub fn same_location(self, a: &Location, b: &Location) -> bool {
        a.volume == b.volume && self.same(&a.place, &b.place)
    }

    /// A location's key: its volume's serial (8 bytes, big-endian), then its place's [`PathRules::path_key`]. Two
    /// locations are one exactly when their keys are equal, and the keys of a volume are together, each folder's subtree
    /// a range of them ([`PathRules::location_subtree`]): the volume leads the key as a drive letter led a full path's.
    pub fn location_key(self, loc: &Location) -> Vec<u8> {
        let mut key = Vec::with_capacity(16);
        key.extend_from_slice(&loc.volume.to_be_bytes());
        key.extend_from_slice(&self.path_key(&loc.place));
        key
    }

    /// The range of the keys in the subtree of `loc` (the location itself and every one below it on its volume), as
    /// `(key, upper)`: a key is in it exactly when it is at least `key` and below `upper`, `None` when no key is above.
    pub fn location_subtree(self, loc: &Location) -> (Vec<u8>, Option<Vec<u8>>) {
        let key = self.location_key(loc);
        let upper = crate::rules::prefix_upper_bound(&key);
        (key, upper)
    }

    /// The place a stored place's bytes are ([`PathRules::join`] of a place), `None` when they don't read as a path or
    /// have an anchor (a full path: a row from before places).
    pub fn parse_place(self, bytes: &[u8]) -> Option<Path> {
        self.parse_bytes(bytes).filter(|p| p.anchor.as_bytes().is_empty())
    }

    /// The location of the stored place `bytes` on `volume` ([`PathRules::parse_place`]).
    pub fn parse_location(self, volume: u64, bytes: &[u8]) -> Option<Location> {
        self.parse_place(bytes).map(|place| Location { volume, place })
    }

    /// A location's place as text, for a message that has no mount table to show it by (a log line, a test): the place
    /// from the volume's root, after the volume's serial in hex (`[16cc492ecc490987]\Photos\2019`).
    pub fn display_location(self, loc: &Location) -> String {
        let mut out = alloc::format!("[{:016x}]", loc.volume);
        out.push_str(&self.display(&loc.place));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loc(volume: u64, parts: &[&str]) -> Location {
        Location::new(volume, parts.iter().map(|p| Name::from_raw(p.as_bytes())).collect())
    }

    #[test]
    fn a_location_is_under_another_only_on_its_volume() {
        let w = PathRules::Windows;
        let root = loc(1, &["Photos"]);
        assert!(w.location_under(&loc(1, &["photos", "2019"]), &root), "the place compares by the rules' case");
        assert!(!w.location_under(&loc(2, &["Photos", "2019"]), &root), "the same place on another volume");
        assert!(w.same_location(&loc(1, &["PHOTOS"]), &root));
        assert!(!w.location_under(&loc(1, &["Photo"]), &root));
        assert!(w.location_under(&root, &Location::volume_root(1)));
    }

    #[test]
    fn a_place_has_no_anchor_and_reads_back_from_its_bytes() {
        let w = PathRules::Windows;
        let place = loc(7, &["a", "b"]);
        let bytes = w.join(place.place());
        assert_eq!(bytes, br"\a\b");
        assert_eq!(w.parse_location(7, &bytes), Some(place.clone()));
        assert_eq!(w.parse_place(br"D:\a\b"), None, "a full path is not a place");
        assert_eq!(Location::at(7, w.parse(r"D:\a").unwrap()), None);
        assert_eq!(w.join(Location::volume_root(7).place()), br"\");
        assert_eq!(PathRules::Posix.join(Location::volume_root(7).place()), b"/");
        let (folder, name) = place.split_last().unwrap();
        assert_eq!((folder, name), (loc(7, &["a"]), Name::from_raw(b"b")));
    }

    /// A subtree's key range holds the location and what is below it on its volume, and nothing of another volume, the
    /// next one by serial included; a volume's root holds the whole volume.
    #[test]
    fn a_subtree_is_one_range_of_keys_on_one_volume() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let in_range = |key: &[u8], (lo, hi): &(Vec<u8>, Option<Vec<u8>>)| {
                key >= lo.as_slice() && hi.as_ref().is_none_or(|hi| key < hi.as_slice())
            };
            let photos = rules.location_subtree(&loc(5, &["Photos"]));
            assert!(in_range(&rules.location_key(&loc(5, &["Photos"])), &photos));
            assert!(in_range(&rules.location_key(&loc(5, &["Photos", "2019"])), &photos));
            assert!(!in_range(&rules.location_key(&loc(5, &["Photos-x"])), &photos));
            assert!(!in_range(&rules.location_key(&loc(6, &["Photos", "2019"])), &photos));
            let volume = rules.location_subtree(&Location::volume_root(5));
            assert!(in_range(&rules.location_key(&loc(5, &["a", "b"])), &volume));
            assert!(!in_range(&rules.location_key(&Location::volume_root(6)), &volume));
            assert!(!in_range(&rules.location_key(&loc(4, &["z"])), &volume));
            let last = rules.location_subtree(&Location::volume_root(u64::MAX));
            assert!(in_range(&rules.location_key(&loc(u64::MAX, &["z"])), &last));
        }
    }

    #[test]
    fn a_location_serialises_as_its_volume_and_parts() {
        let place = loc(u64::MAX, &["a"]);
        let json = serde_json::to_string(&place).unwrap();
        assert_eq!(json, r#"{"volume":18446744073709551615,"parts":["a"]}"#);
        assert_eq!(serde_json::from_str::<Location>(&json).unwrap(), place);
    }
}
