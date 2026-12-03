//! What follows a scan, the same for the window's job and the command line: the replaced files' thumbnails forgotten
//! (their temps are `pg_writeback::discard_temps`'s), and the notices its result carries.

use pg_model::ids::FileId;
use pg_model::notice::{NoteLifecycle, Notice, ScanNote};
use pg_model::location::Location;
use pg_scan::ScanStats;
use pg_thumbcache::ThumbCache;

/// Forget the thumbnails of the files a scan's pairing replaced (`ScanStats::replaced_ids`), after the
/// scan's commit. The ones that couldn't be, with why.
pub fn forget_replaced(thumbs: &ThumbCache, ids: &[FileId]) -> Vec<(FileId, pg_thumbcache::Error)> {
    let mut failed = Vec::new();
    for &id in ids {
        // A pulse per thumbnail: each forget is a statement of its own, and the owner's span (`after_pairing`) shows it.
        pg_span::tick();
        if let Err(e) = thumbs.forget(id) {
            failed.push((id, e));
        }
    }
    failed
}

/// The notices a scan's result carries, split by what each describes ([`ScanNote::lifecycle`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanNotices {
    /// The conditions of the library folder (hard links, reparse points, ambiguous rows…): kept under one key per library root (`Key::all(scan-note, root)`),
    /// and replaced only by a complete walk of the whole library folder, which is what holds for it.
    pub conditions: Vec<Notice>,
    /// What this walk did (rows replaced, rows bound again): posted by the walk that did it, whatever folder it walked.
    pub events: Vec<Notice>,
}

impl ScanNotices {
    /// Every notice, the conditions first.
    pub fn all(&self) -> impl Iterator<Item = &Notice> {
        self.conditions.iter().chain(&self.events)
    }
}

/// The notices a scan of `root` carries in `stats`: its notes (`ScanNote`, each with its count; a zero is not said).
/// The folders it couldn't read and the mounts it refused are not notices (the catalog's folder ledger has them), nor
/// are its kept failures (the files it skipped).
pub fn scan_notices(root: &Location, stats: &ScanStats) -> ScanNotices {
    let notes = [
        (ScanNote::Duplicates, stats.duplicates),
        (ScanNote::SkippedReparse, stats.skipped_reparse),
        (ScanNote::Ambiguous, stats.pairing.ambiguous),
        (ScanNote::UnpairedWithData, stats.pairing.unpaired_with_data),
        (ScanNote::Replaced, stats.pairing.replaced),
        (ScanNote::Rebound, stats.pairing.rebound),
        (ScanNote::VolumeFallback, stats.volume_fallbacks),
    ];
    let mut found = ScanNotices::default();
    for (note, count) in notes {
        if count == 0 {
            continue;
        }
        let notice = Notice::ScanNote { root: root.clone(), note, count };
        match note.lifecycle() {
            NoteLifecycle::Condition => found.conditions.push(notice),
            NoteLifecycle::Event => found.events.push(notice),
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use pg_model::refusal::RefusedReason;
    use pg_scan::RefusedMount;

    use super::*;

    /// Every note a scan's result carries, and only those (a zero count says nothing), split into the folder's
    /// conditions and the walk's events. The unreadable folders and the refused mounts are the folder ledger's.
    #[test]
    fn a_scans_result_carries_its_notes_split_into_conditions_and_events() {
        let rules = pg_model::rules::PathRules::Posix;
        let root = Location::new(1, rules.parse("/photos").unwrap().parts);
        let mount = rules.parse("/photos/usb").unwrap();
        let mut stats = ScanStats {
            errors: 2,
            refused_mounts: 1,
            refused_mount_list: vec![RefusedMount {
                mount,
                reason: RefusedReason::NotNtfs { file_system: "vfat".into() },
            }],
            duplicates: 3,
            volume_fallbacks: 1,
            ..ScanStats::default()
        };
        stats.pairing.rebound = 4;
        let notices = scan_notices(&root, &stats);
        let note = |note, count| Notice::ScanNote { root: root.clone(), note, count };
        assert_eq!(notices.conditions, [note(ScanNote::Duplicates, 3), note(ScanNote::VolumeFallback, 1)]);
        assert_eq!(notices.events, [note(ScanNote::Rebound, 4)]);
        assert_eq!(notices.all().count(), 3);
        let a = Location::new(1, rules.parse("/a").unwrap().parts);
        assert_eq!(scan_notices(&a, &ScanStats::default()), ScanNotices::default());
    }

    /// The split is the model's table: every note is one or the other.
    #[test]
    fn every_note_is_a_condition_or_an_event() {
        let rules = pg_model::rules::PathRules::Posix;
        let root = Location::new(1, rules.parse("/photos").unwrap().parts);
        let mut stats = ScanStats { duplicates: 1, skipped_reparse: 1, volume_fallbacks: 1, ..ScanStats::default() };
        stats.pairing.ambiguous = 1;
        stats.pairing.unpaired_with_data = 1;
        stats.pairing.replaced = 1;
        stats.pairing.rebound = 1;
        let notices = scan_notices(&root, &stats);
        assert_eq!(notices.all().count(), ScanNote::ALL.len());
        let events: Vec<ScanNote> =
            ScanNote::ALL.into_iter().filter(|n| n.lifecycle() == NoteLifecycle::Event).collect();
        assert_eq!(events, [ScanNote::Replaced, ScanNote::Rebound]);
        assert_eq!(notices.events.len(), events.len());
    }
}
