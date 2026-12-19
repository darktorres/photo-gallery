# Read originals in disk order, without touching their last-access time

> Record: content as of commit `1985885b`, 2026-12-13.

## Status

One row per task. A row changes state only when its evidence (a commit, a file and line, a log, or a test) is recorded
in the row. IDs: A last-access, S the measurements, D the user's decision, B the sweep design, H the lookup design, X
amendments and docs.

| ID | Task | State | Evidence | Next |
|---|---|---|---|---|
| A1 | Opener `open_read_keep_times`: -1 last-access where the file system honours it, fallback and memo, Linux `O_NOATIME` | Built, committed `78c95979` | `crates/platform/src/file.rs` (`open_read_keep_times`, `open_path_keep_times`, `read_keep_times`, `KeepTimes`); `Feed::volume` (`crates/jobs/src/pipeline.rs`) carries the item's volume to `FileSource::open` (`crates/jobs/src/source.rs`), set by the import, hashes, borders, thumbnails and placeholders feeds; workspace `windows-sys` gains `Win32_System_Registry`. Tests (`cargo test -p pg-platform`, 2026-12-13, Windows): the control (a plain read changed a time set 2 days back) passed, then the opener kept last-access and change time, with and without a volume; a volume learnt as plain got the plain open; an ACL denying `FILE_WRITE_ATTRIBUTES` (icacls) fell back and was not remembered; a missing file is the open's own error; the error classes. The Linux branch is not compiled here (no `check-linux` run) | Linux build and the `EPERM` test when Linux is checked; the elevated FAT/exFAT VHD and USN checks (Open items) |
| A2 | Every read site of an original through the opener | Built, committed `78c95979` | `crates/render/src/{maker.rs,player.rs}`, `crates/video/src/ffi.rs`, `crates/thumbs/src/placeholders.rs`, `crates/analysis/src/analyze.rs`, `crates/app/src/yandex.rs`, `crates/writeback/src/{lib.rs,file.rs}` (temp reads too), `crates/crop/src/lib.rs` (temp reads), `player_handle`. `cargo check --workspace --all-targets` clean; tests of platform, jobs, spill, writeback, crop, thumbs, render, analysis, video and pg-library (unit and all 14 integration suites, ExifTool present) pass | Viewer check: Qt playing through `player_handle` keeps last-access (needs a windowed run) |
| A3 | ExifTool reads a copy of the original, never the original | Built, committed `78c95979` | Route chosen by measurement: ExifTool from stdin gave byte-identical output (rating: JPEG, PNG, TIFF, DNG, CR2; orientation: JPEG; `-tagsfromfile -`), but each stdin read is its own process (~230 ms a start, ExifTool 13.64) against ~25 ms to copy 8 MB; a same-named copy also gives identical output (same formats, and the tag copy). `crates/writeback/src/input.rs` (`Inputs`, `ToolInput`): a copy under the catalog's scratch root (`Owner::ToolInputs`, `crates/spill/src/owner.rs`), the original's file name, made through the opener (ratings) or from the bytes already read (orientation; crop's cut and copy); the folder goes with the copy, a crash's is swept when the root opens. `writeback` now depends on `spill` (`tools/crate-layers.txt`). Tests: `input` (name, scratch location, removal; a catalog in memory), pg-library `writeback` (ratings read back through copies) | — |
| A4 | `tools/boundaries.py` rule against reads that bypass the opener | Built, committed `78c95979` | Rule 9 (`check_file_opens`, `FILE_OPENERS` with a reason per file; none reads an original): the tree passes all 14 checks; on planted text (`fs::read`, a `use` of `read_to_string`, `File::open`) it fails all three | — |
| A5 | Folder listings keep the folder's last-access time; FAT joins the file systems that keep it (the user's answers to the open items, 2026-12-13) | Built, committed | `KeepTimes::open_as` with `Target::{File, Folder}` (`crates/platform/src/file.rs`), `open_folder_keep_times`; Windows `Lister::open` (`crates/platform/src/dir.rs`) opens through it (`FILE_LIST_DIRECTORY` plus attribute writes, the -1 freeze); Linux lists with `readdir` on a folder opened with `O_DIRECTORY` and `O_NOATIME` (`Listing`); the folder dialog's `folders_in` is the user's own listing and left alone. `opening_of` keeps FAT32 and FAT; exFAT stays plain. VHD check (elevated, `fs_keep_check.py`): FAT32 control updates and the opener keeps; exFAT's plain read updates nothing; NTFS keeps and the freeze writes no USN record (a real change writes `0x8000`). Tests: `a_listing_keeps_the_folders_last_access_time` (passes with its control on Windows and in the Linux container) | — |
| A6 | Part A's verification gaps | Done | Linux tests: `a_read_through_the_opener_keeps_the_last_access_time_on_linux`, `a_file_the_user_does_not_own_is_read_plainly` (skipped as root); both pass in the pg-dev container, which runs as the user `pg`, with no skip. Qt: `the_players_reads_through_the_c_runtime_keep_the_last_access_time` (the handle wrapped by `_open_osfhandle` and read by `_read`, as `video_source.cpp` and `QFile` do) passes; and a windowed run (scratch home, synthetic library): `pg-driver run` over every pass, then the gallery playing the video, left the video's, the photo's and both folders' last-access times as set, where a plain read then changed the video's. USN and FAT/exFAT: A5 | — |
| A7 | Lint of `78c95979` and the Linux job's other failures (found by `check-linux`) | Done: fixed, committed, every step of the Linux job passed | `HashMap`/`HashSet` → `BTreeMap`/`BTreeSet` in `KeepTimes`; `Opening::Kept` expected dead off Windows; `crates/writeback/src/input.rs`'s temp folder through `pg_platform::dirs::temp_folder` (as the scan's frame spill) and `io_of` above the tests; the tests' wall clock through `testing::two_days_back`; `measure.rs`'s `SweepReads`; `order_read_bench`'s maps; `open_read_keep_times`'s doc no longer links the private `KeepTimes`; the plan's Markdown (blank lines before lists, no pipe character inside a table cell's code). From before this work: the module cycle `collate` ↔ `collate::windows` (the child now offers `sorts` and `name_sort_key`, and the parent builds the key, so the edge is one way); the `eprintln!` of `catalog_order_probe` and `name_order_probe` off Windows. Then three more: (1) `cargo deny` in `docker/check.py` still checked licences, which `ed8d8ac1` dropped from `just deny` and CI, and skipped `eval/png-decoders`: it now runs the Justfile's checks (`DENY_CHECKS`) on all four workspaces; `serde`, `serde_core` and `serde_derive` 1.0.229 were yanked, and the `dhat-rs` fork pinned `=1.0.229`: the fork pins 1.0.230 (`51f3b9e`), the root takes that rev, and the `fuzz` and `eval/jpeg-decoders` lockfiles move to 1.0.230. (2) `pg-dbfile`'s `a_cached_statement_is_not_compiled_again_for_its_bound_values`: SQLite 3.55 marks the probe's parameter only when its index has STAT4 samples (traced in the bundled `sqlite3.c`: `stat4ValueFromExpr` reads the bound value and marks it with `sqlite3VdbeReprepareOnBind`), so the plain connection compiled it 0 times; the test now runs `ANALYZE` and expects every use to recompile (4), and `install_progress`'s doc says the guarantee is now a guard. (3) `pg-library`'s `only_a_walk_of_the_whole_library_folder_replaces_its_conditions`: on Unix a link was listed as its `lstat` gives it, not a folder, so the walk ignored a link to a folder as a file it doesn't hold, and counted no reparse point; the Unix listing now marks a link a folder when it leads to one (as Windows marks a junction), with a platform test `a_link_is_a_reparse_point_and_a_folder_when_it_leads_to_one`. The Linux rerun of Lint, deny and the steps from the tests on then passed all but the Python tools tests: (4) `test_versions` found `pg_log`'s trace file declaring its own `VERSION`; it is now `versions::TRACE_FORMAT_VERSION` in the registry; `test_versions`, clippy and the trace tests pass on Windows, and the Python tools tests (281, the 3 Windows-host tests of `test_linux.py` skipped) and the eval tools tests (60) pass on Linux. With it, the Justfile's `py` is `uv run python` alone (the `PG_PYTHON` override, its `.env.example` entry and the unused `pgtools.default_python` are gone; `tools/README.md` and pgtools' 3.13 message say uv) | — |
| S0a | Scatter survey of E: (metadata only, unelevated) | Done | 2026-12-13, importer paused at 57.6M: 300 consecutive present records every 100k records (982 samples; the raw file was removed 2026-12-18, the figures are in this document). Samples with under half their record-order neighbours within 1 MiB hold 5.9% of present files (5.8M of 97.6M) and 5.9% of pending ones (2.37M of 40.4M); under a quarter, 4.7% and 4.6%. Scattered: 53.1–53.2M, 55.2–57.6M (one run), 61.0–63.8M (patchy), 64.5M, 66.7M, 81.2–81.4M, 83.0M; partly at 40.4M, 47.0M, 50.4–51.3M. A sample every 1M (99 samples) missed 53.1M and most of 55.2–57.6M, so the finer one is the figure. `IO.md` | The user's choice between S0b and a defragger that moves the scattered files into record order |
| S0b | Gate: R against S against H, cold, at 1, 8 and 16 readers | Ran in part, then stopped; the user judged its data enough (2026-12-13), no rerun. Sweep: 97,607,005 files positioned (2,670 with none) from 100.55 GB of MFT in 460 s (219 MB/s); `positions.bin` was removed 2026-12-18 with the traces; the figures are in this document. Cells (repeat 1, scattered population, files/s; `results.tsv`): 1 reader R 67.5, S 78.0, H 84.0 (lookup 7.9 s, then 94/s); 8 readers R 100.2, S 105.7, H 86.0 (lookup 34.8 s, then 101/s); 16 readers R 111.7, S 118.1, H not run. R matches the import's 50–120/s in these stretches. Limits: one repeat, no control range; S and H understated, since each cell sorted a sparse record-order slice of 6,000–20,000 files rather than reading a dense run of the whole population in disk order (production's S) or a 200k–2M chunk (production's H); the spread wasn't measured. Traces deleted at the user's request; WPR's FileIO traces (6–14 GB a cell) filled C: through its temp file, and the 16-reader R and S traces failed (`0x80070002`). The run was stopped before H at 16 readers. Split test after it (why S read slowly; `split.tsv`; 3,000 unread pending images a run, serial, first 16 KiB, cold: full purge and drive flush; one run each): dense sets (a contiguous run in disk order of every pending image near the population's median, 1.4–1.7 GB, neighbour gap 0.27 MB) by path 87.0 and 113.0 files/s, by file ID 180.6 and 163.6; sparse sets (record-order slices sorted, as an S cell) at ~15 TB and 292 MB gaps by path 35.1, by ID 60.2, and sparse-2 (10.5 TB, 90 MB) by ID 107.8, sparse-4 (5 TB, 1.4 MB) by path 112.0. So the path's folder lookup costs ~1.7× (dense and sparse alike), the spread ~2.9× (both opens), and even dense, by ID and cold, reads at ~170/s against the 625/s of warm MFT records: cold metadata (the MFT record, the folder's index) sets the pace, not the data's seek. Tools: | `crates/bench/examples/order_read_bench.rs` (orders `record`, `sweep:`, `lookup:<chunk>:`, `check:`; reads through `pipeline::run` with `Readers::Fixed` and `OsFiles`, each file as `pg_import::image_read` says; a new example rather than a mode of `jpeg_read_bench`, whose inputs differ), smoke-tested on 5 files (all orders read 5/5; `check` finds real clusters, -1 for a resident file); `pg_import::image_read` (the import's read choice, factored out; `bench` now depends on `import`); `crates/volume/examples/measure.rs` `positions` (the whole-MFT sweep, B1's prototype; not yet run: it needs elevation); `tools/purge.ps1 -Full` (working set, modified list, standby list; parsed and its C# compiled, not run). Scratch (`C:\Users\Torres\AppData\Local\Temp\claude\s\019886547748\scratchpad\`): `build_lists.py` (lists made: scattered 62.7–63.0M, 63.6–63.9M, 81.2–81.5M, ~298k pending images and 77 GB an arm; control 59.0–59.3M, ~98k and 16 GB an arm; arms by record % 3; (removed 2026-12-18), `drive_flush.py`, `step0b.ps1` (the runner: sweep, then 45 cells, each with a full purge, the drive flush, WPR DiskIO/FileIO and a fresh slice; Latin square; the `check` on 5,000 unread S files at the end). One change from the text above: an H cell looks up and reads its own files as one chunk (6,000 files at 1 reader, 20,000 at 8 and 16), not 200k or 2M records | The user's decision: B, B′ or neither |
| D2 | The user's decision: S (Part B), H (Part B′), or neither | Done: neither | The user, 2026-12-13, after S0b and its split test: no disk order (neither S nor H), and no open by file ID either (by ID gained ~1.7× in disk order but ~5% in record order, the import's: 100–103 against 92–99 files/s, the Context table) | — |
| B1 | `Mft::positions` sweep | Dropped (D2) | The prototype stays as `measure positions` (`crates/volume/examples/measure.rs`) | — |
| B2 | Helper `pg-volume.exe` with the `Positions` request | Dropped (D2) | — | — |
| B3 | Migration v5: `files.lcn`, `volume_order`, `place` indexes, stale trigger, writer | Dropped (D2) | — | — |
| B4 | Every pass ordered by `place`; thumbnail cache walk keys widened | Dropped (D2) | — | — |
| B5 | When the sweep runs | Dropped (D2) | — | — |
| H1 | Lookup per chunk in the passes' feeds | Dropped (D2) | — | — |
| X1 | Amendments to `NTFS_MFT_SCAN_PLAN.md` (five recorded decisions) | Dropped (D2) | — | — |
| X2 | Docs: `IO.md` | Written, committed | Entries for S0a, S0b, its split test and A5's file-system check (`docs/reference/IO.md`) | — |

## Context

The import on E: fell from 1,000+ files/s to ~100 files/s. Every pass reads in MFT record order (`file_ref & 0xFFFFFFFFFFFF`).

- **Scattered ranges** (53.1M, 55.2M–57.85M): neighbouring records lie far apart on disk (0 of 4,999 neighbours within 1 MiB),
  and the import ran at 50–120/s.
- **Ordered ranges** (24M–50M, 54.5M, 57.9M–60M): it ran at 800–1,300/s.
- **Last-access:** NTFS's update adds a metadata write on each close.

Measured 2026-12-13, importer paused; 5,000 files per run, serial, one unbuffered 16 KiB read per file:

| Arm | Opened by | Last-access | Files/s |
|---|---|---|---|
| MFT record order | path | on | 92–99 |
| MFT record order | file ID | on | 100–103 |
| MFT record order | file ID | off | 122–123 |
| disk-position order | file ID | on | 219–254 |
| disk-position order | file ID | off | 625–642 |

**What this does not show** (two rounds of adversarial review):

- **Warm MFT records.** A by-ID lookup pass (7,230 files/s) had just opened every file, so the 625/s measures "look up per
  chunk, then read in disk order" (the lookup design). A sweep reads the raw volume and caches no records. With E:'s ~100 GB
  MFT, each open in disk order may cost a random MFT read, and that could cancel the gain.
- **Best-case samples.** The disk-order samples came from the densest 13 GiB band, a best case.
- **Serial reads.** The app runs 1–16 readers, and queue depth helps scattered reads (`docs/reference/IO.md:34,46-47`).
- **Simpler reads than the app's.** The app opens by path, buffered, about 3 reads per file. In production it paid about 1.26
  uncached `$Mft`/`$Directory` reads per file.
- **The measured window is behind the importer.** It is already imported (import frontier: 57.6M). The share of the volume
  that is scattered is unknown.

**User decisions (2026-12-13):**

1. No last-access update on every read of an original.
2. Positions from an MFT sweep, not per-file lookups.

The evidence now points to a risk to decision (2): if disk order needs warm MFT records, the fix is to open each chunk's
files in record order first. Once a file is open its position costs almost nothing, so the sweep adds nothing. Step 0
measures this, and the user decides between the sweep (B) and the lookup design (B′) with its results (D2).

## Order of work

1. **Part A.** It is needed under either design. Step 0 needs only its opener (A1).
2. **Step 0a**, the scatter survey: metadata only, unelevated, about a minute.
3. **Step 0b**, the gate: about 2–2.5 h with the app closed. It needs the user's OK.
4. **The user's decision (D2):** B, B′ or neither.
5. **The chosen Part B.** Then the cross-plan amendments and the docs.

## Part A — last-access off for every read of an original

**A1. Opener** `pg_platform::file::open_read_keep_times(path: &NativePath, hint, volume: Option<u64>)` plus a `&Path` form,
in `crates/platform/src/file.rs`. The name `open_original` is taken (`crates/writeback/src/inplace.rs:69`).

- **Policy.** Read once at start which file systems honour "-1, don't update":
  - **NTFS and ReFS:** yes. FAT and exFAT: only after the VHD test. Everything else (SMB, third-party drivers such as
    WinFsp/Dokan): no. A driver that takes -1 literally would store a bogus time.
  - **When NTFS's own policy is off** (`NtfsDisableLastAccessUpdate` 1 or 3, system-wide), NTFS gets the plain open. Value 2
    means "system managed, enabled" (E:'s case; it matches the 20/20 updates measured).
- **Windows, where -1 applies:**
  - `CreateFileW(GENERIC_READ | FILE_WRITE_ATTRIBUTES)`; share modes check only data and delete access.
  - Then `SetFileTime(h, NULL, {0xFFFFFFFF,0xFFFFFFFF}, NULL)`. Per MS-FSA 2.1.5.15.2 this sets no USN reason, leaves
    ChangeTime alone and breaks no oplock.
  - The file system name comes from a per-volume memo when the caller passes the serial. Otherwise it comes from
    `GetVolumeInformationByHandleW` on the handle, a kernel call with no disk I/O.
- **Fallback:**
  - **Errors that end the read** (no retry): not-found, path-not-found, sharing violation, `BAD_NETPATH`, `BAD_NET_NAME`,
    `INVALID_NAME`, `FILENAME_EXCED_RANGE`, `DIRECTORY`, `DEVICE_NOT_CONNECTED`.
  - **Every other error:** retry with `GENERIC_READ` alone. When both fail, return the plain open's error.
  - **Memo:** only volume-wide capability refusals are remembered, per volume serial when the caller passes it:
    `WRITE_PROTECT`, `NOT_SUPPORTED`, `INVALID_PARAMETER`, `INVALID_FUNCTION`, `NETWORK_ACCESS_DENIED`. `ACCESS_DENIED` (ACLs,
    delete-pending) is retried per file and never remembered.
  - **Counting:** once per volume or class, `crate::diag::failure("atime_kept_refused", …)`, only when the plain retry
    succeeds.
  - **Tests:** the memo lives in an instance a test can make fresh, not a hidden global.
- **Linux:** `O_NOATIME`, retried without it on `EPERM`. That retry is remembered per file system, so NFS and CIFS don't
  double every open. Other Unix: the plain open.
- **Callers:**
  - `FileSource::open` gains the item's volume (`WorkItem.folder_volume`), so `OsFiles` passes it.
  - `open_read*` and `player_handle` call the opener.
  - `read_bench` baselines change; noted in `IO.md`.

**A2. Every read site goes through it** (checked complete twice):

- **Through the shared openers:**
  - `crates/jobs/src/source.rs:93-94`;
  - `crates/platform/src/file.rs:391/404` (Qt plays through this handle).
- **Viewer, video and thumbnails:**
  - `crates/render/src/maker.rs:230`;
  - `crates/video/src/ffi.rs:115`;
  - `crates/thumbs/src/placeholders.rs:369` (buffer pre-sized from the file size);
  - `crates/render/src/player.rs:117`.
- **Hashing and upload:** `crates/analysis/src/analyze.rs:56`; `crates/app/src/yandex.rs:349`.
- **Writeback:** `crates/writeback/src/lib.rs:745, 1050`; `file.rs:25, 32`. All reads in these crates go through the
  opener, temp reads included, because a function-level allowlist can't tell a temp from an original.

**A3. ExifTool.** It reads by path in its own process, and its stdin is taken in `-stay_open` mode
(`crates/exiftool/src/lib.rs:149`).

- **Considered first:** a one-shot ExifTool whose stdin is the opener's handle (`-o out -`). ExifTool 13.64 takes `-` as
  the source of `-o` and of `-tagsfromfile`, and its output was byte-identical to the path's. Not taken: each read is an
  ExifTool process of its own, ~230 ms to start, and a rating makes two (`rating_fields`, then the write).
- **Taken:** a copy (`crates/writeback/src/input.rs`), made through the opener (not `fs::copy`, whose own handle updates
  last-access) or from the bytes already read, in a folder claimed under the catalog's scratch root (`Owner::ToolInputs`),
  never the library.
  - It keeps the original's file name, so its extension (ExifTool picks TIFF-based RAW types by it) and ExifTool's
    messages are the original's.
  - The folder goes with the copy; a crash's folder is swept when the scratch root is next opened.
  - One per write: ratings, turns that need ExifTool, and crop for formats whose output lost its metadata.
- **Checked:** ExifTool's output from the copy is byte-identical to its output from the original's path (rating: JPEG, PNG,
  TIFF, DNG, CR2; the tag copy).

**A4. Guard.** A workspace-wide `tools/boundaries.py` rule (rule 9), in the style of `STDIO_OWNERS`.

- **Patterns:** `File::open`, `File::options`, `OpenOptions`, `fs::read`, `fs::read_to_string` and `fs::copy`, including
  their `use` imports.
- **Allowlist (`FILE_OPENERS`, a reason per file):** catalog/dbfile, logs, spill, preferences (`crates/app/src/store.rs`),
  the inbox journal, yandex replay and save, writeback's flush of the original, crop's time on its copy, the opener's own
  file, pg-platform's sysfs/proc/udev/mount-table reads, the MFT reader's raw volume, the catalog fixture, a build
  script. Tests are not production code, so the rule doesn't read them.

**Out of scope, stated:** writes to an original (`open_for_copy`) update last-access, since a write is an access. Folder
listings by the scanner updated the folders' last-access too; they keep it since A5.

## Step 0a — scatter survey (before the gate)

The question: how much of E: is scattered, both in what is still to import and in what the later passes re-read (hashes,
thumbnails, placeholders and borders read every present file)?

- **Method:** every 1M records across the volume, take 300 consecutive present records. Collect their extent lists
  (`FSCTL_GET_RETRIEVAL_POINTERS`, unelevated, metadata only) and their files-per-folder.
- **Source:** the catalog's list, opened read-only.
- **Output:** the share of records in scattered ranges, overall and in the pending part, recorded in `IO.md`.
- **If that share is small:** Part B is worth little now, and the user may stop after Part A.

## Step 0b — gate: S (sweep) against H (lookup per chunk) against R (record order)

**Bench.** A pipeline mode in `crates/bench/examples/jpeg_read_bench` (rather than a new driver command;
`FIRST_IMPORT_FOLLOWUPS_PLAN.md` L3's `bench listing` stays separate):

- It runs `pipeline::run` with `Readers::Fixed(n)` and `OsFiles`, using the A1 opener.
- The import's read choice is factored into a public function the bench calls: header read for JPEG/PNG, whole file
  otherwise. Videos are excluded.
- The lists are built offline by one read-only catalog query: path, ref, size and kind.

**Population.**

- One scattered range from 0a (about 300k records), plus a control range in record order.
- Each arm gets the records whose number mod 3 equals its index. So every arm has the same scatter and size mix, and none
  touches another's files.
- MB/s is reported with files/s.

**Arms** (by path, as the app opens):

- **R:** record order.
- **S:** disk order from a cold sweep.
  - The positions come from a Rust `positions` mode of `crates/volume/examples/measure.rs`, run elevated over the whole MFT
    well before. This is B1's own code.
  - S's one-off costs count in its projection: the sweep (7.8 min on E:), and the migration and store measured on a
    synthetic catalog.
- **H:** per chunk (200k and 2M records):
  - open each file by ID in record order, taking its position (this warms its MFT record);
  - sort the chunk;
  - read the whole chunk in disk order.

  The lookup's time counts.

**Coldness:**

- Before each cell, a full purge: the system cache working set, then the modified list, then the standby list, as the scan
  probe does (`scan-optimizations-validation.md:95-97`; `tools/purge.ps1` does standby only).
- Then 4,000 random 128 KiB raw reads to flush the drive's cache (`IMPORT_READS_PLAN.md:34-35`).
- ETW DiskIo/FileIo is recorded for every cell. A cell is kept only if R's uncached `$Mft`/`$Directory` reads per file are
  near production's (~1.26).

**Design:**

- Readers 1, 8 and 16; arms rotated as a Latin square.
- At least 3 repeats.
- A cell lasts at least 60 s, or 20k files at 8 and 16 readers.
- A difference counts only when the medians lie outside both ranges (`IMPORT_READS_PLAN.md:36-37`).

**Load control:**

- The app closed; Defender and SysMain state logged (`readers_sweep.ps1:41-52`). Docker needs no stop: none of it is on
  E: (checked 2026-12-13: its WSL disk is `D:\Docker\wsl`, its containers bind folders on C:; the `E:\Plex\Docker`
  folders are an old setup's, last written January 2026).
- Per-process E: I/O recorded, and any cell with outside load discarded.

**Decision rule (fixed in advance).** The metric is the projected hours to read the scattered population at 8–16 readers,
counting each design's one-off costs.

- **S** only if it beats H by at least 20% under the medians rule. S also only helps where elevation is silent.
- Otherwise **H**.
- **Neither** if the best arm is under 1.3× R.

The R−S (or R−H) saving per file at 8–16 readers, taken from the control range, is B5's figure.

**Cost and risk:**

- About 2–2.5 h. Reads only: raw reads use `GENERIC_READ` with sharing, with no lock or dismount (other programs may
  have files open on E:).
- Elevated tools run with `python -I`, or the Rust example.
- The drive-flush reads are raw, so no last-access changes.

## Part B — sweep design (if D2 = S)

**B1. Sweep** (`crates/volume/src/mft.rs`, no unsafe): `Mft::positions(dev, from_record, sink)`, promoted from Step 0's
mode.

- **Reading:** 4 MiB pieces in extent order, offsets rounded to 4 KiB. Records that straddle extents are handled on volumes
  with clusters under 4 KiB.
- **What each in-use, non-directory record emits:**
  - **a position:** `(file_ref, pos)`, where `pos` is the first non-sparse run of the unnamed `$DATA` at VCN 0,
    range-checked against the volume's cluster count;
  - **-1** ("swept, none") when the record itself holds VCN 0 with no real run: resident data, all-sparse, WOF, dedup,
    placeholders;
  - **nothing** when its attribute list (resident or not) puts VCN 0 in another record. That record emits the position under
    `Header::base`.
- **No flush.** A stale record reads as valid. A file shown as resident gets -1, but it grew, so B3's size trigger clears it
  to NULL and the next sweep fixes it.
- **Bounded:** it streams, with no structure that grows with the volume.

**B2. Helper** `pg-volume.exe`, request `Positions { volume_guid_path, serial, from_record }`:

- **Refusals:** a serial that differs from `Boot::serial`.
- **Stop and resume:** the helper stops between pieces. An end frame per run carries the records swept and the last record.
- **Pipe and launch,** as `NTFS_MFT_SCAN_PLAN.md` §3:
  - `ShellExecuteExW` (`runas`, `SW_HIDE`), with COM initialised;
  - a first-instance, remote-rejecting, single-instance pipe with a random name and a user-SID DACL;
  - both PID checks.
- **Lifetime:** one helper per session (`crates/library/src/helper.rs`). Requests are serialized across lanes, and a lane
  that can't get the helper this round skips the sweep. A refused or failed launch is latched for the session.
- **Platform calls:** `SetDefaultDllDirectories(SYSTEM32)` goes through `pg-platform` (boundaries rule 4).
- **Builds:**
  - The bin builds on Linux as a stub.
  - `build.rs` emits `/DEPENDENTLOADFLAG:0x800` on MSVC only.
  - `windows-sys` gains `Win32_UI_Shell`, `Win32_System_Pipes`, `Win32_Security_Authorization` and
    `Win32_System_Registry`.
- **Layers and tools:**
  - `library` and `driver` add `volume`;
  - `boundaries.py` rules 4, 7 and 8 get the new entry point.
- **`pg-driver positions --home <h> <X:>`** takes the lane's hold, or refuses while the app's lease is live.

**B3. Catalog — migration v5**, a `Step::Rust`. It needs conditional DDL. The `Step` enum's
`cfg_attr(..., expect(dead_code))` (`crates/catalog/src/schema.rs:38`) goes, and the step does nothing inside a rebuild's
`copy:convert` (`rebuild.rs:1505-1511`).

- **New column and table:**
  - `files.lcn INTEGER`: NULL means not swept since it last moved; -1 means swept, none.
  - A table `volume_order(volume PK, generation, swept_at, sweep_seq, rate_mb_s, resume_record)`.
- **One order key:** `place = CASE WHEN lcn >= 0 THEN lcn ELSE (file_ref & 0xFFFFFFFFFFFF) - 281474976710656 END`.
  - It is one constant in the catalog crate, since the index matches its text exactly.
  - NULL `file_ref` rows still give NULL; the keyset's NULL handling stays.
  - Walks keep two keys (`place`, id); the probe still reads the id at key position 1 (`cursors.rs:405`); sort keys stay
    24 bytes.
- **Indexes:** `files_to_import`, `files_present_order` and `files_borders_due` move to `(volume, place)`.
  - Owed `deferred_ddl` rows get the new SQL, and only indexes that are present are created.
  - `files_borders_due` (not deferrable) is created in place. It can be large after a `borders_version` change.
- **Views:** `thumb_sources` (`baseline.sql:523-536`) gains `place`.
- **Stale trigger:** `files_position_stale AFTER UPDATE OF size, content_gen, volume, file_ref ON files` with
  `WHEN old.lcn IS NOT NULL AND (old.size IS NOT new.size OR old.content_gen IS NOT new.content_gen OR old.volume IS NOT
  new.volume OR old.file_ref IS NOT new.file_ref)` sets `lcn = NULL`.
  - `UPDATE OF size` alone fires on mtime-only changes too (`baseline.sql:778,793,805`), hence the `WHEN`.
  - App writes clear it as well; those files fall back to record order until the next sweep.
  - It goes in `TRIGGER_TESTS`.
- **Free space:** SQLite's temp directory is pointed at the catalog's folder, so the 2× room check (`lifecycle.rs:335`)
  covers the index sorts and the writer's temp tables. Cost measured on a synthetic catalog of 97.6M rows: the 43 GB
  copy-aside and the three index builds.
- **Writer**, per batch of frames:
  - serial → interned id;
  - look up rowids through `files_identity`, then apply in rowid order only the values that changed;
  - batched with checkpoints through the one checkpointer (`FIRST_IMPORT_FOLLOWUPS_PLAN.md` C1/C3);
  - `resume_record` saved after each batch;
  - the records received summed across runs and checked against the end frames.

  At the sweep's start the generation rises. A lane runs one pass at a time, so no walk on that volume runs during it.
- **Rebuild:** `carry_columns` carries `lcn` and `volume_order`.

**B4. Order every pass by `place`:**

- **Catalog:** `cursors.rs` `index_select`/`index_seek` (640–654), its module doc, and `key_probe_text` (~796). `work.rs`
  lists (176–330, 815–827, 979) and the test at 1062. `sql.rs:152`.
- **Thumbs:** `thumb_walk_page`/`WalkCandidate.place` (`work.rs:176-224`). `crates/thumbs/src/pending.rs`: the start key,
  `key_of`, and the changes path's external sort by (volume, place, id).
- **Plan guards:** `fixture/plan.rs`, `cursors.rs:1236-1260` (stats strings at `:1258`), `work.rs:1145`. Plus a guard with
  a cursor in the negative range.
- **Thumbnail cache walk keys:** `thumbcache` `WalkKey` grows from 16 to 24 bytes and includes the order generation
  (`crates/thumbcache/src/types.rs:115`). Old keys are dropped by width (`reader.rs:44-46`), so every saved walk restarts
  from its volume's start instead of skipping files.
- **Other plans:** `BOUNDED_MEMORY_PLAN.md` 4.1 (D5) `files_hashes_due` and the `bulk_walks` frontiers take `place`, and are
  dropped by the generation.
- **Docs:** `crates/model/src/ids.rs:75`, `eval/catalog-ceiling/src/pg.rs:127-132, 322-324`.
- **Left in change-number order:** the placeholders' marked volumes (`cursors.rs:669-705`).

**B5. When the sweep runs** (a lane step before the reading passes):

- **Where:** a local NTFS volume, not spanned, Storage Spaces or a VHD, on a `Kind::Rotational` drive.
- **When:** the volume was never swept, or the files changed since `sweep_seq` (a range count on the `files_seq` index)
  exceed sweep time ÷ Step 0's saving per file.
  - The sweep time is MFT valid bytes (`FSCTL_GET_NTFS_VOLUME_DATA`, unelevated) ÷ the stored rate. The first sweep uses
    214 MB/s.
- **Elevation:** only when it is silent: a limited token with a linked token, `EnableLUA = 1`,
  `ConsentPromptBehaviorAdmin = 0` and `ValidateAdminCodeSignatures = 0`. Or when the process is already elevated.
- **Progress:** a new progress phase (`PassPhase::VolumeRead` doesn't exist yet) and a notice.

**Amendments to `NTFS_MFT_SCAN_PLAN.md`** (X1; each reverses a recorded decision, so each needs the user's approval):

- **Requests:** §3 "requests are closed" gains `Positions` as a third request.
- **DLL loading:** the import-table rule allows std's run-time `dbghelp` load, given `SetDefaultDllDirectories`.
  `libloading` optional is moot under feature unification.
- **Flush:** row 7.3b's flush is not used for positions.
- **One read:** step 7's full read also emits positions, so a volume is read once.
- **Access:** the helper sends positions for files the user can't list. The parent drops refs not in the catalog.

## Part B′ — lookup design (if D2 = H)

- **No column, migration, helper or elevation.**
- **Per chunk of records** (the size from Step 0), in the pass's feed:
  - open each file by ID in record order (A1 opener semantics, attributes only) and take its first LCN;
  - sort the chunk in memory (bounded by the chunk constant, not the library);
  - hand the items to the pipeline in disk order.
- Detailed (cursors, feed, memory bound, resume) only if chosen.

## Open items

- **Decision (2) after Step 0:** neither (D2).
- **Folders:** yes, the scanner's listings leave folders' last-access alone (A5).
- **File systems that don't honour -1:** FAT tested and included, exFAT tested and left plain (A5); network and
  third-party ones keep the plain open and may update last-access.
- **Staleness (B only):** re-sweep when Windows' HDD optimization ran after `swept_at` (Defrag event log)?
- **Machines that prompt for elevation (B only):** an in-app "read disk positions" action?
- **Tests this machine can't run as is:**
  - Controlled Folder Access needs Defender real-time protection, which is off here (`IO.md:21`).
  - Placeholders need a sync provider.
  - FAT/exFAT and USN checks need elevation (run, A5).
- **USB:** a running helper holds the volume and can block a safe eject until design row 9.2b's guard exists.
  `Kind::Unknown` (USB bridges) never sweeps.

## Verification

- **Part A:**
  - **Control:** set last-access back more than an hour, then confirm a plain read updates it. Only then test that the
    opener keeps it and leaves ChangeTime unchanged.
  - **Memo:** a second file on a refusing volume takes one open; `ACCESS_DENIED` is not remembered; tests use a fresh memo.
  - **Fallback:** a DACL denying `FILE_WRITE_ATTRIBUTES` falls back.
  - **Viewer:** the Qt read through `player_handle` keeps last-access.
  - **ExifTool:** output identical to the original-path run.
  - **Guard:** the rule fails on a planted `File::open`.
  - **Linux:** the `EPERM` retry is tested with a file the test user doesn't own (skipped as root).
  - **Elevated, with the user's OK:** FAT/exFAT VHD and USN.
- **Step 0:** as specified, with per-cell ETW counts. Results in `IO.md`.
- **B1:** synthetic records:
  - non-resident data → first LCN; resident or all-sparse → -1; sparse first run → first real run;
  - VCN 0 in an extension record, before or after its base → the base record emits nothing, the extension emits under the
    base;
  - a stale extension whose base was reused; `header.number ≠ n`;
  - 512 B clusters; sequence ≥ 0x8000 (negative i64) stored and matched;
  - an LCN out of range rejected.

  On the test VHD, positions equal `FSCTL_GET_RETRIEVAL_POINTERS` opened by ID.
- **B2:**
  - §3's pipe tests, the wrong-volume refusal, the amended import-table test;
  - stop and resume (`from_record`) with summed counts;
  - two lanes serialized.
- **B3/B4:**
  - v4→v5 with and without owed `deferred_ddl` rows, and inside a rebuild;
  - paged walks equal their `ORDER BY` on unswept, swept and mixed volumes;
  - the negative-range plan guard;
  - storing positions stamps no `seq`; the trigger fires only on its listed changes;
  - an upgraded thumbnail cache restarts its walks and misses no file;
  - migration and store costs measured on a synthetic catalog in a scratch home (never a copy of the real catalog).
- **Build:** `cargo build --profile relinc` and `cargo test` natively on Windows from PowerShell. Lint/CI only if asked.
- **End to end:** in a scratch home with E:'s scattered folders scanned into it, never the real catalog. The chosen
  design's import files/s against record order.
