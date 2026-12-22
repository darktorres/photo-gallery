//! The subtree primitives the walk's ends and the paged passes build on: the folders of a root read a page at a time in
//! `path_key` order (`FolderPages`), the skipped folders of a walk merged with them (`SkipMerge`, over the walk's skip set
//! as `note_skips` writes it), the same set held in RAM for the pairing (`SkipCover`), and the driver every paged pass runs
//! (`paged`). Each keeps a fixed amount in RAM: a page, or one key, whatever the library holds (`SkipCover` is as large as the
//! walk's skip list, which the caller already holds).
//!
//! The folder order is `folders.path_key`, a unique index, and the subtree of a folder is the key range `under_range!`
//! names (`types::under_params`). A folder's key is a prefix of its subfolders' keys, and nothing else is, so "the skipped
//! subtrees that hold a folder" and "the ancestors of that folder" are the same thing: `SkipMerge::reseed` relies on it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params};

use pg_model::location::Location;
use pg_model::num::count_u64;
use pg_model::rules::PathRules;

use crate::convert::identity_to_sql;
use crate::error::{Error, Result};
use crate::keyset::{Dir, KeySeek};
use crate::types::{Skip, SkipReason, Subtree, stored_location, under_params};

/// The folders a `FolderPages` page reads, at most.
pub(crate) const FOLDER_PAGE: usize = 4096;

/// The skipped subtrees a `SkipMerge` reads at a time.
pub(crate) const SKIP_PAGE: usize = 256;

/// A key read back from a stored BLOB column (`path_key`), as the bytes it is compared by. SQLite orders BLOBs by `memcmp`
/// and then by length, which is `Vec<u8>`'s order, so the database's order and the merge's agree.
fn key_bytes(value: &Value) -> Result<Vec<u8>> {
    match value {
        Value::Blob(bytes) => Ok(bytes.clone()),
        _ => Err(Error::Stored { what: "a folder's path key is not a blob" }),
    }
}

/// The folders of a root's subtree (the root itself and every folder below it) in `path_key` order, one page at a time.
/// It replaces the `Vec` of folder ids that `types::folders_under` builds: each page is one read of the subtree's range
/// and of the keys after the page before, so the pages are index ranges and nothing is sorted or held.
pub(crate) struct FolderPages<'c> {
    conn: &'c Connection,
    keys: KeySeek,
    subtree: Subtree,
    page: usize,
    /// The key of the last folder returned: the next page is after it.
    last: Option<Vec<Value>>,
    /// Whether the last page read was empty.
    done: bool,
}

impl<'c> FolderPages<'c> {
    /// The folders of `root`'s subtree under `rules`, read `page` at a time.
    pub(crate) fn new(conn: &'c Connection, rules: PathRules, root: &Location, page: usize) -> FolderPages<'c> {
        FolderPages {
            conn,
            keys: KeySeek::single("path_key", Dir::Asc),
            subtree: under_params(rules, root),
            page,
            last: None,
            done: false,
        }
    }

    /// The folders of `root`'s subtree whose path keys are after `after` (a folder's key, as an earlier page returned it), read
    /// `page` at a time: where a removal's drive resumes after the folder it finished last.
    pub(crate) fn after(
        conn: &'c Connection,
        rules: PathRules,
        root: &Location,
        page: usize,
        after: &[u8],
    ) -> FolderPages<'c> {
        let mut pages = FolderPages::new(conn, rules, root, page);
        pages.last = Some(vec![Value::Blob(after.to_vec())]);
        pages
    }

    /// The next page: each folder's path key and id, in key order. Empty at the end, and after it.
    pub(crate) fn next_page(&mut self) -> Result<Vec<(Vec<u8>, i64)>> {
        if self.done {
            return Ok(Vec::new());
        }
        let upper = self.subtree.upper.clone().map_or(Value::Null, Value::Blob);
        let base = [Value::Blob(self.subtree.key.clone()), upper];
        let rows = self.keys.next_page(
            self.conn,
            "SELECT path_key, id FROM folders",
            under_range!(),
            &base,
            self.last.as_deref(),
            self.page,
            |r| r.get::<_, i64>(1),
        )?;
        if rows.is_empty() {
            self.done = true;
            return Ok(Vec::new());
        }
        let mut out = Vec::with_capacity(rows.len());
        for (key, id) in rows {
            // The first value of a row is its path key (the keyset's first column); a row always has one.
            out.push((key_bytes(key.first().unwrap_or(&Value::Null))?, id));
            self.last = Some(key);
        }
        Ok(out)
    }
}

/// What a subtree folded so far covers, of the keys from the current one up: the keys below an upper bound, or all of them
/// (a subtree with no key above it, the POSIX root's).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Reach {
    Below(Vec<u8>),
    Everything,
}

impl Reach {
    /// Folds in a subtree whose upper bound is `upper` (`None`: no key lies above it).
    fn fold(&mut self, upper: Option<Vec<u8>>) {
        let folded = match (std::mem::replace(self, Reach::Below(Vec::new())), upper) {
            (Reach::Everything, _) | (_, None) => Reach::Everything,
            (Reach::Below(a), Some(b)) => Reach::Below(a.max(b)),
        };
        *self = folded;
    }

    fn covers(&self, key: &[u8]) -> bool {
        match self {
            Reach::Everything => true,
            Reach::Below(upper) => key < upper.as_slice(),
        }
    }
}

/// Which rows of the walk's skip set (`temp.scan_skips`, [`note_skips`]) a [`SkipMerge`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SkipSet {
    /// Every skipped folder, whatever the reason: the folders the sweep does not judge.
    All,
    /// The folders the walk could not read or mount-refused: what lies below one was never looked at, so the folder
    /// ledger's rows there are not known to be resolved (`ScanLease::mark_missing`'s ledger sweep). A reparse folder is not
    /// one: what lies below it can be resolved while it is one.
    Failures,
}

impl SkipSet {
    /// The condition of the rows this set reads, over `temp.scan_skips`.
    fn filter(self) -> &'static str {
        match self {
            SkipSet::All => "1",
            SkipSet::Failures => "failure = 1",
        }
    }
}

/// Writes the walk's skip list `skipped` (the caller's `Skip`s, as `ScanLease::mark_missing` and the pairing take them) into
/// `temp.scan_skips`, the set a [`SkipMerge`] reads. The list is the caller's contract, and it is not the folder ledger: a
/// reparse folder has no ledger row, and a caller may skip a folder the ledger does not hold. So the set is written from
/// the list itself, one row per skipped folder, keyed by its path key, with `failure` set for the two reasons a ledger row
/// records. Temporary tables only, so no catalog write lock is taken (as `ScanLease::mark_seen` does).
pub(crate) fn note_skips(conn: &Connection, rules: PathRules, skipped: &[Skip]) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    {
        let _statement = pg_span::in_statement("DELETE FROM temp.scan_skips (note_skips)");
        tx.execute_batch("DELETE FROM temp.scan_skips")?;
    }
    {
        let mut insert = tx.prepare_cached(
            "INSERT OR IGNORE INTO temp.scan_skips(path_key, volume, path, failure) VALUES (?1, ?2, ?3, ?4)",
        )?;
        let mut ignored = 0_usize;
        for skip in skipped {
            let failure = matches!(skip.reason, SkipReason::Unreadable | SkipReason::RefusedMount);
            let location = &skip.location;
            let added = insert.execute(params![
                rules.location_key(location),
                identity_to_sql(location.volume()),
                rules.join(location.place()),
                failure
            ])?;
            // A folder already in the set (listed again under the rules' folding) is ignored: zero rows, and logged.
            if added == 0 {
                ignored += 1;
            }
        }
        tracing::debug!(listed = skipped.len(), ignored, "skipped folders written to the walk's set");
    }
    tx.commit()?;
    Ok(())
}

/// The skipped set of a walk merged with the folders, in key order: `skipped(key)` says whether the folder with that path
/// key is one the walk could not list, so a pass that judges rows by folder (`mark_missing`'s sweep) needs no set of its
/// own. The subtrees are read from the walk's skip set (`temp.scan_skips`, written by [`note_skips`]), a page at a time, in
/// the order of their keys; each skipped folder's subtree is what the walk never looked into.
///
/// Folder keys must come in non-decreasing order, from the start or from the last `reseed`. The state is one page of rows
/// (`SKIP_PAGE`) and one reach, whatever the library holds.
pub(crate) struct SkipMerge<'c> {
    conn: &'c Connection,
    rules: PathRules,
    set: SkipSet,
    keys: KeySeek,
    /// The skipped subtrees read and not yet folded, in key order: each one's key and upper bound.
    page: Vec<(Vec<u8>, Option<Vec<u8>>)>,
    /// The next of `page` to fold.
    next: usize,
    /// The key of the last row read: the next page is the rows after it.
    last: Option<Vec<Value>>,
    /// Whether every row after `last` has been read.
    exhausted: bool,
    /// The keys the subtrees folded so far cover.
    reach: Reach,
}

impl<'c> SkipMerge<'c> {
    /// The skipped set `set` of the walk, from the start of the keys: no subtree folded, every row still to read.
    pub(crate) fn new(conn: &'c Connection, rules: PathRules, set: SkipSet) -> SkipMerge<'c> {
        SkipMerge {
            conn,
            rules,
            set,
            keys: KeySeek::single("path_key", Dir::Asc),
            page: Vec::new(),
            next: 0,
            last: None,
            exhausted: false,
            reach: Reach::Below(Vec::new()),
        }
    }

    /// Whether the folder with path key `key` is in the skipped set. The keys must not decrease between calls, except
    /// across a `reseed`.
    pub(crate) fn skipped(&mut self, key: &[u8]) -> Result<bool> {
        loop {
            if self.next == self.page.len() {
                if self.exhausted {
                    break;
                }
                self.refill()?;
                if self.page.is_empty() {
                    break;
                }
                continue;
            }
            let Some((start, upper)) = self.page.get(self.next) else { break };
            // The subtrees start in key order: the first one that starts after `key` holds it not, and nor does any later one.
            if start.as_slice() > key {
                break;
            }
            self.reach.fold(upper.clone());
            self.next += 1;
        }
        Ok(self.reach.covers(key))
    }

    /// Reads the next page of skipped subtrees, after the last row read. An empty page is the end of the rows.
    fn refill(&mut self) -> Result<()> {
        let rows = self.keys.next_page(
            self.conn,
            "SELECT path_key, volume, path FROM temp.scan_skips",
            self.set.filter(),
            &[],
            self.last.as_deref(),
            SKIP_PAGE,
            |r| Ok((r.get::<_, i64>(1)?, r.get::<_, Vec<u8>>(2)?)),
        )?;
        self.page.clear();
        self.next = 0;
        if rows.is_empty() {
            self.exhausted = true;
            return Ok(());
        }
        for (key, (serial, bytes)) in rows {
            let subtree = under_params(self.rules, &stored_location(self.rules, serial, &bytes)?);
            self.page.push((subtree.key, subtree.upper));
            self.last = Some(key);
        }
        Ok(())
    }

    /// Makes the merge answer for the folders at or after `cursor`, whatever it folded before. A skipped subtree that
    /// starts before `cursor` and holds a folder at or after it also holds `cursor`, so it is one of `cursor`'s ancestors
    /// or `cursor` itself: those are looked up by their keys, one read per level (O(depth)). The rows read after are those
    /// whose keys are after `cursor`'s, as the merge reads them.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the walk's ends that reseed the merge are not in the product yet; the tests drive it"
        )
    )]
    pub(crate) fn reseed(&mut self, cursor: &Location) -> Result<()> {
        self.reach = Reach::Below(Vec::new());
        let sql = format!("SELECT volume, path FROM temp.scan_skips WHERE path_key = ?1 AND {}", self.set.filter());
        let mut depth = cursor.parts().len();
        loop {
            let ancestor = Location::new(cursor.volume(), cursor.parts().iter().take(depth).cloned().collect());
            let key = self.rules.location_key(&ancestor);
            let row: Option<(i64, Vec<u8>)> =
                self.conn.prepare_cached(&sql)?.query_row(params![key], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
            if let Some((serial, bytes)) = row {
                let subtree = under_params(self.rules, &stored_location(self.rules, serial, &bytes)?);
                self.reach.fold(subtree.upper);
            }
            if depth == 0 {
                break;
            }
            depth -= 1;
        }
        self.page.clear();
        self.next = 0;
        self.exhausted = false;
        self.last = Some(vec![Value::Blob(self.rules.location_key(cursor))]);
        Ok(())
    }
}

/// The skipped set of a walk held in RAM as its subtrees: `covers(key)` says whether the folder with that path key is in
/// one. It is built from the caller's `Skip`s, so it is as large as that list and not the library, and it answers a folder
/// by its key in O(log skips). The pairing uses it, for the folders of the rows it reads in id order, which no merge
/// over keys could follow.
pub(crate) struct SkipCover {
    /// Each subtree's start key, in key order.
    starts: Vec<Vec<u8>>,
    /// What the subtrees up to and including each one cover (`reach[i]` folds subtrees `0..=i`).
    reach: Vec<Reach>,
}

impl SkipCover {
    /// The skipped set of the skip list `skipped` under `rules`.
    pub(crate) fn new(rules: PathRules, skipped: &[Skip]) -> SkipCover {
        let mut subtrees: Vec<Subtree> = skipped.iter().map(|s| under_params(rules, &s.location)).collect();
        subtrees.sort_by(|a, b| a.key.cmp(&b.key));
        let mut reach = Reach::Below(Vec::new());
        let mut cover =
            SkipCover { starts: Vec::with_capacity(subtrees.len()), reach: Vec::with_capacity(subtrees.len()) };
        for subtree in subtrees {
            reach.fold(subtree.upper);
            cover.starts.push(subtree.key);
            cover.reach.push(reach.clone());
        }
        cover
    }

    /// Whether the folder with path key `key` is in the skipped set: some subtree starts at or before it and reaches past it.
    pub(crate) fn covers(&self, key: &[u8]) -> bool {
        let folded = self.starts.partition_point(|start| start.as_slice() <= key);
        folded.checked_sub(1).and_then(|i| self.reach.get(i)).is_some_and(|reach| reach.covers(key))
    }
}

/// What a `paged` run did: the rows it applied, and whether a stop ended it before the last page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "returned by `paged`, which the paged passes in the product do not call yet; the tests drive it"
    )
)]
pub(crate) struct Walk {
    /// The rows applied.
    pub(crate) rows: u64,
    /// Whether the stop flag ended the run.
    pub(crate) stopped: bool,
}

/// The driver of a paged pass. `read_page` reads the page after its cursor (`None` before the first page, or `start`'s
/// position), `apply_write` takes the page's items (one call per page, so the caller can commit a page in one transaction),
/// and the cursor moves to the page's last key. The run ends when a page is empty, or when `stop` is set between pages: the
/// flag is checked before each read, so a page that was read is always applied whole.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the paged passes in the product do not call it yet; the tests drive it")
)]
pub(crate) fn paged<K: Clone, T>(
    stop: &Arc<AtomicBool>,
    start: Option<K>,
    mut read_page: impl FnMut(Option<&K>) -> Result<Vec<(K, T)>>,
    mut apply_write: impl FnMut(Vec<T>) -> Result<()>,
) -> Result<Walk> {
    let mut cursor = start;
    let mut rows: u64 = 0;
    loop {
        if stop.load(Ordering::SeqCst) {
            return Ok(Walk { rows, stopped: true });
        }
        let page = read_page(cursor.as_ref())?;
        let Some(last) = page.last().map(|(key, _)| key.clone()) else {
            return Ok(Walk { rows, stopped: false });
        };
        rows += count_u64(page.len());
        apply_write(page.into_iter().map(|(_, item)| item).collect())?;
        cursor = Some(last);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    use crate::browse::fixtures::spelled;
    use crate::core::Catalog;
    use crate::fixture::raw;
    use crate::fixture::{self, File, state};
    use crate::keyset::Key;
    use crate::roots::ensure_seen;
    use crate::test_support::{p, rooted};
    use crate::types::{folders_under, skipped_folders};
    use pg_model::ids::{FileId, FolderId};

    /// The test library: `D:\r` (from `rooted`), `E:\s` and `\\srv\share\u`, with folders below and beside each, in
    /// names that are prefixes of one another's (`a` and `a2`, `b` and `bb`, `r` and `rr`), so a key that is a prefix of
    /// another's (which the keys must never be) would show.
    fn library(rules: PathRules) -> Catalog {
        let c = rooted(rules);
        for root in [r"E:\s", r"\\srv\share\u"] {
            assert!(c.add_root(&p(rules, root)).unwrap());
        }
        let folders = [
            (1, r"D:\r"),
            (2, r"D:\r\a"),
            (3, r"D:\r\a\x"),
            (4, r"D:\r\a2"),
            (5, r"D:\r\b"),
            (6, r"D:\r\b\c"),
            (7, r"D:\r\bb"),
            (8, r"D:\r\bb\c"),
            (9, r"D:\rr"),
            (10, r"D:\r\d\e"),
            (11, r"E:\s"),
            (12, r"E:\s\q"),
            (13, r"E:\s\q\w"),
            (14, r"E:\s\t"),
            (15, r"\\srv\share\u"),
            (16, r"\\srv\share\u\k"),
            (17, r"\\srv\share\u\kk"),
        ];
        for (id, text) in folders {
            state::add_folder(&c, id, &spelled(rules, text)).unwrap();
        }
        c
    }

    /// The walk's skips: each folder of `failed` with its reason, as the walk's skip list holds them.
    fn skips(rules: PathRules, failed: &[(&str, SkipReason)]) -> Vec<Skip> {
        failed.iter().map(|&(text, reason)| Skip { location: p(rules, text), reason }).collect()
    }

    /// The locations of every folder, by id.
    fn folder_paths(c: &Catalog, rules: PathRules) -> BTreeMap<i64, Location> {
        raw::rows_of(c, "SELECT fo.id, v.serial, fo.path FROM folders fo JOIN volumes v ON v.id = fo.volume", [], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Vec<u8>>(2)?))
        })
        .into_iter()
        .map(|(id, serial, bytes)| (id, crate::types::stored_location(rules, serial, &bytes).unwrap()))
        .collect()
    }

    /// Every folder of `root`'s subtree from `FolderPages` at `page` rows a page, concatenated: (key, id) in order.
    fn pages_of(c: &Catalog, rules: PathRules, root: &Location, page: usize) -> Vec<(Vec<u8>, i64)> {
        let mut pages = FolderPages::new(&c.conn, rules, root, page);
        let mut out = Vec::new();
        loop {
            let next = pages.next_page().unwrap();
            if next.is_empty() {
                return out;
            }
            out.extend(next);
        }
    }

    fn oracle_ids(c: &Catalog, sql: &str, params: &[Value]) -> Vec<i64> {
        let mut stmt = c.conn.prepare(sql).unwrap();
        stmt.query_map(rusqlite::params_from_iter(params.iter()), |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<i64>>>()
            .unwrap()
    }

    #[test]
    fn folder_pages_drain_equal_the_order_by_and_the_folders_under_at_every_page_size() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let c = library(rules);
            for root in [r"D:\r", r"E:\s", r"\\srv\share\u"] {
                let root = p(rules, root);
                let subtree = under_params(rules, &root);
                let upper = subtree.upper.clone().map_or(Value::Null, Value::Blob);
                let params = [Value::Blob(subtree.key), upper];
                let want = oracle_ids(
                    &c,
                    concat!("SELECT id FROM folders WHERE ", under_range!(), " ORDER BY path_key"),
                    &params,
                );
                let mut in_ram = folders_under(&c.conn, rules, &root).unwrap();
                in_ram.sort_unstable();
                let mut sorted = want.clone();
                sorted.sort_unstable();
                assert_eq!(sorted, in_ram, "the range is the Vec's set");
                for page in [1, 2, 7, 1024] {
                    let got: Vec<i64> = pages_of(&c, rules, &root, page).into_iter().map(|(_, id)| id).collect();
                    assert_eq!(got, want, "{rules:?} root {root:?} page {page}");
                }
            }
        }
    }

    #[test]
    fn folder_pages_are_drive_exact_and_key_ordered() {
        let rules = PathRules::Windows;
        let c = library(rules);
        let paths = folder_paths(&c, rules);
        let root = p(rules, r"D:\r");
        let got = pages_of(&c, rules, &root, 2);
        assert!(got.windows(2).all(|w| w[0].0 < w[1].0), "keys strictly increase");
        assert!(got.iter().all(|(_, id)| paths[id].parts().first().is_some_and(|x| x.as_bytes() == b"r")));
        assert!(got.iter().all(|(_, id)| paths[id].volume() == root.volume()), "on the root's volume");
        assert!(!got.iter().any(|(_, id)| *id == 9), "D:\\rr is a sibling of the root's name, not below it");
        assert!(!got.iter().any(|(_, id)| *id == 11), "E:\\s is another drive's");
    }

    /// `FolderPages::after` reads the folders after a key a page returned: the rest of the subtree, page by page.
    #[test]
    fn folder_pages_after_a_key_are_the_rest_of_the_subtree() {
        let rules = PathRules::Windows;
        let c = library(rules);
        let root = p(rules, r"D:\r");
        let all = pages_of(&c, rules, &root, 3);
        for cut in 0..all.len() {
            let mut rest = FolderPages::after(&c.conn, rules, &root, 2, &all[cut].0);
            let mut got = Vec::new();
            loop {
                let next = rest.next_page().unwrap();
                if next.is_empty() {
                    break;
                }
                got.extend(next);
            }
            assert_eq!(got, all[cut + 1..], "after the folder at {cut}");
        }
    }

    #[test]
    fn skip_merge_equals_the_skip_set_for_every_root_and_after_every_reseed() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let c = library(rules);
            let skipped = skips(
                rules,
                &[
                    (r"D:\r\a", SkipReason::Unreadable),
                    (r"D:\r\a\x", SkipReason::RefusedMount),
                    (r"D:\r\b\c", SkipReason::Reparse),
                    (r"E:\s\q", SkipReason::Unreadable),
                    (r"\\srv\share\u\k", SkipReason::RefusedMount),
                ],
            );
            ensure_seen(&c.conn).unwrap();
            note_skips(&c.conn, rules, &skipped).unwrap();
            let paths = folder_paths(&c, rules);
            for root in [r"D:\r", r"E:\s", r"\\srv\share\u"] {
                let root = p(rules, root);
                let folders = pages_of(&c, rules, &root, 3);
                let want: BTreeSet<i64> = skipped_folders(&c.conn, rules, &skipped).unwrap();
                let expected = |id: i64| want.contains(&id);
                // A Vec-free cross-check: the skipped subtrees' own paths.
                for (_, id) in &folders {
                    let by_path = skipped.iter().any(|s| rules.location_under(&paths[id], &s.location));
                    assert_eq!(by_path, expected(*id), "{rules:?}: folder {id} against its skip subtrees");
                }
                // One pass from the start.
                let mut merge = SkipMerge::new(&c.conn, rules, SkipSet::All);
                for (key, id) in &folders {
                    assert_eq!(merge.skipped(key).unwrap(), expected(*id), "{rules:?} folder {id}, one pass");
                }
                // A reseed to every folder: from there on the merge answers as the set does, whatever it had folded.
                for (i, (_, cursor_id)) in folders.iter().enumerate() {
                    merge.reseed(&paths[cursor_id]).unwrap();
                    for (key, id) in &folders[i..] {
                        assert_eq!(merge.skipped(key).unwrap(), expected(*id), "{rules:?} after reseed to {cursor_id}");
                    }
                }
                // A reseed to a path that is no folder of the catalog: the folders at or after its key.
                for text in [r"D:\r\a\zz", r"D:\r\b\cc", r"D:\r\a2\x", r"\\srv\share\u\kz"] {
                    let cursor = p(rules, text);
                    let cursor_key = rules.location_key(&cursor);
                    merge.reseed(&cursor).unwrap();
                    for (key, id) in folders.iter().filter(|(key, _)| *key >= cursor_key) {
                        assert_eq!(
                            merge.skipped(key).unwrap(),
                            expected(*id),
                            "{rules:?} after reseed to {text}: {id}"
                        );
                    }
                }
            }
        }
    }

    /// The ledger's sweep reads the failures only: a reparse folder is skipped by the sweep, and is not a failure below
    /// which the ledger's rows stay.
    #[test]
    fn the_failures_set_leaves_out_the_reparse_folders() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let c = library(rules);
            let skipped = skips(
                rules,
                &[
                    (r"D:\r\a", SkipReason::Unreadable),
                    (r"D:\r\b", SkipReason::Reparse),
                    (r"E:\s\q", SkipReason::RefusedMount),
                ],
            );
            ensure_seen(&c.conn).unwrap();
            note_skips(&c.conn, rules, &skipped).unwrap();
            let failures: Vec<Skip> = skipped.iter().filter(|s| s.reason != SkipReason::Reparse).cloned().collect();
            let want: BTreeSet<i64> = skipped_folders(&c.conn, rules, &failures).unwrap();
            let folders = pages_of(&c, rules, &p(rules, r"D:\r"), 4);
            let mut merge = SkipMerge::new(&c.conn, rules, SkipSet::Failures);
            for (key, id) in &folders {
                assert_eq!(merge.skipped(key).unwrap(), want.contains(id), "{rules:?} folder {id}");
            }
            // The reparse folder `D:\r\b` (and `D:\r\b\c` below it) is not in the failures' set.
            assert!(!want.contains(&5) && !want.contains(&6));
        }
    }

    /// The RAM cover answers each folder as the skip set does, for every folder of the library.
    #[test]
    fn skip_cover_equals_the_skip_set_for_every_folder() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let c = library(rules);
            let skipped = skips(
                rules,
                &[
                    (r"D:\r\a", SkipReason::Unreadable),
                    (r"D:\r\a\x", SkipReason::RefusedMount),
                    (r"D:\r\b\c", SkipReason::Reparse),
                    (r"E:\s\q", SkipReason::Unreadable),
                    (r"\\srv\share\u\k", SkipReason::RefusedMount),
                ],
            );
            let want: BTreeSet<i64> = skipped_folders(&c.conn, rules, &skipped).unwrap();
            let cover = SkipCover::new(rules, &skipped);
            let paths = folder_paths(&c, rules);
            for (id, path) in &paths {
                assert_eq!(cover.covers(&rules.location_key(path)), want.contains(id), "{rules:?} folder {id}");
            }
            assert!(
                !SkipCover::new(rules, &[]).covers(&rules.location_key(&p(rules, r"D:\r"))),
                "an empty cover covers nothing"
            );
        }
    }

    #[test]
    fn skip_merge_of_no_skips_is_empty() {
        let rules = PathRules::Windows;
        let c = library(rules);
        ensure_seen(&c.conn).unwrap();
        // Nothing is noted for this walk: its skip set is empty, whatever the library holds.
        note_skips(&c.conn, rules, &[]).unwrap();
        let mut merge = SkipMerge::new(&c.conn, rules, SkipSet::All);
        for (key, _) in pages_of(&c, rules, &p(rules, r"D:\r"), 4) {
            assert!(!merge.skipped(&key).unwrap());
        }
    }

    #[test]
    fn the_paged_reads_sort_nothing_and_use_their_indexes() {
        let rules = PathRules::Windows;
        let c = library(rules);
        ensure_seen(&c.conn).unwrap();
        let root = under_params(rules, &p(rules, r"D:\r"));
        let base = [Value::Blob(root.key.clone()), root.upper.map_or(Value::Null, Value::Blob)];
        let after = [Value::Blob(rules.location_key(&p(rules, r"D:\r\a")))];
        let folders = KeySeek::single("path_key", Dir::Asc);
        let (sql, values) = folders.page_statement(
            "SELECT path_key, id FROM folders",
            under_range!(),
            &base,
            Some(&after[..]),
            FOLDER_PAGE,
        );
        let plan = raw::query_plan(&c, &sql, rusqlite::params_from_iter(values.iter()));
        assert!(!plan.contains("TEMP B-TREE"), "the folder page sorts:\n{plan}");

        let (sql, values) =
            folders.page_statement("SELECT path_key, path FROM temp.scan_skips", "1", &[], Some(&after[..]), SKIP_PAGE);
        let plan = raw::query_plan(&c, &sql, rusqlite::params_from_iter(values.iter()));
        assert!(!plan.contains("TEMP B-TREE"), "the skip page sorts:\n{plan}");

        let ids = KeySeek::single("id", Dir::Asc);
        let (sql, values) = ids.page_statement("SELECT id FROM files", "1", &[], Some(&[Value::Integer(5)][..]), 7);
        let plan = raw::query_plan(&c, &sql, rusqlite::params_from_iter(values.iter()));
        assert!(!plan.contains("TEMP B-TREE"), "the id page sorts:\n{plan}");
    }

    #[test]
    fn a_keyset_over_files_drains_equal_to_its_order_by_at_every_page_size() {
        let rules = PathRules::Windows;
        let c = rooted(rules);
        state::add_folder(&c, 1, &spelled(rules, r"D:\x")).unwrap();
        let files: Vec<File> = (1..=30)
            .map(|i| {
                let name: &'static str = Box::leak(format!("f{i}.jpg").into_boxed_str());
                File::new(FileId::new(i), FolderId::new(1), name, 10 + i, 100 + (i % 5))
            })
            .collect();
        fixture::insert(&c, &files).unwrap();
        let keys = KeySeek::new(vec![Key { column: "mtime", dir: Dir::Desc }, Key { column: "id", dir: Dir::Asc }]);
        let want = oracle_ids(&c, "SELECT id FROM files ORDER BY mtime DESC, id ASC", &[]);
        assert_eq!(want.len(), 30);
        for page in [1, 2, 7, 1024] {
            let stop = Arc::new(AtomicBool::new(false));
            let mut applied: Vec<i64> = Vec::new();
            let walk = paged(
                &stop,
                None,
                |after: Option<&Vec<Value>>| {
                    keys.next_page(
                        &c.conn,
                        "SELECT mtime, id FROM files",
                        "1",
                        &[],
                        after.map(|k| k.as_slice()),
                        page,
                        |r| r.get::<_, i64>(1),
                    )
                },
                |items: Vec<i64>| {
                    applied.extend(items);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(walk, Walk { rows: 30, stopped: false });
            assert_eq!(applied, want, "page {page}");
        }
    }

    #[test]
    fn paged_applies_each_page_once_and_stops_between_pages() {
        let rules = PathRules::Windows;
        let c = library(rules);
        let keys = KeySeek::single("id", Dir::Asc);
        let want = oracle_ids(&c, "SELECT id FROM folders ORDER BY id", &[]);
        let read = |after: Option<&Vec<Value>>, page: usize| {
            keys.next_page(&c.conn, "SELECT id FROM folders", "1", &[], after.map(|k| k.as_slice()), page, |r| {
                r.get::<_, i64>(0)
            })
        };
        for page in [1, 2, 7, 1024] {
            let stop = Arc::new(AtomicBool::new(false));
            let mut applied = Vec::new();
            let walk = paged(
                &stop,
                None,
                |after| read(after, page),
                |items: Vec<i64>| {
                    applied.extend(items);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(walk, Walk { rows: pg_model::num::count_u64(want.len()), stopped: false });
            assert_eq!(applied, want, "page {page}");
        }

        // A stop set before the first read reads nothing.
        let stop = Arc::new(AtomicBool::new(true));
        let walk = paged(&stop, None, |after| read(after, 2), |_: Vec<i64>| panic!("no page is applied")).unwrap();
        assert_eq!(walk, Walk { rows: 0, stopped: true });

        // A stop set while a page is applied ends the run before the next read: that page is applied whole.
        let stop = Arc::new(AtomicBool::new(false));
        let mut applied = Vec::new();
        let flag = stop.clone();
        let walk = paged(
            &stop,
            None,
            |after| read(after, 2),
            |items: Vec<i64>| {
                applied.extend(items);
                flag.store(true, Ordering::SeqCst);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(walk, Walk { rows: 2, stopped: true });
        assert_eq!(applied, want[..2].to_vec());
    }

    #[test]
    fn a_catalog_error_in_a_page_ends_the_run() {
        let stop = Arc::new(AtomicBool::new(false));
        let result = paged::<i64, i64>(
            &stop,
            None,
            |_| Err(Error::Stored { what: "test" }),
            |_: Vec<i64>| panic!("nothing is applied"),
        );
        assert!(result.is_err());
    }
}
