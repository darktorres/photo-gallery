//! What a catalog connection is for (BOUNDED_MEMORY_PLAN D3). Every connection the catalog opens says its [`Role`], so the
//! verification harness can label its census and the authorizer can allow its statements. Each role starts with a fixed
//! page cache: a constant chosen for speed, not a share of a budget and not derived from installed RAM (§1.2). The
//! cache is set when the connection opens and changes only where its holder asks (the grid reader, the pairing pass, and
//! a walk, which holds a larger one for its run: `pg_scan::WALK_CACHE`).

use pg_model::bytes::ByteUnits;

/// What a connection is for. The catalog's connections (`Catalog::open`, `Catalog::reader`) each take one; the thumbnail
/// cache's own connections (`pg_thumbcache`) are named here too, so the census has one list of roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    /// The application's own handle on the catalog, the one its window reads and its writes go through.
    Keeper,
    /// A pooled connection that makes short reads and writes on the application's threads (`Catalogs::with_catalog` in the
    /// app: the image providers' fetches, the mount records' volume names, the views' checkpoint).
    Pool,
    /// A long grid or facet read on a connection of its own (`Catalog::reader`), which gives its pages back after each read.
    Grid,
    /// The inbox's reads and writes.
    Inbox,
    /// One background lane (one per physical drive) running its passes.
    Lane,
    /// The background coordinator: lane scheduling and the services that park lanes. The jobs that run beside it on
    /// threads of their own open with their own roles ([`Role::Removal`], [`Role::Crop`], [`Role::Upgrade`]).
    Coordinator,
    /// The crop and cut jobs (`pg_crop`): their reads of the files to save or cut, the cut's presence check (on a
    /// connection of its own), and their writes.
    Crop,
    /// The PDQ pairing pass's reads and its writes (`pg_import::pairs`).
    Pairing,
    /// The preparation at startup (`Catalog::prepare`), while it brings the catalog to this build.
    Prepare,
    /// The rebuild's phases (`rebuild`): the copy, verify and derive phases use the larger cache; its index phase raises
    /// it further (`rebuild`, step 2.2).
    Rebuild,
    /// The version recomputes' steps (`upgrade`, step 2.5).
    Upgrade,
    /// A root removal's hide and delete steps (`removal`, step 3.4): the removal job's connections (the hide job, the
    /// delete job, the startup sweep of the cache's orphans, and the park of the removals an earlier run left).
    Removal,
    /// The roots reader (`roots`): the folder and file listings a scan compares against.
    RootsReader,
    /// The name index's feeder (`names.sqlite`, BOUNDED_MEMORY_PLAN step 7.16, not built yet). Not the volume names the
    /// mount records write (`name_volume`): those go through the app's pool ([`Role::Pool`]).
    Names,
    /// The journal watch's read-only reader (step 3.9). It never writes.
    Watch,
    /// The thumbnail cache's writer (`pg_thumbcache`).
    ThumbWriter,
    /// The thumbnail cache's reader (`pg_thumbcache`).
    ThumbReader,
}

/// The page cache of the grid reader, in bytes: the reads of a grid touch most of the catalog (`app::reader`).
const GRID_CACHE: u64 = 256 * u64::MIB;
/// The page cache of the rebuild's copy, verify and derive phases, in bytes (its index phase raises it: step 2.2).
const REBUILD_CACHE: u64 = 64 * u64::MIB;
/// The page cache of the pairing pass, the preparation and the thumbnail writer's writes, in bytes.
const WRITE_CACHE: u64 = 16 * u64::MIB;
/// The page cache of a read of the roots, in bytes: the listings are read one folder at a time.
const ROOTS_CACHE: u64 = 2 * u64::MIB;
/// The page cache of every other role, in bytes, and what each connection has until its role's is set
/// (`schema::apply_settings`).
pub(crate) const DEFAULT_CACHE: u64 = 8 * u64::MIB;

impl Role {
    /// The page cache this role's connection starts with, in bytes.
    pub const fn cache_size(self) -> u64 {
        match self {
            Role::Grid => GRID_CACHE,
            Role::Rebuild => REBUILD_CACHE,
            Role::Pairing | Role::Prepare | Role::ThumbWriter => WRITE_CACHE,
            Role::RootsReader => ROOTS_CACHE,
            Role::Keeper
            | Role::Pool
            | Role::Inbox
            | Role::Lane
            | Role::Coordinator
            | Role::Crop
            | Role::Upgrade
            | Role::Removal
            | Role::Names
            | Role::Watch
            | Role::ThumbReader => DEFAULT_CACHE,
        }
    }

    /// Whether the role's connection may write. The census and the authorizer read this; a `Watch` or a `Grid` reader
    /// is read-only by construction.
    pub const fn writes(self) -> bool {
        !matches!(self, Role::Grid | Role::Watch | Role::ThumbReader | Role::RootsReader)
    }

    /// The role's name in the census and in log lines.
    pub const fn key(self) -> &'static str {
        match self {
            Role::Keeper => "keeper",
            Role::Pool => "pool",
            Role::Grid => "grid",
            Role::Inbox => "inbox",
            Role::Lane => "lane",
            Role::Coordinator => "coordinator",
            Role::Crop => "crop",
            Role::Pairing => "pairing",
            Role::Prepare => "prepare",
            Role::Rebuild => "rebuild",
            Role::Upgrade => "upgrade",
            Role::Removal => "removal",
            Role::RootsReader => "roots-reader",
            Role::Names => "names",
            Role::Watch => "watch",
            Role::ThumbWriter => "thumb-writer",
            Role::ThumbReader => "thumb-reader",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Role;
    use pg_model::bytes::ByteUnits;

    #[test]
    fn every_role_has_a_cache_and_a_name() {
        let all = [
            Role::Keeper,
            Role::Pool,
            Role::Grid,
            Role::Inbox,
            Role::Lane,
            Role::Coordinator,
            Role::Crop,
            Role::Pairing,
            Role::Prepare,
            Role::Rebuild,
            Role::Upgrade,
            Role::Removal,
            Role::RootsReader,
            Role::Names,
            Role::Watch,
            Role::ThumbWriter,
            Role::ThumbReader,
        ];
        let mut keys: Vec<&str> = all.iter().map(|r| r.key()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), all.len(), "role names are distinct");
        assert!(all.iter().all(|r| r.cache_size() >= 2 * u64::MIB));
    }

    #[test]
    fn readers_do_not_write() {
        assert!(!Role::Grid.writes());
        assert!(!Role::Watch.writes());
        assert!(Role::Lane.writes());
        assert!(Role::Keeper.writes());
    }
}
