# Plan: background job, open items

> Record: content as of commit `4d05bf28`, 2026-12-17.
> Superseded in part by `VOLUME_OFFLINE_PLAN.md`: the 15 s place TTL (`PLACE_TTL`) and the writer's 30 s offline recheck described here are gone (steps 12 and 13).
> The work of 2026-12-17 is the commit on top of that one.
> Pruned 2026-12-01 (HEAD `5e5d0da9`): items the code does and whose named test exists were removed. The file and the
> named symbol or test are the reference; lines drift, so few are cited.
>
> Owned by other plans, not repeated here: read-error retry, the attempt counter and the failure ledger
> (`IMPORT_FAILURES_PLAN.md` item 5); zero-listing and volume-change refusals, and the waiting-root state
> (`MOUNT_POINTS_PLAN.md`); lanes, the busy requeue, unplugged roots and the pairing cooldown (`MULTI_DRIVE_LANES_PLAN.md`);
> the notification ledger (`NOTIFICATIONS_PLAN.md`).
>
> **Built (2026-11-25), where the build departs from the text:**
>
> - Section 5: `ScanError` is `Removed`, `LeaseLost` and `Failed` with fields, each carrying the committed pairing (boxed).
>   A pairing batch's results join the total only after its commit, so a rolled-back batch adds nothing.
> - Section 6: the re-pend of the malformed pictures is its own write transaction at the start of the write phase, not
>   one of the pair writes; it checks each row in that transaction.
> - Section 7: the length check is `ChangedWhileRead` (a `Read` failure). The import counts it as `changed`, and the
>   hashes pass leaves the file owed. Other passes retry it as a read.
> - Section 10: a cache failure sets `Cx::said`: a failed round for the backoff, with no `RoundFailed` of its own. The
>   streamed merges are `pg_thumbs::pending::work` and `pg_library::removals::sweep_orphans`. There is no
>   `ThumbCache::pending`: the bench calls `pg_thumbs::pending_work`, and the merge is checked against the earlier one,
>   kept as an oracle in the test `the_walk_and_the_changes_are_todays_merge_at_any_page_size` (`thumbs/src/pending.rs`).

## Status

Each row is the section's open work as of 2026-12-17. The run behind "Done" is in Verification.

| Section | Task | State | Evidence |
|---|---|---|---|
| 1 | Manual checks in the app | Not done | see Verification |
| 2 | A request taken in a round is routed, not dropped | Done | `a_scan_asked_for_between_a_rounds_two_reads_is_routed_not_dropped`, `a_scan_of_a_folder_in_no_root_is_dropped` |
| 5 | A failed walk hands over its committed pairing; the folder is walked again | Done | `a_walk_that_fails_after_a_replacement_hands_over_what_it_committed` |
| 6 | The pairing pass over a malformed row | Done | `a_malformed_row_is_counted_and_its_picture_is_analysed_again` |
| 7 | A copy written in two halves | Done | `library/tests/changing.rs` |
| 8 | A photo turned while it is imported | Done | `a_photo_turned_while_it_is_imported_is_imported_again_as_turned` |
| 10 | Crop's item lookups (D2) and typed failures (D4) | Done | `crop/src/lib.rs`, the tests in `library/tests/crop_tags.rs` |
| 10 | Which forget a bad row gets (D8) | Done | `ThumbCache::forget_bad_row` and its tests |
| 10 | The driver says a failed sweep (D12) | Done | `a_removal_finished_by_an_add_says_the_thumbnails_it_could_not_drop` |
| 10 | The typed-error test (D1), and the checks that were not written | Done | listed in section 10 |
| Schema | Goal 6, "No schema change" | Dropped 2026-12-17 | the rule changed; see Schema |
| Verification | `just lint`, the Linux checks | Not done | not run since these changes |

## Goals

1. A removed folder's files are not touched again, and do not come back.
2. A folder added or scanned while a round runs is scanned.
3. A failing pass or round is retried with spacing and said once. It is cleared by the next round that completes. A
   failure never leaves the job idle until the user does something.
4. Scans run when a folder is added or the user asks for a rescan. There are no background rescans; change detection
   is the NTFS_MFT_SCAN_PLAN's.
5. Stop returns promptly, including during a long video hash.
6. Dropped 2026-12-17 (the owner's decision): this goal was "No schema change", a rule that no longer holds. See Schema.

## Current design (corrected 2026-12-17)

- Each lane (one per physical drive, `lanes.rs`) runs a round of passes in order: Scans, Import, Thumbs, Placeholders,
  Hashes, Pairing, Borders (`lane.rs`, `round`).
- A pass's `Err` is recorded, the later passes still run, and the round returns the first error (`schedule::round`).
- A failed round waits its backoff: 5, 10, 20, 40, then 60 s, with no give-up (`failure_backoff` in `lane.rs`). The busy
  retry (5 s, `BUSY_RETRY`) runs while a scan is busy.
- A Done round clears `RoundFailed`. A preempted round does not touch it (`Inner::run` in `lane.rs`).
- `Runner::wake()` calls `wake_all` with `stop` true, which stops every lane's round.
- Removal: `begin_removal` writes the marker and returns the folder's volumes (`Begun::Started`). The hide job parks
  those volumes' lanes, hides the folder in batches and releases the park; the delete job then deletes (`run_hides` and
  `run_deletes` in `coordinator.rs`).
- Walk leases: `scan_leases` with a wall-clock heartbeat (`SCAN_LEASE_SECS`, 60 s). Each write
  transaction of a walk calls `hold`, which fails if the lease row is gone (`lease.rs`).

## 1. Removal

**Invariant.** From the moment a removal begins, no lane starts work on a file of the removed folder, and no write lands
on one. A removal may leave work to finish; it must not leave a window in which new work starts.

**Open.**

- The app's manual checks, in the GUI, listed in Verification below. They have not been run.

## 2. Scans

**Done (2026-12-17).**

- A request taken after its root's add is routed to the lane, not dropped
  (`a_scan_asked_for_between_a_rounds_two_reads_is_routed_not_dropped`, `library/src/coordinator.rs`). The folder is added
  and asked for from a new test hook (`TestHooks::on_route`) between the round's two reads, of the requests and of the
  roots: a round that read the roots first would drop it. A folder under no root is dropped
  (`a_scan_of_a_folder_in_no_root_is_dropped`), and one whose root has no lane waits
  (`a_re_pushed_scan_asks_for_no_probe_and_is_routed_when_its_root_returns`).
- A root added while a `Scans` pass walks another folder is walked
  (`a_root_added_while_the_scans_pass_walks_another_is_walked`, `library/src/runner.rs`). That test adds the root from
  the `on_pop` hook, not the `after_listing` hook the check named.

## 5. Failed walks and leases

**Done (2026-12-17).** Both in `a_walk_that_fails_after_a_replacement_hands_over_what_it_committed`
(`library/src/runner.rs`), on real files: `a.png` is replaced by another file while a rating's finished copy waits beside
it, and `b.png` is gone.

- The pairing commits the replacement, then the walk fails: its lease is gone (`LeaseLost`), or its missing marks can't be
  written (`Failed`). Either way the temp file is deleted and the replaced file's thumbnail is forgotten.
- A lost lease says nothing the first time. The folder waits for the busy retry, and the walk after it completes. (That
  an expired lease ends the walk is `a_walk_whose_lease_was_taken_ends_with_an_error`, `scan/src/tests.rs`.) The test puts
  the folder back itself (`requeue_busy`); it does not wait out the 5 s.

## 6. Pairing load

**Done (2026-12-17).**

- A row with a truncated blob, run through the pairing pass: the pass completes and makes the other pictures' pair, counts
  one malformed row in `PairStats`, leaves the picture pending, and clears its `pairs_owed` row. Analysed again, the
  picture is paired (`a_malformed_row_is_counted_and_its_picture_is_analysed_again`, `library/tests/pairs.rs`). The write
  side is `a_malformed_blob_is_left_out_of_the_load_and_analysed_again` (`catalog/src/writers.rs`).

## 7. Stop latency, and the import size check

**Done (2026-12-17),** in `library/tests/changing.rs`, with the second half written after the import opened the file and
before it read it:

- A file read whole is not stored; the next scan finds it whole, and it is imported
  (`a_copy_still_being_written_is_not_stored_until_it_is_whole`).
- A JPEG or PNG large enough to be read by its header has no length check, so an analysis of the part may be stored. The
  next scan finds another size and has it analysed again (`a_large_copy_read_by_its_header_is_analysed_again_once_whole`).

## 8. Writes in progress

**Done (2026-12-17).**

- A photo turned while the import reads it: the writer's guard refuses the analysis, the file stays due with no scan, and
  the next import stores it as it is turned (`a_photo_turned_while_it_is_imported_is_imported_again_as_turned`,
  `library/tests/changing.rs`). The turn is written as the writer leaves one the file can't hold (kept in the catalog); a
  turn written into the file is not covered by this test.

## 10. Thumbnails and pass errors

**Done (2026-12-17).**

- **D2, crop.** A save and a cut run on `pipeline::run_feed`, which hands each item to its worker and to the sink with its
  result. No index lookup remains.
- **D4, crop.** A step's error reaches the sink typed, so `crop.save.failed` and `crop.cut.failed` count it under its own
  class (`exiftool`, `edit`, `io`, ...); before, each was counted as `other`. Crop's contract stays per file: a step that
  fails fails its file, and the pass goes on. `library/tests/crop_tags.rs` checks the class.
- **D8, which forget: `forget_height`.** `forget` dropped the entries and kept the height's checkpoint, so the file stayed
  behind the checkpoint and no pass listed it again: the thumbnail was not remade. Both readers (`get_nearest_into` and
  `nearest_height`) now treat a row that doesn't read as a miss, and drop it with its height's checkpoint
  (`forget_bad_row`). Before, `nearest_height` forgot nothing: it returned an error, or a miss for a height out of range. A height that is itself the bad value is at
  no height a pass checks, so that case keeps `forget`; a CHECK refuses such a row, so only a damaged file holds one.
- **D12, the driver.** It tells the sweep's outcome through `Library::swept`, as the app does.
- **The Built note's two claims** are corrected there.
- **Typed-error test.** `a_failed_init_fails_the_pass` asserts the class (`Panic`), and
  `a_setup_that_panics_is_the_pipelines_failure` asserts `Halt::Pipeline` for a batched pass, beside
  `a_failed_setup_is_the_passes_own_error` for `Halt::Pass` (`jobs/src/pipeline.rs`).
- **The checks,** in `library/src/runner.rs` unless another file is named:
  - Cache store: `a_thumbnail_cache_error_is_said_and_the_round_goes_on`, and the retry with no wake,
    `a_round_that_said_a_cache_failure_is_tried_again_after_the_backoff`.
  - Cache read, with `checked` away: `a_thumbnail_cache_that_cant_be_read_is_said_and_the_next_read_clears_it`.
  - Maker startup: `a_maker_that_cant_start_is_the_rounds_error` (a round error, nothing said of the cache). Its backoff is
    every round error's, tested by `a_failed_round_is_said_and_the_next_round_clears_it`, not with a failing maker.
  - Catalog: `a_catalog_error_in_the_thumbnail_pass_is_the_rounds_and_the_later_passes_run`. The fixture drops the view
    `thumb_clock`, so the pass's own open of the catalog is refused (the schema is not the build's).
  - Placeholders: `a_placeholder_passes_cache_and_catalog_failures_are_told_apart`, and
    `a_placeholder_whose_cached_thumbnail_doesnt_read_is_made_from_the_original` (`thumbs/src/lib.rs`).
  - Row values: a non-blob `jpeg`, a text `last_used` and a bad height (`thumbcache/src/lib.rs`); a text `mtime`, in a walk
    and in the changes (`an_entry_that_doesnt_read_makes_its_file_pending_again`, `thumbs/src/pending.rs`).
  - Ledger with the cache refusing too: `a_ledger_and_a_cache_that_both_fail_are_both_said`. It uses the fixture
    `LedgerWritesFail`, not a trigger.
  - Startup sweep: `a_failed_sweep_is_said_as_the_caches_and_the_next_one_clears_it` (`library/src/coordinator.rs`).
  - Removal finish: `a_removal_whose_sweep_fails_is_finished_and_the_sweep_says_why` (`library/tests/writeback.rs`).

## Not built, and why

- **Flusher** (bisecting a failed write batch to find the bad item): no per-item write failure has been reproduced. Each
  item is checked against the catalog inside the batch's transaction, so a stale item is skipped rather than failing the
  batch. A batch failure is a round error.
- **Work-lease table, fence token, heartbeat thread**: section 5. Every write checks the lease inside its own
  transaction, so an expired walk writes nothing more and the data stays right.
- **Idle-work probe**: not needed. A round that ends Done means no stop was requested, and a pass switched off by a
  setting wakes the lanes when the setting changes. A lane's timers are the busy retry and the failure backoff. The
  coordinator's and its jobs' are the probes' retries, a 15 s failure retry (`RETRY_AFTER_FAILURE`), and the 30 s removal
  and upgrade rechecks (`REMOVAL_RECHECK`, `UPGRADE_RECHECK`). The app's inbox also polls `data_version` every 30 s
  (`POLL` in `app/src/inbox.rs`), which does not wake the job. Retry-due work from
  `IMPORT_FAILURES_PLAN` item 5 will need a timer of its own; it is not built.
- **Pending-query exclusion for writes in progress**: section 8. The skip corrects itself for turns, as the test there
  checks.
- **Orphan prune in the thumbnail cache**: section 10. The sweep lives in the library (`removals.rs`).
- **A bulk hide that skips the trigger's per-row body**: measured on the real code in section 1, and not faster.

## Schema

This plan was written under a "no schema change" rule, which has since been changed. A change to the catalog's layout is
now allowed, as a migration, one version each; the rule is stated in `crates/model/src/versions.rs`. The `files_log`
table, its listing triggers and the versions up to 6 came from other plans, and stay. The work of 2026-12-17 changes no
schema.

## Order of work (what remains)

1. Manual app checks (section 1, Verification).
2. `just lint`, and the Linux checks.

## Verification

- Run 2026-12-17, natively on Windows, on the working tree over `4d05bf28`: `cargo test` for `pg-jobs`, `pg-thumbcache`,
  `pg-catalog`, `pg-thumbs`, `pg-crop`, `pg-import`, `pg-scan`, `pg-library`, `pg-app` and `pg-driver`: 1494 passed, none
  failed, 11 ignored, no warnings. The new tests were not run against the code from before the fixes.
- Not run since these changes: `just lint`, and Linux (in the pg-dev container only).
- Benches of the removal (`ir::removal::folder_removal`, `ir::removal::folder_hide`) run in the Linux container with
  `just linux-bench`, against the committed HEAD. Their budgets are in `docs/perf/budgets-logging.json`.
- Manual, in the app: remove a folder during a large scan (the job stops, nothing reappears, the grid empties); remove,
  then re-add (analyses and ratings return); add a folder during a round (it is scanned); quit during a long video hash
  (the quit is prompt); rotate photos during a manual rescan (the walk completes); quit during a removal and relaunch (the
  removal finishes before any lane works on the folder).

## Standing rules

One build at the end, not between steps. No new branch. No commit unless asked. The workspace lints apply: no indexing,
`unwrap`, `expect`, `panic` or bare casts; `pg_model::num` for conversions; `pub(crate)` for internal items;
`checked_mul`/`saturating_mul` for backoff arithmetic.
