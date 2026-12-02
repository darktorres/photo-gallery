# Bounded-memory plan: task ledger

> Record: content as of commit `fe136ad9`, 2026-12-02.

<!-- markdownlint-disable MD060 -->
<!-- MD060 (aligned tables) is off for this file only: its step tables have cells of up to ~1,600 characters, and padding each table to them makes the source unreadable. -->

> Tracks every step of `docs/plans/BOUNDED_MEMORY_PLAN.md` (§4 Phases 1 to 8). Updated 2026-12-02 as the work is done.
> This ledger is a status record only. The plan stays the source of the design; the open questions and decisions are in
> the plan's §3, §5 and §7 and are not repeated here, except where a decision is waiting for the user.

## How to read the status

- **Built**: code written and in the tree. Where a status says "workspace tests pass", the test run at the named commit covers it. Nothing here covers the Qt crates, which are not built.
- **Partial**: some of the step is built. The remaining items are named in the notes.
- **Not started**: no code yet.
- **Blocked**: a prerequisite is not built. The prerequisite is named.
- **Deferred**: the plan itself defers it (Q-N2 and similar), or the user has not asked for it yet.
- **Moot**: the plan says the goal is met another way, or the step no longer exists.

Everything is committed on the checked-out `main`, per the plan's process rules. Commits since `b8bcf079`: `3657f63f` (module cycles broken, `pg-sqlite` added), `b9f9da06` (borders clock, thumbs read-ahead), `fe136ad9` (Linux job passes). The validation state is in the section "Validation" at the end.

## Prerequisites outside this plan

| Item                                                                                                             | Status                                      | Why it matters                                                                                                                                                                         |
| ---------------------------------------------------------------------------------------------------------------- | ------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `docs/plans/CATALOG_SIZE_PLAN.md` Phases 1 and 2                                                                 | Built (in the tree, per that plan's status) | Schema prerequisite (Q-N3). `volumes` and `mfolders` exist.                                                                                                                            |
| `docs/plans/NTFS_MFT_SCAN_PLAN.md` step 1 (the `links` table, volume-relative paths, a folder row per directory) | **Not started**                             | Blocks §3.9 (journal rescan), the links parts of §2.1, §3.4, §7.x (grid, tree, facets, name filter) and the links model in §1.3. Q-N3 orders it before this plan's Phase 2 links work. |
| Fork `libsqlite3-sys`: `SQLITE_TEMP_STORE=0` in `photo-gallery-defaults` (§1.1)                                  | **Not done, other repository**              | The per-connection `temp_store = FILE` is in `SETTINGS`, so catalog connections are covered. The compile-time default is still the fork's.                                             |
| FTS5 in the fork's build (§7.16)                                                                                 | **To check**                                | `SECURITY_HARDENING_FIXES.md` suggests dropping FTS5 from the fork's build. The names index needs it.                                                                                  |
| `docs/plans/BOUNDED_MEMORY_PLAN.md` §5.0 design round                                                            | **Not started**                             | Phase 5 (PDQ on disk) may not be built before it.                                                                                                                                      |

## Phase 1: shared foundations (no behaviour change)

| Step | Title                                | Status  | Built / where                                                                                                                                                                                                  | Notes                                                                                                                                                                                                                                                                                                                                |
| ---- | ------------------------------------ | ------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 1.1  | Temp storage on disk                 | Partial | `schema.rs` `SETTINGS` (`temp_store = FILE`, `journal_size_limit = 64 MiB`)                                                                                                                                    | Fork define (`SQLITE_TEMP_STORE=0`) not done (other repo). Lint `no_memory_temp` and the `ORDER BY` totality audit not done. Bench before/after not run.                                                                                                                                                                             |
| 1.2  | Connection setup, roles, hooks, URIs | Partial | `role.rs` (16 roles, fixed caches, `writes()`); `Catalog::open(path, rules, role)` at all 73 call sites                                                                                                        | Read-only roles open read-only. **Not done:** the authorizer and step counter under `instrumented`; `attach_uri` (needed by §2.2 rebuild); progress-handler composition. The WAL hook was skipped (§1.4 uses NOOP `pnLog`).                                                                                                          |
| 1.3  | Guard toolkit                        | Built   | `fixture/plan.rs`; `queue.rs` and two `ledger.rs` tests converted                                                                                                                                              | Other ad-hoc EQP tests (`browse/read/tests.rs`, `pair.rs`, `writers.rs`, `lifecycle.rs`) left. `with_billion_stats` uses `ANALYZE`, so no-stats guards must run first.                                                                                                                                                               |
| 1.4  | Write discipline                     | Built   | `transaction.rs` (FIFO gate, reentrant, 1 s yield); `batch.rs` (`WriteBatch`, WAL ceiling); `crates/sqlite` (`pg-sqlite`: `flush_cache`, `cache_writes`, `wal_frames`; moved from `platform` in `3657f63f`)      | **Not done:** the `set_rating within 150 ms` test (needs the app). Gate waiters give up after the busy timeout (beyond the spec). `P = 40` pages per row is inferred; §3.8 must confirm. Whether `sqlite3_db_cacheflush` inside an open write transaction returns busy is **unverified**. `WriteBatch` has no production caller yet. |
| 1.5  | Keyset and subtree primitives        | Built   | `keyset.rs` (`KeySeek`); `subtree.rs` (`FolderPages`, `SkipMerge`, `paged`); `sql.rs` (`under_range!`)                                                                                                         | `SkipMerge` is now used by §3.3. Oracles `folders_under`, `folder_ids_under`, `skipped_folders` kept for tests. The walk-filter index (`(walk, path_key)`) is not added.                                                                                                                                                             |
| 1.6  | `pg-spill` and platform primitives   | Partial | `crates/spill` (`pg-spill`, root forbids unsafe): ExtSort, SpillQueue/SpillStack, PagedFile, codec, ReorderSpill, ScratchRoot; `platform/file.rs` (`Staged`, `read_at`, `write_at`, `is_out_of_space`)            | **Not done (belongs with §3.9):** USN platform (`usn.rs`, `token.rs`, `Journal`), `detachable()`, `mount_root`, `peak_private_bytes`, `probe_entry`, `first_call`, `access_projection`, `unpriv_selftest`, collation, `VolumeGuard`. Stale-temp sweep for `Staged` not done.                                                         |
| 1.7  | pg-model shared types                | Built   | `model/src/num.rs`, `grid.rs`, `ids.rs`, `path.rs` (`FolderCache`), `pdq.rs` (`PairKey`, `Band`)                                                                                                               | `ItemRef`, `GlobalRow`, `ListEpoch` have no serde. `desktop/src/shell.rs` still passes ids as `f64` (§7.9). Band edges (0-7, 8-15, 16-22, 23-31) are the worker's choice: **confirm** (decision 1).                                                                                                                                  |
| 1.8  | pg-jobs pipeline and progress        | Built   | `jobs/src/pipeline.rs` (`Feed`, `run_feed`, `batched_feed`, `Ended`, `Order::Index`, `SpillCodec`); `control.rs` (`lower_total`, `raise_total`); `model/progress.rs` (five `PassPhase` variants); wording keys | `lane_model.rs` and the layer file were fixed. **Not added:** `PreparingCatalog`, `PreparingPhase`, `JournalInactive`, `JournalWrapped`, `JournalBaseWrapped`, the tier-1 phases. Pass crates still use the slice wrappers until §4.1 moves them.                                                                                    |
| 1.9  | Lease helper                         | Moot    | —                                                                                                                                                                                                              | Replaced by D16 (`lease.rs`).                                                                                                                                                                                                                                                                                                        |

## Phase 2: schema, rebuild, upgrade and startup

| Step | Title | Status | Built / where | Notes |
| --- | --- | --- | --- | --- |
| 2.1 | Baseline objects | Partial | `baseline.sql`: `files.borders_due` (moved from `analysis`), `files.borders_seq` (its own change number, `meta.borders_seq`, `b9f9da06`), `files_identity`, `folders_path_key`, `files_present_order`, `files_borders_due`, `files_unpaired`, `folders.present` and triggers, `file_writes` parked columns and three partial indexes, `write_parked_roots`, `write_parked_folders`, `root_removals.cursor`, `hash_runs` and triggers, `counts` and triggers, `log_horizon` seed, status-crossing triggers | **Not done (need links, §1.3):** `links`, `links_present`, `links_order`, `folders.volume/file_ref/parent_id`. **Not done (need §3.9 / §5.0 / later steps):** `scans.kind`, `scans.usn_state`, `files.own_from/own_usn/content_gen`, the USN journal tables, `folder_journal`, `pdq_indexed`, `pdq_near`, PDQ tables, `view_epoch`, `thumb_epoch`, `upgrade_*`, `bulk_walk_*` seeds, `files_log` shape (kept as today's `(seq, file_id, kind)`). `folders_shown` not added (meaning undefined in the plan). |
| 2.2 | Catalog rebuild: chunked, resumable | Built (workspace tests pass at `fe136ad9`) | `rebuild.rs` (state machine Start → Copy → Index → Verify → Derive → Finish → Swap; `<catalog>.rebuild` manifest via `Staged`; per-step transactions with `rebuild_progress`; resume by digest); `core.rs` (`prepare` resumes under the lock; `Catalog::open` returns `Rebuilding`); `pg-sqlite` (`attach_uri`, `AttachMode`); `error.rs` (`Rebuilding`, `RebuildBlocked`, `KeptChanged`, `NoSpace`, `OutOfSpace`); `progress.rs` phases. | **Not done:** salvage by key range (corrupt rows are dropped after one retry); the ordered FK merge (Verify uses paged probes); `view_epoch` (seed absent); a SQLITE_FULL test; the kill-and-resume child process; identity by size and mtime, not volume serial plus file index (std's file index is unstable). **Blocker for flat heaps:** `lifecycle.rs` `recompute_keys` still loads every folder into a Vec (needs the §2.5 paged form). Stale doc at `schema.rs:16` names `carry_rows`. |
| 2.3 | Post-freeze migration machinery | Deferred | — | Built when the first release makes `RELEASED` non-empty, or earlier if §7.17 is built. |
| 2.4 | Writers adapted to the new columns | Built | `writers.rs` (`AnalysisWriter`, `BordersWriter`), `work.rs`, `lifecycle.rs`, `fixture/state.rs` | `ScanWriter` and `mark_pending` reviewed in the same pass. Trigger coverage test extended (the 14 `counts_*` rows are in `TRIGGER_TESTS`). |
| 2.5 | Upgrade: version recomputes off the preparation | Built (workspace tests pass at `fe136ad9`; GUI not run) | `catalog/upgrade.rs` (Import A/B, Borders A/B, Taken, Pairing, Keys (paged, then `REINDEX files_mn`), Held, Thumbs; `begin_marks` O(1); `meta.upgrade_lease`); `query/exact.rs` (exact-read macros); gates in `cursors.rs`, `work.rs`, `lookup.rs`; `library/coordinator.rs` `upgrade-job`; `driver` waits. | Every gated caller reads through `skip_while_upgrading` (`catalog/error.rs`): import, hashes, borders, crop save and cut (the waiting files stay queued), and pairing (`import/pairs.rs`), so a wait is a skip, not a failure. The Keys step runs before any lane or scan (`Lanes::start` runs `keys_first`; the driver's `run` runs `run_keys` before its rescan). **Counts, decided as option C (the user's choice):** `Catalog::status` and `CatalogCounts` are unchanged, so `counts.pending` counts only the stored 1s and under-reports while a step is due. The Upgrade's phase shows on the progress line while a step is due (`library/coordinator.rs`, `upgrade_ctl`, `PassPhase::Upgrade` with total 0); the driver's status names the due steps (`Catalog::upgrade_steps_due`, an `upgrade` object with `steps`) and prints `pending` as null while one is due. **Not verified:** the GUI rendering of the progress line (the Qt crates are not built). **Not done:** counter-family recounts (no mark), shadow steps, bulk walk's second stream (Pass B stands in for it until it is built: decision 14), concurrent-writes proptest. |
| 2.6 | Counters and status | Built | `counts.rs` (new); `counts` row and 14 triggers in `baseline.sql` (marked section); `lookup.rs` (`status` reads the row, `old_status` is the test oracle); `queue.rs` (`left_to_write`); `writeback` (`drain_queue` uses it); `work.rs` (`import_total`) | **Behaviour change to review:** `WriteStatus.queued` now shows `writes_left` (desktop shows it). `failed_retryable` is a new definition (import failures with `retry <> 0`, always 0 today). PDQ band and identity counters not built (their tables don't exist). `status()` still runs one `count(*)` over `present_pdq_pairs`. The `bulk` flag is present and unread. |
| 2.7 | Startup off the GUI thread | Not started | — | Desktop and QML work. Needs a Qt build. |

## Phase 3: scanner and pairing

| Step | Title | Status | Built / where | Notes |
| --- | --- | --- | --- | --- |
| 3.1 | Walk | Built (workspace tests pass at `fe136ad9`) | `scan/walk.rs`, `frames.rs` (spill past 16,384 frames; walk order kept), `order.rs` (`walk_key`, `SortedSink`), `seen.rs` (`temp.scan_ids`, `INSERT OR IGNORE` probe); scan split into leaf modules (`error`, `listing`, `skip`, `pace`, `stats`, `job`, `pool`, `run`) in `3657f63f`. | **Gap:** pooled offers only for RAM frames, so a huge folder's spilled frames walk on the main thread (slower, not lost). **Not done:** the generic `visit_folder`/`Sink`/`Mode` split §3.9 needs; frame codec is scan's own, not `pg_spill::codec`; spilled record ~40 B, not the plan's 8–20 B. Verify `volumes.serial` is indexed (probe and `prior_states`). §3.9 depends on the `visit_folder` split. |
| 3.2 | Scan identity pairing | Partial | `pair.rs`: `pair_after_scan_stoppable` (stop flag, resume position in `temp.pair_cursor`), ambiguous set spills, `SkipCover`, `reference_pair` oracle | **Not wired:** `scan/src/lib.rs` still calls the non-stoppable `pair_after_scan`. Wiring needs a stop handle from `pg-jobs` `Control`, which only exposes `stop_requested()`. Plan §3.2 already says `in_batches` checks the pass's Control between pages; wiring is plan-exact work (code pending). The outbox (§3.5) is not built. `unpaired_with_data` still reads the library's unpaired rows; the per-root index needs a `files_unpaired(folder_id)` index. |
| 3.3 | mark_missing | Built | `roots.rs`: paged sweep (`FolderPages` + `SkipMerge`), `sweep_ledger`, `write_marks`, `reference_mark_missing` oracle | The reparse gap is fixed: the skip slice is written to `temp.scan_skips` with a `failure` flag. The mapping was checked against `scan/src/lib.rs`. `WriteBatch` is not used here (the lease returns the crate's `Error`). |
| 3.4 | Root removal | Partial | `removal.rs`: paged `hide_pages` and `drive_one`, `root_removals.cursor`, range-bound `delete_empty_folders` | `discard_removal` and `adopt_hidden_folders` still build Vecs (user-driven). `finish_folders` still reads `scans` rows into RAM. The link part (delete links in pages) waits for §1.3. |
| 3.5 | Outbox | Built (workspace tests pass at `fe136ad9`) | `pair.rs` (`spill_outbox` past `OUTBOX_SPILL` = 1000 ids into `temp.pair_outbox`; `Catalog::drain_pair_outbox(stop, forget)` drains in pages, deleting a page only after `forget`); `passes.rs` `after_pairing` forgets through `ThumbCache::forget_many`; `roots.rs` creates the table | Below the threshold, the Vec path is unchanged. The library has no stop source for pairing yet, so the drain's flag is never set. |
| 3.6 | `import --again` | Moot | — | The command line is gone. |
| 3.7 | Housekeeping (`prune_files_log`) | Built | `lifecycle.rs` (`prune_files_log`, `LOG_KEEP` 1M, `LOG_PRUNED_TO` 512k); `library/src/passes.rs` (called in the Scans pass's `Done` arm) | The `files_log` comment in `baseline.sql` still says "Never pruned" (two-anchor limit): fix. |
| 3.8 | Missing-writer allowlist and fan-out | Built (workspace tests pass at `fe136ad9`) | `catalog/missing_writes.rs` (test-only source scan, 14 allowed sites, SET-clause match); fan-out pin `ROWS_PER_FLIP = 6` (`c` counts rows, as plan §3.8 defines it: `Δsqlite3_total_changes`); the pin for P (pages per row) is not measured yet (decision 3); follow-ups done: `file_writes_next` dropped, `files_unpark_writes` trigger, `write_parked_roots_recheck` index | Allowlist covers test-code writes too (beyond the plan's list); migrating those tests to `raw::set_missing` would shrink it. `mark_unheld_missing` is one folder-wide UPDATE per extension, allowlisted as §2.5 debt. |
| 3.9 | Journal rescan (NTFS) | **Blocked** | — | Needs MFT plan step 1 (links, volume-relative paths, a folder row per directory). Also needs the USN platform (§1.6, not built). |

## Phase 4: work lists, write-back, thumbnails

| Step | Title | Status | Built / where | Notes |
| --- | --- | --- | --- | --- |
| 4.1 | Work-list cursors | Built (workspace tests pass at `fe136ad9`) | `catalog/cursors.rs` (keyset cursors for import, borders, placeholders, hashes); `keyset.rs` (`KeySeek::next_page`, OR form); pass crates `import`, `borders`, `thumbs` use `batched_feed`; `FolderCache` returns `Arc<[u8]>`; integration tests ported | **Measured:** the row-value form `(expr, id) > (?, ?)` is not a range over the expression key `file_ref & 0xFFFFFFFFFFFF`, so the planner searched the volume from its start on every page. The index walks (import, borders, thumbs in `work.rs`) use the OR form, which is a range. The import list names `files_to_import` (`INDEXED BY`); the borders walk names `files_borders_due`. **Open:** hashes resume rebuilds the owed set after a stop (the 4,096 bound holds per fetch, not across starts); the NULL-volume rule (decision 13: walk NULL-volume rows, as today; code pending); the bulk-walk second stream stays a hook (§2.5). |
| 4.2 | Borders pass on the cursor | Built (workspace tests pass at `b9f9da06`) | `borders/src/lib.rs` (per-page `file_failures` probe via `Cursor::failures_among`; `batched_feed` flush on every end); `baseline.sql` `files_borders_stamp` (appended section): a `borders_due` flip advances `files.changed` (`b9f9da06` added a separate `borders_seq`; decided to revert it, see below); `schema.rs` trigger test; no-op `lower_total` calls removed from import, borders, thumbs. | **Outcome (decision 10 and plan D6):** no separate borders clock. A borders flip stamps `changed` and `seq`, as the plan's snapshot needs, and the thumbnail merge sees the file as a candidate and decodes nothing. Code pending: revert the `borders_seq` column, its meta key, the trigger, and the cursor's clock, and change the borders test so it asserts the stamp rather than its absence. |
| 4.3 | Write-back queue | Built (workspace tests pass at `fe136ad9`) | `catalog/queue.rs` (`next_write`, 10 probes on `file_writes_ready`), `queue/park.rs` (parking), `writeback/prober.rs` (ticks, `PROBE_WAIT` 5 s), `writeback/file.rs` (streamed sniff, hash, copy); `files_unpark_writes` trigger clears `parked_folder`; `file_writes_next` dropped; `write_parked_roots_recheck` index added (§3.8) | **Not streamed:** rating read-back (`Meta::read` takes a slice), `pg_edit::rotate`, recovery turns. The 64 MiB bound holds for copy and hash only. The gigabyte test is `#[ignore]` and estimates the peak. A job whose file goes missing while its folder is present is offered at once: confirm what the writer does with it. |
| 4.4 | Thumbnail cache layout | Built (workspace tests pass at `fe136ad9`) | `thumbcache/schema.rs`: `entries_height`, `entries_height_lru`, `height_totals`, `chunk_heights` (a table the plan does not list), heal meta keys; `CACHE_VERSION` stays 1; a layout change starts the cache over. | **Open:** `chunk_heights` grows with max id / 65,536 per height on disk (a judgement call against the plan's size rule; RAM is bounded); a put that cannot fit no longer evicts the other heights (behaviour change). |
| 4.5 | Cache writer ops (evict, heal, inbox cap) | Built (workspace tests pass at `fe136ad9`) | `thumbcache/writer.rs` (K-way eviction over `entries_height_lru`, 1,024 victims per step, short-circuit on `height_totals`); `maintenance.rs` (heal in 65,536-id chunks, `TotalsFixed` only when totals were off); inbox cap 32 MiB on `PutOne`. The damage move-aside is covered by §4.6's `damaged` meta key and the damage tests. |  |
| 4.6 | Thumbnail rounds, paged | Built (workspace tests pass at `fe136ad9`) | `thumbs/pending.rs` (keyset walk per volume over `files_present_order` with no checkpoint; id-order merge with a checkpoint, `ExtSort` beyond one page); `catalog/work.rs` (`thumb_walk_page`, `thumb_failures_among`); `thumbcache` (`checkpoints.walk`, `meta.full_memo` for the cache-full memo); the pending tests' fixture uses the native path rules (`fe136ad9`). | **Open:** the changes merge's `bad` Vec must spill (plan §4.6 now says so; code pending); `thumb_candidates(None)` (66.8 s) is reached only when a checkpoint is ahead of the catalog; no plan guard on `entries_at`. |
| 4.7 | `thumbs::run` | Built (workspace tests pass at `fe136ad9`) | `thumbs/lib.rs` (`needed` is `Option`; every end writes failures and, when complete, the checkpoint); `thumbs/error.rs`; `thumbs/Cargo.toml` (`pg-spill`). The walk position is saved when a pass ends short, not per batch: a crash restarts the walk. A stopped pass keeps none of a read-ahead batch that arrives after its stop; its pages go into the resume point (`b9f9da06`). | |
| 4.8 | `borders --csv` and `--import-review` | Moot | — | The command line is gone. |

## Phase 5: PDQ pairing at 1B

| Step | Title | Status | Notes |
| --- | --- | --- | --- |
| 5.0 | Design round (before build) | **Not started** | A design document, not code. It decides the on-disk store, the join's shape, the dense-cluster path, the id-set replacements, and the residuals R-PDQ. Needs the user's review. |
| 5.1–5.10 | Build of the tier-1 layout | Blocked on 5.0 | Renumbered by the design round. |

## Phase 6: the Duplicates filter and duplicate groups

| Step | Title | Status | Built / where | Notes |
| --- | --- | --- | --- | --- |
| 6.5 | Duplicates filter | Built | `query/src/lib.rs` (`hash_run!` replaces `present_analysis!`); `baseline.sql` status-crossing triggers | The PDQ part (`pdq_pairs` EXISTS) stays until §5.0. Stamps are a superset of flips (safe for deltas). Missing members at 0↔1 are not stamped (not O(1)). `analysis_file_hash` and `analysis_pixel_hash` are not dropped yet. |
| 6.1–6.4, 6.6–6.8 | Duplicate groups | Deferred | — | Until `docs/plans/PLAN.md` M3 is planned (Q-N2, decided). |

## Phase 7: grid, browse, tree, Qt edge, edits

No Phase 7 step is started. Most depend on the MFT plan's links model, and the Qt parts need a Qt build.

| Step | Title | Status | Notes |
| --- | --- | --- | --- |
| 7.1 | Paged ChangeFeed (`files_log`, `view_epoch`) | Partial | `files_log` exists in today's shape. The cursor-paged feed, `view_epoch` seed and the behavioural column test are not built. |
| 7.2 | Facets as chunked steps | Not started | Contribution log. |
| 7.3 | Reader lanes with List coalescing | Not started | |
| 7.4 | `build_run` | Not started | Entries are links after §1.3. |
| 7.5 | `refresh_run` | Not started | |
| 7.6 | Directory (layout checkpoints) | Not started | Probe findings recorded in the plan; the design is not final. |
| 7.7 | Client grid | Not started | RefBook, checkpoints. |
| 7.8 | SlotWindow | Not started | Golden ListView table: `golden/listview_rules.json` is not in the repo. |
| 7.9 | Desktop Qt edge | Not started | Open: P7 (controller as sole writer), the move-from-none rule (recommended, not confirmed). |
| 7.10 | QML WindowView | Not started | Needs a Qt build. |
| 7.11 | Folder tree | Not started | `FOLDER_COUNTS` is 53.6 s cold; with `folders.present` it becomes a 559k-row read. The rewrite is not built. |
| 7.12 | Folder picker (non-Windows) | Not started | |
| 7.13 | Crops | Not started | |
| 7.14 | Live pages | Not started | The plan has no detail for this step. |
| 7.15 | Edit worker | Not started | `worker.rs` exists (the window-writes thread). |
| 7.16 | Name index (`names.sqlite`) | Not started | Needs FTS5 in the fork (see prerequisites). |
| 7.17 | Opt-in range indexes | Not started | Needs §2.3 Shadow. |

## Phase 8: verification harness, ledger, lints, docs

| Step | Title | Status | Notes |
| --- | --- | --- | --- |
| 8.1 | Generator (`crates/scale`, `synth`) | Not started | Synthesizes a catalog with trigger-maintained values checked against recounts. |
| 8.2 | Ledger (`just plans`) | Not started | The plan's own ledger (statement tags, fan-out, read-transaction census, allowlist). Distinct from this file. |
| 8.3 | Lints | Partial | Lints for `no_memory_temp` and `pending_now` are not written. Layer file updated for `spill` (`jobs` and `spill`). Module-graph cycles: 0 in every crate (`3657f63f`), and the allowlist is empty. |
| 8.4 | Assert scenarios | Not started | `huge-list`, `huge-keys`. |
| 8.5 | Docs | Not started | `docs/SCALE.md`, `DATABASE.md`, reference docs. |
| 8.6 | Calibration of cost constants | Not started | Needs the scale runs. |

## Decisions and their outcomes

These were taken by a worker or by a reading of the plan. Each outcome below is applied to the plan's text (2026-12-02). Where the code does not yet match the outcome, the outcome says "code pending".

1. **Band edges** for PDQ bands 0 to 3 (`model/pdq.rs`): 0-7, 8-15, 16-22, 23-31 (§1.7). The plan fixes only the count. **Outcome:** the four edges are provisional (0–7, 8–15, 16–22, 23–31), and §5.0 sets them with the join that uses them (plan §1.7). An earlier note here derived them by pigeonhole; that was wrong, because `Band` is a distance class, not a hash slice.
2. **Gate waiters give up** after the busy timeout, instead of waiting forever (§1.4, beyond the spec). **Outcome:** no give-up beyond the connection's `busy_timeout` (`SETTINGS`, 5 s), as plan §1.4 now says; the callers skip on busy. Code pending: the give-up in `transaction.rs` is still there.
3. **`P = 40` pages per row** for the write batch bound (§1.4). Step 3.8 must confirm. **Outcome:** P is measured, not inferred: the worst `CACHE_WRITE` delta per row on the synthetic catalog, with a stated margin, is the pin (plan §3.8). The 40 stays until then. Code pending: the measurement and the pin test.
4. **`failed_retryable`** definition in `counts` (§2.6). **Outcome:** import failures whose retry is set; the import total reads it (plan §2.6, §2.5). It is 0 today, so the rule gets a test once retries exist.
5. **Write-queue status** now shows `writes_left`, not the old count (§2.6). **Outcome:** confirmed; `writes_left` is the counts row's field and `drain_queue` reads it (plan §2.6).
6. **`FolderCache`** stores each path in its own allocation, not an arena (§1.7). **Outcome:** confirmed: each path in its own allocation, the folder cache an LRU capped at 8 MiB (plan §1.7). Code pending: test the cap.
7. **`LayoutY` conversions** are base-relative (§1.7). **Outcome:** confirmed. Code pending: the associativity test must cover the base-relative form (plan §1.7 requires exact associativity).
8. **`merge_reduce`** requires an associative `reduce` (§1.6). **Outcome:** a precondition, now written into plan §1.6. Code pending: a test of it.
9. **Priority headroom** for disk claims: pass 64 MiB, maintenance 256 MiB, interactive none (§1.6). **Outcome:** written into plan §1.6 as the numbers the ScratchRoot uses. Code matches.
10. **`files_pending_stamp` shifts `seq`** by one per 0→nonzero transition (§2.1). Borders flips no longer shift `seq` (`b9f9da06`). Exact-`seq` test assertions not checked everywhere. **Outcome:** D8 says exactly this, so it stands. Code pending: check the exact-`seq` assertions. Borders flips now also stamp `seq` (see 4.2).
11. **Rebuild carry** of `analysis.borders_due` into `files.borders_due` (§2.1), added outside the brief. **Outcome:** kept. The plan moves the flag to `files` (§2.1), and the rebuild's Derive step fills it (§2.2).
12. **Cursor total rule** (§4.1, D6): a row skipped under `seq > S0` never lowers the total, since `seq` cannot tell a snapshot row from a row that became due mid-pass. `done` is therefore an upper-bound-safe count. **Outcome (the ledger's earlier decision was wrong):** D6 says skipped rows lower the total, so `lower_total` keeps `done == total`. Code pending: restore the `lower_total` calls for skipped rows and the callers removed in 4.2.
13. **NULL-volume rows under `VolumeSet::All`** (§4.1): the old `pending_import` lists a pending row with a NULL volume, and the cursor never does. Keep the old behaviour (add a NULL-volume walk) or accept the change. **Outcome:** keep the old behaviour, as plan §4.1 now says: rows with a NULL volume are walked under `VolumeSet::All`, and today's statement is the oracle. `files.volume` is nullable (`baseline.sql`). Code pending: the NULL-volume walk.
14. **Upgrade Pass B** (§2.5): the plan's tri-state has no way back from 2 to 1 for the import queue. The worker added a Pass B that does it. Confirm it, or specify the plan's intended return path. **Outcome:** the plan has no second pass. A flag-2 row returns to 1 through the exit triggers (§2.1: a key change or a missing flip) and through the bulk walk's second stream (§4.1), which is the only return for a row stale by version alone. Pass B stands in for that stream until the stream is built, and is retired then. Code pending: build the second stream. Dropping Pass B first would strand version-stale rows.
15. **Upgrade lease in `meta`** (§2.5, D16): the lease row lives in `meta.upgrade_lease` rather than `scan_leases`, because the scan code iterates every `scan_leases` row and a lease there would block scans. Move it when those queries can filter on the kind. **Outcome:** D16 says a lease kind goes in `scan_leases` with the same rules, so the lease moves there, and the scan's queries filter on kind. Code pending: the move.

Decided by the user: the Upgrade's pending count (§2.5) is option C. `CatalogCounts` keeps its meaning; the progress line and the driver's status show the due steps.

## Known gaps and follow-ups

- Wire the scan to `pair_after_scan_stoppable`, with a stop handle from `pg-jobs` `Control` (§3.2).
- A stale-temp sweep for `Staged` files left by a crash (§1.6).
- `attach_uri` helper and its use by the rebuild (§1.2, §2.2).
- `files_unpaired(folder_id)` index, for the per-root unpaired count (§3.2, Q-S2 (a)).
- The `files_log` comment that says it is never pruned (§3.7).
- The `set_rating` test (§1.4), which needs the desktop app.
- `Control::lower_total` needs its callers back for skipped rows (decision 12, plan D6). Removing them was wrong; code pending.
- **Thumbs changes merge** (`thumbs/pending.rs` `bad` Vec, §4.6): spill it through `pg-spill` (plan §4.6 now says so; code pending).

## Validation

The state at `fe136ad9`:

- **`just lint`** exits 0. It covers `cargo fmt`, clippy `-D warnings` for the non-Qt workspace and the fuzz workspace, `cargo doc` with `-D warnings`, machete, lockfiles, the boundary checks, ruff, markdownlint, and the QML lint (2,200 bindings compiled, no warnings).
- **`just check-linux`** exits 0 in the `pg-dev` container. It runs lint, cargo-deny, both module-cycle checks (the text scan and the compiler's module graph) with zero cycles in every crate, the workspace tests with `--features pg-driver/fault` (`--no-fail-fast`), the Python tools tests (280 tests), the eval decoders, and the QML tests.
- **Not built or linted:** `pg-desktop`, `pg-gallery` and `qt_thread` (Qt, deferred). `pg-desktop` and `pg-gallery` are excluded from the non-Qt gates on purpose.
- **Not verified:** the GUI rendering of the Upgrade progress line (2.5).
- **Flaky, not explained:** `pg-driver --test headless` failed once in a full workspace run (its log was not kept), and passed in the later full runs and in two isolated runs. No cause found.
- **Ignored tests, never run:** `pg-platform` (`audio::tests::a_missing_client_configuration_is_reported`, `file::tests::a_gigabyte_copies_and_hashes_in_a_bounded_working_set`); `pg-catalog` (`browse::read::tests::real_names_sort_and_scope_as_the_reference`, `browse::read::tests::real_tree_is_built_as_before`, `rehearsal`); `pg-thumbcache` (`tests::open_returns_quickly_on_a_big_cache`); `pg-scan` (`tests::a_folder_of_100_000_files_is_streamed_and_recorded_whole`, `tests::a_stop_inside_a_relisted_listing_keeps_part_of_the_folder_and_marks_nothing_missing`); `pg-library` (`park_tests::hide_window_for_100k_files`, `park_tests::park_wait_under_an_import`); `pg-codec` (`decode::parallel_tests::compares_real_jpegs`); `pg-jobs` (`pipeline::feed_tests::a_slow_head_holds_a_window_and_the_workers_stay_busy`).

Order for the Qt validation, once the Qt build is in: the Qt build itself, `just lint-qml`, the GUI run of the Upgrade progress line on a scratch catalog, and the plan's §8 commands with the Qt crates included.
