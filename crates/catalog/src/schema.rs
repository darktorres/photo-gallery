//! The catalog's schema: the SQL that makes a new catalog, the version a file is at, and how a file is brought to a
//! version. A file is compared with [`expected_for`], the schema this build makes in memory from the same SQL, so the
//! layout checked is the layout created.
//!
//! ## Storage
//!
//! The layout is [`BASELINE`], a literal SQL file (`baseline.sql`): every table, index, view and trigger the catalog
//! had at [`BASELINE_SCHEMA`], and the rows creation seeds in `meta`, then the migrations ([`MIGRATIONS`]). The baseline
//! is frozen: every change to the layout is a migration, so a catalog of an earlier version is brought forward in place
//! (`Catalog::prepare`'s Upgrade: a copy aside, then the migrations), and the rebuild is left for a file whose layout no
//! version describes (`classify`'s `RebuildCarry`, while nothing is released). A new catalog is made at the baseline and
//! migrated to the current version, so the layout checked is the layout every catalog reaches.
//! The ids of `files`, `folders`, `roots` and `scans` are AUTOINCREMENT, so a removed id is never reissued (a scan's lease
//! is matched by its id); `notices` is bounded
//! by its trigger; `file_failures` keeps an import row hidden while its file is pending or missing.
//!
//! A migration is a list of steps ([`Step`]): SQL that changes the layout, or a Rust conversion of rows, which finds the
//! old shape by the columns it has and is idempotent. The rebuild's copy runs every Rust step of every migration on the
//! copied rows (`crate::rebuild::carry_rows`).

use std::path::Path;

use pg_dbfile::{Damage, Expected, Schema};

use pg_model::bytes::ByteUnits;
use pg_model::rules::PathRules;
use rusqlite::{Connection, Transaction};

use crate::convert::Source;
use crate::error::{Error, Result};
use crate::progress::{UNWATCHED, go_on};
use crate::role::DEFAULT_CACHE;
use crate::transaction::write_transaction;
use pg_model::progress::{PreparePhase, PrepareWatch};

/// `PRAGMA auto_vacuum`'s value for incremental vacuum (0 none, 1 full, 2 incremental).
pub(crate) const AUTO_VACUUM_INCREMENTAL: i64 = 2;

/// One step of a migration: SQL that changes the layout, or a conversion of rows (`Source`: the old shape it reads from),
/// which is idempotent. `PathRules`: the rules the catalog's paths are stored under.
#[derive(Clone, Copy)]
pub(crate) enum Step {
    Sql(&'static str),
    /// A data conversion in Rust. No shipped migration uses one now (the lane totals of version 5 are counted by the Upgrade,
    /// `upgrade::Step::RootSets`), so outside the tests it is kept for the next conversion, and is not built.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "no shipped migration converts rows in Rust now; kept for the next")
    )]
    Rust(fn(&Transaction<'_>, Source, PathRules) -> Result<()>),
}

/// The version of a catalog made from the baseline, before any migration.
pub(crate) const BASELINE_SCHEMA: i64 = 1;

// The registry's schema version is the baseline and its migrations; a migration added without the registry's bump fails
// here. The baseline's `pairing_version` seed is the literal `1` in `baseline.sql`, so the registry's value must be 1.
/// The number of migrations, as a version step (a `const` loop, since `try_from` is not `const`).
const MIGRATION_COUNT: i64 = {
    let mut count: i64 = 0;
    let mut index = 0;
    while index < MIGRATIONS.len() {
        index += 1;
        count += 1;
    }
    count
};
const _: () = assert!(pg_model::versions::CATALOG_SCHEMA_VERSION == BASELINE_SCHEMA + MIGRATION_COUNT);
const _: () = assert!(pg_model::versions::PAIRING_VERSION == 1);

/// One migration: the steps that take a catalog one version on, in order, in one transaction with the version.
/// `rebuilds_tables`: the migration drops tables that have dependants. `DROP TABLE` of a parent runs an implicit `DELETE`
/// with foreign keys on, which cascades into its children (their analyses, ratings, queued writes), so such a migration
/// runs with foreign keys off and `legacy_alter_table` on (see [`ForeignKeysOff`]), and checks that they are off before
/// its first step. The pragma is a no-op inside a transaction, so it is set around the migration, not in it.
/// `keeps_copy`: the migration rewrites the user's rows, so the whole catalog is copied aside before it
/// (`rebuild::back_up`), which needs twice its size free. A migration that only adds objects, or replaces triggers, views
/// and indexes, leaves every row as it was: it makes no copy (STARTUP_PLAN Q1), and what is lost is only the way back to an
/// older build. A crash damages nothing either way: the migration commits with its version. What it writes must fit in
/// `lifecycle::ADDITIVE_ROOM`, so one that builds an index over the library's rows raises that.
#[derive(Clone, Copy)]
pub(crate) struct Migration {
    pub(crate) steps: &'static [Step],
    pub(crate) rebuilds_tables: bool,
    pub(crate) keeps_copy: bool,
}

/// This build's schema with `more` migrations after its own: the layout a later build makes, for a test of a migration.
#[cfg(test)]
pub(crate) fn schema_and(more: &[Migration]) -> SchemaSet<'static> {
    let all: Vec<Migration> = MIGRATIONS.iter().chain(more).copied().collect();
    SchemaSet { baseline: BASELINE, migrations: Box::leak(all.into_boxed_slice()) }
}

/// A baseline and the migrations after it: the layout a catalog has at each version. The build's own is `SCHEMA`.
#[derive(Clone, Copy)]
pub(crate) struct SchemaSet<'a> {
    pub(crate) baseline: &'a str,
    pub(crate) migrations: &'a [Migration],
}

/// The layout a new catalog is made with, at [`BASELINE_SCHEMA`]: every object, and the seeds of `meta`.
pub(crate) const BASELINE: &str = include_str!("baseline.sql");

/// This build's schema: [`BASELINE`] and [`MIGRATIONS`].
pub(crate) const SCHEMA: SchemaSet<'static> = SchemaSet { baseline: BASELINE, migrations: MIGRATIONS };

/// The migrations after the baseline, in order: `MIGRATIONS[i]` takes version `BASELINE_SCHEMA + i` to the next. Each
/// one's SQL is a file of `migrations/`, named for the version it makes.
pub(crate) const MIGRATIONS: &[Migration] = &[
    // 2: the placeholders pass's marks (D-6), a new table.
    additive(&[Step::Sql(include_str!("migrations/v2_placeholder_marks.sql"))]),
    // 3: the objects a walk set aside (FAST_FIRST_IMPORT_PLAN step 1), a new table.
    additive(&[Step::Sql(include_str!("migrations/v3_deferred_ddl.sql"))]),
    // 4: the link triggers with no sort and the unparking ones guarded (FAST_FIRST_IMPORT_PLAN step T), triggers only.
    additive(&[Step::Sql(include_str!("migrations/v4_link_triggers_unsorted.sql"))]),
    // 5: the lane totals' counts (`root_sets`, counted after the catalog opens: see 6), the unreadable marks of the passes
    // (new columns, NULL in every row, so no row is written), and the paused disks (LANE_TOTALS_PLAN).
    additive(&[Step::Sql(include_str!("migrations/v5_scope_counts.sql"))]),
    // 6: the gate that lets the Upgrade count the lane totals while the catalog is in use (STARTUP_PLAN 2.1): a `meta` key,
    // two views, and version 5's ten triggers made again. The counts are emptied, to be made again (derived rows).
    additive(&[Step::Sql(include_str!("migrations/v6_root_sets_gate.sql"))]),
    // 7: each folder's library root, stored (`folder_roots`, a view before: one row of two ids a folder, with the triggers
    // that keep it), and the trigger of a new link split, so a file's first link costs an import two reads by key.
    additive(&[Step::Sql(include_str!("migrations/v7_folder_roots.sql"))]),
];

/// A migration that rewrites no row of the user's: no table rebuilt, and no copy of the catalog kept.
const fn additive(steps: &'static [Step]) -> Migration {
    Migration { steps, rebuilds_tables: false, keeps_copy: false }
}

/// What a caller watches while a catalog is brought to a version: the one its steps are reported to, which can stop it
/// between two migrations. The fault points come through this same parameter, so the signature of [`bring_to`] changes once.
pub(crate) struct Hooks<'a> {
    pub(crate) watch: &'a dyn PrepareWatch,
}

impl Hooks<'static> {
    /// Watches nothing.
    pub(crate) fn none() -> Self {
        Hooks { watch: &UNWATCHED }
    }
}

impl<'a> Hooks<'a> {
    /// Reports to `watch`, and stops when it says so.
    pub(crate) fn watched(watch: &'a dyn PrepareWatch) -> Self {
        Hooks { watch }
    }
}

/// The `application_id` header field of a catalog file (`PGCT`). Set when the file is made, and checked with its
/// schema, so a SQLite file that merely has the same tables is not taken for a catalog.
pub(crate) const APPLICATION_ID: i64 = 0x5047_4354;

/// The rows that creation seeds and that a catalog must have the keys of: `meta`'s. Their values differ per catalog
/// (its id, the marks it was made with), so only the keys are compared.
const SEEDS: &[(&str, &str)] = &[("meta", "key")];

/// Every connection's settings, run by [`apply_settings`]. The busy timeout is not in this batch: [`apply_settings`]
/// sets it first (`pg_dbfile::BUSY_TIMEOUT`), so a statement that finds the catalog locked by another connection (the
/// background job's writer, a scan) waits up to that for it, including the journal-mode switch, instead of failing at
/// once with "database is locked".
/// The two sizes are not in this batch either: [`apply_settings`] sets them from their constants, the page cache
/// ([`DEFAULT_CACHE`], 8 MiB: the writers' and the thumbs', whose writes touch a batch's rows and their index pages, and
/// keep no more; a role with another size sets its own after, [`crate::role::Role::cache_size`]) and the WAL file's
/// ([`WAL_KEPT`]).
/// `synchronous = NORMAL`: a commit is not synced, so a power loss can drop the last commits. The changes that a rerun
/// can't remake are the exception: their transactions are durable (`transaction::durable_transaction`, FULL for their
/// commit), and everything else (derived data) is remade.
/// No automatic checkpoint (`pg_dbfile::set_wal_autocheckpoint` with 0, in [`apply_settings`]): a commit never runs a
/// checkpoint, so no writer's commit pays for one. The thread that wrote the WAL runs a PASSIVE checkpoint at the end of
/// its work (`Catalog::checkpoint_passive`, recorded as `catalog.checkpoint`); the frames the commits leave between those
/// checkpoints are the gauge `catalog.wal_ckpt_lag_frames` (`core::register_wal_gauge`). Not `PRAGMA
/// wal_autocheckpoint = 0`: that pragma is a WAL callback too, and would remove the hook that counts those frames.
/// `temp_store = FILE`: SQLite's temporary data (sorters, temp tables such as the scan's seen set) lives on disk, never
/// in RAM, so no temp structure grows the process (BOUNDED_MEMORY_PLAN D2). The compile-time default is the fork's to
/// set (`SQLITE_TEMP_STORE=0`); this pragma makes every catalog connection take it regardless of that default.
pub(crate) const SETTINGS: &str = "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;
     PRAGMA temp_store = FILE;";

/// Points the temporary files of `conn` (`temp_store = FILE`, see [`SETTINGS`]) at `folder`: a claim in the catalog's
/// scratch root (D21, `Owner::Sqlite`), on the catalog's volume rather than the system's temporary folder. SQLite keeps this
/// setting for the whole process (the pragma sets the global `sqlite3_temp_directory`), not for one connection, so a
/// folder set here must stay claimed for the life of the process (`open::claim_temp`). A path with no UTF-8 form is an error.
pub(crate) fn set_temp_directory(conn: &Connection, folder: &Path) -> rusqlite::Result<()> {
    let text = folder.to_str().ok_or_else(|| rusqlite::Error::InvalidPath(folder.to_path_buf()))?;
    conn.pragma_update(None, "temp_store_directory", text)
}

/// The bytes the WAL file keeps after a reset (`journal_size_limit`): it is truncated to at most this, instead of keeping
/// its largest size for the life of the process (BOUNDED_MEMORY_PLAN D18).
const WAL_KEPT: i64 = 64 * i64::MIB;

/// Give `conn` the busy timeout (`pg_dbfile::BUSY_TIMEOUT`), run [`SETTINGS`] on it, set its page cache and the WAL's
/// size, and turn the file's automatic checkpoint off.
pub(crate) fn apply_settings(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(pg_dbfile::BUSY_TIMEOUT)?;
    conn.execute_batch(SETTINGS)?;
    pg_dbfile::set_cache_size(conn, DEFAULT_CACHE)?;
    conn.pragma_update(None, "journal_size_limit", WAL_KEPT)?;
    pg_dbfile::set_wal_autocheckpoint(conn, 0);
    Ok(())
}

/// The version this build's catalogs are at: the baseline, then each migration.
pub(crate) fn current_version() -> Result<i64> {
    version_in(&SCHEMA)
}

/// The version the schema `set` brings a catalog to: the baseline, then each of its migrations.
pub(crate) fn version_in(set: &SchemaSet<'_>) -> Result<i64> {
    let migrations = i64::try_from(set.migrations.len()).map_err(|e| Error::step("too many migrations", e))?;
    Ok(BASELINE_SCHEMA + migrations)
}

/// The version of the database at `conn`, or `None` when the file is not a database (SQLite can't read its header).
pub(crate) fn version_of(conn: &Connection) -> Result<Option<i64>> {
    match pg_dbfile::user_version(conn) {
        Ok(version) => Ok(Some(version)),
        Err(e) if Damage::of(&e) == Some(Damage::NotADatabase) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Bring the database at `conn` up to `target`, each step in its own write transaction. A new database (version 0)
/// gets `baseline`, with its `path_rules` row for `rules`, the `application_id` and [`BASELINE_SCHEMA`]; a database at
/// version `v` gets `migrations[v - BASELINE_SCHEMA]`, which takes it to `v + 1`: its steps in order (a `Rust` step with
/// [`Source::Main`]), with the version, in one transaction. Each migration reads the version inside its transaction, so
/// one another connection already made is not made again. A database at or past `target` is left alone; a failed step
/// rolls back its migration and leaves the database at the last good version.
pub(crate) fn bring_to(
    conn: &Connection,
    set: &SchemaSet<'_>,
    rules: PathRules,
    target: i64,
    hooks: &Hooks<'_>,
) -> Result<()> {
    // The schema's name index is on a registered function (`links_mn`, the rules' name key): the baseline's creation and a
    // migration's writes of the links need it on the connection, whoever opened it.
    register(conn, rules)?;
    // A catalog this call makes is new, not migrated: its migrations are part of its making, and report no progress.
    let mut made_here = false;
    loop {
        // The version is read outside the transaction first, so a migration that needs foreign keys off has them off
        // before its transaction begins: the pragma does nothing inside one. It is read again inside it, and when it has
        // moved (another connection migrated meanwhile) this round starts over.
        let advisory = version_of(conn)?.unwrap_or(0);
        // Between two migrations, each whole with its version: the next start goes on from the one after.
        if advisory > 0 && advisory < target && !made_here {
            go_on(hooks.watch)?;
        }
        let _foreign_keys_off =
            (advisory < target && rebuilds_tables(set, advisory)).then(|| ForeignKeysOff::new(conn)).transpose()?;
        let tx = write_transaction(conn)?;
        let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version >= target {
            return Ok(());
        }
        if version != advisory {
            drop(tx);
            continue;
        }
        if version == 0 {
            tx.execute_batch(set.baseline).map_err(|e| Error::step("creating the catalog", e))?;
            let made = tx
                .execute("INSERT INTO meta(key, value) VALUES ('path_rules', ?1)", [crate::types::rules_name(rules)])?;
            crate::error::expect_one(made)?;
            // The keys this build makes are the ones the mark names (the baseline holds no keys, so none is stored yet).
            let made = tx.execute(
                "INSERT INTO meta(key, value) VALUES ('key_version', ?1)",
                [crate::types::key_version_text()],
            )?;
            crate::error::expect_one(made)?;
            tx.pragma_update(None, "application_id", APPLICATION_ID)?;
            tx.pragma_update(None, "user_version", BASELINE_SCHEMA)?;
            // A file made without incremental auto-vacuum is compacted by a VACUUM that the next start runs (`vacuum_owed`):
            // its creator sets the pragma before the schema, and SQLite ignores it once a page exists.
            let mode: i64 = tx.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?;
            if mode != AUTO_VACUUM_INCREMENTAL {
                tx.execute_batch("UPDATE meta SET value = 1 WHERE key = 'vacuum_owed'")?;
            }
            made_here = true;
        } else {
            let index = usize::try_from(version - BASELINE_SCHEMA).map_err(|e| {
                Error::step(format!("schema version {version}, older than the baseline {BASELINE_SCHEMA}"), e)
            })?;
            let migration = set
                .migrations
                .get(index)
                .ok_or_else(|| Error::Invalid(format!("schema version {version}: no migration takes it on")))?;
            if migration.rebuilds_tables {
                require_foreign_keys_off(&tx)?;
            }
            let context = || format!("migration to schema version {}", version + 1);
            for (step_index, step) in migration.steps.iter().enumerate() {
                if !made_here {
                    hooks.watch.phase(PreparePhase::Migrate {
                        from: version,
                        to: version + 1,
                        step: step_index,
                        steps: migration.steps.len(),
                    });
                }
                match *step {
                    Step::Sql(sql) => tx.execute_batch(sql).map_err(|e| Error::step(context(), e))?,
                    Step::Rust(convert) => convert(&tx, Source::Main, rules).map_err(|e| Error::step(context(), e))?,
                }
            }
            tx.pragma_update(None, "user_version", version + 1)?;
        }
        name_the_build(&tx)?;
        tx.commit()?;
    }
}

/// Foreign keys off and `legacy_alter_table` on, for a migration that needs them ([`Migration::rebuilds_tables`]). The
/// connection's own values are read first and put back when the guard drops, whether the migration committed or not, so a
/// later migration on the connection runs as it would have. `legacy_alter_table` on keeps a rename from re-resolving the
/// views and triggers of the other tables, which name a table that is missing between the drop and the rename.
struct ForeignKeysOff<'c> {
    conn: &'c Connection,
    foreign_keys: bool,
    legacy_alter_table: bool,
}

impl<'c> ForeignKeysOff<'c> {
    fn new(conn: &'c Connection) -> Result<Self> {
        let guard = Self {
            conn,
            foreign_keys: conn.query_row("PRAGMA foreign_keys", [], |r| r.get::<_, i64>(0))? != 0,
            legacy_alter_table: conn.query_row("PRAGMA legacy_alter_table", [], |r| r.get::<_, i64>(0))? != 0,
        };
        conn.pragma_update(None, "foreign_keys", false)?;
        conn.pragma_update(None, "legacy_alter_table", true)?;
        Ok(guard)
    }
}

impl Drop for ForeignKeysOff<'_> {
    fn drop(&mut self) {
        if let Err(e) = self.conn.pragma_update(None, "legacy_alter_table", self.legacy_alter_table) {
            tracing::warn!(error = %e, "putting back the connection's legacy_alter_table failed");
        }
        if let Err(e) = self.conn.pragma_update(None, "foreign_keys", self.foreign_keys) {
            tracing::warn!(error = %e, "putting back the connection's foreign_keys failed");
        }
    }
}

/// Whether the migration that takes `version` on drops tables that have dependants ([`Migration::rebuilds_tables`]). A
/// version before the baseline has none.
fn rebuilds_tables(set: &SchemaSet<'_>, version: i64) -> bool {
    usize::try_from(version - BASELINE_SCHEMA)
        .ok()
        .and_then(|index| set.migrations.get(index))
        .is_some_and(|migration| migration.rebuilds_tables)
}

/// Whether one of the migrations that take `version` to the schema `set` makes keeps a copy of the catalog first
/// ([`Migration::keeps_copy`]).
pub(crate) fn keeps_copy(set: &SchemaSet<'_>, version: i64) -> bool {
    let made = usize::try_from(version - BASELINE_SCHEMA).unwrap_or(0);
    set.migrations.iter().skip(made).any(|migration| migration.keeps_copy)
}

/// Names this build in the catalog as the one that last changed it (`meta.written_by`), so a later refusal can say which
/// build to open it with. Each change writes it in its own transaction: a stop between the two would leave the name of
/// the build before.
pub(crate) fn name_the_build(conn: &Connection) -> rusqlite::Result<()> {
    let named = conn.execute("UPDATE meta SET value = ?1 WHERE key = 'written_by'", [env!("CARGO_PKG_VERSION")])?;
    crate::error::expect_one(named)
}

/// Refuse a migration that needs foreign keys off when they are on (the guard did not take): nothing is changed.
fn require_foreign_keys_off(tx: &Transaction<'_>) -> Result<()> {
    let on: i64 = tx.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?;
    if on != 0 {
        return Err(crate::error::Error::ForeignKeysOn);
    }
    Ok(())
}

/// [`expected_for`] for the given schema, made on an empty database: the `Sql` steps make the layout, and the `Rust` steps
/// find no rows to convert.
pub(crate) fn expected_for(set: &SchemaSet<'_>, version: i64) -> Result<Schema> {
    let conn = Connection::open_in_memory()?;
    prepare_like_a_catalog(&conn)?;
    bring_to(&conn, set, pg_platform::native::PATH_RULES, version, &Hooks::none())?;
    Ok(Schema::read(&conn, SEEDS)?)
}

/// The [`expected_for`] schema of the current version, built once per process (every connection's `Catalog::open` checks
/// its file against it).
pub(crate) fn current_expected() -> Result<&'static Schema> {
    Ok(CURRENT.schema()?)
}

/// The pragmas `prepare` gives an empty file before its schema is made: incremental auto-vacuum (a page-1 setting, so
/// before the first table), then the connection's settings. The expected layouts are made the same way, so they describe
/// a catalog as this build makes one.
fn prepare_like_a_catalog(conn: &Connection) -> rusqlite::Result<()> {
    conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
    apply_settings(conn)
}

/// This build's layout at its current version, as `pg_dbfile::Expected` makes it.
fn current_layout(conn: &Connection) -> rusqlite::Result<()> {
    prepare_like_a_catalog(conn)?;
    let version = current_version().map_err(|e| rusqlite::Error::UserFunctionError(Box::new(e)))?;
    bring_to(conn, &SCHEMA, pg_platform::native::PATH_RULES, version, &Hooks::none())
        .map_err(|e| rusqlite::Error::UserFunctionError(Box::new(e)))
}

/// The current schema, made once per process.
static CURRENT: Expected = Expected::new(current_layout, SEEDS);

/// How a file differs from this build's catalog ([`mismatch`]). Its text is its `Display`: the one wording of each condition
/// (the owner's application id is `pg_dbfile`'s).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Mismatch {
    /// Not a database at all.
    NotADatabase,
    /// Its layout differs from the expected one: the first difference (`pg_dbfile`'s).
    Layout(pg_dbfile::Difference),
    /// Its application id is not this build's catalog's (another program's, or none).
    Foreign(pg_dbfile::Found),
}

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Mismatch::NotADatabase => f.write_str("not a catalog"),
            Mismatch::Layout(difference) => std::fmt::Display::fmt(difference, f),
            Mismatch::Foreign(found) => std::fmt::Display::fmt(found, f),
        }
    }
}

/// Why the file at `conn` is not this build's catalog, given `want` (its [`expected_for`] schema): `None` when it is. It
/// reads only. A file that is not a database is not a catalog, and neither is one whose application id is not the
/// catalog's, once it has objects (`pg_dbfile::judge_conn`: a new file has none, and no id yet). An object a walk set
/// aside (`deferred_ddl`) and the file lacks is not expected of it: it is owed, not drift (`crate::deferred`).
///
/// What is owed and what the file holds are read at one moment, in one transaction (the caller's, when it has one open):
/// a walk drops and makes its indexes on another connection, and read apart an index made in between would be neither
/// expected nor absent, a healthy catalog taken for a drifted one.
pub(crate) fn mismatch(conn: &Connection, want: &Schema) -> Result<Option<Mismatch>> {
    // Reads only, so it ends by its drop, which rolls back.
    let _snapshot = if conn.is_autocommit() { Some(conn.unchecked_transaction()?) } else { None };
    let set_aside = crate::deferred_ddl::missing(conn)?;
    let without;
    let want = if set_aside.is_empty() {
        want
    } else {
        without = want.without(set_aside.iter().map(|(kind, name)| (kind.as_str(), name.as_str())));
        &without
    };
    Ok(match pg_dbfile::judge_conn(conn, SEEDS, want, APPLICATION_ID) {
        Ok(pg_dbfile::Found::New | pg_dbfile::Found::Usable) => None,
        Ok(pg_dbfile::Found::Differs(difference)) => Some(Mismatch::Layout(difference)),
        Ok(found @ pg_dbfile::Found::Foreign { .. }) => Some(Mismatch::Foreign(found)),
        Err(e) if Damage::of(&e) == Some(Damage::NotADatabase) => Some(Mismatch::NotADatabase),
        Err(e) => return Err(e.into()),
    })
}

/// What every connection of a catalog has besides its settings: the SQL functions the queries call (the name key is the
/// catalog's `rules`'), and `rarray`, which binds a list of ids as one parameter (the pairing pass's writes,
/// `PairsWriter`).
pub(crate) fn register(conn: &Connection, rules: PathRules) -> Result<()> {
    pg_query::register_functions(conn, rules)?;
    rusqlite::vtab::array::load_module(conn)?;
    // The scan's writer and the import's statements are prepared once and reused across batches (`prepare_cached`), so
    // the cache holds all of them with room to spare (rusqlite's default is 16).
    conn.set_prepared_statement_cache_capacity(STATEMENT_CACHE);
    Ok(())
}

/// The prepared statements a connection keeps for reuse (`prepare_cached`).
const STATEMENT_CACHE: usize = 64;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browse::fixtures::library;
    use crate::browse::fixtures::under_both_rules;
    use crate::test_support::changed_since;
    use pg_dbfile::Difference;
    use pg_model::ids::{FileId, LinkId};
    use pg_model::rating::Rating;
    use pg_model::rules::PathRules;
    use pg_model::turns::Turns;
    use pg_model::verdict::Verdict;

    fn version(conn: &Connection) -> i64 {
        pg_dbfile::user_version(conn).unwrap()
    }

    /// A rebuild copies every table of the current schema but the transient and the derived ones, so a table a migration
    /// adds has to be listed in `CARRIED`, `NOT_CARRIED` or `TRANSIENT`, and in one only (or the rebuild would leave its rows
    /// behind without a word).
    #[test]
    fn carried_is_every_table_of_the_current_schema() {
        let conn = Connection::open_in_memory().unwrap();
        bring_to(&conn, &SCHEMA, pg_platform::native::PATH_RULES, current_version().unwrap(), &Hooks::none()).unwrap();
        let mut tables: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite%' ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let (carried, transient, derived) =
            (crate::rebuild::CARRIED, crate::rebuild::TRANSIENT, crate::rebuild::NOT_CARRIED);
        let disjoint = |a: &[&str], b: &[&str]| a.iter().all(|t| !b.contains(t));
        assert!(
            disjoint(carried, transient) && disjoint(carried, derived) && disjoint(transient, derived),
            "the classes are disjoint"
        );
        let mut all: Vec<String> = carried.iter().chain(transient).chain(derived).map(|t| t.to_string()).collect();
        all.sort();
        tables.sort();
        assert_eq!(all, tables);
    }

    /// Every trigger of the current schema, with the test that covers it (`module::name`; an `under_both_rules!` test is
    /// named by its base name). [`every_trigger_names_the_test_that_covers_it`] fails on a trigger this list does not
    /// name, and on a name the schema does not have.
    const TRIGGER_TESTS: &[(&str, &str)] = &[
        ("files_pending_changed", "core::pending_follows_what_the_analysis_was_made_from"),
        ("files_source_changed", "writers::a_size_change_alone_moves_the_file_in_the_thumbnail_source"),
        ("analysis_changed", "core::pending_follows_what_the_analysis_was_made_from"),
        ("analysis_removed", "writers::borders_stamp_the_file_as_changed_and_not_its_thumbnails"),
        ("ratings_stamp_insert", "schema::each_user_visible_change_names_its_file"),
        ("ratings_stamp_update", "schema::each_stamp_trigger_names_its_file_on_delete_and_update"),
        ("ratings_stamp_delete", "schema::each_stamp_trigger_names_its_file_on_delete_and_update"),
        ("border_marks_stamp_insert", "schema::each_user_visible_change_names_its_file"),
        ("border_marks_stamp_delete", "schema::each_stamp_trigger_names_its_file_on_delete_and_update"),
        ("verdicts_stamp_insert", "schema::each_user_visible_change_names_its_file"),
        ("verdicts_stamp_update", "schema::each_stamp_trigger_names_its_file_on_delete_and_update"),
        ("verdicts_stamp_delete", "schema::each_stamp_trigger_names_its_file_on_delete_and_update"),
        ("fixes_stamp_insert", "schema::each_user_visible_change_names_its_file"),
        ("fixes_stamp_delete", "schema::each_stamp_trigger_names_its_file_on_delete_and_update"),
        ("counts_files_inserted", "counts::the_counts_follow_every_kind_of_write"),
        ("folders_directory_deleted", "tree::a_directory_goes_with_its_last_folder"),
        ("folders_directory_moved", "tree::a_directory_goes_when_its_last_folder_names_another"),
        ("counts_files_updated", "counts::the_counts_follow_every_kind_of_write"),
        ("counts_files_deleted", "counts::a_file_delete_takes_its_analysis_and_writes_once"),
        ("counts_analysis_inserted", "counts::the_counts_follow_every_kind_of_write"),
        ("counts_analysis_replaced", "counts::an_upsert_of_a_failure_and_a_replace_of_an_analysis_count_once"),
        ("counts_analysis_updated", "counts::the_counts_follow_every_kind_of_write"),
        ("counts_analysis_deleted", "counts::a_file_delete_takes_its_analysis_and_writes_once"),
        ("counts_analysis_missing", "counts::the_counts_follow_every_kind_of_write"),
        ("counts_writes_inserted", "counts::the_counts_follow_every_kind_of_write"),
        ("counts_writes_updated", "counts::the_counts_follow_every_kind_of_write"),
        ("counts_writes_deleted", "counts::the_counts_follow_every_kind_of_write"),
        ("counts_retry_inserted", "counts::the_counts_follow_every_kind_of_write"),
        ("counts_retry_updated", "counts::the_counts_follow_every_kind_of_write"),
        ("counts_retry_deleted", "counts::the_counts_follow_every_kind_of_write"),
        ("file_writes_stamp_insert", "schema::each_user_visible_change_names_its_file"),
        ("file_writes_stamp_update", "schema::each_stamp_trigger_names_its_file_on_delete_and_update"),
        ("file_writes_stamp_delete", "schema::each_stamp_trigger_names_its_file_on_delete_and_update"),
        ("placeholders_stamp_insert", "schema::a_placeholder_stamps_its_file_as_changed_and_not_its_thumbnails"),
        ("placeholders_stamp_update", "schema::a_placeholder_stamps_its_file_as_changed_and_not_its_thumbnails"),
        ("placeholders_stamp_delete", "schema::a_placeholder_stamps_its_file_as_changed_and_not_its_thumbnails"),
        ("analysis_cut_stamp", "writers::borders_stamp_the_file_as_changed_and_not_its_thumbnails"),
        ("analysis_removed_stamp", "writers::borders_stamp_the_file_as_changed_and_not_its_thumbnails"),
        ("border_sides_stamp_insert", "writers::borders_stamp_the_file_as_changed_and_not_its_thumbnails"),
        ("border_sides_stamp_delete", "writers::borders_stamp_the_file_as_changed_and_not_its_thumbnails"),
        ("notices_uid", "inbox::events_past_the_bound_go_oldest_first_and_never_the_one_just_posted"),
        ("file_failures_stamp", "ledger::a_ledger_is_one_entry_new_again_with_a_new_failure"),
        ("file_failures_stale", "ledger::a_failure_is_one_row_for_the_file_as_it_failed"),
        ("file_failures_hidden", "ledger::the_hidden_trigger_fires_only_when_pending_or_missing_changes"),
        ("analysis_import", "ledger::a_failed_analysis_that_leaves_its_file_pending_is_hidden"),
        (
            "analysis_import_rewritten",
            "ledger::a_turn_written_back_moves_the_import_rows_rotation_and_keeps_its_serial",
        ),
        ("analysis_import_removed", "ledger::the_imports_ledger_mirrors_its_failed_analyses"),
        ("folder_failures_stamp", "roots::a_new_folder_failure_is_stamped_past_the_older_ones"),
        ("analysis_pairing_added", "writers::the_pairing_epoch_moves_with_what_the_pairs_are_made_from"),
        ("analysis_pairing_removed", "writers::the_pairing_epoch_moves_with_what_the_pairs_are_made_from"),
        ("analysis_pairing_changed", "writers::the_pairing_epoch_moves_with_what_the_pairs_are_made_from"),
        ("files_listing_changed", "schema::each_listed_column_stamps_its_file"),
        ("links_listing_changed", "schema::each_listed_column_stamps_its_file"),
        ("links_removed_log", "schema::a_removal_and_a_rename_are_logged"),
        ("links_file_inserted", "schema::the_unsorted_link_triggers_keep_the_sorted_ones_rules"),
        ("links_file_updated", "schema::the_unsorted_link_triggers_keep_the_sorted_ones_rules"),
        ("links_file_deleted", "schema::the_unsorted_link_triggers_keep_the_sorted_ones_rules"),
        ("analysis_listing_changed", "schema::each_listed_column_stamps_its_file"),
        ("files_pending_stamp", "schema::a_pending_change_stamps_its_file"),
        ("files_borders_stamp", "schema::a_borders_due_turning_on_stamps_its_file"),
        ("files_unpark_writes", "schema::a_move_or_missing_flip_unparks_the_queued_writes"),
        ("links_unpark_writes", "schema::a_move_or_missing_flip_unparks_the_queued_writes"),
        ("links_unpark_writes_new", "schema::a_move_or_missing_flip_unparks_the_queued_writes"),
        ("folders_present_insert", "schema::folders_count_their_present_files"),
        ("folders_present_move", "schema::folders_count_their_present_files"),
        ("folders_present_delete", "schema::folders_count_their_present_files"),
        ("hash_runs_analysis_insert_file", "schema::hash_runs_count_the_present_files_of_each_hash"),
        ("hash_runs_analysis_insert_pixel", "schema::hash_runs_count_the_present_files_of_each_hash"),
        ("hash_runs_analysis_replace_file", "schema::hash_runs_count_the_present_files_of_each_hash"),
        ("hash_runs_analysis_replace_pixel", "schema::hash_runs_count_the_present_files_of_each_hash"),
        ("hash_runs_analysis_deleted", "schema::hash_runs_count_the_present_files_of_each_hash"),
        ("hash_runs_analysis_moved_file", "schema::hash_runs_count_the_present_files_of_each_hash"),
        ("hash_runs_analysis_moved_pixel", "schema::hash_runs_count_the_present_files_of_each_hash"),
        ("hash_runs_file_deleted", "schema::hash_runs_count_the_present_files_of_each_hash"),
        ("hash_runs_file_missing", "schema::hash_runs_count_the_present_files_of_each_hash"),
        ("hash_runs_status_up", "schema::a_duplicate_run_crossing_one_stamps_its_present_files"),
        ("hash_runs_status_down", "schema::a_duplicate_run_crossing_one_stamps_its_present_files"),
        ("folder_roots_folder_added", "schema::folder_roots_is_the_walk_up_after_every_change"),
        ("folder_roots_folder_moved", "schema::folder_roots_is_the_walk_up_after_every_change"),
        ("folder_roots_root_added", "schema::folder_roots_is_the_walk_up_after_every_change"),
        ("folder_roots_root_removed", "schema::folder_roots_is_the_walk_up_after_every_change"),
        ("folder_roots_root_moved", "schema::folder_roots_is_the_walk_up_after_every_change"),
        ("scope_links_first", "cursors::root_sets_is_the_recount_after_every_write_of_a_random_sequence"),
        ("scope_links_inserted", "cursors::root_sets_is_the_recount_after_every_write_of_a_random_sequence"),
        ("scope_links_deleted", "cursors::root_sets_is_the_recount_after_every_write_of_a_random_sequence"),
        ("scope_links_moved", "cursors::root_sets_is_the_recount_after_every_write_of_a_random_sequence"),
        ("scope_files_before_change", "cursors::root_sets_is_the_recount_after_every_write_of_a_random_sequence"),
        ("scope_files_after_change", "cursors::root_sets_is_the_recount_after_every_write_of_a_random_sequence"),
        ("scope_files_deleted", "cursors::root_sets_is_the_recount_after_every_write_of_a_random_sequence"),
        ("scope_files_clear_marks", "cursors::a_marked_file_whose_content_changes_is_listed_again_in_the_same_run"),
        ("scope_thumbs_inserted", "cursors::root_sets_is_the_recount_after_every_write_of_a_random_sequence"),
        ("scope_thumbs_deleted", "cursors::root_sets_is_the_recount_after_every_write_of_a_random_sequence"),
        ("scope_thumbs_updated", "cursors::root_sets_is_the_recount_after_every_write_of_a_random_sequence"),
    ];

    /// The schema's triggers are exactly the ones [`TRIGGER_TESTS`] names: a trigger added without a row there fails here.
    #[test]
    fn every_trigger_names_the_test_that_covers_it() {
        let conn = Connection::open_in_memory().unwrap();
        bring_to(&conn, &SCHEMA, pg_platform::native::PATH_RULES, current_version().unwrap(), &Hooks::none()).unwrap();
        let mut live = triggers(&conn);
        let mut named: Vec<String> = TRIGGER_TESTS.iter().map(|(trigger, _)| trigger.to_string()).collect();
        live.sort();
        named.sort();
        assert_eq!(named, live, "TRIGGER_TESTS names each trigger of the schema, once");
    }

    /// A migration's steps for the tests of the machinery: SQL, a conversion that records its source, and a SQL step that
    /// fails.
    const EXTRA: &[Step] = &[Step::Sql("CREATE TABLE extra(x INTEGER);")];
    const CONVERT: &[Step] = &[Step::Rust(a_conversion), Step::Sql("CREATE TABLE converted(x INTEGER);")];
    const NOT_SQL: &[Step] = &[Step::Sql("INSERT INTO extra VALUES (8);"), Step::Sql("NOT SQL")];

    /// The conversion of [`CONVERT`]: it is given the database's own rows, as a migration is ([`Source::Main`]).
    fn a_conversion(tx: &Transaction<'_>, source: Source, _rules: PathRules) -> Result<()> {
        if source != Source::Main {
            return Err(Error::Invalid(format!("a conversion given {source:?}, not the database's rows")));
        }
        tx.execute_batch("INSERT INTO extra VALUES (0)")?;
        Ok(())
    }

    /// A migration that drops nothing with dependants.
    const fn plain(steps: &'static [Step]) -> Migration {
        additive(steps)
    }

    /// A migration that drops tables with dependants: it runs with foreign keys off ([`Migration::rebuilds_tables`]).
    const fn rebuilds(steps: &'static [Step]) -> Migration {
        Migration { steps, rebuilds_tables: true, keeps_copy: true }
    }

    fn count(conn: &Connection, table: &str) -> i64 {
        conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
    }

    fn migrations_apply_once_in_order_and_a_failed_one_rolls_back(rules: PathRules) {
        let conn = Connection::open_in_memory().unwrap();
        let none = SchemaSet { baseline: BASELINE, migrations: &[] };
        bring_to(&conn, &none, rules, BASELINE_SCHEMA, &Hooks::none()).unwrap();
        assert_eq!(version(&conn), BASELINE_SCHEMA);
        // A later build adds two migrations, the second a rebuild with a conversion: both run, in order, once.
        let later = [plain(EXTRA), rebuilds(CONVERT)];
        let set = SchemaSet { baseline: BASELINE, migrations: &later };
        bring_to(&conn, &set, rules, BASELINE_SCHEMA + 2, &Hooks::none()).unwrap();
        bring_to(&conn, &set, rules, BASELINE_SCHEMA + 2, &Hooks::none()).unwrap();
        assert_eq!(version(&conn), BASELINE_SCHEMA + 2);
        assert_eq!(count(&conn, "extra"), 1, "the conversion ran once");
        assert_eq!(count(&conn, "converted"), 0);
        // A failed migration leaves the catalog at the last good version, none of its steps made.
        let broken = [plain(EXTRA), rebuilds(CONVERT), plain(NOT_SQL)];
        let broken_set = SchemaSet { baseline: BASELINE, migrations: &broken };
        let fresh = Connection::open_in_memory().unwrap();
        assert!(bring_to(&fresh, &broken_set, rules, BASELINE_SCHEMA + 3, &Hooks::none()).is_err());
        assert_eq!(version(&fresh), BASELINE_SCHEMA + 2);
        assert_eq!(count(&fresh, "extra"), 1);
        assert_eq!(count(&fresh, "converted"), 0);
    }

    under_both_rules!(
        migrations_apply_once_in_order_and_a_failed_one_rolls_back,
        migrations_apply_once_in_order_and_a_failed_one_rolls_back_windows,
        migrations_apply_once_in_order_and_a_failed_one_rolls_back_posix
    );

    fn expected_schemas_follow_the_version(rules: PathRules) {
        let later = [plain(EXTRA)];
        let set = SchemaSet { baseline: BASELINE, migrations: &later };
        let at_one = expected_for(&set, BASELINE_SCHEMA).unwrap();
        let at_two = expected_for(&set, BASELINE_SCHEMA + 1).unwrap();
        assert!(matches!(at_one.difference(&at_two), Some(Difference::Missing { .. })));
        assert!(matches!(at_two.difference(&at_one), Some(Difference::Unexpected { .. })));
        assert!(expected_for(&set, 0).unwrap().is_empty());
        // A database at a version matches the expected schema of that version.
        let conn = Connection::open_in_memory().unwrap();
        bring_to(&conn, &set, rules, BASELINE_SCHEMA, &Hooks::none()).unwrap();
        assert_eq!(Schema::read(&conn, SEEDS).unwrap().difference(&at_one), None);
    }

    under_both_rules!(
        expected_schemas_follow_the_version,
        expected_schemas_follow_the_version_windows,
        expected_schemas_follow_the_version_posix
    );

    /// The baseline makes the schema this build expects at its version, and that schema is the one a file is checked
    /// against: a fresh catalog has no difference from it.
    #[test]
    fn a_fresh_catalog_is_the_expected_schema() {
        let conn = Connection::open_in_memory().unwrap();
        bring_to(&conn, &SCHEMA, pg_platform::native::PATH_RULES, current_version().unwrap(), &Hooks::none()).unwrap();
        assert_eq!(version(&conn), current_version().unwrap());
        assert_eq!(Schema::read(&conn, SEEDS).unwrap().difference(current_expected().unwrap()), None);
    }

    /// The rows every fixture of these tests hangs its files from: one volume, `mfolders` row, folder (its volume's root,
    /// id 1) and scan, all id 1.
    const ONE_FOLDER: &str = "INSERT INTO volumes(id, serial) VALUES (1, 1);
         INSERT INTO mfolders(id, key) VALUES (1, x'01');
         INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid)
             VALUES (1, NULL, x'', x'', 1, x'', x'01', 1);
         INSERT INTO scans(id, folder_id, started) VALUES (1, 1, 0);";

    /// A fresh catalog with two files (ids 1 and 2) in one folder, for the tests of the layout's own rules.
    fn fresh_with_two_files() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        bring_to(&conn, &SCHEMA, pg_platform::native::PATH_RULES, current_version().unwrap(), &Hooks::none()).unwrap();
        conn.execute_batch(&format!(
            "{ONE_FOLDER}
             INSERT INTO files(id, volume, file_ref, kind, size, mtime, missing, pending, seq, changed, content_gen)
                 VALUES (1, 1, 1, 0, 1, 1, 0, 1, 0, 0, 1), (2, 1, 2, 0, 1, 1, 0, 1, 0, 0, 1);
             INSERT INTO links(id, file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                 VALUES (1, 1, 1, 1, x'61', 0, 1, 1, 0, 0), (2, 2, 1, 1, x'62', 0, 1, 1, 0, 0);"
        ))
        .unwrap();
        conn
    }

    /// `files`, `folders` and `roots` are AUTOINCREMENT: a deleted row's id is never given to a later one, so the next id
    /// is one past the highest ever made, not one past the highest kept.
    #[test]
    fn a_deleted_row_id_is_never_reissued() {
        let conn = fresh_with_two_files();
        conn.execute_batch("DELETE FROM files WHERE id = 2").unwrap();
        conn.execute_batch(
            "INSERT INTO files(volume, file_ref, kind, size, mtime, missing, pending, seq, changed, content_gen)
                 VALUES (1, 3, 0, 1, 1, 0, 1, 0, 0, 1)",
        )
        .unwrap();
        let file: i64 = conn.query_row("SELECT max(id) FROM files", [], |r| r.get(0)).unwrap();
        assert_eq!(file, 3, "file 2 is not reissued");
        conn.execute_batch(
            "INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
             VALUES (3, 1, 1, x'63', 0, 1, 1, 0, 0)",
        )
        .unwrap();
        let link: i64 = conn.query_row("SELECT max(id) FROM links", [], |r| r.get(0)).unwrap();
        assert_eq!(link, 3, "link 2 (gone with its file) is not reissued");

        conn.execute_batch(
            "INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid) VALUES
                 (2, 1, x'02', x'02', 1, x'02', x'02', 1), (3, 1, x'03', x'03', 1, x'03', x'03', 1),
                 (4, 1, x'04', x'04', 1, x'04', x'04', 1);",
        )
        .unwrap();
        conn.execute_batch("INSERT INTO roots(folder_id, added) VALUES (2, 0), (3, 0)").unwrap();
        conn.execute_batch("DELETE FROM roots WHERE id = 2").unwrap();
        conn.execute_batch("INSERT INTO roots(folder_id, added) VALUES (4, 0)").unwrap();
        let root: i64 = conn.query_row("SELECT max(id) FROM roots", [], |r| r.get(0)).unwrap();
        assert_eq!(root, 3, "root 2 is not reissued");

        conn.execute_batch("INSERT INTO folders(parent_id, name, name_key, volume, path, path_key, mid) VALUES (1, x'05', x'05', 1, x'05', x'05', 1)").unwrap();
        conn.execute_batch("DELETE FROM folders WHERE id = 5").unwrap();
        conn.execute_batch("INSERT INTO folders(parent_id, name, name_key, volume, path, path_key, mid) VALUES (1, x'06', x'06', 1, x'06', x'06', 1)").unwrap();
        let folder: i64 = conn.query_row("SELECT max(id) FROM folders", [], |r| r.get(0)).unwrap();
        assert_eq!(folder, 6, "folder 5 is not reissued");
    }

    /// `hashes_owed` is a queue of analyses: its row goes with its analysis, whether the analysis is deleted or its file is.
    #[test]
    fn a_queued_hash_goes_with_its_analysis() {
        let conn = fresh_with_two_files();
        for file in [1, 2] {
            assert_eq!(
                conn.execute(
                    "INSERT INTO analysis(file_id, version, size, mtime, rotation, kind, analyzed, content_gen)
                         VALUES (?1, 1, 1, 1, 0, 0, 0, 1)",
                    [file],
                )
                .unwrap(),
                1
            );
            assert_eq!(conn.execute("INSERT INTO hashes_owed(file_id) VALUES (?1)", [file]).unwrap(), 1);
        }
        conn.execute_batch("DELETE FROM analysis WHERE file_id = 1").unwrap();
        assert_eq!(count(&conn, "hashes_owed"), 1, "the other file's row stays");
        conn.execute_batch("DELETE FROM files WHERE id = 2").unwrap();
        assert_eq!(count(&conn, "hashes_owed"), 0, "the file's analysis, and its row, went with the file");
    }

    /// `present_pdq_pairs` lists the pairs of files that are both present: a pair with a missing file is left out.
    #[test]
    fn a_pair_with_a_missing_file_is_not_present() {
        let conn = fresh_with_two_files();
        conn.execute_batch("INSERT INTO pdq_pairs(a, b, distance) VALUES (1, 2, 5)").unwrap();
        assert_eq!(count(&conn, "present_pdq_pairs"), 1);
        conn.execute_batch("UPDATE links SET missing = 1 WHERE file_id = 2").unwrap();
        assert_eq!(count(&conn, "present_pdq_pairs"), 0);
    }

    /// A file whose link moves to another folder (`links_unpark_writes`), or that goes missing (`files_unpark_writes`),
    /// unparks its queued writes (write-back follow-up B): their `parked_folder` is cleared, and the writes stay queued. A
    /// change to neither the folder nor the presence leaves them parked.
    #[test]
    fn a_move_or_missing_flip_unparks_the_queued_writes() {
        let conn = fresh_with_two_files();
        conn.execute_batch(
            "INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid)
             VALUES (2, 1, x'02', x'02', 1, x'02', x'02', 1)",
        )
        .unwrap();
        conn.execute_batch(
            "INSERT INTO file_writes(file_id, kind, value, queued, parked_folder) VALUES
                 (1, 'rating', 3, 0, 1), (1, 'rotation', 1, 0, 1), (2, 'rating', 4, 0, 1)",
        )
        .unwrap();
        let parked = |file: i64| -> i64 {
            conn.query_row(
                "SELECT count(*) FROM file_writes WHERE file_id = ?1 AND parked_folder IS NOT NULL",
                [file],
                |r| r.get(0),
            )
            .unwrap()
        };
        conn.execute_batch("UPDATE links SET size = 2 WHERE file_id = 1").unwrap();
        assert_eq!(parked(1), 2, "a size change moves neither the folder nor the presence");
        conn.execute_batch("UPDATE links SET folder_id = 2 WHERE file_id = 1").unwrap();
        assert_eq!(parked(1), 0, "a move unparks the file's writes");
        assert_eq!(parked(2), 1, "another file's write stays parked");
        conn.execute_batch("UPDATE file_writes SET parked_folder = 1 WHERE file_id = 2").unwrap();
        conn.execute_batch("UPDATE links SET missing = 1 WHERE file_id = 2").unwrap();
        assert_eq!(parked(2), 0, "a missing flip unparks the file's writes");
        conn.execute_batch("UPDATE file_writes SET parked_folder = 1 WHERE file_id = 1").unwrap();
        conn.execute_batch(
            "INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
             VALUES (1, 1, 1, x'7a', 0, 2, 1, 0, 0)",
        )
        .unwrap();
        assert_eq!(parked(1), 0, "a new link of the file unparks its writes");
        assert_eq!(count(&conn, "file_writes"), 3, "unparking keeps every write queued");
    }

    /// A file's `missing`, `size` and `mtime` are its links' (`links_file_*`): it is missing when none of its links is
    /// present, and its size and mtime are those of its present link with the greatest (mtime, size), whatever order the
    /// links were written in. A file with no present link keeps the values it had; a link's delete counts as its going.
    #[test]
    fn a_file_takes_its_values_from_its_present_links() {
        let conn = fresh_with_two_files();
        let file = || -> (i64, i64, i64) {
            conn.query_row("SELECT missing, size, mtime FROM files WHERE id = 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap()
        };
        let link = |id: i64, size: i64, mtime: i64, missing: i64| {
            assert_eq!(
                conn.execute(
                    "INSERT INTO links(id, file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                     VALUES (?1, 1, 1, 1, CAST(?1 AS BLOB), 0, ?2, ?3, ?4, 0)",
                    [id, size, mtime, missing],
                )
                .unwrap(),
                1
            );
        };
        assert_eq!(file(), (0, 1, 1));
        link(10, 5, 9, 0);
        assert_eq!(file(), (0, 5, 9), "a newer present link gives its values");
        link(11, 7, 3, 0);
        assert_eq!(file(), (0, 5, 9), "an older one doesn't, though written last");
        link(12, 9, 99, 1);
        assert_eq!(file(), (0, 5, 9), "a missing link gives nothing");
        conn.execute_batch("UPDATE links SET mtime = 9, size = 6 WHERE id = 11").unwrap();
        assert_eq!(file(), (0, 6, 9), "at the same mtime, the greater size");
        conn.execute_batch("UPDATE links SET missing = 1 WHERE id IN (1, 10, 11)").unwrap();
        assert_eq!(file(), (1, 6, 9), "no present link: missing, with the values it had");
        conn.execute_batch("UPDATE links SET missing = 0 WHERE id = 12").unwrap();
        assert_eq!(file(), (0, 9, 99), "present again at the link that came back");
        conn.execute_batch("DELETE FROM links WHERE id = 12").unwrap();
        assert_eq!(file(), (1, 9, 99), "its last present link deleted: missing");
        conn.execute_batch("UPDATE links SET missing = 0 WHERE id = 1").unwrap();
        assert_eq!(file(), (0, 1, 1), "present again, at its first link's values");
    }

    /// Each folder under a root with that root, found by a walk up the tree from each folder: what `folder_roots` must hold.
    /// The nearest root is the folder's, as roots can nest here (the app refuses it, and a merge may pass through it).
    fn roots_by_the_walk_up(conn: &Connection) -> Vec<(i64, i64)> {
        conn.prepare(
            "SELECT folder, root FROM (
                 SELECT f.id AS folder, (WITH RECURSIVE up(id, depth) AS (
                         SELECT f.id, 0
                         UNION ALL
                         SELECT p.parent_id, up.depth + 1 FROM up JOIN folders p ON p.id = up.id
                         WHERE p.parent_id IS NOT NULL)
                     SELECT r.id FROM up JOIN roots r ON r.folder_id = up.id ORDER BY up.depth LIMIT 1) AS root
                 FROM folders f)
             WHERE root IS NOT NULL ORDER BY folder",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    }

    fn stored_roots(conn: &Connection) -> Vec<(i64, i64)> {
        conn.prepare("SELECT folder_id, root FROM folder_roots ORDER BY folder_id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// `folder_roots` is the walk up the tree after every change of the tree or the roots, whatever makes it: a folder made,
    /// moved with its subtree, given another id or deleted, and a root added, removed, moved to another folder or given
    /// another id, above and below other roots.
    #[test]
    fn folder_roots_is_the_walk_up_after_every_change() {
        for seed in 0..40u64 {
            let conn = fresh_with_two_files();
            let mut rng = pg_testrng::Rng::new(seed);
            let mut next = 2i64;
            let mut made = [0u32; 8];
            for step in 0..120 {
                let ids = |sql: &str| -> Vec<i64> {
                    let mut st = conn.prepare(sql).unwrap();
                    st.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
                };
                let pick =
                    |rng: &mut pg_testrng::Rng, from: &[i64]| (!from.is_empty()).then(|| from[rng.below(from.len())]);
                let folders = ids("SELECT id FROM folders ORDER BY id");
                let free = ids("SELECT id FROM folders WHERE id NOT IN (SELECT folder_id FROM roots) ORDER BY id");
                let roots = ids("SELECT id FROM roots ORDER BY id");
                // The folders nothing else names: what can be deleted, or given another id.
                let bare = ids("SELECT id FROM folders f WHERE id <> 1 AND id NOT IN (SELECT folder_id FROM roots)
                                AND NOT EXISTS (SELECT 1 FROM folders c WHERE c.parent_id = f.id) ORDER BY id");
                let roll = rng.below(10);
                let changed = match roll {
                    0..=2 => {
                        let parent = pick(&mut rng, &folders).unwrap();
                        let name = next.to_be_bytes().to_vec();
                        let made = conn.execute(
                            "INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid)
                             VALUES (?1, ?2, ?3, ?3, 1, ?3, ?3, 1)",
                            rusqlite::params![next, parent, name],
                        );
                        assert_eq!(made.unwrap(), 1, "a folder is made");
                        next += 1;
                        Some(0)
                    }
                    3 | 4 => pick(&mut rng, &folders).filter(|&folder| folder != 1).map(|folder| {
                        let outside = ids(&format!(
                            "SELECT id FROM folders WHERE id NOT IN (WITH RECURSIVE sub(id) AS (
                                 SELECT {folder} UNION ALL SELECT c.id FROM sub JOIN folders c ON c.parent_id = sub.id)
                                 SELECT id FROM sub) ORDER BY id"
                        ));
                        let parent = pick(&mut rng, &outside).unwrap();
                        assert_eq!(
                            conn.execute("UPDATE folders SET parent_id = ?1 WHERE id = ?2", [parent, folder]).unwrap(),
                            1
                        );
                        1
                    }),
                    5 => pick(&mut rng, &free).map(|folder| {
                        assert_eq!(
                            conn.execute("INSERT INTO roots(folder_id, added) VALUES (?1, 0)", [folder]).unwrap(),
                            1
                        );
                        2
                    }),
                    6 => pick(&mut rng, &roots).map(|root| {
                        assert_eq!(conn.execute("DELETE FROM roots WHERE id = ?1", [root]).unwrap(), 1);
                        3
                    }),
                    7 => pick(&mut rng, &roots).zip(pick(&mut rng, &free)).map(|(root, folder)| {
                        assert_eq!(
                            conn.execute("UPDATE roots SET folder_id = ?1 WHERE id = ?2", [folder, root]).unwrap(),
                            1
                        );
                        4
                    }),
                    8 => pick(&mut rng, &bare).map(|folder| {
                        if rng.below(2) == 0 {
                            assert_eq!(conn.execute("DELETE FROM folders WHERE id = ?1", [folder]).unwrap(), 1);
                            5
                        } else {
                            assert_eq!(
                                conn.execute("UPDATE folders SET id = ?1 WHERE id = ?2", [next, folder]).unwrap(),
                                1
                            );
                            next += 1;
                            6
                        }
                    }),
                    _ => pick(&mut rng, &roots).map(|root| {
                        let id = 1_000 + i64::from(step);
                        assert_eq!(conn.execute("UPDATE roots SET id = ?1 WHERE id = ?2", [id, root]).unwrap(), 1);
                        7
                    }),
                };
                if let Some(change) = changed {
                    made[change] += 1;
                }
                assert_eq!(stored_roots(&conn), roots_by_the_walk_up(&conn), "seed {seed}, step {step}, roll {roll}");
            }
            assert!(made.iter().all(|&n| n > 0), "seed {seed}: every change was made: {made:?}");
            // The whole table made again from the rows (a rebuild's derive) is the same.
            let live = stored_roots(&conn);
            crate::root_sets::backfill(&conn).unwrap();
            assert_eq!(stored_roots(&conn), live, "seed {seed}: the derive agrees");
        }
    }

    /// The two-file catalog of [`fresh_with_two_files`] at `version` of this build's schema, with a second folder and a
    /// write queued for each file.
    fn two_files_at(version: i64) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        let below = usize::try_from(version - BASELINE_SCHEMA).unwrap();
        let set = SchemaSet { baseline: BASELINE, migrations: &MIGRATIONS[..below] };
        bring_to(&conn, &set, pg_platform::native::PATH_RULES, version, &Hooks::none()).unwrap();
        conn.execute_batch(&format!(
            "{ONE_FOLDER}
             INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid)
                 VALUES (2, 1, x'02', x'02', 1, x'02', x'02', 1);
             INSERT INTO files(id, volume, file_ref, kind, size, mtime, missing, pending, seq, changed, content_gen)
                 VALUES (1, 1, 1, 0, 1, 1, 0, 1, 0, 0, 1), (2, 1, 2, 0, 1, 1, 0, 1, 0, 0, 1);
             INSERT INTO links(id, file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                 VALUES (1, 1, 1, 1, x'61', 0, 1, 1, 0, 0), (2, 2, 1, 1, x'62', 0, 1, 1, 0, 0);
             INSERT INTO file_writes(file_id, kind, value, queued, parked_folder)
                 VALUES (1, 'rating', 3, 0, 1), (2, 'rating', 4, 0, NULL);"
        ))
        .unwrap();
        conn
    }

    /// A catalog at `version` with two library roots (folders 2 and 3) and files in each, in both, in neither and gone: some
    /// pending, some with borders due, one of those with a failed thumbnail. The same statements at every version, so from
    /// version 5 on the triggers count the rows as they are written.
    fn two_roots_at(version: i64) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        let below = usize::try_from(version - BASELINE_SCHEMA).unwrap();
        let set = SchemaSet { baseline: BASELINE, migrations: &MIGRATIONS[..below] };
        bring_to(&conn, &set, pg_platform::native::PATH_RULES, version, &Hooks::none()).unwrap();
        conn.execute_batch(&format!(
            "{ONE_FOLDER}
             INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid) VALUES
                 (2, 1, x'02', x'02', 1, x'02', x'02', 1), (3, 1, x'03', x'03', 1, x'03', x'03', 1),
                 (4, 2, x'04', x'04', 1, x'0204', x'0204', 1);
             INSERT INTO roots(folder_id, added) VALUES (2, 0), (3, 0);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 24)
             INSERT INTO files(id, volume, file_ref, kind, size, mtime, missing, pending, borders_due, seq, changed, content_gen)
                 SELECT i, 1, i, 0, 1, 1, 0, i % 3 = 0, i % 2 = 0, 0, 0, 1 FROM n;
             INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                 SELECT id, 1 + id % 4, 1, CAST('a' || id AS BLOB), 0, 1, 1, id % 11 = 0, 0 FROM files;
             INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                 SELECT id, 3, 1, CAST('b' || id AS BLOB), 0, 1, 1, 0, 0 FROM files WHERE id % 5 = 0;
             INSERT INTO file_failures(file_id, pass, mtime, size, rotation, error, retry, first_seen)
                 SELECT id, 'thumbs', mtime, size, 0, 'x', 0, 0 FROM files WHERE id IN (4, 9);"
        ))
        .unwrap();
        conn
    }

    /// A migrated catalog has the lane totals of one that was at this version all along and was given the same rows
    /// (LANE_TOTALS_PLAN, Phase 1; STARTUP_PLAN 2.1), whether it comes from version 4, from a version 5 whose count cannot be
    /// trusted, or with no file to count. The migration counts nothing itself, and files written on either side of the gate
    /// while the count is under way are counted once.
    #[test]
    fn a_migrated_catalogs_lane_totals_are_those_of_a_fresh_one_with_its_rows() {
        let rows = |conn: &Connection| -> Vec<String> {
            conn.prepare(
                "SELECT roots || ' ' || present || ' ' || pending || ' ' || borders_due FROM root_sets
                 WHERE present <> 0 ORDER BY roots",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
        };
        // Writes of both sides of a count that has reached file 11: a file's state, its set, a delete, and a new file.
        const WRITES: &str = "UPDATE files SET pending = 1 - pending WHERE id IN (2, 8, 13, 20);
             UPDATE links SET folder_id = 3 WHERE file_id IN (5, 17);
             DELETE FROM files WHERE id IN (7, 19);
             INSERT INTO files(id, volume, file_ref, kind, size, mtime, missing, pending, borders_due, seq, changed, content_gen)
                 VALUES (25, 1, 25, 0, 1, 1, 0, 1, 0, 0, 0, 1);
             INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                 VALUES (25, 2, 1, x'7a', 0, 1, 1, 0, 0);";
        let to = |conn: &Connection, version: i64| {
            bring_to(conn, &SCHEMA, pg_platform::native::PATH_RULES, version, &Hooks::none()).unwrap();
        };
        let current = current_version().unwrap();
        let fresh = two_roots_at(current);
        let before = rows(&fresh);
        assert_eq!(before.len(), 3, "files in each root alone, and in both: {before:?}");
        fresh.execute_batch(WRITES).unwrap();
        let counted = rows(&fresh);
        assert_ne!(counted, before, "the writes change the totals");

        let from_4 = two_roots_at(4);
        // A version 5 catalog whose count was done, with the row its triggers could leave: one set under a key of another order.
        let from_5 = two_roots_at(5);
        from_5
            .execute_batch(
                "UPDATE meta SET value = 0 WHERE key = 'root_sets_owed';
                 INSERT INTO root_sets(roots, present) VALUES ('2,1', 3);",
            )
            .unwrap();
        for (what, conn) in [("version 4", from_4), ("version 5", from_5)] {
            to(&conn, current);
            assert_eq!(crate::root_sets::counted_below(&conn).unwrap(), 0, "{what}: every file is owed");
            assert!(rows(&conn).is_empty(), "{what}: the migration counts nothing itself");
            // The first batch: the files below 11 are counted, and the gate is moved past them.
            let first = crate::root_sets::fill(&conn, 0, 11).unwrap();
            assert!(first > 0, "{what}: the files below 11 are in sets");
            conn.execute_batch("UPDATE meta SET value = 11 WHERE key = 'upgrade_root_sets'").unwrap();
            conn.execute_batch(WRITES).unwrap();
            assert_ne!(rows(&conn), counted, "{what}: a part is counted");
            let rest = crate::root_sets::fill(&conn, 11, crate::counts::IDLE).unwrap();
            assert!(rest > 0, "{what}: the files from 11 are in sets");
            assert_eq!(rows(&conn), counted, "from {what}");
        }

        let empty = Connection::open_in_memory().unwrap();
        to(&empty, 5);
        to(&empty, current);
        assert_eq!(crate::root_sets::counted_below(&empty).unwrap(), crate::counts::IDLE, "no file: nothing is owed");
    }

    /// The link triggers of version 4 keep the rules of version 3's (`v4_link_triggers_unsorted.sql`): over random
    /// inserts, edits, moves, presence flips and deletes of links, and writes parked and unparked, every file's values,
    /// stamps and content generation and every write's parking are the same after each step. Sizes and times come from
    /// a few values, so ties in mtime (the size decides) and in both are common.
    #[test]
    fn the_unsorted_link_triggers_keep_the_sorted_ones_rules() {
        let state = |conn: &Connection| -> Vec<String> {
            let mut rows = Vec::new();
            for sql in [
                "SELECT id, missing, size, mtime, content_gen, changed, seq, pending FROM files ORDER BY id",
                "SELECT file_id, kind, parked_folder FROM file_writes ORDER BY file_id, kind",
                "SELECT id, file_id, folder_id, size, mtime, missing, changed FROM links ORDER BY id",
            ] {
                let mut st = conn.prepare(sql).unwrap();
                let n = st.column_count();
                let mut q = st.query([]).unwrap();
                while let Some(r) = q.next().unwrap() {
                    rows.push((0..n).map(|i| format!("{:?}", r.get_ref(i).unwrap())).collect::<Vec<_>>().join(" "));
                }
            }
            rows
        };
        for seed in 0..200u64 {
            let (sorted, unsorted) = (two_files_at(3), two_files_at(current_version().unwrap()));
            let mut rng = pg_testrng::Rng::new(seed);
            let mut next_link = 3i64;
            for step in 0..40 {
                let pick = |rng: &mut pg_testrng::Rng, n: usize| i64::try_from(rng.below(n)).unwrap();
                let (file, folder) = (1 + pick(&mut rng, 2), 1 + pick(&mut rng, 2));
                let (size, mtime, missing) = (1 + pick(&mut rng, 3), 1 + pick(&mut rng, 3), pick(&mut rng, 2));
                let links: Vec<i64> = {
                    let mut st = sorted.prepare("SELECT id FROM links ORDER BY id").unwrap();
                    st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
                };
                let link = links.get(rng.below(links.len().max(1))).copied().unwrap_or(0);
                let (sql, values): (&str, Vec<i64>) = match rng.below(7) {
                    0 => {
                        next_link += 1;
                        (
                            "INSERT INTO links(id, file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                             VALUES (?1, ?2, ?3, 1, CAST(?1 AS BLOB), 0, ?4, ?5, ?6, 0)",
                            vec![next_link, file, folder, size, mtime, missing],
                        )
                    }
                    1 => ("UPDATE links SET size = ?2, mtime = ?3 WHERE id = ?1", vec![link, size, mtime]),
                    2 => ("UPDATE links SET missing = ?2 WHERE id = ?1", vec![link, missing]),
                    3 => ("UPDATE links SET folder_id = ?2 WHERE id = ?1", vec![link, folder]),
                    4 => ("UPDATE links SET file_id = ?2 WHERE id = ?1", vec![link, file]),
                    5 => ("DELETE FROM links WHERE id = ?1", vec![link]),
                    _ => ("UPDATE file_writes SET parked_folder = ?2 WHERE file_id = ?1", vec![file, folder]),
                };
                let sorted_changed = sorted.execute(sql, rusqlite::params_from_iter(&values)).unwrap();
                let unsorted_changed = unsorted.execute(sql, rusqlite::params_from_iter(&values)).unwrap();
                assert_eq!(sorted_changed, unsorted_changed, "seed {seed}, step {step}: {sql} {values:?}");
                assert_eq!(state(&unsorted), state(&sorted), "seed {seed}, step {step}: {sql} {values:?}");
            }
        }
    }

    /// The link triggers sort nothing for a row (step T): an insert, an edit and a delete of a link run with no sort at
    /// version 4, counted by SQLite across the statement and the trigger programs it runs (`SQLITE_STMTSTATUS_SORT`). At
    /// version 3 the same statements sorted, which shows the count reaches the triggers.
    #[test]
    fn a_links_write_sorts_nothing_in_its_triggers() {
        let sorts = |conn: &Connection| -> Vec<i32> {
            [
                "INSERT INTO links(id, file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                 VALUES (3, 1, 1, 1, x'63', 0, 5, 9, 0, 0)",
                "UPDATE links SET mtime = 10 WHERE id = 3",
                "DELETE FROM links WHERE id = 3",
            ]
            .iter()
            .map(|sql| {
                let mut st = conn.prepare(sql).unwrap();
                assert_eq!(st.raw_execute().unwrap(), 1, "each statement changes its one link");
                st.get_status(rusqlite::StatementStatus::Sort)
            })
            .collect()
        };
        assert!(sorts(&two_files_at(3)).iter().all(|&n| n > 0), "version 3 sorted: {:?}", sorts(&two_files_at(3)));
        assert_eq!(sorts(&two_files_at(current_version().unwrap())), [0, 0, 0]);
    }

    /// A file that becomes due (`pending` from 0) is stamped as changed at a new change number (`files_pending_stamp`, D8);
    /// a write that changes nothing stamps nothing.
    #[test]
    fn a_pending_change_stamps_its_file() {
        let conn = fresh_with_two_files();
        conn.execute_batch("UPDATE files SET pending = 0 WHERE id = 1").unwrap();
        let stamps = || -> (i64, i64) {
            conn.query_row("SELECT changed, seq FROM files WHERE id = 1", [], |r| {
                Ok((r.get(0).unwrap(), r.get(1).unwrap()))
            })
            .unwrap()
        };
        let meta_seq =
            || -> i64 { conn.query_row("SELECT value FROM meta WHERE key = 'seq'", [], |r| r.get(0)).unwrap() };
        let before = stamps();
        conn.execute_batch("UPDATE files SET pending = 1 WHERE id = 1").unwrap();
        let due = meta_seq();
        assert_eq!(stamps(), (due, due), "due again: changed at the new change number");
        assert!(due > before.0);
        conn.execute_batch("UPDATE files SET pending = 1 WHERE id = 1").unwrap();
        assert_eq!(stamps(), (due, due), "a write that changes nothing stamps nothing");
    }

    /// A file whose borders become due (`borders_due` from 0 to 1) is stamped as changed and as seq at a new change number
    /// (`files_borders_stamp`, plan 4.2, D6), so a borders row that became due after a cursor's start is past its S0. A
    /// write that leaves the borders due stamps nothing and moves no change number.
    #[test]
    fn a_borders_due_turning_on_stamps_its_file() {
        let conn = fresh_with_two_files();
        let stamps = || -> (i64, i64) {
            conn.query_row("SELECT changed, seq FROM files WHERE id = 1", [], |r| {
                Ok((r.get(0).unwrap(), r.get(1).unwrap()))
            })
            .unwrap()
        };
        let meta_seq =
            || -> i64 { conn.query_row("SELECT value FROM meta WHERE key = 'seq'", [], |r| r.get(0)).unwrap() };
        let before = stamps();
        conn.execute_batch("UPDATE files SET borders_due = 1 WHERE id = 1").unwrap();
        let due = meta_seq();
        assert_eq!(stamps(), (due, due), "due on: changed and seq at the new change number");
        assert!(due > before.0);
        conn.execute_batch("UPDATE files SET borders_due = 1 WHERE id = 1").unwrap();
        assert_eq!(stamps(), (due, due), "already due: a write that changes nothing stamps nothing");
        assert_eq!(meta_seq(), due, "and moves no change number");
        conn.execute_batch("UPDATE files SET borders_due = 0 WHERE id = 1").unwrap();
        assert_eq!(stamps(), (due, due), "due off stamps nothing");
    }

    /// `folders.present` counts each folder's present links: a link's going missing and present again, its move to another
    /// folder and its delete (with its file's, the cascade) each move the count by the link's own contribution (2.1).
    #[test]
    fn folders_count_their_present_files() {
        let conn = fresh_with_two_files();
        conn.execute_batch(
            "INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid)
             VALUES (2, 1, x'02', x'02', 1, x'02', x'02', 1);",
        )
        .unwrap();
        let present = |id: i64| -> i64 {
            conn.query_row("SELECT present FROM folders WHERE id = ?1", [id], |r| r.get(0)).unwrap()
        };
        assert_eq!(present(1), 2, "both files are present");
        conn.execute_batch("UPDATE links SET missing = 1 WHERE file_id = 2").unwrap();
        assert_eq!(present(1), 1, "a missing file is not counted");
        conn.execute_batch("UPDATE links SET missing = 0 WHERE file_id = 2").unwrap();
        assert_eq!(present(1), 2, "and counted again once present");
        conn.execute_batch("UPDATE links SET folder_id = 2 WHERE file_id = 1").unwrap();
        assert_eq!((present(1), present(2)), (1, 1), "a present file moves its count to its new folder");
        conn.execute_batch("DELETE FROM files WHERE id = 1").unwrap();
        assert_eq!((present(1), present(2)), (1, 0), "a deleted present file takes its count away");
    }

    /// `hash_runs` counts, per hash, the analyses holding it (`total`) and those whose file is present (`present`), with the
    /// XOR of those files' ids (`present_xor`): a hash set or cleared on an analysis, its re-analysis, its delete, and its
    /// file's presence and delete each keep it exact (D27).
    #[test]
    fn hash_runs_count_the_present_files_of_each_hash() {
        let conn = fresh_with_two_files();
        let run = || -> Option<(i64, i64, i64)> {
            conn.query_row(
                "SELECT total, present, present_xor FROM hash_runs WHERE kind = 0 AND hash = x'0A'",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)),
            )
            .ok()
        };
        conn.execute_batch(
            "INSERT INTO analysis(file_id, version, size, mtime, rotation, kind, analyzed, file_hash, content_gen)
                 VALUES (1, 1, 1, 1, 0, 0, 0, x'0A', 1), (2, 1, 1, 1, 0, 0, 0, x'0A', 1);",
        )
        .unwrap();
        // `present_xor` is the XOR of the ids of the files that hold the hash: files 1 and 2.
        let (first_id, second_id) = (1_i64, 2_i64);
        assert_eq!(run(), Some((2, 2, first_id ^ second_id)), "two present files share the hash");
        conn.execute_batch("UPDATE links SET missing = 1 WHERE file_id = 2").unwrap();
        assert_eq!(run(), Some((2, 1, 1)), "a file that goes missing leaves the present count");
        conn.execute_batch(
            "INSERT OR REPLACE INTO analysis(file_id, version, size, mtime, rotation, kind, analyzed, content_gen)
                 VALUES (1, 1, 1, 1, 0, 0, 0, 1)",
        )
        .unwrap();
        assert_eq!(run(), Some((1, 0, 0)), "a re-analysis without the hash takes its old contribution out");
        conn.execute_batch("UPDATE analysis SET file_hash = x'0A' WHERE file_id = 1").unwrap();
        assert_eq!(run(), Some((2, 1, 1)), "a hash set on an analysis adds its contribution");
        conn.execute_batch("DELETE FROM analysis WHERE file_id = 1").unwrap();
        assert_eq!(run(), Some((1, 0, 0)), "a deleted analysis takes its contribution out");
        conn.execute_batch("DELETE FROM files WHERE id = 2").unwrap();
        assert_eq!(run(), None, "the last analysis of the hash went with its file, and the run is gone");
    }

    /// A duplicate run's crossing of one present file stamps the files whose duplicate status it flips (6.5): at 1 -> 2 the
    /// one present file and the new one, found through `present_xor`; at 2 -> 1 the one left. The other crossings stamp
    /// nothing: a third member flips no present file, and a missing file's presence changes only the missing one's own.
    #[test]
    fn a_duplicate_run_crossing_one_stamps_its_present_files() {
        let conn = fresh_with_two_files();
        conn.execute_batch(
            "INSERT INTO files(id, volume, file_ref, kind, size, mtime, missing, pending, seq, changed, content_gen)
                 VALUES (3, 1, 3, 0, 1, 1, 0, 1, 0, 0, 1);
             INSERT INTO links(id, file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                 VALUES (3, 3, 1, 1, x'63', 0, 1, 1, 0, 0);",
        )
        .unwrap();
        let changed =
            |id: i64| -> i64 { conn.query_row("SELECT changed FROM files WHERE id = ?1", [id], |r| r.get(0)).unwrap() };
        let hash_of = |id: i64| {
            format!(
                "INSERT INTO analysis(file_id, version, size, mtime, rotation, kind, analyzed, file_hash, content_gen)
                 VALUES ({id}, 1, 1, 1, 0, 0, 0, x'0A', 1)"
            )
        };
        conn.execute_batch(&hash_of(1)).unwrap();
        let first = changed(1);
        conn.execute_batch(&hash_of(2)).unwrap();
        assert_eq!(changed(1), changed(2), "1 -> 2: the present file and the new one are stamped together");
        assert!(changed(1) > first, "and at the new change number");
        let stamped = (changed(1), changed(2));
        conn.execute_batch(&hash_of(3)).unwrap();
        assert_eq!((changed(1), changed(2)), stamped, "2 -> 3 flips no status: nothing is stamped");
        conn.execute_batch("UPDATE links SET missing = 1 WHERE file_id = 3").unwrap();
        assert_eq!((changed(1), changed(2)), stamped, "3 -> 2 (a missing third) flips no status either");
        conn.execute_batch("UPDATE links SET missing = 1 WHERE file_id = 2").unwrap();
        assert!(changed(1) > stamped.0, "2 -> 1: the one left present is no longer a duplicate, so it is stamped");
        let left = changed(1);
        conn.execute_batch("UPDATE links SET missing = 0 WHERE file_id = 2").unwrap();
        assert!(changed(1) > left, "1 -> 2 again: the present one is stamped");
        assert!(changed(2) > left, "and the one come back");
        let before_delete = changed(1);
        conn.execute_batch("DELETE FROM files WHERE id = 2").unwrap();
        assert!(changed(1) > before_delete, "a present file's delete takes it from 2 to 1: the one left is stamped");
    }

    /// A queued write's value is within its kind's range (the CHECK), and so is its temp's value.
    #[test]
    fn a_queued_write_is_in_its_kinds_range() {
        let conn = fresh_with_two_files();
        conn.execute_batch("INSERT INTO file_writes(file_id, kind, value, queued) VALUES (1, 'rating', 5, 0)").unwrap();
        conn.execute_batch("INSERT INTO file_writes(file_id, kind, value, queued) VALUES (2, 'rotation', 3, 0)")
            .unwrap();
        assert!(
            conn.execute("INSERT INTO file_writes(file_id, kind, value, queued) VALUES (2, 'rating', 6, 0)", [])
                .is_err(),
            "a rating is 0 to 5"
        );
        assert!(
            conn.execute("INSERT INTO file_writes(file_id, kind, value, queued) VALUES (1, 'rotation', 4, 0)", [])
                .is_err(),
            "a rotation is 0 to 3"
        );
        assert!(
            conn.execute(
                "INSERT INTO file_writes(file_id, kind, value, queued, temp_value) VALUES (2, 'rating', 3, 0, 6)",
                []
            )
            .is_err(),
            "and the temp's value"
        );
        assert_eq!(count(&conn, "file_writes"), 2);
    }

    /// A new catalog made by `prepare` is the baseline brought to this build's version, with incremental auto-vacuum and
    /// no VACUUM owed.
    #[test]
    fn a_new_catalog_is_the_baseline_with_no_vacuum_owed() {
        let dir = pg_testkit::run_folder("scratch_catalog", "fresh-catalog").unwrap();
        let path = dir.join("catalog.sqlite");
        let c = crate::core::Catalog::prepare(&path, crate::test_support::versions(), PathRules::Windows).unwrap();
        assert_eq!(version(&c.conn), current_version().unwrap());
        let mode: i64 = c.conn.query_row("PRAGMA auto_vacuum", [], |r| r.get(0)).unwrap();
        assert_eq!(mode, AUTO_VACUUM_INCREMENTAL, "incremental");
        let owed: i64 = c.conn.query_row("SELECT value FROM meta WHERE key = 'vacuum_owed'", [], |r| r.get(0)).unwrap();
        assert_eq!(owed, 0);
        drop(c);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// The application id is checked at every version, not only once the file has one: a file without this build's id is
    /// not its catalog, even at version 0.
    #[test]
    fn the_application_id_is_checked_at_version_zero_too() {
        let dir = pg_testkit::run_folder("scratch_catalog", "application-id-any-version").unwrap();
        let path = dir.join("catalog.sqlite");
        let c = crate::core::Catalog::prepare(&path, crate::test_support::versions(), PathRules::Windows).unwrap();
        let want = current_expected().unwrap();
        assert_eq!(mismatch(&c.conn, want).unwrap(), None);
        c.conn.pragma_update(None, "application_id", 42).unwrap();
        assert!(mismatch(&c.conn, want).unwrap().is_some());
        c.conn.pragma_update(None, "user_version", 0).unwrap();
        assert!(mismatch(&c.conn, want).unwrap().is_some(), "the id is checked at version 0 too");
        drop(c);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// The check reads the file as it was at one moment. A walk makes a set-aside index while another connection checks
    /// the catalog: the build commits after the check has read what is owed and before it reads the file's schema (the
    /// authorizer runs as that read is prepared, the one that reads `tbl_name`). Read apart, the index is neither
    /// expected nor absent, and a healthy catalog is taken for a drifted one.
    #[test]
    fn an_index_made_during_the_check_is_not_drift() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};

        const INDEX: &str = "files_present_order";
        let dir = pg_testkit::run_folder("scratch_catalog", "index-made-during-check").unwrap();
        let path = dir.join("catalog.sqlite");
        let mut c = crate::core::Catalog::prepare(&path, crate::test_support::versions(), PathRules::Windows).unwrap();
        let sql: String =
            c.conn.query_row("SELECT sql FROM sqlite_schema WHERE name = ?1", [INDEX], |r| r.get(0)).unwrap();
        let owed = c.conn.execute(
            "INSERT INTO deferred_ddl(name, kind, sql, scan) VALUES (?1, 'index', ?2, 1)",
            [INDEX, sql.as_str()],
        );
        assert_eq!(owed.unwrap(), 1);
        c.conn.execute_batch(&format!("DROP INDEX {INDEX}")).unwrap();
        let want = current_expected().unwrap();
        assert_eq!(mismatch(&c.conn, want).unwrap(), None, "an owed index is not drift");

        let builder = Connection::open(&path).unwrap();
        register(&builder, PathRules::Windows).unwrap();
        let mut build = Some(format!("BEGIN; {sql}; DELETE FROM deferred_ddl; COMMIT;"));
        let made = Arc::new(AtomicBool::new(false));
        let done = made.clone();
        c.conn
            .authorizer(Some(move |asked: AuthContext<'_>| {
                if matches!(asked.action, AuthAction::Read { column_name: "tbl_name", .. })
                    && let Some(build) = build.take()
                {
                    builder.execute_batch(&build).unwrap();
                    done.store(true, Ordering::Relaxed);
                }
                Authorization::Allow
            }))
            .unwrap();
        assert_eq!(mismatch(&c.conn, want).unwrap(), None, "made while the check ran");
        assert!(made.load(Ordering::Relaxed), "the build ran during the check");
        assert_eq!(mismatch(&c.conn, want).unwrap(), None, "made");
        drop(c);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A catalog whose file has no incremental auto-vacuum is owed a VACUUM (its pragma came too late to take effect, or
    /// was never set); one made with it is not. The mark is the one the next start acts on.
    #[test]
    fn a_catalog_without_incremental_auto_vacuum_is_owed_a_vacuum() {
        let owed = |conn: &Connection| -> i64 {
            conn.query_row("SELECT value FROM meta WHERE key = 'vacuum_owed'", [], |r| r.get(0)).unwrap()
        };
        let plain = Connection::open_in_memory().unwrap();
        bring_to(&plain, &SCHEMA, pg_platform::native::PATH_RULES, current_version().unwrap(), &Hooks::none()).unwrap();
        assert_eq!(owed(&plain), 1);

        let incremental = Connection::open_in_memory().unwrap();
        incremental.pragma_update(None, "auto_vacuum", "INCREMENTAL").unwrap();
        bring_to(&incremental, &SCHEMA, pg_platform::native::PATH_RULES, current_version().unwrap(), &Hooks::none())
            .unwrap();
        assert_eq!(owed(&incremental), 0);
    }

    /// The stamps of a rating, a verdict, a fix mark, a border mark and a queued write are triggers of their own on
    /// delete and on update as well as on insert: taking each back (or changing it again) names its file, as the insert
    /// did. A verdict set to the value it has stamps nothing (`verdicts_stamp_update` checks the value).
    #[test]
    fn each_stamp_trigger_names_its_file_on_delete_and_update() {
        let c = library(PathRules::Windows);
        c.set_rating(FileId::new(1), Rating::new(3), false).unwrap();
        c.set_verdict(FileId::new(1), Some(Verdict::Pick)).unwrap();
        c.set_fix(FileId::new(2), true).unwrap();
        c.set_border_mark(FileId::new(2), true).unwrap();
        assert_eq!(c.queue_rotation(FileId::new(3), Turns::new(1)).unwrap(), (Turns::new(1), 1));
        let (_, now) = changed_since(&c, 0);

        // The rating is changed (its row updated), then taken away (its row deleted), then the verdict is changed and
        // taken away, then the fix mark, then the border mark, then the queued turn is changed again and written.
        c.set_rating(FileId::new(1), Rating::new(4), false).unwrap();
        let (changed, now) = changed_since(&c, now);
        assert_eq!(changed, [LinkId::new(1)], "a rating's update");
        c.set_rating(FileId::new(1), None, false).unwrap();
        let (changed, now) = changed_since(&c, now);
        assert_eq!(changed, [LinkId::new(1)], "a rating's delete");
        c.set_verdict(FileId::new(1), Some(Verdict::Reject)).unwrap();
        let (changed, now) = changed_since(&c, now);
        assert_eq!(changed, [LinkId::new(1)], "a verdict's update");
        c.conn.execute_batch("UPDATE verdicts SET verdict = 1 WHERE file_id = 1").unwrap();
        assert_eq!(changed_since(&c, now), (vec![], now), "a verdict's update to the value it has stamps nothing");
        c.set_verdict(FileId::new(1), None).unwrap();
        let (changed, now) = changed_since(&c, now);
        assert_eq!(changed, [LinkId::new(1)], "a verdict's delete");
        c.set_fix(FileId::new(2), false).unwrap();
        let (changed, now) = changed_since(&c, now);
        assert_eq!(changed, [LinkId::new(2)], "a fix mark's delete");
        c.set_border_mark(FileId::new(2), false).unwrap();
        let (changed, now) = changed_since(&c, now);
        assert_eq!(changed, [LinkId::new(2)], "a border mark's delete");
        // The second press adds to the first: the file's queued turns are three, and so is its counter.
        assert_eq!(c.queue_rotation(FileId::new(3), Turns::new(2)).unwrap(), (Turns::new(3), 3));
        let (changed, now) = changed_since(&c, now);
        assert_eq!(changed, [LinkId::new(3)], "a queued write's update");
        // Written: the turn is taken off the row, which a zero deletes (`write_done`).
        let job = crate::queue::Job {
            file_id: FileId::new(3),
            write: pg_model::write::Write::Rotation(Turns::new(3)),
            temp: None,
            attempts: 0,
        };
        assert!(c.write_done(&job, crate::queue::WriteEffect::Nothing).unwrap().is_none(), "a turn rewrites no file");
        let (changed, _) = changed_since(&c, now);
        assert_eq!(changed, [LinkId::new(3)], "a queued write's delete");
    }

    /// The listing's columns (a link's name, extension and folder, its file's creation time and kind, and an analysis's
    /// orientation, taken time, frame count and duration) move their entry in the change feed when an update changes them,
    /// and an update that writes the same value moves nothing (RV-0529).
    #[test]
    fn each_listed_column_stamps_its_file() {
        let c = library(PathRules::Windows);
        let (_, mut now) = changed_since(&c, 0);
        let steps = [
            ("a rename", "UPDATE links SET name = x'6E65772E6A7067' WHERE id = 1"),
            ("an extension", "UPDATE links SET ext = ext + 1 WHERE id = 1"),
            ("a creation time", "UPDATE files SET created = 7 WHERE id = 1"),
            ("a kind", "UPDATE files SET kind = 1 - kind WHERE id = 1"),
            (
                "a move to another folder",
                "UPDATE links SET folder_id = 3, mid = (SELECT mid FROM folders WHERE id = 3) WHERE id = 1",
            ),
            ("an analysis's orientation", "UPDATE analysis SET orientation = 6 WHERE file_id = 1"),
            ("an analysis's taken time", "UPDATE analysis SET taken = 1700000000 WHERE file_id = 1"),
            ("an analysis's frame count", "UPDATE analysis SET frames = 3 WHERE file_id = 1"),
            ("an analysis's duration", "UPDATE analysis SET duration_ms = 500 WHERE file_id = 1"),
        ];
        for (what, sql) in steps {
            c.conn.execute_batch(sql).unwrap();
            let (changed, next) = changed_since(&c, now);
            assert_eq!(changed, [LinkId::new(1)], "{what} stamps its entry");
            now = next;
        }
        c.conn.execute_batch("UPDATE links SET name = x'6E65772E6A7067' WHERE id = 1").unwrap();
        assert_eq!(changed_since(&c, now), (vec![], now), "a same-value update stamps nothing");
    }

    /// A link's removal and its rename are logged in `files_log` at the change number they made, and a change that is not
    /// a rename (its file's kind) is not logged. A file's delete removes its links (the cascade), which logs them. The log
    /// is never pruned (RV-0529).
    #[test]
    fn a_removal_and_a_rename_are_logged() {
        let c = library(PathRules::Windows);
        c.conn.execute_batch("UPDATE links SET name = x'72656E616D6564' WHERE id = 1").unwrap();
        c.conn.execute_batch("UPDATE files SET kind = 1 - kind WHERE id = 2").unwrap();
        c.conn.execute_batch("DELETE FROM files WHERE id = 3").unwrap();
        let rows: Vec<(i64, String)> = c
            .conn
            .prepare("SELECT link_id, kind FROM files_log ORDER BY seq")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(rows, vec![(1, "renamed".to_string()), (3, "removed".to_string())]);
    }

    /// Every user-visible change stamps its file (`files.changed`), in the same statement as the change: the file
    /// itself, its analysis, its rating, its verdict, its fix mark, its border mark and its queued write. A view is not
    /// a file's change.
    #[test]
    fn each_user_visible_change_names_its_file() {
        let c = library(PathRules::Windows);
        let (all, now) = changed_since(&c, 0);
        assert!(all.len() >= 4, "every file the library made is a change: {all:?}");
        // Nothing has changed since `now`.
        assert_eq!(changed_since(&c, now), (vec![], now));

        c.set_rating(FileId::new(1), Rating::new(3), false).unwrap();
        c.set_border_mark(FileId::new(2), true).unwrap();
        assert_eq!(c.queue_rotation(FileId::new(3), Turns::new(1)).unwrap(), (Turns::new(1), 1));
        let (changed, after) = changed_since(&c, now);
        assert_eq!(changed, [LinkId::new(1), LinkId::new(2), LinkId::new(3)]);
        assert!(after > now);
        // What was seen at `after` is not reported again.
        assert_eq!(changed_since(&c, after), (vec![], after));

        // A view is not a file's change.
        c.save_view(&pg_model::view::SavedView {
            name: "v".into(),
            listing: pg_model::view::Listing {
                folder: pg_model::rules::Merged::from(vec![pg_model::name::Name::from("p")]),
                ..Default::default()
            },
        })
        .unwrap();
        assert_eq!(changed_since(&c, after), (vec![], after));

        // A verdict changed on one file and a fix mark set on another: both stamp their files.
        c.set_verdict(FileId::new(1), Some(Verdict::Maybe)).unwrap();
        c.set_fix(FileId::new(2), true).unwrap();
        assert_eq!(changed_since(&c, after).0, [LinkId::new(1), LinkId::new(2)]);
    }

    /// No trigger on a `files` insert but the counts row (`counts_files_inserted`, D22): a new row's `pending`, `seq` and
    /// `changed` are set by the insert itself (`writers::a_scans_new_files_are_pending_and_unpaired_under_one_change_number`).
    #[test]
    fn no_trigger_on_files_inserts() {
        let c = library(PathRules::Windows);
        let inserts: i64 = c
            .conn
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE type = 'trigger' AND tbl_name = 'files' AND sql LIKE '%AFTER INSERT%'
                 AND name <> 'counts_files_inserted'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(inserts, 0);
    }

    /// The placeholder stamps its file as changed, and not its thumbnails: stored, replaced and removed, each one stamps
    /// the file, and only that.
    fn a_placeholder_stamps_its_file_as_changed_and_not_its_thumbnails(rules: PathRules) {
        let conn = Connection::open_in_memory().unwrap();
        bring_to(&conn, &SCHEMA, rules, current_version().unwrap(), &Hooks::none()).unwrap();
        conn.execute_batch(&format!(
            "{ONE_FOLDER}
             INSERT INTO files(id, volume, file_ref, kind, size, mtime, missing, pending, seq, changed, content_gen)
                 VALUES (1, 1, 1, 0, 1, 1, 0, 1, 0, 0, 1);
             INSERT INTO links(id, file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                 VALUES (1, 1, 1, 1, x'61', 0, 1, 1, 0, 0);"
        ))
        .unwrap();
        let state = || -> (i64, i64) {
            conn.query_row("SELECT changed, seq FROM files WHERE id = 1", [], |r| {
                Ok((r.get(0).unwrap(), r.get(1).unwrap()))
            })
            .unwrap()
        };
        let meta_seq =
            || -> i64 { conn.query_row("SELECT value FROM meta WHERE key = 'seq'", [], |r| r.get(0)).unwrap() };
        let (changed, seq) = state();
        conn.execute_batch(
            "INSERT INTO placeholders(file_id, size, mtime, rotation, version, hash) VALUES (1, 1, 1, 0, 1, x'0102')",
        )
        .unwrap();
        let (stored, thumbs) = state();
        assert_eq!((stored, thumbs), (meta_seq(), seq), "stored: the file is changed, its thumbnails are not");
        assert!(stored > changed);
        conn.execute_batch("UPDATE placeholders SET hash = x'0304' WHERE file_id = 1").unwrap();
        let (replaced, thumbs) = state();
        assert_eq!((replaced, thumbs), (meta_seq(), seq), "replaced: the same");
        assert!(replaced > stored);
        conn.execute_batch("DELETE FROM placeholders WHERE file_id = 1").unwrap();
        let (removed, thumbs) = state();
        assert_eq!((removed, thumbs), (meta_seq(), seq), "removed: the same");
        assert!(removed > replaced);
    }

    under_both_rules!(
        a_placeholder_stamps_its_file_as_changed_and_not_its_thumbnails,
        a_placeholder_stamps_its_file_as_changed_and_not_its_thumbnails_windows,
        a_placeholder_stamps_its_file_as_changed_and_not_its_thumbnails_posix
    );

    fn triggers(conn: &Connection) -> Vec<String> {
        conn.prepare("SELECT name FROM sqlite_schema WHERE type = 'trigger' ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// The stored text of each macro the schema's SQL shares with the runtime statements contains the macro's expansion,
    /// whitespace-normalised: a change to a macro that the baseline keeps as text is seen here.
    #[test]
    fn the_macros_in_the_stored_text_are_the_ones_the_code_uses() {
        fn normalized(text: &str) -> String {
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        }
        let stored = normalized(BASELINE);
        let expansions = [
            ("stale!", stale!()),
            ("next_seq!", next_seq!()),
            ("seq!", seq!()),
            ("live_failures!", live_failures!()),
            // A bare code is in any text: asserted where the view compares it.
            ("kind_video!", concat!("f.kind = ", pg_model::kind_video!(), " THEN")),
            ("write_rating!", pg_model::write_rating!()),
            ("write_rotation!", pg_model::write_rotation!()),
        ];
        for (name, text) in expansions {
            assert!(stored.contains(&normalized(text)), "{name} expands to {text:?}, not in the stored text");
        }
        // `kept_events!()` is a number in the notices trigger's LIMIT, not a fragment: asserted in that context.
        assert!(stored.contains(&format!("WHERE key IS NULL) - {}))", kept_events!())), "kept_events!() context");
        // The pairing version's seed is the baseline's literal, which the registry's value must equal (checked at compile
        // time, beside `BASELINE_SCHEMA`): the stored text carries it.
        assert!(stored.contains(&format!("'pairing_version', {})", pg_model::versions::PAIRING_VERSION)));
    }

    /// D21: the temporary folder is accepted by a connection and reads back non-empty. The setting is process-wide, and the
    /// catalog tests open catalogs on parallel threads, so the value itself is not asserted here.
    #[test]
    fn the_temporary_folder_is_set_on_a_connection() {
        let dir = pg_testkit::run_folder("scratch_catalog", "temp-directory").unwrap();
        let folder = dir.join("sqlite");
        std::fs::create_dir_all(&folder).unwrap();
        let conn = Connection::open_in_memory().unwrap();
        set_temp_directory(&conn, &folder).unwrap();
        let read: String = conn.query_row("PRAGMA temp_store_directory", [], |r| r.get(0)).unwrap();
        assert!(!read.is_empty());
    }
}
