# Bounded-memory catalog at 1B files: plan

> Record: content as of commit `4f6db808`, 2026-12-07.
> Later edits: 2d4cdcc0 (2026-12-08; rows 2.2.11, 2.2.12), e052e396 (2026-12-08; rows 1.6.11, 3.1.2, 3.1.4, 3.1.4a, 3.1.6) and 856bea70 (2026-12-10; rows 1.4.6, 3.1.4b, 3.1.4c). Since the record, 42 commits have moved most line citations; the citations were corrected to HEAD where the 2026-12-18 review checked them.

This plan makes every library-wide pass, the grid and the Qt edge run in RAM that does not grow with the library. Results
stay identical (pairs, grid order, filters, counts) except where a deviation is stated. It covers SQLite and the schema,
the scanner and pairing, the work lists, write-back, thumbnails, borders, PDQ pairing, the Duplicates filter, the grid,
the folder tree and the Qt edge, and the verification harness.

## Status

The table is the status record for this plan. Each row is one step of §4, or a prerequisite outside this plan. Each state was checked against the code at this file's record commit: every symbol and file in Evidence was found there, and every open item that names a symbol or table was checked for its absence. Behaviour claims in Next were not re-run; where one was not re-checked, the row says so. A test or run in Evidence is dated and is not re-run here.

The states are **Built** (the code is in, and a test or run named in Evidence covers it), **Not started**, **Blocked** (Next names the prerequisite), **Deferred** (the plan defers it) and **Moot** (the plan has dropped it). A partly built step has no state of its own: it is split into subrows, one per task (IDs such as 1.4.3), and each subrow is **Built** or **Not built**. Decision ids are this plan's D-numbers (§1.3).

**Partly built.** Built: the `links` table and its writers (`baseline.sql:391`), the paged `mark_missing` sweep (3.3), the paged root removal (3.4, in part), the stoppable pairing (3.2), the counters and their triggers (2.6), the rebuild state machine (2.2) and the Upgrade's batches (2.5). Not built: the journal pass (3.9), the USN platform (1.6), the MFT reader and Phase 5 (PDQ). Most of Phase 7 is not built. The USN platform's privileged read is withdrawn (decided 2026-12-07).

| ID | Task | State | Evidence | Next |
|---|---|---|---|---|
| **Prerequisites outside this plan** | | | | |
| **Pre-1. `CATALOG_SIZE_PLAN` phases 1 and 2** | | | | |
| Pre-1.1 | Phases 1 and 2 built, with the gates passed on a scratch copy | Built | `docs/plans/CATALOG_SIZE_PLAN.md`, status of 2026-11-26 | — |
| Pre-1.2 | Verification step 6: benchmarks | Not built | — | — |
| Pre-1.3 | Verification step 7: the Linux pass with the named checks (reference keys, case-variant names, multi-volume pairing, upcase tests) | Not built | `check-linux` ran the workspace tests, not these | — |
| Pre-1.4 | Verification step 8: docs | Not built | — | — |
| **Pre-2. `NTFS_MFT_SCAN_PLAN` step 1, the links model** | | | | |
| Pre-2.1 | `links` table, with its indexes and triggers | Built | `baseline.sql:391`; `links_mn`, `links_fm`, `links_name`, `links_file` (:487–498; the link triggers' current form is migration v4, `crates/catalog/src/migrations/v4_link_triggers_unsorted.sql`) | — |
| Pre-2.2 | `folders` with `volume`, `parent_id` and `present` | Built | `baseline.sql:314–329`; `folders.present` triggers (:858–870) | — |
| Pre-2.3 | `directories` with the file reference | Built | `baseline.sql:336–341` (`file_ref` at :339) | — |
| Pre-2.4 | `links_present`, for the tree and the removal pages | Not built | the present-link index is `links_fm` (`baseline.sql:490`) | Build (MFT step 1) |
| Pre-2.5 | `links_order`, the grid's name order | Not built | `links_mn` (`baseline.sql:487`) serves the order today | Build (MFT step 1) |
| Pre-2.6 | `folders.file_ref` | Not built | the file reference is on `directories` (`baseline.sql:339`), not on `folders` | Decide: the design's column, or `directories` |
| **Pre-2.7 Offline mark in the grid and the viewer (MFT 1.12)** | | | | |
| Pre-2.7.1 | The mark in the grid and the viewer | Built | `VolumeOfflineMark.qml`, used by `GridCell.qml` and `Hud.qml` | — |
| Pre-2.7.2 | The open items of `docs/plans/VOLUME_OFFLINE_PLAN.md` step 11 | Not built | rows 11.10 to 11.12 of that step | — |
| Pre-2.8 | Screenshot check (MFT 1.13) | Not built | `VOLUME_OFFLINE_PLAN.md` step 11 | Approved 2026-12-07 for a windowed run (`VOLUME_OFFLINE_PLAN.md` row 11.11); not yet run |
| **Pre-3. Fork of `libsqlite3-sys`: `SQLITE_TEMP_STORE=0`** | | | | |
| Pre-3.1 | The rusqlite pin at fork commit `5fc63db` (rusqlite 0.44; `6f5c6da` before ed8d8ac1, 2026-12-12) | Built | `Cargo.toml:175`; ed8d8ac1 (2026-12-12) moved the pin to a commit on the fork's default branch | — |
| Pre-3.2 | The define in the fork's `photo-gallery-defaults` | Built | recorded (D2 names `6f5c6da`); the fork is not in this repo, so not checked here | — |
| Pre-3.3 | `just lint` and `check-linux` pass with this pin | Not built | recorded in commit messages for this pin: `just lint` at 34d9a4b5 (2026-12-15) and the Linux checks at 4d05bf28 (2026-12-17); not re-run here | Run them when asked |
| **Pre-4. FTS5 off in the feature build** | | | | |
| Pre-4.1 | FTS5 off in the feature build | Built | `docs/plans/SECURITY_HARDENING_FIXES.md` §5 | — |
| Pre-4.2 | FTS5 on for the names index (7.16) | Not built | — | Through `LIBSQLITE3_FLAGS` or a feature, when 7.16 starts |
| **Phase 1. Shared foundations (no behaviour change)** | | | | |
| **1.1 Temp storage on disk** | | | | |
| 1.1.1 | `temp_store = FILE` and `journal_size_limit` 64 MiB | Built | `schema.rs:175–179`; bench of 2026-12-02 on scratch: first scan 0.58 s on file temp against 0.49 s in memory, rescan within noise | — |
| 1.1.2 | The `no_memory_temp` boundary check | Built | `tools/boundaries.py:450` (recorded passing) | — |
| 1.1.3 | NULL-volume rows closed by the `CHECK` | Built | `baseline.sql:380` | — |
| 1.1.4 | `ORDER BY` fixes: the pending-import oracles end in `f.id` | Built | `work.rs` | — |
| 1.1.5 | D21: SQLite temp files under `<catalog>.scratch/sqlite`, through the scratch ledger | Built 2026-12-18 (`cargo test -p pg-catalog`: 718 passed, 0 failed, 3 ignored, 2026-12-18; see the D21 note) | Was: no code set a temp directory (`git grep temp_directory` is empty); `platform/src/sqlite.rs:31-43` is only a room check. 2026-12-18: still wanted, since `temp_store = FILE` settles RAM use, not the volume | Built: `Catalog::open_for` and `prepare` claim `Owner::Sqlite` (`open.rs`, `claim_temp`), and every catalog connection they and `Reader`/cursors open takes the folder (`schema.rs`, `set_temp_directory`). Not reached: the scan's walk readers (`roots.rs`, `FolderRowReader::open`), the rebuild's own connection on the building file (`rebuild.rs`), and thumbcache's reader |
| **1.2 Connection setup, roles, hooks, URIs** | | | | |
| 1.2.1 | Roles, and `Catalog::open(path, rules, role)` | Built | `role.rs` (roles; `writes()` at :91); `open.rs`; suites 2026-12-02: `pg-dbfile` 23, `pg-catalog` 550 in both configurations (not re-run) | — |
| 1.2.2 | `attach_uri` | Built | `platform/src/sqlite.rs:97`, used at `rebuild.rs:1620`; suites 2026-12-02: `pg-dbfile` 23, `pg-catalog` 550 in both configurations (not re-run) | — |
| 1.2.3 | One progress handler, its calls counted under `instrumented` | Built | `dbfile/src/progress.rs:43`; `progress_calls` (:184); suites 2026-12-02: `pg-dbfile` 23, `pg-catalog` 550 in both configurations (not re-run) | — |
| 1.2.4 | `wal_high_water` | Built | `dbfile/src/progress.rs:122`; suites 2026-12-02: `pg-dbfile` 23, `pg-catalog` 550 in both configurations (not re-run) | — |
| 1.2.5 | `guard_writes` at the three production opens | Built | `open.rs:118, 281, 362`; suites 2026-12-02: `pg-dbfile` 23, `pg-catalog` 550 in both configurations (not re-run) | — |
| 1.2.6 | Eight production write tags | Built | `scan.displace` (`writers.rs:873`), `scan.changed` (`writers.rs:440`), `scan.moved` (`writers.rs:460`), `scan.unsettle` (`writers.rs:299`), `roots.mark_missing` (`roots.rs:785`), `removal.hide` (`removal.rs:219`), `upgrade.held` (`upgrade.rs:567`), `pair.identity` (`pair.rs:1106`); suites 2026-12-02: `pg-dbfile` 23, `pg-catalog` 550 in both configurations (not re-run) | — |
| 1.2.7 | Each statement compiled per run by `execute_write` | Built | `dbfile/src/write_tag.rs`; suites 2026-12-02: `pg-dbfile` 23, `pg-catalog` 550 in both configurations (not re-run) | — |
| 1.2.8 | The read census (D31: a VFS shim with `read_tag`) | Not built | no `read_tag` exists | — |
| 1.2.9 | The WAL hook keys by the database it names, not by the main file's open path | Not built | the hook keys by the main file's open path (`conn.path()`, `crates/dbfile/src/progress.rs:100` and `:156–157`; checked at HEAD 2026-12-18) | Build |
| 1.2.10 | The `instrumented` authorizer runs in the verification harness | Not built | the driver's manual instrumented run exited 0 | Phase 8 |
| **1.3 Guard toolkit** | | | | |
| 1.3.1 | The guard toolkit in `fixture/plan.rs`: `Plan::of`, `steps_of`, `assert_streaming`, `assert_temps`, `assert_bounded`, `assert_write_fanout`, `with_billion_stats` | Built | `fixture/plan.rs` | — |
| 1.3.2 | No ad-hoc `EXPLAIN` in `browse/read/tests.rs`, `pair.rs` or `lifecycle.rs` | Built | absent from those three files; `query/src/lib.rs` and the `examples/` probes keep their own `EXPLAIN` on purpose (a catalog dependency would be a layering cycle) | — |
| 1.3.3 | The guards without statistics run before `with_billion_stats` (`ANALYZE`) | Not built | they do not yet run before it | — |
| **1.4 Write discipline** | | | | |
| 1.4.1 | FIFO write gate, reentrant, with a 1 s yield | Built | `transaction.rs` (ticket gate) | — |
| 1.4.2 | Gate waits end on a stop for their thread or the busy timeout; `Patience` does not extend them | Built | `transaction.rs:47` (`Patience`); `pg-catalog` 549, then 550, tests recorded 2026-12-02 (not re-run) | — |
| 1.4.3 | `WriteBatch` | Built | `batch.rs:54`; its one production caller is the Upgrade (`upgrade.rs:192`) | — |
| 1.4.4 | P pinned at 2 pages per row, measured at 1 | Built | `missing_writes.rs:110`; test `a_driving_row_writes_no_more_pages_than_the_pin` (`missing_writes.rs:116`) | — |
| 1.4.5 | Flush-busy behaviour answered from the vendored SQLite 3.54.1 source | Built | recorded in §1.4 | — |
| 1.4.6 | WAL ceiling enforced | Not built | `hold_wal_under_ceiling` (`batch.rs:209`) runs one PASSIVE and one RESTART, drops the RESTART's busy result, sleeps and begins anyway; since 2026-12-09 it sleeps only after a busy RESTART (the span's `paused`). The E: import (`FAST_FIRST_IMPORT_PLAN.md` M6): 8 ceiling waits, 7.3 s. The ceiling reads the log's whole frame count, which a PASSIVE from another connection never lowers (only a writer's restart, which open readers block), so another checkpointer would not remove a wait | D18's stoppable loop: wait for the backfill, retry RESTART, `Busy{until}` past a deadline |
| 1.4.7 | `pg_sqlite::wal_frames` returns `(pnLog, pnCkpt)` | Not built | `wal_frames` (`crates/sqlite/src/lib.rs:41`, called at `batch.rs:215`) drops `pnCkpt` | The loop needs `pnCkpt` |
| 1.4.8 | One source for P | Not built | `PAGES_PER_ROW = 40` (`batch.rs:34`) and `P_PIN = 2` (`missing_writes.rs:110`) | Pick one; the bound gains K |
| 1.4.9 | `WriteBatch::new` refuses a non-WAL main database and a writable attached rollback-mode one | Not built | `WriteBatch::new` (`batch.rs:79`) | — |
| 1.4.10 | A busy from the flush means "commit now" | Not built | today `count()?` drops the open batch | — |
| 1.4.11 | Test on a WAL file with a 5 s reader | Not built | — | — |
| 1.4.12 | Test: `set_rating` within 150 ms during a batch | Not built | — | Needs the desktop app |
| 1.5 | Keyset and subtree primitives | Built | `keyset.rs` (`KeySeek` :57, `next_page` :211); `subtree.rs` (`FolderPages` :47, `SkipMerge` :199, `paged` :359); `under_range!` (`sql.rs:61`); `SkipMerge` is read by the mark-missing sweep (`roots.rs:697`, in `sweep_unseen`) and the failures sweep (`roots.rs:815`, in `sweep_ledger`) | — |
| **1.6 `pg-spill` and platform primitives** | | | | |
| 1.6.1 | `pg-spill` ExtSort with `merge_reduce`, whose reduce must be associative | Built | `extsort.rs:89`; grouping tests at :382 and :417 | — |
| 1.6.2 | `pg-spill` SpillQueue, SpillStack, PagedFile, codec, ReorderSpill and ScratchRoot; `forbid(unsafe_code)` at the root | Built | `spill.rs:120, 34`; `paged.rs:15`; `reorder.rs:28`; `scratch.rs:67`; `lib.rs:8` | — |
| 1.6.3 | `platform/src/file.rs`: `Staged`, `read_at`, `write_at`, `is_out_of_space` | Built | `file.rs:245, 628, 653, 683` | — |
| 1.6.4 | Stale-temp sweep on open; a file another handle holds is kept (Windows) | Built | `sweep_staged` (`platform/src/file.rs:609`), run on open (`open.rs:244`); test `the_sweep_removes_a_crashed_temporary_and_keeps_a_held_one` (`platform/src/file.rs:1352`) | — |
| 1.6.5 | Upcase table and `PathRules::name_key` (the built part of collation) | Built | `model/src/upcase.rs:12–19`; `model/src/rules.rs:287` | — |
| 1.6.6 | Headroom figures for the §1.6 claims: pass 64 MiB, maintenance 256 MiB, interactive none | Built | §1.6 (plan text) | — |
| 1.6.7 | USN platform (`usn.rs`, `token.rs`, `Journal`) | Not built | not in `crates/` | MFT build step 2; belongs with §3.9 |
| 1.6.8 | `detachable()`, `mount_root`, `peak_private_bytes`, `probe_entry`, `access_projection`, `unpriv_selftest`, `VolumeGuard` | Not built | none in `crates/` | With the USN platform (1.6.7) |
| 1.6.9 | `collate`, `collation_key`, `is_table_independent`, `collation_ok` | Not built | none in `crates/` | Retired (decided 2026-12-07); not to be built |
| 1.6.10 | `first_call` | Not built | no definition in `crates/` | Check against the plan's version |
| 1.6.11 | Codec's caller-defined flag bits, one extra varint field, and a block closed at a frame count | Built 2026-12-08 | `pg_spill::codec`: five caller flag bits (`CALLER_FLAGS`), the extra field (zigzag delta against the previous frame), an aux value (8 bytes when present), `BlockEncoder::with_max_frames` and `close`; the worst frame is 43 + 2·units bytes; tests `a_block_closes_at_its_frame_count_and_when_closed`, `a_flag_past_the_callers_bits_is_refused`, the round-trip proptest with the new fields | — |
| **1.7 `pg-model` shared types** | | | | |
| 1.7.1 | `ItemRef`, `GlobalRow` and `ListEpoch` derive serde | Built | `model/src/grid.rs:91–127` | — |
| 1.7.2 | `FolderCache` with its 8 MiB LRU | Built | `path.rs:134`; its test at `path.rs:328` | — |
| 1.7.3 | `LayoutY` with base-relative conversions | Built | `num.rs:205`; `layout_sums_associate_exactly` (`num.rs:307`) | — |
| 1.7.4 | Ids reach the Qt edge without `f64` | Not built | `desktop/src/shell.rs` still passes ids as `f64` | §7.9 |
| 1.7.5 | Band edges 0–7, 8–15, 16–22 and 23–31 are set by §5.0 | Not built | provisional until §5.0 sets them | §5.0 |
| **1.8 `pg-jobs` pipeline and progress** | | | | |
| 1.8.1 | Pipeline: Feed, run_feed, batched_feed, Ended, Order::Index, SpillCodec; Control lower_total and raise_total | Built | `jobs/src/pipeline.rs`; `jobs/src/control.rs:767, 773` | — |
| 1.8.2 | `PassPhase::PreparingCatalog` and `PassPhase::PreparingPhase { phase }`, with their span and lane arms | Built | `model/src/progress.rs:114, 116` | — |
| 1.8.3 | `PreparePhase` moved to `pg-model::progress` | Built | `model/src/progress.rs:34` | — |
| 1.8.4 | One wording key per preparation phase | Built | `msg-prepare-*`, `msg-preparing-catalog` (`wording/locales/en/text.ftl`) | — |
| 1.8.5 | Producer: a root `Control` the caller owns, passed into `App::open`, with an adapter for `PrepareProgress`; `Control::set_total` | Not built | `Control::set_total` is not in the code | §2.7 |
| 1.8.6 | Drop `PassPhase::Rebuild` | Not built | still in `jobs/src/control.rs:250`, `desktop-library/src/lane_model.rs:70`, `wording/src/lib.rs:319` | — |
| 1.8.7 | Journal notices `JournalInactive`, `JournalWrapped`, `JournalBaseWrapped` | Not built | none in the code | §3.9 produces them |
| 1.8.8 | Tier-1 phases | Not built | — | §5.0 |
| 1.8.9 | Pass crates move off the slice wrappers | Not built | — | §4.1 |
| 1.9 | Lease helper | Moot | Replaced by D16: the lease is a `kind` column on `scan_leases` (`baseline.sql:218`); a new lease kind reuses `crates/catalog/src/lease.rs` | — |
| **Phase 2. Schema, rebuild, upgrade and startup** | | | | |
| **2.1 Baseline objects** | | | | |
| 2.1.1 | `files.borders_due` moved from `analysis`, with `files_borders_due` | Built | `baseline.sql:378, 509` | — |
| 2.1.2 | `files_identity`, `folders_path_key`, `files_present_order`, `folders.present` and its triggers | Built | `baseline.sql:441, 444, 506`; triggers :858–870 | — |
| 2.1.3 | `file_writes` parked columns and partial indexes; `write_parked_roots` (keyed by `folder_id`); `write_parked_folders` | Built | `baseline.sql:467, 469, 267` | — |
| 2.1.4 | `root_removals.cursor` | Built | `baseline.sql:245` | — |
| 2.1.5 | `hash_runs` and its triggers | Built | `baseline.sql:421, 892–1004` | — |
| 2.1.6 | `counts` with its 14 triggers; `log_horizon`; the status-crossing triggers | Built | `baseline.sql:1018, 1039–1175, 1185, 1212, 1220` | — |
| 2.1.7 | `files_unpark_writes` trigger | Built | `baseline.sql:1250` | — |
| 2.1.8 | `files_borders_stamp` with the `bulk` condition; the borders clock reverted (no `borders_seq`) | Built | `baseline.sql:1232, 1282`; no `borders_seq` in `crates/catalog` | — |
| 2.1.9 | `scan_leases.kind`; the upgrade's lease is its row; scan readers read `kind = 'scan'` only | Built | `baseline.sql:212–219` | — |
| 2.1.10 | `CHECK (volume IS NOT NULL OR missing = 1)` on `files` | Built | `baseline.sql:380` | — |
| 2.1.11 | `files.content_gen` | Built | `baseline.sql:375` | — |
| 2.1.12 | `files_log` link-keyed as `(seq, link_id, kind)` | Built | `baseline.sql:410` | — |
| 2.1.13 | `files_log` in the plan's `(seq, id, what)` shape | Not built | the code has `(seq, link_id, kind)` | Decide whether the shape changes |
| 2.1.14 | `thumb_epoch` meta seed | Built | `baseline.sql:1301` | — |
| 2.1.15 | `view_epoch` and `built_token` meta seeds | Not built | not seeded | `view_epoch` with 7.1; `built_token` with 2.2 |
| 2.1.16 | `links_present` and `links_order` | Not built | not in the index list (`baseline.sql:487–498`) | See Pre-2.4 and Pre-2.5 |
| 2.1.17 | `folders.file_ref` | Not built | the file reference is on `directories` (`baseline.sql:339`) | See Pre-2.6 |
| 2.1.18 | `files_unpaired` keyed on `folder_id` | Not built | the index is `files_unpaired ON files(id) WHERE unpaired = 1` (`baseline.sql:514`), read by `unpaired_with_data` (`pair.rs:522`) | The plan's `folder_id` key (§2.1, §3.2) |
| 2.1.19 | `scans.kind`, `scans.usn_state`, `scans.root_key` | Not built | `scans` has `id`, `folder_id`, `started`, `finished` (`baseline.sql:13–18`) | `usn_state` with §3.9; `root_key` with 2.1.27 |
| 2.1.20 | `files.own_from`, `files.own_usn` | Not built | not in `files` (`baseline.sql:356–381`) | §3.9 |
| 2.1.21 | USN journal tables and `folder_journal` | Not built | — | §3.9 |
| 2.1.22 | `pdq_indexed`, `pdq_near` and the PDQ tables | Not built | — | §5.0 |
| 2.1.23 | `bulk_walks(kind, volume, gen, ref, id)`; the `bulk_walk_*` keys go | Not built | `bulk_walks` is not in the schema | §4.1 |
| 2.1.24 | `files.hashes_due` with `files_hashes_due`, its triggers and a `counts` column, replacing `hashes_owed` | Not built | `hashes_owed` is still there (`baseline.sql:225`) | §4.1 |
| 2.1.25 | `links.name_key` (computed in Rust; 2026-12-18: names live on `links`, so the stored key goes there) with its index, replacing the `path_name_key(name)` expression index | Not built | the expression index is `links_mn` (`baseline.sql:487`); the design text says `files_mn` | Decide where the name key lives (see 2.5) |
| 2.1.26 | Exit triggers for flag 2 (import on `volume, file_ref, missing`; borders also on `pending`); `counts.stale` and `counts.borders_stale` | Not built | — | §2.1 design; needed by 2.5 |
| 2.1.27 | `root_removals.discard`; `scans.root_key` with its index; `finish_scan` deleting the root's earlier scans | Not built | — | §2.1, §3.4 |
| 2.1.28 | `thumb_forget`, the durable outbox | Not built | — | §2.1, §3.5 |
| 2.1.29 | `files_unpark_writes` widened to every change of the file, with `attempts = 0` | Not built | the trigger is `AFTER UPDATE OF missing` (`baseline.sql:1250`; migration v4 redefines it with a `WHEN EXISTS` guard, `migrations/v4_link_triggers_unsorted.sql:61`) | §2.1, §4.3 |
| 2.1.30 | `folders_shown` | Not built | not added | Its meaning is undefined in the plan |
| **2.2 Catalog rebuild** | | | | |
| 2.2.1 | The state machine: Start → Copy → Index → Verify → Derive → Finish → Swap | Built | `rebuild.rs` | — |
| 2.2.2 | The manifest, written by `Staged`, and resume by digest | Built | `rebuild.rs:2159` (`write_manifest`; `digest` at `:456`) | — |
| 2.2.3 | `rebuild_progress` | Built | `rebuild.rs:99, 702, 710` | — |
| 2.2.4 | `attach_uri` | Built | `rebuild.rs:1620` (see 1.2.2) | — |
| 2.2.5 | The errors `Rebuilding`, `RebuildBlocked`, `KeptChanged`, `NoSpace` and `OutOfSpace` | Built | `error.rs:199–240` | — |
| 2.2.6 | the folders' keys, paged by folder id (`keys_page`, `rebuild/folders.rs:96`, called from `rebuild.rs:1679`; `recompute_keys_all`, `upgrade.rs:750`, is the `#[cfg(test)]` oracle) | Built | `rebuild/folders.rs:96` | — |
| 2.2.7 | Salvage: a corrupt page does not empty the catalog | Not built | one corrupt page empties it (`restart_without_rows`, `rebuild.rs:2196`) | — |
| 2.2.8 | Copy every rowid table by `rowid` | Not built | — | — |
| 2.2.9 | Fold `copy:borders` (`rebuild.rs:1708`) and the `volumes` step into the batched copies | Not built | — | — |
| 2.2.10 | Verify in `CARRIED` order | Not built | verified by table name today | — |
| 2.2.11 | The keys step does not run after the copy as `copy:keys` (O(F²)) | Built | the folders are made before any table that names one is copied (`rebuild/folders.rs`; `DEFERRED` holds ten tables, those that name a folder or a root (`rebuild.rs:843`)); `the_folders_are_made_before_any_row_that_names_one_is_copied` | — |
| 2.2.12 | `rebuild_folder_map` | Built | `REBUILD_TABLES` (`rebuild.rs`), read by `folders::carried_folder`; `folders_that_are_one_place_are_merged_and_what_named_them_names_the_kept_one` | — |
| 2.2.13 | The `view_epoch` seed | Not built | — | With 7.1 |
| 2.2.14 | A `SQLITE_FULL` test | Not built | — | — |
| 2.2.15 | A kill-and-resume child-process test | Not built | — | — |
| 2.2.16 | Swap identity by `built_token` (D23) | Not built | not built | — |
| 2.2.17 | A cancel: `PrepareProgress::stopped()` and `Error::Cancelled` | Not built | not in the code | — |
| 2.2.18 | The doc comment at `schema.rs:19` stops naming `carry_rows` | Not built | `carry_rows` no longer exists; `carry_rows_oracle` is the test oracle | — |
| 2.3 | Post-freeze migration machinery | Deferred | `RELEASED` is empty (`classify.rs:12`) | Built at the first release, or earlier if 7.17 is built (it needs Shadow) |
| 2.4 | Writers adapted to the new columns | Built | `AnalysisWriter`, `BordersWriter`, `work.rs`, `lifecycle.rs`, `fixture/state.rs`; `ScanWriter` and `mark_pending` reviewed in the same pass; trigger coverage includes the 14 `counts_*` triggers | — |
| **2.5 Upgrade: version recomputes off the preparation** | | | | |
| 2.5.1 | The upgrade steps | Built | `upgrade.rs` | — |
| 2.5.2 | `begin_marks` is O(1) | Built | `upgrade.rs:225` | — |
| 2.5.3 | `set_bulk`, which the stamp triggers read | Built | `upgrade.rs:466`; `baseline.sql:1274, 1283` | — |
| 2.5.4 | `skip_while_upgrading` | Built | `error.rs:381` | — |
| 2.5.5 | the keys step, paged by folder id (`recompute_keys_all` is the `#[cfg(test)]` oracle, `upgrade.rs:750`) | Built | `upgrade.rs:599` (`keys`, phases 0 to 3; run by `run_keys`, `upgrade.rs:149`) | — |
| 2.5.6 | The held step tags its write `upgrade.held` | Built | `upgrade.rs:537` | — |
| 2.5.7 | The upgrade lease is its `scan_leases` row, with `kind = 'upgrade'` | Built | `baseline.sql:213` | — |
| 2.5.8 | Progress shows the due steps | Built | counts option C, decided by the user | — |
| 2.5.9 | The GUI rendering of the progress line | Not built | the Qt crates are not built; GUI not run | Needs a Qt build |
| 2.5.10 | The bulk walk's second stream for flag-2 rows | Not built | Pass B stands in for it | §4.1 design; needs 2.1.26 |
| 2.5.11 | The flag-2 gate opens when Pass A ends; Pass B goes once the stream exists | Not built | — | Depends on 2.5.10 |
| 2.5.12 | The Keys step rewrites `name_key` in pages | Not built | — | With 2.1.25 |
| 2.5.13 | `REINDEX links_mn` goes | Not built | `upgrade.rs:571` | With 2.1.25 |
| 2.5.14 | A test for the key-version window | Not built | — | — |
| 2.5.15 | Counter-family recounts | Not built | — | — |
| 2.5.16 | Shadow steps | Not built | — | — |
| 2.5.17 | The concurrent-writes proptest | Not built | — | — |
| **2.6 Counters and status** | | | | |
| 2.6.1 | The `counts` row and its 14 triggers | Built | `baseline.sql:1018` | — |
| 2.6.2 | `status` reads the row; `old_status` (`lookup.rs:311`) is the test oracle | Built | `lookup.rs` | — |
| 2.6.3 | `WriteStatus.queued` shows `writes_left` | Built | `queue.rs:247` | — |
| 2.6.4 | `counts.bulk`, set by the Upgrade and read by the two stamp triggers | Built | `baseline.sql:1274, 1283` | — |
| 2.6.5 | A test of `failed_retryable` | Not built | counts import failures whose retry is set (0 today) | Test once retries exist |
| 2.6.6 | The PDQ band and identity counters | Not built | their tables do not exist yet | §5.0 |
| 2.6.7 | `status()` runs no `count(*)` over `present_pdq_pairs` | Not built | still runs one (`lookup.rs:301, 327`) | — |
| 2.7 | Startup off the GUI thread | Not started | — | Needs a Qt build; it is also where the preparation producer (§1.8) belongs. The open worker also covers `Point::start`, `Inbox::start`, `open_thumbs` and the start reads, which `App::open` blocks on today; Close and Quit set the `Control`'s stop (§2.7) |
| **Phase 3. Scanner and pairing** | | | | |
| **3.1 Walk** | | | | |
| 3.1.1 | `scan/src/walk.rs`, `frames.rs` (spills past 16,384 frames; walk order kept) and `order.rs` | Built | `walk.rs:124` (`FRAMES_RAM` = 16,384) | — |
| 3.1.2 | Seen set `temp.scan_seen`, with the seen-row probe; the identity set `temp.scan_ids` removed 2026-12-08 | Built | `ensure_seen` (`roots.rs`); the probe (`seen.rs`). The identity set skipped a file's second name, which the links model (§1.2) records as a link; it went with the MFT plan's row 3.6 (every listed name decided on its own, the move rule asking the disk) | — |
| 3.1.3 | Scan split into leaf modules: `error`, `listing`, `skip`, `pace`, `stats`, `job`, `pool`, `run` | Built | `scan/src/lib.rs:63–80` | — |
| 3.1.4 | Pooled offers only for RAM frames | Built 2026-12-08 | `AHEAD` split into `OFFER_WINDOW` (1,024 offers, the frames' window) and `AHEAD_ENTRIES` (50,000, the held listings' weight; a `Pacing` knob); a full RAM part spills its older half as codec blocks of at most a quarter of the limit, so the offers at the top stay (`frames.rs`, `spill_older_half`); at or below the low-water mark (a quarter) a pop loads blocks back under the RAM frames until it is above it, and they are offered downward (D-1); the relist mark closes a block, so a failed relist's spilled children go with one `SpillStack::truncate_to` (counted as the flow `scan.spill_dropped`, in the `scan.spilled` balance), and their offers and listings by their parent's key (`Pool::discard_children`). Tests `the_next_frame_is_offered_through_spills_and_refills`, `a_failed_relists_children_are_dropped_to_its_mark`, `a_relist_that_fails_after_its_subfolders_drops_them_whatever_spilled`, `folders_back_from_the_spill_are_listed_by_the_workers` | — |
| 3.1.4a | Nearest work first: far listings make room for nearer offers | Built 2026-12-08 | with the bound full and an offer nearer in walk order waiting, a worker's claim drops the farthest inline listings held and offers their folders again (`PoolState::make_room`, `pool.rs`; streamed and unreadable listings kept); `take` wakes the workers when it frees room; the walk span's `ahead_dropped`. The E: import of 2026-12-08 had far siblings' listings fill the bound (`pool_held` 53k) while the walk listed the nearer folders itself, the workers idle "look-ahead full". Tests `a_nearer_offer_drops_the_farthest_inline_listing_and_parks_its_folder`, `a_farther_offer_drops_nothing`, `a_small_look_ahead_drops_each_far_listing_at_most_once_and_judges_as_the_walk_alone` (renamed with 3.1.4b). The E: import of 2026-12-09 (`FAST_FIRST_IMPORT_PLAN.md` row M6): 118,421 worker listings for 24,381 used, 93,991 dropped, a folder dropped and listed again many times | 3.1.4b |
| 3.1.4b | The look-ahead gets ahead of the walk: workers offer the subfolders they list; a listing in progress counts; a folder is dropped at most once | Built 2026-12-09 | The three causes of the E: import's drops, read in the code: subfolders were offered only when the walk consumed their parent and taken at once, so each step down waited a listing; a dropped folder went back to `pending`, outside the window, and was claimed again at any distance; a listing in progress weighed nothing. A worker's inline listing now offers up to `CHILDREN_AHEAD` (64) of its subfolders, nearest first, keyed as the walk will key them (`walk::children_ahead`), in `found` (at most `OFFER_WINDOW`); the frames' window counts only the walk's offers not yet taken (`Pool::offers_waiting`); a listing in progress weighs its entries so far plus one; only the walk's offers make room (the workers' take the room left: with theirs too, a 1M first import dropped 1,862 listings and ran 6 s slower, `FAST_FIRST_IMPORT_PLAN.md` Results: the E: proposals); a dropped listing's folder is parked and taken again only within reach (it and the nearer listings at most half the bound), and never dropped twice; `PoolState::reach` throws away what lies behind the walk and hands over a held listing only for the same path. Tests `a_nearer_offer_drops_the_farthest_inline_listing_and_parks_its_folder`, `a_small_look_ahead_drops_each_far_listing_at_most_once_and_judges_as_the_walk_alone`, `the_workers_list_a_deep_tree_ahead_of_the_walk_down_every_level`, the 100k-subfolder bound test in `frames.rs` | Measured on a real disk |
| 3.1.4c | A folder's first listing stops past the inline bound; the relist decides its failures | Built 2026-12-09 (user decision D9, `FAST_FIRST_IMPORT_PLAN.md`) | `gather` stops at the first kept entry past `INLINE_ENTRIES` (`Gathered::Overflow`) and at the first entry with no file ID; a folder whose stored rows already pass the bound is streamed without a first listing (`unit`). A failure past the bound is the relist's (`relist_no_id`, `relist_list`): partial rows, the failure recorded, no descent (§3.1, Validate pass; the deviations, Q-D). The E: import read 8.85M entries twice for 117 folders. Tests: a no-ID entry and an I/O failure past the bound, with 0 and 4 workers; the first listing reads the bound plus one entry; a rescan skips it | — |
| 3.1.5 | Two-stage split: the lister emits a classified stream, and one consumer trait | Not built | `SortedSink` (`order.rs:113`) is built but unwired (`order.rs:21`) | The Dirty consumer waits for 3.9 (MFT build steps 1–3); no sorter (decided 2026-12-07) |
| 3.1.6 | Frames relative to their parent: an ancestor stack, with `at` delta and flags | Built 2026-12-08 | `frames::Child` holds the name, file ID, volume, `at` and a device that differs; the ancestor stack holds each folder on the path with its job and pending children, and a frame's parent is found from the counts (`parent_of`), its job rebuilt (`Child::job_under`); spilled as codec frames (`at` the extra field, the device the aux value, pooled a caller flag). The spilled bound is 43 + 2 B per name unit (1.6.11). Test `a_frame_is_rebuilt_from_its_parent_at_every_depth_and_through_the_spill` | — |
| 3.1.7 | `Walker.skipped` (`Vec<Skip>`) stops growing with the skipped folders | Not built | still a `Vec<Skip>` | Skips already go to `temp.scan_skips` (`roots.rs:557`) |
| 3.1.8 | A stopped pairing is recorded as an incomplete walk; tier 1 takes only the root's stop | Not built | today `mark_missing` and `finish_scan` still run, and tiers 2 and 3 are skipped (not re-checked) | — |
| 3.1.9 | Cloud entries are not skips: no row, not descended, Cloud Files tag `0x9000001A` | Not built | no tag check; the walk keeps the row (`scan/src/tests.rs:190`) | — |
| 3.1.10 | `volumes.serial` is indexed (probe and `prior_states`) | Not built | not checked | Verify |
| **3.2 Scan identity pairing** | | | | |
| 3.2.1 | `pair_after_scan_stoppable`, with its stop flag and resume position in `temp.pair_cursor` | Built | `pair.rs:187`, `:210` | — |
| 3.2.2 | Ambiguous-set spills, `SkipCover` and the `reference_pair` oracle | Built | `subtree.rs:316`; `pair.rs:2376` | — |
| 3.2.3 | The scan calls the stoppable pairing with its stop check | Built | `walk.rs:2359` | — |
| 3.2.4 | `files_unpaired` keyed on `folder_id` | Not built | the index is on `files(id)` (`baseline.sql:513`) | See 2.1.18 |
| 3.2.5 | `unpaired_with_data` counts the root's unpaired rows, not the library's | Not built | the join by path-key range is built (`pair.rs:522–535`); without the `folder_id` key the count covers the library's unpaired rows | See 2.1.18 |
| 3.3 | `mark_missing` | Built | paged sweep (`FolderPages` and `SkipMerge`, `roots.rs:690`, `sweep_unseen`); `sweep_ledger` (:800) and `write_marks` (:772); oracle `reference_mark_missing` (:1703); skips with a `failure` flag in `temp.scan_skips` (:557); per-row marks tagged `roots.mark_missing` (:785) | — |
| **3.4 Root removal** | | | | |
| 3.4.1 | Paged `hide_pages` and `drive_one`; `root_removals.cursor`; range-bound `delete_empty_folders` | Built | `removal.rs:176`, `:500`; `root_removals.cursor` (`baseline.sql:245`) | — |
| 3.4.2 | Per-row hide tagged `removal.hide` | Built | `removal.rs:219` | — |
| 3.4.3 | Links deleted in pages, then the files left with no link | Built | `DELETE_LINKS` (`removal.rs:123`), `DELETE_UNLINKED` (:132), used at :442 and :576–577 | — |
| 3.4.4 | Discard as a drive mode (`root_removals.discard`), paged and resumable | Not built | `discard_removal` (`removal.rs:405`) deletes every remaining file in one transaction, then sweeps the cache | §2.1 and §3.4 design |
| 3.4.5 | `delete_empty_folders` per `FolderPages` page | Not built | one statement under the root (`removal.rs:795`) | — |
| 3.4.6 | `finish_folders` deletes `scans` by `root_key` | Not built | `finish_folders` (`removal.rs:768`) reads the whole scan history into RAM; the history is unbounded | 2.1.27 (`root_key`) |
| 3.4.7 | `removal_files_of` as one query; `temp_leftovers()` paged; `under_marker` reads one marker per call | Not built | `removal_files_of` (`removal.rs:358`) is one `count(DISTINCT file_id)` over the removals' key ranges (D-7, built); `temp_leftovers()` (`removal.rs:449`) is not paged; `under_marker` (`removal.rs:384`) reads every marker per call | — |
| 3.4.8 | Delete `adopt_hidden_folders` and its coordinator call | Not built | `removal.rs:296` (the function; its coordinator call is `crates/library/src/coordinator.rs:2552`) | D1 |
| **3.5 Outbox** | | | | |
| 3.5.1 | `spill_outbox` past `OUTBOX_SPILL` (= `SWEEP_BATCH`, 1,000) into `temp.pair_outbox` | Built | `pair.rs:560`; `pair.rs:56` (`OUTBOX_SPILL`; `SWEEP_BATCH` is `types.rs:144`) | — |
| 3.5.2 | `drain_pair_outbox` in pages | Built | `pair.rs:597`; it takes `&AtomicBool`, not `&dyn Fn() -> bool` (2026-12-18: the library passes a flag that is never set, `crates/library/src/passes.rs:146`; wiring the quit stop is a code change, held for approval) | — |
| 3.5.3 | `after_pairing` forgets through `ThumbCache::forget_many` | Built | `library/src/passes.rs:127`, `forget_many` at `:153` | — |
| 3.5.4 | The outbox survives a quit or crash, through `thumb_forget` written in each pairing batch's transaction | Not built | the outbox is lost on a quit or crash (RAM lists, then a temp table) | 2.1.28 |
| 3.5.5 | The RAM lists and `spill_outbox` are removed | Not built | still in place | With 3.5.4 |
| 3.5.6 | The drain runs at the start of each Thumbs pass and once in `App::open` | Not built | — | — |
| 3.6 | `import --again` | Moot | The command line is gone: no `--again` in `crates/` | — |
| 3.7 | Housekeeping (`prune_files_log`) | Built | `prune_files_log` (`lifecycle.rs:559`), with `LOG_KEEP` 1,000,000 and `LOG_PRUNED_TO` 512,000 (:631, :633); called after a walk from the Scans pass (`library/src/passes.rs:219`); the `files_log` comment (`baseline.sql:408`) describes it | — |
| 3.8 | Missing-writer allowlist and fan-out | Built | `missing_writes.rs`: `ALLOWED` (16 entries, :19) and `FILES_ALLOWED` (:48), checked against the source; the authorizer's own test (`dbfile/src/write_tag.rs`) | — |
| 3.9 | Journal pass (MFT build step 4) | Blocked | — | MFT build steps 1 to 3 (the catalog model, the USN platform (1.6), the walker) and the journal tables of 2.1, none of them built. The walk changes for the pass (MFT 3.12) and the Dirty consumer (3.1) wait on it |
| **Phase 4. Work lists, write-back, thumbnails** | | | | |
| **4.1 Work-list cursors** | | | | |
| 4.1.1 | Keyset cursors for import, borders, placeholders and hashes; `KeySeek::next_page` in its OR form | Built | `cursors.rs`; `keyset.rs:211` | — |
| 4.1.2 | The OR form is used: the row-value form searched the volume from its start (measured) | Built | the index walks use the OR form | — |
| 4.1.3 | The `import`, `borders` and `thumbs` passes use `batched_feed` | Built | `crates/import`, `crates/borders`, `crates/thumbs` | — |
| 4.1.4 | `FolderCache` returns `Arc<[u8]>` | Built | `path.rs:162` | — |
| 4.1.5 | Pending-import oracles end in `f.id` (a total tiebreak) | Built | `work.rs` (`ORDER BY … f.id`) | — |
| 4.1.6 | NULL-volume rows cannot be pending | Built | the `CHECK` on `files` (`baseline.sql:380`) | — |
| 4.1.7 | Hashes: a `files.hashes_due` index walk replaces the external sort of the owed set | Not built | `OwedWalk` (`cursors.rs:221`), its ExtSort path and `key_probe` (`cursors.rs:155`) are still there | §4.1 design; needs 2.1.24 |
| 4.1.8 | The bulk walk's second stream | Not built | Pass B stands in | §2.5 |
| 4.2 | Borders pass on the cursor | Built | the borders pass runs on the cursor, with a per-page `file_failures` probe (`Cursor::failures_among`, `cursors.rs:331`) and a flush at each end; `files_borders_stamp` stamps `changed` and `seq` (`baseline.sql:1282`); the separate borders clock is gone (no `borders_seq` in `crates/catalog`); `lower_total` for skipped rows in the import, borders and placeholder feeds (D6) | — |
| **4.3 Write-back queue** | | | | |
| 4.3.1 | `next_write` with at most 2 × `MAX_ATTEMPTS` (5) probes of `file_writes_ready` | Built | `queue.rs:457` (`READY_PROBE`); `queue.rs:171` | — |
| 4.3.2 | Parking, the prober, and the streamed sniff, hash and copy | Built | `queue/park.rs`; `writeback/src/prober.rs:76`; `writeback/src/file.rs` | — |
| 4.3.3 | The unpark trigger clears `parked_folder`; `file_writes_next` is dropped; the recheck index exists | Built | `baseline.sql:1250`; `baseline.sql:459` (migration v4 redefines the trigger with a `WHEN EXISTS` guard) | — |
| 4.3.4 | `rotate` is exempt from the 64 MiB test by decision, with its peak documented | Built | `edit/src/rotate.rs:39` | — |
| 4.3.5 | The stale `park.rs` comment is fixed | Built | `queue/park.rs:17–20` | — |
| 4.3.6 | What the writer does with a job whose file goes missing: each NotFound counts as an attempt, and the job ends as a dead row (confirmed) | Built | finding recorded in §4.3 | — |
| 4.3.7 | Rating read-back, ExifTool orientation check and the recovery's `tag_of` read, streamed | Not built | they read whole files (`Meta::read` takes a slice) | A `Read + Seek` walk of the metadata blocks (§4.3) |
| 4.3.8 | `rotate` streams its output to the staged temp | Not built | `Outcome::Rewritten(Vec<u8>)` (`edit/src/rotate.rs:30`) | — |
| 4.3.9 | A missing file is a wait: parked at no attempt, a scan queued, never dropped for `missing = 1`, shown as "waiting for `<file>`", Retry only for curable failures | Not built | — | §4.3; the widened unpark trigger (2.1.29) |
| 4.3.10 | A real gigabyte test: the one that exists is `#[ignore]` and only estimates the peak | Not built | `a_gigabyte_copies_and_hashes_in_a_bounded_working_set` (`pg-writeback`, ignored) | — |
| **4.4 Thumbnail cache layout** | | | | |
| 4.4.1 | Tables `entries_height`, `entries_height_lru`, `height_totals` and `chunk_heights`, with the heal meta keys | Built | `thumbcache/src/schema.rs` | — |
| 4.4.2 | Triggers delete a row at count 0 | Built | `thumbcache/src/schema.rs:99, 112` | — |
| 4.4.3 | `CACHE_VERSION` 1 | Built | `model/src/versions.rs:54` | — |
| 4.4.4 | The heal walk jumps to the next non-empty chunk | Not built | `heal_chunk` steps `heal_next` by one (`maintenance.rs:80`), so its cost grows with every put ever made | §4.5 (4.5.4) |
| **4.5 Cache writer ops (evict, heal, inbox cap)** | | | | |
| 4.5.1 | K-way eviction over `entries_height_lru`, 1,024 victims per step | Built | `writer.rs:124` | — |
| 4.5.2 | Heal in 65,536-id chunks (`HEAL_CHUNK_SHIFT` = 16); `TotalsFixed` only when totals were off | Built | `maintenance.rs:33` | — |
| 4.5.3 | Inbox cap of 32 MiB on `PutOne`; the damage move-aside is covered by the `damaged` meta key (§4.6) | Built | `writer.rs` (the test at :1105) | — |
| 4.5.4 | The heal jumps to the next non-empty chunk | Not built | `heal_chunk` steps `heal_next` by one (`maintenance.rs:80`) | §4.4 |
| **4.6 Thumbnail rounds, paged** | | | | |
| 4.6.1 | Keyset walk per volume over `files_present_order`, with no checkpoint | Built | `work.rs:178` (`thumb_walk_page`) | — |
| 4.6.2 | Id-order merge with a checkpoint, and `ExtSort` beyond one page; `thumb_failures_among`, `checkpoints.walk`, `meta.full_memo` | Built | `work.rs:222`; `thumbcache/src/writer.rs:812` | — |
| 4.6.3 | The changes merge's `bad` list spills through `pg-spill` | Built | `thumbs/src/pending.rs:402` (`Bad`, used at `:215`) | — |
| 4.6.4 | The pending tests' fixture uses the native path rules | Built | recorded at `fe136ad9` (not re-run) | — |
| 4.6.5 | Checkpoints ahead of the catalog: one check per cache open, `since` required and returning `Ahead`; the unpaged `thumb_candidates(None)` (66.8 s) becomes test-only | Not built | `since.filter` (`work.rs:96`) still reaches the unpaged form | §4.6 design |
| 4.6.6 | One new volume walks only itself: only volumes without a checkpoint walk | Not built | `checkpoint_since` (`thumbcache/src/reader.rs:29`) takes the minimum over volumes | §4.6 design |
| 4.6.7 | A plan guard on `entries_at` | Not built | — | — |
| **4.7 `thumbs::run`** | | | | |
| 4.7.1 | `needed` is an `Option`; every end writes failures and, when complete, the checkpoint | Built | `thumbs/src/lib.rs:190` | — |
| 4.7.2 | A stopped pass keeps none of a read-ahead batch that arrives after its stop, and its pages go into the resume point | Built | tests recorded 2026-12-02 (not re-run) | — |
| 4.7.3 | The walk position is saved per batch, so a crash does not restart the walk | Not built | today it is saved only when a pass ends short | §4.7 design: the position rides in `Op::Put` and commits with the thumbnails |
| 4.8 | `borders --csv` and `--import-review` | Moot | Both flags are absent (no hits in `crates/`); the clap CLI remains (`crates/driver/src/main.rs`) | — |
| **Phase 5. PDQ pairing at 1B** | | | | |
| 5.0 | Design round (before build) | Not started | — | A design document: the on-disk store, the join's shape, the dense-cluster path, the id-set replacements, and the residuals R-PDQ; needs your review. Decide the PDQ band edges with the join (D25, D26) |
| 5.1–5.10 | Build of the tier-1 layout | Blocked | — | On 5.0; renumbered by the design round |
| **Phase 6. The Duplicates filter, and duplicate groups** | | | | |
| **6.5 Duplicates filter** | | | | |
| 6.5.1 | The filter uses `hash_run!` in place of `present_analysis!` | Built | `query/src/lib.rs:441, 443` | — |
| 6.5.2 | Status-crossing triggers | Built | `baseline.sql:1212, 1220` | — |
| 6.5.3 | Missing members at 0↔1 are not stamped | Built | by decision (§6.5, D27) | — |
| 6.5.4 | The PDQ part of the filter (`pdq_pairs` EXISTS) is replaced | Not built | the PDQ part stays until §5.0 (`query/src/lib.rs:83`) | §5.0 |
| 6.5.5 | A §6.5 property test: a delta since S equals a full recompute, including a file that flipped while missing and came back | Not built | — | — |
| 6.5.6 | `analysis_file_hash` and `analysis_pixel_hash` are dropped | Not built | not dropped yet (`baseline.sql:433, 435`) | — |
| 6.1–6.4, 6.6–6.8 | Duplicate groups | Deferred | — | Until `docs/plans/PLAN.md` M3 is planned (Q-N2, decided) |
| **Phase 7. Grid, browse, tree, Qt edge, edits** | | | | |
| **7.1 Paged ChangeFeed (`files_log`, `view_epoch`)** | | | | |
| 7.1.1 | `files.changed` and `files.seq` with their indexes and stamping triggers | Built | `baseline.sql:369–370`; the first form from `DECODE_ONCE_PLAN.md` Phase 4 | — |
| 7.1.2 | `files_log` in today's shape | Built | `baseline.sql:409` | — |
| 7.1.3 | Cursor-paged feed | Not built | — | — |
| 7.1.4 | `view_epoch` seed | Not built | not seeded (2.1.15) | — |
| 7.1.5 | Behavioural column test | Not built | — | — |
| 7.2 | Facets as chunked steps | Not started | — | Contribution log |
| 7.3 | Reader lanes with List coalescing | Not started | — | — |
| 7.4 | `build_run` | Not started | — | Its entries are links (the links model is in place, §1.3) |
| 7.5 | `refresh_run` | Not started | — | — |
| 7.6 | Directory (layout checkpoints) | Not started | — | Probe findings are recorded in the plan; the design is not final |
| 7.7 | Client grid | Not started | — | RefBook, checkpoints |
| 7.8 | SlotWindow | Not started | — | Golden ListView table: `golden/listview_rules.json` is not in the repo |
| 7.9 | Desktop Qt edge | Not started | `crates/desktop/src/shell.rs` | P7 (the controller as sole writer) and the move-from-none rule (recommended, not confirmed) are open |
| 7.10 | QML WindowView | Not started | — | Needs a Qt build |
| 7.11 | Folder tree | Not started | `FOLDER_COUNTS` (`crates/catalog/src/browse/read/tree.rs`) reads `folders.present` since 2026-12-16 (`STARTUP_PLAN.md` 1.1); the tree is still held whole | The rewrite. The 53.6 s cold figure is from an earlier whole-files query and is not re-measured |
| 7.12 | Folder picker (non-Windows) | Not started | — | — |
| 7.13 | Crops | Not started | — | — |
| 7.14 | Live pages | Not started | — | The plan has no detail for this step |
| **7.15 Edit worker** | | | | |
| 7.15.1 | Window-writes thread for ratings, turns, border marks and settings | Built | `crates/desktop-core/src/worker.rs` (D33) | — |
| 7.15.2 | The edit worker itself | Not built | — | D33 |
| 7.16 | Name index (`names.sqlite`) | Not started | — | Needs FTS5 in the fork (Pre-4): off in the feature build |
| 7.17 | Opt-in range indexes | Not started | — | Needs §2.3 Shadow |
| **Phase 8. Verification harness, ledger, lints, docs** | | | | |
| 8.1 | Generator (`crates/scale`, `synth`) | Not started | `tools/profiling/synthetic_library.py` exists; it writes files, not a catalog | Synthesize a catalog with trigger-maintained values checked against recounts |
| 8.2 | Ledger (`just plans`) | Not started | — | Statement tags; class, temps, fan-out and total order; the read-transaction census from the VFS shim (§1.2), beside the sampled live WAL against the ceiling (D31); the missing-writer allowlist (3.8); open findings |
| **8.3 Lints** | | | | |
| 8.3.1 | `no_memory_temp` refuses `temp_store = MEMORY` in production code and the catalog's SQL | Built | `tools/boundaries.py:450`; passes | — |
| 8.3.2 | `spill` in the layer file | Built | `tools/crate-layers.txt` | — |
| 8.3.3 | Module-graph cycles: none in any crate | Built | recorded 2026-12-02 (not re-run) | — |
| 8.3.4 | `pending_now` and `taken_now` usage lint | Not built | the macros exist (`query/src/exact.rs:54, 75`) | — |
| 8.3.5 | Qt-edge lint, autoindex, FK-index, no-upsert-on-analysis and no-REPLACE lints | Not built | — | §2.1 names them |
| 8.3.6 | No bare `unchecked_transaction` for a read outside a tagged read | Not built | — | D31 |
| 8.4 | Assert scenarios | Not started | — | `huge-list`, `huge-keys` |
| 8.5 | Docs | Not started | — | `docs/SCALE.md` is not in the repo (§8 names it); `docs/plans/DATABASE.md` and the reference docs |
| 8.6 | Calibration of cost constants | Not started | — | Needs the scale runs |

The build order of the USN and journal pieces is the MFT plan's: `docs/plans/NTFS_MFT_SCAN_PLAN.md`, "Build order".
This plan's journal schema is MFT build step 1 (§2.1), its USN platform is step 2 (§1.6), and its journal pass is step 4 (§3.9).

**Built by other plans, counted as done here:**

- The import stores header facts only; hashes and PDQ are the Hashes pass, and pairs the Pairing pass (`pg_import::hashes`,
  `pg_import::pairs`). The import-time PDQ session (`pdq_hashes`) is gone (D13).
- Missing-file writes are per row in `mark_missing` and in the removal's hide step (D10, partly).
- `recent_write_errors` returns the latest errors first (`crates/catalog/src/queue.rs`, part of 4.3).
- Ratings, turns, border marks and settings are written on a "window writes" thread, not the GUI thread
  (`crates/desktop-core/src/worker.rs`, part of D33 and 7.15).
- `files.changed` and `files.seq` with their indexes and stamping triggers exist (`docs/plans/DECODE_ONCE_PLAN.md` Phase 4,
  the first form of 7.1).
- Indeterminate progress: a total of 0 means unknown, and the lane row draws it (Q10).

### Validation record

These are recorded runs, not re-run here.

- At `fe136ad9` (2026-12-02): `just lint` exit 0 (fmt, clippy with `-D warnings`, `cargo doc`, machete, lockfiles, boundaries, ruff, markdownlint, QML lint); `just check-linux` exit 0 in `pg-dev` (lint, cargo-deny, both module-cycle checks, the workspace tests with `--features pg-driver/fault`, the Python tools tests (280), the eval decoders, the QML tests).
- Later on 2026-12-02: `pg-model`, `pg-platform`, `pg-spill`, `pg-thumbcache`, `pg-jobs` and `pg-wording` library tests (before the instrumented authorizer work); `pg-catalog` 550 tests in both configurations; `pg-dbfile` 23 with `instrumented`; `tools/boundaries.py`; the workspace compiles without the Qt crates, all targets; the instrumented driver's scan, deletion, touch and rescan on a 2,000-file library exit 0; `pg-catalog`'s lookup, schema, writers, pair, upgrade, roots, removal and lifecycle groups (142, 135, 98 and 47 tests); `pg-scan` (76); `pg-thumbs` (25, with the new spill test); `pg-library` 79 of 80 (see flaky, below).
- Recorded runs since `fe136ad9` (from commit messages; none re-run for this plan): `just lint` passed at 863b3550 (2026-12-03), 7b9b2a3d (2026-12-09) and 34d9a4b5 (2026-12-15, on the current rusqlite pin); the Linux checks passed at 07cdf443 (2026-12-08) and 4d05bf28 (2026-12-17). The Qt crates (`pg-desktop`, `pg-gallery`, `qt_thread`) have not been built or linted.
- Flaky, not explained: `park_tests::a_stop_while_the_removal_waits_keeps_the_folder_parked` (`pg-library`; failed once, passed on two reruns); `pg-driver --test headless` (failed once in a full run; its log was not kept).
- Ignored, never run: `pg-platform` (`audio::tests::a_missing_client_configuration_is_reported`); `pg-writeback` (`file::tests::a_gigabyte_copies_and_hashes_in_a_bounded_working_set`); `pg-catalog` (`browse::read::tests::real_names_sort_and_scope_as_the_reference`, `browse::read::tests::real_tree_is_built_as_before`, `rehearsal`); `pg-thumbcache` (`tests::open_returns_quickly_on_a_big_cache`); `pg-scan` (`tests::a_folder_of_100_000_files_is_streamed_and_recorded_whole`, `tests::a_stop_inside_a_relisted_listing_keeps_part_of_the_folder_and_marks_nothing_missing`); `pg-library` (`park_tests::hide_window_for_100k_files`, `park_tests::park_wait_under_an_import`); `pg-codec` (`decode::parallel_tests::compares_real_jpegs`); `pg-jobs` (`pipeline::feed_tests::a_slow_head_holds_a_window_and_the_workers_stay_busy`).
- Qt validation, once the Qt build is in: the Qt build itself, `just lint-qml`, the GUI run of the Upgrade progress line on a scratch catalog, then the §8 commands with the Qt crates included.

## 1. Context, rules and decisions

### 1.1 Problem

At 1B files almost every library-wide pass still holds a working set that grows with the library. The holders found on
2026-11-25, with their cost at 1B (bytes per file are rough):

- **Work lists.** `Catalog::pending_import`, `pending_borders`, `pending_hashes` and `pending_placeholders`
  (`crates/catalog/src/work.rs`) count, then read the whole list into a `WorkList` (`crates/model/src/path.rs`): about
  90-120 B per due file, plus SQLite's sorter for the `ORDER BY volume, file_ref`. The placeholders list is due for every
  present file after a first import. About 100 GB per list.
- **The pipeline's input** is a slice (`pipeline::Pass { items: &[T] }`, `crates/jobs/src/pipeline.rs`), so a pass cannot
  take a paged list without an API change (1.8).
- **The thumbnail work list** is merged in a stream, then collected into `kept` and sorted in RAM
  (`crates/thumbs/src/pending.rs`): about 50-70 B per owed file. Every file is owed on a first pass, or after an eviction
  resets a height's checkpoints.
- **PDQ pairing** loads every picture's hashes and four id sets (`Catalog::pairing_work`, `crates/catalog/src/work.rs`),
  then builds the join's store (`pg_dedup::join::Joiner`): about 270 B per picture at the peak. The join also has a hard
  cap: `MAX_PICTURES = u32::MAX >> 4`, about 268M pictures (`crates/dedup/src/join.rs`). A 1B library fails with
  `TooManyPictures`.
- **The walk** keeps a `BTreeSet<FileIdentity>` of every identity it met (`crates/scan/src/lib.rs`, in the walk loop):
  25-35 B per file of the root. It also holds a whole folder's listing and rows at once, and each pending subfolder
  twice (the walk's stack and the workers' queue).
- **The seen set** is `temp.scan_seen(id PK, unpaired)` with a partial index (`crates/catalog/src/roots.rs`). SQLite's temp
  is in RAM (`temp_store = MEMORY`, `SETTINGS` in `crates/catalog/src/schema.rs`), so this costs 20-30 B per seen file in
  RAM too.
- **mark_missing** reads every folder of the root into a `Vec`, and the unseen rows into a `Vec<(i64, i64)>`, inside one
  snapshot (`crates/catalog/src/roots.rs`).
- **Removal** reads every present id under the root into a `Vec<i64>` (`Catalog::hide_pages`,
  `crates/catalog/src/removal.rs`): 8 GB at 1B. It then binds the root's whole folder list on every delete page.
- **The grid.** `list_grid` (`crates/catalog/src/browse/read/grid.rs`) builds a `Vec<Entry>` at 56 B per file. A sorted view
  also builds `(Value, Entry)` pairs and sorts them in RAM. The client (`crates/client/src/grid.rs`) keeps `entries`, a
  second copy in `held` while the viewer is open, and the row list. That is 60-130 GB on each side. Every import or scan
  reloads the list in full.
- **Filters and facets** scan the scope on every edit. The facets' `GROUP BY` sorts every row of the scope.
- **The folder tree** is held whole in the catalog's result, in the client and in the Qt model.
- **The version recomputes** each run as one transaction inside `prepare`: import, borders, taken zone, pairing, key
  algorithm, thumbnails, and the held-extensions sweep (`crates/catalog/src/lifecycle.rs`). The key recompute also loads
  every folder into RAM. `prepare` runs on the GUI thread, before any window shows.
- **The WAL** has no ceiling within a round: `wal_autocheckpoint = 0`, and the thread that wrote runs a PASSIVE checkpoint
  only at the end of its work.
- **The write-back queue** costs O(Q) per `next_ready`, plus a `count(*)` per job (O(Q²) per drain). Offline files go into
  an in-RAM `blocked` list that is bound as `NOT IN rarray`.
- **Counts.** `Catalog::status` runs 8 `count(*)` queries over the library.
- **Thumbnail cache upkeep.** The heal sums every entry in one transaction, at open, on the GUI thread. Eviction scans past
  the kept height's rows.

### 1.2 Rules

- **RAM does not grow with the library, and nothing is capped** (user decision, 2026-11-25; commit `14856c5f`). No
  structure may scale with the file count: lists are paged, sorts spill to disk, and sets live in the catalog or in
  scratch files. Working sets are fixed constants chosen for speed. There is no byte budget, no semaphore of shares, no
  reservation derived from installed RAM, no SQLite heap limit and no job-object ceiling. The whole-process figure in §2
  is an estimate for the reader, not an enforced or asserted ceiling. A pass is bounded by its count of files in flight
  (`Options::slots`), which is backpressure, not a memory cap.
- **Results are identical:** pairs, grid order, filters and counts. Where they are not, the deviation is stated in the
  step and collected in §7 (Q-D).
- **Disk and time are stated at 1B.**
- **The schema is edited in place until the first release.** (2026-12-18: out of date. `baseline.sql` has been frozen at version 1 since `2d4cdcc0`, and changes are migrations; the RebuildCarry clause below still holds.) `RELEASED` is empty (`crates/catalog/src/classify.rs`),
  `MIGRATIONS` holds v2–v7 (2d4cdcc0 froze `baseline.sql` at version 1), and there is no back-compat (`docs/plans/HEADLESS_SESSION_PLAN.md`, decisions): a catalog made by
  an older build is carried by a rebuild or made again. The post-freeze machinery (2.3) is needed only once a release
  freezes the baseline.
- **Process.** File edits with the editing tools, validation batched at the end of the work, native Windows builds, commits
  only when asked, on the checked-out branch, no new branches. `docs/plans/CONSISTENCY_PROGRAM_PLAN.md` (its rules
  paragraph) states these in full.

- **Lanes (D17).** One lane per physical drive. Each lane runs its round over its volumes, `Scans, Import, Thumbs,
  Placeholders, Hashes, Pairing, Borders`, in `PassMask` order. Passes on different drives run at once, and CPU is shared
  through `CpuGate` (`crates/jobs/src/governor.rs`). Pairing runs on one lane at a time (`PairGate`). Removals and crops
  are services on their own threads; a removal parks only the lanes of its folder's volumes (`crates/library/src/coordinator.rs`,
  `removals.rs`), and a request preempts only its own lane. Upgrade is a catalog-wide service thread in the coordinator,
  like removals; the passes it gates return `UpgradePending`, and the lane skips them until the step lands (D32). Names
  (7.16) and tier-1 upkeep (Phase 5) are catalog-wide and run behind a gate like `PairGate`. A pass that returns
  `Busy{until}` is skipped, and the lane wakes at the earliest deadline.
- **Leases (D16).** Leases stay as `docs/plans/BACKGROUND_JOB_AUDIT_FIXES.md` left them: `scan_leases(id, volume, root, holder,
  heartbeat, kind)`, a wall-clock heartbeat, expiry at `SCAN_LEASE_SECS`, and `HeldLease::hold` as the first statement of each
  guarded transaction (`crates/catalog/src/lease.rs`). A step that needs exclusivity between two app instances (Upgrade
  2.5, the tier-1 writer in Phase 5) adds a kind to that table, with the same rules. There is no general `work_leases`,
  fence token or counter heartbeat (decided 2026-11-25).
- **The catalog model** (adopted 2026-11-25; the MFT plan's Catalog section and step 1 specify it). A `links` table holds
  each name of a file (folder, name, order key and the listed values), so a hard-linked photo shows in each of its folders;
  ratings and analysis stay per file, and a file's own size and mtime are those of its present link with the greatest
  (mtime, size). A `volumes` table is keyed by serial; folders and roots are (volume, path inside it); the drive letter is
  never stored; an unplugged volume is offline, not missing. Every directory has a `folders` row with its identity
  (volume, file_ref) and `parent_id`.
- **The command line is removed** (2026-11-24), with `borders --csv`, `borders --import-review` and `dups`. The developer's
  driver is `pg-driver` (`crates/driver`), which runs the app's own service in its own home folder
  (`docs/plans/HEADLESS_SESSION_PLAN.md`). There is no back-compat for flags, settings, preference files or catalogs (the
  same plan).
- **No memory caps** (2026-11-25; `docs/plans/ADAPTIVE_READERS_PLAN.md`, deleted in 89bd8f23; its last revision is `0268efdd:docs/plans/ADAPTIVE_READERS_PLAN.md`). Size independence is kept without caps.
- **Filesystems and instances.** On Windows, non-NTFS roots and SMB shares are refused when added and when scanned
  (`crates/scan/src/refusal.rs`); opaque disks are refused (`docs/plans/STORAGE_AND_CLEANUPS_PLAN.md`). Two app instances
  can open one library, and nothing refuses the second, so cross-process designs matter between app instances.
  `pg-driver` never opens the user's library.
- **Value truth (user decision, 2026-12-02).** The walk and 3.9 treat directory-index values (size, mtime and creation time,
  as a listing returns them) as the truth, except that the MFT read takes the file records' values
  (`$STANDARD_INFORMATION`'s times and the unnamed `$DATA`'s size) in its sequential sweep. Reading the directory indexes raw
  measured 29 min more on E: for values that differ only where the index copy is stale. The first relist of such a file's
  folder records the listing's copy (deviation J-g). `docs/plans/NTFS_MFT_SCAN_PLAN.md` carries the rule (Context; The MFT read).

### 1.3 Decision index

Every decision keeps its id, because code and other plans cite them. Moot ids keep a one-line note. Step ids (2.4, 3.9) are
the implementation units in §4. R-ids are residuals (§6), Q-ids are open questions with the recommended option first (§7),
and **Q-D** is the accepted deviation set. Where each decision lands:

- D1 schema route → 2.3
- D2 temp policy → 1.1
- D3 connections and roles → 1.2
- D4 connection home → 1.2
- D5 work lists → 4.1
- D6 cursor snapshot semantics → 4.1
- D7 `analysis_removed` → 2.1
- D8 `pending` stamping → 2.1
- D9 root scope: moot (a root is (volume, path inside it), §4)
- D10 missing writes → 3.3
- D11 duplicate derivation and counters → 2.6
- D12 facets → 7.2
- D13 import flush: done by another route → 5.0
- D14 spill → 1.6
- D15 guard toolkit → 1.3
- D16 leases: moot, replaced → 1.2
- D17 schedule → 1.2
- D18 WAL → 1.4
- D19 open API → 1.2
- D20 version recomputes → 2.5
- D21 temp dir → 1.1
- D22 counters → 2.6
- D23 rebuild protocol → 2.2
- D24 uniqueness → 2.1
- D25 PDQ pair definition → 5.0
- D26 PDQ storage → 5.0
- D27 duplicates filter → 6.5
- D28 ordered sinks → 1.8
- D29 Qt numeric edge → 7.9
- D30 view layer → 7.10
- D31 read snapshots → 1.2
- D32 gates → 2.5
- D33 GUI writes → 7.15
- D34 pending removals: moot, replaced → 3.4
- D35 thumbnail pass state → 4.4
- D36 startup → 2.7
- D37 USN journal rescan → 3.9
- D38 seen floor → 3.9

Every other open question takes the recommended option unless the user says otherwise (§7).

## 2. Target bounds at 1B

Measured 2026-12-01 on the live catalog: each statement ran once, read-only, with a 120 s cap, and the app was not running. The Python stand-ins for the app's `path_name_key`, `pg_ext` and `pg_contains` mean the plans are real but the name ordering was not recomputed, and the app's bundled SQLite may choose other plans. The figures are quoted where they bear on a step (4.1, 4.6, 5.0, 7.4, 7.11).

All values are for 1B files unless noted. "NVMe" means a warm or cold NVMe catalog volume. "Today" is the state at
2026-11-25.

- **Scan walk.**
  - Today: 25-35 GB identity set, 20-30 GB in-RAM seen set, a whole folder's listing and rows, two copies of each pending
    subfolder.
  - After: a few MiB of Rust plus the connection caches. The seen set is a temp table on disk (the identity set is gone, row 3.1.2)
    (about 30-45 B per entry). Frames spill only above 16K pending subfolders, at up to 43 + 2·units B per frame (the codec's worst case, row 1.6.11).
  - Time: a no-change rescan walk reads every listed entry and probes the catalog once per entry: 200-400 GB of reads,
    1-4 h on NVMe (R-SCAN). A folder with more than 16K entries is listed in part first (the bound plus one entry) and in full on its relist. Full walks run for: a first scan, a 3.9
    fallback, a verification walk (Q-S5), a requested Full rescan, Linux roots, and detachable volumes; where the helper
    can elevate, a first scan and a Full rescan of any root take the walk or the MFT read by cost (a probe walk with a
    budget of a tenth of the read's time; `docs/plans/NTFS_MFT_SCAN_PLAN.md`, Which source a scan takes).
  - With the MFT plan's model (§1.2) the walk also writes a folder row for every directory (once, on a first scan) and a
    link row per name.
- **Journal rescan (NTFS, 3.9).**
  - Today: a full walk.
  - After: about 140 MiB, constant in n: 1 MiB read buffer, at most 40 MiB record groups, 24 MiB dirty set, 24 MiB intents,
    16 MiB mirror cache, plus the walk's bounds for in-place sub-walks. These are fixed working sets, not shares of a cap.
  - Disk: a folder row per directory (the MFT plan's model, 1-7 GB at 10-50M directories) plus `folder_journal` beside it
    (about 60-100 B per directory). Scratch about 60 B per journal record. Measured 2026-12-05 on C:, D: and E: (1.64 M directories, the MFT plan's Measurements), the
    folder rows come to about 0.2–0.3 GB, inside that range.
  - Time: O(volume records + dirty-folder entries + sub-walk entries + affected rows). No change: at most 0.2 s. 10K
    changes: 1-3 s. A 1M-record day: 45-100 s.
- **Scan identity pairing** (`crates/catalog/src/pair.rs`).
  - Today: reads the fresh rows from `temp.scan_seen` in 1,000-id batches, so RAM is O(changes). Exceptions: on a
    renumbered volume every row rebinds, and the replaced and deleted id lists become O(root). The `unpaired_with_data`
    count reads every unpaired row under the root on each scan.
  - After: about 1 MB; the replaced and deleted ids are `thumb_forget` rows on disk until drained (3.5). A stop takes
    effect between pages.
- **mark_missing and removal.**
  - Today: 8 GB of ids (removal), plus O(folders) and O(unseen) vectors (mark_missing).
  - After: about 1 MB. WAL at most about 26 MiB per commit.
  - Time: removal takes 3-80 h on NVMe at 1B, while the lanes of its volumes are parked (R8). It resumes where it stopped.
- **Work lists** (import, hashes, placeholders, borders).
  - Today: 90-120 GB each.
  - After: at most a 256 KiB page plus an 8 MiB folder cache. About 1M fetches at about 1 ms each.
- **Version recomputes** (import, borders, taken zone, pairing, key algorithm, thumbnails, held extensions).
  - Today: one transaction each inside `prepare`, on the GUI thread: 200-300 GB of WAL for the import bump, and hours
    with no window. The key recompute holds every folder in RAM.
  - After: `prepare` is O(1) for these. Pass A runs 1-2 h in the background, and reads stay exact throughout (D20).
- **Status, writer counts, pass totals.**
  - Today: `count(*)` over the library: 30-90 min, longer with the pairs term.
  - After: one `counts` row, about 1 ms per call. A writer drain is O(Q).
- **Write-back queue.**
  - Today: O(Q²) per drain, whole-file reads (RAM O(file size)).
  - After: `next_ready` is O(10 log Q). Offline: at most 16 root probes plus 16 folder probes per 30 s, off the drain thread.
    Streaming copy and hash with 1 MiB buffers.
- **PDQ pairing.**
  - Today: about 270 GB at the peak, and a hard failure above 268M pictures.
  - After: O(slice): the owed slice plus a fixed read window over an on-disk store. The store's disk size and the time
    figures come from the Phase 5 design round (5.0). The 2026-11-07 figures (2.1 TB of sheets, about 26 core-days for a
    first import, pair lag at most 70 min) were for a layout that is not the shipped join's.
- **Duplicates filter.**
  - Today: EXISTS probes, O(hash run or pair degree) per row.
  - After: O(log n) per row through `hash_runs` and `pdq_near` (D27). Disk 2-20 GB.
- **Thumbnail pass.**
  - Today: 50-70 GB owed list on a first pass or after an eviction; the incremental merge reads entries across every
    height.
  - After: a page of candidates plus a page of cache probes, and an ExtSort spill when an incremental round's owed set
    passes one page.
  - Time: a first pass per height reads N rows (14-28 h at 1B), and resumes after any number of stops.
- **Thumbnail cache upkeep.**
  - Today: heal O(entries) on the GUI thread; eviction scans past the kept height.
  - After: O(heights) at open. Heal runs in 65,536-id chunks on the writer. Eviction costs O(H log E + victims).
- **Grid list, sorted list, refresh.**
  - Today: 56 GB in the reader plus 60-120 GB in the client; a sorted view peaks at 90-130 GB; every refresh reloads.
  - After: about 11 MiB in the client, plus a window of at most 9.6 MB worst case. A build is a fixed working set (about
    330 MiB transient), and the run lives on disk: 80 GB in name order, 96 GB sorted.
  - Time: a cold build takes 20-30 min warm (hours cold) in the background, with a live top-K preview. A refresh costs
    O(changes × log n).
- **Name filter.**
  - Today: a scan of the scope per edit.
  - After: `names.sqlite`, 30-80 GB. O(candidates + lag + sort) for every needle length.
- **Range-filter indexes** (opt-in, 7.17): 20-30 GB per opted-in column, built online in 1-2 h per column.
- **Folder tree.**
  - Today: O(folders) three times (catalog result, client, Qt model).
  - After: under 4 MiB plus about 175 KiB of slots. 1.5 GB of per-generation files at 10M folders. Build 10-30 s.
- **Facets.**
  - Today: a `GROUP BY` sorter over the scope.
  - After: under 70 MiB. 12 GB contribution log, transient.
- **Crops.**
  - Today: the id list comes from the client's entries (8 B per bordered file).
  - After: under 2 MiB, streamed from the catalog.
- **In-app folder picker** (non-Windows only).
  - Today: `pg_platform::dir::folders_in` lists the whole folder on the GUI thread.
  - After: at most 4 MiB in RAM, then a spill-sorted file on a worker. Off the GUI thread.
- **Qt/QML edge.**
  - Today: i32 rows; an absolute `contentY` that float32 misplaces past about 645K rows.
  - After: slots at most floor((viewH + 3000) / min_pitch) + 4. Per frame O(slots).
- **Catalog rebuild** (mismatch or corruption).
  - Today: one transaction, WAL about the DB size, about 3× disk, days of random index inserts, before any window shows.
  - After: about 274 MiB plus the largest index / 32768 for SQLite, O(1) Rust. Disk: kept + building + sorter, at most
    2 × the largest index (R1). 6-12 h on NVMe, resumable, behind a stoppable progress window.
- **Startup.**
  - Today: `prepare` and the cache heal on the GUI thread.
  - After: a normal start is unchanged. A rebuild or a long step shows a stoppable progress window.
- **SQLite temp and WAL.**
  - Today: temp in RAM; no WAL ceiling within a round.
  - After: temp on disk. WAL at most a 512 MiB ceiling plus one batch (at most 26 MiB). No read transaction exceeds 2 s
    (D31).
- **Whole process (an estimate, not a ceiling).**
  - Connection caches: 8 MiB per open connection, 16 MiB for prepare and pairing, 256 MiB for the grid reader while it
    runs, 16 MiB for the cache writer: under 0.5 GiB at a typical connection count.
  - Per lane: its pass's files in flight (`Options::slots`, about the slot count × the file size), plus the pass's fixed
    working set (largest: the journal pass's 140 MiB, or the PDQ slice).
  - Plus the grid build's transient, facets, the client window and tree, and the picker: about 0.45 GiB.
  - All of it is constant in n. Phase 8 records the measured peak beside the estimate and asserts only that it is flat
    between N and 10N.

## 4. Phases

**Commit policy.** One commit per phase when a commit is asked for (§1.2). After all of them, one
`just build && just lint && just test`, then fix forward. Forward dependencies are marked with `→`.

**Oracles.** Every equivalence oracle is the old code or SQL kept under `cfg(test)` or the `fixture` feature.

**Order across plans.** The MFT plan's build order (its "Build order" section, build steps 1 to 10) places this plan's journal
pieces: §2.1's journal tables in build step 1, §1.6 in build step 2, the walk's changes (§3.1) in step 3, and the pass (§3.9)
in step 4. `docs/plans/CATALOG_SIZE_PLAN.md` (the `mfolders` table and the `path_name_key` expression index) lands first
(Q-N3, decided 2026-11-25), and its key replaces `order_key` in 3.6, 4.1 and 7.4 (2026-12-18: this has landed. `mfolders` (`crates/catalog/src/baseline.sql:301`) and `links_mn` on `path_name_key(name)` (`:487`) are in the baseline. `order_key` is not in the baseline; `git grep` finds it only in `crates/catalog/src/browse/read/tests.rs`); with in-place baseline edits the two need
no coordinated migration (its D5). So this plan's statements are written against the catalog that build step 1 leaves:

- what names a place (folder, name, order key, the listed values) is on `links`; identity, `missing`, `pending`, `seq`,
  `changed`, `borders_due` and the per-file data stay on `files`;
- the grid, the tree, facets, the name filter and crops read links (one entry per link); work lists, thumbnails, PDQ,
  the Duplicates filter and the counters read files;
- a root is (volume, path inside it), and `under_root!` a volume plus a key range;
- the scan's seen sets are the two of D38.

The steps below name today's tables where they describe today's code, and that catalog where they describe the change.

### Phase 1: Shared foundations (no behaviour change)

**1.1 Temp storage on disk.**

**D2. Temp policy.** `SQLITE_TEMP_STORE=0` in the fork's `photo-gallery-defaults` feature, pushed as `6f5c6da` on the fork's `photo-gallery-0.43.0` (this repo's pin moved to it), and `temp_store = MEMORY` removed from `SETTINGS` and from the thumbnail cache's legacy read (`crates/thumbcache/src/reader.rs`). Why: temp data must not occupy RAM; today that includes the scan's seen set.

**D21. Temp dir.** (2026-12-18: built. The folder is set with `PRAGMA temp_store_directory` on each connection, but SQLite keeps that setting for the whole process (it is the global `sqlite3_temp_directory`), so each catalog file's folder stays claimed until the process ends (`open::claim_temp`, a process-wide list); an earlier draft that released it with the catalog would have left other catalogs' temporary files pointing at a folder that was gone. The claim reserves no bytes at interactive priority, so opening a catalog is not refused for room. Two catalogs in one process share the last-set folder for new temporary files, and each folder stays valid. The claim lives in `<catalog>.scratch/sqlite/`, beside the catalog, which is already the openable path on Windows. Still-open readers are listed in row 1.1.5. Earlier text: still wanted, not built. `temp_store = FILE` settles RAM use, not the volume, so SQLite temp must draw on the catalog volume's scratch ledger; see lines 771-774 and 1059.) `<catalog>.scratch/sqlite` (one ScratchRoot name), created first. On Windows it is aliased with `openable_folder` (in the data folder's `sqlite-aliases`, which `Layout` names); on Unix the path bytes go to `sqlite3_temp_directory`. Why: Windows temp paths need the aliased form.

- **Files:** the fork's `libsqlite3-sys/build.rs` (`photo-gallery-defaults`), `vendor/README.md`,
  `crates/catalog/src/schema.rs` (`SETTINGS`), `crates/catalog/src/core.rs` (the compile-option test),
  `crates/thumbcache/src/reader.rs`, `docs/plans/DATABASE.md`.
- **Change:**
  - (2026-12-18: the test does not pin `SQLITE_TEMP_STORE=0`. `sqlite_is_built_with_the_photo_gallery_defaults` (`crates/catalog/src/core.rs:346-360`) checks only `DEFAULT_MEMSTATUS` and the lookaside, and `vendor/README.md:109-110` lists `SQLITE_TEMP_STORE=0` among the feature's settings.) `SQLITE_TEMP_STORE=0` beside `SQLITE_DEFAULT_MEMSTATUS=0` and the lookaside in the fork's feature, pinned by the same
    test.
  - `SETTINGS` drops `temp_store = MEMORY` and gains `journal_size_limit = 67108864`.
  - Every production ORDER BY is total.
  - Measure the first-scan and rescan benches before and after (`crates/bench`). `temp.scan_seen` moves from RAM to a temp
    file, which is mostly page cache, but SCAN_OPTIMIZATION's measurements assumed RAM.
- **Tests:** (2026-12-18: no 400k-row sort test exists. `git grep '400_000'` finds nothing in `crates/catalog/src` or `crates/dbfile`. The compile-option test does not check TEMP_STORE.) the compile option; a 400k-row sort raises the heap highwater by less than 8 MiB; a 200k-row trigger UPDATE
  journals on disk; a lint (`no_memory_temp`) refuses `temp_store = MEMORY`.

**1.2 Connection setup, roles, hooks, URIs.**

**D3. Connections and roles.** (2026-12-18: the role list below leaves out `Role::Crop` (`crates/catalog/src/role.rs:29`). The role caches are `GRID_CACHE` 256 MiB, `REBUILD_CACHE` 64 MiB, `WRITE_CACHE` 16 MiB and `ROOTS_CACHE` 2 MiB (`role.rs:56-62`). A walk holds `pg_scan::WALK_CACHE`, 64 MiB (`crates/scan/src/pace.rs:17`), for its run through `Catalog::cache_at_least`, and cursors use 4 MiB (`crates/catalog/src/cursors.rs:103`). `crates/app/src/reader.rs:218` opens the grid reader with `Role::Grid`, and `:230` calls `release_memory`. The busy timeout is not in `SETTINGS` (`crates/catalog/src/schema.rs:151-161`): `apply_settings` sets `pg_dbfile::BUSY_TIMEOUT` (5 s, `crates/dbfile/src/lock.rs:14`) first. The inbox writer lowers its timeout to 100 ms (`crates/app/src/inbox.rs:130`).) Every connection says what it is for (a `Role`), so the harness can label its census and the authorizer can allow its statements. Caches stay fixed per role at today's values: every connection uses `SETTINGS` (8 MiB cache, `temp_store` now `FILE`, `busy_timeout = 5000`, `wal_autocheckpoint = 0`); prepare and the pairing pass use 16 MiB, the roots reader 2 MiB, the grid reader raises its own to 256 MiB per job (`crates/app/src/reader.rs`), and the thumbnail writer uses 16 MiB. A role is not a cap, and caches are not derived from RAM. Roles: Keeper, Pool, Grid (the 256 MiB reader), Inbox, Lane (one per drive), Coordinator, Pairing, Prepare, Rebuild phases, Upgrade, Removal, RootsReader, ThumbWriter, ThumbReader, Names (`names.sqlite`, 7.16), Watch (the USN watch's read-only reader, 3.9).

**D4. Connection home.** (2026-12-18: `Catalog::open` is in `crates/catalog/src/open.rs:88`, `register` in `crates/catalog/src/schema.rs:449` and `read_only` in `crates/catalog/src/core.rs:230`. The SQLite FFI for cache flush, the CACHE_WRITE status and the WAL frame count is in the separate crate `pg_sqlite` (`crates/sqlite`), which `crates/catalog/src/batch.rs` imports. `pg-dbfile` also has `unsafe`, and it uses `deny(unsafe_code)` with `expect`s, not `forbid`: `sqlite3_db_status` (`crates/dbfile/src/cache.rs:46`), `sqlite3_config` (`crates/dbfile/src/config.rs:31`) and the profile's trace hook. `pg-catalog` does `forbid(unsafe_code)` (`crates/catalog/src/lib.rs:15`). `sqlite3_temp_directory` is not called anywhere.) `pg_schema` does not exist. Connection setup stays in `pg_catalog::core` (`open`, `read_only`, `register`) and the cache's own in `pg_thumbcache`. The parts that need FFI the safe rusqlite API lacks (`sqlite3_db_cacheflush`, the CACHE_WRITE status, `sqlite3_temp_directory`) go in `pg_platform::sqlite`, beside `openable_folder` and `attach_bytes`. `pg-catalog` and `pg-dbfile` forbid unsafe code, so they cannot host them. The WAL hook comes through rusqlite's `hooks` feature.

**D19. Open API.** `Catalog::open(path, rules, Role)` everywhere (about 15 production call sites). New errors: `Rebuilding`, `Migrating`, `UpgradePending{steps}`, `RebuildBlocked`, `KeptChanged`, `NoSpace`, `OutOfSpace`.

**D31. Read snapshots.** (2026-12-18: the cites in the sentence below have moved. `Catalog::mark_missing` is at `crates/catalog/src/roots.rs:345` (a paged sweep), `status` at `crates/catalog/src/lookup.rs:292`, `list_grid` at `crates/catalog/src/browse/read/grid.rs:178`, and the cursors' `PAGE_ROWS` is 4096 (`crates/catalog/src/cursors.rs:100`). Whether only `list_grid` still reads under one long snapshot is not re-checked here.) READ_TX_MAX = 2 s for every catalog and cache read, except the rebuild's building file. Long sets are read by converging paged reads, which give an exact snapshot at their final instant. Today's long snapshots: `mark_missing`'s read, `status`, the work lists and `list_grid`. The census records snapshots where they are held: in the VFS shim below (under `instrumented`, at the WAL read locks). A wrapper around explicit transactions would miss autocommit reads and a `Rows` kept alive across slow work, which are the likely offenders; polling `sqlite3_txn_state` from another thread is unsound on `NO_MUTEX` connections, and the commit and rollback hooks never fire for a read-only transaction. Spans of at most READ_TX_MAX do not alone bound the WAL, because overlapping readers can leave no instant with none in the WAL; the bound comes from D18's loop, and the harness asserts the sampled live WAL stays at or under WAL_CEILING plus one batch. The census is the diagnostic that names the offender when it does not.

- **Files:** (2026-12-18: the 1.2 work also landed in `crates/catalog/src/open.rs` (`Catalog::open`), `crates/catalog/src/role.rs` (`Role`), `crates/dbfile/src/progress.rs` (the progress handler and WAL hook), `crates/dbfile/src/write_tag.rs` (the authorizer and write tags) and `crates/sqlite` (the FFI). Status rows 1.2.1 to 1.2.7 cite these.) `crates/catalog/src/core.rs`, `crates/catalog/src/types.rs`, `crates/platform/src/sqlite.rs`,
  `crates/thumbcache/src/schema.rs`, every `Catalog::open` caller (D19), `crates/app/src/catalogs.rs`.
- **Change:**
  - `open(path, rules, Role)` sets `SETTINGS` and the role's cache.
  - One composed progress handler: today's `cancel_when` plus, under `instrumented`, a step counter.
  - Under `instrumented`: the authorizer (an SQLITE_UPDATE on `links.missing` is allowed only in a tagged scope, and an UPDATE of `files.missing` only from the `links_file_*` triggers (2026-12-18: under the links model the tagged column is `links.missing`, `crates/dbfile/src/write_tag.rs:1-5`; the older wording named `files.missing`), unless the statement's tag is
    allowlisted, 3.8) and read-transaction span recording (D31).
  - **Span recording** is a VFS shim in `pg_sqlite`, the one crate allowed `unsafe`. (2026-12-18: not so. `pg-dbfile` also has `unsafe`, for `sqlite3_db_status` (`crates/dbfile/src/cache.rs:46`), `sqlite3_config` (`crates/dbfile/src/config.rs:31`) and the profile's trace hook (`crates/dbfile/src/profile.rs`). `pg_platform::sqlite` has Windows `unsafe` too (`crates/platform/src/sqlite.rs:8`). D4 above puts the FFI in `pg_platform::sqlite`, which this sentence contradicts.) It wraps the platform's default
    VFS (`win32` or `unix`), is registered as the default at process start, and forwards every method.
    - In `xShmLock`, a SHARED lock of one slot at offset `3 + i` (`WAL_READ_LOCK(i)`) begins a snapshot, and its
      unlock ends it. That is the resource that holds back backfill and restart, and it catches every connection in
      the process: explicit transactions, autocommit reads, held `Rows`, the cache, Names and the pool.
    - Slot 0 (a reader that needs no WAL frames) is reported apart, since it blocks nothing. Exclusive and
      multi-slot locks (checkpoints, the restart's range lock) are not spans.
    - A span during which the same handle held `WAL_WRITE_LOCK` (offset 0) is a write transaction, reported in its
      own class; WriteBatch's 250 ms age bounds it.
    - The rebuild's building file runs in rollback-journal mode and has no shm; it is also exempt by the path
      `xOpen` saw.
    - The open span sits in the shim's per-file struct. The census is keyed by site, so it grows with the code, not
      the library. A site is a `read_tag(&'static str)` thread-local, a sibling of `write_tag`, with the `pg_span`
      note as the fallback.
  - A WAL hook that feeds the harness's high-water sampler (§8). It keys each commit by the database the hook names
    (schema name and `sqlite3_db_filename`), not by the main file's open path, so an attached WAL database and an
    aliased path are counted as the file they are. WriteBatch does not read it (D18).
  - **attach_uri.** An ATTACH of the catalog uses a percent-encoded `file:` URI with `mode=ro` or `mode=rw`, never CREATE.
    (2026-12-18: `pending_for` is no longer in the crates (`git grep` finds none), so the rebuild's carried source is the only production caller of `attach_uri`, at `crates/catalog/src/rebuild.rs:1620`. `rebuild.rs:2633` is a test.) Today's only callers are the rebuild's carried source and the thumbnail cache's legacy `pending_for`, which 4.6
    deletes.
- **Tests:** per-role cache size; cancel still interrupts while steps count; an `attach_uri` to an absent path creates
  nothing; the authorizer denies a crafted folder-wide `missing` UPDATE; the shim records a held `Rows` across a sleep
  as one span of that length, an explicit read transaction as one span, a write transaction in the write class, and
  a slot-0 read apart.

**1.3 Guard toolkit** (before keyset).

**D15. Guard toolkit.** One toolkit in `pg-catalog`'s `fixture` feature (`crates/catalog/src/fixture/plan.rs`). The order is fixed: the toolkit (1.3) comes before keyset (1.5).

- **Files:** `crates/catalog/src/fixture/plan.rs` (new), and the existing ad-hoc EQP tests converted (for example
  `the_next_job_comes_off_the_queue_index`, `crates/catalog/src/queue.rs`).
- **Change:** `Plan::of` (EQP plus an opcode census, subprograms included); `assert_streaming`, `assert_temps`,
  `assert_bounded(allow)`, `assert_write_fanout`; `steps_of`; `with_billion_stats`. Every guard runs with no stats, and
  again with 1B-shaped stats.
- **Tests:** the toolkit's own, on crafted statements.

**1.4 Write discipline.**

**D18. WAL.** `journal_size_limit` 64 MiB. WriteBatch commits at a frame budget F = 16 MiB / page size (through `sqlite3_db_cacheflush` and CACHE_WRITE). The live WAL is read with a NOOP checkpoint, `(pnLog, pnCkpt)`: in NOOP mode SQLite takes no lock but reads the WAL index header, so the values are current across processes, and that read is the control input. The WAL hook's high-water is not: it only rises, misses other processes' commits, and a checkpoint never lowers it; it is a harness metric (§8). Before a background batch, while the live WAL is above WAL_CEILING = 512 MiB, a stoppable loop runs: (1) a PASSIVE checkpoint; (2) if `pnCkpt < pnLog`, readers still pin the WAL, so sleep 100 ms and go back to 1; (3) once the WAL is fully backfilled, new readers take read slot 0 and need no WAL frames, so only older readers can block a reset: a RESTART with a 50 ms busy budget, retried after a 100 ms sleep until it succeeds. Past a deadline the batch returns `Busy{until}` (D17) instead of writing past the ceiling. With every read under READ_TX_MAX (D31), the loop ends within about READ_TX_MAX once the backfill is done. Today `wal_autocheckpoint = 0`, and checkpoints run at the end of a writer's work and when a session save finds the WAL over its size (`Catalog::checkpoint_passive`, `checkpoint_if_wal_over`); those stay, and the batch ceiling adds the bound inside a long write. Batched commits are accepted (decided 2026-11-07).

- **Files:** `crates/catalog/src/batch.rs` (new), `crates/catalog/src/transaction.rs`.
- **Change:**
  - **Gate:** a FIFO ticket per catalog path, so lanes, the coordinator and services take the write lock in arrival
    order. Today's `Patience` loop retries BEGIN IMMEDIATE every 50 ms, which is not FIFO. (2026-12-18: the FIFO ticket gate is built, `crates/catalog/src/transaction.rs:19-23`, with `RETRY_EVERY` (50 ms) at `:41` and `YIELD_AFTER` (1 s) at `:95`. `Patience` now covers only the wait for SQLite's write lock after the gate, against other processes or connections the gate cannot see. The connection's busy timeout is `BUSY_TIMEOUT` (`crates/dbfile/src/lock.rs:14`), set before `SETTINGS` runs; see D3.) A waiter keeps its ticket until its turn. Two things end a gate wait, and no others: the connection's `busy_timeout` (`SETTINGS`, 5 s), and a stop set for the waiting thread, which cancels the wait. The caller then gets busy, and a gated caller skips on it (§2.5). A `Patience` deadline does not extend a gate wait.
  - **WriteBatch** opens lazily and commits at `rows`, at 250 ms, or when the transaction's frames reach F. Every 64
    driving rows it calls `sqlite3_db_cacheflush` and reads the CACHE_WRITE delta, which over-counts frames, so commits come
    early, never late. Bound: at most (F + 64·P + K) pages, about 26 MiB, with P (pages per row) pinned in 3.8 and K a
    constant for the pages the flush skips because they are in use (page 1 and pages under open cursors). P has one
    source: the constant 3.8's measurement pins is the one the bound uses. It replaces the fixed `WRITE_BATCH` counts
    (1,000 and 500).
  - **The flush and busy.** On a WAL database `sqlite3_db_cacheflush` inside a write transaction cannot return busy: the
    transaction holds the WAL write lock, and the log restart it may run turns a busy read lock into OK. On a
    rollback-journal database it can: the spill needs an EXCLUSIVE lock, waits up to the busy timeout while holding the
    write lock, and then returns busy. So `WriteBatch::new` refuses a main database that is not in WAL mode and a
    writable attached database in rollback mode (the rebuild's building file is one, D23), and a busy from the flush
    means "commit now", never an error that rolls back the open batch.
  - **Before each batch:** the WAL ceiling loop of D18, from the NOOP read, before `BEGIN` (the NOOP read fails with
    LOCKED inside a transaction). Foreground write transactions are exempt.
  - The lock yields for 2 ms after being held for 1 s.
- **Tests:** gate FIFO under 8 threads; commits at rows, age and frames; `set_rating` succeeds within 150 ms during a batch
  loop and while a reader holds a 5 s snapshot; a second app instance grows the WAL past the ceiling and this one waits;
  a reader holding a snapshot keeps the loop waiting, and its release lets the RESTART through; past the deadline the
  batch returns `Busy` and has written nothing; on a WAL file the flush inside `BEGIN IMMEDIATE` returns OK while
  another connection holds a 5 s snapshot; a rollback-mode database is refused.

**1.5 Keyset and subtree primitives.**

- **Files:** `crates/catalog/src/keyset.rs` (new), `crates/catalog/src/subtree.rs` (new), `crates/catalog/src/sql.rs`.
- **Change:**
  - `KeySeek`: NULL-aware multi-key seeks, plus a single-key form. Rule: exactly one bounded lower limit per indexed
    column.
  - `FolderPages`: the root's folders in `path_key` order, paged, through today's `under_root!` range. It replaces the
    `Vec` of folder ids (`folders_under`, `folder_ids_under`). (2026-12-18: both builders still exist. `folders_under` is at `crates/catalog/src/types.rs:159`, and `folder_ids_under` at `crates/catalog/src/removal.rs:656` wraps it. `discard_removal` calls `folder_ids_under` at `removal.rs:415`, so one production path still builds a `Vec`.)
  - `SkipMerge` over the folders a scan could not list (today the skipped set of `mark_missing` and `folder_failures`),
    with `reseed(cursor_path)`, O(depth) per reseed.
  - The `paged(read_page, apply_write)` driver.
- **Tests:** drains equal `ORDER BY` at page sizes 1, 2, 7 and 1024; SkipMerge equals the in-RAM skip set, including
  sibling, nested, UNC and drive cases, and after a reseed; no TEMP B-TREE.

**1.6 `pg-spill` and platform primitives.**

**D14. Spill.** A new crate, `pg-spill`: ExtSort, SpillQueue and SpillStack (mark and truncate), PagedFile, the name codec, ReorderSpill and ScratchRoot. Scratch lives on the catalog volume, and out of disk space is a typed error (Q4). There is **no RAM budget:** each user takes a fixed sort buffer (16 MiB by default, sized for speed), and nothing shares out or waits on memory. ScratchRoot keeps a **disk** reservation ledger, because disk is the resource that can run out. Why: a RAM share is a memory cap, which §1.2 rules out.

- **Files:** `crates/spill/src/{lib, extsort, spill, paged, codec, reorder, scratch}.rs` (new crate);
  `crates/platform/src/{file.rs (Staged, read_at and write_at), volume.rs (mount_root, detachable),
  process.rs (peak_private_bytes)}`; `crates/platform/src/usn.rs` and `token.rs` (new; the MFT plan's `crates/volume/src/usn.rs` becomes this, Q-N1);
  `crates/platform/src/dir.rs` (`probe_entry`, `first_call`).
- **Change:**
  - **ExtSort:** stable, fan-in 64, `merge_reduce` (its `reduce` must be associative, so a run can be reduced in any grouping), a fixed sort buffer per user (D14).
  - **SpillQueue and SpillStack** (`mark` and `truncate_to` in O(1)).
  - **PagedFile.**
  - **Codec:** 64 KiB blocks that decode independently. A frame record holds the name in WTF-8 or UTF-16LE (the shorter),
    front-coded against the previous name, a zigzag varint id delta, and the volume only when it differs. Worst case
    43 + 2·units B (2026-12-18: corrected from 27. The fixed parts are at most 43 bytes, and the aux value of row 1.6.11 adds 8 bytes when present; `crates/spill/src/codec.rs:16` states the bound); 8–20 B is an average for sequential names and close ids, not a bound (an NTFS reference keeps its
    sequence number in the top 16 bits, so sibling deltas often take 8–9 B). The caller may define flag bits of its own
    and one extra varint field per record (2026-12-18: and the aux value, 8 bytes when present, from row 1.6.11) (the walk's frames use them, 3.1), and a block can be closed at a frame count
    as well as at its byte size.
  - **ReorderSpill:** 64 MiB segments with live counts, plus a PagedFile offset table of 12 B per index.
  - **ScratchRoot** `<catalog>.scratch/`: a disk reservation ledger, checked against free space
    (`pg_platform::volume::space`) before any work, with priorities interactive > pass > maintenance, and the free space a claim must leave: pass 64 MiB, maintenance 256 MiB, interactive none. Every owner is named
    (SQLite temp, scan frames, journal runs, reorder, picker, tier-1, grid runs, tree generations, facet log). Startup
    sweeps owners that are not live.
  - **Staged** (write, fsync, rename).
  - **mount_root:** lexical: a drive, `\\server\share\`, or the library root on POSIX.
  - **detachable():** builds on the bus type and seek-penalty read in `pg_platform::drive` (USB, 1394, SD, MMC, Virtual,
    FileBackedVirtual), plus RemovableMedia and IOCTL_STORAGE_GET_HOTPLUG_INFO.
  - **peak_private_bytes:** a measurement for Phase 8, not a limit.
  - **USN platform** (Windows only; every other OS returns Unsupported; behind `trait Journal` with `Listing`, so a fake
    volume can stand in). The 2026-11-07 specification stands, except that the helper's journal reads are unprivileged (decided 2026-12-07). They go through
    the same `Journal` trait:
    - `JournalHandle::open(X:\)`: FILE_READ_ATTRIBUTES | SYNCHRONIZE, share RWD, BACKUP_SEMANTICS | OVERLAPPED.
    - `query()` → `{journal_id, first_usn, next_usn, lowest_valid_usn, max_usn, max_size, alloc_delta}`. Codes 1179 →
      NotActive, 1178 → Deleting, other → Unavailable.
    - `read(start, journal_id, end, each)`: READ_USN_JOURNAL_DATA_V1, ReasonMask !0, versions 2-3, through
      FSCTL_READ_UNPRIVILEGED_USN_JOURNAL (0x903AB) only; the privileged read is withdrawn (decided 2026-12-07). Fixed 1 MiB buffer. Safe
      parser (length bounds, alignment 8, V3 high id bits 0, USN strictly increasing, else Malformed). Codes 1181 →
      EntryDeleted, 87 → BadStart.
    - `wait_read` (overlapped, cancellable), `resize` (FSCTL_CREATE_USN_JOURNAL, elevated, keeps the id),
      `open_by_id` (`Live{end_of_file, last_write, creation, attributes, number_of_links}`; codes 87, 2, 3 → Gone; 5 →
      Denied), `links()`, `dir_path()`. Measured 2026-11-14 unelevated on C: (a prototype of the MFT plan's former
      journal pass, on the root's handle): a file ID with a wrong sequence number, older or newer, fails with 87, so a
      reused record never passes for the old file; `FileNameInfo` gives one link's path without the drive; and
      `FindFirstFileNameW`/`FindNextFileNameW` list every link.
    - `probe_entry(dir, name)`: a new directory handle per name, looping until an exact UTF-16 match.
    - `first_call(dir)`: `Lister::open` plus one listing call, the walk's own access check.
    - `access_projection()`: BLAKE3 over TokenUser, enabled and deny-only group SIDs except SE_GROUP_LOGON_ID groups,
      restricted SIDs, AppContainer SID and capabilities, the integrity SID, and the enabled state of SeBackup, SeRestore
      and SeChangeNotify.
    - `unpriv_selftest(dir)`: Verified, Filtered or Unsupported.
    - Collation (decided 2026-12-07): `collate`, `collation_key` and `is_table_independent` go. The 64K upcase table stays, shared
      with `CATALOG_SIZE_PLAN.md`'s `path_name_key`, which embeds a versioned table instead of the running OS's: use that
      one.
    - VolumeGuard: a `CM_Register_Notification` guard on the USN handle, not a message-only window (device notifications, decided 2026-12-07; the eject test is a double through the guard, plus one real capture).
- **Tests:** ExtSort equals a stable sort; SpillStack proptest with mark and truncate; codec proptest (non-UTF-8 names,
  unpaired surrogates, CJK, random 64-bit ids, block edges; 1M NTFS-like frames average at most 20 B); ReorderSpill
  deletes empty segments; the ledger refuses an oversize reservation before work starts and never sweeps a live owner;
  the USN platform tests of 2026-11-07 (parser vectors and fuzzing, real NTFS unelevated, probe_entry cases, links, the
  self-test on build 19045, the projection across logons, detachable on a VHD, a volume lock while a wait is armed).
- **Dropped:** the segment stack (only the borders CSV used it), ConcurrentReader (the pipeline's readers are tuned per
  drive, `docs/plans/ADAPTIVE_READERS_PLAN.md` (2026-12-18: this file was deleted in `89bd8f23` on 2026-11-28, so the link is dead; see line 441)), the RAM Budget, and `run_in_job`.

**1.7 pg-model shared types.**

- **Files:** `crates/model/src/{num.rs, ids.rs, grid.rs, path.rs, pdq.rs}`.
- **Change:**
  - **FolderCache:** an LRU of folder paths (8 MiB), replacing `WorkList`'s whole `BTreeMap` of folders.
  - **Numeric contract:** `Rank(u64)` (serde-transparent), `GlobalRow`, `ListEpoch`, `ItemRef{rank, epoch, file}`;
    `LayoutY(u128)` in 2^-32 px with `from_local` and `to_local`; `MAX_CATALOG_BYTES = 2^48` (u32 page numbers, page size
    at most 65536); `rank_to_qml`, `rank_from_qml`; `FileId::to_decimal` and `parse_decimal`.
  - **PDQ:** `PairKey`, `Band`, and the band partition of 0..=31 as a const assertion. `MIN_QUALITY` and `MATCH_DISTANCE`
    exist (`crates/model/src/pdq.rs`). The heavy threshold waits on 5.0. The four bands' edges are not fixed here: §5.0 sets them with the join that uses them. Until then the provisional edges are 0–7, 8–15, 16–22 and 23–31, and the const assertion checks only the partition.
- **Tests:** round trips at 0, 2^31 ± 1, 2^32 + 7, 2^46 and 2^48 − 1; `rank_from_qml` rejects NaN, infinity, fractions
  and 2^53; LayoutY associativity is exact.

**1.8 pg-jobs pipeline and progress.**

**D28. Ordered sinks.** A non-blocking spilling reorder buffer (`Order::Index{window_rows}`). There is no byte window: the RAM window is a row count, and rows past it spill (1.8). The pipeline carries the item through to the sink on every path.

- **Files:** `crates/jobs/src/{pipeline.rs, control.rs}`, `crates/model/src/progress.rs`, every pass crate's call
  (`pg_import`, `pg_thumbs`, `pg_borders`, `pg_crop`), `crates/wording/src/*`, `crates/wording/locales/en/text.ftl`.
- **Change:**
  - **A feed instead of a slice.** (2026-12-18: built as separate functions. `run_feed` (`crates/jobs/src/pipeline.rs:1260`) and `batched_feed` (`:2344`) end with `Ended` (`:1128`). `run` (`:1212`) and `batched` (`:2267`) keep the slice form, so `run(...) -> Ended` in the next sentence describes the feed function.) `run` and `batched` take a `Feed` that yields items in pages (a keyset cursor, 4.1),
    beside today's slice form for small lists. The pipeline reads the next page when its slots free up.
  - `run(...) -> Ended{Exhausted, Stopped, SinkStopped, FeedFailed}`, with an explicit shutdown order. Today `run`
    returns `Result<(), Failed>` and `batched` returns `(W, Result<(), Halt<E>>)`.
  - **The item travels with its result to the sink on every path,** including unread items and failed opens. `batched`'s
    flush already gets `Done = (&T, Result)`. A stop sinks the unstarted items as `Stopped` rather than dropping them, so
    a cursor can keep its position.
  - **`Options.order: Order::{Completion, Index{window_rows}}`.** In Index mode results inside the window go into a ring;
    the rest go to ReorderSpill, and workers never block. The head index is always admitted. A stop or Exhausted end
    flushes the held and spilled rows in index order. A sink returning false is final.
  - Control gains `lower_total` and `raise_total` (today only `begin`, `add` and `set_done`). (2026-12-18: `lower_total` and `raise_total` exist, at `crates/jobs/src/control.rs:767` and `:773`. What `Control` still lacks is `set_total`; `git grep` finds no such function.)
  - `PassPhase` (`pg_model::progress`, `crates/model/src/progress.rs:73`) already has `Upgrade`, `ScanJournal`,
    `AccessReprobe`, `Names`, `Pairing` and `Removing`. The tier-1 phases of 5.0 are not in it. The rebuild reports
    through `PreparingPhase` (below).
  - Messages: the passes and notices above. `PreparingCatalog` and `PreparingPhase{phase}` are `PassPhase` values (the
    progress channel: the preparation is transient, so it is not a notice); `PreparePhase` is `pg_model::progress`'s type.
  - **The preparation's producer** lands with 2.7.
    - The catalog opens before any window exists (`desktop::run` calls `app::open` before `QGuiApplication`), so a
      window that subscribes when it starts would see nothing.
    - `events::Bus` is the wrong carrier: it has per-subscriber queues and no replay.
    - The carrier is a `pg_jobs::Control` the caller owns: `desktop::run` (and `pg-driver`) makes the root `Control` and
      passes it to `App::open`, which hands an adapter to `Catalog::preparing(..).progress(..)`. Its `Watch` keeps
      the latest state, so a reader that comes late still sees the current phase.
    - The adapter begins `PreparingCatalog`, then a `PreparingPhase{phase}` per `PreparePhase`, ending the previous
      phase's guard.
    - `bytes(done, total)` sets both, so `Control` gains `set_total`: `begin` fixes the total before the copy's size
      is known.
    - `PassPhase::Rebuild` has no producer: the startup rebuild is `PreparingPhase{Carry..Swap}`. It is dropped
      unless a rebuild outside the startup is planned.
    The journal notices are deferred to 3.9, which produces them:
    (`JournalInactive`, `JournalWrapped`, `JournalBaseWrapped{needed}`).
- **Tests:** paged items are read once, in grant order; one 500 ms-slow head among 10^5 fast items: RAM holds at most
  `window_rows` results, the spill is deleted afterwards, sink indices strictly increase, workers stay busy; a run of
  failed opens with window 1; a stop during 10^6 empty fetches ends within one fetch; no sink call after a false;
  FeedFailed comes after the in-flight sinks.

**1.9 Lease helper.** Replaced by D16: a new lease kind reuses `crates/catalog/src/lease.rs`.

### Phase 2: Schema, rebuild, upgrade and startup

**2.1 Baseline objects** (edits to `crates/catalog/src/baseline.sql`; 2026-12-18: the baseline is frozen at version 1 (`baseline.sql:3`), so a new table, column, index or trigger is a migration in `schema::MIGRATIONS`, not an in-place edit).

**D7. `analysis_removed`.** Today `analysis_removed` sets `pending = 1` and `borders_due = 0` (the file's borders go with its analysis, `baseline.sql:566–569`), and `analysis_removed_stamp` stamps `changed` (`crates/catalog/src/baseline.sql`); `seq` comes from `files_pending_stamp` when pending goes from 0. One definition for every removal path.

**D8. `pending` stamping.** `pending` becomes 0, 1 or 2, where 2 is "stale since an Upgrade Pass A" (2.5). Writers set `pending` only. Today `files_pending_changed` recomputes it, and `files_source_changed` stamps `seq` and `changed` on size, mtime, content_gen, turns or missing changes. `files_pending_stamp` (built: AFTER UPDATE OF pending, WHEN old = 0 AND new ≠ 0) stamps `changed` and `seq`. Upgrade Pass A suppresses those stamps (`files_pending_stamp` and `files_borders_stamp`) through an in-transaction `counts.bulk` flag. Every CASE test reads `pending <> 0`. The 2026-11-07 `pend_batch` duties are moot (D25).

**D24. Uniqueness.** Every UNIQUE or PK constraint on a large rowid table becomes a named unique index, and every FK child column is indexed, both enforced by lints. Today's inline constraints: `folders` `UNIQUE(id, mid)` and `UNIQUE(parent_id, name_key)`, `directories` `UNIQUE(volume, file_ref)`, `volumes.serial`, `roots.folder_id`, `root_removals.folder_id` and `folder_failures.folder_id` (all UNIQUE), `file_failures(file_id, pass)`, `notices.key`, `file_writes PK(file_id, kind)`. The file identity (`files_identity`) and `folders_path_key` are named indexes. Only the large tables need it (`files`, `folders`, `file_failures`, `file_writes`). Why: the rebuild's ordered merges drop and recreate them.

**Root scope.** `folders.path_key` leads with the volume's serial (8 bytes, big-endian), then the place's path key (`PathRules::location_key`, `crates/model/src/location.rs`), so `under_root!` is volume-exact and case-exact as the rules define; a reader that ranges over a drive-free key to mean "under a root" adds the `under_root!` folder test (`files.order_key` is gone: names and their keys live on `links`). **D9. Root scope: moot.** A root is (volume, path inside it) after the MFT plan's step 1, and `under_root!` is a volume plus a key range (§4).

- **files:**
  - `borders_due INTEGER NOT NULL DEFAULT 0` (0, 1 or 2) moves here from `analysis`, with
    `files_borders_due(volume, file_ref & 0xFFFFFFFFFFFF) WHERE missing = 0 AND pending = 0 AND borders_due = 1`, in the
    form of today's `files_to_import`. `analysis.borders_due` and `analysis_borders_due` go.
  - A flip of `borders_due` to 1 is a change of the file: a trigger stamps `changed` and `seq`, which the borders cursor's snapshot reads (D6). The file is then also a thumbnail candidate; the thumbnail merge finds its source unchanged and decodes nothing.
  - `pending` is documented as 0, 1 or 2 (D8). `files_to_import` stays `WHERE missing = 0 AND pending = 1`.
  - `UNIQUE(volume, file_ref)` becomes the named index `files_identity` (D24).
  - `files_present_order(volume, file_ref & 0xFFFFFFFFFFFF) WHERE missing = 0`. The earlier `files_present` (keyed by
    `folder_id`) and `files_order` (keyed by `order_key`) are gone, so neither served the (volume, place) walk.
  - `files_unpaired(folder_id) WHERE unpaired = 1`, for the `unpaired_with_data` count (3.2), joined to the root's links.
    As built, the index is on `files(id)` instead (`files_unpaired ON files(id) WHERE unpaired = 1`, `baseline.sql:514`, read by
    `pair.rs:522–526`). The `folder_id` key does not exist (`files` has no `folder_id`).
  - `hashes_due INTEGER NOT NULL DEFAULT 0` replaces the `hashes_owed` table, as `borders_due` replaced
    `analysis.borders_due`, with `files_hashes_due(volume, file_ref & 0xFFFFFFFFFFFF) WHERE missing = 0 AND pending = 0
    AND hashes_due = 1`:
    - Every writer of `hashes_owed` sets the flag instead (`writers.rs`, `queue.rs`, `work.rs`, `query`, the rebuild).
    - An analysis delete clears it, as the cascade did.
    - A flip to 1 stamps `seq` and `changed` (as `files_borders_stamp` does), so the cursor's S0 rule (D6) holds.
    - `counts` gains `hashes_due`.
    - The rebuild and the Upgrade carry the old table into the flag; the table goes.
  - `name_key BLOB NOT NULL` on `links` (2026-12-18: names live on `links`), computed in Rust from `name` by the current key algorithm, replaces the expression in
    `links_mn` (`path_name_key(name)`, `baseline.sql:487`; `files_mn` is gone), which becomes an index on the column. The key step (2.5) then rewrites a
    column in pages. Today a key-version change leaves the expression index inconsistent with its function until a
    one-transaction `REINDEX` (`REINDEX links_mn`, `upgrade.rs:612`; likely `SQLITE_CORRUPT_INDEX` on any delete that touches it before then; needs a
    test).
- **links** (from the MFT plan's step 1): the `links` table is in place (`baseline.sql:391`, with `links_mn`, `links_fm`,
  `links_name` and `links_file`). Missing: `links_present(folder_id) WHERE` the file is present, for the tree and the
  removal's pages (the present-link index is `links_fm`, `baseline.sql:490`); and `links_order`, the grid's name order
  (`links_mn`, `baseline.sql:487`, serves it).
- **folders:** `present` (a count of present links, maintained by the `folders_present_*` triggers, `baseline.sql:858–871`)
  is in place (`baseline.sql:324`). `folders_shown` does not exist (no column). The path key UNIQUE is the named
  index `folders_path_key` (`baseline.sql:444`). The MFT plan's step 1 adds `volume`, `file_ref`, `parent_id` and the
  path inside the volume: `volume` (`baseline.sql:319`), `parent_id` (`:316`) and `path` (`:320`) are in place, and
  `file_ref` is not a `folders` column. The file reference is on `directories` (`baseline.sql:336–341`, `UNIQUE(volume,
  file_ref)`), which `folders.directory_id` names.
- **file_writes:** `parked_folder`; `file_writes_next` is replaced by `file_writes_ready((temp IS NULL), attempts, queued)
  WHERE attempts < 5 AND parked_folder IS NULL`, `file_writes_failed(queued, file_id, kind) WHERE error IS NOT NULL` and
  `file_writes_parked(parked_folder) WHERE parked_folder IS NOT NULL`. New tables
  `write_parked_roots(root_id PK, folder_id UNIQUE, recheck_at, state)` and
  `write_parked_folders(folder_id PK, root_id, recheck_at)` with an index on `(root_id, recheck_at)`.
- **scans:** `kind` (0 walk, 1 journal) and `usn_state BLOB` (3.9). A pairing continuation (3.2) is open under the resume guards (decided 2026-12-07): it lives
  as long as the lane's connection, which a restart does not keep, so its durable form is to be specified with the resume guards. `root_key` (the rules' `path_key` of the root) with an index, so a removal deletes a
  root's scans by key range (3.4). `finish_scan` deletes the root's earlier finished scans, so the table holds one row
  per root plus the scans in flight; nothing references `scans`, and `folder_refused` reads only `max(id)`.
- **root_removals:** `cursor` (the hide and delete steps' watermark, 3.4), and `discard` (0 or 1: the user discarded the
  kept writes, so the drive deletes every row, 3.4).
- **thumb_forget(id INTEGER PRIMARY KEY AUTOINCREMENT, file_id, kind):** the pairing's outbox (3.5), on disk, written in
  each pairing batch's transaction. NOT_CARRIED.
- **bulk_walks(kind, volume, gen, ref, id, PRIMARY KEY(kind, volume)):** the bulk walk's frontier per kind and volume
  (4.1), bounded by the volume count. It replaces the `bulk_walk_*` meta keys.
- **files:** `own_from`, `own_usn` and `content_gen`, from the MFT plan (3.9, Q-N1).
- **USN journal tables** (3.9; all of them land in MFT build step 1, decided 2026-12-07): `usn_builds`, `usn_volumes`, `usn_roots`, `usn_entries`, `usn_stale`, `usn_wake`, and
  scratch `usn_drop` and `usn_scope`, as specified on 2026-11-07, minus every `file_seen` and floor column. Changed by
  the links model: `usn_dirs` becomes `folder_journal(folder_id PK → folders, state, error, entries, media, reparse_files, cloud_entries)`, a side
  table of the folder row each directory now has (its ref and parent are the folder's own columns; `counted` and `wkey` are
  dropped: the census is derived from rows); `usn_entries` loses kind 1 (multi-link), since links are rows; the census is derived from rows, not
  stored: the census is derived from rows. `usn_roots` has one row per root and volume (pairing rule C) and keeps only a non-authoritative estimate snapshot; `usn_volumes` loses
  `collation_ok` (collisions are detected, not gated). The frontier table (the resume guards) is a journal table too. Every journal table is
  NOT_CARRIED.
- **Grid:** `files_log(seq PK, id, what)` (7.1), where `id` names the link a grid entry is.
- **PDQ:** `pdq_indexed(seq PK, file_id UNIQUE)`, the store order of the on-disk index, and the tables of 5.0.
  `pdq_pairs` gains `CHECK(distance BETWEEN 0 AND 31)`. `pdq_near(file_id PK → files CASCADE, n)`.
- **Dups:** `hash_runs(kind, hash, total, present, present_xor, PK(kind, hash)) WITHOUT ROWID`. Group tables are deferred with M3 (Q-N2).
- **Shared:** the `counts` row (D22): files, present, pending, borders_due, analyzed, failed, failed_retryable, writes,
  writes_failed, writes_left, band_0 to band_3, the identity counters, the per-family recount cursors, and `bulk`. `failed_retryable` counts the import failures whose retry is set (2026-12-18: the import total does not read it; line 1156 says it is not added). `writes_left` is the write queue's count, which `drain_queue` reads. `stale` and `borders_stale` count the present rows with `pending = 2` and with `borders_due = 2` (the bulk walk's work, 4.1); `hashes_due` the present, imported rows owed hashes.
- **Meta seeds:** `view_epoch`, `log_horizon`, `thumb_epoch`, `upgrade_<step>` per D20 step, and `built_token` (the
  rebuild's token, D23; NULL outside a rebuild's Finish). Every key is seeded and never added or deleted at run time.
- **Triggers:** grid (`links_removed_log`, `links_listing_changed`, `analysis_cut_stamp`, `analysis_listing_changed`, `files_listing_changed`); D8's
  `files_pending_stamp`; `folders.present`; `pdq_indexed_removed`; dups (`hash_runs` and `pdq_near` upkeep, band
  counters); counters (14 `counts_*` triggers, each gated by its family cursor); the USN wake triggers (3.9).
- **Exit triggers** (the bulk walk's correctness, 4.1). A flag-2 row whose key moves can land behind the walk's
  frontier, where the walk never returns: `take_identity` rewrites `volume`, `file_ref` and `missing` on a kept row,
  and a save-over keeps size and mtime, so `files_pending_changed` does not fire.
  - Import: `AFTER UPDATE OF volume, file_ref, missing ON files WHEN old.pending = 2` sets `pending = 1` and stamps
    `seq`. The stamp also keeps the current run from yielding the row twice (D6).
  - Borders: the same `WHEN old.borders_due = 2`, firing on `pending` as well. `files_pending_changed` can set pending
    back to 0 when the size returns to its old value, without the analysis writer.
- **The write-queue unpark trigger** fires on any change the catalog sees for the file: `folder_id`, `name`, `missing`,
  `file_ref`, `size`, `mtime` (its links, since the catalog model landed, §1.2). It sets `parked_folder = NULL, attempts = 0`. Today three triggers unpark a file's writes: `files_unpark_writes` (on `files.missing`), `links_unpark_writes` (on `links.folder_id`) and `links_unpark_writes_new` (on a link INSERT), each run only when a parked write exists (migration v4). None of them resets `attempts`, so a job that failed five times is never retried
  (4.3).
- **Classes:** CARRIED and NOT_CARRIED cover every table (`crates/catalog/src/rebuild.rs`). Tables added since 2026-11-07
  that need a class: `pairs_owed`, `placeholders`, `folder_failures`, `ledger_ack`, `file_ratings` and `border_marks` (all CARRIED already; `placeholder_marks`, v2, is NOT_CARRIED, and `deferred_ddl`, v3, is TRANSIENT). `thumb_forget` and `bulk_walks` do not exist yet (`scan_leases` is TRANSIENT). SMALL_TABLES: meta, session, views, roots, root_removals, scans,
  usn_builds, usn_volumes, usn_roots.
- **Tests:** `CARRIED ∪ NOT_CARRIED ∪ TRANSIENT == tables`; the seeded key set; lints (autoindexes only on SMALL_TABLES;
  every FK child column indexed; no upsert on analysis; no OR REPLACE on files or file_writes); each partial-index
  `INDEXED BY` text prepares.

**2.2 Catalog rebuild: chunked, resumable, crash-safe.**

**D23. Rebuild protocol.** Move aside at Start into rollback-journal mode (refused if the file is in use). Manifest plus owner heartbeat. Chunked copy with FKs off. Indexes from exact text. Ordered FK merge. Derived state from sequential merges and ExtSort. Classified errors with corruption salvage. Swap by a built token: a random 128-bit value the manifest records and Finish writes into the built file's `meta`. A file index or size and mtime would not do: FAT's index can change on the rename itself, SMB ids may be absent, ReFS needs 128 bits, Linux `st_dev` changes across a reboot, and a copy keeps mtime. The `Rebuilt` notice stays as today (posted once by `App::open`), and the manifest decides it. Why (§5): the change counter protects the kept file.

- **Files:** `crates/catalog/src/rebuild.rs` (today `CARRIED` and `TRANSIENT`, with the state machine; `carry_rows_oracle` and `copy_tables_oracle` are the `cfg(test)` oracles), `crates/catalog/src/core.rs` (the
  preparation), `pg_dbfile` (`move_aside`), `crates/platform/src/{sqlite.rs, file.rs}`, `docs/plans/DATABASE.md`.
- **Change.** A state machine driven by `<catalog>.rebuild`, a manifest written by Staged: the build digest, the reason,
  the kept base name and the building path, the kept file's change counter and size, the built token (D23), and the
  phase and counts. Phases Start → Copy → Index → Verify → Derive → Finish → Swap; each step is one transaction on
  `.building` that also writes its progress row.
  1. **Detect.** In the preparation, under `pg_dbfile`'s lock: if a manifest exists, resume (a different digest restarts
     at Copy); otherwise run `classify`.
  2. **Start.** Checkpoint the old file (TRUNCATE, busy = 0). `PRAGMA journal_mode = DELETE` must return `delete`, which
     succeeds only when no other connection is open; otherwise the result is "catalog in use" (deviation h). Check free
     space (step 9). Choose the first free `.replaced[.n]` base, record it, rename the main file. A foreign file at the
     path gives `RebuildBlocked{path}`.
  3. **Connections.** Building: `journal_mode = DELETE`, `synchronous = FULL`, `locking_mode = EXCLUSIVE`, foreign keys
     off. Cache 64 MiB for Copy, Verify and Derive; 128 MiB for Index. Source:
     `ATTACH attach_uri(kept, Ro) AS carried`, 16 MiB. Kept integrity (no WAL, no hot journal, change counter and size
     unchanged) is checked at every resume, phase boundary and error, and before Swap; otherwise `KeptChanged`.
  4. **Copy.** Each CARRIED table, in `CARRIED` order, in batches of at most 100k rows, as appends.
     - Every rowid table is read by `rowid`, including those with a composite primary key (`file_writes`, `meta`,
       `temp_leftovers`). Reading them by their key would go through the kept file's autoindex, so a damaged index
       the rebuild throws away anyway would fail the copy. Only the WITHOUT ROWID tables (`border_sides`,
       `pdq_pairs`) are read by their leading key.
     - Today's per-table conversions (`CARRIED`'s specs) run inline. `pdq_pairs` is filtered to
       `distance BETWEEN 0 AND 31`.
     - The reads that today take a whole table in one statement (`copy:borders` over `carried.analysis`, the
       `volumes` step over `carried.files`) become converted columns of the batched copies, so salvage (step 8)
       covers them.
     - **Keys** run before any table that names a folder is copied, not after the copy (built, 2.2.11). Before, `copy:keys`
       ran after it, in one transaction with every index dropped: `folder_holder` scanned `folders` once per folder,
       and `UPDATE links ... WHERE folder_id` scanned the links once per folder (O(F²) + O(F·N), not stoppable; a
       14.8M-link catalog spent 2.45 s per folder on it, 18 hours for 27k folders). Now (`rebuild/folders.rs`):
       - `path_key` and `mid` are computed in id pages (`copy:keys`), each page its own transaction, resumable through
         `rebuild_cursor`; `mfolders` is filled through its unique key as they go.
       - One grouped read of `folders` by `path_key` finds the folders that share a key (`copy:merge`): each group is
         kept as its lowest id, and the others go into `rebuild_folder_map(dropped, kept)` and are deleted.
       - `folders_path_key` is made then, ahead of the Index phase, and the tree is linked in id pages through it
         (`copy:tree`); the merged folders none is in are deleted.
       - The tables that name a folder (`folders::FOLDER_NAMERS`: `links`, `scans`, the one-row-per-folder tables, and
         `file_writes.parked_folder`) are copied after, in the second pass: each row's folder through the map, `mid`
         from it, so `links` is written once.
  5. **Index.** One saved index per transaction, from its exact text.
  6. **Verify.** For each FK child, in `CARRIED` order (parents before children; not by table name), a paged,
     resumable, ordered merge over the child's FK index, which step 5 has built. An orphan whose parent key falls in a
     range dropped by salvage (`rebuild_dropped`, step 8) is deleted and counted, level by level down the cascade. Any
     other orphan is a data error.
  7. **Derive.** `folders.present`, the `counts` row, `hash_runs`, `pdq_near` and the bands, by sequential merges and
     ExtSort. Derived state is recomputed from rows, never carried (deviation d).
  8. **Errors.** Environmental (FULL, IOERR, CANTOPEN, stop, NoSpace, KeptChanged): Err, and the manifest is kept. Data
     (UNIQUE, FK, CHECK, NOT NULL): `Carried::Nothing`, as today, after a `quick_check` of the kept file's table
     b-trees: damaged pages can return bad rows without `SQLITE_CORRUPT`, and those rows fail a constraint. A failed
     check makes it corruption. CORRUPT or NOTADB with an unchanged counter: retry once, then salvage.
     - **Which file.** The failing range is probed read-only from `carried` alone. If the probe reads cleanly, the
       building file is the damaged one: the copy restarts, nothing is salvaged.
     - **Salvage.** Today one bad page empties the catalog (`restart_without_rows`). Bisecting key ranges cannot get
       past a damaged interior page: every key below it is reachable only through it, and the rows of an unreadable
       range cannot be listed. Instead, step by `rowid > ? ORDER BY rowid LIMIT 1`. On a failure, gallop ahead
       (p+1, p+2, p+4, …) until a seek succeeds, then binary-search back to the first readable key: O(log keyspace)
       seeks per damaged region, and O(log) state.
     - **Records.** Each skipped key range goes into `rebuild_dropped(table, lo, hi)` in the building file, which
       Verify reads. A range's row count is unknowable, so the report names ranges, not rows. The notice carries
       their count and the first few ranges, and names the kept `.replaced` file for manual recovery.
  9. **Free space.** Needed = Σ remaining outputs + 2 × the largest remaining index + 1 GiB, checked at Start, at each
     phase and at each resume.
  10. **Finish.** `locking_mode = NORMAL`; one transaction for meta, `view_epoch += 1`, `log_horizon`, `built_token`
      (the manifest's token), the `counts` row, and the triggers from their saved text.
  11. **Swap.** Rename, then delete the manifest. On a resume, the file at the path is opened with
      `mode=ro&immutable=1` (no journal handling, no writes) and its `built_token` compared with the manifest's: equal
      means the swap was made; different, or not openable, is `RebuildBlocked`. Size and time are kept only as a
      diagnostic. The `Rebuilt` notice is posted as today.
  12. **Cancel.** The preparation's progress (`crates/catalog/src/progress.rs`) gains `stopped()`, checked between
      crash-atomic steps (each batch, each index, each verify page, each copy chunk). A stop returns
      `Error::Cancelled` and keeps the manifest, so the next start resumes (2.7).
- **Deviations** (§7 Q-D): (a) the catalog path is absent during the build; (b) the kept file is left in rollback mode;
  (c) environmental failures are resumable, where today they give an empty catalog; (d) derived counters are recomputed;
  (e) a crash between the move and the rename no longer empties the catalog; (f) a foreign file gives RebuildBlocked;
  (g) the Rebuilt notice is shown at least once; (h) "catalog in use" is refused; (i) a data error's text can name a
  different first violation; (j) corruption is salvaged by range: the rows of a damaged region are lost, reported as
  key ranges, and their children are deleted with them.
- **Tests:** the oracle at batch sizes 1, 2, 7 and 100k (full dumps, the schema set, the derived oracles); `fail_after(n)`
  at every commit, manifest write and rename; a half-done move resumes; a child-process kill resumes; an orphan or
  duplicate gives Nothing; FULL keeps the manifest; a write to kept gives KeptChanged; a corrupt table page is salvaged
  with every readable row kept and its range reported; a corrupt interior page; a corrupt index of a table copied by
  rowid does not fail the copy; a damaged building file restarts the copy; orphans of a dropped range are deleted;
  the keys step on a catalog of folders with merged keys equals the oracle and runs in pages; a resume after the swap
  finds its token, and a foreign file at the path gives RebuildBlocked; after Swap there is no journal; after a rebuild
  an NTFS root's next scan walks; scale: flat heaps, temp at most 2.2 × the largest index, no WAL.

**2.3 Post-freeze migration machinery.** Built when the first release makes `RELEASED` non-empty, or earlier if 7.17 is
built (it needs Shadow).

**D1. Schema route.** Until the first release every schema change is an edit to `crates/catalog/src/baseline.sql` (2026-12-18: out of date. The baseline has been frozen at version 1 since `2d4cdcc0` (2026-12-08), `crates/catalog/src/baseline.sql:3`, and every change after it is a migration in `schema::MIGRATIONS` (`crates/catalog/src/schema.rs:108`, `v2_placeholder_marks` to `v7_folder_roots`). `CATALOG_SCHEMA_VERSION` is 7 (`crates/model/src/versions.rs:67`). `RELEASED` is still empty (`crates/catalog/src/classify.rs:12`).); a catalog of another layout takes `classify`'s `RebuildCarry`, or is made again (§1.2). After the release, `MIGRATIONS` gains `Step` kinds for large tables: `RebuildTable` (exclusive), `Shadow` (an online access path) and `Upgrade` (an online recompute or recount), beside today's `Sql` and `Rust`. A guard test refuses `CREATE INDEX` on `LARGE_TABLES` in migrations. Why: the one-coordinated-edit-then-freeze reason of 2026-11-07 is gone with the migration chain, and `files.last_scan`, whose FK forced a 12-step rebuild, no longer exists.

- **RebuildTable** (exclusive, in the preparation, behind the startup window): the first transaction sets
  `user_version = (1 << 30) | (V + 1)` so older builds refuse; batches copy into `T__new` and delete from T; then rename,
  indexes from exact text, the FK merge, views and triggers, and the flag cleared. Other processes get `Migrating`.
- **Shadow** (online, an Upgrade step): `sh_<name>` (WITHOUT ROWID) plus `sh_<name>_log`; phase R (short snapshots,
  in-RAM chunk sorts, fsynced run files), phase M (K-way merge-append through WriteBatch), phase L (replay the log; ready
  in the same transaction). `difference_allowing(names)` keeps `mismatch()` None while configured shadows exist.
- **Tests:** RebuildTable(files) equals a reference at batch sizes 1, 7 and 100k; `fail_after` at every commit; an
  older-build fixture refuses and its file is byte-unchanged; Shadow equals `SELECT key, id ... ORDER BY` under
  concurrent writes and kills; `set_rating` stays within 150 ms.

**2.4 Writers adapted to the new columns.**

- **Files:** `crates/catalog/src/writers.rs`, `crates/catalog/src/pair.rs`, `crates/catalog/src/work.rs`, the fixtures
  (`fixture/raw.rs`, `fixture/state.rs`), `tools/shots/fixture.py`.
- **Change:**
  - **AnalysisWriter:** `borders_due` goes to files. `store_failure` clears `borders_due`. A hash store assigns the
    `pdq_indexed` seq when quality is at least `MIN_QUALITY` and a dihedral exists (not built: `pdq_indexed` does not exist yet; §5.0).
  - **BordersWriter** cut and crop source move to files.
  - **ScanWriter** (plain INSERT plus guarded UPDATE by id, and displace): `folders.present` follows through its triggers.
  - **mark_pending** sets `pending = 1` only (the D8 trigger stamps).
- **Tests:** the existing suites; `each_user_visible_change_names_its_file`, extended and schema-derived, so every
  view-visible column has a stamping trigger; the dups trigger proptests.

**2.5 Upgrade: version recomputes off the preparation, exact reads.**

**D20. Version recomputes.** They become Upgrade steps. `prepare` writes the new mark and step keys in O(1). Pass A rewrites the flags in id order with no index writes (tri-state flags). Every reader goes through cursor-relative `pending_now!` and `taken_now!`, so it is exact. Fixed seeded step keys. The steps: import, borders, taken zone, pairing (`owe_pairs_again`), key algorithm (`recompute_keys`), thumbnails, and held extensions (`mark_unheld_missing`).

**D32. Gates.** `Catalog::gate(Need)` is checked inside the catalog API (the work lists, crops, pairing), never in callers.

- **Files:** `crates/catalog/src/{lifecycle.rs, upgrade.rs (new), work.rs}`, `crates/query/src/lib.rs` (`status_sql`, the
  taken conditions and sort key), `crates/library/src/coordinator.rs` (the Upgrade service), `crates/driver`.
- **Change:**
  - **The preparation.** In one IMMEDIATE transaction, compare each version mark (import, borders, taken zone, pairing,
    key algorithm, thumbnails, held extensions, counter families). For each that differs, write the new mark, set the
    step key to its start phase, and for import bump `thumb_epoch` and reset the import's `bulk_walks` rows (a delete,
    bounded by the volume count, plus a bump of their `gen`, 4.1). Cost O(volumes).
  - **The Upgrade service** runs the steps in id-keyset batches through WriteBatch, under a lease kind for exclusivity
    between app instances (D16).
  - **Import Pass A:** `UPDATE files SET pending = CASE WHEN <stale> THEN (CASE WHEN missing = 0 AND pending <> 1 THEN 2
    ELSE 1 END) ELSE 0 END ...`, with `counts.bulk = 1` inside the transaction. No index writes, no seq or changed stamps. Flag 2 rows return to 1 through the exit triggers of §2.1 (a key change or a missing flip) and through the bulk walk's second stream (§4.1), which is the only return for a row that is stale by version alone. The plan has no second pass.
  - **The gate for flag-2 rows** opens when Pass A ends (phase 0 done), not when the step is idle: from then on the
    stream serves them, and the step is done once `counts.stale` (and `borders_stale`) reach 0.
  - **Retiring Pass B.** The code's stand-in (`upgrade.rs`, phase ≥ 1) goes once the stream is built. A catalog
    stored at phase 1 or later is read as idle: Pass A is complete, and the stream returns the remaining rows. A
    fixture stored at phase 1 tests this.
  - **Borders Pass A:** missing rows and rows with pending ≠ 0 get `borders_due = coalesce(has_borders, 0)`; present rows
    with pending = 0 go to 2 or 0.
  - **Taken step:** batches over the taken index; the zone fingerprint is re-read each batch.
  - **Pairing step:** `owe_pairs_again` in pages (an INSERT into `pairs_owed` per picture page).
  - **Key step:** `upgrade::keys` (`upgrade.rs:599`) in folder-id pages, holding one page of folders; its `#[cfg(test)]` oracle is `recompute_keys_all` (`upgrade.rs:750`)
    pages by id, and each folder's keys come from its own stored path, not its parent's, so paging by id is sound;
    each batch commits with its step key, so a resume is idempotent. The step then rewrites `links.name_key` (2.1.25; 2026-12-18: the key is on `links`) in
    id pages, one transaction per page. Reads of the name order go through an exact macro until it finishes,
    `CASE WHEN f.id < ?c THEN f.name_key ELSE <name key of f.name> END`, as `pending_now!` does. That removes today's
    `REINDEX links_mn` (2026-12-18: `links_mn` is the index; `files_mn` is gone), one transaction over the whole name index that holds the write gate and cannot stop.
  - **Held-extensions step:** `mark_unheld_missing` per row, paged (D10).
  - **Count steps:** per-family recounts (2.6). **Shadow steps** (2.3, 7.17).
  - **Gates (D32):** `Catalog::gate` returns `UpgradePending{steps}` from the import, hashes and borders lists (import,
    borders), crops (import, borders) and pairing (import, pairing). Scans, removals, thumbnails and writes are not gated.
  - **Exact reads.** `pending_now!(f)` = `CASE WHEN f.id < ?c THEN f.pending <> 0 ELSE <stale_of!(f)> END`, and
    `taken_now!(a)` likewise. Every reader of these values uses them, and a grep guard enforces it.
  - **Driver:** `pg-driver run` waits for the steps its passes need.
- **Deviations:** ungated passes may run before the steps finish (ordering only); the status line shows upgrade progress
  instead of counts; a process time-zone change during a taken step restarts it (impossible on Windows).
- **Tests:** the oracle (today's statements) at batch sizes 1, 7 and 100k, with stops and re-bumps; keys mismatch-free
  at every stop; the preparation is O(1) on 1M rows; gates fire inside the API; exact-read proptest: status filters, the
  taken filter and sort, and the grid list equal an instant full recompute at every cursor position under concurrent
  writes.

**2.6 Counters and status.**

**D11. Duplicate derivation.** The identity counters derive from `hash_runs`, and all counters live in the `counts` row. Group tables are deferred with M3 (Q-N2).

**D22. Counters.** One seeded `counts` row: status, work totals, write queue, PDQ bands, identity. Each family has its own recount cursor, `2^62` when idle. Present pairs = Σ bands. A definition change is an Upgrade recount step.

- **Files:** `crates/catalog/src/baseline.sql` (triggers), `crates/catalog/src/lookup.rs` (`status`),
  `crates/catalog/src/queue.rs` (`writes_remaining`, `left_to_write`), `crates/catalog/src/work.rs` (totals),
  `crates/writeback/src/lib.rs` (`drain_queue`), `crates/driver`.
- **Change:**
  - Triggers keep the `counts` row exact under INSERT, upsert, REPLACE (analysis, through BEFORE INSERT) and cascades
    (files BEFORE DELETE subtracts first). Each adjusts only when its row key is below its family's cursor.
  - `status()` reads one row instead of 8 `count(*)`, and still runs one `count(*)` over `present_pdq_pairs` until the band counters exist (2.6.7).
  - **Per-folder present counts (new, from the 2026-12-01 measurement).** `folders` gets a `present` column that the same
    triggers keep exact: a links INSERT adds one to its folder when `missing = 0`, an UPDATE of `missing` or `folder_id`
    moves it, and a DELETE subtracts (the count is of links, not files: `folders_present_insert`, `folders_present_move`
    and `folders_present_delete`, `baseline.sql:858–871`). The folder tree reads `folders.present` (559,138 rows) instead of grouping the whole
    files index (`FOLDER_COUNTS`; its 53.6 s cold figure is from an earlier whole-files query). Counts are exact, so the tree shows the same numbers.
  - `drain_queue` reads `counts.writes_left` instead of `writes_remaining()` per job.
  - Totals: borders total = the roots' `borders_due` count and import total = the roots' `pending` count (both summed over the root sets), read with S0
    in the cursor's first transaction; `counts.failed_retryable` is not added (Status 2.6.5).
- **Tests:** a proptest against `old_status` (`cfg(test)`) after every step; pin tests for upsert and REPLACE trigger
  semantics; recount one family while others write; VM steps for `status()` are O(1); golden `pg-driver status` output.

**2.7 Startup off the GUI thread.**

**D36. Startup.** `prepare` is O(1) except for a rebuild, a migration (which first copies the file aside) or a vacuum. A rebuild runs on a worker behind a stoppable progress window. The cache's heal leaves the open (4.5).

- **Files:** `crates/desktop-core/src/app.rs`, `crates/desktop/src/{lib.rs, preparing.rs (new)}`, `crates/desktop/qml/Preparing.qml` (new),
  `crates/desktop-media/cpp/gpu_device.cpp`, `crates/app/src/app.rs` (`App::open`), `crates/library/src/lib.rs`
  (`open_catalog`), `crates/catalog/src/progress.rs` (a cancel), `crates/driver`.
- **Change:**
  - `run()` starts the GPU device and the Qt app and makes the root `Control` (1.8), then spawns the open worker: the
    preparation (reporting to that `Control`), the cache's open (without the heal, 4.5), `Point::start`,
    `Inbox::start`, the pools, the reader and the start reads. `App::open` blocks on all of these today, not on the
    preparation alone.
  - Within 300 ms it proceeds as today. Otherwise it loads `Preparing.qml` in a separate engine and shows it. The
    window reads `Control::snapshot` through `on_change`, queued to the Qt thread, not through the lane model.
  - Close or Quit sets the `Control`'s stop, which the preparation checks between crash-atomic steps (2.2 step 12);
    the next start resumes.
  - The driver prints the same snapshots to stderr.
- **Tests:** a slow stub preparation shows the window after 300 ms; cancel exits within 100 ms; one `show_windows` over
  Main's roots; a fatal error shows today's message; `tst_preparing.qml`.

### Phase 3: Scanner and pairing

**Files:** `crates/scan/src/{lib.rs, sink.rs (new), order.rs (built in 8689275a), journal.rs (new)}`, `crates/platform/src/{dir.rs,
usn.rs (new), token.rs (new)}`, `crates/catalog/src/{roots.rs, pair.rs, removal.rs, subtree.rs, usn.rs (new)}`,
`crates/testkit/src/ntfs.rs` (new), `crates/library/src/{lane.rs, passes.rs, removals.rs}`, `crates/desktop-library/src/library.rs`
(the Full rescan action), `crates/driver`.

**3.1 Walk.**

- **Identity set.** The walk's `BTreeSet<FileIdentity>` becomes a temp table on the lane's connection,
  `temp.scan_ids(volume, file_ref, PK) WITHOUT ROWID`, probed with INSERT OR IGNORE (on disk after 1.1). *Removed
  2026-12-08 (row 3.1.2):* the walk keeps no identity set; every name it lists is a link (§1.2), and a name a file has no
  link at moves the unseen link whose place no longer holds the file, else is a new link.
- **Inline pass.** Up to 16,384 kept entries in the reused Vec, with the folder's rows read before the listing, as today
  (`docs/plans/SCAN_OPTIMIZATION_PLAN.md` Phase F).
- **Validate pass,** when a folder overflows: O(1) state (no-id flag, I/O result, count). A failure leaves the folder
  unreadable, as today. *Changed 2026-12-09 (row 3.1.4c, decision D9):* the first listing stops past the bound, so a
  failure within the bound leaves the folder unreadable and one past it is the relist's. There is no separate validate pass in the code: a folder whose stored rows already pass the bound is streamed with no first listing (`crates/scan/src/walk.rs:11-16`).
- **Relist pass.** It streams each entry through the per-entry decision, in listing order, through WriteBatch, with an
  identity probe per entry instead of the folder's whole `FolderRows`. Phase F's guarantee (rows read before the listing,
  identity reads safe for hard links) was re-argued for the per-entry probe when it was built (`crates/scan/src/walk.rs:18-29`). On failure:
  `truncate_to(mark)`, the folder recorded as failed, no descent; rows already recorded stay.
- **Frames, relative to their parent.** Built (row 3.1.6, 2026-12-08); the "Today" text here is the state before it. Before the build, a frame (in RAM and spilled) held its whole job: the key, the chain and
  the full path, so its size grows with depth (28 + 28·d + Σ name bytes; about 290 B at depth 6), and
  `pg_spill::codec`'s frame cannot hold it.
  - The walk keeps an **ancestor stack** of the folders on the current path, each with its full `Job` (key, path,
    chain, device) and a count of its pending children. Its depth is bounded by path length, not by the library.
  - A frame holds only what differs from its parent: name, id, the volume when it changes, the `at` delta, a
    device-differs flag (plus the device), and the pooled flag. The key, path, chain and device are rebuilt from the
    parent, as `Child::job_under` does now.
  - Every pending frame's parent is on the ancestor stack, because of the stack order. Popping a frame first drops the
    ancestors with no pending children left; the top one left is its parent.
  - Beyond 16K pending frames they go to a codec SpillStack (1.6, with the caller's flag bits and the `at` field).
    Disk stays Θ(pending subfolders) (R3).
- **Pooled offers.** Built (row 3.1.4, 2026-12-08); the "Today" text here is the state before it. Before the build, a frame popped from the spill was never offered to the workers, so a huge folder's spilled
  subfolders are listed on the main thread. `spill_all` spills the whole RAM part, including frames already offered.
  `AHEAD` (50,000) sits above the RAM limit (16,384), so the pool holds a second copy of every pooled RAM frame. And
  `AHEAD` limits two things: the offered jobs and the delivered results.
  - One invariant: the offers are the top `OFFER_WINDOW` frames of RAM (about 1,024), and only frames below the window
    are spilled. A spilled frame was never offered, so a spill needs no withdraw or discard.
  - `AHEAD` splits into `OFFER_WINDOW` (jobs) and `AHEAD_ENTRIES` (the results' weight). Results delivered for frames
    the walk has not reached count only toward the latter, so they cannot stall the workers.
  - **Spill:** when RAM is full, its bottom half goes out as codec blocks of at most a quarter of the RAM limit.
    **Refill:** below a low-water mark, blocks are popped and decoded under the RAM frames until the RAM part is above the mark (`crates/scan/src/frames.rs:286`), and the offer mark set so
    the window offers from the top down. Each frame is written at most about twice.
  - **Relist mark:** the encoder closes a block at a relist mark, so `truncate_to` falls on a block boundary and stays
    O(1); the parent's pending-children count is adjusted with it.
  - The walk consumes frames in stack order whoever listed them, so the offers change no row ids.
- **Skipped folders** (reparse folders, refused mounts, unreadable folders) go to `temp.scan_skips` as they are met,
  not into `Walker.skipped: Vec<Skip>`, whose size follows the count of skipped folders. `SkipCover` and
  `mark_missing` read the table (3.3).
- **Cloud entries are not skips** (the MFT plan's section 4; decided 2026-12-02; checked 2026-12-05). Today the walk
  keeps a reparse file's row with no tag check (`walk.rs:1610-1624`), skips every reparse folder, and no code reads the
  Cloud Files tag; there is also no sync-root refusal at add. The rule: an entry whose reparse tag is
  the Cloud Files tag (`tag & !0x0000F000 == 0x9000001A`), hydrated or not, gets no row, and a cloud folder is not
  descended. The walk drops it without a `Skip`, so `SkipCover` does not protect its rows and `mark_missing` marks them
  missing (3.3). A row that became a cloud file is not kept present, because opening it would download the file. The
  report counts cloud entries apart from links and junctions ("N cloud files excluded"). A registered sync root, from `StorageProviderSyncRootManager` through
  `pg_platform::dir`, is refused at add, and its folder is skipped without a `Skip`, as a cloud folder is.
- **Out of space** (scratch ENOSPC or SQLITE_FULL): drop the SpillStack, roll back the open batch, return
  `OutOfSpace{Scratch|Catalog}`. The result is the state a crash would leave.
- **Stop and pause** inside a listing: `Listing::each` returns ControlFlow, and the pass's checkpoint runs every 1,024
  entries. Before the build the walk checked only at the stack pop; it now checks every `CHECK_EVERY` entries of a relist (`crates/scan/src/walk.rs:127`).
- **For 3.9: two stages, built in two steps.** Walk mode always pairs with the direct sink (the walk and 3.9's
  sub-walks), and Dirty mode with the direct sink too (3.9's relists; its probe mode visits no folder); the sorted sink goes with the walk keys (decided 2026-12-07), so
  the mode no longer implies a sink.
  - **Now:** the folder lister is extracted as stage 1: inline or overflow-then-relist, the rows read before the
    listing, and the classification (kept, reparse, cloud, skipped name, loop and mount checks). It emits a classified stream
    (`Subfolder{name, id, device, at}`, `Media{…}`, `ReparseFile`, `Skip`, `FolderEnd`) and a `FolderTally` (which counts cloud entries). Stage 2
    is one consumer trait; the walk is its only implementation, which claims, compares, batches and pushes a frame
    per `Subfolder`. This split does not change with the links model.
  - **With 3.9, after MFT build-order steps 1–3:** a second consumer, Dirty, compares subfolders with the folder rows and
    writes its intents through the same writer, with no sorter (decided 2026-12-07). Its per-entry decisions are the
    links model's (no winner link, two seen sets), so they come with 3.9. Outcomes are decided by
    identity, not by order.
  - `walk_key` (order.rs) and the collation check on every listing go (decided 2026-12-07; neither exists, so what is left to decide is the unwired `folder_key`, `file_key` and `SortedSink` in order.rs): no order is needed
    for an outcome. Mirror upkeep (`folder_journal`) and the base cursor (3.9) stay.
- **A stopped pairing leaves the walk incomplete.** Today a complete walk whose pairing stops still runs `mark_missing`
  and `finish_scan`, and the next walk empties `pair_cursor`, so tiers 2 and 3 and the clearing are skipped for that
  scan. On `pairing.stopped` the walk is recorded as incomplete and walked again. When the walk itself stops,
  `ctl.stop_requested()` is already set, so tier 1 runs no page, against the walk's comment that it still runs. Tier 1
  takes the root's stop (quit) only, not the lane's preemption, so a preempted walk still pairs the rows it recorded
  and they do not show as new files until the next walk.
- **Deviations:** (a) a relist failure keeps the rows recorded before it; (b) a stop during a relist leaves part of the
  folder recorded; (c) out of space is typed.

**3.2 Scan identity pairing.**

- Before the build (`crates/catalog/src/pair.rs`): the fresh rows come from `temp.scan_seen` through its unpaired index, in 1,000-id
  batches; the tiers run per batch; the ambiguous rows were a BTreeSet (built now as `temp.pair_ambiguous`, row 3.2.2); `Pairing.{replaced_ids, deleted_ids, temps}` go back to
  `after_pairing` (`crates/library/src/passes.rs`).
- **Change:**
  - **Stoppable pages.** As built, `in_batches` checks a `stop` closure between pages, and the position (tier, last id) is a row of `temp.pair_cursor`, written in each page's transaction. Before the build, the position lived in the
    pass's state for as long as the lane's connection (and with it `temp.scan_seen`) lives; a resume skips ids ≤ the
    position in the current tier. Under the resume guards (decided 2026-12-07), a restart resumes the same scan rather than walking the root again; where the position is kept durably is to be specified with the resume guards (3.9).
  - **The ambiguous set** goes straight to the temp table `temp.pair_ambiguous` (as built: no RAM stage and no spill threshold).
  - **The outbox** (3.5) takes the replaced and deleted ids.
  - **`unpaired_with_data`** reads through `files_unpaired(folder_id)` joined with the root's folders, O(that root's
    unpaired rows), not every row under the root (Q-S2 a). As built, the index is `files_unpaired
    ON files(id)` (`baseline.sql:514`), and `unpaired_with_data` (`pair.rs:522`, `INDEXED BY files_unpaired`) joins its
    rows to the root's folders through their links, so it reads every library-wide unpaired row (few) rather than the
    root's alone.
- **Tests:** a stop between pages, then resume, equals the uninterrupted result; a renumbered volume pairs with O(page)
  RAM; the differential proptest against `reference_pair` at page sizes 1, 2 and 1000.

**3.3 mark_missing.**

**D10. Missing writes.** Per-row writes in `mark_missing` (`crates/catalog/src/roots.rs`) and in the removal's hide step. Before the build, one folder-wide write remained: `mark_unheld_missing` (`crates/catalog/src/lifecycle.rs`, `WHERE ext = ?`), which became a paged per-row Upgrade step (2.5); it is now `#[cfg(test)]`, the whole-table oracle of that step. An authorizer allowlist under the `instrumented` feature enforces the rule (3.8). Why: a folder-wide UPDATE of `missing` fans out through every trigger in one transaction. With links (§1.2), a sweep deletes unseen links per row, and the files left with no present link follow by trigger (no statement writes `files.missing`); the allowlist covers the `links` writes only.

- Before the build (`crates/catalog/src/roots.rs`): a `Vec` of every folder of the root and a `Vec` of the unseen rows, read in one
  snapshot, then per-row writes in batches of 1,000.
- **Change:** `FolderPages` over the root plus `SkipMerge` (over `temp.scan_skips`, 3.1) for the folders the scan could not list; per folder, the unseen
  links by keyset on id with `not_seen!(links)`, in short read transactions (D31); per-link writes. Each write is a
  `DELETE_UNSEEN` or a `MARK_MISSING` of one `links` row (`crates/catalog/src/roots.rs`, `write_marks`), and the file's
  `missing` follows from its links (`links_file_updated` for an update, `links_file_deleted` for a DELETE_UNSEEN, `baseline.sql:786-812`). The writes are one write
  transaction per batch of `SWEEP_BATCH` rows, not through WriteBatch, which this sweep does not use. A journal
  pass runs the same statement over its scopes (D38, 3.9).
- **Tests:** equals the in-RAM oracle on nested, sibling, UNC and drive roots; a 25,000-row single folder pages at most
  one page per read.

**3.4 Root removal.**

**D34. Pending removals: moot, replaced.** Removal hides its files by per-row `missing = 1` writes while its lanes are parked, so every reader already excludes them through `missing = 0`. There is no reader mask, and no as-of counts. What remains is the RAM of the hide and delete steps (this step).

- Measured 2026-12-01, before the links model: the library-start scan for missing files (`crates/catalog/src/removal.rs`, the `missing = 1`
  query) took 5.7 s over the files index to find 2,818 rows. A partial index on `missing = 1` makes it proportional to
  the missing rows, not to the library. (The query is now an EXISTS over `links`, streamed by folder: `removal.rs:304-307`.)

- Before the build (`crates/catalog/src/removal.rs`): steps A to E. `begin_removal` takes the root and its leases; `hide_pages` reads
  every present id under the root into a `Vec`, then writes `missing = 1` per row; `drive_one` deletes in `LIMIT 1000`
  pages by a folder rarray; `finish_folders` drops empty folders, `scans` rows and the marker; `shrink` returns free
  pages. The lanes of the folder's volumes stay parked until the files are hidden. (Built, row 3.4.1: `hide_pages` and `drive_one` page through `FolderPages` and `KeySeek`, `removal.rs:177-226` and `:506-593`.)
- **Change:**
  - `hide_pages` pages ids by keyset within `FolderPages`, writing as it reads.
  - `drive_one` pages folders by `path_key` and keeps `root_removals.cursor` as a forward watermark, so kept (deferred)
    rows are not read again on each page.
  - The service also pages out the root's journal rows (`folder_journal`, `usn_*`, 3.9).
  - **Discard is a mode of the drive, not its own transaction.** Today `discard_removal` deletes every remaining file
    and its cascades in one durable transaction (the WAL grows with the files, against D18), builds Vecs of the folder
    ids and of the kept writes' temps, and is followed by `sweep_orphans`, which walks the whole thumbnail cache. The
    UI offers it for any pending marker, so it can run before the drive is done.
    - A discard sets `root_removals.discard = 1` in one small transaction and wakes the delete job.
    - With the flag set, `drive_one` drops its "no recorded write" condition. Per page it moves the temps into
      `temp_leftovers`, forgets the thumbnails (`before_page`), deletes and commits, so no cache sweep is needed.
    - It resumes after a crash, since the intent is stored. `Discarded` returns counts only.
    - The app unlinks the temps by paging `temp_leftovers` by keyset (`temp_leftovers()` returns a Vec today).
  - **`delete_empty_folders`** runs per `FolderPages` page, one transaction each: the page's empty folders, then those
    of their merged folders left with no folder. Children go before parents, so no FK is deferred. Today it is one
    statement over the root, a WAL of every folder row under the MFT model (a row per directory).
  - **`finish_folders`** deletes the root's `scans` by `root_key` range (2.1), reading nothing into RAM. Today it reads
    the whole catalog's scan history into a Vec, and that history grows with time × roots, since nothing else deletes
    a `scans` row.
  - **`removal_files_of`** is one `count(DISTINCT file_id)` over the key ranges of all the removals, as the code does it (D-7; 2026-12-18: the built form is accepted; row 3.4.7 says `under_marker` reads one marker per call, not a count per marker),
    not a Vec of the folder ids under the removals.
  - **`adopt_hidden_folders` goes**, with its coordinator call. It repairs what an older build left (hidden files with
    no marker), which D1 does not carry, and it cost (before D-7) a `DISTINCT … ORDER BY` over every missing file, a Vec of folder
    paths, an O(n²) cover check, and any number of markers in one transaction. D-7 streams the candidates and checks each against the markers already made; it still makes any number of markers in one durable transaction.
  - **With links** (§1.3). As built, with a deviation: the hide step marks each of the root's links missing (`HIDE`,
    `removal.rs:46`), and a file goes missing only when no present link is left (`links_file_updated`,
    `baseline.sql:786-800`), so a file with a link under another root stays present. The links are deleted in pages in
    `drive_one`, not in the hide step (`DELETE_LINKS`, `removal.rs:123`, batches at `removal.rs:540-579`), and the files
    left with no link go with them (`DELETE_UNLINKED`, `removal.rs:132`).
- `add_root` keeps refusing a folder whose removal is pending (the shipped decision; the 2026-11-07 "cancel" is dropped).
- **Tests:** a 25,000-row single folder pages at most one page per read; kill and resume; a nested root; a same-named
  folder on another drive stays; a discard during the drive deletes in pages and resumes after a kill, with its temps
  listed; `scans` keeps one finished row per root; a root of 10^5 empty folders is dropped in pages.

**3.5 Outbox.** The replaced and deleted ids of a pairing pass go to `thumb_forget` (2.1), written in the same
transaction as the pairing batch that replaced or deleted them. The thumbnail effect then commits with the rebind, and
nothing waits in RAM. Today the ids sit in RAM lists up to 1,000, then in `temp.pair_outbox` on the lane's
connection, spilled after the batch's commit in a separate transaction. A crash or a quit loses them. The cost is
thumbnails that become orphans until LRU evicts them, and wrong ones: a replaced row whose mtime and turns are
unchanged keeps the old thumbnail, since entries are validated by `Source{mtime, turns}`.

- **Drain:** `drain_pair_outbox(stop: &dyn Fn() -> bool, forget)` reads a page by id, forgets it through `ForgetMany`
  (chunks of 256, `crates/thumbcache/src/writer.rs`), then deletes the page in one transaction. A forget is idempotent,
  so this is at-least-once. As built, `drain_pair_outbox` takes `stop: &AtomicBool`, and the library passes a flag that is never set (`crates/library/src/passes.rs:146`). It reads `temp.pair_outbox` by rowid, so it is not resumable from another connection until `thumb_forget` (3.5.4).
- **When:** after the pairing, as today; at the start of each Thumbs pass, which also closes the race in which the
  pass regenerates a thumbnail for a replaced id before the drain forgets it; and once in `App::open`. A stop is then
  always safe.
- **Tests:** a kill after a pairing commit and before the drain keeps the ids and the next drain forgets them; a stop
  between pages resumes; the Thumbs pass drains before it lists.

**3.6 `import --again`.** The command line is gone, so the step does not apply. `file_by_location` (`crates/catalog/src/lookup.rs:178`, formerly `file_by_path`) reads the present links of the merged folder through `links_mn` and returns the first whose folder passes the rules' `same_location` check.

**3.7 Housekeeping.** `prune_files_log()` (LOG_KEEP 1M, down to 512k, in paged deletes, advancing `log_horizon`) runs at
the end of each Scans pass (→ 7.1). `begin_scan` already empties `temp.scan_seen` and purges expired leases.

**3.8 Missing-writer allowlist and fan-out** (D10).

- **Allowlisted statements:** the lists are in `crates/catalog/src/missing_writes.rs`: `ALLOWED` covers the `links` writes, and `FILES_ALLOWED` (test files only) covers `files` writes. The `links` writes are ScanWriter's displace and its changed and moved link UPDATEs (`crates/catalog/src/writers.rs`); pairing's take of a place (`TAKE_PLACE`, `pair.rs`, which sets `missing = 0`); per-row `mark_missing` (`roots.rs`); the removal's hide (`removal.rs`); the held step (2.5, `upgrade.rs`); and the test oracle `mark_unheld_missing` (`lifecycle.rs`).
- Before the links model, a source test matched SET clauses with `UPDATE\s+files\s+SET[^;]*?\bmissing\s*=`. It is now a hand-written SET-clause scanner (`crates/catalog/src/missing_writes.rs`).
- The fan-out c = Δ`sqlite3_total_changes` per toggle, at degree 0, 1, 10 and 1000, is pinned to the derivation from the
  trigger text. P (pages per row) is pinned by measurement on a scratch fixture of 64 links in one folder (`crates/catalog/src/missing_writes.rs`: the plain shape, and each row with a parked write; `P_PIN` = 2), not on the synthetic catalog (8.1): the worst CACHE_WRITE delta per row over those two shapes, with the margin the test states. The degree toggles 0, 1, 10 and 1000 are not measured this way. `c` counts rows (`sqlite3_total_changes`), and P is a page count, as the §1.4 bound uses it.

**3.9 Journal rescan** (D37, D38; Q-S1 (b); Q-N1)

**D37. USN journal rescan; the one journal pass (Q-N1).** State-based: the journal only names dirty folders. Listings through the walk's own per-folder work (`Walker::consume` and `relist`) are the truth. A cursor per root and volume (pairing rule C, below), seeded by a complete walk or an MFT read; per-directory state in a side table of `folders` (the 2026-11-07 `usn_dirs` mirror, now that every directory has a folder row); census; ordered replay through the same writer; staleness and access rules; the own-write bracket; and the unprivileged read, gated by a self-test. With a row per link there is no winner link to choose: where one link must still stand for a file at read, identity order picks it, and nothing is stored (the representative link is computed at read). The rest of this step is the design.

**D38. Seen floor.** (2026-12-18: durability of these sets is specified with the resume guards, §3.9, at lines 925-926 and 1273-1274, not here.) A walk's unseen set is `not_seen!()` over the root, as today. A journal pass's unseen set is the rows of its scopes (relisted folders, sub-walked subtrees and dropped refs) that it did not claim. Its claims go into the same seen sets, so `mark_missing` runs the same statement over the scopes instead of the whole root. The sets are two: `temp.scan_seen(id, unpaired)` and `temp.scan_seen_links(id)`, made by `ensure_seen` (`crates/catalog/src/roots.rs`) and written through `ScanLease::mark_seen` (`roots.rs`) and the scan writer's `insert_seen` and `insert_seen_link` (`crates/catalog/src/writers.rs`). Both are TEMP tables of the lane's connection, with no scan column, emptied when a walk begins (`crates/catalog/src/roots.rs:278-286`), so a resumed scan keeps no claims from them. Regular tables keyed by scan are the 2026-12-07 resume-guard plan. The sweep deletes unseen links, then marks missing the files left with none (D10). There is no `file_seen`, `scans.floor` or sentinel scan. Why: SCAN_OPTIMIZATION Phase 3 measured the per-row seen stamp as most of a rescan's cost and removed it.

The journal only says where to look. Listings are the truth, and results replay in walk order through the same writer.
This is the app's one journal pass (Q-N1): `docs/plans/NTFS_MFT_SCAN_PLAN.md` keeps the full MFT read, the helper and
`ResizeJournal`, and names this step as its journal pass (its Scope paragraph). Its journal design is in its section 5.2
(journal state), its journal rows in the Status ledger, and its steps 5 (the own-write bracket) and 9 (live
following, with the journal-pass runner, 9.3). The 2026-11-07 design stands with these changes:

- **Taken from the MFT plan:**
  - **The own-write bracket.** Write-back records `files.own_from` and `files.own_usn` around its rewrite (its "Our own
    writes: the bracket rule"). A journal record for the file inside the bracket is the app's own and makes nothing
    dirty, so a write-back burst does not turn into relists. A record outside it is external, as before.
  - **Data-change reasons** (`DATA_OVERWRITE`, `DATA_EXTEND`, `DATA_TRUNCATION`) mark the file's folder dirty in R2, even
    when size and mtime come back unchanged. What the relist then records is still the directory-index values (value
    truth). A rewrite that restores both size and mtime is caught only if the catalog keeps a content generation: that is
    the MFT plan's `files.content_gen`, adopted with this step, bumped by an external data-change reason.
  - **A complete walk or an MFT read seeds the cursors**, one per volume (decided 2026-12-05; per root and volume from 2026-12-07, pairing rule C; the MFT plan's section 5.2). A complete
    walk of a root takes each volume's journal ID and position before its first listing on that volume, and keeps them on its `scans` row (new columns
    `journal_id`, `start_usn`, one entry per volume). `finish_scan` promotes them to the `usn_roots` cursor of each (root, volume) in its own transaction, after
    `mark_missing`. A partial or aborted walk promotes nothing. A full MFT read stores its start USN (U0) the same way, per volume, for every root it covered.
    Each (root, volume) pair keeps its own cursor (D6 reverses the 2026-12-05 one-cursor-per-root decision). Roots with equal cursors on a volume still share its read (R1).
  - **Cursor checks (decided 2026-12-05).** A pass from a cursor runs only if the journal ID matches the stored one and
    `FirstUsn ≤ cursor ≤ NextUsn`. The fingerprint is the USN and file reference of the last record the first pass after
    seeding replayed. The next pass reads from that USN and checks the same record is still there. A seed whose first pass
    saw no records has no fingerprint, so the ID and range checks decide alone. Any failure walks, with the reason in
    `usn_roots.last_reason`.
  - **Window overrun (decided 2026-12-05).** Promotion happens only if the walk's `start_usn ≥ FirstUsn` at finish. Otherwise
    the cursor is unchanged and `last_reason` is `window overran`. Repeated overruns on a volume trigger the Q-S6 offer to
    enlarge the journal. The app never resizes without consent.
  - **Several roots on one volume (decided 2026-12-05).** One journal read per volume per pass, from the lowest cursor among
    the roots that need one. Each record is delivered once, filtered to each root's subtree. A (root, volume) cursor moves only when
    that root's own walk or pass completes.
  - **Volumes a root spans (decided 2026-12-07, pairing rule C).** A pass covers every volume the root spans, one journal read per volume, each from that (root, volume) cursor. `volumes` is the set of volumes with a cursor for the root; a walk's `volumes` is the set of volumes of the folders a complete walk listed. A mount created or removed under the root is seen by the root's own watch (`modified` on the mount folder) and in the host journal (REPARSE on that folder); a nested volume's contents are seen by that volume's own watch and journal. The census operand is a presence test (the census is derived from rows).
  - **Folder state (decided 2026-12-05).** The walk writes `folder_journal` in the same transaction as the folder row, inside
    the walk's per-folder work (`ScanWriter::enter`; there is no `visit_folder`). The `counted` and `wkey` columns are dropped (decided 2026-12-07), so the MFT plan's row 1.17 is resolved.
  - **Unprivileged read self-test (D37, decided 2026-12-05).** Once per volume, on first use: create a scratch file in the
    app's scratch folder, read its create record back by file reference, and compare the record's parent reference with the
    folder's. A failure walks, with the reason recorded.

- **The links model (§1.3).** Every listed name of a media file is a link row, so:
  - **no winner link.** The W2 inline rule (after the claim probe, `links()` and the link with the minimum walk key
    upserts, the others count as duplicates; ordinals listed for two non-ASCII links in one folder; abort to walk on
    Denied) is dropped, and so are `usn_entries` kind 1 and the census's `extra_links`. A relisted folder writes its links;
    a dropped name deletes its link; the file's values follow the greatest (mtime, size) rule over its links, whatever the
    order of the replay.
  - **hard-link changes still need `links()`** for one thing: a HARD_LINK_CHANGE record names one parent, and the other
    folders holding the file's links must be relisted too. R2's rule ("every link parent in the root becomes dirty")
    stays; only the winner choice goes. Deviation J-a stays: a link's listed values can still be stale.
  - **per-directory state** is `folder_journal`, beside the folder row of each directory (2.1).
- **Seen sets instead of a floor.** A journal pass J claims its links and files in the two seen sets, as a walk does (D38).
  Its unseen set is what it did not claim in its scopes: `usn_drop` (dropped refs) and `usn_scope` (relisted folders,
  folder-only; sub-walked subtrees). The sweep (3.3) runs over those scopes. The `stamp_dropped` and `stamp_scope` writes,
  the sentinel scan and `scans.floor` are gone.
- **Resume guards (decided 2026-12-07).** The seen sets are keyed by scan, so J resumes after a stop or a restart from its
  durable frontier, not only within the lane connection's life. The resume guards are checked first: the journal ID and window
  (the cursor checks above), the access projection, and the root's volume and `root_ref`. A failed guard abandons J (nothing has
  been marked missing, and the cursor is unchanged), and the next pass redoes it, which equals a stop plus a rescan (Q6). The
  24 h sealed-file adoption is dropped.
- **No volume service** (2026-11-07 decision, standing). The ladder is: the per-session helper (MFT read where elevation is silent), then this pass, then the walk. Revisit this if the app ever ships with an installer to non-admin users.
- **Fallbacks.** On Windows only local NTFS roots exist (non-NTFS and SMB are refused), so the walk fallback list is:
  a first scan, a ladder failure, a verification walk, a requested Full rescan, Linux roots, detachable volumes. Where the
  helper can elevate, a first scan, a ladder failure and a Full rescan of any root take the walk or the MFT read by
  cost: the read costs the whole volume's MFT whatever the root covers, the walk the root's folders, and a probe walk
  with a budget of a tenth of the read's time decides when the catalog has no folder count (the MFT plan's Which
  source a scan takes). A verification walk stays a walk.
- **Offline volumes** are skipped: their lane has nothing to run, and the cursor waits until the volume returns; the
  ladder's journal-id and FirstUsn checks then decide between a journal pass and a walk.
- **Runner and app.** The Scans pass tries J and walks on `NeedWalk(reason)` in the same pass, recording the reason in
  `usn_roots.last_reason` and the log. Rescan uses the journal; a Full rescan action skips the journal: the walk or
  the MFT read by cost where the helper can elevate, else the walk (the Fallbacks bullet). `pg-driver run --passes scans`
  gains `--walk` (and `--full`, the MFT plan's step 8). The journal status and size commands become driver subcommands, not CLI ones.
- **Journal sizing with consent (Q-S6)** stands: the app offers an enlarge once per volume per size bucket, through the
  per-session helper's `ResizeJournal` request; it never resizes silently.

The rest of the 2026-11-07 specification is kept as the build reference for this step, read against these changes: the
R0 ladder, R-A access re-probe, R1 read, R2 classify, R3 dirty folders (Relist and Probe modes), R4 SubWalk plan, R5
recurring sets, the cost rung (Q-S4), R6 seal, W1-W7 replay, the equivalence invariant, the watch (Q-S7), the fake
volume in `crates/testkit/src/ntfs.rs`, the memory and disk figures (§2), and the oracle and fault suites
(`crates/scan/tests/{usn_oracle, usn_faults}.rs`). It is not repeated here: `git show
14856c5f:docs/plans/BOUNDED_MEMORY_PLAN.md`, step 3.9.

### Phase 4: Work lists, write-back, thumbnails

**4.1 Work-list cursors** (D5, D6, D31)

**D5. Work lists.** Keyset cursors for import, hashes, placeholders and borders (this step). The thumbnail pass keeps its checkpoints and pages its rounds (4.6). There is no retry list: Retry marks rows pending (`crates/catalog/src/ledger.rs`).

**D6. Cursor snapshot semantics.** A cursor yields **the subset of today's start snapshot that still qualifies when visited and has not been re-stamped** (`seq ≤ S0`). Skipped rows go to the next pass, and `lower_total` keeps `done == total`. This is a stated deviation (§7 Q-D). Exactness would need either an O(n) start materialization or a snapshot held for the whole pass; both were rejected (§5).

- **Files:** `crates/catalog/src/work.rs` (`pending_import`, `pending_hashes`, `pending_placeholders`, `pending_borders`),
  `crates/model/src/path.rs` (`WorkList`), the pass crates.
- **Change:**
  - Each list becomes a keyset `Feed` (1.8) in (volume, file_ref, id) order, over its partial index (`INDEXED BY`):
    import over `files_to_import`, borders over `files_borders_due`, hashes over `files_hashes_due`, placeholders over
    `files_present_order` with an anti-join on `placeholders`, examining at most 4,096 rows per fetch. Each walk
    covers only its lane's volumes.
  - **Hashes.** Today `hashes_owed` is keyed by `file_id` alone, so every start reads the whole owed set and
    external-sorts it into disk order. Every lane reads every volume's owed rows, and a lane stop discards the build.
    With 4.6M owed rows a build takes hours, and a pass preempted more often than that never yields an item. A stored
    `file_id` position would not help, since the walk is not in id order, and rows become owed again behind it
    (re-analysis, a row the probe skipped, duplicates toggled). With `files.hashes_due` (2.1) the list is an index walk
    like borders: a processed row leaves the partial index, so a restart seeks from the head in O(log n) per volume and
    needs no stored position. A start re-examines only rows still flagged after a failure, bounded by the failure
    ledger. `OwedWalk`, its ExtSort path and `key_probe` go.
  - Paths come from the FolderCache (1.7), not a `BTreeMap` of every folder.
  - **The bulk walk's second stream** returns flag-2 rows (2.5) for import and borders.
    - **Order:** it walks `files_present_order` in (volume, masked ref, id), the list's own order, and the two streams
      merge per volume, deduplicating on equal (key, id).
    - **Frontier:** a `bulk_walks` row per kind and volume (2.1), written by the pass's writer in the same transaction
      as the batch it settles. Its key is the lowest key of the feed's in-flight window, which the pipeline bounds,
      not the last key handed out: workers finish out of order. The write is a compare-and-set on `gen`, which
      `begin_marks` bumps, so a cursor of another instance cannot overwrite a re-bump. The cursor re-reads `gen` on
      each page.
    - **Termination by count:** the stream is done only when `counts.stale` (or `borders_stale`) is 0. Reaching the
      end of a volume with stale rows left wraps to its start. The flags are the truth; the frontier is only a
      speed-up. The exit triggers (2.1) return any row that moves behind the frontier to flag 1, where the first
      stream lists it.
    - **Total:** `pending + stale` (and its borders twin), so the status does not read 0 while stale rows remain.
    - **Cost:** `files_present_order` has no flag, so each present row costs one table probe. A borders bump that
      flags 1% of the rows still probes them all once; accepted, since a bump is rare (R-UP1).
  - Rows with `seq > S0` are skipped and lower the total (D6). The total comes from `counts` (2.6).
  - A row without a volume is missing (`CHECK (volume IS NOT NULL OR missing = 1)`, 2.1), so no list walks one.
  - The Pairing pass's list is Phase 5's.
  - Measured 2026-12-01 (the baseline these pages must beat): the import list did not finish in 120 s (its count took
    23.4 s); the hashes list 16.2 s, the borders list 16.4 s, the placeholders list 23.0 s. Each is a sort or a scan over
    the whole owed set (4.6 M rows), so a keyset page of 4,096 is the target for each.
- **Tests:** drains equal the old SQL at page sizes 1, 2, 7 and 1024, including bulk flags and a stop at every fetch;
  total examined ≤ n + stops × 4096, hashes included; `done == total` at Exhausted; a mutation yields each id at most
  once; a flag-2 row rebound by `take_identity` behind the frontier, and one that goes missing and comes back, is
  listed; a crash between a row's yield and its batch's commit loses no row; a re-bump during another
  instance's stream is not overwritten; per-volume lanes keep separate frontiers.

**4.2 Borders pass** on the cursor. The failure set (`known`, `crates/borders/src/lib.rs`) becomes a per-page probe of
`file_failures`. The final flush runs on every `Ended`.

**4.3 Write-back queue.**

- **Files:** `crates/catalog/src/queue.rs`, `crates/writeback/src/lib.rs`, `crates/platform/src/volume.rs`.
- Before the build: `NEXT_READY` filters `attempts`, the settle time and `file_id NOT IN rarray(blocked)` and orders by
  `temp IS NULL, queued`, which is O(Q) per call; `drain_queue` keeps offline jobs in a `blocked` Vec and counts the queue
  per job; the copy, hash and verify read whole files into RAM. As built (rows 4.3.1–4.3.3), `next_write` makes at most 2 × `MAX_ATTEMPTS` probes (`crates/catalog/src/queue.rs:171-188`), `NEXT_READY` survives only as the test oracle `NEXT_READY_REFERENCE` (`queue.rs:474`), and the copy, hash and verify stream through a 1 MiB buffer (`crates/writeback/src/file.rs:17`).
- **Change:**
  - **next_ready:** at most 10 probes on `file_writes_ready`: for t in (0, 1), then a in 0..=4, the first job with
    `(temp IS NULL) = ?t AND attempts = ?a AND queued <= ?now - ?settle * (?a + 1)` by `queued, rowid`; take the minimum
    over the first t with a hit.
  - **Hierarchical parking** replaces `blocked`: an offline failure parks the job on its (mount root, folder); a prober
    thread checks at most 16 roots and 16 folders per tick, with PROBE_WAIT 5 s and at most one probe per root; a present
    folder unparks its oldest job as a probe; producers' upserts and the files trigger unpark.
  - **Streaming I/O:** sniff from a 4 KiB prefix; hash by streaming; copy through a 1 MiB buffer; verify by a streamed
    read. Not a mapping: the temp sits beside the original, often on a removable volume, and a volume that goes away
    while mapped raises an in-page error safe Rust cannot catch. A mapping also needs `unsafe`, and Windows refuses to
    delete a mapped file.
  - **Metadata reads** (the rating read-back, the ExifTool orientation check, the recovery's `tag_of`) read the whole
    file today, because `Meta::read` takes a slice. `pg_metadata` gains a `Read + Seek` walk of the container that
    reads only the metadata blocks: a JPEG's APP segments before SOS, PNG and WebP chunk headers, TIFF IFD seeks. Its
    memory is the size of those blocks.
  - **Rotation** (`pg_edit::rotate`) is not bounded and need not be. A lossless JPEG turn needs every DCT coefficient,
    and PNG, BMP and WebP decode the whole picture, so the peak is about input + output + codec memory for one file.
    The writer runs one job at a time, so this does not grow with the library (§1.2). The output streams to the
    staged temp, not a `Vec` (`Outcome::Rewritten(Vec<u8>)` today), and the 64 MiB test exempts rotation. A real bound
    would need an on-disk tiled transpose: not planned.
  - **A file missing from a present folder is a wait, not a failure.**
    - **Today:** `stat` fails with NotFound, the folder is present, so the job is not offline and the failure
      counts as an attempt. Five attempts go in about 30 s, after which the job is a dead row: the ready probe takes
      only `attempts < 5`, and nothing resets `attempts`. Once the catalog marks the file missing, the job is dropped
      with a `WriteDropped` notice, and a rotation not yet written is lost, since the catalog does not keep turns. A
      file that comes back with the same id then has `ratings` and `file_ratings` disagreeing with nothing queued.
      A Retry would fail the same way.
    - **Change:**
      - NotFound in a present folder parks the job as waiting for its file. That costs no attempt, the prober skips
        it (it cannot know a new path), and a scan request is queued for the folder.
      - A job is never dropped for `missing = 1`. It waits, and the widened unpark trigger (2.1) revives it when the
        catalog sees the file again. A deleted file row deletes its jobs through `ON DELETE CASCADE`.
      - The rating stays in `ratings` throughout.
      - The UI shows "waiting for `<file>`". A user Retry is offered only for failures a retry can cure (permission
        denied, a sharing violation), which today also stick at five attempts.
- **Deviations:** online jobs no longer wait behind offline ones; a share slower than PROBE_WAIT is parked, not counted
  as an attempt; a job for a missing file waits indefinitely, shown as waiting, instead of being dropped.
- **Tests:** the order oracle against today's `NEXT_READY`; VM steps with 10^6 rows all settling; 10^5 parked folders on
  an absent root cost one probe per 30 s; a hung probe does not stall the drain; identical bytes and digest, and peak RAM
  below 64 MiB on a 1 GB file (rotation exempt); the metadata walk equals `Meta::read` on the format samples; a file
  deleted and restored under the same id keeps its job and is written; a file renamed in its folder revives its job
  after the scan; a job past five attempts is retried after its file changes.

**4.4 Thumbnail cache layout** (D35)

**D35. Thumbnail pass state.** The state is today's `checkpoints(height, volume, seq)` plus the eviction count in `checked`. The 2026-11-07 per-height laps, `todo`, `lost` and walk cursor are dropped: the checkpoint already makes an incremental round O(changes). What 4.6 adds is paging, so the first pass and a reset height are bounded too. A cache layout change edits the schema in place at `CACHE_VERSION` 1 (no bump before the first release, `crates/model/src/versions.rs`); a cache whose schema differs from this build's starts over.

- **Files:** `crates/thumbcache/src/schema.rs`, `crates/model/src/versions.rs` (`CACHE_VERSION`).
- Before the build: `entries` (with `UNIQUE(file_id, height)`), `entries_lru`, `data`, `totals`, `limits`, `meta`, `checked` and
  `checkpoints`, and three totals triggers. As built (rows 4.4.1–4.4.3), `entries_lru` is gone: there are the `entries_height` and `entries_height_lru` indexes, `height_totals` and `chunk_heights` tables, and checkpoints with a `walk` column (`crates/thumbcache/src/schema.rs:34-85`).
- **Change:** an index `entries_height(height, file_id)` for the merge, so a round reads only its height's entries;
  `height_totals(height PK, bytes, count)` maintained by the totals triggers; `entries_height_lru(height, last_used,
  bytes)` replacing `entries_lru`; heal cursor keys. The schema is edited in place (no `CACHE_VERSION` bump before the
  first release); an existing cache, whose schema then differs, starts over.
- **Tests:** counters equal `count(*)` per height; the merge's plan uses `entries_height`; a cache of the old layout starts
  over.

**4.5 Cache writer ops** (D35)

- **Files:** `crates/thumbcache/src/{writer.rs, maintenance.rs}`.
- **Change:**
  - **evict:** a K-way merge over per-height cursors on `entries_height_lru`, for heights other than the kept one, in the
    total order (last_used, height, bytes, id); at most 1,024 victims per step. A short-circuit: if Σ
    `height_totals.bytes` over the other heights is below the excess, return without walking.
  - **The kept height is never evicted, by decision.** A put that cannot fit by evicting the other heights evicts
    nothing and is refused, as before this plan: the old `put` rolled such evictions back. A global LRU across heights
    would let a pass evict its own older entries; any eviction at a height bumps `checked.evictions` and drops that
    height's checkpoints, so the pass's final checkpoint write is refused and it walks the whole library again every
    round. What remains: a thumbnail made on demand (`put_ones`, no kept height) can evict the visible height and reset
    it, which D35's paged walk of a reset height covers.
  - **Heal:** `open` only tells the writer that the check is due. The writer heals one chunk of 65,536 ids per step between ops, then fixes
    the totals and `height_totals`, and publishes `TotalsFixed`. It steps only through chunks that hold entries: the
    next chunk is the lesser of `(SELECT min(id) FROM entries WHERE id >= ?lo) >> 16` and
    `(SELECT min(chunk) FROM chunk_heights WHERE chunk >= ?c)`. Entry ids are `max(rowid) + 1`, and LRU removes the
    low ones first, so a walk from chunk 0 (as today) would grow with every put ever made. `chunk_heights` itself
    already drops a row whose count reaches 0, so it holds at most one row per non-empty chunk and height.
  - **Inbox:** a 32 MiB cap on PutOne payloads drops the oldest PutOne (regenerated on demand).
- **Deviations:** `TotalsFixed` may follow the open; a PutOne dropped under a sustained writer stall is regenerated later.
- **Tests:** the evict oracle (today's ORDER BY), with the kept height dominating; a put that cannot fit leaves every
  height as it was; heal is exact under puts from another instance, and open returns in under 10 ms on 1M entries; a
  heal after 10^6 evicted ids takes one step per non-empty chunk; the inbox cap.

**4.6 Thumbnail rounds, paged** (D35)

- Measured 2026-12-01: the thumbnail candidates query (`thumb_candidates`, `crates/catalog/src/work.rs`) scans all 4.6 M
  analysed rows with per-row lookups, and takes 66.8 s. The target is a page per round, driven by `analysis` with an
  anti-join on the failures.

- **Files:** `crates/thumbs/src/{pending.rs, lib.rs, placeholders.rs}`, `crates/catalog/src/work.rs`
  (`thumb_candidates`), `crates/thumbcache/src/{lib.rs, reader.rs}`.
- Before the build: `pending::work` reads the volumes and the cache's marks, streams the candidates by id (through `files_seq` above
  a checkpoint), streams the height's entries by id, collects the owed items into `kept`, and sorts them by (volume,
  place). As built (rows 4.6.1–4.6.3): with no checkpoint, `pending::work` walks `files_present_order` per volume in keyset pages; with a checkpoint, it merges in id order and sends the owed items through `ExtSort` beyond one page (`crates/thumbs/src/pending.rs:1-17`).
- **Change:**
  - **No checkpoint for a volume** (a first pass, or a reset by eviction): walk `files_present_order` for that volume in
    keyset pages. The pages are already in (volume, place) order, so no sort is needed. Each page probes the cache for its
    ids through `entries_height`, and feeds the owed ones to the pipeline (1.8).
  - **A checkpoint:** the candidates above it are the changes. When they fit one page, merge and sort as today; beyond a
    page, the owed items go through ExtSort by (volume, place) before the feed.
  - Malformed cache entries that the merge finds are written to the ExtSort spill as they are found, not collected in a Vec: nothing in the merge grows with the library.
  - The checkpoint advances as today: only when a round completes (`ThumbCache::checked`), and held back to the lowest
    change number of a file that must be tried again (`first_failed`). Before the build, a stopped first pass started over. As built (row 4.6.2), it resumes from a walk
    position kept in the cache (`checkpoints.walk`, `crates/thumbcache/src/schema.rs:75-85`), which the completed round
    clears. The per-batch save (row 4.7.3) is not built.
  - The failure set (`known`) becomes a per-page probe of the catalog's failures.
  - **Cache-full memo (Q-T4 a):** before decoding, if the cache's state and the digest of the next batch's (id, seq) match
    a stored rejection whose candidates all succeeded, stop as cache-full without decoding.
  - **Delete the legacy path:** `pending_in` and `pending_for` (`crates/thumbcache/src/reader.rs`) and
    `ThumbCache::pending`, with their 128 MiB cache and in-RAM temp; port their tests and the bench
    (`crates/bench/benches/ir/catalog.rs`) to `pending::work`. Done in 3ee33730 (2026-11-28): the functions are gone, and the bench uses `pg_thumbs::pending_work`.
  - **Placeholders** take the same paged walk (4.1).
  - **A checkpoint ahead of the catalog.** Today `since.filter(|c| c <= seq)` (`work.rs`) silently turns a checkpoint
    above the catalog's clock into the unpaged full query (`thumb_candidates(None)`, 66.8 s). That is the only way
    production reaches it. A regressed clock cannot say what changed, so the full look is unavoidable, but it must be
    the paged walk.
    - Once per cache open, before scans move the clock, one cache transaction checks every `checkpoints.seq`, walk
      rows included, against the catalog's clock. If any is above it, every checkpoint and walk row goes, and
      `checked.evictions` is bumped for each height, so a pass in flight drops its watermark. A read path never
      deletes checkpoints.
    - A walk row ahead is as wrong as a checkpoint: it resumes from its key and would checkpoint over files it
      skipped.
    - The check at open is what catches a restored backup with the same `catalog_id`. Once the catalog's clock passes
      the old checkpoint the restore is undetectable, and the changes stamped between the backup and the checkpoint
      stay hidden.
    - `thumb_candidates` takes `since: i64`, required, and returns `Ahead` rather than scanning everything. The
      unpaged form is kept for tests only, as the oracle.
  - **A new volume walks alone.** `checkpoint_since` takes the minimum over the volumes, and the walker walks every
    volume, so one new volume (a USB stick) walks the whole library again. Only the volumes without a checkpoint walk;
    the others merge their changes above their own checkpoints.
- **Deviations:** a source that changed on disk without a catalog or cache change is not re-tried until the next such change
  (the cache-full memo); a restored backup whose clock has already passed the cache's checkpoint is not detected (the
  checkpoint check at open).
- **Tests:** the differential test against today's merge (ids, order) with and without checkpoints; a stop every page
  still advances; an eviction reset walks once; a cache-full round decodes 0 after the memo; a checkpoint or walk row
  ahead of the catalog resets at open and the round walks in pages; a new volume walks only itself; plan guards.

**4.7 `thumbs::run`.** `needed` becomes `Option` (unknown while a first-pass walk is open, R-TH2), and every `Ended`
writes the failures and, when complete, the checkpoint, as today. The 2026-11-07 plan removed `first_failed` with its
laps; under the checkpoints it is what holds a checkpoint back past a file to retry. `docs/plans/IMPORT_FAILURES_PLAN.md`
(D-A) replaces it and `fold` with a `thumb_due` union branch of the work list; 4.6 pages that branch with the
candidates. The steal and lease parts do not apply: the command line is gone, and the driver never opens the user's library.

**The walk position is saved per batch,** not only when a pass ends short, so a crash does not restart the walk:

- **Atomic with the thumbnails.** The position (`checkpoints.walk`) and the thumbnails are both in the cache file.
  `Op::Put` carries the walk keys, and the writer applies the `WALK` upsert, with its eviction guard, in the same
  IMMEDIATE transaction as the batch.
- **Catalog first.** The failures and their clears are in the catalog file, and today they are buffered until 200 rows
  or `LEDGER_EVERY`. If the position committed first and the app crashed, the buffered failures would be lost while the
  position had moved past them, and those files would have neither a thumbnail nor a ledger row. So each batch first
  flushes its pending failures and runs `clear_failures`, then commits thumbnails and position. A crash between the
  two redoes the batch, and every write is an idempotent upsert.
- **A low-water mark.** Results reach the sink as they complete (`Order::Completion`), so a batch's last key is not
  the walk's position. The pass counts, per volume, the pages handed out and not yet settled (a map bounded by the
  pipeline's window), and saves the lowest.
- **The held-back seq.** `first_failed` lives only in RAM, and `checked` uses `min(seq, first_failed - 1)`. After a
  crash it is lost, and a resumed round would checkpoint past files it should try again. The `WALK` upsert also sets
  `seq = min(seq, ?held)`.
- **Cache full.** A full cache saves no position today, so every round walks again from the start to the rejected
  batch, an O(library) cost per round. The position is saved at the rejected batch, so the memo (4.6) matches at once.
- **Tests:** a kill after any batch resumes after it, with no file skipped and no failure lost; out-of-order
  completion never saves a position past an unsettled page; a kill after a failure keeps the checkpoint below it; a
  cache-full round resumes at the rejected batch.

**4.8 `borders --csv` and `--import-review`.** The command line is gone, so the step does not apply.

### Phase 5: PDQ pairing at 1B

**D13. Import flush.** The import stores header facts only, and the Hashes and Pairing passes do the rest. There is no in-RAM hash session.

**D25. PDQ pair definition.** The definition is today's: each owed picture (present, not pending) pairs with every stored picture (any picture with hashes, missing and pending included), and readers filter through `present_pdq_pairs`: missing files are ignored when readers count pairs, while pairs form against every stored picture (Q3). The queue makes the result independent of when the pairing runs. The 2026-11-07 session clock (`meta.pdq_batch`, `files.pend_batch`, `formed`) is moot: it existed to reproduce an import-time index load that no longer exists.

**D26. PDQ storage.** An on-disk store of the stored side replaces the in-RAM `Joiner` store (this phase). The 2026-11-07 forms (thin and fat sheets, the heavy core with exactly-once emission, attribute planes, HEAVY_ENTER = 512) were designed for 8 × 32-bit chunks. The shipped join uses 16 chunks of 16 bits, with 17 probes per chunk on permuted diagonals (`crates/dedup/src/join.rs`). The layout is decided in the design round (5.0). Plane P is moot (D25).

PDQ radius stays exactly 31 (decided 2026-11-07).

Today (`crates/import/src/pairs.rs`, `crates/dedup/src/join.rs`, `Catalog::pairing_work`): each run loads every stored
picture's hashes and the identity, present, pending and owed id sets, builds the join's store (16 chunks of 16 bits, 4
stored orientations, sorted per stage on a thread team), and joins slices of 200,000 owed pictures, writing pairs in
transactions of 4,000 under the `pairing_epoch` guard. RAM is about 270 B per picture, and more than 268M pictures fail.

**5.0 Design round (before build).** The goal stands: RAM O(slice), the 268M cap gone, results equal to today's join. The
2026-11-07 tier-1 design (thin and fat sheets, EVEN31 and FULL31 layouts, the sparse and sweep join modes, the heavy core,
merges and debt, calibration) is the starting point, but it was designed for 8 × 32-bit chunks and an import-time clock.
Measured 2026-12-01: the identity id set (`WITH_IDENTITY`, `crates/catalog/src/work.rs`) loads all 97,553,199 ids in
46.3 s, and its memory is O(N) (about 0.8 GB at that count, computed, not measured). The present sets take 6.7 s and
3.3 s. Re-derive against the shipped join:

- the stored side on disk, in the join's own per-chunk sorted order, written incrementally in `pdq_indexed` seq order and
  merged (4-way, ratio 4) as it grows;
- a slice's join reads the stored side sequentially (sweep) or by probe blocks (sparse), chosen by a measured crossover,
  with the shipped kernels;
- dense clusters: measure the pair degree on the user's library and on planted clusters before deciding whether a heavy
  path (D26) is needed at all;
- the id sets of `pairing_work` (identity, present, pending, owed) become probes or a merge in id order, not in-RAM sets;
- each run stops reloading every picture: the store persists between runs, and only owed pictures are read.

The round produces the §2 disk and time figures, the residual R-PDQ in §6, restated, and the tests (the
brute-force oracle at every layer, crash points between transactions, a planted clique, today's join as the oracle). It
also decides whether the tier-1 writer needs a lease between app instances (D16).

**5.1-5.10.** Re-numbered by the design round. The 2026-11-07 text is in git for reference.

### Phase 6: The Duplicates filter, and duplicate groups

**6.5 Duplicates filter** (D27)

**D27.** Pure SQL, as the change below describes. The heavy-file part (`pdq_heavy.near`) waits on 5.0.

- Before the build: EXISTS over `analysis_file_hash`, `analysis_pixel_hash` and `pdq_pairs` (`crates/query/src/lib.rs`), and
  `NOT_DUPLICATES` adds owed-queue checks. Each probe walks a hash run or a file's pairs until it finds a present partner. As built (rows 6.5.1–6.5.2), the hash part reads `hash_runs` through `hash_run!` (`crates/query/src/lib.rs:422-443`) and the crossing triggers stamp `files.changed`; only the PDQ part is still the `pdq_pairs` EXISTS (`lib.rs:83`, row 6.5.4).
- **Change:** the hash part is `hash_runs.present − self ≥ 1`; the PDQ part is `pdq_near.n ≥ 1`; triggers keep both. A run
  crossing present 1 ↔ 2 stamps `files.changed` on both affected members, found in O(1) through `present_xor`; `pdq_near`
  crossing 0 ↔ 1 stamps its file. Duplicates views then take deltas, and the grid's "always rebuild" exception goes. The
  owed-queue checks of `NOT_DUPLICATES` stay.
- **Missing members are not stamped, by decision.** A missing file is a duplicate when its run's `present ≥ 1`, so
  every missing member's status flips when `present` crosses 0 ↔ 1. Finding them takes a scan of the run (O(run size);
  `present_xor` names only present members). A trigger that stamps them would fan out K rows per flip inside one
  statement (K missing copies, say on an unplugged drive). WriteBatch cannot split that, it breaks the `F + 64·P` bound
  (3.8's P measurement does not cover this path), and it is the fan-out D10 forbids. It buys nothing: only present files
  are listed, and a file that comes back is stamped by its own change (`files_source_changed`). **Rule:** a view that
  ever lists missing files must reload, not take deltas.
- **Tests:** the filter equals today's EXISTS forms, including cascade deletes of present and missing files with twins;
  every flip of a present file's status stamps; a property test: after any sequence of writes, a delta read since S
  equals a full recompute of the present files' status at S, including a file whose status flipped while it was
  missing and that then came back.

**6.1-6.4, 6.6-6.8. Duplicate groups.** These wait until `docs/plans/PLAN.md` M3 (duplicate review) is planned in detail (Q-N2, decided).
Today there is no grouping pass: `identical_edges`, `pdq_edges` and `UnionFind` have no caller outside their crates, and
the `dups` report they fed went with the command line. Groups are still a planned feature (`docs/plans/PLAN.md` M3,
`docs/plans/IMAGE_QUALITY_PLAN.md` phase 4), but grouped by multicut over verified tier 0-3 edges, not by connected
components over tier 0-1 pairs. When M3 is planned, these steps are redesigned with it, after 5.0. The 2026-11-07 design
(edge-granular checks, a disk-DSU build, the maintainer under its lease, the O(show) report, the overflow switch) is in
git as a starting point for the components layer.

### Phase 7: Grid, browse, tree, Qt edge, edits

**Probe findings (2026-11-11).** These are measurements, not decisions. Each finding sits under the step it informs. The
probes covered scene-graph precision (a render test, P10), sub-pixel snapping, the aspect distribution (3000 photo
headers), the window size, the density formula, `ItemRef` bursts under assumed flick speeds, `RankMap` cost from 1e6 to
1e9, and re-sync reach from 1e5 to 1e7 with three row caps. Still unmeasured: `ItemRef` queue depth in the real pipeline.
Recommended but not confirmed: a capped re-sync with a frozen tail (7.6), and the rule for a move from none (7.9). The grid
design is not final.

**Files:**

- `crates/runs/` (new: the on-disk grid runs)
- `crates/catalog/src/browse/read/{grid, facets, tree, scope}.rs`, and new `changes.rs`, `names.rs`, `range_index.rs`
- `crates/app/src/{reader.rs, views.rs, images.rs, library.rs}`
- `crates/client/src/{layout.rs, grid.rs, window (new), tree.rs, controller/*, facets.rs}`
- `crates/desktop-gallery/src/gallery/*`, `crates/desktop/src/shell.rs`, `crates/desktop-core/src/{rows.rs, worker.rs}`, `crates/desktop-library/src/{folders.rs, library.rs}`, `crates/desktop-shared/src/picker.rs` (the desktop split, 1aa9ab10, 2026-12-05)
- QML: `WindowView.qml` (new; 2026-12-18: `WheelListView.qml` is not deleted. It stays for the non-grid lists, and only `GalleryGrid` moves to `WindowView`), `GalleryGrid.qml`, `Main.qml`, `FolderTree.qml`,
  `FolderPickerDialog.qml`, the viewer's and HUD's files, and the QML tests
- `crates/crop/src/lib.rs`

**7.1 Paged ChangeFeed.** `files.changed`, `files.seq`, the index `files_seq` and the stamping triggers exist
(`docs/plans/DECODE_ONCE_PLAN.md` Phase 4). `docs/plans/CATALOG_SIZE_PLAN.md` Phase 1 drops the `files_changed` index
(its D2, the owner's decision of 2026-11-19), so this step adds it back with the feed, unless the web client has already.
This step also adds the `view_epoch` seed (2.1.15, 2.2.13). `files_log` (with the link-keyed triggers `links_listing_changed` and `links_removed_log`), the `log_horizon` seed, `prune_files_log` (3.7) and the duplicate-status stamps (6.5) are built already. This step adds stamped
grid results, the cursor-paged feed with the converging read (D31), and the behavioural schema test that every column
`grid_sql` reads is covered. Today the bus carries only coarse events (`Change::{Scanned, Imported, ...}`,
`crates/model/src/job.rs`), and nothing reads `changed` outside tests.

**D12. Facets.** Chunked, with a contribution log (this step).

**7.2 Facets** as chunked steps, plus a contribution log. Today: one `GROUP BY` over the scope
(`crates/catalog/src/browse/read/facets.rs`). Measured 2026-12-01: the recursive facets of the E: root, with an empty
query, did not finish in 120 s.

**7.3 Reader lanes,** with List coalescing. Today `crates/app/src/reader.rs` is one thread that keeps the newest request
per kind and cancels the running one. Every catalog-sourced result carries its snapshot stamp s = max(changed) (D33).

**7.4 build_run.**

- Measured 2026-12-01: the recursive grid of the E: root did not finish in 120 s for its bound, and its list reached
  25.9 M rows in that time. A build over a root is a scan of the whole scope, so it needs the paged build the step
  describes.

- Today `list_grid` builds a `Vec<Entry>` (80 B per entry); a sorted view builds `(Value, Entry)` pairs and sorts them in
  RAM. An entry is already a link (the links model has landed), and a run is built over `links_order`, which is not built yet (`links_mn` gives the name order today).
- Single-lower-bound steps of 65,536 examined rows into an on-disk run (`crates/runs`). The sidecar sort removes
  duplicates.
- **The post-build delta is a converging paged read** (D31).
- The name driver (7.16) and the range-index driver (7.17).
- **Sorted views:** a live top-K preview (K = 4096, a bounded heap over the rows examined so far, marked provisional) while
  the build runs. It re-anchors at the same top item when the build lands.

**7.5 refresh_run.** An uncapped two-phase delta (converging), a RankMap, and persistence across restarts. Today a refresh
is a full re-list (`Event::Reload`, `crates/client/src/controller.rs`) on `Change::Imported` and `Change::Scanned`.

- *Probe P9:* rank updates through a Fenwick tree are O(log n) and bit-equal to a full recompute. The row-layout delta
  regenerates the tail, so it inherits 7.6's invalidation problem. At 1e7 items with 1e4 changes it regenerates 104k to
  110k of about 120k rows, a 1.2 to 3× gain over a full relayout.
- *Probe RankMap:* a Fenwick over every slot of `i32` costs 5 bytes per slot, 4.66 GiB at 1e9 slots, which the scale rules
  out. A blocked form (u64 presence words, a Fenwick over per-word counts, popcount inside a word) gives checksums equal
  to the plain form at 1e6 and 1e7, passes brute-force checks at 1e6 through 1e9, and costs 0.19 bytes per slot (179 MiB
  at 1e9). Rank takes 13 to 83 ns, and update 12 to 77 ns. The universe's Fenwick should be the blocked form.

**7.6 Directory.**

Exact global grid layout, provisional briefly while a list builds (decided 2026-11-07). Today `crates/client/src/layout.rs` builds `Row{first, count, height}` (24 B) over the whole list.

- *Probe P4, not supported:* after one edit, the layout's re-sync with the old boundaries is heavy-tailed. On continuous
  aspects, over 1000 edits at 1e6 items, p99 is 103,112 items and 1,244 rows past the edit. On photo-like aspects, 69 of
  1000 edits never re-sync. Uniform 3:2 never re-syncs in 200 edits. Bounded invalidation is therefore not supported.
- *On the user's aspects* (3000 header aspects resampled to 1e6 items, probe `real`): 980 of 1000 edits re-sync. Median 796
  items and 9 rows past the edit; p99 264,079 items and 2,712 rows; max 444,031 items and 4,561 rows. The other 20 never
  re-sync.
- *Re-sync reach grows with the catalog* (probe `scale`): p99 items past the edit are 37k at 1e5, 148k at 1e6 and 448k at
  1e7 (4.5% of N). The max at 1e7 is 1.75M (17% of N). Exact regeneration stays cheap (47 to 138 µs per edit).
- A cap on the regenerated rows, with a frozen tail, keeps the y error within about one row pitch: max 65 px at 1e7 for
  caps 256 to 4096. The cost is membership: in the frozen tail, items sit in the wrong row until the background re-sync
  catches up. Recommended but not confirmed: cap at 4096 rows, which covers 95% of edits at 1e6 and 99% at 1e7.
- *Density formula (derived and checked):* ρ ≈ (W+S) / ((ā·T + S)(T + S)), where ā is the mean of the clamped aspects.
  Predictions against measurements at W 7680: the user's aspects (ā = 1.2557) 1.513 against 1.530; synthetic Photo 1.592
  against 1.607; Continuous 1.284 against 1.311; densest (ā = 0.05) 17.15 against 17.16. The clamp caps the density at
  17.15 items/px at W 7680.
- *Open:* the re-anchor that completes a capped re-sync in the background, and whether a frozen tail's membership error is
  acceptable in the UI.
- u128 fixed-point checkpoints, bit-identical across parallel, splice and sequential builds.
- `density.rs`: k_max, h_min, min_pitch and rho, from the formula and the catalog's own mean aspect.
- **ProvisionalGeometry,** and a re-anchor that keeps contentY.

**7.7 Client grid.** Today `crates/client/src/grid.rs` holds `entries`, `rows`, `spare_rows`, `held` (a second whole list
while the viewer is open), `pending: BTreeMap<LinkId, usize>`, `bordered: BTreeMap<FileId, usize>` and `reloading` (a second whole list while edited files are re-read); versions are u64.

- *Probes P2 and P3, semantics hold, not yet implemented:* epoch-checked `ItemRef` dispatch misapplied 0 of 100k random
  interleavings, and the index-only control misapplied 99,964. `RefBook`, with two retained maps, resolves in-window
  references and rejects older ones without silently remapping them. The largest map was 78 KiB at 10k entries.
- *Probe P8:* a checkpoint is 32 B. The full row list at 1e9 items is 224 to 276 MiB. The 11 MiB client figure holds only
  with checkpoints every 4096 items (7.45 MiB at 1e9), not with the row list.
- Rank everywhere. **RefBook** (at most 2 retained RankMaps). The overlay folds stamped pendings until s ≥ c. `held` becomes
  a pinned run handle. `position_of`, `entries()` and the full relayout are removed.

**7.8 SlotWindow.**

- *Probe P6, golden rows for `listview_rules.json`:* (1) a same-count reset with no current row: a ListView goes to the
  top, while a Flickable keeps `contentY`, so the port saves and restores it. (2) A same-count reset with a current row: a
  ListView scrolls to show it. (3) A current item moved by reset: a ListView scrolls to its row index, and following by
  identity needs an explicit lookup. (4) A window origin move of +3 slots by reset: a ListView resets to the top, and the
  port needs `contentY -= 600`. (5) The same +3 move by removing the top three and appending three: a ListView keeps the
  visible content, and the port needs `contentY -= 600`. All five were run against a Qt 6.12 ListView (slotprobe run 2)
  and match. `golden/listview_rules.json` is not yet in the repo.
- Synchronous slot assignment for viewport ± 1500 px.
- *Window size:* the window holds 1,705 items at 1920×1080, 4,140 at 3840×2160, 4,698 at 5120×1440, and 11,462 at
  7680×4320 for the user's aspects. The clamp's densest case (aspect 0.05) holds up to 127,368 items at 7680×4320. The
  capacity bound is ρ_max·(vh + 2·1500) + 2·k_max, about 127,700 at 7680×4320.
- *Items entering per frame (assumed flick speeds):* at 10,000 px/s, at most 316 per frame at 7680×4320 on the user's
  aspects, and 86 at 1920×1080. A seek replaces the whole window (11,462 at 8K). This is the queue model only.
- Slab rebase only at idle, and only beyond 2^40.
- ListView rules ported from the Qt 6.12 sources (current remap, keys, follow, Contain and Beginning, reset), pinned by
  `golden/listview_rules.json`.
- The bar's seek is coalesced per frame.

**7.9 Desktop Qt edge.**

**D29. Qt numeric edge.** Ranks and counts as exact f64 (n < 2^48 by the SQLite file format). File ids as decimal strings (today they cross as `f64`, `crates/desktop/src/shell.rs`). The scene graph sees only viewport-relative px < 2^14, and the slot layer sits outside the Flickable's content item (P10). Rectangles snap to whole pixels. Every queued rank is an `ItemRef`. Why: float32 misplacement past about 2^24 px rules out absolute positions in the scene graph. Today rows cross as `int` (`crates/desktop-core/src/rows.rs` `to_row` and `qt_int`, and the model's `row_count` and `set_current_item(i32)` in `crates/desktop-gallery/src/gallery/model.rs`; `to_i32` is gone), and file ids as `f64`.

- *Probe P1, absence at QML receivers:* a typed `int` receiver or parameter turns an absent value into 0, and `select(int)`
  given `undefined` or `null` selected row 0. Only a `var` or a Rust-checked `QVariant` keeps absence, so Rust must check
  before a value reaches a typed side.
- *Probe P5 (property level):* QML doubles round-trip exactly to 2^53 for integers, and `contentY` 2e11 reads back exactly.
  This does not show what the scene graph renders.
- *Probe P10 (rendered; supersedes P5's claim that a Flickable at 2e11 positions its children correctly):* a 1 px marker
  inside the Flickable's content item lands on the wrong row from `contentY` 2^24. Float32 spacing explains it: 2 px in
  [2^24, 2^25), 4 px in [2^25, 2^26). By 2^28 the markers collapse to one row. A sibling marker whose y is computed in
  double is exact at every offset tested, up to 2e11. The slot layer must be a sibling of the content item, never a
  child.
- *Probe sub-pixel:* a 1 px rectangle at y = 10.25 renders in row 10, and at 10.5 or 10.75 in row 11. Qt snaps positions to
  whole pixels, so float error does not reach the rendered result. Images and text were not tested.
- *Probe P7, read-only, re-checked 2026-11-25:* the controller cannot yet be the sole writer of the grid's current item.
  Click selection is written in QML (`Main.qml`, `onCellClicked: win.current = i`). The controller learns of changes by
  echo (`Main.qml` `onCurrentChanged` → `shell.currentChanged` → `Event::CurrentChanged`,
  `crates/client/src/controller/input.rs`). The viewer's index shares the field (`shell.currentChanged(index)` and
  `onClosed: shell.select(i)` in `Main.qml`). The anchor is the view's top item, which needs view geometry (`topItem()`,
  `GalleryGrid.qml`).
- *Rule for a move from none (recommended, not confirmed):* from none the position is −1, so a step of +d lands on row
  d − 1, clamped to the rows. Up from none lands on row 0.
- *Version width (target):* versions are `u64` in Rust, cross as `i64` with a checked conversion, and QML's `real` holds them
  exactly up to 2^53. A version above 2^53 fails loudly. Today the model's `revision` is an `i32`, incremented with `+ 1` (`crates/desktop-gallery/src/gallery/model.rs:393`).
- f64 properties; a `viewedFile` string; `loadedAnchor`; the `lastFileIndex()` invokable; `save_last_file(Option)`
  (reconcile with `docs/plans/TYPE_MISMATCH_VALIDATION.md` item 1, which owns the saved last file).
- ItemRef stamping on every queue hop.
- `to_i32` is already gone; `qt_int` (and its newer sibling `qt_int_exact`) are deleted; i32 conversions that remain carry a `qt-edge-bound` reason.
  `docs/plans/QT_SENTINEL_SWEEP.md` follows D29's id form.

**7.10 QML WindowView.**

**D30. View layer.** `WindowView.qml` (a plain Flickable plus a non-moving slot layer that is a sibling of its content item, P10) over a Rust `SlotWindow`. The ListView behaviours the views relied on are ported from Qt 6.12 and pinned by a golden table. `WheelListView.qml` is used today by `GalleryGrid.qml`, `FolderTree.qml`, `FolderPickerDialog.qml`, `LogPanel.qml`, `InboxPanel.qml` and `LibraryPanel.qml`. A plain Flickable, plus a non-moving slots layer that is a sibling of its content item, plus a
Repeater. Typed scalar signals; doubles throughout; `'f',0` formatting; `file` strings.

**7.11 Folder tree.** Today the tree is held whole three times: `FolderTree` (`crates/model/src/tree.rs`), the client's
`Tree` (`expanded` and `visible`, `crates/client/src/tree.rs`) and the Qt model (`crates/desktop-library/src/folders.rs`), whose
ListView owns `currentIndex`.

- Measured 2026-12-01 with an earlier whole-files count query: that query took 53.6 s cold, scanning the whole files index for the present-file counts. `FOLDER_COUNTS` (`crates/catalog/src/browse/read/tree.rs`) now reads each folder's own `folders.present` and no link, so the figure is not re-measured (row 7.11). The folder rows alone (`FOLDER_SIZES`) take 0.38 s.
  With the per-folder counts of 2.6 the build reads 559,138 rows, which is how the 10-30 s build target is reached.
- Streaming per-generation tree files; FolderModel as a `SlotWindow<Uniform>`; a model-owned `currentRow` with the ported
  rules and a native attached bar; a row LRU of at least 2·S. The tree stays merged across drives.

**7.12 Folder picker** (non-Windows). In RAM up to 4 MiB of names, synchronous; beyond that, spill-sorted on a worker into
a PagedFile with offsets, with generation cancel; a slot model. Today `pg_platform::dir::folders_in` runs on the GUI
thread (`crates/desktop-shared/src/picker.rs`).

**7.13 Crops.** A streamed list from the catalog (bordered files in scope), with a prepass refusal and unordered resume.
Today the ids come from the client's entries (`crates/desktop-gallery/src/gallery/edits.rs`) and go to `save_crops` and
`cut_borders(Vec<FileId>, confirmed: bool)` (`crates/app/src/library.rs`).

**7.14 Live pages.**

**7.15 Edit worker.**

**D33. GUI writes.** Ratings, turns, border marks and settings go through the window-writes thread (`crates/desktop-core/src/worker.rs`), and so do `save_view` and `delete_view` (`crates/desktop/src/shell.rs`, through `change_views`). `add_folder` runs on its own 'add folder' thread (`crates/desktop-library/src/library.rs`). Still on the GUI thread: `remove_folder` (same file), and the thumbnail cache's open and heal. Missing: the commit stamp and the client overlay held until it is covered (below). `docs/plans/GUI_THREAD_PLAN.md` overlaps this. On `crates/desktop-core/src/worker.rs` (the window-writes thread, an unbounded FIFO, drained by
`worker::stop`). It gains the remaining GUI-thread writes (`remove_folder`; 2026-12-18: `add_folder` stays on its own thread, `crates/desktop-library/src/library.rs:397-410`), a
FIFO cap of 1,024, and an ack carrying the commit stamp c, so the overlay (7.7) folds until c is covered. Deviation: an edit
shows at once and reverts if the write fails.

**7.16 Name index.** Measured 2026-12-01: not timed. The name filter is a per-row function with no index, so every search
reads the whole scope. The `names.sqlite` FTS5 trigram file (contentless, detail=none), with names padded with two U+0001,
opened as the Names role. Fed by the ChangeFeed in the Names pass (D17). Needles of 1 or 2 characters go through
`fts5vocab` term-range prefix expansion. It is used when Σ doc < scope/8; otherwise the build scans. Today every edit scans
the scope with `pg_contains` (`crates/query/src/lib.rs`).

**7.17 Opt-in range indexes** (Q-G1 a).

- `gallery.json` `grid.range_indexes` lists any of size, mtime, taken, megapixels and duration.
- **Build.** Each listed column is a 2.3 Shadow access path, `sh_<col>(value, id) WITHOUT ROWID`, built online as an
  Upgrade step. A plain CREATE INDEX is ruled out after the freeze (the guard refuses it on LARGE_TABLES; 2026-12-18: that guard is not built, since `git grep LARGE_TABLES` finds only docs, and the migrations are v2–v7, all additive).
- **Upkeep:** triggers covered by `difference_allowing`, so `mismatch()` stays None.
- **Readers:** the grid build and facets use the shadow when the range's candidate estimate is below scope/8. Results are
  identical to the scan.
- **taken:** the taken step (2.5) marks `sh_taken` not ready and rebuilds it.
- **Opt-out:** one DROP TABLE.
- **Cost:** 20-30 GB per column at 1B; 1-2 h online.

**Tests:**

- `ids(build_run) == ids(list_grid_reference)` across sort key × direction × query (Duplicates, name needles of 1 to 5
  characters, each range index) × scope × rules;
- VM steps per step are O(step);
- the delta proptest, with 50 chained refreshes at page size 1, with writes between pages; Duplicates deltas;
- the window, grid, tree and density laws at 2^31 + 2^20 + 7 and 2^40;
- the RefBook proptest; the golden ListView table, reproduced in Rust and by a real ListView;
- `tst_windowview`, `tst_gridrow`, `tst_viewer`, `tst_media_view`, `tst_foldertree_rules`, `tst_folder_picker_dialog`;
- picker order equals `PathBuf::sort`;
- overlay folding: a turn plus a refresh, a rating plus a delta, an out-of-order arrival;
- crop refusal writes nothing;
- name index: lag, tombstones, reset;
- range indexes: results equal the scan in every column, direction and scope, during a build and after; opt-out and opt-in
  round trip; `set_rating` at most 150 ms during the build.

### Phase 8: Verification harness, ledger, lints, docs

- **Files:**
  - `crates/scale/{src/bin/synth.rs, tests/scale.rs, expectations.toml}` (new crate)
  - `crates/catalog/src/fixture/synth.rs` (new)
  - `crates/testkit/src/{alloc.rs, ntfs.rs}` (new)
  - `crates/scan/tests/{usn_oracle, usn_faults, usn_vhd}.rs`
  - `crates/desktop/tests/qt_edge_lint.rs`
  - `crates/driver` (a `dhat-heap` feature, like the GUI binary's; a peak-memory field in its run results)
  - `tools/compare_shots.py`, `tools/shots/asserts/*.json`, `docs/perf/sql-plans.toml`
  - `Justfile` (`plans`, `scale-smoke`, `scale`, `usn-vhd`, `scale-dhat`)
  - `.github/workflows/{ci, scale}.yml`
  - `docs/SCALE.md` (new), `docs/plans/DATABASE.md`, `docs/reference/{STORAGE, HEAP_PROFILE, PROFILING}.md`
    (`PROFILING.md`'s dhat line still names the removed `gallery import`), `crates/README.md`
- **8.1 Generator.** Synthesizes a catalog in a child process, with every trigger-maintained value checked against its
  recount oracle: `folders.present`, `borders_due`, `pdq_indexed`, the `counts` row, `hash_runs`, `pdq_near`,
  `view_epoch`, `pairs_owed`, `hashes_due`, the `stale` counts and `bulk_walks`, links with several links per file, a folder row per directory, and for the
  journal rows a `folder_journal` consistent with a fake volume tree. It spans several volumes on several drives, so lanes run at once. Today the generators are the hand-listed
  fixture rows, `pg_scan::synthetic` (`crates/scan/src/synthetic.rs`, a synthetic folder tree for the benches), `crates/bench/examples/first_import_probe.rs` (a synthetic E:-shaped tree into a fresh catalog), and `tools/profiling/synthetic_library.py`, which writes real image files (its `large` profile is 200,000 files).
- **8.2 Ledger** (`just plans`): statement tags; class, temps, fan-out and total order; "`folders.path_key` and
  `mfolders.key` are immutable"; the read-transaction census from the VFS shim (1.2: max at most READ_TX_MAX per
  class, with offenders by read tag) beside the sampled live WAL against WAL_CEILING plus one batch (D31); the
  missing-writer allowlist (3.8); open findings.
- **8.3 Lints:** `qt_edge_lint`; autoindex, FK-index, no-upsert-on-analysis and no-REPLACE (2.1); partial-index literal
  terms; `pending_now` and `taken_now` usage; no bare `unchecked_transaction` for a read outside a
  tagged read. They join `tools/lint.py`. (`no_memory_temp` is built already, in `tools/boundaries.py`, which `tools/lint.py` runs.)
- **8.4 Assert scenarios:** `--synthetic-list`, `--dump-state`, `--bar-at`; `$Asserts` in compare-shots, run on the
  working tree only and failing on mismatch: `huge-list` at 2,148,532,231 and `huge-keys` at 4,294,967,303.
- **8.5** The scale harness and matrix are in §8. Docs are updated, including the journal operations guide (the driver's
  journal commands, fsutil, Q-S5).
- **8.6 Calibration** of the 3.9 cost-rung constants c_e, c_d, c_p and c_o, and of the 5.0 crossover, from the scale runs,
  into `expectations.toml`.

## 5. Alternatives considered and rejected

Each entry was proposed and not adopted. The reason is given so that it is not proposed again without new evidence.

**Memory:**

- A fixed configured RAM budget, a semaphore of interactive and background shares, a reservation derived from installed
  RAM (W = clamp(RAM/32, 0.5, 4 GiB)), a SQLite heap limit, a job-object ceiling, and budgets exposed in `gallery.json`:
  rejected by the user on 2026-11-25. The app is for heavy users; caps cost throughput. Size independence is kept
  without them (§1.2).

**Schema, rebuild and migration:**

- Keep the old catalog file at its path during a rebuild (copy without delete, +1× disk): rejected. The kept file is moved
  aside and protected by its change counter instead.
- A write fence that keeps the path: rejected. The moved file is kept, and its change counter catches any commit, so the
  rebuild restarts at Copy (KeptChanged).
- A two-hop swap: unnecessary, because D24 turns out-of-order UNIQUE constraints into droppable indexes.
- An `immutable=1` source for the kept file: rejected.
- A stepped in-place recount after every change: partly overturned. D22 keeps per-family cursors for definition changes.
- A plain CREATE INDEX on a large table after the freeze: refused by the guard. Shadow (2.3) is used.
- An id-order shadow backfill: 1B random inserts.
- A durable sort for bulk_due: the walk is cheaper.
- Version recomputes that let desktop values go stale while they run, or that rewrite a pending batch through live
  indexes: rejected. D20 keeps reads exact and writes no index pages.
- A snapshot, or an O(n) materialization at start, to make the cursor exact: rejected. D6 is a stated deviation instead.
- The status pair counter as total minus touching-missing: replaced by Σ bands.
- One coordinated migration for this plan and the catalog-size plan: unnecessary while the baseline is edited in place.

**Scan:**

- A durable per-row seen stamp (`file_seen`, a per-pass floor): rejected. SCAN_OPTIMIZATION Phase 3 measured the per-row
  stamp as most of a rescan's cost; the per-scan temp set is kept, and moves to disk (D2, D38).
- A per-root partition of the unpaired set, or anchors on folders: unnecessary, because `path_key` ranges are
  drive-exact and scan pairing reads the scan's own seen set (D9).
- Persisting a journal pass's claims to resume it across a restart: superseded 2026-12-07 by the resume guards (C′): the claims
  live in scan-keyed tables, and a resume checks guards (3.9). It was rejected while a restart abandoned the pass.

**Thumbnails:**

- Per-height laps, `todo`, `lost` and a walk cursor for every round (the 2026-11-07 D35): rejected. The shipped
  checkpoints make incremental rounds O(changes); paging (4.6) bounds the rest.
- A durability barrier, or synchronous=FULL, for the cache: not needed, because the cache is rebuildable.
- Skipping the decode at cache-full unconditionally: rejected. The memo (Q-T4 a) skips only while the stored rejection
  still matches.
- A snapshot of the cache taken at open: O(entries) at startup. The chunked heal on the writer was chosen.

**PDQ:**

- A per-run heavy bitmap (n/8 bytes of RAM): rejected.
- Query-major resolution: about 2 PB of work.
- The 2026-11-07 session clock (`pdq_batch`, `pend_batch`): moot, since the owed queue makes pairing independent of its
  timing (D25).
- Keeping the whole stored side in RAM: it is today's design, and it fails above 268M pictures.

**USN journal:**

- OpenFileById live values as the truth: the walk records directory-index values (§1.3, value truth).
- Ids in record order: changes the ids.
- Sealing sub-walk entries: they need no scratch.
- Opening every moved entry: moves under a DropSubtree skip the opens.
- Hashing the whole token: a new logon would force a re-probe. The projection is logon-independent instead.
- Dropping every logon-type SID: only the per-session SID (SE_GROUP_LOGON_ID) is left out; well-known logon-type SIDs
  change access, so they are kept.
- The per-folder count check, and polling every Foreign identity: too costly.
- Reading `$UpCase`: not openable unprivileged.
- Base-time link counts: admin-only, or O(n) opens.
- An elevated helper process for scanning: the privileged read is withdrawn (decided 2026-12-07); the helper is for MFT
  reads and journal sizing.
- One cursor per volume (the MFT plan's `volumes.next_usn`), shared by the roots on it: rejected, because each root's base walk
  or MFT read ends at its own position. The decided form is one cursor per root and volume (pairing rule C); roots with equal cursors on a volume share reads (Q-N1).
- `OpenFileById` live values and a `links` table for journal passes (the MFT plan's 2026-11-14 journal-pass design):
  replaced by this plan's 3.9, under the value-truth decision (Q-N1).
- ReturnOnlyOnClose or reason filtering.
- Trusting detachable buses by default: Q-S3 (a) instead.
- Auto-resizing the journal: resizing needs consent (Q-S6).
- Carrying `usn_*` through a rebuild: each NTFS root walks once after a rebuild.
- An unfiltered watch: most records would be the app's own writes.
- An in-order DFS walk: changes row ids (R3). (Hard-link winners no longer exist with a row per link.)
- A volume service: §1.3.

**Work lists and grid:**

- A `changed > last` cursor alone: misses deletions and renames. `files_log` is required.

**Qt edge:**

- Owning Flickable inertia: relies on private Qt logic (`qquickflickable.cpp:1150-1170`, `:1498-1531`).
- A ScrollWindow QObject property: rejected in favour of a Rust SlotWindow.
- Model-driven scroll bars for all views.
- Capping the lead L: synchronous slot assignment for viewport ± 1500 px is used.

**Startup:**

- A preparation that blocks the window: replaced by an O(1) preparation plus a progress window (D36).

## 6. Residuals: what is proven impossible to do better

Each residual is a cost that no design in this plan avoids, with the argument for why.

1. **R1. Rebuild disk ≥ size(old) + size(new), about 2 TB at 1B.** The old file is kept whole, and the new one holds every
   carried row, so two copies coexist at the swap. Only an in-place migration avoids this (RebuildTable, 2.3, after the
   freeze).
2. **R2. Rebuild time is Θ(n log n): 6-12 h on NVMe. A resume loses at most one bulk statement (one CREATE INDEX, at most
   about 30 min).** Every row is rewritten (Ω(n)); a B-tree over unsorted keys needs Ω(n log n) comparisons; SQLite fills an
   index only through one CREATE INDEX statement.
3. **R3. Huge-folder frame scratch is Θ(pending subfolders), only above 16K subfolders: about 8-20 B per frame on
   average, at most 27 + 2 B per name unit (frames relative to their parent, 3.1).** The walk
   pops frames LIFO (the frames pushed and popped in the walk loop of `crates/scan/src/walk.rs`, over the LIFO stack in `crates/scan/src/frames.rs`), so it visits subfolders in
   reverse listing order. Reversing an m-item one-pass stream with M words needs p·M ≥ m passes, and an in-order DFS would
   change row ids.
4. **R4. Moot** (the borders report went with the command line).
5. **R5. A missing toggle costs Θ(degree) reads, and `pdq_near` and band upkeep cost Θ(degree).** A toggle changes the
   presence of every incident pair; exact O(1)-report counters must move by that many.
6. **R6. CREATE INDEX holds one page buffer per PMA: index/32768, which is 1.6 MiB at 1B.** vdbesort opens every leaf PMA
   reader at merge time; no fixed PMA size makes the heap constant.
7. **R7. Moot** (the borders CSV).
8. **R8. Cold-cache removal and mark_missing cost Ω(uncorrelated indexes − 1) random reads per row: 3-80 h on NVMe,
   possibly months on a cold HDD.** SQLite B-trees have no batched update, and any order is sequential in at most one
   index. The parked lanes of a removal's volumes wait that long.
9. **R9. Moot.** The cross-OS lease concern (Windows and WSL sharing one catalog) went with the command line; the Linux
   container uses its own catalog.
10. **R-SCAN. A full walk reads every listed entry, plus one catalog identity probe per entry: 200-400 GB, 1-4 h at 1B.**
    It still runs for the fallback cases of 3.9. Without a filesystem change log, a change can be any entry, so every
    entry must be listed and compared with its stored state.
11. **R-PAIR. First-scan pairing costs about 20-25B B-tree probes.** Each fresh row needs its tier lookups, and the tiers'
    candidate sets have no common order (identity, folder and name, file_ref).
12. **R-PDQ. To be restated by the 5.0 design round.** Two bounds stand whatever the layout: a subquadratic exact Hamming
    join at d ≈ 8.5 log₂ n would refute SETH (Williams 2005; Alman and Williams 2015); and dense clusters cost Θ(k²) CPU,
    since the band counts determine every pair's band.
13. **R-TH1. A height with no checkpoint walks N rows once (14-28 h at 1B), resumable.** This covers a new height, a start
    over and an eviction reset. Nothing records which files lack a current entry at that height.
14. **R-TH2. The progress total is unknown while a first-pass walk is open.** A walk's owed count is a join across two
    databases.
15. **R-UP1. A changed version mark writes Ω(n) flag pages, about 1-2 h sequentially** (a catalog another build made;
    a bump only after the first release, `crates/model/src/versions.rs`). The flag lives in every row; a
    version-relative flag would need a permanent 30-40 GB index.
16. **R-RD. A converging read's final iteration is bounded by the rows changed during the previous iteration.**
17. **R-QT1. Flickable contentY drifts between idle frames. The double keeps 2^-11 px up to 2^40 px.** Reaching that takes
    about 4.6 years of continuous maximum-velocity flicking.
18. **R-QT2. Scrollbar resolution is about n/h items per bar pixel.** Exact reach is kept through the wheel, keys and
    reveal.
19. **R-QT3. Delegates per row are set by geometry: up to about 171K cells at 7680 px, T 60, 1:20 strips.** Only a product
    change to `clamp_aspect` or the minimum row height would lower it. (2026-12-18: the 171K does not match 7.8, which measures 127,368 items at 7680×4320 with aspect 0.05 (line 1864). The review's arithmetic (W 7680, T 60, aspect 0.05, `GAP` 4 at `crates/client/src/layout.rs:10`) gives about 1,100 cells per row, not 171K. I did not re-derive the cell width from the layout code, and whether 171K counts something else is not established, so the figure is left as it is.)
20. **R-Q1. Unindexed predicates cost O(scope) per query edit; every filter costs Θ(matches).** Range indexes are opt-in
    (7.17).
21. **R-RO. The ordered-sink spill holds up to the full output size in the extreme.** A row cannot be emitted before every
    earlier row exists.
22. **R-USN1. A journal pass lists a dirty folder of m entries in full (O(m)) in four cases:** a changed file denies
    FILE_READ_ATTRIBUTES to OpenFileById; a probe contradicts `open_by_id`; more than one intent-carrying name is
    non-ASCII; or m ≤ max(4096, 64k).
23. **R-USN2. Changes beyond the journal's MaximumSize between two passes, or during a base walk, force a full walk.**
    Resizing needs an administrator; the app offers a consented resize (Q-S6).
24. **R-USN3. A change of the token's access projection costs an O(dirs) access re-probe (about 5-25 min at 10-50M
    directories), instead of a walk.**
25. **R-USN4. Each pass costs O(volume records since the cursor) to classify, even for records outside the library.** The
    journal is per volume.

## 7. Open questions and accepted deviations

The decisions that were listed here are folded into their sections, and this paragraph says where each one lands:
the PDQ radius and the grid layout in 5.0 and 7.6; Q3 in D25; Q4 in D14; Q6 in 1.4; Q10 in the status; Q-T4 in 4.6;
Q-G1 in 7.17; Q-S1, Q-S6 and Q-N1 in 3.9; the memory rule in 1.2; Q-N2 in 6.1–6.4; Q-N3 in §4.

**Accepted deviations (Q-D).**

- **D6, cursor subset:** no failure row for a file deleted mid-pass. A file modified mid-pass waits for the next pass.
- **Scan:**
  - partial recording on a relist failure, or a stop inside a huge folder; a folder over the inline bound whose
    listing fails past it is a relist failure (row 3.1.4c);
  - out of space is typed;
  - **(J-a)** A hard-linked or held-open media file keeps the values last recorded when its directory entry in the library
    either (i) was already stale at its root's last full walk (changed through a link that no walk of the root lists, or
    written while open, before that walk), or (ii) belongs to a file that denies FILE_READ_ATTRIBUTES to OpenFileById.
    This lasts until the entry is refreshed and its folder is next relisted (which then queues a verification walk), or
    until the next full walk.
  - **(J-b)** Writes that bypass the NTFS change journal are seen only when their folder is next relisted, or at the next
    full walk (Q-S5, 30 days by default): another OS's NTFS driver on any disk, offline edits, chkdsk /f repairs and
    self-healing, an image restore that keeps the journal id and position. Detachable buses always walk unless opted in.
  - **(J-c)** An entry modified while a journal pass runs is recorded with the values read; the next pass corrects it.
  - **(J-d)** A folder with no journal record since the cursor, which would now fail to open or list for a non-access
    reason, is treated as readable as last listed until it is next dirty, re-probed, or walked.
  - **(J-e)** An ACE that names a logon-session SID on a library folder is re-evaluated only when the folder or its parent
    has a journal record, or at the next full walk.
  - **(J-f, kept only if the real-NTFS journal test shows that NTFS writes no record at a POSIX unlink before the last
    close)** A file POSIX-deleted while another process holds it open stays present until that handle closes.
  - **(J-g, 2026-12-02)** After an MFT read, a file whose directory entry was stale at the read is recorded with its
    file record's values, and the first relist of its folder (a journal pass or a walk) records the listing's stale
    copy instead: its values change once, so its `content_gen` goes up and it is imported again. A file with several
    links keeps the record's values while any link holds them (the per-link rule takes the greatest mtime). Measured
    2026-12-02 over every entry: 6 of 1.84M file entries on D: (data), 526 of 4.56M on C: (system; installers, `git`
    and backup tools leave entries stale for days), not counting NTFS's own files and changes made during the read.
- **Rebuild:** (a) to (j), in 2.2.
- **Upgrade:** ordering of ungated passes; the status line shows progress; a zone restart (non-Windows only).
- **Thumbnails:** `TotalsFixed` after open; a dropped PutOne under a stall; cache-full memo: a source that changed on disk
  without a catalog or cache change is not re-tried until the next such change; the kept height is never evicted for a
  put that cannot fit (4.5); a restored backup whose clock has already passed the cache's checkpoint is not detected
  (4.6).
- **Duplicates filter:** a missing member's status flip is not stamped (6.5).
- **Duplicates views** reflect a status flip when its trigger commits.
- **GUI edits** are optimistic, and revert on failure.
- **Write-back:** offline parking cadence; PROBE_WAIT; a job whose file is missing waits for it instead of being
  dropped (4.3); rotation's peak memory is one file's input, output and codec state (4.3).

**Open questions.** The recommended option applies unless the user says otherwise.

1. **Q-R1. Rebuild indexes.** (a) Regenerate every index from the rows, as today; this heals a corrupt index
   (recommended). (b) Copy unchanged tables' indexes through xfer: about 2× faster, but carries corruption over.
2. **Q-W1.** WAL_CEILING of 512 MiB (recommended), or larger. 2026-12-18: built as recommended (`crates/catalog/src/batch.rs:40`); closed.
3. **Q-W2.** PROBE_WAIT of 5 s (recommended), or longer. 2026-12-18: built as recommended (`crates/writeback/src/prober.rs:33`); closed.
4. **Q-S2. `unpaired_with_data` count.** (a) O(that root's unpaired rows), through `files_unpaired` (recommended). 2026-12-18: closed as built. The index is library-wide (`baseline.sql:514`; `pair.rs:519-526`), and the links model has no folder key on `files` for a per-root index; recorded as a deviation in Q-D. (b) A
   per-root counter, with triggers on every child table.
5. **Q-S3. Detachable volumes.** (a) Volumes whose bus type, hotplug or removable flags mark them detachable always walk,
   unless listed in `gallery.json` `journal.trust_detachable` (recommended). (b) Trust the journal on them by default.
6. **Q-S4. Cost crossover.** (a) When the estimated pass cost exceeds 0.8 × the walk's estimate, walk; results are
   identical (recommended). (b) Always use the journal when the ladder passes.
7. **Q-S5. Verification walks.** (a) A full walk per root every `journal.verify_days` (default 30, 0 = never), also queued
   at once by an unexplained difference in a relisted folder (recommended). (b) Never.
8. **Q-S7. Journal watch in the app.** (a) Watch each capable volume, and queue a Scans request 5 s after a relevant
   record; the watch never writes and releases the volume on lock or removal (recommended). (b) No watch.
9. **Q-G2.** Front-coded order keys for HDDs: not adopted (recommended). SQLite index pages cannot front-code.
10. **Q-G3.** Live mode ("N+", scrollbar off): not needed, since ProvisionalGeometry covers it (recommended: no).
11. **Q-G4.** Persist the current grid run across restarts (recommended: yes, as 7.5 has it).
12. **Q-SC1.** Where the weekly 10M and occasional 100M scale runs go: a self-hosted runner (recommended), or a local
    disk. Re-check the free space before choosing; a 1B library does not fit on D:.

## 8. Verification

**Harness:** `crates/scale/tests/scale.rs`, `#[ignore]`, `--test-threads=1`, driven through `pg_driver::Headless`.

- Catalogs at N and 10N come from a child `pg-scale synth`, cached by schema hash: smoke 100k and 1M, full 1M and 10M,
  manual 10M and 100M. They span two drives, so two lanes run at once.
- A counting global allocator (`crates/testkit/src/alloc.rs`); `pg-catalog/instrumented` (steps, authorizer,
  read-transaction spans); `peak_private_bytes` for the process.
- Samplers every 50 ms: the temp dir; `<catalog>.scratch/*` per owner; the PDQ store; grid runs; the WAL, with the WAL
  hook's frame high-water and WAL bytes per row.
- Journal rows run on the fake volume over synthesized catalogs. The real-NTFS and VHD suites are in `just test` and
  `just usn-vhd`.

**Assertion classes** (between N and 10N):

- **RAM:** Rust peak Δ ≤ max(4 MiB, 5%); the SQLite heap highwater flat; the process peak flat. No absolute ceiling: the
  measured peak is recorded beside the §2 estimate.
- **STEPS-N:** VM steps ratio ≤ 15 (O(n) passes).
- **STEPS-Δ:** O(changes).
- **STEPS-1:** flat (O(1), O(show), O(window), O(page)).
- **DISK:** the named sampler ≤ the stated bound.
- **WAL:** per-commit frames ≤ F + 64·P; live WAL ≤ ceiling + batch.
- **RTX:** max read transaction ≤ 2 s.

**Matrix: every §2 row has a scenario and an assertion.**

- **Scan walk.** First scan of one N-file folder, of N subfolders, of a balanced tree; a no-change rescan; a 10N-subfolder
  folder; validate and relist injection; a stop inside a listing; a first walk with mirror upkeep. RAM; STEPS-N; WAL;
  DISK (frames ≤ 20 B × N + one block; temp seen and identity sets; folder rows and `folder_journal` per directory).
- **Journal rescan.** A no-change pass at N and 10N; 10^4 and 10^6 records over N and 10N catalogs; a renamed folder of
  N/100 and of 0.5·N files; an R-A re-probe; a multi-root shared read; a stop in R and W, then the rerun. RAM; STEPS-1 for
  a no-change pass while the recurring sets are fixed; STEPS-Δ otherwise; WAL; RTX; DISK; equal to `--walk`.
- **Scan identity pairing.** Two roots; two drives with mirrored layouts; a drive root; save-overs; rebinds; ambiguous;
  moved; deleted; a renumbered volume; a stop between pages, then resume. RAM; STEPS (rows visited ≤ the scan's seen
  rows); 0 write transactions when nothing pairs; resume equals uninterrupted.
- **mark_missing and removal.** Remove an N-file single-folder root, with a same-named root on a second drive; delete N
  in one folder, then rescan; warm and cold timing; a scan request on another drive during a removal. RAM; WAL; STEPS-1
  per page; the other drive's lane runs on; time per row recorded (R8).
- **Work lists.** Import with a stub analyzer, hashes, placeholders and borders after the borders mark is changed; a
  stop at every fetch. RAM; examined ≤ n + stops × 4096; done == total.
- **Version marks.** Set the catalog's stored import, borders, zone, pairing and key marks to another build's at N and
  10N (the constants stay 1 before the first release, `crates/model/src/versions.rs`), stopped at every batch; a reader
  during Pass A. Preparation STEPS-1; Pass A no index writes; RTX; exact reads equal the oracle.
- **Status and writer counts.** `pg-driver status`; a writer drain of 10^5. STEPS-1.
- **Write-back queue.** Q failed rows; 10^5 parked on an absent root. `next_ready` STEPS-1; at most one probe per 30 s.
- **PDQ.** Scenarios and assertions from the 5.0 design round; at least: a fixed 10k new pictures against N and 10N stores,
  a lone picture, planted clusters, the cap crossed (more than 2^28 pictures at manual size). RAM flat in N.
- **Duplicates filter.** A k-member, mostly-missing run. Filter cost flat in k.
- **Thumbnail pass.** A first pass, stopped every page; an eviction reset; 1% persistent failures; an offline volume
  holding 20%; cache-full × 20 (memo); a mass seq bump; two heights. STEPS-Δ or STEPS-1 per round; RAM; DISK.
- **Thumbnail cache upkeep.** Heal due at E and 10E; evict at the cap with the kept height dominating. Open STEPS-1; RTX;
  evict steps per victim flat.
- **Grid.** Name and sorted builds; deltas of 1k and 3M; window scroll at 2^31 + 2^20 + 7 (periodic); a Duplicates-filtered
  refresh; the top-K preview. RAM (client ≤ 11 MiB + window bound; build transient flat); STEPS-Δ for refresh; DISK runs;
  RTX.
- **Name filter.** Needles of 1, 2 and 5 characters, rare and common. STEPS ∝ candidates; scan fallback at scope/8.
- **Range-filter indexes.** Opt in size and taken at N and 10N; build under concurrent writes; a taken step; a selective
  and an unselective range; opt-out. Results equal the scan; STEPS ∝ candidates; DISK ≤ 30 B per row per column;
  `set_rating` ≤ 150 ms during the build.
- **Folder tree.** Build plus slot scroll at 3e9 rows. RAM ≤ 4 MiB + slots; merged counts exact.
- **Facets.** With concurrent writes. RAM ≤ 70 MiB; DISK log.
- **Crops.** A crop list of N. RAM ≤ 2 MiB.
- **Folder picker.** 3×10^6 synthetic names. RAM ≤ 20 MiB; order equals the oracle.
- **Qt/QML edge.** `huge-list` and `huge-keys` assert dumps; window laws. Exact strings; slots ≤ S.
- **Catalog rebuild.** A forced rebuild at N and 10N; kills at random points. RAM flat; DISK temp ≤ 2.2 × the largest
  index; no WAL; resume identical.
- **Post-freeze migration.** A synthetic RebuildTable(files) and Shadow. DISK ≤ start + batch + delta; `set_rating`
  ≤ 150 ms during Shadow.
- **Startup.** A normal open; an open needing a rebuild. Open STEPS-1; window after 300 ms; cancel ≤ 100 ms.
- **SQLite temp and WAL.** Every scenario. WAL; RTX; temp per owner.
- **Whole process.** All passes on two lanes in one process, including a journal pass and the watch. RAM (flat); the
  measured peak recorded beside the §2 estimate.

**Self-checks** (feature `self-check`): an injected O(n) Vec fails the Rust flatness check; a single-transaction 10N update
violates WAL; a 5 s reader violates RTX; an injected per-sub-walk-entry intent fails the journal DISK bound.

**Commands** (once, at the end):

```text
just build && just lint && just test   # unit, oracle, proptest, plan guards, qt-edge lint, golden ListView, journal oracle and faults
just lint-qml                          # qmlcachegen: no fallbacks
just plans                             # ledger: tags, plans, temps, fan-out, total order, read-tx census, allowlist
just shots                             # includes $Asserts (huge-list, huge-keys), failing on mismatch
just scale-smoke                       # 100k and 1M (also in Windows CI)
just scale                             # 1M and 10M, weekly
just usn-vhd                           # elevated: journal delete, recreate, wrap, rollback and clone; volume lock
just perf --update                     # the instruction-count gate (callgrind, Linux container)
just scale-dhat <pass> <size>
```

`just plans`, `just scale-smoke`, `just scale`, `just usn-vhd` and `just scale-dhat` are new (Phase 8).

**Oracles kept in-tree:**

- **Scan identity pairing:** `reference_pair`, `reference_mark_missing` and the reference walk.
- **Journal rescan:** `pg-driver run --passes scans --walk` at the same checkpoints (A and B catalogs; all-J, mixed and
  abandoned schedules), on the fake volume (with parent ambiguity) and on real NTFS.
- **Work lists:** the old `pending_*` SQL.
- **Upgrade:** today's `set_*_version` bodies, `owe_pairs_again`, `recompute_keys`, `mark_unheld_missing`.
- **Status:** `old_status`.
- **Write-back:** the old query, kept as `NEXT_READY_REFERENCE` (`crates/catalog/src/queue.rs`).
- **Rebuild:** the `cfg(test)` `copy_tables`.
- **Thumbnails:** today's `pending::work` merge, and the old evict ORDER BY.
- **PDQ:** brute force, and today's in-RAM join.
- **Duplicates filter:** the EXISTS forms.
- **Grid:** `list_grid_reference` (today's `list_grid`).
- **Range-filter indexes:** the unindexed scan of the same query.
- **Tree:** today's `folder_tree`.
- **Facets:** the per-facet statements.
- **ListView:** the golden table, reproduced by a real ListView.

## Critical files for implementation

- `crates/catalog/src/baseline.sql`
- `crates/catalog/src/core.rs`, `schema.rs`, `rebuild.rs`, `lifecycle.rs`, `work.rs`, `roots.rs`, `pair.rs`, `removal.rs`
- `crates/jobs/src/pipeline.rs`
- `crates/scan/src/walk.rs`, `frames.rs` and `run.rs`, `journal.rs` (new), and the `mod` line in `lib.rs`
- `crates/platform/src/usn.rs` (new)
- `crates/thumbs/src/pending.rs`, `crates/thumbcache/src/writer.rs`
- `crates/import/src/pairs.rs`, `crates/dedup/src/join.rs`
- `crates/client/src/grid.rs`, `crates/catalog/src/browse/read/grid.rs`
- `crates/library/src/lane.rs`, `coordinator.rs`
