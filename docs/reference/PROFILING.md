# Profiling

> The `gallery` command line that many runs here were made with is gone (`docs/plans/HEADLESS_SESSION_PLAN.md`, phase A2).
> Read `gallery <pass>` as `pg-driver run --passes <name>` against a home folder of its own, and `gallery perf <file>` as
> `pg-driver log summary <file>` on that run's file (the perf log is gone: every run writes its run file, see
> [Reading the run file](#reading-the-run-file)). The recorded numbers are unchanged.

How the app's CPU cost is measured, and what the measurements say. Costs are counted in **instructions executed**, not
time: the tools below instrument every instruction, so the counts are exact and do not depend on clock speed or
machine load. Every number states the binary, the command and the data it was measured on. The open items and the
leads that were not acted on are in [PROFILING_PLAN.md](../plans/PROFILING_PLAN.md).

## Tools

| Tool                                                                 | Gives                                                                                                                        | Runs on                      | Use                                                                                                                                                                |
|----------------------------------------------------------------------|------------------------------------------------------------------------------------------------------------------------------|------------------------------|--------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| dhat (`--features dhat-heap`)                                        | Every Rust heap allocation by backtrace: count, size, lifetime, what was live at the peak and at exit                        | Windows                      | Heap questions. Qt's, FFmpeg's and libjpeg-turbo's allocations are not in it                                                                                       |
| Intel SDE                                                            | Exact instructions per thread and per function, with call counts                                                             | Windows                      | **Chosen** for CPU on Windows: no build changes, it reads our PDBs. No call graph                                                                                  |
| Pin call graph (`tools/profiling/callgraph`)                         | SDE's counts plus the call graph and inclusive costs, in callgrind's format                                                  | Windows                      | Call graphs of the Windows app                                                                                                                                     |
| callgrind / gungraun                                                 | Per-function counts, call graph, cache simulation, run-to-run diffs                                                          | pg-dev container (`docker/`) | Regression benches. It measures the Linux build of the per-file code, not ours                                                                                     |
| DynamoRIO (`inscount`, `drcachesim`)                                 | Totals; cache simulation                                                                                                     | Windows                      | Considered for cache questions; not used                                                                                                                           |
| ETW PMC counting and sampling (WPR with a `HardwareCounter` profile) | Hardware counts per thread (instructions, cycles, mispredicts) at each context switch; cycles sampled by instruction address | Windows                      | Works with VBS on (checked 2026-11-15, i7-8700). One sampled source per trace; mispredict sampling records nothing here. See "The one-worker scan on the hardware" |
| `-C instrument-coverage`                                             | Exact execution counts per code region                                                                                       | Windows                      | A proxy for loop counts, not instructions                                                                                                                          |

---

## Tool: dhat

Every Rust heap allocation of a `gallery` run, by the backtrace that made it: how many, how big, how long they live,
what was live at the global peak and what is left at exit. `dhat` is a patched dhat-rs 0.3.3 (`vendor/README.md`,
"dhat") that takes whole backtraces in seconds where upstream takes minutes.

```powershell
cargo build --profile dhat --features dhat-heap -p pg-gallery --bin gallery   # target/dhat/gallery.exe; ~9 min clean
$env:PATH = "C:\Qt\6.12.0\msvc2022_64\bin;$env:PATH"   # Qt's DLLs: target/dhat has only FFmpeg's
$env:PG_CATALOG_DIR = 'D:\…\scratch_dhat\catalog'; $env:PG_DHAT_UNTRIMMED = 1
target/dhat/gallery.exe import --workers 1        # writes dhat-heap.json in the current directory
```

- **Backtraces:** cut to 10 frames, plus dhat's and `alloc`'s own at the top, unless `PG_DHAT_UNTRIMMED` is set.
  Untrimmed, each stack starts with dhat's frames (`backtrace::trace`, `dhat::new_backtrace_inner`, `__rust_alloc`),
  as upstream's does, and ends at the thread's start. On Windows the patch's frame-pointer walk doesn't apply
  (Linux and macOS only), so `-C force-frame-pointers=yes` is not needed: it unwinds with `RtlVirtualUnwind`, outside
  the lock.
- **The profile is written when `main` returns.** Runs that end in `process::exit` (a command's error, the app's
  `fatal`) write none. The app writes it when its window is closed.
- **One worker** (`--workers 1`) makes an import's or a thumbnail pass's counts the same from run to run.
- **Reading:** `pps` are the program points: `tb`/`tbk` total bytes and blocks, `gb`/`gbk` at the global peak,
  `eb`/`ebk` at exit, `fs` indices into `ftbl`. The viewer (`dh_view.html`,
  <https://nnethercote.github.io/dh_view/dh_view.html>) opens small ones; parse big ones in a script. dhat counts a
  `realloc` as a new block of the new size, charged to the site that first allocated it. Identical code folding can
  name the wrong type in a frame (`RawVec<Unrelated>::grow_one`): go by the calling frame. Charge an allocation to
  the innermost frame of ours that isn't a container or conversion helper: that is the code that decides to allocate.
- **Checked** on `gallery import` of 305 small JPEGs (its folder was removed 2026-12-18; 5.3 MB), 1.3 s:
  425.6 MB in 167,454 blocks, 33.2 MB at the peak, 1 kB at exit. Trimmed and untrimmed give the same totals.
  Untrimmed, the stacks are up to 55 frames deep and reach the thread's start. The largest site was `pdq::dct16`'s
  zeroed buffer (105.7 MB in 305 blocks, in `dihedral` at the time); `crates/analysis/src/pdq.rs` now keeps the
  hasher's buffers between images.

## Tool: Pin call graph

Callgrind's view of the **Windows app**: instructions per function, self and inclusive, with call counts and the call
graph, in callgrind's output format (one file per thread), so `cgtab.py` and KCachegrind read it. It is a Pin tool
built against the Pin 4.3 kit inside SDE, since SDE's `-mix` has self counts only, and callgrind can't run the app.

```powershell
python tools/profiling/callgraph/build.py      # target/pin/callgraph.dll, a few seconds (Windows)
just deploy release pdb                          # once: Qt's PDBs beside its DLLs (Qt's "Debug Information Files")
$env:PG_CATALOG_DIR = 'D:\…\scratch\catalog'; $env:PG_PREFS = 'D:\…\scratch\gallery.json'
python tools/profiling/callgraph/profile.py --out D:\…\profiles\ready   # to pg_stage_ready; --stop/--start take any stage
python tools/profiling/cgtab.py table D:\…\profiles\ready.<pid>-<thread> --sort incl   # the named profile (not the .raw)
```

- **Stages:** see [Startup](#startup). `-stop STAGE` stops every thread when one enters it, writes the profile and ends
  the process, so nothing after it is counted. SDE's `-control stop:…` didn't do that: threads started later kept
  counting. `-start STAGE` zeroes the counts.
- **Threads** are named from `SetThreadDescription` (Rust's and Qt's thread names) in `PREFIX.<pid>.threads`, with
  each thread's total and every image loaded. Pin writes each thread's measurement as `PREFIX.<pid>-<thread>.raw`, and
  `symbolize.py` writes the named profile beside it as `PREFIX.<pid>-<thread>` (the same name without `.raw`). The raw
  files are never changed, so `symbolize.py` can run again with other `--path` folders; `profile.py` names the newest run.
- **Symbols:** Pin reads a PDB only from beside its DLL or from where it was built; it ignores `_NT_SYMBOL_PATH` and
  DIA's registry path. Where it has one (our exe, Qt with `just deploy release pdb`) a function is Pin's routine.
  Elsewhere Pin's routines are the exports, each spanning to the next (SDE's wrong names), so the tool names a
  function by the address it was entered at, `ntdll.dll+0x1fa14`. `tools/profiling/callgraph/symbolize.py` (run by
  `profile.py`) then names those with dbghelp from Microsoft's symbol server, cached in `D:\PhotoGallery\symbols`, turns the
  positions (instruction addresses) into source lines, and demangles Rust's v0 names with `llvm-cxxfilt`. It needs the
  Windows SDK's x64 debugging tools. Windows' public PDBs have no lines (`???`), and NVIDIA's driver has no symbols
  (nearest export).
- **No symbol lookups in the app:** the tool first asked Pin for source lines (`PIN_GetSourceLocation`, a request to
  Pin's `pind` process), while instrumenting and then at the stop. Both times the gallery waited forever on one.
- **Model:** a shadow stack per thread, following call and ret. Frames that end without a ret (longjmp, exception
  unwinding, kernel callbacks) are dropped once the stack pointer is above them. Entering another function at the
  frame's entry stack pointer is a tail call (the frame is replaced, as callgrind does), and so is an indirect jump
  there. That is how Windows' control-flow-guard thunks (`guard_dispatch_icall_nop`, `jmp rax`) reach their target;
  before that rule, a thunk's frame took in everything its DLL called through it. A jump table in a frameless
  function looks the same and shows as a call to `Function+0x…`. Indirect recursion is counted twice in inclusive
  cost, as with callgrind (`QQmlObjectCreator::finalize` shows 119%).
- **Checked** on a small C program (`mid` 1,000 calls, `leaf` 2,010 including 10 tail calls, recursion cut by
  `longjmp`): counts and inclusive costs as expected.
- **Cost:** the start to `ready` takes about 7 minutes under Pin, and `symbolize.py` a few more.

## Tool: Intel SDE

**Install:** SDE 10.13.1 (2026-07-28), `sde-external-10.13.1-2026-07-28-win.tar.xz` from
<https://www.intel.com/content/www/us/en/download/684897/intel-software-development-emulator.html>, SHA256
`74E626ED…F335F651`, which matches Intel's published hash. Extracted to `%LOCALAPPDATA%\Programs\sde` (not in the repo).

**Use:**

```sh
sde.exe -icount -- prog.exe args                # one total per thread, written to sde-icount.txt in the cwd
sde.exe -mix -omix out.txt -- prog.exe args     # per-function and per-block counts; see "FUNCTION TOTALS"
```

- **Symbols:** the release profile's `debug = "line-tables-only"` is enough for function names, including SQLite's,
  which is compiled into the exe.
- **Wrong names in DLLs without PDBs:** they get the nearest export's name, e.g. `av_parser_close` in
  `avcodec-6.dll`. Treat those rows as "somewhere in that DLL".
- **Self counts only:** each function's count excludes its callees. There is no call graph and no kcachegrind view:
  the [Pin call graph](#tool-pin-call-graph) has both.
- **Threads:** counts are per thread. For pipelines, add the threads up; the split between them varies from run to
  run.
- **Whole run:** the totals include startup, opening the catalog and exit. `-control stop:enter_func:pg_stage_ready:bcast`
  stops at a startup stage (`crates/trace/src/lib.rs`; Rust's `::` paths can't be named there, hence the C names),
  but threads started after the stop still count.
- **Slowdown:** about 10–100×, roughly valgrind's.

## Tool: callgrind / gungraun

For repeatable instruction counts per function (regression benches), with callgrind's call graph and its inclusive
costs, which SDE lacks. The catch: it measures the **Linux** build of the per-file code (`pg-analysis`, `pg-render`).
That build uses glibc's allocator and FFmpeg 8 (Ubuntu's `libavcodec` 62.11; the Windows app ships FFmpeg with
`avcodec-63`). libjpeg-turbo is built from the same vendored source, but with GCC instead of MSVC.

**Environment:** the pg-dev container, built from `docker/Dockerfile`. Its packages are in `docker/apt-packages.txt`
and `docker/apt-packages-bench.txt` (valgrind among them), and the image installs the `gungraun-runner` of the version
in `Cargo.lock`. It replaced a WSL2 distro (`Ubuntu-26.04`) on 2026-11-09 (`62b4540`). CI's setup is
`tools/profiling/ci_setup.py`.

**The bench** is `crates/bench/benches/ir.rs` (gungraun 0.20, a Linux-only dependency of `pg-bench`). On other
systems the target's `main` only prints where to run them, so `cargo clippy --all-targets` still builds it on Windows.
It measures `Analyzer::analyze` and `Maker::make` (height 256) on one synthetic photo,
`crates/bench/benches/ir/sample.jpg` (126 KB, 1280×1017 baseline JPEG, quality 80, 4:2:0), which
`tools/profiling/make_bench_jpeg.py` generates: 1/f noise, the spectrum of a natural photo but few hard edges. It's
committed, so CI runs the same benches. Its numbers are not comparable with the ones from the real photo that the
benches used before (the old numbers are no longer in the repo). `PG_BENCH_JPEG` at build time picks another file.
Reading it and creating the `Analyzer` and the `Maker` happen in gungraun's `setup`, outside the measured function.
Their buffers start empty, so each run measures a worker's first file. The bench also has catalog benches
(`crates/bench/benches/ir/catalog.rs`: the grid's list, the tree and the background job, on a synthetic catalog made by
`tools/profiling/bench_data.py`); `tools/profiling/bench.py` (`just linux-bench`) takes a bench name to run only those.

```powershell
just linux-build                          # once, and after a Dockerfile or Cargo.lock (gungraun) change
just perf                                 # the committed HEAD's benches, compared with docs/perf/baseline.json
just linux-bench --save-baseline=before   # gungraun's own options, without the gate
```

`just perf` benches the **committed HEAD**: the launcher exports it (`git archive`) into the container, so the Windows
tree's uncommitted work stays out and the build runs on the container's own disk. Arguments of `just linux-bench` go
to gungraun (e.g. `--save-baseline=before`, then `--baseline=before`). A full run's `.out` files are also archived,
zstd-compressed, to `docs/perf/callgrind/<sha>.tar.zst` (the benched HEAD's short sha, committed). A run given a bench
name (a filter) is partial and is not archived; options such as `--save-baseline` do not make a run partial. An
option's value goes after `=`: `--save-baseline before` is refused, because `before` could be a bench name.

**The large dataset** (2026-11-11). Three catalog benches measure what the inbox and the scan do at scale:

- `scan_walk` (`first`, `again`): `pg_scan::scan_with` over a synthetic tree (`pg-scan`'s `bench` feature,
  `pg_scan::synthetic`: 100 folders of 100 files and 4 folders it can't open, so the folder ledger is written) into a
  catalog in memory. No file system under it and no bench data, so it runs wherever the benches do. `again` walks the
  same tree over the catalog that has it, as a rescan does.
- `import_flush`: one import batch (500 files, one in five failing) stored in one transaction, on the large layout, so
  the import ledger's triggers run over its 50,000 failures.
- `inbox_refresh` (`closed`, `open`): `Catalog::ledger_entries` on the large layout, with the inbox closed (each
  ledger's cheap state) and open (the counts too).

The large layout is made like the default one, on the Windows side, under a name ending in `-large`
(`v1-windows-rules-large`, the bench's `BENCH_LARGE_LAYOUT`): `synthetic_library.py --profile large` (400 folders of 500
files, a quarter of them broken JPEGs that the import fails, small pictures so the library is a few GB), the CLI's
scan, import and thumbnails over it, then `bench_data.py v1-windows-rules-large <catalog folder> <bench-data>`; the
commands are in `bench_data.py`'s docstring. For a `-large` layout `bench_data.py` also seeds the failure ledger to
100,000 rows (`--ledger-rows`; the import's own rows first, then thumbnails' and borders' rows), when the copy's schema
has `file_failures.hidden`; an older schema is left unseeded, with a note.

**Budgets** (`docs/perf/budgets.json`): a change that moves some counts on purpose is gated once by
`just perf --budgets` instead of `--update`. Each budget names a bench (`scan-walk` matches gungraun's `scan_walk.<id>`;
`-` and `_` are the same) and the range its change must fall in, as fractions of the baseline (`min`, `max`, either
optional; `"max": -0.90` is "must fall by 90% or more"). The benches with no budget keep the ±1% tolerance. A budget no
bench matches fails the gate (a renamed bench isn't passed unseen), a bench that misses its budget fails, and
`--budgets` is refused with `--update`: a miss is not re-baselined. The budgets of the notifications fix plan's F1:

| Bench                  | Budget | Why                                                                                               |
|------------------------|--------|---------------------------------------------------------------------------------------------------|
| `scan-walk.again`      | ≤ +10% | batching and the scan lease                                                                       |
| `scan-walk.first`      | ≤ +20% | the pairing reads the fresh rows once per tier, in each batch's own transaction                   |
| `import-flush`         | ≤ +30% | the import ledger's two triggers per analysis: a frame of 10-25k instructions each, firing or not |
| `pending-import`       | ≤ +2%  | the larger schema's fixed cost around one probe                                                   |
| `inbox-refresh.closed` | ≤ −90% | the ledger's cheap state on the partial index instead of the counts                               |
| `inbox-refresh.open`   | ≤ −70% | the counts read while the inbox is shown are linear in the live rows                              |
| `pending-thumbs`       | ≤ +18% | the pass's ATTACH parses the catalog's larger schema: a fixed cost per pass                       |

What callgrind can't see (how long a write lock is held, an I/O wait) is measured by the scan crate's wall-clock tests
(each write transaction of a 200k-file synthetic walk under a stated bound), not by a bench.

**Reading the results.** Unpack an archive with `tar --zstd -xf docs/perf/callgrind/<sha>.tar.zst -C some/dir`. Read
the results with `cgtab.py`, in the container (`just linux-shell`):

```sh
O=/bench/target/gungraun/pg-bench/ir/per_file/thumb_jpeg.h256/callgrind.thumb_jpeg.h256.out
C=/work/tools/profiling/cgtab.py
$C table $O                              # self, inclusive, calls per function
$C table $O --sort incl --match 'pg_analysis::'
$C table $O --by crate                   # self cost per crate, following inlined code to its source
$C calls $O 'precompute_coefficients'    # callers (<) and callees (>), with call counts
$C diff $O.old $O                        # per function: what the last change did
```

**What the Linux build needed** (found one failure at a time):

1. `libssl-dev`: `ureq`'s `native-tls` is OpenSSL on Linux.
2. The build environment. `.cargo/config.toml` no longer sets Windows paths for every build (it had an `[env]` entry for
   `FFMPEG_DIR`, which made the Linux build look for Windows DLLs). `crates/video/build.rs` now finds FFmpeg's headers on
   Linux through pkg-config (the development packages in `docker/apt-packages.txt`), and on Windows in `.deps/ffmpeg`.
   `LIBCLANG_PATH` still has to be set on Linux, because libclang's folder depends on the Ubuntu release: the container
   sets it (a link, `/opt/libclang`, that the Dockerfile makes) to the newest `/usr/lib/llvm-*/lib`, and the CI workflow
   does the same for the runner.
3. `build.rs` copies the FFmpeg DLLs on Windows targets only.
4. `.gitattributes` keeps `*.sh` at LF: they run in the container straight from the Windows checkout, where
   `core.autocrlf` would add `\r`.

**Noise between builds:** the code is deterministic, but code generation is not stable across unrelated changes. From
41eaa1c to e9d93b6 both benchmarks rose about 0.05% (29 k instructions), with no change to the code they run.
`cgtab.py diff` puts all of it in EXIF parsing: `kamadak-exif` reading through a `Chain` reader instead of a plain
`Cursor`. e9d93b6 added about 1,000 lines to `thumbs.rs` (now `crates/thumbcache/src/lib.rs`), which changes how rustc
splits `pg-core` (since split into the per-concern crates) into codegen units and so what gets inlined where. Treat
changes under ~0.1% from unrelated commits as layout, not cost.

**`cgtab.py`** reads the raw callgrind format instead of scraping `callgrind_annotate`, whose columns shift with
`--show` and which splits each function into one row per source file. That row split made `analyze` look like 78% of
its own benchmark. The script:

- Handles compressed names (`(id) name` the first time, then `(id)`, with separate id spaces for fn/cfn, ob/cob and
  the file keys). Not handling them is what made a direct parse fail elsewhere.
- Gets exact call counts and per-edge inclusive costs from `calls=` lines.
- Groups by function (`--by fn`), crate, source file or object. Crate and file attribution follow `fi=`/`fe=`, so
  inlined code is counted where it came from. Inlined std code (`core_arch` SIMD intrinsics, iterators) goes to the
  crate of the function it was inlined into; without that, `fast_image_resize`'s AVX2 kernels show up as "std".
- `diff` merges by function name, because the object name carries a cargo build hash, and takes `--rename OLD=NEW`
  for renamed functions. Code without a symbol (named by its address, which moves between builds) becomes one row per
  object. `--tsv` prints every row.

Checked against gungraun and `callgrind_annotate` on both benchmarks: the totals match, the inclusive counts of
`box_1d`, `tj3Decompress8`, `tj3Compress8` and `precompute_coefficients` and the self count of `__sin_fma` match, and a
diff of two identical runs is empty. Like `callgrind_annotate`, it leaves out direct recursion from inclusive cost, but
indirect recursion (A → B → A) is still counted twice.

---

## Startup

The start's stages are functions with plain C names in `crates/trace/src/lib.rs` (`pg_stage_main` … `pg_stage_ready`),
so that SDE and the Pin call graph can stop at them. Rust's `::` paths can't be named in a stop argument, hence the C
names. The app writes them to its run file as one `startup` record, each stage's milliseconds since process start (the
window's side is `crates/desktop-shared/src/trace.rs`; `pg-driver log tail <file>` prints the record). The stages in the tables
below are `init_done`, `qml_load`, `qml_loaded`, `tree_shown`, `first_frame`, `list_shown`, `ready` and `round_done`.

The job's rounds are stages too: `round_done` is marked after each round finishes, however it ended
(`crates/library/src/runner.rs`, `crates/desktop-library/src/library.rs`). A round's passes write on their own.

---

## Measurements

### Heap at the start

Heap allocations of the app's start on the default catalog (dhat, Rust side only), before and after three rounds of
fixes (2026-11-01, 2026-11-02). The dhat profiles are no longer on disk, so these totals cannot be re-derived; they are
the record. Under dhat and offscreen the stage times were not comparable to the release ones below.

|           |                   Before | After the first fixes | After the second | After the third |
|-----------|-------------------------:|----------------------:|-----------------:|----------------:|
| Allocated | 38.9 MB in 16,523 blocks |        13.1 MB in 686 |   12.9 MB in 521 |  11.9 MB in 354 |
| Peak      |  17.2 MB in 2,125 blocks |        11.4 MB in 131 |   11.4 MB in 131 |  11.5 MB in 118 |
| At exit   |      1.9 KB in 26 blocks |          2.1 KB in 26 |     2.1 KB in 26 |    1.2 KB in 15 |

- **The list** is 189,518 entries of 56 bytes (`struct Entry` in `crates/model/src/grid.rs`), 10.6 MB. Before the fixes its `Vec` was
  built without a size hint, so it doubled to 262,144 slots (14.7 MB, 4.1 MB unused) and was the peak. After the third
  fixes it is one block, sized to its exact count.
  Note: `Entry` is 80 bytes now (its size is asserted at compile time, `crates/model/src/grid.rs`), not 56; the measurement
  above was taken at 56 bytes and is kept as measured.
- **The rest** after the third fixes: the rows (537 KB), the placeholders' RGBA (101 blocks, 290 KB, handed to Qt
  without a copy), and per-thread buffers and connections. The cached JPEGs are read into a per-thread buffer, so a
  cache hit allocates nothing in steady state.

The heap totals of a scan, an import and the borders and thumbnail passes are in [HEAP_PROFILE.md](HEAP_PROFILE.md).

### The start's stages before and after the two heap plans

Release, offscreen, 2026-11-02, the stages read from the `PG_TRACE=1` printout of that time (the same stages are the run
file's `startup` record now). `gallery-prev.exe` (2e1b6ca, before both plans) against `gallery.exe`
(1d3685b), on the default catalog: 189,518 files, "All folders" by name, file 8838 selected, nothing to do. Each run
was `--wait=2 --screenshot=…`, with `QT_QPA_PLATFORM=offscreen`. The two builds alternated, one warm-up round and then
five measured. The medians are in ms from `pg_stage_main`. The previous build's process start to `main` was bimodal:
19–20 ms in 2 runs, 122–126 ms in 3. That is before any of our code runs, and the new build's was 18–19 ms in all 5. So
the stages are measured from `main`.

| Stage, from `main`                              |         2e1b6ca |         1d3685b |
|-------------------------------------------------|----------------:|----------------:|
| `init_done`                                     |            17.3 |            16.9 |
| `qml_load`                                      |            32.6 |            32.1 |
| `qml_loaded`                                    |           205.8 |           206.0 |
| `tree_shown`                                    |           273.3 |           273.6 |
| `first_frame`                                   |           289.6 |           289.2 |
| `list_shown`                                    | 601.1 (587–672) | 559.5 (548–571) |
| `ready`                                         | 601.2 (587–672) | 642.0 (635–668) |
| `round_done` (the background job's first round) | 651.5 (636–722) | 645.3 (638–671) |

- **The list is shown 42 ms sooner.** Reading and laying out 189,518 entries no longer grows the list's `Vec` (29.4 MB
  copied before) or builds an aspects `Vec`. The reset no longer makes the top rows' cells, which the view then left
  (54714b1).
- **`ready` is 41 ms later, but it now marks more.** Since 54714b1 the view is placed on the selected file before any
  cell is made, so that file's rows are made between `list_shown` and `ready` (`gridLoaded`,
  `positionViewAtIndex`). Before, `ready` came with the list, while the top rows' cells were made, and the selected
  file's rows were made after it. The end of the first round, which follows both, is the same (651 → 645 ms).
- **The heap work doesn't show in the start's time.** What it removed (16,000 blocks, 26 MB) cost a few ms. The start
  is Qt's QML loading (174 ms) and the list's read (270 ms): the call graph below.

### The start, to `ready`

Pin call graph, release `gallery.exe` with the trace stages, scratch copy of the pinterest catalog, 2026-10-31. Catalog:
189,518 files, 690 folders; the session folder is "All folders", so the grid lists every file.
**15.15 G instructions in 85 threads** from process start to `pg_stage_ready`. SDE's 17.4–18.1 G included threads that
kept counting after it (a 0.96 G SQLite thread: the library's first import check, which starts at `ready`).

| Thread                  | Instructions | What                                                                                                                              |
|-------------------------|-------------:|-----------------------------------------------------------------------------------------------------------------------------------|
| catalog reader          |      10.90 G | the grid's `browse::list_files` (now `list_grid`, `crates/catalog/src/browse/read/grid.rs`) 10.25 G; the tree and the rest 0.65 G |
| main                    |       1.24 G | QML creation, fonts, a Direct3D 9 probe                                                                                           |
| QSGRenderThread         |       1.18 G | the Direct3D 11 device                                                                                                            |
| video decoding          |       0.93 G | `choose_video_decoding`'s own Direct3D 11 device (the AV1 probe)                                                                  |
| an NVIDIA driver thread |       0.32 G | driver internals                                                                                                                  |
| QQmlThread              |       0.30 G | QML type loading                                                                                                                  |

- **The name sort, about 7.0 G (46%), is gone.** At the time, in `list_files`, SQLite's sorter (`vdbeSorterSort`) was
  7.59 G, nearly all of it `browse::path_collation`: 1.59 M comparisons at about 4,400 instructions each. Unicode
  lowercasing (`FlatMap<Chars, ToLowercase>`, `to_lower`, `ToCasefold`) was 5.67 G, and rusqlite's
  `String::from_utf8_lossy` of both strings on every comparison 1.24 G. The rest of SQLite's work on the list was about
  2.6 G. The list is now read in `files_order`, and `path_collation` no longer exists.
- **The GPU driver verifying its signature, 2.0 G (13%), in 11 scans.** Each Direct3D device creation reaches NVIDIA's
  loader (`nvldumdx!OpenAdapter`), which checks its DLL's signature, and Windows scans the whole file
  (`imagehlp!RabinKarpFindPatternInBuffer`, about 182 M instructions a scan). Main: 3 scans, 0.55 G, from Qt's window
  creation (`WindowCreationData::create` → `calcPosition` → `GpuDescription::detect` → `Direct3DCreate9`). Render
  thread: 4 scans, 0.73 G (`QRhiD3D11::create`). Video probe: 4 scans, 0.73 G. This is SDE's "imagehlp" row, and the GPU
  opened three times. The app now shares one device with Qt Quick (`crates/desktop-media/src/gpu_device.rs`), so the video
  probe no longer opens a second one.
- **Text and fonts on the main thread, about 0.3 G:** DirectWrite reading glyph coverage and the character map (0.23 G
  self), and Qt loading kerning pairs.

### Library scan, wall clock

Wall-clock time on this machine, not instructions, so these are a record, not a `perf` result. They were taken with the
shell script `scan-timing.sh`, which is no longer in the repository. Its Python successor is `tools/profiling/scan_timing.py`, with the same arguments:
`python3 tools/profiling/scan_timing.py GALLERY LIBRARY WORK [--drop-caches]`.

**WSL, 2026-11-07.**

- **Binary:** `gallery` release build (`cargo build --release -p pg-gallery --bin gallery`, WSL Ubuntu-26.04, Qt 6.12
  for Linux, nightly-2026-11-06), from the tree at `262004b`. The crates are the same as `22ae0ff`: `262004b` changed
  no crate.
- **Library:** `tools/profiling/synthetic_library.py --folders 100 --per-folder 100 --seed 1`: 10,000 files (mostly
  JPEG, some PNG, GIF and WebP), on WSL's ext4 disk (`/dev/sdf`), not tmpfs. Renumbered in place, which the scan pairs
  (the same folder, size, mtime and identity under a new name).
- **Command:** `scan-timing.sh GALLERY LIBRARY WORK [--drop-caches]` (the shell script, since removed; the Python one takes the same
  arguments), run as root for `--drop-caches`. Each scan is into a fresh catalog;
  `first` scans the library from nothing, `unchanged` rescans it, and `renumbered` rescans after every file's number
  moved to the other range (0 to 999 and back).
- **Machine:** 12 cores, 31 GB RAM, nothing else running. Times are wall clock, one run per line unless noted.

| Caches                   | Run | first   | unchanged | renumbered |
|--------------------------|-----|---------|-----------|------------|
| as they are              | 1   | 1.672 s | 0.227 s   | 0.478 s    |
| as they are              | 2   | 1.647 s | 0.485 s   | 0.397 s    |
| dropped before each scan | 1   | 4.844 s | 0.888 s   | 1.283 s    |

- **What the renumbered run did:** the catalog has 10,000 file rows after all three scans, and none is missing (checked
  by reading the catalog), so the renamed files were paired with their rows. Its scan reports 10,000 new or changed,
  which counts the renames, and 0 missing.
- **tmpfs under a scanned root** (the S-17.7 manual check): a tmpfs folder of 20 files inside a library with 20 plain
  files (device numbers 178 and 2128). Two scans; 40 rows and 0 missing after each. No row flipped.
- **The cold VM** (the first run after `wsl --shutdown`, same library, same binary): first 1.353 s, unchanged 0.129 s,
  renumbered 0.245 s. The VM's own cache was empty at the restart; this run did not drop the caches.
- **Device change across a restart** (the S-17.7 end-to-end check, with the HEAD binary): a 40-file library on the
  Windows drive (drvfs), scanned, one rating set to 4, and imported (40 analysis rows). Across `wsl --shutdown` the
  library's device number changed (201 to 145), and the rescan found all 40 rows under a new identity: same ids and
  names, none missing, the rating and the analysis kept. A second restart changed it again (145 to 74), with the same
  result. Not done here: the plan's first step, a catalog built with the older binary; this check used HEAD's binary
  for both scans.
- **Device change across a restart, after 94a2530** (2026-11-11, HEAD `3aa7efd`): the headless `gallery` built in the
  container (`just linux-gallery`), run in WSL Ubuntu-26.04, nothing built there. A 40-file library
  (`synthetic_library.py --folders 4 --per-folder 10 --seed 1`) on drvfs (`/mnt/d`), scanned and imported (40 analysis
  rows), one rating set to 4. The scan says the volume has no UUID (`ScanNote::VolumeFallback`), so its identity is the
  device number. A distro restart inside one VM boot (`wsl --terminate Ubuntu-26.04`, the same boot id) changed the
  device 85 to 52; `wsl --shutdown` (a new boot id) changed it 52 to 74. After each, the rescan found all 40 files under
  a new identity (`Files found again`: 40): the same ids, names and file IDs, none missing or unpaired, the rating and
  the 40 analysis rows kept. The older-binary step can't be run: the history is squashed at `88e780b`, which already
  holds S-17.7, so there is no earlier build to make the catalog.

**Windows, 2026-11-07.** The shell script, under Git Bash with the Windows Python; `gallery.exe` release build of the
working tree, whose crates are HEAD's, on NTFS, the 10,000-file library on `D:`: first 1.316 s, unchanged 0.146 s,
renumbered 0.322 s. The renumbered scan paired every row: 10,000 rows, none missing.

The `just perf` gate has run in the pg-dev container since 2026-11-09. Its baseline was last re-measured at `e7576f0`
(the modularity plan's Validation 4, git e428ab2).

### `analyze` and `thumbs::make` on one JPEG

Gungraun, Linux build of HEAD 41eaa1c, the bench's 126 KB sample, 2026-10-31. The functions are named as at that commit:
`analyze::analyze` is `Analyzer::analyze` (`crates/analysis/src/analyze.rs`) and `thumbs::make` is `Maker::make`
(`crates/render/src/maker.rs`).

Two runs gave exactly the same counts (63,494,636 and 50,648,725 instructions, gungraun: "No change"), so a change of
even 0.1% shows. gungraun's estimated cycles, from callgrind's cache simulation, are 86.4 M and 68.7 M.

> **The resize rows are from the old resampler.** They were measured with Lanczos3 through `fast_image_resize`. The
> thumbnail path has since moved to Magic Kernel Sharp 2021 in linear light, one resize for every pipeline
> (`crates/codec/src/resize.rs`, `a70d174`). The Lanczos rows describe the pipeline that no longer runs; the new
> resize has not been measured.

**`analyze::analyze` (the import's work per file): 63.5 M instructions**

| Stage (inclusive, `cgtab.py`)                                                               | Instructions | Share | Calls |
|---------------------------------------------------------------------------------------------|-------------:|------:|------:|
| `analyze` itself                                                                            |       63.5 M |  100% |     1 |
| JPEG decode (`Decoder::decode`; `tj3Decompress8` 21.2 M, Huffman `decode_mcu` alone 11.4 M) |       21.6 M |   34% |     1 |
| Resizes (`resize::resize`: `fit_within` for PDQ, and the ThumbHash input)                   |       19.3 M |   30% |     2 |
| ↳ Lanczos weights (`precompute_coefficients`, mostly `sin`)                                 |        3.3 M |    5% |       |
| PDQ, 8 dihedral hashes (`hash_rgb_dihedral`)                                                |       16.6 M |   26% |     1 |
| ↳ `pdq::box_1d`                                                                             |       13.6 M |   21% | 1,838 |
| ThumbHash (with its resize)                                                                 |       10.0 M |   16% |     1 |
| `pixel_hash` (xxh3)                                                                         |       0.77 M |  1.2% |     1 |
| `file_hash` (BLAKE3 of 126 KB)                                                              |       0.33 M |  0.5% |     1 |
| Metadata (rating, date taken)                                                               |       0.05 M |  0.1% |       |

The ThumbHash row includes its own resize, which is also in the resize row.

**By crate**, self cost following inlined code to its source (`cgtab.py table --by crate`):

| Crate                             | `analyze` | `thumbs::make` |
|-----------------------------------|----------:|---------------:|
| libjpeg-turbo                     |     32.9% |          60.3% |
| fast_image_resize                 |     23.9% |          30.5% |
| pg_analysis (PDQ, mostly)         |     25.5% |           0.0% |
| thumbhash                         |      7.3% |              — |
| libm (`sin`, the Lanczos weights) |      4.0% |           4.5% |
| libc (memset/memcpy, malloc)      |      2.7% |           3.2% |
| std                               |      1.8% |           1.4% |
| xxhash_rust, blake3               |      1.7% |              — |

**`thumbs::make`, height 256: 50.6 M instructions**

| Stage (inclusive)                                           | Instructions | Share |
|-------------------------------------------------------------|-------------:|------:|
| JPEG decode (`tj3Decompress8`)                              |       28.5 M |   56% |
| Resize to 256 px high (Lanczos3)                            |       19.4 M |   38% |
| ↳ Lanczos weights (`precompute_coefficients`, mostly `sin`) |        3.2 M |  6.4% |
| JPEG encode (`tj3Compress8`, q85 4:2:0)                     |        2.4 M |  4.8% |

**The decode is at full scale.** `DECODE_MARGIN = 4` (now `DECODE_MARGIN` in `crates/render/src/display.rs`) asks for ≥ 1024 px high,
and the image is 1017 high, so no DCT scaling is applied. That costs 28.5 M here against `analyze`'s 21.2 M. The margin
is a quality decision (`THUMBNAILS.md`, "Thumbnails"): Lanczos3 from at least 4× the target per side is the thumbnail path, and
this measures its price for images just under 4× the thumbnail height.

**The PDQ box filter's cost.** `pdq::box_1d` is 21% of `analyze`, and the cache misses are concentrated there. It has
65% of the benchmark's L1 read misses and 84% of its L1 write misses. `dct16` makes 2 passes, and each runs it over
every row and then over every column (`stride = width`). That gives 1,838 calls (2 × 919 rows plus columns of the PDQ
input) at 7.4 k instructions each.

### `gallery status`

Release `gallery.exe` of 2026-10-31 15:41, pinterest catalog, 2026-10-31. Catalog: 189,518 files, all analyzed, 5,216
PDQ pairs, no thumbnails. 18 s under SDE.

**1.05 G instructions on the main thread** (`sde -mix`):

| Function                  | Instructions | Share |   Calls |
|---------------------------|-------------:|------:|--------:|
| `sqlite3VdbeExec`         |        796 M | 75.7% |      88 |
| `btreeParseCellPtr`       |         71 M |  6.8% |  1.53 M |
| `sqlite3VdbeSerialGet`    |         40 M |  3.9% |  2.30 M |
| `sqlite3BtreeTableMoveto` |         27 M |  2.5% |   579 k |
| `getCellInfo`             |         25 M |  2.4% |  2.86 M |
| `sqlite3BtreeNext`        |        9.2 M |  0.9% |   617 k |
| `countStep`               |        6.9 M |  0.7% | 384,252 |
| `RtlAllocateHeap` (ntdll) |        5.3 M |  0.5% |    18 k |

- About 96% of the instructions are SQLite running the 8 `count(*)` queries in `Catalog::status`
  (`crates/catalog/src/lookup.rs`). Each count now has its own index where one exists (`files_present`,
  `files_to_import`, `analysis_failed`), so this profile no longer describes it. Startup and the rest of the CLI are a
  few percent.
- **The counts are exact:** `countStep` ran 384,252 times = 189,518 files + 189,518 analyzed + 5,216 PDQ pairs, the
  rows those queries match. The `missing = 1`, `failed` and `file_writes` counts match no rows but still scan.
- The 579 k `sqlite3BtreeTableMoveto` calls are rowid lookups. The two `analysis ⋈ files` joins explain about 379 k
  (one lookup per `analysis` row each). The other ~200 k are probably the `pending` query; not checked.

### JPEG decoders and encoders

Moved to [JPEG_DECODERS.md](JPEG_DECODERS.md): libjpeg-turbo against five CPU decoders, nvJPEG's two backends, NVDEC,
restart markers, lossless baseline conversion, and the decoders researched but not measured. Verdict: keep
libjpeg-turbo, and convert progressive files to baseline (2.6× fewer instructions, identical pixels). Encoders are in
[JPEG_ENCODERS.md](JPEG_ENCODERS.md).

---

### The pairing pass

The tier-1 pairs after the import (`pg_import::pairs`, the join in `pg_dedup::join`), measured for
`PAIRING_PASS_PLAN.md` (deleted in `16f5fa6f`; `16f5fa6f^:docs/plans/PAIRING_PASS_PLAN.md`). The data is the user's library (189,520 files, 187,804 pictures
with orientation hashes). The release build ran on an i7-8700 (6 cores, 12 threads). Every run was on a scratch copy,
never the live catalog.

**The scratch catalog.** *History (2026-11-21): this passage describes a past schema (before migration v9). The current schema is version 1 (`BASELINE_SCHEMA = 1` in `crates/catalog/src/schema.rs`, no migrations), so the steps below do not apply to it.* Start from the copy kept before migration v9
(`<catalog dir>\catalog.sqlite.pre-v9.bak`) placed in a scratch folder as `catalog.sqlite`. Let the CLI migrate it
(`gallery --catalog-dir <scratch> status`): it comes out at v12, with 5,277 pairs and 189,520 files. Copy that file
aside as the source of every run: the scripts copy it fresh for each run, since a pass changes it. The pairs a full pass
makes (`gallery --catalog-dir <copy> pair --again`, then `present_pdq_pairs` dumped as `a b distance`) are the oracle:
5,277 pairs, which every change to the pass must reproduce exactly.

**The machine is shared.** The CPU load before runs varied from 24% to 82%. So every figure is a median of interleaved
runs, and `probe.py sweep` flags and leaves out the runs that start above 30%.

The probe prints one JSON object (`pairs_probe`'s report: every setting, the counts, the wall clock, the cycles and each
timing), and `probe.py` decodes it into a typed record, so a key the probe stops printing is an error, not a zero.

| Command (`python tools/profiling/pairing/probe.py ...`)                                      | Measures                                                                                  |
|----------------------------------------------------------------------------------------------|-------------------------------------------------------------------------------------------|
| `sweep --catalog <src> --workers 1,2,4,6,12 --reps 4 [--owed N] [--slice N] [--cache-kib N]` | `pairs_probe`'s wall clock and its parts (`PairStats::timings`) per worker count; medians |
| `peak-mem --catalog <src> --owed 0,1,30000,187804 [--slice N] [--cache-kib N]`               | peak working set and peak commit (MiB, as the script prints them), sampled every 15 ms    |
| `few-sweep --catalog <src> --owed 1000,2000 [--workers 1,12]`                                | the few-owed path against the sorted path, by owed count: median join and cycles          |
| `oracle --catalog <src> --oracle <pairs.txt>`                                                | every path of the pass against the reference pairs, line by line                          |
| `keep --a <probe A> --b <probe B> --catalog <src> --out <csv>`                               | paired runs of two builds, then `keep.py` judges the CSV (the keep rule)                  |
| `set_owed.py <catalog> <N>`                                                                  | makes N pictures owe their pairs, spread over the ids (either layout)                     |
| `dhat_top.py <dhat-heap.json>`                                                               | the heap sites live at the peak (`target/dhat/gallery.exe --catalog-dir <copy> pair`)     |

**Callgrind, one join at a time** (pg-dev container, `pairs_probe` built there, `PG_PROBE_WORKERS=1`):
`valgrind --tool=callgrind --zero-before=<join entry point> --dump-after=<join entry point> pairs_probe <copy>`.
That writes one dump per slice's join, and `cgtab.py` reads each one. The entry point is `pg_dedup::join::join`; after
the rebuild it is the joiner's per-slice method, kept `#[inline(never)]` so the toggle has a symbol to match. Line-level
counts need the Rust sources at the path the binary names: link `rust-src` at `/rustc/<commit hash>`.

#### Before the rebuild (HEAD `0b82126`)

Pass at 12 workers: **7.4 s median** (11.6 - 12.1 s on 1 worker, 7.2 - 7.4 s at 6, flat past 6 workers). It ran in
slices of 50,000 owed pictures, 4 for the whole library.

Re-measured with `sweep.ps1` once the pass reported its timings, on a quieter machine (2 reps):

| Workers | Total   | Load   | Join   | Write statements | Commits |
|---------|---------|--------|--------|------------------|---------|
| 1       | 10.63 s | 0.27 s | 9.27 s | 0.34 s           | 0.71 s  |
| 12      | 6.56 s  | 0.28 s | 5.15 s | 0.35 s           | 0.74 s  |

The join is 87% of the pass at 1 worker and 78% at 12. The commits cost twice the statements.

| Part               | Wall (12 workers)         | Instructions (1 worker) | Cause                                                                                                                                                                              |
|--------------------|---------------------------|-------------------------|------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| Join preparation   | 1.5 - 1.7 s               | 17.7 G                  | `is_symmetric` recomputed for every picture on every slice: a bit-by-bit 16x16 transpose, 486 ns each                                                                              |
| Sorts              | 2.1 - 2.5 s               | 2.6 G                   | 16 chunks x 4 slices x 2 sides of a 65,536-bucket counting sort of 40-byte entries (561 ms per slice on one thread); the stored side re-sorted every slice; 64 fresh 30 MB buffers |
| Writes             | 1.1 - 1.4 s               | 2.8 G                   | 187,804 `UPDATE`s of the `analysis` row: 98.7 MB of WAL, 22 - 24 checkpoints; `commit()` alone 0.75 - 1.1 s                                                                        |
| Load               | 0.34 - 0.56 s             | 1.49 G                  | rusqlite decoding (0.93 G), three scans of `analysis JOIN files`, a temp B-tree for `ORDER BY`, a second 50 MB copy of the hashes                                                  |
| Scan stages        | 0.9 s (5.2 s on 1 worker) | 54.6 G                  | 1.78 G vector iterations, 7.1 G lane slots for 2.9 G useful candidates                                                                                                             |
| `Catalog::prepare` | about 130 ms              | 0.41 G                  | `mark_unheld_missing` scans 190 k rows (64 ms); the expected schema built twice                                                                                                    |

| Memory           | Peak commit | Rust heap at the peak (dhat)                                                                                                                                    |
|------------------|-------------|-----------------------------------------------------------------------------------------------------------------------------------------------------------------|
| Nothing owed     | 62 MB       |                                                                                                                                                                 |
| One owed picture | 366 MB      | 201.9 MB                                                                                                                                                        |
| All 187,804 owed | 415 MB      | 247.7 MB: `Vec<PairingPicture>` 79.7 MB (17 growth steps allocate 159 MB), the `Vec<Picture>` copy 48.3 MB, the join's base entries 30 + 21 MB, one stage 66 MB |

The other 167 MB of the all-owed peak is SQLite's page cache (the app's 256 MB `cache_size`, filled by the load), the
binary and the stacks. A pass for one owed picture takes 1.3 - 1.6 s (0.18 s with nothing owed), almost all of it fixed
cost: load 0.3 s, the symmetry check 0.43 s, the stored side's sorts 0.35 s, startup.

#### After block B: the data and the join's layout

Block B made the stored hashes the 4 kept orientations (migration 13, with `pairs_owed` as a queue table). The join now
keeps one permuted store, sorts with a radix into three arrays, applies the ordering rule as a suffix, and chunks on the
diagonals. Slices are still 50,000. Medians of 3 quiet runs:

| Workers | Total          | Load   | Join   | Write statements | Commits |
|---------|----------------|--------|--------|------------------|---------|
| 1       | 7.79 s (10.63) | 0.08 s | 7.31 s | 0.18 s           | 0.21 s  |
| 6       | 3.17 s         | 0.08 s | 2.64 s | 0.16 s           | 0.31 s  |
| 12      | 2.85 s (6.56)  | 0.08 s | 2.27 s | 0.17 s           | 0.31 s  |

- **Correctness:** the migrated copy's pass gives the oracle's 5,277 pairs exactly. 0 of 187,808 blobs failed the
  transpose check, and integrity and foreign-key checks are clean.
- **The file:** 209.4 MB at v12, 177.8 MB (169.6 MiB) at v13 after the `VACUUM` and a pass. The migration, `VACUUM`
  included, and a full pass together took 6.3 s at 12 workers.
- **The commits** vary from 35 to 310 ms, with checkpoints; the statements are half of what they were. Block C found
  that most of this, and part of the "before" commits too, is the probe's own `pairs_again`: its WAL was merged by the
  pass's first commits. The load's 0.08 s was read from pages `pairs_again` had just cached.

#### After block C: the pass's connections and `prepare`

Block C reads the pictures on a read-only connection of their own (`Catalog::reader`), bounds the catalog's cache while
the pass writes (`Catalog::bounded_cache`), and makes the slice and the cache size parameters of the pass
(`pairs::Settings`). `prepare` now looks for unheld extensions only when `meta.held_exts` is another build's set, uses the
cached current schema, and does its one-off work on a 16 MB cache. The probe now closes and reopens the catalog after
`pairs_again`, so it times the pass alone (cold cache, no WAL of its own to merge). Medians of 3 quiet runs, the default
16 MB cache:

| Workers | Total          | Load   | Join   | Write statements | Commits |
|---------|----------------|--------|--------|------------------|---------|
| 1       | 7.78 s (10.63) | 0.15 s | 7.35 s | 0.22 s           | 0.03 s  |
| 6       | 3.03 s         | 0.14 s | 2.63 s | 0.23 s           | 0.03 s  |
| 12      | 2.63 s (6.56)  | 0.14 s | 2.22 s | 0.23 s           | 0.03 s  |

**The cache size** of the pass's connections (all 187,804 owed, 12 workers, owed rows set by `set_owed.py` so the probe
reads nothing first; 2 runs each, which agreed within 2 MiB):

| Cache              | Peak commit, all owed | Peak commit, one owed | Load          | Write statements |
|--------------------|-----------------------|-----------------------|---------------|------------------|
| 16 MB (chosen)     | 131 MiB               | 92 MiB                | 0.15 s        | 0.19 s           |
| 32 MB              | 150 MiB               | 92 MiB                | 0.15 - 0.18 s | 0.19 s           |
| 64 MB              | 184 MiB               | 100 MiB               | 0.16 - 0.17 s | 0.19 s           |
| 256 MB (the app's) | 214 MiB               | 147 MiB               | 0.19 s        | 0.21 s           |

Nothing owed peaks at 2 MiB of commit: the pass is one probe. Before the rebuild these peaks were 415 MB (all owed) and
366 MB (one owed).

**`prepare` at every start** (the probe's whole process with nothing owed, 7 - 9 interleaved runs): **42 ms** when the
mark is this build's, against 111 - 126 ms when it is stale and the files are read for unheld extensions. A scan's writes
stamp the mark (`ScanWriter`, and the pairing after a scan), so a row a build with more extensions records is looked at
again at the next start of a build with fewer.

**Migration 13 under the app's pragmas** (gate G2b; the copy aside, the data step and `VACUUM`, from the 209.4 MB v12
copy, 3 runs):

*History (2026-11-21): this passage describes migration 13 of a past schema. The current schema is version 1 (`BASELINE_SCHEMA = 1` in `crates/catalog/src/schema.rs`, no migrations).*

|                                           | Wall        | Peak commit | Peak WAL | File after |
|-------------------------------------------|-------------|-------------|----------|------------|
| The app's 256 MB cache                    | 3.6 - 4.2 s | 438 MiB     | 169 MiB  | 176.4 MB   |
| A 16 MB cache for `prepare`'s work (kept) | 4.3 - 4.4 s | 221 MiB     | 169 MiB  | 176.4 MB   |

The rest of the peak is `VACUUM`'s copy of the file, which `temp_store = MEMORY` builds in RAM. It happens once, at the
first start of a build with migration 13. The pass on the migrated copy gives the oracle's 5,277 pairs exactly.

#### After block D: the join's engine

Block D sorts each stage on 1 - 2 sorter threads while the workers scan the one before (a ring of two stage sets), adds
a few-owed path (each chunk's query values in a bitmap, one pass over the store), makes the slice 200,000 (one slice
for this library), and, with several slices, writes a slice while the next one's join runs. The probe now prints the
join's parts: `prepare` (the slice's query side), `sort` (the time the scan waited for its sorts) and `scan`. Medians of
3 quiet runs, default settings, all 187,804 owed:

| Workers | Sorters | Total          | Load   | Join   | Sort wait | Scan   | Write statements | Commits |
|---------|---------|----------------|--------|--------|-----------|--------|------------------|---------|
| 1       | 0       | 5.15 s (10.63) | 0.15 s | 4.70 s | 0.68 s    | 3.91 s | 0.23 s           | 0.04 s  |
| 2       | 0       | 3.37 s         | 0.17 s | 2.87 s | 0.71 s    | 2.06 s | 0.29 s           | 0.04 s  |
| 4       | 1       | 2.02 s         | 0.15 s | 1.58 s | 0.05 s    | 1.44 s | 0.24 s           | 0.04 s  |
| 6       | 1       | 1.50 s         | 0.15 s | 1.09 s | 0.05 s    | 0.93 s | 0.23 s           | 0.04 s  |
| 12      | 2       | 1.27 s (6.56)  | 0.14 s | 0.83 s | 0.06 s    | 0.68 s | 0.24 s           | 0.04 s  |

The plan's targets: at 12 workers 5x or better, met (5.2x). On one worker 3.5x, **not met** (2.1x; these baselines were
timed with turbo, the results without: "Both rounds against the pass before them" times both alike): what is left there is
the scan itself, 3.9 s on one thread. A pass for a few files, 0.35 s, met (below).

**Correctness on the real data** (`oracle_d.ps1` in the scratch folder, now `probe.py oracle`;
every case gives the oracle's 5,277 pairs
exactly, nothing left owed): all owed in one slice at 12 workers and at 1; all owed in four slices of 50,000, with the
write overlap; and 300, 3,000 and 30,000 owed, with those pictures' pairs deleted first (14, 143 and 1,553 of them), on
the few-owed path (300) and the sorted path (3,000 and 30,000, and 3,000 on one worker).

**G3, the sorter threads** (total, 2 runs each):

| Threads | 0 sorters  | 1 sorter   | 2 sorters  |
|---------|------------|------------|------------|
| 2       | **3.17 s** | 4.37 s     | 4.39 s     |
| 4       | 2.28 s     | **1.96 s** | 2.63 s     |
| 6       | 1.99 s     | **1.51 s** | 1.65 s     |
| 8       | 1.93 s     | **1.41 s** | 1.46 s     |
| 12      | 1.80 s     | 1.51 s     | **1.22 s** |

Below 4 threads a sorter costs a worker the scan needs more; from 10 the scan is fast enough that one sorter falls
behind (it waited 0.33 s at 12). `join::default_sorters`: 0 up to 3 threads, 1 from 4 to 9, 2 from 10. (Since the
second round's step 5 one thread team sorts and scans, and a thread takes a sort's task while the sort is behind; the
sorter threads, this rule and `PG_PROBE_SORTERS` are gone: "One thread team" below.)

**G5, the slice** (total, 2 runs each, the machine busier than for the table above):

| Slice                   | 1 worker | 6 workers | 12 workers |
|-------------------------|----------|-----------|------------|
| 50,000 (4 slices)       | 7.50 s   | 2.13 s    | 1.85 s     |
| 100,000 (2 slices)      | 5.88 s   | 1.63 s    | 1.47 s     |
| 200,000 (1 slice, kept) | 5.08 s   | 1.57 s    | 1.44 s     |

Every slice sorts the whole stored side again and sets up every probe again, so one slice is cheapest. The plan's
400,000 on a synthetic 500,000-picture corpus was not run here: this library is one slice at 200,000. The second
round's step 9 ran it, on a grown catalog ("The settings again", `SLICE`): one slice is faster there, and a slice bounds
only the query side.

**G6, the few-owed path against the sorted path** (join, 2 runs each; the few-owed path forced on with `PG_PROBE_FEW`,
the sorted path forced with 0):

| Owed  | Few-owed, 12 workers | Sorted, 12 workers | Few-owed, 1 worker | Sorted, 1 worker |
|-------|----------------------|--------------------|--------------------|------------------|
| 1     | 60 ms                |                    | 169 ms             | 274 ms           |
| 30    |                      | 256 ms             | 260 ms             | 264 ms           |
| 300   | 92 ms                | 261 ms             | 385 ms             | 297 ms           |
| 1,000 | 189 ms               | 264 ms             | 880 ms             | 388 ms           |
| 2,500 | 308 ms               | 280 ms             | 2,228 ms           | 508 ms           |

The few-owed path's work is spread over every thread; the sorted path's floor (sorting the stored side, about 0.2 s) is
not. So the threshold is per thread: 1,000 query entries (125 owed pictures) per thread, `FEW_ENTRIES_PER_THREAD`
(since the second round's step 9, 221 + 38 owed pictures a thread, the line through the measured crossovers: "The
settings again"). A
first version, which looked each hit up by binary search and read the query's full hash, was 2 - 3x slower per hit
(1,000 owed: 324 ms on 12 workers, 2,862 ms on 1); the kept one sorts each chunk's queries as a stage does and tests a
value and its six low-bit neighbours with one bitmap word.

**G4, the kernel's loop nest: not built.** The swapped loop (stored entries in the vector, the query broadcast) was a
candidate because at 50,000 a stored bucket averaged 11.5 entries against 6.1 queries. At one slice of 200,000 a query
bucket averages 23 (1.5 M entries over 65,536 values) against the same 11.5 stored, so the current loop already
vectorizes the longer side. Register-tiling the query vectors across the 17 probes was not tried either. The one-worker
scan, 3.9 s, is where a better kernel would show.

**Peak memory** (default settings, 12 workers, 2 runs that agreed within 2 MiB):

| Owed    | Peak commit | Join   | Path        |
|---------|-------------|--------|-------------|
| 0       | 2 MiB       |        | (one probe) |
| 1       | 75 MiB      | 91 ms  | few-owed    |
| 300     | 76 MiB      | 184 ms | few-owed    |
| 3,000   | 118 MiB     | 292 ms | sorted      |
| 30,000  | 148 MiB     | 393 ms | sorted      |
| 187,804 | 254 MiB     | 822 ms | sorted      |

These met the plan's 330 MB cap, since removed: peak commit is recorded with each change, not held to a target. Before
the rebuild these were 366 MB (one owed) and 415 MB (all owed). A pass with
one owed picture takes 0.24 s in all (0.15 s of it the load), against 1.3 - 1.6 s before.

#### One join under callgrind, one worker (P-13, `98c6973`)

`pairs_probe` built in the pg-tools container, on the migrated copy, all 187,804 owed, `PG_PROBE_WORKERS=1` (at
`98c6973` also `PG_PROBE_SORTERS=0`, a switch gone with the sorter threads): `valgrind --tool=callgrind --cache-sim=yes --branch-sim=yes --zero-before='<pg_dedup::join::Joiner>::join'
--dump-after='<pg_dedup::join::Joiner>::join'`. The join: **36.7 G instructions, 452 M mispredicted branches** (8.8%
of 5.1 G conditional branches), 120 M D1 read misses, 128 M D1 write misses. The prototype had predicted 19 G for the
scan; it counted the iterations right (670 M vector iterations, 204 M (stored entry x probe) setups, both as predicted)
and the cost of each wrong.

| Part                                                                  | Instructions | Mispredicts | Cache                               | Where                                                         |
|-----------------------------------------------------------------------|--------------|-------------|-------------------------------------|---------------------------------------------------------------|
| The scan (`scan_avx2`, with its inlined intrinsics and bounds checks) | 26.8 G       | 413 M       | 66 M D1 read misses                 | `join.rs` `scan_avx2`, `suffix`                               |
| - the ordering rule's pointer (`suffix`'s `while`)                    | 3.9 G        | **216 M**   |                                     | a data-dependent walk per stored entry                        |
| - the vector loop's exit (`while y < qhi`)                            | 1.8 G        | **197 M**   |                                     | one per setup: the trip count changes with every stored entry |
| - the popcounts and compares (intrinsics)                             | 11.4 G       |             |                                     | 17 instructions per 4 lanes                                   |
| - the lanes that pass (`consider`)                                    | small        | 0.8 M       |                                     | 670 M lane tests, almost none pass                            |
| The sorts (`StageSet::sort`, 16 stages)                               | 4.7 G        | 12 M        | 50 M D1 read, 126 M D1 write misses | the radix's second pass scatters into 256 buckets x 3 arrays  |
| The slice's query side (transposes, permutation)                      | 0.5 G        |             |                                     |                                                               |

Callgrind's branch model has no history, so its 413 M overstate the hardware's (289 M, next section), and its estimate
of the mispredicts' cost here (6 - 8 G cycles, "roughly 1.5 s") is superseded by the cycle samples below. The full
hashes the candidates read from the 48 MB store (`Sides::words`) do not show: so few lanes pass the head test that
`consider` is negligible (the hardware agrees: under 1% of the scan's cycles).

#### The one-worker scan on the hardware (P-13, `98c6973`)

Same pass (all owed, `PG_PROBE_WORKERS=1`), the Windows release build, i7-8700, VBS on. Two WPR
traces: counters read at every context switch (`HardwareCounter` with `InstructionRetired`, `BranchMispredictsRetired`,
`UnhaltedCoreCycles` on `CSwitch`; deltas charged to the thread switched out), and `UnhaltedCoreCycles` sampled every
65,536 cycles (keyword `PmcProfile`, `SampledCounter`), the samples mapped to the probe's image through the loader
events. Both read with a ctypes ETW reader (`OpenTraceW`/`ProcessTrace`; the counters are the
`EVENT_HEADER_EXT_TYPE_PMC_COUNTERS` extended item, the samples PerfInfo opcode 47). Sampling mispredicts
(`BranchMispredictsRetired` or `BranchMispredictions`) recorded no event on this machine, and a profile with two sampled
sources kept only one.

- **The scan's threads: 28.9 G instructions, 16.6 G cycles (1.74 per cycle), 289 M mispredicts.**
- Cycle samples in `scan_avx2`: 267,367 (17.5 G cycles, the sampling run's scan 4.9 s against 3.9 s unsampled):

| Part of `scan_avx2`                                   | Share | Per unit                                                                                                      |
|-------------------------------------------------------|------:|---------------------------------------------------------------------------------------------------------------|
| The vector loop                                       | 47.9% | about 12 cycles per iteration (669 M); its floor is about 6 (23 fused uops at 4 a cycle, 6 of them on port 5) |
| The ordering rule's pointer (`suffix`'s walk)         | 23.0% | about 19 cycles per setup (204 M)                                                                             |
| A stored entry's setup (code, head words, broadcasts) | 25.1% | of which 12.1% on the three instructions where the walk returns: its exit's recovery                          |
| The bucket and probe loops                            |  3.1% |                                                                                                               |
| Lanes that pass, `consider`, the store reads          |  0.9% |                                                                                                               |

- The sorts: 46,616 samples (about 3 G cycles). The radix's second pass (three arrays) is 24% of them; zeroing the
  output and scratch arrays every stage (`clear` then `resize`) 9%.
- **Loop counts replayed on the real hashes** (every setup's suffix from the sorted codes): 668,985,053 vector
  iterations and 204,314,684 setups, callgrind's counts. A fixed trip count per (bucket, probe), the whole query
  bucket for every stored entry, would be 1,273,969,575 iterations (1.90x). 75% of the setups meet a query bucket of
  17 - 32 entries, so a special case for small buckets changes nothing (1.00x at 4 or 8 entries).

What this says about the leads (P-13). A kernel with fixed trip counts doubles the loop that is already half the scan
and runs at twice its floor, against the walk's 23 - 35%: a loss unless the loop then runs near its floor, and at 12
workers it loses the hyperthread's cover for its stalls. The ordering rule needs no lane mask in any kernel: `consider`
rejects what is not owed. The swapped loop has the same counts. The second-pass rewrite saves at most part of 24% of
the sorts (about 0.17 s on one worker, hidden behind the scan from 4 threads). What the samples point to is the walk:
its exit is unpredictable (it advances 0 - 3 entries a time), and an 8-wide compare from the pointer gives the same start
with one branch that almost never fires (the pointer moves at most a bucket, about 23 entries, per probe).

**After the vector start** (`suffix_avx2`, the AVX2 kernel's only change; the codes padded by eight). Same pass, HEAD's
build and the new one interleaved, 5 runs each, a fresh catalog copy per run, CPU load 10 - 34% before the runs;
medians in ms:

| Workers | Build        |  Pass |  Join | Sort wait |          Scan (min - max) |
|--------:|--------------|------:|------:|----------:|--------------------------:|
|       1 | `98c6973`    | 5,003 | 4,576 |       683 |     3,802 (3,784 - 3,890) |
|       1 | vector start | 4,356 | 3,890 |       667 | **3,109** (3,053 - 3,226) |
|      12 | `98c6973`    | 1,279 |   849 |       112 |           655 (637 - 688) |
|      12 | vector start | 1,258 |   808 |       185 |       **523** (513 - 547) |

The scan is 18% faster on one worker and 20% on 12; the oracle's 5,277 pairs are identical on all seven paths of the
check (one slice, slices of 50,000, one worker, 300 / 3,000 / 30,000 owed). On 12 workers most of the gain moves into
the sort wait (112 -> 185 ms): two sorters no longer keep ahead of a 523 ms scan, so the join there is now bound by the
sorts, and the sorts' costs (the second pass 24%, the zeroing 9%) are no longer hidden.

#### The scan kernel (pairing plan, second round, step 3)

The kernel tests a stored entry against eight query entries at once: the stage's head (`w` `u32` words of the chunks
after its own), the stored side's in rows and the query side's in columns, against a bound exact for the pairs the
stage reports (`31 - 2 x earlier chunks outside the head - [the probe flips a bit]`, at least 4). Same machine and
build as above; turbo off (the power plan's maximum processor state at 99%).

**The head's width per stage.** Each stage's one-worker scan at one to five words, two runs each (median ms; in
parentheses, the candidates tested in full when over 1 M; from 2 words on most stages are at the floor of about 19,500
true near-pairs):

| Stage |           W = 1 |          W = 2 | W = 3 | W = 4 | W = 5 | Chosen |
|------:|----------------:|---------------:|------:|------:|------:|-------:|
|     0 | 2,441 (152.9 M) | 1,942 (57.6 M) |   312 |   335 |   360 |      3 |
|     1 | 2,948 (149.1 M) | 1,678 (31.4 M) |   289 |   333 |   335 |      3 |
|     2 | 2,598 (151.7 M) | 1,207 (14.8 M) |   289 |   334 |   349 |      3 |
|     3 | 2,944 (148.0 M) |    779 (5.5 M) |   284 |   308 |   340 |      3 |
|     4 | 2,701 (147.1 M) |    457 (1.7 M) |   378 |   321 |   340 |      3 |
|     5 | 3,069 (140.6 M) |            340 |   272 |   316 |   367 |      3 |
|     6 | 2,525 (123.3 M) |            286 |   289 |   333 |   350 |      2 |
|     7 |  2,539 (88.3 M) |            258 |   275 |   367 |   345 |      2 |
|     8 |  1,800 (48.4 M) |            270 |   341 |   316 |   360 |      2 |
|     9 |  1,284 (18.3 M) |            266 |   324 |   313 |   343 |      2 |
|    10 |     611 (4.6 M) |            382 |   294 |   324 |   343 |      2 |
|    11 |             328 |            275 |   288 |   308 |   394 |      2 |
|    12 |             231 |            270 |   304 |   339 |   343 |      1 |
|    13 |             230 |            258 |   313 |   312 |   348 |      1 |
|    14 |             221 |            330 |   319 |   328 |   356 |      1 |
|    15 |             214 |            276 |   291 |   332 |   340 |      1 |

A stage scans about 150 M lanes. One more word costs about 24 ms a stage (0.16 ns a lane; the columns at 3 - 5 words,
where the candidates are at the floor). A false candidate costs from 14 ns, when nearly every lane is one and the
store's lines are reused (stage 0 at one word: 152.9 M for 2.1 s over its 3-word time), to about 100 ns when they are
few and each misses the cache (stage 3 at two words, 5.5 M for 0.49 s; stage 4, 1.7 M for 0.17 s). A width is decided
where the candidates are few, so the rule takes the 100 ns. The rule (`FULL_TEST_COST`, `widths()` in
`crates/dedup/src/join.rs`) takes, per stage, the `W` that minimises `W + 600 x P(Bin(32 W, 1/2) <= bound(c, W))`, a
false candidate's chance of passing a head of uniformly random bits. It gives 3 words for stages 0 - 5, 2 for 6 - 11
and 1 for 12 - 15, the fastest column of each row bar noise. The same table comes out for any cost ratio from about
500 to past 1,200. Whole passes on that table against uniform widths (one worker, scan ms): 3,860 at the table, 4,316 at
3 words everywhere, 4,636 at 4 and 8,582 at 2. With the final kernel, all owed: one worker 3,513 - 3,547 at the table,
3,831 - 3,865 at 3 words, 3,898 - 3,911 at 4 - 4 - 3 - 2 (stages in sixes, sixes, fours); 12 workers 558 - 568, 590 -
593 and 689 - 693.

**The plan's flat list, measured and dropped.** The plan had each run write (stored entry, eight queries) slots into a
list that fits in L1, and the kernel loop over the list, removing the loop exit of every (stored entry, probe), the
mispredict that dominated the old kernel. It did remove them, but every stored entry then costs about 78 instructions
to build its slots (the suffix, its conversions, the list's bounds and pointers reloaded from the stack) on top of
about 40 per slot. Counters on context switches, the whole pass, all owed:

| Kernel                              | Workers |      Cycles | Instructions | Mispredicts | Scan (ms) |
|-------------------------------------|--------:|------------:|-------------:|------------:|----------:|
| step 2 (4 lanes, 128-bit head)      |       1 |     18.87 G |       34.3 G |       131 M |     4,411 |
| flat list                           |       1 |     17.57 G |       43.8 G |        67 M |     3,994 |
| each stored entry's slots in a loop |       1 | **16.36 G** |       33.9 G |        95 M | **3,605** |
| step 2                              |      12 |     25.15 G |       34.4 G |       134 M |       676 |
| flat list                           |      12 |     27.03 G |       43.9 G |        73 M |       709 |
| each stored entry's slots in a loop |      12 | **22.40 G** |       34.0 G |        97 M |   **570** |

On one worker the list's fewer stalls outweighed its extra instructions; on 12, two threads to a core, the sibling
already filled those stalls and the instructions are what cost, as the one-worker section above foresaw for fixed trip
counts (at 6 workers, one to a core, the two were level). Testing every slot of the bucket for every stored entry, the
ordering rule as a lane mask, with no list and no suffix, was worse again (50.1 G instructions): the lanes before the
suffix are half the work in a pass where every picture is owed.

**Small buckets.** A query bucket of at most eight entries (most of them when a slice is 50,000 pictures, and nearly
all with 3,000 owed) is loaded once: its heads and pictures, and its lanes before the end. Each stored entry is then
one straight-line test, the ordering rule a mask of those lanes. Before that, these buckets took the list's or the
suffix's overhead per stored entry: four slices of 50,000 on one worker went from 9.5 s of scan to 6.3 s. The
few-owed path tests a hit on the full hash, kept beside the query's code: the few query pictures stay in cache, so a
head saves nothing there.

**Kept** (6 pairs per workload against step 2, alternating, a fresh catalog copy per run; medians in ms, cycles in M;
the change's Hodges-Lehmann estimate on cycles with its 95% interval):

| Workload                  |           Pass |           Cycles |  Sort wait |           Scan | Cycles, estimate      |
|---------------------------|---------------:|-----------------:|-----------:|---------------:|-----------------------|
| all owed, 1 worker        | 5,808 -> 4,974 | 18,312 -> 15,728 | 708 -> 764 | 4,410 -> 3,540 | -14.0% [-15.5, -10.2] |
| all owed, 12 workers      | 1,476 -> 1,476 | 25,168 -> 21,438 | 130 -> 272 |     670 -> 542 | -14.9% [-15.3, -14.4] |
| 300 owed, 1               |     566 -> 577 |   1,773 -> 1,814 | 228 -> 242 |       68 -> 64 | +4.9% [-3.6, +27.5]   |
| 300 owed, 12              |     338 -> 344 |   3,300 -> 3,314 |     7 -> 6 |       70 -> 77 | +1.1% [-1.0, +2.0]    |
| 3,000 owed, 1             |     896 -> 873 |   2,793 -> 2,754 | 234 -> 248 |     360 -> 342 | -1.6% [-3.6, +21.5]   |
| 3,000 owed, 12            |     602 -> 582 |   3,966 -> 3,782 | 204 -> 212 |       82 -> 75 | -4.8% [-8.6, +0.7]    |
| four slices of 50,000, 12 | 2,300 -> 2,025 | 51,278 -> 39,215 | 330 -> 466 | 1,478 -> 1,046 | -23.3% [-24.2, -22.6] |

No workload's interval lies above zero, and three are real gains. On 12 workers the full pass's wall clock does not
move: its scan is 19% shorter, and the time moves into the sort wait (130 -> 272 ms). The two sorters do not keep up
with the faster scan, and the columns cost the sort about 8% more on one worker. Step 5's thread team is what removes
that wait. The pairs are the oracle's 5,277, identical on all seven paths of the check.

#### The few-owed path's lists (pairing plan, second round, step 4)

The few-owed path tested, for each stored entry and chunk, its value and its 16 one-bit neighbours against a bitmap of
the query values: 11 bitmap words a chunk (the value and its six low-bit neighbours share one). Now each chunk lists
every query entry under its value's 17 probes, built by a counting sort on the join's threads. A stored entry tests
one bit per chunk, and on a hit reads that value's list: the same candidates, each once, because a value's probes are
distinct and `u` is among `v`'s probes exactly when `v` is among `u`'s. The query entries' codes and hashes are kept
once, shared by the chunks' lists.

Kept (6 pairs against step 3, all seven workloads; only 300 owed on 12 workers takes the few-owed path at the
default threshold of 1,000 entries a thread): cycles -32.9% [-35.7, -32.2], scan -41.4% [-45.6, -36.8], the lists'
build 6 -> 2 ms. The other workloads' estimates are within noise. At 1,400 owed (11,200 entries, near the 12,000 the
threshold allows on 12 workers), two runs each: join 250 - 262 ms before, 219 - 227 after, and 305 - 329 on the sorted
path. The sorted path takes fewer cycles there (2.8 G against 6.1 G), which step 9's re-tuning of the threshold
weighs.

#### No per-slice transposes (pairing plan, second round, step 1's remainder)

A slice no longer builds its query pictures' transposed orientations (32 bytes each, up to 25.6 MB for a slice of
200,000) or the rank of each picture among them. The sort reads a transposed entry as the stored orientation's 16
chunks renamed (`transposed_chunks`), and a hit renames the full hash. A first version that renamed the full hash for
every entry the sort read cost the one-worker sort about 150 ms. Kept (6 pairs against step 4): prepare 50 -> 1 ms on
every slice; cycles -1.7% [-3.5, -0.3] all owed on one worker and -3.0% [-7.8, -0.8] at 3,000 owed on one, the others
level. The scan of four slices on 12 workers is +3.6% [+0.6, +19.7] by the clock with its cycles level (+0.1%): the
renaming on a hit, the cold path.

#### One thread team (pairing plan, second round, step 5)

A join's threads are one team that does all of its work, claimed from one schedule: each stage's sorts (the first
pass by blocks, the second by regions), then its scan by blocks of 128 buckets; on the few-owed path, the table, the
16 chunks' lists and the pass over the store. The sorter threads, the per-stage spawns (about 160 threads a pass) and
the caller's own sorts below 4 threads are gone. `sort` and `scan` in the timings are now the team's thread time,
summed, with `starved` (a thread waiting at a phase's tail) and `paused` beside them.

Kept (6 pairs against step 1's remainder, gated on time; cycles beside):

| Workload           | Join (pass on four slices) | Cycles |
|--------------------|----------------------------|--------|
| all owed, 1 worker | +0.15% [−1.44, +1.77]      | +0.6%  |
| all owed, 2        | −14.25% [−16.92, −10.28]   | −0.2%  |
| all owed, 4        | −11.26% [−15.68, −6.72]    | +1.2%  |
| all owed, 6        | −5.92% [−12.41, +4.59]     | +3.7%  |
| all owed, 8        | −20.70% [−22.03, −18.65]   | +5.4%  |
| all owed, 12       | −16.96% [−25.00, +3.74]    | +8.3%  |
| 300 owed, 1        | −3.69% [−5.36, −1.23]      | −1.3%  |
| 300 owed, 12       | −2.38% [−7.06, +2.53]      | −0.8%  |
| 3,000 owed, 1      | −2.37% [−3.58, −0.66]      | −0.5%  |
| 3,000 owed, 12     | −48.86% [−50.00, −48.08]   | +24.9% |
| four slices, 12    | −14.67% [−18.24, −11.20]   | +6.7%  |

- **Cycles against time.** On 12 workers the team runs the same instructions as before (all owed: 32.6 G against
  32.7 G) and its cycles rise with the threads: about +3% at 6 workers (one a core), +8 - 13% at 12 (two). The old
  split left scan threads idle while the sorters ran; the team keeps each core's second thread busy, which runs
  slower. That is why the keep rule's gate moved from cycles to time.
- **No ring of stage sets.** Sorting the next stage while this one scans (two sets of buffers), with sorts first,
  was never faster than one set at 2 - 12 workers (join +0.4 to +4.7%, a proven loss at 8), nor with scans first. The
  ring ends the wait at a phase's tail (`starved` 2 - 23 ms against 22 - 384 ms of thread time), but its sorts cost
  60 - 360 ms more thread time: two sets' memory is twice one's. On one worker, where nothing runs beside the task in
  hand, the second set made the join about 6% slower (300 owed: 352 against 332.5 ms, medians of 8).
- **The sort's buffers as slices.** With each block's buffers its own, the first pass's scatter (through the block's
  `Vec`s) and the second pass's flattened walk over (block, record) reread the buffers' bounds after every store: the
  one-worker sort was 10 - 13% slower than step 1's (stored side, 300 owed: 227 → 256 ms). A slice taken once per
  buffer, and the second pass block by block, brought it to 231 ms.
- **The thread budget during an overlapped write.** Four slices at 11 workers against 12: pass +0.3% [−5.8, +5.8],
  the write faster (−13.8%) and the join slower by as much. The join keeps every thread.
- **The tails.** On four slices of 50,000 at 12 workers the threads wait 0.8 - 1.8 s of their time at phase tails
  (`starved`), 70 - 150 ms of the joins by the clock: step 9's tuning of the tasks' sizes.

#### The write (pairing plan, second round, step 7)

**Where it went.** `crates/catalog/examples/pairs_write_probe.rs` replays the pass's write of all 187,804 pictures
and 5,277 pairs on a copy of the catalog: transactions of 2,000 owed pictures (the value this measurement used; the pass's
`WRITE` is 4,000 in `crates/import/src/pairs.rs` now, so a run that compares with the pass names 4,000), the catalog's
settings and the pass's 16 MB cache, a fresh connection, every picture owed and no pair stored before each run. The probe
takes those values from `PG_PROBE_WRITE=2000` and `PG_PROBE_CACHE_KIB=16384` (they have no default, so a run names what it measured). Each variant changes one part
(medians of 6 runs, ms):

| Variant                                                                 | Statements | Commits |     Total |  WAL after |
|-------------------------------------------------------------------------|-----------:|--------:|----------:|-----------:|
| today's `PairsWriter` (each pair and done guarded by the stored hashes) |        293 |      45 |       340 |     4.0 MB |
| the same, `wal_autocheckpoint = 0`                                      |        285 |      23 |       308 |     4.9 MB |
| the same writes, unguarded                                              |        106 |      45 |       151 |     4.0 MB |
| the guards' reads alone                                                 |        172 |       1 |       173 |          - |
| the guards' reads, every `analysis` page cached                         |        117 |       1 |       117 |          - |
| a `SELECT` of each statement's parameters                               |         35 |       1 |        36 |          - |
| the transactions alone                                                  |          1 |       0 |         1 |          - |
| the set-based guard (one `rarray` read, one `rarray` delete a batch)    |        271 |      43 |       315 |     4.0 MB |
| its read alone / its delete alone                                       |   151 / 94 |  1 / 16 | 152 / 109 | - / 3.3 MB |

- **The guard's reads are over half of it** (~190 ms): ~55 ms fetching the `analysis` pages (the cached variant's
  difference), the rest the seeks and the row decodes of ~198,000 reads (each statement ~0.18 µs).
- **The writes** (the `pairs_owed` deletes and the pair inserts) are ~105 ms, the commits ~45 ms, of which ~22 ms is
  the one auto-checkpoint the pass's 4.9 MB of WAL makes.
- **The set-based guard alone saves 7%:** it does the same seeks, in fewer statements.

**What was built.** The set-based guard (one read of a batch's owners and partners by exact ids, bound as one array;
a picture passes when its analysis is there with the load's hashes and quality; one delete of the passing owners),
and `meta.pairing_epoch` (migration 14): triggers move it on what the pairs depend on, and a write whose epoch is
the load's skips the read. `meta.pairing_version` is checked by every write transaction.

*History (2026-11-21): this passage describes migration 14 of a past schema. The current schema is version 1 (`BASELINE_SCHEMA = 1` in `crates/catalog/src/schema.rs`, no migrations); `meta.pairing_epoch` is part of its baseline (`crates/catalog/src/baseline.sql`), not a separate step.*

Kept (6 pairs against step 6, `0c8401e`; build B on the catalog already at version 14). The time gate (join; the pass
on four slices) is level everywhere: all workloads kept, median −0.09%. Where the change is:

| Workload           | Pass                     | Write                 | Write, ms (A → B) |
|--------------------|--------------------------|-----------------------|-------------------|
| all owed, 1 worker | −3.96% [−4.71, −3.22]    | −61.2% [−63.8, −56.7] | 316 → 119         |
| all owed, 12       | −14.98% [−37.59, −12.33] | −59.1% [−69.8, −54.8] | 291 → 121         |
| 300 owed, 1        | +0.00% [−6.37, +2.74]    | −66.7%                | 3 → 1             |
| 300 owed, 12       | −2.69% [−9.06, +3.61]    | −71.1%                | 3 → 1             |
| 3,000 owed, 1      | −0.46% [−1.53, +1.84]    | −83.8%                | 19 → 3            |
| 3,000 owed, 12     | −9.07% [−22.87, −3.60]   | −76.5%                | 19 → 4.5          |
| four slices, 12    | −1.27% [−9.63, +0.70]    | −51.9% [−60.9, −40.9] | 581 → 275         |

- **The load** reads each picture's quality and the two marks too: level (estimates −1.9 to +3.5%; two intervals wide
  with one noisy pair each).
- **On four slices** the write overlaps the next join, so its 300 ms come off the pass only where the write was the
  longer of the two.
- **The triggers' cost elsewhere.** `owe_pairs_again`'s insert of every owed row (`gallery pair --again`, a new
  pairing version), 6 alternating runs on copies: 137 ms with no epoch trigger, 280 ms with one on `pairs_owed`, which
  was therefore not built. The analysis triggers fire once per stored analysis or failure: the import flush bench
  (`ir::catalog::import_flush::batch`, 500 stores in one transaction, callgrind) went from 145,131,705 instructions at
  `0c8401e` to 148,321,771 at `57bda80`, **+2.20%** (estimated cycles +2.13%), about 6,400 instructions a store for
  the trigger's `UPDATE meta`, against about 290,000 for the store itself.

**The single copy of the hashes** (the rest of step 7). The pass hands the load's hashes to the join and frees them
once its store is made; the guard takes a picture's from the store (`Joiner::original`, the permutation undone). Kept
(6 pairs against `57bda80`; the three workloads with no verdict at first, each from one or two runs slow in wall time
alone with cycles level, kept when run again): no workload's time or cycles changed (estimates −1.6 to +3.2%, median
−0.25%). The oracle's pairs are identical on all seven paths, with every write guarded too (`PG_PROBE_GUARD`).

| Owed    | Peak commit, A → B (MiB, 2 runs each) |
|---------|---------------------------------------|
| 1       | 75 → 75                               |
| 300     | 76 - 77 → 76 - 77                     |
| 30,000  | 137 - 138 → 114                       |
| 187,804 | 202 - 203 → 179 - 180                 |

- **Two losses found on the way, both measured and removed.** The first build lost 14 - 21 ms on every join
  (+17% on 300 owed at 12 workers): timing the join's parts put all of it in `Joiner::new`, and the assembly showed
  `permuted` calling `pg_model::pdq::transpose_rows` out of line once `unpermuted` became its second caller in
  pg-dedup (73 instructions and a call, against 343 inlined; `#[inline]` did not change LLVM's choice, so it is
  `#[inline(always)]`). Then freeing the 24 MB copy took 1.9 ms on the pass's thread, a proven +1.1% on a one-worker
  join for 300 owed, so it is freed on a thread of its own beside the first join.

#### The load (pairing plan, second round, step 8)

**Where it went.** `crates/catalog/examples/pairs_load_probe.rs` times the load's parts on a copy of the catalog with
every picture owed, each on a fresh read-only connection with the pass's 16 MB cache (`PG_PROBE_CACHE_KIB=16384`), as `Catalog::reader` opens it
(the pages come from the OS's file cache, as after an import). Medians of 6 runs; the probe is one thread, so its
cycles are the load's:

| Variant                                           |     Wall | Cycles | What                                                                |
|---------------------------------------------------|---------:|-------:|---------------------------------------------------------------------|
| the load (`459c8e0`)                              | 211.9 ms |  674 M | open, `count(*)`, the joined statement, the hashes decoded and kept |
| the connection opened and closed                  |   2.0 ms |    7 M |                                                                     |
| `count(*)` of `analysis`                          |   8.3 ms |   27 M | the columns' capacity                                               |
| the joined statement, stepped                     | 178.1 ms |  565 M | `analysis`, a `files` lookup and a `pairs_owed` lookup per row      |
| the same, every column read                       | 198.9 ms |  632 M |                                                                     |
| the same, every page cached first                 | 104.9 ms |  334 M |                                                                     |
| `analysis` alone, scanned                         |  93.8 ms |  298 M |                                                                     |
| `analysis` alone, cached                          |  43.0 ms |  137 M |                                                                     |
| the files with an identity                        |  21.6 ms |   69 M | `UNIQUE(volume, file_ref)`'s index alone                            |
| the displaced, present, and present pending files |  17.1 ms |   54 M | three indexes alone                                                 |
| `pairs_owed`, in order                            |  14.9 ms |   47 M |                                                                     |

- **The lookups cost about 85 ms** (the joined statement against `analysis` alone), and fetching pages is about half
  of every statement (cached against not).
- **The id sets read from indexes** cost less than the lookups they replace.

**What was built.** The load reads four id sets first, each from an index alone (the files with an identity, the
present files, the present pending ones, the owed pictures), sorted, and then scans `analysis` with the quality floor
in file-id order, walking each set beside the scan. The sets are sorted lists, not bitmaps, so a catalog's largest
id does not size them. The columns' capacity is the identity set's size, so `count(*)` goes. An analysis with no
`files` row stays out, as the inner join left it (the identity set, not the displaced ids, is what keeps it out).

The new load in the probe: **170.5 ms, 542 M cycles** (from 211.9 ms and 674 M). Kept (6 pairs against `459c8e0`; the
join's gate on 300 owed at 12 workers, on the bound at first, kept when run again):

| Workload           | Load, ms (A → B) | Load                     | Pass                     |
|--------------------|------------------|--------------------------|--------------------------|
| all owed, 1 worker | 208 → 168        | −19.23% [−22.22, −17.48] | −1.55% [−2.35, −1.00]    |
| all owed, 12       | 216 → 168        | −19.56% [−30.13, −2.37]  | −2.73% [−9.67, +5.97]    |
| 300 owed, 1        | 220 → 154        | −28.65% [−39.84, −7.17]  | −10.30% [−17.31, −3.26]  |
| 300 owed, 12       | 224 → 151        | −33.12% [−40.16, −26.15] | −22.97% [−28.16, −17.41] |
| 3,000 owed, 1      | 227 → 152        | −35.04% [−43.77, −28.83] | −11.58% [−15.78, −6.12]  |
| 3,000 owed, 12     | 228 → 154        | −32.91% [−36.36, −29.60] | −18.41% [−21.48, +19.70] |
| four slices, 12    | 210 → 166        | −20.57% [−22.54, −18.22] | −4.03% [−8.07, +3.39]    |

The oracle's pairs are identical on all seven paths. A differential test checks the load against the joined
statement on random catalogs (sparse ids, two far past the others, every file state, owed rows of analyses that are no
picture, an analysis with no file), and fails with either the identity or the pending check taken out.

**The split load** (item 3). `analysis` is scanned in as many parts as the join has threads, each on a read-only
connection and a thread of its own, cut at equal counts of files with an identity, while the catalog's reader reads
the other id sets. The parts fill their own slices of the columns, which are then moved together in id order (one
copy of the hashes throughout). The reader reads the pairing marks first, so every part's snapshot is the marks' or
later: a change between them moves the epoch, and the writes guard. A load in one part (one worker, or in memory) is
the lookup-free load as before.

Its first build, timed by phase at 4 and 12 parts, was held up by something global: a connection's open took 8 - 10
ms with 4 at once and 28 - 37 ms with 12, against 2 ms alone, and the parts' scans and the sets' read each took about
twice as long as alone. The bundled SQLite kept its process-wide memory statistics, so every allocation took one
global mutex. Without them (measured at `bed9346`, when `.cargo/config.toml` set `SQLITE_DEFAULT_MEMSTATUS=0`, one of
SQLite's recommended options; the setting is now the rusqlite fork's `photo-gallery-defaults` feature, see
`vendor/README.md`, and the catalog's compile-options test pins it):

| Parts |          Statistics on |                   Off |
|-------|-----------------------:|----------------------:|
| 4     |                 101 ms |                 85 ms |
| 12    | 117 ms, 2,122 M cycles | 99 ms, 1,308 M cycles |

On its own the flag is level on the pass (`bed9346` against `c5ee017`, kept everywhere). The import flush bench went
from 148,321,771 instructions to **128,931,175 (−13.1%)**, below its count before the epoch (145,131,705), and the
catalog's test suite, whose tests run on parallel threads with connections of their own, from 70 - 76 s to 19 s.

The split load by parts (the probe, every picture owed, medians of 6):

| Parts     |   1 |   2 |   3 |   4 |   5 |   6 |     8 |    12 |
|-----------|----:|----:|----:|----:|----:|----:|------:|------:|
| Wall, ms  | 166 | 125 |  89 |  87 | 103 |  90 |    96 |    98 |
| Cycles, M | 529 | 746 | 682 | 754 | 922 | 876 | 1,121 | 1,313 |

From 3 parts on, the wall is the reader's own reads: the identity set before the cut (about 26 ms) and the other three
sets beside the parts. More parts only add cycles. The parts' count is the join's threads for now; step 9 tunes it.

Kept (6 pairs against `bed9346`; the one-part load first lost 4 ms to filling and moving the columns, which a load in
one part now skips):

| Workload           | Load, ms (A → B) | Load                     | Pass                     | Cycles                   |
|--------------------|------------------|--------------------------|--------------------------|--------------------------|
| all owed, 1 worker | 167 → 168        | +1.16% [−1.79, +4.79]    | −0.24% [−1.29, +1.51]    | −0.17%                   |
| all owed, 12       | 168 → 94         | −44.31% [−45.40, −42.86] | −8.34% [−12.81, −5.03]   | +3.97% [+2.97, +4.88]    |
| 300 owed, 1        | 151 → 152        | −8.20% [−22.56, +3.38]   | −2.29% [−6.98, +1.27]    | +0.77%                   |
| 300 owed, 12       | 154 → 80         | −45.23% [−49.36, −38.56] | −29.96% [−34.00, −25.51] | +40.00% [+37.25, +46.52] |
| 3,000 owed, 1      | 154 → 154        | +2.31% [−18.03, +26.62]  | −1.92% [−6.87, +0.49]    | −2.88%                   |
| 3,000 owed, 12     | 154 → 78         | −48.84% [−50.97, −46.05] | −21.81% [−22.67, −20.19] | +18.33% [+15.55, +19.84] |
| four slices, 12    | 166 → 94         | −43.68% [−47.19, −31.52] | −3.75% [−8.66, +0.65]    | +2.00%                   |

The cycles a split load adds at 12 workers are the parts past the three the wall needs. Peak commit +2 - 4 MiB (75 - 77
→ 78 - 79 with 1 or 300 owed, 179 → 182 - 183 with all). The oracle's pairs are identical on all seven paths, with
every write guarded too, and the differential test runs the split load on a file at 1, 2, 3, 5 and 64 parts (failing
with either part boundary off by one).

#### The settings again (pairing plan, second round, step 9)

Each setting is compared inside one binary, through the probe's switches (`PG_PROBE_LOAD_PARTS`, `PG_PROBE_WRITE`,
`PG_PROBE_WORKERS`, `PG_PROBE_FEW`, `PG_PROBE_CACHE_KIB`, `PG_PROBE_BLOCK`, `PG_PROBE_SLICE`), 6 pairs against the
default.

**The threads: logical cores.** 6 workers (this CPU's physical cores) against 12: pass +20.87% [+2.62, +25.30] on all
owed, +22.64% [+18.29, +23.94] on four slices (proven losses), cycles −22 to −34%. The join keeps every logical core.

**The load's parts: the join's threads.** 12 parts against fewer, at 12 workers:

| Parts | All owed, pass          | 300 owed, pass                | 3,000 owed, pass              | Cycles, 300 owed |
|-------|-------------------------|-------------------------------|-------------------------------|------------------|
| 3     | −1.23% [−9.52, +11.50]  | +3.41% [+1.16, +6.55], a loss | +3.97% [+1.98, +6.00], a loss | 2,808 → 2,122 M  |
| 4     | −2.31% [−14.95, +8.98]  | −13.87% [−52.08, +2.38]       | +2.31% [+0.39, +6.25], a loss | 2,790 → 2,148 M  |
| 6     | −0.22% [−11.48, +22.14] | −6.30% [−41.78, +7.82]        | −4.87% [−19.37, +3.69]        | 2,806 → 2,306 M  |

Fewer than 6 loses time; 6 gains none anywhere, so the simplest rule stays (no number of its own). The parts past 6
cost cycles only (about 500 M on 300 owed), which the gate, on time, does not weigh.

**The store, permuted on the join's threads** (`Joiner::new_on`: each thread an equal run of the pictures, into its
own part of the store). Fitting the two paths' join times by owed count showed a fixed cost of 50 - 66 ms at every
thread count, outside the team's time: `Joiner::new`, permuting 751,216 hashes on one thread. Kept (6 pairs; the
one-worker 300 owed, whose code is unchanged, kept at its third run after two with one disturbed pair each):

| Workload        | Join, ms (A → B) | Join                                        | Pass                    |
|-----------------|------------------|---------------------------------------------|-------------------------|
| all owed, 12    | 674 → 652        | −4.81% [−8.07, +1.93]                       | −3.96% [−12.48, +0.74]  |
| 300 owed, 12    | 80 → 50          | −37.25% [−43.75, −30.00]; −45.12% run again | −10.15% [−19.76, +0.60] |
| 3,000 owed, 12  | 160 → 130        | −19.72% [−25.00, −6.87]                     | −9.88% [−14.74, +14.73] |
| four slices, 12 | 1,241 → 1,241    | (pass) −0.08% [−10.44, +2.86]               |                         |

The one-worker workloads are level, as their code is.

**The few-owed threshold: a line through the crossovers.** `few_sweep.ps1` (now `probe.py few-sweep`) times the join with each path forced at
owed counts around the crossover, alternately, 6 runs each (medians; the background CPU 9 - 36%, one point at 48%):

| Threads                                   |   1 |   2 |   4 |   6 |     8 |    12 |
|-------------------------------------------|----:|----:|----:|----:|------:|------:|
| Crossover (owed pictures, interpolated)   | 253 | 309 | 357 | 415 |   585 |   652 |
| The old rule (125 a thread)               | 125 | 250 | 500 | 750 | 1,000 | 1,500 |
| The least-squares line, 221 + 38 a thread | 259 | 297 | 373 | 449 |   525 |   677 |

The sorted path gains little past the physical cores (its join near 90 - 100 ms from 6 threads to 12), while the
few-owed path's keeps falling, so the crossover is no multiple of the threads: the old rule was 2.3x too high at 12
threads and half too low at 1. Near the line the two paths are within about 5%. `FEW_BASE` and `FEW_PER_THREAD`
replace `FEW_ENTRIES_PER_THREAD`. Kept, on the owed counts where the two rules choose differently (6 pairs):

| Workload                          | Join, ms (old → new) | Join                    | Pass                     |
|-----------------------------------|----------------------|-------------------------|--------------------------|
| 200 owed, 1 thread (sorted → few) | 296 → 242            | −16.53% [−25.08, −7.00] | −9.50% [−17.28, −0.66]   |
| 400 owed, 4 (few → sorted)        | 152 → 102            | −31.38% [−58.68, +0.91] | −20.43% [−36.72, +0.52]  |
| 600 owed, 6 (few → sorted)        | 123 → 97             | −21.28% [−37.32, −9.84] | −12.49% [−32.44, +11.82] |
| 1,000 owed, 12 (few → sorted)     | 118 → 98             | −18.30% [−30.56, −6.54] | −6.86% [−19.83, +4.67]   |

The usual workloads take the same path under both (300 owed: few at 12, sorted at 1; 3,000: sorted).

**The cache: 16 MB stays.** 2, 4 and 8 MB against 16 (6 pairs each, all owed at 1 and 12 workers, 300 owed at 12, four
slices): no real gain anywhere. At 2 MB the 12-worker load took 117 ms against 94 (each of its 12 parts' connections
gets a twelfth), and at 2 and 8 MB the four slices' write 55 - 62 ms more (it reads pages again for each slice).
Peak commit (MiB, 2 runs each; recorded, not a target):

| Cache        |      2 MB | 4 MB |      8 MB |     16 MB |
|--------------|----------:|-----:|----------:|----------:|
| 300 owed     |   59 - 60 |   61 |   61 - 62 |        63 |
| 187,804 owed | 156 - 157 |  159 | 163 - 165 | 172 - 174 |

**`WRITE`: 4,000.** Step 7's bound is the write lock held no longer than a 2,000-picture transaction did before it:
~3.6 ms ((291 + 44) ms over 94 transactions at 12 workers). A picture's statements and commit now take ~0.88 µs
((121 + 44) ms over 187,804), so ~4,050 fit. 4,000 against 2,000, 6 pairs: commit −62.22% [−67.39, −55.32] on all
owed at 1 worker, −57.36% [−67.39, −44.23] at 12, −33.97% [−50.00, −22.22] on four slices (real gains); the pass at
12 workers had no verdict at first and was −13.22% [−21.63, −6.21] run again (a real gain), the rest kept. The
transactions take ~3.0 ms each ((127 + 15) ms over 47). Fewer commits is part of it; where the WAL's one
auto-checkpoint falls is the rest, which depends on the library's size. 3,000 showed no gain (commit −11%, kept).

**`BLOCK`: 128 stays.** The team's starved time is ~5% of the join's thread time on all owed at 12 workers (411 - 440
ms of 12 x ~700), ~6% on four slices (622 - 1,019 of 12 x ~1,230). `Tuning::block` (`PG_PROBE_BLOCK`) sets a scan task's
query buckets at run time, and the brute-force tests now also cut the scan in blocks of 97 and of the whole stage.
Against 128, 6 pairs, join:

| Block | All owed, 1 worker     | All owed, 12                                          | Four slices, 12                                       |
|-------|------------------------|-------------------------------------------------------|-------------------------------------------------------|
| 32    | +1.43% [−0.28, +17.18] | −5.50% [−43.20, +15.83]; again +6.75% [−5.28, +20.03] | −6.31% [−20.03, +23.16]; again +0.82% [−15.29, +9.39] |
| 64    | +0.62% [−1.96, +7.66]  | +3.81% [−8.15, +25.79]                                | +0.01% [−24.56, +16.93]                               |
| 256   | −0.95% [−8.43, +3.47]  | −6.75% [−26.69, +10.09]; again +4.77% [−0.58, +10.78] | −6.72% [−28.90, +13.27]; again −2.28% [−7.76, +3.53]  |

No real gain anywhere, and the first runs' estimates turned over when run again: the starved time is the stages'
tails, not the block's size (a block is ~0.74 ms of a thread at 12 workers, from the trace in "What the round
left, measured"; this paragraph first said ~0.1 ms).

**`SLICE`: 200,000 stays, and what slicing can bound.** `tools/profiling/pairing/grow_catalog.py` grows a catalog with
copies of its pictures, each copy's hashes XOR one mask that is the same in every orientation (one bit per orbit of the
grid under the eight dihedral maps): a copy holds the library's pairs again, exactly, and none with another copy. On
500,000 pictures (187,808 and 312,192 copied) the pass made the predicted 11,608 pairs (5,277 x 2 + the partial copy's
1,054); on 1,000,000, 22,076. One slice against 200,000 on 500,000 (3 slices), 6 pairs: pass −25.94% [−28.30,
−22.41] at 12 workers (4,458 → 3,330 ms, cycles −32%), −34.50% [−35.98, −33.53] at 1 (25.9 → 16.9 s); 250,000 (2
slices) −12.05% [−17.99, −3.86]: each slice sorts the whole stored side again. Peak commit (MiB, 12 workers, every
picture owed through `set_owed.py`, one run each):

| Library   | One slice | 500,000 | 250,000 | 200,000 |      125,000 |
|-----------|----------:|--------:|--------:|--------:|-------------:|
| 187,808   |       173 |         |         |     173 | 120 (47,000) |
| 500,000   |       413 |     413 |     311 |     291 |          259 |
| 1,000,000 |       779 |     582 |     483 |     462 |          432 |

About 37 MiB fixed, 0.35 KB per picture of the library and 0.41 KB per owed picture of a slice (one worker against 12:
−8 MiB). So a slice bounds the query side only: the stored side, every picture in all its orientations, is in memory in
every slice, and the pass grows with the library whatever the slice (about 0.35 GB a million pictures; past
`MAX_PICTURES`, 268,435,455, the join refuses). A slice sized by memory was weighed and not built: bounding the pass
itself is `docs/plans/BOUNDED_MEMORY_PLAN.md`'s (Phase 5, an on-disk store of the stored side, so the pass holds one slice;
no memory budget), which replaces this join's store. Until then 200,000 is kept: this library is one slice, and a larger one pays 26 - 35% for a query side bounded
at ~80 MiB.

#### Both rounds against the pass before them, measured again

The first round's ratios were against the pass before its rebuild as timed then (10.63 s on one worker, 6.56 s on
12: 3 runs, before the keep rule set the power plan's maximum processor state to 99%, so with turbo). Every later
result is with turbo off, so "2.3x" set a turbo-off pass against a turbo-on baseline. The pass before the first round
(`cfece55`, its own `pairs_probe`, every picture owed by `pairs_again`, only the pass timed) against `fc7b1cf`, each on
a copy of the same library at its own schema version (12 and 15), 6 alternating pairs, turbo off:

| Workers | `cfece55`, ms            | `fc7b1cf`, ms         |   Speedup |
|--------:|--------------------------|-----------------------|----------:|
|       1 | 14,798 (14,695 - 15,081) | 4,686 (4,667 - 4,859) | **3.16x** |
|      12 | 8,600 (8,414 - 8,706)    | 920 (899 - 977)       | **9.34x** |

Medians, with the six runs' range. Both builds make the oracle's 5,277 pairs. Against the first round's targets: 12
workers 5x or better, met (9.3x); one worker 3.5x or better, not met (3.2x: 4.2 s or less would meet it, and the scan
is 3.6 s of the 4.7).

#### What the round left, measured (after step 10)

The items the round's record listed as not built (`PAIRING_SECOND_ROUND_PLAN.md`, "Status"). The traces and counts
come from a throwaway build of `f036825` with counters added, every picture owed; the kept change from 6 pairs under
the keep rule.

**Equal-work scan blocks (step 5, item 4) and the work prefix (step 2, item 5): not built.** A trace of every task of
the team, two runs at 12 workers: the threads were busy ~8,100 ms and waited 256 - 401 ms (3 - 5%), at three
boundaries:

| Where the threads waited                                 |  Run 1 | Run 2 |
|----------------------------------------------------------|-------:|------:|
| A stage's scan ending (its last blocks on other threads) |  82 ms | 84 ms |
| The second pass's last regions, before the scan          | 155 ms | 73 ms |
| The first pass's last blocks, before the second          |  28 ms | 27 ms |

A scan block takes 0.74 ms of a thread on average at 12 workers (6.09 s over 8,192), not the ~0.1 ms step 9 assumed.
Per block, the lesser of its two runs (the work, without most interference): median 625 µs, p99 985 µs, p999 1.3 ms;
one block heavy in both runs (stage 2, 4.6 ms). The two runs' block times are uncorrelated (0.02): what makes a block
slow in one run is the machine, not its buckets. The scan's end is what 12 threads finishing at random within a block
of that size cost, about 4 - 6 ms of thread time a stage. With the blocks' work as measured, 12 threads claiming them
in order over the 16 stages take 438.5 ms; blocks of equal work would take 435.6 ms, the work spread perfectly 432.2
ms. Equal-work blocks would save 2.9 ms a pass (about 0.4% of the join), below what 6 pairs resolve and likely less
than computing the prefix (17 bucket lookups per query bucket a stage), so neither was built. On one worker there is no
tail.

**The 16-lane x 16-bit kernel (step 3): not built, by the replay.** The scan's loop counts on the real hashes, one
worker (202.7 M setups, each a stored entry's suffix of a query bucket; the suffixes 11.8 entries on average):

|                   | 8 lanes of 32 bits (built) | 16 lanes of 16 bits |
|-------------------|---------------------------:|--------------------:|
| Iterations        |                    384.9 M |             247.7 M |
| Lane slots tested |          3.08 G (77% used) |   3.96 G (60% used) |

A lane's head bits cost the same either way (one load, xor and nibble count per 256 bits), so 16 lanes test 29% more
of them on these short suffixes; counting uops per iteration, 16 lanes lose at 3 and 2 head words (stages 0 - 11) and
gain about 7% only at 1 (stages 12 - 15). Of the setups, 14.6% (29.6 M) meet a query bucket of 9 - 16 entries, which
a 16-lane kernel would test in one straight-line step: too few to repay the rest. The plan chose the width by this
replay and built only the chosen one: 8 lanes, as they are.

**The first pass's scatter in fewer streams (step 2, item 6): kept.** Timed apart on one worker (all owed, 36.1 M
records), the first pass was 270 ms reading the entries and 185 - 194 ms scattering them by the chunk's high byte. The
scatter wrote heads, codes and keys to three arrays at 256 places each, 768 lines open against the L1's 512. Two
layouts, 4 runs each (ms):

| Layout                                                   |   Scatter | Second pass: count |     Place |      Sort |
|----------------------------------------------------------|----------:|-------------------:|----------:|----------:|
| heads, codes, keys apart (before)                        | 184 - 194 |            56 - 60 | 206 - 217 | 722 - 756 |
| one record (head, code, key)                             | 146 - 159 |            88 - 95 | 186 - 197 | 686 - 738 |
| one record (head, code), the key's low byte apart (kept) | 141 - 145 |            56 - 57 | 201 - 207 | 666 - 691 |

One record cut the scatter, but the second pass then counted a region's entries by reading whole records; the key's
low byte alone (what the second pass places by) in an array of its own keeps the count's dense read. The plan's
software buffers, a line per high byte, would add nothing here: the block is in L2 by its size, and 512 open lines
already fit the L1. Kept (6 pairs against `669716b`; four slices, no verdict at first, kept when run again):

| Workload           | Sort, ms (A → B) | Sort                    | Join (pass on four slices) |
|--------------------|------------------|-------------------------|----------------------------|
| all owed, 1 worker | 737 → 681        | −7.10% [−13.13, −0.28]  | −1.35% [−5.32, +5.89]      |
| all owed, 12       | 1,944 → 1,808    | −6.81% [−12.18, −4.35]  | −2.02% [−22.56, +7.04]     |
| 300 owed, 1        | 218 → 205        | −6.59% [−26.47, +5.14]  | −5.53% [−25.21, +9.54]     |
| 3,000 owed, 1      | 228 → 208        | −10.33% [−16.26, −6.31] | −5.02% [−14.64, −0.70]     |
| 3,000 owed, 12     | 650 → 606        | −7.42% [−16.78, −3.81]  | −14.29% [−26.42, +3.20]    |
| four slices, 12    | 3,796 → 3,502    | −9.00% [−12.88, −1.90]  | −2.91% [−7.51, +8.73]      |

Sort times at 12 workers are the team's thread time. The oracle's pairs are identical on all seven paths.

---

## Reading the run file

Every run writes its log, always on, with nothing to enable beforehand: `<home>/logs/<start>-<pid>.log`, with a
`<run>.live` sidecar that holds a lock while the run lives. The app writes one file per window session, and `pg-driver`
one per command that opens a home. The lines are JSON records (their fields and levels are in
[LOGGING.md](LOGGING.md)). `PG_LOG`, or `pg-driver --log-filter`, raises the detail the file keeps; the floor is always
written.

- `pg-driver log summary <file>`: the table of a run, one row per span name: the count, the total and self seconds, the
  share of the top-level time, and the items and bytes per second, then the tallies and the flows. It replaces the old
  `pg-driver perf` table. It reads the file as a stream, so a run that died, or one of many gigabytes, is summarised.
- `pg-driver log open <file>`: the run's verdict (running and progressing, stalled, busy-quiet, idle, live but silent,
  ended cleanly, or died), with its last snapshot and the spans it had open.
- `pg-driver log tail <file>`: the last records, one JSON object per line.
- `pg-driver log steps <file>`, `log units <file>`, `log trace <file> [--unit kind:id]` and `pg-driver sample --pid <pid>`:
  the open steps and step times, the slow units, one file's trace, and a live process's stacks
  ([LOGGING.md](LOGGING.md), "Reading a run file").

A span's `end` record has `msg` (the span's name: `cmd.driver.run`, `round`, `pass.scan`, `phase.scan`, `scan.walk`, `pending.import`, `pass.rebind`, `rebind.tier1`, `mark_missing.write`, ...), `sid` and `parent_sid`, `dur_ms` (wall, from creation to close), `thread_ms` (the wall of every thread's entries, summed), `active_ms` (the same less the time those threads were idle, paused or parked), `self_ms` (the active time less the active time of the spans entered inside it on the same thread: the work the span did itself, without an adopted worker's waits), `cpu_ms` (the threads' CPU over their entries, where the platform reads it), `items`, `bytes`, `failed`, `paused_ms` where it applies, the tallies split into `own` and `rolled`, the `flows`, and `fields`. The pass's stage times are not a span: one `pipeline.report` event per pass carries them in `fields`. A tally (`scan.write_batch`, `catalog.tx.gate`, `catalog.tx.busy`, `catalog.tx.hold`, `catalog.tx.commit`, `sql:<statement>`, ...) is thread time: the sum over the threads that ran the step, so it can exceed the wall time of the step it is on. Names follow one rule: a pass's own span is `pass.<name>`, and a step
inside it is `<name>.<step>`, with the same `<name>` (`pass.rebind` and `rebind.tier1`; `pass.pairing` and
`pairing.has_owed`). The rule is stated where the span macro is, `pg_span::pg_span!` (`crates/span/src/lib.rs`).

`log summary` gives the steps by name for the run: count, total and self seconds, share of the top-level time, items and
items per second, bytes per second. The scan's post-walk time (its phase less its walk loop) is read from the same table.
The pipelines' verdicts are in the `pipeline.report` events, not in the table: each carries the busy and waiting shares
of its readers, workers, sink and writer, and `verdict`, the busiest of those stages (`readers`, `workers`, `sink`,
`writer`, or `none`). A pass the user paused has `paused_ms` on its span; a wait for the write lock is in
`catalog.tx.gate` (the process's own gate) and `catalog.tx.busy` (SQLite's busy wait).

Every pass writes its span, including one with nothing pending (zero items). A run file is not rotated: it grows with
what the run does, and [LOGGING.md](LOGGING.md) states the retention of the files that are left behind. The pass spans
are the places to start: their `dur_ms` less the `phase.*` inside them is the work outside the progress phase, which the
status line doesn't show.

## Where the other results are

- [START_PROFILE.md](START_PROFILE.md): where the start goes, thread by thread, and the startup before and after the
  thumbnail cache changes.
- [HEAP_PROFILE.md](HEAP_PROFILE.md): heap totals of a scan, an import and the borders and thumbnail passes.
- [JPEG_DECODERS.md](JPEG_DECODERS.md) and [JPEG_ENCODERS.md](JPEG_ENCODERS.md): the JPEG measurements.
- [THUMBNAILS.md](THUMBNAILS.md): the thumbnail resize, encode and priority measurements.
- [PROFILING_PLAN.md](../plans/PROFILING_PLAN.md): what is still to measure, and the leads not acted on.
