# Paged grid: show any folder, in any order, without reading the whole list

> Record: content as of commit `bce58b21`, 2026-12-21.
> [From the grid-load plan](#from-the-grid-load-plan) was added on 2026-12-21, at commit `22c088dd`.
> Nothing here is built but the import fix of 0.1. Figures are marked **measured** (a probe, a log or a query), **calculated** (from a measured
> figure), or **reasoned** (neither run nor reproduced).

**Goal.** Opening a folder shows its photos in well under a second, whatever its size and in every sort, and the app holds
in memory only what is near the screen. Today the grid reads every photo of the open folder first: 17.9 minutes and 8.4 GB
for the user's library of 97,672,357 photos (measured, 2026-12-17).

**How, in short.** The grid reads pages from indexes in the catalog. Name order has its index already. For the other sorts
the library is cut into ranges of about 100,000 photos, each range is kept sorted in a table per sort, and a folder's order
is the merge of its ranges. All sorts are prepared together in the background, once an import has finished and not during it.

## Status

A row changes state only when its evidence (a commit, a test or a log) is in the row.

| ID | Task | State | Evidence | Next |
|---|---|---|---|---|
| **Phase 0. Prove what is not proven** | | | | |
| 0.1 | Why the import probe ran at 15,000 files/s | Found, and fixed as schema 7. Not committed | [0.1](#phase-0-prove-what-is-not-proven): 12,000 to 15,000 files/s before, 32,000 after | Commit it |
| 0.2 | How the rows look with the new row rule | Accepted by the user, 2026-12-19 (Q1) | [0.2](#phase-0-prove-what-is-not-proven): the row heights of 48,000 real photos, and a page that draws both rules | — |
| 0.3 | The tables of Phase 1, filled and kept up | Measured on 3 million made-up photos | [0.3](#phase-0-prove-what-is-not-proven): a table per sort, filed in large batches, keeps turns short at 16 to 35 µs a photo | Not shown: tables that don't fit in memory, and small batches. Both are measured as 1.2 and 1.3 are built |
| 0.4 | Photos with equal values, and the sort by type | Measured on 3 million made-up photos | [0.4](#phase-0-prove-what-is-not-proven): the order is right in 60 of 60 folders, the first page within 0.16 s | — |
| 0.5 | Filters between common and rare | Measured on 3 million made-up photos, but for duplicates | [0.5](#phase-0-prove-what-is-not-proven): in name order within 75 ms, by date the cheaper way depends on the share kept | Duplicates, with 4.1 |
| **Phase 1. Ranges and sort rows (schema 8)** | | | | |
| 1.1 | The tables, made empty | Not started | — | — |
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
| G6 | SQLite stays. The wait comes from reading every row, which any engine would have to do | Accepted, 2026-12-19; `DATABASE.md` says the same |
| G7 | The sort values are in their own table, not in the photo's row (`links`) | Accepted, 2026-12-19; see [Alternatives](#alternatives-rejected) |
| G8 | The scrollbar stands for photo numbers, not pixels | Accepted, 2026-12-19 |
| G9 | Rows break at points the photos themselves choose, the same however the user got there | Accepted, 2026-12-19; 0.2 accepted |
| G10 | Photos with the same value stay in name order, as today, in both directions | Accepted, 2026-12-19 |
| G11 | Every sort is prepared, in the background, after importing finishes. None waits for its first use | User, 2026-12-17 |
| G12 | There is one grid. Small folders use the same code as the whole library | Accepted, 2026-12-19 |
| G13 | Nothing in memory grows with the number of photos or folders | Standing rule (`BOUNDED_MEMORY_PLAN` 1.2) |
| G14 | A photo the user rates stays where it is in a list sorted by rating, until the list is opened again | User, 2026-12-17 |
| G15 | Each sort has a table of its own, filed one sort after another, and not an index on one table | Accepted, 2026-12-19, from 0.3 |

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
real one does not. These ran before the fix of 0.1, which should take about 30 µs off each figure of the import column
(reasoned; not run again). What they say is the difference between the rows.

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

### From the grid-load plan

`GRID_LOAD_PLAN` shortens the whole-list grid's wait until this plan replaces it, and builds nothing more for it (its LD31). What it found
that this plan uses is here; its measurements are its M29 and M46.

- **One aspect for the rows and the cells (5.1).** The aspect a row's ends are chosen by must be the very value its cells are placed by,
  and the cursor's neighbours, and any copy a page or a worker carries: one aspect, defined once. With the aspect rounded to 32 bits on one
  side only, the cells of 24 million real photos were off the grid's width by up to 2 × 10⁻⁴ px, and today's rows differed in 1,687,210 of
  2,392,999 at 1,900 px: one end that the rounding moves moves every row after it (measured, M46). A stretch bounds that to itself, but
  a row chosen with one value and placed with another is still wrong (reasoned).
- **A lookup is judged when its answer comes (5.4, 5.7).** Reveal and the last file read the catalog for a place. Whether the photo may
  still be selected, and whether a Reveal says "not found", depend on what happened meanwhile: the user selected, scrolled, pressed a
  moving key or opened the viewer, or another list was opened. So the controller decides when the answer comes, and not when it asked. The
  start ends (`Started`) after the answer to its last ask, unless the user acts first: today the last file is selected before `Started`
  only by the order of the window's queue (read).
- **Reading the whole library (1.2).** Through eight connections with a read-ahead of 64 KiB, the whole real list in name order took
  102 s, against about 17 minutes on one connection (measured, M29). The pool and the read-ahead are built (`ListPool`,
  `pg_sqlite::read_ahead`).
- **A narrow read saves less from the drive than warm runs say.** Through that pool, cold, the link alone or with one sort value took 47
  to 71% of a whole read of the synthetic catalog; warm, 23 to 47% (measured, M46). Figures calculated from warm runs, such as 0.5's,
  overstate what reading fewer columns saves.
- **Ties are common in real values (G10, 0.4).** The first 24,003,365 photos in name order have 22,577,070 distinct modified times and
  1,211,040 sizes, about 20 photos a size (measured, M46).
- **Folders (1.2, 3.2).** 559,434 folders hold photos of their own: 438,994 fewer than 100, 1,942 more than 5,000, the largest 9,159,781
  (measured, M46).
- **A sort in memory (3.2).** `browse/read/sorted.rs` sorts a list read whole, on eight threads, by keys of 16 bytes: every key a whole
  number (`pg_query::key_sql`), ties in name order. It sorted 24 million made-up photos in 0.5 to 0.8 s, so 16,384 photos take a moment
  next to their read (calculated).

## The design

### Ranges

A range is a run of the library in name order: from one place (a folder and a name in it) up to the next range's place. It
starts at about 100,000 photos and is split at 200,000. A folder with everything below it is always a run of whole ranges,
plus a part of one at each end. A huge folder is cut into several ranges, so it is nothing special.

Two things are read through the ranges:

- **The other sorts.** Each range has its photos in order in the sort's table. The folder's order is the merge of its ranges.
- **Positions.** The number of photos before a range is a sum over the ranges before it, so "photo 48,000,000" is found
  without reading the photos before it.

### Tables

Names are provisional. All of them are derived: they can be emptied and filled again.

| Table | Holds |
|---|---|
| `sort_ranges` | A row per range: the folder and name it starts at, its number of photos, whether the first fill has filed it |
| `sort_rows` | A row per filed photo, by link: its range, its folder (`folder_id`), and the values: type, size, modified, created, taken, width, height, rating, duration, frames, verdict, border share. It says where a photo's entries are, so they can be taken out |
| `sort_size`, `sort_modified` and so on | One table per sort: an entry per photo, `(range, value, folder_id, link)`, which is its whole key (`WITHOUT ROWID`). For the sorts few photos have a value for, only those that have one |
| `sort_waiting` | The links changed since they were filed |
| `sort_counts` | For the scrollbar: sort, range, step of the value, number of photos |
| `sort_state` | For each sort, the last link id filed in it |

- **A table per sort, not an index on `sort_rows`** (G15). With indexes, a turn writes a few entries in each of ten trees, all
  over a range's pages, and the same pages are written again by the next turn. With tables, a turn puts many entries of one
  sort in order into neighbouring pages. The entries and their order are the same, and so is how they are read. 0.3 has the
  figures.
- A later version that adds a sort makes one empty table and fills it. The others stay as they are.
- **`folder_id`, not the merged folder's id (`mid`).** A moved folder keeps its `folder_id` but gets new `mid`s for itself
  and every folder below it (`tree.rs`, `rekey`), which would rewrite every entry below it.
- **A range's start names a folder by id,** not by a copied path, for the same reason (1.4).

### Filing

A photo is *filed* in a sort when its entry is in that sort's table. Until then it is *waiting* there.

- **New photos** need no mark. Link ids only go up (`AUTOINCREMENT`), so every id above the last one filed in a sort is
  waiting in it. An import writes nothing for this plan.
- **Changed photos** are taken out: a trigger takes the entry out of the sorts whose value changed, with the old value from
  `sort_rows`, and adds the link to `sort_waiting`. There is one way in and one way out, so an entry can't hold an old value.
- **The filing pass** runs in the background once scans and imports have finished. It takes a batch of photos, writes their
  `sort_rows`, and then files them in one sort after another, in short turns of one table each. It gives way to everything else.
- **A batch that is part way through** shows nowhere: a sort's mark moves only in the batch's last turn for that sort, with
  its counts, and a reader leaves out entries above the mark. They are waiting photos to it, and it gets them as such (3.3).
  After a stop the batch is filed again, over what is there.

### Where sorts differ

| Sorts | Table |
|---|---|
| Type, size, modified, created, megapixels, width, height, shape | Holds every photo |
| Rating, duration, frames (more than 1), verdict, borders | Holds only the photos that have a value, so it is small until many do. The rest follow in name order, as today |
| Date taken | Only the photos that have the date (2.4% of a sample of 180,000), merged with the modified table for the rest (3.5) |
| Name | None: `links_mn` serves it |

### What it costs

| | Cost for the user's library |
|---|---|
| Disk | about 20 GB, on top of 47.6 GB today: 4 GB for the values, 1.6 to 2 GB for each sort that holds every photo (calculated from 0.3) |
| Import | nothing measurable (measured at 4 million photos) |
| Filing after an import | 23 to 35 s per million photos, for all sorts together, in batches of 50,000 and more (measured in 0.3). The counts add 3 to 6 s |
| The first fill | about 31 minutes, in the background, once: 2 minutes to read what today's list reads, through the grid-load plan's pool (18 on one connection), 27 to file it and 2 to 3 for the counts and the creation date (calculated from 0.3 and [its M29](#from-the-grid-load-plan)). It writes each range's part of a table once and in order, so it should not depend on the tables fitting in memory (reasoned) |

## Phase 0. Prove what is not proven

Probes use a synthetic library, or the real catalog read-only. Scratch files go on D: and are deleted afterwards. The probes
are `crates/bench/examples/list_read_probe.rs` and the `add` mode of `first_import_probe.rs`. 0.3 to 0.5 are its `full-`
modes, on 3,015,000 made-up photos in 17,648 folders: 72 in 100 share eight common sizes in pixels, and the others each have
one of their own, which is harder than a real library. It fits in memory. The computer was up to twice as slow in some runs
as in others, so a figure is good to about that. A probe over the whole real library was judged too large (user, 2026-12-17).

**0.1 The import's speed. Found and fixed.** The import was slow since schema 5. A trigger on new links,
`scope_links_inserted`, looked up the library folder that a photo is under, and `folder_roots`, which answers that, was a view
that climbs the folder tree every time. Schema 7 makes `folder_roots` a table, kept by triggers on folders and library
folders, and gives a file's first link, which nearly all are, a short trigger of its own.

| First import of 1 million made-up files (measured, two runs each) | Files/s | CPU |
|---|---|---|
| Before | 14,960 and 11,825 | 67 and 82 s |
| After | 32,102 and 31,804 | 32 and 32 s |
| The build of 10 December, before schema 5 | 38,600 to 41,200 | — |
| After, with no such trigger at all | 31,000 to 33,000 | — |

So what the trigger still costs is lost in the noise. The rest of the way to the figure of 10 December is something else,
and not found.

**0.2 The rows. Judged by the user, accepted 2026-12-19 (Q1).** Both rules were drawn on the shapes of 48,000 real photos (a page to scroll through, not
in the repository). A row's height against the height asked for:

| | 98 rows in 100 | The extremes |
|---|---|---|
| Today | 0.75 to 1.00 | 0.50 to 1.00 |
| The new rule | 0.86 to 1.13 | 0.79 to 1.24 |

The new rows are closer to their height, but can be above it, which today's never are. Those above it, by up to 24%, show a
thumbnail a little larger than it was made, so slightly soft, unless thumbnails are made larger. Stretches have 468 photos on
average, 252 to 796 in the real shapes and up to 1,282 in made-up ones. If the rows fail, 5.1 is designed again; Phases 1 to 4
do not depend on it.

**0.3 The tables.** The plan had one table with an index per sort. That fails: with ranges of 100,000 and turns of 500 to
1,000 photos, a turn rewrites pages all over the range in every index. A turn of the first fill took up to a second. Larger
turns cost less a photo and hold the writer longer: a whole range a turn took 13 to 27 µs a photo, and 1.1 to 1.8 s a turn.
Smaller ranges are cheaper to fill (16 to 28 µs) but not for photos all over the library. So the same values were filed in a
table per sort: a batch of photos is sorted for each table in memory, and written in turns of 5,000 entries of one table.

| A photo, all sorts | One table with indexes | A table per sort | Its turns: half under, most |
|---|---|---|---|
| The first fill | 77 µs | 16 µs | 8 ms, 176 ms |
| 200,000 new photos in 10 places | 328 µs | 23 µs | 11 ms, 104 ms |
| 100,000 new photos in 100 places | 278 µs | 32 µs | 11 ms, 154 ms |
| 50,000 new photos all over the library | 404 µs | 35 µs | 11 ms, 316 ms |

- **What the comparison is.** The index side took 1,000 photos at a time for the fill and 500 for the rest, and kept the
  counts. The table side took a range at a time for the fill and all the new photos of a row of this table as one batch, and
  kept no counts. So the gain is from the large batches. Indexes get most of it too with turns that large, but then the turn
  is long. What a table per sort adds is that a large batch can be written in short turns.
- **Small batches were not measured.** A batch of a few hundred photos all over the library should cost about what the
  indexes do (reasoned).
- **Changed photos.** With tables, a new date cost 52 µs a photo in turns of 5,000 photos (most 425 ms), and 0.13 ms alone
  (most 1 ms). Only the date's table was written, as the design does. The index side took the whole row out and filed it
  again in all ten (1.1 ms in turns of 500, 2.7 ms alone), so the two can't be compared. About 500 changed photos a turn
  should stay under 50 ms (calculated).
- A table takes 14 to 21 bytes a photo, and the values 38. The counts take 1.7 bytes a photo with ranges of 100,000. They
  cost 0.5 to 1.5 µs a photo in the fill and 3 to 6 µs for new photos.
- 95 in 100 turns that file new photos stay under 20 to 57 ms. The longest are many times that, probably when SQLite folds
  its log into the file (reasoned).
- The creation date is not in the table-per-sort figures, as the made-up files have none: it adds about a tenth.
- Splitting a range was measured with indexes only: 247 µs a photo moved.
- **Not shown:** the cost when the tables are many times larger than memory. New photos of one folder land together, so it
  should matter only for photos all over the library (reasoned).

**0.4 Equal values.** Millions of photos share a type or a width, and G10 keeps them in name order. The rule works: go through
the ranges in order; in a range, take the folders that hold the value (from the sort's entries), in name order; in a folder,
walk its names and keep those that have the value. When the photos with the value are fewer than 1 in 20 of the folder's in
that range, look up and sort their own names instead. The first four pages equal today's order in 20 of 20 folders for each of
the three sorts, half of them downwards.

| ms: half under, most | Type | Width | Megapixels |
|---|---|---|---|
| First page, the whole library | 6, 7 | 17, 26 | 60, 86 |
| First page, 40 folders above 16,384 photos | 8, 74 | 17, 54 | 43, 160 |
| Next page in them | 6, 192 | 13, 85 | 33, 224 |
| Jump into the middle of a value | 48, 101 | 10, 49 | 9, 55 |

Without the second half of the rule, half the first pages of the whole library by megapixels took over 233 ms, against 60:
to place one photo, the names of a whole range were walked. Folders below 16,384 photos are not in the table, as 3.2 reads
them whole. Through the sort's entries they took up to 2.6 s by megapixels, with the rule too. A jump inside a type walks up to
half a range.

**0.5 Filters.** A filter on the size, which keeps the share given. By date means the newest 200.

| Keeps | Name order | By date, sifted | By date, collected |
|---|---|---|---|
| 1 in 10 | 59 ms | 0.3 s | 2.6 s |
| 1 in 100 | 31 ms | 0.9 s | 0.7 s |
| 1 in 1,000 | 69 ms | 2.1 s | 0.12 s |
| 1 in 10,000 | 34 ms | 4.1 s for 36 photos, given up | 0.07 s |
| 1 in 300,000 | 8 ms | 3.6 s for 1 photo, given up | 0.01 s |

- This is the faster of two runs. The other took up to 2.4 times as long by date.
- Sifting cost 9 to 20 µs a photo looked at, over 200,000 and more of them, and up to 44 over fewer. It depends on the share
  kept, not on the library's size. Collecting cost 9 to 30 µs a photo kept, over 30,000 and more, so it grows with the library.
- For the user's library the two meet at about 1 in 700: each then handles 140,000 photos, in 1.2 to 4.2 s (calculated). That
  is the worst first page by date, and longer when the rows come from the drive. It misses the target of 0.2 s, so the first
  matches are shown as they are found (4.1).
- In name order the filter's own entries say which folders hold a match, so it is fast at every share.
- Not measured: a filter that has no table of its own, several filters together, and duplicates.

## Phase 1. Ranges and sort rows

**1.1 Schema 8** (7 is the fix of 0.1). The tables, empty, and the triggers. It only adds, so it keeps no copy of the catalog
(`Migration::keeps_copy`) and takes moments on a full library. No existing table gets a column. The triggers on `links`
fire on `UPDATE` and `DELETE`, never on `INSERT`. Those on `files`, `analysis`, `ratings`, `verdicts` and the border tables
name only the columns a sort reads.

**1.2 The first fill.** A step of the Upgrade service (`upgrade.rs`), which also waits for scans and imports to finish. It
cuts the whole library into ranges first, mostly from the folders' own counts, and then files one range after another, each
as one batch, into one sort after another. The order of the ranges is free, so those of an open folder can go first (3.4).
Each range is marked when it is done in every sort, so a stop or a crash loses at most one range's work. Links made after the
fill began are above its mark and are filed normally. A photo changed before its range is reached is filed twice, with the
same result.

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
width and height, and steps that grow with the value for sizes. The filing pass adds a batch's counts for a sort in that
sort's last turn, and the trigger that takes a photo out subtracts its own. A range's own number is kept the same way.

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
are read through the sort's table as they are. The one or two at the ends are read whole and sifted by folder: at most 200,000
entries each, from that table alone. Photos with the same value are put in name order as 0.4 says. The photos without a value
follow in name order, skipping ranges whose count of them is zero. Types are gone through in alphabetical order, because the
stored codes are not alphabetical.

**3.2 Small folders.** Up to 16,384 photos, the folder is read and sorted in memory: about 50 ms by date (calculated from
2.8 µs a photo). This needs no filed photo, so every sort works at once in most folders. It is also needed: in a small part
of a range, finding the next value that the folder has took up to 2.6 s (measured in 0.4).

**3.3 Waiting photos.** In a larger folder, up to 100,000 waiting photos are sorted in memory and merged in. Above that, the
grid shows the filed ones and says "2,100,000 photos will be sorted after the import". In name order nothing is ever missing.

During a very long import this is the state of large folders in every sort but by name. Folders of up to 16,384 photos are
not affected (3.2).

**3.4 Before the first fill has ended.** A sort works in every folder whose ranges are filed, and in all small folders. In
another folder the grid keeps the order it has and says "Preparing the sorts: 40%", and that folder's ranges are filed next.
After the first fill no sort ever waits for this again.

**3.5 Date taken.** A photo without the date sorts by its modified time on the local clock. Stored, that value would be wrong
once the computer's time zone changes. So it is not stored: the photos with a date come from their own small table, the rest
from the modified table, turned into local time as they are read, and the two are merged. Each entry of the modified table
says whether its photo has a date, so that table alone is enough. When the clocks go back an hour repeats: the two sides of
the change are read as two streams.

## Phase 4. Filters

**4.1 The cheapest side.** In name order, the filter's own entries say which folders hold a match, and those are read. In
another order a filter can be read in two ways, and the counts say which is cheaper: the one that handles fewer photos (0.5).

- **Sift:** read pages in the sort's order and drop what does not match. Best when many photos match.
- **Collect:** start from the filter's own table, put the matches into a temporary table on disk in the sort's
  order, and page from there. Best when few match. A 5-star filter over the whole library found its 1,747 files in 0.07 s
  this way, against 5.7 s for the first page by sifting (measured).

| Filter | Collected from |
|---|---|
| Rating, verdict, fix mark, border marks | Their own tables, which hold only the marked files |
| Media type, extension, size, megapixels, modified, duration, borders | The sort's table |
| Date taken | Its own small table |
| Shape | The table of width over height |
| Import status | The index of pending files, and the failures |
| Duplicates | `hash_runs` and the pairs; still to be worked out |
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
  and 468 on average (measured in 0.2).
- A stretch is laid out as a whole, with its rows chosen together so that no row ends short: those with the least sum of
  log(height / height asked for)². Only the list's last row may end short.
- To place a photo, the photos around it are read until a start is found on each side.
- A photo added, removed or changed in shape moves only the rows of its own stretch, and of the next one when it was a start.
- A row's ends are chosen by the same aspect its cells are placed by, wherever either is done ([From the grid-load
  plan](#from-the-grid-load-plan)).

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
| Reveal, and the last file at the start | The file's place from its link, then the page around it. "Not found" only when the catalog says so. Both are judged when the answer comes, and the start ends after it unless the user acts first ([From the grid-load plan](#from-the-grid-load-plan)) |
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
| | 7.17 range indexes | Dropped: the sorts' tables serve it |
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
| A first page by date with a filter that keeps about 1 in 700 | 4 s, the first matches sooner | Calculated in 0.5: 1.2 to 4.2 s |
| A rating while photos are being filed | under 150 ms | 95 in 100 turns are under 60 ms (0.3). The longest took 316 ms, so 1.3 must keep the log short |
| An import | No slower than without this plan | Measured at 4 million photos |

## Order of work

1. 0.1, on its own: it is a fault in what is already built.
2. 0.2, judged and accepted by the user. 0.3 to 0.5 are measured.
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
| One table for all sorts, with an index for each | Short turns cost 5 to 14 times as much a photo, and large ones hold the writer for over a second (measured in 0.3) |
| Ranges of 3,000 to 20,000 photos | Cheaper to fill with indexes on one table. With a table per sort there should be little left to gain (reasoned), and an open list would merge 5 to 30 times as many ranges |
| The sort values in the photo's own row (`links`) | It saves about 1.7 GB and was equally fast. But making an index on a full table reads the whole table and holds the one writer meanwhile, even if the index starts empty. The user's edits would wait or fail. It would also rewrite every photo's row |
| Preparing a sort at its first use | It saves disk for sorts never used, but large folders would wait minutes the first time (user, 2026-12-17: G11) |
| Dropping the indexes before a huge import and making them afterwards | The same wait, and no sort works meanwhile |
| Rows that break at each folder | Only makes sense in name order, and leaves gaps at the end of hundreds of thousands of folders |
| A scrollbar in pixels | The height of what was not read can only be guessed |

## Questions for the user (answered 2026-12-19)

| ID | Question | Answer |
|---|---|---|
| Q1 | Do the new rows look right (0.2)? | Yes. The new row rule is accepted, including rows up to 24% above the height asked for |
| Q2 | Files with two names (hard links) can have slightly different dates in each folder's listing. Today both sort by the file's newest. May each sort by its own? | Keep today's order: each listing files the file's own values |

## Not checked

- Every sort but the date modified, on real data.
- Filing when the tables do not fit in memory, and filing small batches into a table per sort.
- Pages read from a table per sort. They were read from indexes with the same entries in the same order, so nothing should
  change (reasoned).
- A billion photos. An open sorted list keeps a few entries for each of its ranges: 956 ranges now, about 10,000 then. That
  is small, but it does grow with the library, so it bends G13, and the first page would take about ten times as long. Larger
  ranges, or a second level above them, are the ways out.
- A move of a very large folder. Today it already rewrites a row for every photo below it (`links.mid`), which this plan
  does not change.
- How the first fill reads the catalog best: name order reads it as slowly as today's list does, and id order is faster on
  the drive but files in a worse order. Through the grid-load plan's pool, name order read the whole real list in 102 s
  ([From the grid-load plan](#from-the-grid-load-plan)); id order was not tried that way.
- Two app instances on one catalog: the filing pass needs a lease as the other passes have.
- The web client: it needs the same pages, and its plan was not looked at.
