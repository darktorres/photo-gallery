# Lane formation: act only on known drives

> Record: content as of commit `4b89c9ec`, 2026-12-16.
> Written 2026-12-14, rewritten 2026-12-15 against `main` at `eb040a26`. Phases 1 to 4 are in the code (see Status). Follows D7 and D9 of
> `docs/plans/LANE_TOTALS_PLAN.md`. Extends `docs/plans/MULTI_DRIVE_LANES_PLAN.md`, whose fail-closed rule this replaces.

## Status

| Phase | Scope                                                                                                   | Status      |
|-------|---------------------------------------------------------------------------------------------------------|-------------|
| 1     | Lane formation without a collapse: `Unknown`, `Unsupported` and the other non-lane states form no group | done (2026-12-16, uncommitted): the collapse is gone, and the unsupported states are done on Windows and Linux (`lanes.rs`, `drive.rs`). The reason is an enum (`pg_platform::drive::Unsupported`), worded by `crates/wording`. A failed sysfs identity read is an error (D-L16, `identity_in`). Linux: a device-mapper device over one disk is followed to it; md, and a device over several, is opaque (D-L10, `facts_in`) |
| 2     | Lane reads: folder-scoped lists, per-disk admission, identity matching, the keep-or-retire rule         | done (2026-12-16, uncommitted). A fault was found and fixed: a root that joined a lane on a volume the lane already read did not restart its round, and a new lane's first round could begin before its roots were set (see Phase 2). The index plans are checked with the statistics of 10^9 rows (`cursors.rs`, `the_probes_are_key_searches_with_no_scan_of_the_library`) |
| 3     | No probe deadline; panic recovery; stale answers dropped                                                | done (commit `40f88a10`); the panicking-probe test is written (2026-12-16, uncommitted). `Taken::Superseded` remains as the stale-answer record |
| 4     | Error answers retried on a capped backoff; only errors are retried                                      | done: backoff and `FolderMissing`; its row is Phase 5's |
| 5     | Visible states (waiting, folder missing, unsupported), and refusal at add for unsupported roots        | built (2026-12-16, uncommitted): the rows (`Registry::unlaned`, `UnlanedRoot`, `lane_model.rs` `unlaned_row`), and the refusal of a root whose drive became unsupported (D-L28a). Refusal at add holds on Windows and Linux. Open: the user's review of the wording, and the rows have not been seen on screen |
| 6     | Tests of the rules                                                                                      | done but for hardware (2026-12-16, uncommitted): see Phase 6. Open: the replug test, a mapped share, and a real two-drive run, which need the user's drives |
| 7     | Docs and code comments that describe the old rules                                                      | done (2026-12-16): `LOGGING.md:275`, the `coord.plan` reasons, and the coordinator's comments at `:964` and `:2059` are done. `MULTI_DRIVE_LANES_PLAN.md`'s Linux, probe, fail-closed and Phase 7 lines are rewritten or marked superseded (its "Not doing" list at line 338 was accurate). `docs/reference/STORAGE.md`'s drive-kinds passage is rewritten (2026-12-16). Checked with no rule to change: `IO.md` (its lanes tuning is still unmeasured), `crates/README.md`, `PLAN.md` (its "1 reader per HDD" line is gone) and `SCAN_OPTIMIZATION_PLAN.md`. `MULTI_DRIVE_LANES_PLAN.md` line 45 now cites `PLAN.md` section 4 instead, so no stale citation remains |

Phase 2's folder-scoped list is in the code: membership is D-L21 (a root's folders are its subtree, found from the root folder,
and a file carries no root). The per-root counts it needed are settled in `LANE_TOTALS_PLAN.md` (D17, root-set rows). Status is
kept here only; there is no separate ledger. A phase is `done` when its tests pass, with the commit that closed it.
Status checked against the code at `40f88a10` on 2026-12-15; the build and tests were run for that commit (`just check-linux`
passed), and the rows that need hardware are marked as such. Changed since, in `4b89c9ec`: the Phase 7 doc and comment fixes (this
plan's Phase 7 row) and the lane totals' folder move and fill (`LANE_TOTALS_PLAN.md`). Rows 1 to 6 were brought up to date on
2026-12-16 with the work named in them, which is in the working tree and not committed. Line numbers in the sections below are of the
commits they name; the rows above name functions instead.

## Context

The lanes design (`MULTI_DRIVE_LANES_PLAN.md`) runs one lane per physical drive, so two readers never share a disk. Four things in
the current code break the rule "act only when certain":

1. **Unknown roots collapse every other root into one lane** (`crates/library/src/lanes.rs:42-49`). The merged lane is labelled
   with one drive (`drive_label`, `lanes.rs:77-88`), so it shows work from drives it does not name. A test pins this
   (`an_unknown_root_collapses_every_root_that_is_not_unplugged_into_one_lane`, `lanes.rs:276`).
2. **A single lane reads every volume.** `lane_volumes(single, ..)` (`lanes.rs:71-73`, used at `coordinator.rs:1125`) gives
   `VolumeSet::All`, which covers the volumes of roots that have not been probed. A lane can read files nobody has verified.
3. **Probes have a 5-second deadline** (`PROBE_DEADLINE`, `coordinator.rs:51`). A probe past it becomes an `Unknown` answer
   (`Probe::place`, `coordinator.rs:133-140`), which triggers rule 1. The probe thread is not cancelled (`overdue_at`,
   `coordinator.rs:146-160`), so a retry starts another blocked thread.
4. **The escape hatch is documented but not built.** `MULTI_DRIVE_LANES_PLAN.md` describes a `FeatureCell` option that forces one
   lane. `Features` (`crates/model/src/features.rs:8-18`) has only `borders` and `duplicates`.

The rule: act only when certain. A lane starts only on a drive that has been identified, and it reads only the folders whose roots
are certain.

## Goals

- No lane, and so no read, for a root whose drive is not identified: not probed, unknown, unplugged, unsupported, or folder
  missing.
- A lane reads only the folders of its own roots, on the volumes those roots are on. A folder whose state is unknown is not read,
  and it does not stop the other folders on its volume.
- Two lanes never read one disk. Admission is per disk: a new lane starts on a disk only after every lane on it has ended.
- No deadline on a probe. A probe waits for the OS's answer or error.
- Every root that has no lane shows its state and its reason.

## Non-goals

- Network shares, virtual disks, and opaque disks: no lane (D-L9, D-L10). They are refused at add time (D-L20).
- Linux volumes with no block device, such as btrfs, ZFS and overlay: no lane (D-L18).
- Matching opaque disks against visible drives.
- Lane totals and sessions. Those are `LANE_TOTALS_PLAN.md`.
- Building the escape hatch (D-L5).
- Any change to how a disk is identified beyond surfacing a failed identity query as an error (D-L16).

## Design

### The state of a root

A root is in exactly one state, as `Probe::place` reports it.

| State                    | Lane             | Reads          | Source                                                                      |
|--------------------------|------------------|----------------|-----------------------------------------------------------------------------|
| not probed               | none             | none           | no answer yet                                                               |
| probe running            | none, or its held answer's lane (D-L8) | the held answer's folders | a probe is out; a held answer is kept while its stamp matches |
| `Mounted { volume, drive }` | its drive's lane | its folder on its volume | an answer that identified the drive                                 |
| `Unplugged`              | none             | none           | the volume is not mounted (`NotFound` or not ready; `lanes.rs:139`) |
| `FolderMissing { reason }` | none           | none (the folder is not read) | the volume is mounted but the folder is absent; refused into the folder ledger at once, its scans wait for the folder to come back (D-L19) |
| `Unknown`                | none             | none           | an error other than the above, retried on backoff (D-L4)                    |
| `Unsupported { reason }` | none             | none           | network share, virtual or opaque disk, or a volume with no block device (D-L9, D-L10, D-L18); refused into the folder ledger as a missing folder is (D-L28a), and asked again only when the table changes or the folder is asked for |

There is no time-based state. The only ways out of `not probed` and `probe running` are an answer or an error.

### The drive of a volume

- A volume's drive is its disks. Each disk has a key: its identity when it has one, else its disk number (D-L11).
- A volume joins a lane when any of its disks is among the lane's disks (D-L16). The join is by drive, not by shared root.
- A failed identity query is an error answer, retried. It is never read as "no identity", so the two readings are never compared (D-L16).
- A disk with no serial is matched by its partition table's GUID or signature, with its volume GUIDs as the fallback (D-L29; D-L17
  is superseded). The replug test (see Open checks) is not run, so the case is not verified on hardware.
- Remote, virtual, opaque and no-block-device volumes return `Unsupported`, with the reason, on Windows and Linux. On Linux a
  device-mapper device over one disk or partition (LUKS, LVM on one disk) is followed to that disk; an md device (RAID), and a device
  over several, is opaque and is not followed (D-L10, amended 2026-12-16; `drive.rs`, `facts_in`).

### Lane formation

- `lanes::plan` groups the `Mounted` roots by drive, and nothing else. `Unknown`, `Unsupported`, `Unplugged`, `FolderMissing` and
  not-probed roots form no group, and merge nothing (D-L1). The branch at `lanes.rs:42-49` goes.
- A group joins the lane whose disks it shares. Only when it shares none does it get a new lane. This replaces `assign_lanes`'s
  match by shared roots (`coordinator.rs:1079-1087`).
- **Keep or retire on a change of place (D-L8).** When a root's place changes:
  - if its new drive is the lane's drive, the lane keeps the root, re-keys to the new answer, and keeps its membership;
  - if its new drive is another drive, the root leaves the lane. A lane with no roots left retires.
- The held answer is used while the root's new probe runs, so the lane is not dropped in between. The new answer then applies
  under the rule above.

### Admission: one reader per disk (D-L13)

- A lane starts on a group only when no lane holding any of the group's disks is still running or retiring. Otherwise the group
  waits, and the waiting root shows that it waits on the lane on that disk (D-L12).
- Retiring a lane asks it to stop (`retire`, `coordinator.rs:1151`). There is no timeout. The registry keeps a retiring lane until
  it has ended.
- Cost: a read that never returns holds its disk until it returns or the app restarts. The waiting root shows it.
- Other disks are not affected: admission is per disk.

### A lane's read set (D-L3, D-L14)

- A lane's list is its roots' folders, on their volumes. The volume set is `Only(volumes)` always. There is no `All` in a lane
  (`lane_volumes` loses its `single` parameter).
- The list filters by folder as well as by volume: the cursor's filter takes the lane's roots (`cursors.rs:657-664`, the
  partial index `files_to_import` at `baseline.sql:503`). A folder that is not in the lane's roots is not listed, even on a
  volume the lane reads. Status (2026-12-15): the folder check is per row, not in the index walk. The walk filters by volume only
  (`cursors.rs:673-680`), so a lane reads every pending file on its volumes and skips the others' rows.
- The total uses the same predicate (`LANE_TOTALS_PLAN.md` D12), so the list and the total always agree.
- A new lane starts with an empty set. Its first round reads nothing until its set is set in the same routing pass.
- A lane that gains a root, or whose volumes change, restarts its round: a round lists the roots it began with. A lane that only loses
  a root on a volume it keeps is not stopped (D-L26). The stop and the wake come after the lane has its new roots
  (`assign_lanes`, 2026-12-16; see Phase 2).

### Probe (D-L2, D-L15)

- No deadline. `PROBE_DEADLINE` and the time-based `Unknown` go.
- One probe per root at a time: `wanted` refuses while a probe runs.
- A panic in the probe becomes an error answer (catch around the probe body in `spawn_probe`), retried on the backoff (D-L4).
- An answer whose start is not the probe's current `running` is dropped.
- The reading guard in `route` (`coordinator.rs:889-903`) is removed, since its only effect was on the time-based `Unknown`.
- Non-resumable reads: `set_full_read` is called only by tests (`coordinator.rs:2977-3006`), so `change_keeps_full_read` is kept for
  the path it protects, and the plan does not rely on it in production.

### Waiting, missing and unsupported roots shown (D-L6, D-L12, D-L19, D-L20)

- A root with no lane has a row in the lane list (`lane_model.rs`) with its state and reason:
  - waiting for its drive (not probed, or probe running), with the time since its probe started (D-L12);
  - waiting on the lane on its disk (admission, D-L13), naming that lane;
  - drive not known (`Unknown`), with the error;
  - folder missing (D-L19): refused into the folder ledger, which counts it (`folder_failures`); it is not held, and it does not keep the job busy;
  - unsupported, with the reason (D-L9, D-L10, D-L18).
- As built (2026-12-16): the waiting-for-its-drive row comes once the drive has been asked for a second (`ASKED`), since every start
  asks every drive and most answer at once. A sixth row exists: waiting for the record of the paused drives (D-L27). An unplugged root has
  no row, as the list above has none for it: the folder list says it is offline. It gets the waiting row while its drive is asked again.
- Nothing is cancelled and nothing times out (D-L12).
- A root on an unsupported drive is refused at add time through the existing refusal path (D-L20). A root that becomes unsupported
  later, for example by a drive change, shows its reason.

### Escape hatch (removed)

- The "process drives one at a time" option is not built and has no code. Its description is deleted from
  `MULTI_DRIVE_LANES_PLAN.md` (D-L5).

## Phases

### Phase 1: no collapse, and the unsupported states

- `crates/library/src/lanes.rs`: remove the `Unknown` branch of `plan` (lines 42-49). Non-lane states form no group.
- `lanes.rs:110-111`: `assign` returns all-zero lanes when any drive is `None`. Remove that branch, so the group rule is the only rule.
- `probe_place` (`lanes.rs:133-158`): a root on a network share (drive type `Remote`), a file-backed or opaque disk, or a Linux device
  with no block device returns `Unsupported { reason }`. The Remote check is `RootFacts::drive_type` (`crates/platform/src/dir.rs`,
  Windows), which `probe_place` cannot reach today. It must be called from the probe through its own function (a design step in this phase).
- `crates/platform/src/drive.rs`: the host-following for file-backed disks (`disks_of_volume`, `drive.rs:325-347`) is removed. A
  file-backed disk returns `Unsupported`. The opaque-bus list (`drive.rs:217-219`) decides opaque disks. The Linux `drive_of_dev`
  mapping for major 0 (`drive.rs:546-548`) returns `Unsupported` (D-L18).
- `drive.rs` identity query (`drive.rs:492-500`): a failed identity query returns an error, not `None` (D-L16). This is the one change
  to disk identification the plan allows.
- Tests: rewrite `an_unknown_drive_puts_every_root_in_one_lane` (`lanes.rs:230`) and
  `an_unknown_root_collapses_every_root_that_is_not_unplugged_into_one_lane` (`lanes.rs:276`) to the rule: an unknown root forms no
  lane and merges nothing, and a known root keeps its lane. Replace `opaque_roots_share_one_lane_and_are_apart_from_physical_disks`
  (`lanes.rs:235-237`) with one that asserts no lane for an opaque root.
- `drive_label` (`lanes.rs:77-88`) is unchanged: a lane always names the one drive it has.

### Phase 2: lane reads and formation

- `lanes.rs:71-73`: `lane_volumes` returns `VolumeSet::Only` always. Drop its `single` parameter, and the `let single` at
  `coordinator.rs:1123`.
- `crates/library/src/inner.rs:81`: the default volume set is an empty `Only`, not `All`.
- `assign_lanes` (`coordinator.rs:1068-1141`): match old lanes by drive (the disk keys of D-L16), not by shared root
  (`coordinator.rs:1079-1087`). Apply the keep-or-retire rule (D-L8).
- Admission (D-L13): `assign_lanes` spawns a lane for a group only when no live or retiring lane holds one of its disks. The spawn
  sites are `coordinator.rs:1084-1092` and `:1251`. Remove `RETIRE_WAIT` (`coordinator.rs:53`) and the unconditional removal in
  `finish_retired` (`:1618-1654`). A retiring lane stays in the registry until it has ended. How the coordinator learns that from the
  lane's service state is decided in this phase and tested.
- The folder filter (D-L14): the cursor's list takes the lane's roots, and its index plan is checked on a populated catalog
  (`cursors.rs:657-664`, `:941-972`). The filter must not defeat `files_to_import`.
- Tests:
  - a group waits while a blocked lane holds its disk, and starts when that lane ends;
  - a root whose drive changes leaves its lane, and the lane with no roots retires;
  - a root whose drive is the same keeps the lane, and its held answer is used during its new probe;
  - a volume with one readable root and one unknown root is listed for the readable root only;
  - a lane's set does not include an unprobed root's volume (the case in the Context, item 2);
  - a new lane's set is empty until assigned.
  Status (2026-12-16): written. In `coordinator.rs`: `a_group_waits_for_the_disk_a_shrinking_lane_gave_up_until_its_round_ends`,
  `a_moved_stamp_keeps_the_lane_on_the_same_drive_and_retires_it_on_another`, `a_lanes_volumes_are_those_of_its_own_answered_roots`.
  In `tests/lanes.rs`: `a_volume_with_an_unknown_root_is_read_for_the_known_one_only`.
- **Found by these tests (2026-12-16), fixed.** `assign_lanes` stopped and woke a lane only when its volume set changed, which was
  right while a lane listed by volume. Since D-L14 it lists by root, so a root that joined on a volume the lane already read (a drive
  that answered late, a folder that came back) was given to the lane, and its pending files waited for an unrelated wake. A lane is now
  stopped and woken when it gains a root. Two orders were wrong as well: the stop and the wake came before the lane had its new roots, so a
  quick round could read the old ones; and a new lane's thread starts before its roots are set, with no wake after, so its first round
  could read none.

### Phase 3: no deadline

- Remove `PROBE_DEADLINE` (`coordinator.rs:51`) and every use of it: `Probe::overdue_at` (`:146-160`), `Probe::hung`, `Taken::Late`,
  the overdue loop in `route` (`:853-870`), the `coord.probe_overdue` record, the `probe_deadline_ms` config entry
  (`runner.rs:419`), the `overdue` field and span field (`coordinator.rs:98`, `:134`, `:283-287`), and `Asked.hung`.
- The reading guard in `route` (`:889-903`) goes with it (see Design).
- Tests to remove, by name: `a_running_probe_past_its_retry_is_no_wait_of_zero` (`coordinator.rs:2381-2397`), the overdue and
  retry-after-overdue tests (`:2509-2555`, including `a_late_answer_is_kept_only_when_it_is_good`), and the routed-at-the-deadline
  tests in `:2936-2995`. `a_probe_past_its_deadline_does_not_collapse_a_lane_that_reads_non_resumably` (`:2968-2995`) is reworked
  to test `change_keeps_full_read` without a deadline.
- Panic: wrap the probe body in `spawn_probe` (`coordinator.rs:1280-1340`) so a panic becomes an error answer (D-L15).
- Stale answers: drop an answer whose start is not the probe's `running`. No variant for it remains.
  Status (2026-12-15): the drop is in code (`coordinator.rs:161-164`). `Taken::Superseded` remains as its record (`:119`), so
  "no variant remains" is not literally true.
- Tests to add: a probe past any old deadline gives no place and no lane, and the other roots keep theirs; `probes_asked` stays at
  one for a blocked root; a panicking probe gives an error answer, retried; a stale answer is dropped.

### Phase 4: error answers

- The broken-answer path keeps its backoff (`crates/platform/src/backoff.rs`, 5 s base, 60 s cap), but only for errors (D-L4).
- The `Unplugged` retry on a mounted volume (`coordinator.rs:1304-1308`) is replaced by `FolderMissing` (D-L19): it is retried on the
  same backoff, refused into the folder ledger at once, and shown with its reason. Its scans wait in `Registry::unread` (named `missing`
  until 2026-12-16, when the unsupported roots joined it), not in the queue, so the job goes quiet while the folder is away.
- Tests: an error answer is retried after the backoff; the delay grows and is capped; a later good answer forms the lane; a
  folder-missing root is retried and shows its state.

### Phase 5: visible states and refusal at add

- Find the desktop's row for unplugged roots, if any, and use the same pattern for the new states (`LaneRow.qml`, `lane_model.rs`).
  A search of the desktop found no such row; this phase confirms it.
- Wording for each state goes in `crates/wording` and is reviewed before it ships.
- Refusal at add (D-L20): a root on a network share, a virtual or an opaque disk, or a no-block-device volume is refused through the
  existing refusal path (`crates/model/src/refusal.rs`, `crates/scan/src/refusal.rs`). A mapped share is today only a caution
  (`crates/app/src/app.rs:139-140`, `crates/platform/src/dir.rs:216`); it becomes a refusal.
- Tests for the model: a root with no lane produces its row with its state and reason; the row goes when its place is known; a
  refused root is not added.
- Status (2026-12-16): built. The coordinator says why each root has no lane (`Registry::unlaned`), the runner and the app pass it on
  (`Runner::unlaned_roots`, `LaneLines::unlaned`), and the lane model makes a row of it after the lanes' rows, with no bar and no Pause. A
  status cut short by its cell is whole in its tooltip. The window looks again once a second while a drive is being asked (`asking`). The
  words, for review (`text.ftl`, `msg-unlaned-*`):
  - `Waiting for its drive to answer (42 s) · D:\Photos`
  - `Waiting for the work on E: to stop · D:\Photos`, or `Waiting for other work on its drive to stop · …` when that drive has no label
  - `Waiting to read which drives are paused · D:\Photos`
  - `Its drive can't be read · D:\Photos · <the drive's error>`
  - `Folder not found · D:\Photos · <the ledger's reason>`
  - `Not read · D:\Photos · <the ledger's reason>`
  Tests: `lane_model.rs` (`a_folder_with_no_lane_has_a_row_with_its_state_and_reason`,
  `a_wait_for_a_drive_is_a_row_after_a_while_and_goes_when_its_folder_has_a_lane`), `wording/src/lib.rs`
  (`a_folder_with_no_lane_says_its_state_then_its_folder_then_the_detail`), `tst_lane_row.qml` (the tooltip).

### Phase 6: tests of the rules

- Two roots, one drive: the second root's probe answers after the first lane runs, and it joins that lane. One lane, the round
  restarts, no second lane on the disk.
- Two lanes on one disk never run at once: a group waits for the lane on its disk, on the fake `Drives` that
  `crates/library/tests/lanes.rs` uses.
- A disk renumbered between probes keeps its lane when it has an identity; a disk with no identity uses its number, and the
  volume GUID as a second key (D-L17).
- An unprobed root: a lane runs on a known root while another root's probe is blocked; the blocked root's files are never listed.
- An unknown root forms no lane, and merges with nothing.
- A folder missing on a mounted volume: refused into the folder ledger at once (`folder_failures` counts it), not read, holds no
  lane, and does not keep `Runner::quiescent` false; its volume's other folders keep their lane. When the folder is back, the next
  scan request or pass for it routes it normally, and its ledger row is swept by its complete walk (`ScanLease::mark_missing`).
- A first plan that lists a root as unprobed while another lane runs on the same volume: the lane reads only its own roots' folders.
- A root whose stamp moves during a held answer keeps its lane when its drive is the same (D-L8), and is retired when it differs.
- A blocked probe that never returns: the root stays unlaned, is never re-probed, and the other roots run.
- A blocked lane round: the replacement on its disk waits, and its waiting row names the lane.
- Sessions through a stamp move and a drive change: see `LANE_TOTALS_PLAN.md` Phase 3.

Status (2026-12-15): not written by name: the late-answer join test; the stamp-move keep-or-retire test; the volume-with-an-unknown-root
listing test; the first-plan-unprobed test; the waiting-row test; the panicking-probe test (Phase 3); the folder-missing `quiescent`
and ledger-row test. Present under other names: the admission waits (`coordinator.rs:3480`, `:3510`, `:3804`), the blocked probe
(`:3385`), the stale answer (`:2885`), the unknown root (`lanes.rs:276`). The lane tests are in `coordinator.rs`, not `tests/lanes.rs`.

Status (2026-12-16): the tests that were not written are, by these names:

- the late answer joins the lane, and the first plan with an unprobed root: `tests/lanes.rs`,
  `a_root_whose_drive_answers_late_is_not_read_until_it_joins_the_lane`;
- the moved stamp, kept or retired: `coordinator.rs`, `a_moved_stamp_keeps_the_lane_on_the_same_drive_and_retires_it_on_another`;
- the volume with an unknown root: `tests/lanes.rs`, `a_volume_with_an_unknown_root_is_read_for_the_known_one_only`;
- the waiting row names the lane: `coordinator.rs`, in
  `a_group_waits_for_the_disk_a_shrinking_lane_gave_up_until_its_round_ends`; the rows of a slow drive, a failed one and the unread
  pauses are in the tests of those cases;
- the panicking probe: `coordinator.rs`, `a_panicking_probe_gives_an_error_answer_and_is_retried`;
- the missing folder, its ledger row and the quiet job: `coordinator.rs`,
  `a_missing_folder_is_in_the_ledger_and_its_walk_does_not_keep_the_job_busy`, and the same for an unsupported drive,
  `a_root_on_an_unsupported_drive_is_refused_into_the_ledger_and_does_not_keep_the_job_busy`.

### Phase 7: docs and comments

- `MULTI_DRIVE_LANES_PLAN.md`: the fail-closed line (lines 81-83), the escape-hatch lines (87-88, and the ledger items at 233, 300,
  329), the deadline-probes line in the component table (line 24), the "network drives (already refused)" line (line 338), the
  "opaque drives share one lane" line, and the lines at 141, 146 and 231 are corrected to this plan.
- The doc comments on `PROBE_DEADLINE`, `Probe`, `overdue_at`, the lane collapse, and the `lanes.rs` header (lines 20, 32, 38-40,
  130-132) go with their code.
- The `coord.plan` reasons `unknown_root` and `root_known`, and `PlanShape.unknown` (`coordinator.rs:243, 258-263, 1030`), are
  renamed to the new states.
- `docs/reference/LOGGING.md:275` (`coord.probe_overdue`, `coord.probe_late`) is removed.
- Other docs that cite the deadline or the collapse: `IMPORT_FAILURES_PLAN.md:41`, `IMPORT_TRACING_PLAN.md:242, 268`,
  `VOLUME_OFFLINE_PLAN.md:356, 700, 725, 745`. These are records of the steps that built the old rules, so they are not
  rewritten; the rule now is this plan's, and `MULTI_DRIVE_LANES_PLAN.md`'s superseded lines point here. `IMPORT_TRACING_PLAN.md:268`
  (the log table) is the one reference row, and it names the removed records (`coord.probe_overdue`, `coord.probe_late`).
- `LANE_TOTALS_PLAN.md`: its D7 points here.

## Decisions

- D-L1. A root whose drive is unknown forms no lane, and the lanes of known roots keep running. Confirmed by the user (2026-12-14).
- D-L2. Probe timeouts are removed; a probe waits for the answer or error. Confirmed by the user (2026-12-14). Its cost is in Risks.
- D-L3. A lane's volume set is always `Only`, and it lists only its roots' folders (D-L14). Confirmed by the user (2026-12-14).
- D-L4. Error answers are retried on the existing capped backoff; only errors are retried. Confirmed by the user (2026-12-14).
- D-L5. The escape hatch is not built; its description is removed from the lanes plan. Confirmed by the user (2026-12-14). Status
  (2026-12-15): not built; the description is still in `MULTI_DRIVE_LANES_PLAN.md` at lines 233 and 329.
- D-L6. A waiting root shows its state in the lane list. Confirmed by the user (2026-12-14). Status (2026-12-16): built (Phase 5).
- D-L7. Per folder, not per volume. A folder whose readability or drive is unknown is excluded from its lane's list; its volume's
  other folders keep their lane. Confirmed by the user (2026-12-14, option C). Its mechanism is D-L14.
- D-L8. On a change of a root's place: if the new drive is the lane's drive, the lane keeps the root, its session and its membership,
  and re-keys; if the drive differs, the root leaves the lane, and a lane with no roots retires. Confirmed by the user (2026-12-14,
  option C). The admission rule of D-L13 applies to any new lane.
- D-L9. Network shares get no lane. A mapped share, a UNC path, and a volume whose drive type is remote are not read by a lane.
  Confirmed by the user (2026-12-14).
- D-L10. Opaque and virtual disks get no lane: Storage Spaces, RAID, iSCSI, unknown buses, and file-backed virtual disks. The
  host-following rule is removed. Confirmed by the user (2026-12-14). Amended 2026-12-16, as the code has it (`drive.rs`, `facts_in`): on
  Linux a device-mapper device over one disk or partition (LUKS, LVM on one disk) reads that disk, so it is followed to it and gets
  its lane; an md device, and a device over several, is opaque (tests `a_device_mapper_device_over_one_disk_is_on_that_disk`,
  `a_device_mapper_over_two_disks_is_unsupported_and_neither_disk_is_its_drive`).
- D-L11. A disk is matched by its identity when it has one, and by its disk number when it has none. Confirmed by the user
  (2026-12-14). Superseded by D-L22 and D-L29: the disk number is not a key (`drive.rs:146-147`). Its replug test is open.
- D-L12. A waiting root shows what it waits for and for how long, from its probe's start. It acts on nothing: no cancel, no timeout.
  Confirmed by the user (2026-12-14). Status (2026-12-16): built; no cancel or timeout is in the code, and the row has the time since
  the probe's start (`Unlaned::Asking`).
- D-L13. Admission is deferred and per disk. A new lane starts on a disk only when no live or retiring lane holds that disk. It waits
  with no timeout and no cancel. A synchronous wait in `route` is rejected (D-L1). Cost: a read that never returns holds its disk
  until it returns or the app restarts. Confirmed by the user (2026-12-15).
- D-L14. A lane's list is filtered by folder: it reads only the folders of its roots, and the total uses the same predicate
  (`LANE_TOTALS_PLAN.md` D12). Confirmed by the user (2026-12-15). This is the mechanism of D-L7.
- D-L15. A probe's panic becomes an error answer, retried on D-L4's backoff. An answer whose start is not the probe's `running` is
  dropped. Confirmed by the user (2026-12-15).
- D-L16. Identity is matched per disk. A volume joins a lane when any of its disks is among the lane's disks. A failed identity query
  is an error answer, retried, not an identity-less disk. `drive.rs` may change for this, and only for this. Confirmed by the user
  (2026-12-15). Status (2026-12-16): done. The Windows query errors, and on Linux a failed sysfs read of the serial or wwid is an
  error too (`identity_in`); only a file that is not there reads as no identity.
- D-L17. Superseded by D-L22. It matched a disk with no identity by its number or its volume GUID, which could merge two disks.
  Confirmed by the user (2026-12-15); replaced on the user's agreement (2026-12-15).
- D-L21. A root's files are the files with a link in its subtree. The subtree is found by descending the folder tree from the root's
  folder (`folders.parent_id`, served by the unique index `folders(parent_id, name_key)`). Nothing stores a root on a file, a link
  or a folder for this. Agreed by the user (2026-12-15). Its consequence for the totals' per-root counts is open: see
  `LANE_TOTALS_PLAN.md` Checks.
- D-L22. [Amended by D-L29: the disk's own identity, with volume GUIDs as the fallback.] A disk with no identity is identified by
  its volumes' GUIDs, not by its disk number. The lane's key is the set of those
  GUIDs; the number is only how the disk is read. A renumbered disk with the same volume matches; a reformatted volume is a new
  drive. The replug test (Open checks) verifies that a GUID survives a replug. Agreed by the user (2026-12-15).
- D-L23. [Amended by D-L27: persisted across restarts.] A pause follows the disk. The registry records that a disk is paused, and a replacement lane on that disk starts paused;
  the record clears when the user resumes it or the disk leaves the library. Agreed by the user (2026-12-15).
- D-L24. A retirement whose thread cannot be spawned leaves its lanes in `reg.retiring` and joins them on a later round. The
  coordinator never waits on a lane's stop, which replaces the current wait on the coordinator (`coordinator.rs:1052-1055`).
  Agreed by the user (2026-12-15).
- D-L25. A root on a Linux volume with no block device (D-L18) is refused at add, as D-L20 says for unsupported drives. The
  refusal uses the drive key on Linux as the Windows check does, not only the file-system type. Agreed by the user (2026-12-15).
  [Extended by D-L28.]
- D-L26. Admission is decided from the disks each lane claims (holds, or is about to take), not only from new groups. A shrinking
  lane holds the disks it gives up until its round ends. A growing lane waits while a retiring lane holds a disk it is taking.
  This fixes the gaps G1 and G2 found in the pause and retirement review. Tests are written first and fail before the fix.
  Approved by the user (2026-12-15).
- D-L27. A pause is persisted, keyed by the disk's identity (D-L29), and survives a restart. It is cleared when the user resumes
  the lane or when no root remains on the disk. A paused disk that is unplugged shows a row, so the paused state is visible.
  Amends D-L23. Approved by the user (2026-12-15).
- D-L28. Refusal for unsupported drives on Linux (D-L25) is extended: (a) a root on an unsupported drive is refused at its next
  scan as well as at add, with a notice that says why, and nothing is deleted; (b) WSL drive roots (the 9p file system, `/mnt/c`)
  are refused until their disk identity is verified, following the fail-closed rule of D-L9 and D-L10; (c) tmpfs is refused, since
  it is memory and not a disk. Approved by the user (2026-12-15). Status of (a) (2026-12-16): the scan's own refusal (`scan/src/run.rs`)
  could not be reached, since an unsupported root has no lane to walk it, and its request kept the job busy for ever. The coordinator now
  refuses it as it does a missing folder (D-L19): the reason goes in the folder ledger, which the inbox shows, and in its lane-list row;
  its scans wait apart (`Registry::unread`), and the job goes quiet.
- D-L29. The disk's own identity identifies a disk with no serial (amends D-L22): its GPT disk GUID, or its MBR disk signature
  where there is no GPT. A reformat does not change it, so no lane is left on a spindle by a new volume GUID. Volume GUIDs are the
  fallback only where the disk identity cannot be read, and then D-L26's admission rule applies. The read is verified on this machine
  before it is trusted. Approved by the user (2026-12-15).
- D-L18. A volume with no block device on Linux (btrfs, ZFS, overlay) is `Unsupported` with a reason, not `Unknown`. Local btrfs and
  ZFS libraries are not read on Linux. Confirmed by the user (2026-12-15).
- D-L19. An unplugged folder on a mounted volume is a state of its own, `FolderMissing`: retried on D-L4's backoff, shown with its
  reason, and not `Unknown`. Confirmed by the user (2026-12-15). Amended by the user (2026-12-15, option B): the folder is refused
  into the folder ledger at once, with the reason the scan gives an unreadable folder, and it is not held. It is not read, and it
  forms no lane. Its scans do not keep the job busy: they wait until the folder is back, and the next scan of it routes normally.
  Status (2026-12-16): done. The ledger refusal, the wait and the retry are in code, and its row has the reason (Phase 5).
- D-L20. Roots on an unsupported drive are refused at add time through the existing refusal path. A root that becomes unsupported
  later shows its reason in the lane list. Confirmed by the user (2026-12-15). Status (2026-12-16): done on Windows and Linux.

## Risks

- **A hung probe stops that root, not the library.** Its root gets no lane and no reads; the other roots keep their lanes (D-L1).
  Quitting does not wait for it: probe threads are not joined (no `join` in `crates/library/src`), so the process exits with the call
  still blocked.
- **A hung probe is never re-probed.** One probe per root, and `wanted` refuses while it runs (D-L2). If the OS call returns, the
  root is re-probed and recovers. If it never returns, the root stays unlaned until the app restarts. The waiting row shows it.
- **A hung read holds its disk.** Under D-L13, a replacement lane on that disk waits until the read returns or the app restarts. The
  waiting row names the lane. Other disks are not affected.
- **Unsupported drives are not read at all.** A library on a network share, a virtual disk, Storage Spaces, or a Linux volume with no
  block device gets no lane (D-L9, D-L10, D-L18), and such roots are refused at add (D-L20).
- **Local btrfs and ZFS libraries are not read on Linux (D-L18).**
- **Replug without identity.** A serial-less disk is matched by its volumes' GUIDs (D-L22). The replug test is not yet run, so the
  case is not verified on hardware.
- **Filter drivers and file-system lock waits have no found bound.** Probes and reads can block in those layers. The watchdog logs a
  stalled thread as a warning (`crates/log/src/pipeline/watch.rs:883-910`) and nothing is cancelled. This is visibility only.

## Open checks

- **Files carry their root: checked, they do not** (`baseline.sql:356-404`). A file reaches its folders through `links`. Membership is
  settled by D-L21, and the totals' per-root counts are the open conflict in `LANE_TOTALS_PLAN.md` Checks.
- **Replug test (D-L22).** Two volumes on a serial-less disk, unplugged and replugged, with the disk number and volume GUID compared
  before and after. It checks that the GUID survives the replug, which D-L22 relies on. It needs the hardware and an explicit request.
- **Query plans with the folder filter.** The root filter and the marks filter must keep the partial index `files_to_import`
  (`baseline.sql:503`) in use. Checked (2026-12-16) with the statistics of a library of 10^9 files, in place of a populated catalog:
  the list names its index (`INDEXED BY`), and no probe scans the library (`cursors.rs`,
  `the_probes_are_key_searches_with_no_scan_of_the_library`).
- **Remote drive detection.** The probe needs a drive-type call that does not depend on the folder. Design it in Phase 1 and check
  it on a mapped share, which this machine does not have.
- **Removed roots and re-add.** `route` drops a removed root's probe entry (`coordinator.rs:1024`, was `:850`), so a re-added root can
  start a second probe thread while the first is still blocked. Proposed, not decided: keep the entry until its thread answers.
  Status (2026-12-15): still the case in the code.
- **Linux classification.** The exact set of devices that have no block device (D-L18) is checked against `drive_of_dev` in Phase 1.

## Verification

- Build and test once, after Phase 6 (`feedback_defer_validation`): natively on Windows from PowerShell,
  `cargo test -p pg-catalog -p pg-jobs -p pg-library -p pg-platform -p pg-wording -p pg-desktop-library`. No `QT_DIR` or
  `PG_QT_DIR` overrides.
- `just lint` and `just check-linux` only when asked (`feedback_no_unrequested_validation`).
- The run-based check (a real two-drive run, `V5` in `MULTI_DRIVE_LANES_PLAN.md`) is not done here: it needs the user's drives and an
  explicit request.
