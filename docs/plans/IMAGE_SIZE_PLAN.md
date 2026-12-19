# Make "image size unknown" a real type: `Size`, `Option<Size>`, and one named layout policy

> Record: content as of commit `62546504`, 2026-11-29.

2026-12-18: 333 commits lie between that commit and HEAD (`git rev-list --count 62546504..HEAD`), including the desktop crate split (`1aa9ab10`). The line references below are as of `62546504` and have moved; nothing in the plan is built yet (no `crates/model/src/dimensions.rs`; `Entry` still has `width`/`height` as `u32`).

## Context

A file's width/height are only known after the import reads its header. Today "no size yet" is encoded as numbers
that look like measurements, and each layer invents its own default:

- SQL read: `coalesce(a.width, 0), coalesce(a.height, 0)` (`crates/catalog/src/browse/read/grid.rs:26`). A failed
  analysis (the `a.error IS NULL` join, line 60) reads the same as "not imported yet".
- Model: `Entry.width/height: u32`, 0 = unknown (`crates/model/src/grid.rs:42,44`); `Entry::aspect()` returns 1.0
  (`:179`), `shown_size()` returns (0, 0) (`:174`); only the private `stored_size()` already returns `Option` (`:219`).
- Layout: `clamp_aspect` maps non-finite to 1.0 (`crates/client/src/layout.rs:25`); `Grid::placement`
  (`crates/client/src/grid.rs:288`) and `GalleryModel::aspect` (`crates/desktop-gallery/src/gallery/items.rs:71`) default a
  missing entry to 1.0; `image_aspect` (`items.rs:48`) uses a slightly different rule (w == 0 and h > 0 gives 0.0);
  the layout proptest feeds 0/NaN/inf aspects because the API takes raw `f64` (`layout.rs:248-260`).
- QML: `shownImageAspects[index] ?? 1`, `shownAspects[index] ?? 1` (`crates/desktop-gallery/qml/GridRow.qml:273-274`); `Viewer.qml:89`,
  `MediaView.qml:52` and Rust `crates/client/src/viewport.rs:90` test `fw > 0 && fh > 0`; `pg_wording::info(path, (u32,u32), ..)`
  tests `w > 0` for "not imported" (`crates/wording/src/lib.rs:283-291`).
- Yandex panel: `Hit.size` is `Option<(u32, u32)>` (`crates/app/src/yandex.rs:221`) but `hit_aspect` flattens it to
  1.0 and `hit_size` to (0, 0) (now `crates/desktop-search/src/yandex.rs`: `hit_aspect` at `:165`, `hit_size` at `:173`).
- Change detection: `turned.reshaped |= fresh.aspect() != entry.aspect()` (`crates/client/src/grid.rs:636`).

The codebase already models unknowns properly elsewhere (`Borders::Unknown`, `Entry::NO_DURATION`/`duration_ms()`,
`stored_size() -> Option`). Size is the odd one out. The SQL shape filter and sorts (`crates/query/src/lib.rs`) are
already correct: a NULL width gives NULL conditions, so unimported files match no shape and sort last.

`docs/plans/VALUE_PROVENANCE_PLAN.md` Phase 1 already specifies `Size { width: NonZeroU32, height: NonZeroU32 }` for
`Analysis`, the video facts, pg-codec's `Info`/`Dims`/`animation::Frame` and the Yandex sizes, with `Entry` holding
`Option<Size>` (8 bytes through the niche). It does not cover the layout/display side. This change = that `Size`
work (with its name) + the layout/display work Phase 1 lacks.

## Decisions (made with the user)

1. Goal: the MOST proper design; churn across crates is not a concern.
2. Scope: the whole of Phase 1's `Size` (Entry, Analysis, pg-codec, pg-video, pg-container where it produces sizes,
   pg-yandex) AND the layout/display chain (client layout, desktop, QML, wording, viewport).
3. An unknown aspect is never a number, anywhere (user, after the first draft). The layout takes `Option<Aspect>` and
   places an unsized cell with an explicit placeholder rule: a square tile as wide as its row is high. That is
   geometry the layout decides, not an aspect it fabricates, so nothing visible changes today, and a better look later
   (a different tile rule) touches only that rule. No `UNKNOWN_ASPECT` constant, no `f64` standing for "unknown".
4. SQL is left to Phase 5 (STRICT tables, `width/height BETWEEN 1 AND 4294967295`, row-shape CHECKs). No schema or
   catalog-version change here. Consequence: the catalog read builds `Size` from the stored columns and, for a
   zero or half-filled pair (the writers cannot produce one, SQL does not yet forbid it), returns
   `rusqlite::Error::IntegralValueOutOfRange` and never repairs or reads it as unknown. NULL/NULL is `None`.

Rule for what takes `Size`: anything that is a FILE'S measured or stated pixel size takes `Size`, wherever it
travels: `Detection.width/height`, `FileBorders`, `CropSource`, `Probe`, `Info.full_*`, `Dims`, `animation::Frame`,
`Shown.full` (`render/src/display.rs:83`), `edit::crop`/`cut` and `encode::size`/`cropped` image arguments, the image
arguments of `MinSize::fit_scale` (unguarded division today, `decode.rs:87`) and `jpeg_scale_denom*`
(`model/src/analysis.rs:176,183`; the golden CSV keeps its usize rows, the test converts), `Sink::present(width,
height)`, `Label::suffix`, `Picture/Fetched/Measured.size`, `store_borders`, `wording::info`, the viewport.
Only true buffers and requests stay raw: `Rgb { width, height: usize }` and scratch buffers (a 0x0 `Rgb` is the normal
empty buffer), resize targets/outputs and their `.max(1)` floors, and `MinSize`/`View` request boxes.
There is no "0 means unknown" left at the Qt boundary either: section E adds explicit `sized` flags.

Name: the type is `Size` as VALUE_PROVENANCE_PLAN Phase 1 names it, in `pg_model::dimensions`. It collides in name
(not in path) with `pg_render::player::Size { Native, Height }` and `SortKey::Size`; keep `Size` unless the user
prefers another name.

Corrections from the producer inventory: pg-metadata has no size fields; `VideoFacts` has none (a video's size is in
`Analysis`); pg-yandex parses no sizes; pg-container has only the GIF `u16` rectangle and `vp8x_with_canvas`.
Existing zero guards that become `Size` constructors: `video/src/lib.rs:145,329`, `codec/rewrite/op.rs:25`,
`codec/rewrite/bmp.rs:23`, `codec/rewrite/gif.rs:17,93`, `edit/src/crop.rs:36,50,86` (`l + r < width`, unchecked u32
add today). Resize `.max(1)` floors stay (outputs, not file sizes).

Same disease, deliberately NOT in this change (separate Phase 1/3 types, to do next): `coalesce(a.frames, 1)` and
`coalesce(a.orientation, 1)` in the same `entry_columns!`, and `coalesce(a.exif_orientation, a.orientation, 1)` (`crates/catalog/src/browse/read/grid.rs:29`, which the lists at line 209 also leave out) (an unknown frame count/orientation read as a plausible
value), and `Entry::NO_DURATION` (`u32::MAX`). `Frames`, `DurationMs`/`PosterMs` and `Orientation` own those.

Out of scope: when the import publishes `imported` (grid reload timing), the thumbnail passes, distinguishing "not
imported yet" from "analysis failed" in `Entry` (both `None`; the failed state is drawn from the ledger), Phase 1's
`Frames`, `DurationMs`/`PosterMs` and `jpeg_quality` items, and all other Phase 2-6 work.

## Heads-up before implementing

- Another session may work in this checkout on the Yandex panel. During planning, `crates/desktop-search/src/yandex.rs` (before the split, `1aa9ab10`, `crates/desktop/src/yandex.rs`) and
  `crates/desktop-search/src/bridges/yandex_state.rs` had uncommitted changes this session did not make; they were committed as `9e3078ca`.
  Section E's Yandex-panel edits touch those files. Before editing, run `git status` and read the current state of the
  files; if they are modified, confirm with the user first, and never overwrite or revert another session's work.
  Line numbers in this plan for those files may have moved.
- Repo conventions to follow: no new git branches (work on the checked-out branch); file edits by Edit/Write, not
  scripts; completed plans are deleted or updated in a commit of their own (see `89bd8f23`, `4a01fa73`).

## Design

### A. The types (`pg-model`, no_std, wasm-safe)

New `crates/model/src/dimensions.rs` (named apart from `size.rs`, which holds the UI's `RowHeight`/`ThumbHeight`):

- `Size { width: NonZeroU32, height: NonZeroU32 }`, `Copy`, `PartialEq`, `Eq`, `Debug`. `Size::new(w: u32, h: u32) ->
  Option<Size>` (zero is not a size), `TryFrom<(u32, u32)>`, `width()`/`height() -> u32`, `transposed()`,
  `aspect() -> Aspect`, `pixels() -> u64` (megapixel math), `Display` as `W×H` for the status line.
  `oriented(self, orientation: Orientation) -> Size` (and a `Turns` variant) replaces the hand-written
  `if swaps_axes() { (h, w) } else { (w, h) }` copies: `crates/codec/src/decode.rs:39-40` (`Info::upright`),
  `crates/analysis/src/analyze.rs:264` and `:349`, `crates/video/src/lib.rs:150` and `:338`, `crates/catalog/src/lookup.rs:241`
  (`crop_source`, whose `CropSource.width/height` become a `Size`), `Entry::shown_size`/`stored_size`
  (`model/src/grid.rs:175,221`).
- `Aspect`: a validated width ÷ height (finite, > 0). Built only from a `Size` (`Size::aspect`), never from a
  raw float, so 0/NaN/inf aspects are unrepresentable. `get() -> f64`; `PartialEq`.
- `specta`/serde derives only if the producer types need them (check `Analysis` and the `specta` feature).

### B. `Entry` and the catalog read

- `Entry.width/height` -> `size: Option<Size>`. `Option<Size>` is 8 bytes, so the `size_of::<Entry>() == 64`
  assertion (`grid.rs:54`) does not hold at 64: `Entry` is 80 bytes now (`crates/model/src/grid.rs:76`), so that assertion and its comment need updating.
- `shown_size() -> Option<Size>` (transposed for pending quarter turns), `aspect() -> Option<Aspect>`,
  `stored_size()` built on `size` (keeps the orientation transpose). `content/shown_cut/side_line/shown` keep working
  through it.
- `entry_columns!`/`entry_from_row` (`crates/catalog/src/browse/read/grid.rs:24,96`): drop `coalesce(.., 0)` on the two
  columns, read `Option<u32>` x2, map `(None, None) -> None`, `(Some, Some) -> Size::new` (zero -> error), a half
  pair -> `IntegralValueOutOfRange`. Other readers: `crates/catalog/src/inbox.rs:239,252` (build `InboxEntry`, imported as `Entry`; not a size reader),
  `lookup.rs:222` (`crop_source`), `borders.rs:48`, `queue.rs:393` (turn swap, SQL-side), `sql.rs:51`
  (`has_borders!`, SQL-side, unchanged).

### C. Producers (Phase 1's `Size`)

- `Analysis.width/height` (`crates/model/src/analysis.rs:56-58`) -> `size: Size`; the writer
  (`crates/catalog/src/writers.rs:1043-1044`) stores `size.width()/height()`.
- `pg-codec` `Info.full_width/full_height`, `Dims`, `animation::Frame` size -> `Size`.
- `pg-video` probe (refuses zero today, `crates/video/src/lib.rs:145` and `:329`) returns `Size`; `display_width`/aspect math over `Size`.
- `pg-container` (its only internal dependency is pg-model, `crates/container/Cargo.toml`, so the plan's "no pg-model" premise is out of date): it holds few sizes. `GifImage`
  `width/height: u16` (`lib.rs:912,914`, read at `:1048`, zero possible) becomes a checked frame rectangle
  (`NonZeroU16` sides, the Phase 4 table's "checked GIF frame rectangle"); `vp8x_with_canvas(fields, width, height)`
  (`lib.rs:758`, documented "each at least 1") takes `NonZeroU32`. Callers in pg-codec/pg-analysis convert to
  `Size` at the boundary.
- Yandex: `crates/yandex` (pg-yandex) holds no sizes today (`OtherSize` is `{ group, url }`, its stated sizes are
  deliberately not read: `parse.rs:106`, `types.rs:54`), so there is nothing to convert there; the Phase 1 bullet
  describes a size it does not parse. The sizes are the app's: `Hit.size`, `Measured.size`, `Picture.size`,
  `Poll::sized` (`crates/app/src/yandex.rs:193`, `yandex/images.rs:120`) -> `Option<Size>` (a decoded size of zero
  is `None`). `store_borders(size)` (`writers.rs:843`) takes `Size`.

Known footprint (from reading): `Analysis` is constructed in 5 files (`crates/analysis/src/analyze.rs`,
`crates/bench/benches/ir/linux.rs`, `crates/catalog/src/test_support.rs`, `crates/catalog/src/writers.rs`,
`crates/model/src/analysis.rs`); `analyze.rs:121-122` takes `dims.width/height` from `Decoder::dimensions`
(`codec/src/decode.rs:186-199`, returning `Dims`); `FileBorders { width, height }` (`analyze.rs:189-193`),
`Probe.width/height` (`video/src/lib.rs:54-56`, `display_width` at `:104` already floors at 1) and `CropSource` carry
raw sizes; `render/src/display.rs:89` (`Shown.full`) reads `Info.full_*`. Beyond this list the refactor is
compiler-led: change the producer types first and fix every error the compiler reports, bottom-up in the order below.
Zero guards such as `video` `.max(1)`, `Probe`'s refusals and `MIN_SIDE` comparisons (`analyze.rs:162`,
`catalog/src/sql.rs:50`, `driver/src/borders.rs:37`) become `Size` constructors or compare through `Size`.

### D. Layout (`pg_client::layout`, no_std/wasm-safe)

- The layout's item is `Option<Aspect>` (`None` = no size yet). Unknown never becomes a float on the way in.
  `clamp_aspect(f64)` and its non-finite branch go (unrepresentable); a known aspect is clamped to 1:20-20:1 by
  `Aspect::clamped()`.
- What the layout produces per cell is its WIDTH IN ROW HEIGHTS (`Width`, a layout fact, not an image aspect):
  `Some(a) -> a.clamped()`; `None -> the placeholder rule` (a tile as wide as its row is high: one named function
  `placeholder_width()`, documented as geometry). `justify_into`/`greedy` count known aspects by sum and unsized
  cells by count (each contributes the placeholder width), so no fake aspect exists inside the algorithm either.
  `frames(&[Option<Aspect>], ..)`, `Placement { width_of: Fn(usize) -> Width }`; an index past the list is a typed
  `None`, not a bare `1.0`.
- `Grid::placement` (`crates/client/src/grid.rs:288`) and `Grid::plan` (`crates/client/src/grid.rs:309`) pass `Entry::aspect()` straight through.
- `turned.reshaped` (`crates/client/src/grid.rs:636`): compares `Option<Aspect>`, so unknown -> measured 1:1 counts as a reshape (it IS
  a change: the cell stops being a placeholder). The cost is one extra relayout in that case.
- The proptest strategy and `crates/client/tests/laws.rs` generate `Size`s (including extreme ratios like 1 x u32::MAX
  and u32::MAX x 1) instead of raw floats.

### E. Desktop, QML, wording, viewport

- `crates/desktop-gallery/src/gallery/items.rs`: the aspect roles change meaning. `ROLE_ASPECTS` becomes the cell's laid-out
  width in row heights (from the layout, never an image aspect). `ROLE_IMAGE_ASPECTS` is only meaningful when the
  new `ROLE_SIZED` bool (`itemSized`) is true, derived from `Entry::aspect().is_some()`; its different rule
  (`h > 0`) goes. `full_width/full_height` no
  longer encode unknown as 0: the gallery state gains an explicit `viewedSized: bool` beside `viewedFullWidth/Height`
  (`gallery_state.rs:47-48,114-115`, `gallery_bridge.rs:80-82`, `model.rs:407-410`), and the ints are only read when it
  is true; `items.rs:234` passes `Option<Size>` to wording.
- QML: the two `?? 1` in `crates/desktop-gallery/qml/GridRow.qml:273-274` go. `GridCell.qml:71` takes `itemWidth` (width in row heights) and
  `itemSized`; a cell whose entry has not arrived (list shorter than `index`, a transient) is not shown instead of
  being given a default; the borders overlay (`GridCell.qml:233-235`) draws only when `itemSized`. `GridCell.qml:90`
  comment reworded. QML tests that pass explicit aspects (`tst_gridcell_animation/fade/warning.qml`,
  `tst_gridrow.qml:64-65,345-348`) pass the new properties. `Viewer.qml:44-45,78,243,258,479-480` and `MediaView.qml:36,81-87` test `sized` instead of
  `fw > 0 && fh > 0`; `viewport.rs:90` likewise through `Option<Size>`. QML tests and stubs are updated to match
  (`tests/qml/stubs/pg/gallery/GalleryModel.qml:20-21` gets `viewedSized`, `tst_media_view.qml:75-88` sets it false
  instead of `fw: 0, fh: 0`).
- `pg_wording::info` takes `Option<Size>` (`crates/wording/src/lib.rs:283-291`; test at `:1342`).
- `pg_client::viewport` (`crates/client/src/viewport.rs:37-38` for `fw`/`fh`, `:89-96` for `zoomable`/`fit_zoom`, `:135`): `set_media` takes `Option<Size>`; `zoomable`/`fit_zoom` match on
  it; `crates/desktop-gallery/src/viewport.rs:56` builds `Option<Size>` from the QML ints and the `viewedSized` flag.
- `crates/driver/src/borders.rs:27-62` (`serve`, the border wire; the `[0, 0, w, h]` pass-through is at `:60`): a zero width or height read from the stream is an error,
  not passed through as `[0, 0, w, h]`; the dimensions become a `Size` where they are read.
- Yandex: `hit_aspect` -> `Option<Aspect>` from `hit.size`; `layout::frames(&[Option<Aspect>], ..)`. The Yandex
  roles/properties (`ROLE_IMAGE_WIDTH/HEIGHT`, `previewWidth/Height`) gain an explicit `sized` counterpart;
  `crates/desktop-search/qml/ResultTile.qml:162` and `YandexPanel.qml:469` test it instead of `> 0`; `hit_size` no longer returns (0, 0).

### F. Docs

- Reword the "0 until imported / 1 before the import" comments: `model/grid.rs:24,92,97`, `items.rs:46,119`,
  `desktop/yandex.rs:8,84`, `GridCell.qml:116`, `Viewer.qml:43`, `MediaView.qml:81`, `client/grid.rs:261`,
  `client/layout.rs:248-249`.
- `docs/plans/VALUE_PROVENANCE_PLAN.md` Phase 1: record that the `Size` item (and `Entry` holding `Option<Size>`)
  landed, with the name and module (follow how other plans are closed out in git history).
- `docs/webclient/WEB_CLIENT_DESIGN.md:516,1312` and `WEB_CLIENT_RECONCILED.md:879,933`: the wire still carries
  `u32 w, u32 h` with 0 = unknown; reword "1.0 when either is 0" to the placeholder rule (an unsized cell is a tile as wide as its row is high; it has no aspect) and fix the
  stale line references (`grid.rs:98-101` (those lines are now `crates/model/src/grid.rs:173-182`), `layout.rs:25-27` (still `clamp_aspect`)). `docs/plans/IMPORT_READS_PLAN.md:20` likewise.

## Pending (not done by this change)

Found by grepping and reading `docs/plans/`, not by reading every plan in full: "not planned" means nothing found.
The original complaint (the grid showing placeholders for folders that are already imported) is withdrawn: the user
checked and the app already shows the proper grid for an imported folder, so no reload-timing change belongs here.

### Already planned elsewhere (do not duplicate; keep this change compatible)

- SQL CHECKs and `STRICT` tables for `analysis.width/height` (`BETWEEN 1 AND 4294967295`, row-shape CHECKs):
  `docs/plans/VALUE_PROVENANCE_PLAN.md` Phase 5. Until then the catalog can hold a zero or half pair; the typed read
  errors on it and never repairs it.
- `Frames` and `Orientation` types, and the `coalesce(a.frames, 1)` / `coalesce(a.orientation, 1)` reads in
  `entry_columns!` that turn unknown into a plausible value: Phase 1 (`Frames`) and Phase 3 (`Orientation`); Phase 5
  already names `entry_from_row` reading orientation 9 as upright as something to stop. Do these next.
- `Entry::NO_DURATION` (`u32::MAX`) sentinel: Phase 1 (`DurationMs`, stored as `!ms` in a `NonZeroU32`) and
  `docs/plans/SECURITY_HARDENING_FIXES.md` item 8 (unknown is `None` from `probe`).
- `Detection::cut` unchecked `width - r`: Phase 4 (`ContentBox`).
- `qt_int` silently saturating at `i32::MAX`: `docs/plans/TYPE_MISMATCH_VALIDATION.md` rule 6 (a width or height above
  `i32::MAX` becomes unknown plus a notice) and `docs/plans/BOUNDED_MEMORY_PLAN.md` step 7.9 (deletes `qt_int`).
- Shape filter and sorts ignoring pending turns: deliberate, documented in `docs/plans/DECODE_ONCE_PLAN.md:891`
  (sort keys are the SQL value, never the `Entry` field). Nothing to do.

### Not planned anywhere found (decide separately)

- The placeholder look (today a tile as wide as its row is high): the user's call; one rule in the layout.
- `Entry` cannot tell "not imported yet" from "analysis failed" (both `None`, the `a.error IS NULL` join hides the
  failure; the ledger carries it).
- The web-client wire (`docs/webclient/WEB_CLIENT_DESIGN.md:1312`, `WEB_CLIENT_RECONCILED.md:879`) still encodes an
  unknown size as `u32 0, u32 0`; this change only rewords the docs.
- Test fixtures keep raw numbers: `pg_codec::fixtures` builders take `w: u32, h: u32` (about 14 signatures, many
  call sites), `catalog::fixture::analysis_sizes`/`MediaRow` use raw tuples and `i64`, `pg_testkit` helpers take
  `usize` and have no `pg-model` dependency.
- The bare 1:20-20:1 limits in `Aspect::clamped` are magic numbers; name them.
- The `Size` name collides with `pg_render::player::Size` and `SortKey::Size` (kept because VALUE_PROVENANCE_PLAN names
  it); revisit if it causes confusion.
- The SQL `width = height, height = width` swap (`queue.rs:393`) and `coalesce(?6, width)` in `store_borders`
  (`writers.rs:1452`) stay raw SQL; inherent to the stored columns, low value to change.
- The cxx-qt properties still hold some integer when `sized` is false (ignored by contract, not by type).

### Conflict to resolve: how an absent size crosses the Qt boundary

This plan adds an explicit `sized` flag (`viewedSized`, `itemSized`, the Yandex counterpart). Two other plans differ:
`TYPE_MISMATCH_VALIDATION.md` rule 6 says an oversized size becomes "unknown (0, the none value the UI already shows)";
`docs/plans/QT_SENTINEL_SWEEP.md` (status: not started) covers `-1`/`-1.0` sentinels at the boundary, measured that a
typed `int` QML property throws on `undefined` while a `QVariant` property carries `undefined`/`null`, and decides
"absent values are checked in Rust before a typed `int` receiver". Recommendation (kept in this plan): the explicit
flag, since it works with typed `int` properties and follows "unknown is not a number". Follow-up: update rule 6 of
`TYPE_MISMATCH_VALIDATION.md` so an oversized size sets `sized` to false instead of 0, and list the size properties
among `QT_SENTINEL_SWEEP.md`'s sites.

## Order of work (compiler-led, bottom-up; validation batched at the end per the repo's workflow)

1. `pg-model`: `dimensions.rs` (+ unit tests), `Entry`, `Analysis`.
2. Producers: `pg-container` (NonZero pairs) -> `pg-codec` -> `pg-video` -> `pg-metadata`/`pg-analysis` -> render, thumbs,
   borders, crop, edit, dedup consumers.
3. `pg-yandex` + `pg-app` Yandex types.
4. `pg-catalog`: writers, read, fixtures, tests.
5. `pg-client` (layout, grid, viewport), `pg-wording`.
6. `pg-desktop` (Rust; since `1aa9ab10` the code is in `pg-desktop-gallery` and `pg-desktop-search`), then QML + QML tests, then docs.

## Tests

- Update the pins: `crates/catalog/src/browse/read/tests.rs:1204` (`((0, 0), 1.0)` -> `(None, None)`), `crates/desktop-search/src/yandex.rs:851-853`,
  `crates/wording/src/lib.rs:1342`, the layout tests/properties and `laws.rs`, `crates/client/src/grid.rs:729` (`fn entry`) and
  `tests/grid_laws.rs:12` builders, `catalog/browse/read/tests.rs:88`, `catalog/fixture/raw.rs:241`
  (`AnalysisRow` keeps `Option<i64>` as the raw row), plus every test constructing `Analysis`/codec `Info` (counts
  per crate in the inventory).
- New: `Size::new` rejects 0 and `TryFrom` agrees; `Size`/`Aspect` properties (aspect finite and positive, transposed
  twice is identity, `Option<Size>` is 8 bytes); `Entry` with `size: None` has `aspect() == None`; layout laws: an unsized cell is `placeholder_width()` row heights
  wide and a row of unsized cells fills the width like a row of 1:1 knowns (the visible behaviour is unchanged), rows
  never exceed the width, an unsized cell is never given an aspect; reshape `None -> Some(1:1)` IS a reshape,
  `Some -> Some` and `None -> None` are not; catalog read: NULL/NULL -> `None`, a seeded zero
  or half pair -> an error (not a repaired value); viewport/wording with `None`.

## Verification

- Native Windows (memory: not Docker/WSL; batch cargo check/test after all edits, not after each): `cargo check` the
  workspace, then `cargo test` for `pg-model`, `pg-container`, `pg-codec`, `pg-video`, `pg-analysis`, `pg-catalog`,
  `pg-client`, `pg-wording`, `pg-app`, `pg-yandex`, `pg-library`, then the Rust tests of `pg-desktop-gallery` and `pg-desktop-search` (formerly `pg-desktop`) and the QML tests (under `crates/desktop/tests/qml`) with
  `QT_QPA_PLATFORM=offscreen` against the existing Qt build (no Qt rebuild). The wasm32 build of `pg-model`/`pg-client`
  (`just lint`, `crates/README.md:299`) must still pass: no `std` in the new module.
- Behaviour: no visible change. The `Grid` layouts in the client tests are identical before and after for lists with
  unknown entries; the QML grid tests pass unchanged.
- Never run `gallery.exe` on `D:/PhotoGallery`; any manual run uses `PG_HOME`/`PG_CATALOG_DIR`/`PG_PREFS` on a scratch
  copy. Image fixtures are synthetic (`pg_codec::fixtures`) or the ExifTool clone's `t/images`.
- Grep for leftovers: no `coalesce(a.width`, `map_or(1.0`, `?? 1` aspect defaults, `w > 0 && h > 0` size guards, or
  raw `(u32, u32)` size tuples in the touched crates.
