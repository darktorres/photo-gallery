//! The thumbs pass's work (section 10, D10): the catalog's candidates and the cache's entries at the height, each read on
//! its owner's connection, merged as two streams in file-id order. No file is attached to the other, so a failure says
//! whose it was: the catalog's is a round error, the cache's is `CacheRead`. The order of the reads is fixed: the
//! catalog's volumes, the cache's marks for them, then the merge, whose catalog read gives the change number the pass's
//! checkpoint is written at (never a later one). No shared snapshot is needed: a made thumbnail is checked against the
//! catalog before it is kept (`Catalog::currents`), so a stale candidate costs work only.

use std::ops::ControlFlow;

use pg_catalog::{Catalog, ThumbCandidate, VolumeSet};
use pg_model::ids::FileId;
use pg_model::path::WorkList;
use pg_model::size::ThumbHeight;
use pg_model::turns::Turns;
use pg_thumbcache::{EntryRow, Pending, Snapshot, Source, ThumbCache, ThumbWork};

use crate::error::{Error, Result};

/// The pending work of a pass at `height` over `volumes`: the candidates that have no current entry, sorted by volume and
/// place on it (the order the files are read in), with the snapshot its checkpoint is written from. A cache entry whose
/// values don't read is a miss, and is forgotten (D8).
pub(crate) fn work(cache: &ThumbCache, catalog: &Catalog, height: ThumbHeight, volumes: &VolumeSet) -> Result<Pending> {
    // 1. The volumes the checkpoints are kept for.
    let volumes: Vec<i64> = match volumes {
        VolumeSet::All => catalog.thumb_volumes()?,
        // A volume id is stored as the SQL integer of its bits (the catalog's identity edge).
        VolumeSet::Only(volumes) => volumes.iter().map(|&v| v.cast_signed()).collect(),
    };
    // 2. The cache's marks for them.
    let (since, evictions) = cache.pending_marks(height, &volumes).map_err(Error::CacheRead)?;
    // 3. The merge: the candidates stream from the catalog, the entries from the cache, both in file-id order.
    let mut work: WorkList<ThumbWork> = WorkList::with_capacity(0);
    let mut kept: Vec<(i64, i64, ThumbWork)> = Vec::new();
    let mut bad: Vec<FileId> = Vec::new();
    let mut entry_error: Option<pg_thumbcache::Error> = None;
    let read = cache
        .with_entries(height, |next| {
            let mut entry = pull(next, &mut entry_error);
            catalog.thumb_candidates(&volumes, since, &mut |candidate| {
                // A pulse per candidate, and per cache entry the merge steps over: the query is one loop over both streams.
                pg_span::tick();
                while let Some(e) = entry
                    && e.file_id() < candidate.id
                {
                    pg_span::tick();
                    entry = pull(next, &mut entry_error);
                }
                if entry_error.is_some() {
                    return ControlFlow::Break(());
                }
                let current = match entry {
                    Some(EntryRow::Current { file_id, mtime, rotation }) if file_id == candidate.id => {
                        mtime == candidate.mtime && rotation == i64::from(candidate.turns)
                    }
                    Some(EntryRow::Bad { file_id }) if file_id == candidate.id => {
                        bad.push(file_id);
                        false
                    }
                    _ => false,
                };
                if !current {
                    kept.push(owed(&mut work, candidate));
                }
                ControlFlow::Continue(())
            })
        })
        .map_err(Error::CacheRead)?;
    if let Some(e) = entry_error {
        return Err(Error::CacheRead(e));
    }
    let read = read?;
    // Best effort, as a touch is: an entry that can't be forgotten now is a miss again at the next pass.
    for file_id in bad {
        if let Err(e) = cache.forget_height(file_id, height) {
            pg_platform::diag::failure("forget_dropped", &e.to_string());
        }
    }
    // In the order the files are read: by volume, then by their place on it.
    kept.sort_by_key(|&(volume, place, _)| (volume, place));
    work.items = kept.into_iter().map(|(_, _, item)| item).collect();
    let snapshot = Snapshot { height, seq: read.seq, evictions, since_checked: read.since_checked, volumes };
    Ok(Pending { work, snapshot })
}

/// The next entry of the cache's stream; an error ends the stream, and is kept for the merge to return.
fn pull(
    next: &mut dyn FnMut() -> pg_thumbcache::Result<Option<EntryRow>>,
    error: &mut Option<pg_thumbcache::Error>,
) -> Option<EntryRow> {
    match next() {
        Ok(entry) => entry,
        Err(e) => {
            *error = Some(e);
            None
        }
    }
}

/// A candidate with no current entry, as a work item of `work` (its path in the list's arenas), with its volume and its
/// place on the volume for the sort.
fn owed(work: &mut WorkList<ThumbWork>, c: &ThumbCandidate<'_>) -> (i64, i64, ThumbWork) {
    let path = match work.file(c.folder_id, c.name, |arena| Ok::<_, std::convert::Infallible>(arena.push(c.folder))) {
        Ok(path) => path,
        Err(never) => match never {},
    };
    let item = ThumbWork {
        id: c.id,
        path,
        source: Source { mtime: c.mtime, turns: Turns::new(c.turns) },
        size: c.size,
        poster_ms: c.poster_ms,
        seq: c.seq,
    };
    (c.volume, c.file_ref & 0xFFFF_FFFF_FFFF, item)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use pg_catalog::fixture::{File, insert, state};
    use pg_jobs_testkit::Quiet;
    use pg_model::cache::ThumbCap;
    use pg_model::ids::FolderId;
    use pg_model::rules::PathRules;
    use pg_model::versions::THUMBS_VERSION;
    use pg_testkit::run_folder;
    use pg_thumbcache::{Event, Thumb};

    use super::*;

    /// Where this module's tests write (`PG_TEST_DIR` when it is set).
    const SCRATCH: &str = "scratch_thumbs";

    /// The catalog in `dir`: four analyzed files, 1–3 present (3 turned once in the catalog), 4 missing.
    fn catalog_of_four(dir: &Path) -> Catalog {
        let c =
            Catalog::prepare(&dir.join("catalog.sqlite"), pg_catalog::Versions::current(), PathRules::Windows).unwrap();
        state::add_scan(&c, 1, "D:\\p").unwrap();
        state::add_folder(&c, 1, "D:\\p").unwrap();
        insert(
            &c,
            &[
                File { file_ref: 30, ..File::new(FileId::new(1), FolderId::new(1), "a.jpg", 1, 5) },
                File { file_ref: 10, ..File::new(FileId::new(2), FolderId::new(1), "b.jpg", 1, 5) },
                File {
                    file_ref: 20,
                    turns: Turns::new(1),
                    ..File::new(FileId::new(3), FolderId::new(1), "c.jpg", 1, 5)
                },
                File { file_ref: 40, missing: true, ..File::new(FileId::new(4), FolderId::new(1), "d.jpg", 1, 5) },
            ],
        )
        .unwrap();
        state::stub_analysis_of_all(&c).unwrap();
        c
    }

    /// The cache of `c` in `dir` (`thumbs.sqlite`), of `cap` bytes, with its events watched: an event the test doesn't
    /// expect fails it.
    fn cache_of(dir: &Path, c: &Catalog, cap: i64) -> (ThumbCache, Quiet<Event>) {
        let (events, watch) = Quiet::bus();
        let cache = ThumbCache::open(
            &dir.join("thumbs.sqlite"),
            &c.catalog_id().unwrap(),
            ThumbCap::from_bytes(cap),
            THUMBS_VERSION,
            events,
        )
        .unwrap();
        (cache, watch)
    }

    /// A thumbnail of `bytes` bytes for file `file_id` at `height` px, as of `mtime`.
    fn thumb(file_id: i64, height: u32, mtime: i64, bytes: usize) -> Thumb {
        Thumb {
            file_id: FileId::new(file_id),
            height: ThumbHeight::new(height).expect("a height the cache holds"),
            source: Source { mtime, turns: Turns::new(0) },
            data: vec![file_id.to_le_bytes()[0]; bytes],
        }
    }

    /// The ids of the files the work lists, in its order.
    fn ids(p: &Pending) -> Vec<i64> {
        p.work.items.iter().map(|w| w.id.get()).collect()
    }

    /// Thumbnails of `bytes` bytes for the work `which` picks, as a pass makes them.
    fn made(p: &Pending, which: impl Fn(&ThumbWork) -> bool, bytes: usize) -> Vec<Thumb> {
        let height = p.snapshot.height;
        p.work
            .items
            .iter()
            .filter(|w| which(w))
            .map(|w| Thumb { file_id: w.id, height, source: w.source, data: vec![0; bytes] })
            .collect()
    }

    /// A made thumbnail is not listed, a changed one is, and a missing file is not listed at all.
    #[test]
    fn a_made_thumbnail_is_not_listed_and_a_missing_file_is_not_listed_at_all() {
        let dir = run_folder(SCRATCH, "pending-made").unwrap();
        let c = catalog_of_four(&dir);
        let (cache, _quiet) = cache_of(&dir, &c, 1 << 30);
        // File 1 is current at 100 px; file 3 was turned since its thumbnail; file 4 is missing.
        cache.put_batch(&mut vec![thumb(1, 100, 5, 10), thumb(3, 100, 5, 10)], None).unwrap();
        let p = work(&cache, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap();
        // In on-disk order (file_ref).
        assert_eq!(ids(&p), vec![2, 3]);
        assert!(!p.snapshot.since_checked);
        assert_eq!(work(&cache, &c, ThumbHeight::of::<200>(), &VolumeSet::All).unwrap().work.len(), 3);
    }

    /// Once a pass is complete, the next one lists only the files changed since its snapshot, and a catalog behind the
    /// cache (restored from a copy) lists every file again.
    #[test]
    fn a_complete_pass_is_where_the_next_one_starts() {
        let dir = run_folder(SCRATCH, "pending-watermark").unwrap();
        let c = catalog_of_four(&dir);
        let (cache, _quiet) = cache_of(&dir, &c, 1 << 30);
        let first = work(&cache, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap();
        assert_eq!(ids(&first), vec![2, 3, 1]);
        // Done, but file 2 couldn't be made: it stays in the work.
        assert!(
            cache.put_batch(&mut made(&first, |w| w.id != FileId::new(2), 10), Some(ThumbHeight::of::<100>())).unwrap()
        );
        let failed = first.work.items.iter().find(|w| w.id == FileId::new(2)).unwrap().seq;
        cache.checked(&first.snapshot, Some(failed)).unwrap();
        let second = work(&cache, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap();
        assert!(second.snapshot.since_checked);
        assert_eq!(ids(&second), vec![2]);
        cache.checked(&second.snapshot, None).unwrap();
        let third = work(&cache, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap();
        assert!(third.snapshot.since_checked && third.work.is_empty(), "{:?}", ids(&third));
        // A change in the catalog after it: only that file. (The analysis follows, as a metadata write's does.)
        state::change_mtime(&c, FileId::new(1), 6).unwrap();
        assert_eq!(ids(&work(&cache, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap()), vec![1]);
        // A catalog behind the cache (restored from a copy): every file again.
        state::set_meta_seq(&c, 1).unwrap();
        let behind = work(&cache, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap();
        assert!(!behind.snapshot.since_checked);
        assert_eq!(ids(&behind), vec![2, 1]);
    }

    /// A height's entry dropped on its own (a thumbnail that doesn't decode): its file is listed again, with the height
    /// looked at whole, and the other files' entries stay.
    #[test]
    fn forgetting_a_height_makes_its_file_pending_again() {
        let dir = run_folder(SCRATCH, "pending-forget-height").unwrap();
        let c = catalog_of_four(&dir);
        let (cache, _quiet) = cache_of(&dir, &c, 1_000_000);
        let pass = work(&cache, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap();
        assert!(cache.put_batch(&mut made(&pass, |_| true, 95), Some(ThumbHeight::of::<100>())).unwrap());
        cache.checked(&pass.snapshot, None).unwrap();
        assert!(work(&cache, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap().work.is_empty());
        let file = pass.work.items[0].id;
        cache.forget_height(file, ThumbHeight::of::<100>()).unwrap();
        let after = work(&cache, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap();
        assert!(!after.snapshot.since_checked, "the height is looked at whole");
        assert_eq!(ids(&after), vec![file.get()]);
    }

    /// A new thumbnailer (`thumbs_version`) looks at every file again, once: the files that failed under the old one are
    /// behind the checkpoint. The same version again changes nothing.
    #[test]
    fn a_new_thumbnailer_forgets_how_far_each_height_was_checked() {
        let dir = run_folder(SCRATCH, "pending-thumbs-version").unwrap();
        let c = catalog_of_four(&dir);
        let (cache, _quiet) = cache_of(&dir, &c, 1 << 30);
        let pass = work(&cache, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap();
        cache.checked(&pass.snapshot, None).unwrap();
        drop(cache);
        let reopen = |version: i64| {
            let (events, watch) = Quiet::bus();
            let cache =
                ThumbCache::open(&dir.join("thumbs.sqlite"), &c.catalog_id().unwrap(), None, version, events).unwrap();
            (cache, watch)
        };
        let (same, _same_watch) = reopen(THUMBS_VERSION);
        assert!(work(&same, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap().snapshot.since_checked);
        drop(same);
        let (newer, _newer_watch) = reopen(THUMBS_VERSION + 1);
        let after = work(&newer, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap();
        assert!(!after.snapshot.since_checked);
        newer.checked(&after.snapshot, None).unwrap();
        drop(newer);
        let (again, _again_watch) = reopen(THUMBS_VERSION + 1);
        assert!(
            work(&again, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap().snapshot.since_checked,
            "forgotten once"
        );
    }

    /// Evicting entries of a height forgets how far it was checked, and a pass that was evicted under is not stored.
    #[test]
    fn eviction_forgets_how_far_a_height_was_checked() {
        let dir = run_folder(SCRATCH, "pending-evict").unwrap();
        let c = catalog_of_four(&dir);
        // Room for three of these.
        let (cache, _quiet) = cache_of(&dir, &c, 300);
        let pass = work(&cache, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap();
        assert!(cache.put_batch(&mut made(&pass, |_| true, 95), Some(ThumbHeight::of::<100>())).unwrap());
        cache.checked(&pass.snapshot, None).unwrap();
        assert!(work(&cache, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap().snapshot.since_checked);
        // Another height's pass evicts from this one: it is looked at whole again.
        assert!(cache.put_batch(&mut vec![thumb(1, 200, 5, 95)], Some(ThumbHeight::of::<200>())).unwrap());
        let after = work(&cache, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap();
        assert!(!after.snapshot.since_checked);
        assert_eq!(after.work.len(), 1, "the evicted file");
        // Evicted while a pass ran: that pass's watermark isn't stored.
        let during = work(&cache, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap();
        cache.put(thumb(9, 300, 5, 290));
        cache.flush();
        cache.checked(&during.snapshot, None).unwrap();
        assert!(!work(&cache, &c, ThumbHeight::of::<100>(), &VolumeSet::All).unwrap().snapshot.since_checked);
    }
}
