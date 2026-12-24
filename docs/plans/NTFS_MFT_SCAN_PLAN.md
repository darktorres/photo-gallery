# Plan: scanning NTFS volumes from the MFT, kept current by the USN journal

> Record: content as of commit `703cc034`, 2026-12-05.

Status and line citations were re-checked against `main` at `703cc034` (2026-12-05). Dates on decisions are the dates they were made, and "user decision" marks the user's own decisions. Step numbers are build steps, in the order they are built (the Build order table, under Steps). Alternatives weighed and not taken are under Rejected alternatives; the history is in git.

## Status

Ledger: one row per task, grouped by build step (the Build order table, under Steps, gives the sequence). The IDs are the build step numbers; the O ids (open items) are the exception. "Checked" is 2026-12-05 unless the row gives another date. Evidence is a commit, a file and line, or a probe script (scratch, not in the repo). A row changes state only when its evidence is recorded in this table's row. A partly built row is split into subrows, one per task (IDs such as 3.8a), and each subrow is Built or Not built.

| ID | Task | State | Evidence | Next |
|---|---|---|---|---|
| **Build step 1. Catalog model** | | | | |
| 1.1 | `links` table, indexes and per-name triggers (moved from `files`) | Built | `crates/catalog/src/baseline.sql` | — |
| 1.2 | Folder tree per volume; `tree::move_folder` | Built | `crates/catalog/src/tree.rs` `move_folder` | — |
| 1.3 | `ScanWriter` staged inserts | Built | `crates/catalog/src/writers.rs` `ScanWriter` | — |
| 1.4 | Mount table; `roots.folder_id`; drive bits; crop labels; picked-folder locate | Built | `crates/platform/src/mounts.rs` (mount table); `crates/model/src/tree.rs` `bit()`; `crates/crop/src/lib.rs` `VolumeFolders`; picked-folder locate not re-read | — |
| 1.5 | Grid keyed by link; the merge | Built | `crates/model/src/grid.rs` `Entry::link`; `crates/catalog/src/browse/read/grid.rs` (`FROM links l JOIN files f`); the merge: `crates/catalog/src/tree.rs` `merge_folder` | — |
| 1.6 | Test: a link's `missing` | Built 2026-12-05 | `roots.rs` `a_link_the_walk_did_not_see_is_deleted_or_kept_missing_as_its_files_last`; `schema.rs:688,700` test a file's missing, not a link's | — |
| 1.7 | Test: tier 3 on a link | Built 2026-12-05 | `pair.rs` `a_replacement_candidate_is_a_link_of_a_file_with_two_links` (both rules) | — |
| 1.8 | Test: old place offline | Covered (accepted 2026-12-05) | `enter` skips any place on another volume and never asks the disk about it, so an offline old place takes that path. `tree.rs` `a_directory_entered_on_another_volume_is_not_moved_from_a_place_on_the_first` tests it with a second volume number; no test uses an offline volume | — |
| 1.8a | Shared drive bit for anchors 64 and later | Built | `crates/model/src/tree.rs:423` (65 volumes) | — |
| 1.8b | Test: a folder added beside earlier rows shares their parent | Built 2026-12-05 | `tree.rs` `a_folder_added_beside_earlier_rows_shares_their_parent` (both rules) | — |
| 1.8c | Test: `delete_empty_folders` goes leaf first and keeps a folder a root names | Built 2026-12-05 | `removal.rs` `delete_empty_folders_goes_leaf_first_and_keeps_a_folder_a_root_names` (both rules) | — |
| 1.9 | Carry test: missing file, folder failure, scans row, notice, root, whole tree, counters | Built 2026-12-05, passing | `rebuild.rs` `a_layout_before_links_keeps_its_roots_scans_failures_and_notices` (asserts the carried counters equal a `counts::derive` recount) | — |
| 1.9a | Carry test: two links of one file | Moved to the link tests 2026-12-05 | the layout before the split holds one name per file row, so the carry test cannot build it; `pair.rs` `a_replacement_candidate_is_a_link_of_a_file_with_two_links` covers two links of one file | — |
| 1.10 | Detach/reattach and VHD placement tests | Built 2026-12-05, passing elevated | `platform/src/drive.rs` `elevated_vhd_root_is_its_hosts_drive`; `library/src/runner.rs` `elevated_a_detached_library_is_offline_and_comes_back_with_its_files` (detached scan refused `VolumeOffline`, rows stay present; reattached under another folder, same two rows). Reattach uses a folder mount, not a drive letter | — |
| 1.11 | Host-disk resolution of file-backed VHDs (section 1) | Built and passing elevated 2026-12-05 | `platform/src/drive.rs`: `GetStorageDependencyInformation` with `HOST_VOLUMES`, recursive to 8 levels; `Win32_Storage_Vhd` added to the workspace `windows-sys`. Tests: `elevated_vhd_root_is_its_hosts_drive`, `elevated_nested_vhd_root_is_its_hosts_drive` (a VHD inside a VHD resolves through the outer one to C:). Not tested: a VHD on an opaque host stays opaque (no practical opaque host to make here) | — |
| **1.12 Offline mark in the grid and the viewer** | | | | |
| 1.12a | `VolumeOfflineMark.qml` is used by `GridCell.qml` and `Hud.qml` | Built | `VolumeOfflineMark.qml` | — |
| 1.12b | Offline files stay present in the catalog, so they are in the grid | Built | the detached-VHD test (row 1.10) | — |
| 1.12c | The visual, as decided 2026-12-05: no dimming (an offline file's cached thumbnail stays browsable); a cloud-with-slash badge in the bottom-right corner of the grid cell and of the viewer | Built | the picked badge's shape (a 22 px circle, 6 px in, `ResultTile.qml` 141–159) on `Theme.scrimBacking`, with ☁ in `Theme.symbolFamily` and a diagonal bar across it (a rectangle, so no emoji font is needed); the bottom-right corner of the grid cell is free (the top-left has the borders marker, the top-right the animated label, the bottom-left the badges row) | — |
| 1.12d | The open items of `docs/plans/VOLUME_OFFLINE_PLAN.md` step 11 | Not built | rows 11.10 to 11.12 of that step | — |
| 1.13 | Screenshot check | Not built | `VOLUME_OFFLINE_PLAN.md` step 11: the offscreen screenshots and the windowed run | Approved 2026-12-07 for the windowed run (`VOLUME_OFFLINE_PLAN.md` row 11.11); not yet run |
| 1.14 | Identity order: the representative link is computed at read; the total order is the merged folder key, the name key, the exact name bytes, the volume, then `file_ref` | Not built | the order is defined in `CATALOG_SIZE_PLAN.md` (Order); `file_link!` has 14 call sites; inline copies at `baseline.sql:532`, `pair.rs:1000–1001`, `pair.rs:1386`, `writers.rs:424`, `grid.rs:278` (line numbers not re-checked); `writers.rs:315` orders by `missing` only; `lookup.rs:178` gives the lowest id on ties | Build (build step 1) |
| 1.15 | Journal schema: `folder_journal` without `counted` and `wkey`; `usn_roots` with one row per root and volume and no census; the frontier table and the scan-keyed seen tables | Not built | no journal table in `crates/catalog/src/baseline.sql` | Build (build step 1) |
| 1.16 | Promotion needs `scans` columns `journal_id`, `start_usn`, one entry per volume (pairing rule C) | Not built | `baseline.sql:12–17` has neither | Build in build step 1 |
| 1.17 | `counted` and `wkey` definitions (bounded §2.1) | Resolved 2026-12-07: both dropped (the census is derived from rows) | — | — |
| **Build step 2. USN platform (bounded §1.6)** | | | | |
| 2.1 | Unprivileged-read self-test on first use | Decided 2026-12-05 | bounded 3.9 | Build in build step 2 |
| 2.2 | Unprivileged records carry no usable names | Validated 2026-12-05; re-read at three access masks (Probe evidence) | `usn_name.ps1` | — |
| 2.3 | Unelevated query and read on C:, D:, E: | Validated 2026-12-05 | probes; Z: (not NTFS) fails with error 1 | — |
| **Build step 3. Walker records links and folders; entry filter** | | | | |
| 3.1 | Refusals: NTFS, SMB, not-NTFS | Built | `crates/scan/src/refusal.rs:44–80` | — |
| 3.2 | `FileId == 0` rule | Built | `walk.rs:164–165` | — |
| 3.3 | Reparse-folder skip and file-row rule | Built | `walk.rs:901–915` | — |
| 3.4 | Duplicate-identity refusal (mount table) | Built | `Refusal::Shared` (`crates/platform/src/mounts.rs`), produced in `table` in `crates/platform/src/mounts/reader.rs`, which is not cfg-gated (only the per-OS `identify` and `listed` are) | — |
| 3.5 | `filter.rs`: entry filter out of `walk.rs` | Not built | — | Build |
| 3.6 | Links recorded for a second name | Built 2026-12-08 | the walk's identity set (`temp.scan_ids`) is gone; every listed name is decided on its own (`settle_inline`, `settle_one`); a name a file has no link at moves the unseen link whose place the disk says no longer holds the file, else is a new link (`link_to_move` in `crates/catalog/src/writers.rs`, `Holds::holds_file`, `pg_platform::dir::file_id`); the pairing carries a fresh row's other names (`take_names` in `crates/catalog/src/pair.rs`); `FolderRows` keyed by name and identity; a name of a file another library folder holds is a link too (`Recorded::Foreign`, `ScanStats::duplicates` and the `duplicates` scan note removed; the note's code retired, `ScanNote::RETIRED`); tests `a_file_of_another_root_gets_a_link_here_and_a_missing_one_moves_here`, `a_second_path_to_a_file_is_a_link_of_its_own_and_neither_flips`, `a_renamed_hard_link_keeps_its_entry_and_the_other_name_keeps_its_own`, `a_new_name_moves_the_link_whose_place_left_it_and_is_a_new_link_beside_a_held_one`, `a_rebound_file_keeps_every_name_the_walk_listed` | — |
| 3.7 | Folder row for every directory (decided 2026-11-25) | Not built | code writes media folders only; 827,945 C:, 225,391 D:, 587,166 E: | Build |
| **3.8 Tags in `DirEntry` and `TreeEntry`** | | | | |
| 3.8a | The platform listing carries the reparse tag (`Entry::reparse_tag`) | Built | `crates/platform/src/dir/listing.rs`, set in `crates/platform/src/dir.rs` | — |
| 3.8b | `DirEntry` carries the tag, not only `reparse: bool`, so the tag reaches the scan | Not built | `DirEntry` (`crates/scan/src/listing.rs`) | Build |
| 3.8c | `TreeEntry` carries the tag, not only `reparse: bool` | Not built | `TreeEntry` (`crates/scan/src/fake.rs`) | Build |
| 3.9 | Cloud, sync-root and link rules | Not built | no test or code uses the cloud tag; `tests.rs:178` is not in conflict | Build |
| 3.10 | Unknown list in `ScanStats` | Not built | — | Build |
| 3.11 | Dedup keep rule | Not built | — | Build |
| 3.12 | Walk changes for the pass: seed promotion (rows 3.13, 3.15 and 3.16) and `folder_journal` writes (row 3.14); the frontier and resume guards; `Walked` with `clean` and `volumes`; `SortedSink` and the walk keys removed | Not built | `SortedSink` (`crates/scan/src/order.rs:113–135`) has no production caller (line numbers not re-checked) | Build (build step 3) |
| 3.13 | Cursor seeded by a complete walk, per volume, promoted in `finish_scan` (pairing rule C) | Decided 2026-12-05 | MFT 5.2; bounded 3.9 | Build in build step 3 (row 1.16) |
| 3.14 | `folder_journal` written in `visit_folder`'s transaction | Decided 2026-12-05 | bounded 3.9 | Build in build step 3, its columns in build step 1; `counted` and `wkey` are dropped (the census is derived from rows) |
| 3.15 | Crash test between `mark_missing` and `finish_scan` | Not built | — | Build in build step 3 |
| 3.16 | Rebuilds: each NTFS root walks once and seeds its cursor on each volume it spans (pairing rule C) | Decided 2026-12-05 | bounded §2.1 (journal tables, NOT_CARRIED) | Build in build step 3 |
| **Build step 4. Journal pass (bounded §3.9)** | | | | |
| 4.1 | Cursor checks: journal ID, `FirstUsn ≤ cursor ≤ NextUsn`, fingerprint | Decided 2026-12-05 | bounded 3.9 | Build in build step 4 |
| 4.2 | Window overrun: promote only if `start_usn ≥ FirstUsn` | Decided 2026-12-05 | bounded 3.9 | Build in build step 4 |
| 4.3 | Window overrun: repeated overruns offer the Q-S6 resize | Decided 2026-12-05 | bounded 3.9; step 8.6 | Build in build step 4 (the offer uses step 8.6) |
| 4.4 | Several roots: one journal read per volume per pass (pairing rule C) | Decided 2026-12-05 | bounded 3.9 | Test (row 4.8), build step 4 |
| 4.5 | Create records carry the folder's file reference as parent | Validated 2026-12-05 | `usn_parent.ps1` | — |
| 4.6 | Flush ordering: 100 creates; 30 appends, renames, deletes; all at or above the position | Validated 2026-12-05 | `usn_validate.ps1`, `usn_ops.ps1` | — |
| 4.7 | `LowestValidUsn` reads 0; ladders test `FirstUsn` | Corrected 2026-12-05 | bounded-memory plan §3.9 ('Cursor checks', 'Window overrun', 'Offline volumes'), which tests `FirstUsn`; 5.2 'LowestValidUsn is not usable' | — |
| 4.8 | Two-root test on a scratch volume | Not built | — | Build in build step 4 |
| 4.9 | Repo flush test: create, rename, delete visible within seconds, in order | Not built | — | Build in build step 4 |
| 4.10 | Journal-off volume (1179) | Run 2026-12-07; the privileged read withdrawn (see Probe evidence) | Scratch VHDX, root-directory handle, elevated child process (probe scratch, not in the repo). Unprivileged query and read: 1179 after `fsutil usn deletejournal /D`, unelevated and elevated. Journal ID changed on recreate. Privileged read: error 5 in the elevated process with no privileges enabled; it succeeds once SeBackupPrivilege and SeManageVolumePrivilege are enabled (2026-12-07). Journal-off nested volume through a mount-point handle: 1179 (2026-12-07) | The walk that follows 1179 (not tested); build step 4 |
| O3 | The walk after a 1179 result (row 4.10) | Open | — | Test in build step 4 |
| **Build step 5. Own-write bracket** | | | | |
| 5.1 | Copy's sharing rule (`FILE_SHARE_READ`) | Built | `open_for_copy` in `crates/platform/src/file.rs` | — |
| 5.2 | `files.own_usn` and `own_from` in `baseline.sql` | Not built | needs the schema (build step 1) and the USN platform (bounded §1.6, build step 2) | Build (build step 5) |
| 5.3 | Bracket tests: a rating write is not pending again; an external change in the bracket is caught | Not built | — | Build after build step 4 |
| **Build step 6. Parser** | | | | |
| 6.1 | Boot, fixups, records, runs, `$SDS` | Built | commit `7eb43691` (2026-12-02) | — |
| 6.2 | Oracle: `mft` 0.10 parses the captures the same way | Built | volume `tests/captures/` | — |
| **6.3 Mutation test** | | | | |
| 6.3a | The mutation test asserts no panic | Built | asserts no panic | — |
| 6.3b | The mutation test asserts errors on changed bytes, as the plan says | Not built | ignores results; the plan says changed bytes give errors | Align the test or amend the plan |
| 6.4 | `cargo deny` run for the oracle | Unrecorded | license claim checked against manifests only | Run and record |
| **Build step 7. MFT reader** | | | | |
| 7.1 | Record sweep | Not built | only the harness (`crates/volume/examples/measure.rs`, `records` mode) | Build |
| 7.2 | Tree, link and value rows; join; spill; roots; access cache | Not built | — | Build in the server, not in the helper, which passes on one piece at a time and writes no file (`ROADMAP.md` RM51) |
| **7.3 Flush before the sweep, on a separate `GENERIC_WRITE` handle** | | | | |
| 7.3a | `flush` exists | Built | `crates/platform/src/mft/windows.rs` | — |
| 7.3b | The flush runs before the sweep, on a separate `GENERIC_WRITE` handle | Not built | nothing calls `flush` | Build |
| 7.3c | The flush cost is measured | Not built | 939 ms on C: in a prototype; the 2026-11-14 source is not in the repo | Measure |
| 7.4 | Root-directory handle answers the geometry unelevated | Validated | `FSCTL_GET_NTFS_VOLUME_DATA` probe | — |
| 7.5 | All step 7 tests | Not built | — | Build |
| 7.6 | Cursor seeded by an MFT read (U0), per volume (pairing rule C) | Decided 2026-12-05 | MFT section 2, Consistency item 4 | Build in build step 7 |
| **Build step 8. Helper, source, flags** | | | | |
| 8.1 | `pg-volume` bin target, protocol, helper, `build.rs` | Not built | no `crates/volume/src/bin/`, `protocol.rs`, `build.rs` | Build |
| 8.2 | Launch with `ShellExecuteExW`; pipe server and client; DACL; PID checks | Not built | `crates/platform/src/mft.rs` exists (the module root: `VolumeReader`, `AlignedBuf`, `flush`, `AccessChecker`) but has no launch, pipe, DACL or PID code, and none exists in the repo | Build |
| 8.3 | Cargo features for windows-sys (`Win32_UI_Shell`, `Win32_System_Pipes`, `Win32_Security_Authorization`) | Decided 2026-12-05 | — | Apply |
| 8.4 | Cost rule and source choice | Not built | — | Build by `ROADMAP.md` RM51: a limit in folders for each drive, and no probe walk |
| 8.5 | `--full` and `--walk` flags | Not built | — | Build |
| 8.6 | `ResizeJournal` request (Q-S6) | Not built | MFT plan, Requests section | Build |
| 8.7 | Pipe tests: first-instance refusal, DACL, PID check, frames | Not built | — | Build |
| O1 | Cost-rule figures disagree: E: random-read latency (13–30 ms vs 5.3–12 ms); index runs (896,130 vs 935,822) and reads (896,131) | Closed 2026-12-24: RM51's limit comes from new measurements, not from these figures | `ROADMAP.md` RM51 | — |
| **Build step 9. Live following** | | | | |
| 9.1 | Doorbell per volume a root spans: `ReadDirectoryChangesW` on each volume's root, overlapped and cancellable (pairing rule C) | Not built | Probe evidence, below: a watch on a root did not report a file written inside a nested volume below it; a watch on the nested volume's own root did | Build (build step 9) |
| **9.2 Device notification for volume state: `CM_Register_Notification` (mount, dismount, eject)** | | | | |
| 9.2a | `CM_Register_Notification` for mount, dismount and eject | Built | `crates/platform/src/mounts/source/windows.rs`: arrivals at `:297`, links at `:394`; built in `VOLUME_OFFLINE_PLAN.md` step 7. Probes in the Probe evidence section: a device-handle listener fired for a drive-letter assign and remove on its volume, and for a dismount; a folder mount of another volume under it fired nothing on its listener, and one NAME_CHANGE on the nested volume's listener | — |
| 9.2b | The guard the doorbell needs (`GuardEvent::RemovePending`, `guard()`) | Not built | designed, not built (`VOLUME_OFFLINE_PLAN.md`, "The guard API") | Build with build step 9 (row 9.4) |
| 9.3 | Debounce and the journal-pass runner | Not built | — | Build |
| 9.4 | Tests: one debounced pass; a change inside a nested mount gives that volume's pass (pairing rule C); none outside roots; burst handling; the guard through the eject double | Not built | — | Build (build step 9) |
| 9.5 | USB safe-eject capture, checked against the 9.4 double | Not built | — | The user runs one safe eject with an unelevated logger running |
| **Build step 10. Measure** | | | | |
| **10.1 Whole MFT read on E: against the 7.8 min sweep** | | | | |
| 10.1a | The 7.8-minute sweep figure is recorded | Built | this plan's Measurements table | — |
| 10.1b | Whole MFT read on E: measured against the 7.8-minute sweep | Decided 2026-12-24 | `ROADMAP.md` RM51 and stage 7 | Build; the first read of E: only compares; record the result outside this plan |
| 10.2 | Index and low-IO rows reproducible from HEAD | Not built | not in `docs/reference/IO.md`, `STORAGE.md`, PLAN M1 or `crates/README.md` | Build |
| **10.3 `peak_private_bytes` recorded, not capped; flat as the volume grows** | | | | |
| 10.3a | The gauge `process.private_bytes` | Built | `pg_span::gauge` in `crates/library/src/runner.rs` | — |
| 10.3b | A peak record of `peak_private_bytes`, not capped | Not built | — | Build |
| 10.3c | The 1x/10x comparison | Not built | — | Build |
| 10.3d | The flatness check as the volume grows | Not built | — | Build |
| 10.4 | RAM assertion: Δ ≤ max(4 MiB, 5%) (bounded-memory plan) | Not built | — | Build |
| 10.5 | Final check after steps 7–8 | Not built | — | Build |
| 10.6 | Journal charge: 317 bytes per small create | Validated 2026-12-05 | `usn_validate.ps1` | — |
| 10.7 | Idle write rates: C: 11.8–13.1 MB/h; D: 2.5 MB/h; E: none | Validated 2026-12-05 | `usn_rate.ps1`, 95 s | Under-load rate not measured |
| 10.8 | E: walk duration from `scans` timings | Withdrawn 2026-12-07: no decision needs it | — | — |
| **Open** | | | | |
| O2 | Measurements table not validated (the owner dropped it) | Open | Measurements section | Decide |
| O4 | Pairing rule C: gaps (c) and (d) of the 2026-11-07 rule (bounded §3.2) | Closed 2026-12-24: nothing is matched across drives any more | `ROADMAP.md` RM28, RM47 | — |

The journal pass this plan depends on is the bounded-memory plan's §3.9 (build step 4), which is not built. The rows marked Open or Build are the open work.

## Context

The scanner (`crates/scan`: the walk in `walk.rs`, its entry in `run.rs`, over `pg_platform::dir::Lister`) lists every
folder with `GetFileInformationByHandleEx(FileIdBothDirectoryInfo)`, and every rescan walks everything again. A cold walk
of a large volume pays a seek for each folder and for each of its index blocks: E: has 587,166 folders and 97.6M files,
whose indexes hold 35.7 GB in 935,822 runs (Measurements).

The goal: large scans at sequential speed with a real progress bar, rescans in seconds from the USN journal, and the same
catalog rows whichever source made them (but for deviation J-g, Values). Rows are keyed by `(volume serial, NTFS file
ID)`. The 64-bit file ID is the MFT record number with the sequence number in the top 16 bits (checked: the live ID
`ce00000014dd1f` is record `14dd1f`, sequence `ce`, as stored in that record). Only NTFS is supported
(`docs/reference/STORAGE.md`).

**Scope.** The MFT read is added beside the walk, not in place of it (decided 2026-12-02): a first scan or a Full rescan
takes the walk or the read by cost (Which source a scan takes), and every rescan is a journal pass. The journal pass is
`docs/plans/BOUNDED_MEMORY_PLAN.md` step 3.9 (its Q-N1, decided 2026-11-25), the app's one journal pass. It keeps a cursor
per root and volume (pairing rule C), seeded by a complete walk of the root or by an MFT read with its start position (decided
2026-12-05, section 5.2). It adopts three things from this plan: the own-write bracket rule, data-change reasons and
`files.content_gen`. This plan owns the MFT read, its helper and the helper's requests, the catalog model the scans write
(links, volumes, folders as a tree), and the bracket rule's write-back side.

**Values.** The walk and the journal pass record the values a directory listing returns: size, mtime and creation time
from the directory index (the value truth, user decision 2026-11-07). The MFT read takes each file's own values from its
file record (user decision 2026-12-02; The MFT read, Values from the file records). The two differ only where the
listing's copy is stale, and the first relist of such a file's folder records the listing's copy, once: deviation J-g of
the bounded-memory plan.

## Design

### 1. Which source a scan takes

**Refused, when a folder is added and when it is scanned:**

- **Not NTFS**, by file system type (`GetVolumeInformationByHandleW`). `check_root`
  (`crates/scan/src/refusal.rs:18`, which calls `check_ntfs` on Windows, `:44`) is reached through `pg_scan::check_folder`
  (`crates/scan/src/run.rs:31`), when a folder is added (`crates/library/src/folders.rs:51`), and when it is scanned
  (`pg_scan::scan`, `run.rs:56`). `check_ntfs` also refuses a network path, a drive that isn't fixed, a folder that is a
  link or really elsewhere, and a volume on an opaque disk.
- **SMB shares** (decided 2026-11-01). A share has no MFT, no journal and no mount GUID; two shares of one server volume
  report the same serial with overlapping trees. Supporting them would be a design of its own.
- **A volume whose serial equals another mounted volume's.** A cloned disk keeps its serial, and `files.volume` would merge
  two drives' files. No duplicate serials among the mounted volumes here (checked 2026-11-01, `Get-CimInstance
  Win32_Volume`). `read_system` refuses both mounts that share an identity (`Refusal::Shared`, `table` in `crates/platform/src/mounts/reader.rs`).
  On Windows `Lister::device()` returns `None` (`crates/platform/src/dir.rs:555`), so the walk's
  per-entry check does not run there; the effect on Windows is not verified end to end.
- **A folder inside a registered sync root** (Cloud folders, section 4).
- **A volume with no stable identity** (decided 2026-12-03): a Linux file system with no UUID from the kernel, udev or an
  ext `f_fsid` (`pg_platform::dir`'s `volume_id`). Its device number is all there is and changes at a restart, and a root
  is kept by its volume, so a root there would be lost at every restart. Every NTFS volume has a stable serial, so nothing
  on Windows is refused by this.

**A file-backed virtual disk is placed on its host's disk (decided 2026-12-02; not built).** A mounted VHD is
`BusTypeFileBackedVirtual` (15), one of `OPAQUE_BUSES` (`crates/platform/src/drive.rs:219`), so `check_ntfs` refuses it as
`OpaqueDisk` today (`crates/scan/src/refusal.rs:75`). Its backing can be seen: `GetStorageDependencyInformation`
(`GET_STORAGE_DEPENDENCY_FLAG_HOST_VOLUMES`) gives the volume its backing file is on, and the VHD's reads land on that
volume's disk. Measured 2026-12-02 on a 64 MB VHDX on C:: the call gave the same one entry from the VHD's volume handle and
from its `\\.\PhysicalDriveN` handle (with `GET_STORAGE_DEPENDENCY_FLAG_DISK_HANDLE`): `HostVolumeName` C:'s
`\\?\Volume{GUID}` and `DependentVolumeRelativePath` the VHDX's path on it. So `pg_platform::drive` resolves a file-backed
virtual disk to its host's disk, recursively, and the VHD's root goes on the host disk's lane. A VHD whose host is opaque
stays opaque, and so does `BUS_VIRTUAL` (14, a disk a hypervisor presents). This makes the test VHD (Testing) a library
root on the production path, with no test seam. The bounded-memory plan's `detachable()` (not built) counts a
file-backed virtual disk as detachable, so its ladder walks such a root. Checked 2026-12-05: no code in `crates` calls
`GetStorageDependencyInformation`, so the call is designed and measured (on a scratch VHDX) but not built. The decision stands.

**Local NTFS:**

- a root whose journal cursors are valid on every volume it spans (`usn_roots`, one row per root and volume (pairing rule C); the
  bounded-memory plan's ladder: same journal ID, USN ≥ `FirstUsn`) → **journal pass** (that plan's step 3.9);
- otherwise (a first scan, a ladder failure, a Full rescan), where the helper can elevate and the parent's token has
  SeChangeNotifyPrivilege enabled (Access, section 2) → **the walk or the MFT read, by cost** (below);
- otherwise → **the walk**.

A verification walk (the bounded-memory plan's Q-S5) stays a walk, since its purpose is an independent source.

**The cost rule (decided 2026-12-02).** The MFT read reads the whole volume's MFT whatever the root covers, and cuts what it
sends to the root (section 2); the walk costs the root's folders. So:

- **The read's cost, M:** `MftValidDataLength` divided by the drive kind's record-sweep rate (Measurements: the HDD 214 MB/s,
  the SATA SSD 441 MB/s, the NVMe 658 MB/s; E: 7.8 min, C: 13 s, D: 27 s). `MftValidDataLength` comes from
  `FSCTL_GET_NTFS_VOLUME_DATA`, which answers unelevated on the root directory's handle (section 2, Geometry). The drive kind
  comes from `pg_platform::drive`.
- **A root the catalog knows** (a Full rescan, a ladder failure): its folder count F against the walk's cold cost per
  folder, about 2–3 random reads at the drive's positioning time (Measurements: 13–30 ms on E:, under 1 ms on the SSDs).
  The read is taken directly when F × that cost is well above M (on E: past about 35,000 folders); otherwise the probe walk.
- **A root the catalog does not know** (a first scan), and the cases in between: a **probe walk** with a budget of a tenth
  of M (47 s on E:). It runs as a normal walk; if it completes within the budget, it is the scan. If not, it is stopped, and
  the MFT read scans the root. The budget bounds what a wrong guess costs, and the probe needs no model of the cache: a
  warm cache makes the walk finish within it, so the walk wins exactly when it is cheap. The stopped walk is an aborted
  pass (section 2, Aborted pass): its rows are kept, since they are true, and it sweeps nothing.
- **For scale:** break-even is about 15,000–35,000 folders on E:, 30,000–60,000 on C: and D: (both costs scale with the
  drive). E:'s library folder holds about 99% of E:'s 587,166 folders, so it takes the read, after a probe of 47 s. A cold
  walk of all of E: reads its 896,130 index runs in tree order and each directory's record, about 1.5M random reads, 2–5 h
  at E:'s 5.3–12 ms; the read takes 7.8 min. That is argued, not timed: cold and warm walks are not timed (user decision
  2026-12-02: earlier cold-cache runs gave no meaningful data).
- **Several roots on one volume** due a full scan at once share one read when the read wins for any of them; their probes
  run first, one at a time, each with the same budget. Library roots never nest: `add_root` refuses a folder inside a root
  (it changes nothing; `crates/catalog/src/roots.rs:125`) and replaces the roots inside a new one, so each directory belongs
  to at most one root.

**Flags and actions.** The flags are the driver's (`pg-driver run --passes`, `crates/driver/src/main.rs:62`). The driver has
no `--full` or `--walk` yet (step 8): `--full` forces the MFT read for any root, `--walk` forces the walk (the differential
test); with neither, the cost rule chooses. In the app, "Full rescan" of a root takes the cost rule where the helper can
elevate, else the walk; the rescan button is a fallback, since live following runs journal passes (section 8). The
bounded-memory plan's step 3.9 says the same.

**The walker** records what the listing returns: the size, mtime and creation time of each entry (`crates/platform/src/dir.rs`).
A listing's size and mtime come from the directory index, whose copy is stale for a file changed through another of its
links (verified: the other link's `$FILE_NAME` copy still said size 0 and an older mtime), and a listing can't tell the link
count. That staleness is accepted: deviation J-a of the bounded-memory plan (§7), bounded by its verification walks.

### 2. The MFT read

The helper (section 3) reads the volume raw and elevated; the parent, unelevated, applies the entry filter and the access
check and writes through `ScanWriter`. The read covers the whole volume and sends only the directories under the roots it
was asked for, with the media files in them: the tree knows every directory's parent, so cutting to the roots costs
nothing. A root's volume is found by `GetVolumePathNameW` → `GetVolumeNameForVolumeMountPointW` → `\\?\Volume{GUID}`, and
its directory's record by its file ID (`FileIdInfo` on the root, unelevated).

**Consistency:**

1. Query the journal → U0.
2. `FlushFileBuffers` on a **separate, short-lived** volume handle opened `GENERIC_WRITE` (the call requires it; 939 ms on
   C: in a prototype, one run). The reading handle stays read-only.
3. The record sweep.
4. Store U0 as the journal cursor of each root and volume the read covered (`usn_roots`, one row per root and volume (pairing rule C);
   the bounded-memory plan's step 3.9); the journal pass from U0 replays what changed during the read.

The flush is needed because the records of recent changes can sit dirty in the cache. Measured 2026-11-14 on C:: 8 rounds of
200 new files, read raw right after the files closed: before the flush, 0 to 28 of 200 records read as `present` (the name on
disk), the rest `free`, `in-use-other-name` or `unreadable`; after it, 200 of 200 in every round, the flush taking 149–190
ms. Control: the same files with no flush and a 160 ms wait were unchanged in all 4 rounds. Step 7's flush-consistency test
is the check that matters.

**Reads.** `FILE_FLAG_NO_BUFFERING`, 4 MiB sector-aligned chunks, 2 reads in flight, in extent order, at normal IO priority
(Measurements: 2 in flight equals 1 on the HDD and is 12% faster on the SATA SSD; the low priority hint is rejected, Rejected
alternatives). `pg_platform::mft::VolumeReader` is the unbuffered handle and `AlignedBuf` the sector-aligned buffer (both
built, step 6); the step 10 harness reached 2 in flight with a handle per reader thread.

**Geometry.** `FSCTL_GET_NTFS_VOLUME_DATA` is not called by any code yet. It answers without elevation on a handle to the volume's root
directory (`C:\`, opened with backup semantics) and fails on the device handle `\\.\E:` with error 1. Checked 2026-12-05 from an
unelevated shell on C: and E: (not elevated: `fsutil dirty query` is refused): its `MftValidDataLength` matched the record counts in the
Measurements table (C: 5,921,046,528 bytes = 5,782,272 records; E: 100,553,457,664 = 98,196,736). So step 7's reader opens the root
directory for it, and the helper needs no `VolumeSize` request. Its offsets were checked against live output:
`BytesPerCluster` 0x2C, `BytesPerFileRecordSegment` 0x30, `MftValidDataLength` 0x38, `MftStartLcn` 0x40. The boot-sector
parser gives the same geometry offline (`crates/volume/src/boot.rs`, for a volume or an image read offline). Record 0's
unnamed `$DATA` runs give the `$MFT`'s extents; on E: they continue in extension records named by record 0's attribute list
(482 runs). The low 32 bits of `VolumeSerialNumber` equal `dwVolumeSerialNumber` (checked on D:, E:, F: and G:).

**The parser is our own, in safe Rust** (`pg-volume`, `#![forbid(unsafe_code)]`): the input is untrusted data handled by an
elevated process. The `mft` crate is its test oracle on captured records (step 6).

**The record sweep.** Every record in use is parsed:

- fixups; the in-use and directory flags; the sequence number; the base reference;
- `$FILE_NAME`, every one: parent +0, name length +64, namespace +65, name +66. POSIX (0), Win32 (1) and Win32+DOS (3) are
  kept, DOS (2) skipped; `CreateHardLink` made POSIX names in the measurement. A directory's names build the tree; a file's
  are its links, one per name;
- `$STANDARD_INFORMATION`: a file's creation time (+0x00), last write time (+0x08) and attributes (+0x20); a directory's
  security ID (+0x34, NTFS 3.0 and later), for the access check. A record with security ID 0 has its own
  `$SECURITY_DESCRIPTOR` attribute, sent with it: the root directory (record 5) is one on C:, D: and E: (measured 2026-12-02);
- a file's unnamed `$DATA`: its size, the value's length when resident, else the real size of the segment that starts at
  VCN 0, which may be in an extension record. A WOF file's unnamed `$DATA` holds its logical length (section 4);
- `$REPARSE_POINT`: the tag.

**A file's times and attributes come from `$STANDARD_INFORMATION`** (decided by the design above; checked 2026-12-05). `$FILE_NAME`'s
copy of the times is stale: on a scratch file whose times were set with `SetFileTime` (2001), its raw record's `$STANDARD_INFORMATION`
matched the API exactly, and its `$FILE_NAME` still held the creation time. A one-off elevated reader did this (not kept in the repo).
`FileName::parse`'s times (`crates/volume/src/record.rs:265–274`) are therefore not the source. `record.rs` reads
`$STANDARD_INFORMATION`'s security ID (+0x34) only, so step 7 adds the times and attributes reader, with a test that a captured
record's `$STANDARD_INFORMATION` equals the live file's (`GetFileInformationByHandleEx`).

The record header's directory flag gives the listing's `FILE_ATTRIBUTE_DIRECTORY`; the bits of `$STANDARD_INFORMATION`'s
attributes at or above `0x1000_0000` are NTFS's own, never listed, and are cleared. Extension records hold a file's further
names and the rest of its attributes, its unnamed `$DATA` among them; they are merged into their base by the join
(Streaming), since each names its base. Attribute lists are read only for `$MFT` (record 0) and `$Secure`.

The sweep also reads `$Secure`'s `$SDS` stream (record 9, through its runs, with the same unbuffered reads), which holds each
distinct security descriptor once, keyed by security ID. On C: the stream continues in an extension record named by record
9's attribute list (`pg_volume::mft::Mft::attribute_runs`).

**Values from the file records (user decision, 2026-12-02).** A listing returns the directory index's copy of each file's
values; the record holds the file's own. Every index entry of C: and D: was compared with its file's records (step 10's
check: every index block in use and every `$INDEX_ROOT`, against the record sweep):

|                                                                                         | C: (system)                      | D: (data)      |
|-----------------------------------------------------------------------------------------|----------------------------------|----------------|
| entries compared (DOS names left out)                                                   | 5,385,990                        | 2,060,809      |
| names and parents: records whose `$FILE_NAME`s equal their index entries                | all (13 changed during the read) | all            |
| file entries whose values differ, NTFS's own files and changes during the read left out | 526 of 4,557,708                 | 6 of 1,835,295 |
| … of them with several links                                                            | 286 of 3,601,137                 | 0 of 88,067    |
| directories whose mtime differs (not recorded: `folders` has no mtime)                  | 972                              | 4,236          |

Each difference was classed by the record's change time (`$STANDARD_INFORMATION` +0x10) against the entry's, and in every
class the index copy lags the record: the entry was copied before the record last changed (stale for minutes to over 30
days: edits through another link, archive bits cleared by a backup through one link), or a program set the file's times
back after the copy (installers, `git`), or the copy still holds size 0 from the file's creation. File entries changed
during the read: 24 on C:, none on D:. NTFS's own files (records below 24) keep zeros in their entries and are not library
files.

So the read takes the records' values and reads no index, which saves 29.1 min on E: after the MFT's 7.8 min. A file with
several links gets the record's values on every link. The first relist of a stale file's folder (a journal pass or a walk)
records the listing's copy, once: J-g.

**The tree.** Directories by record number → `(parent, sequence, name, security ID, reparse tag)`: 587,166 on E:, tens of MB.
A name's parent reference is matched to the directory's record, sequence included; a mismatch means the name is stale, and
its record goes on the unknown list. Each directory's place and root are memoized. Cycles in the parent chain are detected,
and their records go on the unknown list.

**Streaming.** A file's record can come before its folder's, and its further names and its `$DATA` can be in extension
records before or after its base. So the sweep writes rows, and sends files once it has read every record:

- the tree;
- a **link row** `(base record, parent, name)` for each kept name of a file, from its base and extension records. A name is
  kept when its extension is a media extension (from the request), as the entry filter would keep it;
- a **value row** `(record, sequence, size, mtime, creation time, attributes, reparse tag)` for each base file record with a
  kept name or an attribute list (its kept names may be in extension records), and a size row from an extension record that
  holds the unnamed `$DATA`'s first segment.

After the sweep, every directory takes its root from its ancestors (a directory under no requested root is dropped, and so
are the links in it); the link rows are sorted by record and joined with the value rows (a value row with no link row is
dropped); and the directories and the joined links are sorted by (root, directory record) and merged. Root by root, every
directory is sent as `Folder { dir_ref, rel_path, root }`, followed by its `File`s, so each root's scan is whole before the
next begins (`mark_missing`, section 5), and each folder's files arrive together for `ScanWriter`'s set-based inserts. Under
the bounded-memory plan's rule that no structure grows with the library, the tree spills past a fixed size to an on-disk
table keyed by record number, and the rows are sorted through `pg-spill`'s ExtSort (`crates/spill/src/extsort.rs`, the
bounded-memory plan's D14).

**Unreadable records are never a missing file.** That covers a fixup mismatch, a parse error, a read error and a parent
cycle (none of the first three on C:, D: or E:, measured 2026-12-02). A record is read again after the sweep; if it still
fails, it goes on the pass's **unknown** list, and the scan reports it as an error:

- a directory on the list can't be placed (its name and parent are in its record), so nothing whose parent chain reaches it
  is added, marked missing or unlinked: the catalog keeps that subtree as last recorded;
- a file record on the list names no folder, so it is matched by its reference: the catalog's row for that file ID keeps its
  links and values until a later pass reads it.

The walker has the same rule through its skip list (`Vec<Skip>`, each with a `SkipReason`: `Unreadable`, `Reparse` or
`RefusedMount`, `crates/scan/src/walk.rs`), which it passes to `ScanLease::mark_missing(&self, skipped: &[Skip])`, so the
files under unreadable folders and refused mounts are left alone. Step 3 adds the walker's unknown list to the scan's report
beside the MFT read's.

**Aborted pass sweeps nothing.** A pass that is stopped, fails, or loses its helper (a crash or a broken pipe) commits no
missing marks and no link removals: `mark_missing` runs only at the end of a complete pass, as today
(`crates/scan/src/lib.rs` module doc). Partial rows may be kept, since they are true. The journal cursor is not stored, so the
next pass replays it.

**Reparse files take their attributes and tag from a live listing (decided 2026-12-02; not built).** A filter driver can
change what a listing shows of a reparse point: WOF hides its reparse point from enumeration (section 4), so the walk sees a
WOF file as a plain file, while its record carries `$REPARSE_POINT`. Rather than keep a list of the tags each filter hides
(WOF `0x80000017` measured, dedup `0x80000013` likely, others unknown), the parent makes the sources agree by construction:
when a directory holds a link of a file whose record has `$REPARSE_POINT`, the parent lists that directory live, with the
walker's own lister as the unelevated user, and takes every entry's attributes and tag from the listing (the tag is in
`EaSize`, section 4). The entry filter then decides what the walk would; the values stay the records'. Such directories
(counted 2026-12-02 from their index entries with the reparse attribute): none on D:, 2 on E:, 31,568 of C:'s 827,945
(WOF-compressed system files, app packages).

**Access: the client's view, from the security descriptors (decided 2026-12-02; not built).** The primitive,
`pg_platform::mft::AccessChecker` (`crates/platform/src/mft/windows.rs:85`), exists; no scan calls it, and it has no
per-security-ID cache. The walk runs as the unelevated user, so it never lists a folder that user may not list: the folder
is recorded as failed and not descended, and its files are not marked missing. The MFT read runs elevated, so the parent
applies the same rule, with no I/O per directory:

- NTFS keeps each distinct descriptor once, in `$Secure:$SDS`, and each record's `$STANDARD_INFORMATION` names its descriptor
  by security ID. The helper sends each directory's security ID, and each distinct descriptor once, before the first folder
  that names it. The parent runs `AccessCheck(descriptor, token, FILE_LIST_DIRECTORY)` with the file generic mapping, once per
  security ID, cached (`pg_platform::mft::AccessChecker`: the parent's unelevated token, or its linked token when the process
  runs elevated, duplicated at identification level). That is the check the kernel makes when the walk opens the folder: the
  stored descriptor holds the inherited entries and the integrity label. A token with SeBackupPrivilege enabled would be
  granted regardless; the unelevated token has it disabled, and the check reads that from the token. Measured 2026-12-02:
  1.3–4.2 µs a descriptor, 13 ms for all of C:'s 8,948 (Measurements).
- A denied directory is treated as the walk treats it: recorded as a failed folder, its subtree dropped, and its path on the
  scan's skip list, so nothing under it is marked missing.
- **Traverse.** The check is per directory, as the walk's open is while SeChangeNotifyPrivilege is enabled (bypass traverse
  checking, on for every user by default). A token without it enabled takes the walk (section 1), so the sources never
  disagree on a folder reached only through one the user may not traverse. The source choice reads the privilege from the
  parent's token.
- **What it cannot see:** a filter driver that refuses an open the descriptor allows. Step 7's differential test is the
  guard; a disagreement is settled against the walk.
- The helper sends everything and checks nothing: the elevated process makes no access decision. `first_call` (the
  bounded-memory plan's step 1.6, in `pg_platform::dir`; not built) is the journal pass's check for the folders it relists;
  the MFT read does not use it.

**Progress (decided 2026-12-02; not built).** `PassPhase` (`crates/model/src/progress.rs`; `VolumeRead` is absent) has
scan variants `Scan { folder }` and `ScanJournal` (the bounded-memory plan's 3.9). It gains `VolumeRead { volume, part }`,
with `part` `Records` (records read against `MftValidDataLength / record size`) or `Files` (links sent against the joined
links, known when the sweep ends; the catalog's writes bound it). `pg-scan` begins each phase through
`Control::begin(phase, total)` (`crates/jobs/src/control.rs`). A probe walk shows as the walk's own `Scan { folder }` phase;
when it is stopped for the read, the read's phases begin after it, so the bar restarts once, at most a tenth of the read's
time in.

### 3. Helper, privileges and the pipe

**Elevation is silent on this machine.** The account is an administrator, `EnableLUA = 1`, `ConsentPromptBehaviorAdmin = 0`;
`Start-Process -Verb RunAs` ran without a prompt (2026-11-01). Processes still start with the filtered token. The raw read
needs an elevated handle, so it runs in a helper.

**Journal reads are the parent's,** on every machine, through `pg_platform::usn` (the bounded-memory plan's step 1.6, not
built): `FSCTL_READ_UNPRIVILEGED_USN_JOURNAL`, gated by its `unpriv_selftest` (bounded §3.9, D37). The privileged `FSCTL_READ_USN_JOURNAL` is
withdrawn (decided 2026-12-07). The unprivileged read is not on Microsoft Learn; it is declared in the SDK's
`winioctl.h` (10.0.26100.0, `CTL_CODE(9, 234, METHOD_NEITHER, ANY_ACCESS)` = `0x903AB`), and BuildXL uses it. Verified from an
unelevated process on D: and E: (a prototype, not kept):

- it works on a handle to the volume's **root directory** (`E:\`, `FILE_READ_ATTRIBUTES`, `FILE_FLAG_BACKUP_SEMANTICS`), and
  so does `FSCTL_QUERY_USN_JOURNAL`; a handle to the volume device (`\\.\E:`) fails with error 1;
- **names come back blank**; the file ref, parent ref, reason and attributes are present (the pass needs no names);
- the start USN must be one the journal returned: a USN mid-record fails with 87;
- the privileged `FSCTL_READ_USN_JOURNAL` fails unelevated with 5. Elevated, it also fails with 5 until its privileges are enabled; with SeBackupPrivilege and SeManageVolumePrivilege enabled it succeeds and returns names (withdrawn, decided 2026-12-07).

**The helper is `pg-volume.exe`,** the bin target of `crates/volume` (decided 2026-12-02):

- **The library** is `#![forbid(unsafe_code)]`: the parser (`boot.rs`, `fixup.rs`, `record.rs`, `runs.rs`, `sds.rs`), the
  record sweep and its rows (`mft.rs`), and the frame protocol (`protocol.rs`, shared by the helper and the parent), written
  over a `Device` trait, so all of it runs on images and fuzz input with no volume.
- **Its OS calls live in `pg-platform`,** as the repository requires (`tools/boundaries.py`: `windows_sys` and `cfg(windows)`
  only in `pg-platform`): `pg_platform::mft` (Windows only; elsewhere every call is `Unsupported`) holds the volume geometry,
  the unbuffered reads, the flush, the `AccessCheck` against a descriptor, the pipe server and client, the `ShellExecuteExW`
  launch and the PID checks.
- **Its layer line** (`tools/crate-layers.txt`) becomes `volume: model platform spill` in step 7 (`volume:` today). It needs no
  `UNSAFE_CRATES` entry (`tools/test_ci_files.py`).
- The media extensions come in the request (`pg_model::media` keeps the list). An elevated CLI runs the same code in-process.

It is not `gallery.exe`: the app and the driver open, and would create, the catalog at start; Qt and FFmpeg DLLs would load
elevated (`just deploy` puts them next to `gallery.exe`); and an elevated UI can't receive drops from Explorer.

**Launch:** `ShellExecuteExW` (`runas`, `SW_HIDE`). The parent's environment is not passed (verified: a variable set in the
parent was empty in the elevated child), so everything comes in the request. On a machine that would prompt, the helper
starts only for a scan the user asked for, or a journal resize the user accepted; live following is the parent's,
unelevated, so it never prompts. A user who isn't an admin gets the walk for a full scan, and journal passes for rescans.

**The pipe** (prototyped; not in the tree):

- The parent creates it with `FILE_FLAG_FIRST_PIPE_INSTANCE`, `PIPE_REJECT_REMOTE_CLIENTS`, `nMaxInstances` 1, a random 128-bit
  name, and a DACL granting `FILE_GENERIC_READ | FILE_GENERIC_WRITE` to the user's SID, without `WRITE_DAC`. The elevated
  helper gets through that DACL when it runs as the same account (true here; another admin account's elevation would be
  refused).
- Measured 2026-11-14 (`PipeFirstProbe.cs`, `PipeFirstProbe2.cs`; the sources are not in the repository): a second create
  with the flag, instance limit not reached, fails with 5; with the limit reached, 231 (`ERROR_PIPE_BUSY`); limit 1 without
  the flag, 231; without the flag, a same-name create succeeds as another instance up to the limit; a squatter made without
  the flag, then a flagged create at limit 2, is refused with 5. At limit 1 the limit alone refuses a second create; the flag
  is a backstop.
- The DACL keeps other accounts out. A process running as the same user reaches the pipe whatever the DACL says, so each side
  checks the other: the helper checks `GetNamedPipeServerProcessId` against `--parent`, and the parent checks
  `GetNamedPipeClientProcessId` against the child's PID from `ShellExecuteExW` (`GetProcessId` on its handle). Any other
  process is disconnected and the parent listens again, within a bounded connect wait; a declined UAC prompt or a helper that
  never starts ends the wait.
- The helper exits when the pipe breaks, and waits on the parent's handle. One helper per app session, started on first need;
  each launch gets its own pipe, so no instance outlives its helper. The helper connects as a client, which needs no
  instance-creation right.

**Requests are closed:** `FullRead { volume, roots, extensions }` and `ResizeJournal { volume, max_size, alloc_delta }` (the
bounded-memory plan's Q-S6: a resize the user accepted, `FSCTL_CREATE_USN_JOURNAL`, keeping the journal ID). The volume must
be local NTFS; `roots` are the file IDs of the roots' directories on it, which the parent takes unelevated. `FSCTL_GET_NTFS_VOLUME_DATA` answers unelevated on the root directory (section 2, Geometry), so the helper takes no third request.

**Frames.** Length-prefixed little-endian frames, 1 MiB writes; pipe backpressure is the pause. The helper sends every
directory under the requested roots (the catalog keeps them all) and the files with a media name in them; NTFS's own metadata
directories (`$Extend` and the system records), which no listing returns, are not sent. A `Folder` frame carries the
directory's root, path and security ID; a `File` frame carries the file's values, attributes and reparse tag as its record
holds them; a `Descriptor { security_id, bytes }` frame carries each distinct descriptor once, before the first folder that
names it. The parent applies the entry filter (`crates/scan/src/filter.rs`, section 4, not built) and the access rule, so the
sources agree; the helper's only filter is the media extension, which keeps the stream to the files the filter could keep.

**DLL planting is closed:** `pg-volume.exe` links with `/DEPENDENTLOADFLAG:0x800` (`LOAD_LIBRARY_SEARCH_SYSTEM32`; set in
`build.rs` as `cargo:rustc-link-arg-bin=pg-volume=/DEPENDENTLOADFLAG:0x800`, so no other target gets it), so its static imports
resolve only from System32. The flag does not restrict run-time `LoadLibrary`, so the helper has none, structurally (decided
2026-12-02): `pg-platform`'s run-time loader (the `dll` module and its `libloading` dependency, unconditional today in
`crates/platform/Cargo.toml`) becomes an optional feature the helper does not enable. Step 8's import-table test asserts no
`LoadLibrary*` or `LdrLoadDll` import.

**Known limit:** the exe in a user-writable folder could be replaced. On this machine, while silent elevation is on, any
process running as this account can elevate without a prompt, so a replaced exe adds nothing here; on a machine that prompts,
it is live. Closing it needs an install to an admin-only folder: out of scope until there is an installer.

### 4. Entry filter, reparse points, cloud folders and hard links

The filter moves to its own module, `crates/scan/src/filter.rs`, so the walk and the MFT read's consumer share it (today
`Kept` and `kept` in `crates/scan/src/walk.rs`, with the skipped names in `crates/scan/src/skip.rs`).

**Reparse points.**

- **Links are followed when they point to NTFS** (the owner's decision 10 of `docs/plans/MOUNT_POINTS_PLAN.md`, D-061,
  2026-11-23, confirmed 2026-12-03; an earlier draft of this plan skipped every name surrogate, which contradicted it). A
  junction or volume mount (`0xA0000003`) or a symbolic link (`0xA000000C`), folder or file, is followed when its target
  passes the checks a root passes (local, fixed, NTFS; on Linux an allowed file system), as that plan's work package 8 builds
  it: the tag from the listing decides with no open, a followed folder is listed under the link's path inside the root, its
  files take the target's identity, and the target's identity goes on the walk's chain so a cycle ends as a loop. A link
  whose target is refused is recorded (`LinkRefused`) and skipped. A WSL link (`0xA000001D`) has no target Windows resolves,
  and is skipped.
- **The MFT read doesn't resolve links.** Its tree is one volume's records, and a link's target can be anywhere, on that
  volume or another. A followed link's subtree is listed by the walk within the same scan, under the link's path, as a
  reparse file's attributes come from a live listing (section 2).
- Cloud tags are excluded (Cloud folders, below).
- Every other reparse file is kept as a plain file (WOF `0x80000017`, dedup `0x80000013`, any tag neither a link nor cloud),
  unless it is not local (`OFFLINE`, `RECALL_ON_DATA_ACCESS`). Today's rule loses such files: a deduplicated photo shows the
  reparse attribute in a listing, and the walk adds no new reparse file, so a photo on a dedup volume is never added.
- The tag comes from `EaSize` of `FILE_ID_BOTH_DIR_INFO` when the reparse attribute is set (MS-FSCC; measured 2026-12-02 on
  Dropbox's placeholders). Step 6 added it to `pg_platform::dir::Entry` (`reparse_tag`, beside `attributes`,
  `crates/platform/src/dir/listing.rs:30–33`); nothing in `pg-scan` reads it yet (`kept` ignores it, and the fake listing
  sets `None`). The MFT read takes a reparse file's tag from a live listing (section 2).
- Today's reparse branch (`crates/scan/src/walk.rs:901–915`): a reparse folder is not descended (on the skip list as
  `SkipReason::Reparse`), and a reparse file gets a row only if it already has one (verified 2026-12-05). Links are not
  followed. Step 3 replaces the branch with the rules above, the link following included.

**WOF (measured 2026-11-14).** `C:\Windows\System32\notepad.exe` has the WOF tag `0x80000017`, the named `$DATA`
`WofCompressedData`, and an unnamed `$DATA` in extension record `0x1516D`, non-resident, with a real size of 200704, the
logical length. A WOF file made from a scratch copy with `FSCTL_SET_EXTERNAL_BACKING` (`WOF_PROVIDER_FILE`,
`FILE_PROVIDER_COMPRESSION_XPRESS8K` = 2) has the same shape, and its content's SHA-256 is unchanged. The WOF filter hides the
reparse point from directory enumeration, `GetFileAttributes` and `fsutil reparsepoint query`, while `fsutil file layout` and a
raw read still see it. Both sources record a WOF file as a plain file with its logical length: the walk from its index entry,
the MFT read from its unnamed `$DATA` with the attributes of a live listing.

**Cloud folders: placeholders are excluded from the library (decided 2026-11-13; rules decided 2026-12-02; not built).** Reading
a placeholder downloads it, so what is excluded is exactly what can be a placeholder: the Cloud Files sync roots the OS has
registered, and any entry with the cloud tag. A folder a sync client keeps as ordinary local files (OneDrive or Dropbox without
placeholders) is not excluded: its files are real, and reading them downloads nothing.

Measured 2026-12-02 on this machine (`GetCurrentSyncRoots`, the `SyncRootManager` registry key, and a `FileIdBothDirectoryInfo`
listing):

- one registered sync root, Dropbox (`C:\Users\Torres\Dropbox`); the registry agrees;
- `C:\Users\Torres\OneDrive` is not registered and holds plain folders and files (`0x10`, `0x21`);
- the Dropbox root itself is not a reparse point (`0x100031`); its folders are `0x430` with tag `0x9000E01A`, its files `0x420`
  with `0x9000601A`, unpinned ones with `0x100000` added. Both tags match `tag & !0xF000 == 0x9000001A` (the provider field
  differs), and a listing carries the tag in `EaSize`;
- a hydrated placeholder keeps the reparse attribute: `0x420` is reparse with neither `OFFLINE` nor `RECALL_ON_DATA_ACCESS`, a
  file whose content is local.

The rules:

- **By the tag.** An entry is a cloud entry when `tag & !0x0000F000 == 0x9000001A` (the Cloud Files tags,
  `IO_REPARSE_TAG_CLOUD`), hydrated or not. A cloud file gets no row; a cloud folder is not descended. The scan reports them as
  "cloud" (for example "N cloud files excluded"), apart from links and junctions, which get their own count.
- **By the sync roots,** a path check: a sync root itself is not a reparse point, so the tag can't exclude it. The list is
  `StorageProviderSyncRootManager::GetCurrentSyncRoots` (WinRT, through the `windows` crate in `pg-platform`): the sync roots
  every Cloud Files provider registered for the user. A placeholder can only exist under one, so the list is the whole set;
  where it can't be read, the tag rule still excludes every placeholder. Adding a root inside a sync root is refused, with a
  message, and the walk skips a directory whose path is a registered sync root (a root above one, the profile say, reaches it
  otherwise).
- **Tests (checked 2026-12-05).** No test in `crates` uses the cloud tag yet. `crates/scan/src/tests.rs:178` is a plain reparse
  file with no tag, which this rule leaves as it is, so it does not conflict. The rule's test is new (step 3).
- **Rows that became cloud files are no longer in the library.** A file the catalog has can turn into a placeholder after it
  was scanned: cloud-only storage turned on for a library folder (Dropbox's online-only, OneDrive's Files On-Demand) converts
  the files in place, keeping their file IDs; a library folder moved into a sync root; a catalog made before this rule. A full
  pass treats such an entry as not seen: a cloud folder and a sync root are skipped without a `Skip`, so their links are deleted
  or marked missing by `mark_missing` (section 5), and a file left with no present link is missing, its ratings and analysis
  kept. Kept present, the file would stay on the grid, and opening it would download it. When the folder is made local again,
  the files come back with the same file IDs and are present again.
- **The catalog folder's caution is a different question, with its own list.** `pg_platform::dir::sync_folder`
  (`crates/platform/src/dir.rs`) warns when the catalog folder is inside a sync folder (`crates/app/src/app.rs`): there the
  question is whether a sync client rewrites files there, true of every sync folder, placeholders or not. So it keeps its
  environment list (`OneDrive`, `OneDriveConsumer`, `OneDriveCommercial`, `%USERPROFILE%\Dropbox`) and adds the registered sync
  roots to it.

**Hard links are modelled, not collapsed** (decided 2026-11-25 with the bounded-memory plan's links model, §1.2; built
2026-12-08, row 3.6). The walk keeps no identity set: every name it lists is decided on its own, and a file listed at a name it
has no link at either moved there or has another name there. The writer asks the disk (`Holds::holds_file`, one open of the
entry, `pg_platform::dir::file_id`) whether the places of the file's unseen links still hold it: the first that does not is the
link that moves (the entry keeps its id, logged as a rename), and when all still do, the name is a new link. So the outcome does
not depend on which name the walk lists first. A file another library folder holds is no exception: the walk never moves that
folder's links, so the name listed here is a link of its own, and nothing is skipped (the `duplicates` scan note is retired). A directory reached at two paths that is not an ancestor (a Linux bind mount, a
followed link) is listed at each, and its files get a link at each path (decided 2026-12-08). Every name of a file under a
root is a link (section 5). A hard-linked photo appears in each of
its folders, as in Explorer; ratings and analysis stay per file. A link not seen by a full pass is deleted, or kept as missing
when it was its file's last (section 5, A link's `missing`). The walk and the journal pass record each link's listed values
(J-a); the MFT read gives every link the record's values, which the per-link rule keeps as the file's while any link holds them
(J-g).

**`FileId == 0`** makes its folder unreadable: `kept` gives `Kept::NoId` (`crates/scan/src/walk.rs:164–165`), the folder is
unreadable (in the validate pass, and at `:1173–1174` in the relist), and `unreadable()` counts it in `ScanStats::errors`. The
`..` entry, whose ID is 0, is exempt (`is_dot`, `crates/model/src/name.rs:149`). Z: (Google Drive's virtual drive, FAT32, refused
as not NTFS) gives nonzero IDs (13 of 13 on `Z:\Meu Drive`, measured 2026-11-14), so the comment at
`crates/platform/src/dir.rs:508–509` ("`FileIdInfo` fails on FAT32") does not hold for it. `docs/reference/STORAGE.md`'s FAT row
still says file IDs are unstable; it needs the Z: note and a "not measured" mark (step 10).

### 5. Catalog

The model is **a row per link** (the `links` table) and **volume-relative paths** (the `volumes` table; drive letters are never
stored) (user decision, 2026-11-25).

**5.1 How the schema changes land.** There are no migrations before the first release: the schema is one baseline
(`crates/catalog/src/baseline.sql`; `BASELINE_SCHEMA = 1` and `MIGRATIONS` empty in `crates/catalog/src/schema.rs`), edited in
place until `RELEASED` (`crates/catalog/src/classify.rs`) is not empty, with no back-compat (`docs/plans/HEADLESS_SESSION_PLAN.md`).
A catalog of an earlier layout takes `classify`'s `RebuildCarry`: the rebuild (`crates/catalog/src/rebuild.rs`) makes a fresh
catalog and carries the old rows into it. Step 1 lands on the schema as `docs/plans/CATALOG_SIZE_PLAN.md` Phase 2 (`volumes(id,
serial UNIQUE)`, `mfolders(id, key UNIQUE)`, `folders.mid`, `files.mid`, `files_mn ON files(mid, missing, path_name_key(name))`)
and the bounded-memory plan's Phase 2 (counters and their triggers, `folders.present`, `files_unpaired`, the phased rebuild) left
it, and moves to `links` what that plan keeps per name on `files`. If that plan's `files.name_key` (its 2.1) lands first, it moves
to `links` with the name.

**5.2 Journal state** is the bounded-memory plan's (neither table is in `baseline.sql` yet): the cursor per root and volume in `usn_roots` (pairing rule C),
and the per-directory state in `folder_journal(folder_id PK → folders, state, error, entries, media, reparse_files, cloud_entries)` (its §2.1; `counted` and `wkey` are dropped, since the census is derived from rows), a NOT_CARRIED side table of `folders`, which has a row for every directory (section 5.5).

**Pairing rule C (decided 2026-12-07): one cursor and one doorbell per root and volume.** A journal pass covers every volume its root spans, with one read per volume, and each (root, volume) pair has its own cursor. The cursor is seeded by either of two complete reads of the root (decided 2026-12-05):

- **An MFT read** stores its start position U0 (item 1 of Consistency) as the cursor of each volume it covers, after the flush (item 4 above).
- **A complete walk** of the root takes each volume's journal ID and position before its first listing on that volume, keeps them on its `scans`
  row, and promotes them to `usn_roots` (one row per root and volume) in `finish_scan`'s transaction. Only a walk that completes the root promotes: a
  partial walk, a sub-folder walk or an aborted walk does not. `mark_missing` runs before that transaction, so a crash in
  between leaves the cursor unchanged and the next walk runs again.

The journal pass from a seeded cursor replays every change at or above the position. Changes below it were visible before
the listing, and over-relisting is harmless. The walk's own writes are replayed too, and the own-write bracket (the bounded-memory
plan's 3.9) keeps them from relisting folders. A pass checks the journal ID, `FirstUsn ≤ cursor ≤ NextUsn` and the last-record
fingerprint first, and a walk that outlasts the window does not promote (the bounded-memory plan's 3.9, cursor checks and
window overrun).

**Evidence (probes and code reads, 2026-12-05; scratch scripts, not in the repo).** The seeding rule rests on these:

- **Soundness.** A walk takes the journal's position, with its ID, before its first listing. A change below that position was
  visible before the listing. A change at or above it is replayed, and the replay relists dirty folders, so over-relisting is
  harmless. Records are not readable at once: a scratch file's create record appeared 242 ms after the write. Over 100 creates on
  C:, every create record was at or above the position taken before its create, with visibility of 1–18 ms (median 2 ms). The same
  held for 30 appends, 30 renames and 30 deletes (medians 2–3 ms). The flush test in the repo is still to write.
- **Restart and promotion (code read).** The walk calls `mark_missing` (several transactions), then `finish_scan`, a separate
  `UPDATE scans SET finished` (`crates/scan/src/walk.rs:1440`, `crates/catalog/src/roots.rs:235`). An unfinished scan walks again,
  and each walk inserts its own `scans` row (`crates/catalog/src/roots.rs:504`), so a restart takes a new start position. `scans`
  has no journal column (`crates/catalog/src/baseline.sql:12–17`). The crash between `mark_missing` and `finish_scan` is untested.
- **Unelevated query and read.** `FSCTL_QUERY_USN_JOURNAL` answers on C:, D: and E:. The unprivileged read
  (`FSCTL_READ_UNPRIVILEGED_USN_JOURNAL`, V2 records) returned records on all three, from the oldest retained record. Each record
  carries the parent folder's file reference, which equals the folder's on create records. Names are not usable on this path:
  each record is 64 bytes, the name length is 0, and only the first two characters fit at offset 60 (`usn_name.ps1`). Records are
  matched by file reference instead. The 2026-11-14 measurement cited above has no source in the repo. The unprivileged read also returned the records of a file the caller could not open, and of a file inside a folder the caller could not list (see Probe evidence).
- **`LowestValidUsn` is not usable.** It reads 0, unelevated and elevated, on C: and E:. `FirstUsn` is the lower bound: about
  338 MB below `NextUsn`, matching the 320 MB `MaximumSize`. Both ladder checks test `FirstUsn` (row 4.7 of the Status table;
  the bounded-memory plan's §3.9, 'Cursor checks' and 'Window overrun').
- **Journal window.** The journal is charged per operation, not per byte: 317 bytes per small create; 6.5 KB for 10 MB written in
  64 KB writes. Idle samples: C: 13.1 MB an hour (110 s) and 11.8 MB an hour (95 s, `usn_rate.ps1`); D: 2.5 MB an hour; E: no
  change. At 11.8 MB an hour, 320 MB lasts about 27 hours. A walk overruns only under sustained metadata load: a 3-hour walk needs
  about 340,000 creates an hour (94 a second). Walk duration on E: is not measured.
- **Volumes without a journal.** Z: (not NTFS) fails the journal query with error 1, not 1179 as assumed earlier. Non-NTFS roots
  are refused before the journal is read. An NTFS volume with its journal off (1179, `ERROR_JOURNAL_NOT_ACTIVE`) cannot seed, so
  it walks. Run 2026-12-07 on a scratch VHDX (formatted NTFS; a new volume has no journal, so the probe creates one, then deletes
  it with `fsutil usn deletejournal /D` from an elevated child process). The unprivileged query and read on the root-directory
  handle return 1179, unelevated and elevated, and the journal ID changes when the journal is recreated. The privileged read
  returned 5 in the elevated process and is withdrawn (decided 2026-12-07). Through a mount-point handle, a journal-off volume nested under a volume with a journal also returns 1179 (2026-12-07). The walk that follows 1179 was not tested here.
- **Rebuilds.** Every journal table is NOT_CARRIED (bounded-memory plan, §2.1), so each NTFS root walks once after a rebuild,
  and that walk seeds its cursor. The bounded-memory plan's §5 entry on the links table is struck through and overturned there, so it does not support this.

**5.3 Identity and location split.**

- `files` keeps identity (`volume`, `file_ref`, `created`), `size`, `mtime`, `kind`, `missing`, `pending`, `seq`, `changed`,
  `unpaired`, `turns` and the rest of the per-file state, and the per-file data (analysis, ratings, writes).
- **`links(id, file_id, folder_id, mid, name, ext, size, mtime, created, missing, changed)`** (built 2026-12-03, `baseline.sql`;
  `created` is the listing's creation time, the column `files` has), with `FOREIGN KEY(folder_id, mid) REFERENCES
  folders(id, mid) ON UPDATE CASCADE` (as `files` had it), and `file_id` referencing `files` with `ON DELETE CASCADE`. It takes
  `folder_id`, `mid`, `name` and `ext` off `files`.
  - **Names are not unique.** `links_name ON links(folder_id, name)` indexes the exact name bytes (an NTFS folder can hold two
    names that differ only in case, through POSIX-namespace links) but is not `UNIQUE`: a file that replaced another under the
    same name has its link there while the other's stays until the walk's sweep, and the pairing's replacement tier reads the
    two together (`REPLACED_BY`, `crates/catalog/src/pair.rs`).
  - **Indexes move with them:** `files_mn` becomes `links_mn`, `files_fm` (`folder_id, mid, missing`) becomes `links_fm`, and
    `links_file` on `(file_id, missing)` is new. `files_identity` and `files_present_order` stay on `files`. The link a file is
    read and written through is its first present link by id (`file_link!`, `crates/catalog/src/sql.rs`).
  - `files_unpaired`, keyed on `folder_id` before, is on `files(id) WHERE unpaired = 1` (index `files_unpaired` in `crates/catalog/src/baseline.sql`; read at
    `crates/catalog/src/pair.rs:521`), and the count joins to the root's folders through `links`.
  - **Triggers move by what they key on.** `folders.present` counts the folder's present links, so the `folders_present_*`
    triggers (in `crates/catalog/src/baseline.sql`) move to `links`, and so do the ones that fire on a name or folder: `files_listing_changed`
    (`UPDATE OF name, folder_id, …`), `files_removed_log` (the removal and rename log a client's list reads, RV-0529, one entry
    per grid entry, which is a link), and the folder half of `files_unpark_writes`. The ones keyed on a file's presence or state
    (the `counts` family, `files_pending_*`, `files_source_changed`, `file_failures_*`, the hash-run upkeep, the `missing` half of
    `files_unpark_writes`) stay on `files`.
  - The grid, the folder counts and the order list read links. A file reads and writes through any present link
    (`crates/writeback/src/lib.rs`, the import's paths).
- **A link's `missing` (decided 2026-12-02).** Pairing matches a missing file by its folder and name (tier 1, "same folder and
  name on another volume", and tier 3, "replacement"; `crates/catalog/src/pair.rs` module doc), and a missing file's row is what
  keeps its ratings for that. So a file's last name outlives its absence:
  - a link not seen is **deleted** when its file still has another present link;
  - otherwise it is **kept and marked missing**, as the file's last known place;
  - a file is missing when none of its links is present; a missing file keeps its missing links, so tiers 1 and 3 match on links,
    missing ones included. When the file comes back, its seen links become present and the rest are deleted. Missing links are
    not kept beyond their file's own missing row, so nothing grows with history.
- **Values per link, and the file's from them (decided 2026-11-25).** Each link records the values its source gives: its own
  listing's for the walk and the journal pass, the record's (the same on every link) for the MFT read. Two links of one file can
  disagree (the index keeps a stale copy for the link that was not used). The file's `size` and `mtime` are those of its present
  link with the greatest (mtime, size), a rule that does not depend on the order the links are met; the stale copy has the older
  mtime, so the rule picks the copy closest to the live file. A link write that changes the file's values goes through the same
  rule, and only a change of the file's values bumps `content_gen` (section 6).
  - **Built as triggers (2026-12-03).** `links_file_inserted`, `links_file_updated` (on `size`, `mtime`, `missing`) and
    `links_file_deleted` derive the file's `size`, `mtime` and `missing` from its links: missing when no link is present, and a
    file with no present link keeps the values it had. No statement writes those three columns of `files`: the writers write
    links, and a rewrite of the app's writes every link of the file (`REWRITTEN_LINKS`, `crates/catalog/src/queue.rs`). The stored
    flag a writer sets is the link's, so the missing-writer rule (`crates/catalog/src/missing_writes.rs`) and the verification
    build's write guard (`crates/dbfile/src/write_tag.rs`) are on `links.missing`; both refuse a statement's write of
    `files.missing`, which only the triggers make.
- **Order by link.** (2026-12-18: Not built. The grid still orders by `mf.key, path_name_key(l.name), l.id` at `crates/catalog/src/browse/read/grid.rs:275`; the target order is in `CATALOG_SIZE_PLAN.md` D1.) The grid shows one entry per present link, ordered by `(mfolders.key, path_name_key(name), id)` of the link
  (today the file's, `crates/catalog/src/browse/read/grid.rs`). The Duplicates filter is per file: two links of one file are not
  duplicates of each other.
- **Grid entries are keyed by link (user decision, 2026-12-03).** Every grid consumer keys entries by `FileId` today
  (`pg_model::grid::Entry::id`; the app, the desktop, the web client, selection, the change feed), so two links of one file would
  collide. An entry gets a `LinkId` and carries its file's `FileId`: the grid, selection, keyset paging and the change feed (the
  `changed` stamps and `files_log`) are per link; ratings, turns, thumbnails, analysis and writes go to the file. An entry's
  change number is the greater of its link's `changed` and its file's (built 2026-12-03): a link's own changes (a new link, a
  rename, a move, a missing flip) stamp the link, the file's changes stamp the file as they do today, so a change to a file needs
  no write to its links. `files_log` logs link ids (`link_id`).

  - Step 1 moves the catalog, the app's replies and the grid models to links (`Entry::link`, `Catalog::grid_entry(LinkId)`,
    `grid_entries` giving every present link of the files asked for), and the front end (`crates/client/src/grid.rs`, the
    desktop's model) keys its items by link: the selection and its anchor, a list's position (`Grid::position_of`) and the turns
    waiting to be read again. An edit (a rating, a turn, a border mark) is the file's, so it shows on every item of the file
    (`Grid::edit`); the bordered count and the crop lists count a file once; a reveal and the session's last file select the
    file's first item.
  - **A file under another root is still `Recorded::Foreign` in step 1** (`crates/catalog/src/writers.rs`): a file whose present
    links are all under another root is that root's, and this root's walk writes no link of it. Step 3 gives it a link in every
    root that lists it.
- **Root removal** deletes the root's links (today `remove_root` takes the root's files out for good,
  `crates/catalog/src/roots.rs:180`); a file with a link under another root stays, and a file left with no link is deleted.
- Everything that reads `files.folder_id`, `mid`, `name` or `ext` moves to `links`: 136 lines name `folder_id` in
  `crates/catalog/src/**/*.rs` (115 of them outside `browse/`; grep count, 2026-12-02), none in `crates/thumbcache/src`; also the
  name filter `pg_contains(f.name, ?)` (`crates/query/src/lib.rs`), the grid order, the scope's `mf.key` range (`scope`,
  `crates/catalog/src/browse/read/scope.rs`), and the tests that query them (`crates/library/tests/video.rs`, `writeback.rs`).

**5.4 Volumes, paths and mounts.**

**Volumes.** Identity is the 64-bit NTFS serial, done and stored: read as 64 bits (`FILE_ID_INFO`, in `Dir::volume`,
`crates/platform/src/dir.rs:510`), carried as `FileIdentity::volume: u64` (`crates/model/src/ids.rs:83`), interned by the
catalog-size plan's D8 as `volumes(id INTEGER PRIMARY KEY, serial INTEGER NOT NULL UNIQUE)` with `files.volume` its id and the
serial stored signed (`identity_to_sql`, `crates/catalog/src/convert.rs`). Measured on C: 2026-11-14: `FileIdInfo` gives
`2cac2355ac2318ba`, whose low half is `vol`'s; `FSCTL_GET_NTFS_VOLUME_DATA` gives the same. Step 1 adds `guid_path` and `label`
(the `volumes` table in `crates/catalog/src/baseline.sql`, built), which offline mounts need; `folders` and `roots` reference `volumes.id`. `volumes` has no journal
columns: the cursors are per root and volume (pairing rule C).

**Paths relative to their volume; the drive letter is never stored.**

- `folders.path` and `folders.path_key` become the path inside the volume (spelling and key). Roots reference their folder row,
  `roots.folder_id` (the `roots` table in `crates/catalog/src/baseline.sql`, built): the `(volume, rel_path)` form once given for `roots` is not used, and the folder
  row carries the volume. The merged folder key (`mfolders.key`, `PathRules::folder_key`) is drive-free already.
- Where each volume is mounted is resolved from its GUID path at start, at each run, and on device arrival or removal
  (device notifications through `CM_Register_Notification`, decided 2026-12-07; `GetVolumePathNamesForVolumeNameW`), by the mount table (below).
- A full path is the current mount + `rel_path` + name, built in one place: `MountTable::full`, at the edges that open a file or
  show a path. An earlier draft built it in SQL (`pg_path`, over a process-wide table); the validation of 2026-12-03 dropped that.
- `file_by_location` (`crates/catalog/src/lookup.rs:178`; the name in this plan, `file_by_path`, is retired) takes a location. Its
  callers are tests.
- Roots: `Catalog::roots`, `add_root` and `remove_root` (`crates/catalog/src/roots.rs:79`, `:125`, `:180`). `is_under`
  (`PathRules::is_under`, `crates/model/src/rules.rs:364`) has these users: `crates/catalog/src/roots.rs`,
  `crates/catalog/src/types.rs`, `crates/catalog/src/removal.rs`, `crates/catalog/src/subtree.rs`, `crates/crop/src/lib.rs`,
  `crates/library/src/coordinator.rs`, `crates/library/src/passes.rs`. The library panel (`crates/desktop-library/src/library.rs`,
  over `crates/app/src/library.rs`) shows roots with their current letter.
- The merge that drops the drive letter is `PathRules::merge` (`crates/model/src/rules.rs`), stored by `PathRules::join_merged`
  (`rules.rs:212`). Besides `folders` and `roots`, two tables store full paths with their letters: `folder_failures.path`
  (`baseline.sql`, its unique key `path_key`) and `scans.root`; the carry converts both. `session` and `views.folder` store no
  letter.
- **The folder tree's drive marks.** Each node carries one bit per volume it is on, shown by current letter or, when offline, by
  volume label. Built: the bits are per volume, by its serial's rank (`volumes: u64`, `crates/model/src/tree.rs:31`; one bit per
  volume, the 64th and later sharing bit 63, `bit()` at `tree.rs:67`). Its shown name by current letter or label is the mount
  table's (`MountTable::volume_name`, `crates/platform/src/mounts.rs:144`).

**The build's location design (decided 2026-12-03, from a survey of every full-path site, validated against this plan and
`docs/plans/MOUNT_POINTS_PLAN.md`).**

- **A location is a volume and a place on it.** One type in `pg-model` (a volume serial and a path with no anchor) is what every
  crate above the system calls holds and passes: roots, folders, a file's folder, removals, parked writes, temps, the failure
  ledger, scan leases and the notices that name a folder. Containment is the same volume and `is_under` on the places
  (`PathRules::location_under`); a key is the volume's serial then the place's `path_key` (`PathRules::location_key`). An earlier
  draft kept full paths in the catalog's API to spare its ~100 call sites; that kept a root's identity on its letter, left an
  offline file no location, and put live system state in SQL, so it was dropped.
- **Full paths are made only at the edges**, by `MountTable::full`: opening a file (the import, hashes, thumbs, placeholders,
  borders, crop, writeback, the app's image serving and its file actions) and showing a path. An unmounted volume is the offline
  case there: the passes skip its files, the UI shows the volume's label with the offline mark. A path comes in as a location
  where it is taken: the app and the CLI locate a picked or typed folder, and refuse one that is on no mounted volume. The
  catalog holds no mount table and no SQL function reads one, so its tests need no drives.
- **As built (commit 3, 2026-12-03).** The app holds one `Mounts` (`Config::mounts`: the system's table, read again before a folder
  is added, or a test's drives), shared by `Catalogs`, the point lane, the job's lanes and the writer; each pass takes the table as
  it is when the pass starts. A work item opens by `full(mounts)` (`MountTable::full_bytes`); one on a volume mounted nowhere is
  opened at no path (`names::set_full`), so its read fails as a file not found and is tried again, and a place is never opened
  relative to the working folder. Crop counts such a file as missing (save) or skipped (cut); the app's image serving fails it as
  the original's failure; the writer parks it offline (`folder_away`); a temp on it is kept for later. The words show a location
  through `pg_wording::Places`, which the desktop builds once over the live `Mounts` (it implements `ShowLocation`): a mounted
  location at its full path, an offline one as `[serial]\place` (the offline label waits for `volumes.label`). The tree names a
  folder's volumes by `MountTable::volume_name`: where the volume is mounted first (`D:`), else its serial. A walk is refused
  before it starts with `VolumeOffline` when no mount places its root (not recorded: the root waits), and with `VolumeChanged`
  when the folder opened is on another volume than the root's (recorded in the folder ledger). A folder whose path is on no volume
  of the table is refused at the add as `NoStableIdentity`.
- **A folder's location is its root's volume and the path the walk lists it by**, not the volume its directory is on: a followed
  link (section 4) and a Linux nested mount are listed under the root, and their files keep the identity of the volume they are on
  (`files.volume`). A root's folders are one key range on one volume.
- **The drive letter is the only thing that tells two volumes' folders apart today**: it leads `path_key`
  (`PathRules::path_key`, `crates/model/src/rules.rs`), and `is_under`/`same` compare anchors. So the volume joins every key and
  comparison in the same commit that drops the letter. As built, the volume's serial (8 bytes, big-endian) leads the stored
  `path_key` of `folders` where the letter led it, so its unique key and `under_range!`/`under_root!` stay
  one range per subtree, on one volume; `PRIMARY KEY(volume, path)` on `temp_leftovers`, and `folder_id UNIQUE` (no path column) on `roots`,
  `root_removals` and `write_parked_roots`; and the orders by path (`roots_on`, the ledger's, the removal's adoption) by `(volume, path)`.
- **Besides the four above, these store full paths and become locations**: `scan_leases.root`, `root_removals.path`,
  `write_parked_roots.path`, `temp_leftovers.path` and `file_writes.temp`; and the notices that name a folder hold a location (the
  carry converts the stored ones it can locate, and keeps the rest as text). `scan_leases` keeps its place as bytes beside its
  `volume` column, which is the location's form (`baseline.sql`).
- **The mount table** (`pg_platform::mounts`, built 2026-12-03) is the listing of `MOUNT_POINTS_PLAN.md`'s work package 7 (its
  `Volumes`), built once for both: each volume once, by its stable identity, with every point it is mounted at and, for each
  point, the place on the volume it shows (a Linux bind mount of a subfolder shows that subfolder; a Windows mount always shows
  the root); pseudo file systems, file mount points and volumes with no stable identity are left out. The system's table is read
  at start and on device changes; a test makes its own.
- **The carry takes the mount table as an argument**: a carried root or folder with no files finds its volume by where its old
  path is mounted now. As built (`crates/catalog/src/rebuild/locate.rs`), an old full path is located by its anchor: the mount
  table's answer when the old files agree with it (the located volume held files under that anchor, or the anchor held none),
  else the volume that held most of the anchor's files, its place being the old path's parts. A row that neither locates is
  dropped and counted in the log (`copy:located-log`), as are the rows of a dropped root (its ledger rows, scan requests and
  parked writes). A notice that names a located folder carries its location; `folder-already-added` and `folder-refused` keep their
  full path, which is what the user picked.
- **A replaced disk.** A root on a volume that isn't mounted waits (offline). `MOUNT_POINTS_PLAN.md`'s "Use this disk" moves a
  root's locations to the volume its folder is on now, and the pairing re-binds its files (tier 1). Its known limit "a disk
  remounted at a different folder breaks its stored root" is gone: a location has no letter.
- **Crop's copies** go under the chosen folder, then a part that names the drive, then the root's place. The part is the volume's
  label, or its serial in hex when the label is empty or another mounted volume has it (decided 2026-12-03; today it is the drive
  letter, which a re-lettered drive would change). As built (`VolumeFolders` in `crates/crop/src/lib.rs`), the labels are the mount
  table's for the volumes mounted now and the catalog's (`Catalog::volume_labels`) for the rest, so "another volume" is any of
  those, offline ones included, and a label that is no name (`.`, `..`, a separator in it) is the serial too.
- **Offline volumes.** A volume that isn't mounted is offline: its files show as unavailable, not missing, and come back as they
  were when it returns, under whatever letter. The grid and viewer show cached thumbnails with an "offline" mark, opening the
  original says the drive is offline, and the import, borders, thumbnail and writeback passes skip it (writes stay queued). The
  library's lanes are keyed by physical drive, each holding the volumes of its roots (`crates/library/src/lanes.rs`,
  `lane_volumes`): an offline volume has nothing to run on its lane, and its rows stay unchanged. A full MFT read runs on the lane
  of its volume's drive.

**5.5 Folders are one tree per volume, from the volume's root (decided 2026-12-03).** As a file is its identity (`files`) with a
link per place it is listed (`links`), a directory is its identity (`directories`) with a folder row per place it is listed
(`folders`). With links followed (section 4), one directory can be listed at two places under the roots (through a link, and
where it is), and the volume of its identity is its own, which differs from its place's volume under a link; so identity and
place are apart.

- **`directories(id, volume, file_ref)`** with `UNIQUE(volume, file_ref)`: the database enforces that one directory is one row. It
  holds what is the directory's, not a listing's: its unreadable state, its reparse and cloud tag, its being skipped or unknown in
  a scan, its access check. The USN journal and the MFT read name a directory and its parent by their refs, so a journal record
  changes the identity once and reaches every place it is listed through it. Every part of it is read again by a scan, so it goes
  with its last place (a trigger on `folders`' delete and on a change of `directory_id`). The `directories` row holds the identity
  only (`volume`, `file_ref`). The journal's per-directory state (`folder_journal`, bounded §2.1) is journal schema, so it lands in step 1 with the rest of
  that schema (build step 1, decided 2026-12-07), beside the folder row. The access check's result stays deferred to the section that
  reads it (section 4).
- **`folders`** is a place: `parent_id`, `name` and `name_key` (the name's key under the path rules, case-folded on Windows) are the
  truth, with `UNIQUE(parent_id, name_key)`; `directory_id` points at its identity (NULL until a scan reads it; indexed, not unique);
  the place's `volume`, `path` and `path_key` are derived from the chain and indexed for `under_root!` range queries. The index is
  `folders_path_key`, UNIQUE on `path_key` alone, not `UNIQUE(volume, path_key)`: the key leads with the volume's serial
  (`baseline.sql`), so it is unique per volume and the extra column would repeat what the key holds.
- **The tree starts at each volume's root.** A volume's root folder is the row with the empty place, and it alone has no parent:
  `CHECK ((parent_id IS NULL) = (path = X''))`, with `folders_path_key` making it one per volume. Every other row has its parent's
  row, so the tree holds the folders above the library folders too, up to the volume's root. Nothing re-parents a folder when a
  library folder is added (around earlier ones or not), begun for removal or carried: each only adds the rows a chain lacks.
- **Every other place is a folder row.** `roots.folder_id`, `root_removals.folder_id`, `write_parked_roots.folder_id`,
  `scans.folder_id` and `folder_failures.folder_id` replace their `(volume, path)` copies, so a rename, a move or a re-key reaches
  them with no rewrite of their own; the catalog's API takes and returns their locations as before, read through the folder rows.
  A folder the walk fails on (unreadable, a refused mount) gets its row for the ledger to name.
- **Rows go leaf first.** A folder row is deleted only when it has no links, no children, and no row of another table names it
  (those foreign keys restrict); the removal's sweep (`delete_empty_folders`) deletes the subtree's rows so, and then the chain
  above it while it is left with nothing, so the folders above a removed library folder go with it unless another place still
  needs them.
- **One merge.** Two rows that turn out to be one place (a re-key that folds two names into one key, `lifecycle.rs` and
  `upgrade.rs`; a stale row at a move's target) are merged by one function: the dropped row's links and the rows naming it move to
  the kept one, its children are re-parented to it and take the values of their new place (their `name`, `name_key`, `path`,
  `path_key` and `mid`, with the rows under them, as `rekey` does for a move), and children that then share a `name_key` are merged
  the same way, down the subtree.
- **A rename or move is found by ref, by the walk** (step 1's walker reads each directory's identity as it enters it). When it
  enters a place P that has no row, for directory X, before it writes P's files (so the moved links are seen ones when
  `mark_missing` runs):
  - a place of X whose old place no longer holds X on disk is moved to P by **`move_folder(old, new)`** (a free function in
    `crates/catalog/src/tree.rs:264`, called from `crates/catalog/src/writers.rs:405`; there is no `Catalog` method of that
    name): it merges a stale row already at P first (One merge), changes one `parent_id`/`name`/`name_key`, then rewrites the
    derived `path`, `path_key` and `mid` of the folders under it, one statement each; their links' `mid` follows through the
    `(folder_id, mid)` foreign key's `ON UPDATE CASCADE` (as `files.mid` does today). The grid orders by `(mfolders.key, name
    key, id)`, so order needs no rewrite of its own;
  - when every old place of X still holds it, P is a second listing: a new folder row under the same identity;
  - when more than one old place is stale, the one with the lowest id moves, and the others are left to `mark_missing`;
  - an old place the walk can't check (its volume offline) or may not change (under another library folder whose scan holds the
    lease) is taken as still holding X: P is a second listing, and the old place's own scan settles it (its links missing, their
    files' data kept by the pairing on identity).
  - The disk answers "still holds" (`crates/scan/src/holds.rs`): a place holds X while the entry at its path has X's file ID; a
    gone path does not, and a failure to read it holds (the walk can't tell).
  - A move stays on one volume: a place on another volume is never checked, so it is a second listing. `move_folder` refuses a
    move of a folder into its own subtree before it writes anything (the row would be its own ancestor), and returns the row's
    `(id, mid)`.
- **A folder's spelling is the disk's.** A folder is found by its `path_key`, which folds case under the Windows rules, so a folder
  whose case changes on disk keeps its row. A walk that finds the row under another spelling respells it: the row and the rows
  below it take the walk's `name` and `path` (`tree::respell`, which walks the chain from the volume's root so each row's `path` is
  its parent's and its `name`). The keys don't change, so no key is rewritten. Under the POSIX rules the key is case-sensitive, so
  a row's spelling is always its key's.
- **Every directory has a folder row** (decided 2026-11-25 with the bounded-memory plan, which overturned its lazy rows; checked
  2026-12-05). The tree holds a row for every directory of a volume, with its identity (volume, file ID) and `parent_id`; the
  bounded-memory plan's `folder_journal` is a side table of those rows. Step 1's code writes the folders that hold media and every
  folder above them to the volume's root; step 3's walker and step 7's MFT read complete the tree to every directory. The
  Measurements table counts 827,945 directories on C:, 225,391 on D: and 587,166 on E:, about 1.64 M rows, on the order of
  0.2–0.3 GB at the per-row sizes above. `ScanWriter`, writing the first file into a folder, makes the rows its chain lacks, the
  ones inside the root with the identity the walk read when it entered each; `add_root` makes the chain to the new library folder
  in its own transaction.
  - The tree's rule (a parent exactly where the place is not empty) is the `CHECK`; that a folder's derived `path` is its parent's
    plus its `name` is checked by the rebuild's `verify` phase after its foreign keys (a tree that breaks it is a data error, as an
    orphan is) and by the catalog's tree tests after each write that changes the tree (a scan, an add around earlier roots, a
    removal, a re-key merge, `move_folder`).
- The tree in the UI is unaffected: its counts come from present links, so folders without media still don't show. Today it groups
  `files` (`FOLDER_COUNTS`, `crates/catalog/src/browse/read/tree.rs`); the bounded-memory plan's §2.1 moves it to `folders.present`,
  which counts present links once step 1 lands.
- **Cost at scale:** a folder row and a directory row per directory (and the few folders above the library folders): 587,166 on E:
  against today's 334 media folders, about 100–150 B each for the place with its path indexes and a few tens for the identity; at
  1B files and 10–50M directories, 1–7 GB and more. A first scan writes them once; a rescan writes only the changes.

### 5.6 Missing marks, the scan writer and the seen sets

**`mark_missing`** (today `ScanLease::mark_missing(&self, skipped: &[Skip])`, `crates/catalog/src/roots.rs:268`, called from the
scan walk) becomes: links under the root that this scan didn't see, except under the pass's skipped and unknown directories,
are deleted where their file has another present link and marked missing otherwise; then files left without a present link are
marked missing. An MFT read is one scan per root it covers, one after another (section 2, Streaming).

**`ScanWriter`** (`crates/catalog/src/writers.rs:246`, built by `Tx::scan_writer`, `crates/catalog/src/tx.rs:46`) is rewritten. It
writes files and links, records folders by ref (moving them), and takes the unknown list. Every source writes through it,
unelevated. It keeps the rules of `docs/plans/SCAN_OPTIMIZATION_PLAN.md` (Phases 1–5 landed 2026-11-17; measurements in
`docs/webclient/scan-optimizations-validation.md`).

- **Inserts are set-based, and the INSERT triggers stay (decided 2026-12-02).** The bounded-memory plan's INSERT triggers on `files`
  (`folders_present_insert`, `counts_files_inserted`, `baseline.sql`) keep its counters exact as a property of the schema, so they
  stay, and `links` gets its own (`folders.present`). A trigger makes every INSERT multi-write, so SQLite opens a statement journal
  per row; measured 2026-12-02 (`stmt_journal_probe`, `crates/catalog/examples/stmt_journal_probe.rs`, release, 4,000 new files in
  one transaction with the writer's known lookup before each, three runs): a plain INSERT per file with the triggers 318–332 ms; an
  upsert per file with them (the app's path) 308–329 ms; an upsert per file with every trigger on `files` dropped 252–266 ms; one
  INSERT for the whole batch with the triggers 36–55 ms. So the batch's new rows (files, then links) go to a temp staging table,
  and one `INSERT … SELECT … RETURNING` per table per batch writes them: one statement and one statement journal per batch, the
  triggers included.
  - **Built 2026-12-03.** `ScanWriter` stages a new file at its first link, and a new link of a known file or of one staged earlier
    in the batch (a second name, found by its identity in the stage), in `temp.scan_new`; `Tx::commit` writes the stage
    (`writers::flush_staged`: the files, then the links joined to their files by identity), marks the new rows seen and empties it,
    and a dropped transaction takes the stage back with the rest. Measured on the new layout the same day (`stmt_journal_probe`,
    release, 4,000 new files, three runs): a file and a link per file with the triggers 565–588 ms, staged 71–89 ms; with every
    trigger on `files` and `links` dropped, 416–421 ms and 29–36 ms.
  - A changed link's guarded UPDATE costs 377–519 ms per 4,000 on the new layout (86–103 ms for the old `files` row): it fires the
    link's triggers and, through `links_file_updated`, the file's. Changed rows are few, so it stays per row.
- **UPDATEs and seen marks stay per row** (same probe): a seen mark costs 1–4 ms per 4,000 rows either way, and a changed row's
  guarded UPDATE 86–103 ms per 4,000, but changed rows are few (a first scan has none, a rescan is a journal pass).
  *Changed 2026-12-10 for the stage's new rows (`FAST_FIRST_IMPORT_PLAN.md` row R3):* the flush marks the batch's new files
  and links seen in one statement per set (files by the ids its INSERT returns, links by `id` above the batch's first), and
  the stage is held in memory until the commit, written in multi-row inserts; the marks of known rows and the UPDATEs stay per
  row. A 12.65M first import spent 11.6 s on the new rows' marks (`FAST_FIRST_IMPORT_PLAN.md` Results: M6).
- **The writer says what it means.** A new file or link is a plain INSERT; a changed one is an UPDATE of the known row by its id,
  with the listing's guard (size and mtime as listed, and no write of the app's in progress); no upsert. The known lookup also
  returns whether the row's folder is under the root. `seq` and `changed` take one change number per batch. UPDATE triggers stay
  where many writers change a column (`files_listing_changed`, `files_source_changed`).
- **"Seen by this pass" is a set the pass holds, not a column it writes.** Today's `temp.scan_seen(id INTEGER PRIMARY KEY,
  unpaired)` with its partial index `scan_seen_unpaired` (`crates/catalog/src/roots.rs`) becomes two sets, for one scan at a time:
  `temp.scan_seen_links(id INTEGER PRIMARY KEY)` and the file set, which keeps its name `temp.scan_seen(id INTEGER PRIMARY KEY,
  unpaired)` with its partial index on `id WHERE unpaired = 1` (built 2026-12-03, `ensure_seen`). They are made by the first pass on
  a connection, outside any transaction, and emptied when a walk begins and when its lease ends. The sweep (`mark_missing`) reads
  the link set; the identity pairing reads the file set (a file is seen when any of its links is), so a pass that changes nothing
  writes nothing, and `links` has no `last_scan`.
  - The pairing's fresh rows are the file set's unpaired entries, through its own partial index, joined to `files` with
    `unpaired = 1` checked again (`crates/catalog/src/pair.rs`). `files_unpaired` serves another read, the `unpaired_with_data`
    count over a root.
  - A folder's rows are read before it is listed (the scan plan's Phase F); the MFT read takes its rows from a snapshot it takes
    before it reads the MFT.
  - A journal pass claims what it relists and sub-walks into the same two sets, and sweeps only its own scopes (the bounded-memory
    plan's D38 and step 3.9).
  - The sets are temp tables on disk (`temp_store = FILE`, `crates/catalog/src/schema.rs`), so they cost no RAM per file.

**The column defaults (decided 2026-12-02).** The writer sets `pending`, `seq`, `changed` and `content_gen` on every row it inserts,
so those four lose their defaults on `files`, and `links` has no defaults on the values its writer computes: an INSERT that leaves
one out fails instead of storing a wrong stamp. The catalog's fixtures (`crates/catalog/src/fixture.rs`) and the tests' inserts set
them explicitly.

**Reused:** the catalog's statement style (constants, `concat!` macros) and `rebuild` (`crates/catalog/src/rebuild.rs`);
`Ext::of_name_bytes` (`crates/model/src/media.rs`), `Control` (`crates/jobs/src/control.rs`) and `normalize_path`
(`crates/platform/src/names.rs`).

**5.7 The carry.** The rebuild is a phased, resumable copy into a fresh baseline file (`copy`, `copy_batches`, `index`, `verify`,
`derive`), by table and column through `carry_columns` and `converted`, with Rust steps after the rows (`copy:convert`). Its
conversions:

- `links`: one per old file row, from its `folder_id`, `mid`, `name` and `ext` (and `name_key` where it exists), with the file's
  `size`, `mtime` and `created` as the link's values and its `missing` as the link's (a table-level conversion);
- `volumes`: from the old serials, `guid_path` and `label` empty until the volume's first mount resolution;
- `folders`, `roots`, `root_removals`, `write_parked_roots`, `folder_failures` and `scans`: each stored place located (the carry's
  locator, `crates/catalog/src/rebuild/locate.rs`: the mount table's answer where the old catalog's files agree with it, else the
  volume most of the drive's files were on, so a re-lettered drive keeps its identity; a path neither places is dropped and counted
  in the log). Folders keep their ids (links point at them). The carry then makes the tree whole as section 5.5's writer does: it
  adds the rows each place's chain lacks up to its volume's root, from the located places, sets every `parent_id`, `name` and
  `name_key`, merges the rows that turn out to be one place (One merge), and points `roots`, `root_removals`, `write_parked_roots`,
  `folder_failures` and `scans` at their folder rows (`folder_id`). `directory_id` stays NULL until the next scan of the root, which
  reads the identities;
- `directories`: none carried (the old layout has no directory identity); the next scan of each root reads them;
- `content_gen`: verbatim where the old layout had the column, else 1 for each carried file, its analysis recording the same
  generation, so nothing is re-imported (`crates/catalog/src/rebuild.rs:1898`; the file's default is 1 wherever the column is
  absent).

Each conversion checks the old shape by its columns, so a catalog already in the new layout copies plainly. A new NOT NULL column
is filled by its conversion, never by a default: without one the copy fails and `rebuild()` records `Carried::Nothing` (an empty
catalog, the rows only in `.replaced`; shown with `analysis.rotation` by
`an_earlier_layout_is_moved_aside_and_a_new_catalog_is_made`, `crates/catalog/src/lifecycle.rs`), which the carry test catches.
`CARRIED` gains `links` and `directories` (`carried_is_every_table_of_the_current_schema`, `schema.rs`, enforces it). Derived state
is recomputed, not carried: the `counts` row and `folders.present`, now from links. The carry test builds a catalog of the layout
before the split with a row in each table (a missing file, a folder failure, a scans row, a notice, a root), rebuilds it, and checks
that every row arrives converted, every child row of `files`, `roots` and `folders` is kept, and the derived counters equal a recount.
The layout before the split holds one name per file row, so two links of one file cannot be built there: that case is a link test
(ledger row 1.9a), `a_replacement_candidate_is_a_link_of_a_file_with_two_links` (`crates/catalog/src/pair.rs`). The rebuild runs only when a catalog's schema differs from this build's; existing catalogs, the user's
included, keep their rows through it.

The existing carry test (`crates/catalog/src/rebuild.rs`, `a_layout_without_links_carries_each_file_as_its_one_link`) checks one
link per file from a layout without links, and nothing about folder failures, scans, notices or the tree. The test described above
does not exist.

### 6. Content generation

**A content generation, not mtime, says whether derived data is current.** `stale!` (`crates/catalog/src/sql.rs`; analysis: size,
mtime, `rotation = files.turns`, kind, and the analysis version) and the thumbnail cache's `Source` (`crates/thumbcache/src/types.rs`;
mtime, turns) both trust mtime, so a rewrite that keeps the mtime, which the journal detects, would leave the analysis and the cached
thumbnails current forever.

- **`files.content_gen`** goes up on a change of size or mtime, and on a journal data-change reason that isn't ours (section 7).
- **It joins the by-value comparison; it does not replace it** (reconciled with `docs/plans/CATALOG_SIZE_PLAN.md` D4, which keeps
  staleness by value so the thumbnail cache survives a catalog rebuild on its own evidence). `analysis` records the `content_gen` it
  was made from beside its size, mtime, rotation and kind, and `stale!` compares all five. A carried catalog keeps `content_gen`
  verbatim where its old layout had the column, and starts each file at 1 where it did not (section 5.7); a catalog made again starts
  every file at 1.
- The thumbnail cache's `Source` becomes `(mtime, turns, content_gen)`, an edit of its schema in place at `CACHE_VERSION` 1
  (`crates/model/src/versions.rs`): a cache whose schema differs from this build's starts over.
- Writeback's own writes and `borders_cut` (`crates/catalog/src/borders.rs`) bump it: `borders_cut` through `rewrite_links`
  (`borders.rs:40`, since commit `7a607430`). The metadata-only carry-over in `file_rewritten` (`crates/catalog/src/queue.rs`, its
  metadata branch, which also carries `placeholders`) moves `analysis.content_gen` to the new generation in the same transaction, so
  a rating write keeps its analysis current. `retag` (`crates/thumbcache/src/lib.rs`) moves the thumbnails to the new generation, as
  it moves them between mtimes today.
- The import's check that a file didn't change while it was read (`AnalysisWriter`'s `current`, `crates/catalog/src/writers.rs:731`)
  compares `content_gen`.
- **Built 2026-12-03.** The `links_file_*` triggers step `content_gen` when they change the file's size or mtime, and
  `files_pending_changed`, `analysis_changed`, `files_source_changed` and `file_failures_stale` watch it. `stale!`, `thumb_sources`, the
  thumbs walk's filter, the crop source and the currency check (`IS_CURRENT`, `CURRENT_ROWS`, `Listed`, `WorkItem`) compare it. An app
  write goes through `queue::rewrite_links`, which steps the generation once whether or not the size and mtime changed (a rewrite
  inside the mtime's tick is still new content); `write_done` returns the `Generations` before and after, and writeback's `retag`
  moves the thumbnails by `Made { mtime, content_gen }`. The grid's `Entry` carries it (80 bytes), and so does the image key's version
  (`@mtime.rotation.turns.generation`), so a rewritten picture gets a new URL; the thumbs pass's spill record holds it. A file whose
  mtime changes and changes back is two generations on and is analysed again: size and mtime alone can't say it holds the content
  that was analysed (`a_pair_made_while_its_file_had_another_time_is_there_when_the_time_is_put_back`, `crates/library/tests/pairs.rs`).

### 7. Our own writes: the bracket rule

Writeback's own writes must not show up as external changes, and a real external change must not be hidden by them. The journal
pass applies the rule to each file's records, so it keeps each record's USN and reason, not only the file's latest.

Every in-place write of an original that completes records through one own-write function in the catalog, which takes the bracket
start and the stored size and mtime:

- **Before the first stat of the original:** read the volume's `NextUsn` (`FSCTL_QUERY_USN_JOURNAL`, which works unelevated on the
  root-directory handle): the bracket start.
- **After the copy's stat:** read the file's latest USN on a fresh handle (`FSCTL_READ_FILE_USN_DATA`): `files.own_usn`. Writeback's
  own handle is gone by then: the queued write copies through `copy_into(temp, &file)` and drops the handle before the stat
  (`crates/writeback/src/lib.rs:850–851`), and the crop path's `write_into` (`crates/writeback/src/inplace.rs:51`) takes it by value.
- **Record,** through `file_rewritten` (`crates/catalog/src/queue.rs:506`): `files.own_usn`, the size and mtime written, and
  `files.own_from`, the earliest bracket start not yet consumed by a journal pass (set when empty, cleared by the pass).

**The callers.** Writeback's copy and `finish_copy` call the function through `complete_write` (`crates/writeback/src/lib.rs:860`,
called at `:852` and `:934`) and `write_done` (`crates/catalog/src/queue.rs:328`, which calls `file_rewritten` at `:336` and `:341`).
`pg_crop::cut` (`crates/crop/src/lib.rs:430`) reaches the catalog through `borders_cut` (called at `crates/crop/src/lib.rs:513`),
because `replace` (`crates/writeback/src/inplace.rs:36`, called by `cut_original`, `crates/crop/src/lib.rs:565`, at `:591`) has no
catalog and returns only the new size and mtime. The two callers do not record through one function today: `write_done` calls
`file_rewritten`; `borders_cut` calls `rewrite_links` (`crates/catalog/src/borders.rs:40`). Step 5's "both callers record through the
same function" is therefore a change to make, not a fact. Both callers are tested together in step 5. `finish_copy` keeps its unchecked
copy on purpose, since its original may already be partly the temp's. A write that fails before its record is taken is left to the
journal, which counts its records as external: one extra re-import, and safe.

**The rule.** A journal record for the file is ours only if its USN is at or above `own_from` and at or below `own_usn`, and the
file's size and mtime still equal what the write stored. Otherwise it is an external change and bumps `content_gen`. Without this
test, every rating write would re-import the file.

**Why the USN range is safe.** Measured 2026-11-14 with `UsnFoldProbe.cs` (the unprivileged read, from the root handle; the probe
source is not in the repository): a write made after a position was taken lands in a record at or above that position, for writes
through a handle that is still open (one handle, two writes in one session, then one in a new session: the first write's record sits
below the position, the later ones at or above it). Folding a write into an older record from another handle was not reproduced, and
it cannot hide an external write: the copy's handle denies other writers (`open_for_copy`, W2), so no external write happens while it
is open. A fold before or after that span can only make an external write show up later: with a reader still holding the file open,
the reasons accumulate, and the close record that reports the external write is written when the last handle closes, above
`own_usn`, so it counts as external. Step 5 keeps a cross-handle test as a regression check.

**What the bracket does not cover.** The windows left, none of them a journal issue (line numbers in `crates/writeback/src/lib.rs`,
checked 2026-12-05):

- **W0, from the `NextUsn` read to the first stat at `:686`.** A change in this gap has a USN inside the bracket; if its final size
  and mtime match the stored ones, it is counted as ours, and its thumbnails can carry forward through `retag`. The bracket is read as
  early as the code allows.
- **W1, from the first stat at `:686` to the check (`inplace::open_unchanged`, called through `open_for_copy` at `:793`).** A change
  that restores size and mtime is not seen. For a rating it is copied in and the analysis carry-over keeps it as ours (the metadata
  branch of `file_rewritten`); for a turn the copy overwrites it.
- **W2, while the copy's handle is open (from the open at `:793` to its drop at `:850`, the copy's `sync_all` inside `copy_into`,
  `crates/writeback/src/file.rs:74`, and the temp's sync at `:839` included): closed by the sharing rule.** `open_for_copy`
  (`crates/platform/src/file.rs:166`) opens with `GENERIC_WRITE` and `FILE_SHARE_READ` only, and sharing is checked against the
  handles already open too, so the open fails while any other handle has write access, and no new one opens until the copy's handle
  closes. A turn's copy streams the staged temp made from the bytes read at `:692` (`:745–752`; or, when ExifTool writes the
  orientation, the temp it made in `write_orientation`, `:761`); a rating's copy writes the temp ExifTool made in `write_rating`
  (`:731`); neither can interleave with another program's save. What is left, accepted as a limit: a writer through a memory-mapped
  view whose last handle is already closed, and kernel-mode writers; nothing at user level can detect them, and step 5 puts a comment
  at the copy site naming them.
- **W3, from the copy handle's drop at `:850` to the after-stat at `:851`.** An external write in this gap of a few microseconds is
  included in `after`: the catalog records it as ours and carries the analysis over with our hash, and USN reasons cannot separate it
  from our write.
- **W4, after the stat at `:851`.** A write after the `own_usn` read has a larger USN and is caught. Only a write between the stat and
  the `own_usn` read can be ignored, and only if it restores both size and mtime, like W3.
- **The crop path, from the read to the locked check in `prepare` (`crates/writeback/src/inplace.rs`; an unlocked `unchanged` check,
  then the locked `open_unchanged`).** The pipeline reads the bytes before `cut_original` runs; `cut_original` (its `still_listed`
  check, called at `crates/crop/src/lib.rs:579`) and `prepare` compare the stat with the scan's stored size and mtime, not with a stat
  taken with the read. Between them run `pg_edit`'s crop, `with_tags` (ExifTool), and the temp write and sync. A same-size,
  same-mtime change in that span is cut from the old bytes and overwrites the file: W1's class, with a longer span.

### 8. The runner and live following

**A full read isn't interrupted by unrelated work** (not built, and the stop rule below is not what the code does today). Today a new
request stops the round in progress at its next file, on the lane of its folder (`crates/library/src/runner.rs` module doc, `:6–8`;
`crates/library/src/lane.rs`). A non-resumable read (7.8 min on E:) would restart each time, so requests that only add work queue
behind a running volume read on that lane. Only a removed root, quitting or the user's stop end it.

- The round stop is set in `crates/library/src/coordinator.rs:840` (`route_scans`; its stop comment is at `:853`). The lane's loop is
  `fn run` at `crates/library/src/lane.rs:100`.
- Other events also stop rounds: turned files (`coordinator.rs:463`), a changed volume set (`coordinator.rs:582`), and `wake_all(true)`
  (`crates/library/src/coordinator.rs:374`).
- A sweep that must not restart needs a stop policy that leaves these out, and no checkpoint exists yet. `runner.rs:8–9` says each
  pass is resumable from the catalog; a non-resumable sweep makes that false when it lands.

**Live following (decided 2026-12-02; not built).** It runs in the parent, unelevated, on every machine, so it never prompts and has
one path. The journal is the source of what changed; what wakes the pass is a doorbell per volume a root spans:
`ReadDirectoryChangesW` on each volume's root, watching its subtree (file and folder names, size, last write). The root's doorbell
also reports mount points created or removed beneath it, which is how a new nested volume is found (pairing rule C). No doorbell,
`RegisterDeviceNotification`, debounce or journal pass exists in the code today. `crates/platform/src/live.rs` exists and is not
this doorbell.

- It wakes only for changes under its own volume's root (a nested volume's contents need that volume's doorbell), and it is only a
  doorbell: its records are not read for content; a buffer overflow
  (`ERROR_NOTIFY_ENUM_DIR`) or any notification means "changed". The runner debounces and runs a journal pass from each volume's
  cursor that the root spans, which finds what changed.
- Its handle never pins a volume: it is opened with every share mode and registered for device notifications
  (`CM_Register_Notification` on the handle, decided 2026-12-07), closed on `CM_NOTIFY_ACTION_DEVICEQUERYREMOVE` and opened again
  on `CM_NOTIFY_ACTION_DEVICEQUERYREMOVEFAILED` or the volume's return; ejecting a drive is never refused because of it.

## Measurements

Taken elevated with the step 10 harness (`crates/volume/examples/measure.rs`) on 2026-12-02 unless dated otherwise. C: is a SATA SSD
(the system volume), D: an NVMe SSD (data), E: an Exos HDD (the photo library). F: and G: are SATA HDDs, as `docs/reference/IO.md:133` says; `Get-PhysicalDisk` on 2026-12-05 gives SATA for both, and neither is a
USB disk. The earlier "USB HDDs" in this table was wrong, and the drive-kind figures below are for SATA HDDs.

**Status.** The index rows and the low-IO rows cannot be reproduced from HEAD: they came from harness modes that `measure.rs` says were
removed (`crates/volume/examples/measure.rs`). The harness has `probe`, `records` and `access`. None of these figures is in
`docs/reference/IO.md`, `STORAGE.md`, `PLAN.md` M1 or `crates/README.md`.

|                                           | C:                    | D:                   | E:                                     |
|-------------------------------------------|-----------------------|----------------------|----------------------------------------|
| MFT records (valid data)                  | 5,782,272 (5.9 GB)    | 17,652,224 (18.1 GB) | 98,196,736 (100.5 GB)                  |
| MFT runs                                  | 35                    |                      | 482                                    |
| record sweep, 2 in flight                 | 13.4 s (441 MB/s)     | 27.5 s (658 MB/s)    | 7.8 min (214 MB/s)                     |
| directories                               | 827,945               | 225,391              | 587,166 (0.6% of the records)          |
| directories with a reparse entry          | 31,568                | 0                    | 2                                      |
| distinct descriptors in `$SDS`            | 8,948 (7.25 MB)       | 93 (0.28 MB)         | 42 (0.27 MB)                           |
| … used by directories                     | 1,622                 | 18                   | 12                                     |
| directories denied to the unelevated user | 8,708                 | 15                   | 10                                     |
| directory index in use (not read)         | 2.31 GB, 292,682 runs | 0.51 GB, 63,696 runs | 35.73 GB, 935,822 runs                 |
| reading that index                        | 11.7 s                | 6.3 s                | 29.1 min (896,131 reads, 32 in flight) |

- **Reads in flight.** On E:, 1 and 2 run the record sweep at the same speed (238 and 233 MB/s on its first 8.2 GB); on C:, 2 gained
  12% (338 → 379 MB/s).
- **Drive kinds** (`measure probe`: 1 GiB from the MFT's start in 4 MiB reads, and the median of random 4 KiB reads): C: 431 MB/s and
  0.13 ms; D: 1,246 MB/s and 0.18 ms; E: 276 MB/s, 5.3 ms within 1 GiB and 12 ms across the disk; F: and G: about 100 MB/s and 7–8 ms.
  (The cost rule's 13–30 ms figure for E: is a different number and is not reproduced here; Open.)
- **Records:** 0 torn on any volume. The first 2M records of E: (2026-11-01) held 3.3% directories, 128 attribute lists and 63 extension
  records; over the whole MFT directories are 0.6%. An unbuffered read of E:'s MFT ran at 116 MB/s then, with one 4 MiB read at a time on
  its first 2 GB.
- **The access check:** 1.3–4.2 µs a descriptor (`AccessChecker`), 13 ms for all of C:'s.
- **The directory index** is about 370 bytes a file on E: (an entry per link, plus a DOS entry for a long name, in B-tree blocks kept
  part full); reading it is bound by its reads, not its bytes.
- **The low IO priority hint** (`SetFileInformationByHandle(FileIoPriorityHintInfo, low)`; its buffer must be 8-byte aligned or the call
  fails with `ERROR_NOACCESS`): Windows issues a handle's low-priority reads one at a time. On the same slice of E:'s index runs, 1, 2 and
  32 reads in flight at low priority each took 143–148 s; at normal priority 2 took 108 s, 8 took 72 s, 32 took 55 s; C:'s whole index took
  31 s low against 11.7 s normal. Large sequential reads were not affected (C:'s record sweep 441 MB/s low, 357–451 MB/s normal).

## Probe evidence

These scratch-VHDX runs are the evidence behind the 2026-12-07 decisions: pairing rule C, the eject test, and the withdrawal of the privileged read. The probe scripts and logs are in the session scratchpad, which is not durable, so the results are recorded here. The runs were `rdcw_mount_20261207_092818`, `nested_check_20261207_102523` and `multi_check_20261207_104531`.

- **Unprivileged reads.** After `fsutil usn deletejournal /D`, the unprivileged query and read return 1179 (`ERROR_JOURNAL_NOT_ACTIVE`), unelevated and elevated, with access 0 and with `FILE_READ_ATTRIBUTES`. The journal ID changes when the journal is recreated. On a live but empty journal the read returns the next USN and no records. A new NTFS volume has no journal: `fsutil usn createjournal m=16777216 a=4194304` reported success, but the query then gave a maximum size of 1 MiB and an allocation delta of 256 KiB (not investigated). The volume device handle (`\\.\H:`) returns error 1 for every USN call.
- **Journal off under a mount point.** A journal-off volume nested under a volume with a journal returns 1179 through a handle at the mount point, and the journal-on volume's query succeeds.
- **Names.** No record on the unprivileged path carries a file name: each record is 64 bytes and the name length is 0 (row 2.2). Thousands of records in three access masks (access 0, `FILE_LIST_DIRECTORY`, `GENERIC_READ`) show the same.
- **Completeness.** With a file denied to the caller, the read returned three create-time records (CREATE, EXTEND|CREATE, EXTEND|CREATE|CLOSE) and two SECURITY records for it. For a file inside a folder the caller could not list, with the folder and the file both denied, it returned three create-time records and four SECURITY records. Reading the file and listing the folder failed at the time of the read. The ACLs were restored and the scratch folders removed.
- **Privileged read.** Without privileges enabled, `FSCTL_READ_USN_JOURNAL` returned error 5 in the elevated process, for access 0, `FILE_READ_ATTRIBUTES` and `GENERIC_READ` alike. After `SeBackupPrivilege` and `SeManageVolumePrivilege` were enabled (each returned success), it succeeded for access 0 and for `GENERIC_READ`, returning 7 records, all with file names. Neither privilege was tested alone. The read is withdrawn: the unprivileged read was complete for the files the deny tests covered, and a path that exists only when elevated would make the launch context change results. Its one gain, names, would replace one OpenFileById per changed file; revisit only if a measurement shows OpenFileById is a bottleneck.
- **Nested volumes.** A file written inside a nested volume was not reported by `ReadDirectoryChangesW` on the root above it. The same watch reported the host writes made in that run, and mount creation and removal were each reported as `modified` on the mount folder. With a journal on the nested volume, the unprivileged query and read work through a handle at the mount point; a file written there gave five records (a CREATE first, a CLOSE last), matched by file reference. `ReadDirectoryChangesW` on the nested volume's own root reported that file as added, then modified twice. The host journal over the same interval had 114 records, three of them control records on C:, and none with the nested file's reference.
- **Mounts and device notifications.** `GetVolumeNameForVolumeMountPoint` returns the nested volume for its mount folder, and `GetVolumePathNamesForVolumeName` lists each volume's folder mounts. Assigning and then removing a drive letter on the hosting volume fired its device-handle listener, with NAME_CHANGE and PHYSICAL_CONFIGURATION_CHANGE on each change. Mounting the nested volume under the hosting volume fired nothing on the hosting volume's listener, and one NAME_CHANGE on the nested volume's listener; `ReadDirectoryChangesW` on the hosting root reported `mnt` added and then modified. Removing a folder mount fired NAME_CHANGE on the mounted volume, and `ReadDirectoryChangesW` reported `mnt` modified.
- **Eject and forced removal.** An earlier run: `CM_Request_Device_EjectW` on a scratch VHDX returned `CR_REMOVE_VETOED` with `PNP_VetoIllegalDeviceRequest` (8), in both variants (handles open; handles closed after registration). No QUERYREMOVE or later action reached the instance, volume or disk registration, and the disk stayed present. Dismounting the scratch disk was not refused: both volumes' device-handle listeners received LOCK, DISMOUNT, UNLOCK and REMOVECOMPLETE. The hosting volume also received LOCK_FAILED while the watch's handle on its root was open; which handle caused it was not isolated. The interface class received REMOVAL for each volume. No QUERYREMOVE, QUERYREMOVEFAILED or REMOVEPENDING arrived.
- **Cleanup.** Every scratch VHDX was dismounted and removed, and no mount was left behind.

## Rejected alternatives

Each was weighed and not taken; the reason is why it should not come back without new evidence.

- **Reading the directory index for the values** (an LCN-sorted sweep of every in-use index block): 29.1 min more on E: to copy values
  that differ from the records' only where the copy is stale (Values from the file records).
- **Reading through gaps between index runs:** on E: the same runs took 147 s without and 149 s with read-through up to 1.47 MB, since a
  short forward skip on a disk costs the rotation reading would.
- **The low IO priority hint:** it serializes a handle's reads (Measurements), and the read it would slow is one the user started and
  waits for.
- **The MFT read only for a volume root:** a root covering 99% of a volume (E:'s library folder) would be walked for hours. **A size
  threshold without a probe:** a first scan has no folder count to judge by.
- **Opening each directory as the user for the access check:** each open makes NTFS read the directory's record through its cache, which
  the unbuffered read left empty: a random read per directory, 587,166 on E:.
- **Live values by `OpenFileById` for the walk or a journal pass:** a random read per file, and the walk would differ from the journal
  pass, which relists through the walk.
- **The journal pass of this plan's 2026-11-14 design** (a per-volume `volumes.next_usn`, each changed file resolved by `OpenFileById`,
  journal reads in the helper, the `ReadJournal` and `Follow` requests): the bounded-memory plan's step 3.9 is the one journal pass, run
  by the parent unprivileged on every machine, so there is one path to test. Its `OpenFileById` measurements are not in the repository
  (the bounded-memory plan's step 1.6 is cited for them; that plan's text was not re-checked here).
- **A journal wait (`BytesToWaitFor`) for live following:** it wakes on every change to the volume (on a busy C:, every temp file and log
  write), and a wait on the undocumented unprivileged read is not verified to work.
- **Deferring files whose folder is not yet known** (up to 512 MiB, overflowing chunks read again): the sort after the sweep needs no
  deferral and reads nothing twice.
- **The `mft` and `ntfs` crates as the parser:** `mft` (0.9.1 when weighed; 0.10 in the repository today, `Cargo.toml`) gives each entry
  its own `Vec<u8>`, an allocation per record (it stays as the test oracle); `ntfs` reads every record through `Read + Seek`.
- **Folding `pg-scan` into `pg-library`:** the passes are their own crates, and the fold would make a dev-edge cycle (`pg-thumbs`' tests
  dev-depend on the scan while `pg-library` depends on `pg-thumbs`), which `tools/boundaries.py` rule 2 refuses.
- **An atomic replace (`ReplaceFile`) for writeback:** it gives the original path the replacement's file index, and a hard link keeps the
  old content (measured 2026-11-14, `ReplaceIdProbe.cs`; the probe source is not in the repository), which breaks the identity the catalog
  keys on (`crates/writeback/src/inplace.rs:1–3`).
- **Dropping the INSERT triggers to speed inserts:** the INSERT triggers' share of a per-row upsert is 308–329 ms with them and 252–266 ms
  without (`stmt_journal_probe`, 2026-12-02; "about 20%" in an earlier draft was this arithmetic, not a recorded figure); the per-row
  statement is the cost, which set-based inserts remove (section 5.6).
- **Evaluating each ancestor's traverse right:** it would serve only a token without SeChangeNotifyPrivilege, which every account holds by
  default; such a token takes the walk.
- **Timing cold and warm walks:** earlier cold-cache runs gave no meaningful data (user decision, 2026-12-02); the probe walk decides
  without knowing the cache's state.

## Steps

Each numbered step is committed on its own; step 1 is four commits (links; `content_gen`; relative paths and offline; folder tree).
Before step 1, the files it touches (`crates/catalog/src/`, `crates/catalog/src/browse/`, `crates/crop`, `crates/writeback`) have no
other edit in progress. The schema is in `baseline.sql`; `schema.rs` holds the settings, `bring_to` and `register`. Recount this plan's
line citations in `writers.rs`, `roots.rs`, `pair.rs`, `queue.rs` and `baseline.sql` at the start of step 1.

### Build order

The table gives the order the steps are built in, and the steps are numbered in that order. `Needs` lists the steps that must land first.

| Build step | Name | Status (2026-12-07) | Needs |
|---|---|---|---|
| 1 | Catalog model | Partly built | none |
| 2 | USN platform (bounded §1.6) | Not built | none |
| 3 | Walker records links and folders; the entry filter | Partly built | 1, 2 |
| 4 | Journal pass (bounded §3.9) | Not built | 2, 3 |
| 5 | Own-write bracket | Partly built (5.1) | 1, 2; its tests need 4 |
| 6 | Parser (`crates/volume`) | Built | none |
| 7 | MFT reader | Partly built | 1, 2, 3, 6 |
| 8 | Helper, source, flags | Not built | 2, 4, 7; O1 |
| 9 | Live following | Not built | 4, 8 |
| 10 | Measure | Partly done | 3, 4, 7, 8; row 10.8 withdrawn |

Steps 2 and 4 are the bounded-memory plan's USN platform (§1.6) and journal pass (§3.9). Their headings below point there, so every number from 1 to 10 has a heading.

What the decisions of 2026-12-07 change in each build step:

- **Build step 1:** all journal schema lands here, before any cursor or writer (ledger 1.14–1.16).
- **Build step 2:** the USN platform. The walker needs only its `query`; the journal pass needs `first_call` and `probe_entry`. The peak record is step 10.
- **Build step 3:** the walk's changes (ledger 3.12): seed promotion, `folder_journal` writes, the frontier and the resume guards, `Walked` with `clean` and `volumes`, and no sorter.
- **Build step 4:** the journal pass (bounded §3.9): cursor checks, the window, replay, and resume under the guards. Where a file needs one representative link, identity order decides it, not the minimum walk key.
- **Build step 6** comes before the reader because only the reader depends on the parser.
- **Build step 7** seeds the cursor from the MFT read (row 7.6). Until then the pass seeds from walks.
- **Build step 8** routes the journal branch of the source choice to step 4 and needs O1 reconciled before row 8.4.
- **Build step 9:** the doorbell and the eject test (pairing rule C; the eject test below).
- **Build step 10** runs after steps 7 and 8.

### Step 1. Catalog model: partly built (needs nothing)

**Files:** `crates/catalog/src/` (`baseline.sql`: `links` with its indexes and the per-name triggers moved from `files`,
`volumes.guid_path` and `label`, the folder and root columns, `files_unpaired` re-keyed, the column defaults; `rebuild.rs`: the carry's
conversions in `carry_columns`/`converted`, `CARRIED`, the `derive` phase; `writers.rs` `ScanWriter`; `roots.rs` `mark_missing`, roots
by volume; `removal.rs`; `subtree.rs`; `pair.rs` (tiers 1 and 3 on links); `queue.rs` `file_rewritten`; `sql.rs` `stale!`; `open.rs`;
`lookup.rs` `file_by_location`; `dups.rs`; `borders.rs`; `work.rs`; the new `move_folder`; the folder tree, `directories` and the one merge,
which `lifecycle.rs` and `upgrade.rs` use for their re-keys; `rebuild.rs`'s `verify` checking the tree), `crates/catalog/src/browse/`,
`crates/platform/src/` (the mount table, `mounts.rs`, built; the file-backed virtual disk resolved to its host in `drive`),
`crates/thumbcache/src/` (`types.rs` `Source`; `lib.rs` `retag`), `crates/model/src/` (the location type; `tree.rs`, the drive marks;
`rules.rs`, `merge`, `join_merged`, `is_under`), `crates/writeback/src/lib.rs` (links and paths), `crates/scan/src/` (the walk's root and
folders as locations, the refusal of a volume with no stable identity, each directory's identity read as the walk enters it, the move
rule), `crates/crop/src/lib.rs` (the drive's part by label or serial), `crates/library/src/` (`coordinator.rs`, `passes.rs`, `lanes.rs`,
`folders.rs`: roots as locations, a picked folder located at add), the typed-folder locate in the CLI's successors (`crates/cli` no longer
exists; its role is `crates/driver` and `crates/client`), `crates/desktop-library/src/library.rs`, `crates/desktop-gallery/src/gallery.rs`,
`crates/desktop-search/src/providers.rs`, and `crates/app/src/` (roots as locations; full paths made where a file is opened), the offline
mark in the grid and viewer (built by `docs/plans/VOLUME_OFFLINE_PLAN.md` step 11).

**Work:**

- the `files`/`links` split with every reader moved to it, the per-link values and the file's by the greatest (mtime, size) rule, a
  link's `missing` and the pairing on links;
- `ScanWriter` writing files and links with set-based inserts; `stmt_journal_probe` gains the new layout's variants;
- `content_gen` in `files`, `analysis` and the thumbnail cache;
- volume-relative paths, roots by volume, mounts resolved at run time and on device changes, offline volumes, `volumes.guid_path` and
  `label`, and the file-backed virtual disk on its host's disk;
- folders as one tree per volume from its root (`parent_id` + `name` + `name_key`, derived `path`/`path_key`, the `CHECK` on the root),
  each a place of a `directories` identity (`UNIQUE(volume, file_ref)`), with rows for the folders that hold media, the folders the walk
  failed on, and every folder above them (the tree whole, carried catalogs included); `roots`, `root_removals`, `write_parked_roots`,
  `folder_failures` and `scans` naming their folder rows; the leaf-first deletes; one merge for re-keys and moves; and the walk's move
  rule with `move_folder`.

**Build-step changes (build step 1, decided 2026-12-07).** Identity order: the representative link is computed at read and nothing is stored; the total order is the merged folder key, the name key, the exact name bytes, the volume, then `file_ref` (`CATALOG_SIZE_PLAN.md`, Order). The link order is also written inline in several places, and each needs the same change: `file_link!` (14 call sites, macro at `sql.rs:171`), `baseline.sql:532` (`thumb_sources`), `pair.rs:1000–1001` (TAKE_PLACE), `pair.rs:1386`, `writers.rs:424` (`places_of`), `grid.rs:278`. `writers.rs:315` orders by `missing` only, and `lookup.rs:178` (`file_by_location`) gives the lowest id on ties. Line numbers in this paragraph were recorded on 2026-12-07 and not re-checked. Journal schema lands here, before any cursor or writer: `folder_journal` without `counted` and `wkey` (the census is derived from rows), `usn_roots` with one row per root and volume and no census, the frontier table and the scan-keyed seen tables, and the `scans` journal columns (row 1.16).

**Tests:** catalog unit tests (links, a link's `missing`, missing files, pairing tiers 1 and 3 on a missing file's links, `move_folder`, a
directory listed at two places and moved at one of them, a move whose old place is offline or leased, a re-key merge of two folders with
children of one name, a library folder added around earlier ones, a removal that leaves the rows above it only where another place needs
them, the carry test with the tree whole); the existing suites; the app's grid and folder tree by screenshot (`run` skill); the
detach/reattach offline test (Testing); the VHD placement test (a file-backed virtual disk's root is placed on its host's drive; a VHD on
an opaque host is refused); and the shared drive bit for anchors 64 and later (`tree.rs`'s `bit()` with 65 anchors).

**Status:** partly built; the state of each item is in ledger rows 1.1–1.17.

### Step 2. USN platform: in the bounded-memory plan (§1.6)

The USN platform (`usn.rs`, `token.rs`, `Journal`) is specified in `docs/plans/BOUNDED_MEMORY_PLAN.md` §1.6 and is not built. Its rows in the ledger are 2.1 to 2.3, under step 2.

### Step 3. Walker records links and folders; the entry filter: partly built

**Files:** `crates/scan/src/` (`filter.rs`: the entry filter out of `walk.rs`, with the reparse and cloud rules; `walk.rs`;
`listing.rs` and `fake.rs`: the tag on an entry), `crates/platform/src/dir.rs` (the registered sync roots, and `sync_folder`'s union with
them), `crates/library/src/folders.rs` (the sync-root refusal at add).

**Work:** the walker records links and a folder row for every directory (section 5.5), keeps the listing's values, adds the unknown
list to its report, refuses duplicate serials, and follows links whose target passes the root checks (`docs/plans/MOUNT_POINTS_PLAN.md`
work package 8). `pg-scan` stays its own crate (decided 2026-12-02): it keeps the walk, the filter, the refusals, the MFT read's consumer
(step 7) and the synthetic bench tree; `pg-library` keeps the scheduling (volume grouping, the source choice, uninterrupted reads, the
helper's lifetime).

**Build-step changes (build step 3, decided 2026-12-07).** Seed promotion (rows 3.13, 3.15 and 3.16) and `folder_journal` writes (row 3.14); the frontier and the resume guards (bounded §3.2 and §3.9); `Walked` with `clean` and `volumes`, the walk side of pairing rule C; and the sorted sink and the walk keys removed, since nothing in production calls the sorted sink (`crates/scan/src/order.rs:113–135`; no sorter). The walk takes no winner link (bounded §3.9).

**Tests:** the existing `crates/scan/src/tests.rs` and `crates/library/tests/*.rs`, plus hard-link, reparse and unreadable-folder cases (a
folder with a deny-list ACL); the cloud, symlink and junction tags on a fake listing (`fake.rs`'s `TreeEntry` has only `reparse: bool`
today; beside `a_reparse_file_keeps_its_row_and_gets_no_content`); the sync-root refusal and walk skip with a fake sync-root list (behind a
trait, as `sync_folder` takes its environment today); a folder of plain files under an unregistered sync client's path is scanned;
`sync_folder`'s union with a fake environment and list (the pattern of `a_folder_under_a_sync_root_is_named_by_its_client`,
`crates/platform/src/dir.rs`); a file with a row that turns into a cloud file (same file ID, the cloud tag) is marked missing by the next
full pass with its rating kept and is present again when the tag goes, and the same for a folder; duplicate serials on two fake volumes;
the value-truth walker test (after editing a file through its second link, the walker records the first link's listed, stale values); the second path of a file is a link row (built, row 3.6); the
dedup keep rule (tag `0x80000013` on a fake listing: a new deduplicated photo is added as a plain file); and a real-placeholder check on
this machine's Dropbox folder (ignored, not in CI).

**Status:** partly built; ledger rows 3.1–3.16. On Windows `Lister::device()` is `None`, so the duplicate-serial check in the walk does not run there (section 1).

### Step 4. Journal pass: in the bounded-memory plan (§3.9)

The journal pass is specified in `docs/plans/BOUNDED_MEMORY_PLAN.md` §3.9 and is not built. Its rows in the ledger are under step 4.

### Step 5. Own-write bracket: partly built, blocked in part (needs build steps 1 and 2; its tests need build step 4)

**Files:** `crates/catalog/src/baseline.sql` (`files.own_usn` and `own_from`, an edit in place), `crates/catalog/src/queue.rs`
(`file_rewritten` records them), `crates/catalog/src/borders.rs` (`borders_cut` records them), `crates/writeback/src/lib.rs` and
`crates/writeback/src/inplace.rs` (the bracket start and the `own_usn` read, through `pg_platform::usn`), `crates/crop/src/lib.rs` (the
`borders_cut` call), and the W2 comment at the copy site. The pass's side of the rule is applied in bounded §3.9's pass (build step 4), which reads these
columns.

**Tests:** a rating written by the app is not pending again; a rating written while an external change sits inside the bracket is caught
when the change moves size or mtime; both callers record through the same function (a change: see section 7); the sharing test (a program
holding the original open for writing makes the copy's open fail, and one that tries to open it during the copy is refused); the
cross-handle regression test (an external write while a reader holds the file open is reported by its close record, above `own_usn`); the
content change without mtime (a rewrite at the same size that restores the mtime makes the thumbnails again), with bounded §3.9's pass (build step 4).

**Status:** partly built. Ledger row 5.1, the copy's sharing rule (W2), is built (`crates/platform/src/file.rs`, `open_for_copy`). Ledger rows 5.2 and 5.3 wait: 5.2 for build steps 1 and 2, and the tests for the journal pass (bounded §3.9, build step 4).

### Step 6. `crates/volume`: the parser: built (2026-12-02, `7eb43691`)

**Files:** `crates/volume/src/` (`#![forbid(unsafe_code)]`): `boot.rs` (the boot sector's geometry), `fixup.rs`, `record.rs` (the header,
the attributes, `$FILE_NAME`, the security ID, the reparse tag, the attribute list), `runs.rs`, `sds.rs` (`$SDS` blocks), and `mft.rs` (the
MFT, a record and a file's non-resident attribute read at random through a `Device` trait, following attribute lists: record 0's and
`$Secure`'s). `pg_platform::mft` was started for it: `VolumeReader`, `AlignedBuf`, `flush`, and `AccessChecker` (with a bounds check of
the descriptor before the Windows calls, which trust its offsets). `pg_platform::dir::Entry` gained `attributes` and `reparse_tag`. Fuzz
target `volume_record`.

**Tests:** records, run lists, boot sectors and `$SDS` blocks from a builder with fixups (`src/synth.rs`), an MFT image whose runs continue
in an extension record, a mutation test (`crates/volume/src/mutation.rs`), and the oracle: `mft` 0.10 (without its `mft_dump` features)
parses the captured records (`tests/captures/`: directory records read raw from C: and E:, with the bytes past what each uses zeroed) the
same way: header, attributes, forms, sizes, runs, `$FILE_NAME` values. `cargo deny check licenses bans sources` passes with it.

**Status:** built (build step 6); ledger rows 6.1–6.4.

### Step 7. The MFT reader, in-process when elevated: partly built (needs build steps 1, 2, 3 and 6)

**Work:** the record sweep, the rows and their join, cut to the requested roots and sent root by root, the parent's access check and live
listings, and U0 as each covered (root, volume) cursor (section 2; pairing rule C).

**Files:** `crates/volume/src/mft.rs` (the sweep over the `Device` trait: the tree, the link and value rows, the extension records,
`$Secure:$SDS`; the join and the order through `pg-spill`), `tools/crate-layers.txt` (`volume: model platform spill`),
`crates/platform/src/mft.rs` (the volume geometry; `Win32_System_Ioctl` is already in the workspace's `windows-sys` features),
`crates/scan/src/` (the consumer: the filter, the access check cached per security ID, the live listings, the writes through
`ScanWriter`, the `VolumeRead` phases), `crates/model/src/progress.rs` (`PassPhase::VolumeRead`). The flags arrive in step 8, so the
differential test drives the reader through a test entry point. `FSCTL_GET_NTFS_VOLUME_DATA` is read from the root directory's handle (section 2, Geometry).

**Tests:** a parent loop goes to the unknown list (a tree unit test); the flush-consistency test (a file created, and one resized, just
before the read); the bounded-memory test (with a spill threshold of a few KiB, the tree and the rows spill and give the same catalog); the
record values (a file whose unnamed `$DATA` is in an extension record, a file whose names are split across its base and an extension
record, a file with links in two folders sent once per link with the record's values, a file edited through its second link recorded with
its record's values where the walk records the stale copy, and a later relist recording the copy once: J-g); a WOF file recorded as a plain
file with its logical length (its directory listed live); the access tests (a folder denied by its ACL, one by an inherited entry, and one
with a higher integrity label are each recorded as failed, their subtrees absent and nothing under them marked missing, exactly as the walk
records them; each security ID checked once); the unreadable-record tests (a directory record made unreadable in the image leaves its
subtree as last recorded; a file record made unreadable keeps its row); the token test (a token without SeChangeNotifyPrivilege takes the
walk); the progress test, in `pg-scan`; the roots tests (a read for a folder below the volume root sends its subtree and nothing else; two
roots on one volume come root by root, each its own scan with its own sweep and U0 as its cursor); and captures of file records (a
fixture's files, a hard link, a sparse file, a WOF file, a file whose `$DATA` is in an extension record, and a file being written, each read
raw after the flush) whose swept values equal the live file's (`GetFileInformationByHandleEx` on the file opened by ID). The differential
test runs on the test VHD, then on the real drives.

**Status:** partly built (build step 7). The primitives are built (`VolumeReader`, `AlignedBuf`, `flush`, `AccessChecker`, `crates/platform/src/mft/`), and ledger 7.4 is validated: `FSCTL_GET_NTFS_VOLUME_DATA` answers unelevated on the root directory's handle (section 2). Ledger 7.1, 7.2 and 7.5 are not built, and 7.3's flush is not wired. The only record sweep is the measurement harness (`records` mode). Row 7.6, the U0 seed, lands with this step; until then the pass seeds from walks.

### Step 8. `pg-volume.exe`, the pipe and the source choice: not built (needs build steps 2, 4 and 7; O1)

**Files:** `crates/platform/src/mft.rs` (the `ShellExecuteExW` launch, the pipe server and client, the DACL, the PID checks),
`crates/library/src/helper.rs` (the helper's lifetime per session, the requests, handing `FullRead`'s stream to the scan and
`ResizeJournal` to the app), `crates/volume/build.rs` (the `/DEPENDENTLOADFLAG` link arg), `crates/volume/src/protocol.rs`,
`crates/volume/src/bin/pg-volume.rs`, `crates/platform/Cargo.toml` (the run-time loader behind an optional feature that every crate but
`pg-volume` enables), `crates/library/src/` (`coordinator.rs`, `lanes.rs`, `lane.rs`, `runner.rs`: volume grouping on the drive's lane, the
cost rule and the probe walk, uninterrupted reads), `crates/driver` (`--full`, `--walk`), and the workspace `Cargo.toml`.

**Cargo features (decided 2026-12-05):** the launch, the pipe and the DACL use `windows-sys`, the binding crate `pg_platform::mft`
already imports (its Windows module uses no other), so the module has one binding crate. Checked in the locked `windows-sys` 0.61.2:
`ShellExecuteExW` is in `Win32::UI::Shell`, `CreateNamedPipeW` in `Win32::System::Pipes`, and the security calls in
`Win32::Security::Authorization`. This step adds `Win32_UI_Shell`, `Win32_System_Pipes` and `Win32_Security_Authorization` to
`windows-sys` (`Cargo.toml:71`); `Win32_System_Ioctl` is already there (step 7). `windows` (`Cargo.toml:70`) stays for the WinRT
sync-root call. `VOLUME_OFFLINE_PLAN.md` step 7 added three more features on the same line: `Win32_Devices_DeviceAndDriverInstallation`, `Win32_Devices_Properties` and `Win32_System_Power`.

**Build-step changes (build step 8, decided 2026-12-07).** The journal branch of the source choice routes to build step 4, the pass. The resize request is `ResizeJournal` (row 8.6; the overrun offer that uses it is row 4.3). O1, the cost-rule figures, must be reconciled before row 8.4.

**Tests:** the pipe protocol with a fake client in-process (first-instance refusal, DACL, PID check, request frames); the built exe's
imports (no DLL outside System32, no `LoadLibrary*` or `LdrLoadDll`); the source choice with a fake clock and fake costs (a known root far
past break-even takes the read with no probe; a probe walk that completes within its budget is the scan; one that overruns is stopped,
keeps its rows, sweeps nothing, and the read scans the root; two roots on one volume share one read; `--full` and `--walk` force their
source for any root); an added root queued behind a running full read, which it does not interrupt; a removed root stops it; changing the
thumbnail height during a full read does not restart it; `ResizeJournal` resizes a test VHD's journal and keeps its ID.

**Status:** not built; ledger rows 8.1–8.7. `pg-platform`'s `libloading` dependency is unconditional (`crates/platform/Cargo.toml`).

### Step 9. Live following: not built (needs build steps 4 and 8)

**Files:** `crates/platform/src/` (the doorbell: `ReadDirectoryChangesW` on a root, overlapped and cancellable, and the device
notifications on its handle), `crates/library/src/` (one doorbell per volume a root spans, the debounce, the journal pass it starts).

**Tests:** a change under a root while following gives one debounced journal pass; a change inside a nested mount gives one pass that reads that volume's journal (pairing rule C); a change outside every root gives none; a burst that
overflows the doorbell's buffer gives one pass that finds every change; the guard is tested through a double that feeds the sequences of the eject test (QUERYREMOVE then QUERYREMOVEFAILED; QUERYREMOVE, REMOVEPENDING, REMOVECOMPLETE; LOCK, DISMOUNT, UNLOCK, REMOVECOMPLETE with no query) and checks the state after each. One real USB safe-eject capture is checked against the double. Following resumes when the volume is attached again.

**Status:** the doorbell, its debounce and the journal-pass runner are not built (ledger 9.1, 9.3). The device-notification source is built by `VOLUME_OFFLINE_PLAN.md` step 7 (ledger 9.2). The guard the doorbell needs is not built; it gains `RemovePending` (`VOLUME_OFFLINE_PLAN.md` lists QueryRemove, RemoveFailed and RemoveComplete). The tests are ledger 9.4; the USB capture is 9.5.

**The eject test.** A scratch VHDX's eject is vetoed before any query, so it cannot assert the removal sequence there, and the veto's cause is not isolated. The test is a double through the guard, plus one real USB safe-eject capture checked against it (ledger 9.4 and 9.5). The probe results are in Probe evidence.

### Step 10. Measure: partly done (needs build steps 3, 4, 7 and 8; row 10.8 withdrawn)

**Work:** the whole MFT read on E: as built (the sweep, the join and the sends) against the 7.8 min of the sweep alone; the helper's peak
memory (its `peak_private_bytes`, recorded and not capped, and flat as the volume grows: the same synthetic image at 1× and 10×
gives peaks that agree within the bounded-memory plan's RAM assertion, Δ ≤ max(4 MiB, 5%), which has no absolute ceiling and records the measured peak beside the estimate (its §2 and its assertion classes, Phase 8); the live listings' time on C:; the progress phases' shares against their times; and the cost rule's numbers (the walk's cold cost
per folder on each drive kind against the 2–3 random reads assumed, and whether a tenth of M is the right probe budget: a first scan of
E:'s library folder and of a small folder on E:). The journal pass's cost is the bounded-memory plan's to measure (its Phase 8). Results go
to `docs/reference/IO.md`, `docs/reference/STORAGE.md`, PLAN M1 (`docs/plans/PLAN.md`) and `crates/README.md`. `docs/reference/STORAGE.md`
gains the Z: result as a note beside its FAT row (nonzero file IDs on Google Drive's FAT32 drive), and its FAT row's claim that file IDs are
unstable is marked as not measured.

**Status:** partly done; ledger rows 10.1–10.8. The index and low-IO rows cannot be reproduced from HEAD (see Measurements). The results are not in `IO.md`, `STORAGE.md`, PLAN M1 or `crates/README.md`, and the Z: note and the FAT-row change are not made. The final check (after steps 7 and 8) has not run.

## Testing

- **Test VHD** (elevated, made by the test with `diskpart`, detached at the end), on the production path, since a file-backed virtual disk
  is placed on its host's disk (section 1); the scratch folder that holds it must be on a physical disk. It holds paths over 260 characters
  and non-BMP names; hard links across folders (enough for an `$ATTRIBUTE_LIST`); a fragmented file whose `$DATA` spills into extension
  records; junctions, symlinks and a mount point (followed, the MFT read handing their subtrees to the walk), and one whose target is refused
  (skipped as `LinkRefused`); WOF (made with `FSCTL_SET_EXTERNAL_BACKING`) and sparse files (kept); a file being written; a file created and
  closed just before the read. This needs the host-disk resolution, which step 1 built (row 1.11), so the test VHD is placed on its host's disk as production does; the MFT read it exercises (step 7) is not built, so the test cannot run yet.
- **Elevated tests** are `#[ignore = "elevated shell and a test VHD"]` and named `elevated_*`. Steps 6–7's are in `pg-volume`, but for step
  7's consumer, access, token and progress tests, in `pg-scan`; steps 5 and 8's are in `pg-library`, and so are step 1's offline and VHD placement
  tests. Run them from an elevated shell with `cargo test -p pg-volume -- --ignored elevated_`, and the same for `pg-scan` and `pg-library`.
  `cargo test --workspace` runs unelevated and does not include them.
- **Differential:** on the VHD and on D:, E:, F: and G: (scratch catalogs, `PG_CATALOG_DIR`), `--walk` and `--full` agree exactly on files,
  links, folders, failed folders and skipped subtrees. On sizes, mtimes and creation times they agree but where a listing's copy is stale
  (J-g): there the walk equals an unelevated listing of the folder, and the MFT read the file's own values
  (`GetFileInformationByHandleEx` on the file opened by ID). Any other mismatch is a bug in one of them. The comparison is by identity (file references), not by row id, and needs build steps 3 and 8.
- **Volumes:** detach the test VHD → its files show offline, not missing; reattach it under another letter → the same rows, ratings and
  analysis, with no rescan and nothing marked moved (step 1).
- **Unknowns:** a folder the walker can't list (deny ACL) and an MFT record corrupted in a VHD image read offline: their files stay present,
  and the scan reports the error.
- **Dedup** is not testable here if `Enable-DedupVolume` is absent on this edition (not re-checked in the 2026-12-05 review); the keep rule for
  tag `0x80000013` is a unit test with a fake tag (step 3).
- **Journal-off and protocol probes** (decided 2026-12-07): row 4.10 (the 1179 path, through the root-directory handle and a mount-point handle) and a protocol probe run on a scratch VHDX, both in an elevated child process. Row 10.8 is withdrawn.
- **Existing suites:** `cargo test --workspace` and `just lint`.
- **Builds:** `crates/scan/src/`, `crates/catalog/src/` and `crates/library/src/` are edited by other work; each build phase runs only when
  no other edit is in progress.
