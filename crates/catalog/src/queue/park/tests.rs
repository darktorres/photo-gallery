//! The parking queries: a parked job is not offered; a folder found there releases its oldest job; a job that ran with its
//! folder present releases the rest; the schedule of roots and folders runs on the caller's clock.

use super::*;
use crate::browse::fixtures::library;
use crate::fixture::{Plan, assert_temps, steps_of};
use pg_model::ids::FileId;
use pg_model::rating::Rating;
use pg_model::rules::PathRules;

/// The browse library with its root `D:` added: a parked job is parked on the root that covers its folder (`park_write`),
/// as a library's folders are.
fn rooted_library() -> Catalog {
    let c = library(PathRules::Windows);
    let root = crate::fixture::location(PathRules::Windows, "D:").expect("a drive is a path");
    assert!(c.add_root(&root).unwrap());
    c
}

/// A library with two ratings queued (files 1 and 2, both in folder 1, `D:\p`), file 1 (the older) parked at 100.
/// Returns the catalog and file 1's job.
fn two_queued() -> (Catalog, Job) {
    let c = rooted_library();
    c.set_rating(FileId::new(1), Rating::new(3), true).unwrap();
    c.set_rating(FileId::new(2), Rating::new(3), true).unwrap();
    let first = c.next_write(0).unwrap().unwrap();
    assert_eq!(first.file_id, FileId::new(1));
    assert!(c.park_write(&first, 100).unwrap());
    (c, first)
}

/// A parked job is not offered; the other is. A folder found there releases the oldest parked job, and that job is then
/// offered.
#[test]
fn a_parked_job_is_not_offered_until_its_folder_is_found() {
    let (c, first) = two_queued();
    let second = c.next_write(0).unwrap().unwrap();
    assert_eq!(second.file_id, FileId::new(2), "the parked one is skipped");
    c.drop_gone_write(&second).unwrap();
    assert!(c.next_write(0).unwrap().is_none(), "only the parked job is left");
    assert!(!c.writes_attemptable().unwrap(), "a parked job is not one to wait for");
    assert!(c.any_parked().unwrap());
    c.folder_answer(FolderId::new(1), false, 110).unwrap();
    assert!(c.next_write(0).unwrap().is_none(), "an away folder releases nothing");
    c.folder_answer(FolderId::new(1), true, 120).unwrap();
    let probe = c.next_write(0).unwrap().unwrap();
    assert_eq!(probe.file_id, first.file_id);
    assert!(!c.any_parked().unwrap(), "its folder has no parked job left, and its row is gone");
}

/// A job that ran with its folder present releases the folder's other parked jobs at once, not one by one.
#[test]
fn a_job_that_ran_releases_its_folders_other_jobs() {
    let c = rooted_library();
    c.set_rating(FileId::new(1), Rating::new(3), true).unwrap();
    c.set_rating(FileId::new(3), Rating::new(3), true).unwrap();
    for _ in 0..2 {
        let job = c.next_write(0).unwrap().unwrap();
        assert!(c.park_write(&job, 100).unwrap());
    }
    assert!(c.next_write(0).unwrap().is_none());
    c.folder_answer(FolderId::new(1), true, 110).unwrap();
    let probe = c.next_write(0).unwrap().unwrap();
    assert_eq!(probe.file_id, FileId::new(1), "the oldest is the probe");
    c.release_folder_of(probe.file_id).unwrap();
    assert_eq!(c.next_write(0).unwrap().map(|j| j.file_id), Some(FileId::new(1)), "the probe is still ready");
    assert!(!c.any_parked().unwrap(), "its folder's row went with the release");
}

/// A folder's schedule: the parked job puts its root due at once and its folder in [`FOLDER_RECHECK_SECS`]; an answer
/// away moves the folder's next probe; an answer present releases one job, and the folder waits again while it has more.
#[test]
fn the_roots_and_folders_come_due_on_the_schedule() {
    let (c, _) = two_queued();
    let root = RootId::new(1);
    assert_eq!(c.parked_roots_due(100, 16).unwrap().len(), 1, "a new root row is due at once");
    assert!(c.parked_folders_due(root, 100, 16).unwrap().is_empty(), "the folder is due after its recheck");
    let due = c.parked_folders_due(root, 100 + FOLDER_RECHECK_SECS, 16).unwrap();
    assert_eq!(due.iter().map(|f| f.folder).collect::<Vec<_>>(), [FolderId::new(1)]);
    c.root_answer(root, false, 130).unwrap();
    assert!(c.parked_roots_due(130, 16).unwrap().is_empty(), "an absent root is probed again later");
    assert_eq!(c.parked_roots_due(130 + ROOT_RECHECK_SECS, 16).unwrap().len(), 1);
    assert!(c.parked_roots_present().unwrap().is_empty(), "an absent root has no folder to probe");
    c.root_answer(root, true, 160).unwrap();
    assert_eq!(c.parked_roots_present().unwrap().len(), 1);
    c.folder_answer(FolderId::new(1), false, 160).unwrap();
    assert!(c.parked_folders_due(root, 160, 16).unwrap().is_empty());
}

/// A plan guard: the due-folder query of one root is a seek into `write_parked_folders_root`, with no temp b-tree.
#[test]
fn the_due_folder_query_is_an_index_seek() {
    let c = library(PathRules::Windows);
    let plan = Plan::of(&c.conn, DUE_FOLDERS).unwrap();
    assert!(plan.mentions("write_parked_folders_root"), "{:?}", steps_of(&plan));
    assert_temps(&plan, &[]);
}

/// A parked job whose folder row is gone (a cascade removed the folder) is released by the start's orphan sweep, and
/// offered again. Nothing else is released.
#[test]
fn an_orphan_park_is_released_at_start() {
    let (c, _) = two_queued();
    c.conn.execute("DELETE FROM write_parked_folders", []).unwrap();
    assert_eq!(c.release_orphan_parks().unwrap(), 1);
    assert_eq!(c.next_write(0).unwrap().unwrap().file_id, FileId::new(1));
    assert_eq!(c.release_orphan_parks().unwrap(), 0);
}
