# Plan: live scan view, the tree and grid fill in as a folder is scanned

> Record: content as of commit `e052e396`, 2026-12-08.
> (2026-12-18: 83 commits have landed since then (`git rev-list --count e052e396..HEAD`; the review's count of 16 was wrong), including `77b557b0`, `34674adb`, `1f962907` and `856bea70`. The code cited below has moved, and the notes say where.)

Line citations were checked against `main` at `e052e396` (2026-12-08; 2026-12-18: re-checked in this pass, e.g. `write_batch` is at `crates/scan/src/walk.rs:838`, `ScanWriter::enter` at `crates/catalog/src/writers.rs:677`, and `SeenCount::add` at `crates/catalog/src/seen_count.rs:177`). "User decision" marks the user's own decisions. Step numbers are build steps, in build order (Steps, below).

## Status

One row per build step. A row changes state only when its evidence (a commit, a file and line, or a test) is recorded in the row. A partly built row is split into subrows (IDs such as 2a), and each subrow is Built or Not built.

| ID | Task | State | Evidence | Next |
|---|---|---|---|---|
| 1 | The batch asks the disk before its transaction (user decision 2026-12-08) | Not started | — | `ScanLease::batch_questions`; ask-then-retry in `write_batch` |
| 2 | Pair as you go: `settle_batch`, `Tx::commit_batch`, settled marks, clear stamps `changed` | Not started | — | Equivalence property test first (Verification) (2026-12-18: settled-at-write marks have landed for first imports. A walk of a folder with no link writes its new files `unpaired = 0` and marks them SETTLED (`crates/catalog/src/seen_count.rs:25`, `Settling` at `:31`) (`77b557b0`), and a continued first import does the same for the folders it makes (`856bea70`). `settle_batch` and `commit_batch` still do not exist, so "Not started" stays right for the general rule. See `docs/plans/FAST_FIRST_IMPORT_PLAN.md`.) |
| 3 | Hide unsettled rows (grid, facets, tree); import skips them | Not started | — | Lands with step 2, never before it. The tree already reads `folders.present` (`STARTUP_PLAN.md` 1.1); what is left for it here is to take the hidden links away |
| 4 | Batches written by size or age (`BATCH_AGE`); `take` deadline | Not started | — | — |
| 5 | `Control::catalog_changed` → `Change::Recorded`, runner wiring | Not started | — | — |
| 6 | Background reader lanes | Not started | — | — |
| 7 | Refresh scheduler in the controller; events, commands, replay version | Not started | — | — |
| 8 | Background grid list: no spinner, keep top item and offset, hold while moving | Not started | — | — |
| 9 | Tree without a model reset; auto-open only on the first tree | Not started | — | — |
| 10 | Facets on the scheduler | Not started | — | — |
| 11 | The pump reports `LibraryChanged`; QML `onScanned`/`onImported` removed | Not started | — | — |
| 12 | Tracing: `ui.refresh` per target, `ui.refresh.walk`, scan batch fields | Not started | — | — |
| 13 | Docs in code and in the plans named in step 13 | Not started | — | — |
| 14 | Measure, then fix `BATCH_AGE`, floors, `K_READ`, `K_APPLY`, the 15 s budget | Not started | — | Values chosen, not measured |
| 15 | Verification (tests and the offscreen run) | Not started | — | — |

## Context

Importing a large folder shows nothing until the whole walk ends. The rows are already committed every 10 000 entries (`write_batch`, `crates/scan/src/walk.rs:704`; 2026-12-18: `write_batch` is at `crates/scan/src/walk.rs:838`, and its Walker method at `:1531`; the 10 000 figure is `BATCH` in `crates/scan/src/pace.rs:11`), and browse reads only filter `links.missing = 0`. But the UI is told only by `Change::Scanned`, which `crates/library/src/passes.rs:284` publishes after `pg_scan::scan` returns.

Simply publishing more often would be wrong in three ways:

1. **Data safety.** A file the scan has just added is `unpaired` until the end-of-walk pairing (`crates/catalog/src/pair.rs`). (2026-12-18: not for every walk. A first import's walk, and a walk that continues a stopped first import (for the folders it makes), write new files settled (`unpaired = 0`, the `SETTLED` mark: `crates/catalog/src/seen_count.rs:13-19`, `writers.rs:159-172`). Other walks still write new files unpaired.) That pairing may delete it, with the old row taking its identity. A fresh row with children is never paired (`pair.rs:20`; 2026-12-18: the sentence is on line 21 of `crates/catalog/src/pair.rs`; line 20 starts with the candidate-count rule), so rating, turning or rejecting one mid-walk orphans the old row's ratings and analysis for good. Mid-walk the grid also shows duplicates: old row and fresh row at one name, or every file twice on a renumbered volume. The import's work query (`crates/catalog/src/cursors.rs:758`) already analyzes unsettled rows after a failed walk, with the same effect.
2. **Disruption.** Every reload resets the tree model, losing scroll and auto-opening single-child chains of partial trees. It also snaps the grid to the selection or top row, blinks the spinner and "Loading…", drops a pending Reveal, and lists a half-typed query.
3. **Starvation.** The reader cancels a running read of the same kind (`crates/app/src/reader.rs:300`). The tree read is a count over all links, 53.6 s cold at 559k. (2026-12-18: the 53.6 s figure is from 2026-12-01, an earlier whole-files count query, before the files/links split in `ae11be8c` (2026-12-03); `docs/plans/BOUNDED_MEMORY_PLAN.md:1914` says so, and row 7.11 (`:303`) says the tree now reads `folders.present`, so this sentence describes an old query.) So reloads faster than a read never land, and a background read blocks the user's reads.

Also, batches are only written by size, so a slow or sparse tree commits nothing for a long time.

**Outcome:**

- Rows appear about once a second as the walk goes, and every visible row is final: never deleted or re-identified later, and never a duplicate.
- Refreshes are paced by how long reads take and never disturb the user.
- The batch transaction no longer touches the disk while holding the write lock (user decision).

**Verified corrections from the investigation:**

- `links.mid` already follows a folder move: `FOREIGN KEY(folder_id, mid) … ON UPDATE CASCADE`, `crates/catalog/src/baseline.sql:403`, with foreign keys on. So the tree and the grid agree mid-walk; only a test is added.
- `folders.present` (`baseline.sql:310`, triggers at `:856`) is exact. The tree reads it, in O(folders), and so does the grid's total (`STARTUP_PLAN.md` 1.1 and 1.2).

## Design in one paragraph

**Scan side:**

- The batch writer asks the disk before its transaction.
- At commit it settles every new file whose pairing outcome can no longer change (*pair as you go*). The rest are deferred and hidden from browse until the end-of-walk pass settles them, and the import skips them.
- Batches are written by size **or age** (1 s).
- After each commit that changes what the views show, the lane's `Control` fires a new hook. The runner turns it into `Change::Recorded`.

**Desktop side:**

- The controller (Qt-free `pg_client`) owns a refresh scheduler, with one slot per target (grid, tree, facets).
- Reads are completion-driven: at most one in flight, spaced by measured read time, deferred while the user types, a reveal waits or the viewer is open. They never cancel a user read.
- Background reads run on their own low-priority reader threads.
- A background grid list keeps the top file and its pixel offset, shows no spinner and is held while the view moves.
- The tree applies row inserts and removes instead of a reset.

---

## Steps (implementation order)

### 1. The batch asks the disk before its transaction (user decision)

Today `ScanWriter::enter` and `record_file` call `holds`/`holds_file` inside the write tx (2026-12-18: `ScanWriter::enter` is at `crates/catalog/src/writers.rs:677` and `record_file` at `:800`; the calls are at `crates/scan/src/walk.rs:894` and `:913-915`) (`crates/catalog/src/writers.rs:469-504, 559-…`, called at `crates/scan/src/walk.rs:758-780`), and `OnDisk` reads the disk (`crates/scan/src/holds.rs:40-54, 74-91`).

- **`crates/catalog`:** add `ScanLease::batch_questions(&self, folders: &[(Location, Option<FileIdentity>)], files: &[(FolderLoc, FileIdentity, &Name)]) -> Result<Questions>`. It runs, read-only and outside any write tx, the lookups at the two decision points:
  - a new folder row's `places_of(identity)` (`writers.rs:507`; 2026-12-18: `places_of` is at `crates/catalog/src/writers.rs:715` now), filtered as `enter` filters (same volume, not leased by another walk);
  - a file listed at a name it has no link at: its `unseen_links` places (`link_to_move`, `writers.rs:212-236`; 2026-12-18: `link_to_move` is at `crates/catalog/src/writers.rs:411-435`).

  It returns the `(place, identity, Kind{Folder,File})` set. Its size is bounded by the batch.
- **`crates/scan/src/walk.rs` `write_batch`:**
  1. Ask `holds` for every question outside the tx, into an `Answers` map.
  2. Open the tx, and run the writer with a closure that answers from the map and records any **miss**. A miss means a row changed between the pre-pass and the tx.
  3. On misses: roll back, ask the missed questions outside the lock, retry.
  4. After 3 rounds, commit with the writer's existing "can't tell ⇒ still holds" answer (`true`), logged at debug with the count.
  5. The tallies `scan.holds` move out of the tx; add a `scan.batch_ask` step.
- **Docs:** fix the claim in `crates/scan/src/lib.rs:17,28`, which becomes true.

### 2. Pair as you go (catalog + walk)

Settle at commit time exactly the fresh rows whose end-of-walk outcome is already fixed. Leave the rest `unpaired` for the existing end pass.

- **`crates/catalog/src/pair.rs`:** new `pub(crate) fn settle_batch(tx, held, ids) -> Result<(Pairing, u64 /*deferred*/)>`.
  - It runs in id order over the batch's new rows. It reads them with `fresh_rows` columns (`:938-948`; 2026-12-18: the columns are now the `FRESH_ROWS` constant at `crates/catalog/src/pair.rs:927`, and `fn fresh_rows` is at `:956`) and requires `unpaired = 1 AND NOT has_children`.
  - Let `P` be F's place (the `file_link!` link: folder, exact name) and `S` the walk's seen set (`temp.scan_seen`). For each fresh row F, three tests:
    - **Volatile:** another row with an identity (`volume NOT NULL`) has a link at P (missing or not) and is not in S. This covers tier 1, tier-3 clause 2, and rows that may later be seen, moved or displaced.
    - **Shared:** a stable candidate T has any other link.
    - **MovePossible:** a row on another volume with F's `file_ref`, not in S, with any link under the root. This is a conservative tier 2: no size, mtime, ext or created filters, which can only remove candidates. It reads `all_volumes` once per batch (`:912`; 2026-12-18: `fn all_volumes` is at `crates/catalog/src/pair.rs:914`, and `:912` is its doc comment).
  - If none of the three holds, look at T = rows at P with `volume IS NULL AND unpaired = 1` and a differing or unknown `created` (`REPLACED_BY` clause 1):
    - |T| = 0: clear.
    - |T| = 1: `replace` (`:1116`; 2026-12-18: `fn replace` is at `crates/catalog/src/pair.rs:1124`).
    - |T| ≥ 2: count as ambiguous and clear.
  - Otherwise defer.
  - The place query seeks `links_mn` like `SAME_NAME` (`:867`; 2026-12-18: `const SAME_NAME` is at `crates/catalog/src/pair.rs:868`).
  - **Clearing** stamps the change number: `next_seq!()`, then `UPDATE files SET unpaired = 0, changed = seq!() … RETURNING id`, then `UPDATE temp.scan_seen SET unpaired = 0`. (2026-12-18: the cleared row's mark is 0, the paired value, not SETTLED (2). `take_identity` writes the taken row into `temp.scan_seen` with mark 0, the paired value (`crates/catalog/src/pair.rs:1113`); a SETTLED mark would make a later displace un-settle it.)
  - Add `Pairing.cleared`.
  - The end-of-walk clear (`:466-475`) also stamps `changed`.
- **Soundness argument** (from the design review; the property test in step 15 is the gate). For a complete walk the batch decision equals the end decision:
  - no new link appears at P after its batch: a name is listed once, `TAKE_PLACE`/`take_names` write elsewhere, and other walks are disjoint by lease;
  - identity-less rows change only through pairing, which Shared excludes;
  - S only grows;
  - end-of-walk tier-2 candidates ⊆ MovePossible;
  - batch order = id order (`FLUSH_FILES … ORDER BY n`, `writers.rs:59`; 2026-12-18: `const FLUSH_FILES` is at `crates/catalog/src/writers.rs:166`, with `ORDER BY n` at `:171`).

  Settled rows never rely on "unseen ⇒ gone", so the rule holds for stopped walks too.
- **`crates/catalog/src/writers.rs`:**
  - `flush_staged` (`:80-119`) returns the new ids it already reads by `RETURNING`. (2026-12-18: `flush_staged` is now `crates/catalog/src/writers.rs:206` and writes an in-memory `Stage`; `RETURNING id, volume, file_ref, unpaired` is at `:172`, so each new id comes back with whether it was written settled.)
  - `ScanWriter` gets a `view: &Cell<bool>` set on any view-visible write: `write_changed`, `write_moved`, displacement, `kind_changed`, a staged link of a known file, `backfill`, `move_folder`, and a `respell` that rekeyed (make `respell_row` report it, `crates/catalog/src/tree.rs:325`).
- **`crates/catalog/src/tx.rs`:** `Tx::commit_batch(self, scan, root) -> Result<BatchCommitted { pairing, deferred, view_changed }>` runs `flush_staged`, then `settle_batch`, then commits. `Tx::commit` stays for other callers.
- **`crates/catalog/src/seen_count.rs`:** `Marks` counts settled rows; `SeenCount::add` subtracts them from `fresh` (`:57-69`), so the end pass's total is net. (2026-12-18: `SeenCount::add` is at `crates/catalog/src/seen_count.rs:177`. Settled rows are already kept out of `fresh` from the start: `Marks::count` (`:108`) counts a settled insert as seen but not fresh, and `Marks::unsettle` (`:128`) moves settled rows back to fresh.)
- **`ScanLease::absorb_pairing(&self, into, batch)`:** absorb, then `spill_outbox`. It keeps the id lists ≤ two pages (`pair.rs:54`), so they stay bounded in N.
- **`crates/scan/src/walk.rs`:**
  - `write_batch` calls `commit_batch` and absorbs into the walk's `partial` Pairing. `Walker` borrows it, so `classify` (`crates/scan/src/run.rs:229`; 2026-12-18: `fn classify` is at `crates/scan/src/run.rs:271`) still hands committed ids over on failure.
  - `walk_leased` absorbs the end pass instead of assigning (`:2180,2183`; 2026-12-18: the assignments are at `crates/scan/src/walk.rs:2360` and `:2363`, and `walk_leased` is at `:2146`).
  - `passes.rs` `after_pairing` (`:127-176`) is unchanged; it already handles `deleted_ids`/`replaced_ids`/outbox.
- **Decisions taken** (most proper = exact equivalence):
  - Tier 1 stays end-of-walk: a candidate's volume may be mounted under the root. The old row stays visible meanwhile.
  - A new file at a *missing* row's name stays deferred: the missing file may still be found elsewhere in the walk.
  - Rows of a relist that fails partway are settled by the same sound rule. This is the one documented change: today they stay unpaired.

### 3. Hide unsettled rows; the import skips them; the tree reads `folders.present`

- **`crates/catalog/src/sql.rs`:** `has_children!` takes a table alias (the no-arg form stays as `files`). Add `shown!("f")` = `(f.unpaired = 0 OR has_children(f))`. Unpaired rows with data (`unpaired_with_data`) stay visible.
- **`crates/catalog/src/browse/read/grid.rs`:** `AND shown!("f")` in `grid_sql` and the hidden count (`hidden_sql`). `f` is already joined in both, so this adds no cost. The total (`total_sql`, the sum of `folders.present`) stays as an upper bound.
- **`crates/catalog/src/browse/read/facets.rs:56`:** same predicate.
- **`crates/catalog/src/browse/read/tree.rs`:** `FOLDER_COUNTS` already reads `folders.present` (`STARTUP_PLAN.md` 1.1). Take a per-folder count of hidden links from it, found through `files_unpaired` (`baseline.sql:514`, O(unsettled)), and keep only folders with a positive result.
- **`crates/catalog/src/cursors.rs:758`:** the import probe (and the matching work feed) adds `shown!("f")`, so an unsettled row is analyzed only once settled.
- **Lookups audit, `crates/catalog/src/lookup.rs`:** `file_by_location` (`:178`) prefers shown rows; `find_by_stamp` (`:137`) excludes unsettled rows; check `files_under` (`:204`) and the details/state reads by id.
- No schema change, so no migration.

### 4. Batches written by size or age

- **`crates/scan/src/pace.rs`:** `BATCH_AGE = 1 s`, `Pacing.batch_age`; `pacing_of` (`crates/scan/src/run.rs:116`; 2026-12-18: `fn pacing_of` is at `crates/scan/src/run.rs:129`) sets it.
- **`crates/scan/src/walk.rs`:**
  - `Batch` gets `opened: Option<Instant>`, set by small push methods that replace the direct pushes (`:866, 1410, 1455, 1506, 1608, 1646, 1673`; 2026-12-18: the direct pushes are now at `crates/scan/src/walk.rs:1002, 1578, 1623-1624, 1674, 1775-1776, 1814, 1841`).
  - `Batch::due(pacing)` = `entries >= batch || opened.elapsed() >= batch_age`, used in `after_folder` (`:1371`) and `in_listing` (`:1658`; 2026-12-18: the checks are at `crates/scan/src/walk.rs:1539` (`after_folder`) and `:1826` (`in_listing`)).
  - `take` (`:414-462`; 2026-12-18: `fn take` is at `crates/scan/src/walk.rs:475` and its call site at `:2240`) gets a deadline and returns `Taken::Due`, so an aged batch is written while the walk waits on a slow worker listing (loop at `:2060`).
  - Tracing: `batch_age_ms` in `scan.config`; `settled`/`deferred`/`aged`/`view_changed` on "scan batch written"; a nested tally `scan.batch_settle`.
- Tests set `batch_age` explicitly: `ZERO` = a batch per folder; an hour = size only.

### 5. The signal: `Control::catalog_changed` → `Change::Recorded`

- **`crates/jobs/src/control.rs`:** `Family.on_catalog`, `Control::on_catalog_change(hook)`, `Control::catalog_changed()`, set-once and unthrottled, like `on_ledger_change`/`ledger_changed` (`:481-491`).
- **`crates/model/src/job.rs`:** `Change::Recorded`, documented as "a walk committed rows the views show; it goes on, and `Scanned` says it ended".
- **`crates/scan/src/walk.rs`:** call `ctl.catalog_changed()`:
  - after a `commit_batch` with `view_changed || cleared + replaced > 0`;
  - after the end pairing when `rebound + replaced + cleared > 0`;
  - after `mark_missing` when `missing > 0`.

  The end pass's own pages don't signal; `Scanned` follows at once.
- **`crates/library/src/runner.rs:197-202`:** `root.on_catalog_change(move || changes.publish(Change::Recorded))`, in a small testable fn.
- No backend throttle: the event is idempotent, the pump coalesces, and the bus drops oldest.

### 6. Background reader lanes

**`crates/app/src/reader.rs`:**

- `Reader::start(path, name, Priority)`.
- `Reading` gets one lazily started lane per refresh target (`catalog-refresh-grid|tree|facets`, `BelowNormal`, `crates/platform/src/priority.rs`).
- `Reading::refresh_session(Target)` and `Session::cancel(kind)`; `stop` stops the lanes.
- User reads stay on today's reader, so they never queue behind a background tree or facets read.

### 7. The refresh scheduler in the controller

- **New `crates/client/src/controller/refresh.rs`** (no clock; `now_ms` in, like `deadlines.rs`).
  - `Target {Grid, Tree, Facets}` and `Cause {Recorded, Scanned, Imported}`. `Imported` doesn't dirty the tree.
  - One `Slot` per target: dirty, in-flight (user or background, generation), landed time, last read/apply time, failures, stats.
- **Issue rule:** a background read starts only when all of these hold:
  - nothing is in flight for the target;
  - `now ≥ landed + spacing`;
  - the start is over;
  - for the grid: no `ApplyQuery` pause armed, no reveal waiting (`controller.rs:320`), viewer closed;
  - for facets: they are shown (`filters_open || query.active() > 0`); unshown facets drop their dirty mark.
- **Spacing:**
  - `clamp(max(FLOOR[T], 4×last_read, 20×last_apply) << failures, FLOOR[T], 300 s)`, with `FLOOR = {grid 1 s, tree 2 s, facets 3 s}`.
  - A terminal cause (`Scanned`/`Imported`) uses the floor.
  - A target whose last read exceeded 15 s waits for the terminal cause instead of reading mid-walk.
  - All constants are confirmed in step 14.
- **User reads win:**
  - every `open_list`, the new `Event::FacetsAsked`, and the start's tree read mark the slot in-flight(user), cancel its timer and absorb its dirty state;
  - a user `OpenList` makes the shell cancel the background grid read;
  - a background read is never issued while anything is in flight for its target.
- **`crates/client/src/controller/deadlines.rs`:** `Timer::Refresh(Target)`, `arm_at`, `is_armed`. `Controller::update` (`:404-484`) ends with `poll_refresh(now)`; `flush` drops refresh timers.
- **`Controller::pending()`** (`:394`) also counts background work in flight or dirty-blocked-by-spacing. It does not count work held by the viewer or unshown facets, so the screenshot settle (`crates/desktop-shared/cpp/screenshot.cpp`) waits for the final refresh and never hangs on the viewer.
- **New events:**
  - `Event::LibraryChanged(Cause)`;
  - `Event::ListShown{…, apply_ms, failed}`, with `#[serde(default)]` on the new fields;
  - `Event::FacetsAsked`, `Event::FacetsCounted`;
  - `TreeLoaded`/`TreeFailed`, now sent on every newest landing.
- **New commands:** `Command::OpenList{…, refresh: Option<RefreshNote>}`, `Command::ReadTree(RefreshNote)`, `Command::CountFacets(RefreshNote)`.
- `Event::Reload` remains for user reloads only.
- Bump `REPLAY_FORMAT_VERSION` (`crates/model/src/versions.rs:57`) and re-record `crates/client/tests/replay/session.jsonl`.

### 8. Background grid list

- **`crates/client/src/grid.rs`:**
  - `request(keep, in_flight, generation, background)`. A background request never takes over a user request in flight; this fixes `:379-386` resetting `keep`/`edited`.
  - Add `in_flight()`, `mark_shown`, and `arrive(..., Hold{viewing, moving})`: a background list is held while the view moves or the viewer is open, a user list only for the viewer, as today (`:437-451`).
  - `selection_after` (`:659`) falls back to `nearest_listed` (`:681`) for a vanished top anchor.
- **`crates/desktop-gallery/src/gallery/model.rs`:**
  - `open_listing(…, background)`: no `set_loading` for background lists; reads on the grid lane.
  - The edit paths in `gallery/edits.rs` pass `grid.in_flight()` instead of `loading`.
  - `show_list`: `stale_details()` instead of `forget_details()` for background lists (no "Loading…" flicker, `gallery_state.rs:243`).
  - It stores a `Placement`: Keep{top item, pixel offset} for background lists; Contain(current) / Beginning(anchor) / Top for user lists, as today.
  - `place_list` becomes `place_shown()`, emitting `placeRequested(item, mode, offset)`.
  - Add a `viewMoving` property; `set_view_moving(false)` calls `apply_held`.
  - `gallery.rs` `APPLIED` carries `{generation, failed, apply_ms}`.
- **`crates/desktop/src/shell.rs`:**
  - `Command::OpenList` (`:885`): a background list opens its `ui.refresh` span and skips `listing_changed`; a user list cancels the background grid read.
  - `reload_all` (`:510`) is removed. `ReadTree`/`CountFacets` raise `treeReadRequested`/`facetsRefreshRequested`.
- **QML** (`docs/plans/QML_FUNCTION_PLACEMENT.md` rules: QML reports geometry, Rust decides):
  - `Main.qml` `onAboutToLoad` (`:105`) writes `anchor`/`anchorOffset` only; `onPlaceRequested` switches on mode; `gridLoaded` calls `placeShown()`; `viewMoving` is bound to `grid.moving`.
  - `GalleryGrid.qml` gets `topOffset()`, `keepAt(row, offset)` and `readonly property bool moving` (drag, wheel or scrollbar).
  - `WheelListView.qml` gets `readonly property bool wheeling`.
  - Update `QML_FUNCTION_PLACEMENT.md`.

### 9. Tree without a model reset

- **`crates/client/src/tree.rs`:**
  - `prepare(&self, FolderTree) -> Replacement{…, plan: RowsPlan{removed, inserted, changed}}`, plus `remove_rows`, `swap_in` and `insert_rows`.
  - Expansion is carried by key, as now (`:86-93`).
  - Single-child chains auto-open **only when the shown tree had no folders**. This replaces "when none survived" (`:95-104`), so a user's collapse-all stays collapsed.
  - The plan is a merge walk of the old and new visible rows, both in key order (`crates/model/src/tree.rs:40,148`), comparing `All < DriveRoots < Folder(key)`. It costs O(V_old + V_new), with memory O(visible rows).
- **`crates/desktop-library/src/folders.rs` `apply` (`:215`):**
  - The first tree resets.
  - Later trees apply the removals (highest first), then swap, then the inserts (ascending), then `dataChanged`, with no `RefCell` borrow held across a signal.
  - A failed later read emits `loaded(false)` instead of returning silently (`:229`).
  - `refresh()` reads on the tree lane with its own ticket and no reveal. `ui.tree.read` logs the inserted/removed/changed counts.

### 10. Facets on the scheduler

**`crates/desktop-search/src/filters.rs`:**

- `count_facets` (`:251`) reports `controller::facets_asked()`.
- New `refresh_counts()` keeps the counts shown (no `supersede`/`ask_facets`) and reads on the facets lane.
- `counted()` → `Event::FacetsCounted`.

### 11. The pump

**`crates/desktop-library/src/library.rs`:**

- `Changes` gets `recorded`.
- `on_pass` reports `LibraryChanged(Recorded|Scanned|Imported)` through a new `desktop-shared::controller::report(event)`, which queues into `Shell::dispatch` and re-arms the timer (`crates/desktop/src/shell.rs:756`).
- `scanned` keeps `set_scan_pending(false)` + `load_roots()`. `Recorded` touches neither.
- The removal paths (`:471-480`) report `Scanned`.
- The QML `onScanned`/`onImported` handlers and those signals are removed (`Main.qml:180-181`, `library_bridge.rs:43`).

### 12. Tracing

- **New `desktop-shared::refresh_trace`:** one INFO `ui.refresh` span per target.
  - Opened with `target, reason, causes, absorbed, waited_ms, spacing_ms`.
  - Closed with `read_ms, apply_ms, items, outcome{shown, held, failed, superseded}`.
  - It replaces the single replaced-on-next span in `crates/desktop-gallery/src/gallery.rs:59-74`.
- **`ui.refresh.walk`** on each `Scanned`: per-target issued/coalesced/absorbed/deferred-by-reason.
- Scan side: the fields in step 4. Document them in `docs/reference/LOGGING.md`.

### 13. Docs

**In code:**

- `crates/catalog/src/pair.rs` module docs (`:1-28`) and `Pairing`;
- `crates/scan/src/lib.rs` (`:13-43`), the `crates/scan/src/walk.rs` header (a new "Batches" section), `crates/scan/src/pace.rs`;
- `crates/catalog/src/writers.rs:55,547`, `crates/catalog/src/tx.rs:83`, `seen_count.rs`; (2026-12-18: `writers.rs:55` is `STAGE_ROW` now and `:547` is inside the `ScanWriter` struct; the `Tx::commit` doc is at `tx.rs:95-98` and `pub fn commit` at `:99`)
- the browse tree, grid and facets docs;
- `crates/client/src/tree.rs`, `crates/client/src/controller.rs`, `crates/app/src/reader.rs`.

**Plans:**

- `GUI_THREAD_PLAN.md:996-999` and R3 `:490-498`: superseded by the scheduler.
- `DECODE_ONCE_PLAN.md:936-941`: the tree refresh is per change, adaptive, not per `Round`.
- `BOUNDED_MEMORY_PLAN.md:1735-1743` (stamp rule), `:1783`, `:1811`, and row 7.11 (`folders.present` now read). (2026-12-18: three lines were added above these passages, so they are at `:1738-1746`, `:1786` and `:1814` per the diff from `e052e396` to HEAD.)
- `OPEN_ITEMS.md:148` (cause closed: rows are hidden and not imported until settled) and `:161`.

### 14. Measure, then fix the constants

- Use the synthetic scan bench (`pg_scan::scan_with`, feature `bench`) for the batch hold time with settling and asking, and the `scan.batch_settle`/`scan.batch_ask` tallies, against the existing 200k-walk hold-bound test (`crates/scan/src/tests.rs:874`; 2026-12-18: the test is `no_write_transaction_of_a_200_000_file_walk_holds_the_lock_long` at `crates/scan/src/tests.rs:915`).
- If settling pushes holds toward the bound, settle in a second tx right after the commit; the hide rule keeps the gap invisible.
- In an offscreen run (step 15), read the `ui.refresh` read/apply times and confirm or adjust `BATCH_AGE`, the floors, `K_READ`, `K_APPLY` and the 15 s budget. Record them in the plan's Status table.

---

## Verification (step 15)

Build and test natively on Windows with plain `cargo` from PowerShell (no QT_DIR/PG_QT_DIR/PATH changes). Batch the checks after the fixes, not after each one. Lint and check-linux run only if asked.

**Catalog (`cargo test -p pg-catalog`):**

- `settle_batch` unit tests: a new file at a free place clears in its batch; a live unseen row at the name defers, and tier 3 at the end replaces it; renumbered rows are deferred and hidden, the old row shown, then rebound at the end; a displaced row with one link is replaced in-batch; one with two links defers; two displaced rows are ambiguous and cleared; a possible move origin defers, and tier 2 rebinds it; a clear stamps `changed`.
- **Equivalence property test** (`crates/testrng`): random old rows (live, missing, displaced; 2-3 volumes; created known or unknown; 1-2 links) and random walks split into random batches. "commit + end pairing" and "commit_batch + end pairing" must give the same canonical dump: files without seq/changed, links without ids, children tables, pairing totals, and the union of replaced/deleted ids. This is the gate for step 2.
- Browse/import: unsettled rows hidden from the grid, hidden count, facets and tree under both path rules; unpaired-with-data rows stay visible; the import skips unsettled rows; the tree from `folders.present` equals the old count query on fixtures.
- A moved folder's grandchild links take the new `mid` (the cascade).

**Scan (`cargo test -p pg-scan`):**

- On-disk catalog, 0 workers, `TreeListing::on_listing` opening a second connection: earlier folders' rows are visible and none unsettled.
- A renumbered volume lists each file once mid-walk.
- The hook fires per view-changing batch, and 0 times on an unchanged rescan.
- `batch_age` ZERO gives a batch per folder; an hour gives one batch; an aged batch is written while waiting on a slow worker.
- Holds are asked outside the tx: a `Holds` fake asserts that no write tx is open (`WriteHolds::watch`, `crates/catalog/src/fixture.rs:88`), and a row changed between pre-pass and tx causes a retry.
- A stopped walk leaves only its deferred rows unpaired.
- The 200k hold-bound test still passes.

**Jobs/library:**

- The `Control` catalog hook is set once and shared by the lanes.
- The runner wiring publishes `Recorded`, not `Scanned`.
- An integration test via `Runner::start_with_drives` with a subscribed bus: `Recorded` arrives before `Scanned`.

**Client (`cargo test -p pg-client`):**

- Scheduler tests with a fake clock: coalescing, landing + spacing, a slow read widens the gap, a terminal cause uses the floor, the 15 s budget, failure backoff, user-read absorb, unshown facets, `pending()` excluding viewer holds.
- Controller tests (new `tests/controller/refresh.rs`): a background refresh keeps a waiting reveal and never lists a half-typed query; a user read supersedes and is never superseded; the viewer defers and closing issues; no tree refresh before `Started`; `Flush` issues nothing; generations rise.
- Tree law (`tests/tree_laws.rs`): applying removed (desc), swap, then inserted (asc) to the old rows gives the new rows, every range is in bounds, `changed` is exact, and ops ≤ V_old+V_new. Collapse-all stays collapsed; the first tree auto-opens.
- Grid laws: `in_flight`, holds, the nearest-anchor fallback.
- The replay test with the re-recorded session.

**QML (`tools/qmltest.py`):** `keepAt` keeps the top row's offset across inserts above; `wheeling` and `moving`; inserts above keep the visible delegates and `currentIndex`.

**End to end (offscreen, scratch only):**

- Set `QT_QPA_PLATFORM=offscreen` and point `PG_HOME`/`PG_CATALOG_DIR`/`PG_PREFS` at a scratch dir. Generate a synthetic library of about 50k small images over about 2k folders. Never use `D:/PhotoGallery` or the real catalog.
- Run with `--add-folder=<scratch lib>` and debug logging. In the log, check:
  - `scan batch written` about once a second with `settled ≈ new files`;
  - `ui.refresh` spans per target never overlap, their gaps ≥ spacing, and they grow with `read_ms`;
  - the tree applies show insert/remove counts (no resets);
  - one final refresh per target after `Scanned`;
  - no `ui.dispatch_slow`.
- While it scans, use the test hooks to open the viewer, type a query and do a Reveal. Then run `--screenshot` to confirm the settle waits for the last refresh.
- A windowed run, to watch it fill in visually, only if the user asks.
