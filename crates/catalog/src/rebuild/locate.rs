//! The carry's locator. An older layout stored each folder, library folder, walk, removal, parked root, temp and notice
//! folder as a full path (its drive, then its parts); this build stores a location (its volume's serial and its place on
//! the volume, `pg_model::location`). The copy asks the locator for each stored path's location, through SQL functions
//! it registers on the building connection ([`Locator::install`]):
//!
//! - `carry_serial(path)`: the location's volume serial, NULL when the path is not located;
//! - `carry_place(path)`: the location's place, its bytes as the rules join them, NULL likewise;
//! - `carry_notice(kind, data)`: a notice's JSON with each full path made a location (NULL when one is not located).
//!   The two kinds whose folder is the one the user picked keep their path (`folder-already-added`, `folder-refused`).
//!
//! A path is located by two sources. The mount table says where each volume is mounted now (`MountTable::locate`). The
//! old catalog's own files say which volumes the folders under each drive held when they were scanned (their serials,
//! counted by link). The mount table's answer is taken when the files agree: the volume it names held files under that
//! drive, or the drive held none. Otherwise the path takes the volume most of its drive's files were on, with its parts
//! as the place: that is what the path meant when it was stored, which covers a drive offline at the carry and a drive
//! letter that has moved to another disk since. A path neither source places is not carried (its row is dropped, and
//! counted in the log); a folder that holds files is always placed, since its drive's files name a volume.
//!
//! The memory is one entry per drive and volume (the counts), not per folder.

use std::collections::BTreeMap;
use std::sync::Arc;

use pg_model::containers::MapExt as _;
use pg_model::location::Location;
use pg_model::rules::{Path as RulePath, PathRules};
use pg_platform::mounts::MountTable;
use rusqlite::Connection;
use rusqlite::functions::FunctionFlags;
use rusqlite::types::{Value, ValueRef};

use crate::convert::table_columns;
use crate::error::Result;

/// The notice kinds whose folder is the path the user picked, which stays a path ([`Locator::notice`]).
const PICKED_PATH_KINDS: [&str; 2] = ["folder-already-added", "folder-refused"];

/// Where an older layout's full paths are now (see the module's docs).
pub(super) struct Locator {
    rules: PathRules,
    table: Arc<MountTable>,
    /// Per drive (the anchor's key under the rules): the volumes its folders' files were on, each with its link count.
    by_anchor: BTreeMap<Vec<u8>, BTreeMap<u64, u64>>,
}

impl Locator {
    /// The locator of the kept catalog attached as `carried`, with the volumes mounted as `table` says. The old files'
    /// volumes are read from its links (or, for a layout before links, its files' folders) and its volumes table (or, for
    /// a layout before it, the serials its files held).
    pub(super) fn new(conn: &Connection, rules: PathRules, table: Arc<MountTable>) -> Result<Locator> {
        let mut by_anchor: BTreeMap<Vec<u8>, BTreeMap<u64, u64>> = BTreeMap::new();
        let files = table_columns(conn, "carried", "files")?;
        let links = table_columns(conn, "carried", "links")?;
        let has_folders = !table_columns(conn, "carried", "folders")?.is_empty();
        let has = |columns: &[String], column: &str| columns.iter().any(|c| c == column);
        let source = if has(&links, "folder_id") && has(&links, "file_id") {
            Some(
                "carried.links k JOIN carried.files f ON f.id = k.file_id JOIN carried.folders fo ON fo.id = k.folder_id",
            )
        } else if has(&files, "folder_id") {
            Some("carried.files f JOIN carried.folders fo ON fo.id = f.folder_id")
        } else {
            None
        };
        if let Some(source) = source.filter(|_| has_folders && has(&files, "volume")) {
            let serial = if table_columns(conn, "carried", "volumes")?.is_empty() {
                "f.volume"
            } else {
                "(SELECT serial FROM carried.volumes WHERE id = f.volume)"
            };
            let mut stmt = conn.prepare(&format!(
                "SELECT fo.path, {serial}, count(*) FROM {source} WHERE f.volume IS NOT NULL GROUP BY fo.id, f.volume"
            ))?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let (Some(path), Some(serial)) = (as_bytes(r.get_ref(0)?), r.get::<_, Option<i64>>(1)?) else {
                    continue;
                };
                let Some(path) = rules.parse_bytes(path) else { continue };
                let links: i64 = r.get(2)?;
                *by_anchor
                    .entry(rules.name_key(&path.anchor))
                    .or_default()
                    .entry(serial.cast_unsigned())
                    .or_default() += links.cast_unsigned();
            }
        }
        Ok(Locator { rules, table, by_anchor })
    }

    /// Every volume a path may be located on: the mounted ones and the ones the old files were on. The copy makes their
    /// `volumes` rows before the rows that name them.
    pub(super) fn volumes(&self) -> Vec<(u64, String, String)> {
        let mut out: BTreeMap<u64, (String, String)> = BTreeMap::new();
        // Every serial starts with an empty label and path; the mounts below replace the ones they name.
        for &serial in self.by_anchor.values().flat_map(BTreeMap::keys) {
            out.put(serial, (String::new(), String::new()));
        }
        for mount in self.table.mounts() {
            out.put(mount.volume, (mount.label.clone(), mount.guid_path.clone()));
        }
        out.into_iter().map(|(serial, (label, guid))| (serial, label, guid)).collect()
    }

    /// The location of a stored full path, or `None` when neither source places it (see the module's docs).
    pub(super) fn locate(&self, path: &RulePath) -> Option<Location> {
        let held = self.by_anchor.get(&self.rules.name_key(&path.anchor));
        if let Some(found) = self.table.locate(path)
            && held.is_none_or(|serials| serials.contains_key(&found.volume()))
        {
            return Some(found);
        }
        // The volume most of the drive's links were on (the lower serial on a tie, so the answer is the same each time).
        let (&serial, _) = held?.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))?;
        Some(Location::new(serial, path.parts.clone()))
    }

    /// The location of a stored path's bytes, `None` when they don't read as a path or it is not placed.
    fn locate_bytes(&self, bytes: &[u8]) -> Option<Location> {
        self.locate(&self.rules.parse_bytes(bytes)?)
    }

    /// A notice's JSON with each full path (an object of exactly `anchor` and `parts`) made its location, or `None` when
    /// one is not placed or the JSON doesn't read. The kinds whose folder the user picked are kept as they are.
    fn notice(&self, kind: &str, data: &str) -> Option<String> {
        if PICKED_PATH_KINDS.contains(&kind) {
            return Some(data.to_string());
        }
        let mut value: serde_json::Value = serde_json::from_str(data).ok()?;
        self.relocate(&mut value)?;
        serde_json::to_string(&value).ok()
    }

    /// `value` with each full path in it made a location; `None` when one is not placed.
    fn relocate(&self, value: &mut serde_json::Value) -> Option<()> {
        match value {
            serde_json::Value::Object(map)
                if map.len() == 2 && map.contains_key("anchor") && map.contains_key("parts") =>
            {
                let path: RulePath = serde_json::from_value(serde_json::Value::Object(map.clone())).ok()?;
                *value = serde_json::to_value(self.locate(&path)?).ok()?;
            }
            serde_json::Value::Object(map) => {
                for field in map.values_mut() {
                    self.relocate(field)?;
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    self.relocate(item)?;
                }
            }
            _ => {}
        }
        Some(())
    }

    /// Registers `carry_serial`, `carry_place` and `carry_notice` on `conn` (the building connection), for the copy.
    pub(super) fn install(self: &Arc<Self>, conn: &Connection) -> rusqlite::Result<()> {
        let pure = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
        let locator = Arc::clone(self);
        conn.create_scalar_function("carry_serial", 1, pure, move |ctx| {
            Ok(match as_bytes(ctx.get_raw(0)).and_then(|bytes| locator.locate_bytes(bytes)) {
                Some(location) => Value::Integer(location.volume().cast_signed()),
                None => Value::Null,
            })
        })?;
        let locator = Arc::clone(self);
        conn.create_scalar_function("carry_place", 1, pure, move |ctx| {
            Ok(match as_bytes(ctx.get_raw(0)).and_then(|bytes| locator.locate_bytes(bytes)) {
                Some(location) => Value::Blob(locator.rules.join(location.place())),
                None => Value::Null,
            })
        })?;
        let locator = Arc::clone(self);
        conn.create_scalar_function("carry_notice", 2, pure, move |ctx| {
            let (ValueRef::Text(kind), ValueRef::Text(data)) = (ctx.get_raw(0), ctx.get_raw(1)) else {
                return Ok(Value::Null);
            };
            let (Ok(kind), Ok(data)) = (std::str::from_utf8(kind), std::str::from_utf8(data)) else {
                return Ok(Value::Null);
            };
            Ok(locator.notice(kind, data).map_or(Value::Null, Value::Text))
        })?;
        Ok(())
    }
}

/// A stored path's bytes, whether it was stored as text (an older layout) or as a blob; `None` for any other value.
fn as_bytes(value: ValueRef<'_>) -> Option<&[u8]> {
    match value {
        ValueRef::Blob(bytes) | ValueRef::Text(bytes) => Some(bytes),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use pg_platform::mounts::{Mount, MountPoint};

    use super::*;

    fn path(text: &str) -> RulePath {
        PathRules::Windows.parse(text).unwrap()
    }

    fn locator(mounts: Vec<Mount>, held: &[(&str, u64, u64)]) -> Locator {
        let mut by_anchor: BTreeMap<Vec<u8>, BTreeMap<u64, u64>> = BTreeMap::new();
        for &(anchor, serial, links) in held {
            let key = PathRules::Windows.name_key(&path(anchor).anchor);
            *by_anchor.entry(key).or_default().entry(serial).or_default() += links;
        }
        Locator { rules: PathRules::Windows, table: Arc::new(MountTable::new(PathRules::Windows, mounts)), by_anchor }
    }

    fn mount(volume: u64, at: &str) -> Mount {
        Mount { volume, label: String::new(), guid_path: String::new(), points: vec![MountPoint::whole(path(at))] }
    }

    /// The mount table places a path whose drive's files agree, and the files place it when the drive is offline or
    /// another disk has its letter; a drive with neither is not placed.
    #[test]
    fn a_path_is_placed_by_the_mount_table_when_the_files_agree_and_by_the_files_otherwise() {
        let l = locator(vec![mount(7, r"D:\"), mount(9, r"E:\")], &[(r"D:\", 7, 10), (r"E:\", 5, 3), (r"F:\", 6, 2)]);
        assert_eq!(l.locate(&path(r"d:\Photos\2020")), Some(Location::new(7, path(r"X:\Photos\2020").parts)));
        // E: is now volume 9, but its files were on volume 5: the stored path meant volume 5.
        assert_eq!(l.locate(&path(r"E:\a")), Some(Location::new(5, path(r"X:\a").parts)));
        // F: is offline: its files' volume.
        assert_eq!(l.locate(&path(r"F:\b")), Some(Location::new(6, path(r"X:\b").parts)));
        // G: has no files and no mount.
        assert_eq!(l.locate(&path(r"G:\c")), None);
        // A drive with no files is placed by the mount table alone.
        let mounted_only = locator(vec![mount(9, r"E:\")], &[]);
        assert_eq!(mounted_only.locate(&path(r"E:\a")), Some(Location::new(9, path(r"X:\a").parts)));
    }

    /// A volume mounted in a folder of another drive is placed by the mount table: its files are among its drive's.
    #[test]
    fn a_volume_mounted_in_a_folder_is_placed_by_its_mount() {
        let l = locator(vec![mount(1, r"C:\"), mount(2, r"C:\mnt\d")], &[(r"C:\", 1, 50), (r"C:\", 2, 5)]);
        assert_eq!(l.locate(&path(r"C:\mnt\d\x")), Some(Location::new(2, path(r"X:\x").parts)));
        assert_eq!(l.locate(&path(r"C:\Users")), Some(Location::new(1, path(r"X:\Users").parts)));
    }

    /// A notice's paths become locations, but for the kinds whose folder is the one the user picked; a notice with a path
    /// that is not placed is not carried.
    #[test]
    fn a_notice_s_paths_become_locations() {
        let l = locator(vec![mount(7, r"D:\")], &[]);
        let old = r#"{"root":{"anchor":"D:","parts":["p"]},"error":"x"}"#;
        let new: serde_json::Value = serde_json::from_str(&l.notice("scan-failed", old).unwrap()).unwrap();
        assert_eq!(new["root"], serde_json::to_value(Location::new(7, path(r"X:\p").parts)).unwrap());
        let picked = r#"{"folder":{"anchor":"D:","parts":["p"]}}"#;
        assert_eq!(l.notice("folder-refused", picked).as_deref(), Some(picked));
        assert_eq!(l.notice("scan-failed", r#"{"root":{"anchor":"Q:","parts":["p"]}}"#), None);
    }
}
