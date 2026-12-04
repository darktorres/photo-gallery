//! The catalog's row ids, as types: a file's (`files.id`), a link's (`links.id`, one of a file's names) and a folder's
//! (`folders.id`). They are SQLite's row numbers, so a file's id can't be passed where a folder's is meant. The catalog binds and reads them as numbers ([`get`]).
//! A file's identity on its volume ([`FileIdentity`]) is the other way a file is named, and it survives moves.
//!
//! [`get`]: FileId::get

use alloc::string::{String, ToString};

/// A file's row in the catalog (`files.id`). Serialized as the number (the preferences' last file, the controller's
/// recordings).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct FileId(i64);

impl FileId {
    /// The id the catalog gives a file.
    pub const fn new(id: i64) -> FileId {
        FileId(id)
    }

    /// The row number, for binding it in a statement or reading it from a row.
    pub const fn get(self) -> i64 {
        self.0
    }

    /// The decimal text of the id, the form a file id crosses the Qt edge in (D29): a string, so it is exact at any
    /// size. [`FileId::parse_decimal`] reads it back.
    pub fn to_decimal(self) -> String {
        self.0.to_string()
    }

    /// The id a decimal text names, if the text is exactly what [`FileId::to_decimal`] gives: an optional `-`, then
    /// digits with no leading zero (`0` alone, never `-0`), in `i64`'s range. Any other form (a `+`, a space, a zero
    /// before the digits) is `None`.
    pub fn parse_decimal(text: &str) -> Option<FileId> {
        let (negative, digits) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let no_leading_zero = digits.bytes().next().is_some_and(|first| first != b'0');
        let canonical = match digits {
            "0" => !negative,
            _ => no_leading_zero && digits.bytes().all(|b| b.is_ascii_digit()),
        };
        if !canonical {
            return None;
        }
        text.parse::<i64>().ok().map(FileId)
    }
}

/// One of a file's names in the catalog (`links.id`): a folder and a name the file is reached by. A file with several
/// hard links has a link for each, and the grid shows an entry for each present one; the file's own data (its rating,
/// turns, analysis and thumbnail) is the file's, shared by its links.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct LinkId(i64);

impl LinkId {
    /// The id the catalog gives a link.
    pub const fn new(id: i64) -> LinkId {
        LinkId(id)
    }

    /// The row number, for binding it in a statement or reading it from a row.
    pub const fn get(self) -> i64 {
        self.0
    }
}

/// A file's identity on its volume: on Windows, the volume's serial number and the file's NTFS file ID; on Unix,
/// the volume and the inode (on Linux the volume is the file system's UUID, `pg_platform::dir`; a volume without one is
/// refused, since a device number can change across a restart). The file ID survives renames and moves, so a moved
/// file keeps its row and its analysis. On NTFS its low 48 bits are the MFT record number, which the
/// catalog reads its files in (`files.file_ref & 0xFFFFFFFFFFFF` in SQL: a locality order, a heuristic that is
/// harmless where the file system doesn't follow it). An inode can be reused after a file is deleted; the size and
/// mtime the catalog also keeps tell the scanner when a row is a different file.
///
/// The volume is 64 bits on both platforms: the NTFS `FileIdInfo` serial, or on Unix the file system's UUID (a volume with
/// none is refused, never keyed by its device number). A 32-bit serial is not unique (two NTFS volumes on one machine can share its low 32 bits), so a catalog from before the
/// 64-bit volume is moved aside and rebuilt, not converted.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct FileIdentity {
    /// The volume the file is on.
    pub volume: u64,
    /// The file's index on its volume (its file reference).
    pub file_index: u64,
}

impl FileIdentity {
    /// The identity of a file on a volume.
    pub const fn new(volume: u64, file_index: u64) -> FileIdentity {
        FileIdentity { volume, file_index }
    }
}

/// What says a file is the same file: its identity, and the size and modification time it had when the catalog last saw
/// it. The identity alone is not enough, since an inode can be reused after a file is deleted; a reused one has other
/// bytes or a later time. Row ids are not used: they mean something only in the catalog that assigned them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct FileStamp {
    /// The file's identity on its volume.
    pub identity: FileIdentity,
    /// The size in bytes.
    pub size: i64,
    /// The modification time (Unix seconds).
    pub mtime: i64,
}

/// A folder's row in the catalog (`folders.id`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct FolderId(i64);

impl FolderId {
    /// The id the catalog gives a folder.
    pub const fn new(id: i64) -> FolderId {
        FolderId(id)
    }

    /// The row number, for binding it in a statement or reading it from a row.
    pub const fn get(self) -> i64 {
        self.0
    }
}

/// A scan's row in the catalog (`scans.id`): the scan a file was last seen by.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct ScanId(i64);

impl ScanId {
    /// The id the catalog gives a scan.
    pub const fn new(id: i64) -> ScanId {
        ScanId(id)
    }

    /// The row number, for binding it in a statement or reading it from a row.
    pub const fn get(self) -> i64 {
        self.0
    }
}

/// A library folder's row in the catalog (`roots.id`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct RootId(i64);

impl RootId {
    /// The id the catalog gives a library folder.
    pub const fn new(id: i64) -> RootId {
        RootId(id)
    }

    /// The row number, for binding it in a statement or reading it from a row.
    pub const fn get(self) -> i64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The round-trip values of the numeric contract (0, 2^31 ± 1, 2^32 + 7, 2^46, 2^48 − 1), and the `i64` edges.
    const VALUES: [i64; 11] = [
        0,
        1,
        2_147_483_647,
        2_147_483_648,
        2_147_483_649,
        4_294_967_303,
        70_368_744_177_664,
        281_474_976_710_655,
        -1,
        i64::MIN,
        i64::MAX,
    ];

    #[test]
    fn a_file_id_is_its_decimal_text_and_back() {
        for v in VALUES {
            let id = FileId::new(v);
            let text = id.to_decimal();
            assert_eq!(text, v.to_string());
            assert_eq!(FileId::parse_decimal(&text), Some(id));
        }
    }

    #[test]
    fn a_decimal_id_is_only_the_canonical_text() {
        for text in ["", "-", "+5", " 5", "05", "-05", "-0", "1x", "1.0", "9223372036854775808", "-9223372036854775809"]
        {
            assert_eq!(FileId::parse_decimal(text), None, "{text:?}");
        }
        assert_eq!(FileId::parse_decimal("0"), Some(FileId::new(0)));
        assert_eq!(FileId::parse_decimal("-9223372036854775808"), Some(FileId::new(i64::MIN)));
    }
}
