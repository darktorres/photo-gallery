//! The grid's entries: what a list shows of each file at each of its present links (`Entry`, 80 bytes), a single
//! entry, and a folder's entry list, filtered and sorted.

use crate::core::Catalog;
use crate::error::{Error, Result};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params_from_iter};

use super::entry::{ENTRIES_SQL, ENTRY_COLUMNS, ENTRY_SQL, FILE_JOINS, FOLDER_JOIN, entry_from_row};
use super::pieces::{Cutter, PieceSql, cut_sql};
use super::scope::{SCOPE_FROM, scope};
use super::sorted::{Sorter, key_of};
use pg_model::grid::{Entry, GridPart, GridSplit, GridTotals, ListedGrid};
use pg_model::ids::{FileId, LinkId};
use pg_model::query::{Query, Sort};
use pg_model::rules::Merged;
use pg_query::{Counted, condition, condition_without, key_sql};

impl Catalog {
    /// Read an entry again (after its file was rated or turned), keeping its place in the list. `None` if it is gone.
    pub fn grid_entry(&self, link: LinkId) -> Result<Option<Entry>> {
        let conn = &self.conn;
        Ok(conn.prepare_cached(ENTRY_SQL)?.query_row([link.get()], entry_from_row).optional()?)
    }

    /// Read these files' entries again, in one read (after their files were turned): the entries of their present links
    /// that the catalog still has, in no particular order (each entry names its link and its file).
    pub fn grid_entries(&self, file_ids: &[FileId]) -> Result<Vec<Entry>> {
        let ids: Vec<i64> = file_ids.iter().map(|id| id.get()).collect();
        let json = serde_json::to_string(&ids).map_err(Error::bare)?;
        let conn = &self.conn;
        let mut stmt = conn.prepare_cached(ENTRIES_SQL)?;
        Ok(stmt.query_map([json], entry_from_row)?.collect::<rusqlite::Result<Vec<Entry>>>()?)
    }

    /// The present entries of a view (a file at each of its present links): a merged folder (optionally with everything
    /// below it), filtered and ordered.
    ///
    /// They are read in name order (the merged folder's key, then the name's, then the link's id) from the merged
    /// folders' key index and the `links_mn` index, so SQLite never sorts. Another order is a stable sort here on that
    /// key alone, entries without it last: entries with the same key stay in name order.
    ///
    /// The list is sized by the scope's present links (`total_sql`), read in the same read transaction (the background job
    /// writes meanwhile): exact when nothing is left out, an upper bound otherwise. The default query leaves out the
    /// rejected files, so the list is then an upper bound too.
    pub fn list_grid(&self, folder: &Merged, recursive: bool, query: &Query, sort: Sort) -> Result<Vec<Entry>> {
        Ok(self.read_grid(folder, recursive, query, sort, false)?.entries)
    }

    /// `list_grid` with the hidden count R (`ListedGrid::hidden`), read in the same transaction as the list, so the two
    /// agree. R is read from the rejected files (`hidden_sql`), and only while the hide is in force.
    pub fn listed_grid(&self, folder: &Merged, recursive: bool, query: &Query, sort: Sort) -> Result<ListedGrid> {
        self.read_grid(folder, recursive, query, sort, true)
    }

    /// The list, and with `count_hidden` its hidden count (`listed_grid`); `list_grid` leaves that count out.
    fn read_grid(
        &self,
        folder: &Merged,
        recursive: bool,
        query: &Query,
        sort: Sort,
        count_hidden: bool,
    ) -> Result<ListedGrid> {
        let conn = &self.conn;
        let (scope, mut values) = scope(self.rules(), folder, recursive);
        let tx = conn.unchecked_transaction()?;
        let bound: usize = tx.query_row(&total_sql(&scope), params_from_iter(&values), |r| r.get(0))?;
        let hidden = if count_hidden { hidden_count(&tx, &scope, &values, query)? } else { 0 };
        let cond = condition(query);
        values.extend(cond.params);
        let mut stmt = tx.prepare(&grid_sql(&scope, &cond.sql, sort))?;
        let mut rows = stmt.query(params_from_iter(values))?;
        let entries = if key_sql(sort).is_none() {
            let mut entries = Vec::with_capacity(bound);
            while let Some(r) = rows.next()? {
                entries.push(entry_from_row(r)?);
            }
            // What the filters left out.
            if entries.len() < entries.capacity() / 4 * 3 {
                entries.shrink_to_fit();
            }
            entries
        } else {
            // One chunk as large as the count: the entries are sorted where they are read into, and that is the list.
            let mut sorter = Sorter::new(bound);
            while let Some(r) = rows.next()? {
                sorter.push(key_of(r, sort.descending)?, entry_from_row(r)?);
            }
            sorter.sort();
            match <[Vec<Entry>; 1]>::try_from(sorter.finish()) {
                Ok([entries]) => entries,
                // More than the count, which the read's own transaction makes exact: put together all the same.
                Err(chunks) => chunks.concat(),
            }
        };
        drop(rows);
        drop(stmt);
        tx.commit()?;
        Ok(ListedGrid { entries, hidden })
    }

    /// `listed_grid` in parts, each handed to `emit` as it is read; `emit` returns false to stop the read. The scope's links
    /// are read in pieces (`pieces`), of `split.first` links, then `split.rest`, all in one transaction. In name order each
    /// piece is a part. A sort needs every key before its first entry: its pieces give parts without entries, which say how
    /// far the read is, and the sorted list follows in parts of `split`'s sizes.
    ///
    /// The first part does not wait for the totals, which can take seconds on a large scope: they come with the part after it,
    /// or with one of their own when there is none. Every list has them once, an empty one too.
    pub fn listed_grid_parts(
        &self,
        folder: &Merged,
        recursive: bool,
        query: &Query,
        sort: Sort,
        split: GridSplit,
        mut emit: impl FnMut(GridPart) -> bool,
    ) -> Result<()> {
        let key = key_sql(sort);
        let by_name_down = key.is_none() && sort.descending;
        let (scope, values) = scope(self.rules(), folder, recursive);
        let cond = condition(query);
        let sql = PieceSql::new((&scope, values.clone()), (&cond.sql, cond.params), key, by_name_down);
        let tx = self.conn.unchecked_transaction()?;
        let totals = || -> Result<GridTotals> {
            let links = tx.query_row(&total_sql(&scope), params_from_iter(&values), |r| r.get(0))?;
            Ok(GridTotals { links, hidden: hidden_count(&tx, &scope, &values, query)? })
        };
        let mut cut = tx.prepare_cached(&cut_sql(&scope, by_name_down))?;
        let mut cutter = Cutter::new(cut.query(params_from_iter(&values))?)?;
        let (mut examined, mut told, mut size) = (0, false, split.first);
        let mut sorter = Sorter::new(split.rest);
        while let Some(piece) = cutter.cut(size)? {
            let totals = if examined > 0 && !told { Some(totals()?) } else { None };
            told |= totals.is_some();
            let mut entries = Vec::new();
            sql.read(&tx, &piece, |r| {
                let entry = entry_from_row(r)?;
                if key.is_none() {
                    entries.push(entry);
                } else {
                    sorter.push(key_of(r, sort.descending)?, entry);
                }
                Ok(())
            })?;
            examined += piece.links;
            size = split.rest;
            if !emit(GridPart { entries, examined, totals }) {
                return Ok(());
            }
        }
        if !told && !emit(GridPart { entries: Vec::new(), examined, totals: Some(totals()?) }) {
            return Ok(());
        }
        drop(cutter);
        drop(cut);
        tx.commit()?;
        if !sorter.hand_on(split, examined, &mut emit) {
            return Ok(());
        }
        Ok(())
    }
}

/// The hidden count R: the rejected links the list leaves out, under the same scope and its other filters. Zero while the hide
/// is off or a verdict filter is set (the list then shows the rejects, or narrows to them anyway).
pub(super) fn hidden_count(conn: &Connection, scope: &str, values: &[Value], query: &Query) -> Result<usize> {
    if !query.hide_rejected || !query.verdicts.is_empty() {
        return Ok(0);
    }
    let hide = condition_without(query, Some(Counted::Verdicts));
    let values = values.iter().cloned().chain(hide.params);
    Ok(conn.query_row(&hidden_sql(scope, &hide.sql), params_from_iter(values), |r| r.get(0))?)
}

/// The present links of a scope: the sum of its folders' own counts (`folders.present`, kept exact by the
/// `folders_present_*` triggers; a link's merged folder is its folder's), so no link is read.
pub(crate) fn total_sql(scope: &str) -> String {
    format!(
        "SELECT coalesce(sum(fo.present), 0)
         FROM mfolders mf CROSS JOIN folders fo INDEXED BY folders_mid ON fo.mid = mf.id WHERE {scope}"
    )
}

/// The rejected files' present links under a scope and a condition: from the rejected files (the partial index
/// `verdicts_rejected`) to each one's links and their merged folders, so it costs what is rejected, not what the scope
/// holds, and nothing when no file is rejected.
pub(crate) fn hidden_sql(scope: &str, cond: &str) -> String {
    format!(
        "SELECT count(*) FROM verdicts vf INDEXED BY verdicts_rejected CROSS JOIN files f ON f.id = vf.file_id
         CROSS JOIN links l INDEXED BY links_file ON l.file_id = f.id CROSS JOIN mfolders mf ON mf.id = l.mid
         {FILE_JOINS}
         WHERE vf.verdict = {} AND l.missing = 0 AND {scope} AND {cond}",
        pg_model::verdict_reject!(),
    )
}

/// `list_grid`'s query: the entries in name order, then the sort key if it isn't the name.
pub(crate) fn grid_sql(scope: &str, cond: &str, sort: Sort) -> String {
    let key = key_sql(sort);
    // Name order backwards for "by name, descending"; the other keys take their ties in name order.
    let dir = if key.is_none() && sort.descending { "DESC" } else { "ASC" };
    // `missing = 0` is written out, not bound: it's the second column of `links_mn`, which the order follows.
    let (comma, key) = key.map_or(("", ""), |k| (", ", k));
    format!(
        "SELECT {ENTRY_COLUMNS}{comma}{key} FROM {SCOPE_FROM} {FOLDER_JOIN} {FILE_JOINS}
         WHERE l.missing = 0 AND {scope} AND {cond}
         ORDER BY mf.key {dir}, path_name_key(l.name) {dir}, l.id {dir}"
    )
}
