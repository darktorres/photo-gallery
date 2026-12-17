# Plan: background job, open items

> Record: content as of commit `d15f5da3`, 2026-12-17.
> Only what is open, the limits and the decisions are kept here. The code's comments cite this plan by section and
> decision ("section 10, D7"); that text is in `git show 31c22647:docs/plans/BACKGROUND_JOB_AUDIT_FIXES.md`.
>
> Owned by other plans, not repeated here: read-error retry, the attempt counter and the failure ledger
> (`IMPORT_FAILURES_PLAN.md` item 5); zero-listing and volume-change refusals, and the waiting-root state
> (`MOUNT_POINTS_PLAN.md`); lanes, the busy requeue, unplugged roots and the pairing cooldown (`MULTI_DRIVE_LANES_PLAN.md`);
> the notification ledger (`NOTIFICATIONS_PLAN.md`).

## Open

| # | Task | State |
|---|---|---|
| 1 | The manual checks in the app, below | Not done |
| 2 | `just lint`, and the Linux checks (in the pg-dev container only) | Not run since `d15f5da3` |
| 3 | A test of a photo turned during its import, with the turn written into the file | Not written |
| 4 | A test that the lane's own 5 s wait walks a folder again after a lost lease | Not written |

Row 3: `a_photo_turned_while_it_is_imported_is_imported_again_as_turned` (`library/tests/changing.rs`) covers a turn kept
in the catalog. Row 4: `a_walk_that_fails_after_a_replacement_hands_over_what_it_committed` (`library/src/runner.rs`) puts
the folder back itself (`requeue_busy`).

Manual checks, in the app:

- Remove a folder during a large scan: the job stops, nothing reappears, the grid empties.
- Remove a folder, then add it again: its analyses and ratings return.
- Add a folder during a round: it is scanned.
- Quit during a long video hash: the quit is prompt.
- Rotate photos during a manual rescan: the walk completes.
- Quit during a removal and relaunch: the removal finishes before any lane works on the folder.

## Limits

- A JPEG or PNG large enough to be read by its header has no length check at import. If it is imported while it is still
  being copied, an analysis of the part may be stored, and stays until the next scan finds the file's new size
  (`a_large_copy_read_by_its_header_is_analysed_again_once_whole`). There are no background rescans, so that is the next
  scan the user asks for.

## Decisions

- **Removal.** From the moment a removal begins, no lane starts work on a file of the removed folder, and no write lands
  on one. A removal may leave work to finish; it must not leave a window in which new work starts.
- **Rescans.** Scans run when a folder is added or the user asks for a rescan. There are no background rescans; change
  detection is the `NTFS_MFT_SCAN_PLAN.md`'s.
- **Retries.** A failing pass or round is retried with spacing, with no give-up, and said once. The next round that
  completes clears it. A failure never leaves the job idle until the user does something.

Not built, and why:

- **Flusher** (bisecting a failed write batch to find the bad item): no per-item write failure has been reproduced. Each
  item is checked against the catalog inside the batch's transaction, so a stale item is skipped rather than failing the
  batch. A batch failure is a round error.
- **Work-lease table, fence token, heartbeat thread**: every write of a walk checks the lease inside its own transaction
  (`hold` in `catalog/src/lease.rs`), so an expired walk writes nothing more and the data stays right.
- **Idle-work probe**: not needed. A round that ends Done means no stop was requested, and a pass switched off by a
  setting wakes the lanes when the setting changes. Retry-due work from `IMPORT_FAILURES_PLAN.md` item 5 will need a timer
  of its own; it is not built.
- **Pending-query exclusion for writes in progress**: an import made stale by a turn is refused by the writer's guard, and
  the file stays due, so the skip corrects itself.
- **Orphan prune in the thumbnail cache**: the sweep in the library is the prune (`library/src/removals.rs`).
- **A bulk hide that skips the trigger's per-row body**: measured on the real code, and not faster.

## Standing rules

One build at the end, not between steps. No new branch. No commit unless asked. The workspace lints apply: no indexing,
`unwrap`, `expect`, `panic` or bare casts; `pg_model::num` for conversions; `pub(crate)` for internal items;
`checked_mul`/`saturating_mul` for backoff arithmetic.
