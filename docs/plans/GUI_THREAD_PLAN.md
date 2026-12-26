# The window never waits: what is left

> Record: content as of commit `26a39a84`, 2026-12-25.

The window's thread makes no catalog call, and no call to a file or a lock that can wait. Reads already run on threads of their own, and edits on a worker (`crates/desktop-core/src/worker.rs`). This file holds what is open: how the window shows an edit that isn't stored yet, the last work on its thread, and the close.

The [roadmap](../ROADMAP.md) says who writes (RM6), how changes are followed (RM9), and that edits go into a file of their own first (RM54). It wins where this file says otherwise. The contract between window and catalog is written before stage 2, step 5; the rules below are the material for it.

## Status

Every row is open.

| ID | Task | Stage |
|---|---|---|
| Shutdown | [Closing the window](#closing-the-window), [the operating system ending the session](#the-operating-system-ending-the-session) | 1, on today's worker |
| Shutdown | [The order in which things stop](#the-order-in-which-things-stop) | 2, step 4 |
| R1 to R4 | An edit that waits is shown and marked | 2, step 10 |
| R6, R7 | Edits are joined, and folders are added and removed in steps | 2, step 10 |
| Sites | [What is still on the window's thread](#what-is-still-on-the-windows-thread) | 2, step 10 |
| R8, R10 | A blocking call from the window's thread is refused | 2, step 10 |

## Rules

**R1. A read never waits for an edit, and never hides one.** What was read is one layer, and what the user changed since is drawn over it. A result is refused only for being older than what is held, not because an edit waits.

**R2. Each value carries its revision and only moves forward.**

- A result or an answer applies if its revision is not below the one held. So a list of library folders read before a removal can't bring the removed one back.
- A photo that was read by itself, or that an answer carried, keeps its own revision beside that of its page. When an older page arrives, the photo stays as it is.
- A change that comes while a read is under way is noted, one note for each photo, with its newest revision. When the read arrives, each photo with a note above it is read again. The notes are dropped when nothing is under way.
- After a photo's change only the photo and its details are read again, not the tree, the filter counts or the list.
- A read that fails changes nothing that is held. A tree or a list that is shown stays.
- The details of four photos are kept: the one open in the viewer, those before and after it, and the one selected.

**R3. A lost message is made good.** When the window falls behind and messages are dropped, it reads everything again: the loaded pages, the tree, the filter counts, the details, the saved views, the library folders, the states and the inbox. That happens at most once in 5 seconds, and never twice at the same time. RM9's change numbers replace the count of
dropped messages.

**R4. An edit that waits is shown and marked.**

- The new rating, verdict or mark shows at once. After 200 ms without an answer the value is dimmed, and a screen reader is told that it is not stored yet. One timer serves all.
- **A turn that waits shows only as waiting.** The picture's name contains its turns, and the pictures are made from what the catalog holds. A name ahead of the catalog would keep an unturned picture under the turned name.
- If an edit is refused, the stored value shows again, and the user is told. Nothing has to be read.
- **Whatever reads an edited value reads the one that is shown:** the rows, the viewer, the line of the selection, and the keys that switch a mark on and off. Else a second press would send the same value again.
- A removed library folder is dimmed and its button is off until it is gone. A folder that is being added stands below the list, not in it, since the list's rows are used to say which folder is meant.

**R6. Edits that wait are joined** for each photo and kind. Turns add up, and a sum of zero is still sent, so that each edit gets its answer. Of ratings, verdicts and marks the last one counts. Each edit gets an answer of its own. The most that may wait is set once, in the writer's design: this plan had 10,000, and `BOUNDED_MEMORY_PLAN` 7.15.2 has 1,000.

**R7. Adding a library folder** starts with checks that can hang on a dead drive. They run on a thread of their own for each folder, never behind one another. Then the folder is stored in one short write, and its scan is asked for. **A scan** starts only for a folder that is still in the library: the catalog refuses it
otherwise (built). That the window handles both orders, a scan asked for before or after the removal, is still to be tested.

**R8. A blocking call from the window's thread is refused,** in every build. A thread knows its role: window, writer or worker. The window's thread has its role from the start of Qt's event loop until its end. The call logs an error and returns the failure its caller already handles. It doesn't panic, since a panic that crosses into C++ ends the
process. Qt's own threads that make pictures are workers and may wait. One call is allowed: the wait when the session ends.

**R10. What the window may name.** `pg_app` shows its messages and its functions, and no type of `pg-catalog`. A check holds that.

**Accepted on the window's thread:** the clipboard, which Qt asks for there; the native folder dialog; what runs once before the first picture; a lock that nobody holds while waiting for a file; and tools for development.

## What is still on the window's thread

| What | Why it can wait | Where it goes |
|---|---|---|
| Beginning and discarding a removal (`crates/desktop-library/src/library.rs`) | It writes to the catalog | The writer, in pages (`BOUNDED_MEMORY_PLAN` 3.4.4) |
| The library's start | It reads and writes the catalog on the thread that stores ratings | A thread of its own (`STARTUP_PLAN` 7.3) |
| The states of the jobs, read at each message (`on_pass`) | It takes a lock of the writes into photos, and can start their thread again | The thread that receives the messages reads them and hands them over |
| Pausing a lane, the thumbnails' height, saving crops, waking a job | Locks of the job | One thread that takes them in the order they were asked, since two heights, or a pause and its end, must not change places |
| The first folder of the folder dialog (`crates/desktop-shared/src/picker.rs`, `crates/platform/src/picker.rs`) | It looks at the folder on its drive | A thread of its own for each |
| The folder dialog's list on Linux | It lists a folder | `BOUNDED_MEMORY_PLAN` 7.12 |
| Opening a video's file (`player_handle`, `crates/desktop-media/src/video_player.rs`) | It opens a file on a photo drive | A pool of threads. The handle is closed unused if the viewer has gone on |
| Starting, saving and asking the image search (`crates/desktop-search/src/yandex.rs`) | It takes the search's lock. How long its threads hold it wasn't looked at | Requests to the pool; the search sends its state |

## Shutdown

### Closing the window

The close waits, with the window still there. If the window went first and the edits were stored afterwards within a limit, some could be lost without a word.

**Every way out passes `onClosing`,** also a quit: Qt then closes each window and gives up the quit if one refuses. So the decision has to know whether the user or a quit asks. It is one value, read by `onClosing` and decided nowhere else:

| State | Meaning |
|---|---|
| Idle | No close is under way |
| Waiting | The user asked to close, and something holds it. The window takes no input |
| Complete | The window may close. The next `onClosing` accepts, and nothing takes this back |

**Two things hold a close:** an edit that was sent and has no answer yet, and an edit that was asked for but not sent. The second exists because an edit is made in a function that Qt runs a moment later (`gallery::post`). A counter stands for it, which is lowered when that function is dropped, whether it ran or not: a live reload
drops some, and a counter lowered only by running would hold the close for ever. A library folder whose checks still run holds nothing.

| What happens | Idle | Waiting | Complete |
|---|---|---|---|
| `onClosing` | Saves the last state. Nothing holds: complete. Else: waiting, and the close is refused | Refused, nothing is saved again | Accepted |
| Nothing holds any more | | Complete, and the window closes itself | |
| An edit fails | Its message, as today | Back to idle | |
| Saving the last state fails | Its message | It no longer holds | |
| "Quit anyway" | | Complete, and the window closes itself | |
| "Keep working" | | Back to idle | |
| The checks of a new folder end | The folder is added, or its refusal shown | Kept | Kept |
| A quit is asked for (a test, the session's real end) | Complete | Complete | Complete |
| `commitDataRequest` | Saves the last state, then waits up to 3 s | Waits up to 3 s | |
| A live reload | | Back to idle | |

**While it waits:**

- The last state isn't saved any more. A list that arrives changes the current photo without the user, and would start another save each time. The gate is where the controller returns `Command::SaveSession`, and it shuts only after the close's own save has passed.
- Nothing shows for the first 200 ms, since most closes take milliseconds. Then the page is dimmed, with "Saving…", "Quit anyway" and "Keep working".
- It is a panel (`ModalPanel`), so that the keys don't reach the page, with two differences: Escape and a click outside do nothing.
- Writes into photos go on.

**"Keep working"** puts back what the close had changed. The waiting edits stay. The last state is saved again later. A filter that was typed just before, and a layout that waited for a resize, start again only if the close had ended their timers: a list made without need would lose the place and the selection. A folder whose checks ended
meanwhile is added now. An edit that fails has the same effect, so that its message is seen. A last state that can't be saved has not, since that would go round in circles.

**What can be lost,** and nothing else: a folder whose checks had not ended; what the user gave up with "Quit anyway"; what was not stored when Windows ended the session or the process was killed. The first two are written into the log. A message of the inbox that was read or dismissed is safe once the user file holds it (RM46).

### The operating system ending the session

Windows asks first: Qt sends `commitDataRequest` to the window's thread and closes nothing. Windows can still call it off, and then nothing else comes. If not, Qt sends `aboutToQuit` and quits. So the answer to the question must leave a window that can go on.

| The close's state | What is done |
|---|---|
| The catalog isn't open yet | Nothing |
| Idle | The last state is saved, then the wait begins |
| Waiting | The wait. The last state is saved already |
| Complete | Nothing |

- Saving the last state here is not the save of a close. It leaves the timers as they are and drops nothing.
- The wait is for the thread that stores the edits, and for the preferences, together at most 3 seconds, or as long as the system allows (roadmap, stage 1). It can't wait for the answers, which are sent to the thread that is waiting. What isn't stored by then goes into the log.
- The process can be killed right after, so nothing relies on the ordinary close.
- Both signals of the application are connected to the page's shell, as the screenshot tests already do.
- **Not checked:** whether `commitDataRequest` reaches the app in practice, and how long the system allows.

### The order in which things stop

All owners of background work are asked at once, against one limit of 5 seconds (`STARTUP_PLAN` 8.2). What has to hold:

- What writes through the writer ends before the writer. A write that waits its turn is withdrawn. One that has begun ends, but for a statement that can't be split (RM6).
- A lane gets time for its last batch and for giving back its lease. Its present stop mark can't be used for this, since every new request sets it, and the passes store their last results after it. It needs a second mark, set only by the close.
- The image providers only read, so they may run until the end. `~Provider` waits for its threads without a limit today (`crates/desktop-search/cpp/providers.cpp`).
- `Library::stop` holds a lock of the writes into photos while it waits for their thread. Nothing that takes this lock may wait for the writer.
- The connections that read are closed before the writer's, so that the log can be copied to the end and its file removed.
- The program's own log stops last.
- Once the stop has begun, every function of `pg_app` returns an error at once.

Today's waits, one after the other: 2 s for the image search, 5 s for the writes into photos, 5 s for the job, 5 s for the inbox, and up to 11 s for the watch on the drives (`MOUNT_STOP_WAIT`). These have none: the list's reader, the image providers, the thumbnail cache and the threads that pass messages on.

## Tests

- **R2:** an old read after a newer answer; an old page after an answer; a photo that is turned while a page with it is read; a list that fails; a list of folders older than a removal.
- **R4:** a rating shows at once and is marked after 200 ms, by the test's clock; one that fails shows the old value; a mark switched twice while the first press waits ends as it was.
- **R7:** a folder's scan is refused after its removal, in both orders.
- **The close:** one test for each filled field of its table, and one for each row of the session's end. While it waits no last state is saved, and "Keep working" makes a new list only if a typed filter was waiting.
- **Order:** two heights asked for in a row are applied in that order.

## Measured

On a copy of the user's catalog of that time (230,812 photos), in a debug build, 2026-11-13:

- A read of one photo's details, entry or path took 0.05 to 0.12 ms, and at most 0.39 ms. The first on a new connection took 3 ms. Reads didn't wait for a writer: 0.16 ms at most while another connection held the write lock.
- A rating took 0.3 ms alone. While the lock was held for 7 seconds it failed after 5.3 seconds and was lost.

**Chosen, not measured:** the 200 ms before a value is marked, the 5 seconds between two readings of everything, and the 3 seconds at the session's end. How long an answer takes to reach the window isn't known either.
