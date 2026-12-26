# I/O

> The sweeps below were run with the `gallery` command line's `--readers`, `--slots` and `--buffer-mb` flags, which are gone.
> The pass runs as `pg-driver run --passes <names>`, and a pinned reader count
> as `--pin-readers N` (`0268efdd:docs/plans/ADAPTIVE_READERS_PLAN.md`, closed); the budget and the slots are the library's own now.

Measured results moved here from the former `FINDINGS.md` log. Each entry says where and when it was measured. Newest entries first within each section. The test set and the quick-test subset are defined in [../eval/TEST_SET.md](../eval/TEST_SET.md).

- **Decision (2026-12-13): files are read in the order of the drive's own table, not of the disk, and are opened by path, not by file ID.** Neither gained enough: 5 to 16% for disk order, and about 5% for opening by ID in the order the import uses (1.7 times in disk order).
- **Where the time goes on E:'s scattered stretches, cold (2026-12-13):** `order_read_bench`'s serial orders (`crates/bench/examples/order_read_bench.rs`): 3,000 pending images a run, unread before, each opened, its first 16 KiB read, closed, in disk order, one reader; before each run the whole file cache emptied (`tools/purge.ps1 -Full`) and the drive's cache flushed (4,000 random 128 KiB raw reads); gallery closed; one run each. Dense sets (a contiguous run, in disk order, of every pending image near the scattered population's median position: 1.4–1.7 GB of disk, neighbour gap 0.27 MB) read at 87.0 and 113.0 files/s opened by path, 180.6 and 163.6 opened by file ID. Sparse sets (a record-order slice of the scattered stretches sorted by position, as the gate's S cells read: ~15 TB, gaps ~292 MB) read at 35.1 by path and 60.2 by ID; two less spread sets at 107.8 (by ID, gaps 90 MB) and 112.0 (by path, gaps 1.4 MB). So the folder lookup of an open by path costs ~1.7×, the files' spread ~2.9×, and a cold open's metadata (its MFT record, its folder's index) sets the pace even on dense files: ~170 files/s by ID, against 625–642/s when a lookup pass had just warmed the MFT records. In record order, the import's, opening by ID gained only ~5% (100–103 against 92–99 files/s, serial, the plan's Context). Data: the split test's `split.tsv` (removed 2026-12-18; the figures are in this document).
- **Disk order against record order on E:'s scattered stretches (2026-12-13, stopped after one repeat):** `order_read_bench` through the import's pipeline (`Readers::Fixed`, each file read as `pg_import::image_read` says), cold as above, pending images of records 62.7–63.0M, 63.6–63.9M and 81.2–81.5M split three ways by record. Files/s, record order (R) / disk order from an MFT sweep (S) / a lookup by file ID per cell then disk order (H): 1 reader 67.5 / 78.0 / 84.0; 8 readers 100.2 / 105.7 / 86.0; 16 readers 111.7 / 118.1 / not run. R matches the import's 50–120/s there. S and H are understated (each cell sorted a sparse slice of 6,000–20,000 files), but the split test above shows why disk order gains little: cold metadata, not the data's seek. The sweep (`measure positions`) gave 97,607,005 files their first cluster from 100.55 GB of MFT in 460 s (219 MB/s). Outcome: neither design taken. Data: `results.tsv` and `run.log` (removed 2026-12-18; the figures are in this document).
- **Which file systems keep a last-access time when asked (2026-12-13):** 128 MB VHDs, a 64 KiB file, its last-access time set two days back; the control a plain read, then the opener's (`GENERIC_READ | FILE_WRITE_ATTRIBUTES`, `SetFileTime` with -1). FAT32: the plain read updates the time, the opener's keeps every time. exFAT: the -1 is taken and nothing is stored wrong, but the plain read updated nothing either. NTFS: kept; the freeze writes no USN record (nor does a plain read's last-access update), where a real time change writes `BASIC_INFO_CHANGE` (`0x8000`). So FAT joins NTFS and ReFS; exFAT is opened plainly.
- **How much of E: is scattered in MFT order (2026-12-13):** 300 consecutive present records every 100k records across E:'s MFT (982 samples), each file's first cluster looked up by file ID (metadata only, unelevated). A sample is scattered when under half its record-order neighbours lie within 1 MiB on disk. Scattered samples stand for 5.9% of present files (5.8M of 97.6M) and 5.9% of those still to import (2.37M of 40.4M); under a quarter within 1 MiB, 4.7% and 4.6%. Elsewhere the median gap between neighbours is 24–464 KiB. The scattered stretches: 53.1–53.2M, 55.2–57.6M, 61.0–63.8M (patchy), 64.5M, 66.7M, 81.2–81.4M and 83.0M, with mixed samples at 40.4M, 47.0M and 50.4–51.3M. A sample every 1M records missed most of them: such a survey needs the finer step. Data: the scatter survey's `scatter_survey_100k.tsv` (removed 2026-12-18; the figures are in this document).
- **Reads keep the last-access time (2026-12-13):** from this date every read of an original, the benches' included (`read_bench`, `jpeg_read_bench`, through `open_read_hinted`), opens the file for reading and for writing its attributes and freezes its last-access time (`SetFileTime` with -1) where the file system is NTFS or ReFS and NTFS's updates aren't off system-wide (FAT too, and the scan's folder listings, from the same day's A5). Before, a read updated the time, and NTFS wrote it back on close (`$Mft` writes). The figures below were measured with the old open, so a rerun is not like for like. On E: (record order, 5,000 files, serial 16 KiB unbuffered reads opened by file ID, importer paused) the frozen time gave 122–123 files/s against 100–103; the app's own open by path was not measured.

- **Reader sweep on the SSDs (`tools/readers_sweep.ps1`, 2026-11-28; release driver built after `23b121fc`):** the import of 10,000 JPEGs (1.28 GB), cold cache (standby list purged before each run), three rounds in rotating order, reads in flight pinned at 1, 2, 4 and 8, and tuned (auto). Median (range) of the import time:

  | Count | NVMe, D:               | SATA SSD, C:           |
  |-------|------------------------|------------------------|
  | 1     | 1.77 s (0.99–2.04)     | 2.19 s (1.74–2.36)     |
  | 2     | 0.95 s                 | 1.15 s (0.38–1.18)     |
  | 4     | 0.51 s (0.49–0.52)     | 0.68 s (0.38–0.68)     |
  | 8     | **0.32 s** (0.30–0.34) | **0.36 s** (0.34–0.44) |
  | auto  | 0.55 s                 | 0.75 s (0.35–0.76)     |

  - Eight readers beat four on both drives. The tuner's start for a solid drive is four, so it sits below the best count on both.
  - Auto stayed at its start (about 4 readers) and recorded no tuner status. Each pass lasts under the tuner's 3 s window, so no window was judged and the count was never learned. These runs test the start count, not the controller; a pass that fills several windows is needed for that.
  - The HDDs were not run. The per-run perf logs and `results.csv` were removed 2026-12-18 (they were outside the repository); the figures above are in this document. SysMain was running and Defender's real-time protection was off.

- **HDD read order (`eval/bench_hdd.py`, 2026-10-29): read in MFT order, or keep ≥ 8 reads in
  flight. Either gives ~3× path order and reaches the disk's sequential speed.** Unbuffered reads
  (no Windows cache), each order on its own block of 7,500 consecutive files of the test folder on E:
  (`--dense 7500`):

  | Order                                        | files/s   | MB/s    | 70M files, I/O only |
  |----------------------------------------------|-----------|---------|---------------------|
  | path (sorted walk), 1 read at a time         | 557       | 64      | 1.5 days            |
  | **MFT record number**                        | **1,699** | **228** | **0.5 days**        |
  | physical cluster (LCN)                       | 1,657     | 234     | 0.5 days            |
  | path, 8 reads in flight (drive NCQ reorders) | 1,603     | 235     | 0.5 days            |
  | physical cluster, 8 in flight                | 1,399     | 252     | 0.6 days            |
  | random                                       | 188       | 28      | 4.3 days            |

  - Even though path, MFT and cluster order almost coincide in this folder (rank correlation
    0.996–0.999), path order one read at a time loses 2/3 of the speed. Small local reorderings
    each cost a disk rotation.
  - **Caveat: this folder was copied in one go, so it is nearly ideal** (1.2% of files fragmented).
    Older parts of the 70M library are likely more scattered, which favors MFT or cluster order
    even more. Every pass reads in MFT record order (`pending_import` and the others in
    `crates/catalog/src/work.rs`); its reads in flight are tuned per drive, from 2 on an HDD up to 16
    (`pg_jobs::tuner`, `0268efdd:docs/plans/ADAPTIVE_READERS_PLAN.md`). Reading the MFT or the USN journal in the scanner, instead of listing folders,
    is planned in [`NTFS_MFT_SCAN_PLAN.md`](../plans/NTFS_MFT_SCAN_PLAN.md).
  - Sparse sample (every 25th file, `--stride 25`): every order runs at ~140 files/s (random 125),
    and 8 in flight gives ~245. When files are far apart, each read pays a seek whatever the order;
    only queue depth helps.
  - At ~1,600 files/s the disk is no longer the bottleneck for a 70M pass; decoding is.
- **Read buffers (the former `pipeline::Options::budget`, 2026-11-01; the byte budget is removed, and a pass now holds
  what its files in flight take): the pass's file buffers must cover a file per
  read in flight and per worker, since a worker holds its file while it decodes it.** `gallery import` (the removed
  command line, when the import still decoded), 8 readers, 12 workers, on the first 1,000 files (5.9 GiB, 24 MP Sony A6000 JPEGs, 6 MiB average) of
  a camera folder on another drive, in on-disk order, purged from the file cache before each run (an unbuffered
  open drops a file's cached pages), three runs each in rotating order, medians:

  | Buffers                                                         | MB/s                               |
  |-----------------------------------------------------------------|------------------------------------|
  | no pool (HEAD 2e1b6ca: a channel of 32 files, a `Vec` per file) | 255                                |
  | 64 MiB                                                          | 221                                |
  | 128 MiB                                                         | 250                                |
  | 240 MiB (12 MiB × (8 + 12), the default)                        | 268 (HEAD in the same rounds: 270) |
  | 256 MiB                                                         | 268                                |
  | 512 MiB                                                         | 266                                |

  - The disk, not the CPU, sets the pace: ~40 files/s. Below a file per slot, readers wait for workers to
    hand buffers back.
  - Without a pool, the channel bounded files, not bytes: 52 camera files in flight is 300–600 MiB, and a
    folder of 100 MiB panoramas held 4.7 GiB.
  - One pass per block of files read once (no purge) was useless: the same build read 175–248 MB/s on
    different blocks of the folder, more than the budgets differ.
  - **Again with the pool that replaces a too-small idle buffer** (145ec5b; the runs above were of a pool that
    only reused a buffer already large enough, and otherwise made a new one while the budget had room), at
    1d3685b, the same files and method, 2026-11-02. Medians: no pool (2e1b6ca) 278 MB/s, 64 MiB 222,
    128 MiB 267, 240 MiB 277, 256 MiB 278, 512 MiB 277. The knee is where it was, so the default stays at 240 MiB. The same
    build without a pool read 278 MB/s here and 255 MB/s in the first session, so only rounds of one session
    compare.
  - That pool still made a buffer for nearly every file: only bytes bound the files in flight, so readers read
    ahead until the budget was full (that buffer per file is gone: `Pool::take` in `crates/jobs/src/pipeline.rs` reuses buffers).
  - **Again with the files in flight bounded by count too** (`Options::slots`; the pool then holds at most that
    many buffers, reused and grown in place, and the readers' channel has that many places), 2026-11-02. The
    first 400 of the same files (2.6 GB), the same method, three rounds of slots × budget, medians in MB/s:

    | Slots \ budget                          | 128 MiB | 240 MiB | 512 MiB |
    |-----------------------------------------|--------:|--------:|--------:|
    | 20 (readers + workers)                  |     249 |     271 |     272 |
    | 32 (readers + 2 × workers, the default) |     261 |     273 |     273 |
    | 56 (readers + 4 × workers)              |     265 |     274 |     273 |
    | no bound by count                       |     261 |     273 |     273 |

    The runs of a configuration were within 0.4 s of each other (9.6–10.1 s, but for 20 at 128 MiB). The bound by
    count costs nothing from 32 slots on, and 240 MiB is still the knee, so both defaults are those. A first try
    on the 1,000 files was dropped: its third round ran 30% slower in every configuration, from some other load
    on the machine.
- **Paths over 260 characters.** std makes a long path verbatim (`\\?\`) itself, and the scanner's `CreateFileW` is
  handed the verbatim form (`crates/platform/src/native.rs`, `\\?\UNC\` for a share). FFmpeg reads its files through
  std (`crates/video/src/ffi.rs`), so it gets the long form too. Probed (ExifTool 13.60, a 375-character path): from
  the command line, a write and a read reach such a file with the plain path, and with `WindowsLongPath=1` too;
  through the stay-open argument file, with the plain path. The option isn't turned on.
- **Folders ending in a dot or a space.** A plain path drops the dot or space from a folder's name on Windows, so
  `D:\a.\x.jpg` opens `D:\a\x.jpg`; the verbatim form keeps it. Every stored path reaches the disk verbatim
  (`pg_platform::names::disk_path`). Probed (2026-11-10, Windows 10, folders `a.` and `a` side by side):
  - ExifTool 13.60 (the Windows install; re-probed on 13.64, the CI pin, 2026-11-25, with the same result) takes the verbatim form, through the stay-open argument file and from the command line, with a
    non-ASCII name too: `-Rating=5` on `\\?\…\a.\x.jpg` wrote `a.\x.jpg`, and on the plain path it wrote `a\x.jpg`.
    The write-back and the crop give it the verbatim path. (An earlier note here said ExifTool did not read `\\?\`:
    wrong for 13.60.)
  - The shell takes neither form: `SHCreateItemFromParsingName` parses the plain `a.` as `a`, and fails on any
    verbatim folder with `E_INVALIDARG`. The folder dialog starts at the nearest folder whose names survive.
  - Qt's `QFile` normalizes the path with `GetFullPathNameW`, which drops the dot even behind `\\?\`. The video
    player is handed the file already open (`pg_platform::file::player_handle`).
- **ExifTool's argument file and odd names.** Probed in WSL (Ubuntu-26.04, ExifTool 13.50), with absolute paths, as a
  rating write (`-charset filename=utf8`, `-XMP:Rating=4 -o out in`) through `-@`. The argument file carries a name
  exactly, except one with a line break (split at it) or one ending in a space, tab, vertical tab, form feed or CR
  (trimmed: "Can't create PNG files from scratch"). A leading space or tab, a space, tab or CR inside a name, `#`, `-`,
  a quote, `[CSTR]` and raw bytes all come through. The process-argument route carries a name's bytes exactly, and
  `crates/exiftool/src/lib.rs` (`needs_argv`) sends the names the argument file can't carry through it. But a name
  ending in whitespace still can't be written by either route: ExifTool takes the file's type from its extension
  (`png`, followed by a space), refuses it ("Can't create PNG files from scratch"), so the write fails with an error and leaves no copy.
  Its argument file lines are absolute paths: a relative name starting with `#` is a comment and one starting with `-`
  is an option. Windows can't hold any of these names; its surrogate names were probed separately (above).
  A `#[CSTR]` line (ExifTool's C-escape form, `\n`, `\r`, `\t`, `\"`, `\\`) carries the same names except those with
  `$` or `@`, which it rewrites (probed on both: WSL 13.50 and Windows 13.60). So it isn't a route for every name, and
  the code doesn't use it: a plain line carries `$` and `@` exactly, and the argument route carries the rest on Unix.
  On Windows the argument route can't carry a lone surrogate (Windows' argv is lossy), so the plain line is its route.
- **HDD read, path order (robocopy E:→D:): 70 MB/s, ~410 files/s** (consistent with the 557 files/s
  above, as robocopy also writes).
- **The harness embeds at only 80–117 img/s against 410 img/s of GPU capacity**, so decoding
  (PIL, Python DataLoader) is the bottleneck. The Rust decode path matters more than the model.

## Reading the catalog

A list is read through several connections at once (`ListPool`, `crates/catalog/src/browse/read/pool.rs`), each reading ahead around the pages it needs (`crates/sqlite/src/ahead.rs`). The read is the whole wait: one connection gives about 100,000 rows a second from the drive. The code names
these decisions by number.

| | Decision |
|---|---|
| LD2 | **Eight connections.** Twelve were 13 to 20% faster on the real catalog and hold more rows out of their turn |
| LD14 | **All read one state of the catalog,** by SQLite's snapshots. Without them, 1,981 of 2,000 starts saw more than one state while another connection wrote. Holding the write lock while they begin would work too, but one write transaction was seen to hold the catalog for 228 s |
| LD15 | **Reading ahead, not memory mapping.** Both are 1.5 to 1.6 times as fast as plain reads on the real catalog. With a mapping an error of the drive ends the app, since SQLite guards only its log's index against it |
| LD23 | **A commit in the log first.** SQLite gives no state while its log has had no commit since the file was opened, and a clean close leaves the log empty. The start makes one (`lifecycle::begin_run`), on a connection that stays open. Without it the list is read on one connection, and the log says so (`catalog.list_pool.no_snapshot`) |
| LD24 | **How much is read ahead:** 1 MiB on a hard disk, 64 KiB on a solid drive and on one of unknown kind |

- **How the reading ahead works.** Before SQLite reads a page, the block around it is read, unless the thread read that block among its last 64. SQLite then finds the next pages in the system's file cache. What the block holds is not used, so no old page can be taken for a new one, and an error of the drive stays an error of that
  read. It is a layer over SQLite's file system that only the list's connections open through.
- **How the pool works.** One connection cuts the list into pieces of about 5,000 photos from the name index and takes the state, one reads the totals, and eight read the pieces. Pieces are handed on in the list's order, with at most four pieces a reader read ahead. The eight share the page cache that one list connection had.
- **The cost:** the log can't start over while a state is held. With 200 MB written meanwhile it reached 196 MiB. And reading ahead reads the whole file for the full list: 45 GB, not 27.

**Measured on the real catalog** (97,672,357 photos, an NVMe drive, December 2026, by reading only):

| | Rows a second | The whole list |
|---|---|---|
| 1 connection | 96,000 to 108,000 | 16 min (calculated) |
| 4 | 273,000 to 362,000 | 5 min (calculated) |
| 8 | 506,000 to 560,000 | 197 s |
| 12 | 575,000 to 666,000 | 2.6 min (calculated) |
| 8, reading 64 KiB ahead | 739,000 to 1,153,000 | 102 s |

**By drive,** a made-up catalog of 3 million photos, cold, one run each, in rows a second:

| Read ahead | SATA solid, 8 connections | SATA solid, 1 | Hard disk, 8 | Hard disk, 1 |
|---|---|---|---|---|
| Nothing | 593,000 | 99,000 | 3,300 | 3,900 |
| 64 KiB | 891,000 | 242,000 | 8,800 | 5,800 |
| 256 KiB | 733,000 | 268,000 | 21,500 | 10,000 |
| 1 MiB | — | — | 23,400 | 15,000 |

When everything is in memory already, eight connections read 1.2 to 1.8 million rows a second with the reading ahead, against 1.8 to 2.1 million without. Not measured in the app: a cold read, a hard disk, and a filtered list. The layer's tests ran on Windows only.

## Drives: the spike (2026-11-17)

Input to the lanes ([LANES](LANES.md)). Run elevated, on this machine: a
D: NVMe, a C: SATA SSD, and E:, F:, G: SATA HDDs (disks 0 to 4).

- Volume GUID paths (`\\?\Volume{…}`) and drive-letter paths both open with **zero access rights** and return the same
  disk extents for C:, D:, E:, F: and G:.
- Bus type and seek penalty match `Get-PhysicalDisk` for all five disks: disk 0 (NVMe) and disk 1 (SATA SSD) have no
  seek penalty; disks 2, 3 and 4 (SATA HDDs) have one.
- Not tested: a non-admin account; a USB enclosure (its bridge can report "no seek penalty" for an HDD, so `pg_platform`
  treats a USB disk as `Unknown` unless it spins); a Storage Spaces or VHD disk; a folder-mounted volume.
- Work-list plans on the real schema (no `ANALYZE` runs, so these are what production gets): the import list with no
  retry sorts nothing; the retry list uses a temp B-tree; placeholders scan the lane's rows through the volume index;
  borders and hashes drive from `files` once the query puts it first (`CROSS JOIN`); the thumbs list since the checkpoint
  keeps `files_seq` only with `+f.volume`. Their timing at 2 M rows is not measured yet.

Not measured yet, and the lanes' tuning waits for it: readers per kind (8 is the rotational value from the earlier HDD
bench), the listing workers, and the two-drive throughput against the single lane.
