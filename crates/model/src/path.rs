//! The pass's work lists: paths kept end to end in arenas of bytes ([`PathArena`], [`WorkList`]), each named by its range.
//! What a path is, how it orders and where it is contained is in `rules.rs` ([`crate::rules::PathRules`]); this module
//! only holds the bytes a pass reads and the paths it hands out. The wide form a file is opened by is the platform's
//! (`PathRules::to_wide`), built from a work list's folder and name.
//! [`FolderCache`] holds a pass's folder paths in a fixed working set instead, least recently used first to go.

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::bytes::ByteUnits;
use crate::ids::FolderId;

/// Paths kept end to end in one buffer of bytes, each named by its range ([`PathRef`]). It grows by doubling, so a
/// list of n paths makes about log₂ n allocations. Bytes, not text: a path is stored as the OS has it (`Name` bytes
/// joined by the separator, `PathRules::join`), which need not be UTF-8.
#[derive(Default, Debug)]
pub struct PathArena {
    bytes: Vec<u8>,
}

/// A path in a [`PathArena`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PathRef {
    start: usize,
    end: usize,
}

impl PathArena {
    /// `path` added at the end.
    pub fn push(&mut self, path: &[u8]) -> PathRef {
        self.push_parts(&[path])
    }

    /// The concatenation of `parts`, added at the end.
    pub fn push_parts(&mut self, parts: &[&[u8]]) -> PathRef {
        let start = self.bytes.len();
        for part in parts {
            self.bytes.extend_from_slice(part);
        }
        PathRef { start, end: self.bytes.len() }
    }

    /// `path`'s bytes; empty for a path of another arena that reaches past this one's.
    pub fn get(&self, path: PathRef) -> &[u8] {
        self.bytes.get(path.start..path.end).unwrap_or_default()
    }
}

/// A file of a [`WorkList`]: its folder's path and its name, in the list's arenas.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FilePath {
    folder: PathRef,
    name: PathRef,
}

/// A pass's work: its items, each holding its path as a [`FilePath`]. Each folder's path is held once, read the
/// first time one of its files is added ([`WorkList::file`]).
pub struct WorkList<T> {
    /// The list's items, in the order they were added.
    pub items: Vec<T>,
    folders: PathArena,
    /// Each folder id's path in `folders`, once read. A map, so its size is what the list holds, not the largest id.
    folder_paths: BTreeMap<i64, PathRef>,
    names: PathArena,
}

impl<T> WorkList<T> {
    /// Room for `items` items.
    pub fn with_capacity(items: usize) -> Self {
        WorkList {
            items: Vec::with_capacity(items),
            folders: PathArena::default(),
            folder_paths: BTreeMap::new(),
            names: PathArena::default(),
        }
    }

    /// The path of the file `name` (its name's bytes) in folder `folder_id`. The folder's path is read by
    /// `read_folder` (into the arena it is given) the first time it is asked for.
    pub fn file<E>(
        &mut self,
        folder_id: i64,
        name: &[u8],
        read_folder: impl FnOnce(&mut PathArena) -> Result<PathRef, E>,
    ) -> Result<FilePath, E> {
        let folder = match self.folder_paths.get(&folder_id).copied() {
            Some(folder) => folder,
            None => {
                let folder = read_folder(&mut self.folders)?;
                *self.folder_paths.entry(folder_id).or_insert(folder)
            }
        };
        Ok(FilePath { folder, name: self.names.push(name) })
    }

    /// The file's folder's path and its name, as bytes.
    pub fn parts(&self, path: FilePath) -> [&[u8]; 2] {
        [self.folders.get(path.folder), self.names.get(path.name)]
    }

    /// Its path, joined by `sep` (the separator of its rules, `PathRules::sep`), for the programs it is handed to
    /// and for messages through the rules' display.
    pub fn path(&self, path: FilePath, sep: u8) -> Vec<u8> {
        let [folder, name] = self.parts(path);
        [folder, &[sep][..], name].concat()
    }

    /// How many files the list holds.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the list holds no files.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

impl<T> Default for WorkList<T> {
    fn default() -> Self {
        WorkList::with_capacity(0)
    }
}

/// The path bytes a [`FolderCache`] holds at most: a working set for speed (8 MiB), not a cap on the library. A path
/// that is longer than this is kept alone.
pub const FOLDER_CACHE_BYTES: usize = 8 * usize::MIB;

/// Folder paths by folder id, in an LRU of at most [`FOLDER_CACHE_BYTES`] of path bytes. A folder that was dropped is
/// read again when it is asked for, so the RAM a pass spends on folders is fixed, whatever the library holds. A path is
/// shared (`Arc`): the items of a pass that carry their folder's path hold it without a copy.
#[derive(Default, Debug)]
pub struct FolderCache {
    /// Each cached folder's path, and the tick it was last used at.
    folders: BTreeMap<FolderId, CachedFolder>,
    /// The cached folders by their tick: the first is the least recently used, the next to go.
    by_use: BTreeMap<u64, FolderId>,
    /// The path bytes in `folders`.
    bytes: usize,
    /// The tick the next use takes.
    tick: u64,
}

/// A folder's path in a [`FolderCache`].
#[derive(Debug)]
struct CachedFolder {
    /// The folder's path, as bytes (`PathRules::join` form).
    path: Arc<[u8]>,
    /// The tick of the folder's last use, its key in `by_use`.
    used: u64,
}

impl FolderCache {
    /// The path of `folder`: the cached one, which becomes the most recently used, or else what `read` gives, which is
    /// cached. A failed `read` returns its error and caches nothing. Caching evicts the least recently used folders
    /// until the path bytes fit [`FOLDER_CACHE_BYTES`].
    pub fn get_or_insert_with<E>(
        &mut self,
        folder: FolderId,
        read: impl FnOnce() -> Result<Vec<u8>, E>,
    ) -> Result<Arc<[u8]>, E> {
        if self.folders.contains_key(&folder) {
            self.touch(folder);
        } else {
            let path: Arc<[u8]> = Arc::from(read()?);
            self.insert(folder, path);
        }
        Ok(self.path(folder))
    }

    /// How many folders are cached.
    pub fn len(&self) -> usize {
        self.folders.len()
    }

    /// Whether no folder is cached.
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    /// The path bytes cached: at most [`FOLDER_CACHE_BYTES`], unless one path alone is longer.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// The path of a folder that is cached. Callers only ask for folders just cached or touched, which are present.
    fn path(&self, folder: FolderId) -> Arc<[u8]> {
        match self.folders.get(&folder) {
            Some(cached) => Arc::clone(&cached.path),
            None => Arc::from(Vec::<u8>::new()),
        }
    }

    /// Makes a cached folder the most recently used.
    fn touch(&mut self, folder: FolderId) {
        let tick = self.next_tick();
        if let Some(cached) = self.folders.get_mut(&folder) {
            let removed = self.by_use.remove(&cached.used);
            debug_assert_eq!(removed, Some(folder), "a cached folder's tick names it in by_use");
            cached.used = tick;
            let replaced = self.by_use.insert(tick, folder);
            debug_assert!(replaced.is_none(), "ticks never repeat");
        }
    }

    /// Caches a folder that is not cached yet, as the most recently used, then evicts the least recently used while the
    /// bytes are over the limit. The new folder is the newest, so it is evicted only when it is the last one left.
    fn insert(&mut self, folder: FolderId, path: Arc<[u8]>) {
        let tick = self.next_tick();
        self.bytes = self.bytes.saturating_add(path.len());
        let replaced = self.folders.insert(folder, CachedFolder { path, used: tick });
        debug_assert!(replaced.is_none(), "insert is only called for a folder that is not cached");
        let replaced = self.by_use.insert(tick, folder);
        debug_assert!(replaced.is_none(), "ticks never repeat");
        while self.bytes > FOLDER_CACHE_BYTES && self.folders.len() > 1 {
            let Some((_, oldest)) = self.by_use.pop_first() else { break };
            if let Some(gone) = self.folders.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(gone.path.len());
            }
        }
    }

    /// The tick for a use. Ticks never repeat, so `by_use` has one folder per tick.
    fn next_tick(&mut self) -> u64 {
        self.tick += 1;
        self.tick
    }
}

#[cfg(test)]
mod tests {
    use alloc::format;

    use super::*;

    #[test]
    fn an_arena_gives_back_each_path() {
        let mut arena = PathArena::default();
        let refs: Vec<PathRef> =
            (0..1000).map(|i| arena.push(format!(r"D:\folder {i}\file {i}.jpg").as_bytes())).collect();
        let joined = arena.push_parts(&[br"E:\copies", br"\a.jpg"]);
        for (i, r) in refs.iter().enumerate() {
            assert_eq!(arena.get(*r), format!(r"D:\folder {i}\file {i}.jpg").as_bytes());
        }
        assert_eq!(arena.get(joined), br"E:\copies\a.jpg");
        let empty = arena.push(b"");
        assert_eq!(arena.get(empty), b"");
    }

    #[test]
    fn a_work_list_reads_each_folder_once() {
        let mut list = WorkList::<()>::with_capacity(4);
        let mut reads = 0;
        let mut add = |list: &mut WorkList<()>, folder: i64, name: &str| {
            list.file(folder, name.as_bytes(), |arena| {
                reads += 1;
                Ok::<_, ()>(arena.push(format!(r"D:\f{folder}").as_bytes()))
            })
            .unwrap()
        };
        let a = add(&mut list, 2, "a.jpg");
        let b = add(&mut list, 0, "b.jpg");
        let c = add(&mut list, 2, "c.jpg");
        // Past the size it was given.
        let d = add(&mut list, 9, "d.jpg");
        assert_eq!(reads, 3);
        assert_eq!(
            [a, b, c, d].map(|p| list.path(p, b'\\')),
            [r"D:\f2\a.jpg", r"D:\f0\b.jpg", r"D:\f2\c.jpg", r"D:\f9\d.jpg"].map(|s| s.as_bytes().to_vec())
        );
        assert_eq!(list.parts(c), [r"D:\f2".as_bytes(), b"c.jpg"]);
    }

    /// A folder id far above the folders there are (after removals, ids are never reused) costs the list one entry, not
    /// a table as long as the id.
    #[test]
    fn a_large_folder_id_costs_one_entry() {
        let mut list = WorkList::<()>::default();
        let mut read = 0;
        let path = list
            .file(1_000_000_000, b"a.jpg", |arena| {
                read += 1;
                Ok::<_, ()>(arena.push(br"D:\far"))
            })
            .unwrap();
        assert_eq!(read, 1);
        assert_eq!(list.parts(path), [br"D:\far".as_slice(), b"a.jpg"]);
        assert_eq!(list.folder_paths.len(), 1);
    }

    /// The path of `folder` in `cache`, a MiB long, recording in `reads` each folder that had to be read.
    fn fetch(cache: &mut FolderCache, folder: i64, reads: &mut Vec<i64>) -> usize {
        cache
            .get_or_insert_with(FolderId::new(folder), || {
                reads.push(folder);
                Ok::<_, ()>(alloc::vec![b'x'; usize::MIB])
            })
            .unwrap()
            .len()
    }

    #[test]
    fn a_folder_cache_reads_a_folder_once_while_it_is_held() {
        let mut cache = FolderCache::default();
        let mut reads = Vec::new();
        for _ in 0..3 {
            let path = cache
                .get_or_insert_with(FolderId::new(4), || {
                    reads.push(4);
                    Ok::<_, ()>(br"D:\four".to_vec())
                })
                .unwrap();
            assert_eq!(&*path, &br"D:\four"[..]);
        }
        assert_eq!(reads, [4]);
        assert_eq!((cache.len(), cache.bytes()), (1, 7));
        assert!(!cache.is_empty());
    }

    #[test]
    fn a_failed_read_caches_nothing() {
        let mut cache = FolderCache::default();
        assert_eq!(cache.get_or_insert_with(FolderId::new(1), || Err::<Vec<u8>, _>("gone")), Err("gone"));
        assert!(cache.is_empty());
        assert_eq!(cache.bytes(), 0);
    }

    #[test]
    fn a_folder_cache_evicts_its_least_recently_used_folder_past_its_bytes() {
        let mut cache = FolderCache::default();
        let mut reads = Vec::new();
        // Eight folders of a MiB fill the 8 MiB working set exactly, so none is evicted yet.
        for folder in 0..8 {
            assert_eq!(fetch(&mut cache, folder, &mut reads), usize::MIB);
        }
        assert_eq!(reads, [0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!((cache.len(), cache.bytes()), (8, 8 * usize::MIB));
        // Folder 0 is used again, so folder 1 is now the least recently used.
        assert_eq!(fetch(&mut cache, 0, &mut reads), usize::MIB);
        assert_eq!(fetch(&mut cache, 8, &mut reads), usize::MIB);
        assert_eq!((cache.len(), cache.bytes()), (8, 8 * usize::MIB));
        reads.clear();
        assert_eq!(fetch(&mut cache, 0, &mut reads), usize::MIB);
        assert!(reads.is_empty(), "folder 0 is still cached");
        assert_eq!(fetch(&mut cache, 1, &mut reads), usize::MIB);
        assert_eq!(reads, [1], "folder 1 was evicted and is read again");
    }

    #[test]
    fn a_folder_cache_keeps_a_path_longer_than_its_bytes_alone() {
        let mut cache = FolderCache::default();
        let mut reads = Vec::new();
        let long = cache
            .get_or_insert_with(FolderId::new(1), || Ok::<_, ()>(alloc::vec![b'y'; FOLDER_CACHE_BYTES + usize::MIB]))
            .unwrap()
            .len();
        assert_eq!(long, FOLDER_CACHE_BYTES + usize::MIB);
        assert_eq!((cache.len(), cache.bytes()), (1, FOLDER_CACHE_BYTES + usize::MIB));
        // The next folder pushes the long one out.
        assert_eq!(fetch(&mut cache, 2, &mut reads), usize::MIB);
        assert_eq!((cache.len(), cache.bytes()), (1, usize::MIB));
    }
}
