//! A list in pieces: runs of a scope's present links in name order, each of about as many links, cut by walking the name
//! index (`links_mn`) alone, and read one by one. A piece is bounded by the first link of the next one, and not by a count
//! of its rows, so it holds the same links whatever the filters leave of them: the links passed so far are known, and a
//! filter that keeps next to nothing still gives word after every piece.

use rusqlite::types::Value;
use rusqlite::{Connection, Row, Rows, params_from_iter};

use super::entry::{ENTRY_COLUMNS, FILE_JOINS, FOLDER_JOIN};
use super::scope::SCOPE_FROM;
use crate::error::Result;

/// A link's place in name order: its merged folder's key and id, its name's key, and its own id.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Place {
    folder: Vec<u8>,
    mid: i64,
    name: Vec<u8>,
    link: i64,
}

impl Place {
    /// The place in a row of [`cut_sql`].
    fn read(r: &Row) -> rusqlite::Result<Place> {
        Ok(Place { folder: r.get(0)?, mid: r.get(1)?, name: r.get(2)?, link: r.get(3)? })
    }
}

/// A run of links in the list's order: from a link up to another one, which is the next piece's first.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Piece {
    /// The first link.
    from: Place,
    /// The first link after it; `None` for the last piece of the scope.
    to: Option<Place>,
    /// How many present links it holds, before any filter.
    pub(super) links: usize,
}

/// The direction's words: `ORDER BY`'s, and the comparisons for a place after another and before it.
fn direction(descending: bool) -> (&'static str, &'static str, &'static str) {
    if descending { ("DESC", "<", ">") } else { ("ASC", ">", "<") }
}

/// The statement that cuts a scope: the places of its present links, in order, from the indexes alone.
pub(super) fn cut_sql(scope: &str, descending: bool) -> String {
    let (dir, ..) = direction(descending);
    format!(
        "SELECT mf.key, l.mid, path_name_key(l.name), l.id FROM mfolders mf CROSS JOIN links l INDEXED BY links_mn ON l.mid = mf.id
         WHERE l.missing = 0 AND {scope}
         ORDER BY mf.key {dir}, path_name_key(l.name) {dir}, l.id {dir}"
    )
}

/// Cuts a scope into pieces, as they are asked for.
pub(super) struct Cutter<'s> {
    rows: Rows<'s>,
    /// The next piece's first link.
    next: Option<Place>,
}

impl<'s> Cutter<'s> {
    /// The cutter over the rows of [`cut_sql`].
    pub(super) fn new(mut rows: Rows<'s>) -> Result<Cutter<'s>> {
        let next = rows.next()?.map(Place::read).transpose()?;
        Ok(Cutter { rows, next })
    }

    /// The next piece, of `size` links (the last one of what is left); `None` at the scope's end.
    pub(super) fn cut(&mut self, size: usize) -> Result<Option<Piece>> {
        let Some(from) = self.next.take() else { return Ok(None) };
        let mut links = 1;
        while let Some(r) = self.rows.next()? {
            if links >= size {
                let to = Place::read(r)?;
                self.next = Some(to.clone());
                return Ok(Some(Piece { from, to: Some(to), links }));
            }
            links += 1;
        }
        Ok(Some(Piece { from, to: None, links }))
    }
}

/// The statements that read a list's pieces. A piece inside one folder is one seek in the name index. One over several
/// is the rest of its first folder, the whole folders between, and the start of its last, in that order.
pub(super) struct PieceSql {
    /// A piece inside one folder.
    one: String,
    /// The first folder, from the piece's first link.
    head: String,
    /// The whole folders between two.
    between: String,
    /// The last folder, up to the piece's end.
    tail: String,
    /// The whole folders after one, to the scope's end.
    rest: String,
    /// What the scope binds.
    scope: Vec<Value>,
    /// What the filters bind.
    cond: Vec<Value>,
}

impl PieceSql {
    /// The statements of a list: its scope and its filters, each with what it binds, the sort key read after the entry's
    /// columns (`key`), and the direction of name order.
    pub(super) fn new(
        (scope, scope_values): (&str, Vec<Value>),
        (cond, cond_values): (&str, Vec<Value>),
        key: Option<&str>,
        descending: bool,
    ) -> PieceSql {
        const NAME: &str = "path_name_key(l.name)";
        let (dir, after, before) = direction(descending);
        let key = key.map_or(String::new(), |k| format!(", {k}"));
        let within = |bounds: &str| {
            format!(
                "SELECT {ENTRY_COLUMNS}{key} FROM {SCOPE_FROM} {FOLDER_JOIN} {FILE_JOINS}
                 WHERE l.missing = 0 AND {bounds} AND {cond}
                 ORDER BY mf.key {dir}, {NAME} {dir}, l.id {dir}"
            )
        };
        // Two files of one name in a merged folder (on two drives) have one name key, and the link's id parts them.
        let from = format!("{NAME} {after}= ? AND ({NAME} {after} ? OR l.id {after}= ?)");
        let to = format!("{NAME} {before}= ? AND ({NAME} {before} ? OR l.id {before} ?)");
        PieceSql {
            one: within(&format!("mf.id = ? AND {from} AND {to}")),
            head: within(&format!("mf.id = ? AND {from}")),
            between: within(&format!("mf.key {after} ? AND mf.key {before} ?")),
            tail: within(&format!("mf.id = ? AND {to}")),
            rest: within(&format!("mf.key {after} ? AND {scope}")),
            scope: scope_values,
            cond: cond_values,
        }
    }

    /// The statements a piece is read with, in order, each with what it binds.
    fn arms(&self, piece: &Piece) -> Vec<(&str, Vec<Value>)> {
        let name = |p: &Place| [Value::Blob(p.name.clone()), Value::Blob(p.name.clone()), Value::Integer(p.link)];
        let folder = |p: &Place| Value::Blob(p.folder.clone());
        let from = &piece.from;
        let mut start = vec![Value::Integer(from.mid)];
        start.extend(name(from));
        let mut arms = match &piece.to {
            Some(to) if to.mid == from.mid => {
                start.extend(name(to));
                vec![(self.one.as_str(), start)]
            }
            Some(to) => {
                let mut end = vec![Value::Integer(to.mid)];
                end.extend(name(to));
                vec![
                    (self.head.as_str(), start),
                    (self.between.as_str(), vec![folder(from), folder(to)]),
                    (self.tail.as_str(), end),
                ]
            }
            None => {
                let mut rest = vec![folder(from)];
                rest.extend(self.scope.iter().cloned());
                vec![(self.head.as_str(), start), (self.rest.as_str(), rest)]
            }
        };
        for (_, values) in &mut arms {
            values.extend(self.cond.iter().cloned());
        }
        arms
    }

    /// Reads a piece: `take` is given each row the filters keep, in the list's order.
    pub(super) fn read(
        &self,
        conn: &Connection,
        piece: &Piece,
        mut take: impl FnMut(&Row) -> Result<()>,
    ) -> Result<()> {
        for (sql, values) in self.arms(piece) {
            let mut stmt = conn.prepare_cached(sql)?;
            let mut rows = stmt.query(params_from_iter(values))?;
            while let Some(r) = rows.next()? {
                take(r)?;
            }
        }
        Ok(())
    }

    /// Every statement, with as many values as it binds, for the tests of their plans.
    #[cfg(test)]
    pub(super) fn all(&self) -> Vec<(&str, Vec<Value>)> {
        let place = |mid| Place { folder: vec![1], mid, name: vec![1], link: 1 };
        let piece = |to| Piece { from: place(1), to, links: 1 };
        [piece(Some(place(1))), piece(Some(place(2))), piece(None)].iter().flat_map(|p| self.arms(p)).collect()
    }
}
