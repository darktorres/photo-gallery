# Plan: a faster first import of a very large volume

> Record: content as of commit `02bbdc55`, 2026-12-08.

The record's date is the commit's own date. 2026-12-18: the record header said 2026-12-09, and later rows are recorded below.

Line citations were checked against `02bbdc55`; they have moved at HEAD, so read them as cites of that commit (rows R1–R3 and R6 cite code added in `856bea70`). The exception: `docs/plans/DATABASE.md` §9 and `eval/catalog-ceiling/`,
which were checked in the working tree of that day. "User decision" marks the user's own decisions, past or owed;
"inferred" marks what was not read from the code or a measurement. Step numbers are build steps, in build order.
M-numbers are measurements; they come before any build step.

## Status

One row per task. A row changes state only when its evidence (a commit, a file and line, a log, or a test) is recorded
in the row.

| ID | Task | State | Evidence | Next |
|---|---|---|---|---|
| 0 | Index-use census: plan tests for every statement an import runs or reads beside | Not started | — | Gives the deferrable set its evidence |
| M1 | Today's path at 1M and ~5M (synthetic listing, scratch home): rate and where the time goes | Measured 2026-12-09 | Results: M1 (`crates/bench/examples/first_import_probe.rs`) | — |
| M2 | Attribution: lane cache, the deferred set, settled writes, the identity re-join, triggers (reference only) | Measured 2026-12-09, except the identity re-join | Results: M2; the pairing's query shape | The identity re-join (d) needs a code change to measure |
| M2a | Later imports: a rescan finding 1% new files, a second root into a filled catalog | Measured 2026-12-09 | Results: later imports | — |
| M3 | Building the deferred indexes and the set-based recompute after the walk, at 1M and 5M, with the app's PRAGMAs | Measured 2026-12-09 | Results: M3 | The write-lock hold equals each build's time |
| M4 | `eval/catalog-ceiling` A with the app's PRAGMAs (WAL, synchronous NORMAL, foreign keys on) at 25M | Measured 2026-12-09 | Results: M4 | — |
| M5 | Crash restart at each phase, 1M, scratch | Measured 2026-12-09 (mid-walk; mid-build without the marker) | Results: M5 | Mid-build with the marker: after step 1 |
| P | The pairing's subtree test joins the link's own folder instead of `IN (SELECT … folders under the root)`, in `fresh_rows` and `MOVED` | Built 2026-12-09; measured | `link_folder_under_root!` (`sql.rs`); `FRESH_ROWS` and `MOVED` (`pair.rs`); plan tests `a_batch_of_fresh_rows_seeks_the_set_and_tests_each_rows_folder`, `tier_two_seeks_the_identity_index`; Results: after P | — |
| W | The walk and the pairing hold the WAL under D18's ceiling | Built 2026-12-09 | `batch::background_transaction` begins `Catalog::tx` (every background pass's batch), the pairing's pages and the sweep's marks; test `a_walks_batches_pairing_and_sweep_hold_the_wal_under_its_ceiling`; measured (Results: V2 and W): WAL peak 538–554 MB at 1M and 5M; 13 ceiling checkpoints, 20.6 s, in a 5M walk | — |
| D1 | User decision: V1 or V2, after M1–M4 | Decided 2026-12-09: V2, with W | User: "do both v2 and w"; D2 empty catalog only, D4 in Prepare, the builds an exception to the WAL ceiling (each followed by a TRUNCATE checkpoint) | — |
| 1 | Deferred-objects marker; the schema check accepts it; Prepare finishes the owed DDL | Built 2026-12-09 | Migration v3 `deferred_ddl` (`migrations/v3_deferred_ddl.sql`); `schema::mismatch` leaves out what is set aside and missing (`pg_dbfile::Schema::without`); `open.rs` Prepare builds the rows of walks whose lease is gone (unless a pending walk continues the first import, R6) (`deferred_ddl::build_orphaned`, `PreparePhase::Index`); the table's reads, gates and builds are the leaf `deferred_ddl.rs`, below `core` and `schema` (the module-cycle check), and the walk's and the catalog's methods `deferred.rs`; tests in both | — |
| 2 | Gates: passes and readers that need a deferred index wait for it | Built 2026-12-09 | `deferred_ddl::gate` in `import_cursor`, `pairing_work_on`, `placeholders_cursor`, `thumb_walk_page`, `thumb_candidates` (with a checkpoint); `Error::IndexesSetAside`, skipped by `skip_while_upgrading`; the Thumbs and Placeholders passes skip (`Catalog::walks_ready`); `Handed::IndexesBuilt` wakes every lane | — |
| 3 | A first import into an empty catalog writes its rows settled (`unpaired = 0`) and skips the end pairing | Built 2026-12-09, per folder (step 3, as built) | `roots::holds_no_link`, `seen_count::SETTLED`, `writers::unsettle`; equivalence test `a_settled_first_walk_ends_as_the_one_the_pairing_decides`; Results: after step 3 (5M: 493 to 274 s) | — |
| 4 | Defer the set around the walk; build it after the walk, before the Import pass | Built 2026-12-09 | `ScanLease::set_aside_indexes` after the lease (`pg_scan::run::walk_paced`), `Catalog::build_set_aside` when the walk ends, unless it was stopped (R6); set `deferred_ddl::DEFERRABLE`; test `a_first_import_sets_its_indexes_aside_and_makes_them_again_unless_stopped`; measured (Results: V2 and W): 1M 49.5 → 42.0 s, 5M 298.0 → 262.8 s, builds 3.9 s and 20.6 s | — |
| 5 | Crash and stop: owed builds resume | Built 2026-12-09 | A failed walk builds before it returns; a stopped walk makes no index and leaves its rows owed (R6); a crash's are built by the next Prepare once the dead lease has expired, unless a pending walk will continue a first import (R6) (test `prepare_makes_a_crashed_walks_indexes_and_leaves_a_live_walks`), or by the next walk as it begins (`Catalog::build_orphaned`, test `a_walk_makes_a_crashed_walks_indexes_once_its_lease_has_expired`); a crash 30 s into a 1M walk measured: clean, rebuilt by the next walk, none owed after it | A crash mid-build (`abort=build`), not run: each build is one transaction, so it is the walk's case |
| B | Breakdown of a first import after V2 and W: the walk's steps reconciled, a CPU profile, CPU against I/O, one variant per trigger and per deferred index | Measured 2026-12-09 | Results: the breakdown; `first_import_probe` `droptrig=` and its `PROC` line; the walk's `scan.batch_flush` no longer counts the catalog's flush twice (`scan.flush_staged`) | — |
| T | The link triggers cost the same per row whatever the file's links: no sort, no temporary B-tree | Built 2026-12-09; measured with H–N | Migration v4 (`migrations/v4_link_triggers_unsorted.sql`): `links_file_*` take the greatest mtime, then the greatest size at it, by `max()`; the unpark triggers run only when a parked write exists; tests `the_unsorted_link_triggers_keep_the_sorted_ones_rules` (v3 against v4, 200 seeds × 40 operations), `a_links_write_sorts_nothing_in_its_triggers`; Results: all six | — |
| H | The SQL profiling hook costs nothing per execution that it can do once per statement | Built 2026-12-09; measured with T–N | `pg_dbfile::profile` installs SQLite's trace callback itself (rusqlite's converted every start's text, trigger programs' included): a start is dropped on its first two bytes, the end reads `sqlite3_sql` and the recompile counter directly; the hook's state is the connection's client data; the `trace` feature dropped from `pg-dbfile` | — |
| J | A statement's subjournal kept in memory up to a fixed size | Built 2026-12-09; measured with T–N | `pg_dbfile::configure_sqlite` (`SQLITE_CONFIG_STMTJRNL_SPILL` 32 MiB, `STMT_JOURNAL_MEMORY`), called before every production open; test `tests/configure_sqlite.rs` (a process of its own) | — |
| K | The lane's page cache during a walk: a fixed size | Built 2026-12-09, 64 MiB, no sweep; measured with T–N | `Catalog::cache_at_least`, held by `pg_scan::run::walk_paced` for the walk and its builds (`pg_scan::WALK_CACHE`), restored and given back when it ends | A sweep, if the remaining reads matter |
| L | The walk looks a new file up by identity once, not in both `prior_states` and `record_file` | Built 2026-12-09; measured with T–N | A walk that began on a catalog with no files reads no rows by identity before its batch (`ScanLease::prior_states`, `began_empty` set by `set_aside_indexes`): `None` is the prior that never overwrites a row, and `record_file`'s lookup in the transaction stays the authority | — |
| N | The deferred set narrowed to `files_to_import` and `files_present_order` | Built 2026-12-09; measured with T–L | `deferred_ddl::DEFERRABLE`; the gates unchanged (they name what each read needs); the builds' sorts on 4 helper threads (`PRAGMA threads`, `BUILD_THREADS`), set back after | — |
| 6 | Tracing and docs | Tracing built; docs not started (2026-12-18: `scan.defer`, `scan.index`, `scan.flush_staged` exist at `deferred.rs:46`, `deferred_ddl.rs:159`, `tx.rs:23`; `docs/reference/LOGGING.md` names none of them) | — | — |
| 7 | Verification | Not started | — | — |
| M6 | Real E: run with the chosen variant | Measured 2026-12-09 (partial: paused, then stopped by closing the app at 12,654,803 of E:'s ~97.6M files) | Run log `D:\PhotoGallery\home\logs\20261210-004640-694-92672.log` (not in the repo); Results: M6 | A complete run, the user's to start |
| R1 | A stopped first import continues on its fast path (user decision D7) | Built 2026-12-10; measured | `deferred_ddl::first_walk_continues`: the root has no finished walk, no folder outside it holds a link, and every file is on its volume. Then its next walk takes the stopped walk's owed indexes over (`adopt_orphaned`) and keeps them set aside, and writes settled the new files of the folders it makes (`seen_count::Settling::NewFolders`, chosen by `roots::settling`; `FLUSH_FILES` decides each row's `unpaired`), so its end pairing reads only the rest. L and R2 stay off on a continued walk: a row the stopped walk wrote needs its prior. Tests `pair::a_continued_first_import_ends_as_the_one_the_pairing_decides`, `writers::a_continued_first_import_settles_only_the_new_files_of_the_folders_it_makes`, the `deferred.rs` and `run.rs` tests; Results: the E: proposals | — |
| R2 | A walk that began on an empty catalog skips the relist's per-entry probe | Built 2026-12-10; measured | `ScanLease::probe` answers `Changed { prior: None }` with no read when the walk began empty (as row L does for `prior_states`); tests `scan_lease.rs` (no row read), `run.rs` (a streamed folder with a hard-link pair across a batch commit and a write-back mid-listing, the same rows with and without probes); Results: the E: proposals | — |
| R3 | Staging set-based, bounded by the batch | Built 2026-12-10; measured | The stage is held in memory by the transaction and written at the commit in multi-row inserts; `ScanWriter::classify` finds a batch's new identities in one statement per volume, so their records read nothing; a second name of a new file is found in memory; the flush's seen marks are one statement per set. Reopens `NTFS_MFT_SCAN_PLAN.md`'s "seen marks stay per row" for the new rows (recorded there). Test `the_batch_writer_writes_what_the_row_by_row_writer_did` (32 seeds, both path rules); Results: the E: proposals | — |
| M7 | The inserts' split: the INSERT triggers and `links_mn`, three alternating 1M runs each | Measured 2026-12-10 | Results: the E: proposals (`first_import_probe` `notrig` and `drop=links_mn`) | D8 |
| M8 | Real E: partial run on `856bea70` (R2, R3, R6) | Measured 2026-12-10 (paused at 2,534 s: 55.8M files, 112,790 folders) | Run log `20261210-124336-083-101516` (see FIRST_IMPORT_FOLLOWUPS_PLAN.md) | — |
| R4 | A first import's INSERT-trigger work once per batch | Not started | M7: the triggers are 3.8–5.2 s of a 1M walk of 20–21 s | D8, the user's |
| R5 | A pipelined writer: the walk decides batch N+1 while batch N commits | Not started | Phase 2 of the E: import ran 32k–42k files/s on one core (Results: M6); blocked today by `temp.scan_seen` being one connection's and `ScanLease` holding the catalog by `&mut` | Judged after R4 (decided 2026-12-09: later) |
| R6 | A walk stopped for the app's close makes no index; a running build is interrupted | Built 2026-12-10 | `deferred_ddl` runs each build with a watcher that interrupts it at the stop (`sqlite3_interrupt`; the transaction rolls back and the row stays owed); `pg_scan::run` builds when the walk ends, complete or failed, unless it was stopped; Prepare (D4) leaves owed rows to a pending walk that continues a first import (R1), and otherwise builds them; test `a_stop_interrupts_the_running_build_and_leaves_it_owed`, `a_first_import_sets_its_indexes_aside_and_makes_them_again_unless_stopped`; `IMPORT_FAILURES_PLAN.md` row B for the close | A preempted complete walk can leave Import gated until the next walk begins |

## Context

**The goal.** E: holds about 100M files. Its first import should build the catalog much faster than today. The MFT
sweep reads E: in 7.8 minutes, so keeping pace with it means about 210k records/s (DATABASE.md §9).

**Today's path.** Status: this describes `02bbdc55`. The stage is now held in memory and written at the commit in multi-row inserts (R3); `ScanWriter::classify` finds a batch's new identities in one statement per volume (R3); a first import's rows are written settled (step 3, R1); the walk's page cache is 64 MiB (`WALK_CACHE_KIB`, row K), not the lane's 8 MiB.

- The walk (`crates/scan/src/walk.rs:1977`) commits a batch every 10,000 entries (`write_batch`, `walk.rs:704-797`).
- `ScanWriter::record_file` (`crates/catalog/src/writers.rs:559-659`) looks each file up by identity (`known`,
  `writers.rs:385-392`). It stages new rows in `temp.scan_new` (`writers.rs:48-53`).
- `Tx::commit` (`crates/catalog/src/tx.rs:83-94`) writes them with one `INSERT … SELECT` per table (`FLUSH_FILES` and
  `FLUSH_LINKS`, `writers.rs:59-71`). The links are joined back to their files by identity.
- After the walk, the pairing reads every fresh row (`walk.rs:2179`; `crates/catalog/src/pair.rs`). A complete walk then
  marks missing (`walk.rs:2187-2191`).

**Measured.**

- **The real import of E:** 2,000–6,500 files/s over the first 5.4M files of a run that did not finish, bound by
  `scan.write_batch`, with link inserts at 12–28 µs/row. Run log `D:\PhotoGallery\home\logs\20261208-181433-720-59472.log`
  (not in the repo). The 2026-12-09 run: Results, M6. A second, partial run on 2026-12-10, on `856bea70` (R2, R3, R6), paused at 2,534 s with 55.8M files and 112,790 folders (M8).
- **Bench A** (DATABASE.md §9): one SQLite file loaded in rowid order without secondary indexes, then the 10 indexes,
  then the triggers. 25M in 179 s; 100M in 604 s (166k rec/s). Each CREATE INDEX runs on one core at about 440 ns/row,
  and tuning the sorter gained at most 9%.
- **Bench S** (DATABASE.md §9): live indexes, one writer, no triggers, foreign keys off, a 64 MiB cache. 36k rec/s at
  25M (`eval/catalog-ceiling/src/sqlite.rs` at `eed7b881`: `live` at :266-282, the writers' 64 MiB cache at :310).
- **Staged inserts** of 4,000 new files (`NTFS_MFT_SCAN_PLAN.md:945-950`): 71–89 ms with the triggers, 29–36 ms
  without. So the triggers cost about 10–13 µs per file on a small catalog.
- **A rescan's relist** costs about 24 µs per entry on the walk's own thread (`IMPORT_TRACING_PLAN.md:58`, F5).

**What bench A left out.**

- **Its settings:** `journal_mode = OFF`, `synchronous = OFF`, `locking_mode = EXCLUSIVE` and `foreign_keys = OFF`
  (`sqlite.rs:180`). The app runs WAL, `synchronous = NORMAL`, foreign keys on and `journal_size_limit`
  (`crates/catalog/src/schema.rs:147-148`).
- **The triggers' work:** it wrote `folders.present` and the counts row from the generator (`sqlite.rs:121-144`) and
  dropped every trigger (`sqlite.rs:196-198`), so it never paid for the recompute.
- **Everything around the write:** pairing, lookups, hard links, the walk, a crash, readers.

**What this suggests (inferred).** Today's real import runs 5–18× slower than S, so most of its cost is not live index
maintenance. The candidates, which M1/M2 must separate before a variant is chosen:

- the per-file lookups (`known`, `writers.rs:385-392`; the identity re-join, `writers.rs:66-71`);
- the trigger subqueries (`baseline.sql:776-784`, before migration v4 replaced them);
- the end pairing over every fresh row;
- the lane's 8 MiB page cache (before row K; the walk's cache is now 64 MiB) (`Role::Lane` gets `DEFAULT_KIB`, `crates/catalog/src/role.rs:61, 65-82`) against indexes
  of hundreds of MB.

**Rules this plan keeps.**

- RAM doesn't grow with the library, and nothing is capped. A fixed working set chosen for speed is allowed
  (`BOUNDED_MEMORY_PLAN.md:401-406`).
- The WAL ceiling is 512 MiB (D18, `BOUNDED_MEMORY_PLAN.md:711`).
- "The INSERT triggers stay" (user decision, `NTFS_MFT_SCAN_PLAN.md:936`).
- The schema is edited in place until the first release (`BOUNDED_MEMORY_PLAN.md:410-412`).

### Two facts that bind both variants

1. **A dropped index is schema drift.** Every `Catalog::open` refuses drift (`crates/catalog/src/open.rs:125-127`). That
   includes each lane's round (`crates/library/src/lane.rs:334`) and the app's readers. `Prepare` would classify it as
   `RebuildCarry`, a full rebuild, while nothing is released (`crates/catalog/src/classify.rs:67-77`). So any deferral
   needs a marker that the schema check accepts.
2. **Many readers name their index with `INDEXED BY`, which fails outright when the index is absent.**
   - The grid and facets use `links_mn` (`crates/catalog/src/browse/read/scope.rs:12-13`, `grid.rs:202`), and so does
     `file_by_location` (`lookup.rs:184`).
   - Pairing uses `links_mn` (`pair.rs:868, 882`) and `files_unpaired` (`pair.rs:526`).
   - Import uses `files_to_import` (`cursors.rs:642`, `sql.rs:141`, `work.rs:450`).
   - Borders use `files_borders_due` (`cursors.rs:643`); placeholders use `files_seq` (`cursors.rs:669`); thumbs use
     `files_present_order` (`work.rs:448`).

   The lanes of two drives run passes at once (`crates/library/src/runner.rs:1-4`, `passes.rs:1-4`), so another lane's
   pass can hit a deferred index.

## Index use during an import (evidence for the deferrable set; step 0 turns it into tests)

For each new file and link, today writes:

- the `files` rowid and 5 `files` indexes. `files_borders_due` gets no entry, because new rows are `pending = 1`
  (`baseline.sql:509-510`);
- the `links` rowid and 4 `links` indexes;
- one more `files_unpaired` entry, deleted when the pairing clears the row (`pair.rs:471`).

| Index (`baseline.sql`) | Written per new file | Read during an import by | Deferrable |
|---|---|---|---|
| `files_identity` :441 | yes, in random order (inferred) | `known`/`identity_row` `writers.rs:385-395`; the `FLUSH_LINKS` join :66-71; `probe` `seen.rs:57-67`; `prior_states` `roots.rs:408`; tier 2 and `all_volumes` `pair.rs:897-922`; `thumb_volumes` :545 | No |
| `files_seq` :500 | yes, appended (seq = batch number) | the placeholders page (`INDEXED BY`, `cursors.rs:669`); the thumbnail query (`Catalog::thumb_candidates`, `work.rs:98`, with a checkpoint, gated on `files_seq`) | Only if the census clears it; little to gain (inferred) |
| `files_to_import` :503 | yes, random | the Import pass (`INDEXED BY`, `cursors.rs:642`, `sql.rs:141`, `work.rs:450`) | **Yes**, with a gate; built before the lane's Import |
| `files_present_order` :506 | yes, random | the thumbs and placeholders walks (`INDEXED BY`, `work.rs:448`) | **Yes**, with a gate |
| `files_borders_due` :509 | no | borders (`cursors.rs:643`) | Nothing to gain |
| `files_unpaired` :514 | yes, then deleted | the end pairing (`pair.rs:526`); the live view's tree count (`LIVE_SCAN_VIEW_PLAN.md:137`) | No; step 3 avoids writing to it |
| `links_mn` :487 | yes, grouped by folder (inferred) | the grid, facets, lookup and pairing (above) | No |
| `links_fm` :490 | yes, appended | the tree's `FOLDER_COUNTS` (`tree.rs:11-13`); `folder_rows_upto` `seen.rs:133-157`, on every folder from the walk and its workers (`walk.rs:514, 598`); the sweep (`roots.rs` `FOLDER_UNSEEN`); the foreign-key cascade from `folders(id, mid)` :403 | No |
| `links_name` :495 | yes | maybe the `known` and `probe` subqueries (`writers.rs:389`, `seen.rs:63`); the planner's choice is unchecked | The census decides |
| `links_file` :498 | yes, appended | the `links_file_inserted` subqueries :778-783; `file_link!` (`sql.rs:169-173`) in `fresh_rows`, `thumb_sources` and `UNSEEN_LINKS` (`writers.rs:200-204`); the foreign-key child of the cascade delete | No |

So V2's deferrable set D starts as {`files_to_import`, `files_present_order`}; the census decides `files_seq` and
`links_name`. These are four indexes keyed by file reference (`files_identity`, `files_to_import`, `files_present_order` and `files_borders_due`), which are the random-order inserts
(inferred).

## The two variants

**V1, bulk mode on an empty catalog.** When a root is imported into a catalog with no `files` or `links`, the walk loads
both tables with no secondary indexes and no triggers on them, in rowid order. Then it builds each index, recomputes the
triggers' state and puts the triggers back. Folders, merged folders and directories stay live: there is about one row
per 170 files, and `ScanWriter::enter` needs their indexes (`writers.rs:469-504`).

**V2, deferred indexes.** Today's path stays: the triggers stay live, and so does every index the walk, the pairing or
the views read. Only D is dropped at the walk's start and built after it. On an empty catalog the new rows are also
written settled (step 3), so the end pairing has nothing to do.

| | V1 | V2 |
|---|---|---|
| Per-file write | Append only; no lookups, no trigger work | Today's, less D's 2–4 index inserts; with step 3, no `files_unpaired` churn and no end pairing |
| Expected ceiling | Bench A: 166k rec/s at 100M with the journal off; WAL unmeasured (M4). The walk caps it first (inferred: about 24 µs/entry, F5) | Between today's 2–6.5k/s and S's 36k/s (inferred; M2) |
| Tree and grid during the import | Nothing until the end; the grid fails on `INDEXED BY` unless gated | As today; LIVE_SCAN_VIEW_PLAN unchanged |
| Triggers | Dropped and their state recomputed (against the 2026-12-02 decision unless all of it stays in SQL; see below) | Stay |
| Hard links, duplicate identities | No identity index during the load: needs a set-based fix-up, or `files_identity` kept live | As today |
| Pairing | Unneeded on an empty catalog (step 3's argument) | Unneeded on an empty catalog (step 3) |
| Crash | A partial load with no indexes or triggers: finish it or truncate (D3) | Only the D indexes are owed |
| Readers during the import | Every reader gated: grid, facets, tree, lookups, other lanes, other processes | Only passes that read D, on other lanes |
| Schema check | Marker tolerance for about 9 indexes and 4 triggers | Marker tolerance for 2–4 indexes |
| WAL (D18) | The load's commits and each CREATE INDEX go through the WAL: GBs at 100M (inferred), or an exclusive switch to journal DELETE | The same, for D's builds only |
| Write lock held | Each CREATE INDEX holds it about 44 s at 100M (440 ns × 100M); about 9 of them | 2–4 of them |
| Later roots, rescans, USN | Today's path | Today's path; step 3 as built is per folder, so a second root settles too |
| Fits the MFT sweep (rows 7.1 and 7.2 not built, `NTFS_MFT_SCAN_PLAN.md:87-88`) | Well: a record carries all its names, so hard links need no dedupe (inferred) | Yes, through the same writer |
| Size of the work | A new bulk writer, a bulk walk mode, the recompute, the marker, gates, resume | The marker, gates, one settled-write rule, the post-walk build |

## Results (2026-12-09)

**How.** `crates/bench/examples/first_import_probe.rs` runs the app's walk (`pg_scan::scan_with`) over a synthetic
E:-shaped tree into a catalog file prepared as the app prepares it and opened as a lane (`Role::Lane`, 8 MiB cache). The
tree has one folder per about 170 files, Pareto-sized; references in runs, as on E:; and 0.5% hard links. Its options
drop indexes or triggers around the walk (after the lane's open, which would refuse them as drift), change the cache,
rescan, add a second root, time the pairing's query shapes, and crash the process. The app's log records each run, and
`pg-driver log summary` reads it.

Release build, D: (NVMe), about 2.3 threads busy with other load. Runs were one at a time unless marked "parallel":
three probes at once, which made a 1M baseline about 16% slower (111.4 s against 95.5 and 97.0 s). "Pairing" is
`pass.rebind`, run at the end of the walk. Bench A ran in `eval/catalog-ceiling`.

### M1, today's path

| Files | Total | Walk loop | — writing batches | Pairing | Rate |
|---|---|---|---|---|---|
| 1M (two runs) | 95.5 / 97.0 s | 50.4 / 51.5 s | 43.3 / 44.4 s | 44.6 / 45.1 s | 10.5k/s |
| 5M | 941 s | 337 s | 299 s | **602 s** | 5.3k/s |

For 5× the files, the walk took 6.7× as long and the pairing 13.5×. At 5M the pairing is 64% of the import.

- **In the walk at 1M:** the flush's `INSERT INTO links … SELECT` took 15.6 s, `INSERT INTO files … SELECT` 13.7 s and
  `COMMIT` 5.0 s; the relist of big folders took 6.0 s, with 942k probes.
- **At 5M,** those three were 116, 101 and 33 s.

### M2, attribution (1M, one change each, two runs)

| Change | Total | Walk loop | Pairing |
|---|---|---|---|
| None | 95.5 / 97.0 s | 50.4 / 51.5 s | 44.6 / 45.1 s |
| Lane cache 64 MiB | 91.0 / 90.3 s | — | unchanged |
| Lane cache 256 MiB | 88.8 / 88.1 s | 43.9 s | 44.5 s |
| D deferred (`files_to_import`, `files_present_order`) | 95.0 / 85.5 / 86.3 s | 50.6 / 40.4 s | 44.0 / 44.8 s |
| D plus `files_seq` and `links_name` deferred | 83.7 / 83.7 s | 38.8 / 38.9 s | 44.4 s |
| The INSERT triggers dropped (reference only) | 85.2 / 84.5 s | 40.3 / 39.7 s | 44.5 s |
| Four indexes deferred and the triggers dropped | 74.4 / 73.5 s | 29.9 / 29.3 s | 44.1 / 43.7 s |
| Cache 256 MiB and four indexes deferred | 82.1 / 82.2 s | — | — |
| The same at 5M | 821 s (941) | 222 s (337) | 596 s (602) |

Deferring indexes and a bigger cache speed up the walk by up to a third. None of them touch the pairing, which is about
half of the time at 1M and two thirds at 5M.

### The pairing's query shape

- **The query.** Each tier reads the new rows in pages through `fresh_rows` (`pair.rs:936`), which runs twice per page
  (the one-row check, `pair.rs:728`, and the page, `:737`). Its subtree test is `l.folder_id IN (SELECT id FROM folders
  WHERE <the root's key range>)`.
- **The plan** (`EXPLAIN QUERY PLAN` on the walked catalog) shows `LIST SUBQUERY … SEARCH folders USING COVERING INDEX
  folders_path_key … CREATE BLOOM FILTER`: the root's folder list is built again on every run of the statement. So the
  pairing costs pages × folders, quadratic in the library.
- **Timed per page of 1,000 rows,** today's shape against a join to the link's own folder (`JOIN folders fo ON fo.id =
  l.folder_id` with the range on `fo.path_key`):

  | | 1M (5.9k folders) | 5M (29k folders) |
  |---|---|---|
  | Today | 4.77 ms (parallel: 6.72) | 42.0 ms (parallel) |
  | Join | 1.49 ms (parallel: 2.70) | 1.70 ms (parallel) |

- **`MOVED`** (tier 2, `pair.rs:896`) has the same `IN` and runs once per new file when another volume has files: 10.9 s
  for 1M new files into a 5M catalog. Smaller, but the same fix applies.
- **At 100M (inferred, scaled from these):** today's shape about 0.85 s per page × 100k pages × 6 runs, which is days.
  The join's shape is about 2 ms per page, about 20 minutes. On an empty catalog, step 3 makes it nothing.

### After P (the join), one run each, alone

| | Total | Walk loop | Pairing | Before P |
|---|---|---|---|---|
| 1M first import | 82.1 s | 50.0 s | 31.5 s | 96 s; pairing 45 s |
| 5M first import | 492.7 s | 317.4 s | **172.2 s** | 941 s; pairing 602 s |
| A second root of 1M files into the 5M catalog | 96.1 s | 52.5 s | 43.1 s | 149 s; pairing 89 s (parallel) |

- For 5× the files the pairing now takes 5.5× as long: linear, within noise. The import is 1.9× faster at 5M.
- What the pairing spends now at 5M: tier 1's name lookup (`SAME_NAME` through `links_mn`, once per fresh row) 55.5 s,
  the batch reads (`FRESH_ROWS`, tiers 1 and 2) 36.1 s, `MOVED` 9.8 s; the rest is the replacements and clearing
  (75 s) and the batches' commits.
- On an empty catalog all of that finds nothing, so step 3 would still remove the 172 s from a first import.
- `pg-catalog`, `pg-scan` and `pg-library` tests pass with P.

### After step 3 (settled writes), one run each, alone

| | Total | Walk loop | Pairing | Before P | After P |
|---|---|---|---|---|---|
| 1M first import | 54.7 s | 54.3 s | 0.00 s | 96 s | 82.1 s |
| 5M first import | **274.3 s** | 271.3 s | 0.00 s | 941 s | 492.7 s |
| A second root of 1M files into the 5M catalog | 49.6 s | 49.1 s | 0.00 s | 149 s (parallel) | 96.1 s |

- The rate is flat now: 18.4k files/s at 1M and 18.3k at 5M (10.5k and 5.3k before P). The import is 3.4× faster at
  5M than before P.
- A second root settles as a first import does: it held no link when its walk began.
- The catalog is smaller without the pairing's churn: 1,298 MB at 5M against 1,367 MB. `quick_check` was clean on
  both.
- What is left is the walk: at 5M the batch inserts and their triggers. Deferring indexes (V2) and the bigger lane cache
  are what M2 measured for it.
- Scaled to 100M (inferred): about 5,500 s, or 1.5 hours, if the rate stays flat; the MFT sweep's 7.8 minutes is the
  bound the walk can't reach.

### V2 and W (2026-12-09), one run at a time, about 2 threads of other load

Every run holds the WAL under the ceiling (W). `nodefer` keeps the indexes live (one file row on another volume makes
the catalog non-empty); the other runs set the four indexes aside and build them when the walk ends.

| | Total | Walk loop | Index builds | Ceiling checkpoints | WAL peak |
|---|---|---|---|---|---|
| 1M, indexes live (two runs) | 50.9 / 48.1 s | 50.4 s | — | 2, 1.5 s | 545 MB |
| 1M, V2 (two runs) | **41.2 / 42.8 s** | 36.8 s | 3.9 s | 1, 0.8 s | 538 MB |
| 5M, indexes live | 298.0 s | 295.4 s | — | 13, 20.6 s | 554 MB |
| 5M, V2 | **262.8 s** | 239.8 s | 20.6 s | 8, 11.3 s | 549 MB |

- **V2:** 15% off the 1M import and 12% off the 5M one, net of the builds; the walk loop itself is 19–27% shorter.
- **W:** the WAL peaked at 538–554 MB, the ceiling (537 MB) plus about one batch, at both sizes. Before W, a 1M walk's
  WAL reached 813 MB 40 s in, and grew with the walk. The ceiling's checkpoints took 20.6 s of the 5M walk (13 of
  them, each a PASSIVE and a RESTART and a 100 ms pause). The earlier 5M run without W took 274.3 s, against 298.0 s
  with the indexes live: about the checkpoints' time. Most of it is the copy into the file that the round's last
  checkpoint did after the walk before (that last checkpoint isn't in these times), so W moves the cost more than it
  adds (inferred).
- **A crash 30 s into a deferred 1M walk:** the WAL was 538 MB (bounded). Prepare took 0.55 s and left the four
  indexes, since the dead walk's lease looked live; `integrity_check` was clean (3.2 s). The next walk waited out the
  lease, built the four as it began, and ran to its end: 81.4 s from its first try; after it, 34 indexes and
  triggers on `files` and `links`, none owed.

### The breakdown (2026-12-09, idle machine)

**The walk's steps, reconciled** (the 5M V2 run of "V2 and W"). The walk's `scan.batch_flush` timed the catalog's flush
and the commit, and the catalog's flush tally had the same name inside it, so the summary's 303.5 s was the flush twice
and the commit once: flush 140.8 s, commit 22.0 s. Renamed since (`scan.flush_staged`). With that, the walk's 239.8 s:

| Step | s | In it |
|---|---|---|
| Batch write | 217.2 | the staged rows' write 140.8 (`INSERT INTO links` 86.8, `INSERT INTO files` 43.7, the seen marks about 6.4); commit 22.0; each file's staging 35.0 (identity lookup 10.2, `scan_new` insert 8.4, staged check 3.5, about 13 in Rust); the transaction's begin 11.3 (ceiling checkpoints 10.5); folder entries 7.5 |
| Listing comparison (`consume`) | 14.9 | `prior_states` 13.4, its by-identity lookup 10.4 |
| Relists | 6.0 | per-entry probe 5.3 |
| Waits and the rest | about 1 | |

**A CPU profile** (WPR, 1 kHz sampled stacks, the probe's own symbols; one 5M V2 run: walk 216.5 s, CPU 218.7 s, about
190 s sampled, the import 172 s of it). By path: the batch write 142.5 s (the staged rows' two `INSERT … SELECT …
RETURNING` 90.1, the seen marks 5.6, COMMIT 14.2, staging 21.9, folder entries and the transaction's begin 9.2); the
index builds 13.2; `prior_states` 8.7. Across the paths:

| Cost | CPU s | Share | Cause |
|---|---|---|---|
| Write calls | 27.7 | 15% | the statement subjournal 10.5 (a temp file: temporary storage is on disk), WAL appends 11.6 (two calls a frame), WAL checksum rewrites 2.2, checkpoint copies 2.1; each through the kernel, the filter manager (Defender's included) and NTFS, served from the OS cache |
| Read calls | 14.2 | 7.5% | page-cache misses 10.3 (an 8 MiB cache), checksum rewrites and checkpoints 3.6 |
| The SQL profiling hook | 15.0 | 7.9% | `pg_dbfile::profile`'s callback on every statement and every trigger body: lossy SQL text 6.1, the statement's tally 3.2, `Instant::now` 2.0 |
| Temporary B-trees in triggers | about 14 | 7.4% | `links_file_inserted`'s two `ORDER BY mtime DESC, size DESC LIMIT 1` subqueries each make one per row (`USE TEMP B-TREE FOR ORDER BY`: `links_file` is `(file_id, missing)`); `links_unpark_writes_new` opens one per row |
| Spills | 6.3 | 3.3% | dirty pages past the cache written to the WAL mid-transaction, rewritten at commit |
| Allocation | 12.5 | 6.6% | the page cache's page churn, the temporary B-trees' own caches |

**CPU against I/O.** CPU equals the wall time in every clean run: the walk is CPU-bound, and its I/O costs as calls, not
waits. The 5M walk read 14.6 GB and wrote 13.4 GB (6.87M write calls) for a 1.25 GB catalog. The bytes are the same
from run to run of a variant.

**One change each** (1M, three runs each, alternated; medians; two runs disturbed by other load, at about 60 s, absorbed
by the medians). The walks' totals spread several seconds; the statements' times and the I/O are steady.

| Variant | Walk s | `INSERT links` s | `INSERT files` s | Read / written MB | Per row |
|---|---|---|---|---|---|
| V2 | 37.1 | 13.7 | 5.1 | 1,387 / 1,834 | |
| INSERT triggers off | 26.6 | 4.2 | 4.3 | 1,109 / 1,825 | |
| without `links_file_inserted` | 30.8 | 7.4 | 5.2 | 1,366 / 1,834 | 6.3 µs a link |
| without `folders_present_insert` | 36.6 | 12.0 | 5.3 | 1,131 / 1,827 | 1.7 µs a link |
| without `links_unpark_writes_new` | 36.6 | 13.2 | 5.1 | 1,386 / 1,834 | 0.5 µs a link |
| without `counts_files_inserted` | 36.9 | 14.1 | 4.2 | 1,386 / 1,833 | 0.9 µs a file |
| every index live (`nodefer`) | 41.9 | 14.1 | 10.4 | 2,568 / 2,738 | |
| live but `files_to_import` | 38.6 | 14.9 | 8.0 | 1,819 / 2,181 | built in 0.8 s |
| live but `files_present_order` | 43.8 | 20.0 | 8.0 | 1,820 / 2,181 | built in 0.8 s |
| live but `files_seq` | 43.1 | 15.6 | 10.1 | 2,516 / 2,698 | built in 0.4 s |
| live but `links_name` | 45.5 | 15.0 | 10.6 | 2,487 / 2,624 | built in 0.8 s |

- The triggers are 28% of a first import's walk, two thirds of it `links_file_inserted` (6.3 µs a link here, against
  4.5 in `link_insert_probe`'s isolated batches; no committed probe of that name exists, so the figure is not traceable); the four single-trigger savings add to the all-off one (9.4 against
  10.3 s).
- V2's gain is the two partial indexes' (2.4 s of the file insert each at 1M). `files_seq` saves 0.3 s and takes 0.4 s
  to build; `links_name` saves nothing measurable and takes 0.8 s: deferred, both cost more than they save (step N).

### All six: T, H, J, K, L and N (2026-12-09, one run each)

Steps T, H, J, K, L and N together, one run at 5M and one at 1M (user: "implement all the optimizations together and
measure once"), on the machine the breakdown ran on, with the same one core of other load (a crawler) as then. One
combined run attributes nothing to a single step; the statements and the I/O say where the time went.

| | 5M before | 5M after | 1M before | 1M after |
|---|---|---|---|---|
| Walk, builds included | 216.5 s | 138.9 s (−36%) | 37.1 s (median of 3) | 25.9 s (−30%) |
| Rate | 23,205 files/s | 36,166 files/s | 27,099 files/s | 38,766 files/s |
| CPU | 218.7 s | 143.3 s | 37.9 s | 26.6 s |
| Read | 14,653 MB, 3.57M calls | 4,322 MB, 1.06M calls | 1,387 MB | 439 MB |
| Written | 13,358 MB, 6.87M calls | 7,913 MB, 3.18M calls | 1,834 MB | 1,158 MB |
| `INSERT INTO links` | 86.8 s ¹ | 38.4 s | 13.7 s | 7.6 s |
| `INSERT INTO files` | 43.7 s ¹ | 19.6 s | 5.1 s | 3.7 s |
| `prior_states` | 13.4 s ¹ | 0.3 s | | |
| Each file's staging (`scan.batch_record`) | 35.0 s ¹ | 24.7 s | | |
| Commits | 22.0 s ¹ | 13.7 s | | |
| The transaction's begin (`scan.batch_tx`, the ceiling checkpoints) | 11.3 s ¹ | 10.6 s | | |
| Index builds | 20.6 s, four ¹ | 7.2 s, two | | |

¹ The reconciled steps of the 5M "V2 and W" run (about two threads of other load), the breakdown's only full step
record; the idle profile's two inserts together took 90.1 CPU s, against 58.0 s now.

- quick_check ok on both catalogs; the WAL peak unchanged (549 and 539 MB).
- The walk is still CPU-bound (CPU equals wall). The batch write is 121.5 s of 138.9: the staged rows' write 65.4 (the
  two inserts 58.0), staging 24.7, commits 13.7, the transaction's begin 10.6 (now the largest wait, all ceiling
  checkpoints), folder entries 6.7.

### Later imports

| | Walk | Pairing | Total |
|---|---|---|---|
| 1M catalog, first import of 99% of the tree | 44.8 s | 42.4 s | 87.6 s |
| — then a rescan that finds the other 1% (10k files) | 8.0 s | 1.8 s | 10.4 s |
| 5M catalog, first import of 99% of the tree | 261 s | 693 s | 957 s |
| — then a rescan that finds the other 1% (50k files) | 46 s | 18 s | 67 s |
| A second root of 200k files into the 1M catalog (parallel) | 10.1 s | 10.1 s | 20.3 s |
| A second root of 1M files into the 5M catalog (parallel) | 59.6 s | 88.9 s | 149 s |

A rescan with few new files is cheap. A second root costs about a first import of its size: its pairing runs in full,
(measured before step 3; as built, step 3 is per folder, so a second root's walk settles too). Its cost is the second root's pages × its own folders, so P (the
join) serves it, and step 3 does too, as built.

A first run of the second root drew sizes and times from the record number alone. Every file on volume 2 then matched
one on volume 1 as moved, and tier 2 ran 43 s for 200k files. That run was discarded and the generator fixed: a
volume's sizes and times are its own.

### M3, building after the walk

- **All 10 indexes on `files` and `links`,** one at a time with the app's settings (WAL): 5.9 s at 1M and 33.8 s at 5M.
  The biggest are `links_mn` (6.2 s at 5M) and `files_identity` (5.5 s).
- **D's two indexes:** 1.4 s at 1M and 8.6 s at 5M. With `files_seq` and `links_name`: 2.5 s and 14.6 s.
- **The WAL one build writes:** 10–31 MB at 1M and 56–156 MB at 5M, so about 3 GB for `links_mn` at 100M (inferred),
  six times D18's 512 MiB. Each build holds the write lock for its whole time.
- **The recomputes a bulk load needs** (`folders.present`, the counts totals, the files with several links): 0.3 s at
  1M and 1.8 s at 5M.

### M4, bench A's settings

A at 25M with the app's PRAGMAs (WAL, synchronous NORMAL, foreign keys on, temp files) took 248 s, against 182 s with
the bulk settings. The load phase went from 40 to 84 s, and each index build was about 15% slower. So A's 604 s at 100M
would be about 820 s in the app's settings (inferred).

### M5, crashes

- **40 s into a 1M first import (today's path).** The catalog file was empty and an 813 MB WAL held everything (no
  checkpoint runs during a walk). Prepare recovered it in 0.94 s, and `integrity_check` was clean in 5.9 s.
  - Every committed batch was kept: 726k of the 1M files.
  - The next walk waited out the dead walk's lease (`SCAN_LEASE_SECS`, 60 s), then recorded the remaining 277k files:
    134 s from its first try.
- **During the deferred builds, after a 1M walk with four indexes dropped, without step 1's marker.** Prepare found the
  indexes missing, treated it as drift (`classify.rs:67-77`) and rebuilt the catalog: 12.1 s at 1M, and a long rebuild
  at 100M. Integrity was clean afterwards, and the next walk was a 9.6 s rescan. So step 1 is required before any
  deferral.

### M6, the E: import

A first import of E: (a 24 TB SATA HDD, ST24000NM001H) into an empty catalog, 2026-12-09, paused at 592 s, then stopped
by closing the app. Run log `D:\PhotoGallery\home\logs\20261210-004640-694-92672.log` (the name is UTC), with its `.trace`
and `.stacks` (not in the repo), read with `pg-driver log summary|steps|units|open` and `log trace --summary`. Citations
in this section are at `41071774`, except that rows R1–R3 and R6 cite code added in `856bea70`. Times are the app's clock.

- **The run.** The walk ran from 8.2 s to the pause at 592.3 s (584 s); its 816.9 s include 232.7 s paused. 12,654,803
  files in 27,435 folders, of E:'s ~97.6M (`NTFS_MFT_SCAN_PLAN.md:138`). The close stopped it at a folder boundary,
  nothing marked missing. The two set-aside indexes were built during the close (`files_present_order` 6.9 s,
  `files_to_import` 6.2 s), both committed; the close's checkpoint merged every frame (no WAL left).
- **Phase 1, to 335 s: listing.** 3.3M files at 2.3k–19.4k/s, 0.23–1.04 cores. Of its 327 s the walk waited 178.6 s
  for a listing, listed 76.7 s itself (3,054 folders) and wrote 66.1 s. About 140–156 s fell in windows with every
  worker busy on cold listings (20–250 ms each, opens 6–34 ms: the disk seeking); about 99 s in windows where workers sat
  idle or listed folders again that the look-ahead had dropped (from the cache, 1.1–1.4 ms each).
- **Phase 2, 335–592 s: the writer, on one core.** 9.0M files at 32k–42k/s (0.93–1.15 cores; batch writes 18.7–24.0 s
  of each 30), against the ~210k records/s goal (Context). The walk held the write lock 242 s of its 584 s.
- **Per row,** as in the probe: links 7.6 µs, files 3.6 µs (the probe 3.6–3.9), staging 4.4 µs (`scan.batch_record`;
  the probe 4.6–4.8): `scan_new` insert 15.6 s, identity lookup 13.8 s, staged check 6.1 s, 19.6 s outside SQL; seen
  marks 11.6 s; 8,854,998 relist probes, every one a miss, 40.4 s. The catalog was 4.49 GB at 609 s, before the index
  builds: ≈355 B per file, against ≈229 B in the probe measured the same way; the cause is not tested.
- **The look-ahead** (`BOUNDED_MEMORY_PLAN.md` 3.1.4a): 118,421 worker listings for 24,381 used, 93,991 dropped
  (`scan.ahead_dropped`, published only at the walk's end), 47.7M entries read for 12.7M; 121,591 folder opens, 297.8 s;
  27,434 waits for a listing (p90 ≤33 ms, longest 4.8 s). 117 folders over `INLINE_ENTRIES` (8.85M entries) were
  listed twice; Wallhaven (1,031,053 entries) held a worker about 73 s from 9 s, though the walk never waited on that
  listing. Slow folders: Wallhaven 28.5 s, `E:\Wow!™\Wallha` 14.1 s, Tumblr and Instagram folders 5–8 s, and 14 of
  3–5 s with no name in the log (three of them waiting on a listing).
- **WAL:** 67–496 MB in the snapshots; 8 ceiling waits (537–544 MB, from 240 s), 7.3 s; the writeback drain's
  checkpoints cost 1.1–1.5 s each in phase 2 (12.55 s).
- **Sound:** private memory 292–351 MB from minute 2 while the catalog grew to 4.5 GB; the pause took effect within
  0.2 s.
- **Elsewhere:** two `ui.dispatch_slow` on `Library` (823 ms at 96 s, 144 ms at 186 s) while `ui.lag_ms` read 0–1 ms
  (`GUI_THREAD_PLAN.md`); 98 volume-name write transactions that changed no row (`VOLUME_OFFLINE_PLAN.md` 4.10); six
  warnings: the three ceiling waits, "main thread not ticking", "background job still running at exit" and
  `pooled_catalog_not_closed` (the close: row R6 and `IMPORT_FAILURES_PLAN.md` row B).
- **As built (R1):** a continued first import keeps V2 by adopting the owed indexes, and settles the new files of the folders it makes; L and R2 stay off. **Before R1 was built, the next start did this:** it walks `E:\` again from the top on a catalog that is no longer empty, so every
  first-import speedup is off (V2, L, step 3, the skipped pairing): ≈1.9 h for the remaining ~85M at the probe's rates
  against ≈39 min. Row R1.
- **The 2026-12-08 "5.4M files"** (Context) was a partial run: another that day was stopped at 14.0M
  (`IMPORT_TRACING_PLAN.md:102-105`).
- **Not proposed:** the worker count on an HDD (`MULTI_DRIVE_LANES_PLAN.md` N2, open) and the MFT read (its own plan:
  the cost rule picks it for E: only where the helper elevates, after its probe walk). The walk stays for first scans
  without elevation, the 3.9 fallback, verification walks, detachable volumes and Linux, and both sources share the
  write path.

### The E: proposals, measured (2026-12-10, 1M, idle machine)

`first_import_probe` at 1M, commit `41071774` (the HEAD of 2026-12-10) (its binaries were removed 2026-12-18) against the build with R1–R3, R6,
`BOUNDED_MEMORY_PLAN.md` 3.1.4b–c and the tracing rows, alternating (`r10`, `r10b`, `r10c`; their text outputs are in `D:\PhotoGallery\dev\fip-logs`, the binaries were removed 2026-12-18).

| Run | Walk, s | Notes |
|---|---|---|
| First import, at `41071774` | 27.3, 25.1, 26.4, 26.8, 25.0, 25.1 | |
| First import, new | 21.1, 20.1, 20.3, 21.0, 21.0, 19.8 | −5 s (−20%) |
| New, `notrig` (M7) | 16.0, 15.8, 16.0 | the triggers: 3.8–5.2 s |
| New, `drop=links_mn` (M7) | 18.8, 18.6, 18.8 | the index: 1.0–2.4 s; catalog 220 MB against 253 |

- **Where the 5 s went** (one run each, the walk's steps): staging (`scan.batch_record`) 4.46 → 0.65 s and
  `scan.write_batch` 20.6 → 17.4 s (R3); the relist's probes 1.40 → 0.02 s and the relist 1.62 → 0.18 s (R2); the walk's
  waits for a listing 0.34 → 0.04 s and the folders it listed itself 139 → 25 (3.1.4b).
- **A first try of 3.1.4b was 6 s slower than HEAD** (30.4–33.5 s): the workers' own offers made room like the walk's, so
  a guess ahead of the walk dropped listings it would take (1,862 at 1M, none at HEAD), and the parked folders made every
  worker's claim read them under the pool's lock; the walk's `scan.pop` took 4.3 s and `scan.consume` 3.1 s. Only the
  walk's offers make room now (`PoolState::make_room`).
- **A first import cut short 12 s in, then continued (R1)**, two runs each. HEAD, after a crash: the next walk wrote the
  rest (462,758 files) in 12.3 s of batches and paired them in 12.6 s (53.7 µs per file), after the dead walk's lease
  (60 s). New, after the app's close (`stop=walk:12`): the indexes were left owed (R6), and the next walk wrote the rest
  (286,559) in 5.4 s with no pairing (18.8 µs per file, as a first import's 17.3), 11.9–12.3 s in all with the 718,441
  files it found again; after a crash, 17.3 µs per file, after the lease. E:'s remaining ~85M at these rates: about 26 min
  of writing instead of about 76 (synthetic; the walk lists no disk).
- **Not measured here:** the look-ahead on a disk (the synthetic listing waits on nothing; the deep-tree test
  `the_workers_list_a_deep_tree_ahead_of_the_walk_down_every_level` is its evidence so far), and the close (R6, row B of
  `IMPORT_FAILURES_PLAN.md`) in the app.

### WAL

Before row W, the walk and the pairing did not hold the WAL under D18's ceiling, and only `WriteBatch` did (as built, `batch::background_transaction`, `batch.rs:154`, holds it for them) (`batch.rs:134`; used by the
upgrade). The lane checkpoints at the end of its round (`library/src/lane.rs:389`). The WAL reached about 1.1 GB during
the 1M pairing and 1.2 GB at 5M, in the probe and so in the app's lane too (inferred: the same code path). Row W.

### What they say for D1

1. **The pairing comes first, not the indexes.** P (the join) makes it linear and serves every import: first imports,
   second roots, rescans that find many files (measured: 602 to 172 s at 5M). Step 3 then removes it from a first
   import into an empty catalog.
2. **Deferring indexes is worth about a third of the walk.** D plus `files_seq` and `links_name` took the 1M walk from
   about 51 to 39 s, and at 5M with the bigger cache from 337 to 222 s. Its cost is step 1's marker, required as M5
   showed, and step 2's gates.
3. **The INSERT triggers cost about 10 s per 1M files** (1M runs, the reference variant), as `NTFS_MFT_SCAN_PLAN.md:945`
   measured. They stay (user decision).
4. **V1's case is weaker than before.** With P and step 3, a first import at 5M would be about the walk alone (222–337
   s). V1 would cut the walk further, but its source (the MFT sweep) isn't built, and its build steps need about 3 GB
   of WAL each at 100M.

## Recommendation

**Build P first, then step 3. V2's deferral after that, if the user wants the third of the walk it gives** (D1 is the
user's decision, made 2026-12-09 as V2 with W; P, step 3, V2 and W are built, so this is the record of that choice). The reasons from before the measurements:

1. It keeps LIVE_SCAN_VIEW_PLAN whole. V1 blanks the view for exactly the case that plan is for.
2. It keeps the triggers (`NTFS_MFT_SCAN_PLAN.md:936`).
3. Most of today's 5–18× gap to S is not live indexes (inferred). V2 plus the M2 fixes (cache, the identity re-join,
   settled writes) go after the larger parts.
4. The walk likely can't feed V1's ceiling (inferred), and V1's natural source, the MFT sweep, isn't built.
5. A crash leaves only indexes owed.

**When V1 is the better choice:**

- if M1 shows the walk alone feeds at least 3× what V2 achieves, so V1's extra speed is reachable and worth its costs;
- once the MFT sweep exists (rows 7.1 and 7.2), V1 becomes the sweep's bulk sink. Its design is kept below for then.

## Steps (in build order)

### 0. Index-use census (both variants)

- **A new test module, `crates/catalog/src/plans_census.rs`** (tests only). It is one table of the statements an import
  runs, each with the indexes its plan uses:
  - the walk's reads (`seen.rs:19-31, 53-71, 117-157`; `roots.rs:408`);
  - the writer (`writers.rs:385-404, 200-204, 48-71`);
  - the INSERT triggers' bodies, run as plain statements with `new.*` bound (`baseline.sql:776-784, 858-860, 1039-1045,
    1262-1265`);
  - pairing (`pair.rs:526, 867-908, 936-949`) and `mark_missing` (`roots.rs:327`);
  - the concurrent readers: `tree.rs:11-13`, `scope.rs:12-13`, `grid.rs:202`, facets, `lookup.rs:184`,
    `thumb_sources`/`thumb_volumes`, `cursors.rs:642-669`, `work.rs:448-450`.
- Each row is checked with `EXPLAIN QUERY PLAN` on a 10k-row fixture, in the pattern of the existing plan guards
  (`work.rs:999`, `cursors.rs:1325`).
- The test: no statement marked "runs during an import" uses an index in D. Changing D means changing this table.

### M1–M5. Measurements

See Measurements. D1 follows them.

### 1. The deferred-objects marker and the schema check

- Status (as built): migration v3 (`migrations/v3_deferred_ddl.sql`) has `scan INTEGER NOT NULL` in place of `why`; the reads are `deferred_ddl::missing` and `gate`; the builds are `deferred_ddl::build` and `build_orphaned`; `make_index` is unchanged in `rebuild.rs`, with no `build_owed`.
- **`crates/catalog/src/baseline.sql`:** a new table `deferred_ddl(name TEXT PRIMARY KEY, kind TEXT, sql TEXT, why
  TEXT)`, modelled on `rebuild_ddl` (`rebuild.rs:90-95`).
- **`crates/catalog/src/schema.rs`, `mismatch`** (:370): the expected schema minus the objects listed there. A listed
  object that is present is fine; an unlisted difference is still drift.
- **`open.rs` and `Prepare`** (`open.rs:125, 240-244`): owed DDL isn't drift. `Catalog::deferred() -> BTreeSet<&str>` (not built: as built, the reads are `deferred_ddl::missing` and `gate`)
  reads the table.
- **`rebuild.rs`** (not built: `make_index` is unchanged): factor out `make_index` (:1709-1719; one index per transaction, resumable through `note_step` and
  `is_done`, :561-577) as `build_owed`, which both the rebuild and the marker use.
- **Tests:**
  - a catalog with a listed dropped index opens, and an unlisted one is still drift;
  - `classify` never returns `RebuildCarry` for listed objects;
  - `build_owed` resumes after a fault injected between two indexes.

### 2. Gates

- **`crates/catalog/src/cursors.rs`, `work.rs`:** a shape whose index is deferred reports "waiting for indexes"
  instead of running its query.
- **`crates/library/src/passes.rs`:** that pass ends its step with nothing done, and the coordinator wakes the lanes
  when the owed builds finish. Which `Step` to end with is to be checked against the scheduler (inferred).
- **With V1, also:** `browse/read` returns `Error::Building { phase, done, total }`, and the client shows "Building the
  catalog" (`crates/client`) with no spinner loop.
- **Tests:** each gated shape with its index deferred, then built; another lane's Import waits, then runs to the same
  total.

### 3. Settled writes on a first import (both variants)

**As built (2026-12-09).** The rule is per folder, not per catalog: a walk of a folder that holds no link when it
begins (`holds_no_link`, in `begin_scan`'s transaction) settles its new rows. Every tier's candidate has a link in the
fresh row's folder (tiers 1 and the replacement) or under the root (tier 2) that the walk did not see, or is a row it
displaced. Only walks and their pairings write links there, and the lease keeps every other walk of the folder out. So
a library folder added beside others settles too (the second-root case of Results), and no other lease matters.

- **The set's mark.** A settled row is written `unpaired = 0` and marked `2` (`seen_count::SETTLED`) in
  `temp.scan_seen`: not fresh (the pairing reads marks of 1), and told apart from a known file's 0.
- **A displace** un-settles the walk's settled rows in its transaction (`writers::unsettle`: those marked 2 become
  unpaired and fresh), and the walk writes unpaired from that transaction's commit (`Marks::unsettle`,
  `SeenCount::add`). The catalog and the set are then as a walk that never settled would have left them, so the
  pairing's outcome is today's. One pass over the set, once a walk.
- **A stopped walk** leaves its rows settled, where today's leaves them unpaired for a later walk to clear. They behave
  as the rows of a complete first import do.
- **Tests:** `a_settled_first_walk_ends_as_the_one_the_pairing_decides` (random first walks, 150 seeds × both rules ×
  complete or stopped; both settled-to-the-end and displaced walks are covered): equal rows and pairing when complete,
  equal but for `unpaired` when stopped, and equal after a later complete walk. Also
  `a_walk_of_a_folder_with_no_link_writes_its_new_files_settled`, `a_displace_unsettles_the_walks_rows_and_ends_its_settling`,
  `an_unsettle_counts_its_rows_fresh_and_ends_the_walks_settling_at_its_commit`. The tests whose subject is the
  pairing of a first walk's unpaired rows begin with `test_support::begin_unsettled`.

**The rule as planned.** On a catalog that has no `files` rows when the walk takes its lease, and no other scan lease,
no tier can match a fresh row:

- tiers 1 and 3 need a row the walk didn't see (`not_seen!`, `sql.rs:185-193`, used at `pair.rs:867-892`), or a
  displaced row, which only `DISPLACE` makes (`writers.rs:173-174`);
- tier 2 needs a volume the walk didn't see, so it returns early (`pair.rs:356-358`);
- every row in the catalog was written by this walk and marked seen (`writers.rs:96-99`).

So every fresh row would be cleared, even on a stopped walk. That is stronger than today, which clears nothing on an
incomplete walk (`pair.rs:497-499`). The one path that breaks it, a `DISPLACE` during the walk, turns the rule off for
the rest of the walk.

- **`crates/catalog/src/writers.rs`:** `ScanWriter` takes `first_import: bool` from `ScanLease`. When it is set,
  `FLUSH_FILES` (:59-63) writes `unpaired = 0`, and `flush_staged` marks the rows seen with `unpaired = 0` (:96-98). A
  `DISPLACE` clears `first_import` for the rest of the walk.
- **`crates/catalog/src/scan_lease.rs`:** decide `first_import` in `begin_scan`, in the lease's transaction.
- **`crates/scan/src/walk.rs:2179`:** unchanged. `fresh_rows` finds none (`pair.rs:943`), so the pairing reads nothing.
- **LIVE_SCAN_VIEW_PLAN:** rows are final when they commit, so on a first import that plan's steps 2 and 3 have nothing
  to hide.
- **Tests:** an equivalence property test like `LIVE_SCAN_VIEW_PLAN.md:300`. A random first walk (hard links, a file
  listed twice with different `created`, followed links) gives the same canonical dump with the rule on as with the
  end pairing, including stopped walks.

### 4. (V2) Defer D around the walk

- Status (as built): the rule is an empty catalog (D2), widened by D7 to a continued first import; the builds run after `walk_leased` returns only when the walk was not stopped (R6), through `Catalog::build_set_aside` (`crates/catalog/src/deferred.rs:99`). The text below is the planned form.
- **`crates/scan/src/run.rs`, `walk_paced`** (:131), when `first_import` holds and a size estimate is at or above the
  threshold (D2):
  - before the walk, in one transaction: save D's DDL to `deferred_ddl` and `DROP INDEX` each;
  - after `walk_leased` returns, unless stopped: `build_set_aside` (as built; the planned `build_owed` was not made).
- **`crates/library/src/passes.rs`** (:249): the Scans pass ends only after the builds, so the lane's own Import (next in
  the round) never waits.
- **Tracing:** `scan.defer` and `scan.index` steps, with each index's ms and rows.
- **Tests** (`crates/scan` with the synthetic listing, and `crates/library`):
  - the catalog after the walk equals a walk's without deferral (schema and dump);
  - a preempted walk still builds D;
  - another lane's Import waits, then runs.

### 5. Crash and stop

- **V2:** `Prepare` finds rows in `deferred_ddl` and builds them, resumably; the user sees `PreparePhase::Index`
  (`rebuild.rs:1299`) at startup. The alternative (D4) is to start with the gates on and build in the first lane round.
- **A preempted walk** (`passes.rs:292-294`) builds D before it returns, so a preemption never leaves D owed. Superseded by R6: a stop interrupts the builds and leaves D owed.
- **Tests:** kill points through `pg_dbfile`'s fault hooks: after the drop, mid-walk, and between two builds. On
  reopen, the catalog has the expected schema and the counts oracle holds (`counts.rs:210-237`).

### 6. Tracing and docs

- `docs/reference/LOGGING.md`: the new steps.
- Module docs of `writers.rs` (:55-58), `pair.rs` (:1-28) and `scan/src/lib.rs`.
- Plans:
  - LIVE_SCAN_VIEW_PLAN step 2 (first imports are settled at write time);
  - `NTFS_MFT_SCAN_PLAN.md` §5.6 (:924-950);
  - DATABASE.md §9.

### 7. Verification

See Verification.

### If V1 is chosen (D1): its steps, in place of 4

**V1a. The source hook** (`crates/scan/src/walk.rs`):

- A bulk mode skips `folder_rows_upto` (:514, :598) and `probe` (:1633). Without `links_fm`, `links_name` or
  `files_identity` they would scan the whole table for every folder or entry (`seen.rs:133-136, 57-67`). On an empty
  catalog under the bulk mode's hold they find nothing anyway.
- `write_batch` (:747) makes a `BulkWriter` in place of `scan_writer`.

**V1b. `BulkWriter`** (new, `crates/catalog/src/bulk.rs`):

- It keeps `enter` and `folder` as today, with the folder indexes live.
- Files: each listed name is staged in a `bulk_names` heap table, in walk order.
- Hard links: there is no identity index during the load (D5). M3 measures both options:
  - (a) after the walk, `CREATE INDEX` on `bulk_names(volume, file_ref, n)`, insert the files from each identity's
    first name in `n` order, build `files_identity`, then insert the links joined in identity order;
  - (b) keep `files_identity` live and look it up as today.
- Commit every 2M rows; under D18, run the checkpoint loop between commits.

**V1c. After the walk:** recompute (the table below), put the triggers back from `deferred_ddl`, then fix up the
files with several links with the triggers live.

**V1d. Hold:** the coordinator parks the other lanes for the duration (`Coordinator::park`,
`crates/library/src/coordinator.rs:1341`). Other roots' requests can't preempt the walk (D6).

**V1e. Crash** (D3):

- (a) Finish: build the indexes, recompute and restore the triggers on what was loaded. A later normal walk records the
  rest on today's path. This is valid because the loaded rows are settled (step 3).
- (b) Truncate (`DELETE FROM links; DELETE FROM files` with no triggers and foreign keys off, so SQLite can clear the
  tables quickly; inferred) and restart in bulk.
- Proposed: (a) past 50% loaded, (b) below it.

### What V1's dropped triggers maintained

These are the INSERT triggers on `files` and `links`. There is no INSERT trigger on `folders`, `mfolders`,
`directories` or `volumes`.

Status: migration v4 (`migrations/v4_link_triggers_unsorted.sql`) replaced the link triggers listed in this table. Their live bodies differ from the `baseline.sql` cites below, and they no longer use `ORDER BY mtime DESC, size DESC LIMIT 1`.

| Trigger (`baseline.sql`) | State it keeps | Set-based recompute after the load | Reuse |
|---|---|---|---|
| `counts_files_inserted` :1039-1045 | The counts row: files, present, pending, borders_due | `counts::derive` (`counts.rs:161-167`). Or set `cur_files` to the first bulk id before the load, so the trigger skips those rows (`counts.rs:4-8`), then `recount_family_in_steps` (:173-189, unused so far); the status then stays exact during the load | Yes, SQL |
| `folders_present_insert` :858-860 | `folders.present` | The rebuild's Derive: a batched `UPDATE folders SET present = (SELECT count(*) …)` (`rebuild.rs:1833-1836`), on `links_fm` | Yes, extracted; SQL |
| `links_file_inserted` :776-784 | A file's missing, size, mtime and content_gen from its links | Files with one link: nothing, because the flush sets the first link's values (`writers.rs:55-58`). Files with several links: one `UPDATE files SET (size, mtime) = (… ORDER BY mtime DESC, size DESC LIMIT 1), content_gen = content_gen + 1 WHERE …` with the triggers back on, so `files_source_changed` (:838-844) and `files_pending_changed` (:814-822) stamp as live | New; SQL |
| `links_unpark_writes_new` :1262-1265 | `file_writes.parked_folder` | An empty catalog has no `file_writes`: assert that it is empty | — |
| `links_listing_changed` :753-762 (an UPDATE trigger, reached through the folders cascade :403) | `changed` and `files_log` on a folder re-key | First-import folders are new and aren't re-keyed (inferred). If one is, the cascade scans `links` without `links_fm`. Bulk mode refuses a re-key, tested | — |
| The change feed (`meta.seq`, `seq`, `changed`) | Written by the writer, not by a trigger (`writers.rs:312-322, 59-61`) | The bulk writer takes one number per commit | — |
| `files_log`, `hash_runs`, `file_failures`, the import queue | Only on UPDATE or DELETE, or on `analysis`; the queue is an index | Nothing | — |

No recompute needs Rust. `hash_runs` (the one Rust fold, `rebuild.rs:2134`) stays empty, because there are no analyses
yet.

### What each variant does to LIVE_SCAN_VIEW_PLAN

| Step (`LIVE_SCAN_VIEW_PLAN.md`) | V1 | V2 |
|---|---|---|
| 1, ask the disk first (:69) | The bulk path asks nothing; unchanged for rescans | Unchanged |
| 2, pair as you go (:85) | Not needed in bulk | First imports are settled at write time (step 3); rescans as planned |
| 3, hide unsettled rows; the tree reads `folders.present` (:126) | `folders.present` is stale until derived; the tree is empty | Unchanged; nothing is unsettled on a first import |
| 4, batches by age (:135) | Batches aren't visible; 2M-row commits | Unchanged |
| 5, `Change::Recorded` (:144) | Must not fire; a "building" event instead | Unchanged |
| 6–11, desktop refresh (:156-239) | Nothing to refresh; shows "building" and progress | Unchanged |
| 12, tracing (:241) | Adds the bulk phases | Adds `scan.defer` and `scan.index` |
| 14, constants (:263) | — | Batches are held for less time; re-measure |

## Measurements (before D1; scratch home only)

Every run sets `PG_HOME`, `PG_CATALOG_DIR` and `PG_PREFS` to a scratch folder, never `D:\PhotoGallery`. Release builds,
on an idle machine.

- **Source:** the synthetic listing (`pg_scan::scan_with`, feature `bench`, `crates/scan/src/synthetic.rs`).
  - Status: built in the bench probe (`fn generate`, `crates/bench/examples/first_import_probe.rs:685`, Pareto sizes), not in `crates/scan/src/synthetic.rs`, whose `generate` has no Pareto or hard-link logic.
  - Its generator is extended to E:'s shape: Pareto folder sizes, about 170 files per folder, some hard links (copy the
    shape of `eval/catalog-ceiling/src/gen.rs`).
  - Its `TreeListing` holds the tree in RAM; that's a bench, not the app.
  - A check at 1M on disk uses `scan_probe` (`crates/library/examples/scan_probe.rs`) on a library from
    `tools/profiling/synthetic_library.py`.
- **M1, today's path at 1M and ~5M:**
  - wall time;
  - the walk's step tallies (`walk.rs:46-55`): `scan.write_batch` and its nested `batch_record` and `batch_flush`,
    `consume`, `relist`;
  - the pairing spans (`rebind.*`) and `pass.mark_missing`.

  The wall time minus `scan.write_batch` is the walk's own ceiling.
- **M2, attribution:** the same inputs, one change per run:
  - (a) the lane's cache at 64 and 256 MiB instead of 8 MiB;
  - (b) D dropped for the walk;
  - (c) step 3's settled writes;
  - (d) the links inserted from `FLUSH_FILES`' returned ids instead of the identity re-join (`writers.rs:63, 69`);
  - (e) every trigger on `files` and `links` dropped. This is for reference only, to size the triggers' share; it isn't
    a proposal.
- **M3, building after the walk,** at 1M and 5M, with the app's PRAGMAs:
  - for each D index: the CREATE INDEX time, the peak WAL size, and how long the write lock is held;
  - for V1: all 9 indexes, the recompute table above, and V1b (a) against (b).
- **M4:** bench A at 25M with WAL, `synchronous = NORMAL`, foreign keys on and `temp_store = FILE` (a variant of
  `sqlite.rs:180`), against A's 179 s.
- **M5:** kill the process (`taskkill`) at each phase at 1M. Record the time to resume, `integrity_check`, the counts
  oracle and what the UI shows.
- **M6:** the real E: with the chosen variant. The user starts it. Run 2026-12-09, partly (Results: M6).

## Verification

- `cargo test -p pg-catalog -p pg-scan -p pg-library`, run natively from PowerShell with plain `cargo`. Covered there:
  - the census and the schema tolerance;
  - the gates;
  - step 3's equivalence property test;
  - an equal dump with deferral on or off;
  - crash resume and the counts oracle.
- With V1, also bulk against the live path on the same synthetic walk, compared as a canonical dump without ids (files,
  links, `folders.present`, counts, the order of the stamps).
- An offscreen run on a 50k-file synthetic library, as in `LIVE_SCAN_VIEW_PLAN.md:330-338`: the tree and grid fill in
  (V2), and there is no `ui.dispatch_slow`.

## Risks

- **D18:** CREATE INDEX at 100M writes GBs into the WAL (inferred). One index can't be built in 5M-sized steps, so the
  options are a temporary exception to the ceiling, or journal DELETE under an exclusive hold. M3 was to decide; the decision of 2026-12-09 (below) settled it.
- **The write lock:** each build holds it for about 44 s at 100M. Ratings and other lanes wait, so the busy timeout
  must cover it.
- **The deferrable set drifting:** a new `INDEXED BY` on a D index would break the gating. The census test guards it.
- **Step 3's proof** (as built: the rule is per folder and depends on no other lease; a DISPLACE un-settles the walk's rows by `writers::unsettle`, `writers.rs:298`) rests on "no other scan lease" and "no `DISPLACE`". The property test must cover followed links and
  identities shared across roots (`writers.rs:610-613`).
- **V1 only:**
  - every reader is gated, and walks can't be preempted;
  - hard links need a dedupe;
  - a crash leaves a large state with no indexes;
  - the GUI and other processes are blocked for the whole build.

## User decisions owed

- **D1:** V1 or V2. *Decided 2026-12-09: V2, built with W.*
- **D2:** when the mode engages: only on an empty catalog, or from a size estimate from `FSCTL_GET_NTFS_VOLUME_DATA`
  (validated, `NTFS_MFT_SCAN_PLAN.md` row 7.4). *Decided 2026-12-09: only on an empty catalog (a build covers the
  whole table).* Widened by D7: also for a root whose first walk never finished, when its files are the catalog's only
  ones (row R1).
- **D3 (V1):** finish or truncate after a crash.
- **D4:** whether owed builds run in Prepare or in the background. *Decided 2026-12-09: in Prepare.*
- **The builds and D18** (the Risks' first item). *Decided 2026-12-09: an exception for the owed builds, each followed
  by a TRUNCATE checkpoint; the ceiling holds for every walk, pairing and sweep batch.*
- **D5 (V1):** how hard links are handled.
- **D6 (V1):** whether the walk can be preempted.
- **D7 (R1):** how a stopped first import keeps its fast path: D2 widened to a root whose first walk never completed, or
  a resume frontier (`NTFS_MFT_SCAN_PLAN.md` row 3.12, not built). D2 was decided on the build's cost alone. *Decided
  2026-12-09: widen D2.*
- **D8 (R4):** whether a first import does its INSERT-trigger work once per batch, reversing "the INSERT triggers stay"
  (decided 2026-12-02: `NTFS_MFT_SCAN_PLAN.md:936`, D1 and V2 above, `DATABASE.md:444`). The basis so far: the INSERT
  statements' own time, 3.7–5.0 s per million with the triggers against without, an upper bound of ≈47–63 s at 12.65M;
  whole-walk differences ranged 1.6–10.2 s per million, too noisy to decide on. *Decided 2026-12-09: measure first
  (M7); the triggers stay meanwhile.* M7, 2026-12-10: 3.8–5.2 s of a 1M walk of 20–21 s (Results: the E: proposals).
  The decision is owed again.
- **D9 (`BOUNDED_MEMORY_PLAN.md` 3.1.4c):** whether a folder's first listing stops after `INLINE_ENTRIES + 1` entries, so
  a folder that fails later ends partly recorded, as a failing relist already does, instead of unreadable with no row.
  *Decided 2026-12-09: accepted.*

## Not verified

- How much of a real run's listing time the synthetic results explain: the synthetic walk lists no disk. The 2026-12-09
  run's writer phase matches the probe's per-row costs; its listing phase does not compare (Results: M6).
- The identity re-join's share (M2 (d)): it needs a code change to measure.
- The 100M figures in Results, which are scaled from 1M and 5M, not measured.
- Which index the planner takes for the `known` and `probe` subqueries (checked: `links_file`, see FIRST_IMPORT_FOLLOWUPS_PLAN.md W10).
- The thumbnail cache's query that reads `files_seq` is `Catalog::thumb_candidates` (`work.rs:98`, with a checkpoint); row 2 gates it.
- The insert order and cost per index in walk order.
- The WAL size and lock hold time of a 100M CREATE INDEX in WAL mode.
- That a first-import folder is never re-keyed.
