# Live view: folders fill in while they are scanned

> Record: content as of commit `26a39a84`, 2026-12-25.

New photos appear about once a second while a folder is scanned, and nothing the user does is disturbed by it. Today the window is told only when the whole walk has ended (`Change::Scanned`), though its rows are stored in batches meanwhile.

What a scan stores is final from the start: RM19 of the [roadmap](../ROADMAP.md) settles what became of a photo when it is stored, so no row has to be hidden until the walk ends. Pages, their revisions and how a list follows a change are RM9's and [PAGED_GRID_PLAN](PAGED_GRID_PLAN.md)'s.

## Status

Nothing is built. The numbers are the plan's old ones, since the roadmap cites them.

| ID | Task | Stage |
|---|---|---|
| 1 | A batch asks the disk before its transaction | 2, step 2 |
| 4 | A batch is written by its size or its age | 6, item 1 |
| 5 | A scan says that rows were stored | 7 |
| 6, 7 | When the window reads again | 7 |
| 8, 9, 10 | The list, the tree and the filter counts change without a jump | 4, what is left 7 |
| 11 | The messages from the library to the window | 7 |
| 12 | What the log says of each refresh | 7 |
| 13 | The comments in the code | With each step |
| 14 | The chosen values are measured | 7 |
| 15 | The tests | With each step |

Steps 5 to 15 are designed again after stage 5, since the server then sends the messages. What is below is material for that.

## 1. A batch asks the disk before its transaction

`ScanWriter::enter` and `record_file` (`crates/catalog/src/writers.rs`) ask the disk whether a file or folder is still where the catalog last saw it (`OnDisk`, `crates/scan/src/holds.rs`). They do this inside the write transaction, so a slow drive holds up every other write, and RM6 forbids it. The comment at the top of `crates/scan/src/lib.rs`
says already that it isn't so.

1. A read outside any transaction finds the questions of the batch (`ScanLease::batch_questions`): the places of each new folder's identity, and those of each file listed under a name it has no link for. The batch bounds their number.
2. The disk is asked, and the answers are kept.
3. The transaction runs with these answers. If it needs one that isn't there, because a row changed in between, it is rolled back, the missing question is asked, and it runs again.
4. After three rounds it is stored with the answer "still there", which the writer already uses where it can't tell, and the log counts it.

Tests: a disk that checks that no transaction is open while it is asked; a row changed between the question and the transaction makes it run again.

## 4. A batch is written by its size or its age

A slow or sparse folder tree stores nothing for a long time, since a batch is written only at 10,000 entries (`BATCH`, `crates/scan/src/pace.rs`). It is also written once it is 1 second old, and also while the walk waits for a slow listing (`take` in `walk.rs` gets a deadline). RM6 bounds its transaction as well.

Tests: an age of zero gives a batch for each folder, one of an hour gives one batch; an old batch is written while the walk waits.

## 5 to 11. What the live view keeps to

- **The signal** is sent after a batch that changed something a view shows, and never on a rescan where nothing changed. It says only that something changed, so it may be lost or joined with others.
- **The window's own reads win.** At most one reading of a kind is under way. One in the background never cancels one the user asked for, and is given up when the user asks for something.
- **The pauses follow the cost:** four times the last read and twenty times the last work in the window, at least 1 second for the list, 2 for the tree and 3 for the filter counts, and at most 5 minutes. A read that fails doubles its pause. At the end of a walk only the least pause counts. If a read takes over 15 seconds, it waits for the end of the
  walk. RM9 has its own least pause for a list, which counts.
- **Nothing is read** while the user types a filter, while a "Reveal" waits, or while the viewer is open. Filter counts that aren't shown are not read.
- **The list** keeps the photo at the top at its exact place, shows no "Loading…", and changes nothing while the view moves.
- **The tree** gets the folders that came and loses those that went, without being built anew. It opens single folders by itself only at the first reading, so a tree that the user closed stays closed.
- **A screenshot test** waits for the last refresh, but not for one that the viewer holds back.

## 12, 14. The log and the measurements

- One record for each refresh: why, how long it waited and read, how long the window worked, how many entries, and whether it was shown, held back, failed or overtaken. One for each walk: how many were asked for, joined and put off, by reason.
- The values above are chosen. They are measured on a made-up library of about 50,000 small pictures in 2,000 folders: batches about once a second, no two refreshes of a kind at the same time, the tree without a rebuild, one last refresh after the walk, and no slow handler on the window's thread.

## Tests of the view

- With a clock of the test: changes are joined; a slow read makes the pauses longer; the end of a walk uses the least pause; a failure; a read of the user's while one in the background runs, and the other way round; counts that aren't shown.
- A photo added above the view leaves the top photo at its place, and the selection with it.
- The rows of the tree after any change are those of a tree built anew, and a tree closed by the user stays closed.
- During a scan: open the viewer, type a filter, and use "Reveal". None is disturbed.
