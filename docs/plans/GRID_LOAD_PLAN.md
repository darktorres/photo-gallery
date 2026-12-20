# Current grid: load time until the paged grid replaces it

> Record: content as of commit `b7552d42`, 2026-12-19.
> Probe results of 2026-12-19 are added (see Measurements). Nothing here is built.
> Figures are marked **recorded** (in another plan, with its evidence), **measured** (the probes in Measurements, on a synthetic
> library of 3 million photos), **calculated**, or **reasoned**.

**Goal.** Shorten the wait on the current whole-list grid, from opening a folder to the first rows and to the full list. This plan
covers only the time before `PAGED_GRID_PLAN` replaces the list (its Phase 5 switch). Anything built here that the paged grid
makes obsolete is dropped at that switch.

## Baseline (recorded)

| What | Figure | Source |
|---|---|---|
| Full list, 97,672,357 photos | 17.9 min, 8.4 GB | `PAGED_GRID_PLAN.md` lines 8–9 |
| List read inside the start | 20.7 min | `STARTUP_PLAN.md` line 800 |
| List rows a second, 1 / 4 / 8 connections | about 110,000 / 300,000 / 430,000 | `STARTUP_PLAN.md` line 806 (two short runs each, with the app reading at the same time) |
| Window freeze when the list arrives | 1.7 to 6.5 s; once 28.5 s when a big list was replaced | `STARTUP_PLAN.md` lines 129–131 |
| Joins read for each row | 8 (files, analysis, ratings, file writes, border marks, verdicts, fixes, the folder's volume) | `crates/catalog/src/browse/read/grid.rs` lines 26, 60–67 |
| Size of one kept row | 80 bytes (`Entry`) | `MERGE_PLAN.md` line 4 |

## Status

A row changes state only when its evidence (a commit, a test or a log) is in the row.

| ID | Lever | State | Evidence | Next |
|---|---|---|---|---|
| L1 | Stream name order, paint rows as they arrive | Measured; design confirmed; not built | Measurements M2; `layout.rs` `justify_into` is a single greedy pass, so a row depends only on the photos before it | Build with `STARTUP_PLAN` 6.1 (LD3) |
| L2 | Narrow the read; read cell columns only for visible cells | Measured; not built | Measurements M3: five cell joins are 32% of the warm CPU per row; decoding the columns is about 40% | Build the narrowed query and measure it on the same probe |
| L3 | Slim the kept row | Calculated only | 80 bytes × 3,015,000 photos = 241 MB here; × 97,672,357 ≈ 7.8 GB, consistent with the recorded 8.4 GB | Measure the real list's memory (needs a probe that builds `Entry`) |
| L4 | Chunked model updates, so the window does not freeze | Measured, one size, windowed, three runs | Measurement M6: the UI thread is blocked 155–219 ms when a 3,015,000-row list arrives. The model build (settle, swap, plan) is 78–95 ms of that; the `loaded` signal 67–122 ms; the Qt insert itself is not separated | Decide whether to chunk the build or the signal; measure at a second size first |
| L5 | Connections: a default of four, eight only if the drive keeps up | Measured warm; cold figure recorded; real catalog warm (M7) is noisy, 0.4–2.2 M rows a second | Measurements M4: warm rate rises to four connections and levels off; four uses about 3.2 cores | Cold repeat on a quiet machine |
| L6 | Page cache and memory mapping for the grid's reader | Not valid: M5's "cold" runs were cache-warm (see the correction under M5) | M5's numbers are not drive reads; nothing measured yet on a cold file | Evict the file cache (elevated session or a reboot), then re-measure on the real catalog |
| L7 | An index per sort, used for the unfiltered whole-library list | Not started; conflicts with G4 | — | Decision (see below) |

## Levers

### L1. Stream name order, paint as it arrives

Today's rows depend only on the photos before them (`PAGED_GRID_PLAN.md` line 409). So in name order the first rows can be laid
out as soon as their photos are read, and nothing in storage has to change.

- **Effect:** the first screen can show after the first few hundred photos. The paged plan's probe measured 6–18 ms for the first
  500 in name order, but on its own design, so this is unmeasured for the current query.
- **Limit:** sorted orders need the whole list before the first row, so this helps name order only. The scrollbar total already
  comes from `folders.present`.
- **Work:** the reader sends chunks in order, and the model and layout append to what they have.
- **Overlap:** `STARTUP_PLAN` 6.1 describes the same change. The two plans should not each build it.
- **Check first:** the claim that the layout is prefix-determined, in `crates/client/src/layout.rs`.

### L2. Narrow the read; read cell columns only for visible cells

- The layout needs size, orientation and crop for every photo. Those stay in the full pass.
- The rest (rating, verdict, fix mark, border mark, write status, turn queue, volume) is drawn only in a cell. Those can be read for
  the visible cells only.
- **Effect:** about six of the eight joins leave the full pass.
- **Risk:** the layout must not depend on a column that moves to the deferred read.

### L3. Slim the kept row

- `Entry` is 80 bytes, about 8 GB for the full list. A row with the aspect, the link id and a few flags, with the rest fetched on
  demand, would be much smaller.
- The non-name sorts currently keep a `Value` and an `Entry` per photo for the Rust sort (`grid.rs` line 230). A slim row would
  sort keys and indexes instead.
- **Effect:** less memory, a shorter sort, and less work for the window (see L4).
- **Cost:** a second representation of a photo for the view, and the code that fetches details on demand.

### L4. Chunked model updates

- `STARTUP_PLAN` lines 129–131 record the window freezing when the list arrives. Appending in chunks on the Qt side removes the
  stall even if the total read time is unchanged.
- **Check:** how much of the freeze is the model build and how much is the Qt insert. Measure both.
- **Result (M6):** at 3,015,000 rows, the handler that applies a list holds the UI thread for 155–219 ms. Settle, swap and plan
  take 78–95 ms of it. The `loaded` signal takes 67–122 ms. The reset/insert spans read 0.0 ms, which I do not trust, so
  the Qt insert is not separated. Scaled linearly to 97.7 M photos that is about 5–7 s, which matches the recorded freeze
  (`STARTUP_PLAN` lines 129–131); the linear scaling is an extrapolation from one size.

### L5. Connections

- The recorded rates rise from about 110,000 rows a second at one connection to about 300,000 at four and 430,000 at eight.
- Four connections give about 70% of the eight-connection rate for half the cache, so four is the candidate default.
- The rates were taken while the app was also reading, and only two short runs each. Repeat them on a quiet machine before
  choosing.

### L6. Page cache and memory mapping

- The page cache is already set in bytes per role (`core.rs` lines 180–183).
- Nothing sets `mmap_size`. Memory mapping could cut the cost of random reads into `files` and `analysis` if the RAM is free.
- **Check:** the reads are cold from the drive, so the gain depends on free RAM. Measure with and without it.

### L7. An index per sort, for the unfiltered whole-library list

- An index would give the sorted order from SQLite and skip the Rust sort.
- It conflicts with G4 (no sort index updated during an import), and the paged plan rejected per-sort indexes for folder reads.
- Ranked last. It is kept here so the trade-off is on record.

## Decisions

| ID | Question | Options | Status |
|---|---|---|---|
| LD1 | Whether to accept L7, with its import cost against G4 | Accept and record an exception to G4; or reject | Open (needs your decision) |
| LD2 | Default connections for the grid's reader | Four, with eight when the drive keeps up; or eight | Open. The warm measurements show no gain past four (M4); the cold repeat decides |
| LD3 | Whether L1 and `STARTUP_PLAN` 6.1 are built once, together | One build, with `STARTUP_PLAN` 6.1 marked done by it; or two builds | Open |

## Order of work

1. Measure the baseline for L1, L2 and L3 on a small synthetic catalog, not the real one (`feedback_small_probes`). Record the output
   in this plan.
2. L1, then L4, which together give the visible gain.
3. L2 and L3 together, measured before and after.
4. L5 and L6, on a quiet machine.
5. L7 only if LD1 is accepted.

Everything here is dropped at the paged plan's switch (`PAGED_GRID_PLAN` Phase 5).

## Measurements

Synthetic library: `first_import_probe` made 3,000,000 files, which became 3,015,000 links in 17,647 folders (769 MB catalog,
import output in `D:\PhotoGallery\synthetic\grid-load-import.txt`). `list_read_probe full-made-up` then gave them pixel sizes,
dates and types (`grid-load-madeup.txt`). The run folder is `D:\PhotoGallery\synthetic\grid-load-scratch` (the name must contain
"scratch" for the made-up step). Probe output: `D:\PhotoGallery\synthetic\grid-load-probes.txt`. Release build, Windows, 12
logical cores. The real library's catalog is 44.36 GB (checked 2026-12-19), so warm figures here do not carry over to it.

**M1. Probe change.** `MMAP_MIB` sets `PRAGMA mmap_size` on every probe connection (`list_read_probe/list.rs`, `Probe::open`).
Uncommitted. It was named `PG_MMAP_MIB` until the test-tools check failed on it (an unregistered `PG_*` name); the M5 runs used
the old name, so a re-run uses `MMAP_MIB`.

**M2. L1, first 500 rows in name order, 20 places (warm, no purge).** First read: least 1.6 ms, middle 3.8 ms, most 35.5 ms.
Second read: middle 4.2 ms, most 24.3 ms.

**M3. L2, the current statement, per row, 3 places × 1,000,000 rows.**

| Variant | µs a row |
|---|---|
| The whole statement | 2.56 |
| Same statement, its columns not read | 1.51 |
| Without the five cell joins (ratings, file writes, border marks, verdicts, fixes) | 1.74 |
| The name index alone | 0.22 |

- Decoding the columns is about 1.05 µs a row, which is about 40% of the whole.
- The five cell joins are about 0.82 µs a row, about 32%.
- Cold (purged, mmap off), the stage waits add 1.52 µs a row for `files` and 1.50 for `analysis`: the random reads are the
  expensive part cold, not the CPU.

**M4. L5, warm (not purged), 1,000,000 rows per connection, two rounds.**

| Connections | Rows a second, to the last one's end |
|---|---|
| 1 | 332,000 to 482,000 |
| 2 | 476,000 to 490,000 |
| 4 | 1,106,000 to 1,530,000 (3.2 cores) |
| 8 | 1,233,000 to 1,499,000 (4.5 to 5.2 cores) |
| 12 | 1,463,000 to 1,516,000 (5.1 to 5.4 cores) |

Warm, the gain stops at four connections. These are not the cold rates recorded for the real library (110,000 / 300,000 /
430,000, `STARTUP_PLAN` line 806), which were a drive-bound run.

**M5. L6, "cold" (purged before each run), `stages` at 3 places × 1,000,000 rows. NOT COLD: see the note below the table.**

| | Summed stage waits, µs a row | Cached read, µs a row |
|---|---|---|
| `PRAGMA mmap_size` 0 | 4.96 | 2.16 |
| `PRAGMA mmap_size` 1 GiB | 2.07 | 1.80 |

One pair of runs. The catalog (0.77 GB) fits in the mapping, so the real 44 GB catalog will show less of this.

**Correction (found when preparing the real-catalog run):** the probe's "purge" does not evict the file cache. `drop_cache`
in `chunks.rs` only opens the file with `FILE_FLAG_NO_BUFFERING`, which does not drop the pages Windows already holds. The
machine has 64 GB of RAM, and the 0.77 GB catalog was cached after its first pass, so these figures are cache-warm, not
drive reads. They are not evidence for or against L6 until re-measured. Evicting the cache on Windows needs an elevated
session (the standby list) or a reboot; this session is not elevated.

**M6. L4, windowed, the release `gallery.exe` on the synthetic catalog (3,015,000 links), in a scratch home (`PG_HOME` and `PG_CATALOG_DIR` set, `PG_PREFS` unset). Three runs, each closed after its window opened.**

Timings are the spans `L4.*` added around the model's steps (since removed from the source; the release binary still has them).

| Run | Settle | Swap | Plan | Reset/insert | `loaded` | Handler (`ui.dispatch_slow`) |
|---|---|---|---|---|---|---|
| 1 | 18 | 41 | 41 | 0.0 | 69 | 171 |
| 2 | 15 | 33 | 40 | 0.0 | 67 | 155 |
| 3 | 19 | 30 | 46 | 0.0 | 122 | 219 |

Milliseconds. The list read (`ui.refresh`, 5.4–5.9 s in these runs) runs on the reader thread before this handler and is not part of
the freeze. The first session, the first open after the catalog was written, took 10.7 s for the same read.

Not established: why the reset/insert spans read 0.0 ms when the same handler does the 3 M-row plan in 40 ms. One size only.
The runs did not record the machine's other load.

**M7. L5 on the real catalog (`D:\PhotoGallery\home\catalog\catalog.sqlite`, 44.36 GB), `threads`, read-only, 100,000 rows a place, the app closed.** Warm-only: no cache eviction was possible (see M5's correction), so the state of the cache was not controlled. Rows a second, summed over places; the first column is rows a second to the last place's end.

| Connections | Round 0: rows/s (last end) | Round 0: summed | Round 1: rows/s (last end) | Round 1: summed |
|---|---|---|---|---|
| 1 | 419,061 | 438,301 | 523,604 | 549,348 |
| 2 | 936,593 | 1,050,889 | 943,822 | 1,096,229 |
| 4 | 1,450,199 | 1,630,313 | 986,428 | 1,218,572 |
| 8 | 2,003,089 | 2,232,502 | 487,735 | 530,304 |
| 12 | 1,978,506 | 2,161,675 | 609,462 | 724,168 |

Two earlier runs of this same probe (one round, 100,000 rows a place) gave 95,000 to 596,000 rows a second, so the first
read after other work is far slower. Round 1 at 8 and 12 connections is 4× slower than round 0 at the same settings, and
the cause is not known. This is not a clean scaling curve: the warm figures vary by a factor of four between rounds, and
the catalog (44 GB) does not fit in the roughly 16 GB free. Output: `D:\PhotoGallery\synthetic\real-threads-small-2rounds.txt`
and `real-threads-small.txt`.

**M5 test, added here:** after the probe's `purge`, the same 200 page offsets were read at cache speed (6.5 µs each, against 12.6 µs before the purge), so `purge` does not evict the file cache. The purge's own printed time (122–129 µs a page) is not explained.

**Not measured.** L3 (the real list's memory: it needs a probe that builds `Entry`), the Qt insert on its own (see M6), L4 at a second catalog size, and any cold read of the real catalog (L5 and L6 both need an elevated session or a reboot to evict the cache).

## Not checked

- The real library's cold rates, for L5 and L6. Those need the drive, and the real catalog is large (`feedback_no_unasked_volume_scans`). M7 gives only warm figures, for 100,000 rows a place.
- Whether memory mapping helps when the catalog is larger than RAM.
- Repeats: each cold figure is one pair of runs.
- The share of the freeze that comes from the Qt insert (M6: the reset/insert spans read 0.0 ms, so it is not separated); and whether the handler scales linearly with the rows (one size only).
