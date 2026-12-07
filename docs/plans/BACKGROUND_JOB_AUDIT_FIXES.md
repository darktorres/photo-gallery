# Plan: background job, open items

> Record: content as of commit `3ee33730`, 2026-11-28.
> Superseded in part by `VOLUME_OFFLINE_PLAN.md`: the 15 s place TTL (`PLACE_TTL`) and the writer's 30 s offline recheck described here are gone (steps 12 and 13).
> The Built notes below say what was built after that commit.
> **Pruned 2026-12-01 (HEAD `5e5d0da9`).** Items the code does and whose named test exists were removed. Tests were not
> run for this pass, so "complete" means the code and its test are present, not that the test was run and passed. What
> remains is open, or was kept for context. Line cites are as of 2026-12-01 and drift; the file and the named symbol or
> test are the reference.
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
>   streamed merges are `pg_thumbs::pending::work` and `pg_library::removals::sweep_orphans`. `ThumbCache::pending` stays,
>   for its own tests and the bench, and a test checks the merge against it. Crop's `pipeline::run` is not retyped.
>   (The last two claims do not hold; see Open, section 10.)
> - Not added: a `route_scans` unit test (it needs a spawned lane), a library test of a dropped catalog view (the library
>   has no `rusqlite` dev-dependency), and the section 8 check by hand.

## Goals

1. A removed folder's files are not touched again, and do not come back.
2. A folder added or scanned while a round runs is scanned.
3. A failing pass or round is retried with spacing and said once. It is cleared by the next round that completes. A
   failure never leaves the job idle until the user does something.
4. Scans run when a folder is added or the user asks for a rescan. There are no background rescans; change detection
   is the NTFS_MFT_SCAN_PLAN's.
5. Stop returns promptly, including during a long video hash.
6. No schema change. (Not met as written; see Schema.)

## Current design (corrected 2026-12-01)

- Each lane (one per physical drive, `lanes.rs`) runs a round of passes in order: Scans, Import, Thumbs, Placeholders,
  Hashes, Pairing, Borders (`lane.rs`, `round`).
- A pass's `Err` is recorded, the later passes still run, and the round returns the first error
  (`jobs/src/schedule.rs:28-36`).
- A failed round waits its backoff: 5, 10, 20, 40, then 60 s, with no give-up (`lane.rs:58-62`, `:118-128`). The busy
  retry (5 s, `lane.rs:28`) runs while a scan is busy.
- A Done round clears `RoundFailed`. A preempted round does not touch it (`lane.rs:151-161`).
- `Runner::wake()` calls `wake_all(true)`, which stops every lane's round (`runner.rs:236-238`).
- Removal: `begin_removal` writes the marker and returns the folder's volumes (`Begun::Started`). The removals job parks
  those volumes' lanes, hides the folder in batches, releases the park, then deletes (`coordinator.rs:913` hide,
  `:946` delete, `hide_marker` at `:1116`).
- Walk leases: `scan_leases` with a wall-clock heartbeat (`SCAN_LEASE_SECS`, `catalog/src/types.rs:134`). Each write
  transaction of a walk calls `hold`, which fails if the lease row is gone (`lease.rs`).

## 1. Removal

**Invariant.** From the moment a removal begins, no lane starts work on a file of the removed folder, and no write lands
on one. A removal may leave work to finish; it must not leave a window in which new work starts.

**Open.**

- The app's manual checks, in the GUI. No Qt kit is set up here, so the app itself has not been run. These are in
  Verification below: remove a folder during a large scan, remove then re-add, add a folder during a round, quit during
  a long video hash, rotate photos during a manual rescan, and quit during a removal and relaunch.

## 2. Scans

**Open.**

- A `route_scans` test: a request taken after its root's add is routed to the lane, not dropped. No test calls
  `route_scans` (`library/src/coordinator.rs:812`).
- The check "a root added while a `Scans` pass walks another folder is walked" is covered by
  `a_root_added_while_the_scans_pass_walks_another_is_walked` (`library/src/runner.rs:712`). That test adds the root from
  the `on_pop` hook, not the `after_listing` hook the check named.

## 5. Failed walks and leases

**Open.**

- A walk whose pairing commits one replacement batch and then loses its lease. The committed temp path must be forgotten
  and discarded, and the replaced thumbnails forgotten. No test builds a `ScanError::Failed` carrying a committed
  pairing.
- A lease that expires during a walk. `a_walk_whose_lease_was_taken_ends_with_an_error` (`scan/src/lib.rs:2485`) asserts
  `LeaseLost`. It does not assert that the root is walked again after the busy retry.

## 6. Pairing load

**Open.**

- A pass-level check: a raw row with a truncated blob, run through the pairing pass. The pass should complete, count one
  malformed row in `PairStats`, leave the picture pending, and clear its `pairs_owed` row. The catalog test
  `a_malformed_blob_is_left_out_of_the_load_and_analysed_again` (`catalog/src/writers.rs:2397`) covers the write side.
  Nothing asserts `PairStats.malformed` or the pass's result.

## 7. Stop latency, and the import size check

**Open.**

- A test that copies a file in two halves and checks that the file is not stored with a partial analysis. No test does
  this. The length check's unit test uses a synthetic `Changing` source (`jobs/src/pipeline.rs:2045`).

## 8. Writes in progress

**Open.**

- The predicted check: turn a photo while a round is running that imports it. It is not automated. The nearest test,
  `library/tests/pairs.rs:191`, is about pairs made while the photo is turned.

## 10. Thumbnails and pass errors

**Open.**

- **D2, crop.** Crop still indexes its items (`crop/src/lib.rs:222, 226, 382, 386`). The rule that no index lookup
  remains is not met there.
- **D4, crop.** Crop's `pipeline::run` maps every non-`Pass` error to `Class::Other` (`crop/src/lib.rs:72-73, 214`).
  Borders and import now convert at pass level, so their per-file `Other` is gone; crop's is not.
- **D8, which forget.** D8 says a row's value error is forgotten with `forget_height`. `thumbcache::is_value`
  (`thumbcache/src/lib.rs:222-227`) calls `forget(file_id)`. Decide which is meant, and align the code or this text.
- **D12, the driver.** The driver discards the sweep's outcome (`crates/driver/src/lib.rs:256`, `let _finished`), so a
  failed sweep is silent on that path. The app posts it.
- **The Built note's two claims are false.** There is no `ThumbCache::pending`; the bench calls
  `pg_thumbs::pending_work` (`thumbs/src/lib.rs:275`). No test checks the streamed merge against an earlier list. Write
  that test against the pending list it replaced, or drop the claim.
- **Typed-error test.** `a_failed_init_fails_the_pass` (`jobs/src/pipeline.rs:1823`) still asserts only the error's text.
  Extend it to assert the typed error (D1).
- **Checks the plan names that are not written:**
  - Cache store: with `refuse_stores`, `CacheNotStored` is posted and no round error. The existing test in
    `library/src/runner.rs:548-563` does not assert that `RoundFailed` is absent, or that the lane retries after the
    backoff.
  - Cache read: `CacheNotRead` is tested only through the viewer's `break_reads` (`app/src/images.rs:605-616`), not
    through the Thumbs pass. Write the pass-level test.
  - Maker startup: the classification is tested (`thumbs/src/lib.rs:864-879`). No test checks the backoff.
  - Not written at all: a catalog view dropped before a pass; `DROP TABLE checked` before `pending`; a placeholders pass
    test; a non-blob `jpeg`; a text-typed `mtime`; the ledger trigger; the startup-sweep view drop (`CacheNotSwept`); and
    the removal-finish sweep failure.

## Not built, and why

- **Flusher** (bisecting a failed write batch to find the bad item): no per-item write failure has been reproduced. Each
  item is checked against the catalog inside the batch's transaction, so a stale item is skipped rather than failing the
  batch. A batch failure is a round error.
- **Work-lease table, fence token, heartbeat thread**: section 5. Every write checks the lease inside its own
  transaction, so an expired walk writes nothing more and the data stays right.
- **Idle-work probe**: not needed. A round that ends Done means no stop was requested, and a pass switched off by a
  setting wakes the lanes when the setting changes. The coordinator's timers are the busy retry, the failure backoff, the
  30 s removal recheck, the 5 s and 15 s drive probes, and a 15 s failure retry (`coordinator.rs:52`). The app's inbox
  also polls `data_version` every 30 s (`app/src/inbox.rs:119`), which does not wake the job. Retry-due work from
  `IMPORT_FAILURES_PLAN` item 5 will need a timer of its own; it is not built.
- **Pending-query exclusion for writes in progress**: section 8. The skip corrects itself for turns, so the open check
  there is the only remaining work.
- **Orphan prune in the thumbnail cache**: section 10. The sweep lives in the library (`removals.rs`).
- **A bulk hide that skips the trigger's per-row body**: measured on the real code in section 1, and not faster.

## Schema

The plan says no change. Since `3ee33730` the catalog schema has gained a `files_log` table and listing triggers
(`crates/catalog/src/baseline.sql`, `schema.rs`), from commits outside this plan's audit fixes (for example
`e8b2db6e`, "log file removals"). The leases, roots, scans and failure tables are unchanged. Goal 6 is therefore not met
as written; whether to amend it or move the new tables out is a decision for the owner.

## Order of work (what remains)

1. Scans: a `route_scans` test (section 2).
2. Leases: the partial-pairing test and the re-walk assertion (section 5).
3. Pairing load: the pass-level malformed-row test (section 6).
4. Stop latency: the two-halves copy test (section 7).
5. Writes in progress: the turn-during-import check (section 8).
6. Thumbnails and pass errors: crop's indexing and D4, the driver's sweep outcome, the D8 choice, the two false Built
   claims, the typed-error test, and the checks in section 10.
7. Manual app checks (section 1, Verification).
8. Tests, one `cargo build`, `cargo test` for the crates touched, then `just lint`.

## Tests (open)

**New.**

- The `route_scans` request test (section 2).
- The partial-pairing forget and discard, and the re-walk after a lost lease (section 5).
- The pass-level malformed-row test, asserting `PairStats.malformed` (section 6).
- The two-halves copy test (section 7).
- The checks in section 10, listed there.

## Verification

- Native PowerShell build with `PG_QT_DIR` on `PATH`; `cargo test` for `pg_jobs`, `pg_library`, `pg_catalog`, `pg_scan`,
  `pg_import`, `pg_analysis`, `pg_thumbs`, `pg_writeback`; `just lint`. Linux CI runs in the pg-dev container only.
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
