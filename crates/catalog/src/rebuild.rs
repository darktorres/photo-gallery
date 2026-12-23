//! The catalog's rebuild: the state machine that makes the catalog at a path into this build's layout when the file there is
//! another layout, or is not a catalog (`classify`'s `RebuildCarry` and `MoveAsideThenCreate`). `Catalog::prepare` decides
//! when; this does it, in these phases, each step one transaction on the building file (`<catalog>.building`) that also
//! writes its progress row:
//!
//! - **Start.** The old file is checkpointed and put into rollback-journal mode (`journal_mode = DELETE` must say `delete`,
//!   or another connection has it open: "catalog in use"). The first free `.replaced[.n]` name is recorded and the main file
//!   is moved to it. Its change counter and size are recorded, so the copy can tell whether the kept file changed.
//! - **Copy.** The building file is made from the build's schema, its triggers and indexes set aside (their text is kept in
//!   the file, `rebuild_ddl`). Each CARRIED table is copied in batches of at most `BATCH_ROWS` rows by its key, as appends,
//!   from the kept file (attached read-only), in two passes: first the tables that name no folder, then the folders'
//!   keys, merges and tree (`folders`, with the folders' key index made early, as the tree looks rows up by key), then
//!   the tables that name a folder (`DEFERRED`), each row through the folders as they were made. The one-table steps (the
//!   migrations' conversions, the sequences) follow.
//! - **Index.** Each index is made from its saved text, one per transaction.
//! - **Verify.** Each foreign key is checked by a paged, resumable keyset read of its child table; an orphan is a data error.
//! - **Derive.** The folders' present counts, the `counts` row (`counts::derive`) and `hash_runs` are recomputed from the
//!   rows: derived state is never carried.
//! - **Finish.** The triggers are made from their saved text, the progress tables are dropped, and `written_by` is set.
//! - **Swap.** The building file takes the name (verified by its size and last write time on a resume), and the manifest
//!   is removed.
//!
//! The manifest `<catalog>.rebuild` is written by `Staged` at each phase boundary. A process that stops at any point is
//! resumed by [`resume`] (`Catalog::prepare` calls it before it judges the file); a different build's digest restarts the
//! copy, and so does a building file that is not there to go on from. The kept file is protected by its change counter,
//! size and sidecars, checked at every resume, phase boundary and error, and before the swap: a change is `KeptChanged`,
//! and the copy starts again from the file as it is then.
//!
//! Errors: environmental ones (a full disk, I/O, a busy file, an interrupt, a changed kept file) return with the manifest
//! kept. Data errors (a UNIQUE, CHECK or NOT NULL constraint, an orphan) carry no rows: the copy starts again without them,
//! and the reason is the `Rebuilt` notice's. Corruption is retried once, then the rows are not carried (the salvage by key
//! range is not built yet).

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pg_dbfile::{any_rows, expect_rows};
use pg_model::bytes::ByteUnits;
use pg_model::notice::Carried;
use pg_model::rules::PathRules;
use pg_platform::file::{
    Staged, beside, free_mark, move_parts, read_at, rename_no_replace, size_and_time, sync_folder,
};
use pg_platform::sqlite::{AttachMode, attach_uri};
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params, params_from_iter};

use crate::convert::{Source, table_columns};
use crate::counts;
use crate::drives::Drives;
use crate::error::{Error, Result, volumes_unknown};
use crate::interrupt::interruptible;
use crate::lifecycle::{in_use, rules_mismatch, temp_on_another_volume};
use crate::progress::{FreeSpace, Keys, Meter, go_on};
use crate::schema::{Hooks, SchemaSet, Step, bring_to, name_the_build, register, version_in};
use crate::transaction::checkpoint_truncate;
use crate::tree;
use crate::types::{Rebuilt, key_version_text, rules_name};
use pg_model::progress::{PreparePhase, PrepareUnit, PrepareWatch};
#[cfg(test)]
use pg_platform::mounts::MountTable;

mod folders;
mod locate;

use folders::{Names, carried_folder, folder_filter, folder_namer, folder_value};
use locate::Locator;

/// The rows one copy batch moves, at most (one transaction each). A fixed size: a batch's rows are streamed, never held.
pub(crate) const BATCH_ROWS: i64 = 100_000;
/// The page cache of the copy, verify and derive phases, in bytes.
const COPY_CACHE: u64 = 64 * u64::MIB;
/// The page cache of the index phase, in bytes: its `CREATE INDEX` is the one large sort, so it gets more.
const INDEX_CACHE: u64 = 128 * u64::MIB;
/// The kept file's cache while its rows are read, in bytes.
const SOURCE_CACHE: u64 = 16 * u64::MIB;
/// The room a rebuild keeps free beyond what it writes.
const SPARE_ROOM: u64 = u64::GIB;
/// The manifest's format: the first line, and the digest's first input. A file of another format is not resumed.
const FORMAT: u32 = 1;
/// The copy's own shape: what its steps write, in what order, and what the building file's progress tables hold. A digest
/// input, so a building file a copy of another shape began is made again, not resumed under this one. Raised with each
/// change to the copy's steps (2: the folders are made before anything that names one is copied, `folders`).
const COPY_SHAPE: u32 = 2;
/// The suffix of the manifest beside the catalog.
const MANIFEST: &str = ".rebuild";
/// The suffix of the replacement beside the catalog.
const BUILDING: &str = ".building";
/// The suffix of a migration's copy aside while it is made ([`back_up`]).
const PARTIAL: &str = ".partial";
/// The mark the kept old catalog takes beside the name (`.replaced`, or `.replaced.1` and so on).
const KEPT_MARK: &str = ".replaced";
/// The sidecars of a database file, and the file itself last: the order a file is moved in.
const PARTS: [&str; 4] = ["-wal", "-shm", "-journal", ""];
/// The tables a building file holds for its own progress, dropped by Finish. Created with the saved DDL, in one transaction.
const REBUILD_TABLES: &str = "CREATE TABLE rebuild_ddl(seq INTEGER PRIMARY KEY, kind TEXT NOT NULL, name TEXT NOT NULL,
     sql TEXT NOT NULL);
     CREATE TABLE rebuild_progress(step TEXT PRIMARY KEY, done INTEGER NOT NULL, rows INTEGER NOT NULL) WITHOUT ROWID;
     CREATE TABLE rebuild_cursor(step TEXT NOT NULL, pos INTEGER NOT NULL, value, PRIMARY KEY(step, pos)) WITHOUT ROWID;
     CREATE TABLE rebuild_folder_map(dropped INTEGER PRIMARY KEY, kept INTEGER NOT NULL);
     CREATE INDEX rebuild_folder_map_kept ON rebuild_folder_map(kept);";
/// The progress tables' drop, at Finish.
const DROP_REBUILD_TABLES: &str =
    "DROP TABLE rebuild_folder_map; DROP TABLE rebuild_cursor; DROP TABLE rebuild_progress; DROP TABLE rebuild_ddl;";

/// Where the replacement for the catalog at `path` is made before it takes the name.
fn building_path(path: &Path) -> PathBuf {
    beside(path, BUILDING)
}

/// The manifest of the rebuild of the catalog at `path`: present from Start until the swap is done.
fn manifest_path(path: &Path) -> PathBuf {
    beside(path, MANIFEST)
}

/// Where the copy of the catalog at `path` made before it is migrated from `version` is kept.
pub(crate) fn backup_path(path: &Path, version: i64) -> PathBuf {
    beside(path, &format!(".pre-v{version}.bak"))
}

/// Copy the catalog at `path`, at `version`, aside before it is migrated forward (the migrations can't be undone, and an
/// older build refuses a catalog of a later version: going back to it is putting the copy back). Its `-wal` is merged
/// into the file first, so the copy is whole; the caller holds the catalog exclusively. The copy is flushed to disk before
/// it takes its name. A copy already there (from an earlier try of the same migration) is kept: it is the older one. The
/// copy can be stopped, and then starts again the next time.
pub(crate) fn back_up(conn: &Connection, path: &Path, version: i64, watch: &dyn PrepareWatch) -> Result<()> {
    let backup = backup_path(path, version);
    // A copy that can't be checked for is not taken as absent: the copy below would replace it.
    let kept = backup
        .try_exists()
        .map_err(|e| Error::step(format!("checking for the copy at {} before it is migrated", backup.display()), e))?;
    if kept {
        return Ok(());
    }
    watch.phase(PreparePhase::Checkpoint);
    checkpoint_truncate(conn)?;
    watch.phase(PreparePhase::Backup);
    let partial = beside(&backup, PARTIAL);
    let copied = copy_flushed(&db_file(path), &partial, watch).and_then(|()| Ok(std::fs::rename(&partial, &backup)?));
    if matches!(copied, Err(Error::Cancelled)) {
        // It is no copy of anything. The next start would remove it too, but its room is the size of the catalog.
        if let Err(error) = std::fs::remove_file(&partial) {
            tracing::warn!(copy = %partial.display(), %error, "the copy that was stopped stays until the next start");
        }
        return Err(Error::Cancelled);
    }
    copied.map_err(|e| Error::step(format!("copying the catalog to {} before it is migrated", backup.display()), e))?;
    flush_folder_of(path, "its copy before a migration");
    Ok(())
}

/// Flushes the entries of the folder of the catalog at `path`, so a rename made in it (`after` what) is durable. A folder
/// that can't be flushed undoes nothing, so it is logged.
fn flush_folder_of(path: &Path, after: &str) {
    let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    if let Err(e) = sync_folder(dir) {
        tracing::warn!(path = %path.display(), error = %e, "catalog folder not flushed after {after}");
    }
}

/// Says in the log which copies of the catalog at `path` earlier migrations kept beside it ([`backup_path`]), each with its
/// size: they are the user's to delete, and nothing here does. A copy that was never finished ([`PARTIAL`]) is no copy of
/// anything, so it is removed; nobody is writing it, since only a preparation makes one, under the lock the caller holds.
/// A folder or a file that can't be read is logged, and the preparation goes on.
pub(crate) fn note_kept_copies(path: &Path) {
    let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else { return };
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(folder = %dir.display(), %error, "the catalog's folder can't be read for its kept copies");
            return;
        }
    };
    for entry in entries.flatten() {
        let file = entry.file_name();
        let Some(kept) = file.to_str().and_then(|file| kept_copy(name, file)) else { continue };
        let copy = entry.path();
        match kept {
            Kept::Whole => {
                let bytes = entry.metadata().map_or(0, |m| m.len());
                tracing::info!(copy = %copy.display(), bytes, "a copy of the catalog, kept before a migration");
            }
            Kept::Unfinished => match std::fs::remove_file(&copy) {
                Ok(()) => tracing::info!(copy = %copy.display(), "an unfinished copy of the catalog is removed"),
                Err(error) => {
                    tracing::warn!(copy = %copy.display(), %error, "an unfinished copy of the catalog stays");
                }
            },
        }
    }
}

/// A file a migration's copy aside made: the copy, or one that was not finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kept {
    Whole,
    Unfinished,
}

/// What `file` is of the catalog named `catalog`: exactly the names [`back_up`] gives (`<catalog>.pre-v<N>.bak`, and that
/// with [`PARTIAL`]), or `None`.
fn kept_copy(catalog: &str, file: &str) -> Option<Kept> {
    let rest = file.strip_prefix(catalog)?.strip_prefix(".pre-v")?;
    let (rest, kept) = match rest.strip_suffix(PARTIAL) {
        Some(rest) => (rest, Kept::Unfinished),
        None => (rest, Kept::Whole),
    };
    let version = rest.strip_suffix(".bak")?;
    (!version.is_empty() && version.bytes().all(|b| b.is_ascii_digit())).then_some(kept)
}

/// Copy the file `from` to `to` (created, or truncated when a copy of an earlier try is there), in chunks: each chunk's
/// bytes are reported to `watch` as the copy goes, and it can stop between two. The copy is flushed to disk
/// (`PreparePhase::Fsync`) before this returns, so a rename of it after is durable.
fn copy_flushed(from: &Path, to: &Path, watch: &dyn PrepareWatch) -> Result<()> {
    use std::io::Read as _;
    const CHUNK: u64 = u64::MIB;
    let mut src = std::fs::File::open(from)?;
    let total = src.metadata()?.len();
    let mut dst = std::fs::File::create(to)?;
    let mut done: u64 = 0;
    loop {
        pg_span::tick();
        go_on(watch)?;
        // Up to a chunk per call (std's copy loop does the reads and the writes, retrying an interrupted one).
        let copied = std::io::copy(&mut (&mut src).take(CHUNK), &mut dst)?;
        if copied == 0 {
            break;
        }
        done = done.saturating_add(copied);
        watch.count(done, total, PrepareUnit::Bytes);
    }
    watch.phase(PreparePhase::Fsync);
    Ok(dst.sync_all()?)
}

/// The file SQLite opens for the catalog at `path`: the path itself, which the caller gave in a folder SQLite can open
/// (`pg_platform::sqlite::openable_folder`).
pub(crate) fn db_file(path: &Path) -> PathBuf {
    path.to_path_buf()
}

/// Attaches the file `uri` (from [`attach_uri`], bound as a BLOB) as `carried`.
fn attach_carried(conn: &Connection, uri: &[u8]) -> rusqlite::Result<()> {
    // ATTACH changes no rows: the count is the one of the connection's last write.
    any_rows(conn.execute("ATTACH DATABASE ?1 AS carried", [uri])?);
    Ok(())
}

/// Whether a rebuild of the catalog at `path` is under way: its manifest is there. `Catalog::prepare` resumes it
/// ([`resume`]) before it judges the file, and `Catalog::open` refuses the file by name (`Rebuilding`).
pub(crate) fn pending(path: &Path) -> Result<bool> {
    manifest_path(path)
        .try_exists()
        .map_err(|e| Error::step(format!("catalog {}: checking for its rebuild", path.display()), e))
}

/// Make the catalog `old` (at `path`) into a new one in this build's layout, carrying its rows when `readable` ([`Run`]).
/// `old` is the connection the change was found on; it is closed here. `why` is the first difference from this build's
/// schema, for the notice. The name holds a catalog throughout: the old file is moved aside (Start) and the replacement
/// takes the name last (Swap), with the manifest saying where the rebuild is at every point between.
pub(crate) fn rebuild(old: Connection, why: String, readable: bool, mut run: Run<'_>) -> Result<Rebuilt> {
    let _rebuild = pg_span::pg_span!(tracing::Level::INFO, "catalog.rebuild", readable = readable).entered();
    run.rebuild(old, why, readable)
}

/// Whether a catalog whose `folders` table has the columns `folder_columns` stores its folders' paths as full paths: an
/// older layout, with no `volume` per folder. Such a catalog is carried by placing each path through the mount table
/// ([`Locator`]), so it needs a table that was read.
pub(crate) fn stores_full_paths(folder_columns: &[String]) -> bool {
    !folder_columns.is_empty() && !folder_columns.iter().any(|c| c == "volume")
}

/// Resume the rebuild of the catalog at `path` whose manifest is there (`Catalog::prepare`, under the layout lock): the
/// phase the manifest names is run on, and the rebuild is finished. Returns what the finished rebuild took, or `None` when
/// the rebuild was given up: `owed` (the caller's judgement of a file) says this build would not rebuild the old file, so
/// it is put back as it was ([`Run::give_up_if_unowed`]).
pub(crate) fn resume(
    path: &Path,
    set: &SchemaSet<'_>,
    rules: PathRules,
    free_space: Option<&FreeSpace<'_>>,
    watch: &dyn PrepareWatch,
    drives: Drives<'_>,
    owed: &dyn Fn(&Path) -> Result<bool>,
) -> Result<Option<Rebuilt>> {
    let _rebuild = pg_span::pg_span!(tracing::Level::INFO, "catalog.rebuild", resumed = true).entered();
    let mut run = Run::new(path, set, rules, free_space, watch).drives(drives);
    if run.give_up_if_unowed(owed)? {
        return Ok(None);
    }
    run.resume().map(Some)
}

/// The phases of a rebuild, in order. A manifest names the one that is next.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    Start,
    Copy,
    Index,
    Verify,
    Derive,
    Finish,
    Swap,
}

impl Phase {
    /// The phase's word in the manifest.
    fn key(self) -> &'static str {
        match self {
            Phase::Start => "start",
            Phase::Copy => "copy",
            Phase::Index => "index",
            Phase::Verify => "verify",
            Phase::Derive => "derive",
            Phase::Finish => "finish",
            Phase::Swap => "swap",
        }
    }

    fn parse(word: &str) -> Option<Phase> {
        Some(match word {
            "start" => Phase::Start,
            "copy" => Phase::Copy,
            "index" => Phase::Index,
            "verify" => Phase::Verify,
            "derive" => Phase::Derive,
            "finish" => Phase::Finish,
            "swap" => Phase::Swap,
            _ => return None,
        })
    }
}

/// What the rebuild carries: the old catalog's rows, or none of them (and the reason: a data error, a rules change, or a file
/// that held no catalog). The notice says which.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Carry {
    Rows,
    Nothing(String),
}

/// The manifest of a rebuild: what it was asked, where the kept old file is, and how far it has got. Written by `Staged` at
/// each phase boundary and removed by the swap. Its text is one `key value` line per field, the values escaped.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Manifest {
    /// The digest of the build that started the copy ([`digest`]): a different build's copy starts again.
    digest: String,
    /// The phase the rebuild is in; the phase's own work is what the progress rows of the building file record.
    phase: Phase,
    /// The first difference from this build's schema (`Rebuilt::why`).
    why: String,
    /// The kept old file's name beside the catalog: the suffix chosen at Start (`.replaced`, `.replaced.1`, ...).
    kept: String,
    /// Whether the old file held a catalog (and so is read by the copy, and its counter is checked).
    readable: bool,
    /// The kept file's change counter (the header's 4 bytes at 24) and size, as Start found them and as a restart re-records.
    kept_counter: u32,
    kept_size: u64,
    carry: Carry,
    /// The building file's size and last write time, set at Finish: the identity the swap checks on a resume.
    built_size: u64,
    built_time: i64,
    /// What the copy carried (the `Carried::Rows` counts), set at Finish.
    carried_files: u64,
    carried_folders: u64,
}

impl Manifest {
    fn to_text(&self) -> String {
        let (carry, reason) = match &self.carry {
            Carry::Rows => ("rows", String::new()),
            Carry::Nothing(reason) => ("nothing", escape(reason)),
        };
        format!(
            "pg-rebuild {FORMAT}\ndigest {}\nphase {}\nwhy {}\nkept {}\nreadable {}\nkept_counter {}\nkept_size {}\n\
             carry {carry}\ncarry_reason {reason}\nbuilt_size {}\nbuilt_time {}\ncarried_files {}\ncarried_folders {}\n",
            self.digest,
            self.phase.key(),
            escape(&self.why),
            escape(&self.kept),
            u8::from(self.readable),
            self.kept_counter,
            self.kept_size,
            self.built_size,
            self.built_time,
            self.carried_files,
            self.carried_folders,
        )
    }

    fn from_text(text: &str) -> std::result::Result<Manifest, String> {
        let mut lines = text.lines();
        let header = format!("pg-rebuild {FORMAT}");
        if lines.next() != Some(header.as_str()) {
            return Err("not a rebuild's manifest of this format".to_string());
        }
        let mut fields: BTreeMap<&str, &str> = BTreeMap::new();
        for line in lines {
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            if fields.insert(key, value).is_some() {
                return Err(format!("the field {key} twice"));
            }
        }
        let phase = Phase::parse(manifest_field(&fields, "phase")?).ok_or_else(|| "an unknown phase".to_string())?;
        let carry = match manifest_field(&fields, "carry")? {
            "rows" => Carry::Rows,
            "nothing" => Carry::Nothing(unescape(manifest_field(&fields, "carry_reason")?)),
            other => return Err(format!("an unknown carry: {other}")),
        };
        Ok(Manifest {
            digest: manifest_field(&fields, "digest")?.to_string(),
            phase,
            why: unescape(manifest_field(&fields, "why")?),
            kept: unescape(manifest_field(&fields, "kept")?),
            readable: manifest_field(&fields, "readable")? == "1",
            kept_counter: u32::try_from(manifest_number(&fields, "kept_counter")?).map_err(|e| e.to_string())?,
            kept_size: manifest_number(&fields, "kept_size")?,
            carry,
            built_size: manifest_number(&fields, "built_size")?,
            built_time: manifest_field(&fields, "built_time")?.parse::<i64>().map_err(|e| e.to_string())?,
            carried_files: manifest_number(&fields, "carried_files")?,
            carried_folders: manifest_number(&fields, "carried_folders")?,
        })
    }
}

/// The value of manifest line `key`, or the error that it is missing.
fn manifest_field<'t>(fields: &BTreeMap<&str, &'t str>, key: &str) -> std::result::Result<&'t str, String> {
    fields.get(key).copied().ok_or_else(|| format!("no {key} line"))
}

/// The number of manifest line `key`.
fn manifest_number(fields: &BTreeMap<&str, &str>, key: &str) -> std::result::Result<u64, String> {
    manifest_field(fields, key)?.parse::<u64>().map_err(|e| format!("{key}: {e}"))
}

/// The manifest's escaping: a backslash and a newline, so a value is one line.
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\n', "\\n")
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The digest of the build's copy: its format, the copy's shape, its baseline, its migrations' steps, the path rules and
/// the key version. A rebuild whose digest differs from the build resuming it starts its copy again (the building file is
/// made from the schema, and by the copy, of the build that made it).
fn digest(set: &SchemaSet<'_>, rules: PathRules) -> Result<String> {
    let mut parts: Vec<Vec<u8>> = vec![
        FORMAT.to_le_bytes().to_vec(),
        COPY_SHAPE.to_le_bytes().to_vec(),
        set.baseline.as_bytes().to_vec(),
        rules_name(rules).as_bytes().to_vec(),
        key_version_text().into_bytes(),
        version_in(set)?.to_le_bytes().to_vec(),
    ];
    for migration in set.migrations {
        for step in migration.steps {
            match step {
                Step::Sql(sql) => parts.push([b"sql:".as_slice(), sql.as_bytes()].concat()),
                Step::Rust(_) => parts.push(b"rust".to_vec()),
            }
        }
    }
    // FNV-1a over the parts, each followed by a 0xff, which no part holds (the parts are text, and the numbers are
    // little-endian: the separator keeps the parts apart).
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in &parts {
        for &byte in part.iter().chain(std::iter::once(&0xff)) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    Ok(format!("{hash:016x}"))
}

/// The kept file's change counter (the 4 bytes at 24 of its header, big-endian) and size. A file too small to hold a header
/// has counter 0.
fn kept_identity(kept: &Path) -> Result<(u32, u64)> {
    let file = std::fs::File::open(kept).map_err(|e| Error::step(format!("the kept catalog {}", kept.display()), e))?;
    let size = file.metadata()?.len();
    if size < 100 {
        return Ok((0, size));
    }
    let mut counter = [0_u8; 4];
    read_at(&file, &mut counter, 24)?;
    Ok((u32::from_be_bytes(counter), size))
}

/// What has changed in the kept file since the manifest recorded it: `None` when nothing has. A kept file that is gone is a
/// change too, and so is a sidecar beside it (a hot journal, which would roll the file back when it is next opened).
fn kept_change(kept: &Path, m: &Manifest) -> Result<Option<String>> {
    match std::fs::metadata(kept) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Some("it is gone".to_string())),
        Err(e) => return Err(Error::step(format!("the kept catalog {}", kept.display()), e)),
    }
    for part in ["-wal", "-journal"] {
        if beside(kept, part).try_exists()? {
            return Ok(Some(format!("a {part} is beside it")));
        }
    }
    let (counter, size) = kept_identity(kept)?;
    if size != m.kept_size {
        return Ok(Some(format!("its size is {size} bytes, was {}", m.kept_size)));
    }
    if counter != m.kept_counter {
        return Ok(Some(format!("its change counter is {counter}, was {}", m.kept_counter)));
    }
    Ok(None)
}

/// What the file at the building name is to a rebuild that goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Building {
    /// No replacement to go on from: no file, an empty one, a part made before its schema was set down, or a damaged one.
    None,
    /// A replacement a copy began: it holds the rebuild's own tables.
    Begun,
    /// A replacement whose finish was made: it has the schema, and the rebuild's own tables are gone.
    Finished,
}

/// What the file `building` is ([`Building`]). It is opened for writing: a process that died inside a batch leaves the
/// batch's journal beside the file, which the first read rolls back, and which a read-only open can't (it fails, and
/// taking that for "no replacement" would throw the whole copy away). An error that says nothing of the file's contents
/// (it is held, the disk failed) is returned, not taken for a file to make again.
fn building_state(building: &Path) -> Result<Building> {
    if !building.try_exists()? {
        return Ok(Building::None);
    }
    pg_dbfile::configure_sqlite();
    let read = || -> Result<(i64, i64)> {
        let conn =
            Connection::open_with_flags(building, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        conn.busy_timeout(pg_dbfile::BUSY_TIMEOUT)?;
        Ok(conn.query_row(
            "SELECT coalesce(sum(name = 'rebuild_ddl'), 0), coalesce(sum(name = 'meta'), 0) FROM sqlite_schema
             WHERE type = 'table'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    };
    match read() {
        Ok((1, _)) => Ok(Building::Begun),
        Ok((_, 1)) => Ok(Building::Finished),
        Ok(_) => Ok(Building::None),
        Err(e) if corrupt(&e) => Ok(Building::None),
        Err(e) => Err(Error::step(format!("looking at the rebuild's file {}", building.display()), e)),
    }
}

/// The free bytes of the catalog's volume that what is left of a rebuild needs, from `phase` on: `kept` is the kept file's
/// size and `built` the building file's now. The replacement grows to at most the kept file's size, so what it still lacks
/// of that is asked for at every phase; until the indexes are made, the largest of them is asked for twice (its sort and
/// itself, each bounded by the same size); and a GiB more. So a rebuild that goes on is not refused for room its own file
/// already holds, and a phase that writes little (the checks, the counts, the triggers) asks for little.
fn room_left(phase: Phase, kept: u64, built: u64) -> u64 {
    let indexes = if phase <= Phase::Index { kept.saturating_mul(2) } else { 0 };
    kept.saturating_sub(built).saturating_add(indexes).saturating_add(SPARE_ROOM)
}

/// The one step of a rebuild that a failure is classified by ([`data_error`], [`corrupt`], [`out_of_space`]).
#[derive(Debug)]
struct Orphan(String);

impl std::fmt::Display for Orphan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Orphan {}

/// Whether `e` is a data error: a row the building file refuses (a UNIQUE, CHECK or NOT NULL constraint), or a row a foreign
/// key check found with no parent. Its text is the reason the rows are not carried.
fn data_error(e: &Error) -> Option<String> {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(e);
    while let Some(err) = cause {
        if let Some(orphan) = err.downcast_ref::<Orphan>() {
            return Some(orphan.0.clone());
        }
        if let Some(sqlite) = err.downcast_ref::<rusqlite::Error>() {
            if sqlite.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
                return Some(pg_model::error::chain(e));
            }
            // A column the current layout needs that the old file lacks: the old layout's rows can't be carried either.
            if let rusqlite::Error::SqlInputError { msg, .. } = sqlite
                && msg.starts_with("no such column")
            {
                return Some(pg_model::error::chain(e));
            }
        }
        cause = err.source();
    }
    None
}

/// Whether `e` is SQLite's damage report for a file: not a database, or corrupt pages.
fn corrupt(e: &Error) -> bool {
    pg_dbfile::Damage::in_chain(e).is_some()
}

/// Whether `e` is a full disk: SQLite's `SQLITE_FULL`, or the operating system's out-of-space error.
fn out_of_space(e: &Error) -> bool {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(e);
    while let Some(err) = cause {
        if let Some(sqlite) = err.downcast_ref::<rusqlite::Error>()
            && sqlite.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull)
        {
            return true;
        }
        if let Some(io) = err.downcast_ref::<std::io::Error>()
            && pg_platform::file::is_out_of_space(io)
        {
            return true;
        }
        cause = err.source();
    }
    false
}

/// The key columns of `table` in `schema`: its primary key in order, or `rowid` for a table without one. A copy reads its
/// batches in this order, and the keyset of the verify reads.
fn key_columns(conn: &Connection, schema: &str, table: &str) -> rusqlite::Result<Vec<String>> {
    let primary: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info(?1, ?2) WHERE pk > 0 ORDER BY pk")?
        .query_map([table, schema], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(if primary.is_empty() { vec!["rowid".to_string()] } else { primary })
}

/// The first and the last key of `table` in `schema`, by the first column of its key ([`key_columns`], which is indexed, so
/// each end is one lookup). `None` for a table with no rows, or whose keys are not numbers. Every key of the catalog that is
/// a number is an id or a change number, so the two ends say about how many rows there are.
fn key_span(conn: &Connection, schema: &str, table: &str) -> Result<Option<Keys>> {
    let keys = key_columns(conn, schema, table)?;
    let Some(first) = keys.first() else { return Ok(None) };
    // Two lookups, not one `SELECT min(k), max(k)`, which SQLite answers with a scan.
    let ends: (Value, Value) = conn.query_row(
        &format!(
            "SELECT (SELECT min({first}) FROM {schema}.\"{table}\"), (SELECT max({first}) FROM {schema}.\"{table}\")"
        ),
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(match ends {
        (Value::Integer(low), Value::Integer(high)) => Some((low, high)),
        _ => None,
    })
}

/// The name of the step that checks the foreign key `n` of `table`.
fn verify_step(table: &str, n: usize) -> String {
    format!("verify:{table}:{n}")
}

/// The primary key's columns of `table` in `schema`, in order (none for a table without one).
fn primary_columns(conn: &Connection, schema: &str, table: &str) -> rusqlite::Result<Vec<String>> {
    conn.prepare("SELECT name FROM pragma_table_info(?1, ?2) WHERE pk > 0 ORDER BY pk")?
        .query_map([table, schema], |r| r.get(0))?
        .collect()
}

/// Whether `name` is a table of the database `conn` has (the progress tables are dropped by Finish).
fn table_exists(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    Ok(conn.query_row("SELECT count(*) FROM sqlite_schema WHERE name = ?1", [name], |r| r.get::<_, i64>(0))? > 0)
}

/// Whether the step `step` is done: its progress row says so.
/// The folder tree's shape, once the copy is whole: every row with a parent has the path its parent's path and its name
/// make (the path is the parts joined, `tree::values`), and a volume's root has none. The foreign keys are checked by
/// the verify phase's other steps. The check is one read, so it is not a resumable step: it can run again on the same
/// copy. Compared as bytes (the names are not UTF-8 in general), so the joined text is cast back to a blob.
fn verify_tree(conn: &Connection, rules: PathRules) -> Result<()> {
    let sep = char::from(rules.sep_byte()).to_string();
    let broken: i64 = conn.query_row(
        "SELECT count(*) FROM main.folders AS c JOIN main.folders AS p ON p.id = c.parent_id
         WHERE c.path <> CAST(CASE WHEN p.path = X'' THEN c.name ELSE p.path || ?1 || c.name END AS BLOB)",
        [sep],
        |r| r.get(0),
    )?;
    if broken != 0 {
        return Err(Error::step(
            "checking the folder tree",
            Orphan(format!("{broken} folder rows whose path is not their parent's path and their name")),
        ));
    }
    Ok(())
}

fn is_done(conn: &Connection, step: &str) -> rusqlite::Result<bool> {
    let done = conn
        .query_row("SELECT done FROM rebuild_progress WHERE step = ?1", [step], |r| r.get::<_, i64>(0))
        .optional()?;
    Ok(done.unwrap_or(0) != 0)
}

/// Writes `step`'s progress row: `rows` more rows done, and the step done when `done`.
fn note_step(conn: &Connection, step: &str, rows: i64, done: bool) -> Result<()> {
    let noted = conn.execute(
        "INSERT INTO rebuild_progress(step, done, rows) VALUES (?1, ?2, ?3) \
         ON CONFLICT(step) DO UPDATE SET done = excluded.done, rows = rebuild_progress.rows + excluded.rows",
        params![step, i64::from(done), rows],
    )?;
    Ok(expect_rows(noted, 1, format_args!("the progress of {step}"))?)
}

/// The keyset cursor `step` has stored: the key of the last row it did, or `None` before its first batch.
fn read_cursor(conn: &Connection, step: &str) -> rusqlite::Result<Option<Vec<Value>>> {
    let mut stmt = conn.prepare("SELECT value FROM rebuild_cursor WHERE step = ?1 ORDER BY pos")?;
    let values: Vec<Value> = stmt.query_map([step], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    Ok((!values.is_empty()).then_some(values))
}

/// Stores `step`'s keyset cursor, replacing the one it had.
fn write_cursor(conn: &Connection, step: &str, values: &[Value]) -> Result<()> {
    // The first batch finds no cursor to replace.
    any_rows(conn.execute("DELETE FROM rebuild_cursor WHERE step = ?1", [step])?);
    for (pos, value) in values.iter().enumerate() {
        let made = conn.execute(
            "INSERT INTO rebuild_cursor(step, pos, value) VALUES (?1, ?2, ?3)",
            params![step, i64::try_from(pos).unwrap_or(i64::MAX), value],
        )?;
        expect_rows(made, 1, format_args!("the cursor of {step}"))?;
    }
    Ok(())
}

/// The `WHERE` of a keyset read after `cursor`, and its parameters: `(k1, k2) > (?1, ?2)`, or nothing before the first row.
fn cursor_clause(keys: &[String], cursor: Option<&Vec<Value>>) -> (String, Vec<Value>) {
    match cursor {
        None => (String::new(), Vec::new()),
        Some(values) => {
            let placeholders: Vec<String> = (1..=values.len()).map(|i| format!("?{i}")).collect();
            (format!("WHERE ({}) > ({})", keys.join(", "), placeholders.join(", ")), values.clone())
        }
    }
}

/// The `WHERE` of a read: the keyset's clause (empty before the first row), with a row filter ANDed to it.
fn with_filter(keyset: &str, filter: Option<&str>) -> String {
    match (keyset.is_empty(), filter) {
        (_, None) => keyset.to_string(),
        (true, Some(filter)) => format!("WHERE {filter}"),
        (false, Some(filter)) => format!("{keyset} AND {filter}"),
    }
}

/// The columns a carried row of `table` takes, as `(column, value)` pairs: each column of the new layout that the old one has
/// (or that a conversion makes, [`converted`]). The folders are copied with their paths as bytes and their keys as
/// placeholders, which the keys' recompute replaces (`copy_folder_rows`); `placeholder` is the merged folder those rows
/// name until then.
///
/// A layout that stored full paths (`full_paths`: its folders have no volume) has each one made a location as it is
/// copied ([`located`]): the volume column from its serial, the path column its place.
fn carry_columns(
    table: &str,
    new: &[String],
    old: &[String],
    old_has_volumes: bool,
    full_paths: bool,
    placeholder: Option<i64>,
) -> Result<Vec<(String, String)>> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    if matches!(table, "folders" | "folder_failures") {
        for column in new {
            // The keys and the tree's columns are made here or by the steps after the copy, whatever the old layout held.
            if column == "path_key"
                || column == "mid"
                || (table == "folders" && matches!(column.as_str(), "parent_id" | "name" | "name_key"))
            {
                continue;
            }
            if let Some(value) = located(table, column, new, old, full_paths) {
                pairs.push((column.clone(), value));
                continue;
            }
            if !old.contains(column) {
                continue;
            }
            let value = if column == "path" { "CAST(path AS BLOB)".to_string() } else { column.clone() };
            pairs.push((column.clone(), value));
        }
        // The id's decimal digits: unique to the row, and never a key a folder gets (a key ends in a terminator byte).
        pairs.push(("path_key".to_string(), "CAST(id AS BLOB)".to_string()));
        if table == "folders" {
            // The tree's columns, placeholders until `tree::link_carried` links the rows: a volume's root has its NULL parent
            // and empty name (the CHECKs' pair), and any other row is its own parent, unique to it, with its id after a NUL
            // byte as its name: no name holds a NUL, so no row the tree links takes a placeholder's (parent, name key).
            let path = pairs
                .iter()
                .find(|(column, _)| column == "path")
                .map_or_else(|| "path".to_string(), |(_, v)| v.clone());
            let root = format!("(({path}) = X'')");
            // (`||` makes text: the cast makes the bytes a blob again, as a name is.)
            let unlinked = format!("CASE WHEN {root} THEN X'' ELSE CAST(X'00' || id AS BLOB) END");
            pairs.push(("parent_id".to_string(), format!("CASE WHEN {root} THEN NULL ELSE id END")));
            pairs.push(("name".to_string(), unlinked.clone()));
            pairs.push(("name_key".to_string(), unlinked));
        }
        if new.iter().any(|c| c == "mid") {
            let mid = placeholder.ok_or(Error::Stored { what: "the merged folders are made before the folders" })?;
            pairs.push(("mid".to_string(), mid.to_string()));
        }
        return Ok(pairs);
    }
    let namer = folder_namer(table);
    for column in new {
        if let Some((_, names)) = namer.filter(|&(named, _)| named == column.as_str() && old.contains(column)) {
            // A column that names a folder names it as the copy made the folders ([`folders`]).
            pairs.push((column.clone(), folder_value(column, names)));
        } else if let Some(value) = located(table, column, new, old, full_paths) {
            pairs.push((column.clone(), value));
        } else if let Some(value) = converted(table, column, old, old_has_volumes) {
            pairs.push((column.clone(), value));
        } else if old.contains(column) {
            pairs.push((column.clone(), column.clone()));
        }
    }
    // An extension the old file named and this build doesn't hold leaves its link missing ([`converted`]'s -1), and the
    // file of an old layout's row with it (its one link), as `lifecycle::mark_unheld_missing` leaves a later build's: the
    // copy sets it with the row, not in a pass over the table.
    if matches!(table, "files" | "links") && old.iter().any(|c| c == "missing") && old.iter().any(|c| c == "ext") {
        let ext = converted(table, "ext", old, old_has_volumes).unwrap_or_else(|| "ext".to_string());
        if let Some(pair) = pairs.iter_mut().find(|pair| pair.0 == "missing") {
            pair.1 = format!("CASE WHEN ({ext}) < 0 THEN 1 ELSE missing END");
        }
    }
    Ok(pairs)
}

/// The tables the copy's second pass carries, after the folders are made (their keys, merges and tree, [`folders`]): those
/// that name a folder ([`folders::FOLDER_NAMERS`]: the links, whose merged folder is their folder's, each written once
/// with its final folder; the queued writes' parked folder; the rows that name a place), and those that name a root (the
/// notices and scan requests), which are carried after the roots.
const DEFERRED: &[&str] = &[
    "links",
    "file_writes",
    "roots",
    "root_removals",
    "scans",
    "write_parked_roots",
    "write_parked_folders",
    "folder_failures",
    "scan_requests",
    "notices",
];

/// The tables that name their folder by its place, with the column the old layout stored the place in (its full path, or its
/// place with its volume): [`carry_places`] carries them, each row's `folder_id` the row of its place.
const PLACED_ROWS: &[(&str, &str)] = &[
    ("roots", "path"),
    ("root_removals", "path"),
    ("scans", "root"),
    ("write_parked_roots", "path"),
    ("folder_failures", "path"),
];

/// Carries the rows of a [`PLACED_ROWS`] table: each row's `folder_id` is the row of its place, made with its chain when the
/// tree lacks it ([`tree::ensure_place`]), and its other columns are the old row's. The place is the old volume's and the
/// stored place when the old table had a volume, else the stored full path made a location by the locator. A row whose
/// place is not located is not carried, nor is a row whose root was not (the table names it), and the copy's log counts
/// them ([`located_filter`]).
fn carry_places(
    tx: &Transaction<'_>,
    rules: PathRules,
    table: &str,
    path_col: &str,
    locator: Option<&Locator>,
) -> Result<()> {
    let (source, old) = carry_source(tx, table)?;
    if old.is_empty() {
        return Ok(());
    }
    let new = table_columns(tx, "main", table)?;
    let keys = key_columns(tx, "carried", source)?;
    let [key] = keys.as_slice() else {
        return Err(Error::Stored { what: "a table that names a place has one key" });
    };
    let has_volume = old.iter().any(|c| c == "volume");
    // A layout that names its folder by id already keeps that id (its folders are carried under theirs).
    let has_folder = old.iter().any(|c| c == "folder_id");
    let columns: Vec<&str> = new
        .iter()
        .map(String::as_str)
        .filter(|c| (has_folder || *c != "folder_id") && old.iter().any(|o| o.as_str() == *c))
        .collect();
    let roots: Vec<String> = ["root", "root_id"]
        .iter()
        .filter(|c| columns.contains(*c))
        .map(|c| format!("{c} IN (SELECT id FROM main.roots)"))
        .collect();
    let guard = if roots.is_empty() { "1".to_string() } else { roots.join(" AND ") };
    let names = folder_namer(table).map_or(Names::Required, |(_, names)| names);
    if has_folder {
        // The folder as the copy made the folders ([`folders`]): a merged folder's rows name the kept one, and a row whose
        // folder was not carried is not.
        let cols = columns.join(", ");
        let values: Vec<String> = columns
            .iter()
            .map(|c| if *c == "folder_id" { folder_value("folder_id", names) } else { format!("s.{c}") })
            .collect();
        let folders = folder_filter(table, "folder_id", names, key).unwrap_or_else(|| "1".to_string());
        any_rows(tx.execute(
            &format!(
                "INSERT INTO main.{table} ({cols}) SELECT {} FROM carried.{source} AS s WHERE {guard} AND {folders}",
                values.join(", ")
            ),
            [],
        )?);
        return Ok(());
    }
    // A place whose row has a row of this table already (a second spelling of one place, in an older layout): one row per
    // folder, the first by key.
    let one_per_folder = if names == Names::Unique {
        format!(" AND NOT EXISTS (SELECT 1 FROM main.{table} WHERE folder_id = ?1)")
    } else {
        String::new()
    };
    let (serial, join) =
        if has_volume { ("v.serial", "LEFT JOIN main.volumes v ON v.id = s.volume") } else { ("NULL", "") };
    let rows: Vec<(Value, Value, Value)> = tx
        .prepare(&format!("SELECT s.{key}, s.{path_col}, {serial} FROM carried.{source} s {join} ORDER BY s.{key}"))?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let cols = columns.join(", ");
    let mut dropped = 0_u64;
    for (key_value, path_value, serial_value) in rows {
        let location = match (bytes_of(&path_value), &serial_value) {
            (Some(bytes), Value::Integer(volume)) => rules.parse_location(volume.cast_unsigned(), bytes),
            (Some(bytes), _) => locator.and_then(|locator| locator.locate(&rules.parse_bytes(bytes)?)),
            (None, _) => None,
        };
        let Some(location) = location else {
            dropped += 1;
            continue;
        };
        let (folder, _) = tree::ensure_place(tx, rules, &location)?;
        // The row, unless its root is not carried or its folder has a row already.
        any_rows(tx.execute(
            &format!(
                "INSERT INTO main.{table} (folder_id, {cols}) SELECT ?1, {cols} FROM carried.{source} \
                 WHERE {key} = ?2 AND {guard}{one_per_folder}"
            ),
            params![folder, key_value],
        )?);
    }
    if dropped > 0 {
        tracing::warn!(table, rows = dropped, "rows not carried: their place is not located");
    }
    Ok(())
}

/// The bytes of a stored path (a blob, or text from an older layout); `None` for any other value.
fn bytes_of(value: &Value) -> Option<&[u8]> {
    match value {
        Value::Blob(bytes) => Some(bytes.as_slice()),
        Value::Text(text) => Some(text.as_bytes()),
        _ => None,
    }
}

/// The column of each table that held a full path in a layout before locations, and is a place now (its volume in the
/// table's `volume` column).
const PLACED: &[(&str, &str)] = &[
    ("scans", "root"),
    ("folders", "path"),
    ("roots", "path"),
    ("write_parked_roots", "path"),
    ("root_removals", "path"),
    ("folder_failures", "path"),
    ("temp_leftovers", "path"),
];

/// The value a column of a carried row of `table` takes when the old layout stored full paths ([`Locator`]): a placed
/// column's place and its volume, a queued write's temp and its volume, a notice's data with its paths made locations.
/// `None` for every other column, and for any column when the old layout already stored locations.
fn located(table: &str, column: &str, new: &[String], old: &[String], full_paths: bool) -> Option<String> {
    if !full_paths {
        return None;
    }
    let has = |c: &str| old.iter().any(|o| o == c);
    let volume_of = |path: &str| format!("(SELECT id FROM main.volumes WHERE serial = carry_serial({path}))");
    if let Some(&(_, path)) = PLACED.iter().find(|(t, _)| *t == table) {
        if !has("volume") && new.iter().any(|c| c == "volume") && has(path) {
            if column == "volume" {
                return Some(volume_of(path));
            }
            if column == path {
                return Some(format!("carry_place({path})"));
            }
        }
        return None;
    }
    match (table, column) {
        ("file_writes", "temp_volume") if has("temp") && !has("temp_volume") => Some(volume_of("temp")),
        ("file_writes", "temp") if has("temp") && !has("temp_volume") => Some("carry_place(temp)".to_string()),
        ("notices", "data") if has("data") && has("kind") => Some("carry_notice(kind, data)".to_string()),
        _ => None,
    }
}

/// The rows of `table` a carry of a layout that stored full paths leaves out: a placed row whose path is not located,
/// a notice whose paths are not, and a row of a library folder that was not carried. `None` for a table it keeps whole.
fn located_filter(table: &str, old: &[String]) -> Option<String> {
    let has = |c: &str| old.iter().any(|o| o == c);
    let root_kept = |column: &str| format!("{column} IN (SELECT id FROM main.roots)");
    let placed = PLACED
        .iter()
        .find(|&&(t, path)| t == table && has(path))
        .map(|&(_, path)| format!("carry_serial({path}) IS NOT NULL"));
    let filters: Vec<String> = match table {
        "folder_failures" => placed.into_iter().chain(has("root").then(|| root_kept("root"))).collect(),
        "write_parked_roots" => placed.into_iter().chain(has("root_id").then(|| root_kept("root_id"))).collect(),
        "write_parked_folders" if has("root_id") => vec![root_kept("root_id")],
        "scan_requests" if has("root") => vec![root_kept("root")],
        "notices" => {
            let mut f = Vec::new();
            if has("data") && has("kind") {
                f.push("carry_notice(kind, data) IS NOT NULL".to_string());
            }
            if has("root") {
                f.push(format!("(root IS NULL OR {})", root_kept("root")));
            }
            f
        }
        _ => placed.into_iter().collect(),
    };
    (!filters.is_empty()).then(|| filters.join(" AND "))
}

/// The row filter of a carry of `table` (`copy_batches`, and the oracle's copy; the source aliased `s`, its key `keys`):
/// the rows the table's own rules hold it to. `pdq_pairs` keeps the distances its CHECK admits; `verdicts` the verdicts it
/// admits and the files it has; `fixes` the files it has, so one orphan row does not stop the copy. A table that names a
/// folder keeps the rows the folders' copy carries ([`folder_filter`]). For a carry of full paths, the rows
/// [`located_filter`] keeps too. The filters are ANDed; `None` when nothing filters the table.
fn carry_filter(table: &str, full_paths: bool, old: &[String], keys: &[String]) -> Result<Option<String>> {
    let mut filters: Vec<String> = match table {
        "pdq_pairs" => vec!["distance BETWEEN 0 AND 31".to_string()],
        "verdicts" => vec!["verdict BETWEEN 1 AND 3 AND file_id IN (SELECT id FROM main.files)".to_string()],
        "fixes" => vec!["file_id IN (SELECT id FROM main.files)".to_string()],
        _ => Vec::new(),
    };
    if let Some((column, names)) = folder_namer(table).filter(|(column, _)| old.iter().any(|c| c == column)) {
        let key = match (names, keys) {
            (Names::Unique, [key]) => key.as_str(),
            (Names::Unique, _) => return Err(Error::Stored { what: "a table with one row per folder has one key" }),
            _ => "",
        };
        filters.extend(folder_filter(table, column, names, key));
    }
    // A row of a library folder that was not carried (its folder merged into one that has its own) is not carried either,
    // as the old catalog's cascade would have deleted it with its root.
    if table != "roots" {
        for column in ["root", "root_id"].into_iter().filter(|column| old.iter().any(|c| c == column)) {
            filters.push(format!("(s.{column} IS NULL OR s.{column} IN (SELECT id FROM main.roots))"));
        }
    }
    if full_paths && let Some(located) = located_filter(table, old) {
        filters.push(located);
    }
    Ok((!filters.is_empty()).then(|| filters.join(" AND ")))
}

/// The old table a carried table's rows are read from, with its columns: the table itself, or for `links` in a layout
/// that had none (its files held their folder and name), the old `files`, each row of which is its file's one link
/// ([`converted`]).
fn carry_source<'t>(conn: &Connection, table: &'t str) -> Result<(&'t str, Vec<String>)> {
    let old = table_columns(conn, "carried", table)?;
    if table == "links" && old.is_empty() {
        let files = table_columns(conn, "carried", "files")?;
        if files.iter().any(|c| c == "folder_id") {
            return Ok(("files", files));
        }
    }
    Ok((table, old))
}

/// The merged folder the folders' copy names until the keys are made: the placeholder row of `mfolders` (key `x'00'`).
fn placeholder_mid(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("SELECT id FROM mfolders WHERE key = x'00'", [], |r| r.get(0))
}

/// The tables a rebuild carries over from the old catalog, in the order their foreign keys need (a table comes after the
/// tables it references). Every table of the current schema (the baseline's and the migrations') is here, in
/// `NOT_CARRIED` or in `TRANSIENT` (test constants), and in one only. A table is derived (`NOT_CARRIED`) when its rows are
/// recomputed from the carried rows rather than copied; a table is added to a list only with the change that needs it.
pub(crate) const CARRIED: &[&str] = &[
    "meta",
    // Before the walks, folders, files and library folders, which hold its ids: the old file's, or made from its files'
    // serials ([`converted`]); a carry of full paths then adds the volumes its paths are placed on ([`Locator`]).
    "volumes",
    // The directories' identities (a volume's file references of directories): their ids and identities are facts about
    // the disk. The folders' `directory_id` is not carried: a folder names its directory again at its next scan.
    "directories",
    "scans",
    // Made, not copied: one placeholder the folders hold until their keys are made ([`folders::make_keys`]).
    "mfolders",
    "folders",
    "files",
    // After the files and folders they name; made from the old files when the old layout had none ([`carry_source`]).
    "links",
    // The removals and renames by change number (`links_removed_log`, `links_listing_changed`): the rebuild keeps the link
    // ids and the change number, so the log it carries means the same thing.
    "files_log",
    // Keyed to `files` alone: its rows (each file's placeholder) are its own, and outlive a re-analysis.
    "placeholders",
    "analysis",
    // After `analysis`: its rows are keyed by the analyses'.
    "pairs_owed",
    "hashes_owed",
    "border_sides",
    "border_marks",
    // Only the pairs the distance bounds of `pdq_pairs` admit (`CHECK(distance BETWEEN 0 AND 31)`): the copy's own rows.
    "pdq_pairs",
    "ratings",
    "file_ratings",
    // Keyed to `files` alone, as the ratings are: a verdict and a fix mark are the user's, and survive a rebuild.
    "verdicts",
    "fixes",
    "file_writes",
    "roots",
    // The writes parked on an offline root or folder (`write_parked_*`): queue state, after the roots and folders they name.
    "write_parked_roots",
    "write_parked_folders",
    // A removal in progress is finished by the copy's catalog, as the old one would have finished it.
    "root_removals",
    // The disks whose lanes the user paused (D-L27): the user's choice, carried as the roots are.
    "paused_disks",
    "folder_failures",
    "views",
    "session",
    "notices",
    "file_failures",
    "ledger_ack",
    // Work the app has promised and not yet done: a scan asked for, a temp to remove.
    "scan_requests",
    "temp_leftovers",
];

/// The tables whose rows hold only while the processes that wrote them run: a rebuilt catalog starts without them. The
/// scan leases (no walk runs across a rebuild, which needs the catalog to itself), and the objects a walk set aside
/// (`deferred_ddl`: a rebuild makes every object of the schema).
/// (Only the test of `CARRIED` reads it: a rebuild copies none of these, so outside the tests the list has no reader.)
#[cfg(test)]
pub(crate) const TRANSIENT: &[&str] = &["scan_leases", "deferred_ddl"];

/// The derived tables: a rebuild copies none of their rows, and recomputes them from the carried rows in the Derive phase
/// (`folders.present`, `counts` and `hash_runs`, D27). `hash_runs` and `counts` are kept by their triggers afterwards, and
/// so are `root_sets` and the `folder_roots` it is counted by, which one step makes (`root_sets::backfill`).
/// `placeholder_marks` is derived from the placeholders pass, not from rows: the rebuilt catalog starts without marks, and
/// the next pass walks each volume once more and marks it again (D-6).
#[cfg(test)]
pub(crate) const NOT_CARRIED: &[&str] = &["hash_runs", "counts", "placeholder_marks", "root_sets", "folder_roots"];

/// The state of one rebuild: the catalog at `path` and what it is brought to, the batch size of the copy, the injected
/// failure of a test, and the points the rebuild has reached.
pub(crate) struct Run<'a> {
    path: &'a Path,
    set: SchemaSet<'a>,
    rules: PathRules,
    free_space: Option<&'a FreeSpace<'a>>,
    /// Told of each phase and how far it is, and asked at every point whether to stop ([`Run::point`]).
    watch: &'a dyn PrepareWatch,
    /// How far the phase under way is, where that can be told.
    meter: Option<Meter<'a>>,
    /// The rows a copy batch moves at most ([`BATCH_ROWS`]; a test sets it small).
    batch: i64,
    /// The commits, manifest writes and renames made so far.
    points: u64,
    /// Where the volumes are mounted, for a carry of a layout that stored full paths ([`Locator`]). Such a carry needs a
    /// table that was read (`MountTable::known`); with none, the copy is refused.
    drives: Drives<'a>,
    /// A test's injected failure: the point that fails.
    #[cfg(test)]
    fail_at: Option<u64>,
    /// The points reached, in order, by what each was (a test reads where a step falls).
    #[cfg(test)]
    reached: Vec<String>,
}

impl<'a> Run<'a> {
    pub(crate) fn new(
        path: &'a Path,
        set: &SchemaSet<'a>,
        rules: PathRules,
        free_space: Option<&'a FreeSpace<'a>>,
        watch: &'a dyn PrepareWatch,
    ) -> Run<'a> {
        Run {
            path,
            set: *set,
            rules,
            free_space,
            watch,
            meter: None,
            batch: BATCH_ROWS,
            points: 0,
            drives: Drives::Unset,
            #[cfg(test)]
            fail_at: None,
            #[cfg(test)]
            reached: Vec::new(),
        }
    }

    /// Locates an older layout's full paths through `drives` (a table that was read; see the field).
    pub(crate) fn drives(mut self, drives: Drives<'a>) -> Run<'a> {
        self.drives = drives;
        self
    }

    /// [`Run::drives`], of a table a test has.
    #[cfg(test)]
    pub(crate) fn mounts(self, table: Option<Arc<MountTable>>) -> Run<'a> {
        self.drives(table.into())
    }

    /// The phase `phase` begins: it is told, with no count yet.
    fn enter(&mut self, phase: PreparePhase) {
        self.meter = None;
        self.watch.phase(phase);
    }

    /// Counts the phase under way by `steps`.
    fn measure(&mut self, unit: PrepareUnit, steps: Vec<(String, Keys)>) {
        self.meter = Some(Meter::new(self.watch, unit, steps));
    }

    /// The step `step` has done its keys up to `key`, where that is a number.
    fn got_to(&self, step: &str, key: Option<&Value>) {
        if let (Some(meter), Some(Value::Integer(key))) = (&self.meter, key) {
            meter.at(step, *key);
        }
    }

    /// The step `step` is done, now or before this run.
    fn step_done(&mut self, step: &str) {
        if let Some(meter) = &mut self.meter {
            meter.done(step);
        }
    }

    /// Runs `work`, a long statement on `conn`, interrupted when the rebuild is to stop.
    fn long<T>(&self, conn: &Connection, work: impl FnOnce() -> Result<T>) -> Result<T> {
        interruptible(conn, &|| self.watch.stopped(), work)
    }

    /// A point a rebuild can stop at (a commit, a manifest write, a rename): it goes on from there at the next start. It
    /// does stop here when the one that watches it says so, and the log says at which point. Counted, and a test's
    /// `fail_at` fails it.
    fn point(&mut self, what: &str) -> Result<()> {
        self.points += 1;
        #[cfg(test)]
        {
            self.reached.push(what.to_string());
            if self.fail_at == Some(self.points) {
                return Err(Error::step(
                    format!("injected failure at point {} ({what})", self.points),
                    std::io::Error::other("injected"),
                ));
            }
        }
        go_on(self.watch)
            .inspect_err(|_| tracing::info!(point = what, "the rebuild stops; the next start goes on from here"))
    }

    /// Start a rebuild of the catalog at the path, from the old connection, and run it to its end.
    fn rebuild(&mut self, old: Connection, why: String, readable: bool) -> Result<Rebuilt> {
        let mut m = self.start(old, why, readable)?;
        self.drive(&mut m)
    }

    /// The manifest beside the catalog.
    fn read_manifest(&self) -> Result<Manifest> {
        let text = std::fs::read_to_string(manifest_path(self.path))
            .map_err(|e| Error::step(format!("catalog {}: reading its rebuild's manifest", self.path.display()), e))?;
        Manifest::from_text(&text).map_err(|why| {
            Error::Invalid(format!("catalog {}: its rebuild's manifest can't be read: {why}", self.path.display()))
        })
    }

    /// Gives the rebuild whose manifest is there up when this build would not start it: `owed` judges the old file (at the
    /// path before Start moved it, else the kept file) as `Catalog::prepare` judges a file, and says whether this build
    /// rebuilds it. A file this build migrates or opens (a later build added a migration for the change the rebuild was
    /// started for) is put back, unchanged, and the caller then judges it as any other. Before the swap only, and only with
    /// a kept file as the manifest recorded it: a rebuild past those is finished. Returns whether it was given up.
    ///
    /// The steps, each a point a process can stop at, and each left in a state a resume of any build reads: the building
    /// file goes; the manifest says Start (the old file is to be moved aside, and the kept file is that file moved, so a
    /// build that rebuilds it carries on from it); the kept file takes the name back; the manifest goes.
    fn give_up_if_unowed(&mut self, owed: &dyn Fn(&Path) -> Result<bool>) -> Result<bool> {
        let mut m = self.read_manifest()?;
        if m.phase == Phase::Swap {
            return Ok(false);
        }
        let kept = beside(self.path, &m.kept);
        let old = if self.path.try_exists()? {
            // Only before the move aside does the path hold the old file: from Copy on, a file there is no catalog of this
            // rebuild's, and the rebuild's own checks refuse it.
            if m.phase != Phase::Start {
                return Ok(false);
            }
            self.path.to_path_buf()
        } else {
            if !kept.try_exists()? || (m.readable && kept_change(&kept, &m)?.is_some()) {
                return Ok(false);
            }
            kept.clone()
        };
        let owed = owed(&old).unwrap_or_else(|error| {
            // A file that can't be judged is rebuilt, as the rebuild was started to: nothing is undone on a guess.
            tracing::warn!(path = %old.display(), %error, "a rebuild's old catalog can't be judged; the rebuild goes on");
            true
        });
        if owed {
            return Ok(false);
        }
        pg_dbfile::remove_database(&building_path(self.path))?;
        self.point("the building file removed")?;
        m.phase = Phase::Start;
        self.write_manifest(&m)?;
        if old == kept {
            move_parts(self.path, &PARTS, &m.kept, "").map_err(|e| {
                Error::step(format!("catalog {}: moving it back from {}", self.path.display(), m.kept), e)
            })?;
            self.point("the move back")?;
        }
        flush_folder_of(self.path, "a rebuild given up");
        std::fs::remove_file(manifest_path(self.path))
            .map_err(|e| Error::step(format!("catalog {}: removing its rebuild's manifest", self.path.display()), e))?;
        tracing::info!(
            path = %self.path.display(),
            why = %m.why,
            "a rebuild this build would not start is given up: the catalog is put back as it was"
        );
        Ok(true)
    }

    /// Resume the rebuild whose manifest is there, and run it to its end.
    fn resume(&mut self) -> Result<Rebuilt> {
        let mut m = self.read_manifest()?;
        let current = digest(&self.set, self.rules)?;
        if current != m.digest {
            // A different build copies the rows again: the kept file is the source, and the copy is not the old build's.
            let copying = matches!(m.phase, Phase::Copy | Phase::Index | Phase::Verify | Phase::Derive | Phase::Finish);
            m.digest = current;
            if copying {
                self.restart_copy(&mut m)?;
            } else {
                self.write_manifest(&m)?;
            }
        }
        self.drive(&mut m)
    }

    /// Start: the checkpoint and the rollback-journal mode, the room check, the kept name, the manifest, and the move aside.
    /// Leaves the manifest at Copy.
    fn start(&mut self, old: Connection, why: String, readable: bool) -> Result<Manifest> {
        let path = self.path;
        // A building file that is not this rebuild's (none is made without a manifest) is in the way: it is not deleted.
        let building = building_path(path);
        if building.try_exists()?
            || beside(&building, "-wal").try_exists()?
            || beside(&building, "-journal").try_exists()?
        {
            return Err(Error::RebuildBlocked { path: building.display().to_string() });
        }
        let carry = if readable {
            self.enter(PreparePhase::Checkpoint);
            pg_span::note("checkpointing the old catalog's log");
            checkpoint_truncate(&old)?;
            // The old file must have no other connection: rollback-journal mode is only taken when none has it.
            let mode: String = old.query_row("PRAGMA journal_mode = DELETE", [], |r| r.get(0))?;
            if mode != "delete" {
                return Err(in_use(path));
            }
            // Paths stored under other rules don't read as paths under these, so none of them is carried.
            match rules_mismatch(&old, self.rules) {
                Ok(None) => Carry::Rows,
                Ok(Some(reason)) => Carry::Nothing(reason),
                Err(e) => Carry::Nothing(format!("its path rules can't be read: {e}")),
            }
        } else {
            Carry::Nothing("the old file holds no catalog".to_string())
        };
        drop(old);
        let (counter, size) = kept_identity(path)?;
        self.check_room(Phase::Start, size)?;
        let kept = free_mark(path, &PARTS, KEPT_MARK)?;
        let mut m = Manifest {
            digest: digest(&self.set, self.rules)?,
            phase: Phase::Start,
            why,
            kept,
            readable,
            kept_counter: counter,
            kept_size: size,
            carry,
            built_size: 0,
            built_time: 0,
            carried_files: 0,
            carried_folders: 0,
        };
        self.write_manifest(&m)?;
        self.move_aside(&m)?;
        self.advance(&mut m, Phase::Copy)?;
        Ok(m)
    }

    /// Runs the phases from the manifest's to the swap's end, and returns what the rebuild took. A failure is classified:
    /// a data error (or corruption, once retried) restarts the copy without the rows; the others return with the manifest.
    fn drive(&mut self, m: &mut Manifest) -> Result<Rebuilt> {
        let mut retried = false;
        loop {
            let failure = match self.phases(m) {
                Ok(rebuilt) => return Ok(rebuilt),
                Err(failure) => failure,
            };
            // Stopped, not failed: the rebuild is left as it is, for the next start.
            if failure.is_stop() {
                return Err(failure);
            }
            if m.carry == Carry::Rows
                && m.phase <= Phase::Verify
                && let Some(reason) = data_error(&failure)
            {
                self.restart_without_rows(m, reason)?;
                continue;
            }
            if corrupt(&failure) {
                if !retried {
                    retried = true;
                    continue;
                }
                if m.carry == Carry::Rows {
                    let reason = match data_error(&failure) {
                        Some(text) => text,
                        None => format!("its rows can't be read: {failure}"),
                    };
                    self.restart_without_rows(m, reason)?;
                    continue;
                }
            }
            return Err(self.settle(m, failure));
        }
    }

    /// The error a failed run returns: the kept file's change, if there is one (the copy then starts again), else the
    /// failure itself, as a full disk when it is one.
    fn settle(&mut self, m: &mut Manifest, failure: Error) -> Error {
        match self.check_kept(m) {
            Err(kept_changed) => kept_changed,
            // The indexes' sorts write to the temporary files' drive, which may be the one that filled: the error is the
            // same, and their files are gone by now, so nothing tells which it was.
            Ok(()) if out_of_space(&failure) => Error::OutOfSpace {
                path: self.path.display().to_string(),
                temp: temp_on_another_volume(self.path).map(|temp| temp.display().to_string()),
            },
            Ok(()) => failure,
        }
    }

    /// The phases from the manifest's, to the swap's. A phase that needs the building file and finds none to go on from goes
    /// back to the copy: a process died while it started the copy again ([`Run::restart_copy`]), or the file was deleted.
    /// Asked once, where the run starts or goes on after a failure: within a run each phase leaves the file to the next.
    fn phases(&mut self, m: &mut Manifest) -> Result<Rebuilt> {
        if !self.can_go_on(m.phase)? {
            tracing::warn!(
                path = %self.path.display(),
                phase = ?m.phase,
                "the rebuild's file is not there to go on from; the copy starts again"
            );
            self.restart_copy(m)?;
        }
        loop {
            match m.phase {
                Phase::Start => {
                    self.move_aside(m)?;
                    self.advance(m, Phase::Copy)?;
                }
                Phase::Copy => {
                    self.enter(PreparePhase::Carry);
                    self.check_kept(m)?;
                    self.check_room(m.phase, m.kept_size)?;
                    self.make_building()?;
                    let mut conn = self.open_building(COPY_CACHE)?;
                    self.copy(&mut conn, m)?;
                    self.close(conn)?;
                    self.advance(m, Phase::Index)?;
                }
                Phase::Index => {
                    self.enter(PreparePhase::Index);
                    self.check_kept(m)?;
                    self.check_room(m.phase, m.kept_size)?;
                    let mut conn = self.open_building(INDEX_CACHE)?;
                    self.index(&mut conn)?;
                    self.close(conn)?;
                    self.advance(m, Phase::Verify)?;
                }
                Phase::Verify => {
                    self.enter(PreparePhase::Verify);
                    self.check_kept(m)?;
                    self.check_room(m.phase, m.kept_size)?;
                    let mut conn = self.open_building(COPY_CACHE)?;
                    self.verify(&mut conn)?;
                    self.close(conn)?;
                    self.advance(m, Phase::Derive)?;
                }
                Phase::Derive => {
                    self.enter(PreparePhase::Derive);
                    self.check_kept(m)?;
                    self.check_room(m.phase, m.kept_size)?;
                    let mut conn = self.open_building(COPY_CACHE)?;
                    self.derive(&mut conn)?;
                    self.close(conn)?;
                    self.advance(m, Phase::Finish)?;
                }
                Phase::Finish => {
                    self.enter(PreparePhase::Finish);
                    self.check_kept(m)?;
                    self.check_room(m.phase, m.kept_size)?;
                    let mut conn = self.open_building(COPY_CACHE)?;
                    self.finish(&mut conn, m)?;
                    self.close(conn)?;
                    let building = building_path(self.path);
                    self.enter(PreparePhase::Fsync);
                    std::fs::OpenOptions::new().write(true).open(&building)?.sync_all()?;
                    let (size, time) = size_and_time(&std::fs::metadata(&building)?)?;
                    m.built_size = size;
                    m.built_time = time;
                    self.advance(m, Phase::Swap)?;
                }
                Phase::Swap => return self.swap(m),
            }
        }
    }

    /// Moves the old file aside, to the kept name: the sidecars first, then the main file. Nothing is there to move on a
    /// resume whose move was made.
    fn move_aside(&mut self, m: &Manifest) -> Result<()> {
        let path = self.path;
        if !path.try_exists()? {
            return Ok(());
        }
        move_parts(path, &PARTS, "", &m.kept)
            .map_err(|e| Error::step(format!("catalog {}: moving it aside to {}", path.display(), m.kept), e))?;
        self.point("the move aside")
    }

    /// Makes the building file with the build's schema, its triggers and indexes set aside, unless one a copy began is there.
    fn make_building(&mut self) -> Result<()> {
        let building = building_path(self.path);
        if building_state(&building)? == Building::Begun {
            return Ok(());
        }
        pg_dbfile::remove_database(&building)?;
        let mut conn = self.open_building(COPY_CACHE)?;
        bring_to(&conn, &self.set, self.rules, version_in(&self.set)?, &Hooks::none())?;
        let saved: Vec<(String, String, String)> = {
            let mut stmt = conn.prepare(
                "SELECT type, name, sql FROM sqlite_schema WHERE type IN ('index', 'trigger') AND sql IS NOT NULL \
                 ORDER BY rowid",
            )?;
            let rows: Vec<(String, String, String)> =
                stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
            rows
        };
        // The saved text and the drops are one transaction with the progress tables' creation: a file that has the tables
        // has its indexes and triggers set aside.
        let tx = conn.transaction()?;
        tx.execute_batch(REBUILD_TABLES)?;
        for (seq, (kind, name, sql)) in saved.iter().enumerate() {
            let made = tx.execute(
                "INSERT INTO rebuild_ddl(seq, kind, name, sql) VALUES (?1, ?2, ?3, ?4)",
                params![i64::try_from(seq).unwrap_or(i64::MAX), kind, name, sql],
            )?;
            expect_rows(made, 1, format_args!("the saved {kind} {name}"))?;
            let object = if kind == "index" { "INDEX" } else { "TRIGGER" };
            tx.execute_batch(&format!("DROP {object} \"{}\"", name.replace('"', "\"\"")))?;
        }
        tx.commit()?;
        self.point("the building file's schema")?;
        self.close(conn)
    }

    /// The building file's connection: rollback-journal mode, full synchronous commits, exclusive, foreign keys off (the
    /// copy's order is the keys', and the verify phase checks them), and the phase's page cache, of `cache` bytes.
    fn open_building(&self, cache: u64) -> Result<Connection> {
        let building = building_path(self.path);
        let mut conn = Connection::open(&building)
            .map_err(|e| Error::step(format!("catalog {}: opening its rebuild's file", self.path.display()), e))?;
        pg_dbfile::install_progress(&mut conn, None)?;
        conn.busy_timeout(pg_dbfile::BUSY_TIMEOUT)?;
        // Only an empty file takes this: the building file is made empty, so it is incremental from its first page.
        conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        conn.execute_batch(
            "PRAGMA journal_mode = DELETE; PRAGMA synchronous = FULL; PRAGMA foreign_keys = OFF;
             PRAGMA temp_store = FILE; PRAGMA locking_mode = EXCLUSIVE;",
        )?;
        pg_dbfile::set_cache_size(&conn, cache)?;
        register(&conn, self.rules)?;
        Ok(conn)
    }

    fn close(&mut self, conn: Connection) -> Result<()> {
        conn.close().map_err(|(_, e)| Error::from(e))
    }

    /// Copy: every CARRIED table in batches, then the one-table steps. Attaches the kept file for the copy and detaches it.
    fn copy(&mut self, conn: &mut Connection, m: &Manifest) -> Result<()> {
        if m.carry != Carry::Rows {
            return Ok(());
        }
        let kept = beside(self.path, &m.kept);
        let uri = attach_uri(&kept, AttachMode::Ro)
            .map_err(|e| Error::step(format!("the kept catalog {}", kept.display()), e))?;
        attach_carried(conn, &uri)
            .map_err(|e| Error::step(format!("attaching the kept catalog {}", kept.display()), e))?;
        // The attached file's own page cache (each attached database has its pager).
        pg_dbfile::set_attached_cache_size(conn, "carried", SOURCE_CACHE)?;
        let old_has_volumes = !table_columns(conn, "carried", "volumes")?.is_empty();
        // A layout that stored full paths (its folders have no volume) has them made locations as they are copied.
        let old_folders = table_columns(conn, "carried", "folders")?;
        let full_paths = stores_full_paths(&old_folders);
        let locator = if full_paths {
            // The table places the full paths, so it must be one that was read: an unknown one would place none, and the
            // copy would drop their rows. Refused before the locator is installed; the manifest stays at this phase, and a
            // later preparation resumes it once a table is known.
            let mounts =
                self.drives.known(self.watch, PreparePhase::Carry)?.ok_or_else(|| volumes_unknown(self.path))?;
            let locator = Arc::new(Locator::new(conn, self.rules, mounts)?);
            locator.install(conn)?;
            Some(locator)
        } else {
            None
        };
        if let Some(locator) = &locator {
            // Before the first row that names a volume: every volume a path may be placed on.
            self.once(conn, "copy:located-volumes", |tx| {
                let mut stmt = tx.prepare(
                    "INSERT INTO main.volumes(serial, label, guid_path) VALUES (?1, ?2, ?3)
                     ON CONFLICT(serial) DO UPDATE SET
                         label = CASE WHEN excluded.label <> '' THEN excluded.label ELSE label END,
                         guid_path = CASE WHEN excluded.guid_path <> '' THEN excluded.guid_path ELSE guid_path END",
                )?;
                for (serial, label, guid_path) in locator.volumes() {
                    let made = stmt.execute(params![serial.cast_signed(), label, guid_path])?;
                    expect_rows(made, 1, format_args!("the located volume {serial:x}"))?;
                }
                Ok(())
            })?;
        }
        // How far the copy is, by the keys of the tables it reads; the folders are gone through twice more.
        let mut steps = Vec::new();
        for table in CARRIED {
            let (source, old) = carry_source(conn, table)?;
            if !old.is_empty()
                && let Some(keys) = key_span(conn, "carried", source)?
            {
                if *table == "folders" {
                    steps.extend(["copy:keys", "copy:tree"].map(|step| (step.to_string(), keys)));
                }
                steps.push((format!("copy:{table}"), keys));
            }
        }
        self.measure(PrepareUnit::Rows, steps);
        // The first pass: the tables that name no folder or root. Then the folders ([`folders`]): their keys, the folders
        // that share one merged, the key index the tree looks them up by, the tree (`tree::link_carried`), and the merged
        // folders none is in. Then the second pass, the tables that name a folder or a root, through the folders as made.
        let locator = locator.as_deref();
        for table in CARRIED.iter().copied().filter(|table| !DEFERRED.contains(table)) {
            self.copy_one(conn, table, old_has_volumes, full_paths, locator)?;
        }
        let (rules, set, batch) = (self.rules, self.set, self.batch);
        self.paged(conn, "copy:keys", |tx, after| folders::keys_page(tx, rules, after, batch))?;
        self.once(conn, "copy:merge", |tx| folders::merge_same_keys(tx).map(|_| ()))?;
        self.make_index_early(conn, "folders_path_key")?;
        self.paged(conn, "copy:tree", |tx, after| tree::link_carried_page(tx, rules, after, batch))?;
        self.once(conn, "copy:mfolders-unused", folders::drop_unused_merged)?;
        for table in CARRIED.iter().copied().filter(|table| DEFERRED.contains(table)) {
            self.copy_one(conn, table, old_has_volumes, full_paths, locator)?;
        }
        if full_paths {
            // What the carry of full paths left out, logged by table: the rows whose path neither the mount table nor the old
            // files place, and the rows of a library folder so left out.
            self.once(conn, "copy:located-log", |tx| {
                for table in CARRIED {
                    let (source, old) = carry_source(tx, table)?;
                    let Some(filter) = located_filter(table, &old).filter(|_| !old.is_empty()) else { continue };
                    let dropped: i64 = tx.query_row(
                        &format!("SELECT count(*) FROM carried.{source} WHERE NOT ({filter})"),
                        [],
                        |r| r.get(0),
                    )?;
                    if dropped > 0 {
                        tracing::warn!(table, rows = dropped, "rows not carried: their folder was not located");
                    }
                }
                Ok(())
            })?;
        }
        // The one-table steps after the rows: the borders still due (the old layout's `analysis.borders_due`), the keys, the
        // migrations' conversions, and the id high-water marks.
        self.once(conn, "copy:borders", |tx| {
            if table_columns(tx, "carried", "analysis")?.iter().any(|c| c == "borders_due") {
                any_rows(tx.execute(
                    "UPDATE main.files SET borders_due = 1 WHERE id IN (SELECT file_id FROM carried.analysis WHERE borders_due = 1)",
                    [],
                )?);
            }
            Ok(())
        })?;
        self.once(conn, "copy:convert", |tx| {
            // The migrations' conversions, in order (a migration of SQL alone has none).
            for step in set.migrations.iter().flat_map(|migration| migration.steps.iter()) {
                if let Step::Rust(convert) = *step {
                    convert(tx, Source::Carried, rules)?;
                }
            }
            Ok(())
        })?;
        self.once(conn, "copy:sequences", carry_sequences)?;
        conn.execute_batch("DETACH DATABASE carried")?;
        Ok(())
    }

    /// One table of the copy, unless its step is done: the meta, the merged folders, the volumes, a table that names a place
    /// ([`carry_places`]), or its batches.
    fn copy_one(
        &mut self,
        conn: &mut Connection,
        table: &str,
        old_has_volumes: bool,
        full_paths: bool,
        locator: Option<&Locator>,
    ) -> Result<()> {
        let step = format!("copy:{table}");
        if is_done(conn, &step)? {
            self.step_done(&step);
            return Ok(());
        }
        let rules = self.rules;
        match table {
            "meta" => self.copy_meta(conn, &step),
            "mfolders" => self.once(conn, &step, |tx| {
                any_rows(tx.execute("INSERT INTO mfolders(key) VALUES (x'00') ON CONFLICT(key) DO NOTHING", [])?);
                Ok(())
            }),
            "volumes" if !old_has_volumes => self.once(conn, &step, |tx| {
                if table_columns(tx, "carried", "files")?.iter().any(|c| c == "volume") {
                    any_rows(tx.execute(
                        "INSERT OR IGNORE INTO main.volumes(serial) SELECT DISTINCT volume FROM carried.files \
                         WHERE volume IS NOT NULL",
                        [],
                    )?);
                }
                Ok(())
            }),
            _ => match PLACED_ROWS.iter().find(|(placed, _)| *placed == table) {
                Some(&(_, path_col)) => self.once(conn, &step, |tx| carry_places(tx, rules, table, path_col, locator)),
                None => self.copy_batches(conn, table, old_has_volumes, full_paths, &step),
            },
        }
    }

    /// One step in pages, each its own transaction with the step's cursor (the last id it did): `page` does the rows after
    /// an id and returns the last one it did, or `None` when none is left, which marks the step done. A resume starts after
    /// the last page committed.
    fn paged(
        &mut self,
        conn: &mut Connection,
        step: &str,
        mut page: impl FnMut(&Transaction<'_>, i64) -> Result<Option<i64>>,
    ) -> Result<()> {
        if is_done(conn, step)? {
            self.step_done(step);
            return Ok(());
        }
        loop {
            pg_span::tick();
            let tx = conn.transaction()?;
            let after = match read_cursor(&tx, step)?.as_deref() {
                Some([Value::Integer(id)]) => *id,
                _ => 0,
            };
            let last = page(&tx, after)?;
            if let Some(last) = last {
                write_cursor(&tx, step, &[Value::Integer(last)])?;
            }
            note_step(&tx, step, 0, last.is_none())?;
            tx.commit()?;
            match last {
                Some(last) => self.got_to(step, Some(&Value::Integer(last))),
                None => self.step_done(step),
            }
            self.point(step)?;
            if last.is_none() {
                return Ok(());
            }
        }
    }

    /// One step as one transaction: `work` runs in it, and the step is marked done with it.
    fn once(
        &mut self,
        conn: &mut Connection,
        step: &str,
        work: impl FnOnce(&Transaction<'_>) -> Result<()>,
    ) -> Result<()> {
        if is_done(conn, step)? {
            self.step_done(step);
            return Ok(());
        }
        let tx = conn.transaction()?;
        self.long(&tx, || work(&tx))?;
        note_step(&tx, step, 0, true)?;
        tx.commit()?;
        self.step_done(step);
        self.point(step)
    }

    /// The `meta` rows the copy keeps: the old file's values, except the keys this build owns (`path_rules`, `vacuum_owed`,
    /// `key_version`, and `upgrade_root_sets`: the derive counts every file), and only for the keys the new catalog seeds.
    fn copy_meta(&mut self, conn: &mut Connection, step: &str) -> Result<()> {
        let new = table_columns(conn, "main", "meta")?;
        let old = table_columns(conn, "carried", "meta")?;
        let columns: Vec<String> = new.into_iter().filter(|c| old.contains(c)).collect();
        let tx = conn.transaction()?;
        if !columns.is_empty() {
            let list = columns.join(", ");
            any_rows(tx.execute(
                &format!(
                    "INSERT OR REPLACE INTO main.meta ({list}) SELECT {list} FROM carried.meta \
                     WHERE key IN (SELECT key FROM main.meta) AND key NOT IN ('path_rules', 'vacuum_owed', 'key_version', 'upgrade_root_sets')"
                ),
                [],
            )?);
        }
        note_step(&tx, step, 0, true)?;
        tx.commit()?;
        self.point(step)
    }

    /// One table's rows, in batches of at most `self.batch`: each batch is an append of the next keys of the kept table, and
    /// its last key is the cursor the next batch starts after.
    fn copy_batches(
        &mut self,
        conn: &mut Connection,
        table: &str,
        old_has_volumes: bool,
        full_paths: bool,
        step: &str,
    ) -> Result<()> {
        let new = table_columns(conn, "main", table)?;
        let (source, old) = carry_source(conn, table)?;
        if old.is_empty() {
            // The old file has no such table: nothing to carry, as the one-transaction copy had.
            return self.once(conn, step, |_| Ok(()));
        }
        let placeholder = match table {
            "folders" | "folder_failures" if new.iter().any(|c| c == "mid") => Some(placeholder_mid(conn)?),
            _ => None,
        };
        let pairs = carry_columns(table, &new, &old, old_has_volumes, full_paths, placeholder)?;
        if pairs.is_empty() {
            return self.once(conn, step, |_| Ok(()));
        }
        let columns: Vec<&str> = pairs.iter().map(|(column, _)| column.as_str()).collect();
        let values: Vec<&str> = pairs.iter().map(|(_, value)| value.as_str()).collect();
        let keys = key_columns(conn, "carried", source)?;
        let keys_sql = keys.join(", ");
        // The rows the table's own rules hold it to (`carry_filter`).
        let filter = carry_filter(table, full_paths, &old, &keys)?;
        loop {
            let tx = conn.transaction()?;
            let cursor = read_cursor(&tx, step)?;
            let (keyset, params) = cursor_clause(&keys, cursor.as_ref());
            let clause = with_filter(&keyset, filter.as_deref());
            let inserted = i64::try_from(tx.execute(
                &format!(
                    "INSERT INTO main.{table} ({}) SELECT {} FROM carried.{source} AS s {clause} ORDER BY {keys_sql} LIMIT {}",
                    columns.join(", "),
                    values.join(", "),
                    self.batch
                ),
                params_from_iter(params.iter()),
            )?)
            .unwrap_or(0);
            if inserted > 0 {
                // The batch's last key, in the kept table's order: the rows it appended are the first `inserted` after the cursor.
                let last: Vec<Value> = tx.query_row(
                    &format!(
                        "SELECT {keys_sql} FROM carried.{source} AS s {clause} ORDER BY {keys_sql} LIMIT 1 OFFSET {}",
                        inserted - 1
                    ),
                    params_from_iter(params.iter()),
                    |r| (0..keys.len()).map(|i| r.get::<_, Value>(i)).collect::<rusqlite::Result<Vec<Value>>>(),
                )?;
                write_cursor(&tx, step, &last)?;
            }
            let done = inserted < self.batch;
            let got_to = if done { None } else { read_cursor(&tx, step)?.and_then(|key| key.into_iter().next()) };
            note_step(&tx, step, inserted, done)?;
            tx.commit()?;
            if done {
                self.step_done(step);
            } else {
                self.got_to(step, got_to.as_ref());
            }
            self.point(step)?;
            if done {
                return Ok(());
            }
        }
    }

    /// Index: each index from its saved text, one per transaction (`CREATE INDEX` on a large table is the one long statement
    /// a resume may repeat, at most that one index).
    fn index(&mut self, conn: &mut Connection) -> Result<()> {
        let ddl: Vec<(String, String)> = {
            let mut stmt = conn.prepare("SELECT name, sql FROM rebuild_ddl WHERE kind = 'index' ORDER BY seq")?;
            let rows: Vec<(String, String)> =
                stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            rows
        };
        self.measure(PrepareUnit::Parts, ddl.iter().map(|(name, _)| (format!("index:{name}"), (1, 1))).collect());
        for (name, sql) in ddl {
            self.make_index(conn, &name, &sql)?;
        }
        Ok(())
    }

    /// One saved index, made in its own transaction, unless its step is done (an index the copy made early is skipped here).
    fn make_index(&mut self, conn: &mut Connection, name: &str, sql: &str) -> Result<()> {
        self.once(conn, &format!("index:{name}"), |tx| Ok(tx.execute_batch(sql)?))
    }

    /// The saved index `name` made during the copy, ahead of the Index phase (which then skips it): an index of a table
    /// that is small (it grows with the folders, not the files) that a copy step looks its rows up by.
    fn make_index_early(&mut self, conn: &mut Connection, name: &str) -> Result<()> {
        let sql: String = conn
            .query_row("SELECT sql FROM rebuild_ddl WHERE kind = 'index' AND name = ?1", [name], |r| r.get(0))
            .optional()?
            .ok_or(Error::Stored { what: "the saved index the copy makes early" })?;
        self.make_index(conn, name, &sql)
    }

    /// Verify: every foreign key of every table, checked by a paged keyset read of the child table. A page with an orphan is
    /// a data error, so the rows are not carried.
    fn verify(&mut self, conn: &mut Connection) -> Result<()> {
        let tables: Vec<String> = {
            let mut stmt = conn.prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")?;
            let rows: Vec<String> = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            rows
        };
        let (mut checks, mut steps) = (Vec::new(), Vec::new());
        for table in tables {
            let keys = key_span(conn, "main", &table)?;
            for (n, fk) in foreign_keys(conn, &table)?.into_iter().enumerate() {
                steps.extend(keys.map(|keys| (verify_step(&table, n), keys)));
                checks.push((table.clone(), n, fk));
            }
        }
        self.measure(PrepareUnit::Rows, steps);
        self.long(conn, || verify_tree(conn, self.rules))?;
        for (table, n, fk) in checks {
            self.verify_fk(conn, &table, n, &fk)?;
        }
        Ok(())
    }

    fn verify_fk(&mut self, conn: &mut Connection, table: &str, n: usize, fk: &ForeignKey) -> Result<()> {
        let step = verify_step(table, n);
        if is_done(conn, &step)? {
            self.step_done(&step);
            return Ok(());
        }
        let keys = key_columns(conn, "main", table)?;
        let child_keys: Vec<String> = keys.iter().map(|k| format!("c.{k}")).collect();
        let not_null: Vec<String> = fk.from.iter().map(|f| format!("c.{f} IS NOT NULL")).collect();
        let matches: Vec<String> = fk.from.iter().zip(&fk.to).map(|(f, t)| format!("p.{t} = c.{f}")).collect();
        let violated = format!(
            "(({}) AND NOT EXISTS (SELECT 1 FROM main.\"{}\" AS p WHERE {}))",
            not_null.join(" AND "),
            fk.parent,
            matches.join(" AND ")
        );
        let key_list = child_keys.join(", ");
        loop {
            let tx = conn.transaction()?;
            let cursor = read_cursor(&tx, &step)?;
            let (clause, params) = cursor_clause(&child_keys, cursor.as_ref());
            let (count, last, orphan) = {
                let mut stmt = tx.prepare(&format!(
                    "SELECT {key_list}, {violated} FROM main.\"{table}\" AS c {clause} ORDER BY {key_list} LIMIT {}",
                    self.batch
                ))?;
                let mut rows = stmt.query(params_from_iter(params.iter()))?;
                let mut count: i64 = 0;
                let mut last: Option<Vec<Value>> = None;
                let mut orphan: Option<String> = None;
                while let Some(row) = rows.next()? {
                    count += 1;
                    let key: Vec<Value> =
                        (0..keys.len()).map(|i| row.get::<_, Value>(i)).collect::<rusqlite::Result<_>>()?;
                    if orphan.is_none() && row.get::<_, i64>(keys.len())? != 0 {
                        orphan = Some(format!(
                            "{table}: the row {key:?} has no {} row for its {} (foreign key {n})",
                            fk.parent,
                            fk.from.join(", ")
                        ));
                    }
                    last = Some(key);
                }
                (count, last, orphan)
            };
            if let Some(text) = orphan {
                // Nothing was written by this page: the transaction is dropped, and the copy starts again without the rows.
                return Err(Error::step(format!("checking the foreign keys of {table}"), Orphan(text)));
            }
            if let Some(last) = &last {
                write_cursor(&tx, &step, last)?;
            }
            let done = count < self.batch;
            note_step(&tx, &step, 0, done)?;
            tx.commit()?;
            if done {
                self.step_done(&step);
            } else {
                self.got_to(&step, last.as_ref().and_then(|key| key.first()));
            }
            self.point(&step)?;
            if done {
                return Ok(());
            }
        }
    }

    /// Derive: the folders' present counts (in batches of folder ids), the `counts` row (`counts::derive`), and `hash_runs`
    /// per kind, each from the rows. Idempotent per step, so a resume runs it again where it stopped.
    fn derive(&mut self, conn: &mut Connection) -> Result<()> {
        let parts = ["derive:folders", "derive:root_sets", "derive:counts", "derive:hash_runs:0", "derive:hash_runs:1"];
        self.measure(PrepareUnit::Parts, parts.map(|step| (step.to_string(), (1, 1))).to_vec());
        let step = "derive:folders";
        loop {
            let tx = conn.transaction()?;
            let after = match read_cursor(&tx, step)? {
                Some(values) => match values.first() {
                    Some(Value::Integer(id)) => *id,
                    _ => 0,
                },
                None => 0,
            };
            let upto: Option<i64> = tx.query_row(
                "SELECT max(id) FROM (SELECT id FROM folders WHERE id > ?1 ORDER BY id LIMIT ?2)",
                params![after, self.batch],
                |r| r.get(0),
            )?;
            let Some(upto) = upto else {
                note_step(&tx, step, 0, true)?;
                tx.commit()?;
                self.step_done(step);
                self.point(step)?;
                break;
            };
            any_rows(tx.execute(
                "UPDATE folders SET present = (SELECT count(*) FROM links AS l WHERE l.folder_id = folders.id AND l.missing = 0) \
                 WHERE id > ?1 AND id <= ?2",
                params![after, upto],
            )?);
            write_cursor(&tx, step, &[Value::Integer(upto)])?;
            note_step(&tx, step, 0, false)?;
            tx.commit()?;
            self.point(step)?;
        }
        // The whole recount of the lane totals' rows in one statement (`root_sets::backfill`): nothing is owed after it.
        self.once(conn, "derive:root_sets", |tx| crate::root_sets::backfill(tx))?;
        self.once(conn, "derive:counts", |tx| counts::derive(tx))?;
        for (kind, column) in [(0_i64, "file_hash"), (1_i64, "pixel_hash")] {
            self.once(conn, &format!("derive:hash_runs:{kind}"), |tx| {
                any_rows(tx.execute("DELETE FROM hash_runs WHERE kind = ?1", [kind])?);
                derive_hash_runs_kind(tx, kind, column)
            })?;
        }
        Ok(())
    }

    /// Finish: the triggers from their saved text, the progress tables dropped, `written_by` set, all in one transaction;
    /// then the lock is let go and the carried counts are read. A finish that was made (the progress tables are gone) is
    /// not made again.
    fn finish(&mut self, conn: &mut Connection, m: &mut Manifest) -> Result<()> {
        if table_exists(conn, "rebuild_progress")? {
            let tx = conn.transaction()?;
            let triggers: Vec<String> = {
                let mut stmt = tx.prepare("SELECT sql FROM rebuild_ddl WHERE kind = 'trigger' ORDER BY seq")?;
                let rows: Vec<String> = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
                rows
            };
            for sql in &triggers {
                tx.execute_batch(sql)?;
            }
            tx.execute_batch(DROP_REBUILD_TABLES)?;
            name_the_build(&tx)?;
            tx.commit()?;
            self.point("the finish")?;
        }
        conn.pragma_update(None, "locking_mode", "NORMAL")?;
        if m.carry == Carry::Rows {
            let files: i64 = conn.query_row("SELECT files FROM counts WHERE id = 1", [], |r| r.get(0))?;
            let folders: i64 = conn.query_row("SELECT count(*) FROM roots", [], |r| r.get(0))?;
            m.carried_files = u64::try_from(files).unwrap_or(0);
            m.carried_folders = u64::try_from(folders).unwrap_or(0);
        }
        Ok(())
    }

    /// Swap: the building file takes the name (`rename_no_replace`: the path is free once the old file is moved), the
    /// folder is flushed, and the manifest is removed. On a resume, a path already holding the built file (identity: size
    /// and last write time) is the swap made; any other file there is `RebuildBlocked`.
    fn swap(&mut self, m: &mut Manifest) -> Result<Rebuilt> {
        self.enter(PreparePhase::Swap);
        self.check_kept(m)?;
        let path = self.path;
        let building = building_path(path);
        let built = (m.built_size, m.built_time);
        match std::fs::metadata(path) {
            Ok(meta) => {
                if size_and_time(&meta)? != built || building.try_exists()? {
                    return Err(Error::RebuildBlocked { path: path.display().to_string() });
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Err(e) = rename_no_replace(&building, path) {
                    return Err(if e.kind() == std::io::ErrorKind::AlreadyExists {
                        Error::RebuildBlocked { path: path.display().to_string() }
                    } else {
                        Error::Io(e)
                    });
                }
                self.point("the swap")?;
            }
            Err(e) => return Err(Error::Io(e)),
        }
        flush_folder_of(path, "its rebuild");
        std::fs::remove_file(manifest_path(path))
            .map_err(|e| Error::step(format!("catalog {}: removing its rebuild's manifest", path.display()), e))?;
        let carried = match &m.carry {
            Carry::Rows => Carried::Rows { files: m.carried_files, folders: m.carried_folders },
            Carry::Nothing(reason) => Carried::Nothing { reason: reason.clone() },
        };
        Ok(Rebuilt { kept: beside(path, &m.kept), why: m.why.clone(), carried })
    }

    /// Writes the manifest (through `Staged`: written, flushed and renamed over the last one), and is a point.
    fn write_manifest(&mut self, m: &Manifest) -> Result<()> {
        let mut staged = Staged::create(&manifest_path(self.path))?;
        staged.write_all(m.to_text().as_bytes())?;
        staged.commit()?;
        self.point("the manifest")
    }

    fn advance(&mut self, m: &mut Manifest, next: Phase) -> Result<()> {
        m.phase = next;
        self.write_manifest(m)
    }

    /// The copy starts again: the building file is removed, and the manifest says so. In this order, since a manifest at Copy
    /// beside the old building file would go on from it. A process that dies between the two leaves a manifest at a later
    /// phase with no building file, which the next run sends back to the copy (`phases`).
    fn restart_copy(&mut self, m: &mut Manifest) -> Result<()> {
        m.phase = Phase::Copy;
        pg_dbfile::remove_database(&building_path(self.path))?;
        self.point("the building file removed for a new copy")?;
        self.write_manifest(m)
    }

    /// Whether the phase the manifest names can go on from the building file. The phases from Index to Finish read what
    /// Copy wrote, so they need the file a copy made (Finish may find its own work done); Copy makes the file itself, and
    /// Start and Swap check their own files.
    fn can_go_on(&self, phase: Phase) -> Result<bool> {
        if !(Phase::Index..=Phase::Finish).contains(&phase) {
            return Ok(true);
        }
        Ok(match building_state(&building_path(self.path))? {
            Building::Begun => true,
            Building::Finished => phase == Phase::Finish,
            Building::None => false,
        })
    }

    /// The copy starts again without the rows, for the reason given (a data error, or corruption).
    fn restart_without_rows(&mut self, m: &mut Manifest, reason: String) -> Result<()> {
        m.carry = Carry::Nothing(reason);
        self.restart_copy(m)
    }

    /// The kept file, checked against what the manifest recorded. A change restarts the copy from the file as it is now,
    /// and is returned as `KeptChanged`.
    fn check_kept(&mut self, m: &mut Manifest) -> Result<()> {
        if !m.readable {
            return Ok(());
        }
        let kept = beside(self.path, &m.kept);
        let Some(why) = kept_change(&kept, m)? else {
            return Ok(());
        };
        let (counter, size) = kept_identity(&kept)?;
        m.kept_counter = counter;
        m.kept_size = size;
        self.restart_copy(m)?;
        Err(Error::KeptChanged { path: self.path.display().to_string(), kept: kept.display().to_string(), why })
    }

    /// Refuses to go on from `phase` when the catalog's volume has less free than what is left needs ([`room_left`]), with
    /// both values named.
    fn check_room(&self, phase: Phase, kept_size: u64) -> Result<()> {
        // A size that can't be read is a file not made yet: the whole room is asked for.
        let built = std::fs::metadata(building_path(self.path)).map_or(0, |m| m.len());
        let needed = room_left(phase, kept_size, built);
        let folder = self.path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        let free = match self.free_space {
            Some(space) => space(folder),
            None => pg_platform::volume::space(folder).map(|s| s.free),
        };
        match free {
            Some(free) if free < needed => {
                let mb = |bytes: u64| bytes.div_ceil(1_000_000);
                Err(Error::NoSpace { path: self.path.display().to_string(), needed: mb(needed), free: mb(free) })
            }
            _ => Ok(()),
        }
    }
}

/// A foreign key of a table: its parent, and the child's and the parent's columns in order.
struct ForeignKey {
    parent: String,
    from: Vec<String>,
    to: Vec<String>,
}

/// The foreign keys of `table`, one per constraint, with a parent key that names no columns read as the parent's primary key.
fn foreign_keys(conn: &Connection, table: &str) -> Result<Vec<ForeignKey>> {
    let rows: Vec<(i64, String, String, Option<String>)> = {
        let mut stmt =
            conn.prepare("SELECT id, \"table\", \"from\", \"to\" FROM pragma_foreign_key_list(?1) ORDER BY id, seq")?;
        let found: Vec<(i64, String, String, Option<String>)> = stmt
            .query_map([table], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        found
    };
    // A parent column of "" is one the constraint names by the parent's primary key (`REFERENCES parent` with no list).
    let mut out: Vec<(i64, ForeignKey)> = Vec::new();
    for (id, parent, from, to) in rows {
        let to = to.unwrap_or_default();
        match out.last_mut() {
            Some((last, fk)) if *last == id => {
                fk.from.push(from);
                fk.to.push(to);
            }
            _ => out.push((id, ForeignKey { parent, from: vec![from], to: vec![to] })),
        }
    }
    let mut fks = Vec::with_capacity(out.len());
    for (_, mut fk) in out {
        if fk.to.iter().any(String::is_empty) {
            fk.to = primary_columns(conn, "main", &fk.parent)?;
        }
        fks.push(fk);
    }
    Ok(fks)
}

/// Carry the sequences of the old file's AUTOINCREMENT tables: the copy's sequence is raised to the old one's, and never
/// lowered, so an id the old catalog had freed is not handed out again. A file with no `sqlite_sequence` has nothing to carry.
fn carry_sequences(tx: &Transaction<'_>) -> Result<()> {
    let old_has_sequences: i64 =
        tx.query_row("SELECT count(*) FROM carried.sqlite_schema WHERE name = 'sqlite_sequence'", [], |r| r.get(0))?;
    if old_has_sequences == 0 {
        return Ok(());
    }
    // The links of a layout that had none were made with their files' ids ([`carry_source`]): their sequence is the files'.
    let links_from: &str = if table_columns(tx, "carried", "links")?.is_empty() { "files" } else { "links" };
    for (table, from) in
        [("scans", "scans"), ("files", "files"), ("links", links_from), ("folders", "folders"), ("roots", "roots")]
    {
        // The copy's row for the table is raised, or made when the copy has none; a table the old file has no row for keeps
        // the copy's own.
        any_rows(tx.execute(
            "UPDATE main.sqlite_sequence SET seq = max(seq, (SELECT seq FROM carried.sqlite_sequence WHERE name = ?2)) \
             WHERE name = ?1 AND EXISTS (SELECT 1 FROM carried.sqlite_sequence WHERE name = ?2)",
            [table, from],
        )?);
        any_rows(tx.execute(
            "INSERT INTO main.sqlite_sequence(name, seq) SELECT ?1, seq FROM carried.sqlite_sequence WHERE name = ?2 \
             AND NOT EXISTS (SELECT 1 FROM main.sqlite_sequence WHERE name = ?1)",
            [table, from],
        )?);
    }
    Ok(())
}

/// The value a carried row's `column` of `table` takes when the old layout stored it in another shape, as an expression
/// over the old row: `None` when the column is copied as it is (or the old file has nothing it is made from). Each
/// expression reads both shapes (a value already of this layout's shape is kept), so a catalog of this layout carries
/// through them unchanged.
///
/// - `files.volume`: the id of the volume of the old file's serial, when the old file had no `volumes` table.
/// - `links.file_id`: the old file row's id, when the links are made from a layout that had none ([`carry_source`]):
///   each old file row is its file's one link, with the file's id.
/// - `files_log.link_id`: the old log's `file_id`, which is that link's id.
/// - `links.mid` (and an old layout's `files.mid`): the merged folder of the row's folder, as the folders' copy made it
///   ([`folders`]: the links are copied after the folders' keys, so each link is written with its final one).
/// - `links.ext` (and an old layout's `files.ext`): the extension's code ([`pg_model::media::Ext::code`]) for its old
///   name; -1 for a name this build doesn't hold.
/// - `files.kind`, `analysis.kind`: the kind's code for `image` and `video`.
/// - `analysis.format`, `analysis.codec`: an image's format code for its old name; a video's old `format` (its codec's
///   name) is its `codec`.
/// - `border_sides.edge`, `.kind`, `.class`, `.rejected`: the codes for their old names.
fn converted(table: &str, column: &str, old: &[String], old_has_volumes: bool) -> Option<String> {
    use pg_model::detection::{Class, Edge, Kind as SideKind, Reason};
    use pg_model::format::Format;
    use pg_model::media::Ext;
    let has = |c: &str| old.iter().any(|o| o == c);
    // `CASE column WHEN 'name' THEN code … ELSE other END` for every code a type has, `other` the column itself (already a
    // code) or what a name with no code becomes.
    fn names<T>(column: &str, from_code: fn(i64) -> Option<T>, key: fn(T) -> &'static str, other: &str) -> String {
        let arms: String =
            (0..256).filter_map(|code| from_code(code).map(|v| format!(" WHEN '{}' THEN {code}", key(v)))).collect();
        format!("CASE {column}{arms} ELSE {other} END")
    }
    let kind = "CASE kind WHEN 'image' THEN 0 WHEN 'video' THEN 1 ELSE kind END";
    match (table, column) {
        ("files", "volume") if has("volume") && !old_has_volumes => {
            Some("(SELECT id FROM main.volumes WHERE serial = volume)".to_string())
        }
        ("links", "file_id") if !has("file_id") => Some("id".to_string()),
        ("files_log", "link_id") if has("file_id") => Some("file_id".to_string()),
        ("files" | "links", "mid") => {
            Some(format!("(SELECT mid FROM main.folders WHERE id = {})", carried_folder("folder_id")))
        }
        ("files" | "links", "ext") if has("ext") => Some(format!(
            "CASE WHEN typeof(ext) = 'text' THEN {} ELSE ext END",
            names("lower(ext)", Ext::from_code, Ext::key, "-1")
        )),
        ("files" | "analysis", "kind") if has("kind") => Some(kind.to_string()),
        // Columns without a default that an older layout lacks: the values its defaults gave (a file due for import, never
        // stamped), and the first content generation for a file and the analysis made of it.
        ("files", "pending") if !has("pending") => Some("1".to_string()),
        ("files", "seq" | "changed") if !has(column) => Some("0".to_string()),
        ("files" | "analysis", "content_gen") if !has("content_gen") => Some("1".to_string()),
        ("analysis", "format") if has("format") && has("kind") => Some(format!(
            "CASE WHEN typeof(format) <> 'text' THEN format WHEN kind IN ('video', 1) THEN NULL ELSE {} END",
            names("format", Format::from_code, Format::key, "NULL")
        )),
        ("analysis", "codec") if !has("codec") && has("format") && has("kind") => {
            Some("CASE WHEN typeof(format) = 'text' AND kind IN ('video', 1) THEN format END".to_string())
        }
        ("border_sides", "edge") if has("edge") => Some(names("edge", Edge::from_code, Edge::key, "edge")),
        ("border_sides", "kind") if has("kind") => Some(names("kind", SideKind::from_code, SideKind::key, "kind")),
        ("border_sides", "class") if has("class") => Some(names("class", Class::from_code, Class::key, "class")),
        ("border_sides", "rejected") if has("rejected") => {
            Some(names("rejected", Reason::from_code, Reason::key, "rejected"))
        }
        _ => None,
    }
}

/// Folds the duplicate runs of one hash kind (kind 0: the file hash; kind 1: the pixel hash) from the analyses, exactly as its
/// triggers keep it: `total` counts the analyses of a hash, `present` the present files among them, and `present_xor` the
/// XOR of their present files' ids. One ordered scan of the hash index, folded run by run: memory holds one run at a time.
fn derive_hash_runs_kind(tx: &Transaction<'_>, kind: i64, column: &str) -> Result<()> {
    let mut stmt = tx.prepare(&format!(
        "SELECT a.{column}, a.file_id, f.missing FROM main.analysis a JOIN main.files f ON f.id = a.file_id \
         WHERE a.{column} IS NOT NULL ORDER BY a.{column}, a.file_id"
    ))?;
    let mut rows = stmt.query([])?;
    // The run in progress: its hash, total, present count and present XOR.
    let mut run: Option<(Vec<u8>, i64, i64, i64)> = None;
    while let Some(row) = rows.next()? {
        let hash: Vec<u8> = row.get(0)?;
        let id: i64 = row.get(1)?;
        let present = row.get::<_, i64>(2)? == 0;
        match &mut run {
            Some((current, total, count, xor)) if *current == hash => {
                *total += 1;
                if present {
                    *count += 1;
                    *xor ^= id;
                }
            }
            _ => {
                if let Some((done, total, count, xor)) = run.take() {
                    insert_hash_run(tx, kind, &done, total, count, xor)?;
                }
                run = Some((hash, 1, i64::from(present), if present { id } else { 0 }));
            }
        }
    }
    if let Some((done, total, count, xor)) = run.take() {
        insert_hash_run(tx, kind, &done, total, count, xor)?;
    }
    Ok(())
}

fn insert_hash_run(tx: &Transaction<'_>, kind: i64, hash: &[u8], total: i64, present: i64, xor: i64) -> Result<()> {
    let made = tx.execute(
        "INSERT INTO main.hash_runs(kind, hash, total, present, present_xor) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![kind, hash, total, present, xor],
    )?;
    Ok(expect_rows(made, 1, format_args!("a run of the hashes of kind {kind}"))?)
}

#[cfg(test)]
mod oracle {
    //! The one-transaction copy this module replaced, kept as the oracle the chunked copy is compared with (`copy_tables` as
    //! it was: the whole copy in one transaction, the derived state from whole-table passes).

    use super::*;

    /// Copies the rows of the old catalog at `old` into `conn` in one transaction (the oracle's whole copy).
    pub(super) fn carry_rows_oracle(
        conn: &mut Connection,
        old: &Path,
        set: &SchemaSet<'_>,
        rules: PathRules,
    ) -> Result<()> {
        let uri = attach_uri(old, AttachMode::Ro).map_err(|e| Error::step("the old catalog", e))?;
        attach_carried(conn, &uri).map_err(|e| Error::step("attaching the old catalog", e))?;
        let copied = copy_tables_oracle(conn, set, rules);
        conn.execute_batch("DETACH DATABASE carried")?;
        copied
    }

    fn copy_tables_oracle(conn: &mut Connection, set: &SchemaSet<'_>, rules: PathRules) -> Result<()> {
        let triggers: Vec<(String, String)> = conn
            .prepare("SELECT name, sql FROM main.sqlite_schema WHERE type = 'trigger'")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let tx = conn.transaction()?;
        for (name, _) in &triggers {
            tx.execute_batch(&format!("DROP TRIGGER main.\"{name}\""))?;
        }
        let old_has_volumes = !table_columns(&tx, "carried", "volumes")?.is_empty();
        let old_folders = table_columns(&tx, "carried", "folders")?;
        let full_paths = !old_folders.is_empty() && !old_folders.iter().any(|c| c == "volume");
        // The oracle's drives: none mounted, so its paths are placed by the old files alone (as a test's copy is).
        let locator = if full_paths {
            let locator = Arc::new(Locator::new(&tx, rules, Arc::new(MountTable::empty(rules)))?);
            locator.install(&tx)?;
            Some(locator)
        } else {
            None
        };
        let mut placeholder = None;
        if let Some(locator) = &locator {
            for (serial, label, guid_path) in locator.volumes() {
                // The locator's serials are distinct, and the copy's volumes are empty before them: each one is new.
                let made = tx.execute(
                    "INSERT INTO main.volumes(serial, label, guid_path) VALUES (?1, ?2, ?3)",
                    params![serial.cast_signed(), label, guid_path],
                )?;
                expect_rows(made, 1, format_args!("the located volume {serial:x}"))?;
            }
        }
        // The copy's order as it was: the links and the queued writes in the first pass, then the keys (the Upgrade's
        // algorithm, which moves each folder's links to its merged folder) and the tree, then the second pass. The folder map
        // the copy's expressions read is there, empty: this copy merges through `tree::merge_folder`.
        tx.execute_batch("CREATE TABLE main.rebuild_folder_map(dropped INTEGER PRIMARY KEY, kept INTEGER NOT NULL);")?;
        let (first, second): (Vec<&str>, Vec<&str>) =
            CARRIED.iter().copied().partition(|t| !ORACLE_DEFERRED.contains(t));
        let mut linked = false;
        for table in first.iter().chain(second.iter()) {
            if !linked && ORACLE_DEFERRED.contains(table) {
                crate::lifecycle::recompute_keys(&tx, rules)?;
                crate::tree::link_carried(&tx, rules, BATCH_ROWS)?;
                linked = true;
            }
            if let Some(&(_, path_col)) = PLACED_ROWS.iter().find(|(placed, _)| *placed == *table) {
                carry_places(&tx, rules, table, path_col, locator.as_deref())?;
                continue;
            }
            let new_columns = table_columns(&tx, "main", table)?;
            let (source, old_columns) = carry_source(&tx, table)?;
            let keys = if old_columns.is_empty() { Vec::new() } else { key_columns(&tx, "carried", source)? };
            let filter = carry_filter(table, full_paths, &old_columns, &keys)?
                .map_or_else(String::new, |f| format!(" WHERE {f}"));
            if *table == "mfolders" {
                placeholder =
                    Some(tx.query_row("INSERT INTO main.mfolders(key) VALUES (x'00') RETURNING id", [], |r| {
                        r.get::<_, i64>(0)
                    })?);
                continue;
            }
            if *table == "volumes" && !old_has_volumes {
                if table_columns(&tx, "carried", "files")?.iter().any(|c| c == "volume") {
                    any_rows(tx.execute("INSERT INTO main.volumes(serial) SELECT DISTINCT volume FROM carried.files WHERE volume IS NOT NULL", [])?);
                }
                continue;
            }
            if matches!(*table, "folders" | "folder_failures") && !old_columns.is_empty() {
                let mid = placeholder;
                let pairs = carry_columns(table, &new_columns, &old_columns, old_has_volumes, full_paths, mid)?;
                let columns: Vec<&str> = pairs.iter().map(|(c, _)| c.as_str()).collect();
                let values: Vec<&str> = pairs.iter().map(|(_, v)| v.as_str()).collect();
                any_rows(tx.execute(
                    &format!(
                        "INSERT INTO main.{table} ({}) SELECT {} FROM carried.{table} AS s{filter}",
                        columns.join(", "),
                        values.join(", ")
                    ),
                    [],
                )?);
                continue;
            }
            let pairs = carry_columns(table, &new_columns, &old_columns, old_has_volumes, full_paths, None)?;
            if pairs.is_empty() {
                continue;
            }
            let columns: Vec<&str> = pairs.iter().map(|(c, _)| c.as_str()).collect();
            let values: Vec<&str> = pairs.iter().map(|(_, v)| v.as_str()).collect();
            if *table == "meta" {
                any_rows(tx.execute(
                    &format!(
                        "INSERT OR REPLACE INTO main.meta ({0}) SELECT {0} FROM carried.meta \
                         WHERE key IN (SELECT key FROM main.meta) AND key NOT IN ('path_rules', 'vacuum_owed', 'key_version', 'upgrade_root_sets')",
                        columns.join(", ")
                    ),
                    [],
                )?);
            } else {
                any_rows(tx.execute(
                    &format!(
                        "INSERT INTO main.{table} ({}) SELECT {} FROM carried.{source} AS s{filter}",
                        columns.join(", "),
                        values.join(", ")
                    ),
                    [],
                )?);
            }
        }
        if table_columns(&tx, "carried", "analysis")?.iter().any(|c| c == "borders_due") {
            any_rows(tx.execute(
                "UPDATE main.files SET borders_due = 1 WHERE id IN (SELECT file_id FROM carried.analysis WHERE borders_due = 1)",
                [],
            )?);
        }
        any_rows(tx.execute("UPDATE main.links SET missing = 1 WHERE ext < 0 AND missing = 0", [])?);
        any_rows(tx.execute(
            "UPDATE main.files SET missing = 1 WHERE missing = 0 \
             AND NOT EXISTS (SELECT 1 FROM main.links WHERE file_id = files.id AND missing = 0)",
            [],
        )?);
        for step in set.migrations.iter().flat_map(|migration| migration.steps.iter()) {
            if let Step::Rust(convert) = *step {
                convert(&tx, Source::Carried, rules)?;
            }
        }
        derive_folder_presence(&tx)?;
        derive_hash_runs(&tx)?;
        counts::derive(&tx)?;
        carry_sequences(&tx)?;
        tx.execute_batch("DROP TABLE main.rebuild_folder_map;")?;
        for (_, sql) in &triggers {
            tx.execute_batch(sql)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The copy's second pass as it was, before the folders were made ahead of the tables that name one: the links and the
    /// queued writes were in the first pass.
    const ORACLE_DEFERRED: &[&str] = &[
        "roots",
        "root_removals",
        "scans",
        "write_parked_roots",
        "write_parked_folders",
        "folder_failures",
        "scan_requests",
        "notices",
    ];

    /// Sets every folder's `present` to its count of present links, in one pass.
    fn derive_folder_presence(tx: &Transaction<'_>) -> Result<()> {
        any_rows(tx.execute(
            "UPDATE main.folders SET present = (SELECT count(*) FROM main.links l WHERE l.folder_id = folders.id AND l.missing = 0)",
            [],
        )?);
        Ok(())
    }

    /// Rebuilds `hash_runs` for both kinds, in one pass each.
    fn derive_hash_runs(tx: &Transaction<'_>) -> Result<()> {
        any_rows(tx.execute("DELETE FROM main.hash_runs", [])?);
        derive_hash_runs_kind(tx, 0, "file_hash")?;
        derive_hash_runs_kind(tx, 1, "pixel_hash")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Hooks, SCHEMA, bring_to, current_version};
    use crate::test_support::{ChangeRows as _, versions};
    use pg_platform::native::PATH_RULES;
    use pg_testkit::run_folder;

    /// The tree's check: a tree whose rows make their parents' paths and names passes; a row whose path is another is
    /// refused, under either rules.
    #[test]
    fn a_tree_whose_paths_are_not_their_parents_and_names_is_refused() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let c = crate::test_support::rooted(rules);
            let deep = crate::browse::fixtures::spelled(rules, r"D:\r\a\b");
            let b = tree::ensure_place(&c.conn, rules, &crate::test_support::p(rules, &deep)).unwrap().0;
            verify_tree(&c.conn, rules).unwrap();
            assert_eq!(c.conn.execute("UPDATE folders SET path = CAST('x' AS BLOB) WHERE id = ?1", [b]).unwrap(), 1);
            assert!(
                verify_tree(&c.conn, rules).is_err(),
                "a row whose path is not its parent's path and name is refused"
            );
        }
    }

    #[test]
    fn an_attach_of_an_absent_path_read_only_creates_nothing() {
        let dir = run_folder("scratch_catalog", "attach-absent").unwrap();
        let path = dir.join("absent.sqlite");
        let conn = Connection::open_in_memory().unwrap();
        let uri = pg_platform::sqlite::attach_uri(&path, pg_platform::sqlite::AttachMode::Ro).unwrap();
        assert!(attach_carried(&conn, &uri).is_err(), "an absent file is not attached");
        assert!(!path.exists(), "nothing was created");
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A fresh catalog file at `path`, made as `prepare` makes one: with incremental auto-vacuum when `incremental`, and
    /// without it otherwise (then the file owes a VACUUM).
    fn made(path: &Path, incremental: bool) -> Connection {
        let conn = Connection::open(path).unwrap();
        if incremental {
            conn.pragma_update(None, "auto_vacuum", "INCREMENTAL").unwrap();
        }
        bring_to(&conn, &SCHEMA, PATH_RULES, current_version().unwrap(), &Hooks::none()).unwrap();
        conn
    }

    fn vacuum_owed(conn: &Connection) -> i64 {
        conn.query_row("SELECT value FROM meta WHERE key = 'vacuum_owed'", [], |r| r.get(0)).unwrap()
    }

    /// A rebuild of the catalog at `path` under this build's schema, with no volume mounted (as the oracle's): an older
    /// layout's full paths are placed by its own files, so the result is not this machine's drives'.
    fn test_run(path: &Path) -> Run<'_> {
        Run::new(path, &SCHEMA, PATH_RULES, None, &crate::progress::UNWATCHED)
            .mounts(Some(Arc::new(MountTable::empty(PATH_RULES))))
    }

    /// Rebuilds the catalog at `path` in place, from its old connection, as `Catalog::prepare` does.
    fn rebuild_in_place(path: &Path, batch: i64) -> Result<Rebuilt> {
        let old = Connection::open(path)?;
        let mut run = test_run(path);
        run.batch = batch;
        run.rebuild(old, "a test's difference".to_string(), true)
    }

    fn carried_rows(rebuilt: &Rebuilt) -> Option<u64> {
        match &rebuilt.carried {
            Carried::Rows { files, .. } => Some(*files),
            Carried::Nothing { .. } => None,
        }
    }

    /// The manifest round-trips through its text, escapes included, and the text is one line per field.
    #[test]
    fn the_manifest_round_trips_through_its_text() {
        let m = Manifest {
            digest: "00ff".to_string(),
            phase: Phase::Verify,
            why: "an index\nthat spans\\lines".to_string(),
            kept: ".replaced.1".to_string(),
            readable: true,
            kept_counter: 7,
            kept_size: 4096,
            carry: Carry::Nothing("a CHECK failed:\nrow 3".to_string()),
            built_size: 0,
            built_time: -1,
            carried_files: 2,
            carried_folders: 3,
        };
        let back = Manifest::from_text(&m.to_text()).unwrap();
        assert_eq!(back, m);
        assert!(Manifest::from_text("pg-rebuild 99\n").is_err(), "another format is not resumed");
    }

    /// The phases run in their order, and a manifest's word for each is the one `parse` reads.
    #[test]
    fn the_phases_are_in_order_and_their_words_parse_back() {
        let all = [Phase::Start, Phase::Copy, Phase::Index, Phase::Verify, Phase::Derive, Phase::Finish, Phase::Swap];
        assert!(all.windows(2).all(|pair| pair[0] < pair[1]));
        for phase in all {
            assert_eq!(Phase::parse(phase.key()), Some(phase));
        }
    }

    /// The digest changes with the baseline and the path rules, and is the same for the same build.
    #[test]
    fn the_digest_names_the_build_and_the_rules() {
        let again = digest(&SCHEMA, PATH_RULES).unwrap();
        assert_eq!(digest(&SCHEMA, PATH_RULES).unwrap(), again);
        let other = SchemaSet { baseline: "CREATE TABLE other(x);", migrations: &[] };
        assert_ne!(digest(&other, PATH_RULES).unwrap(), again);
    }

    /// The copy keeps the new file's own `vacuum_owed`: the old file's mark is not carried over.
    #[test]
    fn the_copy_keeps_the_new_files_vacuum_mark() {
        let dir = run_folder("scratch_catalog", "vacuum-mark").unwrap();
        let path = dir.join("catalog.sqlite");
        drop(made(&path, false));
        assert_eq!(vacuum_owed(&Connection::open(&path).unwrap()), 1, "the old file owes a vacuum");
        let rebuilt = rebuild_in_place(&path, BATCH_ROWS).unwrap();
        assert!(carried_rows(&rebuilt).is_some(), "the old rows were carried, so the copy is a rebuild of them");
        assert_eq!(vacuum_owed(&Connection::open(&path).unwrap()), 0, "the copy did not carry the old file's mark");
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A row the layout refuses (its value out of its kind's range: the CHECK) is a data error: the copy starts again with no
    /// rows, the reason is the constraint's, and nothing of the old file's rows is carried.
    #[test]
    fn a_refused_row_is_a_data_error_that_carries_nothing() {
        let dir = run_folder("scratch_catalog", "refused-write").unwrap();
        let path = dir.join("catalog.sqlite");
        {
            let old = made(&path, true);
            old.execute_batch(
                "PRAGMA ignore_check_constraints = ON; PRAGMA foreign_keys = OFF;
                 INSERT INTO file_writes(file_id, kind, value, queued) VALUES (1, 'rating', 9, 0);",
            )
            .unwrap();
        }
        let rebuilt = rebuild_in_place(&path, BATCH_ROWS).unwrap();
        match &rebuilt.carried {
            Carried::Nothing { reason } => assert!(reason.contains("CHECK"), "{reason}"),
            Carried::Rows { .. } => panic!("the refused row's rows were carried"),
        }
        let rows: i64 =
            Connection::open(&path).unwrap().query_row("SELECT count(*) FROM file_writes", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A file whose folder is not in the old catalog is an orphan, found by the verify phase: a data error, so nothing is
    /// carried, and the reason names the foreign key.
    #[test]
    fn an_orphan_row_is_a_data_error_that_carries_nothing() {
        let dir = run_folder("scratch_catalog", "orphan").unwrap();
        let path = dir.join("catalog.sqlite");
        {
            let old = made(&path, true);
            // An analysis of a file that is not there: the copy takes it as it is, and the verify phase finds it.
            old.execute_batch(
                "PRAGMA foreign_keys = OFF;
                 INSERT INTO analysis(file_id, version, size, mtime, rotation, kind, analyzed, content_gen)
                     VALUES (999, 1, 1, 1, 0, 0, 1, 1);",
            )
            .unwrap();
        }
        let rebuilt = rebuild_in_place(&path, BATCH_ROWS).unwrap();
        match &rebuilt.carried {
            Carried::Nothing { reason } => assert!(reason.contains("foreign key"), "{reason}"),
            Carried::Rows { .. } => panic!("the orphan's rows were carried"),
        }
        let rows: i64 =
            Connection::open(&path).unwrap().query_row("SELECT count(*) FROM analysis", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0, "the copy starts again without the rows");
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// Two files with one identity are a duplicate: the named unique index refuses it in the index phase, a data error, so
    /// nothing is carried, and the reason names the constraint.
    #[test]
    fn a_duplicate_identity_is_a_data_error_that_carries_nothing() {
        let dir = run_folder("scratch_catalog", "duplicate").unwrap();
        let path = dir.join("catalog.sqlite");
        {
            let old = made(&path, true);
            // The old layout had no unique index on the identity to refuse the duplicate: it is dropped first.
            old.execute_batch(
                "DROP INDEX files_identity;
                 INSERT INTO volumes(serial) VALUES (1);
                 INSERT INTO mfolders(key) VALUES (x'01');
                 INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid) VALUES
                     (3, NULL, x'', x'', 1, x'', x'00', 1), (1, 3, x'61', x'61', 1, x'61', x'61', 1);
                 INSERT INTO files(id, volume, file_ref, kind, size, mtime, missing, pending, seq, changed, content_gen)
                     VALUES (1, 1, 5, 0, 1, 1, 0, 1, 0, 0, 1), (2, 1, 5, 0, 1, 1, 0, 1, 0, 0, 1);
                 INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                     VALUES (1, 1, 1, x'61', 1, 1, 1, 0, 0), (2, 1, 1, x'62', 1, 1, 1, 0, 0);",
            )
            .unwrap();
        }
        let rebuilt = rebuild_in_place(&path, BATCH_ROWS).unwrap();
        match &rebuilt.carried {
            Carried::Nothing { reason } => assert!(reason.contains("UNIQUE"), "{reason}"),
            Carried::Rows { .. } => panic!("the duplicate's rows were carried"),
        }
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// The carry of a layout before links keeps the rows that name its roots, scans, folder failures and notices, with the
    /// folder tree whole: each row still points at the folder, root or scan it named. The layout holds one name per file row,
    /// so a file with two links cannot be built here; the split of a file with two links is tested by the link tests.
    #[test]
    fn a_layout_before_links_keeps_its_roots_scans_failures_and_notices() {
        let dir = run_folder("scratch_catalog", "pre-links-roots").unwrap();
        let path = dir.join("catalog.sqlite");
        {
            let old = made(&path, true);
            old.execute_batch(
                "PRAGMA foreign_keys = OFF;
                 DROP VIEW thumb_sources;
                 -- The triggers of the links layout that read `links` from other tables: a layout before links has none.
                 DROP TRIGGER scope_files_before_change;
                 DROP TRIGGER scope_files_after_change;
                 DROP TRIGGER scope_files_deleted;
                 DROP TRIGGER scope_thumbs_inserted;
                 DROP TRIGGER scope_thumbs_deleted;
                 DROP TRIGGER scope_thumbs_updated;
                 DROP TABLE links;
                 ALTER TABLE files ADD COLUMN folder_id INTEGER;
                 ALTER TABLE files ADD COLUMN mid INTEGER;
                 ALTER TABLE files ADD COLUMN name BLOB;
                 ALTER TABLE files ADD COLUMN ext INTEGER;
                 ALTER TABLE files_log RENAME COLUMN link_id TO file_id;
                 INSERT INTO volumes(serial) VALUES (1);
                 INSERT INTO mfolders(key) VALUES (x'01');
                 INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid) VALUES
                     (3, NULL, x'', x'', 1, x'', x'00', 1), (1, 3, x'61', x'61', 1, x'61', x'61', 1);
                 INSERT INTO files(id, volume, file_ref, kind, size, mtime, missing, changed, folder_id, mid, name, ext,
                                   pending, seq, content_gen)
                     VALUES (1, 1, 11, 0, 10, 100, 0, 3, 1, 1, x'61', 1, 1, 0, 1),
                            (2, 1, 12, 0, 20, 200, 1, 4, 1, 1, x'62', 1, 1, 0, 1);
                 INSERT INTO roots(id, folder_id, added) VALUES (1, 3, 100);
                 INSERT INTO scans(id, folder_id, started, finished) VALUES (5, 3, 100, 200);
                 INSERT INTO folder_failures(id, root, folder_id, reason, error, walk, serial, first_seen)
                     VALUES (1, 1, 1, 'unreadable', 'access denied', 5, 0, 150);
                 INSERT INTO notices(id, root, key, level, source, kind, data, created, updated)
                     VALUES (1, 1, 'walk-unreadable-a', 1, 'scan', 'unreadable', '{}', 150, 150);",
            )
            .unwrap();
        }
        let rebuilt = rebuild_in_place(&path, BATCH_ROWS).unwrap();
        assert!(matches!(rebuilt.carried, Carried::Rows { .. }), "the layout is carried, not refused");
        let conn = Connection::open(&path).unwrap();
        let count = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(
            count("SELECT count(*) FROM roots WHERE id = 1 AND folder_id = 3 AND added = 100"),
            1,
            "the root keeps its folder"
        );
        assert_eq!(
            count("SELECT count(*) FROM scans WHERE id = 5 AND folder_id = 3 AND finished = 200"),
            1,
            "the scan keeps its folder"
        );
        assert_eq!(
            count("SELECT count(*) FROM folder_failures WHERE root = 1 AND folder_id = 1 AND walk = 5"),
            1,
            "the failure keeps its root, folder and scan"
        );
        assert_eq!(
            count("SELECT count(*) FROM notices WHERE root = 1 AND kind = 'unreadable'"),
            1,
            "the notice keeps its root"
        );
        assert_eq!(count("SELECT count(*) FROM folders"), 2, "the folder tree is whole");
        assert_eq!(count("SELECT count(*) FROM links"), 2, "each file is its one link");
        assert_eq!(count("SELECT count(*) FROM files WHERE missing = 1"), 1, "the missing file stays missing");
        let carried = crate::counts::read(&conn).unwrap();
        crate::counts::derive(&conn).unwrap();
        assert_eq!(crate::counts::read(&conn).unwrap(), carried, "the carried counters equal a recount of the rows");
        drop(conn);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A catalog of the layout before links (its files held their folder, merged folder, name and extension, and its log
    /// named files) is carried with each file row as its file and its one link, of the file's id, so the log's rows name
    /// those links; the links' sequence starts where the files' was, and the folders count the links.
    #[test]
    fn a_layout_without_links_carries_each_file_as_its_one_link() {
        let dir = run_folder("scratch_catalog", "pre-links").unwrap();
        let path = dir.join("catalog.sqlite");
        {
            let old = made(&path, true);
            // The current layout taken back to the old one: no links (nor the view that reads them), the files' place
            // columns, and the log by file.
            old.execute_batch(
                "PRAGMA foreign_keys = OFF;
                 DROP VIEW thumb_sources;
                 -- The triggers of the links layout that read `links` from other tables: a layout before links has none.
                 DROP TRIGGER scope_files_before_change;
                 DROP TRIGGER scope_files_after_change;
                 DROP TRIGGER scope_files_deleted;
                 DROP TRIGGER scope_thumbs_inserted;
                 DROP TRIGGER scope_thumbs_deleted;
                 DROP TRIGGER scope_thumbs_updated;
                 DROP TABLE links;
                 ALTER TABLE files ADD COLUMN folder_id INTEGER;
                 ALTER TABLE files ADD COLUMN mid INTEGER;
                 ALTER TABLE files ADD COLUMN name BLOB;
                 ALTER TABLE files ADD COLUMN ext INTEGER;
                 ALTER TABLE files_log RENAME COLUMN link_id TO file_id;
                 INSERT INTO volumes(serial) VALUES (1);
                 INSERT INTO mfolders(key) VALUES (x'01');
                 INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid) VALUES
                     (3, NULL, x'', x'', 1, x'', x'00', 1), (1, 3, x'61', x'61', 1, x'61', x'61', 1);
                 INSERT INTO files(id, volume, file_ref, kind, size, mtime, missing, changed, folder_id, mid, name, ext,
                                   pending, seq, content_gen)
                     VALUES (1, 1, 11, 0, 10, 100, 0, 3, 1, 1, x'61', 1, 1, 0, 1),
                            (2, 1, 12, 0, 20, 200, 1, 4, 1, 1, x'62', 1, 1, 0, 1),
                            (7, 1, 17, 0, 70, 700, 0, 5, 1, 1, x'63', 1, 1, 0, 1);
                 INSERT INTO files_log(seq, file_id, kind) VALUES (4, 2, 'renamed');
                 UPDATE sqlite_sequence SET seq = 9 WHERE name = 'files';",
            )
            .unwrap();
        }
        // Batches of two: the links' copy crosses a batch.
        let rebuilt = rebuild_in_place(&path, 2).unwrap();
        assert_eq!(carried_rows(&rebuilt), Some(3));
        let conn = Connection::open(&path).unwrap();
        let rows = |sql: &str| -> Vec<Vec<Value>> {
            let mut stmt = conn.prepare(sql).unwrap();
            let width = stmt.column_count();
            stmt.query_map([], |r| (0..width).map(|i| r.get::<_, Value>(i)).collect::<rusqlite::Result<Vec<Value>>>())
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let ints = |values: &[i64]| -> Vec<Value> { values.iter().map(|&v| Value::Integer(v)).collect() };
        let link = |id: i64, name: &[u8], size: i64, mtime: i64, missing: i64, changed: i64| -> Vec<Value> {
            let mut row = ints(&[id, id, 1]);
            row.push(Value::Blob(name.to_vec()));
            row.extend(ints(&[1, size, mtime, missing, changed]));
            row
        };
        assert_eq!(
            rows("SELECT id, file_id, folder_id, name, ext, size, mtime, missing, changed FROM links ORDER BY id"),
            [link(1, b"a", 10, 100, 0, 3), link(2, b"b", 20, 200, 1, 4), link(7, b"c", 70, 700, 0, 5)],
            "each file is its one link, of the file's id"
        );
        assert_eq!(
            rows("SELECT id, size, mtime, missing FROM files ORDER BY id"),
            [ints(&[1, 10, 100, 0]), ints(&[2, 20, 200, 1]), ints(&[7, 70, 700, 0])]
        );
        assert_eq!(
            rows("SELECT count(*) FROM links l JOIN folders f ON f.id = l.folder_id WHERE l.mid <> f.mid"),
            [ints(&[0])],
            "each link is in its folder's merged folder"
        );
        assert_eq!(
            rows("SELECT seq, link_id, kind FROM files_log"),
            [vec![Value::Integer(4), Value::Integer(2), Value::Text("renamed".to_string())]],
            "the log names the file's link"
        );
        assert_eq!(rows("SELECT seq FROM sqlite_sequence WHERE name = 'links'"), [ints(&[9])], "the files' sequence");
        assert_eq!(
            rows("SELECT present FROM folders WHERE id = 1"),
            [ints(&[2])],
            "the folder counts its present links"
        );
        drop(conn);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// The old catalog's rows for the oracle: a catalog with folders, files (some missing), analyses with duplicate hashes, and
    /// a drifted index so that it is rebuilt. Built with the triggers on, as the app builds one.
    fn populated_old(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        drop(crate::core::Catalog::prepare(&path, versions(), PATH_RULES).unwrap());
        let conn = Connection::open(&path).unwrap();
        // The links' name index is `path_name_key(name)`: a connection that writes `links` needs the function.
        pg_query::register_functions(&conn, PATH_RULES).unwrap();
        conn.execute_batch(
            "INSERT INTO volumes(serial) VALUES (1);
             INSERT INTO mfolders(key) VALUES (x'01'), (x'02');
             INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid) VALUES
                 (3, NULL, x'', x'', 1, x'', x'00', 1), (1, 3, x'61', x'61', 1, x'61', x'61', 1),
                 (2, 3, x'62', x'62', 1, x'62', x'62', 2);
             INSERT INTO roots(folder_id, added) VALUES (1, 0), (2, 0);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 60)
             INSERT INTO files(id, volume, file_ref, kind, size, mtime, missing, pending, seq, changed, content_gen)
                 SELECT i, 1, i, 0, i * 10, 1000 + i, CASE WHEN i % 7 = 0 THEN 1 ELSE 0 END, 0, 0, 0, 1 FROM n;
             INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                 SELECT id, 1 + (id % 2), 1 + (id % 2), CAST('f' || id AS BLOB), 1, size, mtime, missing, 0 FROM files;
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 10)
             INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                 SELECT i * 3, 1, 1, CAST('g' || i AS BLOB), 1, i, 1, i % 2, 0 FROM n;
             INSERT INTO analysis(file_id, version, size, mtime, rotation, kind, analyzed, file_hash, content_gen)
                 SELECT id, 1, size, mtime, 0, 0, 1, CAST('h' || (id % 5) AS BLOB), content_gen FROM files;
             INSERT INTO verdicts(file_id, verdict, updated) SELECT id, 1 + id % 3, 0 FROM files WHERE id % 4 = 0;
             INSERT INTO fixes(file_id, marked) SELECT id, 0 FROM files WHERE id % 5 = 0;
             CREATE INDEX drift_extra ON files(size);",
        )
        .unwrap();
        drop(conn);
        path
    }

    /// The whole catalog as text, for comparison: every table's rows in key order, and the schema by name. The `written_by`
    /// mark is left out (the oracle does not set it).
    fn dump(path: &Path) -> Vec<String> {
        let conn = Connection::open(path).unwrap();
        let mut out = Vec::new();
        let tables: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        for table in &tables {
            let columns = table_columns(&conn, "main", table).unwrap();
            let order: Vec<String> = (1..=columns.len()).map(|i| i.to_string()).collect();
            let filter = if table == "meta" { " WHERE key <> 'written_by'" } else { "" };
            let mut stmt =
                conn.prepare(&format!("SELECT * FROM main.\"{table}\"{filter} ORDER BY {}", order.join(", "))).unwrap();
            let width = columns.len();
            let rows = stmt
                .query_map([], |r| (0..width).map(|i| r.get::<_, Value>(i)).collect::<rusqlite::Result<Vec<Value>>>())
                .unwrap();
            for row in rows {
                out.push(format!("{table}: {:?}", row.unwrap()));
            }
        }
        let mut stmt = conn.prepare("SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY type, name").unwrap();
        let schema = stmt
            .query_map([], |r| {
                Ok(format!(
                    "{:?}",
                    (
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?
                    )
                ))
            })
            .unwrap();
        out.extend(schema.map(Result::unwrap));
        out
    }

    /// The chunked copy at each batch size equals the oracle's one-transaction copy, row for row, in every table, the
    /// derived tables included, and in the schema.
    #[test]
    fn the_chunked_copy_equals_the_oracle_at_every_batch_size() {
        let dir = run_folder("scratch_catalog", "oracle").unwrap();
        let old = populated_old(&dir, "old.sqlite");
        let oracle_source = dir.join("oracle-source.sqlite");
        assert!(std::fs::copy(&old, &oracle_source).unwrap() > 0);
        let oracle_path = dir.join("oracle.sqlite");
        {
            let mut oracle = made(&oracle_path, true);
            oracle::carry_rows_oracle(&mut oracle, &oracle_source, &SCHEMA, PATH_RULES).unwrap();
            // The derived state the rebuild makes after its carry (the same backfill), so the dumps compare whole.
            crate::root_sets::backfill(&oracle).unwrap();
        }
        let expected = dump(&oracle_path);
        for batch in [1, 2, 7, BATCH_ROWS] {
            let path = dir.join(format!("batch-{batch}.sqlite"));
            assert!(std::fs::copy(&old, &path).unwrap() > 0);
            let outcome = rebuild_in_place(&path, batch).unwrap();
            assert!(carried_rows(&outcome).is_some(), "batch size {batch}: the rows were carried");
            assert_eq!(dump(&path), expected, "batch size {batch}");
        }
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A rebuilt catalog has the lane totals the old one's triggers kept (LANE_TOTALS_PLAN, Phase 1), its marks included: they
    /// are made again from the carried rows, never carried.
    #[test]
    fn a_rebuilt_catalogs_lane_totals_are_the_old_ones() {
        let dir = run_folder("scratch_catalog", "rebuilt-totals").unwrap();
        let path = populated_old(&dir, "old.sqlite");
        let rows = |conn: &Connection| -> Vec<String> {
            conn.prepare(
                "SELECT roots || ' ' || present || ' ' || pending || ' ' || borders_due || ' ' || marks || ' ' || marks_run
                 FROM root_sets ORDER BY roots",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
        };
        let conn = Connection::open(&path).unwrap();
        pg_query::register_functions(&conn, PATH_RULES).unwrap();
        conn.execute_batch(
            "INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                 SELECT id, 1, 1, CAST('h' || id AS BLOB), 1, size, mtime, 0, 0 FROM files WHERE id IN (1, 9, 15);
             UPDATE files SET pending = 1 WHERE id % 3 = 0;
             UPDATE files SET unreadable_run = 2 WHERE id % 9 = 0;",
        )
        .unwrap();
        let before = rows(&conn);
        assert_eq!(before.len(), 3, "files in each root alone, and in both: {before:?}");
        drop(conn);
        let outcome = rebuild_in_place(&path, 7).unwrap();
        assert!(carried_rows(&outcome).is_some(), "the rows were carried");
        let rebuilt = Connection::open(&path).unwrap();
        assert_eq!(rows(&rebuilt), before);
        // And so has each folder the count of its present links, which the tree and the grid's total read.
        let wrong: i64 = rebuilt
            .query_row(
                "SELECT count(*) FROM folders fo WHERE fo.present <>
                     (SELECT count(*) FROM links l WHERE l.folder_id = fo.id AND l.missing = 0)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(wrong, 0);
        drop(rebuilt);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// The copy makes the folders (their keys, their merges, their tree) before it copies a link or any other row that
    /// names a folder: stopped at the folders' last step, the building file has every folder with its final key, name and
    /// merged folder, and no link. So the folders' steps read and write the folders alone, whatever the number of links, and
    /// each link is written once, with its final merged folder.
    #[test]
    fn the_folders_are_made_before_any_row_that_names_one_is_copied() {
        let dir = run_folder("scratch_catalog", "folders-first").unwrap();
        let old = populated_old(&dir, "old.sqlite");
        let whole = dir.join("whole.sqlite");
        assert!(std::fs::copy(&old, &whole).unwrap() > 0);
        let mut run = test_run(&whole);
        run.batch = 2;
        let outcome = run.rebuild(Connection::open(&whole).unwrap(), "a test's difference".to_string(), true).unwrap();
        assert!(carried_rows(&outcome).is_some(), "the rows were carried");
        let step = |name: &str| run.reached.iter().position(|what| what == name).unwrap_or_else(|| panic!("{name}"));
        let made = step("copy:mfolders-unused");
        for (table, _, _) in folders::FOLDER_NAMERS {
            assert!(step(&format!("copy:{table}")) > made, "{table} is copied after the folders are made");
        }
        assert!(step("copy:keys") < step("copy:merge"), "the keys, then the merges");
        assert!(step("copy:merge") < step("index:folders_path_key"), "then the key index");
        assert!(step("index:folders_path_key") < step("copy:tree"), "the tree looks the rows up by key");

        let path = dir.join("stopped.sqlite");
        assert!(std::fs::copy(&old, &path).unwrap() > 0);
        let mut stopped = test_run(&path);
        stopped.batch = 2;
        stopped.fail_at = Some(u64::try_from(made + 1).unwrap());
        assert!(stopped.rebuild(Connection::open(&path).unwrap(), "a test's difference".to_string(), true).is_err());
        let building = Connection::open(building_path(&path)).unwrap();
        let count = |sql: &str| -> i64 { building.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(count("SELECT count(*) FROM links"), 0, "no link is copied before the folders are made");
        assert_eq!(count("SELECT count(*) FROM files"), 60, "the files are");
        assert_eq!(count("SELECT count(*) FROM mfolders WHERE key = x'00'"), 0, "the copy's placeholder is gone");
        let mut read = building
            .prepare(
                "SELECT v.serial, f.path, f.path_key, f.name, f.name_key, m.key FROM folders f
                   JOIN volumes v ON v.id = f.volume JOIN mfolders m ON m.id = f.mid",
            )
            .unwrap();
        let mut rows = read.query([]).unwrap();
        let mut folders = 0;
        while let Some(row) = rows.next().unwrap() {
            let (serial, place): (i64, Vec<u8>) = (row.get(0).unwrap(), row.get(1).unwrap());
            let stored: [Vec<u8>; 4] = [2, 3, 4, 5].map(|i| row.get(i).unwrap());
            let want = tree::values(PATH_RULES, &PATH_RULES.parse_location(serial.cast_unsigned(), &place).unwrap());
            assert_eq!(stored, [want.path_key, want.name, want.name_key, want.merged], "folder at {place:?}");
            folders += 1;
        }
        assert_eq!(folders, 3, "every folder, each in its merged folder");
        drop(rows);
        drop(read);
        drop(building);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// Two folders that are one place under this build's keys (`a` and `A` under the Windows rules, stored under keys
    /// that told them apart) are one after the copy, kept as the lower id, and every row that named the other names it:
    /// its links (with the kept folder's merged folder), its walks, its failure and its parked write. A table with one row
    /// per folder keeps the kept folder's own row (the other library folder goes, and the scan asked of it with it), and
    /// takes the merged folder's row where the kept one has none.
    #[test]
    fn folders_that_are_one_place_are_merged_and_what_named_them_names_the_kept_one() {
        let rules = PathRules::Windows;
        let dir = run_folder("scratch_catalog", "merged-folders").unwrap();
        let path = dir.join("old.sqlite");
        drop(crate::core::Catalog::prepare(&path, versions(), rules).unwrap());
        {
            let conn = Connection::open(&path).unwrap();
            pg_query::register_functions(&conn, rules).unwrap();
            conn.execute_batch(
                "INSERT INTO volumes(serial) VALUES (1);
                 INSERT INTO mfolders(key) VALUES (x'01'), (x'02'), (x'03');
                 INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid) VALUES
                     (3, NULL, x'', x'', 1, x'', x'00', 3), (1, 3, x'61', x'61', 1, x'61', x'6101', 1),
                     (2, 3, x'41', x'41', 1, x'41', x'4101', 2);
                 INSERT INTO files(id, volume, file_ref, kind, size, mtime, pending, seq, changed, content_gen) VALUES
                     (1, 1, 1, 0, 10, 100, 0, 0, 0, 1), (2, 1, 2, 0, 20, 200, 0, 0, 0, 1),
                     (3, 1, 3, 0, 30, 300, 0, 0, 0, 1);
                 INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, missing, changed) VALUES
                     (1, 1, 1, x'7831', 1, 10, 100, 0, 0), (2, 2, 2, x'7832', 1, 20, 200, 0, 0),
                     (3, 2, 2, x'7833', 1, 30, 300, 0, 0);
                 INSERT INTO roots(id, folder_id, added) VALUES (1, 1, 0), (2, 2, 0);
                 INSERT INTO scan_requests(root) VALUES (1), (2);
                 INSERT INTO scans(id, folder_id, started) VALUES (1, 2, 0);
                 INSERT INTO folder_failures(id, root, folder_id, reason, error, walk, first_seen)
                     VALUES (1, 1, 2, 'unreadable', 'denied', 1, 0);
                 INSERT INTO file_writes(file_id, kind, value, queued, parked_folder) VALUES (2, 'rating', 3, 0, 2);",
            )
            .unwrap();
        }
        let mut run = Run::new(&path, &SCHEMA, rules, None, &crate::progress::UNWATCHED)
            .mounts(Some(Arc::new(MountTable::empty(rules))));
        run.batch = 2;
        let rebuilt = run.rebuild(Connection::open(&path).unwrap(), "a test's difference".to_string(), true).unwrap();
        assert!(matches!(rebuilt.carried, Carried::Rows { .. }), "the rows are carried: {:?}", rebuilt.carried);
        let conn = Connection::open(&path).unwrap();
        let ids = |sql: &str| -> Vec<i64> {
            conn.prepare(sql).unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
        };
        assert_eq!(ids("SELECT id FROM folders ORDER BY id"), [1, 3], "the place's two rows are one, the lower id");
        assert_eq!(ids("SELECT folder_id FROM links ORDER BY id"), [1, 1, 1], "every link is in the kept folder");
        assert_eq!(
            ids("SELECT count(*) FROM links l JOIN folders f ON f.id = l.folder_id WHERE l.mid = f.mid"),
            [3],
            "in its merged folder"
        );
        assert_eq!(ids("SELECT id FROM roots"), [1], "the kept folder's own library folder");
        assert_eq!(ids("SELECT root FROM scan_requests"), [1], "a request of a library folder not carried goes");
        assert_eq!(ids("SELECT folder_id FROM scans"), [1], "the walk names the kept folder");
        assert_eq!(ids("SELECT folder_id FROM folder_failures"), [1], "the failure moves to the kept folder");
        assert_eq!(ids("SELECT parked_folder FROM file_writes"), [1], "the write is parked under the kept folder");
        assert_eq!(ids("SELECT present FROM folders WHERE id = 1"), [3], "the kept folder counts the three links");
        drop(conn);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// Every column of the schema that names a folder is one the copy reads through the folders it made
    /// (`folders::FOLDER_NAMERS`), and its table is copied after them (`DEFERRED`): a column left off the list would be
    /// copied as it was, and name a folder the copy merged away. A derived table (`folder_roots`) is not copied: it is made
    /// from the folders there are.
    #[test]
    fn every_column_that_names_a_folder_is_listed() {
        let conn = Connection::open_in_memory().unwrap();
        bring_to(&conn, &SCHEMA, PATH_RULES, current_version().unwrap(), &Hooks::none()).unwrap();
        let tables: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        for table in tables.iter().filter(|table| !NOT_CARRIED.contains(&table.as_str())) {
            for fk in foreign_keys(&conn, table).unwrap() {
                if fk.parent != "folders" || table == "folders" {
                    continue;
                }
                let listed = folders::folder_namer(table).map(|(column, _)| column);
                assert_eq!(listed, fk.from.first().map(String::as_str), "{table} names a folder");
            }
        }
        for (table, column, _) in folders::FOLDER_NAMERS {
            assert!(DEFERRED.contains(table), "{table} is copied after the folders are made");
            assert!(table_columns(&conn, "main", table).unwrap().iter().any(|c| c == column), "{table}.{column}");
        }
    }

    /// A catalog as the build of the first version left it (the baseline alone, and its marks), with a row, and a rebuild
    /// of it under way: an earlier build started it for the change a migration makes, and stopped in its copy. It is not
    /// made by a prepare: this build's begins the run, whose row is a migration's.
    fn interrupted_rebuild_of_an_earlier_version(dir: &Path) -> (PathBuf, Vec<String>) {
        let path = dir.join("catalog.sqlite");
        let earlier = SchemaSet { baseline: crate::schema::BASELINE, migrations: &[] };
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "auto_vacuum", "INCREMENTAL").unwrap();
        bring_to(&conn, &earlier, PATH_RULES, crate::schema::BASELINE_SCHEMA, &Hooks::none()).unwrap();
        crate::upgrade::begin_marks(&conn, versions()).unwrap();
        conn.change(1, "INSERT INTO volumes(serial) VALUES (7)").unwrap();
        drop(conn);
        let before = dump(&path);
        let mut run = test_run(&path);
        run.batch = 2;
        run.fail_at = Some(6);
        let why = "table placeholder_marks is missing".to_string();
        assert!(run.rebuild(Connection::open(&path).unwrap(), why, true).is_err(), "stopped");
        assert!(pending(&path).unwrap() && building_path(&path).exists() && !path.exists(), "stopped in its copy");
        (path, before)
    }

    /// A rebuild given up leaves the old file at its name as it was, and nothing of the rebuild beside it.
    fn assert_given_up(path: &Path, before: &[String]) {
        assert!(!pending(path).unwrap(), "the manifest is gone");
        assert!(!building_path(path).exists(), "the building file is gone");
        assert!(!beside(path, KEPT_MARK).exists(), "the kept file took its name back");
        assert_eq!(dump(path), before, "the old file is as it was");
    }

    /// A rebuild under way whose old file this build would not rebuild (a migration of this build makes the change it was
    /// started for) is given up when the catalog is next prepared: the old file takes its name back, and is migrated in
    /// place, its rows kept, with no copy aside (the migrations only add).
    #[test]
    fn a_rebuild_this_build_would_not_start_is_given_up_and_the_catalog_migrated() {
        let dir = run_folder("scratch_catalog", "give-up-migrate").unwrap();
        let (path, _) = interrupted_rebuild_of_an_earlier_version(&dir);
        let c = crate::core::Catalog::prepare(&path, versions(), PATH_RULES).unwrap();
        assert!(c.rebuilt().is_none(), "not rebuilt");
        let read = |sql: &str| -> i64 { c.conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(read("PRAGMA user_version"), current_version().unwrap(), "migrated");
        assert_eq!(read("SELECT count(*) FROM sqlite_schema WHERE name = 'placeholder_marks'"), 1, "by the migration");
        assert_eq!(read("SELECT count(*) FROM volumes WHERE serial = 7"), 1, "the rows are the old file's");
        drop(c);
        assert!(!pending(&path).unwrap() && !building_path(&path).exists(), "nothing of the rebuild is left");
        assert!(!beside(&path, KEPT_MARK).exists(), "the kept file is the catalog again");
        assert!(!backup_path(&path, crate::schema::BASELINE_SCHEMA).exists(), "no copy aside");
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// The give-up stopped at each of its points ends, at the next try, with the old file back as it was. A rebuild whose
    /// old file is still owed one is not given up, and is left as it was.
    #[test]
    fn a_give_up_stopped_at_any_point_ends_with_the_old_file_back() {
        let unowed = |_: &Path| -> Result<bool> { Ok(false) };
        let dir = run_folder("scratch_catalog", "give-up-owed").unwrap();
        let (path, _) = interrupted_rebuild_of_an_earlier_version(&dir);
        let owed = |_: &Path| -> Result<bool> { Ok(true) };
        assert!(!test_run(&path).give_up_if_unowed(&owed).unwrap(), "an owed rebuild goes on");
        assert!(pending(&path).unwrap() && building_path(&path).exists(), "and nothing of it is undone");
        pg_testkit::remove_app_folder(&dir).unwrap();
        let mut point = 1;
        loop {
            let dir = run_folder("scratch_catalog", &format!("give-up-{point}")).unwrap();
            let (path, before) = interrupted_rebuild_of_an_earlier_version(&dir);
            let mut run = test_run(&path);
            run.fail_at = Some(point);
            match run.give_up_if_unowed(&unowed) {
                Ok(given_up) => {
                    assert!(given_up);
                    assert_given_up(&path, &before);
                    pg_testkit::remove_app_folder(&dir).unwrap();
                    break;
                }
                Err(_) => {
                    assert!(
                        test_run(&path).give_up_if_unowed(&unowed).unwrap(),
                        "point {point}: given up at the retry"
                    );
                    assert_given_up(&path, &before);
                }
            }
            pg_testkit::remove_app_folder(&dir).unwrap();
            point += 1;
        }
        assert_eq!(point, 4, "the building file's removal, the manifest, the move back, then the end");
    }

    /// The verdicts and fix marks are carried (they are the user's): a rebuild keeps all of them. A row the table's
    /// rules refuse (a verdict of 7, a verdict of a file the catalog does not have) is left out, and the rest of the
    /// catalog is carried with it: no rows of the old catalog are lost to it.
    #[test]
    fn a_rebuild_carries_the_verdicts_and_fix_marks_and_leaves_out_the_refused_rows() {
        let dir = run_folder("scratch_catalog", "verdicts").unwrap();
        let path = populated_old(&dir, "old.sqlite");
        {
            let old = Connection::open(&path).unwrap();
            old.execute_batch(
                "PRAGMA ignore_check_constraints = ON; PRAGMA foreign_keys = OFF;
                 INSERT INTO verdicts(file_id, verdict, updated) VALUES (1, 7, 0), (999, 2, 0);",
            )
            .unwrap();
        }
        let outcome = rebuild_in_place(&path, 7).unwrap();
        assert!(carried_rows(&outcome).is_some(), "the old rows were carried");
        let count = |table: &str| -> i64 {
            Connection::open(&path)
                .unwrap()
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!((count("files"), count("analysis")), (60, 60), "the files and their analyses are all carried");
        assert_eq!(count("verdicts"), 15, "every verdict the rules admit, and none of the two refused");
        assert_eq!(count("fixes"), 12);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A rebuild stopped at each of its points, and resumed, ends with the catalog the uninterrupted rebuild makes: the
    /// commits, the manifest writes and the renames are all points a process can die at.
    #[test]
    fn a_rebuild_stopped_at_every_point_resumes_to_the_same_catalog() {
        let dir = run_folder("scratch_catalog", "fail-after").unwrap();
        let old = populated_old(&dir, "old.sqlite");
        let reference = dir.join("reference.sqlite");
        assert!(std::fs::copy(&old, &reference).unwrap() > 0);
        let outcome = rebuild_in_place(&reference, 7).unwrap();
        assert!(carried_rows(&outcome).is_some(), "the reference rebuild carried the old rows");
        let expected = dump(&reference);
        let mut point = 1;
        loop {
            let path = dir.join(format!("point-{point}.sqlite"));
            assert!(std::fs::copy(&old, &path).unwrap() > 0);
            let mut run = test_run(&path);
            run.batch = 7;
            run.fail_at = Some(point);
            let first = run.rebuild(Connection::open(&path).unwrap(), "a test's difference".to_string(), true);
            if first.is_ok() {
                assert_eq!(dump(&path), expected, "no failure at point {point}");
                break;
            }
            assert!(pending(&path).unwrap(), "point {point}: the manifest is kept");
            let mut resumed = test_run(&path);
            resumed.batch = 7;
            let outcome = resumed.resume().unwrap_or_else(|e| panic!("point {point}: {e}"));
            assert!(carried_rows(&outcome).is_some(), "point {point}: the resumed rebuild carried the old rows");
            assert!(!pending(&path).unwrap(), "point {point}: the manifest is removed by the swap");
            assert_eq!(dump(&path), expected, "point {point}");
            point += 1;
        }
        assert!(point > 10, "the rebuild has more than a few points");
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A rebuild counts each phase whose size it can tell: the counts only grow and end at their total, from the first row
    /// as from a point it goes on from, whose count begins with what was done before.
    #[test]
    fn a_rebuild_counts_its_phases_to_their_ends() {
        let dir = run_folder("scratch_catalog", "rebuild-counts").unwrap();
        let old = populated_old(&dir, "old.sqlite");
        let run_of = |path: &Path, watch, fail_at| {
            let mut run =
                Run::new(path, &SCHEMA, PATH_RULES, None, watch).mounts(Some(Arc::new(MountTable::empty(PATH_RULES))));
            (run.batch, run.fail_at) = (7, fail_at);
            let reached = |run: Run<'_>| run.reached;
            if pending(path).unwrap() {
                let outcome = run.resume().unwrap();
                assert!(carried_rows(&outcome).is_some(), "the resumed rebuild carried the old rows");
            } else {
                let ended = run.rebuild(Connection::open(path).unwrap(), "a test's difference".to_string(), true);
                assert_eq!(ended.is_err(), fail_at.is_some());
            }
            reached(run)
        };
        let counted = [
            (PreparePhase::Carry, PrepareUnit::Rows),
            (PreparePhase::Index, PrepareUnit::Parts),
            (PreparePhase::Verify, PrepareUnit::Rows),
            (PreparePhase::Derive, PrepareUnit::Parts),
        ];
        let path = dir.join("whole.sqlite");
        assert!(std::fs::copy(&old, &path).unwrap() > 0);
        let recorder = crate::progress::tests::Recorder::default();
        let reached = run_of(&path, &recorder, None);
        assert_eq!(recorder.check_counts(), counted);
        let carried = recorder.counts.lock().unwrap().iter().filter(|c| c.0 == PreparePhase::Carry).count();
        assert!(carried > 20, "the batches are told, not the tables alone: {carried} counts");

        let in_links = reached.iter().rposition(|what| what == "copy:links").expect("a batch of links");
        let path = dir.join("resumed.sqlite");
        assert!(std::fs::copy(&old, &path).unwrap() > 0);
        // A failure at the point numbered `fail_at` (1-based) is reached after `fail_at` points: the stop is counted there.
        let stopped = run_of(&path, &crate::progress::UNWATCHED, Some(u64::try_from(in_links).unwrap()));
        assert_eq!(stopped.len(), in_links, "the stop is at the point it was asked for");
        let recorder = crate::progress::tests::Recorder::default();
        let goes_on = run_of(&path, &recorder, None);
        assert!(goes_on.len() < reached.len(), "a rebuild that goes on does not run the points it had done");
        assert_eq!(recorder.check_counts(), counted, "a rebuild that goes on");
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// The manifest of the rebuild of the catalog at `path`.
    fn manifest(path: &Path) -> Manifest {
        Manifest::from_text(&std::fs::read_to_string(manifest_path(path)).unwrap()).unwrap()
    }

    /// A process that dies while it starts the copy again without the rows, between the building file's removal and the
    /// manifest, leaves a manifest at a later phase and no building file. The next start goes back to the copy and finishes
    /// (it failed with "no such table", at every start).
    #[test]
    fn a_rebuild_stopped_while_it_starts_its_copy_again_finishes_at_the_next_start() {
        let dir = run_folder("scratch_catalog", "restart-stopped").unwrap();
        let old = dir.join("old.sqlite");
        // An analysis of a file that is not there: the verify phase finds it, and the copy starts again without the rows.
        made(&old, true)
            .execute_batch(
                "PRAGMA foreign_keys = OFF;
                 INSERT INTO analysis(file_id, version, size, mtime, rotation, kind, analyzed, content_gen)
                     VALUES (999, 1, 1, 1, 0, 0, 1, 1);",
            )
            .unwrap();
        let whole = dir.join("whole.sqlite");
        assert!(std::fs::copy(&old, &whole).unwrap() > 0);
        let mut run = test_run(&whole);
        let outcome = run.rebuild(Connection::open(&whole).unwrap(), "a test's difference".to_string(), true).unwrap();
        assert!(carried_rows(&outcome).is_none(), "the orphan's rows are not carried");
        let removed =
            run.reached.iter().position(|what| what == "the building file removed for a new copy").expect("a new copy");

        let path = dir.join("stopped.sqlite");
        assert!(std::fs::copy(&old, &path).unwrap() > 0);
        let mut stopped = test_run(&path);
        stopped.fail_at = Some(u64::try_from(removed + 1).unwrap());
        assert!(stopped.rebuild(Connection::open(&path).unwrap(), "a test's difference".to_string(), true).is_err());
        assert_eq!(manifest(&path).phase, Phase::Verify, "the manifest is the one before");
        assert!(!building_path(&path).exists(), "and its building file is gone");
        let rebuilt = test_run(&path).resume().unwrap();
        match &rebuilt.carried {
            Carried::Nothing { reason } => assert!(reason.contains("foreign key"), "{reason}"),
            Carried::Rows { .. } => panic!("the orphan's rows were carried"),
        }
        assert!(!pending(&path).unwrap());
        // Each catalog made without the old one's rows has an id of its own, made at random.
        let but_its_id = |path: &Path| -> Vec<String> {
            dump(path).into_iter().filter(|row| !row.contains("\"catalog_id\"")).collect()
        };
        assert_eq!(but_its_id(&path), but_its_id(&whole), "the catalog the unbroken rebuild makes");
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A building file that is gone, or empty (as a start that found none used to leave it), at any phase after the copy
    /// starts the copy again, and the rebuild ends with the same catalog.
    #[test]
    fn a_rebuild_whose_building_file_is_gone_copies_again() {
        let dir = run_folder("scratch_catalog", "building-gone").unwrap();
        let old = populated_old(&dir, "old.sqlite");
        let reference = dir.join("reference.sqlite");
        assert!(std::fs::copy(&old, &reference).unwrap() > 0);
        let mut whole = test_run(&reference);
        let outcome =
            whole.rebuild(Connection::open(&reference).unwrap(), "a test's difference".to_string(), true).unwrap();
        assert!(carried_rows(&outcome).is_some(), "the reference rebuild carried the old rows");
        let expected = dump(&reference);
        // A stop at each manifest write: the manifest then names the phase it was written for.
        let mut met = Vec::new();
        for (at, _) in whole.reached.iter().enumerate().filter(|(_, what)| *what == "the manifest") {
            for empty in [false, true] {
                let path = dir.join(format!("gone-{at}-{empty}.sqlite"));
                assert!(std::fs::copy(&old, &path).unwrap() > 0);
                let mut run = test_run(&path);
                run.fail_at = Some(u64::try_from(at + 1).unwrap());
                assert!(
                    run.rebuild(Connection::open(&path).unwrap(), "a test's difference".to_string(), true).is_err()
                );
                let phase = manifest(&path).phase;
                if !(Phase::Index..=Phase::Finish).contains(&phase) {
                    continue;
                }
                met.push(phase);
                pg_dbfile::remove_database(&building_path(&path)).unwrap();
                if empty {
                    std::fs::write(building_path(&path), b"").unwrap();
                }
                let outcome = test_run(&path).resume().unwrap_or_else(|e| panic!("{phase:?}, empty {empty}: {e}"));
                assert!(carried_rows(&outcome).is_some(), "{phase:?}, empty {empty}: the old rows were carried");
                assert_eq!(dump(&path), expected, "{phase:?}, empty {empty}");
            }
        }
        met.dedup();
        assert_eq!(met, [Phase::Index, Phase::Verify, Phase::Derive, Phase::Finish]);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A process that dies inside a batch leaves the batch's journal beside the building file. The next start rolls the
    /// batch back and goes on with the copy from there: the copy is not made again from the first row.
    #[test]
    fn a_rebuild_killed_inside_a_batch_goes_on_from_the_batch_before() {
        let dir = run_folder("scratch_catalog", "hot-journal").unwrap();
        let old = populated_old(&dir, "old.sqlite");
        let reference = dir.join("reference.sqlite");
        assert!(std::fs::copy(&old, &reference).unwrap() > 0);
        let mut whole = test_run(&reference);
        whole.batch = 7;
        let outcome =
            whole.rebuild(Connection::open(&reference).unwrap(), "a test's difference".to_string(), true).unwrap();
        assert!(carried_rows(&outcome).is_some(), "the reference rebuild carried the old rows");
        let in_copy = whole.reached.iter().position(|what| what == "copy:files").expect("a batch of files");
        let in_index = whole.reached.iter().position(|what| what == "index:links_mn").expect("an index");
        for at in [in_copy, in_index] {
            let path = dir.join(format!("killed-{at}.sqlite"));
            assert!(std::fs::copy(&old, &path).unwrap() > 0);
            let mut run = test_run(&path);
            run.batch = 7;
            run.fail_at = Some(u64::try_from(at + 1).unwrap());
            assert!(run.rebuild(Connection::open(&path).unwrap(), "a test's difference".to_string(), true).is_err());
            // The files as they are on the disk in the middle of a batch: the database, and its journal.
            let building = building_path(&path);
            let journal = beside(&building, "-journal");
            let (db_copy, journal_copy) = (dir.join("mid-batch"), dir.join("mid-batch-journal"));
            {
                let mut conn = test_run(&path).open_building(COPY_CACHE).unwrap();
                let tx = conn.transaction().unwrap();
                assert!(tx.execute("UPDATE files SET size = size + 1000", []).unwrap() > 0, "the batch writes rows");
                assert!(std::fs::copy(&building, &db_copy).unwrap() > 0);
                assert!(std::fs::copy(&journal, &journal_copy).unwrap() > 0);
            }
            pg_dbfile::remove_database(&building).unwrap();
            std::fs::rename(&db_copy, &building).unwrap();
            std::fs::rename(&journal_copy, &journal).unwrap();
            assert!(std::fs::metadata(&journal).unwrap().len() > 0, "the batch's journal is there");

            let mut resumed = test_run(&path);
            resumed.batch = 7;
            let outcome = resumed.resume().unwrap();
            assert!(carried_rows(&outcome).is_some(), "point {at}: the resumed rebuild carried the old rows");
            assert!(!resumed.reached.iter().any(|what| what == "the building file's schema"), "not made again");
            assert_eq!(dump(&path), dump(&reference), "point {at}");
        }
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// What is left of a rebuild asks for less room as it goes on: what its own file holds is not asked for again, and
    /// the phases after the indexes ask for no sort.
    #[test]
    fn the_room_asked_for_is_what_is_left_to_do() {
        let (kept, half) = (40 * u64::GIB, 20 * u64::GIB);
        assert_eq!(room_left(Phase::Start, kept, 0), 121 * u64::GIB, "the rows, the largest index twice, and one");
        assert_eq!(room_left(Phase::Copy, kept, half), 101 * u64::GIB, "a copy half made");
        assert_eq!(room_left(Phase::Index, kept, kept), 81 * u64::GIB, "the rows are there");
        for phase in [Phase::Verify, Phase::Derive, Phase::Finish] {
            assert_eq!(room_left(phase, kept, kept), SPARE_ROOM, "{phase:?}");
            assert_eq!(room_left(phase, kept, 2 * kept), SPARE_ROOM, "{phase:?}: a file larger than the old one");
        }
        assert_eq!(room_left(Phase::Copy, u64::MAX, 0), u64::MAX);
    }

    /// The copies earlier migrations kept are named in the log with their size and left there; a copy that was not
    /// finished is removed, and no other file is touched.
    #[test]
    fn the_kept_copies_are_named_and_an_unfinished_one_removed() {
        let dir = run_folder("scratch_catalog", "kept-copies").unwrap();
        let path = dir.join("catalog.sqlite");
        let files = [
            "catalog.sqlite",
            "catalog.sqlite.pre-v4.bak",
            "catalog.sqlite.pre-v12.bak.partial",
            "catalog.sqlite.pre-v.bak.partial",
            "catalog.sqlite.pre-vX.bak",
            "other.sqlite.pre-v4.bak.partial",
            "catalog.sqlite.pre-v4.bak.mine",
        ];
        for name in files {
            std::fs::write(dir.join(name), b"1234567").unwrap();
        }
        let ((), records) = pg_testkit::capture(|| note_kept_copies(&path));
        let here = dir.display().to_string();
        let named: Vec<(&str, Option<&str>)> = records
            .iter()
            .filter_map(|r| Some((r.field("copy")?.strip_prefix(here.as_str())?, r.field("bytes"))))
            .map(|(name, bytes)| (name.trim_start_matches(['/', '\\']), bytes))
            .collect();
        assert_eq!(named.len(), 2, "{named:?}");
        assert!(named.contains(&("catalog.sqlite.pre-v4.bak", Some("7"))), "{named:?}");
        assert!(named.contains(&("catalog.sqlite.pre-v12.bak.partial", None)), "{named:?}");
        for name in files {
            assert_eq!(dir.join(name).exists(), name != "catalog.sqlite.pre-v12.bak.partial", "{name}");
        }
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// An earlier layout's copy needs the mount table as it was read: a resume with a table nobody read is refused in the
    /// copy, and the manifest is kept at it, so the next resume with a table that was read finishes the rebuild.
    #[test]
    fn a_resume_of_an_earlier_layout_waits_for_a_read_table() {
        let dir = run_folder("scratch_catalog", "resume-volumes-unknown").unwrap();
        let path = dir.join("catalog.sqlite");
        {
            let old = Connection::open(&path).unwrap();
            old.execute_batch(crate::test_support::BEFORE_ORDER_KEY).unwrap();
            old.execute_batch(r"INSERT INTO roots VALUES ('D:\p', 1);").unwrap();
        }
        // The fixture's paths are Windows paths (`meta.path_rules` is `windows`), so the runs use those rules on every platform.
        let mut run = Run::new(&path, &SCHEMA, PathRules::Windows, None, &crate::progress::UNWATCHED)
            .mounts(Some(Arc::new(MountTable::empty(PathRules::Windows))));
        run.batch = 7;
        run.fail_at = Some(4);
        assert!(run.rebuild(Connection::open(&path).unwrap(), "a test's difference".to_string(), true).is_err());
        assert!(pending(&path).unwrap(), "the rebuild is under way");
        let m = Manifest::from_text(&std::fs::read_to_string(manifest_path(&path)).unwrap()).unwrap();
        assert_eq!(m.phase, Phase::Copy, "stopped in the copy, which is where the table is needed");

        let mut unread = Run::new(&path, &SCHEMA, PathRules::Windows, None, &crate::progress::UNWATCHED)
            .mounts(Some(Arc::new(MountTable::unknown(PathRules::Windows))));
        unread.batch = 7;
        let err = unread.resume().expect_err("a table nobody read places none of the full paths");
        assert!(
            matches!(&err, Error::Refused { reason, .. } if **reason == pg_model::refusal::CatalogRefusal::VolumesUnknown),
            "{err}"
        );
        assert!(pending(&path).unwrap(), "the manifest is kept for the next preparation");

        let mut read = Run::new(&path, &SCHEMA, PathRules::Windows, None, &crate::progress::UNWATCHED)
            .mounts(Some(Arc::new(MountTable::empty(PathRules::Windows))));
        read.batch = 7;
        let outcome = read.resume().unwrap();
        assert!(carried_rows(&outcome).is_some(), "the old rows were carried once the table was read");
        assert!(!pending(&path).unwrap(), "a table that was read finishes the rebuild");
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A kept file changed while the rebuild is under way is `KeptChanged`, and the copy starts again from it.
    #[test]
    fn a_write_to_the_kept_file_is_kept_changed() {
        let dir = run_folder("scratch_catalog", "kept-changed").unwrap();
        let old = populated_old(&dir, "old.sqlite");
        let path = dir.join("catalog.sqlite");
        assert!(std::fs::copy(&old, &path).unwrap() > 0);
        let mut run = test_run(&path);
        run.batch = 7;
        // Stop after the first copy batch, then write to the kept file.
        run.fail_at = Some(4);
        assert!(run.rebuild(Connection::open(&path).unwrap(), "a test's difference".to_string(), true).is_err());
        let mut m = Manifest::from_text(&std::fs::read_to_string(manifest_path(&path)).unwrap()).unwrap();
        let kept = beside(&path, &m.kept);
        Connection::open(&kept)
            .unwrap()
            .change(1, "UPDATE meta SET value = 'changed' WHERE key = 'written_by'")
            .unwrap();
        let mut resumed = test_run(&path);
        resumed.batch = 7;
        let err = resumed.resume().expect_err("the changed kept file is refused");
        assert!(matches!(err, Error::KeptChanged { .. }), "{err}");
        // The copy starts again from the file as it is now, so the next resume finishes.
        m = Manifest::from_text(&std::fs::read_to_string(manifest_path(&path)).unwrap()).unwrap();
        assert_eq!(m.phase, Phase::Copy);
        let mut again = test_run(&path);
        again.batch = 7;
        let outcome = again.resume().unwrap();
        assert!(carried_rows(&outcome).is_some(), "the copy started again carried the old rows");
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// After the swap there is no journal beside the catalog, no manifest, and no building file.
    #[test]
    fn after_the_swap_there_is_no_journal_and_no_manifest() {
        let dir = run_folder("scratch_catalog", "after-swap").unwrap();
        let path = dir.join("catalog.sqlite");
        drop(made(&path, true));
        let rebuilt = rebuild_in_place(&path, BATCH_ROWS).unwrap();
        assert!(rebuilt.kept.exists(), "the old file is kept");
        assert!(!beside(&path, "-journal").exists());
        assert!(!building_path(&path).exists());
        assert!(!manifest_path(&path).exists());
        assert_eq!(carried_rows(&rebuilt), Some(0));
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A rebuild made while a file of the building's name is in the way is refused, and that file is kept.
    #[test]
    fn a_foreign_file_at_the_building_name_blocks_the_rebuild() {
        let dir = run_folder("scratch_catalog", "blocked").unwrap();
        let path = dir.join("catalog.sqlite");
        drop(made(&path, true));
        std::fs::write(building_path(&path), b"someone else's").unwrap();
        let err = rebuild_in_place(&path, BATCH_ROWS).expect_err("blocked");
        assert!(matches!(err, Error::RebuildBlocked { .. }), "{err}");
        assert_eq!(std::fs::read(building_path(&path)).unwrap(), b"someone else's");
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// The old layout's text forms are converted as they were: a `converted` column's expression names its old column.
    #[test]
    fn a_converted_column_reads_its_old_shape() {
        let old: Vec<String> = vec!["ext".to_string()];
        let value = converted("files", "ext", &old, true).expect("converted");
        assert!(value.contains("typeof(ext)"), "{value}");
        assert_eq!(converted("files", "name", &old, true), None);
    }

    /// The backup's copy taken earlier is kept, and nothing is copied again.
    #[test]
    fn a_copy_already_taken_is_kept() {
        let dir = run_folder("scratch_catalog", "backup-kept").unwrap();
        let path = dir.join("catalog.sqlite");
        let conn = made(&path, true);
        std::fs::write(backup_path(&path, 1), b"earlier copy").unwrap();
        back_up(&conn, &path, 1, &crate::progress::UNWATCHED).unwrap();
        assert_eq!(std::fs::read(backup_path(&path, 1)).unwrap(), b"earlier copy");
        drop(conn);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }
}
