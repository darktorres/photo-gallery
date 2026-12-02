# Bounded-memory plan: task ledger

> Record: content as of commit `fe136ad9`, 2026-12-02.

<!-- markdownlint-disable MD060 -->
<!-- MD060 (aligned tables) is off for this file only: its step tables have cells of up to ~1,600 characters, and padding each table to them makes the source unreadable. -->

> Tracks every step of `docs/plans/BOUNDED_MEMORY_PLAN.md` (§4 Phases 1 to 8). Updated 2026-12-02 as the work is done.
> This ledger is a status record only. The plan stays the source of the design; the open questions and decisions are in
> the plan's §3, §5 and §7 and are not repeated here, except where a decision is waiting for the user.

## How to read the status

- **Built**: code written. **Not compiled and not tested yet.** Validation runs once, at the end (`just build && just lint && just test` and the rest of the plan's §8 commands).
- **Partial**: some of the step is built. The remaining items are named in the notes.
- **Not started**: no code yet.
- **Blocked**: a prerequisite is not built. The prerequisite is named.
- **Deferred**: the plan itself defers it (Q-N2 and similar), or the user has not asked for it yet.
- **Moot**: the plan says the goal is met another way, or the step no longer exists.

Everything is committed on the checked-out `main`, per the plan's process rules. Since `b8bcf079`: `3657f63f` (module cycles broken, `pg-sqlite` added), `b9f9da06` (borders clock, thumbs read-ahead), `fe136ad9` (Linux job passes). At `fe136ad9`, `just lint` and `just check-linux` pass. The Qt crates are not built yet.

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
| 1.4  | Write discipline                     | Built   | `transaction.rs` (FIFO gate, reentrant, 1 s yield); `batch.rs` (`WriteBatch`, WAL ceiling); `crates/sqlite` (`pg-sqlite`: `flush_cache`, `cache_writes`, `wal_frames`; moved from `platform` in `3657f63f`)                                                 | **Not done:** the `set_rating within 150 ms` test (needs the app). Gate waiters give up after the busy timeout (beyond the spec). `P = 40` pages per row is inferred; §3.8 must confirm. Whether `sqlite3_db_cacheflush` inside an open write transaction returns busy is **unverified**. `WriteBatch` has no production caller yet. |
| 1.5  | Keyset and subtree primitives        | Built   | `keyset.rs` (`KeySeek`); `subtree.rs` (`FolderPages`, `SkipMerge`, `paged`); `sql.rs` (`under_range!`)                                                                                                         | `SkipMerge` is now used by §3.3. Oracles `folders_under`, `folder_ids_under`, `skipped_folders` kept for tests. The walk-filter index (`(walk, path_key)`) is not added.                                                                                                                                                             |
| 1.6  | `pg-spill` and platform primitives   | Partial | `crates/spill` (`pg-spill`): ExtSort, SpillQueue/SpillStack, PagedFile, codec, ReorderSpill, ScratchRoot; `platform/file.rs` (`Staged`, `read_at`, `write_at`, `is_out_of_space`)                              | **Not done (belongs with §3.9):** USN platform (`usn.rs`, `token.rs`, `Journal`), `detachable()`, `mount_root`, `peak_private_bytes`, `probe_entry`, `first_call`, `access_projection`, `unpriv_selftest`, collation, `VolumeGuard`. Stale-temp sweep for `Staged` not done.                                                         |
| 1.7  | pg-model shared types                | Built   | `model/src/num.rs`, `grid.rs`, `ids.rs`, `path.rs` (`FolderCache`), `pdq.rs` (`PairKey`, `Band`)                                                                                                               | `ItemRef`, `GlobalRow`, `ListEpoch` have no serde. `desktop/src/shell.rs` still passes ids as `f64` (§7.9). Band edges (0-7, 8-15, 16-22, 23-31) are the worker's choice: **confirm**.                                                                                                                                               |
| 1.8  | pg-jobs pipeline and progress        | Built   | `jobs/src/pipeline.rs` (`Feed`, `run_feed`, `batched_feed`, `Ended`, `Order::Index`, `SpillCodec`); `control.rs` (`lower_total`, `raise_total`); `model/progress.rs` (five `PassPhase` variants); wording keys | `lane_model.rs` and the layer file were fixed. **Not added:** `PreparingCatalog`, `PreparingPhase`, `JournalInactive`, `JournalWrapped`, `JournalBaseWrapped`, the tier-1 phases. Pass crates still use the slice wrappers until §4.1 moves them.                                                                                    |
| 1.9  | Lease helper                         | Moot    | —                                                                                                                                                                                                              | Replaced by D16 (`lease.rs`).                                                                                                                                                                                                                                                                                                        |

## Phase 2: schema, rebuild, upgrade and startup

| Step | Title | Status | Built / where | Notes |
| --- | --- | --- | --- | --- |
| 2.1 | Baseline objects | Partial | `baseline.sql`: `files.borders_due` (moved from `analysis`), `files_identity`, `folders_path_key`, `files_present_order`, `files_borders_due`, `files_unpaired`, `folders.present` and triggers, `file_writes` parked columns and three partial indexes, `write_parked_roots`, `write_parked_folders`, `root_removals.cursor`, `hash_runs` and triggers, `counts` and triggers, `log_horizon` seed, status-crossing triggers | **Not done (need links, §1.3):** `links`, `links_present`, `links_order`, `folders.volume/file_ref/parent_id`. **Not done (need §3.9 / §5.0 / later steps):** `scans.kind`, `scans.usn_state`, `files.own_from/own_usn/content_gen`, the USN journal tables, `folder_journal`, `pdq_indexed`, `pdq_near`, PDQ tables, `view_epoch`, `thumb_epoch`, `upgrade_*`, `bulk_walk_*` seeds, `files_log` shape (kept as today's `(seq, file_id, kind)`). `folders_shown` not added (meaning undefined in the plan). |
| 2.2 | Catalog rebuild: chunked, resumable | Built (unverified) | `rebuild.rs` (state machine Start → Copy → Index → Verify → Derive → Finish → Swap; `<catalog>.rebuild` manifest via `Staged`; per-step transactions with `rebuild_progress`; resume by digest); `core.rs` (`prepare` resumes under the lock; `Catalog::open` returns `Rebuilding`); `platform/sqlite.rs` (`attach_uri`, `AttachMode`); `error.rs` (`Rebuilding`, `RebuildBlocked`, `KeptChanged`, `NoSpace`, `OutOfSpace`); `progress.rs` phases. **Not done:** salvage by key range (corrupt rows are dropped after one retry); the ordered FK merge (Verify uses paged probes); `view_epoch` (seed absent); a SQLITE_FULL test; the kill-and-resume child process; identity by size and mtime, not volume serial plus file index (std's file index is unstable). **Blocker for flat heaps:** `lifecycle.rs` `recompute_keys` still loads every folder into a Vec (needs the §2.5 paged form). Stale doc at `schema.rs:16` names `carry_rows`. |  |
| 2.3 | Post-freeze migration machinery | Deferred | — | Built when the first release makes `RELEASED` non-empty, or earlier if §7.17 is built. |
| 2.4 | Writers adapted to the new columns | Built | `writers.rs` (`AnalysisWriter`, `BordersWriter`), `work.rs`, `lifecycle.rs`, `fixture/state.rs` | `ScanWriter` and `mark_pending` reviewed in the same pass. Trigger coverage test extended. |
| 2.5 | Upgrade: version recomputes off the preparation | Built (unverified), fixes applied | `catalog/upgrade.rs` (Import A/B, Borders A/B, Taken, Pairing, Keys (paged, then `REINDEX files_mn`), Held, Thumbs; `begin_marks` O(1); `meta.upgrade_lease`); `query/exact.rs` (exact-read macros); gates in `cursors.rs`, `work.rs`, `lookup.rs`; `library/coordinator.rs` `upgrade-job`; `driver` waits. **Fixed, not yet validated:** (1) every gated caller reads through `skip_while_upgrading` (`catalog/error.rs`): import, hashes, borders, crop save and cut (the waiting files stay queued), and pairing (`import/pairs.rs`), so a wait is a skip, not a failure; the Upgrade thread wakes the lanes and the crop thread when a due run lands. (2) The Keys step runs before any lane or scan: `Lanes::start` runs `keys_first` (`library/coordinator.rs`) and the driver's `run` runs `run_keys` before its rescan. **Gap, decided as option C (the user's choice), built:** `Catalog::status` and `CatalogCounts` are unchanged, so `counts.pending` still counts only the stored 1s and under-reports while a step is due (the 2s of Pass A until Pass B lands). The Upgrade's phase now shows on the progress line while a step is due (`library/coordinator.rs`, `upgrade_ctl`, `PassPhase::Upgrade` with total 0, which `wording::pass_status` says by name only); the driver's status names the due steps (`Catalog::upgrade_steps_due`, an `upgrade` object with `steps`) and prints `pending` as null while one is due. **Unverified:** the GUI rendering of the line (not run here; the Qt crates are not built). **Not done:** counter-family recounts (no mark), shadow steps, bulk walk's second stream, concurrent-writes proptest, thumbs test. |  |
| 2.6 | Counters and status | Built | `counts.rs` (new); `counts` row and 14 triggers in `baseline.sql` (marked section); `lookup.rs` (`status` reads the row, `old_status` is the test oracle); `queue.rs` (`left_to_write`); `writeback` (`drain_queue` uses it); `work.rs` (`import_total`) | **Behaviour change to review:** `WriteStatus.queued` now shows `writes_left` (desktop shows it). `failed_retryable` is a new definition (import failures with `retry <> 0`, always 0 today). PDQ band and identity counters not built (their tables don't exist). `status()` still runs one `count(*)` over `present_pdq_pairs`. The `bulk` flag is present and unread. |
| 2.7 | Startup off the GUI thread | Not started | — | Desktop and QML work. Needs a Qt build, which is deferred to the end. |

## Phase 3: scanner and pairing

| Step | Title | Status | Built / where | Notes |
| --- | --- | --- | --- | --- |
| 3.1 | Walk | Built (unverified). **Done:** `scan/walk.rs`, `frames.rs` (spill past 16,384 frames; walk order kept), `order.rs` (`walk_key`, `SortedSink`), `seen.rs` (`temp.scan_ids`, `INSERT OR IGNORE` probe). **Gap:** pooled offers only for RAM frames, so a huge folder's spilled frames walk on the main thread (slower, not lost). **Not done:** the generic `visit_folder`/`Sink`/`Mode` split §3.9 needs; frame codec is scan's own, not `pg_spill::codec`; spilled record ~40 B, not the plan's 8–20 B. Verify `volumes.serial` is indexed (probe and `prior_states`). Original text: Identity set to a temp table (`temp.scan_ids`), the inline pass, validate and relist passes, frame spill, stop inside a listing. §3.9 depends on its `visit_folder` split. |  |  |
| 3.2 | Scan identity pairing | Partial | `pair.rs`: `pair_after_scan_stoppable` (stop flag, resume position in `temp.pair_cursor`), ambiguous set spills, `SkipCover`, `reference_pair` oracle | **Not wired:** `scan/src/lib.rs` still calls the non-stoppable `pair_after_scan`. Wiring needs a stop handle from `pg-jobs` `Control`, which only exposes `stop_requested()`. The outbox (§3.5) is not built. `unpaired_with_data` still reads the library's unpaired rows; the per-root index needs a `files_unpaired(folder_id)` index. |
| 3.3 | mark_missing | Built | `roots.rs`: paged sweep (`FolderPages` + `SkipMerge`), `sweep_ledger`, `write_marks`, `reference_mark_missing` oracle | The reparse gap is fixed: the skip slice is written to `temp.scan_skips` with a `failure` flag. The mapping was checked against `scan/src/lib.rs`. `WriteBatch` is not used here (the lease returns the crate's `Error`). |
| 3.4 | Root removal | Partial | `removal.rs`: paged `hide_pages` and `drive_one`, `root_removals.cursor`, range-bound `delete_empty_folders` | `discard_removal` and `adopt_hidden_folders` still build Vecs (user-driven). `finish_folders` still reads `scans` rows into RAM. The link part (delete links in pages) waits for §1.3. |
| 3.5 | Outbox | Built (unverified) | `pair.rs` (`spill_outbox` past `OUTBOX_SPILL` = 1000 ids into `temp.pair_outbox`; `Catalog::drain_pair_outbox(stop, forget)` drains in pages, deleting a page only after `forget`); `passes.rs` `after_pairing` forgets through `ThumbCache::forget_many`; `roots.rs` creates the table | Below the threshold, the Vec path is unchanged. The library has no stop source for pairing yet, so the drain's flag is never set. |
| 3.6 | `import --again` | Moot | — | The command line is gone. |
| 3.7 | Housekeeping (`prune_files_log`) | Built | `lifecycle.rs` (`prune_files_log`, `LOG_KEEP` 1M, `LOG_PRUNED_TO` 512k); `library/src/passes.rs` (called in the Scans pass's `Done` arm) | The `files_log` comment in `baseline.sql` still says "Never pruned" (two-anchor limit): fix. |
| 3.8 | Missing-writer allowlist and fan-out | Built (unverified) | `catalog/missing_writes.rs` (test-only source scan, 14 allowed sites, SET-clause match); fan-out pin `ROWS_PER_FLIP = 6` (measured in rows with `sqlite3_total_changes`, not pages: the plan says pages, so this is a deviation to confirm); follow-ups: `file_writes_next` dropped, `files_unpark_writes` trigger, `write_parked_roots_recheck` index | Allowlist covers test-code writes too (beyond the plan's list); migrating those tests to `raw::set_missing` would shrink it. `mark_unheld_missing` is one folder-wide UPDATE per extension, allowlisted as §2.5 debt. |
| 3.9 | Journal rescan (NTFS) | **Blocked** | — | Needs MFT plan step 1 (links, volume-relative paths, a folder row per directory). Also needs the USN platform (§1.6, not built). |

## Phase 4: work lists, write-back, thumbnails

| Step | Title | Status | Built / where | Notes |
| --- | --- | --- | --- | --- |
| 4.1 | Work-list cursors | Built (workspace tests pass at `fe136ad9`) | `catalog/cursors.rs` (keyset cursors for import, borders, placeholders, hashes); `keyset.rs` (row-value seek `row_page_statement`, NULL fallback to the OR form); pass crates `import`, `borders`, `thumbs` use `batched_feed`; `FolderCache` returns `Arc<[u8]>`; integration tests ported | Addressed: (a) row-value seek for the index walks, with a plan guard for each page (not reproduced: the OR form's quadratic cause is unconfirmed); (c) a skipped row never lowers the total (decision 12); (d) callers ported; (e) no `:memory:` pass test reaches a cursor. **Open:** hashes resume rebuilds the owed set after a stop (the 4,096 bound holds per fetch, not across starts); the borders gap (known gaps); the NULL-volume divergence (decision 13); no-op `lower_total(page.skipped)` calls remain in `import`, `borders` and `thumbs` (remove). The bulk-walk second stream stays a hook (§2.5). |
| 4.2 | Borders pass on the cursor | Built (workspace tests pass at `b9f9da06`) | `borders/src/lib.rs` (per-page `file_failures` probe via `Cursor::failures_among`; `batched_feed` flush on every end); `baseline.sql` `files_borders_stamp` trigger (appended); `schema.rs` trigger test; no-op `lower_total` calls removed from import, borders, thumbs. **Resolved in `b9f9da06`:** a `borders_due` flip moves `files.changed` and its own clock (`meta.borders_seq`, `files.borders_seq`), not `files.seq`, so the thumbnails' change clock is not moved by it, and the borders list snapshots its own clock. **Not re-checked:** whether the BORDERS_VERSION bump (`lifecycle.rs`) and the rebuild's flip (`rebuild.rs`) should use the borders clock too; they still bump `meta.seq` per file. Weak test: the stop test's invariant does not prove the final flush ran. | Waits for §4.1. The failure set becomes a per-page probe of `file_failures`. |
| 4.3 | Write-back queue | Built (workspace tests pass at `fe136ad9`) | `catalog/queue.rs` (`next_write`, 10 probes on `file_writes_ready`), `queue/park.rs` (parking), `writeback/prober.rs` (ticks, `PROBE_WAIT` 5 s), `writeback/file.rs` (streamed sniff, hash, copy) | **Schema follow-ups to decide:** (a) a `files AFTER UPDATE OF folder_id, missing` trigger to clear `parked_folder` (none exists; unpark is in Rust now); (b) drop `file_writes_next` (only the oracle uses it); (c) an index on `write_parked_roots(recheck_at)` (roots are few; left). **Not streamed:** rating read-back (`Meta::read` takes a slice), `pg_edit::rotate`, recovery turns. The 64 MiB bound holds for copy and hash only. The gigabyte test is `#[ignore]` and estimates the peak. |
| 4.4 | Thumbnail cache layout | Built (unverified) | `thumbcache/schema.rs`: `entries_height`, `entries_height_lru`, `height_totals`, `chunk_heights` (a table the plan does not list), heal meta keys; `CACHE_VERSION` stays 1; a layout change starts the cache over. **Open:** `chunk_heights` grows with max id / 65,536 per height on disk (a judgement call against the plan's size rule; RAM is bounded); the EXPLAIN test on the row-value eviction cursor may fail; a put that cannot fit no longer evicts the other heights (behaviour change). |  |
| 4.5 | Cache writer ops (evict, heal, inbox cap) | Built (workspace tests pass at `fe136ad9`) | `thumbcache/writer.rs` (K-way eviction over `entries_height_lru`, 1,024 victims per step, short-circuit on `height_totals`); `maintenance.rs` (heal in 65,536-id chunks, `TotalsFixed` only when totals were off); inbox cap 32 MiB on `PutOne`. The damage move-aside lost here is restored in §4.6 (heal records a `damaged` meta key, found at the next open). |  |
| 4.6 | Thumbnail rounds, paged | Built (unverified) | `thumbs/pending.rs` (rewritten: keyset walk per volume over `files_present_order` with no checkpoint; id-order merge with a checkpoint, `ExtSort` beyond one page); `catalog/work.rs` (`thumb_walk_page`, `thumb_failures_among`); `thumbcache` (`checkpoints.walk`, `meta.full_memo` for the cache-full memo). **Correction:** `pending_in`, `pending_for` and `ThumbCache::pending` were already removed in an earlier commit (`3ee33730`); nothing was deleted here. **Open:** the changes merge's `bad` Vec grows with malformed entries (bounded by bad rows, not the library, but it should spill); `thumb_candidates(None)` (66.8 s) is reached only when a checkpoint is ahead of the catalog; no plan guard on `entries_at`. |  |
| 4.7 | `thumbs::run` | Built (workspace tests pass at `fe136ad9`) | `thumbs/lib.rs` (`needed` is `Option`; every end writes failures and, when complete, the checkpoint); `thumbs/error.rs`; `thumbs/Cargo.toml` (`pg-spill`, so `Cargo.lock` changes) | The walk position is saved when a pass ends short, not per batch: a crash restarts the walk. A stopped pass keeps none of a read-ahead batch that arrives after its stop; its pages go into the resume point (`b9f9da06`). |
| 4.8 | `borders --csv` and `--import-review` | Moot | — | The command line is gone. |

## Phase 5: PDQ pairing at 1B

| Step | Title | Status | Notes |
| --- | --- | --- | --- |
| 5.0 | Design round (before build) | **Not started** | A design document, not code. It decides the on-disk store, the join's shape, the dense-cluster path, the id-set replacements, and the residuals R-PDQ. Needs the user's review. |
| 5.1–5.10 | Build of the tier-1 layout | Blocked on 5.0 | Renumbered by the design round. |

## Phase 6: the Duplicates filter and duplicate groups

| Step | Title | Status | Built / where | Notes |
| --- | --- | --- | --- | --- |
| 6.5 | Duplicates filter | Built | `query/src/lib.rs` (`hash_run!` replaces `present_analysis!`); `baseline.sql` status-crossing triggers | The PDQ part (`pdq_pairs` EXISTS) stays until §5.0. Stamps are a superset of flips (safe for deltas). Missing members at 0↔1 are not stamped (not O(1)). The test that asserts the probe text needs a run to confirm. `analysis_file_hash` and `analysis_pixel_hash` are not dropped yet. |
| 6.1–6.4, 6.6–6.8 | Duplicate groups | Deferred | — | Until `docs/plans/PLAN.md` M3 is planned (Q-N2, decided). |

## Phase 7: grid, browse, tree, Qt edge, edits

No Phase 7 step is started. Most depend on the MFT plan's links model, and the Qt parts need a Qt build (deferred to the end).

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

## Decisions waiting for the user

These were taken by a worker or by this session's reading of the plan. Each should be confirmed or changed.

1. **Band edges** for PDQ bands 0 to 3 (`model/pdq.rs`): 0-7, 8-15, 16-22, 23-31 (§1.7). The plan fixes only the count.
2. **Gate waiters give up** after the busy timeout, instead of waiting forever (§1.4, beyond the spec).
3. **`P = 40` pages per row** for the write batch bound (§1.4). Step 3.8 must confirm.
4. **`failed_retryable`** definition in `counts` (§2.6).
5. **Write-queue status** now shows `writes_left`, not the old count (§2.6).
6. **`FolderCache`** stores each path in its own allocation, not an arena (§1.7).
7. **`LayoutY` conversions** are base-relative (§1.7).
8. **`merge_reduce`** requires an associative `reduce` (§1.6).
9. **Priority headroom** for disk claims: pass 64 MiB, maintenance 256 MiB, interactive none (§1.6).
10. **`files_pending_stamp` shifts `seq`** by one per 0→nonzero transition (§2.1). Exact-`seq` test assertions not checked.
11. **Rebuild carry** of `analysis.borders_due` into `files.borders_due` (§2.1), added outside the brief.
12. **Cursor total rule** (§4.1, D6): a row skipped under `seq > S0` never lowers the total, since `seq` cannot tell a snapshot row from a row that became due mid-pass. `done` is therefore an upper-bound-safe count.
13. **NULL-volume rows under `VolumeSet::All`** (§4.1): the old `pending_import` lists a pending row with a NULL volume, and the cursor never does. Keep the old behaviour (add a NULL-volume walk) or accept the change.
14. **Upgrade Pass B** (§2.5): the plan's tri-state has no way back from 2 to 1 for the import queue. The worker added a Pass B that does it. Confirm it, or specify the plan's intended return path.
15. **Upgrade lease in `meta`** (§2.5, D16): the lease row lives in `meta.upgrade_lease` rather than `scan_leases`, because the scan code iterates every `scan_leases` row and a lease there would block scans. Move it when those queries can filter on the kind.

## Known gaps and follow-ups (not in a worker's brief)

- Wire the scan to `pair_after_scan_stoppable`, with a stop handle from `pg-jobs` `Control` (§3.2).
- The `Cargo.lock` gains the `pg-spill`, `blake3` (writeback) and `pg-spill` (jobs) entries on the next build.
- A stale-temp sweep for `Staged` files left by a crash (§1.6).
- `attach_uri` helper and its use by the rebuild (§1.2, §2.2).
- `files_unpaired(folder_id)` index, for the per-root unpaired count (§3.2, Q-S2 (a)).
- ~~The `file_writes_next` index drop and the `write_parked_roots` index (§4.3)~~: done in §3.8 follow-ups. The parked-job unpark trigger (`files_unpark_writes`) is also in. A job whose file goes missing while its folder is present is offered at once: confirm what the writer does with it.
- The `TRIGGER_TESTS` rows for the 14 `counts_*` triggers were missing, which failed the coverage test. Added in the end-of-pass fix (`schema.rs`).
- The `files_log` comment that says it is never pruned (§3.7).
- The `set_rating` test (§1.4), which needs the desktop app.
- ~~**Borders snapshot (§4.1 / D6)**~~: closed by `files_borders_stamp` (§4.2). Review its side effect on the thumbnail clock (see 4.2).
- ~~Remove the no-op `lower_total(page.skipped)` calls~~: done in §4.2. `Control::lower_total` has no callers now; remove it or keep it documented.
- `cargo fmt` now succeeds (exit 0) after the `pair.rs` brace fix. The build and tests still wait for validation.
- **First `cargo check` (2026-12-01): no errors.** Warnings to clear at the end: unused macro `pending_files` (`catalog/sql.rs`); unused imports `PlaceholderWork`, `VolumeSet` (`catalog/work.rs`); a `paused` initial value never read (`catalog/pair.rs`); dead `skipped_folders` and `failures_among` (oracles: gate under `cfg(test)` or remove); `LOG_KEEP` and `LOG_PRUNED_TO` unreachable `pub` (`catalog/lifecycle.rs`); `prober.rs` items `pub` in a private module (`writeback`, `-W unreachable-pub`); unused `mut` (`thumbs/placeholders.rs:118`, a file the borders worker is editing). Dead-code warnings for unwired new code are expected until its callers land.

## Validation at the end

Run once, after all the open steps are built. Order:

1. `cargo check` for the crates that changed (`pg-spill`, `pg-model`, `pg-jobs`, `pg-catalog`, `pg-writeback`, `pg-query`, `pg-scan`, `pg-library`, `pg-platform`), then `cargo test` for each. Fix forward.
2. `cargo fmt` (several long lines were noted) and `cargo clippy` (watch `too_many_arguments` on `in_batches`, `float_cmp` in `rank_from_qml`).
3. The repo's own gates: `just build && just lint && just test` (plan §8 Commands). Then the Qt build and `just lint-qml` once Phase 7 Qt work is in.
4. The plan's guards: `Plan` checks in the new tests, and `docs/perf/sql-plans.toml` once §8.2 exists.
5. Confirm each decision in the list above.

### 2026-12-01: validation pass (first pass over the whole set)

**Cargo check** (`cargo check --workspace --exclude pg-desktop --exclude pg-gallery --exclude qt_thread --all-targets`): exit 0 after the fixes below, and after `cargo fmt` (exit 0). Warnings left (about 14): unused macro `pending_files` (`catalog/sql.rs:114`); `paused` initial value never read (`catalog/pair.rs:249`); two undocumented fields (`catalog/upgrade.rs:158`); dead code, not yet wired or oracles to gate under `cfg(test)` or remove: `skipped_folders` (`catalog/types.rs:96`), `MarkChange`, `direction`, `stored_mark`, `write_mark`, `set_mark_i64`, `set_import_version`, `set_borders_version`, `set_thumbs_version`, `set_key_version` (`catalog/lifecycle.rs`).

**Fixed in this pass** (compile, then behaviour): `roots.rs` test import of `RulePath`; `writers.rs` partial move (`listed.clone()`); `thumbs/lib.rs` `needed` as `None` before the work is known; `pg-spill` re-exports `SpillStack` at the root; `scan` imports `pg_span::Counts` and `AssertUnwindSafe` path, and `gather` gets `INLINE_ENTRIES`; `library/runner.rs` test passes the catalog to `after_pairing`; `work.rs` imports of `VolumeSet`/`PlaceholderWork` gated under `cfg(test)`; `unused mut` removed (`pair.rs`, `subtree.rs`, `placeholders.rs`); `prober.rs` and `lifecycle.rs` unreachable `pub` items made `pub(crate)`; `dir.rs` ignored `ControlFlow` results made explicit.

Behaviour fixes (review these): `removal.rs` `delete_empty_folders` sets `PRAGMA defer_foreign_keys = ON`, so a merged folder (`mfolders`) can go before the folders that name it (the FK is checked at commit); `rebuild.rs` `data_error` treats `no such column` from the carry copy as a data error (an old layout's rows are not carried, and the file is kept whole); `fixture/plan.rs` `Plan::of` binds NULL to each `?` (the plan is made with parameters unbound, as its docs say; before, any parameterised plan errored).

Test expectations changed (the test was wrong against the code or the plan): `core.rs` `files_marked_are_imported_again_once` (a file that becomes due is stamped at a new change number, D8); `keyset.rs` single-key drain (select has the key column); `rebuild.rs` duplicate identity test drops `files_identity` first, and the orphan test turns FKs off for its insert, as the old-layout setup needs; `queue/park/tests.rs` parks need a root (`rooted_library`); `cursors.rs` the due-after-S0 test marks the file after the snapshot, and the stop-at-every-fetch test drains a fresh catalog per page size; `removal.rs` a batch is one folder's files (`[1]`); `thumbs/lib.rs` first-pass walks and a resumed walk report `needed = None` (plan 4.7), two assertions; `scan/lib.rs` the walk span's target is `pg_scan::walk`.

**Step statuses changed** (a test proves the step's claim wrong): 4.1, 4.2, 4.3, 4.5, 4.7 (see the table).

**Tests** (`cargo test -p <crate> --no-fail-fast`, default features, `#[ignore]` not run; pass / fail / ignored):

- pg-model 162 / 0 / 0; pg-spill 15 / 0 / 0; pg-platform 129 / 0 / 2; pg-dbfile 23 / 0 / 0; pg-jobs 112 / 0 / 1
- pg-catalog lib 542 / 6 / 2; `other_process` 4 / 0 / 0; `rehearsal` 0 / 0 / 1
- pg-thumbcache 59 / 3 / 1; pg-thumbs 23 / 1 / 0; pg-writeback 15 / 1 / 1; pg-scan 75 / 1 / 2
- pg-query 11 / 0 / 0; pg-crop 3 / 0 / 0; pg-edit 11 / 0 / 0; pg-codec 37 / 0 / 1
- pg-library 165 / 2 / 2 (all targets; the failures are in `stop_at_batch`, 2 / 2); pg-driver 24 / 0 / 0; pg-app 123 / 0 / 0
- pg-borders and pg-import: no tests (skipped)

**Failing tests not fixed** (cause as far as it was found):

1. `cursors::the_page_statements_are_index_seeks_with_no_sort`, `lifecycle::a_round_with_nothing_to_import_reads_one_index` (both targets), `work::the_import_list_of_a_volume_is_a_search_of_the_volume_index_with_no_sort`: the import list's plan is `files_present_order` (a full `SCAN` with no volume, or `SEARCH ... (volume=?)` with no range), not the partial index `files_to_import`. Without statistics the planner ties the two indexes. An empty round then scans every present file, which matters at 1B. Needs a decision: a query shape that makes the partial index the only candidate, or the plan guard's statistics.
2. `writers::borders_stamp_the_file_as_changed_and_not_its_thumbnails` (both targets): `files_borders_stamp` (`baseline.sql`) sets `files.seq`, which `thumb_sources` reads as the thumbnails' clock, so a borders write re-keys the thumbnails. The cursor's snapshot also needs `seq` past S0 for a borders row that becomes due. Two needs on one column; this is the ledger's known side effect (4.2).
3. `stop_at_batch`: `the_borders_pass_stops_after_its_batch_and_keeps_the_rest_due`, `the_hashes_pass_stops_after_its_batch_and_keeps_the_rest_owed`: with 501 files and `PASS_BATCH` 500, `complete` is `true`. The pipeline's read-ahead ran every item before the stop was seen at the batch boundary (`jobs/pipeline.rs`, `Ended::Exhausted`). Not confirmed by a trace.
4. `thumbcache`: `damage_found_by_the_check_is_moved_aside_at_the_next_open`, `damage_found_by_the_check_on_an_open_with_a_cap_is_moved_aside_at_the_next_open`, `a_truncated_cache_is_found_by_the_check_and_moved_aside_at_the_next_open`: the day's check never records `meta.damaged` within 10 s (`writer.rs` `heal_step`). Not diagnosed; no `heal_failed` diagnostic appears in the output.
5. `writeback::prober::a_hung_probe_does_not_stall_the_tick`: `in_flight()` is 0 at tick 30 though the probe never answered (`starts` = 1 passed). Not diagnosed.
6. `thumbs::a_stopped_pass_writes_no_checked_row_and_the_next_one_makes_the_rest`: `still_wanted` false ended the pass only after all 201 files (one batch of 201, expected 200). The batch size is set by the feed's page, not `BATCH`; not diagnosed.
7. `scan::a_version_bump_between_the_listing_and_the_batch_is_not_undone`: `status().pending` counts `pending = 1` only, and the stale files are `pending = 2` (the documented known gap, `lookup.rs:265`). **Decided: option C.** `CatalogCounts` keeps its meaning. The test now asserts a step is due after the walk, runs the Upgrade, and then asserts `pending == 2` (Pass B has landed). The driver's status names the due steps and prints `pending` as null while one is due. Checked by `cargo check` and the crate tests; the GUI line is not run.

**Call sites in pg-desktop / pg-gallery** (not compiled): a grep for `needed`, `LOG_KEEP`, `LOG_PRUNED_TO`, `SpillStack`, `ThumbStats`, `run_while`, `after_pairing`, `skipped_folders` and `mark_pending` found none. The `pg-spill` re-export is additive. The Qt crates are unchecked (see below).

**Not checked**: pg-desktop, pg-gallery, qt_thread (Qt, deferred). Ignored tests not run: `pg-platform` (`audio::tests::a_missing_client_configuration_is_reported`, `file::tests::a_gigabyte_copies_and_hashes_in_a_bounded_working_set`); `pg-catalog` (`browse::read::tests::real_names_sort_and_scope_as_the_reference`, `browse::read::tests::real_tree_is_built_as_before`, `rehearsal`); `pg-thumbcache` (`tests::open_returns_quickly_on_a_big_cache`); `pg-scan` (`tests::a_folder_of_100_000_files_is_streamed_and_recorded_whole`, `tests::a_stop_inside_a_relisted_listing_keeps_part_of_the_folder_and_marks_nothing_missing`); `pg-library` (`park_tests::hide_window_for_100k_files`, `park_tests::park_wait_under_an_import`); `pg-codec` (`decode::parallel_tests::compares_real_jpegs`); `pg-jobs` (`pipeline::feed_tests::a_slow_head_holds_a_window_and_the_workers_stay_busy`).

**Decisions** (not changed here): 10 (the `seq` shift) is the reason for the `core.rs` test change; 12 and 13 untouched; 14 and 15 untouched. Item 2 above needs decision 10's scope settled first.

### 2026-12-01: validation addendum (second pass, fixes to the failing list)

Each item of the failing list above, in order:

1. `thumbcache` (3 tests): **fixed.** The two damage tests cut the file at page 17, but the open reads `sqlite_schema`, whose pages run past page 16 (its rightmost child is page 19, the triggers' SQL). The open judged the file damaged and moved it aside before the check ran. They now damage the `entries` table's own pages (found from the pointer map). `a_truncated_cache…` is renamed `a_truncated_cache_is_found_at_the_open_and_moved_aside`: SQLite refuses a file shorter than its header's page count at its first read, so the open finds it damaged, as the `open` docs say (`thumbcache/src/lib.rs`). The old expectation was wrong, not the code.
2. `writeback` `a_hung_probe_does_not_stall_the_tick`: **fixed in the test.** The failure was the `starts == 1` check made before the probe's thread had run (a race), not `in_flight()` at tick 30. The prober already keeps a timed-out probe in flight until it answers, as the plan says (`writeback/src/prober.rs`).
3. `library` `stop_at_batch` (borders, hashes): **fixed.** A flush that returns false ends the writer, and the results after that batch are discarded. When the feed had already run out, the pass still ended `Exhausted`. `batched_feed` now ends such a pass `Stopped` when results were left unwritten (`jobs/src/pipeline.rs`).
4. `thumbs` `a_stopped_pass…`: **not fixed; needs a decision.** The stop reaches the feed through `shared.stop`, which stops at the next 4,096-row page, so all 201 files run. A batch-level stop (the flush returns `still_wanted()`) does honour `BATCH`, but it discards read-ahead results that the thumbs walk's key-based resume never sees: the 201st file dropped out of the listing (`listed 0`, expected 1). Tried and reverted. The fix needs resume accounting for discarded results (or a walk restart on a stop, which costs the checkpoint's purpose). Test expectation unchanged.
5. `catalog` import list (`the_page_statements…`, `a_round_with_nothing_to_import…` ×2, `the_import_list_of_a_volume…`): **fixed.** The import oracle and the import page name `files_to_import` (`INDEXED BY`; the WHERE matches the partial index). Measured while doing it: the row-value form `(expr, id) > (?, ?)` is not a range over the expression key `file_ref & 0xFFFFFFFFFFFF` (the planner searched the volume from its start on every page), so the index walks (import, borders, and the thumbs walk in `work.rs`) use the OR form (`KeySeek::next_page`), which is a range. The borders walk also names `files_borders_due`, since the planner had chosen `files_present_order` (`catalog/src/sql.rs`, `cursors.rs`, `work.rs`, `keyset.rs` docs).
6. `catalog` lib, other failures: **none to fix.** The only other failures are the two decisions below.

**Still failing, by decision:** `writers::borders_stamp_the_file_as_changed_and_not_its_thumbnails` (both targets; decision (a), the `seq` clock); `scan::a_version_bump…` (decision (b), the exact pending count; not re-run here).

**Tests (second pass):** pg-thumbcache 62 / 0 / 1 (`other_process` 2 / 0 / 0); pg-writeback 16 / 0 / 1; pg-thumbs 23 / 1 / 0 (item 4); pg-library `stop_at_batch` 4 / 0 / 0; pg-jobs 108 / 0 / 1 (`tuner_laws` 4 / 0 / 0); pg-catalog lib 546 / 2 / 2 (the two decisions). `cargo check --workspace --exclude pg-desktop --exclude pg-gallery --exclude qt_thread --all-targets`: exit 0 after `cargo fmt`. pg-desktop, pg-gallery and qt_thread are not built.

### 2026-12-01: clippy gate (non-Qt crates)

**Clippy** (`cargo clippy --workspace --exclude pg-desktop --exclude pg-gallery --all-targets --locked --keep-going --message-format=short -- -D warnings`): every crate passes except `pg-driver` (excluded from this pass). Left in `crates/driver/src/main.rs`: `:394` indexing may panic; `:400` items after a test module. No diagnostics in the other excluded files (`upgrade.rs`, `lookup.rs`, `work.rs`, `wording`, `library/src/coordinator.rs`, `scan/src/lib.rs`).

**Fixed** (33 reported, plus 5 in the crates they hid, `library`):

- disallowed method, 5: `temp_dir` to `pg_platform::dirs::temp_folder` (import `hashes.rs`, thumbs `pending.rs`, scan `frames.rs`), and the scan test's folder to `pg_testkit::run_folder`; `SystemTime::now` to `pg_platform::clock::unix_now_nanos` (thumbs `pending.rs`).
- disallowed type, 3: `HashMap` to `BTreeMap` (writeback `prober.rs`; `Target` derives `Ord`).
- slicing or indexing, 7: `get` and `get_mut` (`writeback/file.rs`, `lib.rs`, thumbs `pending.rs`); a read that reports more bytes than its buffer is an error, not a panic.
- test code not exempt, 11 unwraps: `prober.rs` tests were under `cfg(all(test, windows))`, which clippy does not count as test code; now `#[cfg(test)]` with `#[cfg(windows)]`.
- silent `as`, 1 (`no_reduce` to a turbofish); useless conversion, 1 (`u64::try_from(u64)`); `clone` for a slice, 1 (`slice::from_ref`); manual `is_multiple_of`, 2; very complex type, 1 (`Combine` alias in `scan/order.rs`); new empty collection, 1 (`clear()`, keeps the capacity up to `inline`); derefed type, 1; let-and-return in a test, 1.
- newly visible: `library/passes.rs` collapsible `if` (let chain); `library/tests/stop_at_batch.rs` 4 unwraps in two helpers, now `Result`.

**Tests** (`cargo test`, default features, `#[ignore]` not run; pass / fail / ignored): pg-thumbs 23 / 1 / 0 (the item 6 test above, unchanged; the other binaries have no tests); pg-writeback 16 / 0 / 1; pg-scan `--lib order` 3 / 0 / 0; pg-thumbcache 62 / 0 / 1 (lib) and 2 / 0 / 0.
