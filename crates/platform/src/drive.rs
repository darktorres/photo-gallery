//! The physical drive a path is on: the disks its volume is on, and what kind of drive they are. Two folders on
//! different drives can be read at once; two on one drive are read one after the other. The multi-drive lanes
//! key on [`DriveKey`]; this module answers, for one path, what drive it is on.
//!
//! Windows: the volume's disk extents (`IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS`), then each disk's bus type, its
//! seek-penalty answer and, for a disk with no serial number, its partition table's identity (`IOCTL_DISK_GET_DRIVE_LAYOUT_EX`).
//! A disk with no table is keyed by the GUIDs of all the volumes on it (D-L29, D-L22). The handles are opened with no
//! access rights, so no administrator is needed. Linux: the device's sysfs entry, followed through partitions and
//! device-mapper or md slaves to the whole disks, with each disk's `queue/rotational`; a disk with no serial number is
//! named by its udev partition-table identity, else by its partitions' UUIDs. Anywhere else the answer is an error.
//!
//! A fact that can't be had is never guessed: a disk whose bus is unknown or hidden makes its volume
//! [`DriveKey::Unsupported`], and a disk whose kind can't be told is [`Kind::Unknown`]. A disk whose identity can't be read
//! is an error answer, retried (D-L16). The reader tuner starts an unknown kind at one reader, the conservative assumption.

#![cfg_attr(windows, expect(unsafe_code, reason = "FFI: the Windows volume and handle calls"))]

use pg_model::containers::MapExt as _;
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

mod types;

/// udev's database entries (the Linux probe's partition-table identities; D-L29).
#[cfg(any(target_os = "linux", test))]
mod udev;

pub use types::{DiskId, Drive, DriveKey, Drives, Kind, ParseDiskIdError, Unsupported, stable_hash};

#[cfg(test)]
use types::disk_identity;

/// The system's drives: Windows' volume and disk queries, or sysfs on Linux.
pub struct SystemDrives;

#[cfg(windows)]
impl Drives for SystemDrives {
    fn of(&self, path: &Path) -> io::Result<Drive> {
        windows::of(path)
    }
}

#[cfg(target_os = "linux")]
impl Drives for SystemDrives {
    fn of(&self, path: &Path) -> io::Result<Drive> {
        linux::of(path)
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
impl Drives for SystemDrives {
    fn of(&self, _path: &Path) -> io::Result<Drive> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "not supported on this platform"))
    }
}

/// Whether an error from asking a path's drive or volume says the drive is not there (unplugged, not ready, the path
/// gone), rather than that it can't be told. A root on such a drive has no lane until the drive is back: its files wait,
/// and nothing else waits for them.
pub fn unplugged(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound || unplugged_code(error.raw_os_error())
}

/// The OS error codes that say a drive is not there: Windows' `ERROR_NOT_READY`, and on Linux `ENODEV` and `ENXIO`.
#[cfg(windows)]
fn unplugged_code(code: Option<i32>) -> bool {
    const ERROR_NOT_READY: i32 = 21;
    code == Some(ERROR_NOT_READY)
}

#[cfg(target_os = "linux")]
fn unplugged_code(code: Option<i32>) -> bool {
    matches!(code, Some(19 | 6))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn unplugged_code(_code: Option<i32>) -> bool {
    false
}

/// Which keys are the same drive: for each key, the index of the first key of its drive. Two keys are one drive when
/// they share a disk, transitively (a volume spanning disks 1 and 2 and one on disk 2 are one drive). A key with no disk
/// (an unsupported one, which no lane reads) is a drive of its own.
pub fn same_drive(keys: &[DriveKey]) -> Vec<usize> {
    let mut parent: BTreeMap<DiskId, DiskId> = BTreeMap::new();
    for key in keys {
        let disks = key_disks(key);
        if let Some((&first, rest)) = disks.split_first() {
            for &disk in rest {
                union(&mut parent, first, disk);
            }
        }
    }
    let mut first_of_root: BTreeMap<DiskId, usize> = BTreeMap::new();
    keys.iter()
        .enumerate()
        .map(|(i, key)| match key_disks(key).first() {
            Some(&disk) => {
                let root = find(&mut parent, disk);
                *first_of_root.entry(root).or_insert(i)
            }
            None => i,
        })
        .collect()
}

/// The disks a key stands for. A key with no disks stands for none.
fn key_disks(key: &DriveKey) -> Vec<DiskId> {
    match key {
        DriveKey::Disks(disks) => disks.iter().copied().collect(),
        DriveKey::Unsupported(_) => Vec::new(),
    }
}

fn find<T: Ord + Copy>(parent: &mut BTreeMap<T, T>, x: T) -> T {
    let p = *parent.entry(x).or_insert(x);
    if p == x {
        return x;
    }
    let root = find(parent, p);
    parent.put(x, root);
    root
}

fn union<T: Ord + Copy>(parent: &mut BTreeMap<T, T>, a: T, b: T) {
    let (ra, rb) = (find(parent, a), find(parent, b));
    if ra != rb {
        parent.put(rb, ra);
    }
}

/// What a platform's probe says about one physical disk, and how its volume is put together from them.
#[cfg(any(windows, target_os = "linux", test))]
mod facts {
    use super::types::{DiskId, Drive, DriveKey, Kind, Unsupported};
    use std::collections::BTreeSet;
    use std::io;

    /// One physical disk, as its volume sees it.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(super) struct DiskFact {
        /// The disk's number, as the probe reads it. It names the disk for an error message only; it is never a key member.
        pub(super) disk: u64,
        /// Its backing can't be seen (see [`DriveKey::Unsupported`]).
        pub(super) opaque: bool,
        pub(super) kind: Kind,
        /// Its serial-based identity (`super::types::disk_identity`), when it has a serial number.
        pub(super) identity: Option<u64>,
        /// Its partition table's own identity, for a disk with no serial number: the GPT disk GUID or the MBR signature
        /// (D-L29). `None` for a disk with no table, or whose table names nothing.
        pub(super) table: Option<DiskId>,
        /// The GUIDs of the volumes on the disk (D-L29, D-L22). Filled only for a disk with neither an identity nor a table
        /// identity, the fallback; empty otherwise.
        pub(super) volumes: BTreeSet<u128>,
    }

    /// The identity of a drive of these disks: the one disk's, or a hash of the disks' sorted identities; `None` when
    /// any has none.
    fn identity_of(disks: &[DiskFact]) -> Option<u64> {
        let mut ids: Vec<u64> = disks.iter().map(|disk| disk.identity).collect::<Option<_>>()?;
        if let [one] = ids.as_slice() {
            return Some(*one);
        }
        ids.sort_unstable();
        let bytes: Vec<u8> = ids.iter().flat_map(|id| id.to_le_bytes()).collect();
        Some(super::types::stable_hash(&bytes))
    }

    /// The members a disk is keyed by (D-L29): its serial-based identity when it has one; else its partition table's
    /// identity; else the disk's volumes, every one of them (D-L22). A disk with none of these is an error answer, never
    /// `Unsupported` and never a guessed key.
    fn members_of(disk: &DiskFact, label: &str) -> io::Result<Vec<DiskId>> {
        if let Some(identity) = disk.identity {
            return Ok(vec![DiskId::Identity(identity)]);
        }
        if let Some(table) = disk.table {
            return Ok(vec![table]);
        }
        if disk.volumes.is_empty() {
            return Err(io::Error::other(format!(
                "{label}: disk {} has no serial number, no partition-table identity and no volume it can be joined by",
                disk.disk
            )));
        }
        Ok(disk.volumes.iter().map(|&guid| DiskId::Volume(guid)).collect())
    }

    /// The drive a volume is on, from the disks it is on. A disk that can't be seen makes the volume opaque. Otherwise
    /// the kind is the spinningest of its disks, so a volume with one spinning disk is read as one.
    pub(super) fn drive_of_disks(label: String, disks: &[DiskFact]) -> io::Result<Drive> {
        if disks.is_empty() {
            return Err(io::Error::other(format!("{label}: no disk is behind the volume")));
        }
        if disks.iter().any(|disk| disk.opaque) {
            let key = DriveKey::Unsupported(Unsupported::Opaque);
            return Ok(Drive { key, kind: Kind::Unknown, label, identity: None });
        }
        let kind = if disks.iter().any(|disk| disk.kind == Kind::Rotational) {
            Kind::Rotational
        } else if disks.iter().any(|disk| disk.kind == Kind::Unknown) {
            Kind::Unknown
        } else {
            Kind::Solid
        };
        let mut members = BTreeSet::new();
        for disk in disks {
            members.extend(members_of(disk, &label)?);
        }
        Ok(Drive { key: DriveKey::Disks(members), kind, label, identity: identity_of(disks) })
    }

    /// Where a sysfs block device leads, from the answer of its `partition` check: `Some(disk)`, the disk it is a partition
    /// of, when the check says it is one, and `None` for a whole disk. A check that failed is the probe's error, not a
    /// disk and not a partition.
    #[cfg(any(target_os = "linux", test))]
    pub(super) fn partition_parent(
        check: io::Result<bool>,
        parent: Option<&std::path::Path>,
    ) -> io::Result<Option<&std::path::Path>> {
        if !check? {
            return Ok(None);
        }
        let parent = parent.ok_or_else(|| io::Error::other("a partition with no disk"))?;
        Ok(Some(parent))
    }
}

/// Windows' facts as the bytes its calls return: the disk extents, a device descriptor's bus type and a seek-penalty
/// descriptor. The decisions are here, pure, so they are tested on any platform.
#[cfg(any(windows, test))]
mod windows_facts {
    use super::facts::DiskFact;
    use super::types::{DiskId, Kind, parse_guid};
    use std::collections::BTreeSet;
    use std::io;

    // `STORAGE_BUS_TYPE` values (`windows-sys`'s `BusType*`; a test checks them against it).
    pub(super) const BUS_UNKNOWN: i32 = 0;
    #[cfg(test)]
    pub(super) const BUS_SATA: i32 = 11;
    #[cfg(test)]
    pub(super) const BUS_NVME: i32 = 17;
    pub(super) const BUS_USB: i32 = 7;
    pub(super) const BUS_RAID: i32 = 8;
    pub(super) const BUS_ISCSI: i32 = 9;
    pub(super) const BUS_VIRTUAL: i32 = 14;
    pub(super) const BUS_FILE_BACKED_VIRTUAL: i32 = 15;
    pub(super) const BUS_SPACES: i32 = 16;

    /// The buses whose disks can't be seen: a virtual disk is a file or part of another disk, Storage Spaces and a RAID
    /// controller span several, iSCSI is a network disk, and an unknown bus says nothing.
    const OPAQUE_BUSES: [i32; 6] = [BUS_UNKNOWN, BUS_RAID, BUS_ISCSI, BUS_VIRTUAL, BUS_FILE_BACKED_VIRTUAL, BUS_SPACES];

    /// The fact about disk `disk`, from its bus type and its seek-penalty answer (each `None` when the query failed).
    /// The table and the volumes are not known here: the probe reads them for a disk with no serial number.
    pub(super) fn disk_fact(disk: u64, bus: Option<i32>, seek_penalty: Option<bool>) -> DiskFact {
        match bus {
            Some(bus) if !OPAQUE_BUSES.contains(&bus) => {
                let kind = match seek_penalty {
                    Some(true) => Kind::Rotational,
                    // A USB bridge reports "no seek penalty" for a spinning disk, so that answer makes no flash disk.
                    Some(false) if bus != BUS_USB => Kind::Solid,
                    _ => Kind::Unknown,
                };
                DiskFact { disk, opaque: false, kind, identity: None, table: None, volumes: BTreeSet::new() }
            }
            _ => DiskFact {
                disk,
                opaque: true,
                kind: Kind::Unknown,
                identity: None,
                table: None,
                volumes: BTreeSet::new(),
            },
        }
    }

    /// The disk's identity from a `STORAGE_DEVICE_DESCRIPTOR`: its vendor, product and serial number, each a
    /// NUL-terminated string at the offset its field gives (`VendorIdOffset` at 12, `ProductIdOffset` at 16,
    /// `SerialNumberOffset` at 24; an offset of 0 is no string). `None` without a serial number.
    pub(super) fn parse_identity(buf: &[u8]) -> Option<u64> {
        let text = |field: usize| -> String {
            let at = le_u32(buf, field).and_then(|at| usize::try_from(at).ok()).filter(|&at| at > 0);
            let bytes = at.and_then(|at| buf.get(at..)).unwrap_or_default();
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            String::from_utf8_lossy(bytes.get(..end).unwrap_or_default()).into_owned()
        };
        super::types::disk_identity(&text(12), &text(16), &text(24))
    }

    /// A little-endian `u32` at `at`, or `None` when the buffer is too short.
    fn le_u32(buf: &[u8], at: usize) -> Option<u32> {
        let end = at.checked_add(4)?;
        let bytes: [u8; 4] = buf.get(at..end)?.try_into().ok()?;
        Some(u32::from_le_bytes(bytes))
    }

    /// The disk numbers of a `VOLUME_DISK_EXTENTS`: the count, then the extents from offset 8, 24 bytes each, whose first
    /// field is the disk number.
    pub(super) fn parse_extents(buf: &[u8]) -> io::Result<Vec<u32>> {
        let short = || io::Error::other("the volume's disk extents are cut short");
        let count = le_u32(buf, 0).ok_or_else(short)?;
        let count = usize::try_from(count).map_err(|_| short())?;
        (0..count).map(|i| le_u32(buf, 8usize.saturating_add(24usize.saturating_mul(i))).ok_or_else(short)).collect()
    }

    /// The bus type of a `STORAGE_DEVICE_DESCRIPTOR` (its `BusType` field, at offset 28).
    pub(super) fn parse_bus(buf: &[u8]) -> Option<i32> {
        i32::try_from(le_u32(buf, 28)?).ok()
    }

    /// The answer of a `DEVICE_SEEK_PENALTY_DESCRIPTOR` (`IncursSeekPenalty`, a byte at offset 8).
    pub(super) fn parse_seek_penalty(buf: &[u8]) -> Option<bool> {
        buf.get(8).map(|&byte| byte != 0)
    }

    /// A disk's partition table, as `IOCTL_DISK_GET_DRIVE_LAYOUT_EX` gives it (`DRIVE_LAYOUT_INFORMATION_EX`).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Layout {
        /// A GPT table, with the disk's GUID (its 128-bit value, `super::types::guid_text`).
        Gpt(u128),
        /// An MBR table, with the disk signature.
        Mbr(u32),
        /// No table (`PARTITION_STYLE_RAW`).
        Raw,
    }

    /// The layout from the answer's bytes: `PartitionStyle` at offset 0 (0 is MBR, 1 is GPT, 2 is RAW), then the union
    /// at offset 8, which is eight-byte aligned. A GPT disk's `DiskId` is the GUID structure there, and an MBR disk's
    /// `Signature` a `u32`. A style this probe does not know, or a buffer cut short, is an error.
    pub(super) fn parse_layout(buf: &[u8]) -> io::Result<Layout> {
        let short = || io::Error::other("the disk's partition layout is cut short");
        let style = le_u32(buf, 0).ok_or_else(short)?;
        match style {
            0 => Ok(Layout::Mbr(le_u32(buf, 8).ok_or_else(short)?)),
            1 => {
                let guid: [u8; 16] = buf.get(8..24).and_then(|bytes| bytes.try_into().ok()).ok_or_else(short)?;
                Ok(Layout::Gpt(guid_of_structure(&guid)))
            }
            2 => Ok(Layout::Raw),
            other => Err(io::Error::other(format!("the disk's partition style {other} is not one this probe knows"))),
        }
    }

    /// A GUID structure's 128-bit value: `Data1` (a `u32`), `Data2` and `Data3` (`u16`s) as they are stored, little-endian,
    /// then the eight bytes of `Data4` in order. That is the value the GUID's canonical text (`8-4-4-4-12`) reads.
    fn guid_of_structure(g: &[u8; 16]) -> u128 {
        let data1 = u32::from_le_bytes([g[0], g[1], g[2], g[3]]);
        let data2 = u16::from_le_bytes([g[4], g[5]]);
        let data3 = u16::from_le_bytes([g[6], g[7]]);
        let data4 = u64::from_be_bytes([g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15]]);
        (u128::from(data1) << 96) | (u128::from(data2) << 80) | (u128::from(data3) << 64) | u128::from(data4)
    }

    /// The table identity of a disk from its layout (D-L29): the GPT GUID or the MBR signature. `None` for a RAW disk (no
    /// table to name it) and for an all-zero GUID or signature, which names no disk.
    pub(super) fn table_of(layout: Layout) -> Option<DiskId> {
        match layout {
            Layout::Gpt(guid) => (guid != 0).then_some(DiskId::Disk(guid)),
            Layout::Mbr(signature) => (signature != 0).then_some(DiskId::Signature(signature)),
            Layout::Raw => None,
        }
    }

    /// The GUID of a volume's GUID path (`\\?\Volume{GUID}\`, as `GetVolumeNameForVolumeMountPointW` and `FindFirstVolumeW`
    /// give it). `None` for any other text.
    pub(super) fn volume_of_path(path: &str) -> Option<u128> {
        crate::native::volume_guid_of(path).and_then(parse_guid)
    }
}

#[cfg(windows)]
mod windows {
    use super::facts::{DiskFact, drive_of_disks};
    use super::types::{DiskId, Drive, DriveKey, Kind, Unsupported};
    use super::windows_facts as wf;
    use crate::native::Unit;
    use pg_model::bytes::ByteUnits;
    use pg_model::containers::SetExt as _;
    use std::collections::BTreeSet;
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::Path;
    use std::ptr;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, FindFirstVolumeW, FindNextVolumeW, FindVolumeClose,
        GetDriveTypeW, GetVolumeNameForVolumeMountPointW, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{
        IOCTL_DISK_GET_DRIVE_LAYOUT_EX, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, StorageDeviceProperty,
        StorageDeviceSeekPenaltyProperty,
    };
    use windows_sys::Win32::System::WindowsProgramming::DRIVE_REMOTE;

    /// `ERROR_MORE_DATA`: the output buffer was too small for the answer.
    const ERROR_MORE_DATA: i32 = 234;
    /// `ERROR_NOT_READY`: a volume with no medium, such as an empty card slot.
    const ERROR_NOT_READY: i32 = 21;
    /// `ERROR_NO_MORE_FILES`: the volume enumeration has no more volumes.
    const ERROR_NO_MORE_FILES: i32 = 18;

    pub(super) fn of(path: &Path) -> io::Result<Drive> {
        let units: Vec<Unit> = path.as_os_str().encode_wide().collect();
        // The volume root with its separator, as `GetVolumePathNameW` gives it (`E:\`).
        let root = crate::volume::volume_root(&units)?;
        let text = String::from_utf16_lossy(&root);
        let guid = volume_guid(&root)?;
        let label = if text.len() == 3 && text.ends_with(":\\") {
            text.trim_end_matches('\\').to_string()
        } else {
            guid.clone()
        };
        // A network share has no local disk to join: its drive type is the answer, before any disk is asked.
        if drive_type(&root) == DRIVE_REMOTE {
            let key = DriveKey::Unsupported(Unsupported::NetworkShare);
            return Ok(Drive { key, kind: Kind::Unknown, label, identity: None });
        }
        let volume = open(guid.trim_end_matches('\\'))?;
        let mut disks = Vec::new();
        let mut file_backed = false;
        for number in disk_numbers(&volume)? {
            let (mut fact, backed) = fact_of_disk(number)?;
            file_backed |= backed;
            // D-L29: a disk with neither a serial number nor a partition-table identity is keyed by all its volumes (D-L22).
            if fact.identity.is_none() && fact.table.is_none() && !fact.opaque {
                fact.volumes = volumes_on(number, &guid)?;
            }
            disks.push(fact);
        }
        if file_backed {
            let key = DriveKey::Unsupported(Unsupported::FileBacked);
            return Ok(Drive { key, kind: Kind::Unknown, label, identity: None });
        }
        drive_of_disks(label, &disks)
    }

    /// The drive type of the volume root `root` (`GetDriveTypeW`), or `0` (unknown) when the call names none.
    fn drive_type(root: &[Unit]) -> u32 {
        let mut wide: Vec<u16> = root.to_vec();
        wide.push(0);
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        unsafe { GetDriveTypeW(wide.as_ptr()) }
    }

    /// The volume GUID path of the volume `root` is the root of (`\\?\Volume{…}\`).
    fn volume_guid(root: &[Unit]) -> io::Result<String> {
        let mut wide: Vec<u16> = root.to_vec();
        wide.push(0);
        let mut name = vec![0u16; 64];
        let len = u32::try_from(name.len()).map_err(io::Error::other)?;
        // SAFETY: `wide` is NUL-terminated and outlives the call; `name` is writable for `len` units.
        if unsafe { GetVolumeNameForVolumeMountPointW(wide.as_ptr(), name.as_mut_ptr(), len) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(wide_text(&name))
    }

    /// The GUID path of every volume the system lists (`FindFirstVolumeW`, `FindNextVolumeW`), mounted or not.
    fn volume_paths() -> io::Result<Vec<String>> {
        let mut name = vec![0u16; 64];
        let len = u32::try_from(name.len()).map_err(io::Error::other)?;
        // SAFETY: `name` is writable for `len` units.
        let find = unsafe { FindFirstVolumeW(name.as_mut_ptr(), len) };
        if find == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut out = Vec::new();
        let result = loop {
            out.push(wide_text(&name));
            // SAFETY: `find` is the open search; `name` is writable for `len` units.
            if unsafe { FindNextVolumeW(find, name.as_mut_ptr(), len) } == 0 {
                let e = io::Error::last_os_error();
                break if e.raw_os_error() == Some(ERROR_NO_MORE_FILES) { Ok(out) } else { Err(e) };
            }
        };
        // SAFETY: `find` came from FindFirstVolumeW and is closed only here.
        if unsafe { FindVolumeClose(find) } == 0 {
            crate::diag::failure("find_volume_close", &io::Error::last_os_error().to_string());
        }
        result
    }

    /// The text of a NUL-terminated UTF-16 buffer, up to its first NUL.
    fn wide_text(units: &[u16]) -> String {
        let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
        String::from_utf16_lossy(units.get(..end).unwrap_or_default())
    }

    /// The volumes whose extents name disk `number` (D-L29's fallback, D-L22): the root's own volume, which is named by
    /// `root_guid`, and every other volume the system lists whose extents name the disk. A volume with no medium
    /// (`ERROR_NOT_READY`, an empty card slot) holds no part of a disk and is skipped. Any other failure is an error answer
    /// (D-L16). The error carries no OS code, so `unplugged` does not read it as the disk being gone.
    fn volumes_on(number: u32, root_guid: &str) -> io::Result<BTreeSet<u128>> {
        let own =
            wf::volume_of_path(root_guid).ok_or_else(|| io::Error::other(format!("{root_guid}: no volume GUID")))?;
        let mut found = BTreeSet::from([own]);
        for path in volume_paths()? {
            let guid = wf::volume_of_path(&path).ok_or_else(|| io::Error::other(format!("{path}: no volume GUID")))?;
            if guid == own {
                continue;
            }
            match extents_of(&path) {
                Ok(disks) if disks.contains(&number) => found.put(guid),
                Ok(_) => {}
                Err(e) if e.raw_os_error() == Some(ERROR_NOT_READY) => {}
                Err(e) => return Err(io::Error::other(format!("volume {path}: {e}"))),
            }
        }
        Ok(found)
    }

    /// The disk numbers of the volume at the GUID path `path`, opened with no access rights.
    fn extents_of(path: &str) -> io::Result<Vec<u32>> {
        let handle = open(path.trim_end_matches('\\'))?;
        disk_numbers(&handle)
    }

    /// `path` opened with no access rights: enough for the queries below, and no administrator right is needed.
    fn open(path: &str) -> io::Result<OwnedHandle> {
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated and outlives the call; the security attributes and template are null, which
        // the call allows.
        let raw = unsafe {
            CreateFileW(
                wide.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw` is a valid handle from `CreateFileW`, and this is its only owner.
        Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
    }

    /// One `DeviceIoControl`: `input`, if any, is sent, and the answer is written to `out`. Returns the bytes written.
    fn control(handle: &OwnedHandle, code: u32, input: Option<&[u8]>, out: &mut [u8]) -> io::Result<usize> {
        let (input_ptr, input_len): (*const c_void, u32) = match input {
            Some(bytes) => (bytes.as_ptr().cast(), u32::try_from(bytes.len()).map_err(io::Error::other)?),
            None => (ptr::null(), 0),
        };
        let out_len = u32::try_from(out.len()).map_err(io::Error::other)?;
        let mut returned = 0u32;
        // SAFETY: `input` is null or valid for `input_len` bytes, and `out` is valid for `out_len` bytes; no overlapped
        // I/O is requested, so no OVERLAPPED is needed.
        let ok = unsafe {
            DeviceIoControl(
                handle.as_raw_handle(),
                code,
                input_ptr,
                input_len,
                out.as_mut_ptr().cast(),
                out_len,
                &mut returned,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(usize::try_from(returned).unwrap_or(0))
    }

    /// The disk numbers of the volume `volume` is (its extents), with a bigger buffer when the first is too small.
    fn disk_numbers(volume: &OwnedHandle) -> io::Result<Vec<u32>> {
        for size in [usize::KIB, 64 * usize::KIB] {
            let mut buf = vec![0u8; size];
            match control(volume, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, None, &mut buf) {
                Ok(n) => return wf::parse_extents(buf.get(..n).unwrap_or_default()),
                // The buffer was too small: the next, bigger size.
                Err(e) if e.raw_os_error() == Some(ERROR_MORE_DATA) => {}
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("the volume has more disks than the probe's buffer holds"))
    }

    /// The partition table's identity of the disk behind `disk` (D-L29): `IOCTL_DISK_GET_DRIVE_LAYOUT_EX`. Its control code
    /// is `FILE_ANY_ACCESS` (0x0007_0050, a test checks it), so the zero-access handle may send it. `None` for a RAW disk,
    /// which has no table. A failed query is an error answer (D-L16), never a disk with no identity.
    fn table_of_disk(disk: &OwnedHandle) -> io::Result<Option<DiskId>> {
        let mut buf = vec![0u8; 64 * usize::KIB];
        let n = control(disk, IOCTL_DISK_GET_DRIVE_LAYOUT_EX, None, &mut buf)?;
        Ok(wf::table_of(wf::parse_layout(buf.get(..n).unwrap_or_default())?))
    }

    /// The fact about physical disk `number`, and whether the disk is a file-backed virtual disk. The disk can't be opened,
    /// or its device descriptor (its bus and its serial number) can't be read: an error, so the volume is unknown and is
    /// asked again, and the disk is never taken as one with no identity (D-L16). A failed seek-penalty query is not an
    /// error: the disk's kind is unknown. A disk with no serial number asks its partition table (D-L29); a failed table
    /// query is an error too.
    fn fact_of_disk(number: u32) -> io::Result<(DiskFact, bool)> {
        let disk = open(&format!(r"\\.\PhysicalDrive{number}"))?;
        let mut bus_buf = vec![0u8; 1024];
        let bus_query = query(StorageDeviceProperty);
        let n =
            control(&disk, IOCTL_STORAGE_QUERY_PROPERTY, Some(bus_query.as_slice()), &mut bus_buf).map_err(|e| {
                tracing::trace!(disk = number, error = %e, "drive.bus_query_failed");
                e
            })?;
        let descriptor = bus_buf.get(..n).unwrap_or_default();
        let bus = wf::parse_bus(descriptor);
        let identity = wf::parse_identity(descriptor);
        let mut penalty_buf = vec![0u8; 64];
        let penalty_query = query(StorageDeviceSeekPenaltyProperty);
        let answer = control(&disk, IOCTL_STORAGE_QUERY_PROPERTY, Some(penalty_query.as_slice()), &mut penalty_buf);
        let penalty = match answer {
            Ok(n) => wf::parse_seek_penalty(penalty_buf.get(..n).unwrap_or_default()),
            Err(e) => {
                tracing::trace!(disk = number, error = %e, "drive.seek_penalty_query_failed");
                None
            }
        };
        let fact = wf::disk_fact(u64::from(number), bus, penalty);
        let file_backed = bus == Some(wf::BUS_FILE_BACKED_VIRTUAL);
        let identity = if fact.opaque { None } else { identity };
        let table = if identity.is_none() && !fact.opaque {
            table_of_disk(&disk).map_err(|e| {
                tracing::trace!(disk = number, error = %e, "drive.layout_query_failed");
                e
            })?
        } else {
            None
        };
        Ok((DiskFact { identity, table, ..fact }, file_backed))
    }

    /// A `STORAGE_PROPERTY_QUERY` for `property`, as a standard query: the property id, the query type, and one byte.
    fn query(property: i32) -> [u8; 12] {
        let [p0, p1, p2, p3] = property.to_le_bytes();
        let [q0, q1, q2, q3] = PropertyStandardQuery.to_le_bytes();
        [p0, p1, p2, p3, q0, q1, q2, q3, 0, 0, 0, 0]
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::facts::{DiskFact, drive_of_disks, partition_parent};
    use super::types::{DiskId, Drive, DriveKey, Kind, Unsupported, parse_guid};
    use super::udev::{table_of, value};
    use pg_model::containers::SetExt as _;
    use std::collections::BTreeSet;
    use std::fs;
    use std::io;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    /// The sysfs root the system's devices are looked up under.
    const SYSFS: &str = "/sys";

    /// udev's database of devices: one file per device, named by its `major:minor`.
    const UDEV: &str = "/run/udev/data";

    /// How deep the device stack may nest (a dm device over a dm device over a disk, and so on).
    const MAX_DEPTH: u8 = 8;

    /// The drive `path` is on. udev's database is `/run/udev/data`, or `PG_TEST_UDEV` when the tests name another (a
    /// container with no udev: `docker/udev_fixture.py` writes the entries it needs).
    pub(super) fn of(path: &Path) -> io::Result<Drive> {
        let dev = fs::metadata(path)?.dev();
        let udev = pg_env::read(pg_env::Var::TestUdev).map_or_else(|| PathBuf::from(UDEV), PathBuf::from);
        drive_of_dev(Path::new(SYSFS), &udev, dev)
    }

    /// The drive of the block device `dev` (a `dev_t`), found under `sysfs`, with udev's database under `udev`.
    pub(super) fn drive_of_dev(sysfs: &Path, udev: &Path, dev: u64) -> io::Result<Drive> {
        if major(dev) == 0 {
            // Btrfs, overlayfs, ZFS and the like report no block device of their own: no lane reads them (D-L18).
            let label = format!("{}:{}", major(dev), minor(dev));
            let key = DriveKey::Unsupported(Unsupported::NoBlockDevice);
            return Ok(Drive { key, kind: Kind::Unknown, label, identity: None });
        }
        let top = sysfs.join("dev").join("block").join(format!("{}:{}", major(dev), minor(dev)));
        let mut disks = Vec::new();
        facts_in(&top, 0, udev, &mut disks)?;
        let label = match fs::canonicalize(&top) {
            Ok(real) => real.file_name().map(|name| name.to_string_lossy().into_owned()),
            Err(e) => {
                tracing::trace!(device = dev, error = %e, "drive.label_from_number");
                None
            }
        }
        .unwrap_or_else(|| format!("{}:{}", major(dev), minor(dev)));
        drive_of_disks(label, &disks)
    }

    /// The whole disks under the block device at `dir`: a partition's disk, or the device itself, when it is a disk. A
    /// device-mapper device over one disk or partition (LUKS, LVM on one disk) reads that disk, so it is followed to it
    /// (D-L10, amended 2026-12-16). An md device (RAID), or a device over several slaves, is virtual: opaque, not followed.
    /// A virtual device with no slaves is opaque too.
    fn facts_in(dir: &Path, depth: u8, udev: &Path, out: &mut Vec<DiskFact>) -> io::Result<()> {
        if depth > MAX_DEPTH {
            return Err(io::Error::other("the device stack is too deep"));
        }
        let real = fs::canonicalize(dir)?;
        let slaves = real.join("slaves");
        if slaves.is_dir() {
            let members: Vec<PathBuf> =
                fs::read_dir(&slaves)?.map(|entry| entry.map(|e| e.path())).collect::<io::Result<_>>()?;
            if let [only] = members.as_slice()
                && !real.join("md").is_dir()
            {
                return facts_in(only, depth + 1, udev, out);
            }
            if !members.is_empty() {
                out.push(DiskFact {
                    disk: read_dev(&real)?,
                    opaque: true,
                    kind: Kind::Unknown,
                    identity: None,
                    table: None,
                    volumes: BTreeSet::new(),
                });
                return Ok(());
            }
        }
        let dev = read_dev(&real)?;
        let text = real.to_string_lossy();
        if text.contains("/devices/virtual/") {
            out.push(DiskFact {
                disk: dev,
                opaque: true,
                kind: Kind::Unknown,
                identity: None,
                table: None,
                volumes: BTreeSet::new(),
            });
            return Ok(());
        }
        // A partition is told from a disk by its sysfs entry; a check that fails is an error, as `read_dev` above is.
        if let Some(parent) = partition_parent(real.join("partition").try_exists(), real.parent())? {
            return facts_in(parent, depth + 1, udev, out);
        }
        let rotational = match fs::read_to_string(real.join("queue").join("rotational")) {
            Ok(text) => Some(text),
            Err(e) => {
                tracing::trace!(disk = dev, error = %e, "drive.rotational_unknown");
                None
            }
        };
        // A USB bridge reports no rotation for a spinning disk, so only "rotational" is trusted behind one.
        let usb = text.contains("/usb");
        let identity = identity_in(&real.join("device"))?;
        // D-L29: a disk with no serial number is named by its partition table, else by its partitions' UUIDs.
        let (table, volumes) = if identity.is_none() { table_in(udev, &real, dev)? } else { (None, BTreeSet::new()) };
        out.push(DiskFact {
            disk: dev,
            opaque: false,
            kind: kind_of(rotational.as_deref(), usb),
            identity,
            table,
            volumes,
        });
        Ok(())
    }

    /// A whole disk's identity from its sysfs `device` folder: its `vendor` and `model`, and its `serial`, or its
    /// `wwid` where it has no serial (SCSI and NVMe disks give one or the other). `None` with neither. A file that is not
    /// there is empty; a file that can't be read is an error, never a disk with no identity (D-L16).
    fn identity_in(device: &Path) -> io::Result<Option<u64>> {
        let read = |name: &str| -> io::Result<String> {
            match fs::read_to_string(device.join(name)) {
                Ok(text) => Ok(text),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
                Err(e) => Err(e),
            }
        };
        let serial = read("serial")?;
        let serial = if serial.trim().is_empty() { read("wwid")? } else { serial };
        Ok(super::types::disk_identity(&read("vendor")?, &read("model")?, &serial))
    }

    /// The identity of a whole disk with no serial number, from udev's entry for it: its partition table's identity
    /// (`udev::table_of`), or, for a disk with no table identity, the UUIDs of its partitions (D-L29). A udev entry
    /// that can't be read is an error: the disk is not taken as one with no identity.
    fn table_in(udev: &Path, real: &Path, dev: u64) -> io::Result<(Option<DiskId>, BTreeSet<u128>)> {
        let entry = read_udev(udev, dev)?;
        match table_of(&entry)? {
            Some(table) => Ok((Some(table), BTreeSet::new())),
            None => Ok((None, partition_uuids(udev, real)?)),
        }
    }

    /// The partition UUIDs (`ID_PART_ENTRY_UUID`, the partition's GUID in the partition table) of the partitions of the whole
    /// disk `real`, from udev. A partition with no UUID in udev is an error.
    fn partition_uuids(udev: &Path, real: &Path) -> io::Result<BTreeSet<u128>> {
        let mut out = BTreeSet::new();
        for entry in fs::read_dir(real)? {
            let part = entry?.path();
            // Only a directory can be a partition: `queue`, `dev` and the like are skipped before the check.
            if !part.is_dir() || !part.join("partition").try_exists()? {
                continue;
            }
            let dev = read_dev(&part)?;
            let text = read_udev(udev, dev)?;
            let uuid = value(&text, "ID_PART_ENTRY_UUID")
                .and_then(parse_guid)
                .ok_or_else(|| io::Error::other(format!("partition {} has no UUID in udev", part.display())))?;
            out.put(uuid);
        }
        Ok(out)
    }

    /// The udev database entry of device `dev`: `udev/b<major>:<minor>`. A missing entry is an error that says so: its
    /// kind is not `NotFound`, which `unplugged` would read as the disk being gone.
    fn read_udev(udev: &Path, dev: u64) -> io::Result<String> {
        let path = udev.join(format!("b{}:{}", major(dev), minor(dev)));
        fs::read_to_string(&path).map_err(|e| io::Error::other(format!("{}: {e}", path.display())))
    }

    /// The kind of a whole disk from its `queue/rotational` text.
    fn kind_of(rotational: Option<&str>, usb: bool) -> Kind {
        match rotational.map(str::trim) {
            Some("1") => Kind::Rotational,
            Some("0") if !usb => Kind::Solid,
            _ => Kind::Unknown,
        }
    }

    /// The device number of the device whose sysfs directory is `dir` (its `dev` file, `major:minor`).
    fn read_dev(dir: &Path) -> io::Result<u64> {
        let text = fs::read_to_string(dir.join("dev"))?;
        let (maj, min) = text.trim().split_once(':').ok_or_else(|| io::Error::other("a dev file with no colon"))?;
        let maj: u64 = maj.parse().map_err(io::Error::other)?;
        let min: u64 = min.parse().map_err(io::Error::other)?;
        Ok(makedev(maj, min))
    }

    /// `major` of a `dev_t`, the glibc encoding `st_dev` uses.
    fn major(dev: u64) -> u64 {
        ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff)
    }

    /// `minor` of a `dev_t`, the glibc encoding `st_dev` uses.
    fn minor(dev: u64) -> u64 {
        (dev & 0xff) | ((dev >> 12) & !0xff)
    }

    /// A `dev_t` from its major and minor numbers, the glibc encoding.
    fn makedev(major: u64, minor: u64) -> u64 {
        ((major & 0xfff) << 8) | (minor & 0xff) | ((minor & !0xff) << 12) | ((major & !0xfff) << 32)
    }

    #[cfg(test)]
    mod tests {
        use super::super::{DiskId, Drive, DriveKey, Drives, SystemDrives};
        use super::*;

        /// The GPT disk GUID of the USB disk `sdb`, and of its replugged self `sdf` (a new number, the same table).
        const USB_GUID: &str = "9e3f2a10-5b7c-4d8e-9f01-2a3b4c5d6e7f";
        /// The GPT disk GUID of `sdc`.
        const GPT_GUID: &str = "1c2d3e4f-5a6b-4c7d-8e9f-0a1b2c3d4e5f";
        /// The MBR signature of `sdd`, which is also on its `dos` table.
        const SIGNATURE: u32 = 0x2b5c_3d1e;
        /// The partition UUIDs of `sde1` and `sde2`, the partitions of a disk with no table.
        const PART_1: &str = "aaaaaaaa-0001-4000-8000-000000000001";
        const PART_2: &str = "aaaaaaaa-0002-4000-8000-000000000002";

        /// A fake sysfs and udev database under one folder. The disks: `sda` (a serial, with partition `sda1`, and a
        /// device-mapper device `dm-0` over it); `sdb` (a USB disk with no serial and a GPT table); `sdc` (solid, GPT) and
        /// `sdd` (spinning, MBR), with `dm-1` over both; `sde` (no table, two partitions); `sdf` (`sdb` plugged in again:
        /// a new number, the same GPT disk GUID); `sdg` (no udev entry); `sdh` (no table, no partitions); `sdi` (no table,
        /// a partition with no UUID). The udev entries are `udev/b<major>:<minor>`.
        fn sysfs() -> std::path::PathBuf {
            let root = crate::testing::run_folder("scratch_platform", "drive-sysfs").unwrap();
            let write = |rel: &str, text: &str| {
                let path = root.join(rel);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            };
            write("devices/pci/block/sda/dev", "8:0\n");
            write("devices/pci/block/sda/queue/rotational", "1\n");
            write("devices/pci/block/sda/device/vendor", "ATA     \n");
            write("devices/pci/block/sda/device/model", "ST8000NM\n");
            write("devices/pci/block/sda/device/wwid", "naa.5000c500a1b2c3d4\n");
            write("devices/pci/block/sda/sda1/dev", "8:1\n");
            write("devices/pci/block/sda/sda1/partition", "1\n");
            write("devices/virtual/block/dm-0/dev", "253:0\n");
            fs::create_dir_all(root.join("devices/virtual/block/dm-0/slaves")).unwrap();
            std::os::unix::fs::symlink(
                root.join("devices/pci/block/sda/sda1"),
                root.join("devices/virtual/block/dm-0/slaves/sda1"),
            )
            .unwrap();
            // An md device (RAID) with one member: its `md` folder marks it, and it stays virtual (D-L10).
            write("devices/virtual/block/md0/dev", "9:0\n");
            write("devices/virtual/block/md0/md/level", "raid1\n");
            fs::create_dir_all(root.join("devices/virtual/block/md0/slaves")).unwrap();
            std::os::unix::fs::symlink(
                root.join("devices/pci/block/sda/sda1"),
                root.join("devices/virtual/block/md0/slaves/sda1"),
            )
            .unwrap();
            write("devices/virtual/block/loop0/dev", "7:0\n");
            write("devices/pci/usb1/1-1/block/sdb/dev", "8:16\n");
            write("devices/pci/usb1/1-1/block/sdb/queue/rotational", "0\n");
            write("devices/pci/block/sdc/dev", "8:32\n");
            write("devices/pci/block/sdc/queue/rotational", "0\n");
            write("devices/pci/block/sdd/dev", "8:48\n");
            write("devices/pci/block/sdd/queue/rotational", "1\n");
            write("devices/virtual/block/dm-1/dev", "253:1\n");
            fs::create_dir_all(root.join("devices/virtual/block/dm-1/slaves")).unwrap();
            for disk in ["sdc", "sdd"] {
                std::os::unix::fs::symlink(
                    root.join("devices/pci/block").join(disk),
                    root.join("devices/virtual/block/dm-1/slaves").join(disk),
                )
                .unwrap();
            }
            write("devices/pci/block/sde/dev", "8:64\n");
            write("devices/pci/block/sde/queue/rotational", "0\n");
            write("devices/pci/block/sde/sde1/dev", "8:65\n");
            write("devices/pci/block/sde/sde1/partition", "1\n");
            write("devices/pci/block/sde/sde2/dev", "8:66\n");
            write("devices/pci/block/sde/sde2/partition", "1\n");
            write("devices/pci/usb2/2-1/block/sdf/dev", "8:80\n");
            write("devices/pci/usb2/2-1/block/sdf/queue/rotational", "0\n");
            write("devices/pci/block/sdg/dev", "8:96\n");
            write("devices/pci/block/sdh/dev", "8:112\n");
            write("devices/pci/block/sdi/dev", "8:128\n");
            write("devices/pci/block/sdi/sdi1/dev", "8:129\n");
            write("devices/pci/block/sdi/sdi1/partition", "1\n");
            // A disk whose `serial` can't be read (here a folder of that name): an error answer, not a disk with no identity (D-L16).
            write("devices/pci/block/sdj/dev", "8:144\n");
            fs::create_dir_all(root.join("devices/pci/block/sdj/device/serial")).unwrap();
            fs::create_dir_all(root.join("dev/block")).unwrap();
            for (link, target) in [
                ("8:0", "devices/pci/block/sda"),
                ("8:1", "devices/pci/block/sda/sda1"),
                ("253:0", "devices/virtual/block/dm-0"),
                ("9:0", "devices/virtual/block/md0"),
                ("7:0", "devices/virtual/block/loop0"),
                ("8:16", "devices/pci/usb1/1-1/block/sdb"),
                ("8:32", "devices/pci/block/sdc"),
                ("8:48", "devices/pci/block/sdd"),
                ("253:1", "devices/virtual/block/dm-1"),
                ("8:64", "devices/pci/block/sde"),
                ("8:65", "devices/pci/block/sde/sde1"),
                ("8:66", "devices/pci/block/sde/sde2"),
                ("8:80", "devices/pci/usb2/2-1/block/sdf"),
                ("8:96", "devices/pci/block/sdg"),
                ("8:112", "devices/pci/block/sdh"),
                ("8:128", "devices/pci/block/sdi"),
                ("8:129", "devices/pci/block/sdi/sdi1"),
                ("8:144", "devices/pci/block/sdj"),
            ] {
                std::os::unix::fs::symlink(root.join(target), root.join("dev/block").join(link)).unwrap();
            }
            write("udev/b8:16", &format!("E:ID_PART_TABLE_TYPE=gpt\nE:ID_PART_TABLE_UUID={USB_GUID}\n"));
            write("udev/b8:32", &format!("E:ID_PART_TABLE_TYPE=gpt\nE:ID_PART_TABLE_UUID={GPT_GUID}\n"));
            write("udev/b8:48", "E:ID_PART_TABLE_TYPE=dos\nE:ID_PART_TABLE_UUID=2b5c3d1e\n");
            write("udev/b8:64", "E:ID_FS_TYPE=ext4\n");
            write("udev/b8:65", &format!("E:ID_PART_ENTRY_UUID={PART_1}\n"));
            write("udev/b8:66", &format!("E:ID_PART_ENTRY_UUID={PART_2}\n"));
            write("udev/b8:80", &format!("E:ID_PART_TABLE_TYPE=gpt\nE:ID_PART_TABLE_UUID={USB_GUID}\n"));
            write("udev/b8:112", "E:ID_FS_TYPE=vfat\n");
            write("udev/b8:128", "E:ID_FS_TYPE=ext4\n");
            write("udev/b8:129", "E:ID_FS_TYPE=ext4\n");
            root
        }

        /// The drive of device `dev` in the fake system.
        fn of_dev(dev: u64) -> io::Result<Drive> {
            let root = sysfs();
            drive_of_dev(&root, &root.join("udev"), dev)
        }

        /// sda's identity: it has a wwid, so it is joined by that, not by its number.
        fn sda() -> DriveKey {
            let identity = super::super::types::disk_identity("ATA", "ST8000NM", "naa.5000c500a1b2c3d4");
            DriveKey::Disks(std::iter::once(DiskId::Identity(identity.unwrap())).collect())
        }

        fn gpt(text: &str) -> DiskId {
            DiskId::Disk(parse_guid(text).unwrap())
        }

        fn volume(text: &str) -> DiskId {
            DiskId::Volume(parse_guid(text).unwrap())
        }

        #[test]
        fn a_whole_disk_is_its_own_drive_and_its_kind_is_read() {
            let drive = of_dev(makedev(8, 0)).unwrap();
            assert_eq!(drive.key, sda());
            assert_eq!(drive.kind, Kind::Rotational);
            assert_eq!(drive.label, "sda");
        }

        // A serial that can't be read is an error answer (D-L16): the disk is not taken as one with no identity, which the lanes
        // would then compare with the others.
        #[test]
        fn an_unreadable_serial_is_an_error_not_a_disk_with_no_identity() {
            assert!(of_dev(makedev(8, 144)).is_err(), "a serial that can't be read is an error answer");
        }

        // A disk's serial identity is its vendor, model and serial (its wwid, with no serial), the same through a partition
        // and a device-mapper device over one disk. A disk with no serial has no serial identity; its key is its table's.
        #[test]
        fn a_disk_with_a_wwid_has_an_identity_and_one_without_has_none() {
            let expected = super::super::types::disk_identity("ATA", "ST8000NM", "naa.5000c500a1b2c3d4");
            assert!(expected.is_some());
            assert_eq!(of_dev(makedev(8, 0)).unwrap().identity, expected);
            assert_eq!(of_dev(makedev(8, 1)).unwrap().identity, expected, "through the partition");
            assert_eq!(of_dev(makedev(253, 0)).unwrap().identity, expected, "through device-mapper over one disk");
            assert_eq!(of_dev(makedev(8, 16)).unwrap().identity, None);
        }

        #[test]
        fn a_partition_is_on_its_disk() {
            let drive = of_dev(makedev(8, 1)).unwrap();
            assert_eq!(drive.key, sda());
            assert_eq!(drive.kind, Kind::Rotational);
            assert_eq!(drive.label, "sda1");
        }

        #[test]
        fn a_device_mapper_device_over_one_disk_is_on_that_disk() {
            // D-L10 (amended): LUKS or LVM over one disk reads that disk, so it is followed to it.
            let drive = of_dev(makedev(253, 0)).unwrap();
            assert_eq!(drive.key, sda());
            assert_eq!(drive.kind, Kind::Rotational);
            assert_eq!(drive.label, "dm-0");
        }

        #[test]
        fn an_md_device_is_virtual_even_over_one_disk() {
            let drive = of_dev(makedev(9, 0)).unwrap();
            assert!(matches!(drive.key, DriveKey::Unsupported(_)), "{:?}", drive.key);
            assert_eq!(drive.label, "md0");
        }

        #[test]
        fn a_virtual_device_with_no_disk_is_unsupported() {
            let drive = of_dev(makedev(7, 0)).unwrap();
            assert!(matches!(drive.key, DriveKey::Unsupported(_)));
            assert_eq!(drive.kind, Kind::Unknown);
        }

        #[test]
        fn a_usb_disk_with_a_gpt_table_is_keyed_by_its_disk_guid() {
            let drive = of_dev(makedev(8, 16)).unwrap();
            assert_eq!(drive.key, DriveKey::Disks(std::iter::once(gpt(USB_GUID)).collect()));
            assert_eq!(drive.identity, None, "no serial: no profile");
            assert_eq!(drive.kind, Kind::Unknown, "a bridge's no-rotation says nothing");
        }

        #[test]
        fn a_file_system_with_no_block_device_is_unsupported() {
            let drive = of_dev(makedev(0, 5)).unwrap();
            assert!(matches!(drive.key, DriveKey::Unsupported(_)));
        }

        #[test]
        fn a_device_missing_from_sysfs_is_an_error() {
            assert!(of_dev(makedev(9, 9)).is_err());
        }

        #[test]
        fn a_device_mapper_over_two_disks_is_unsupported_and_neither_disk_is_its_drive() {
            // D-L10: a device over several disks is virtual (RAID, spanned LVM); its members are not its drive.
            let drive = of_dev(makedev(253, 1)).unwrap();
            assert!(matches!(drive.key, DriveKey::Unsupported(_)), "{:?}", drive.key);
            assert_eq!(drive.label, "dm-1");
        }

        #[test]
        fn a_disk_with_no_rotation_is_solid_and_one_with_rotation_is_rotational() {
            assert_eq!(of_dev(makedev(8, 32)).unwrap().kind, Kind::Solid);
            assert_eq!(of_dev(makedev(8, 48)).unwrap().kind, Kind::Rotational);
        }

        #[test]
        fn queue_rotational_is_read_as_solid_or_rotational_and_a_usb_bridge_is_unknown() {
            assert_eq!(kind_of(Some("0\n"), false), Kind::Solid);
            assert_eq!(kind_of(Some("1\n"), false), Kind::Rotational);
            assert_eq!(kind_of(Some("0\n"), true), Kind::Unknown, "a bridge's no-rotation says nothing");
            assert_eq!(kind_of(Some("1\n"), true), Kind::Rotational);
            assert_eq!(kind_of(None, false), Kind::Unknown, "no file");
            assert_eq!(kind_of(Some("x"), false), Kind::Unknown, "not a number");
        }

        #[test]
        fn a_device_number_with_major_zero_has_no_block_device_whatever_its_minor() {
            // Btrfs, overlayfs and ZFS report major 0, and a minor that can be large (anonymous devices).
            for minor in [0, 5, 300] {
                let drive = of_dev(makedev(0, minor)).unwrap();
                assert!(matches!(drive.key, DriveKey::Unsupported(_)), "minor {minor}");
            }
            assert_eq!(major(makedev(0, 300)), 0);
        }

        #[test]
        fn device_numbers_round_trip_as_glibc_has_them() {
            for (maj, min) in [(8, 0), (8, 16), (253, 0), (259, 1000), (0, 5)] {
                assert_eq!((major(makedev(maj, min)), minor(makedev(maj, min))), (maj, min));
            }
            assert_eq!(makedev(8, 1), 0x801);
        }

        #[test]
        fn a_replugged_disk_with_a_new_number_and_the_same_table_has_the_same_key() {
            // `sdb` and `sdf` are one disk: a new number at the replug, the same partition table (D-L29).
            let before = of_dev(makedev(8, 16)).unwrap();
            let after = of_dev(makedev(8, 80)).unwrap();
            assert_eq!(before.key, after.key);
            assert_eq!(super::super::same_drive(&[before.key, after.key]), vec![0, 0]);
        }

        #[test]
        fn a_disk_with_no_table_is_keyed_by_the_uuids_of_its_partitions() {
            let drive = of_dev(makedev(8, 64)).unwrap();
            assert_eq!(drive.key, DriveKey::Disks([volume(PART_1), volume(PART_2)].into_iter().collect()));
        }

        #[test]
        fn an_unreadable_udev_entry_is_an_error_and_not_unplugged() {
            // `sdg` has no udev entry: the identity can't be told, so the answer is an error, and not `NotFound`, which
            // would read as the disk being gone.
            let error = of_dev(makedev(8, 96)).unwrap_err();
            assert!(!super::super::unplugged(&error), "{error}");
        }

        #[test]
        fn a_disk_with_no_table_and_no_partition_is_an_error() {
            assert!(of_dev(makedev(8, 112)).is_err(), "a whole-disk file system has no identity here");
        }

        #[test]
        fn a_partition_with_no_uuid_in_udev_is_an_error() {
            assert!(of_dev(makedev(8, 128)).is_err());
        }

        #[test]
        fn a_udev_value_is_read_by_its_whole_key() {
            let entry = "E:ID_PART_TABLE_UUID_X=1\nE:ID_PART_TABLE_UUID=abc\n";
            assert_eq!(value(entry, "ID_PART_TABLE_UUID"), Some("abc"));
            assert_eq!(value(entry, "ID_PART_TABLE"), None, "a prefix of a key is not the key");
            assert_eq!(value(entry, "ID_FS_TYPE"), None);
        }

        #[test]
        fn a_partition_table_identity_is_read_for_gpt_and_dos_and_a_broken_one_is_an_error() {
            let gpt_entry = format!("E:ID_PART_TABLE_TYPE=gpt\nE:ID_PART_TABLE_UUID={GPT_GUID}\n");
            assert_eq!(table_of(&gpt_entry).unwrap(), Some(gpt(GPT_GUID)));
            assert_eq!(
                table_of("E:ID_PART_TABLE_TYPE=dos\nE:ID_PART_TABLE_UUID=2B5C3D1E\n").unwrap(),
                Some(DiskId::Signature(SIGNATURE))
            );
            assert_eq!(table_of("E:ID_FS_TYPE=vfat\n").unwrap(), None, "no table");
            assert!(table_of("E:ID_PART_TABLE_TYPE=gpt\nE:ID_PART_TABLE_UUID=zz\n").is_err(), "a GPT with no GUID");
            assert!(
                table_of("E:ID_PART_TABLE_TYPE=dos\nE:ID_PART_TABLE_UUID=12\n").is_err(),
                "a DOS with no signature"
            );
            assert_eq!(
                table_of("E:ID_PART_TABLE_TYPE=dos\nE:ID_PART_TABLE_UUID=00000000\n").unwrap(),
                None,
                "a zero signature names no disk"
            );
        }

        #[test]
        fn the_real_folder_is_on_a_disk_or_is_a_file_system_with_none() {
            let dir = crate::testing::run_folder("scratch_platform", "drive-of").unwrap();
            match SystemDrives.of(&dir) {
                Ok(drive) => assert!(!drive.label.is_empty()),
                Err(error) => assert_eq!(error.kind(), io::ErrorKind::Unsupported, "{error}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::facts::{DiskFact, drive_of_disks, partition_parent};
    use super::types::{DiskId, guid_text, parse_guid};
    use super::windows_facts as wf;
    use super::*;
    use std::collections::BTreeSet;

    /// A disk of identity `disk + 1000`.
    fn disk(disk: u64, kind: Kind) -> DiskFact {
        DiskFact { disk, opaque: false, kind, identity: Some(disk + 1000), table: None, volumes: BTreeSet::new() }
    }

    /// A disk with no serial number, named by its GPT disk GUID `guid` (D-L29).
    fn gpt_disk(number: u64, guid: u128) -> DiskFact {
        DiskFact { identity: None, table: Some(DiskId::Disk(guid)), ..disk(number, Kind::Solid) }
    }

    /// A disk with no serial number and no partition table identity, whose volumes are `volumes` (the D-L29 fallback).
    fn volumes_disk(number: u64, volumes: &[u128]) -> DiskFact {
        DiskFact { identity: None, volumes: volumes.iter().copied().collect(), ..disk(number, Kind::Solid) }
    }

    /// The disk `fact` with the serial identity its number gives it (`disk`'s convention).
    fn with_serial(fact: DiskFact) -> DiskFact {
        DiskFact { identity: Some(fact.disk + 1000), ..fact }
    }

    /// A key of disks that have a serial number: each joined by its identity, `disk + 1000`.
    fn serial_key(disks: &[u64]) -> DriveKey {
        DriveKey::Disks(disks.iter().map(|&number| DiskId::Identity(number + 1000)).collect())
    }

    /// A GUID value from a small number, for the tests that need several distinct GUIDs.
    fn guid(n: u128) -> u128 {
        n << 64 | 0xabcd
    }

    #[test]
    fn the_stable_hash_is_fnv_1a() {
        // The published FNV-1a 64 values of "" and "a".
        assert_eq!(stable_hash(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(stable_hash(b"a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn a_disk_without_a_serial_number_has_no_identity() {
        assert_eq!(disk_identity("ATA", "ST8000", "  "), None);
        assert_eq!(disk_identity(" ATA ", "ST8000 ", "ZA1 "), disk_identity("ATA", "ST8000", "ZA1"), "trimmed");
        assert_ne!(disk_identity("ATA", "ST8000", "ZA1"), disk_identity("ATA", "ST8000", "ZA2"));
    }

    #[test]
    fn a_drive_of_one_disk_is_its_identity_and_of_several_their_sorted_hash() {
        let one = drive_of_dev_facts(&[disk(1, Kind::Solid)]).unwrap();
        assert_eq!(one.identity, Some(1001));
        let ab = drive_of_dev_facts(&[disk(1, Kind::Solid), disk(2, Kind::Solid)]).unwrap();
        let ba = drive_of_dev_facts(&[disk(2, Kind::Solid), disk(1, Kind::Solid)]).unwrap();
        assert_eq!(ab.identity, ba.identity, "the order of the disks does not matter");
        assert!(ab.identity.is_some() && ab.identity != one.identity);
        let unknown = DiskFact { identity: None, ..gpt_disk(3, guid(3)) };
        assert_eq!(drive_of_dev_facts(&[disk(1, Kind::Solid), unknown]).unwrap().identity, None);
    }

    #[test]
    fn the_identity_is_read_from_the_device_descriptors_strings() {
        let mut descriptor = vec![0u8; 96];
        put(&mut descriptor, 12, 40);
        put(&mut descriptor, 16, 48);
        put(&mut descriptor, 24, 64);
        descriptor[40..44].copy_from_slice(b"ATA\0");
        descriptor[48..55].copy_from_slice(b"ST8000\0");
        descriptor[64..69].copy_from_slice(b"ZA1 \0");
        assert_eq!(wf::parse_identity(&descriptor), disk_identity("ATA", "ST8000", "ZA1"));
        put(&mut descriptor, 24, 0);
        assert_eq!(wf::parse_identity(&descriptor), None, "no serial number");
        assert_eq!(wf::parse_identity(&descriptor[..8]), None, "cut short");
    }

    #[test]
    fn keys_share_a_disk_when_one_disk_is_in_both_and_a_union_has_the_disks_of_both() {
        let spanned = serial_key(&[1, 2]);
        assert!(spanned.shares_disk(&serial_key(&[2])));
        assert!(!spanned.shares_disk(&serial_key(&[3])));
        let unsupported = DriveKey::Unsupported(Unsupported::Opaque);
        assert!(!unsupported.shares_disk(&spanned), "an unsupported key has no disk to share");
        assert_eq!(spanned.union(&serial_key(&[3])), serial_key(&[1, 2, 3]));
        assert_eq!(unsupported.union(&serial_key(&[3])), serial_key(&[3]), "an unsupported key adds nothing");
    }

    #[test]
    fn volumes_that_share_a_disk_are_one_drive_and_an_unsupported_one_is_its_own() {
        let unsupported = || DriveKey::Unsupported(Unsupported::Opaque);
        let keys = [
            serial_key(&[1]),
            serial_key(&[1, 2]),
            serial_key(&[3]),
            unsupported(),
            unsupported(),
            serial_key(&[2]),
            serial_key(&[4]),
        ];
        assert_eq!(same_drive(&keys), vec![0, 0, 2, 3, 4, 0, 6]);
    }

    #[test]
    fn a_disk_with_an_identity_is_joined_by_it_alone() {
        let seven = DriveKey::Disks(std::iter::once(DiskId::Identity(7)).collect());
        let eight = DriveKey::Disks(std::iter::once(DiskId::Identity(8)).collect());
        assert_eq!(same_drive(&[seven.clone(), eight, seven]), vec![0, 1, 0]);
    }

    #[test]
    fn a_disk_with_no_serial_is_keyed_by_its_gpt_disk_guid() {
        let drive = drive_of_dev_facts(&[gpt_disk(1, guid(1))]).unwrap();
        assert_eq!(drive.key, DriveKey::Disks(std::iter::once(DiskId::Disk(guid(1))).collect()));
        assert_eq!(drive.identity, None, "no serial: no profile");
    }

    #[test]
    fn a_disk_with_an_mbr_signature_is_keyed_by_it() {
        let mbr = DiskFact { table: Some(DiskId::Signature(0x2b5c_3d1e)), ..volumes_disk(1, &[]) };
        let drive = drive_of_dev_facts(&[mbr]).unwrap();
        assert_eq!(drive.key, DriveKey::Disks(std::iter::once(DiskId::Signature(0x2b5c_3d1e)).collect()));
    }

    #[test]
    fn a_replugged_disk_with_a_new_number_and_the_same_disk_identity_has_the_same_key() {
        let before = drive_of_dev_facts(&[gpt_disk(2, guid(1))]).unwrap();
        let after = drive_of_dev_facts(&[gpt_disk(5, guid(1))]).unwrap();
        assert_eq!(before.key, after.key, "the number is not in the key");
        assert_eq!(same_drive(&[before.key.clone(), after.key]), vec![0, 0]);
        // A different disk takes the old number: its own key, so no lane is joined to it.
        let other = drive_of_dev_facts(&[gpt_disk(2, guid(9))]).unwrap();
        assert_eq!(same_drive(&[before.key, other.key]), vec![0, 1]);
    }

    #[test]
    fn a_disk_with_no_identity_and_no_table_is_keyed_by_all_its_volumes() {
        let drive = drive_of_dev_facts(&[volumes_disk(1, &[guid(1), guid(2)])]).unwrap();
        assert_eq!(
            drive.key,
            DriveKey::Disks([DiskId::Volume(guid(1)), DiskId::Volume(guid(2))].into_iter().collect())
        );
    }

    #[test]
    fn a_disk_with_a_table_identity_is_keyed_by_it_and_its_volumes_are_not_read() {
        let fact = DiskFact { volumes: std::iter::once(guid(7)).collect(), ..gpt_disk(1, guid(1)) };
        let drive = drive_of_dev_facts(&[fact]).unwrap();
        assert_eq!(drive.key, DriveKey::Disks(std::iter::once(DiskId::Disk(guid(1))).collect()));
    }

    #[test]
    fn a_disk_with_no_identity_table_or_volume_is_an_error_and_not_unsupported() {
        let nothing = volumes_disk(1, &[]);
        assert!(drive_of_dev_facts(&[nothing]).is_err());
    }

    #[test]
    fn a_volume_on_two_disks_is_one_drive_whatever_identity_each_has() {
        let spanned = drive_of_dev_facts(&[gpt_disk(1, guid(1)), with_serial(disk(2, Kind::Solid))]).unwrap();
        assert_eq!(spanned.key, DriveKey::Disks([DiskId::Disk(guid(1)), DiskId::Identity(1002)].into_iter().collect()));
    }

    #[test]
    fn two_volume_keys_of_one_disk_join_through_a_shared_volume_only() {
        // A disk's key is all its volumes, so a snapshot that lists them all matches itself. A snapshot with a
        // different volume set joins only where a volume is in both.
        let all = DriveKey::Disks([DiskId::Volume(guid(1)), DiskId::Volume(guid(2))].into_iter().collect());
        let one = DriveKey::Disks(std::iter::once(DiskId::Volume(guid(1))).collect());
        let other = DriveKey::Disks(std::iter::once(DiskId::Volume(guid(3))).collect());
        assert_eq!(same_drive(&[all.clone(), one, other, all]), vec![0, 0, 2, 0]);
    }

    #[test]
    fn a_spanned_volume_is_as_spinning_as_its_most_spinning_disk() {
        let drive = drive_of_dev_facts(&[disk(1, Kind::Rotational), disk(2, Kind::Solid)]).unwrap();
        let both = DriveKey::Disks([DiskId::Identity(1001), DiskId::Identity(1002)].into_iter().collect());
        assert_eq!((drive.key, drive.kind), (both, Kind::Rotational));
    }

    #[test]
    fn a_solid_disk_and_an_unknown_one_are_unknown() {
        let drive = drive_of_dev_facts(&[disk(1, Kind::Solid), disk(2, Kind::Unknown)]).unwrap();
        assert_eq!(drive.kind, Kind::Unknown);
        let drive = drive_of_dev_facts(&[disk(1, Kind::Solid)]).unwrap();
        assert_eq!(drive.kind, Kind::Solid);
    }

    #[test]
    fn a_volume_with_a_hidden_disk_is_unsupported() {
        let hidden = DiskFact {
            disk: 2,
            opaque: true,
            kind: Kind::Unknown,
            identity: None,
            table: None,
            volumes: BTreeSet::new(),
        };
        let drive = drive_of_dev_facts(&[disk(1, Kind::Solid), hidden]).unwrap();
        assert!(matches!(drive.key, DriveKey::Unsupported(_)));
        assert_eq!(drive.kind, Kind::Unknown);
    }

    #[test]
    fn a_volume_with_no_disk_is_an_error() {
        assert!(drive_of_dev_facts(&[]).is_err());
    }

    #[test]
    fn a_failed_partition_check_is_the_probes_error_not_a_disk_or_a_partition() {
        let parent = Path::new("/sys/devices/pci/block/sda");
        let error = partition_parent(Err(io::Error::from(io::ErrorKind::PermissionDenied)), Some(parent)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        let error = partition_parent(Err(io::Error::from(io::ErrorKind::PermissionDenied)), None).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "the check's error, not a missing parent's");
    }

    #[test]
    fn a_partition_check_that_says_no_is_a_whole_disk() {
        let parent = Path::new("/sys/devices/pci/block/sda");
        assert_eq!(partition_parent(Ok(false), Some(parent)).unwrap(), None);
        assert_eq!(partition_parent(Ok(false), None).unwrap(), None, "a disk needs no parent");
    }

    #[test]
    fn a_partition_check_that_says_yes_is_on_its_disk() {
        let parent = Path::new("/sys/devices/pci/block/sda");
        assert_eq!(partition_parent(Ok(true), Some(parent)).unwrap(), Some(parent));
        assert!(partition_parent(Ok(true), None).is_err(), "a partition with no disk is an error");
    }

    fn drive_of_dev_facts(facts: &[DiskFact]) -> io::Result<Drive> {
        drive_of_disks("test".to_string(), facts)
    }

    // Each bus the storage rule names (`crates/scan/src/refusal.rs`: only plain physical disks are taken on Windows): the
    // ones whose disks can't be seen make the volume opaque, and the physical ones (USB, SATA, NVMe, and SCSI and SAS,
    // which are not iSCSI) do not.
    #[test]
    fn each_bus_is_opaque_or_a_physical_disk_as_the_storage_rule_has_it() {
        use wf::*;
        const SCSI: i32 = 1;
        const SAS: i32 = 10;
        let opaque = [BUS_VIRTUAL, BUS_FILE_BACKED_VIRTUAL, BUS_SPACES, BUS_RAID, BUS_ISCSI, BUS_UNKNOWN];
        let physical = [BUS_USB, BUS_SATA, BUS_NVME, SCSI, SAS];
        for bus in opaque {
            let drive = drive_of_dev_facts(&[wf::disk_fact(1, Some(bus), Some(true))]).unwrap();
            assert!(matches!(drive.key, DriveKey::Unsupported(_)), "bus {bus}");
        }
        for bus in physical {
            let drive = drive_of_dev_facts(&[with_serial(wf::disk_fact(1, Some(bus), Some(true)))]).unwrap();
            assert_eq!(drive.key, serial_key(&[1]), "bus {bus}");
        }
        let no_answer = drive_of_dev_facts(&[wf::disk_fact(1, None, None)]).unwrap();
        assert!(matches!(no_answer.key, DriveKey::Unsupported(_)), "no bus answer");
    }

    #[test]
    fn a_disk_is_read_by_its_bus_and_its_seek_penalty() {
        use wf::*;
        assert_eq!(wf::disk_fact(1, Some(BUS_SATA), Some(true)).kind, Kind::Rotational);
        assert_eq!(wf::disk_fact(1, Some(BUS_NVME), Some(false)).kind, Kind::Solid, "NVMe, no seek penalty");
        assert_eq!(wf::disk_fact(1, Some(BUS_SATA), None).kind, Kind::Unknown, "the query failed");
        assert_eq!(wf::disk_fact(1, Some(BUS_USB), Some(false)).kind, Kind::Unknown, "a bridge's answer");
        assert_eq!(wf::disk_fact(1, Some(BUS_USB), Some(true)).kind, Kind::Rotational, "a spinning disk says so");
        for hidden in [
            None,
            Some(BUS_UNKNOWN),
            Some(BUS_VIRTUAL),
            Some(BUS_FILE_BACKED_VIRTUAL),
            Some(BUS_SPACES),
            Some(BUS_ISCSI),
            Some(BUS_RAID),
        ] {
            assert!(wf::disk_fact(1, hidden, Some(false)).opaque, "{hidden:?}");
        }
    }

    fn put(buf: &mut [u8], at: usize, value: u32) {
        buf[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn the_disks_of_a_volume_come_from_its_extents() {
        let mut buf = vec![0u8; 8 + 24 * 2];
        put(&mut buf, 0, 2);
        put(&mut buf, 8, 3);
        put(&mut buf, 8 + 24, 5);
        assert_eq!(wf::parse_extents(&buf).unwrap(), vec![3, 5]);
        assert!(wf::parse_extents(&buf[..20]).is_err(), "cut short");
    }

    #[test]
    fn the_bus_and_the_seek_penalty_are_at_their_offsets() {
        let mut descriptor = vec![0u8; 40];
        put(&mut descriptor, 28, 11);
        assert_eq!(wf::parse_bus(&descriptor), Some(11));
        assert_eq!(wf::parse_bus(&descriptor[..20]), None);
        let mut penalty = vec![0u8; 12];
        penalty[8] = 1;
        assert_eq!(wf::parse_seek_penalty(&penalty), Some(true));
        penalty[8] = 0;
        assert_eq!(wf::parse_seek_penalty(&penalty), Some(false));
        assert_eq!(wf::parse_seek_penalty(&penalty[..4]), None);
    }

    /// A layout buffer: the style, then the union at offset 8.
    fn layout_bytes(style: u32, union: &[u8]) -> Vec<u8> {
        let mut buf = vec![0u8; 8];
        put(&mut buf, 0, style);
        buf.extend_from_slice(union);
        buf
    }

    /// The bytes of a GUID structure for `text`: `Data1`, `Data2` and `Data3` little-endian, then `Data4` in order.
    fn guid_structure(text: &str) -> Vec<u8> {
        let hex: Vec<u8> = text.bytes().filter(|&b| b != b'-').collect();
        let byte = |at: usize| u8::from_str_radix(std::str::from_utf8(&hex[at..at + 2]).unwrap(), 16).unwrap();
        let mut out = Vec::new();
        out.extend([byte(6), byte(4), byte(2), byte(0)]);
        out.extend([byte(10), byte(8)]);
        out.extend([byte(14), byte(12)]);
        out.extend((16..32).step_by(2).map(byte));
        out
    }

    #[test]
    fn a_gpt_layout_gives_its_disk_guid_as_the_guid_text_reads_it() {
        let text = "12345678-9abc-def0-1122-334455667788";
        let buf = layout_bytes(1, &guid_structure(text));
        let layout = wf::parse_layout(&buf).unwrap();
        assert_eq!(layout, wf::Layout::Gpt(parse_guid(text).unwrap()));
        assert_eq!(guid_text(parse_guid(text).unwrap()), text);
        assert_eq!(wf::table_of(layout), Some(DiskId::Disk(parse_guid(text).unwrap())));
    }

    #[test]
    fn an_mbr_layout_gives_its_signature_and_a_raw_one_no_table() {
        let mut union = vec![0u8; 8];
        put(&mut union, 0, 0x2b5c_3d1e);
        let mbr = wf::parse_layout(&layout_bytes(0, &union)).unwrap();
        assert_eq!(mbr, wf::Layout::Mbr(0x2b5c_3d1e));
        assert_eq!(wf::table_of(mbr), Some(DiskId::Signature(0x2b5c_3d1e)));
        let raw = wf::parse_layout(&layout_bytes(2, &[0u8; 40])).unwrap();
        assert_eq!(raw, wf::Layout::Raw);
        assert_eq!(wf::table_of(raw), None, "no table: the volumes name the disk instead (D-L29)");
    }

    #[test]
    fn a_zero_guid_or_signature_names_no_disk_and_a_bad_or_short_layout_is_an_error() {
        assert_eq!(wf::table_of(wf::Layout::Gpt(0)), None);
        assert_eq!(wf::table_of(wf::Layout::Mbr(0)), None);
        assert!(wf::parse_layout(&layout_bytes(7, &[0u8; 40])).is_err(), "a style not known");
        assert!(wf::parse_layout(&[1, 0, 0]).is_err(), "cut short");
        assert!(wf::parse_layout(&layout_bytes(1, &[0u8; 8])).is_err(), "a GPT union cut short");
    }

    #[test]
    fn a_volume_guid_path_gives_its_guid_and_any_other_text_none() {
        let text = "12345678-9abc-def0-1122-334455667788";
        assert_eq!(wf::volume_of_path(&format!(r"\\?\Volume{{{text}}}\")), parse_guid(text));
        assert_eq!(wf::volume_of_path(&format!(r"\\?\Volume{{{text}}}")), None, "no trailing backslash");
        assert_eq!(wf::volume_of_path(&format!(r"C:\Volume{{{text}}}\")), None, "not a volume path");
    }

    #[test]
    fn a_partition_table_udev_entry_gives_its_identity_and_a_broken_one_is_an_error() {
        let gpt = "E:ID_PART_TABLE_TYPE=gpt\nE:ID_PART_TABLE_UUID=12345678-9abc-def0-1122-334455667788\n";
        assert_eq!(udev::table_of(gpt).unwrap(), parse_guid("12345678-9abc-def0-1122-334455667788").map(DiskId::Disk));
        assert_eq!(
            udev::table_of("E:ID_PART_TABLE_TYPE=dos\nE:ID_PART_TABLE_UUID=0003E1E5\n").unwrap(),
            Some(DiskId::Signature(0x0003_e1e5))
        );
        assert_eq!(udev::table_of("E:ID_FS_TYPE=ext4\n").unwrap(), None);
        assert!(udev::table_of("E:ID_PART_TABLE_TYPE=gpt\n").is_err(), "a GPT with no GUID");
    }

    #[test]
    fn the_layout_query_control_code_has_no_access_bits() {
        // `FILE_ANY_ACCESS` is access bits 0 in the control code (`CTL_CODE`), so a handle with no access rights may send it.
        #[cfg(windows)]
        assert_eq!(windows_sys::Win32::System::Ioctl::IOCTL_DISK_GET_DRIVE_LAYOUT_EX, 0x0007_0050);
    }

    #[cfg(windows)]
    #[test]
    fn the_bus_constants_are_windows_own() {
        use windows_sys::Win32::Storage::FileSystem as fs;
        assert_eq!(wf::BUS_UNKNOWN, fs::BusTypeUnknown);
        assert_eq!(wf::BUS_USB, fs::BusTypeUsb);
        assert_eq!(wf::BUS_SATA, fs::BusTypeSata);
        assert_eq!(wf::BUS_NVME, fs::BusTypeNvme);
        assert_eq!(wf::BUS_VIRTUAL, fs::BusTypeVirtual);
        assert_eq!(wf::BUS_FILE_BACKED_VIRTUAL, fs::BusTypeFileBackedVirtual);
        assert_eq!(wf::BUS_SPACES, fs::BusTypeSpaces);
        assert_eq!(wf::BUS_ISCSI, fs::BusTypeiScsi);
        assert_eq!(wf::BUS_RAID, fs::BusTypeRAID);
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_on_this_machine_is_on_a_drive_that_can_be_named() {
        let dir = crate::testing::run_folder("scratch_platform", "drive-of").unwrap();
        let drive = SystemDrives.of(&dir).unwrap();
        assert!(!drive.label.is_empty());
        if let DriveKey::Disks(disks) = &drive.key {
            assert!(!disks.is_empty());
        }
    }
}

/// The elevated tests: a test VHD made with `diskpart`, which needs an elevated shell.
#[cfg(all(windows, test))]
mod elevated {
    use super::{DriveKey, Drives, SystemDrives};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// Runs `diskpart` on `commands`, as a script file named `name` in `dir`. A failure is the tool's own output.
    fn diskpart(dir: &Path, name: &str, commands: &str) -> std::io::Result<()> {
        let script = dir.join(format!("{name}.txt"));
        std::fs::write(&script, commands)?;
        let out = Command::new("diskpart").arg("/s").arg(&script).output()?;
        if out.status.success() {
            return Ok(());
        }
        Err(std::io::Error::other(format!(
            "diskpart failed: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )))
    }

    /// Detaches the test VHD when dropped, so a failed assertion leaves nothing attached.
    struct Attached {
        dir: PathBuf,
        vhd: PathBuf,
    }

    impl Drop for Attached {
        fn drop(&mut self) {
            let commands = format!("select vdisk file=\"{}\"\ndetach vdisk\n", self.vhd.display());
            if let Err(err) = diskpart(&self.dir, "detach", &commands) {
                // A disk that stays attached is seen by the tests that run after: the failure is counted.
                crate::diag::failure("vhd_detach_failed", &format!("{}: {err}", self.vhd.display()));
            }
        }
    }

    /// A virtual disk made on C: and mounted in a folder of C: is no lane's drive: its root is unsupported, whatever its host
    /// is (D-L10). The host-following of earlier builds is gone.
    #[test]
    #[ignore = "elevated shell and a test VHD"]
    fn elevated_vhd_root_is_unsupported() {
        let dir = crate::testing::run_folder("scratch_platform", "vhd-placement").unwrap();
        let mount = dir.join("mnt");
        std::fs::create_dir_all(&mount).unwrap();
        let vhd = dir.join("placement.vhd");
        let commands = format!(
            "create vdisk file=\"{v}\" maximum=64 type=fixed\nselect vdisk file=\"{v}\"\nattach vdisk\n\
             create partition primary\nformat fs=ntfs quick label=PGPLACE\nassign mount=\"{m}\"\n",
            v = vhd.display(),
            m = mount.display()
        );
        diskpart(&dir, "create", &commands).unwrap();
        let attached = Attached { dir: dir.clone(), vhd };
        let placed = SystemDrives.of(&mount).unwrap();
        assert!(matches!(placed.key, DriveKey::Unsupported(_)), "a virtual disk's root is unsupported");
        drop(attached);
        crate::testing::remove_tree(&dir);
    }

    /// A virtual disk inside another virtual disk is unsupported too: its root's disk is file-backed.
    #[test]
    #[ignore = "elevated shell and a test VHD"]
    fn elevated_nested_vhd_root_is_unsupported() {
        let dir = crate::testing::run_folder("scratch_platform", "vhd-nested").unwrap();
        let outer_mount = dir.join("outer");
        let inner_mount = dir.join("inner");
        std::fs::create_dir_all(&outer_mount).unwrap();
        std::fs::create_dir_all(&inner_mount).unwrap();
        let outer = dir.join("outer.vhd");
        let inner = outer_mount.join("inner.vhd");
        diskpart(
            &dir,
            "outer-make",
            &format!(
                "create vdisk file=\"{v}\" maximum=128 type=fixed\nselect vdisk file=\"{v}\"\nattach vdisk\n\
                 create partition primary\nformat fs=ntfs quick label=PGOUTER\nassign mount=\"{m}\"\n",
                v = outer.display(),
                m = outer_mount.display()
            ),
        )
        .unwrap();
        // Detached in reverse order of attaching: the inner disk first, as the outer one can't go while it is attached.
        let outer_guard = Attached { dir: dir.clone(), vhd: outer };
        diskpart(
            &dir,
            "inner-make",
            &format!(
                "create vdisk file=\"{v}\" maximum=32 type=fixed\nselect vdisk file=\"{v}\"\nattach vdisk\n\
                 create partition primary\nformat fs=ntfs quick label=PGINNER\nassign mount=\"{m}\"\n",
                v = inner.display(),
                m = inner_mount.display()
            ),
        )
        .unwrap();
        let inner_guard = Attached { dir: dir.clone(), vhd: inner };
        let nested = SystemDrives.of(&inner_mount).unwrap();
        assert!(matches!(nested.key, DriveKey::Unsupported(_)), "a nested virtual disk's root is unsupported");
        drop(inner_guard);
        drop(outer_guard);
        crate::testing::remove_tree(&dir);
    }
}
