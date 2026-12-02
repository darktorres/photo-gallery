//! A transaction on the catalog ([`Tx`]), which hands out the writers of the scan, the import, the borders, the pairing and
//! the failure ledger, so a batch of their writes commits together.

use pg_model::ids::ScanId;
use pg_model::rules::{Path as RulePath, PathRules};

use crate::core::Catalog;
use crate::error::Result;
use crate::seen_count::{Marks, SeenCount};
use crate::transaction::{WriteTx, write_transaction};
use crate::writers::{AnalysisWriter, BordersWriter, LedgerWriter, PairsWriter, PlaceholderWriter, ScanWriter};

/// A transaction on the catalog. It hands out the writers of the scan, the import, the borders and the failure
/// ledger, so a batch of their writes commits together, with `commit`.
pub struct Tx<'c> {
    inner: WriteTx<'c>,
    rules: PathRules,
    /// The walk's marks this transaction has made: they join the connection's count when it commits, and not otherwise.
    marks: Marks,
    /// The connection's count of its walk's marks.
    seen: &'c SeenCount,
}

impl Catalog {
    /// Begin a transaction on the catalog (see [`Tx`]).
    pub fn tx(&mut self) -> Result<Tx<'_>> {
        Ok(Tx { inner: write_transaction(&self.conn)?, rules: self.rules, marks: Marks::default(), seen: &self.seen })
    }
}

impl Tx<'_> {
    /// The writer of the scan `scan` of `root`, in this transaction. Making it renews the walk's lease (the heartbeat
    /// of each batch the walk writes), which must still be the walk's ([`crate::error::Error::RootRemoved`],
    /// [`crate::error::Error::LeaseLost`]), and resolves the library folder that holds `root`, once, for the folder ledger.
    pub fn scan_writer(&self, scan: ScanId, root: &RulePath) -> Result<ScanWriter<'_>> {
        ScanWriter::new(&self.inner, scan, self.rules, root, &self.marks)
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

    /// Commit what was written through this transaction's writers. The walk's marks they made are counted once it has
    /// committed (a transaction that fails or is dropped counts none).
    pub fn commit(self) -> Result<()> {
        let Tx { inner, marks, seen, .. } = self;
        inner.commit()?;
        seen.add(&marks);
        Ok(())
    }
}
