//! The catalog connections: the keeper (opened first, kept for the app's life, closed last) and a bounded pool that the
//! image and read work borrows from. Every connection is to the one catalog file, opened under the native rules.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use pg_catalog::{Catalog, Role};
use pg_model::location::{Location, ShowLocation};
use pg_platform::mounts::{MountTable, Mounts};

use crate::error::{Error, Result};
use crate::pool::Pool;

/// Idle catalog connections kept for the next borrower; more are closed when returned.
const KEEP_CATALOGS: usize = 4;

/// The path the file at `location` is opened by where `mounts` puts its volume (`pg_platform::names::disk_path`): the
/// catalogs are opened under the native rules (`with_catalog`), so their paths are the native ones. A file that can't be
/// opened now is the original's failure, worded by its [`pg_platform::mounts::Reachability`]: not connected, unreadable, or the drives not read
/// yet.
pub(crate) fn path_of(mounts: &MountTable, location: &Location) -> Result<PathBuf> {
    let Some(full) = mounts.full(location) else {
        // `reachability` checks the same mounts, so a missing full path is never `Reachable`.
        let why = mounts.reachability(location).reason(&mounts.show(location)).unwrap_or_default();
        return Err(Error::Original(why));
    };
    Ok(pg_platform::names::disk_path(pg_platform::native::PATH_RULES, &full))
}

/// The catalog connections of the app, and where the volumes their locations are on are mounted.
pub struct Catalogs {
    path: PathBuf,
    /// The connection opened first, kept for the app's life; closed last at shutdown.
    keeper: Mutex<Option<Catalog>>,
    pool: Pool<Catalog>,
    /// Where the volumes are mounted: the catalog's locations are opened by it.
    mounts: Arc<Mounts>,
    /// `true` until [`Catalogs::close`]. A borrower holds it for read while it uses a connection, so `close` (which takes it
    /// for write) waits for the borrowers running, and the connections they return are closed with the pool; a borrower
    /// that starts after `close` is refused, because the pool would open the catalog again.
    open: RwLock<bool>,
}

impl Catalogs {
    /// The connections around `keeper`, which is open on the catalog at `path`; its locations are opened where `mounts`
    /// puts them.
    pub(crate) fn new(path: PathBuf, keeper: Catalog, mounts: Arc<Mounts>) -> Catalogs {
        Catalogs {
            path,
            keeper: Mutex::new(Some(keeper)),
            pool: Pool::new(KEEP_CATALOGS),
            mounts,
            open: RwLock::new(true),
        }
    }

    /// Where the volumes are mounted.
    pub fn mounts(&self) -> &Arc<Mounts> {
        &self.mounts
    }

    /// The path the file at `location` is opened by now ([`path_of`] with the mounts as they are).
    pub(crate) fn path_of(&self, location: &Location) -> Result<PathBuf> {
        path_of(&self.mounts.table(), location)
    }

    /// Run `f` with a catalog connection: an idle one, or one opened for it (and kept for the next borrower, up to a few).
    /// The window's reads do not come here: they go to the point lane (`Point`), which keeps its own connection. A pooled
    /// connection opens as [`Role::Pool`] (the keeper is the one above), and its `catalog.open` names the pool as caller.
    pub(crate) fn with_catalog<R>(&self, f: impl FnOnce(&Catalog) -> pg_catalog::Result<R>) -> Result<R> {
        let open = self.open.read().unwrap_or_else(PoisonError::into_inner);
        if !*open {
            return Err(Error::Failed("the catalog is closed".to_string()));
        }
        let open_one = || {
            Catalog::open_for(&self.path, pg_platform::native::PATH_RULES, Role::Pool, "app.pool").map_err(Error::from)
        };
        self.pool.with(open_one, |c| f(c).map_err(Error::from))
    }

    /// Close the pooled connections, then the keeper, so the last connection to the file deletes its WAL. Returns the
    /// keeper's error when it could not close (the pooled connections' errors are not reported). After this every
    /// [`Catalogs::with_catalog`] is refused.
    ///
    /// `job_running`: the library's job outlived its stop and still has its own connections open. Each close's merge would
    /// then wait out the busy timeout on the job's readers and still not finish (IMPORT_FAILURES row B), so the
    /// connections are dropped without it, and the log is merged by the job's own end or at the next open. Said once
    /// (`catalog.close`, info).
    pub(crate) fn close(&self, job_running: bool) -> Option<pg_catalog::Error> {
        let mut open = self.open.write().unwrap_or_else(PoisonError::into_inner);
        *open = false;
        if job_running {
            let pooled = self.pool.drain().len();
            let keeper = self.keeper.lock().unwrap_or_else(PoisonError::into_inner).take().is_some();
            tracing::info!(
                pooled,
                keeper,
                "catalog.close: the job is still running, so the connections closed without merging the log (the merge \
                 would wait on the job's connections); the next open merges it"
            );
            return None;
        }
        for catalog in self.pool.drain() {
            if let Err(e) = catalog.close() {
                pg_platform::diag::failure("pooled_catalog_not_closed", &e.to_string());
            }
        }
        let keeper = self.keeper.lock().unwrap_or_else(PoisonError::into_inner).take()?;
        keeper.close().err()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use pg_platform::native::PATH_RULES;

    use super::*;

    // A close beside a job that outlived its stop does not wait on the job's connection for a merge it could not finish: it
    // returns well within the busy timeout the merge would wait out, borrows are refused after it, and what was written is
    // kept (the log is merged at the next open).
    #[test]
    fn a_close_beside_a_running_job_does_not_wait_on_its_connections() {
        let (dir, layout) = crate::test_support::catalog_home("close-beside-job");
        let path = layout.catalog_path();
        let mounts = pg_platform::mounts::Mounts::fixed(MountTable::empty(PATH_RULES));
        let keeper = Catalog::open_for(&path, PATH_RULES, Role::Pool, "test.keeper").unwrap();
        let catalogs = Catalogs::new(path.clone(), keeper, mounts);
        catalogs.with_catalog(|c| c.add_root(&Location::volume_root(7)).map(|_| ())).unwrap();
        // The job's connection holds a read snapshot: a truncate merge would wait for it to end.
        let job = pg_catalog::fixture::open_raw(&path, PATH_RULES).unwrap();
        job.execute_batch("BEGIN; SELECT count(*) FROM volumes;").unwrap();
        let began = Instant::now();
        assert!(catalogs.close(true).is_none(), "the close beside the job reports nothing to the user");
        // Half the catalog's busy timeout (5 s), which the merge would wait out on the job's snapshot.
        assert!(
            began.elapsed() < std::time::Duration::from_millis(2500),
            "the close did not wait on the job: {:?}",
            began.elapsed()
        );
        assert!(catalogs.with_catalog(|c| c.volume_records()).is_err(), "the closed catalog refuses a borrow");
        job.execute_batch("COMMIT;").unwrap();
        drop(job);
        let reopened = Catalog::open_for(&path, PATH_RULES, Role::Pool, "test.reopen").unwrap();
        assert!(reopened.volume_records().unwrap().iter().any(|r| r.serial == 7), "the write is kept");
        reopened.close().unwrap();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }
}
