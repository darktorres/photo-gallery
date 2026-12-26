use super::entry::FILE_JOINS;
use super::grid::{grid_sql, hidden_sql, total_sql};
use super::tree::FOLDER_COUNTS;
use crate::browse::fixtures::{
    by, folder_of, ids, library, merged_folder, mixed_library, sorted_by_sqlite, spelled, under_both_rules,
};
use crate::fixture;
use crate::fixture::raw;
use crate::queue;
use pg_model::facets::Facets;
use pg_query::{Counted, condition, condition_without, key_sql};
use rusqlite::types::Value;

use super::pieces::{PieceSql, cut_sql};
use super::pool::ListPool;
use super::scope::{SCOPE_FROM, scope};
use crate::Role;
use crate::core::Catalog;
use crate::error::Result;
use pg_model::analysis::{THUMBHASH_MAX, ThumbHash};
use pg_model::bytes::ByteUnits;
use pg_model::date::Day;
use pg_model::detection;
use pg_model::grid::{Borders, Entry, GridSplit, GridTotals};
use pg_model::grid::{GridPart, ListedGrid};
use pg_model::ids::{FileId, FolderId, LinkId};
use pg_model::media::Ext;
use pg_model::media::MediaType;
use pg_model::name::Name;
use pg_model::query::{
    BorderFacet, DateRange, ImportStatus, Query, Range, RatingFilter, Shape, Sort, SortKey, VerdictFilter,
};
use pg_model::rules::{Merged, PathRules};
use pg_model::state::FileState;
use pg_model::tree::{FolderTree, TreeBuilder};
use pg_model::turns::Turns;
use pg_model::verdict::Verdict;
use pg_model::view::{Listing, SavedView};
use pg_platform::drive::Kind;
use pg_testrng::Rng;
use rusqlite::params_from_iter;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A folder given as its Windows path text, merged: the spelling the Windows-only tests use.
fn folder(text: &str) -> Merged {
    merged_folder(PathRules::Windows, text)
}

/// Every file, the rejected ones too: `Query::default()` hides the shared fixture's reject, and the expectations of
/// these tests list the whole library.
fn all_files() -> Query {
    Query { hide_rejected: false, ..Query::default() }
}

/// The sort key of the file `name` in the folder at `folder_text` (a Windows path), as the grid orders by it: its merged
/// folder's key (`mfolders.key`), then its name's key (`path_name_key`); the id breaks a tie.
fn order_key_of(folder_text: &str, name: &str) -> (Vec<u8>, Vec<u8>) {
    let rules = PathRules::Windows;
    (rules.merged_key(&folder(folder_text)), rules.name_key(&Name::from(name)))
}

/// No image gives a longer ThumbHash than `THUMBHASH_MAX`, and some give one that long: every aspect, with alpha
/// and without.
#[test]
fn thumbhashes_fit_inline() {
    let mut longest = [0, 0];
    for k in 1..=100 {
        for (w, h) in [(100, k), (k, 100)] {
            for alpha in [false, true] {
                let rgba: Vec<u8> = (0..w * h)
                    .flat_map(|i| {
                        let (x, y) = (i % w, i / w);
                        let channel = |v: usize| u8::try_from(v).unwrap();
                        let a = if alpha { channel((x * 7 + y * 3) % 256) } else { 255 };
                        [channel(x * 255 / w), channel(y * 255 / h), channel((x ^ y) * 9 % 256), a]
                    })
                    .collect();
                let hash = thumbhash::rgba_to_thumb_hash(w, h, &rgba);
                assert!(hash.len() <= THUMBHASH_MAX, "{w} × {h}, alpha {alpha}: {}", hash.len());
                let kept = ThumbHash::new(&hash).unwrap();
                assert_eq!(kept.as_slice(), &hash[..]);
                longest[usize::from(alpha)] = longest[usize::from(alpha)].max(hash.len());
            }
        }
    }
    assert_eq!(longest, [THUMBHASH_MAX - 1, THUMBHASH_MAX]);
    assert!(ThumbHash::new(&[0; THUMBHASH_MAX + 1]).is_none());
}

#[test]
fn the_cut_is_described_as_shown() {
    // Stored 736 × 1593 with bars of 163 at the top and 131 at the bottom, shown turned a quarter clockwise
    // (orientation 6: upright 1593 × 736): the top bar is on the right.
    let mut e = Entry {
        link: LinkId::new(1),
        id: FileId::new(1),
        mtime: 0,
        content_gen: 1,
        turns_queued: 0,
        volume: 0,
        width: 1593,
        height: 736,
        duration_ms: Entry::NO_DURATION,
        ext: Ext::of("jpg").unwrap(),
        turns: Turns::new(0),
        pending_turns: Turns::NONE,
        rating: None,
        verdict: None,
        fix: false,
        animated: false,
        orientation: pg_model::orientation::Orientation::new(6).unwrap(),
        exif_orientation: pg_model::orientation::Orientation::new(6).unwrap(),
        cut: [0, 163, 0, 131],
        borders: Borders::Found,
    };
    assert_eq!(e.shown_cut(), Some([131, 0, 163, 0]));
    // A quarter turn more, not yet written: upside down from stored, the top bar at the bottom.
    e.pending_turns = Turns::new(1);
    assert_eq!(e.shown_cut(), Some([0, 131, 0, 163]));
    e.borders = Borders::None;
    assert_eq!(e.shown_cut(), None);
}

// Windows-only: the anchor is a drive letter or the UNC root, which POSIX paths do not have.
#[test]
fn merged_folders_drop_the_anchor() {
    let names = |parts: &[&str]| -> Vec<Name> { parts.iter().map(|p| Name::from(*p)).collect() };
    assert_eq!(folder(r"E:\pinterest\a").parts(), &names(&["pinterest", "a"])[..]);
    assert!(folder("D:").is_empty());
    assert_eq!(folder(r"\\server\share\x").parts(), &names(&["server", "share", "x"])[..]);
}

fn a_file_is_shown_turned_by_what_the_catalog_has_not_yet_put_in_its_pixels(rules: PathRules) {
    let c = library(rules);
    raw::set_placeholder(&c, FileId::new(1), &[1]);
    let state = || c.file_state(FileId::new(1)).unwrap().unwrap();
    let turns = || c.placeholder(FileId::new(1)).unwrap().unwrap().shown_turns;
    let size = u64::try_from(raw::file_size(&c, FileId::new(1))).unwrap();
    assert_eq!(
        state(),
        FileState {
            mtime: 3,
            size,
            turns: Turns::new(0),
            pending_turns: Turns::new(0),
            writing: false,
            content_gen: 1
        }
    );
    assert_eq!(c.file_source(FileId::new(1)).unwrap().unwrap().state, state());
    assert_eq!((turns(), c.placeholder(FileId::new(1)).unwrap().unwrap().hash), (Turns::NONE, ThumbHash::new(&[1])));
    // A turn asked for, not yet written.
    assert_eq!(c.queue_rotation(FileId::new(1), Turns::new(3)).unwrap().0, Turns::new(3), "the queued turns now");
    assert_eq!((state().pending_turns, turns()), (Turns::new(3), Turns::new(3)));
    // One kept in the catalog since the analysis, and two more asked for: three queued plus two is one.
    raw::set_rotation(&c, FileId::new(1), Turns::new(1));
    assert_eq!(c.queue_rotation(FileId::new(1), Turns::new(2)).unwrap().0, Turns::new(1), "the queued turns now");
    assert_eq!((state().turns, state().pending_turns, turns()), (Turns::new(1), Turns::new(1), Turns::new(2)));
    // Being written into the file.
    assert!(!state().writing);
    let job = queue::Job {
        file_id: FileId::new(1),
        write: pg_model::write::Write::Rotation(Turns::new(2)),
        temp: None,
        attempts: 0,
    };
    let temp = fixture::location(rules, &spelled(rules, r"D:\p\b.jpg.tmp")).unwrap();
    let record = queue::TempRecord { hash: pg_model::analysis::FileHash([1; 32]), before: (10, 1) };
    assert!(c.record_write_temp(&job, &temp, pg_model::write::Write::Rotation(Turns::new(1)), record).unwrap());
    assert!(state().writing);
    assert_eq!(c.file_state(FileId::new(99)).unwrap(), None);
    assert!(c.placeholder(FileId::new(99)).unwrap().is_none());
}

under_both_rules!(
    a_file_is_shown_turned_by_what_the_catalog_has_not_yet_put_in_its_pixels,
    a_file_is_shown_turned_by_what_the_catalog_has_not_yet_put_in_its_pixels_windows,
    a_file_is_shown_turned_by_what_the_catalog_has_not_yet_put_in_its_pixels_posix
);

fn ratings_and_orders(rules: PathRules) {
    let c = library(rules);
    let all = all_files();
    let ratings =
        |r: &[u8]| Query { ratings: r.iter().map(|&n| RatingFilter::try_from(n).unwrap()).collect(), ..all_files() };
    // Name: both drives' "p" as one folder, by name (Unicode case-insensitive: Ä after b), then "p\sub".
    assert_eq!(ids(&c, "p", true, &all, Sort::default()), [2, 1, 3, 4]);
    assert_eq!(ids(&c, "p", false, &all, Sort::default()), [2, 1, 3]);
    assert_eq!(ids(&c, "p", true, &all, by(SortKey::Name, true)), [4, 3, 1, 2]);
    assert_eq!(ids(&c, "", true, &all, by(SortKey::Size, true)), [4, 1, 3, 2]);
    assert_eq!(ids(&c, "", true, &all, by(SortKey::Modified, true)), [2, 4, 1, 3]);
    assert_eq!(ids(&c, "", true, &ratings(&[0]), by(SortKey::Size, true)), [4, 2]);
    assert_eq!(ids(&c, "", true, &ratings(&[1, 2, 3, 4, 5]), Sort::default()), [1, 3]);
    assert_eq!(ids(&c, "", true, &ratings(&[2]), Sort::default()), [3]);
    assert_eq!(ids(&c, "", true, &ratings(&[0, 2]), Sort::default()), [2, 3, 4]);
    let bmp = c.details(FileId::new(4)).unwrap().unwrap();
    assert!(!bmp.rating_in_file, "BMP keeps its rating in the catalog");
    assert!(c.details(FileId::new(1)).unwrap().unwrap().rating_in_file);
    let found = c.details(FileId::new(2)).unwrap().unwrap();
    assert_eq!(found.location, fixture::location(rules, &spelled(rules, r"E:\p\a.png")).unwrap());
    assert_eq!((found.size, found.rating_in_file), (10, true));
    assert_eq!(found.border_sides, detection::Sides::new());
    assert_eq!(c.details(FileId::new(99)).unwrap(), None);
}

under_both_rules!(ratings_and_orders, ratings_and_orders_windows, ratings_and_orders_posix);

/// The details panel says a rating goes into the file exactly when `set_rating` queues it: not for a video or a file
/// whose analysis failed, and for an image not analyzed yet.
fn the_details_follow_the_write_back_rule(rules: PathRules) {
    let c = mixed_library(rules);
    let in_file = |id: i64| c.details(FileId::new(id)).unwrap().unwrap().rating_in_file;
    assert_eq!([in_file(5), in_file(7), in_file(8)], [false, false, true], "video, analysis failed, not analyzed");
}

under_both_rules!(
    the_details_follow_the_write_back_rule,
    the_details_follow_the_write_back_rule_windows,
    the_details_follow_the_write_back_rule_posix
);

fn folders_in_the_trees_order(rules: PathRules) {
    let c = library(rules);
    // "p-x" sorts before "p\sub" as a whole path ('-' < '\'), but after it in the tree (p's children first).
    crate::fixture::state::add_folder(&c, 4, &spelled(rules, r"D:\p-x")).unwrap();
    fixture::insert(&c, &[fixture::File::new(FileId::new(9), FolderId::new(4), "z.jpg", 1, 1)]).unwrap();
    assert_eq!(ids(&c, "", true, &all_files(), Sort::default()), [2, 1, 3, 4, 9]);
    let tree = c.folder_tree().unwrap();
    let roots: Vec<String> = tree.children(None).map(|n| tree.name(n).display().into_owned()).collect();
    assert_eq!(roots, ["p", "p-x"]);
}

under_both_rules!(folders_in_the_trees_order, folders_in_the_trees_order_windows, folders_in_the_trees_order_posix);

/// A file directly in a drive root is counted: the tree's total is what "All folders" lists, and its root
/// files are what the empty folder lists without subfolders (the "Drive roots" row).
fn the_tree_counts_what_the_grid_lists(rules: PathRules) {
    let c = library(rules);
    crate::fixture::state::add_folder(&c, 5, &spelled(rules, r"D:\")).unwrap();
    fixture::insert(&c, &[fixture::File::new(FileId::new(9), FolderId::new(5), "root.jpg", 1, 1)]).unwrap();
    let tree = c.folder_tree().unwrap();
    let all = ids(&c, "", true, &all_files(), Sort::default());
    let roots = ids(&c, "", false, &all_files(), Sort::default());
    assert_eq!(roots, [9]);
    assert_eq!(tree.total(), i64::try_from(all.len()).unwrap());
    assert_eq!(tree.root_files(), i64::try_from(roots.len()).unwrap());
}

under_both_rules!(
    the_tree_counts_what_the_grid_lists,
    the_tree_counts_what_the_grid_lists_windows,
    the_tree_counts_what_the_grid_lists_posix
);

/// A node as compared: merged path, name, depth, direct and total counts, drives (upper case, by letter), and
/// how many children, in pre-order.
type Flat = (String, String, usize, i64, i64, Vec<u64>, usize);

/// The tree as it was built before (kept as the reference): rows (folder id, path, present files) taken in
/// folder id order, nodes found by their lowercased merged path, children sorted by their name's key.
fn reference_tree(rows: &[(i64, String, i64)]) -> Vec<Flat> {
    struct Node {
        name: String,
        merged_path: String,
        depth: usize,
        children: Vec<usize>,
        direct: i64,
        total: i64,
        drives: String,
    }
    let rules = PathRules::Windows;
    let mut rows = rows.to_vec();
    rows.sort_by_key(|r| r.0);
    let (mut nodes, mut roots) = (Vec::<Node>::new(), Vec::<usize>::new());
    // A node is one folder by its key, which lower-cases each character alone (the rules' key, as the writer stores).
    let mut by_key: std::collections::BTreeMap<Vec<u8>, usize> = Default::default();
    for (_, path, count) in &rows {
        let parsed = rules.parse(path).unwrap();
        // The volume a folder is on, by the test drives' convention (`fixture::location`: a letter's code, any case; a UNC
        // root is the root volume).
        let drive = fixture::location(rules, path).unwrap().volume().to_string();
        let mut parent: Option<usize> = None;
        let mut merged = String::new();
        for (depth, part) in parsed.parts.iter().enumerate() {
            if !merged.is_empty() {
                merged.push('\\');
            }
            merged.push_str(&part.display());
            let id = *by_key.entry(rules.folder_key(&parsed.parts[..=depth])).or_insert_with(|| {
                nodes.push(Node {
                    name: part.display().into_owned(),
                    merged_path: merged.clone(),
                    depth,
                    children: Vec::new(),
                    direct: 0,
                    total: 0,
                    drives: String::new(),
                });
                let id = nodes.len() - 1;
                match parent {
                    Some(p) => nodes[p].children.push(id),
                    None => roots.push(id),
                }
                id
            });
            let node = &mut nodes[id];
            node.total += count;
            if !node.drives.split(' ').any(|d| d == drive) {
                if !node.drives.is_empty() {
                    node.drives.push(' ');
                }
                node.drives.push_str(&drive);
            }
            parent = Some(id);
        }
        if let Some(p) = parent {
            nodes[p].direct += count;
        }
    }
    let names: Vec<Vec<u8>> = nodes.iter().map(|n| rules.folder_key(&[Name::from(n.name.as_str())])).collect();
    roots.sort_by(|&a, &b| names[a].cmp(&names[b]));
    for node in &mut nodes {
        node.children.sort_by(|&a, &b| names[a].cmp(&names[b]));
    }
    fn walk(nodes: &[Node], level: &[usize], out: &mut Vec<Flat>) {
        for &n in level {
            let node = &nodes[n];
            let mut drives: Vec<u64> = node.drives.split(' ').filter_map(|d| d.parse().ok()).collect();
            drives.sort_unstable();
            let (name, path) = (node.name.clone(), node.merged_path.clone());
            out.push((path, name, node.depth, node.direct, node.total, drives, node.children.len()));
            walk(nodes, &node.children, out);
        }
    }
    let mut out = Vec::new();
    walk(&nodes, &roots, &mut out);
    out
}

fn flat(tree: &FolderTree) -> Vec<Flat> {
    (0..tree.len())
        .filter_map(|n| {
            let node = tree.node(n)?;
            let drives = tree.volumes(n).collect();
            let children = tree.children(Some(n)).count();
            let path = tree.rules().display_merged(&tree.merged(n));
            let name = tree.name(n).display().into_owned();
            Some((path, name, pg_model::num::index(node.depth), node.direct, node.total, drives, children))
        })
        .collect()
}

/// Builds a tree of these rows under `rules`, and checks it against its own structure; under Windows rules (whose
/// drives merge) it is checked against the reference too.
fn check_tree(rules: PathRules, rows: &[(i64, String, i64)]) {
    let mut builder = TreeBuilder::with_capacity(rules, rows.len(), 0, 0);
    for (id, path, count) in rows {
        builder.add(*id, &fixture::location(rules, path).unwrap(), *count).unwrap();
    }
    let tree = builder.build();
    if rules == PathRules::Windows {
        assert_eq!(flat(&tree), reference_tree(rows));
    }
    // A drive root's files are in no node, but counted: "All folders" lists every row's files.
    let in_root = |path: &str| rules.parse(path).unwrap().parts.is_empty();
    let root_files: i64 = rows.iter().filter(|(_, path, _)| in_root(path)).map(|r| r.2).sum();
    assert_eq!(tree.root_files(), root_files);
    assert_eq!(tree.total(), rows.iter().map(|r| r.2).sum::<i64>());
    let top: i64 = tree.children(None).map(|n| tree.node(n).unwrap().total).sum();
    assert_eq!(top + root_files, tree.total());
    let mut key = Vec::new();
    for n in 0..tree.len() {
        let merged = tree.merged(n);
        assert_eq!(tree.find(&merged, &mut key), Some(n), "{merged:?}");
        // Upper case finds the folder under Windows rules only: POSIX names are case-sensitive.
        if rules == PathRules::Windows {
            let upper = Merged::from(
                merged
                    .parts()
                    .iter()
                    .map(|p| Name::from(p.display().to_ascii_uppercase().as_str()))
                    .collect::<Vec<_>>(),
            );
            assert_eq!(tree.find(&upper, &mut key), Some(n), "{merged:?}");
        }
        assert_eq!(tree.key(n), rules.merged_key(&merged));
        assert_eq!(tree.multi_volume(n), tree.volumes(n).count() > 1);
        if let Some(p) = tree.parent(n) {
            assert!(p < n && n < tree.subtree_end(p) && tree.children(Some(p)).any(|c| c == n));
        }
    }
    assert_eq!(tree.find(&rules.merge(&rules.parse("no such folder").unwrap()), &mut key), None);
}

// Windows-only: the random paths are drive letters and UNC roots, and the reference is the Windows tree (the
// drives merged).
#[test]
fn the_tree_is_built_as_before() {
    let named = [r"D:\p\Sub", r"E:\P\sub\x", r"E:\p", r"D:\p-x", r"d:\P", r"\\srv\share\a", r"D:\ΑΣ\b", r"E:\ας"];
    let named = named.into_iter().chain([r"D:\a\b", "D:\\a\\b\u{1}c", "D:", r"D:\İ", "E:\\i\u{307}"]);
    // A deeper folder first: its spelling of `p` wins over `E:\P`'s.
    check_tree(
        PathRules::Windows,
        &named
            .enumerate()
            .map(|(i, p)| (i64::try_from(i).unwrap() + 1, p.to_string(), i64::try_from(i).unwrap() + 1))
            .collect::<Vec<_>>(),
    );
    let mut rng = Rng::new(0x5851_F42D_4C95_7F2D);
    for _ in 0..30 {
        // Distinct paths and ids, as `folders` has them.
        let (mut paths, mut ids) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
        let mut rows: Vec<(i64, String, i64)> = Vec::new();
        for _ in 0..rng.next_u64() % 200 {
            let (path, id, count) = (
                random_file(&mut rng).0,
                i64::try_from(rng.next_u64() % 1000).unwrap(),
                1 + i64::try_from(rng.next_u64() % 5).unwrap(),
            );
            if paths.insert(path.clone()) && ids.insert(id) {
                rows.push((id, path, count));
            }
        }
        check_tree(PathRules::Windows, &rows);
    }
    check_tree(PathRules::Windows, &[]);
}

/// On a real catalog (read-only, under the path rules it records):
/// `PG_TEST_CATALOG=… cargo test -p pg-catalog real_tree -- --ignored`.
#[test]
#[ignore = "needs PG_TEST_CATALOG, a real catalog (opened read-only)"]
fn real_tree_is_built_as_before() {
    let path = std::env::var_os(pg_testkit::inputs::TEST_CATALOG).expect(pg_testkit::inputs::TEST_CATALOG);
    let rules = raw::recorded_rules(std::path::Path::new(&path));
    let c = crate::core::Catalog::open(std::path::Path::new(&path), rules, Role::Keeper).unwrap();
    let rows: Vec<(i64, String, i64)> =
        // Each folder spelled as a test path on the test drive of its volume ([`fixture::location`]'s convention, so the
        // reference reads it back): a serial that is a letter's code is that drive, any other the root volume.
        raw::rows_of(&c, FOLDER_COUNTS, [], |r| {
            let (place, serial): (Vec<u8>, i64) = (r.get(1)?, r.get(3)?);
            let drive = u8::try_from(serial).ok().filter(u8::is_ascii_uppercase).map_or('Z', char::from);
            Ok((r.get(0)?, format!("{drive}:\\{}", String::from_utf8_lossy(&place)), r.get(2)?))
        });
    check_tree(rules, &rows);
    let tree = c.folder_tree().unwrap();
    if rules == PathRules::Windows {
        // The catalog's volumes are real serials, which the rows' test drives only stand for: compared without them (the
        // tree built from the rows, `check_tree`, compares them).
        let unvolumed = |flat: Vec<Flat>| -> Vec<Flat> {
            flat.into_iter().map(|f| (f.0, f.1, f.2, f.3, f.4, vec![], f.6)).collect()
        };
        assert_eq!(unvolumed(flat(&tree)), unvolumed(reference_tree(&rows)));
    }
    eprintln!("{} folders, {} nodes, {} files", rows.len(), tree.len(), tree.total());
}

#[test]
fn name_order() {
    use std::cmp::Ordering::*;
    let cmp = |a: &str, b: &str| {
        PathRules::Windows.name_key(&Name::from(a)).cmp(&PathRules::Windows.name_key(&Name::from(b)))
    };
    // By the upcase, unit by unit (NTFS's comparison, Unicode, unlike SQLite's NOCASE); names in two cases are one key,
    // and the grid breaks the tie by the id.
    assert_eq!(cmp("a.jpg", "B.jpg"), Less);
    assert_eq!(cmp("Ä.jpg", "b.jpg"), Greater);
    assert_eq!(cmp("ä.jpg", "Ä.JPG"), Equal);
    assert_eq!(cmp("B.jpg", "b.jpg"), Equal);
    assert_eq!(cmp("img10", "IMG10"), Equal);
    assert_eq!(cmp("ab", "abc"), Less);
    assert_eq!(cmp("same", "same"), Equal);
    // Upcase order puts `[ \ ] ^ _` and the backtick after the letters, where a lower case put them before.
    assert_eq!(cmp("_a", "b"), Greater);
}

/// The reference order: folders by their parts, then names, each by its upcase, one UTF-16 unit at a time through the
/// table (`pg_model::upcase::upcase`, unit by unit here, where the key encodes it as WTF-8). Empty parts are dropped, as
/// the tree did. Two names with one upcase are equal: the grid orders them by id.
fn reference_order(a: (&str, &str), b: (&str, &str)) -> std::cmp::Ordering {
    let parts_of = |p: &str| -> Vec<Vec<u16>> { folder(p).parts().iter().map(upper).collect() };
    parts_of(a.0).cmp(&parts_of(b.0)).then_with(|| upper(&Name::from(a.1)).cmp(&upper(&Name::from(b.1))))
}

/// A name's upcase, unit by unit, as UTF-16 units: the reference the keys are checked against. UTF-16 unit order and
/// the key's WTF-8 byte order agree except for a supplementary character against U+E000..U+FFFF, which the corpus
/// below has neither of together.
fn upper(part: &Name) -> Vec<u16> {
    part.to_wide().into_iter().map(pg_model::upcase::upcase).collect()
}

/// Paths and names made of the pieces where lowercasing and byte order are tricky.
fn random_file(rng: &mut Rng) -> (String, String) {
    const PIECES: &[&str] = &[
        "a", "A", "b", "B", "z", "ä", "Ä", "ß", "İ", "i", "\u{212A}", "k", "K", "Σ", "σ", "ς", "e\u{301}", "é", "-",
        ".", " ", "1", "10", "\u{1}", "\u{2}", "\u{3}", "ΑΣ", "ας", "日本", "😀",
    ];
    let part =
        |rng: &mut Rng| -> String { (0..1 + rng.next_u64() % 3).map(|_| PIECES[rng.below(PIECES.len())]).collect() };
    let drive = ["D:", "E:", "d:", r"\\srv\share"][rng.below(4)];
    let mut folder = drive.to_string();
    for _ in 0..rng.next_u64() % 4 {
        folder.push('\\');
        folder.push_str(&part(rng));
    }
    (folder, part(rng))
}

// Windows-only: the keys fold case unit by unit and leave the drives out, and the cases named are Windows'.
#[test]
fn order_keys_sort_as_the_reference() {
    let mut rng = Rng::new(0x9E37_79B9_7F4A_7C15);
    let files: Vec<(String, String)> = (0..400).map(|_| random_file(&mut rng)).collect();
    for a in &files {
        for b in &files {
            let key = order_key_of(&a.0, &a.1).cmp(&order_key_of(&b.0, &b.1));
            assert_eq!(key, reference_order((&a.0, &a.1), (&b.0, &b.1)), "{a:?} against {b:?}");
        }
    }
    // The cases named.
    let before = |a: (&str, &str), b: (&str, &str)| assert!(order_key_of(a.0, a.1) < order_key_of(b.0, b.1));
    before((r"D:\p", "z.jpg"), (r"D:\p\sub", "a.jpg"));
    before((r"D:\p\sub", "z.jpg"), (r"D:\p-x", "a.jpg"));
    before((r"E:\P", "a.jpg"), (r"D:\p", "b.jpg"));
    before((r"D:\a\b", "z"), ("D:\\a\\b\u{1}c", "a"));
    // σ upcases to Σ, as NTFS folds it: `ΑΣ` and `ασ` are one folder, on any drive. The final ς keeps its own name
    // (Σ lowercases to σ, and NTFS folds only what round-trips): `ας` is another folder.
    assert_eq!(order_key_of(r"D:\ΑΣ", "a"), order_key_of(r"E:\ασ", "a"));
    assert_ne!(order_key_of(r"D:\ΑΣ", "a"), order_key_of(r"E:\ας", "a"));
}

/// Folder keys are made per UTF-16 unit: each part upcased unit by unit through the table (σ is Σ, ς is ς), escaped,
/// then 0x01. The writer stores these keys and the scope reads them, so the two agree. A name's key is its upcase, as
/// WTF-8. Windows-only: the folder key upcases as Windows does (a POSIX key holds the exact bytes).
#[test]
fn folder_keys_are_made_per_unit() {
    let rules = PathRules::Windows;
    let upcased = |part: &Name| -> Vec<u8> { Name::from_wide(&upper(part)).as_bytes().to_vec() };
    let reference = |parts: &[Name]| -> Vec<u8> {
        let mut key = Vec::new();
        for part in parts {
            for b in upcased(part) {
                match b {
                    0x01 => key.extend([0x02, 0x02]),
                    0x02 => key.extend([0x02, 0x03]),
                    _ => key.push(b),
                }
            }
            key.push(0x01);
        }
        key
    };
    let merged = [
        r"Pinterest\ΑΣ\ΣΑ Σ\aΣb",
        r"ΟΔΥΣΣΕΥΣ\Σ",
        "\u{130}stanbul\\\u{212A}elvin\\ẞ",
        "a\u{1}b\\c\u{2}d\\\u{1}",
        r"\\nas\Photos\2024",
        "",
    ];
    let mut rng = Rng::new(0x2545_F491_4F6C_DD1D);
    let random = (0..400).map(|_| random_file(&mut rng).0);
    for text in merged.into_iter().map(String::from).chain(random) {
        let parts = folder(&text).parts().to_vec();
        assert_eq!(rules.folder_key(&parts), reference(&parts), "{text:?}");
    }
    for name in ["a.JPG", "ΑΣ.jpg", "ας.jpg", "\u{130}.png", ""] {
        assert_eq!(rules.name_key(&Name::from(name)), upcased(&Name::from(name)), "{name:?}");
    }
}

/// The order of a name's key (`docs/reference/NAMES.md`), on a real catalog's names (read-only, any layout):
/// `PG_TEST_CATALOG=… cargo test -p pg-catalog real_names -- --ignored --nocapture`.
///
/// - **Order:** the names sorted by the new key (each part's upcase, unit by unit) against the old one (each part
///   lower-cased character by character, then the exact name). Every adjacent pair the two put the other way round is
///   listed, and each must be one the new fold explains: the first characters where the two differ are not both ASCII
///   letters or digits (punctuation between the cases, `[ \ ] ^ _` and the backtick; a non-ASCII letter ordered by its
///   capital; a supplementary character), or the two are one name in two cases (the id breaks that tie now, the exact
///   bytes did before).
/// - **Scopes:** every folder against every scope, recursive and not: the reference match (the parts, each upcased) and
///   the key range agree.
#[test]
#[ignore = "needs PG_TEST_CATALOG, a real catalog (opened read-only)"]
fn real_names_sort_and_scope_as_the_reference() {
    let path = std::env::var_os(pg_testkit::inputs::TEST_CATALOG).expect(pg_testkit::inputs::TEST_CATALOG);
    let rules = raw::recorded_rules(std::path::Path::new(&path));
    // The reference order and scopes below are Windows': case folding, drives merged. A POSIX catalog is checked by the
    // rule-generic tests instead.
    assert_eq!(rules, PathRules::Windows, "the reference order and scopes are Windows'");
    let c = crate::core::Catalog::open(std::path::Path::new(&path), rules, Role::Keeper).unwrap();
    let files: Vec<(String, String)> = raw::rows_of(
        &c,
        "SELECT CAST(fo.path AS TEXT), CAST(l.name AS TEXT) FROM links l JOIN folders fo ON fo.id = l.folder_id",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    );
    // The old key: each part lower-cased character by character, then the name likewise, then its exact bytes.
    let old = |(folder_text, name): &(String, String)| {
        let lower = |s: &str| s.chars().flat_map(char::to_lowercase).collect::<String>();
        let parts: Vec<String> = folder(folder_text).parts().iter().map(|p| lower(&p.display())).collect();
        (parts, lower(name), name.clone())
    };
    let mut by_key = files.clone();
    by_key.sort_by_cached_key(|(folder, name)| order_key_of(folder, name));
    let explained = |a: &str, b: &str| {
        let (la, lb) = (a.to_lowercase(), b.to_lowercase());
        if la == lb {
            return true;
        }
        let first = la.chars().zip(lb.chars()).find(|(x, y)| x != y);
        first.is_none_or(|(x, y)| !(x.is_ascii_alphanumeric() && y.is_ascii_alphanumeric()))
    };
    let mut changed = Vec::new();
    for pair in by_key.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if old(a) > old(b) {
            let (left, right) = if a.0 == b.0 { (&a.1, &b.1) } else { (&a.0, &b.0) };
            assert!(explained(left, right), "an order change the new fold does not explain: {a:?}, {b:?}");
            changed.push((a.clone(), b.clone()));
        }
    }
    for (a, b) in &changed {
        eprintln!("order changed: {a:?} now before {b:?}");
    }
    // The grid's SQL order of every present link is the Rust sort of the keys (`order_key_of`, then the link's id).
    let present: Vec<(i64, Vec<u8>, Vec<u8>)> = raw::rows_of(
        &c,
        "SELECT l.id, fo.path, l.name FROM links l JOIN folders fo ON fo.id = l.folder_id WHERE l.missing = 0",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    );
    let mut by_rust: Vec<(Vec<u8>, Vec<u8>, i64)> = present
        .iter()
        .map(|(id, folder, name)| {
            let parts = rules.parse_bytes(folder).expect("a stored folder parses").parts;
            (rules.folder_key(&parts), rules.name_key(&Name::from_raw(name)), *id)
        })
        .collect();
    by_rust.sort();
    let rust: Vec<i64> = by_rust.into_iter().map(|(_, _, id)| id).collect();
    let all = folder_of(&c, "");
    let sql: Vec<i64> =
        c.list_grid(&all, true, &all_files(), Sort::default()).unwrap().iter().map(|e| e.link.get()).collect();
    assert_eq!(sql, rust, "the SQL order is the Rust sort");
    // Every folder against every scope, recursive and not: the reference match (the parts, each upcased) and the range.
    let folders: Vec<String> = raw::rows_of(&c, "SELECT CAST(path AS TEXT) FROM folders", [], |r| r.get(0));
    let in_range = |scope_text: &str, recursive: bool, folder_text: &str| {
        let (_, values) = scope(c.rules(), &folder_of(&c, scope_text), recursive);
        let key = order_key_of(folder_text, "a").0;
        let blob = |v: &Value| match v {
            Value::Blob(b) => b.clone(),
            _ => panic!("the key is a blob"),
        };
        key >= blob(&values[0]) && values.get(1).is_none_or(|hi| key < blob(hi))
    };
    let upper_parts = |text: &str| -> Vec<Vec<u16>> { folder(text).parts().iter().map(upper).collect() };
    for scope_folder in &folders {
        let merged = upper_parts(scope_folder);
        for folder_text in &folders {
            let m = upper_parts(folder_text);
            for recursive in [false, true] {
                let inside = m == merged || (recursive && (merged.is_empty() || m.starts_with(&merged)));
                assert_eq!(in_range(scope_folder, recursive, folder_text), inside, "{folder_text} in {scope_folder}");
            }
        }
    }
    eprintln!(
        "{} files, {} folders: {} adjacent pairs changed order, all explained",
        files.len(),
        folders.len(),
        changed.len()
    );
}

// Windows-only: the scopes are ranges of Windows keys, and the cases name drives, a UNC root and case folding.
#[test]
fn scopes_are_key_ranges() {
    let inside = |scope_of: (&str, bool), file: (&str, &str)| {
        let (sql, values) = scope(PathRules::Windows, &folder(scope_of.0), scope_of.1);
        // The scope is a range of merged folder keys: the name doesn't enter it.
        let key = order_key_of(file.0, file.1).0;
        let bound = |v: &Value| match v {
            Value::Blob(b) => b.clone(),
            _ => panic!("the bound is a blob"),
        };
        let lo = bound(&values[0]);
        let hi = values.get(1).map(bound);
        assert_eq!(sql.matches('?').count(), values.len());
        key >= lo && hi.is_none_or(|hi| key < hi)
    };
    // Recursive: the folder and below it, on every drive, in any case; not `p-x`.
    assert!(inside(("p", true), (r"D:\p", "a")));
    assert!(inside(("p", true), (r"E:\P\sub", "a")));
    assert!(!inside(("p", true), (r"D:\p-x", "a")));
    assert!(!inside(("p", true), (r"D:\pa", "a")));
    // Not recursive: the folder's own files only.
    assert!(inside(("p", false), (r"D:\p", "a")));
    assert!(!inside(("p", false), (r"D:\p\sub", "a")));
    // The root: everything, or the drives' own files.
    assert!(inside(("", true), (r"D:\p\sub", "a")));
    assert!(inside(("", false), ("D:", "a")));
    assert!(!inside(("", false), (r"D:\p", "a")));
    // A UNC folder, named as the tree names it.
    assert!(inside((r"srv\share\x", false), (r"\\srv\share\x", "a")));
    // A control byte in a folder name is a different folder.
    assert!(!inside((r"a\b", true), ("D:\\a\\b\u{1}c", "a")));
}

/// Sized by the count: an unfiltered list exactly, a filtered or sorted one without much slack.
fn lists_are_made_at_their_size(rules: PathRules) {
    let c = mixed_library(rules);
    let all = c.list_grid(&folder_of(&c, ""), true, &all_files(), Sort::default()).unwrap();
    assert_eq!(all.capacity(), all.len());
    let sorted = c.list_grid(&folder_of(&c, ""), true, &all_files(), by(SortKey::Size, true)).unwrap();
    assert_eq!(sorted.capacity(), sorted.len());
    let one = c
        .list_grid(
            &folder_of(&c, ""),
            true,
            &Query { ratings: vec![RatingFilter::try_from(5).unwrap()], ..Query::default() },
            Sort::default(),
        )
        .unwrap();
    assert!(one.capacity() < all.len() * 3 / 4 || one.capacity() == one.len());
}

under_both_rules!(
    lists_are_made_at_their_size,
    lists_are_made_at_their_size_windows,
    lists_are_made_at_their_size_posix
);

/// `mixed_library(rules)` with more links, so that pieces end inside folders, between them and among links of one name: the
/// same name on both drives, a file at two links, a missing file, and folders before and after the others in name order.
fn library_of_many_places(rules: PathRules) -> Catalog {
    let c = mixed_library(rules);
    for (id, path) in [(10, r"D:\a"), (11, r"D:\p\sub\deep"), (12, r"D:\z")] {
        fixture::state::add_folder(&c, id, &spelled(rules, path)).unwrap();
    }
    let second = if rules == PathRules::Windows { 2 } else { 11 };
    let places = [
        (1, "same.jpg"),
        (second, "same.jpg"),
        (10, "a.jpg"),
        (10, "b.jpg"),
        (11, "b.jpg"),
        (12, "a.jpg"),
        (12, "Z.jpg"),
    ];
    for (id, (folder, name)) in (100..).zip(places) {
        fixture::insert(&c, &[fixture::File::new(FileId::new(id), FolderId::new(folder), name, 7, id)]).unwrap();
    }
    let gone =
        fixture::File { missing: true, ..fixture::File::new(FileId::new(120), FolderId::new(1), "gone.jpg", 7, 1) };
    fixture::insert(&c, &[gone]).unwrap();
    c.set_verdict(FileId::new(102), Some(Verdict::Reject)).unwrap();
    c
}

/// The lists the parts are checked on: every scope, filter and order of [`library_of_many_places`], read whole by one statement,
/// and each size of parts. `read` reads one in parts; each is checked by [`check_parts`].
fn for_every_list_in_parts(
    c: &Catalog,
    rules: PathRules,
    mut read: impl FnMut(&Merged, bool, &Query, Sort, GridSplit) -> Vec<GridPart>,
) -> usize {
    let queries = [
        Query::default(),
        all_files(),
        Query { ratings: vec![RatingFilter::try_from(5).unwrap()], ..Query::default() },
        Query { ratings: vec![RatingFilter::Unrated], ..Query::default() },
        Query { verdicts: vec![VerdictFilter::Is(Verdict::Reject)], ..Query::default() },
    ];
    let sorts = [Sort::default(), by(SortKey::Name, true), by(SortKey::Size, true), by(SortKey::Extension, false)];
    let mut lists = 0;
    for (text, recursive) in [("", true), ("", false), ("p", true), ("p", false), (r"p\sub", true), ("nowhere", true)] {
        let folder = folder_of(c, &text.replace('\\', if rules == PathRules::Windows { "\\" } else { "/" }));
        let links = c.list_grid(&folder, recursive, &all_files(), Sort::default()).unwrap().len();
        for query in &queries {
            for sort in sorts {
                let whole = c.listed_grid(&folder, recursive, query, sort).unwrap();
                for (first, rest) in [(1, 1), (1, 2), (2, 3), (3, 1), (5, 4), (100, 100)] {
                    let at = format!("{text:?} {recursive} {query:?} {sort:?} {first} then {rest}");
                    let parts = read(&folder, recursive, query, sort, GridSplit { first, rest });
                    check_parts(&at, &parts, &whole, links, GridSplit { first, rest }, sort);
                    lists += 1;
                }
            }
        }
    }
    lists
}

/// The parts of a list, as [`a_list_read_in_parts_is_the_whole_list`] states them: `whole` read in parts of `split`'s sizes,
/// from a scope of `links` present links, ordered by `sort`.
fn check_parts(at: &str, parts: &[GridPart], whole: &ListedGrid, links: usize, split: GridSplit, sort: Sort) {
    let GridSplit { first, rest } = split;
    let joined: Vec<Entry> = parts.iter().flat_map(|p| p.entries.clone()).collect();
    assert_eq!(joined, whole.entries, "{at}: the parts, in order, are the list");
    let totals: Vec<_> = parts.iter().filter_map(|p| p.totals).collect();
    assert_eq!(totals, [GridTotals { links, hidden: whole.hidden }], "{at}: the totals, once");
    assert!(links == 0 || parts[0].totals.is_none(), "{at}: the first part waits for no total");
    let (mut before, mut shown) = (0, 0);
    for (i, part) in parts.iter().enumerate() {
        let read = part.examined - before;
        let size = if i == 0 { first } else { rest };
        assert!(read == size || part.examined == links, "{at}: part {i} was read from {read} links");
        // A sorted list's entries start anew, after its last link is read.
        let size = if i == 0 || (sort.key != SortKey::Name && shown == 0) { first } else { rest };
        assert!(part.entries.len() <= size, "{at}: part {i} holds {}", part.entries.len());
        before = part.examined;
        shown += part.entries.len();
    }
    assert_eq!(before, links, "{at}: every link was examined");
    if sort.key != SortKey::Name {
        assert!(parts.iter().all(|p| p.entries.is_empty() || p.examined == links), "{at}: shown too early");
    }
}

/// A list read in parts is the list read whole, by one statement, for every scope, filter, order and size of parts. The links
/// examined rise by each part's size to the scope's present links, whatever the filters leave; the totals come once, and not
/// with the first part that shows something while more is to come; and nothing of a sorted list comes before all is read.
fn a_list_read_in_parts_is_the_whole_list(rules: PathRules) {
    let c = library_of_many_places(rules);
    let lists = for_every_list_in_parts(&c, rules, |folder, recursive, query, sort, split| {
        let mut parts = Vec::new();
        c.listed_grid_parts(folder, recursive, query, sort, split, |part| {
            parts.push(part);
            true
        })
        .unwrap();
        parts
    });
    assert_eq!(lists, 720);
    // A false from `emit` stops the read after the part it came from.
    let mut calls = 0;
    let split = GridSplit { first: 2, rest: 3 };
    c.listed_grid_parts(&folder_of(&c, ""), true, &all_files(), Sort::default(), split, |_| {
        calls += 1;
        false
    })
    .unwrap();
    assert_eq!(calls, 1, "the read stops at once");
}

under_both_rules!(
    a_list_read_in_parts_is_the_whole_list,
    a_list_read_in_parts_is_the_whole_list_windows,
    a_list_read_in_parts_is_the_whole_list_posix
);

/// `c` copied to a file in a test folder, opened by a keeper as the app opens it, which has made the commit the app's
/// preparation makes (`lifecycle::begin_run`, LD23) when `commit`. The folder, the file and the keeper, which stays open as the
/// app's does: its close would empty the log.
fn on_disk(
    c: &Catalog,
    rules: PathRules,
    name: &str,
    commit: bool,
) -> (std::path::PathBuf, std::path::PathBuf, Catalog) {
    let dir = pg_testkit::run_folder("scratch_catalog", name).unwrap();
    let path = dir.join("catalog.sqlite");
    // VACUUM INTO returns no rows: the statement is run to its end, and the file is the result.
    let mut vacuum = c.conn.prepare("VACUUM INTO ?1").unwrap();
    assert!(vacuum.query([path.to_str().unwrap()]).unwrap().next().unwrap().is_none());
    let keeper = Catalog::open(&path, rules, Role::Keeper).unwrap();
    if commit {
        crate::lifecycle::begin_run(&keeper.conn).unwrap();
    }
    (dir, path, keeper)
}

/// `pool`'s parts of a list.
fn pool_parts(
    pool: &mut ListPool,
    folder: &Merged,
    query: &Query,
    sort: Sort,
    split: GridSplit,
) -> Result<Vec<GridPart>> {
    let mut parts = Vec::new();
    pool.listed_grid_parts(folder, true, query, sort, split, |part| {
        parts.push(part);
        true
    })?;
    Ok(parts)
}

/// Through the pool a list is the list one connection reads, in the same parts, on either size of read-ahead.
fn a_list_read_through_the_pool_is_the_list(rules: PathRules) {
    let c = library_of_many_places(rules);
    let (dir, path, keeper) = on_disk(&c, rules, "list-pool", true);
    for drive in [Kind::Solid, Kind::Rotational] {
        let mut pool = ListPool::new(&path, rules, drive);
        let lists = for_every_list_in_parts(&c, rules, |folder, recursive, query, sort, split| {
            let mut parts = Vec::new();
            pool.listed_grid_parts(folder, recursive, query, sort, split, |part| {
                parts.push(part);
                true
            })
            .unwrap();
            assert!(pool.shared(), "read through the pool");
            parts
        });
        assert_eq!(lists, 720);
        let mut calls = 0;
        let split = GridSplit { first: 2, rest: 3 };
        pool.listed_grid_parts(&folder_of(&c, ""), true, &all_files(), Sort::default(), split, |_| {
            calls += 1;
            false
        })
        .unwrap();
        assert_eq!(calls, 1, "a false from `emit` stops the read at once");
        pool.release_memory().unwrap();
    }
    drop(keeper);
    pg_testkit::remove_app_folder(&dir).unwrap();
}

under_both_rules!(
    a_list_read_through_the_pool_is_the_list,
    a_list_read_through_the_pool_is_the_list_windows,
    a_list_read_through_the_pool_is_the_list_posix
);

/// The pool reads one state: files written while the list is read are not in it, whichever connection reads which piece, and
/// the next list has them.
#[test]
fn the_pool_reads_one_state_while_the_keeper_writes() {
    let rules = PathRules::Windows;
    let c = library_of_many_places(rules);
    let (dir, path, keeper) = on_disk(&c, rules, "list-pool-writes", true);
    let all = folder_of(&c, "");
    let before = c.listed_grid(&all, true, &all_files(), Sort::default()).unwrap();
    let mut pool = ListPool::new(&path, rules, Kind::Solid);
    let split = GridSplit { first: 1, rest: 1 };
    let mut written = 0;
    let mut parts = Vec::new();
    pool.listed_grid_parts(&all, true, &all_files(), Sort::default(), split, |part| {
        let id = 200 + written;
        // A fixture's name is static: each of these few is kept for the test's run.
        let name: &'static str = format!("{id}.jpg").leak();
        let file = fixture::File::new(FileId::new(id), FolderId::new(1), name, 7, id);
        fixture::insert(&keeper, &[file]).unwrap();
        written += 1;
        parts.push(part);
        true
    })
    .unwrap();
    assert!(pool.shared(), "read through the pool");
    check_parts("under a writer", &parts, &before, before.entries.len(), split, Sort::default());
    let after = pool_parts(&mut pool, &all, &all_files(), Sort::default(), split).unwrap();
    let listed: usize = after.iter().map(|p| p.entries.len()).sum();
    assert_eq!(listed, before.entries.len() + usize::try_from(written).unwrap(), "the next list has the files written");
    drop(pool);
    drop(keeper);
    pg_testkit::remove_app_folder(&dir).unwrap();
}

/// A piece that fails keeps its place: the parts before it are handed on, then its error, and nothing after it. The next list
/// is read whole.
#[test]
fn a_failure_in_the_pool_keeps_its_place() {
    let rules = PathRules::Windows;
    let c = library_of_many_places(rules);
    let (dir, path, keeper) = on_disk(&c, rules, "list-pool-failure", true);
    let all = folder_of(&c, "");
    let whole = c.listed_grid(&all, true, &all_files(), Sort::default()).unwrap();
    let mut pool = ListPool::new(&path, rules, Kind::Solid);
    let split = GridSplit { first: 1, rest: 1 };
    for at in [0, 1, 3, whole.entries.len() - 1] {
        pool.fail_at = Some(at);
        let mut parts = Vec::new();
        let error = pool
            .listed_grid_parts(&all, true, &all_files(), Sort::default(), split, |part| {
                parts.push(part);
                true
            })
            .unwrap_err();
        assert!(error.to_string().contains("a test's failure"), "{error:#}");
        let joined: Vec<Entry> = parts.iter().flat_map(|p| p.entries.clone()).collect();
        assert_eq!(joined, whole.entries[..at], "piece {at}: the pieces before it, and none after");
    }
    pool.fail_at = None;
    let parts = pool_parts(&mut pool, &all, &all_files(), Sort::default(), split).unwrap();
    check_parts("after the failures", &parts, &whole, whole.entries.len(), split, Sort::default());
    drop(pool);
    drop(keeper);
    pg_testkit::remove_app_folder(&dir).unwrap();
}

/// A cancel stops the list with the interrupt, and the pool reads the next list once it is cleared.
#[test]
fn a_cancel_stops_the_pools_list() {
    let rules = PathRules::Windows;
    let c = library_of_many_places(rules);
    let (dir, path, keeper) = on_disk(&c, rules, "list-pool-cancel", true);
    let all = folder_of(&c, "");
    let whole = c.listed_grid(&all, true, &all_files(), Sort::default()).unwrap();
    let mut pool = ListPool::new(&path, rules, Kind::Solid);
    let cancel = Arc::new(AtomicBool::new(false));
    pool.cancel_when(cancel.clone()).unwrap();
    let split = GridSplit { first: 1, rest: 1 };
    for sort in [Sort::default(), by(SortKey::Size, true)] {
        let mut parts = 0;
        let error = pool
            .listed_grid_parts(&all, true, &all_files(), sort, split, |_| {
                parts += 1;
                cancel.store(true, Ordering::SeqCst);
                true
            })
            .unwrap_err();
        assert!(matches!(error, crate::Error::Interrupted), "{sort:?}: {error:#}");
        assert_eq!(parts, 1, "{sort:?}: nothing is handed on after the cancel");
        cancel.store(false, Ordering::SeqCst);
        let parts = pool_parts(&mut pool, &all, &all_files(), sort, split).unwrap();
        let sorted = c.listed_grid(&all, true, &all_files(), sort).unwrap();
        check_parts("after the cancel", &parts, &sorted, whole.entries.len(), split, sort);
    }
    drop(pool);
    drop(keeper);
    pg_testkit::remove_app_folder(&dir).unwrap();
}

/// A catalog whose log has had no commit since it was opened has no state to share (LD23): the list is read on one connection,
/// and is the same list.
#[test]
fn without_a_commit_in_the_log_the_list_is_read_on_one_connection() {
    let rules = PathRules::Windows;
    let c = library_of_many_places(rules);
    let (dir, path, keeper) = on_disk(&c, rules, "list-pool-no-commit", false);
    let all = folder_of(&c, "");
    let whole = c.listed_grid(&all, true, &Query::default(), Sort::default()).unwrap();
    let links = c.list_grid(&all, true, &all_files(), Sort::default()).unwrap().len();
    let mut pool = ListPool::new(&path, rules, Kind::Solid);
    let split = GridSplit { first: 2, rest: 3 };
    let parts = pool_parts(&mut pool, &all, &Query::default(), Sort::default(), split).unwrap();
    assert!(!pool.shared(), "no state to share");
    check_parts("one connection", &parts, &whole, links, split, Sort::default());
    // Once the keeper has committed, the pool shares its state.
    crate::lifecycle::begin_run(&keeper.conn).unwrap();
    let parts = pool_parts(&mut pool, &all, &Query::default(), Sort::default(), split).unwrap();
    assert!(pool.shared(), "the state is shared after a commit");
    check_parts("the pool", &parts, &whole, links, split, Sort::default());
    drop(pool);
    drop(keeper);
    pg_testkit::remove_app_folder(&dir).unwrap();
}

/// The hidden count R is the rejected links the list leaves out: under the same scope and other filters, a hard-linked
/// file counted at each of its links, and 0 while the hide is off, a verdict filter is set, or no file is rejected.
fn the_hidden_count_is_the_rejects_the_list_leaves_out(rules: PathRules) {
    let c = library(rules);
    let all = folder_of(&c, "");
    let listed = |query: &Query| c.listed_grid(&all, true, query, Sort::default()).unwrap();
    let rejected = |entries: &[Entry]| entries.iter().filter(|e| e.verdict == Some(Verdict::Reject)).count();
    let shown = listed(&all_files());
    let default = listed(&Query::default());
    assert_eq!(default.hidden, rejected(&shown.entries), "the rejects the hide leaves out");
    assert!(default.entries.iter().all(|e| e.verdict != Some(Verdict::Reject)), "no reject is listed");
    assert_eq!(shown.hidden, 0, "no hide, no count");
    let chosen = listed(&Query { verdicts: vec![VerdictFilter::Is(Verdict::Reject)], ..Query::default() });
    assert_eq!((chosen.hidden, chosen.entries.len()), (0, rejected(&shown.entries)), "the reject filter lists them");
    // Another filter narrows the count to the rejects it keeps.
    let unrated =
        |hide_rejected: bool| Query { ratings: vec![RatingFilter::Unrated], hide_rejected, ..Query::default() };
    let narrowed = listed(&unrated(true));
    assert_eq!(narrowed.hidden, rejected(&listed(&unrated(false)).entries), "the other filters narrow the count");
    // A hard link: a second name of the rejected file, in its folder, is a second link the hide leaves out.
    assert_eq!(
        c.conn
            .execute(
                "INSERT INTO links(id, file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                 SELECT 99, file_id, folder_id, mid, CAST('copy.jpg' AS BLOB), ext, size, mtime, missing, changed
                 FROM links WHERE file_id = 3",
                [],
            )
            .unwrap(),
        1
    );
    assert_eq!(listed(&Query::default()).hidden, rejected(&listed(&all_files()).entries), "each link counts");
    // With no reject in the library the count is 0.
    c.set_verdict(FileId::new(3), None).unwrap();
    assert_eq!(listed(&Query::default()).hidden, 0, "no reject, nothing hidden");
}

under_both_rules!(
    the_hidden_count_is_the_rejects_the_list_leaves_out,
    the_hidden_count_is_the_rejects_the_list_leaves_out_windows,
    the_hidden_count_is_the_rejects_the_list_leaves_out_posix
);

/// The tree's counts, a scope's total and its hidden count as they were read before `folders.present` was: from every
/// present link. The oracles of [`the_stored_counts_are_the_links_after_every_write`].
const TREE_FROM_LINKS: &str = "SELECT c.folder_id, fo.path, c.n, v.serial
    FROM (SELECT folder_id, count(*) AS n FROM links WHERE missing = 0 GROUP BY folder_id) c
    JOIN folders fo ON fo.id = c.folder_id JOIN volumes v ON v.id = fo.volume ORDER BY c.folder_id";

/// The tree's rows, each scope's total and its hidden counts are the ones the links give, after each write of a
/// deterministic random sequence: files and links made and deleted (a file at two links among them), links gone missing,
/// back, and moved, verdicts set and cleared, and a folder moved to a free place and onto a folder that is there.
fn the_stored_counts_are_the_links_after_every_write(rules: PathRules) {
    let c = library(rules);
    let place = |windows: &str| spelled(rules, windows);
    let mut rng = Rng::new(0x1F0D_35C1_77AB_9E21);
    let pick = |rng: &mut Rng, from: &[i64]| from[rng.below(from.len())];
    let mut next: i64 = 100;
    let mut seen_hidden = 0;
    for step in 0..150 {
        next += 1;
        let ids = |sql: &str| raw::rows_of(&c, sql, [], |r| r.get::<_, i64>(0));
        let folders = ids("SELECT id FROM folders WHERE parent_id IS NOT NULL ORDER BY id");
        let (links, files) = (ids("SELECT id FROM links ORDER BY id"), ids("SELECT id FROM files ORDER BY id"));
        let folder = pick(&mut rng, &folders);
        let run = |sql: &str, values: &[i64]| {
            // Each statement names one row by its id (or inserts one), so at most one changes.
            assert!(c.conn.execute(sql, params_from_iter(values.iter())).unwrap() <= 1);
        };
        match rng.below(if links.is_empty() { 1 } else { 9 }) {
            0 | 1 => {
                let name = format!("n{next}.jpg").leak();
                fixture::insert(&c, &[fixture::File::new(FileId::new(next), FolderId::new(folder), name, 1, 1)])
                    .unwrap();
            }
            2 => {
                run(
                    "INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                     SELECT file_id, ?2, (SELECT mid FROM folders WHERE id = ?2), CAST('l' || ?1 AS BLOB), ext, size, mtime,
                         0, changed FROM links WHERE id = ?3",
                    &[next, folder, pick(&mut rng, &links)],
                );
            }
            3 => {
                run("UPDATE links SET missing = 1 - missing WHERE id = ?1", &[pick(&mut rng, &links)]);
            }
            4 => {
                run(
                    "UPDATE links SET folder_id = ?2, mid = (SELECT mid FROM folders WHERE id = ?2) WHERE id = ?1",
                    &[pick(&mut rng, &links), folder],
                );
            }
            5 if rng.below(2) == 0 => {
                run("DELETE FROM links WHERE id = ?1", &[pick(&mut rng, &links)]);
            }
            5 => {
                run("DELETE FROM files WHERE id = ?1", &[pick(&mut rng, &files)]);
            }
            6 | 7 => {
                let verdict = i64::try_from(rng.below(4)).unwrap();
                let file = pick(&mut rng, &files);
                run("DELETE FROM verdicts WHERE file_id = ?1", &[file]);
                if verdict > 0 {
                    run("INSERT INTO verdicts(file_id, verdict, updated) VALUES (?1, ?2, 0)", &[file, verdict]);
                }
            }
            _ => {
                // The subfolder moves between two places; every other time a folder with files of its own is at the target.
                let sub = ids("SELECT id FROM folders WHERE name_key = (SELECT name_key FROM folders WHERE id = 3)")[0];
                let here = crate::tree::location_of(&c.conn, rules, sub).unwrap();
                let (p, q) = (place(r"D:\p\sub"), place(r"D:\q\sub"));
                let target = if here == fixture::location(rules, &p).unwrap() { q } else { p };
                if rng.below(2) == 0 {
                    crate::fixture::state::add_folder(&c, next, &target).unwrap();
                    let name = format!("m{next}.jpg").leak();
                    fixture::insert(&c, &[fixture::File::new(FileId::new(next), FolderId::new(next), name, 1, 1)])
                        .unwrap();
                }
                let moved = crate::tree::move_folder(&c.conn, rules, sub, &fixture::location(rules, &target).unwrap());
                assert_eq!(moved.unwrap().0, sub, "the folder keeps its row");
            }
        }
        let tree = |sql: &str| {
            raw::rows_of(&c, sql, [], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?))
            })
        };
        assert_eq!(tree(FOLDER_COUNTS), tree(TREE_FROM_LINKS), "step {step}: the tree");
        for (text, recursive) in [("", true), ("", false), (r"D:\p", true), (r"D:\p", false), (r"D:\q", true)] {
            let folder = if text.is_empty() { folder_of(&c, "") } else { folder_of(&c, &place(text)) };
            let (scope, values) = scope(rules, &folder, recursive);
            let count = |sql: &str, values: Vec<Value>| -> i64 {
                c.conn.query_row(sql, params_from_iter(values), |r| r.get(0)).unwrap()
            };
            let links = format!("SELECT count(*) FROM {SCOPE_FROM} WHERE l.missing = 0 AND {scope}");
            assert_eq!(
                count(&total_sql(&scope), values.clone()),
                count(&links, values.clone()),
                "step {step}: the total of {text:?}, recursive {recursive}"
            );
            for query in [Query::default(), Query { ratings: vec![RatingFilter::Unrated], ..Query::default() }] {
                let hide = condition_without(&query, Some(Counted::Verdicts));
                let bound: Vec<Value> = values.clone().into_iter().chain(hide.params).collect();
                let passed = format!(
                    "SELECT count(*) FROM {SCOPE_FROM} {FILE_JOINS} WHERE l.missing = 0 AND {scope} AND {} AND EXISTS
                     (SELECT 1 FROM verdicts vf WHERE vf.file_id = f.id AND vf.verdict = {})",
                    hide.sql,
                    pg_model::verdict_reject!()
                );
                let hidden = count(&hidden_sql(&scope, &hide.sql), bound.clone());
                assert_eq!(hidden, count(&passed, bound), "step {step}: the hidden of {text:?}, recursive {recursive}");
                seen_hidden = seen_hidden.max(hidden);
            }
        }
    }
    assert!(seen_hidden > 1, "the sequence hides more than one link");
}

under_both_rules!(
    the_stored_counts_are_the_links_after_every_write,
    the_stored_counts_are_the_links_after_every_write_windows,
    the_stored_counts_are_the_links_after_every_write_posix
);

fn lists_read_the_order_index(rules: PathRules) {
    let c = library(rules);
    for (text, recursive) in [("p", true), ("p", false), ("", true)] {
        for sort in [Sort::default(), by(SortKey::Name, true), by(SortKey::Taken, true)] {
            let (scope, values) = scope(c.rules(), &folder_of(&c, text), recursive);
            // Each reads the verdict join by its key: the hide (`v.verdict IS NOT 1`) or a verdict filter's EXISTS.
            for query in [
                Query { ratings: vec![RatingFilter::Unrated], ..Query::default() },
                Query { verdicts: vec![VerdictFilter::Is(Verdict::Pick)], ..Query::default() },
                Query { verdicts: vec![VerdictFilter::Is(Verdict::Reject)], ..Query::default() },
                Query { fix: Some(true), ..Query::default() },
            ] {
                let cond = condition(&query);
                let plan = raw::query_plan(
                    &c,
                    &grid_sql(&scope, &cond.sql, sort),
                    params_from_iter(values.clone().into_iter().chain(cond.params)),
                );
                assert!(plan.contains("USING INDEX links_mn"), "{query:?}: {plan}");
                assert!(plan.contains("SEARCH mf USING COVERING INDEX sqlite_autoindex_mfolders_1"), "{plan}");
                assert!(plan.contains("SEARCH v USING INTEGER PRIMARY KEY") && !plan.contains("SCAN v"), "{plan}");
                assert!(!plan.contains("TEMP B-TREE"), "sorted: {plan}");
                // The pieces of the same list: each a seek of the name index by its bounds, or the folders between.
                let cond = condition(&query);
                let down = sort == by(SortKey::Name, true);
                let pieces = PieceSql::new((&scope, values.clone()), (&cond.sql, cond.params), key_sql(sort), down);
                for (sql, values) in pieces.all() {
                    let plan = raw::query_plan(&c, sql, params_from_iter(values));
                    let seeks = plan.contains("links_mn (mid=? AND missing=? AND <expr>")
                        || sql.contains("mf.key >")
                        || sql.contains("mf.key <");
                    assert!(seeks && plan.contains("USING INDEX links_mn"), "{sql}: {plan}");
                    assert!(!plan.contains("TEMP B-TREE") && !plan.contains("SCAN"), "{sql}: {plan}");
                }
            }
            // The cut reads the two indexes and no table.
            let cut = cut_sql(&scope, sort == by(SortKey::Name, true));
            let plan = raw::query_plan(&c, &cut, params_from_iter(values));
            assert!(plan.contains("SEARCH l USING COVERING INDEX links_mn"), "{plan}");
            assert!(!plan.contains("TEMP B-TREE") && !plan.contains("SCAN"), "{plan}");
        }
        // The list's size, from the scope's folders: no link is read.
        let (scope, values) = scope(c.rules(), &folder_of(&c, text), recursive);
        let plan = raw::query_plan(&c, &total_sql(&scope), params_from_iter(values.clone()));
        assert!(plan.contains("SEARCH fo USING INDEX folders_mid") && !plan.contains("links"), "{plan}");
        // The hidden count, from the rejected files: neither the scope's links nor its files are passed.
        let hide = condition_without(&Query::default(), Some(Counted::Verdicts));
        let plan = raw::query_plan(
            &c,
            &hidden_sql(&scope, &hide.sql),
            params_from_iter(values.into_iter().chain(hide.params)),
        );
        assert!(plan.contains("SCAN vf USING COVERING INDEX verdicts_rejected"), "{plan}");
        assert!(plan.contains("SEARCH l USING INDEX links_file") && !plan.contains("SCAN l"), "{plan}");
    }
    // The tree's counts: one pass over the folders, and no link.
    let plan = raw::query_plan(&c, FOLDER_COUNTS, []);
    assert!(plan.contains("SCAN fo") && !plan.contains("SCAN v"), "{plan}");
    assert!(!plan.contains("links") && !plan.contains("TEMP B-TREE"), "{plan}");
}

under_both_rules!(lists_read_the_order_index, lists_read_the_order_index_windows, lists_read_the_order_index_posix);

/// The Duplicates filter's hash probes are lookups of `hash_runs` by its key (kind, hash), in both directions of the
/// filter: a run is found by the primary key of the table, which is clustered (`WITHOUT ROWID`).
fn the_duplicates_filter_probes_hash_runs_by_its_key(rules: PathRules) {
    let c = library(rules);
    for wanted in [true, false] {
        let (scope, values) = scope(c.rules(), &folder_of(&c, ""), true);
        let duplicates = condition(&Query { duplicates: Some(wanted), ..Query::default() });
        let plan = raw::query_plan(
            &c,
            &grid_sql(&scope, &duplicates.sql, Sort::default()),
            params_from_iter(values.into_iter().chain(duplicates.params)),
        );
        assert!(plan.matches("(kind=? AND hash=?)").count() >= 2, "{wanted}: a run probe per hash kind: {plan}");
        assert!(!plan.contains("SCAN hr"), "{wanted}: {plan}");
    }
}

under_both_rules!(
    the_duplicates_filter_probes_hash_runs_by_its_key,
    the_duplicates_filter_probes_hash_runs_by_its_key_windows,
    the_duplicates_filter_probes_hash_runs_by_its_key_posix
);

/// Today's Duplicates filter, the EXISTS forms over `analysis` (the hashes, a partner without an error and present) and
/// over the pairs. The oracle: `hash_runs` must give the same answer for every file, present or not.
const DUPLICATES_EXISTS_REFERENCE: &str = concat!(
    "(EXISTS (SELECT 1 FROM analysis d JOIN files df ON df.id = d.file_id
        WHERE d.file_id != f.id AND d.error IS NULL AND df.missing = 0 AND d.file_hash = a.file_hash)
      OR EXISTS (SELECT 1 FROM analysis d JOIN files df ON df.id = d.file_id
        WHERE d.file_id != f.id AND d.error IS NULL AND df.missing = 0 AND d.pixel_hash = a.pixel_hash)
      OR EXISTS (SELECT 1 FROM pdq_pairs p JOIN files o ON o.id = p.b
        WHERE p.a = f.id AND p.distance <= ",
    pg_model::group_distance!(),
    " AND o.missing = 0)
      OR EXISTS (SELECT 1 FROM pdq_pairs p JOIN files o ON o.id = p.a
        WHERE p.b = f.id AND p.distance <= ",
    pg_model::group_distance!(),
    " AND o.missing = 0))"
);

/// The Duplicates filter equals its EXISTS reference on every file, through the cases the `hash_runs` probe has to get
/// right: duplicates by file hash and by pixel hash, a missing twin, a present file with a missing twin, cascade deletes
/// of present and of missing files with twins, a hash with three members, a failed analysis and no analysis.
fn the_duplicates_filter_equals_the_exists_reference(rules: PathRules) {
    let c = library(rules);
    let file = |id: i64, name: &'static str, missing: bool| fixture::File {
        missing,
        ..fixture::File::new(FileId::new(id), FolderId::new(1), name, 1, 1)
    };
    fixture::insert(
        &c,
        &[
            file(5, "t5.jpg", false),
            file(6, "t6.jpg", false),
            file(7, "t7.jpg", false),
            file(8, "t8.jpg", true),
            file(9, "t9.jpg", false),
            file(10, "t10.jpg", false),
            file(11, "t11.jpg", false),
            file(12, "t12.jpg", false),
            file(13, "t13.jpg", false),
            file(14, "t14.jpg", true),
            file(15, "t15.jpg", true),
            file(16, "t16.jpg", false),
            file(17, "t17.jpg", false),
            file(18, "t18.jpg", false),
            file(19, "t19.jpg", true),
        ],
    )
    .unwrap();
    for id in [5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 18, 19] {
        raw::insert_analysis(&c, &raw::AnalysisRow::image(id, 1, 1));
    }
    raw::insert_analysis(&c, &raw::AnalysisRow { error: Some("bad"), ..raw::AnalysisRow::image(16, 1, 1) });
    // The hashes are set after the analyses are made, as the Hashes pass sets them: each set is a hash moving onto a row.
    raw::set_file_hash(&c, &[5, 6], &[0xA]);
    raw::set_file_hash(&c, &[7, 8], &[0xB]);
    raw::set_file_hash(&c, &[11, 12, 13], &[0xC]);
    raw::set_file_hash(&c, &[14, 15], &[0xD]);
    raw::set_pixel_hash(&c, &[9, 10], &[0x1]);
    raw::set_pixel_hash(&c, &[18, 19], &[0x2]);

    // Both forms, for every file (missing ones too), as one statement: the filter's text and the reference's.
    let check = |c: &crate::Catalog, step: &str| -> Vec<i64> {
        let filter = condition(&Query { duplicates: Some(true), ..Query::default() }).sql;
        let sql = format!(
            "SELECT f.id, {filter}, {DUPLICATES_EXISTS_REFERENCE}
             FROM files f LEFT JOIN analysis a ON a.file_id = f.id AND a.error IS NULL
             LEFT JOIN verdicts v ON v.file_id = f.id ORDER BY f.id"
        );
        let mut stmt = c.conn.prepare(&sql).unwrap();
        let rows: Vec<(i64, bool, bool)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let mut duplicates = Vec::new();
        for (id, by_runs, by_exists) in rows {
            assert_eq!(by_runs, by_exists, "{step}: file {id}");
            if by_runs {
                duplicates.push(id);
            }
        }
        duplicates
    };
    assert_eq!(check(&c, "the fixture"), [5, 6, 8, 9, 10, 11, 12, 13, 19]);
    let mut listed = ids(&c, "", true, &Query { duplicates: Some(true), ..Query::default() }, Sort::default());
    listed.sort_unstable();
    assert_eq!(listed, [5, 6, 9, 10, 11, 12, 13], "the lists show the present ones");

    raw::set_missing(&c, FileId::new(6));
    assert_eq!(check(&c, "a present file's twin goes missing"), [6, 8, 9, 10, 11, 12, 13, 19]);
    assert_eq!(c.conn.execute("DELETE FROM files WHERE id = 5", []).unwrap(), 1);
    assert_eq!(check(&c, "a present file with a missing twin is deleted"), [8, 9, 10, 11, 12, 13, 19]);
    assert_eq!(c.conn.execute("DELETE FROM files WHERE id = 8", []).unwrap(), 1);
    assert_eq!(check(&c, "a missing file with a present twin is deleted"), [9, 10, 11, 12, 13, 19]);
    assert_eq!(c.conn.execute("DELETE FROM files WHERE id = 12", []).unwrap(), 1);
    assert_eq!(check(&c, "one of three is deleted"), [9, 10, 11, 13, 19]);
    assert_eq!(c.conn.execute("UPDATE analysis SET file_hash = NULL WHERE file_id = 13", []).unwrap(), 1);
    assert_eq!(check(&c, "a hash taken off an analysis"), [9, 10, 19]);
    raw::set_missing(&c, FileId::new(18));
    assert_eq!(check(&c, "both pixel twins missing"), [9, 10]);
    assert!(c.conn.execute("UPDATE links SET missing = 0 WHERE file_id = 19", []).unwrap() > 0);
    assert_eq!(check(&c, "a missing twin comes back"), [9, 10, 18]);
    raw::set_missing(&c, FileId::new(10));
    assert_eq!(check(&c, "a present twin goes missing"), [10, 18]);
}

under_both_rules!(
    the_duplicates_filter_equals_the_exists_reference,
    the_duplicates_filter_equals_the_exists_reference_windows,
    the_duplicates_filter_equals_the_exists_reference_posix
);

fn facets_filter(rules: PathRules) {
    let c = mixed_library(rules);
    let q = |f: &dyn Fn(&mut Query)| {
        let mut q = all_files();
        f(&mut q);
        ids(&c, "", true, &q, Sort::default())
    };
    // `sub`'s two files: `c.bmp` (4) and `Clip.MP4` (5). Windows orders names by their upcase (`C.BMP`, `CLIP.MP4`),
    // POSIX by their bytes (`C` before `c`).
    let sub: &[i64] = if rules == PathRules::Windows { &[4, 5] } else { &[5, 4] };
    let with_sub = |head: &[i64]| -> Vec<i64> { head.iter().chain(sub).copied().collect() };
    assert_eq!(q(&|_| {}), with_sub(&[2, 6, 1, 7, 8, 3]));
    assert_eq!(q(&|q| q.types = vec![MediaType::Video]), [5]);
    assert_eq!(q(&|q| q.types = vec![MediaType::Animated, MediaType::Video]), [6, 5]);
    assert_eq!(q(&|q| q.types = vec![MediaType::Image]), [2, 1, 7, 8, 3, 4]);
    assert_eq!(q(&|q| q.exts = vec!["JPG".into()]), [1, 7, 3]);
    assert_eq!(q(&|q| q.shapes = vec![Shape::Square]), [6]);
    assert_eq!(q(&|q| q.shapes = vec![Shape::Landscape]), with_sub(&[2, 1, 3]));
    assert!(q(&|q| q.shapes = vec![Shape::Portrait]).is_empty());
    assert_eq!(q(&|q| q.megapixels.min = Some(5e-6)), with_sub(&[2, 6, 1, 3]));
    assert_eq!(q(&|q| q.megapixels.max = Some(1e-5)), [6]);
    assert_eq!(q(&|q| q.size_mb = Range { min: Some(20.0 / f64::MIB), max: Some(40.0 / f64::MIB) }), [1, 3, 4]);
    assert_eq!(q(&|q| q.duration_s.min = Some(10.0)), [5]);
    assert_eq!(q(&|q| q.duplicates = Some(true)), [2, 1, 3, 4]);
    assert_eq!(q(&|q| q.duplicates = Some(false)), [6, 5]);
    assert_eq!(q(&|q| q.status = vec![ImportStatus::Failed]), [7]);
    assert_eq!(q(&|q| q.status = vec![ImportStatus::Pending]), [8]);
    assert_eq!(q(&|q| q.status = vec![ImportStatus::Imported]), with_sub(&[2, 6, 1, 3]));
    let day = |from: &str, to: &str| DateRange { from: Day::parse(from), to: Day::parse(to) };
    assert_eq!(q(&|q| q.taken = day("2024-05-01", "2024-05-01")), [1]);
    assert!(q(&|q| q.taken.from = Day::parse("2024-05-02")).is_empty());
    // A malformed date doesn't filter.
    assert_eq!(q(&|q| q.taken.from = Day::parse("2024-13-45")).len(), 8);
    // The test files' mtimes are FILETIMEs a few hundred ns after 1601.
    assert_eq!(q(&|q| q.modified = day("1600-12-30", "1601-01-02")).len(), 8);
    assert!(q(&|q| q.modified.from = Day::parse("2000-01-01")).is_empty());
    assert_eq!(q(&|q| q.name = "ä".into()), [3]);
    assert_eq!(q(&|q| q.name = "clip".into()), [5]);
    // Facets combine with AND.
    assert_eq!(
        q(&|q| {
            q.exts = vec!["jpg".into()];
            q.duplicates = Some(true)
        }),
        [1, 3]
    );
}

under_both_rules!(facets_filter, facets_filter_windows, facets_filter_posix);

/// "No duplicates" lists nothing while a present, non-pending file owes its pairs (the pairing pass has yet to pair it,
/// so no file is known to have none), and lists the same again once nothing is owed: it waits exactly while the pass has
/// work (`Catalog::has_owed_pairs`).
fn no_duplicates_waits_for_the_pairing_pass(rules: PathRules) {
    let c = mixed_library(rules);
    let no_duplicates =
        |c: &crate::Catalog| ids(c, "", true, &Query { duplicates: Some(false), ..Query::default() }, Sort::default());
    let waits = |c: &crate::Catalog| {
        let waits = no_duplicates(c).is_empty();
        assert_eq!(waits, c.has_owed_pairs().unwrap(), "the list waits while the pass has work");
        waits
    };
    assert_eq!(no_duplicates(&c), [6, 5]);
    assert!(!waits(&c));
    assert_eq!(c.conn.execute("INSERT INTO pairs_owed(file_id) VALUES (2)", []).unwrap(), 1);
    assert!(waits(&c));
    // Owed by a missing file, or a pending one: the pass can't pair it yet, so it does not hold the list back.
    assert!(c.conn.execute("UPDATE links SET missing = 1 WHERE file_id = 2", []).unwrap() > 0);
    assert!(!waits(&c));
    assert!(c.conn.execute("UPDATE links SET missing = 0 WHERE file_id = 2", []).unwrap() > 0);
    assert_eq!(c.mark_pending(&[pg_model::ids::FileId::new(2)]).unwrap(), 1);
    assert!(!waits(&c));
    assert_eq!(c.conn.execute("UPDATE files SET pending = 0 WHERE id = 2", []).unwrap(), 1);
    assert!(waits(&c));
    assert_eq!(c.conn.execute("DELETE FROM pairs_owed WHERE file_id = 2", []).unwrap(), 1);
    assert_eq!(no_duplicates(&c), [6, 5]);
}

under_both_rules!(
    no_duplicates_waits_for_the_pairing_pass,
    no_duplicates_waits_for_the_pairing_pass_windows,
    no_duplicates_waits_for_the_pairing_pass_posix
);

/// A picture whose duplicate hashes are owed (`hashes_owed`, stored while duplicates detection was off) is not "not a
/// duplicate": it is not hashed yet, and no picture is known to be unique while any is owed (the pairs' rule: the list
/// waits for the Hashes pass, and is listed once the hashes are made).
fn owed_hashes_are_not_listed_as_not_duplicates(rules: PathRules) {
    let c = mixed_library(rules);
    let no_duplicates =
        |c: &crate::Catalog| ids(c, "", true, &Query { duplicates: Some(false), ..Query::default() }, Sort::default());
    assert_eq!(no_duplicates(&c), [6, 5]);
    assert_eq!(c.conn.execute("INSERT INTO hashes_owed(file_id) VALUES (5)", []).unwrap(), 1);
    assert!(no_duplicates(&c).is_empty(), "an owed picture is not known to be unique, so none is");
    assert_eq!(c.conn.execute("DELETE FROM hashes_owed WHERE file_id = 5", []).unwrap(), 1);
    assert_eq!(no_duplicates(&c), [6, 5]);
}

under_both_rules!(
    owed_hashes_are_not_listed_as_not_duplicates,
    owed_hashes_are_not_listed_as_not_duplicates_windows,
    owed_hashes_are_not_listed_as_not_duplicates_posix
);

fn sorts_put_missing_values_last(rules: PathRules) {
    let c = mixed_library(rules);
    let all = all_files();
    assert_eq!(ids(&c, "", true, &all, by(SortKey::Megapixels, true)), [5, 2, 1, 3, 4, 6, 7, 8]);
    assert_eq!(ids(&c, "", true, &all, by(SortKey::Megapixels, false)), [6, 2, 1, 3, 4, 5, 7, 8]);
    assert_eq!(ids(&c, "", true, &all, by(SortKey::Duration, true)), [5, 2, 6, 1, 7, 8, 3, 4]);
    assert_eq!(ids(&c, "", true, &all, by(SortKey::Taken, true))[0], 1);
}

under_both_rules!(
    sorts_put_missing_values_last,
    sorts_put_missing_values_last_windows,
    sorts_put_missing_values_last_posix
);

fn grid_lists_sort_as_sqlite_did(rules: PathRules) {
    use strum::IntoEnumIterator;
    let c = mixed_library(rules);
    // Ties: four 4×3 images, and no taken date or duration on most.
    for key in SortKey::iter() {
        for descending in [false, true] {
            let sort = by(key, descending);
            assert_eq!(ids(&c, "", true, &all_files(), sort), sorted_by_sqlite(&c, sort), "{sort:?}");
        }
    }
    // Each entry as read alone.
    for e in c.list_grid(&folder_of(&c, ""), true, &all_files(), Sort::default()).unwrap() {
        assert_eq!(c.grid_entry(e.link).unwrap(), Some(e));
    }
    let entries = c.list_grid(&folder_of(&c, ""), true, &all_files(), Sort::default()).unwrap();
    let get = |id: i64| *entries.iter().find(|e| e.id == FileId::new(id)).unwrap();
    let (clip, gif, broken) = (get(5), get(6), get(7));
    assert_eq!((clip.media_type(), clip.duration_ms(), clip.ext.key()), (MediaType::Video, Some(12000), "mp4"));
    assert_eq!((gif.media_type(), gif.duration_ms(), gif.ext.key()), (MediaType::Animated, None, "gif"));
    // Not imported (its analysis failed): no size yet, square.
    assert_eq!((broken.shown_size(), broken.aspect()), ((0, 0), 1.0));
    assert_eq!(c.grid_entry(LinkId::new(99)).unwrap(), None);
}

/// The entries read the verdict and the fix mark the catalog holds (the library's: 1 a pick marked, 2 none, 3 a reject,
/// 4 a maybe marked). A number in `verdicts` that is no verdict (7 here, written past the CHECK) reads as none, and the
/// list is still read whole.
fn entries_read_the_verdict_and_the_fix_mark(rules: PathRules) {
    let c = library(rules);
    c.conn
        .execute_batch(
            "PRAGMA ignore_check_constraints = ON;
             INSERT INTO verdicts(file_id, verdict, updated) VALUES (2, 7, 0);",
        )
        .unwrap();
    let entries = c.list_grid(&folder_of(&c, ""), true, &all_files(), Sort::default()).unwrap();
    let get = |id: i64| *entries.iter().find(|e| e.id == FileId::new(id)).unwrap();
    assert_eq!((get(1).verdict, get(1).fix), (Some(Verdict::Pick), true));
    assert_eq!((get(2).verdict, get(2).fix), (None, false), "a number that is no verdict reads as none");
    assert_eq!((get(3).verdict, get(3).fix), (Some(Verdict::Reject), false));
    assert_eq!((get(4).verdict, get(4).fix), (Some(Verdict::Maybe), true));
    for e in &entries {
        assert_eq!(c.grid_entry(e.link).unwrap(), Some(*e));
    }
}

under_both_rules!(
    entries_read_the_verdict_and_the_fix_mark,
    entries_read_the_verdict_and_the_fix_mark_windows,
    entries_read_the_verdict_and_the_fix_mark_posix
);

/// Each entry's volume is its library folder's (`folders.volume`), by every read: the list, one entry, and a file's entries.
/// On Windows the library's second file is on `E:` (folder 2), so its volume is another drive's.
fn an_entrys_volume_is_its_folders(rules: PathRules) {
    let c = library(rules);
    let folder_volume = |link: LinkId| -> i64 {
        c.conn
            .query_row(
                "SELECT fo.volume FROM links l JOIN folders fo ON fo.id = l.folder_id WHERE l.id = ?1",
                [link.get()],
                |r| r.get(0),
            )
            .unwrap()
    };
    let entries = c.list_grid(&folder_of(&c, ""), true, &all_files(), Sort::default()).unwrap();
    assert!(!entries.is_empty());
    for e in &entries {
        assert_eq!(i64::from(e.volume), folder_volume(e.link), "{e:?}");
        assert_eq!(c.grid_entry(e.link).unwrap(), Some(*e));
    }
    let ids: Vec<FileId> = entries.iter().map(|e| e.id).collect();
    let mut again = c.grid_entries(&ids).unwrap();
    again.sort_by_key(|e| e.link);
    let mut listed = entries.clone();
    listed.sort_by_key(|e| e.link);
    assert_eq!(again, listed, "the same entries, volumes and all, by a file's read");
    if rules == PathRules::Windows {
        let on_e = entries.iter().find(|e| e.id == FileId::new(2)).unwrap();
        let on_d = entries.iter().find(|e| e.id == FileId::new(1)).unwrap();
        assert_ne!(on_e.volume, on_d.volume, "a drive is a volume of its own");
    }
}

under_both_rules!(
    an_entrys_volume_is_its_folders,
    an_entrys_volume_is_its_folders_windows,
    an_entrys_volume_is_its_folders_posix
);

/// The folder is joined after the link and the file, by a search on its key, in all three statements: a planner that
/// scanned it, or put it first, would read every folder for every entry.
#[test]
fn the_folder_join_is_a_key_search_after_the_file_in_all_three_reads() {
    let c = library(PathRules::Windows);
    let plan_of = |sql: &str, params: Vec<Value>| raw::query_plan(&c, sql, params_from_iter(params));
    let by_key = |plan: &str| {
        assert!(plan.contains("SEARCH fo USING INTEGER PRIMARY KEY") && !plan.contains("SCAN fo"), "{plan}");
        let file = plan.find("SEARCH f ").unwrap_or_else(|| panic!("no file search in {plan}"));
        let folder = plan.find("SEARCH fo ").unwrap();
        assert!(folder > file, "the folder follows the file: {plan}");
    };
    by_key(&plan_of(super::entry::ENTRY_SQL, vec![Value::Integer(1)]));
    by_key(&plan_of(super::entry::ENTRIES_SQL, vec![Value::Text("[1]".into())]));
    let scope = scope(c.rules(), &folder_of(&c, ""), true);
    let cond = condition(&Query::default());
    let list =
        plan_of(&grid_sql(&scope.0, &cond.sql, Sort::default()), scope.1.iter().cloned().chain(cond.params).collect());
    by_key(&list);
    assert!(!list.contains("SCAN v"), "the list's other joins are unchanged: {list}");
}

under_both_rules!(
    grid_lists_sort_as_sqlite_did,
    grid_lists_sort_as_sqlite_did_windows,
    grid_lists_sort_as_sqlite_did_posix
);

fn facet_counts(rules: PathRules) {
    let c = mixed_library(rules);
    let videos = Query { types: vec![MediaType::Video], ..all_files() };
    let f = c.facets(&folder_of(&c, ""), true, &videos).unwrap();
    assert_eq!((f.total, f.matching), (8, 1));
    // A facet's own choices are counted without it; the other facets apply.
    assert_eq!(f.types, [(MediaType::Image, 6), (MediaType::Animated, 1), (MediaType::Video, 1)]);
    assert_eq!(f.exts, [("mp4".to_string(), 1)]);
    let f = c.facets(&folder_of(&c, "p"), false, &all_files()).unwrap();
    assert_eq!(
        f.exts,
        [("jpg".to_string(), 3), ("gif".to_string(), 1), ("png".to_string(), 1), ("webp".to_string(), 1)]
    );
}

under_both_rules!(facet_counts, facet_counts_windows, facet_counts_posix);

/// The hide leaves the rejected files out of the list and of the type and extension counts, while the reject chip
/// counts them and choosing it lists them: the library's file 3 is the reject.
fn the_hide_leaves_the_rejects_out_of_lists_and_counts(rules: PathRules) {
    let c = library(rules);
    let folder = folder_of(&c, "");
    assert_eq!(ids(&c, "", true, &Query::default(), Sort::default()), [2, 1, 4]);
    let reject = Query { verdicts: vec![VerdictFilter::Is(Verdict::Reject)], ..Query::default() };
    assert_eq!(ids(&c, "", true, &reject, Sort::default()), [3]);
    let f = c.facets(&folder, true, &Query::default()).unwrap();
    assert_eq!((f.total, f.matching), (4, 3));
    assert_eq!(f.types, [(MediaType::Image, 3)]);
    assert_eq!(f.exts, [("bmp".to_string(), 1), ("jpg".to_string(), 1), ("png".to_string(), 1)]);
    let chip = f.verdicts.iter().find(|(v, _)| *v == VerdictFilter::Is(Verdict::Reject)).map(|(_, n)| *n);
    assert_eq!(chip, Some(1), "the reject chip counts the rejects the hide leaves out");
    let shown = c.facets(&folder, true, &all_files()).unwrap();
    assert_eq!(shown.types, [(MediaType::Image, 4)]);
}

under_both_rules!(
    the_hide_leaves_the_rejects_out_of_lists_and_counts,
    the_hide_leaves_the_rejects_out_of_lists_and_counts_windows,
    the_hide_leaves_the_rejects_out_of_lists_and_counts_posix
);

/// The verdict and fix filters keep the entries that have them, as the entries read (their own values, not the SQL's):
/// each verdict chip (unjudged included) and each fix side, alone and with a verdict. The chips count each verdict as
/// choosing it would show, with the verdict filter left out.
fn verdict_and_fix_filters_keep_what_the_entries_say(rules: PathRules) {
    let c = mixed_library(rules);
    let folder = folder_of(&c, "");
    let all = c.list_grid(&folder, true, &all_files(), Sort::default()).unwrap();
    let holds = |e: &Entry, v: VerdictFilter| match v {
        VerdictFilter::Unjudged => e.verdict.is_none(),
        VerdictFilter::Is(verdict) => e.verdict == Some(verdict),
    };
    for v in VerdictFilter::ALL {
        let q = Query { verdicts: vec![v], ..Query::default() };
        let want: Vec<i64> = all.iter().filter(|e| holds(e, v)).map(|e| e.id.get()).collect();
        assert_eq!(ids(&c, "", true, &q, Sort::default()), want, "{v:?}");
    }
    for fix in [true, false] {
        let q = Query { fix: Some(fix), ..all_files() };
        let want: Vec<i64> = all.iter().filter(|e| e.fix == fix).map(|e| e.id.get()).collect();
        assert_eq!(ids(&c, "", true, &q, Sort::default()), want, "fix {fix}");
    }
    let pick = VerdictFilter::Is(Verdict::Pick);
    let both = Query { verdicts: vec![pick], fix: Some(true), ..Query::default() };
    let want: Vec<i64> = all.iter().filter(|e| holds(e, pick) && e.fix).map(|e| e.id.get()).collect();
    assert_eq!(ids(&c, "", true, &both, Sort::default()), want, "a pick, fixed");
    let f = c.facets(&folder, true, &Query { verdicts: vec![pick], ..Query::default() }).unwrap();
    for (v, n) in f.verdicts {
        let want = i64::try_from(all.iter().filter(|e| holds(e, v)).count()).unwrap();
        assert_eq!(n, want, "the chip {v:?} counts what choosing it shows");
    }
}

under_both_rules!(
    verdict_and_fix_filters_keep_what_the_entries_say,
    verdict_and_fix_filters_keep_what_the_entries_say_windows,
    verdict_and_fix_filters_keep_what_the_entries_say_posix
);

/// The facets as they were before the one pass: a statement per facet, each with its own scan of the folder. The
/// reference the pass is checked against.
fn facets_by_statements(catalog: &Catalog, merged: &Merged, recursive: bool, query: &Query) -> Result<Facets> {
    use pg_query::{Counted, MEDIA_CASE, border_sql, condition_without};
    use strum::IntoEnumIterator;
    let conn = &catalog.conn;
    let (scope, scope_values) = scope(catalog.rules(), merged, recursive);
    let count = |skip: Option<Counted>, select: &str, group: &str| -> Result<Vec<(String, i64)>> {
        let cond = condition_without(query, skip);
        let sql = format!(
            "SELECT {select}, count(*) FROM {SCOPE_FROM} {FILE_JOINS} WHERE l.missing = 0 AND {scope} AND {} {group}",
            cond.sql
        );
        let values = scope_values.iter().cloned().chain(cond.params);
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(values), |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    };
    let total: i64 = conn.query_row(
        &format!("SELECT count(*) FROM {SCOPE_FROM} WHERE l.missing = 0 AND {scope}"),
        rusqlite::params_from_iter(&scope_values),
        |r| r.get(0),
    )?;
    let matching = count(None, "''", "")?.first().map_or(0, |r| r.1);
    let mut types: Vec<(MediaType, i64)> = count(Some(Counted::Types), MEDIA_CASE, "GROUP BY 1")?
        .into_iter()
        .filter_map(|(t, n)| Some((MediaType::from_key(&t)?, n)))
        .collect();
    types.sort();
    let exts = count(Some(Counted::Exts), "pg_ext(l.ext)", "GROUP BY 1 ORDER BY 2 DESC, 1")?;
    let cond = condition_without(query, Some(Counted::Borders));
    let mut borders = Vec::new();
    for b in BorderFacet::iter() {
        let sql = format!(
            "SELECT count(*) FROM {SCOPE_FROM} {FILE_JOINS} WHERE l.missing = 0 AND {scope} AND ({}) AND {}",
            cond.sql,
            border_sql(b)
        );
        let values = scope_values.iter().cloned().chain(cond.params.iter().cloned());
        borders.push((b, conn.query_row(&sql, rusqlite::params_from_iter(values), |r| r.get(0))?));
    }
    // The verdict chips, with their own predicates on the `verdicts` table (not the join's alias): unjudged is no row.
    let cond = condition_without(query, Some(Counted::Verdicts));
    let mut verdicts = Vec::new();
    for v in VerdictFilter::ALL {
        let judged = match v {
            VerdictFilter::Unjudged => "NOT EXISTS (SELECT 1 FROM verdicts w WHERE w.file_id = f.id)".to_string(),
            VerdictFilter::Is(verdict) => {
                format!("EXISTS (SELECT 1 FROM verdicts w WHERE w.file_id = f.id AND w.verdict = {})", verdict.code())
            }
        };
        let sql = format!(
            "SELECT count(*) FROM {SCOPE_FROM} {FILE_JOINS} WHERE l.missing = 0 AND {scope} AND ({}) AND {judged}",
            cond.sql
        );
        let values = scope_values.iter().cloned().chain(cond.params.iter().cloned());
        verdicts.push((v, conn.query_row(&sql, rusqlite::params_from_iter(values), |r| r.get(0))?));
    }
    Ok(Facets { total, matching, types, exts, borders, verdicts })
}

fn the_facets_in_one_pass_are_the_counts_of_a_statement_per_facet(rules: PathRules) {
    let c = mixed_library(rules);
    let queries = [
        Query::default(),
        Query { types: vec![MediaType::Video], ..Query::default() },
        Query { exts: vec!["jpg".into()], ..Query::default() },
        Query { ratings: vec![RatingFilter::Unrated], ..Query::default() },
        Query { borders: vec![BorderFacet::Black], ..Query::default() },
        Query {
            types: vec![MediaType::Image],
            borders: vec![BorderFacet::None, BorderFacet::Blur],
            ..Query::default()
        },
        Query { exts: vec!["jpg".into(), "png".into()], name: "a".into(), ..Query::default() },
        Query { verdicts: vec![VerdictFilter::Unjudged], ..Query::default() },
        Query { verdicts: vec![VerdictFilter::Is(Verdict::Reject)], fix: Some(false), ..Query::default() },
        Query { fix: Some(true), ratings: vec![RatingFilter::Unrated], ..Query::default() },
    ];
    for query in &queries {
        for (text, recursive) in [("", true), ("p", false), ("p", true)] {
            let merged = folder_of(&c, text);
            let one_pass = c.facets(&merged, recursive, query).unwrap();
            let statements = facets_by_statements(&c, &merged, recursive, query).unwrap();
            assert_eq!(one_pass, statements, "{merged:?} recursive {recursive}: {query:?}");
        }
    }
}

under_both_rules!(
    the_facets_in_one_pass_are_the_counts_of_a_statement_per_facet,
    the_facets_in_one_pass_are_the_counts_of_a_statement_per_facet_windows,
    the_facets_in_one_pass_are_the_counts_of_a_statement_per_facet_posix
);

/// A folder whose name ends in Σ lists its files: the writer keys it unit by unit, and the scope reads that same key.
/// `ας` is another folder under
/// both rules: on Windows the final ς keeps its own name, as on NTFS (Σ lowercases to σ, and NTFS folds only what
/// round-trips), and `ασ` is the same folder; on POSIX names are exact.
fn a_folder_ending_in_sigma_lists_its_files(rules: PathRules) {
    let c = library(rules);
    crate::fixture::state::add_folder(&c, 9, &spelled(rules, r"D:\ΑΣ")).unwrap();
    fixture::insert(&c, &[fixture::File::new(FileId::new(9), FolderId::new(9), "z.jpg", 1, 1)]).unwrap();
    assert_eq!(ids(&c, "ΑΣ", false, &Query::default(), Sort::default()), [9]);
    assert_eq!(ids(&c, "ΑΣ", true, &Query::default(), Sort::default()), [9]);
    assert_eq!(ids(&c, "ας", false, &Query::default(), Sort::default()), Vec::<i64>::new());
    let small = ids(&c, "ασ", false, &Query::default(), Sort::default());
    match rules {
        PathRules::Windows => assert_eq!(small, [9]),
        PathRules::Posix => assert_eq!(small, Vec::<i64>::new()),
    }
}

under_both_rules!(
    a_folder_ending_in_sigma_lists_its_files,
    a_folder_ending_in_sigma_lists_its_files_windows,
    a_folder_ending_in_sigma_lists_its_files_posix
);

/// Posix folders are case-sensitive: `/photos/Pics` and `/photos/pics` are two folders, listed apart and both in the
/// tree (the Windows-only keys merged them, and the tree dropped one).
#[test]
fn posix_folders_are_case_sensitive_and_listed_apart() {
    let c = Catalog::prepare(std::path::Path::new(":memory:"), crate::Versions::current(), PathRules::Posix).unwrap();
    crate::fixture::state::add_scan(&c, 1, "/").unwrap();
    crate::fixture::state::add_folder(&c, 1, "/photos/Pics").unwrap();
    crate::fixture::state::add_folder(&c, 2, "/photos/pics").unwrap();
    fixture::insert(
        &c,
        &[
            fixture::File::new(FileId::new(1), FolderId::new(1), "a.jpg", 1, 1),
            fixture::File::new(FileId::new(2), FolderId::new(2), "b.jpg", 1, 1),
        ],
    )
    .unwrap();
    assert_eq!(ids(&c, "photos/Pics", false, &Query::default(), Sort::default()), [1]);
    assert_eq!(ids(&c, "photos/pics", false, &Query::default(), Sort::default()), [2]);
    assert_eq!(ids(&c, "photos", true, &Query::default(), Sort::default()), [1, 2]);
    let tree = c.folder_tree().unwrap();
    let photos = tree.children(None).next().unwrap();
    let below: Vec<String> = tree.children(Some(photos)).map(|n| tree.name(n).display().into_owned()).collect();
    assert_eq!(below, ["Pics", "pics"]);
}

/// Windows folder keys fold case: a saved view spelled `P` is the folder `p`, its own files and the subfolder's. (The
/// Posix twin, `posix_folders_are_case_sensitive_and_listed_apart`, keeps the cases apart.)
#[test]
fn a_saved_scope_matches_its_folder_whatever_the_case() {
    let c = library(PathRules::Windows);
    let view =
        SavedView { name: "upper".into(), listing: Listing { folder: folder_of(&c, "P"), ..Listing::default() } };
    c.save_view(&view).unwrap();
    let saved = c.views().unwrap().remove(0);
    assert_eq!(saved.listing.folder, folder_of(&c, "P"), "kept as it was saved");
    let listed = |folder: &Merged, recursive: bool| -> Vec<i64> {
        c.list_grid(folder, recursive, &all_files(), Sort::default()).unwrap().iter().map(|e| e.id.get()).collect()
    };
    assert_eq!(listed(&saved.listing.folder, false), [2, 1, 3], "D:\\p and E:\\p, as p");
    assert_eq!(listed(&saved.listing.folder, true), [2, 1, 3, 4], "and D:\\p\\sub");
}

fn a_file_keeps_its_exact_name(rules: PathRules) {
    let c = library(rules);
    // A name with no UTF-8 form: a lone surrogate (WTF-8, as Windows holds it; the same bytes are a non-UTF-8 name
    // on Unix). The path the readers give is that name, exactly.
    let name = Name::from_raw(b"x\xED\xA0\x80.jpg");
    assert!(c.conn.execute("UPDATE links SET name = ?1 WHERE file_id = 1", [name.as_bytes()]).unwrap() > 0);
    let location = c.file_location(FileId::new(1)).unwrap().unwrap();
    assert_eq!(location.parts().last(), Some(&name));
    assert_eq!(c.file_source(FileId::new(1)).unwrap().unwrap().location, location);
    assert_eq!(c.details(FileId::new(1)).unwrap().unwrap().location, location);
    assert_eq!(c.file_location(FileId::new(99)).unwrap(), None);
}

under_both_rules!(a_file_keeps_its_exact_name, a_file_keeps_its_exact_name_windows, a_file_keeps_its_exact_name_posix);
