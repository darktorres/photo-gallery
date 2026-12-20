//! The entry the gallery's tests make their lists of.

use pg_model::grid::{Borders, Entry};
use pg_model::ids::{FileId, LinkId};
use pg_model::media::Ext;
use pg_model::orientation::Orientation;
use pg_model::turns::Turns;

/// A link of a file: a picture of 4 by 3 with nothing said of it.
pub(crate) fn entry(link: i64, file: i64) -> Entry {
    Entry {
        link: LinkId::new(link),
        id: FileId::new(file),
        mtime: 0,
        content_gen: 1,
        turns_queued: 0,
        volume: 1,
        width: 4,
        height: 3,
        duration_ms: Entry::NO_DURATION,
        ext: Ext::of("jpg").unwrap(),
        turns: Turns::NONE,
        pending_turns: Turns::NONE,
        rating: None,
        verdict: None,
        fix: false,
        animated: false,
        orientation: Orientation::UPRIGHT,
        exif_orientation: Orientation::UPRIGHT,
        cut: [0; 4],
        borders: Borders::Unknown,
    }
}
