# Consistency-audit program: open tasks

> Record: content as of commit `9d167729`, 2026-11-23.
> The citations in the open items were re-checked against `52a5d9b0`, 2026-12-18.

The working rules and gates below apply to every task. Each task says what it needs. Items with a finding ID (for example E-017) come from the consistency audit; the audit's full text is in git.

## Working rules

The owner's saved preferences still apply: edit with the Edit and Write tools, never scripts; batch validation (finish a batch of edits, then validate once); compile natively on Windows (the Linux container pass, `just check-linux`, needs Docker Desktop); never run the hour-long static Qt build; no background tasks or monitors (run commands in the foreground; a command that exceeds the 10-minute cap is run by the owner, who pastes the result); commit only when the owner asks; never launch the app against the owner's real catalog (`.env`'s `PG_CATALOG_DIR`, `D:/PhotoGallery/catalog`, with `thumbs.sqlite` beside it and prefs in `D:/PhotoGallery/gallery.json`): `just shots` and `cargo test` isolate their state (`tools/compare_shots.py` sets `PG_CATALOG_DIR` and `PG_PREFS`; tests use `PG_TEST_DIR`), a manual run does not, so use a scratch copy. No branches: history goes straight to `main`. Commit messages follow the repo style: an imperative subject of at most about 72 characters, a body wrapped near 120 columns, and the `Co-Authored-By` trailer the session specifies.

## Gates

- **G-check** = `cargo check --workspace --all-targets --locked`, run through the repo's environment: `just check` (`Justfile`). It does not cover `fuzz/` or `eval/*-decoders` (separate workspaces); `tools/lint.py` runs `cargo metadata --locked` on them, and on `fuzz/` also `cargo fmt --check` and `cargo clippy -D warnings`. CI separately type-checks `eval/jpeg-decoders` (`.github/workflows/ci.yml:379`).
- **G-lint** = `just lint`: `tools/lint.py` (fmt; clippy `-D warnings` on the workspace and on the feature variants `dhat-heap`, `specta`, `fault` and `qt-thread-test`; `cargo check` for wasm32; the `cargo metadata` and, for `fuzz/`, fmt and clippy steps; `uv lock --check`; `npm ci --dry-run`; `boundaries.py`; `cargo doc` with `-D warnings`; cargo-machete; ruff; markdownlint), after the `_lint-tools` version check, then the separate `lint-qml` recipe.
- **G-full** = `just build debug`, then G-lint, then `just test` (`cargo test --workspace --locked --features pg-driver/fault`), `just test-tools`, `just test-eval` and `just test-qt` (CI runs the last two on Windows). Add `just modgraph` when the change touches module boundaries. Rebuild after any QObject-bridge change.
- **G-qt** = `just build debug` and `just qmltest`.

## Owner decisions and confirmations

1. **Backup hashes.** The backup at `D:/PhotoGallery/backups/pre-consistency-program-2026-11-21` was checked by byte size. The live `gallery.json` has changed since (332 bytes, written 2026-11-23, against 315 in the backup). *Needs:* the owner confirms the hashes.
2. **Owner's catalog.** `D:/PhotoGallery/catalog/catalog.sqlite` was last written 2026-11-23 17:57. *Needs:* the owner confirms that this is the first-open rebuild (Phase 4).
3. **D-061, the `\\?\Volume{GUID}` paths.** The three drive-or-share predicates are at `crates/platform/src/dirs.rs:65` (`is_absolute_for`), `crates/platform/src/native.rs:310` (`form_of`) and `crates/platform/src/picker.rs:22` (`has_drive_or_share`). 2026-12-18: the only open decision is mapping versus refusal for volume forms in `shell_form` (`MOUNT_POINTS_PLAN.md:22-33` records the rest as decided; its WP6 recommends refusal at `:108`). *Needs:* the owner's decision, then the planned `shell_form` (`docs/plans/MOUNT_POINTS_PLAN.md:99–109`) replacing the three, then a Windows check of the dialog.
4. **Phase 4, failed carry.** A failed carry rebuilds an empty catalog, reported as `Carried::Nothing { reason }` (`crates/catalog/src/rebuild.rs:2153`). `Carry::Nothing` is set on a path-rules mismatch or a missing catalog (`:1386–1390`), and by `restart_without_rows` (`:2196`) on a data error or after a corruption retry. *Needs:* the owner or the team decides the behaviour.
5. **Phase 6, field visibility.** The plan's rule: a plain data record has all fields `pub`; a type that holds an invariant has private or `pub(crate)` fields and accessors. `crates/catalog/src/pair/coverage.rs` is plain data and may already comply. `crates/catalog/src/lease.rs` (`HeldLease`, `pub(crate)` fields) and `crates/metadata/src/xmp.rs` (`MetaScratch`, `pub` type with `pub(crate)` fields) need a decision. *Needs:* a decision on each, then any change.
6. **UI-018, glyphs and separators.** The group count is the Fluent message `ui-group-count = { $text } ({ $other })` (`crates/wording/locales/en/ui.ftl:219`, used by `crates/desktop-search/qml/YandexPanel.qml`). The HUD, FilterBar and SaveViewDialog use `" · "`. Glyphs remain at `crates/desktop-shared/qml/TopBar.qml:118` (▴/▾), `crates/desktop-shared/qml/StatusBar.qml:126` (⚠️, with VS16) and `crates/desktop-search/qml/ResultTile.qml:162` (×). *Needs:* a decision on the separator and the glyphs, then a screenshot check.
7. **E-002, `colour_check`.** E-002 is not in the open audit at `d47681f6`. *Needs:* after the re-run in the GPU section below, a decision whether E-002 is still open.

## Runs that need the GPU machine, the nvJPEG wheel, or a full build

- **U-029, encoder test.** `test_encoder.exe` builds; the test run is not done. *Needs:* run it on the GPU machine.
- **U-030, PNG counts.** Both harnesses count requested bytes (`eval/png-decoders/harness/harness.cpp`, `eval/png-decoders/src/main.rs`). *Needs:* run the comparison.
- **E-002, `colour_check`.** The 4:2:0 and 4:2:2 results are from 2026-11-14 and were not re-run. *Needs:* re-run `colour_check`.
- **E-017, failure policy (medium).** The policies differ at these lines: `eval/ann/run.py:343` records a failed configuration and continues; `eval/accel.py:145` skips an image that will not load; `eval/bench_decode.py:150–151` reads each file with no try; `eval/pdq.py:51` and `:63` return None on any Exception; `eval/verify.py:600` records the pair as an error decision; `eval/jpeg-decoders/nvimgcodec_bench.py:70, 86, 98` catch Exception; `eval/jpeg-decoders/nvjpeg.py:220, 231, 245, 250` catch RuntimeError. *Needs:* a GPU run of `nvimgcodec_bench`, to see the exception it raises, then narrow its catches.
- **V-030, nvJPEG header (low).** `eval/jpeg-decoders/nvjpeg.py:5–7` says the declarations come from torchvision's DLL (header 13.2), not the `nvidia-nvjpeg==13.3.2.43` wheel pinned in the root `pyproject.toml:88` (`eval/jpeg-decoders/requirements.txt` no longer exists). *Needs:* diff the declarations against the wheel's header, on a machine that has the wheel, or run the GPU check.
- **P-004, parajpeg rev (medium).** Production pins darktorres/parajpeg at `8e2c53a` (`Cargo.toml:43`, `fuzz/Cargo.lock:360–362`). The eval harness takes that pin from the root `Cargo.toml` (`eval/jpeg-decoders/sources.py:33`, `workspace_git_pin`), and `linux_build.py` and `win_build.py` clone it. `docs/reference/JPEG_DECODERS.md:491` still reports the figures as measured at `f45081d`. *Needs:* re-measure at the fork's rev.
- **Phase 4, catalog bench.** *Needs:* run the catalog bench before and after the failed-carry decision.
- **Static Qt build and link.** *Needs:* run it on a machine that can build the static Qt (`docs/reference/STATIC_BUILD.md`).
- **C++ env parser.** It is only spelling-tested: `env_flag` (`crates/desktop-media/cpp/gpu_device.cpp:44`, moved there from `crates/desktop/cpp/` by 1aa9ab10). *Needs:* a real test run.
- **QML shots after Phase 10.** *Needs:* run them against the newest reference set, `tools/shots/reference/10afeaf19e` (recorded 2026-11-30, after Phase 10). `tools/compare_shots.py` uses the newest by default and refuses a reference whose fixture hashes differ. 2026-12-18: check `10afeaf19e`'s fixture hashes against HEAD first (`8689275a` changed `tools/shots/fixture.py` after it); re-record only if they differ.
- **`just deny`.** It passed at `ec85b503`, and in the Linux check recorded at `07cdf443` (2026-12-08). *Needs:* none recorded.

## Pushes and network access

- **TL-007 and `ec85b503` (external items).** `ec85b503` is pushed: it is an ancestor of `origin/main`, now `703cc034`. *Needs:* check that the CI step at `.github/workflows/ci.yml:379` (`cargo check --manifest-path eval/jpeg-decoders/Cargo.toml --locked`) passes.
- **P-024, apt packages (low).** `docker/apt-packages.txt`, `docker/apt-packages-bench.txt` and `docker/apt-packages-eval.txt` list unversioned packages, as does `tools/profiling/ci_setup.py:49` (`mold`) and `crates/video/build.rs:71` (`APT_PACKAGES`). `tools/profiling/bench.py:97–98` says the list is not pinned to a snapshot. The Dockerfile base is pinned by digest (`docker/Dockerfile:13`). *Needs:* an apt snapshot date or exact versions. Choosing them needs network access.
- **P-027, Yandex User-Agent (low).** `crates/yandex/src/http.rs:20` sends `Chrome/108.0.0.0`. *Needs:* a live Yandex check before the User-Agent is changed.

## Code and doc changes

- **DOC-072, measured timings (low).** 2026-12-18: close it with its scope corrected (the figures were removed, not sourced). The cold-read figures that remain unsourced (`crates/catalog/src/deferred_ddl.rs:30`, `crates/README.md:164`) are a new low item. Both figures are gone from the code (94c4dec0): the HDD order speedup (about 3×; `crates/catalog/src/work.rs` now says only "in on-disk order (volume, then MFT record number)") and the 0.8 s pairs pass. The cold-read figures named in the finding were not found in the crates' doc comments. *Needs:* none for the figures; whether DOC-072 closes is the owner's call (decision below).
- **E-063, CUDA error text (low).** `eval/jpeg-decoders/timing.py:28` uses `cuInit: CUDA error (code N)`; `eval/jpeg-decoders/nvjpeg_dll.py:65` uses `<what>: returned an error (code N)`. The duplicate `blocking_sync` functions were merged into `timing.py` (94c4dec0), so `gpu.py` and `nvimgcodec_bench.py` no longer carry the message. The C and C++ macros already match. *Needs:* align the Python messages.
- **N-017, `showAsked`.** Still in `crates/desktop/qml/GalleryPage.qml` (lines 185, 447, 1049); `Main.qml` no longer has it. *Needs:* rename it, or record that the rename covered signals only.
- **Phase 5, stale comment.** Resolved: `crates/cli` was removed (dce78ba0, the headless driver replaced it) with its `report.rs:23–25` comment, and nothing in `crates/driver` mentions a leaked cache. *Needs:* none.
- **`docker/check.py:14`.** Names `missing_tool`, which exists nowhere in the code (the other hit is a test name, `tools/test_pgtools.py:313`). *Needs:* fix the name.
- **Phase 7, characterisation tests.** The thumbs classification tests (`crates/thumbs/src/lib.rs`) and jobs panic tests exist. ExifTool tests exist for a command read up to its marker or timeout, a dead ExifTool replaced, and an ExifTool that exited while idle replaced (`crates/exiftool/src/lib.rs:578`, `:617`, `:637`). No test is named for a broken pipe. *Needs:* add a broken-pipe case, or record that the existing tests cover it.
- **D-061, the shell step.** Implemented only after item 3 above is decided. *Needs:* the `shell_form` change and the three predicates replaced by it.
