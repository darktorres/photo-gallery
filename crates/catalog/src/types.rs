//! The types and functions the catalog's modules share: the rows and values `core`, `lifecycle`, `work` and `writers`
//! pass between them (the pairing pass's load, which its writer takes), the SQL constants they share, and the helpers for a folder's subtree. A leaf: it uses no module of
//! the crate but `error` and `convert`.

use std::collections::BTreeMap;
#[cfg(test)]
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};

use pg_model::bytes::ByteUnits;
use pg_model::format::Format;
use pg_model::ids::{FileId, FileIdentity, FolderId, RootId};
use pg_model::location::Location;
use pg_model::media::{Ext, Kind};
use pg_model::name::Name;
use pg_model::notice::{Carried, ERROR_CAP, Notice, tidy};
use pg_model::path::PathRef;
use pg_model::root::Root;
use pg_model::rules::PathRules;
use pg_model::turns::Turns;

use crate::convert::identity_to_sql;
use crate::error::{Error, Result};

/// Volumes by their serials (`volumes.serial`; a file row holds the volume's interned id, `files.volume`). The coordinator's
/// sets and the parks use it. The work lists do not: they read roots (`RootSet`, D18).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VolumeSet {
    /// Every volume.
    All,
    /// These volumes only.
    Only(Vec<u64>),
}

impl VolumeSet {
    /// The set of `volumes`. Every id has its stored form (`convert::identity_to_sql`), so the set is always made.
    pub fn only(volumes: &[u64]) -> VolumeSet {
        VolumeSet::Only(volumes.to_vec())
    }

    /// Whether the set holds `volume`: every volume is in `All`.
    pub fn contains(&self, volume: u64) -> bool {
        match self {
            VolumeSet::All => true,
            VolumeSet::Only(volumes) => volumes.contains(&volume),
        }
    }
}

/// The roots a work list reads (D17, D18): the catalog's root ids, sorted and without repeats. A file is listed when a
/// present link of it has a root folder of the set on its path to the volume's root, so the list, the total and the probes
/// all test this one set. The text forms are for statements: the lists of ids, and a condition on `root_sets.roots`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RootSet {
    ids: Vec<i64>,
}

impl RootSet {
    /// The set of `roots`.
    pub(crate) fn new(roots: &[RootId]) -> RootSet {
        let mut ids: Vec<i64> = roots.iter().map(|root| root.get()).collect();
        ids.sort_unstable();
        ids.dedup();
        RootSet { ids }
    }

    /// The ids as a statement's list, `1,4,7`. An empty set is `NULL`, which no root id equals (so no root is in it).
    fn in_list(&self) -> String {
        if self.ids.is_empty() {
            return "NULL".to_string();
        }
        self.ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
    }

    /// A condition, true when the file's link folder `folder` (a column of a `links` alias) is a root of the set or below
    /// one: the folder and its ancestors, walked up through `folders.parent_id` (D17, D-L21), and each tested against
    /// `roots`. The walk starts at the folder's own row, so a folder's depth is the walk's length and the statement reads
    /// one folder row a level (`folders` by its primary key).
    pub(crate) fn reaches(&self, folder: &str) -> String {
        format!(
            "EXISTS (WITH RECURSIVE up(id) AS (SELECT {folder} UNION ALL
                 SELECT fo.parent_id FROM up JOIN folders fo ON fo.id = up.id WHERE fo.parent_id IS NOT NULL)
               SELECT 1 FROM up JOIN roots r ON r.folder_id = up.id WHERE r.id IN ({}))",
            self.in_list()
        )
    }

    /// The work link of the file `file` (a `files` alias): its lowest present link whose folder is in the set (`reaches`),
    /// joined as `l`. A file with no such link is not in the set, so the join is also the membership test: a statement
    /// that joins it lists exactly the files of the roots (D12, D17). The rest of a statement reads the link's columns.
    pub(crate) fn lane_link(&self, file: &str) -> String {
        format!(
            " JOIN links l ON l.id = (SELECT wl.id FROM links wl WHERE wl.file_id = {file}.id AND wl.missing = 0
                 AND {} ORDER BY wl.id LIMIT 1) ",
            self.reaches("wl.folder_id")
        )
    }

    /// A condition over a `root_sets` row (`roots` is its sorted comma list of root ids, `1,4`): true when the row's set
    /// holds one of the set's ids. Each id is tested with its delimiting commas, so `1` is not found in `11`. An empty set
    /// holds none, so the condition is false for every row.
    pub(crate) fn meets(&self, roots_column: &str) -> String {
        if self.ids.is_empty() {
            return "0".to_string();
        }
        let tests: Vec<String> =
            self.ids.iter().map(|id| format!("instr(',' || {roots_column} || ',', ',{id},') > 0")).collect();
        format!("({})", tests.join(" OR "))
    }

    /// The ids the set's roots are on, as the volumes of the folders they name (`folders.volume`, the interned ids),
    /// ascending: the volumes an index walk reads.
    pub(crate) fn volumes_sql(&self) -> String {
        format!(
            "SELECT DISTINCT fo.volume FROM roots r JOIN folders fo ON fo.id = r.folder_id WHERE r.id IN ({}) ORDER BY 1",
            self.in_list()
        )
    }

    /// The volumes that have a root outside the set, as interned ids: a volume the set does not cover fully. Its
    /// placeholder mark would name files the set does not list, so the mark is not stored for it (D-6).
    pub(crate) fn uncovered_volumes_sql(&self) -> String {
        format!(
            "SELECT DISTINCT fo.volume FROM roots r JOIN folders fo ON fo.id = r.folder_id WHERE r.id NOT IN ({}) ORDER BY 1",
            self.in_list()
        )
    }
}

/// A file the Placeholders pass makes a placeholder for: its work item, and the time of a video's poster frame (0
/// where its analysis has none; an image's, unused).
pub struct PlaceholderWork {
    /// The file's work item.
    pub item: WorkItem,
    /// The time of its poster frame, for a video (0 for an image).
    pub poster_ms: i64,
}

/// The subtree of a folder, bound to `under_root!` as `?1` (the folder's own key) and `?2` (the least key above its
/// subtree, `None` when no key is above it). The keys are locations' (`PathRules::location_key`), so a subtree is one
/// volume's. See [`PathRules::location_subtree`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Subtree {
    pub(crate) key: Vec<u8>,
    pub(crate) upper: Option<Vec<u8>>,
}

/// The subtree of `root` under `rules`: the bounds `under_root!` takes for it.
pub(crate) fn under_params(rules: PathRules, root: &Location) -> Subtree {
    let (key, upper) = rules.location_subtree(root);
    Subtree { key, upper }
}

/// The ids of the folders at `loc` or below it (`under_root!`), on `conn` (a transaction's too).
pub(crate) fn folders_under(conn: &Connection, rules: PathRules, loc: &Location) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare_cached(under_root!())?;
    let under = under_params(rules, loc);
    Ok(stmt.query_map(params![under.key, under.upper], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
}

/// The interned id of the volume `serial` (`volumes.id`) on `conn` (a transaction's too), its row made when the volume
/// is first written. Looked up first: a volume has its row at every call but the first, and then nothing is written.
pub(crate) fn volume_id(conn: &Connection, serial: u64) -> Result<i64> {
    let serial = identity_to_sql(serial);
    let known: Option<i64> = conn
        .prepare_cached("SELECT id FROM volumes WHERE serial = ?1")?
        .query_row([serial], |r| r.get(0))
        .optional()?;
    match known {
        Some(id) => Ok(id),
        None => Ok(conn
            .prepare_cached("INSERT INTO volumes(serial) VALUES (?1) RETURNING id")?
            .query_row([serial], |r| r.get(0))?),
    }
}

/// The folders a scan did not list: each folder of `skipped` (whatever the reason: one it couldn't read, a mount it
/// refused, or a reparse folder it did not follow) and every folder below it. The scan saw nothing there, so neither
/// the missing marks nor the pairing judge their rows.
#[cfg(test)]
pub(crate) fn skipped_folders(conn: &Connection, rules: PathRules, skipped: &[Skip]) -> Result<BTreeSet<i64>> {
    let mut folders = BTreeSet::new();
    for skip in skipped {
        folders.extend(folders_under(conn, rules, &skip.location)?);
    }
    Ok(folders)
}

/// The library folders on `conn` (a transaction's too), by location (volume serial, then place), with their ids.
pub(crate) fn roots_on(conn: &Connection, rules: PathRules) -> Result<Vec<Root>> {
    // Ordered here, not in SQL: a serial is stored signed, and the order is the unsigned one.
    let mut stmt = conn.prepare_cached(
        "SELECT r.id, v.serial, f.path FROM roots r JOIN folders f ON f.id = r.folder_id JOIN volumes v ON v.id = f.volume",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Vec<u8>>(2)?)))?;
    let mut roots = Vec::new();
    for row in rows {
        let (id, serial, bytes) = row?;
        let location = stored_location(rules, serial, &bytes)?;
        roots.push(Root { id: RootId::new(id), location });
    }
    roots.sort_by_cached_key(|r| (r.location.volume(), rules.join(r.location.place())));
    Ok(roots)
}

/// The library folder `loc` is, or is in, on `conn`: `None` when no folder of the library holds it. Library folders
/// never nest (`Catalog::add_root`), so there is at most one. Resolved by the rules (`PathRules::location_under`), not in
/// SQL: under the Windows rules names compare Unicode-lowercased, and SQLite's `lower()` is ASCII-only.
pub(crate) fn covering_root(conn: &Connection, rules: PathRules, loc: &Location) -> Result<Option<Root>> {
    Ok(roots_on(conn, rules)?.into_iter().find(|r| rules.location_under(loc, &r.location)))
}

/// The most cheap rows a sweep of a walk's results (`ScanLease::mark_missing`, `ScanLease::pair_after_scan`, the removal's
/// deletes, the folder marks) writes in one transaction: each batch commits at once, so another writer waits for one batch
/// at most, never for the pass.
pub(crate) const SWEEP_BATCH: usize = 1000;

/// The page cache of [`crate::core::Catalog::prepare`]'s own work, in bytes: the copy aside, a migration and its `VACUUM`
/// read and write each page once or twice, so a larger cache would only hold the whole file.
pub(crate) const PREPARE_CACHE: u64 = 16 * u64::MIB;

/// How long a scan lease lasts without a heartbeat (seconds): past it, the walk that held it is taken to have died
/// (its process crashed), and another walk of an overlapping folder may start (`Catalog::begin_scan`).
pub const SCAN_LEASE_SECS: i64 = 60;

/// A folder a walk did not list, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skip {
    /// The folder that was skipped.
    pub location: Location,
    /// Why it was skipped.
    pub reason: SkipReason,
}

/// Why a walk did not list a folder. All three leave the folder's rows unjudged (`ScanLease::mark_missing`, the
/// pairing). The first two are failures (`ScanWriter::folder_failed` records them): what lies below one was never
/// looked at, so the end of the walk keeps the folder ledger's rows there. A reparse folder is not a failure: what lies
/// below it can't be resolved while it is one, so its rows are swept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// It couldn't be opened or listed.
    Unreadable,
    /// A mount the walk refuses (not a volume the library can hold: FAT, a removable drive, and so on).
    RefusedMount,
    /// A reparse point (a junction, a symbolic link), which the walk doesn't follow.
    Reparse,
}

/// The folder ledger's write (`ScanWriter::folder_failed`, `Catalog::folder_refused`): `?1` the covering library
/// folder's id, `?2` its stored place and `?8` its volume's serial (checked with the id, so a removed folder writes
/// nothing and a reused id never binds a row to the wrong folder), `?3` the folder's stored place (on the library
/// folder's volume), `?4` its `path_key` (its location's: the row's identity, one row per folder, whatever the
/// spelling), `?5` the reason, `?6` the error, `?7` the walk. A folder already recorded keeps its serial and its first
/// sighting.
/// A folder the walk failed on, in the ledger: `?1` the library folder it is under, `?2` the folder's row (made by the
/// caller, `tree::ensure_place`), `?3` the reason, `?4` the error, `?5` the walk. One row per folder: a row already there
/// keeps its serial and takes the new reason, error and walk.
pub(crate) const FOLDER_FAILED: &str = "INSERT INTO folder_failures(root, folder_id, reason, error, walk, first_seen)
     VALUES (?1, ?2, ?3, ?4, ?5, unixepoch())
     ON CONFLICT(folder_id) DO UPDATE SET root = excluded.root, reason = excluded.reason, error = excluded.error,
         walk = excluded.walk";

/// A catalog that `Catalog::prepare` moved aside, and why: its schema differed from this
/// build's, or it was not a database. The new catalog is made from this build's schema and takes the old one's rows
/// ([`Carried`], the model's, which the notice of the rebuild carries), so the library stays as it was; the old file is kept beside it, whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rebuilt {
    /// Where the old catalog is now (beside the new one, with its `-wal`, `-shm` and `-journal` moved with it).
    pub kept: PathBuf,
    /// The first difference from this build's schema, as [`pg_dbfile::Difference`] words it.
    pub why: String,
    /// What the new catalog took from the old one (with their ids).
    pub carried: Carried,
}

impl Rebuilt {
    /// The notice that says so.
    pub fn notice(&self) -> Notice {
        Notice::CatalogRebuilt {
            kept: self.kept.display().to_string(),
            why: tidy(&self.why, ERROR_CAP),
            carried: self.carried.clone(),
        }
    }
}
/// A stored value its column can't hold, as the error of a failed read: rusqlite's `FromSqlConversionFailure`, at the
/// column's index and type, with this as its source. The source's text names the column and the stored value.
#[derive(Debug)]
pub(crate) struct BadValue {
    /// The column, as the table names it (`files.kind`).
    pub(crate) column: &'static str,
    /// The stored value, as read.
    pub(crate) value: String,
}

impl std::fmt::Display for BadValue {
    #[expect(
        clippy::use_debug,
        reason = "the stored value is shown quoted and escaped, so its quotes and control characters stay visible"
    )]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} holds {:?}, which this build does not read", self.column, self.value)
    }
}

impl std::error::Error for BadValue {}

/// The read error of a stored value that its column can't hold (see [`BadValue`]); `index` is the column's index in the
/// statement, `ty` the type the column was read as.
pub(crate) fn bad_value(index: usize, ty: Type, column: &'static str, value: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(index, ty, Box::new(BadValue { column, value: value.to_string() }))
}

/// A stored location: the volume's serial as stored (`volumes.serial`) and the place's bytes, read under `rules`
/// (`PathRules::parse_location`), or the damaged-row error when the place doesn't read as one (a NUL, or an anchor).
/// Every catalog read of a stored location that must succeed goes through here.
pub(crate) fn stored_location(rules: PathRules, serial: i64, bytes: &[u8]) -> Result<Location> {
    rules.parse_location(serial.cast_unsigned(), bytes).ok_or(Error::Stored { what: pg_model::rules::DAMAGED_PATH })
}

/// The kind in column `i` (`files.kind`, a `Kind::code`): an error for one that doesn't read, as an unknown extension is.
pub(crate) fn kind_at(r: &Row<'_>, i: usize) -> rusqlite::Result<Kind> {
    let code = r.get_ref(i)?.as_i64()?;
    Kind::from_code(code).ok_or_else(|| bad_value(i, Type::Integer, "files.kind", &code.to_string()))
}

/// The extension in column `i` (`files.ext`, an `Ext::code`): an error for one the library doesn't hold.
pub(crate) fn ext_at(r: &Row<'_>, i: usize) -> rusqlite::Result<Ext> {
    let code = r.get_ref(i)?.as_i64()?;
    Ext::from_code(code).ok_or_else(|| bad_value(i, Type::Integer, "files.ext", &code.to_string()))
}

/// A [`FolderRow`] from its columns (`folder_row_columns!`), the first at `first`.
pub(crate) fn folder_row_at(r: &Row<'_>, first: usize) -> rusqlite::Result<FolderRow> {
    Ok(FolderRow {
        link: r.get(first)?,
        id: r.get(first + 1)?,
        unpaired: r.get::<_, i64>(first + 2)? != 0,
        missing: r.get::<_, i64>(first + 3)? != 0,
        name: r.get(first + 4)?,
        ext: ext_at(r, first + 5)?,
        kind: kind_at(r, first + 6)?,
        size: r.get(first + 7)?,
        mtime: r.get(first + 8)?,
        mid: r.get(first + 9)?,
        created: r.get(first + 10)?,
    })
}

/// The analyzed format in column `i` (`analysis.format`, a `Format::code`): `None` when there is none (no analysis, or a
/// failed one), and an error for a code that doesn't read.
pub(crate) fn format_at(r: &Row<'_>, i: usize) -> rusqlite::Result<Option<Format>> {
    let Some(code) = r.get_ref(i)?.as_i64_or_null()? else {
        return Ok(None);
    };
    Format::from_code(code).map(Some).ok_or_else(|| bad_value(i, Type::Integer, "analysis.format", &code.to_string()))
}

/// What a queued write needs of its file ([`crate::core::Catalog::write_target`]): its location, its analyzed format
/// (`None` before the import, or when it failed), and its kind.
#[derive(Clone, Debug, PartialEq)]
pub struct WriteTarget {
    /// The file's location.
    pub location: Location,
    /// Its format, if the catalog knows it.
    pub format: Option<Format>,
    /// Its kind: an image or a video.
    pub kind: Kind,
}

/// The `meta.path_rules` value of a rule set.
pub(crate) fn rules_name(rules: PathRules) -> &'static str {
    match rules {
        PathRules::Windows => "windows",
        PathRules::Posix => "posix",
    }
}

/// The `key_version` mark's value: the key algorithm's version and the hash of the upcase table the Windows keys fold
/// through (`pg_model::upcase`, made from the Unicode release it names). Another value means the stored keys and the
/// name index were made by another algorithm or another table, and they are recomputed (`lifecycle::set_key_version`).
pub(crate) fn key_version_text() -> String {
    format!(
        "{}:upcase {:016x} (ucd {})",
        pg_model::versions::KEY_ALGO_VERSION,
        pg_model::upcase::TABLE_HASH,
        pg_model::upcase::UCD_RELEASE
    )
}

/// The versions of what the build makes, which `files.pending`, `files.borders_due` and the failure ledger are kept
/// against (`pg_model::versions::IMPORT_VERSION`, `pg_model::versions::BORDERS_VERSION`, `pg_model::versions::THUMBS_VERSION`).
/// The library passes them to `Catalog::prepare`: the catalog doesn't depend on the analysis or the renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Versions {
    /// The import's version.
    pub import: i64,
    /// The borders' version.
    pub borders: i64,
    /// The thumbnails' version.
    pub thumbs: i64,
    /// `pg_model::versions::PAIRING_VERSION`: the pairs the pairing pass makes.
    pub pairing: i64,
}

impl Versions {
    /// This build's versions, from the registry (`pg_model::versions`).
    pub fn current() -> Versions {
        use pg_model::versions::{BORDERS_VERSION, IMPORT_VERSION, PAIRING_VERSION, THUMBS_VERSION};
        Versions { import: IMPORT_VERSION, borders: BORDERS_VERSION, thumbs: THUMBS_VERSION, pairing: PAIRING_VERSION }
    }
}

/// The local zone's UTC offsets, in seconds, on January 1 and July 1 of 2000 and of 2030: the zone's fingerprint, as
/// `a,b,c,d`. A UTC-sourced `analysis.taken` depends on the zone only through these offsets, so a change to any of
/// them is a change of zone (or of its daylight-saving rules as they apply to these dates).
pub(crate) const TAKEN_ZONE_QUERY: &str = "SELECT (unixepoch('2000-01-01', 'localtime') - unixepoch('2000-01-01')) || ',' || \
    (unixepoch('2000-07-01', 'localtime') - unixepoch('2000-07-01')) || ',' || \
    (unixepoch('2030-01-01', 'localtime') - unixepoch('2030-01-01')) || ',' || \
    (unixepoch('2030-07-01', 'localtime') - unixepoch('2030-07-01'))";

/// A folder's path by its id.
pub(crate) const FOLDER_PATH: &str = "SELECT path FROM folders WHERE id = ?1";

/// A file as the scanner saw it.
pub struct ScannedFile<'a> {
    /// The file's identity on its volume.
    pub identity: FileIdentity,
    /// Its name.
    pub name: &'a Name,
    /// Its last extension (`Ext::of_name`), which also says its kind.
    pub ext: Ext,
    /// Its size, in bytes.
    pub size: u64,
    /// Its modification time (Unix seconds).
    pub mtime: i64,
    /// Its creation time (FILETIME ticks), where the listing gives one.
    pub created: Option<i64>,
    /// The catalog's row for the identity as the walk read it, no later than the listing of the file's folder
    /// (`Catalog::prior_states`), outside any transaction. `None` when there was none, or when the row changed after the
    /// folder's listing began: either way an existing row is not overwritten. The row is written only while it is
    /// still as read, and no write of the app's into it is in progress: one changed since (a write-back between the
    /// listing and the batch's write) is only marked seen, and the next walk lists its new state.
    pub prior: Option<Prior>,
}

/// A link's row as a walk read it when it listed the link's folder: the size and mtime the link has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prior {
    /// The size the catalog has for the link.
    pub size: u64,
    /// The modification time the catalog has for the link.
    pub mtime: i64,
}

/// A row a walk saw as it is: the link it listed, the link's file, and whether the file is unpaired. A walk marks both
/// seen ([`crate::ScanLease::mark_seen`]): the sweep reads the links, the pairing and the missing marks the files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeenRow {
    /// The link (`links.id`).
    pub link: i64,
    /// Its file (`files.id`).
    pub file: i64,
    /// The file is unpaired (a new or displaced row the pairing has not settled).
    pub unpaired: bool,
}

/// A folder's links as a walk reads them just before it lists the folder (`Catalog::folder_rows`): each one by its name
/// and its file's identity (the crate's `LinkKey`), and the catalog's change number then (`meta.seq`), the mark. A write-back that
/// rewrites a file commits its new size and mtime, which bumps the file's change number (`files.changed`) past the mark;
/// so a row read later, by identity, whose change number (the greater of its link's and its file's) is past the mark,
/// changed after the listing began, and the listing may be older than it.
#[derive(Debug, Default)]
pub struct FolderRows {
    pub(crate) mark: i64,
    /// The folder's merged folder (`folders.mid`): a link in it is in the folder's place in the order.
    pub(crate) mid: i64,
    /// The links, each by its name and its file's identity.
    pub(crate) rows: BTreeMap<LinkKey, FolderRow>,
}

/// A folder's link as [`FolderRows`] keys it: its name (the bytes as listed) and its file's identity (the volume's serial,
/// `volumes.serial`, and the file reference, both as stored). Neither alone is one link's: a folder can hold two names
/// of one file (hard links, each its own link), and a name's link can be another file's until the walk's sweep (a file
/// replaced by another of the same name).
pub(crate) type LinkKey = (Vec<u8>, (i64, i64));

/// The key of the link named `name` of the file `identity` ([`LinkKey`]).
pub(crate) fn link_key(name: &[u8], identity: FileIdentity) -> LinkKey {
    (name.to_vec(), (identity_to_sql(identity.volume), identity_to_sql(identity.file_index)))
}

/// A folder's row read with its file's identity as stored (`identity`), keyed as [`FolderRows`] keeps it.
pub(crate) fn keyed(identity: (i64, i64), row: FolderRow) -> (LinkKey, FolderRow) {
    ((row.name.clone(), identity), row)
}

/// One of a folder's links, as the folder's read saw it: the link's own values, and its file's.
#[derive(Debug, Clone)]
pub(crate) struct FolderRow {
    /// The link (`links.id`).
    pub(crate) link: i64,
    /// Its file (`files.id`).
    pub(crate) id: i64,
    pub(crate) unpaired: bool,
    /// The link is missing.
    pub(crate) missing: bool,
    pub(crate) name: Vec<u8>,
    pub(crate) ext: Ext,
    /// The file's kind.
    pub(crate) kind: Kind,
    /// The link's size and mtime.
    pub(crate) size: u64,
    pub(crate) mtime: i64,
    pub(crate) mid: i64,
    /// The file's creation time.
    pub(crate) created: Option<i64>,
}

impl FolderRows {
    /// The row of a file the walk listed in this folder, when the batch would only mark it seen: a present link with the
    /// listing's name, extension, size, mtime and merged folder, a file of the listing's kind, and a creation time that
    /// needs neither a displacement nor a backfill (`ScanWriter::record_file`).
    pub fn unchanged(&self, f: &ScannedFile) -> Option<SeenRow> {
        let row = self.rows.get(&link_key(f.name.as_bytes(), f.identity))?;
        let created = match (row.created, f.created) {
            (Some(a), Some(b)) => a == b,
            (None, Some(_)) => false,
            _ => true,
        };
        if row.missing || !created {
            return None;
        }
        let same = row.name == f.name.as_bytes()
            && row.ext == f.ext
            && row.kind == f.ext.kind()
            && row.size == f.size
            && row.mtime == f.mtime
            && row.mid == self.mid;
        same.then_some(SeenRow { link: row.link, file: row.id, unpaired: row.unpaired })
    }
}

/// A folder's row, with its merged folder (`folders.mid`), which its files carry.
pub struct Folder {
    /// The folder's id in the catalog.
    pub id: FolderId,
    /// The folder's merged folder (`mfolders.id`): its files' place in the order.
    pub mid: i64,
}

/// A file a pass has to work on: the import, the borders, the hashes or the placeholders (a work cursor's item). It carries
/// its own path, so a page of the cursor is read without the list's arenas: its folder's path is shared with the other
/// files of the folder (`FolderCache`), and its name is its own.
#[derive(Clone, Debug)]
pub struct WorkItem {
    /// The file's id.
    pub id: FileId,
    /// The volume of the file's folder (its serial); with `folder`, the file's location ([`WorkItem::location`]).
    pub folder_volume: u64,
    /// The folder's place on that volume, as the rules join it (without the separator that joins it to the name).
    pub folder: Arc<[u8]>,
    /// The file's name, as stored.
    pub name: Box<[u8]>,
    /// The size the work was listed with.
    pub size: u64,
    /// The modification time the work was listed with.
    pub mtime: i64,
    /// Catalog rotation (`files.turns`), applied when decoding.
    pub turns: Turns,
    /// The file's kind: an image or a video.
    pub kind: Kind,
    /// The content generation the work was listed with (`files.content_gen`): what is made from the file records it.
    pub content_gen: i64,
}

impl WorkItem {
    /// The file's full path's bytes where `mounts` has its volume: what a pass opens it by (`pg_platform::names::set_path`)
    /// and hands to the programs it runs. `None` when its volume is mounted nowhere (its drive isn't connected): the file
    /// is not read, at no path, and never at its place alone, which would be read relative to the working folder.
    pub fn full(&self, mounts: &pg_platform::mounts::MountTable) -> Option<Vec<u8>> {
        mounts.full_bytes(self.folder_volume, &self.folder, &self.name)
    }

    /// The file's place on its volume, joined by `sep` (the separator of its rules, `PathRules::sep_byte`): with
    /// `folder_volume`, its location, for messages.
    pub fn place(&self, sep: u8) -> Vec<u8> {
        [&self.folder[..], &[sep][..], &self.name[..]].concat()
    }

    /// The file's location under `rules`: its folder's volume, and its folder's place with its name. A stored place that
    /// doesn't read under the rules (none is stored so: no name holds a NUL) is kept whole as one name, so the file is
    /// still named, as a failure names it (`pg_jobs::failure::shown_location`).
    pub fn location(&self, rules: PathRules) -> Location {
        let name = Name::from_raw(&self.name);
        match rules.parse_location(self.folder_volume, &self.folder) {
            Some(folder) => folder.child(&name),
            None => Location::new(self.folder_volume, vec![Name::from_raw(&self.place(rules.sep_byte()))]),
        }
    }

    /// The file as it was listed, to check against before what was read from it is kept ([`Catalog::is_current`]).
    ///
    /// [`Catalog::is_current`]: crate::core::Catalog::is_current
    pub fn listed(&self) -> Listed {
        Listed { size: self.size, mtime: self.mtime, turns: self.turns, content_gen: self.content_gen }
    }
}

/// A file as a pass listed it: what the pass read must still be the file's for it to be kept (`Catalog::is_current`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listed {
    /// The size the file was listed with.
    pub size: u64,
    /// The modification time the file was listed with.
    pub mtime: i64,
    /// The catalog's rotation, which the pass applied.
    pub turns: Turns,
    /// The content generation the file was listed with: a rewrite that keeps the size and mtime still changes it.
    pub content_gen: i64,
}

/// Why a file has no [`CropSource`] (`Catalog::crop_gap`), when it has none: it is missing from the library, or its row no
/// longer matches the analysis its borders were found on (its size or time changed). Neither is a file with nothing to crop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CropGap {
    /// The file is missing from the library (or no longer in the catalog).
    pub missing: bool,
    /// The file changed on disk since its borders were found (its size or its time, as the scan recorded them).
    pub changed: bool,
}

/// A file with borders to crop off (`Catalog::crop_source`).
pub struct CropSource {
    /// The volume of the file's folder (its serial).
    pub volume: u64,
    /// The file's place on that volume (its folder's place, the separator, its name), in the arena `crop_source` was
    /// given.
    pub place: PathRef,
    /// The file as analyzed.
    pub size: u64,
    /// The modification time the analysis read.
    pub mtime: i64,
    /// The format the analysis found.
    pub format: Format,
    /// The stored size.
    pub width: u32,
    /// The stored height, as `width` is.
    pub height: u32,
    /// Left, top, right, bottom, stored pixels.
    pub cut: [u32; 4],
}

/// The catalog's counts of its files, pairs and queued writes (`Catalog::status`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CatalogCounts {
    /// The present files (not missing).
    pub files: u64,
    /// The files the catalog holds that were not found where they were.
    pub missing: u64,
    /// The present files with an analysis that is not a failure.
    pub analyzed: u64,
    /// The present files whose analysis failed.
    pub failed: u64,
    /// The present files with an import still due.
    pub pending: u64,
    /// The pairs of present pictures.
    pub pdq_pairs: u64,
    /// Ratings and turns not yet written into the files, and those that keep failing.
    pub queued_writes: u64,
    /// The queued writes whose last attempt failed.
    pub failed_writes: u64,
}

pub(crate) const DELETE_SIDES: &str = "DELETE FROM border_sides WHERE file_id = ?1";
/// The user's rating of a file (`ratings`), set (`?1` the file, `?2` the rating) and cleared.
pub(crate) const SET_RATING: &str = "INSERT INTO ratings(file_id, rating, updated) VALUES (?1, ?2, unixepoch())
     ON CONFLICT(file_id) DO UPDATE SET rating = excluded.rating, updated = excluded.updated";
pub(crate) const DELETE_RATING: &str = "DELETE FROM ratings WHERE file_id = ?1";
pub(crate) const SET_FILE_RATING: &str = "INSERT INTO file_ratings(file_id, value) VALUES (?1, ?2)
     ON CONFLICT(file_id) DO UPDATE SET value = excluded.value";
pub(crate) const DELETE_FILE_RATING: &str = "DELETE FROM file_ratings WHERE file_id = ?1";
/// The user's verdict on a file (`verdicts`), set (`?1` the file, `?2` the verdict's number) and cleared. A repeat of
/// the verdict a file has changes nothing, so it stamps nothing. `ON CONFLICT DO UPDATE`, not a replace, so the update
/// trigger fires (`recursive_triggers` is off).
pub(crate) const SET_VERDICT: &str = "INSERT INTO verdicts(file_id, verdict, updated) VALUES (?1, ?2, unixepoch())
     ON CONFLICT(file_id) DO UPDATE SET verdict = excluded.verdict, updated = excluded.updated
     WHERE verdict IS NOT excluded.verdict";
pub(crate) const DELETE_VERDICT: &str = "DELETE FROM verdicts WHERE file_id = ?1";
/// The fix mark of a file (`fixes`), set (`?1` the file) and cleared. A repeat set changes nothing.
pub(crate) const SET_FIX: &str = "INSERT INTO fixes(file_id, marked) VALUES (?1, unixepoch())
     ON CONFLICT(file_id) DO NOTHING";
pub(crate) const DELETE_FIX: &str = "DELETE FROM fixes WHERE file_id = ?1";

/// What recording a file did (`ScanWriter::record_file`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recorded {
    /// Recorded as it was, or the row changed since the folder was listed (its listing is older than the row): only
    /// marked seen by this scan.
    Same,
    /// A new file or a new name of one (a hard link, here or in another library folder), moved, renamed, rewritten, back
    /// from missing, given the creation time its row lacked, or the file that now has an identity another row had.
    Changed,
}

/// The row a file's identity has, as the scan needs it, with its link at the listed folder and name if it has one.
pub(crate) struct Hit {
    pub(crate) id: i64,
    pub(crate) created: Option<i64>,
    /// The row is unpaired (a new or displaced row the pairing has not settled).
    pub(crate) unpaired: bool,
    /// The file's kind is the listing's.
    pub(crate) kind_same: bool,
    /// The file's link at the listed folder and name.
    pub(crate) link: Option<HitLink>,
}

/// The link a file has at the listed folder and name (`Hit::link`).
pub(crate) struct HitLink {
    pub(crate) id: i64,
    /// Present, with the listing's extension, size, mtime and merged folder: nothing to write but the scan's mark.
    pub(crate) same: bool,
}

/// The pictures of the pairing pass, in file-id order, as columns (`Catalog::pairing_work`): picture `i` is file
/// `ids[i]`, owes its pairs when `owed[i]`, and has the stored hashes `hashes[i]` and quality `quality[i]`. The join takes
/// the columns as they are.
pub struct PairingWork {
    /// The files to pair, in order.
    pub ids: Vec<FileId>,
    /// Its pairs are owed (a `pairs_owed` row) and the pass can make them (its file is present and not pending, as
    /// `Catalog::owed_pairs` counts): the pass pairs it with the pictures before and after it. An owed picture whose
    /// file is missing or pending is only a partner here; its own pairs are made by the first pass after it is back.
    pub owed: Vec<bool>,
    /// Its kept orientations' hashes (`pg_model::pdq::ORIENTATIONS`, in `pg_analysis::pdq`'s order): what the pairs are
    /// made from, and, as `pg_model::pdq::to_blob` stores them, what `PairsWriter`'s guard compares (the pass takes them
    /// into its join, which keeps the one copy).
    pub hashes: Vec<[pg_model::pdq::Hash; pg_model::pdq::ORIENTATIONS]>,
    /// Its `pdq_quality`: with the hashes, what `PairsWriter`'s guard compares.
    pub quality: Vec<u8>,
    /// Analyses of a reliable quality with no stored hashes (`pdq_dihedral IS NULL`: made by a build before the
    /// orientation hashes, or whose hashes failed their check), of present, non-pending files: not
    /// paired, and reported. Re-importing them (a new IMPORT_VERSION) makes them pictures; it reaches only those
    /// files, so only they are counted.
    pub legacy: u64,
    /// Analyses whose stored hashes don't read as this build's (another length, or not a blob), in file-id order: left out
    /// of the load, not a failure of it (section 6). The pass has them analysed again (`PairsWriter::repend_malformed`).
    pub malformed: Vec<FileId>,
    /// The catalog's pairing marks in the load's snapshot, which the writes compare theirs with (`PairsWriter::write`).
    pub marks: PairingMarks,
}

/// What the pairing pass's pairs depend on beyond the pictures: `meta.pairing_version`, the pairing the pairs are made by
/// (another build's `Catalog::prepare` changes it and owes every pair again), and `meta.pairing_epoch`, which moves on
/// whenever an analysis or an owed row that the pairs could have been made from changes (its triggers). A write whose
/// marks are the load's needs no guard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairingMarks {
    /// The pairing version the catalog was last paired with.
    pub version: i64,
    /// The epoch of the pairs, which changes when they are recomputed.
    pub epoch: i64,
}

/// The pairing marks as `conn`'s transaction sees them.
pub(crate) fn pairing_marks(conn: &Connection) -> Result<PairingMarks> {
    let mut stmt = conn.prepare_cached(
        "SELECT (SELECT value FROM meta WHERE key = 'pairing_version'),
             (SELECT value FROM meta WHERE key = 'pairing_epoch')",
    )?;
    Ok(stmt.query_row([], |r| Ok(PairingMarks { version: r.get(0)?, epoch: r.get(1)? }))?)
}
