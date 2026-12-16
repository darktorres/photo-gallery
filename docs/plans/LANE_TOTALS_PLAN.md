# Lane progress totals: exact pending work per lane, and a pass's progress across restarts

> Record: content as of commit `4b89c9ec`, 2026-12-16.
> Written 2026-12-14, rewritten 2026-12-15 against `main` at `eb040a26`. Built in part; see Status.

## Status

| Phase | Scope                                                                                                             | Status      |
|-------|-------------------------------------------------------------------------------------------------------------------|-------------|
| 1     | Schema: the run sequence, per-root and per-volume counts kept by triggers, the marks, the backfill, the rebuild   | done: built as D17, root sets (`root_sets`, `v5_scope_counts.sql`, `root_sets.rs`), with the marks, the backfill and the rebuild. Tests written 2026-12-16 (the last four in `f04370f2`): the folder moves, the fill, the invariant over a random sequence, the migration's equality with a fresh catalog, the rebuild's equality, and the content change that clears a mark (D20). Not done: D22, the bounded recount when a root is added |
| 2     | Catalog: a lane's list and total share one predicate (roots, marks); `All` means mounted volumes                  | done: the total is `root_sets`, read in the cursor's snapshot. The list checks roots per row, over an index walk by volume (`INDEXED BY files_to_import`), so the two are not one SQL predicate; the invariant and the known-totals tests hold them equal. The plans of the list, the total and every scope trigger are checked with the statistics of 10^9 rows (`f04370f2`). The offline-`All` test is void: D18 removed `All` from the work lists |
| 3     | Jobs: progress kept per volume, per pass, per run; it carries across round restarts; it ends on quit              | done (commit `40f88a10`): `Control::add_on`, `begin_resumed`, `phase_ends`. Two extra arguments (`volumes`, `phase`). The merge of two lanes is tested (`f04370f2`: `a_lane_made_of_two_carries_what_each_settled`) |
| 4     | Library and passes: the import and borders passes read and record the carried progress; marks on unreadable files | done: import and borders resume and end their carry; the marks are done for import, borders and hashes (D8, D15, D21, D23). The `tests/lanes.rs` tests are written (`f04370f2`; see Phase 4) |
| 5     | Tests of the rows: unknown-total wording, and a bar that never moves backwards across a restart or a merge        | done: the jobs-layer tests, the name-only wording pin, and the lane row's test (`f04370f2`; see Phase 5 for what holds across a merge) |
| 6     | Verification and docs                                                                                             | partial: `just check-linux` passed at `40f88a10`, before the work of `f04370f2`. The `MULTI_DRIVE_LANES_PLAN.md` note is written. Not run: the callgrind gate (`just perf`), which runs when asked |

Status is kept here only; there is no separate ledger. A phase is `done` when its tests pass, with the commit that closed it.
Status checked against the code on 2026-12-15 (see the notes in each section). The fill and the folder move were built on 2026-12-16,
in `4b89c9ec`. The rows were brought up to date on 2026-12-16 with the tests named in them, which are in the working tree.

## Context

A lane is a long-lived job per drive (`docs/plans/MULTI_DRIVE_LANES_PLAN.md`). A lane reads only the folders of its own roots, on
their volumes (`LANE_FORMATION_PLAN.md`). Three things went wrong for its progress. Items 1 and 2 are fixed in the code (the
total is `root_sets`, `cursors.rs:745-769`; a restart keeps its carry, `control.rs:701-712`); the text below describes the
problem as it was found.

1. **The total is not the lane's work.** The import's total is `counts.pending`, one catalog-wide row (`crates/catalog/src/counts.rs`).
   `open_cursor` uses it only for `VolumeSet::All` (`crates/catalog/src/cursors.rs:955-958`). Any `Only` list has an unknown total: it
   starts at 0, and each page adds the rows it fetched (`crates/import/src/lib.rs:93-94`, `raise_total`). The row then reads "done of
   (rows fetched so far)" (`crates/wording/src/lib.rs:355-362`).
2. **A restart resets the pass.** A root added during an import changes a lane's roots. The running round of that lane is stopped and
   restarted (`crates/library/src/coordinator.rs:1123-1138`), and a new phase begins at `done` 0 (`crates/jobs/src/control.rs:639-654`).
3. **The list and the total can disagree.** A lane's list excludes folders it may not read, and marked files, while a total over the
   volume would include them. The list and the total must be one predicate.

## Goals

- A lane's import and borders totals are the pending work its list will yield, exact at the cursor's snapshot.
- A pass's progress in a lane is kept per volume, per pass and per run. It survives a restart of the round, a merge of lanes, a
  re-key, and a retirement. It does not survive a quit (D10).
- Unreadable files are excluded from the current run's list and total, with no reset write (D11).
- The global `counts` row still serves the status line, and every existing count keeps its meaning.
- Every structure's size depends on the number of volumes and roots, never on the number of files (the bounded-memory rule).

## Non-goals

- Thumbnails and placeholders. Their work counts live in the thumbnail cache, a separate database, and the catalog's triggers cannot
  see them. They keep the unknown-total wording (D6).
- The lane formation rules, which are in `LANE_FORMATION_PLAN.md`.
- A per-lane rate or ETA redesign. The rate stays a window over the round's work, as now.
- A session that survives a quit (D10).

## Design

### Counts per root and volume, kept by triggers

> Decided (2026-12-15, D16): D-L21 stores no root, so the triggers find each link's root by walking up its folder to the first
> root folder. A file with links in two roots is counted once per root. The choices are in Checks.
>
> Status (2026-12-15): built as D17, not as the per-root table below. The table is `root_sets` (`v5_scope_counts.sql:62-71`),
> one row per distinct set of roots a file's present links reach, and the walk-up of D16 is its lookup (`:40-47`). The
> `scope_counts` description below is superseded.

A table `scope_counts(root INTEGER, volume INTEGER, present INTEGER, pending INTEGER, borders_due INTEGER, marks INTEGER,
marks_run INTEGER, PRIMARY KEY(root, volume))` holds, for each root and volume that has files (superseded, see the status above):

- `present`, `pending` and `borders_due`: the three quantities `counts` holds for the catalog (`missing = 0`;
  `missing = 0 AND pending = 1`; `missing = 0 AND pending = 0 AND borders_due = 1`), restricted to the root and volume.
- `marks` and `marks_run`: the number of pending files of this root and volume whose unreadable mark (below) is `marks_run`. A count
  from an earlier run is ignored when it is read, so a new run needs no reset write (D11).

The triggers that keep `counts` exact (`baseline.sql`, the section `-- counts`) get a per-scope twin: insert, delete, and update of
`missing`, `pending`, `borders_due`, `volume`, `root`, and the mark. An update of `volume` or `root` subtracts the old scope's
contribution and adds the new one. Each row is one upsert, keyed by the primary key (checked by query plan in Phase 1).

The table is bounded by the number of roots times the volumes they are on, which is the bounded-memory rule
(`project_memory_bounded_in_n_no_caps`). Rows are not deleted when a count reaches zero.

### Unreadable marks (D11)

- A file whose read fails in this run is marked with the run's number, `files.unreadable_run`. The run number is a catalog sequence,
  `meta.run`, incremented at each app start. A run is one app start.
- The list skips a file whose `unreadable_run` is the current run. The total skips the same files, through `marks` (D12).
- The trigger keeps `marks` as the count of pending files whose mark is `marks_run`. Setting a mark for a later run resets the
  scope's `marks_run` and `marks` in the same upsert, so the count of an earlier run is never added to the current one.
- A mark is cleared when the file stops being pending (its analysis is stored), and the trigger decrements `marks` for it.
  Status (2026-12-15): not as built. A mark is cleared only on a content change (D20, `v5_scope_counts.sql:341-347`). Nothing
  clears it when the file stops being pending. This is harmless while the count needs `pending`, but a mark from this run would
  survive a return to pending in the same run.
- The import pass marks the files it could not read: a `Class::Read` failure, and a file changed during its read. Its comments at
  `crates/import/src/lib.rs:372-374` and `:474-481` change accordingly. A file whose decode fails is not marked; it leaves the list
  (see Checks).

### One predicate for the list and the total (D12)

- A lane's list is the files whose root is one of the lane's roots, `missing = 0`, `pending = 1` (for the import), and not marked in
  the current run. Its volume set is the volumes of those roots, and the list's index walk uses `files_to_import` (`baseline.sql:503`)
  with the root as an extra condition (checked in Phase 2).
- The lane's total is the sum of `scope_counts.pending - marks` over the lane's roots, read in the same snapshot as the cursor's S0.
  The list and the total come from the same predicate, so they agree by construction.
  Status (2026-12-15): the total is the sum of `root_sets` rows whose set meets the lane's roots (`cursors.rs:745-769`, `types.rs:105-112`),
  in the S0 snapshot. The list is not built on that SQL: its index walk filters by volume only (`cursors.rs:673-680`), and the root
  is checked per row (`:817-838`, `lane_link`). So the agreement rests on the trigger invariant, which has no property test (Phase 1).
- A file that changes after S0 keeps its count in the total, as a known total is never lowered by a skip (D6). The bar can then stop
  short until the next round (see Checks).

### `All` means mounted volumes (D14)

- `VolumeSet::All` is the lanes' roots on mounted volumes, and the total is the sum over those roots (D9a).
- The list for `All` has a mount filter, so an offline volume's files are not listed and not counted. Whether the catalog already
  knows a volume's mount state for this is checked in Phase 2 (see Checks).
- No lane uses `All` (`LANE_FORMATION_PLAN.md`). Its callers are the catalog's own tests and benches.

### Backfill and the rebuild

- The migration (the next free `crates/catalog/src/migrations/vN_scope_counts.sql`, with the version constant bumped by the registry)
  runs in one transaction: create `meta` with the run sequence, add `files.unreadable_run` (null), create `scope_counts`, fill it with
  one `INSERT ... SELECT root, volume, ... GROUP BY root, volume`, then create the triggers. The triggers come after the fill, in the
  same transaction, so no change is counted twice. The aggregate has one group per root and volume, so its memory does not depend on
  the library.
  Status (2026-12-15): the file is `v5_scope_counts.sql`, the table is `root_sets` (D17), and the aggregate groups by root set.
  Status (2026-12-16): the fill is no longer a migration step. Migration 5 makes the tables, the triggers and `meta.root_sets_owed = 1`,
  and the open that migrates fills `root_sets` after it (`root_sets::fill_owed`, under the exclusive hold, in commits of 10,000 files, each
  commit moving `meta.root_sets_after` in its own transaction). The triggers exist during the fill, which is harmless since the fill writes
  no link or file rows and no reader runs until it is done. A stop loses only the commit in progress; the next open resumes.
  Superseded the same day by schema 6 (`STARTUP_PLAN` Phase 2): the fill runs after the catalog opens, as the Upgrade's last step,
  behind a gate the triggers read (`v6_root_sets_gate.sql`). `fill_owed` and the three `root_sets_*` keys are gone.
- The rebuild's Derive (`crates/catalog/src/rebuild.rs`, the Derive step at lines 1813-1851) recomputes `scope_counts` with the triggers
  off, alongside `counts`. It is part of the rebuild's derived-state rule: derived state is never carried.

### Progress per volume, per pass, per run (D13)

- A progress store in the jobs layer holds `done` and `failed` for each (volume, pass), for the current app run. It is bounded by the
  number of volumes times the two passes. It is not on the lane's `Control`.
- Each settled file adds to its volume's entry as it adds to the phase (`ctl.add`, `crates/jobs/src/pipeline.rs:2464`).
- A lane's phase starts with `done` equal to the sum of its volumes' entries, and its total is that `done` plus the lane's pending total
  (D12). The rate's window starts at that `done`, so the rate counts only the new round's work.
- A volume's entry is cleared when its pass completes, and kept when the pass ends not complete (stopped, or a round failed).
- A merge, a re-key or a retirement moves no progress, because progress belongs to the volumes, not to the lanes.
- The store is cleared at quit (D10).

## Phases

### Phase 1: schema

- The migration as in Design. The registry bump in `crates/catalog/src/schema.rs` (`MIGRATION_COUNT` and the `CATALOG_SCHEMA_VERSION`
  assert). `baseline.sql` is not changed, so a new catalog gets the table from the migration, per the rule that every layout change is
  a migration.
- The rebuild's Derive recomputes `scope_counts`.
- Tests:
  - **Invariant (property test).** A random sequence of inserts, deletes and updates of `missing`, `pending`, `borders_due`, `volume`,
    `root`, and the unreadable mark, over several roots and volumes, with analyses added and removed, and with the run advanced at
    random points. After every step: `sum(scope_counts.pending)` equals `counts.pending`, the same for `present` and `borders_due`, and
    the marks equal the pending files of the current run's mark. The recount helper is test-only
    (`crates/catalog/src/counts.rs:172-174`), so the test runs only while no cursor is open.
  - **Migration.** A catalog at the previous version, with rows, migrates to the same `scope_counts` as a fresh catalog with the same
    rows. The pattern is `migrations_apply_once_in_order_and_a_failed_one_rolls_back` (`crates/catalog/src/schema.rs:577`).
  - **Move.** An update of `volume` or of `root` moves the counts from one scope to another.
  - **Run change.** A mark from an earlier run is not counted in the new run, and no row is written when the run advances.
  - **Rebuild.** A rebuilt catalog has the same `scope_counts` as before the rebuild.
  - Status (2026-12-15): not written: the invariant, the migration-equivalence, the move and the rebuild-equality tests. The run
    change is partly covered (`cursors.rs:1267-1281`). Triggers are named in `TRIGGER_TESTS` (`schema.rs:462-553`), but several
    names are nominal (`schema.rs:751`, `core.rs:401`).
  - Status (2026-12-16): all written. `cursors.rs`: `root_sets_is_the_recount_after_every_write_of_a_random_sequence`,
    `a_marked_file_whose_content_changes_is_listed_again_in_the_same_run`, `the_scope_triggers_find_their_rows_by_key`. `schema.rs`:
    `a_migrated_catalogs_lane_totals_are_those_of_a_fresh_one_with_its_rows`. `rebuild.rs`:
    `a_rebuilt_catalogs_lane_totals_are_the_old_ones`. `TRIGGER_TESTS` names the tests that make each scope trigger fire.

### Phase 2: catalog list and total

- `crates/catalog/src/cursors.rs`: `open_cursor` takes the lane's roots (from `LANE_FORMATION_PLAN.md` Phase 2) and reads the total from
  `scope_counts` over those roots, in its snapshot. The list filters by root and by the mark of the current run.
- For `All` (D14), the roots are those on mounted volumes, and the list and total carry the mount filter. The special case at
  `cursors.rs:955-958` goes, so `total_known` is true for every import and borders cursor.
- The doc comments that describe the unknown total (`cursors.rs:851-853` and `:862-863`) are rewritten to this rule.
- `Cursor::total_known` stays for the hashes (their owed set is built) and the placeholders (no total).
- The query plans are checked on a populated scratch catalog: the root filter, the mark filter, the total's sum, and the trigger
  upserts (by primary key). The check must show `files_to_import` still in use.
- Tests in the cursors' test module (the fixture already has volumes 1, 3 and 7):
  - a lane's total equals the pending files its list yields, and the list is exhausted when the total is reached;
  - a file of an unlisted root is in neither;
  - a marked file is in neither in the current run, and is in both in the next run;
  - a write after S0 does not change the total of an open cursor;
  - `All` excludes an offline volume's files from both the list and the total.
  - Status (2026-12-15): the first four pass (`cursors.rs:1173-1408`). The `All` test is void: the work lists have no `All` (D18), and
    the lanes pass their own roots, which are those on mounted volumes.

### Phase 3: progress store in the jobs layer

- `crates/jobs/src/`: a progress store keyed by (volume, pass), holding `done` and `failed`, for the app run.
- `Control::add` also credits the file's volume entry. A file's volume is known from its row.
- `Control::begin_resumed(phase, remaining)`: starts the phase with `done` equal to the sum of the lane's volumes' entries, `total` equal
  to that `done` plus `remaining`, and the `Running` marks starting at that `done`. It is `begin` when the store has no entries.
- `Control::phase_ends(complete: bool)`: `true` clears the completed volumes' entries; `false` keeps them.
- Pauses are unchanged: a resumed phase that starts paused keeps its clock stopped, as `begin` does now.
- Tests (in `control.rs`): a resumed phase starts at the carried `done`; its rate counts only the new work; a phase ended not complete
  carries into the next; a complete end clears its volumes' entries; a paused resumed phase keeps its carry; a merge of two lanes'
  volumes sums their entries.

### Phase 4: the import and borders passes

- `crates/import/src/lib.rs`: `import_at` calls `ctl.begin_resumed(PassPhase::Import, remaining)` where it calls `ctl.begin` now
  (`:353`), and `ctl.phase_ends(complete)` once `complete` is known. The early return for an empty list (`:348-350`) ends the phase as
  complete.
- The unreadable marks (Design): the import records a failed read with the run's number. The comments at `:372-374` and `:474-481` say
  the file is left pending and marked for this run.
- `crates/borders/src/lib.rs`: the same around `ctl.begin(PassPhase::Borders, total)` (`:381`). Whether the borders pass needs marks is
  checked (see Checks).
- `crates/library/src/passes.rs`: no change of its own; `Import::run` already passes the lane's `ctl` through.
- Tests in `crates/library/tests/lanes.rs`, with the fake `Drives` the file already uses: two lanes; a root added on the second drive
  while the first lane imports; the first lane's `done` never decreases across its restart; its `total` equals its `done` plus its
  pending work; and a file that fails to read is listed in the next run, not in this one.
  Status (2026-12-16): written, as two tests in `tests/lanes.rs`:
  `a_lanes_import_goes_on_from_its_count_when_a_root_is_added_and_when_its_round_restarts` (the root on a second drive, `done` that
  never goes down, and the total that stays `done` and the pending) and
  `a_file_that_cannot_be_read_is_listed_in_the_next_run_and_not_in_this_one`. A root on another drive does not restart the first
  lane's round, since it changes none of its roots; the restart there is a walk asked for in the middle of the import.

### Phase 5: the rows and their tests

- `crates/desktop-library/src/lane_model.rs`: a test that a lane's row fraction does not decrease across a restart, a merge, or a re-key,
  using a `LaneLines` built from the carried progress.
  Status (2026-12-16): written (`a_lanes_bar_does_not_go_back_across_a_restart_a_rekey_or_a_merge`). For a merge it pins what is
  true: the one bar is both lanes' work together, so it can be behind the lane that was further on (0.8 and 0.2 of equal lists are
  0.5), and never behind both. `done` is their sum.
- `pg_wording::pass_status` is unchanged. A pass with no total (thumbnails, placeholders) keeps the name-only wording, and a test pins it.

### Phase 6: verification and docs

- Build and test once, after Phase 5 (`feedback_defer_validation`): natively on Windows from PowerShell, with
  `cargo test -p pg-catalog -p pg-jobs -p pg-import -p pg-borders -p pg-library -p pg-desktop-library`. No `QT_DIR` or `PG_QT_DIR`
  overrides.
- `just lint` and `just check-linux` only when asked (`feedback_no_unrequested_validation`).
- The callgrind gate (`just perf`, ±1%) runs when asked. The import path and the store path are hot, and the trigger cost is the one the
  gate checks. If the change is intended, the baseline is re-recorded by the repo's rule.
- Docs: the cursor's doc comments (Phase 2), this plan's Status, and the note in `MULTI_DRIVE_LANES_PLAN.md`'s ledger that lane totals
  are exact.
  Status (2026-12-15): the cursor doc comments are stale (`cursors.rs:107-110`; `import/src/lib.rs:75-76` contradicts D6, and `:337`
  says "known from the counts row", which is no longer true). This status table was stale until this update.
  Status (2026-12-16): the comments are rewritten, and the `MULTI_DRIVE_LANES_PLAN.md` note is written (in its ledger, after the
  "Not built" table).

## Decisions

- D1. A lane's total is the exact pending work its list yields. A fetched count is not a total. Confirmed (2026-12-14).
- D2. A total is computed from the same predicate as the list, over the lane's roots, read in the cursor's snapshot (D12).
- D3. The per-root and per-volume counts are kept by triggers, not recounted at each round's start. Confirmed (2026-12-14).
  Status (2026-12-15): kept by triggers, but as root-set rows (D17), not per-root and per-volume rows. Superseded by D17.
- D4. The backfill is one aggregate in the migration's transaction. The cursor-step fallback is taken only on a measured problem.
  Confirmed (2026-12-14). Status (2026-12-16, approved by the user): superseded for the migration. The fill the migration owes runs
  after it, in commits of 10,000 files, each a transaction that also records its progress, so a stop is resumable and no commit holds
  the library's whole aggregate. The one-statement backfill remains for the rebuild's derive. (The fill now runs in the background in
  batches of 4,096 files, and a folder merge applies the difference: `STARTUP_PLAN` Phase 2.)
  Measured (2026-12-16, `cursors.rs` `measure_the_fill_by_commit_size`, now `measure_the_count_by_batch_size`, a synthetic library
  of 300,000 files over six roots, native Windows build): the one-statement backfill 2.41 s; the fill's total 2.29 to 2.55 s at
  every commit size, with the slowest commit 29 ms at 1,000 files, 132 ms at 10,000, 538 ms at 50,000, and 2.29 s at 300,000.
  10,000 is chosen: the GUI waits on the slowest commit, and a stop loses at most one. The real library is larger, so its commits scale with the rows per commit, not the count.
- D5. Superseded by D13: a lane's session is not on its `Control`.
- D6. Thumbnails and placeholders keep unknown totals. A known total is not lowered by a skip. Confirmed (2026-12-14).
- D7. Roots whose drive is unknown: the rule is in `LANE_FORMATION_PLAN.md` (D-L1, D-L7, D-L13, D-L14). Superseded by that plan.
- D8. Files that stay pending after a failed read are marked as unreadable for the run, with the marks as described in Design.
  Confirmed (2026-12-14); the mechanism is D11.
- D9. An offline volume under `All`: `All` means every mounted volume, for the list and the total (see D14). Confirmed (2026-12-14),
  with the lane rule of `LANE_FORMATION_PLAN.md`.
- D10. A session does not survive a quit of the app. A new run starts a fresh store, and its total comes from the catalog's pending
  work, exact at that moment. Confirmed (2026-12-14).
- D11. A run is one app start. Its number is a catalog sequence (`meta.run`), incremented at each start, and a mark is stamped with it.
  The list and the total skip the current run's marks. Nothing is reset: a mark from an earlier run is ignored when it is read.
  Confirmed by the user (2026-12-15).
- D12. One predicate defines both the list and the total: the files of the lane's roots, pending, and not marked in the current run.
  Status (2026-12-15): not as built. The list's index walk filters by volume only, and the total is a root-set sum, so they do not
  share one SQL predicate (`cursors.rs:673-680`, `:745-769`).
  The total is the sum of `scope_counts` over those roots, kept by triggers per root and per volume, so it is a small sum over roots,
  not over files. A link's root is found from its folder (D-L21); how the triggers find it is open (see Checks). Confirmed by the
  user (2026-12-15); the mechanism is open.
- D13. Progress is kept per volume, per pass, for the app run. A lane's bar is the sum over its volumes. Sessions are a store keyed by
  volume, bounded by the number of volumes. A merge, a re-key or a retirement moves no progress. Confirmed by the user (2026-12-15).
- D14. [Amended by D18: `All` is removed from the work lists.] `All` means every mounted volume, for the list and the total (D9a). Its callers are the catalog's own tests and benches.
  Confirmed by the user (2026-12-15), with D9.
- D15. The borders pass has its own unreadable mark, a column beside `unreadable_run`, so a mark is attributed to the pass that
  set it. Agreed by the user (2026-12-15), as the recommended option of the review.
- D16. The per-root counts are kept by triggers that walk up from a link's folder to the first root folder (D-L21 stores no root).
  A file with links in two roots counts once in each: a link's trigger adds the file's contribution to its root on the file's first
  link there, and removes it on the last. Confirmed by the user (2026-12-15), option 1 of the review. [Amended by D17: root-set rows.]
- D17. The per-root rows of D16 are replaced by root-set rows (amends D3, D12, D16): one row per distinct set of roots that a
  file's present links reach. A lane's total is the sum of the rows whose set contains one of the lane's roots. This is exact by
  construction, since each file is counted once per distinct set, and it is bounded by the distinct sets, which are subsets of the
  roots on one volume. Approved by the user (2026-12-15), as the most proper option.
  Fault found 2026-12-16, fixed in schema 6: the triggers built a set's key in the order of the roots' folder ids, not of the root
  ids, because SQLite scans the narrower index of `roots.folder_id`. Where the two orders differ, a file linked in two roots was
  taken out of one row and added to another, and the totals drifted. `v6_root_sets_gate.sql` pins the scan to the table and has
  every file counted again.
- D18. `All` is removed from the work lists (amends D14). The caller, which holds the mount table, passes the roots on mounted
  volumes. Approved by the user (2026-12-15).
- D19. The borders count excludes files whose thumbnail failed, so the borders total equals its list (amends D12 for borders).
  Triggers on the thumbnail failure table keep it. Approved by the user (2026-12-15).
- D20. An unreadable mark is cleared when the file's content changes (amends D11). Starts still reset nothing; a change of the
  file clears its marks. Approved by the user (2026-12-15). Status (2026-12-16): the trigger is built (`v5_scope_counts.sql:336-347`)
  and tested (`cursors.rs`, `a_marked_file_whose_content_changes_is_listed_again_in_the_same_run`).
- D21. The hashes pass has its own unreadable mark, `hashes_unreadable_run` (extends D15). Approved by the user (2026-12-15).
- D22. Adding a root recounts its subtree in bounded steps, not in one write transaction (amends the add_root design). Approved by
  the user (2026-12-15). Status (2026-12-15): not done. The add is one durable transaction (`roots.rs:141-176`, commit `:174`).
- D23. A file that changes while it is read is marked as a read failure (extends D8). Approved by the user (2026-12-15).

## Alternatives considered

- **Recount the pending files of a lane's roots at each round's start.** Correct, but O(files) per lane per restart, on the path the
  lanes exist to keep short. Rejected.
- **Keep the fetched count and show only "done".** Honest, and a valid interim step (it is the name-only wording). It gives no remaining
  work, so no ETA, and a restart still resets the bar. Kept as the fallback if the trigger cost proves unacceptable under the Phase 6
  perf gate.
- **A per-round total without a store.** Exact for each round, but the bar still resets on every restart. Rejected.
- **Reset the marks at each run start.** Correct, but one write per marked file on every start, which grows with the unreadable files
  rather than with the number of runs. Rejected in favour of the run stamp (D11).
- **Keep the session on the lane's `Control`.** Lost on every lane recreation, a merge or a re-key. Rejected in favour of the store
  keyed by volume (D13).

## Checks

- **Files carry their root: checked, they do not** (`baseline.sql:356-404`). A file reaches its folders through its `links`, and a
  file can have links in two roots on its one volume. The membership is D-L21 (a root's subtree, found by descending the folder
  tree). Status (2026-12-15): confirmed; `files` has no root column.
- **Per-root counts: the open conflict is settled in code, as D17.** Status (2026-12-15): the walk-up lookup of option 1 is in
  `v5_scope_counts.sql:40-47`, but the rows are keyed by root set (`:62-71`). Option 1's per-root rows are not what was built.
- **Per-root counts need the root of each link: decided (2026-12-15), option 1 (D16).** D3 and the `scope_counts` triggers assume a
  stored root. D-L21 stores none, so a trigger must find a link's root itself. The choices, ranked by properness:
  1. **The triggers walk up from the link's folder to the first root folder.** Each link write does a bounded number of primary-key
     lookups (the depth of the folder), and nothing is stored beyond `scope_counts`. A file with links in two roots counts in each,
     once: a link's trigger adds the file's contribution to its root on the file's first link in that root, and removes it on the
     last. Recommended.
  2. **Recount the lane's pending files at each round's start** (rejected in Alternatives for its O(files) cost), with no triggers.
     Correct and derived, but it fails the goal that the lanes' restart stays short.
  3. **Store the root on each folder** (`folders.root_id`). It makes the trigger one lookup, but it stores a fact that is derived from
     the tree. This was ranked lowest on properness in the review of D-L21.
- **Borders marks: decided (2026-12-15).** The borders pass has its own unreadable mark, a column of its own beside `unreadable_run`
  (D15). Marks apply to pending files, and borders files are not pending, so one shared column would misattribute the marks.
- **A file that changes after S0 and leaves the list: kept (2026-12-15).** The total keeps its S0 count (D6), because D12 reads the
  total in the cursor's snapshot. The bar can stop short until the next round. Subtracting the file would make the total follow the
  live list.
- **Query plans.** The plans for the root filter, the mark filter, the total's sum and the trigger upserts are checked in Phase 2 on a
  populated catalog. The plan must keep `files_to_import` in use.
- **Mount state for `All` (D14).** Whether the catalog knows a volume's mount state for the `All` filter is checked in Phase 2. Offline
  volumes are described in `VOLUME_OFFLINE_PLAN.md`.
- **Decode failures.** `AnalysisWriter::store_failure` (`crates/catalog/src/writers.rs`) inserts an analysis row with `error` set, and
  `TOUCH_FILE` uses `stale!()` (`crates/catalog/src/sql.rs:8`), which is false once a current analysis row exists. So a decode failure
  leaves the list and is not counted twice. Its exact line is confirmed in Phase 4.
- **Guard-rejected files.** `store_analysis` refuses a file that changed while it was read (`crates/catalog/src/writers.rs:1095-1098`).
  Nothing is stored, so the file stays pending. It is not marked: it changed, and the next read decides.
- **`files.volume` is updated in place** (`crates/catalog/src/missing_writes.rs:351`, `crates/catalog/src/pair.rs:1078`), so the
  per-scope trigger must cover `volume` changes, as Design says. Status (2026-12-15): no scope trigger covers `volume`
  (`v5_scope_counts.sql:269`, `:287`), and under D17 none is needed, since the set key holds only root ids.
- **Folder move across roots (found 2026-12-15, not in the plan).** A folder moved on its volume (`writers.rs:688-705`,
  `tree::move_folder`) keeps its links' `folder_id`, so no link trigger fires. `root_sets::remap` runs only when a root is added or
  removed (`roots.rs:170`, `removal.rs:159`). A file's set may then be stale after a folder moves between roots.
  Status (2026-12-16): confirmed by a test, then fixed. `tree::move_folder` now takes the files under the folder before the move
  (`root_sets::under`) and, after it, moves each file whose set changed from its old row to its new one (`root_sets::rescope`, the
  triggers' own rules, in the same transaction). A move onto an existing row (a merge) recounts with `root_sets::backfill` instead,
  since a merge re-points links outside the triggers' view. Cost: a plain move is proportional to the files under the folder; a merge
  is proportional to the library (one statement), which is a choice to measure if merges are common. Tests: the plain move and the
  merge in `cursors.rs`, each checked against a recount of every row.
  Replaced the same day (`STARTUP_PLAN` 2.4 and 2.5): moves and merges both go through `root_sets::across_a_move`, which costs the
  files under the folders and holds none of them in memory. The keys step's merges, which adjusted nothing, go through it too.

## Identified issues

- **"Database is locked" round failures, deferred.** In run `20261214-010811-203-37980`, lane 0 (E:) had rounds fail with "database is
  locked", backing off 5, 10, 20 and 40 s. The path (`crates/catalog/src/transaction.rs:140-160`): writers take a turn at each catalog
  file's write gate; a waiter that waits longer than `BUSY_TIMEOUT` (5 s, `crates/dbfile/src/lock.rs:14`) fails with `SQLITE_BUSY` and
  the message "the write gate's line did not reach this write in time", which ends the round. The cause of the long waits is not found;
  it needs the gate timings from the run's trace, read with `pg-driver`. Deferred by the user. A frequent round failure would produce
  frequent restarts, and the carried progress would hide that.
- **Can a Windows device request never return?** Open, not confirmed. Local disk requests normally fail after the storage stack's
  timeout: Storport times out a request whose device stops responding (Event 129) and resets the unit, and a reset fails the
  outstanding requests (Event 153 article). Sources:
  [Understanding storage timeouts and Event 129](https://learn.microsoft.com/en-us/archive/blogs/ntdebugging/understanding-storage-timeouts-and-event-129-errors) and
  [Interpreting Event 153 errors](https://learn.microsoft.com/nl-nl/archive/blogs/ntdebugging/interpreting-event-153-errors). The timeout is the `Disk\TimeOutValue`
  registry value, which Microsoft's Event 154 article says is global and recommends at 20 to 30 seconds or lower
  ([Event 154 article](https://support.microsoft.com/en-us/help/2806730)). This bounds the storage stack, not the layers above it. Filter drivers and
  file-system lock waits have no found bound. The probe's calls (`std::fs::metadata`, `CreateFile`/`GetFileAttributes`,
  `DeviceIoControl`) take no timeout. Test: a removable drive that stops responding, or a network share whose server goes silent,
  timed against the probe.

## Not doing

- Thumbnail and placeholder totals (D6).
- A per-lane rate or ETA redesign.
- A migration that rewrites `counts`: its family cursors and triggers are unchanged.
- A session that survives a quit (D10).
