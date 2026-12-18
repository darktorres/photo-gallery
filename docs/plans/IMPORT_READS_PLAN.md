# Import reads, round 3: measure what matters first, then act

> Record: content as of commit `1b361db7`, 2026-11-21.
> (Status, 2026-12-18: the code cited below has moved since. The gallery CLI is gone (`dce78ba0`); `pg-perf`, `PG_PERF_LOG` and `--perf` are gone (`094bc085`); the pass byte budget is gone (`14856c5f`); readers are tuned per drive (`71d9b1f2`, `01f6b2da`, `89bd8f23`). Line references are re-checked at HEAD where noted below. The steps and their measurements were not re-run.)

## Context

d8039b54 (JPEG up to the end of its header) and 1b1544c8 (PNG at its two ends) made the import read 16-64 KiB per
JPEG/PNG. The user asked whether more is possible, for these, the other file types and video. Two rounds of
adversarial review (six independent reviews) reshaped the plan; this version folds in round 2.

Facts the plan now rests on (verified 2026-11-17):

- The tree is clean at HEAD 59d496ec; the perf work is committed (f687d0b7: `crates/perf`, `PG_PERF_LOG`, the
  `import.store` tally, `gallery perf`; since removed: `crates/perf` and `PG_PERF_LOG` in `094bc085`, `gallery perf` with the CLI in `dce78ba0`; the tally is the span class at `crates/import/src/lib.rs:252`). HEAD raised `IMPORT_VERSION` 2 -> 3, so baselines and scratch catalogs are
  built at HEAD. (A snapshot of 2026-11-17. Commit 7deed676 ("Versions: key version, mark policy, writer guards, reset to 1 (phase 3)") later reset `IMPORT_VERSION` to 1; `crates/model/src/versions.rs:25` says 1 now.)
- The library is one root, `D:\PhotoGallery\datasets\pinterest` (690 folders), all on D: (Kingston NV2 NVMe):
  187,616 JPEGs (27.8 GB, avg 148 KB), 875 WebM + 837 MP4 (4.1 GB), 141 PNG, 51 WebP, no GIF/TIFF/BMP. Hard disks:
  G: (Toshiba MQ01ABD100 laptop HDD, holds `wallhere`) and E: (Seagate Exos 24 TB, the HDD the 70M-library notes in
  `IO.md` refer to; its bench copies were deleted by the user).
- The grid shows files before the import ends (`catalog/src/browse/read/grid.rs:26`: width/height 0 until imported; the analysis join is at `:60`, and `:41` is now a doc comment),
  and visible thumbnails are made on demand (`app/src/images.rs:220`). So the import mainly fixes layout; the
  Thumbs pass reads every file whole after it (`crates/library/src/passes.rs:524` and `crates/thumbs/src/lib.rs:746`; `runner.rs:497` is now a test, and the order is a keyset walk of `files_present_order` in `crates/thumbs/src/pending.rs`, in MFT order).
- At ~14k files/s the NVMe import reads the library's JPEGs in ~13 s; a writer at ~0.1 ms/file (an estimate from
  instruction counts, `PROFILING.md:1032`) would cap it near 10k/s.

**The question that decides everything: did the header-only import make import + thumbnails slower on a hard disk?**
Before d8039b54 the 256 KiB prefix read a whole 148 KB JPEG and left it in the file cache for the Thumbs pass; now the
import reads 16 KiB with read-ahead off, so the Thumbs pass may seek to every file a second time. On NVMe that likely
doesn't matter; on an HDD it could outweigh the import's gain.

## Step 1: two deciding measurements (no product code)

Rules: the app closed (it runs on the live catalog), SysMain noted, Defender state noted (off here, on for most users);
cold = `purge.ps1` (made to fail on a non-zero NTSTATUS; committed under `tools/` so it can be reproduced; committed in `89bd8f23`, and it exits 1 on any status other than success, `tools/purge.ps1:5`) plus, on a
hard disk, evicting the drive's own cache (the 4,000 random 128 KiB raw reads that worked on E:) or a fresh block per
round; folders re-listed after the purge (warm directory indexes, as after a scan). 3 rounds per configuration in
rotating order, median and range; a difference counts only when the medians lie outside both ranges. Scratch
catalogs only (`--home D:\PhotoGallery\scratch\import_reads\...`; `--catalog-dir` belonged to the removed CLI, and `pg-driver run` takes `--home`, with `--create` for a new one), a fresh copy of one scanned catalog per run.
The removed perf log's printed verdict (60% thresholds, `perf/src/lib.rs:613-620`) is gone. The pass verdict is now `busiest_stage` (`crates/jobs/src/pipeline.rs:705`: the largest share wins, with no threshold); the fields are the decision rule.

M1. NVMe, the whole library, HEAD, defaults: `pg-driver run --passes import` (2026-12-18: this command already exists; the reader sweep for M1 is `--pin-readers` (`crates/driver/src/main.rs:86`), one run per reader count) (the `gallery import --no-dups` subcommand and `PG_PERF_LOG` are gone; the pipeline report fields, such as `writer_busy_pct`, go to the run log). `writer_busy_pct >= 90`
means writer-bound (then deeper queues are dead on NVMe); also `workers_wait_reads_pct`, the `import.store` tally,
readers' CPU time. Then `pg-driver run --passes thumbs --height <PX>` on the same catalog (`gallery thumbs` is gone; without a height the pass does nothing, `crates/library/src/passes.rs:527-529`): the end-to-end time (scan + import + thumbs) is the
baseline every later change is judged by.

M2. HDD, HEAD vs 1b1544c8 (the 256 KiB prefix), import + thumbs end-to-end on a fixed block of ~10k library JPEGs
copied once to E: (and the `wallhere` JPEGs on G:). Records each pass's time and the total.

## Step 2: act on M1/M2

- **If M2 shows HEAD slower end-to-end on the HDD**: the fix is the HDD read rule, not a deeper queue. Candidates,
  measured the same way, in this order: (a) on a drive with a seek penalty, read files under a size threshold whole
  (one seek; the Thumbs pass then finds them cached while the cache holds the pass); (b) run Import and Thumbs in
  batches over the same files, so the thumbnails are made while the files are cached (works whatever the cache size,
  e.g. for the 70M library). The drive kind exists today (`pg_platform::drive`, `parse_seek_penalty` at `crates/platform/src/drive.rs:313`; the HDD read rule itself is not built). The drive kind comes from `IOCTL_STORAGE_QUERY_PROPERTY` /
  `StorageDeviceSeekPenaltyProperty` per volume in `pg-platform` (Linux: `/sys/dev/block/M:m/queue/rotational`; other
  platforms: unknown), with "unknown" or a failed query treated as no seek penalty (the rule's choice; the reader tuner starts an unknown drive at one reader, `crates/jobs/src/tuner.rs:281-283`). A pass whose
  pending files span volumes applies the rule per file by its volume (the read closure sees the item; no per-pass
  `Options` change needed).
- **If M1 shows NVMe read-bound (writer < 90%)**: a single deeper default for the import's readers. A sweep 8/16/32/64
  with `--slots` and `--buffer-mb` pinned to what the change would adopt (both flags are gone: `--readers` and the slot counts were removed, and the driver's only pin is `--pin-readers N`, `crates/driver/src/main.rs:86`, with slots following from the count;
  `args.rs:53-55`, in the removed `crates/cli`). Adopted as `Options::header_reads` for the app's import (no such field exists; the import's options are `cx.inner.options(TunedPass::Import)`, `crates/library/src/passes.rs:383`, which tunes readers up to 16 unless pinned) and for the removed `gallery import`
  (`PipelineArgs` is gone with `crates/cli`). Status: the byte budget and its admission checks are gone (`14856c5f`), and the pass is bounded by its slot count alone, with no byte cap, by decision (`crates/jobs/src/pipeline.rs:8-12`). The bound text that follows still names a budget and is out of date: budget + readers x
  `GATHER_CAP` + one whole file (removed: gather admissions, `pipeline.rs:583,737`, and growth accounting,
  `:674-685,787`). With 32+ readers (only a pinned run gets past `MAX_READERS` = 16, `crates/jobs/src/tuner.rs:35`), measure the pool's `notify_all` wakeups (`crates/jobs/src/pipeline.rs:2926, :2945, :2954, :2959`, in `impl Pool`) and the per-item
  checkpoint mutex (`crates/jobs/src/control.rs:567`, in `checkpoint_until`) through readers' CPU time; wake only the next item's reader if it shows. No
  per-drive depth unless the sweep shows NVMe and HDD optima conflict. Status: a per-drive depth already exists. Each lane (one physical drive) has its own reader tuner, with a prior by drive kind (`crates/jobs/src/tuner.rs:281-283`) and learned profiles per drive (`crates/library/src/tuning.rs`, `71d9b1f2`). UI check: a probe opening unbuffered, fresh
  files on the same disk every 200 ms, p95 during the import <= 2x idle.
- **If neither**: the reads are done; report that, with the numbers, and update `IO.md`/`STORAGE.md` (they still say
  decoding bounds the import above ~1,600 files/s and "8 readers ... plain std::fs::File reads"). Status: `docs/reference/IO.md:55` still has the ~1,600 files/s line; `STORAGE.md:18-19` now says `pg_jobs::pipeline::READERS` (8) is only the default reader count, and library lanes tune each pass up to `MAX_READERS` (16) unless pinned.

Outside reads, and bigger for a new library on any disk (to raise with the user, not built in this plan): import the
shown folder first, so the first screen is laid out in well under a second however long the whole import takes. It
needs its own plan (how the grid lays out width-0 cells; the import's order from the grid's query).

## Lower value, kept as decided with the user (after Step 2)

The round-2 value review recommends cutting both: they save under a second on NVMe for this library.

- **Video (B)**: a probe-only open in `Input::open` (`video/src/ffi.rs:113`): a 32 KiB I/O buffer (ffprobe n9.0.2 reads
  ~64 KB of a library MP4, ~110-140 KB of a WebM; the crate's 256 KiB buffer is the cost) and a random-access open (a
  `&Path` variant of `open_read_random` in `pg-platform`, matching std's long-path and NUL handling so `Error::Unreadable` (which replaced `Unopened` in `389d81f8`) and
  error texts don't change). `frame_into`/`frame` (thumbnails, viewer) keep 256 KiB and read-ahead. No change to
  `find_stream_info` or `Decoder::open` (status: since `809183c9` the size and sample aspect ratio come from the stream's parameters, so no decoder is opened for them, `crates/video/src/lib.rs:137-148`; `Decoder::open` is used only by the frame path). Both modes reachable from outside the crate
  (a hidden `probe_with(path, Open)`). Check: `probe_check` compares the whole `Result<Probe>` and counts seeks, over
  the library videos and a generated set (ffmpeg CLI as `crates/library/tests/video.rs:87-122` (`encode_clips`): HEVC MOV with/without
  faststart, rotated, fragmented, MKV, AVI, MPEG-PS, truncated, no moov, junk); tests in `crates/library/tests/video.rs`
  as relative checks (probe-only == full), since Linux CI's apt FFmpeg differs.
- **WebP and BMP gathers (C)**; TIFF deferred (decided). Corrected design:
  - API: a gather needs a third outcome, "read whole now" (a budgeted, unserialized whole read), so a many-frame WebP
    doesn't go through the serialized `read_the_rest` (it is gone, removed in `71d9b1f2`; the unserialized `read_rest`, `crates/jobs/src/pipeline.rs:2655`, is what the gather's fallbacks call, at `:2693`, `:2725` and `:2769`); `Read::Gather`'s fn returns `Gathered | Whole | Fallback`. 2026-12-18: the unserialized whole read that a gather falls back to is at `crates/jobs/src/pipeline.rs:2760-2769`. Whether `Whole` is still needed is an owner decision.
  - WebP (fork `image-webp` 1e9023c `decoder.rs`, `extended.rs`; `container/src/lib.rs:726-867` (`webp_chunks` at `:726`, `WebpAnimation` at `:840-867`)): `None` unless the top
    walk ends exactly at RIFF size + 8 == file length; `None` for a VP8X < 10 bytes, a simple VP8 < 10, a VP8L < 5;
    every VP8X's data kept (`WebpAnimation::see` ORs each one's flag); ANIM, EXIF, XMP whole; image payloads cut (VP8 to
    10, VP8L to 5); the first ANMF keeps its subchunk headers whatever the flag; later ANMFs cut to `min(size, 24)`;
    sizes rewritten. Its own RIFF header reader.
  - BMP: a `min(size, 16 KiB)` prefix when the file starts with `BM` (checked inline: `pg-container`'s only internal dependency is `pg-model` (`crates/container/Cargo.toml`), so it is not shared with
    `pg-codec`, which `tools/crate-layers.txt:24` does not allow `container` to use).
  - Tests: fixtures in `pg_codec::fixtures` behind its `fixture` feature (the `[bans]` `image` and `webp` entries allow `webp`/`image`
    only there), including files written by the app's own WebP rewrite (`crates/codec/src/rewrite/webp.rs` (the rewrite tree moved from `pg-edit` to `pg-codec`, `8e96dbd4`));
    analysis-equality tests in `pg-import` (new dev-dependencies: `pg-codec` with `fixture`, `proptest`), comparing
    error texts too; proptest case count was pinned as `container/src/lib.rs:1295` until `22940ebc` removed that line. The proptest block is now at `container/src/lib.rs:1382` and runs proptest's default count.

## Applies to every change

- `gather_check` counts a gather `Err` as a difference (compared as the stored "read: ..." text) instead of stopping at
  `?` (still open: the `?` calls are at `crates/import/examples/gather_check.rs:86` and `:88`; `:69-71` is argument parsing).
- A gather error re-stats the file; a changed size is "changed while read", not a failure (`Positioned::read`'s
  `read_exact`, `container/src/lib.rs:456`, in `Positioned`).
- `IMPORT_VERSION` is not bumped: the facts are exact (failure texts may differ, which only matters to
  `--retry-errors`).
- Docs: `IO.md` (entries say where and when, newest first, cite the base commit and that the change was uncommitted),
  `STORAGE.md:17-19,28,33-35` (the reader-count text and the HDD and NVMe rows), `crates/README.md:373-379` (the Import paragraph; `:336-341` is catalog text now), `pipeline.rs:4-6` (still correct), `args.rs:32-33` (in the removed `crates/cli`, gone since `dce78ba0`), `import/src/lib.rs:7-9` (still correct; the read comment at `:140` has moved),
  `video/src/ffi/io.rs:13` comment as each change lands.
- Constraints: native PowerShell build with `.env` and PG_QT_DIR, no WSL, no full Qt build; examples and the baseline
  binaries are built up front for Step 1 (measurement needs them), product code per change built once; no commits or
  branches until asked.

## Verification

- Step 1's numbers decide Step 2; each adopted change is re-measured the same way (end-to-end, not only import files/s).
- `cargo test` for the crates touched, the library video tests with ffmpeg present, `just lint`.
- Exactness: `gather_check` / `probe_check` 0 differences, errors included.
