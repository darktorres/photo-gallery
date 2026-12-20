//! The whole list's read as the app does it (`Catalog::list_grid`, the grid's own statement and sort), per sort key: its
//! time and entry count. A name sort reads in SQL order with no sort in RAM; the other keys sort the entries in RAM
//! (`crates/catalog/src/browse/read/grid.rs`), so the difference from name is the sort's share.
//!
//! It opens the catalog with `Catalog::open`, the app's own open. That can recover the log, take the catalog's lock, or
//! migrate the file, so it is run on a synthetic catalog only. The real catalog is not opened by it.
//!
//! `cargo run --release -p pg-bench --example list_sort_probe -- <catalog.sqlite> <all|largest> [key,key,...]`
//! `all`: every folder, recursively. `largest`: the folder with the most present links, not recursive. Keys are the
//! `SortKey` names (`name`, `modified`, `size`, ...). The keys run in the order given; the first `name` in the list is
//! the cold-ish read, so repeat it at the end to see the cache's share.

use std::io::Write as _;
use std::path::Path;
use std::time::Instant;

use pg_catalog::{Catalog, Role};
use pg_model::bytes::ByteUnits;
use pg_model::query::{Query, Sort, SortKey};
use pg_model::rules::{Merged, PathRules};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let usage = "usage: list_sort_probe <catalog.sqlite> <all|largest> [key,key,...]";
    let db = args.get(1).ok_or(usage)?;
    let scope = args.get(2).ok_or(usage)?.as_str();
    let keys = args.get(3).map_or("name,modified,size,name", String::as_str);
    let mut out = std::io::stdout().lock();

    let (folder, recursive) = match scope {
        "all" => (Merged::default(), true),
        "largest" => {
            let conn = pg_catalog::fixture::open_read_only(db, PathRules::Windows, 64 * u64::MIB)?;
            let (path, present): (Vec<u8>, i64) =
                conn.query_row("SELECT path, present FROM folders ORDER BY present DESC LIMIT 1", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
            writeln!(out, "largest folder: {present} present links")?;
            let folder = PathRules::Windows.parse_merged(&path).ok_or("the folder's stored path does not parse")?;
            (folder, false)
        }
        _ => return Err(usage.into()),
    };

    let catalog = Catalog::open(Path::new(db), PathRules::Windows, Role::Grid)?;
    for name in keys.split(',') {
        let key = SortKey::from_key(name).ok_or_else(|| format!("not a sort key: {name}"))?;
        let sort = Sort { key, descending: false };
        let started = Instant::now();
        let entries = catalog.list_grid(&folder, recursive, &Query::default(), sort)?;
        let ms = started.elapsed().as_secs_f64() * 1e3;
        let rows = u32::try_from(entries.len().max(1))?;
        writeln!(
            out,
            "{name:<10} {ms:>10.0} ms  {:>10} entries  {:>6.2} us a row",
            entries.len(),
            ms * 1e3 / f64::from(rows)
        )?;
        drop(entries);
    }
    Ok(())
}
