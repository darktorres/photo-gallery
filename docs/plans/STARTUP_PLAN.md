# Start and close: what is left

> Record: content as of commit `26a39a84`, 2026-12-25.

The window is on the screen about a second after the start, whatever the catalog needs. Work that takes longer than a moment is shown in the window, with real progress where it can be measured, and can be stopped. The opening of the catalog, the preparing screen and the
drives, cache and graphics device that no longer hold the start are built. This file holds what is open. Where the [roadmap](../ROADMAP.md) says otherwise, it wins. The numbers are kept, since code and the roadmap cite them.

## Status

Every row is open.

| ID | Task | Stage |
|---|---|---|
| 2.4 | A folder moved to the place of one of its own parents | 1 |
| 8.1 | The window stays until the user's edits are stored | 1 |
| 8.3 | Windows ending the session doesn't lose the last edits | 1 |
| 7.1 | Long background work has a row in the window | 2 |
| 7.2 | The cleanup of the thumbnail cache at the start can be stopped | 2 |
| 7.3 | The library's start has a thread of its own and can be stopped | 2 |
| 7.5 | Compacting the catalog is an action | 2 |
| 8.2 | Everything else stops within 5 seconds | 2 |
| 8.4 | The log names each part of the close | 2 |
| 6.2 | The folder, the sort and the last photo are saved at once | 4 |
| 9.1 | The start is measured against its targets | 4, and again in 5 |

The checks that need a real window, a sleeping drive or a quiet computer are in [OPEN_ITEMS](OPEN_ITEMS.md).

## The start

**2.4. A moved folder.** `move_folder` onto the row of one of its own parents (`/a/b/c` moved to `/a`, while `/a` still has its row) would make a loop in the tree and run without end. The walk moves a folder only when no row is at the new place, so nothing reaches this today. "Locate" (RM28) and the journal
will, so it is checked first.

**7.3. The library's start** runs on the thread that also stores ratings, preferences and the session (`crates/desktop-library/src/library.rs`). Its first step can wait 10 minutes for another process, and all of them wait with it. It gets a thread of its own, a stop and a row. The close only sees a start that
has finished, so one that ends after the close has begun stops itself.

**6.2. Saved at once.** Until the whole list is read, the folder, the sort and the last photo are kept back (`listing_save_pending`, `selection_pending`), and are lost if the window closes before that. The library starts only after the list too (`StartGate`). With the paged grid neither waits for a list (RM11).

## Work in the background

**7.1. Rows.** The window has rows only for crops and lanes (`rows_of`, `crates/desktop-library/src/lane_model.rs`). The version upgrade, the hiding and the deleting of a removal, the cleanup of the cache, compacting, and the first filing of the sort tables (stage 3) get rows, with counts where there are some. A row
is gone when its work is.

**7.2. The cleanup of the thumbnail cache** (`sweep_orphans`, `crates/library/src/removals.rs`) goes through all photo numbers at each start. In most logged runs it took 7 to 182 seconds, with no row and no way to stop it. It looks for a stop, says how far it is, and reads in ranges (RM6). First it is looked at whether it must run at every
start, or only when something was removed while the app was closed.

**7.5. Compacting** holds the catalog throughout and is done while the app opens, when it is owed. It becomes an action in the library panel, by the way RM6 describes.

Tests: each job shows its row while it runs and none afterwards; the cleanup stops at the close; a close during the library's start leaves nothing running; a rating is stored while that start waits; compacting that is owed doesn't delay the opening.

## The close

**8.1. The window stays until the user's edits are stored.** After 200 ms it says "Saving…", with "Quit anyway" and "Keep working". Today the close waits 2 seconds (`STOP_WAIT`, `crates/desktop-core/src/worker.rs`), while a write may wait 5 seconds for its turn, so a rating given just before can be lost. The design is
in [GUI_THREAD_PLAN](GUI_THREAD_PLAN.md), section Shutdown.

**8.2. Then the window goes, and everything else stops within one limit of 5 seconds,** on a thread of its own while the window's still answers Windows. The log names what was left, and the process ends. RM6 and stage 2, step 4, say what happens to the write-ahead log and the owner's lock. These have no limit
today: the end of the catalog's reader and of the quick reads (`crates/app/src/point.rs`), `waitForDone` (`crates/desktop-search/cpp/providers.cpp`), the queue of the thumbnail cache, and the end of Qt and of the graphics device.

**8.3. Windows ending the session** is not handled: the app listens neither to `commitDataRequest` nor to `aboutToQuit`, and the last state is lost. The design is in the same section of `GUI_THREAD_PLAN`. How Windows treats the process when the session ends after the window has closed is not known.

**8.4. The log.** In six of nine logged closes more than half the time was in or around four parts without a name: the end of the quick reads, the picture engine, Qt, and the graphics device.

Tests: a read, a picture and a drive that hang together: the process ends within the limit and names them. A rating behind a lock held for 4 seconds is stored. A second start during the close waits, then opens.

## Targets

**9.1.** The `startup` record gets the time to the window, whether the preparing screen was shown, the time of each step, the first page, and when every picture on the first screen is sharp. The targets are counted from the start of the program. They are goals of a test: a slower start causes no error.

| | Measured | Target |
|---|---|---|
| Cold: window on the screen, nothing owed | 1.3 to 2.1 s (five starts, 20 and 21 December, without emptying the file cache) | 1.5 s |
| Cold: the right photos in place as tiles, in any sort, and the visible part of the folder tree | Photos 1.3 to 2.2 s, by name only; in another sort after the whole list. Tree 4.5 to 10.8 s | 2 s |
| Cold: every picture on the first screen sharp, videos included | Not recorded. Loading 55 to 100 pictures from E: takes 0.3 to 1.2 s (calculated) | 3 s |
| Repeated start: window on the screen, nothing owed | 0.6 to 1.5 s (nine runs, 10 to 15 December; which were repeated is not recorded) | No slower |
| Window on the screen, work owed | Not measured since the window comes first | The same as with nothing owed |
| Longest time the window doesn't answer | 3.0 to 7.2 s, when the whole list arrives | None, with the paged grid |
| Process gone after the window | 0.6 to 4.8 s | 5 s at most |

- **Cold** means that Windows' file cache was emptied before the start (`tools/purge.ps1 -Full`, elevated). 9 of 10 starts on the user's library have to meet the target. The user runs them or agrees to them.
- They hold for the last folder, without a filter, in every sort. A start that converts the catalog is not counted.
- If the photos' drive sleeps, the first two targets still hold, and the tiles say that the app waits for the drive.
- They are checked in stage 4, and again in stage 5 with the server not yet running.

## Decisions in force

Code names these by number.

| | Decision |
|---|---|
| Q1 | A migration that only adds things makes no copy of the catalog first. What is lost is the way back to an older build. RM10a and RM20 say what holds for the user's catalog |
| Q3 | A second start brings the open window to the front. If that one is closing, the new one says so and waits. It is a lock on `window.lock` in the catalog's folder and a local socket named after the folder. `pg-driver` and `--screenshot` take no part. RM7 changes this with the owner's lock |
| Q4 | Closing the window during the opening stops at the next safe point, and after 2 seconds the process ends anyway. Each step can be repeated or goes on |
| Q6 | The process lives at most 5 seconds after its window has gone |
| ST-D1 | One window, which loads its page once the app is open |
| ST-D2 | A fast start looks as if there were no opening: no preparing screen flashes by. It shows after 300 ms |
| ST-D3 | The opening has a progress value of its own (`PrepareWatch`), not a job's `Control` |
| ST-D4 | A step leaves the opening only if the app is right without it |
| ST-D5 | A number that isn't ready is shown as unknown, never as zero or as a part |
| 2.1 | The totals of the lanes are counted after the opening, behind one key (`meta.upgrade_root_sets`): a photo below it is counted and kept by the triggers, one above it is left alone until the count is there. It moves in the transaction that counts |
| Phase 3 | Every step of the opening says what it does and how far it is, and can be stopped, but for the recovery of the log and the end of a rebuild. Nothing is broken off before the catalog is held alone, since an error there reads as "not there" |
| 5.1 | The app opens while the drives are still being read. A drive nobody has read yet is unread, not away: its photos get no mark, and nothing counts as failed. What would take it for unplugged waits for the first read |
| 5.2 | The thumbnail cache opens on its own thread, and until then keeps nothing |
| 5.3 | The window waits at most 2 seconds for the graphics device, and then goes on without it |
