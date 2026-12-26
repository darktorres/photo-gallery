//! A walk's lease of the folder it walks ([`ScanLease`], which `Catalog::begin_scan` takes), and the release of its
//! hold in the catalog. The walk's other methods are in the modules of their concern (`seen` for the identity set and
//! the probes, `roots` for the folder's rows and the sweeps, `pair` for the pairing), each an `impl ScanLease` there.

use std::cell::Cell;
use std::ops::{Deref, DerefMut};

use rusqlite::Connection;

use pg_dbfile::any_rows;
use pg_model::ids::{FileIdentity, ScanId};
use pg_model::location::Location;
use pg_model::name::Name;

use crate::core::Catalog;
use crate::error::Result;
use crate::lease::HeldLease;
use crate::seen_count::SeenCount;
use crate::types::{FolderRows, Prior};

/// A walk's lease of the folder it walks, which [`Catalog::begin_scan`] takes: while it holds, no other walk of a
/// folder that overlaps it begins (one is inside the other), in this process or another, so two walks never interleave
/// their writes. The walk renews it with each write transaction (the transactions' `scan_writer`, the pairing's batches
/// and the missing marks', [`ScanLease::pair_after_scan`] and [`ScanLease::mark_missing`]), and with [`ScanLease::renew`] while
/// it waits; a lease with no heartbeat for `SCAN_LEASE_SECS` is taken to be a crashed walk's, and expires. Removing
/// the library folder takes the leases of the walks under it (`Catalog::remove_root`). Each of the walk's write
/// transactions begins with the heartbeat, which must find the lease: one that doesn't writes nothing, and fails as
/// [`crate::error::Error::RootRemoved`] or [`crate::error::Error::LeaseLost`].
///
/// It is released at the end of a complete walk, in [`ScanLease::mark_missing`]'s last transaction, or by
/// [`ScanLease::release`], and in any case when it is dropped (a stop, an error or a panic leaves through here). It
/// borrows the catalog and is used as it: the walk reads and writes through the lease.
pub struct ScanLease<'c> {
    catalog: &'c mut Catalog,
    scan: ScanId,
    /// The folder walked.
    root: Location,
    /// The catalog had no files when the walk began (a first import), as [`ScanLease::set_aside_indexes`] found it: the
    /// walk then reads no row by identity for a name new to an inline folder ([`ScanLease::prior_states`], row L) and
    /// probes no entry of a relist (`ScanLease::probe`, row R2). Not set on a walk that continues a first import: the
    /// rows an earlier walk wrote are older than this walk's listings, so their priors are read.
    pub(crate) began_empty: Cell<bool>,
}

impl<'c> ScanLease<'c> {
    pub(crate) fn new(catalog: &'c mut Catalog, scan: ScanId, root: Location) -> ScanLease<'c> {
        ScanLease { catalog, scan, root, began_empty: Cell::new(false) }
    }

    /// The rows the walk's batch compares the files of a folder with ([`Catalog::prior_states`]). On a walk that began on
    /// a catalog with no files, the rows by identity are not read: the only rows there are now are the walk's own (the
    /// other names of hard links, which a batch stages without a prior) and those another writer made since, and for
    /// either `None` is the answer that never overwrites a row (the file is only marked seen, and the next walk records
    /// it). The batch's own lookup in its transaction (`ScanWriter::record_file`) still finds every row
    /// (L in `docs/reference/FIRST_IMPORT.md`: a first import read each new file's identity twice, both misses).
    pub fn prior_states(&self, rows: &FolderRows, listed: &[(FileIdentity, &Name)]) -> Result<Vec<Option<Prior>>> {
        self.catalog.prior_states_with(rows, listed, !self.began_empty.get())
    }

    /// The walk's `scans` row, which its writes are stamped with.
    pub fn id(&self) -> ScanId {
        self.scan
    }

    /// The folder the walk walks.
    pub fn root(&self) -> &Location {
        &self.root
    }

    /// The walk is alive: its heartbeat is now. One short write, outside any transaction of the walk's. A lease that
    /// is gone (its folder removed from the library, or expired and taken by another walk) is
    /// [`crate::error::Error::RootRemoved`] or [`crate::error::Error::LeaseLost`]: the walk can no longer tell that it is alone.
    pub fn renew(&self) -> Result<()> {
        self.held().hold(&self.catalog.conn)
    }

    /// The check of this lease that each of the walk's write transactions begins with ([`HeldLease::hold`]).
    pub(crate) fn held(&self) -> HeldLease<'_> {
        HeldLease { scan: self.scan, rules: self.catalog.rules, root: &self.root }
    }

    /// Give the lease back now, with the error if it can't be (dropping it gives it back too, but says nothing).
    pub fn release(self) -> Result<()> {
        release_lease(&self.catalog.conn, &self.catalog.seen, self.scan)
    }
}

impl Deref for ScanLease<'_> {
    type Target = Catalog;

    fn deref(&self) -> &Catalog {
        &*self.catalog
    }
}

impl DerefMut for ScanLease<'_> {
    fn deref_mut(&mut self) -> &mut Catalog {
        &mut *self.catalog
    }
}

impl Drop for ScanLease<'_> {
    /// A lease that can't be given back now (the catalog locked past the busy timeout) expires in `SCAN_LEASE_SECS`, and
    /// refuses other walks of its folder until then: the log says why.
    fn drop(&mut self) {
        if let Err(error) = release_lease(&self.catalog.conn, &self.catalog.seen, self.scan) {
            tracing::warn!(scan = self.scan.get(), %error, "a walk's lease was not given back: it stays until it expires");
        }
    }
}

/// Give back the lease of walk `scan`, on `conn` (whose walk's count is `seen`); nothing is written when it is gone
/// already (a complete walk gave it back in its last transaction).
pub(crate) fn release_lease(conn: &Connection, seen: &SeenCount, scan: ScanId) -> Result<()> {
    // The walk's rows seen go with its lease: the next walk starts with none. A clear of a set of one row per file the
    // walk saw (empty after a complete walk, whose last transaction cleared it), named for the watchdog.
    {
        let _statement = pg_span::in_statement("DELETE FROM temp.scan_seen (release)");
        any_rows(conn.execute("DELETE FROM temp.scan_seen", [])?);
    }
    seen.reset();
    let _statement = pg_span::in_statement("DELETE FROM scan_leases (release)");
    let held: bool = conn
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM scan_leases WHERE id = ?1)")?
        .query_row([scan.get()], |r| r.get(0))?;
    if held {
        // Another process may take the lease between the look and this, when it has expired.
        any_rows(conn.prepare_cached("DELETE FROM scan_leases WHERE id = ?1")?.execute([scan.get()])?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use pg_model::ids::FileIdentity;
    use pg_model::media::Ext;
    use pg_model::name::Name;
    use pg_model::rules::PathRules;

    use crate::core::Catalog;
    use crate::seen::Probe;
    use crate::test_support::{begin, lease, p, scanned, versions};
    use crate::types::ScannedFile;

    const RULES: PathRules = pg_platform::native::PATH_RULES;

    /// A first import's relist reads nothing per entry (row R2): where a probe that reads finds the listed file's row and
    /// says it is unchanged, the walk that began on an empty catalog answers `Changed` with no prior, so it read no row
    /// (the batch's lookup decides). A walk that did not begin empty reads.
    #[test]
    fn a_first_imports_probe_reads_no_row() {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), RULES).unwrap();
        let root = p(RULES, r"D:\x");
        let scan = begin(&mut c, &root);
        assert!(scanned(&mut c, scan, "a.jpg", 10, 100), "the file is recorded");
        let walk = lease(&mut c, scan, &root);
        let relist = walk.relist(&root).unwrap();
        let name = Name::from("a.jpg");
        let listed = ScannedFile {
            identity: FileIdentity::new(1, 7),
            name: &name,
            ext: Ext::of_name("a.jpg").unwrap(),
            size: 10,
            mtime: 100,
            created: None,
            prior: None,
        };
        assert!(matches!(walk.probe(&relist, &listed).unwrap(), Probe::Unchanged(_)), "a probe that reads finds it");
        walk.began_empty.set(true);
        assert_eq!(walk.probe(&relist, &listed).unwrap(), Probe::Changed { prior: None }, "nothing read");
    }
}
