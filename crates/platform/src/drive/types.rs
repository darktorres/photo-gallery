//! The drive's vocabulary: what a drive is, and how it is asked about. A leaf module: the probes of each platform
//! (`facts`, `windows_facts`, `windows`, `linux`) import these types from here, and the drive module re-exports them, so
//! no probe needs the drive module itself (which calls the probes).

use std::fmt;
use std::io;
use std::path::Path;
use std::str::FromStr;

/// What kind of drive a volume is on. A spinning disk is read by one stream at a time; a flash disk takes many reads
/// in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A spinning disk: it has a seek penalty.
    Rotational,
    /// A flash disk: no seek penalty.
    Solid,
    /// Not known. A USB bridge reports "no seek penalty" for a spinning disk, and a failed query says nothing; both are
    /// read as a spinning disk.
    Unknown,
}

/// One member of a drive's key: a physical disk, named by the strongest identity the probe can read for it (D-L29,
/// D-L22, D-L11). Two keys are one drive when they share a member (`DriveKey::shares_disk`). The forms, in the order the
/// probe prefers them:
///
/// - [`DiskId::Identity`]: a disk with a serial number (`disk_identity`). It names the disk across a restart and a replug.
/// - [`DiskId::Disk`]: a disk with no serial number, named by its partition table's own identity: the GPT disk GUID. A
///   reformat of a volume does not change it.
/// - [`DiskId::Signature`]: a disk with no serial number and an MBR partition table, named by the MBR disk signature. A
///   32-bit value, so it is never equal to a GUID.
/// - [`DiskId::Volume`]: the fallback where the disk's own identity is not there (a disk with no partition table): a
///   volume on the disk, by its GUID (Windows) or its partition UUID (Linux). The key then holds every volume of the disk,
///   so two volumes of one spindle are one drive (D-L22).
///
/// A disk number is never a member: it is only how a disk is read, and it changes when a disk is plugged in again.
///
/// The text form (`Display`, `FromStr`) is what the catalog stores: `serial:<16 hex>`, `disk:<guid>`, `signature:<8 hex>`
/// and `volume:<guid>`, with a GUID in lowercase `8-4-4-4-12` form. The form is part of the stored data; it does not change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DiskId {
    /// The disk's serial-based identity (`Drive::identity`'s value for one disk).
    Identity(u64),
    /// The GPT disk GUID of a disk with no serial number, as its 128-bit value.
    Disk(u128),
    /// The MBR disk signature of a disk with no serial number and no GPT.
    Signature(u32),
    /// A volume's GUID (Windows) or partition UUID (Linux), of a disk with no identity of its own (the fallback of D-L29).
    Volume(u128),
}

/// Why no lane reads a volume ([`DriveKey::Unsupported`]). The words the user sees are the front end's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Unsupported {
    /// A network share: it has no local disk to join (D-L9).
    NetworkShare,
    /// A file-backed virtual disk: its reads land on the volume its backing file is on, which is not a disk the probe can
    /// join (D-L10).
    FileBacked,
    /// A disk whose backing can't be seen: a virtual disk, Storage Spaces, a RAID controller, iSCSI, or an unknown bus.
    Opaque,
    /// A file system with no block device of its own (btrfs, ZFS, overlay; D-L18).
    NoBlockDevice,
}

/// The physical disks behind a volume. Volumes that share a disk share a drive. A volume whose drive can't be joined to
/// any lane is [`DriveKey::Unsupported`], with the reason.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DriveKey {
    /// The disks, each by its [`DiskId`]. A disk with a serial number is its [`DiskId::Identity`]; one without is its
    /// partition table's identity, or its volumes' when it has none.
    Disks(std::collections::BTreeSet<DiskId>),
    /// A volume that no lane reads, with the reason.
    Unsupported(Unsupported),
}

impl DriveKey {
    /// Whether the two keys have a disk in common: the same drive, for the lanes' matching (`same_drive` joins them
    /// transitively). An unsupported key has no disk, so it shares none.
    pub fn shares_disk(&self, other: &DriveKey) -> bool {
        match (self, other) {
            (DriveKey::Disks(mine), DriveKey::Disks(theirs)) => mine.iter().any(|disk| theirs.contains(disk)),
            _ => false,
        }
    }

    /// The key of the disks of both: the drive of a group of volumes. An unsupported key adds nothing.
    pub fn union(&self, other: &DriveKey) -> DriveKey {
        match (self, other) {
            (DriveKey::Disks(mine), DriveKey::Disks(theirs)) => DriveKey::Disks(mine.union(theirs).copied().collect()),
            (DriveKey::Disks(mine), DriveKey::Unsupported(_)) => DriveKey::Disks(mine.clone()),
            (DriveKey::Unsupported(_), other) => other.clone(),
        }
    }
}

/// The drive a path is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    /// The drive's identity, as the platform keys it.
    pub key: DriveKey,
    /// The kind of drive (fixed, removable, network, and so on).
    pub kind: Kind,
    /// For people: `E:` on Windows (the volume's GUID path when it has no letter), the disk's name on Linux.
    pub label: String,
    /// The drive's identity across restarts: a hash of each disk's vendor, product and serial number (`stable_hash`),
    /// and of their sorted hashes for a drive of several disks. `None` when a disk has no serial number (some USB
    /// bridges), or the drive is opaque: such a drive has no stored profile (`pg_library::tuning`). A disk with no serial
    /// number is still keyed in [`Drive::key`] by its [`DiskId::Disk`], [`DiskId::Signature`] or [`DiskId::Volume`], but
    /// that key is not a serial identity, so this field stays `None` for it. A `DriveKey` is not that: disk numbers and
    /// device numbers change at a restart.
    pub identity: Option<u64>,
}

/// A fixed 64-bit FNV-1a hash of `bytes`: the same on every build and platform (`DefaultHasher` is not stable across Rust
/// versions), so a disk's identity (`Drive::identity`) keys its stored profile across restarts and upgrades.
pub fn stable_hash(bytes: &[u8]) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    bytes.iter().fold(OFFSET, |hash, &byte| (hash ^ u64::from(byte)).wrapping_mul(PRIME))
}

/// A disk's identity from its vendor, product and serial number (`vendor|product|serial`, each trimmed). `None` without
/// a serial number: a disk that can't be told from another of its model has no identity of its own.
pub(crate) fn disk_identity(vendor: &str, product: &str, serial: &str) -> Option<u64> {
    let serial = serial.trim();
    if serial.is_empty() {
        return None;
    }
    Some(stable_hash(format!("{}|{}|{serial}", vendor.trim(), product.trim()).as_bytes()))
}

/// A GUID's canonical text, lowercase `8-4-4-4-12`, of its 128-bit value (its 32 hex digits, most significant first).
pub(super) fn guid_text(guid: u128) -> String {
    // The 32 hex digits, with a dash before digits 8, 12, 16 and 20 (the 8-4-4-4-12 groups).
    let mut text = String::with_capacity(36);
    for (at, digit) in format!("{guid:032x}").chars().enumerate() {
        if matches!(at, 8 | 12 | 16 | 20) {
            text.push('-');
        }
        text.push(digit);
    }
    text
}

/// A GUID's 128-bit value from its text: the `8-4-4-4-12` form, in either case, with or without braces. `None` for any
/// other text. The inverse of [`guid_text`] for its output.
pub(super) fn parse_guid(text: &str) -> Option<u128> {
    let text = text.strip_prefix('{').and_then(|rest| rest.strip_suffix('}')).unwrap_or(text);
    if text.len() != 36 {
        return None;
    }
    for (at, byte) in text.bytes().enumerate() {
        if (byte == b'-') != matches!(at, 8 | 13 | 18 | 23) {
            return None;
        }
    }
    let hex: String = text.chars().filter(|&c| c != '-').collect();
    hex_of(&hex, 32)
}

/// The value of `text` as hex, when it has exactly `digits` hex digits (either case).
fn hex_of(text: &str, digits: usize) -> Option<u128> {
    if text.len() == digits && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        u128::from_str_radix(text, 16).ok()
    } else {
        None
    }
}

/// A [`DiskId`]'s text does not read back: its tag is not one of the four, or its value is not of its form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseDiskIdError(&'static str);

impl fmt::Display for ParseDiskIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not a disk identity: {}", self.0)
    }
}

impl std::error::Error for ParseDiskIdError {}

impl fmt::Display for DiskId {
    /// The stored text: `serial:<16 hex>`, `disk:<guid>`, `signature:<8 hex>` or `volume:<guid>`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DiskId::Identity(identity) => write!(f, "serial:{identity:016x}"),
            DiskId::Disk(guid) => write!(f, "disk:{}", guid_text(*guid)),
            DiskId::Signature(signature) => write!(f, "signature:{signature:08x}"),
            DiskId::Volume(guid) => write!(f, "volume:{}", guid_text(*guid)),
        }
    }
}

impl FromStr for DiskId {
    type Err = ParseDiskIdError;

    /// Reads the text [`Display`](fmt::Display) gives back. Hex digits are read in either case; a GUID's braces are not
    /// accepted here, since the stored form has none.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (tag, value) = text.split_once(':').ok_or(ParseDiskIdError("no tag"))?;
        match tag {
            "serial" => {
                let identity = hex_of(value, 16).and_then(|hex| u64::try_from(hex).ok());
                Ok(DiskId::Identity(identity.ok_or(ParseDiskIdError("serial is not 16 hex digits"))?))
            }
            "disk" => guid_member(value).map(DiskId::Disk),
            "signature" => {
                let signature = hex_of(value, 8).and_then(|hex| u32::try_from(hex).ok());
                Ok(DiskId::Signature(signature.ok_or(ParseDiskIdError("signature is not 8 hex digits"))?))
            }
            "volume" => guid_member(value).map(DiskId::Volume),
            _ => Err(ParseDiskIdError("unknown tag")),
        }
    }
}

/// The GUID of a `disk:` or `volume:` value, which has no braces in its stored form.
fn guid_member(value: &str) -> Result<u128, ParseDiskIdError> {
    if value.starts_with('{') {
        return Err(ParseDiskIdError("a GUID with braces"));
    }
    parse_guid(value).ok_or(ParseDiskIdError("not a GUID"))
}

/// The drive a path is on, as a trait so a caller is tested with a fake.
pub trait Drives {
    /// The drive `path` is on. An error when it can't be told: a network path, a file system with no block device, or a
    /// disk that can't be opened. The caller treats such a drive as unknown.
    fn of(&self, path: &Path) -> io::Result<Drive>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_disk_id_has_its_stored_text_and_reads_back() {
        let cases = [
            (DiskId::Identity(0x0123_4567_89ab_cdef), "serial:0123456789abcdef"),
            (DiskId::Disk(0x1234_5678_9abc_def0_1122_3344_5566_7788), "disk:12345678-9abc-def0-1122-334455667788"),
            (DiskId::Signature(0x2b5c_3d1e), "signature:2b5c3d1e"),
            (DiskId::Volume(0xaaaa_aaaa_0001_4000_8000_0000_0000_0001), "volume:aaaaaaaa-0001-4000-8000-000000000001"),
        ];
        for (id, text) in cases {
            assert_eq!(id.to_string(), text);
            assert_eq!(text.parse::<DiskId>().unwrap(), id, "{text}");
        }
    }

    #[test]
    fn a_stored_guid_reads_in_either_case_and_is_written_lowercase() {
        let upper: DiskId = "disk:12345678-9ABC-DEF0-1122-334455667788".parse().unwrap();
        assert_eq!(upper, DiskId::Disk(0x1234_5678_9abc_def0_1122_3344_5566_7788));
        assert_eq!(upper.to_string(), "disk:12345678-9abc-def0-1122-334455667788");
    }

    #[test]
    fn a_malformed_stored_id_is_an_error() {
        for text in [
            "serial:123",
            "serial:0123456789abcdeg",
            "signature:2b5c3d1",
            "signature:2b5c3d1e0",
            "disk:{12345678-9abc-def0-1122-334455667788}",
            "disk:12345678-9abc-def0-1122-33445566778",
            "disk:12345678x9abc-def0-1122-334455667788",
            "volume:not-a-guid",
            "guid:12345678-9abc-def0-1122-334455667788",
            "no-tag",
        ] {
            assert!(text.parse::<DiskId>().is_err(), "{text}");
        }
    }

    #[test]
    fn guid_text_and_parse_guid_are_inverse_and_braces_are_read() {
        let guid = 0x1234_5678_9abc_def0_1122_3344_5566_7788_u128;
        assert_eq!(parse_guid(&guid_text(guid)), Some(guid));
        assert_eq!(parse_guid("{12345678-9abc-def0-1122-334455667788}"), Some(guid), "braces");
        assert_eq!(parse_guid("12345678-9abc-def0-1122-3344556677"), None, "short");
        assert_eq!(parse_guid("12345678-9abc-def0-1122-3344556677889"), None, "long");
        assert_eq!(parse_guid("1234567809abc-def0-1122-334455667788"), None, "a dash in the wrong place");
    }
}
