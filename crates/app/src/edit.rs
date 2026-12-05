//! What the user changes about a file: its rating, verdict, fix mark and border mark. Turns are in `library.rs` (they
//! go through the writer). A rating is written into the file too, unless the app's preferences say the catalog only
//! (`write_back`); a verdict and a fix mark stay in the catalog.

use std::sync::Arc;

use pg_model::ids::FileId;
use pg_model::rating::Rating;
use pg_model::verdict::Verdict;

use crate::catalogs::Catalogs;
use crate::error::Result;
use crate::library::LibraryService;
use crate::prefs::PrefStore;

/// The edits of a file's rating, verdict, fix mark and border mark.
pub struct Edit {
    catalogs: Arc<Catalogs>,
    prefs: Arc<PrefStore>,
    library: Arc<LibraryService>,
}

impl Edit {
    pub(crate) fn new(catalogs: Arc<Catalogs>, prefs: Arc<PrefStore>, library: Arc<LibraryService>) -> Edit {
        Edit { catalogs, prefs, library }
    }

    /// Set (or clear) a file's rating, and queue it for the file when write-back is on.
    pub fn rate(&self, file_id: FileId, rating: Option<Rating>) -> Result<()> {
        let write_back = self.prefs.get().write_back;
        self.catalogs.with_catalog(|c| c.set_rating(file_id, rating, write_back))?;
        self.library.wake_writer();
        Ok(())
    }

    /// Mark (or unmark) a file's borders as ones to keep (the cropping job reads the mark).
    pub fn set_border_mark(&self, file_id: FileId, marked: bool) -> Result<()> {
        self.catalogs.with_catalog(|c| c.set_border_mark(file_id, marked))
    }

    /// Give a file its verdict, or clear it (`None`). The catalog keeps it: the file is not written, no writer wakes.
    pub fn set_verdict(&self, file_id: FileId, verdict: Option<Verdict>) -> Result<()> {
        self.catalogs.with_catalog(|c| c.set_verdict(file_id, verdict))
    }

    /// Mark (or unmark) a file as needing work. The catalog keeps the mark; the file is not written.
    pub fn set_fix(&self, file_id: FileId, marked: bool) -> Result<()> {
        self.catalogs.with_catalog(|c| c.set_fix(file_id, marked))
    }
}
