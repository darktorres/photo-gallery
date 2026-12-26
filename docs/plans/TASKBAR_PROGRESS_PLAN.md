# Progress on the Windows taskbar

> Record: content as of commit `26a39a84`, 2026-12-25.

The window's taskbar button shows how far background work is: a bar that fills, yellow when paused, red when files have failed. Not built. It comes after stage 5 of the [roadmap](../ROADMAP.md), since the state then comes from the server.

## What it shows

| State | Taskbar |
|---|---|
| Files have failed, work runs, its size is known | Red, at its share |
| Files have failed, otherwise | Red, full |
| Paused, a pass is under way, its size is known | Yellow, at its share |
| Paused, otherwise | Yellow, full |
| Work runs, its size is known | Green, at its share |
| Work runs, its size isn't known | Moving |
| Nothing runs, nothing has failed | Nothing |

- **"Files have failed"** means that the inbox shows an entry for failed thumbnails, borders, imports or folders. An entry that was dismissed doesn't count, nor one whose files are being tried again.
- Red goes before yellow.
- A scan whose size isn't known shows a full bar when it is red. That is accepted.

## How

- **`crates/platform/src/taskbar.rs`** makes the calls to Windows (`ITaskbarList3`: `HrInit`, `SetProgressState`, `SetProgressValue`), on the window's thread only. On other systems it does nothing. The features of the `windows` crate it needs are already on.
- **Three functions without Qt or Windows** in the desktop crate, each with tests: whether something has failed, which state is shown, and the share in steps of 1,000. Windows is called only when the result changes.
- **It is asked for anew** at each change of progress, of the inbox and of the window's visibility, and when Windows sends `TaskbarButtonCreated`, as after a restart of Explorer.
- **The window is named by itself** (`Main.qml` hands it over), not taken as the one that has the focus: a reload during development can open a second one.
- A call that fails is logged once, and the next change tries again. Nothing else fails because of it.

## Tests

- Each row of the table, the order of red and yellow, a share above 1, a size of 0.
- By hand, on a made-up catalog: a run with and without failures, pause and resume, dismiss and retry, Explorer started again while files have failed, the window minimised and restored.
- To find out while building: whether the message must be registered before the window shows, and whether the bridge can take a window as it is.
