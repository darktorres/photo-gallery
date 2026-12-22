//! The folder tree's expansion: the rows the folder pane shows, of a tree whose folders open and close. Row 0 is "All"
//! (the merged folder `""` with its subfolders); row 1 is "Drive roots" (`""` without them: the files directly in a
//! drive root, which no folder holds) when there are such files; the other rows are the tree's nodes, the visible ones,
//! in the order their siblings show in: the tree's pre-order, or with a name order ([`Tree::with_order`]) the siblings
//! sorted by it. A node is shown when every folder above it is open. Recursion is the listing's one toggle, so the
//! two first rows are the pairs (`""`, recursive) and (`""`, not recursive). The desktop wraps this in its list model
//! and does the Qt part (the insert and remove signals); the rows it inserts or removes come from here, before the
//! change, so the signals say what changed.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::ops::Range;

use pg_model::rules::{Merged, PathRules};
use pg_model::tree::FolderTree;

/// A folder name's sort key: siblings show in the order of their keys, ties broken by the folders' own keys. The desktop
/// makes it from the user's locale's collation (`pg_platform::collate`).
pub type NameKey = Box<dyn Fn(&[u8]) -> Vec<u8>>;

/// A visible row. [`Tree::row_of`] finds a folder's row by searching the rows, which are in the order they show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Visible {
    /// Every folder, with the subfolders: the folder `""`, recursive.
    All,
    /// The files directly in the drive roots: the folder `""`, not recursive. Shown only when there are some.
    DriveRoots,
    /// A node of the tree.
    Folder(usize),
}

/// What a row of the tree shows (the folder pane's `kind`): "All", "Drive roots", or a folder by its merged folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// "All", and a row the tree doesn't have.
    All,
    /// "Drive roots".
    DriveRoots,
    /// A folder: its merged folder, as the tree has it.
    Folder(Merged),
}

/// What a listing's folder is labelled as (the top bar, the save dialog): "All" or "Drive roots" for the empty folder, by the
/// tree's rule, and a folder, named by its own name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListingKind {
    /// The empty folder, with its subfolders.
    All,
    /// The empty folder, without them: the drive roots' own files.
    DriveRoots,
    /// Any other folder.
    Folder,
}

/// A toggle of a folder, before it is made: whether it opens, and the rows below its row that it inserts (opening) or
/// removes (closing).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toggle {
    /// Whether the folder is expanded (`true`) or collapsed.
    pub expand: bool,
    /// The rows of the tree the toggle covers.
    pub rows: Range<usize>,
}

/// The folder tree as shown: which folders are open, and the rows that follow from it.
pub struct Tree {
    tree: FolderTree,
    /// Per node.
    expanded: Vec<bool>,
    visible: Vec<Visible>,
    /// A folder key being looked up, kept from one lookup to the next.
    key: RefCell<Vec<u8>>,
    /// The order siblings show in, when the tree has one (`with_order`); `None`: the tree's own order.
    order: Option<NameKey>,
    /// Per node, the sort key of its name, made when a row first needs it (only the open folders' children need one).
    keys: RefCell<Vec<Option<Vec<u8>>>>,
}

impl Tree {
    /// Only "All", until the first tree, whose paths follow `rules`. Siblings show in the tree's own order.
    pub fn new(rules: PathRules) -> Tree {
        Tree {
            tree: FolderTree::empty(rules),
            expanded: Vec::new(),
            visible: vec![Visible::All],
            key: RefCell::default(),
            order: None,
            keys: RefCell::default(),
        }
    }

    /// [`Tree::new`], with siblings shown in the order of `order`'s keys of their names, ties broken by the folders' keys
    /// (the catalog's order, so two folders never tie in the rows).
    pub fn with_order(rules: PathRules, order: NameKey) -> Tree {
        Tree { order: Some(order), ..Tree::new(rules) }
    }
}

impl Tree {
    /// The folders, for their names, totals and children.
    pub fn folders(&self) -> &FolderTree {
        &self.tree
    }

    /// The visible rows, "All" first (then "Drive roots", when there are files in them).
    pub fn rows(&self) -> &[Visible] {
        &self.visible
    }

    /// The row a number shows, if it is a row.
    pub fn row(&self, row: usize) -> Option<Visible> {
        self.visible.get(row).copied()
    }

    /// Whether a folder is open (not, for a node outside the tree).
    pub fn is_expanded(&self, n: usize) -> bool {
        self.expanded.get(n).copied().unwrap_or(false)
    }

    /// Show a new tree. Open folders stay open (the background job reloads after every scan), as far as they are still
    /// there. With none open, single-child chains open from the top, so a folder whose only child holds the files
    /// shows its contents at once.
    pub fn replace(&mut self, tree: FolderTree) {
        let mut expanded = vec![false; tree.len()];
        let mut any = false;
        for (n, _) in self.expanded.iter().enumerate().filter(|&(_, &open)| open) {
            if let Some(open) = tree.find_key(self.tree.key(n)).and_then(|m| expanded.get_mut(m)) {
                *open = true;
                any = true;
            }
        }
        (self.tree, self.expanded) = (tree, expanded);
        *self.keys.borrow_mut() = vec![None; self.tree.len()];
        if !any {
            let mut parent = None;
            loop {
                let mut children = self.tree.children(parent);
                let (Some(only), None) = (children.next(), children.next()) else { break };
                let Some(open) = self.expanded.get_mut(only) else { break };
                *open = true;
                parent = Some(only);
            }
        }
        self.show_all();
    }

    /// The node of a folder (the empty folder is "All" or "Drive roots", not a node), in any case.
    pub fn find(&self, folder: &Merged) -> Option<usize> {
        self.tree.find(folder, &mut self.key.borrow_mut())
    }

    /// The row kind a listing's folder shows as, whether or not the row is shown: the empty folder is "All" with its
    /// subfolders, and "Drive roots" without them, which is the listing that is shown (the files directly in the drive
    /// roots, none of them when there are none: the label names the listing, not the row, so an empty grid is not called
    /// "All folders"). Any other folder is its node, `None` when the tree doesn't have it. The top bar's and the save
    /// dialog's labels follow this rule too.
    pub fn shown_as(&self, folder: &Merged, recursive: bool) -> Option<Visible> {
        if !folder.is_empty() {
            return Some(Visible::Folder(self.find(folder)?));
        }
        Some(if recursive { Visible::All } else { Visible::DriveRoots })
    }

    /// What a row shows: the folder of a node (merged, as the tree has it), "Drive roots", or "All" for a row the tree
    /// doesn't have.
    pub fn row_kind(&self, row: usize) -> RowKind {
        match self.row(row) {
            Some(Visible::Folder(n)) => RowKind::Folder(self.folders().merged(n)),
            Some(Visible::DriveRoots) => RowKind::DriveRoots,
            Some(Visible::All) | None => RowKind::All,
        }
    }

    /// The label kind of a listing's folder, as the tree names it ([`Tree::shown_as`]): the empty folder is "Drive roots" or
    /// "All" by the same rule, and any other folder is a folder, named by its own name.
    pub fn listing_kind(&self, folder: &Merged, recursive: bool) -> ListingKind {
        match (folder.is_empty(), self.shown_as(folder, recursive)) {
            (false, _) => ListingKind::Folder,
            (true, Some(Visible::DriveRoots)) => ListingKind::DriveRoots,
            (true, _) => ListingKind::All,
        }
    }

    /// The row a listing's folder shows on, if it shows: [`Tree::shown_as`] found among the visible rows. The empty
    /// folder's row is "All" (always), or "Drive roots" (when the drive roots hold files: with none there is no row, and
    /// the listing shows none). Recursion makes no other folder's row.
    pub fn row_of(&self, folder: &Merged, recursive: bool) -> Option<usize> {
        let row = self.shown_as(folder, recursive)?;
        self.visible.iter().position(|v| *v == row)
    }

    /// The row a row's folder sits in: the nearest row above it that is shallower. `None` for a top-level row, and for
    /// "All" and "Drive roots", which have none. The tree pins these above its top row while that row is scrolled past.
    pub fn parent_row(&self, row: usize) -> Option<usize> {
        let depth = self.depth_of_row(row)?;
        (0..row).rev().find(|&r| self.depth_of_row(r).is_some_and(|d| d < depth))
    }

    /// The rows a row sits in, outermost first: its parent row, that one's parent, down to a top-level folder (none for a
    /// top-level row, "All" and "Drive roots"). The tree pins them above its top row while that row is scrolled past.
    pub fn pinned_rows(&self, row: usize) -> Vec<usize> {
        let mut rows = Vec::new();
        let mut at = row;
        while let Some(parent) = self.parent_row(at) {
            rows.push(parent);
            at = parent;
        }
        rows.reverse();
        rows
    }

    /// Whether `ancestor` is one of the rows `row` sits in (see [`Tree::pinned_rows`]).
    pub fn is_ancestor_row(&self, ancestor: usize, row: usize) -> bool {
        self.pinned_rows(row).contains(&ancestor)
    }

    /// The depth of a row: a folder's depth; 0 for "All" and "Drive roots". `None` for no row.
    fn depth_of_row(&self, row: usize) -> Option<u32> {
        match *self.visible.get(row)? {
            Visible::Folder(n) => self.tree.node(n).map(|node| node.depth),
            Visible::All | Visible::DriveRoots => Some(0),
        }
    }

    /// The row the listed folder is highlighted on: its own row ([`Tree::row_of`]), or, under a collapsed folder, the
    /// nearest folder above it that shows. `None` when the tree doesn't have the folder at all.
    pub fn listed_row(&self, folder: &Merged, recursive: bool) -> Option<usize> {
        if let Some(row) = self.row_of(folder, recursive) {
            return Some(row);
        }
        let mut n = self.find(folder)?;
        loop {
            n = self.tree.parent(n)?;
            if let Some(row) = self.visible.iter().position(|v| *v == Visible::Folder(n)) {
                return Some(row);
            }
        }
    }

    /// A row's key: its kind, then (for a folder) its folder's key. The same for a row while its folder is in the tree, so
    /// the row can be found again after the rows change (the tree is shown again, or a folder above it opens). `None` for
    /// no row.
    pub fn key_of_row(&self, row: usize) -> Option<Vec<u8>> {
        Some(match *self.visible.get(row)? {
            Visible::All => vec![b'a'],
            Visible::DriveRoots => vec![b'r'],
            Visible::Folder(n) => {
                let mut key = vec![b'f'];
                key.extend_from_slice(self.tree.key(n));
                key
            }
        })
    }

    /// The row a key (see [`Tree::key_of_row`]) is shown on, if it is shown.
    pub fn row_of_key(&self, key: &[u8]) -> Option<usize> {
        let (kind, folder) = key.split_first()?;
        let row = match kind {
            b'a' => Visible::All,
            b'r' => Visible::DriveRoots,
            b'f' => Visible::Folder(self.tree.find_key(folder)?),
            _ => return None,
        };
        self.visible.iter().position(|v| *v == row)
    }

    /// What toggling the folder on `row` would do, without doing it: `None` for "All", for "Drive roots" and for a
    /// folder with no children.
    pub fn plan_toggle(&self, row: usize) -> Option<Toggle> {
        let Visible::Folder(n) = *self.visible.get(row)? else { return None };
        if !self.tree.has_children(n) {
            return None;
        }
        let below = self.shown_below(n);
        let at = row + 1;
        Some(Toggle { expand: !self.is_expanded(n), rows: at..at + below })
    }

    /// Opens or closes the folder on `row`, as [`Tree::plan_toggle`] says; nothing when there is nothing to toggle.
    pub fn toggle(&mut self, row: usize) {
        let Some(plan) = self.plan_toggle(row) else { return };
        let Some(Visible::Folder(n)) = self.visible.get(row).copied() else { return };
        let Some(open) = self.expanded.get_mut(n) else { return };
        *open = plan.expand;
        if plan.expand {
            // The rows shown under `n` when it is open (its children's own expansion is remembered).
            let mut below = Vec::with_capacity(plan.rows.len());
            self.visible_under(Some(n), &mut below);
            // The splice puts the rows in when it is dropped here: that is the effect wanted.
            drop(self.visible.splice(plan.rows.start..plan.rows.start, below));
        } else {
            // The drain takes the rows out when it is dropped here: that is the effect wanted.
            drop(self.visible.drain(plan.rows));
        }
    }

    /// Opens the folders above a listing's folder so it shows: its row ([`Tree::row_of`]), or `None` when there is no
    /// such folder.
    pub fn reveal(&mut self, folder: &Merged, recursive: bool) -> Option<usize> {
        if let Some(row) = self.row_of(folder, recursive) {
            return Some(row);
        }
        let n = self.find(folder)?;
        let mut above = self.tree.parent(n);
        while let Some(p) = above {
            if let Some(open) = self.expanded.get_mut(p) {
                *open = true;
            }
            above = self.tree.parent(p);
        }
        self.show_all();
        self.row_of(folder, recursive)
    }

    /// The visible rows from the expansion: "All", "Drive roots" when there are files in them, then the tree.
    fn show_all(&mut self) {
        let mut visible = core::mem::take(&mut self.visible);
        visible.clear();
        visible.push(Visible::All);
        if self.tree.root_files() > 0 {
            visible.push(Visible::DriveRoots);
        }
        self.visible_under(None, &mut visible);
        self.visible = visible;
    }

    /// The folders shown under `parent` (`None`: the top level), in the order their rows show: the tree's own order, or
    /// with a name order the keys of their names, ties broken by the folders' keys.
    fn shown_children(&self, parent: Option<usize>) -> Vec<usize> {
        let mut children: Vec<usize> = self.tree.children(parent).collect();
        let Some(order) = &self.order else { return children };
        {
            let mut keys = self.keys.borrow_mut();
            for &c in &children {
                if let Some(slot) = keys.get_mut(c).filter(|slot| slot.is_none()) {
                    *slot = Some(order(self.tree.name(c).as_bytes()));
                }
            }
        }
        let keys = self.keys.borrow();
        let key = |c: usize| keys.get(c).and_then(Option::as_deref);
        children.sort_by(|&a, &b| key(a).cmp(&key(b)).then_with(|| self.tree.key(a).cmp(self.tree.key(b))));
        children
    }

    /// The rows under `parent` (`None`: the top level): each folder, then, when it is open, the rows under it.
    fn visible_under(&self, parent: Option<usize>, out: &mut Vec<Visible>) {
        for c in self.shown_children(parent) {
            out.push(Visible::Folder(c));
            if self.is_expanded(c) {
                self.visible_under(Some(c), out);
            }
        }
    }

    /// How many rows lie under `n` as [`Tree::visible_under`] gives them, at the folders' current opening.
    fn shown_below(&self, n: usize) -> usize {
        self.shown_children(Some(n))
            .into_iter()
            .map(|c| 1 + if self.is_expanded(c) { self.shown_below(c) } else { 0 })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::{String, ToString};

    use super::*;
    use pg_model::location::Location;
    use pg_model::tree::TreeBuilder;

    /// A folder given as its Windows path text, as the catalog holds it: on volume 1 for `D:`, 2 for `E:`.
    fn at(text: &str) -> Location {
        let volume = if text.starts_with('E') { 2 } else { 1 };
        Location::new(volume, PathRules::Windows.parse(text).unwrap().parts)
    }

    /// A folder given as its Windows path text, merged.
    fn folder(text: &str) -> Merged {
        PathRules::Windows.merge(&PathRules::Windows.parse(text).unwrap())
    }

    /// The folders `D:\a`, `D:\a\b`, `D:\a\b\c`, `D:\a\d` and `D:\e` (merged: `a`, `a\b`, `a\b\c`, `a\d`, `e`), as
    /// nodes 0..5 in pre-order.
    fn tree() -> FolderTree {
        let mut b = TreeBuilder::with_capacity(PathRules::Windows, 5, 0, 0);
        for (id, path) in [(1, r"D:\a"), (2, r"D:\a\b"), (3, r"D:\a\b\c"), (4, r"D:\a\d"), (5, r"D:\e")] {
            b.add(id, &at(path), 1).unwrap();
        }
        b.build()
    }

    /// The visible rows as the merged paths they show (`""` for "All", `"/"` for "Drive roots").
    fn shown(t: &Tree) -> Vec<String> {
        let rules = t.folders().rules();
        t.rows()
            .iter()
            .map(|r| match *r {
                Visible::All => String::new(),
                Visible::DriveRoots => "/".to_string(),
                Visible::Folder(n) => rules.display_merged(&t.folders().merged(n)),
            })
            .collect()
    }

    /// `tree()`'s folders, with `count` files directly in `D:\` and in `E:\`.
    fn tree_with_roots(count: i64) -> FolderTree {
        let mut b = TreeBuilder::with_capacity(PathRules::Windows, 7, 0, 0);
        for (id, path) in [(1, r"D:\a"), (2, r"D:\a\b"), (3, r"D:\a\b\c"), (4, r"D:\a\d"), (5, r"D:\e")] {
            b.add(id, &at(path), 1).unwrap();
        }
        b.add(6, &at(r"D:\"), count).unwrap();
        b.add(7, &at(r"E:\"), count).unwrap();
        b.build()
    }

    /// With files in the drive roots, "Drive roots" is row 1: the folder `""` without subfolders, which neither
    /// toggles nor moves; with none, the row is not there and `""` is "All" either way.
    #[test]
    fn drive_roots_is_row_one_when_the_roots_hold_files() {
        let mut t = Tree::new(PathRules::Windows);
        t.replace(tree_with_roots(2));
        assert_eq!(shown(&t), ["", "/", "a", "e"]);
        assert_eq!(t.row(0), Some(Visible::All));
        assert_eq!(t.row(1), Some(Visible::DriveRoots));
        assert_eq!(t.folders().total(), 9);
        assert_eq!(t.folders().root_files(), 4);
        let all = Merged::default();
        assert_eq!(t.row_of(&all, true), Some(0));
        assert_eq!(t.row_of(&all, false), Some(1));
        assert_eq!(t.reveal(&all, false), Some(1));
        // Recursion makes no other folder's row.
        assert_eq!(t.row_of(&folder("e"), true), Some(3));
        assert_eq!(t.row_of(&folder("e"), false), Some(3));
        // Neither of the first two rows toggles; a folder below them toggles at its own row.
        assert_eq!(t.plan_toggle(0), None);
        assert_eq!(t.plan_toggle(1), None);
        t.toggle(1);
        assert_eq!(shown(&t), ["", "/", "a", "e"]);
        let plan = t.plan_toggle(2).unwrap();
        assert_eq!((plan.expand, plan.rows), (true, 3..5));
        t.toggle(2);
        assert_eq!(shown(&t), ["", "/", "a", r"a\b", r"a\d", "e"]);
        assert_eq!(t.reveal(&folder(r"a\b\c"), true), Some(4));

        // Without root files the row goes; the folder `""` is "All" with subfolders, and "Drive roots" without them, which
        // has no row to highlight here (the listing is empty).
        t.replace(tree_with_roots(0));
        assert_eq!(shown(&t)[..2], ["", "a"]);
        assert_eq!(t.row_of(&all, false), None);
        assert_eq!(t.row_of(&all, true), Some(0));
        assert_eq!(t.folders().total(), 5);
    }

    /// A row sits in its folders, outermost first; "All", "Drive roots" and a row the tree lacks sit in none. A row's kind is
    /// what it shows, and a listing's kind is its label.
    #[test]
    fn a_row_sits_in_its_folders_outermost_first_and_the_kinds_are_the_labels() {
        let mut t = Tree::new(PathRules::Windows);
        t.replace(tree_with_roots(2));
        // Open a, then a\b: the rows are All, Drive roots, a, a\b, a\b\c, a\d, e.
        t.toggle(2);
        t.toggle(3);
        assert_eq!(shown(&t), ["", "/", "a", r"a\b", r"a\b\c", r"a\d", "e"]);
        assert_eq!(t.pinned_rows(4), [2, 3]);
        assert_eq!(t.pinned_rows(5), [2]);
        assert!(t.pinned_rows(2).is_empty());
        assert!(t.pinned_rows(0).is_empty());
        assert!(t.pinned_rows(99).is_empty());
        assert!(t.is_ancestor_row(2, 4));
        assert!(t.is_ancestor_row(3, 4));
        assert!(!t.is_ancestor_row(4, 4));
        assert!(!t.is_ancestor_row(3, 5));
        assert_eq!(t.row_kind(0), RowKind::All);
        assert_eq!(t.row_kind(1), RowKind::DriveRoots);
        assert_eq!(t.row_kind(4), RowKind::Folder(folder(r"a\b\c")));
        assert_eq!(t.row_kind(99), RowKind::All);
        let all = Merged::default();
        assert_eq!(t.listing_kind(&all, true), ListingKind::All);
        assert_eq!(t.listing_kind(&all, false), ListingKind::DriveRoots);
        assert_eq!(t.listing_kind(&folder("e"), false), ListingKind::Folder);
        assert_eq!(t.listing_kind(&folder("nope"), false), ListingKind::Folder);
    }

    /// The label rule: the empty folder is "Drive roots" exactly without subfolders (the listing is the drive roots'
    /// files, whether there are any), and "All" with them; a folder is its node, and a folder the tree lacks is none.
    #[test]
    fn the_empty_folder_is_drive_roots_exactly_without_subfolders() {
        let all = Merged::default();
        let mut t = Tree::new(PathRules::Windows);
        t.replace(tree_with_roots(2));
        assert_eq!(t.shown_as(&all, true), Some(Visible::All));
        assert_eq!(t.shown_as(&all, false), Some(Visible::DriveRoots));
        assert_eq!(t.shown_as(&folder("e"), false), t.find(&folder("e")).map(Visible::Folder));
        assert_eq!(t.shown_as(&folder("nope"), false), None);
        // No root files: no "Drive roots" row, so the listing (empty) has no row to highlight, and its label is still
        // "Drive roots": the top bar never says "All folders" over an unchecked box and an empty grid.
        t.replace(tree_with_roots(0));
        assert_eq!(t.shown_as(&all, false), Some(Visible::DriveRoots));
        assert_eq!(t.row_of(&all, false), None);
        assert_eq!(t.row_of(&all, true), Some(0));
        assert_eq!(t.shown_as(&all, true), Some(Visible::All));
    }

    #[test]
    fn folders_open_and_close_and_their_rows_follow() {
        let mut t = Tree::new(PathRules::Windows);
        assert_eq!(shown(&t), [""]);
        t.replace(tree());
        // Two top-level folders, so nothing opens by itself.
        assert_eq!(shown(&t), ["", "a", "e"]);
        // Opening `a` (row 1) shows its two children.
        let plan = t.plan_toggle(1).unwrap();
        assert_eq!((plan.expand, plan.rows), (true, 2..4));
        t.toggle(1);
        assert_eq!(shown(&t), ["", "a", r"a\b", r"a\d", "e"]);
        // `b` opens too, and keeps its state while `a` closes: closing `a` takes `b`, `c` and `d` (three rows).
        t.toggle(2);
        assert_eq!(shown(&t).len(), 6);
        let plan = t.plan_toggle(1).unwrap();
        assert_eq!((plan.expand, plan.rows), (false, 2..5));
        t.toggle(1);
        assert_eq!(shown(&t), ["", "a", "e"]);
        t.toggle(1);
        assert_eq!(shown(&t), ["", "a", r"a\b", r"a\b\c", r"a\d", "e"]);
        // "All", a folder with no children, and a row past the end don't toggle.
        assert_eq!(t.plan_toggle(0), None);
        assert_eq!(t.plan_toggle(4), None);
        assert_eq!(t.plan_toggle(99), None);
        t.toggle(99);
        assert_eq!(shown(&t).len(), 6);
    }

    #[test]
    fn a_rows_parent_is_the_shallower_row_above_it() {
        let mut t = Tree::new(PathRules::Windows);
        t.replace(tree());
        t.toggle(1);
        t.toggle(2);
        // All, a, a\b, a\b\c, a\d, e: `c`'s parent is `b`, `b`'s is `a`, `d`'s is `a`; a top-level folder and "All" have none.
        assert_eq!(shown(&t), ["", "a", r"a\b", r"a\b\c", r"a\d", "e"]);
        assert_eq!(t.parent_row(3), Some(2));
        assert_eq!(t.parent_row(2), Some(1));
        assert_eq!(t.parent_row(4), Some(1));
        assert_eq!(t.parent_row(1), None);
        assert_eq!(t.parent_row(5), None);
        assert_eq!(t.parent_row(0), None);
        assert_eq!(t.parent_row(99), None);
    }

    #[test]
    fn the_listed_folder_highlights_its_nearest_shown_folder_above_when_it_is_hidden() {
        let mut t = Tree::new(PathRules::Windows);
        t.replace(tree());
        // `a\b\c` is hidden under the closed `a`: the highlight is on `a`, its nearest shown folder above.
        assert_eq!(t.listed_row(&folder(r"a\b\c"), false), Some(1));
        t.toggle(1);
        // Open `a`, `b` is shown and closed: the highlight moves to `b`.
        assert_eq!(t.listed_row(&folder(r"a\b\c"), false), Some(2));
        t.toggle(2);
        // Open `b`: the folder has its own row now.
        assert_eq!(t.listed_row(&folder(r"a\b\c"), false), Some(3));
        assert_eq!(t.listed_row(&folder(r"a\b\c"), false), t.row_of(&folder(r"a\b\c"), false));
        // A folder the tree doesn't have has no highlight; "All" and "Drive roots" are their own rows.
        assert_eq!(t.listed_row(&folder("nope"), false), None);
        assert_eq!(t.listed_row(&Merged::default(), true), Some(0));
    }

    #[test]
    fn a_rows_key_finds_the_row_again_after_the_rows_change() {
        let mut t = Tree::new(PathRules::Windows);
        t.replace(tree());
        t.toggle(1);
        // All, a, a\b, a\d, e: `e` is row 4, and its key finds it.
        let e = t.key_of_row(4).unwrap();
        assert_eq!(t.row_of_key(&e), Some(4));
        // Closing `a` moves `e` up to row 2: the same key finds it there.
        t.toggle(1);
        assert_eq!(t.row_of_key(&e), Some(2));
        // `a\b` has no row while `a` is closed, and its key finds it again once `a` opens.
        t.toggle(1);
        let b = t.key_of_row(2).unwrap();
        t.toggle(1);
        assert_eq!(t.row_of_key(&b), None);
        t.toggle(1);
        assert_eq!(t.row_of_key(&b), Some(2));
        // A key of no kind, and an empty key, have no row; "All" keeps its kind; a row past the end has no key.
        assert_eq!(t.row_of_key(b"zz"), None);
        assert_eq!(t.row_of_key(b""), None);
        assert_eq!(t.row_of_key(&t.key_of_row(0).unwrap()), Some(0));
        assert_eq!(t.key_of_row(99), None);
        // "Drive roots" has no row here (no files in the drive roots), so its key has none either.
        assert_eq!(t.row_of_key(b"r"), None);
    }

    #[test]
    fn reveal_opens_the_folders_above_and_gives_its_row() {
        let mut t = Tree::new(PathRules::Windows);
        t.replace(tree());
        assert_eq!(t.reveal(&folder(r"a\b\c"), true), Some(3));
        assert_eq!(shown(&t), ["", "a", r"a\b", r"a\b\c", r"a\d", "e"]);
        // Any case; a folder that isn't there; "All" with subfolders. Without subfolders the drive roots hold no files here,
        // so "Drive roots" has no row, and the listing shows none (UI-055).
        assert_eq!(t.row_of(&folder(r"A\D"), false), Some(4));
        assert_eq!(t.reveal(&folder("nope"), true), None);
        assert_eq!(t.reveal(&Merged::default(), true), Some(0));
        assert_eq!(t.reveal(&Merged::default(), false), None);
    }

    #[test]
    fn an_open_folder_stays_open_in_a_new_tree() {
        let mut t = Tree::new(PathRules::Windows);
        t.replace(tree());
        t.toggle(1);
        t.replace(tree());
        assert_eq!(shown(&t), ["", "a", r"a\b", r"a\d", "e"]);
        assert!(t.is_expanded(0));
    }

    // A folder whose name has a lone surrogate is opened by its row, and it reveals that row: the folder it opens is its
    // own parts, exactly (no text stands in for the name).
    #[test]
    fn a_folder_with_a_lone_surrogate_opens_and_reveals_by_its_row() {
        let rules = PathRules::Windows;
        let odd = pg_model::name::Name::from_wide(&[0x61, 0xD800]);
        let mut b = TreeBuilder::with_capacity(rules, 2, 0, 0);
        b.add(1, &Location::new(1, vec![odd.clone()]), 1).unwrap();
        let mut t = Tree::new(PathRules::Windows);
        t.replace(b.build());
        let Some(Visible::Folder(node)) = t.row(1) else { panic!("the folder's row") };
        let opened = t.folders().merged(node);
        assert_eq!(opened, Merged::from(vec![odd]));
        assert_eq!(t.reveal(&opened, true), Some(1));
    }

    /// With a name order, siblings show in its keys' order (here inverted, so `e` before `a` and `a\d` before `a\b`), the
    /// rows under a folder follow it, and each folder's row is found by the folder.
    #[test]
    fn siblings_show_in_the_name_order_and_each_row_is_found_by_its_folder() {
        let inverted: NameKey = Box::new(|name: &[u8]| name.iter().map(|b| 255 - b).collect());
        let mut t = Tree::with_order(PathRules::Windows, inverted);
        t.replace(tree());
        assert_eq!(shown(&t), ["", "e", "a"]);
        // Opening `a` (row 2) shows its children in the order too.
        t.toggle(2);
        assert_eq!(shown(&t), ["", "e", "a", r"a\d", r"a\b"]);
        // Opening `a\b` (row 4) shows `a\b\c` beneath it, and `a\d` stays a leaf.
        t.toggle(4);
        assert_eq!(shown(&t), ["", "e", "a", r"a\d", r"a\b", r"a\b\c"]);
        for (row, text) in [(1, r"D:\e"), (2, r"D:\a"), (3, r"D:\a\d"), (4, r"D:\a\b"), (5, r"D:\a\b\c")] {
            assert_eq!(t.row_of(&folder(text), false), Some(row), "{text}");
        }
        // Closing `a` takes its three rows below it, whatever order they showed in.
        let plan = t.plan_toggle(2).unwrap();
        assert_eq!((plan.expand, plan.rows), (false, 3..6));
        t.toggle(2);
        assert_eq!(shown(&t), ["", "e", "a"]);
    }

    /// With the same tree and no name order, the rows are the tree's own pre-order, as before.
    #[test]
    fn without_a_name_order_siblings_show_in_the_tree_order() {
        let mut t = Tree::new(PathRules::Windows);
        t.replace(tree());
        assert_eq!(shown(&t), ["", "a", "e"]);
        t.toggle(1);
        assert_eq!(shown(&t), ["", "a", r"a\b", r"a\d", "e"]);
    }
}
