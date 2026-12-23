//! A synthetic folder tree for the benches (`crate::scan_with`, behind the `bench` feature): a listing with no file
//! system under it, the same tree on every run, so a walk's instruction count is the walk's own.

use std::collections::BTreeMap;

use pg_model::containers::MapExt as _;
use pg_model::name::Name;
use pg_model::rules::{Path as RulePath, PathRules};
use pg_platform::names::units_of;
use pg_platform::native::Unit;

use crate::fake::{TreeEntry, TreeListing};

/// The tree under `root` (a folder of `rules`, as the catalog walked has it): `folders` library folders of `files`
/// media files each, and `unreadable` more folders that can't be opened (each one a row of the folder ledger). Every
/// entry is on volume 1, and its name, file ID, size and time are fixed by its place in the tree.
pub fn generate(rules: PathRules, root: &RulePath, folders: usize, files: usize, unreadable: usize) -> TreeListing {
    let mut next_id: u64 = 1;
    let mut id = || {
        let this = next_id;
        next_id += 1;
        this
    };
    let mut library: BTreeMap<Vec<Unit>, Vec<TreeEntry>> = BTreeMap::new();
    let mut top = Vec::new();
    for f in 0..folders.saturating_add(unreadable) {
        let name = format!("folder-{f:05}");
        top.push(TreeEntry {
            name: units_of(name.as_bytes()),
            folder: true,
            reparse: false,
            file_id: id(),
            size: 0,
            mtime: 0,
            device: None,
            created: None,
        });
        if f >= folders {
            // Listed by its parent, never opened.
            continue;
        }
        let path = root.child(&Name::from(name.as_str()));
        let entries: Vec<TreeEntry> = (0..files)
            .map(|i| {
                let file_id = id();
                TreeEntry {
                    name: units_of(format!("img-{i:05}.jpg").as_bytes()),
                    folder: false,
                    reparse: false,
                    file_id,
                    size: 100_000 + file_id,
                    mtime: 1_700_000_000 + i64::try_from(file_id).unwrap_or(i64::MAX - 1_700_000_000),
                    device: None,
                    created: None,
                }
            })
            .collect();
        library.put_new(units_of(&rules.join(&path)), entries);
    }
    library.put_new(units_of(&rules.join(root)), top);
    TreeListing::new(rules, 1, library)
}
