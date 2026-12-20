# Current grid: load time until the paged grid replaces it

> Record: content as of commit `0e3f0637`, 2026-12-19.
> Probe results of 2026-12-19 are added (see Measurements). Nothing here is built.
> Figures are marked **recorded** (in another plan, with its evidence), **measured** (the probes in Measurements: on a synthetic
> library of 3 million photos, except M7, which is on the real catalog), **calculated**, or **reasoned**.

**Goal.** Shorten the wait on the current whole-list grid, from opening a folder to the first rows and to the full list. This plan
covers only the time before `PAGED_GRID_PLAN` replaces the list (its Phase 5 switch). Anything built here that the paged grid
makes obsolete is dropped at that switch.

**Constraint.** The bounded-memory rule says no structure may grow with the library (`project_memory_bounded_in_n_no_caps`).
The current whole-list grid breaks it: it holds about 8 GB of entries for the full list. None of L1–L7 meets the rule. L3
shrinks the row and L1 streams the list, but only the paged plan removes the growth.

## Baseline (recorded)

| What | Figure | Source |
|---|---|---|
| Full list, 97,672,357 photos | 17.9 min, 8.4 GB | `PAGED_GRID_PLAN.md` lines 8–9 |
| List read inside the start | 20.7 min | `STARTUP_PLAN.md` line 800 |
| List rows a second, 1 / 4 / 8 connections | about 110,000 / 300,000 / 430,000 | `STARTUP_PLAN.md` line 806 (two short runs each, with the app reading at the same time) |
| Window freeze when the list arrives | 1.7 to 6.5 s; once 28.5 s and once 41.9 s when a big list was replaced | `STARTUP_PLAN.md` lines 129–131 |
| Joins read for each row | 8 (files, analysis, ratings, file writes, border marks, verdicts, fixes, the folder's volume) | `crates/catalog/src/browse/read/grid.rs` lines 26, 60–67 |
| Size of one kept row | 80 bytes (`Entry`) | `crates/model/src/grid.rs` line 76 (a const assert on `size_of::<Entry>()`) |

## Status

A row changes state only when its evidence (a commit, a test or a log) is in the row.

| ID | Lever | State | Evidence | Next |
|---|---|---|---|---|
| L1 | Stream name order, paint rows as they arrive | Measured; design confirmed; not built | Measurements M2; `layout.rs` `justify_into` is a single greedy pass, so a row depends only on the photos before it | Build with `STARTUP_PLAN` 6.1 (LD3) |
| L2 | Narrow the read; read cell columns only for visible cells | Measured; not built | Measurements M3: the four deferrable cell joins are about 0.5 µs a row (about 21%, measured one at a time); decoding the columns is about 40%; the `file_writes` join stays, since the layout needs it (see L2) | Build the narrowed query and measure it on the same probe |
| L3 | Slim the kept row | Calculated only | 80 bytes × 3,015,000 photos = 241 MB here; × 97,672,357 ≈ 7.8 GB (decimal). `STARTUP_PLAN` records 7.8 GB and `PAGED_GRID_PLAN` 8.4 GB; the gap of about 0.6 GB is not explained | Measure the real list's memory (needs a probe that builds `Entry`) |
| L4 | Chunked model updates, so the window does not freeze | Measured, one size, windowed, three runs | Measurement M6: the UI thread is blocked 155–218 ms when a 3,015,000-row list arrives. The model build (settle, swap, plan) is 88–100 ms of that; the `loaded` signal 67–122 ms; the Qt insert itself is not separated | Decide whether to chunk the build or the signal; measure at a second size first |
| L5 | Connections: the default to choose (four or eight), eight only if the drive keeps up | Measured, cache not controlled; cold figure recorded; real catalog, cache not controlled (M7), is noisy, 0.4–2.2 M rows a second | Measurements M4: the rate rises to four connections and levels off; four uses about 3.2 to 3.3 cores. M7 on the real catalog rises to eight in one round and not in the other | Cold repeat on a quiet machine (needs an elevated session or a reboot) |
| L6 | Page cache and memory mapping for the grid's reader | Not valid: M5's "cold" runs were cache-warm (see the correction under M5) | M5's numbers are not drive reads; nothing measured yet on a cold file. Its M3 companion, the cold stage waits, is withdrawn too | Evict the file cache (elevated session or a reboot), then re-measure on the real catalog |
| L7 | An index per sort, used for the unfiltered whole-library list | Not started; conflicts with G4 | — | Decision (see below) |

## Levers

### L1. Stream name order, paint as it arrives

Today's rows depend only on the photos before them (`PAGED_GRID_PLAN.md` line 409). So in name order the first rows can be laid
out as soon as their photos are read, and nothing in storage has to change.

- **Effect:** the first screen can show after the first few hundred photos. The paged plan's probe measured 6–18 ms for the first
  500 in name order, on its own design. The current query was measured at 12–22 ms for the first 500 rows at 8 places
  (`STARTUP_PLAN` line 801).
- **Limit:** sorted orders need the whole list before the first row, so L1 gives them nothing. It helps name order only. The scrollbar total already
  comes from `folders.present` (`total_sql`, `crates/catalog/src/browse/read/grid.rs` lines 243–248). `STARTUP_PLAN` line 130
  says the grid counts the links for about 200 s; that is out of date for this code (`STARTUP_PLAN` line 800 says the count is gone).
- **Work:** the reader sends chunks in order, and the model and layout append to what they have.
- **Overlap:** `STARTUP_PLAN` 6.1 is a `LIMIT` first page that the full list then replaces (`STARTUP_PLAN` lines 575–581). L1
  streams the whole list in order. They have different scopes; LD3 chooses between building one or both.
- **Checked:** `greedy` in `crates/client/src/layout.rs` closes a row using only the photos up to it, so a closed row is
  prefix-determined. The last open row is sized from the total count, so it is final only when the list ends.

### L2. Narrow the read; read cell columns only for visible cells

- The layout reads the aspect (`Entry::aspect`, `crates/model/src/grid.rs` line 179): the analysis width and height, and the
  pending quarter turns, which swap the axes (`shown_size`, line 174). The pending turns are the `file_writes` rotation row:
  `entry_from_row` reads column 8 of the grid query, `coalesce(w.value, 0)`, as `pending_turns`. So `files`, `analysis` and
  `file_writes` (rotation) stay in the full pass.
- The layout does not read orientation, crop or borders. `Entry::content` uses the crop and borders, and the writers call it
  (`crates/catalog/src/writers.rs` line 2600).
- Ratings, border marks, verdicts, fix marks and the volume can be read for the visible cells only.
- **Effect:** five of the eight joins leave the full pass: ratings, border marks, verdicts, fixes and volume.
- **Risk:** the layout must not depend on a column that moves to the deferred read. The current layout reads none of them.
- **Risks (item 10):** while scrolling, each visible cell needs its ratings, marks and volume. Those reads must follow the
  scroll, cancel when their cells leave the view, and not block the list. A cell still loading shows without its marks. The
  plan has not sized that.

### L3. Slim the kept row

- `Entry` is 80 bytes, about 8 GB for the full list. A row with the aspect, the link id and a few flags, with the rest fetched on
  demand, would be much smaller.
- The non-name sorts currently keep a `Value` and an `Entry` per photo for the Rust sort (`crates/catalog/src/browse/read/grid.rs` line 230). A slim row would
  sort keys and indexes instead.
- **Effect:** less memory, a shorter sort, and less work for the window (see L4). The sort is unmeasured. A reasoned estimate
  for 97.7 M entries is about 2.6 billion comparisons, single-threaded (`sort_by`). M8 is meant to measure it.
- **Cost:** a second representation of a photo for the view, and the code that fetches details on demand.

### L4. Chunked model updates

- `STARTUP_PLAN` lines 129–131 record the window freezing when the list arrives. Appending in chunks on the Qt side removes the
  stall even if the total read time is unchanged (**reasoned**, not measured).
- **Check:** how much of the freeze is the model build and how much is the Qt insert. Answered in part by M6: the model build
  and the `loaded` signal are measured; the Qt insert is not separated.
- **Depends on L1 (item 7):** the reader hands over one list in one `Vec`, which `apply` takes whole. Chunking the model alone
  does not stop the freeze while the reader sends everything at once. L4 needs L1's chunks first.
- **Result (M6):** at 3,015,000 rows, the handler that applies a list holds the UI thread for 155–218 ms (its dispatch record). Settle, swap and plan
  take 88–100 ms of it. The `loaded` signal takes 67–122 ms. The reset/insert spans read 0.0 ms, which is not trusted, so
  the Qt insert is not separated. Scaled linearly to 97.7 M photos that is about 5–7 s, which is partly consistent with the recorded freeze
  (`STARTUP_PLAN` lines 129–131). It does not explain the 28.5 s and 41.9 s freezes. The linear scaling is an extrapolation from one size.

### L5. Connections

- The recorded rates rise from about 110,000 rows a second at one connection to about 300,000 at four and 430,000 at eight.
- The rates were taken while the app was also reading, and only two short runs each. Repeat them on a quiet machine before
  choosing. A cold repeat needs an elevated session or a reboot (see M5); LD2 waits on it.
- **Cache per connection (item 1):** the probe divides one 256 MiB cache across its connections. The grid reader's cache is 256 MiB
  (`crates/catalog/src/core.rs` test, line 772), so a real pool gives each connection that much, and the total grows with the
  count. The M4 figures therefore do not show that design's memory or speed. The claim "four connections give about 70% of the
  eight-connection rate for half the cache" is withdrawn. The probe divides one
  fixed cache across the connections, so its total does not change with the count.
- **Reader (item 2):** the grid has one reader connection on one thread (`crates/app/src/reader.rs`, `Role::Grid` at line 218),
  which also serves the folder tree, the filter counts and the details. More connections need a reader pool, with its own
  scheduling and cancellation. That is a design decision the plan does not yet make.
- **Drive (item 3):** the M4 plateau is not CPU-bound (3.2–5.4 of 12 logical cores), and its cause is unknown. The claim that
  the drive limits it is not shown; a cold run would test it.
- **Risk (item 10):** a pool's extra connections compete with scans and imports on the same machine.

### L6. Page cache and memory mapping

- The page cache is already set in bytes per role (`crates/catalog/src/core.rs` lines 180–184).
- Nothing in the app sets `mmap_size`; only the probe does, through `MMAP_MIB`. Memory mapping could cut the cost of random reads into `files` and `analysis` if the RAM is free (**reasoned**).
- **Check:** if the reads come from the drive, the gain depends on free RAM (**reasoned**, not tested). Measure with and without it.
- **Risk (item 11):** SQLite's memory-mapped reads while another process writes the same file, with WAL, are not checked here.
  Test that before any default.

### L7. An index per sort, for the unfiltered whole-library list

- An index would give the sorted order from SQLite and skip the Rust sort.
- It conflicts with G4 (no sort index updated during an import), and the paged plan rejected per-sort indexes (`PAGED_GRID_PLAN` lines 539–540).
- Ranked last. It is kept here so the trade-off is on record.

## Against the goal

The goal is the full-list wait. Projections from the recorded and measured rates, for the full library of 97,672,357
photos. They are read rates only: no sort, no tree or count, and for the warm rows no cache control (see M5).

| Rate | Source | Full list |
|---|---|---|
| 95,000 rows a second, one connection, real largest folder | M8 | about 17 min |
| 110,000 rows a second, one connection | `STARTUP_PLAN` line 806 (recorded) | 14.8 min |
| 300,000, four connections | `STARTUP_PLAN` line 806 (recorded) | 5.4 min |
| 430,000, eight connections | `STARTUP_PLAN` line 806 (recorded) | 3.8 min |
| 1,500,000, four connections, warm, synthetic | M4 | about 1.1 min |
| 2,000,000, eight connections, warm, real catalog | M7, round 0 | about 49 s |

No cold rate for the full library exists. The real largest folder read at about 10.5 µs a row (M8), one connection, which is
about 17 minutes over 97.7 M photos. That matches the recorded 17.9 min (`PAGED_GRID_PLAN` lines 8–9), so the baseline is
explained by the single-connection read rate, and the earlier 14.8 min projection at 110,000 rows a second was too fast. The
sort adds about 30 s for sorted orders (M8). The tree and count reads are not included.

## Decisions

| ID | Question | Options | Status |
|---|---|---|---|
| LD1 | Whether to accept L7, with its import cost against G4 | Accept and record an exception to G4; or reject | Open (needs your decision). Recommended: reject. It targets the code the paged plan replaces, and it conflicts with G4 |
| LD2 | Default connections for the grid's reader | Four, with eight when the drive keeps up; or eight | Open. M4 shows no gain past four; M7 (real catalog) rises to eight in round 0 and not in round 1. Undecided until a cold repeat. Recommended: defer, and measure with 256 MiB per connection, cold, before choosing |
| LD3 | Whether L1 and `STARTUP_PLAN` 6.1 are built once, together | One build, with `STARTUP_PLAN` 6.1 marked done by it; or two builds | Open. Recommended: one build, with L1 generalised from 6.1 |
| Excluded | A saved list of the library's rows, copied to disk | Excluded by a stored decision: grid pages come from SQLite's own index (`project_grid_pages_no_saved_list`) | Closed |

## Order of work

1. Measure the baseline for L1, L2 and L3 on a small synthetic catalog, not the real one (`feedback_small_probes`). Record the output
   in this plan. Partly done: M2 and M3 ran on the 3M-photo catalog, and L3 is not measured.
2. L1, then L4, which together give the visible gain.
3. L2 and L3 together, measured before and after.
4. L5 and L6, on a quiet machine.
5. L7 only if LD1 is accepted.

Everything here is dropped at the paged plan's switch (`PAGED_GRID_PLAN` Phase 5).

## Measurements

Synthetic library: `first_import_probe` made 3,000,000 files, which became 3,015,000 links (the import output counts 3,015,000 names) in 17,647 folders (769 MB catalog,
import output in `D:\PhotoGallery\synthetic\grid-load-import.txt`). `list_read_probe full-made-up` then gave them pixel sizes,
dates and types (`grid-load-madeup.txt`). The run folder is `D:\PhotoGallery\synthetic\grid-load-scratch` (the name must contain
"scratch" for the made-up step). Probe output: `D:\PhotoGallery\synthetic\grid-load-probes.txt`. Release build, Windows, 12
logical cores. The real library's catalog is 44.36 GB (checked 2026-12-19), so warm figures here do not carry over to it.

**M1. Probe change.** `MMAP_MIB` sets `PRAGMA mmap_size` on every probe connection (`list_read_probe/list.rs`, `Probe::open`).
Committed in `0e3f0637`. It was named `PG_MMAP_MIB` until the test-tools check failed on it (an unregistered `PG_*` name); the M5 runs used
the old name, so a re-run uses `MMAP_MIB`.

**M2. L1, first 500 rows in name order, 20 places (cache not controlled, no purge).** First read: least 1.6 ms, middle 3.8 ms, most 35.5 ms.
Second read: least 2.2 ms, middle 4.2 ms, most 24.3 ms.

**M3. L2, the current statement, per row, 3 places × 1,000,000 rows.** Cache state not controlled (no eviction, see M5).

| Variant | µs a row |
|---|---|
| The whole statement | 2.56 |
| Same statement, its columns not read | 1.51 |
| Without the five cell joins (ratings, file writes, border marks, verdicts, fixes) | 1.74 |
| The name index alone | 0.22 |
| The probe's "from Windows' file cache" variant (its own label; the cache state is not controlled, see M5) | 3.11 |

- Decoding the columns is about 1.05 µs a row, which is about 40% of the whole.
- The five cell joins are about 0.82 µs a row, about 32%. Those five include `file_writes`, which the layout needs (see L2).
  Measured one at a time, the four deferrable joins cost ratings 0.01, border marks 0.20, verdicts 0.14 and fixes 0.18 µs a
  row (about 0.53 in all; the single removals are not exactly additive). `file_writes` costs 0.17 and stays. The volume join
  was not measured.
- **Withdrawn:** the stage waits from the "cold" run (`files` +1.52, `analysis` +1.50 µs a row) and the claim that random reads
  are the expensive part cold. That run used the purge that does not evict the file cache (see M5), so these figures are
  cache-warm.

**M4. L5, cache not controlled (repeated, not purged), 1,000,000 rows per connection, two rounds.**

| Connections | Rows a second, to the last one's end |
|---|---|
| 1 | 332,000 to 482,000 |
| 2 | 476,000 to 490,000 |
| 4 | 1,106,000 to 1,530,000 (3.2 to 3.3 cores) |
| 8 | 1,233,000 to 1,499,000 (4.5 to 5.2 cores) |
| 12 | 1,463,000 to 1,516,000 (5.1 to 5.4 cores) |

On the synthetic catalog, the gain stops at four connections. M7 on the real catalog does not show that (see LD2). These are not the cold rates recorded for the real library (110,000 / 300,000 /
430,000, `STARTUP_PLAN` line 806), whose cause `STARTUP_PLAN` does not record (the app was reading at the same time).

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
session (the standby list) or a reboot; this session is not elevated. Neither way of evicting the cache is tested here.

**M6. L4, windowed, the release `gallery.exe` on the synthetic catalog (3,015,000 links), in a scratch home (`PG_HOME` and `PG_CATALOG_DIR` set, `PG_PREFS` unset). Three runs, each closed after its window opened.**

Timings are the spans `L4.*` added around the model's steps (since removed from the source; the release binary still has them).

| Run | Settle | Swap | Plan | Reset/insert | `loaded` | `L4.arrived` span |
|---|---|---|---|---|---|---|
| 1 | 18 | 41 | 41 | 0.0 | 69 | 171 |
| 2 | 15 | 33 | 40 | 0.0 | 67 | 155 |
| 3 | 19 | 30 | 46 | 0.0 | 122 | 219 |

Milliseconds. The last column is the `L4.arrived` span; the dispatch records' own `ran_ms` for the same runs are 170, 155 and
218. The list read (`ui.refresh`, 5.4–6.0 s in these runs) runs on the reader thread before this handler and is not part of
the freeze. The first app session on this catalog took 10.7 s for the same read (no earlier app session is recorded).

Not established: why the reset/insert spans read 0.0 ms when the same handler does the 3 M-row plan in 40 ms. One size only.
The runs did not record the machine's other load.

**M7. L5 on the real catalog (`D:\PhotoGallery\home\catalog\catalog.sqlite`, 44.36 GB), `threads`, read-only, 100,000 rows a place, the app closed.** Cache state not controlled: no cache eviction was possible (see M5's correction). Two rate columns per round: rows a second to the last place's end, and the summed rate over places.

| Connections | Round 0: rows/s (last end) | Round 0: summed | Round 1: rows/s (last end) | Round 1: summed |
|---|---|---|---|---|
| 1 | 419,061 | 438,301 | 523,604 | 549,348 |
| 2 | 936,593 | 1,050,889 | 943,822 | 1,096,229 |
| 4 | 1,450,199 | 1,630,313 | 986,428 | 1,218,572 |
| 8 | 2,003,089 | 2,232,502 | 487,735 | 530,304 |
| 12 | 1,978,506 | 2,161,675 | 609,462 | 724,168 |

One earlier run of this same probe (one round, 100,000 rows a place, `real-threads-small.txt`) gave 95,468 to 595,536 rows a
second, so the first read after other work is far slower. A second attempt's output was overwritten. Round 1 at 8 connections is 4× slower than round 0, and at 12 connections 3.2× slower; the cause is not known. This is not a clean scaling curve: at 8 connections the figures differ by a factor of four between rounds, and
the catalog (44 GB) does not fit in the roughly 16 GB free. Output: `D:\PhotoGallery\synthetic\real-threads-small-2rounds.txt`
and `real-threads-small.txt`.

**M5 test, added here:** after the probe's `purge`, the same 200 page offsets were read at cache speed (6.5 µs each, against 12.6 µs before the purge), so `purge` does not evict the file cache. The probe's purge printed 100 and 106 µs a page in its output file (`grid-load-probes.txt`), and my own runs printed 122–129 µs. Neither is explained by this test.

**M9. Real-catalog threads, rerun.** The same probe and settings as M7 (`threads`, 2 rounds, 100,000 rows a place, seed 1,
read-only), up to 12 connections, output `D:\PhotoGallery\synthetic\real-threads-rerun-2rounds.txt`. Load on the machine when it
started: a VM (`vmware-vmx`, about 29 GB working set), Docker (`com.docker.sailor`), and several `python` processes. M7 did not
record its load. The probe still divides one 256 MiB cache across the connections (item 1), so these are not the reader pool's.

| Connections | Round 0, rows/s | Round 1, rows/s | M7 round 0 | M7 round 1 |
|---|---|---|---|---|
| 1 | 89,750 | 69,056 | 419,061 | 523,604 |
| 2 | 186,941 | 183,768 | 936,593 | 943,822 |
| 4 | 318,120 | 238,028 | 1,450,199 | 986,428 |
| 8 | 456,914 | 431,168 | 2,003,089 | 487,735 |
| 12 | 509,792 | 453,208 | 1,978,506 | 609,462 |

Every connection count is slower than M7, 4–5 times at one connection and about 4 times at twelve. The CPU per row is also
higher (about 4–5 µs against 1.8–3 µs). The likely cause is the load above, not the probe, but this run did not check it, and
the two runs cannot be compared directly. The scaling shape is the same: throughput rises to 8 connections and then flattens.
At one connection, about 70,000–90,000 rows a second matches the largest-folder read in M8 (about 95,000).

**M8. Sort cost, whole list, `list_sort_probe`.** It runs `Catalog::list_grid` (the app's own statement and sort) once per
sort key. It opens the catalog with the app's own `Catalog::open`, which can write (recovery, lock, migration). It was run on
the synthetic catalog and, with your approval, on the real catalog's largest folder. Output in
`D:\PhotoGallery\synthetic\sort-probe-*.txt`.

Synthetic library, all folders, 3,015,000 entries, one run per key, in this order (`sort-probe-all.txt`):

| Key | Time | µs a row |
|---|---|---|
| name, first | 25,886 ms | 8.59 |
| modified | 6,454 ms | 2.14 |
| size | 6,341 ms | 2.10 |
| name, repeated | 5,670 ms | 1.88 |

The first name read is 4.5 times the repeat. It ran after other work and its cache state is not controlled, so the first
read is not a usable figure. Against the repeated name read, the sort keys cost about 0.7–0.8 s, or about 13% of the read at
3 M entries. The two statements differ, so that is an estimate of the sort's share, not a direct measurement. Scaled
linearly to 97.7 M entries, it is about 25 s, which is an extrapolation from one size. The real-folder result below supersedes
this figure.

Real catalog, largest folder only (`largest`, one folder, not recursive, 9,159,781 present links), `sort-probe-largest-real.txt`.
You said the real catalog may be used for this. The probe opens it with the app's own `Catalog::open`. An earlier start of
this run was stopped within seconds; the main `catalog.sqlite` was not modified, and its `-wal` and `-shm` were touched.

| Key | Time | µs a row |
|---|---|---|
| name, first | 90,241 ms | 9.85 |
| modified | 99,304 ms | 10.84 |
| size | 98,863 ms | 10.79 |
| name, repeated | 96,334 ms | 10.52 |

Against the repeated name read, the sort keys cost 2.5–3.0 s, about 3% of the read. The synthetic estimate of 13% was too high:
the read dominates here, and the sort in RAM is a small share. Linearly scaled to 97.7 M entries, the sort is about 30 s next to
a read of about 17 min. The first name read was not slower than the repeat this time. Cache state is not controlled, so
these are one run each on one folder.

**Not measured.** L3 (the real list's memory: it needs a probe that builds `Entry`), the Qt insert on its own (see M6), L4 at a second catalog size, and any cold read of the real catalog (L5 and L6 both need an elevated session or a reboot to evict the cache).

## Not checked

- The real library's cold rates, for L5 and L6. Those need the drive, and the real catalog is large (`feedback_no_unasked_volume_scans`). M7 gives only figures with the cache not controlled, for 100,000 rows a place.
- Whether memory mapping helps when the catalog is larger than RAM.
- Repeats: each cold figure is one pair of runs.
- The share of the freeze that comes from the Qt insert (M6: the reset/insert spans read 0.0 ms, so it is not separated); and whether the handler scales linearly with the rows (one size only).
