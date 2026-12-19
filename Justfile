# The project's commands (https://just.systems): `just` lists them.
#
# This machine's values come from `.env` (copy `.env.example`), which `dotenv-load` puts in every recipe's environment.
# A variable already set in the real environment wins over `.env`.

set dotenv-load := true

# On Windows the recipes run under cmd, which every Windows has. just's default there is `sh`, which Git for Windows has
# but does not put on PATH, so a recipe run from PowerShell or cmd could not start. Under cmd, `#` starts no comment and
# single quotes quote nothing: a recipe line takes neither (comments go above it, arguments in double quotes).
set windows-shell := ["cmd.exe", "/d", "/c"]

# The pinned third-party build `just setup` fetches: BtbN's GPL shared build of FFmpeg 9.1 (the release's asset, and its
# SHA-256 as GitHub's digest). CI runs `just setup` too, so these are the only place the pin is written. BtbN keeps only
# the last build of each month, for two years, so the pin is a month-end build (`just lint` checks it: tools/check_ffmpeg_pin.py),
# and it is the commit tools/build_static_ffmpeg.py builds from.
ffmpeg_url := "https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-11-30-12-45/ffmpeg-n9.1-7-gb19b76de55-win64-gpl-shared-9.1.zip"
ffmpeg_sha256 := "65b78c3dd8e2885e1ac98f8ff39ae04fde4d88e9373fe30f24b87a4644ff3df4"

# rustup's installer for x86_64 Linux, from static.rust-lang.org, checked against this SHA-256 (the published .sha256 of the
# same file) before it runs. The container (docker/Dockerfile) and CI's setup (tools/profiling/ci_setup.py) both use it.
rustup_init_sha256 := "dd881cd289f588cae10e098b675fe77e2dc66cba7246a2ef2381f33a0f363c13"

# The Python every recipe runs under: the repository's uv environment (pyproject.toml, uv.lock), synced with its default
# groups before each run. `uv run --group eval python ...` runs with the GPU groups too. There is no other: uv picks the
# pinned Python (.python-version) and the locked packages, so every recipe runs as CI and the container do.
py := "uv run python"

# Qt's kit folder (PG_QT_DIR, Qt 6.12.1 msvc2022_64). Its bin goes on PATH for every recipe: cxx-qt-build finds qmake there,
# and the tests of the desktop crate need Qt's DLLs. Recipes that link Qt depend on `_qt`, which fails when it is unset.
qt := env('PG_QT_DIR', '')
path_sep := if os() == "windows" { ";" } else { ":" }
export PATH := if qt == '' { env('PATH') } else { qt + '/bin' + path_sep + env('PATH') }

[private]
default:
    @just --list

# The pinned FFmpeg (the two values above) is downloaded once, checked against its SHA-256, and unpacked to .deps/ffmpeg.
# A build there at another pin (its .pin file) is replaced when the pin changes.

# Fetch the pinned FFmpeg into .deps/ffmpeg (tools/setup_ffmpeg.py), unless that pin is already there. Windows only.
[windows]
setup:
    {{ py }} tools/setup_ffmpeg.py --url {{ ffmpeg_url }} --sha256 {{ ffmpeg_sha256 }} --destination .deps/ffmpeg

# Off Windows there is nothing to fetch: FFmpeg's development packages come from the system (pkg-config, crates/video/build.rs).
[unix]
setup:
    @echo "Nothing to fetch on this OS: FFmpeg comes from the system's development packages."

# The Python tools' own tests (tools/test_*.py, stdlib unittest).
test-tools:
    {{ py }} -m unittest discover -s tools -p "test_*.py"

# Says which of this machine's prerequisites are missing and how to fix each one (tools/doctor.py). Builds nothing.
doctor:
    {{ py }} tools/doctor.py

# Build the app: `release` (default) or `debug` (reads the QML from each desktop crate's qml folder and reloads it on change).
build profile="release": _qt
    cargo build --locked {{ if profile == "release" { "--release" } else { "" } }}

# Type-check every target of the workspace (G-check in docs/plans/CONSISTENCY_PROGRAM_PLAN.md) against the lockfile.
check: _qt
    cargo check --workspace --all-targets --locked

# Build, then put the Qt DLLs and QML modules next to gallery.exe (needed once per profile, and after Qt updates).
# qoffscreen is included on purpose: the test hooks run the window offscreen (QT_QPA_PLATFORM=offscreen), and windeployqt
# otherwise deploys only qwindows.
# Not Qt's FFmpeg: the build already put ours there. `just deploy release pdb` also puts
# Qt's PDBs there (Qt's "Debug Information Files", when installed): Pin reads a DLL's PDB only from beside it, for
# the instruction profiles (tools/profiling/callgraph).
deploy profile="release" pdb="": (build profile)
    {{ qt }}/bin/windeployqt.exe --release {{ if pdb == "pdb" { "--pdb" } else { "" } }} --qmldir crates/desktop/qml --qmldir crates/desktop-shared/qml --qmldir crates/desktop-gallery/qml --qmldir crates/desktop-search/qml --qmldir crates/desktop-library/qml --no-translations --no-ffmpeg --include-plugins qoffscreen target/{{ profile }}/gallery.exe

# Run the release build: the app. (The command line is gone; `cargo run -p pg-driver -- status --home <folder>` is the driver.)
run *args: _qt
    cargo run --locked --release -- {{ args }}

# Run the debug build, whose window reloads when a QML file changes.
dev *args: _qt
    cargo run --locked -- {{ args }}

# The unit and integration tests. Qt's bin is on PATH (above): pg-desktop's tests link Qt and need its DLLs. FFmpeg isn't
# on PATH: pg-video loads its DLLs by full path (crates/video/src/ffi/load.rs), so no PATH order decides which copy runs.
test *args: _qt
    cargo test --workspace --locked --features pg-driver/fault {{ args }}

# The Qt thread test (crates/desktop/tests/qt_thread.rs). It needs the feature qt-thread-test (the test seam in
# crates/desktop/cpp), so `just test` skips it without a message. Qt's bin is on PATH, as in `just test`.
# CI runs it in the Windows job.
test-qt: _qt
    cargo test -p pg-desktop --locked --features qt-thread-test --test qt_thread

# The eval tools' Python tests (stdlib unittest). The viewer imports Pillow. CI runs it in the Windows job.
test-eval:
    {{ py }} -m unittest discover -s eval -p "test_*.py"

# Format the Rust, the Python and the QML code. ruff check --fix applies the lint's auto-fixes (import order) before ruff format.
fmt:
    cargo fmt --all
    ruff check --fix .
    ruff format .
    {{ py }} tools/format_qml.py

# The lint tools' versions. ruff is pinned in the lint group of pyproject.toml (uv.lock), markdownlint in tools/lint (its lockfile);
# cargo-deny, cargo-machete and cargo-modules are pinned here; the pins step hands them to CI's install step (TAIKI_TOOLS).
cargo_deny_version := "0.22.3"
cargo_machete_version := "0.10.1"

# The pins of the Linux container (docker/Dockerfile) and of CI, each written once, here. Python reads these lines from the
# text (tools/pgtools.py just_value: one literal `NAME := "value"` line each), because CI reads them before `just` is
# installed. CI's Linux job runs natively on its runner, not in the container: its `just` is the one its install step takes
# (just_version), the same release the container installs.
# qt_version is the Qt kit for the Linux container and for CI's Windows job (PG_QT_DIR is derived from it).
just_version := "1.59.0"
# uv, which runs every recipe's Python (pyproject.toml, uv.lock) and installs the lint group. CI and the image install this release.
uv_version := "0.13.13"
# Node, for markdownlint (tools/lint) and the npm steps of CI and the image: the current LTS. The image installs this release
# from nodejs.org, checked by SHA-256 (the linux-x64 tarball's line in SHASUMS256.txt for this version).
node_version := "26.13.1"
node_linux_x64_sha256 := "5c063e46bab0fbc1c17cc445d7ff129cbdcd0471be6ed83b6ab864f8143bc864"
cargo_fuzz_version := "0.13.2"
# sccache, the container's compiler cache (RUSTC_WRAPPER in docker/Dockerfile; its cache is the pg-sccache volume).
sccache_version := "0.20.1"
# Python for CI's jobs (setup-python, which runs before the pins step, so ci.yml holds the literal; the tools test asserts it
# is this value). The local tools' Python is the same patch (tools/pgtools.py needs 3.13 or later).
python_version := "3.13.17"
# ExifTool for the container and CI's two jobs (tools/install_exiftool.py), as ExifTool reports it. Pinned, so a new release
# does not change the metadata tests unasked; it is the reference the ExifTool rewrite's design cites
# (docs/plans/EXIFTOOL_RUST_REWRITE_DESIGN.md).
# Each archive is checked by SHA-256 (the value exiftool.org's checksums.txt lists) before anything is unpacked. The
# archives are SourceForge's copies: exiftool.org keeps only the newest release. Chocolatey is not used: it has approved no
# ExifTool package after 13.59 (13.60 to 13.64 are still in moderation).
exiftool_version := "13.64"
# Linux (the container and CI's Linux job): the source archive.
exiftool_source_url := "https://sourceforge.net/projects/exiftool/files/Image-ExifTool-13.64.tar.gz/download"
exiftool_source_sha256 := "dcb9f6be1f6705ee826a92d1522e3fec1d0b3749cdc061b03c46873d5fe204fc"
# Windows (CI's Windows job): the Windows package, with its bundled perl.
exiftool_windows_url := "https://sourceforge.net/projects/exiftool/files/exiftool-13.64_64.zip/download"
exiftool_windows_sha256 := "72c29c44d1e860eebcaefa71692d979af9858fe9a6d7d791a5e7f1dac77804af"
qt_version := "6.12.1"
# clang-cl 22 for parajpeg's C++ in CI's Windows job: the runner's Visual Studio STL refuses Clang older than 22, so LLVM 22 is
# installed beside the runner's LLVM 20. The release's installer, checked against its SHA-256 (the release's own checksum).
llvm_version := "22.1.8"
llvm_sha256 := "16e5709785fef73c854646241c4a92c5cd574318d1b33c63330dd7721903e55c"
# The aqtinstall commit that installs Qt for Linux, as CI's jurplel/install-qt-action pins it for the Windows job.
aqtinstall_commit := "076e1659807d0b362a3ed684d54c2e9c775eb9c7"

# ruff goes in `.venv` (uv sync, the lint group) and markdownlint in `tools/lint/node_modules` (both git-ignored), so other projects on this machine
# keep their own versions. Run it once, and again after a pin changes.

# Installs ruff and markdownlint at their pinned versions, inside the repository (tools/check_lint_tools.py --install).
lint-tools-setup:
    {{ py }} tools/check_lint_tools.py --install

# Fails with the fix when PG_QT_DIR is missing or has no qmake (tools/check_qt.py).
[private]
_qt:
    {{ py }} tools/check_qt.py

# Fails when a lint tool is not the version CI uses, in the repository (`just lint-tools-setup`) or on PATH. That is every
# tool the lint and the module check run: ruff and markdownlint from the lockfiles, and the four pinned here (just itself
# included, so a `just` other than CI's is caught the first time a recipe runs).
[private]
_lint-tools:
    {{ py }} tools/check_lint_tools.py --cargo-deny {{ cargo_deny_version }} --cargo-machete {{ cargo_machete_version }} --just {{ just_version }} --cargo-modules {{ cargo_modules_version }} --uv {{ uv_version }}

# Every check: formatting, clippy, the crate boundaries (tools/boundaries.py: the crate layers, acyclic dev
# edges, re-exports, platform code, the units of sizes), the Python, the Markdown and the QML (tools/lint.py, every OS). cargo-machete reads
# only our crates: vendor/ keeps the upstream's lints.
lint: _qt _lint-tools && lint-qml
    {{ py }} tools/lint.py

# The dependencies' advisories, bans and sources (cargo-deny). Licences are not checked (no allow-list until the legal
# review). Not in `lint`: it fetches the advisory database from GitHub, so a network failure is not a lint failure. CI runs
# it as its own step, which retries the fetch.
# The workspaces outside the root have their own lockfiles, so each is checked with its own policy: the root's deny.toml,
# narrowed to what that workspace's graph reaches (fuzz/deny.toml, eval/<harness>/deny.toml). The comment is here, not in
# the recipe, because cmd (the Windows shell) would run a `#` line as a command.
deny: _lint-tools
    cargo deny check advisories bans sources
    cargo deny --config fuzz/deny.toml --manifest-path fuzz/Cargo.toml check advisories bans sources
    cargo deny --config eval/jpeg-decoders/deny.toml --manifest-path eval/jpeg-decoders/Cargo.toml check advisories bans sources
    cargo deny --config eval/png-decoders/deny.toml --manifest-path eval/png-decoders/Cargo.toml check advisories bans sources

# The module-cycle check: the compiler's module graph of each library crate on this
# machine's target (tools/modgraph/compiler_graph.py), and the text scan (tools/modgraph/module_graph.py), which sees the
# cxx-qt bridge modules the compiler does not. cargo-modules is a tool, not a dependency: its version is pinned here, and
# CI reads it from here too (tools/ci/github_files.py, TAIKI_TOOLS), as the container does (tools/linux.py build args), so
# a bump is this one line. A missing or different one is installed at the pin. A cycle group that is not on the allowlist (tools/modgraph-allow.txt) fails the check, and
# the allowlist is empty: any module cycle fails. CI runs it on both targets.
cargo_modules_version := "0.28.0"

# The module-cycle check (above). Its install of cargo-modules does nothing when the pinned version is installed.
modgraph: _qt
    cargo install --locked cargo-modules --version {{ cargo_modules_version }}
    {{ py }} tools/modgraph/module_graph.py
    {{ py }} tools/modgraph/compiler_graph.py

# The survey a modularity review starts from: every public item and where it is
# used (tools/modgraph/api_surface.py, which needs cargo-modules; the JSON goes to target/modgraph), every internal
# dependency edge and what goes through it (edges.py), and the duplicate code (dupes.py). Reports, not gates: they match by name.
modgraph-report: _qt
    {{ py }} tools/modgraph/api_surface.py
    {{ py }} tools/modgraph/edges.py
    {{ py }} tools/modgraph/dupes.py

# Screenshot comparison: the test-hook matrix on one fixture, the working tree against a recorded reference, pixel by
# pixel (tools/compare_shots.py). `just shots --record <commit>` builds that commit and records its screenshots under
# tools/shots/reference (once); `just shots` then builds only the working tree. `--expect a,b` declares scenarios
# that are expected to differ; `--self` runs the working tree against itself; `--only a,b` runs some scenarios.
shots *args: _qt
    {{ py }} tools/compare_shots.py {{ args }}

# The GPU environments of the eval scripts, each synced from uv.lock into the folder its scripts read (eval/README.md,
# eval/accel.py, eval/jpeg-decoders). Windows only, as the GPU stack is. PG_ROOT comes from .env; PG_JPEG_EVAL defaults to
# PG_ROOT\tools\jpeg-eval (eval/jpeg-decoders/win_env.py).
pg_root := env('PG_ROOT', '')
jpeg_eval := env('PG_JPEG_EVAL', pg_root / 'tools' / 'jpeg-eval')

[windows]
eval-env:
    set "UV_PROJECT_ENVIRONMENT={{ pg_root }}/venv-eval" && uv sync --frozen --only-group eval

[windows]
quant-env:
    set "UV_PROJECT_ENVIRONMENT={{ pg_root }}/venv-quant" && uv sync --frozen --only-group quant

[windows]
jpeg-env:
    set "UV_PROJECT_ENVIRONMENT={{ jpeg_eval }}/venv" && uv sync --frozen --only-group jpeg-decoders

# The QML tests: Qt Quick Test on the QML that stays in QML (crates/desktop/tests/qml), offscreen, against the
# components staged as the pg.gallery module (tools/qmltest.py). The stubs stand in for the Rust types, so the tests
# check the QML and nothing Rust.
qmltest: _qt
    {{ py }} tools/qmltest.py

# The Linux checks, the callgrind benches and the fuzzer run in the pg-dev container (docker/, tools/linux.py). It is the
# only Linux environment this repository uses. Needs Docker Desktop running; `just linux-build` builds the image.

# The Linux job of CI, step by step, on the working tree (docker/check.py). `check-linux-head` checks the committed HEAD.
check-linux *args:
    {{ py }} tools/linux.py check {{ args }}

check-linux-head *args:
    {{ py }} tools/linux.py check --head {{ args }}

# Builds the image (docker/Dockerfile) at the pins above. The other recipes build it when it is missing.
linux-build *args:
    {{ py }} tools/linux.py build {{ args }}

# The instruction-count gate: the callgrind benches in the container, compared with docs/perf/baseline.json at
# ±1% (tools/perf_check.py). After a change that should move the counts: `just perf --update`. The bench data is the
# folder PG_BENCH_DATA_SOURCE names in .env, mounted read-only into the container.
perf *args:
    {{ py }} tools/linux.py perf {{ args }}

# Each fuzz target for a short time, in the container (fuzz/, tools/fuzz_smoke.py): the fuzz smoke test.
# `just fuzz-smoke 300` runs five minutes per target.
fuzz-smoke *args:
    {{ py }} tools/linux.py fuzz {{ args }}

# The callgrind benches without the gate: gungraun's options (`just linux-bench --save-baseline=before`). Saves no archive
# for a filtered run.
linux-bench *args:
    {{ py }} tools/linux.py bench {{ args }}

# An eval script's Linux part, in the container's eval image: the JPEG comparisons
# (`just linux-eval eval/jpeg-decoders/linux_build.py`, then `linux.py`, `harness_linux.py`, `restart.py`, `encoders.py`
# with their steps). Its sources, builds and inputs stay in the pg-eval volume; JPEG_SRC_DIR and PG_JPEG_ENC_DIR (.env)
# are mounted when set. The ANN bake-off's CPU worker runs the same way, through `tools/linux.py ann-worker`.
linux-eval *args:
    {{ py }} tools/linux.py eval {{ args }}

# A headless Linux `pg-driver` (release, the developer's driver: no Qt) of the working tree, built in the container and copied
# into OUT: a Linux binary to run on any Linux host, WSL included (it needs no build tools there).
linux-driver out:
    {{ py }} tools/linux.py driver {{ out }}

# A shell in the container, on the working tree.
linux-shell:
    {{ py }} tools/linux.py shell

# qmllint and the QML compiler on the QML, failing on any warning (tools/lint_qml.py, every OS; build first).
lint-qml: _qt
    {{ py }} tools/lint_qml.py
