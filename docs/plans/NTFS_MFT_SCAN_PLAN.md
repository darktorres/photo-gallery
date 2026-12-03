# Plan: scanning NTFS volumes from the MFT, kept current by the USN journal

> Record: content as of commit `dc815d67`, 2026-12-02.
>
> **Validated against the code, 2026-12-02.** Every citation was rechecked at `dc815d67` (148 commits after the previous
> record, `ae108879`), and the decisions that the code or the repository's rules had overtaken were made again (user
> decision, 2026-12-02, "most proper; churn is not a concern"): the MFT read is added beside the walk, not in place of
> it, and is taken only for a volume root's first scan and Full rescan (every other root is walked, and every rescan is
> a journal pass; widened the same day to any root, by cost: Unit of work, Which source); `pg-scan` stays its own crate (no fold); `pg-volume` is
> one crate whose OS calls live in `pg-platform`; the helper takes `FullRead` and `ResizeJournal` only; a file-backed
> virtual disk is placed on its host's disk instead of refused; links carry a missing flag and the current catalog's
> `mid` and name-key order; the counter triggers on `files` stay; cloud folders come from the OS's registered sync
> roots. Each is stated where it applies.
>
> **Open points designed, 2026-12-02,** with probes run that day (sync roots, a VHD's host, `EaSize` on placeholders,
> the insert cost): the MFT read's access check evaluates the security descriptors (`AccessCheck` per distinct
> descriptor) instead of opening each directory; a directory with a reparse entry is listed live; live following is a
> `ReadDirectoryChangesW` doorbell per root; `ScanWriter`'s inserts are set-based; W2 is closed by the copy's sharing
> mode; the library excludes only placeholders (registered roots and the cloud tag). See Open for the full list.
>
> **Steps 3 and 8, 2026-12-02.** Step 3 is built (`crates/volume`, with captures from C: and E: and the `mft` crate as
> its oracle; its index parser and index captures were removed after the next note's decision), and step 8's measurements were taken with its harness on C:, D:, E:, F: and G: instead of at the end
> (a final check stays for after steps 4–5). What they changed: the index sweep never reads through a gap; the index is
> 35.7 GB on E: (not 10–20) and its sweep is bound by its reads; E: has 587,166 directories (not ~3.2M); the low IO
> priority hint serializes the reads (both settled by the next note: no index sweep, no hint); the root directory keeps
> its own descriptor; `$Secure`'s `$SDS` can continue in an extension record.
>
> **Values from the file records, no index sweep, normal IO priority (user decision, 2026-12-02).** The whole index
> sweep of E: was measured at 29.1 min (896,131 reads at normal priority, 32 in flight), after 7.8 min for the MFT,
> and every index entry of C: and D: was compared with its file record (`measure compare`, since removed): the names
> and parents
> are equal, and the values differ only where the index copy is stale (6 of 1.84M file entries on D:, 526 of 4.56M on
> C:). So the MFT read takes each file's values from its records (`$STANDARD_INFORMATION`'s times and
> attributes, the unnamed `$DATA`'s size) in its one sequential sweep, and reads no index. The walk and the journal
> pass keep the listing's values; the first relist of a file whose index copy was stale records that copy, once (the
> bounded-memory plan's deviation J-g). The low IO priority hint is dropped: the read runs at normal priority. This
> replaces, for the MFT read, the value truth note below and the index sweep of the 2026-12-02 measurements; see The
> MFT read.
>
> **Journal passes moved (user decision, 2026-11-25).** The app has one journal pass: step 3.9 of
> `docs/plans/BOUNDED_MEMORY_PLAN.md` (its Q-N1). It takes directory-index values as the truth (that plan's §1.3, value
> truth), keeps a cursor per root (an MFT read stores its U0 as the cursor of the root it read), and adopts three
> things from this plan: the own-write bracket rule, data-change reasons, and `files.content_gen`. This plan keeps the
> full MFT read, the helper, its requests (`FullRead` and `ResizeJournal`) and the bracket rule's write-back side. Its
> "Journal passes (state-based)" section, the per-volume `volumes.next_usn` position, the `OpenFileById` live values,
> the helper's journal reads and the `links` table for journal passes are superseded.
>
> **Value truth (user decision, 2026-11-07; applied here 2026-11-25; for the MFT read, replaced 2026-12-02 by the note
> above).** The walk and the journal pass record the values a directory listing returns (size, mtime and creation time
> from the directory index). The MFT read keeps only the folders the unelevated client can list, as before, but takes
> its values from the file records. See the walker rule (Unit of work), The MFT read (Record sweep, Access), and steps
> 2, 4 and 8.

## Context

The scanner (`crates/scan`: the walk in `walk.rs`, its entry in `run.rs`, over `pg_platform::dir::Lister`) lists every folder with
`GetFileInformationByHandleEx(FileIdBothDirectoryInfo)`, and every rescan walks everything again. A cold walk of a
large volume pays a seek for each folder and for each of its index blocks: E: has 587,166 folders and 97.6M files,
whose indexes hold 35.7 GB in 935,822 runs (measured 2026-12-02; see The MFT read).

The goal: whole-volume scans at sequential speed with a real progress bar, rescans in seconds from the USN journal, and
the same catalog rows either way. Rows are keyed by `(volume serial, NTFS file ID)`. The 64-bit file ID is the MFT record
number with the sequence number in the top 16 bits (checked: the live ID `ce00000014dd1f` is record `14dd1f`, sequence
`ce`, as stored in that record). Only NTFS is supported (`docs/reference/STORAGE.md`).

## Design

### Unit of work: the volume, for the roots on it

An MFT read reads **the whole volume**, whatever the roots on it cover: its cost is the volume's MFT. What it sends is
cut to the roots it was made for: the tree knows every directory's parent, so a directory is sent only when a root's
directory is among its ancestors, at no cost (decided 2026-12-02, replacing the same day's "volume roots only"; see
Which source). Roots never nest (below), so each directory belongs to at most one root, and the read's start USN
becomes the journal cursor of every root it covered (the cursors are per root since 2026-11-25, see the note at the
top). A root's volume is found by `GetVolumePathNameW` → `GetVolumeNameForVolumeMountPointW` → `\\?\Volume{GUID}`, and
its directory's record by its file ID (`FileIdInfo` on the root, unelevated).

Which source a scan uses:

- **Non-NTFS roots are refused,** when added and when scanned, by file system type
  (`GetVolumeInformationByHandleW`). Done: `check_root` (`crates/scan/src/refusal.rs:18`, which calls `check_ntfs` on
  Windows) is reached through `pg_scan::check_folder` (`crates/scan/src/run.rs:26`, which calls `check_root` at `:27`),
  when a folder is added (`crates/library/src/folders.rs:37`), and when it is scanned (`pg_scan::scan`, `run.rs:43`, its
  check at `:44`). `check_ntfs` (`refusal.rs:44`) refuses more than the file system: a network path, a drive that isn't
  fixed, a folder that is a link or really elsewhere, and a volume on an opaque disk (step 7 of its checks).
- **A file-backed virtual disk is placed on its host's disk, not refused (decided 2026-12-02).** Today a mounted VHD is
  `BusTypeFileBackedVirtual` (15), one of `OPAQUE_BUSES` (`crates/platform/src/drive.rs:219`), so `check_ntfs` refuses
  it as `OpaqueDisk` (`refusal.rs:71–75`). But its backing can be seen: `GetStorageDependencyInformation`
  (`GET_STORAGE_DEPENDENCY_FLAG_HOST_VOLUMES`) gives the volume its backing file is on, and the VHD's reads land on that
  volume's disk. Measured 2026-12-02 on a 64 MB VHDX in a scratch folder on C:: the disk reported `BusType = File Backed
  Virtual`, and the call gave the same one entry from the VHD's volume handle and from its `\\.\PhysicalDriveN` handle
  (with `GET_STORAGE_DEPENDENCY_FLAG_DISK_HANDLE`): `HostVolumeName` C:'s `\\?\Volume{GUID}` and
  `DependentVolumeRelativePath` the VHDX's path on it. So `pg_platform::drive` resolves a
  file-backed virtual disk to its host's disk, recursively (a VHD inside a VHD), and the VHD's root goes on the host
  disk's lane. A VHD whose host is opaque stays opaque, and so does `BUS_VIRTUAL` (14, a disk a hypervisor presents).
  This is what makes the test VHD (Testing) a library root on the production path, with no test seam. The bounded-memory
  plan's `detachable()` counts a file-backed virtual disk as detachable, so its ladder walks such a root.
  - Z: (Google Drive's virtual drive, presented as FAT32) gave `FileId == 0` for every entry when first measured, so it
    scanned silently as empty. Re-measured 2026-11-14 it gives nonzero IDs: `FileIdBothDirectoryInfo` on `Z:\Meu Drive`
    gave 13 of 13 nonzero, and `FileIdInfo` on one file gave `0x2B`. The control on NTFS (`C:\Windows\System32\drivers`)
    gave 466 of 467 nonzero; the one zero is the `..` entry, which the scanner exempts (the `is_dot` check,
    `crates/scan/src/walk.rs:152`). The comment at `crates/platform/src/dir.rs:510` (in `Dir::volume`: "`FileIdInfo`
    fails on FAT32") does not hold for this volume; it is not changed here. The refusal stands, because it is by file
    system type.
  - FAT's DST behaviour (local-time mtimes) and FAT file-ID stability are not tested. Both are out of scope for this
    plan. A third-party note says `FileIdInfo` fails on FAT with `ERROR_INVALID_PARAMETER`; it succeeds on Z:, so that
    note does not hold for this driver.
- **Local NTFS:**
  - a root whose journal cursor is valid (`usn_roots`; the bounded-memory plan's ladder: same journal ID, USN ≥
    `LowestValidUsn`) → **journal pass** (that plan's step 3.9);
  - otherwise (a first scan, a ladder failure, a Full rescan), where elevation is available: the **walk or the full
    MFT read, by cost** (Which source, below), for any root;
  - where it is not, or for a token without SeChangeNotifyPrivilege enabled → the walker (decided 2026-12-02; see
    Access: the MFT read's access check opens by ID and skips the traverse check the walk would meet).
  - Library roots never nest: `add_root` refuses a folder inside a root and replaces the roots inside a new one
    (`crates/catalog/src/roots.rs:122`). A volume can hold several roots; one read covers every root on its volume that
    is due a full scan (Which source). A rescan of any root is a journal pass, whichever source made its first scan.

**Which source (decided 2026-12-02, replacing "volume roots only").** The two costs differ in what they scale with: the
MFT read with the volume's MFT, known before it starts; the walk with the root's folders, which a first scan does not
know. The same day's rule took the read only for a volume root, because a first scan has no folder count to judge by;
it sent a root covering 99% of a volume (E:'s library folder) to a walk of hours. The rule instead:

- **The read's cost, M:** `MftValidDataLength` / the drive kind's record-sweep rate (measured 2026-12-02: the HDD
  214 MB/s, the SATA SSD 441 MB/s, the NVMe 658 MB/s; E: 7.8 min, C: 13 s, D: 27 s). `MftValidDataLength` comes from
  `FSCTL_GET_NTFS_VOLUME_DATA` (whether it answers unelevated, on a handle to the root directory as the journal query
  does, is open; else the helper answers it), and the drive kind from `pg_platform::drive`.
- **A root the catalog knows** (a Full rescan, a ladder failure): its folder count F, against the walk's cold cost per
  folder (about 2–3 random reads: 13–30 ms on E:, under 1 ms on the SSDs, from step 8's positioning times). The read is
  taken directly when F × that cost is well above M (on E: past about 35,000 folders); otherwise the probe walk below.
- **A root the catalog does not know** (a first scan), and the cases in between: a **probe walk** with a budget of a
  tenth of M (47 s on E:). The walk runs as a normal walk; if it completes within the budget, it is the scan. If not,
  it is stopped, and the MFT read scans the root. The budget bounds what a wrong guess costs (at most 47 s on E:, on
  top of the read), and the probe needs no model of the cache: a warm cache makes the walk finish within it, so the
  walk wins exactly when it is cheap. The stopped walk is an aborted pass (The MFT read, An aborted read): its rows
  are kept, since they are true, and it sweeps nothing.
- Break-even, for scale: about 15,000–35,000 folders on E:, 30,000–60,000 on C: and D: (both costs scale with the
  drive). E:'s library folder holds about 99% of its 587,166 folders: the read, after a probe of 47 s.
- Several roots on one volume due a full scan at once share one read when the read wins for any of them; their probes
  run first, one at a time, each with the same budget.
- **SMB shares are refused** (decided 2026-11-01). A share has no MFT, no journal and no mount GUID. Two shares of one
  server volume report the same serial with overlapping trees. It doesn't fit volume-relative paths or the
  duplicate-serial rule, and supporting it properly would be a design of its own.
- **The walker** (for a non-admin, and for the differential tests) records what the listing returns, as it does today
  (`crates/platform/src/dir.rs:621–630`, the size, mtime and creation time of each entry). That is the value truth for
  the walk and the journal pass (the notes at the top). A listing's size and mtime come from the directory index, whose
  copy is stale for a file with several links (verified: the other link's `$FILE_NAME` copy still said size 0 and an
  older mtime), and a listing can't tell the link count. That staleness is accepted: it is deviation J-a of
  `docs/plans/BOUNDED_MEMORY_PLAN.md` (§7), bounded by its verification walks. The 2026-11-14 design (names and IDs from
  the listing, then each media file opened by ID for live values) is dropped: an open per file is a random read, and
  live values would make the walk differ from a journal pass, which relists through the walk. The MFT read gets the
  records' values without an open (The MFT read); where they differ from the listing, the first relist records the
  listing's copy (deviation J-g).
- **Flags:** the command line is gone (`docs/plans/HEADLESS_SESSION_PLAN.md`), so the flags are the driver's
  (`pg-driver run --passes`, `crates/driver/src/main.rs:61`, exists; the two flags are step 5's):
  `pg-driver run --passes scans --full` forces the MFT read for any root, and `--walk` forces the walker (the
  differential test); with neither, the source is chosen by cost (Which source). In the app, "Full rescan" of any root
  takes the source by cost where the helper can elevate, else the walk. The bounded-memory plan's step 3.9 says the
  same (its Fallbacks and "Runner and app" bullets, aligned 2026-12-02). A verification walk (its Q-S5) stays a walk,
  since its purpose is an independent source.

**Volume serial collisions:** a cloned disk keeps its serial, and `files.volume` would merge two drives' files. Refuse a
volume whose serial equals another mounted volume's. This is a flaw in today's identity too. No duplicate serials among
the mounted volumes (checked 2026-11-01 with `Get-CimInstance Win32_Volume`).

### Privileges, the helper and the pipe

**Elevation is silent on this machine.** The account is an administrator, `EnableLUA = 1`,
`ConsentPromptBehaviorAdmin = 0`; `Start-Process -Verb RunAs` ran without a prompt (2026-11-01). Processes still start
with the filtered token. The raw MFT read needs an elevated handle, so the design routes it through a helper.

**Journal reads.**

- Every journal read runs in the parent through `pg_platform::usn` (the
  bounded-memory plan's step 1.6): **`FSCTL_READ_UNPRIVILEGED_USN_JOURNAL`**, and the privileged `FSCTL_READ_USN_JOURNAL`
  only when the process is already elevated, gated by its `unpriv_selftest` (D37). The helper reads no journal
  (superseded 2026-12-02; that plan's §5 rejects an elevated helper for scanning). The unprivileged read is not on
  Microsoft Learn; it is declared in the SDK's `winioctl.h:11446`
  (10.0.26100.0, `CTL_CODE(9, 234, METHOD_NEITHER, ANY_ACCESS)` = `0x903AB`), and BuildXL uses it. Verified from an
  unelevated process on D: and E: (a prototype, not kept in the repo):
  - it works on a handle to the volume's **root directory** (`E:\`, `FILE_READ_ATTRIBUTES`,
    `FILE_FLAG_BACKUP_SEMANTICS`), and so does `FSCTL_QUERY_USN_JOURNAL`;
  - a handle to the volume device (`\\.\E:`) fails with error 1;
  - **names come back blank**; the file ref, parent ref, reason and attributes are present;
  - the start USN must be one the journal returned: a USN mid-record fails with 87;
  - the privileged `FSCTL_READ_USN_JOURNAL` fails unelevated with 5.

  The pass needs no names (the bounded-memory plan's step 3.9 and D37), so both reads feed the same code.

**The raw MFT read runs in a separate helper,** `pg-volume.exe`, the bin target of a new crate `crates/volume`
(`pg-volume`; decided 2026-12-02, replacing "`windows-sys` alone, no `pg-*` crate"):

- **The library** is `#![forbid(unsafe_code)]`: the parser (`record.rs`, `runs.rs`), the frame protocol
  (`protocol.rs`, shared by the helper and the parent), and the record sweep (`mft.rs`), written over an I/O trait, so all
  of it runs on images and fuzz input with no volume.
- **Its OS calls live in `pg-platform`,** as the repository requires (`tools/boundaries.py`: `windows_sys` and
  `cfg(windows)` only in `pg-platform`): the volume geometry (`FSCTL_GET_NTFS_VOLUME_DATA`), the unbuffered overlapped
  reads, the flush, the pipe server and client, the `ShellExecuteExW` launch, the PID checks, and
  the parent's `AccessCheck` against a descriptor (Access). A new module, `pg_platform::mft` (Windows only; every other
  OS returns Unsupported).
- **Its layer line** (`tools/crate-layers.txt`) is `volume: model platform spill`: it uses `pg-spill`'s ExtSort for the
  spills (Streaming) rather than a copy of it. It needs no `UNSAFE_CRATES` entry (`tools/test_ci_files.py`).
- The progress count is a plain counter the caller reads.

It is not `gallery.exe`, for three reasons:

- the app and the driver open, and would create, the catalog at start (the 2026-11-14 reason named the command line's
  `run_command`, since removed);
- Qt and FFmpeg DLLs would load elevated (`just deploy` puts them next to `gallery.exe`);
- an elevated UI can't receive drops from Explorer.

The media extensions come in the request (`pg_model::media` keeps the list). An elevated CLI runs the same code in-process.

**Launch:** `ShellExecuteExW` (`runas`, `SW_HIDE`).

- The parent's environment is not passed (verified: a variable set in the parent was empty in the elevated child), so
  everything comes in the request.
- A user who isn't an admin gets the walker for a full scan. A rescan with a valid journal cursor still gets a journal
  pass, run unprivileged by the parent, since every journal read is the parent's (the bounded-memory plan's step 3.9).
- On a machine that would prompt, the helper starts only for a scan the user asked for, or a journal resize the user
  accepted. Live following is the parent's, unelevated (a doorbell per root, then a journal pass), so it never prompts.

**The pipe (prototype, not in the tree).**

- The parent creates it with `FILE_FLAG_FIRST_PIPE_INSTANCE`, `PIPE_REJECT_REMOTE_CLIENTS`, `nMaxInstances` 1, a random
  128-bit name, and a DACL granting `FILE_GENERIC_READ | FILE_GENERIC_WRITE` to `<user SID>`, without `WRITE_DAC`.
- The elevated helper gets through that DACL when it runs as the same account (true here; a different admin account's
  elevation would be refused).
- Measured 2026-11-14 (`PipeFirstProbe2.cs` and `PipeFirstProbe.cs` in the session scratchpad, not in the repo):
  - a second create with the flag, instance limit not reached: `ERROR_ACCESS_DENIED` (5);
  - a second create with the limit reached: 231 (`ERROR_PIPE_BUSY`, the instance limit);
  - limit 1 without the flag: 231 (`PipeFirstProbe.cs`);
  - without the flag, a same-name create succeeds as another instance up to the limit;
  - a squatter created without the flag, then a flagged create at limit 2: refused with 5 (case C2).
- At limit 1, the design's limit, the limit alone refuses a second create. The flag refuses it whatever the limit, so it
  is a backstop.
- The DACL keeps other accounts out. A process running as the same user reaches the pipe whatever the DACL says, so the
  PID checks below are what refuse it.
- Each side checks the other: the helper checks `GetNamedPipeServerProcessId` against `--parent`, and the parent checks
  `GetNamedPipeClientProcessId` against the child's PID from `ShellExecuteExW` (`GetProcessId` on its handle). A
  connection from any other process is refused: the parent disconnects it and listens again, within a bounded connect
  wait. A declined UAC prompt or a helper that never starts ends the wait.
- The helper exits when the pipe breaks, and it waits on the parent's handle.
- Lifetime: one helper per app session, started on first need. Each launch gets its own pipe (a new random name and a new
  first instance), so no instance outlives its helper. The helper connects as a client, which needs no
  instance-creation right.

**Requests are closed:** `FullRead { volume, roots, extensions }` and `ResizeJournal { volume, max_size, alloc_delta }`
(the bounded-memory plan's Q-S6: a resize the user accepted, `FSCTL_CREATE_USN_JOURNAL`, keeping the journal ID). The
volume must be local NTFS. `roots` are the file IDs of the roots' directories on that volume (Unit of work; the parent
takes them unelevated); each `Folder` frame names its root. If `FSCTL_GET_NTFS_VOLUME_DATA` turns out to need
elevation (Which source), a third request, `VolumeSize { volume }`, answers `MftValidDataLength` and the record size,
and nothing else. `ReadJournal` and `Follow` are gone (2026-12-02): the parent reads the journal itself, on every
machine, so there is one path to test.

The helper sends every directory under the requested roots (the catalog keeps them all) and the media files in them,
and nothing else; directories outside them, NTFS's own metadata directories (`$Extend` and the system records), which
no listing returns, are not sent. Wire format: length-prefixed little-endian frames, 1 MiB writes; pipe backpressure is the pause. Each file frame
carries its values, attributes and reparse tag as its file record holds them (see The MFT read, Record sweep). Each
folder frame
carries the directory's security ID, and a `Descriptor { security_id, bytes }` frame carries each distinct security
descriptor once, before the first folder that names it (see Access). The parent applies the
same filter as the walker (the entry filter, `kept` in `crates/scan/src/walk.rs`, which step 2 moves to
`crates/scan/src/filter.rs`) and the walker's access rule (see Access), so the MFT and walk paths agree; the helper
applies no filter of its own.

**DLL planting is closed:** `pg-volume.exe` links with `/DEPENDENTLOADFLAG:0x800` (`LOAD_LIBRARY_SEARCH_SYSTEM32`; set in
`build.rs` as `cargo:rustc-link-arg-bin=pg-volume=/DEPENDENTLOADFLAG:0x800`, so no other target gets it). Its static
imports resolve only from System32, never from its own folder. The flag does not restrict run-time `LoadLibrary` calls,
so the helper must have none, and that is made structural (decided 2026-12-02): `pg-platform`'s run-time loader (the
`dll` module and its `libloading` dependency) becomes an optional feature, which the helper does not enable, so its
build contains no loader at all. Step 5's import-table test also asserts no `LoadLibrary*` or `LdrLoadDll` import.

**Known limit, flagged:** the exe itself in a user-writable folder could be replaced. On this machine, while silent
elevation is on, any process running as this administrator account can elevate without a prompt, so a replaced exe adds
nothing here. On a machine that prompts, it is live. Elsewhere it needs an install to an admin-only folder: out of scope
until there is an installer.

### The MFT read (in the helper)

**Measured 2026-11-01 on E: (elevated):**

- the MFT holds 99.99 GB of valid data at 1 KiB records (decimal; `fsutil` prints 93,12 GB, i.e. 93.12 GiB): ~97.6M
  records, in 78 extents (about 1.3 GB each on average), spread across the disk;
- in its first 2M records, 3.3% are directories, which extrapolates to **~3.2M folders**;
- an unbuffered sequential read of the MFT ran at **116 MB/s** (one 4 MiB read at a time, the first 2 GB): ~14 min for the
  whole MFT;
- 0 torn records in the first 2M, 128 attribute lists and 63 extension records per 2M.

**Measured 2026-12-02 (step 8, `crates/volume/examples/measure.rs`, elevated):**

| | C: (SATA SSD) | D: (NVMe) | E: (Exos HDD) |
|---|---|---|---|
| MFT records (valid data) | 5,782,272 (5.9 GB) | 17,652,224 (18.1 GB) | 98,196,736 (100.5 GB) |
| MFT runs | 35 | | 482 |
| record sweep, 2 in flight | 13.4 s (441 MB/s) | 27.5 s (658 MB/s) | 469 s = 7.8 min (214 MB/s) |
| directories | 827,945 | 225,391 | 587,166 (0.6% of the records) |
| index blocks in use | 2.31 GB, 292,682 runs | 0.51 GB, 63,696 runs | 35.73 GB, 935,822 runs |
| directories with a reparse entry | 31,568 | 0 | 2 |
| distinct descriptors in `$SDS` | 8,948 (7.25 MB) | 93 | 42 |
| directories denied to the unelevated user | 8,708 | 15 | 10 |

- On E:, 1 and 2 reads in flight run the record sweep at the same speed (238 and 233 MB/s on its first 8.2 GB): the
  disk streams either way. On C:, 2 in flight gained 12% (338 → 379 MB/s, one run each).
- The directory count does not follow the first 2M records' 3.3%: over the whole MFT it is 0.6%, so the tree on E: is
  587,166 directories, not ~3.2M.
- 0 torn records on any volume; extension records holding a directory's `$I30` allocation: 793 on C:, 1,904 on E:.
- The index is larger than estimated: 35.7 GB on E:, about 370 bytes a file (an entry per link, plus a DOS entry
  for a long name, in B-tree blocks kept part full). Reading it all (the index sweep, since dropped: The index is not
  read) took 29.1 min on E: at normal priority with 32 in flight (896,131 reads, 97.7M entries, no bad block), about
  5.1 ms a read at the low priority hint (about 76 min), 11.7 s on C: and 6.3 s on D:.

**Geometry:** `FSCTL_GET_NTFS_VOLUME_DATA`, offsets checked against live output: `BytesPerCluster` 0x2C,
`BytesPerFileRecordSegment` 0x30, `MftValidDataLength` 0x38, `MftStartLcn` 0x40. Record 0's unnamed `$DATA` runs give the
`$MFT`'s extents (78 on E: on 2026-11-01; 482 runs on 2026-12-02, which take record 0's attribute list: its `$DATA`
continues in extension records). The boot sector gives the same geometry without the file system (`pg_volume::boot`,
for a volume or an image read offline). The low 32 bits of `VolumeSerialNumber` equal `dwVolumeSerialNumber` (checked on D:, E:, F:
and G:).

**Consistency:**

1. Query the journal → U0.
2. `FlushFileBuffers` on a **separate, short-lived** volume handle opened `GENERIC_WRITE` (required by the call; a
   prototype took 939 ms on C:, one run). The reading handle stays read-only. The flush covers the index blocks as well
   as the records.
3. Read raw: the record sweep.
4. Store U0 as the journal cursor of each root the read covered (`usn_roots`, `docs/plans/BOUNDED_MEMORY_PLAN.md` step
   3.9); the journal pass from U0 replays what changed during the read.

The flush is needed because the MFT records of recent changes can sit dirty in the cache. Measured 2026-11-14 on C:: 8
rounds of 200 new files, read raw right after the files closed, before the flush: 0 to 28 of 200 records read as
`present` (the name on disk); the rest were `free`, `in-use-other-name` or `unreadable`, and the probe does not separate
a deleted name from a free record. After the flush: 200 of 200 `present` in every round; the flush took 149–190 ms.
Control: the same files with no flush and a 160 ms wait left the disk state unchanged in all 4 rounds. That excludes the
lazy writer for a 160 ms window only. A longer-wait control is not run (2026-12-02): the read always flushes, so no
decision depends on what the lazy writer does without it. Step 4's flush-consistency test is the one that matters.

**A record that can't be read is never a missing file.** That covers a fixup mismatch, a parse error, a read error, and
a parent cycle (none of the first three on C:, D: or E:, measured 2026-12-02). A record is read again after the pass;
if it still fails, it goes on the pass's **unknown** list, and the scan reports it as an error:

- a directory on the list can't be placed (its name and parent are in its record), so nothing whose parent chain
  reaches it is added, marked missing or unlinked: the catalog keeps that subtree as last recorded;
- a file record on the list names no folder, so it is matched by its reference: the catalog's row for that file ID
  keeps its links and values until a later pass reads it.
- The walker has the same rule. At `4e1ad4d`, `mark_missing` ran after folders that couldn't be listed and hid their files
  (`crates/ingest/src/scan.rs:203` counts the error, then `:239` runs `catalog.mark_missing` anyway). That bug is fixed:
  the walk passes its skip list (`Vec<Skip>`, each with a `SkipReason`: `Unreadable`, `Reparse` or `RefusedMount`;
  `crates/scan/src/walk.rs:601`, `:843`, `:894`) to `ScanLease::mark_missing(&self, skipped: &[Skip])`
  (`crates/catalog/src/roots.rs:232`, called at `walk.rs:1366`; the root and scan come from the lease), which leaves the
  files under unreadable folders and refused mounts alone. Open: step 2 adds the walker's unknown list to the scan's
  report and the MFT read's refs.

**An aborted read sweeps nothing.** A pass that is stopped, fails, or loses its helper (a crash or a broken pipe)
mid-stream commits no missing marks and no link removals. `mark_missing` runs only at the end of a complete pass, as
today (`crates/scan/src/lib.rs` module doc, `:41–42`; `crates/catalog/src/roots.rs:27`: an incomplete walk sweeps
nothing). Partial rows may be kept, since they are true. The journal cursor is not stored, so the next pass replays it.

**Reads:** `FILE_FLAG_NO_BUFFERING` with overlapped IO, 4 MiB sector-aligned chunks, 2 in flight, in extent order, for
the record sweep (2 in flight measured equal to 1 on the HDD, 12% faster on the SATA SSD), at normal IO priority.

**No low IO priority hint (user decision, 2026-12-02).** The per-handle hint
(`SetFileInformationByHandle(FileIoPriorityHintInfo, low)`) was measured: Windows issues a handle's low-priority reads
one at a time, whatever is in flight. On E:'s index runs (same slice, no other load) 1, 2 and 32 reads in flight at
low priority each took 143–148 s, while at normal priority 2 took 108 s, 8 took 72 s and 32 took 55 s; on C:, 31 s
against 11.7 s. The record sweep's large sequential reads were not affected (C:: 441 MB/s low, 357–451 MB/s normal,
within the run-to-run spread). With only the record sweep left, the hint would buy little yielding for a read the user
started and waits for, so it is not used. (Its buffer must be 8-byte aligned, or the call fails with
`ERROR_NOACCESS`; recorded in case it comes back.)

**Parser: our own, pure safe Rust** (no `unsafe`; the input is untrusted data handled by an elevated process). The crates
don't fit: `mft` 0.9.1 gives each `MftEntry` its own `Vec<u8>`, an allocation per record, so it is kept as a
dev-dependency oracle on captured records; `ntfs` reads every record through `Read + Seek` (`Ntfs::file(fs,
record_number)`).

**The record sweep.** Every record in use is parsed (layout checked by a prototype on C: and E:, and by step 3's
parser against the `mft` crate):

- fixups; the in-use and directory flags; the sequence number; the base reference;
- `$FILE_NAME`, every one: parent +0, name length +64, namespace +65, name +66. Keep POSIX (0), Win32 (1) and Win32+DOS
  (3); skip DOS (2). `CreateHardLink` made POSIX names in the measurement: a link was namespace 0. A directory's names
  build the tree; a file's are its links, one per name;
- `$STANDARD_INFORMATION`: the creation time (+0x00), the last write time (+0x08) and the file attributes (+0x20) of a
  file; the security ID (+0x34, NTFS 3.0 and later) of a directory, for the access check (Access). A record with its own
  `$SECURITY_DESCRIPTOR` attribute has its descriptor sent with it. That is not only a volume from before NTFS 3.0: the
  root directory (record 5) has security ID 0 and its own descriptor on C:, D: and E: (measured 2026-12-02), so the
  rule is taken whenever the ID is 0;
- the unnamed `$DATA` of a file: its size, the value's length when resident, else the real size of the segment that
  starts at VCN 0 (which may be in an extension record). A WOF file's unnamed `$DATA` holds its logical length (WOF,
  below);
- `$REPARSE_POINT`: the tag (a reparse folder is not descended, as in the walk; a reparse file goes through the
  filter, Entry filter).

A file is sent once per link, with the same values on each: the record holds one set, where the index keeps a copy per
link (Hard links). The directory flag in the record header gives the listing's `FILE_ATTRIBUTE_DIRECTORY`; the bits of
`$STANDARD_INFORMATION`'s attributes at or above `0x1000_0000` are NTFS's own, never listed, and are cleared.

The record sweep also reads `$Secure`'s `$SDS` stream (record 9, through its data runs, with the same unbuffered reads),
which holds each distinct security descriptor once, keyed by security ID: 7.25 MB and 8,948 descriptors on C:, 0.28 MB
and 93 on D:, 0.27 MB and 42 on E:. On C: the stream continues in an extension record, named by record 9's attribute
list, so `$Secure` is the one file whose attribute list the read follows (`pg_volume::mft::Mft::attribute_runs`).

Extension records are merged into their base (Streaming): they hold a file's further names and the rest of its
attributes, its unnamed `$DATA` among them. Attribute lists are not read (but `$MFT`'s own, at the start, and
`$Secure`'s), since every extension record names its base.

**The index is not read (decided 2026-12-02).** A listing returns the directory index's copy of each file's values;
the record holds the file's own. Every index entry of C: and D: was compared with its file's records (`measure
compare`, `crates/volume/examples/measure.rs`, 2026-12-02; the record sweep, then every index block in use and every
`$INDEX_ROOT`):

| | C: (system) | D: (data) |
|---|---|---|
| entries compared (DOS names left out) | 5,385,990 | 2,060,809 |
| names and parents: records whose `$FILE_NAME`s equal their index entries | all (13 changed during the read) | all |
| file entries whose values differ, NTFS's own files and changes during the read left out | 526 of 4,557,708 | 6 of 1,835,295 |
| … of them with several links | 286 of 3,601,137 | 0 of 88,067 |
| directories whose mtime differs (not recorded: `folders` has no mtime) | 972 | 4,236 |

Each difference was classed by the record's change time (`$STANDARD_INFORMATION` +0x10) against the entry's: in every
class the index copy lags the record. The entry was copied before the record last changed (stale for minutes to over
30 days; edits through another link, archive bits cleared by a backup through one link), or a program set the file's
times back after the copy (installers, `git`), or the copy still holds size 0 from the file's creation. File entries
changed during the read: 24 on C:, none on D:. NTFS's own files (records below 24) keep zeros in their entries and are not
library files.

So the MFT read takes the records' values, the file's own, and reads no index: on E: that saves 29.1 min (the index's
35.7 GB in 896,131 random reads) after the MFT's 7.8 min. The cost is deviation J-g of the bounded-memory plan: the
first relist of a stale file's folder (a journal pass or a walk) records the listing's copy, once. Step 3's index
parser (`index.rs`), its index captures and the `index`, `compare` and `dir` subcommands of `measure.rs` were removed
after the decision (2026-12-02), since nothing reads an index any more. They were never committed: the code that took
these measurements existed only in the working tree of that session (and a copy outside the repository).

**Reparse files take their attributes and tag from a live listing (decided 2026-12-02; re-based on the records the
same day).** A filter can change what a listing shows of a reparse point: WOF hides its reparse point from enumeration
(see WOF below), so the walk sees a WOF file as a plain file, while its record carries `$REPARSE_POINT` and the
attribute. Rather than keep a list of the tags each filter hides (WOF `0x80000017` measured, dedup `0x80000013` likely,
others unknown), the parent makes agreement hold by construction: when a directory holds a link of any file whose record
has `$REPARSE_POINT`, the parent lists that directory live, with the walker's own lister as the unelevated user, and
takes every entry's attributes and tag from the listing (a listing carries the tag in `EaSize`: measured 2026-12-02 on
Dropbox's placeholders, `0x9000E01A` on folders and `0x9000601A` on files). The filter then decides what the walk
would, whatever the filter driver; the values stay the records'. Step 4's differential test still runs, as the check.
How many directories (counted 2026-12-02 from their index entries with the reparse attribute): none on D:, 2 on E:, and
31,568 of C:'s 827,945 (the system volume: WOF-compressed system files, app packages).

**Access: the client's view.** The walk runs as the unelevated user, so it never lists a folder that user may not list:
the folder is recorded as failed and not descended, and its files are not marked missing. The MFT read runs elevated, so
the parent applies the same rule, **from the security descriptors, with no I/O per directory (decided 2026-12-02).**

- **Why not open each directory.** The 2026-11-25 design opened each directory by ID as the user and made one listing
  call. Each open makes NTFS read that directory's file record through its own cache, and the helper's unbuffered read
  left none of them there, so every open is a random read: on E:, 587,166 of them, about one seek per directory on the
  Exos HDD, which is the cost a walk pays and the MFT read exists to avoid.
- **The check.** NTFS keeps each distinct descriptor once, in `$Secure:$SDS`, and each record's `$STANDARD_INFORMATION`
  names its descriptor by security ID. The helper sends each directory's security ID and each distinct descriptor once
  (measured 2026-12-02: 8,948 descriptors on C:, 93 on D:, 42 on E:; the directories use 1,622, 18 and 12 of them). The
  check takes 1.3–4.2 µs a descriptor (`pg_platform::mft::AccessChecker`, step 3), 13 ms for all of C:'s, and denied
  8,708 directories on C:, 15 on D: and 10 on E: to the unelevated user. The parent duplicates its own
  unelevated token as an impersonation token and runs `AccessCheck(descriptor, token, FILE_LIST_DIRECTORY)` with the file
  generic mapping, once per security ID, cached. That is the check the kernel makes when the walk opens the folder: the
  stored descriptor already holds the inherited entries and the integrity label. A token with SeBackupPrivilege enabled
  would be granted regardless; the parent's unelevated token has it disabled, and the check reads that from the token.
- **What it cannot see:** a filter driver that refuses an open the descriptor allows. Step 4's differential test is the
  guard; a disagreement there is settled against the walk.
- If the check denies, the directory is treated as the walk treats it: recorded as a failed folder, its subtree dropped,
  and its path on the scan's skip list, so nothing under it is marked missing.
- Traverse: the check is per directory, as the walk's open is while SeChangeNotifyPrivilege is enabled (bypass traverse
  checking, on for every user by default). A token without it enabled takes the walk instead of the MFT read (decided
  2026-12-02; Unit of work), so the two sources never disagree on a folder reached only through a folder the user may
  not traverse. The source choice reads the privilege from the parent's token. (The previous text said the
  bounded-memory plan's ladder already requires the privilege; it does not: its `access_projection` only hashes the
  privilege's state, step 1.6.) Evaluating each ancestor's traverse right as well was weighed and not taken: it would
  serve only a token that lacks a privilege every account holds by default.
- `first_call` (`pg_platform::usn`, the bounded-memory plan's step 1.6) stays the journal pass's check for the few
  folders it relists; the MFT read does not use it, and step 4 no longer waits for it.
- The helper sends everything and checks nothing; the elevated process makes no access decision.

**Tree:** directories by record number → `(parent, sequence, name, security ID, reparse tag)`: 587,166 on E: (measured
2026-12-02), tens of MB. A name's parent reference is matched to the directory's record, sequence included; a mismatch
means the name is stale, and its record goes on the unknown list. Each directory's place is memoized. **Cycles** in the
parent chain are detected; those records go on the unknown list, not dropped, so nothing under them is marked missing.

**Streaming (decided 2026-12-02, with the values from the records).** A file's record can come before its folder's in
the MFT, and its further names and its `$DATA` can be in extension records before or after its base. So the sweep
writes rows, and sends files once it has read every record:

- the tree (above);
- a **link row** `(base record, parent, name)` for each kept name of a file, from its base and extension records. A name
  is kept when its extension is a media extension (from the request), as the walk's filter would keep it;
- a **value row** `(record, sequence, size, mtime, creation time, attributes, reparse tag)` for each base file record
  with a kept name or an attribute list (its kept names may be in extension records), and a size row from an
  extension record that holds the unnamed `$DATA`'s first segment.

After the sweep, every directory takes its root from its ancestors (memoized; a directory under no requested root is
dropped, and so are the links in it), the link rows are sorted by record and joined with the value rows (a value row
with no link row is dropped), and the directories and the joined links are sorted by (root, directory record) and
merged: root by root, every directory is sent as `Folder { dir_ref, rel_path, root }`, followed by its `File`s, so
each root's scan is whole before the next begins (Catalog).
That also groups each folder's files for `ScanWriter`'s set-based inserts. The 2026-11-14 design's deferral budget
(unresolved files waiting up to 512 MiB, overflowing chunks read again) is not needed: nothing is read twice. Under the
bounded-memory plan's rule (no structure grows with the library), the tree spills past a fixed size to an on-disk table
keyed by record number, and the rows are sorted through `pg-spill`'s ExtSort (`crates/spill/src/extsort.rs`,
`docs/plans/BOUNDED_MEMORY_PLAN.md` D14). `pg-volume` depends on `pg-spill` for both.

**Progress (decided 2026-12-02; re-based on the records the same day):** the read has two phases: the record sweep (on
E:, the MFT's 100.5 GB in 7.8 min, measured 2026-12-02), then sending the files, which the catalog's writes bound.
`PassPhase` (`crates/model/src/progress.rs:73`), whose only scan variant is `Scan { folder }`, gains
`VolumeRead { volume, part }` with `part` `Records` or `Files`. The first counts records read against
`MftValidDataLength / record size`; the second counts links sent against the joined links, known when the sweep ends.
`pg-scan` begins each phase through `Control::begin(phase, total)` (`crates/jobs/src/control.rs:617`). A probe walk
(Which source) shows as the walk's own `Scan { folder }` phase; when it is stopped for the read, the read's phases
begin after it, so the bar restarts once, at most a tenth of the read's time in.

### Entry filter, reparse points and hard links

The filter moves to a module of its own, `crates/scan/src/filter.rs`, so the walk and the MFT read's consumer share it
(today it is `Kept`/`kept` in `crates/scan/src/walk.rs:149–174`, with the skipped names in `crates/scan/src/skip.rs`;
`crates/scan/src/listing.rs` already exists and holds the `Listing` trait, not the filter).

**Reparse points.**

- Skip name surrogates: `IsReparseTagNameSurrogate`, bit 29. That covers mount points `0xA0000003`, symlinks `0xA000000C`
  and WSL links `0xA000001D`.
- The cloud tags (`0x9000001A`, with the provider index in bits 12–15), WOF `0x80000017` and dedup `0x80000013` are not
  surrogates, so this rule keeps them. The cloud rule (below) excludes the cloud tags.
- Keep the other reparse files as plain files (WOF, dedup, and any tag not a surrogate and not cloud), but skip ones not
  local (`OFFLINE`, `RECALL_ON_DATA_ACCESS`). That is not in the tree, and today's rule loses files for it: a
  deduplicated photo shows the reparse attribute in a listing, and the walk adds no new reparse file (below), so a
  photo on a dedup volume is never added. The keep rule fixes that (step 2).
- The tag is **not** read yet. The walker takes only the reparse attribute (`crates/platform/src/dir.rs:625`, into
  `Entry::reparse`, `crates/platform/src/dir/listing.rs:14`). MS-FSCC `FileIdBothDirectoryInformation` carries the tag in
  `EaSize` when the reparse attribute is set (measured 2026-12-02 on Dropbox's placeholders, Cloud folders); nothing
  reads it. The MFT read takes a reparse file's tag from a live listing of its folder (The MFT read, Reparse files).
- The reparse branch is `crates/scan/src/walk.rs:836–850` (checked 2026-12-02): a reparse folder is not descended (it
  goes on the skip list as `SkipReason::Reparse`), and a reparse file gets a row only if it already has one, so a new
  placeholder is not added. The name-surrogate filter is not in the tree.

**WOF (measured 2026-11-14).** `C:\Windows\System32\notepad.exe` has the WOF tag `0x80000017`, the named `$DATA`
`WofCompressedData`, and an unnamed `$DATA` in extension record `0x1516D`, non-resident, with a real size of 200704, which
is the logical length. A WOF file made from a scratch copy with `FSCTL_SET_EXTERNAL_BACKING` (`WOF_PROVIDER_FILE`,
`FILE_PROVIDER_COMPRESSION_XPRESS8K` = 2, per `winioctl.h`) has the same shape: tag `0x80000017`, real size equal to the
logical length, `WofCompressedData` present, and the content's SHA-256 unchanged. `compact /EXE` refused every file type
and algorithm tried.

The WOF filter hides the reparse point from directory enumeration, `GetFileAttributes` and `fsutil reparsepoint query`.
So the listing can't see WOF. `fsutil file layout` still shows the reparse attribute, a 24-byte `$REPARSE_POINT` and the
`WofCompressedData` stream, so a raw read sees it. Since the walk can't, the MFT read takes a reparse file's attributes
from a live listing of its folder (The MFT read, Reparse files), and both record a WOF file as a plain file with its
logical length: the walk from its index entry, the MFT read from its unnamed `$DATA`.

**Hard links are modelled, not collapsed.** Every name of a file under a root is a link (see Catalog). A hard-linked photo
appears in each of its folders, as in Explorer; ratings and analysis stay per file. Every pass, journal passes included,
has a `scans` row, and a link not seen by a full pass is gone, or kept as missing when it was its file's last (seen: in
the pass's seen set, see `ScanWriter` under Catalog; the rule is `mark_missing` there). A listing's size and mtime can
be stale for a hard-linked file, as the walker section says. The walk and the journal pass record them as the index
holds them, per link (value truth), and that staleness is the bounded-memory plan's deviation J-a. The MFT read gives
every link of a file its record's values, which the per-link rule (Catalog, Values per link) then keeps as the file's
while any link holds them (J-g).

**`FileId == 0`** makes its folder unreadable, as in the tree today: `kept` gives `Kept::NoId`
(`crates/scan/src/walk.rs:152–153`), the folder is unreadable (`:207–208` in the validate pass, `:1141–1143` in the
relist), and `unreadable()` counts it in `ScanStats::errors` (`:591`). The Z: result above shows the rule holds on
FAT32 too.

### Cloud folders (decided 2026-11-13)

**Decision: cloud placeholders are excluded from the library** (re-scoped 2026-12-02). The reason is that reading a
placeholder downloads it. So what is excluded is exactly what can be a placeholder: the Cloud Files sync roots the OS
has registered, and any entry with the cloud tag. A folder that a sync client keeps as ordinary local files (OneDrive
or Dropbox without placeholders) is not excluded: its files are real, and reading them downloads nothing.

**Measured 2026-12-02 on this machine** (`GetCurrentSyncRoots` from Windows PowerShell, the `SyncRootManager` registry
key, and a `FileIdBothDirectoryInfo` listing):

- one registered sync root, Dropbox (`C:\Users\Torres\Dropbox`); the registry agrees;
- `C:\Users\Torres\OneDrive` is not registered, and holds plain folders and files (`0x10`, `0x21`): OneDrive is not
  syncing with placeholders here, so the folder is ordinary local files;
- the Dropbox root itself is not a reparse point (`0x100031`: read-only, directory, archive, unpinned); its entries are:
  folders `0x430` with tag `0x9000E01A`, files `0x420` with `0x9000601A`, unpinned ones with `0x100000` added. Both tags
  match `tag & !0xF000 == 0x9000001A` (the provider field differs), and **a listing carries the tag in `EaSize`**;
- **a hydrated placeholder keeps the reparse attribute**: `0x420` is reparse with neither `OFFLINE` nor
  `RECALL_ON_DATA_ACCESS` set, a file whose content is local.

The rules:

- **Classification by the tag.** The listing reads the tag from `EaSize` of `FILE_ID_BOTH_DIR_INFO` when the reparse
  attribute is set (today `platform/src/dir.rs` keeps only the bool). An entry is a cloud entry when
  `tag & !0x0000F000 == 0x9000001A` (the Cloud Files tags, `IO_REPARSE_TAG_CLOUD`), hydrated or not.
- **Excluded from the walk.** A cloud file is not added and gets no row. A cloud folder is not descended. The scan reports
  them as "cloud" (for example "N cloud files excluded"), apart from links and junctions, which get their own count. The
  message no longer says "indexed."
- **The sync roots are a path check, from the OS's list.** A sync root itself is not a reparse point (Dropbox's root
  above), so the tag can't exclude it.
  - **The source:** `StorageProviderSyncRootManager::GetCurrentSyncRoots` (WinRT, through the `windows` crate in
    `pg-platform`), the sync roots registered for the user by every Cloud Files provider, each with its path. A
    placeholder can only exist under one, so the list is the whole set. Where the list can't be read (the call failing),
    the tag rule alone still excludes every placeholder entry.
  - Refuse adding a root inside a sync root, with a message.
- **The walk skips them too.** A root above a sync root (the profile, say) still reaches it, since it is not a reparse
  point. So the walk also skips any directory whose path is a registered sync root (the list, read at scan time).
  Before step 1 that is a full-path comparison; after it, the volume-relative form of the same folder. Decided
  2026-12-02 with the rest (it was unconfirmed before).
- **The catalog folder's caution is a different question, and keeps its own list.** `pg_platform::dir::sync_folder`
  (`crates/platform/src/dir.rs:188`) warns when the catalog folder is inside a sync folder (`crates/app/src/app.rs`):
  there the question is "does a sync client rewrite files here?", true of every sync folder, placeholders or not. So it
  keeps its environment list (`OneDrive`, `OneDriveConsumer`, `OneDriveCommercial`, `%USERPROFILE%\Dropbox`) and adds
  the registered sync roots to it (a union), while the library uses the registered roots and the tag only.
- **Not decided here:** rows already indexed under a cloud folder stay as they are.
- **Tests:** the scan's fake listing (`crates/scan/src/fake.rs`, whose `TreeEntry` has only `reparse: bool` today)
  gets cloud, symlink and junction tags, and the reparse cases in `crates/scan/src/tests.rs` (beside
  `a_reparse_file_keeps_its_row_and_gets_no_content`) check the counts. The sync-root refusal and walk skip are unit
  tests with a fake sync-root list (the list behind a trait, as `sync_folder` takes its environment today); a folder of
  plain files under an unregistered sync client's path is scanned; `sync_folder`'s union is a unit test with a fake
  environment and a fake list (its test pattern exists, `dir.rs:1100`). A real-placeholder check runs on this machine's
  Dropbox folder (an ignored test, not in CI): its folders and files are excluded by tag and by root. These tests are
  new work in step 2.

### Catalog

**Re-based 2026-11-25; revalidated 2026-12-02.** The user decided the model below: **a row per link** (the `links` table)
and **volume-relative paths** (the `volumes` table; drive letters are never stored). What changed around it:

- **No migrations.** The migration chain was baked into one baseline (`crates/catalog/src/baseline.sql`;
  `BASELINE_SCHEMA = 1` and `MIGRATIONS` empty in `crates/catalog/src/schema.rs`), and the baseline is edited in place
  until the first release (`RELEASED` empty, `crates/catalog/src/classify.rs`). There is no back-compat
  (`docs/plans/HEADLESS_SESSION_PLAN.md`). So every schema change below is an edit to `baseline.sql`, and a catalog of
  the earlier layout takes `classify`'s `RebuildCarry`: the rebuild makes a fresh catalog and carries the old rows into
  it. The table-rebuild machinery of the 2026-11-14 design (a `Step::Rebuild` run as SQLite's twelve steps) is moot,
  and its text is removed from this plan (it is in git at `ae108879`); `bring_to` has since gained the foreign-keys-off
  handling it asked for anyway (`Migration { rebuilds_tables }`, the `ForeignKeysOff` guard, `schema.rs`), for after
  the first release. What still applies is below: the carry's conversions and the column defaults.
- **The order of the schema changes, as they landed.** `docs/plans/CATALOG_SIZE_PLAN.md` Phase 2 has landed (its Status:
  Phases 1 and 2 built): `volumes(id, serial UNIQUE)`, `mfolders(id, key UNIQUE)`, `folders.mid`, `files.mid`, and
  `files_mn ON files(mid, missing, path_name_key(name))`. `docs/plans/BOUNDED_MEMORY_PLAN.md` Phase 2 is largely built
  ahead of this plan's step 1 (its ledger: 2.1 partial, 2.2, 2.4 and 2.6 built), and its ledger lists this step 1 as
  what blocks the links parts of its §2.1, §3.4, Phase 7 and §1.3. So step 1 lands on the bounded-memory schema as it
  stands and moves to `links` what that plan keeps per name on `files` (below). If that plan's `files.name_key` (2.1,
  open) lands first, it moves to `links` with the name.
- **Journal state is per root,** in the bounded-memory plan's `usn_roots`, not in `volumes` (the note at the top).
- **The journal pass's per-directory state** is the bounded-memory plan's `folder_journal(folder_id PK → folders, state,
  error, entries, media, reparse_files, counted, wkey)` (its §2.1; the 2026-11-07 `usn_dirs` mirror re-based), a
  NOT_CARRIED side table of `folders`, since `folders` now has a row for every directory (below).

**The carry's conversions:**

- `links`: one per old file row, from its `folder_id`, `mid`, `name` and `ext` (and `name_key` where it exists), with
  the file's `size`, `mtime` and `created` as the link's values and its `missing` as the link's;
- `volumes`: from the old serials (as today), `guid_path` and `label` empty until the volume's first mount resolution;
- `folders` and `roots`: the volume and the path inside it, from the old full path;
- `folder_failures.path` and `scans.root`: likewise;
- `content_gen`: 1 for every carried file (its analysis records the same generation, so nothing is re-imported);
- `own_usn` and `own_from` are added in step 6, not here.

**How the carry converts (revalidated 2026-12-02).** The rebuild (`crates/catalog/src/rebuild.rs`) is a phased,
resumable copy into a fresh baseline file (`copy`, `copy_batches`, `index`, `verify`, `derive`). It copies by table and
column through `carry_columns` and `converted`, which already make `volumes` from the old serials, `files.mid`, and the
ext and kind codes, and special-case `folders` and `folder_failures`; Rust steps run after the rows (`copy:convert`).

- The conversions above go there: the per-column ones in `converted`, and `links` as a table-level conversion from the
  old `files`. Each checks the old shape by its columns, so a catalog already in the new layout copies plainly.
- **A new NOT NULL column is filled by its conversion, never by a default.** A default would hide a missing conversion.
  Without one, the copy fails and `rebuild()` records `Carried::Nothing`: an empty catalog, the rows only in `.replaced`
  (`an_earlier_layout_is_moved_aside_and_a_new_catalog_is_made`, `crates/catalog/src/lifecycle.rs`, shows that failure
  with `analysis.rotation`). The carry test is what catches it.
- **`CARRIED` gains `links`;** `carried_is_every_table_of_the_current_schema` (`schema.rs`) enforces it.
- **Derived state is recomputed, not carried:** the `counts` row and `folders.present` (the rebuild's `derive` phase),
  now from links.
- **The carry test carries rows.** It builds a catalog of the layout before the split with at least one row in each
  table (two links of one file, a missing file, a folder failure, a scans row, a notice included), rebuilds it, and
  checks that every row arrives converted, every child row of `files`, `roots` and `folders` is kept, and the derived
  counters equal a recount.

**The column defaults (decided 2026-12-02).** `files` keeps column defaults today (`pending` 1, `seq` and `changed` 0,
`missing`, `unpaired` and the rest 0). The writer sets `pending`, `seq`, `changed` and `content_gen` on every row it
inserts (ScanWriter, below). Those four lose their defaults on `files`, and `links` is made without defaults on the
values its writer computes, so an INSERT that leaves one out fails at the write instead of storing a wrong stamp. The
catalog's fixtures (`crates/catalog/src/fixture.rs`) and the tests' inserts set them explicitly.

The rebuild runs only when a catalog's schema differs from this build's. Existing catalogs keep their rows (the user's
catalog included), through the rebuild.

**Volumes of the old rows.**

- `roots`: the volume their files store, matched by path, so a re-lettered drive keeps its identity. A root with no files
  takes its current volume through the volume APIs (no file reads), and stays NULL until that volume is mounted. On a
  build without those APIs, the fallback is NULL.
- `folders` keep their ids, since `links` point at them. A folder takes the volume its files store, else its root's. A
  folder with neither stays NULL until a scan, and paths resolve once its volume is set. Its `file_ref` and `parent_id` are
  NULL until the next scan of its root fills them in.

**Volume identity: the 64-bit NTFS serial. Done, storage included.** The serial is read as 64 bits (`FILE_ID_INFO`, in
`Dir::volume`, `crates/platform/src/dir.rs:508–520`) and carried as `FileIdentity::volume: u64`
(`crates/model/src/ids.rs:66`). Measured on C: 2026-11-14: `FileIdInfo` gives the 64-bit serial `2cac2355ac2318ba`, whose
low half is `vol`. The low 32 bits equal `dwVolumeSerialNumber` on four volumes (`fsutil` vs `vol`).
`FSCTL_GET_NTFS_VOLUME_DATA` in the helper gives the same value. `docs/plans/CATALOG_SIZE_PLAN.md`'s D8 has landed: it
interns the volume as `volumes(id INTEGER PRIMARY KEY, serial INTEGER NOT NULL UNIQUE)` with `files.volume` its id, and
the serial stored signed (`identity_to_sql`, `crates/catalog/src/convert.rs:19`, `cast_signed`). This step extends that
table (below). Clones still copy the serial, so the duplicate refusal stays.

**Paths relative to their volume; the drive letter is never stored.**

- `folders.path` and `folders.path_key` become the path inside the volume (spelling and key), and `roots` becomes
  `(volume, rel_path)`. The merged folder key (`mfolders.key`, `PathRules::folder_key`) is drive-free already.
- `volumes` keeps the GUID path. Where each volume is mounted now is resolved at start, at each run, and on device arrival
  or removal (`WM_DEVICECHANGE`; `GetVolumePathNamesForVolumeNameW`).
- A full path is the current mount + `rel_path` + name, built in one place: an SQL function `pg_path(volume, rel_path,
  name)` over a process-wide mount table, registered in `pg_query::register_functions` (`crates/query/src/lib.rs:463`).
  That has one caller, `pg_catalog::schema::register` (`crates/catalog/src/schema.rs:363`), which every catalog connection
  runs: `Catalog::prepare` and `Catalog::open` (`crates/catalog/src/open.rs:48`, `:67`), the read-only connections
  (`core.rs`), `bring_to`, the rebuild's building connection (`open_building`, `rebuild.rs`, which attaches the old
  catalog as `carried` in `copy`), and the fixtures. Full paths are built in Rust today, not in SQL: no `|| '\' ||`
  concatenation exists in the tree (checked 2026-12-02), so `pg_path` replaces the Rust joins. The call sites are listed
  by grep at the start of step 1.
- **The thumbnail cache needs no `pg_path`** (revalidated 2026-12-02). No thumbnail-cache connection attaches the catalog
  any more (`crates/thumbs/src/pending.rs`: "No file is attached to the other"), and the catalog's `thumb_sources` reads
  run on catalog connections (`crates/catalog/src/work.rs`), which `register` covers. So the 2026-11-14 decision that
  `pg-thumbcache` depends on `pg-query` and registers `pg_path` is dropped.
- **Decided:** the mount table lives in `pg-platform`, which calls the mount APIs. `pg-query` depends on `pg-platform` and
  owns `pg_path` (its layer line in `tools/crate-layers.txt` becomes `query: model platform`). `pg-platform` depends only
  on `pg-model`, so the graph stays acyclic.
- `file_by_path` (`crates/catalog/src/lookup.rs:162`; it resolves through `files_mn` by merged key and name key, and its
  callers are tests) resolves a full path to `(volume, rel_path)` first.
- Roots by `(volume, rel_path)`: `Catalog::roots`, `add_root` and `remove_root` (`crates/catalog/src/roots.rs:74`, `:122`,
  `:149`). `is_under` (`PathRules::is_under`, `crates/model/src/rules.rs:356`) has these users:
  `crates/catalog/src/roots.rs:131`, `:134`, `:182`; `crates/catalog/src/types.rs:124`; `crates/catalog/src/removal.rs:232`,
  `:292`, `:490`, `:518`, `:552`, `:568`; `crates/catalog/src/subtree.rs:537`; `crates/crop/src/lib.rs:182`, `:194`;
  `crates/library/src/coordinator.rs:347–352`, `:833`; `crates/library/src/passes.rs:192`. The library panel in the app
  (`crates/desktop/src/library.rs`, over `crates/app/src/library.rs`) shows roots with their current letter.
- **The folder tree's drive marks.** Each node carries one bit per drive *letter* it is on. Today the mechanism is
  `anchors: u64` in `crates/model/src/tree.rs:30`: one bit per anchor (a drive root) by its rank in text order, and the
  64th and later anchors share bit 63 (`bit()`, `tree.rs:72–75`). The rows come from `crates/catalog/src/browse/read/tree.rs`. The
  new unit is the volume, so the bits become the node's volumes, shown by current letter or, when offline, by volume label.
  Keep `u64` and the shared-bit rule: a `u32` would cut the capacity to 32 and drop the rule.
- **Offline volumes.** A volume that isn't mounted is **offline**: its files show as unavailable, not missing, and come back
  as they were when it returns, under whatever letter. In the app, the grid and viewer show cached thumbnails with an
  "offline" mark, opening the original says the drive is offline, and the import, borders, thumbnail and writeback passes
  skip it (writes stay queued).
- The merge that drops the drive letter is `PathRules::merge` (`crates/model/src/rules.rs:198`, "its anchor dropped"). Its
  stored form is `PathRules::join_merged` (`rules.rs:204`), with the `Merged` type at `:62` and the tests at `:562–600`.
  Folder keys (`PathRules::folder_key`, `mfolders.key`) don't change. Besides `folders` and `roots`, two tables store full
  paths, with their letters:
  - `folder_failures.path` (`baseline.sql:182`; its unique key is `path_key`, `:183`);
  - `scans.root` (`baseline.sql:11`).

  Both are converted with the rest (the carry's conversions). `session` is a singleton row of the shown folder, query and
  sort (`baseline.sql:149–155`), and `views.folder` a merged path (`baseline.sql:98`), so neither stores a letter.

**Folders are a tree.** `parent_id` + `name` are the truth. `rel_path` (the volume-relative `path` and `path_key`) is
derived and kept indexed for `under_root!` range queries. `move_folder` changes one `parent_id`/`name`, then rewrites the
derived `path`, `path_key` and `mid` of the folders under it, one statement each; their links' `mid` follows through the
`(folder_id, mid)` foreign key's `ON UPDATE CASCADE` (as `files.mid` does today, `baseline.sql:316`). Order needs no
rewrite of its own: the grid orders by `(mfolders.key, name key, id)`, and `PathRules::order_key` and the `order_key`
column are gone (the catalog-size plan's key replaced them; `docs/plans/BOUNDED_MEMORY_PLAN.md` Q-N3). There is no
`pg_order_key`.

**`folders`: a row for every directory under a root.** Step 1 keeps today's rule (a row only for a folder that holds media:
`ScanWriter` makes the folder row with the first file written into it, `crates/catalog/src/writers.rs`); every directory
comes with step 2's walker and step 4's MFT read. The key is `volume`, `file_ref`, `parent_id`, with
`UNIQUE(volume, file_ref)`.

- A rename or move is always found by ref → **`Catalog::move_folder(old, new)`**, which rewrites the derived paths and
  merged folders under it.
- Uniqueness is `UNIQUE(parent_id, name)` and the derived `UNIQUE(volume, path_key)` (today `folders_path_key`, on
  `path_key` alone, `baseline.sql:357`). A stale row already at the new place is merged first.
- The tree in the UI is unaffected: its counts come from present links, so folders without media still don't show.
  Today it groups `files` (`FOLDER_COUNTS`, `crates/catalog/src/browse/read/tree.rs:10`); the bounded-memory plan's
  §2.1 moves it to `folders.present` (the column and its triggers exist, the read does not yet use it), which counts
  present links once step 1 lands (below).
- **The journal pass's per-directory state** lives beside it: the bounded-memory plan's `folder_journal` (Catalog, at
  the top of this section). That plan's 2026-11-07 reason for a separate mirror ("folder rows are created lazily, so
  they cannot carry directory identity") no longer holds once this rule lands.
- **Cost at scale:** a row per directory, not per media folder. On E: that is 587,166 rows (measured 2026-12-02; the
  ~3.2M once extrapolated from the first 2M records does not hold) against today's 334, about
  100-150 B each with the identity and path indexes; at 1B files and 10-50M directories, 1-7 GB. A first scan writes them
  once; a rescan writes only the changes.

**Identity and location split.**

- `files` keeps identity (`volume`, `file_ref`, `created`), `size`, `mtime`, `kind`, `missing`, `pending`, `seq`,
  `changed`, `unpaired`, `turns` and the rest of the per-file state, and the per-file data (analysis, ratings, writes).
- A new **`links(id, file_id, folder_id, mid, name, ext, size, mtime, ctime, missing)`** (revalidated 2026-12-02 against
  the catalog-size layout), `UNIQUE(folder_id, name)` on the exact name bytes (an NTFS folder can hold two names that
  differ only in case, through POSIX-namespace links), `FOREIGN KEY(folder_id, mid) REFERENCES folders(id, mid) ON
  UPDATE CASCADE` (as `files` has it today), and `file_id` referencing `files` with `ON DELETE CASCADE`. It takes
  `folder_id`, `mid`, `name` and `ext` off `files`.
  - **Indexes move with them:** `files_mn` (`mid, missing, path_name_key(name)`, the grid's order and the name lookup)
    becomes `links_mn`, and `files_fm` (`folder_id, mid, missing`) becomes `links_fm`; `links_file` on `file_id` is new.
    `files_identity` and `files_present_order` (by identity) stay on `files`. `files_unpaired`, keyed on `folder_id`
    today (`baseline.sql:411`, for `unpaired_with_data`, `crates/catalog/src/pair.rs`), becomes `files(id) WHERE
    unpaired = 1` (the unpaired rows are few), and that count joins to the root's folders through `links`.
  - **The per-name triggers move with them:** `folders.present` counts the folder's present links, so the
    `folders_present_*` triggers (`baseline.sql:664–679`) move to `links`. The triggers keyed on a file's presence or
    state (the `counts` family, `files_pending_*`, `files_source_changed`, `file_failures_*`, the hash-run upkeep) stay
    on `files`. The ones that fire on a name or folder are per link and move to `links`: `files_listing_changed`
    (`UPDATE OF name, folder_id, …`), `files_removed_log` (the removal and rename log a client's list reads, RV-0529, one
    entry per grid entry, which is a link), and the folder half of `files_unpark_writes` (`UPDATE OF folder_id,
    missing`; its `missing` half stays on `files`).
  - The grid, the folder counts and the order list read links. A file reads and writes through any present link
    (`crates/writeback/src/lib.rs`, the import's paths). The carry makes one link per old row.
- **A link's `missing` (decided 2026-12-02).** Pairing matches a missing file by its folder and name (tier 1, "same
  folder and name on another volume", and tier 3, "replacement"; `crates/catalog/src/pair.rs` module doc), and a missing
  file's row is what keeps its ratings for that. So a file's last name must outlive its absence:
  - a link not seen is **deleted** when its file still has another present link (that name is gone; the file isn't);
  - otherwise it is **kept and marked missing**, as the file's last known place;
  - a file is missing when none of its links is present. A missing file keeps its missing links, so tiers 1 and 3 match
    on links, missing ones included; when the file comes back, its seen links become present and the rest are deleted.
  - Missing links are not kept beyond their file's own missing row, so nothing grows with history.
- **Values per link, and the file's from them (decided with the value truth, 2026-11-25).** Each link records the values
  its own listing returns (the MFT read: its record's, the same on every link; 2026-12-02), and two links of one file
  can disagree (the index keeps a stale copy for the link that was not used). The file's `size` and `mtime` are those
  of its present link with the greatest (mtime, size). That rule does not depend on the order the links are met, so a
  walk and a journal pass give the same file values whatever order they list in. The stale copy has the older mtime,
  so the rule picks the copy closest to the live file. A link
  write that changes the file's values goes through the same rule, and only a change of the file's values bumps
  `content_gen`.
- **Order by link.** The grid shows one entry per present link, ordered by `(mfolders.key, path_name_key(name), id)` of
  the link (today the file's, `crates/catalog/src/browse/read/grid.rs:187`). The Duplicates filter is per file: two links
  of one file are one file, not duplicates of each other.
- **Root removal with links:** removing a root deletes its links (today `remove_root` takes the root's files out of the
  catalog for good, `crates/catalog/src/roots.rs:149`); a file with a link under another root stays, and a file left
  with no link is deleted, as today.
- Everything that reads `files.folder_id`, `mid`, `name` or `ext` moves to `links`: 136 lines name `folder_id` in
  `crates/catalog/src/*.rs` (the grep count of 2026-12-02, beside `baseline.sql`), none in `crates/thumbcache/src`. Also
  the name filter `pg_contains(f.name, ?)` (`crates/query/src/lib.rs:334`), the grid order (`grid.rs:187`) and the scope's
  `mf.key` range (`crates/catalog/src/browse/read/scope.rs:14`), and the tests that query them
  (`crates/library/tests/video.rs`, `writeback.rs`).

**A content generation, not mtime, says whether derived data is current.** `stale!` (`crates/catalog/src/sql.rs:8`; analysis:
size, mtime, `rotation = files.turns`, kind, and the analysis version) and the thumbnail cache's `Source`
(`crates/thumbcache/src/types.rs:17`; mtime, turns) both trust mtime. A rewrite that keeps the mtime, which the journal now detects, would leave the analysis and the cached
thumbnails current forever.

- **`files.content_gen`** goes up on a change of size or mtime, and on a journal data-change reason that isn't ours.
- **It joins the by-value comparison; it does not replace it** (reconciled 2026-11-25 with
  `docs/plans/CATALOG_SIZE_PLAN.md` D4, which keeps staleness by value so the thumbnail cache survives a catalog rebuild
  on its own evidence). `analysis` records the `content_gen` it was made from beside its size, mtime, rotation and kind,
  and `stale!` compares all five. A carried catalog keeps `content_gen` verbatim; a catalog made again starts every file
  at 1, and then an old entry matches only when size, mtime and generation all agree.
- The thumbnail cache's `Source` becomes `(mtime, turns, content_gen)`, an edit of its schema in place at
  `CACHE_VERSION` 1 (no bump before the first release, `crates/model/src/versions.rs:52`): a cache whose schema differs
  from this build's starts over.
- Writeback's own writes and `borders_cut` (`crates/catalog/src/borders.rs`) bump it too. `borders_cut` updates size and
  mtime only today, so it changes; its analysis is redone as now. The metadata-only carry-over in `file_rewritten`
  (`crates/catalog/src/queue.rs:470`, its branch at `:473–481`, which also carries `placeholders`) moves
  `analysis.content_gen` to the new generation in the same transaction, so a rating write keeps its analysis current.
- `retag` (`crates/thumbcache/src/lib.rs:356`) moves the thumbnails from the old generation to the new one, as it moves them
  between mtimes today.
- The import's check that a file didn't change while it was read (`AnalysisWriter`'s `current`,
  `crates/catalog/src/writers.rs:513`) compares `content_gen`.

**Volumes and the mark.** Step 1 adds `guid_path` and `label` to the catalog-size plan's `volumes(id, serial UNIQUE)`
(its D8, `baseline.sql:261`), since offline mounts need them; `folders` and `roots` reference `volumes.id`. It has no
journal columns (2026-11-25): a full read stores U0 as the cursor of the root it read, in the bounded-memory plan's
`usn_roots`, which its step 3.9 reads. Until that step lands, a full read misses changes made during it, and the next
full scan catches them. `Catalog::mark_missing_ref(volume, file_ref)` is new.

**Offline volumes and the lanes.** The library's lanes are keyed by physical drive, each holding the volumes of its
roots (`crates/library/src/lanes.rs`, `lane_volumes`), not by volume. An offline volume has nothing to run on its lane:
its passes skip it, its writes stay queued, and its files keep their rows unchanged (offline is not missing, so no
`missing` flip and no removal cost). A full MFT read of a volume runs on the lane of the volume's drive.

**`mark_missing`** (today `ScanLease::mark_missing(&self, skipped: &[Skip])`, `crates/catalog/src/roots.rs:232`, called
at `crates/scan/src/walk.rs:1366`; the root and scan come from the lease) becomes: links under the root that this scan
didn't see (not in its seen set), except under the pass's skipped and unknown directories, are deleted where their file
has another present link and marked missing otherwise (the link's `missing`, Identity and location split). Then files
left without a present link are marked missing. An MFT read is one scan per root it covers, one after another: it
sends root by root (Streaming), and each root's scan ends, with its sweep, before the next root's begins.

**`ScanWriter`** (`crates/catalog/src/writers.rs:187`, built by `Tx::scan_writer`, `crates/catalog/src/tx.rs:35`) is
rewritten. It writes files and links, records folders by ref (moving them), and takes the unknown list. Every source
writes through it, unelevated.

It keeps the rules of `docs/plans/SCAN_OPTIMIZATION_PLAN.md`, whose Phases 1-5 landed (2026-11-17). Its report
(`docs/webclient/scan-optimizations-validation.md`) has the measurements.

- **The INSERT triggers stay (decided 2026-12-02, replacing "no INSERT trigger on `files` or `links`").**
  - The bounded-memory plan put INSERT triggers back on `files` (`folders_present_insert`, `counts_files_inserted`,
    `baseline.sql:664`, `:832`) to keep its counters exact, gated by each family's recount cursor. Triggers make that
    exactness a property of the schema; counts kept by the writer would be a convention a future insert path could
    break. So they stay, and `links` gets its own (`folders.present`).
  - The cost they bring is SCAN_OPTIMIZATION's measurement: a trigger makes every INSERT multi-write, so SQLite opens a
    statement journal for each row, and removing the trigger and that journal together cut a first scan by 43%.
  - **Measured 2026-12-02** (`stmt_journal_probe`, `crates/catalog/examples/stmt_journal_probe.rs`, release, 4,000 new
    files in one transaction with the writer's known lookup before each, three runs, the schema at `dc815d67`):
    one plain INSERT per file with today's triggers (variant `c`) 318–332 ms; one upsert per file with today's
    triggers (`a`, the app's path) 308–329 ms; one upsert per file with every trigger on `files` dropped (`g`)
    252–266 ms; one INSERT for the whole batch with today's triggers (`k2`) 36–55 ms. The triggers cost about 20% of a
    per-row write; the per-row statement is the cost, and one statement per batch is about 7× faster than per-row
    writes with no triggers at all.
  - **So `ScanWriter`'s inserts become set-based in step 1 (decided 2026-12-02):** the batch's new rows (files, then
    links) go to a temp staging table, and one `INSERT … SELECT … RETURNING` per table per batch writes them, so one
    statement and one statement journal cover the batch, the triggers included. Removing the triggers is not the fix.
  - **The UPDATEs and the seen marks stay per row** (measured the same day, same probe): a seen mark costs 1–4 ms per
    4,000 rows per row or for the whole batch (`e`, `e3`), so there is nothing to gain; a changed row's guarded UPDATE
    costs 86–103 ms per 4,000 (`j`, the upsert `i` 96–120 ms), and changed rows are few: a first scan has none, and a
    rescan is a journal pass that rewrites only what changed.
  - The writer sets `pending`, `seq`, `changed` and `content_gen` on the rows it inserts; those columns have no
    defaults (Catalog, the column defaults).
  - `seq` and `changed` take one change number per batch.
- **The writer says what it means.**
  - A new file or link is a plain INSERT.
  - A changed one is an UPDATE of the known row by its id, with the listing's guard: size and mtime as listed, and no
    write of the app's into it in progress. No upsert is used.
  - The known lookup also returns whether the row's folder is under the root, so no second query asks.
  - UPDATE triggers stay where many writers change a column, as `files_listing_changed` and `files_source_changed` do
    now.
- **"Seen by this pass" is a set the pass holds, not a column it writes.**
  - **Two sets, one scan at a time.**
    - The scan plan's `temp.scan_seen(id INTEGER PRIMARY KEY, unpaired)`, with its partial index `scan_seen_unpaired`
      (`crates/catalog/src/roots.rs:420–421`), holds file ids, for one scan at a time.
    - Here a pass sees links and files, so the sets are:
      - `temp.scan_seen_links(id INTEGER PRIMARY KEY)`;
      - `temp.scan_seen_files(id INTEGER PRIMARY KEY, unpaired)`, with a partial index on `id WHERE unpaired = 1`.

      They are made by the first pass on a connection, outside any transaction, and emptied when its lease ends, as
      `temp.scan_seen` is today. (The 2026-11-25 design keyed both by scan, because one MFT read covered several roots,
      each with its own scan id. An MFT read now sends its roots one after another (Unit of work, Streaming), so one
      scan at a time holds, and the key is dropped.)
    - The link sweep reads the link set. `mark_missing` and the identity pairing read the file set: a file is seen
      when any of its links is.
  - The pairing's fresh rows are the file set's unpaired entries, through its own partial index, joined to `files` with
    `unpaired = 1` checked again. That is the scan plan's Phase 3 design, and the pairing reads them so today
    (`crates/catalog/src/pair.rs`). A partial index on `files` would hold every root's unpaired rows, and the unpaired
    rows with children that are never cleared, so the pairing does not use one. `files_unpaired` exists for another
    read, the `unpaired_with_data` count over a root (Identity and location split).
  - The scan plan's Phase F order holds here too: a folder's rows are read before it is listed. The MFT read takes its
    rows from its own snapshot, which it takes before it reads the MFT.
  - `mark_missing`, the link sweep and the identity pairing read it, so a pass that changes nothing writes nothing.
  - That is why `links` has no `last_scan`, and why `files` has already lost its own (the scan plan's Phase 3).
  - A journal pass claims what it relists and sub-walks into the same two sets, and its sweep runs over its own scopes
    (the folders it relisted, the subtrees it sub-walked, the refs it dropped), not over the whole root
    (`docs/plans/BOUNDED_MEMORY_PLAN.md` D38 and step 3.9).
  - The sets are temp tables, on disk since the bounded-memory plan's step 1.1 moved SQLite's temp storage there
    (`temp_store = FILE` in the connection settings, `crates/catalog/src/schema.rs`), so they cost no RAM per file.

**Reused:** the catalog's statement style (constants, `concat!` macros) and `rebuild` (`crates/catalog/src/rebuild.rs:159`).
`Ext::of_name_bytes` (`crates/model/src/media.rs:193`; the older name `of_name_utf16` at `4e1ad4d`), `Control`
(`crates/jobs/src/control.rs`), and `normalize_path` (`crates/platform/src/names.rs:177`).

### Journal passes (state-based)

> **Superseded (2026-11-25)** by `docs/plans/BOUNDED_MEMORY_PLAN.md` step 3.9 (see the note at the top). Kept for the
> measurements and the reasons it records; the own-write bracket below stays in force. Its item 1's "in the helper"
> is superseded too: every journal read is the parent's (Privileges, Journal reads).

1. Read from the saved USN (in the helper, or unprivileged as the fallback). Group the records by file ref, keeping each
   record's USN and reason, since the own-write rule needs each record's USN.
2. Resolve each ref unelevated with `OpenFileById` on the root's handle (verified with a prototype on C:):
   - a wrong sequence number, older or newer, fails with 87, so a reused record can't pass for the old file;
   - `FileNameInfo` gives one link's path, without the drive;
   - `FindFirstFileNameW`/`FindNextFileNameW` list every link (both found);
   - `FileStandardInfo` and `FileBasicInfo` give size, mtime and attributes.
3. Keep a ref if it is in the catalog (`files` or `folders`), or it is now a directory, or one of its live names (from item 2)
   is a media name. A ref that doesn't resolve is kept only if it is in the catalog, which then goes missing or loses its
   links. A `.jpg` renamed to `.txt` is in the catalog, so it is kept and marked missing.
4. **Directories first, shallowest old path first:**
   - moved under a root → `move_folder`;
   - moved out of the roots or deleted → delete the links under the old path (files left without one go missing);
   - new, or moved in → walk it.
5. **Then files:**
   - upsert the file and its links whose names are media names (every name from `FindFirstFileNameW`, through the media test of
     item 3; a link renamed to a non-media name is removed);
   - delete the file's links the list no longer has (a removed hard link; the file keeps its other links, and one left with
     none goes missing), or `mark_missing_ref`;
   - store the next USN returned by the read, in the same transaction as the pass's writes. A pass that stops or fails stores
     none, so the next pass replays it.
6. **Content changes come from the journal, not only from size and mtime.** A tool that rewrites a file and restores its
   mtime, at the same size, is invisible to `(size, mtime)`. A ref whose reasons include `DATA_OVERWRITE`, `DATA_EXTEND` or
   `DATA_TRUNCATION` bumps its `content_gen`. That makes it pending, and gives it a new `seq` for the thumbnails, whatever its
   size and mtime.
7. **Our own writes are not external changes:** the bracket rule, below.
8. **Journal unusable** (entry deleted, ID changed, inactive) → a full read.

### Our own writes: the bracket rule

Writeback's own writes must not show up as external changes, and a real external change must not be hidden by them.

Every in-place write of an original that completes records through one own-write function in the catalog. The function takes
the bracket start and the stored size and mtime.

- **Before the first stat of the original:** read the volume's `NextUsn` (`FSCTL_QUERY_USN_JOURNAL`, which works unelevated on
  the root-directory handle). That is the bracket start.
- **After the copy's stat:** read the file's latest USN on a fresh handle (`FSCTL_READ_FILE_USN_DATA`). Writeback's own handle
  is gone by then: the queued write copies through `copy_into(temp, &file)` and drops the handle before the stat
  (`crates/writeback/src/lib.rs:826–827`), and the crop path's `write_into` (`crates/writeback/src/inplace.rs:51`) takes
  it by value. That is `files.own_usn`.
- **Record,** through `file_rewritten` (`crates/catalog/src/queue.rs:470`): `files.own_usn`, the size and mtime written, and
  `files.own_from`, the earliest bracket start not yet consumed by a journal pass. `own_from` is set when it is empty and
  cleared by the pass.

**The callers.** Writeback's copy and `finish_copy` call the function through `complete_write`
(`crates/writeback/src/lib.rs:848`) and `write_done` (`queue.rs:320`, which calls `file_rewritten` at `:328` and `:332`).
`pg_crop::cut` (`crates/crop/src/lib.rs:336`) calls it through `borders_cut` (its call at `:409`), because `replace`
(`crates/writeback/src/inplace.rs`, which `cut_original`, `:461`, calls at `:487`) has no catalog and returns only the
new size and mtime. (`crop::cut` alone would now name `pg_edit`'s crop, which `cut_original` calls at `:478`.) Both callers are tested together in step 6, so neither path can skip the record. `finish_copy`
keeps its unchecked copy on purpose, since its original may already be partly the temp's. A write that fails before its
record is taken is left to the journal, which counts its records as external. That costs one extra re-import, and it is
safe.

**The rule.** A journal record for the file is ours only if its USN is at or above `own_from` and at or below `own_usn`, and
the file's size and mtime still equal what the write stored. Otherwise it is an external change and bumps `content_gen`.
Without this test, every rating write would re-import the file.

**Why the USN range is safe to use.** Measured 2026-11-14 with `UsnFoldProbe.cs` (the unprivileged read, `0x903AB`, from
the root handle): a write made after a position was taken lands in a journal record at or above that position, for writes
through a handle that is still open. One handle, two writes in one session, then one write in a new session: the record for
the first write sits below the position, and the later writes sit at or above it. Folding a write into an older record from
another handle is not reproduced, and it cannot hide an external write (settled 2026-12-02, by the sharing rule): the
copy's handle is opened denying other writers (`open_for_copy`, below), so no external write happens while it is open,
and an open by a program that already holds a write handle fails. A fold before or after that span can only make an
external write show up later, never not at all: with a reader still holding the file open, the reasons accumulate and
the close record that reports the external write is written when the last handle closes, above `own_usn`, so it counts
as external. Step 6 keeps a cross-handle test as a regression check.

**What the bracket does not cover.** The bracket closes the span before the write. The windows left are listed below. None is
a journal issue.

The line numbers below are `crates/writeback/src/lib.rs` at `dc815d67` unless named otherwise.

- **W0, from the `NextUsn` read to the first stat at `:667`.** A change in this gap has a USN inside the bracket. If its final size
  and mtime match the stored ones, it is counted as ours, and its thumbnails can carry forward through `retag`. The bracket
  is read as early as the code allows, but the gap is not zero.
- **W1, from the stat at `:667` to the check (`inplace::open_unchanged`, called at `:815` through `open_for_copy`).** A
  change that restores size and mtime is not seen by the check. For a rating it is copied in, and the analysis carry-over
  keeps it as ours (`file_rewritten`'s metadata-only branch, `queue.rs:473–481`). For a turn the copy overwrites it.
- **W2, while the copy's handle is open: from the open at `:815` to its drop at `:827` (the copy's `sync_all` inside
  `copy_into`, `crates/writeback/src/file.rs:72`, and the temp's sync at `:816` included). Closed by the sharing rule
  (corrected 2026-12-02).** The 2026-11-14 text said a writer that already holds a write handle can still change the
  file, since `FILE_SHARE_READ` "blocks only new writers". It does not: sharing is checked against the handles already
  open too. `open_for_copy` (`crates/platform/src/file.rs:166`) opens with `GENERIC_WRITE` and `FILE_SHARE_READ` only, so
  the open fails while any other handle has write access, and no new one can be opened until the copy's handle closes
  (its doc says so). A turn's copy streams the staged temp made from the bytes read at `:673` (`:722–728`; or, when
  ExifTool writes the orientation, the temp it made from the file by path in `write_orientation`, `:738`); a rating's
  copy writes the temp ExifTool made in `write_rating` (`:708`); neither can be interleaved with another program's save.
  - **What is left, accepted as a limit:** a writer through a memory-mapped view whose last handle is already closed
    (share access is released when the last handle closes, the mapped view can still write), and kernel-mode writers.
    Nothing at user level can detect them. Step 6 puts a comment at the copy site naming exactly this.
  - An atomic replace is ruled out anyway. `ReplaceFile` gives the original path the replacement's file index, and a hard
    link keeps the old content (measured 2026-11-14, `ReplaceIdProbe.cs`, session scratchpad). That breaks the identity the
    catalog keys on (`crates/writeback/src/inplace.rs:1–3`).
- **W3, from the copy handle's drop at `:827` to the after-stat at `:828`.** Until the drop, the handle denies writers
  (W2). An external write in this gap of a few microseconds is included in `after`: the catalog records it as ours and
  carries the analysis over with our hash, the journal sees the stored size and mtime and ignores the record, and USN
  reasons cannot separate it from our write.
- **W4, after the stat at `:828`.** A write after the `own_usn` read has a larger USN, so it counts as external and is caught,
  whatever its size and mtime. Only a write between the stat at `:828` and the `own_usn` read can be ignored, and only if it
  restores both size and mtime. Then it is ignored like W3. Otherwise the size or mtime differs from what was stored, and the
  rule bumps `content_gen`.
- **Crop path, from the read to the locked check in `prepare` (`crates/writeback/src/inplace.rs:59`; an unlocked
  `unchanged` check at `:61`, the locked `open_unchanged` at `:65`).** The bytes are read by the pipeline before
  `cut_original` runs. `cut_original` (its `still_listed` check, `crates/crop/src/lib.rs:474`) and `prepare` compare the
  stat with the scan's stored size and mtime, not with a stat taken with the read. Between them run `pg_edit`'s crop,
  `with_tags` (ExifTool), and the temp write and sync (`inplace.rs:63–64`). A same-size, same-mtime change anywhere in that span is cut from the old bytes and overwrites the file.
  This is the same class as W1, with a longer span.

**Tested for the rule (step 6):** a rating written by the app is not pending again; a rating written while an external change
sits inside the bracket is caught when the change moves size or mtime; both own-write callers record through the same function.

### The runner and live following

**The runner: a full read isn't interrupted by unrelated work.** Today a new request stops the round in progress at its
next file, on the lane of its folder (`crates/library/src/runner.rs` module doc, `:6–8`; `crates/library/src/lane.rs:103`).
A non-resumable ~14 min read would restart each time. So requests that only add work queue behind a running volume read
on that lane. Only a removed root, quitting or the user's stop end it.

**Live following (step 7; decided 2026-12-02).** Following runs in the parent, unelevated, on every machine, so it never
prompts and has one path. The journal stays the source of what changed; what wakes the pass is a doorbell per root:
`ReadDirectoryChangesW` on the root, watching its subtree (file and folder names, size, last write).

- **Why a doorbell, not a journal wait.** A wait on the journal (`BytesToWaitFor`) wakes on every change to the volume:
  on a busy C:, every temp file and log write, each followed by a read and a filter. The doorbell wakes only for changes
  under the root. It is documented, where a wait on `FSCTL_READ_UNPRIVILEGED_USN_JOURNAL`, itself undocumented, is not
  verified to work. So the wait is not needed, and is not probed.
- **It is only a doorbell.** Its records are not read for content: a buffer overflow (`ERROR_NOTIFY_ENUM_DIR`) or any
  notification just means "changed". The runner debounces and runs a journal pass from the root's cursor, which finds
  what changed.
- **Its handle never pins a volume.** The root's handle is opened with every share mode, and registered for device
  notifications (`RegisterDeviceNotification` on the handle), so it is closed on `DBT_DEVICEQUERYREMOVE` and opened
  again on `DBT_DEVICEREMOVEFAILED` or the volume's return; ejecting a drive is never refused because of it.
- The rescan button becomes a fallback; "full rescan" of any root takes the walk or the MFT read by cost (Which
  source) where the helper can elevate, else the walk.

## Steps

Each numbered step is committed on its own. Step 1 is four commits (the 64-bit serial's storage landed with the
catalog-size plan's D8). Step 2 is one commit.

**Before step 1:** the crop cut work is committed (`724a882`, "Borders cut in place, notifications, lint fixes, perf
artifacts", and 20 later commits touch `crates/crop`, `crates/writeback/src/inplace.rs` and
`crates/catalog/src/borders.rs`). Step 1 starts from the HEAD of its day, with no other edit in progress in the files it
touches (`crates/catalog/src/`, `crates/catalog/src/browse/`, `crates/crop`, `crates/writeback`); if one is, its owner
commits it first.

**What step 1 starts from (checked 2026-12-02):**

- `docs/plans/SCAN_OPTIMIZATION_PLAN.md` landed (its Phases 1-5, 2026-11-17):
  - `files` without `files_added`, `last_scan` or `files_fresh`, with its column defaults kept;
  - removing a library folder ends the scans under it (that plan's Phase F2);
  - `temp.scan_seen`, which step 1 replaces with the link and file sets above;
  - the walk reading each folder's rows before listing it (that plan's Phase F);
  - the split INSERT and UPDATE in `ScanWriter`;
  - the walker's parallel listing (its Phase 4), with the walk already in modules of its own: `crates/scan/src/walk.rs`,
    `listing.rs` (the `Listing` trait), `pool.rs` (the workers) and `run.rs` (the entry); `lib.rs` holds only
    declarations.
- `docs/plans/CATALOG_SIZE_PLAN.md` Phase 2 landed: `volumes`, `mfolders`, `mid`, `files_mn` (Catalog, the order).
- `docs/plans/BOUNDED_MEMORY_PLAN.md` Phase 1 built and Phase 2 largely built: on-disk temp storage, the counters and
  their triggers, `folders.present`, `files_unpaired`, the phased rebuild.

The schema is in `baseline.sql`; `schema.rs` holds the settings, `bring_to` and `register`. Recount this plan's line
cites in `writers.rs`, `roots.rs`, `pair.rs`, `queue.rs` and `baseline.sql` at the start of step 1.

1. **Catalog model.** Files: `crates/catalog/src/` (`baseline.sql`: `links` with its indexes and the per-name triggers
   moved from `files`, `volumes.guid_path` and `label`, the folder and root columns, `files_unpaired` re-keyed, the
   column defaults; `rebuild.rs`: the carry's conversions in `carry_columns`/`converted`, `CARRIED`, the `derive` phase;
   `writers.rs` `ScanWriter`; `roots.rs` `mark_missing`, `mark_missing_ref`, roots by volume; `removal.rs`;
   `subtree.rs`; `pair.rs` (tiers 1 and 3 on links); `queue.rs` `file_rewritten`; `sql.rs` `stale!`; `open.rs`;
   `lookup.rs` `file_by_path`; `dups.rs`; `borders.rs`; `work.rs`; the new `move_folder`), `crates/catalog/src/browse/`,
   `crates/query/src/lib.rs` (`pg_path`; `Cargo.toml` and `tools/crate-layers.txt` gain `pg-platform`),
   `crates/platform/src/` (the process-wide mount table; the file-backed virtual disk resolved to its host in `drive`),
   `crates/thumbcache/src/` (`types.rs` `Source`; `lib.rs` `retag`), `crates/model/src/tree.rs` (`anchors`, the drive
   marks), `crates/model/src/rules.rs` (`merge`, `join_merged`, `is_under`), `crates/writeback/src/lib.rs` (links and
   paths), `crates/library/src/` (`coordinator.rs`, `passes.rs`: roots by volume), `crates/desktop/src/library.rs` and
   `crates/app/src/library.rs` (roots by volume), the offline mark in the grid and viewer
   (`crates/desktop/src/gallery.rs`, `providers.rs`, QML). Committed as separate steps: links; `content_gen`; relative
   paths and offline; folder tree, each with its tests.
   - the `files`/`links` split, with every reader moved to it (`crates/catalog`, `dups.rs`, `writeback.rs`, the import,
     and the name filter `pg_contains` in `crates/query/src/lib.rs`), the per-link values and the file's values by the
     greatest (mtime, size) rule, the link's `missing` and the pairing on links;
   - `ScanWriter` writes files and links (the walker of step 2 and the read of step 4 both write through it), with
     set-based inserts, one statement per table per batch (ScanWriter, under Catalog), and `stmt_journal_probe` gains
     the variants of the new layout (links, the set-based writer) to keep the measurement current;
   - `content_gen` in `files`, `analysis` and the thumbnail cache;
   - volume-relative paths, roots by volume, mounts resolved at run time and refreshed on device arrival and removal, offline
     volumes, `volumes.guid_path` and `label` (no journal columns: the cursors are per root, in the bounded-memory plan),
     and the file-backed virtual disk on its host's disk (Unit of work);
   - folders as a tree (`parent_id` + `name`, derived `path`/`path_key`), with `volume/file_ref` for the folders that hold
     media, and `move_folder` with the merge. Every directory gets its row in step 2, when the walker records them.

   Tests: catalog unit tests (links, a link's `missing`, missing, pairing tiers 1 and 3 on a missing file's links,
   `move_folder`, `rebuild` from an old catalog with the carry test of Catalog), the existing suites, and the app's grid
   and folder tree by screenshot (`run` skill). Also the detach/reattach offline test (see Testing), the VHD placement
   test (a file-backed virtual disk's root is taken and placed on its host's drive; a VHD on an opaque host is refused),
   and the shared drive-letter bit test for anchors 64 and later (a unit test on `tree.rs`'s `bit()` with 65 anchors).

2. **The walker records links and every directory; `filter.rs`.** Files: `crates/scan/src/` (`filter.rs`: the entry
   filter, moved out of `walk.rs`, with the reparse tag rules; `walk.rs`; `listing.rs` and `fake.rs`: the tag on an
   entry), `crates/platform/src/dir.rs` and `dir/listing.rs` (the tag from `EaSize`; the registered sync roots, and
   `sync_folder`'s union with them), `crates/library/src/folders.rs` (the sync-root refusal at add). It holds the unknown
   list, the duplicate-serial refusal and the cloud rule (see Cloud folders). The non-NTFS and share refusals already
   exist (`crates/scan/src/refusal.rs`; `NetworkPath` returned at `:47`) and stay, and so does the `FileId == 0` rule
   (`walk.rs:152`).
   - The walker records links and a folder row for every directory, keeps the listing's values (value truth; it no
     longer takes live values by ID, 2026-11-25), and no longer hides the files of folders it couldn't list (already
     fixed; see the walker rule above).
   - **`pg-scan` stays its own crate (decided 2026-12-02, replacing the 2026-11-14 fold into `pg-library`).** The passes
     are their own crates (`crates/library/Cargo.toml`'s comment: `pg-scan`, `pg-import`, `pg-thumbs`, `pg-borders`,
     `pg-crop`), and the scan is one. The fold's reason, keeping the walk beside the helper's parent side, is gone:
     the helper's OS calls live in `pg-platform` (Privileges). And the fold would break the repository's lint:
     `tools/boundaries.py` rule 2 refuses a cycle through dev edges, and `pg-thumbs`' tests dev-depend on the scan
     (`crates/thumbs/Cargo.toml`) while `pg-library` depends on `pg-thumbs` normally. So `pg-scan` keeps the walk, the
     filter, the refusals, the MFT read's consumer (step 4) and the synthetic bench tree; `pg-library` keeps the
     scheduling (volume grouping, the source choice, uninterrupted reads, the helper's lifetime). `thumbs` keeps its
     scan tests and its dev-dependency, and no `pg_scan` reference or log target changes.
   - Tests: the existing `crates/scan/src/tests.rs` and `crates/library/tests/*.rs`, plus hard-link, reparse and
     unreadable-folder cases (a folder with a deny-list ACL). New: the cloud tags on a fake listing, the sync-root
     refusal and walk skip with a fake sync-root list, `sync_folder`'s union, duplicate serials on two fake volumes, the
     value-truth walker test (after editing a file through its second link, the walker records what the first link's
     listing returns, the index's stale copy, not the live size and mtime), and the dedup keep-rule unit test (tag
     `0x80000013` on a fake listing: a new deduplicated photo is added as a plain file).

3. **`crates/volume`: the parser.** Built 2026-12-02. Files: `crates/volume/src/` (`#![forbid(unsafe_code)]`):
   `boot.rs` (the boot sector's geometry, for a volume or an image read without the file system), `fixup.rs`,
   `record.rs` (the header, the attributes, `$FILE_NAME`, the security ID, the reparse tag, the attribute list),
   `runs.rs`, `sds.rs` (`$SDS` blocks), and `mft.rs` (the MFT, a record and a file's non-resident attribute read at
   random through a `Device` trait, following attribute lists: record 0's, since E:'s MFT is 482 runs, and
   `$Secure`'s, since C:'s `$SDS` continues in an extension record). Its line in `tools/crate-layers.txt` is
   `volume:` (no internal dependency yet; step 4 adds `model platform spill`). `pg_platform::mft` (step 4's file) was
   started here, for step 8: `VolumeReader` (an unbuffered volume handle, at normal IO priority since 2026-12-02),
   `AlignedBuf`, `flush`, and `AccessChecker` (with a bounds check of the descriptor before the Windows calls, which
   trust its offsets). `pg_platform::dir::Entry` gained `attributes` and `reparse_tag` (`EaSize` when the reparse
   attribute is set). Fuzz target `volume_record`.
   **Removed after the values decision (2026-12-02):** the index parser (`index.rs`: `INDX` blocks, their entries and
   an entry's values as a listing reports them), `$INDEX_ROOT` and the directory's `$I30` read at random
   (`Directory`), the index block size in `Boot`, the fuzz target `volume_index`, and the capture tool
   (`examples/capture.rs`) with the index blocks and listings it captured. Its finding stands as a measurement: every
   index entry of a fixture made on C: and on E: (a hidden read-only file, a long name, 300 files with subnodes, a
   non-BMP name, a hard link, a junction, a file symlink, a sparse file, a subfolder, a file closed just before the
   read, and a file open and being written) equalled `FileIdBothDirectoryInfo` of its folder, field by field, the open
   file included (1 MiB written through its open handle, and the listing and the raw index entry both said size 0):
   a listing returns the index's copy, not the live values.
   Tests:
   - records, run lists, boot sectors and `$SDS` blocks from a builder with fixups (`src/synth.rs`), an MFT image whose
     runs continue in an extension record, and a mutation test (changed bytes and random bytes: errors, never panics
     or hangs);
   - the captured records (`tests/captures/`, the fixture folders' directory records read raw from C: and E: after the
     flush, with the bytes past what each uses zeroed) and the oracle: `mft` 0.10 (without its `mft_dump` features)
     parses every captured record the same way (header, attributes, forms, sizes, runs, `$FILE_NAME` values).
     `cargo deny check licenses bans sources` passes with it, and it adds no new duplicate crate.

4. **The MFT reader (`mft.rs`),** in-process when elevated: the record sweep, the rows and their join, and the parent's
   access check, cut to the requested roots and sent root by root, storing U0 as each covered root's cursor
   (`docs/plans/BOUNDED_MEMORY_PLAN.md` step 3.9). Files:
   `crates/volume/src/mft.rs` (the sweep over the I/O trait: the tree, the link and value rows, the extension records,
   the security IDs and `$Secure:$SDS`; the join and the per-folder order through `pg-spill`);
   `crates/platform/src/mft.rs` (the volume geometry, the unbuffered overlapped reads, the flush, `AccessCheck` with the
   parent's token as an impersonation token; `Win32_System_Ioctl` is already among the workspace's `windows-sys`
   features); `crates/scan/src/` (the consumer of the stream: the filter, the access check cached per security ID, the
   live listing of directories holding a reparse file, the writes through `ScanWriter`, the `VolumeRead` progress
   phases); `crates/model/src/progress.rs` (`PassPhase::VolumeRead`). The journal code is the bounded-memory plan's
   `pg_platform::usn`. The `--full`/`--walk` flags arrive in step 5, so step 4's differential test drives the reader
   through a test entry point.
   Tests: a parent loop goes to the unknown list, not followed (a tree unit test); the flush-consistency test (a file
   created just before the read, and one whose size changed just before it); the bounded-memory test (with a spill
   threshold of a few KiB, the tree and the rows spill and give the same catalog); the record values (a file whose
   unnamed `$DATA` is in an extension record, a file whose names are split across its base and an extension record, a
   file with links in two folders sent once per link with the record's values, a file edited through its second link
   recorded with its record's values where the walk records the first link's stale copy, and a later relist of that
   folder recording the copy once: J-g); a WOF file recorded as a plain file with its logical length, as the walk
   records it (its directory is listed live); the access tests (a folder denied to the user by its ACL, one denied by
   an inherited entry, and one with a higher integrity label are each recorded as failed, their subtrees absent and
   nothing under them marked missing, exactly as the walk records them; the descriptors are checked once per security
   ID); the unreadable-record tests (a directory record made unreadable in the image leaves its subtree as last
   recorded; a file record made unreadable keeps its row); the token test (a token without SeChangeNotifyPrivilege
   enabled takes the walk); the progress test, in `pg-scan` (records against `MftValidDataLength / record size`, then
   links sent against the joined links, each through `Control::begin` with its `VolumeRead` phase); the roots tests (a
   read for a folder below the volume root sends its subtree and nothing outside it; two roots on one volume come
   root by root, each its own scan with its own sweep, and each gets U0 as its cursor); the captures of file records
   (replacing step 3's index captures: a fixture's files, a hard link, a sparse file, a WOF file, a file whose `$DATA`
   is in an extension record, and a file open and being written, each record read raw after the flush, and the values
   the sweep takes from it checked against the live file, `GetFileInformationByHandleEx` on the file opened by ID).
   The differential test runs on the test VHD, then on the real drives.

5. **`pg-volume.exe` and the pipe.** Files: `crates/platform/src/mft.rs` (the `ShellExecuteExW` launch, the pipe server
   and client, the DACL, the PID checks), `crates/library/src/helper.rs` (the helper's lifetime per session, the
   requests, handing `FullRead`'s stream to the scan and `ResizeJournal` to the app), `crates/volume/build.rs` (the
   `/DEPENDENTLOADFLAG` link arg), `crates/volume/src/protocol.rs`, `crates/volume/src/bin/pg-volume.rs`,
   `crates/platform/Cargo.toml` (the run-time loader, `dll` and `libloading`, behind an optional feature that every
   crate but `pg-volume` enables), `crates/library/src/` (`coordinator.rs`, `lanes.rs`, `lane.rs`, `runner.rs`: volume
   grouping on the drive's lane, the source choice by cost and the probe walk, uninterrupted reads), `crates/driver`
   (the flags `--full`, `--walk`),
   and the workspace `Cargo.toml` (`windows-sys` gains `Win32_System_Pipes`, `Win32_UI_Shell` and
   `Win32_Security_Authorization`; its list has none of them today, and `Win32_UI_Shell` is only on the `windows`
   crate). Tests: the pipe protocol with a fake client in-process (first-instance refusal, DACL, PID check, request
   frames); the built exe's imports checked (no DLL outside System32 is imported, and no `LoadLibrary*` or `LdrLoadDll`
   import); the source choice (with a fake clock and fake costs: a known root far past break-even takes the read
   with no probe; a probe walk that completes within its budget is the scan; one that overruns is stopped, keeps its
   rows, sweeps nothing, and the read scans the root; two roots on one volume share one read; `--full` and `--walk`
   force their source for any root); an added root queued behind a running full read, which it does not interrupt; a removed root stops it; changing the thumbnail height during a full read does not restart it;
   `ResizeJournal` resizes a test VHD's journal and keeps its ID.

6. **The own-write bracket** (renamed 2026-12-02 from "Journal passes": the journal pass, its reads and its journal-list
   tests are the bounded-memory plan's step 3.9, the note at the top). Files: `crates/catalog/src/baseline.sql`
   (`files.own_usn` and `own_from`, an edit in place, no migration), `crates/catalog/src/queue.rs` (`file_rewritten`
   records them), `crates/catalog/src/borders.rs` (`borders_cut` records them), `crates/writeback/src/lib.rs` and
   `crates/writeback/src/inplace.rs` (the bracket start and the `own_usn` read, through `pg_platform::usn`),
   `crates/crop/src/lib.rs` (the `borders_cut` call), and the W2 comment at the copy site (the mapped-view and
   kernel-mode writers the sharing rule can't refuse). The pass's side of the rule (a record inside the bracket with the
   stored size and mtime is ours) is applied in step 3.9's pass, which reads these columns. Tests: the bracket rule's
   tests listed under Our own writes; the sharing test (a program holding the original open for writing makes the
   copy's open fail, and one that tries to open it during the copy is refused); the cross-handle regression test (an
   external write while a reader holds the file open is reported by its close record, above `own_usn`); the
   content change without mtime (rewrite at the same size, restore the mtime: the thumbnails are made again; a rating
   written by the app is not pending again), with step 3.9's pass.

7. **Live following.** Files: `crates/platform/src/` (the doorbell: `ReadDirectoryChangesW` on a root, overlapped and
   cancellable, and the device notifications on its handle), `crates/library/src/` (one doorbell per root, the debounce,
   the journal pass it starts). Tests: a change under a root while following gives one debounced journal pass; a change
   outside every root gives none; a burst that overflows the doorbell's buffer gives one pass that finds every change;
   the test VHD's root is ejected while followed (the eject succeeds, following resumes when it is attached again).

8. **Measure.** Taken 2026-12-02 with `crates/volume/examples/measure.rs` (elevated; its module doc lists the
   subcommands), before steps 4–5, on C:, D: and E: (and F:, G: for the drive kinds):
   - the record sweep with `$Secure:$SDS` (The MFT read, the 2026-12-02 table): E: 7.8 min, C: 13.4 s, D: 27.5 s;
   - the index sweep, in full, and its runs, bytes, read-through and IO priority, until it was dropped (The index is
     not read; Reads): E: 29.1 min at normal priority with 32 in flight;
   - every index entry against its file record (`compare`, removed with the index parser), which decided the values
     (The index is not read);
   - the parent's access checks (`access`): the distinct descriptors and their `AccessCheck` time (Access);
   - the directories that hold a reparse entry, each listed live by the MFT read: 31,568 on C:, none on D:, 2 on E:.
   - Cold against warm walks are not timed (user decision, 2026-12-02: earlier cold-cache runs gave no meaningful
     data); the MFT read against a cold walk is settled by argument (Open, Settled).
   - **Left for after steps 4–5:** the whole MFT read on E: as built (the sweep, the join and the sends, against the
     7.8 min measured here), the helper's peak memory, the live listings' time on C:, the progress phases' shares
     against their measured times (Progress), and the source choice's numbers (Which source): the walk's cold cost
     per folder on each drive kind, against the 2–3 random reads assumed, and whether a tenth of M is the right probe
     budget (a first scan of E:'s library folder and of a small folder on E:). The journal pass's cost is the bounded-memory plan's to measure
     (its Phase 8), since that plan owns the pass.
   - Results go to `docs/reference/IO.md` ("I/O"), `docs/reference/STORAGE.md`, PLAN M1 (`docs/plans/PLAN.md:303`) and
     `crates/README.md`.
   - `docs/reference/STORAGE.md` has no Z: text today (checked 2026-12-02). Add the Z: result (see Unit of work) as a note beside
     the FAT row (line 74). The zero-file-ID row (line 77) stays. The FAT row's claim that file IDs are unstable is not measured,
     and the row should say so. (STORAGE.md is a live doc, so the note cites no line numbers.)

## Testing

- **Test VHD** (elevated, made by the test with `diskpart`, detached at the end). Its roots are taken on the production
  path, since a file-backed virtual disk is placed on its host's disk (Unit of work; step 1), so the scratch folder that
  holds the VHD file must be on a physical disk. It holds:
  - paths over 260 characters and non-BMP names;
  - hard links across folders (and enough of them for an `$ATTRIBUTE_LIST`);
  - a fragmented file whose `$DATA` spills into extension records;
  - junctions, symlinks and a mount point (skipped); WOF and sparse files (kept). WOF files are made with
    `FSCTL_SET_EXTERNAL_BACKING` (see WOF above);
  - a file being written; a file created and closed just before the read (the flush test).
- **Elevated tests** are gated with a name prefix (`#[ignore = "elevated shell and a test VHD"]`; every elevated test name starts
  with `elevated_`). Steps 3–4 tests are in `pg-volume`, except step 4's consumer, access, token and progress tests, which
  are in `pg-scan`. Steps 5–6 tests are in `pg-library`, and so are step 1's offline and VHD placement tests. Run them
  from an elevated shell with `cargo test -p pg-volume -- --ignored elevated_`, `cargo test -p pg-scan -- --ignored
  elevated_` and `cargo test -p pg-library -- --ignored elevated_`. `cargo test --workspace` runs unelevated and does not
  include them.
- **Differential:** on the VHD and on D:, E:, F: and G: (scratch catalogs, `PG_CATALOG_DIR`), `--walk` and `--full` must agree
  exactly on files, links, folders, failed folders and skipped subtrees. On sizes, mtimes and creation times they agree
  but where a listing's copy is stale (J-g): there the walk must equal an unelevated listing of the folder, and the
  MFT read the file's own values (`GetFileInformationByHandleEx` on the file opened by ID). Any other mismatch is a bug
  in one of them.
- **Volumes:** detach the test VHD → its files show offline, not missing; reattach it under another letter → the same rows,
  ratings and analysis, with no rescan and nothing marked moved (step 1).
- **Unknowns:** a folder the walker can't list (deny ACL) and an MFT record corrupted in a VHD image read offline: their files stay
  present, and the scan reports the error (step 4 covers the live resolution).
- **Dedup:** not testable on this machine (`Enable-DedupVolume` is absent on this Windows 10 Pro install). The filter's keep rule for
  tag `0x80000013` is a unit test with a fake tag (step 2).
- **Existing suites:** `cargo test --workspace` and `just lint`.
- **Builds:** `crates/scan/src/` (the walk in `walk.rs`, `run.rs`, `pool.rs`), `crates/catalog/src/` and
  `crates/library/src/` (the runner, lanes and coordinator) are edited by other work; each build phase runs only when no
  other edit is in progress.

## Open

Each item says which step settles it.

- The helper's peak memory (step 5 builds the helper; step 8's final check measures it).
- The final check after steps 4–5 (step 8): the whole MFT read on E: as built, against the parts measured here, the
  live listings' time on C:, and the source choice's per-folder cost and probe budget (Which source).
- Whether `FSCTL_GET_NTFS_VOLUME_DATA` answers unelevated on a handle to the root directory (step 4; if not, step 5
  adds `VolumeSize`, Requests).

**Settled 2026-12-02 by decision:** the MFT read is taken for any root, by cost (Unit of work, Which source),
replacing "volume roots only" of the same day: a root can cover most of a volume (E:'s library folder holds about 99%
of its folders) and still not be the volume.

**Settled 2026-12-02 by decision, after step 8's comparison** (each written where it applies):

- the values: the MFT read takes the file records' values and reads no index (user decision; The index is not read,
  J-g); the index sweep's 29.1 min on E: is saved;
- the IO priority: normal, no hint (user decision; Reads).

**Settled 2026-12-02 by steps 3 and 8** (each written where it applies):

- every field of an index entry equals the listing's, a file open while written included (step 3's index captures,
  removed after the values decision);
- 2 reads in flight against 1: equal on the HDD's record sweep, 12% faster on the SATA SSD's;
- the index's size (35.73 GB on E: in 935,822 runs) and the time to read it (29.1 min on E:), each drive kind's
  bandwidth and positioning time (C: 431 MB/s and 0.13 ms; D: 1,246 MB/s and 0.18 ms; E: 276 MB/s and 5.3 ms within
  1 GiB, 12 ms across; F: and G: about 100 MB/s and 7–8 ms), and the gap threshold they were for: none, since
  read-through does not pay (moot since the index is not read);
- the access checks: 42–8,948 descriptors a volume, 1.3–4.2 µs each; the root directory's own descriptor;
- the live listings of directories with a reparse entry: none on D:, 2 on E:, 31,568 on C: (the system volume);
- whether the MFT read beats a cold walk on the HDD, by argument rather than measurement (user decision 2026-12-02:
  earlier cold-cache runs gave no meaningful data, so the cold and warm walks are not timed): a cold walk of E: reads
  the 896,130 index runs, in tree order rather than disk order, and each of the 587,166 directories' records as
  well, about 1.5M random reads, which at E:'s measured 5.3–12 ms is 2–5 h one at a time; the MFT read takes 7.8 min;
- a directory's `$INDEX_ROOT` and `$I30` allocation can be in extension records (C:, D:, E:; measured with the
  removed index code): moot for the MFT read, which reads no index.

**Settled 2026-12-02** (by decision, by argument or by a probe run that day; each is written where it applies):

- the `thumbs` dev-cycle: no fold, so no cycle;
- the cloud walk's skip rule, and which providers register sync roots here (Dropbox only; OneDrive's folder is plain
  files): the library excludes the registered roots and the cloud tag, the catalog folder's caution keeps its own list;
- whether a placeholder carries the cloud tag in `EaSize`, and whether a hydrated placeholder keeps the reparse
  attribute: yes and yes, measured on Dropbox's placeholders; whether OneDrive's local files are reparse points: not
  here, and no rule depends on it;
- whether the unprivileged journal read can wait for records: not needed, live following uses a doorbell per root;
- which reparse tags the filter stack hides: no list kept, a directory with a reparse entry is listed live;
- the cost of the access checks: no per-directory open, `AccessCheck` per distinct descriptor;
- whether a write folds into an older journal record across handles: it can delay an external write's record, never
  hide it, since the copy's handle denies other writers;
- the longer-wait flush control: not run, no decision depends on it;
- W2: closed by the sharing rule, but for mapped-view and kernel-mode writers (the step 6 comment names those);
- set-based inserts: yes, about 7× per batch with the triggers kept; UPDATEs and seen marks stay per row;
- `GetStorageDependencyInformation` on a VHD: gives the host volume, from the volume handle and from the disk handle.
