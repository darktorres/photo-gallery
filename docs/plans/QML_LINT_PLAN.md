# QML lint: the 211 warnings

> Record: content as of commit `399ac1ce`, 2026-12-18.

The gate is `just lint-qml` (`tools/lint_qml.py`): qmllint and qmlcachegen over the QML of the desktop crates, failing on
any warning. Its rule is that every binding and function compiles to C++, with none left to the interpreter. The last full
`just lint` run stopped at this step with 211 warnings, so the QML lint has not passed in this checkout.

The plan is to reach zero warnings from the lint, with the same behaviour. The gate after each batch is `just lint-qml`
plus `uv run python tools/qmltest.py`. The last recorded run, "390 passed, 0 failed" in `target/qmltest.txt`, predates
commit `399ac1ce`, so it is not a baseline for this checkout. `lint-qml` reads the last build's `plugin.qmltypes`, so a
`just build` is needed before it sees new Rust invokables.

## Status

| Item | Status | Needs |
|---|---|---|
| Counts and causes | Done: 211 = 125 `[compiler]` + 70 `[aot]` + 12 `[missing-property]` + 2 `[import]` + 2 `[id-shadows-member]` | |
| Validated patterns (below) | Done: each pattern was checked with qmllint and qmlcachegen on a scratch module, and by an independent review | |
| D1 key events | Decided (typed `KeyEvent` signals) | |
| D2 focus calls | Decided (owners call on their ids) | |
| D3 layer stack | Decided (typed linked list of `Layer` objects) | Owners of each layer need a `Layer` child; tests change |
| D4 window focus | Decided (owner reports `focusItem`) | |
| D5 deferral | Decided (`Timer` in place of `Qt.callLater`) | |
| D6 closures | Decided (no closure over block-scoped locals) | |
| D7 item loads | Decided (`final` properties plus `as` cast; some C++ `Item` reads are flagged, see D7) | |
| D8 Fusion import | Decided | |
| D9 number box | Decided: `KeyNumberBox` on its own `TextField`, with an `id`, and two spin buttons from `KeyToolButton` | Component and tests rewritten (B8); the button look needs your visual check |
| D10 FolderTree policy | Decided: the folder decisions are pure functions over `&Tree` in `pg-client`; the tree instance stays in `desktop-library` | The row-number mapping stays in `desktop-library` (B6) |
| D11 text entry | Decided: two closed sets, one per question (the press rule, and the focus guard's text field); the `keyEntry` marker goes | The press-rule qmltest, written in B2/B9 |
| Adversarial validation, two independent passes | Done. Corrections are applied in the sections below; the open checks are listed under Not yet verified | Your approval of the corrected plan |
| B1 mechanical typing | Implemented across the files (typed functions and signals); not validated | `just lint-qml` |
| B2 key events | Implemented: typed `KeyEvent` signals on the panels, the viewer, the yandex panel and the page; FolderTree's keys go out as signals | `just lint-qml`, `tools/qmltest.py` |
| B3 layer stack and its tests | Implemented: `Layer` (new), `LayerStack` as a linked list (`top`, `below`), `contains`, `push`, `remove`; `tst_focus_guard` and `tst_key_menu` moved to it | `tools/qmltest.py` |
| B4 focus calls | Implemented: each owner answers `homeNeeded` on its own id (ModalPanel, FieldPress, the page, InboxPanel, ConfirmDialog, LogPanel, SaveViewDialog, FolderPickerDialog, YandexPanel, YandexPreview, Viewer); `tst_modal_panel_press` answers it. The popup content has an id and `ModalPanel.takeKeys()`, which the owners call on their own ids (YandexPanel, YandexPreview, Viewer). `YandexPanel.groupOf` is gone; each group is focused on its own id | `tools/qmltest.py`, `just lint-qml` |
| B5 item loads | Implemented: `final` properties with `as` casts (the page's yandex panel, the layer roots) | `just lint-qml` |
| B6 FolderTree | Implemented: `pg-client` `Tree::pinned_rows`, `is_ancestor_row`, `row_kind`, `listing_kind` with `RowKind` and `ListingKind`; FolderModel gains `parentRow` and `isAncestorRow`; FolderTree is the view and emits its key and toggle signals; the decisions are functions of `GalleryPage` (`treeExpand`, `treeCollapse`, `treeToggle`, `treeRowsChanged`, `highlightTree`) that call the model through `folderModel`. `FolderTreeLink` was tried and removed (the deviation D10). `tst_folder_tree` tests the view; `tst_folder_keys` (new) tests the decisions on the page | `just build`, `cargo test -p pg-client`, `cargo test -p pg-desktop-library`, `tools/qmltest.py`, `just lint-qml` |
| B7 InboxPanel `!shown` | Implemented: `expand` checks `shown`; test `test_a_held_row_opens_again_when_the_panel_is_shown_again` added | `tools/qmltest.py`; the test has not been seen to fail on the old code |
| B8 number box | Implemented: `KeyNumberBox` rebuilt on an `Item` root with `numberField`; TopBar's `editable` removed; `tst_key_controls` moved to the new box. The text is read by digit lookup (`digitsValue`, `digitOf`, D15), not `Number.fromLocaleString`, which is an untyped call | `tools/qmltest.py`; the spin-button look needs your visual check |
| B9 focus guard | Implemented: `WindowFocus` singleton (see the deviation on D4); FocusGuard reads `LayerStack` and `WindowFocus`; `keyEntry` removed from the four wrappers (D11). `FieldPress` checks a press against the entry's box, and leaves the entry on a press outside it (`leaveEntry`). The box is kept in the component's own properties (`boxOrigin`, `boxWidth`, `boxHeight`), and the press point is read through the handler's id | `tools/qmltest.py`, `just lint-qml` |
| B10 coverage gaps | Not started as its own batch; the tests were updated where an API changed. Handled in B11–B13 where they are listed there: the grid cell names, the key group's items, and the library panel's rows | Decide which gaps B10 still lists |
| B11 grid cell names | Implemented: the name is a model role (`spokenNames`, `ROLE_SPOKEN_NAMES`), built by `pg_wording::cell_name`. `GridCell`'s `nameOf`, `joinWords` and `verdictWords` are gone, and the cell and the row take no `words` (`GalleryGrid` passes none) | `cargo test -p pg-wording`, `cargo test -p pg-desktop-gallery`, `tools/qmltest.py` (`tst_gridcell_*`, `tst_gridrow`), `just lint-qml` |
| B12 key group items | Implemented: `KeyGroup` reads its children as `KeyButton`s (`liveButton`, a cast) and gives the keys by `KeyButton.keysAsked`, a counter the button takes in its own scope. `isLive` and the `reason` argument are gone | `tools/qmltest.py` (`tst_key_controls`), `just lint-qml` |
| B13 library panel rows | Implemented: `PathRows` (`path_rows.rs`, module `pg.gallery.library`) holds the folders and the two removal lists. Its `changes` is the `list_diff` over path keys, tested in Rust. `LibraryPanel`'s `syncRows` is gone; it calls `setPaths` on its own ids | `cargo test -p pg-desktop-library`, `tools/qmltest.py` (`tst_library_panel`), `just lint-qml` |

Deviations from the decisions, as implemented:

- D4: the window does not pass `focusItem` to the guard. `WindowFocus` (a singleton in `desktop-shared`) holds `item` and `active`, and `Main.qml` binds them to the window. The reason: reads through a non-id object are flagged. Tests bind it with `tests/qml/WindowFocusBinding.qml`.
- D10: the decisions are in `pg-client` (`tree.rs`) and the model answers each one. The QML that asks the model and moves the view is in `GalleryPage.qml` (`treeExpand`, `treeCollapse`, `treeToggle`, `treeRowsChanged`, `highlightTree`). It calls the model through the `folderModel` id and the view through the `folderTree` id. An earlier `FolderTreeLink.qml` (a link object between them) was removed: a call through a property (`link.view.setKeyRow()`) is flagged, and `final` does not change that. The decision tests are page tests (`tst_folder_keys.qml`); `tst_folder_tree.qml` tests the view.
- D9: the number box's text is a `KeyField` (a `TextInput` with an `id`), not a `TextField` inside a `SpinBox`.
- B6 also moves the `RowKind` and listing-kind types out of `desktop-library` into `pg-client`, so the tree's rules are tested there.
- D12 Library panel rows: the list sync moves to Rust. `PathRows` (`path_rows.rs`) keeps the rows in step with each list it is given (`setPaths`), with the `list_diff` changes over path keys. The panel calls `setPaths` on its own ids. The QML sync could not call `ListModel` methods through a parameter (flagged).
- D13 Grid cell names: the name is built in Rust (`pg_wording::cell_name`) and sent as the `spokenNames` role. The cell does not compose it from `Words` calls, which are flagged when called through a property. The wording is process-wide (`pg_wording::ui` takes no locale), so a locale change needs no refresh. The separator is ", ", as the QML had it; it is not a `ui.ftl` entry.
- D14 Key group items: `KeyGroup` takes `KeyButton` children only. That is a closed type, and `Chip` is one. It reads them by cast and gives the keys by `keysAsked`, so it calls nothing on a child.
- D15 Number parsing: `KeyNumberBox` reads its text by the locale's digits (`Qt.locale().toString(d)` for each `d` from 0 to 9). It reads no sign, because its range is not negative (row heights, counts).
- D16 Popup focus: `KeyDropDown` sets `popup.focus: true`, so Qt restores the window's focus item when the popup closes. That replaces the duck-typed restore (`keysBefore`).
| Real-layout check | Not started | Run `just lint-qml` after B1–B9, since the scratch layout differs |

Status is kept here only. A row goes when it is closed.

## Findings

The 211 lines are 125 distinct compiler problems, plus the other tags. The `[aot]` lines mark the enclosing function or
handler of an interpreter fallback, so they add no separate cause (37 share a file and line with a compiler warning; the
rest mark the enclosing scope). The two `[id-shadows-member]` warnings and the 12 `[missing-property]` warnings were not in the first
analysis; they are in the batches below.

Causes, by group. These are counts of `[compiler]` lines matching each message. The groups overlap, so they do not add up
to 125. The figure in brackets counts every tag, and the `[aot]` lines of each group are included in it:

- Functions without type or return annotations: 20 lines (37 across all tags).
- Untyped JS calls, function-property lookups and `LoadClosure`: 38 lines (68 across all tags).
- Loads from `QVariant`: 31 lines. Of these, key-event members (`key`, `modifiers`, `isAutoRepeat`, `accepted`): 15 (18 across all tags).
- Items reached through `QQuickItem`, `QObject`, `QQuickLoader`, `QQuickItemView`, `itemAt` or `Window`: 20 lines (36 across all tags).
- Members that Qt can shadow (`can be shadowed`): 13 lines.
- Arrays stored in non-sequence types, and `QVariantList` returns: 5 lines (10 across all tags).
- Closures over block-scoped locals (FieldPress), which the compiler cannot generate.
- `QtQuick.Controls` imported without its style (ModalPanel, FocusGuard).

## Validated patterns

The rule behind the focus items comes from Qt's `qqmljsshadowcheck.cpp`: a member read or called through an object that is
not an `id`, an attached property, a singleton, or a value type can be shadowed, unless the property is declared `final`.

| Pattern | Result |
|---|---|
| `signal contentKey(event: KeyEvent)`; consumer reads `e.key`, writes `e.accepted` | Clean. The `var` version gives 3 warnings. |
| Typed helper `blockKey(e: KeyEvent): bool` called from a key handler | Clean |
| `readonly property list<string>` indexed inside a typed function | Clean. The `var` version warns. |
| `import QtQuick.Controls.Fusion` for a Popup | Clean. Plain `QtQuick.Controls` gives import warnings. |
| `panel.takeFocus()` where `panel` is an `id` | Clean |
| `Singleton.top.takeFocus()`, or a stored reference, `home.forceActiveFocus()` | Flagged, even when the property is `final` |
| `Connections { target: Singleton; onTopChanged: if (Singleton.top === myLayer) host.takeFocus() }` | Clean |
| `Qt.callLater(fn)` | Flagged. `Timer { id: t; onTriggered: ... }` with `t.restart()` is clean. |
| `final property` on a QML component, then `(rep.itemAt(0) as Named).contentTop` | Clean. Without `final`: flagged. |
| `(loader.item as Item).visible` | Clean. `loader.item.visible` is flagged. |
| Reads on a typed `Item` parameter: `visible`, `activeFocusOnTab`, `parent`, `activeFocus`, `width` | Clean |
| Reads on a typed `Item` parameter: `enabled`, `focusPolicy`, `objectName` | Flagged: "can be shadowed" |
| `as` cast to a closed set of types, then a `final` property read | Clean (scratch module) |
| Failed `as` (a `Rectangle` cast to `TextField`) | `null` at runtime (probe, exit code bit 4) |
| Hiding an ancestor of the focused item | Focus stays on the child (probe, bit 2 clear). The guard must watch visibility. |
| Disabling an ancestor, or the focused item | Qt moves the focus off the child (probe, bit 2 set) |
| `activeFocusOnTab` | Reflects `focusPolicy: Qt.TabFocus` at runtime (probe), so the walk needs no `focusPolicy` read |
| `Qt.locale().toString(value)` | Clean. `value.toFixed(0)`, `Math.round(...).toString()` and `String(...)` are untyped calls, flagged. |
| `Overlay.overlay` under `QtQuick.Controls.Fusion` | Clean in one scratch run with empty tool output. Not confirmed that the tools ran; re-run before relying on it |
| The earlier "typed walk compiles except `selectByMouse`" result | **Retracted.** The `selectByMouse` warning masked the shadow errors on the lines before it. |
| `children[i] as Item` in a typed function, with `count()` | Clean |
| Typed linked list: `final property Layer below`, `final required property Item home`, typed walk in a singleton | Clean. Without `final` on `below`: seven errors. |
| Window's `onActiveFocusItemChanged: guard.report(win.activeFocusItem)` | Clean. A window passed as a typed `Window` parameter is flagged. |
| `final function` | Syntax error in this Qt. Only properties take `final`. |
| `textFromValue` on `SpinBox` | A `QJSValue` property, so the call is untyped and flagged |
| Writing `contentItem.text` of a `SpinBox` | Flagged: `QQuickTextInput` can be shadowed |
| Propagation: a child gets `visibleChanged` and `enabledChanged` when an ancestor hides or disables | Confirmed by a probe run in `qml.exe` (exit code 7) |
| Closure over block-scoped locals | The cause of the FieldPress compiler errors. Without the closure, the same code is clean. |
| `(box.contentItem as TextInput).text = …`, and a cast read of `text` | Both flagged: "Member text of QQuickTextInput can be shadowed" (compiler error). A `SpinBox` cannot be restored through its own text. |
| `box.locale.toString(box.value)` against a `SpinBox`'s display, for integers 0, 7, 1500, -3, 1234567 | Matches both the display and `textFromValue` at runtime (`qml.exe`, offscreen). A control with a wrong expectation fails (exit 31). |
| `final required property Item home` and `final property LayerFinal below: null` in a `QtObject` | qmllint and qmlcachegen clean (scratch `LayerFinal`) |
| `pane.padding` read through an `id` in a `Popup` | Clean (scratch `PaneRead`) |
| Casts of Qt text types: `TextField as TextInput` non-null, `TextField as TextEdit` null; `TextArea as TextEdit` non-null, `TextArea as TextInput` null; `TextEdit as TextInput` null | Runtime, offscreen (`cast_probe.qml`, exit 31: each of the five expectations holds) |
| A `Popup` whose `visible` follows a flag: `visible` at the moment the flag turns true; `opened` and `visible` in `onOpened`; content width at the flag change | `visible` is false at the flag change, the content has a width, and `opened` and `visible` are true in `onOpened` (`popup_probe.qml`, exit 14) |
| Disabling an ancestor `Item`, or the focused `TextField`, inside a `Popup` | Focus moves off the field in both cases (`popup_probe.qml`, bits 4 and 5 clear), as in a plain `Item` |
| Qt's accessible increase and decrease on a `SpinBox` role | Read from `qaccessiblequickitem.cpp`: they read and write `value`, bounds from `from`/`to` or `minimumValue`/`maximumValue`, and step by `stepSize`. Not run. |
| `Number.fromLocaleString(locale, text)` | Flagged: an untyped JS call (lint, this pass). Replaced by a digit lookup with `Qt.locale().toString(d)` (D15). |
| A method called on the result of another object's property (`link.view.setKeyRow()`, `group.liveItem(at).forceActiveFocus(...)`) | Flagged (lint, this pass). `final` does not help. The call moves to the object that owns the method, or to a property that the object acts on in its own scope (`KeyButton.keysAsked`, D14). |
| `ListModel` `count`, `get`, `move`, `insert` and `remove` on a parameter | Flagged: "can be shadowed" (lint, this pass). The rows move to a Rust model (D12), or the calls go on an id. |
| `group.liveItem(at).keysAsked += 1`, with `keysAsked` a `final property` | Clean (lint, this pass). Without `final`: "can be shadowed". |
| A `point` parameter read member by member (`at.x`), or a call result's member (`press.mapFromItem(...).x`) | Flagged: "reading from a value that's potentially affected by side effects" (lint, this pass). The value is stored in a property of an id, or read through the id (`handler.point.position.x`), which is clean. |
| `popup.focus: true` | Not linted yet as a pattern (`KeyDropDown`); the lint passes for the file. |

## Decisions

**D1 Key events.** The producers declare `signal contentKey(event: KeyEvent)` (`ModalPanel` first; `GalleryGrid` already
uses `keyPressed(event: KeyEvent)`). Consumers inherit the type. Helpers take `e: KeyEvent`. Affected: `ModalPanel`,
`Viewer`, `YandexPanel`, `YandexPreview`, `FolderPickerDialog`, `GalleryPage`, `KeyGroup`, `FolderTree`.

**D2 Focus calls.** A component exposes a typed method that makes its own focus call on its own `id` (`ModalPanel.takeFocus()`).
Callers reach it through their own `id`. Components never call `forceActiveFocus` through a stored reference.

**D3 Layer stack.** `Layer.qml` is a `QtObject` with `required property Item root`, `required property Item home`, and
`final property Layer below: null`. The `LayerStack` singleton holds `property Layer top` and walks the list with typed
code. Each layer owner (`ModalPanel`, `KeyMenu`, the page's own layer) declares a `Layer` child and pushes it. Owners
drive focus through D2. The `LayerStack.stack` array and the `layerRoot`/`layerHome` duck-typed objects are removed.
Affected callers: `FocusGuard` (its `LayerStack.stack.some(...)` in `keepsKeys` goes), `GalleryPage` (it pushes and removes
`page`, and compares `LayerStack.top === page`), `KeyMenu` and `ModalPanel` (they push non-`Layer` objects), and the tests
`tst_focus_guard` and `tst_key_menu`, which use `LayerStack.stack` and plain objects. `FieldPress` keeps its duck-typed
`home`, which has `takeFocus()`; it is not typed `Item`, since `ModalPanel` passes a `QtObject`. Its focus call moves to its owner (D2).

The stack's change signal has a consumer on the Rust side: `GalleryPage.qml` (lines 38–43) calls `shell.layersChanged()` from
`onStackChanged`, and `shell.rs` and `shell_bridge.rs` handle it. The new `LayerStack` keeps that signal, or the Rust side
changes with it. `crates/desktop-shared/build.rs` lists every QML file, so `Layer.qml` is added there.

**D4 Window focus.** The window's owner (the page, through its `window` required property, `GalleryPage.qml`: the page has
no `id` on the window) reads `activeFocusItem` and `active`, and passes them to `FocusGuard` as `focusItem` and
`windowActive`. `FocusGuard.window` is removed. The comment that made it untyped (test windows are a different type) goes,
and the tests pass the two values instead.

**D5 Deferral.** `Timer` (`interval: 0`) replaces `Qt.callLater`. Three uses in non-test QML: `FieldPress`, `FocusGuard` and
`FolderPickerDialog`. (The fourth match is in a test stub.)

**D6 Closures.** No closure captures a block-scoped local. Values are passed to a typed function instead.

**D7 Item loads.** A component whose properties the owner reads declares them `final`, and the owner casts with `as`.
Reads of C++ `Item` properties are not all clean: `visible`, `activeFocusOnTab`, `parent`, `activeFocus` and `width` are;
`enabled`, `focusPolicy` and `objectName` are flagged. So code that needs `enabled` or `focusPolicy` must go through
an owner or a typed property, not a direct read. Delegates that are read by a parent become named components.

**D8 Imports.** `QtQuick.Controls.Fusion` replaces `QtQuick.Controls` in `ModalPanel` and `FocusGuard`.

**D9 Number box (decided).** Qt's `SpinBox` cannot restore its own text without a flagged write. Tested: writing
`(box.contentItem as TextInput).text` is flagged, the direct write is flagged, and so is the cast read. So `KeyNumberBox` is
rebuilt on its own `TextField`, with an `id` for the text. The Escape restore is a plain write on that `id`. The spin logic
moves into the component: `value`, `from`, `to`, `stepSize`, the validator, locale formatting and key handling. The
text is formatted with `box.locale.toString(box.value)`, not `String(...)`, which is an untyped call and is flagged. Checked at
runtime for the integers 0, 7, 1500, -3 and 1234567: the text matches both `locale.toString` and the `SpinBox`'s own
`textFromValue`. Decimals are not checked; the TopBar box is integer-only (`Math.round`). There is no wheel stepping: `wheelEnabled` defaults
to `false` (Qt's `QQuickControl`), the repo never sets it, and `QQuickControl::wheelEvent` leaves the event unaccepted, so a
wheel over the box passes to its parent.

What the rebuild must keep, as the APIs other code uses: `valueModified` (`TopBar.qml`, 178–191), `from` and `to`, the
`Binding on value` in `TopBar`, and the press-rule membership (D11) in place of the `keyEntry` marker. The two spin buttons stay:
they are built from `KeyToolButton` (the control set), with Qt's `autoRepeat` for hold-to-spin (`QQuickAbstractButton` has
it). The screen-reader spin role goes on the component's root item, not on the `TextField`. Qt's accessible increase and
decrease read and write the item's own `value`, and take the bounds from `from` and `to`, and step by its `stepSize`
(`qaccessiblequickitem.cpp`). On a `TextField` alone they would do nothing. This is from Qt's source and has not been run; a
Narrator or NVDA check needs your go-ahead. The button look needs your visual check, and a screenshot needs your go-ahead.

**D10 FolderTree policy (decided, corrected twice).** The folder key decisions belong in Rust, not in QML. The first version
said `Shell` already held the state. That is wrong: the tree's type is in `pg-client` (`tree.rs`: `Tree`, `plan_toggle`,
`key_of_row`, `row_of_key`, `listed_row`), but the instance is a `thread_local` `TREE` in `crates/desktop-library/src/folders.rs`
(lines 47–54). `pg-client` cannot reach it, since `desktop-library` depends on `pg-client` and not the other way round.
`Shell` is the QML bridge in `crates/desktop`, and it does not hold the tree either. The `FolderRust` state
(`folders_state.rs`) has no tree field, so the model does not own the instance; it reaches it through `TREE`.

The decisions are pure functions over `&Tree` in `pg-client`: which row the keys go to, what a toggle, Right or Left does,
and what a closing folder does to the keys. They take the tree as an argument and are testable in `tree.rs`, next to its
key tests. The pure functions take `usize` rows, which `tree.rs` already does (`plan_toggle(row: usize)`, `listed_row`), so
`pg-client` gains no dependency. The i32 Qt row numbers are converted in `desktop-library` with `pg_desktop_core::rows`
(`row_of`, `to_row`), which `pg-client` does not import (`crate-layers.txt` says `client: model`). The decision results are
typed: `RowKind` and the listing kind (today `listing_kind_of` returns an i32) become enums in `pg-client`, and `pinned`
takes a `usize` row. The numbers QML reads (`KIND_*` and the `ROLE_*` values in `folders.rs`) stay in `desktop-library`, at
the boundary that maps the enums to them.

`FolderModel` (`desktop-library`) calls the functions on `TREE` and answers the page through one call per decision. The page
asks the model through its `id` and applies the answer to `FolderTree`. QML keeps the view motion (`positionViewAtIndex` and
the scroll adjustments), because that is presentation. `FolderTree` never reads the model.

**D11 Text entry (decided: two closed sets).** The two checks ask different questions, so they get two typed lists.

- **The press rule** (`FieldPress`) asks whether an item holds the keys as an entry. The set is the five `Key*` wrappers that
  declare the `keyEntry` marker today: `KeyField`, `KeyTextArea`, `KeyTextEdit`, `KeyNumberBox` and `KeyDropDown`. The marker
  goes, and the walk becomes a typed cast over that list. `KeyDropDown` belongs here, because a press outside its open list is
  handled the same way. It is not a text field: it is a non-editable `ComboBox`.
- **The focus guard** (`keepsKeys`, `FocusGuard.qml` line 50) asks whether the focus item is a text field. Today it checks
  `item.selectByMouse !== undefined`. That becomes a typed cast of the focus item to Qt's `TextInput` or `TextEdit`. The probe
  confirms the casts: a `TextField` is a `TextInput` and not a `TextEdit`; a `TextArea` is a `TextEdit`; a `TextEdit` is not a
  `TextInput`. So the wrappers with a text field need no listing here.

`qml_text.rs` already fails the build when a raw `TextField`, `TextArea`, `TextEdit` or `SpinBox` appears outside the control
set, so neither list can miss a text entry. A qmltest asserts that the press-rule list matches the files that declare the
wrappers. Casting works: `(item as KeyField)` followed by a read of a `final` property is clean (Cast6). Reading `text`
through a cast to a Qt type is flagged (see Validated patterns); the guard reads no `text`.

## Batches

Each batch ends with `just lint-qml` on the files it touched, and `tools/qmltest.py` for the affected tests.

- **B1 Mechanical typing.** Add parameter and return types to the untyped functions and their callers; `list<string>` for
  the verdict arrays (`RatingPopup`, `GridCell`); `Qt.callLater` to `Timer`; the Fusion import (D8); rename the `Words` id
  in `GalleryGrid` (the `[id-shadows-member]`); `FocusGuard.chain` out (see B9).
- **B2 Key events (D1).** Typed `contentKey` and key helpers across the listed files.
- **B3 Layer stack (D3).** `Layer.qml`; `LayerStack` singleton rewritten; owners push a `Layer` child; `tst_focus_guard` and
  `tst_key_menu` updated.
- **B4 Focus calls (D2).** `ModalPanel.takeFocus()`, `KeyDropDown`, `LibraryPanel`, `YandexPanel`, `FolderPickerDialog`.
- **B5 Item loads (D7).** `ResultTile` properties `final`, with the cast in `YandexPanel`; `LibraryPanel` rescan and remove
  rows as named delegate components; `InboxPanel` reveal through a named delegate; `GalleryPage` `yandexLoader` cast.
  `SaveViewDialog`: the inner `Pane` (line 55, `padding: 16`) gets an `id`, and its padding is read through that id. The
  dialog root, a `ModalPanel`, has `padding: 0`, so reading `dialog.padding` would change the layout. `KeyGroup.live()` keeps
  its `focusPolicy` and `visible` filter (it is not a plain `count()`); the typed replacement of the filter is untested.
- **B6 FolderTree (D10).** The folder key decisions become pure functions over `&Tree` in `pg-client` (`tree.rs`), with
  tests in the same file, taking `usize` rows and returning typed enums. The i32 conversion and the QML numbers stay in
  `desktop-library` (D10). `FolderModel` (`desktop-library`) calls them on
  `TREE` and answers the page through one call per decision. The page applies the answer to `FolderTree`. `FolderTree`
  keeps only the view motion and emits request signals. Build prerequisite: `lint-qml` reads `plugin.qmltypes` from the
  last build, so the new invokables are invisible to the lint until `just build` runs.
- **B10 Coverage gaps.** Warnings that no batch named. Each goes with the batch shown:
  - `FieldPress`: the closure over block-scoped locals (D6) goes with B9; `entryOf` and its untyped reads go with B9 too.
  - `ResultTile`: the `.filter(part => …)` closure and the untyped `join`: B5, with a typed helper.
  - `KeyGroup`: the `.some(item => …)` closure in `takeKeys`: B5.
  - `YandexPanel`: `holdsKeys` reads `Window` and `activeFocusItem` through a non-id object: B4, with the owner-report of D4.
  - `GalleryPage`: `viewerItem.visible` on a loaded item: B5, cast as for `yandexLoader`.
  - `KeyDropDown`: `back.enabled` and `back.forceActiveFocus()` on `keysBefore`: B4 (the shadowable `enabled` read is D7).
  - `FolderTree`: `pinnedRows` length and `indexOf` on `QList_i32`, and the untyped `folders.*` calls: B6.
- **B7 InboxPanel.** `expand()` checks `shown`, not `open`. The guard is a bug: `open` is `Popup.open`, a function, so `!open`
  is always false. Before the fix, add a test that closes and reopens the panel with `expandRow` held, and confirm it fails.
  The page's pass reset on close masks the bug in the app, so the test must hold `expandRow` itself.
  Timing (probe `b7_timing.qml`): when `shown` turns true, `visible` is still false, yet `positionViewAtIndex` scrolls the
  list, both from the flag change and from `onOpened`. So `onShownChanged: expand()` is not a timing bug, and the fix keeps
  it. The test still checks the state after the panel is open. The mechanism is reproduced in scratch (`b7_guard.qml`): with
  `!open`, `expanded` stays set after a close; with `!shown`, it resets.
- **B8 Number box (D9).** `KeyNumberBox` rebuilt on its own `TextField`, keeping `valueModified`, `from`, `to` and the
  `Binding on value` that `TopBar` uses. The two spin buttons come from `KeyToolButton`, with `autoRepeat`. The test
  `tst_key_controls.qml` (about lines 162–170) writes `box.contentItem.text` (lines 165 and 167); those lines change. Add
  tests for Up/Down, Enter and clamp, which the current tests do not cover, and one that a wheel passes through to the parent. The button look is checked visually.
- **B9 Focus guard (D4, D5, D11).** `focusItem` and `windowActive` in; `window` out. `chain` and its `Instantiator` out.
  `Connections` on `focusItem` for `visibleChanged` only: hiding an ancestor leaves the focus on the child, and the child
  gets `visibleChanged` (both confirmed by probe). `enabledChanged` is not watched, because Qt moves the focus off a
  disabled item (probe, also inside a `Popup`), so the walk does not read `enabled`. `keepsKeys` is a typed recursive walk that reads `visible`
  and `activeFocusOnTab` only, with the text-entry cast (D11). The guard never calls a focus method. When the focus must
  move, it emits `keysNeeded()`, and the owner of the top layer makes the focus call on its own `id` (the owner pattern,
  confirmed by a scratch module). `Qt.callLater` becomes a `Timer`. The header comment of `FocusGuard`, which says Qt
  leaves keys on a disabled item, is updated to match the probe.

## Not yet verified

Still open:

- The screen-reader spin role on the root item (D9): read from Qt's source, not run. A Narrator or NVDA check needs your go-ahead.
- The real-layout checks: `final required property` on `Layer` and the `Pane` padding through an `id` are clean in scratch, and
  in the real files: the final `just lint-qml` run (after a `cargo check`) reports no warnings over 70 files.
- The press-rule qmltest and the focus guard's text-field cast: not written. They belong to B2 and B9.
- The D10 split: `tree.parent_row` is a `pub fn` on the `pg-client` `Tree` (`crates/client/src/tree.rs:153`). `RowKind::of` and
  `pinned` use `pg_desktop_core::rows::row_of`, which stays in `desktop-library`. The typed `pg-client` functions are not written.
- `just lint-qml` (final run in this pass): no warnings; all 2870 bindings and functions compiled to C++ (70 files, 6 modules).
  The earlier 171 included stale `[import]` lines for the deleted `FolderTreeLink.qml`, which a `cargo check` cleared.
- Run in this pass: `cargo test -p pg-wording -p pg-desktop-library -p pg-desktop-gallery --no-fail-fast` passes in every test
  binary, including `a_cell_name_says_its_rating_verdict_and_fix_mark_in_that_order` and `path_rows::tests`. The duplicate-path
  case in `path_rows::tests` found a bug, which is fixed. `cargo test -p pg-client` passes. `cargo check` on the five crates
  (`--all-targets --locked`) passes with no warnings.
- Run in this pass: `just qmltest` (offscreen) passes 397 of 397, including `tst_folder_keys.qml` (new) and the rewritten
  `tst_folder_tree.qml`. Its failures, found and fixed in the run: `WindowFocusBinding.qml` read the attached `Window` through a
  `Binding`, which Qt does not support (now through an `Item`); `YandexPanel`'s `takeKeys` shadowed `ModalPanel`'s and called
  itself (now `giveKeys`); the focus-guard test layers had no owner to answer `keysNeeded` (now `ownedLayer`); the grid test's
  row model lacked `spokenNames`; `FolderKeys` started on a folder the last test left the keys on (it now presses Home first).
  `LibraryPanel`'s buttons read `rootRow.current`, which did not reach their `focusPolicy` after an arrow, so after an arrow
  the row left behind kept its Tab stop. They now read the list's `currentIndex`, which the test confirms. Why the
  `isCurrentItem` path did not reach the buttons is not determined.
- Pre-existing noise, not fixed: the GalleryPage and FilterBar tests print `QWARN` lines, because the test stubs lack
  `gridResized`, `setBarOpen`, `boundValid`, `refreshYandexMarkCount` and `select`, which the committed `GalleryPage.qml` and
  `FilterBar.qml` call. The tests pass.
- The `PathRows` invokable `setPaths(paths: &QStringList)`: verified offscreen in the real app. `tools/compare_shots.py --self
  --only library,default` ran the `library` scenario on the synthetic library (2 folders, 12 files each) under `target/shots`,
  with its own scratch catalog. The screenshot shows the library folder row `D:\...\target\shots\library` with its Rescan and
  Remove buttons, so the QML array reached the Rust model. The `same` verdict in that report compares the run with itself; the
  screenshot is what shows the result.
- The D9 number box (the top bar's Size control, with its spin buttons) renders in the offscreen default screenshot. Offscreen
  fonts differ from Windows, so the look still needs your visual check on Windows.
- The new `KeyNumberBox.digitsValue` indexes the text (`text[i]`) and `digitOf` compares locale digits: the lint passes, and
  `tst_key_controls` passes in the full QML run.
- The page's own controls under a disabled ancestor: the probes covered a plain `Item` and a `Popup`. The real app has not been
  run; a windowed run needs your go-ahead.
- B7's red run in the repo: the test is not written. The mechanism is reproduced in scratch (see the record below).

Resolved in this pass (kept as a record):

- `FocusGuard.chain` as `list<var>`: moot, since B9 removes `chain`. The current `chain` is already flagged as "storing an array
  in a non-sequence type" in the current lint output.
- `SpinBox` decimals: no QML in the repo uses `decimals`. The TopBar box is integer-only.
- `KeyToolButton` exposes `autoRepeat`: yes, through `QQuickAbstractButton` in Qt's type list.
- `TextField as TextInput`: yes. `TextField as TextEdit` is null, `TextArea as TextEdit` is not, and `TextEdit as TextInput` is null.
- `KeyDropDown` as a text entry: no. It is a non-editable `ComboBox` (D11).
- `Popup.opened` against `visible` for B7: `visible` is false when `shown` turns true, and true in `onOpened` (see B7).
- Same-module singleton without an import in the real layout: `FocusGuard` uses `LayerStack` with only `QtQuick` and
  `QtQuick.Controls` imported, and the current lint output has no unresolved-name error for it.
- `KeyDropDown.qml:33, 34, 38` (and 44, 45): flagged in the current lint output, as B4 and B10 say.
- `InboxPanel.qml:371` (`reveal`): flagged in the current lint output, as B5 says.
- The current `SpinBox`'s wheel: `wheelEnabled` defaults to `false` (Qt's `QQuickControl`), the repo never sets it, and
  `QQuickControl::wheelEvent` leaves the event unaccepted, so a wheel passes to the parent. The rebuild must not step on the
  wheel (D9, B8).
- B7's mechanism: in a copy of the `expand()` logic (`b7_guard.qml`), the `!open` guard leaves `expanded` set after a close
  with `expandRow` held, and the `!shown` guard resets it (exit codes 1 and 0). The real `InboxPanel` was not run.
- B7's timing is not a bug (`b7_timing.qml`): the list scrolls whether it is positioned before or after the panel is visible.
