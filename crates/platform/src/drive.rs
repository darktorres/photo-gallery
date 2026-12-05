//! The physical drive a path is on: the disks its volume is on, and what kind of drive they are. Two folders on
//! different drives can be read at once; two on one drive are read one after the other. The multi-drive lanes
//! key on [`DriveKey`]; this module answers, for one path, what drive it is on.
//!
//! Windows: the volume's disk extents (`IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS`), then each disk's bus type and its
//! seek-penalty answer (`IOCTL_STORAGE_QUERY_PROPERTY`). The handles are opened with no access rights, so no
//! administrator is needed. Linux: the device's sysfs entry, followed through partitions and device-mapper or md
//! slaves to the whole disks, with each disk's `queue/rotational`. Anywhere else the answer is an error.
//!
//! A fact that can't be had is never guessed: a disk whose bus is unknown or hidden makes its volume
//! [`DriveKey::Opaque`], and a disk whose kind can't be told is [`Kind::Unknown`]. The reader tuner starts an unknown
//! kind at one reader, the conservative assumption.

#![cfg_attr(windows, expect(unsafe_code, reason = "FFI: the Windows volume and handle calls"))]

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

mod types;

pub use types::{Drive, DriveKey, Drives, Kind, stable_hash};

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
/// their disks overlap, transitively (a volume spanning disks 1 and 2 and one on disk 2 are one drive). Every opaque key
/// is one drive with the others.
pub fn same_drive(keys: &[DriveKey]) -> Vec<usize> {
    let mut parent = BTreeMap::new();
    for key in keys {
        let disks = key_disks(key);
        if let Some((&first, rest)) = disks.split_first() {
            for &disk in rest {
                union(&mut parent, first, disk);
            }
        }
    }
    let mut first_of_root: BTreeMap<u64, usize> = BTreeMap::new();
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

/// The disk identities a key stands for. Every opaque key stands for the same one, so they are one drive.
fn key_disks(key: &DriveKey) -> Vec<u64> {
    match key {
        DriveKey::Disks(disks) => disks.iter().copied().collect(),
        DriveKey::Opaque => vec![OPAQUE_DISK],
    }
}

/// The disk identity of every opaque volume.
const OPAQUE_DISK: u64 = u64::MAX;

fn find(parent: &mut BTreeMap<u64, u64>, x: u64) -> u64 {
    let p = *parent.entry(x).or_insert(x);
    if p == x {
        return x;
    }
    let root = find(parent, p);
    parent.insert(x, root);
    root
}

fn union(parent: &mut BTreeMap<u64, u64>, a: u64, b: u64) {
    let (ra, rb) = (find(parent, a), find(parent, b));
    if ra != rb {
        parent.insert(rb, ra);
    }
}

/// What a platform's probe says about one physical disk, and how its volume is put together from them.
#[cfg(any(windows, target_os = "linux", test))]
mod facts {
    use super::types::{Drive, DriveKey, Kind};
    use std::collections::BTreeSet;
    use std::io;

    /// One physical disk, as its volume sees it.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) struct DiskFact {
        /// The disk's identity (see [`DriveKey::Disks`]).
        pub(super) disk: u64,
        /// Its backing can't be seen (see [`DriveKey::Opaque`]).
        pub(super) opaque: bool,
        pub(super) kind: Kind,
        /// Its identity across restarts (`super::disk_identity`), when it has a serial number.
        pub(super) identity: Option<u64>,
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

    /// The drive a volume is on, from the disks it is on. A disk that can't be seen makes the volume opaque. Otherwise
    /// the kind is the spinningest of its disks, so a volume with one spinning disk is read as one.
    pub(super) fn drive_of_disks(label: String, disks: &[DiskFact]) -> io::Result<Drive> {
        if disks.is_empty() {
            return Err(io::Error::other(format!("{label}: no disk is behind the volume")));
        }
        if disks.iter().any(|disk| disk.opaque) {
            return Ok(Drive { key: DriveKey::Opaque, kind: Kind::Unknown, label, identity: None });
        }
        let kind = if disks.iter().any(|disk| disk.kind == Kind::Rotational) {
            Kind::Rotational
        } else if disks.iter().any(|disk| disk.kind == Kind::Unknown) {
            Kind::Unknown
        } else {
            Kind::Solid
        };
        let key = DriveKey::Disks(disks.iter().map(|disk| disk.disk).collect::<BTreeSet<u64>>());
        Ok(Drive { key, kind, label, identity: identity_of(disks) })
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
    use super::types::Kind;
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
    pub(super) fn disk_fact(disk: u64, bus: Option<i32>, seek_penalty: Option<bool>) -> DiskFact {
        match bus {
            Some(bus) if !OPAQUE_BUSES.contains(&bus) => {
                let kind = match seek_penalty {
                    Some(true) => Kind::Rotational,
                    // A USB bridge reports "no seek penalty" for a spinning disk, so that answer makes no flash disk.
                    Some(false) if bus != BUS_USB => Kind::Solid,
                    _ => Kind::Unknown,
                };
                DiskFact { disk, opaque: false, kind, identity: None }
            }
            _ => DiskFact { disk, opaque: true, kind: Kind::Unknown, identity: None },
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
}

#[cfg(windows)]
mod windows {
    use super::facts::{DiskFact, drive_of_disks};
    use super::types::Drive;
    use super::windows_facts as wf;
    use crate::native::Unit;
    use std::ffi::c_void;
    use std::io;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::Path;
    use std::ptr;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetVolumeNameForVolumeMountPointW,
        IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, OPEN_EXISTING,
    };
    use windows_sys::Win32::Storage::Vhd::{
        GET_STORAGE_DEPENDENCY_FLAG_HOST_VOLUMES, GetStorageDependencyInformation, STORAGE_DEPENDENCY_INFO,
        STORAGE_DEPENDENCY_INFO_TYPE_2, STORAGE_DEPENDENCY_INFO_VERSION_2,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{
        IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, StorageDeviceProperty, StorageDeviceSeekPenaltyProperty,
    };

    /// `ERROR_MORE_DATA`: the output buffer was too small for the answer.
    const ERROR_MORE_DATA: i32 = 234;

    /// How many host volumes a virtual disk may sit on, one below the other, before its disk is taken as opaque.
    const MAX_HOST_DEPTH: u8 = 8;

    /// The size of the buffer `GetStorageDependencyInformation` answers in: a header and a few entries.
    const HOST_BUF: usize = 16 * 1024;

    pub(super) fn of(path: &Path) -> io::Result<Drive> {
        let units: Vec<Unit> = path.as_os_str().encode_wide().collect();
        // The volume root with its separator, as `GetVolumePathNameW` gives it (`E:\`).
        let root = crate::volume::volume_root(&units)?;
        let guid = volume_guid(&root)?;
        let disks = disks_of_volume(guid.trim_end_matches('\\'), 0)?;
        let text = String::from_utf16_lossy(&root);
        let label =
            if text.len() == 3 && text.ends_with(":\\") { text.trim_end_matches('\\').to_string() } else { guid };
        drive_of_disks(label, &disks)
    }

    /// The facts of the disks the volume at `guid` (a volume GUID path, without its separator) is on. A file-backed
    /// virtual disk is not a disk of its own: its reads land on the volume its backing file is on, so that host volume's
    /// disks stand for it, recursively. A host that is itself opaque leaves the disk opaque.
    fn disks_of_volume(guid: &str, depth: u8) -> io::Result<Vec<DiskFact>> {
        // The volume by its GUID path, which the drive letter and a folder mount both resolve to.
        let volume = open(guid)?;
        let mut disks = Vec::new();
        for number in disk_numbers(&volume)? {
            let (fact, file_backed) = fact_of_disk(number)?;
            if file_backed && depth < MAX_HOST_DEPTH {
                if let Some(host) = host_volume(&volume)? {
                    disks.extend(disks_of_volume(&host, depth + 1)?);
                    continue;
                }
            }
            disks.push(fact);
        }
        Ok(disks)
    }

    /// The volume GUID path of the host the virtual disk on `volume` is backed by, or `None` when the call names no host
    /// (`GetStorageDependencyInformation` from the volume's handle, with `HOST_VOLUMES`: one entry per ancestor, the first
    /// naming the host volume). A failed call is `None` too, so the disk stays opaque, as a failed query does elsewhere.
    fn host_volume(volume: &OwnedHandle) -> io::Result<Option<String>> {
        // `u64` storage, so the structure is 8-byte aligned; the call writes its strings into the same buffer.
        let mut buf = vec![0u64; HOST_BUF / size_of::<u64>()];
        let info = buf.as_mut_ptr().cast::<STORAGE_DEPENDENCY_INFO>();
        // SAFETY: `info` points to `HOST_BUF` writable bytes, aligned for the structure's `u64` fields; setting its version
        // is the request the call reads.
        unsafe { (*info).Version = STORAGE_DEPENDENCY_INFO_VERSION_2 };
        let mut used = 0u32;
        let size = u32::try_from(HOST_BUF).map_err(io::Error::other)?;
        // SAFETY: the handle is open for the volume; `info` and `used` are valid for the sizes given.
        let code = unsafe {
            GetStorageDependencyInformation(
                volume.as_raw_handle(),
                GET_STORAGE_DEPENDENCY_FLAG_HOST_VOLUMES,
                size,
                info,
                &mut used,
            )
        };
        if code != 0 {
            tracing::trace!(error = code, "drive.host_volume_failed");
            return Ok(None);
        }
        // SAFETY: the call succeeded, so `info` holds its header and `NumberEntries` version-2 entries, within `HOST_BUF`
        // (checked below), and each entry's strings are in the buffer.
        let count = usize::try_from(unsafe { (*info).NumberEntries }).map_err(io::Error::other)?;
        let entry_size = size_of::<STORAGE_DEPENDENCY_INFO_TYPE_2>();
        let header = size_of::<STORAGE_DEPENDENCY_INFO>();
        if count.checked_mul(entry_size).and_then(|n| n.checked_add(header)).is_none_or(|n| n > HOST_BUF) {
            return Err(io::Error::other("the storage dependency answer does not fit its buffer"));
        }
        // SAFETY: as above; the entries follow the header in the union's storage.
        let first = unsafe { ptr::addr_of!((*info).Anonymous).cast::<STORAGE_DEPENDENCY_INFO_TYPE_2>() };
        for i in 0..count {
            // SAFETY: `i` is below `count`, and the bound above keeps the entry inside the buffer.
            let host = unsafe { (*first.add(i)).HostVolumeName };
            if !host.is_null() {
                // SAFETY: `host` points at a NUL-terminated string in the buffer, which lives until this function returns.
                return Ok(Some(unsafe { wide_string(host) }));
            }
        }
        Ok(None)
    }

    /// The NUL-terminated UTF-16 string at `text`.
    ///
    /// # Safety
    /// `text` points at a NUL-terminated UTF-16 string that stays valid for the call.
    unsafe fn wide_string(text: *const u16) -> String {
        let mut len = 0;
        // SAFETY: the caller's string is NUL-terminated, so the scan stops within it.
        while unsafe { *text.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: `len` units from `text` are valid, as the scan read them.
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) })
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
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        Ok(String::from_utf16_lossy(name.get(..end).unwrap_or_default()))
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
        for size in [1024usize, 64 * 1024] {
            let mut buf = vec![0u8; size];
            match control(volume, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, None, &mut buf) {
                Ok(n) => return wf::parse_extents(buf.get(..n).unwrap_or_default()),
                Err(e) if e.raw_os_error() == Some(ERROR_MORE_DATA) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("the volume has more disks than the probe's buffer holds"))
    }

    /// The fact about physical disk `number`, and whether the disk is a file-backed virtual disk. The disk can't be opened:
    /// an error, so the volume is unknown. A failed bus or seek-penalty query is not an error: the disk's kind is unknown,
    /// or the disk is opaque.
    fn fact_of_disk(number: u32) -> io::Result<(DiskFact, bool)> {
        let disk = open(&format!(r"\\.\PhysicalDrive{number}"))?;
        let mut bus_buf = vec![0u8; 1024];
        let bus_query = query(StorageDeviceProperty);
        let descriptor = match control(&disk, IOCTL_STORAGE_QUERY_PROPERTY, Some(bus_query.as_slice()), &mut bus_buf) {
            Ok(n) => Some(bus_buf.get(..n).unwrap_or_default()),
            Err(e) => {
                tracing::trace!(disk = number, error = %e, "drive.bus_query_failed");
                None
            }
        };
        let bus = descriptor.and_then(wf::parse_bus);
        let identity = descriptor.and_then(wf::parse_identity);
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
        Ok((DiskFact { identity: if fact.opaque { None } else { identity }, ..fact }, file_backed))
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
    use super::types::{Drive, Kind};
    use std::fs;
    use std::io;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    /// The sysfs root the system's devices are looked up under.
    const SYSFS: &str = "/sys";

    /// How deep the device stack may nest (a dm device over a dm device over a disk, and so on).
    const MAX_DEPTH: u8 = 8;

    pub(super) fn of(path: &Path) -> io::Result<Drive> {
        let dev = fs::metadata(path)?.dev();
        drive_of_dev(Path::new(SYSFS), dev)
    }

    /// The drive of the block device `dev` (a `dev_t`), found under `sysfs`.
    pub(super) fn drive_of_dev(sysfs: &Path, dev: u64) -> io::Result<Drive> {
        if major(dev) == 0 {
            // Btrfs, overlayfs, ZFS and the like report no block device of their own.
            return Err(io::Error::new(io::ErrorKind::Unsupported, "the file system has no block device"));
        }
        let top = sysfs.join("dev").join("block").join(format!("{}:{}", major(dev), minor(dev)));
        let mut disks = Vec::new();
        facts_in(&top, 0, &mut disks)?;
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

    /// The whole disks under the block device at `dir`: a partition's disk, each slave of a device-mapper or md device,
    /// or the device itself, when it is a disk. A virtual device with no slaves is opaque.
    fn facts_in(dir: &Path, depth: u8, out: &mut Vec<DiskFact>) -> io::Result<()> {
        if depth > MAX_DEPTH {
            return Err(io::Error::other("the device stack is too deep"));
        }
        let real = fs::canonicalize(dir)?;
        let slaves = real.join("slaves");
        if slaves.is_dir() {
            let mut any = false;
            for entry in fs::read_dir(&slaves)? {
                any = true;
                facts_in(&entry?.path(), depth + 1, out)?;
            }
            if any {
                return Ok(());
            }
        }
        let dev = read_dev(&real)?;
        let text = real.to_string_lossy();
        if text.contains("/devices/virtual/") {
            out.push(DiskFact { disk: dev, opaque: true, kind: Kind::Unknown, identity: None });
            return Ok(());
        }
        // A partition is told from a disk by its sysfs entry; a check that fails is an error, as `read_dev` above is.
        if let Some(parent) = partition_parent(real.join("partition").try_exists(), real.parent())? {
            return facts_in(parent, depth + 1, out);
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
        let identity = identity_in(&real.join("device"));
        out.push(DiskFact { disk: dev, opaque: false, kind: kind_of(rotational.as_deref(), usb), identity });
        Ok(())
    }

    /// A whole disk's identity from its sysfs `device` folder: its `vendor` and `model`, and its `serial`, or its
    /// `wwid` where it has no serial (SCSI and NVMe disks give one or the other). `None` with neither.
    fn identity_in(device: &Path) -> Option<u64> {
        let read = |name: &str| fs::read_to_string(device.join(name)).unwrap_or_default();
        let serial = read("serial");
        let serial = if serial.trim().is_empty() { read("wwid") } else { serial };
        super::types::disk_identity(&read("vendor"), &read("model"), &serial)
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
        use super::super::{DriveKey, Drives, SystemDrives};
        use super::*;

        /// A fake sysfs: a disk `sda` with a partition `sda1`, a device-mapper device over the partition, a loop device,
        /// and a USB disk; then a solid disk `sdc` and a spinning disk `sdd`, and a device-mapper device `dm-1` over both.
        /// Its `dev/block` links point at each, as sysfs has them.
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
            fs::create_dir_all(root.join("dev/block")).unwrap();
            for (link, target) in [
                ("8:0", "devices/pci/block/sda"),
                ("8:1", "devices/pci/block/sda/sda1"),
                ("253:0", "devices/virtual/block/dm-0"),
                ("7:0", "devices/virtual/block/loop0"),
                ("8:16", "devices/pci/usb1/1-1/block/sdb"),
                ("8:32", "devices/pci/block/sdc"),
                ("8:48", "devices/pci/block/sdd"),
                ("253:1", "devices/virtual/block/dm-1"),
            ] {
                std::os::unix::fs::symlink(root.join(target), root.join("dev/block").join(link)).unwrap();
            }
            root
        }

        #[test]
        fn a_whole_disk_is_its_own_drive_and_its_kind_is_read() {
            let drive = drive_of_dev(&sysfs(), makedev(8, 0)).unwrap();
            assert_eq!(drive.key, DriveKey::Disks([makedev(8, 0)].into_iter().collect()));
            assert_eq!(drive.kind, Kind::Rotational);
            assert_eq!(drive.label, "sda");
        }

        // A disk's identity is its vendor, model and serial (its wwid, with no serial), the same through a partition and
        // a device-mapper device over it; a disk with neither (the USB disk here) has none.
        #[test]
        fn a_disk_with_a_wwid_has_an_identity_and_one_without_has_none() {
            let sysfs = sysfs();
            let expected = super::super::types::disk_identity("ATA", "ST8000NM", "naa.5000c500a1b2c3d4");
            assert!(expected.is_some());
            assert_eq!(drive_of_dev(&sysfs, makedev(8, 0)).unwrap().identity, expected);
            assert_eq!(drive_of_dev(&sysfs, makedev(8, 1)).unwrap().identity, expected, "through the partition");
            assert_eq!(drive_of_dev(&sysfs, makedev(253, 0)).unwrap().identity, expected, "through device-mapper");
            assert_eq!(drive_of_dev(&sysfs, makedev(8, 16)).unwrap().identity, None);
        }

        #[test]
        fn a_partition_is_on_its_disk() {
            let drive = drive_of_dev(&sysfs(), makedev(8, 1)).unwrap();
            assert_eq!(drive.key, DriveKey::Disks([makedev(8, 0)].into_iter().collect()));
            assert_eq!(drive.kind, Kind::Rotational);
            assert_eq!(drive.label, "sda1");
        }

        #[test]
        fn a_device_mapper_device_is_on_the_disks_under_it() {
            let drive = drive_of_dev(&sysfs(), makedev(253, 0)).unwrap();
            assert_eq!(drive.key, DriveKey::Disks([makedev(8, 0)].into_iter().collect()));
            assert_eq!(drive.kind, Kind::Rotational);
            assert_eq!(drive.label, "dm-0");
        }

        #[test]
        fn a_virtual_device_with_no_disk_is_opaque() {
            let drive = drive_of_dev(&sysfs(), makedev(7, 0)).unwrap();
            assert_eq!(drive.key, DriveKey::Opaque);
            assert_eq!(drive.kind, Kind::Unknown);
        }

        #[test]
        fn a_usb_disk_does_not_make_its_no_rotation_a_flash_disk() {
            let drive = drive_of_dev(&sysfs(), makedev(8, 16)).unwrap();
            assert_eq!(drive.key, DriveKey::Disks([makedev(8, 16)].into_iter().collect()));
            assert_eq!(drive.kind, Kind::Unknown);
        }

        #[test]
        fn a_file_system_with_no_block_device_is_unsupported() {
            let error = drive_of_dev(&sysfs(), makedev(0, 5)).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        }

        #[test]
        fn a_device_missing_from_sysfs_is_an_error() {
            assert!(drive_of_dev(&sysfs(), makedev(9, 9)).is_err());
        }

        #[test]
        fn a_device_mapper_over_two_disks_is_on_both_in_one_key() {
            let drive = drive_of_dev(&sysfs(), makedev(253, 1)).unwrap();
            assert_eq!(drive.key, DriveKey::Disks([makedev(8, 32), makedev(8, 48)].into_iter().collect()));
            assert_eq!(drive.kind, Kind::Rotational, "the spinning disk makes the volume spinning");
            assert_eq!(drive.label, "dm-1");
        }

        #[test]
        fn a_disk_with_no_rotation_is_solid_and_one_with_rotation_is_rotational() {
            assert_eq!(drive_of_dev(&sysfs(), makedev(8, 32)).unwrap().kind, Kind::Solid);
            assert_eq!(drive_of_dev(&sysfs(), makedev(8, 48)).unwrap().kind, Kind::Rotational);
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
                let error = drive_of_dev(&sysfs(), makedev(0, minor)).unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::Unsupported, "minor {minor}");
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
    use super::windows_facts as wf;
    use super::*;

    /// A disk of identity `disk + 1000`.
    fn disk(disk: u64, kind: Kind) -> DiskFact {
        DiskFact { disk, opaque: false, kind, identity: Some(disk + 1000) }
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
        let unknown = DiskFact { identity: None, ..disk(3, Kind::Solid) };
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

    fn key(disks: &[u64]) -> DriveKey {
        DriveKey::Disks(disks.iter().copied().collect())
    }

    #[test]
    fn volumes_that_share_a_disk_are_one_drive_and_an_opaque_one_is_its_own() {
        let keys = [key(&[1]), key(&[1, 2]), key(&[3]), DriveKey::Opaque, DriveKey::Opaque, key(&[2]), key(&[4])];
        assert_eq!(same_drive(&keys), vec![0, 0, 2, 3, 3, 0, 6]);
    }

    #[test]
    fn a_spanned_volume_is_as_spinning_as_its_most_spinning_disk() {
        let drive = drive_of_dev_facts(&[disk(1, Kind::Rotational), disk(2, Kind::Solid)]).unwrap();
        assert_eq!((drive.key, drive.kind), (key(&[1, 2]), Kind::Rotational));
    }

    #[test]
    fn a_solid_disk_and_an_unknown_one_are_unknown() {
        let drive = drive_of_dev_facts(&[disk(1, Kind::Solid), disk(2, Kind::Unknown)]).unwrap();
        assert_eq!(drive.kind, Kind::Unknown);
        let drive = drive_of_dev_facts(&[disk(1, Kind::Solid)]).unwrap();
        assert_eq!(drive.kind, Kind::Solid);
    }

    #[test]
    fn a_volume_with_a_hidden_disk_is_opaque() {
        let hidden = DiskFact { disk: 2, opaque: true, kind: Kind::Unknown, identity: None };
        let drive = drive_of_dev_facts(&[disk(1, Kind::Solid), hidden]).unwrap();
        assert_eq!((drive.key, drive.kind), (DriveKey::Opaque, Kind::Unknown));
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
            assert_eq!(drive.key, DriveKey::Opaque, "bus {bus}");
        }
        for bus in physical {
            let drive = drive_of_dev_facts(&[wf::disk_fact(1, Some(bus), Some(true))]).unwrap();
            assert_eq!(drive.key, key(&[1]), "bus {bus}");
        }
        assert_eq!(drive_of_dev_facts(&[wf::disk_fact(1, None, None)]).unwrap().key, DriveKey::Opaque, "no bus answer");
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
    use super::{Drives, SystemDrives};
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
            let _ = diskpart(&self.dir, "detach", &commands);
        }
    }

    /// A virtual disk made on C: and mounted in a folder of C: is on its host's drive: the drive of a path on the VHD is the
    /// drive of a path on the host, with the host's identity and not the opaque virtual disk's (step 1, the VHD placement).
    #[test]
    #[ignore = "elevated shell and a test VHD"]
    fn elevated_vhd_root_is_its_hosts_drive() {
        let dir = std::env::temp_dir().join(format!("pg-vhd-placement-{}", std::process::id()));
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
        let host = SystemDrives.of(&dir).unwrap();
        let placed = SystemDrives.of(&mount).unwrap();
        assert_eq!(placed.key, host.key, "the virtual disk's root is on its host's drive");
        assert_eq!(placed.identity, host.identity, "the host's identity, not an opaque virtual disk's");
        drop(attached);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A virtual disk inside another virtual disk is on its host's drive, through the outer one: the inner disk's host is
    /// the outer volume, whose disk is itself a file-backed virtual disk on C:, so the drive of the inner root is C:'s.
    #[test]
    #[ignore = "elevated shell and a test VHD"]
    fn elevated_nested_vhd_root_is_its_hosts_drive() {
        let dir = std::env::temp_dir().join(format!("pg-vhd-nested-{}", std::process::id()));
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
        let outer_guard = Attached { dir: dir.clone(), vhd: outer.clone() };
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
        let inner_guard = Attached { dir: dir.clone(), vhd: inner.clone() };
        let host = SystemDrives.of(&dir).unwrap();
        let nested = SystemDrives.of(&inner_mount).unwrap();
        assert_eq!(nested.key, host.key, "the inner disk's root is on C:, through the outer disk");
        assert_eq!(nested.identity, host.identity, "the host's identity, not a virtual disk's");
        drop(inner_guard);
        drop(outer_guard);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
