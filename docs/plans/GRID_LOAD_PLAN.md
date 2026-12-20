# Current grid: load time until the paged grid replaces it

> Record: content as of commit `ec4fc503`, 2026-12-20.
> 6.0, LD17, the six steps of L1 with the list in chunks, and the memory report of `list_sort_probe` are committed (`cdb72099`). L5 with L6
> is described as it stands in the working tree, not committed. "Today" in the tables below is the code before all of it.

**Goal.** Shorten the wait on today's whole-list grid, from opening a folder to its first rows, and to the full list. For the
user's library of 97,672,357 photos the full list takes 17.9 minutes, and nothing shows until it is in.

**How, in short.** In name order, the rows are shown as they are read, so the first screen no longer waits for the list (L1). Eight
connections then read the list: the whole real list took 197 s that way, and 102 s with a read-ahead (L5, L6). The work on a whole list
leaves the window's thread, so the window does not freeze (L4).

**Scope.** `PAGED_GRID_PLAN` replaces the whole list at its Phase 5 switch. This plan covers the time until then, and what it
builds for the whole list is dropped at that switch. Until then the list still grows with the library, which breaks the
bounded-memory rule (`BOUNDED_MEMORY_PLAN` 1.2). L3 makes each row smaller; only the paged grid ends the growth.

**How sure each claim is.** **Recorded**: from another plan. **Measured**: a probe or an app run, M1 to M44 under
[Measurements](#measurements). **Tested**: a test that ran. **Prototype**: built and tested in a scratch copy, not in the app.
**Read**: the code says so. **Calculated**: arithmetic on the figures named. **Reasoned**: none of these.

**The ids of `STARTUP_PLAN` Phase 6.** That plan defines 6.1 to 6.5 twice, with different meanings. Here they always mean its later
section, "Phase 6 as the order uses it": 6.0 the cut dialog, 6.1 first page then the full list, 6.2 changes saved at once, 6.3
separate reader threads, 6.4 progress, 6.5 the full list over several connections.

## Status

A row changes state only when its evidence (a commit, a test or a log) is in the row.

| ID | Lever | State | Evidence | Next |
|---|---|---|---|---|
| L1 | Show name order as it is read | Built, all six steps, committed (`cdb72099`) | The tests of [the steps](#steps), and the QML tests of the page, the grid and the top bar. In the app as built: the first photos after 0.38 to 0.52 s, at 3 million photos (M43). The prototypes: M18 to M20, M34, M35, M40 and M41 | — |
| L5 | Eight connections | Built, not committed; the sorted list's sort is still L4's rest | The tests of [L5's build](#l5-eight-connections). In the app at 3 million photos, warm: the whole list by name in 1.9 to 2.4 s against 5.9, by size 3.2 to 3.3 s against 7.0 (M44). The whole real list in 197 s by a probe (M29) | Commit; then the sorted list (L4) |
| L4 | Whole-list work off the window's thread | Built with L1, but for sorted lists, committed (`cdb72099`) | The window's freeze is 3.0 to 7.2 s for the full list (M33). In the app's prototype, at 3 million photos, a refresh takes 1.3 to 2.1 ms of the window, plus the rows on screen that change (M40) | Sorted lists, next |
| L6 | Read-ahead, or memory mapping | Read-ahead (LD15), built with L5, not committed | The tests of [L6's build](#l6-read-ahead-or-memory-mapping). M44 is warm, so it shows none of the read-ahead's gain; the whole real list in 102 s by a probe (M29) | Commit with L5 |
| L3 | A smaller kept row | Measured (M10); designed on paper only | 80 bytes a row, 7.8 GB for the full list | Only if the paged grid is still far off |
| L2 | Read less for each row | Dropped (LD11) | It would save about 0.2 µs of a row's 10 (M16) | — |
| L7 | An index per sort, for the whole library | Dropped (LD1) | The whole list takes 10 times as long through the index (M15) | — |

## Decisions

All accepted by the user, 2026-12-20: LD1 to LD13 first, then LD14 to LD20, which came from checking what was unchecked and designing what
was not designed, then LD21 to LD24, which came from running the prototype in the app (M35), on other drives (M38) and on a catalog whose
log was empty (M39).

| ID | Question | Decision | Why |
|---|---|---|---|
| LD1 | Build L7, an index per sort? | No | The first 500 rows come in 25 ms, but this grid needs the whole list, and that takes 62 to 66 s through the index against 6.2 s today (M15). The paged grid gives the quick first page without it |
| LD2 | Connections for the grid's read | Eight | Cold, on the real catalog: 1 connection reads 100,000 rows a second, 4 read 330,000, 8 read 530,000 and 12 read 620,000 (M14). The paged plan has eight too (2.3) |
| LD3 | Are L1 and 6.1 one piece of work? | One build; the list is read from one state of the catalog | See [Why one state](#why-one-state-and-not-pages) |
| LD4 | The count while a list loads | Unknown until the total is read, then the total with progress: 6.4 and ST-D5 | The total takes up to 7.4 s, the first rows 13 ms (M17). Counting the rows examined costs nothing that can be measured |
| LD5 | A refresh of the list on screen | Held until it is complete, then compared with the list shown, as today | Shown part by part, the photos below the part read so far would vanish and come back. With nothing on screen, a refresh streams like any list |
| LD6 | Parts that arrive while the viewer is open | Appended. Only a list that replaces the one shown is held | An append moves no photo to another number (M18), so the viewer's photo keeps its own |
| LD7 | What the rest of the app is told | `ListGrew` for each part; `ListShown` and `ListPositioned` once, at the end | With `ListShown` at each part, the start would end after the first, and a Reveal would say that a photo in a later part is gone |
| LD8 | The End key, and the viewer's next step at the last loaded photo | Both wait: the viewer for the next part, End for the list's end | Stopping there passes the loaded part off as the whole list. The last page is read in 8 ms (M17), but a list loaded in part has no place to show it |
| LD9 | An edit made while a list streams | Each edited file is noted until the stream ends, and read again in each part that holds it | Nothing stale in 4,000 random streams. Checking whole parts against an edit counter would read 19 times as much again (M18) |
| LD10 | A stream that fails | The parts shown stay, with a visible mark that the list is incomplete | They are the right folder's photos. Today's message shows only over an empty list, so the mark is new. A refresh that fails keeps the old list, as today |
| LD11 | Which joins leave the full read (L2) | None | See [L2](#l2-read-less-for-each-row-dropped) |
| LD12 | A refresh asked for while a list loads | It waits for the end: 6.3. One at most. A change of folder, sort or filter cancels, and so does the rejects toggle | A refresh every 2 s let no list finish in 30 s; waiting, five did (M20). Cancelling also loses the selection: `Grid::request` keeps it only when nothing is loading |
| LD13 | Other reads while a list streams | Three threads, each with its connection: the list; the tree and the filter counts; the quick reads (details, turned files, the inbox's) | 6.3. A photo's details take 0.25 ms. On one other thread they waited 7 to 14 s behind the filter counts. Between the parts, on the stream's own connection, they fail (M19) |
| — | Part sizes | 500 photos first, then 5,000 at a time | |
| — | A saved list on disk | No | G1 of the paged plan |

| ID | Question | Decision | Why |
|---|---|---|---|
| LD14 | How do the eight connections see one state? | By SQLite's snapshots, and not by holding the write gate | One write transaction, of hiding a folder, held the catalog for 228 s (M33), and the list would wait for it. By snapshot, none of 4,000 starts was mixed and no write was held back (M27). It needs `SQLITE_ENABLE_SNAPSHOT` in the project's fork of rusqlite, and two calls in `pg_sqlite` |
| LD15 | Read-ahead or memory mapping? | Read-ahead, in blocks of 64 KiB, for the list's connections only | On the real catalog, read-ahead is about 1.6 times as fast as a plain read, and a mapping 1.5 (M28). With a mapping, an error of the drive ends the app: SQLite guards its log's index against that, not the pages of the database (read in its source) |
| LD16 | Where is the work on a whole list done? | On a worker, from a snapshot of a list kept in shared chunks. The window only puts the result in | See [L4](#l4-whole-list-work-off-the-windows-thread). It changes how LD5's compare is done, not what it shows |
| LD17 | A row whose photos are the same at another number | It keeps its cells and takes the number | `GridRow.take` makes every cell anew whenever a photo is added above the view. In the app, with real pictures, such a refresh took 58 to 80 ms, and 4 with the rule changed in `take()` itself. When the rows on screen hold other photos than before, it still takes about 70 (M36). Two tests of `tst_gridrow.qml` state the old rule and change with it |
| LD18 | Parts that come faster than the window takes them, or while the scroll bar is held | One queue, taken by one call at a time for 4 ms at most. While the bar is held, the list takes the parts and the view is told of the rows at the release | A queued call for each part held the window for a second (M23). A held bar moved by one pixel went from row 9,518 to row 16,222 or 30,535 as rows came in (M24) |
| LD19 | An edit of a file with several links | The item edited changes at once. The file's other items are found by the worker | Today `positions_of` reads the whole list on the window's thread for each rating: 134 ms at 24 million photos, so about 0.5 s for the full list (calculated, M26) |
| LD20 | What the window says | See [the texts](#the-texts) | |

| ID | Question | Decision | Why |
|---|---|---|---|
| LD21 | When is the last session's photo selected? | When the part that holds it comes, and never once the user has selected, scrolled, pressed a moving key or opened the viewer | LD7 had it at the list's end. The view then jumped there, 5 s after the start in the prototype and 1.5 to 3 minutes for the real library, whatever the user had done. A Reveal can find its photo the same way; only "it is gone" has to wait for the end |
| LD22 | How long does the mark of an incomplete list stay (LD10)? | It belongs to the list shown, and goes when a complete one is put in | In the prototype a "Try again" that failed took the mark away from the same incomplete list |
| LD23 | What if SQLite refuses the snapshot (LD14)? | One small commit when the app opens the catalog for writing, before any list is read | A snapshot needs a commit in the log, and a clean close leaves the log empty. On the real catalog, closed, it was refused. After one small commit it was given (M39). Later merges that empty the log do no harm (M27) |
| LD24 | The read-ahead's block on a hard disk (LD15) | 1 MiB on a hard disk, 64 KiB on a solid drive, by the kind the app already finds for each drive. An unknown kind takes 64 KiB | With eight connections on a hard disk: 2.7 times a plain read at 64 KiB, 6.6 at 256 KiB, 7.1 at 1 MiB. On a solid drive, 256 KiB is slower than 64 (M38) |

LD25 and LD26 were accepted on 2026-12-20 too. Both come from running the list in chunks in the app (M40).

| ID | Question | Decision | Why |
|---|---|---|---|
| LD25 | Where does the view stay when a refresh is put in? | As at a resize: on the selected photo if its row is on screen, else on the photo at the top | Today it goes to the selected photo, however far the user has scrolled from it. The last session's photo is selected at the start, so a refresh during an import takes the view back to it |
| LD26 | What does the window say while another list is read and the old one is still on screen? | In the top bar: "Reading the list to sort it… 12%" for a sorted list, "Loading…" for another | LD20 has the sort's text in the empty grid only. After a change of the sort the old list stays until the new one is read: 6.7 s at 3 million photos, minutes for the full list |

## L1. Show name order as it is read

### Why it works

Rows are filled from the start of the list. `greedy` (`crates/client/src/layout.rs`) closes a row using only the photos before it,
so a closed row never changes when more photos come. Only the last, open row can. Name order has its index, so SQLite gives the
first rows without a sort: the first 500 took 13 ms on the real catalog (M17).

It helps name order only. Any other sort needs the whole list before its first row, and waits, with progress.

### Why one state, and not pages

- **One state is exact.** The total, the hidden count and the rows belong together.
- **Separate reads are not.** A photo can move between two pages without changing any count, so each page would need checks on what it
  follows.
- **Several connections can share a state,** by a snapshot (LD14) or by beginning while no write can be committed. That is how the pool
  of L5 keeps to LD3.
- **If pages are ever read here, the query's form matters (M13).** Comparing the whole place as one row value does not seek, so each
  page skips all before it: about 3.5 to 4 hours for the largest folder of 9,159,781 photos, against 2 to 3 minutes for two
  `UNION ALL` arms, which do seek (calculated).
- **The cost:** SQLite's log cannot be trimmed while the read is open. With 200 MB written meanwhile it reached 196 MiB, against 1 MiB
  (M20). That is so today, for about 17 minutes. With L5 and L6 it is 2 to 3. Beside an import it reached 1,114 MiB, against 519 without
  a reader (M32).

### What exists

| Part | What it does |
|---|---|
| `Catalog::listed_grid_parts` | Reads the list in one transaction, in pieces of the sizes in `GridSplit`, and hands over a part after each. The totals come with the part after the first. A sorted list is one part |
| `Session::grid_parts` | Delivers each part (`GridStep::Part`), then `GridStep::Done`. A newer grid request cuts it short. The list, the tree with the counts, and the quick reads have a thread each (LD13) |
| `pg_client`: `chunks`, `shown`, `stream`, `refresh`, `grid` | The list in chunks and its rows, the parts that wait in order, a refresh made beside the list shown, and the plans of every change |
| The controller | `ListGrew`, the last photo and a Reveal looked for in each part, and what waits: a refresh, End, the viewer's step |
| The model (`gallery/`: `listing`, `parts`, `refresh`, `rows`, `workers`) | One queue for the parts (LD18), three workers (L4), and each change told to Qt around its commit |
| The page and the top bar | The view's place (LD21, LD25), and the texts (LD20, LD26) |

### What has to change

What today's code does when a list comes in parts. The tests named are those of the scratch crates (M13).

| Where | Today | Needed |
|---|---|---|
| The total (`listed_grid_parts`) | Read before the first row, so the first part waits for it: up to 7.4 s | The first part goes out first. The total and the hidden count follow, from the same state |
| Part size under a filter | A part goes out only when it is full, so with a rare filter the first match waits | A part also goes out after 100 ms. Built by reading the list in pieces of 5,000 links, as L5 does, each bounded by the next one's first link: a part goes out after each, also an empty one, and the links read are known (6.4). The prototype had a function in the query's condition, which would need `unsafe` code in the catalog's crate. First match shown after 100 ms, not 1,512 (M17) |
| The layout (`swap_entries`, `plan`) | Each show works through the whole list: 8.5 hours in all for the full library (calculated, M11) | An append that lays out the new photos and the open row only: 0.1 ms a part, whatever is loaded (M18) |
| The list's memory | It would grow by doubling: a pause of up to 70 ms and 595 MiB at 3 million photos (M18) | The list and its rows are kept in chunks (LD16), so nothing is moved: 0.22 ms at most for a part at 3 million photos, 3.7 at 24 million, and no total is needed first (M26). Without LD16, room is made once the total is known |
| How parts reach the window | Each would be a queued call of its own | LD18 |
| Work done once a list (`turned_entries`, `settle_turns`, selection, anchor, placement) | Done at each show, and much of it scans the whole list | Done once, when a list replaces another. An append leaves selection and view alone |
| `aboutToLoad`, `settling` (`GalleryPage.qml`, `GridRow.qml`) | From `aboutToLoad` to `gridLoaded` the rows keep their old cells and drop clicks | Released at the first part. Not set by an append |
| The viewer (`Grid::arrive`) | One slot for a waiting list, so only the last part survives (`held_slot_keeps_only_the_last_part`) | LD6. A stream that replaces the list while the viewer is open waits with all its parts |
| `ListShown`, `ListPositioned` (`gridLoaded`) | Sent at each show. The start ends after the first part (`the_start_gate_opens_after_the_first_part_when_each_part_is_positioned`), the last file is selected at each part (`the_last_file_is_restored_at_each_part_not_once`), and a Reveal is used up by the first | LD7 |
| Edits (`edited_in`) | The first part takes all noted edits, so later parts show old values (`edits_to_files_in_later_parts_are_consumed_by_the_first_part`) | LD9. Files not shown yet are noted too |
| A part waiting for its edited files (`reloading`) | One slot: a second part with edits overwrites the first (`a_second_part_with_edits_overwrites_the_waiting_part`), and one without overtakes it (`a_part_with_no_edits_is_shown_before_an_earlier_part_still_waiting`) | Parts wait in a queue and are shown in order |
| `loading` | False once a list is shown. Edits are then not noted (`an_edit_made_when_loading_is_false_is_not_read_again`), and an empty list reads as "no images" | True until the end |
| The hidden count (`take_hidden`) | Taken once. A second part would set it to 0 and fail the `debug_assert` in `show_list` | Kept for the whole stream, with the rejects that edits take out of later parts |
| Border and turn records (`bordered`, `pending`) | Built anew at each show | Extended by an append |
| Cut and crop | Work on the bordered photos of the list held | Off until the end. 6.0 is needed too: the cut collects its files again at the confirmation, and by then the list may have grown |
| The viewer's entries | Only the test hook checks the index against `count`. `Command::ShowViewer` and the cell's double click do not | `count` is the number loaded, and every entry keeps to it |
| The viewer's neighbours (`keys_around`) | Read when the viewer's item or the revision changes, so at the loaded edge they end there | Read again when a part comes after a viewer's item that is within four of the loaded edge |
| The first layout at the start | The grid's width settles after the list is asked for, while the list is empty | The first part is laid out at the first width and again at the settled one: the rows on screen are made twice, 57 to 114 ms, once (M35). The first part waits for the settled width, or is laid out again without the pause of `Timer::Layout` |
| The viewer's next step, and End | Both stop at the last photo loaded (`viewer_step`, `GridKey::Last`) | LD8. The wait ends when the viewer closes or the user goes elsewhere |
| A failure (`apply_failed`) | The list is cleared, and `listingFailed` shows only when `count` is 0 | LD10 |
| Scroll bar and its label (`GalleryGrid.qml`) | Both span the rows loaded; the label says "of `count`". A held bar jumps when it is moved, because its place is taken of a list that has grown (M24) | The bar spans the rows loaded, and its handle shrinks as they come. While it is held, no rows are added to the view (LD18). The label follows LD4 |
| Other reads (`reader.rs`) | One thread for all. A tree asked for just after a stream of 3 million photos came in 5.76 s, 0.13 s after the stream's end | LD13 |
| A refresh during a stream (`enqueue`) | Cancels it | LD12 |

Two things already work: the tree is asked for before the list, at the start and after a scan; and edited files are read again on the
point lane, which a stream does not hold up. An edit reaches the list only after its write is committed, so a file read again always
has it.

### Steps

All six are built (2026-12-20), not committed.

1. **The catalog's read** (`pieces.rs`, `listed_grid_parts`). Test: `a_list_read_in_parts_is_the_whole_list`.
2. **The reader:** `Session::grid_parts`, and the three threads of LD13 (`Lane`).
3. **The client's list** (`crates/client/src`). The list in chunks (LD16), the append, the parts that wait in order, the noted edits, and the
   hidden count kept for the whole stream. The random test of every change against a whole layout (`tests/grid_laws.rs`,
   `whatever_comes_between_the_view_shows_the_list`) found a fault that the prototype has too: a photo turned near the end of a layout on its
   way took away the mark that a whole layout was still wanted, so some rows stayed as they were. Now each photo has its own mark.
4. **The controller.** `ListGrew`; the refresh that waits; the viewer's step and End that wait. The viewer's step is an event now, so the one
   that waits is noted. Tests: `tests/controller/parts.rs`, 13 traces.
5. **The model and the page.** `open_listing` asks for parts, which come through one queue (LD18). They are kept back in it while the scroll
   bar is held, which is simpler than rows the view is not told of. `settling` ends at the first part, and cut and crop are off until the end.
   Four things came up while it was built:
   - **The first part waits for the grid's width** in the same queue. The page's own wait for it (`loadPending`) is gone.
   - **A list waits a little longer than the viewer is open.** At the close the window still has to select the photo the viewer was on, by its
     number in the list shown. So a list that replaces it waits for that select too.
   - **A count of pressed turns is dropped only when the read that has them is on screen.** It was dropped when the read came in. A turn pressed
     between the two began again from the older photo on screen, and the next read could count it twice or not at all.
   - **A row whose photos are still at the top is not placed again** after a refresh. The view would jump to the start of the row.
6. **What the window says.** The progress of LD4 and the mark of LD10, with the texts below.

### The texts

Decided (LD20). They stand in the top bar's count, in the words it has already ("97,672,357 files", "1,234 of 97,672,357 files").

| When | Text |
|---|---|
| Nothing read yet | Loading… (as today) |
| Photos shown, the total not read yet | … files · reading |
| The total is known | 97,672,357 files · reading 12% |
| Under a filter | 1,234 matches so far · reading 12% |
| A sorted list on its way, in the empty grid | Reading the list to sort it… 12% |
| The read failed part of the way | 2,115,500 of 97,672,357 files · the rest couldn't be read, in the colour of a failure, with a button "Try again" |
| The same, under a filter | 1,234 matches · the rest couldn't be read, with the button |
| The label of a dragged scroll bar, while loading | file ≈ 1,234 of 5,000,000 so far |

The percentage is the rows examined of the total, rounded down, so it says 100% only at the end. Under a filter it says "so far" and not
"of up to 97,672,357", which reads as if that many could match. The number of files is the total less the rejects that the list hides, so it
is the number the count ends at. The button stays in a narrow bar, after the count itself has gone.

### Tests

- The first part is delivered before the total is read.
- With a rare filter, a match is shown within 100 ms or so, and the rows examined are counted.
- The rows after the last append equal those of the whole list laid out at once, for part ends inside a row and between rows.
- The work of an append does not grow with the photos already shown.
- The start ends once, after the last part. A Reveal and the last file are found, also in the last part. After a scroll, a selection, a moving
  key or the viewer's opening, the last file is not selected any more (LD21).
- A rating, a turn and a reject made during a stream show in the parts that come after it, and parts show in order.
- A part arriving under the viewer leaves the viewer's photo as it is, and none is lost. The viewer goes on from the last loaded
  photo when the next part comes.
- A refresh during a stream does not cancel it, and several make one. A change of folder cancels, and takes a waiting refresh with it.
- Details are read while a list streams and the filter counts are made.
- A stream that fails leaves its parts, marked as incomplete.
- Two thousand parts waiting at once do not hold the window for more than a few milliseconds at a time.
- A scroll bar held while parts come, and then moved, goes where it would have gone without them.

## L5. Eight connections

The largest gain in this plan: the read is the wait, and eight connections read five times as fast from the drive.

| Connections | Cold rows a second, real catalog (M14) | Full list |
|---|---|---|
| 1 | about 100,000 | 16 min (calculated) |
| 4 | about 330,000 | 5 min (calculated) |
| 8 | about 530,000 | 197 s (measured, M29) |
| 8, with L6's read-ahead | about 1,000,000 (M28) | 102 s (measured, M29) |
| 12 | about 620,000 | 2.6 min (calculated) |

What the pool needs:

- **One state.** The first connection begins and takes a snapshot, and the others open it (LD14). The first keeps its read open until the
  end, so the snapshot stays good, also for a connection that joins late. Without anything, 1,981 of 2,000 starts saw more than one state
  while another connection wrote (M14). Holding the write gate while they begin also works, but the gate may first have to be waited for.
- **The commit of LD23** is made by the keeper, the connection that opens first and closes last (`pg_library::open_catalog`). One is enough
  for as long as it is open (M39).
- **Pieces of one size.** The list is cut into pieces of about 5,000 photos, also inside a large folder, by reading its name index
  ahead of the pool. Cut at folders only, up to 2.4 of 3 million rows waited out of their turn.
- **A limit on how far it reads ahead:** four pieces a connection. Then at most 235,000 rows waited, and the read was as fast.
- **Order.** Pieces are handed on in the list's order, as L1's parts. The first came after 7 to 29 ms.
- **The cache** of 256 MiB is shared out among the connections, as in the probe, so eight use no more than one does today.
- **Cancelling** stops all eight, within 26 ms (M31). The list's thread (LD13) is the pool's.
- **A failure** keeps its place: the pieces before it are handed on, then the error, and the rest stops. On a damaged copy the pool gave
  the same parts as the one reader does today, every time (M31).

**A sorted list.**

1. Each connection reads its pieces with the sort's key. Put in order, the photos go into chunks, and beside them goes a list of keys and
   numbers, 16 bytes a photo. A key is a whole number that sorts as the list does, with none last. The extension, the one text key, takes
   its rank among the extensions.
2. The keys are sorted by eight threads, with ties in name order.
3. The first 5,000 photos are shown at once, by L1's append. Nothing of a sorted list goes to the window as one part (M40).
4. The photos are moved to their places in the memory they are in, and the rest is put in as L4 does it.

At 3 million photos, cold, the first rows come after 3.4 to 3.6 s, and the whole list 0.4 s later, against 19.5 s today (M30). For the full
list, that is the read, then about 3 s for the sort and 15 s for the moves, at 96 bytes a photo (calculated from M26; 112 today, read). So
9.4 GB at the most for a list of 7.8.

**Beside an import** (M32). The list is read somewhat slower, with no wait of more than 0.2 s between parts. The import took about twice as
long while lists were read without a pause, which cost it about 1 s for each list. With one connection it was about 3 s for each list.

**As built** (in the working tree, not committed). The sorted list is not yet as above: its keys are read through the pool, and sorted on
the list's thread as before (L4's rest).

- **`pg_catalog::ListPool`** (`browse/read/pool.rs`) has ten connections: the cutter, the totals' and the eight readers. They open at the
  first list and stay open; each list gives their pages back. The list's thread (`pg_app::reader`, LD13) holds the pool, and every list
  and refresh in parts goes through it (`Session::grid_parts`). A list asked of another thread is read on that thread's connection.
- **The cutter** begins, reads the first row of the name index, and takes the state (`pg_sqlite::Snapshot`). It keeps its read open until
  the end, and cuts on the list's own thread: between two cuts it hands on what is read, so the first part does not wait for the cutting.
  At most 32 pieces are out (four a reader).
- **The totals** are read beside the list, at the same state, and go with the first part after the first that finds them read; else with
  a part of their own after the last.
- **The commit of LD23** was there already: every start of the app advances the run (`lifecycle::begin_run`), a commit made by the keeper,
  which stays open. Without it the pool reads the list on the cutter alone, as L1 does, and says so in the log
  (`catalog.list_pool.no_snapshot`).
- **Cancelling:** the thread's cancel stops every connection's statements, and the hand-off itself, which looks at it before each part.
  The readers that are still reading are interrupted when the list ends early (a cancel, a failure, or the window asking no more).
- **A reader that cannot begin at the state** answers the first piece it takes with why. The pieces are taken in order, so the list fails
  at the first one that has no reader.
- **Tests** (`browse::read::tests`): through the pool, all 720 lists of the one-connection test are the same parts, on both sizes of
  read-ahead; files written by the keeper while a list is read are not in it, and are in the next; a failure at piece 0, 1, 3 and the last
  hands on what is before it and nothing after; a cancel stops a list by name and a sorted one after their first part, and the next list is
  whole; a log with no commit is read on one connection, and the next list after a commit through the pool. `pg_app::reader`: the parts on
  the list's thread through the pool and on another thread on its connection.

## L4. Whole-list work off the window's thread

The window's thread now walks the whole list several times for each list shown: 3.0 to 7.2 s for the full list, in the six runs since
`2d3e1a0e` (M33). Qt is not the cause: its own share is the same at 440,000 rows and at 24 million (M24). A resize walks the list too, and
so does each rating (LD19).

**The design (LD16).** A prototype, tested against today's `Grid` on random lists (M26).

- **The list is kept in chunks of about 5,000 photos,** each behind a shared pointer, and so are its rows. A copy of the list is then a
  copy of the pointers, 0.2 to 0.3 ms at 24 million photos. An edit changes its own chunk, and copies it first if a copy of the list is in
  use.
- **A refresh** is made by a worker from such a copy: the new list, its rows, the border counts, what changed, and where the selection
  goes. The window puts it in by exchanging a few pointers. The old list is let go on the worker too, which takes up to 0.4 s.
- **What did not change is held once.** The worker recognises the chunks of the list shown among the photos read, and uses them again. So a
  refresh that changes nothing holds no second list: 81 MiB more at 24 million photos, and not 1,912. A change in every chunk still holds
  two.
- **An edit made meanwhile** is shown at once and noted. When the result comes, the window sees that it is older than the edit and hands it
  back with the files to read again. The worker puts those in, and the window tries again. If that has happened three times, the list is put
  in as it is, so it ends, and the files it is behind in are read again right after and shown. Each layout put in has a number, and a
  result compared with an older one is compared again (M34).
- **A resize** lays the list out on the worker. The rows shown stay until the new ones come: 33 to 43 ms at 3 million photos, 0.24 s at 24
  million, about 1 s for the full list (calculated). Photos that came in meanwhile are laid out after the last row. A list of up to
  100,000 photos, about a millisecond's work, is laid out at once, as today.
- **One layout is made at a time, and each is put in,** also when a newer size is wanted by then; the newest is made next. If only the
  newest were put in, a size slider on the move or a held turn key would show nothing until it stops.
- **The page places the view when the rows are put in,** and not right after it asks for them (`relayout` in `GalleryPage.qml`).
- **A turned photo** is laid out near it, at once: from its row until a row begins where one began before. No photo changes its number, so
  the rows after that stay as they are. In a list of photos all of one shape that may never happen, so it stops after 1,000 rows, and a whole
  layout follows.
- **An edit's other items (LD19).** The edits of each file are kept in order until its items are known, and one search serves all files that
  wait. An item always takes the edits it lacks in order, so an older one never replaces a newer. Turns are read again after the search.
  The items of the last eight files looked for are remembered, so a burst of edits of one file searches once.
- **A turn pressed and not written yet** is counted in what a refresh read, as `settle_turns` does today, for the files pressed only.
- **What the view is told.** A row is the same when it holds the same photos, also at another number. After one photo more or less, the
  layout falls into step again within 2 rows (middle) and 16 (most). Only those rows are sent again; the rows after them are told their
  new number (LD17), and the photos on screen do not move.

What is left on the window's thread is a few milliseconds, and no part of it grows with the list but the copy of the pointers: about 1 ms
for the full list (calculated).

**Three threads, and not one.** Layouts, searches, and refreshes with the lists let go each have their own. A resize must not wait for a
read, nor for a refresh of the full list, about 7 s of work (calculated from M26), nor for the searches of a burst of edits (M40).

## L6. Read-ahead, or memory mapping

- **The cold read is many small reads** of single pages, mostly in `files` and `analysis`. Their neighbours are wanted soon after.
- **With a mapping,** Windows brings in more around each page: the real catalog was read 1.5 times as fast with eight connections, and the
  synthetic one 1.9 times (M28).
- **Read-ahead does the same without a mapping** (LD15). Before SQLite reads a page, the block of 64 KiB around it is read, unless it was
  one of the last 64. SQLite then finds the next pages in Windows' cache. What the block holds is not used, so no old page can be taken
  for a new one, and an error of the drive stays an error of that read.
- **Where:** a layer over SQLite's own file layer, in `pg_sqlite`, asked for by the list's connections only. `BOUNDED_MEMORY_PLAN` D31 has a
  layer of the same kind for recording, so the two should be one.
- **What it costs:** when everything is in memory already, eight connections read 1.2 to 1.8 million rows a second with it, against 1.8 to
  2.1 million without (M28). And it reads the whole file for the full list: 45 GB and not 27 (M29).

**As built** (in the working tree, not committed). `pg_sqlite::read_ahead` registers the layer once for each size, 64 KiB and 1 MiB (LD24),
as a copy of SQLite's default layer whose open swaps the main database's read. A read of 512 bytes or more first reads its block, unless the
thread read that block among its last 64. The list's pool opens its cutter and its readers through it, by the kind of the catalog's drive
(`pg_platform::drive`, asked once on the list's thread); a drive whose kind is unknown reads 64 KiB. D31's recording layer is not built: it
is to be added to this one. The snapshot calls are `pg_sqlite::Snapshot`, with SQLite built with them in the project's fork of rusqlite
(`14ae822`). Tests: a database read through either size gives what it gives without the layer, and reads fewer blocks than pages; a
reader opens the state another began at, and a log with no commit has none to give.

## L3. A smaller kept row

- A row (`Entry`) is 80 bytes, so the full list is 7.8 GB. The paged plan records 8.4 GB, and the difference is not explained.
- The smallest row that the code for layout, edits and turns can work with is 40 bytes, 3.9 GB. The other values would be read when
  needed. For 200 cells in view, ratings, fix marks and volumes took 0.15 ms, 0.42 at most (M16).
- It also makes a sort cheaper, since a sorted list is held as pairs of a value and a whole row while it is sorted.
- **The design, if it is built** (reasoned, with no prototype). It follows from L4's chunks. A chunk always holds the small rows: the link,
  the file, the size and orientation, the turns and their counter, the verdict and the borders' state, which are what layout, turns and the
  border count go through the whole list for. The rest (times, rating, fix mark, volume, length, type, cuts) is a second half of the
  chunk. It is read for the chunks around the view and the selection, and let go when the view has gone on. A cell whose half is not
  there yet shows its frame, as a row does that waits for its pictures.
- **Cost:** a second form of a photo, the code that fetches the rest, and edits that must reach both halves.

## L2. Read less for each row (dropped)

Each row is read through eight joins: file, analysis, rating, pending rotation (`file_writes`), border mark, verdict, fix mark, and the
folder for its volume. The idea was to read some of them only for the cells in view.

- **The gain is small.** Without ratings, fix marks and the volume, a row costs about 0.2 µs less. Cold, a row takes about 10 µs, so that
  is 2%. Leaving out border marks and verdicts too gave no more on the real catalog (M16).
- **The verdicts cannot leave:** the default filter hides rejects, so it reads them for every row.
- **The border marks and verdicts** also give `Grid::bordered()`, the count on "Save cropped copies", which is for the whole list.

The marks' tables are empty in the user's catalog, apart from 145,200 ratings. If they ever hold much, the joins will cost more and this can
be measured again.

## L7. An index per sort, for the whole library (dropped)

- **The whole list is read in the index's order,** which jumps about in every other table: 62 to 66 s against 6.2 s for today's read
  and sort, warm, at 3 million photos (M15).
- Two of the 14 sorts cannot have an index on one table: the date taken reads two tables, and the borders read their marks.
- Making one holds the one writer, for about two minutes or more on the real catalog (calculated), and there would be 12.
- The sort it would save is about 3% of the read (M8).

The probe's dates and sizes are random, which is the worst case for the index. Real dates follow the folders more closely and would do
better. The gain would still be no more than the sort's 3%.

## Order of work

1. **6.0, the cut dialog.** Built 2026-12-20, committed (`cdb72099`): the cut takes the files counted when the dialog opened
   (`ask_cut_borders`).
2. **LD17, the renumbered row.** Built 2026-12-20, committed (`cdb72099`, `GridRow.take`).
3. **L1,** in its six steps, with the list in chunks from step 3 on. Built 2026-12-20, committed (`cdb72099`). L4's refreshes, resizes
   and edits (LD19) came with it, since the list in chunks is made for them.
4. **L5 with L6.** The pool takes the place of the one read behind L1's parts, with the snapshot and the read-ahead. Both are in `pg_sqlite`.
   Built 2026-12-20, not committed (M44).
5. **L4,** what is left of it: sorted lists.
6. **L3,** only if the paged grid is still far off.

## Where the time goes

| | Figure | Source |
|---|---|---|
| Full list, 97,672,357 photos | 17.9 min, 8.4 GB | `PAGED_GRID_PLAN`, goal |
| The list's read during a start | 20.7 min | `STARTUP_PLAN`, "Measured for this section" |
| The lists read in full, 11 to 19 December | 7.8 to 22.3 min | The app's logs (`reader.slow`) |
| The total, for all folders, before the first row | 7.4 s cold, 0.6 s warm | M17 |
| The window's freeze when the list lands | 3.0 to 7.2 s since `2d3e1a0e` | M33. `STARTUP_PLAN`, "After the window", has 1.7 to 6.5 s |

The read explains the wait: one connection reads about 100,000 rows a second from the drive, or 10 µs a row (M8, M14). The full list then
takes about 16 to 17 minutes. Sorting adds about 30 s (calculated from M8).

## Measurements

Release builds on Windows, 12 logical cores, 64 GB of memory. **Synthetic catalog:** 3,015,000 links in 17,647 folders, made by
`first_import_probe`, with random sizes, dates and types from `list_read_probe full-made-up`. It lies in
`D:\PhotoGallery\synthetic\grid-load-scratch`. **Real catalog:** 44.36 GB, only ever read. Outputs of M1 to M12 are in
`D:\PhotoGallery\synthetic\`. M13 to M32 and M34 to M41 come from scratch crates, tests and
a scratch copy of the app that are not in the repository; their figures are kept here only. M43 and M44 are the app as built in the
repository.

**Cold and warm.** M2 to M12 did not control the cache. The old probe's "purge" opens the file with `FILE_FLAG_NO_BUFFERING`, which does
not drop what Windows already holds. From M14 on, the bytes read from the drive were counted (`IOCTL_DISK_PERFORMANCE`), and a cold
synthetic run read a copy written past the cache (`COPY_FILE_NO_BUFFERING`). A virtual machine held 33 GB of memory during M14 to M20.

**M1. The probe's setting.** `MMAP_MIB` sets `PRAGMA mmap_size` on each connection of `list_read_probe` (`0e3f0637`).

**M2. The first 500 rows in name order, at 20 places, synthetic** (`grid-load-probes.txt`).

| | Least | Middle | Most |
|---|---|---|---|
| First read | 1.6 ms | 3.8 ms | 35.5 ms |
| Second read | 2.2 ms | 4.2 ms | 24.3 ms |

**M3. The cost of a row, synthetic, 3 places of 1,000,000 rows** (`grid-load-probes.txt`).

| Variant | µs a row |
|---|---|
| The whole statement | 2.56 |
| The probe's "from Windows' file cache" variant | 3.11 |
| Its columns not read | 1.51 |
| Without ratings, `file_writes`, border marks, verdicts and fix marks | 1.74 |
| The name index alone | 0.22 |

**M4. Connections, synthetic, 1,000,000 rows each, two rounds** (`grid-load-probes.txt`).

| Connections | Rows a second | Cores used |
|---|---|---|
| 1 | 332,000 to 482,000 | 0.9 |
| 2 | 476,000 to 490,000 | 1.2 |
| 4 | 1,106,000 to 1,530,000 | 3.2 to 3.3 |
| 8 | 1,233,000 to 1,499,000 | 4.5 to 5.2 |
| 12 | 1,463,000 to 1,516,000 | 5.1 to 5.4 |

**M5. Memory mapping, synthetic, one pair of runs.** Meant to be cold, but warm, so it says nothing about a cold drive. The cached read
took 2.16 µs a row without mapping and 1.80 with 1 GiB. The whole catalog fits in that mapping, which the real one does not.

**M6. The freeze, the app in a window on the synthetic catalog, three runs, in ms.** The spans were added for the run and have been
removed from the source.

| Run | Settle | Swap | Plan | `loaded` | The whole handler |
|---|---|---|---|---|---|
| 1 | 18 | 41 | 41 | 69 | 171 |
| 2 | 15 | 33 | 40 | 67 | 155 |
| 3 | 19 | 30 | 46 | 122 | 219 |

The app's own records give 170, 155 and 218 ms for the same handlers. The span around Qt's insert read 0.0 ms, which is not believed,
so the insert's share is not known. The list's read before it took 5.4 to 6.0 s on the reader's thread, and 10.7 s in the first session.

**M7. Connections, real catalog, read-only, 100,000 rows a place, the app closed** (`real-threads-small-2rounds.txt`).
**M9. The same again** (`real-threads-rerun-2rounds.txt`). In rows a second, to the end of the last connection:

| Connections | M7, round 0 | M7, round 1 | M9, round 0 | M9, round 1 |
|---|---|---|---|---|
| 1 | 419,061 | 523,604 | 89,750 | 69,056 |
| 2 | 936,593 | 943,822 | 186,941 | 183,768 |
| 4 | 1,450,199 | 986,428 | 318,120 | 238,028 |
| 8 | 2,003,089 | 487,735 | 456,914 | 431,168 |
| 12 | 1,978,506 | 609,462 | 509,792 | 453,208 |

M9's rates are close to the cold ones of M14, so it was probably cold, and M7 mostly warm. Neither counted the drive's bytes. The
machine was also loaded during M9.

**M8. The cost of a sort** (`list_sort_probe`, the app's own statement and sort, one run for each key).

| Key | Synthetic, 3,015,000 rows | Real, the largest folder, 9,159,781 rows |
|---|---|---|
| Name, first | 25,886 ms | 90,241 ms, 9.85 µs a row |
| Modified | 6,454 ms | 99,304 ms, 10.84 µs a row |
| Size | 6,341 ms | 98,863 ms, 10.79 µs a row |
| Name, again | 5,670 ms | 96,334 ms, 10.52 µs a row |

Against the second read by name, a sort adds 2.5 to 3.0 s in the real folder, about 3%. Outputs: `sort-probe-all.txt`,
`sort-probe-largest-real.txt`.

**M10. The memory of a list, synthetic** (`sort-probe-all-memory.txt`). The kept list is 230.0 MiB, exactly 80 bytes a row. The
process's peak rose from 7.2 to 519.8 MiB with the first read by name (the list, and a cache of 256 MiB), then to 772.7 MiB with the
sort by date.

**M11. The client's work for one show, as today** (3,000,000 photos, 750,000 rows; `grid-part-cost.txt`). `swap_entries` took 24.0 to
29.2 ms and `plan` 54.6 to 86.2 ms. With parts of 5,000, the full library has about 19,500 shows. If each works through all that is
loaded, that is 8.5 hours (calculated from the mean; 7.3 to 10.2 from the single rounds).

**M12. The total and the list.** Without a filter other than the hiding of rejects, the list has exactly `total − R` photos. A fixture
gave a total of 4, R of 2 and a list of 2. With a filter for unrated photos it gave 4, 0 and 2, so a filter makes the total an upper
bound. The rule also held through 150 random writes in five scopes, under both path rules. Those checks were temporary. The permanent
test (`the_stored_counts_are_the_links_after_every_write`) covers the total and R, not the list's length.

**M13. What today's code does with parts** (scratch crates).

| Crate | What it shows |
|---|---|
| `grid_gaps` (9 tests) | What `Grid` does with a list in parts. Named under [What has to change](#what-has-to-change) |
| `ctl_gaps` (6 tests) | What the controller does when each part is reported as a list |
| `reader_probe` (`stream_vs_tree`, one run) | The app's reader on 3 million photos in 604 parts. List first: first part 33 ms, done 5.63 s, tree 5.76 s after the start. Tree first: tree 112 ms, first part 148 ms, done 5.80 s |
| `k_probe.py` (one warm run) | Pages on 200,000 made-up links, with stand-ins for the keys. Row value: 8 ms for the first page, 24 ms in the middle. Two arms: 8 ms in the middle |
| `snap_probe` | Linking `sqlite3_snapshot_get` against the bundled SQLite fails (`LNK2019`). With `SQLITE_ENABLE_SNAPSHOT` it links (M27) |

**M14. Connections, cold (LD2).** Real catalog, 100,000 rows at new random places, four rounds, 0.23 to 0.32 KiB a row from the drive:

| Connections | Rows a second |
|---|---|
| 1 | 95,711 to 108,109 |
| 4 | 273,214 to 362,242 |
| 8 | 506,173 to 559,785 |
| 12 | 574,979 to 666,106 |

The whole synthetic list, put back in order, cut inside folders, four pieces ahead for each connection. A cold run read about 535 MiB:

| Connections | Cold, rows a second | Warm, rows a second | Most rows out of turn |
|---|---|---|---|
| 1 | 177,000 to 179,000 | 568,000 to 595,000 | 14,594 |
| 2 | 356,000 | 1,015,000 | 26,102 |
| 4 | 663,000 to 674,000 | 1,697,000 to 1,713,000 | 80,000 |
| 8 | 1,075,000 to 1,079,000 | 1,644,000 to 1,985,000 | 135,000 |
| 12 | 1,358,000 | 2,223,000 | 235,000 |

Cut at folders only and with no limit, the rates were alike or lower, and up to 2,360,439 rows waited out of turn.

Eight readers that began one after another while another connection wrote without pause: 1,981 of 2,000 starts saw more than one state. With the
writes held back (`BEGIN IMMEDIATE`, the writer standing aside as the app's gate makes it), none of 2,000 did, and beginning took 0.22 ms
(middle), 1.2 at most.

**M15. An index for each sort (LD1), synthetic, warm.** Made in 0.8 to 2.6 s each, 26 to 37 MiB; those on the empty ratings and verdicts in
no time. Not possible on one table: the date taken, the borders.

| | First 500 rows | The whole list |
|---|---|---|
| Through the index by date or size | 22 to 27 ms; 122 ms once | 62.1 to 66.1 s |
| Today's read and sort, by date or size | — | 6.1 to 6.3 s |
| Today's read by name | — | 4.8 to 5.0 s |

On the real catalog, reading 2,000,000 files for such an index took 2.2 to 2.8 s, so 110 to 134 s for all of them, before the index is
sorted and written (calculated).

**M16. Joins and cells (LD11).** Microseconds a row, warm; least and middle of the rounds. Single joins were within the noise.

| | Synthetic, 4 places of 250,000, 5 rounds | Real, 3 places of 100,000, 4 rounds |
|---|---|---|
| The whole statement | 1.64, 1.84 | 1.63, 1.79 |
| Without ratings, fix marks, volume | 1.48, 1.60 | 1.37, 1.56 |
| And without border marks, verdicts | 1.43, 1.52 | 1.44, 2.04 |

Ratings, fix marks and volumes for the cells in view, real catalog, 40 places: 60 cells in 0.07 ms (middle), 0.27 at most; 200 cells in
0.15, 0.42 at most.

**M17. The first rows, the total, the last page, progress (LD4, LD8).**

| | Figure |
|---|---|
| Real, rows first | First 500 rows at 12.7 ms, the total at 7,416 ms, 196 MiB from the drive. Again, warm: 1.0 and 547 ms |
| Real, total first, warm | First 500 rows at 569 to 618 ms |
| Real, the last 500 rows, from the end | 8.2 ms, then 2.6 |
| Synthetic, the whole list without and with a count of the rows examined | 5.31 to 5.73 s, and 5.19 to 5.56 s. The first run, 12.9 s, is left out |
| Synthetic, a filter that keeps one file in 40,000 | First match shown at 1,512 ms when parts go out full, at 100 ms when they also go out by the clock |

**M18. The list's prototype (LD5, LD6, LD9, L4)** (`client_proto`, 3,000,000 photos for the timings).

- 3,000 random lists appended in random parts gave the same rows, border counts and waiting turns as the whole list, and no photo
  changed its number.
- 4,000 random streams with 33,192 edits ended with no stale value, in order, and with every reject taken out counted. 29,726 files were
  read again. Reading every part that came after an edit would have been 570,583 entries.
- An append of 5,000: 0.10 to 0.12 ms (middle), the same at the start and the end. With room made for the list, 3.0 ms at most, 69 to 82 ms in
  all, 255 MiB at the peak. Without: 65 to 70 ms at most, 195 to 219 in all, 595 MiB.
- A part checked against 10,000 noted edits: 0.05 ms.
- A whole list put in by pieces of 5,000: 4.5 ms at most at once, 176 in all. At once, as today: 128 ms.
- A refresh compared with the list shown: swap 23 to 33 ms, plan 30 to 77, selection 13 to 20.

**M19. Other reads while a list streams (LD13)** (synthetic, details asked for every 50 ms, three rounds and an earlier run of three).

| Details on | They took | The list |
|---|---|---|
| The stream's thread | The whole stream, 5.1 to 5.8 s | 5.0 to 5.7 s |
| A thread of their own | 0.23 to 0.46 ms (middle), 10 at most | 4.8 to 5.7 s; 8.4 once |
| One other thread, with the tree and the filter counts | 7.4 to 13.8 s | 5.3 to 9.7 s |
| Three threads | 0.25 ms (middle), 1.4 at most | 5.1 to 5.5 s |

The list alone took 5.0 to 5.4 s, and 17.8 s in the first run on a new copy. Between two parts, on the stream's own connection, the tree and
the counts can be read, and the details fail: "cannot start a transaction within a transaction".

**M20. The controller's prototype, refreshes and the log (LD3, LD7, LD8, LD12).**

- Five tests pass: the start ends once; the last file and a Reveal wait for the end; five refreshes make one, after the end; a change of
  the list cancels and takes the waiting refresh with it; the viewer goes on when the next part comes. Of the client's own tests one
  fails, as step 4 says.
- A refresh asked for every 2 s, synthetic: cancelling, no list was completed in 30 s; waiting, five were. Every 8 s, both completed all.
- In the app's logs most runs have one refresh, and none of the long reads that were cut short and looked into (three) was cut by a
  refresh: the app was being closed.
- 200 MB written, with a merge after each: SQLite's log reached 196 MiB with a read open throughout, and 1 MiB without one.

**M21. The view, when rows are added at its end.** The app's `WheelListView` in the built QML test host, offscreen. At the top, in the
middle and at the end, the same row stayed at the same place through 200 parts of 1,250 rows. A scroll of 20 notches ended at the same
place with 20 parts added. At 500,000 rows a part took 3.1 ms, and 3.0 in the test's model alone, so the view's own share is too small to
see. The bar's handle shrank, and moved from the middle to near the top, without the view moving.

**M22. A reset of the model,** in the same test, sends the view to the top. So the first part of a list that replaces another starts there.

**M23. Queued calls (LD18).** 2,000 parts of 0.5 ms each, made ready at once, in a Qt event loop on Windows.

| The parts are taken by | A timer of 16 ms came at most after | Another queued call waited |
|---|---|---|
| A queued call for each | 1,005 ms | 953 ms |
| One call for 4 ms at most, which queues itself again | 20 ms | 3 ms |

All were taken after 1.05 to 1.07 s either way.

**M24. The app's grid with its real rows** (`GalleryGrid` and `GridRow`, offscreen, a made-up model).

- 200 parts of 1,000 rows, with the view at the top, in the middle and at the end: nothing on screen moved, and no row was made again.
- What Qt and the view take, in ms, middle of several, the first of two runs. It does not grow with the list:

| Rows | A part added | Every row sent again | A reset |
|---|---|---|---|
| 440,000 | under 0.01 | 73 | 33 |
| 3,500,000 | under 0.01 | 77 | 36 |
| 14,000,000 | under 0.01 | 72 | 29 |
| 24,000,000 | under 0.01 | 65 | 33 |

- The scroll bar held at row 9,518 while 100,000 rows came, then moved by one pixel: the view went to row 16,222 in one run and 30,535 in
  another. With nothing added, or with the rows kept back until the release, it went to row 9,542, and stayed there at the release.

**M25. A row more above the view (LD17),** 3,500,000 rows, 15 times each, three runs as it is and two with the change.

| `GridRow` | Every value sent | The number alone |
|---|---|---|
| As it is | 64 to 69 ms | 56 to 68 ms |
| Keeps its cells when its files are the same | 0.85 to 0.88 ms | 0.58 ms |

The photos on screen did not move, and no number was stale. Of the repository's grid tests, two in `tst_gridrow.qml` fail with the change
(`test_a_span_change_makes_new_cells`, `test_random_operations_keep_every_visible_row_right`). They want new cells for a new number, also
with the same files. With that rule tied to the files, all 25 pass, with 12 random runs and not 3.

**M26. The list in chunks (LD16)** (`client_proto`, `chunked.rs`). Made-up photos, one run at each size.

| | 3,000,000 | 24,000,000 |
|---|---|---|
| A part of 5,000 added: middle, most | 0.06, 0.22 ms | 0.06, 3.7 ms |
| Window: the copy for the worker | 0.01 to 0.02 ms | 0.17 to 0.33 ms |
| Window: a refresh put in | 0.005 ms at most | 0.004 ms at most |
| Worker: a refresh, the chunks used again included | 137 to 222 ms | 1.1 to 1.8 s |
| A refresh that changes nothing holds at most | 10 MiB more, 239 without using chunks again | 81 MiB more, 1,912 without |
| One photo more or less, the same | 11 MiB | 81 MiB |
| A change in a thousand places, the same | 239 MiB | 462 MiB |
| Worker: another width | 33 to 43 ms | 242 ms |
| One file looked for in the whole list, 1 and 8 threads | 16, 9 ms | 134, 66 ms |
| Sorted by 8 threads | 80 ms | 805 ms |
| Moved to their places | 398 ms | 3,566 ms |
| The sort's most memory, the photos included | 96 bytes a photo | 96 bytes a photo |

The tests, all random: 3,000 refreshes give the rows of today's `Grid`, its border count and its selection, and its updates where the list
keeps its length; 3,000 more with edits, resizes and the app's own writes meanwhile end at the catalog's values, and a view told only of the
changes shows the same; 2,000 streams resized on the way; 80 sorts. Two faults put in on purpose were found, one of them only after the test
was made stricter. After 300 refreshes of one photo, the list still had 40 chunks, and at least 97.5% of it was used again each time. One
photo more or less in 36,617 rows: 2 rows sent again (middle), 11 (99th of 100), 16 (most).

**M27. Snapshots (LD14)** (`snap_probe`, built with `SQLITE_ENABLE_SNAPSHOT`; 8 read-only connections, 2,000 starts each, another
connection writing).

| | Mixed starts | To begin: middle, most |
|---|---|---|
| No snapshot | 32 | 0.05, 0.3 ms |
| By snapshot | 0 | 0.12, 16 ms |
| By snapshot, the log merged and emptied every 5 ms or so | 0 | 0.14, 259 ms |

None failed, and no read moved later. It also works while a write transaction is open (0.16 ms), right after the log was emptied, and for a
connection that joins after 500 writes and a merge.

**M28. Mapping and read-ahead (LD15).** Rows a second. Synthetic, the whole list, two rounds; a cold run read about 535 MiB plain, 800
mapped and 815 with the read-ahead:

| | 1, cold | 1, warm | 8, cold | 8, warm |
|---|---|---|---|---|
| Plain | 168,000 to 171,000 | 433,000 to 535,000 | 969,000 to 1,078,000 | 1,768,000 to 2,084,000 |
| Mapped, 1 GiB | 326,000 to 338,000 | 563,000 to 613,000 | 1,939,000 | 2,625,000 to 2,885,000 |
| Read-ahead, 32 KiB | 321,000 to 330,000 | 531,000 to 554,000 | 1,358,000 to 1,573,000 | 1,725,000 to 1,833,000 |
| Read-ahead, 64 KiB | 351,000 to 381,000 | 525,000 to 531,000 | 1,413,000 to 1,592,000 | 1,161,000 to 1,603,000 |
| Read-ahead, 128 KiB | 418,000 to 430,000 | 494,000 to 518,000 | 1,484,000 to 1,542,000 | 1,515,000 to 1,651,000 |

Real catalog, eight connections, 100,000 rows each at new random places, four rounds:

| | Rows a second | Middle of the four |
|---|---|---|
| Plain | 519,000 to 730,000 | 614,000 |
| Read-ahead, 32 KiB | 718,000 to 940,000 | 902,000 |
| Read-ahead, 64 KiB | 739,000 to 1,153,000 | 1,009,000 |
| Read-ahead, 128 KiB | 547,000 to 1,158,000 | 1,021,000 |
| Mapped, 64 GiB | 846,000 to 1,076,000 | 914,000 |

**M29. The whole real list, read-only, eight connections,** one run each, the plain one first.

| | Time | Rows a second | First part | Longest wait for the next | Most rows out of turn | From the drive |
|---|---|---|---|---|---|---|
| Plain | 197.3 s | 495,000 | 22 ms | 163 ms | 193,999 | 27,342 MiB |
| Read-ahead, 64 KiB | 102.3 s | 955,000 | 24 ms | 85 ms | 91,778 | 46,041 MiB |

All 97,672,357 rows came. The file is 45,425 MiB, so the second run took nothing to speak of from the first one's cache.

**M30. A sorted list through the pool,** synthetic, by date, eight connections without the read-ahead, two rounds.

| | Cold | Warm |
|---|---|---|
| Today's read and sort | 19.4 and 19.6 s | 6.7 and 7.0 s |
| The pool: the first 5,000 rows | 3.56 and 3.44 s | 1.64 and 2.25 s |
| The pool: all in place, after that | 0.33 and 0.40 s | 0.34 s |

**M31. A read that fails (LD10).** 16 pages of a synthetic copy overwritten, at three places. The app's stream gave 424, 73 and 247 parts and
then the error, "database disk image is malformed". The pool of eight gave the same parts and the same error, three times at each place, in
1.3 s at most. Cancelled after 40 parts, all its threads had ended 22 to 26 ms later.

**M32. The pool beside an import.** The app's own walk (`first_import_probe add`) puts 1,005,000 names into the synthetic catalog, while the
list is read again and again. Two rounds.

| Beside the walk | The walk | The lists (3.1 to 4.0 million rows) | Log at most |
|---|---|---|---|
| Nothing | 39.4 and 28.3 s | — | 519 MiB |
| One connection | 58.7 and 38.8 s | 6.7 to 12.7 s; the first, cold, 24.2 and 19.0 | 1,114 MiB |
| Eight, with the read-ahead | 67.7 and 57.3 s | 2.0 to 3.1 s | 1,114 and 594 MiB |

With eight connections no list waited more than 177 ms for its next part. With one, the longest wait was 3.0 s. The pool alone took 1.9 s.

**M33. From the app's logs.** The window's handler for a full list of 97,582,067 photos, in the six runs since `2d3e1a0e`: 3,475, 7,177,
4,325, 3,335, 2,996 and 3,225 ms. The longest write transactions (`catalog.tx.hold`): 228, 154 and 122 s, all from hiding a folder
(`service.hide`). The longest wait for the write gate: 5.7 s.

**M34. What the prototypes lacked (LD8, LD16)** (`client_proto`).

- **The viewer's arrow key and End.** An arrow key at the last loaded photo, pressed five times, makes one step when the next part comes. A
  step back, the viewer's end or the list's end stops the wait. End selects the last photo when the list is complete, unless another key, a
  scroll, a click or another folder came first. Two tests more, so seven pass.
- **The last try of an edit that meets a refresh.** 2,000 random refreshes with an edit at every try, some of them turns: after three tries
  the window makes the noted edits itself, and the list, its rows and what the view was told are right. In 515 of them an edit had changed
  a photo's shape, so a new layout was asked for after it.
- **A fault the test found:** a refresh handed back must be compared again with the rows shown by then. A turn or a resize in between puts
  in other rows, and the first comparison then names the wrong ones. Each layout has a number now, and a result made against an older one
  is compared again.

**M35. The list in parts, in the app itself.** A scratch copy of the app at `fa11f02b` with a prototype of L1 (its six steps but the progress and
the texts), LD13, LD17 and the pool, run offscreen by a script of what a user does. 3,015,000 synthetic photos, warm.

| | First photos | The whole list | Longest the list held the window, after the first part |
|---|---|---|---|
| Today, whole | 5.1 to 5.3 s | 5.1 to 5.3 s | 137 to 141 ms, at once |
| Parts, one connection | 34 to 45 ms | 4.9 to 5.5 s | 57 to 66 ms |
| Parts, the pool of eight | 23 to 26 ms | 2.1 to 2.2 s | 77 ms |
| The same, with room made for the list | 24 to 30 ms | 1.96 to 2.04 s | 6 to 8 ms |

- The steps of 57 to 77 ms are the list being moved as it grows, which the chunks of LD16 end. The prototype still had the plain list.
- **As designed:** End waits, and a scroll after it cancels it. Three presses at the viewer's loaded edge make one step, when the next part
  comes. Three refreshes during a list make one, after it. Another list cancels it. The view stays where it is while parts come, also when
  the scroll bar is let go after 2 s with the parts kept back. A file rated during the list was read again for its second link.
- **The last session's photo was selected at the end of the list, and the view went there,** also when the user had scrolled, or had
  selected another photo, meanwhile. With LD21 it was found in the part that holds it, and not looked for after a scroll, a selection, a
  move by the keys or the viewer's opening.
- **A read that fails** (M31's damaged copy): 360,500 photos stayed, marked, with one connection and with eight. "Try again" that failed too
  took the mark away, so LD22.
- **At the start the rows are laid out twice.** The grid's width settles 0.1 to 0.3 s after the first part, and the rows on screen are made
  anew, once, in 57 to 114 ms. Today that happens while the list is still empty.

**M36. A refresh with real pictures (LD17),** the same app on 4,000 real pictures, one more picture above the view, found by a rescan.

| `GridRow` | The photos on screen keep their rows | The rows themselves change |
|---|---|---|
| As it is | 58 to 80 ms | the same |
| The number's change handled apart, as in M25 | 66 to 81 ms | the same |
| The rule in `take()` | 3.6 and 3.9 ms | 68 to 77 ms |

M25 did not see that its change gains nothing in the app: a refresh sets `settling`, during which a row takes nothing, and the take at its
end compared the number again. The rule belongs in `take()`: the cells go only when the files are others. The repository's tests gave
the same result as in M25: two fail, which state the old rule, and all 25 pass with the rule tied to the files.

**M37. The pool, the snapshot and the read-ahead together.** Lists of 3,015,000 synthetic photos through eight connections, while a writer
gives 30 files spread over the list the same new time in each commit, and merges the log every 500. A list of one state has one such time.

| | Lists | Commits beside them | Lists of more than one state |
|---|---|---|---|
| Without the snapshot | 40 | 20,500 | 40 |
| With it | 40 | 28,786 | 0 |

Every list had all its photos. The first two forms of this check are not counted: one read the wrong columns, and in the other the writer
committed about once a list, so the run without the snapshot was clean too.

**M38. The read-ahead on other drives (LD15).** The synthetic catalog, a fresh copy for each run, cold, one run each. The first 1.0 to 1.2
million rows on the SATA drive, 180,000 to 323,000 on the hard disk. In rows a second:

| Read-ahead | SATA solid, 8 | SATA solid, 1 | Hard disk, 8 | Hard disk, 1 |
|---|---|---|---|---|
| None | 593,000 | 99,000 | 3,300 | 3,900 |
| 32 KiB | 890,000 | 196,000 | — | — |
| 64 KiB | 891,000 | 242,000 | 8,800 | 5,800 |
| 128 KiB | 880,000 | 269,000 | — | — |
| 256 KiB | 733,000 | 268,000 | 21,500 | 10,000 |
| 1 MiB | — | — | 23,400 | 15,000 |

On the hard disk the first part came after 0.7 to 3.6 s, and the longest wait for the next was 2 to 16 s.

**M39. A snapshot with an empty log (LD14).** On the real catalog, closed, whose log has 0 bytes, `sqlite3_snapshot_get` was refused with
`SQLITE_ERROR`, and nothing was read. A new copy of the synthetic catalog did the same. After one small commit on that copy (its
`user_version` set to what it was) the snapshot was given, and the list had the same 3,015,000 photos, with the same sum, as a read without
a snapshot. The app's runs in M35 did not meet this, since the app had written something before its first list. SQLite's source has the
reason: it refuses while its header has no checksum, as after opening an empty log, and a merge leaves the checksum in place.

**M40. The list in chunks, with its workers, in the app (LD4, LD16, LD19, LD20).** The prototype of M35 with the chunks, offscreen,
3,015,000 synthetic photos, warm, one to three runs of each. At points through each run the list, its rows, its border count and its waiting
turns were compared with a list made from nothing, and were the same every time.

| The window's work | Today (M6, M35, M41) | In chunks |
|---|---|---|
| Parts, after the first | — | 4.1 to 5.4 ms at most in one call; 33 to 54 in a sorted list, one run each |
| A refresh that changes nothing on screen | 156 to 242 ms | 1.3 to 2.1 ms; the worker took 107 to 158 |
| A refresh that changes or moves the rows on screen | the same | 8 to 51 ms, nearly all of it those rows |
| Another size | 72 to 90 ms | 39 to 93 ms, the rows on screen; the worker took 7 to 38 |
| An edit | the whole list read | 0.4 to 1.8 ms; the file's other items found by the worker in 2 to 20 ms |
| A turned photo | the whole list laid out | 0.1 to 1.6 ms |

- **The size changed ten times at once:** two to four layouts were put in, and the last was of the size wanted.
- **A turned photo is laid out near it:** 2 rows (middle), 58 (99 of 100), 88 (most), in 4,000 random lists.
- **400 ratings of one file in a burst,** with a resize in it: the resize was put in during the burst. When each rating had its own search,
  the searches queued for 4 s, and a resize asked for then would have waited behind them.
- **An older edit could replace a newer one:** a file rated through one item, and then through its other item before the first search was
  back. Found by reasoning. 80,000 random edits end right with the rule that is now in L4.
- **The texts of LD20** were all seen as decided. Cut and crop were off until the end.
- **A list by date** came as one part, and held the window for 95 ms. The sort's result has to go out in parts too.
- **A refresh moves the view to the selected photo,** also when the user has scrolled away from it: from photo 474 to 999,979 with
  today's refresh code (LD25).

**M41. The same in a real window,** two runs, and today's way once.

| | First photos | The whole list | The window was held |
|---|---|---|---|
| Today, whole | 5.24 s | 5.24 s | 156 ms by the list, 202 in all |
| In chunks, the pool of eight | 27 and 28 ms | 2.06 and 2.08 s | 60 and 63 ms by the first part, then 4.8 at most |

While anything loads, the window's loop waits 33 ms for each picture it draws, since the busy ring turns. It is so today too (293 times in
the one run). The first change of the window's width held it for 281 and 332 ms, and for 212 today. The two are not quite alike, since the
End key came before it in the prototype's runs only.

**M42. The list in pieces, as built, on one connection** (`list_sort_probe`), synthetic, 3,015,000 photos, warm, two runs of each. The first
photos by name came after 1.2 and 1.3 ms, and the totals after 22. The whole list took 5.4 and 5.5 s, against 4.9 in one statement, since the
name index is read once more to cut the pieces. By size it took 6.5 and 6.7 s, against 5.7 and 6.0.

**M43. The app as built,** offscreen, synthetic, 3,015,000 photos, `--screenshot` runs one after another, nothing else running. Times
are from the process's start; the whole list is the reader's own time for it.

| | First photos | The whole list |
|---|---|---|
| By name, cold, the first run | 0.46 s | 24.8 s |
| By name, warm, four runs | 0.38 to 0.52 s | 5.9 to 6.3 s |
| By size, warm | 7.1 s, after the whole list | 6.9 s |

- **The texts,** photographed after 1 s: "3,015,000 files · reading 15%" by name; "349,587 matches so far · reading 21%" with only PNGs shown;
  "Reading the list to sort it… 16%" in the top bar and in the empty grid by size. Once read: "3,015,000 files".
- **The first photos were laid out twice** at the start. The grid's width came as none, 256, then 1,250 px, before any photo, but a width
  counted only after the 50 ms rest that a resize has. So the first 500 were laid out at 256 px, and again 40 ms later: the photos on screen
  were asked for twice, and the second layout held the window for 87 ms (`PG_RECORD`, the controller's own record of the run). Now a width
  counts at once while no photo is shown (`a_width_counts_at_once_until_photos_are_shown`). In two runs after that, alone, the 1,250 px
  were laid out before the first photos came, and each picture on screen was asked for once (66 for 66 photos). The first photos came after
  0.41 and 0.53 s, the whole list after 5.8 and 8.2 s.
- **The hooks** found the last photo (`--view=3014998`) and a photo two million down (`--select=2000000`) once the list was whole.
- **A window with a photo selected two million rows down never settles,** with nothing loading and no pause running: something draws all
  the time. The build before this work does the same, and one with photo 200 selected settles. Not looked into, since it is not of this
  plan.
- **No error,** and no panic, in any of the eight runs' logs.

**M44. L5 with L6 as built,** synthetic, 3,015,000 photos, on a solid drive (64 KiB read-ahead), warm, nothing else running.

`list_sort_probe` (the catalog's read alone, parts of 500 then 5,000), one connection against the pool:

| | One connection | The pool | First entries, one / the pool | Totals, one / the pool |
|---|---|---|---|---|
| By name, the first list | 5.3 s | 3.4 s | 2.4 / 41.7 ms | 24 / 77 ms |
| By name, two more | 5.4 and 6.3 s | 1.8 and 1.9 s | 1.3 and 1.4 / 3.8 and 4.3 ms | 24 / 62 and 66 ms |
| By size | 6.4 s | 3.0 s | after the whole list | 31 / 59 ms |

The pool's first list opens its ten connections, about 40 ms. The totals come later than on one connection, on their own connection beside
the readers, and still with the second part or soon after.

The app, offscreen, `--screenshot` runs one after another, the build before L5 (`cdb72099`) against the pool's. The whole list is the
reader's own time for it; the first photos are the record's first `ListGrew` (from the controller's start) and the first picture asked
for (from the process's start).

| | The whole list | First `ListGrew` | First picture asked |
|---|---|---|---|
| Before, by name | 5.9 s | 163 ms | 0.46 s |
| The pool, by name, three runs | 2.2, 1.9 and 2.4 s | 196, 162 and 214 ms | 1.21, 0.43 and 0.60 s |
| Before, by size | 7.0 s | after the list | 7.2 s |
| The pool, by size, two runs | 3.2 and 3.3 s | after the list | 3.5 s |

- **The first pool run** was the first start of a binary just copied: its first picture came at 1.21 s. The two after it at 0.43 and
  0.60 s, as before.
- **Every run** reached all 3,015,000 photos, and none read on one connection (no `catalog.list_pool.no_snapshot`): the start's commit
  (LD23) was there.
- **The warnings** are the same in both builds: pictures whose originals the synthetic library does not have.
- **A cold list** was not timed: the caches were not cleared.

## Not checked

- **The app on the real library.** M35, M40 and M41 had 3 million synthetic photos, and M29 read the real list without the app. A
  prototype that writes does not belong on the real catalog.
- **Linux.** Every prototype ran on Windows only, the read-ahead's file layer and the snapshot among them. The built layer and snapshot
  have tests that are not Windows-only, but they ran on Windows alone.
- **A filtered list through the pool,** in the app. A sorted one was (M44), and the catalog's tests read filtered ones through it.
- **The pool cold, and on a hard disk** (1 MiB read-ahead), in the app as built. M44 is warm and on a solid drive; M29 and M38 are
  probes.
- **LD25 in the app.** It is built, and the page's tests place the view as it says, but no run had a refresh while the view was away from
  the selected photo.
- **The snapshot on the real catalog.** It needs one commit first (LD23), and the real catalog was only to be read.
- **A sort of the whole real library.** It takes 9.4 GB, and 11 GB were free. M26 went to 24 million made-up photos, M30 to 3 million.
- **The pool beside an import on the real catalog.** M32 used the synthetic one, which fits in memory.

A drive that fails under a mapping was not brought about either. It no longer matters, since LD15 leaves the mapping out.
