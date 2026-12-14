//! A directory listing's entry and a lister's counts: what the two backends of `dir` (`unix` and `windows`) fill in,
//! each with its own `Lister`. A leaf of `dir`: the backends import them from here, and `dir` re-exports them, so their
//! public paths do not change.

use crate::native::Unit;

/// What a `Lister` has done since it was made, for the scan's counts (it reads them at a folder's end and adds what
/// moved): the folders it opened, the reads of a folder's records it made (one `FileIdBothDirectoryInfo` buffer of 64 KiB
/// on Windows, about 500 to 600 entries; one `read_dir` per listing on Unix), the entries it gave, and the entries that
/// vanished while they were listed (Unix: their metadata was gone, so the entry was skipped). Plain counts of the lister's
/// own, which one thread holds: nothing here is shared or locked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ListCounts {
    /// The folders opened for listing (a failed open included).
    pub opens: u64,
    /// The reads of folder records: buffers on Windows, listings on Unix.
    pub reads: u64,
    /// The entries given to the listing's callers.
    pub entries: u64,
    /// The entries that vanished between their listing and their metadata (Unix only; 0 on Windows, whose listing
    /// gives each entry's metadata with its name).
    pub vanished: u64,
}

/// A directory entry as the listing gives it. The name is borrowed from the lister's buffer until the next entry.
pub struct Entry<'a> {
    /// The name as the file system stores it: UTF-16 units on Windows, bytes elsewhere (exact in both).
    pub name: &'a [Unit],
    /// A folder rather than a file. For a link (`reparse`), whether it leads to a folder: Windows gives a junction or a
    /// folder link the directory attribute, and on Unix the link is followed for this alone (one that leads nowhere is
    /// not a folder).
    pub folder: bool,
    /// A reparse point (a junction or a symbolic link): a listing doesn't follow it.
    pub reparse: bool,
    /// The file's identity on its volume (NTFS's file ID, which survives renames and moves). 0 when there is none.
    pub file_id: u64,
    /// The size in bytes.
    pub size: u64,
    /// The last write time in FILETIME ticks: 100 ns since 1601-01-01 UTC.
    pub mtime: i64,
    /// The device the entry is on, as the platform numbers it (Unix: the device number, which the walk maps to the
    /// volume's stable identity with `Lister::map_device`, in walk order; a mount under a folder has another).
    /// `None` where every entry of the folder is on the folder's volume (Windows).
    pub device: Option<u64>,
    /// The creation time in FILETIME ticks; `None` where the file system or the platform doesn't give one (drvfs has
    /// none). Never an error: an unknown creation time is a NULL in the catalog.
    pub created: Option<i64>,
    /// The file attributes as the listing gives them (`FILE_ATTRIBUTE_*` on Windows); 0 where the platform has none
    /// (Unix).
    pub attributes: u32,
    /// The reparse tag, when the entry is a reparse point and the listing gives the tag (Windows: `EaSize` of
    /// `FILE_ID_BOTH_DIR_INFO` holds it when the reparse attribute is set, MS-FSCC 2.4.17); `None` otherwise.
    pub reparse_tag: Option<u32>,
}
