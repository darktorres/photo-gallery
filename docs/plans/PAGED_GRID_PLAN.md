# Paged grid: show any folder, in any order, without reading the whole list

> Record: content as of commit `26a39a84`, 2026-12-25.
> Figures are marked **measured** (a probe, a log or a query), **calculated** (from a measured figure), or **reasoned** (neither run nor reproduced).

**Goal.** Opening a folder shows its photos in well under a second, whatever its size and in every sort, and the app holds in memory only what is near the screen. The library has 97,672,357 photos, and today's grid holds an entry for each, about 8 GB.

**How, in short.** The grid reads pages from indexes in the catalog. Name order has its index already. For the other sorts the library is cut into ranges of about 100,000 photos, each range is kept sorted in a table per sort, and a folder's order is the merge of its ranges.
All sorts are prepared together in the background, once an import has finished and not during it.

Stage 3 of the [roadmap](../ROADMAP.md) builds phases 1 to 4 in the catalog, and stage 4 phases 5 and 6 in the window. The roadmap's stage 3 also lists what is decided before the tables are made. Where it says otherwise than this plan, it wins.

## Status

What the design rests on is [measured](#what-was-measured). Nothing of it is built.

| ID | Task | Stage | State |
|---|---|---|---|
| **Phase 1. Ranges and sort rows** | | | |
| 1.1 | The tables, made empty | 3 | Not started |
| 1.2 | The first fill, in the background | 3 | Not started |
| 1.3 | New and changed photos are filed later | 3 | Not started |
| 1.4 | Ranges split, empty and move with their folders | 3 | Not started |
| 1.5 | Counts for the scrollbar | 3 | Not started |
| **Phase 2. Pages in name order** | | | |
| 2.1 | A place in a list, and pages before and after it | 3 | Not started |
| 2.2 | Jump to a photo's number, and the number of a photo | 3 | Not started |
| 2.3 | Connections that read pages | 3 | Not started |
| **Phase 3. Pages in every other sort** | | | |
| 3.1 | The merge of a folder's ranges | 3 | Not started |
| 3.2 | Small folders are read and sorted in memory | 3 | Not started |
| 3.3 | Photos not filed yet | 3 | Not started |
| 3.4 | A sort chosen before the first fill has ended | 3 | Not started |
| 3.5 | Date taken | 3 | Not started |
| **Phase 4. Filters** | | | |
| 4.1 | Each filter is read from the cheapest side | 3 | Not started |
| 4.2 | Totals of a filtered list | 3 | Not started |
| **Phase 5. The grid on pages** | | | |
| 5.1 | Rows laid out in stretches | 4 | Not started |
| 5.2 | The view holds a photo, not a distance | 4 | Not started |
| 5.3 | The scrollbar counts photos | 4 | Not started |
| 5.4 | Keys, the viewer, Reveal and the last photo | 4 | Not started |
| 5.5 | Edits, and changes made meanwhile | 4 | Not started |
| 5.6 | Actions on the whole list | 4 | Not started |
| 5.7 | The start | 4 | Not started |
| 5.8 | Numbers and positions in Qt | 4 | Not started |
| **Phase 6. Leave one grid** | | | |
| 6.1 | The full list and its code go | 4 | Not started |
| 6.2 | Measure on the user's catalog | 3 and 4 | Not started |

## Decisions

| ID | Decision | By |
|---|---|---|
| G1 | The grid reads pages from SQLite's own indexes. No saved list on disk: it copies the catalog and is one more thing to maintain. The matches of a narrow filter are the one exception (RM11) | User, 2026-12-17 |
| G2 | The scrollbar may be approximate | User, 2026-12-17 |
| G3 | Every sort is fast, in any folder | User, 2026-12-17 |
| G4 | The sort tables are not updated during an import | User, 2026-12-17 |
| G6 | SQLite stays. The wait comes from reading every row, which any engine would have to do | Accepted, 2026-12-19 |
| G7 | The sort values are in their own table, not in the photo's row (`links`) | Accepted, 2026-12-19 |
| G8 | The scrollbar stands for photo numbers, not pixels | Accepted, 2026-12-19 |
| G9 | Rows break at points the photos themselves choose, the same however the user got there. A row may be up to 24% higher than asked for | Accepted, 2026-12-19 |
| G10 | Photos with the same value stay in name order, in both directions | Accepted, 2026-12-19 |
| G11 | Every sort is prepared, in the background, after importing finishes. None waits for its first use | User, 2026-12-17 |
| G12 | There is one grid. Small folders use the same code as the whole library | Accepted, 2026-12-19 |
| G13 | Nothing in memory grows with the number of photos or folders | Standing rule (RM45) |
| G14 | A photo the user rates stays where it is until the list is opened again. RM9 extends this to verdicts, marks and turns, and to filters | User, 2026-12-17 |
| G15 | Each sort has a table of its own, filed one sort after another, and not an index on one table | Accepted, 2026-12-19 |
| G16 | A file with two names sorts by the file's own values in both folders, as today, though the folders' listings can differ slightly | User, 2026-12-19 |

## The design

### Ranges

A range is a run of the library in name order: from one place (a folder and a name in it) up to the next range's place. It starts at about 100,000 photos and is split at 200,000. A folder with everything below it is always a run of whole ranges, plus a part of one at each
end. A huge folder is cut into several ranges, so it is nothing special.

Two things are read through the ranges:

- **The other sorts.** Each range has its photos in order in the sort's table. The folder's order is the merge of its ranges.
- **Positions.** The number of photos before a range is a sum over the ranges before it, so "photo 48,000,000" is found without reading the photos before it.

**To settle first** (stage 3): an open sorted list keeps a few entries for each of its ranges, 956 now and about 10,000 at a billion photos. That grows with the library, which G13 forbids. Larger ranges, or a second level above them, are the ways out.

### Tables

Names are provisional. All of them are derived: they can be emptied and filled again.

| Table | Holds |
|---|---|
| `sort_ranges` | A row per range: the folder and name it starts at, its number of photos, whether the first fill has filed it |
| `sort_rows` | A row per filed photo, by link: its range, its folder (`folder_id`), and the values: type, size, modified, created, taken, width, height, rating, duration, frames, verdict, border share. It says where a photo's entries are, so they can be taken out |
| `sort_size`, `sort_modified` and so on | One table per sort: an entry per photo, `(range, value, folder_id, link)`, which is its whole key (`WITHOUT ROWID`). For the sorts few photos have a value for, only those that have one |
| `sort_waiting` | The links changed since they were filed |
| `sort_counts` | For the scrollbar: sort, range, step of the value, number of photos |
| `sort_state` | For each sort, the last link ID filed in it |

- **A table per sort, not an index on `sort_rows`** (G15). With indexes, a turn writes a few entries in each of ten trees, all over a range's pages, and the next turn writes the same pages again. With tables, a turn puts many entries of one sort in order into neighbouring pages. The entries and
  their order are the same, and so is how they are read.
- A later version that adds a sort makes one empty table and fills it. The others stay as they are.
- **`folder_id`, not the merged folder's ID (`mid`).** A moved folder keeps its `folder_id` but gets new `mid`s for itself and every folder below it (`rekey` in `tree.rs`), which would rewrite every entry below it.
- **A range's start names a folder by ID,** not by a copied path, for the same reason (1.4).
- **Photos that a list leaves out** (a rejected one, and an original in a stack) stay in the tables, since each can also be shown. How they leave the counts is settled first (stage 3).

### Filing

A photo is *filed* in a sort when its entry is in that sort's table. Until then it is *waiting* there.

- **New photos** need no mark. Link IDs only go up, so every ID above the last one filed in a sort is waiting in it. An import writes nothing for this plan.
- **Changed photos** are taken out: a trigger takes the entry out of the sorts whose value changed, with the old value from `sort_rows`, and adds the link to `sort_waiting`. There is one way in and one way out, so an entry can't hold an old value.
- **The filing pass** runs in the background once scans and imports have finished. It takes a batch of photos, writes their `sort_rows`, and then files them in one sort after another, in short turns of one table each, through the writer (RM6). A turn keeps to RM6's bound, and ends early when an edit waits.
- **A batch that is part way through** shows nowhere: a sort's mark moves only in the batch's last turn for that sort, with its counts, and a reader leaves out entries above the mark. They are waiting photos to it, and it gets them as such (3.3). After a stop the batch is filed again, over what is there.

### Where sorts differ

| Sorts | Table |
|---|---|
| Type, size, modified, created, megapixels, width, height, shape | Holds every photo |
| Rating, duration, frames (more than 1), verdict, borders | Holds only the photos that have a value, so it is small until many do. The rest follow in name order, as today |
| Date taken | Only the photos that have the date (2.4% of a sample of 180,000), merged with the modified table for the rest (3.5) |
| Name | None: the index on links serves it |

### What it costs

| | Cost for the user's library |
|---|---|
| Disk | About 20 GB: 4 GB for the values, 1.6 to 2 GB for each sort that holds every photo (calculated) |
| Import | Nothing measurable (measured at 4 million photos) |
| Filing after an import | 23 to 35 s per million photos, for all sorts together, in batches of 50,000 and more (measured). The counts add 3 to 6 s |
| The first fill | About 31 minutes, in the background, once: 2 minutes to read the values through the pool of eight connections, 27 to file them and 2 to 3 for the counts and the creation date (calculated). It writes each range's part of a table once and in order, so it should not depend on the tables fitting in memory (reasoned) |

## Phase 1. Ranges and sort rows

**1.1 The tables,** empty, and the triggers. They come with stage 3's conversion into a new file (RM10a), `STRICT` and with their checks. No existing table gets a column for this. The triggers on `links` fire on `UPDATE` and `DELETE`, never on `INSERT`. Those on the
tables of files, analyses, ratings, verdicts and borders name only the columns a sort reads.

**1.2 The first fill** waits for scans and imports to finish. It cuts the whole library into ranges first, mostly from the folders' own counts, and then files one range after another, each as one batch, into one sort after another. The order of the ranges is free, so those of
an open folder can go first (3.4). Each range is marked when it is done in every sort, so a stop or a crash loses at most one range's work. Links made after the fill began are above its mark and are filed normally. A photo changed before its range is
reached is filed twice, with the same result. It has a row in the window (`STARTUP_PLAN` 7.1).

It reads through the pool of eight connections that today's list has ([IO](../reference/IO.md), "Reading the catalog"). Before that is relied on, the pool is measured with an empty file cache, on a hard disk, and on the copy of the user's catalog, also beside an import.

**1.3 Filing** takes `sort_waiting` first, then the IDs above the mark. It finds each photo's range by its folder and name.

- It starts once the scans and the import have finished, or are paused, and stops when they begin again. A new photo is then usually filed once, with its size in pixels and its date already known.
- A photo the user edited (a rating, a verdict, a turn) is filed again at once, import or not. Otherwise it could drop out of a large sorted folder for as long as a long import lasts (3.3).

**1.4 Ranges change.** Every one of these goes in turns (RM6).

- **Split:** at 200,000 photos, the second half gets a new range. Until the last turn the old range's extent covers both, so a folder that needs either reads both.
- **Empty:** a range with no photo left is removed.
- **A folder moves:** its whole ranges keep their rows, and their place follows from the folder they start at. Only the photos in the two ranges at its ends are filed again. A range that the folder lands in the middle of is split there.
- **A folder merges into another** (`merge_folder` in `tree.rs`): the photos that get a new `folder_id` are filed again.

**1.5 Counts.** `sort_counts` holds photos per range and step of the value: a day for dates, the value itself for type, width and height, and steps that grow with the value for sizes. The filing pass adds a batch's counts for a sort in that sort's last turn, and the trigger that takes a
photo out subtracts its own. A range's own number is kept the same way. The health panel can compare counts with the entries (RM35).

## Phase 2. Pages in name order

**2.1 Places and pages.** A place names a position without counting. It is RM8's list position: the sort's value or none, the folder's key, the name's key, the exact name, the volume's serial, the file reference and the link's ID. The catalog gets a page after a place, a page before it, and the first and last page.
Each page is its own short read, so SQLite's log can be trimmed between them. A place whose photo is gone is still a place: the next page starts at what follows it.

- **The form of the query matters.** Comparing the whole place as one row value does not seek, so each page would go through all before it. Two arms joined by `UNION ALL` do seek (measured).
- **Equal keys.** The index on links can't hold the volume and the file reference, so photos of one equal key are sorted as they are read.

**2.2 Numbers.** From a photo's number to a place: the ranges' counts, then the folders' counts inside the range, then a skip inside the folder. The skip is at most one range's photos: up to about 0.2 s, usually far less (calculated from 973 ms for a million). If this is too slow for dragging,
the ranges get marks inside them. From a place to its number: the same sums the other way. Before the first fill has ended, a jump goes to the start of the nearest folder by `folders.present`.

**2.3 Connections.** Eight read-only connections for pages, apart from the one for the other reads. A newer request replaces an older one of the same view that has not begun, and a read stops when its view or client goes. Each request has a priority: a page asked for by the user goes before one read ahead.
A jump is answered with its page. The connections' page cache is chosen by measuring; the present reader of the list has 256 MiB (`GRID_CACHE`).

## Phase 3. Pages in every other sort

**3.1 The merge.** Each range gives its next few photos, and the smallest is taken each time. Ranges wholly inside the folder are read through the sort's table as they are. The one or two at the ends are read whole and sifted by folder: at most 200,000 entries each, from that table alone.
The photos without a value follow in name order, skipping ranges whose count of them is zero. Types are gone through in alphabetical order, because the stored codes are not alphabetical.

**Photos with the same value** are put in name order like this. Go through the ranges in order. In a range, take the folders that hold the value (from the sort's entries), in name order. In a folder, walk its names and keep those that have the value. When the photos with the value are fewer than 1 in 20 of the
folder's in that range, look up and sort their own names instead.

**3.2 Small folders.** Up to 16,384 photos, the folder is read and sorted in memory: about 50 ms by date (calculated from 2.8 µs a photo). This needs no filed photo, so every sort works at once in most folders. It is also needed: in a small part of a range, finding the next value that the folder has took up
to 2.6 s (measured). The code for the sort exists (`browse/read/sorted.rs`).

**3.3 Waiting photos.** In a larger folder, up to 100,000 waiting photos are sorted in memory and merged in. Above that, the grid shows the filed ones and says "2,100,000 photos will be sorted after the import". In name order nothing is ever missing. During a very long import this is the
state of large folders in every sort but by name.

**3.4 Before the first fill has ended.** A sort works in every folder whose ranges are filed, and in all small folders. In another folder the grid keeps the order it has and says "Preparing the sorts: 40%", and that folder's ranges are filed next. After the first fill no sort ever waits for this again.

**3.5 Date taken.** A photo without the date sorts by its modified time on the local clock. Stored, that value would be wrong once the computer's time zone changes. So it is not stored: the photos with a date come from their own small table, the rest from the modified table, turned into local time as they are read,
and the two are merged. Each entry of the modified table says whether its photo has a date, so that table alone is enough. When the clocks go back an hour repeats: the two sides of the change are read as two streams.

## Phase 4. Filters

**4.1 The cheapest side.** In name order, the filter's own entries say which folders hold a match, and those are read. In another order a filter can be read in two ways, and the counts say which is cheaper: the one that handles fewer photos.

- **Sift:** read pages in the sort's order and drop what does not match. Best when many photos match.
- **Collect:** start from the filter's own table, put the matches into a file of their own in the sort's order, and page from there. Best when few match. The file belongs to one view and is deleted with it (stage 3), so any connection can read it.

| Filter | Collected from |
|---|---|
| Rating, verdict, fix mark, border marks | Their own tables, which hold only the marked files |
| Media type, extension, size, megapixels, modified, duration, borders | The sort's table |
| Date taken | Its own small table |
| Shape | The table of width over height |
| Import status | The list of open work (RM33), and the failures |
| Duplicates | `hash_runs`; its design or its cost is stated in stage 3 |
| Part of a name | The search file (RM13) |
| The hide of rejected files | Always sifted |

With several filters, the one with the fewest photos is collected and the others sift it. Whichever way is used, the first matches are shown as they are found, with "searched 12%", and never as if they were all.

**Hiding rejected photos** is written as `v.verdict IS NOT 1` on the verdicts already joined, never as `NOT EXISTS`. Over a million links with a simplified table, a count of all filters took 0.73 s without hiding, 0.54 s this way, and 2.8 to 5.2 s with `NOT EXISTS` (measured).

**4.2 Totals.** A list without filters has its number at once. A filtered one is counted in the background: "1,240 so far". Until the count is done the scrollbar stands for the searched part. The hidden count of rejected files is read as today.

## Phase 5. The grid on pages

One switch, made when phases 1 to 4 are in.

**5.1 Rows in stretches.** Today each row depends on every photo before it, so a row can't be known without all of them.

- Each photo gets a number mixed from its link ID. A photo starts a stretch when its number is the lowest among the 250 before it and the 250 after it.
- So a stretch begins at the same photos in every window and however the user got there. Stretches have at least 251 photos, and 468 on average (measured).
- A stretch is laid out as a whole, with its rows chosen together so that no row ends short: those with the least sum of log(height / height asked for)². Only the list's last row may end short.
- To place a photo, the photos around it are read until a start is found on each side.
- A photo added, removed or changed in shape moves only the rows of its own stretch, and of the next one when it was a start.
- **One aspect for the rows and the cells.** The aspect a row's ends are chosen by must be the very value its cells are placed by, and the cursor's neighbours, and any copy a page or a worker carries. With the aspect rounded to 32 bits on one side only, the cells of 24 million real photos were off
  the grid's width by up to 2 × 10⁻⁴ px, and one row end that the rounding moves moves every row after it in its stretch (measured).

**5.2 The view holds a photo.** The view's place is "this photo, this many pixels from the top". There is no total height and no distance from the list's start, so the drawing errors far down long lists can't occur (5.8). The grid keeps the stretches on screen and some on each side, and drops the rest. A resize or a new
row height lays out those again around the held photo. Empty cells are drawn while a page is on its way, and a photo whose picture isn't there yet shows its preview, whichever way the view scrolls.

**5.3 The scrollbar.** Its position is the photo number at the top of the view, out of the list's total. A drag jumps to that number and drops jumps it has overtaken. In a sort by value, the counts give the step and the range, and inside a step the value is estimated (G2). The bar settles on the exact number
once the page is read, where that number is known. In a sort by date the counts also give the marks of years and months beside the bar.

**5.4 Moving about.**

| | How |
|---|---|
| Arrow keys | Left and right by place, up and down by the rows near the view. At the edge of what is loaded, the step waits for its page |
| Page Up, Page Down | By the view's height, from the current photo |
| Home, End | The first page, the last page. Neither needs the whole list |
| The first arrow with nothing selected | Selects the first photo in view (RM11) |
| A key that is refused | Says why (`FOCUS_LEDGER` D6) |
| The viewer's next and previous, and the pictures it loads ahead | The places around the shown photo. The viewer keeps its place when the list changes |
| Reveal, and the last photo at the start | The photo's place from its link, then the page around it. "Not found" only when the catalog says so |
| A change of sort | The same photo stays selected, and the view moves to its new place |
| A screen reader | Is given the photo's file name, its number in the list, or "so far" while the list is counted, and its state. A page carries the names of its photos |

**A lookup is judged when its answer comes.** Whether the photo of a Reveal or of the last session may still be selected depends on what happened meanwhile: the user selected, scrolled, pressed a moving key or opened the viewer, or another list was opened. So the controller decides when the answer comes, and
not when it asked. The start ends after the answer to its last question, unless the user acts first.

**5.5 Edits and changes.**

- The user's own edit (a rating, a verdict, a mark, a turn) changes the photo where it is shown. It does not jump away or leave the list until the list is opened again (RM9). A rejected photo is dimmed.
- An edit shown at once is kept over a page until the page's revision includes it. If the write is refused, the photo shows its old value again.
- Changes from elsewhere (a scan, an import, a removal, another client) make the view read its loaded pages again, together, at most once a second and not while it is moving. The photo at the top stays where it is. If it is gone, the next one takes its place.
- There is no reload of the whole list any more, so a scan that changes something costs a few page reads.

**5.6 Actions on the whole list.** Saving crops and cutting borders collect every photo with borders in memory today. They take the photos counted when the dialog opened, written to a table as a job's own list, and work through it in turns. A photo that gets borders while the dialog is open is not in it. A job
that must be refused is refused before it writes anything, and after a stop it goes on in any order.

The grid has one current photo and no multi-selection. For the plan that adds one ([MERGE_PLAN](MERGE_PLAN.md)) only the form is fixed: picked photos are links; "everything in this view" is the view's folder, filters and the moment, minus exceptions, and is turned into a job's list when an action starts.

**5.7 The start.** The first page is read around the last photo, before the folder tree and the totals. The library's start no longer waits for a list. The folder, the sort and the last photo are saved right away. Progress texts remain for the first fill, sorting and searching.

**5.8 Numbers and positions in Qt.** Found with Qt 6.12, by probes that ran in a window or without one.

- **Positions.** Qt draws with 32-bit numbers. In the content of a scrolled item (`Flickable`), a line of 1 px lands on the wrong row from a position of 2^24 px on, and by 2^28 px all lines fall together. A layer beside that content, whose positions are worked out in QML's 64-bit numbers and relative to the view, is
  exact at every position tried, up to 2 × 10^11 px. So the cells stand in a layer beside the scrolled item, never inside it. Rectangles are drawn on whole pixels: y = 10.25 is drawn at 10, and 10.5 at 11. Pictures and text were not tried.
- **Numbers.** QML holds whole numbers exactly up to 2^53. Photo numbers and counts stay below 2^48, since SQLite's files do, and cross as `f64`. IDs cross as decimal text. A version above 2^53 is an error, and not rounded. The model's `revision` is an `i32` today.
- **A missing value** becomes 0 where QML declares an `int`: `select(undefined)` selected row 0. Only `var`, or a `QVariant` that Rust checks, keeps it. So Rust checks each value before it reaches a declared type.
- **A photo is named by its link, never by a number alone.** With row numbers alone, 99,964 of 100,000 random sequences of lists and commands hit the wrong photo; with the list's version beside the number, none.
- **One writer of the current photo.** Today a click sets it in QML (`GalleryPage.qml`, `onCellClicked`), the controller learns it afterwards (`currentChanged`), and the viewer uses the same value. It is set in one place, by the controller.
- **The list view of Qt** did these things that a plain `Flickable` doesn't, and that the grid must do itself. `WheelListView.qml` stays for the lists that are not the grid.

| When | Qt's list did | The grid does |
|---|---|---|
| The rows are replaced, their number stays, nothing is current | Goes to the top | Keeps the place |
| The same with a current photo | Scrolls until it shows | Keeps the held photo |
| The current photo is at another number after a replacement | Shows the old number | Finds the photo by its link |
| Rows are taken off at the top and added at the end | Keeps what is seen | The same |

- **How many cells.** The view and 1,500 px on each side hold 1,705 photos at 1920 × 1080, 4,140 at 3840 × 2160 and 11,462 at 7680 × 4320, for the shapes in the user's library. The worst case, with nothing but strips of 1:20, is 127,368 at 7680 × 4320 (calculated). At 10,000 px a second up to 86 new photos come in for each frame at the
  smallest of these sizes, and 316 at the largest (calculated).

## Phase 6. Leave one grid

**6.1 What goes:** `Catalog::list_grid`, `listed_grid` and `read_grid`, the pool of connections for one list, the list of `Entry` in `pg_client::grid::Grid` with `held`, `swap_entries` and `position_of`, `show_list`'s copy of the list, the model's row numbers as `int`, and the start's wait for the full list.
`Entry` itself stays, for the photos near the view. The result lists of similar and Yandex searches are small and keep their own models.

**6.2 Measure** on the copy of the user's catalog in stage 3 and on the catalog itself in stage 4, and record here: the start to the first pictures, memory after an hour of use, a first page in each sort, a jump, the first fill, and the longest wait of a rating during filing.

## Targets

On the user's library, first read from the drive.

| | Target | Why it is believable |
|---|---|---|
| Open any folder, in name order | 0.1 s | 18 ms measured for the page |
| Open any folder, in any other sort | 0.2 s | 101 ms most, plus 18 ms for the rows, measured by date |
| Scroll a page on | 20 ms | 2 ms and 14 ms, most, measured by date |
| Drag the scrollbar | 0.2 s to the photos there | 56 ms most by date. By name in huge folders calculated only |
| Memory for the list | A few MB, whatever the library | Nothing is kept per photo or folder |
| A first page by date with a filter that keeps about 1 in 700 | 4 s, the first matches sooner | Calculated: 1.2 to 4.2 s |
| A rating while photos are being filed | RM6's targets | 95 in 100 turns are under 60 ms. The longest took 316 ms |
| An import | No slower than without this plan | Measured at 4 million photos |

## Tests

- **Same lists.** For random libraries, every sort, both directions, filters, folders and path rules: the pages put together equal a reference that reads all and sorts, going forward, backward and from a random place. The reference is today's `list_grid`, kept for the tests and given the new order of names (RM29).
- **Filed rows are right.** After a random sequence of scans, edits, removals, moves, merges and stops, emptying the derived tables and filling them again gives the same rows, ranges and counts.
- **Every column a sort reads has its trigger.** Changing any of them takes the photo out.
- **Query plans.** No page sorts or scans a table. No index is made on a table that has rows.
- **Stops.** The first fill, filing and a split, each stopped at every turn, end the same.
- **During an import** nothing is filed but the photos the user edits, and filing starts once the import ends.
- **Photos waiting:** none, a few, and more than 100,000; in the folder and outside it.
- **Time zone:** date taken across both clock changes, and after the computer's zone changes.
- **Rows.** A stretch is the same from any starting photo. A change leaves the other stretches alone. No row ends short.
- **The view.** The held photo stays through a resize, a change above it, its own removal and a change of sort. An edit shown at once survives a page that is older than it, an answer out of order, and a refresh.
- **Memory.** The grid's own data is the same for 10 million made-up photos as for 10,000.
- **The desktop:** keys at the edge of what is loaded, Page Up and Page Down, Reveal, the viewer through a change of the list, the scrollbar's drag, the table of 5.8, and lists above 2^31 entries (`BOUNDED_MEMORY_PLAN` 8.4).

## What was measured

### On the user's catalog

By reading only. Every "first read" comes from the drive. The sort figures are for the date modified only, in a scratch file beside the catalog.

| | Measured |
|---|---|
| First 500 photos in name order | 6 to 18 ms |
| Scroll 200 photos on, name order | half under 2.2 ms, most 10 ms |
| Folders below a folder are together in name order, with none of another's between | 586,453 folders, no exception |
| Per-folder photo counts (`folders.present`) | exact for all 97,672,357 photos |
| Ranges of about 100,000 photos | 956 |
| Newest 200 of the whole library, first read, 8 connections | 42 ms, most 44 ms (1 connection: 297 ms) |
| Newest 200 of 200 folders of all sizes | half under 38 to 50 ms, most 101 ms |
| Jump to a random date in a folder of a million or more | half under 28 ms, most 56 ms |
| Next 200 by date | half under 0.4 ms, most 2.2 ms |
| The rows of those 200 photos from the catalog, 8 connections | half under 1 to 11 ms, most 18 ms |
| The merged order is right | the first 400 photos of 20 of 20 folders match a plain read and sort |
| Photos per day, for the scrollbar, whole library | 241 ms for 5,218 days |
| Size of the date index used for these | 28.2 bytes a photo, 2.76 GB, built in 90 s |
| The whole list in name order, 8 connections, reading 64 KiB ahead | 102 s, against about 17 minutes on one |
| Folders with photos of their own | 559,434: 438,994 with fewer than 100 photos, 1,942 with more than 5,000, the largest with 9,159,781 |
| The largest number of subfolders in one folder | 64,106 |
| Different values among the first 24 million photos | 22,577,070 modified times, 1,211,040 sizes, about 20 photos a size |
| Filter "5 stars", whole library | 1,747 files in 0.07 s collected, against 5.7 s for the first page by sifting |

Reading fewer columns saves less from the drive than warm runs say: the link alone, or with one sort value, took 47 to 71% of a whole read cold, and 23 to 47% warm (measured on a made-up catalog).

### The tables

On 3,015,000 made-up photos in 17,648 folders, by `crates/bench/examples/list_read_probe.rs` and the `add` mode of `first_import_probe.rs`. They fit in memory. The computer was up to twice as slow in some runs as in others, so a figure is good to about that. A probe over the whole real library was judged too
large (user, 2026-12-17).

| A photo, all sorts | One table with indexes | A table per sort | Its turns: half under, most |
|---|---|---|---|
| The first fill | 77 µs | 16 µs | 8 ms, 176 ms |
| 200,000 new photos in 10 places | 328 µs | 23 µs | 11 ms, 104 ms |
| 100,000 new photos in 100 places | 278 µs | 32 µs | 11 ms, 154 ms |
| 50,000 new photos all over the library | 404 µs | 35 µs | 11 ms, 316 ms |

- **What the comparison is.** The index side took 1,000 photos at a time for the fill and 500 for the rest, and kept the counts. The table side took a range at a time for the fill and all the new photos of a row as one batch, sorted for each table in memory, written in turns of 5,000 entries, and kept no counts. So the gain is from the
  large batches. Indexes get most of it too with turns that large, but then a turn takes 1.1 to 1.8 s. What a table per sort adds is that a large batch can be written in short turns.
- **Small batches** of a few hundred photos all over the library should cost about what the indexes do (reasoned).
- **Changed photos.** A new date cost 52 µs a photo in turns of 5,000 photos (most 425 ms), and 0.13 ms alone (most 1 ms). About 500 changed photos a turn should stay under 50 ms (calculated).
- A table takes 14 to 21 bytes a photo, and the values 38. The counts take 1.7 bytes a photo with ranges of 100,000. They cost 0.5 to 1.5 µs a photo in the fill and 3 to 6 µs for new photos.
- 95 in 100 turns that file new photos stay under 20 to 57 ms. The longest are many times that, probably when SQLite folds its log into the file (reasoned).
- Splitting a range was measured with indexes only: 247 µs a photo moved.
- Making an index that will hold none of the rows took 0.05 s at 500,000 rows and 0.33 s at 3 million, since SQLite reads the whole table. Making 14 of them on an empty table took 0.6 ms.

### Photos with equal values

The rule of 3.1 gives today's order in 60 of 60 folders, a third for each sort and half of them downwards.

| ms: half under, most | Type | Width | Megapixels |
|---|---|---|---|
| First page, the whole library | 6, 7 | 17, 26 | 60, 86 |
| First page, 40 folders above 16,384 photos | 8, 74 | 17, 54 | 43, 160 |
| Next page in them | 6, 192 | 13, 85 | 33, 224 |
| Jump into the middle of a value | 48, 101 | 10, 49 | 9, 55 |

Without the second half of the rule, half the first pages of the whole library by megapixels took over 233 ms: to place one photo, the names of a whole range were walked. A jump inside a type walks up to half a range.

### Filters

A filter on the size, which keeps the share given. By date means the newest 200.

| Keeps | Name order | By date, sifted | By date, collected |
|---|---|---|---|
| 1 in 10 | 59 ms | 0.3 s | 2.6 s |
| 1 in 100 | 31 ms | 0.9 s | 0.7 s |
| 1 in 1,000 | 69 ms | 2.1 s | 0.12 s |
| 1 in 10,000 | 34 ms | 4.1 s for 36 photos, given up | 0.07 s |
| 1 in 300,000 | 8 ms | 3.6 s for 1 photo, given up | 0.01 s |

- This is the faster of two runs. The other took up to 2.4 times as long by date.
- Sifting cost 9 to 20 µs a photo looked at, over 200,000 and more of them, and up to 44 over fewer. It depends on the share kept, not on the library's size. Collecting cost 9 to 30 µs a photo kept, over 30,000 and more, so it grows with the library.
- For the user's library the two meet at about 1 in 700: each then handles 140,000 photos, in 1.2 to 4.2 s (calculated). That is the worst first page by date, and longer when the rows come from the drive. So the first matches are shown as they are found.

### Rows

Both rules on the shapes of 48,000 real photos. A row's height against the height asked for:

| | 98 rows in 100 | The extremes |
|---|---|---|
| Today | 0.75 to 1.00 | 0.50 to 1.00 |
| The new rule | 0.86 to 1.13 | 0.79 to 1.24 |

The rows above their height, by up to 24%, show a thumbnail a little larger than it was made, so slightly soft, unless thumbnails are made larger. Stretches have 252 to 796 photos in the real shapes and up to 1,282 in made-up ones. Today's rows, once an edit has moved one, may never line up again with the old ones.

### The order of names

With Windows' own sort keys, on a copy of the user's catalog with 97,593,267 links. ICU4X's keys (RM29) are measured before the tables are made.

| | Measured |
|---|---|
| Length of a key | about 81 bytes a name on average; 29 for made-up names |
| Making the index | 349 and 660 s, then about 56 s to copy the log. 9.2 GiB, against 5.5 GiB and 380 s for the upper-case key |
| Making it again (`REINDEX`) | 427 s |
| Reading 9,159,781 links as IDs, in that order | 1.9 s, against 1.5 s in the upper-case order |
| Sorting them in memory instead | 18 s. The whole library took 136 s and 13.6 GB |

- `straße` and `strasse` are equal for Windows, and Explorer puts the one first that the upper-case key puts first. So names with equal keys are parted by the upper-case key.
- Every connection that writes links must have the function of the key, or it damages the index. With one writer that is one place.

## Alternatives rejected

| | Why not |
|---|---|
| Another database | It would also have to read 97 million rows to make the full list |
| The full list over several connections | Faster, but still minutes, and still 8 GB |
| One index per sort over the whole library | Fast for the whole library only. A folder would sift millions of other photos |
| One index per sort and large folder | 3.3 times the space (measured on the folder sizes) |
| One table for all sorts, with an index for each | Short turns cost 5 to 14 times as much a photo, and large ones hold the writer for over a second |
| Ranges of 3,000 to 20,000 photos | Cheaper to fill with indexes on one table. With a table per sort there should be little left to gain (reasoned), and an open list would merge 5 to 30 times as many ranges |
| The sort values in the photo's own row (`links`) | It saves about 1.7 GB and was equally fast. It was refused because it would have rewritten every photo's row and held the writer meanwhile. Stage 3 writes a new file anyway, so that no longer counts: G7 is looked at once more before the tables are made, also for what a larger row costs every other read of links |
| Preparing a sort at its first use | It saves disk for sorts never used, but large folders would wait minutes the first time (G11) |
| Dropping the indexes before a huge import and making them afterwards | The same wait, and no sort works meanwhile |
| Rows that break at each folder | Only makes sense in name order, and leaves gaps at the end of hundreds of thousands of folders |
| A scrollbar in pixels | The height of what was not read can only be guessed |
| Windows' own sort keys in the catalog | They change with the locale and with Windows, and each change would make the index again |
| Moving punctuation in the upper-case key | It matches Explorer for English punctuation only, and not for numbers |

## Not checked

- Every sort but the date modified, on real data.
- Filing when the tables do not fit in memory, and filing small batches into a table per sort. Both are measured as 1.2 and 1.3 are built. New photos of one folder land together, so size should matter only for photos all over the library (reasoned).
- Pages read from a table per sort. They were read from indexes with the same entries in the same order, so nothing should change (reasoned).
- A filter that has no table of its own, several filters together, and duplicates.
- How the first fill reads the catalog best: name order through the pool took 102 s; ID order was not tried that way.
