# Catalog write ceilings

How fast each catalog engine can build the catalog of a fresh import of a 100M-file volume (E:'s size), bulk-built
from the stream an MFT sweep gives. The results, and what they mean, are in
[docs/plans/DATABASE.md §9](../../docs/plans/DATABASE.md#9-bulk-build-at-25m-and-100m-records). It runs natively on
Windows. It is its own workspace: RocksDB and the Postgres client aren't the app's dependencies.

- `src/gen.rs`: the input, a deterministic E:-shaped volume. It has folders with Pareto-distributed sizes in a random
  tree (about one folder per 170 files), four naming styles, and an MFT order made of runs of each folder's files,
  shuffled together. Small folders are mostly one run; big folders and a fifth of the small ones are scattered across
  the reference range. Records come in MFT order, as a sweep gives them.
- `src/sqlite.rs`: the gallery's schema (`crates/catalog/src/baseline.sql` and its migrations, included at build
  time) in the gallery's SQLite build (the rusqlite fork with `photo-gallery-defaults`). It covers A, B, E, S, T and U.
- `src/sqlx.rs`: the SQLite index experiments R (parallel REINDEX through multiwriter) and W (the page writer).
- `src/rocks.rs`: C, RocksDB (SST files built in parallel, then ingested).
- `src/seg.rs`: D, segments of `pg_spill::codec` blocks.
- `src/pg.rs`: F and P, Postgres.
- `src/bucket.rs`, `src/util.rs`: the parallel shape C and D share; the feed and the process measurements, including
  peak memory, CPU and bytes written, read from a job object so Postgres' server processes count.
- `round.ps1`: runs several variants one after another into one log.

## Variants

`ceiling <variant> <records> <dir> [k]`; the directory must not exist.

| Variant | What it builds |
|---|---|
| `gen` | The generator alone, to measure its cost |
| `a` | One SQLite file: the tables loaded in rowid order with no secondary index, then the indexes and the triggers |
| `b k` | The same in `k` shard files (by folder range) at once |
| `c k` | RocksDB on `k` threads. It writes the tables and equivalents for 6 of A's 10 indexes, with no `files_seq`, `files_borders_due`, `files_unpaired` or `links_fm`, LZ4-compressed |
| `d k` | Codec segments on `k` threads: the volume's mirror only (reference, folder, name, size, mtime) |
| `e k` | One SQLite file with its indexes live, written by `k` connections through the multiwriter VFS |
| `s k` | The same on stock SQLite (`BEGIN IMMEDIATE`) |
| `f k` | Postgres, one table each: `k` COPY workers into UNLOGGED tables, `SET LOGGED`, then the indexes in `PG_SESSIONS` sessions with `PG_WORKERS` parallel workers each |
| `p k` | Postgres, partitioned: `k` partitions per table, each created, filled with `COPY … FREEZE` and indexed in one transaction by its own session. `PG_MEM_MB` sets each session's `maintenance_work_mem` |
| `t` | A, tuned: sort files beside the output, 8 sort threads, at least 512 MiB of sort memory, the name key stored as a column |
| `u k` | B tuned the same way |
| `r k` | One file loaded with no index; the indexes are created empty and filled by `k` REINDEX sessions at once through multiwriter |
| `w k` | One file; SQLite's `CREATE INDEX links_name` timed, then dropped and rebuilt by the page writer on `k` threads through `sqlite_dbpage` |

Each run prints the phases, then a `RESULT` line with:

- the wall and CPU time
- peak private memory
- size on disk and bytes written

Then it reads back:

| Read | Query |
|---|---|
| r1 | A file by its NTFS reference, joined to a link |
| r2 | The first 200 present names of a folder in name order |
| r3 | A folder's present count |

Each read is timed per query and checks its own answer. R also runs `PRAGMA integrity_check`, and W runs
`integrity_check(links)` and lookups through the new index.

## Outside the repo

- **Postgres (F, P):** the theseus-rs Windows build, `postgresql-18.7.0-x86_64-pc-windows-msvc.zip` from
  <https://github.com/theseus-rs/postgresql-binaries/releases> (SHA-256
  `64948bd862b2f9c253067d3476e971b8b31291376fb004c5c7d5d016509401f7`). Unpack it and set `CEILING_PG_BIN` to its
  `bin` folder. Each run starts its own server on port 54329 in the run's folder and stops it at the end.
- **multiwriter (E, R):** <https://github.com/sqliteai/sqlite-multiwriter> at `2386edd1`, built with MinGW-w64 in
  MSYS2 (`make extension PLATFORM=windows`). Set `CEILING_MULTIWRITER` to the built `dist/multiwriter.dll`.
- **The build:** `.cargo/config.toml` adds `SQLITE_ENABLE_DBPAGE_VTAB` to the bundled SQLite (for W). Cargo also reads
  the repository root's `.cargo/config.toml` (this machine's compiler settings). Building RocksDB's C++ needs libclang
  (`LIBCLANG_PATH`).

## To rerun

From PowerShell, in this folder, on an idle machine:

    $env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'
    cargo build --release
    $env:CEILING_PG_BIN = '<unpacked>\bin'; $env:CEILING_MULTIWRITER = '<clone>\dist\multiwriter.dll'
    pwsh -File round.ps1 -N 100000000 -Out D:\ceiling-runs -Tag r100m -Variants 'd:12 c:12 b:4 p:6 a:1'

`-Out` must be on the disk being measured, with room: about 60 GB for P at 100M and 35 GB for A or B. Each run's
folder is deleted after it, and the log stays in `-Out`. The 100M runs take about an hour in all; E and S take over
ten minutes at 25M.
