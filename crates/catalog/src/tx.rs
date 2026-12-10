//! A transaction on the catalog ([`Tx`]), which hands out the writers of the scan, the import, the borders, the pairing and
//! the failure ledger, so a batch of their writes commits together.

use std::cell::RefCell;

use pg_model::ids::ScanId;
use pg_model::location::Location;
use pg_model::rules::PathRules;
use pg_span::Class;

use crate::batch::background_transaction;
use crate::core::Catalog;
use crate::error::Result;
use crate::seen_count::{Marks, SeenCount};
use crate::transaction::WriteTx;
use crate::writers::{AnalysisWriter, BordersWriter, LedgerWriter, PairsWriter, PlaceholderWriter, ScanWriter, Stage};

/// The write of a scan batch's staged new rows at its commit (`writers::flush_staged`: the stage's multi-row inserts into
/// `temp.scan_new`, then an `INSERT … SELECT` per table with the triggers it fires, and the walk's marks of the new rows),
/// credited to the nearest scope as the walk's other batch steps are. A nested step: it runs inside the walk's
/// `scan.batch_flush` (this write and the commit after it, `catalog.tx.commit`), so it has a name of its own, which a
/// summary does not add to that one's.
const CLASS_BATCH_FLUSH: Class = Class::nested("scan.flush_staged").rollup();

/// A transaction on the catalog. It hands out the writers of the scan, the import, the borders and the failure
/// ledger, so a batch of their writes commits together, with `commit`.
pub struct Tx<'c> {
    inner: WriteTx<'c>,
    rules: PathRules,
    /// The walk's marks this transaction has made: they join the connection's count when it commits, and not otherwise.
    /// They carry whether the transaction writes the walk's new rows settled (`seen_count`).
    marks: Marks,
    /// The connection's count of its walk's marks.
    seen: &'c SeenCount,
    /// The new rows the scan writers staged ([`Stage`], held in memory: one batch's), which `commit` writes first.
    stage: RefCell<Stage>,
}

impl Catalog {
    /// Begin a transaction on the catalog (see [`Tx`]). Its writers are the background passes' (the walk, the import, the
    /// borders, the placeholders), so it begins as a background batch: the WAL held under its ceiling first
    /// (`batch::background_transaction`, D18).
    pub fn tx(&mut self) -> Result<Tx<'_>> {
        Ok(Tx {
            inner: background_transaction(&self.conn)?,
            rules: self.rules,
            marks: Marks::of_walk(&self.seen),
            seen: &self.seen,
            stage: RefCell::new(Stage::default()),
        })
    }
}

impl Tx<'_> {
    /// The writer of the scan `scan` of `root`, in this transaction. Making it renews the walk's lease (the heartbeat
    /// of each batch the walk writes), which must still be the walk's ([`crate::error::Error::RootRemoved`],
    /// [`crate::error::Error::LeaseLost`]), and resolves the library folder that holds `root`, once, for the folder ledger.
    pub fn scan_writer(&self, scan: ScanId, root: &Location) -> Result<ScanWriter<'_>> {
        ScanWriter::new(&self.inner, scan, self.rules, root, &self.marks, &self.stage)
    }

    /// The tests' oracle of the scan writer's commit: this transaction writes its staged rows, and marks them, row by row
    /// (`Stage::row_by_row`).
    #[cfg(test)]
    pub(crate) fn row_by_row(&self) {
        self.stage.borrow_mut().row_by_row();
    }

    /// The writer of the failure ledger, in this transaction: what a batch failed on is stored with what it made, or
    /// neither.
    pub fn ledger_writer(&self) -> LedgerWriter<'_> {
        LedgerWriter::new(&self.inner)
    }

    /// The writer of the analyses, in this transaction. `import` is the build's IMPORT_VERSION (`Versions::import`),
    /// which the failures it stores are made against.
    pub fn analysis_writer(&self, import: i64) -> Result<AnalysisWriter<'_>> {
        AnalysisWriter::new(&self.inner, import)
    }

    /// The writer of the placeholders, in this transaction.
    pub fn placeholder_writer(&self) -> Result<PlaceholderWriter<'_>> {
        PlaceholderWriter::new(&self.inner)
    }

    /// The writer of the borders, in this transaction.
    pub fn borders_writer(&self) -> Result<BordersWriter<'_>> {
        BordersWriter::new(&self.inner)
    }

    /// The writer of the pairing pass, in this transaction.
    pub fn pairs_writer(&self) -> Result<PairsWriter<'_>> {
        Ok(PairsWriter::new(&self.inner))
    }

    /// Commit what was written through this transaction's writers, the scan writer's staged new rows first
    /// (`writers::flush_staged`: a dropped transaction takes them back with the rest). The walk's marks they made are
    /// counted once it has committed (a transaction that fails or is dropped counts none).
    pub fn commit(self) -> Result<()> {
        let Tx { inner, marks, seen, stage, .. } = self;
        let stage = stage.into_inner();
        if !stage.is_empty() {
            let _flush = pg_span::tally_timer(CLASS_BATCH_FLUSH);
            let _statement = pg_span::in_statement("scan.flush_staged");
            crate::writers::flush_staged(&inner, &marks, &stage)?;
        }
        drop(stage);
        inner.commit()?;
        seen.add(&marks);
        Ok(())
    }
}
