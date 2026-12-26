# Database engines

Why the catalog is in SQLite, what else was looked at, and what was measured. The decision is RM15 of the [roadmap](../ROADMAP.md): SQLite stays, and the open comparisons of engines are closed. RM13 names section 6 for the search by pictures. The numbers of sections 6 and 9 are cited from elsewhere.

Checked in November and December 2026, with each project's own documents, its code where those disagreed, and small tests on this computer (i7-8700, 64 GB, an NVMe drive) with ready-made packages. A version is the one looked at.

## What the catalog needs

- 100 million files, larger than memory, on Windows, in the app's own process, from Rust.
- Rules kept by the database itself: triggers, checks, references, indexes over part of a table or over an expression.
- Lists that start at any place, with joins of about ten tables, while something else writes.
- Many small changes (a rating) beside large batches.

## 1. Engines for the catalog

| Engine | Triggers for each row, views | Two processes write | Why not |
|---|---|---|---|
| **SQLite** | Yes | Yes, one at a time | **Chosen.** One writer at a time is its real limit, and its sizes (281 TB, 2⁶⁴ rows) are far away |
| **Turso** 0.8.3, SQLite written anew in Rust | Yes | Experimental | Took twice as long here. No `incremental_vacuum`. Uses an index over part of a table only if the query repeats its condition exactly |
| **Postgres** 18.6 in the app | Yes | Yes | The only other one that has everything, but it is a server process to ship, start and stop. Triggers made inserts 7 times slower |
| **DuckDB** 2.0 | For a statement only | No | Counts by groups 150 times faster than SQLite, single changes 50 to 70 times slower |
| **SurrealDB** 3.3 | Events | No | A count by groups over 1 million rows took 20 s. No joins |
| **Stoolap** 0.4.2 | No | No | Its indexes cover only rows in memory |
| **seekdb** 1.4.0 | Yes | Through a server | A server process of 127 MB |
| **CozoDB** 0.7.6 | Triggers, no views | On SQLite only | Not maintained since 2024 |
| KiteSQL, GlueSQL, chDB, pgrust, HelixDB, Grafeo | | | No bytes as a type; no indexes; no Windows; not finished; one process at a time; the main store in memory |
| redb, fjall, LMDB, RocksDB | None | Partly | Stores of keys and values: queries, indexes, triggers and migrations would have to be written |

Two million rows with random keys of 32 bytes:

| | Insert, rows a second | Find by key | Count by groups | A page of 200 | Change one row |
|---|---|---|---|---|---|
| SQLite | 48,000 to 55,000 | 11 µs | 610 to 860 ms | 0.15 ms | 76 to 101 µs |
| DuckDB | 74,000 | 1.3 ms | 4 ms | 16 ms | 5.4 ms |
| Stoolap | 48,000 | 14 ms | 42 ms | 592 ms | 32 µs |

**What would grow with the library in any engine** is the app's own: reading a whole list, counting by reading all rows, and inserting random keys into an index that doesn't fit in memory. Pages, stored counts and sorted batches answer these.

**What other photo programs use:** Lightroom, digiKam, Ente and lap use SQLite, Spacedrive too; Immich uses Postgres, PhotoPrism MariaDB, Urocissa redb. The pattern is a database in the app, vectors in an index of their own, search by three letters, and caches in files of their own.

## 5. Text search

- **SQLite's FTS5 with three-letter pieces** finds any part of a name, from three letters on. It can work without keeping the text (`content=''`) and delete entries all the same (`contentless_delete=1`), and without positions (`detail=none`) it is far smaller. RM13 has the design.
- **tantivy** for text with a ranking, such as captions. An open fault on Windows: a commit can fail with "PermissionDenied" while pieces are merged (#2847).
- **SeekStorm** can't search inside words.

## 6. Search by pictures at 70 million

Only an engine whose memory doesn't grow with the library counts (RM13).

| Stored as | 512 numbers (SSCD) | 1152 numbers (SigLIP 2) |
|---|---|---|
| 16-bit numbers, the source | 72 GB | 161 GB |
| 8 bits | 36 GB | 81 GB |
| 4 bits | 18 GB | 40 GB |
| 2 bits | 9 GB | 20 GB |
| 1 bit | 4.5 GB | 10 GB |

One million random vectors of 768 numbers. Random data is the worst case for how much is found, so this shows the storage and not the pictures.

| Engine | Build | Peak of memory | Found of the 10 nearest, and time |
|---|---|---|---|
| turbovec, 4 bits, reads everything | 25 s | 3.9 GB | 0.79 in 25 ms. With 100 candidates compared again: 1.00 in 69 ms |
| turbovec, 2 bits | 10 s | 3.5 GB | 0.40 in 12 ms. With 300 compared again: 0.98 in 48 ms |
| zvec, IVF-RaBitQ 4 bits | 432 s | 14.1 GB | 0.997 in 98 ms |
| Lance, IVF_RQ 4 bits | 113 s | 4.4 GB | 0.99 in 52 ms. With a filter that keeps 1 in 10 and 64 parts: 0.145 |
| zvec, DiskANN | Stopped after 54 minutes | 9.4 GB | |

**The candidates,** in the order to try them on real vectors:

| Engine | In the app, from Rust, on Windows | Index for 70 million | Notes |
|---|---|---|---|
| Reading all vectors at 2 bits, then comparing the best again | Own code, or turbovec 1.1.2 | None | About 1 to 3 s for each search, growing with the library; turbovec keeps the whole index in memory |
| **Lance** 14 | Yes | On disk, about 8 GB, with a cache of fixed size | New rows are read in full until the index is brought up to date. Finds less under a narrow filter |
| **zvec** 0.8.0 | Yes, through C | On disk | Heavy to build, and keeps its own copy of the vectors |
| **Qdrant Edge** 0.9 | Yes | HNSW in tiers | Not tried. Building it for 70 million is the open cost |
| **DiskANN3** 0.61 | Yes | On disk | Needs code of the app's own for its files. The disk part can't be changed after it is built |

Not usable here: VectorChord, PipeANN, vsag and SatoriDB (no Windows, or only in Postgres), AlayaLite (AGPL), and the indexes of DuckDB, USearch, hnswlib and Chroma, which stay in memory.

**From others, at 100 million:** reading everything at 4 bits took 5.7 s for a search, at 2 bits 3.2 s. VectorChord built its index in 18 minutes with 12 GB. For each engine are measured: how much it finds against an exact search, also under a folder's filter, the time, the memory, the build, and the cost of 10,000 new pictures.

## 7. Groups of duplicates

A table of groups, and SQLite's recursive queries where a walk is needed, are enough. Graph databases keep their store in memory or allow one writer only.

## 9. Building a catalog at once

How fast a catalog of 25 and 100 million files can be made, with `files`, `links` and their indexes. The bench is `eval/catalog-ceiling`, whose README has the variants. The input is made up, in the order of the drive's table.

| Variant | 25 million | 100 million | On disk, a file | Finding a file by its number, at 100 million |
|---|---|---|---|---|
| SQLite, one file, indexes made afterwards (A) | 179 s | 604 s | 325 B | 0.4 ms |
| SQLite, 4 files by folder (B) | 57 s | 323 s | 339 B | 0.8 ms |
| SQLite, 12 files (B) | 45 s | 321 s | 375 B | 1.4 ms |
| SQLite, indexes kept up while writing, one writer (S) | 694 s | — | 350 B | — |
| The same, four writers (E) | 765 s | — | 362 B | — |
| Postgres, 6 partitions a table (P) | 60 s | 396 s | 612 B | 0.8 ms |
| RocksDB, 6 of the 10 indexes, no triggers (C) | 30 s | 151 s | 158 B | 0.1 ms |
| Only the drive's table, in the app's own format (D) | 14 s | 64 s | 60 B | 1.1 ms |

- **SQLite makes an index on one core,** at about 440 ns a row. More threads and memory for sorting gained 3 to 9%.
- **Several writers don't help** while indexes are kept up.
- **Making all indexes at once through an add-on for several writers failed:** it keeps a transaction's log in one block of memory, and SQLite refuses more than 2 GB for one.
- **Writing an index's pages by own code** took 16.7 s against 18.4 s for SQLite, for one index. Such code must also set the number of pages in the file's head.
- **Splitting by folder** makes a search by file number ask each part in turn.
- With the app's own settings (a write-ahead log, checked references) A took 248 s for 25 million.

**RocksDB for the whole catalog** was studied: about 80 triggers, 31 indexes, the rules of uniqueness and references, migrations, the statements made at run time and the tools would all have to be written, an estimated 40 to 60 weeks of a person's work. A mix of both engines loses the transaction across them.

## When to look again

Turso, once writing from several processes on Windows is no longer experimental and passes a crash test, `incremental_vacuum` works, tables `WITHOUT ROWID` can have indexes and references, own functions can be added, and it is as fast as SQLite at this size. The catalog's layout was tried on 0.9.0-pre.5 (2026-11-14), which lacked the last three; adding rows went at 0.55 of SQLite's speed and finding by key at 0.26.
