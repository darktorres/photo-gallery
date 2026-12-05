# cxx-qt rebuild cost: approved plan

> Record: content as of commit `737b2c49`, 2026-12-04.

Status: investigation complete. All four options are approved. No repo source has changed yet. Pushing to the fork, the rev bump, and commits still need an explicit go-ahead (section 6). Open investigation items are in section 7.

## 1. Problem

A small change in the codebase reruns the whole cxx-qt step of the desktop build, about 52 to 56 s, most of it in serial tool runs. The goal is to make a change rerun only the work it affects.

## 2. Findings

### 2.1 Why the desktop build script reruns

The cxx-qt step is the `build.rs` of `pg-desktop` (`crates/desktop/build.rs`). It calls `cxx-qt-build`, the darktorres fork at rev `d680d8e70451063dade1d1172550893435733d7a` (option 4 on top of `dea85563130476d4cba64e3a48d8d6f7211ff29b`), patched in the root `Cargo.toml` (`[patch.crates-io]`).

The build script reruns when:

1. **A registered input changes.** The 31 bridges under `crates/desktop/src/bridges/`, the C++ files, the QML (45 `.qml` files in `crates/desktop/qml`, one `pg.gallery` module), the resources, and the env vars `PG_QT_STATIC`, `PG_QT_DIR`, `PG_FFMPEG_STATIC`.
2. **A build-dependency changes.** `pg-desktop` has `pg-platform` in `[build-dependencies]` (`crates/desktop/Cargo.toml:50`), so a change to `pg-platform` or to `pg-model` (a dependency of `pg-platform`) reruns it. Normal dependencies do not rerun build scripts.
3. **A new cargo unit configuration.** A different command, profile, or feature set gets its own full cxx-qt build. Measured: a fresh config recompiled 33 crates in 8m 17s; the unchanged second run took 1.07 s.

The build directory uses the new layout (`target/debug/build/<pkg>/<hash>/{out,run,fingerprint}`). The layout has been on by default since cargo 1.100 (`build.build-dir-new-layout` is stabilized; cargo `src/workspace/features.rs`). That is from reading the cargo source, not from running it.

### 2.2 Why the whole module is rebuilt

`cxx-qt-build` `build()` (`crates/cxx-qt-build/src/lib.rs:1268`) has no per-bridge granularity:

- `dir::clean` deletes the export directory on every run (`:1269`).
- Every bridge's C++ is regenerated (`generate_cxxqt_cpp_files`, `:269`).
- moc runs on every bridge (`moc_cpp_files`, `:781`), one after another.
- qmlcachegen runs on every QML file and rcc on every resource, one after another in `build_qml_modules`.
- Every object goes into one `cc::Build::compile` (`:1394`). `cc` has no up-to-date check of its own, so every object is compiled on every run.

`write_if_changed` (`utils.rs:17`) avoids rewriting unchanged files, but it does not skip the tool runs that produce them. The moc, qmlcachegen, and rcc wrappers in `qt-build-utils/src/tool/` have no skip checks (`moc.rs:91`, `qmlcachegen.rs:50`, `rcc.rs:57`).

### 2.3 Where the desktop build script's time goes

Measured with in-process timestamp probes in a scratch copy of cxx-qt-build and qt-build-utils (`scratchpad\cxxqt-prof`, outside the repo). Latest probed run, 56.1 s wall, one run:

| Phase | Time | Detail |
|---|---|---|
| Setup and header export | 0.5 s | |
| Bridge generation (cxx-qt-gen, 31 bridges) | 1.0 s | parsing 0.9 s |
| Bridge moc | 16.5 s | 33 moc compiles, 14.2 s, serial; wrapper setup 2.5 s, mostly `moc --help` |
| QML registration | 20.2 s | 45 qmlcachegen compiles, 15.9 s, serial; the plugin moc and rcc 1.6 s; builtins moc and the rest 0.9 s; `--help` checks sit inside these |
| Init | 1.3 s | |
| C++ compile (`cc`) | 17.1 s | 9.5 s in an earlier run; kache serves most objects |

All `--help` checks together are 1.9 s over 84 runs. Every phase is accounted for by the probes. The `cc` time varies between runs.

### 2.4 Touch experiments

Mtime-only touches (content unchanged, mtime restored, `git diff` empty each time):

| Touched file | What reran | Wall time |
|---|---|---|
| `crates/desktop/src/bridges/words_bridge.rs` | pg-desktop only | 1m 05s |
| `crates/platform/src/args.rs` | pg-platform, 26 dependents, desktop build script | 1m 04s |
| `crates/model/src/turns.rs` | pg-model, pg-platform, desktop build script | 1m 08s |

Video's build script (`pg-video`) takes about 1 s. It also reruns through `pg-platform` as a build-dependency.

### 2.5 Trigger frequency

The analysis method for these counts is not recorded here. Re-run it before relying on them.

- 49 of the last 300 commits touched desktop build inputs (bridges, QML, C++, resources, `build.rs`).
- 66 touched `pg-platform` or `pg-model`. Of those, 47 touched nothing else in the desktop build, so they reran the desktop build script only through the build-dependency cascade.

### 2.6 Per-file qmlcachegen timings

Each of the 45 QML files was timed alone against the current single-module `qmldir` (scratchpad `qmlc-perfile.csv`). Serial total: 16.6 s.

### 2.7 Superseded readings

These earlier results are wrong and should not be used:

- A 52 s breakdown with a "16 s with no tool running" gap, and the claim that the gap was Rust-side generation. The process sampler missed short `--help` processes (about 20 ms each).
- Moc spans of 4 to 44 s and qmlcachegen spans of 8 to 26 s. They were PID-reuse artifacts of a sampler that keyed processes by PID only.
- "9 `cl` processes totalling about 2 s." The probed `cc` phase is 17 s.

### 2.8 Parallel versus serial tool runs (standalone)

Measured outside cargo, using the same commands the build runs:

| Step | Serial | Parallel, 12 threads |
|---|---|---|
| moc, 31 bridge headers | 14.0 s | 3.2 s |
| qmlcachegen, 45 desktop QML files | 17.2 s | 4.6 s |

## 3. Approved options

| Option | Where | Build-time effect | Churn |
|---|---|---|---|
| 3. Move `pg_platform::env` into a std-only `pg-env` crate; build scripts depend on it | repo | removes the build-dependency cascade (47 of 300 commits); about 45 to 56 s per cascade | low |
| 4. Run moc and qmlcachegen on a thread pool; hoist the tool constructors so `--help` runs once | fork | moc and QML from about 36 s to about 8 to 10 s (estimate) | low |
| 1. Incremental cxx-qt-build: cache moc, qmlcachegen, rcc, and object files | fork | removes about 38 s of moc and QML for unchanged inputs; a bridge edit reruns one moc and that bridge's QML | medium |
| 2. Split bridges and QML into area crates, each with its own QML module | repo | a bridge edit reruns only its area's QML registration; see section 4.5 | high (accepted) |

Order: option 3 first (smallest, independent), then option 4, then option 1 (on top of option 4, since both change the same loops), then option 2.

## 4. Implementation

### 4.1 Option 3: `pg-env`

Facts from the code:

- `crates/desktop/build.rs` uses `pg_platform::env` at lines 176, 180, 360, 366–369.
- `crates/video/build.rs` uses it at lines 108 and 378.
- Nothing else in either build script uses `pg_platform`.
- `crates/platform/src/env.rs` (396 lines) is std-only with no crate references. Its tests read no files.
- Its only caller outside the module is `set_process`, used by `crates/platform/src/audio.rs:31`. `set_process` is `pub(crate)` today.

Steps:

1. Create `crates/env` (package `pg-env`) with `src/env.rs` moved from `crates/platform/src/env.rs`.
2. `set_process` must be visible to `pg-platform`, so it becomes `pub` in `pg-env` with a doc comment. Keep a thin wrapper in `pg-platform` if the visibility change is not wanted. Choose at implementation time.
3. `crates/platform/src/lib.rs`: `pub use pg_env as env;`, so existing call sites in `pg-platform` stay the same.
4. `crates/desktop/Cargo.toml` and `crates/video/Cargo.toml`: move `pg-platform` to `pg-env` in `[build-dependencies]`. Update `build.rs` to `pg_env::env::...` (or `pg_env::...`, to match what the crate exports).
5. `tools/crate-layers.txt`: add the `env` leaf line and list `env` under `platform`. `tools/boundaries.py` checks normal dependencies only, so build-dependencies are not layer-checked.
6. `tools/test_ci_files.py`: `ENV_REGISTRY` (line 437) to the new path. Check the `crates/desktop/build.rs` read checks (lines 418, 538) for any path they name.
7. `members = ["crates/*"]` picks up the new crate automatically.

Verification:

- `cargo metadata` shows `pg-env` as a build-dependency of `pg-desktop` and `pg-video`, and not `pg-platform`.
- Repeat the `args.rs` touch experiment. Expected: `pg-desktop`'s build script no longer reruns. Confirm with `cargo build -vv` or the probes.
- `python tools/test_ci_files.py` and the boundaries check pass.
- Batch `cargo check` (per the batch-validation practice) over `pg-env`, `pg-platform`, `pg-desktop`, `pg-video`.

### 4.2 Option 4: parallel tool loops, hoisted constructors (fork)

Steps, in `cxx-qt-build` and `qt-build-utils`:

1. Construct `QtToolMoc` and `QtToolQmlCacheGen` once per build, not once per bridge or file. Today `QtBuild::moc()` runs `moc --help` on every call (`qt-build-utils/src/lib.rs:278`), and `QtToolQmlCacheGen::new` does the same per file.
2. `moc_cpp_files` (`cxx-qt-build/src/lib.rs:802`): run the moc calls on a bounded thread pool (`std::thread::scope`, sized by `available_parallelism`). Collect results by index. Do the `cc_builder.file` and `include` calls afterwards, in the original order, so the object list is deterministic.
3. `build_qml_modules` (`lib.rs:893`): the qmlcachegen loop gets the same treatment. Keep `qmlcachegen_file_paths` in the original file order.

Verification results (the patched fork is a scratch clone at `dea85563`; the serial baseline is a worktree at the same revision):

- Outputs, desktop crate: 1,838 generated files (moc `.cpp`, qmlcachegen, and the QML module's files) match the serial run, except `cxxqt/qml_modules/pg/gallery/plugin_init.o`. That object differs in 36 bytes; its source matches. The bytes are the build output path it records (`...\pg-desktop\<hash>\out\...`): the `<hash>` differs between the two builds because the patched crate's source path is part of the build's identity. Also identical: `qml_features` (56 files, 15 QML files), `cxx-qt-lib` (6 moc files), and `qml_minimal`.
- `cc` object order: identical for `qml_features` (377 C++ objects, names compared without the build-path hash). The `-I` order was brought back to the serial order (each file's QML directory, then the moc folder, then its source). Compile flags: checked on `qml_features`. The `cl` command lines of the serial and parallel builds match for all 333 sources that both logs captured, `-I` order included, after normalizing the clone folder and build hashes. The logs lost a few lines when `cc` compiled in parallel (370 and 373 lines), but both builds produced the same 77 objects.
- Timing, with the C++ compiles uncached (`CC=cl`, `kache` bypassed): the `pg-desktop` build script took 45.2 s and 40.3 s serial (mean 42.8 s), and 23.0 s and 19.2 s parallel (mean 21.1 s). That is about 22 s less per build. The build-script total is what was timed; the moc and QML phases were not timed separately, so the saving on those phases is at least this. The plan's 26 to 28 s estimate for those phases is in the same range. Runs with `kache` on are not usable: the same build script took 149.6 s, 138.8 s, and 50.0 s across them, which is the cache state, not the code.
- Constructors: the moc and qmlcachegen tools are built once per loop, not once per build. The remaining `--help` checks run per QML module. One `moc --help` took 28 to 64 ms over three runs.
- Build validation: `cargo check` passes for `qt-build-utils` and `cxx-qt-build`. `qml_minimal`, `qml_features`, and `pg-desktop` build against the patch.

### 4.3 Option 1: incremental cxx-qt-build (fork, on top of 4)

Built in the scratch fork clone, committed as `0afb6b5c` on top of `d680d8e7` and not pushed: `qt-build-utils/src/cache.rs` (digest, executable identity, stamp check and record), the moc, qmlcachegen (both functions) and rcc wrappers, and `cxx-qt-build/src/object_cache.rs`. In `cxx-qt-build/src/lib.rs`, generated and registered sources move from `cc_builder` into a new `CxxQtBuilder::sources` list.

Design as built:

- Tool caches. A key is a digest of the input content, the arguments, and the executable's path, size and mtime. The key is written to `<output>.key` after the tool succeeds. The output is reused when the stored key matches and the outputs exist.
  - moc: not cached. moc runs on every build and keeps no stamp (see the decisions below).
  - qmlcachegen: the QML file, the `qmldir`, the qrc, and the arguments. The loader has its own key over the `qmldir`, the qrc and the resource list.
  - rcc: the qrc, every file it lists with its bytes and its modification time, the resource name, and the arguments. The time is in the key because rcc writes it into the resource (see the decisions below). The first cold build found a bug in `rcc --list`: CRLF left a `\r` on each path. `list` now splits lines with `lines()`.
- Object cache. The key of a source is the compiler's path and identity, its environment, the arguments from `Build::get_compiler()` (which include the `-I` directories), the source bytes, and the bytes of every header reached through `#include`. The scan resolves headers through `-I`, `-isystem` and `/I`. Stale sources compile in one batch: a clone of `cc_builder` with the stale files added, through `compile_intermediates`. Keys and object paths are kept in `OUT_DIR/cxx-qt-objects`, outside the cleaned `cxxqtbuild` folder. The archive is `cc_builder.create_archive(name, objects)`, linked with `cc::emit_link_directives(&cc_builder, library)`. Both take the archiver, flags and link modifiers from `cc_builder`, so options set in the callback reach the library. `create_archive` compiles no files, and the objects already hold every file. This needs `cc` 1.13.0 or later: the earlier `cc` 1.2.56 in the scratch fork has no public `create_archive`, which is why the archive was built with a fresh `cc::Build` before.
- User files added through `cc_builder(callback)` stay in `cc_builder`. They compile on every build, as before.

Results on `examples/qml_features`, scratch clone:

- Cold build passes with the tool caches and the object cache. The object cache writes 75 records.
- Touch the mtime of a registered QML file, content unchanged, so the build script reruns: 12 s (before the changes under Items 1 to 5 below). The rewritten outputs were `flag_check.obj` (cc's own probe, which runs every build) and two `call-initializers` objects (a separate builder, outside the cache). No tool stamp or source object is rewritten.
- Append a comment to `ContainersPage.qml`: 12.6 s. Rewritten: that file's qmlcachegen stamp and output, the rcc stamp, the rcc output, and the rcc object. The qmlcachegen output for that file was byte-identical, so its object was reused. The rcc object is rebuilt because the resource embeds the file.
- Edit `cpp/custom_object.h`, which four sources include: 19.4 s. Ten objects were rewritten, all from sources that include the header or from its moc output.
- Clean-build comparison after the header edit: 78 objects each. 77 match by SHA-256. The one that differs is the rcc object, and the cause is not the cache. rcc stores each input file's modification time in the resource data. With identical bytes, changing only `qmldir`'s mtime changed the rcc output (two lines differed). Two clean builds with the same content also gave different rcc objects. So the rcc object is not reproducible across builds, and the cache keeps the object from the last build that ran rcc. The resource's stored timestamps can therefore be older than a clean build's. The resource contents are the same.
- Not reproduced: after the first tool-cache cold build, one no-change run regenerated 60 moc outputs. Two later runs regenerated none, and the object-cache runs rewrote none. The cause is unknown.

Follow-up work on the open items (committed as `6a088f7a` on top of `0afb6b5c`, not pushed):

- moc was keyed on moc's own dependency file, and that key was removed (see the decisions below). Checked on a synthetic header: moc reads the included headers and the `Q_PLUGIN_METADATA(FILE ...)` JSON. On `qml_features`, `moc_types.cxxqt.h.cpp` depends on `custom_object.h`, which is not its input. Editing that header reran that moc (stamp rewritten), and its output bytes came out identical.
- C++ objects follow macro includes. The MSVC standard library includes `_STL_INTRIN_HEADER` through `#define`, which made every source uncacheable at first (4 of 75 cached). Macro includes now resolve to every `#define` seen in the files reached. A macro with no definition, and `#include_next`, still make a source uncacheable. A name that no search directory holds is part of the key as missing, which matters for names in disabled branches (the qml_features build had one in Qt and one in the MSVC headers). `INCLUDE` and `CPATH` directories are searched. Four unit tests cover these rules.
- A resolution memo fixed a slow scan: about 107 s per batch of sources, since each include was probed on the file system for every source. The scan is now about 3 s per batch.
- `qmldir`: removing one page from the `qml_files` list in the example's `build.rs` changed `qmldir` (checked by hash), and restoring the list returned the exact earlier hash.
- Desktop app (`pg-desktop`), built from the repo with the scratch fork patched on the command line: builds. The object cache holds 158 records in `pg-desktop`, 260 in `cxx-qt-lib` and 5 in `cxx-qt`. Before the changes under Items 1 to 5, a touch rewrote only `flag_check.obj` and two call-initializer objects. A comment in `BorderOverlay.qml` rewrites that file's qmlcachegen stamp and output, and the rcc output and its object, and its compiled object stays.
- Clean-build comparison on `qml_features` after the header edit, with the final scanner: 77 of 78 objects are identical. The one difference is the rcc object, explained below.
- Not reproduced: after a cold build, a touch rewrote 0 of 40 moc outputs. The earlier event (60 moc outputs) was seen only before the moc change. Its cause is unknown. Checked again on `qml_features`: two cycles of `cargo clean -p qml_features`, a cold build, and a no-change build rewrote 0 files, and the build script did not run again.

Decisions on the two open items (fork commit `7757b898` on top of `6a088f7a`, pushed to the fork's `main`; the repo pins it in `3ed782a1`):

- rcc. Its key holds each listed file's modification time, so rcc runs again when a file is touched, even if its bytes are the same. `qmldir` and the module's qrc are now written with `write_if_changed` (moved from `cxx-qt-build/src/utils.rs` to `qt-build-utils`, which `cxx-qt-build` re-exports). Without that, the `File::create` rewrite of `qmldir` would rerun rcc on every build. Rejected: `--format-version 1`, which removes the timestamp from the output. A Qt program checked at run time showed that under format 1 a resource's `lastModified()` is invalid (0), while the default format gives the file's real time. The app would see a different value, so this is not acceptable.
- moc. It runs on every build and keeps no stamp. Rejected: a stamp from moc's dependency file, which cannot see a header that a new file earlier in the search path would shadow; and a stamp keyed on the object scanner's include closure, which needs the scanner moved into `qt-build-utils` and untested coverage of `Q_PLUGIN_METADATA` files. A moc run is about 0.16 s per file: the 19 inputs of `qml_features` took 3.1 s serially, and the desktop app has 33. The moc stamp and its dependency-file parser are removed.

Results on `qml_features`, after both decisions (`cargo test`: 6 and 12 unit tests pass in `cxx-qt-build` and `qt-build-utils`):

- Touch `ContainersPage.qml`, content unchanged: rcc's stamp, output and object were rewritten, as intended. The module's `qmldir` and qrc kept their times. All 20 moc outputs were rewritten, as intended.
- After the touch, the cached rcc output is byte-identical (SHA-256) to a fresh `rcc` run on the same qrc.
- Two cold builds of `qml_features` (`cargo clean -p qml_features` before each) give identical rcc-generated `.cpp` files: 3 files, the same SHA-256 each time. With the fixed `qmldir` time, a clean build embeds the same resource as an incremental one. The rcc objects were not compared in this run.

Limits still open:

Items 1 to 5 of the open list, changed in the fork after `7757b898` with `cc` 1.13.0, committed as `09e08eb2` and pushed to the fork's `main`. Validated on `qml_features` (touch, header and cache checks above) and on `pg-desktop` built from the repo at the new pin (7 m 09 s, no errors or warnings):

- `call-initializers.cpp` goes through the object cache, and its archive holds only that object. Before, its own `cc::Build` compiled it on every run. This covers both the cargo path and the QML module export (`export_object_file`), which runs under plain cargo as well as CMake: a touch of a QML file no longer rewrites the module's `call-initializers` object.
- `cc`'s compiler-flag probe (`flag_if_supported`) is cached, keyed on the compiler, its environment, its arguments and the flag. Before, every run probed again and rewrote `flag_check`.
- The generated qrc files moved from `cxxqtbuild` (cleared on every run) to `OUT_DIR/cxx-qt-build/qrc`, and are written with `write_if_changed`.
- `qmldir` is written with a fixed modification time (2000-01-01 UTC), so a clean build embeds the same resource as an incremental build.
- The archive uses `cc_builder.create_archive` and `cc::emit_link_directives`, so options set in the callback (such as `link_lib_modifier`) reach the library. Checked on `qml_features`: a `link_lib_modifier("+whole-archive")` set in the `cc_builder` callback appears as `cargo:rustc-link-lib=static:+whole-archive=qml_features-cxxqt-generated` (without it: `static=`).

Limits still open:

- `qt-build-utils/src/installation/shared.rs` still probes `-F` framework flags with `flag_if_supported` on each run. This is macOS only and was not measured.
- The repo's `Cargo.lock` locks `cc` 1.13.0, with the other semver-compatible crates.io updates. `cargo check --workspace` passes. The pin is `09e08eb2`, which the repo builds against (the earlier `7757b898` pin predates these changes).
- Timings at HEAD (`09e08eb2`), `examples/qml_features`, in the scratch clone, which has no repo `.cargo/config.toml`, so cc calls the MSVC `cl` directly and nothing goes through kache. `RUSTC_WRAPPER` was empty. Dependencies were built before the timed runs: a cold build (`cargo clean -p qml_features`) took 49.0 s and 49.6 s; a no-change build 0.5 s and 0.5 s (the build script did not run); a touch of `ContainersPage.qml` with the content unchanged 9.5 s and 9.7 s (the build script ran). No timings are taken for the commit before the changes: the earlier touch time (12 s) was measured under kache and is not comparable. The repo's own `.cargo/config.toml` sends `cl` through kache, so repo builds differ.
- Breakdown of the touch case (`ContainersPage.qml`, content unchanged; two runs, 9.48 s and 9.63 s). Measured with temporary timing marks in the scratch clone, reverted afterwards; the first run is shown. Cargo startup and fingerprinting 0.44 s; the build script of `qml_features` 7.64 s; compiling the `qml_features` crate (rustc) 1.45 s. Inside the build script: object cache scan of 75 sources 2.1 s (keys for every source; 1 stale, the module's rcc object, compiled in 0.08 s); cxx-gen and cxxqt-gen 1.2 s; moc of the bridge headers 1.4 s; qmltyperegistrar 0.7 s (no cache); moc of the plugin source 0.35 s; `create_archive` 0.9 s, although no object changed; rcc for the module 0.11 s (the touch changed its qrc); rcc list and the images qrc 0.16 s; qmlcachegen (cache hits) 0.08 s; initializers 0.05 s. Most of the time is work that runs on every build (the scan, the codegen, moc, qmltyperegistrar, the archive), not the one changed file. Why cargo recompiles the crate (1.45 s) after the build script ran is not checked.

### 4.4 Option 2: area crates and QML modules (repo)

This is the largest change. The approved grouping follows the measured usage in section 4.5.

Crate assignment of the 31 bridges:

| Crate | Bridges | Count |
|---|---|---|
| Media | `animation`, `video_source`, `frame_sink`, `video_player`, `gpu_device` | 5 |
| Gallery | `gallery`, `viewport` | 2 |
| Search | `filters`, `facet_choices`, `yandex`, `providers` | 4 |
| Library | `library`, `folders`, `failed_files`, `log_model`, `lane_model`, `notices` | 6 |
| Shared (stays in `pg.gallery`) | `words`, `settings`, `trace`, `command_line`, `keymap`, `mascots`, `picker`, `gui_app`, `app_icon`, `clipboard`, `deadline`, `screenshot` | 12 |
| App (`pg-desktop`) | `shell`; `live_reload` (debug builds only) | 1 (+1 debug) |

The `live_reload` bridge is the App's (its debug reload names every area's QML folder). `shell` is the App's too (see the placement list below). The earlier counts of 7 for Media and 12 for Shared were the same bridges counted differently: `screenshot` is Shared's, and `shell` is the App's.

Prerequisites, all needed before the split builds. Revised after a dependency check: a helper module moves with the bridge that owns it, to the area that uses it, and a dependency that points upward is inverted rather than moved.

1. **Done:** `app` and `rows` moved to `pg-desktop-core`, below every area crate (`crates/desktop-core`, layer `desktop-core: app model wording`). Consumers name `pg_desktop_core::app` and `pg_desktop_core::rows` directly; the boundary rule forbids re-exports.
2. `frame_sink` (module and `frame_sink_bridge`) moves into Media. Its only user is `animation`, which is Media. It does not go below the area crates.
3. `gpu_device` and `video_player` (module and bridge) move into Media. `gpu_device` calls `panic_log`, which calls `alert` and `log_place`, so those three move into `pg-desktop-core` first.
4. `screenshot` (module and `screenshot_bridge`) moves into Shared, not Media. It is a window feature, not media, and it calls `command_line`, which needs `command_line_bridge` and `mascots_state` (both Shared). Putting it in Media would need a Media-to-Shared edge, which the graph forbids.
5. `providers` (module and `providers_bridge`) moves into Search. Its only upward call is `crate::gallery::post` (`providers.rs:200`). The App passes that as a callback when it builds the provider, so Search does not depend on Gallery.

Placement of the other modules, from the `crate::` inventory of `crates/desktop/src` (2026-12-05). Each module with no crate-internal reference of its own goes to the lowest crate that needs it:

- `desktop-core` takes `alert`, `app`, `ledgers`, `list_diff`, `log_place`, `panic_log`, `pump`, `rows`, `worker`. Each is used by two or more areas, and none names a bridge.
- `controller` goes to Shared, not core: it uses `command_line` and `deadline`, which are Shared's, so core would depend on Shared. `qml_source` and `qml_text` (the QML readers of the tests) also go to Shared: they scan every desktop crate's sources, and the tests run in Shared.
- `shell` (bridge and module) goes to the App crate (`desktop`), not Shared. It calls `failed_files` (Library), `folders` (Library) and `command_line` (Shared), so Shared would depend on Library while Library depends on Shared.
- `picker` goes to Shared (used by Gallery, Library and Search; it needs `command_line`).
- `notices` and `failed_files` go to Library, with their bridges.
- Gallery needs Library (`gallery/edits.rs:226` calls `library`), so the edge is Gallery to Library, not only to Media and Shared.
- Media takes 6 bridges (`animation`, `video_source`, `frame_sink`, `video_player`, `gpu_device`, `live_reload`), not 7: `screenshot` is in Shared.
- Shared takes 12 bridges: `words`, `settings`, `trace`, `command_line`, `keymap`, `mascots`, `picker`, `gui_app`, `app_icon`, `clipboard`, `deadline`, `screenshot`. The plan's earlier count of 12 included `shell`, which is now in App.

Build script: `crates/desktop/build.rs` also links the static Qt libraries (`PG_QT_STATIC`), emits the `pg_static_qt` cfg that `gui_app.rs` reads, sets the content key `PG_DESKTOP_CONTENT_KEY`, embeds the mascots and the app icon, and compiles the debug-only live reload and the Qt thread test. Splitting it means each new crate's build script has to carry the parts its bridges need. The static link libraries belong to whichever crate links Qt's modules, and that choice affects a static build, so it is a decision before the split.

Decided as built: the static Qt block (its modules, the plugin list, the Windows system libraries, the FFmpeg link) moved to `crates/desktop-shared/build.rs`, because Shared names the static Qt's modules (`QuickControls2`, `QuickLayouts`, `Svg`) and owns `cpp/static_qt.cpp`. Its `rustc-link-lib` lines reach the App through the dependency. The App's build keeps the live reload and the Qt thread test. Each crate has its own content key (`PG_DESKTOP_CONTENT_KEY` for the App, then `PG_DESKTOP_SHARED_CONTENT_KEY`, `..._MEDIA_...`, `..._GALLERY_...`, `..._SEARCH_...`, `..._LIBRARY_...`), set in CI from the hash of that crate's folder.

Edges after the prerequisites, to confirm by the layer check: Media depends on `desktop-core` only; Shared on `desktop-core`; Search on Media and Shared (`providers` moves in); Gallery on Media and Shared; Library on Shared; App on all of them.

QML modules:

- Shared keeps `pg.gallery` with 29 files. Its files keep their imports.
- Gallery, Search, Library, Media, and App each get their own module URI. The URIs are a decision (candidates: `pg.gallery.view`, `pg.gallery.search`, `pg.gallery.library`, `pg.gallery.media`, `pg.gallery.app`).
- QML file assignment (45 files, each once):
  - Shared, `pg.gallery` (29): `GlobalShortcuts`, `Ratings`, `Wheel`, `WheelListView`, `WheelStepper`, `WheelFlickable`, `StatusBar`, `ViewsMenu`, `LaneRow`, `FolderPickerDialog`, `ModalOverlay`, `TurnedVideoOutput`, `ConfirmDialog`, `DeleteViewDialog`, `CutBordersDialog`, `PanelKind`, `RemoveFolderDialog`, `DiscardRemovalDialog`, `FolderPicking`, `Theme`, `BorderOverlay`, `InboxPanel`, `RatingPopup`, `SaveViewDialog`, `TopBar`, `Mascot`, `RatingBar`, `VideoTransport`, `LibraryPanel`.
  - Gallery (8): `GalleryGrid`, `Hud`, `ImageLayers`, `Loupe`, `Viewer`, `GridRow`, `GridCell`, `MediaView`.
  - Search (4): `FilterBar`, `YandexPanel`, `ResultTile`, `YandexPreview`.
  - Library (2): `FolderTree`, `LogPanel`.
  - App (2): `Main`, `TestHooks`.
  - Media (0): registers the QObject types only.
- Imports needed under this assignment, as built: 7 cross-module import lines in 5 production files (`GridCell` and `MediaView` import `pg.gallery.media`; `ResultTile` and `YandexPreview` import `pg.gallery.media`; `Main` imports `pg.gallery.library`, `pg.gallery.search` and `pg.gallery.view`). The earlier estimate of 20 lines in 13 files was counted by hand and did not hold. The 29 shared files need no change. The test files gained their module imports too (11 files; see `crates/desktop/tests/qml`).
- Module URIs, as built: `pg.gallery` (Shared), `pg.gallery.view` (Gallery), `pg.gallery.search` (Search), `pg.gallery.library` (Library), `pg.gallery.media` (Media, no QML of its own, types only), `pg.gallery.app` (App).

Build-script cost after the split (qmlcachegen only, serial, from section 2.6):

| Module | Files | qmlcachegen | Reruns when |
|---|---|---|---|
| Shared | 29 | 7.7 s | a shared bridge or shared QML changes |
| Gallery | 8 | 2.5 s | a gallery bridge or gallery QML changes |
| Search | 4 | 2.9 s | a search bridge or search QML changes |
| Library | 2 | 1.1 s | a library bridge or library QML changes |
| App | 2 | 2.5 s | `Main` or `TestHooks` changes |
| Media | 0 | 0 s | a media bridge changes |

Today the same edit costs 16.6 s. A bridge edit in Gallery, Search, Library, or Media now costs between 0 and 2.9 s of QML work. An edit to a shared type costs 7.7 s. These are serial figures, and each area crate still reruns the moc of its own bridges (about 0.4 s each), because cxx-qt has no per-bridge granularity.

Steps:

1. Do the prerequisite moves (above), with their layer entries.
2. Create the area crates, each with its `build.rs` calling `cxx-qt-build` and its own QML module.
3. Move the QML files into their area modules. Add the 20 import lines in the 13 affected files.
4. Update the QML module declarations and each crate's `qmldir` setup.
5. Check the dependency graph is acyclic. The edges from the 2026-12-05 grep check are superseded by the prerequisites above (Media and Shared now depend on `desktop-core`, and `providers` no longer reaches Gallery). Re-check after the moves with the layer tool.

Verification:

- `cargo metadata` and the layer check pass. `tools/boundaries.py` checks the new layers.
- Touch experiments per area: a bridge in each area should rerun only that area's crate.
- The QML tests run under `QT_QPA_PLATFORM=offscreen` (per the project's test practice). Run them on request.
- Measure the per-module build-script time with the probes after the split. The figures in section 4.4 are estimates until then.

Status (2026-12-05), as built:

- Built: the six crates (`desktop-core`, `desktop-shared`, `desktop-media`, `desktop-library`, `desktop-gallery`, `desktop-search`) and the App (`pg-desktop`), with their `build.rs`, bridges, QML modules and the layer lines in `tools/crate-layers.txt`. The App keeps the window's entry point, `shell`, `live_reload` (debug) and `test_hooks`.
- Checked: `cargo check --all-targets` for `pg-desktop-core`, `-shared`, `-media`, `-library`, `-gallery`, `-search`, `pg-desktop`, `pg-gallery` and `pg-env` exits 0 with no warnings. `tools/boundaries.py` (run through `uv run python`, as the Justfile does) passes all 13 checks.
- Fixed while checking: the core's `ledgers` referred to itself by its package name; the library's `build.rs` listed its six `_state.rs` files as bridges (they hold state and carry no bridge macro); the core's inbox-constant test read `InboxPanel.qml` from Shared's folder, so it moved to Shared (`src/inbox_tests.rs`); the list diff's struct-variant fields had no docs; and the bridges' items became public across crates, so each now has a doc comment.
- Cross-crate C++ headers: the App's live reload includes `pg-desktop-media/cpp/gpu_device.h`. Media sets a `links` key and calls `build().export()`, which is how cxx-qt gives a crate's headers to its dependents. The App's build script does not add an include path by hand.
- Tooling: `tools/qmltest.py` stages one `pg.gallery.<part>` folder per QML module, and the stubs sit in the folder of the module that owns their type; the test files import the modules they use. `tools/lint_qml.py` lints each module and resolves the cross-module imports under one import root; each module's `plugin.qmltypes` is in its resource, where its `qmldir`'s `prefer` path looks for it. The Justfile's `windeployqt` takes one `--qmldir` per QML folder. `tools/make_icon.py`, `README.md`, `.env.example` and the CMake test host point at the new paths.
- QML: `just qmltest` passes, 205 of 205 (offscreen). `just lint-qml` passes: no warnings, all 2196 bindings and functions compiled to C++ across 45 files in 6 modules. Its first run had 1003 warnings. The cause was in the QML, not the lint: files that use a type from a sibling module (for example `GalleryGrid.qml` using `GalleryModel` from `pg.gallery.view`, or `Main.qml` using `Shell` from `pg.gallery.app`) had no import for that module. The split moved those types out of the root module, so each such file now imports the module it uses.
- Clippy: every clippy step of `tools/lint.py` passes with `-D warnings`: the workspace, the feature variants (`pg-gallery`, `pg-model`, `pg-app`, `pg-driver`, `pg-dbfile` and `pg-catalog`, `pg-desktop` with `qt-thread-test`) and the fuzz workspace. Clippy found two things the split exposed. The bridges in `pg-desktop-media` and `pg-desktop-shared` are now public, so the missing `# Safety` sections on their `unsafe fn`s and a public raw-pointer function in `deadline` (now `arm`/`disarm`, taking the shell) were reported. Both are fixed.
- `windeployqt`: the `deploy` recipe's flags, run on a copy of the debug `gallery.exe` (not the release build, which the recipe would build first), exit 0. With every `--qmldir`, it deploys `QtMultimedia` and the other Qt QML modules the desktop QML imports, and `platforms/qoffscreen.dll`. A control run with only the first `--qmldir` lacks `QtMultimedia`, so the repeated flags are honored.
- Live reload, windowed (debug `gallery.exe`, scratch home). Verified for the app's own file only: a saved change to `desktop/qml/Main.qml` reloaded the window with the new title; a syntax error in it showed the failure window with the engine's error and a Quit; the fixed file brought the window back; a broken `Main.qml` at a fresh start also showed the failure window. Not verified, and not working: the other modules' QML is not read from disk, neither on a reload nor at a fresh start. A red `hintText` in `desktop-shared/qml/Theme.qml` (a singleton) did not show at a fresh start, and a syntax error in `desktop-shared/qml/StatusBar.qml` (a plain component of the same module) opened a normal window. The mapping of those folders (`map_qml_folder`, `LIVE_RELOAD_FOLDERS`) came in with the split (commit `1aa9ab10`); before it, all the QML was in the app's folder. A trace (`QT_FORCE_STDERR_LOGGING=1`, `QT_LOGGING_RULES="qt.qml.*=true"`, fresh start, nothing broken) shows that only the app's own folder is loaded from disk (`file:///` for `Main.qml` and `TestHooks.qml`). Every module file resolves through the module's `qmldir` to a `qrc:/qt/qml/pg/gallery/...` URL, and none is loaded from a `file:///` URL. The cause is the prefix. `map_qml_folder` gets the URL with its scheme (`LIVE_RELOAD_FOLDERS`: `qrc:/qt/qml/pg/gallery/qml/`), but `SourceInterceptor` compares it with the URL's path (`/qt/qml/pg/gallery/qml/`), so it never matches. The app's own folder works because `read_qml_from_source` passes a path. Qt keeps the unchanged `qrc:` URL, finds the embedded unit for it, and loads that. Found by reading Qt 6.12.1's `QQmlDataBlob` and `finalizeBlob` against the trace. Fixed: `SourceInterceptor` takes each folder as a qrc URL and matches on its scheme and path, `map_qml_folder` is used for every module (the app's own included), and the module list is one table in `lib.rs` (`APP_MODULE`, `AREA_MODULES`). `keep_window_on_load_failure` now carries the load-failure window, which the mapping no longer does. The check is `tests/live_reload.rs` (`harness = false`: the engine needs a Qt application on the main thread, and a debugger showed Qt's fatal "Must construct a QCoreApplication" without one). With the old bug put back the check fails for every module file; with the fix it passes. Windowed, a broken `StatusBar.qml` opens the failure window at a fresh start, and in a running window its reload does the same. The URIs still repeat in each crate's `build.rs`, in the `init_qml_module!` calls (they take literals), and in `tools/lint_qml.py`.
- Not run: the static Qt build (`PG_QT_STATIC`, which Shared's build script now carries) and check-linux. The live reload's QML folders are all mapped (the five desktop QML folders in `LIVE_RELOAD_FOLDERS`).
- Touch experiments, one bridge per area, with `cargo build -p pg-gallery -vv` (mtime set to now, then restored, `git diff` empty each time; a no-change build took 1.2 s). The build scripts that reran:
  - `pg-desktop-shared` (`words_bridge.rs`), `pg-desktop-library` (`notices_bridge.rs`), `pg-desktop-search` (`yandex_bridge.rs`), `pg-desktop-gallery` (`gallery_bridge.rs`) and the App (`shell_bridge.rs`): each reran only its own build script. The other crates were fresh in `-vv` except for their Rust recompiles.
  - `pg-desktop-media` (`frame_sink_bridge.rs`): its own build script and the App's (`pg-desktop`) build script. The media crate declares `links` and exports its headers, so the App's script depends on it. This is probably cargo's rule for `links` dependencies (not verified), and it means a media bridge touch is not contained to its area.
  - Core has no bridge, so `pump.rs` was touched instead: no build script ran, and the Rust of all eight dependent crates recompiled.
  - Wall times were 10.5 to 24.9 s with the object cache warm, so C++ compiles came from the cache. The per-module build-script timings from the probes were not run.

### 4.6 Per-phase candidates for the build script (investigation, nothing built)

Scope: each phase in the touch breakdown of section 4.3 (`ContainersPage.qml`, content unchanged), and what would remove the work that runs on every build. Code read at the pinned rev `09e08eb2`. No repo file changed.

Measured this round, in a clean clone of the fork at `09e08eb2` (scratchpad `cxxqt-pinned`, with the scratch-only `qml_minimal_plugin` member removed and the timers in `object_cache.rs`, not committed). The machine was at about 70% load (the `check-linux` Docker build was running), so absolute times are inflated. The shares are the usable part.

- Object cache key phase, 75 sources, three runs: 2.7 to 4.5 s in total. Inside it: path probes 0.9 to 1.6 s (21,354 `is_file` calls from 110,778 resolve calls, about 75 µs per probe on this disk); include parse 0.3 to 0.5 s; file reads 0.2 to 0.3 s; hashing 0.2 s; the rest is set and key bookkeeping.
- Why `qml_features` recompiles after a QML touch. `ContainersPage.qml` is a `rerun-if-changed` input, and cargo marks the crate Dirty from that file directly. A second experiment made the build script rerun on an env var, with its output unchanged, and the crate recompiled too. So the 1.45 s crate compile follows any build-script rerun, whatever the script outputs. Only fewer or smaller build scripts (option 2) reduce it.

| Phase (touch breakdown) | Time | Why it runs every build | Candidate | Estimated saving on a QML-only edit |
|---|---|---|---|---|
| Object cache scan | 2.1 s (up to 4.5 s in the busy runs) | the scanner starts empty each build | (a) list each search directory once per build into a name set, instead of an `is_file` per probe; a directory entry is not a file, so check its file type. (b) Share each file's include list (`Rc`), not a clone per visit. (c) Keep each file's digest and parse keyed by path, size and mtime, across builds | (a) 0.9 to 1.6 s, measured. (c) about 0.5 s more. (b) small: its spike gained about 0.2 s, within the noise |
| Bridge generation (cxx-gen, cxxqt-gen) | 1.2 s (parse 0.9 s, in section 4.3's breakdown) | every bridge is parsed and generated, and its files are rewritten | cache each bridge's outputs in `OUT_DIR/cxxqtgen`, which the build does not clean. Key: the source bytes, the include prefix, the cfg environment the generator reads, and the build script's own identity | about 1.2 s |
| Bridge moc (33 runs, already parallel) | 1.4 s | moc keeps no stamp, by design (section 4.3) | key: the header bytes, its include closure from the object scanner, the arguments and moc's identity. Shadowing is covered because the closure is resolved on every build. Needs the `Q_PLUGIN_METADATA` coverage section 4.3 asks for | about 1.4 s (no bridge depends on QML) |
| qmltyperegistrar | 0.7 s | no stamp: `qt-build-utils/src/tool/qmltyperegistrar.rs` runs on every call | the stamp `qmlcachegen.rs` already uses: key over the metatypes JSON bytes, the foreign-type files by mtime identity, the arguments and the executable. Its output also feeds qmlcachegen | 0.7 s |
| Plugin moc and builtins moc | 0.35 s, plus a second `moc --help` for builtins | the plugin source and builtins are moc'd on every build; builtins builds its own `QtToolMoc`, so its help check repeats | same stamp as above, keyed on the generated plugin text and the arguments; reuse the one `QtToolMoc` (`lib.rs:1013`) | about 0.37 s |
| Archive (`create_archive`) | 0.9 s, although no object changed | the archive is rebuilt every time | skip when the archive's key is unchanged: the sorted object keys (the object cache has them), the archiver identity and the flags. The archive is in `OUT_DIR`, not the cleaned folder | 0.9 s |
| rcc for the module | 0.11 s | rcc embeds each file's mtime, so a touched listed file reruns it | none worth it: `--format-version 1` removes the time, which the app reads (section 4.3) | 0 |
| rcc `--list` and the images qrc | 0.16 s | the key needs the listed files | parse the qrc in Rust, or key the list on the qrc bytes and the listed files' existence | up to 0.16 s, low priority |
| qmlcachegen hits, object compile, initializers | 0.08, 0.08, 0.05 s | already cached or already small | none | 0 |
| Cargo startup, crate compile | 0.44 s, 1.45 s | cargo, as shown above | none while the build script reruns | 0 |

Estimate, not built: the candidates above together remove about 6 to 7 s of the 7.6 s build script on a QML-only edit. The build script would then be about 1 to 2 s, and the whole touch rebuild about 3 to 4 s against 9.5 s now. The same work also applies to the full-build cases in section 2.3, but those were not measured here.

Recommended order, smallest first, all in the fork: (1) the scanner's search-directory listing and the `Rc` include lists, with the archive skip, since each is self-contained and measured or read directly; (2) the qmltyperegistrar and plugin-moc stamps, the same pattern as `qmlcachegen.rs`; (3) bridge generation caching; (4) bridge moc caching, which carries the largest design work (its closure and the `Q_PLUGIN_METADATA` tests).

Dangling references found while writing this: the option 2 row of section 3 and section 4.4 both cite "section 4.5" for the usage measurement, which does not exist in this file.

## 5. Interpretation limits

- Single probed run for the build-script breakdown. `cc` varied from 9.5 s to 17.1 s.
- Per-file qmlcachegen timings are against the single-module `qmldir`. The per-module `qmldir` may change them slightly.
- The QML dependency edges come from grep over the QML. A pattern could be missed. One miss (`TestHooks.qml:87`) was caught by a second pattern.
- Option 4 and option 1 numbers are standalone or estimates until built in the fork. Option 4's build-script time was measured with the C++ compiles uncached, two runs per side (section 4.2). Runs with `kache` on are dominated by the cache state, so they are not used.

## 6. Approval scope and what still needs approval

The approval covers the four options. It does not clearly cover these, so each needs a go-ahead:

- Done: **pushed to `darktorres/cxx-qt`** as `d680d8e7` (option 4, on `main` after `dea85563`), and the rev bump in the root `Cargo.toml` to that commit. `pg-desktop` passes `cargo check` against it.
- **Commits in this repo.** Commit only when asked.
- **Git branches.** The project rule is to work on the checked-out branch (`main`) and not create branches. For the fork, edits need a working copy. The checkout under `~/.cargo/git` should not be edited directly. Confirm where the fork working copy goes (a clone in scratch, or elsewhere).
- **Decision 4 (still open): exclude `target\` and `D:\kache` from Windows Search indexing.** This changes a system setting, to test the `os error 5` candidate in section 7.
- **Decision 6 (still open): the daemon log stays at `C:\Users\Torres\AppData\Local\kache\kache.log`.** It can't be moved through configuration. The file is about 68 KB. Proposal: accept it.

## 7. Open investigation items

These do not block the implementation.

- **The 11:42 burst** (full-graph rebuild, 207 misses). The command is not recorded in kache's session records, which hold only an ID, version, Unix time, and hash. Needs the user's memory of what was run.
- **The 09:46, 10:21, 10:47, 11:42, and 12:07 bursts.** The same kind of full-graph rebuild (new unit hashes). Commands not recorded.
- **The 190 s outlier.** One bridge touch took 190 s and recompiled every C++ object (`dup` results), overlapping `publish refused: key contended` warnings. Not reproduced: a repeat with the slow sampler took 56 s with all 160 objects as `local_hit`. Cause unexplained.
- **`dup` and publish failures.** The daemon log has 72 failed publishes since 11-29: 50 `publish refused` (46 `key contended`), 20 `os error 5`, and 2 invalid requests. Several days, with a cluster on 12-04 between 10:00 and 12:00 local. `dup` is common in the trace (2,641 events), mostly in full-graph rebuilds.
  - kache's source (`src/daemon_publish.rs`, `src/events.rs`) defines `dup` as the compile ran and every output blob was already stored (`put.is_full_dup()`).
  - `key contended` (`daemon_publish.rs:268`) means another process held the claim on the same cache key at publish time.
  - Session clusters within a second: 10:25:37 (3), 10:33:07 (2), 11:42:36 to 11:42:50 (5). Consistent with several cargo runs at once, not confirmed.
  - Event roots during the 11:42 and 10:25 bursts are this repo's paths only. The 12:34 `dup` run shows only this repo's desktop root.
  - Not established: whether another cargo run in this repo was active during the 12:34 and 11:42 runs.
  - kache's configuration reference describes "deferred discovery" (a C compile with no recorded read set compiles first and keys afterwards). A plausible route to `dup`, not checked against the trace.
- **Antivirus and indexing: candidate only.** Defender real-time protection is off (`Get-MpPreference`). Its one threat record is a 2022 JDownloader detection, inactive. Windows Search (`WSearch`, `SearchIndexer`) runs and indexes C: and D:. An indexer holding files open could explain the `os error 5` failures. Testing needs decision 4.

## 8. kache facts (verified)

- **`cache.explain_miss = true`** in `C:\Users\Torres\.config\kache\config.toml`. The one `pg_desktop` miss after enabling still showed "details not recorded", possibly because it had no earlier build to compare against. Not confirmed.
- **Cache store on D:.** The daemon was stopped, the store was copied from `C:\Users\Torres\AppData\Local\kache` to `D:\kache` (robocopy: 93,771 files, 22,886,279,870 bytes, matched on both sides), `cache.local_store = "D:/kache"` was set, and the daemon restarted. `kache doctor` reports the cache dir and `index.db` on `D:/kache`, 30,487 entries, 29.6 GiB stored, and a working hardlink layout. The EXDEV warning is gone.
- **Old store deleted** from C:, about 21.3 GB. C: free space went from about 33.5 GB to 54.8 GB. `kache.log` was kept, see below.
- **Size trigger.** On C: the trigger was 24,696,061,952 bytes (23 GiB, 5% of the disk; kache's default rule: floored at 5 GiB, capped at 100 GiB). On D: the same rule gives the 100 GiB cap. After the move the daemon logged "size pass not due". The 29.6 GiB store is under the new trigger.
- **Daemon log cannot move off C:.** The daemon runs as the `\kache-daemon` scheduled task (`conhost.exe --headless ...kache-engine.exe daemon run`, at logon). The log stays in the default store directory. The docs say `KACHE_LOG_FILE` is a file tracing filter, not a path. A test that set `KACHE_LOG_FILE=D:\kache\kache.log` in the task's command (`cmd.exe /c set ... && conhost ...`) still left the daemon holding the C: file. The task and the user variable were reverted to their original state. The C: log can be deleted only while the daemon is stopped, and it is recreated on the next start.
- **Restores still copy.** On NTFS, kache restores are private copies by default. The hardlink restore is the unsafe opt-in `cache.windows_hardlink` (`KACHE_WINDOWS_HARDLINK`), left off and not recommended. Restores of the C++ objects are cheap (median 13 ms; 4.1 s for 160 objects).
- Source: kache configuration reference, `https://raw.githubusercontent.com/kunobi-ninja/kache/main/docs/getting-started/configuration.mdx`.

Other build facts:

- `pg-desktop` rustc: 8.8 s (earlier sampled run; treat as approximate).
- Video's build script: about 1 s (sampler-based; approximate).
- Zero-byte rmeta at `target\debug\build\pg-model\406e2d5280b673b8` (09:48) was a `pg-model` test unit. The folder now has normal fingerprint files.
- Cold C++ cost (kache miss): 48 real compiles of `pg_desktop` objects in the trace, median 13.2 s, p90 56.5 s, max 79 s per object.

## 9. Repo and scratch state

- This file is the only new file from this work. `docs/plans/SENTRY_PLAN.md` was untracked before and is not mine.
- `Cargo.lock` was swapped for the scratch patch during profiling and restored from backup. The sha1 (`d93b9860…`) matches the original. The next normal build recompiles the cxx-qt crates again, because `Cargo.lock` points back at the git source.
- Mtime changes to `crates/desktop/src/bridges/words_bridge.rs`, `crates/platform/src/args.rs`, and `crates/model/src/turns.rs` were restored. `git diff` is empty for each.
- Scratch material, outside the repo: `scratchpad\cxxqt-prof` (instrumented fork copy), the probe logs `scratchpad\prof-build1.log` and `scratchpad\prof-build2.log`, `scratchpad\qmlc-perfile.csv`, and the `archive-test`, `qmltest`, and `moc-per-bridge` scratch crates.
- Option 4 prototype: `scratchpad\cxxqt-opt4` (a clone of the fork at `dea85563` with the parallel loops; its root `Cargo.toml` drops `examples/qml_minimal_plugin/rust`, a scratch-only workaround for a symlink that Windows stored as text). `scratchpad\cxxqt-serial` is a detached worktree at the same revision. The patches are `scratchpad\option4-fork.patch` and `scratchpad\option4-clone-workspace-workaround.patch`. The desktop outputs are in `scratchpad\desktop-parallel-out` and `scratchpad\desktop-serial-out`.
- The repo's `Cargo.lock` was restored from git after the desktop builds, which used `--config` patches. `Cargo.toml` is unchanged. The repo's `target` holds the last serial build of `pg-desktop` against the scratch worktree, so the next normal build recompiles the cxx-qt crates.
