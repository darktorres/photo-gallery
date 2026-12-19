# Database

> Record: content as of commit `eed7b881`, 2026-12-09.
> The items below were re-checked against `52a5d9b0`, 2026-12-18.

Whether the catalog should move off SQLite before the 70M library, and what should hold text search, vectors and
the duplicate graph (2026-11-01; code and live-catalog figures refreshed 2026-11-13).

How it was found:

- **Candidates:** GitHub repository search sorted by stars (`topic:database language:Rust`, `topic:embedded-database`,
  `topic:sql language:Rust`, `topic:vector-database`, `topic:approximate-nearest-neighbor-search`, `topic:ann`,
  `topic:hnsw`, `topic:diskann`, `topic:rabitq`, `topic:olap`, `topic:key-value-store language:Rust`,
  `topic:graph-database language:Rust`, `topic:search-engine language:Rust`, `topic:sqlite-extension`,
  `topic:photo-management language:Rust`), Google, and Reddit (r/rust, r/sqlite, r/vectordatabase, r/selfhosted,
  r/DataHoarder, r/digiKam, r/immich, r/dataengineering, r/LocalLLaMA; threads read in full).
- **Evidence:** each candidate's README, manual, compatibility list, changelog and issues, and the code where those
  disagreed.
- **Hands-on:** small tests on this machine (i7-8700, Windows 10) with prebuilt wheels and binaries, no builds: 1–2M rows
  for the catalog engines, 1M random 768-d vectors for the vector engines. Nothing ran at 70M; §8 is that benchmark.
- **Bulk build at 100M** (2026-12-08/09): the write ceiling of each engine for a fresh import of E: (§9), with the bench
  in `eval/catalog-ceiling`.

## What the catalog needs

From the code (`crates/catalog/src/lib.rs`, `crates/catalog/src/browse/`, `crates/query/src/lib.rs`, `crates/thumbcache/src/lib.rs`):

- **About 79 GB at 70M, at the pre-size-plan ratio.** 2026-12-18: the current figure is §9 bench A's 325 B per record (`eval/catalog-ceiling/src/sqlite.rs:16-17`), about 22.8 GB at 70M (21.2 GiB). The analysis table exists but holds no rows in that bench, so this is a floor (G3's analysis tables were about 73 B per file before the split). The live catalog (`D:\PhotoGallery\home\catalog\catalog.sqlite`, checked
  2026-11-13) is 261 MB for 230,812 files, ~1,130 B per file (2026-11-01: 154 MB for 189,518 files, ~810 B), about three
  times PLAN §6's 20–30 GB at that ratio. Since the size plan (d7c09621) and the files/links split (ae11be8c), (2026-12-18: superseded by the §9 figure above) the carried catalog was ~283 B per file (`CATALOG_SIZE_PLAN.md` G3: 192.7 MiB for 715,152 files), about 19 GB at 70M; the live catalog has not been measured on today's schema. The largest items were `analysis.pdq_dihedral` (128 B per analysed file: four 32-byte dihedral
  PDQ hashes, `crates/model/src/pdq.rs:120–121`) and `order_key` (117 B on average, `CATALOG_SIZE_PLAN.md`), stored in `files` and again in `files_order` before the size plan (d7c09621) dropped both: ~234 B per file,
  ~16 GB at 70M.
- **SQL built at run time:** `crates/query/src/lib.rs` (about 900 lines) compiles the conditions and sort keys, which
  `crates/catalog/src/browse/read/` runs: facet counts, folder counts, name order, joins of `mfolders`, `links`, `files`, `folders`, `analysis`, `ratings`, `file_writes`, `border_marks`, `verdicts` and `fixes`. The
  grid has no paging yet (§3).
- **Row triggers and a view:** `files_pending_changed`, `analysis_*` keep `pending`, `seq` and the totals (a new row's columns are the writer's);
  `present_pdq_pairs` is a view. Partial indexes. `auto_vacuum = INCREMENTAL` in the catalog (a removal's pages go
  back to the disk) and in the thumbnail cache. The ids of `files`, `folders` and `roots` are `AUTOINCREMENT`, never reused
  (the rule is in `crates/catalog/src/baseline.sql`): the thumbnail cache finds a removed file's entries by id, and that relies on it.
- **Two processes write the same file** at once: the app and a second instance, or `pg-driver` (the developer's headless runner) (import, thumbs).
- **Windows, from Rust, in-process.** Batched writes plus point updates (ratings, rotations), reads while writing.

Later: semantic search (SigLIP 2 So400m/16 NaFlex, 1152-d, ~161 GB in fp16 at 70M, PLAN §9 decision 2; docs/eval/MODELS.md "A second model"), text search over
names, folders, tags and maybe captions or OCR, the duplicate groups.

## Verdict

- **The catalog stays in SQLite.** Of more than 20 engines and stores checked, only embedded Postgres meets every requirement, and it means
  shipping and supervising a server process for no gain at this scale. Turso is the one to revisit: it has caught up on
  triggers and views, but two writing processes are still "not production ready" and it was 2× slower than SQLite here.
  SQLite's limits (281 TB, 2⁶⁴ rows) are far away; what breaks at 70M is ours, in any engine (§3).
- **Facet and folder counts must stop scanning.** SQLite took 0.6–0.9 s for a GROUP BY over 2M rows here, so ~20–30 s
  over 70M. Keep the counts up to date in the transaction (the thumbnail cache already does this with triggers; the catalog does too, for `folders.present` and the `counts` row, and the folder tree reads `folders.present`), or
  hold the facet columns in RAM (~11 B per file, ~0.8 GB), or let DuckDB read the catalog for them (§3).
- **The grid must page.** `Catalog::list_grid` (`crates/catalog/src/browse/read/grid.rs`) reads the whole scope into a `Vec`: 2.2 s for 189k rows (2026-11-01), minutes and
  about 5.6 GB of entries at 70M (80 B each, more during the keyed sort). Keyset paging on the grid's order (`mf.key`, `path_name_key(name)`, `id`, served by `links_mn`), plus a sparse in-RAM table of every ~1000th key for the scrollbar
  (PLAN §7 has the lazy paging; the sparse table is ours).
- **Text search: FTS5 with the trigram tokenizer**, contentless, in its own attached file (§5).
- **Vectors stay beside the catalog**, as PLAN §6 has them. Benchmark **Lance** (IVF_RQ/IVF_PQ), **zvec** (IVF-RaBitQ,
  DiskANN) and **Qdrant Edge** against a **flat 2-bit scan with exact re-ranking** from the fp16 file (§6). My first
  draft said a flat 1-bit scan would take tenths of a second at 70M; measured scans say about 1–2 s, so it is a
  baseline, not the answer.
- **Duplicate groups need no graph engine:** a group table, and recursive CTEs where a walk is needed (§7).

## 1. Catalog engines

Checked against the catalog's needs, with each project's own documents and a hands-on test where a wheel or binary
exists. "Two writers" means two processes writing one database.

| Engine                     | Larger than RAM                    | Two writers                               | Row triggers, views                                 | Partial indexes          | Windows + Rust                             | Deciding fact                                                            |
|----------------------------|------------------------------------|-------------------------------------------|-----------------------------------------------------|--------------------------|--------------------------------------------|--------------------------------------------------------------------------|
| **SQLite** (current)       | Yes                                | Yes (one at a time, WAL)                  | Yes                                                 | Yes                      | Yes (`rusqlite`)                           | Meets everything; one writer at a time                                   |
| **Turso** 0.8.3            | Yes                                | Experimental flag, "not production ready" | Yes (COMPAT.md; the manual is stale)                | Used only on exact match | Yes                                        | 2× slower than SQLite here; no `incremental_vacuum`                      |
| **Embedded Postgres** 18.6 | Yes                                | Yes (server)                              | Yes                                                 | Yes                      | Yes (`postgresql_embedded`, MSVC binaries) | A server process to ship; triggers made inserts 7× slower                |
| **DuckDB** 2.0             | Yes                                | No (one read-write process)               | Statement-level only; row-level "not yet supported" | No                       | Yes (`duckdb-rs`)                          | GROUP BY 150× faster than SQLite; point updates 50–70× slower            |
| **Stoolap** 0.4.2          | Cold data on disk, hot rows in RAM | No                                        | No triggers                                         | No                       | Yes                                        | Indexes cover hot rows only: key lookup 14 ms, ordered page 592 ms at 2M |
| **seekdb** 1.4.0           | Yes                                | Yes, through a shared server              | Yes                                                 | No                       | Windows wheel; Rust crate                  | "Embedded" is a 127 MB server process; Windows startup bug #1544         |
| **SurrealDB** 3.3          | Yes (LSM)                          | No (lock file since SurrealKV 1.0)        | `DEFINE EVENT` in the transaction                   | No                       | Yes                                        | GROUP BY over 1M rows took 19.8 s; no SQL joins                          |
| **CozoDB** 0.7.6           | Yes                                | Only on its SQLite backend                | Triggers, no views                                  | No                       | Yes                                        | Unmaintained since 2024; no storage stability before 1.0                 |
| **KiteSQL** 0.6            | Yes (RocksDB/LMDB)                 | No                                        | No triggers                                         | No                       | Rust                                       | No BLOB type; TPC-C at one warehouse only                                |
| **GlueSQL** 0.20           | Yes (redb)                         | No                                        | No                                                  | No                       | Rust                                       | No secondary indexes on redb; scans collect into memory                  |
| **chDB**                   | —                                  | —                                         | —                                                   | —                        | No Windows build                           | ClickHouse doesn't compile on Windows                                    |
| **pgrust** 0.4-beta        | Yes                                | Server                                    | Yes                                                 | Yes                      | No Windows plans                           | Beta, "a lot of bugs" (README)                                           |
| **HelixDB** 3.5            | Yes                                | No ("detected newer DB client")           | —                                                   | —                        | Wheel                                      | One writer shuts the other out                                           |
| **Grafeo** 0.6             | Main graph store in RAM            | No                                        | —                                                   | —                        | Wheel                                      | Graph database; LpgStore can't go to disk                                |
| MatrixOne, HeliosDB-Nano   |                                    |                                           |                                                     |                          |                                            | A Kubernetes server; a README saying trigger bodies never run            |

Key-value stores (no SQL: the query layer, indexes, triggers and migrations would be ours to write):

| Store                    | Two processes                                                                | Notes                                                                                     |
|--------------------------|------------------------------------------------------------------------------|-------------------------------------------------------------------------------------------|
| **redb** 4.4             | Reads yes (3.0); writes "experimental" (4.3), `MultiWriter` unreleased (4.5) | B-tree, "the file format is stable"                                                       |
| **fjall** 3.1            | "may **not** be loaded in parallel from separate processes"                  | LSM; 3.0 "comfortably beats sled and redb in most workloads" (its author)                 |
| **heed / LMDB, libmdbx** | Yes (readers + one writer)                                                   | One report of LMDB degrading above tens of millions of keys with frequent writes (r/rust) |
| canopydb, sled           | —                                                                            | "Do not trust it with production data"; sled is a stalled rewrite                         |

Published key-value numbers (canopydb's BENCHMARKS.md, older versions, 5M keys larger than a 4 GB memory limit, Linux):
fjall did 7.37M writes and 3.95M reads in 3 minutes, sled 5.40M and 0.67M. Random inserts with fsync per commit:
canopy 186k, redb 170k, fjall 133k, heed 75k in a minute; write amplification fjall ~10×, redb ~48×. The LSM wins on
random-key inserts, which is the one place the catalog could gain (BLAKE3 hashes; the path-ordered `links_mn` key follows path order, so it is less random).

### Hands-on, 2M rows (random 32-byte keys, unique index, 100k-row transactions, default settings)

| Engine                                             | Insert                     | Size    | Lookup by key              | GROUP BY      | Page of 200 by key | Point UPDATE |
|----------------------------------------------------|----------------------------|---------|----------------------------|---------------|--------------------|--------------|
| SQLite 3.49 (Python's build; the app ships 3.54.1) | 48–55k rows/s              | 276 MiB | 11 µs                      | 610–860 ms    | 0.15 ms            | 76–101 µs    |
| DuckDB 2.0                                         | 74k rows/s                 | 391 MiB | 1.3 ms                     | 4 ms          | 16 ms              | 5.4 ms       |
| Stoolap 0.4.2                                      | 48k rows/s                 | 178 MiB | 14 ms                      | 42 ms         | 592 ms             | 32 µs        |
| Turso 0.8.3 (CLI, same SQL as SQLite)              | 14k vs SQLite's 29k rows/s |         | 20k lookups: 473 vs 216 ms | 242 vs 189 ms |                    |              |

And 1M rows with an index on `(dir, key)`, GROUP BY over 5,000 dirs: SurrealDB 2.0 89 s insert, 19.8 s GROUP BY;
Cozo/RocksDB 24 s, 1.8 s; seekdb 25 s, 0.05 s; Grafeo 36 s, 0.30 s; Postgres 16 s, 0.14 s (110 s with a row trigger).

### SQLite itself

- Limits: "about 281 terabytes", 2⁶⁴ rows (`limits.html`); client/server is suggested near "the terabyte range"
  (`whentouse.html`).
- `BEGIN CONCURRENT` is on a branch, not in a release (active, 2026-10-27); commits still serialize. HC-tree is a
  prototype: "only works on POSIX, not win32", one process, "no support for recovering from a power failure".
- One writer at a time is the real constraint. Turso measured SQLite's p99.9 at 1.2 s with 32 writing connections
  (writers sleep on the lock) against 2.4 ms for its MVCC; with one connection SQLite is faster (Turso, P99CONF,
  2026-10). Our writers are two, batched; the importer's transactions should stay short so the app's writes (ratings)
  don't wait behind them.
- Random keys hurt once an index outgrows the cache: one report has 1M-row batches slowing from 0.7 s to 12.6 s at
  100M rows with random keys (setup unknown). That is our BLAKE3 index (and the path-ordered `links_mn` index, to a lesser degree). Fixes: sort each batch by
  key, a larger cache plus `mmap_size`, or build those indexes after a bulk import.

### Turso

The Rust rewrite of SQLite, its company's main project (libSQL is maintained, but "new features are being developed in
Turso"; libSQL's DiskANN index hasn't changed since 2024).

- **Caught up:** COMPAT.md marks `CREATE TRIGGER`, `CREATE VIEW`, `SAVEPOINT`, `ATTACH` as supported. Tested: AFTER
  INSERT/UPDATE OF … WHEN/DELETE triggers kept a counter right; views and savepoints work. The manual's
  "Limitations" (no triggers, no views) is out of date.
- **Not yet:** a second process gets "File is locked by another process" unless both pass
  `--experimental-multiprocess-wal --vfs experimental_win_iocp`; then both wrote and saw each other's rows, but the
  manual says "not production ready so do not use it for critical data", and 0.6–0.8's changelog is full of Windows
  WAL fixes. `ATTACH` needs an experimental flag. `incremental_vacuum` is unsupported. A partial index is used only
  when the query repeats its condition exactly (`WHERE rating = 5` scanned; SQLite used the index). Vector indexing is
  "roadmap"; FTS (tantivy) experimental. "We don't support mixed SQLite and Turso in multi-process scenarios."
- **Quality:** deterministic simulation, Antithesis, differential fuzzing, formal methods (README; the CEO's AMA,
  r/IAmA 2026-06). Users call it reliable outside production; no 1.0 date.
- **Would replace SQLite when:** two-process WAL leaves experimental on Windows and passes our own two-writer crash test;
  `incremental_vacuum` lands; the planner uses implied partial indexes; it matches SQLite at 70M with our settings.
  The reason to move would be `BEGIN CONCURRENT`, which our batched importer doesn't need.

### DuckDB

The columnar engine, and the one that answers facet queries 150× faster. Not the catalog: one read-write process
(others read-only, or DuckDB as a server), row-level triggers unsupported, no partial indexes, its indexes "do not
affect … join, aggregation, and sorting", UPDATE on an indexed column is DELETE + INSERT. Its `vss` HNSW index lives
fully in RAM outside the memory limit. It can **attach a SQLite file and read it while SQLite writes** (WAL); that is
the side path for counts in §3.

### Embedded Postgres

The only alternative that meets every catalog need: theseus-rs ships Windows MSVC binaries, `postgresql_embedded`
bundles them, and triggers, partial indexes, keyset paging and two writers all worked. pgvector builds on Windows
(`nmake /F Makefile.win`); VectorChord builds with MSVC per its maintainer but ships no Windows package. The cost: a
server process to start, find and stop from both the app and `pg-driver`, a port of the SQL builder in `crates/query/src/lib.rs`, and slower writes
(PL/pgSQL row triggers took the 1M insert from 16 s to 110 s). Immich runs Postgres + VectorChord, but as a server app.
"Embedded" means the crate unpacks the binaries and runs `postgres.exe` as a child process, not a library in ours.
Measured with 18.6.1 here: about 60 MB to ship for the server (126 MB unpacked, 36 MB of it ICU) against SQLite's ~1.5 MB
linked into the exe; `initdb` 2.6 s and a 40 MB empty cluster; start 0.3 s, stop 0.17 s; 9 processes using 28 MB
private memory when idle (with `shared_buffers` 128 MB on top); a single-row lookup over localhost takes 72 µs prepared
and 115 µs unprepared (pgbench `-S`), against 11 µs in-process for SQLite, so queries issued one per row cost 6–10×.
Worth it only if the catalog needed many concurrent writers or server-side vectors; it doesn't.

### SurrealDB

Embedded in Rust, multi-model, but: one process per database (SurrealKV 1.0 added a lock file; the older Python wheel
had none, and a second process silently wrote to the same log), no SQL joins, GROUP BY over 1M rows 19.8 s here, HNSW
graph in RAM, DiskANN with unquantised vectors. In August 2025 it shipped with fsync off by default
(`SURREAL_SYNC_DATA`), which its founder confirmed (r/rust, 678 points); 3.x now syncs every commit by default. Users
report replacing embedded SurrealDB with SQLite ("up to 20 times faster in bulk inserts", much less RAM) and
undocumented breaking changes from 2.x to 3.x. Its benchmark page beats SQLite with 128 × 48 concurrent connections,
which measures SQLite's lock, not its engine. Licence BSL 1.1 (desktop use allowed), Apache-2.0 from 2030.

## 2. What other photo managers use

| App               | Catalog                                                           | Vectors                                                                                          | Text                                                                   | Scale                                                                                                                            |
|-------------------|-------------------------------------------------------------------|--------------------------------------------------------------------------------------------------|------------------------------------------------------------------------|----------------------------------------------------------------------------------------------------------------------------------|
| Lightroom Classic | SQLite (`.lrcat`)                                                 | —                                                                                                | —                                                                      | Catalogs "into millions of photos" (Lightroom Queen)                                                                             |
| digiKam           | 4 SQLite files (core, thumbs, similarity, recognition) or MariaDB | in SQLite                                                                                        | —                                                                      | A developer: SQLite with WAL on NVMe now does well, the docs' MariaDB advice needs correcting; users run 1–1.5M images on SQLite |
| Spacedrive        | SQLite (SeaORM/sqlx), splitting into one database per source      | LanceDB (stub)                                                                                   | Dropped FTS5 for names: an in-RAM name registry is faster for prefixes | "microseconds at million-file scale" from an in-memory arena                                                                     |
| Urocissa          | redb, memory-first                                                | —                                                                                                | —                                                                      | "one million photos on a 4 GB RAM server"                                                                                        |
| Ente (mobile)     | SQLite                                                            | usearch HNSW in Rust                                                                             | —                                                                      | —                                                                                                                                |
| Immich            | Postgres                                                          | VectorChord (moved from pgvecto.rs: index build 28 min → 29 s, RAM 1090 → 645 MiB on 166k faces) | pg_trgm                                                                | Users run 250k+                                                                                                                  |
| PhotoPrism        | MariaDB; SQLite "not a good choice" (lock errors while indexing)  | —                                                                                                | —                                                                      | —                                                                                                                                |
| lap               | SQLite                                                            | BLOBs, scanned                                                                                   | `LIKE`                                                                 | 100k+; "not validated" at 3M                                                                                                     |

The pattern: an embedded store for the catalog, hot metadata such as names in RAM, vectors in a separate index,
trigram search for substrings, and caches in files of their own.

## 3. What breaks at 70M, whatever the engine

- **The grid** (`Catalog::list_grid`) materializes the whole scope. Keyset paging on the grid's order (`mf.key, path_name_key(name), id`) and a sparse key table.
- **Counts.** Folder tree and facets run `count(*) … GROUP BY` over the scope: 0.6–0.9 s at 2M here, ~20–30 s at 70M. 2026-12-18: the folder tree reads `folders.present` now (`crates/catalog/src/browse/read/tree.rs:10-13`, since `2d3e1a0e`); facets still GROUP BY over links (`facets.rs:56`), so counters kept in the transaction remain open for facet counts.
  The tracewayapp benchmark (2026-07) found SQLite dashboards stop loading within 5 s at 100k–1M rows and DuckDB 100×
  later. Three ways out, in order of preference:
  1. Counters kept in the transaction by triggers, per folder and per facet value (as the thumbnail cache's totals).
     Exact for the unfiltered views; filtered views still need a scan.
  2. The facet columns (the counted facets: type, extension, border class and verdicts; plus the rating, date and size filters) in RAM, ~11 B per file (estimate), ~0.8 GB, scanned
     by all cores: tens of milliseconds for any filter. Rebuilt from the catalog at startup.
  3. DuckDB attached to the catalog read-only, for ad-hoc analytics.
- **Random-key index inserts** (above).
- **The import's batches against the app's writes:** already `BEGIN IMMEDIATE` (`transaction.rs`), with a busy timeout (5 s in the catalog's settings, 100 ms in the app's writer). Keep the import's transactions short so the app's ratings don't wait behind them.

## 4. Size of `order_key`

~17 GB of the ~79 GB. Storing it only in the index (a covering index, or `WITHOUT ROWID` keyed by it) or shortening it
(folder id + name key instead of the full folder key per file) would save most of that. It was measured in `CATALOG_SIZE_PLAN.md` (G1, G3) instead, and the size plan dropped `order_key`: the name key is the expression index `path_name_key(name)` in `links_mn`.

## 5. Text search

- **SQLite FTS5** with the trigram tokenizer: substring search, also serves `LIKE`/`GLOB`; matches need 3+ characters.
  `contentless_delete=1` (3.43+) keeps no copy of the text and still deletes; `detail=none` shrinks the index (an
  example in the docs: 743 MiB full, 134 MiB none, word tokenizer). In its own attached file so it can be rebuilt.
  Index folder paths once per folder, not per file. `ORDER BY rank` is slow at millions of rows (r/sqlite); names
  don't need ranking.
- **tantivy** (16k stars, MIT, Windows): for ranked captions or OCR later. Open Windows bug: a single IndexWriter's
  commit fails with "PermissionDenied (OS error 5)" from its merge thread (#2847).
- **SeekStorm** (Apache-2.0, 2024): no character-level substring search, internal document ids only, self-published
  benchmarks. No.

No published trigram index size for file names exists; measure on the real names.

## 6. Vector search at 70M

Sizes at 70M:

| Representation                  | 512-d (SSCD) | 1152-d (SigLIP 2 So400m/16) |
|---------------------------------|--------------|-----------------------------|
| fp16 (source of truth, PLAN §6) | 72 GB        | 161 GB                      |
| int8                            | 36 GB        | 81 GB                       |
| 4-bit (RaBitQ, TurboQuant)      | 18 GB        | 40 GB                       |
| 2-bit                           | 9 GB         | 20 GB                       |
| 1-bit                           | 4.5 GB       | 10 GB                       |

The machine has 64 GB of RAM, a 6 GB RTX 2060, and D: is an NVMe SSD (Kingston NV2), so exact re-ranking from the fp16
file is cheap. The approximate-index comparison (TIER2_ANN_BAKEOFF_PLAN.md "First attempt: invalid") ran on synthetic data
that had no cluster structure, so it says nothing about how well HNSW or IVF would find duplicates in real embeddings; that
comparison is planned to be redone (PLAN §9 decision 5; it has not run yet).

### Hands-on, 1M random normalized 768-d vectors

Random data is the worst case for ANN recall, IVF most of all; the recall shows the quantizer, not SigLIP. Latency is
one query at a time, with a VM running in the background.

| Engine / index                               | Build                        | Build peak RAM | Index                      | Recall@10, p50                                               |
|----------------------------------------------|------------------------------|----------------|----------------------------|--------------------------------------------------------------|
| turbovec 4-bit, flat scan                    | 25 s                         | 3.9 GB         | 371 MB (26 GB at 70M)      | 0.79, 25 ms                                                  |
| turbovec 2-bit, flat scan                    | 10 s                         | 3.5 GB         | 187 MB (13 GB at 70M)      | 0.40, 12 ms                                                  |
| turbovec + exact re-rank from the float file |                              |                |                            | 4-bit, 100 candidates: 1.00, 69 ms; 2-bit, 300: 0.98, 48 ms  |
| zvec IVF-RaBitQ 4-bit, 1024 lists            | 432 s                        | 14.1 GB        | 405 MB + its own fp32 copy | all lists + refiner: 0.997, 98 ms; 10% filter: 1.0, 87 ms    |
| Lance IVF_RQ 4-bit, 1024 partitions          | 113 s                        | 4.4 GB         | 391 MB + the data column   | all + re-rank: 0.99, 52 ms; 10% filter, 64 partitions: 0.145 |
| zvec DiskANN, degree 64                      | stopped after 54 CPU-minutes | 9.4 GB         |                            |                                                              |

At scale, from others:

- **TurboVec, 101M × 768-d** (MS MARCO, 32 vCPUs, r/vectordatabase 2026-06): 4-bit 37.4 GB, recall@10 0.914, p50
  **5.67 s**; 2-bit 18.9 GB, 0.608, 3.19 s. 54 ms at 1M, 562 ms at 10M: a flat scan grows linearly.
- **VectorChord**: 100M × 768-d indexed in 18 minutes at recall 0.949, using 12 GB on a 128 GB machine with clustering
  reduced to 100 dimensions; served on 32 GB at 16 QPS, recall 0.95, single-threaded (their blog).
- **PipeANN**: 80M × 768-d in 10 GB at recall 0.99 (README; Linux only, io_uring).
- **AlayaLite LASER**: 100M in 22.5 GiB resident (AGPL-3.0, static build).
- **SatoriDB**: 1B vectors, 95% recall, larger than RAM (Linux only, io_uring); its design (HNSW over cluster centres
  in RAM, ~2,000-vector buckets on disk that split, after SPFresh) is the one to copy if we build our own.

### Engines

| Engine                                | In-process Rust on Windows            | Index for 70M                                                               | Inserts, deletes                                                                                 | Filters                                                                   | Notes                                                                                                                                                                                                      |
|---------------------------------------|---------------------------------------|-----------------------------------------------------------------------------|--------------------------------------------------------------------------------------------------|---------------------------------------------------------------------------|------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| **Lance / LanceDB** 14 / 0.41         | Yes (crates; Windows CI)              | IVF_RQ (1-bit: d/8 + 20 B, ~8 GB), IVF_PQ (~7 GB), on disk, 6 GiB LRU cache | New rows scanned exactly until `optimize_indices()`, no retraining; deletion bitmaps, compaction | Prefilter with scalar indexes; recall drops with selective filters in IVF | Vectors must also live in a Lance column; MVCC multi-process                                                                                                                                               |
| **zvec** 0.8.0                        | Yes (`zvec-rust`, FFI, MSVC prebuilt) | IVF-RaBitQ, HNSW-RaBitQ, DiskANN (PQ in RAM, 1 B per chunk)                 | Insert, upsert, delete, WAL                                                                      | SQL-like                                                                  | Its own fp32 copy; heavy builds; docs say Linux-only where the release notes and our test say Windows                                                                                                      |
| **Qdrant Edge** 0.9 (beta)            | Yes (crate, wheel)                    | HNSW with binary/scalar/PQ/TurboQuant quantization, memory tiers            | Brute force until `optimize()`                                                                   | Payload indexes, all field types                                          | Not tested; HNSW build at 70M is the open cost                                                                                                                                                             |
| **turbovec** 1.1.2                    | Yes (native crate)                    | Flat 2/4-bit TurboQuant                                                     | Add without training, µs removes                                                                 | Id allowlist or bitmask                                                   | Whole index in RAM, cost linear in N                                                                                                                                                                       |
| **DiskANN3** 0.61 (Microsoft)         | Yes (crates; Windows CI, IOCP)        | Vamana on disk, PQ in RAM                                                   | Disk provider is build-and-search only; updates in the memory providers                          | Label filters                                                             | Implement `DataProvider` over our files; needs a cargo build                                                                                                                                               |
| hannoy / arroy                        | LMDB; arroy has Windows CI            | HNSW / random projections                                                   | Yes                                                                                              | Bitmaps                                                                   | Full vectors; no 70M figures                                                                                                                                                                               |
| RaBitQ-Library                        | C++/Python, Windows wheels, no Rust   | IVF-RaBitQ, HNSW-RaBitQ, SymphonyQG                                         | IVF add/remove                                                                                   |                                                                           | Its authors' comparison: RaBitQ "consistently achieves higher recall" than TurboQuant                                                                                                                      |
| sqlite-vector, sqlite-vec, vectorlite | SQLite extensions                     | Flat scans; vectorlite HNSW in RAM                                          |                                                                                                  | SQL                                                                       | Too slow or too big at 70M                                                                                                                                                                                 |
| Not usable here                       |                                       |                                                                             |                                                                                                  |                                                                           | VectorChord (Postgres only, no Windows package, AGPL/ELv2), PipeANN, vsag, SatoriDB (Linux only), AlayaLite (AGPL, static), DuckDB `vss`/USearch/hnswlib/Chroma (HNSW in RAM), rust-diskann (~215 GB file) |

Order to benchmark on the real embeddings once they exist: the flat 2-bit scan with re-ranking (about 20 GB at 1152-d, ~1 s, recall
~0.98, filters free, nothing to build), Lance IVF_RQ (lean build, prefilter), zvec IVF-RaBitQ, then Qdrant Edge and
DiskANN3 if the first two miss. Per engine: recall@10 against exact, latency, RAM, build time, cost per 10,000 new
images, and recall under a folder filter.

## 7. The duplicate graph

A table of group ids (and the candidate pairs already in `pdq_pairs`; no group table exists yet) in the catalog covers the groups; recursive CTEs
cover walks. graphqlite (SQLite extension, Cypher, connected components) could compute groups beside the catalog if
needed. Graph databases (Grafeo, HelixDB, TriviumDB) keep their main store in RAM or allow one writer.

## 8. What to measure

A synthetic catalog with 70M rows, the same schema (~79 GB at the pre-size-plan ratio, ~19 GB at today's ~283 B per file; `D:\PhotoGallery\scratch_scale\` does not exist yet), with our real PRAGMAs:

- Import batches with every index in place at 50M+ rows; then sorted batches, a larger cache, and indexes built after. Part of this is measured and built: §9 measured indexes built after a bulk load at 25M and 100M, and the first import builds its deferred set after the walk (`FAST_FIRST_IMPORT_PLAN.md`, rows 4, K, N).
- `order_key` stored once or shortened (§4): done; `CATALOG_SIZE_PLAN.md` measured the size and the grid (G1, G3).
- Folder tree and facets: today's GROUP BY, trigger-kept counters, and the in-RAM facet columns. (2026-12-18: the folder tree now reads `folders.present`; facets still GROUP BY.)
- The grid paged by its keyset order (`mf.key, path_name_key(name), id`): first page, jump to row N, scrolling. `pending_import` (`crates/catalog/src/work.rs:815`, a paged keyset read returning an `Oracle`). Opening and the first frame.
- The app writing ratings while `pg-driver` imports.
- After §9, before choosing between RocksDB and sharded SQLite (2026-12-18: on hold until the server/client split. FAST_FIRST D1, 2026-12-09, chose the SQLite import path, which is not the engine decision):
  - an incremental rescan of 100M files with 1% changed, 0.1% deleted and some folder renames, on C and on B with 4
    shards: throughput, write stalls, space growth, the compaction backlog;
  - C with every index A builds, for parity (§9 "What each variant builds");
  - a grid page with all its joins (10 tables), cold and warm, while a scan writes;
  - facet and tree counts over 1M and 10M scopes;
  - RocksDB's memory at 100M with index and filter blocks in the block cache (the bounded-memory rule);
  - crash and power-cut recovery on NTFS; RocksDB's cold build time and binary size in CI.

## 9. Bulk build at 25M and 100M records

Measured 2026-12-08/09. The question: E: holds about 100M files, and the MFT sweep reads them in 7.8 minutes, so a
catalog keeps pace with the sweep only if it is written at about 210k records/s (100M in under 468 s). How fast can
each engine build the catalog's `files` and `links` with their indexes in bulk?

**Setup:**

- **Bench:** `eval/catalog-ceiling` (its README has the variants and how to rerun them).
- **Machine:** i7-8700 (12 threads), 64 GB, D: (NVMe, Kingston NV2) holding the output. About 2.3 cores were busy with
  other load throughout.
- **Input:** a synthetic E:-shaped volume (`gen.rs`) in MFT order. One folder per ~170 files, Pareto-sized; four
  naming styles; folders split into runs scattered over the reference range. Generating 25M records costs 2.6 s
  (0.5 µs CPU each).
- **Reads after the build**, each timed per query and checking its own answer:
  - r1: a file by its NTFS reference, joined to a link (the change path);
  - r2: the first 200 present names of a folder in name order (a grid page; the 50 largest folders and 50 random);
  - r3: a folder's present count (the tree).

  At 100M they are cold: each build had just written tens of GB.

**What each variant builds** (it matters for the comparison):

| Variant | Builds |
|---|---|
| A, B, T, U | The gallery's schema: `files` and `links`, 10 secondary indexes, the triggers. B and U split by folder range into k files |
| F, P | The same tables and indexes in Postgres, plus an id index per table (Postgres tables are heaps) |
| C | RocksDB: the two tables and 6 of A's 10 indexes. No `files_seq`, `files_borders_due`, `files_unpaired` or `links_fm`; LZ4-compressed; no triggers |
| D | The volume's mirror only (reference, folder, name, size, mtime) in codec segments. Not a catalog |

### Results at 100M

| Variant | Wall | Rate | CPU per record | Peak memory | On disk (per record) | r1 | r2 | r3 |
|---|---|---|---|---|---|---|---|---|
| D: segments, 12 threads | 64 s | 1.56M/s | 4.2 µs | 1.8 GiB | 5.6 GiB (60 B) | 1,110 µs | 1,428 µs | 1,067 µs |
| C: RocksDB, 12 threads | 151 s | 662k/s | 8.3 µs | 3.0 GiB | 14.7 GiB (158 B) | 113 µs | 359 µs | 73 µs |
| B: SQLite, 12 shards | 321 s | 312k/s | 21.0 µs | 3.5 GiB | 35.0 GiB (375 B) | 1,366 µs | 1,867 µs | 326 µs |
| B: SQLite, 4 shards | 323 s | 310k/s | 14.8 µs | 5.4 GiB | 31.6 GiB (339 B) | 782 µs | 2,283 µs | 292 µs |
| P: Postgres, 6 partitions per table | 396 s | 253k/s | 17.5 µs | 8.6 GiB | 57.0 GiB (612 B) | 765 µs | 1,676 µs | 506 µs |
| P, 3 GB sort memory per session | 405 s | 247k/s | 17.1 µs | 12.6 GiB | 57.0 GiB | 734 µs | 2,311 µs | 444 µs |
| A: SQLite, one file | 604 s | 166k/s | 10.6 µs | 5.9 GiB | 30.3 GiB (325 B) | 396 µs | 1,293 µs | 431 µs |

D, C, B and P keep pace with the sweep; A doesn't. P wrote 93.5 GB to make its 57 GB (83.5 GB with 3 GB of sort
memory).

### Results at 25M

| Variant | Wall | Rate | CPU per record | Peak memory | On disk (per record) | r1 | r2 | r3 |
|---|---|---|---|---|---|---|---|---|
| D: segments | 14.2 s | 1.76M/s | 4.4 µs | 1.2 GiB | 1.4 GiB (61 B) | 1,087 µs | 1,171 µs | 1,126 µs |
| C: RocksDB | 30.1 s | 831k/s | 8.7 µs | 2.0 GiB | 3.7 GiB (159 B) | 65 µs | 495 µs | 74 µs |
| B: 12 shards | 44.5 s | 562k/s | 15.9 µs | 3.3 GiB | 8.5 GiB (366 B) | 255 µs | 413 µs | 21 µs |
| U: 4 shards, tuned | 52.2 s | 479k/s | 8.3 µs | 4.8 GiB | 8.5 GiB (365 B) | 94 µs | 423 µs | 20 µs |
| B: 8 shards | 54.0 s | 463k/s | 13.0 µs | 3.1 GiB | 8.2 GiB (350 B) | 191 µs | 501 µs | 36 µs |
| U: 12 shards, tuned | 56.2 s | 445k/s | 12.6 µs | 9.1 GiB | 9.2 GiB (397 B) | 262 µs | 426 µs | 21 µs |
| B: 4 shards | 57.4 s | 435k/s | 10.3 µs | 4.2 GiB | 7.8 GiB (334 B) | 106 µs | 401 µs | 20 µs |
| P: 6 partitions per table | 59.9 s | 418k/s | 19.6 µs | 3.4 GiB | 14.4 GiB (617 B) | 275 µs | 495 µs | 236 µs |
| P: 12 partitions per table | 70.6 s | 354k/s | 20.3 µs | 3.2 GiB | 14.4 GiB (618 B) | 350 µs | 602 µs | 253 µs |
| T: one file, tuned | 172.8 s | 145k/s | 9.3 µs | 3.3 GiB | 8.2 GiB (354 B) | 49 µs | 503 µs | 26 µs |
| F: Postgres, 4 COPY workers, 6 sessions × 2 workers | 176.3 s | 142k/s | 29.0 µs | 6.6 GiB | 14.9 GiB (640 B) | 441 µs | 1,806 µs | 424 µs |
| A: one file | 178.9 s | 140k/s | 9.8 µs | 3.3 GiB | 7.5 GiB (323 B) | 57 µs | 440 µs | 21 µs |
| F: 8 COPY workers, 12 sessions | 208.3 s | 120k/s | 34.8 µs | 11.5 GiB | 14.9 GiB | 212 µs | 1,389 µs | 191 µs |
| S: stock SQLite, live indexes, one writer | 693.9 s | 36k/s | 21.7 µs | 0.3 GiB | 8.1 GiB (350 B) | 60 µs | 480 µs | 24 µs |
| E: multiwriter, live indexes, 4 writers | 765.2 s | 33k/s | 38.4 µs | 1.1 GiB | 8.4 GiB (362 B) | 66 µs | 614 µs | 25 µs |
| R: parallel REINDEX through multiwriter | failed | | | | | | | |
| W: page writer, `links_name` only | 16.7 s against `CREATE INDEX`'s 18.4 s | | | | | | | |

E with 12 writers was stopped: 4 writers had already shown that live writers don't scale.

### What it showed

- **SQLite builds each index on one core.** `CREATE INDEX` (`sqlite3RefillIndex`) scans, sorts, then inserts one cell
  at a time: about 440 ns per row, 30–45 MB/s per index, CPU-bound. Sharding is the only parallelism; 4 shards are 3×
  one file at 25M and 1.9× at 100M.
- **Tuning SQLite's sorter doesn't help.**
  - What T and U changed: sort files on D: instead of C: (`GetTempPath`), 8 sort threads (the most SQLite allows), at
    least 512 MiB of sort memory, and the name key stored so `links_mn` doesn't call `path_name_key` per row.
  - Results: one file 3% faster; 4 shards 9% faster; 12 shards *slower*, because 12 × 8 sort threads oversubscribe 12
    hardware threads (the load phase went from 14 s to 26 s).
  - The stored name key costs about 30 B per record; `links_mn` then builds as fast as `links_name` (18.6 s against
    18.1 s).
- **Live writers are hopeless for a first import:** 33–36k records/s with the indexes in place, with one writer or
  four (multiwriter retried 295 commits).
- **Parallel REINDEX through multiwriter can't work at this size.** Multiwriter holds a transaction's log in one
  memory buffer that doubles as it grows (`multiwriter_lane.c` `wal_write` in sqlite-multiwriter at commit `2386edd`; its clone was removed 2026-12-18), and SQLite refuses any single
  allocation over 2,147,483,391 bytes (`SQLITE_MAX_ALLOCATION_SIZE`, a compile-time cap that can't be raised). So no
  multiwriter transaction can write more than about 1 GiB of pages. `links_name` alone is 1.07 GB at 25M; both runs
  failed on `links_mn` with "out of memory". The method itself (indexes created empty on a dummy table, repointed
  through `writable_schema`, then one REINDEX per connection) works at 300k.
- **A page writer works but gains little as built.** W rebuilt `links_name` outside SQLite:
  - Keys from the stream, sorted by folder range in parallel, encoded as SQLite index records, laid out into leaf and
    interior pages (index b-trees hold each key once: a key between two pages sits in the parent), written through
    `sqlite_dbpage` in one transaction and registered in `sqlite_schema`.
  - Same page count as `CREATE INDEX` (261,205), `integrity_check(links)` clean, every sampled lookup right, and the
    planner uses it unasked.
  - 16.7 s against 18.4 s. About 6 s of it runs on one thread (layout, the `sqlite_dbpage` writes, the sync), and the
    parallel steps allocate per key. Its promise is building all ten indexes at once from one stream, which W doesn't do.
  - `sqlite_dbpage` grows the file but leaves the header's page count (offset 28); the writer has to set it, or
    SQLite reports "invalid rootpage".
- **Postgres has to be built the Postgres way.**
  - F loaded like SQLite (UNLOGGED tables, then `SET LOGGED`, then the indexes): 176 s at 25M. `SET LOGGED` rewrites
    the tables (45–55 s), and it wrote 64 GB.
  - P partitions `files` by reference range and `links` by folder range. Each partition is created, filled with
    `COPY … FREEZE` and indexed in one transaction under `wal_level = minimal`, so nothing goes to the WAL, rows are
    born frozen, and attaching a partition with a matching CHECK constraint skips validation. 60 s at 25M, as fast as
    4 SQLite shards.
  - Partitioned-index rules met on the way: a unique index on a partitioned table must contain the partition key; a
    partition's index that matches the parent's is attached automatically; a unique child index doesn't match a
    non-unique parent.
  - P slowed more than its size grew: 4× the records took 6.6× the time. Tripling the sort memory sped up `links_mn`
    (701 s summed over partitions → 426 s) but not the wall (396 → 405 s). P averaged 4.2 busy cores; the likely cause
    is that 57 GB of tables plus the server's memory no longer fit the file cache, so each of a partition's index
    builds re-reads it from disk (inferred, not traced).
- **Splitting by folder costs r1.** Shards and partitions are by folder, so a lookup by file reference asks each in
  turn: B's r1 is 2–3× A's, and P's plan scans every `links` partition.
- **What A would take in the app** (bulk mode on an empty catalog, or only some indexes deferred) is built, as V2 with W (decided 2026-12-09), in
  `FAST_FIRST_IMPORT_PLAN.md`, with its measurements.
- **C's numbers are a ceiling, not a like-for-like.** It builds 6 of A's 10 indexes with no triggers. The 2× over
  sharded SQLite may shrink with the other four, and incremental work (deletes, renames, compaction during a live scan)
  wasn't measured.

### RocksDB for the whole catalog: feasibility (2026-12-09)

A read-only study of the code and plans; effort figures are estimates.

- **Blockers:**
  - RocksDB allows one read-write process per database. Today a second process can open the catalog
    (`crates/catalog/tests/other_process.rs`), two `pg-driver` imports can share a home
    (`crates/driver/tests/two_instances.rs`), and scan leases in the catalog coordinate them. This lifts only once the
    server is the catalog's single writer: decided in `docs/webclient/WEB_CLIENT.md`, not built (`GUI_THREAD_PLAN.md`: "a plan, not
    started").
  - "The INSERT triggers stay" (`NTFS_MFT_SCAN_PLAN.md`, 2026-12-02). RocksDB has no triggers, so that decision would
    be reversed.
- **What moves to Rust:**
  - `baseline.sql` has 79 `CREATE TRIGGER`, 77 live: file state from its links, folder present counts, the counts
    row, duplicate runs, the `meta.seq` change feed that sync relies on, the import queues. A write path that skips
    the Rust hook silently breaks counts, duplicates or sync.
  - About 1,300 lines of baseline SQL, 1,068 lines of migrations (v2–v7) and 636 functions in `pg-catalog`, plus `pg-query`'s run-time SQL builder, with no planner.
  - The 31 secondary indexes (14 partial, 5 on expressions), unique and foreign-key rules, and cascades, kept by hand.
  - Migrations without DDL; a dump tool and a consistency checker in place of `sqlite3` and `integrity_check`.
- **Other costs:**
  - **Memory:** with the defaults, bloom filters and index blocks grow with the library (about 1 GB at 100M). Caching
    them in the block cache bounds them, at some cost to cold reads.
  - **Tools and tests:** 11 Python tools open the catalog with `sqlite3`, 343+ catalog tests use SQL fixtures, and the
    thumbnail cache reads catalog views and `sqlite_sequence`.
  - **Build:** RocksDB builds here with the repo's compiler settings (this bench). Unmeasured: CI cold-build time and
    binary size. It would need a fork under the fork policy.
- **Effort, as estimated:** 40–60 person-weeks for RocksDB everywhere; 15–25 for a hybrid (RocksDB for `files` and
  `links`, SQLite for the rest), which keeps both engines' costs and loses atomic commits across them and the grid's
  single snapshot; 8–15 for sharded SQLite, which keeps the triggers, SQL and tools but needs merges across shards for
  folder pages and global counts, and loses atomic commits across shards.

## Not verified

Turso's two-process mode under load, its crash recovery and speed at 70M; GlueSQL and KiteSQL hands-on; redb's
benchmark dataset size; seekdb's IVF_PQ on disk; Qdrant Edge, DiskANN3 and AlayaLite hands-on; multi-process access
for turbovec and Qdrant Edge; Lance on Windows rename semantics; Lightroom's own limits (Adobe's pages refused the
fetch); index sizes of trigram FTS5 on file names.

From §9: the cause of P's slowdown at 100M (the file cache is inferred, not traced); RocksDB under incremental
rescans, deletes and a live scan; C with all of A's indexes; the effort estimates of the RocksDB study; any engine
on the real E: rather than the synthetic volume (the app's own SQLite path has run on E: since 2026-12-09/10, only partly: stopped at 12,654,803 of ~97.6M files, `FAST_FIRST_IMPORT_PLAN.md` M6).
