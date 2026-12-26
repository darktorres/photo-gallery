# Refactor design: the record and the deviations

Status (2026-11-12, HEAD `898b709`): this file is the design record, rewritten from the code. It replaces the 2026-11-06 version, whose Context described the tree as of 2026-11-02. The status source is the ledger in `d28e2f72^:docs/temp/REFACTOR_PLAN.md` ("Order of work"); where this file and the ledger disagree on status, the ledger wins. Commit hashes cited in the ledger are only reachable by object id: history was squashed into one commit, `88e780b` ("the full history squashed into one commit", 2026-11-06), and `5eb81bc` and `c552170` are not ancestors of `main`.

## 1. Corrected baseline

These facts were checked against the tree at HEAD `898b709` on 2026-11-12, except the counts, sizes and file citations, which were rechecked at HEAD `c1c9014e` on 2026-11-26 (the crate count, the QML line count, the reference-key rows, the fuzz targets and the cited paths and lines). They replace the Context of the old file.

- **Crates.** `members = ["crates/*"]` (the root `Cargo.toml` `[workspace]` table) gives 37 crates. The ledger's S-13.1 row says 24, so it is stale.
- **LTO.** No release LTO is configured. The only explicit `lto = false` is in `[profile.dhat]` (root `Cargo.toml`), the heap profiler's build.
- **Desktop dependencies.** `crates/desktop/Cargo.toml` depends on nine pg crates at runtime: client, log, model, perf, platform, trace, wording, app, render. It also has `pg-testkit` as a dev-dependency. That is ten in all, not eleven. The ledger's S-13.1 claim that the desktop depends only on Qt and `pg-app` is false.
- **Desktop tests.** The desktop sets `doctest = false` only, with no `test = false`. Its tests run in `just test` (`Justfile`).
- **QML.** `crates/desktop/qml/Main.qml` is 898 lines. Its two `Timer`s are presentation only (the lane-row refresh at line 397 and the feature popup's close at line 727); the deadlines are not in QML. The policy is in Rust: `pg_client::controller` has `deadlines`, `input`, `listing`, `panels`, `replay`, `size` and `start` (`crates/client/src/controller/`). `Shell` is `crates/desktop/src/shell.rs`, a QObject created by id in `Main.qml`.
- **The bridge.** Filter and facet queries are not JSON across the bridge. The bridge uses typed invokables (`Shell::save_view(name)`, `apply_view(name) -> bool`, `delete_view`). JSON is parsed only from the command line, in Rust.
- **`#[qenum]`.** Three enums use it: `FacetChoices`, `Filters` and `GalleryModel`, the last holding `MediaKind` (`#[qenum(GalleryModel)]` in `crates/desktop-gallery/src/bridges/gallery_bridge.rs`, and `facet_choices_bridge.rs` and `filters_bridge.rs` in the same folder).
- **Lossy names.** Fixed. Names are `pg_model::name::Name` (exact bytes; WTF-8 on Windows, raw bytes on Unix). The scanner keeps a lone surrogate (`a_listed_name_is_kept_exactly`, `crates/scan/src/lib.rs`). The catalog stores folder paths and file names as BLOBs (`crates/catalog/src/schema.rs`), and `meta.path_rules` is checked on open.
- **The CLI and native paths.** The import, thumbnail, border and crop readers and the lister take `pg_platform::native::NativePath`, not `Vec<u16>`.
- **Reference keys.** `crates/model/tests/reference_keys.tsv` is committed (1934 rows, after its header line; the exact-duplicate rows were removed, RV-0285). Whether its rows were reviewed is not recorded.
- **Screenshots.** `just shots` runs `tools/compare_shots.py` over `tools/shots/` with recorded references. The file `c3f0e6c5:tools/compare-shots.ps1` (before that commit) does not exist.
- **WSL.** Retired (commit `62b4540`). There is no `just wsl-check` recipe, and `62b4540a:tools/wsl-check.sh` and `62b4540a:tools/profiling/wsl-bench.sh` are gone. Linux checks run in the `pg-dev` container (`just check-linux`) and in CI's `linux` job. Ledger rows S-01.3 and S-17.8 describe WSL and are historical.
- **Fuzzing.** `fuzz/` is outside the workspace and has seven targets (containers, metadata, edit, model keys and query JSON, codec transform).

## 2. The design as built

The decisions from the old file, each with its status.

1. **One controller in `pg-client`, built from sub-machines.** Built. `pg_client::controller` has seven sub-modules (see above). Each is pure, takes `now_ms` as an input, and returns commands. Time is an input, not a `std::time` call. The per-crate `clippy.toml` in `crates/wording` bans `Instant`, `SystemTime`, `thread::spawn` and the `std::fs` reads and writes, so the words take time as an input too.
2. **Deadlines.** Built. The core holds one deadline per id (`deadlines.rs`: `ApplyQuery` 300 ms, `Size` 300 ms, `SaveSession` 1 s, `Layout` 50 ms). The desktop drives them with one single-shot `QTimer` in `crates/desktop-shared/cpp/deadline.cpp`.
3. **Data stays with its owner.** Built. `Grid` is a pure `pg-client` struct (`grid.rs`, `layout.rs`), and the Rust struct behind the `GalleryModel` QML type, `GalleryRust`, keeps it (`crates/desktop-gallery/src/bridges/gallery_state.rs`). `Tree` lives in `crates/desktop-library/src/folders.rs` as a `thread_local!`, not as a field of a model struct. No shared core cell was built.
4. **Where the instance lives.** Built as `Shell` on the GUI thread. `pg-app` keeps persistence only, and there is no `pg-app` to `pg-client` edge. Cross-thread results enter through `Shell::post`.
5. **Listing.** Built as `pg_model::view::Listing` (`folder`, `recursive`, `sort`, `query`), renamed from `Place` in S-12.9. The name `Place` no longer exists in the code.
6. **Commands.** Built in two kinds: model commands run in Rust on the data owner; presentation commands are typed `Shell` signals routed by `Connections` handlers.
7. **Typed boundaries.** Built for facets (`pg_client::facets`, the facet index at the boundary), sort (`pg_client::sort`, `sort_choice`; index 0 is ascending by name, the others are descending), viewer codes (`i32` with a test per code), and URLs (`viewedFullUrl` on `GalleryModel`).
8. **Prefs.** Built. `pg_app::store::JsonStore<T>` (load, `.bad` quarantine, temp-and-rename, `serde(default)`). `gallery.json` is the only prefs file; `desktop.json` is no longer read.
9. **Paths.** Built. See the baseline. The planned `Ext::of_name_utf16` is replaced by `Ext::of_name_bytes`, which returns `None` for non-UTF-8 names.
10. **What belongs in QML (F-48).** No component has a facade of its own. The rules, held by review and by the QML lint:
    - A decision about the app's state (what is shown, selected, started, counted or saved) belongs to the Rust object that owns that state, and QML forwards the call or shows what the object reports. The owners are `Shell`, `GalleryModel` (places in the
      grid), `FolderModel` (places in the tree, reveal), `Notices` and `LogModel` (selection), `Filters` (counts), `YandexSearch` (results and preview) and `Library` (folders).
    - A component that only presents (layout, focus, scroll position, animation, opening dialogs) stays in QML.
    - A component takes its values as required properties and reports a change by a signal. It calls no model to make a decision. Where a binding would read a property of a typed model, the window passes the value in, so the QML lint stays clean.
    - Lookups in tables that Rust owns are allowed: `Words` for texts, `KeyMap` for keys.
11. **Localisation.** Built. Fluent (`fluent-bundle` 0.16, `unic-langid`), with `crates/wording/locales/en/*.ftl` and the `Words` facade in QML. `en` is the only shipped locale; `--locale=pseudo` runs the pseudo-locale.
12. **Crate splits.** Built (S-20). The pass crates are split out of `pg-library`. The ledger records one deviation in S-20.3.
13. **Verification.** Built with gaps. `just lint` (includes the wasm32 check of `pg-model` and `pg-client`, machete, ruff, markdownlint, `lint-qml`; `just deny` runs `cargo deny`), `just test`, `just qmltest`, `just shots`, `just perf`, `just fuzz-smoke`. CI is in place but red at `15ca4e1` (S-15).

## 3. Deviations from the old plan

- The controller's tests are split between `crates/client/tests/controller.rs` and the `crates/client/tests/controller/` folder (one file per sub-machine), not one file.
- `Place` was the name in the session and views code until S-12.9 and is `Listing` now.
- The session's last file is its own `session` key in the desktop's settings, not a field of `Place`.
- `pg_catalog::query` does not exist. `from_json` and `to_json` are in `pg-query` (`to_json` and `from_json` in `crates/query/src/lib.rs`).
- The web client's verdict is not recorded in this file. See `WEB_CLIENT.md`.

## 4. Reuse (verified names)

- `pg_model::query` (`Query`, `Sort`, `SortKey`): `crates/model/src/query.rs`.
- `pg_model::view::{Listing, SavedView}`: `crates/model/src/view.rs`.
- `pg_query` (`from_json`, `to_json`): `crates/query/src/lib.rs`.
- `pg_client::{keys, input, grid, layout, facets, sort, tree, controller}`: `crates/client/src/`.
- `Grid::{plan, arrive, release_held, selection_after, placement}` and `layout::neighbor`: `crates/client/src/grid.rs`, `layout.rs`.
- `Tree::{find, reveal}`: `crates/client/src/tree.rs`. (`row_of_path` does not exist.)
- `pg_app::store::JsonStore<T>`: `crates/app/src/store.rs`.
- `pg_app::yandex::{Source, replay}`: the Yandex source seam and the offline replay, `crates/app/src/yandex/`.
- `pg_client::viewport`: `crates/client/src/viewport.rs`. (The desktop's `ViewportRust` is `crates/desktop-gallery/src/bridges/viewport_state.rs`.)
- `pg_testkit`: `crates/testkit/src/lib.rs`.
- `PG_CATALOG_DIR` and `PG_PREFS`: named in `crates/env/src/lib.rs`, resolved in `crates/library/src/layout.rs`.
- `catalog::rebuild`: `crates/catalog/src/rebuild.rs` (`pub(crate)`; there is no CLI command).
- `tools/profiling/synthetic_library.py`, the screenshot harness in `tools/shots/`, `tools/perf_check.py`, `tools/lint_qml.py`, `tools/qmltest.py`.

Not in the code, so not reusable: `command_line::value`, `Tree::row_of_path`, `62b4540a:tools/wsl-check.sh`, `62b4540a:tools/profiling/wsl-bench.sh`, and the key-check pattern once cited in `crates/catalog/src/lib.rs` (that file is 72 lines, so the old cite was past its end).

## 5. Verification

The state in sections 1 to 4 was checked on 2026-11-12 by reading the code and the ledger, not by running the builds. Four independent reviews (QML and `Main.qml`, Rust names and paths, build and CI, and design, spikes and ledger) each checked their scope against HEAD `898b709`, and the line counts and the squash were spot-checked by hand. Spike results S8 to S13 cannot be re-run from the repository: their commits are unreachable and the spike branch is gone. They are recorded in the ledger.

## 6. Risks (current)

1. **CI is red at `15ca4e1`** (S-15). A Windows test on crop borders and Linux `cargo doc` links. Until a green run, the S-15 claim "CI passes" is not true.
2. **Measurement** (S-13.5, S-16). The LTO and inlining decisions and the `round_done` stage are unmeasured.
3. **Web stack.** Undecided. The desktop plan does not depend on it, and the code keeps `pg-model` and `pg-client` wasm32-clean.
