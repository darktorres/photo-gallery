//! The entries of a mount listing: a mount point (`MountPoint`), a volume as the system lists it (`Listed`), and the parse
//! of a Linux mountinfo into them. The table (`super`) and the platform listings (`super::linux`, `windows`,
//! `unsupported`) all use these, so this is a leaf: none of them is named back from here.

use pg_model::name::Name;
use pg_model::rules::Path as RulePath;
#[cfg(any(target_os = "linux", test))]
use pg_model::rules::PathRules;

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

/// A mount as the system lists it, before its volume's identity is read.
pub(super) struct Listed {
    pub(super) guid_path: String,
    pub(super) label: String,
    pub(super) points: Vec<MountPoint>,
}

/// The mounts a `/proc/self/mountinfo` text lists: each line's mount point (field 5) showing its root (field 4), both
/// with their octal escapes (`\040` for a space) read back. A line that doesn't read is left out.
#[cfg(any(target_os = "linux", test))]
pub(super) fn parse_mountinfo(text: &[u8]) -> Vec<Listed> {
    let posix = PathRules::Posix;
    text.split(|&b| b == b'\n')
        .filter_map(|line| {
            let mut fields = line.split(|&b| b == b' ');
            let shows = posix.parse_bytes(&unescape(fields.nth(3)?))?;
            let at = posix.parse_bytes(&unescape(fields.next()?))?;
            Some(Listed { guid_path: String::new(), label: String::new(), points: vec![MountPoint { at, shows }] })
        })
        .collect()
}

/// A mountinfo field with its octal escapes (`\040` for a space) read back.
#[cfg(any(target_os = "linux", test))]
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
