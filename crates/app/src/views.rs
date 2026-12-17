//! Where the grid looks and in what order: the session's listing (the folder shown, with or without its subfolders, the
//! sort, and the filter bar's query), and the saved views (a rating app's bookmarks). The listing is remembered for the
//! next start; a view is a listing with a name.
//!
//! The saved views are held in memory: the app reads them once, as it opens, and a save or a delete
//! updates what is held as it writes the catalog. Reading a view is a lookup in memory, so the window never reads the
//! catalog for one. A read that failed is held as its text: no view is then held, and the views say so.

use std::sync::{Arc, Mutex, PoisonError};

use pg_model::bytes::ByteUnits;
use pg_model::query::{Query, Sort};
use pg_model::view::{Listing, SavedView};
use pg_query::from_json;

use crate::catalogs::Catalogs;
use crate::error::{Error, Result};

/// The WAL size above which a session save checkpoints it (4 MiB, about 1,000 small commits). Below it a save costs one
/// page of WAL and nothing else.
pub(crate) const WAL_CHECKPOINT_OVER: u64 = 4 * u64::MIB;

/// A filter query from its JSON (the command line's `--query=`). Text that doesn't read is an error, for the caller to report.
pub fn query_from_json(json: &str) -> serde_json::Result<Query> {
    from_json(json)
}

/// A sort from its JSON (the command line's `--sort=`). Text that doesn't read is an error, for the caller to report.
pub fn sort_from_json(json: &str) -> serde_json::Result<Sort> {
    from_json(json)
}

/// The listing and the saved views: the listing in the catalog, the views held in memory (see the module comment).
pub struct Views {
    catalogs: Arc<Catalogs>,
    /// The saved views, sorted by name, as the catalog had them at the last read; `Err` with the read's text when it
    /// failed. The lock is held for a lookup or a change in memory only, never across the catalog.
    held: Mutex<std::result::Result<Vec<SavedView>, String>>,
}

impl Views {
    /// The views around the catalog, holding `saved` (the app's read of them at open).
    pub(crate) fn new(catalogs: Arc<Catalogs>, saved: std::result::Result<Vec<SavedView>, String>) -> Views {
        Views { catalogs, held: Mutex::new(saved) }
    }

    /// Apply `change` to the held views, or, when none are held (the read at open failed), read them again from the
    /// catalog, which the change has just written to. A re-read that fails leaves the failure held.
    fn after_write(&self, change: impl FnOnce(&mut Vec<SavedView>)) {
        {
            let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            if let Ok(views) = held.as_mut() {
                change(views);
                return;
            }
        }
        let read = self.catalogs.with_catalog(pg_catalog::Catalog::views).map_err(|e| pg_model::notice::error_text(&e));
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = read;
    }

    /// Where the user was at the last save: the default listing where nothing was saved. A saved listing that can't be
    /// read is an error (the caller says so, and uses the default for that start only; the stored text stays).
    pub fn listing(&self) -> Result<Listing> {
        Ok(self.catalogs.with_catalog(pg_catalog::Catalog::session_listing)?.unwrap_or_default())
    }

    /// Remember the listing for the next start. A session save is a write that no round or drain checkpoints for, so the
    /// WAL is checkpointed here once it is over `WAL_CHECKPOINT_OVER` (4 MiB, section 11). The save stands either way: a
    /// checkpoint that fails is logged, not reported as a failed save.
    pub fn save_listing(&self, listing: &Listing) -> Result<()> {
        self.catalogs.with_catalog(|c| c.save_session_listing(listing))?;
        if let Err(e) = self.catalogs.with_catalog(|c| c.checkpoint_if_wal_over_by(WAL_CHECKPOINT_OVER, "app.views")) {
            tracing::warn!("the WAL wasn't checkpointed: {e:#}");
        }
        Ok(())
    }

    /// The saved views, sorted by name, as held. An error when they could not be read (the read's text).
    pub fn all(&self) -> Result<Vec<SavedView>> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        (*held).clone().map_err(Error::Failed)
    }

    /// Save (or replace) a view under its name. The held views follow the catalog's write.
    pub fn save(&self, view: &SavedView) -> Result<()> {
        self.catalogs.with_catalog(|c| c.save_view(view))?;
        self.after_write(|views| {
            views.retain(|v| v.name != view.name);
            let at = views.partition_point(|v| v.name < view.name);
            views.insert(at, view.clone());
        });
        Ok(())
    }

    /// Delete the view of this name. The held views follow the catalog's write.
    pub fn delete(&self, name: &str) -> Result<()> {
        self.catalogs.with_catalog(|c| c.delete_view(name))?;
        self.after_write(|views| views.retain(|v| v.name != name));
        Ok(())
    }

    /// The saved view by this name, if there is one (read from the held views, not the catalog).
    pub fn view(&self, name: &str) -> Result<Option<SavedView>> {
        Ok(self.all()?.into_iter().find(|v| v.name == name))
    }
}
