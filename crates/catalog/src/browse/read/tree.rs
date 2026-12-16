//! The folder tree's rows, read from the catalog: the tree itself is `pg_model::tree`'s (its nodes in key order,
//! built by its `TreeBuilder` from the folders' rows).

use crate::core::Catalog;
use crate::error::{Error, Result};
use pg_model::tree::{FolderTree, TreeBuilder};

/// The present links of each folder, the rejected ones included: the tree counts what is on disk, while the grid's list
/// leaves the rejects out under the hide rule (`Query::hides_rejected`). The count is the folder's own
/// (`folders.present`, kept exact by the `folders_present_*` triggers), so no link is read: one pass over the folders in
/// id order, and each one's place and its volume's serial. `CROSS JOIN` pins that order (with no statistics the planner
/// could start from the volumes).
pub(super) const FOLDER_COUNTS: &str = "SELECT fo.id, fo.path, fo.present, v.serial
    FROM folders fo CROSS JOIN volumes v ON v.id = fo.volume WHERE fo.present > 0";

/// What the tree's strings take at most: every folder's row, path bytes and components (separators + 1), from one pass
/// over the `folders` table (the same rows [`FOLDER_COUNTS`] reads next: 559,138 of them were read in 0.38 s). The tree
/// has the folders with present files: no more rows, and no more path bytes than their paths (a key adds a byte per
/// component, and lower case rarely lengthens one). The separator is bound (`?1`, the rules' separator as text): a stored
/// path has it as a byte at each component boundary; the replace reads the path as text, which is only a size hint.
pub(super) const FOLDER_SIZES: &str = "SELECT count(*), coalesce(sum(length(path)), 0),
    coalesce(sum(length(path) - length(CAST(replace(CAST(path AS TEXT), ?1, '') AS BLOB))), 0) + count(*)
    FROM folders";

impl Catalog {
    /// The merged tree of every folder holding present files, with their ancestors, built under the catalog's rules.
    pub fn folder_tree(&self) -> Result<FolderTree> {
        let conn = &self.conn;
        let rules = self.rules();
        let (folders, bytes, components): (usize, usize, usize) =
            conn.query_row(FOLDER_SIZES, [rules.sep().to_string()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let mut stmt = conn.prepare(FOLDER_COUNTS)?;
        let mut rows = stmt.query([])?;
        let mut builder = TreeBuilder::with_capacity(rules, folders, bytes, components);
        while let Some(r) = rows.next()? {
            let place: Vec<u8> = r.get(1)?;
            let folder = crate::types::stored_location(rules, r.get(3)?, &place)?;
            builder.add(r.get(0)?, &folder, r.get(2)?).map_err(Error::bare)?;
        }
        Ok(builder.build())
    }
}
