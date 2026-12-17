# Lane progress totals: exact pending work per lane, and a pass's progress across restarts

> Record: content as of commit `6933bb76`, 2026-12-16.
> The code of this plan is done (`40f88a10`, `4b89c9ec`, `f04370f2`; the count moved to the background in `d8940cd4`,
> `STARTUP_PLAN.md` Phase 2). The finished phases, the design, the settled checks and the rejected alternatives were removed on
> 2026-12-16; their text, with the phase numbers code comments cite, is in `6933bb76:docs/plans/LANE_TOTALS_PLAN.md`. Left here:
> what is open, the decisions (code comments cite them by number), and the known limits.

## Status

| Open | What                                                                  | Needs                                                   |
|------|-----------------------------------------------------------------------|---------------------------------------------------------|
| 1    | The callgrind gate (`just perf`, ±1%): the cost of the count triggers | a request                                               |
| 2    | `just check-linux` on the work since `40f88a10`                       | a request                                               |
| 3    | Rounds that failed with "database is locked"                          | the gate timings of a run's trace; deferred by the user |
| 4    | Whether a Windows device request can never return                     | a drive that stops responding, or a silent server       |

Status is kept here only. A row goes when it is closed.

## Open work

- **The callgrind gate (1).** The import and store paths are hot, and the triggers' cost is what the gate checks. If the change is
  intended, the baseline is recorded again by the repo's rule. If the cost is not acceptable, the fallback is to show only "done", with
  no total: it gives no remaining work, and the bar still resets on a restart.
- **"Database is locked" round failures (3).** In run `20261214-010811-203-37980`, lane 0 (E:) had rounds fail with "database is
  locked", backing off 5, 10, 20 and 40 s. Writers take a turn at each catalog file's write gate (`crates/catalog/src/transaction.rs`),
  and a write that waits longer than `BUSY_TIMEOUT` (5 s, `crates/dbfile/src/lock.rs`) fails with "the write gate's line did not reach
  this write in time", which ends the round. The cause of the long waits is not found; it needs the gate timings from the run's trace,
  read with `pg-driver`. Frequent failures would cause frequent restarts, and the carried progress would hide that. `C13` in
  `FIRST_IMPORT_FOLLOWUPS_PLAN.md` changes how a write waits behind a long holder.
- **Can a Windows device request never return? (4)** Not confirmed. Local disk requests normally fail after the storage stack's
  timeout: Storport times out a request whose device stops responding (Event 129) and resets the unit, and a reset fails the
  outstanding requests (Event 153 article). Sources:
  [Understanding storage timeouts and Event 129](https://learn.microsoft.com/en-us/archive/blogs/ntdebugging/understanding-storage-timeouts-and-event-129-errors) and
  [Interpreting Event 153 errors](https://learn.microsoft.com/nl-nl/archive/blogs/ntdebugging/interpreting-event-153-errors).
  The timeout is the `Disk\TimeOutValue` registry value, which Microsoft's Event 154 article says is global and recommends at 20 to 30
  seconds or lower ([Event 154 article](https://support.microsoft.com/en-us/help/2806730)). This bounds the storage stack, not the
  layers above it: filter drivers and file-system lock waits have no found bound, and the probe's calls (`std::fs::metadata`,
  `CreateFile`/`GetFileAttributes`, `DeviceIoControl`) take no timeout. Test: a removable drive that stops responding, or a network
  share whose server goes silent, timed against the probe.

## Decisions

Each is the rule as it is now, with its amendments taken in. All were confirmed, agreed or approved by the user (2026-12-14 to
2026-12-16), but for the note on D22.

- D1. A lane's total is the exact pending work its list yields. A fetched count is not a total.
- D2. The total is of the files the list yields, over the lane's roots, read in the cursor's snapshot (D12).
- D3. The counts are kept by triggers, not recounted at each round's start. Their rows are D17's.
- D4. A catalog that comes from an older version is counted after it opens, in the background, in batches that each record how far they
  got (`STARTUP_PLAN.md` Phase 2). The rebuild counts in one statement.
- D5. Superseded by D13.
- D6. Thumbnails and placeholders have no known total, and show their name only. A known total is not lowered by a skip.
- D7. Roots whose drive is unknown: the rule is in `LANE_FORMATION_PLAN.md` (D-L1, D-L7, D-L13, D-L14).
- D8. A file that stays pending after a failed read is marked as unreadable for the run (D11).
- D9. Superseded by D18.
- D10. A pass's progress does not survive a quit. A new run starts from the catalog's pending work, exact at that moment.
- D11. A run is one app start. Its number is a catalog sequence (`meta.run`), and a mark is stamped with it. The list and the total skip
  the current run's marks, and an earlier run's are ignored when they are read, so a start resets nothing.
- D12. The list and the total are of the same files: those of the lane's roots, pending, and not marked in the current run. They are
  not one SQL predicate: the list checks each row's roots over an index walk by volume, and the total is a sum of D17's rows. The tests
  in `cursors.rs` hold them equal.
- D13. Progress is kept per volume and pass, for the app run, and not on a lane's `Control`. A lane's bar is the sum over its volumes,
  so a merge, a re-key or a retirement moves no progress.
- D14. Superseded by D18.
- D15. The borders pass has its own unreadable mark, so a mark belongs to the pass that set it.
- D16. Superseded by D17. Its walk up from a link's folder to the root folders above it is how the triggers find a file's roots.
- D17. The counts are root-set rows (`root_sets`): one row per distinct set of roots that a file's present links reach. A lane's total is
  the sum of the rows whose set has one of the lane's roots. Each file is in one row, so the sum is exact, and the rows are bounded by
  the distinct sets and not by the files.
- D18. The work lists have no `All`. The caller, which holds the mount table, passes the roots on mounted volumes.
- D19. The borders count leaves out files whose thumbnail failed, so the borders total is its list's.
- D20. A file's unreadable marks are cleared when its content changes.
- D21. The hashes pass has its own unreadable mark, `hashes_unreadable_run`.
- D22. Adding a root recounts its subtree in bounded steps, not in one write transaction. Not built, and nothing is left for it to do
  (checked in the code on 2026-12-16): with D17 an add recounts no file. `add_root` rewrites the rows that name the roots it replaces
  (`root_sets::remap`), one per distinct set of roots.
- D23. A file that changes while it is read is marked as a read failure.

## Known limits

- **A bar can stop short of its end.** A file that changes after the cursor opened and leaves the list is still in the total (D6), until
  the next round.
- **A merge of two lanes is one bar of both.** It can be behind the lane that was further on, and never behind both.
- **A mark is not cleared when its file stops being pending**, only by a content change (D20). It counts for nothing while the file is
  not pending, but a file that became pending again in the same run would still be skipped until the next one.
