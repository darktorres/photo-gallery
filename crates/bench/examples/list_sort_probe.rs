//! The whole list's read as the app does it (`Catalog::list_grid`, the grid's own statement and sort), per sort key: its
//! time and entry count. A name sort reads in SQL order with no sort in RAM; the other keys sort the entries in RAM
//! (`crates/catalog/src/browse/read/grid.rs`), so the difference from name is the sort's share. Each list is then read in
//! parts (`Catalog::listed_grid_parts`), as the window asks for it, and in parts through the list's pool of connections
//! (`ListPool`, GRID_LOAD_PLAN L5), as the app reads it.
//!
//! It prepares the catalog as the app does (`Catalog::preparing`, whose commit the pool needs: LD23) and keeps it open, then
//! opens it with `Catalog::open`. A preparation can recover the log, take the catalog's lock, or migrate the file, so it is
//! run on a synthetic catalog only. The real catalog is not opened by it.
//!
//! `cargo run --release -p pg-bench --example list_sort_probe -- <catalog.sqlite> <all|largest> [key,key,...]`
//! `all`: every folder, recursively. `largest`: the folder with the most present links, not recursive. Keys are the
//! `SortKey` names (`name`, `modified`, `size`, ...). The keys run in the order given; the first `name` in the list is
//! the cold-ish read, so repeat it at the end to see the cache's share.

use std::io::Write as _;
use std::path::Path;
use std::time::Instant;

use pg_catalog::browse::read::pool::ListPool;
use pg_catalog::{Catalog, Role, Versions};
use pg_model::bytes::ByteUnits;
use pg_model::grid::{Entry, GridSplit};
use pg_model::query::{Query, Sort, SortKey};
use pg_model::rules::{Merged, PathRules};
use pg_platform::drive::{Drives as _, Kind, SystemDrives};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Bytes in MiB, for the report.
fn mib(bytes: u64) -> f64 {
    pg_model::num::size(bytes) / f64::MIB
}

/// The process's peak working set so far, in bytes (Windows; 0 elsewhere).
#[cfg(windows)]
#[expect(unsafe_code, reason = "PeakWorkingSetSize, which the standard library does not expose")]
fn peak_bytes() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: PROCESS_MEMORY_COUNTERS is a plain C struct, for which all-zero bytes are valid.
    let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    let Ok(size) = u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS>()) else {
        return 0;
    };
    // SAFETY: the current process handle is always valid, and `counters` is a PROCESS_MEMORY_COUNTERS of `size` bytes.
    let read = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
    if read == 0 {
        return 0;
    }
    u64::try_from(counters.PeakWorkingSetSize).unwrap_or(0)
}

#[cfg(not(windows))]
fn peak_bytes() -> u64 {
    0
}

#[expect(clippy::use_debug, reason = "this probe prints the drive's kind for a developer, as Debug")]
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

    let keeper = Catalog::preparing(Path::new(db), Versions::current(), PathRules::Windows).run()?;
    let catalog = Catalog::open(Path::new(db), PathRules::Windows, Role::Grid)?;
    let drive = SystemDrives.of(Path::new(db)).map_or(Kind::Unknown, |drive| drive.kind);
    writeln!(out, "the catalog's drive: {drive:?}")?;
    let mut pool = ListPool::new(Path::new(db), PathRules::Windows, drive);
    for name in keys.split(',') {
        let key = SortKey::from_key(name).ok_or_else(|| format!("not a sort key: {name}"))?;
        let sort = Sort { key, descending: false };
        let peak_before = peak_bytes();
        let started = Instant::now();
        let entries = catalog.list_grid(&folder, recursive, &Query::default(), sort)?;
        let ms = started.elapsed().as_secs_f64() * 1e3;
        let peak_after = peak_bytes();
        let rows = u32::try_from(entries.len().max(1))?;
        writeln!(
            out,
            "{name:<10} {ms:>10.0} ms  {:>10} entries  {:>6.2} us a row",
            entries.len(),
            ms * 1e3 / f64::from(rows)
        )?;
        // The kept list's own size (capacity times the row's size), then the peak working set before and after the call.
        let kept = u64::try_from(entries.capacity().saturating_mul(std::mem::size_of::<Entry>()))?;
        writeln!(
            out,
            "{:<10} kept list {:>10.1} MiB ({} bytes a row); peak working set {:>8.1} -> {:>8.1} MiB",
            "",
            mib(kept),
            std::mem::size_of::<Entry>(),
            mib(peak_before),
            mib(peak_after)
        )?;
        let listed = entries.len();
        drop(entries);
        // The same list in parts, as the window asks for it: when its first entries, its totals and its end come.
        let started = Instant::now();
        let (mut shown_at, mut totals_at, mut in_parts, mut parts) = (None, None, 0, 0_usize);
        let split = GridSplit { first: 500, rest: 5000 };
        catalog.listed_grid_parts(&folder, recursive, &Query::default(), sort, split, |part| {
            let now = started.elapsed().as_secs_f64() * 1e3;
            if !part.entries.is_empty() && shown_at.is_none() {
                shown_at = Some(now);
            }
            if part.totals.is_some() && totals_at.is_none() {
                totals_at = Some(now);
            }
            in_parts += part.entries.len();
            parts += 1;
            true
        })?;
        let ms = started.elapsed().as_secs_f64() * 1e3;
        if in_parts != listed {
            return Err(format!("{name}: {in_parts} entries in parts, {listed} in one read").into());
        }
        writeln!(
            out,
            "{:<10} {ms:>10.0} ms  in {parts} parts; the first entries at {:.1} ms, the totals at {:.1} ms",
            "",
            shown_at.unwrap_or(ms),
            totals_at.unwrap_or(ms)
        )?;
        // The same through the pool.
        let started = Instant::now();
        let (mut shown_at, mut totals_at, mut in_parts, mut parts) = (None, None, 0, 0_usize);
        pool.listed_grid_parts(&folder, recursive, &Query::default(), sort, split, |part| {
            let now = started.elapsed().as_secs_f64() * 1e3;
            if !part.entries.is_empty() && shown_at.is_none() {
                shown_at = Some(now);
            }
            if part.totals.is_some() && totals_at.is_none() {
                totals_at = Some(now);
            }
            in_parts += part.entries.len();
            parts += 1;
            true
        })?;
        let ms = started.elapsed().as_secs_f64() * 1e3;
        if in_parts != listed {
            return Err(format!("{name}: {in_parts} entries through the pool, {listed} in one read").into());
        }
        let how = if pool.shared() { "the pool" } else { "the pool, on one connection" };
        writeln!(
            out,
            "{:<10} {ms:>10.0} ms  in {parts} parts through {how}; the first entries at {:.1} ms, the totals at {:.1} ms",
            "",
            shown_at.unwrap_or(ms),
            totals_at.unwrap_or(ms)
        )?;
        pool.release_memory()?;
    }
    drop(keeper);
    Ok(())
}
