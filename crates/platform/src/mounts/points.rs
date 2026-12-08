//! The entries of a mount listing: a mount point (`MountPoint`), a volume as the system lists it (`Listed`), the identity the
//! reader reads for it (`Identity`), what an identity read finds (`Probe`), why a mount is refused (`Refusal`), and the
//! parse of a Linux mountinfo into listings. The table (`table`), the reader (`reader`) and the platform listings (`linux`,
//! `windows`, `unsupported`) all use these, so this is a leaf: none of them is named back from here.

#[cfg(any(target_os = "linux", test))]
use std::path::Path;

use pg_model::name::Name;
use pg_model::rules::Path as RulePath;
#[cfg(any(target_os = "linux", test))]
use pg_model::rules::PathRules;

#[cfg(any(target_os = "linux", test))]
use super::label::display_label;
use super::source::ReadKey;

/// A place a volume is mounted at, and the place on the volume it shows there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountPoint {
    /// Where it is mounted: a drive (`D:`, no parts) or a folder of another volume.
    pub at: RulePath,
    /// The place on the volume the mount shows (no anchor): the volume's root, except for a Linux bind mount of one of
    /// its folders.
    pub shows: RulePath,
}

impl MountPoint {
    /// A mount of the whole volume at `at`.
    pub fn whole(at: RulePath) -> MountPoint {
        MountPoint { at, shows: RulePath { anchor: Name::from_raw(b""), parts: Vec::new() } }
    }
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

/// A mount as the system lists it, before its volume's identity is read: what the listing knows of the mount, and the key
/// its identity is cached under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// The system's name of the volume (`\\?\Volume{GUID}\` on Windows; empty on Linux).
    pub guid_path: String,
    /// Where the volume is mounted, with the place each mount shows.
    pub points: Vec<MountPoint>,
    /// The identity-cache key of this volume instance (see [`ReadKey`]).
    pub key: ReadKey,
    /// The device the mount is on, as the listing reports it (Linux: `major:minor` from mountinfo, packed as
    /// `major << 32 | minor`). `None` where the listing has none (Windows). An identity read checks that the mount point is
    /// on this device: a mount covered by a later mount of the same point is not attributed.
    pub device: Option<u64>,
    /// The file system type (Linux: from mountinfo; empty on Windows).
    pub fstype: String,
    /// A refusal the listing already settles, with no identity read: an automount point (`autofs`), which the system mounts
    /// on first use, so reading it would mount it.
    pub preset: Option<Refusal>,
}

/// What a volume's identity read finds: its stable serial, the device it is on, and its label (cleaned with
/// `display_label`) when it has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// The volume's stable identity: its serial, as a scan reads it from a folder on it.
    pub volume: u64,
    /// The device the identity was read from, where the platform has one (Linux: the device of the mount point).
    pub device: Option<u64>,
    /// The volume's label, cleaned, `None` when it has none.
    pub label: Option<String>,
}

/// What an identity read found for one listed mount.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Probe {
    /// A volume, with its identity.
    Identified(Identity),
    /// A mount with no stable identity of its own: a file system without file IDs, or a mount point that another mount
    /// covers. A folder under it is located nowhere.
    NoIdentity,
    /// Not a volume at all (a pseudo file system): left out of the table, and not refused.
    Skipped,
}

/// The device a mountinfo `major:minor` pair names, packed as `major << 32 | minor`. `None` when the text is not a pair.
#[cfg(any(target_os = "linux", test))]
pub(super) fn packed_device(text: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(text).ok()?;
    let (major, minor) = text.split_once(':')?;
    Some((u64::from(major.parse::<u32>().ok()?) << 32) | u64::from(minor.parse::<u32>().ok()?))
}

/// A device number as `stat` gives it (the kernel's encoding, see `makedev(3)`), packed as `major << 32 | minor`: the same
/// form [`packed_device`] reads from mountinfo, so the two compare.
#[cfg(any(target_os = "linux", test))]
pub(super) fn packed_from_dev(dev: u64) -> u64 {
    // glibc's gnu_dev_major and gnu_dev_minor: the low bits at 8 and 0, the high bits of each at 32 and 12.
    let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & 0xffff_f000);
    let minor = (dev & 0xff) | ((dev >> 12) & 0xffff_ff00);
    (major << 32) | minor
}

/// The label udev recorded for the device `packed` (`major << 32 | minor`), read from its database file in `folder`
/// (`b<major>:<minor>`). The `E:ID_FS_LABEL=` line, with its `\xNN` escapes read back. `None` when there is none.
#[cfg(any(target_os = "linux", test))]
pub(super) fn udev_label(folder: &Path, packed: u64) -> Option<String> {
    let (major, minor) = (packed >> 32, packed & 0xffff_ffff);
    let text = std::fs::read(folder.join(format!("b{major}:{minor}"))).ok()?;
    let line = text.split(|&b| b == b'\n').find_map(|line| line.strip_prefix(b"E:ID_FS_LABEL="))?;
    let label = String::from_utf8_lossy(&unescape_hex(line)).into_owned();
    let cleaned = display_label(&label);
    (!cleaned.is_empty()).then_some(cleaned)
}

/// A udev value with its `\xNN` escapes read back (udev writes a space as `\x20`).
#[cfg(any(target_os = "linux", test))]
fn unescape_hex(field: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(field.len());
    let mut i = 0;
    while let Some(&b) = field.get(i) {
        let code = field.get(i + 2..i + 4).filter(|_| field.get(i + 1) == Some(&b'x'));
        match code.and_then(|d| std::str::from_utf8(d).ok()).and_then(|d| u8::from_str_radix(d, 16).ok()) {
            Some(byte) if b == b'\\' => {
                out.push(byte);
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

/// The mounts a `/proc/self/mountinfo` text lists: each line's mount point (field 5) showing its root (field 4), both
/// with their octal escapes (`\040` for a space) read back, its device (field 3), and its key from the id, device, root,
/// point, file system type and source. The optional fields between the options and the `-` separator are skipped, so a
/// line with any number of them reads. A line that doesn't read is left out.
#[cfg(any(target_os = "linux", test))]
pub(super) fn parse_mountinfo(text: &[u8]) -> Vec<Listed> {
    let posix = PathRules::Posix;
    text.split(|&b| b == b'\n')
        .filter_map(|line| {
            let fields: Vec<&[u8]> = line.split(|&b| b == b' ').collect();
            let id = *fields.first()?;
            let device_text = *fields.get(2)?;
            let root = unescape(fields.get(3)?);
            let point = unescape(fields.get(4)?);
            // The optional fields end at a lone `-`; the file system type and the source follow it.
            let separator = fields.iter().skip(5).position(|f| *f == b"-")? + 5;
            let fstype = *fields.get(separator + 1)?;
            let source = *fields.get(separator + 2)?;
            let shows = posix.parse_bytes(&root)?;
            let at = posix.parse_bytes(&point)?;
            let key = ReadKey::mount(id, device_text, &root, &point, fstype, &unescape(source));
            Some(Listed {
                guid_path: String::new(),
                points: vec![MountPoint { at, shows }],
                key,
                device: packed_device(device_text),
                fstype: String::from_utf8_lossy(fstype).into_owned(),
                preset: (fstype == b"autofs").then_some(Refusal::Automount),
            })
        })
        .collect()
}

/// A mountinfo field with its octal escapes (`\040` for a space) read back.
#[cfg(any(target_os = "linux", test))]
pub(super) fn unescape(field: &[u8]) -> Vec<u8> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_pair_packs_major_and_minor() {
        assert_eq!(packed_device(b"8:1"), Some((8 << 32) | 1));
        assert_eq!(packed_device(b"8"), None);
        assert_eq!(packed_device(b"a:b"), None);
    }

    #[test]
    fn a_mountinfo_line_gives_the_key_from_its_fields() {
        let line = b"36 22 8:2 /data/photos /srv/my\\040photos rw - ext4 /dev/sdb1 rw\n";
        let listed = parse_mountinfo(line);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].device, Some((8 << 32) | 2));
        assert_eq!(
            listed[0].key,
            ReadKey::mount(b"36", b"8:2", b"/data/photos", b"/srv/my photos", b"ext4", b"/dev/sdb1"),
            "the key holds the unescaped fields, the paths the line names"
        );
    }

    #[test]
    fn an_automount_line_is_settled_by_the_listing_and_carries_its_file_system_type() {
        let text = b"50 26 0:30 / /auto rw,relatime - autofs systemd-1 rw\n\
                     51 26 8:3 / /data rw - ext4 /dev/sdc1 rw\n";
        let listed = parse_mountinfo(text);
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].preset, Some(Refusal::Automount), "an autofs point is never read");
        assert_eq!(listed[0].fstype, "autofs");
        assert_eq!(listed[1].preset, None, "an ordinary mount is read");
        assert_eq!(listed[1].fstype, "ext4");
    }

    #[test]
    fn a_stat_device_packs_to_the_same_pair_mountinfo_names() {
        // makedev(8, 1) is 0x801 in the kernel's encoding; a large minor spills into the high bits.
        assert_eq!(packed_from_dev(0x801), packed_device(b"8:1").unwrap());
        // major 0x1234, minor 0xabcd, in the kernel's encoding: the low byte of the minor, the major's low 12 bits at 8,
        // the minor's rest at 12, and the major's rest at 32.
        let dev = 0xcd | (0x234 << 8) | (0xab00 << 12) | (0x1000u64 << 32);
        assert_eq!(packed_from_dev(dev), (0x1234u64 << 32) | 0xabcd);
        assert_eq!(packed_from_dev(0), 0);
    }

    #[test]
    fn udev_gives_the_label_of_the_device_from_its_database_file() {
        let folder = crate::testing::run_folder("scratch_platform", "udev").unwrap();
        let packed = packed_device(b"8:17").unwrap();
        std::fs::write(
            folder.join("b8:17"),
            "S:disk/by-label/PHOTOS\nE:ID_FS_TYPE=ext4\nE:ID_FS_LABEL=My\\x20Photos\n",
        )
        .unwrap();
        assert_eq!(udev_label(&folder, packed).as_deref(), Some("My Photos"), "the escape read back, cleaned");
        assert_eq!(udev_label(&folder, packed_device(b"8:18").unwrap()), None, "no database file: no label");
        std::fs::write(folder.join("b8:19"), "E:ID_FS_TYPE=vfat\n").unwrap();
        assert_eq!(udev_label(&folder, packed_device(b"8:19").unwrap()), None, "no label line: none");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn unescape_reads_octal_escapes_and_keeps_other_backslashes() {
        assert_eq!(unescape(b"a\\040b"), b"a b".to_vec());
        assert_eq!(unescape(b"a\\134b"), b"a\\b".to_vec());
        assert_eq!(unescape(b"a\\9b"), b"a\\9b".to_vec(), "not three octal digits: kept");
    }
}
