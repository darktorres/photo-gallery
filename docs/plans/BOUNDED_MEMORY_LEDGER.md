# Bounded-memory plan: task ledger

> Record: content as of commit `fe136ad9` plus the changes committed after it (`5b97f85e` is the latest). Updated 2026-12-02.

<!-- markdownlint-disable MD060 -->
<!-- MD060 (aligned tables) is off for this file only: the step tables it used to hold had cells of up to ~1,600 characters. The steps are checklists now, so this may be removed. -->

> Tracks every step of `docs/plans/BOUNDED_MEMORY_PLAN.md` (§4 Phases 1 to 8). Each step is split into sub-tasks: `[x]` is done, `[ ]` is not done.
> This ledger is a status record only. The plan stays the source of the design; the open questions and decisions are in the plan's §3, §5 and §7 and are not repeated here, except where a decision is waiting for the user.

## How to read the status

- **Done** (`[x]`): the code is in the tree, and a test or run named in the item covers it. "Tests pass" means the named crate's tests passed at the stated point.
- **Not done** (`[ ]`): the item is missing, or it is written but not yet run. The item says which.
- Each step has a status line: **Built** (its code is in, with items still open), **Partial**, **Not started**, **Blocked** (a prerequisite is named), **Deferred** (the plan defers it), **Moot** (the plan has dropped it).
- Nothing here covers the Qt crates (`pg-desktop`, `pg-gallery`, `qt_thread`): they have not been built.

Commits since `b8bcf079`: `3657f63f` (module cycles, `pg-sqlite`), `b9f9da06` (borders clock, thumbs read-ahead), `fe136ad9` (Linux job passes), `a51a1878` (plan and ledger decisions), `4ea4b7c3` (ledger), `2108497f` (ledger rewrite), `5b97f85e` (Phase 1: gate, sweep, progress phases, lint). Work after `5b97f85e` (the instrumented authorizer, the write tags, the per-run compile of the tagged writes, the WAL high-water) is not committed yet.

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
- [ ] Bench at the plan's scale (1 billion files). The first-scan cost there is unknown.
- [ ] `just lint` and `check-linux` with the new pin.
- [ ] Open: the walk in `work.rs` (decision 13). Its pending-import oracle is now total, but the cursor's NULL-volume walk is not built.

### 1.2 Connection setup, roles, hooks, URIs: Built, with items open

- [x] `role.rs`: 16 roles with fixed caches and `writes()`; `Catalog::open(path, rules, role)` at all call sites.
- [x] `attach_uri` (`pg_platform::sqlite`), used by the rebuild, with its absent-path test.
- [x] One composed progress handler (`pg_dbfile::install_progress`) on every connection. Under `instrumented` it also counts its calls (`progress_calls`).
- [x] WAL hook: each commit records its log size as its file's high-water (`pg_dbfile::wal_high_water`, keyed by path, since connections to one file share its WAL). A test checks it.
- [x] Authorizer under `instrumented` (`pg_dbfile::guard_writes`, installed by the catalog's three production open sites, not in test builds). It denies an `UPDATE` of `files.missing` outside a tagged scope and counts the allowed writes per tag.
- [x] Write tags on the seven production write sites (`scan.displace`, `scan.changed`, `roots.mark_missing`, `removal.hide`, `upgrade.held`, `pair.identity`). Their statements compile on every run in the instrumented build (`pg_dbfile::execute_write`); the app keeps its statement cache. The driver's scan, deletion, touch and rescan run clean under it.
- [x] Tests: `pg-dbfile` 23 pass with and without the feature, including the per-run authorizer test. `pg-catalog` 550 pass in both configurations.
- [ ] The read-transaction spans (D31), which the census of §8.2 reads.
- [ ] `WriteBatch` reads the WAL high-water. Its ceiling still uses the no-op `pnLog` checkpoint.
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
- [x] `WriteBatch` and its WAL ceiling (`batch.rs`).
- [x] `P` pinned at 2 pages per row. It was measured at 1 page per row (9 pages over 64 flips; 12 with parked writes), with a margin of 2 that is a choice for review (decision 3). Test: `a_driving_row_writes_no_more_pages_than_the_pin`.
- [ ] The `set_rating within 150 ms` test during a batch. It needs the desktop app.
- [ ] Whether `sqlite3_db_cacheflush` inside an open write transaction returns busy. Unverified.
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
- [ ] The producer: the app's catalog open does not report to the progress channel yet. `PassPhase::Rebuild` has no producer either. This belongs with §2.7.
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
- [ ] Meta seeds `view_epoch`, `thumb_epoch`, `upgrade_<step>`, `bulk_walk_*`. `upgrade_lease` exists.
- [ ] `files_log` shape is kept as `(seq, file_id, kind)`. The plan's shape is not built.
- [ ] `folders_shown` is not added (its meaning is undefined in the plan).

### 2.2 Catalog rebuild: Built, with items open

- [x] State machine Start → Copy → Index → Verify → Derive → Finish → Swap, with a manifest written by `Staged`, per-step transactions with `rebuild_progress`, and resume by digest.
- [x] The copy attaches the kept file read-only through `attach_uri`.
- [x] Errors `Rebuilding`, `RebuildBlocked`, `KeptChanged`, `NoSpace`, `OutOfSpace`; the preparation progress phases.
- [ ] Salvage by key range. Corrupt rows are dropped after one retry.
- [ ] The ordered FK merge. Verify uses paged probes.
- [ ] The `view_epoch` seed.
- [ ] A `SQLITE_FULL` test, and the kill-and-resume child-process test.
- [ ] Identity by size and mtime, not volume serial plus file index. The plan wants the index; std's file index is unstable.
- [ ] `lifecycle.rs` `recompute_keys` still loads every folder into a Vec. It needs the §2.5 paged form. It blocks flat heaps.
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
- [ ] The bulk walk's second stream, which returns flag-2 rows. Pass B stands in for it (decision 14).
- [ ] Remove Pass B once the stream exists.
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

## Phase 3: scanner and pairing

### 3.1 Walk: Built (tests pass at `fe136ad9`)

- [x] `scan/walk.rs`, `frames.rs` (spills past 16,384 frames, walk order kept), `order.rs`, `seen.rs` (`INSERT OR IGNORE` probe).
- [x] The scan is split into leaf modules: `error`, `listing`, `skip`, `pace`, `stats`, `job`, `pool`, `run` (`3657f63f`).
- [ ] Pooled offers only for RAM frames. A huge folder's spilled frames walk on the main thread (slower, not lost).
- [ ] The generic `visit_folder`/`Sink`/`Mode` split. §3.9 needs it.
- [ ] The frame codec is scan's own, not `pg_spill::codec`.
- [ ] A spilled record is about 40 bytes, not the plan's 8–20.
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
- [ ] `discard_removal` and `adopt_hidden_folders` still build Vecs. They are user-driven.
- [ ] `finish_folders` still reads `scans` rows into RAM.
- [ ] Deleting links in pages waits for §1.3 and the links model.

### 3.5 Outbox: Built (tests pass at `fe136ad9`)

- [x] `spill_outbox` past `OUTBOX_SPILL` (1000 ids) into `temp.pair_outbox`; `drain_pair_outbox(stop, forget)` drains in pages.
- [x] `after_pairing` forgets through `ThumbCache::forget_many`.
- [ ] The library has no stop source for the pairing drain yet, so its flag is never set.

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
- [ ] Hashes resume rebuilds the owed set after a stop. The 4,096 bound holds per fetch, not across starts.
- [x] NULL-volume rows cannot be pending: the `CHECK` on `files` makes a row without a volume missing (decision 13). No separate walk is needed.
- [ ] The bulk walk's second stream (decision 14). Stays a hook until §2.5 builds it.

### 4.2 Borders pass on the cursor: Built, with a pending revert

- [x] The borders pass runs on the cursor, with a per-page `file_failures` probe (`Cursor::failures_among`) and a flush at every end.
- [x] `files_borders_stamp` trigger and its schema test.
- [x] The no-op `lower_total` calls are removed from import, borders and thumbs (this was wrong: see decision 12).
- [ ] Revert the separate borders clock: `files.borders_seq`, `meta.borders_seq`, the trigger's `borders_seq` write, and the cursor's clock (decision 10). A borders flip stamps `changed` and `seq`.
- [x] The borders trigger test asserts the stamp: a flip to due stamps `changed` and `seq`, and nothing else moves.
- [ ] Restore `lower_total` for skipped rows (decision 12, D6).

### 4.3 Write-back queue: Built (tests pass at `fe136ad9`)

- [x] `next_write` with 10 probes on `file_writes_ready`; parking (`queue/park.rs`); the prober (`writeback/prober.rs`); the streamed sniff, hash and copy (`writeback/file.rs`).
- [x] The unpark trigger clears `parked_folder`; `file_writes_next` is dropped; the recheck index exists.
- [ ] Not streamed: rating read-back (`Meta::read` takes a slice), `pg_edit::rotate`, recovery turns. The 64 MiB bound holds for copy and hash only.
- [ ] The gigabyte test is `#[ignore]` and only estimates the peak.
- [ ] Confirm what the writer does with a job whose file goes missing while its folder is present.

### 4.4 Thumbnail cache layout: Built (tests pass at `fe136ad9`)

- [x] Tables `entries_height`, `entries_height_lru`, `height_totals`, `chunk_heights`; heal meta keys; `CACHE_VERSION` stays 1.
- [ ] `chunk_heights` grows with the max id, 65,536 per height, on disk. A judgement call against the plan's size rule.
- [ ] A put that cannot fit no longer evicts the other heights. That is a behaviour change; review it.

### 4.5 Cache writer ops (evict, heal, inbox cap): Built (tests pass at `fe136ad9`)

- [x] K-way eviction over `entries_height_lru` (1,024 victims per step, short-circuit on `height_totals`).
- [x] Heal in 65,536-id chunks; `TotalsFixed` only when totals were off.
- [x] Inbox cap of 32 MiB on `PutOne`. The damage move-aside is covered by §4.6's `damaged` meta key.

### 4.6 Thumbnail rounds, paged: Built (tests pass at `fe136ad9`)

- [x] Keyset walk per volume over `files_present_order`, with no checkpoint; id-order merge with a checkpoint, and `ExtSort` beyond one page.
- [x] `thumb_walk_page`, `thumb_failures_among`, `checkpoints.walk`, `meta.full_memo`.
- [x] The pending tests' fixture uses the native path rules (`fe136ad9`).
- [x] The changes merge's `bad` list spills through `pg-spill` beyond a page (plan §4.6). Test: `the_malformed_entries_beyond_a_page_are_spilled_and_come_back_in_order`.
- [ ] `thumb_candidates(None)` (66.8 s) is reached only when a checkpoint is ahead of the catalog. Guard it.
- [ ] A plan guard on `entries_at`.

### 4.7 `thumbs::run`: Built (tests pass at `fe136ad9`)

- [x] `needed` is an `Option`; every end writes failures and, when complete, the checkpoint.
- [x] A stopped pass keeps none of a read-ahead batch that arrives after its stop, and its pages go into the resume point (`b9f9da06`).
- [ ] The walk position is saved when a pass ends short, not per batch. A crash restarts the walk.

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
- [ ] Missing members at 0↔1 are not stamped (not O(1)).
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
- [ ] The read-transaction census.
- [ ] The missing-writer allowlist (3.8).
- [ ] Open findings.

### 8.3 Lints: Partial

- [x] `no_memory_temp` in `tools/boundaries.py` (passes).
- [x] The layer file is updated for `spill`.
- [x] Module-graph cycles: 0 in every crate (`3657f63f`); the allowlist is empty.
- [ ] `pending_now` and `taken_now` usage lint.
- [ ] The Qt-edge lint, the autoindex, FK-index, no-upsert-on-analysis and no-REPLACE lints (2.1).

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

Decided by the user: the Upgrade's pending count (§2.5) is option C. `CatalogCounts` keeps its meaning; the progress line and the driver's status show the due steps.

## Known gaps and follow-ups

- [x] The scan runs `pair_after_scan_stoppable` with the pass's stop check (§3.2).
- [x] The `files_unpaired(folder_id)` index (§3.2, Q-S2 (a)).
- [x] The `files_log` comment that said it is never pruned (§3.7).
- [ ] The `set_rating` test (§1.4), which needs the desktop app.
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
