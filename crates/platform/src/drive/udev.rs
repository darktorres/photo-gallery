//! udev's database entries, as the Linux probe reads a disk's partition table and its partitions' UUIDs (D-L29). A leaf
//! module: it reads the text of an entry and the identities of `types`, and nothing of the probe.

use super::types::{DiskId, parse_guid};
use std::io;

/// The value of `key` in a udev database entry (its `E:KEY=value` lines), trimmed.
pub(super) fn value<'a>(entry: &'a str, key: &str) -> Option<&'a str> {
    entry.lines().find_map(|line| line.strip_prefix("E:")?.strip_prefix(key)?.strip_prefix('=')).map(str::trim)
}

/// The partition table's identity of a whole disk, from its udev entry (`ID_PART_TABLE_TYPE`, `ID_PART_TABLE_UUID`):
/// the GPT disk GUID for a `gpt` table, the MBR signature for a `dos` table (libblkid's PTUUID for DOS is eight hex
/// digits). `None` for no table, for an all-zero identity, and for a table type this probe does not read. A GPT or
/// DOS table whose identity is missing or malformed is an error.
pub(super) fn table_of(entry: &str) -> io::Result<Option<DiskId>> {
    let unreadable = |kind: &str| io::Error::other(format!("a {kind} partition table with no readable identity"));
    match value(entry, "ID_PART_TABLE_TYPE") {
        Some("gpt") => {
            let guid = value(entry, "ID_PART_TABLE_UUID").and_then(parse_guid).ok_or_else(|| unreadable("GPT"))?;
            Ok((guid != 0).then_some(DiskId::Disk(guid)))
        }
        Some("dos") => {
            let signature =
                value(entry, "ID_PART_TABLE_UUID").and_then(hex_signature).ok_or_else(|| unreadable("DOS"))?;
            Ok((signature != 0).then_some(DiskId::Signature(signature)))
        }
        _ => Ok(None),
    }
}

/// A DOS disk signature from its eight hex digits (`0003e1e5`), in either case.
fn hex_signature(text: &str) -> Option<u32> {
    if text.len() == 8 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        u32::from_str_radix(text, 16).ok()
    } else {
        None
    }
}
