# Files that can't be read: what is left

> Record: content as of commit `26a39a84`, 2026-12-25.

What the background passes do with a file they can't read or decode. The rule is RM12 of the [roadmap](../ROADMAP.md): a retry waits for its cause to be gone, and all waits stand in one list in the catalog. Stage 1 builds that list for the writes into photos, and stage 6 brings the passes into it. This file says what the code does today and what the change
needs.

## Status

Every row is open. Step 5.5, by which the import leaves a file it couldn't read as not imported, is built, but for the limit of tries.

| ID | Task | Stage |
|---|---|---|
| 5.0 | Telling the causes apart | 1 for the writes, 6 for the passes |
| 5.1 | A pass ends quickly when the app closes | 2, with step 4 |
| 5.2 | A failure is stored when it is seen | 6, item 2 |
| 5.3 | Hashes and placeholders have a list of failures and a Retry | 6, item 2 |
| 5.4 | The list of waits serves the passes | 6, item 2 |
| E2 | Failures stored earlier as permanent are tried again once | 6, item 2 |

## What happens today

| Pass | A file that can't be read | A file that doesn't decode |
|---|---|---|
| Import | Stays not imported, and is marked for this run of the app | Stored as failed |
| Hashes, borders | Marked for this run | Stored as failed |
| Thumbnails | Nothing is stored. It holds the pass's mark back, so all photos after it are looked at again in each round (`first_failed`, `fold` in `crates/thumbs/src/lib.rs`) | Stored as failed |
| Placeholders | Nothing is stored or said. It is tried in each round | Stored as failed |

- A mark for this run ends only with the app, also when the drive comes back. "Retry" doesn't end it either: for the import it takes only files that didn't decode.
- An error that belongs to no file, such as a worker that can't start (`Class::Other`), is stored as the file's failure by the import and the borders, and not by the thumbnails.
- One file that still owes its hash keeps the whole filter "without duplicates" from being complete.
- A walk that failed, or that stopped on a full disk, is started again only by the next start of the app.
- An own case is a decoder that ends the process: nothing is stored, and the next start takes the same file again. RM26 ends that.

## 5.0 Telling the causes apart

The place is asked first and the error's code second. The checks exist and are used in two places: `probe_place` (`crates/library/src/lanes.rs`) for a library folder, and `folder_present` (`crates/writeback/src/lib.rs`) for writes. They become one function in the catalog's crate or below it. It is never called inside a transaction or on the
thread that takes the results, since asking a dead drive can't be broken off.

One table maps the codes, in place of `unplugged_code` in `crates/platform/src/drive.rs`. It is a plain function over numbers, so Linux tests Windows' codes too.

| Cause in RM12 | Windows | Linux |
|---|---|---|
| The drive is away or locked | 21, 1112, 1167, and 2 or 3 if the drive isn't there | ENODEV, ENXIO, and EIO or ENOENT if the drive isn't there |
| The file is not found | 2, 3 | ENOENT |
| Another program has it open | 32, 33 | Only a lease, for writing (RM53) |
| It may not be read or changed | 5, 19. 5 also comes for a file that is about to be deleted | EACCES, EPERM, EROFS |
| The drive can't read it | 23, 483, 1005, 1117 | EIO |
| The disk is full | 39, 112 | ENOSPC |
| Not enough memory for one picture | `OutOfMemory` | The same |
| Unknown | All others | All others |

- `NotFound` alone counts as an unplugged drive today (`unplugged` in the same file). That is right for a library folder and wrong for a file.
- A decoder's own error at the end of a file is no read error. That is built: a failure carries its class (`crates/jobs/src/failure.rs`), but not the code.
- Network errors (53, 55, 59, 64, 67, 121, 1231, 1232) don't occur, since network drives are refused.
- To find out with a drive: which codes Windows gives when a USB drive is pulled in the middle of a read, and whether unlocking a drive is told to the app.

## 5.1 A pass ends quickly

- A long statement of a pass, such as the read of all photos for the thumbnails, looks for no stop. It is split into ranges (RM6) or broken off by SQLite's progress handler.
- The thumbnail cache is closed while a job may still run in it, since nobody hands the result of the job's stop to `App::shutdown` (`crates/app/src/app.rs`). The close is one design with stage 2, step 4.
- A read that hangs in a drive can't be ended by the app (RM36).

## 5.2 A failure is stored when it is seen

Failures of thumbnails are gathered for up to 2 seconds or 200 files and then stored. When the pass's writer has stopped, because the cache is full or failed, the batches that still wait are dropped with the failures in them. A pass that isn't complete finds them again later, so what is lost is the count shown, and time.

With one list and one writer a failure goes into the list with the batch it belongs to, on every way out of the pass. It is stored before the pass's mark moves, so that no file is skipped.

Tests: a file that makes a decoder panic, in a batch that is dropped; the cache full; a stop while a reader hangs.

## 5.3 Hashes and placeholders

`FilePass` (`crates/model/src/notice.rs`) knows only thumbnails, borders and import. The hashes report as the import, and the placeholders not at all. Decided with the owner: two more names, `Duplicates` and `Placeholders`, each with its own list, message and Retry, so that no pass clears another's. A pass that is switched off clears its own.

By RM46 a file that two passes can't read is one entry in the inbox. The list behind it still says which passes wait.

## 5.4 The list of waits

What the passes need from RM12's list, found while this plan was written:

- **The due time is stored,** and "waiting" is a state that a write sets and clears. A list that left a file out until some minute, without a write, would no longer agree with the total that triggers count.
- **A wait is cleared** by any change of the photo's size, date, turns or presence, by any stored result of the pass, by a new version of it, and by Retry.
- **A lane's idle wait** already takes the earliest of two times (`crates/library/src/lane.rs`). The earliest due time of its drive becomes the third. It lies always in the future, or the lane would run in circles.
- **An index by pass and due time** is needed: without it the question took 309 ms at 200,000 waits, with it at most 1.5 ms (measured in November, on a catalog of 190,000 photos).
- **The thumbnails' mark** moves on when a pass is complete, also past files that wait. `first_failed` and `fold` are deleted, since the list brings those files back.
- The spacing of tries is RM12's.

Tests: each cause for each pass, also with a restart in between; a file that waits is in no list, and one that is due is; a drive that is pulled in the middle of a pass and comes back; a pass that is switched off leaves its waits and wakes nothing.

## E2. Failures stored earlier

Before the end of November the import stored any read error as the file's permanent failure. Those rows can be told by the system's code at the end of their text, "(os error …)". Stage 2 keeps the text as recorded, and stage 6 queues them again once, when each gets its reason. Whether the 15,676 failed files of E: are of this kind isn't known; the
texts tell it.
