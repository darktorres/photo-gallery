# Paged grid: show any folder, in any order, without reading the whole list

> Record: content as of commit `e4558933`, 2026-12-17.
> Nothing here is built. Figures are marked **measured** (a probe, a log or a query), **calculated** (from a measured
> figure), or **reasoned** (neither run nor reproduced).

**Goal.** Opening a folder shows its photos in well under a second, whatever its size and in every sort, and the app holds
in memory only what is near the screen. Today the grid reads every photo of the open folder first: 17.9 minutes and 8.4 GB
for the user's library of 97,672,357 photos (measured, 2026-12-17).

**How, in short.** The grid reads pages from indexes in the catalog. Name order has its index already. For the other sorts
the library is cut into ranges of about 100,000 photos, each range is kept sorted by an index, and a folder's order is the
merge of its ranges. All sorts are prepared together in the background, once an import has finished and not during it.

## Status

A row changes state only when its evidence (a commit, a test or a log) is in the row.

| ID | Task | State | Evidence | Next |
|---|---|---|---|---|
| **Phase 0. Prove what is not proven** | | | | |
| 0.1 | Why the import probe ran at 15,000 files/s | Not started | — | First: it decides how far the import figures below can be trusted |
| 0.2 | How the rows look with the new row rule | Not started | — | The user judges it. Phase 5 waits for this |
| 0.3 | The tables of Phase 1 at the size of the real library | Not started | — | Phase 1 waits for this |
| 0.4 | Photos with equal values, and the sort by type | Not started | — | Phase 3 waits for this |
| 0.5 | Filters between common and rare | Not started | — | Phase 4 waits for this |
| **Phase 1. Ranges and sort rows (schema 7)** | | | | |
| 1.1 | The tables, and their indexes made empty | Not started | — | — |
| 1.2 | The first fill, in the background | Not started | — | — |
| 1.3 | New and changed photos are filed later | Not started | — | — |
| 1.4 | Ranges split, empty and move with their folders | Not started | — | — |
| 1.5 | Counts for the scrollbar | Not started | — | — |
| **Phase 2. Pages in name order** | | | | |
| 2.1 | A place in a list, and pages before and after it | Not started | — | — |
| 2.2 | Jump to a photo number, and the number of a photo | Not started | — | — |
| 2.3 | Reader connections for pages | Not started | — | — |
| **Phase 3. Pages in every other sort** | | | | |
| 3.1 | The merge of a folder's ranges | Not started | — | — |
| 3.2 | Small folders are read and sorted in memory | Not started | — | — |
| 3.3 | Photos not filed yet | Not started | — | — |
| 3.4 | A sort chosen before the first fill has ended | Not started | — | — |
| 3.5 | Date taken | Not started | — | — |
| **Phase 4. Filters** | | | | |
| 4.1 | Each filter is read from the cheapest side | Not started | — | — |
| 4.2 | Totals of a filtered list | Not started | — | — |
| **Phase 5. The grid on pages** | | | | |
| 5.1 | Rows laid out in stretches | Not started | — | — |
| 5.2 | The view holds a photo, not a distance | Not started | — | — |
| 5.3 | The scrollbar counts photos | Not started | — | — |
| 5.4 | Keys, the viewer, Reveal and the last file | Not started | — | — |
| 5.5 | Edits, and changes made meanwhile | Not started | — | — |
| 5.6 | Actions on the whole list | Not started | — | — |
| 5.7 | The start | Not started | — | — |
| **Phase 6. Leave one grid** | | | | |
| 6.1 | The full list and its code go | Not started | — | — |
| 6.2 | The other plans and the docs | Not started | — | — |
| 6.3 | Measure on the real catalog | Not started | — | — |

## Decisions

| ID | Decision | By |
|---|---|---|
| G1 | The grid reads pages from SQLite's own indexes. No saved list on disk: it copies the catalog and is one more thing to maintain | User, 2026-12-17 |
| G2 | The scrollbar may be approximate | User, 2026-12-17 |
| G3 | Every sort is fast, in any folder | User, 2026-12-17 |
| G4 | The sort indexes are not updated during an import | User, 2026-12-17 |
| G5 | The most proper design is chosen. How much code changes is no criterion | User, 2026-12-17 |
| G6 | SQLite stays. The wait comes from reading every row, which any engine would have to do | Proposed; `DATABASE.md` says the same |
| G7 | The sort values are in their own table, not in the photo's row (`links`) | Proposed; see [Alternatives](#alternatives-rejected) |
| G8 | The scrollbar stands for photo numbers, not pixels | Proposed |
| G9 | Rows break at points the photos themselves choose, the same however the user got there | Proposed; 0.2 decides |
| G10 | Photos with the same value stay in name order, as today, in both directions | Proposed |
| G11 | Every sort is prepared, in the background, after importing finishes. None waits for its first use | User, 2026-12-17 |
| G12 | There is one grid. Small folders use the same code as the whole library | Proposed |
| G13 | Nothing in memory grows with the number of photos or folders | Standing rule (`BOUNDED_MEMORY_PLAN` 1.2) |
| G14 | A photo the user rates stays where it is in a list sorted by rating, until the list is opened again | User, 2026-12-17 |

## What is known

On the real catalog, read-only, unless the row says otherwise. Every "first read" comes from the drive.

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

The sort figures are for the date modified only, in a scratch file beside the catalog.

Imports, on a synthetic catalog: 1,005,000 names added to 3,015,000, with the app's own scan. It fits in memory, and the
real one does not.

| | Import, a photo | Filing afterwards, a photo |
|---|---|---|
| No sort index (two runs) | 65 and 66 µs | — |
| 9 indexes, updated during the import | 90 µs | — |
| 9 indexes, filed afterwards, values in the photo's row | 62 µs | 26 µs |
| 9 indexes, filed afterwards, values in their own table | 65 µs | 25 µs |

Filing afterwards moves the work. It does not make it less.

SQLite itself, 3 million rows in memory:

| | Measured |
|---|---|
| Making an index that will hold none of the rows | 0.05 s at 500,000 rows, 0.33 s at 3 million: SQLite reads the whole table |
| Making 14 such indexes on an empty table | 0.6 ms |
| Adding rows already in the table to one index, 10,000 a turn | 3.6 and 7.0 µs a photo. The longest turn took 434 ms, so turns must be smaller |
| Size | table 30 bytes a photo, date index 24, width index 18 |

## The design

### Ranges

A range is a run of the library in name order: from one place (a folder and a name in it) up to the next range's place. It
starts at about 100,000 photos and is split at 200,000. A folder with everything below it is always a run of whole ranges,
plus a part of one at each end. A huge folder is cut into several ranges, so it is nothing special.

Two things are read through the ranges:

- **The other sorts.** Each range has its photos in order in the sort's index. The folder's order is the merge of its ranges.
- **Positions.** The number of photos before a range is a sum over the ranges before it, so "photo 48,000,000" is found
  without reading the photos before it.

### Tables

Names are provisional. All of them are derived: they can be emptied and filled again.

| Table | Holds |
|---|---|
| `sort_ranges` | A row per range: the folder and name it starts at, its number of photos, whether the first fill has filed it |
| `sort_rows` | A row per filed photo, by link: its range, its folder (`folder_id`), and the values: type, size, modified, created, taken, width, height, rating, duration, frames, verdict, border share |
| `sort_waiting` | The links changed since they were filed |
| `sort_counts` | For the scrollbar: sort, range, step of the value, number of photos |
| `meta` | The last link id filed |

A sort's index is `(range, value, folder_id)`, and for the sorts few photos have a value for, only `WHERE value IS NOT NULL`.
SQLite adds the link's id itself. All of them are made in the migration, on the empty table, so no index is ever made over a
full one. A later version that adds a sort empties these tables and fills them again.

- **`folder_id`, not the merged folder's id (`mid`).** A moved folder keeps its `folder_id` but gets new `mid`s for itself
  and every folder below it (`tree.rs`, `rekey`), which would rewrite every index entry below it.
- **A range's start names a folder by id,** not by a copied path, for the same reason (1.4).

### Filing

A photo is *filed* when it has its row in `sort_rows`. Until then it is *waiting*.

- **New photos** need no mark. Link ids only go up (`AUTOINCREMENT`), so every id above the last filed one is waiting. An
  import writes nothing for this plan.
- **Changed photos** are taken out: a trigger deletes the `sort_rows` row and adds the link to `sort_waiting`. There is one
  way in and one way out, so a filed row can't hold an old value.
- **The filing pass** runs in the background once scans and imports have finished. It puts each photo into every sort at
  once, in short turns, and gives way to everything else.
- Nothing is half filed: the row, its index entries, its counts and the mark are written in one transaction.

### Where sorts differ

| Sorts | Index |
|---|---|
| Type, size, modified, created, megapixels, width, height, shape | Holds every photo |
| Rating, duration, frames (more than 1), verdict, borders | Holds only the photos that have a value, so it is small until many do. The rest follow in name order, as today |
| Date taken | Only the photos that have the date (2.4% of a sample of 180,000), merged with the modified index for the rest (3.5) |
| Name | None: `links_mn` serves it |

### What it costs

| | Cost for the user's library |
|---|---|
| Disk | about 21 GB, on top of 47.6 GB today: 3 GB for the values, 2 to 2.8 GB for each sort that holds every photo (calculated) |
| Import | nothing measurable (measured at 4 million photos) |
| Filing after an import | about 26 s per million photos, for all sorts together (measured with nine indexes, in memory) |
| The first fill | about an hour, in the background, once: 18 minutes to read what today's list reads, and 42 to file it (calculated). Longer if the indexes not fitting in memory slows it down (0.3) |

## Phase 0. Prove what is not proven

Probes use a synthetic library, or the real catalog read-only. Scratch files go on D: and are deleted afterwards. The probes
so far are `crates/bench/examples/list_read_probe.rs` and the `add` mode of `first_import_probe.rs`, both uncommitted.

**0.1 The import's speed.** The first import of 3 million photos ran at 15,000 files/s. `FAST_FIRST_IMPORT_PLAN` recorded
36,166 at 5 million and 38,766 at 1 million on 2026-12-09. It used one full core all the time, so the drive is probably not
the cause. Schemas 5 and 6 changed the triggers on `links` and are the first thing to look at (reasoned). Run the same probe
on a build from then and one from now.

**0.2 The rows.** Draw real stretches of the library as plain boxes with today's layout and with 5.1's, at 1080p, 4K and
8K widths and at three row heights, in name order and by date. The user judges. Also record how much each row's height
differs from its target in both. If it fails, 5.1 is designed again; Phases 1 to 4 do not depend on it.

**0.3 The tables at full size.** Fill the Phase 1 tables for the real library in a scratch file, without names or paths.
Measure the fill, the sizes, filing 1 million new photos and 50,000 changed ones when the indexes no longer fit in memory,
the cost of keeping `sort_counts`, and the longest turn. Find the turn size that stays under 50 ms.

**0.4 Equal values.** Millions of photos share a type or a width, and G10 keeps them in name order. The rule to test: go
through the ranges in order; in a range, take the folders that hold the value (from the index), put them in name order, and
sort the names of only as many folders as the page needs. Compare with today's order for type, width and megapixels, in both
directions, and time the first page, the next page and a jump. The worst case is a range that lies inside one folder.

**0.5 Filters.** For filters that keep about 1 in 10, 100, 1,000, 10,000 and 1,000,000 photos: the first page in name order
and by date. At 1 in 10,000 a page of 200 needs about 2 million photos looked at, so several seconds by sifting alone
(calculated). This probe decides 4.1's limits.

## Phase 1. Ranges and sort rows

**1.1 Schema 7.** The tables, their empty indexes and the triggers. It only adds, so it keeps no copy of the catalog
(`Migration::keeps_copy`) and takes moments on a full library. No existing table gets a column. The triggers on `links`
fire on `UPDATE` and `DELETE`, never on `INSERT`. Those on `files`, `analysis`, `ratings`, `verdicts` and the border tables
name only the columns a sort reads.

**1.2 The first fill.** A step of the Upgrade service (`upgrade.rs`), which also waits for scans and imports to finish. It
cuts the whole library into ranges first, mostly from the folders' own counts, and then files one range after another into
every sort. The order of the ranges is free, so those of an open folder can go first (3.4). Each range is marked when it is
done, so a stop or a crash loses one turn. Links made after the fill began are above its mark and are filed normally. A photo
changed before its range is reached is filed twice, with the same result.

**1.3 Filing.** Takes `sort_waiting` first, then the ids above the mark. It finds each photo's range by its folder and name.

- It starts once the scans and the import have finished, or are paused, and stops when they begin again. A new photo is
  then usually filed once, with its size in pixels and its date already known.
- A photo the user edited (a rating, a verdict, a turn) is filed again at once, import or not. Otherwise it could drop out of
  a large sorted folder for as long as a long import lasts (3.3).

**1.4 Ranges change.**

- **Split:** at 200,000 photos, the second half gets a new range, in turns. Until the last turn the old range's extent covers
  both, so a folder that needs either reads both.
- **Empty:** a range with no photo left is removed.
- **A folder moves:** its whole ranges keep their rows, and their place follows from the folder they start at. Only the
  photos in the two ranges at its ends are filed again. A range that the folder lands in the middle of is split there.
- **A folder merges into another** (`tree::merge_folder`): the photos that get a new `folder_id` are filed again.

**1.5 Counts.** `sort_counts` holds photos per range and step of the value: a day for dates, the value itself for type,
width and height, and steps that grow with the value for sizes. The filing pass adds a turn's counts together, and the
trigger that takes a photo out subtracts its own. A range's own number is kept the same way.

## Phase 2. Pages in name order

**2.1 Places and pages.** A *place* names a position without counting: the sort's value, then the folder's key, the name's
key and the link. The catalog gets a page after a place, a page before it, and the first and last page. Each page is its own
short read, so SQLite's log can be trimmed between them. Today's read is one transaction of 18 minutes.

A place whose photo is gone is still a place: the next page starts at what follows it.

**2.2 Numbers.** From a photo number to a place: the ranges' counts, then the folders' counts inside the range, then a skip
inside the folder. The skip is at most one range's photos: up to about 0.2 s, usually far less (calculated from 973 ms for a
million). If 0.3 shows this is too slow for dragging, the ranges get marks inside them. From a place to its number: the same
sums the other way.

Before the first fill has ended, a jump goes to the start of the nearest folder by `folders.present`.

**2.3 Reader connections.** Eight read-only connections for pages, apart from the one for the other reads. A newer request
replaces an older one of the same view that has not begun. A page asked for by the user goes before one read ahead.

## Phase 3. Pages in every other sort

**3.1 The merge.** Each range gives its next few photos, and the smallest is taken each time. Ranges wholly inside the folder
are read through the index as they are. The one or two at the ends are read whole and sifted by folder: at most 200,000
entries each, from the index alone. The photos without a value follow in name order, skipping ranges whose count of them is
zero. Types are gone through in alphabetical order, because the stored codes are not alphabetical.

**3.2 Small folders.** Up to 16,384 photos, the folder is read and sorted in memory: about 50 ms by date (calculated from
2.8 µs a photo). This needs no index, so every sort works at once in most folders, filed or not.

**3.3 Waiting photos.** In a larger folder, up to 100,000 waiting photos are sorted in memory and merged in. Above that, the
grid shows the filed ones and says "2,100,000 photos will be sorted after the import". In name order nothing is ever missing.

During a very long import this is the state of large folders in every sort but by name. Folders of up to 16,384 photos are
not affected (3.2).

**3.4 Before the first fill has ended.** A sort works in every folder whose ranges are filed, and in all small folders. In
another folder the grid keeps the order it has and says "Preparing the sorts: 40%", and that folder's ranges are filed next.
After the first fill no sort ever waits for this again.

**3.5 Date taken.** A photo without the date sorts by its modified time on the local clock. Stored, that value would be wrong
once the computer's time zone changes. So it is not stored: the photos with a date come from their own small index, the rest
from the modified index, turned into local time as they are read, and the two are merged. Each entry of the modified index
says whether its photo has a date, so the index alone is enough. When the clocks go back an hour repeats: the two sides of
the change are read as two streams.

## Phase 4. Filters

**4.1 The cheapest side.** A filter can be read in two ways, and the counts say which is cheaper:

- **Sift:** read pages in the sort's order and drop what does not match. Best when many photos match.
- **Collect:** start from the filter's own index or table, put the matches into a temporary table on disk in the sort's
  order, and page from there. Best when few match. A 5-star filter over the whole library found its 1,747 files in 0.07 s
  this way, against 5.7 s for the first page by sifting (measured).

| Filter | Collected from |
|---|---|
| Rating, verdict, fix mark, border marks | Their own tables, which hold only the marked files |
| Media type, extension, size, megapixels, modified, duration, borders | The sort's index |
| Date taken | Its own small index |
| Shape | The index of width over height |
| Import status | The index of pending files, and the failures |
| Duplicates | `hash_runs` and the pairs; to be worked out in 0.5 |
| Part of a name | Nothing yet. `BOUNDED_MEMORY_PLAN` 7.16 (a name index) |
| The hide of rejected files | Always sifted |

With several filters, the one with the fewest photos is collected and the others sift it. Whichever way is used, the first
matches are shown as they are found, with "searched 12%", and never as if they were all.

**4.2 Totals.** A list without filters has its number at once. A filtered one is counted in the background: "1,240 so far".
Until the count is done the scrollbar stands for the searched part. The hidden count of rejected files is read as today.

## Phase 5. The grid on pages

One switch, made when Phases 1 to 4 are in. The findings in `BOUNDED_MEMORY_PLAN` 7.8 to 7.10 about Qt stay valid and are
used here: cells are placed relative to the view, in a layer beside the scrolled item and not inside it, and an item is named
by its link and never by a bare index.

**5.1 Rows in stretches.** Today each row depends on every photo before it, so a row can't be known without all of them.

- Each photo gets a number mixed from its link id. A photo starts a stretch when its number is the lowest among the 250
  before it and the 250 after it.
- So a stretch begins at the same photos in every window and however the user got there. Stretches have at least 251 photos,
  and about 500 on average (reasoned).
- A stretch is laid out as a whole, with its rows chosen together so that the space left over is spread and no row ends
  short. Only the list's last row may.
- To place a photo, the photos around it are read until a start is found on each side.
- A photo added, removed or changed in shape moves only the rows of its own stretch, and of the next one when it was a start.

`BOUNDED_MEMORY_PLAN` 7.6 found that today's rows may never line up again after an edit. This rule ends that.

**5.2 The view holds a photo.** The view's place is "this photo, this many pixels from the top". There is no total height and
no distance from the list's start, so the drawing errors far down long lists can't occur. The grid keeps the stretches on
screen and some on each side, and drops the rest. A resize or a new row height lays out those again around the held photo.
Empty cells are drawn while a page is on its way.

**5.3 The scrollbar.** Its position is the photo number at the top of the view, out of the list's total. A drag jumps to that
number and drops jumps it has overtaken. In a sort by value, the counts give the step and the range, and inside a step the
value is estimated (G2). The bar settles on the exact number once the page is read, where that number is known.

**5.4 Moving about.**

| | How |
|---|---|
| Arrow keys | Left and right by place, up and down by the rows near the view. At the edge of what is loaded, the step waits for its page |
| Home, End | The first page, the last page |
| The viewer's next and previous, and the pictures it loads ahead | The places around the shown photo. The viewer keeps its place when the list changes |
| Reveal, and the last file at the start | The file's place from its link, then the page around it. "Not found" only when the catalog says so |
| A change of sort | The same photo stays selected, and the view moves to its new place |

**5.5 Edits and changes.**

- The user's own edit (a rating, a turn, a mark) changes the photo where it is shown. It does not jump away in a list sorted
  by what was edited. It takes its new place when the list is next opened.
- Changes from elsewhere (a scan, an import, a removal) make the view read its loaded pages again, at most once a second and
  not while it is moving. The photo at the top stays where it is. If it is gone, the next one takes its place.
- There is no reload of the whole list any more, so a scan that changes something costs a few page reads, and not 18 minutes.

**5.6 Actions on the whole list.** Saving crops and cutting borders take every bordered photo of the list today, collected
from memory. They will take the photos counted when the dialog opened, written to a table as a job's own list, and work
through it in turns. A photo that gets borders while the dialog is open is not in it. This covers `STARTUP_PLAN` 6.0 for the
new grid. If 6.0 is built first, only its storage changes.

The grid has one current photo and no multi-selection. `MERGE_PLAN` adds one. For it this plan only fixes the form: picked
photos are links; "everything in this view" is the view's folder, filters and the moment, minus exceptions, and is turned
into a job's list when an action starts.

**5.7 The start.** The first page is read around the last file, before the folder tree and the totals. The library's start no
longer waits for a full list, because there is none. Progress texts remain for the first fill, sorting and searching.

## Phase 6. Leave one grid

**6.1 What goes:** `Catalog::list_grid`, `listed_grid` and `read_grid`, the list of `Entry` in `pg_client::grid::Grid` with
`held`, `swap_entries` and `position_of`, `show_list`'s copy of the list, the model's row numbers as `int`, and the start's
wait for the full list. `Entry` itself stays, for the photos near the view. The result lists of similar and Yandex searches
are small and keep their own models.

**6.2 What changes in other plans.** Not edited yet.

| Plan | Step | Becomes |
|---|---|---|
| `STARTUP_PLAN` | 6.1 first page, 6.5 full list (both its meanings) | This plan |
| | 6.2 saves at once, 6.4 progress | Follow from 5.7 |
| | 6.3 separate reader threads | 2.3 for pages. The filter counts' own thread stays there |
| | 6.0 the cut dialog | Stays, and should not wait for this plan |
| `BOUNDED_MEMORY_PLAN` | 7.4 `build_run`, 7.5 `refresh_run`, `crates/runs` | Dropped (G1) |
| | 7.6 exact layout of the whole list | Dropped (G2, G8, G9) |
| | 7.7 client grid, 7.8 to 7.10 the view | This plan, with their Qt findings |
| | 7.13 crops | 5.6 |
| | 7.17 range indexes | Dropped: the sort indexes serve it |
| | 7.1 change feed | Not needed by the grid. The web client may need it |
| | 7.2 filter counts, 7.11 tree, 7.12, 7.15, 7.16 | Stay there |
| `LIVE_SCAN_VIEW_PLAN` | 8 background grid list | 5.5 |
| | 6 and 7 readers and refresh | Looked at again after 2.3 and 5.5 |

**6.3 Measure** on the real catalog, and record here: the start to the first pictures, memory after an hour of use, a first
page in each sort, a jump, the first fill, and the longest wait of a rating during filing.

## Targets

On the user's library, first read from the drive.

| | Target | Why it is believable |
|---|---|---|
| Open any folder, in name order | 0.1 s | 18 ms measured for the page |
| Open any folder, in any other sort | 0.2 s | 101 ms most, plus 18 ms for the rows, measured by date |
| Scroll a page on | 20 ms | 2 ms and 14 ms, most, measured by date |
| Drag the scrollbar | 0.2 s to the photos there | 56 ms most by date. By name in huge folders calculated only |
| Memory for the list | A few MB, whatever the library | Nothing is kept per photo or folder, and only a few entries per range |
| A rating while photos are being filed | under 150 ms | To be shown in 0.3 |
| An import | No slower than without this plan | Measured at 4 million photos |

## Order of work

1. 0.1, on its own: it may be a fault in what is already built.
2. 0.2 to 0.5, in any order.
3. Phases 1, 2, 3 and 4. Each adds to the catalog and is tested there. The app does not use them yet.
4. Phase 5, in one switch, then Phase 6.

Until step 4 the app shows its list as today. If that wait is too long, `STARTUP_PLAN` 6.1 can still be built on 2.1 as a
stopgap; it would be thrown away.

## Tests

- **Same lists.** For random libraries, every sort, both directions, filters, folders and path rules: the pages put together
  equal a reference that reads all and sorts, going forward, backward and from a random place. The reference is today's
  `list_grid`, kept for the tests.
- **Filed rows are right.** After a random sequence of scans, edits, removals, moves, merges and stops, emptying the derived
  tables and filling them again gives the same rows, ranges and counts.
- **Every column a sort reads has its trigger.** Changing any of them takes the photo out.
- **Query plans.** No page sorts or scans a table. No index is made on a table that has rows.
- **Stops.** The first fill, filing and a split, each stopped at every turn, end the same.
- **During an import** nothing is filed but the photos the user edits, and filing starts once the import ends.
- **Photos waiting:** none, a few, and more than 100,000; in the folder and outside it.
- **Time zone:** date taken across both clock changes, and after the computer's zone changes.
- **Rows.** A stretch is the same from any starting photo. A change leaves the other stretches alone. No row ends short.
- **The view.** The held photo stays through a resize, a change above it, its own removal and a change of sort.
- **Memory.** The grid's own data is the same for 10 million made-up photos as for 10,000, but for the few entries per range.
- **The desktop:** keys at the edge of what is loaded, Reveal, the viewer through a change of the list, the scrollbar's drag.

## Alternatives rejected

| | Why not |
|---|---|
| A saved list on disk | G1 |
| Another database | It would also have to read 97 million rows to make the full list (`DATABASE.md`) |
| The full list over several connections | Faster, but still minutes, and still 8 GB |
| One index per sort over the whole library | Fast for the whole library only. A folder would sift millions of other photos |
| One index per sort and large folder | 3.3 times the space (measured on the folder sizes) |
| The sort values in the photo's own row (`links`) | It saves about 1.7 GB and was equally fast. But making an index on a full table reads the whole table and holds the one writer meanwhile, even if the index starts empty. The user's edits would wait or fail. It would also rewrite every photo's row |
| Preparing a sort at its first use | It saves disk for sorts never used, but large folders would wait minutes the first time (user, 2026-12-17: G11) |
| Dropping the indexes before a huge import and making them afterwards | The same wait, and no sort works meanwhile |
| Rows that break at each folder | Only makes sense in name order, and leaves gaps at the end of hundreds of thousands of folders |
| A scrollbar in pixels | The height of what was not read can only be guessed |

## Open questions for the user

| ID | Question | Recommended |
|---|---|---|
| Q1 | Do the new rows look right? | After 0.2 |
| Q2 | Files with two names (hard links) can have slightly different dates in each folder's listing. Today both sort by the file's newest. May each sort by its own? | Keep today's order: file the file's own values |

## Not checked

- Every sort but the date modified, on real data.
- Filing when the indexes do not fit in memory.
- A billion photos. An open sorted list keeps a few entries for each of its ranges: 956 ranges now, about 10,000 then. That
  is small, but it does grow with the library, so it bends G13, and the first page would take about ten times as long. Larger
  ranges, or a second level above them, are the ways out.
- A move of a very large folder. Today it already rewrites a row for every photo below it (`links.mid`), which this plan
  does not change.
- How the first fill reads the catalog best: name order reads it as slowly as today's list does, and id order is faster on
  the drive but files in a worse order.
- Two app instances on one catalog: the filing pass needs a lease as the other passes have.
- The web client: it needs the same pages, and its plan was not looked at.
