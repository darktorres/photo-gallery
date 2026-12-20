# UI/UX plan: flat buttons and their discoverability

> Record: content as of commit `2d2531db`, 2026-11-29.

Status: **Open, for review.** Nothing here is changed in the code yet. Line numbers are as of 2026-11-29 and will drift.

## Why

Qt's `Button { flat: true }` draws no background and no border in the Fusion style until the pointer is over it.
Next to other buttons it reads as a label or a link, so the user may not see that it can be clicked. The Yandex
panel's "Select all" button was the first case noticed: its neighbours "Save picked", "Open in browser" and "Close"
are raised, so "Select all" looks like text. Nothing in the git history or the plan docs says that was a deliberate
choice; `flat: true` has been there since the first import (`88e780b8`).

The same effect comes from `ToolButton`, which is borderless until hovered in Fusion, even without `flat: true`.

## Inventory: buttons with `flat: true`

| #   | File:line                                       | Button (objectName / text)                                                         | Where it sits                                            | Notes for review                                                                                     |
| --- | ----------------------------------------------- | ---------------------------------------------------------------------------------- | -------------------------------------------------------- | ---------------------------------------------------------------------------------------------------- |
| 1   | `crates/desktop/qml/YandexPanel.qml:90`         | Select all / Select none (`ui-select-all`, `ui-select-none`), one per result group | Beside the group title ("Other sizes", "Similar images") | Reported first. Disabled while a search or save runs.                                                |
| 2   | `crates/desktop/qml/FolderPickerDialog.qml:120` | `choose` (`ui-choose`)                                                             | Row in the folder picker                                 | Likely the dialog's main action; flat makes it the least visible choice.                             |
| 3   | `crates/desktop-shared/qml/InboxFileRow.qml:81`         | `inboxReveal<index>` (`ui-inbox-reveal`), one per inbox file                       | Per-file row action                                      | Disabled while `panel.revealing`.                                                                    |
| 4   | `crates/desktop-shared/qml/TaskRow.qml:162`            | `taskToggle` (Pause / Resume), one per lane row                                    | Lane row, under the drive's toggle cell                  | Its accessible name carries the drive, so the visible label alone is not enough to tell rows apart.  |
| 5   | `crates/desktop/qml/LibraryPanel.qml:83`        | Remove (`ui-remove`), one per root folder                                          | Root folder row                                          | Destructive action shown as plain text. Consider whether it should look more like one.               |
| 6   | `crates/desktop/qml/LibraryPanel.qml:125`       | Discard removal (`ui-discard-removal`), one per kept root                          | Under "removal kept" label                               | Undo for #5; same question.                                                                          |
| 7   | `crates/desktop-shared/qml/StatusBar.qml:159`          | Inbox count (`ui-inbox`), `highlighted` when unread > 0                            | Status bar                                               | Already highlighted when there is something to read; the flat style may hide that it is a button.    |
| 8   | `crates/desktop-shared/qml/StatusBar.qml:190`          | Log (`ui-log`), dev mode only                                                      | Status bar, shown with `devMode`                         | Dev-only, so it is low priority.                                                                     |

## Inventory: `ToolButton`s that look flat without `flat: true`

These are borderless until hovered because `ToolButton` is styled that way. Same question as the table above.

- `crates/desktop/qml/Hud.qml:133`
- `crates/desktop/qml/RatingBar.qml:51, 62, 74, 85, 110`
- `crates/desktop/qml/VideoTransport.qml:54, 91`

## Decisions to make

1. **Rule for which buttons are flat.** Proposal: actions that take effect on the item or dialog the user is looking at
   (Choose, Select all, Save) are raised. Row-level actions that repeat once per row (Pause, Reveal, Remove) may stay
   flat, but then they need a visible affordance: a hover and focus highlight that the Theme sets, or an icon.
2. **Destructive actions (#5, #6).** Remove and Discard removal are text-only. Decide whether Remove should look like
   a button and whether it needs a confirmation.
3. **ToolButton styling.** Decide whether the Hud, rating and video-transport buttons should keep the borderless look
   (common for toolbars) or get a visible frame or a hover background from `Theme.qml`.
4. **Theme-level fix or per-button fix.** A single change in `Theme.qml` (a hover and pressed background for flat
   buttons) would cover all of the above at once; per-button changes are the alternative.

## Verification when this is picked up

- Check each change in a windowed run, not only with `QT_QPA_PLATFORM=offscreen`: the offscreen platform uses
  FreeType fonts, so the look differs from Windows.
- These QML tests look up the buttons by `objectName` or click them, so run them after changing the matching item:
  `tst_folder_picker_dialog.qml` (`choose`, #2), `tst_inbox_panel.qml` (`inboxReveal0`, #3), `tst_lane_row.qml` and
  `tst_status_bar.qml` (`laneToggle`, #4). The Yandex panel has no test that looks up "Select all" (#1).
- Compare before and after screenshots of the Yandex panel header and the status bar.
