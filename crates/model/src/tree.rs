//! The folder tree, merged across volumes: its nodes in key order, each with its count and size, and the
//! lookups the tree panel makes of it. Built from the folders' locations (`TreeBuilder`); the catalog reads the rows. A
//! folder's parts and its key come from the rules the tree is built under; the volumes it is on are its marks, which
//! the front end names by the volume's letter or label now.

use alloc::vec::Vec;

use crate::location::Location;
use crate::name::Name;
use crate::num;
use crate::rules::{Merged, PathRules};

/// A folder of the merged tree. Its bytes are in its [`FolderTree`].
#[derive(Clone, Debug)]
pub struct FolderNode {
    /// Its parts, `tree.paths[path_start..path_end]` joined by the separator, whose last part (its name) starts at
    /// `name_start`.
    path_start: u32,
    path_end: u32,
    name_start: u32,
    /// Its `folder_key`, `tree.keys[key_start..key_end]`.
    key_start: u32,
    key_end: u32,
    /// `u32::MAX` for a top-level folder.
    parent: u32,
    /// The node after its last descendant: its subtree is `n..end`.
    end: u32,
    /// The folder ids its spelling comes from: the smallest of its subtree (the first that reached it).
    first: i64,
    /// One bit per volume it is on: the volume's rank in `volumes` (see [`bit`]).
    volumes: u64,
    /// The number of folders above it in the tree.
    pub depth: u32,
    /// Present files directly in this folder, and in it plus everything below.
    pub direct: i64,
    /// Present files in this folder and everything below it.
    pub total: i64,
}

/// The merged tree of every folder holding present files, with their ancestors: nodes in pre-order, a node's
/// children in `folder_key` order (the grid's), so the nodes are also in key order. Paths and keys are ranges of two
/// byte strings, which makes the whole tree a handful of allocations.
#[derive(Clone, Debug)]
pub struct FolderTree {
    rules: PathRules,
    nodes: Vec<FolderNode>,
    /// Each folder's parts, joined by the separator, one after the other.
    paths: Vec<u8>,
    /// Each folder's `folder_key`, one after the other.
    keys: Vec<u8>,
    /// The volumes the folders are on (their serials), in ascending order.
    volumes: Vec<u64>,
    /// Present files directly in a volume's root (a folder with no parts), which no node holds. They are the merged
    /// folder `""` without its subfolders.
    root_files: i64,
}

impl FolderTree {
    /// A tree with no folders, under `rules` (a catalog's, before its first tree is read).
    pub fn empty(rules: PathRules) -> Self {
        FolderTree { rules, nodes: Vec::new(), paths: Vec::new(), keys: Vec::new(), volumes: Vec::new(), root_files: 0 }
    }
}

/// The bit of a volume by its rank in serial order. The 64th and later volumes share bit 63: few machines have held that
/// many, and a node that shares it shows each of them ([`FolderTree::volumes`]).
fn bit(rank: usize) -> u64 {
    1 << rank.min(63)
}

/// A node's index, depth or part length as the nodes hold it (`u32`). `TreeBuilder::add` keeps every row within `u32`
/// offsets of the strings, and each node is at least one component's 0x01 in `keys`, so each fits; one that didn't
/// would saturate.
fn node_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The folders a tree is made from: each one's parts and key written once, into the tree's bytes.
pub struct TreeBuilder {
    tree: FolderTree,
    rows: Vec<TreeRow>,
    /// The volumes the rows name, interned in the order they came (few: the volumes the library has held).
    interned: Vec<u64>,
}

struct TreeRow {
    id: i64,
    count: i64,
    /// Its volume's index in `interned`.
    volume: Option<u32>,
    /// Its parts' range in `paths`, and its key's in `keys`.
    path: (u32, u32),
    key: (u32, u32),
}

impl TreeBuilder {
    /// Room for `rows` folders under `rules`, whose parts are `bytes` long in all with `components` components.
    pub fn with_capacity(rules: PathRules, rows: usize, bytes: usize, components: usize) -> TreeBuilder {
        let tree = FolderTree {
            rules,
            nodes: Vec::new(),
            paths: Vec::with_capacity(bytes),
            keys: Vec::with_capacity(bytes + components),
            volumes: Vec::new(),
            root_files: 0,
        };
        TreeBuilder { tree, rows: Vec::with_capacity(rows), interned: Vec::new() }
    }

    /// The index in `interned` of `volume`, interned the first time a folder on it is added. `None` when the index does
    /// not fit a `u32`.
    fn volume_index(&mut self, volume: u64) -> Option<u32> {
        if let Some(index) = self.interned.iter().position(|&v| v == volume) {
            return u32::try_from(index).ok();
        }
        let index = u32::try_from(self.interned.len()).ok()?;
        self.interned.push(volume);
        Some(index)
    }

    /// A folder (`folders.id`, its location) holding `count` present files. A volume's root (no parts) is in no node:
    /// its files are counted in [`FolderTree::root_files`] (and so in [`FolderTree::total`]).
    ///
    /// # Errors
    /// [`TreeFull`] when the folder's path or key is past the `u32` offsets; the builder is not used after that.
    pub fn add(&mut self, id: i64, folder: &Location, count: i64) -> Result<(), TreeFull> {
        let parts = folder.parts();
        if parts.is_empty() {
            self.tree.root_files = self.tree.root_files.saturating_add(count);
            return Ok(());
        }
        let rules = self.tree.rules;
        let volume = self.volume_index(folder.volume());
        let FolderTree { paths, keys, .. } = &mut self.tree;
        let path_start = paths.len();
        rules.push_parts(paths, parts);
        let key_start = keys.len();
        rules.push_folder_key(keys, parts);
        // The strings are addressed by `u32` offsets: past them, the folder cannot be in the tree, and that is an error.
        let range = |start: usize, end: usize| u32::try_from(start).ok().zip(u32::try_from(end).ok());
        let (Some(path), Some(key)) = (range(path_start, paths.len()), range(key_start, keys.len())) else {
            return Err(TreeFull);
        };
        self.rows.push(TreeRow { id, count, volume, path, key });
        Ok(())
    }

    /// The tree: the rows sorted by key once, then the nodes made in that order with a stack of the open ones. A
    /// parent's key is a prefix of its descendants', and a component's end (0x01) sorts below every other byte, so
    /// sorted keys are the tree's pre-order with children in key order: `p`, `p\sub`, `p-x`.
    pub fn build(self) -> FolderTree {
        let TreeBuilder { mut tree, mut rows, interned } = self;
        let sep = tree.rules.sep_byte();
        // Every row's range was cut from `keys` when it was added.
        let key = |k: (u32, u32)| tree.keys.get(num::index(k.0)..num::index(k.1)).unwrap_or_default();
        rows.sort_unstable_by(|a, b| key(a.key).cmp(key(b.key)));
        // The volumes in serial order, and each interned volume's rank: how many of them sort before it (they are
        // distinct).
        let rank: Vec<usize> = interned.iter().map(|a| interned.iter().filter(|&b| b < a).count()).collect();
        let mut volumes = interned;
        volumes.sort_unstable();
        tree.volumes = volumes;
        let row_bit = |row: &TreeRow| row.volume.and_then(|v| rank.get(num::index(v))).map_or(0, |&r| bit(r));
        // The nodes, counted: in this order each row adds the components past those it shares with the row before
        // it (whole components, each ending with 0x01, which none holds), as the stack below finds them open.
        let components = |k: &[u8]| k.iter().filter(|&&b| b == 0x01).count();
        let mut before: &[u8] = &[];
        let mut nodes = 0;
        for row in &rows {
            let k = key(row.key);
            let shared = k.iter().zip(before).take_while(|(a, b)| a == b);
            nodes += components(k) - shared.filter(|&(&a, _)| a == 0x01).count();
            before = k;
        }
        tree.nodes.reserve_exact(nodes);
        let mut open: Vec<usize> = Vec::new();
        for row in &rows {
            let row_key = key(row.key);
            // Close the nodes the row isn't under.
            let end = node_u32(tree.nodes.len());
            while let Some(&top) = open.last() {
                let Some(node) = tree.nodes.get_mut(top) else {
                    // The stack holds only the indices the builder made: a miss is a bug, which the tests stop on.
                    debug_assert!(false, "the open stack names a node the builder did not make");
                    break;
                };
                if row_key.starts_with(key((node.key_start, node.key_end))) {
                    break;
                }
                node.end = end;
                let popped = open.pop();
                debug_assert_eq!(popped, Some(top), "the open stack's last node is the one closed");
            }
            // The row's parts, with where each ends in its path and its key.
            let path = tree.paths.get(num::index(row.path.0)..num::index(row.path.1)).unwrap_or(&[]);
            let mut path_end = row.path.0;
            let mut key_end = row.key.0;
            let mut key_parts = row_key.split_inclusive(|&b| b == 0x01);
            for (depth, part) in path.split(|&b| b == sep).enumerate() {
                let name_start = path_end + u32::from(depth > 0);
                path_end = name_start + node_u32(part.len());
                key_end += node_u32(key_parts.next().map_or(0, <[u8]>::len));
                let n = match open.get(depth) {
                    Some(&n) => n,
                    None => {
                        tree.nodes.push(FolderNode {
                            path_start: row.path.0,
                            path_end,
                            name_start,
                            key_start: row.key.0,
                            key_end,
                            parent: open.last().map_or(u32::MAX, |&p| node_u32(p)),
                            end: 0,
                            first: row.id,
                            volumes: 0,
                            depth: node_u32(depth),
                            direct: 0,
                            total: 0,
                        });
                        open.push(tree.nodes.len() - 1);
                        tree.nodes.len() - 1
                    }
                };
                let Some(node) = tree.nodes.get_mut(n) else {
                    // The nodes are the indices the builder made, so a miss is a bug, which the tests stop on.
                    debug_assert!(false, "a node index the builder did not make");
                    continue;
                };
                node.total += row.count;
                node.volumes |= row_bit(row);
                // Spelled as the first folder that reached it (the old tree's order: by folder id).
                if row.id < node.first {
                    (node.first, node.path_start, node.path_end, node.name_start) =
                        (row.id, row.path.0, path_end, name_start);
                    (node.key_start, node.key_end) = (row.key.0, key_end);
                }
            }
            if let Some(&n) = open.last()
                && let Some(node) = tree.nodes.get_mut(n)
            {
                node.direct += row.count;
            }
        }
        let end = node_u32(tree.nodes.len());
        for n in open {
            if let Some(node) = tree.nodes.get_mut(n) {
                node.end = end;
            }
        }
        tree
    }
}

impl FolderTree {
    /// The rules the tree was built under: its parts and keys follow them.
    pub fn rules(&self) -> PathRules {
        self.rules
    }

    /// The number of folders in the tree.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether the tree has no folders.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The node at `n`; `None` for a node past the tree's end.
    pub fn node(&self, n: usize) -> Option<&FolderNode> {
        self.nodes.get(n)
    }

    /// Its folder, as one of its volumes spells it: its parts. The empty folder for a node past the tree's end.
    pub fn merged(&self, n: usize) -> Merged {
        let Some(node) = self.nodes.get(n) else { return Merged::default() };
        let bytes = self.paths.get(num::index(node.path_start)..num::index(node.path_end)).unwrap_or_default();
        let sep = self.rules.sep_byte();
        bytes.split(|&b| b == sep).filter(|p| !p.is_empty()).map(Name::from_raw).collect::<Vec<Name>>().into()
    }

    /// Its last part (its name); the empty name for a node past the tree's end.
    pub fn name(&self, n: usize) -> Name {
        let Some(node) = self.nodes.get(n) else { return Name::from("") };
        Name::from_raw(self.paths.get(num::index(node.name_start)..num::index(node.path_end)).unwrap_or_default())
    }

    /// Its `folder_key`; empty for a node past the tree's end.
    pub fn key(&self, n: usize) -> &[u8] {
        self.nodes.get(n).map(|node| self.node_key(node)).unwrap_or_default()
    }

    /// A node's `folder_key`: the range the builder cut from `keys`.
    fn node_key(&self, node: &FolderNode) -> &[u8] {
        self.keys.get(num::index(node.key_start)..num::index(node.key_end)).unwrap_or_default()
    }

    /// The folder above folder `n`, or `None` for a root or a folder that isn't in the tree.
    pub fn parent(&self, n: usize) -> Option<usize> {
        let p = self.nodes.get(n)?.parent;
        (p != u32::MAX).then_some(num::index(p))
    }

    /// The node after its last descendant; the tree's end for a node past it.
    pub fn subtree_end(&self, n: usize) -> usize {
        self.nodes.get(n).map_or(self.nodes.len(), |node| num::index(node.end))
    }

    /// Whether folder `n` has folders below it.
    pub fn has_children(&self, n: usize) -> bool {
        self.subtree_end(n) > n + 1
    }

    /// Its children (`None`: the top-level folders), in order.
    pub fn children(&self, n: Option<usize>) -> impl Iterator<Item = usize> + '_ {
        let (mut next, end) = n.map_or((0, self.nodes.len()), |n| (n + 1, self.subtree_end(n)));
        core::iter::from_fn(move || {
            let child = (next < end).then_some(next)?;
            next = self.subtree_end(child);
            Some(child)
        })
    }

    /// The volumes it is on (their serials, in ascending order), for the front end to name by their letters or labels.
    /// Past 63 volumes a node shows every volume of the shared bit 63. Empty for a node past the tree's end.
    pub fn volumes(&self, n: usize) -> impl Iterator<Item = u64> + '_ {
        let bits = self.nodes.get(n).map_or(0, |node| node.volumes);
        self.volumes.iter().enumerate().filter(move |(rank, _)| bits & bit(*rank) != 0).map(|(_, &volume)| volume)
    }

    /// Whether it is on more than one volume (a folder merged across volumes).
    pub fn multi_volume(&self, n: usize) -> bool {
        self.nodes.get(n).is_some_and(|node| node.volumes.count_ones() > 1)
    }

    /// Present files in every folder of the tree, the volume roots' own files included: the files "All folders" lists.
    pub fn total(&self) -> i64 {
        let folders: i64 = self.children(None).filter_map(|n| self.nodes.get(n)).map(|node| node.total).sum();
        folders.saturating_add(self.root_files)
    }

    /// Present files directly in a volume's root, which no node holds: the files the merged folder `""` lists without its
    /// subfolders (the "Drive roots" row).
    pub fn root_files(&self) -> i64 {
        self.root_files
    }

    /// The node of a folder, in any case (`key` holds its key meanwhile).
    pub fn find(&self, folder: &Merged, key: &mut Vec<u8>) -> Option<usize> {
        key.clear();
        self.rules.push_folder_key(key, folder.parts());
        self.find_key(key)
    }

    /// The node whose `folder_key` is `key`.
    pub fn find_key(&self, key: &[u8]) -> Option<usize> {
        self.nodes.binary_search_by(|n| self.node_key(n).cmp(key)).ok()
    }
}

/// A folder the tree cannot take: the offsets its strings are addressed by (`u32`) do not reach it. The catalog holds
/// fewer folders than that in practice, so this is a limit to report, never a folder to drop without a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeFull;

impl core::fmt::Display for TreeFull {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("the folder tree's strings are past the u32 offsets that address them")
    }
}

impl core::error::Error for TreeFull {}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    /// The folder `place` (its parts, separated by `\`) on `volume`.
    fn at(volume: u64, place: &str) -> Location {
        Location::new(volume, place.split('\\').filter(|p| !p.is_empty()).map(Name::from).collect())
    }

    /// The strings and the nodes are made at the size they are reserved at: a tree built from rows whose paths are
    /// `bytes` long in all, with `components` components, never grows them.
    #[test]
    fn the_strings_and_nodes_are_sized_up_front() {
        let rows = [(1, 4, r"p\sub", 2), (2, 5, "p", 1), (3, 4, "p-x", 4)];
        let bytes: usize = rows.iter().map(|r| r.2.len()).sum();
        let mut builder = TreeBuilder::with_capacity(PathRules::Windows, rows.len(), bytes, 4);
        for (id, volume, place, count) in rows {
            builder.add(id, &at(volume, place), count).unwrap();
        }
        let tree = builder.build();
        assert_eq!(tree.len(), 3);
        assert_eq!(tree.paths.capacity(), bytes);
        assert_eq!(tree.keys.capacity(), bytes + 4);
        assert_eq!(tree.nodes.capacity(), tree.nodes.len());
    }

    /// A folder's marks are the volumes it is on, in serial order; a folder on one volume is not merged.
    #[test]
    fn a_folder_shows_each_volume_it_is_on_in_serial_order() {
        let mut builder = TreeBuilder::with_capacity(PathRules::Windows, 3, 0, 0);
        for (id, volume, place) in [(1, 9, "p"), (2, 3, "p"), (3, 7, "q")] {
            builder.add(id, &at(volume, place), 1).unwrap();
        }
        let tree = builder.build();
        let node = |folder: &str| {
            (0..tree.len()).find(|&n| PathRules::Windows.display_merged(&tree.merged(n)) == folder).unwrap()
        };
        let volumes = |n: usize| tree.volumes(n).collect::<Vec<u64>>();
        assert_eq!(volumes(node("p")), [3, 9]);
        assert!(tree.multi_volume(node("p")));
        assert_eq!(volumes(node("q")), [7]);
        assert!(!tree.multi_volume(node("q")));
    }

    /// Past 63 volumes the later ones share bit 63, and a node on one of them shows each of them.
    #[test]
    fn the_volumes_past_the_63rd_share_its_bit() {
        let mut builder = TreeBuilder::with_capacity(PathRules::Windows, 65, 0, 0);
        for volume in 0..65 {
            builder.add(i64::try_from(volume).unwrap() + 1, &at(volume, &alloc::format!("f{volume}")), 1).unwrap();
        }
        let tree = builder.build();
        let node = |folder: &str| {
            (0..tree.len()).find(|&n| PathRules::Windows.display_merged(&tree.merged(n)) == folder).unwrap()
        };
        assert_eq!(tree.volumes(node("f0")).collect::<Vec<u64>>(), [0]);
        assert_eq!(tree.volumes(node("f64")).collect::<Vec<u64>>(), [63, 64], "the shared bit shows both");
    }

    /// Files directly in volume roots are in no node, but they are counted: `root_files` holds them, and `total` (what
    /// "All folders" lists) includes them.
    #[test]
    fn volume_root_files_alone_are_counted_but_make_no_node() {
        let mut builder = TreeBuilder::with_capacity(PathRules::Windows, 2, 0, 0);
        builder.add(1, &Location::volume_root(4), 3).unwrap();
        builder.add(2, &Location::volume_root(5), 2).unwrap();
        let tree = builder.build();
        assert!(tree.is_empty());
        assert_eq!(tree.root_files(), 5);
        assert_eq!(tree.total(), 5);
        assert_eq!(TreeBuilder::with_capacity(PathRules::Posix, 0, 0, 0).build().root_files(), 0);
    }

    /// With folders beside them, the volume roots' files add to the folders' total and to no node.
    #[test]
    fn volume_root_files_beside_folders_add_to_the_total_only() {
        let mut builder = TreeBuilder::with_capacity(PathRules::Windows, 4, 0, 0);
        for (id, volume, place, count) in [(1, 4, "", 3), (2, 4, "p", 2), (3, 5, r"p\sub", 4), (4, 5, "", 1)] {
            builder.add(id, &at(volume, place), count).unwrap();
        }
        let tree = builder.build();
        assert_eq!(tree.len(), 2);
        assert_eq!(tree.root_files(), 4);
        assert_eq!(tree.total(), 10);
        let folders: i64 = tree.children(None).map(|n| tree.node(n).unwrap().total).sum();
        assert_eq!(folders, 6);
    }

    /// A node's folder and name come back exactly, with a lone surrogate, and `find` takes the typed folder in any case.
    #[test]
    fn a_node_gives_back_its_folder_and_name_exactly() {
        let wide = Name::from_wide(&[0x61, 0xD800]);
        let folder = Merged::from(vec![Name::from("Pics"), wide.clone()]);
        let mut builder = TreeBuilder::with_capacity(PathRules::Posix, 1, 0, 0);
        builder.add(7, &Location::new(1, folder.parts().to_vec()), 3).unwrap();
        let tree = builder.build();
        // Two nodes: `Pics` (depth 0) and `Pics\<wide>` (depth 1, the folder itself).
        assert_eq!(tree.len(), 2);
        assert_eq!(tree.merged(1), folder);
        assert_eq!(tree.name(1), wide);
        let mut key = Vec::new();
        assert_eq!(tree.find(&folder, &mut key), Some(1));
        assert_eq!(tree.find(&Merged::from(vec![Name::from("pics")]), &mut key), None);
    }
}
