//! The scan's tests: the walk over fake trees (`fake::TreeListing`) and over catalogs on disk, its transactions, its
//! workers, its frames and its streamed folders.

use std::ops::ControlFlow;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pg_catalog::{Catalog, Role};
use pg_jobs::control::Control;
use pg_model::ids::{FileId, LinkId};
use pg_model::ledger::FolderFailure;
use pg_model::location::Location;
use pg_model::media::Ext;
use pg_model::meter::{Counter, Gauge};
use pg_model::name::Name;
use pg_model::refusal::RefusedReason;
use pg_model::rules::{Path as RulePath, PathRules};
use pg_platform::names::{name_from_native, units_of};
use pg_platform::native::{PATH_RULES, Unit};

use crate::error::{Error, ScanError, Space, out_of_space};
use crate::fake::{self, TreeEntry, TreeListing};
use crate::pace::{BATCH, Pacing, RENEW_EVERY};
use crate::pool::AHEAD_ENTRIES;
use crate::run;
use crate::skip::skipped_name;
use crate::stats::{ScanStats, SeenCount};
use crate::walk::{FRAMES_RAM, INLINE_ENTRIES};

#[test]
fn a_listed_name_is_kept_exactly() {
    // An unpaired surrogate (NTFS) or a byte no UTF-8 sequence holds (Unix): the units come back as they were
    // listed, where a lossy decode would have given U+FFFD.
    #[cfg(windows)]
    let units: Vec<Unit> = vec![0x61, 0xD800, 0x62];
    #[cfg(unix)]
    let units: Vec<Unit> = vec![0x61, 0xFF, 0x62];
    let name = name_from_native(&units);
    assert_eq!(units_of(name.as_bytes()), units);
    assert!(Ext::of_name_bytes(name.as_bytes()).is_none());
}

/// A file entry, on the folder's volume.
fn file(name: &str, file_id: u64, size: u64) -> TreeEntry {
    TreeEntry { size, folder: false, ..folder(name, file_id) }
}

/// A folder entry.
fn folder(name: &str, file_id: u64) -> TreeEntry {
    TreeEntry {
        name: units_of(name.as_bytes()),
        folder: true,
        reparse: false,
        file_id,
        size: 0,
        mtime: 1,
        device: None,
        created: None,
    }
}

/// The fake tree of `tree` on `root_volume`, its folders spelled under the rules the tests catalog uses.
fn fake_listing<S: AsRef<str>>(root_volume: u64, tree: &[(S, Vec<TreeEntry>)]) -> TreeListing {
    TreeListing::under(PATH_RULES, root_volume, tree)
}

/// The volume the fake trees' roots are on: a root's location is on it, and a walk of a tree listed on another volume
/// is refused (`VolumeChanged`). A tree whose files moved to another volume lists them on their own device ([`on`]).
const FAKE_VOLUME: u64 = 1;

/// The folder at the fake full path `full`, as the catalog holds it: on [`FAKE_VOLUME`], its place the path's parts.
fn at(full: &RulePath) -> Location {
    Location::new(FAKE_VOLUME, full.parts.clone())
}

/// `tree` with its files on the device `volume` (their identities that volume's), its folders where they were: the
/// files of a tree whose volume was renumbered, as the walk of their unchanged root sees them.
fn on<S: AsRef<str> + Clone>(volume: u64, tree: &[(S, Vec<TreeEntry>)]) -> Vec<(S, Vec<TreeEntry>)> {
    tree.iter()
        .map(|(folder, entries)| {
            let entries = entries
                .iter()
                .map(|e| if e.folder { e.clone() } else { TreeEntry { device: Some(volume), ..e.clone() } })
                .collect();
            (folder.clone(), entries)
        })
        .collect()
}

/// [`run::walk`] of the folder at the fake full path `full`, the tree answering for the disk (`TreeListing::holds`).
fn walk(
    catalog: &mut Catalog,
    full: &RulePath,
    ctl: &Control,
    lister: &mut TreeListing,
) -> Result<ScanStats, ScanError> {
    let mut holds = lister.holds();
    run::walk(catalog, &at(full), full, ctl, lister, &mut holds)
}

/// [`run::walk_paced`] of the folder at the fake full path `full`, with the batch and renewal pacing `pacing_of` makes.
fn walk_in_batches(
    catalog: &mut Catalog,
    full: &RulePath,
    ctl: &Control,
    lister: &mut TreeListing,
    batch_size: usize,
    renew_every: Duration,
) -> Result<ScanStats, ScanError> {
    let mut holds = lister.holds();
    run::walk_paced(catalog, &at(full), full, ctl, lister, &mut holds, run::pacing_of(batch_size, renew_every))
}

/// [`run::walk_paced`] of the folder at the fake full path `full`.
fn walk_paced(
    catalog: &mut Catalog,
    full: &RulePath,
    ctl: &Control,
    lister: &mut TreeListing,
    pacing: Pacing,
) -> Result<ScanStats, ScanError> {
    let mut holds = lister.holds();
    run::walk_paced(catalog, &at(full), full, ctl, lister, &mut holds, pacing)
}

/// The root path of the fake tree, under the rules the tests catalog uses.
fn fake_root() -> RulePath {
    fake_root_under(pg_platform::native::PATH_RULES)
}

/// The root path of the fake tree under `rules`.
fn fake_root_under(rules: PathRules) -> RulePath {
    rules.parse(&fake::path_of(rules, "")).unwrap()
}

/// One scan of the fake tree into a catalog, under the catalog's rules, its root on [`FAKE_VOLUME`] and its files on
/// `files_volume` (another volume: the files' identities renumbered, [`on`]).
fn scan_fake<S: AsRef<str> + Clone>(
    catalog: &mut Catalog,
    tree: &[(S, Vec<TreeEntry>)],
    files_volume: u64,
) -> ScanStats {
    let rules = catalog.rules();
    let root = fake_root_under(rules);
    // The first scan of the catalog adds the root; a later one finds it in the library (`add_root` adds nothing then).
    if catalog.root_id(&at(&root)).unwrap().is_none() {
        assert!(catalog.add_root(&at(&root)).unwrap(), "the root is new to the library, so it is added");
    }
    let tree = if files_volume == FAKE_VOLUME { tree.to_vec() } else { on(files_volume, tree) };
    let mut lister = TreeListing::under(rules, FAKE_VOLUME, &tree);
    walk(catalog, &root, &Control::new(), &mut lister).unwrap()
}

fn catalog() -> Catalog {
    Catalog::prepare(Path::new(":memory:"), pg_catalog::Versions::current(), pg_platform::native::PATH_RULES).unwrap()
}

/// Every root of `c`: the roots the import's list is given (the library folders the catalog holds).
fn every_root(c: &Catalog) -> Vec<pg_model::ids::RootId> {
    c.roots().unwrap().iter().map(|root| root.id).collect()
}

#[test]
fn an_entry_with_no_file_id_makes_its_folder_unreadable() {
    // The folder's other entries are not recorded either: the listing fails as a whole.
    let mut lister = fake_listing(1, &[("", vec![file("a.jpg", 7, 1), file("b.jpg", 0, 1)])]);
    let root = units_of(crate::fake::path_of(pg_platform::native::PATH_RULES, "").as_bytes());
    assert!(matches!(
        crate::walk::gather(&mut lister, &root, INLINE_ENTRIES, &mut || ControlFlow::Continue(())),
        Ok(crate::walk::Gathered::NoId)
    ));
}

#[test]
fn the_dot_entries_may_have_no_file_id() {
    let mut lister = fake_listing(1, &[("", vec![file(".", 0, 1), file("..", 0, 1), file("a.jpg", 7, 1)])]);
    let root = units_of(crate::fake::path_of(pg_platform::native::PATH_RULES, "").as_bytes());
    assert!(matches!(
        crate::walk::gather(&mut lister, &root, INLINE_ENTRIES, &mut || ControlFlow::Continue(())),
        Ok(crate::walk::Gathered::Entries { entries, ignored: 2 }) if entries.len() == 1
    ));
}

#[test]
fn dot_folders_are_not_listed_and_media_is_recognised_in_any_case() {
    assert!(name_from_native(&units_of(b".")).is_dot());
    assert!(name_from_native(&units_of(b"..")).is_dot());
    assert!(!name_from_native(&units_of(b"...")).is_dot());
    assert!(Ext::of_name_bytes(b"a.mozjpeg.JPG").is_some());
}

#[test]
fn a_reparse_file_keeps_its_row_and_gets_no_content() {
    // a.jpg is recorded; then it is a cloud placeholder (a reparse point) of another size. Its row stays, is seen
    // by the second scan, and keeps the size it had (nothing is read from the placeholder). b.jpg is new and a
    // placeholder: it gets no row at all.
    let mut c = catalog();
    assert!(scan_fake(&mut c, &[("", vec![file("a.jpg", 7, 1)])], 1).complete);
    let placeholder = TreeEntry { reparse: true, ..file("a.jpg", 7, 99) };
    let stats = scan_fake(&mut c, &[("", vec![placeholder, TreeEntry { reparse: true, ..file("b.jpg", 8, 5) }])], 1);
    assert_eq!(stats.skipped_reparse, 2);
    assert_eq!(stats.missing, 0);
    let status = c.status().unwrap();
    assert_eq!((status.files, status.missing), (1, 0));
    // A reparse file is not a failure: the folder ledger has no row for it.
    assert!(c.failed_folders(10).unwrap().is_empty());
}

#[test]
fn a_reparse_folder_is_not_descended_and_its_rows_are_kept() {
    let mut c = catalog();
    assert!(scan_fake(&mut c, &[("", vec![folder("sub", 20)]), ("sub", vec![file("a.jpg", 9, 1)])], 1).complete);
    let link = TreeEntry { reparse: true, ..folder("sub", 20) };
    let stats = scan_fake(&mut c, &[("", vec![link]), ("sub", vec![])], 1);
    assert_eq!(stats.skipped_reparse, 1);
    // The subtree was not listed, so its file is not missing.
    assert_eq!(stats.missing, 0);
    assert_eq!(c.status().unwrap().missing, 0);
    // Nor is the reparse folder a failure: it is skipped, not recorded as unreadable or refused.
    assert!(c.failed_folders(10).unwrap().is_empty());
}

#[test]
fn a_renumbered_volume_rebinds_every_row_and_loses_none() {
    // The same tree on volume 1, then on volume 2 (a device renumbered at a restart): every file is found again under its
    // new identity, none is ambiguous, and none is missing.
    let mut c = catalog();
    let tree = [("", vec![file("a.jpg", 7, 1), folder("sub", 20)]), ("sub", vec![file("b.jpg", 8, 2)])];
    assert!(scan_fake(&mut c, &tree, 1).complete);
    let stats = scan_fake(&mut c, &tree, 2);
    assert_eq!(
        (stats.pairing.rebound, stats.pairing.ambiguous, stats.pairing.unpaired_with_data, stats.missing),
        (2, 0, 0, 0)
    );
    assert_eq!(c.status().unwrap().files, 2);
}

#[test]
fn a_complete_scan_with_a_reparse_folder_still_pairs_the_rest_of_the_root() {
    // c.jpg (file 5) in the root, a.jpg in sub, on volume 1. Then the root is on volume 2, sub is a link, and c.jpg
    // is d.jpg (moved while the app was closed): tier 2 pairs it, though the walk skipped sub, and sub's file is
    // kept as it was (neither missing nor a candidate).
    let mut c = catalog();
    let before = [("", vec![file("c.jpg", 5, 3), folder("sub", 20)]), ("sub", vec![file("a.jpg", 9, 1)])];
    assert!(scan_fake(&mut c, &before, 1).complete);
    let link = TreeEntry { reparse: true, ..folder("sub", 20) };
    let stats = scan_fake(&mut c, &[("", vec![file("d.jpg", 5, 3), link]), ("sub", vec![])], 2);
    assert!(stats.complete);
    assert_eq!((stats.skipped_reparse, stats.pairing.rebound, stats.pairing.ambiguous), (1, 1, 0));
    assert_eq!(stats.missing, 0);
    assert_eq!(c.status().unwrap().missing, 0);
    assert!(c.failed_folders(10).unwrap().is_empty(), "a reparse folder is not a failure");
}

#[test]
fn an_unreadable_folder_is_skipped_and_the_rest_of_the_root_is_paired() {
    // As above, with sub unreadable (the fake has no listing for it): the same pairing, and one error.
    let mut c = catalog();
    let before = [("", vec![file("c.jpg", 5, 3), folder("sub", 20)]), ("sub", vec![file("a.jpg", 9, 1)])];
    assert!(scan_fake(&mut c, &before, 1).complete);
    let stats = scan_fake(&mut c, &[("", vec![file("d.jpg", 5, 3), folder("sub", 20)])], 2);
    assert!(stats.complete);
    assert_eq!((stats.errors, stats.pairing.rebound), (1, 1));
    assert_eq!(c.status().unwrap().missing, 0);
}

/// The keys the scan stores are the ones the grid looks folders up by: a folder ending in Σ
/// after a letter (`ΟΔΥΣΣΕΥΣ`, whose final sigma lowercases differently from a whole-word fold) lists its files,
/// alone and with its subfolders, under both rules.
fn scanned_folders_list_their_files_in_the_grid(rules: PathRules) {
    use pg_model::query::{Query, Sort};

    let mut c = Catalog::prepare(Path::new(":memory:"), pg_catalog::Versions::current(), rules).unwrap();
    let tree = [
        ("", vec![folder("ΑΣ", 20), folder("ΟΔΥΣΣΕΥΣ", 21)]),
        ("ΑΣ", vec![file("a.jpg", 1, 1)]),
        ("ΟΔΥΣΣΕΥΣ", vec![file("b.jpg", 2, 1), folder("child", 22)]),
        ("ΟΔΥΣΣΕΥΣ/child", vec![file("c.jpg", 3, 1)]),
    ];
    let stats = scan_fake(&mut c, &tree, 1);
    assert_eq!((stats.files, stats.errors), (3, 0));
    let names = |rel: &str, recursive: bool| -> Vec<String> {
        let folder = rules.merge(&rules.parse(&fake::path_of(rules, rel)).unwrap());
        let entries = c.list_grid(&folder, recursive, &Query::default(), Sort::default()).unwrap();
        entries
            .iter()
            .filter_map(|e| c.details(e.id).unwrap()?.location.parts().last().map(|n| n.display().into_owned()))
            .collect()
    };
    assert_eq!(names("ΑΣ", false), ["a.jpg"]);
    assert_eq!(names("ΟΔΥΣΣΕΥΣ", false), ["b.jpg"]);
    assert_eq!(names("ΟΔΥΣΣΕΥΣ", true), ["b.jpg", "c.jpg"]);
    assert_eq!(names("ΟΔΥΣΣΕΥΣ/child", false), ["c.jpg"]);
    assert_eq!(names("", true), ["a.jpg", "b.jpg", "c.jpg"]);
}

#[test]
fn scanned_folders_list_their_files_in_the_grid_windows() {
    scanned_folders_list_their_files_in_the_grid(PathRules::Windows);
}

#[test]
fn scanned_folders_list_their_files_in_the_grid_posix() {
    scanned_folders_list_their_files_in_the_grid(PathRules::Posix);
}

#[test]
fn the_ntfs_system_folders_are_skipped_on_every_rule_set_without_case() {
    for rules in [PathRules::Windows, PathRules::Posix] {
        assert!(skipped_name(rules, b"$RECYCLE.BIN"), "{rules:?}");
        assert!(skipped_name(rules, b"$recycle.bin"), "{rules:?}");
        assert!(skipped_name(rules, b"system volume information"), "{rules:?}");
        assert!(!skipped_name(rules, b"System Volume Information2"), "{rules:?}");
    }
}

#[test]
fn each_rule_set_skips_its_own_folders_and_the_posix_ones_exactly() {
    assert!(skipped_name(PathRules::Windows, b"_QUARANTINE"));
    assert!(!skipped_name(PathRules::Windows, b".cache"));
    assert!(!skipped_name(PathRules::Windows, b".Trash-1000"));
    assert!(skipped_name(PathRules::Posix, b".cache"));
    assert!(!skipped_name(PathRules::Posix, b".CACHE"), "Posix names are exact");
    assert!(skipped_name(PathRules::Posix, b".Trash-1000"), "the trash is a prefix");
    assert!(!skipped_name(PathRules::Posix, b".Trashy"));
    assert!(skipped_name(PathRules::Posix, b"lost+found"));
    assert!(!skipped_name(PathRules::Posix, b"Pics"));
    assert!(!skipped_name(PathRules::Posix, b"pics"));
}

#[test]
fn a_folder_already_on_the_path_is_skipped_and_counted() {
    // "loop" (volume 1, file 20) holds an entry with the same identity: a bind-mount cycle.
    let mut c = catalog();
    let stats = scan_fake(&mut c, &[("", vec![folder("loop", 20)]), ("loop", vec![folder("again", 20)])], 1);
    assert_eq!(stats.loops, 1);
    assert_eq!(stats.folders, 2);
}

#[test]
fn a_mount_refused_by_its_file_system_is_not_walked_and_its_rows_stay() {
    // "mnt" is on another device (volume 2) under the root. It is walked on the first scan; the second refuses it, and
    // then its file is neither walked nor marked missing (its folder was not seen, as an unreadable one is not).
    let mut c = catalog();
    assert!(c.add_root(&at(&fake_root())).unwrap());
    let mnt = TreeEntry { device: Some(2), ..folder("mnt", 30) };
    let tree = [("", vec![file("a.jpg", 7, 1), mnt]), ("mnt", vec![file("m.jpg", 8, 1)])];
    let first = walk(&mut c, &fake_root(), &Control::new(), &mut fake_listing(1, &tree)).unwrap();
    assert_eq!((first.refused_mounts, c.status().unwrap().files), (0, 2));
    let mut refusing = fake_listing(1, &tree).refusing("mnt");
    let second = walk(&mut c, &fake_root(), &Control::new(), &mut refusing).unwrap();
    assert_eq!(second.refused_mounts, 1);
    assert!(
        second.refused_mount_list.first().is_some_and(|f| f
            .mount
            .parts
            .last()
            .is_some_and(|n| n == &Name::from("mnt"))
            && f.reason == RefusedReason::Nfs),
        "the mount, with its reason: {:?}",
        second.refused_mount_list
    );
    assert_eq!((second.missing, c.status().unwrap().files), (0, 2));
}

/// The present links of the catalog (the entries), each with its file and name, by id.
fn present_links(c: &Catalog) -> Vec<(LinkId, FileId, String)> {
    state::present_links(c).unwrap()
}

#[test]
fn a_second_path_to_a_file_is_a_link_of_its_own_and_neither_flips() {
    // A hard link: the same identity under the root and under sub. Each name is a link of the one file, on every scan,
    // whichever the walk lists first; nothing is skipped.
    let mut c = catalog();
    let tree = [("", vec![file("a.jpg", 7, 1), folder("sub", 20)]), ("sub", vec![file("b.jpg", 7, 1)])];
    let first = scan_fake(&mut c, &tree, 1);
    assert_eq!(first.changed, 2, "both names recorded");
    let links = present_links(&c);
    assert_eq!(links.len(), 2, "{links:?}");
    assert!(links.iter().all(|l| Some(l.1) == links.first().map(|f| f.1)), "one file at both names: {links:?}");
    let second = scan_fake(&mut c, &tree, 1);
    assert_eq!((second.changed, second.missing), (0, 0), "nothing changes on the next scan");
    assert_eq!(present_links(&c), links, "each name keeps its entry");
    assert_eq!(c.status().unwrap().files, 1);
}

#[test]
fn a_renamed_hard_link_keeps_its_entry_and_the_other_name_keeps_its_own() {
    // A file at two names; one is renamed (sub/b.jpg to sub/c.jpg). The renamed name's entry moves (the tree no longer
    // holds b.jpg), the other stays, and a complete walk leaves no stale name behind.
    let mut c = catalog();
    let tree = [("", vec![file("a.jpg", 7, 1), folder("sub", 20)]), ("sub", vec![file("b.jpg", 7, 1)])];
    assert!(scan_fake(&mut c, &tree, 1).complete);
    let before = present_links(&c);
    let renamed = [("", vec![file("a.jpg", 7, 1), folder("sub", 20)]), ("sub", vec![file("c.jpg", 7, 1)])];
    let stats = scan_fake(&mut c, &renamed, 1);
    assert_eq!((stats.changed, stats.missing), (1, 0), "{stats:?}");
    let after = present_links(&c);
    let id_of = |links: &[(LinkId, FileId, String)], name: &str| links.iter().find(|l| l.2 == name).map(|l| l.0);
    assert_eq!(id_of(&after, "a.jpg"), id_of(&before, "a.jpg"), "a.jpg keeps its entry: {after:?}");
    assert_eq!(id_of(&after, "c.jpg"), id_of(&before, "b.jpg"), "c.jpg is b.jpg's entry, renamed: {after:?}");
    assert_eq!(after.len(), 2, "no stale b.jpg: {after:?}");
}

#[test]
fn an_entry_with_no_file_id_in_the_walk_keeps_its_siblings_unchanged() {
    let mut c = catalog();
    assert!(scan_fake(&mut c, &[("", vec![file("a.jpg", 7, 1)])], 1).complete);
    let mut lister = fake_listing(1, &[("", vec![file("a.jpg", 7, 9), file("b.jpg", 0, 1)])]);
    let stats = walk(&mut c, &fake_root(), &Control::new(), &mut lister).unwrap();
    assert_eq!(stats.errors, 1, "the folder is unreadable");
    assert_eq!(stats.missing, 0);
}

// The walk's transactions (the write-lock section of the module docs, W2): nothing holds the catalog's write lock across a listing or a
// pause, overlapping walks are refused while one runs, and a batch changes only the rows still as it read them.

use std::sync::mpsc;

use pg_catalog::Listed;
use pg_catalog::fixture::{WriteHolds, state};
use pg_model::turns::Turns;

/// A catalog on disk (a second connection can reach it), prepared with a library folder at the fake root.
fn on_disk(prefix: &str) -> std::path::PathBuf {
    let dir = pg_testkit::run_folder("scratch_scan", prefix).unwrap();
    let path = dir.join("catalog.sqlite");
    let c = Catalog::prepare(&path, pg_catalog::Versions::current(), pg_platform::native::PATH_RULES).unwrap();
    assert!(c.add_root(&at(&fake_root())).unwrap());
    path
}

fn open(path: &Path) -> Catalog {
    Catalog::open(path, pg_platform::native::PATH_RULES, Role::Keeper).unwrap()
}

/// Whether another connection can take the write lock within `wait` (a write of its own: a library folder added
/// beside the fake root).
fn another_can_write(path: &Path, wait: Duration) -> bool {
    let other = open(path);
    other.set_busy_timeout(wait).unwrap();
    let rules = pg_platform::native::PATH_RULES;
    let elsewhere = match rules {
        PathRules::Windows => r"D:\elsewhere",
        PathRules::Posix => "/elsewhere",
    };
    other.add_root(&at(&rules.parse(elsewhere).unwrap())).is_ok()
}

/// A root with folders `a`, `b` and `c`, one file each. The walk pops them `c`, `b`, `a`.
fn three_folders() -> Vec<(&'static str, Vec<TreeEntry>)> {
    vec![
        ("", vec![folder("a", 20), folder("b", 21), folder("c", 22)]),
        ("a", vec![file("a.jpg", 1, 1)]),
        ("b", vec![file("b.jpg", 2, 1)]),
        ("c", vec![file("c.jpg", 3, 1)]),
    ]
}

#[test]
fn a_paused_walk_holds_no_write_lock() {
    let path = on_disk("scan-paused");
    let ctl = Arc::new(Control::new());
    let (listed, at_b) = mpsc::channel();
    let pausing = ctl.clone();
    let lister = fake_listing(1, &three_folders()).on_listing("b", move || {
        pausing.set_paused(true);
        listed.send(()).expect("the test waits for the listing");
    });
    let (walk_ctl, walk_path) = (ctl.clone(), path.clone());
    let walking = std::thread::spawn(move || {
        let mut lister = lister;
        walk(&mut open(&walk_path), &fake_root(), &walk_ctl, &mut lister).map_err(|e| e.to_string())
    });
    at_b.recv_timeout(Duration::from_secs(30)).unwrap();
    // The walk writes what it built and waits at its next checkpoint: holding nothing, whatever the pause lasts.
    assert!(another_can_write(&path, Duration::from_secs(2)), "a paused walk held the write lock");
    ctl.set_paused(false);
    let stats = walking.join().unwrap().unwrap();
    assert!(stats.complete);
    assert_eq!((stats.files, open(&path).status().unwrap().files), (3, 3));
}

#[test]
fn a_slow_listing_holds_no_write_lock() {
    let path = on_disk("scan-slow");
    let (listing, at_b) = mpsc::channel();
    let lister = fake_listing(1, &three_folders()).on_listing("b", move || {
        listing.send(()).expect("the test waits for the listing");
        std::thread::sleep(Duration::from_millis(1500));
    });
    let walk_path = path.clone();
    let walking = std::thread::spawn(move || {
        let mut lister = lister;
        walk(&mut open(&walk_path), &fake_root(), &Control::new(), &mut lister).map_err(|e| e.to_string())
    });
    at_b.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(another_can_write(&path, Duration::from_millis(500)), "a walk held the write lock while it listed");
    assert!(walking.join().unwrap().unwrap().complete);
}

#[test]
fn a_stop_mid_walk_keeps_what_it_listed_and_marks_nothing_missing() {
    let mut c = catalog();
    assert!(scan_fake(&mut c, &three_folders(), 1).complete);
    // Then every file is bigger and c.jpg is gone; the walk is stopped as it lists b, so a is never listed.
    let mut tree = three_folders();
    for (_, entries) in &mut tree {
        for e in entries.iter_mut().filter(|e| !e.folder) {
            e.size = 5;
        }
    }
    tree[3].1.clear();
    let ctl = Arc::new(Control::new());
    let stopping = ctl.clone();
    let mut lister = fake_listing(1, &tree).on_listing("b", move || stopping.request_stop());
    let stopped = walk(&mut c, &fake_root(), &ctl, &mut lister).unwrap();
    assert!(!stopped.complete);
    assert_eq!((stopped.changed, stopped.missing), (1, 0), "b.jpg's change is in; nothing is marked missing");
    assert_eq!(c.status().unwrap().missing, 0, "c.jpg is not missing after a stopped walk");
    // The lease went with the stopped walk: the next one runs, and finds a.jpg changed and c.jpg gone.
    let complete = scan_fake(&mut c, &tree, 1);
    assert!(complete.complete);
    assert_eq!((complete.changed, complete.missing), (1, 1));
}

/// A first import sets aside the indexes its batches would keep in order, and makes them again when it ends complete:
/// while it walks, another connection's walks of the present files are gated; after it, nothing is owed and the reads
/// that need the indexes open. A stopped one leaves them owed, for the walk that continues it (R6).
#[test]
fn a_first_import_sets_its_indexes_aside_and_makes_them_again_unless_stopped() {
    for stop in [false, true] {
        let path = on_disk(if stop { "first-import-stopped" } else { "first-import" });
        let mut c = open(&path);
        let ctl = Arc::new(Control::new());
        let gated = Arc::new(std::sync::Mutex::new(None));
        let (stopping, gated_in, path_in) = (ctl.clone(), gated.clone(), path);
        let mut lister = fake_listing(1, &three_folders()).on_listing("b", move || {
            let other = open(&path_in);
            *gated_in.lock().unwrap() = Some(other.walks_ready().is_err());
            if stop {
                stopping.request_stop();
            }
        });
        let walked = walk(&mut c, &fake_root(), &ctl, &mut lister).unwrap();
        assert_eq!(walked.complete, !stop);
        assert_eq!(*gated.lock().unwrap(), Some(true), "stop {stop}: set aside while it walked");
        assert_eq!(c.walks_ready().is_ok(), !stop, "stop {stop}: made again only when complete");
        assert_eq!(
            c.import_cursor(&every_root(&c)).is_ok(),
            !stop,
            "stop {stop}: the import's list opens only when complete"
        );
        assert_eq!(c.indexes_built() > 0, !stop, "stop {stop}: built by this walk only when complete");
    }
}

#[test]
fn a_walk_that_panics_gives_its_lease_back() {
    let mut c = catalog();
    assert!(c.add_root(&at(&fake_root())).unwrap());
    let mut lister = fake_listing(1, &three_folders()).on_listing("b", || panic!("the listing panicked"));
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        walk(&mut c, &fake_root(), &Control::new(), &mut lister).map(|_| ())
    }));
    assert!(panicked.is_err());
    assert!(scan_fake(&mut c, &three_folders(), 1).complete, "the next walk is not refused");
}

#[test]
fn an_overlapping_walk_is_refused_while_one_runs_and_runs_after_it() {
    let path = on_disk("scan-overlap");
    assert!(scan_fake(&mut open(&path), &three_folders(), 1).complete);
    let ctl = Arc::new(Control::new());
    let (listed, at_b) = mpsc::channel();
    let pausing = ctl.clone();
    let lister = fake_listing(1, &three_folders()).on_listing("b", move || {
        pausing.set_paused(true);
        listed.send(()).expect("the test waits for the listing");
    });
    let (walk_ctl, walk_path) = (ctl.clone(), path.clone());
    let walking = std::thread::spawn(move || {
        let mut lister = lister;
        walk(&mut open(&walk_path), &fake_root(), &walk_ctl, &mut lister).map_err(|e| e.to_string())
    });
    at_b.recv_timeout(Duration::from_secs(30)).unwrap();
    // A walk of a folder inside the one walked is refused, with nothing written.
    let sub = fake_root().child(&Name::from("a"));
    let mut other = open(&path);
    let refused = walk(&mut other, &sub, &Control::new(), &mut fake_listing(1, &three_folders()));
    assert!(matches!(refused, Err(ScanError::Busy { .. })), "{refused:?}");
    ctl.set_paused(false);
    assert!(walking.join().unwrap().unwrap().complete);
    // Once it ended, the refused walk runs, and no file that is there is marked missing.
    let after = walk(&mut other, &sub, &Control::new(), &mut fake_listing(1, &three_folders())).unwrap();
    assert!(after.complete);
    assert_eq!((after.missing, other.status().unwrap().missing), (0, 0));
}

#[test]
fn a_write_back_between_the_listing_and_the_batch_is_kept_and_a_real_change_is_not_blocked() {
    let path = on_disk("scan-write-back");
    let tree = [("", vec![file("f.jpg", 7, 1), folder("sub", 20)]), ("sub", vec![file("g.jpg", 8, 1)])];
    let mut c = open(&path);
    assert!(scan_fake(&mut c, &tree, 1).complete);
    state::stub_analysis_of_all(&c).unwrap();
    let f = state::file_id(&c, "f.jpg").unwrap();
    assert_eq!(c.status().unwrap().pending, 0);
    // The file's content generation is up one at each change of its size or mtime: 1 as found, 2 after the write-back,
    // 3 after the change on disk.
    let row = |c: &Catalog, size: u64, mtime: i64, content_gen: i64| {
        c.is_current(f, &Listed { size, mtime, turns: Turns::NONE, content_gen })
    };

    // The root (and f.jpg in it) is listed, then the app rewrites f.jpg's metadata as sub is listed: the batch,
    // written after, leaves the row the write-back made, and nothing is due.
    let hook_path = path.clone();
    let mut lister = fake_listing(1, &tree).on_listing("sub", move || {
        state::change_mtime(&open(&hook_path), f, 999).unwrap();
    });
    let stats = walk(&mut c, &fake_root(), &Control::new(), &mut lister).unwrap();
    assert_eq!((stats.changed, stats.missing), (0, 0));
    assert!(row(&c, 1, 999, 2).unwrap(), "the write-back's row was undone by an older listing");
    assert_eq!(c.status().unwrap().pending, 0);

    // A real change on disk is written though the row's change number moved meanwhile (here, the file asked to be
    // imported again): the guard compares the row's size and time, not its stamps.
    let mut changed = tree.clone();
    changed[0].1[0].size = 5;
    let hook_path = path;
    let mut lister = fake_listing(1, &changed).on_listing("sub", move || {
        assert_eq!(open(&hook_path).mark_pending(&[f]).unwrap(), 1, "the file is marked");
    });
    let stats = walk(&mut c, &fake_root(), &Control::new(), &mut lister).unwrap();
    assert_eq!(stats.changed, 1);
    assert!(row(&c, 5, 1, 3).unwrap(), "a real change was blocked by a change number");
}

/// A creation time the file system gives at last is a change the walk tells, once: the grid sorts by it, and the library
/// reads its views again only after a walk that changed something.
#[test]
fn a_creation_time_filled_in_is_a_change_the_walk_tells() {
    let path = on_disk("scan-created");
    let mut c = open(&path);
    let without = [("", vec![file("f.jpg", 7, 1)])];
    let with = [("", vec![TreeEntry { created: Some(5), ..file("f.jpg", 7, 1) }])];
    assert_eq!(scan_fake(&mut c, &without, 1).changed, 1, "the new file");
    assert_eq!(scan_fake(&mut c, &without, 1).changed, 0);
    assert_eq!(scan_fake(&mut c, &with, 1).changed, 1, "its creation time");
    assert_eq!(scan_fake(&mut c, &with, 1).changed, 0);
    assert_eq!(scan_fake(&mut c, &without, 1).changed, 0, "a time not given takes none away");
}

// A write-back that commits once a folder's entries are given, before the walk goes on (the hook after the root's
// listing): the batch keeps the row the write-back made. The folder's rows were read before its listing, so the
// row no longer equals them, and the file is only marked seen.
#[test]
fn a_write_back_while_its_own_folder_is_listed_is_kept() {
    let path = on_disk("scan-write-back-own-folder");
    let tree = [("", vec![file("f.jpg", 7, 1)])];
    let mut c = open(&path);
    assert!(scan_fake(&mut c, &tree, 1).complete);
    let f = state::file_id(&c, "f.jpg").unwrap();
    let hook_path = path;
    let mut lister = fake_listing(1, &tree).after_listing("", move || {
        state::change_mtime(&open(&hook_path), f, 999).unwrap();
    });
    let stats = walk(&mut c, &fake_root(), &Control::new(), &mut lister).unwrap();
    assert_eq!((stats.changed, stats.missing), (0, 0));
    // The write-back's mtime is the file's second content generation.
    let rewritten = Listed { size: 1, mtime: 999, turns: Turns::NONE, content_gen: 2 };
    assert!(c.is_current(f, &rewritten).unwrap(), "the write-back's row was undone by an older listing");
}

// A file with two names (hard links) in two folders, listed first by the name it has no link at, and rewritten by the
// app through the other name once that folder is listed, before the walk writes its batch: the second name is a link
// of its own, with the values it was listed with, and the file keeps the values the write-back made (a file's values
// are the greatest of its present links', so the older listing does not undo them). The other name's folder is listed
// after the write-back, so it lists the new mtime, which its row already has.
#[test]
fn a_write_back_through_another_name_of_a_file_is_kept() {
    let path = on_disk("scan-write-back-hard-link");
    let first = [("", vec![folder("a", 20), folder("b", 21)]), ("a", vec![file("p.jpg", 7, 1)]), ("b", vec![])];
    let mut c = open(&path);
    assert!(scan_fake(&mut c, &first, 1).complete);
    let f = state::file_id(&c, "p.jpg").unwrap();
    // b now holds a second name of the file, and the walk lists it first (it takes the root's last folder first).
    let linked = [
        ("", vec![folder("a", 20), folder("b", 21)]),
        ("a", vec![TreeEntry { mtime: 999, ..file("p.jpg", 7, 1) }]),
        ("b", vec![file("q.jpg", 7, 1)]),
    ];
    let hook_path = path;
    let mut lister = fake_listing(1, &linked).after_listing("b", move || {
        state::change_mtime(&open(&hook_path), f, 999).unwrap();
    });
    let stats = walk(&mut c, &fake_root(), &Control::new(), &mut lister).unwrap();
    assert_eq!(stats.changed, 1, "q.jpg is a new link of the file");
    let names: Vec<(FileId, String)> = present_links(&c).into_iter().map(|(_, file, name)| (file, name)).collect();
    assert_eq!(names, [(f, "p.jpg".to_string()), (f, "q.jpg".to_string())]);
    // The write-back's mtime is the file's second content generation.
    let rewritten = Listed { size: 1, mtime: 999, turns: Turns::NONE, content_gen: 2 };
    assert!(c.is_current(f, &rewritten).unwrap(), "the write-back's row was undone by an older listing");
}

// The folder removed from the library while it is walked, by another process (which can't stop this walk): the
// walk ends at its next write, writing nothing, and the folder's files are gone from the catalog.
#[test]
fn a_folder_removed_while_it_is_walked_is_not_written_again() {
    let path = on_disk("scan-removed");
    let mut c = open(&path);
    assert!(scan_fake(&mut c, &three_folders(), 1).complete);
    // Every file is changed on disk, so the walk has its files to write.
    let mut changed = three_folders();
    for (_, entries) in &mut changed {
        for e in entries.iter_mut().filter(|e| !e.folder) {
            e.size = 5;
        }
    }
    let root = c.root_id(&at(&fake_root())).unwrap().unwrap();
    let hook_path = path;
    let mut lister = fake_listing(1, &changed).after_listing("b", move || {
        assert_eq!(open(&hook_path).remove_root(root).unwrap(), Some(3));
    });
    let walked = walk(&mut c, &fake_root(), &Control::new(), &mut lister);
    assert!(matches!(walked, Err(ScanError::Removed { .. })), "{walked:?}");
    let status = c.status().unwrap();
    assert_eq!((status.files, status.missing), (0, 0), "the removed folder's files were written again");
}

// A new import version between a folder's listing and the batch that writes its files: the bump makes the analysed
// files pending (their analyses are older than the version), and the batch, which finds them unchanged, keeps
// neither analysed.
#[test]
fn a_version_bump_between_the_listing_and_the_batch_is_not_undone() {
    let path = on_disk("scan-version-bump");
    let tree = [("", vec![file("f.jpg", 7, 1), folder("sub", 20)]), ("sub", vec![file("g.jpg", 8, 1)])];
    let mut c = open(&path);
    assert!(scan_fake(&mut c, &tree, 1).complete);
    state::stub_analysis_of_all(&c).unwrap();
    assert_eq!(c.status().unwrap().pending, 0);

    // The bump is made while sub is listed, so both batches are written after it.
    let hook_path = path;
    let mut lister = fake_listing(1, &tree).on_listing("sub", move || {
        // One newer than this build's: the import's version is bumped while the walk lists.
        let bumped =
            pg_catalog::Versions { import: pg_model::versions::IMPORT_VERSION + 1, ..pg_catalog::Versions::current() };
        drop(Catalog::prepare(&hook_path, bumped, pg_platform::native::PATH_RULES).unwrap());
    });
    let stats = walk(&mut c, &fake_root(), &Control::new(), &mut lister).unwrap();
    assert_eq!((stats.changed, stats.missing), (0, 0));
    // The bump's steps are due, and the walk does not run them: the app's Upgrade job (or the driver's run) does, after the
    // walk. Until then `pending` (which counts the 1s only) under-reports the stale files.
    assert!(!c.upgrade_steps_due().unwrap().is_empty(), "the bump left a step due");
    assert_eq!(c.run_upgrades(&|| false).unwrap(), pg_catalog::Progress::Done);
    // Pass A set both files to 2 (stale, not yet listed), and Pass B turned them into 1s: the import's queue. Both are
    // counted now, and the walk kept neither analysed.
    let pending = c.status().unwrap().pending;
    assert_eq!(pending, 2, "the bump made both files pending, and the walk kept neither analysed");
    // The stale analyses are kept, not deleted: they stay what the grid shows until the import redoes them, and the
    // import's queue holds exactly the two files.
    assert_eq!(c.status().unwrap().analyzed, 2, "both analyses are still stored, stale");
    let mut listed = c.import_cursor(&every_root(&c)).unwrap();
    let mut due = 0;
    while let Some(page) = listed.take(pg_catalog::PAGE_ROWS).unwrap() {
        due += page.items.len();
    }
    assert_eq!(due, 2, "both files are due for the import");
}

// A Retry (the user's, or a pass's) between a folder's listing and the batch that writes its files. It moves the
// files' change numbers (`files.seq`), which the walk does not compare (only size and mtime are), so the batch
// keeps what it read: nothing changed on disk, nothing is due, and the Retry's own work is not undone.
#[test]
fn a_retry_between_the_listing_and_the_batch_is_not_undone() {
    use pg_catalog::ledger::Failure;
    use pg_model::notice::FilePass;

    let path = on_disk("scan-retry");
    let tree = [("", vec![file("f.jpg", 7, 1), folder("sub", 20)]), ("sub", vec![file("g.jpg", 8, 1)])];
    let mut c = open(&path);
    assert!(scan_fake(&mut c, &tree, 1).complete);
    state::stub_analysis_of_all(&c).unwrap();
    let f = state::file_id(&c, "f.jpg").unwrap();
    // f.jpg is 1 byte (`file`'s third argument), mtime 1, at its first content generation.
    let listed = Listed { size: 1, mtime: 1, turns: Turns::NONE, content_gen: 1 };
    // f.jpg's thumbnail failed; the user retries it while sub is listed.
    let failure =
        Failure { file_id: f, mtime: 1, size: 1, turns: Turns::NONE, error: "does not decode".into(), retry: true };
    assert!(c.record_failures(FilePass::Thumbs, &[failure], 1).unwrap());
    assert!(c.any_failures(FilePass::Thumbs).unwrap());
    let hook_path = path;
    let mut lister = fake_listing(1, &tree).on_listing("sub", move || {
        open(&hook_path).retry_failures(FilePass::Thumbs).unwrap();
    });
    let stats = walk(&mut c, &fake_root(), &Control::new(), &mut lister).unwrap();
    assert_eq!((stats.changed, stats.missing), (0, 0), "a change number is not a change on disk");
    assert!(c.is_current(f, &listed).unwrap(), "the batch kept f.jpg as it was listed");
    assert_eq!(c.status().unwrap().pending, 0, "the Retry made nothing due");
    assert!(!c.any_failures(FilePass::Thumbs).unwrap(), "the Retry's ledger rows stay gone");
}

#[test]
fn a_folder_of_25_000_entries_is_written_whole_across_the_batch_size() {
    let mut c = catalog();
    let big: Vec<TreeEntry> = (0..25_000u64).map(|i| file(&format!("{i:05}.jpg"), 100 + i, 1)).collect();
    let tree = vec![
        ("", vec![folder("big", 20), folder("small", 21)]),
        ("big", big),
        ("small", (0..10u64).map(|i| file(&format!("s{i}.jpg"), 50_000 + i, 1)).collect()),
    ];
    let first = scan_fake(&mut c, &tree, 1);
    assert_eq!((first.files, first.changed, c.status().unwrap().files), (25_010, 25_010, 25_010));
    let again = scan_fake(&mut c, &tree, 1);
    assert_eq!((again.files, again.changed, again.missing), (25_010, 0, 0));
}

// The pairing runs after the last batch, over the catalog, so a row and the file it pairs with in different batches
// still pair: a volume renumbered, and one file moved to another folder and name while closed (tier 2), its old
// row and the file written in different batches. Batches of two entries here.
#[test]
fn a_pairing_across_the_batch_boundary_still_finds_its_rows() {
    let mut c = catalog();
    assert!(c.add_root(&at(&fake_root())).unwrap());
    let folders = |moved_into: &str| -> Vec<(String, Vec<TreeEntry>)> {
        let mut tree = vec![(String::new(), (0..5u64).map(|f| folder(&format!("f{f}"), 100 + f)).collect())];
        for f in 0..5u64 {
            let mut files: Vec<TreeEntry> = (0..2u64).map(|i| file(&format!("{i}.jpg"), 10 + f * 2 + i, 1)).collect();
            if format!("f{f}") == moved_into {
                files.push(file("moved.jpg", 99, 3));
            }
            tree.push((format!("f{f}"), files));
        }
        tree
    };
    let mut first = fake_listing(1, &folders("f0"));
    let before = walk_in_batches(&mut c, &fake_root(), &Control::new(), &mut first, 2, RENEW_EVERY).unwrap();
    assert_eq!((before.files, c.status().unwrap().files), (11, 11));
    let mut tree = folders("f4");
    tree[5].1.last_mut().unwrap().name = units_of(b"renamed.jpg");
    let mut second = fake_listing(FAKE_VOLUME, &on(2, &tree));
    let stats = walk_in_batches(&mut c, &fake_root(), &Control::new(), &mut second, 2, RENEW_EVERY).unwrap();
    assert_eq!((stats.pairing.rebound, stats.pairing.ambiguous, stats.missing), (11, 0, 0));
    assert_eq!((c.status().unwrap().files, c.status().unwrap().missing), (11, 0));
}

// Across roots: a file of another root listed here is a file of this root too, with a link in each (a hard link
// across library folders), and one root's walk leaves the other's link alone. A missing file of another root found here
// moved here while the app was closed: its row and its link move, and no second row is made.
#[test]
fn a_file_of_another_root_gets_a_link_here_and_a_missing_one_moves_here() {
    let mut c = catalog();
    let a = fake_root().child(&Name::from("a"));
    let b = fake_root().child(&Name::from("b"));
    assert!(c.add_root(&at(&a)).unwrap());
    assert!(c.add_root(&at(&b)).unwrap());
    let both = [("a", vec![file("p.jpg", 7, 1), file("q.jpg", 8, 1)]), ("b", vec![file("p.jpg", 7, 1)])];
    assert!(walk(&mut c, &a, &Control::new(), &mut fake_listing(1, &both)).unwrap().complete);
    let linked = walk(&mut c, &b, &Control::new(), &mut fake_listing(1, &both)).unwrap();
    assert_eq!(linked.changed, 1, "b's p.jpg is a new link of a's file");
    assert_eq!(c.status().unwrap().files, 2);
    let links = present_links(&c);
    assert_eq!(links.len(), 3, "{links:?}");
    let p_file = links.iter().find(|l| l.2 == "p.jpg").map(|l| l.1);
    assert_eq!(links.iter().filter(|l| Some(l.1) == p_file).count(), 2, "one file at both p.jpg: {links:?}");
    let again = walk(&mut c, &a, &Control::new(), &mut fake_listing(1, &both)).unwrap();
    assert_eq!((again.changed, again.missing), (0, 0), "a's walk leaves b's link alone");
    assert_eq!(present_links(&c), links);

    // p.jpg and q.jpg leave a, and q.jpg turns up in b: a's walk drops a's name of p.jpg (b holds it) and finds q.jpg
    // missing; b's walk finds q.jpg moved there.
    let moved = [("a", vec![]), ("b", vec![file("p.jpg", 7, 1), file("q.jpg", 8, 1)])];
    let gone = walk(&mut c, &a, &Control::new(), &mut fake_listing(1, &moved)).unwrap();
    assert_eq!((gone.missing, c.status().unwrap().missing), (1, 1));
    let found = walk(&mut c, &b, &Control::new(), &mut fake_listing(1, &moved)).unwrap();
    assert_eq!(found.changed, 1);
    let status = c.status().unwrap();
    assert_eq!((status.files, status.missing), (2, 0), "q.jpg's row moved to b; no second row");
    assert_eq!(present_links(&c).len(), 2, "{:?}", present_links(&c));
}

// A listing that outlasts the lease keeps it: each record renews it once `renew_every` has passed. A minute passes
// before the folder's first record; when its listing is done the lease is fresh, so another walk of the root is
// refused rather than let in on the old lease.
#[test]
fn a_listing_that_outlasts_the_lease_keeps_it() {
    let path = on_disk("scan-long-listing");
    let tree = [("", vec![file("a.jpg", 1, 1), file("b.jpg", 2, 1), file("c.jpg", 3, 1)])];
    let (aging, checking) = (path.clone(), path.clone());
    let mut lister = fake_listing(1, &tree)
        .on_listing("", move || state::age_leases(&open(&aging), pg_catalog::SCAN_LEASE_SECS + 1).unwrap())
        .after_listing("", move || {
            let mut other = open(&checking);
            assert!(other.begin_scan(&at(&fake_root())).is_err(), "the lease was renewed while the folder listed");
        });
    let mut c = open(&path);
    let stats = walk_in_batches(&mut c, &fake_root(), &Control::new(), &mut lister, BATCH, Duration::ZERO).unwrap();
    assert_eq!((stats.files, stats.complete), (3, true));
}

// A walk whose lease another walk took (it expired while this one was listing, and the other walk ran to its end)
// ends with an error at its next renewal, and gives nothing back: the lease is not its own. Nothing of it is left
// behind, and the next walk runs.
#[test]
fn a_walk_whose_lease_was_taken_ends_with_an_error() {
    let path = on_disk("scan-lease-taken");
    let tree = [("", vec![file("a.jpg", 1, 1), file("b.jpg", 2, 1)])];
    let (aging, taking) = (path.clone(), path.clone());
    let mut lister = fake_listing(1, &tree).on_listing("", move || {
        state::age_leases(&open(&aging), pg_catalog::SCAN_LEASE_SECS + 1).unwrap();
        let other = [("", vec![file("z.jpg", 9, 1)])];
        let mut c = open(&taking);
        let done = walk(&mut c, &fake_root(), &Control::new(), &mut fake_listing(1, &other));
        assert!(done.is_ok(), "the other walk takes the expired lease and completes");
    });
    let mut c = open(&path);
    let failed = walk_in_batches(&mut c, &fake_root(), &Control::new(), &mut lister, BATCH, Duration::ZERO);
    // Its own kind (section 5): the job walks the folder again after the busy retry, as it does for a busy lease.
    assert!(matches!(failed, Err(ScanError::LeaseLost { .. })), "{failed:?}");
    let next = walk(&mut open(&path), &fake_root(), &Control::new(), &mut fake_listing(1, &tree)).unwrap();
    assert!(next.complete, "the next walk is not refused");
}

/// The most SQL work one write transaction may do, in ticks of 100 000 virtual-machine steps: twice what the largest
/// batch of `BATCH` new files does (73). A count of work, so it does not move with the machine or its load.
const HOLD_BOUND: u64 = 150;

// A walk of 200 000 files lists no folder while it holds the write lock, and every write transaction of it, the pairing
// and the missing marks included, does at most this much SQL work.
#[test]
fn no_write_transaction_of_a_200_000_file_walk_holds_the_lock_long() {
    let mut c = catalog();
    let mut tree: Vec<(String, Vec<TreeEntry>)> = Vec::with_capacity(2001);
    let folders = 2000u64;
    tree.push((String::new(), (0..folders).map(|f| folder(&format!("f{f:04}"), 1_000_000 + f)).collect()));
    for f in 0..folders {
        let files = (0..100u64).map(|i| file(&format!("{i:03}.jpg"), 1 + f * 100 + i, 1)).collect();
        tree.push((format!("f{f:04}"), files));
    }
    // Every listing asks whether a transaction is open. A catalog in memory has no workers, so the walk's own thread,
    // the one watched, lists every folder.
    let root = fake_root_under(c.rules());
    assert!(c.add_root(&at(&root)).unwrap(), "the root is new to the library, so it is added");
    let mut lister = TreeListing::under(c.rules(), FAKE_VOLUME, &tree);
    // For each listing, whether a write transaction was open when it began.
    let listed: Arc<Mutex<Vec<bool>>> = Arc::default();
    for (rel, _) in &tree {
        let listed = Arc::clone(&listed);
        lister = lister.on_listing(rel, move || listed.lock().unwrap().push(WriteHolds::holding()));
    }
    let holds = WriteHolds::watch();
    let stats = walk(&mut c, &root, &Control::new(), &mut lister).unwrap();
    let held = holds.take();
    assert_eq!((stats.files, stats.complete), (200_000, true));
    let listed = listed.lock().unwrap();
    assert!(listed.len() >= tree.len(), "every folder's listing asked");
    assert!(!listed.contains(&true), "no folder is listed under the write lock");
    assert!(held.len() >= 200_000 / BATCH, "the batches were written in {} transactions", held.len());
    let work: Vec<u64> = held.iter().map(|used| used.expect("the thread has a SQL counter")).collect();
    let longest = work.iter().copied().max().unwrap_or_default();
    assert!(longest <= HOLD_BOUND, "a write transaction did {longest} ticks of SQL work while it held the lock");
}

#[test]
fn an_unreadable_folder_is_in_the_folder_ledger_until_a_walk_reads_it() {
    let path = on_disk("scan-ledger");
    let mut c = open(&path);
    // sub has no listing: unreadable.
    let unreadable = [("", vec![file("a.jpg", 7, 1), folder("sub", 20)])];
    assert!(scan_fake(&mut c, &unreadable, 1).complete);
    let failed = c.failed_folders(10).unwrap();
    let [one] = &failed[..] else { panic!("one failed folder: {}", failed.len()) };
    assert_eq!((one.location.parts().last(), one.failure), (Some(&Name::from("sub")), FolderFailure::Unreadable));
    // Readable again: the next complete walk sweeps it.
    assert!(scan_fake(&mut c, &[("", vec![file("a.jpg", 7, 1), folder("sub", 20)]), ("sub", vec![])], 1).complete);
    assert!(c.failed_folders(10).unwrap().is_empty());
}

/// The walk's pacing with `workers` workers, and batches of 4 entries so the tree crosses them.
fn paced(workers: usize) -> Pacing {
    Pacing {
        batch: 4,
        renew_every: RENEW_EVERY,
        workers,
        frames_ram: FRAMES_RAM,
        inline_entries: INLINE_ENTRIES,
        ahead_entries: AHEAD_ENTRIES,
    }
}

/// A tree with what the walk has to judge: subfolders on the root's device, a reparse folder, a refused mount on
/// another device, a loop back to an ancestor, a file seen twice, and a folder with more files than a batch.
fn judged_tree() -> Vec<(&'static str, Vec<TreeEntry>)> {
    let mut deep: Vec<TreeEntry> = (0..9).map(|i| file(&format!("d{i}.jpg"), 100 + i, 1)).collect();
    deep.push(folder("further", 60));
    vec![
        (
            "",
            vec![
                folder("a", 20),
                folder("b", 21),
                TreeEntry { reparse: true, ..folder("rp", 22) },
                TreeEntry { device: Some(2), ..folder("mnt", 30) },
                file("top.jpg", 3, 1),
            ],
        ),
        ("a", vec![file("a.jpg", 1, 1), folder("back", 20), folder("deep", 23)]),
        ("a/deep", deep),
        ("a/deep/further", vec![file("f.jpg", 200, 1)]),
        ("b", vec![file("b.jpg", 2, 1), file("twin.jpg", 1, 1)]),
    ]
}

/// The walk's stats and the catalog's file count and missing count after one walk of `tree` in a new catalog.
fn walk_of_tree(prefix: &str, tree: &[(&str, Vec<TreeEntry>)], workers: usize) -> (ScanStats, u64, u64) {
    let path = on_disk(prefix);
    let mut c = open(&path);
    let mut lister = fake_listing(1, tree).refusing("mnt");
    let stats = walk_paced(&mut c, &fake_root(), &Control::new(), &mut lister, paced(workers)).unwrap();
    let status = c.status().unwrap();
    (stats, status.files, status.missing)
}

#[test]
fn the_walk_record_names_what_no_step_covers() {
    // The capture collects the span's close with its fields; the step tallies are the span's own totals, which the
    // subscriber writes at close and the capture does not read.
    let ((_, files, _), records) = pg_testkit::capture(|| walk_of_tree("walk-steps", &judged_tree(), 0));
    assert!(files > 0, "the walk saw files");
    let walk = records
        .iter()
        .find(|r| r.kind == pg_testkit::Kind::Close && r.name == "scan.walk")
        .expect("the walk's span closed");
    // The span is made in the walk's module, so its target is that module's path.
    assert_eq!(walk.target, "pg_scan::walk", "{walk:?}");
    let unaccounted = walk.field("unaccounted_ms").and_then(|ms| ms.parse::<f64>().ok());
    assert!(unaccounted.is_some_and(|ms| ms >= 0.0), "{walk:?}");
}

#[test]
fn workers_list_what_the_walk_alone_would() {
    let alone = walk_of_tree("judged-alone", &judged_tree(), 0);
    let with = walk_of_tree("judged-workers", &judged_tree(), 4);
    let (a, af, am) = &alone;
    let (w, wf, wm) = &with;
    assert!(a.complete && w.complete, "both walks complete");
    assert_eq!(
        (a.folders, a.files, a.changed, a.loops, a.skipped_reparse, a.refused_mounts),
        (w.folders, w.files, w.changed, w.loops, w.skipped_reparse, w.refused_mounts),
        "the same judgments"
    );
    assert_eq!((af, am), (wf, wm), "the same rows");
    assert_eq!(a.loops, 1, "the loop back to a is counted once");
    assert_eq!(a.refused_mounts, 1, "the refused mount is counted once");
}

#[test]
fn a_panic_in_a_listing_is_raised_by_the_walk_with_its_payload() {
    let path = on_disk("listing-panics");
    let mut c = open(&path);
    let mut lister = fake_listing(1, &judged_tree()).on_listing("a", || panic!("a listing's own panic"));
    let ctl = Control::new();
    let raised = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        walk_paced(&mut c, &fake_root(), &ctl, &mut lister, paced(4))
    }));
    let payload = raised.expect_err("the walk raises the listing's panic");
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"a listing's own panic"));
}

#[test]
fn a_stop_with_workers_listing_marks_nothing_missing() {
    let mut tree = three_folders();
    let path = on_disk("stop-with-workers");
    let mut c = open(&path);
    let mut first = fake_listing(1, &tree);
    assert!(walk_paced(&mut c, &fake_root(), &Control::new(), &mut first, paced(4)).unwrap().complete);
    // c.jpg is gone; the walk is stopped as it lists b, with the workers listing ahead of it.
    tree[3].1.clear();
    let ctl = Arc::new(Control::new());
    let stopping = ctl.clone();
    let mut lister = fake_listing(1, &tree).on_listing("b", move || stopping.request_stop());
    let stopped = walk_paced(&mut c, &fake_root(), &ctl, &mut lister, paced(4)).unwrap();
    assert!(!stopped.complete);
    assert_eq!(stopped.missing, 0, "a stopped walk marks nothing missing");
    assert_eq!(c.status().unwrap().missing, 0, "c.jpg is not missing after a stopped walk");
}

#[test]
fn eight_workers_judge_an_unreadable_tree_as_the_walk_alone_does() {
    let mut tree = judged_tree();
    // A folder the lister cannot open: the walk finds it, and the workers' listing of it fails too.
    tree[0].1.push(folder("gone", 40));
    let alone = walk_of_tree("unreadable-alone", &tree, 0);
    let eight = walk_of_tree("unreadable-eight", &tree, 8);
    let (a, af, am) = &alone;
    let (w, wf, wm) = &eight;
    assert!(a.complete && w.complete, "both walks complete");
    assert_eq!(
        (a.folders, a.files, a.changed, a.loops, a.skipped_reparse, a.refused_mounts, a.errors),
        (w.folders, w.files, w.changed, w.loops, w.skipped_reparse, w.refused_mounts, w.errors),
        "the same judgments"
    );
    assert_eq!((af, am), (wf, wm), "the same rows");
}

#[test]
fn a_pause_with_workers_listing_holds_no_lock_and_resumes_with_the_same_judgments() {
    let path = on_disk("pause-workers");
    let ctl = Arc::new(Control::new());
    let (listed, at_b) = mpsc::channel();
    let pausing = ctl.clone();
    let mut lister = fake_listing(1, &judged_tree()).refusing("mnt").on_listing("b", move || {
        pausing.set_paused(true);
        listed.send(()).expect("the test waits for the listing");
    });
    let (walk_ctl, walk_path) = (ctl.clone(), path.clone());
    let walking = std::thread::spawn(move || {
        walk_paced(&mut open(&walk_path), &fake_root(), &walk_ctl, &mut lister, paced(4)).map_err(|e| e.to_string())
    });
    at_b.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(another_can_write(&path, Duration::from_secs(2)), "a paused walk held the write lock");
    ctl.set_paused(false);
    let stats = walking.join().unwrap().unwrap();
    let (alone, _, _) = walk_of_tree("pause-alone", &judged_tree(), 0);
    assert!(stats.complete);
    assert_eq!(
        (stats.folders, stats.files, stats.changed, stats.loops, stats.refused_mounts),
        (alone.folders, alone.files, alone.changed, alone.loops, alone.refused_mounts),
        "the same judgments as the walk with no workers"
    );
}

#[test]
fn a_stop_during_a_pause_with_workers_parked_returns_at_once() {
    let path = on_disk("stop-paused-workers");
    let ctl = Arc::new(Control::new());
    let (listed, at_b) = mpsc::channel();
    let pausing = ctl.clone();
    let mut lister = fake_listing(1, &judged_tree()).on_listing("b", move || {
        pausing.set_paused(true);
        listed.send(()).expect("the test waits for the listing");
    });
    let (walk_ctl, walk_path) = (ctl.clone(), path);
    let (done, returned) = mpsc::channel();
    let walker = std::thread::spawn(move || {
        let result = walk_paced(&mut open(&walk_path), &fake_root(), &walk_ctl, &mut lister, paced(4));
        done.send(result.map(|s| s.complete).map_err(|e| e.to_string())).expect("the test waits for the walk's end");
    });
    at_b.recv_timeout(Duration::from_secs(30)).unwrap();
    ctl.request_stop();
    // The pause is never lifted, so any return shows that the stop ended it: the limit is for a walk that hangs, and is
    // far past what a busy machine takes.
    let complete = returned.recv_timeout(Duration::from_secs(60)).expect("the stopped walk returns");
    walker.join().unwrap();
    assert_eq!(complete, Ok(false), "a stopped walk is not complete");
}

#[test]
fn a_full_bound_of_held_listings_still_lets_the_walk_take_its_next_folder() {
    // One folder whose listing alone reaches the bound (AHEAD_ENTRIES held), then a folder the walk takes itself.
    let wide: Vec<TreeEntry> = (0..50_001u64).map(|i| file(&format!("w{i}.jpg"), 1000 + i, 1)).collect();
    let tree: Vec<(&str, Vec<TreeEntry>)> =
        vec![("", vec![folder("wide", 20), folder("b", 21)]), ("wide", wide), ("b", vec![file("b.jpg", 2, 1)])];
    let (stats, files, _) = walk_of_tree("bound-held", &tree, 4);
    assert!(stats.complete);
    assert_eq!((stats.files, files), (50_002, 50_002), "every file of the wide folder and of b");
}

/// With a look-ahead bound far below the tree's listings, the workers' listings of far folders are dropped for nearer
/// ones and listed again once the walk is within reach of them, each folder's at most once: the walk's judgments and rows
/// are still a single-threaded walk's.
#[test]
fn a_small_look_ahead_drops_each_far_listing_at_most_once_and_judges_as_the_walk_alone() {
    // Six siblings, each with six files and four subfolders of three files: far more than a bound of 8 entries.
    let mut tree: Vec<(String, Vec<TreeEntry>)> = Vec::new();
    let mut next_id = 1_000u64;
    let mut id = || {
        next_id += 1;
        next_id
    };
    let mut root = Vec::new();
    for s in 0..6 {
        let sibling = format!("s{s}");
        root.push(folder(&sibling, id()));
        let mut entries: Vec<TreeEntry> = (0..6).map(|f| file(&format!("f{f}.jpg"), id(), 1)).collect();
        for c in 0..4 {
            let child = format!("c{c}");
            entries.push(folder(&child, id()));
            tree.push((format!("{sibling}/{child}"), (0..3).map(|f| file(&format!("g{f}.jpg"), id(), 1)).collect()));
        }
        tree.push((sibling, entries));
    }
    tree.push((String::new(), root));
    let small = |workers| Pacing { ahead_entries: 8, ..paced(workers) };
    let (a, af, am) = walk_with("ahead-alone", &tree, small(0));
    let ((w, wf, wm), records) = pg_testkit::capture_records(|| walk_with("ahead-small", &tree, small(4)));
    assert!(a.complete && w.complete);
    assert_eq!((a.folders, a.files, a.changed), (w.folders, w.files, w.changed), "the same judgments");
    assert_eq!((af, am), (wf, wm), "the same rows");
    assert_eq!((af, am), (6 * 6 + 6 * 4 * 3, 0));
    let dropped = walk_flow(&records, "scan.ahead_dropped");
    assert!(dropped <= 6 + 6 * 4, "{dropped} listings dropped for 30 folders below the root: none twice");
    assert!(!records_mention(&records, "flow imbalance"), "the flows balance");
}

/// A worker's listing offers the subfolders the walk will push as frames a worker may list, the nearest (the last) first,
/// under the keys and paths the walk gives them: not a file, a reparse point, a folder on another device, one skipped by
/// its name, or one on its own path (a loop).
#[test]
fn a_listing_offers_the_nearest_subfolders_the_walk_will_push() {
    use crate::job::Job;
    use crate::listing::DirEntry;
    let job = Job { key: vec![u64::MAX - 4], path: fake_root(), device: Some(1), volume: 1, chain: vec![(1, 20)] };
    let entry = |name: &str, file_id: u64| DirEntry {
        name: Name::from(name),
        ext: Ext::of_name_bytes(name.as_bytes()),
        file_id,
        size: 0,
        mtime: 1,
        reparse: false,
        device: None,
        created: None,
    };
    let entries = vec![
        entry("a", 30),
        entry("x.jpg", 31),
        DirEntry { reparse: true, ..entry("rp", 32) },
        DirEntry { device: Some(2), ..entry("mnt", 33) },
        entry("back", 20),
        entry("$RECYCLE.BIN", 34),
        entry("b", 35),
        entry("c", 36),
    ];
    type Offered = Vec<(Vec<u64>, RulePath, Vec<(u64, u64)>)>;
    let offered = |n| -> Offered {
        crate::walk::children_ahead(PATH_RULES, &job, &entries, n)
            .into_iter()
            .map(|child| (child.key, child.path, child.chain))
            .collect()
    };
    let under = |name: &str| fake_root().child(&Name::from(name));
    assert_eq!(
        offered(2),
        vec![
            (vec![u64::MAX - 4, u64::MAX - 7], under("c"), vec![(1, 20), (1, 36)]),
            (vec![u64::MAX - 4, u64::MAX - 6], under("b"), vec![(1, 20), (1, 35)]),
        ],
        "the two nearest, as the walk keys them"
    );
    let all: Vec<RulePath> = offered(64).into_iter().map(|(_, path, _)| path).collect();
    assert_eq!(
        all,
        vec![under("c"), under("b"), under("a")],
        "the folders the walk pushes for a worker, and no others"
    );
}

/// The flow `name` of the calling test's own walks in `records` (their `scan.walk` spans' end records): its items, 0
/// when it never moved.
fn walk_flow(records: &[serde_json::Value], name: &str) -> u64 {
    pg_testkit::own_records(records)
        .iter()
        .filter(|r| r.get("kind").and_then(serde_json::Value::as_str) == Some("end"))
        .filter(|r| r.get("msg").and_then(serde_json::Value::as_str) == Some("scan.walk"))
        .filter_map(|r| r.get("flows")?.get(name)?.get("items")?.as_u64())
        .sum()
}

/// A deep, narrow tree (`deep`, a chain of 20 folders each with a leaf folder beside the next), listed slowly (each open
/// a disk's seek), under a root whose other folder `s` the walk takes first and is held in (its relist) until a worker
/// has listed the whole deep tree, or for 10 s. Each worker's listing offers its subfolders, so the one worker started
/// lists the tree ahead of the walk, down every level: the walk then takes every deep folder from a worker, waiting for
/// none and listing none itself, and no listing is dropped. Before, a folder's subfolders were offered only when the walk
/// took the folder, so the walk listed (or waited for) each folder it stepped down into.
#[test]
fn the_workers_list_a_deep_tree_ahead_of_the_walk_down_every_level() {
    const DEPTH: usize = 20;
    let mut tree: Vec<(String, Vec<TreeEntry>)> = vec![
        (String::new(), vec![folder("deep", 10), folder("s", 11)]),
        ("s".into(), (0..9).map(|i| file(&format!("s{i}.jpg"), 100 + i, 1)).collect()),
    ];
    let mut deep_folders = vec!["deep".to_string()];
    let mut here = "deep".to_string();
    for level in 0..DEPTH {
        let id = 1_000 + 10 * u64::try_from(level).unwrap();
        let mut entries = vec![file(&format!("x{level}.jpg"), id, 1)];
        if level + 1 < DEPTH {
            entries.push(folder("leaf", id + 1));
            entries.push(folder("next", id + 2));
            let leaf = format!("{here}/leaf");
            tree.push((leaf.clone(), vec![file(&format!("y{level}.jpg"), id + 3, 1)]));
            deep_folders.push(leaf);
        }
        tree.push((here.clone(), entries));
        here = format!("{here}/next");
        if level + 1 < DEPTH {
            deep_folders.push(here.clone());
        }
    }
    let total = u64::try_from(deep_folders.len()).unwrap();
    let by_workers = Arc::new(Counter::new());
    let mut lister = fake_listing(1, &tree).slow_opens(Duration::from_millis(2));
    for rel in &deep_folders {
        let counted = Arc::clone(&by_workers);
        lister = lister.on_listing(rel, move || {
            if std::thread::current().name().is_some_and(|n| n.contains("scan-worker")) {
                counted.add(1);
            }
        });
    }
    // `s` has nine files over the inline bound of eight: its second listing is the walk's relist.
    let s_listings = Arc::new(AtomicU64::new(0));
    let (listings, seen) = (Arc::clone(&s_listings), Arc::clone(&by_workers));
    lister = lister.on_listing("s", move || {
        if listings.fetch_add(1, Ordering::SeqCst) == 1 {
            let bound = Instant::now() + Duration::from_secs(10);
            while seen.get() < total && Instant::now() < bound {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    });
    let pacing = Pacing { inline_entries: 8, ..paced(4) };
    let path = on_disk("deep-ahead");
    let (stats, records) = pg_testkit::capture_records(|| {
        walk_paced(&mut open(&path), &fake_root(), &Control::new(), &mut lister, pacing).unwrap()
    });
    assert!(stats.complete);
    let alone = walk_with("deep-alone", &tree, Pacing { inline_entries: 8, ..paced(0) });
    assert_eq!((stats.folders, stats.files), (alone.0.folders, alone.0.files), "a single-threaded walk's judgments");
    assert_eq!(by_workers.get(), total, "a worker listed every deep folder, once");
    let from_worker = walk_flow(&records, "scan.from_worker");
    let by_walk = walk_flow(&records, "scan.listed_by_walk");
    assert!(from_worker >= total, "the walk took {from_worker} folders from the workers, of {total} deep ones");
    assert!(by_walk <= 2, "the walk listed {by_walk} folders itself: the root, and `s` at most");
    assert_eq!(walk_flow(&records, "scan.ahead_dropped"), 0, "no listing was dropped");
    assert!(!records_mention(&records, "flow imbalance"), "the flows balance");
}

/// The walk's per-entry loop bumps the calling thread's pulse (Stall diagnosis, item 1): the walk runs on this thread
/// here, and each entry it takes is one bump, so the pulse moves by at least the files it took (a file is an entry).
#[test]
fn the_walk_bumps_the_calling_threads_pulse_once_per_entry() {
    let before = pg_span::current().map_or(0, |p| p.loop_progress());
    let (stats, _, _) = walk_of_tree("walk-pulse", &judged_tree(), 0);
    let after = pg_span::current().map_or(0, |p| p.loop_progress());
    assert!(stats.complete && stats.files > 0, "{stats:?}");
    assert!(after >= before + stats.files, "the pulse moved from {before} to {after} for {} files", stats.files);
}

/// A walk's share of the seen count leaves the total when it is dropped, having added what it held.
#[test]
fn a_walks_seen_share_leaves_the_total_when_it_ends() {
    static TOTAL: Gauge = Gauge::new();
    {
        let share = SeenCount::new(&TOTAL);
        share.added();
        share.added();
        assert_eq!(TOTAL.get(), 2);
    }
    assert_eq!(TOTAL.get(), 0, "the share is taken back when the walk ends");
}

/// The walk of `tree` with `pacing`, in a catalog of its own on disk: its stats, and the catalog's file and missing
/// counts.
fn walk_with<S: AsRef<str>>(prefix: &str, tree: &[(S, Vec<TreeEntry>)], pacing: Pacing) -> (ScanStats, u64, u64) {
    let path = on_disk(prefix);
    let mut c = open(&path);
    let mut lister = fake_listing(1, tree);
    let stats = walk_paced(&mut c, &fake_root(), &Control::new(), &mut lister, pacing).unwrap();
    let status = c.status().unwrap();
    (stats, status.files, status.missing)
}

/// Pacing that streams any folder of more than two entries, and spills frames past `frames_ram`.
fn streamed(workers: usize, frames_ram: usize) -> Pacing {
    Pacing { inline_entries: 2, frames_ram, ..paced(workers) }
}

/// A tree whose root (five entries) and `s` (three) are streamed under [`streamed`], `s/u` (two) is inline, and `t`
/// (three) is streamed: ten media files in four folders.
fn streamed_tree() -> Vec<(&'static str, Vec<TreeEntry>)> {
    vec![
        ("", vec![file("a.jpg", 1, 1), file("b.jpg", 2, 1), file("c.jpg", 3, 1), folder("s", 10), folder("t", 11)]),
        ("s", vec![file("d.jpg", 4, 1), file("e.jpg", 5, 1), folder("u", 12)]),
        ("s/u", vec![file("f.jpg", 6, 1), file("g.jpg", 7, 1)]),
        ("t", vec![file("h.jpg", 8, 1), file("i.jpg", 9, 1), file("j.jpg", 13, 1)]),
    ]
}

/// A streamed walk records what the inline walk records: the same files, folders and changes, and the same missing marks.
#[test]
fn a_streamed_walk_records_what_the_inline_walk_records() {
    let inline = walk_with("streamed_inline", &streamed_tree(), paced(1));
    let relisted = walk_with("streamed_relist", &streamed_tree(), streamed(1, FRAMES_RAM));
    assert!(inline.0.complete && relisted.0.complete);
    assert_eq!((inline.1, inline.2), (relisted.1, relisted.2), "the same rows and missing marks");
    assert_eq!(
        (inline.0.files, inline.0.changed, inline.0.folders),
        (relisted.0.files, relisted.0.changed, relisted.0.folders),
        "the same counts"
    );
    assert_eq!((relisted.0.files, relisted.0.folders), (10, 4));
}

/// A rescan of streamed folders with nothing changed writes no row: no change, no missing mark.
#[test]
fn a_no_change_rescan_of_streamed_folders_changes_no_row() {
    let path = on_disk("streamed_rescan");
    let mut c = open(&path);
    let pacing = streamed(1, FRAMES_RAM);
    let first =
        walk_paced(&mut c, &fake_root(), &Control::new(), &mut fake_listing(1, &streamed_tree()), pacing).unwrap();
    let second =
        walk_paced(&mut c, &fake_root(), &Control::new(), &mut fake_listing(1, &streamed_tree()), pacing).unwrap();
    assert_eq!(first.files, 10);
    assert_eq!((second.files, second.changed, second.missing), (10, 0, 0));
}

/// A first listing that fails within the inline bound leaves its folder unreadable: nothing of it is recorded, and nothing
/// below it is walked.
#[test]
fn a_validating_listing_that_fails_leaves_its_folder_unreadable() {
    let mut lister = fake_listing(1, &streamed_tree()).failing_listing("s", 1);
    let path = on_disk("streamed_validate_fails");
    let mut c = open(&path);
    let stats = walk_paced(&mut c, &fake_root(), &Control::new(), &mut lister, streamed(0, FRAMES_RAM)).unwrap();
    assert!(stats.complete, "a failed folder does not stop the walk");
    assert_eq!((stats.errors, stats.files, stats.folders), (1, 6, 2));
}

/// A relist that fails keeps the rows it recorded before it (none here: it fails on opening the listing), records the
/// folder as unreadable, and walks nothing below it. The folder is counted as walked, as the relist began.
#[test]
fn a_relist_that_fails_walks_nothing_below_its_folder() {
    let mut lister = fake_listing(1, &streamed_tree()).failing_listing("s", 2);
    let path = on_disk("streamed_relist_fails");
    let mut c = open(&path);
    let stats = walk_paced(&mut c, &fake_root(), &Control::new(), &mut lister, streamed(0, FRAMES_RAM)).unwrap();
    assert!(stats.complete);
    assert_eq!((stats.errors, stats.files, stats.folders), (1, 6, 3));
}

/// A relist that fails after it pushed its folder's subfolders drops them back to its mark, however many of them (and of
/// the frames under the mark) spilled meanwhile: nothing below the folder is walked, the folder's own file is kept, and
/// the folder pending under the mark is walked, the same at every RAM limit; and the frames' flows balance, the spilled
/// frames dropped unread included.
#[test]
fn a_relist_that_fails_after_its_subfolders_drops_them_whatever_spilled() {
    let mut s: Vec<TreeEntry> = (0..10u64).map(|i| folder(&format!("d{i}"), 200 + i)).collect();
    s.push(file("s.jpg", 300, 1));
    let mut tree: Vec<(String, Vec<TreeEntry>)> = vec![
        (String::new(), vec![folder("a", 10), folder("s", 11), file("r.jpg", 1, 1)]),
        ("a".into(), vec![file("a.jpg", 2, 1)]),
        ("s".into(), s),
    ];
    for i in 0..10u64 {
        tree.push((format!("s/d{i}"), vec![file(&format!("p{i}.jpg"), 400 + i, 1)]));
    }
    for frames_ram in [2, 3, FRAMES_RAM] {
        let mut lister = fake_listing(1, &tree).failing_after("s", 2);
        let path = on_disk(&format!("relist-fails-late-{frames_ram}"));
        let mut c = open(&path);
        let (stats, records) = pg_testkit::capture_records(|| {
            walk_paced(&mut c, &fake_root(), &Control::new(), &mut lister, streamed(0, frames_ram)).unwrap()
        });
        assert!(stats.complete, "frames_ram {frames_ram}");
        assert_eq!(
            (stats.errors, stats.files),
            (1, 3),
            "frames_ram {frames_ram}: r.jpg, s.jpg and a.jpg; nothing below s"
        );
        assert_eq!(c.status().unwrap().files, 3, "frames_ram {frames_ram}");
        assert!(!records_mention(&records, "flow imbalance"), "frames_ram {frames_ram}: the flows balance");
    }
}

/// A folder `big` of six media files under the root, its files' IDs 1 to 6 but the fourth's `fourth`, and a folder
/// `other` of one file (7), which the walk takes first: with two folders offered after the root, a worker starts, and
/// may list `big` before the walk comes to it.
fn big_folder(fourth: u64) -> Vec<(&'static str, Vec<TreeEntry>)> {
    let ids = [1, 2, 3, fourth, 5, 6];
    let files = ids.iter().enumerate().map(|(i, &id)| file(&format!("f{i}.jpg"), id, 1)).collect();
    vec![("", vec![folder("big", 50), folder("other", 51)]), ("big", files), ("other", vec![file("o.jpg", 7, 1)])]
}

/// The walk of `lister`'s tree with `workers` workers and folders of more than two entries streamed, in a catalog of its
/// own: its stats, the catalog's files, and the records it made.
fn walk_streamed(prefix: &str, lister: &mut TreeListing, workers: usize) -> (ScanStats, u64, Vec<serde_json::Value>) {
    let path = on_disk(prefix);
    let mut c = open(&path);
    let (stats, records) = pg_testkit::capture_records(|| {
        walk_paced(&mut c, &fake_root(), &Control::new(), lister, streamed(workers, FRAMES_RAM)).unwrap()
    });
    let files = c.status().unwrap().files;
    (stats, files, records)
}

/// An entry with no file ID past the inline bound (the fourth of six, over a bound of two) is the relist's to meet
/// (3.1.4c, D9): the first listing stops at the third entry, the relist records the three before it and then fails, so
/// the folder ends partly recorded and unreadable (`relist_no_id`), with nothing marked missing; the same whether a worker
/// or the walk listed the folder first.
#[test]
fn an_entry_with_no_file_id_past_the_inline_bound_ends_its_folder_partly_recorded() {
    for workers in [0, 4] {
        let mut lister = fake_listing(1, &big_folder(0));
        let (stats, files, records) = walk_streamed(&format!("no-id-past-bound-{workers}"), &mut lister, workers);
        assert!(stats.complete, "workers {workers}");
        // big's first three files, and other's.
        assert_eq!((stats.errors, stats.files, files, stats.missing), (1, 4, 4, 0), "workers {workers}");
        assert_eq!(unreadable_reasons(&records), ["relist_no_id"], "workers {workers}: the relist's failure");
        assert!(!records_mention(&records, "flow imbalance"), "workers {workers}: the flows balance");
    }
}

/// A listing that fails part-way past the inline bound (after four of six entries, over a bound of two) is the relist's
/// to meet: the first listing stops before the failure, and the relist records the four entries before it, then records
/// the folder unreadable (`relist_list`); the same whether a worker or the walk listed the folder first.
#[test]
fn a_listing_that_fails_past_the_inline_bound_ends_its_folder_partly_recorded() {
    for workers in [0, 4] {
        let mut lister = fake_listing(1, &big_folder(4)).failing_after_entries("big", 4);
        let (stats, files, records) = walk_streamed(&format!("fails-past-bound-{workers}"), &mut lister, workers);
        assert!(stats.complete, "workers {workers}");
        // big's first four files, and other's.
        assert_eq!((stats.errors, stats.files, files, stats.missing), (1, 5, 5, 0), "workers {workers}");
        assert_eq!(unreadable_reasons(&records), ["relist_list"], "workers {workers}: the relist's failure");
    }
}

/// A streamed folder's first listing reads one entry past the inline bound, not the whole folder; and a folder whose
/// rows are past the bound (on its rescan) is not listed first at all: only its relist reads it.
#[test]
fn a_streamed_folders_first_listing_reads_one_entry_past_the_inline_bound() {
    let tree =
        vec![("", vec![folder("big", 50)]), ("big", (0..50).map(|i| file(&format!("b{i}.jpg"), 100 + i, 1)).collect())];
    let path = on_disk("first-pass-short");
    let mut c = open(&path);
    let mut first = fake_listing(1, &tree);
    let stats = walk_paced(&mut c, &fake_root(), &Control::new(), &mut first, streamed(0, FRAMES_RAM)).unwrap();
    assert_eq!(stats.files, 50);
    assert_eq!(first.entries_given(), 1 + 3 + 50, "the root's entry, big's first listing to its third, and its relist");
    let mut again = fake_listing(1, &tree);
    let rescan = walk_paced(&mut c, &fake_root(), &Control::new(), &mut again, streamed(0, FRAMES_RAM)).unwrap();
    assert_eq!((rescan.files, rescan.changed), (50, 0));
    assert_eq!(again.entries_given(), 1 + 50, "big's 50 rows stream it: its relist alone lists it");
}

/// Frames past their RAM limit spill and come back in walk order: the same walk, with the limit at two and at the
/// production limit, records the same counts.
#[test]
fn frames_past_their_ram_limit_spill_and_the_walk_is_the_same_whatever_the_limit() {
    let mut tree: Vec<(String, Vec<TreeEntry>)> =
        vec![(String::new(), (0..8).map(|i| folder(&format!("f{i}"), 40 + i)).collect())];
    for i in 0..8u64 {
        tree.push((format!("f{i}"), vec![file(&format!("p{i}.jpg"), 100 + i, 1)]));
    }
    let spilled = walk_with("spill_small", &tree, streamed(1, 2));
    let whole = walk_with("spill_large", &tree, streamed(1, FRAMES_RAM));
    assert!(spilled.0.complete && whole.0.complete);
    assert_eq!((spilled.0.files, spilled.0.folders), (8, 9));
    assert_eq!(
        (spilled.0.files, spilled.0.changed, spilled.0.folders, spilled.1, spilled.2),
        (whole.0.files, whole.0.changed, whole.0.folders, whole.1, whole.2)
    );
}

/// A stop requested while a streamed folder is relisted ends the walk at its next checkpoint, and marks nothing missing.
#[test]
fn a_stop_during_a_relist_marks_nothing_missing() {
    let ctl = Arc::new(Control::new());
    let stop = Arc::clone(&ctl);
    let listings = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = Arc::clone(&listings);
    // The root's first listing validates it, its second is the relist: the stop is asked during the relist.
    let mut lister = fake_listing(1, &streamed_tree()).on_listing("", move || {
        if counted.fetch_add(1, Ordering::SeqCst) == 1 {
            stop.request_stop();
        }
    });
    let path = on_disk("streamed_stop_relist");
    let mut c = open(&path);
    let stats = walk_paced(&mut c, &fake_root(), &ctl, &mut lister, streamed(0, FRAMES_RAM)).unwrap();
    assert!(!stats.complete);
    assert_eq!((stats.missing, stats.files), (0, 3), "the root's three files are recorded, and nothing else");
    // Walked again from the root, the stopped walk ends as the uninterrupted one does: the same rows, nothing missing.
    let resumed = walk_paced(
        &mut c,
        &fake_root(),
        &Control::new(),
        &mut fake_listing(1, &streamed_tree()),
        streamed(0, FRAMES_RAM),
    )
    .unwrap();
    let status = c.status().unwrap();
    assert!(resumed.complete);
    assert_eq!((resumed.files, status.files, status.missing), (10, 10, 0));
}

// The walk's tracing (C2 in `docs/reference/LOGGING.md`): its exclusive steps cover its time, its flows balance, a folder that
// comes back from the spill is listed ahead again (D-1), and a stopped walk's workers break their listings (D-8).

/// A tree whose walk is mostly its steps: eight inline folders of 200 files, and a folder of 20,000 that is streamed under
/// [`coverage_pacing`]. 21,600 files: enough entries that work done per entry outside the steps (what the coverage is
/// there to catch, as the untimed relist was) outweighs the walk's fixed setup, which a few thousand did not.
fn coverage_tree() -> Vec<(String, Vec<TreeEntry>)> {
    let mut root: Vec<TreeEntry> = (0..8u64).map(|f| folder(&format!("f{f}"), 1_000_000 + f)).collect();
    root.push(folder("big", 2_000_000));
    let mut tree = vec![(String::new(), root)];
    for f in 0..8u64 {
        let files = (0..200u64).map(|i| file(&format!("{i:03}.jpg"), 10_000 + f * 1_000 + i, 1)).collect();
        tree.push((format!("f{f}"), files));
    }
    tree.push(("big".to_string(), (0..20_000u64).map(|i| file(&format!("b{i:05}.jpg"), 500_000 + i, 1)).collect()));
    tree
}

/// The coverage walk's pacing: no workers, batches of 1,000 entries, and folders of more than 1,000 entries streamed.
fn coverage_pacing() -> Pacing {
    Pacing {
        batch: 1_000,
        renew_every: RENEW_EVERY,
        workers: 0,
        frames_ram: FRAMES_RAM,
        inline_entries: 1_000,
        ahead_entries: AHEAD_ENTRIES,
    }
}

/// Whether any of the calling test's own `records` (their JSON text; `pg_testkit::own_records`, so another test's walk
/// running meanwhile is not read) holds `text`.
fn records_mention(records: &[serde_json::Value], text: &str) -> bool {
    pg_testkit::own_records(records).iter().any(|r| r.to_string().contains(text))
}

/// The reasons of the unreadable-folder warnings among the calling test's own `records`, in order: a folder's failure is
/// recorded on the walk's thread, the test's.
fn unreadable_reasons(records: &[serde_json::Value]) -> Vec<String> {
    pg_testkit::own_records(records)
        .iter()
        .filter(|r| r.get("kind").and_then(serde_json::Value::as_str) == Some("event"))
        .filter(|r| r.pointer("/fields/class").and_then(serde_json::Value::as_str) == Some("unreadable"))
        .filter_map(|r| r.pointer("/fields/reason").and_then(serde_json::Value::as_str).map(str::to_string))
        .collect()
}

/// The walk's exclusive steps cover its thread's active time, a streamed folder's relist included: what the log can't
/// say of a walk is a small share of it.
#[test]
fn the_walks_exclusive_steps_cover_its_time() {
    let ((stats, files, _), records) =
        pg_testkit::capture_records(|| walk_with("walk-coverage", &coverage_tree(), coverage_pacing()));
    assert!(stats.complete);
    assert_eq!((stats.files, files), (21_600, 21_600));
    assert!(records_mention(&records, "scan.relist"), "the streamed folder's relist is in the records");
    pg_testkit::assert_coverage(&records, "scan.walk", 0.9);
}

/// The walk's flows balance (no `flow imbalance` record) for a tree with everything the walk judges, with workers, and
/// for a streamed walk whose frames spill.
#[test]
fn the_walks_flows_balance() {
    let ((judged, _, _), records) = pg_testkit::capture_records(|| walk_of_tree("walk-flows", &judged_tree(), 4));
    assert!(judged.complete);
    assert!(records_mention(&records, "scan.listed"), "the walk's flows are recorded");
    assert!(!records_mention(&records, "flow imbalance"), "the judged walk's flows balance");

    let mut tree: Vec<(String, Vec<TreeEntry>)> =
        vec![(String::new(), (0..8).map(|i| folder(&format!("f{i}"), 40 + i)).collect())];
    for i in 0..8u64 {
        tree.push((format!("f{i}"), (0..3).map(|j| file(&format!("p{i}-{j}.jpg"), 100 + i * 10 + j, 1)).collect()));
    }
    let ((spilled, _, _), records) =
        pg_testkit::capture_records(|| walk_with("walk-flows-spill", &tree, streamed(1, 4)));
    assert!(spilled.complete);
    assert_eq!(spilled.files, 24);
    assert!(!records_mention(&records, "flow imbalance"), "the streamed, spilled walk's flows balance");
}

/// A folder that comes back from the spill is offered to the workers again (D-1): with four frames in RAM, the root's
/// first four folders spill, and the worker lists some of them as the walk takes the others. The walk's own listing of
/// one of those folders waits (up to 5 s) until a worker has listed another, so the result doesn't depend on which thread
/// the machine runs first: with the frames offered again a worker takes one at once; without, none ever does, and the
/// walk goes on after the bound.
#[test]
fn folders_back_from_the_spill_are_listed_by_the_workers() {
    let mut tree: Vec<(String, Vec<TreeEntry>)> =
        vec![(String::new(), (0..8).map(|i| folder(&format!("f{i}"), 40 + i)).collect())];
    for i in 0..8u64 {
        tree.push((format!("f{i}"), vec![file(&format!("p{i}.jpg"), 100 + i, 1)]));
    }
    let by_worker = Arc::new(Counter::new());
    let mut lister = fake_listing(1, &tree);
    for i in 0..4 {
        let counted = Arc::clone(&by_worker);
        lister = lister.on_listing(&format!("f{i}"), move || {
            if std::thread::current().name().is_some_and(|n| n.contains("scan-worker")) {
                counted.add(1);
                return;
            }
            let bound = Instant::now() + Duration::from_secs(5);
            while counted.get() == 0 && Instant::now() < bound {
                std::thread::sleep(Duration::from_millis(5));
            }
        });
    }
    let pacing = Pacing { frames_ram: 4, ..paced(1) };
    let path = on_disk("spill-relisted");
    let stats = walk_paced(&mut open(&path), &fake_root(), &Control::new(), &mut lister, pacing).unwrap();
    assert!(stats.complete);
    assert_eq!((stats.files, stats.folders), (8, 9));
    assert!(by_worker.get() > 0, "a folder that came back from the spill was listed by a worker");
}

/// A stopped walk's workers break their listings (D-8): the stop is asked as the wide folder's listing begins, and no
/// listing of it, the walk's or a worker's, runs to its end.
#[test]
fn a_stopped_walks_workers_break_their_listings() {
    let wide: Vec<TreeEntry> = (0..3_000u64).map(|i| file(&format!("w{i}.jpg"), 1_000 + i, 1)).collect();
    let tree = vec![
        ("", vec![folder("wide", 20), folder("b", 21), folder("c", 22)]),
        ("wide", wide),
        ("b", vec![file("b.jpg", 2, 1)]),
        ("c", vec![file("c.jpg", 3, 1)]),
    ];
    let ctl = Arc::new(Control::new());
    let stop = Arc::clone(&ctl);
    let ended = Arc::new(Counter::new());
    let ending = Arc::clone(&ended);
    let mut lister =
        fake_listing(1, &tree).on_listing("wide", move || stop.request_stop()).after_listing("wide", move || {
            ending.add(1);
        });
    let path = on_disk("stop-breaks-workers");
    let stats = walk_paced(&mut open(&path), &fake_root(), &ctl, &mut lister, paced(4)).unwrap();
    assert!(!stats.complete, "the walk stopped");
    assert_eq!(ended.get(), 0, "a listing of the wide folder ran to its end after the stop");
}

/// Out of space is typed (3.1, "Out of space"): a full scratch disk is `Space::Scratch`, and other errors are not out of space.
#[test]
fn a_full_scratch_disk_is_typed_as_out_of_space_for_the_scratch() {
    let full =
        Error::Spill(pg_spill::Error::OutOfSpace { owner: pg_spill::owner::Owner::ScanFrames, needed: 1, free: 0 });
    assert_eq!(out_of_space(&full), Some(Space::Scratch));
    assert_eq!(out_of_space(&Error::Spill(pg_spill::Error::StaleMark)), None);
    assert_eq!(out_of_space(&Error::invalid("a walk frame in the spill is corrupt")), None);
}

/// The first scan of a folder of 100,000 files: streamed, and recorded whole. Ignored: a large-N row of the matrix,
/// run by hand.
#[test]
#[ignore = "the matrix's large-N row: a folder of 100,000 files, run by hand"]
fn a_folder_of_100_000_files_is_streamed_and_recorded_whole() {
    let tree =
        vec![(String::new(), (0..100_000u64).map(|i| file(&format!("i{i}.jpg"), 1_000 + i, 1)).collect::<Vec<_>>())];
    let (stats, files, _) = walk_with("streamed_large", &tree, paced(0));
    assert_eq!((stats.files, files), (100_000, 100_000));
}

/// A stop inside a listing of 3,000 entries: the checkpoint every 1,024 entries ends the relist, which keeps the part it
/// recorded, and marks nothing missing. Ignored: run by hand.
#[test]
#[ignore = "a stop inside a relist of 3,000 entries (the checkpoint every 1,024), run by hand"]
fn a_stop_inside_a_relisted_listing_keeps_part_of_the_folder_and_marks_nothing_missing() {
    let tree =
        vec![(String::new(), (0..3_000u64).map(|i| file(&format!("i{i}.jpg"), 1_000 + i, 1)).collect::<Vec<_>>())];
    let ctl = Arc::new(Control::new());
    let stop = Arc::clone(&ctl);
    let listings = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = Arc::clone(&listings);
    let mut lister = fake_listing(1, &tree).on_listing("", move || {
        if counted.fetch_add(1, Ordering::SeqCst) == 1 {
            stop.request_stop();
        }
    });
    let path = on_disk("stop_inside_relist");
    let mut c = open(&path);
    let stats = walk_paced(&mut c, &fake_root(), &ctl, &mut lister, streamed(0, FRAMES_RAM)).unwrap();
    assert!(!stats.complete);
    assert_eq!(stats.missing, 0);
    assert!(stats.files > 0 && stats.files < 3_000, "part of the folder is recorded: {}", stats.files);
}
