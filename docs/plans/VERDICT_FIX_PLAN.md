# Plan: verdict and fix flag, separate from the star rating (catalog only; 5 stars = favorite)

> Record: content as of commit `f3c8ba12`, 2026-12-05.

Design, not built: nothing here is in the code yet. Decisions marked "decided with the user" are the user's own.

## Context

The gallery reuses the 0-5 star field for other meanings, as ImageRater did: 1 reject, 2 maybe, 3 fix, 4 accepted, 5 favorite. `pg_wording::RATING_SYMBOLS = ["☆","❌","❔","🔨","✔️","⭐"]`
(`crates/wording/src/lib.rs:39`) shows it, and the rating filter, the keys and the `XMP:Rating` write-back all treat 1-5 as stars, so other programs read a "reject" as one star. Not every format can
embed metadata, so the new values stay in the catalog, which is already the source of truth for ratings.

Terms: **R4/R6** are rules in `docs/plans/GUI_THREAD_PLAN.md` (R4: a rating or mark write does not re-list the grid; R6: edits coalesce into one write per item). **Decision 4** is "same-name reuse
inherits the rating", recorded in `docs/plans/OPEN_ITEMS.md`.

## Outcome (decided with the user)

Three independent axes per file.

- **Stars** 1-5 mean quality only (0 is unrated), and **5 stars is the favorite**. The `Rating` type, the rating filter and the `XMP:Rating` write-back do not change, so favorites still reach the files
  and other programs. There is no separate favorite filter. Existing ratings are NOT converted: old rejects, maybes, fixes and accepted photos read as 1-4 stars and are no longer hidden.
- **Verdict**: none / reject / maybe / pick, mutually exclusive. Catalog only, never written to a file.
- **Fix**: an independent boolean "needs work" mark (old 3, 🔨). Catalog only. Turns and border marks stay their own data.
- **Keys** (for now), in the grid and the viewer: `P` pick, `X` reject, `Q` maybe, `U` clear the verdict, `E` toggle fix. Digits 0-5 still rate. In the viewer Up and Down (and the touch swipes up and
  down, `Viewer.qml:390-408`), formerly rate 4 and rate 1, become pick and reject, so quick culling keeps working.
- **Advancing:** in the viewer only pick, reject, maybe and the fix toggle move on to the next file. Ratings and clears (`U`) do not.
- **Rejects are hidden by default**: the grid, facet counts and filters leave them out unless `Query.hide_rejected` is turned off (choosing the Reject chip, or "show rejected too", lists them). A
  reject never deletes or moves a file.
- Design philosophy: the MOST proper design; churn across crates is acceptable. The design follows `ratings` for the verdict and `border_marks` for the flag.
- Supersedes the none/pick/reject proposal in `docs/plans/LIBRARY_FEATURES_PLAN.md` §3.5, adding maybe and fix.
- "Hidden" has stated exceptions (Step 6.6, Known consequences): folder-tree counts stay totals, the Duplicates filter still counts a rejected partner, and a rejected cell stays (dimmed) until the next reload.

## Order of work (every step depends only on earlier ones)

0 symbols (none) → 1 model → 2 catalog (needs 1) → 3 entry plumbing (1, 2) → 4a hint refactor (none beyond the existing code) → 4b rating no longer advances → 4c verdict/fix commands (1, 2, 4a) → 4d QML UI and the Up/Down
remap (3, 4c) → 5 search/filter/facets/sort (1, 2) → 6.1 the field and the hide clause (5) → 6.2 successor rule → 6.3 `ShowRejected` (6.1) → 6.4 hidden count, `ListedGrid` plumbing and display (6.1, 6.3) → 6.5 reload when a
rejected file leaves the list (4c, 6.2, 6.4) → 7 wording, docs, bench (all). Forward mentions in the text ("comes in 6.1", "owned by 6.4") name where a piece lands, not something the earlier step needs.

## Working rules for the implementation

- Native Windows, plain `cargo` from PowerShell; set no `PG_QT_DIR`/`QT_DIR`/PATH. Work on the checked-out branch; create no branch; push nothing; **commit nothing unless asked** (if asked, one commit per step,
  short sentence messages).
- **Batch validation:** make all the edits, then one `cargo check`, then one test run. Each unit below is written so that it would pass `cargo check -p <its crates>` alone, which is what makes a failed
  batch bisectable. Run no `lint`/`check-linux` unasked. Use Edit/Write for edits, not scripts.
- Runtime checks only with a scratch `PG_HOME`, `PG_CATALOG_DIR`, `PG_PREFS` and a synthetic library, never `D:/PhotoGallery`; app/QML checks with `QT_QPA_PLATFORM=offscreen`.
- Package names are hyphenated (`pg-model`, `pg-catalog`, `pg-query`, `pg-client`, `pg-wording`, `pg-desktop-shared`, `pg-desktop-core`, ...). `just test`, `just qmltest`, `just lint` need `PG_QT_DIR` from `.env`;
  `just test` also passes `--features pg-driver/fault`.
- Lints the new code must satisfy (CI `tools/lint.py`): `cargo fmt` (width 120), clippy `-D warnings` with the workspace lints (`unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `as_conversions`,
  `cast_*`, `print_*` denied; `missing_docs` on every new `pub` item; `unreachable_pub`; `allow_attributes` so use `#[expect(…, reason)]`), `collapsible_if` under edition 2024 (write `if let … && cond`; let-chains
  are in use, e.g. `app/src/inbox.rs:326`), `HashMap`/`HashSet` banned by `clippy.toml`, `cargo doc -D warnings`, `cargo machete`, `boundaries.py`, `check_feature_coverage.py`, `check_doc_refs.py`, markdownlint, QML lint
  (any warning fails), and the wasm check `cargo check -p pg-model -p pg-client --target wasm32-unknown-unknown`. Toolchain `nightly-2026-11-26`, edition 2024, `rust-version = "1.89"`; no `pedantic` group.

## Design rules that cut across the steps

1. **Verdict semantics.** `Verdict { Reject = 1, Maybe = 2, Pick = 3 }`, none is `Option::None`. Setting is absolute and idempotent (`P` on a pick changes and stamps nothing). Clearing deletes the row. A lit
   verdict button clears on click (the mouse path to a clear).
2. **Advancing in the viewer.** `P`, `X`, `Q`, Up, Down, the swipes, the unlit buttons and `E` command the edit and then show the next file (none on the last picture, as `viewer_step` does). A rating, `U` and a
   click on a lit button stay on the file (a clear that moved on could not undo the last action). A failed write leaves the item unchanged and the viewer still advances. This removes `Event::RateInViewer`
   (`client/src/controller.rs:127,421-428`): the viewer rates through `Event::Rate`.
3. **The hide rule lives in `condition_without`** (`query/src/lib.rs:212`; called by `facets.rs:29-32` and, through the wrapper `condition` (:207), by `browse/read/grid.rs:157`). While `hides_rejected()` holds
   (rule 4) and the skip is not `Counted::Verdicts`, it adds `v.verdict IS NOT 1` (the 1 a literal, so the `params` assertions at `query/src/lib.rs:680-681,780` hold).
   - **It reads the `v` that `FILE_JOINS` already joins, never a correlated `NOT EXISTS`**: SQLite does not share a correlated subquery between the one-pass facet's `sum(CASE …)` terms, and the hide goes into
     8 of them (3 condition terms, 5 border terms; the 4 verdict chips skip it). Measured in SQLite 3.54.1 over 1M links (simplified schema, indicative): no hide 0.73 s, 8 terms with `NOT EXISTS` 2.8 s, 12 terms 5.2 s,
     8 terms with `v.verdict IS NOT 1` 0.54 s. `IS NOT`/`IS NULL` do not reject the NULL rows of a `LEFT JOIN`, so they cannot turn it into an inner join.
   - `Unjudged` is `v.file_id IS NULL`. A chosen verdict and the fix filter are `EXISTS`/`NOT EXISTS` subqueries on the aliases `vf` and `xf` (never `v`/`x`, which would shadow the outer ones). Fix `Some(true)` is
     `EXISTS`, `Some(false)` is `NOT EXISTS` (not `border_marked`'s meaning of `Some(false)`). Never `v.verdict IN (?)` or `x.file_id IS NOT NULL` in a `WHERE`: null-rejecting, so SQLite may turn the `LEFT JOIN` into
     an inner join and add a `TEMP B-TREE`. `x` only feeds the `Entry` column.
   - One guard, `if query.hides_rejected() && skip != Some(Counted::Verdicts)`, outside the Types, Exts and Borders guards, so those skips keep the hide (a chip's count then matches the list). `Counted::Verdicts`
     also skips the verdict-filter clause. `Counted` is only compared, so the new variant needs no other edit.
   - Every caller has `f` and `v` through `FILE_JOINS` (`grid_sql`, the one-pass facets, the oracle `facets_by_statements`; `keyset.rs` embeds no browse condition). The hand-built `FROM` at `browse/read/tests.rs:834`
     gets `LEFT JOIN verdicts v ON v.file_id = f.id`. The alias contract (`query/src/lib.rs:6-9`) is reworded.
4. **`Query.hide_rejected: bool`, default true**, orthogonal to the verdict filter (a pure filter; empty = no restriction). One spelling of "everything": `hide_rejected = false` and no verdict filter.
   - Serde: `skip_serializing_if = "is_true"` (a local helper), struct-level `#[serde(default)]`, so `to_json(&Query::default()) == "{}"` still holds and old saved views and sessions read as before (and now hide rejects).
     `#[derive(Default)]` on `Query` (`model/src/query.rs:245`) becomes a manual `impl Default` with `hide_rejected: true`.
   - `Query::hides_rejected(&self)` = `hide_rejected && !verdicts.contains(Is(Reject))` is the one statement of the rule: the SQL and `open_listing` (feeding `Grid::set_hides_rejected`) call it. `Query::shows_rejected_too()` =
     `!hide_rejected && verdicts.is_empty()` serves `active()` (counts it as one filter) and `describe` ("including rejected"); the hidden count uses its negation. **No invalid state:** `{ verdicts: [Reject],
     hide_rejected: true }` lists the rejects. `Query::is_empty` (`*self == Query::default()`) keeps its code; its doc is reworded.
   - "Clear filters" (`filters.rs:209`) restores the default. `listing::Event::ShowRejected` toggles the field. `Event::Reveal` (`client/src/controller/listing.rs:67`: `Query { hide_rejected: false, ..Query::default() }`) and
     `FailedImports` (:68) set it false. The Reject chip's count skips both the verdict facet and the hide. `describe(&Query::default())` stays "all files" (`wording/src/lib.rs:1061`).
5. **Destructive actions never reach a rejected file.** "Cut borders from originals" rewrites originals without backup (`crop/src/lib.rs:421-422,467-476`) and enumerates from the in-memory grid
   (`desktop-gallery/src/gallery/edits.rs` `borders_found`).
   - Client: `borders_found` and `is_bordered` (`client/src/grid.rs:222`, feeding `Grid::bordered`, `croppable` and the dialog count) exclude `verdict == Some(Reject)` (also covers "save cropped copies").
   - **Authoritative:** `Catalog::crop_source` (`catalog/src/lookup.rs:221-243`, called by `crop/src/lib.rs:230` save and :468 cut, already carrying a `NOT EXISTS (… border_marks …)`) gains `NOT EXISTS (… verdicts …
     verdict = 1)`, because the in-memory entry can be stale. Decide whether `crop_gap` (`lookup.rs:266`) needs a distinct outcome. Test: a file rejected after the list was shown is not rewritten.
   - Rotation, rating and border marks act on one item the user chose and are unchanged. Import-side jobs (analysis, thumbnails, hashes, pairs) still process rejects, on purpose.
6. **Bounded memory.** Nothing grows with library size: the joins read per row, the hidden count is a query, no per-file map. The successor rule's scratch is transient and O(window).

## Step 0. Symbols (independent)

- `RATING_SYMBOLS` becomes `["☆","★","★★","★★★","★★★★","★★★★★"]` (`wording/src/lib.rs:39`), all in the symbol font. The `index === 0 ? symbolFamily : emojiFamily` choice moves at `RatingBar.qml:96-113`,
  `RatingPopup.qml:14`, `Hud.qml:167`, `GridCell.qml:280`, `FilterBar.qml:235`. `RatingBar`'s star buttons use a compact QML label `index + " ★"` (☆ for 0), so `RatingBar:101` is not a consumer. `★` joins the glyph
  list at `Theme.qml:13`. The grid badge gets room for five stars.
- Add `VERDICT_SYMBOLS = ["", "❌", "❔", "✔️"]`, `pub fn verdict_symbol(u8)` and `pub const FIX_SYMBOL: &str = "🔨"`, in the emoji font. Consumers to change: `rating_symbol` (`lib.rs:53`, with its clamp), `describe`
  (:120-121), `model.rs:382`, and QML `Ratings.symbol` at `GridCell:279`, `Hud:166`, `RatingPopup:21`.
- `Words` facade (`words.rs:11`, `words_bridge.rs:24`, camelCase `cxx_name`): `verdictSymbol(int)` and `fixSymbol()`; `Ratings.qml:15` wrappers; the stub `Words.qml:8` gets `verdictSymbols`, `fixSymbol` and both
  functions (a missing function breaks `tst_viewer`), pinned in `words.rs:137` (its finder uses `contains("readonly property var symbols:")`, which `verdictSymbols:` does not match).
- Tests to move: `ratings_past_five_show_the_best_symbol` (`wording/src/lib.rs:564`, `"⭐"` becomes `"★★★★★"`) and the `describe` test (:1075).

## Step 1. Model (`crates/model`)

- New `src/verdict.rs` beside `rating.rs`, `pub mod verdict;` next to `pub mod rating;` (`lib.rs:58`). `pg_model` is `no_std` without `specta`: use `core::` paths. `Verdict` derives `Clone, Copy, PartialEq, Eq, Debug,
  Serialize, Deserialize`, with `#[serde(try_from = "u8", into = "u8")]` (`GridKey`, `Event`, `Command`, `CurrentAct` are serde and the replay records them), `From<Verdict> for u8`, `TryFrom<u8>` (0 and 4+ are
  errors), and `VerdictError` with `Display` and `core::error::Error` (as `RatingError`, `rating.rs:14-30`). `const fn code(self) -> u8` and `const fn from_code(u8) -> Option<Verdict>` are `match`es (as
  `Kind::code`, `media.rs:87`; `as` is denied). Specta: `#[cfg_attr(feature = "specta", derive(specta::Type), specta(type = u8))]` in one `cfg_attr` (verified for enums on specta `=2.0.0-rc.28`; CI's clippy runs
  `--features specta`). Every new `pub` item is documented.
- `Entry` (`model/src/grid.rs:21`) gains `verdict: Option<Verdict>` and `fix: bool` (79 of 80 bytes; the const assert at :64 proves it). Fix the size comment (`:60-64`, omits `exif_orientation`) and the stale
  "72 bytes" doc in `catalog/browse/read/grid.rs:1`. The four `Entry` literals (`catalog/browse/read/grid.rs:57`, `read/tests.rs:78`, `client/src/grid.rs:609`, `client/tests/grid_laws.rs:13`) take `verdict: None,
  fix: false` here so the unit compiles before Step 2.
- `notice.rs:385-403`: `EditOp` gains `Verdict` and `Fix` (`key()` `"verdict"`/`"fix"`; `ALL: [EditOp; 3]` becomes 5) and `Op::Edit` ids (:1152-1154) `edit-verdict`, `edit-fix`. `text.ftl:411-415`
  (`msg-notice-edit-failed-title`) ends in a default arm `*[mark-border]`: add `[verdict] A verdict couldn't be saved` and `[fix] A fix mark couldn't be saved`. `resolver_table.golden:26-28` gains
  `edit-failed | verdict | next-success(edit-verdict)` and the `fix` row (`kinds.golden:38` needs no edit). Update the `EditFailed` doc (`notice.rs:~947`) and `desktop-library/src/notices.rs:64`.
  Tests: `notice.rs:1925,1983,2587`, `app/inbox.rs:1537`, `catalog/src/inbox.rs:494,874`.

## Step 2. Catalog (`crates/catalog`)

The baseline is edited in place: `RELEASED = []` (`classify.rs:12`), `MIGRATIONS = &[]` (`schema.rs:87`), no stored digest, so a dev catalog rebuilds by itself (`RebuildCarry`).

- **Schema** (`baseline.sql`, plain rowid tables, modelled on `ratings` :89 and `border_marks` :77):
  `verdicts(file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE, verdict INTEGER NOT NULL CHECK (verdict BETWEEN 1 AND 3), updated INTEGER NOT NULL)` (Unix seconds);
  `fixes(file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE, marked INTEGER NOT NULL)`; `CREATE INDEX verdicts_rejected ON verdicts(file_id) WHERE verdict = 1`, used only for the "any reject
  exists" guard on the hidden count R (redundant for the hide and joins; check no schema test pins the index list).
- **Stamp triggers** (after `border_marks_stamp_delete`, ~:578): `verdicts_stamp_insert/_update/_delete` and `fixes_stamp_insert/_delete`, each body the two statements of `ratings_stamp_*` (:555-568)
  (`UPDATE meta SET value = value + 1 WHERE key = 'seq'; UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.file_id;`, `old.file_id` in deletes). The verdicts update trigger has
  `WHEN old.verdict IS NOT new.verdict` (layout of `analysis_listing_changed`, :693; do not copy `analysis_removed_stamp`). `TRIGGER_TESTS` (`schema.rs:420-429`) gets the five names, including a same-value
  update that stamps nothing (pattern `schema.rs:1066-1067`); extend `each_user_visible_change_names_its_file` (:1093) and `each_stamp_trigger_names_its_file_on_delete_and_update`.
- **Writes** (`types.rs` beside `SET_RATING` :585, stamping with SQL `unixepoch()`):
  `SET_VERDICT = "INSERT INTO verdicts(file_id, verdict, updated) VALUES (?1, ?2, unixepoch()) ON CONFLICT(file_id) DO UPDATE SET verdict = excluded.verdict, updated = excluded.updated WHERE verdict IS NOT excluded.verdict"`
  (the final `WHERE` keeps `updated` untouched on a repeat), `DELETE_VERDICT`, `SET_FIX = "INSERT INTO fixes(file_id, marked) VALUES (?1, unixepoch()) ON CONFLICT(file_id) DO NOTHING"` and a delete. Use
  `ON CONFLICT DO UPDATE`, not `INSERT OR REPLACE` (`borders.rs:70`): `recursive_triggers` is off (`baseline.sql:844`), so a replace would fire only the insert trigger. `Catalog::set_verdict`/`set_fix` in `borders.rs`
  beside `set_border_mark` (:67): `durable_transaction(&self.conn)` (`synchronous = FULL`, since the catalog holds the only copy), on a `FileId` (not the link id, so a hard-linked photo has one verdict for both
  links). `set_verdict(None)` is a `DELETE`. Neither queues a `file_writes` row nor calls `write_back`. `Edit::set_verdict`/`set_fix` in `app/src/edit.rs` (template `set_border_mark` :35, no `wake_writer`), run through
  `Catalogs::with_catalog` with no scan lease. A write for a removed file fails on the foreign key and is an `EditFailed`, as for `set_rating`; `set_verdict(None)` on a removed file returns Ok.
- **Reads** (`browse/read/grid.rs:23-49`): `LEFT JOIN verdicts v` and `LEFT JOIN fixes x` in `file_joins!` (`a`, `r`, `w`, `m` are taken). `entry_columns!` appends `, v.verdict, x.file_id IS NOT NULL` as columns 20 and 21;
  `SORT_COLUMN` moves from 20 to 22 (used once, :174). In `entry_from_row`: `verdict: r.get::<_, Option<i64>>(20)?.and_then(|n| u8::try_from(n).ok()).and_then(Verdict::from_code)`, `fix: r.get(21)?`. A NULL, 0, 7 or
  negative verdict reads as none (the list never fails on a verdict; the hide uses `verdict = 1`, so an unreadable value is shown). `FILE_JOINS` is shared by the grid, facets and filters, and `point.rs:215` / `grid_entries`
  (re-read of edited files). `has_children!` (`sql.rs:95-104`) gains `OR EXISTS (SELECT 1 FROM verdicts WHERE file_id = files.id) OR EXISTS (SELECT 1 FROM fixes WHERE file_id = files.id)` and its doc line (on
  purpose: a verdict and a fix mark are the user's, which a pairing must not lose; used at `pair.rs:525,933,2190`).
- **Rebuild** (`rebuild.rs`): `CARRIED` (:866) gains both tables after `ratings`, `file_ratings`; a test requires `CARRIED ∪ NOT_CARRIED ∪ TRANSIENT == tables`. `copy_batches` is `INSERT … SELECT` with foreign keys off,
  and one CHECK/NOT NULL violation restarts the copy carrying **no rows at all** (`:26-28,444-453`), so add row filters beside the `pdq_pairs` one (:1451-1452): `verdicts` (`verdict BETWEEN 1 AND 3 AND file_id IN
  (SELECT id FROM main.files)`) and `fixes` (the `file_id` clause). `filter` is an `Option<String>` and `located_filter` returns an `Option`: collect into a `Vec<String>` and `join(" AND ")` (`with_filter` takes
  `Option<&str>`), so a full-paths carry keeps `located_filter`. Add both tables to `EXACT` (also `catalog/tests/rehearsal.rs:129`) only after the filters exist, and assert both row counts in the current-layout rebuild
  test. The `lifecycle.rs` fixture (`BEFORE_ORDER_KEY`, :894-919) stays, exercising the missing-table path.
- **Pairing** (`pair.rs`): `rebind` (:960) keeps both marks. `replace` (:1024) keeps `ratings`, deletes `file_ratings` and `border_marks` (:1047-1050) and also deletes **every verdict and the fix mark**
  (`DELETE FROM verdicts WHERE file_id = ?1`, firing `verdicts_stamp_delete`, and `DELETE FROM fixes …`). Why: `replace` runs when a different file takes over a path (one caller, `pair.rs:452`), which is how a camera
  reusing `IMG_0001` after a format looks; a kept reject would hide the new photo, a kept Pick would sit in the Pick filter on a stranger's photo, a kept fix would flag it. The rating survives because it is also in the
  file (decision 4). The marks are dropped silently, logged at `info` (`docs/reference/LOGGING.md`). **A NULL `created` does not protect them**: `REPLACED_BY` (`pair.rs:867-878`) matches `files.created IS NULL OR ?4 IS NULL
  OR files.created <> ?4`, and `rebind` (tier 1) needs another volume. Tests for each path beside `rating()`/`rate()` (`pair.rs:1694-1700`), including NULL `created` on both sides (marks deleted).
- **Test helpers and fixtures:** `fixture/state.rs:160,165` (`rating_of`, `file_rating_of`) and `fixture/raw.rs:362,367` get verdict/fix counterparts (row counter `border_marks(c)` at :211); the folder-removal checks
  (`removal.rs:749,770,947`) get a `verdicts` and a `fixes` row; the shared `browse/fixtures.rs` gets verdict and fix rows, NULLs included, or the sort oracles (`read/tests.rs:1006`, `app/tests/listing_laws.rs:43`, which
  loop over `SortKey::iter()`) prove nothing for `Verdict`.

## Step 3. Entry plumbing in the app (atomic across crates)

So the workspace compiles and `qmltest` passes. A missing role compiles and fails only at runtime (`row_field` ends in `_ => return None`, qmltest uses stubs), so add the `row_field` arms in the same unit.

- Roles (`gallery/roles.rs`): ids 256-273 are taken; new `ROLE_VERDICTS` = 274 and `ROLE_FIXES` = 275, listed in `VALUE_ROLES` before `ROLE_FIRST`/`ROLE_COUNT` (those keep ids 256 and 257: "count last" is list order).
  `VALUE_ROLES` becomes `[i32; 19]` (:38), `ROLE_NAMES` (:59) `[_; 20]`; `row_change_roles` (:82) reads `VALUE_ROLES`. `row_field` arms follow `ROLE_RATINGS` (`model.rs:61`): `QList<i32>` verdicts (0 none),
  `QList<bool>` fixes, from new `items.rs` accessors beside `rating(i)` (:140). Test: every `VALUE_ROLES` entry has a serving arm (a pure helper if Qt is needed) and the count role still comes last (~:100). Role names
  (`verdicts`, `fixes`) match the `required property` names in `GridRow.qml`.
- `GridCell.qml`/`GridRow.qml` use `required property` (`GridCell.qml:17-41`, `GridRow.qml:21-26`): add `itemVerdict`, `itemFix`, `verdicts`, `fixes` and their `shown*` copies (`GridRow.qml:131`); badges beside the
  rating badge (`GridCell.qml:276-279`). Four QML tests instantiate them with explicit values: `tst_gridrow.qml:57,328`, `tst_gridcell_animation.qml:20`, `tst_gridcell_fade.qml:36`, `tst_gridcell_warning.qml:22`;
  and the stub `stubs/pg/gallery/view/GalleryModel.qml`.

## Step 4. Keys and edits (four compile units, in this order)

4c needs Steps 1 and 2 (`Edit::set_verdict`, `Catalog::set_verdict`, the `crop_source` clause need the `verdicts` table). Step 6 needs Step 5.

- **4a. The `Line`/`Hint` refactor only** (`client`, `wording`, `desktop-shared`, tests). Grep every `.key_id(`, `hint(`, `hint_chips(` caller first. Most likely to be wrong, so it goes first; bisect here first with `cargo check
  -p pg-client -p pg-wording -p pg-desktop-shared --tests`.
- **4b. A rating no longer advances:** `controller.rs:127,421`, `shell.rs:382`, `shell_bridge.rs:255-258`, `Main.qml:721`, `controller_laws.rs:341-370`, `tst_viewer.qml:101`.
- **4c. Verdict and fix commands:** keys, controller, shell, bridges, `edits.rs`, `viewer_code`, `ViewerAction` codes 16/17, test hooks, the new hints' actions, auto-repeat filter, and the destructive-action exclusion (rule 5).
- **4d. The QML UI**, with the Up/Down remap and the swipe change (`Viewer.qml:408`) last, after the buttons exist; removal of `UpFour`/`DownOne`.

**Controller** (`client/src/controller.rs`):

- Shapes, following `Event::Rate`/`Command::Rate` (struct variants, :114,:201) and `ToggleBorderMark(usize)`: `Event::SetVerdict { item: usize, verdict: Option<Verdict> }`, `Event::SetVerdictInViewer { item, verdict }`,
  `Event::ToggleFixInViewer`; `Command::SetVerdict { item, verdict }`, `Command::ToggleFix(usize)`; `CurrentAct::SetVerdict(Option<Verdict>)`, `CurrentAct::ToggleFix` (`Copy + Eq`); `GridKey::SetVerdict(Option<Verdict>)`,
  `GridKey::ToggleFix` (serde, hence the `u8` conversion); `Viewer::SetVerdict(Option<Verdict>)`, `Viewer::ToggleFix`. There is no `Event::ToggleFix` (no caller: the grid's `E` goes through `Event::Key`, then
  `OnCurrent`). The `InViewer` events command the edit then `Command::ShowViewer(next)` with `viewer_step(item, 1)` when there is a next.
- `Command` (:201,:215) and `CurrentAct` (:272,:276) are matched exhaustively at `shell.rs:785-850`. `input_command` (:712-725) ends in a catch-all `_ => CurrentAct::ToggleBorderMark`, so a new `GridKey` would
  silently toggle the border mark: replace it with explicit arms (`MarkBorder`, `SetVerdict`, `ToggleFix`, `Rate`, `Turn`, `Open`, and one `=> return None`), and extend the exhaustive arms in `controller/input.rs:94,101`.
- The `rate_in_viewer` slot (`shell.rs:381-387`, `shell_bridge.rs:255-258`) is deleted as a duplicate of `rate` (`shell.rs:360`); `Main.qml:721` calls `shell.rate(i, r)`. The three tests at
  `controller_laws.rs:341,360,370` become "a rating in the viewer does not advance"; the comment at `tst_viewer.qml:101` goes. `controller_laws.rs`: `item_key()` (:46) lists the new keys, and
  `events_round_trip_through_json` (:186).
- Shell slots (`desktop/src/shell.rs` :360, :382, :439, :785, :837; `bridges/shell_bridge.rs` :219, :233, :258): `set_verdict(item, v)`, `set_verdict_in_viewer(item, v)`, `toggle_fix_in_viewer(item)`, `v: i32` (0 none,
  1-3 via `Verdict::from_code`, else ignored), item through `rows::row_of`. `Command::SetVerdict` copies `Command::Rate` (`gallery::post(move |model| model.set_rating(item, rating))`); `Command::ToggleFix` copies
  `ToggleBorderMark` (:792-797): `gallery::post(|m| { let on = !m.fix_target(item); m.set_fix(item, on) })`; the `OnCurrent` closure (:837-841) wraps in `usize::try_from(item)` as for `set_rating`.
  `ToggleFixInViewer` needs no controller-side target (the toggle is read on the model lane; `ShowViewer` is a later post).

**Keys** (`client/src/keys.rs`): `GridKey::{SetVerdict, ToggleFix}` and `Viewer::{SetVerdict, ToggleFix}`; Up/Down in the viewer become `SetVerdict(Pick)`/`SetVerdict(Reject)` (:222-223), remapped last (4d). Taken keys:
grid R, F, B, N; viewer R, Z, L, B, N, H, K, M, S (P, X, Q, E, U are free). In the grid `P X Q U E` need an item (`has_current`); in the viewer none does. Fix doc comments `keys.rs:121,169,417` ("Up rates 4", "/// Rate 4 (Up)").

**Hints.**

- `Hint` is one enum for both lines and `Viewer::hint()` maps an action to one `Hint`. Make the key text per line: `Line { Grid, Viewer }` (in `pg_client`, no_std-clean) with `Line::ALL: [Line; 2]`, a **total**
  `Hint::key_id(self, line)` (a hint with one key returns the same id for both lines, or `words.rs:166-169` reports a missing id for `Select` on the viewer line; `match (self, line) { (Hint::Pick, Line::Grid) =>
  "ui-hint-pick-key-grid", …, (Hint::Select, _) => … }`), and `hint(labels, line)`/`hint_chips(labels, line)`. Callers: `wording/src/lib.rs:408,421,426` and tests :1014, :1020, :1048, `keymap.rs:166` (`viewer_chips`) and
  :190 (`grid_hint`), `words.rs:168`. One-key actions have one `ui-hint-<name>-key`; two-key ones `-key-grid` and `-key-viewer`.
- New hints: `Pick` (viewer "↑ P" from 4d, "P" in 4c; grid "P"), `Reject` (viewer "↓ X" from 4d, "X" in 4c; grid "X"), `Maybe`, `ClearVerdict`, `Fix`. `UpFour`/`DownOne` go in 4d with their `ui-hint-up-four-*`/`down-one-*`
  ids (the `Rate(4)=>UpFour`, `Rate(1)=>DownOne` arms, `keys.rs:175-176`, collapse to `Rate`). `Hint::ALL` (:362): 23 in 4a, 28 in 4c, 26 in 4d. Each new hint has a `ui.ftl` key/label pair (`label_id` `None` = key-only chip).
  Every `key_id`/`label_id` arm (`keys.rs:389-444`) gains the five variants. `GridKey::hint()` (~:137) returns them. The 4c viewer line is `Step, [Play, Mute], Rate, UpFour, DownOne, Pick, Reject, Maybe, ClearVerdict, Fix,
  TurnBack, TurnOn, …` (verdict keys work on every media). Grid line order: Select, View, Rate, Pick, Reject, Maybe, ClearVerdict, Fix, Turn, Arrows, Filters, Borders, NotBorder, Resize.
- Tests to move: pinned hint tests (:574-625), the sweep tests `the_grid_line_names_every_key_and_only_those` (:668) and `the_viewer_line_…` (:698), `the_key_hints_are_worded` (`wording/src/lib.rs:1011`), and the
  words test (`words.rs:164-169`). The stub `KeyMap.qml` maps only Esc, arrows and digits: extend it. The viewer `Flow` wraps (14 chips become 17-18). The grid hint line is one string joined with " · " in the status bar
  (`wording/src/lib.rs:408-417`, `StatusBar.qml:81-85`, `elide: ElideMiddle`), ~130 characters already: shorten the new grid labels and check in a windowed run.

**Auto-repeat.** The grid has no auto-repeat filter (`GalleryGrid.qml:96`; the viewer has one, `Viewer.qml:295`), so a held `E` would flip fix. `shell.keyPressed(e.key, e.modifiers)` (`Main.qml:691`, `shell.rs:222`) carries
no repeat flag: add an `autoRepeat` parameter to `key_pressed` (`shell.rs:222`), `shell_bridge.rs:106-107` and `Main.qml:691`, and filter in `Shell::key_pressed` after `grid_key` returns (`if auto_repeat && matches!(action,
SetVerdict | ToggleFix | Turn | MarkBorder) { return true }`), **not** in `keys::grid` (no repeat input; adding one churns ~25 key tests). A behaviour change for `N` and `R`, which repeat today. `Hook::GridKey`
(`desktop/src/shell.rs:430`) passes it too.

**Qt glue.**

- The viewer is `crates/desktop-gallery/qml/Viewer.qml` (not `desktop/qml`). `ViewerAction` runs 0 `Close` to 15 `FindSimilar` (:270-287) and `viewer_code` (`desktop-shared/src/keymap.rs:119`) ends at `(15,0)`: append
  `SetVerdict` = 16 and `ToggleFix` = 17 (pinned by `the_viewer_codes_are_the_qml_enum`; the `expected` list at `keymap.rs:233` gets two rows). The verdict is the arg (0 none, 1 reject, 2 maybe, 3 pick); arg 0 maps to the
  non-advancing event.
- `Viewer.qml`: signals `verdictSet(int index, int verdict)` and `fixToggled(int index)`, functions `setVerdict(v)` and `toggleFix()` beside `rated` (:118) and `borderMarkToggled` (:123), `readonly property int verdict:
  gallery.viewedVerdict` like `rating` at :41; two cases in the key switch (:301). `Main.qml:721` becomes `shell.rate(i, r)` plus `onVerdictSet: (i, v) => v === 0 ? shell.setVerdict(i, 0) : shell.setVerdictInViewer(i, v)` and
  `onFixToggled: i => shell.toggleFixInViewer(i)` (not gated on `win.bordersOn`). The swipe at `Viewer.qml:408` (`viewer.rate(t.y < 0 ? 4 : 1)`) requests pick (up) or reject (down); its comment :390 follows (4d).
- Test hooks: the Rust `Kind` table (`test_hooks.rs:24-70`, `ViewerShow`=0 … `SaveCrops`=18) gains `Verdict`=19 and `Fix`=20 (only the Rust order is tested; `TestHooks.qml:45` is its twin, append in the same order), signals
  `viewerVerdictRequested(int)`/`viewerFixRequested`, new `perform` cases and `Main.qml:530` handlers calling `viewerItem.setVerdict(i)`/`toggleFix()`. `viewer_keys` (`command_line.rs:422-438`, greedy on `r`) gains
  `v0`-`v3` (none, reject, maybe, pick) and `e` (the `viewer_key` match at `test_hooks.rs:146` and the test at `command_line.rs:650`). The invalid-key fixtures stay (`--viewer-keys=Q`, `--grid-keys=X`:
  `command_line.rs:667-668,685-686`, `test_hooks.rs:191`); `--grid-keys` uses `R` and `U` as arrow tokens (:411, `test_hooks.rs:139`), so no grid-keys token is added. The replay (`client/tests/replay.rs`,
  `session.jsonl`) holds plain `Event::Rate` and is unaffected. After 4b, `--viewer-keys=r3` no longer advances, so the `viewer-rate` shot (`tools/compare_shots.py:116`) changes.

**`desktop-gallery` and state.**

- `gallery/edits.rs`: `set_verdict` is `set_rating` (:138) with a written-signal like `rating_written` (:149-165: `grid.edit(id, loading, …)`, `items_changed`, `bump_revision`); neither calls `forget_details`. `worker::run`
  is one ordered thread and `pump::deliver` a FIFO, so `P` then `X` commit and show in order, and a set is absolute, so a verdict needs no queued-target map.
- Only `ToggleFix` derives its value from the shown state, so it follows `set_border_marked` (:170-195): `bridges/gallery_state.rs` gets `fix_writes: BTreeMap<FileId, VecDeque<bool>>` (copy `mark_writes` :113/:162) with
  `fix_target`, `queue_fix`, `fix_done` (copies of `mark_target` :238, `queue_mark` :243, `mark_done` :248; fallback is the entry's value), `border_mark_target(item)` (`items.rs:167`) as the model accessor; the write sits in
  `catch_unwind` and `…_done` runs before the `written` check, or a failed write leaves a stuck target.
- `viewed_verdict` and `viewed_fix` need `#[qproperty]` entries (copy `gallery_bridge.rs:88` and :118 exactly), state fields (`gallery_state.rs:59,91,139,154`) and setter calls in `refresh_viewed` (`model.rs:412,440`);
  signals `verdictWritten(int)`/`fixWritten(bool)` copy `ratingWritten` (`gallery_bridge.rs:142-145`, with `///` docs). The status bar's selection line (`model.rs:378-389`, `ui-selection-line`) appends the verdict and
  fix symbols (set a `font.family` at `StatusBar.qml:80-86`). The info line's "kept" note (`items.rs:238`, `msg-info-kept`) stays about the rating alone.
- **Edits during a list load:** `Grid::edit(id, loading, …)` (`client/src/grid.rs:473-491`) queues the file and `arrive` re-reads it through `grid_entries` (shared macros, so the new fields are covered); a viewer edit is
  re-read on close. Add `grid.rs` tests beside :751,775,792,839 for a verdict edited during a load. The hide-related gap in this path is Step 6.5.

**UI (4d).**

- `RatingBar.qml`: after the stars, verdict buttons (reject, maybe, pick) and a fix toggle next to the `▭` button (`ringed` while on, a signal with no value, :24-26). Unlit verdict buttons and the fix button advance;
  a lit verdict button clears without advancing. The advancing clicks need a double-click guard like `starGuard`/`lastStar` (:37-50); the stars no longer advance, so their guard goes and the header comment changes. The
  guard drops a real second `P`/`E` on the next photo inside the interval with no feedback: accepted. Tooltips name the key (`Pick (P)`). Wired through `Viewer.qml:565-589`, `Hud.qml:162-187`, `Main.qml:721`.
- Feedback: only `RatingPopup` (`Viewer.qml:580-589`, shown on `ratingWritten`, outside `Hud`, so still shown in zen mode) gives feedback. Show the verdict emoji or the fix symbol with on/off there, skipped when the shown
  verdict was already none. `RatingPopup` assigns `text` imperatively in `show(r: int)` and QML cannot overload: add `showVerdict(v: int)` and `showFix(on: bool)` setting text and font family. It is bounded (`width:
  parent.width - 32`, `fontSizeMode: Text.Fit`, `minimumPixelSize: 24`); check its width with five stars. `tst_viewer.qml` instantiates `Viewer` against the `GalleryModel` stub, which needs `viewedVerdict`, `viewedFix`,
  `verdictWritten`, `fixWritten`.
- `Hud.qml:160-174`: one `InfoText` per font family (stars in the symbol family, ❌ ❔ ✔️ 🔨 in the emoji family), three gated items, each with a **leading** separator that shows only when something visible precedes it;
  new `required property` entries (rating symbol text, verdict, fix) passed from `Viewer.qml:565`. A "Rejected" tag in the info line (Fluent entry).
- **A rejected photo looks rejected:** a rejected grid cell is dimmed with a separate scrim `Rectangle` over the thumb (not `thumb.opacity`: the software-renderer quirk, `GridCell.qml:~124-129`), declared after the
  `animated` Loader (:170) and before the failed item (:200), the borders `Item` (:229), the selection outline (:244) and the badges, so badges and the outline stay undimmed; the ❌ badge is the non-colour cue.
- **Layout and text.** Only `en` and the pseudo-locale ship; every new `ui-*`/`msg-*` id goes into `wording/locales/en/{text,ui}.ftl` once (`words.rs` requires every asked id to exist and every `ui.ftl` entry to be asked
  for; `describe_pseudo.rs` fails on an ASCII word that skipped the bundle). Step 4 owns the verdict and fix names, tooltips and the "Rejected" tag; Steps 6.3 and 6.4 own "show rejected too", "R rejected hidden" and the empty state.
  - `qml_text.rs` checks: any `Label`/`Text`/`TextArea` whose `text:` is not a lone `words.text(...)`/`words.phrase(...)`/literal needs `textFormat: Text.PlainText` (the badges, popup label and `Hud` `InfoText`s show
    `Ratings.symbol(...)`); no colour literal outside `Theme.qml` (the dim scrim and badge colours need `Theme` tokens beside `scrimBacking`/`panelScrim`; `Theme.starRing` exists, :99).
  - `★` is monochrome in the symbol font and not in Segoe UI (fallback list `Theme.qml:10-20`): set `color: Theme.starRing` on the badge, popup label and filter chips (the badge has `textOutline`); check in a windowed run.
  - Size: min row height is 60 (`model/src/size.rs:10`), `★★★★★` at 16 px ≈ 70 px: `width: Math.max(0, Math.min(implicitWidth, cell.width - 8))` with `fontSizeMode: Text.HorizontalFit` and a `minimumPixelSize`
    (`clamp_aspect` goes down to 0.05, `client/src/layout.rs:26`, so a cell can be a few pixels wide); the bottom-left badges sit in one `Row`. `RatingBar` is `barRow.implicitWidth + 16` uncapped and `Hud.qml:156`
    anchors the info line to `ratingBar.left`: the compact star-button labels keep it under ~800 px; check in a narrow window.
  - Plurals are `{ $count -> [one] … *[other] … }` with `ui(id, count, text, other)`; pass `words.phrase(id, R, words.count(R), "")`. `ui-files` (`ui.ftl:191`) is not plural-aware ("1 files"): select `[one]`.
  - Filter chips for a verdict show symbol, word and count (like `☆ Unrated`, `FilterBar.qml:~210`); `choice_label` returns the same.
  - Accessibility: `RatingBar` has no `Accessible.*`; on `BarButton` set `Accessible.name: ToolTip.text`, `Accessible.checkable: true`, `Accessible.checked: ringed` for verdict and fix toggles; tooltips also on `visualFocus`.
  - `ui.ftl:83` `ui-write-files` ("Write ratings and turns into the files too") should say that verdicts and fix marks stay in the catalog. Key ids name fixed Qt key codes, not translated; Verification adds a manual
    Cyrillic and AZERTY check.
  - QML must pass `tools/lint_qml.py`: type every property and function parameter; under `pragma ComponentBehavior: Bound` use `required property` and prefixed outer ids (a new `Repeater` in `RatingBar` reads `bar.verdict`).
- **Intended oddities:** a lit button shows the shown entry, which updates after the async write (a fast Left after `P` may show the old state); a clear never advances; `RatingPopup` is one label (a later symbol replaces
  an earlier one); a hard-linked photo has one verdict for both links; a rejected 5-star favorite is hidden from the 5-star filter; Left/Right do not skip rejects while the viewer holds the list; a verdict-sorted list is
  not re-sorted until the next reload; a failed write leaves the item as it was and the viewer still advances (the `EditFailed` notice must stay visible in the viewer); correcting a mistaken `E` is Left, then `E`.

## Step 5. Search, filter, facets, sort (atomic across crates)

- `model/src/query.rs:256`: `verdicts: Vec<VerdictFilter>`, `VerdictFilter::{Unjudged, Is(Verdict)}` (like `RatingFilter::Unrated`; not `None`), `#[serde(try_from = "u8", into = "u8")]` with 0 => `Unjudged`, else
  `Verdict::try_from(n).map(Is)`; `specta(type = u8)` (works on enums, unlike `RatingFilter`, whose exported type is a string union); `pub const ALL: [VerdictFilter; 4]` (strum cannot count a payload enum). And
  `fix: Option<bool>`. Both with `skip_serializing_if` (`Vec::is_empty`, `Option::is_none`). **`hide_rejected` is not added here but in Step 6.1**, so no commit has a `Query::default()` claiming to hide rejects while
  nothing does. `query/src/lib.rs:700` pins `to_json(&Query::default()) == "{}"` and `replay/session.jsonl` records `"query":{}`.
- `from_json` is strict (`query/src/lib.rs:350-354`): an unknown verdict value fails the read (`SessionNotRead`, a default start with the stored text kept: `desktop-shared/src/controller.rs:62-65`, `app/src/views.rs:60-63`;
  one unreadable saved view fails the whole list, `ViewsFailed`, existing behaviour). Serde must not panic (`fuzz/fuzz_targets/model_query_json.rs`). Test: a session with `verdicts:[9]` falls back to default.
  Downgrades are unsupported: an older build ignores the new fields and shows rejects, and a view saved with `SortKey::Verdict` does not read there.
- `Query::active()` (:388-404, an array with no fixed length: a missing entry miscounts) gains `verdicts` and `fix`; `chosen`/`has`/`toggle` (:411, :423, :435) and `Choice` (`Choice::facet`,
  `client/src/input.rs:53-58` `key_of`, exhaustive) gain verdicts.
- **Clauses** (`query/src/lib.rs`, beside the rating clause :256-279): `verdict_sql(VerdictFilter) -> &'static str` built with `concat!` as `border_class!` (:62), fed to the existing `any(&mut sql, …)`, binding no
  params; `verdict_reject!()` macro for the literal (copy `pg_model::kind_image!()`, `media.rs:62`), pinned beside :668. The fix filter copies the `border_marked` match (:327-331) with `EXISTS`/`NOT EXISTS` on `xf`.
  The hide guard (Step 6.1) goes before the empty check at :338. (Existing stars-only ratings emit `r.rating IN (?)`, so rule 3's ban is stricter than existing code; keep it for the new clauses.)
- **Chip counts:** `verdict_counts(cond) -> Vec<String>` beside `border_counts` (:158), each term `coalesce(sum(CASE WHEN ({cond}) AND {value} THEN 1 ELSE 0 END), 0)` with value `v.file_id IS NULL` (Unjudged) or
  `v.verdict = N`. New `Counted::Verdicts` (`query/src/lib.rs:189`; the fix combo has no count, like the border-marked combo). `catalog/browse/read/facets.rs:41-63`: `sums` becomes `[0_i64; 3 + BorderFacet::COUNT + 4]`,
  one term per chip (Unjudged, Reject, Maybe, Pick) after the borders terms, read with `sums.get(a..b)` or `split_at` (no runtime `[]`). The production `Facets` literal (:89) and the oracle `facets_by_statements`
  (`read/tests.rs:1051`, `Facets` literal :1090, per-value loop :1081-1089) change together. Computed only while the filter bar is open or a filter is set (`filters.rs:227`).
- **Facet plumbing:** `ListFacet` 6 to 7 (`client/src/facets.rs` `ALL: [ListFacet; 6]` :14; order pinned at `tests/facets.rs:11`, `input.rs:222`), the verdict chip right after ratings; `Counts::new` and its callers
  (`client/src/facets.rs:79`, `desktop-search/src/filters.rs:276`), the `choices` match (:49-66), `model/src/facets.rs`. **The facet order is a silent mapping:** `filters.rs:280-291` `kind_of` does `.nth(value)` over a
  hand-written array that must match `ListFacetKind` (`filters_bridge.rs:18`); the pair arrays (`filters.rs:294-301`, `facet_choices.rs:36-45`) and `choice_of` (:70) compile in any order, and
  `facet_choices.rs:89` `unwrap_or(ListFacet::Types)` would show Types under the verdict chip. Insert `Verdicts` right after `Ratings` in all five places (also `ChoiceFacet` in `facet_choices_bridge.rs:34`,
  `filters_state.rs`, `filters_bridge.rs:43,76`), add a pure-Rust test that `kind_of(i)` maps to `pg_client::facets::ALL[i]`, and extend `client/src/input.rs:38-45` `choice()` and `a_choice_reads_back_from_its_key`
  (~:215-226). `FilterBar.qml`: `refreshChoices()` (:183-191) also calls `verdictChoices.refresh()`; the chip text copies the Types chip (:214) with the count; the **fix combo** needs `fix_index` in `FiltersRust`
  (`filters_state.rs:15`, literal `filters.rs:30`), a qproperty like `filters_bridge.rs:43`, a `choose_fix` slot like :74-76 and `filters.rs:150`, `set_fix_index` in `sync` (:73), `fixBox.currentIndex = filters.fixIndex`
  like :184, a combo mirroring :413-431 with `tri_index(q.fix, FIX_FIRST)`/`tri_of_index` and a const like `REVIEW_FIRST`. `choices()` returns `Some(count)` for verdicts; `input::key_of`/`choice` reuse u8 0 for `Unjudged`.
- **Sort:** `SortKey::Verdict` (a NULL key sorts last in both directions via `compare_keys`: ascending reject, maybe, pick, none; `sort_choice` (`sort.rs:25`) defaults it to descending, so it opens pick, maybe, (reject if
  shown), none; pin in `tests/sort.rs`). `key_sql` (~:418-452): `Verdict => Some("v.verdict")` (rusqlite `Value` reads it; no new variant). Insert **before** `Borders`, since `Main.qml:572` treats the last sort entry as
  border depth. Changes: enum order (`model/src/query.rs:140-170`), `SortKey::iter().count() == 15` (:587), `client/src/sort.rs:7` (`KEYS: [SortKey; 15]`), `tests/sort.rs` (order, `sort_choice(15) == None`),
  `keys_are_the_json_names` (`query/src/lib.rs:722-747`), `ui-sort-verdict` in `ui.ftl` (beside :187) and in `TopBar.qml:39` `sortNames` at the same position.
- **Where the default now hides:** the startup `Listing` default (`model/src/view.rs:28`), "Clear filters", saved `{}` views and the command-line `--query` listing (`desktop-shared/src/controller.rs:116-117`) all
  hide rejects (intended; say so in the README); `Reveal` and `FailedImports` show them. Nothing in production calls `Query::is_empty()`.
- **Description:** `choice_label`, `rating_label`, `describe` (`wording/src/lib.rs:104-129`) with `tests/describe_pseudo.rs`: verdict labels now, "including rejected" in 6.1. New `ui.ftl` entries: verdict names (Reject,
  Maybe, Pick, Unjudged), the fix label, tooltips naming the keys, "Rejected" (Hud tag), filter-bar labels. An id worded only in `choice_label`/`describe` is an unused id to
  `the_qml_words_and_the_ui_entries_are_the_same_set` unless added by hand, as `ui-unrated` is.

## Step 6. The hide rule (last and largest risk: it changes the result of every list and count)

1. **Field and clause (one unit):** `hide_rejected` (rule 4), `hides_rejected`, `shows_rejected_too`, the `active()` term, JSON tests, the `describe` "including rejected" wording and its Fluent id,
   `describe_pseudo.rs`'s literal (`hide_rejected = false`), the changed `describe` tests, and the hide clause in `condition_without`. The types, extensions and borders counts then include the hide. `Reveal` and
   `FailedImports` set `hide_rejected = false` (not a no-op: `active()` and the JSON change), so `client/tests/controller/listing.rs:113,116` change here. `RestoreSelection` (`start.rs:70`) keeps the listing as saved.
2. **Selection after a reload (successor rule).** `Grid::selection_after` (`client/src/grid.rs:581-593`) falls back to the old index when the current link left the list, so after culling 200 of 500 the selection lands
   ~200 places further on and `place_list` (`model.rs:242`) scrolls there. Change it to `selection_after(old: &[Entry])` and **drop its `current` parameter** (it duplicates `old.get(old_current).map(|e| e.link)`);
   `old` is `Grid::swap_entries`'s result (`grid.rs:449-463`), kept by `show_list` as `shown` (`model.rs:214`). When `old.get(old_current)` is `None`, clamp as today. `position_of` is a linear scan, so build a
   `BTreeMap<LinkId, usize>` (already imported, `grid.rs:8`) over a window of old links, make one pass over the new list (`entries.iter().enumerate().filter_map(|(n, e)| map.get(&e.link).map(|&o| (o, n)))`), take `.min()`
   for the window after `old_current` or `.max()` for the window before (so `X` on the last photo falls back to the previous survivor); try after then before, doubling the width (`saturating_mul(2)`, `old.get(a..b)`),
   scanning only each new disjoint increment; select nothing if none survives. No two-pointer merge (a sort on a mutable key reorders survivors), no `[]` or `as`. Call sites: `model.rs:232` and the tests at
   `grid.rs:889-909` (the test at :891-914 drops `swap_entries`' result and must pass it). Tests: the 500-item case losing its first 200; a held list applied on viewer close.
3. **`ShowRejected`** (the "show rejected too" toggle; the Rust event and slot; its button is wired in item 4). It flips `hide_rejected` on the current
   listing, then `OpenList` and the session save, so the user can turn the hide back on without "clear filters" wiping the other filters. Path: add `ShowRejected` to `listing::Event`
   (`client/src/controller/listing.rs:17`), whose `update` arm flips the field and falls through to `vec![OpenList, SaveSession]` (:80; `listing_event`, `controller.rs:638`); the shell slot `show_rejected` copies
   `toggle_descending` (`shell.rs:476`): `dispatch(Event::Listing(Box::new(ListingEvent::ShowRejected)))`, with its bridge declaration and a case in `tests/controller/listing.rs:25`. Two gaps: `Main.qml:357
   showListing()` calls only `countIfNeeded` and the sort index, so the QML action calls `filterBar.reloadQuery()` after `shell.showRejected()` (as `applyView`, `Main.qml:368`; `Reveal` and `FailedImports` get it through
   `showAsked`, :381); and `listing_event` always calls `open_list(false)` (`controller.rs:637`), resetting selection and scroll, so special-case this event to `open_list(true)`.
4. **The hide is shown (hidden count R, the `ListedGrid` plumbing and the display; item 5 builds on this slot).** `TopBar.qml:80` shows "N of T" only when `filterActive > 0`, so with no filter the user would see "N files" and no sign that rejects are hidden.
   - **Hidden count R:** the rejects the rule leaves out under the scope and the other filters; counts links (a hard-linked photo hides both). Zero whenever the rule is not hiding (`hide_rejected` off or a non-empty verdict
     filter). It is a second full pass (~0.3 s per 1M links on top of the list's 1.4-2.5 s) on every re-list, so it is computed only when `hide_rejected && verdicts.is_empty()` (the negation of `shows_rejected_too()`)
     **and** `EXISTS (SELECT 1 FROM verdicts WHERE verdict = 1)` (O(1) via the partial index). SQL: `SCOPE_FROM` + `FILE_JOINS` with `condition_without(query, Some(Counted::Verdicts))` and `AND EXISTS (SELECT 1 FROM
     verdicts vf WHERE vf.file_id = f.id AND vf.verdict = 1)`. After `Reveal`/`FailedImports` the bar reads "1 filter" and "N of T", saved with the session: accepted.
   - **Travel:** computed in `list_grid`'s own `unchecked_transaction()` (`browse/read/grid.rs:148`) so it agrees with the list, behind a new function returning `ListedGrid { entries, hidden }` (its doc says R respects the
     other filters); `list_grid` stays a wrapper for its callers (`fixtures.rs:83`, `writers.rs:1729,1943`, `lifecycle.rs:1505`, `bench/catalog.rs:135`, `reader.rs:308`). `ListedGrid` (not `Listed`: `pg_catalog::Listed` exists,
     `catalog/src/types.rs:521`) is defined in `pg_model::grid`, deriving `Clone, Debug, PartialEq` (`desktop-gallery` has no `pg-catalog` dependency, `pg-client` is no_std). **The carrier is a generation-keyed slot in
     `Grid`, not a new type through every layer:** `Grid` gains `hidden: Option<(u64, usize)>` and `shown_hides`; `note_hidden(generation, n)` is called from the reader's delivery closure (`model.rs:111-125`) before
     `apply` through `pump::deliver(&model, move |mut m| { m.as_mut().rust_mut().grid.note_hidden(generation, hidden); m.apply(generation, entries) })`, and ignores any generation but the current; `request()` clears
     the slot (as it clears `edited`); `take_hidden(generation)` is read in `show_list` (`model.rs:198`) after `failed_generation.take()` (:219), beside `set_count` (:221) (so "failed and kept: keep old R" differs
     from "no slot: 0"), not on arrival, so a held list does not change the top bar. `Arrival`, `held`, `release_held` keep their signatures (so `grid_laws.rs` and the `grid.rs` tests at :722-796 keep compiling); only
     `reader.rs:298-310` (the delivered type), the `list_grid` wrapper, the closure and `show_list` change. `apply_failed` (`model.rs:349-356`) finds no slot and keeps the old count when `keep`, else 0. A new QML
     property (template: `count`, `gallery_bridge.rs:52`, `gallery_state.rs:26`, `Main.qml:550`, `TopBar`, `GalleryGrid`).
   - **Display:** "N files · R rejected hidden" whenever R > 0: two plural-aware Fluent entries (`ui-files`, `ui-rejected-hidden`), the " · " written in the QML. "R rejected hidden" is its own flat Button
     (`contentItem: Label { elide: Text.ElideRight }`, since a Fusion `Button` has no `elide` property and setting one is a load error; an explicit `implicitWidth`, as Fusion's minimum is 80; `Layout.maximumWidth`;
     `Accessible.role: Accessible.Link`, as `LaneRow.qml:70`) that does "show rejected too". The `TopBar` count label has no `elide` and the row holds fixed-width items. The grid's empty-state text is picked from `filtering`
     (`GalleryGrid.qml:136`, `Main.qml:689`), which the hide does not set, so a folder of only rejects would read "No images": the empty state also says "R rejected hidden" and offers the action. N + R ≤ T.
   - `list_grid`'s doc (`browse/read/grid.rs:144`, "exact without filters, an upper bound with them") is now always an upper bound. It sizes its Vec from a count that ignores filters and shrinks only below 3/4
     (:149-170): size from the filtered count or accept it, and change `lists_are_made_at_their_size` (`read/tests.rs:696-708`), which asserts `all.capacity() == all.len()` and **fails** once the default hides and the
     fixture holds a Reject.
5. **When a rejected file leaves the list** (needs item 2's successor rule and item 4's hidden slot: it adds to the slot and reads `take_hidden` and `shown_hides`). Closing the viewer does not re-list (`Viewer.close()`
   emits `closed(index)` then `moved(-1)`; `set_viewing_holding(-1)` re-applies a list only if one was held, `model.rs:136-140`) and a verdict change does not re-list (R4), so after culling the rejects would stay,
   dimmed, until a scan, import or restart. Decided: **the viewer asks for a list reload with `keep` when it closes after a Reject was written in that session**, and the successor rule lands the selection next to the
   last viewed file. In the grid a rejected cell stays, dimmed, until the next reload.
   - *Flag:* a model flag set by the `verdictWritten` handler when the verdict is Reject and `hides_rejected()` holds. Evaluate it in both places: when the viewer closes with it set, and when it is set while `viewing < 0`
     (`X` then Esc closes first and the write lands after; the reload is requested at once, not stored, or it would fire at the next unrelated close). Clear it when the request is issued, not when the list is shown. An
     un-reject needs no case (the flag is conservative).
   - *Gap in the edit-during-load path:* `grid_entries` has no hide condition, so a file rejected during a load whose snapshot predates the commit would return as a Reject entry in a list that hides rejects. **Do not add
     a parameter to `request(keep, loading, generation)`** (11 test calls in `client/src/grid.rs`: :704, 707, 710, 720, 721, 734, 740, 750, 772, 791, 795). Add `Grid::set_hides_rejected(bool)`, called in
     `open_listing` (`model.rs:99-106`) from `listing.query.hides_rejected()` before the destructure at :106 moves the query. In `Grid::reloaded` (:419), inside the loop at :425-429 and **before the `viewing` branch at
     :430** (so a held list is filtered too), drop the slots a fresh **Reject** entry replaced. Not a whole-list `retain`: with `keep`, `apply_failed` (`model.rs:354`) can re-apply entries listed under the previous query,
     which still hold Rejects. Add the dropped count to the hidden slot (`if let Some((g, n)) = &mut self.hidden && *g == generation { *n += dropped }`; a snapshot that predates the commit did not count the file in R).
   - `reloaded` also takes `edited` again: an edit signalled between `arrive` (which takes it, `grid.rs:399`) and `reloaded` is otherwise never re-read (an existing gap for ratings that the Reject path depends on); if any of
     those files is in the list, return `Reloading` with those ids.
   - *Failed list with `keep`:* keeps the old R only if the flag in force when it was taken (`shown_hides`, recorded in `take_hidden`) equals the current one, else R is 0.
   - *Close ordering:* `closed(index)` queues `shell.select(i)` (`shell.rs:351`) and `moved(-1)` then applies the held list synchronously, so the queued select runs after it and `self.current` is still the pre-viewer
     selection when `selection_after` runs. In `set_viewing_holding`, before `release_held`, set `current` from the old `viewing` index when valid, and make the queued select resolve by link or skip it when a held list
     was just applied. Add a `debug_assert` for a non-failed list with no hidden slot.
   - Accepted: a file un-rejected during a load is missing from the list so never re-read; N drifts until the next reload.
6. **What the hide leaves alone:** the folder tree's counts (`FOLDER_COUNTS`, `tree.rs:10`: a folder of only rejects shows N > 0 and an empty grid); the `counts` table (`baseline.sql:975`, import progress); **the Duplicates
   filter still counts a rejected partner** (`pair!` :75, `hash_run!` :361, `duplicates!` :376, `DUPLICATES` :391: rejecting B leaves A a duplicate because B is still on disk; intended, and the Reject chip shows B).
   No built-in duplicate or border review views exist (`browse/views.rs:60` is test code); both are `Query` facets and hide rejects like any list.
7. **Docs that become false:** "an empty condition is `1`" (`query/src/lib.rs:338-340`), `model/src/query.rs:243` ("`Query::default()` shows everything"), `query/src/lib.rs:2` ("an empty facet doesn't filter"),
   `Query::is_empty`'s doc (`query.rs:382`), and the alias contract (`query/src/lib.rs:6-9`).

- **Tests and plan assertions:**
  - `lists_read_the_order_index` (`browse/read/tests.rs:722-730`) pins the plan for the Unrated condition only (`links_mn`, the `mf` covering index, no `TEMP B-TREE`), and the hide is now in that condition: add pins
    for a verdict filter, the Reject chip and the fix filter, and `SEARCH v USING INTEGER PRIMARY KEY` with no `SCAN v`.
  - Tests asserting the exact list or count for `Query::default()` break when the shared fixture gains a Reject (check each): `browse/read/tests.rs` :210, :225-226, :627, :989, :1013-1016, :1040, :1132-1135,
    :1164-1166; `catalog/lifecycle.rs:1505-1509` and `scan/src/tests.rs:269` break only if their libraries hold a Reject. Keep the fixture's Reject on a file those tests do not count, or update expectations.
  - The sort oracle disagrees: `grid_lists_sort_as_sqlite_did` (`read/tests.rs:1009`) compares against `sorted_by_sqlite` (`browse/fixtures.rs:143-155`), which keeps the Reject. Add `AND v.verdict IS NOT 1` to the
    oracle (or run the list with `hide_rejected = false`).
  - `facets_by_statements` builds from the same `condition_without`, so a bug shows on both sides: add checks against a hand-written predicate (list rows, the Reject chip's count with and without other filters, each count
    with the hide on).
  - New tests: rejects absent from a list and from the types/extensions/borders counts with no verdict filter; present with the Reject chip or `hide_rejected = false`; `{ verdicts: [Reject], hide_rejected: true }`
    lists them; the Reject chip's count ignores the hide; R matches the hidden rows; a hard-linked photo; a restored session whose folder holds only rejects.

## Step 7. Wording, docs, bench data

- Wording (`wording/locales/en`): `ui.ftl:71,74` (a removal deletes "ratings" becomes "ratings, verdicts and fix marks"); `ui.ftl:200` (filters tooltip, "Filter by type, extension, rating…"); `text.ftl:255,257` ("kept their
  ratings", the unpaired and rebound counts that `has_children!` widens; test their wording); the comment at `text.ftl:43` (emoji ratings and font fallback).
- Stale text: the hook-token lists at `TestHooks.qml:5` and `crates/README.md:538` (`--viewer-keys=LBNHK+1<>r<n>` gains `v0`-`v3` and `e`), `crates/README.md:494-495` (swipes), the stale "moves on after a rating"
  comments at `Viewer.qml:7,187,578` (those at `controller.rs:126,420` go in 4b), `RatingPopup.qml:1`, `RatingBar.qml:1`, `tst_viewer.qml:1`, the `Viewer.qml:390` swipe comment; docs `crates/README.md:439,481` and
  `docs/reference/NOTIFICATIONS_DESIGN.md:92` (live: no `Record:` header). The `viewer-rate` shot (`compare_shots.py:116`, `--viewer-keys=r3`) is the only one that relied on the advance.
- Live docs (`tools/check_doc_refs.py`: no `path:line` in READMEs, `OPEN_ITEMS.md` and `docs/reference/`, so name symbols there; any root-prefixed path must exist): `crates/README.md` (rating, filter, keys, sort
  entries; header and table lists ~:9-10, :114, :427; the swipes; the `viewer-keys` text; and that verdicts and fix marks are catalog-only), `NOTIFICATIONS_DESIGN.md` (the `EditFailed` entry :235 and :300, which lists
  the tables `replace` hand-deletes), `TestHooks.qml:4-6`, and the module docs of `app/src/edit.rs` and `app/src/lib.rs:9`.
- Every other doc under `docs/` is a dated record (`> Record: content as of commit …`: `LIBRARY_FEATURES_PLAN.md`, `GUI_THREAD_PLAN.md`, `docs/webclient/*`, `LANGUAGES.md`) and is not edited. Add an entry to
  `docs/plans/OPEN_ITEMS.md` in its format (`## Area: topic (added YYYY-MM-DD)`, bullets `- **Title.** **Resolved (date).**`/`**Open.**`/`**Deferred.**`), and edit in place the bullets the change makes false: "Accepted
  risks", "Same-name reuse inherits the rating (decision 4…)" and "Code and plan disagree on three points" item 3 (what `replace()` deletes). The entry says: §3.5 was built as verdict + fix with rejects hidden by
  default; the verdict/fix deletion in `replace` departs from decision 4 for those marks (cite `7086cc5:docs/temp/S17_7_PLAN.md` as `rev:path`, since a bare path fails the check) and a NULL `created` does not protect
  them; the web client's sync design (`INCREMENTAL_SYNC.md`, `WEB_CLIENT_RECONCILED.md`) must include `verdicts` and `fixes` in its trigger list.
- **Bench:** `crates/bench/benches/ir/catalog.rs` opens `BENCH_LAYOUT` (`v1-windows-rules`, :48) and asserts `catalog.rebuilt().is_none()` (:92-95), so the in-place baseline edit makes the bench data stale: regenerate
  with `tools/profiling/bench_data.py --replace` (arguments `layout catalog_dir out`, from a catalog made by this build) under the same layout name, and `BENCH_LARGE_LAYOUT` (`catalog.rs:52`). The bench's ratings table
  is empty, so add verdict rows to its generator to measure the hide. The extra joins, the hide and R's second pass move the whole `list.*` family and `facets.all` in `docs/perf/baseline.json` far past the ±1% gate of
  `just perf`; re-baselining is `just perf --update`, which runs in Docker and needs `PG_BENCH_DATA_SOURCE` (as does every `just perf`, `tools/linux.py:310-319`): on request only. CI does not run `just perf`.
- **Stale local files:** a dev catalog (rebuilds itself), scratch catalogs, the bench data. **Downgrade:** an in-place baseline edit takes the rebuild path (the old file is kept as `<catalog>.replaced[.n]`; the new tables
  are created empty); an OLD build opening the new catalog reports the extra tables and triggers as `Unexpected`, also rebuilds, and its `CARRIED` lacks them, so it silently drops every verdict and fix mark (the only
  copy is the `.replaced` file). Switching builds back and forth costs a full rebuild each time.
- **`tools/check_doc_refs.py` already fails at HEAD** on `docs/plans/NTFS_MFT_SCAN_PLAN.md` (header reads `> Record: design as of commit …` instead of `content as of commit`): say so, so that failure is not blamed on
  this work. `tools/lint.py` also runs `uv lock --check`, `npm ci --dry-run`, ruff and `check_ffmpeg_pin.py`.
- **A verdict write during a scan** waits on the write lock up to `pg_dbfile::BUSY_TIMEOUT` (5 s, `dbfile/src/lock.rs:14`) like `set_rating`, then raises `EditFailed` (`edit-verdict`); the one ordered worker thread can
  delay everything behind it, and the grid changes only on the written signal.

## Tests the steps must add (beyond the pinned tests they move)

Test names are sentences (`crates/README.md`, Naming), e.g. `a_verdict_cleared_twice_stamps_nothing`. Locations: `#[cfg(test)] mod tests` in the file (`query/src/lib.rs`, `model/src/query.rs`,
`client/src/{keys,grid}.rs`, `catalog/src/*.rs`, `catalog/src/browse/read/tests.rs`, `desktop-shared/src/{keymap,words,command_line}.rs`, `desktop/src/test_hooks.rs`), integration tests in `crates/*/tests`
(`client/tests/{sort,facets,controller_laws,grid_laws,replay}.rs`, `app/tests/listing_laws.rs`, `catalog/tests/rehearsal.rs`, `wording/tests/describe_pseudo.rs`), QML in `desktop/tests/qml/tst_*.qml` (existing:
`tst_gridrow`, `tst_gridcell_*`, `tst_viewer`, `tst_status_bar`, `tst_global_keys`; there is no `tst_topbar`, `tst_ratingbar`, `tst_filterbar` or `tst_gallerygrid`).

- **Step 1** (`verdict.rs`): round trip, `TryFrom<u8>` rejects 0 and 4+, serde as `u8`.
- **Step 2:** `set_verdict(None)` deletes the row; an idempotent set stamps nothing; no `file_writes` row and no `write_back` for either edit; `replace` keeps the rating and drops every verdict (one assertion each)
  and the fix mark; `rebind` keeps both; a verdict of 7 lists as unjudged (inserted under `PRAGMA ignore_check_constraints`); a rebuild carrying verdict 7 and an orphan row still carries the files and other tables;
  each trigger's `TRIGGER_TESTS` row including the same-value update; `has_children!` with only a verdict or only a fix; the removal checks.
- **Step 3:** every `VALUE_ROLES` entry has a serving arm; the count role still comes last.
- **Step 4:** per-key viewer advance (`P`, `X`, `Q`, `E` advance; `U`, a clear and a rating do not; none on the last photo) in `controller_laws.rs`; grid `has_current` gating and the auto-repeat filter (including `N`
  and `R`) in `keys.rs`; the `ToggleFix` queued-target map and failed-write path; `viewer_code`'s verdict arg and the `command_line.rs` tokens `v0`-`v3`, `e`. 4c: the cut-borders exclusion (`is_bordered`,
  `borders_found`, dialog count skip a Reject) in `grid.rs`, and a catalog test that a file rejected after the list was shown is not rewritten (`Catalog::crop_source`). QML: `tst_ratingbar.qml` (buttons, lit-button
  clear, double-click guard); in `tst_viewer.qml` the popup for a verdict and the Hud info line and separator logic for rating, verdict and fix.
- **Step 5:** `Query` JSON (old JSON without the fields, a bad verdict value rejected without panicking), `active()` for `verdicts` and `fix`, the verdict filter, `Unjudged` and the fix filter by hand-written predicate.
- **Step 6:** `Query` JSON for `hide_rejected` (a `false` round trip, default skipped, old JSON reads true), `is_empty`, `hides_rejected` (including `{ verdicts: [Reject], hide_rejected: true }`), `active()` counting
  `!hide_rejected` only with no verdicts; the successor rule on the last photo and the 500-item case; `Grid::reloaded` keeping no Reject when `hides_rejected()`; the viewer's reload on close after a Reject; R skipped
  when `verdicts` is non-empty or the catalog holds no reject; the "R rejected hidden" text and the empty state (`tst_topbar.qml`/`tst_gallerygrid.qml` or the nearest existing test). Interleavings in `grid.rs`: a Reject
  edited between `arrive` and `reloaded` is re-read; a Reject entry that replaces a slot is dropped and counted into R; a failed list with `keep` after a `ShowRejected` toggle shows R 0; `X` then Esc still reloads once;
  the selection after closing the viewer anchors on the last viewed photo.
- **Step 7:** the wording of the unpaired and rebound counts (`text.ftl:255,257`).
- **Manual only:** the sort box not taking `P X Q U E`; the `Main.qml:572` last-sort-entry assumption.

## Beyond the literal request (kept because the most proper design needs them; each can be dropped on request)

Not decided by the user, so said plainly: Up and Down in the viewer (and the swipes) become pick and reject; `replace()` drops every verdict and the fix mark but keeps the rating; the reload when the viewer closes after
a Reject (not a per-verdict re-list); the `Line { Grid, Viewer }` hint model (needed once Up/Down differ from the grid keys; dropping the Up/Down remap also removes the refactor); the successor rule; `SortKey::Verdict`;
the `ListedGrid` hidden count and `ShowRejected`; dimmed rejected cells and the Hud "Rejected" tag; the `★` text glyphs; the cut-borders exclusion; the auto-repeat filter for `N` and `R` (an existing bug, fixed with `E`'s);
the `Entry` size-comment and "72 bytes" fixes; bench regeneration.

Also chosen without being asked, defensible either way: the grid has no mouse path to a verdict (buttons exist only in the viewer's `RatingBar`; check that no grid context menu exists and add entries if one does); saved
`{}` views and `--query` hide rejects; `★` text replaces the emoji ratings (aesthetic); R counts links, so a hard-linked photo counts twice; two tables rather than one `marks(file_id, verdict, fix)` (which would save one `LEFT
JOIN` per row, ~+9% of the joins' measured +18% on 1M rows, at the cost of delete-when-empty logic and a CHECK): independent axes keep the `ratings`/`border_marks` templates and independent stamp triggers, which decided it.
Costs stated: the reload on viewer close is a full relist after any Reject (1.4-2.5 s per 1M links); the swipes reject on a single accidental flick (undone by Left then `U`); Left/Right walk through rejects the viewer still
holds (a cheaper alternative: skip `verdict == Reject` entries in viewer navigation while `hides_rejected()` holds, except the one just rejected); R may move to a second reader slot like the facets if its +0.3 s per 1M
links proves too slow while culling (then R can differ from the list under a concurrent scan); `Query` equality is not semantic (`{ verdicts: [Reject], hide_rejected: true }` and `{ …: false }` list the same files and
compare unequal), so `is_empty`, saved-view comparison and `active()` follow the written rules instead of normalising.

## Known consequences (decided, not defects)

- **Catalog only, so less durable than a rating.** A lost or reset catalog loses every verdict and fix mark (a star rating, 5 included, is also in the file and returns on re-import). A verdict is also lost whenever a
  file's identity does not pair: a copy or real cross-volume move (tier 2, `MOVED`, `pair.rs:883-894`, only rebinds a renumbered volume), a folder removed and re-added (`DELETE_UNLINKED`, `removal.rs:102`), and a
  replacement. Identity is (volume serial, `file_ref`), so a rename or move on the same volume keeps it, and a file deleted and restored with the same id is hidden again (`mark_missing` keeps rows). A later option:
  write a reject as `xmp:Rating = -1` (needs `Rating` and the reader, `metadata/src/lib.rs:104`, to learn it).
- **No undo stack and no bulk edit**, as for ratings. Undo is Left, then `U`, while the viewer still holds the list; after it closes and the list reloads, a rejected file is hidden and reached through "show rejected too".
- **Removing a folder from the library** deletes its verdicts and fix marks with its files (the cascade); re-adding brings the photos back unmarked. The removal dialog says so.
- **A replaced file loses its verdict and fix mark** (Step 2). A verdict change does not re-list (R4): a file rejected while rejects are hidden stays in the grid until the next reload (closing the viewer after a Reject
  triggers one). Showing rejects too is saved with the session, so rejects stay shown across a restart.

## Verification

- Batch: all edits, then one `cargo check`, then one test run (`cargo test` per touched crate, with `--features pg-driver/fault` where `just test` uses it). QML: `just qmltest` (sets `QT_QPA_PLATFORM=offscreen` itself,
  `tools/qmltest.py:104`) and `just lint-qml`. `just lint`, `just deny`, `just modgraph`, `just test-qt`, `just test-tools` and `check-linux` only when asked.
- Screenshot references are per-commit recordings (`tools/shots/reference/<sha10>/`, `--record`), not hand-edited. `RatingBar` is in the `viewer-*` scenarios except `viewer-zen`, and the filter bar in `filters`,
  `filters-view0`, `query`, so more than `viewer-rate` changes. Re-recording needs a windowed run (offscreen uses FreeType fonts): ask first. CI's `just shots` on pull requests is `continue-on-error`; pass `--expect
  <scenarios>` for the changed ones.
- Runtime, scratch home only: set a verdict and a fix mark, restart, filter and sort by them; confirm file bytes and `XMP:Rating` are unchanged and no `file_writes` row is queued for either; 5 stars still queues the
  `XMP:Rating` write. Reject a file in the grid: it stays (dimmed) until reload, then disappears (in the viewer, closing reloads); "R rejected hidden" shows; the Reject chip shows the count and choosing it lists the file.
  Cull 200 of 500 in the viewer and close it: the selection lands next to the last viewed file.
- By hand: with the sort box focused, typing `P X Q U E` does not change the sort (`TopBar.qml:106`, `Main.qml:568`); the keys are `Key::Letter` codes (`keymap.rs:60`), so they depend on the layout, as R, F, B and N
  already do (Up and Down work on any layout): check Cyrillic and AZERTY; check `★` rendering, the rating bar in a narrow window and the grid hint line in a windowed run.

## Open items

Written down so none is forgotten. Each line says what is still open; nothing here is decided unless it says so.

### Decisions to confirm with the user

- The "Beyond the literal request" list: Up and Down pick and reject (and the swipes); `replace()` drops every verdict and the fix mark; the viewer reloads on close after a Reject; the `Line` hint model; the successor rule; `SortKey::Verdict`; the hidden count and `ShowRejected`; dimmed rejected cells and the Hud tag; the `★` text glyphs; the cut-borders exclusion; the auto-repeat filter for `N` and `R`; saved `{}` views and `--query` hiding rejects; two tables rather than one.
- Costs the plan accepts: a swipe can reject on one accidental flick; Left and Right walk through rejects the viewer still holds; the close-reload is a full relist after any Reject (about 1.4 to 2.5 s per 1M links); the hidden count adds a second pass (about 0.3 s per 1M); `Query` equality is not semantic.
- Downgrade: an older build opening the new catalog drops every verdict and fix mark silently (the `.replaced` file is the only copy).
- Replace: a NULL `created` does not protect the marks, so a same-volume reuse with a new file id loses them. This departs from decision 4 for the marks and must be recorded in `OPEN_ITEMS.md`.
- Grid has no mouse path to a verdict. Check whether a grid context menu exists; if it does, add the entries.
- Step 0 choices: an out-of-range verdict code shows no symbol; the grid badge's `minimumPixelSize` is 10 (the plan gives none).

### Known gaps the plan accepts

- A file un-rejected during a list load is missing from the list and is never re-read until the next reload.
- The drift of N after such edits lasts until the next reload.
- A rejected cell stays, dimmed, in the grid until the next reload; a verdict change does not re-list.
- The folder tree counts ignore filters, so a folder of only rejects shows N > 0 and an empty grid.
- The Duplicates filter still counts a rejected partner (intended).
- A verdict-sorted list is not re-sorted after an edit until the next reload.

### Not yet verified

- `specta(type = u8)` on enums: checked by reading specta `=2.0.0-rc.28` source only, not by a build.
- Validation results so far: `cargo check --workspace --all-targets` passes; `cargo test --workspace --no-fail-fast --features pg-driver/fault` passed except four tests (fixed in `6184c198`, and each rerun by name; the full suite was not rerun after those fixes); `just lint` exits 0 (`ceee3d4b`, `8f94ce04`, `7e69fa18`); `just qmltest` passes 205 of 205; `just test-qt` and `check-linux` reported green. Still not run: `just perf`, bench regeneration, screenshot re-recording (windowed run), and the runtime checks in the Verification section.
- Performance figures (0.73 s, 2.8 s, 5.2 s, 0.54 s over 1M links; 0.3 s; 1.4 to 2.5 s) come from a simplified schema on SQLite 3.54.1. They are indicative only.
- Rating-bar widths (about 250 to 500 px, 800+ px) are estimates, not measurements.
- `★` in Segoe UI falls back to another font; check in a windowed run.
- Hard-linked photos: one verdict for both links, and R counts both links. Not run.

### Work the plan puts in no step yet

- Step 7 docs: the new `OPEN_ITEMS.md` entry and the three in-place edits to existing bullets; the web client sync design (`INCREMENTAL_SYNC.md`, `WEB_CLIENT_RECONCILED.md`); README and `crates/README.md` updates; `NOTIFICATIONS_DESIGN.md`.
- Bench data: regenerate with `tools/profiling/bench_data.py --replace`, and add verdict rows to its generator to measure the hide.
- `just perf --update` (needs `PG_BENCH_DATA_SOURCE`, runs in Docker): on request only.
- Screenshot references (`tools/shots/reference/<sha10>/`): re-recording needs a windowed run. Ask first.
- Manual checks: the sort box does not take `P X Q U E`; Cyrillic and AZERTY; the rating bar in a narrow window; the grid hint line length; `★` rendering.
- QML tests named in the plan that do not exist yet: `tst_ratingbar`, `tst_topbar`, `tst_filterbar`, `tst_gallerygrid`.

### Choices made during implementation (to check at validation)

- Step 0 (`6eab81b3`): the status bar's `★` needs the font set in Step 4; `describe`'s test pins literal glyphs; `verdict_symbol` is not yet used by any caller.
- Step 1 (`04baca89`): `pub mod verdict;` is placed alphabetically in `lib.rs`; the `VerdictError` variants are `NoVerdict` and `Unknown(u8)`; `lib.rs` gained a module-index line the plan did not ask for. The `Entry` comment fix assumes the const assert at 80 bytes still holds (79 bytes plus padding).
- Step 2 (`f1474f86`): the rebuild's oracle and `copy_batches` both use the new row filters; `replace` logs dropped marks with `tracing::info!` and has no `LOGGING.md` entry; the `point.rs:215` citation was wrong (`grid_entry` is the read path); no verdict or fix row-count helpers were added to `fixture/raw.rs`; the shared `browse/fixtures.rs` library now gives all four files verdicts and fix marks (NULL included), so every user of that fixture sees them and tests that count a default list may need their expectations changed; the rebuild test also asserts the `analysis` count; a replacement with one live same-name row is treated as a replacement. None of Step 2's tests has been run.
- Step 3 (`bb9025e3`, after an amend of its own unpushed first commit): the serving-arm test (every `VALUE_ROLES` entry has a `row_field` arm) was not written, because `row_field` is a cxx-qt method and no Qt-free helper exists; coverage rests on the qmltest and runtime checks. `stubs/pg/gallery/view/GalleryModel.qml` was not touched (no grid test uses it; its `viewed*` properties belong to Step 4d). The verdict and fix emoji badges have no width cap yet, so they can overflow a very narrow cell until the Step 4d size rules land.
- Step 4b (`3ca4fd34`): `Viewer.qml:7,187` still say a rating moves on (Step 7's comments; false until then); the `Event::Rate` doc comment mentions quarter turns and border marks, which is wrong for that event (not named in the plan).
- Step 4c (`fa62809d`, `b4b6ea49`, `4c91044a`, `f5ce81fa`): `Event::ToggleFixInViewer` carries the item (the plan's shape has none, but the shell passes one and `Command::ToggleFix` needs it); the model accessor is `item_fix_target`, not `fix_target`, to avoid shadowing the file-keyed one through Deref; `SetVerdictInViewer` with `None` does not advance (QML never sends it); `crop_gap` has no distinct outcome, so a rejected file reads "skipped" on save and cut; only `Viewer.verdict` was added to QML; the status line now shows rating, verdict and fix symbols with `StatusBar.qml`'s font unset (check `★` and emoji in a windowed run); `keys.rs` doc comments about Up still rating are left for 4d; no test for the `fix_writes` queued-target map or the failed-write path; no test for the auto-repeat filter (it sits in `Shell::key_pressed`). The plan cites `keys.rs:417` for the "Rate 4 (Up)" doc, but that line is `Hint::Play`; the real doc is at `Hint::UpFour`.
- Step 4d (`954d366a`): the Hud does not take a separate rating-symbol property (it still calls `Ratings.symbol`); a verdict of 0 (clear) shows no popup, which is one reading of an ambiguous plan line; a cleared fix shows 🔨 struck through (the plan does not say how "off" looks); the double-click guard also covers clears, since without it a double click on a lit button would clear and then set and advance; `ToolTip.visible` includes `visualFocus` on all bar buttons. Not written: `tst_ratingbar`, and the popup and Hud cases in `tst_viewer`. Only a Rust unit test for the Up/Down mapping and the new hint ids was added. Not checked: whether a grid context menu exists. Not verified: bar width in a narrow window, popup width with five stars, `★` and emoji rendering, info-line length. The swipe is at `Viewer.qml:436` (the plan says 408) and `crates/README.md:495` still says "rate 4 / 1" (Step 7).
- Step 5 (`650fc1d7`, one commit, not the parts suggested: the new `ListFacet` and `SortKey` variants break exhaustive matches in several crates, so a split would not compile): the fix combo lists "needs work" first (`FIX_FIRST = true`, the plan names no value); `verdict_reject!` lives in `pg_model`'s `verdict.rs` as a `#[macro_export]`; maybe and pick use literal codes in `verdict_sql`; `v` and `x` were added to the alias list in the `query` crate header (Step 6.7 rewords it); the hide guard is not added, and the spot is between the name clause and `if sql.is_empty()`; the "session with `verdicts:[9]` falls back to default" test is not written (only the model-level serde failure is tested); the wording-only ids were added to `desktop-shared/src/words.rs` by hand; verdict emoji chips use the default font and rely on fallback (check in a windowed run).
- Step 6.1 (`9b90a792`, after an amend of its own first commit to drop a trailer it had added without an attribution line): `describe_pseudo.rs` got a second query with the flag off, not the plan's literal change, because the literal holds verdict filters and the new words would not render; about 15 read-test sites use an `all_files()` helper (flag off) instead of editing each expectation; `lists_are_made_at_their_size` uses `all_files()`, so its default-query case fails until 6.4; the `SEARCH v USING INTEGER PRIMARY KEY` pin is the agent's reading of the plan and has not been compared with a real query plan (if it fails, suspect the pin first); the `Query` struct doc and `is_empty` doc are still stale (6.7); `grid_entry` and `grid_entries` have no hide condition (the recorded 6.5 gap).
- Step 6.2 (`4e780f2f`): the map is built over a window of old links, not from the whole new list (the whole-list reading would grow with the library); the anchor is still found with the linear `position_of`; the held-list test is grid-level and does not need the close-ordering fix (item 5), which is not done, so closing the viewer still uses the pre-viewer `current` and the "cull 200 of 500 and close" check will not hold until item 5; the search costs about log2(distance) full passes over the new list when nothing after the current item survives; the call site is `model.rs:235` and the tests are at `grid.rs:894-916` (plan drift).
- Step 6.3 (`0736f0e9`): `showRejected()` in `Main.qml` has no caller until the 6.4 button is wired; no dedicated test was added for a second toggle restoring the hide, or for the selection surviving a toggle (the plan's case is the existing every-change test); `listing_event` is at `controller.rs:650` (plan said :637).
- Step 6.4 (`c8e09592` Rust, `57ad2d96` QML and wording): `ui-rejected-hidden` and `ui-files` are plural-aware ("1 rejected file hidden"), not the literal "R rejected hidden"; `ui-show-rejected-too` is a new tooltip id; `set_hides_rejected` is implemented here (item 5's drop logic is not); sizing keeps the bound-then-shrink policy; the empty-list button is a sibling under the label; the plan's "negation of `shows_rejected_too()`" is inconsistent (that negation is `hide || verdicts non-empty`), so the code uses `hide_rejected && verdicts.is_empty()`, which is the plan's intent; `lists_are_made_at_their_size` needs no change now; no QML test covers the top bar or grid empty state; the QML stub `GalleryModel` has no `hidden` property.
- Step 6.5 (`ce928ed5`): only Rejects written from an open viewer set the reload flag (the plan's "any Reject" would reload on every grid `X`, which contradicts its own verification step); known race: if Esc is handled before the queued `set_verdict` runs, the reload is missed and the cell stays until the next reload; the close-select race is fixed by ordering (the held apply is queued after the select, and a reload posted before the held apply drops a stale held list), not by resolving the select by link, since `Command::Select` carries only an index; the model-level tests (viewer reload on close, X then Esc reloads once, selection anchors on the last viewed photo) need the desktop build and were not written; the let-chain in `Grid::reloaded`, the cxx-qt signal from `viewer_closed` and the `debug_assert` path are unverified.
- `docs/reference/NOTIFICATIONS_DESIGN.md:241` lists only rating, rotate and mark-border as edit-failed sites. It needs updating in Step 7.

### Outside this change

- `docs/plans/NTFS_MFT_SCAN_PLAN.md` fails `check_doc_refs.py` at HEAD: its Record line says "design as of commit", not "content as of commit". It also has uncommitted edits in the working tree that are not from this plan.
- `tools/lint.py` runs more than the plan's list: `uv lock --check`, `npm ci --dry-run`, ruff, and `check_ffmpeg_pin.py`.
