# The window: keys, layers and look

The rules that the window's code keeps, and why. Comments cite this page as "plan 2.1", "F19" or "D3". What is still open is in [FOCUS_LEDGER](../plans/FOCUS_LEDGER.md) and [UI_RESTYLE_PLAN](../plans/UI_RESTYLE_PLAN.md).

## Who has the keys

At any moment one thing has the keyboard. It is visible, and it is in the layer on top.

**A layer** is the page, an opening screen, a panel, a dialog, the open viewer or an open menu. Layers stack in the order they open. Each has a *home*, the item that gets the keys when nothing better is known. The page's home is the grid.

1. The keys are in the top layer, on an item that is visible, enabled and a real Tab stop.
2. Opening a layer gives the keys to its home. Closing it gives them back to where they were.
3. A click on a button, check box or chip takes no keys. A click in a field does.
4. A control never hands the keys on. If it hides, turns off or goes, the guard gives them to the layer's home.
5. Escape closes the top layer, one for each press. On the page it goes to the grid.
6. A list or a group is one Tab stop, and the arrows move inside it.
7. A held key repeats only what is meant to repeat, and only in the layer where it went down.

**Decided** (2026-12-17):

| ID | Decision |
|---|---|
| D1 | Escape leaves a field and keeps what is applied. Only text that isn't applied, such as a half-typed date, goes back |
| D2 | In the folder tree the arrows only move. Enter or Space lists the folder, since each listing replaces the grid |
| D3 | Escape goes to the grid from every control of the page. An open list or menu closes first |
| D4 | The viewer is a popup, as all panels are |
| D5 | J and L seek in a video, K plays and pauses, + and − change the volume. Comma and full stop are kept for single frames |
| D6 | A shortcut that is refused says why, in the window |
| D7 | A button pressed by key keeps the keys. So Space picks photo after photo |
| D8 | The viewer's + and − also work with Ctrl or Shift, not with Alt or the Windows key |
| D9 | J and L seek 5 seconds, + and − change the volume by 5% |

## How it is built

| Part | Where | What it does |
|---|---|---|
| 1.1 The key map | `crates/client/src/keys.rs` | Says for each action whether it repeats, and that arrows, Enter, Space and Backspace do nothing with a modifier (F41) |
| 1.2 The filter for held keys | `crates/desktop-shared/cpp/held_keys.cpp` | Sees which keys are down. When a layer opens or closes, those keys are spent until they are let go (F12, F37). Qt marks a held key as new when a modifier changes, so its flag alone isn't enough |
| 2.1 One set of controls | The `Key*.qml` files of `crates/desktop-shared/qml` | Buttons press once by Enter or Space, however long it is held (F35). A busy control stays enabled and ignores presses, since a disabled one loses the keys (F34). A group is a scope that is the stop itself |
| 2.2 A press outside a field | `FieldPress.qml` | Leaves the field (F19). It sees every press and takes none. The wheel is no press |
| 2.3 The page's Tab order | `GalleryPage.qml` | Top bar, filters, tree, grid, status bar. Escape and Enter that nobody took go to the grid |
| 2.4 The divider | `GalleryPage.qml` | A Tab stop. Left and Right move it by 16 px |
| 2.5 The check | `crates/desktop-shared/src/qml_text.rs` | Refuses Qt's own controls outside the set |
| 3.1 Panels | `ModalPanel.qml`, on Qt's `Popup` | Qt keeps Tab inside, gives the keys back on closing, and a closed popup has none. The page's own flag says what is open, so a panel never closes itself. Its home is a list or a plain item, never a `FocusScope`, which would give the keys to its last button |
| 4.1 The register of layers | `LayerStack.qml`, `Layer.qml` | Layers put themselves on it. It tells the filter of 1.2. An open drop-down is no layer |
| 4.2 The guard | `FocusGuard.qml` | Looks after each event whether rule 1 holds, and else gives the keys to the home. It counts its rescues in debug builds, so a test can fail on one |
| 5.8 The frame | `GridCell.qml`, `keysOnGrid` in `GalleryPage.qml` | The selected photo's frame is paler while the grid doesn't have the keys (F26) |
| 5.9 Screen readers | Each control | Signs have a name in words, what shows for a moment is announced, and so is a change of photo |

**In each place:**

- **The inbox:** Dismiss goes on to the next entry and keeps the keys; the failed files are one Tab stop (F31); Ctrl+C copies the selected part (F44).
- **The log:** Page Up and Page Down move the current row (F47); at the edge of what is loaded, more is asked for (F48).
- **The library:** the folders are one Tab stop, and Tab goes on to the current row's buttons only (F43). Rows that stay keep their item (5.3.4, F38).
- **The folder tree:** the row with the keys and the folder listed are two things. While the listed folder is hidden in a closed one, the nearest one shown above it is marked (F49).
- **The similar search:** each block of results is one Tab stop, and the arrows go from one into the other. Closing the preview gives the keys to the result it showed.
- **The menus** open by Qt's `ContextMenu`, since no key handler sees Shift+F10 on Windows.

**Tests:** `tst_gallery_page.qml` and the panels' own tests with stand-ins; `tools/focus_run.py` with the plugin in `crates/desktop/tests/focus_input_plugin`, which sends real key events to the real app without a window, held keys included.

**Tried and dropped:** `KeyNavigation` loops to keep Tab in a panel, which hid controls; turning off what is behind a panel, which greys it; each place remembering the keys that are down; Shift with an arrow for seeking, since the key turns into a plain arrow when Shift is let go first.

## Look

The colours, sizes and gaps are in `crates/desktop-shared/qml/Theme.qml`, the only file with colours written out, and a test refuses one elsewhere.

| What | Rule |
|---|---|
| Text | 13; captions 12; titles 15 bold; section headings 13 bold; opening screens 18 |
| Gaps | 2, 4, 8, 12 or 16. Panels, the filter panel and both bars begin 16 px from the edge; what lies on a photo 12 px |
| Corners | Controls 6; panes, popups, menus and backings on a photo 8; panels 12; check boxes and small tags 4 |
| Lists | Stand in a `ListPane`, with `RowFill`: the chosen row is blue with a bar at the left, grey while the keys are elsewhere |
| Buttons | One filled button in each place. In a dialog Cancel, then the main one, at the right. 30 px high, 26 in a row |
| Deleting | Red words on the button that asks. A red fill only on the answer that deletes |
| Off, tooltips | Controls that are off at 45%. Tooltips after 500 ms, at once for the keys |
| Counts | "Filters (3)" after a word, "3" after an icon, "Image · 214" on a choice |
| Words | "Image", not picture or photo. A capital first, no full stop after a short message, "…" only where the next step asks for something. Parts of a line are joined by " · ". Sizes are "6000 × 4000", times "2026-12-18 10:20" |
| White on blue | Kept by the owner, knowing that its contrast is 3.3 to 1 |

- **The window** is at least 760 by 480, the grid 280 wide, the tree 160.
- **A short top bar** gives things up in an order (`TopBar.qml`), but never the control that has the keys: digits typed into the size box would else rate a photo.
- **A change of width** keeps the selected photo in place if it is in view, else the photo at the top, and the same one until the user scrolls, selects or lists something else. Choosing anew each time creeps upwards.
- **Background work** is one line in the status bar. A card with a row for each drive opens after 150 ms under the pointer. For 500 ms after its rows change it takes no press.
- **The filter styles** share one core: what is set, how it is cleared, and its words (`QueryFacet`, `describe_facet`). A style only lays it out. After a change of style, and after clearing, the keys stay in the panel, since the next digit would else rate a photo.
- **Clear filters** and not "Show all", since clearing goes back to the default, which hides rejected photos.
