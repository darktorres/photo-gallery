# Ledger: keyboard focus

> Record: content as of commit `384640ff`, 2026-12-17.
> Every finding of the focus audit, and the most proper fix for each. Churn was not a criterion. Nothing here is built.
> The fixes are designs: only the one-line form of F01 was tried, in a scratch copy of the QML.

## How to read it

**Evidence**, strongest first:

- **App**: seen in the real `gallery.exe` (built 2026-12-16), run offscreen on a made-up library of 900 photos, with real
  key and mouse events.
- **Harness**: seen with the real QML of the page, offscreen, with stand-ins for the Rust objects.
- **Code**: read in the code, not reproduced.

**Folders**: `desktop/` is `crates/desktop/qml`; `shared/`, `gallery/`, `library/` and `search/` are the `qml` folder of
`crates/desktop-shared`, `-gallery`, `-library` and `-search`.

**M1 to M5** are the shared mechanisms, described after the status table. Most findings are one of five causes, so the
proper fix is the mechanism, not a patch at each place.

## Status

| # | Finding | Severity | Evidence | Fix | State |
|---|---|---|---|---|---|
| F01 | At startup a hidden folder picker has the keys | High | App | M1 | Open |
| F02 | Tab leaves the viewer, which can then get stuck open | High | App | M1 | Open |
| F03 | Tab leaves the open panels | High | App, Harness | M1 | Open |
| F04 | A drop-down opened by mouse leaves the keys with the grid | High | App, Harness | M2 | Open |
| F05 | Space presses rating bar buttons that are hidden | High | Harness | M3 | Open |
| F06 | The log's delete question: sent twice, dead arrows, survives a reopen | High | App, Harness | Own, M1 | Open |
| F07 | A clicked command button keeps the keys | Medium | App, Harness | M2 | Open |
| F08 | The Views menu, closed with Escape, leaves the keys on its button | Medium | App | M2 | Open |
| F09 | A focused control that goes away takes the keys with it | Medium | Harness | M3 | Open |
| F10 | The size box can't be left with Enter or Escape | Medium | App | M2 | Open |
| F11 | The filter fields can't be left with Enter or Escape | Medium | App, Harness | M2 | Open |
| F12 | A held key carries on into the next surface | Medium | App | M4 | Open |
| F13 | A held key repeats grid actions that should act once | Medium | App, Code | M4 | Open |
| F14 | Tab never reaches the photo grid | Medium | Harness | Own | Open |
| F15 | The folder tree can't be used from the keyboard | Medium | Harness | Own | Open |
| F16 | Most of the log's controls can't be reached by Tab | Medium | Harness | M1 | Open |
| F17 | Enter doesn't press a focused button | Medium | App, Harness | M2 | Open |
| F18 | Fast Space presses on a rating button are dropped | Medium | Harness | Own, M2 | Open |
| F19 | Clicks on empty places leave the keys in a text field | Medium | Harness | Own | Open |
| F20 | In the log, a click on a control or a row leaves the list without the keys | Medium | Harness | M2, own | Open |
| F21 | Similar search: the focused result is off screen, and its place is lost | Medium | Harness | Own | Open |
| F22 | The app's own folder dialog: no keyboard, and dead keys after it | Medium | Harness | M1, own | Open |
| F23 | Filter and top bar controls used by keyboard jump to the grid | Medium | Harness | M2 | Open |
| F24 | The inbox: Reveal takes the keys, and a reopened inbox starts in the wrong list | Low | App, Harness | M1, M2 | Open |
| F25 | No PageUp or PageDown in the grid | Low | Code | Own | Open |
| F26 | Nothing shows whether the grid has the keys | Low | Code | Own | Open |
| F27 | A refused shortcut says nothing | Low | App, Code | Own | Open |
| F28 | Little support for screen readers | Low | Code | Own, M2 | Open |
| F29 | Tab goes to the status bar before the filter bar | Low | Harness | Own | Open |
| F30 | Seeking, the volume and "Mark unavailable" need the mouse | Low | Code | Own | Open |
| F31 | Each failed file in the inbox is its own Tab stop | Low | Code | Own | Open |
| F32 | With nothing selected, the first arrow goes to the first photo | Low | Code | Own | Open |
| F33 | Closing the library gives the keys to the grid even under the viewer | Low | Code | M1 | Open |
| F34 | Buttons that turn off while they work drop the keys | Low | Code | M2 | Open |

## The shared mechanisms

### M1. One modal mechanism, on Qt's `Popup`

**Now.** The dialogs are Qt `Popup`s. The panels are hand-made: `ModalOverlay` is a `FocusScope`, and the viewer, the
similar search and its preview are plain `Rectangle`s. A `FocusScope` doesn't confine Tab, and a hidden one keeps the
focus. So each panel has its own code to take the keys and give them back, and each has its own hole.

**Fix.** A `ModalPanel.qml` in `desktop-shared`, based on `Popup` (`modal: true`, `focus: true`), replaces `ModalOverlay`.
The library, inbox, log, folder dialog, similar search, preview and viewer are all made from it.

- Qt then does what the hand-made code tries to. Every popup is a Tab fence (`qquickpopupitem.cpp`,
  `isTabFence = true`). Closing one gives the focus to the popup under it, else to what had it before
  (`qquickpopup.cpp`, "restore focus to the next popup in chain"). A closed popup has no focus.
- Each panel names its `home`: the item that has the keys when it opens (the list, or the panel itself). It is set at every
  opening, so what was focused last time doesn't matter.
- The viewer sets `closePolicy: Popup.NoAutoClose` and keeps its own keys. The similar search ignores an outside press while
  its `openGuard` runs, as now.
- `ModalOverlay`, its `hidden` signal, `GalleryPage.refocus()` and every `onHidden` and `onClosed` handler that calls it go.
- The `KeyNavigation` loops in `InboxPanel` and `LogPanel` go: the fence wraps Tab.

**Check first**, with the viewer, because it is the largest change: its wheel, drag, pinch and video inside a popup; the
order of `featurePopup` over it; and the screenshot references. `ModalOverlay` says it is an item so that window grabs
include it, but `screenshot.cpp` says its grab has popups and menus in it.

**Not chosen:**

- The one-line guard in `ModalOverlay` alone: it fixes F01 and leaves F02, F03, F16, F22 and F33.
- More `KeyNavigation` loops: they are what hides the log's controls (F16).
- Turning off what is behind a panel (`enabled: false`): it greys the page under the dimmed backdrop.

### M2. One set of controls

**Now.** Each use of a Qt control sets its own `focusPolicy`, or forgets to. The rating bar, the inbox's buttons and the
drop-downs take the keys by Tab only. The top bar, filter bar, status bar, library and log buttons take them on a click.

**Fix.** A small set of app controls in `desktop-shared`, used everywhere instead of the raw ones:

| Control | Rule |
|---|---|
| Button, check box, chip | Takes the keys by Tab, not by a click. Enter and Space both press it, once per press. It never hands the keys on itself. |
| Drop-down | Opening its list gives it the keys, however it was opened. Closing it gives them back to where they were. |
| Text field, number box | Takes the keys on a click. Enter accepts and gives them back. Escape gives them back without accepting. |
| Slider | Takes the keys by Tab. Escape gives them back. |

- "Back" is the `home` of the layer it is in: the grid for the page, the panel's `home` in a panel.
- Each shows a visible ring for keyboard focus, and requires an accessible name when its text is a symbol (F28).
- A control that is busy stays enabled and ignores the press, so it doesn't lose the keys (F34).
- A source test beside `no_colour_literal_outside_theme` (`crates/desktop-shared/src/qml_text.rs`) refuses a raw `Button`,
  `ToolButton`, `CheckBox`, `ComboBox`, `TextField`, `SpinBox` or `Slider` outside these files. Without it, the next new
  button brings F07 back.

### M3. A rule for where the focus may be

**Now.** Qt leaves the focus on an item that is hidden, and drops it from one that is disabled or destroyed. Nothing
notices.

**Fix.** One `FocusGuard` in the window. The item with the keys must be visible, enabled, and inside the top open layer.
When it isn't, the guard gives the keys to that layer's `home`. It watches the window's `activeFocusItem` and that item's
`visible` and `enabled`.

Where a better target exists, the control's owner still moves the keys itself, before it hides. The guard covers the cases
nobody thought of. In debug builds it also logs each rescue, so a test can fail on one.

### M4. The key map says which keys repeat

**Now.** Three places decide it, each in its own way: a list in `shell.rs:266`, one in `Viewer.qml:359` and one in
`YandexPreview.qml:108`. The shell's list names what must *not* repeat, so anything left out of it repeats.

**Fix.** Two rules, in `pg_client::keys`:

1. `repeats()` on `GridKey`, `Viewer` and `Panel`, each an exhaustive `match`, so a new action must say. Only moves, zoom and
   size steps repeat.
2. A repeat counts only on the surface that saw the key go down. Each surface notes the key of its last real press, and
   ignores repeats of any other. It forgets it when it opens or gets the keys.

`key_pressed` already has `auto_repeat`. `viewerAction` and `panelAction` get it too, and the two QML lists go.

### M5. Tests at the level of the page

**Now.** The 29 QML test files each test one component alone. F01 needs the whole page: the picker that takes the keys isn't
in any test of the grid.

**Fix.**

1. A page test in `crates/desktop/tests/qml` that makes the real `Main.qml` with the stubs. It checks that the grid has the
   keys after the start, then goes through every state and every control, by click and by key. After each it checks M3's rule,
   and that Escape closes one layer at a time down to the grid.
2. A run of the real app, offscreen, on a scratch library, with real key events. The audit did this with a small Qt plugin
   loaded through `QT_QPA_GENERIC_PLUGINS`, so the app needed no change. It is worth keeping under `crates/desktop/tests`: it
   is what found that the viewer gets stuck (F02).

## High

### F01. At startup a hidden folder picker has the keys

- **Where:** `shared/ModalOverlay.qml:20`. The two pickers are `desktop/GalleryPage.qml:221` and `:229`.
- **What happens:** the arrows do nothing until a photo is clicked. This is the bug first reported: an image selected, the
  grid scrolled away, and the arrows not scrolling back.
- **Cause:** `Component.onCompleted: forceActiveFocus()` runs whether or not the overlay is open. The page makes two folder
  dialogs, closed, and the last one made takes the keys from the grid.
- **Fix:** M1. A closed popup can't take the focus. The page also gives the grid the keys itself when it is made, so the
  start doesn't depend on the order things are made in. M5's first test covers it.
- **Interim:** `Component.onCompleted: if (visible) forceActiveFocus()`. Tried in a scratch copy: the grid has the keys after
  a fast, a slow and a failed-then-retried start.

### F02. Tab leaves the viewer, which can then get stuck open

- **Where:** `gallery/Viewer.qml:209-211`; `crates/desktop/src/shell.rs:257-261`.
- **What happens:** Tab in the viewer goes to "Include subfolders" in the top bar behind it. Space there toggles it and
  gives the keys to the grid. The grid ignores every key while the viewer is open, and the viewer no longer has them. So
  the arrows and Escape do nothing, and only the mouse closes the viewer.
- **Fix:** M1 confines Tab. M3 is the second line: with the viewer open, the grid isn't in the top layer, so the keys go back
  to the viewer.

### F03. Tab leaves the open panels

- **Where:** every user of `ModalOverlay`, `search/YandexPanel.qml:98-101` and `search/YandexPreview.qml:100-103`.
- **What happens:** Tab goes to the controls behind the panel, which then work from the keyboard. Escape no longer closes the
  panel.
  - App: the library, and the inbox when its list of failed files has the keys.
  - Harness: the similar search, its preview and the app's own folder dialog.
- **Fix:** M1.

### F04. A drop-down opened by mouse leaves the keys with the grid

- **Where:** `shared/TopBar.qml:125`; `search/FilterBar.qml:271`, `:397` and `:452`.
- **What happens:** with the list open, the arrows move the photo selection, Escape doesn't close the list, and 1 **rejects
  the selected photo**. Seen in the app with the sort box, the reject included; in the harness with the other three. Opened
  with Space, the box works.
- **Cause:** `focusPolicy: Qt.TabFocus` keeps the keys off the box on purpose, so that a pick by mouse leaves them with the
  grid. But the list is open in between, and it needs them.
- **Fix:** M2's drop-down. It also serves the log's run and verbosity boxes.

### F05. Space presses rating bar buttons that are hidden

- **Where:** `shared/RatingBar.qml:117-133` (the buttons that come and go); the whole bar when H hides it.
- **What happens:** a button reached by Tab keeps the keys when it hides. Space then searches for images similar to a
  video, or marks the borders of a photo that has none. After H, the hidden button still acts instead of the viewer
  stepping. Clicking a button doesn't cause this: they take the keys by Tab only.
- **Fix:** M3. When the bar or a button hides, the viewer takes the keys.

### F06. The log's delete question

- **Where:** `library/LogPanel.qml:34` and `:238-266`.
- **What happens:**
  - App: after "Delete older runs" is clicked, the hidden button has the keys and the arrows don't move the list. The
    question is still there when the log is opened again.
  - Harness: Cancel doesn't bring the arrows back. After the delete is confirmed, Space sends it again.
- **Cause:** the question is made of buttons that swap places in the row, and its state (`confirmingDelete`) belongs to the
  panel, which is kept.
- **Fix:** ask with the app's own `ConfirmDialog`, as the cut, the folder removal and the view's delete do.
  `confirmingDelete` and the three swapped items go, and all the symptoms with them. The dialog opens with Cancel focused
  and gives the keys back to the list.

## Medium

### F07. A clicked command button keeps the keys

- **Where and evidence:**
  - App: Pause and Resume (`shared/LaneRow.qml:119`); "Save cropped copies" with nothing to save
    (`search/FilterBar.qml:471`).
  - Harness: "Cut borders from originals" (`:486`); "N rejected hidden" in the top bar (`shared/TopBar.qml:86`) and in the
    empty grid (`gallery/GalleryGrid.qml:247`); "Save cropped copies" after the system's folder dialog, which was simulated.
- **What happens:** the arrows do nothing, and Space presses the button again.
- **Fix:** M2's button. A click leaves the keys where they were, so there is nothing to give back.

### F08. The Views menu, closed with Escape, leaves the keys on its button

- **Where:** `shared/ViewsMenu.qml:9` and `:34`.
- **Cause:** the click focuses the button, the menu opens, and closing it gives the focus back to the button. Qt is right:
  the button should not have had it.
- **Fix:** M2's button. Opened by mouse, the menu gives the keys back to the grid; opened by keyboard, to the button.

### F09. A focused control that goes away takes the keys with it

- **Where and evidence** (all harness):
  - "N rejected hidden", pressed by keyboard, hides itself.
  - A lane's Pause or "N failed" link, when the lane's row ends. The keys end up on the status bar.
  - The inbox's Retry, Dismiss and Clear, pressed by keyboard, hide or turn off. The arrows stop; Escape still works.
- **Fix:** M3. The inbox's owner also moves the keys itself: after Dismiss, Retry or Clear the list takes them, so the next
  arrow continues from there.

### F10. The size box can't be left with Enter or Escape

- **Where:** `shared/TopBar.qml:173`.
- **What happens:** Up and Down change the size, which is right for a number box. But Enter and Escape leave the keys in it.
- **Fix:** M2's number box. Escape also puts back the size it had when it got the keys.

### F11. The filter fields can't be left with Enter or Escape

- **Where:** `search/FilterBar.qml:117` (the ranges and dates) and `:510` (the name).
- **What happens:** after typing a name, Enter, Escape and Down all leave the keys in the field. The results can't be
  reached without the mouse.
- **Fix:** M2's text field. Down in the name field also goes to the grid, as from a search box. See decision D1 for what
  Escape does to the text.

### F12. A held key carries on into the next surface

- **Where:** `crates/desktop/src/shell.rs:257`; `gallery/Viewer.qml:353`.
- **What happens:**
  - Space held in the grid opens the viewer, and the repeats then step it: 12 repeats moved 12 photos.
  - Enter held in the viewer closes it, and the repeat then opens it again.
- **Fix:** M4, rule 2.

### F13. A held key repeats grid actions that should act once

- **Where:** `crates/desktop/src/shell.rs:266`.
- **What happens:**
  - App: F, held, opens and closes the filter bar again and again.
  - Code: B does the same with the borders. 0, 1, 2, 4 and 5 write the same rating or verdict at each repeat.
- **Note:** the comment above the function says the verdict is not repeated. The code doesn't list it.
- **Fix:** M4, rule 1.

### F14. Tab never reaches the photo grid

- **Where:** `gallery/GalleryGrid.qml:131`.
- **What happens:** with the filter bar open, Tab goes round 37 controls and never stops at the photos.
- **Fix:** three parts.
  1. The grid's list is a Tab stop (`activeFocusOnTab: true`).
  2. Each group of chips is one Tab stop, with the arrows moving inside it. Otherwise the grid is dozens of presses away.
  3. Escape on any control of the page gives the keys to the grid (decision D3).

### F15. The folder tree can't be used from the keyboard

- **Where:** `library/FolderTree.qml:11` and `:41`.
- **What happens:** Tab never stops at it, and its rows answer only the mouse.
- **Fix:** the tree is one Tab stop, with the keys a tree has. Up and Down move, Right expands or goes to the first child,
  Left collapses or goes to the parent, Home and End go to the ends, and Enter lists the folder.
  - The row with the keys and the folder listed become two things. `currentIndex` is both today, so moving would highlight
    the wrong folder.
  - What Left and Right do is the `FolderModel`'s to answer (a row's parent and first child), so it is tested in Rust.
  - Decision D2 is whether moving also lists.

### F16. Most of the log's controls can't be reached by Tab

- **Where:** `library/LogPanel.qml:337` and `:497`; the test `test_tab_wraps_within_the_panel` in `tst_log_panel.qml`.
- **What happens:** Tab goes between the list and Close only. The run, the delete, the verbosity, the levels and the snapshots
  need the mouse.
- **Cause:** the two `KeyNavigation` links that keep Tab inside the panel also skip everything above the list. The test
  expects it.
- **Fix:** M1, and the links go. The test changes to expect every control, and no item outside the panel.

### F17. Enter doesn't press a focused button

- **Where:** every button but "Try again" (`shared/OpenFailed.qml:67`) and the lane's failed link.
- **What happens:** App: Enter on Cancel in the "Remove folder" question does nothing. Harness: the same for the others tried.
- **Cause:** Qt takes the keys that press a button from the platform's theme
  (`QQuickAbstractButtonPrivate::acceptKeyClick`), and Enter isn't among them here.
- **Fix:** M2's button. The confirm dialogs stay safe: Cancel has the keys when they open, so Enter cancels, as the comment in
  `ConfirmDialog.qml` already assumes. The separate handling in `OpenFailed` goes.

### F18. Fast Space presses on a rating button are dropped

- **Where:** `shared/RatingBar.qml:46-61`.
- **What happens:** four presses on Pick, 120 ms apart, set one verdict.
- **Cause:** `takeClick` drops a second click within the double-click time. It is there for the mouse, but it can't tell a
  click from a key.
- **Fix:** M2's button says what pressed it, and the guard applies to the pointer only. A held Space is already one press.

### F19. Clicks on empty places leave the keys in a text field

- **Where:** the empty parts of the grid, tree, top bar, filter bar and status bar; the grid's scroll bar
  (`gallery/GalleryGrid.qml:264`); the mascot.
- **What happens:** with the name field focused, clicking any of these leaves the keys in the field.
- **Fix:** a press outside a focused text field ends the edit and gives the keys to the grid. One passive handler on the page
  does it, so no area needs its own. The empty part of the grid and its scroll bar also take the keys on a press. The wheel
  doesn't: scrolling to look at something isn't leaving the field.

### F20. In the log, a click on a control or a row leaves the list without the keys

- **Where:** `library/LogPanel.qml:224`, `:279`, `:305`, `:313` and `:426`.
- **What happens:** after a click on a level, the snapshots or the verbosity, the arrows don't move the list. Clicking a row
  doesn't bring them back.
- **Fix:** M2 for the controls. A row's tap also focuses the list and makes the row current, as the inbox's does
  (`shared/InboxPanel.qml:260`), so the arrows go on from it.
- **Left as it is:** a click in the detail text takes the keys, because Ctrl+C copies the selection there.

### F21. Similar search: the focused result is off screen, and its place is lost

- **Where:** `search/YandexPanel.qml:224-289` and `:319`; `search/ResultTile.qml:15-19`.
- **What happens:** Tab moves to results below the view, and the view doesn't follow. After the preview closes, the keys are
  on the panel, not on the result that was shown.
- **Fix:**
  - The results are one Tab stop. The arrows move between the tiles by their layout, and the search's model finds the
    neighbour, as the gallery's does.
  - The view follows the focused tile.
  - The preview closes onto the tile it last showed, which may not be the one it opened on.

### F22. The app's own folder dialog

- **Where:** `shared/FolderPickerDialog.qml:104-135`; `desktop/GalleryPage.qml:508-511`. Only where the system's dialog isn't
  used.
- **What happens:** a folder can't be opened from the keyboard. Closing the dialog over the library in any way (a choice,
  Cancel, Escape) leaves the keys on the hidden dialog, and Escape no longer closes the library.
- **Cause of the second:** `refocus()` sets `library.focus = true`, which doesn't take the keys from the hidden dialog.
- **Fix:** M1 gives the keys back to the library. In the dialog, the list has the keys: Up and Down move, Enter opens the
  folder, Backspace goes up, and Tab goes to "Choose this folder". Going up puts the keys on the folder it came from.

### F23. Filter and top bar controls used by keyboard jump to the grid

- **Where:** `search/FilterBar.qml:52` and the handlers that send `focusGridRequested`; `desktop/GalleryPage.qml`, the
  top bar's `onRecursiveToggled`, `onFiltersToggled` and `onDescendingToggled`.
- **What happens:** toggling a chip by keyboard moves the keys to the grid, so choosing two chips means tabbing there twice.
- **Cause:** the jump makes up for the click having taken the keys (F07). It can't tell a click from a key.
- **Fix:** M2. With no focus taken on a click, there is nothing to make up for: `focusGridRequested` and the three
  `takeFocus()` calls go. Clear turns itself off, and M3 covers that.

## Low

### F24. The inbox: Reveal, and where it starts

- **Where:** `shared/InboxPanel.qml:375` and `:318`.
- **What happens:**
  - Harness: a click on Reveal takes the keys from the list. It matters only when the reveal fails: a successful one closes
    the inbox and focuses the grid (App).
  - App: opened again later, the inbox starts in its list of failed files, or in that list while it is hidden.
- **Fix:** M2 for the button. M1's `home` starts every opening in the list of notices.

### F25. No PageUp or PageDown in the grid

- **Where:** `crates/client/src/keys.rs` (`Key`, `grid`); `crates/desktop-shared/src/keymap.rs` (`key_of`).
- **Fix:** a `GridKey::Page { forward }` that moves the selection by the rows that fit in the view, keeping its column. The
  model finds the item, as it does for a step. The log and the inbox already have these keys.

### F26. Nothing shows whether the grid has the keys

- **Where:** `gallery/GridCell.qml:297-303`.
- **What happens:** the selected photo's frame looks the same whether or not the arrows will move it. F01 was hard to
  recognise because of this.
- **Fix:** a second colour in `Theme.qml` for the frame while the grid doesn't have the keys, as file managers do.

### F27. A refused shortcut says nothing

- **Where:** `crates/desktop/src/shell.rs:979`; `crates/client/src/controller.rs:583` and `:588`.
- **What happens:** Ctrl+Shift+N, L or D over the library, a dialog or a menu is only logged, and so is L outside developer
  mode.
- **Fix:** `GlobalRefused` carries its reason (a panel is open, or developer mode is off), and the window says it in
  `featurePopup`, as it does for the borders.

### F28. Little support for screen readers

- **What is missing:**
  - The photos: no name, and the selected one isn't marked (`gallery/GridCell.qml:426`).
  - The symbol buttons with no name: ✕ (`gallery/Hud.qml:145`); ≈ ▭ ⟲ ⟳ ☆ ⭐ (`shared/RatingBar.qml`); play and mute
    (`shared/VideoTransport.qml`); the sort direction (`shared/TopBar.qml:135`).
  - The fields whose label is a separate text: the sort box, the size slider and box, and everything in the filter bar.
- **Fix:**
  - A cell says its file's name, with its rating, verdict and fix mark in words, and whether it is selected. The words are
    `pg_wording`'s, given by the model with the row.
  - M2's controls require a name where the text is a symbol, and take their caption's.
  - What only shows for a moment (the rating popup, `featurePopup`, the toast) is also announced
    (`Accessible.announce`, Qt 6.8 and later).
  - It needs a check with a real screen reader (Narrator or NVDA).

### F29. Tab goes to the status bar before the filter bar

- **Where:** `desktop/GalleryPage.qml:574`, `:632`, `:659` and `:679`.
- **Cause:** Tab follows the order the items are declared in: top bar, status bar, filter bar, then the tree and grid.
- **Fix:** declare them as they are seen: top bar, filter bar, tree, grid, status bar.

### F30. Seeking, the volume and "Mark unavailable" need the mouse

- **Where:** `shared/VideoTransport.qml:67-111`; `search/YandexPreview.qml:170-194` and `:310`;
  `search/ResultTile.qml:213-224`.
- **What happens:** the transport's controls are kept out of Tab on purpose, so they can't hold the keys when they hide. K
  and M play and mute, but nothing seeks or changes the volume. "Mark unavailable" has no key either.
- **Fix:**
  - With M3 the reason is gone, so these controls can be Tab stops.
  - Keys of their own for seeking and the volume, in the key map and its hint line. Left, Right, Up and Down are taken:
    Shift+Left and Shift+Right for seeking, Shift+Up and Shift+Down for the volume.
  - The menu key and Shift+F10 open a tile's menu and the preview's.

### F31. Each failed file in the inbox is its own Tab stop

- **Where:** `shared/InboxPanel.qml:318-387`.
- **What happens:** the list is kept out of Tab, but each row's Reveal button isn't. Tab goes through all of them to reach
  Retry.
- **Fix:** the list is one Tab stop. Up and Down move in it, and Enter reveals the row's file.

### F32. With nothing selected, the first arrow goes to the first photo

- **Where:** `crates/desktop-gallery/src/gallery/nav.rs:29`.
- **What happens:** scrolled deep into the library with nothing selected, an arrow jumps back to the top. The comment says the
  first item is meant; what it doesn't weigh is where the user is looking.
- **Fix:** the first arrow selects the first photo in view.

### F33. Closing the library gives the keys to the grid even under the viewer

- **Where:** `desktop/GalleryPage.qml:806`, where the other panels call `refocus()`.
- **What happens:** with the viewer open behind the library, closing the library would leave the viewer stuck, as in F02. The
  library only opens over the viewer through F02's hole.
- **Fix:** M1 removes the handler.

### F34. Buttons that turn off while they work drop the keys

- **Where:** `shared/InboxPanel.qml:379` (Reveal) and `:428` (Copy); `search/YandexPanel.qml:93` and `:185`.
- **What happens:** pressed by keyboard, the button is disabled while its work runs, and Qt takes the keys from it.
- **Fix:** M2: a busy control stays enabled, shows that it is busy, and ignores presses.

## Decisions to make

| # | Question | Recommendation |
|---|---|---|
| D1 | What does Escape do to the text in a filter field? | Keep it and leave the field. The filter is applied as it is typed, and Clear already removes it. |
| D2 | In the tree, do the arrows list each folder they pass? | No: they move, and Enter lists. Listing at each step would load a large folder for every key press. |
| D3 | Does Escape on a top, filter or status bar control go to the grid? | Yes. It is the quick way back, and Escape does nothing there today. |
| D4 | Does the viewer become a popup too? | Yes, if the check in M1 passes. If it doesn't, the viewer stays an item, and the page behind it is turned off while it is open: it covers the window, so nothing is seen greyed. |

## Order of work

1. F01's one line, so the arrows work now.
2. M5's page test. It fails for most of this list, and each later step turns part of it green.
3. M1: F01 for good, F02, F03, F16, F22's keys and F33. Start with the viewer (D4).
4. M2 and M3: F04, F05, F07 to F11, F17, F18, F20, F23, F24 and F34. F06 goes with them.
5. M4: F12 and F13.
6. The rest, each on its own: F14, F15, F19, F21, F22's keyboard, F25 to F32.

## Checked, and right

- With the grid focused, the arrows scroll back to the selected photo from anywhere: up to 26 million rows in the harness, and
  in the app.
- The focus survives a reload of the list, an emptied list, the wheel, a drag of the scroll bar, and switching to another
  window and back (harness).
- The confirm and save-view dialogs confine Tab and give the keys back.
- A click outside the library, inbox, log or similar search closes it and gives the keys back.
- The inbox and log, opened over the viewer and closed with Escape, give the keys back to the viewer.
- A saved view picked from the menu, by mouse or by keys, gives the keys to the grid.
- Ctrl+Shift+N, L and D are picked up from the grid, the text fields, the viewer, the panels, the dialogs and open lists.
- A live reload tells the controller that the viewer is closed.

## Not covered

- The real app with a visible window: the system's folder dialog, Alt+Tab, touch, and a screen reader.
- Similar search in the real app: a search uploads the photo. The harness covers its keys.
- Linux.
- The grid's display changes made after the build of 2026-12-16 were covered in the harness only.
