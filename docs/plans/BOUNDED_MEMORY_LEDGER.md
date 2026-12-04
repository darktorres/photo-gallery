# Bounded-memory plan: task ledger

> Record: content as of commit `dc815d67`, 2026-12-02.
> Plus the 2026-12-02 design review: each open item that needed a design now names the plan step that holds it. Updated 2026-12-02.

<!-- markdownlint-disable MD060 -->
<!-- MD060 (aligned tables) is off for this file only: the step tables it used to hold had cells of up to ~1,600 characters. The steps are checklists now, so this may be removed. -->

> Tracks every step of `docs/plans/BOUNDED_MEMORY_PLAN.md` (§4 Phases 1 to 8). Each step is split into sub-tasks: `[x]` is done, `[ ]` is not done.
> This ledger is a status record only. The plan stays the source of the design; the open questions and decisions are in the plan's §3, §5 and §7 and are not repeated here, except where a decision is waiting for the user.

## How to read the status

- **Done** (`[x]`): the code is in the tree, and a test or run named in the item covers it. "Tests pass" means the named crate's tests passed at the stated point.
- **Not done** (`[ ]`): the item is missing, or it is written but not yet run. The item says which.
- Each step has a status line: **Built** (its code is in, with items still open), **Partial**, **Not started**, **Blocked** (a prerequisite is named), **Deferred** (the plan defers it), **Moot** (the plan has dropped it).
- Nothing here covers the Qt crates (`pg-desktop`, `pg-gallery`, `qt_thread`): they have not been built.

Commits since `b8bcf079`: `3657f63f` (module cycles, `pg-sqlite`), `b9f9da06` (borders clock, thumbs read-ahead), `fe136ad9` (Linux job passes), `a51a1878` (plan and ledger decisions), `4ea4b7c3` (ledger), `2108497f` (ledger rewrite), `5b97f85e` (Phase 1: gate, sweep, progress phases, lint), `fa5c226a` (verification build: write tags, the authorizer, the WAL high-water), `bfed06e8` (decisions 10, 12, 13, 15, the pairing wiring, `files_unpaired`, the bad-list spill), `dc815d67` (the 1B bench dropped). The 2026-12-02 design review changed only the plan and this ledger.

## Prerequisites outside this plan

- [x] `CATALOG_SIZE_PLAN` phases 1 and 2 are built, per that plan's 2026-11-26 status.
  - [ ] Its step 6: benchmarks.
  - [ ] Its step 7: the Linux pass with the named checks (reference keys, case-variant names, multi-volume pairing, the upcase tests). `check-linux` at `fe136ad9` ran the workspace tests in the container, not these checks on their own.
  - [ ] Its step 8: docs.
- [ ] `NTFS_MFT_SCAN_PLAN` step 1 (the `links` table, volume-relative paths, a folder row per directory): **not started**. Blocks §3.9, the links parts of §2.1, §3.4 and Phase 7, and the links model in §1.3.
- [x] Fork `libsqlite3-sys`: `SQLITE_TEMP_STORE=0` in `photo-gallery-defaults`, pushed as `6f5c6da` on the fork's `photo-gallery-0.43.0`. This repo's pin moved to it (`Cargo.toml`, `Cargo.lock`).
  - [x] `pg-catalog` and the other touched crates' tests pass with the new pin.
  - [ ] `just lint` and `check-linux` have not run with the new pin.
  - [ ] The fork's `master` has diverged (its tip `d48197b` vendors rusqlite 0.37.0). It was not touched.
- [x] FTS5 is off in the feature build (fork commit `6f5c6da`), per `SECURITY_HARDENING_FIXES.md` §5.
  - [ ] The names index (7.16) adds it back, through `LIBSQLITE3_FLAGS` or a feature, when it is started.
- [ ] `BOUNDED_MEMORY_PLAN.md` §5.0 design round: **not started**. Phase 5 waits for it.

## Phase 1: shared foundations (no behaviour change)

### 1.1 Temp storage on disk: Built

- [x] `SETTINGS` sets `temp_store = FILE` and `journal_size_limit = 64 MiB` (`crates/catalog/src/schema.rs`).
- [x] Fork define `SQLITE_TEMP_STORE=0` (prerequisite above). The pin is moved.
- [x] Lint `no_memory_temp` in `tools/boundaries.py` refuses `temp_store = MEMORY` in production code and the catalog's SQL. It passes.
- [x] `ORDER BY` totality audit of the production SQL. Four orderings had no total tiebreak and were fixed: the nearest-height lookup in `thumbcache`, the file and folder ledger ends and the newest-first list in `ledger.rs`, and the write-queue test oracle. The pending-import oracles in `work.rs` now end in `f.id`. The other production orderings end in a unique key.
- [x] Bench, before and after, on a 2,000-file synthetic library: five alternating runs of the release driver over fresh homes, the same code with memory temp storage against file temp storage. First scan: 0.49 s memory, 0.58 s file (+17%). Rescan: 0.33 s against 0.34 s (within noise). The callgrind harness was not used: it counts instructions and cannot show this. Results: `timings-ab.txt` in the scratchpad.
- [ ] `just lint` and `check-linux` with the new pin.
- [x] NULL-volume rows (decision 13): closed by the `CHECK` on `files` (a row without a volume is missing), so the pending-import order has no NULL-volume tie to resolve.

### 1.2 Connection setup, roles, hooks, URIs: Built, with items open

- [x] `role.rs`: 16 roles with fixed caches and `writes()`; `Catalog::open(path, rules, role)` at all call sites.
- [x] `attach_uri` (`pg_platform::sqlite`), used by the rebuild, with its absent-path test.
- [x] One composed progress handler (`pg_dbfile::install_progress`) on every connection. Under `instrumented` it also counts its calls (`progress_calls`).
- [x] WAL hook: each commit records its log size as its file's high-water (`pg_dbfile::wal_high_water`, keyed by path, since connections to one file share its WAL). A test checks it.
- [ ] The hook keys by the database the hook names (schema name and `sqlite3_db_filename`), not the main file's open path: today an attached WAL database's commits are recorded under the main file, and an aliased path gives a second key. The high-water is a harness metric only (D18).
- [x] Authorizer under `instrumented` (`pg_dbfile::guard_writes`, installed by the catalog's three production open sites, not in test builds). It denies an `UPDATE` of `files.missing` outside a tagged scope and counts the allowed writes per tag.
- [x] Write tags on the seven production write sites (`scan.displace`, `scan.changed`, `roots.mark_missing`, `removal.hide`, `upgrade.held`, `pair.identity`). Their statements compile on every run in the instrumented build (`pg_dbfile::execute_write`); the app keeps its statement cache. The driver's scan, deletion, touch and rescan run clean under it.
- [x] Tests: `pg-dbfile` 23 pass with and without the feature, including the per-run authorizer test. `pg-catalog` 550 pass in both configurations.
- [ ] The read-transaction spans (D31), which the census of §8.2 reads: a VFS shim in `pg_sqlite` under `instrumented`, at the WAL read locks (`xShmLock`), with a `read_tag` thread-local beside `write_tag` (plan §1.2). Wrapping transactions was rejected: it misses autocommit reads and held `Rows`.
- [x] Settled by the review: `WriteBatch` keeps reading the NOOP checkpoint's `pnLog`, the live WAL across processes, and does not read the high-water, which only rises and sees this process alone (D18). The earlier item ("reads the high-water"; "no-op `pnLog`") was wrong.
- [ ] The `instrumented` build's authorizer has not been run in the verification harness (Phase 8).

### 1.3 Guard toolkit: Built

- [x] `fixture/plan.rs`: `Plan::of`, `assert_streaming`, `assert_temps`, `assert_bounded`, `assert_write_fanout`, `steps_of`, `with_billion_stats`.
- [x] The queue and ledger tests use it.
- [x] `writers.rs` and `thumbcache`'s eviction lookups use it (2026-12-02, run in the test suites).
- [x] No ad-hoc `EXPLAIN` left in `browse/read/tests.rs`, `pair.rs` or `lifecycle.rs`.
- [ ] `query/src/lib.rs` keeps its own `EXPLAIN`. It has no catalog dependency, and the guard lives in the catalog. A dependency would make a layering cycle, so this is kept on purpose.
- [ ] The `examples/` probes keep their own `EXPLAIN`.
- [ ] The guards with no statistics must run before `with_billion_stats` (which uses `ANALYZE`). The guards are not checked that way yet.

### 1.4 Write discipline: Partial

- [x] FIFO write gate (`transaction.rs`), reentrant, with a 1 s yield.
- [x] Gate waiters end their wait only on a stop for their thread or the connection's busy timeout. A `Patience` deadline does not extend a gate wait (decision 2). `pg-catalog`'s 549 library tests passed with this, and 550 passed later.
- [x] `WriteBatch` (`batch.rs`).
- [ ] The WAL ceiling is not enforced: `hold_wal_under_ceiling` runs one PASSIVE, one RESTART whose busy result it ignores, sleeps, and begins anyway. It becomes D18's stoppable loop (wait for the backfill, then retry the RESTART, `Busy{until}` past a deadline).
- [ ] `pg_sqlite::wal_frames` returns `(pnLog, pnCkpt)`; today it drops `pnCkpt`, which the loop needs.
- [x] `P` pinned at 2 pages per row. It was measured at 1 page per row (9 pages over 64 flips; 12 with parked writes), with a margin of 2 that is a choice for review (decision 3). Test: `a_driving_row_writes_no_more_pages_than_the_pin`.
- [ ] One source for P: `batch.rs` uses `PAGES_PER_ROW = 40`, the measurement pins `P_PIN = 2` (`missing_writes.rs`). The bound gains K, the pages the flush skips while in use.
- [ ] The `set_rating within 150 ms` test during a batch. It needs the desktop app.
- [x] `sqlite3_db_cacheflush` inside a write transaction: answered from the vendored SQLite 3.54.1 source. On a WAL file it cannot return busy; on a rollback-journal file it can, after waiting the busy timeout while holding the write lock (plan §1.4).
- [ ] Its consequences: `WriteBatch::new` refuses a non-WAL main database and a writable attached rollback-mode one; a busy from the flush means "commit now" (today `count()?` drops the open batch); the test on a WAL file with a 5 s reader.
- [ ] `WriteBatch` has no production caller yet.

### 1.5 Keyset and subtree primitives: Built

- [x] `KeySeek` (`keyset.rs`), `FolderPages`, `SkipMerge` (`subtree.rs`), `paged`, `under_range!` (`sql.rs`).
- [x] `SkipMerge` is used by §3.3.
- [x] The oracles `folders_under`, `folder_ids_under` and `skipped_folders` are kept for tests.
- [x] The walk-filter index `(walk, path_key)` is not in the plan, so it is not a gap.

### 1.6 `pg-spill` and platform primitives: Partial

- [x] `pg-spill`: ExtSort (with `merge_reduce`, whose reduce must be associative, and a grouping test), SpillQueue and SpillStack, PagedFile, the codec, ReorderSpill, ScratchRoot. Its root forbids unsafe code.
- [x] `platform/file.rs`: `Staged`, `read_at`, `write_at`, `is_out_of_space`.
- [x] Headroom for claims written into §1.6: pass 64 MiB, maintenance 256 MiB, interactive none (decision 9).
- [x] Stale-temp sweep: `pg_platform::file::sweep_staged` removes `.<pid>-<seq>.staged` files left by a crash. On Windows a file another handle holds is kept. It is called by `Prepare::run` under the catalog's lock. Test: `the_sweep_removes_a_crashed_temporary_and_keeps_a_held_one` (Windows only).
- [ ] USN platform (`usn.rs`, `token.rs`, `Journal`). Belongs with §3.9.
- [ ] `detachable()`, `mount_root`, `peak_private_bytes`, `probe_entry`, `access_projection`, `unpriv_selftest`, collation, `VolumeGuard`.
- [ ] `first_call`: the earlier ledger listed it as not done, and one file mentions the name. That was not checked against the plan's version.
- [ ] The codec's caller-defined flag bits, one extra varint field, and a block close at a frame count (plan §1.6), for the walk's frames (§3.1).

### 1.7 `pg-model` shared types: Built, with items open

- [x] `ItemRef`, `GlobalRow` and `ListEpoch` derive serde (`GlobalRow` and `ListEpoch` are `serde(transparent)`, as `Rank` is). Not compiled yet.
- [x] `FolderCache`'s 8 MiB LRU cap is tested (`a_folder_cache_evicts_its_least_recently_used_folder_past_its_bytes`).
- [x] `LayoutY` associativity is tested (`layout_sums_associate_exactly`), and the base-relative conversions are tested too.
- [ ] `desktop/src/shell.rs` still passes ids as `f64` (§7.9).
- [ ] Band edges 0-7, 8-15, 16-22, 23-31 are provisional until §5.0 sets them (decision 1).

### 1.8 `pg-jobs` pipeline and progress: Partial

- [x] Pipeline: `Feed`, `run_feed`, `batched_feed`, `Ended`, `Order::Index`, `SpillCodec`. Control: `lower_total`, `raise_total`.
- [x] `PassPhase::PreparingCatalog` and `PassPhase::PreparingPhase { phase }` (progress phases, not notices). Their span and lane-model arms are in.
- [x] `PreparePhase` moved to `pg-model::progress`. The catalog's modules import it from there.
- [x] One wording key per preparation phase (`msg-prepare-*`, `msg-preparing-catalog`).
- [ ] The producer, with §2.7: a root `pg_jobs::Control` the caller owns, passed into `App::open`, with an adapter for `PrepareProgress`; `Control::set_total`. Not a bus (no replay) and not "when the window starts" (the catalog opens before `QGuiApplication` exists). Plan §1.8.
- [ ] Drop `PassPhase::Rebuild`: the startup rebuild reports `PreparingPhase{Carry..Swap}`, and nothing else rebuilds.
- [ ] Journal notices `JournalInactive`, `JournalWrapped`, `JournalBaseWrapped`. Deferred to §3.9, which produces them.
- [ ] Tier-1 phases. They wait for §5.0.
- [ ] Pass crates still use the slice wrappers until §4.1 moves them.

### 1.9 Lease helper: Moot

- [x] Replaced by D16 (`lease.rs`).

## Phase 2: schema, rebuild, upgrade and startup

### 2.1 Baseline objects: Partial

- [x] `files.borders_due` moved from `analysis`, with `files_borders_due`.
- [x] `files_identity`, `folders_path_key`, `files_present_order`, `folders.present` and its triggers.
- [x] `file_writes` parked columns and their partial indexes; `write_parked_roots`, `write_parked_folders`; `root_removals.cursor`; `hash_runs` and its triggers; `counts` and its 14 triggers; `log_horizon`; the status-crossing triggers.
- [x] `files_unpark_writes` trigger.
- [x] `files_unpaired` is keyed on `folder_id` (plan §2.1 and §3.2; `baseline.sql`).
- [x] The borders clock is reverted: `files.borders_seq` and `meta.borders_seq` are gone, and the trigger stamps `seq` (decision 10).
- [x] `scan_leases` takes a `kind` column; the upgrade's lease is its row (`kind = 'upgrade'`, id -1). The scan readers read only `kind = 'scan'`; the `meta.upgrade_lease` seed is gone (decision 15).
- [x] `CHECK (volume IS NOT NULL OR missing = 1)` on `files`: a row without a volume is a displaced, missing row (decision 13).
- [ ] `links`, `links_present`, `links_order`, `folders.volume/file_ref/parent_id`. Needs MFT step 1.
- [ ] `scans.kind`, `scans.usn_state`, `files.own_from/own_usn/content_gen`, the USN journal tables, `folder_journal`. Needs §3.9.
- [ ] `pdq_indexed`, `pdq_near`, the PDQ tables. Needs §5.0.
- [ ] Meta seeds `view_epoch`, `thumb_epoch`, `upgrade_<step>`, `built_token`. The `bulk_walk_*` keys are replaced by the `bulk_walks` table.
- [ ] `files.hashes_due` with `files_hashes_due`, its clear and stamp triggers and a `counts` column, replacing `hashes_owed` (plan §2.1, §4.1).
- [ ] `files.name_key` (computed in Rust) with `files_mn` on the column, replacing the `path_name_key(name)` expression index (plan §2.1, §2.5).
- [ ] The exit triggers for flag 2 (import on `volume, file_ref, missing`; borders also on `pending`), and `counts.stale` and `counts.borders_stale` (plan §2.1).
- [ ] `bulk_walks(kind, volume, gen, ref, id)` (plan §2.1, §4.1).
- [ ] `thumb_forget`, the durable outbox (plan §2.1, §3.5).
- [ ] `root_removals.discard`; `scans.root_key` with its index, and `finish_scan` deleting the root's earlier scans (plan §2.1, §3.4).
- [ ] Widen `files_unpark_writes` to every change of the file, setting `attempts = 0` as well (plan §2.1, §4.3).
- [ ] `files_log` shape is kept as `(seq, file_id, kind)`. The plan's shape is not built.
- [ ] `folders_shown` is not added (its meaning is undefined in the plan).

### 2.2 Catalog rebuild: Built, with items open

- [x] State machine Start → Copy → Index → Verify → Derive → Finish → Swap, with a manifest written by `Staged`, per-step transactions with `rebuild_progress`, and resume by digest.
- [x] The copy attaches the kept file read-only through `attach_uri`.
- [x] Errors `Rebuilding`, `RebuildBlocked`, `KeptChanged`, `NoSpace`, `OutOfSpace`; the preparation progress phases.
- [ ] Salvage. Today one corrupt page empties the catalog (`restart_without_rows`). The design (plan §2.2 step 8): probe which file is damaged; step by rowid and gallop past a damaged region; `rebuild_dropped` ranges; report ranges, not rows; a `quick_check` before calling a failure a data error.
- [ ] Copy every rowid table by `rowid` (composite-key tables too); fold `copy:borders` and the `volumes` step into the batched copies.
- [ ] Verify in `CARRIED` order (today by table name), as an ordered merge over each child's FK index; orphans of a dropped range are deleted and counted.
- [ ] The keys step inside the rebuild: today `copy:keys` runs after the copy with every index dropped, in one transaction, O(F²) + O(F·N) (`folder_holder` and the per-folder `UPDATE files` scan). It moves between the `folders` and `files` copies with `rebuild_folder_map` (plan §2.2 step 4).
- [ ] The `view_epoch` seed.
- [ ] A `SQLITE_FULL` test, and the kill-and-resume child-process test.
- [ ] Swap identity by a built token in the manifest and the built file's `meta` (D23), not size and mtime. The file index was rejected (FAT, SMB, ReFS, Linux `st_dev`).
- [ ] A cancel: `PrepareProgress::stopped()` and `Error::Cancelled` (plan §2.2 step 12).
- [x] `recompute_keys` is paged: `lifecycle::recompute_keys` calls `upgrade::recompute_keys_all`, by folder id; the Vec form is `cfg(test)` only. The earlier item was stale.
- [ ] Stale doc comment at `schema.rs:16` names `carry_rows`.

### 2.3 Post-freeze migration machinery: Deferred

- [x] Nothing to build until the first release (`RELEASED` is empty), or until §7.17 is built.

### 2.4 Writers adapted to the new columns: Built

- [x] `AnalysisWriter`, `BordersWriter`, `work.rs`, `lifecycle.rs`, `fixture/state.rs`.
- [x] `ScanWriter` and `mark_pending` were reviewed in the same pass.
- [x] Trigger coverage test extended: the 14 `counts_*` rows are in `TRIGGER_TESTS`.

### 2.5 Upgrade: version recomputes off the preparation: Built (GUI not run)

- [x] Steps: Import A/B, Borders A/B, Taken, Pairing, Keys (paged, then `REINDEX files_mn`), Held, Thumbs. `begin_marks` is O(1).
- [x] Every gated caller reads through `skip_while_upgrading` (`catalog/error.rs`).
- [x] The Keys step runs before any lane or scan.
- [x] Counts, option C (the user's choice): the progress line and the driver's status show the due steps.
- [x] The Upgrade's held step tags its write (`upgrade.held`).
- [ ] Verify the GUI rendering of the progress line. The Qt crates are not built.
- [x] The upgrade lease is a kind in `scan_leases` (decision 15, D16).
- [ ] The bulk walk's second stream, which returns flag-2 rows. Pass B stands in for it (decision 14). Design in plan §4.1: per-volume frontier written with the batch, `gen` compare-and-set, done when `counts.stale` is 0, total `pending + stale`; it needs the exit triggers (§2.1), which are not built.
- [ ] The gate for flag-2 rows opens when Pass A ends, not when the step is idle.
- [ ] Remove Pass B once the stream exists; a catalog stored at phase ≥ 1 reads as idle (a fixture tests it).
- [ ] The Keys step rewrites `files.name_key` in pages with an exact read macro, and `REINDEX files_mn` (one transaction over the whole name index) goes. A test for the key-version window (a delete touching `files_mn` before the reindex), which today's test cannot catch.
- [ ] Counter-family recounts (no mark yet), shadow steps, the concurrent-writes proptest.

### 2.6 Counters and status: Built

- [x] The `counts` row and its 14 triggers; `status` reads the row; `old_status` is the test oracle.
- [x] `WriteStatus.queued` shows `writes_left`, and the desktop shows it (decision 5).
- [x] `failed_retryable` counts import failures whose retry is set (decision 4). It is 0 today, so it needs a test once retries exist.
- [ ] PDQ band and identity counters. Their tables do not exist yet.
- [ ] `status()` still runs one `count(*)` over `present_pdq_pairs`.
- [ ] The `bulk` flag is present, and nothing reads it.

### 2.7 Startup off the GUI thread: Not started

- [ ] Needs a Qt build. It is also where the preparation producer (§1.8) belongs.
- [ ] The open worker also covers `Point::start`, `Inbox::start`, `open_thumbs` and the start reads, which `App::open` blocks on today; Close and Quit set the `Control`'s stop (plan §2.7).

## Phase 3: scanner and pairing

### 3.1 Walk: Built (tests pass at `fe136ad9`)

- [x] `scan/walk.rs`, `frames.rs` (spills past 16,384 frames, walk order kept), `order.rs`, `seen.rs` (`INSERT OR IGNORE` probe).
- [x] The scan is split into leaf modules: `error`, `listing`, `skip`, `pace`, `stats`, `job`, `pool`, `run` (`3657f63f`).
- [ ] Pooled offers only for RAM frames. A huge folder's spilled frames walk on the main thread (slower, not lost). Design in plan §3.1: offers only from the top `OFFER_WINDOW` of RAM and spills only below it; `AHEAD` split into `OFFER_WINDOW` and `AHEAD_ENTRIES`; spill the bottom half, refill one block at a low-water mark; a block closed at each relist mark.
- [ ] The two-stage split (plan §3.1): the folder lister emits a classified stream, and one consumer trait has the walk as its only implementation. The Dirty consumer and `SortedSink` wait for §3.9, after MFT step 1. The earlier `Mode`/`Sink` pair was dropped: Walk always pairs with the direct sink and Dirty with the sorted one, and the plan's modes are Walk and Dirty, not walk and journal.
- [ ] Frames relative to their parent (plan §3.1): an ancestor stack with the full jobs and pending-children counts; a frame holds name, id, `at` delta and flags, through `pg_spill::codec`. Today a frame holds its key, chain and full path: about 290 B at depth 6, not the 40 B the earlier item said. The plan's 8–20 B is an average; the bound is 27 + 2 B per name unit.
- [ ] `Walker.skipped: Vec<Skip>` grows with the count of skipped folders; skips go to `temp.scan_skips` as they are met.
- [ ] A walk whose pairing stopped is recorded as incomplete (today it still runs `mark_missing` and `finish_scan`, and tiers 2 and 3 are skipped for that scan); tier 1 takes only the root's stop (plan §3.1).
- [ ] Verify `volumes.serial` is indexed (probe and `prior_states`).

### 3.2 Scan identity pairing: Partial

- [x] `pair_after_scan_stoppable` (stop flag, resume position in `temp.pair_cursor`).
- [x] Ambiguous-set spills, `SkipCover`, the `reference_pair` oracle.
- [x] The scan calls the stoppable pairing (`pair_after_scan_stoppable`, `scan/src/walk.rs`) with the pass's `Control` stop check. The pairing takes a stop predicate, as the thumbs pass does.
- [x] `files_unpaired` keyed on `folder_id` (plan §2.1 and §3.2).
- [x] `unpaired_with_data` reads through that index, joined with the root's folders (its count query names the index).

### 3.3 mark_missing: Built

- [x] Paged sweep (`FolderPages` + `SkipMerge`), `sweep_ledger`, `write_marks`, the `reference_mark_missing` oracle.
- [x] The reparse gap is fixed: the skip slice goes to `temp.scan_skips` with a `failure` flag.
- [x] Per-row marks are tagged (`roots.mark_missing`) and compile on every run under `instrumented`.

### 3.4 Root removal: Partial

- [x] Paged `hide_pages` and `drive_one`, `root_removals.cursor`, range-bound `delete_empty_folders`.
- [x] The per-row hide is tagged (`removal.hide`) and compiles on every run under `instrumented`.
- [ ] Discard as a mode of the drive (`root_removals.discard`), paged and resumable. Today `discard_removal` deletes every remaining file in one transaction (an unbounded WAL), builds Vecs of folder ids and temps, and is followed by a whole-cache `sweep_orphans`.
- [ ] `delete_empty_folders` per `FolderPages` page (today one statement under the root).
- [ ] `finish_folders` deletes `scans` by `root_key`. Today it reads the whole scan history into RAM, and that history is unbounded: only removal ever deletes a `scans` row.
- [ ] `removal_files_of` as one `count(*)` per marker; `temp_leftovers()` paged; `under_marker` reads every marker per call (review).
- [ ] Delete `adopt_hidden_folders` and its coordinator call (D1: it repairs older builds; it is O(n²) and unbounded in one transaction).
- [ ] Deleting links in pages waits for §1.3 and the links model.

### 3.5 Outbox: Built (tests pass at `fe136ad9`)

- [x] `spill_outbox` past `OUTBOX_SPILL` (1000 ids) into `temp.pair_outbox`; `drain_pair_outbox(stop, forget)` drains in pages.
- [x] `after_pairing` forgets through `ThumbCache::forget_many`.
- [ ] The outbox is lost on a quit or crash: RAM lists up to 1,000 ids, then a temp table, spilled after the batch's commit. It becomes `thumb_forget`, written in each pairing batch's transaction; the RAM lists and `spill_outbox` go (plan §3.5).
- [ ] `drain_pair_outbox` takes `&dyn Fn() -> bool` (today `&AtomicBool`), and the library passes `ctl.stop_requested()`.
- [ ] The drain also runs at the start of each Thumbs pass and once in `App::open`.

### 3.6 `import --again`: Moot

- [x] The command line is gone.

### 3.7 Housekeeping (`prune_files_log`): Built

- [x] `prune_files_log`, `LOG_KEEP` 1M, `LOG_PRUNED_TO` 512k; called from the Scans pass's `Done` arm.
- [x] The `files_log` comment in `baseline.sql` describes the pruning that exists (§3.7).

### 3.8 Missing-writer allowlist and fan-out: Built

- [x] `missing_writes.rs`: a source scan, with 14 allowed sites and the SET-clause match. The `dbfile` authorizer's test is an allowed site too.
- [x] Fan-out pin `ROWS_PER_FLIP = 6`, counted in rows (`Δsqlite3_total_changes`), as the plan defines `c`.
- [x] `P` pinned at 2 pages per row (§1.4).
- [x] Follow-ups: `file_writes_next` dropped, `files_unpark_writes` trigger, `write_parked_roots_recheck` index.
- [ ] Migrate the tests' own `missing` writes to `raw::set_missing`, which shrinks the allowlist.
- [ ] `mark_unheld_missing` is one folder-wide UPDATE per extension. It is allowlisted as §2.5 debt.

### 3.9 Journal rescan (NTFS): Blocked

- [ ] Needs MFT plan step 1 (links, volume-relative paths, a folder row per directory).
- [ ] Needs the USN platform (§1.6).

## Phase 4: work lists, write-back, thumbnails

### 4.1 Work-list cursors: Built (tests pass at `fe136ad9`)

- [x] Keyset cursors for import, borders, placeholders and hashes (`cursors.rs`); `KeySeek::next_page` in its OR form.
- [x] The row-value form is not a range over the expression key, measured: the planner searched the volume from its start on every page. The index walks use the OR form.
- [x] The pass crates `import`, `borders` and `thumbs` use `batched_feed`.
- [x] `FolderCache` returns `Arc<[u8]>`.
- [x] The pending-import oracles end in `f.id` (a total tiebreak).
- [ ] Hashes: every start reads the whole owed set and external-sorts it, every lane reads every volume's rows, and a lane stop discards the build. With 4.6M owed rows a pass preempted more often than its build never yields. The design is the `files.hashes_due` index walk (plan §4.1), which needs no stored position; `OwedWalk`, its ExtSort path and `key_probe` go. A stored `file_id` position was rejected: the walk is not in id order.
- [x] NULL-volume rows cannot be pending: the `CHECK` on `files` makes a row without a volume missing (decision 13). No separate walk is needed.
- [ ] The bulk walk's second stream (decision 14). Stays a hook until §2.5 builds it; its design is in plan §4.1.

### 4.2 Borders pass on the cursor: Built

- [x] The borders pass runs on the cursor, with a per-page `file_failures` probe (`Cursor::failures_among`) and a flush at every end.
- [x] `files_borders_stamp` trigger and its schema test.
- [x] The separate borders clock is reverted: `files.borders_seq`, `meta.borders_seq` and the cursor's clock are gone, and a borders flip stamps `changed` and `seq` (decision 10).
- [x] The borders trigger test asserts the stamp: a flip to due stamps `changed` and `seq`, and nothing else moves.
- [x] `lower_total` is restored for each page's skipped rows in the import, borders and placeholder feeds (decision 12, D6).

### 4.3 Write-back queue: Built (tests pass at `fe136ad9`)

- [x] `next_write` with 10 probes on `file_writes_ready`; parking (`queue/park.rs`); the prober (`writeback/prober.rs`); the streamed sniff, hash and copy (`writeback/file.rs`).
- [x] The unpark trigger clears `parked_folder`; `file_writes_next` is dropped; the recheck index exists.
- [ ] Not streamed: the rating read-back, the ExifTool orientation check and the recovery's `tag_of` read whole files (`Meta::read` takes a slice). They take a `Read + Seek` walk of the container's metadata blocks in `pg_metadata` (plan §4.3). A mapping was rejected (removable volumes, `unsafe`, delete of a mapped file).
- [x] `pg_edit::rotate` is unbounded by nature (a lossless turn needs every coefficient) and per file, so it does not break §1.2. Decided: it is exempt from the 64 MiB test, and its peak is documented.
- [ ] `rotate` streams its output to the staged temp, not `Outcome::Rewritten(Vec<u8>)`.
- [ ] The gigabyte test is `#[ignore]` and only estimates the peak.
- [x] Confirmed what the writer does with a job whose file goes missing while its folder is present: each NotFound counts as an attempt; five go in about 30 s; the job is then a dead row nothing revives; once the file is marked missing the job is dropped with a notice, and an unwritten rotation is lost.
- [ ] A missing file is a wait (plan §4.3): park it as waiting for its file at no attempt, queue a scan of the folder, never drop it for `missing = 1`, revive it through the widened unpark trigger (§2.1), show "waiting for `<file>`", and offer Retry only for failures a retry can cure.
- [ ] `park.rs` still says no unpark trigger exists (stale comment).

### 4.4 Thumbnail cache layout: Built (tests pass at `fe136ad9`)

- [x] Tables `entries_height`, `entries_height_lru`, `height_totals`, `chunk_heights`; heal meta keys; `CACHE_VERSION` stays 1.
- [x] `chunk_heights` does not grow with the library: its triggers delete a row whose count reaches 0, so it holds at most one row per non-empty chunk and height. The earlier item was wrong.
- [ ] The heal walk steps through every chunk index from 0 to `max(id) >> 16`, empty ones included, so its cost grows with every put ever made. It jumps to the next non-empty chunk (plan §4.5).
- [x] A put that cannot fit: not a behaviour change. The old `put` rolled back the evictions of a put that could not fit (`git show 8689275a^:crates/thumbcache/src/writer.rs`), and the new early return skips only that work. Kept by decision (plan §4.5): a global LRU across heights would make a pass evict its own entries, reset its checkpoints and walk again every round.

### 4.5 Cache writer ops (evict, heal, inbox cap): Built (tests pass at `fe136ad9`)

- [x] K-way eviction over `entries_height_lru` (1,024 victims per step, short-circuit on `height_totals`).
- [x] Heal in 65,536-id chunks; `TotalsFixed` only when totals were off.
- [x] Inbox cap of 32 MiB on `PutOne`. The damage move-aside is covered by §4.6's `damaged` meta key.

### 4.6 Thumbnail rounds, paged: Built (tests pass at `fe136ad9`)

- [x] Keyset walk per volume over `files_present_order`, with no checkpoint; id-order merge with a checkpoint, and `ExtSort` beyond one page.
- [x] `thumb_walk_page`, `thumb_failures_among`, `checkpoints.walk`, `meta.full_memo`.
- [x] The pending tests' fixture uses the native path rules (`fe136ad9`).
- [x] The changes merge's `bad` list spills through `pg-spill` beyond a page (plan §4.6). Test: `the_malformed_entries_beyond_a_page_are_spilled_and_come_back_in_order`.
- [ ] `thumb_candidates(None)` (66.8 s) is reached only when a checkpoint is ahead of the catalog (`since.filter(|c| c <= seq)` in `work.rs`). The design (plan §4.6): a check once per cache open, in one cache transaction, of checkpoints and walk rows against the catalog's clock, resetting all of them and bumping `checked.evictions`; `since` becomes required and returns `Ahead`; the unpaged form becomes test-only.
- [ ] One new volume makes every volume walk (`checkpoint_since` takes the minimum over volumes). Only volumes without a checkpoint walk (plan §4.6).
- [ ] A plan guard on `entries_at`.

### 4.7 `thumbs::run`: Built (tests pass at `fe136ad9`)

- [x] `needed` is an `Option`; every end writes failures and, when complete, the checkpoint.
- [x] A stopped pass keeps none of a read-ahead batch that arrives after its stop, and its pages go into the resume point (`b9f9da06`).
- [ ] The walk position is saved when a pass ends short, not per batch. A crash restarts the walk. The design (plan §4.7): the position rides in `Op::Put` and commits with the thumbnails; the catalog's failures and clears commit first; the saved position is the per-volume low-water mark of unsettled pages; the `WALK` upsert keeps the held-back seq; a full cache saves its position too.

### 4.8 `borders --csv` and `--import-review`: Moot

- [x] The command line is gone.

## Phase 5: PDQ pairing at 1B

### 5.0 Design round (before build): Not started

- [ ] A design document: the on-disk store, the join's shape, the dense-cluster path, the id-set replacements, and the residuals R-PDQ. Needs your review.
- [ ] Decide the PDQ band edges with the join (decision 1).

### 5.1–5.10 Build of the tier-1 layout: Blocked on 5.0

- [ ] Renumbered by the design round.

## Phase 6: the Duplicates filter and duplicate groups

### 6.5 Duplicates filter: Built

- [x] `query/src/lib.rs` uses `hash_run!` in place of `present_analysis!`; status-crossing triggers in `baseline.sql`.
- [ ] The PDQ part (`pdq_pairs` EXISTS) stays until §5.0.
- [x] Missing members at 0↔1 are not stamped, by decision (plan §6.5): a stamping trigger would fan out over every missing copy in one statement (against D10 and the WriteBatch bound) and buys nothing, since lists show present files and a returning file is stamped by its own change. The earlier reading of this as a gap, citing D25, was wrong (D27 and §6.5 are the relevant text).
- [ ] The §6.5 property test: a delta read since S equals a full recompute of the present files' status, including a file that flipped while missing and came back.
- [ ] `analysis_file_hash` and `analysis_pixel_hash` are not dropped yet.

### 6.1–6.4, 6.6–6.8 Duplicate groups: Deferred

- [ ] Until `docs/plans/PLAN.md` M3 is planned (Q-N2, decided).

## Phase 7: grid, browse, tree, Qt edge, edits

No Phase 7 step is started. Most depend on the links model (MFT plan), and the Qt parts need a Qt build.

### 7.1 Paged ChangeFeed (`files_log`, `view_epoch`): Partial

- [x] `files_log` exists in today's shape.
- [ ] The cursor-paged feed.
- [ ] The `view_epoch` seed.
- [ ] The behavioural column test.

### 7.2 Facets as chunked steps: Not started

- [ ] Contribution log.

### 7.3 Reader lanes with List coalescing: Not started

- [ ] Not started.

### 7.4 `build_run`: Not started

- [ ] Entries are links after §1.3.

### 7.5 `refresh_run`: Not started

- [ ] Not started.

### 7.6 Directory (layout checkpoints): Not started

- [ ] Probe findings recorded in the plan; the design is not final.

### 7.7 Client grid: Not started

- [ ] RefBook, checkpoints.

### 7.8 SlotWindow: Not started

- [ ] Golden ListView table: `golden/listview_rules.json` is not in the repo.

### 7.9 Desktop Qt edge: Not started

- [ ] Open: P7 (the controller as sole writer), and the move-from-none rule (recommended, not confirmed).

### 7.10 QML WindowView: Not started

- [ ] Needs a Qt build.

### 7.11 Folder tree: Not started

- [ ] `FOLDER_COUNTS` is 53.6 s cold; with `folders.present` it becomes a 559k-row read. The rewrite is not built.

### 7.12 Folder picker (non-Windows): Not started

- [ ] Not started.

### 7.13 Crops: Not started

- [ ] Not started.

### 7.14 Live pages: Not started

- [ ] The plan has no detail for this step.

### 7.15 Edit worker: Not started

- [ ] `worker.rs` exists (the window-writes thread).

### 7.16 Name index (`names.sqlite`): Not started

- [ ] Needs FTS5 in the fork (see prerequisites: it is off in the feature build).

### 7.17 Opt-in range indexes: Not started

- [ ] Needs §2.3 Shadow.

## Phase 8: verification harness, ledger, lints, docs

### 8.1 Generator (`crates/scale`, `synth`): Not started

- [ ] Synthesizes a catalog with trigger-maintained values checked against recounts.
- [ ] The synthetic library used for the bench (`tools/profiling/synthetic_library.py`) exists, but it writes files, not a catalog.

### 8.2 Ledger (`just plans`): Not started

- [ ] Statement tags.
- [ ] Class, temps, fan-out and total order.
- [ ] The read-transaction census, from the VFS shim (§1.2), beside the sampled live WAL against the ceiling (D31).
- [ ] The missing-writer allowlist (3.8).
- [ ] Open findings.

### 8.3 Lints: Partial

- [x] `no_memory_temp` in `tools/boundaries.py` (passes).
- [x] The layer file is updated for `spill`.
- [x] Module-graph cycles: 0 in every crate (`3657f63f`); the allowlist is empty.
- [ ] `pending_now` and `taken_now` usage lint.
- [ ] The Qt-edge lint, the autoindex, FK-index, no-upsert-on-analysis and no-REPLACE lints (2.1).
- [ ] No bare `unchecked_transaction` for a read outside a tagged read (D31).

### 8.4 Assert scenarios: Not started

- [ ] `huge-list`, `huge-keys`.

### 8.5 Docs: Not started

- [ ] `docs/SCALE.md`, `DATABASE.md`, reference docs.

### 8.6 Calibration of cost constants: Not started

- [ ] Needs the scale runs.

## Decisions and their outcomes

These were taken by a worker or by a reading of the plan. Each outcome is applied to the plan's text. Where the code does not yet match, the outcome says so.

1. **Band edges** for PDQ bands 0 to 3 (0-7, 8-15, 16-22, 23-31). **Outcome:** provisional; §5.0 sets them with the join. An earlier note derived them by pigeonhole; that was wrong, because `Band` is a distance class, not a hash slice.
2. **Gate waiters give up.** **Outcome (amended):** a stop set for the waiting thread cancels a gate wait, and the connection's `busy_timeout` (5 s) is the only other bound. A `Patience` deadline does not extend it. Code changed; `pg-catalog`'s tests pass.
3. **`P` pages per row.** **Outcome:** measured at 1 page per row. The pin is 2, a margin of 2 chosen for review. Test: `a_driving_row_writes_no_more_pages_than_the_pin`.
4. **`failed_retryable`.** **Outcome:** import failures whose retry is set. It is 0 today.
5. **Write-queue status shows `writes_left`.** **Outcome:** confirmed.
6. **`FolderCache`** stores each path in its own allocation, with an 8 MiB LRU cap. **Outcome:** confirmed and tested.
7. **`LayoutY` conversions are base-relative.** **Outcome:** confirmed and tested.
8. **`merge_reduce` requires an associative reduce.** **Outcome:** written into §1.6; a grouping test exists.
9. **Priority headroom** (pass 64 MiB, maintenance 256 MiB, interactive none). **Outcome:** written into §1.6.
10. **`files_pending_stamp` shifts `seq`.** **Outcome:** D8 says so. Done: the borders clock is reverted (§4.2), so a borders flip stamps `seq` as well.
11. **Rebuild carry of `analysis.borders_due`.** **Outcome:** kept; the plan moves the flag to `files` (§2.1), and the rebuild's Derive fills it.
12. **Cursor total rule.** **Outcome:** D6 says skipped rows lower the total. Done: the import, borders and placeholder feeds call `lower_total` for each page's skipped rows (§4.2). The earlier decision was wrong.
13. **NULL-volume rows under `VolumeSet::All`.** **Outcome:** done differently: a `CHECK` on `files` makes a row without a volume missing, so no NULL-volume row is ever pending, and the old statement and the cursor agree (§4.1).
14. **Upgrade Pass B.** **Outcome:** the plan has no second pass. A flag-2 row returns through the exit triggers and the bulk walk's second stream. Pass B stands in until the stream exists. Code pending (§2.5).
15. **Upgrade lease in `meta`.** **Outcome:** D16 says a kind in `scan_leases`. Done (§2.5): the lease is the `kind = 'upgrade'` row.
16. **Authorizer statement tags.** **Decided:** (a), a thread-local tag set around each allowed write, with the authorizer denying untagged writes. **Done** under `instrumented`: `pg_dbfile::write_tag`, `guard_writes`, and `execute_write` (which compiles each run, so the check covers every execution, and the app keeps its statement cache). The seven production sites are tagged. Checked: the instrumented driver's scan, deletion, touch and rescan exit 0 with no denials, and `pg-catalog`'s 550 tests pass in both configurations.

17. **Design review, 2026-12-02.** Each open design was attacked against the code, and the corrected design was written into its plan step. The outcomes that change a direction:
    - Hashes: `files.hashes_due` replaces `hashes_owed` (§2.1, §4.1).
    - Rebuild swap: a built token, not a file index (D23).
    - Census: a VFS shim, not a transaction wrapper (D31, §1.2).
    - WAL ceiling: a NOOP-read loop, not the hook's high-water (D18).
    - Outbox: durable `thumb_forget` (§3.5).
    - Removal: discard as a drive mode; `adopt_hidden_folders` goes (§3.4).
    - A write job for a missing file waits instead of being dropped (§4.3).
    - Kept-height eviction and unstamped missing members are kept as decisions (§4.5, §6.5).
    - Rotation is exempt from the 64 MiB test (§4.3).
    - The bulk walk's stream gets exit triggers, per-volume frontiers and termination by count (§4.1).

    **Outcome:** plan and ledger updated; no code changed.

Decided by the user: the Upgrade's pending count (§2.5) is option C. `CatalogCounts` keeps its meaning; the progress line and the driver's status show the due steps.

## Known gaps and follow-ups

- [x] The scan runs `pair_after_scan_stoppable` with the pass's stop check (§3.2).
- [x] The `files_unpaired(folder_id)` index (§3.2, Q-S2 (a)).
- [x] The `files_log` comment that said it is never pruned (§3.7).
- [ ] The `set_rating` test (§1.4), which needs the desktop app.
- [ ] The defects the 2026-12-02 review found, each listed under its step: the unenforced WAL ceiling and the two values of P (§1.4); the lost outbox (§3.5); a stopped pairing that still marks missing (§3.1); dead write jobs and lost rotations (§4.3); the quadratic keys step in the rebuild (§2.2); the unbounded `scans` history, `Walker.skipped` and the one-transaction discard (§3.1, §3.4); the heal walk over empty chunks (§4.4); one new volume walking every volume (§4.6).
- [x] `Control::lower_total` has its callers back for skipped rows (decision 12).
- [x] The thumbs changes merge's `bad` list spills through `pg-spill` (§4.6).

## Validation

The state at `fe136ad9`:

- [x] `just lint` exits 0. It covers `cargo fmt`, clippy `-D warnings` for the non-Qt workspace and the fuzz workspace, `cargo doc` with `-D warnings`, machete, lockfiles, the boundary checks, ruff, markdownlint, and the QML lint.
- [x] `just check-linux` exits 0 in the `pg-dev` container: lint, cargo-deny, both module-cycle checks, the workspace tests with `--features pg-driver/fault`, the Python tools tests (280), the eval decoders and the QML tests.

Since then (2026-12-02), in the tests that were run:

- [x] `pg-model`, `pg-platform`, `pg-spill`, `pg-thumbcache`, `pg-jobs` and `pg-wording` pass their library tests (run together on 2026-12-02, before the instrumented authorizer work).
- [x] `pg-catalog` passes 550 tests in the default configuration, and 550 with `--features instrumented`.
- [x] `pg-dbfile` passes its library tests with `--features instrumented` (23 tests).
- [x] `tools/boundaries.py` passes, including the `no_memory_temp` check.
- [x] The workspace compiles without the Qt crates, all targets.
- [x] The instrumented driver's scan, deletion, touch and rescan exit 0 on a 2,000-file library.
- [x] This round's test runs: `pg-catalog`'s lookup, schema, writers, pair, upgrade, roots, removal and lifecycle tests (142, 135, 98 and 47 in the groups run); `pg-scan` (76); `pg-thumbs` (25, with the new spill test).
- [x] `pg-library`'s library tests: 79 of 80 passed. `park_tests::a_stop_while_the_removal_waits_keeps_the_folder_parked` failed once and passed on two reruns: flaky, not explained.
- [ ] `just lint` and `check-linux` have not run since `fe136ad9`.
- [ ] The Qt crates (`pg-desktop`, `pg-gallery`, `qt_thread`) have not been built or linted.

Ignored tests, never run: `pg-platform` (`audio::tests::a_missing_client_configuration_is_reported`, `file::tests::a_gigabyte_copies_and_hashes_in_a_bounded_working_set`); `pg-catalog` (`browse::read::tests::real_names_sort_and_scope_as_the_reference`, `browse::read::tests::real_tree_is_built_as_before`, `rehearsal`); `pg-thumbcache` (`tests::open_returns_quickly_on_a_big_cache`); `pg-scan` (`tests::a_folder_of_100_000_files_is_streamed_and_recorded_whole`, `tests::a_stop_inside_a_relisted_listing_keeps_part_of_the_folder_and_marks_nothing_missing`); `pg-library` (`park_tests::hide_window_for_100k_files`, `park_tests::park_wait_under_an_import`); `pg-codec` (`decode::parallel_tests::compares_real_jpegs`); `pg-jobs` (`pipeline::feed_tests::a_slow_head_holds_a_window_and_the_workers_stay_busy`).

Flaky, not explained: `pg-driver --test headless` failed once in a full workspace run (its log was not kept), and passed in the later full runs and in two isolated runs.

Order for the Qt validation, once the Qt build is in: the Qt build itself, `just lint-qml`, the GUI run of the Upgrade progress line on a scratch catalog, and the plan's §8 commands with the Qt crates included.
