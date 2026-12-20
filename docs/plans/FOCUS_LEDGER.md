# Keyboard focus: the keys always go where the user is looking

> Record: content as of commit `498d3cab`, 2026-12-17.
> Restyle note (2026-12-19, UI restyle stage 7): `LaneRow.qml` is `TaskRow.qml` now (a row of the status bar's card), and `FilterBar.qml` is `FilterPanel.qml`. The file names and line numbers in the rows below are the ones of `498d3cab`; they are not re-checked.
> Implementation is in progress. Each design point says how it is known: **tried in the app** (the real `gallery.exe`, offscreen, on
> a made-up library, with a scratch copy of the QML), **tried in the harness** (the page's real QML with stand-ins for the
> Rust objects), **tried in Rust** (a scratch crate), or **not tried**.

**Goal.** At any moment exactly one thing has the keyboard, it is visible, and it is in the panel on top. Everything the mouse
can do can be done with the keys. A key held down never does more than the user meant.

**Why.** At startup the arrow keys do nothing until a photo is clicked, because a hidden folder dialog has the keys (F01). The
audit that followed found 50 faults. Most have one of five causes, so the plan fixes the causes and not each place.

**How, in short.**

| Cause today | Fix |
|---|---|
| Each panel takes and gives back the keys with its own code | One panel type, on Qt's `Popup` |
| Each button, list and field decides for itself when it takes the keys | One set of controls |
| Nothing notices when the item with the keys hides, turns off or goes away | A focus guard in the window |
| Three lists, all different, say which keys repeat | The key map says it, and a filter in the window spots held keys |
| No test looks at the whole page | A page test, and a run of the real app with real key events |

## Status

A row changes state only when its evidence (a commit, a test or a log) is in the row. A finding is closed when every task
that names it is done.

| ID | Task | Closes | State | Evidence | Next |
|---|---|---|---|---|---|
| **Phase 0. The start, and the tests** | | | | | |
| 0.1 | A hidden overlay no longer takes the keys | F01, for now | Implemented; harness checked | `tst_modal_overlay.qml` passes with the guard and fails without it | Check in a running app |
| 0.2 | The page test | | Implemented; harness checked | Sub-tasks 0.2.1 to 0.2.3 | Check in the app (0.3) |
| 0.2.1 | Layers, focus and Escape on the page | | Implemented; harness checked | `tst_gallery_page.qml` loads the real page, checks startup focus, and checks that the log, the inbox and the library take the keys and give them back on Escape; the name field's Escape and Enter; a press outside it (2.2); the viewer takes the keys on `show` and Escape gives them back (`test_the_viewer_takes_the_keys_and_escape_gives_them_back`); Escape across the log and the viewer closes the viewer first, then the log (`test_escape_closes_the_top_layer_first`); the refused action's panel takes the keys and Escape gives them back (`test_a_refused_action_says_why_and_escape_closes_it`); QML 372 pass at the time | — |
| 0.2.2 | The grid's keys reach the core | | Implemented; harness checked | `test_the_grid_sends_its_keys_to_the_core` (`tst_gallery_page.qml`): Right, Shift+Right, Enter and Space each reach `shell.keyPressed` with their modifiers, and the grid keeps the keys. The stub shell records the calls (`calls` in `stubs/pg/gallery/app/Shell.qml`) | — |
| 0.2.3 | The viewer's keys reach the core and the model | | Implemented; harness checked | `test_the_viewers_keys_reach_the_core`: Right and Left step the viewed item (the core clamps it), 5 rates it, 4 sets its pick (`setVerdictInViewer`), 3 toggles its fix mark (`toggleFixInViewer`), and Escape gives the keys back. Zoom keys are the viewer's own (`tst_viewer.qml`), not the page's | — |
| 0.3 | The run of the real app | | In progress | Sub-tasks 0.3.1 to 0.3.4 | Sub-tasks |
| 0.3.1 | Grid, viewer, log and inbox sweep (`layers_sweep.json`) | | Implemented; app run offscreen | `tools/focus_run.py` runs `gallery.exe` live on a scratch copy (`QT_QPA_PLATFORM=offscreen`) and logs the focus after each event: the grid (Right moves the current item); Enter opens the viewer on release, Right steps in it, Escape returns to the grid; a held Enter (three repeats) opens the viewer once and the repeats do not close it; Ctrl+Shift+D turns dev mode on; Ctrl+Shift+L opens the log on its list, Tab stays in it (on `logClose`), Escape returns to the grid; Ctrl+Shift+N opens the inbox on its list, Escape returns to the grid | — |
| 0.3.2 | Library sweep (`library_sweep.json`, `library_tab_sweep.json`) | | Implemented; app run offscreen | The library button had no name, so the log could not identify it; `TopBar.qml` names it `library`. Shift+Tab reaches it from the grid in four presses, Enter opens the library and gives the keys to its list, and Escape gives them back to the button. Backtab works on the page: Shift+Tab walks the whole page in reverse. The "unnamed" items of the first probe were top-bar controls, so the earlier Backtab gap was wrong | — |
| 0.3.3 | Held keys beyond Enter | F12, F37, F42 | Partly implemented; app run offscreen | `held_viewer_sweep.json`: Enter opens the viewer; Right held with three repeats leaves the focus on the viewer; Escape pressed and held closes it once, and the repeats after it leave the focus on the grid with no other change in the log. So a held key carries neither into nor out of the viewer in focus (F12, as far as the focus shows). F37 is the second Enter in `layers_sweep.json`, already checked. The focus log does not record the viewer's index, so the held Right's steps are not seen | F42 reproduced offscreen in `held_chord_modifier_up_sweep.json`. The plugin now sends the modifier keys (Shift, Control, Alt, Meta) as key events of their own, and an `observe` can read `viewer.index`. Enter opens the viewer at index 0; Shift+Right held with its repeat leaves the index at 0; Shift released while Right is still held, then three plain Right repeats, moves it to index 3. So the chord turns into a plain Right once its modifier goes up, which is F42. Whether that is the intended behaviour is for the design of 1.2 to decide: the repeats here are the synthetic model of an OS autorepeat after the modifier goes up |
| 0.3.4 | Tab into a library row's buttons | | Implemented; app run offscreen | `library_row_buttons_sweep.json`: Enter opens the panel with the list's first row current; Tab goes to that row's Rescan, then its Remove, then the panel's checkbox; Shift+Tab goes back through Remove and Rescan to the panel's own button, and Escape closes it. The fixture has one folder row, so the other rows' buttons are not reached in the app. The focus plugin (`focus_input_plugin.cpp`) now walks the visual tree, not the QObject tree: a view's delegates are not in the QObject tree, so the earlier logs could not show a row's buttons, and the first run here looked as if Tab skipped them | Two folder rows in the fixture, to check that the other rows' buttons take no Tab |
| **Phase 1. Held keys** | | | | | |
| 1.1 | The key map: what repeats, and no stray modifiers | F13, F41 | Implemented | `keys.rs` 24 tests and `keymap.rs` 8 tests pass; the three repeat lists are gone; QML 268 pass | Checked in the app with 0.3 |
| 1.2 | The window's key filter | F12, F37, F42 | Implemented; app checked for Enter | `cpp/held_keys.cpp` on the application, told of each layer by the shell. A second Enter press with Enter held leaves the viewer open | F42 is reproduced in the app (0.3.3): a held Shift+Right whose Shift goes up first moves the viewer on its plain Right repeats. Decide whether that is wanted, then fix or close F42 |
| 1.3 | The handlers that stay in QML | F36 | Implemented | Inbox list, result tile and lane link look at `isAutoRepeat` and the modifiers; QML 268 pass | A harness test per handler with 0.3 |
| **Phase 2. Controls, and the page** | | | | | |
| 2.1 | One set of controls | F04, F07, F08, F10, F11, F17, F20, F24, F34, F35 | Partly implemented; harness checked, app not run | Sub-tasks 2.1.1 to 2.1.5 | Sub-tasks |
| 2.1.1 | The controls of the set: buttons, fields, number box, check boxes, sliders, tool buttons, text areas, delegates, groups | F07, F10, F11, F17, F20, F24, F34, F35 | Implemented; harness checked | `KeyButton` at every `Button` (50 sites); Enter and Space press once; busy instead of disabled at five sites (F34); `tst_key_button.qml` 5 tests. `KeyField` at 12 sites (Escape reverts unapplied text, D1); `KeyNumberBox` at the size box (F10). `KeyCheckBox` (7 sites), `KeySlider` (3), `KeyToolButton` (Hud, the transport's two, the rating bar's buttons), `KeyTextArea` and `KeyTextEdit` (selectable text, F20, F24; the inbox keeps `activeFocusOnPress: false`), `KeyItemDelegate` (the folder picker's rows, and the log's run list: `test_a_run_clicked_in_the_open_selector_opens_it`). `KeyGroup` is one Tab stop for a group, the arrows move inside it (2.3). `tst_key_controls.qml` 8 tests. ConfirmDialog and SaveViewDialog are off the list. QML 288 pass at the time | — |
| 2.1.2 | Drop-downs | F04 | Implemented; harness checked | `KeyDropDown` at 6 sites: its list takes the keys on open and gives them back on close | The sort box is checked in the app (2.1.5); the other five are not |
| 2.1.3 | Menus are layers | F08 | Implemented; harness checked | `KeyMenu` is a layer while it is open (`tst_key_menu.qml`, 4 tests), used by ViewsMenu, ResultTile and YandexPreview's mark menu. `KeyMenuItem` is its item, a `MenuItem` of the set, and takes no key of its own: Qt's menu triggers its items | — |
| 2.1.4 | Press once for Enter and Space in a menu | | Implemented, from Qt's source | Qt 6.12 (`qquickmenu.cpp`, `qquickabstractbutton.cpp`): the menu gives focus to its current item (`forceActiveFocus`), and the item clicks on the key's release, once per press; a held key's repeats only press it again. So a held Enter or Space triggers a menu item once with no code in `KeyMenuItem`. The comment in `KeyMenuItem.qml` says so. The menu's trigger is on release, unlike a button's press: a deliberate difference of Qt's | Check a held Enter in a menu in the app (2.1.5) |
| 2.1.5 | The controls in the app | | Partly implemented; app run offscreen | The sort drop-down, run offscreen (`dropdown_menu_sweep.json`, with `sortBox` named by `objectName`): Tab reaches it from the grid (five presses); Space opens it on release and a held Space opens it once; Down moves the highlight in the list; Enter picks and returns the focus to the box; Escape closes the list and returns the focus to the box; the arrows on the closed box step it (0 → 1). Enter on the closed box does nothing (Qt's ComboBox accepts Enter only while its list is open); the `KeyDropDown.qml` comment said otherwise and is corrected. Enter opening a closed box is a choice, not a bug: the user decides it | Fields, groups and the busy state in the app; a held key in a menu (`KeyMenu`) |
| 2.2 | A press outside a field leaves it | F19 | Implemented; harness checked, app not run | `FieldPress.qml` on the page: one passive `PointHandler`; a press outside the entry that had the keys gives them to the grid (`takeFocus`) after the event; the wheel is not a press; the entry marks itself `keyEntry`. Off while a panel or the viewer is open (`layerOpen`). `test_a_press_outside_the_name_field_leaves_it_for_the_grid` checks it, and was checked to fail with the rule off | The panel's own rule is in `ModalPanel.qml`: a `FieldPress` with `active: panel.shown`, whose home takes the keys to the panel's `layerHome`. `tst_modal_panel_press.qml` 1 test: a press inside a field keeps the keys, a press on the panel's empty part gives them to its home. Not checked by switching the rule off (the memory rule keeps the repo unchanged for that), so the test's failure without it is argued, not seen. Tried in the app: a press outside a field in the log, the inbox and the library |
| 2.3 | The page's Tab stops and Escape | F14, F23, F29 | Implemented; harness checked | The grid's list is a Tab stop (`activeFocusOnTab`). Escape and Enter that no control took go to the grid from the page (`keysToGrid`, D3), off while a layer is open. The jumps for toggles and chips went; `focusGridRequested` stays for Clear, until 4.2. Each of the seven chip rows is a `KeyGroup`, one Tab stop, whose chips have `focusPolicy: Qt.NoFocus`; the arrows move inside it and stop at its ends, and Shift+Tab returns to the item the keys were on. The status bar is declared last in the page, so Tab reaches it after the grid (F29). Tests: `tst_key_controls` group tests; `tst_gallery_page` Escape and Enter from the name field. QML 288 pass | Tab order and the groups tried in the app (not yet); Tab reaching the status bar is by declaration order, not tested |
| 2.4 | The divider | F45 | Implemented; harness checked | The `SplitView`'s `handle` is a Tab stop with the focus ring; Left and Right move the tree column by 16 px, held keys keep going, and the tree keeps its minimum and the grid 160 px (`resizeTree`). `test_the_divider_moves_the_tree_column_by_the_keys` | Tried in the app; the 16 px step and the 160 px grid minimum are my choice, not in the plan |
| 2.5 | The check for raw controls, with a list of exceptions | | Implemented | `qml_text::raw_qt_controls_only_in_the_control_set` over the parse tree (`Qml::object_types`, which also reads inline components). It refuses the 14 Qt types outside the set's ten files; The exception list is gone (6.1): no file outside the set uses a raw control. 58 `pg-desktop-shared` tests pass | Nothing |
| **Phase 3. Panels** | | | | | |
| 3.1 | Every panel and the viewer on one panel type | F01, F02, F03, F16, F22, F24, F33, F40 | Partly implemented; harness checked, app not run | Sub-tasks 3.1.1 to 3.1.3 | Sub-tasks |
| 3.1.1 | Every panel, dialog and the viewer on `ModalPanel` | F01, F02, F03, F16, F22, F24, F33, F40 | Implemented; harness checked | `shared/ModalPanel.qml` (a Popup; `shown`, `home`, `dismissed`, `contentKey`, `scrim`, `scrimDismisses`) is the base of every panel: library, inbox, log, folder dialog, similar search and its preview, the confirm dialogs (`ConfirmDialog`, its instances, `DeleteRunsDialog`), the save-view dialog, and the viewer (D4, last; `opened` and `closed` renamed, as the popup has them). `ModalOverlay` and `refocus()` are gone. F16 and F02 are `test_tab_stays_inside_the_panel` (inbox, log) and `test_tab_stays_inside_the_viewer`; the folder test checks the popup's parent in place of `z`. `ModalPanel` is in `CONTROL_SET`. QML 311 pass; `pg-desktop-shared` 56 pass; `pg-desktop-search`, `-library`, `-gallery`, `pg-gallery` check clean | — |
| 3.1.2 | Nothing raw left in the panels | | Implemented; harness checked | The feature message is a `ModalPanel` with a Close button (`test_a_refused_action_says_why_and_escape_closes_it`), and the menus are `KeyMenu`s (2.1.3). The raw-control check finds none (6.1.1) | — |
| 3.1.3 | Panels and the viewer in the app: Tab and Escape | F02, F03, F16 | Partly implemented; app run offscreen | `panels_tab_sweep.json`: Tab cycles inside the log (its list, Close, Run, Delete, Verbosity, the run list) and inside the inbox (its Close and list); Escape closes each and gives the keys to the grid. In the viewer, Tab moves through the viewer's controls (the close button, then the rating bar's buttons) and never reaches the grid; Escape closes it. The library is covered by `library_tab_sweep.json` (Shift+Tab) | Not swept yet: the folder dialog (the Add folder button is now named `addFolder`; on Windows its Enter opens the system's dialog, which the plugin cannot see, so see 5.6), the similar search and its preview, the confirm dialogs and the save-view dialog. Run each offscreen with Tab and Escape |
| 3.2 | The log's delete question | F06 | Implemented; harness checked | The log's Delete older runs only asks (`deleteOlderAskRequested`); the page opens `DeleteRunsDialog` (a ConfirmDialog, the count in its question, `PanelKind.Confirm`), and its Delete calls `logModel.deleteOlderRuns()`. The swapped buttons and `confirmingDelete` are gone. `test_delete_older_runs_asks_the_page_and_deletes_nothing`, `tst_delete_runs_dialog.qml` 5 tests | Not tried in the app |
| 3.3 | The rating bar keeps the keys | F18 | Partly implemented; harness checked; app run: the focus stays on the pick button through two Spaces, so the cause is not reproduced in the focus log | Sub-tasks 3.3.1 to 3.3.4 | Sub-tasks |
| 3.3.1 | A key press on the next photo is taken; a click keeps its guard | F18 | Implemented; harness checked | `RatingBar.photo` (the HUD's index): a press by key ends the double-click guard when the photo changes, so Space picks photo after photo; a click keeps the guard the whole interval. `tst_rating_bar.qml`: 3 tests for the guard | — |
| 3.3.2 | The focus stays on the pick button in the app | F18 | Implemented; app run | `pick_space_sweep.json`: 8 Tabs reach `pick` (named); two Spaces keep the focus on it, no step to another control, no similar panel | — |
| 3.3.3 | Each Space picks the next photo, in the app | F18 | Not checked | The focus log does not record the photo | Check the verdicts and the photo in the app, or add the viewer's photo to `observe` |
| 3.3.4 | What hands the keys back on a move | F18 | Not reproduced in the moves tried | `viewer_rating_handback_sweep.json`: from the viewer's rating bar, Space twice (the viewer moves on, index 0 → 2), Right (→ 3), then Escape. Focus stays on the bar's button after each move. A digit rating (`3`, which also moves the viewer on, 0 → 1), Right and Left, in a probe kept out of the repo, also leave focus on the bar's button. The plan's cause is not in the code as read: `stepTo` takes no focus, and `show` is the only focus call | Not yet: a move that changes the bar's own state (a photo with a verdict or a fix mark, which may rebuild its buttons), or a move by click. Log the focus at each step, as the sweep does |
| **Phase 4. The guard** | | | | | |
| 4.1 | Layers register themselves | F46 | Implemented; harness checked; F46 open | `shared/LayerStack.qml` (a singleton): ModalPanel puts itself on the stack when it shows and takes itself off when it hides or is destroyed; the page is the lowest layer. The register's `stackChanged` tells the shell once (`layersChanged`, which calls `held_keys_layer_changed`), so the per-panel and viewer calls in `shell.rs` are gone (1.2's filter is told by the register). `tst_focus_guard.qml` register test. Not done: a field's right-click menu is not a layer (it needs a PanelKind member), so F46 stays open | The field's menu in the app, with 4.2's sweep |
| 4.2 | The focus guard | F05, F09, F23, F38 | Implemented; harness checked, app not run | `shared/FocusGuard.qml`, made by the page for its window: it gives the keys to the top layer's home when the focus item is hidden, disabled, hidden above, or outside the top layer; a popup that is no layer rests it. `tst_focus_guard.qml` 5 tests, the rescues counted. F23: the filter bar's `focusGridRequested` is gone (Clear's keys are the guard's rescue); `GalleryGrid.keyHome` is the page's layer home. F05 is the hidden case. F09's cases (the rejected count, a lane's Pause, the inbox's Retry and Clear) and F38's keys (a row's button goes) are rescues by the guard, not each tried; F38's rebuild cost is 5.3. Not tested: a popup that closes while the window is inactive | The app sweep (no rescue, except as the tasks name), and after a live reload with a panel open |
| **Phase 5. Area by area** | | | | | |
| 5.1 | The inbox, and the status bar's message | F09, F31, F44, F50 | Implemented; harness checked, app run blocked: the fixture has no notices (`inboxList` count 0 in `log_inbox_sweep.json`) | `notices.rs` `dismiss_selected` selects the notice that takes the place (`row_after_dismiss`, a test); Dismiss stays on, and a second click within the double-click time is not taken (`dismissClicked`). The failed files are one Tab stop (`inboxFiles`): Up and Down move its current row, Enter or Space reveals it; the Reveal buttons are not stops (`focusPolicy` NoFocus). Ctrl+C copies the details' selected part, else the notice. The status bar's message is a Tab stop while it shows, and Enter, Space or a click opens the inbox (`toastRow`). Tests in `tst_inbox_panel.qml` (3), `tst_status_bar.qml` (1); `pg-desktop-library` 37 pass. F09's inbox case (Retry and Clear turning off) and the lane's Pause are guard rescues, not tried one by one. The Ctrl+C test selects text by code, not by the mouse | The app: Dismiss by mouse and keys, the failed files by Tab, and a mouse selection in the details |
| 5.2 | The log | F20, F47, F48 | Partly implemented; harness checked, app run offscreen | `LogPanel.qml` `moveRow`: Up and Down move the current row, PageUp and PageDown a page (`pageRows`), and the view follows the row (F47). A row past the loaded records asks for the adjacent window and is set when its records come in: `joined` applies it on a real change of the count, shifted by the rows joined above (F48). A click makes its row current and gives the list the keys (F20, the row part). `tst_log_panel.qml` 4 new tests (page down then down, the next window going down, the window before going up, a click). App run offscreen (`log_inbox_sweep.json`, `log_end_sweep.json`; the focus log now reads `logList` and `logPanel` properties): Down, Up and PageDown move the current row (26 after PageDown, 25 after Up), and Home shows the file's top (`atYBeginning` true, `contentY` 0). End does not show the newest record: `following` is true, but the list stops short of its end (`atYEnd` false, `contentY` 3403 of about 3878 at 181 rows) while the log grows. A fix that positioned the view on each content-height change broke the wheel test in `tst_log_panel.qml` (the harness's wheel scroll is overridden), and one that positioned on the next event broke the same test; the cause is not settled, so the code is unchanged. Next: find the cause from the list's layout (`contentHeight`, `atYEnd` after the window replaces), then fix it with a harness case that reproduces it | The End finding above; the edge with a real file read |
| 5.3 | The library | F38, F43 | Partly implemented; harness checked, app not run | Sub-tasks 5.3.1 to 5.3.5 | Sub-tasks |
| 5.3.1 | The folders' list: Tab, the arrows, the click, and the rows kept when folders change | F38, F43 | Implemented; harness checked | `shared/LibraryPanel.qml`: the folders' list is a Tab stop and the panel's `home`; Up and Down move its current row and the view follows; Tab goes from the list to the current row's Rescan, then Remove, then leaves the row (the row buttons are `NoFocus`, and the list takes Tab to them, so no other row is reached: F43); a click makes the row current and takes the keys. `tst_library_panel.qml` 5 tests. The folders are a `ListModel` that `syncRoots` keeps in step with `roots`, so a folder that stays keeps its delegate (`test_a_change_of_folders_keeps_the_rows_that_stay`). The keys part of F38 is the guard's rescue (4.2) | — |
| 5.3.2 | Shift+Tab from the list, in the app | | Implemented; app run | It leaves the panel backwards (`library_tab_sweep.json`) | — |
| 5.3.3 | Tab and Shift+Tab into a folder row's buttons, in the app | F43 | Implemented; app run offscreen (one row) | `library_row_buttons_sweep.json`, as 0.3.4: Tab reaches the current row's Rescan and Remove, then leaves the row; Shift+Tab goes back through them. The other rows are not in the fixture | Two folder rows in the fixture, to check that the other rows' buttons take no Tab (0.3.4) |
| 5.3.4 | The kept and removing lists as `PathRows` rows | | Implemented; harness checked | `LibraryPanel.qml`: `rootRows`, `keptRows` and `removingRows` are `PathRows` (`path_rows.rs`, a Rust list model), each set by `setPaths` with `list_diff` over occurrence keys, so a removal that stays keeps its row (`test_a_removal_that_stays_keeps_its_row`, `tst_library_panel.qml`). The `syncRows` function is gone. Its QML tests run on the stub `PathRows`; the real model is checked in the app by the 5.3.2 and 5.3.3 sweeps | — |
| 5.3.5 | The mount plan's roles: `rootNotes`, `rootKinds` | | Blocked | `MOUNT_POINTS_PLAN.md` now exists, but the roles are its step 7 (waiting roots in the app), which depends on its steps 1 to 6 and is not built: `library_bridge.rs` has no `rootNotes` or `rootKinds`, so the rows have only `path` | Decide whether to build that plan. Its step 7 then adds the roles, and this row follows |
| 5.4 | The folder tree | F15, F49 | Implemented; harness checked, app run offscreen | `FolderTree.qml`: one Tab stop (`activeFocusOnTab`); Up, Down, Home and End move the keys' row (`setKey`, `moveTo`); Right opens a closed folder or goes to its first child, Left closes an open one or goes to the folder it is in (`toggleOpens`, `toggleCloses`, `pinnedRows` for the parent); Enter and Space list the row and keep the keys (`folderOpened(row, true)`), a click lists it and gives them to the grid. The rows and the pinned rows `Keys.forwardTo: [tree]`, since the view gives its current row the active focus and Space would press it. The highlight is `tree.listedRow` from `FolderModel.listedRow()`: the listed folder's row, or the nearest shown folder above it when a collapsed folder holds it (F49). `requestToggle` moves the keys onto a folder that closes over them. The keys' row is held by its folder (`keyFolder`, `keepKey` when the rows change). Moving up under the pinned rows shows the row below them. Rust: `pg_client` `Tree::parent_row`, `listed_row`, `key_of_row`, `row_of_key` (3 tests), with `parent_of` moved from `folders.rs`; the key's text is hex (1 test). `tst_folder_tree.qml` 7 tests, with a `FolderModel` stub that opens and closes rows as the desktop does. Deviation: the listed folder is an invokable, not a role, so one number serves the rows and the pinned rows. Run offscreen with `tree_sweep.json` (the focus log now reads the named row properties, `folderTree` `currentIndex` and `listedRow`): Shift+Tab reaches the tree; Down and Home move the keys' row (`currentIndex` 0 → 2); Enter lists row 2 (`listedRow` 7 → 2); Up moves 2 → 1; Right on the open row 1 steps to its child, row 2; Escape gives the keys to the grid. Not tried: a scan or reveal with the keys in the tree (the `modelReset` path runs the same `keepKey`, which the stub does not emit) | A scan with the keys in the tree; 5.5 |
| 5.5 | The similar search | F21, F30, F39 | Implemented; harness checked, app not run | `ResultTile.qml` has no keys or focus of its own; each group in `YandexPanel.qml` is one Tab stop (`activeFocusOnTab`) after its "Select all", and holds the keys on `panel.current`; the arrows step with `YandexSearch.neighbor` (`yandex.rs` `neighbour`, pure, with a test over a two-group layout: 2 tests), into the other group too; `reveal` scrolls the result's frame on screen; a click makes the result current and gives it the keys. `home` is the group holding the current result, the panel while there is none; `firstResults` gives the keys to the first result that arrives while the panel has them (`holdsKeys`: nothing, or the popup). The preview's `closedShowing(item)` gives the keys back to the result it last showed (`lastItem`, kept while it shows, since `item` is cleared first). `markTile` gives the keys to the result taking the place, or the group's last, or the panel. The menus are `ContextMenu.menu` on the tile and on the preview's right-button area (Basic's type; the popup itself cannot carry it). `tst_yandex_panel.qml` 8 tests; the stub `YandexSearch` lays out and neighbours as the desktop does. Deviations: the preview keeps a right-button `MouseArea` that accepts the press and opens nothing (without it a right press reaches the grid under the preview); the preview's `closed` carries the last shown result, not a value read before clearing. Not tried: the right button and the menu key on a tile in the app (Qt's ContextMenu on Windows; the test checks the wiring, and a test cannot send the event) | App run: Tab, the arrows across the groups, Space, the right button and the menu key on a tile and the preview; 5.7 for the seeking and volume part of F30 |
| 5.6 | The app's own folder dialog | F22 | Implemented; harness checked, app not reachable on Windows (the system's dialog opens there, `picker.rs` `native_dialog`) | `shared/FolderPickerDialog.qml`: the list is the Tab stop (`activeFocusOnTab`) and takes its keys in `listKey`: Up and Down move the row (clamped), Home and End go to its ends, Enter opens the row, Backspace goes up, and Tab goes to "Choose this folder" (`chooseHereButton`). The rows' `open` and `choose` buttons are `Qt.NoFocus`, so they are out of the Tab order. Going up: `picker_state.rs` `focus_row` is set before `names` (`picker.rs` `show_folder(folder, came_from)`, `row_of` finds the folder it came from by name, -1 when it is not listed; 2 tests in `pg-desktop-shared`, now 58 pass). The dialog's `placeKeys` runs by `Qt.callLater` after `names` changes, because the list's model reset clears the current row when the handler runs first (found by `test_going_up_puts_the_keys_on_the_folder_it_came_from`); it also runs on `opened`. `FolderPicking.qml` binds `focusRow`. `tst_folder_picker_dialog.qml` 5 new tests; QML suite 359 pass. Not tested: a held Enter opens one folder (`isAutoRepeat` is checked in code, but the harness does not send auto-repeat); Shift+Tab from the list | Not run on Windows, where `FolderPicker` opens the system's dialog and no switch turns it off. A run needs a non-Windows machine, or a test hook that forces the app's own dialog. The sweep to run then: the keys on the list, Enter, Backspace, Tab to Choose this folder, going up to the folder it came from, and a held Enter |
| 5.7 | Video keys | F30 | Partly implemented; harness checked, app not run | Sub-tasks 5.7.1 to 5.7.3 | Sub-tasks |
| 5.7.1 | Keys by media kind, the hints, seek and volume | F30 | Implemented; harness checked | `keys::viewer` splits by media kind: J and L seek 5 s on a video, `+` and `-` change the volume 5% on a video, and L (loupe) and `+`/`-` (zoom) are the still's. Four `Viewer` actions, codes 18 to 21, repeat; hints `J · L seek 5 s`, `+ − volume` on the video's line. `tst_viewer.qml` (`test_j_and_l_seek_a_video_and_the_signs_change_its_volume`); keys tests; QML 373 pass; `pg-client`, `pg-desktop-shared`, `pg-wording` pass; `REPLAY_FORMAT_VERSION` unchanged (never reaches the controller) | — |
| 5.7.2 | Play and mute are Tab stops | F30 | Implemented; harness checked | `VideoTransport.qml`: play and mute are `Qt.TabFocus`; the sliders are `Qt.NoFocus` (`test_play_and_mute_are_tab_stops_and_the_sliders_are_not`, `tst_video_transport.qml`) | The case with the transport hidden in zen is not tested (5.7.3) |
| 5.7.3 | The video's keys in the app | F30 | Not run | — | Check J, L, `+`, `-`, and Tab to play and mute in the app, with the transport hidden in zen |
| 5.8 | The frame shows whether the grid has the keys | F26 | Partly implemented; harness checked, app not run | Sub-tasks 5.8.1 to 5.8.3 | Sub-tasks |
| 5.8.1 | The frame's colour follows `keysOnGrid` | F26 | Implemented; harness checked | `Page.keysOnGrid` is true when the page is the top layer (`LayerStack.top`), the window is active, and the grid's list (`grid.keyHome`) has the focus. It reaches each `GridCell` through `GalleryGrid` and `GridRow` (`keysOn`). The selected frame is `Theme.selectionOutline` with the keys and `Theme.selectionOutlineIdle` without (`tst_gridcell_frame.qml`, 2 tests; `tst_gallery_page.qml`, `test_the_page_says_the_grid_holds_the_keys_only_with_no_layer_open`). QML 378 pass at the time | — |
| 5.8.2 | The frame in the app | F26 | Not run | — | Check the colour in the app with a layer open and closed |
| 5.8.3 | The screenshot references | F26 | Not done; needs a decision | The references in `tools/shots/reference/` change in the scenarios where the grid has no keys | Review the frames, then regenerate them |
| 5.9 | Screen readers | F28 | Partly implemented; harness checked, reader not run | Sub-tasks 5.9.1 to 5.9.7 | Sub-tasks |
| 5.9.1 | Names for the symbol buttons, the viewer's close, the video's play and mute, the sort direction, and the folder rows | F28 | Implemented; harness checked | The rating bar's eight buttons (`Accessible.name` from the tooltip; `tst_rating_bar.qml`, `test_every_button_of_the_bar_has_an_accessible_name`); the viewer's close (`Hud.qml`); the video's play and mute (`VideoTransport.qml`, `tst_video_transport.qml`); the top bar's sort direction (`TopBar.qml`); a folder row is a `TreeItem` named as it shows, and `selected` for the listed folder (`FolderTree.qml`, `test_a_row_is_a_named_tree_item`). QML 383 pass at the time | — |
| 5.9.2 | Announcements: the refused-action panel and each status toast | F28 | Implemented; harness checked | `Accessible.announce` from the panel's box (`GalleryPage.qml`, `featureBox`, since a Popup takes no attached Accessible) and on each new toast (`StatusBar.qml`). No test checks the announcement itself | Check with 5.9.7 |
| 5.9.3 | Photos' names: file name, rating, verdict, fix mark, and selected | F28 | Partly implemented; harness checked | The grid's `Entry` has no name, on purpose (`crates/model/src/grid.rs`), so names are read for the rows in view and never kept for the whole list. `GridCell.qml` names each cell from the values it has: the rating phrase, the verdict word, the fix mark (`photoName`), and `Accessible.selected` on the current cell (`tst_gridcell_frame.qml`, two tests) | The file name is not in the cell's values, and the grid model holds no name: `Entry` has none (on purpose, above), and no accessor in `gallery/items.rs` reads one. A name needs either a catalog read per row in view when the role is asked for, or a name kept per entry, which grows with the library and breaks the bounded-memory rule. Owner's choice between the two; then the role goes into `photoName` |
| 5.9.4 | The search's results | F28 | Implemented; harness checked | `ResultTile.qml` `resultName`: the size as "W×H", and the pick word when picked; `Accessible.checkable` and `checked` on the pick (`test_a_result_is_named_by_its_size_and_its_pick`, `tst_result_tile.qml`). The result's file name is not in its values, so the size and the pick are its name | — |
| 5.9.5 | A change of photo is announced | F28 | Implemented in code; not harness-checked | `GridCell.qml`: `onIsCurrentChanged` announces `photoName` when the cell becomes the current one. The harness cannot see an announcement | Check with a reader (5.9.7) |
| 5.9.6 | Fields whose label is a separate text | F28 | Implemented; harness checked | Named from their labels: the range fields' two ends (`FilterBar.qml` `Bound` `fieldName`, with `ui-range-from` and `ui-range-to`), the name field, the fix, review and duplicates drop-downs, the top bar's size slider and box and its sort box (`ui-sort`), the video's position and volume sliders, the save-view name field (`SaveViewDialog.qml`), and the log's run and verbosity drop-downs (`LogPanel.qml`). The read-only text areas are content, not fields, so they have no name. QML 390 pass | Check with a reader (5.9.7) |
| 5.9.7 | The rating popup is announced; a check with a real reader (Narrator or NVDA) | F28 | Partly implemented; reader not run | `RatingPopup.qml` announces each rating, verdict, and fix mark (set or cleared) through `Accessible.announce`; the popup's symbol alone said nothing. The reader check is a windowed run, so it needs the user's OK | Run Narrator or NVDA, with the user's OK, on the rows, the photos and the popup |
| 5.10 | Page keys, the first arrow, refused shortcuts | F25, F27, F32 | Not started | — | Settle with `PAGED_GRID_PLAN.md` first |
| **Phase 6. Close** | | | | | |
| 6.1 | No exception left in 2.5's list, and the other plans point here | | Partly implemented | Sub-tasks 6.1.1 and 6.1.2 | Sub-tasks |
| 6.1.1 | No exception left in 2.5's list | | Implemented | The list and `STILL_RAW` are deleted; the check is one test, `raw_qt_controls_only_in_the_control_set`, with no exceptions (`pg-desktop-shared` 58 pass) | — |
| 6.1.2 | The other plans point here | | Not done | The pointers in the table at the end of this plan are not written into those files yet | Write them into the plans it lists |

## Findings

"Seen in" is the strongest evidence for the fault in today's app. **App** and **Harness** are the two set-ups named above.
**Code** means read and not reproduced.

| # | Finding | Severity | Seen in | Task |
|---|---|---|---|---|
| F01 | At startup a hidden folder dialog has the keys | High | App | 0.1, 3.1 |
| F02 | Tab leaves the viewer, which can then get stuck open | High | App | 3.1 |
| F03 | Tab leaves the open panels | High | App, Harness | 3.1 |
| F04 | A drop-down opened by mouse leaves the keys with the grid | High | App, Harness | 2.1 |
| F05 | Space presses rating bar buttons that are hidden | High | Harness | 4.2 |
| F06 | The log's delete question: sent twice, dead arrows, survives a reopen | High | App, Harness | 3.2 |
| F35 | Space held on a focused button presses it at every repeat | High | App | 2.1 |
| F07 | A clicked button keeps the keys | Medium | App, Harness | 2.1 |
| F08 | The Views menu, closed with Escape, leaves the keys on its button | Medium | App | 2.1 |
| F09 | A focused control that goes away takes the keys with it | Medium | App, Harness | 4.2, 5.1 |
| F10 | The size box can't be left with Enter or Escape | Medium | App | 2.1 |
| F11 | The filter fields can't be left with Enter or Escape | Medium | App, Harness | 2.1 |
| F12 | A held key carries on into the viewer, or out of it | Medium | App | 1.2 |
| F13 | A held key repeats grid actions that should act once | Medium | App, Code | 1.1 |
| F14 | Tab never reaches the photo grid | Medium | Harness | 2.3 |
| F15 | The folder tree can't be used from the keyboard | Medium | Harness | 5.4 |
| F16 | Most of the log's controls can't be reached by Tab | Medium | Harness | 3.1 |
| F17 | Enter doesn't press a focused button | Medium | App, Harness | 2.1 |
| F19 | Clicks on empty places leave the keys in a text field | Medium | App, Harness | 2.2 |
| F20 | In the log, a click on a control or a row leaves the list without the keys | Medium | Harness | 2.1, 5.2 |
| F21 | Similar search: the focused result is off screen, and its place is lost | Medium | Harness | 5.5 |
| F22 | The app's own folder dialog: no keyboard, and dead keys after it | Medium | Harness | 3.1, 5.6 |
| F23 | Filter and top bar controls used by keyboard jump to the grid | Medium | Harness | 2.3, 4.2 |
| F31 | The inbox's failed files: a Tab stop each, and most can't be reached | Medium | App, Harness | 5.1 |
| F41 | Ctrl, Alt or Shift with an arrow, Enter or Space acts as the plain key | Medium | App, Code | 1.1 |
| F42 | A held chord becomes another action when its modifier goes up first | Medium | App, Code | 1.2 |
| F43 | Folders below the library list's view can't be reached by Tab | Medium | Harness | 5.3 |
| F47 | The log: after Page Down, the next arrow jumps back to the old row | Medium | App | 5.2 |
| F49 | Collapsing a folder over the listed one highlights a wrong folder | Medium | App | 5.4 |
| F18 | After a pick made with a rating button by key, the next Space steps | Low | App | 3.3 |
| F24 | The inbox: Reveal takes the keys, and a reopened inbox starts in the wrong list | Low | App, Harness | 2.1, 3.1 |
| F25 | No Page Up or Page Down in the grid | Low | Code | 5.10 |
| F26 | Nothing shows whether the grid has the keys | Low | Code | 5.8 |
| F27 | A refused shortcut says nothing | Low | App, Code | 5.10 |
| F28 | Little support for screen readers | Low | Code | 5.9 |
| F29 | Tab goes to the status bar before the filter bar | Low | Harness | 2.3 |
| F30 | Seeking, the volume and "Mark unavailable" need the mouse | Low | Code | 5.5, 5.7 |
| F32 | With nothing selected, the first arrow goes to the first photo | Low | Code | 5.10 |
| F33 | Closing the library gives the keys to the grid even under the viewer | Low | Code | 3.1 |
| F34 | Buttons that turn off while they work are without the keys meanwhile | Low | App, Code | 2.1 |
| F36 | Keys handled outside the key map repeat too | Low | Code | 1.3 |
| F37 | Escape held closes one layer after another | Low | App | 1.2 |
| F38 | The library's folder rows are made again at each change, and drop the keys | Low | Code | 4.2, 5.3 |
| F39 | Similar search: "Mark unavailable" removes the tile that has the keys | Low | Code | 5.5 |
| F40 | Similar search: a click on the status text takes the keys from the results | Low | Harness | 3.1 |
| F44 | The inbox: Ctrl+C copies the whole notice, whatever is selected | Low | Harness | 5.1 |
| F45 | The divider between the tree and the grid needs the mouse | Low | Code | 2.4 |
| F46 | A field's right-click menu isn't reported as an open panel | Low | App | 4.1 |
| F48 | The log: the arrows stop at the edge of the loaded records | Low | Harness | 5.2 |
| F50 | The status bar's message can only be opened with the mouse | Low | Code | 5.1 |

## Decisions

All by the user, 2026-12-17. The most proper design is chosen; how much code changes is no criterion.

| ID | Question | Decision |
|---|---|---|
| D1 | What does Escape do to the text in a field? | It leaves the field and keeps what is applied. Only text that isn't applied, such as a half-typed date, goes back. One rule for every field, the size box too |
| D2 | In the tree, do the arrows list each folder they pass? | No. They move, and Enter or Space lists. Each listing replaces the grid, so looking round the tree would lose the selected photo and its place |
| D3 | Does Escape on a control of the page go to the grid? | Yes, from every one, the tree and the divider too. An open list or menu closes first |
| D4 | Does the viewer become a popup too? | Yes, with all the panels. If it fails on a real touch screen, the viewer stays an item, and the page behind it is turned off while it is open. It still counts as a layer |
| D5 | Which keys seek and change the volume of a video? | J and L seek, beside K, which plays and pauses: the usual three in video players. + and − change the volume. Comma and full stop stay free for stepping one frame, which `VIDEO_PLAYER.md` plans |
| D6 | Is a refused shortcut shown in the window? | Yes, with its reason |
| D7 | After a button is pressed by key, who has the keys? | The button, the rating bar's too. Space then picks photo after photo |
| D8 | Do the viewer's + and − work with a modifier? | With Ctrl or Shift, yes: Ctrl with them already sizes the grid's rows, and many keyboards need Shift for +. With Alt or the Windows key, no |
| D9 | How far does one press of J or L seek, and how much do + and − change the volume? | 5 seconds, and 5% of the full volume |

## The design

**Folders.** `desktop/` is `crates/desktop/qml`. `shared/`, `gallery/`, `library/` and `search/` are the `qml` folders of
`crates/desktop-shared`, `-gallery`, `-library` and `-search`.

**Layer.** The page, the opening screens, a panel, a dialog, the open viewer or an open menu. They stack in the order they
open. Each has a *home*: the item that gets the keys when nothing better is known. The page's home is the grid.

### The rules

1. The keys are in the top layer, on an item that is visible, enabled and a real Tab stop.
2. Opening a layer gives the keys to its home. Closing it gives them back to where they were.
3. A click on a button, check box or chip takes no keys. A click in a field does.
4. A control never hands the keys on. If it hides, turns off or goes, the guard gives them to the layer's home.
5. Escape closes the top layer, one for each press. On the page it goes to the grid.
6. A list or a group is one Tab stop, and the arrows move inside it.
7. A held key repeats only what is meant to repeat, and only in the layer where it went down.

### Panels

`ModalPanel.qml` in `desktop-shared`, on Qt's `Popup`, replaces `ModalOverlay.qml`. The library, inbox, log, folder dialog,
similar search, its preview and the viewer are all made from it. Qt then does what the hand-made code tries to:

- A popup keeps Tab inside it (`qquickpopupitem.cpp`, `isTabFence`).
- Closing it gives the keys to the popup under it, else to what had them before (`qquickpopup.cpp`).
- A closed popup has no focus.

Its core, as tried in the app and the harness:

```qml
Popup {
    id: panel
    property bool shown: false      // The page's flag (libraryOpen, logOpen, inboxOpen). Not `open`: Popup has an open().
    property Item home: null
    signal dismissed                // Escape or a click outside: the page clears its flag.
    parent: Overlay.overlay
    width: parent ? parent.width : 0
    height: parent ? parent.height : 0
    padding: 0
    modal: true
    dim: false
    focus: true
    closePolicy: Popup.NoAutoClose
    visible: shown
    onOpened: (home ?? contentItem).forceActiveFocus()
    background: Rectangle { … }     // The scrim, its click (dismissed) and its wheel (taken), as in ModalOverlay.
    contentItem: Item {
        focus: true
        Keys.onEscapePressed: panel.dismissed()
    }
}
```

What it depends on. Each point broke something in a trial, or would:

| Point | Otherwise |
|---|---|
| The page gives the grid the keys when it is made: `grid.takeFocus()` in `GalleryPage`'s `Component.onCompleted` | Today they come by accident, from code this step deletes. The arrows would be dead from the start. `focus: true` on the grid doesn't replace it |
| The panel never closes itself | What is open is the page's flag. It would stay set, and the panel would not open again |
| `home` is a list or a plain `Item`, never another `FocusScope` | A scope gives the keys to whatever had them last in it. The library opened on the last used row button, which can be "Remove" |
| All the panels change in one step, the viewer with them | Popups are drawn over every item of the page. With the viewer alone as a popup, the inbox opens under it and can't be clicked |
| The controls (2.1) come first | Closing a panel would give the keys to the button that opened it |
| `Keys` and anchors stay on an `Item` inside | They don't attach to a `Popup`. The viewer, the similar search and the preview stay `Item`s, each held by a panel |
| The viewer reports its own `visible` to the shell, not the popup's | A closed popup sends no change when it is made. After a live reload with the viewer open, the grid would ignore every key |
| `featurePopup` has a higher `z` | The order over one another is the order of opening |

### Controls

A small set in `desktop-shared`, used everywhere instead of Qt's own:

| Control | Takes the keys | Keys |
|---|---|---|
| Button, check box, chip | By Tab, not by a click | Enter, the keypad's Enter and Space press it, once however long they are held. Everything else goes on to the layer |
| Drop-down | When its list opens, however it was opened. They go back where they were when it closes, unless something else took them | As Qt's. A repeated Space or Enter does nothing |
| Text field, number box | By a click and by Tab | Enter and Escape leave it (D1) |
| Slider | By Tab | The arrows move it. Escape leaves it |
| Text that can be selected | By a click, never by Tab | Ctrl+C. A press anywhere else leaves it |
| Menu | While open, and a layer while it is open (F46) | As Qt's, and Escape closes it before anything under it (D3). Its items are `KeyMenuItem`s. The press-once rule for Enter and Space is not done (Qt's menu triggers the items; a held key in a menu is not checked) |
| Group (chips, results) | One Tab stop | The arrows move inside it |

- **The layer gives the keys back, not the control.** A field, a slider or a button leaves Escape alone, and a field leaves
  Enter alone too. On the page, one handler at the root takes both and gives the grid the keys. In a panel, Escape closes it.
- **A field puts unapplied text back first, and then lets Escape go on.** The text has to go back before the keys move: a
  `SpinBox` applies its typed text when it loses the focus.
- **A field in a dialog** leaves Escape to the dialog, and its Enter only sends `accepted`. Otherwise the save-view dialog
  could not be closed with Escape.
- **A button must take Enter** (`accepted = true`). When it didn't, Enter on ⟲ turned the photo and then closed the viewer.
- **A button must take both events of a repeat.** Windows sends a held key as release and press pairs, both marked as repeats
  (`qwindowskeymapper.cpp`), and `AbstractButton` clicks at each release without looking.
- **A group is a `FocusScope` that is the Tab stop, and its items never are.** Qt brings the keys back to the item that had
  them last, and Shift+Tab leaves it. The scope holds the group's items and nothing else. The first time, and when its item
  goes, the scope passes the keys to the item in that place, or to the layer's home when the group is empty.
- **A busy control stays enabled,** shows that it is busy, and ignores presses. A disabled one loses the keys (F34).
- **Each shows a ring for keyboard focus,** and needs an accessible name when its text is a symbol.

Tried in the app: the button, the drop-down, the fields, the group of chips and the Views menu. In the harness: the group of
results and the status text. Not tried: the busy state, Escape as D1 now has it, and a drop-down that ignores a repeated Space
by itself (in the trial, the filter took its list for a layer).

### The guard

Qt leaves the keys on an item that is hidden. From one that is turned off or destroyed, it moves them to a container that
does nothing with them. One `FocusGuard` in the window watches the window's `activeFocusItem`, and that item's `visible` and
`enabled`. The item passes if it is:

1. visible and enabled;
2. a layer's home, a control that Tab stops at, an item inside a list or a group that is one of those, or text that can be
   selected;
3. inside the top layer.

Otherwise the guard gives the keys to the top layer's home.

- **It looks after the event is over** (`Qt.callLater`). A popup drops the keys a moment before it gives them back.
- **It acts only while the window is active.** An inactive window has no such item.
- **A menu is a layer.** `KeyMenu` registers as the panel base does, so the guard and the shell see it while it is open. Qt's
  `Menu` opens in a window of its own, and that is why nothing knew of it before (F46).
- **An open drop-down is not a layer.** It keeps the keys on its box, outside its list. `featurePopup` is a `ModalPanel`, so it is a
  layer while it shows. The tooltips are popups that never have keys.
- **Layers register themselves** when they open, and leave when they close or are destroyed. The base types do it. In the
  trials a list kept by hand missed the log's question and the results' menu, and the guard took the keys out of both.
- **The page registers when it is made,** not when the library is ready, so it is always the lowest.
- **It counts its rescues** in a property in debug builds, so a test can fail on one. (No function of it can be called
  `layer`: every `Item` has that property.)

Where there is a better target than the home, the owner moves the keys itself first. The tiles of a group do (F39).

### Held keys

**The key map says which actions repeat.** `repeats()` on `GridKey`, `Viewer` and `Panel` (`crates/client/src/keys.rs`), each
an exhaustive `match`, so a new action must say. Steps, zoom, row size, seeking and volume repeat. Nothing else does.

**A filter says which presses are repeats.** An event filter in C++, in `crates/desktop-shared/cpp`, installed on the
application so that it survives a live reload. It looks at the windows' `ShortcutOverride`, `KeyPress` and `KeyRelease`, and
holds the set of keys that are down.

- **A press of a key that was never let go is sent on as a repeat,** whatever its flag says. Qt marks the key as newly pressed
  when a modifier changes while it is held (`qwindowskeymapper.cpp`), so the flag alone isn't enough. The override of the
  same press comes first, so the question is whether the key was down before that.
- **When a layer opens or closes, the keys that are down are spent.** Their repeats go nowhere until they are let go.
- **It knows a key by its scan code.** With Shift let go first, Shift+Tab is pressed as Backtab and released as Tab. An event
  with no scan code, as Qt Test sends, goes by its Qt key.
- **It empties when the window loses the focus.**

The shell tells it of every change of layer (`set_panel_shown` and `set_viewer_open` in `crates/desktop/src/shell.rs`). From
4.1 on the register does.

**Every handler then reads `isAutoRepeat` and nothing else.** Recorded sessions don't change: repeats are dropped before
`Event::Key`.

Tried in the app on today's QML, with nothing but the filter added. Space held in the grid opens the viewer and stops, where
today it runs through 12 photos. Enter held closes it and stops. Escape held over the "Remove folder" question leaves the
library open. Ctrl+Shift+L, with Ctrl and Shift let go first, doesn't turn the loupe on. A held arrow goes on stepping. In
those trials the filter saw the layers change by itself; being told by the shell is not tried.

## Phase 0. The start, and the tests

**0.1 The start (F01).** `shared/ModalOverlay.qml:20` takes the keys when it is made, open or not. The page makes two folder
dialogs, closed (`desktop/GalleryPage.qml:221` and `:229`), and the last one takes the keys from the grid. The line becomes
`Component.onCompleted: if (visible) forceActiveFocus()`. Tried in the app, and in the harness after a fast, a slow and a
failed start. 3.1 replaces it.

**0.2 The page test.** In `crates/desktop/tests/qml`, on the real `Main.qml` with stubs. It checks that the grid has the keys
after the start. Then it goes through every state and every control, by click and by key, checks rule 1 after each, and
checks that Escape closes one layer at a time down to the grid.

- It needs stubs that don't exist: `FolderModel`, `Library`, `LaneModel`, `FailedFiles`, `Stages`, `CommandLine`, `Filters`,
  `FacetChoices`, `YandexSearch`, and most of `Shell`. They are made from the modules' `plugin.qmltypes`, which keeps them in
  step with the Rust.
- The `KeyMap` stub has to grow: its `panelAction` always answers -1, and it has no Enter, Space or letters.
- The test shows and activates the window itself. The app does that from C++.
- The keys it sends come from the same tables the app's hints come from (`keys.rs`), so a key added to a table without a test
  is noticed. Not done.

**0.3 The run of the real app.** Offscreen, on a made-up library in a scratch `PG_HOME`, with real key and mouse events. A
small Qt plugin loaded through `QT_QPA_GENERIC_PLUGINS` sends them, so the app needs no change. It lives in
`crates/desktop/tests`. Its sweep uses every control of a layer by click, Space and Enter, and checks where the keys are
after each.

**Status.** The tool copies the screenshot fixture under `target/focus_live`. This section asks for a made-up library in a
scratch `PG_HOME`, and the tool does not do that yet. The sweeps in `crates/desktop/tests/focus_input_plugin`
(`layers_sweep.json`, `library_sweep.json`, `library_tab_sweep.json`) cover the grid, the viewer with a held Enter, the log,
the inbox and the library. They do not cover every control, Space, F, Delete, a digit, or the arrows in each layer, which
"Done when" below asks for.

It alone can hold a key. Qt Test can't send a repeat from QML (`qtestkeyboard.h` fixes the flag to false), and the QML tests
don't have the window's filter. It sends held keys as Windows does, as release and press pairs: presses alone hide F35.

Each check goes in with the task that makes it pass, so both stay green.

## Phase 1. Held keys

**1.1 The key map (F13, F41).** Today F held opens and closes the filter bar again and again, and the digits write the same
rating at each repeat. Three places decide what repeats: `key_pressed` in `crates/desktop/src/shell.rs`, `gallery/Viewer.qml:359`
and `search/YandexPreview.qml:108`. And Ctrl+Up in the viewer picks the photo and moves on, because the arrows, Enter, Space
and Backspace don't look at the modifiers.

- `repeats()` is added, and the three lists go.
- `KeyMap` gets `viewerRepeats(action)` and `panelRepeats(action)`. A repeat of an action that doesn't repeat is taken and
  does nothing. `viewerAction`, `panelAction` and the enums shared with QML stay as they are.
- `Mods::none()`, no modifier at all, guards the arrows, Home, End, Enter, Space and Backspace in `grid`, `viewer` and `panel`.
  `Mods::plain()` lets Shift through, for Shift+R, and stays for the letters and digits.
- The viewer's + and − refuse Alt and the Windows key only (D8).
- Escape has no such rule. In `viewer` it is split from Enter, which shares its line today.

Tried in Rust but for D8: the 18 tests of `keys.rs` pass unchanged. None of them covers a modifier with these keys, so each
key needs one.

**1.2 The filter (F12, F37, F42).** As in [Held keys](#held-keys). It closes all three with no change to the QML.

**1.3 The handlers that stay in QML (F36).** The inbox's list (`shared/InboxPanel.qml:159`), a result tile
(`search/ResultTile.qml:23`) and a lane's failed link (`shared/LaneRow.qml:94`) look at `isAutoRepeat`: moves repeat, the rest
doesn't. Delete matters most: from 5.1 on, a held one would dismiss every notice. The inbox's list and the lane's link also
refuse a modifier (F41). Shift+Space on a result stays: it picks a range.

**Done when** 0.3 holds Space, Enter, Escape, F, Delete, a digit and an arrow in every layer, and lets go of Shift first in
Ctrl+Shift+L, Ctrl+Shift+N and Shift+Tab.

## Phase 2. Controls, and the page

**2.1 The controls.** As in [Controls](#controls). What goes wrong today:

| Control | Where | Today |
|---|---|---|
| Button (F07, F08) | `shared/LaneRow.qml:119`, `search/FilterBar.qml:471` and `:486`, `shared/TopBar.qml:86`, `shared/ViewsMenu.qml:9`, `gallery/GalleryGrid.qml:247` | After a click it has the keys. The arrows do nothing, and Space presses it again |
| Button (F17, F35) | Every one | Enter does nothing, as it isn't among the keys Qt takes from the platform. Space held on ⟲ turns the photo at each repeat, and each turn is written into the file |
| Button that works (F34) | `shared/InboxPanel.qml:379` and `:428`, `search/YandexPanel.qml:93` and `:185`, `search/FilterBar.qml:490` | It turns off while it works, and has no keys until it turns on |
| Drop-down (F04) | `shared/TopBar.qml:125`, `search/FilterBar.qml:271`, `:397` and `:452` | Opened by mouse, the arrows move the photo selection behind it, Escape doesn't close it, and 1 **rejects the selected photo** |
| Number box (F10) | `shared/TopBar.qml:173` | Enter and Escape leave the keys in it |
| Text field (F11) | `search/FilterBar.qml:117` and `:510` | The same, and Down too. The results can't be reached without the mouse |
| The log's and the inbox's (F20, F24) | `library/LogPanel.qml:224`, `:279`, `:305` and `:313`, `shared/InboxPanel.qml:375` | A click takes the keys from the list |

- In the name field, Down also goes to the grid, as from a search box.
- A half-typed date isn't applied: the filter still holds the bound before it (`set_bound` in
  `crates/desktop-search/src/filters.rs`). Escape shows that one again, through the field's `reload()`.
- The separate Enter handling in `shared/OpenFailed.qml:67` goes.
- The confirm dialogs stay safe. Cancel has the keys when they open, so Enter cancels.

**2.2 A press outside a field (F19).** With the name field focused, a click on an empty part of the grid, the tree or a bar
leaves the keys in it. One `PointHandler`, in an empty `Item` on top of the page, sees every press and takes none. If the same
field still has the keys once the event is over, they go to the grid.

- On top, not on the page's root: there it never sees a press on a pane, a button, a list or a scroll bar.
- After the event, or it takes the keys from the field or drop-down just clicked.
- The wheel isn't a press. Scrolling to look at something doesn't leave the field.
- Until 3.1 it does nothing while a panel is open. The panels are still items of the page, and a press in the log would send
  the keys to the grid behind it. From 3.1 on each panel has its own, as a popup is drawn over the page.

Tried in the app, and in the harness for the panels.

**2.3 The page's Tab stops and Escape (F14, F23, F29).** With the filter bar open, Tab goes round 37 controls and never stops
at the photos.

- The grid's list is a Tab stop (`activeFocusOnTab: true`).
- Each group of chips is one stop. In the import row the group holds the chips only.
- Enter and Escape, where no control took them, go to the grid from anywhere on the page (D3).
- The page declares its parts as they are seen: top bar, filter bar, tree, grid, status bar
  (`desktop/GalleryPage.qml:574`, `:632`, `:659` and `:679`). Tab follows that order. Not tried.
- The jumps to the grid go: `focusGridRequested` (`search/FilterBar.qml:52`), and the `takeFocus()` calls in the page's
  `onRecursiveToggled`, `onFiltersToggled` and `onDescendingToggled`. They made up for the click having taken the keys. Without
  2.2 they can't go: a click on "Filters" would hide the bar with the name field still focused in it. The Clear button turns
  itself off, so its call stays until 4.2.

Tried in the app, but for the order: Left and Right move in a row of chips and stop at its ends, Space and Enter pick and leave
the keys on the chip, and Shift+Tab comes back to it.

**2.4 The divider (F45).** Qt's `SplitView` has no keys. A `handle` of our own (`desktop/GalleryPage.qml:679`) is a Tab stop
with a ring, and Left and Right change the tree column's preferred width. Tried in the app.

**2.5 The check for raw controls.** A source test beside `no_colour_literal_outside_theme` (`crates/desktop-shared/src/qml_text.rs`).
It refuses Qt's own `Button`, `ToolButton`, `CheckBox`, `ComboBox`, `TextField`, `TextArea`, `TextEdit`, `SpinBox`, `Slider`,
`ItemDelegate`, `Menu`, `MenuItem`, `Dialog` and `Popup` outside the new files, in an inline component
(`component BarButton: ToolButton`) too. It starts with a list of the files still to change. The list only gets shorter, and at 6.1 it is empty and the constant goes.

**Done when** 0.3's sweep of the page and the panels finds no item without the keys it should have, and 0.2 reaches every
control of the page by Tab, in the order it is seen.

## Phase 3. Panels

**3.1 Every panel on `ModalPanel`.** As in [Panels](#panels). What goes wrong today:

- **F01:** a panel that isn't open can take the keys. 0.1 stops it at the start, and a closed popup can't at all.
- **F02:** Tab in the viewer goes to "Include subfolders" behind it. Space there gives the keys to the grid, which ignores
  every key while the viewer is open. Only the mouse closes the viewer then.
- **F03:** in the library, the inbox, the similar search, its preview and the folder dialog, Tab goes to the controls behind.
  Escape no longer closes the panel.
- **F16:** two `KeyNavigation` links (`library/LogPanel.qml:337` and `:497`) keep Tab in the log, and skip everything above its
  list.
- **F22:** closing the folder dialog over the library leaves the keys on the hidden dialog.
- **F24:** opened again, the inbox starts in its list of failed files, or in that list while it is hidden.
- **F33:** closing the library gives the keys to the grid, even with the viewer open behind it.

`ModalOverlay`, its `hidden` signal, `GalleryPage.refocus()`, every `onHidden` and `onClosed` that calls it, and the
`KeyNavigation` loops of the inbox and the log go.

| Panel | Home |
|---|---|
| Inbox | Its list of notices |
| Log, library, folder dialog | Their list. The panel's inner item until 5.3 and 5.6 make the last two usable by key |
| Similar search, its preview, viewer | Themselves. The similar search's is the current tile from 5.5 on |
| Confirm dialogs, save-view dialog | Cancel; the name field. As today |

- Each panel gets 2.2's handler, which gives the keys to its home. This closes F40: a press beside the similar search's status
  text gives the keys back to the results.
- The similar search still ignores a click outside while its `openGuard` runs.

**The tests that change.** Of the repository's 259 QML tests, 256 pass on the trial's copy once three files follow the new
type: `open` becomes `shown`, and `waitForRendering` and `findChild` take the panel's `contentItem`. Three change for real:
`test_tab_wraps_within_the_panel` (F16) and `test_delete_older_runs_asks_twice` (F06) in `tst_log_panel.qml`, and
`test_the_dialog_sits_above_the_page` in `tst_folder_picking.qml`, which checks a `z` that a popup doesn't need.

**3.2 The log's delete question (F06).** "Delete older runs" swaps buttons in its row (`library/LogPanel.qml:34` and
`:238-266`). The clicked button hides with the keys, the question is still there when the log is opened again, and after it is
confirmed Space sends it again. The app's own `ConfirmDialog` asks instead, as the cut and the folder removal do, and
`confirmingDelete` and the swapped buttons go. It is reported as `PanelKind.Confirm`, or Ctrl+Shift+L would close the log under
its own question. The log has no shell, so it tells the page through a property, as `TopBar.viewsMenuOpen` does.

**3.3 The rating bar keeps the keys (F18, D7).** Today Space on Pick picks, and the next Space steps: `show` in
`gallery/Viewer.qml:213` takes the keys at each move.

- `show` takes them no more. The panel gives them to the viewer when it opens.
- `takeClick` (`shared/RatingBar.qml`) drops a second press on the same button within the double-click time. For a press by
  key, that ends as soon as the bar shows another photo. On the same photo it stays, as the verdict may not be written yet. A
  click keeps the whole time: the second half of a double click lands on the next photo.
- The arrows still step, as a button leaves them to the viewer.

Tried in the app (offscreen, `pick_space_sweep.json`): Tab from the viewer reaches the pick button on the eighth press, and two
Spaces there leave the focus on it, with no step to another control. The photo each Space acted on is not in the log.

**Done when** the sweep is right in every panel, also over the viewer, and the screenshot scenarios show no change.

## Phase 4. The guard

**4.1 The register (F46).** Layers register as in [The guard](#the-guard), and the register tells 1.2's filter of each change.

A field's right-click menu is Qt's own, and nothing reports it, so Ctrl+Shift+N opens the inbox under it. The field registers
its menu while it is open, and the page reports it to the shell from the register, in one place. It needs a new member at the
end of `PanelKind`, which recorded sessions don't notice. With `KeyMenu` (2.1) the menu is a layer, so the register reports it as it reports a panel, with no separate report. Not tried.

**4.2 The guard (F05, F09, F23, F38).** As in [The guard](#the-guard). It closes:

- **F05:** a rating button reached by Tab keeps the keys when H hides the bar, or when the next item has no use for it. Space
  then searches for images similar to a video.
- **F09:** "N rejected hidden" hides when it is pressed, a lane's Pause goes with its row, and the inbox's Retry and Clear hide
  or turn off.
- **F38, the keys:** a changed library list makes every row again, with the button that has the keys.
- **F23, the rest:** Clear's `focusGridRequested` goes.
- It is also the second line for F02: with the viewer open, the grid isn't in the top layer. And it covers a popup that closes
  while the window is inactive, which may not give the keys back.

Tried in the app and the harness, also after the window is made again by a live reload with a panel open.

**Done when** the sweep runs with no rescue, except where a task above names one.

## Phase 5. Area by area

**5.1 The inbox (F09, F31, F44), and the status bar's message (F50).**

- **Dismiss goes on to the next notice.** `dismiss_selected` (`crates/desktop-library/src/notices.rs`) clears the selection
  today, and the next arrow goes to the top. It selects the notice that takes the place, or the last one. The details close, as
  today. Dismiss then stays enabled and keeps the keys (D7), so Space dismisses one after another. When none is left, the guard
  gives them to the list.
- **A double click on Dismiss must still remove one.** Today the first click turns the button off. It now ignores a second
  click within the double-click time, as the rating bar does.
- **The failed files are one Tab stop.** Today each row's Reveal is a stop, and a list makes only the rows near its view: Tab
  reached 13 of 40 (`shared/InboxPanel.qml:318-387`). Up and Down move in it, and Enter reveals the row's file. Tried in the
  harness.
- **Ctrl+C copies the selected part** of the details when there is one, else the whole notice. The list keeps the keys. Tried in
  the harness.
- **The status bar's message** (`shared/StatusBar.qml:118`) is a button drawn as text, and a Tab stop while it shows.

Dismiss as written here and the message are not tried.

**5.2 The log (F20, F47, F48).** Not tried.

- Page Up and Page Down move the current row, not the view alone (`library/LogPanel.qml:127`). Today one press of Down after two
  pages jumps back to the row after the old one. Where the next records are read first, the row is set when they arrive.
- Up and Down at the first or last loaded record ask for more, as `edges` does (`:119`), and go on when they arrive.
- A click on a row gives the list the keys and makes the row current (`:426`), as in the inbox. A click in the detail text still
  takes them, for Ctrl+C.

**5.3 The library (F38, F43).** A list makes only the rows near its view, so with 40 folders Tab reached the buttons of 25
(`shared/LibraryPanel.qml:71-98`).

- The list is one Tab stop and the panel's home. Up and Down move, the view follows, and Tab goes on to the current row's two
  buttons. An arrow pressed on one of those gives the keys to the list **before** it moves, or Qt leaves the old button in the Tab
  order. Tried in the harness.
- The rows come from a model that changes them in place, as the inbox's does, instead of a list of strings (`:74` and `:117`).
  `MOUNT_POINTS_PLAN.md` adds `rootNotes` and `rootKinds` beside that list: here they are roles. Not tried.
- **The kept and removing lists** (`keptRemovals`, `removingRemovals`) are plain models with buttons in them today. They take
  the same pattern: a `ListModel` kept in step with the change, one Tab stop, Up and Down moving, and each row's Discard a
  button that is not a Tab stop of its own, as the folder rows' buttons are. Not done.

**5.4 The folder tree (F15, F49).** Tab never stops at it, and its rows answer only the mouse. And with `m01/s2` listed,
collapsing `m01` highlights `m02`.

- **Two things, not one.** `currentIndex` is today both the row with the keys and the folder listed. It becomes the first only:
  the view keeps it on its row as rows come and go. The folder listed is a role of `FolderModel`, which the pinned rows use too.
  While it is inside a collapsed folder, the nearest folder shown above it is highlighted.
- **Keys.** One Tab stop. Up, Down, Home and End move. Right expands or goes to the first child, Left collapses or goes to the
  parent. Enter and Space list the folder, and the keys stay in the tree. A click lists it and gives them to the grid, as today.
- **Parent and first child** are answered by `crates/client/src/tree.rs`, with tests. `parent_of` in
  `crates/desktop-library/src/folders.rs` moves there.
- **The rows are plain items with a `MouseArea`, not buttons.** They take no focus and no key, so the tree gets every key
  itself. A click lists the folder, as it does, and nothing else reaches the row. (`Keys.forwardTo` was a workaround for
  buttons and is not used.)
- **The pinned rows** lie over the view (`library/FolderTree.qml:140`). Moving up scrolls the row clear of them, by their count
  (`pinnedRows.length`). Their column's height is a step late.
- **A folder collapsed by mouse** takes the keys if the row that had them was inside it.
- **A scan and a reveal make the whole tree again,** so the row is kept by its folder, not its number.

Tried in the app, over 76 rows: the keys but for Space, and the pinned rows. Not tried: the role, and a scan while the tree has
the keys.

**5.5 The similar search (F21, F30, F39).** Tab goes to results below the view, which doesn't follow. After the preview closes,
the keys are on the panel and not on the result it showed (`search/YandexPanel.qml:224-289`).

- Each of the two blocks of results is a group, after its own "Select all". The arrows move by the tiles' layout, from one block
  into the other, and the view follows. A click on a tile makes it current.
- The neighbour comes from a new function beside `compute_layout` (`crates/desktop-search/src/yandex.rs`), with tests. The
  gallery's `Placement::neighbor` needs rows, and the search has only each block's frames.
- The panel's home is the current tile. While there is none it is the panel itself, and the first results take the keys when
  they arrive, if the panel still has them.
- The preview closes onto the tile it last showed. `YandexPreview.close()` clears `item` before it sends `closed`, so it sends
  the tile's number along.
- "Mark unavailable" removes the tile with the keys. The group gives them to the tile that takes the place, the last one, or the
  panel.
- The menus of a tile and of the preview open through Qt's `ContextMenu`, which answers the menu key, Shift+F10 and the right
  button. A `Keys` handler never sees Shift+F10 on Windows. The `MouseArea`s for the right button go.

Tried in the harness, the new function aside: it was stood in for. The menu key was tried in the app.

**5.6 The app's own folder dialog (F22).** Used only where the system's dialog isn't (`shared/FolderPickerDialog.qml`).

- The list has the keys: Up and Down move, Enter opens the folder, Backspace goes up, and Tab goes to "Choose this folder". The
  rows' own "Choose" buttons leave the Tab order. A held Enter opens one folder.
- Going up puts the keys on the folder it came from. The picker in Rust says which row that is, or -1, and sets it before
  `names`, because the list reacts to `names`. `GUI_THREAD_PLAN.md` moves that listing off the window's thread, and the row has
  to come with it.

Tried in the harness, but for the row it came from.

**5.7 Video keys (F30, D5, D9).** Nothing seeks or changes the volume without the mouse.

- J and L seek 5 seconds back and on, and + and − change the volume by 5%, in the key map and its hint line. Both stop at
  their ends. They act only while a video is shown. L is the loupe and + and − zoom, which work on a still only, so in
  `keys::viewer` those ask `shown.still` and the new ones `shown.video`. All four repeat.
- The viewer can ask `MediaView` to play or pause (`playRequests`), and to seek (`seekRequests` counts, `seekBy` is the step in
  ms, `Viewer.seek`). The volume is the viewer's own property, which it already owns with `muted`, so `+` and `-` set it
  directly (`Viewer.changeVolume`, in 5% steps); no request is needed.
- `Hint::ALL`, the viewer's enum shared with QML, and the tests of the exact hint lines grow with them.
- The actions are `Viewer::Seek { forward }` and `Viewer::Volume { up }`, codes 18 to 21 in `ViewerAction`. They are local media
  state and never reach the controller, so no session records them and `REPLAY_FORMAT_VERSION` does not change.
- Play and mute become Tab stops (`focusPolicy: Qt.TabFocus` in VideoTransport), as the guard takes the keys when they hide.
  The two sliders stay out: a focused slider takes the arrows, which step the viewer. So do the preview's buttons.

Done in code and the harness (`tst_viewer.qml`, `keys.rs` tests): the key map by media kind, the hints, the seek and volume.
Not tried in the app: a video's keys, and Tab to play and mute with the transport hidden in zen.

**5.8 The frame (F26).** The selected photo's frame (`gallery/GridCell.qml:297`) gets a second colour in `Theme.qml` while the grid
doesn't have the keys, as in file managers. That includes an open panel or menu and an inactive window, so the screenshot
references change. The source is one property on the page, `keysOnGrid`, true only when the grid holds the keys with no layer
open and the window active. The frame reads it, and nothing else decides the colour. Partly implemented: done in code and the
harness (`tst_gridcell_frame.qml`, and the page's flag in `tst_gallery_page.qml`); the app not run. `keysOnGrid` is
`LayerStack.top === page && grid.keyHome.activeFocus && page.Window.active`; `GalleryGrid` and `GridRow` pass it to each cell
as `keysOn`, and the frame's colour is `Theme.selectionOutline` or `Theme.selectionOutlineIdle`. The screenshot references are
not regenerated.

**5.9 Screen readers (F28).** Partly implemented: the named and announced parts are in code and the harness (see the Status
row). The photos' names, the search's results, a change of photo, the rating popup, and the check with a real reader are open.

- **The photos.** A cell says its file's name, its rating, verdict and fix mark in words (`pg_wording`), and whether it is
  selected. The grid's `Entry` has no name, on purpose (`crates/model/src/grid.rs`), so names are read for the rows in view and
  never kept for the whole list.
- **A change of photo is announced.** An arrow within a row moves no focus, so a reader may say nothing.
- **Names** for the symbol buttons (✕, ≈ ▭ ⟲ ⟳ ☆ ⭐, play, mute, the sort direction), for the fields whose label is a separate
  text, for the tree's rows and for the search's results. The controls of 2.1 require them.
- **What shows for a moment** (the rating popup, `featurePopup`, the status message) is announced with `Accessible.announce`.
- It is checked with a real reader, Narrator or NVDA.

**5.10 Page keys, the first arrow, refused shortcuts (F25, F27, F32).** One change, because each touches what a recorded session
holds: `REPLAY_FORMAT_VERSION` goes up once for all three. Not tried.

- **Page Up and Page Down** (`GridKey::Page { forward }`) move the selection by the rows that fit, in its column. The grid sends
  the view's height and place with the key, as the model doesn't know them. The controller handles it with `Step`, `First` and
  `Last`, which save the session.
- **The first arrow with nothing selected** selects the first photo in view, not the first of the library
  (`crates/desktop-gallery/src/gallery/nav.rs:29`).
- **A refused shortcut says why** (D6). Ctrl+Shift+N, L or D over the library, a dialog or a menu is only logged today.
  `GlobalRefused` carries its reason, and `featurePopup` shows over the panel what to do: close it first, or turn developer mode
  on.
- **What changes with them:** `Key`, `key_of`, the hints and the bridge for the page keys; new text in the app's wording; the tests
  in `crates/client/tests/controller/panels.rs`; `a_recording_of_another_format_is_refused_by_its_version` in
  `crates/client/tests/replay.rs`, which uses 2 as a format from the future; and the format number in `session.jsonl`.

## Phase 6. Close

**6.1** 2.5's list of exceptions is empty and goes. `STILL_RAW` and its list in `qml_text.rs` are deleted, not kept empty, so no
exception list remains to maintain. The plans below point here where they overlap.

## Other plans

| Plan | What to agree |
|---|---|
| `PAGED_GRID_PLAN.md`, 5.4 | It changes how the keys move in the grid, and names neither the page keys nor the first arrow. Agree now, in its text: `GridKey::Page` carries the view's height and place; the controller answers with `Step`, `First` and `Last`; and `Last` must not need the whole list, so the paged reads supply it. The controller side is built now and the paged reads land later. (The first arrow is already decided in 5.10.) A photo is named by its link, never by its number |
| `LIVE_SCAN_VIEW_PLAN.md`, steps 7 and 9 | Step 7 raises `REPLAY_FORMAT_VERSION` too: the second to land takes the next number. Step 9 updates the tree in place, and then only a reveal makes it again |
| `GUI_THREAD_PLAN.md` | Its "saving" state blocks input like a panel, so it is a `ModalPanel`, with two differences: it refuses Escape and a click outside, and its buttons show only after 200 ms. Its home is its inner item until they do. 5.6 needs the row with the listing |
| `MOUNT_POINTS_PLAN.md` | Its `rootNotes` and `rootKinds` are roles of 5.3's model |
| `VIDEO_PLAYER.md` | 5.7's keys go through `MediaView`, so they outlive a change of player. Comma and full stop are kept for its frame step |
| `LIBRARY_FEATURES_PLAN.md`, 12.6 and 12.7 | 12.7 plans names and focus rings, which 2.1 and 5.9 do. 12.6 lists every action with its key, from the same key map |

## Order of work

1. 0.1, on its own.
2. 0.2 and 0.3.
3. Phase 1. It depends on nothing else.
4. Phase 2, in its order.
5. Phase 3 in one change.
6. Phase 4.
7. Phase 5. The faults of Medium severity first: 5.1 to 5.6. 5.10 waits for `PAGED_GRID_PLAN.md`.
8. Phase 6.

Panels can't come before controls: closing one would leave the keys on the button that opened it. The guard can't come before
the panels, as they are its layers. F47 and F48 can be fixed at any time.

## What was tried

**Phases 1 to 4 together, in the app**, but for what is marked as not tried, with 5.1's failed files and copy, 5.3's list and
5.4's keys in one scratch copy. Every control was used once by click, once with Space and once with Enter. After each, the item with the keys had to be visible
and enabled, and Escape had to bring them back.

| Layer | By click | By Space and Enter | Wrong |
|---|---|---|---|
| The page, with the filter bar open | 47 | 29, and 18 chips that only the arrows reach | 0 |
| Library | 9 | 7, and the 2 buttons of the row that isn't current | 0 |
| Log | 9 | 9 | 0 |
| Inbox | 2 | 2 or 3 | 0 |
| Viewer | 8 | 8 | 0 |

Left out: "Add folder…" (the system's dialog), Reveal (it opens the file manager), ≈ (it uploads the photo), and in the last
round the two crop buttons, which an earlier one had used. That copy had an earlier form of the held keys, and its layers were a
list kept by hand. Registering themselves was tried in the harness.

**The viewer as a popup, in the app.** The wheel, the drag, the zoom, a pinch, a swipe, a tap and a switch to another window work as
today. A video plays, stops when it closes and plays again when it opens. The inbox opens over it and gives the keys back.

**Pictures.** 20 screenshot scenarios (`tools/compare_shots.py`) are the same to the pixel as today's, but for the divider, whose
trial colour was another grey.

**Right today, and to stay so.**

- With the grid focused, the arrows scroll back to the selected photo from anywhere, up to 26 million rows.
- The focus survives a reload of the list, an emptied list, the wheel, a drag of the scroll bar and a switch to another window.
- A saved view picked from the menu gives the keys to the grid.
- Ctrl+Shift+N, L and D work from the grid, the fields, the viewer, the inbox and the log.

## Alternatives rejected

| | Why not |
|---|---|
| Only 0.1's line | It leaves F02, F03, F16, F22 and F33 |
| More `KeyNavigation` loops to keep Tab in | They are what hides the log's controls (F16) |
| Turning off what is behind a panel (`enabled: false`) | It greys the page under the scrim |
| Each surface remembers which key went down in it | The `KeyMap` has no state and the window makes six of them. The filter needs no such memory |
| Dialogs and panels that each ignore a repeated Escape | It works, and the filter does it once for all |
| A flag on the item of a group that is the Tab stop now | Qt refuses to take it from an item that has the keys, so a second stop stays behind. If that item goes, the group can't be reached |
| Seeking with Shift and an arrow | With Shift let go first, the key becomes the plain arrow, which picks, rejects or steps |

## Not checked

- A visible window: the system's folder dialog, Alt+Tab, whether Escape closes a field's own menu, a real touch screen, a
  screen reader.
- A real keyboard. That Windows goes on repeating a key after its modifier is let go was read in Qt's source and simulated.
- The similar search in the real app, as a search uploads the photo.
- The plan's Rust but for `keys.rs`, and the filter outside the trial's plugin.
- Whether Enter right after the first arrow, with nothing selected before, is dropped. `key_pressed` asks whether a photo is
  selected, and may not know of it yet.
- Linux.
