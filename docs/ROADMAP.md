# Roadmap

> Record: content as of commit `9d865b85`, 2026-12-23.

What is built next, in what order, and the rules that span several plans. The design and the status of a piece of work live in its plan. Where a plan
disagrees with this file, this file wins and the plan is corrected. None of the plans is corrected yet.

**Rule for every choice:** the most proper design. Churn and effort are no criterion.

The rules RM1 to RM52 are the owner's decisions; only the owner changes them. They say what holds when their stage is built; the State column under [Order](#order) says
what is built.

**Until stage 1 is built:**

- `pg-driver` runs detections that the settings have off, so it runs no job on the user's catalog;
- the reverse image search sends the photo's position;
- removing a library folder also gives up the changes not yet written into its files, and its question doesn't say so;
- a second border cut can destroy the leftover of a failed first one, which can be the only whole copy.

Contents:

- [Order](#order) and [gates](#gates)
- [Rules](#rules): [the project](#the-project), [the catalog](#the-catalog), [clients, lists and search](#clients-lists-and-search),
  [scans and the journal](#scans-and-the-journal), [a photo and its data](#a-photo-and-its-data), [reading files](#reading-files),
  [writing files](#writing-files), [video](#video)
- Stages: [1](#stage-1-protect-photos-and-the-catalog), [2](#stage-2-foundations), [3](#stage-3-paged-grid-catalog-side),
  [4](#stage-4-the-new-grid-in-the-window), [5](#stage-5-server-split-local-only), [6](#stage-6-import), [7](#stage-7-change-tracking), and
  [the hash and pair storage](#hash-and-pair-storage)
- [Alongside](#alongside), [Later](#later), [Cleaning up the plans](#cleaning-up-the-plans), [Open questions](#open-questions)

## Reading this file

| ID | Where it is defined |
|---|---|
| RM1 to RM52 | Here, under [Rules](#rules); RM14 under [Hash and pair storage](#hash-and-pair-storage) |
| C, D10 to D14, G1 to G6, L, O1 to O27, R, V, W, X | [FIRST_IMPORT_FOLLOWUPS_PLAN](plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md) |
| G13, G14 | [PAGED_GRID_PLAN](plans/PAGED_GRID_PLAN.md) |
| LD | [GRID_LOAD_PLAN](plans/GRID_LOAD_PLAN.md) |
| SEC | [SECURITY_FLOW_REVIEW](plans/SECURITY_FLOW_REVIEW.md) |
| "Item" 1 to 13 | [SECURITY_HARDENING_FIXES](plans/SECURITY_HARDENING_FIXES.md) |
| D1, A1 to A4, B1 to B6 | [CATALOG_SIZE_PLAN](plans/CATALOG_SIZE_PLAN.md) |
| Another ID | Its plan is named beside it. The web files use some O numbers twice, so their file is named too |

| Word | Meaning |
|---|---|
| File reference | The drive's own number for a file |
| ID | The catalog's number: a link ID names an entry in a folder, a file ID the picture (RM8) |
| Fingerprint | The hash of the file's bytes, made of the file as it is now. One made before a later change does not count |
| Pixel hash | The hash of the decoded pixels |
| Missing | The photo's drive is connected, its folder could be read, and the file is not there. On a drive that is away a photo is "not connected" |
| Locate | The user shows where a missing or not connected photo, folder or drive is now (RM28) |
| Renumbered drive | One that came back with another serial, after a format or a repair for example |
| Pairing | Deciding which new files are known photos that moved on their drive or were saved over (RM19). In the hash storage: finding duplicates |
| Complete scan | A scan of one library folder walked to its end, stopped and continued or not. A drive is scanned completely when each of its library folders is |
| Full scan | A complete scan that was not continued after a stop |
| Root | A library folder |
| Lane | The queue of work of one physical disk |
| Frontier | The folders that a stopped walk still has to list |
| Filing | Putting a photo into the sort tables of the paged grid |
| Preparation | What is done to a catalog before the app opens it: migrations and rebuilds |
| Journal | The change journal that NTFS keeps on each drive |
| Edit log | The app's own file beside the catalog, through which every edit of the user goes |
| WAL | SQLite's write-ahead log |
| Verdict | The user's choice to keep or to reject a photo |
| Cut, crop | A cut takes the borders off the original file; a crop saves a cropped copy |
| Placeholder | The small blurred preview kept in the catalog |
| Image key | The name of one version of a picture |
| The user's data | Ratings, verdicts, fix marks, border marks and turns, with those still waiting to be written into files |

## Order

| Stage | Outcome | Waits for | State |
|---|---|---|---|
| 1. Protect photos and the catalog | No crash, stop, damaged file or failed step loses a photo, a rating or the catalog | — | Not started |
| 2. Foundations | One process owns the catalog, one thread writes it, and a user's edit does not queue behind background work | 1 | Not started |
| 3. Paged grid, catalog side | The catalog gives any page of any folder in any sort and filter | 2, and the tables for hashes and pairs decided. Reading pages in name order can start before it | Not started |
| 4. The new grid in the window | Any folder opens at once, and the window's memory does not grow with the library | 3 | Not started |
| 5. Server split, local only | The server owns the catalog and the jobs, and the desktop is its client | 2, 4 | Not started |
| 6. Import | A stopped import goes on where it was, and a failure is tried again when its cause is gone | 2. Its shared decode waits until the hash storage is built and its tests on made-up data pass; its speed step waits for 3 | Not started |
| 7. Change tracking | Changes on disk are noticed without a full walk, and appear as they are found | 5, 6; the reread after a gap (RM18) also waits for the run of the hashes over E: | Not started |
| 8. Features | See [Later](#later) | Each states its own | Not started |

- The walk and the failures of stage 6 can move up to any point after stage 2. If they are built before stage 5, their stop and resume are tested again on
  the server.
- The new grid comes before the split. Otherwise the whole list, 7.8 GB (calculated), would have to be sent to the desktop, by code that the new grid then deletes.
- Code health runs beside all stages: see [Alongside](#alongside).
- A migration gets its number when it is built. Plans don't number migrations ahead of time.

**The user's catalog is converted twice,** after stage 2 and after stage 3, each time into a new file with the old one kept. Every other change to it only adds small tables, in
place, with a tested step in the app to go back:

1. Before any change to a catalog: the one opener, the refusal to convert the user's catalog (RM10a), the generator of large made-up catalogs, backup and restore.
2. Stage 1 adds small tables only, part by part. Each part is reviewed, tried on a test catalog and backed up before it reaches the user's catalog.
3. Stage 2 ends with the first conversion.
4. Stage 3 ends with the second and largest one. It also makes the tables for hashes, pairs, colours and the files' details, empty.
5. Stages 4 to 7 and the hash storage add small tables only.

### Gates

| Before this | This is done |
|---|---|
| E: gets its next full read | The hash and pair storage, the shared read and the list of what is taken from a file (RM33) are settled and built. Until then duplicates, borders, placeholders and every other background pass that reads originals stay off for that catalog. Thumbnails made for viewing go on. That unreadable preferences and `pg-driver` turn nothing on is among the first changes of stage 1 |
| Stage 2's scan tables are made | The scan design is written, and the test of RM27's finished folders has passed |
| Stage 2's messages are defined | The types they carry exist, and a short contract is written: names, change numbers, edit IDs, error codes, order, withdrawal |
| Stage 3 begins | The tables for hashes, pairs, main colours and the files' details (RM33) are decided. What B2 misses is measured first, since it decides one of them |
| Stage 5 begins | Its whole design is written. The test of RM42 is made before that design is finished |
| A stage is finished | Its review by RM40 is made, and what it found that endangers photos, ratings, the catalog, access or private data is fixed |
| The user's catalog is converted | The conversion is reviewed (RM40), and the user's data is backed up (RM20) |
| Something is first used that RM40 lists under "Before first use" | It is reviewed |
| A plan is deleted | See [Cleaning up the plans](#cleaning-up-the-plans) |

## Rules

### The project

- **RM1.** Work that is not a feature comes first. Near-duplicates and the web client come after it.
- **RM2.** The server is a process of its own, and the desktop is its client. The server is not hosted inside the desktop app.
- **RM4.** A finished plan is deleted once what is open or still in force has moved. Git keeps the text.
- **RM10b.** Flags, settings and preference files have no back-compat.
- **RM41.** The app may be given to others later, and that work waits for the owner's decision on a release. Until then no choice may block one. The app's
  licence is GPL-3.0-or-later, so parts under the GPL may be used. The licence file is added when the owner says so. Before a first release the licences of all
  bundled parts are checked, and FFmpeg is pinned to a build that may be distributed.
- **RM45.** The app has no memory caps. What it keeps must not grow with the library.

#### RM40. Security reviews

| When | What is reviewed |
|---|---|
| Stage 1, before each part is rewritten | The old code that changes photos |
| Stage 1, before a part reaches the user's catalog | That part |
| The end of every stage | What changed in the reviewed code |
| Before every conversion of the user's catalog | The conversion |
| Before first use | The helper processes (stage 1), the server on the real library (stage 5), the elevated helper (stage 7), network access (later: login, encryption and rights), error reports and crash dumps from any process, and every new feature that sends something out |

- **Few doors.** Only named modules may write or delete files, change the catalog or use the network. Stage 1 builds the lint: `just lint` refuses those calls elsewhere. The one
  helper for photo writes (stage 1) and the one writer (stage 2) are such doors. A text search is no substitute, since it misses code that writes through
  helper functions.
- **Read in full once:** those modules, the code that decides what they write or delete, the code that reads data from outside, and the code that sends data out.
- **After that, the changes:** each changed line with its whole function and direct callers. Purely mechanical changes are skipped.
- One data file records which version of each file was read. It is made at the start of stage 1.
- In the forks of the build, the owner's own changes are reviewed. SQLite runs outside the helper processes, so its fork is reviewed with the catalog.
- The reviewer is not the session that wrote the code, and each finding is checked against the code.
- What endangers photos, ratings, the catalog, access or private data is fixed before the stage ends. The rest becomes rows of `OPEN_ITEMS`. The repository is
  public and stays so, and a new weakness that others could exploit is kept outside it until it is fixed.
- The fuzz targets run weekly, apart from CI, where their results are private. This is also the fuzz run of `VALUE_PROVENANCE_PLAN` phase 8. Their inputs are kept, and are always
  generated, never the user's photos. From stage 1 they also decode whole pictures of every format, and videos.

### The catalog

- **RM15.** SQLite is the database engine.
- **RM35.** Counts are kept in one way, during a first import too. For stage 3's sort tables the filing adds the counts, and a trigger works only when a filed photo changes or
  goes. If these counts make imports noticeably slower, all of them are looked at together.

#### RM6. The writer

**Who writes**

- One thread is the only code that begins a write transaction on the catalog. It is in the process that owns the catalog: the desktop until stage 5, then the
  server. The code that opens connections keeps this rule, not every caller.
- Every other connection is opened read-only (`SQLITE_OPEN_READONLY`; `query_only` would also refuse temporary tables), except the checkpointer's. Checkpoints run
  on a thread and a connection of their own. The preparation and a rebuild write before the writer starts.
- The thumbnail cache, the search file and the file of a filtered list's matches are files of their own, each with its own writer. The preferences file keeps its
  own worker. The session is in the catalog, so the writer stores it.

**Order and bounds**

- The edit log is emptied first, in its order. Then work goes in classes: the filing of edited photos and the services, then jobs. After a bounded number of edits each class is
  served, so none starves. A write that removes or joins photos, such as a removal or the pairing, first applies the entries that wait for them, so it never overtakes an edit.
- No job waits for a write while it has a read open.
- What a write depends on is read again inside its transaction, and decided there.
- No transaction opens a file, waits for a drive, or does work that could be done before it. Each states its bound, in rows and in time.
- Some statements can't be cut: `CREATE INDEX`, `REINDEX`, dropping a large index or table, adding a check to a large table, and `VACUUM`. `VACUUM` holds the write lock throughout,
  needs the room twice, and the file shrinks only after older reads end. Everything else is done in pages.
- These grow with a folder or the library and must be cut: beginning, finishing and discarding a removal; a folder that moved with everything below it; finishing a scanned
  folder whose files are gone or replaced.
- New derived data is a table filled in batches, not an index built in one statement.

**The edit log**

- Every rating, verdict, mark and turn goes to the edit log first, and is flushed there before it is answered. That flush is the only one the user waits for.
- An entry names its format, the client and the edit's number, the catalog's ID, the photo (ID, place and file reference), its version and the value it replaces.
- It is compared with the catalog and the waiting entries, stored and answered under one lock.
- Entries that wait together share one commit, each with its client's number in it. They leave the log only when that commit is on disk, so none is lost or applied twice.
- A failure, as on a full drive, keeps the entry and the order. A refused entry, or one that panicked twice, is decided: its number and outcome are stored and the user is told. After a
  restore or a rebuild, an entry that does not match is listed for the user, and never applied by a guess.
- Every reader of the user's data, the backup included, takes the waiting entries in: the log first, then the catalog, skipping what the catalog already has. So what a crash leaves is
  seen from the first list on, also when the drive is full.
- An entry in a format that can't be read is kept and told, except a torn last line.
- An edit that can't be saved in the edit log, as on a full drive, is told at once, and the photo shows its old value again.
- The photo shows the edit at once, in every list it stands in. Which photos a filter takes, the order and the counts follow when the edit is applied. Adding or removing a folder waits, and says so.

**Answers and the end**

- A reply says what was committed and at which revision (RM9), so a read can tell whether it includes it. For an edit still in the log it says "waits". A caller that then changes a file
  or deletes something is answered only once the write is on disk.
- A write still waiting can be withdrawn; one that has begun is finished. A panic rolls back, answers its caller and leaves the writer running.
- The writer stops last. No accepted edit is dropped at the close.

#### RM7. The owner's lock

- One process owns a catalog. It holds an exclusive lock on a file of its own beside the catalog, from before the preparation until its last connection and every file beside the catalog
  are closed. If a thread hangs, the lock goes with the process. Its connections share that one hold.
- The lock is a new file. Neither `.live`, which every connection holds shared, nor `window.lock`, which lets the app go on when it can't be taken, can serve. `.live` is held beside it only
  to keep out builds from before the lock, and the app's own connections stop taking it.
- If the lock can't be taken, it is tried again for a few seconds, since the lock of a crashed holder is freed late. Then the catalog is not opened, and the message gives the reason.
- The holder is named from a second small file, by its process number and start time, since a locked file can't be read by others. A holder that is frozen or hangs in a read keeps the lock:
  the message says so, and how to end it. When another Windows user has the catalog open, in a folder shared on purpose, it says that. The system frees the lock when its holder ends.
- The folders the app makes for its data, backups and tokens are open to the user only. For an existing folder that the user chose, the app warns when others can write to it.
- The repo's own scripts that open a catalog take the lock too, or work on a copy. Other programs, such as a database viewer, can't be kept out: when one blocks the
  catalog, the app waits briefly and says so, and no accepted edit is lost.
- `pg-driver` takes it for every command that opens a catalog, `status` included, and so does a screenshot run. Commands that only read logs don't. From stage 5
  `pg-driver` asks the server, or needs it stopped.
- A second launch brings the open window forward, or waits for one that is closing.
- The lock holds within one operating system. That Windows and WSL don't see each other's locks is assumed, and stage 2 tries it.
- It makes these needless, and they are removed: the wait of up to 10 minutes for another instance's keys, the rechecks every 30 s that wait for another instance's lease, and the
  watcher for another process in `GUI_THREAD_PLAN`. The rechecks of a removal kept for an unfinished write, and after an error, stay. `two_instances.rs`, which wants two runs to succeed, is
  rewritten.

#### RM10. Migrations

Every catalog change is a migration, and the baseline is frozen.

**RM10a.**

- After a migration the layout is that of a new catalog: no column left unused, and nothing left to fill that the catalog itself can give, except the sort tables and the search file, whose
  filling shows its progress. Every table is `STRICT` and has its checks, `links`, `files` and `analysis` too.
- A small change is made in place, in one transaction with its version. Adding a plain column is quick at any size. Adding one with a check, dropping an index,
  dropping a column and filling a column all grow with the table.
- A change that rewrites a large table builds a new file beside the old one, in steps that a stop or a crash can continue. The old file's WAL is merged and WAL mode left first; then the file
  keeps its name and content until the swap. The manifest and the new file have names of their own, which an older build does not take for its own.
- It uses the rebuild's code, changed so that:
  - a row that breaks a constraint is repaired first, from the photo or a backup. The rest is listed, the first 100 on screen and all in a file; after asking, it is set apart in a file, and the
    migration goes on. Nothing is left out without asking;
  - every fact is carried, `folders.directory_id`, the row counters and the clients' numbers too, and only what the catalog can give is made again. A test compares the old and the new, table by
    table;
  - the old file is renamed only at the swap.
- File, link and folder IDs stay, and so does the catalog's ID (RM8), so the edit log, the search file and the clients still fit. After the swap the old file gets a new catalog ID, so that nothing
  made for the new one is applied to it.
- The user's data is backed up first (RM20), with the edits still in the edit log taken in, and the room is checked before anything is written. The old file is kept until the user deletes it.
- Going back is a step in the newer app: it lists the later changes and writes a backup in the older form for the older app. A user who just starts the older app gets no such list.
- Before a long migration a window says what is done, the time and the room it needs, with "Start" and "Quit". For the user's library the largest is estimated at 1 to 2 hours, in which the app
  can't be used; the preparing screen shows it. The server never starts one at logon.
- Large changes are combined into one run, also over several versions. The refusal to convert is the first piece built: the command that makes a test copy marks it, and a build refuses to
  convert an unmarked catalog until the stage, the part of stage 1 or the hash storage that the migration belongs to is finished. A point of a stage that needs the user's catalog is done after the conversion.
- The time is measured on a made-up catalog of the user's size first.
- A new version of the analysis that would read all photos again offers it, with its reason and its likely time. The old results are used until the new ones are made, and also if the user says
  no.

#### RM20. Backups and free space

**What a backup holds.** The user's data on every photo that has any, and on every photo whose file holds a rating the catalog doesn't, such as one the user cleared; the rating each file was last
known to hold, since the import otherwise takes an old rating from the file; saved views, library folders and settings; and writes that had begun. With each photo go its volume and path, file
reference, creation time, size, time and, where known, its fingerprint. A backup is a file of its own with its own version, so a later build can read it, and not a copy of the catalog. It takes
about 100 MB for a million photos, by a made-up backup. From stage 3 the files with turns have an index, so that a backup need not read all files to find them.

**When.** Once 24 hours have passed since the last, without waiting for the app to be idle; one that was missed is made at the next start. Before a migration, a restore, the removal of a library
folder, a Locate of more than one photo and the first MFT read that changes the catalog (RM51), none of which begins without a backup on the catalog's drive; the second disk may be away. Before a rebuild, where the catalog can be read: repairing a
damaged catalog does not depend on a backup, and before a restore one that can't be read is copied aside as a file instead. And when the user asks. One that equals the last is dropped.

**How many.** 7 daily, 4 weekly and 12 monthly. Older ones are deleted by the app, and the rule is shown in the settings. Those made by hand, or before a migration, restore, removal, Locate or MFT read, don't
count: they are listed apart and kept until the user deletes them. Each backup is read back once written, and one that fails does not count.

**When data is gone.** The app warns as soon as a rating or mark is gone without a recorded action of the user's, whatever the number. It is a question with "That is right" and "Compare and restore",
and no older backup is deleted until it is answered. This needs a record of the user's own clearings and removals since the last backup. An action of the user's that changes many photos can be undone.

**Where.** On the catalog's drive and on a second disk. The app proposes a folder on the other physical disk with the most room, and the user can change it. Another partition of the catalog's own disk
is no second disk, since both fail together, and the app says so when one is chosen. With only one disk, it says that where the folder is chosen. The second disk is known by its volume's serial too. If it is away, it is brought up to date when it is back.
A cloud or network folder can be a further copy; the user is told that it shows the names of folders and files to that service. A backup that keeps failing gives one lasting message: no good backup
since a date, and why. A second place that is behind is a line in the settings, and the same message after 30 days.

**Restore.**

- The edit log is emptied first. The state before the restore is backed up, so it can be undone. Writes that have begun are finished, and those not begun are dropped, since that backup has them. No
  edits are taken meanwhile, and the steps are stored, so a stopped restore goes on.
- The backup's value is put in place. For a photo the catalog knows, what its file was last known to hold stays the catalog's own; for one it doesn't know, the backup's is used.
- A turn is restored only if the picture is unchanged since the backup, since the turn may have been written into it. The others are listed.
- Data of a photo that was located (RM28) since the backup goes to the photo at its new place.
- A photo that the catalog doesn't have yet gets its data when a scan finds it on its own drive, by its file reference, or at its path with the same size and time. The rest are missing photos that the
  user can locate (RM28). Library folders brought back into a catalog without their photos are scanned as added ones, and what still waits is a line in the result.
- No old write is queued, but for a turn that waited and whose picture is unchanged.
- It shows which settings and folders change. Write-back and the detections come on only if the user confirms them there.
- The catalog's ID stays as long as no ID in the catalog can come to mean another thing.

**Free space.** 20 GB, or 5% on a drive smaller than 400 GB. A job starts only if its own need fits above that, and looks again while it runs. Below it, background jobs
pause, with one lasting message that names the drive, what is free and what is kept free, and go on by themselves when there is room. The user's edits go on. A backup may use the space that is kept
free, and writing what the user asked for into a photo needs only its own room on that drive. Every drive a job writes to counts, the catalog's also for SQLite's temporary files.

**The room on D:.** 370 GB are free (2026-12-23). Each step says how much is missing before it begins.

| Step, with both old catalogs kept | GB (calculated) |
|---|---|
| Stage 2's conversion | 48 |
| Stage 3's conversion | 65 to 73 |
| Stage 3's test on the copy, freed afterwards | 113 to 121 |
| The search file | 3 to 8 |
| Hashes, placeholders, borders and details | 28 to 38 |
| The thumbnail cache at its limit | 54 |
| Free afterwards, above the 20 GB floor | 130 to 153 |

Compacting needs twice the catalog's size and is refused until the old files are deleted.

#### RM48. Damage in the catalog

- Every page of the catalog has a checksum, which is checked each time the page is read from the file. SQLite's own add-on does it (`cksumvfs`, 8 bytes in each page of 4 KB, about 93 MB). It is not part of
  standard SQLite, and has to work together with the app's own file layer. It comes with the first conversion of the user's catalog (stage 2), which writes the file anew anyway, and every later new file has it too.
- What still stands only in the write-ahead log is not covered: a page gets its checksum when it is written into the catalog. A program that writes into the catalog without the add-on leaves pages that count as
  damaged.
- SQLite reports a wrong checksum as a read error (`SQLITE_IOERR_DATA`), and the app treats it as damage. SQLite then gives nothing of that page, so the repair (stage 1) reads with the check turned off: one wrong bit
  must not cost the other ratings on its page. What it takes from such a page is listed.
- No check of the whole catalog starts by itself, neither at a start nor on a schedule. The user starts one in the health panel. The app offers one after a power cut or a crash of Windows, and when a page is found
  damaged.
- A checksum finds damage and does not repair it. What can be made again is made from the photos; the user's data comes from a backup. It does not find what was already wrong when it was written, nor a write that the
  drive left out, so the full check stays SQLite's own.
- The daily backup reads all of the user's data, and so checks its pages. A backup that meets a damaged page has failed: the user is told, and no older backup is deleted until one succeeds again.
- The add-on is tested first with the write-ahead log, a checkpoint, a kill at each step and the app's file layer. If it fails, the rest of this rule holds without checksums.

### Clients, lists and search

- **RM3.** The web client reads the paged grid's pages and keeps no copy of a list. So it has no exact scrollbar and lays out no whole list.
- **RM34.** Thumbnails are JPEG, at the row height asked for, times the screen's scale. There is no set of fixed heights, for the desktop or for a web client.

#### RM8. Names

- A **place** says where a page starts, and holds when its photo is gone: the sort's value or none, the folder's key, the name's key, the exact name, the volume's serial,
  the file reference, and last the link's ID, which only parts what is otherwise equal. A sort by date also says which kind of date.
- A **link ID** names an entry: selection, details, path, Reveal, delete, rename, move.
- A **file ID** names the picture: thumbnails, ratings, verdicts, marks, turns, crops.
- IDs hold only within one catalog. A catalog that is made again, or in which an ID could come to mean another thing, gets a new catalog ID, and a client then drops its IDs. A migration
  and a restore of the user's data keep it. A row counter is carried into a rebuilt catalog, so no ID is given out again; only one near the greatest value, or one that can't be read, is lowered,
  with a new catalog ID.
- A command that destroys something names the ID, the file's version (size, time, content generation) and its place. When they no longer agree it is not carried out, and
  the user is asked again. A change the app made itself, such as writing a rating into the file, does not count as a difference.
- Other things: a folder by its path without the drive; a library folder by ID and path; a volume by its serial; a saved view by its text; a job and a notice by their IDs;
  a version of a picture by its image key.
- The session's last photo is kept by its place, and the file's identity and creation time.

#### RM9. Following changes

- The server has one counter that rises after each commit: the revision. The number of a kind of thing is the revision of the last commit that changed it: lists, tree, filter counts, library
  folders, preferences, saved views, notices, jobs, drives, similar-image search. With them go a value that is new at each server start, and the catalog's ID.
- A client that connects, sees another start, or sees a number it doesn't have, reads that thing again. It takes the number before it reads.
- For a list it reads its loaded pages together, in one state of the catalog, at most once a second and not while the view moves.
- A running count of a filter is finished before the next begins, and the next waits at least as long as the last took.
- A photo the user rated, turned or marked stays where it is until the list is opened again, also when it no longer passes the filter. The client it was edited in holds it
  there, and other clients follow the filter.
- A rejected photo stays too, dimmed. "Clear rejected" takes it out, and so does opening the list again, which F5 does. A photo that is deleted or moved away is not held.
- A passing notice is an event, and may be lost.
- A client takes a new ID at each start, numbers its edits from 1 and sends them in order. The last number of each client is stored with its edit in one transaction, with refusals and
  answers not yet confirmed, so a repeat is neither carried out twice nor answered wrongly. A client is forgotten when it says goodbye with every answer received, else 30 days after it was last seen,
  and never while an entry of its waits.
- A rating, a verdict or a mark also names the value it replaces. When another client changed it meanwhile, the second edit is not stored: its user sees both values and chooses, and until then the
  stored one holds. A value that only the import changed is replaced without a question. A client's own edits, one after the other, are no conflict. A turn is added to those before it, and names no
  value.
- **Long lists.** A list or a question that can hold thousands of entries comes in pages, with a number and a summary first, and with one answer for all or for a folder.
- The WebSocket carries the numbers (O27 of `WEB_CLIENT_TECH_DECISIONS`). The change numbers on `files` and `links`, which the scan reads, stay. Tombstones, delta sync,
  `files_log` and `log_horizon` go.

#### RM46. Where the user is told and asked

1. Before the library is open, one window serves every reason: what is wrong and what can be done.
2. What an edit or a drive waits for is shown at the photo or at the drive.
3. One list holds the questions, from stage 1, with its own number. An entry says what happened, what each answer does and what holds until then. It leaves when it is answered or its cause is
   gone, never by "Clear all" or with its folder. Beside it stands the list of missing photos, by folder, each with "Locate…" (RM28) and "Remove from the library". It needs no
   index: one seek in each folder finds them.
4. An offer (a scan, a larger journal, reading again, sending a crash dump) is a button at its thing and not a question. A no needs no memory.
5. The inbox tells once for each cause. A new cause is news: it shows briefly in the status bar and counts as unread. A number that only grows is no news.

   - **Cause.** A reason and a place, whichever step found it. The place is the library folder or, for a drive's problem, the drive itself and not its letter. An error the app has no code for has the system's
     number as its reason. Numbers, names, times and wording never count.
   - **When.** What the user did is answered at once and each time, also after a dismissal. A scan the user started says at its end how many of its new photos can't be opened. A full drive is told at once, and
     a file when its tries are over (RM12). A folder, a scan and the app's own work are told when their tries are over, or when one still fails 10 minutes after the first failure, restarts included.
   - **Harm is news each time:** a photo that may be damaged by an interrupted write, and one that opened before and no longer does. While the entry is unread, more of it only raises the number. A
     photo changed in the last 10 minutes is read again first. Photos that stop opening after an update of the app are a cause of their own, told once for each update.
   - **Gone** means that the work succeeded, that a check found nothing left, or that the work is no longer wanted: its setting is off, or its folder removed. A drive that is away or a list emptied for a new
     try is not that. A cause that is back within an hour is no news, except harm and what the user did.
   - **A dismissal** holds as long as its cause does, also after a restart. "No backup succeeds", "the catalog is damaged" and "work can't go on without the user" can only be marked as read while they hold.
   - **The list** has one entry for each reason, with a line for each folder or drive, and says how many came since the last look. What lasts comes before single events, which are news once, and goes by itself.
     What went right by itself is listed and is no news.
   - **A question** is news once and can only be answered. More of the same joins the open one. One that comes up while no window is open waits in the list or at the drive.
   - A failure stored without a reason is no news when it gets one, if its entry had been read or dismissed.
   - The 10 minutes and the hour are chosen, not measured.
6. From stage 5 the server uses the system's notifications, on Windows and on Linux, for these causes only. The message in the window stays the one that counts.

   | Cause | Only if |
   |---|---|
   | A photo may be damaged by an interrupted write, and the app can't repair it | At once |
   | Ratings or marks are gone without an action of the user's (RM20) | At once |
   | The catalog is damaged (RM48) | At once |
   | The catalog can't be opened, or needs a conversion that the user has to start | Still so after 5 minutes, and not because another Windows user has it open |
   | No backup succeeds | Attempts failed on 3 different days since the last good one, so a computer that was off doesn't count |
   | A drive is failing (RM12) | Its background work was stopped |
   | Work can't go on without the user: the catalog's drive is full, decoding is broken (RM26), or writing into photos has stopped | Still so after 1 hour |
   | The server keeps crashing | On its last restart, before it does anything else. It counts its crashes in a file of its own |

   - It is shown only while no window of the app is in front, once for each cause, and for a damaged photo again once the last message was read (point 5). It comes again after a week if the cause still holds and no
     window has been in front since: the only repeat of a cause that merely holds.
   - A click opens the window at the cause, and the notification is taken back when the cause is gone.
   - It may name the drive, and never a photo or a folder, since others may see the screen.
   - It is turned off in the system's settings, and the app has no switch of its own.
   - The 5 minutes, 3 days and 1 hour are chosen, not measured.

#### RM49. The programs

The user starts only `gallery.exe`. What has other tasks or other rights is a program of its own, so that a check can prove what it does not contain.

| Program | From | Does not contain |
|---|---|---|
| `gallery.exe`, the window | Now | — |
| The decoding helper (RM26) | Stage 1 | Qt, catalog code, network code |
| `gallery-server.exe`, the server | Stage 5 | Qt |
| The crash writer (RM52) | Stage 5 | Qt, catalog code, code for the internet |
| The elevated helper | Stage 7 | Qt, catalog code, network code |

- **One server for each catalog.** The window starts it from its own folder if none runs. Only the server of the usual data folder starts at logon. One that was not started at logon ends when its last window is closed
  and its work is done. If the window's folders or preferences file are not those the server was started with, the window says so and does not connect.
- **Build number.** The server has one, made from its code, the decoding helper's code, the messages it shares with the window, the libraries they load (FFmpeg) and the build settings. The window works only with the
  number it was built with. A change to the window alone keeps the number, and the server goes on.
- **If the numbers differ,** the window first asks whether its own server can open this catalog. If not, the running server stays, and the window says that it is an older version. If so, the old server ends as at any
  close and the new one starts, at most once for each start of a window. An import goes on afterwards. A scan starts again until stage 6 is built. A window that loses its server this way says so and does not take it
  back. A file that is missing or still does not match is told too.
- **A helper gives its build number** before it gets its first file or request. If a decoding helper's is wrong, only decoding stops: nothing is stored, no photo is marked as failed, edits go on, and the app asks for a
  restart. An elevated helper with a wrong one is not used.
- **Checks.** `deny.toml` and the crate layers cover each program. In the helpers and the crash writer the network calls of Rust's own library are refused too. The crash
  writer's library uses Windows' sockets for a connection inside the computer, and is the only one there that may.
- Every recipe that builds or runs the app makes all the programs that belong together. If a server runs from that folder, the recipe says so and does not kill it.

#### RM52. Error reports and crash dumps

The app can send errors and crash dumps to the owner's Sentry server. Nothing is sent without the user's yes.

- **The choice** is one for all programs and holds in all of them at once. It is open at first, then "Always send" or "Never", and can be changed in the settings. "Never" also deletes the dumps and stops new ones.
- **Crash dumps** are written unless the choice is "Never", and stay on the computer until the user says yes. The inbox has an entry for each program that crashed, with a button and no dialog that opens by itself (RM46). A
  photo that crashed its helper has the button at its own message, and one dump. The button says what a dump can hold: ratings, pieces of a photo, search data, and names of files and folders, also from outside the
  library. It offers "Send this one", "Always send" and "Never". In a build without a server address it opens the folder instead.
- **How long.** Each program keeps its newest 20. They are deleted once the server has accepted them, after 90 days, and by "Delete logs".
- **The crash writer** is a program of its own (RM49), one for the window and one for the server. It ends after its program and not with it, so it is not in the job that ends the app's other programs. It sees how its
  program ended. An error number of Windows (0xC0000000 and above, but not 0xC000013A, an end by Ctrl+C), or a panic that ended the program, gives an entry in the inbox and the log, also without a dump. An end by the user or
  with the Windows session is no crash. In a test on 2026-12-24 an access violation, a stack overflow, memory freed twice and C's `abort` reached the crash handler; Rust's `abort`, "fail fast" and an end from outside did not,
  but the error number of the first two could be read.
- **Helpers.** A decoding helper says on the connection it already has that it crashed, and the program that started it has the dump written. So the helper needs no further right, and can't ask for the dump of another
  program, which `minidumper` does not check on Windows. If that fails with its reduced rights (RM26), the crash is only noted. The elevated helper gets no dump, since it sees names from the whole drive (RM51); its crash is
  noted.
- **Windows' own reports.** No program of the app lets Windows report its crash to Microsoft, immediate aborts included.
- **At the start,** until the choice is read, 32 entries wait in memory. An error takes the place of a warning, the first errors are kept, and the rest are counted. Without a yes they are dropped.
- **Sending.** The app makes the reports with Sentry's data formats (`sentry-types`) and sends them with the HTTP library it already has, not with Sentry's complete library, which hides the server's answer and adds details of
  its own. They go only to the address built into the app, with no redirect followed, and wait when the server asks for it.
- **A test report** can be sent by a button once sending is allowed. It says whether the server accepted it, or why not. It does not test the dumps.
- **Libraries.** This adds about 30 on Windows, six of them last released in 2023 or before. They are accepted, with fixed versions. `just deny` also runs once a week, and fails at a security notice or at one that a library
  is abandoned; then the owner decides again.

#### RM11. The paged grid

- The paged grid is the only grid. It pages from SQLite's own indexes, and the scrollbar may be approximate. No list is saved to disk, except the few matches of a narrow filter, for as long as
  its view is open (stage 3).
- Still to be copied into `PAGED_GRID_PLAN`, before it is worked on: D29 and D30 of `BOUNDED_MEMORY_PLAN` with the Qt findings of its 7.7 to 7.10; the edits kept over a page until a read holds
  them (its 7.7); and from its 7.13 that a job refuses before it writes, and goes on after a stop in any order.
- Where 7.9 of `BOUNDED_MEMORY_PLAN` and `FOCUS_LEDGER` 5.10 differ on the first arrow key, the ledger holds.
- The folder, the sort and the last photo are saved right away, without waiting for a list, which stage 4 builds.

#### RM29. The order of names

- Names are shown in one order that ships with the app, close to Explorer's, in the grid, the tree and on every device. Digits count by their value, case is ignored, and an
  accented letter sits beside its base letter, by the general international rule and not a language's.
- The rules come from a library, not from the app: ICU4X, if a test shows that it makes sort keys that can be stored. Its version is pinned, and a new version is a
  migration.
- The order is for display. Which names are the same is decided by the drive's rules, by the upper-case key.
- Names that differ can have the same sort key, such as `1` and `01`. So the key of a path is built level by level: for each level the sort key, the upper-case key, and the exact spelling only for
  the second of two folders that differ by case in one parent (RM30). `Photos` on one drive and `photos` on another so share a key, and one index serves the order and the lookups, where a name found is
  compared exactly.
- The key is in the index only, unless a measurement asks for a column. It adds about 4 GB if keys are as short as names, and up to about 12 GB with a column too (calculated). The length of ICU4X's keys
  is measured first.
- The folders' keys change too, since the grid orders by folder first. A folder's key must stay the start of its subfolders' keys, and two different folders must never
  share one.
- Photos with the same sort key have a fixed order, so a page neither skips nor repeats one.
- It comes with stage 3's migration. Before that its size, its speed and its differences from Explorer are measured.

#### RM13. Search

**For every kind of search.**

- The window asks the server to search, and never names an engine, so each engine can be replaced.
- An answer is read in pages and never held whole. It gives link IDs for names and file IDs for what is in the picture, which the server turns into entries, so the filters by folder, rating and
  date work with every search.
- Every index is derived and can be made again. Embeddings cost much to compute, so they are kept in a file of their own that depends on no engine.
- One engine for all is not used: a part of a name, the nearest vectors and ranked text are different tasks.
- The vector engine is chosen by a test on the real embeddings before semantic search is built, from the candidates of section 6 of `DATABASE`. Only those whose memory
  does not grow with the library count. The embeddings of 98 million photos take about 226 GB (calculated) at 1152 dimensions in fp16.
- For captions and text in pictures, SQLite or tantivy is chosen when that feature is built.

**The file for names.**

- One derived SQLite file, with a table for each kind of text and its own writer and checkpoints. It is never attached to the catalog. Its long writes do not hold up an
  edit. Tags, albums and cameras are short lists in the catalog and are looked up there.
- **RM5.** FTS5 is turned on in the SQLite fork with this file, in stage 3. The fork takes it out of the list that starts with every connection, and only the search file's opener starts it, so a
  crafted catalog can't reach its code. The search file itself is never taken from a backup or another folder, and only the user can write to its folder (RM7); what is left of that risk is accepted.
- The names are put in lower case by the app's own rule before they are indexed, and so is the text looked for, since FTS5's rule differs.
- Text that few names hold goes through the index. For text that many hold, and for a single letter, the grid's pages are read and sifted. Text of two letters goes the way of `BOUNDED_MEMORY_PLAN`
  7.16, since FTS5 finds nothing for fewer than three. In a small folder the names are read directly.
- A folder name finds folders, shown in pages in a list of their own above the photos. It does not add the photos inside.
- While the file is being filled the app shows how far it is, and never shows a part of the result as all of it.
- It takes an estimated 3 to 8 GB at 98 million names. Its size, on names of real length, and its speed at full size are measured before the search is built into the grid.
- It is fed by the last link ID it holds, and by two tables in the catalog, of changed links and of changed folders.
- The feeder reads up to a state, makes one flushed commit in the catalog that writes something, and indexes only up to that state, so the file is never ahead of the catalog after a power loss. The
  thumbnail cache's mark works the same way. Changed links are deleted only once the mark is on disk, and only with the change number that was read, so a crash repeats work and loses none.
- It holds the catalog's ID, the version of its keys and its mark. If one of the first two differs, or its mark is above the catalog's, it is made again.
- The catalog's read is opened before the search file's. Every hit is checked against the catalog. Names not indexed yet are read directly up to a bound; above it the app shows how far the file is.

### Scans and the journal

#### RM44. Which drives

For now a library folder must be on a local NTFS drive on Windows, and on a local ext4 drive on Linux, where changes are not followed yet. Everything else, such as exFAT or a
network drive, is refused when the folder is added, with the reason. NTFS on Linux is refused too: its drivers write nothing to the journal, so the app on Windows would
miss what the app on Linux changed.

- A removable NTFS drive and a volume mounted in a folder are allowed. A RAID, iSCSI or Storage Spaces volume and a virtual disk are refused, as the code does already (D-L10 of
  `LANE_FORMATION_PLAN`).
- A folder that no longer passes is not scanned, says why, and none of its photos is marked missing.
- On Linux the type is taken from its name in `/proc/self/mountinfo`, since ext2 and ext3 share ext4's number. A drive that gives no UUID is refused, and never gets an identity made another way.
- Two connected drives with one serial, such as a cloned drive and its original, are told apart by their volumes' GUID paths. Neither is read or written until the user says which one is the
  library's. The answer is kept by GUID path, and the other drive is refused with the reason.
- The automated tests on Linux run on another file system behind a stated switch, which only a test can set.

#### RM38. No full rescan by itself

- From stage 7 on the journal keeps the library in step, live.
- The app never starts a full rescan by itself: not on a schedule, at a start, at a drive's return, after a gap, after a rebuild or for a doubt. It offers one, and the user starts it. These are no
  rescans: the first scan of an added folder, a stopped scan that goes on, and one that starts again because its resume was refused or its walk failed.
- **RM18.** When the journal has a gap, or there is none, the app says so and offers a scan. The drive is followed from there on, whether or not the user accepts. "Followed since" and "complete since"
  are two stored marks, and while a gap is open the journal does not count as a complete scan.
- When the user starts that scan, the files changed in the gap are read again, found by the change number that NTFS keeps in each file's record. Where those numbers can't help (the journal was deleted or
  made again, there was none, or the drive was used from Linux), all files are read again in the background: 1.5 to 3 days for E: at full speed (calculated). That can be paused or postponed and goes on
  after a stop, and the drive shows "not fully checked since" a date until it is done. A file without a fingerprint gets one, and every write of the app's stores the new one, turns and cuts included.
  Whether the change numbers serve is tested first on a scratch drive (`FSCTL_ENUM_USN_DATA` with `LowUsn` and `HighUsn`), after an overwritten journal, a deleted one and a change from Linux. It
  probably needs the elevated helper, and a scan that reads the MFT takes the numbers from that read (RM51). If the test fails, or the helper isn't allowed, the full reread follows every gap.
- A scan the user starts, the first one included, reads the MFT or walks, by RM51.
- The helper starts only for a scan the user asked for, or a change of a journal the user accepted.

#### RM37. Trust in a drive's journal

- The journal of any drive, detachable or not, is trusted when its ID is the same, the last position is still in it, and the last known record is unchanged. Else the app offers a scan.
- A folder looked at for a journal record may hold more changes than the journal explains, once the journal is read to its end. They are taken in. If a name was added,
  removed, renamed or given to another file, the app also offers a scan of the drive, and that stays a button at the folder. A size or date alone is no sign: a listing shows an old size for a file
  changed through its other name.
- Free space that changed without a new record is no sign either.
- Changes that leave no record, such as Linux's, a disk repair or a restored image, stay unseen until their folder is looked at or the user scans. This is accepted.

#### RM39. The size of a journal

A gap needs a server that was stopped for long, another user's session, a drive used on another computer, or a journal that was deleted or made again, since the server reads the journal live from logon
on. By one measurement 320 MB reached back 1 to 2 days on C:, D: and F: and 88 days on E:. A computer that is off writes none.

- The app does not ask ahead. With a gap whose cause is that the position was overwritten, it offers the scan and a larger journal together. Without a journal it offers to make one, of a fixed size
  from stage 7's design, and again at the next scan the user starts. A journal that is being deleted is waited for.
- A folder with a sound journal but no stored position has no gap, and no larger journal is offered for it. It "needs one scan before changes can be followed", in one message for all drives, which opens the
  library panel.
- It proposes four times the present size, says the space it takes, and lets the user choose another. Afterwards the size is read back. After a no it asks again only at the next gap. "Don't ask again"
  ends the offer of a larger journal on that drive, never the message about a gap.
- For the journal, elevation is asked for only then, and the consent is taken back in the settings. The app never makes a journal smaller and never deletes one, since other programs use it. If a larger
  journal gets a new ID, it is taken over once the old one is read to its end.
- The journal is always read to its end. Reading one of 320 MB took 2 to 16 s, without acting on it. The pass shows how far it is, goes on after a stop, and keeps its list of changed folders on disk.
  No estimate of its cost starts a walk in its place.
- Each drive's row says how far back its journal goes.

#### RM51. Reading the MFT

The MFT is the drive's own table of its files. The elevated helper (RM49) reads it whole, in place of a walk through the folders.

- **When.** A scan the user starts, the first one of an added folder included, reads the MFT if it has more folders to list than the drive's limit, and walks otherwise. The limit is the number of folders whose walk
  takes as long as the whole read with its sorting. The read always covers the drive's whole MFT, so each drive has a limit of its own, worked out from the size of its MFT and from times measured for its type. From
  the main read alone it is about 32,000 folders on E:, 1,500 on G: and 1,400 on F: (calculated). For a library folder that the catalog knows, the count is known. A new one is walked until that many folders have turned
  up, and what the walk stored stays. The folders of one drive share one read.
- **Time.** E:'s main read takes about 8 minutes, the listings of a walk about 2.4 hours (calculated). Storing the 97.6 million files of a first scan takes 25 to 30 minutes (from the import's logs); a later scan mostly
  compares.
- **Permission.** The app asks once, and the answer can be changed in the settings. After a no it does not ask again. If Windows asks too, an open window starts the helper, so that the question comes from it, and the
  scan walks until the user has answered. If Windows does not ask, the server starts the helper itself. A change of a journal is always asked separately (RM39).
- **The helper only reads.** It reads the next piece when the server asks for it, passes on what it holds, and writes no file. Before the first piece it has Windows write out the changes to the drive that wait in memory.
  The server sorts, with the user's own rights, and starts only if its temporary files have room (RM20): 10 to 20 GB for E: (calculated). Names from outside the library, and from folders the user may not open, never
  reach the catalog or a log, and the temporary files are deleted.
- **Pause and eject.** Pausing the scan or ejecting the drive ends the helper; the short waits of RM50 don't. After a pause a new helper goes on at the next piece, and the journal gives what changed since the read
  began. If the journal can't, or the server was restarted, the read starts over, and what was stored stays. A read that was stopped or failed marks nothing as missing.
- **Giving way.** RM50 holds, with its pieces of 1 MB. On a hard disk it is always one piece at a time, since two were no quicker on E:. Larger pieces are used only if stage 7's tests show that 1 MB is clearly slower.
- **Check of each read.** Before it is stored, 1,000 folders spread over the library, but at most every tenth, are listed and compared with it in both directions. Where a size or time differs, the open file decides, since
  a listing can be stale. What the journal shows as changed meanwhile is left out. After an error the read is dropped, the scan walks, and that drive's MFT is not read again until a new version of the app. An error in
  fewer than 3 of 1,000 folders can slip through; RM27 still looks up each file before it is marked as missing.
- **Change numbers.** The read takes along the change number of each file, for the scan after a gap (RM18).
- The 1,000 folders and the tenth are chosen, not measured.

#### RM43. Moves in the journal

- The same file reference under another name or folder on the same drive is a move, if the old name is gone and the library lists the new place. The photo keeps everything. In the Recycle Bin or
  outside the library it counts as deleted. A second name beside the old one is a hard link.
- A copy followed by a delete, on one drive or to another, is a new photo and a missing one. The user locates it (RM28). The app does not guess.
- A journal read to its end, with no gap open, counts as a complete scan of its drive for RM19 and RM27. It also clears the messages that a walk would, and updates the note on
  missing photos that kept their data, which opens their list (RM46).
- Read without elevation, the records hold no names. The new file is looked up on the drive, and the old one in the catalog.
- Windows' change notification is not used: a full buffer is thrown away, and it says nothing of the time the server was stopped. It reported each kind of move tested as two operations.

#### RM27. The scan's progress

- **What was seen (D12).** The catalog keeps which folders a scan has finished, and the links it expected there and did not find, in transactions of a bounded size.
  It keeps no mark for each file. The listing of a large folder is sorted on disk by the index's own key and walked beside the index in pages, so nothing is held in memory. A small test comes before the
  tables. It covers hard links, links that move during the scan, one very large folder, files the app itself adds to a finished folder, and the same result as the present sets.
- **What is missing.** A scan marks links missing only at the end of a complete one, since a file may turn up in another folder. Outside a scan, a file that a pass or the listing of one folder doesn't find is judged by RM12's row "not found". After any scan, each file about to be marked is first looked up at its
  place, and by its file reference where the drive can be asked (not ext4), in the order of the references and in steps. A folder looked up first settles all its files. Missing is never final: a photo found later by its reference has everything back.
  So on ext4 a photo moved into a finished folder while the scan was stopped can be missing until the next scan.
  A known folder neither finished nor skipped, and under no skipped one, is gone with all below it.
- **Resume (D11).** A stopped scan goes on by itself, under its own number. The folders it had not finished are listed again, and so are those listed ahead and not written.
  - A turned photo, a Retry or a new library folder does not stop a scan. A crop or a cut only pauses it.
  - While a scan runs or waits, its row shows how far it is and no other is offered. The button reads "Start again" and says what is given up. A scan whose drive or library folder is not the same any
    more starts fresh.
  - Changes made in finished folders while the app was closed are found by the journal pass (stage 7), and before that by the next full scan.
- **Listing ahead (D10).** The listings wait in a file on disk of a bounded size, in stage 6, after the checkpointer and the bounded writes it depends on. Its size is
  measured first: a larger one keeps the workers busy, but more is listed again after a restart.
- **First scan (D14).** The shortcuts apply to a library folder only when the catalog knows no file on any drive it spans, and after W15, so that a wrong guess costs only
  time. Leaving the indexes out needs an empty catalog, or a first scan that goes on after a stop and whose files are the catalog's only ones.

#### RM30. Names that differ only by case

NTFS can hold `Photos` and `photos` side by side, in a folder set to tell case apart. They are two entries.

- The parent's listing decides. One spelling in it is one entry, whatever its spelling and its file reference, since a folder deleted and made again gets a new one. Both in it are two
  entries, matched to those the catalog has by spelling and file reference together, then by reference, then by spelling.
- NTFS usually lists the two next to each other, and the scan checks that order. A large folder is read in pieces: the last folder name of a piece is held until the next is read. On other file systems the
  listing is read to its end first, and only the folder names are held. If the parent can't be read to its end, its entries stay as they are.
- For a library folder the parent's names are read once when it is added. If that is refused, the spelling the system reports counts.
- The same folder on two drives stays one entry in the tree. If one drive has both spellings, the other drive's folder joins the one spelled the same, or else the first by the exact bytes of the name.
- `a.jpg` and `A.jpg` in one folder are two photos. Such names can also stand in an ordinary folder, where a path opens only one of them. So the one opener of originals compares the opened file's
  drive and reference, for reads too. If they differ, RM47's table decides, and the photo is opened by its reference only if it is still a photo in the library.
- Every place that compares folders uses one rule: library folders, skipped folders, removals, lookups. More than 20 source files use the keys that ignore case.
- After the change the app offers a scan, and says that some photos may have a wrong path; the folder's row shows it until then. The scan finds them, and their failures are tried again. Ratings stay,
  since a photo is known by its file reference.
- It is built with stage 2's scan tables, since what RM27 keeps for a finished folder goes wrong when two folders share an entry.

#### RM16. Cloud files

A photo in a cloud folder is an ordinary photo when it is fully on this computer. Only an online-only file is left alone: no pass, view or edit reads its content. A known
photo that goes online-only keeps its row, rating and cached thumbnail, with a badge of its own, not the cloud with a slash of a drive that is away.

- The tag tells a cloud entry from a link, and the attributes whether it is online-only. Every process that lists or opens files asks Windows to show it the placeholders, since Windows may hide them.
- The scan enters cloud folders, and a folder inside one can be a library folder. After a listing that may be partial, nothing is marked missing.
- The catalog marks such a photo "online-only", apart from "not imported yet", from the listing. The file counts as seen, so it is never marked missing.
- Every read and write of an original goes through one opener. It lists that one name again, then opens the file and checks its attributes (`OFFLINE`, `RECALL_ON_DATA_ACCESS`; `RECALL_ON_OPEN` shows only in listings). A rating, turn or other edit of an online-only photo waits,
  uncounted, and the photo's "waiting" line says why.
- **RM24.** Opening an online-only photo never downloads it, nor its neighbours. The viewer shows its cached thumbnail, else the blurred preview from the catalog, else a cloud
  tile, with the badge and "Download" with the size. When the size or date changed online, the picture is marked as an older version.
- The thumbnails of online-only photos can't be made again. They are outside the cache's limit, the settings show their size, and they are carried over when the cache starts over. New ones stop only at the
  room kept free on the drive (RM20), and the user is told.
- **Downloads** start only when the user asks, for one photo or a selection. The total is shown first and checked against the room to keep on that drive (RM20). They run on a
  thread of their own, with progress, piece by piece where the provider allows it, and a cancel closes the file. After a restart the app offers to go on, and does not by itself. After a no, "Download"
  stays at the photo.
- A finished download is imported at once, and its waiting changes are made. Windows may take the local copy away again when it needs room: the badge returns, and the user's data
  stays. Neither counts as a changed photo: size and date are compared first, then the attributes are read again, not the content. Which records a download leaves in the journal is tested with a real cloud
  folder. A download by another program is noticed when the photo is opened, or by a later scan.
- An action other than an edit that needs the whole file says how many of the photos are online-only, and offers to download them first. No internet, downloads blocked for the app in Windows
  ("Automatic file downloads") and too little room each have their own message.

### A photo and its data

- **RM17.** When a file is replaced by another with the same name, its rating, verdict and fix mark stay. A different photo saved under the same name inherits all three. So if a photo
  went to another drive, or was copied and deleted, and another file took its place before the next scan, the old photo counts as saved over and is not missing. A move on its own drive is known (RM19, step 3).

#### RM47. A photo is known by its drive and its number

A photo is its drive together with its file reference on that drive, never its path alone. Two drives can use the same number, and a library folder can lead to another drive: one mounted inside it, or a link that is
followed.

What stands at the photo's path decides, wherever the app opens an original: to show it, in background work, and to write.

| At the path | What is done |
|---|---|
| The same drive and the same number | The file is opened or written |
| The same drive, another number | That one name is settled first by RM19: saved over, moved or new. Then the work goes on. Many programs save by making a new file, so this is common. Only after that is a photo opened by its number (RM30) |
| Another drive | The file is another photo, also with the same size and time. It is left alone, and for this photo the next row holds |
| Nothing | If the photo's own drive is not connected, the photo isn't either. If it is, also under another letter or folder, RM12's row "not found" holds. Its changes wait until it is found |

- Drive and number are asked from the opened file, not from the path, each time a write opens the photo: for ExifTool's copy and again for the change itself.
- "Connected" and "missing" follow the photo's own drive, not its folder's. A scan marks a photo missing only if that drive is connected when the photo is marked, and the file is then not at its place
  either (RM27). So a drive that was away for part of the scan costs nothing, and the scan keeps no record of it. This holds for whole folders and for retries too. When the drive is back at the same folder, its photos
  are there again without a scan.
- A photo is saved over only by a file on the same drive.
- A write that had begun waits for the photo's own drive, and its temp is looked for there. The copy is not taken for lost because another drive stands at the path.

#### RM19. New files and known photos

A scan never parts a photo from its data, and never gives it to another by a guess. A new file becomes a photo at once.

**A file at a known photo's place,** on the photo's own drive (RM47). The first that fits decides:

1. The file is another known photo, missing or not, by its file reference: that photo moved here with its data. The one that was here is missing and keeps its own.
2. It has the last known size and time of the photo that was here, and no differing fingerprint: it is the same photo, put back. It keeps everything.
3. The old file is looked up by its file reference. If it now has a photo's name that the catalog did not have, and the new file doesn't have the old one's creation time, the old photo moved with its data
   and the file here is a new photo. On ext4, where a new file doesn't get the old one's creation time, an old file still in the same folder counts as a backup, so step 4 holds.
4. Else the photo was saved over. The file here gets the rating, the verdict and the fix mark, as a copy where the old file still exists: a backup by renaming, in any folder, or another hard link.
   A rating that waits stays queued.

- Only the photo that was present until this scan can be saved over, or one deleted at most 10 s before, for programs that save by deleting and writing again. The 10 s are an estimate and are tested
  first. A later file with a deleted photo's name is a new photo, and the deleted one's data stays in the list of missing photos.
- A name that the drive takes for the same counts too. When the catalog has both spellings, the exact one goes first.
- With hard links the name counts, not only the file. A photo that loses one of its names is not missing.
- A move is only to a place where the library lists the file. In the Recycle Bin, outside the library, or under a name that is no photo's, such as `.bak`, the old file does not take the data along: the photo was
  saved over if another file is at its place, and is missing if none is.
- A file that the app itself makes, such as a saved copy, is always a new photo. Its record (RM23) is kept until a scan has seen it, and from stage 7 the table of the app's own writes tells.
- When the app writes into a photo, it stores the new size and time, so its own writes don't stop a match.
- Where a drive can't open a file by its reference (ext4), the new file counts as saved over, and the old file's reference, size and time are kept with it. If a later scan finds that file elsewhere, it
  gets the data, and what the new file only inherited, and nobody has set since, is taken back.
- On NTFS the file reference alone says that it is the same file, since it also counts how often the number was used. On ext4 it is another file if its size and modified time differ and its place does.

**Which rating counts.** A new rating in the file replaces the user's. "New" means different from what the file was last known to hold, and that value is kept when the file is saved over, so every way of
saving gives the same answer.

- If the user's rating still waits to be written, both changed, and the user is asked.
- If the file is an older copy put back, with a modified time before the last known one, the user's rating stays.
- An explicit "no rating" (0) clears the user's. A missing rating does not.
- While nothing was ever known of the file's rating, as for a photo rated before its first import, the file's is stored as known and does not replace the user's.

**When two entries become one** (RM28):

- The user's data goes to the entry at the file's place, with the changes that wait. What the user set on that entry wins. The catalog stores that the user set or cleared a value, since comparing can't tell,
  and a cleared rating counts as data. What a file got from its place, or from the import, is not set by the user.
- An old "none" counts only if the old file had been read. A failed analysis does not count as read.
- Place, identity and what is known of the file stay the new entry's. If its file holds another rating than the one shown, a write is queued when write-back is on.
- Turns given on the new entry, written or not (`turns_queued` is not 0), replace the old one's.
- Rows that were parted earlier are never joined by themselves. The old one is in the list of missing photos.

**Turns and border marks belong to the picture.** They stay while it is the same: equal bytes; or an equal pixel hash and orientation; or, where neither is known, equal dimensions and orientation. If the
picture changed, the app says which photos lost marks.

- A turn names the picture it was asked on. If another program has changed that picture since, a turn that waits is not made: the user sees the picture as it is now and is asked. A turn asked after the
  change renews the stored picture.
- A turn obeys the setting for write-back as a rating does, and waits in the catalog.

#### RM28. Locate

The app does not guess where a photo went. A missing photo keeps its data, and the user shows where it is now.

- "Locate…" stands at a photo, a folder, a library folder and a drive, missing or not connected. For a drive that was replaced, or came back with another serial, it is the way too. For anything else than a library folder or a drive, a new path outside the library folders is offered to be added first.
- If a library folder or a drive is still on the same drive, under another letter or folder, only its path changes. On another drive, or on one with a new serial, each photo is looked for and takes the drive and the
  file reference of the file found. The old numbers are never kept for the new drive, where they can belong to other photos. A photo that isn't found keeps its old drive and stays "not connected".
- Below a folder or a drive, each photo that is missing or not connected is looked for at the same path and name, by RM19's rule for a name that differs only by case. The counts are shown before anything changes: found, not found, different. "Different" means another size, or two
  fingerprints that differ; those are left out unless the user includes them.
- If the catalog doesn't know the file there yet, the old entry gets the new place and keeps everything. If it does, the two become one (RM19), the entry there keeps its ID, and the old one goes. A whole folder
  can be located at its own place, which joins rows that were parted earlier.
- For more than one photo a backup is made first (RM20), which is the way back. The work runs in steps that a stop can continue.
- The code's own matching of file references across drives goes.

#### RM21. Removing a library folder

The user's data on its photos is deleted, after a question that says so. No photo file is deleted.

- The question opens at once and fills in its counts: how many ratings, verdicts, fix marks, border marks and turns are deleted; how many of the ratings are in the files too, and so come back if the folder is
  added again; how many changes are not written into the files yet. It says that no photo file is deleted, and names the backup made just before (RM20) as the way back.
- If changes wait and the drive is connected, the answers are "Write them first, then remove", "Remove without writing" and "Cancel"; else the last two. A write that has begun is finished first, and a cut
  that waits counts as a change.
- A begun write on a drive that is away doesn't hold the removal up. The temp's place, name and hash are kept in a table of their own, and it is never deleted for the removal: when the drive is back it is a
  leftover that the user settles (RM23). The question says so.
- For a folder that is missing or not connected, the question points to "Locate", since removing it and adding the new one loses the data.
- A photo that is also in another library folder keeps everything.
- If the folder is added again, its photos are new ones.
- An unticked choice, "Also delete them from the backups", says that there is then no way back. Only that data is taken out of each backup, old catalogs that hold it are offered for deletion, and a backup disk
  that is away is done when it is back.

**Logs** hold the names of folders and files, and never a rating or a mark. "Delete logs" is a button of its own in the settings, which says so, and that it deletes the crash dumps too (RM52). They are deleted by age alone, after 90 days, and a long run is
split into several files, so that this holds for the server too.

### Reading files

#### RM12. Retries

One rule for every pass that reads files. A retry waits for its cause to be gone, and a timer is only the fallback; this also holds for a cause added later. After a failure the place is asked first (is the
drive there, the folder, the file), and the error's code second, since one code can mean a deleted file or a drive that is gone. A file that waits is stored as waiting, so a lane's list and its total agree.

| Cause | What is done | What ends the wait |
|---|---|---|
| The photo's own drive (RM47) is away or locked | Nothing is counted | The drive's return |
| The drive does not answer: a read never returns | Nothing is counted, and only that drive's work waits (RM36) | The drive's answer, or its return |
| The file is online-only | Nothing is counted | Its attributes, asked again when its folder is checked or the user opens it |
| The file is not found | It is looked up by its file reference. If it is found where the library lists it, it moved there; elsewhere it counts as deleted. If another file of the same drive is at its place, RM19 decides. If neither is on the drive, it is marked missing at once, since the next scan can be far away | — |
| The same, where the drive can't be asked by reference (ext4) | Its folder is listed, once a round and without its subfolders | The next complete scan marks it missing |
| Another program holds the file, or it changed while it was read | Not a failure | A wait of 10 s that doubles up to 1 hour, without end, since no event tells of it |
| Access is refused, or the file is read-only for a write | Stored, with its reason | A look once a day, or the user asks. Access given back changes neither the file's size nor its date |
| The drive is there and can't read the file, or the error is unknown | Three tries: at once, 1 minute after the first and 10 minutes after the second, then stored | The file changes, or the user asks |
| The drive is failing: 20 of its last 1,000 files can't be read, or 1,000 since the work last began or was continued | Background work on it stops, and the user is asked | The user continues. The 20 then no longer count, and it asks again after 1,000 more files that can't be read |
| The file does not decode, made a decoder panic, or crashed or hung two helpers (RM26) | Stored at once | The file or the decoder changes, or the user asks |
| A folder in a walk could not be read | The folder is stored | That folder is listed again, after 1 minute, doubling up to 1 day |
| A walk failed | The library folder is queued again. From stage 6 on it goes on from where it stopped | A growing wait |
| The disk is full | The work stops, and says so | Room on the disk, looked at every minute |
| The catalog, the cache, memory or a worker failed | The round fails, and no file is blamed | The round's own wait |

- The size and time are asked from the open file before and after the read. If those two differ, the file changed while it was read. If they agree but the scan's are older, the open file's are stored with the
  result.
- The tries, the due time and a drive's stop are stored, so a restart resets none of them. The lane's idle wait takes the earliest due time. No wait is longer than its greatest length,
  so a clock that was changed holds nothing back.
- Held and refused files are looked at one for each folder first, and the others only when that one opens. A folder whose files are all refused is one entry with a count.
- A failing drive has two limits: 20 of the last 1,000 stops one that fails often, and 1,000 in all stops one that fails 1 file in 200, which the first misses. The question says how many failed out of how many,
  and whether in one folder or all over; in the second case it advises to copy the photos to another drive first. The answers are "Go on" and "Leave it stopped".
- A drive's stop is for background work only. Photos can still be opened, and ratings wait in the catalog to be written. A sound drive with one damaged spot can be stopped too, so the
  user can continue.
- Every entry has its reason and a Retry, and one Retry does all.
- The limits are in one place in the code. Those of a failing drive come from a simulation, not from a real one.
- Read failures stored earlier as permanent are queued again once.
- The marks "for this run" of `LANE_TOTALS_PLAN` go. The write queue keeps its own counts, as stage 1 changes them.

#### RM36. Drives that do not answer

- At most three probes run without an answer on one volume, each on a thread of its own. The other folders wait their turn, so one folder that hangs does not hold the rest.
- After 10 s without an answer the folder shows "Waiting for its drive to answer". A late answer still counts, unless a newer probe took its place. A drive has one state, in one wording: not connected, locked or
  unreadable, not answering, stopped after errors.
- A running probe is kept when its folder is removed, and used when the folder is added again.
- When the drive is connected again, the count of three starts anew. Retry allows one more probe, and so does a timer: after 10 minutes, doubling up to once a day.
- Before any of these three starts a new probe, the stuck ones are cancelled (`CancelSynchronousIo`). A cancel that comes between two calls does nothing, so the probe is marked, makes no further call, and the
  cancel is repeated for a few seconds. Whether a faulty drive obeys is not known. On Linux only the limit holds.
- When three are stuck and can't be cancelled, the app says that the drive does not answer, and that connecting it again or restarting the computer may help.
- Tests: many folders at once on a dead drive, one folder that hangs, several reconnections, and a cancel between two calls. The test that a blocked folder is not asked again changes:
  after a reconnection it is.

#### RM50. Background work gives way

Background work uses what the window leaves it, not a fixed share. The window here is every client, later the phone too.

- **Order.** First what the user sees, then photos loaded ahead, then what the user started (a turn, a crop, a cut), then imports, scans and the other passes, also those the user started. Only the first two hold
  background work back.
- **Drive.** While the window waits for a drive, background work starts nothing new there: no read, no write and no folder listing. It reads in pieces of at most 1 MB and also stops between pieces, in the helpers too. A
  write into a photo that has begun is always finished. The catalog's own writes follow RM6.
- **Hard disks.** For 10 seconds after the window last read from one, and while a video plays from it, all background work together does one thing at a time there. A drive of unknown type counts as a hard disk.
- **Processor.** Background work has a lower priority, in the helpers too. Stage 6 measures on a quiet computer whether that is enough. If it is not, background work also starts no new file while a picture for the screen
  is decoded.
- **Limit.** One wait of the window holds background work back for at most 2 seconds. After that it goes on, one thing at a time. So a read that hangs, or a very large file, does not stop it.
- These pauses don't change the number of reads that was learned for the drive, and never count as a hang or a failure (RM12, RM26, RM36).
- The import's row says why it is slower, beside its rate and the time left. The inbox gets no message.
- **Other programs.** Their use of a drive can be seen without administrator rights. If stage 6's test shows that the app can tell it from its own, the rule for hard disks holds for them too. For the processor they have
  the lower priority only, and the user can pause the import in its row.
- The 10 seconds, 2 seconds and 1 MB are chosen, not measured.

#### RM26. Decoding in helper processes

Files from outside are decoded in helper processes, never in the app or the server, so a decoder that crashes or hangs ends only its helper. Video playback stays in the app until the app's
own player replaces Qt's (RM42).

- This holds for the import, the viewer, posters, animations, turns, crops, and the pictures of the web search.
- The helper is a program of its own, with a build number that is checked before its first file (RM49).
- A helper has one file at a time, so the app knows which file it had. There are about as many helpers as the app has decoding threads before this change. The window has its own, so it never waits
  for one that is busy with the import.
- The import's analysis runs in the helper, so only its results come back. For the viewer the helper decodes into shared memory. For a thumbnail it returns pixels and the app encodes them.
- The app checks the structure of every result (format, dimensions, details), and a result counts only when it is declared complete. A turn or a crop comes back as bytes, which a second helper decodes before
  the app writes them.
- A file that crashes or hangs its helper is tried once more in a new one. If that crashes or hangs too, a new helper decodes a built-in test picture of that format. If that works, the file is stored as failed
  (RM12). If not, the job stops and says that the app has a problem, no file is marked, and it goes on when the user asks or with a new version of the app.
- A helper that hangs is ended after a generous limit on its computing time, so a slow drive does not count. It is also ended when it has a file, does not wait for the app, and has neither computed nor read for
  a minute; a read that is still out is no hang.
- A helper has no network, no catalog and no right to write files: on Windows an AppContainer with no capability, on Linux seccomp and Landlock, or a namespace of its own. FFmpeg's DLLs and decoding on the GPU
  are tested inside it. It ends with its parent, and it asks Windows for no error report when it crashes, which a test checks. RM52 says how its crash dump is made.
- The app opens each file for it, so that others may read, write, rename and delete the file meanwhile. The app's own write to a photo waits until no helper has it.
- ExifTool gets the same rights: no network, and a folder of its own, where it works on a copy that the app then checks and puts in place. An empty configuration is its first argument, since the one in the home
  folder is program code. Whether its Perl runs with those rights needs a test; until then it is an exception to this rule.
- The message says that the file crashed the decoder, or took too long.
- The import's speed is measured before and after. If it drops noticeably, this is looked at again before the switch.

#### RM31. Decoding for the hashes

Whatever is compared between pictures is decoded on the processor. The pixel hash must be equal for a JPEG and its lossless copy, as between baseline and progressive, and the GPU decoders measured give
slightly other pixels. Equal pixels were seen with another build of libjpeg-turbo, not yet with the app's own and not on Linux, so the test below comes first.

- The way a file is decoded depends only on the file. A JPEG goes to the second decoder when the first refuses the file, because it is damaged or of a kind it doesn't take, such as CMYK. After another error,
  such as too little memory, the file is tried again later.
- Fixed test images check that Windows and Linux give the same hashes, and that lossless copies do. None is a progressive JPEG with missing scans, which the decoder smooths.
- A decoder's update that changes those hashes is not taken for being newer, since the files must be read again. If one is needed, it is offered before E: is read, and only the files of
  that format are done again.
- E: is not sampled before the run. The run takes days: about 1.5 to 3 for the disk alone, and probably more for the processor (calculated). The rate of the full decode with hashes is not measured; files on D:
  can give it. The run shows its rate and what is left, and can be paused and continued.
- The GPU stays possible for what is not compared exactly, such as embeddings.

#### RM32. One decode at full size

- One full decode gives a picture's hashes, borders and placeholder. Equal pixel hashes then mean equal pixels, which B6 needs, since it lets one picture stand for the other.
- A picture over the decoder's memory limit is listed as too large.
- The viewer and the thumbnails may decode scaled, since nothing is compared there.
- The resizes are made faster before the run over E:, as they cost most of the time beside the decode.

#### RM33. What is taken from each file

- **By the settings:** borders, the hashes for duplicates, and thumbnails until their cache is full. The cache's limit is 5% of the drive, between 1 and 50 GiB, so 50 GiB here, which holds about 5% of the library
  at the default height. A cache that reached its limit is the normal state and gives no message; the settings show the limit, the share and what more would take.
- **Always:** the hash of the file's bytes, the placeholder, the main colours, and the file's details: camera, lens and exposure; position, altitude and direction; title, caption and
  keywords; author, copyright and software; content and burst IDs; time zone and fractions of a second. There is no new setting, and the placeholders don't stop when the thumbnail cache is
  off.
- Values are kept as the file has them, up to a greatest length for each text, and a cut one is marked. Each group has the version that read it, so only a missing group is read again. The shared read has one
  list of files, not one for each group.
- Turning borders or duplicates off says that photos added meanwhile must be read again. Turning one on says how many photos that is, from the catalog, and then how many bytes, and can be cancelled.
- Images come first, then videos, whose hash needs the whole file.
- The run watches the free space of the catalog's drive, and pauses with a message before it is short (RM20). The details take an estimated 6 to 16 GB for the library.
- Embeddings are not part of it. They get a run and a setting of their own later.

#### RM25. Video formats

The containers and codecs that both builds must play are one checked-in list, read by `pg-video`, the build script and the tests. It names versions, not only families, and it is no whitelist: what a build plays
beyond it is not refused.

- It has AV1 and ProRes, and the usual picture and sound codecs of every accepted extension, WMV, MPEG and VP8 included. At present the static build lacks at least AV1, WMA, MP2, PCM, ADPCM, AMR,
  ALAC, DTS, the MS-MPEG-4 versions, DNxHD, Cinepak and Sorenson.
- Before it is final, the codecs in the library are counted, the videos that failed to import among them. One found there that the shared build plays goes on the list. The catalog has the
  picture's codec only, so the sound's are read from a sample by extension and from all videos that failed, started by the user. The shared read of stage 6 opens every video anyway and stores its sound codec, so
  the full count comes then.
- A video that no decoder takes keeps its row, with the size and length its container states, and a message that names the codec. One whose sound alone can't be decoded plays without it, and
  says so. When a decoder is added, the failed ones are tried again.
- The static build decodes on the GPU too. Its recipe leaves out every hwaccel (`--disable-everything`), and its check looks only for the device type; both change. For AV1 it gets both dav1d and FFmpeg's own
  decoder, which the GPU needs.

### Writing files

#### RM22. Saved copies

A saved copy never replaces a file, whoever made it. For a saved result of the image search that is all; the rest is for cropped copies.

- If the same picture is there already, it is left alone. The same picture means the same pixels, rotation and colour profile. It is looked for under the numbered names too, gaps included. Each file is decoded at
  most once in a job, the size in pixels is compared first, and the hash is kept in a table on disk. An online-only file under such a name counts as a different picture, since it can't be read.
- When only the metadata differs, such as a rating written since, the copy there is kept, and the result counts those apart.
- A different picture gets the next free number, also when two photos of one save have the same destination. A name that would be too long is shortened first. The last step is a rename that
  refuses to replace (`rename_no_replace`).
- A cropped copy keeps the photo's position by default, with "Remove location" as a choice when saving. The position is always removed from anything the app sends out.

#### RM23. Leftover temps

A temp left beside a photo that no record explains is found by a full scan and listed, and the user decides.

- The names are `.<name>` with `.pg-write`, `.rating.pg-write`, `.turns.pg-write`, `.rotation.pg-write` or `.cut.pg-write` after it, `.<stem>.cut-tags.<ext>`, ExifTool's
  `_exiftool_tmp` after that one, `.pg-crop` for a saved copy and `.pg-save` for a saved search result. From stage 1 on there is one form of name, new for each temp. None of them is imported as a photo.
- The temps of saved copies and search results are recorded before writing and deleted at the next start, or when the drive is back.
- One with exactly its photo's bytes, compared just before, is deleted. Every other one is listed with its photo: both pictures, their dates, and whether each opens fully. The app may say
  which looks complete, but the user chooses: the leftover may be the part-written one, or the photo may have been edited since.
- The version that is replaced is kept under a recorded name of the app's form until the user confirms the result.
- A leftover is never written over or deleted for a new temp, also after an early error. A photo with an unsettled leftover is not changed: an edit of it stays in the catalog and waits, uncounted, and its
  "waiting" line says "a leftover copy must be settled first" and opens the entry.
- Ratings and marks given to a leftover imported earlier are shown in the list, and can be moved to the photo.
- What the user deletes goes to the Recycle Bin, on Linux to the desktop's trash. The move is asked for so that it fails rather than deletes for good, as for a file too large for the bin; the window then says
  that it is for good, and asks. The server never decides that by itself.

### Video

#### RM42. The video player

Videos are played by the app's own player on its FFmpeg, option A of `VIDEO_PLAYER`. Reading and decoding can then be split from drawing and run in a helper process (RM26). One FFmpeg imports
and plays, with one list of formats (RM25), and videos and animations are drawn the same way.

- **First a test:** decoding in a helper process with a helper's rights, with the pictures crossing to the app without stutter. The spikes that passed decoded in the player's own process and don't count. It comes
  after stage 1's helpers and before stage 5's design is finished. If it fails, the choice of engine is discussed again before more is built.
- Then, after stage 5, the order of `VIDEO_PLAYER`'s option A. Qt's player stays until the new one also has sound.
- mpv is the yardstick: the same files in both, comparing the picture, the colours and the timing of the sound.
- Dolby Vision without a usable base layer (profile 5, and AV1's 10.0) comes last. Until then the app says that such a video's colours may be wrong.

## Stage 1. Protect photos and the catalog

Plans: [SECURITY_HARDENING_FIXES](plans/SECURITY_HARDENING_FIXES.md), [SECURITY_FLOW_REVIEW](plans/SECURITY_FLOW_REVIEW.md),
[BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md) (its rows are listed under [Cleaning up](#where-the-rows-of-two-shared-plans-go)),
[STARTUP_PLAN](plans/STARTUP_PLAN.md) 8.1 and 8.3 with "Closing the window" and "The operating system ending the session" of [GUI_THREAD_PLAN](plans/GUI_THREAD_PLAN.md), built on today's worker,
[LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 10.1 as RM20 changes it, 10.2 and 10.4, [NTFS_MFT_SCAN_PLAN](plans/NTFS_MFT_SCAN_PLAN.md) 3.5, 3.8b, 3.8c and the cloud part of 3.9,
[VOLUME_OFFLINE_PLAN](plans/VOLUME_OFFLINE_PLAN.md) 4.8, 6.8, 10.10, 10.11 and 13.10 to 13.12, what is left of step 7 of [MOUNT_POINTS_PLAN](plans/MOUNT_POINTS_PLAN.md), and of
[VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phase 0 the fuzz targets that decode whole pictures.

Built already: item 3 fully; items 1, 2, 5, 9, 11 and 13 in part. Items 7, 8 and 13's leftovers are in stage 2, step 3.

The stage reaches the user's catalog in parts, each reviewed, tried on a test catalog and backed up first. It adds small tables only, so its marks on photos stand in tables of their own.

**1. First.**

- **The refusal to convert the user's catalog** (RM10a) is the first piece built. Today's code converts any older catalog without asking.
- **The reverse image search sends no details of the photo.** At present JPEG, PNG, WebP, GIF and BMP go out as they are, with the position. Only the rotation and the colours stay: the colour profile, a JPEG's
  Adobe marker and EXIF colour space, a PNG's colour chunks. Everything else goes: other EXIF, XMP, IPTC, comments, embedded previews and data after the picture's end. The pixels are not encoded again, except
  that a TIFF is sent as a JPEG. BMP needs the app's own code. A file that can't be cleaned is not sent, and the user is told.
- **`pg-driver` follows the catalog's settings,** and runs a detection only when told to.
- **Preferences.** If they can't be read, as with a locked file, write-back and both detections are off until they can. If they can't be understood, the three stay off until the user turns them on, also at later
  starts. One bad field in a good file resets only itself, and is off if it is one of the three. One lasting message says that write-back is off and why. The file is never overwritten without a copy, a save is
  flushed with its folder, and a preferences path that names the catalog is refused (SEC-029, SEC-109, SEC-112, SEC-113).
- **One opener** makes every SQLite connection, in tests too, and always sets the hardening of item 5. The caller says the access, and whether it attaches a file: only the rebuild and the connection that compacts
  do. What a connection is for stays its `Role`. URIs are off in it and in the build. The rebuild attaches the old file by its plain path, which is read-only only with `ENABLE_ATTACH_WRITE` off.
- **The generator of large made-up catalogs** (`BOUNDED_MEMORY_PLAN` 8.1).
- **Backup and restore** of the user's data (RM20), and background work that stops before a drive is full.
- **The step back** from a change that only adds tables: the app lists what would be lost, takes the tables out and restores the old version number, after a backup.
- The data file of reviewed versions, and the lint for the few doors (RM40).

**2. Photos and ratings.**

- **Cuts.** A border cut is recorded in the catalog when it is asked: its rectangle, the picture it was measured on, its temp, the temp's hash and the state of the original. The recovery that ratings and turns use
  then finishes it (SEC-086 and SEC-127, one defect). The record is a table of its own, since `file_writes` admits only ratings and turns. A file's cut, turn and rating are written in the order they were asked,
  and a cut whose picture has changed is refused, and the user is told. A backup need not hold a cut that waits.
- **Scans** keep a photo and its data together, by RM19's order for a file at a known photo's place, and its rule for ratings. Replaced files keep their verdict and fix mark (RM17).
- **Drive and number** (RM47) are checked in scans, wherever an original is opened, in the recovery of writes and in a restore. Today only the path counts. On Windows a waiting rating can be written into a photo that
  took another's name before the next scan. On Linux, where scans enter mounted drives, photos of a drive that is away are marked missing, and a file on another drive can take over a photo's entry.
- **Locate** (RM28), with the list of missing photos and the list of questions (RM46).
- **A stopped pairing** marks nothing missing, and the walk counts as not finished, so it is run again (`BOUNDED_MEMORY_PLAN` 3.1.8).
- **Newer saves.** A resumed copy never destroys a newer save by another program (SEC-074). If the photo is neither as it was before the copy nor as the temp has it, what is there is first copied under another
  name that the scan knows, and flushed, since renaming it would take the file reference and the photo's data along. Without room for the copy the write waits. The user finds the entry in the list, with both pictures.
- **A photo moved after a crash in mid-write** is recorded as moved. Its temp is looked for by the recorded name where the photo is now, and then in the folder of the catalog it was moved from.
- **Waiting writes.** A write whose photo is missing waits for the photo, and is not dropped. One for a file that is held waits as in RM12, and one for a read-only file counts as "access refused". When write-back is
  turned on, the app asks: "N ratings and turns are not in their files. Write them?"
- **Writes that never happen.** A passing ExifTool failure is tried again, and does not turn a rotation into one kept only in the catalog (SEC-077). A long file name does not stop a write
  (SEC-076). A saved copy shows the photo as the app does (SEC-087).
- **Copies.** One helper writes every temp and replaces every file. It makes the temp new, never through an existing file (SEC-064, SEC-065), flushes it before the rename (SEC-032, SEC-084),
  and leaves no partial file after a failure (SEC-075, SEC-110). A copy never lands inside the library through a linked folder (SEC-079, SEC-083), which can replace an original today: before a write, the
  resolved path is checked to be under its folder.
- **Cropped copies** never replace a file (RM22, SEC-037). A compressed BMP is saved without the ExifTool step, since ExifTool can't write BMP files. The cut of an original has the same step
  and is checked with it.
- **The close.** The window closes only when the user's edits are stored, or the user says to close anyway. When Windows ends the session, the app asks it to wait for as long as Windows
  allows.
- **Decoder crashes and hangs** end only a helper process (RM26), which is the first program beside `gallery.exe`. Its build number, its lines in the checks and the build recipes come with it (RM49). RM42's test can follow.

**3. The catalog.**

- **A damaged catalog is never replaced by an empty one.** Not for a corrupt page, a row the new tables refuse, a file that is no longer a database, path rules that can't be read, or a refused
  attach (SEC-092, SEC-094). One window says what is wrong and gives the choices: try again, restore a backup into a new catalog, choose another, start empty (asked twice), quit. A catalog that is missing beside a
  backup or a kept file is asked about in the same way, not made new. The old file is always kept, and one that can't be read is copied aside as a file before a restore. The texts that tell the user to rename a
  backup go.
- **The repair of a damaged catalog** (`BOUNDED_MEMORY_PLAN` 2.2.7) leaves out what it can't read, lists it, and goes on without asking. That is another case than a migration, which leaves nothing out without
  asking (RM10a). A rating, verdict, mark or turn whose own row can be read is kept: if its photo's row is lost, it becomes a missing photo with its path, which a scan finds again or the user locates, or is listed
  by its file's ID where the path is lost too.
- **Removing a library folder** follows RM21, and the logs its last paragraph. The one line that has marks (`pair.rs`) loses them.
- **The health panel** (`LIBRARY_FEATURES_PLAN` 10.2): an integrity check when asked or offered (RM48), the kept files, and the newest backup. Imports pause during the check, and ratings go on.
- **A full thumbnail cache** gives no message any more (RM33). Today's text gives the number of thumbnails made as the number not made (`notice.rs`, `CacheFull`; `text.ftl`).
- **What is news** (RM46, point 5) holds for every message this stage adds. Today any change of a message's stored data is news, so a full drive would be told again with each change of its free space, and a dismissal
  ends after 30 days (`crates/catalog/src/inbox.rs`). An action that fails twice with the same error shows nothing the second time.
- **The library panel** shows each folder's last scan, and its text no longer reads as if new photos were noticed.
- **Opening.** A relative `PG_HOME`, `PG_CATALOG_DIR` or `PG_PREFS` is refused (SEC-028). Nothing is written to a file before it is known to be this app's catalog, of a version it knows
  (SEC-020). One bad row is skipped and reported, and does not fail a whole list (SEC-021): the message says that the photo isn't shown, that its file is untouched, and that a scan makes the row again, without its
  rating unless a backup has it. No rename in a rebuild or backup replaces a file (SEC-091). A copy made before a migration is never an older one (SEC-090).
- **SQLite's temporary files** are on the catalog's drive. The check of the room before the catalog is compacted asks for that drive, no longer for the system's, and connections opened before any catalog are
  covered too.
- **Two drives with one serial** are told apart (RM44). At present they are merged into one on Windows. What a clone does to the serial and to the GUID path is tested first, on two scratch volumes. On Linux a drive
  whose UUID neither the kernel nor udev gives is refused with the reason (SEC-132).

**4. Damaged and crafted files.**

- **Temps.** The file name of a temp is taken from the record, only if it has the app's form, the old ones included. The recorded folder is never used: it is worked out from where the photo is now, or was
  moved from. A temp is copied from only if it is a regular file and has the recorded hash (item 2, SEC-015). If the photo may be part-written and no temp matches, nothing is deleted, and it becomes an entry in the
  list. A leftover whose photo is gone may be the only copy: it is never deleted by itself, and can be restored as a photo.
- **Leftovers no record explains** (RM23). This comes after cuts are recorded: until then a scan can't tell a leftover from a cut in progress. The move to the Recycle Bin is built here, for leftovers and
  kept catalog files.
- **Names.** A name from the catalog that no folder listing could have given makes the row a damaged one, and it is reported (SEC-016). A scan opens folders without following links, and checks each name and file
  type (SEC-001, SEC-002, SEC-003, SEC-005). Before a write, the opened file is checked to be the catalog's, by its file reference too (SEC-128). A write that fails this waits, uncounted, until the next listing of
  the folder.
- **Rebuild.** It carries only real tables, checks the old file first, and carries the row counters: only one near the greatest value, or one that can't be read, is lowered, with a new catalog ID (RM8). SQLite
  modules that nothing uses are left out of the fork's build.
- **Videos.** A video can't make FFmpeg open another file (item 4). In `pg-video` the callback that opens further inputs refuses. The player is Qt's own FFmpeg, so it is limited by
  `QT_FFMPEG_PROTOCOL_WHITELIST`, whose value must neither contain `file` nor be empty, and the app hands over an open device. An option that FFmpeg did not take is an error, and a stop interrupts a slow probe.
- **Formats** (RM25). Its list replaces item 4's, which would refuse WMV, MPEG and VP8. The static app plays videos in this stage. After that it is built and tested automatically whenever Qt, FFmpeg or the video
  player changes, and at every release.
- **Sizes.** A size that a file declares is checked against its format's limit before memory is taken, and memory that can't be had is an error, not the end of the app (item 1, SEC-012). So is it in
  `read_keep_times`, for a whole file (SEC-014). This is no memory cap (RM45). Arithmetic on such sizes is checked in borders, the PNG grid, GIF frames and a video's frame times (item 12, SEC-013).
- **The files of an image search's results** go to disk, and only the grid's pictures stay in memory. At present every file is kept whole, up to 100 MiB each (SEC-058, 061 and 121, one defect).
- **Listings.** A folder listing is checked against its buffer (item 6).
- **QML and text.** Numbers from QML are checked where they enter (item 9). Text from outside is shown as plain text, without control or direction-changing characters (item 10).
- **ExifTool** is found by its full path, not by name (SEC-080, SEC-134), and gets a helper's rights (RM26). Its answers are parsed as JSON, and an overlong line is an error (item 11).
- **Fuzzing and address checks** of [NIGHTLY_AND_BUILD_FLAGS_PLAN](plans/NIGHTLY_AND_BUILD_FLAGS_PLAN.md) run from now on, the fuzz targets by RM40.

**5. Cloud files** (RM16, RM24). First a probe, on photos the user picks for it, since two measurements disagree:

- what the app sees for an online-only file and folder, and for a local file with extended attributes, which shares a bit with them;
- whether listing such a folder, or opening such a file without reading it, downloads anything, and how a listing that is only partial can be told;
- how the pieces and the cancel of a download behave.

Then the rest.

**6. The review's findings.** About 95 defects are open, duplicates not counted. Those that threaten a photo, a rating or the catalog are in parts 1 to 4. Four ask for a memory cap and are refused by RM45: SEC-006; 033
with 049; 069; and 111. The rest, mostly tools and measuring code, become rows of `OPEN_ITEMS`. The review kept no list of the files it read, so RM40's reviews start from the present code. Then the review is deleted.
The fix list follows at the end of stage 2, which needs its items 7, 8 and 13.

**Test tools.** Each is built in the first stage that needs it:

| Tool | Stage |
|---|---|
| A kill at a named step, in a child process, for each step of a write, migration, removal, scan batch and the search file | 1 |
| One fake drive for the walk and the passes: goes away and returns, changes its serial, gives a chosen error, hangs, holds a file, marks files online-only, reports its file system and room | 1 |
| A clock that the test sets | 1 |
| Real placeholders through Windows' Cloud Filter interface; whether that works in CI is tried | 1 |
| The made-up catalog, one folder of 1 million photos included | 1, before the first conversion |
| A folder on NTFS that tells case apart | 2 |
| A scratch volume on a virtual disk that only a test can make the app accept, and a recipe that runs the elevated tests | 2 |
| A second client without a window | 5 |

**Done when**, in tests:

*Writes*

- the app is killed at each step of a cut, a rating, a turn and a crop, asked but not begun included. The photo is whole or is made whole at the next start, and what was asked is made exactly once, still waits, or its
  refusal is told. No part of a cropped copy is left, and the result says which copies were not made. The flush before each rename is seen to be called;
- another program's save between a crash and the next start is kept;
- a write whose temp name is taken by a file or a link touches neither, and a second cut leaves the leftover of a failed first one alone, after an early error too;
- a write for a missing, held or online-only photo is made once the photo can be written, and no turn is lost. A long name and an ExifTool failure that passes stop none;
- a turn asked while write-back is off waits in the catalog, and is written once the user turns it on and answers the question with yes;
- a rating given just before the close is there afterwards, and so is one given before Windows ends the session;
- cropped copies are saved twice into one folder, with ratings changed between: no file there changes and none is added; with changed borders, or two photos with one destination, the new copies stand beside the old. A
  compressed BMP is saved, and a copy saved through a linked folder into the library is refused;
- a leftover under each name of RM23's list is found by a full scan and not imported: one equal to its photo is deleted, and a part-written one, one beside an edited photo and one without its photo are listed and
  kept. A file larger than the Recycle Bin is not deleted without a question.

*A photo and its data.* A table of results is written in the plan before the code, for each step of RM19's order and each point of RM28. Among them:

- a photo with a rating, a verdict, a fix mark and a turn is saved over by another program, and one is on a drive that was renumbered and then located, through a real library folder; the import runs and the user rates
  during the walk. Afterwards each photo has one row, with the new rating and the old verdict and fix mark. The one on the renumbered drive keeps its turn. For the one saved over with another picture the turn is not
  made, and the user is asked;
- a rated photo keeps its rating in each way that programs save: in place; a temp renamed over it; `ReplaceFile`; a backup by renaming; deleted and written again; each with the creation time kept and changed;
- each row of RM47's table, for a view, a background pass, a rating that waits and a write that had begun: a mounted drive away; another one in its place with the same names, sizes and times; one removed during a scan
  and during a write; and a program that saves with a backup file. No photo gets another's data, and no file of another photo is written;
- a drive is copied to another so that the file numbers overlap, and is then located: every photo keeps its own rating;
- a pairing is stopped at any point, then the import runs, then the scan again: every photo moved on its drive or saved over keeps its rating;
- "Locate" at a photo, a folder, a library folder and a drive shows its counts first and goes on after a stop: a folder moved to another drive, located before and after its new place was imported; one with files that
  differ; a photo rated at both places. An identical copy gets nothing by itself, and two rows parted earlier are listed and joined only by the user;
- the counts and the answers before a library folder is removed are right. With the app killed at any batch its data is gone, a photo also in another library folder keeps everything, and the folder added again has new
  photos. With the unticked choice taken, the data is gone from each backup, and a backup disk that was away is done when it is back;
- a log holds no rating and no mark, and is deleted after 90 days, that of a run still going included, file by file.

*The catalog and backups*

- a build refuses to convert an unmarked catalog, and after the step back from each part the build before it opens the catalog with every rating, verdict, mark and turn;
- a catalog with a damaged header or a refused row, and one with known pages damaged, leaf and inner, of `files`, `links` and the rating tables, is not replaced by an empty one. Every rating, verdict, mark and turn whose
  own row can be read is kept, if need be at a missing photo, and the rest is listed. A catalog missing beside a backup is asked about;
- a relative path, a foreign file and an old copy are refused as "Opening" says, one bad row fails no list, and no rename in a rebuild or backup replaces a file;
- a backup is restored with every rating, verdict and mark, the turns that RM20 allows, and every saved view, folder and setting, also into an empty catalog whose photos are scanned afterwards. Write-back and the
  detections come on only if the user confirms them. A turn written into its file since the backup is not made twice, a rating changed or cleared in the app does not go back to the file's, a restore killed at any step
  goes on, and it can be undone;
- over a made-up year, with some data changed each day, 7, 4 and 12 backups are kept beside those that don't count; one that can't be read back does not count; a rating gone without the user's action gives the
  question, and no older backup is deleted until it is answered;
- a job that would fill the drive stops first and says so, and goes on by itself when there is room;
- preferences that don't parse leave write-back and both detections off at this start and the next, and the file is kept; and `pg-driver` runs no detection that the settings have off, unless told to;
- the health panel shows the kept files and the newest backup, and its check finds a damaged page;
- a drive that stays full is told once while its free space changes, and "no backup succeeds" can be marked as read and not dismissed. A rating that can't be saved is told each time.

*Files from outside*

- a file that crashes the decoder and one that hangs it, forced by a test, end their helper only, in every use that RM26 names: the import goes on, both are skipped at the next start, and a decoder that crashes on every
  file stops the job with no file marked. A helper can reach no network, no catalog and no file it wasn't handed, ends with its parent, and leaves no report with Windows;
- a helper that crashes can say so on the connection it has, with its reduced rights (RM52). The dump itself comes with stage 5;
- a helper of another build gets no file: decoding stops with the message, no photo is marked, and a rating is still stored. A helper made to depend on catalog or network code fails the checks;
- the bytes the reverse image search sends, for each format, hold no position or other detail, keep the rotation, decode to the same pixels, except a TIFF, which is sent as a JPEG, and show the same colours;
- a catalog row with a bad name is refused by every writer and deleter and reported, and one with a foreign temp path makes nothing outside its photo's folder be opened, written or deleted;
- a size declared beyond its format's limit, memory that can't be had, or a size that overflows in borders, the PNG grid, GIF frames or frame times, is an error. Text from outside is shown without markup and control characters, and can't change the direction of
  the text around it;
- a folder listing that points outside its buffer, a number from QML outside its range and an overlong line from ExifTool are errors, and an `exiftool` earlier on the search path is not started;
- a video that names a second file opens it neither in `pg-video` nor in the player. A sample of every format on the list gives a poster and hands over its sound, in the shared build and in the static one, which also
  decodes on the GPU. Samples are made up, and where no encoder exists (WMV3, VC-1, Sorenson 3, MS-MPEG-4 v1, WMA Pro, Lossless and Voice) kept files that may be redistributed, never the user's;
- no content of an online-only file is read or written, a local one in the same folder is imported, and a known photo that goes online-only keeps its row, rating and thumbnail, also when the thumbnail cache is full or
  starts over. Stepping through a folder of them in the viewer downloads nothing, and a download that is cancelled leaves the photo online-only. Once by hand with a real cloud folder;
- two connected drives with one serial are neither read nor written until the user says which one is the library's;
- `clippy.toml` refuses a SQLite connection opened anywhere but in the opener, and `just lint` a write, a delete and a network call outside the named modules.

And RM40's reviews are made: of the old code before each part is rewritten, of the helper processes before their first use, of each part before it reaches the user's catalog, and of all that changed.

## Stage 2. Foundations

Plans: [GUI_THREAD_PLAN](plans/GUI_THREAD_PLAN.md), to be rewritten before step 5, except its Shutdown section; [FIRST_IMPORT_FOLLOWUPS_PLAN](plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md);
[VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phases 0 to 4 and 6, and the checked numbers and IDs of 7, but for the fuzz targets of stage 1 and the photos' time zone, which needs a read of every file (stage 6);
[IMAGE_SIZE_PLAN](plans/IMAGE_SIZE_PLAN.md) parts A to C; [TYPE_MISMATCH_VALIDATION](plans/TYPE_MISMATCH_VALIDATION.md) 4 and 5; [LIVE_SCAN_VIEW_PLAN](plans/LIVE_SCAN_VIEW_PLAN.md) step 1;
[NTFS_MFT_SCAN_PLAN](plans/NTFS_MFT_SCAN_PLAN.md) 1.15 and 1.16; [IMPORT_FAILURES_PLAN](plans/IMPORT_FAILURES_PLAN.md) 5.1; [STARTUP_PLAN](plans/STARTUP_PLAN.md) 7.1 to 7.5, 8.2 and 8.4;
[BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md), its rows [listed below](#where-the-rows-of-two-shared-plans-go).

1. **The owner's lock** (RM7), and **the migration that builds a new file** (RM10a), before any change to a large table.
2. **One scan design**, before any of its tables. Stages 6 and 7 build on it, and add no other scan table. It settles:
   - the record that the walk, the MFT read and the journal pass all hand over (L12), hard links and followed links included;
   - the scan's state in the catalog (RM27): what was finished, not found and skipped, how far the pairing is, where a resume starts, and the state of a first scan. `bulk_walks` is the import's;
   - a row and a state for every folder, with the due time of one that could not be read, and two rows for two folders that differ only by case (RM30). For that `folders` is made again, the merged folders and the keys
     below them too, with their three rules of uniqueness: `mfolders.key`, `folders(parent_id, name_key)` and `folders_path_key`. `links` need no rewrite if the folder IDs stay;
   - the journal position, for each library folder on each volume it spans: when it is taken, what makes it valid, and what a resumed or partial walk does with it. With it go the two marks "followed since" and
     "complete since" (RM18), and a drive's last full scan;
   - when a resume is refused (another drive or library folder, other access rights, another build's scan version; for the journal pass also another journal or a lost position), and what it can't notice where there is
     no journal;
   - how the app's own writes are told apart: a small table (file, origin, journal position), made in stage 7;
   - which of these a catalog rebuild carries.

   Then come the tables and step 1 of `LIVE_SCAN_VIEW_PLAN`: the batch asks the disk before its transaction. The list of file systems on Linux, and what a folder shows that no longer passes (RM44), come here too.
3. **Types before messages.** The local time of past dates and unknown video length come first (items 7 and 8, with 13, and `TYPE_MISMATCH_VALIDATION` 4 and 5), since they change stored values and the date sort's key.
   Then `VALUE_PROVENANCE_PLAN` with `IMAGE_SIZE_PLAN`, and RM8's names. Until stage 4 one marked place turns an unknown size into the present layout's square. The app's own errors get types: a message carries codes and
   values, never worded text, and a stored failure gets a column for its code. What Windows, ExifTool or FFmpeg said is kept as recorded, as a value beside the code.
   With the codes RM46's point 5 holds for every message. A lasting problem now kept as a single event, such as a thumbnail cache that is off, becomes a lasting message; each kind of event is looked at for this.
   A failure stored before has no code until its file is tried again (stage 6).
4. **The close:** C10, `STARTUP_PLAN` 7.2, 8.2 and 8.4, and O23. Every owner of background work is asked to stop at once, against one deadline of 5 s after the window has gone. Today's writers stop after all of them, and
   step 8 adds the new one to the same deadline. Then SQLite's write-ahead log is emptied, every file beside the catalog is closed, and the owner's lock is released. If a thread hangs, the lock goes with the process.
   The status rows (`STARTUP_PLAN` 7.1) come with it.
5. **Nothing a transaction needs is on its connection:** C4, with RM27's finished folders in place of its runs of IDs, which covers C8 and C15; C5 with the durable list of thumbnails to forget; and the temporary table of a
   moved folder.
6. **Every write is declared and bounded:** C14 with a time bound, W14, X3, the writes that bypass the queue, and those that RM6 lists as growing. First the saved log of run `20261214-010811-203-37980` is read, in
   `D:\PhotoGallery\dev\runs`, to see which transaction made rounds fail with "database is locked". If it does not name the transaction, the case is made again on a made-up library. G1's histograms are built here with
   O2, O11, O14 and O27, since the target below can't be measured without them.
7. **The checkpointer:** C7, then C1 with O21, C3 and C9. A checkpoint that only copies runs beside the writer. One that restarts or empties the write-ahead log takes a turn in the writer's queue, behind any
   edit. It waits for a reader only briefly (50 ms, again after 100 ms, as `BOUNDED_MEMORY_PLAN` D18 has it), then gives its turn up. Two things stay for the list's readers (LD23) until the old list goes in stage 4: the
   commit that each start makes, and one connection open for the life of the process.
8. **The writer** (RM6), which is `BOUNDED_MEMORY_PLAN`'s edit worker (7.15.2). The library's start leaves the thread that stores ratings (`STARTUP_PLAN` 7.3). The edit log, which is all that
   remains of C13, is built with it. Steps 5 to 8 are one design.
9. **Long index builds:** C6 and C11. Then the indexes that were left out are built after the open (`STARTUP_PLAN` 7.4, which answers D13), and `VACUUM` becomes
   an action (7.5).
10. **The window's side,** parts 4 to 6 of `GUI_THREAD_PLAN`: the messages between window and catalog; an edit not yet stored is shown as waiting; the file work still on the window's thread moves off it; and a blocking
    call from that thread is refused. Each has a test. The desktop asks and is answered by messages, and stage 5 carries the same messages between processes.
11. **Page checksums** (RM48): the add-on is tested, then built into the SQLite fork and the one opener. The app takes its error for damage (`crates/dbfile/src/judge.rs` knows only SQLite's two others), and the repair reads
    without the check.
12. **The first conversion** of the user's catalog. It gives every page its checksum. It adopts the hidden folders a last time, and the code for that is then deleted.

**Done when**

- the opener gives a connection that can write only to the writer, the checkpointer and the preparation, and a write on any other fails;
- during a scan and during an import, on a made-up library on a hard disk with a catalog of the user's size, 99% of at least 1,000 ratings are on disk within 150 ms of being asked, and one asked during an index build is
  in the edit log, on disk, within 150 ms. This is a test target: a slower rating is still saved and causes no error. It needs transactions of about 50 ms, which has not been measured. If it is missed, the cause is
  looked for, or the owner accepts another figure;
- on folders of 1,000 and of 1 million photos no transaction passes its bound in rows, and 99% stay in their bound in time, but for the statements RM6 names. Under a stream of edits each class of writes is still served;
- during a rescan, a new file is in the list when its folder is opened again, before the scan ends;
- `Photos` and `photos` in one folder are two entries whose photos all open, also when a piece of a large listing ends between them; a folder renamed only in case, or deleted and made again in another
  case, stays one entry; and `a.jpg` and `A.jpg` are two photos, also in an ordinary folder;
- a folder on a drive that RM44 does not allow is refused with the reason, and one added earlier says why it isn't scanned, with none of its photos marked missing;
- a migration killed at any step goes on at the next start, and its result has the layout of a new catalog and every fact of the old one. A row that breaks a check is repaired, or listed and after asking set apart in a
  file, and the old catalog stays. Going back gives the older app a backup it can read;
- a bit changed inside a stored value is found when its page is read, by a list and by a backup. The user is told, the backup counts as failed, and no older one is deleted. The repair
  keeps every other rating on that page (RM48);
- a second process is refused the catalog, and the holder is named, one of another Windows user too;
- the app is killed with edits in the edit log. At the next start each is applied, a turn once, and refused only for a stated cause: the photo is gone, its catalog or version no longer matches, or another client changed
  the value meanwhile. Each refusal is told;
- a write that still waits can be withdrawn, and an edit on a full drive is told at once, with the old value shown again;
- a panic in one write gives its own caller the error, stores nothing of it, and leaves the next one working;
- with a write held for 60 s by the test, no round fails because it waited its turn;
- a dismissed cause stays dismissed when more files fail for it, after a restart, after 31 days by the test's clock, after a Retry that fails again, and when its drive was away. The same reason in another library folder is
  news, and so is another reason. One damaged photo that two steps meet is one entry. The entry of a detection goes when the detection is turned off (RM46);
- the close ends within 5 s after the window has gone, with every accepted edit stored;
- RM40's review of the writer, of the conversion and of what changed is made.

## Stage 3. Paged grid, catalog side

Plans: [PAGED_GRID_PLAN](plans/PAGED_GRID_PLAN.md), phases 1 to 4; [CATALOG_SIZE_PLAN](plans/CATALOG_SIZE_PLAN.md) the order of D1, and A1 (W10); [VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phase 5, and 9
for it; [NTFS_MFT_SCAN_PLAN](plans/NTFS_MFT_SCAN_PLAN.md) 1.14; [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md), its rows [listed below](#where-the-rows-of-two-shared-plans-go), with its 7.16 fed as RM13 says and not by
its own change feed; of [GRID_LOAD_PLAN](plans/GRID_LOAD_PLAN.md) R3 and R7 only what the first fill uses: the pool cold, on a hard disk and on the copy of the user's catalog.

**First.** The first three change the new tables. The others are cheaper before those are written.

- How an open sorted list keeps nothing in memory per range (G13).
- How a photo that a list leaves out leaves the counts: a rejected one, which is hidden by default, and later a hidden file or a stack's member. Each can also be shown, so it stays in the tables.
- Whether the table of counts can serve the filter counts (`BOUNDED_MEMORY_PLAN` 7.2).
- The total order of names (D1), which RM8's place carries whole. Photos of one equal key are sorted as they are read, since the index on links can't hold the volume and the reference. The name's key
  is RM29's, in the index only unless a measurement asks for a column, and the folders' keys are made again with it. The length of ICU4X's keys is measured first.
- Every table is `STRICT` and has its checks, the existing ones too (RM10a).
- `links_name` is not made in the new file (W10), which saves 6.4 GB.
- `files_log`, `log_horizon`, their triggers and their pruning are removed (RM9), once the search file has its own tables of changed links and folders.
- The tables for hashes, pairs, main colours and the files' details are made empty, with `files.hashes_due` (`BOUNDED_MEMORY_PLAN` 2.1.24), so that `analysis` is made again once and the Duplicates filter written once. The
  detections are changed to write them in this stage, and only the run over E: waits. The files with turns get their index (RM20).

**Then** the sort tables, their filing, pages, jumps and filters, with:

- the name index (RM13). Without it a filter by part of a name reads the whole folder in every sort, by name too, which takes minutes over the library;
- a design for the Duplicates filter, or its stated cost;
- what a page needs to cross a process: reads that stop when the view or the client goes, a priority in each request, a jump that answers with its page, a request that names what is listed so that
  albums and stacks can come later, and the file's name for screen readers;
- a filtered list's matches in a file that any reader can page, not in a temporary table. It holds only the matches of a filter that keeps few, belongs to one view, is deleted with the view and at the
  next start, and is never brought up to date. So it is no saved list (RM11);
- a status row for the first filing, which would otherwise run unseen.

The app does not use the pages yet.

**Measured on a copy of the user's catalog,** since the catalog itself is converted only when the stage is finished (RM10a). The copy is made while the app is closed, is marked as a test copy, stays on D:, and is deleted
afterwards. Writing to photos is off for it, and so are the import and the scans, since its waiting ratings and turns would otherwise be written into the real photos. The conversion is tried on it too:
every fact of the old catalog is there afterwards. Filling the tables takes an estimated 31 minutes and 20 GB; the copy and its conversion need 113 to 121 GB for a while (RM20). Every other test keeps to
made-up catalogs.

**Done when**

- the reference list is given the new order first: digits by value, case and accents as RM29 says. With every photo filed, the pages equal it in every sort and filter, Duplicates by the design chosen;
- two different folders never share a key, and a folder's key is the start of its subfolders' keys;
- with photos still to file, they differ only as the plan says;
- a stop at any step of filling the search file leaves it right. It is made again only for another catalog ID, another key version, or a mark above the catalog's;
- the targets for a page, a jump and a rating are met on the copy, and a turn of the filing keeps to its bound, or the owner has accepted the figure. Those that the plan lacks are written before they are measured. The
  file cache is emptied first (`tools/purge.ps1`, elevated);
- the first matches of a rare name are given within 0.2 s in every sort, with the first read from the drive (a test target). Rare means below the number at which RM13 changes from the index to sifting, once that is
  measured;
- RM40's review of the conversion and of what changed is made.

Then, after the conversion of the user's catalog, the figures are looked at once more there.

## Stage 4. The new grid in the window

Plans: [PAGED_GRID_PLAN](plans/PAGED_GRID_PLAN.md) phases 5 and 6; [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md) 1.7.4, 7.2, 7.11, 7.12 and 8.4; [FOCUS_LEDGER](plans/FOCUS_LEDGER.md) 5.10 and
5.9.3, with its decisions D1 to D9 as rules; [VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md), the rest of phase 7 (no automatic WRITE, enums, text from files) and its IDs where they cross to QML, with
[QT_SENTINEL_SWEEP](plans/QT_SENTINEL_SWEEP.md) and [TYPE_MISMATCH_VALIDATION](plans/TYPE_MISMATCH_VALIDATION.md) 1 and 6; [IMAGE_SIZE_PLAN](plans/IMAGE_SIZE_PLAN.md) parts D to F;
[LIVE_SCAN_VIEW_PLAN](plans/LIVE_SCAN_VIEW_PLAN.md) 8 to 10, as far as they are page reads, the tree and the counts; [STARTUP_PLAN](plans/STARTUP_PLAN.md) 6.2 of "Phase 6 as the order uses it" (changes are saved at once);
[VOLUME_OFFLINE_PLAN](plans/VOLUME_OFFLINE_PLAN.md) 8.6 and 8.7; G6 of [FIRST_IMPORT_FOLLOWUPS_PLAN](plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md).

- The grid, the folder tree and the filter counts read by request, over stage 2's messages, in the same process.
- Everything that reads the whole list moves with it: crops and cuts over the list, the count of photos with borders, the viewer's neighbours and preloading, Reveal, the last photo of the session, and
  the check that a photo's drive is there.
- Selection is by link: the current photo now, and the form that several picked photos will take. Picking several is a feature, under Later.
- The tree is designed again first: read in parts, in RM29's order, with no tree file, and with a folder of 64,106 subfolders in mind.
- The folders that a search finds stand in a list of their own above the photos, in pages (RM13).
- The filter counts get a target, and show what is counted so far. On 2026-12-01 one such query, run outside the app on the catalog of E:, was stopped unfinished at a limit of 120 s.
- A photo the user rated, turned or marked stays where it is until the list is opened again, and a rejected one stays too, dimmed, with "Clear rejected". F5 opens the list again (RM9).
- An ID crosses to QML exactly, and a missing value never becomes 0.
- Accessibility is part of the view from its start.

**Done when**

- the whole-list grid is gone from the app. The reference list stays in the tests;
- what the window holds is counted, not only its bytes: entries, places, ranges and folders stay under a limit written in the test, worked out from the window's and the rows' height, for 10,000 and for 10 million made-up
  photos, and for 1,000 and for 1 million folders, in every sort, with a filter, and after a long scroll;
- everything elsewhere that still grows with the library is listed in `BOUNDED_MEMORY_PLAN`, with its row and stage, and the list is checked against heap profiles at 1 and at 10 million photos;
- the targets of `PAGED_GRID_PLAN` for the scrollbar and memory and of `STARTUP_PLAN` 9.1 for the start, and the one for the filter counts, which is written before it is measured, are met, or the owner has accepted the
  figure;
- a photo rated, turned or marked so that it no longer passes the filter stays until the list is opened again, by F5 too, and so does a rejected one, dimmed;
- a search by a folder's name lists the folders found, and nothing holds all of them;
- the folder, the sort and the last photo are there after a kill right after they changed;
- an ID above 2^53 and a missing value reach QML and come back unchanged;
- a screen reader is given each photo's name, place and state, and the grid can be used with the keyboard alone;
- RM40's review of what changed is made.

## Stage 5. Server split, local only

Plan: one new server and web client design, in place of the five designs in `docs/webclient/`. Also [STARTUP_PLAN](plans/STARTUP_PLAN.md) 9.1, and [SENTRY_PLAN](plans/SENTRY_PLAN.md) phases
3, 5, 6 and 8, whose D9 covers only `gallery.exe`.

- The server owns the catalog, the thumbnail cache, the originals and the jobs. Closing the window does not stop an import: the first close during a job says so, and where to stop it. The server's close is stage 2's.
- It runs as the user, in the user's session, not elevated and not as a Windows service. Each catalog has a server of its own (RM49). That of the usual data folder is started at logon, with 3 restarts a minute apart after a crash (O5 of
  `WEB_CLIENT_TECH_DECISIONS`). The logon task has no time limit, runs on battery too, and has priority 4, since the defaults end it after 72 hours. It can be removed from the app.
- It has a hidden top-level window, since Windows tells a process without one nothing of the session's end. It then has about 5 s and can't ask for more, so every accepted edit is on disk before that.
- A second launch for the same catalog brings the open window forward.
- A question that comes up while no window is open waits in the list or at the drive, and the few serious causes also give a system notification (RM46).
- Not in this stage: network access, login and the phone.

**The design must cover** what the desktop takes from the library:

| Area | To design |
|---|---|
| Connection | How the two processes talk, and how each knows the other: a token new at each start, which the server proves first. Without it any web page or other Windows user could change photos. It doesn't keep out programs that run as the user; this is accepted |
| Programs | Two, by RM49, in place of `gallery serve` in `WEB_CLIENT`. How the build number is made, how a window finds the server of its catalog, and how it asks whether a server can open it |
| Pictures | Decoding is always in a helper process (RM26): whether the server or the desktop starts the one for the viewer, and how the full image crosses. Thumbnails, missing ones included, and placeholders. Any height is served (RM34) |
| Video and animations | Whether the desktop still opens the file itself. If so, it tells the server which drive it reads (RM50). RM42's test comes first |
| Reads | Pages, tree, counts and details: how a read is cancelled when the view goes, and its priority |
| Library folders | Add, remove, locate, scan again; a path chosen in the window; the wait for a drive |
| Jobs | Progress and totals of each lane, pause, retry, failed files. The computer is kept awake during batch work, with a permanent setting, off by default |
| Preferences | Split by owner. Write-back, the detections and the cache are the server's; row height, filter style and the like are the window's |
| Settings of a start | The environment, the command line's options, and `gallery.json`, which is one file before the split |
| Notices, drives, saved views, session | State by message, for more than one client. Which client gets a passing notice, and notices the desktop itself raises. System notifications (RM46): how the app is registered with Windows without an installer, the click, and taking one back, each tried first; and how the server knows that a window is in front |
| Paths in words | Which side words a path, since that needs the table of drives |
| Edits, crops, cuts | Repeats and conflicts; a job's own list and its confirmation |
| Search | One interface for every kind (RM13), which answers in pages, with link IDs or file IDs |
| Similar-image search | Its results and its files |
| Start and stop | Progress of a migration before the catalog is open, and that none starts at logon (RM10a); a lost server, and what follows its third restart; a version mismatch; who starts the server when it is not running, how it starts at logon on Linux, how the user stops it, and the end of the Windows session. The window's lock leaves the catalog's folder |
| "A run" | A server may run for weeks. When a read that never returns is given up, and what becomes of its thread, its helper and its open file. RM12 and RM36 give the rest |
| Error reports | RM52, from every process. How the window and the server share the choice, and which of them sends a dump, so that none is sent twice. They are reviewed before first use (RM40) |
| The log | Two processes and two sets of run files: which the view shows, whose level it sets, who deletes the old ones |
| Developer tools | `pg-driver`, screenshots, and the tests that open an `App` in the window's process |

**From the web files.** The new design lists every owner decision in them as kept, changed or dropped.

- Kept: the server as the only writer, the controller in every client, the change numbers (O27 of `WEB_CLIENT_TECH_DECISIONS`), keep-awake by job, and the later decisions on login, certificates and the phone.
- Changed: edits name the value they replace, and turns are added (RM9). The thumbnail address (RV-0532 and RV-0533 of `CODEBASE_REVIEW_VALIDATION`) needs the hash of a file's bytes, which no file has yet. Until then
  pictures are asked for by the image key.
- Dropped: list copies, the sync designs apart from O27, the model in which the desktop writes, the rules for a command-line client that writes, as there is none, and the test on the phone before the new view is
  written (O4 of `WEB_CLIENT_TECH_DECISIONS`). The phone's interface is chosen when we get there.
- Recommendations that the owner never accepted are not carried over as decisions.

**Done when**

- the desktop opens no file under the data folder but its own log and window settings. The crates of the workspace that it may depend on are listed in `tools/crate-layers.txt`, and none of the library's is among them.
  `tools/boundaries.py` checks only direct dependencies, so it is extended to indirect ones;
- an import goes on after the window closes, and after the user logs on again without opening it (a real logon, by hand);
- the server is killed during a rating, a turn, a cut and an import. The window says so and connects again. It shows the same folder, sort, filter, photo and selection. Each edit that was answered is stored and carried
  out once; only one that was never answered may be reported as not done;
- a window and a server of different builds never work together. After an update the old server ends and the new one starts, and after a change to the window alone the server and its import go on. An older window whose server
  can't open the catalog leaves the newer server running. Two windows of different builds don't take the server from each other in turn;
- a window started on a scratch data folder, while the server of the usual one runs, gets a server of its own. That one ends when the window has closed and its import is done, and the other notices nothing;
- the window shows the progress of a migration, and each reason why a catalog can't be opened;
- with two clients, a changed setting, saved view, rating and kept notice shows in both. Of two edits of one value the second is not stored: its user sees both values and chooses, and then both clients show the chosen
  one. Two turns are added;
- another Windows user, made and removed by an elevated test, and a web page are refused;
- the server starts at logon, and stops within stage 2's limit of 5 s when the user asks and when Windows ends the session (by hand), with every accepted edit stored. It starts again after a kill and after a panic;
- the task that starts it at logon can be removed from the app;
- each cause of RM46's table gives one system notification, and none while a window is in front, before its time has passed, or for any other message. It goes when the cause is gone, and comes again after a week by the
  test's clock. A second damaged photo gives another once the first message was read. It names no photo and no folder. A click opens the window at the cause (by hand);
- `STARTUP_PLAN` 9.1's targets for a cold start are met again, with the server not yet running, or the owner has accepted the figure;
- each kind of crash in RM52 gives one entry, for the window, the server and a decoding helper, with a dump where one is possible, while closing the app, ending it in the Task Manager and the end of the session give none.
  Without a yes, a false server gets no connection. "Send this one" sends that dump and nothing after it, and "Never", chosen in the window, stops the server's reports and dumps too;
- on a computer where Windows' own error reports are on, no crash of the app's programs leaves one, an immediate abort included (by hand);
- the test report says that the server accepted it, and says why when the server refuses it, asks to wait or can't be reached;
- RM40's review of the server is made before it runs on the real library: who may connect, and what they may do.

## Stage 6. Import

Plans: [FIRST_IMPORT_FOLLOWUPS_PLAN](plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md); [IMPORT_FAILURES_PLAN](plans/IMPORT_FAILURES_PLAN.md) but 5.1; [NTFS_MFT_SCAN_PLAN](plans/NTFS_MFT_SCAN_PLAN.md) 2.1, 3.7, the link rules of
3.9, 3.10 to 3.16 and 10.3b, 3.16 as RM38 changes it: a walk after a rebuild is only offered; [LIVE_SCAN_VIEW_PLAN](plans/LIVE_SCAN_VIEW_PLAN.md) step 4; [MOUNT_POINTS_PLAN](plans/MOUNT_POINTS_PLAN.md) steps 3 and 8;
[FOCUS_LEDGER](plans/FOCUS_LEDGER.md) 5.3.5; [VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phase 2's time zone from the file; [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md), its rows
[listed below](#where-the-rows-of-two-shared-plans-go).

On E: the files are listed and their metadata is read. Their hashes (97.7 million), borders (97.0 million) and placeholders are not made. This stage serves those, rescans, new drives, and the 15,676 files
that failed.

**Before item 1** the speed of a rescan and of a first import is measured, and the target is written and accepted by the owner.

1. **The walk:** first L3 (below) and O10, which with a real scan give the size of the file for listing ahead (RM27); W15 and W16; a row for every folder, and the following of links; the journal's platform code; then L2 with O8 and O13, L5, R1
   and R2 as one step, because the resume is made of the look-ahead's pieces. One folder can be listed without its subfolders, which stage 7 uses too. Every walk records, for each volume, the journal's position before
   its first listing there. A resumed walk keeps the first. It becomes the folder's position only when a walk of the whole folder is complete.

   **How many folders are read at once (L3)** is a measured number, in place of today's 4: one for hard disks and one for SSDs. Drives of unknown type get the one for hard disks. Linux uses the same two, unmeasured.
   - **Test.** A virtual drive with made-up folders, as a file on E:, F:, G:, D: and C: in turn. The folders lie inside each other and vary in size as those on E: do, and the scan's own order is used, not `list_probe`'s
     even split. The app refuses such a drive, so the test program lists it without the catalog.
   - **Cold.** On a hard disk each run takes another group of folders, so that neither Windows nor the drive still has them in memory. On an SSD each run takes all of them, since a group would be read in a fraction of a
     second. The drive is detached between runs, and `tools/purge.ps1` helps where that is not enough. A run counts only if the folders really came from the drive.
   - **Choice.** 1, 2, 4, 8, 16 and 32 run three times each, in shuffled order, and the middle result counts, as a share of the best on the same drive. The number whose worst share across the drives of its type is highest
     is taken; within 10% the lower one. If a drive gets less than 80% of its best, the owner decides with the figures. If C:'s runs are too uneven, only D: counts for SSDs.
   - Reading in the order on disk (L10) and in larger pieces is tested in the same way.
   - E: is never taken offline and gets no scan for this. The owner's decision of 2026-12-02, that cold scans are not timed, holds for everything else. The pauses of RM50 count in no measurement.
   - The owner starts the test, since attaching a virtual drive needs administrator rights. The file is deleted afterwards. The 10% and 80% are chosen.
2. **Failures** (RM12), in all passes, with a list and a Retry for each. Only the listing of one folder waits for the walk. With them, drives that do not answer (RM36). The failures stored before get their reasons
   here, without being news again (RM46).
3. **One read and one decode for each image** that lacks anything RM33 names, the images already in the library included. It waits until the hash storage is built and its tests on made-up data pass. Its design replaces
   `DECODE_ONCE_PLAN`, and the owner confirms it. It also changes two of the owner's decisions in `PLAN`, on thumbnails (2026-10-30) and on borders (2026-11-01). It stores that a photo has been decoded, and by which
   version, and that mark stays when the file changes. So a photo that no longer opens can be told (RM46).
4. **A root's files on every volume it spans** are imported, held and woken, and their disk has its lane, also on a nested mount on Linux and in a mounted folder on Windows.
   Links to single files follow RM47 too, since the link and its file can be on two drives.
5. **Background work gives way** to the window (RM50, `PLAN` M4). First the two tests: whether the lower priority is enough for the processor, and whether the app can tell other programs' use of a drive from its own. That
   uses the Windows performance counters that O10 chose. They need no administrator rights, and are asked for by their English names, since Windows translates the names. It is built before the run over E:.
6. **The library panel** groups its folders under their drive, and the heading is the drive's row.
7. **Speed:** the W and L rows that no stage has named yet, but W9 (RM35), and X1, measured with stage 3's filing in place. The MFT read is added beside the walk, not in place of it, so they are not wasted.

At the end of the stage the user is told to scan once, since a folder last walked before it has no journal position.

**Done when**

- on a made-up library that does not change, a walk killed at each batch and continued gives the same content as one never stopped, and lists again only its frontier;
- each row of RM12's table has a test that ends as the table says, without a restart, and once more with a restart in the middle, with the same tries and due times. They use the fake drive, a forced decoder, a full disk
  and a failed worker;
- with every detection on, an image that has nothing made yet is opened once after the import and decoded once, or twice for a JPEG that goes to the second decoder. Each of RM33's groups of details is read from a made-up
  file that has it, and a version raised for one group reads only that one again;
- a file that grew since its scan, but is quiet while it is read, is stored with the size and time of the open file;
- a photo that was decoded once and is then cut short is told as one that no longer opens, and one that is still being saved is not. Many that fail after a change of the decoder's version give one message;
- a root with a mount inside it is imported to the end, and its bar reaches the end;
- with an import on the same hard disk, 95% of photos open at most 50 ms later than on a quiet drive (a test target). The import has large files and videos among its files. It is also tried while a film plays, during a
  long cut, and with a read that hangs, and the import goes on in all three;
- the number of reads learned for a drive is the same after an hour of browsing during an import, and no pause of RM50 is stored or told as a failure;
- what the process that owns the catalog holds during a scan and each pass stays under a limit written in the test, for 10,000 and for 10 million made-up photos;
- on NTFS a file moved from a folder not yet listed into a finished one, while the scan is stopped, is not marked missing, and neither is one moved during an unbroken scan. The photos of a folder that was deleted,
  with folders inside, are marked missing at the end of a complete scan, and those of one that was moved, with folders inside, keep their data at the new place;
- a photo turned during a scan does not stop it, and a crop only pauses it;
- RM36's tests pass;
- the speed of a rescan and of a first import meets the target written before item 1;
- by hand, once: a run on two drives works on both at once;
- RM40's review of what changed is made.

Then, on the user's catalog: by hand, once, a rescan of E:, stopped halfway, goes on where it was. In it L3's number for hard disks, half of it and double it (within 1 to 32) take turns every 30 s in shuffled order, and only
neighbouring stretches are compared, while every worker lists. The number changes only if another is clearly better, by at least 20%; a smaller gain can't be told from chance in one scan. The run over E: for the hashes is the last point of this stage and of the hash storage.

## Stage 7. Change tracking

Plans: what stages 1, 2, 3 and 6 leave of [NTFS_MFT_SCAN_PLAN](plans/NTFS_MFT_SCAN_PLAN.md); [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md) 3.9 and its rows for the journal;
[VOLUME_OFFLINE_PLAN](plans/VOLUME_OFFLINE_PLAN.md) 7.7; [LIVE_SCAN_VIEW_PLAN](plans/LIVE_SCAN_VIEW_PLAN.md) steps 5 to 15, but for what stage 4 took, designed again after stage 5.

**Before it starts,** one design for the journal pass replaces three texts: `NTFS_MFT_SCAN_PLAN`, `BOUNDED_MEMORY_PLAN` 3.9, and the older 3.9 that exists only at
`14856c5f:docs/plans/BOUNDED_MEMORY_PLAN.md`. It says what wakes the pass. A virtual disk is refused, not placed on its host's disk, so the tests on a scratch volume need a way to admit one. The rules on
hashes move there from the web files. Their full verification that starts by itself, its window of 30 days and their one request for elevation don't, by RM18, RM38 and RM39.

- It is the server's work, with the user's own rights. A pass runs for each library folder when the server starts, when its drive is back, when the computer wakes, and when its volume says that something
  changed.
- In this order: the journal pass together with telling the app's own writes apart; live following; the live view; the elevated helper; the MFT read.
- The helper comes before the MFT read because it also makes or enlarges a drive's journal (RM39), which needs elevation and the user's consent. A new NTFS drive has no journal.
- The helper is a program of its own (RM49). It serves one request and ends with it. Before it starts, the app checks that no other user can write to its folder.
- **The MFT read (RM51) is tried in this order:** on a virtual drive; RM40's review of the helper; on C:, D:, F: and G:, with test catalogs; on E:. On the first four, all files are compared with a walk, not only pictures and
  videos: C: has thousands of locked folders and millions of files with several names.
- **The first read of E: only compares** and changes nothing in the catalog. That comes from stage 6's rescan and is brought up to date from the journal first. Files that change during the read are left out.
- Every difference is looked up on the drive, and its cause is fixed, whether it lies in the read, the walk or the journal pass. If there are very many, a few of each kind come first, and the read is repeated. Until all are
  explained, the MFT read is used on no drive.
- The size of the pieces, the time of the whole read with its sorting, and its memory are measured on these drives. They give each drive's limit.
- Moves and replaced files are recognised from the journal (RM43). The records that each way of saving leaves (stage 1's list) are looked at before it is built.
- After a gap, or without a journal, RM18 holds. The reread compares hashes, so it waits for the run of the hashes over E:.
- No full rescan starts by itself (RM38). What this roadmap leaves to "the next full scan" waits for one that the user starts. The row of a drive says when it was last scanned in full, and since when changes may
  be missing.
- On Linux the user starts the scans, until changes are followed there (Later).

**Done when**, on an NTFS drive with an active journal and with no elevation, unless a point says otherwise:

- a file added, changed, renamed, moved or deleted shows within 5 s (a test target), and so does a renamed folder;
- the same changes, made while the server was stopped or the drive away, are found when it is back, without a full walk, as long as the journal still holds the last position;
- the app's own writes start no import, and a change by another program during such a write is still found;
- where there is no journal, or it no longer holds the last position, the app says so and does what RM18 says. The drive is followed from there on also when the scan is refused. Its row shows since when changes may be missing, when it was last scanned in full, and how far back its journal goes;
- after a journal that was deleted and made again, once the user scans, all files are read again, and that goes on after a stop. After a forced gap only the files changed in it are, with the elevated helper if the test
  on the scratch drive shows that it is needed (RM18);
- a change that no journal records is found by a scan the user starts, and neither a start, a gap, a date nor a drive's return starts a full rescan by itself;
- a folder that holds a name the journal doesn't explain is taken in, and a scan is offered at it;
- a rated photo keeps its data when it is moved by a rename on one drive, also while the server is stopped. Moved by a copy and a delete, on one drive or to another, it is in the list of missing photos with its data, and
  "Locate" gives them to the new file. A copy whose original stays or goes raises no question;
- what the server holds does not grow with the library.

And with the elevated helper:

- it does only its requests, the MFT read, making or enlarging a journal, and, if RM18's test shows that it needs the helper, the list of files changed in a gap. It refuses every other request, volume and caller. No elevated process is left after a request. When elevation is refused, the app goes on
  without it. The consent window is tried by hand;
- the MFT read and a walk of the same drive give the same files, links, folders, and failed and skipped folders, by file reference. Sizes and times differ only where the listing is stale. No difference of the first read of
  E: is left unexplained;
- a read made wrong by the test, with files left out or with false sizes, is dropped by the check, and the scan walks;
- a read that is paused goes on at its next piece and finds what changed meanwhile. The drive can be ejected during a read. After a restart the read starts over;
- a new library folder with more folders than the drive's limit goes over from the walk to the read, and one with fewer is only walked;
- without the permission, or while Windows' question is open, the scan walks. Whether that question comes to the front is tried by hand;
- no name from outside the library or from a locked folder is in the catalog or a log, and no temporary file is left;
- after a forced gap the app offers the scan and a larger journal together, and on a drive without a journal it offers to make one. A larger one loses no change, whether or not its ID stays. After a no it asks again only
  at the next gap, and "Don't ask again" holds (RM39);
- RM40's review of the helper is made before its first use on a real drive, and that of what changed at the end.

## Hash and pair storage

Plans: [CATALOG_SIZE_PLAN](plans/CATALOG_SIZE_PLAN.md) B1 to B4 and B6; [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md) phase 5 and its rows for hashes and pairs.

**RM14.** Not a stage but a gate: how hashes and pairs are stored is designed again before duplicates detection runs on E:. The tables are decided before stage 3 begins, because hashes kept in the photo's own row
make the grid's pages about 70% larger (B1), and stage 3's conversion makes them empty. The detections write them from then on. The rest, the pairing above all, can be built at any point after that. The passes run over E: once the shared read of stage 6 is built too, so that E: is read
once, for everything RM33 names.

- The catalog is about 48 GB. With the present design it would grow to about 120 GB after every pass, placeholders and borders included, about 32 GB of it pairs between identical files. With all the changes
  the estimate is about 93 to 111 GB (calculated), with RM29's key, RM33's details and stage 3's sort tables counted. Without B2 and B3 it is 16.5 GB more.
- B6 stores no pair between pictures with the same pixels: one picture stands for them. To design: how the others take over its pairs, what happens when it goes, and whether pairs in a large group of
  near-identical pictures are capped (R-109 of `REVIEW`).
- B2, one image hash in place of four, saves about 10 GB, and first needs a measurement of what it misses. That comes before stage 3, since it decides the table.
- B3 needs the two hash indexes that `BOUNDED_MEMORY_PLAN` 6.5.6 drops. One of the two gives way.
- The pairing may hold neither every picture in memory, about 26 GB by calculation, nor the pairs it finds, which grow with the square of a group of copies.
- The hash of a file's bytes also serves the web client's image addresses and RM18's reread. So it is made with the shared read whether or not duplicates are looked for. The switch covers the pixel hash, the image
  hash and the pairs.
- Each image is decoded once, at full size (RM32), on the processor (RM31). Its rule for errors, its test images and the faster resizes come before the run.

**Done when**, on a made-up library with groups of tens of thousands of copies:

- no pair is stored between pictures with the same pixels, and the Duplicates filter still lists all of them;
- memory does not grow with the library or with the size of a group, and each write is bounded in rows and in time;
- a page of the grid reads no more on a made-up catalog with hashes than on the same one without;
- a picture over the decoder's memory limit is listed as too large.

Then, after the run over E:, the catalog's size is measured again and compared, object by object, with the estimate above.

## Alongside

A sweep skips code that an open stage is about to replace.

| Work | Plan | Waits for |
|---|---|---|
| Lints, phase by phase | [CLIPPY_LEDGER](plans/CLIPPY_LEDGER.md) | — |
| CodeQL | [VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phase 8 | — |
| Tests that keep the types from slipping back | [VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phase 8 | The types of stages 2 to 4 |
| Error reports: the pipeline without network, the audit of call sites, Qt messages, symbols (phases 1, 2, 4 and 7), in this order and not the plan's own, as RM52 changes them; `just deny` once a week | [SENTRY_PLAN](plans/SENTRY_PLAN.md) | Phase 7's check on a real dump waits for stage 5 |
| Keyboard and screen reader, but for what stage 4 takes | [FOCUS_LEDGER](plans/FOCUS_LEDGER.md) | — |
| What the restyle left: the owner's choices, among them one filter style of seven | [UI_RESTYLE_PLAN](plans/UI_RESTYLE_PLAN.md) | The owner |
| RM42's test | [VIDEO_PLAYER](plans/VIDEO_PLAYER.md) | Stage 1's helpers. It comes before stage 5's design is finished |
| Video playback: the app's own player (RM42), in place of the stopgap that decodes on the CPU where the GPU has no AV1 | [VIDEO_PLAYER](plans/VIDEO_PLAYER.md) | Stage 5 |
| Build flags for speed. A flag that needs a newer processor is chosen again with the oldest one supported (Later) | [NIGHTLY_AND_BUILD_FLAGS_PLAN](plans/NIGHTLY_AND_BUILD_FLAGS_PLAN.md) | Stage 6, to be measured on the code that stays |
| Qt's font fallback | [FONT_FALLBACK_PLAN](plans/FONT_FALLBACK_PLAN.md) | — |
| Instruments and tracing: the G and O rows that no stage names, and V1, V2 and V4 | [FIRST_IMPORT_FOLLOWUPS_PLAN](plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md) | — |
| Tests, lints and small rows of the memory plan | [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md) | — |
| Measurements: the performance baseline, a run on two drives, device checks | [PROFILING_PLAN](plans/PROFILING_PLAN.md), S-16.4 of [REFACTOR_LEDGER](plans/REFACTOR_LEDGER.md), V5 of [MULTI_DRIVE_LANES_PLAN](plans/MULTI_DRIVE_LANES_PLAN.md) | The user's drives, for some |
| Everything small | [OPEN_ITEMS](plans/OPEN_ITEMS.md) | — |

## Later

Not in order. The first is chosen when stage 7 is near.

| Feature | Plan | Needs |
|---|---|---|
| First release to other people | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 12.11 to 12.13 | The owner's decision to release (RM41); the notices of the bundled parts; an installer that puts the elevated helper in a folder only an administrator can write to, and runs Microsoft's own installer for the Visual C++ runtime, whose DLLs are not in the package; signing and updates; the oldest processor supported; who receives the error reports; versions frozen |
| Near-duplicates, the project's first goal | [PLAN](plans/PLAN.md) (M0, M3, M5), [TIER2_ANN_BAKEOFF_PLAN](plans/TIER2_ANN_BAKEOFF_PLAN.md) | The hand marks and the index comparison, which can start now. The comparison takes the candidates of both `PLAN` and `DATABASE`, and only those whose memory does not grow with the library. Then a model runtime; the design of the models' own run, apart from the first read (RM33); the hash and pair storage; `PLAN`'s decisions 3 (mirrors) and 4 (heavy crops) and the trimming of 6; disk room, about 100 GB, which fits (RM20), and about 226 GB more (calculated) for the semantic model, which does not |
| Web client on the phone | Stage 5's design | Stage 5; the choice of its interface; network access, login, certificates, and a test on the phone |
| Several photos picked at once | [PAGED_GRID_PLAN](plans/PAGED_GRID_PLAN.md) 5.6, [MERGE_PLAN](plans/MERGE_PLAN.md) | Stage 4 |
| Other shared pieces: stacks, tags and captions written to files, a history for each file | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 3.3, 5.4, 7.1, 10.9 | Stage 4 |
| Deleting photos to the Recycle Bin, recently removed, undo | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) | The history; what happens to a rating when a photo's last link goes |
| Integrity check of the photos, then move and archive | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 10.3, 10.5, 10.7 | Stored hashes. The check comes first, so that files are known good before any is moved |
| Work on stacks: edits as new files, RAW with JPEG, brackets | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 7 | Stacks |
| The other library features | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md), in its own order, but for 12.2 (missing files), which stage 1 builds as "Locate" | Each its own |
| Search in captions, tags, cameras and albums | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 4.1 | None of the four exists yet. Only captions wait for a search engine; the others are looked up in the catalog (RM13) |
| Merge, then upscale | [MERGE_PLAN](plans/MERGE_PLAN.md), [UPSCALE_PLAN](plans/UPSCALE_PLAN.md) | Several photos picked, stacks, a PNG encoder; for upscale a model runtime and the licence of its weights |
| Image quality | [IMAGE_QUALITY_PLAN](plans/IMAGE_QUALITY_PLAN.md) | Images labelled by the owner and a prototype, which can start now; a decode at full size; duplicate groups for its last phase |
| Languages | [LANGUAGES](plans/LANGUAGES.md) | Its phases 1 to 3; stage 2's typed errors, which are its phase 5; the owner's review of pt-BR, the second language |
| HEIC, AVIF, RAW and JPEG XL | [PLAN](plans/PLAN.md) | The decoders, under stage 1's size check; a new scan; for RAW also sidecar files and stacks |
| Semantic search, a map of similar pictures, near-duplicate videos, format conversions, gallery-dl, HDR posters, browsing any folder, ratings written into videos, a vision model as judge of hard pairs, packed thumbnail files | [PLAN](plans/PLAN.md) | A plan each; the first two need the embeddings |
| Following changes on Linux | — | Stage 7; a plan |
| Taskbar progress | [TASKBAR_PROGRESS_PLAN](plans/TASKBAR_PROGRESS_PLAN.md) | Stage 5 |
| A second reverse image search | [REVERSE_SEARCH_ENGINES_PLAN](plans/REVERSE_SEARCH_ENGINES_PLAN.md) | The owner's choice of engine; a probe |
| GPU thumbnails | [GPU_BATCHED_ENCODER_PLAN](plans/GPU_BATCHED_ENCODER_PLAN.md), [GPU_BATCH_FEASIBILITY](plans/GPU_BATCH_FEASIBILITY.md) | The open checks of the study. Hashes stay on the processor and at full size (RM31, RM32) |
| ExifTool in Rust | [EXIFTOOL_RUST_REWRITE_DESIGN](plans/EXIFTOOL_RUST_REWRITE_DESIGN.md) | A project of its own; its licence |

## Cleaning up the plans

Nothing here has started. One group at a time, each shown to the owner before it is deleted. The row-by-row findings on the plans are in `D:\PhotoGallery\dev\roadmap-review`, and are kept until the cleanup is done.
Which statement of which plan each rule above replaces is in `0eaa1bf3:docs/ROADMAP.md`.

**Before a file is deleted or moved, in the same commit:**

1. Each row is checked against the code and gets one outcome:
   - done or overtaken: dropped, and the commit message says why;
   - work of a stage: to that stage's plan;
   - a question for the owner: to [Open questions](#open-questions) if a stage waits for it, else to `OPEN_ITEMS`;
   - refused, or an accepted risk: to `docs/reference/`, with the reason;
   - anything else: to `OPEN_ITEMS`.
2. Its decisions and measurements still in force move to `docs/reference/`, with their IDs. One that a rule above replaces is marked with it, or left out. IDs that code cites and the file no longer has are looked up in
   the commit that had them: `31c22647` for the job audit, `6933bb76` for the lanes.
3. Everything that cites it is changed: code, SQL, tools, `Justfile`, `Cargo.toml` and `deny.toml`, `site/`, `eval/`, READMEs, reference documents, other plans. Many comments give only an ID ("LD23", "D-L27", "D11"), so
   the IDs are searched for, not only the file's name. A comment states the reason itself; only history is cited as `commit:path`.
4. The statements of `baseline.sql` and of a migration never change. Their comments are changed like any other, since the schema check ignores comments.

**Order.** A row never moves to a file that is itself to be deleted. So: the checker; `DOCS_STALENESS_REVIEW_PARTIAL`; the ledgers; `MOUNT_POINTS` and `VOLUME_OFFLINE`; the lanes; the built plans; then those that go with
a stage. Any other plan goes the same way when its last row is closed.

| Group | Files | What must move first |
|---|---|---|
| An unfinished review: delete | `DOCS_STALENESS_REVIEW_PARTIAL` | Its questions for the owner. Those on stage 2, the window's writes thread and `Settling`, go to its design. Many of the others concern files that are deleted too, so they go to `OPEN_ITEMS` |
| Ledgers: split by where each row belongs, then delete | `REFACTOR_LEDGER`, `REVIEW`, `REVIEW_LEDGER`, `NOTIFICATIONS`, `PROFILING`, `THUMBNAIL_RESAMPLING`, `CODEBASE_REVIEW_VALIDATION`, `CONSISTENCY_PROGRAM`, `BACKGROUND_JOB_AUDIT_FIXES`, `LINT_TOOLS` | The audit's decisions, and F-48 of `REFACTOR_LEDGER` on what belongs in QML, to reference. `LINT_TOOLS`: clippy matters to the clippy ledger, the rest to `OPEN_ITEMS` |
| Mostly built or stale: reduced, then deleted with their stage | `MOUNT_POINTS` (6), `VOLUME_OFFLINE` (7) | `MOUNT_POINTS`: a mounted folder as a root and following links to stage 6, and what is left of its step 7 to stage 1, as part of "Locate". Its decision 8, on cloud folders, is replaced by RM16. `VOLUME_OFFLINE`: 6.8, the write states, 4.8, 10.11 and 13.12 to stage 1, 8.6 and 8.7 to stage 4, 7.7 to stage 7, the rest to `OPEN_ITEMS` |
| Lanes: delete | `LANE_FORMATION`, `LANE_TOTALS`, `MULTI_DRIVE_LANES` | Their decisions, to a new `LANES.md` in `docs/reference/`. RM36 changes D-L2, D-L4 and D-L12 of `LANE_FORMATION`, and RM12 replaces D23 of `LANE_TOTALS`. The plans number theirs alike, so two of them get prefixes (`D-T`, `D-M`). 147 lines of code cite `D-L` IDs, and some 50 to 60 more the others. Their open rows: nested mounts to stage 6, "database is locked" to stage 2, the second probe is answered by RM36, the rest to `OPEN_ITEMS` |
| Built: delete | `HEADLESS_SESSION`, `STORAGE_AND_CLEANUPS`, `DISK_ORDER_READS`, `IMPORT_TRACING`, `SCAN_OPTIMIZATION`, `FOLDER_NAME_ORDER`, `VERDICT_FIX`, `QML_FUNCTION_PLACEMENT`, `UI_UX` | Each has tests, measurements and decisions to move. The large ones: `IMPORT_TRACING`, its field contract to `LOGGING.md`, its decisions Q1 to Q9, and what the code cites of its defects D-1 to D-11; `VERDICT_FIX`, the choices it asks the owner to confirm; `FOLDER_NAME_ORDER`, its figures and refused options, to the paged grid's plan; `SCAN_OPTIMIZATION`, what was never measured; `UI_UX`, a few leftovers |
| Delete with their stage | `SECURITY_FLOW_REVIEW` (1), `SECURITY_HARDENING_FIXES` (2), `GRID_LOAD` (4), `TYPE_MISMATCH_VALIDATION` and `QT_SENTINEL_SWEEP` (4), `FAST_FIRST_IMPORT`, `DECODE_ONCE` and `IMPORT_READS` (6), `UI_RESTYLE` (when its choices are made) | `FAST_FIRST_IMPORT`: what stage 2 borrows moves in stage 2; the bulk writer's design, to the MFT plan. `GRID_LOAD`: its LD decisions still in force, to `IO.md`; its bug, that a window with a far selection never stops drawing, and its Linux check (R6) to `OPEN_ITEMS` now. `UI_RESTYLE`: its rules (section 2), to reference |
| Not finished: keep | `CATALOG_SIZE` | Reduced to D1, A1 (W10) and the hash storage. A3, A4 and B5 to `OPEN_ITEMS`; the refused A2 to reference |
| Kept, but sorted | `OPEN_ITEMS` | Only what is left stays, in three lists: needs code or a decision, needs a run, needs a person |
| To reference | `DATABASE`, `VALUE_PROVENANCE_IDEAS`, and `scan-optimizations-validation` from `docs/webclient/` | `DATABASE`: its open measurements of engines are closed (RM15), and "attached" is corrected (RM13). Line citations become names, and the folder's README lists them. `STORAGE.md` is corrected with it |
| Ideas out, then delete | `UROCISSA_COMPARISON` | Three ideas, to the paged grid and the memory plan |
| One design in place of five | `WEB_CLIENT`, `WEB_CLIENT_DESIGN`, `WEB_CLIENT_RECONCILED`, `WEB_CLIENT_TECH_DECISIONS` and `INCREMENTAL_SYNC` in `docs/webclient/` | With stage 5. The rules for stage 7 move first |
| Goals and design only | `PLAN` | Its milestones and later list are here, and the open decisions found so far are under Later. Two decisions change when the owner confirms the shared decode (stage 6) |

Tasks found in `docs/eval` and `docs/reference` move to `OPEN_ITEMS` the same way. So do these, now: the folder dialog's start folder (step 6 of `MOUNT_POINTS`), "Not planned anywhere" of `IMAGE_SIZE_PLAN`, the handler that
held the window for 823 ms, the focus keys, the reference pictures, and the look of a missing thumbnail.

**Known errors in the plans that stay,** corrected when the plan is next worked on:

- `VIDEO_PLAYER` lines 39 and 910 say that the pinned FFmpeg must not be distributed because of libzvbi. The present build is made without it.
- `NTFS_MFT_SCAN_PLAN` 1.10 and 1.11 say "built", which is wrong.
- `MOUNT_POINTS_PLAN` line 43 says that a cloned disk gets a new identity, which is probably wrong (stage 1 tests it).

### Where the rows of two shared plans go

Every open row found of `BOUNDED_MEMORY_PLAN` and `STARTUP_PLAN` has one home. Step 1 above is the safeguard for one that is missing here.

| Home | `BOUNDED_MEMORY_PLAN` | `STARTUP_PLAN` |
|---|---|---|
| Stage 1 | 2.1.29 with 4.3.9; 2.2.7 to 2.2.10; 2.2.14 to 2.2.16, with `built_token` of 2.1.15; 3.1.8; 3.1.9 as RM16 changes it; what is left of 1.1.5; Q-R1 with its option (a); 8.1 | 8.1, 8.3 |
| Stage 2 | 1.2.8 with 8.3.6 and the read census of 8.2; 1.2.9; 1.4.6 to 1.4.12; 2.1.28 with 3.5.4 to 3.5.6; 3.1.7; 3.4.4 to 3.4.6 with 2.1.27; 3.4.8; 7.15.2. In the scan design: 2.1.19, 2.1.21, 3.1.5 | 7.1, which is also 2.5.9 of the other plan; 7.2 to 7.5; 8.2, 8.4 |
| Stage 3 | Pre-1.3 and Pre-4.2 first; 2.1.24; 2.1.25 with 2.5.12 to 2.5.14; 7.16 | — |
| Stage 4 | 1.7.4, 7.2, 7.11, 7.12, 8.4 | 6.2 of "Phase 6 as the order uses it" |
| Stage 5 | — | 9.1 |
| Stage 6 | 1.6.7; 1.6.8 without `detachable()`; 2.1.23, 2.1.26, 2.5.10, 2.5.11 and 4.1.8 as one piece; 2.6.5; 3.4.7; 4.3.7, 4.3.8, 4.3.10; 4.4.4, which is also 4.5.4; 4.6.5 to 4.6.7; 4.7.3 | — |
| Stage 7 | 1.6.10, 1.8.7, 2.1.20, the journal's side of 3.1.5, 3.9 | — |
| Hash and pair storage | 1.7.5, 1.8.8, 2.1.22, 4.1.7, 2.6.6, 2.6.7, phase 5, 6.5.4, 6.5.6, the pairing's part of 8.6 | — |
| Alongside | 1.2.10, 1.3.3, 1.8.6, 2.2.18, 2.5.15, 2.5.17, the rest of 8.2, 8.3.4, 8.3.5, 8.5 | — |
| Later, near-duplicates | 6.1 to 6.4, 6.6 to 6.8 | — |
| `OPEN_ITEMS` | Pre-1.2, Pre-2.7.2, Pre-2.8, Q-SC1 | The timing of 1.1, 1.2 and 2.2; the windowed looks of 1.3, 4.2 to 4.5 and 5.3; the two scenarios of 4.2; the Linux build of 5.4; the first frame of 5.5 |
| With this cleanup | Pre-1.4 | 9.2 |

These are closed:

- by RM11: 7.4 to 7.10, 7.13, 7.17, 2.5.16, Q-G2 to Q-G4, and `STARTUP_PLAN`'s phase 6 but for 6.2 of "Phase 6 as the order uses it";
- by RM10a: 2.3;
- by RM9: 2.1.13, `view_epoch` (2.1.15, 2.2.13), 6.5.5, and 7.1.3 to 7.1.5;
- by RM37 to RM39: Q-S3 to Q-S7, `detachable()` of 1.6.8, and the journal's part of 8.6;
- with no use or no content left: 1.6.9, 1.8.5, 2.1.30, 7.14;
- because something else does the work: Pre-2.4 to Pre-2.6, Pre-3.3, 2.1.16 to 2.1.18, 3.2.4, 3.2.5, 7.3;
- because they are built, though the plan says not: 1.8.9 for the passes, 2.2.17, 2.7, 3.1.10.

And in the other plans:

- `LIVE_SCAN_VIEW_PLAN` 2, its tests for a possible match included, and 3: RM19 and RM28;
- `NTFS_MFT_SCAN_PLAN` O1, the probe walk, and the join and temporary files in the helper: RM51; O3 and the verification walk: RM18 and RM38; O4: RM28 and RM47, since nothing is matched across drives any more; 4.3: RM39; 6.4: done; 1.12d and 1.13: they are `VOLUME_OFFLINE_PLAN`'s;
- `FIRST_IMPORT_FOLLOWUPS_PLAN` C1, C11 and C13 for other processes: RM7; what is left of C12: stage 1; R2's interim: stage 6;
- `GRID_LOAD_PLAN` R4, R5 and R8: RM11 and stage 4;
- `LIBRARY_FEATURES_PLAN` 12.2, which finds missing files by their hashes: RM28 and RM46;
- `IMPORT_FAILURES_PLAN` 5.6: RM44, RM12 and RM36;
- `NOTIFICATIONS_PLAN` D1: RM46;
- `SENTRY_PLAN` O1 to O3, O5 and O7, the dialog of its D1, and the complete library and the second `gallery.exe` of its D3: RM52;
- `VOLUME_OFFLINE_PLAN` Q1 and 7.8: RM44;
- `PAGED_GRID_PLAN`'s two instances and big folder moves: RM7 and RM6;
- `TYPE_MISMATCH_VALIDATION` 3: RM45;
- `CATALOG_SIZE_PLAN` D1's rule for names that differ by case: RM30;
- `VALUE_PROVENANCE_PLAN` 8's fuzz run: RM40. Its phase 9 is done for each phase, with its stage;
- `QT_SENTINEL_SWEEP`'s order against 7.9: RM11.

### Live documents

`tools/check_doc_refs.py` is extended first. A document is a record if it has the record header, and live if not; the two lists in the tool go. In live documents, links and their anchors are checked, a plan named without a
path must exist, and a file not made yet carries a mark that fails once it exists. Then this file drops its header, and a plan does when its stage, or its work under Alongside, starts, with its line numbers replaced by
names. Plans under Later stay records.

## Open questions

None. A question for the owner that a stage waits for comes here, with the stage and the leaning.
