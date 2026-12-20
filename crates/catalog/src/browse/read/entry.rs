//! What a grid entry is read from: the columns, the joins they need, the statements of single entries, and the `Entry` a row
//! of them makes. The list's reads (`grid`, its pieces, the pool) and the filters' counts all read through it, and it reads
//! through none of them.

use pg_model::grid::{Borders, Entry};
use pg_model::ids::{FileId, LinkId};
use pg_model::orientation::Orientation;
use pg_model::rating::Rating;
use pg_model::turns::Turns;
use pg_model::verdict::Verdict;

/// What an `Entry` is read from (`entry_from_row`), with `l` the link and `f` its file. Macros for the statements that are
/// constants, constants for those made at run time.
macro_rules! entry_columns {
    () => {
        "l.id, f.id, f.mtime, coalesce(a.width, 0), coalesce(a.height, 0), a.duration_ms, l.ext,
    f.turns, coalesce(w.value, 0), r.rating, coalesce(a.frames, 1), coalesce(a.orientation, 1),
    a.cut_left, a.cut_top, a.cut_right, a.cut_bottom, m.file_id IS NOT NULL, f.turns_queued,
    coalesce(a.exif_orientation, a.orientation, 1), f.content_gen, v.verdict, x.file_id IS NOT NULL, fo.volume"
    };
}

pub(super) const ENTRY_COLUMNS: &str = entry_columns!();

/// The column after `ENTRY_COLUMNS`: a sort key (`list_grid`). `ENTRY_COLUMNS` ends with the link's folder's volume (index 22).
pub(super) const SORT_COLUMN: usize = 23;

/// The link's library folder, joined for its volume (`Entry::volume`). A `CROSS JOIN` so the planner keeps it after the link
/// and the file: a plain `JOIN` could place it first. The inner join drops a link whose folder row is missing, which a
/// foreign key forbids; there is no `LEFT JOIN`. Used after `SCOPE_FROM` in `grid_sql` (before the `LEFT JOIN`s), and after
/// `links l JOIN files f` in `grid_entry` and `grid_entries`.
macro_rules! folder_join {
    () => {
        "CROSS JOIN folders fo ON fo.id = l.folder_id"
    };
}

pub(crate) const FOLDER_JOIN: &str = folder_join!();

/// An `i64` column as a `u32`, saturated at both ends: a counter or an id is never negative, and one past `u32`'s range is
/// held at `u32::MAX` rather than failing the list.
fn saturated(v: i64) -> u32 {
    u32::try_from(v.clamp(0, i64::from(u32::MAX))).unwrap_or(u32::MAX)
}

/// What the entries and the filters read besides the file.
macro_rules! file_joins {
    () => {
        concat!(
            "LEFT JOIN analysis a ON a.file_id = f.id AND a.error IS NULL
    LEFT JOIN ratings r ON r.file_id = f.id
    LEFT JOIN file_writes w ON w.file_id = f.id AND w.kind = '",
            pg_model::write_rotation!(),
            "'
    LEFT JOIN border_marks m ON m.file_id = f.id
    LEFT JOIN verdicts v ON v.file_id = f.id
    LEFT JOIN fixes x ON x.file_id = f.id"
        )
    };
}

pub(crate) const FILE_JOINS: &str = file_joins!();

/// `grid_entry`'s statement: one link's entry (`?1` is the link).
pub(crate) const ENTRY_SQL: &str = concat!(
    "SELECT ",
    entry_columns!(),
    " FROM links l JOIN files f ON f.id = l.file_id ",
    folder_join!(),
    " ",
    file_joins!(),
    " WHERE l.id = ?1"
);

/// `grid_entries`'s statement: the entries of some files' present links (`?1` is their JSON list of ids).
pub(crate) const ENTRIES_SQL: &str = concat!(
    "SELECT ",
    entry_columns!(),
    " FROM links l JOIN files f ON f.id = l.file_id ",
    folder_join!(),
    " ",
    file_joins!(),
    " WHERE l.file_id IN (SELECT value FROM json_each(?1)) AND l.missing = 0"
);

pub(super) fn entry_from_row(r: &rusqlite::Row) -> rusqlite::Result<Entry> {
    let sides: [Option<u32>; 4] = [r.get(12)?, r.get(13)?, r.get(14)?, r.get(15)?];
    let cut = sides.map(Option::unwrap_or_default);
    let cut_found = sides[0].map(|_| cut.iter().any(|&c| c > 0));
    Ok(Entry {
        link: LinkId::new(r.get(0)?),
        id: FileId::new(r.get(1)?),
        mtime: r.get(2)?,
        content_gen: r.get(19)?,
        turns_queued: saturated(r.get(17)?),
        volume: saturated(r.get(22)?),
        width: r.get(3)?,
        height: r.get(4)?,
        duration_ms: match r.get::<_, Option<i64>>(5)? {
            None => Entry::NO_DURATION,
            // A length past `u32`'s range (49 days) is held just below the sentinel: the clamp keeps it in range.
            Some(ms) => u32::try_from(ms.clamp(0, i64::from(Entry::NO_DURATION) - 1))
                .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(5, ms))?,
        },
        // The scan records only files with these extensions.
        ext: crate::types::ext_at(r, 6)?,
        turns: Turns::new(r.get(7)?),
        pending_turns: Turns::new(r.get(8)?),
        rating: r.get::<_, Option<u8>>(9)?.and_then(Rating::new),
        // A number that is no verdict (NULL, 0, 7, a negative) reads as none: the list never fails on a verdict.
        verdict: r.get::<_, Option<i64>>(20)?.and_then(|n| u8::try_from(n).ok()).and_then(Verdict::from_code),
        fix: r.get(21)?,
        animated: r.get::<_, i64>(10)? > 1,
        orientation: Orientation::from_tag(r.get(11)?),
        exif_orientation: Orientation::from_tag(r.get(18)?),
        cut,
        borders: match cut_found {
            None => Borders::Unknown,
            Some(false) => Borders::None,
            Some(true) if r.get(16)? => Borders::Marked,
            Some(true) => Borders::Found,
        },
    })
}
