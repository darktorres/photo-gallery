// The catalog's work for the grid, the tree and the background job, on a copy of a synthetic catalog (4,000 files,
// 80 folders (the root holds no pictures, so it has no folder row): tools/profiling/synthetic_library.py, scanned, imported and thumbnailed at 256 px; included from
// linux.rs). The data is prepared once by tools/profiling/bench_data.py into PG_BENCH_DATA/<BENCH_LAYOUT>/: the catalog and
// a cache without its JPEGs, each compacted with VACUUM INTO. Setup copies both to PG_BENCH_DATA/run/ and opens the
// catalog, so the measured function starts with the schema parsed and every page cold, like the app's first list.
//
// The bench ids stay the same across commits; the bodies follow the API. BENCH_LAYOUT names the catalog layout the code
// expects (before the first release it stays `v1`, and a layout change regenerates the data under it). It also names the
// dataset's folder, which bench_data.py replaces only when asked.

use std::path::{Path, PathBuf};

use pg_model::facets::Facets;
use pg_model::location::Location;
use pg_model::versions::IMPORT_VERSION;
use pg_catalog::ledger::Summary;
use pg_catalog::{Catalog, Driven, Role, Versions, WorkItem};
use pg_model::removal::Begun;
use pg_jobs::control::Control;
use pg_model::grid::Entry;
use pg_model::query::{Query, RatingFilter, Sort, SortKey};
use pg_model::rules::Path as RulePath;
use pg_model::size::ThumbHeight;
use pg_model::tree::FolderTree;
use pg_scan::ScanStats;
use pg_scan::fake::TreeListing;
use pg_scan::synthetic;
use pg_thumbcache::ThumbWork;

// The data is the folder `PG_BENCH_DATA` names when the benches are built (tools/profiling/bench.py sets it to the
// container's bench volume). Without it, the benches that need the data stop with the message, and the data-free benches
// still run. (`env!` would break a workspace clippy run that doesn't set the variable.)
const DATA: Option<&str> = option_env!("PG_BENCH_DATA");

/// The data folder. A bench that needs the data has nothing to measure without it: the run stops, with what to do.
#[expect(clippy::panic, reason = "a bench that needs the data has nothing to measure without it: the run stops")]
fn data_dir() -> PathBuf {
    match DATA {
        Some(path) => PathBuf::from(path),
        None => panic!("PG_BENCH_DATA was not set when the benches were built: run `just perf`"),
    }
}
// The layout: a catalog made on Windows by this build's CLI passes (scan, import, thumbs) from the synthetic library at
// D:\PhotoGallery\synthetic\library. Its paths are Windows paths, as the folder literals below are. Its name carries the
// layout's version and the path rules. The version stays `v1` before the first release (the rule is in
// crates/model/src/versions.rs): a change to the data's layout regenerates the data under the same name
// (tools/profiling/bench_data.py makes it, `--replace` over an existing folder).
const BENCH_LAYOUT: &str = "v1-windows-rules";
// The large layout (tools/profiling/bench_data.py, `-large`): 200,000 files of the synthetic library's large profile,
// 50,000 of them broken (the import's failures), and the failure ledger seeded to 100,000 rows. Made and named as
// BENCH_LAYOUT is; the inbox's refresh is measured on it.
const BENCH_LARGE_LAYOUT: &str = "v1-windows-rules-large";
// The path rules the layout was made under (its meta.path_rules). Not pg_platform::native::PATH_RULES: the benches
// run on Linux, where that is posix, and a catalog keeps the rules it was made with.
const RULES: pg_model::rules::PathRules = pg_model::rules::PathRules::Windows;
// The thumbnail height the cache was filled at, and the height the per-file thumbnail bench makes (linux.rs).
const THUMB_HEIGHT: u32 = 256;

fn run_dir() -> PathBuf {
    data_dir().join("run")
}

// Fresh copies of the layout's files in run/, in WAL mode like the app's.
fn copy_data() -> PathBuf {
    copy_layout(BENCH_LAYOUT)
}

// Fresh copies of `layout`'s files in run/.
fn copy_layout(layout: &str) -> PathBuf {
    let (from, run) = (data_dir().join(layout), run_dir());
    or_stop(std::fs::create_dir_all(&run), run.display());
    for name in ["catalog.sqlite", "thumbs.sqlite"] {
        for suffix in ["-wal", "-shm"] {
            let stale = run.join(format!("{name}{suffix}"));
            if stale.exists() {
                or_stop(std::fs::remove_file(&stale), stale.display());
            }
        }
        or_stop_unit(std::fs::copy(from.join(name), run.join(name)), from.join(name).display());
        // The copy is opened in WAL, as the measured code runs; the connection's job ends here.
        drop(or_stop(pg_dbfile::open_copy_wal(&run.join(name)), "the copied database"));
    }
    run
}

fn open_catalog() -> Catalog {
    open_layout(BENCH_LAYOUT)
}

fn open_layout(layout: &str) -> Catalog {
    let catalog =
        or_stop(Catalog::prepare(&copy_layout(layout).join("catalog.sqlite"), Versions::current(), RULES), "the catalog");
    // A catalog that doesn't match this build's schema is moved aside and an empty one made: the bench would measure
    // nothing. Regenerate the data instead.
    assert!(
        catalog.rebuilt().is_none(),
        "the {layout} data doesn't match this build's schema: regenerate it with tools/profiling/bench_data.py"
    );
    or_stop_unit(catalog.status(), "the catalog's status"); // reads the schema and the counts: the connection is warm before the measured code
    catalog
}

#[derive(Clone, Copy)]
enum List {
    AllName,
    AllTaken,
    AllUnrated,
    FolderRecursive,
    FolderFlat,
}

fn for_list(which: List) -> (Catalog, List) {
    (open_catalog(), which)
}

// The grid's list: "All folders" (the session at startup), by name, by date taken and filtered to the unrated
// files; the library folder with its subfolders, recursive; one subfolder alone (50 files: the synthetic library has
// no large flat folder).
#[library_benchmark]
#[bench::all_name(args = (List::AllName), setup = for_list)]
#[bench::all_taken(args = (List::AllTaken), setup = for_list)]
#[bench::all_unrated(args = (List::AllUnrated), setup = for_list)]
#[bench::folder_recursive(args = (List::FolderRecursive), setup = for_list)]
#[bench::folder_flat(args = (List::FolderFlat), setup = for_list)]
fn list((catalog, which): (Catalog, List)) -> (Catalog, Vec<Entry>) {
    let name = Sort::default();
    let unrated = Query { ratings: vec![RatingFilter::Unrated], ..Query::default() };
    let (folder, recursive, query, sort) = match which {
        List::AllName => ("", true, Query::default(), name),
        List::AllTaken => ("", true, Query::default(), Sort { key: SortKey::Taken, descending: true }),
        List::AllUnrated => ("", true, unrated, name),
        List::FolderRecursive => (r"PhotoGallery\synthetic\library", true, Query::default(), name),
        List::FolderFlat => (r"PhotoGallery\synthetic\library\folder-00", false, Query::default(), name),
    };
    // The layout's folders are literals: a path that does not parse is a bug in the bench.
    let parsed = or_stop(RULES.parse(folder).ok_or("the path does not parse"), format!("a folder of the layout: {folder}"));
    let folder = RULES.merge(&parsed);
    let entries = or_stop(catalog.list_grid(&folder, recursive, &query, sort), "the grid's list");
    (catalog, black_box(entries))
}

// The folder tree with its counts.
#[library_benchmark]
#[bench::all(setup = open_catalog)]
fn tree(catalog: Catalog) -> (Catalog, FolderTree) {
    let tree = or_stop(catalog.folder_tree(), "the folder tree");
    (catalog, black_box(tree))
}

// The filter bar's counts for "All folders".
#[library_benchmark]
#[bench::all(setup = open_catalog)]
fn facets(catalog: Catalog) -> (Catalog, Facets) {
    let facets = or_stop(catalog.facets(&pg_model::rules::Merged::default(), true, &Query::default()), "the facets");
    (catalog, black_box(facets))
}

// The import's check for work, every round of the background job (nothing is pending in this catalog).
#[library_benchmark]
#[bench::empty(setup = open_catalog)]
fn pending_import(catalog: Catalog) -> (Catalog, Vec<WorkItem>) {
    let work = import_list(&catalog);
    (catalog, black_box(work))
}

// The import's list as its cursor gives it, every page (the list the job's pass reads, page by page).
fn import_list(catalog: &Catalog) -> Vec<WorkItem> {
    // Every root of the catalog: the list the job's pass reads is the roots the caller passes (D18).
    let roots: Vec<pg_model::ids::RootId> = or_stop(catalog.roots(), "the import's work").iter().map(|root| root.id).collect();
    let mut cursor = or_stop(catalog.import_cursor(&roots), "the import's work");
    let mut items = Vec::new();
    while let Some(page) = or_stop(cursor.take(pg_catalog::PAGE_ROWS), "the import's work") {
        items.extend(page.items);
    }
    items
}

// The thumbnail pass's check for work, on its own connections like the job's: the files the pass would make, read to the end
// a page at a time (`pg_thumbs::pending_work`, which opens the cache and drains `pending::work`'s feed).
#[library_benchmark]
#[bench::at_height(setup = copy_data)]
fn pending_thumbs(run: PathBuf) -> Vec<ThumbWork> {
    // The bench's height is a literal, checked when the bench is built: one the thumbnail cache does not hold does not compile.
    let height = ThumbHeight::of::<THUMB_HEIGHT>();
    let catalog = or_stop(Catalog::open(&run.join("catalog.sqlite"), RULES, Role::Keeper), "the catalog");
    black_box(or_stop(
        pg_thumbs::pending_work(&run.join("thumbs.sqlite"), &catalog, height),
        "the thumbnail pass's check",
    ))
}

// The files of one import batch (pg-import's 500), each made due again (`Catalog::mark_pending`, as `import --again`
// does), and the analysis the batch stores for each: the sample's. On the large layout, so the import ledger's triggers
// run over its 50,000 failures.
const IMPORT_BATCH: usize = pg_catalog::PASS_BATCH;

fn for_import_flush() -> (Catalog, Vec<WorkItem>, Analysis) {
    let catalog = open_layout(BENCH_LARGE_LAYOUT);
    let roots = or_stop(catalog.roots(), "the library folders");
    let root = or_stop(roots.first().ok_or("no library folder"), format!("the {BENCH_LARGE_LAYOUT} catalog"));
    let mut ids = or_stop(catalog.files_under(&root.location), "the library's files");
    ids.truncate(IMPORT_BATCH);
    or_stop_unit(catalog.mark_pending(&ids), "the files made due");
    let mut items = import_list(&catalog);
    items.truncate(IMPORT_BATCH);
    let mut analyzer = or_stop(Analyzer::new(), "the analyzer");
    let analyzed = or_stop(analyzer.analyze(&read_sample(), Turns::NONE), "the sample's analysis");
    (catalog, items, analyzed)
}

// One batch of the import stored (pg-import's flush): its analyses and failures (one in five), in one transaction, with
// the triggers the catalog keeps on them (the import's failure ledger among them).
#[library_benchmark]
#[bench::batch(setup = for_import_flush)]
fn import_flush((mut catalog, items, analyzed): (Catalog, Vec<WorkItem>, Analysis)) -> Catalog {
    let tx = or_stop(catalog.tx(), "the batch's transaction");
    {
        let mut writer = or_stop(tx.analysis_writer(IMPORT_VERSION), "the analysis writer");
        for (i, item) in items.iter().enumerate() {
            let stored = if i % 5 == 4 {
                writer.store_failure(item, "bench: the analysis failed")
            } else {
                writer.store_analysis(item, &analyzed)
            };
            or_stop_unit(stored, "a stored analysis");
        }
    }
    or_stop(tx.commit(), "the batch's commit");
    catalog
}

fn for_refresh(viewing: bool) -> (Catalog, bool) {
    (open_layout(BENCH_LARGE_LAYOUT), viewing)
}

// The inbox's refresh of the failure ledgers on the large layout (`Catalog::ledger_entries`: each ledger's cheap state,
// `Catalog::ledger_state`), with the inbox closed, and open (the counts read too).
#[library_benchmark]
#[bench::closed(args = (false), setup = for_refresh)]
#[bench::open(args = (true), setup = for_refresh)]
fn inbox_refresh((catalog, viewing): (Catalog, bool)) -> (Catalog, Vec<Summary>) {
    let entries = or_stop(catalog.ledger_entries(viewing), "the ledgers' entries");
    (catalog, black_box(entries))
}

library_benchmark_group!(
    name = catalog,
    benchmarks = [list, tree, facets, pending_import, pending_thumbs, import_flush, inbox_refresh]
);

// The scan's walk (pg-scan's `bench` feature: `scan_with` over a synthetic tree, no file system under it), into a
// catalog in memory with the tree's folder as a library folder: 100 folders of 100 files, and 4 more it can't open
// (the folder ledger's rows). `first` records every file; `again` walks the same tree over the catalog that has it, as
// a rescan does (every file seen, none changed). No bench data: it runs wherever the benches do.
const SCAN_FOLDERS: usize = 100;
const SCAN_FILES: usize = 100;
const SCAN_UNREADABLE: usize = 4;

fn scan_root() -> RulePath {
    or_stop(RULES.parse(r"D:\bench\library").ok_or("the path does not parse"), "the synthetic library's folder")
}

// The synthetic library's volume: a catalog keeps a root by its volume and place, and the walk's places are the folder's
// parts, so any number will do (the scan's tests name one too).
const SCAN_VOLUME: u64 = 1;

// The synthetic library's folder as the catalog holds it: its volume and its place (the path without its anchor).
fn scan_location(root: &RulePath) -> Location {
    Location::new(SCAN_VOLUME, root.parts.clone())
}

fn synthetic_tree(root: &RulePath) -> TreeListing {
    synthetic::generate(RULES, root, SCAN_FOLDERS, SCAN_FILES, SCAN_UNREADABLE)
}

fn for_scan_walk(again: bool) -> (Catalog, RulePath, TreeListing, Control) {
    let mut catalog = or_stop(Catalog::prepare(Path::new(":memory:"), Versions::current(), RULES), "a catalog in memory");
    let root = scan_root();
    or_stop_unit(catalog.add_root(&scan_location(&root)), "the library folder");
    if again {
        let walk = pg_scan::scan_with(&mut catalog, &scan_location(&root), &root, &Control::new(), &mut synthetic_tree(&root));
        or_stop_unit(walk, "the first walk");
    }
    let tree = synthetic_tree(&root);
    (catalog, root, tree, Control::new())
}

#[library_benchmark]
#[bench::first(args = (false), setup = for_scan_walk)]
#[bench::again(args = (true), setup = for_scan_walk)]
fn scan_walk((mut catalog, root, mut tree, ctl): (Catalog, RulePath, TreeListing, Control)) -> (Catalog, ScanStats) {
    let stats = or_stop(pg_scan::scan_with(&mut catalog, &scan_location(&root), &root, &ctl, &mut tree), "the walk");
    (catalog, black_box(stats))
}

library_benchmark_group!(name = scan, benchmarks = [scan_walk]);

// A folder's removal (`Catalog::begin_removal`, then the two steps the removals thread runs, measured): the synthetic
// tree of the scan above, 10,000 files in 100 folders, in a catalog in memory, its removal begun in the setup. The files
// have no analysis, rating or write, so the deletes are the rows' own with their index work; the thumbnails are the
// cache's, and are not measured. No bench data: it runs wherever the benches do.
fn for_removal() -> (Catalog, Location) {
    let mut catalog = or_stop(Catalog::prepare(Path::new(":memory:"), Versions::current(), RULES), "a catalog in memory");
    let root = scan_root();
    let location = scan_location(&root);
    or_stop_unit(catalog.add_root(&location), "the library folder");
    or_stop_unit(pg_scan::scan_with(&mut catalog, &location, &root, &Control::new(), &mut synthetic_tree(&root)), "the walk");
    let added = or_stop(catalog.root_id(&location), "the library folder's id");
    let id = or_stop(added.ok_or("the walk did not add it"), "the library folder");
    let begun = or_stop(catalog.begin_removal(id, &location), "the removal's start");
    assert!(matches!(begun, Begun::Started { .. }), "the removal did not start");
    (catalog, location)
}

#[library_benchmark]
#[bench::ten_thousand(setup = for_removal)]
fn folder_removal((catalog, location): (Catalog, Location)) -> (Catalog, Driven) {
    or_stop_unit(catalog.hide_pages(&location), "the hide");
    let driven = or_stop(catalog.drive_removals(&mut |_| true), "the delete");
    (catalog, black_box(driven))
}

// The hide alone, the step the removal's begin is to take on (its files marked missing, in batches): the same setup, measured
// by itself, so its share of `folder_removal` is the difference.
#[library_benchmark]
#[bench::ten_thousand(setup = for_removal)]
fn folder_hide((catalog, location): (Catalog, Location)) -> (Catalog, u64) {
    let hidden = or_stop(catalog.hide_pages(&location), "the hide");
    (catalog, black_box(hidden))
}

// The delete alone (`drive_removals`), after the hide: the setup hides the folder, so the measured function is the delete.
fn for_hidden_removal() -> Catalog {
    let (catalog, location) = for_removal();
    or_stop_unit(catalog.hide_pages(&location), "the hide");
    catalog
}

#[library_benchmark]
#[bench::ten_thousand(setup = for_hidden_removal)]
fn folder_delete(catalog: Catalog) -> (Catalog, Driven) {
    let driven = or_stop(catalog.drive_removals(&mut |_| true), "the delete");
    (catalog, black_box(driven))
}

library_benchmark_group!(name = removal, benchmarks = [folder_removal, folder_hide, folder_delete]);
