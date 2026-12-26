# Keyboard and screen reader: what is open

> Record: content as of commit `26a39a84`, 2026-12-25.

The rules, the decisions D1 to D9 and the parts that are built are in [WINDOW](../reference/WINDOW.md). The numbers are cited from the [roadmap](../ROADMAP.md).

## Status

| Row | What | When |
|---|---|---|
| 5.10 | Page keys, the first arrow, refused shortcuts | Stage 4 |
| 5.9.3 | A photo's file name for a screen reader | Stage 4 |
| 5.2 | End in a log that grows | Alongside |
| 5.8.3 | New reference pictures | Alongside |
| 4.1 | A field's own menu as a layer | Alongside |
| 5.9.7 | A check with a real screen reader | Alongside, with the owner's yes |
| The questions below | | The owner |
| The runs below | | Alongside |

**The owner decides:**

- **A held Shift+Right in the viewer,** with Shift let go first: today the photos then go on moving, since the key counts as a plain arrow. Is that wanted? (F42)
- **Enter on a closed drop-down** does nothing today, as in Qt; Space opens it. Should Enter open it too?

## 5.10. Page keys, the first arrow, refused shortcuts

One change, since each touches what a recorded session holds: `REPLAY_FORMAT_VERSION` goes up once.

- **Page Up and Page Down** (F25) move the selection by the rows that fit, in its column. The grid sends the view's height and place with the key, since the model doesn't know them. `Last` must not need the whole list ([PAGED_GRID_PLAN](PAGED_GRID_PLAN.md) 5.4).
- **The first arrow with nothing selected** takes the first photo in view, not the first of the list (F32, RM11).
- **A refused shortcut says why** (F27, D6). Ctrl+Shift+N, L or D over the library, a dialog or a menu is only logged today. The refusal carries its reason, and the panel that shows it says what to do.

## 5.9.3. A photo's file name

A cell says its rating, verdict and fix mark in words, and whether it is selected. The name is missing, since the grid's entry has none, on purpose. With the pages of stage 4 the names come with the rows in view and go with them.

## Alongside

- **5.2.** End in the log stops short of the newest record while the log grows (`atYEnd` stays false). Two repairs broke the test of the wheel. First the cause is found in how the list places its rows, then a test shows it.
- **4.1.** A right click in a text field opens Qt's own menu, which nothing reports, so Ctrl+Shift+N opens the inbox under it (F46). It needs a member of its own at the end of `PanelKind`.
- **`OpenFailed.qml`** still handles Enter by itself, though its button does so already.
- **5.8.3.** The reference pictures show the old frame where the grid doesn't have the keys. They are looked at, then made anew, with those of the restyle ([OPEN_ITEMS](OPEN_ITEMS.md)).
- **5.9.7.** With Narrator or NVDA: the folder rows, the photos, the message at the bottom, the refused shortcut, the rating that shows for a moment, and the fields whose label stands beside them.

**Runs of the real app** that are missing:

- the similar search and its preview, the confirm dialogs, "Save view": Tab stays inside, Escape closes;
- two folders in the library, so that Tab is seen to skip the buttons of the other row;
- the inbox: Dismiss by mouse and by key, the failed files, a selection copied. The made-up library has no notifications yet;
- a video: J, L, + and −, and Tab to play and mute while the bar is hidden;
- the frame's colour with a layer open and closed;
- in the viewer, that each Space on a verdict's button acts on the next photo (F18);
- a held key in a menu; a scan while the folder tree has the keys; a window made anew with a panel open;
- with a visible window: the system's folder dialog, Alt+Tab, a touch screen; and on Linux.

The app's own folder dialog, used only where Windows' isn't, has never been run in the app.
