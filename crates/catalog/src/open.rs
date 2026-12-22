//! The catalog's preparation and opening: [`Catalog::prepare`] (a [`Prepare`] builder with its options) judges the file at a
//! path, rebuilds or migrates it when it must, and makes the [`Catalog`] on it; [`Catalog::open`] opens a catalog that a
//! preparation has brought to this build's schema, for every connection after the first.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::{Connection, OpenFlags};

use pg_dbfile::Schema;
use pg_model::rules::PathRules;
use pg_platform::mounts::MountTable;
use pg_spill::SpillDir;
use pg_spill::owner::Owner;
use pg_spill::scratch::{Priority, ScratchRoot};

use crate::cache::{CacheTally, register_gauge as register_cache_gauge};
use crate::classify::{Action, Facts, LONGEST_NAME_SUFFIX, RELEASED, classify};
use crate::convert::table_columns;
use crate::core::{Catalog, register_wal_gauge};
use crate::drives::{DriveSource, Drives};
use crate::error::{Error, Result, volumes_unknown};
use crate::lifecycle::{
    check_rules, ensure_room_to_migrate, in_use, meta_text, newer_mark, refuse_read_only, take_lock, take_shared,
    try_exclusive, vacuum_if_owed,
};
use crate::progress::{FreeSpace, UNWATCHED, go_on};
use crate::rebuild::{
    Run, back_up, backup_path, db_file, note_kept_copies, pending, rebuild, resume, stores_full_paths,
};
use crate::role::Role;
use crate::schema::{
    Hooks, SCHEMA, SchemaSet, apply_settings, bring_to, current_expected, current_version, expected_for, keeps_copy,
    mismatch, register, version_in, version_of,
};
use crate::seen_count::{SeenCount, register_gauges};
use crate::types::{PREPARE_CACHE, Rebuilt, Versions, key_version_text};
use pg_model::num::count_u64;
use pg_model::progress::{PreparePhase, PrepareUnit, PrepareWatch};
use pg_model::refusal::CatalogRefusal as Refusal;

impl Catalog {
    /// Prepare the catalog at `path` for this build, creating it when new. A file that is not this build's catalog is
    /// judged before anything is written to it: its schema (every object, and the keys its creation seeds) must be the
    /// one this build makes for its version. One that isn't (an earlier layout, another build's, or not a database at
    /// all) is rebuilt: a new catalog in this build's layout is made beside it, the old rows are copied into it with
    /// their ids in batches (`rebuild`, a resumable state machine: a rebuild stopped part way is finished by the next
    /// preparation, see [`Catalog::rebuilt`]), and the old file is moved aside to a `.replaced` name. A
    /// row the copy can't take (a column the new layout needs that the old one lacks) fails the copy, and the new catalog
    /// is made empty, with the reason said. A catalog at a version after this build's is refused (made by another build),
    /// and so is one whose integer mark (`import_version`, `borders_version`, `pairing_version`, `thumbs_version`) is above
    /// this build's: a later build touched it, and an older one does not set its marks back. Both refusals are made before
    /// anything is written. So a downgrade is a backup restored by hand, the only way back to an older build's catalog.
    /// Its version marks are set to `versions`. The library calls this once, before anything else opens the catalog. A
    /// change to the file (a rebuild, or a migration) needs no other process or connection to have it open: otherwise
    /// it fails with the catalog untouched, and the one that has it open is left as it is. An older layout that stored
    /// full paths needs a mount table that was read: `prepare` has none, so it refuses that layout (use
    /// [`Catalog::preparing`] with [`Prepare::mounts`] or [`Prepare::drives`]).
    pub fn prepare(path: &Path, versions: Versions, rules: PathRules) -> Result<Catalog> {
        Catalog::preparing(path, versions, rules).run()
    }

    /// A preparation of the catalog at `path`, to be configured and then run ([`Prepare::run`]): the one that watches it and
    /// can stop it, the schema it is brought to, and the free space its volume is taken to have. [`Catalog::prepare`] is
    /// this with the defaults.
    pub fn preparing(path: &Path, versions: Versions, rules: PathRules) -> Prepare<'_> {
        Prepare {
            path,
            versions,
            rules,
            schemas: None,
            watch: &UNWATCHED,
            free_space: None,
            drives: Drives::Unset,
            caller: None,
        }
    }

    /// Open a catalog this process has prepared ([`Catalog::prepare`], which makes it, brings it to this build's schema
    /// and sets the build's version marks): the settings and the SQL functions. Every connection to it (the app's
    /// threads, the background job, the writer) runs this, so the check is the schema's itself, against the cached
    /// expected schema, and is not repeated for the marks. An error if the catalog isn't there, or its schema isn't this
    /// build's (another program changed it since it was prepared).
    ///
    /// `role` says what the connection is for ([`Role`]); its page cache is the role's, fixed for the connection's life
    /// (BOUNDED_MEMORY_PLAN D3). A read-only role opens the file read-only, so it cannot write by accident.
    ///
    /// The open's span `catalog.open` names its caller: here the current span's name (`unnamed` outside every span). A
    /// caller that can name itself opens with [`Catalog::open_for`].
    pub fn open(path: &Path, rules: PathRules, role: Role) -> Result<Catalog> {
        Catalog::open_for(path, rules, role, crate::transaction::caller_here())
    }

    /// [`Catalog::open`], with `caller` (the code that opens it: `app.pool`, `lane`, `coordinator.route`) as the
    /// `caller` field of its span `catalog.open`, so a run's opens can be told apart by more than their role.
    pub fn open_for(path: &Path, rules: PathRules, role: Role, caller: &str) -> Result<Catalog> {
        Catalog::open_through(path, rules, role, caller, None)
    }

    /// [`Catalog::open_for`], through the file layer that reads `ahead` around each page (`pg_sqlite::read_ahead`), or
    /// SQLite's own with `None`: a list's connections read most of the file, page by page, and take the layer
    /// (GRID_LOAD_PLAN L6).
    pub(crate) fn open_through(
        path: &Path,
        rules: PathRules,
        role: Role,
        caller: &str,
        ahead: Option<pg_sqlite::ReadAhead>,
    ) -> Result<Catalog> {
        let _open =
            pg_span::pg_span!(tracing::Level::INFO, "catalog.open", mode = "open", role = role.key(), caller = caller)
                .entered();
        // A rebuild under way (its manifest is there) is named, not waited for: the file at the path is not yet the catalog,
        // or is the old one still, and `Catalog::prepare` finishes the rebuild.
        if path != Path::new(":memory:") && pending(path)? {
            return Err(Error::Rebuilding { path: path.display().to_string() });
        }
        // Held before the file is looked at: a rebuild in progress is waited for, not read half-made.
        // A catalog that isn't there is the open's error below, and no marker is made for it.
        // A file that can't be checked for is not taken as absent: the open would then go on without the shared hold.
        let present = path
            .try_exists()
            .map_err(|e| Error::step(format!("catalog {}: checking it is there", path.display()), e))?;
        let live = if path == Path::new(":memory:") || !present { None } else { Some(take_shared(path)?) };
        let access = if role.writes() { OpenFlags::SQLITE_OPEN_READ_WRITE } else { OpenFlags::SQLITE_OPEN_READ_ONLY };
        let flags = (OpenFlags::default() - OpenFlags::SQLITE_OPEN_CREATE - OpenFlags::SQLITE_OPEN_READ_WRITE) | access;
        pg_dbfile::configure_sqlite();
        let file = db_file(path);
        let mut conn = match ahead {
            None => Connection::open_with_flags(file, flags),
            // The layer is registered after SQLite is configured (above): finding the default layer starts SQLite.
            Some(ahead) => {
                pg_sqlite::read_ahead(ahead).and_then(|layer| Connection::open_with_flags_and_vfs(file, flags, layer))
            }
        }
        .map_err(|e| Error::step(format!("catalog {}: opening it", path.display()), e))?;
        pg_dbfile::install_progress(&mut conn, None)?;
        // The verification build guards the app's writes of `files.missing` (plan §1.2). A test's connections are not guarded.
        if !cfg!(test) {
            pg_dbfile::guard_writes(&mut conn)?;
        }
        apply_settings(&conn)?;
        let temp = if path == Path::new(":memory:") { None } else { Some(claim_temp(path)?) };
        set_temp(&conn, temp.as_deref(), path)?;
        pg_dbfile::set_cache_size(&conn, role.cache_size())?;
        let current = current_version()?;
        let version = pg_dbfile::user_version(&conn)?;
        // The conditions `prepare` refuses by, each with its one text (`Refusal`): this build's schema is opened as it is.
        if version > current {
            return Err(refused(path, &conn, Refusal::NewerSchema { found: version, current, written_by: None }));
        }
        if version < current {
            return Err(refused(path, &conn, Refusal::OlderSchema { found: version, current }));
        }
        if let Some(why) = mismatch(&conn, current_expected()?)? {
            return Err(refused(path, &conn, Refusal::Drift { found: version, why: why.to_string() }));
        }
        check_rules(&conn, path, rules)?;
        register(&conn, rules)?;
        register_gauges();
        register_cache_gauge();
        register_wal_gauge(conn.path());
        let cache = CacheTally::new(&conn);
        Ok(Catalog {
            _cache: cache,
            conn,
            rules,
            role,
            rebuilt: None,
            _live: live,
            temp,
            passive: AtomicU64::new(0),
            seen: SeenCount::default(),
            indexes_built: std::cell::Cell::new(0),
        })
    }
}

/// The temporary folders this process has claimed, one per catalog file (D21). SQLite's temporary directory is process-wide
/// (`PRAGMA temp_store_directory` sets it for every connection), so a folder that was set stays claimed until the process
/// ends: a catalog that opens later must not leave another's temporary files pointing at a folder that is gone. Each claim
/// is `Owner::Sqlite` with no bytes reserved and interactive priority, so opening a catalog is never refused for room.
static TEMP_CLAIMS: Mutex<Vec<(PathBuf, SpillDir)>> = Mutex::new(Vec::new());

/// The scratch folder for SQLite's temporary files of the catalog at `path` (D21): claimed once per process and kept, made
/// beside the catalog (`<catalog>.scratch/sqlite/…`), on the catalog's volume.
fn claim_temp(path: &Path) -> Result<PathBuf> {
    let mut claims = TEMP_CLAIMS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, held)) = claims.iter().find(|(file, _)| file == path) {
        return Ok(held.path().to_path_buf());
    }
    let scratch = ScratchRoot::open(path)
        .map_err(|e| Error::step(format!("catalog {}: its scratch folder", path.display()), e))?;
    let claim = scratch
        .claim(Owner::Sqlite, 0, Priority::Interactive)
        .map_err(|e| Error::step(format!("catalog {}: its temporary folder", path.display()), e))?;
    let folder = claim.path().to_path_buf();
    claims.push((path.to_path_buf(), claim));
    Ok(folder)
}

/// Points `conn`'s temporary files at `temp`, the folder [`claim_temp`] gave the catalog (`None` in memory).
fn set_temp(conn: &Connection, temp: Option<&Path>, path: &Path) -> Result<()> {
    match temp {
        Some(folder) => crate::schema::set_temp_directory(conn, folder)
            .map_err(|e| Error::step(format!("catalog {}: its temporary folder", path.display()), e)),
        None => Ok(()),
    }
}

/// A preparation of a catalog ([`Catalog::preparing`]): the work [`Catalog::prepare`] does, with its options.
pub struct Prepare<'a> {
    path: &'a Path,
    versions: Versions,
    rules: PathRules,
    /// The schema the catalog is brought to; the build's own when `None`.
    schemas: Option<&'a SchemaSet<'a>>,
    watch: &'a dyn PrepareWatch,
    free_space: Option<&'a FreeSpace<'a>>,
    /// Where the volumes are mounted, for a carry of a layout that stored full paths (`rebuild::Locator`). Such a carry
    /// needs a table that was read (`MountTable::known`); without one it is refused, and the catalog is left as it was.
    drives: Drives<'a>,
    /// The code that prepares the catalog, for the `caller` field of its span `catalog.open`; the current span's name when
    /// `None`.
    caller: Option<&'a str>,
}

impl<'a> Prepare<'a> {
    /// Names the code that prepares the catalog (`app.open`, `driver`): the `caller` field of its span `catalog.open`.
    pub fn caller(mut self, caller: &'a str) -> Self {
        self.caller = Some(caller);
        self
    }

    /// Locates an older layout's full paths through `table`, the volumes' mount table as the app reads it.
    pub fn mounts(mut self, table: Arc<MountTable>) -> Self {
        self.drives = Drives::Table(table);
        self
    }

    /// Locates an older layout's full paths through `source`'s table, which is asked for (and waited for, as
    /// [`PreparePhase::Drives`]) only when the catalog has such a layout.
    pub fn drives(mut self, source: &'a dyn DriveSource) -> Self {
        self.drives = Drives::Source(source);
        self
    }

    /// Reports the preparation's progress to `watch`, which can stop it ([`PrepareWatch`]).
    pub fn watch(mut self, watch: &'a dyn PrepareWatch) -> Self {
        self.watch = watch;
        self
    }

    /// Takes the free bytes of the catalog's volume from `space`, in place of the volume's own report. A test's room for a
    /// migration.
    pub fn free_space(mut self, space: &'a FreeSpace<'a>) -> Self {
        self.free_space = Some(space);
        self
    }

    /// Brings the catalog to `set`, rather than the build's own schema. Test-only until the crash tests need it
    /// from outside the crate, which is when `SchemaSet` becomes public behind the `fixture` feature.
    #[cfg(test)]
    pub(crate) fn schemas(mut self, set: &'a SchemaSet<'a>) -> Self {
        self.schemas = Some(set);
        self
    }

    /// Prepares the catalog as [`Catalog::prepare`] describes. [`Error::Cancelled`] when the one that watches it stopped it:
    /// the next preparation goes on from there.
    ///
    /// The stop is looked at while another process's lock is waited for, and then only where the catalog is held
    /// exclusively or nothing is being judged: what decides the change to make reads a failed query as "not there"
    /// (`meta_text`, `newer_mark`), so an interrupt among those could lead to a wrong decision.
    pub fn run(self) -> Result<Catalog> {
        let watch = self.watch;
        self.prepare().map_err(|e| if watch.stopped() && e.is_stop() { Error::Cancelled } else { e })
    }

    fn prepare(self) -> Result<Catalog> {
        let Prepare { path, versions, rules, schemas, watch, free_space, mut drives, caller } = self;
        let caller: &str = match caller {
            Some(caller) => caller,
            None => crate::transaction::caller_here(),
        };
        let role = Role::Prepare.key();
        let _open = pg_span::pg_span!(tracing::Level::INFO, "catalog.open", mode = "prepare", role, caller).entered();
        watch.phase(PreparePhase::Check);
        pg_span::note("checking the catalog");
        let set = schemas.unwrap_or(&SCHEMA);
        let memory = path == Path::new(":memory:");
        // A path too long for its files is refused before the lock file or the database is named: SQLite would fail on it
        // with no words for why. It is a fact of the path, not of the file, so it is not `classify`'s.
        if !memory && !pg_platform::sqlite::fits_beside(path, LONGEST_NAME_SUFFIX) {
            return Err(Error::Refused { path: path.display().to_string(), reason: Box::new(Refusal::PathTooLong) });
        }
        let _lock = if memory { None } else { Some(take_lock(path, watch)?) };
        go_on(watch)?;
        // The temporaries a crash left beside the catalog, swept under its lock (`pg_platform::file::sweep_staged`). A folder
        // that cannot be read is logged; the preparation goes on.
        if let Some(folder) = path.parent().filter(|f| !memory && !f.as_os_str().is_empty())
            && let Err(error) = pg_platform::file::sweep_staged(folder)
        {
            tracing::warn!(folder = %folder.display(), %error, "catalog.sweep_staged_failed");
        }
        // The copies earlier migrations kept, said in the log, and an unfinished one removed: before any check of the room,
        // which that one would take.
        if !memory {
            note_kept_copies(path);
        }
        let current = version_in(set)?;
        // The build's current schema is built once per process; a custom one, and an earlier version, are built here.
        let custom;
        let current_schema: &Schema = match schemas {
            None => current_expected()?,
            Some(_) => {
                custom = expected_for(set, current)?;
                &custom
            }
        };
        // A rebuild that was under way (its manifest beside the catalog) is finished before the file is judged: the phase its
        // manifest names is run on, and the file at the path is then the replacement (or the old file is still to be moved
        // aside, which the rebuild does first). Under the exclusive hold, as a rebuild is made. A rebuild this build would
        // not start (its old file is one this build migrates or opens) is given up, and the old file is put back to be
        // judged below as any other.
        let mut rebuilt: Option<Rebuilt> = None;
        if !memory && pending(path)? {
            let exclusive = try_exclusive(path)?.ok_or_else(|| in_use(path))?;
            let owed = |old: &Path| rebuild_owed(old, set, rules, current, current_schema);
            rebuilt = resume(path, set, rules, free_space, watch, drives.clone(), &owed)?;
            drop(exclusive);
        }
        // The scratch claim first, so the connections made below take its folder (D21); a file in memory has none.
        let temp = if memory { None } else { Some(claim_temp(path)?) };
        pg_dbfile::configure_sqlite();
        let mut conn = Connection::open(db_file(path))
            .map_err(|e| Error::step(format!("catalog {}: opening it", path.display()), e))?;
        set_temp(&conn, temp.as_deref(), path)?;
        pg_dbfile::install_progress(&mut conn, None)?;
        // The verification build guards the app's writes of `files.missing` (plan §1.2). A test's connections are not guarded.
        if !cfg!(test) {
            pg_dbfile::guard_writes(&mut conn)?;
        }
        // The functions before anything reads or writes the links: the name index (`links_mn`) is on one, so the schema's
        // creation, a migration, a key recompute and every write of a link call it.
        register(&conn, rules)?;
        // A log beside the catalog is one a process left as it ended, or one of a process that has the catalog open. The
        // first read below replays the first kind (the size of the log is its time); the second costs nothing.
        let log = if memory { 0 } else { log_bytes(path) };
        if log > 0 {
            watch.phase(PreparePhase::Recover { bytes: log });
            pg_span::note("recovering the catalog's log");
        }
        let version = version_of(&conn)?;
        if log > 0 {
            watch.phase(PreparePhase::Check);
            pg_span::note("checking the catalog");
        }
        let drift = drift_of(&conn, version, set, current, current_schema)?;
        // The lock order of a change: the exclusive hold first, kept through the change. Without it a change is refused
        // before anything is moved; a catalog that needs no change is held shared, below, as any open catalog is.
        // A catalog whose `key_version` mark is another's (or missing) has its keys recomputed under the lock: a change.
        let key_text = key_version_text();
        let stored_key_version = meta_text(&conn, "key_version");
        // What `classify` decides from the file's facts. A refusal is made before anything is written; a drift is carried
        // only while nothing is released, and only from a catalog whose `key_version` says which keys its rows have.
        let facts = Facts {
            version,
            current,
            drift: drift.as_deref(),
            has_key_version: stored_key_version.is_some(),
            newer_mark: newer_mark(&conn, versions),
        };
        let action = match classify(&facts, RELEASED) {
            Action::Refuse(refusal) => return Err(refused(path, &conn, refusal)),
            action => action,
        };
        // A catalog of this build's schema whose paths were stored under other rules is refused before anything is
        // written to it: its migrations would convert its rows under these rules (a rebuild checks them itself).
        if matches!(action, Action::Open | Action::Upgrade { .. }) {
            check_rules(&conn, path, rules)?;
        }
        let why = match &action {
            Action::MoveAsideThenCreate => Some("not a catalog".to_string()),
            Action::RebuildCarry { why } => Some(why.clone()),
            _ => None,
        };
        let key_stale =
            version.is_some_and(|found| found > 0) && stored_key_version.as_deref() != Some(key_text.as_str());
        let changes = why.is_some() || key_stale || version.is_some_and(|found| found != current);
        // A catalog marked read-only is not changed: refused by name before the hold is taken (the lock file may be made
        // beside it, but nothing of the catalog is).
        if changes && !memory && std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) {
            return Err(refuse_read_only(path));
        }
        let exclusive = if memory { None } else { try_exclusive(path)? };
        if changes && !memory && exclusive.is_none() {
            return Err(in_use(path));
        }
        go_on(watch)?;
        if let Some(why) = why {
            // An older layout's full paths are placed through the mount table, so a table that was not read refuses the
            // rebuild here, before the old file is moved aside (`Run::copy` refuses the same case when a rebuild resumes).
            // Only a catalog that can be read has such paths: a file that is not a database is moved aside unread, and
            // its folders table can't be queried.
            if matches!(action, Action::RebuildCarry { .. }) {
                let full_paths = stores_full_paths(&table_columns(&conn, "main", "folders")?);
                if full_paths {
                    let table = drives.known(watch, PreparePhase::Check)?.ok_or_else(|| volumes_unknown(path))?;
                    drives = Drives::Table(table);
                }
            }
            // The rebuild checks its room before it moves the old file aside (`NoSpace`), with the manifest kept for the
            // next start where the room is short.
            pg_span::note("rebuilding the catalog");
            let run = Run::new(path, set, rules, free_space, watch).drives(drives);
            rebuilt = Some(rebuild(conn, why, version.is_some(), run)?);
            pg_span::note("reopening the rebuilt catalog");
            conn = Connection::open(db_file(path))
                .map_err(|e| Error::step(format!("catalog {}: reopening it after its rebuild", path.display()), e))?;
            set_temp(&conn, temp.as_deref(), path)?;
            pg_dbfile::install_progress(&mut conn, None)?;
            // The verification build guards the app's writes of `files.missing` (plan §1.2). A test's connections are not guarded.
            if !cfg!(test) {
                pg_dbfile::guard_writes(&mut conn)?;
            }
            register(&conn, rules)?;
        }
        // An empty file takes incremental auto-vacuum before its first table (where it is a page-1 change, at once).
        if version == Some(0) && rebuilt.is_none() {
            conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        }
        apply_settings(&conn)?;
        // What follows is one-off work over whole tables (the copy aside, a migration, its `VACUUM`, a mark's
        // recompute), which reads each page once or twice: on a small cache, so it does not fill the cache with the whole
        // file (a migration's peak commit was 438 MiB with it). `apply_settings` restores the connection's at the end.
        pg_dbfile::set_cache_size(&conn, PREPARE_CACHE)?;
        // A catalog of this build's schema at an earlier version is migrated in place. It is copied aside first only when one
        // of the migrations rewrites the user's rows (`Migration::keeps_copy`); a rebuilt one's old file is kept as it was.
        let upgrade = match action {
            Action::Upgrade { from } if !memory => Some(from),
            _ => None,
        };
        // The migration's span: the copy aside and the steps that bring the file forward. Entered only for an upgrade.
        let migrate = upgrade.map(|found| {
            pg_span::pg_span!(tracing::Level::INFO, "catalog.migrate", from = found, to = current).entered()
        });
        let mut copy = None;
        if let Some(found) = upgrade {
            let keeps = keeps_copy(set, found);
            ensure_room_to_migrate(path, keeps, free_space)?;
            if keeps {
                pg_span::note("copying the catalog aside before its migration");
                back_up(&conn, path, found, watch)?;
                copy = Some(backup_path(path, found));
            }
            note_upgrade(found, current, copy.as_deref());
        }
        pg_span::note("bringing the catalog to this build's schema");
        let brought = bring_to(&conn, set, rules, current, &Hooks::watched(watch)).map_err(|e| {
            let path = path.display();
            let what = match (upgrade, &copy) {
                (Some(found), Some(copy)) => format!(
                    "catalog {path}: the upgrade from version {found} failed; the catalog as it was is kept at {}",
                    copy.display()
                ),
                // Each migration is one transaction with its version: the failed one left nothing.
                (Some(found), None) => format!(
                    "catalog {path}: the upgrade from version {found} failed; the catalog is left as it was before the \
                     step that failed"
                ),
                (None, _) => format!("catalog {path}: bringing it to this build's schema"),
            };
            Error::step(what, e)
        });
        drop(migrate);
        brought?;
        // The indexes a first import's walk set aside and did not make again, its lease gone (a crash, or a walk stopped
        // before its builds): made now, before the catalog opens (D4). A live walk's are left to it, and so are those a
        // walk asked for will take over as it continues the first import (`deferred_ddl::left_to_a_continuation`, R6):
        // the schema check passes them as owed.
        let owed = !crate::deferred_ddl::orphaned(&conn)?.is_empty();
        if owed && !crate::deferred_ddl::left_to_a_continuation(&conn, rules)? {
            watch.phase(PreparePhase::Index);
            pg_span::note("making the indexes a walk set aside");
            let told = |made: usize, of: usize| watch.count(count_u64(made), count_u64(of), PrepareUnit::Parts);
            let made = crate::deferred_ddl::build_orphaned(&conn, &|| watch.stopped(), &told).map_err(|e| {
                Error::step(format!("catalog {}: making the indexes a walk set aside", path.display()), e)
            })?;
            pg_span::note(&format!("made {} of the indexes a walk set aside", made.len()));
            // A stop leaves the indexes that are not made owed, and returns the others as made.
            go_on(watch)?;
        }
        pg_span::note("checking the schema");
        if let Some(why) = mismatch(&conn, current_schema)? {
            return Err(refused(path, &conn, Refusal::Drift { found: current, why: why.to_string() }));
        }
        check_rules(&conn, path, rules)?;
        // The one-time compaction (incremental auto-vacuum's conversion) only under the exclusive hold: it writes the whole
        // file, and a start that holds it shared must not make every other process wait for it.
        pg_span::note("compacting the catalog after its migration");
        vacuum_if_owed(&conn, (!memory).then_some(path), exclusive.is_some() || memory, watch)?;
        // The last point to stop at: from here on the marks and the run are this start's.
        go_on(watch)?;
        // The marks are this build's or older (a later build's were refused above, before anything was written). Each mark
        // that moved starts its Upgrade step (`upgrade`), whose batches make the rows follow: the keys' algorithm (under
        // the exclusive hold taken above, a copy carried the old file's mark), the missing files (`held_exts`), the taken
        // zone, the import, the borders, the pairing and the thumbnails. The cost here does not depend on the library.
        pg_span::note("setting the version marks");
        crate::upgrade::begin_marks(&conn, versions)
            .map_err(|e| Error::step(format!("catalog {}: its version marks", path.display()), e))?;
        // The run advances once per prepare (D11): the marks of the run that ended stop counting. A plain open never does.
        crate::lifecycle::begin_run(&conn)
            .map_err(|e| Error::step(format!("catalog {}: its run", path.display()), e))?;
        apply_settings(&conn)?;
        conn.release_memory()?;
        // The change is made: the catalog's own shared hold takes the exclusive one's place (no other holder can have
        // come in meanwhile, since the preparer's lock is still held). The note moves on from the marks' step, which is
        // done: the thread's note outlives the open, and the watchdog would show a later stall of it as that step's.
        pg_span::note("taking the catalog's shared hold");
        drop(exclusive);
        let live = if memory { None } else { Some(take_shared(path)?) };
        register_gauges();
        register_cache_gauge();
        register_wal_gauge(conn.path());
        let cache = CacheTally::new(&conn);
        pg_span::note("the catalog is prepared");
        Ok(Catalog {
            _cache: cache,
            conn,
            rules,
            role: Role::Keeper,
            rebuilt,
            _live: live,
            temp,
            passive: AtomicU64::new(0),
            seen: SeenCount::default(),
            indexes_built: std::cell::Cell::new(0),
        })
    }
}

/// The size of the write-ahead log beside the catalog at `path`: 0 when there is none, or it can't be told (this is for
/// the progress shown alone).
fn log_bytes(path: &Path) -> u64 {
    std::fs::metadata(pg_platform::file::beside(path, "-wal")).map_or(0, |m| m.len())
}

/// The error for a file `prepare` refuses (`classify`'s reason). A newer schema or mark names the build that last changed
/// the file (`meta.written_by`), so the user knows which build to open it with; nothing suggests deleting the file.
fn refused(path: &Path, conn: &Connection, refusal: Refusal) -> Error {
    let refusal = match refusal {
        Refusal::NewerSchema { found, current, .. } => {
            Refusal::NewerSchema { found, current, written_by: meta_text(conn, "written_by") }
        }
        Refusal::NewerMark { mark, found, current, .. } => {
            Refusal::NewerMark { mark, found, current, written_by: meta_text(conn, "written_by") }
        }
        other => other,
    };
    Error::Refused { path: path.display().to_string(), reason: Box::new(refusal) }
}

/// How the schema of the file at `conn`, at `version`, differs from the one this build expects for that version (`None`:
/// as expected). A later build's schema has no expected one here, and a file that is not a database has no version:
/// `classify` decides those, not this comparison. `current_schema` is the expected schema of `current`, this build's.
fn drift_of(
    conn: &Connection,
    version: Option<i64>,
    set: &SchemaSet<'_>,
    current: i64,
    current_schema: &Schema,
) -> Result<Option<String>> {
    Ok(match version {
        None => None,
        Some(found) if found > current => None,
        Some(found) if found == current => mismatch(conn, current_schema)?,
        Some(found) => mismatch(conn, &expected_for(set, found)?)?,
    }
    .map(|m| m.to_string()))
}

/// Whether this build rebuilds the file at `path` (`classify`'s `RebuildCarry` or `MoveAsideThenCreate`), judged as
/// `prepare` judges a file, read only: the check of a rebuild a resume finds under way (`rebuild::resume`). A file it
/// opens, migrates or refuses is not rebuilt. The marks are not read here: a file a later build marked is refused by
/// `prepare` once it is back at its name, as it would have been.
fn rebuild_owed(
    path: &Path,
    set: &SchemaSet<'_>,
    rules: PathRules,
    current: i64,
    current_schema: &Schema,
) -> Result<bool> {
    pg_dbfile::configure_sqlite();
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|e| Error::step(format!("catalog {}: opening it to judge it", path.display()), e))?;
    register(&conn, rules)?;
    let version = version_of(&conn)?;
    let drift = drift_of(&conn, version, set, current, current_schema)?;
    let facts = Facts {
        version,
        current,
        drift: drift.as_deref(),
        has_key_version: meta_text(&conn, "key_version").is_some(),
        newer_mark: None,
    };
    Ok(matches!(classify(&facts, RELEASED), Action::RebuildCarry { .. } | Action::MoveAsideThenCreate))
}

/// Records a one-time upgrade of the catalog: the versions, and the copy of the old file when one is kept.
pub(crate) fn note_upgrade(from: i64, to: i64, copy: Option<&Path>) {
    match copy {
        Some(copy) => {
            tracing::info!(from, to, copy = %copy.display(), "catalog: one-time upgrade; the old file is kept");
        }
        None => tracing::info!(from, to, "catalog: one-time upgrade in place"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::versions;

    /// Each open's span names its caller and its role: the caller a call site gives, or the span it opens in.
    #[test]
    fn an_open_names_its_caller_and_its_role() {
        let dir = pg_testkit::run_folder("scratch_catalog", "open-caller").unwrap();
        let path = dir.join("catalog.sqlite");
        let rules = pg_platform::native::PATH_RULES;
        let ((), records) = pg_testkit::capture(|| {
            let prepared =
                Catalog::preparing(&path, versions(), rules).caller("test.open-caller.prepare").run().unwrap();
            drop(Catalog::open_for(&path, rules, Role::Pool, "test.open-caller.named").unwrap());
            let span = tracing::info_span!("test.open-caller.span");
            drop(span.in_scope(|| Catalog::open(&path, rules, Role::Lane)).unwrap());
            drop(prepared);
        });
        let opened = |caller: &str| {
            records.iter().find(|r| r.name == "catalog.open" && r.field("caller") == Some(caller)).map(|r| {
                (r.field("mode").unwrap_or_default().to_string(), r.field("role").unwrap_or_default().to_string())
            })
        };
        assert_eq!(opened("test.open-caller.prepare"), Some(("prepare".to_string(), "prepare".to_string())));
        assert_eq!(opened("test.open-caller.named"), Some(("open".to_string(), "pool".to_string())));
        assert_eq!(opened("test.open-caller.span"), Some(("open".to_string(), "lane".to_string())));
    }

    /// D21: a catalog's temporary folder is claimed once per process, made beside the catalog, and given back on every
    /// later call, so the folder SQLite's process-wide setting names stays there while the process runs.
    #[test]
    fn a_catalogs_temporary_folder_is_claimed_once_and_kept() {
        let dir = pg_testkit::run_folder("scratch_catalog", "temp-claim").unwrap();
        let file = dir.join("catalog.sqlite");
        let first = claim_temp(&file).unwrap();
        assert!(first.is_dir(), "the claim's folder is made");
        assert!(first.starts_with(dir.join("catalog.sqlite.scratch")), "beside the catalog: {}", first.display());
        assert_eq!(claim_temp(&file).unwrap(), first, "a second call gives the same folder");
    }
}
