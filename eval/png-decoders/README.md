# PNG decoder comparison

The speed, heap traffic and output of the PNG decoders on the library's PNGs, on generated and real 16-bit inputs,
for [docs/reference/PNG_DECODERS.md](../../docs/reference/PNG_DECODERS.md). It runs natively on Windows; nothing here needs WSL.

- `src/`: the Rust harness. Its decoders are the app's `png` fork (the pin in the root `Cargo.toml`), the same crate
  from crates.io (`png` 0.18), and zune-png 0.5. It has a counting global allocator for the `allocs` command, and
  `inflate` and `inflate-stream`, which time fdeflate (the fork's inflater) on a file's IDAT stream alone: `inflate` in
  one call, `inflate-stream` in input pieces of the chunk size into the window, which is rolled back to its history
  when a piece would not fit. The sizes (`IN_CHUNK`, `WINDOW`, `HISTORY` in `main.rs`) are written into each stream's
  manifest, so the C inflaters use the same ones.
  `PNG_INFLATE_NO_CHECKSUM=1` times the inflate without the zlib checksum, as the app's fork runs it (the C harness's
  zlib then reads raw deflate). Set it for all three inflate commands, or the figures are not comparable with the app.
  `compare-dumps DIR` compares every decoder's dump in DIR with the app's: the one comparator of the dumps.
- `harness/`: the C++ harness (MSVC, CMake + Ninja): libpng 1.6.59, libspng 0.7.4, Wuffs d28ecd4, all with zlib 1.4
  (static). `win_build.py` clones and builds them at their pinned commits under `$PG_ROOT\eval\png-decoders`. Its
  commands are `time`, `allocs`, `profile`, `inflate` (zlib, one call), `inflate-stream` (zlib, streamed as the Rust
  one is), `inflate-wuffs` (Wuffs' zlib decoder, streamed and in one call) and `dump` (each decoder's output, for
  `compare-dumps`). The inflate commands read the Rust dump's `NAME.zlib` and `NAME.stream.txt` from a folder; they do
  not parse PNGs.
- `pillow_bench.py`: Pillow's PNG reader (its own `zip` decoder over zlib-ng, not libpng), as a second opinion. It
  times the decode and dumps its output for `compare-dumps`. It does not dump 16-bit files, which Pillow reads at 8
  bits. Run it with the Python that has Pillow and numpy (`$PG_ROOT\venv-eval`, see [eval/README.md](../README.md)).
- `make_inputs.py`: writes the seven generated inputs (16-bit, Adam7, grayscale, APNG) under
  `$PG_ROOT\eval\png-decoders\inputs`, and with `--verify-dump DIR` checks the app's 16-bit output against its source.
- `make_variants.py`: the tRNS variants (including 16-bit grey and the real photograph's key), the filter-0 variants and
  the text-free copies of the library files, under `inputs-variants` and `inputs-notext`. The 16-bit photograph's colour-key variant takes its key from the app's dump
  of that photo, so run `dump` on `inputs-real16` (into `ref`) first.
- `make_real16.py`: four real 16-bit photographs from the imagecompression.info 16-bit RGB set, read from its zip
  (`--zip PATH`, the archive downloaded from <https://imagecompression.info/test_images/rgb16bit.zip>), under
  `inputs-real16`. Their terms are in the archive's readme.txt; they allow redistribution with attribution.

## To rerun

From PowerShell, with `$env:PG_ROOT` set (PowerShell doesn't read `.env`):

    # the Rust harness, in eval\png-decoders
    cargo build --release
    .\target\release\png-decoders.exe compare FILE...
    .\target\release\png-decoders.exe time --secs 2 FILE...
    .\target\release\png-decoders.exe allocs FILE...
    .\target\release\png-decoders.exe inflate --secs 2 FILE...
    .\target\release\png-decoders.exe inflate-stream --secs 5 FILE...
    .\target\release\png-decoders.exe dump DIR FILE...
    .\target\release\png-decoders.exe compare-dumps DIR

    # the C harness (its inflate commands read DIR, written by the Rust `dump`)
    python eval\png-decoders\win_build.py
    $env:PG_ROOT\eval\png-decoders\build\harness\png-c-harness.exe time --secs 2 FILE...
    $env:PG_ROOT\eval\png-decoders\build\harness\png-c-harness.exe allocs FILE...
    $env:PG_ROOT\eval\png-decoders\build\harness\png-c-harness.exe inflate --secs 2 DIR NAME...
    $env:PG_ROOT\eval\png-decoders\build\harness\png-c-harness.exe inflate-stream --secs 5 DIR NAME...
    $env:PG_ROOT\eval\png-decoders\build\harness\png-c-harness.exe dump DIR FILE...

    # Pillow
    & "$env:PG_ROOT\venv-eval\Scripts\python.exe" pillow_bench.py --dir DIR --secs 2 FILE...

    # inputs
    python eval\png-decoders\make_inputs.py
    python eval\png-decoders\make_inputs.py --verify-dump DIR
    python eval\png-decoders\make_variants.py
    python eval\png-decoders\make_real16.py --zip PATH\rgb16bit.zip

The Rust `dump` writes the app's output for each file: DIR/NAME.raw (the samples), DIR/NAME.txt, and DIR/NAME.zlib with
DIR/NAME.stream.txt (the IDAT stream and its manifest). Every `.txt` is one `status=` line: `status=ok width= height=
channels= bytes_per_sample=`, or `status=failed why=` / `status=unsupported why=`. The C `dump` and pillow_bench.py write
each decoder's output the same way, as DIR/NAME.DECODER.raw and DIR/NAME.DECODER.txt. `compare-dumps DIR` checks them
all against the app's; names have no dots, which is how the file names are told apart. The text-free library copies
use the same reference as the originals, from the same file stems. The inputs are library files and generated files, so
they are read where they are and never copied into the repo.

Timings should be taken on a quiet machine. The harnesses run the decoders back to back on each file, so a file's
ratios hold up under load better than its absolute times do. Absolute times still moved 20–40% between runs in the
study, so compare ratios within one run, and use a budget of at least 5 s for the inflate-stream numbers (a 2 s run
gave the real photographs' fdeflate times 21–33% high).

## Profiling

Intel VTune 2024.3 is installed (oneAPI), and its user-mode sampling needs no admin rights. Two builds have symbols:

- the C harness, as RelWithDebInfo (`/O2` plus a PDB), in `build\harness-prof`. Configure it with the same
  `-DLIBPNG_INCLUDE` … `-DWUFFS_SRC` paths as `build\harness`, `-DCMAKE_BUILD_TYPE=RelWithDebInfo`, then build the
  `png-c-harness` target. Timings still come from the Release build.
- the Rust harness, `target\release\png-decoders.exe`, which writes `png_decoders.pdb` next to it.

    & "C:\Program Files (x86)\Intel\oneAPI\vtune\2024.3\bin64\amplxe-cl.exe" -collect hotspots `
  -result-dir "$env:PG_ROOT\eval\png-decoders\profiles\NAME" -- <exe> time --secs 5 FILE
    & "C:\Program Files (x86)\Intel\oneAPI\vtune\2024.3\bin64\amplxe-cl.exe" -report hotspots `
        -result-dir "$env:PG_ROOT\eval\png-decoders\profiles\NAME" -format=csv -report-knob show-issues=false

The C harness has the same `profile` command, for one decoder: `png-c-harness profile --decoder libpng|libspng|wuffs
--secs 10 FILE`. Its libraries need debug info to name their static functions: zlib, libpng and libspng built as
RelWithDebInfo into `deps-prof` (the same configure options as `win_build.py`, with the install prefix changed), and the
harness-prof build linked against them (`-DLIBPNG_LIB`, `-DSPNG_LIB`, `-DZLIB_LIB` pointing into `deps-prof`).

Wuffs compiles its SIMD unfilter only with `/arch:AVX2`. The harness passes that flag to `dec_wuffs.cpp` alone (its
CMakeLists), so the timing build and the profiling build both run Wuffs' SIMD unfilter. The earlier timing build had no
such flag and ran the scalar one; the `build\harness-scalar` copy of it is kept for comparison, and `build\harness-avx2`
(the whole harness built with `/arch:AVX2`) is no longer needed for Wuffs.

The reports name the functions and, for the Rust and Wuffs code, their source files. Some static functions in the
libraries stay unnamed (`func@0x…`), because their libraries were built without PDBs. Profiles go under `$PG_ROOT`,
not into the repo.
