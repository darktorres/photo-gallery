//! The read side of browsing: the folder tree (merged across drives), the files of a node filtered and
//! sorted, and what the viewer and the thumbnails need of one file, each a method of `Catalog` in its module. Nothing
//! here writes; the saved views and the session are `browse::views`'.

mod details;
pub(crate) use details::border_sides_on;
pub(crate) mod entry;
pub mod facets;
pub(crate) mod grid;
mod pieces;
pub mod pool;
mod scope;
mod sorted;
mod state;
mod tree;

#[cfg(test)]
mod tests;
