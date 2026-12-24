# Startup plan: the window comes first, and every long step is visible

> Record: content as of commit `449a1b0a`, 2026-12-16.

**Goal.** The window is on screen about a second after launch, whatever the catalog needs. Work that takes longer than a
moment is shown in the window, with real progress where it can be measured, and can be stopped. Work that does not have to
finish before the app is usable does not hold the app back.

**The user's words (2026-12-16):** "having the app process things while the GUI is not shown is very bad UX. [...] other
users would think its not working at all".

This plan covers the time from launch to a usable window, the background work that starts with it, and the close. It was
written from six read-only investigations of the code and of the run logs. Claims are marked *measured* (a log or a query),
*read* (the code says so), or *inferred* (neither run nor reproduced).

## Status

One row per task. A row changes state only when its evidence (a commit, a file and line, a log, or a test) is recorded in
the row.

| ID | Task | State | Evidence | Next |
|---|---|---|---|---|
| **Phase 1. Fixes that need no new screen and no new schema** | | | | |
| 1.1 | Folder tree reads `folders.present` | Done (`2d3e1a0e`) | `FOLDER_COUNTS` (`browse/read/tree.rs`). Tests: `the_stored_counts_are_the_links_after_every_write` (both path rules), `lists_read_the_order_index` (the query plan). | Time it on the real catalog |
| 1.2 | Grid total from `folders.present`; hidden count from `verdicts_rejected` | Done (`2d3e1a0e`) | `total_sql` and `hidden_sql` (`browse/read/grid.rs`). The same two tests. | Time it on the real catalog |
| 1.3 | `show_list` maps only the entries with queued turns | Done (`2d3e1a0e`) | `turned_entries` (`gallery_state.rs`). Test: `the_turned_entries_settle_a_read_as_all_the_shown_ones_do`. | See the freeze gone in the app: that the map causes it is inferred |
| 1.4 | No whole-file copy before an additive migration (`keeps_copy`) | Done (`2d3e1a0e`) | `Migration::keeps_copy` (`schema.rs`), `ensure_room_to_migrate` (`lifecycle.rs`). Tests: `an_additive_migration_makes_no_copy_and_needs_little_room`, `a_failed_migration_leaves_the_version_it_found`, `a_migration_needs_twice_the_file_only_to_keep_a_copy`. | — |
| 1.5 | A rebuild whose building file is missing starts its copy again | Done (`2d3e1a0e`) | `building_state`, `Run::can_go_on` (`rebuild.rs`). Tests: `a_rebuild_whose_building_file_is_gone_copies_again`, `a_rebuild_stopped_while_it_starts_its_copy_again_finishes_at_the_next_start`, `a_rebuild_killed_inside_a_batch_goes_on_from_the_batch_before`. | — |
| 1.6 | Small preparation faults (the list in the phase) | Done (`2d3e1a0e`) | `room_left`, `note_kept_copies`, `flush_folder_of` (`rebuild.rs`), `vacuum_has_room` (`lifecycle.rs`), `name_the_build` (`schema.rs`), `root_sets.rs`. Tests: `the_room_asked_for_is_what_is_left_to_do`, `the_kept_copies_are_named_and_an_unfinished_one_removed`, `a_vacuum_needs_room_for_its_temporary_file_and_its_log`. The folder flush after a rename has no test. | The temp drive's room in a rebuild goes with 3.3 |
| **Phase 2. Schema 6: the lane totals are counted in the background** | | | | |
| 2.1 | One cursor, `meta.upgrade_root_sets`, and the gated `scope_state` view | Done (`d8940cd4`) | `v6_root_sets_gate.sql`. It also fixes the order of the sets' keys, so all ten triggers are made again and every file is counted again (see 2.1). Tests: `root_sets_is_the_recount_after_every_write_of_a_random_sequence` (three batch sizes), `a_migrated_catalogs_lane_totals_are_those_of_a_fresh_one_with_its_rows`, `the_scope_triggers_find_their_rows_by_key`. | — |
| 2.2 | `Step::RootSets` in the Upgrade service; the fill leaves the open | Done (`d8940cd4`) | `upgrade.rs`, `run_upgrades` (`coordinator.rs`). Tests: `a_count_stopped_between_batches_goes_on_after_the_next_start_with_its_totals_unknown_meanwhile`, `the_passes_are_told_before_the_lane_totals_are_counted`. | Its progress on screen is 7.1. Time it on the real catalog |
| 2.3 | The fill resolves each folder once | Done (`d8940cd4`) | `root_sets::FILL`. In memory, 200,000 files: 5.7 to 6.6 us a file against 30 to 42 before, with the same rows. Test: `the_counts_batch_reads_only_its_files` (the query plan). | — |
| 2.4 | A folder merge applies its difference (the plan's fallback was a recount) | Done (`d8940cd4`) | `root_sets::across_a_move`, used by `tree::move_folder` and `tree::merge_folder`. The random sequence has merges, of roots too. | — |
| 2.5 | A moved folder's files are not held in memory | Done (`d8940cd4`) | The same function: a temporary table, on disk. | — |
| **Phase 3. The preparation reports and stops** | | | | |
| 3.1 | `PreparePhase` and `PrepareWatch` with counts and units | Done (`6f1300d8`) | `catalog/src/progress.rs`, `model/src/progress.rs`. Tests: `a_rebuild_counts_its_phases_to_their_ends` (from the first row, and from a point it goes on from), `a_log_left_behind_is_recovered_and_told`. | — |
| 3.2 | `PrepareWatch::stopped`, `Error::Cancelled`, `interruptible` | Done (`6f1300d8`) | `catalog/src/interrupt.rs`. Tests: `a_stop_before_the_change_begins_changes_nothing` (byte for byte), `a_stop_in_any_phase_is_a_stop_and_the_next_start_goes_on`, `a_rebuild_stopped_at_every_point_resumes_to_the_same_catalog`. | — |
| 3.3 | Each step reports and stops as its table row says | Done (`6f1300d8`) | As 3.1 and 3.2. A stopped safety copy leaves no partial file (the same test). | — |
| 3.4 | The lock wait polls, reports and stops | Done (`6f1300d8`) | `Lock::take_while`. Test: `a_wait_for_another_preparation_is_told_and_can_be_stopped`. Seen in the app, offscreen, with the lock held by another process. | — |
| **Phase 4. The window first** | | | | |
| 4.1 | `App::open_with`, the `Opening` value, the open on its own thread | Done (`6f1300d8`) | `desktop-core/src/opening.rs` (5 tests, a panic among them), `desktop/src/startup.rs`. The driver prints the steps (`driver/src/main.rs`, `Steps`). | — |
| 4.2 | Root window with a `Loader`; `GalleryPage.qml`, `OpeningView.qml`, `Preparing.qml`, the `Startup` object | Done (`6f1300d8`) | `tst_preparing.qml` (7 tests). The confirmation dialogs, now in the page, still centre on the window (`tst_dialog_placement.qml`, made behind a `Loader`). `findChildren` sees behind the `Loader`: 10 images and 10 timers counted, and the run settled. Debug build, offscreen, 24 files: app open at 109 ms, first frame at 422 ms, ready at 505 ms. | See it in a real window. Record the two new `just shots` scenarios |
| 4.3 | A failed open is shown in the window | Done (`6f1300d8`) | `OpenFailed.qml`; `test_a_failed_open_says_why_and_can_be_tried_again`. A screenshot run on a missing catalog folder ends with status 1 in 1.5 s. | See it in a real window |
| 4.4 | Closing during the preparation | Done (`6f1300d8`) | `OpeningView.closeRequested`; two tests: it ends with the opening, or after 2 s. Not seen with a real window. | See it in a real window |
| 4.5 | One instance per catalog | Done (`6f1300d8`) | `desktop-shared/src/instance.rs`, `cpp/instance.cpp`. Run with real processes, offscreen: a second start ended in 1.2 s; a start after a kill opened; a start while the lock was held waited and opened once it was free. That the first window comes to the front is not seen yet. | See it in a real window |
| 4.6 | Wording | Done (`6f1300d8`) | `wording/locales/en/text.ftl`; `a_preparation_says_its_step_and_how_far_it_is`. | — |
| **Phase 5. Nothing else holds the start** | | | | |
| 5.1 | The first drive read does not block | Done (`911da1b2`) | `catalog/src/drives.rs`, `platform/src/mounts/reader.rs`, `app/src/mount_watch.rs`. Tests: `the_app_opens_while_the_drives_do_not_answer`, `a_late_listing_brings_its_drives_online`, `a_late_identity_brings_its_drive_online`, `a_wait_for_the_drives_can_be_given_up`. Not seen with a drive that sleeps. | — |
| 5.2 | The thumbnail cache opens after the window | Done (`911da1b2`) | `thumbcache/src/lib.rs`, `app/src/library.rs`. Tests: `the_app_opens_while_the_thumbnail_cache_is_locked`, `a_cache_is_handed_out_before_its_file_is_open`, `a_stale_cache_is_moved_aside_and_deleted_later`. | — |
| 5.3 | The window does not wait for the graphics device | Done (`911da1b2`) | `desktop-media/src/gpu_device.rs`. Test: `a_device_that_never_comes_is_given_up`. Not seen with a driver that hangs. | See it in a real window |
| 5.4 | Catalog folder checks, the log's attach, and the PipeWire probe | Done (`911da1b2`) | `platform/src/{qt_env,audio}.rs`, `log/src/pipeline/install.rs`, `desktop/src/startup.rs`. Test: `the_window_waits_a_moment_for_another_run`. The Linux code (the PipeWire child, `qt_env`) is not compiled yet. | `just check-linux` |
| 5.5 | The start reads are delivered, not waited for | Done (`911da1b2`) | `App::open_with`; `Point::call` is gone. | Measure the first frame on a quiet machine |
| **Phase 6. The first pictures** | | | | |
| 6.1 | First page before the full list | Not started | — | Decided (Q2) |
| 6.2 | The start gate is split: library after the first page, saves after the full list | Not started | — | After 6.1 and 6.3 |
| 6.3 | A background refresh never cancels the user's read | Not started | — | `LIVE_SCAN_VIEW_PLAN` steps 6 and 7 |
| 6.4 | The window says what it is reading | Not started | — | — |
| 6.5 | Saved list on disk, window over it | Not started | — | `BOUNDED_MEMORY_PLAN` Phase 7 |
| **Phase 7. Background work is visible** | | | | |
| 7.1 | Status rows for upgrade, removal, hide and the startup sweep | Not started | — | — |
| 7.2 | The startup sweep stops on quit and reports | Not started | — | — |
| 7.3 | The library's start has its own thread and can be stopped | Not started | — | — |
| 7.4 | Set-aside indexes built after the open | Not started | — | Decided (Q5); after C6, C11 and C13 of `FIRST_IMPORT_FOLLOWUPS_PLAN` |
| 7.5 | `VACUUM` leaves the open and becomes an action | Not started | — | — |
| **Phase 8. Closing** | | | | |
| 8.1 | The window stays until the user's writes are saved | Not started | — | `GUI_THREAD_PLAN`, section Shutdown |
| 8.2 | Everything else stops under one deadline | Not started | — | Decided (Q6): 5 s |
| 8.3 | Windows ending the session saves the last state | Not started | — | `GUI_THREAD_PLAN`, section Shutdown |
| 8.4 | Spans for the parts of the close that have none | Not started | — | — |
| **Phase 9. Measure and tidy** | | | | |
| 9.1 | Start budget in the `startup` record | Not started | — | — |
| 9.2 | Stale statements in other plans corrected | Not started | — | — |

## The user's decisions

The user answered yes to all six on 2026-12-16. Work started the same day, with Phase 1, once the lane plans were committed
(`f04370f2`).

| ID | Question | Decided |
|---|---|---|
| Q1 | May a migration that only adds things run without first copying the whole catalog? | **Yes.** A crash cannot damage the catalog, since each migration commits with its version number. What is lost is going back to an older build. A migration that rewrites the user's rows keeps its copy |
| Q2 | Build the first page now, or go straight to `BOUNDED_MEMORY_PLAN` Phase 7? | **Build it now.** Phase 7 is large and not started. The query and the gate split carry over; only the model's handling of a partial list is thrown away |
| Q3 | What does a second launch do? | **It brings the open window forward.** If the first one is closing, the new one says so and waits. Today both run |
| Q4 | What does closing the window during the preparation do? | **It stops at the next safe point, then exits.** After 2 s the process ends anyway: every step resumes or repeats (after 1.5) |
| Q5 | May the indexes a stopped import left out be built after the open? (`FIRST_IMPORT_FOLLOWUPS_PLAN` D13; reverses the user's decision of 2026-12-09) | **Yes, but later,** once that plan's C6, C11 and C13 are built. Until then they are built on the preparing screen |
| Q6 | How long may the process live after its window has gone? | **5 s.** Logged closes took 0.6 to 4.8 s; the limits in the code add up to about 82 s |

## What happens today

### Before the window

`desktop::run` (`crates/desktop/src/lib.rs:154`) calls `app::open` on the main thread at line 221, before it makes the Qt
application. `Main.qml` is loaded hidden and shown at line 282. So everything the open does happens with nothing on
screen, and `pg_library::open_catalog` (`crates/library/src/lib.rs:94`) passes no progress listener: the steps report to
nobody.

| # | Step | How long | Can it stop? | Goes to |
|---|---|---|---|---|
| 1 | Waiting for another copy of the app to finish its own preparation | No limit (read) | No | 3.4, 4.5 |
| 2 | Finishing an interrupted rebuild | Minutes to hours at this size (inferred) | No | Preparing screen |
| 3 | Rebuilding the catalog | Minutes to hours at this size (inferred) | No | Preparing screen |
| 4 | Copying the catalog aside (47 GB) | Minutes. One run died after about 14 minutes of copy and migration (measured) | No | Gone for additive migrations (1.4) |
| 5 | Migration SQL | Short for versions 2 to 5: none touches library rows (read) | No | Preparing screen |
| 6 | Counting the lane totals | About 30 minutes for 97.6 million files (measured, 2026-12-16) | No | Background (2.2) |
| 7 | Building indexes an interrupted import left out | 1.5 to 2.5 minutes for both (estimate, `FIRST_IMPORT_FOLLOWUPS_PLAN` D13) | No | Preparing screen, then background (7.4) |
| 8 | `VACUUM`, when owed | Minutes (inferred); almost never owed | No | An action (7.5) |
| 9 | Replaying SQLite's log after a crash | Depends on its size | No | Preparing screen |
| 10 | Catalog folder checks | Under 5 ms; no limit on a sleeping or network drive | No | 5.4 |
| 11 | First drive read | 3 to 45 ms; 10 s at worst (5 s + 5 s) | No | 5.1 |
| 12 | Thumbnail cache open | 6 to 17 ms; no limit on its lock | No | 5.2 |
| 13 | QML load and graphics device | Most of the 0.6 to 1.5 s to the first frame; no limit if the driver hangs | No | 5.3 |

With nothing owed, the whole of `app.open` took 37 to 89 ms in nine runs (measured). The window is late only when there
is work to do, which is when the user most needs to see it.

### After the window

From the `startup` record of nine runs, 10 to 15 December (measured):

| | First frame | Tree shown | First pictures |
|---|---|---|---|
| Empty library (one run) | 1.3 s | 1.3 s | 1.3 s |
| 55.8 million entries (one run) | 0.7 s | 49 s | 8.6 min |
| 97.6 million entries (seven runs) | 0.6 to 1.5 s | 21 to 103 s | 18 to 24 min |

- **The tree** counts every present link (`FOLDER_COUNTS`, `crates/catalog/src/browse/read/tree.rs:11`), though
  `folders.present` already holds each folder's count, kept exact by triggers (`baseline.sql:856`). Nothing reads it.
- **The grid** waits for the tree, since one reader thread runs both. It then counts the scope's links, which took about
  200 s, and reads every row into memory: 97.6 million entries of 80 bytes, 7.8 GB.
- **The window freezes** when the list arrives (1.7 to 6.5 s, measured). Replacing the big list froze it for 28.5 s once and
  41.9 s once.
- **The library waits for all of it.** Scans, imports, removals and upgrades start only after the first list is shown
  (`StartGate`, `crates/client/src/controller/start.rs`), and nothing on screen says so.
- **The startup sweep** of orphaned thumbnails ran 7 to 182 s in most runs, with no status row.

### After the close

The process lived 0.6 to 4.8 s after its first service ended (measured, nine runs; the true time is longer, since the close
itself is not logged). The stated limits add up to about 82 s, and five waits have none.

## Decisions

Ids are this plan's own. These follow from the code; the user's own decisions are Q1 to Q6 above.

- **ST-D1. One window with a `Loader`.** `GUI_THREAD_PLAN` (section Startup) and `BOUNDED_MEMORY_PLAN` (D36, 2.7) describe two
  different designs, neither built. This plan takes the first: a root window that loads the page once the app is open. The
  second needs two engines and a handover between two windows. D36's separate preparing window is superseded.
- **ST-D2. A normal start looks as it does today.** If the open has ended when the root window is ready, the page is loaded
  before the window is shown. No preparing screen flashes past.
- **ST-D3. The preparing screen has its own progress value, not `Control`.** `BOUNDED_MEMORY_PLAN` 1.8.5 planned an adapter to
  `Control`. It does not fit: its `PhaseGuard` holds a span entered on one thread (`crates/jobs/src/control.rs:924`), and each
  `begin` starts the clock and the rate again (`:724`), so a step that reports thousands of times never shows a rate.
- **ST-D4. A step leaves the preparation only if the app is correct without it.** The migrations and a rebuild stay: this
  build's queries cannot read an older layout. The lane totals, the left-out indexes and `VACUUM` can leave.
- **ST-D5. A number that is not ready is shown as unknown, never as zero or a partial sum.** An import whose total reads 0
  ends at once as complete (`crates/import/src/lib.rs:352`).
- **ST-D6. This plan owns schema 6.** It is the gate of 2.1. It comes after 1.4: today any migration copies the catalog and
  asks for twice its size free.
- **ST-D7. No memory caps, and nothing held in memory grows with the library.** 6.1 does not meet the second half: the full
  list still follows the first page. 6.5 does.

## Phase 1. Fixes that need no new screen and no new schema

Each is independent of the others.

### 1.1 Folder tree

Read `fo.id, fo.path, fo.present, v.serial` from `folders` joined to `volumes`, where `present > 0`. Same rows, same numbers.
Reading the folder rows alone was measured at 0.38 s for 559,138 folders, so the tree should take about a second instead of
21 to 103 s (inferred). The comment on `FOLDER_SIZES` ("a few thousand rows") is corrected.

`LIVE_SCAN_VIEW_PLAN` step 3 says this lands "with step 2, never before it". That rule protects the hiding of unsettled
rows. Reading the stored count changes no number, so this part is taken out of step 3.

### 1.2 Grid total

The count in `read_grid` (`crates/catalog/src/browse/read/grid.rs:200`) becomes `sum(folders.present)` over the scope's merged
folders (`folders_mid` serves it). The hidden count is driven from the rejected files (`verdicts_rejected`) instead of from
every link of the scope. Together these took about 200 s (measured), and the total can be shown at once.

### 1.3 The freeze when a big list is replaced

`show_list` copies every entry shown into a `BTreeMap` (`crates/desktop-gallery/src/gallery/model.rs:239`). Its only reader
tests `prior.turns_queued > entry.turns_queued` (`gallery_state.rs:370`), which an entry with no queued turns can never pass.
So filter the map to `turns_queued > 0`. That the map is the main cost of the 28 to 42 s freezes is inferred from the memory
jump beside them (to 23.6 and 26.6 GB). The 1.7 to 6.5 s of layout and copying stays until 6.5.

### 1.4 The copy before a migration

`Migration` gains `keeps_copy: bool`, beside `rebuilds_tables` (`crates/catalog/src/schema.rs:68`). It is false for versions 2
to 5 and for 6.

- With it false: no `back_up`, and `ensure_room_to_migrate` asks for what the migration writes, not twice the file.
- The failure text names a kept copy only when one was made (`open.rs:357`).
- Nothing deletes old `.pre-vN.bak` files today. The preparation logs the ones it finds, with their size. Deleting them stays
  the user's act.

### 1.5 The rebuild that can get stuck

`restart_copy` deletes the building file, then writes the manifest (`crates/catalog/src/rebuild.rs:1962`). A process killed
between the two leaves a manifest that says Index or Verify and no building file.

Two of its three callers repair themselves at the next start: another build's digest, and a changed kept file, are both found
again. The third, `restart_without_rows`, is not: the next start opens an empty building file, fails with "no such table", and
does so at every start after that (read, not reproduced).

**Fix:** in `phases`, a missing or unready building file at Index, Verify, Derive or Finish sends the manifest back to Copy.
This comes before 3.2 and 4.4, which make a kill in the middle of a rebuild an ordinary event.

**Found while fixing it:** a kill inside a copy batch threw the whole copy away. It leaves the batch's journal beside the
building file, and the check of that file opened it read-only, which can't roll a journal back. The failed read was taken for
"no building file", and the copy started from the first row. The check now opens the file for writing, and an error that says
nothing of its contents is returned instead of guessed at.

### 1.6 Small preparation faults

- `fill_owed_in` runs `count(*)` over all files before its first report: 62 s (measured). `counts.files` has the number.
- A leftover `.partial` copy can make the room check refuse the retry that would replace it. Remove it before the check.
- `check_room` asks for three times the file plus 1 GiB at every rebuild phase, including the ones that write little. Ask for
  what is left to do.
- The rename that finishes a copy is not followed by `sync_folder` (`rebuild.rs:132`).
- A stop between a change and `written_by` (`open.rs:409`) leaves the older build's name there. Write it with the change.
- The room check for `VACUUM` ignores its temporary file.
- The comment at `lifecycle.rs:423` says a rebuild owes a `VACUUM`. It does not.

**Found, not fixed:** a rebuild's index sorts write to the temp folder, which is often on another drive, but the room check asks
for all of it on the catalog's drive and does not look at the temp one. With a full temp drive the rebuild stops with "the disk
filled" and names the wrong drive. It belongs with 3.3, where each step's room is known.

### Tests for Phase 1

- The tree from `folders.present` equals the old query after inserts, moves, removals and a rebuild, under both path rules.
- The new total equals the old count for every scope. The hidden count equals the old pass, with files at two links.
- `settle_turns` gives the same list with the filtered map as with the full one.
- An additive migration makes no copy and passes with little room; a `keeps_copy` one still copies; a failed one leaves the
  version it found.
- A rebuild killed inside `restart_without_rows`, between the delete and the manifest, finishes at the next start.

## Phase 2. Schema 6: the lane totals are counted in the background

**Why, when this catalog's count is nearly done.** Two cases bring it back:

- any catalog that comes from version 4;
- **a folder merge, today.** `move_folder` recounts the whole library inside the scan's transaction when the folder's new place
  already has a row (`crates/catalog/src/tree.rs:290`). At this size that holds the write lock for many minutes (inferred from
  the fill's speed), while every other writer gives up after 5 s. Version 5 brought this in, so the user's catalog has it now.

This phase does not depend on the window work, and the second case is the reason it comes early.

**Corrected while building it (2026-12-16):** the second case does not happen in the app. The walk is the only caller of
`move_folder`, and it moves a folder only when no row is at the new place (`Writer::enter`, `crates/catalog/src/writers.rs`), so
the recount was reached by tests alone. The merges that do happen are the keys step's, which adjusted no count at all (2.4).

### 2.1 The gate

`counts` already works this way (`crates/catalog/src/counts.rs:1`): a row below the cursor is counted and kept by the
triggers; a row at or above it is left alone until the count reaches it.

- **One key, `meta.upgrade_root_sets`.** It is both the Upgrade step's progress and the gate. The migration sets it to 2^62
  ("all counted") when nothing is owed, else to `root_sets_after + 1`, so a partly made count is kept.
- **The gate goes in the `scope_state` view** (`WHERE f.id < cursor`). Every link and file trigger, and `leave` and `join`, read
  the file's state through it, so they fall silent above the cursor without being recreated. The fill and `BACKFILL` read an
  ungated copy of the view.
- **Only the three `scope_thumbs_*` triggers are recreated:** they read `files` directly.
- **`scope_files_before_change` is not recreated by itself.** It has to be older than `scope_files_clear_marks`
  (`v5_scope_counts.sql:340`); recreating it gave a count of -1 in the probe.
- **The end sets 2^62,** not the last file id, or later files would never be counted.

**A fault of version 5, found by the test and fixed here.** A set's key is its root ids in ascending order. The triggers built it by
scanning `roots`, taken to be in id order, but SQLite scans the narrower index of `folder_id`, so the ids came in the order of
the roots' folders. Where the two orders differ, a file linked in two roots was taken out of the row `1,2` and added to `2,1`, and
the totals drifted. Two points above change with it:

- **All ten triggers are made again,** in their old order, with the scan pinned to the table (`NOT INDEXED`). The order they are
  made in keeps `scope_files_before_change` older than `scope_files_clear_marks`.
- **Every file is counted again.** A count of version 5 cannot be told from one that drifted, so the key starts at 0 for any
  catalog with files, and neither a finished nor a partly made count is kept. This costs one background count.

Why it is exact: a batch adds its files and moves the cursor in one write transaction, so any other writer sees each file as
either counted or not. `files.id` is never reused, and new files land above the cursor.

A probe ran 300 random sequences of writes against an interrupted fill and matched the recount at every step
(`C:\Users\Torres\AppData\Local\Temp\claude\s\315319662046\scratchpad\fill_probe.py`). It covered new and deleted files, link
changes, moves between roots, import marks and thumbnail failures. It did not cover adding or removing roots, folder merges or
border marks, and it used Python's SQLite, not the bundled one. The same probe run with today's triggers and no gate gave wrong
counts for every kind of write, so the fill cannot simply be moved as it is.

### 2.2 The host

`Step::RootSets`, last in the Upgrade service (`crates/catalog/src/upgrade.rs`, `coordinator.rs:2120`). The service has the
lease, the batches, the stop between batches and the retry. The fill leaves `Prepare::run` (`open.rs:370`), and `fill_owed` no
longer counts as a change there (`:292`).

While the count is owed, `root_set_total` (`crates/catalog/src/cursors.rs:745`) returns `None`. The import and the borders
pass already handle an unknown total. No `Need` waits for this step.

**Found while building it:** the service woke the passes a step had held back only when every step was done. With the count last,
they would have waited for it too. They are now woken when the last step they wait for has landed
(`Catalog::run_upgrades_telling`), also when another copy of the app landed it, which used to wake no one.

### 2.3 The fill's query

It walks from each link's folder up to the volume's root, twice. Resolving each distinct folder once per batch gave the same
rows for 2.5 to 6 times less time, depending on folder depth (measured in memory, 200,000 files, depths 3 to 10). The run of
2026-12-16 used about 0.7 of a core, so the disk also costs something: the gain on the real catalog is not known.

### 2.4 Folder merges

A merge empties `root_sets` and sets the cursor to 0 in its transaction, and the service counts again afterwards. The totals
read as unknown meanwhile. The keys step merges folders with no recount at all (`upgrade.rs:665`), which leaves stale sets when
a merged folder is itself a root (inferred); it does the same.

A count that starts over for one merge is a lot of work for a small change. An exact delta for a merge is better if one can be
shown to be right; the test below is written so that either passes.

**Built as the delta.** The files under the folders are written down with their sets and states, the merge runs with the gate at 0,
which silences every trigger, and the files that differ afterwards leave their old row and join their new one. It is all in the
merge's own transaction, so no one else sees the gate closed. A plain move is the same function.

**Found, not fixed:** `move_folder` onto the row of one of its own parents (`/a/b/c` moved to `/a` while `/a` still has its row)
would make a loop in the tree and recurse without end. Nothing reaches it today, for the reason given at the top of this phase. A
new caller would need a check first.

### 2.5 Moved folders

`root_sets::under` collects every file below a moved folder in a `Vec` (`root_sets.rs:213`). It becomes a temporary table, which
is on disk.

### Tests for Phase 2

- `root_sets_is_the_recount_after_every_write_of_a_random_sequence` (`cursors.rs`, uncommitted), with fill batches interleaved
  at sizes 1, 7 and 100,000, roots added and removed, merges, and border marks. The comparison reads a marks count as a reader
  does: one of another run is no count.
- Version 4 to 6, and version 5 to 6 with a wrong row in it, each written to while the count is under way; and an empty catalog.
- A kill between two batches; an owed total reads as unknown and the import still runs.
- No scan transaction recounts the library after a merge.

## Phase 3. The preparation reports and stops

### 3.1 What a step reports

- `PreparePhase` gains `Wait` (another copy holds the catalog) and `Recover` (SQLite's log is replayed). `Migrate` names its
  versions.
- `PrepareProgress` gets `phase(..)` for a new step and `count(done, total)` within one, with a unit: files, bytes, or "i of n".
  A phase per batch, as `Totals` does today, would be thousands of them.
- `open_catalog` takes the listener and passes it on.

### 3.2 How a step stops

- `Prepare::stop(&dyn Fn() -> bool)` is checked between batches. A long single statement runs under
  `interruptible(conn, stop, work)`, made from the watcher thread of `deferred_ddl.rs:200`. SQLite's progress handler is not
  enough: it is not called during a bare `count(*)`, a checkpoint, or the second half of a `VACUUM` (read in SQLite 3.55).
- A stop becomes `Error::Cancelled` in one place, around `run()`.
- Nothing is interrupted before the exclusive hold (`open.rs:299`): `meta_text` and `newer_mark` read an error as "absent", so an
  interrupt there could lead to a wrong decision. The last stop is before `begin_marks`.

### 3.3 Step by step

| Step | Shows | Stops | After a stop |
|---|---|---|---|
| Waiting for another copy | Elapsed time | At once | — |
| Replaying the log | Its size, no fraction | No | — |
| Copy aside (only `keeps_copy`) | Bytes of bytes | Between chunks | Starts again; the partial file is removed |
| Migration | Version from and to | Between migrations | Goes on from the last one |
| Rebuild: rows | Rows, by key position | Between batches | Goes on |
| Rebuild: indexes | "i of n" and the elapsed time | Interrupts the index | Repeats that index |
| Rebuild: checking rows | Rows, by key position | Between batches | Goes on |
| Rebuild: counts | Step i of n | Between steps | Goes on |
| Rebuild: finish, flush, swap | Name only; short | No | — |
| Left-out indexes | "i of n" | Interrupts the index | Repeats that index |
| `VACUUM` (until 7.5) | Elapsed time, no fraction | First half only | Repeats |

`BOUNDED_MEMORY_PLAN` 2.7 asks that a cancel exit within 100 ms. The steps marked "No" cannot promise that, which is why 4.4
ends the process after 2 s.

### 3.4 The lock

`Lock::take` blocks for good (`crates/dbfile/src/lock.rs:31`). The preparation tries every 50 ms instead, reports `Wait`, and
checks its stop.

### As built: where Phase 3 differs from the text above

- One trait, `PrepareWatch` (`phase`, `count`, `stopped`), in place of `PrepareProgress` and a separate `Prepare::stop`: the
  one that shows a step is the one that stops it, and one value is passed instead of two.
- The room on the drive of SQLite's temporary files is not checked beforehand: the largest index's size is not known, and a
  refusal that is wrong is worse than a build that stops. When the room runs out, the error names the temporary drive too,
  if it is another one (`Error::OutOfSpace`).
- The safety copy's phases were reported in the wrong order: its bytes were told under the log's merge. It is now the merge,
  the copy, then the flush.
- A count in rows is shown as a percentage, because the keys' gaps are counted too.

### Tests for Phase 3

- Each step's counts only go up and end at their total.
- A stop at every `point` of a rebuild, then a resume, gives the same catalog as an unbroken run.
- A stop raised before the exclusive hold changes nothing on disk.
- A held lock: `Wait` is reported, and a stop ends it.

## Phase 4. The window first

### 4.1 The open on its own thread

- `App::open_with(config, &progress, &stop)`; `App::open(config)` stays for the driver and the tests, and the driver prints the
  steps to stderr.
- `crates/desktop-core/src/opening.rs` (new) holds an `Opening`: the latest progress, the stop flag and the outcome. Updates go
  to the Qt thread through `pump::deliver`, at most ten a second.
- `App` is `Send + Sync`, and no step of `App::open` was found to need the main thread (read).
- A panic on the open's thread is caught and reported as a failed open.

### 4.2 The window

- `Main.qml` keeps only the root window, the `Startup` object and a `Loader`. Its content moves to `Page.qml`. `Preparing.qml` is
  the screen shown meanwhile.
- The page loads only once the app is open. So the roughly 80 calls to `app::get()`, which panics before that, are not touched.
- **Fast start:** the open ends before the root is ready; the page is loaded, then the window is shown, as today.
- **Slow start:** the window is shown at once in the app's background colour. After 300 ms the preparing screen appears: the
  step in plain words, a bar (moving without a fraction where there is none), the count, the elapsed time, and one line saying
  that closing the window is safe.
- **What has to move with care:** the title, `current`, `ready` and `shellCore` (read by `cpp/screenshot.cpp`), `onClosing`,
  `onActiveChanged`, and the `firstFrame` stage, which must go on timing the page and not the preparing screen.
- **Check first:** that `findChildren` in `screenshot.cpp:87` still finds the objects behind a `Loader`.

### 4.3 A failed open

Shown in the window, with **Try again**, **Open folder** and **Quit**. Trying again needs the `Config` made anew. A failure before
Qt exists keeps its native box. On Linux that box does nothing today (`message.rs:18`), so there the window is the first time the
user sees the reason.

### 4.4 Closing meanwhile (Q4)

The screen says "Closing…" and the stop is raised. If the open has not ended after 2 s, the process ends. An open that ends late
drops its `App`.

### 4.5 One instance (Q3)

A lock per catalog folder, and a way to reach the instance that holds it. A second launch activates the open window and exits.
If the first is closing, the second shows "Finishing the last session…" and waits. The command-line driver is not an instance:
it goes on sharing the catalog as now.

### 4.6 Words

Added: waiting for another copy, recovering after an unexpected stop, stopping, a form with bytes, a form "i of n". Changed:

| Now | Why | Instead |
|---|---|---|
| Making the new catalog's indexes | Also shown when there is no new catalog | Building the catalog's indexes |
| Counting the lane totals | "Lane" is our word | Counting files per folder |
| Carrying the catalog's rows into a new layout | Internal | Moving your library to the new format |
| Copying the catalog aside | Unclear | Making a safety copy of the catalog |

### As built: where Phase 4 differs from the text above

- The app starts opening before Qt does, so the two run side by side. Before, Qt waited for the open.
- The window reads the progress every 100 ms while it shows it (`Startup.refresh`), in place of updates sent to it. Sent
  updates held to ten a second can drop the last one before a long quiet step, and the old step would stay on the screen.
  The end is still delivered (`pump::deliver`).
- The page is `GalleryPage.qml`, because Qt's controls have a `Page`. What is shown before it is `OpeningView.qml`, apart from
  `Main.qml`, so the tests can run it with a stub open and without the gallery.
- The lock is `window.lock` in the catalog's folder, held until the process ends. A `QLocalServer`, named by a hash of the
  folder's path, answers while the window is open. The second process gives the first the right to take the foreground.
- A run that gets no answer waits and asks again every 500 ms: the first may be busy, or not listening yet.
- `--screenshot` runs take no part in the lock. `--opening=preparing` and `--opening=failed` hold a screen for a screenshot.
- The process can still end while a step is running (after the 2 s). Every step is crash-atomic, so this is what a kill is.

### Tests for Phase 4

- A stub open that takes 5 s: the window is shown first, the text after 300 ms, then the page.
- A fast open never shows the preparing screen.
- A failed open, then Try again; a panic in the open; a close during the open.
- A live reload during the preparation. `deadline.rs:67`, which pins text of `Main.qml`, follows the move.
- `tst_preparing.qml`, and a `just shots` scenario for the preparing screen.

## Phase 5. Nothing else holds the start

### 5.1 Drives

Start with `MountTable::unknown()` and read on the worker. Only the carry of an old full-path layout needs a known table
(`open.rs:310`, `rebuild.rs:1439`); it waits for one, and says so. One deadline covers the listing and the identities.

Two faults have to be fixed first, or a late first read would leave drives offline (both read):

- A late listing raises only `REBUILD` (`crates/app/src/mount_watch.rs:90`). That reads without relisting, so a volume never
  identified stays unready (`crates/platform/src/mounts/reader.rs:141`), and the read still counts as a success.
- `SystemReader::due`, the retry for unready volumes, is called only by tests.

### 5.2 Thumbnail cache

Start with `ThumbCache::disabled()` and put the opened cache in a slot once it is ready. The thumbnail pass waits for the slot. A
stale cache is renamed, a new one is made, and the old one is deleted in the background.

### 5.3 Graphics device

The window does not join the device's thread without a limit (`desktop/src/lib.rs:267`). If the device is not ready, Qt makes its
own, which `keep_qt_device` already allows. A hung driver probably hangs Qt's too (inferred), so the wait is logged by name.
On Linux, `choose_video_decoding` sets an environment variable, which must not race the new threads.

### 5.4 Folders, the log, and PipeWire

- The catalog folder's checks move into the open, so a sleeping or network drive shows the window with "Opening your library…".
- The log attaches off the main thread; its records already wait in memory.
- On Linux the PipeWire probe must run before any thread starts, and a hang there blocks `main`. It runs in a child process with
  a time limit.

### 5.5 Start reads

`Point::call` waits on `recv()` with no limit, behind the lane's own open of the catalog. The three start reads run in the open's
thread and are handed over with it.

### As built: where Phase 5 differs from the text above

#### Drives (5.1)

- A catalog asks for the drives through `DriveSource` (`catalog/src/drives.rs`): the table as it is, or a wait of at most 30 s.
  Only the carry of a full-path layout waits. The window then says "Waiting for your drives to be read".
- A volume of a table nobody has read is `VolumeState::Unread`, not offline: no mark, no failed picture, no retry timer. Its
  pictures are asked for again when the volume comes online.
- What would have taken an unread table for unplugged drives waits for the first read: the lanes' probes, the writer (it would
  have parked every change, with an error), the temp files left behind (tried on a thread of their own), and an added folder.
- A listing that outlives its read is used when it answers. An unready volume is identified again after 5 s, then at doubling
  intervals up to 15 minutes. With a kept listing and a new one both wanted, the kept one is read and shown first, so a listing
  that is always slow still gives a table.

#### Thumbnail cache (5.2)

- The cache is the slot: `ThumbCache::opening` makes it and `ThumbCache::fill` opens its file on the `thumbs-open` thread. Until
  then it serves and keeps nothing. The thumbnail and placeholder passes and the startup sweep are owed until it is open, and
  the job is not quiet before that.
- What the rows miss meanwhile does no harm. An entry of other content is never served, as its source differs, and the sweep
  drops the entries of deleted files.
- A thumbnail asked for on screen waits for the cache until 1 s after the cache was made. The usual open takes a few
  milliseconds, and making the first screen from the originals takes far longer.
- A stale cache is moved to `thumbs.sqlite.stale`. It is deleted on a thread nobody waits for, or by the next start.

#### Graphics device (5.3)

- The window waits at most 2 s after its QML has loaded. Without the device, Qt makes its own, and videos decode on the CPU in
  that run. A device that comes later is let go, and both are logged (`gpu.device_missing`, `gpu.device_late`).
- A device whose thread could not start, or panicked, is no longer made on the window's thread: that had no limit either.
- Off Windows the two decoding lists are set before any thread starts (`platform/src/qt_env.rs`).

#### Folders, log, PipeWire (5.4)

- The opening's thread claims the catalog's folder and asks the other run to show its window. The window's thread waits up to
  500 ms for the folder and 1.5 s for that run, so a second launch normally ends without a window of its own.
- The log made its file while holding the lock that every record takes, so a slow drive would have stopped every thread that
  logs. The file is now made with the lock free. A run's end waits at most 2 s for a log that has no file yet.
- The PipeWire question is asked in a forked child that has 2 s. A child that hangs or crashes counts as a PipeWire that can't
  be used.

#### Start reads (5.5)

They are made on a pooled connection in the open's thread. `Point::call` is gone.

#### Measured (debug build, offscreen, 24 pictures, 2026-12-16)

- With `thumbs.sqlite.lock` held by another process for the whole run the app opens in 101 ms, the first frame is at 552 ms, and
  every picture is shown (made from the originals). A second start on the same catalog ends in 1.7 s, `cargo run` included.
- A normal start's first frame is at 438–617 ms, with one at 915 ms and the first run after the build at 995 ms. Phase 4 had
  417–432 ms in most runs. The machine was 37–71% busy with other programs this time, and the time before `main` grew too, so
  the two can't be compared: measure again on a quiet machine.

Found by the tests, and not caused by this phase: 7 tests of `thumbs/src/pending.rs` had failed on Windows since `8bc76645`. Their
files were on volume 1 while their root was on `D:`, and the walk reads the volumes of the roots. A scan can't make such rows. The
fixture is corrected (`files_on_their_folders_volume`).

### Tests for Phase 5

- A listing that never returns, and an identity that never returns: the open ends, and a late answer brings the drive online.
- A cache lock held elsewhere: the app opens without thumbnails, then has them.
- A graphics device that never comes: the window is shown.

## Phase 6. The first pictures

### 6.1 First page first (Q2)

The same query in name order with a `LIMIT`, around the last file where there is one, shown before the full read begins.
`mfolders.key` and `links_mn` serve it with no sort, so it should take seconds (inferred; measured on a synthetic catalog before
any figure is promised). The other orders have no index, so they show the name-order page marked as still sorting, or wait with
progress. The full list then replaces the page without moving what is on screen.

### 6.2 The start gate

Split in two:

- `StartLibrary`, after the tree and the first page: scans, imports, removals and upgrades begin.
- `Started`, after the full list: the session's saves and the last file's selection, as today.

It cannot simply be opened earlier. Each pass that changes something lists the library again, and a new listing cancels the one
being read (`crates/app/src/reader.rs:300`). A read of 20 minutes would start over each time and never land. Hence 6.3 first.

Two effects of today's gate go away with it: a folder or sort chosen before `Started` is lost if the window closes, and the library
panel says there are no folders until the library starts.

### 6.3 Refreshes

Background reads get their own reader threads, and a scheduler that never cancels the user's read: `LIVE_SCAN_VIEW_PLAN` steps 6
and 7, brought forward. They are tracked in that plan; this row only records the order.

One more cost is known: the full read is one transaction, so SQLite's log cannot be trimmed while it runs. Its backlog rose from
895 to 47,390 frames during one refresh (measured). With imports running beside the first read this matters more, and 6.5 ends it.

### 6.4 What the window says

| Place | Today | Then |
|---|---|---|
| Top bar | "Loading…" and a small spinner | "97,582,067 files · reading 12%" |
| Grid | Nothing | "Reading your library: X of Y files", then the first page |
| Tree | "All folders" with 0 (inferred) | "Reading folders…", no number |
| Library panel | The text for an empty library | The folders, read at the open |

### 6.5 The lasting fix

`BOUNDED_MEMORY_PLAN` Phase 7: the list is a file on disk, kept between runs, and the window holds only the rows near the view. An
ordinary start opens the saved list and applies what changed. It ends the 8 GB, the freezes and the long transaction.

It needs three additions there: the name order also shows its first step at once; the first page is sought around the last file;
and the saved list is shown before its refresh ends. Its estimate of 20 to 30 minutes for a billion files should be made again: at
today's row rate it is about 2.7 hours (inferred).

### Tests for Phase 6

- The first page equals the start of the full list, in both directions and with filters; its query plan has no sort.
- The library starts after the tree and a partial list; saves wait for the full one; a last file outside the page is still found.
- A `Scanned` event during the user's read does not cancel it.

## Phase 7. Background work is visible

- **7.1 Rows.** `rows_of` (`crates/desktop-library/src/lane_model.rs:106`) makes rows only for crops and lanes. The upgrade, the hide job,
  the delete job and the startup sweep get rows, with counts where the work has them. The comment at `coordinator.rs:2472` already
  claims one for deletes.
- **7.2 The startup sweep** checks for quit and reports what it has examined. Whether it must run at every start, or only when
  something was removed while the app was closed, is looked at with it.
- **7.3 The library's start.** It runs on the thread that also saves ratings, preferences and the session
  (`crates/desktop-library/src/library.rs:258`), so a slow `keys_first`, which may wait 10 minutes for another process, holds all of
  them up. It gets its own thread, a stop and a row. `LibraryService::stop` sees only a start that has finished
  (`crates/app/src/library.rs:883`), so a close during one can leave the job running: a start that ends after a stop stops itself.
- **7.4 Left-out indexes (Q5).** After C6, C11 and C13 of `FIRST_IMPORT_FOLLOWUPS_PLAN`, they are built after the open. The import
  list, pairing, placeholders and thumbnails wait for them, and the row says so. Browsing does not.
- **7.5 `VACUUM`.** It holds the write lock throughout, so it does not belong in idle time either. It becomes "Compact the catalog"
  in the Library panel, with the passes parked.

### Tests for Phase 7

- Each job shows its row while it runs, and none after.
- The sweep stops on quit. A close during `keys_first` starts no service afterwards. A rating is saved while `keys_first` waits.
- An owed `VACUUM` does not delay the open.

## Phase 8. Closing

1. **The window stays until the user's own writes are saved.** After 200 ms it says "Saving…", with "Quit anyway" and "Keep
   working". `GUI_THREAD_PLAN` (section Shutdown) has the full design. Today `worker::stop` waits 2 s
   (`crates/desktop-core/src/worker.rs:67`) while a write may wait 5 s for the lock, so a rating made just before the close can be
   lost (read).
2. **Then the window goes, and everything else stops under one 5 s deadline** (Q6), in the order of that plan's steps, on a
   worker while the event loop still answers Windows. At the deadline the log names what was left, and the process ends. Merges,
   sweeps and the cache all resume.
3. **Windows ending the session** is not handled: neither `commitDataRequest` nor `aboutToQuit` is. The last state is lost (read).
   Also designed in that plan.
4. **Spans** for the point lane's join, the engine's drop, Qt and the graphics device: in six of nine closes more than half the time
   was in or around them, unnamed.

Waits with no limit today, each to be covered by the deadline: the catalog reader's join, the point lane's join
(`crates/app/src/point.rs:190`), `waitForDone` (`crates/desktop/cpp/providers.cpp:174`), the thumbnail cache's queue, and the Qt and
graphics teardown. Pooled connections are dropped without a merge; only the keeper merges.

### Tests for Phase 8

- A stuck point read, image job and drive worker together: the process ends within the deadline and names them.
- A rating queued behind a lock held for 4 s is saved.
- A second launch during the close waits, then opens.

## Phase 9. Measure and tidy

**9.1** The `startup` record gains the time to the window, whether the preparing screen was shown, each step's time, the first
page, and when every picture on the first screen is sharp. Targets, counted from the launch. They are goals of a test: a slower
start causes no error.

| | Measured | Target |
|---|---|---|
| Cold: window on screen, nothing owed | 1.3 to 2.1 s (the last five starts, 20 and 21 December, without emptying the file cache) | 1.5 s |
| Cold: the right photos in place as tiles, in any sort, and the visible part of the folder tree | Photos 1.3 to 2.2 s, in name order only; in another sort after the whole list. Tree 4.5 to 10.8 s | 2 s |
| Cold: every picture on the first screen sharp, videos included | Not recorded. Loading 55 to 100 pictures from E: takes 0.3 to 1.2 s (calculated) | 3 s |
| Repeat start: window on screen, nothing owed | 0.6 to 1.5 s (nine runs, 10 to 15 December; which were repeat starts is not recorded) | No slower |
| Window on screen, work owed | When the work ends | The same as with nothing owed |
| Longest freeze, replacing the big list | 42 s | 1.7 to 6.5 s after 1.3; none after 6.5 |
| Process gone after the window | 0.6 to 4.8 s | 5 s at most |

- **Cold** means that Windows' file cache was emptied before the start (`tools/purge.ps1 -Full`, elevated). 9 of 10 starts on the user's
  library have to meet the target. The user runs them or agrees to them.
- They hold for the last folder, without a filter, in every sort. A start that converts the catalog is not counted.
- If the photos' drive sleeps, the first two targets still hold, and the tiles say that the app waits for the drive.
- They are checked in stage 4 of the [roadmap](../ROADMAP.md), and again in stage 5 with the server not yet running.

**9.2** Other plans to correct:

- `BOUNDED_MEMORY_PLAN`: D36 and 2.7 superseded by ST-D1; 1.8.5 by ST-D3. It also says the migration list is empty (line 410) and
  that the cache's heal runs in the open (396, 566, 1940). Both are out of date.
- `GUI_THREAD_PLAN`: marked not started, though the point lane, the start reads and the window's write thread exist.
- `LIVE_SCAN_VIEW_PLAN` step 3: 1.1 is taken out of it.
- `LANE_TOTALS_PLAN`: the fill moves out of the open; merges owe a recount.
- `FIRST_IMPORT_FOLLOWUPS_PLAN` D13: decided, option B (Q5, 2026-12-16). `FAST_FIRST_IMPORT_PLAN` D4, which it reverses, says
  so too.
- "Edit the baseline, there are no migrations" in `FAST_FIRST_IMPORT_PLAN`, `NTFS_MFT_SCAN_PLAN` and the other plans that repeat it.

## Order of work

1. **Phase 1.** It removes most of the waiting for the tree, the long freezes and the 47 GB copy, with small changes.
2. **Phase 2,** for the folder merges. It can also wait until after Phase 4; nothing there depends on it.
3. **Phases 3 and 4 together.** The screen needs the progress, and the progress needs the screen. This is what the user asked for.
4. **Phase 5,** then **7.1 to 7.3** and **Phase 8.**
5. **Phase 6** can start after Phase 1 and run beside the others: 6.3, 6.1, 6.2, 6.4. 6.5 follows its own plan.
6. **7.4** and **7.5** last. **Phase 9** as each part lands.

## Not checked

- The stuck rebuild (1.5) and the lost rating (Phase 8) come from reading the code. Neither was reproduced.
- The query plans on the real catalog, and whether it has rejected files.
- The time of a first page from a cold disk.
- How long a folder merge's recount really takes at this size.
- How Windows treats the process if it ends the session after the window has closed.

## Order across the plans (2026-12-16)

This section comes from a review of Phase 6 and of the plans around it, made while Phase 5 was being built. The other plans'
states are from their status tables and were not checked against the code. The order is a recommendation.

**The user's decision (2026-12-16):** the plans are not mixed. A part of this plan may be temporary, and be changed or removed
later by another plan.

### Phase 6 as the order uses it

The ids in this section are these. They differ from Phase 6 and the Status table above, which are not changed yet: their 6.2
(the start gate split) and 6.5 (the saved list) leave this plan, and 6.3 no longer takes steps from `LIVE_SCAN_VIEW_PLAN`.

| ID | Task | What it covers |
|---|---|---|
| 6.0 | The cut dialog | The cut takes the files counted when the dialog opened. Today `cut_borders_confirmed` collects them again from the list at the confirmation, so a list that lands in between changes what is rewritten, with no backup (read, not reproduced) |
| 6.1 | First page, then the full list | One read that hands over its first rows early, before the tree and the total are read |
| 6.2 | Changes are saved at once | The folder, the sort and the last file no longer wait for the full list (`StartGate`, `selection_pending`, `listing_save_pending`) |
| 6.3 | Separate reader threads | The list, the filter counts and the quick reads (details, Reveal, turns) don't wait for each other. A refresh waits for the list being read and doesn't cancel it |
| 6.4 | Progress | "97,672,357 files · reading 12%", never the page's count as the total (ST-D5). It counts the rows examined, not the matches |
| 6.5 | The full list over several connections | After 6.1. All of them must see the same state of the catalog |

While the list is partial (6.1):

- An edit made on the page is kept when the full list lands. Today edits are noted only while `loading` is true, and showing a
  list sets it to false.
- A Reject in the viewer doesn't start the read again.
- The last file is selected once, not at each list shown before the start is over.
- The photo at the top stays where it is. Its row neighbours may change once, because rows are filled from the list's start.
- A Reveal waits for the full list before it says that a file is gone.
- Cut and crop are off. The End key and the viewer's last photo don't take the page for the whole library.
- A rare filter shows its matches as they are found.
- A sort other than by name waits, with progress.
- The page has its own hidden count: `show_list` asserts that a list read in full came with one.

Out of this plan:

- **Starting the library early.** The full read is one transaction, so SQLite's log can't be trimmed while it runs, and past
  512 MiB a background batch pauses and then writes anyway (`hold_wal_under_ceiling`). Each pass that changes something would
  also ask for the whole list again. The library starts after the full list, as today.
- **The saved list on disk.** It is `BOUNDED_MEMORY_PLAN` Phase 7, which replaces 6.1's reading.

What stays until those plans land: the 8 GB in memory, the freeze of 1.7 to 6.5 s when the full list lands, and a full read
after each scan or import that changes something.

### The order

| # | Work | Plan | Why here |
|---|---|---|---|
| 1 | The cut dialog | 6.0 | It can rewrite files the user didn't confirm. Small, and depends on nothing |
| 2 | Finish Phase 5 | This plan | Being built |
| 3 | First page, saves, reader threads, progress | 6.1 to 6.4 | Ends the longest wait |
| 4 | The full list over several connections | 6.5 | Scans and imports start sooner too |
| 5 | Status rows, a start that can be stopped, the close | 7.1 to 7.3, 7.5, Phase 8 | The close is built once: `FIRST_IMPORT_FOLLOWUPS_PLAN` C10 and `GUI_THREAD_PLAN`, section Shutdown, cover the same work |
| 6 | Long catalog writes don't fail the user's edits | `FIRST_IMPORT_FOLLOWUPS_PLAN` C5, C6, C11, C13; then 7.4 | 7.4 waits for C6, C11 and C13 |
| 7 | SQLite's log stays bounded | `FIRST_IMPORT_FOLLOWUPS_PLAN` C1, C3, C7, C14 | Before reads and scans run side by side |
| 8 | How a scan keeps its progress and resumes | `FIRST_IMPORT_FOLLOWUPS_PLAN` W15, C4, L2, L5, R1, R2 | It changes the code the live view builds on |
| 9 | New files are settled during a scan | `LIVE_SCAN_VIEW_PLAN` 1 to 4 | After 8, so it is written once |
| 10 | The change feed, then the list on disk | `BOUNDED_MEMORY_PLAN` 7.1, 7.3 to 7.5 | Ends the full reads after each change, and replaces 6.1's reading |
| 11 | The new grid view | `BOUNDED_MEMORY_PLAN` 7.6 to 7.10 | Ends the 8 GB and the freeze |
| 12 | Live updates, then the early library start | `LIVE_SCAN_VIEW_PLAN` 5 to 12; the old 6.2 | Safe once a refresh is small |
| 13 | MFT and journal scanning | `NTFS_MFT_SCAN_PLAN`, `BOUNDED_MEMORY_PLAN` 3.9 | A separate track. It uses the per-folder record of 8 (`FIRST_IMPORT_FOLLOWUPS_PLAN` L12) |

Phase 9 goes along with each step. Steps 6 to 8 matter most for a large import: if one is coming soon, they go before 5. The
E: import is finished (read in the catalog: the scans have ended and no file is pending), so what
`FIRST_IMPORT_FOLLOWUPS_PLAN` places "before the app's next start on E:" no longer comes first.

### Decided 2026-12-19: how catalog writes are organised

Needed before step 6. Steps 1 to 5 don't depend on it.

- `GUI_THREAD_PLAN` wants one writer thread for everything. It is not started.
- `BOUNDED_MEMORY_PLAN` 1.4.1 built a queue (the FIFO write gate) in which several writers take turns. The import plans made
  since build on it.

**Decided:** keep the queue (the FIFO write gate), and take from `GUI_THREAD_PLAN` only what it doesn't cover: edits shown as pending, and the
shutdown.

### Measured for this section (2026-12-16)

On the real catalog (97,672,357 files), read-only:

| | Result |
|---|---|
| A start with Phases 1 to 4 built | Open 0.1 s, first frame 0.9 s, tree shown 7.3 s, first pictures 20.9 min |
| The list's read in that start | 20.7 min. The whole wait is about what it was before Phase 1, although the old count of about 200 s is gone |
| A first page of 500 rows in name order, at 8 places, both ways | 12 to 22 ms, with no sort in the plan. Part of it may have been cached |
| The scope's total from `folders.present`, for all folders | 6.5 s. It runs before the list's first row |
| A first page with a 5-star filter | 5.7 s |
| The largest folder | 9,159,781 files, so a page has to be found inside a folder too |
| Rejected files | None |
| The list's rows over 1, 4 and 8 connections | About 110,000, 300,000 and 430,000 rows a second: two short runs each, with the app reading at the same time |

The thumbnail cache is off in the user's preferences, so the first pictures are made from the originals, which also need the
drives to have been read (5.1). 9.1 should time the pictures and not only the list.
