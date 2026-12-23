//! The parking queries: a parked job is not offered; a folder found there releases its oldest job; a job that ran with its
//! folder present releases the rest; the schedule of roots and folders runs on the caller's clock.

use super::*;
use crate::browse::fixtures::library;
use crate::fixture::{Plan, assert_temps, steps_of};
use crate::test_support::ChangeRows as _;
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

/// Parks `job` as away at `now`: the drive is there and the folder is not, the common case of these tests.
fn park_away(c: &Catalog, job: &Job, now: i64) -> bool {
    c.park_write(job, &|_| Answer::Away, now).unwrap()
}

/// A library with two ratings queued: file 1 (in `D:\p`, under the root) and file 2 (in `E:\p`, which no root covers, so it
/// can't be parked). File 1 is parked at 100. Returns the catalog and file 1's job.
fn two_queued() -> (Catalog, Job) {
    let c = rooted_library();
    c.set_rating(FileId::new(1), Rating::new(3), true).unwrap();
    c.set_rating(FileId::new(2), Rating::new(3), true).unwrap();
    let first = c.next_write(0).unwrap().unwrap();
    assert_eq!(first.file_id, FileId::new(1));
    assert!(park_away(&c, &first, 100));
    (c, first)
}

/// The serial of the volume the root `D:` is on, as the catalog holds it.
fn serial_of_d(c: &Catalog) -> i64 {
    c.conn
        .query_row(
            "SELECT v.serial FROM roots r JOIN folders f ON f.id = r.folder_id JOIN volumes v ON v.id = f.volume",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

/// `recheck_at` of folder `folder`'s parked row.
fn folder_recheck(c: &Catalog, folder: i64) -> i64 {
    c.conn
        .query_row("SELECT recheck_at FROM write_parked_folders WHERE folder_id = ?1", [folder], |r| r.get(0))
        .unwrap()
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
    assert!(c.next_probe().unwrap().is_some(), "its folder is probed again");
    c.folder_answer(FolderId::new(1), Answer::Away, 110).unwrap();
    assert!(c.next_write(0).unwrap().is_none(), "an away folder releases nothing");
    c.folder_answer(FolderId::new(1), Answer::Present, 120).unwrap();
    let probe = c.next_write(0).unwrap().unwrap();
    assert_eq!(probe.file_id, first.file_id);
    assert!(c.next_probe().unwrap().is_none(), "its folder has no parked job left, and its row is gone");
}

/// A job that ran with its folder present releases the folder's other parked jobs at once, not one by one.
#[test]
fn a_job_that_ran_releases_its_folders_other_jobs() {
    let c = rooted_library();
    c.set_rating(FileId::new(1), Rating::new(3), true).unwrap();
    c.set_rating(FileId::new(3), Rating::new(3), true).unwrap();
    for _ in 0..2 {
        let job = c.next_write(0).unwrap().unwrap();
        assert!(park_away(&c, &job, 100));
    }
    assert!(c.next_write(0).unwrap().is_none());
    c.folder_answer(FolderId::new(1), Answer::Present, 110).unwrap();
    let probe = c.next_write(0).unwrap().unwrap();
    assert_eq!(probe.file_id, FileId::new(1), "the oldest is the probe");
    c.release_folder_of(probe.file_id).unwrap();
    assert_eq!(c.next_write(0).unwrap().map(|j| j.file_id), Some(FileId::new(1)), "the probe is still ready");
    assert!(c.next_probe().unwrap().is_none(), "its folder's row went with the release");
}

/// A folder's schedule: the parked job puts its root due at once and its folder in [`FOLDER_RECHECK_SECS`]; an answer
/// away moves the folder's next probe; an answer present releases one job, and the folder waits again while it has more.
/// A root answered away is probed in [`ROOT_RECHECK_SECS`]; a folder that then finds its library folder gone asks the
/// present root again in the same interval.
#[test]
fn the_roots_and_folders_come_due_on_the_schedule() {
    let (c, _) = two_queued();
    let root = RootId::new(1);
    assert_eq!(c.parked_roots_due(100, 16).unwrap().len(), 1, "a new root row is due at once");
    assert!(c.parked_folders_due(root, 100, 16).unwrap().is_empty(), "the folder is due after its recheck");
    let due = c.parked_folders_due(root, 100 + FOLDER_RECHECK_SECS, 16).unwrap();
    assert_eq!(due.iter().map(|f| f.folder).collect::<Vec<_>>(), [FolderId::new(1)]);
    c.root_answer(root, Answer::Away, 130).unwrap();
    assert!(c.parked_roots_due(130, 16).unwrap().is_empty(), "an away root is probed again later");
    assert_eq!(c.parked_roots_due(130 + ROOT_RECHECK_SECS, 16).unwrap().len(), 1);
    assert!(c.parked_roots_present().unwrap().is_empty(), "an away root has no folder to probe");
    c.root_answer(root, Answer::Present, 160).unwrap();
    assert_eq!(c.parked_roots_present().unwrap().len(), 1);
    assert!(c.parked_roots_due(10_000, 16).unwrap().is_empty(), "a present root is not probed on its own");
    c.folder_answer(FolderId::new(1), Answer::Away, 160).unwrap();
    assert!(c.parked_folders_due(root, 160, 16).unwrap().is_empty());
    assert_eq!(c.parked_roots_due(160 + ROOT_RECHECK_SECS, 16).unwrap().len(), 1, "the root is asked again");
}

/// A present root is not probed again while its folders stay parked, however many passes go by: only a folder's answer
/// of away asks it again.
#[test]
fn a_present_root_is_not_probed_again_while_its_folders_stay_parked() {
    let (c, _) = two_queued();
    let root = RootId::new(1);
    c.root_answer(root, Answer::Present, 100).unwrap();
    for now in (100..=2_000).step_by(5) {
        assert!(c.parked_roots_due(now, 16).unwrap().is_empty(), "no root probe at {now}");
    }
    assert_eq!(c.parked_roots_present().unwrap().len(), 1, "its folders are probed as they come due");
    assert_eq!(c.next_probe().unwrap(), Some(130), "the folder's own schedule is what wakes the writer");
}

/// A drive that goes while its root is present turns the root absent and its folders wait for the drive: the root and the
/// folder go to the offline mark, and nothing is due until a change of the drives.
#[test]
fn a_drive_that_goes_parks_its_root_and_folders_until_it_is_connected() {
    let (c, _) = two_queued();
    let root = RootId::new(1);
    c.root_answer(root, Answer::Present, 100).unwrap();
    c.folder_answer(FolderId::new(1), Answer::Offline, 110).unwrap();
    assert_eq!(folder_recheck(&c, 1), UNTIL_RELEASED);
    assert!(c.parked_roots_present().unwrap().is_empty(), "the root is absent now");
    assert!(c.parked_roots_due(10_000, 16).unwrap().is_empty(), "it is not due until its drive is connected");
    assert!(c.parked_folders_due(root, 10_000, 16).unwrap().is_empty());
    assert!(c.next_probe().unwrap().is_none(), "nothing wakes the writer for it");
}

/// A row parked until its drive is connected is released by the drive's serial, and by no other: a volume not in the list,
/// or none at all, frees nothing. The released root is due at once.
#[test]
fn a_row_parked_until_its_drive_is_connected_is_released_by_that_drive() {
    let (c, _) = two_queued();
    let root = RootId::new(1);
    c.folder_answer(FolderId::new(1), Answer::Offline, 110).unwrap();
    let serial = serial_of_d(&c);
    assert_eq!(c.release_parked_on(&[]).unwrap(), 0);
    assert_eq!(c.release_parked_on(&[serial.wrapping_add(1)]).unwrap(), 0, "another drive frees nothing");
    assert!(c.parked_roots_due(110, 16).unwrap().is_empty());
    assert_eq!(c.release_parked_on(&[serial]).unwrap(), 2, "the root and its folder");
    assert_eq!(c.parked_roots_due(110, 16).unwrap().len(), 1, "the released root is due at once");
    assert_eq!(c.parked_folders_due(root, 110, 16).unwrap().len(), 1, "and so is its folder");
    assert_eq!(c.release_parked_on(&[serial]).unwrap(), 0, "a second pass finds nothing to release");
}

/// A healthy present root parked at [`UNTIL_RELEASED`] is never a release candidate, even while its drive is connected:
/// releasing it would probe it on every pass.
#[test]
fn a_present_root_is_not_released_by_its_connected_drive() {
    let (c, _) = two_queued();
    c.root_answer(RootId::new(1), Answer::Present, 100).unwrap();
    let serial = serial_of_d(&c);
    assert_eq!(c.release_parked_on(&[serial]).unwrap(), 0);
    assert!(c.parked_roots_due(10_000, 16).unwrap().is_empty());
}

/// The restart marks every row below [`UNTIL_RELEASED`] due, and no other: a row parked until its drive is connected is
/// left for the release, so a second writer's start does not reset this one's offline rows.
#[test]
fn a_restart_marks_only_the_rows_below_until_released_due() {
    let (c, _) = two_queued();
    let root = RootId::new(1);
    c.root_answer(root, Answer::Present, 100).unwrap();
    c.mark_parked_due().unwrap();
    assert!(c.parked_roots_due(0, 16).unwrap().is_empty(), "the present root is not marked");
    assert_eq!(c.parked_folders_due(root, 0, 16).unwrap().len(), 1, "the folder at 130 is marked due");
    c.folder_answer(FolderId::new(1), Answer::Offline, 110).unwrap();
    c.mark_parked_due().unwrap();
    assert_eq!(folder_recheck(&c, 1), UNTIL_RELEASED, "the offline folder is not marked");
}

/// `park_write`'s conflict clauses: an offline answer replaces a finite schedule, and an away answer replaces the
/// offline mark; a present root is not made due by a later park.
#[test]
fn a_later_park_replaces_the_schedule_as_the_answer_says() {
    let (c, first) = two_queued();
    assert_eq!(folder_recheck(&c, 1), 130, "the folder's schedule from the first park");
    assert!(c.park_write(&first, &|_: u64| Answer::Offline, 110).unwrap());
    assert_eq!(folder_recheck(&c, 1), UNTIL_RELEASED, "an offline answer parks the folder until its drive is back");
    assert!(c.park_write(&first, &|_: u64| Answer::Away, 120).unwrap());
    assert_eq!(folder_recheck(&c, 1), 150, "an away answer replaces the offline mark");
    c.root_answer(RootId::new(1), Answer::Present, 120).unwrap();
    assert!(park_away(&c, &first, 130));
    assert_eq!(folder_recheck(&c, 1), 150, "a finite schedule is kept by a later away park");
    assert!(c.parked_roots_due(10_000, 16).unwrap().is_empty(), "a later park does not make a present root due");
}

/// A finite `recheck_at` further ahead of the clock than the horizon is due: a clock that went back would otherwise leave
/// the row asleep for the size of the jump.
#[test]
fn a_finite_recheck_beyond_the_horizon_is_due() {
    let (c, _) = two_queued();
    let root = RootId::new(1);
    c.root_answer(root, Answer::Present, 100).unwrap();
    c.conn.change(1, "UPDATE write_parked_folders SET recheck_at = 10100").unwrap();
    assert!(c.parked_folders_due(root, 100, 16).unwrap().len() == 1, "10100 is past the horizon from 100");
    assert_eq!(c.next_probe().unwrap(), Some(10_100), "the earliest time is the row's own; the writer clamps it");
    c.conn.change(1, "UPDATE write_parked_folders SET recheck_at = 130").unwrap();
    assert!(c.parked_folders_due(root, 100, 16).unwrap().is_empty(), "a legitimate retry is not due early");
}

/// `next_probe` counts a root's finite time, and a folder's only under a present root, and never a row parked until its
/// drive is connected.
#[test]
fn next_probe_ignores_folders_under_absent_roots_and_rows_parked_until_released() {
    let (c, _) = two_queued();
    let root = RootId::new(1);
    c.conn.change(1, "UPDATE write_parked_folders SET recheck_at = 135").unwrap();
    c.root_answer(root, Answer::Away, 100).unwrap();
    assert_eq!(c.next_probe().unwrap(), Some(130), "the away root's time; the folder's 135 is not counted under it");
    c.root_answer(root, Answer::Offline, 100).unwrap();
    assert!(c.next_probe().unwrap().is_none(), "an offline root is parked until its drive is back");
}

/// The due-folder query of one root is a seek into `write_parked_folders_root`, with no temp b-tree.
#[test]
fn the_due_folder_query_is_an_index_seek() {
    let c = library(PathRules::Windows);
    let plan = Plan::of(&c.conn, DUE_FOLDERS).unwrap();
    assert!(plan.mentions("write_parked_folders_root"), "{:?}", steps_of(&plan));
    assert_temps(&plan, &[]);
}

/// The next-probe query reads both indexes by seek, each root's folders by its own `(root_id, recheck_at)` range.
#[test]
fn the_next_probe_query_is_index_seeks() {
    let c = library(PathRules::Windows);
    let plan = Plan::of(&c.conn, NEXT_PROBE).unwrap();
    assert!(plan.mentions("write_parked_roots_recheck"), "{:?}", steps_of(&plan));
    assert!(plan.mentions("write_parked_folders_root"), "{:?}", steps_of(&plan));
}

/// A parked job whose folder row is gone (a cascade removed the folder) is released by the start's orphan sweep, and
/// offered again. Nothing else is released.
#[test]
fn an_orphan_park_is_released_at_start() {
    let (c, _) = two_queued();
    c.conn.change(1, "DELETE FROM write_parked_folders").unwrap();
    assert_eq!(c.release_orphan_parks().unwrap(), 1);
    assert_eq!(c.next_write(0).unwrap().unwrap().file_id, FileId::new(1));
    assert_eq!(c.release_orphan_parks().unwrap(), 0);
}

/// The one-count `SELECT` of `sql` with `params`, read on `c`.
fn count_with(c: &Catalog, sql: &str, params: impl rusqlite::Params) -> i64 {
    c.conn.query_row(sql, params, |r| r.get(0)).unwrap()
}

/// Adds `n` folders under folder 1 (`D:\p`), each parked under root 1 at `recheck`: ids from 10000, named `g1`, `g2`, ...
/// under `p`. Their keys are the tests' own, unique to each folder (no lookup reads them).
fn add_parked_folders(c: &Catalog, n: i64, recheck: i64) {
    let rows = usize::try_from(n).unwrap();
    assert_eq!(
        c.conn
            .execute(
                "WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < ?1)
                 INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid)
                 SELECT 10000 + i, 1, CAST('g' || i AS BLOB), CAST('g' || i AS BLOB), (SELECT volume FROM folders WHERE id = 1),
                        CAST('p\\g' || i AS BLOB), CAST('kf' || i AS BLOB), (SELECT mid FROM folders WHERE id = 1)
                 FROM k",
                [n],
            )
            .unwrap(),
        rows
    );
    assert_eq!(
        c.conn
            .execute(
                "WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < ?1)
                 INSERT INTO write_parked_folders(folder_id, root_id, recheck_at) SELECT 10000 + i, 1, ?2 FROM k",
                params![n, recheck],
            )
            .unwrap(),
        rows
    );
}

/// Adds `n` library roots under the drive `D:`, each parked at `recheck` in `state`: ids from 10000 (the roots' folders and
/// the roots alike), named `r1`, `r2`, ... The keys are the tests' own.
fn add_parked_roots(c: &Catalog, n: i64, recheck: i64, state: i64) {
    let rows = usize::try_from(n).unwrap();
    assert_eq!(
        c.conn
            .execute(
                "WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < ?1)
                 INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid)
                 SELECT 10000 + i, (SELECT parent_id FROM folders WHERE id = 1), CAST('r' || i AS BLOB), CAST('r' || i AS BLOB),
                        (SELECT volume FROM folders WHERE id = 1), CAST('r' || i AS BLOB), CAST('kr' || i AS BLOB),
                        (SELECT mid FROM folders WHERE id = 1)
                 FROM k",
                [n],
            )
            .unwrap(),
        rows
    );
    assert_eq!(
        c.conn
            .execute(
                "WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < ?1)
                 INSERT INTO roots(id, folder_id, added) SELECT 10000 + i, 10000 + i, 0 FROM k",
                [n],
            )
            .unwrap(),
        rows
    );
    assert_eq!(
        c.conn
            .execute(
                "WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < ?1)
                 INSERT INTO write_parked_roots(root_id, folder_id, recheck_at, state)
                 SELECT 10000 + i, 10000 + i, ?2, ?3 FROM k",
                params![n, recheck, state],
            )
            .unwrap(),
        rows
    );
}

/// A release that crosses the chunk boundary moves every folder parked until its drive is connected: the root and the
/// folders of two chunks (the second one moves the one left over), and a second pass moves none.
#[test]
fn a_release_across_the_chunk_boundary_moves_every_folder() {
    let (c, _) = two_queued();
    let root = RootId::new(1);
    let folders = CHUNK + 1;
    add_parked_folders(&c, folders, UNTIL_RELEASED);
    c.root_answer(root, Answer::Offline, 110).unwrap();
    let serial = serial_of_d(&c);
    assert_eq!(
        c.release_parked_on(&[serial]).unwrap(),
        u64::try_from(folders + 1).unwrap(),
        "the root and each folder"
    );
    let due = c.parked_folders_due(root, 110, usize::try_from(2 * folders).unwrap()).unwrap();
    assert_eq!(due.len(), usize::try_from(folders).unwrap(), "every released folder is due at once");
    assert_eq!(c.release_parked_on(&[serial]).unwrap(), 0, "a second pass finds nothing to release");
}

/// A release that crosses the chunk boundary moves every root parked until its drive is connected, each in its own chunk.
#[test]
fn a_release_across_the_chunk_boundary_moves_every_root() {
    let c = rooted_library();
    let roots = CHUNK + 1;
    add_parked_roots(&c, roots, UNTIL_RELEASED, ROOT_ABSENT);
    let serial = serial_of_d(&c);
    assert_eq!(c.release_parked_on(&[serial]).unwrap(), u64::try_from(roots).unwrap(), "every root");
    let due = c.parked_roots_due(110, usize::try_from(2 * roots).unwrap()).unwrap();
    assert_eq!(due.len(), usize::try_from(roots).unwrap(), "every released root is due at once");
}

/// A drive that goes flips every folder of its root past the chunk boundary (two full chunks and one more) to the offline
/// mark, with the folder that answered offline: none is left on a finite schedule.
#[test]
fn park_folders_of_flips_every_folder_across_the_chunk_boundary() {
    let (c, _) = two_queued();
    let root = RootId::new(1);
    let folders = 2 * CHUNK + 1;
    add_parked_folders(&c, folders, 130);
    c.folder_answer(FolderId::new(1), Answer::Offline, 110).unwrap();
    let offline = count_with(
        &c,
        "SELECT count(*) FROM write_parked_folders WHERE root_id = ?1 AND recheck_at = ?2",
        params![root.get(), UNTIL_RELEASED],
    );
    assert_eq!(offline, folders + 1, "folder 1 and every folder of the chunks");
    let scheduled = count_with(
        &c,
        "SELECT count(*) FROM write_parked_folders WHERE root_id = ?1 AND recheck_at <> ?2",
        params![root.get(), UNTIL_RELEASED],
    );
    assert_eq!(scheduled, 0, "no folder keeps a finite schedule");
}
