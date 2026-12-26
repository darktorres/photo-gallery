# The catalog's size: what is left

> Record: content as of commit `26a39a84`, 2026-12-25.

The catalog holds 97.7 million files in 47.6 GB, 487 bytes each. With every pass of today's design it would grow to about 120 GB. This file holds what changes that, and the figures it rests on. The [roadmap](../ROADMAP.md) decides the order of names (RM29), how hashes are stored (RM14) and what is compacted (RM6).

## Status

Every row is open.

| ID | Task | Stage |
|---|---|---|
| D1 | One order for names that have the same key | 3, first points |
| D1 | Two folders of one parent whose names differ only by case are two folders | 2, step 2 (RM30) |
| W10 (also A1) | The index `links_name` is not made in the new file | 3 |
| B1 | The hashes stand in a table of their own | Hash storage; the table is made in stage 3 |
| B3 | Only hashes that two or more files have are counted | Hash storage |
| B4 | The hash of a file's bytes is cut to 16 bytes | Hash storage |
| — | The sizes are measured again after the passes have run over E: | After the hash storage |

## Names (D1)

What counts as one name is in [NAMES](../reference/NAMES.md) and stays. Two things are open:

- **The order isn't total.** Two links with the same key are ordered by their row's number (`grid.rs`), which isn't the same in a catalog made again. The order goes on with the exact name, the volume and the file reference (RM8's list position).
- **Folders that differ only by case.** Windows allows a folder in which case counts, with `Photos` and `photos` in it. The rule `UNIQUE(parent_id, name_key)` joins them today, and so does the rebuild (`crates/catalog/src/rebuild/folders.rs`).

## `links_name` (W10)

The index holds each name a third time: 6.4 GB. No statement asks for it. Seven reads of a folder choose it today, since SQLite can't tell which index is better, and each works as well with `links_fm`: `folder_rows_of` (`seen.rs`), `DELETE_LINKS`, `files_of`, `removal.finish.kept` and `volumes_under` (`removal.rs`), `files_under` (`lookup.rs`) and `FOLDER_LINKS`
(`roots.rs`, in tests only).

First comes a test that lists every statement of a scan, an import and the lists beside them, each with the index it uses, and fails when that changes. It covers the walk's reads (`seen.rs`, `roots.rs`), the writer and the triggers it sets off (`writers.rs`), the pairing (`pair.rs`), and what reads meanwhile: the tree, the list, the filter counts, lookups and the work of the passes. It is run
without statistics, as in the app.

## Hashes

| ID | What | Saves | What it touches |
|---|---|---|---|
| B1 | The hashes leave `analysis`. The list joins that table for every photo, and with the hashes in it the list's pages grow by 70% | No room (it costs about 1.9 GB), but the list's reads stay as they are | The filter for duplicates, the triggers of `hash_runs`, the rebuild |
| B3 | `hash_runs` holds a row for a hash only from the second file on. 89% of the files have no copy with the same bytes | About 6 to 7 GB | The filter already reads "no row" as "no copy". The triggers find the first file through one of the two hash indexes, so one of the two that `BOUNDED_MEMORY_PLAN` 6.5.6 drops stays |
| B4 | BLAKE3 cut from 32 to 16 bytes | At least 4.7 GB, since it stands in three places | Every place that writes it, also the one after a rating was written into a photo (`queue.rs`). The chance of two files meeting is about 10⁻²³ at 100 million |

## Figures

Measured on the user's catalog on 2026-12-20, by reading only.

| Object | GB | Bytes a file | |
|---|---|---|---|
| `links` | 9.3 | 95 | The name, 44 bytes on average, and copies of size and dates |
| `files` | 6.6 | 67 | |
| `links_mn` | 6.5 | 67 | The name again, as its key |
| `analysis` | 6.5 | 66 | No hashes yet |
| `links_name` | 6.4 | 66 | The name a third time |
| `files_identity` | 2.4 | 25 | |
| `links_fm`, `links_file`, `files_seq` | 5.2 | 53 | |
| `files_borders_due`, `files_present_order`, `hashes_owed` | 4.2 | 44 | Removed in stages 2 and 3, for one list of open work |
| Folders | 0.4 | 4 | |
| **All** | **47.6** | **487** | 11% of the pages' room is empty |

What the passes add with today's design, measured on 41,128 files of 119 folders of E::

| | Bytes a file | At 97.7 million |
|---|---|---|
| Hashes in `analysis` | 194 | 18.9 GB |
| `hash_runs` | 78 | 7.6 GB |
| The two hash indexes | 72 | 7.0 GB |
| Placeholders | 52 | 5.1 GB |
| Borders | 20 | 1.9 GB |
| Pairs of similar pictures in the same folder | 24 | 2.3 GB |

- **Pairs between folders would be the largest part,** 31 to 36 GB: 91% of them join files with the same bytes. One picture that says "image removed" may stand in the catalog 46,000 times. The roadmap keeps such pairs out of the near-duplicate search (B6, under Later).
- About 11% of the files have a copy with the same bytes (34 of 300 taken at random).
- **Compacting** (`VACUUM INTO`) took 33 minutes for this catalog, on one NVMe drive with other work beside it, and gave 42.6 GB.

The conversion of the catalog and its room are in RM10a and RM20.
