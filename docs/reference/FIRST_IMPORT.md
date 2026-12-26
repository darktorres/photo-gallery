# How a first scan writes quickly

What makes the scan of a large folder that isn't in the catalog yet fast, and what was measured. The code names these by letter. The probe is `crates/bench/examples/first_import_probe.rs`: the app's own walk over a made-up tree shaped like a real drive (about 170 files a folder, sizes unevenly spread, 0.5% hard links), into a catalog prepared
as the app prepares it.

## What is built

| | What | Where |
|---|---|---|
| P | The pairing tests whether a file is below the root by joining the link's own folder, not by a list of all folders below the root. The list was made again for each page, so the cost grew with the square of the library | `link_folder_under_root!` in `sql.rs`, `pair.rs` |
| Step 3 | New files of a folder that held no link when the walk began are stored as settled, and the pairing at the end has nothing to do for them. No candidate can exist: each would need a link in that folder, or below the root, that the walk did not see. If the walk itself takes a name away from a file (a displace), its settled files are unsettled in that transaction | `holds_no_link` in `roots.rs`, `SETTLED` in `seen_count.rs`, `unsettle` in `writers.rs` |
| W | The walk's batches, the pairing's pages and the marking of missing files hold the write-ahead log under its ceiling | `background_transaction` in `batch.rs` |
| V2, N | Two indexes, `files_to_import` and `files_present_order`, are left out during a walk that begins on an empty catalog, and made when it ends. Each saves more than its making costs; `files_seq` and `links_name` did not | `deferred.rs`, `deferred_ddl.rs` |
| R1 | A first scan that was stopped goes on in the same way: the root has no finished walk, no folder outside it holds a link, and every file is on its volume | `first_walk_continues` in `deferred_ddl.rs` |
| R6 | A walk stopped by the app's close makes no index, and one being made is broken off. It stays owed | `deferred_ddl.rs` |
| T | The triggers on links sort nothing: they take the latest date, then the largest size at it, by `max()` | `migrations/v4_link_triggers_unsorted.sql` |
| H | The hook that measures SQL installs SQLite's callback itself, and drops each start of a trigger's program after two bytes | `crates/dbfile/src/profile.rs` |
| J | A statement's own journal stays in memory up to 32 MiB | `crates/dbfile/src/config.rs` |
| K | A walk has a page cache of 64 MiB, and gives it back at its end | `WALK_CACHE` in `crates/scan/src/pace.rs` |
| L, R2 | A walk that began on an empty catalog doesn't look for earlier states of a file, since there are none | `scan_lease.rs`, `seen.rs` |
| R3 | A batch is gathered in memory and written in inserts of many rows. Its new identities are found by one statement for each volume | `writers.rs` |

Stage 2 of the [roadmap](../ROADMAP.md) takes V2, N and R6 out again: no index is left out of a first scan any more (RM27, RM33). What they saved is accepted as the cost.

**Decided by the owner:** the triggers on inserts stay, though a set-based count at the end would be faster (RM35). A folder's first listing ends after 16,384 entries, so one that fails later is partly recorded ("3.1.4c, D9" in the scan's comments).

## What was measured

Release build, an NVMe drive, December 2026.

| First scan of | Before | With P | With step 3 | With V2 and W | With T, H, J, K, L, N | With R2 and R3 |
|---|---|---|---|---|---|---|
| 1 million files | 96 s | 82 s | 55 s | 42 s | 26 s | 20 to 21 s |
| 5 million files | 941 s | 493 s | 274 s | 263 s | 139 s | — |

- **It is limited by the processor,** on one core: processor time and elapsed time are equal. Its reads and writes cost as calls, not as waits.
- **Where 139 s for 5 million files went:** 58 s for the two inserts of files and links, 25 s to gather the batches, 14 s for the commits, 11 s to copy the log at its ceiling, 7 s for folders, 7 s for the two indexes.
- **The triggers on inserts** took 3.8 to 5.2 s of 20 to 21 s at 1 million files, and the index for the order of names 1.0 to 2.4 s.
- **A later scan** that finds 10,000 new files in 1 million took 10 s. A second root of 1 million files beside 5 million took 50 s with step 3.
- **Making indexes afterwards:** all ten on files and links took 6 s at 1 million files and 34 s at 5 million. One index of the size of `links_mn` writes 156 MB of log at 5 million, so about 3 GB at 100 million (calculated), and holds the writer throughout.
- **With the app's settings** (a write-ahead log, checks of references) a bulk load of 25 million rows took 248 s, against 182 s without them.
- **Crashes.** Killed 40 seconds into a scan of 1 million files, the catalog was whole, with every stored batch, and opened in 1 second.
- **Tried and not worth it** (November 2026, 4,000 and 200,000 files): one link-time build for all Rust code saved 0.7% (SQLite is C, so it gains nothing); leaving out unused parts of SQLite saved nothing; mapping the file doesn't touch most of the copying, which is of the statement's own journal.
- **SQLite's settings.** Without its memory statistics the writes are 10% faster. With 200 small buffers of 1,200 bytes for each connection, in place of the 48 KB it takes by itself, they take a quarter to a half less time on Windows. Both are set in the build (`crates/catalog/src/core.rs` tests it).
- **The earlier state of a file** (`prior_states`) is read when its folder is listed, before the batch's own transaction. Read inside it, a rating written in between would be overwritten.
- **Listing with cold caches:** 200,000 files took 1.09 s on one thread and 0.16 s on eight, on the NVMe drive.
- **On E:** (a hard disk, 2026-12-09): in the first five minutes the listing was the limit, 2,300 to 19,400 files a second. After that it was the writer, 32,000 to 42,000 a second. The catalog grew by about 355 bytes a file, against 229 in the probe; the reason isn't known. On 2026-12-10, 55.8 million files and 112,790 folders took 42 minutes.
