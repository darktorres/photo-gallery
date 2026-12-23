# Roadmap

> Record: content as of commit `5eeb192d`, 2026-12-23.

What is built next, in what order, and the rules that span several plans. The design and the status of a piece of work live in its plan. Where a plan
disagrees with this file, this file wins and the plan is corrected.

**Rule for every choice:** the most proper design. Churn and effort are no criterion.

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
| RM1 to RM44 | Here, under [Rules](#rules) |
| C, D10 to D14, G1 to G6, L, O1 to O27, R, V, W, X | [FIRST_IMPORT_FOLLOWUPS_PLAN](plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md) |
| G13, G14 | [PAGED_GRID_PLAN](plans/PAGED_GRID_PLAN.md) |
| LD | [GRID_LOAD_PLAN](plans/GRID_LOAD_PLAN.md) |
| SEC | [SECURITY_FLOW_REVIEW](plans/SECURITY_FLOW_REVIEW.md) |
| "Item" 1 to 13 | [SECURITY_HARDENING_FIXES](plans/SECURITY_HARDENING_FIXES.md) |
| D1, A1 to A4, B1 to B6 | [CATALOG_SIZE_PLAN](plans/CATALOG_SIZE_PLAN.md) |
| Another ID | Its plan is named beside it. The web files use some O numbers twice, so their file is named too |

| Word | Meaning |
|---|---|
| Pairing | Finding which new row is a known photo that moved or was saved over, so that it keeps its rating |
| Waiting find | A new file that could be a known photo, kept apart until that is decided |
| Frontier | The folders that a stopped walk still has to list |
| Filing | Putting a photo into the sort tables of the paged grid |
| Preparation | What is done to a catalog before the app opens it: migrations and rebuilds |
| Journal | The change journal that NTFS keeps on each drive |
| Edit log | The app's own file beside the catalog, where the user's edits wait while the catalog is busy |
| The user's data | Ratings, verdicts, fix marks, border marks and turns, with those still waiting to be written into files |

## Order

| Stage | Outcome | Waits for | State |
|---|---|---|---|
| 1. Protect photos and the catalog | No crash, stop, damaged file or failed step loses a photo, a rating or the catalog | — | Not started |
| 2. Foundations | One process owns the catalog, one thread writes it, and a user's edit does not queue behind background work | Stage 1's opener. The rest of the order is a priority | Not started |
| 3. Paged grid, catalog side | The catalog gives any page of any folder in any sort and filter | 2. Reading pages in name order can start before it | Not started |
| 4. The new grid in the window | Any folder opens at once, and the window's memory does not grow with the library | 3 | Not started |
| 5. Server split, local only | The server owns the catalog and the jobs, and the desktop is its client | 2, 4 | Not started |
| 6. Import | A stopped import goes on where it was, and a failure is tried again when its cause is gone | 2; its shared decode also waits for the hash storage | Not started |
| 7. Change tracking | Changes on disk are noticed without a full walk, and appear as they are found | 5, 6; the reread after a gap (RM18) also waits for the hash storage | Not started |
| 8. Features | See [Later](#later) | Each states its own | Not started |

- The walk and the failures of stage 6 can move up to any point after stage 2. If they are built before stage 5, their stop and resume are tested again on
  the server.
- The new grid comes before the split. Otherwise the whole list, 7.8 GB, would have to be sent to the desktop, by code that the new grid then deletes.
- Code health runs beside all stages: see [Alongside](#alongside).
- A migration gets its number when it is built. Plans don't number migrations ahead of time.

### Gates

| Before this | This is done |
|---|---|
| Duplicates or border detection runs on the E: catalog | The hash and pair storage and the shared read are built, with everything RM33 takes from a file. Until then both stay off for that catalog, and neither unreadable preferences nor `pg-driver` turns them on |
| Stage 2's scan tables are made | The scan design is written, RM28's marks included, and the test of RM27's finished folders has passed |
| Stage 2's messages are defined | The types they carry exist, and a short contract is written: names, change numbers, edit IDs, error codes, order, withdrawal |
| Stage 3 begins | The tables for hashes and pairs are decided, though not built |
| Stage 5 begins | Its whole design is written |
| A stage is finished | Its review by RM40 is made, and what it found that endangers photos, ratings, the catalog, access or private data is fixed |
| The user's catalog is converted | The conversion is reviewed (RM40), and the user's data is backed up (RM20) |
| A helper process, the server on the real library, the elevated helper, or network access is first used | It is reviewed (RM40) |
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

#### RM40. Security reviews

| When | What is reviewed |
|---|---|
| Stage 1, before each part is rewritten | The old code that changes photos |
| The end of every stage | What changed in the reviewed code |
| Before every conversion of the user's catalog | The conversion |
| Before first use | The helper processes (stage 1), the server on the real library (stage 5), the elevated helper (stage 7), and network access (later): login, encryption and rights |

- **Few doors.** Only named modules may write or delete files, change the catalog or use the network, and `just lint` refuses those calls elsewhere. The one
  helper for photo writes (stage 1) and the one writer (stage 2) are such doors. A text search is no substitute, since it misses code that writes through
  helper functions.
- **Read in full once:** those modules, the code that decides what they write or delete, the code that reads data from outside, and the code that sends data out.
- **After that, the changes:** each changed line with its whole function and direct callers. Purely mechanical changes are skipped.
- One data file records which version of each file was read.
- In the forks of the build, the owner's own changes are reviewed. SQLite runs outside the helper processes, so its fork is reviewed with the catalog.
- The reviewer is not the session that wrote the code, and each finding is checked against the code.
- What endangers photos, ratings, the catalog, access or private data is fixed before the stage ends. The rest becomes rows of `OPEN_ITEMS`. The repository is
  public and stays so, and a new weakness that others could exploit is kept outside it until it is fixed.
- The fuzz targets run weekly in a workflow of their own, apart from CI. Their inputs are kept, and are always generated, never the user's photos. From stage 1
  they also decode whole pictures of every format, and videos.

### The catalog

- **RM15.** SQLite is the database engine.
- **RM35.** The triggers that keep the counts run during a first import too, so there is one way of counting. If stage 3's counts make imports noticeably slower,
  all of them are looked at together.

#### RM6. The writer

**Who writes**

- One thread is the only code that begins a write transaction on the catalog. It is in the process that owns the catalog: the desktop until stage 5, then the
  server. The code that opens connections keeps this rule, not every caller.
- Every other connection is opened read-only (`SQLITE_OPEN_READONLY`; `query_only` would also refuse temporary tables), except the checkpointer's. Checkpoints run
  on a thread and a connection of their own. The preparation and a rebuild write before the writer starts.
- The thumbnail cache, the search file and the file of a filtered list's matches are files of their own, each with its own writer. The preferences file keeps its
  own worker. The session is in the catalog, so the writer stores it.

**Order and bounds**

- Work goes in classes: the user's edits, then the filing of edited photos and the services, then jobs. After a bounded number of edits a job is served, so jobs
  never starve.
- What a write depends on is read again inside its transaction, and decided there.
- No transaction opens a file, waits for a drive, or does work that could be done before it. Each states its bound, in rows and in time.
- Some statements can't be cut: `CREATE INDEX`, `REINDEX`, dropping a large index or table, and adding a check to a large table. `VACUUM` also needs every other
  connection closed. Everything else is done in pages.
- These grow with a folder or the library and must be cut: adopting hidden folders at the start; beginning, finishing and discarding a removal; a folder that
  moved with all its files.
- New derived data is a table filled in batches, not an index built in one statement.

**Edits while a long statement runs**

- A rating, verdict, mark or turn goes to the edit log, which is flushed before the edit is answered, as the inbox's file is.
- Entries are applied in order, before any later edit of the same photo, and each is decided again. One that is refused is told to the user. What a crash leaves is
  applied before the first list is read.
- An entry names its catalog's ID (RM8), its photo and that photo's version. After a restore or a rebuild, one that does not match is listed for the user, and
  never applied by a guess.
- An edit that can't be saved in the edit log either, as on a full drive, is told at once, and the photo shows its old value again.
- The photo shows the edit at once. Lists, filters and counts follow when it is applied. Adding or removing a folder waits, and says so.

**Answers and the end**

- A reply says what was committed and at which revision, so a read can tell whether it includes it. Some callers need the reply only once the write is on disk.
- A write still waiting can be withdrawn; one that has begun is finished. A panic rolls back, answers its caller and leaves the writer running.
- The writer stops last. No accepted edit is dropped at the close.

#### RM7. The owner's lock

- One process owns a catalog. It holds an exclusive lock on a file of its own beside the catalog, from before the preparation until its last connection is closed.
  Its connections share that one hold.
- If the lock can't be taken, for whatever reason, the catalog is not opened, and the message gives the reason.
- The holder is named from a second small file, since a locked file can't be read by others. A holder that is frozen keeps the lock: the message says so, and how to
  end it. When another Windows user has the catalog open, it says that. The system frees the lock when its holder ends.
- The repo's own scripts that open a catalog take the lock too, or work on a copy. Other programs, such as a database viewer, can't be kept out: when one blocks the
  catalog, the app waits briefly and says so, and no accepted edit is lost.
- `pg-driver` takes it for every command that opens a catalog, `status` included, and so does a screenshot run. Commands that only read logs don't. From stage 5
  `pg-driver` asks the server, or needs it stopped.
- A second launch brings the open window forward, or waits for one that is closing.
- The lock holds within one operating system. Windows and WSL don't see each other's locks.
- It makes these needless, and they are removed: the wait of up to 10 minutes for another instance's keys, the rechecks every 30 s, and the watcher for another process
  in `GUI_THREAD_PLAN`. `two_instances.rs`, which wants two runs to succeed, is rewritten.

#### RM10. Migrations

Every catalog change is a migration, and the baseline is frozen.

**RM10a.**

- After a migration the layout is that of a new catalog: no column left unused, and nothing left to fill that the catalog itself can give. Every table is `STRICT` and
  has its checks, `links`, `files` and `analysis` too.
- A small change is made in place, in one transaction with its version. Adding a plain column is quick at any size. Adding one with a check, dropping an index,
  dropping a column and filling a column all grow with the table.
- A change that rewrites a large table builds a new file beside the old one, in steps that a stop or a crash can continue. The old file keeps its name and content until
  the swap.
- It uses the rebuild's code, changed so that:
  - a row that breaks a constraint stops the migration. Such rows are listed, and the old catalog stays in use;
  - every fact is carried, `folders.directory_id` too, and only what the catalog can give is made again. A test compares the old and the new, table by table;
  - the old file is renamed only at the swap.
- File, link and folder IDs stay, and so does the catalog's ID (RM8), so the edit log, the search file and the clients still fit.
- The user's data is backed up first (RM20). The old file is kept until the user deletes it. Going back to it needs the older app, and the app says which later changes
  are missing and offers them from the backup.
- Large changes are combined into one run, also over several versions. A migration reaches the user's catalog only when its stage is finished: until then a build refuses
  to convert it, and is used on a test catalog, or on the copy that stage 3 measures.
- The time is measured on a made-up catalog of the user's size first.
- A new version of the analysis that would read all photos again asks the user first, with its reason and its likely time. The old results are used until then.

#### RM20. Backups and free space

**What a backup holds.** The user's data, and the rating each file was last known to hold, since the import otherwise takes an old rating from the file; saved views,
library folders and settings; and what is set aside (RM21). With each photo go its place, identity, creation time, size and time. A backup is a file of its own with its
own version, so a later build can read it. It takes about 100 MB for a million photos.

**When.** Once 24 hours have passed since the last, or at the next start, without waiting for the app to be idle; before a migration, a rebuild, a restore and the removal
of a library folder, where the catalog can be read; and when the user asks. One that equals the last is dropped.

**How many.** 7 daily, 4 weekly and 12 monthly. Older ones are deleted by the app, and the rule is shown in the settings. When ratings or marks drop by much and the app
can't explain it, as it can after a folder is removed, it warns and deletes none. Each backup is read back once written, and one that fails does not count.

**Where.** On the catalog's drive and on a second disk, in a folder the user can change. If the second is away, it is brought up to date when it is back. A cloud or
network folder can be a further copy; the user is told that it shows the names of folders and files to that service.

**Restore.**

- The state before it is backed up first, so it can be undone.
- A turn is restored only if the photo's file is unchanged since the backup, since the turn may have been written into it. The others are listed.
- What belongs to a photo that the catalog doesn't have yet waits until a scan finds the photo. If the match is not certain, the user is asked.
- No old write is queued.

**Free space.** 20 GB, or 5% on a drive smaller than 400 GB. A job starts only if its own need fits above that, and looks again while it runs. Below it, background jobs
pause, and go on by themselves when there is room; the user's edits go on. Every drive a job writes to counts, also the one with SQLite's temporary files, which is C: until
C12 moves them.

### Clients, lists and search

- **RM3.** The web client reads the paged grid's pages and keeps no copy of a list. So it has no exact scrollbar and lays out no whole list.
- **RM34.** Thumbnails are JPEG, at exactly the height a client's grid shows. There is no set of fixed heights, for the desktop or for a web client.

#### RM8. Names

- A **place** says where a page starts, and holds when its photo is gone: the sort's value or none, the folder's key, the name's key, the exact name, the volume's serial,
  the file reference, and last the link's ID, which only parts what is otherwise equal. A sort by date also says which kind of date.
- A **link ID** names an entry: selection, details, path, Reveal, delete, rename, move.
- A **file ID** names the picture: thumbnails, ratings, verdicts, marks, turns, crops.
- IDs hold only within one catalog. A catalog that is restored or made again gets a new catalog ID, and a client then drops its IDs. A migration keeps it.
- A command that destroys something names the ID, the file's version (size, time, content generation) and its place. When they no longer agree it is not carried out, and
  the user is asked again. A change the app made itself, such as writing a rating into the file, does not count as a difference.
- Other things: a folder by its path without the drive; a library folder by ID and place; a volume by its serial; a saved view by its text; a job and a notice by their IDs;
  a version of a picture by its image key.
- The session's last photo is kept by its place and the file's identity.

#### RM9. Following changes

- The server keeps a number for each kind of thing: lists, tree and counts, library folders, preferences, saved views, notices, jobs, drives, similar-image search. With
  them go a value that is new at each server start, and the catalog's ID.
- A client that connects, sees another start, or sees a number it doesn't have, reads that thing again. It takes the number before it reads.
- For a list it reads its loaded pages together, in one state of the catalog, at most once a second and not while the view moves.
- A photo the user rated, turned or marked stays where it is until the list is opened again, also when it no longer passes the filter. The client it was edited in holds it
  there, and other clients follow the filter.
- A rejected photo stays too, dimmed. "Clear rejected", F5 or opening the list again takes it out. A photo that is deleted or moved away is not held.
- A passing notice is an event, and may be lost.
- Each client numbers its edits and sends them in order. The last number of each client is stored with its edit in one transaction, so a repeat is not carried out twice, and
  nothing grows with the edits.
- A rating or a mark also names the value it replaces. When another client changed it meanwhile, the user sees both and chooses. A client's own edits, one after the other,
  are no conflict. A turn is added to those before it, and names no value.
- The WebSocket carries the numbers (O27 of `WEB_CLIENT_TECH_DECISIONS`). The change numbers on `files` and `links`, which the scan reads, stay. Tombstones, delta sync,
  `files_log` and `log_horizon` go.

#### RM11. The paged grid

- The paged grid is the only grid. It pages from SQLite's own indexes, no list is saved to disk, and the scrollbar is approximate.
- Copied into its plan first: D29 and D30 of `BOUNDED_MEMORY_PLAN` with the Qt findings of its 7.7 to 7.10; the edits kept over a page until a read holds them (7.7); and
  from 7.13 that a job refuses before it writes, and goes on after a stop in any order.
- Where 7.9 and `FOCUS_LEDGER` 5.10 differ on the first arrow key, the ledger holds.
- The folder, the sort and the last photo are saved at once, which stage 4 builds.

#### RM29. The order of names

- Names are shown in one order that ships with the app, close to Explorer's, in the grid, the tree and on every device. Digits count by their value, case is ignored, and an
  accented letter sits beside its base letter, by the general international rule and not a language's.
- The rules come from a library, not from the app: ICU4X, if a test shows that it makes sort keys that can be stored. Its version is pinned, and a new version is a
  migration.
- The order is for display. Which names are the same is decided by the drive's rules, by the upper-case key.
- The sort key is made from that upper-case key's form, so names that are the same have the same sort key. One index then serves the order and the lookups, where a name
  found is compared exactly. It adds about 4 GB (calculated).
- The folders' keys change too, since the grid orders by folder first. A folder's key must stay the start of its subfolders' keys, and two different folders must never
  share one.
- Photos with the same sort key have a fixed order, so a page neither skips nor repeats one.
- It comes with stage 3's migration. Before that its size, its speed and its differences from Explorer are measured.

#### RM13. Search

**For every kind of search.**

- The window asks the server to search, and never names an engine, so each engine can be replaced.
- An answer is a list of photo IDs (RM8), so the filters by folder, rating and date work with every search.
- Every index is derived and can be made again. Embeddings cost much to compute, so they are kept in a file of their own that depends on no engine.
- One engine for all is not used: a part of a name, the nearest vectors and ranked text are different tasks.
- The vector engine is chosen by a test on the real embeddings before semantic search is built, from the candidates of section 6 of `DATABASE`. Only those whose memory
  does not grow with the library count. The embeddings of 98 million photos take about 226 GB at 1152 dimensions in fp16.
- For captions and text in pictures, SQLite or tantivy is chosen when that feature is built.

**The file for names.**

- One derived SQLite file, with a table for each kind of text and its own writer and checkpoints. It is never attached to the catalog. Its long writes do not hold up an
  edit. Tags, albums and cameras are short lists in the catalog and are looked up there.
- **RM5.** FTS5 is turned on in the SQLite fork with this file, in stage 3, and only on this file's connections, so that a crafted catalog can't reach its code.
- The names are put in lower case by the app's own rule before they are indexed, and so is the text looked for, since FTS5's rule differs.
- Text that few names hold goes through the index. For text that many hold, and for a single letter, the grid's pages are read and sifted. In a small folder the names are
  read directly.
- A folder name finds folders, shown in a list of their own above the photos. It does not add the photos inside.
- While the file is being filled the app shows how far it is, and never shows a part of the result as all of it.
- It takes an estimated 3 to 4 GB at 98 million names. The speed at full size is measured before the search is built into the grid.
- It is fed by the last link ID it holds, and by a table of changed links in the catalog.
- It stores its mark with its entries. The changed links are deleted only after that is on disk, so a crash repeats work and loses none.
- It holds the catalog's ID and the version of its keys. If either differs, it is made again.
- Every hit is checked against the catalog, and names not indexed yet are read directly.

### Scans and the journal

#### RM44. Which drives

For now a library folder must be on a local NTFS drive on Windows, and on a local ext4 drive on Linux, where changes are not followed yet. Everything else, such as exFAT or a
network drive, is refused when the folder is added, with the reason. NTFS on Linux is refused too: its drivers write nothing to the journal, so the app on Windows would
miss what the app on Linux changed. The automated tests on Linux are excepted, since they may run on another file system.

#### RM38. No full rescan by itself

- The journal keeps the library in step, live.
- The app never starts a full rescan by itself: not on a schedule, at a start, at a drive's return, after a gap or for a doubt. It offers one, and the user starts it. The
  first scan of an added folder, and a stopped scan that goes on, are no rescans.
- **RM18.** When the journal has a gap, or there is none, the app says so and offers a scan. When the user starts it, the drive is walked, and then the files are read again
  slowly in the background.
- A scan the user starts is the MFT read where the user allowed the elevated helper, and a walk otherwise. The MFT sweep of E: alone takes about 8 minutes, a walk of it
  some hours.

#### RM37. Trust in a drive's journal

- The journal of any drive, detachable or not, is trusted when its ID is the same, the last position is still in it, and the last known record is unchanged. Else the app offers a scan.
- A folder looked at for a journal record may hold more changes than the journal explains, once the journal is read to its end. They are taken in. If a name was added,
  removed, renamed or given to another file, the app also offers a scan of the drive. A size or date alone is no sign: a listing shows an old size for a file changed through
  its other name.
- Free space that changed without a new record is no sign either.
- Changes that leave no record, such as Linux's, a disk repair or a restored image, stay unseen until their folder is looked at or the user scans. This is accepted.

#### RM39. The size of a journal

A gap needs a server that was stopped for long, another user's session, or a drive used on another computer, since the server reads the journal live from logon on.

- The app does not ask ahead. With a gap it offers the scan and a larger journal together. Without a journal it offers to make one.
- It proposes four times the present size, says the space it takes, and lets the user choose another. After a no it asks again only at the next gap, and "Don't ask again"
  ends it.
- Elevation is asked for only then. The app never makes a journal smaller and never deletes one, since other programs use it.
- The journal is always read to its end, which takes seconds for one of 320 MB. No estimate of its cost starts a walk in its place.
- Each drive's row says how far back its journal goes.

#### RM43. Moves in the journal

A journal read to its end counts as a complete scan of its drive, for RM19, RM21 and RM28.

- **The same file ID** under another name or folder: a move. The photo keeps everything.
- **A new file, and a known photo deleted at most 10 s after the copy was finished,** on the same drive or another: if name, size and modified time are equal and there is one
  candidate, the photo's data goes to the new file without a question, by RM28's "How". The new file is not read for this.
- **Deleted later:** the journal can't tell a move from an old backup whose original is deleted. The app asks once for the whole group, and only if the photo has data of the
  user. If the fingerprints match, the question says so.
- **No usable journal** on one of the drives, as after a gap: RM28 as it stands, so matching fingerprints join, and else the app asks.
- It also works for what happened while the server was stopped, as far back as both journals go.
- Read without elevation, the records hold no names. The new file is looked up on the drive, and the old one in the catalog.
- Windows' change notification is not used to recognise a move, since it reports every move as two operations.

The 10 s are an estimate. Before this is built it is tested with programs that delete only once everything is copied, which fall under the question, and with very large files.

#### RM27. The scan's progress

- **What was seen (D12).** The catalog keeps which folders a scan has finished, and the links it expected there and did not find, in the transaction that writes the folder.
  It keeps no mark for each file. Links are marked missing only at the end, since a file may turn up in another folder. A small test comes before its tables. It covers hard
  links, links that move during the scan, one very large folder, files the app itself adds to a finished folder, and the same result as the present sets.
- **Resume (D11).** A stopped scan goes on under its own number. The folders it had not finished are listed again, and so are those listed ahead and not written.
  - A turned photo, a Retry or a new library folder does not stop a scan. A crop or a cut only pauses it.
  - A Rescan by the user starts fresh, and so does a scan whose drive or library folder is not the same any more.
  - After a continued scan, each file about to be marked missing is first looked up on the drive by its ID, since it may have moved from a folder not yet listed into a
    finished one. Where that can't be done, only the next full scan marks files missing.
  - Changes made in finished folders while the app was closed are found by the journal pass (stage 7), and before that by the next full scan.
- **Listing ahead (D10).** The listings wait in a file on disk of a bounded size, in stage 6, after the checkpointer and the bounded writes it depends on. Its size is
  measured first: a larger one keeps the workers busy, but more is listed again after a restart.
- **First scan (D14).** The shortcuts apply to a library folder only when the catalog knows no file on any drive it spans, and after W15, so that a wrong guess costs only
  time. The set-aside of the indexes still needs an empty catalog.

#### RM30. Names that differ only by case

NTFS can hold `Photos` and `photos` side by side, in a folder set to tell case apart. They are two entries.

- The parent's listing decides. One spelling in it is one entry, whatever its spelling and its ID, since a folder deleted and made again gets a new ID. Both in it are two
  entries, matched to those the catalog has by spelling and ID together, then by ID, then by spelling.
- NTFS lists the two next to each other, but a large folder is read in pieces: the last folder name of a piece is held until the next is read. On other file systems the
  listing is read to its end first. If the parent can't be read to its end, its entries stay as they are.
- For a library folder the parent's names are read once when it is added. If that is refused, the spelling the system reports counts.
- The same folder on two drives stays one entry in the tree. If one drive has both spellings, the other drive's folder joins the one spelled the same, or else the first in
  RM29's order.
- `a.jpg` and `A.jpg` in one folder are two photos.
- Every place that compares folders uses one rule: library folders, skipped folders, removals, lookups. More than 20 source files use the keys that ignore case.
- After the change the app offers a scan, which finds the photos that had a wrong path, and their failures are tried again. Ratings stay, since a photo is known by its file ID.
- It is built with stage 2's scan tables, since what RM27 keeps for a finished folder goes wrong when two folders share an entry.

#### RM16. Cloud files

A photo in a cloud folder is an ordinary photo when it is fully on this computer. Only an online-only file is left alone: no pass, view or edit reads its content. A known
photo that goes online-only keeps its row, rating and cached thumbnail, with a badge.

- A file is tested by its attributes and not by its cloud tag, which a local file keeps. The scan's entry carries those attributes.
- The scan enters cloud folders, and a folder inside one can be a library folder.
- The row gets a mark "online-only", apart from "not imported yet". Such a file counts as seen, so it is never marked missing.
- Every read and write of an original goes through one opener that checks the open file. An edit's write to an online-only file waits, uncounted.
- **RM24.** Opening an online-only photo never downloads it, nor its neighbours. The viewer shows its cached thumbnail, else the blurred preview from the catalog, else a cloud
  tile, with the badge and "Download" with the size. The thumbnail cache keeps the entries of online-only photos when it makes room, since they can't be made again. When the size or
  date changed online, the picture is marked as an older version.
- **Downloads** start only when the user asks, for one photo or a selection. The total is shown first and checked against the room to keep on that drive (RM20). They run on a
  thread of their own, piece by piece, with progress, and a cancel stops after the piece. After a restart the app offers to go on, and does not by itself.
- A finished download is imported at once, and its waiting changes are made. Windows may take the local copy away again when it needs room: the badge returns, and the user's data
  stays. A download by another program is noticed when the photo is opened, or by a later scan.
- An action that needs the whole file says how many of the photos are online-only, and offers to download them first. No internet, downloads blocked for the app in Windows
  ("Automatic file downloads") and too little room each have their own message.

### A photo and its data

- **RM17.** When a file is replaced by another with the same name, its rating, verdict and fix mark stay. A different photo saved under the same name inherits all three.

#### RM19. New files and known photos

A scan never parts a photo from its data.

**The replacement rule (stage 1).** A new file at the exact folder and name of a known photo, whose own file a complete scan did not find, is that photo saved over, whatever its
creation time. Windows often gives the new file the old one's.

**Joining (stage 1).** The pairing joins a new row that already holds data to the old row:

- a rating, verdict or fix mark given on the new row wins; otherwise the old row's stays;
- the import stores a file's own rating where the user's go, so a rating on the new row counts as given only if it differs from the one the file held when first found, or was
  removed. Otherwise the old row's counts, also when that is none;
- before the app first writes into a file, it stores the size, time, fingerprint and rating the file was found with;
- turns given on the new row replace the old row's, since the user saw the photo without them. If none were given, a photo on a renumbered drive keeps the old turns, and one that was
  saved over drops them;
- what the import read from the new file is kept;
- the app's own writes into the file change its size and time, and must not stop the match;
- rows that were parted earlier are joined only where the match is certain. The others are listed for the user to confirm.

**Waiting finds (stage 2).** A new file that could be a known photo goes to a table of the scan, not among the photos, until that is decided. Any other new file becomes a photo at
once, and shows during the scan. So no photo ID is given and then taken back, and counts are exact.

- Waiting finds are stored, so a stopped scan goes on with them. The app says how many wait.
- Each is checked again on disk before it becomes a photo.
- The known photo stays visible until the decision, also when the system has given its file ID to another file. Turns and other edits made to it meanwhile are kept.
- A find waits only while the running scan can still decide. After that it becomes a photo, and what is still open is a question of RM28. Outside a scan, the journal read to its
  end decides (RM43).

#### RM28. Photos moved to another drive

A move on one drive keeps the file's ID and is recognised by it. On another drive the file gets a new ID.

**When.** The old photo is missing after a full scan of its connected drive, and the new one's ID is higher than any that existed when the last scan that still found the old one
began. Each scan notes the highest ID at its start, and a photo that goes missing keeps the one of that last scan. So a copy the catalog knew before is no move. Where the journal
shows the old photo's deletion, RM43 decides instead. For a library folder whose drive won't come back, as the user can say, and for data set aside (RM21), all present photos count.

**What must match.**

- With fingerprints on both sides, the fingerprint. No file is read for this alone.
- Without: name and size; the modified time; and, where both are known, the dimensions in either order, since they are stored turned, and the capture time, for a video its UTC
  instant.
- For a file the app has written into, the values it was found with count (RM19).

**Join or ask.**

- Fingerprints that match, with one old and one new photo: joined without a question.
- Everything else matches: one question for the whole move, after the import, with examples and with pictures where the cache still has them. Single photos can be left out.
- Several candidates: the user chooses, by folder, but only where the choice changes the user's data.
- An old photo with no data of the user: never a question.
- A question does not expire, "none of these" is kept, and fingerprints made later close it.

**How.**

- What RM20 keeps for each photo is copied to the visible photo, which keeps its ID, with the changes that wait. The rating follows RM19's rule; for the rest, what was set on the
  new photo wins.
- The old entry keeps its data and names the photo it went to. It is no candidate again, not even for the replacement rule, but if its own file comes back, it is as it was.
- Undo takes back what was copied and not changed since. What was written into the file is written back.
- A large move runs in steps that can be stopped and continued.

**Where.** One list holds the missing photos, the open questions, and a search by the user. Photos already missing before this is built are only listed.

**Cost.** One pass over the entries added since, after a scan and only when a missing photo holds data; for a drive that won't come back, over all entries, which is an estimated 1 to 2
minutes at 98 million.

#### RM21. Removing a library folder

The user's data on its photos is set aside, not deleted.

- What a backup holds of each photo (RM20) is set aside, in the transaction that deletes the photo's row, with the changes that wait. A photo that is also in another library folder
  stays, with its data. A write that has begun is finished; no other file is touched.
- It comes back with the photo, wherever a scan finds it on that drive, not only when the same folder is added again:
  - the same file gets it at once, and the changes that waited are queued again if the file has not changed;
  - another file at the same place waits until the scan is complete, or the journal is read to its end (RM43), since the photo may be found elsewhere. If it is not, the file counts
    as saved over: it takes the rating, verdict and fix mark, but no turns and no border marks;
  - if several match, the user is asked. A rating or mark given since then wins, as RM19 tells it from an imported one.
- It can also come back on another drive, by the rules of RM28 for a drive that won't come back.
- The question before a removal opens at once and fills in its counts: what is set aside, how much of it is only in the app, and how many changes wait. The choice "Also delete my
  ratings and marks" is off, and says that the backups still hold them.
- The settings list what is set aside, by folder, with a button to delete it. Nothing expires by itself.
- A rebuild carries it, and a backup is made before the removal.
- A scan looks new files up in it only when it holds something for that drive. The cost on E: is not measured.

### Reading files

#### RM12. Retries

One rule for every pass that reads files. After a failure the place is asked first (is the drive there, the folder, the file), and the error's code second, since one code can mean a
deleted file or a drive that is gone. A file that waits is stored as waiting, so a lane's list and its total agree.

| Cause | What is done | What ends the wait |
|---|---|---|
| The drive is away or locked | Nothing is counted | The drive's return |
| The file is online-only | Nothing is counted | Its attributes, asked again when its folder is checked or the user opens it |
| The file is gone | The nearest folder still there is listed, without its subfolders | That listing |
| Another program holds the file, or it changed while it was read | Not a failure | A wait of 10 s that doubles up to 1 hour, without end, since no event tells of it |
| Access is refused | Stored, with its reason | A look once a day, or the user asks. Access given back changes neither the file's size nor its date |
| The drive is there and can't read the file, or the error is unknown | Three tries: at once, after 1 minute and after 10, then stored | The file changes, or the user asks |
| The drive is failing: 20 of its last 1,000 files can't be read, or 1,000 in one run | Background work on it stops, and the user is asked | The user continues. It asks again after 1,000 more |
| The file does not decode, made a decoder panic, or crashed or hung two helpers (RM26) | Stored at once | The file or the decoder changes, or the user asks |
| A folder in a walk could not be read | The folder is stored | That folder is listed again, after 1 minute, doubling up to 1 day |
| A walk failed | The folder is queued again | A growing wait |
| The disk is full | The work stops, and says so | Room on the disk, looked at every minute |
| The catalog, the cache, memory or a worker failed | The round fails, and no file is blamed | The round's own wait |

- The tries, the due time and a drive's stop are stored, so a restart resets none of them. The lane's idle wait takes the earliest due time. No wait is longer than its greatest length,
  so a clock that was changed holds nothing back.
- Held and refused files are looked at one for each folder first, and the others only when that one opens. A folder whose files are all refused is one entry with a count.
- A drive's stop is for background work only. Photos can still be opened, and ratings wait in the catalog to be written. A sound drive with one damaged spot can be stopped too, so the
  user can continue.
- Every entry has its reason and a Retry, and one Retry does all.
- The limits are in one place in the code. Those of a failing drive come from a simulation, not from a real one.
- Read failures stored earlier as permanent are queued again once.
- A read that never returns belongs to stage 5, under "A run".
- The marks "for this run" of `LANE_TOTALS_PLAN` go. The write queue keeps its own counts, as stage 1 changes them.

#### RM36. Drives that do not answer

- At most three probes run without an answer on one volume. The other folders wait their turn, so one folder that hangs does not hold the rest.
- After 10 s without an answer the folder shows "Waiting for the drive". A late answer still counts, unless a newer probe took its place.
- A running probe is kept when its folder is removed, and used when the folder is added again.
- When the drive is connected again, the count of three starts anew. Retry allows one more probe, and so does a timer: after 10 minutes, doubling up to once a day.
- Before that the stuck probes are cancelled (`CancelSynchronousIo`). A cancel that comes between two calls does nothing, so the probe is marked, makes no further call, and the cancel is
  repeated for a few seconds. It must not reach other work of that thread, such as its log. Whether a faulty drive obeys is not known. On Linux only the limit holds.
- When three are stuck and can't be cancelled, the app says that the drive does not answer, and that connecting it again or restarting the computer may help.
- Tests: many folders at once on a dead drive, one folder that hangs, several reconnections, and a cancel between two calls. The test that a blocked folder is not asked again changes:
  after a reconnection it is.

#### RM26. Decoding in helper processes

Files from outside are decoded in helper processes, never in the app or the server, so a decoder that crashes or hangs ends only its helper. Video playback stays in the app until the app's
own player replaces Qt's (RM42).

- This holds for the import, the viewer, posters, animations, turns, crops, and the pictures of the web search.
- A helper has one file at a time, so the app knows which file it had. There are about as many helpers as decoding threads.
- The import's analysis runs in the helper, so only its results come back. For the viewer the helper decodes into shared memory.
- A file that crashes its helper is tried once more in a new one. If that crashes too, the file is stored as failed (RM12).
- When several different files in a row crash, the job stops and says that the app has a problem, and no file is marked.
- A helper that hangs is ended after a generous limit on its computing time, so a slow drive does not count.
- A helper has no network, no catalog and no right to write files. The app opens each file for it. A turn or a crop comes back as bytes, which the app checks and writes.
- The message says that the file crashed the decoder, or took too long.
- The import's speed is measured before and after. If it drops noticeably, this is looked at again before the switch.

#### RM31. Decoding for the hashes

Whatever is compared between pictures is decoded on the processor. The pixel hash must be equal for a JPEG and its lossless copy, as between baseline and progressive, and GPU decoders give
slightly other pixels.

- The way a file is decoded depends only on the file. A JPEG goes to the second decoder only for an error in the file itself. After another error, such as too little memory, the file is
  tried again later.
- Fixed test images check that Windows and Linux give the same hashes, and that lossless copies do.
- A decoder's update that changes those hashes is not taken for being newer, since the files must be read again. If one is needed, the user is asked before E: is read, and only the files of
  that format are done again.
- E: is not sampled before the run. The run shows its rate and what is left, and can be paused and continued.
- The GPU stays possible for what is not compared exactly, such as embeddings.

#### RM32. One decode at full size

- One full decode gives a picture's hashes, borders and placeholder. Equal pixel hashes then mean equal pixels, which B6 needs, since it lets one picture stand for the other.
- A picture over the decoder's memory limit is listed as too large.
- The viewer and the thumbnails may decode scaled, since nothing is compared there.
- The resizes are made faster before the run over E:, as they cost most of the time beside the decode.

#### RM33. What is taken from each file

- **By the settings:** borders, the hashes for duplicates, and thumbnails until their cache is full. The cache's default limit, 50 GiB, holds about 5% of the library.
- **Always:** the hash of the file's bytes, the placeholder, the main colours, and the file's details: camera, lens and exposure; position, altitude and direction; title, caption and
  keywords; author, copyright and software; content and burst IDs; time zone and fractions of a second. There is no new setting, and the placeholders don't stop when the thumbnail cache is
  off.
- Values are kept as the file has them, up to a greatest length for each text, and a cut one is marked. Each group has the version that read it, so only a missing group is read again.
- Turning borders or duplicates off says that photos added meanwhile must be read again. Turning one on says how many photos and bytes that is, from the catalog, and can be cancelled.
- Images come first, then videos, whose hash needs the whole file.
- The run watches the free space of the catalog's drive, and pauses with a message before it is short (RM20). The details take an estimated 6 to 16 GB for the library.
- Embeddings are not part of it. They get a run and a setting of their own later.

#### RM25. Video formats

The supported containers and codecs are one checked-in list, read by `pg-video`, the build script and the tests.

- The list is the least that the shared and the static build both play. The shared build may play more.
- It has AV1 (dav1d) and ProRes, and the usual picture and sound codecs of every accepted extension, WMV, MPEG and VP8 included. The static build lacks at least WMA, MP2, PCM, ADPCM, AMR,
  ALAC, DTS, H.263, the MS-MPEG-4 versions, DNxHD, Cinepak and Sorenson.
- Before it is final, the codecs in the library are counted, the videos that failed to import among them. One found there that the shared build plays goes on the list. The catalog has the
  picture's codec only, so the sound's needs a read of its own.
- A video that no decoder takes keeps its row, with the size and length its container states, and a message that names the codec. One whose sound alone can't be decoded plays without it, and
  says so. When a decoder is added, the failed ones are tried again.
- The static build decodes on the GPU too. Its recipe leaves out every hwaccel (`--disable-everything`), and its check looks only for the device type; both change.

### Writing files

#### RM22. Saved copies

A saved copy never replaces a file, whoever made it.

- If the same picture is there already, it is left alone. The same picture means the same pixels, rotation and colour profile. It is looked for under the numbered names too, gaps included.
- When only the metadata differs, such as a rating written since, the copy there is kept, and the result counts those apart.
- A different picture gets the next free number, also when two photos of one save have the same destination. A name that would be too long is shortened first. The last step is a rename that
  refuses to replace (`rename_no_replace`).

#### RM23. Leftover temps

A temp left beside a photo that no record explains is found by a full scan and listed, and the user decides.

- The names are `.<name>` with `.pg-write`, `.rating.pg-write`, `.turns.pg-write`, `.rotation.pg-write` or `.cut.pg-write` after it, `.<stem>.cut-tags.<ext>`, and ExifTool's
  `_exiftool_tmp` after that one. None is imported as a photo.
- One with exactly its photo's bytes, compared just before, is deleted. Every other one is listed with its photo: both pictures, their dates, and whether each opens fully. The app may say
  which looks complete, but the user chooses: the leftover may be the part-written one, or the photo may have been edited since.
- The version that is replaced is kept until the user confirms the result.
- A leftover is never written over, so every new temp has a new name. A photo with an unsettled leftover is not changed.
- Ratings and marks given to a leftover imported earlier are shown in the list, and can be moved to the photo.
- What the user deletes goes to the Recycle Bin (to build). Where a drive has none, the app says that it is for good, and asks.

### Video

#### RM42. The video player

Videos are played by the app's own player on its FFmpeg, option A of `VIDEO_PLAYER`. Reading and decoding can then be split from drawing and run in a helper process (RM26). One FFmpeg imports
and plays, with one list of formats (RM25), and videos and animations are drawn the same way.

- **First a test:** decoding in a helper process, with the pictures crossing to the app without stutter. If it fails, the choice of engine is discussed again before more is built.
- Then the order of `VIDEO_PLAYER`'s option A. Qt's player stays until the new one also has sound.
- mpv is the yardstick: the same files in both, comparing the picture, the colours and the timing of the sound.
- Dolby Vision profile 5 comes last. Until then the app says that such a video's colours may be wrong.
- It starts after stage 5, which decides which process opens the file.

## Stage 1. Protect photos and the catalog

Plans: [SECURITY_HARDENING_FIXES](plans/SECURITY_HARDENING_FIXES.md), [SECURITY_FLOW_REVIEW](plans/SECURITY_FLOW_REVIEW.md),
[BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md) (its rows are listed under [Cleaning up](#where-the-rows-of-two-shared-plans-go)),
[STARTUP_PLAN](plans/STARTUP_PLAN.md) 8.1 and 8.3 with the Shutdown section of [GUI_THREAD_PLAN](plans/GUI_THREAD_PLAN.md),
[LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 10.1, 10.2 and 10.4, [NTFS_MFT_SCAN_PLAN](plans/NTFS_MFT_SCAN_PLAN.md) 3.5, 3.8b, 3.8c and the cloud part of 3.9,
[VOLUME_OFFLINE_PLAN](plans/VOLUME_OFFLINE_PLAN.md) 6.8, 10.10, 13.10 and 13.11.

Built already: item 3 fully; items 1, 2, 5, 9, 11 and 13 in part. Items 7, 8 and 13's leftovers are in stage 2, step 3.

**1. Photos and ratings.** These come first.

- **Cuts.** A border cut is recorded in the catalog before its copy begins: its rectangle, the picture it was measured on, its temp, the temp's hash and the state of the original. The
  recovery that ratings and turns use then finishes it (SEC-086 and SEC-127, one defect). The record is a table of its own, since `file_writes` admits only ratings and turns. A file's cut,
  turn and rating are written in the order they were asked, and a cut whose picture has changed is refused, and the user is told.
- **Scans** keep a photo and its data together: first RM19's replacement rule, then its joining. Replaced files keep their verdict and fix mark (RM17).
- **A stopped pairing** marks nothing missing, and the walk counts as not finished, so it is run again (3.1.8).
- **Newer saves.** A resumed copy never destroys a newer save by another program (SEC-074). If the photo is neither as it was before the copy nor as the temp has it, what is there is set
  aside under another name first, and the user is told.
- **Waiting writes.** A write whose photo is missing waits for the photo, and is not dropped. A write that failed five times on a locked or read-only file is tried again, at the latest at the
  next start, and when the user asks.
- **Writes that never happen.** A passing ExifTool failure is tried again, and does not turn a rotation into one kept only in the catalog (SEC-077). A long file name does not stop a write
  (SEC-076). A saved copy shows the photo as the app does (SEC-087).
- **Copies.** One helper writes every temp and replaces every file. It makes the temp new, never through an existing file (SEC-064, SEC-065), flushes it before the rename (SEC-032, SEC-084),
  and leaves no partial file after a failure (SEC-075, SEC-110). A copy never lands inside the library through a linked folder (SEC-079, SEC-083).
- **Cropped copies** never replace a file (RM22, SEC-037). A compressed BMP is saved without the ExifTool step, since ExifTool can't write BMP files. The cut of an original has the same step
  and is checked with it.
- **The close.** The window closes only when the user's edits are stored, or the user says to close anyway. When Windows ends the session, the app asks it to wait for as long as Windows
  allows.
- **Preferences** that can't be understood leave write-back and both detections off until the user turns them on, also at later starts. One bad field does not reset the others. The file is
  never overwritten without a copy, a save is flushed with its folder, and a preferences path that names the catalog is refused (SEC-029, SEC-109, SEC-112, SEC-113).
- **`pg-driver` follows the catalog's settings,** and runs a detection only when told to.
- **The reverse image search sends no details of the photo.** Only the rotation and the colour profile stay. Everything else goes: other EXIF with the position, XMP, IPTC, comments,
  embedded previews and data after the picture's end. The pixels are not encoded again. A file that can't be cleaned is not sent, and the user is told.
- **Decoder crashes and hangs** end only a helper process (RM26).

**2. The catalog.**

- **A damaged catalog is never replaced by an empty one.** Not for a corrupt page, a row the new tables refuse, a file that is no longer a database, path rules that can't be read, or a refused
  attach (SEC-092, SEC-094). A rebuild salvages what it can (2.2.7). If it can't carry the rows, it stops and says so, and keeps the old file. A catalog that is missing beside a backup or a
  kept file is asked about, not made new.
- **Backup** and restore of the user's data (RM20), and background work that stops before a drive is full.
- **Removing a library folder** sets the user's data aside (RM21).
- **Opening.** A relative `PG_HOME`, `PG_CATALOG_DIR` or `PG_PREFS` is refused (SEC-028). Nothing is written to a file before it is known to be this app's catalog, of a version it knows
  (SEC-020). One bad row is skipped and reported, and does not fail a whole list (SEC-021). No rename in a rebuild or backup replaces a file (SEC-091). A copy made before a migration is never an
  older one (SEC-090).

**3. Damaged and crafted files.**

- **Temps.** The folder of a temp is worked out from where its photo is now, and the recorded path is never used. Its name is one the app gives or gave for that photo, the old ones included. A
  temp is copied from only if it is a regular file and has the recorded hash (item 2, SEC-015). If the photo may be part-written and no temp matches, nothing is deleted, and the user is told. A
  leftover whose photo is gone may be the only copy: it is never deleted by itself, and can be restored as a photo.
- **Leftovers no record explains** (RM23). This comes after cuts are recorded: until then a scan can't tell a leftover from a cut in progress.
- **Names.** A name from the catalog that no folder listing could have given makes the row a damaged one, and it is reported (SEC-016). Before a write, the opened file is checked to be the
  catalog's (SEC-001, SEC-002, SEC-003, SEC-005, SEC-128).
- **One opener** makes every SQLite connection, in tests too, and always sets the hardening of item 5. The caller says the access, and whether it attaches a file: only the rebuild and the
  connection that compacts do. What a connection is for stays its `Role`. URIs are off in the build, since the rebuild can attach the old file read-only by its plain path.
- **Rebuild.** It carries only real tables, checks the old file first, and never takes over a row counter higher than the rows it carried. SQLite modules that nothing uses are left out of the
  fork's build.
- **Videos.** A video can't make FFmpeg open another file (item 4). In `pg-video` the callback that opens further inputs refuses. The player is Qt's own FFmpeg, so it is limited by
  `QT_FFMPEG_PROTOCOL_WHITELIST`, once Qt's source shows that it reads it. An option that FFmpeg did not take is an error, and a stop interrupts a slow probe.
- **Formats** (RM25). Its list replaces item 4's, which would refuse WMV, MPEG and VP8.
- **Sizes.** A size that a file declares is checked against its format's limit before memory is taken, and memory that can't be had is an error, not the end of the app (item 1, SEC-012). This is no
  memory cap: what the app keeps is not limited. Arithmetic on such sizes is checked in borders, the PNG grid, GIF frames and a video's frame times (item 12, SEC-013).
- **Listings.** A folder listing is checked against its buffer (item 6).
- **QML and text.** Numbers from QML are checked where they enter (item 9). Text from outside is shown as plain text, without control or direction-changing characters (item 10).
- **ExifTool** is found by its full path, not by name (SEC-080, SEC-134). Its answers are parsed as JSON, and an overlong line is an error (item 11).
- **Fuzzing and address checks** of [NIGHTLY_AND_BUILD_FLAGS_PLAN](plans/NIGHTLY_AND_BUILD_FLAGS_PLAN.md) run from now on, the fuzz targets by RM40.

**4. Cloud files** (RM16, RM24). First a probe of what the app sees for an online-only file and folder, since two measurements disagree; whether listing such a folder, or opening such a file
without reading it, downloads anything; and how the pieces and the cancel of a download behave, on photos the user picks for it. Then the rest.

**5. The review's findings.** About 95 defects are open. Those that threaten a photo, a rating or the catalog are in parts 1 to 3. Nine ask for a memory cap and are refused, since the app has none:
SEC-006, 014, 033, 049, 058, 061, 069, 111 and 121. The rest, mostly tools and measuring code, become rows of `OPEN_ITEMS`. The review kept no list of the files it read, so RM40's reviews start
from the present code. Then the review and the fix list are deleted.

**Done when**, in tests:

- the app is killed at each step of a cut, a rating, a turn and a crop, asked but not begun included, and the photo is whole or is made whole at the next start; the flush before each rename is
  seen to be called;
- another program's save between a crash and the next start is kept;
- a photo with a rating, a verdict, a fix mark and a turn is saved over by another program, and one is moved to a renumbered drive; the import runs and the user rates during the walk; afterwards
  there is one row, with the old data and the new rating;
- a rated photo is saved over in each of the ways programs save, with the creation time kept and changed, and keeps its rating;
- a pairing is stopped at any point, then the import runs, then the scan again: every photo moved or saved over keeps its rating;
- cropped copies are saved twice into one folder, with ratings changed between: no file there changes and none is added; with changed borders, the new copies stand beside the old. A compressed BMP
  is saved;
- a leftover under each old and current temp name is found by a full scan and not imported: one equal to its photo is deleted, and a part-written one, one beside an edited photo and one without
  its photo are listed and kept;
- a file that crashes the decoder and one that hangs it, forced by a test, end their helper only: the import goes on, both are skipped at the next start, and a decoder that crashes on every file
  stops the job with no file marked;
- a rating given just before the close is there afterwards;
- the bytes the reverse image search sends, for each format, hold no position or other detail, keep the rotation and the colour profile, and decode to the same pixels, except a TIFF, which is sent
  as a JPEG;
- a write for a missing, locked or online-only photo is made once the photo can be written, and no turn is lost;
- preferences that don't parse leave write-back and both detections off at this start and the next, and the file is kept;
- `pg-driver` runs no detection that the settings have off, unless told to;
- a catalog with a corrupt page, a refused row or a damaged header is not replaced by an empty one, and a salvage keeps every rating it can read;
- a backup is restored with all of the user's data, and every saved view, folder and setting, also into an empty catalog whose photos are scanned afterwards; a turn written into its file since
  the backup is not made twice, and a rating changed or cleared in the app does not go back to the file's;
- a library folder is removed, with the app killed at any batch, and added again, itself or by a folder above or below it: every photo still there has its data, and the changes that waited are made
  once;
- a job that would fill the drive stops first and says so;
- a catalog row with a bad name or a foreign temp path is refused by every writer and deleter;
- a video that names a second file opens it neither in `pg-video` nor in the player, and a made-up sample of every format on the list gives a poster and plays with its sound, in the shared build
  and in the static one;
- no content of an online-only file is read or written, a local one in the same folder is imported, and a known photo that goes online-only keeps its row, rating and thumbnail, also when the
  thumbnail cache is full. Stepping through a folder of them in the viewer downloads nothing, and a download that is cancelled leaves the photo online-only. Once by hand with a real cloud folder;
- `clippy.toml` refuses a SQLite connection opened anywhere but in the opener.

And RM40's reviews are made: of the old code before each part is rewritten, of the helper processes before their first use, and of the new code that writes photos, backs up and restores.

## Stage 2. Foundations

Plans: [GUI_THREAD_PLAN](plans/GUI_THREAD_PLAN.md), to be rewritten except its Shutdown section; [FIRST_IMPORT_FOLLOWUPS_PLAN](plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md);
[VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phases 0 to 4 and 6, and the checked numbers and IDs of 7; [IMAGE_SIZE_PLAN](plans/IMAGE_SIZE_PLAN.md) parts A to C;
[TYPE_MISMATCH_VALIDATION](plans/TYPE_MISMATCH_VALIDATION.md) 1, 4 and 5; [LIVE_SCAN_VIEW_PLAN](plans/LIVE_SCAN_VIEW_PLAN.md) step 1, and of step 2 the tests for a possible match;
[IMPORT_FAILURES_PLAN](plans/IMPORT_FAILURES_PLAN.md) 5.1; [STARTUP_PLAN](plans/STARTUP_PLAN.md) 7.2 to 7.5; [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md).

1. **The owner's lock** (RM7), and **the migration that builds a new file** (RM10a), before any change to a large table.
2. **One scan design**, before any of its tables. Stages 6 and 7 build on it, and add no other scan table. It settles:
   - the record that the walk, the MFT read and the journal pass all hand over (L12), hard links and followed links included;
   - the scan's state in the catalog (RM27): what was finished, not found and skipped, how far the pairing is, and where a resume starts;
   - the table of waiting finds, with all that RM19 asks of it;
   - what RM28 needs: the highest ID at each scan's start, that mark on a missing photo, where its data went, and the open questions;
   - a row and a state for every folder, and two rows for two folders that differ only by case (RM30), for which `folders` is made again;
   - the journal position, for each library folder on each volume it spans: when it is taken, what makes it valid, and what a resumed or partial walk does with it;
   - when a resume is refused, and what it can't notice where there is no journal;
   - how the app's own writes are told apart;
   - which of these a catalog rebuild carries.

   The waiting finds (RM19) are then built on its tables, with step 1 of `LIVE_SCAN_VIEW_PLAN`: the batch asks the disk before its transaction. The joining of stage 1 stays, for rows parted before.
3. **Types before messages.** The local time of past dates and unknown video length come first (items 7 and 8, with 13), since they change stored values and the date sort's key. Then
   `VALUE_PROVENANCE_PLAN` with `IMAGE_SIZE_PLAN`, and RM8's names. The app's own errors get types: a message carries codes and values, never worded text, and a stored failure gets a column for its
   code.
4. **The close:** C10, 7.2 and O23. Every owner of background work is asked to stop at once, against one deadline. The writer stops after all of them, then the log is emptied, then the owner's lock is
   released.
5. **Nothing a transaction needs is on its connection:** C4, which covers C8 and C15; C5 with the durable list of thumbnails to forget; and the temporary table of a moved folder.
6. **Every write is declared and bounded:** C14 with a time bound, W14, X3, the writes that bypass the queue, and those that RM6 lists as growing. First the trace of run
   `20261214-010811-203-37980` is read, to see which transaction made rounds fail with "database is locked". G1's histograms are built here, since the target below can't be measured without them.
7. **The checkpointer:** C7, then C1 with O21, C3 and C9. A checkpoint that only copies runs beside the writer. One that restarts or empties the log takes a turn in the writer's queue, behind any
   edit. Two things stay for the list's readers (LD23): the commit that each start makes, and one connection open for the life of the process.
8. **The writer** (RM6), which is `BOUNDED_MEMORY_PLAN`'s edit worker (7.15.2). The library's start leaves the thread that stores ratings (7.3). Steps 5 to 8 are one design.
9. **Long index builds:** C6, C11, what is left of C12, and C13, of which only the edit log remains. Then the set-aside indexes are built after the open (7.4, which answers D13), and `VACUUM` becomes
   an action (7.5).

The desktop asks and is answered by messages. Stage 5 carries the same messages between processes.

**Done when**

- no code but the writer begins a write transaction on the catalog, but for the preparation;
- during a scan and during an import, on a named library and drive, 99% of at least 1,000 ratings are on disk within 150 ms of being asked, and one asked during an index build is in the edit log, on
  disk, within 150 ms. This is a test target: a slower rating is still saved and causes no error. It needs transactions of about 50 ms, which has not been measured. If it is missed, the cause is
  looked for, or the owner accepts another figure;
- the longest write of each kind is measured on folders of 1,000 and of 1 million photos, and does not grow, but for the statements RM6 names;
- during a rescan, a new file that matches nothing known shows before the scan ends, one that could be a known photo is not shown beside it while that scan can still decide, and a scan stopped at any
  batch and continued decides every waiting find as one never stopped does;
- `Photos` and `photos` in one folder are two entries whose photos all open, also when a piece of a large listing ends between them; a folder renamed only in case, or deleted and made again in another
  case, stays one entry; and `a.jpg` and `A.jpg` are two photos;
- a migration killed at any step goes on at the next start, its result has the layout of a new catalog and every fact of the old one, and a row that breaks a check stops it with the old catalog in use;
- a second process is refused the catalog, and the holder is named;
- the app is killed with edits in the edit log, and each is applied, or refused and told, at the next start;
- a panic in one write leaves the next one working;
- no round fails because a write waited its turn;
- the close ends within its limit with every accepted edit stored;
- RM40's review of the writer, of the conversion and of what changed is made.

## Stage 3. Paged grid, catalog side

Plans: [PAGED_GRID_PLAN](plans/PAGED_GRID_PLAN.md), phases 1 to 4; [CATALOG_SIZE_PLAN](plans/CATALOG_SIZE_PLAN.md) D1 and W10; [VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phase 5, and 9 for
it; [STARTUP_PLAN](plans/STARTUP_PLAN.md) 7.1; [NTFS_MFT_SCAN_PLAN](plans/NTFS_MFT_SCAN_PLAN.md) 1.14; [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md), its 7.16 with RM13's feed; of
[GRID_LOAD_PLAN](plans/GRID_LOAD_PLAN.md) R3 and R7 only what the first fill uses: the pool cold, on a hard disk and on the copy of the user's catalog.

**First.** The first three change the new tables. The others are cheaper before those are written.

- How an open sorted list keeps nothing in memory per range (G13).
- How a photo that a list leaves out leaves the counts: a rejected one, which is hidden by default, and later a hidden file or a stack's member. Each can also be shown, so it stays in the tables. A
  waiting find (RM19) is no photo yet, so it is in none of them.
- Whether the table of counts can serve the filter counts (`BOUNDED_MEMORY_PLAN` 7.2).
- The total order of names (D1), which RM8's place carries whole. Photos of one equal key are sorted as they are read, since the index on links can't hold the volume and the reference. The name's key
  is RM29's, stored in a column of its own, and the folders' keys are made again with it.
- Every table is `STRICT` and has its checks, the existing ones too. This and the other changes to large tables are one migration with those of stage 2 where possible (RM10a).
- `links_name` is dropped (W10), so its 6.4 GB is used again. The drop is timed on the copy below first.
- `files_log`, `log_horizon`, their triggers and their pruning are removed (RM9), once the search file has its own table of changed links.

**Then** the sort tables, their filing, pages, jumps and filters, with:

- the name index (RM13). Without it a filter by part of a name reads the whole folder in every sort, by name too, which takes minutes over the library;
- a design for the Duplicates filter, or its stated cost;
- what a page needs to cross a process: reads that stop when the view or the client goes, a priority in each request, a jump that answers with its page, a request that names what is listed so that
  albums and stacks can come later, and the file's name for screen readers;
- a filtered list's matches in a file that any reader can page, not in a temporary table. It holds only the matches of a filter that keeps few, belongs to one view, is deleted with the view and at the
  next start, and is never brought up to date. So it is no saved list (RM11);
- a status row for the first filing, which would otherwise run unseen.

The app does not use the pages yet.

**Measured on a copy of the user's catalog,** since the catalog itself is converted only when the stage is finished (RM10a). The copy is made while the app is closed, stays on D:, and is deleted
afterwards. Writing to photos is off for it, and so are the import and the scans, since its waiting ratings and turns would otherwise be written into the real photos. The conversion is tried on it too:
every fact of the old catalog is there afterwards. Filling the tables takes an estimated 31 minutes and 20 GB; the copy and its conversion need well over 100 GB for a while. Every other test keeps to
made-up catalogs.

**Done when**

- the reference list is given the new order first. With every photo filed, the pages equal it in every sort and filter, Duplicates by the design chosen;
- with photos still to file, they differ only as the plan says;
- a stop at any step of filling the search file leaves it right, or it is made again;
- the plan's targets for a page, a jump, a filing and a rating are met on the copy, or the owner has accepted the figure;
- the first matches of a rare name are shown within 0.2 s in every sort (a test target);
- RM40's review of the conversion and of what changed is made. Then the user's catalog is converted, and the figures are looked at once more there.

## Stage 4. The new grid in the window

Plans: [PAGED_GRID_PLAN](plans/PAGED_GRID_PLAN.md) phases 5 and 6; [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md) 1.7.4, 7.2, 7.11, 7.12 and 8.4; [FOCUS_LEDGER](plans/FOCUS_LEDGER.md) 5.10 and
5.9.3, with its decisions D1 to D9 as rules; [VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phase 7, with [QT_SENTINEL_SWEEP](plans/QT_SENTINEL_SWEEP.md) and
[TYPE_MISMATCH_VALIDATION](plans/TYPE_MISMATCH_VALIDATION.md) 6; [IMAGE_SIZE_PLAN](plans/IMAGE_SIZE_PLAN.md) parts D and E; [STARTUP_PLAN](plans/STARTUP_PLAN.md) 6.2; G6 of
[FIRST_IMPORT_FOLLOWUPS_PLAN](plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md).

- The grid, the folder tree and the filter counts read by request, over stage 2's messages, in the same process.
- Everything that reads the whole list moves with it: crops and cuts over the list, the count of photos with borders, the viewer's neighbours and preloading, Reveal, the last photo of the session, and
  the check that a photo's drive is there.
- Selection is by link: the current photo now, and the form that several picked photos will take. Picking several is a feature, under Later.
- The tree is designed again first: read in parts, in RM29's order, with no tree file, and with a folder of 64,106 subfolders in mind.
- The filter counts get a target, and show what is counted so far. At present they do not finish in 120 s on E:.
- A photo the user rated, turned or marked stays where it is until the list is opened again, and a rejected one stays too, dimmed, with "Clear rejected" (RM9).
- An ID crosses to QML exactly, and a missing value never becomes 0.
- Accessibility is part of the view from its start.

**Done when**

- the whole-list grid is gone from the app. The reference list stays in the tests;
- what the window holds is counted, not only its bytes: entries, places, ranges and folders are the same for 10,000 and for 10 million made-up photos, and for 1,000 and for 1 million folders, in every
  sort, with a filter, and after a long scroll;
- everything elsewhere that still grows with the library is listed, with its row and stage;
- the scrollbar, start and memory targets are met, or the owner has accepted the figure;
- a photo rated so that it no longer passes the filter stays until the list is opened again, and so does a rejected one, dimmed;
- RM40's review of what changed is made.

## Stage 5. Server split, local only

Plan: one new server and web client design, in place of the five designs in `docs/webclient/`. Also [STARTUP_PLAN](plans/STARTUP_PLAN.md) 8.2, 8.4 and 9.1, and [SENTRY_PLAN](plans/SENTRY_PLAN.md) phases
3, 5, 6 and 8, whose D9 covers only `gallery.exe`.

- The server owns the catalog, the thumbnail cache, the originals and the jobs. Closing the window does not stop an import. Its close is stage 2's.
- It runs as the user, in the user's session, not elevated and not as a Windows service. One server per user, started at logon, with 3 restarts a minute apart after a crash (O5 of
  `WEB_CLIENT_TECH_DECISIONS`).
- A second launch brings the open window forward.
- Not in this stage: network access, login and the phone.

**The design must cover** what the desktop takes from the library:

| Area | To design |
|---|---|
| Connection | How the two processes talk, and how each knows the other: a token new at each start, which the server proves first. Without it any program or web page could change photos |
| Programs | One program or two. `WEB_CLIENT` has one, `gallery serve` |
| Pictures | Decoding is always in a helper process (RM26): whether the server or the desktop starts the one for the viewer, and how the full image crosses. Thumbnails, missing ones included, and placeholders. Any height is served (RM34) |
| Video and animations | Whether the desktop still opens the file itself |
| Reads | Pages, tree, counts and details: how a read is cancelled when the view goes, and its priority |
| Library folders | Add, remove, undo a removal, scan again; a path chosen in the window; the wait for a drive |
| Jobs | Progress and totals of each lane, pause, retry, failed files; sleep held off while a job runs, off by default |
| Preferences | Split by owner. Write-back, the detections and the cache are the server's; row height, filter style and the like are the window's |
| Settings of a start | The environment, the command line's options, and `gallery.json`, which is one file before the split |
| Notices, drives, saved views, session | State by message, for more than one client. Which client gets a passing notice, and notices the desktop itself raises |
| Paths in words | Which side words a path, since that needs the table of drives |
| Edits, crops, cuts | Repeats and conflicts; a job's own list and its confirmation |
| Search | One interface for every kind (RM13), which answers with photo IDs |
| Similar-image search | Its results and its files |
| Start and stop | Progress of a migration before the catalog is open; a lost server; a version mismatch; who starts the server when it is not running, how the user stops it, and the end of the Windows session. The window's lock leaves the catalog's folder |
| "A run" | A hung read ends only when the app restarts, and a server may run for weeks. RM12 gives the rule, and RM36 the one for probes |
| Error reports | From both processes, with one consent |
| The log | Two processes and two sets of run files: which the view shows, whose level it sets, who deletes the old ones |
| Developer tools | `pg-driver`, screenshots, and the tests that open an `App` in the window's process |

**From the web files.** The new design lists every owner decision in them as kept, changed or dropped.

- Kept: the server as the only writer, the controller in every client, versioned edits, the change numbers (O27), keep-awake by job (off by default), and the later decisions on login, certificates and the
  phone.
- Changed: the thumbnail address (RV-0532, RV-0533) needs the hash of a file's bytes, which no file has yet. Until then pictures are asked for by the image key.
- Dropped: list copies, the sync designs apart from O27, the model in which the desktop writes, the command-line rules, as there is no command line, and the test on the phone before the new view is
  written (O4). The phone's interface is chosen when we get there.
- Recommendations that the owner never accepted are not carried over as decisions.

**Done when**

- the desktop opens no file under the data folder but its own log and window settings. It depends on none of the library's crates, also not through another crate. `tools/boundaries.py` checks only direct
  ones, so it is extended;
- an import goes on after the window closes, and after the user logs on again without opening it;
- the server is killed during a rating, a turn, a cut and an import. The window says so and connects again. It shows the same folder, sort, filter, photo and selection, and each edit was carried out once or
  is reported as not done;
- a window and a server of different versions never work together: after an update the old server ends and the new one starts;
- the window shows the progress of a migration, and each reason why a catalog can't be opened;
- with two clients, a changed setting, saved view, rating and notice shows in both, and two edits of one value end in one value that both show;
- another Windows user and a web page are refused;
- the server starts at logon, and stops when the user asks and when Windows ends the session, with every accepted edit stored;
- the task that starts it at logon can be removed from the app;
- RM40's review of the server is made before it runs on the real library: who may connect, and what they may do.

## Stage 6. Import

Plans: [FIRST_IMPORT_FOLLOWUPS_PLAN](plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md); [IMPORT_FAILURES_PLAN](plans/IMPORT_FAILURES_PLAN.md); [NTFS_MFT_SCAN_PLAN](plans/NTFS_MFT_SCAN_PLAN.md) 3.7, the link rules of
3.9, and 3.10 to 3.16; [LIVE_SCAN_VIEW_PLAN](plans/LIVE_SCAN_VIEW_PLAN.md) step 4; [MOUNT_POINTS_PLAN](plans/MOUNT_POINTS_PLAN.md) steps 3 and 8; [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md).

On E: the files are listed and their metadata is read. Their hashes (97.7 million), borders (97.0 million) and placeholders are not made. This stage serves those, rescans, new drives, and the 15,676 files
that failed.

1. **The walk:** W15 and W16; a row for every folder, and the following of links; the journal's platform code; then L2, L5, R1 and R2 as one step, because the resume is made of the look-ahead's pieces. One
   folder can be listed without its subfolders, which stage 7 uses too. Every walk records, for each volume, the journal's position before its first listing there. A resumed walk keeps the first. It becomes
   the folder's position only when a walk of the whole folder is complete.
2. **Failures** (RM12), in all passes, with a list and a Retry for each. Only the listing of one folder waits for the walk. With them, drives that do not answer (RM36).
3. **One read and one decode for each image** that has no thumbnail, hashes or borders yet, the images already in the library included. It waits for the hash storage. Its design replaces `DECODE_ONCE_PLAN`,
   and the owner confirms it.
4. **A root's files on every volume it spans** are imported, held and woken, and their disk has its lane, also on a nested mount on Linux and in a mounted folder on Windows. A drive that was replaced can be
   chosen again ("Use this disk"). A folder on a drive that RM44 does not allow is refused when it is added.
5. **Background work gives way** while the app is in use (`PLAN` M4). The window says so by a message.
6. **Photos moved to another drive** (RM28): the matching, the joining, the questions, and the list of missing photos.
7. **Speed:** the other W rows but W9 (RM35), the other L rows, and X1, measured with stage 3's filing in place. The MFT read is added beside the walk, not in place of it, so they are not wasted.

**Done when**

- on a made-up library that does not change, a walk killed at each batch and continued gives the same content as one never stopped, and lists again only its frontier;
- each row of RM12's table has a test with a fake drive that ends as the table says, without a restart;
- with every detection on, an image that has nothing made yet is opened once after the import;
- a root with a mount inside it is imported to the end, and its bar reaches the end;
- while the window is in use, a pass keeps to a stated share of the drive and the processor;
- what the server holds during a scan and each pass is the same for 10,000 and for 10 million made-up photos;
- a file moved from a folder not yet listed into a finished one, while the scan is stopped, is not marked missing;
- a photo turned during a scan does not stop it;
- each of these keeps the right data (RM28): a move with the new drive scanned first; a new drive connected much later; a move there and back with another rating given between; an old copy whose original is
  deleted, which is no move; a drive that never comes back; a removed folder; a moved photo rated before the old drive is scanned; and a rating that waits, and one removed, while the file holds another;
- RM36's tests pass, and a folder on an exFAT, a FAT32 or a network drive is refused with the reason, and on Linux one on NTFS too (RM44);
- the speed of a rescan and of a first import is measured against a stated target;
- by hand, once: a rescan of E:, stopped halfway, goes on where it was, and a run on two drives works on both at once;
- RM40's review of what changed is made.

## Stage 7. Change tracking

Plans: [NTFS_MFT_SCAN_PLAN](plans/NTFS_MFT_SCAN_PLAN.md); [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md) 3.9 and its rows for the journal; [VOLUME_OFFLINE_PLAN](plans/VOLUME_OFFLINE_PLAN.md) 7.7;
[LIVE_SCAN_VIEW_PLAN](plans/LIVE_SCAN_VIEW_PLAN.md) steps 5 to 15, designed again after stage 5.

**Before it starts,** one design for the journal pass replaces three texts: `NTFS_MFT_SCAN_PLAN`, `BOUNDED_MEMORY_PLAN` 3.9, and the older 3.9 that exists only at
`14856c5f:docs/plans/BOUNDED_MEMORY_PLAN.md`. It says what wakes the pass. A virtual disk is refused, not placed on its host's disk, so the tests on a scratch volume need a way to admit one. The rules on
hashes and on the one request for elevation move there from the web files.

- It is the server's work, with the user's own rights. A pass runs for each library folder when the server starts, when its drive is back, when the computer wakes, and when its volume says that something
  changed.
- In this order: the journal pass together with telling the app's own writes apart; live following; the live view; the elevated helper; the MFT read.
- The helper comes before the MFT read because it also makes or enlarges a drive's journal (RM39), which needs elevation and the user's consent. A new NTFS drive has no journal.
- Moves and replaced files are recognised from the journal (RM43). Its tests with more programs and very large files come before it is built.
- After a gap, or without a journal, RM18 holds. The reread compares hashes, so it needs those of the hash storage.
- No full rescan starts by itself (RM38). What this roadmap leaves to "the next full scan" waits for one that the user starts. The row of a drive says when it was last scanned in full, and since when changes may
  be missing.
- On Linux the user starts the scans, until changes are followed there (Later).

**Done when**, on an NTFS drive with an active journal and with no elevation:

- a file added, changed, renamed, moved or deleted shows within seconds, and so does a renamed folder;
- the same changes, made while the server was stopped or the drive away, are found when it is back, without a full walk, as long as the journal still holds the last position;
- the app's own writes start no import, and a change by another program during such a write is still found;
- where there is no journal, or it no longer holds the last position, the app says so and does what RM18 says;
- a change that no journal records is found by a scan the user starts, and neither a start, a gap, a date nor a drive's return starts a full rescan by itself;
- a rated photo keeps its data (RM43) when it is moved by a rename, by a copy and a delete on one drive, and to another drive, also while the server is stopped. A copy whose original is deleted later gives one
  question, and none where the original has no data of the user;
- what the server holds does not grow with the library.

And with the elevated helper:

- it does only its two requests, the MFT read and the journal's size, and refuses every other request, volume and caller. When elevation is refused, the app goes on without it;
- the MFT read and a walk of the same drive give the same content;
- after a forced gap the app offers the scan and a larger journal together, and on a drive without a journal it offers to make one. A larger one keeps its ID. After a no it asks again only at the next gap, and
  "Don't ask again" holds (RM39);
- RM40's review of the helper is made before its first use, and that of what changed at the end.

## Hash and pair storage

Plans: [CATALOG_SIZE_PLAN](plans/CATALOG_SIZE_PLAN.md) B1 to B4 and B6; [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md) phase 5 and its rows for hashes and pairs.

**RM14.** Not a stage but a gate: how hashes and pairs are stored is designed again before duplicates detection runs on E:. The tables are decided before stage 3 begins, because hashes kept in the photo's own row
make the grid's pages about 70% larger (B1). They can be built at any point after stage 2. The passes run over E: once the shared read of stage 6 is built too, so that E: is read once, for everything RM33 names.

- The catalog is about 48 GB. With the present design it would grow to about 120 GB after every pass, placeholders and borders included, about 32 GB of it pairs between identical files. With all the plan's changes
  the estimate is about 63 GB. That counts dropping `links_name` and B2, and leaves out stage 3's sort tables, about 20 GB.
- B6 stores no pair between pictures with the same pixels: one picture stands for them. To design: how the others take over its pairs, what happens when it goes, and whether pairs in a large group of
  near-identical pictures are capped (R-109 of `REVIEW`).
- B2, one image hash in place of four, saves about 10 GB, and first needs a measurement of what it misses.
- B3 needs the two hash indexes that `BOUNDED_MEMORY_PLAN` 6.5.6 drops. One of the two gives way.
- The pairing may hold neither every picture in memory, about 26 GB by calculation, nor the pairs it finds, which grow with the square of a group of copies.
- The hash of a file's bytes also serves the web client's image addresses and RM18's reread. So it is made with the shared read whether or not duplicates are looked for. The switch covers the pixel hash, the image
  hash and the pairs.
- Each image is decoded once, at full size (RM32), on the processor (RM31). Its rule for errors, its test images and the faster resizes come before the run.

**Done when**, on a made-up library with groups of tens of thousands of copies, and then on E:

- no pair is stored between pictures with the same pixels, and the Duplicates filter still lists all of them;
- memory does not grow with the library or with the size of a group, and each write is bounded in rows and in time;
- a page of the grid reads no more than before the hashes were stored;
- the catalog's size is measured again, object by object.

## Alongside

A sweep skips code that an open stage is about to replace.

| Work | Plan | Waits for |
|---|---|---|
| Lints, phase by phase | [CLIPPY_LEDGER](plans/CLIPPY_LEDGER.md) | — |
| CodeQL | [VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phase 8 | — |
| Tests that keep the types from slipping back | [VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phase 8 | The types of stages 2 to 4 |
| Error reports: the pipeline without network, the audit of call sites, Qt messages, symbols (phases 1, 2, 4 and 7) | [SENTRY_PLAN](plans/SENTRY_PLAN.md) | — |
| Keyboard and screen reader, but for what stage 4 takes | [FOCUS_LEDGER](plans/FOCUS_LEDGER.md) | — |
| What the restyle left: the owner's choices, among them one filter style of seven | [UI_RESTYLE_PLAN](plans/UI_RESTYLE_PLAN.md) | The owner |
| Video playback: the app's own player (RM42), in place of the stopgap that decodes on the CPU where the GPU has no AV1 | [VIDEO_PLAYER](plans/VIDEO_PLAYER.md) | Stage 5's answer on who opens the file; the test of RM42 |
| Build flags for speed | [NIGHTLY_AND_BUILD_FLAGS_PLAN](plans/NIGHTLY_AND_BUILD_FLAGS_PLAN.md) | Stage 6, to be measured on the code that stays |
| Qt's font fallback | [FONT_FALLBACK_PLAN](plans/FONT_FALLBACK_PLAN.md) | — |
| Instruments and tracing: the G and O rows that no stage names | [FIRST_IMPORT_FOLLOWUPS_PLAN](plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md) | — |
| Test and lint rows of the memory plan | [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md) | — |
| Measurements: the performance baseline, a run on two drives, device checks | [PROFILING_PLAN](plans/PROFILING_PLAN.md), S-16.4 of [REFACTOR_LEDGER](plans/REFACTOR_LEDGER.md), V5 of [MULTI_DRIVE_LANES_PLAN](plans/MULTI_DRIVE_LANES_PLAN.md) | The user's drives, for some |
| Everything small | [OPEN_ITEMS](plans/OPEN_ITEMS.md) | — |

## Later

Not in order. The first is chosen when stage 7 is near.

| Feature | Plan | Needs |
|---|---|---|
| First release to other people | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 12.11 to 12.13 | The owner's decision to release (RM41); the notices of the bundled parts; an installer, signing and updates; the static build of Qt and FFmpeg; the oldest processor supported; versions frozen |
| Near-duplicates, the project's first goal | [PLAN](plans/PLAN.md) (M0, M3, M5), [TIER2_ANN_BAKEOFF_PLAN](plans/TIER2_ANN_BAKEOFF_PLAN.md) | The hand marks and the index comparison, which can start now. The comparison takes the candidates of both `PLAN` and `DATABASE`, and only those whose memory does not grow with the library. Then a model runtime; the design of the models' own run, apart from the first read (RM33); the hash and pair storage; disk room, about 100 GB, and about 225 GB more for the semantic model |
| Web client on the phone | Stage 5's design | Stage 5; the choice of its interface; network access, login, certificates, and a test on the phone |
| Several photos picked at once | [PAGED_GRID_PLAN](plans/PAGED_GRID_PLAN.md) 5.6, [MERGE_PLAN](plans/MERGE_PLAN.md) | Stage 4 |
| Other shared pieces: stacks, tags and captions written to files, a history for each file | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 3.3, 5.4, 7.1, 10.9 | Stage 4 |
| Delete to the Recycle Bin, recently removed, undo | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) | The history; what happens to a rating when a photo's last link goes |
| Integrity check, then move and archive | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 10.3, 10.5, 10.7 | Stored hashes. The check comes first, so that files are known good before any is moved |
| Work on stacks: edits as new files, RAW with JPEG, brackets | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 7 | Stacks |
| The other library features | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md), in its own order | Each its own |
| Search in captions, tags, cameras and albums | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 4.1 | None of the four exists yet; stage 3's search file |
| Merge, then upscale | [MERGE_PLAN](plans/MERGE_PLAN.md), [UPSCALE_PLAN](plans/UPSCALE_PLAN.md) | Several photos picked, stacks, a PNG encoder; for upscale a model runtime and the licence of its weights |
| Image quality | [IMAGE_QUALITY_PLAN](plans/IMAGE_QUALITY_PLAN.md) | Images labelled by the owner and a prototype, which can start now; a decode at full size; duplicate groups for its last phase |
| Languages | [LANGUAGES](plans/LANGUAGES.md) | Its phases 1 to 3; stage 2's typed errors, which are its phase 5; the owner's review of pt-BR, the second language |
| HEIC, AVIF, RAW and JPEG XL | [PLAN](plans/PLAN.md) | The decoders, under stage 1's size check; a new scan; for RAW also sidecar files and stacks |
| Semantic search, a map of similar pictures, near-duplicate videos, format conversions, gallery-dl, HDR posters, browsing any folder, ratings written into videos, a vision model as judge of hard pairs, packed thumbnail files | [PLAN](plans/PLAN.md) | A plan each; the first two need the embeddings |
| Following changes on Linux | — | Stage 7; a plan |
| Taskbar progress | [TASKBAR_PROGRESS_PLAN](plans/TASKBAR_PROGRESS_PLAN.md) | Stage 5 |
| A second reverse image search | [REVERSE_SEARCH_ENGINES_PLAN](plans/REVERSE_SEARCH_ENGINES_PLAN.md) | The owner's choice of engine; a probe |
| GPU thumbnails | [GPU_BATCHED_ENCODER_PLAN](plans/GPU_BATCHED_ENCODER_PLAN.md), [GPU_BATCH_FEASIBILITY](plans/GPU_BATCH_FEASIBILITY.md) | The open checks of the study. Hashes stay on the processor (RM31) |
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
| An unfinished review: delete | `DOCS_STALENESS_REVIEW_PARTIAL` | Its questions for the owner. Many concern files that are deleted too, so they go to `OPEN_ITEMS` |
| Ledgers: split by where each row belongs, then delete | `REFACTOR_LEDGER`, `REVIEW`, `REVIEW_LEDGER`, `NOTIFICATIONS`, `PROFILING`, `THUMBNAIL_RESAMPLING`, `CODEBASE_REVIEW_VALIDATION`, `CONSISTENCY_PROGRAM`, `BACKGROUND_JOB_AUDIT_FIXES`, `LINT_TOOLS` | The audit's decisions, and F-48 on what belongs in QML, to reference. `LINT_TOOLS`: clippy matters to the clippy ledger, the rest to `OPEN_ITEMS` |
| Mostly built or stale: reduced, then deleted with their stage | `MOUNT_POINTS` (6), `VOLUME_OFFLINE` (7) | `MOUNT_POINTS`: a mounted folder as a root, following links and "Use this disk" to stage 6. `VOLUME_OFFLINE`: the write states to stage 1, 7.7 to stage 7, the rest to `OPEN_ITEMS` |
| Lanes: delete | `LANE_FORMATION`, `LANE_TOTALS`, `MULTI_DRIVE_LANES` | Their decisions, to a new `LANES.md` in `docs/reference/`. The plans number theirs alike, so two of them get prefixes (`D-T`, `D-M`). 147 lines of code cite `D-L` IDs, and some 50 to 60 more the others. Their 20 open rows: nested mounts to stage 6, "database is locked" to stage 2, the second probe is answered by RM36, the rest to `OPEN_ITEMS` |
| Built: delete | `HEADLESS_SESSION`, `STORAGE_AND_CLEANUPS`, `DISK_ORDER_READS`, `IMPORT_TRACING`, `SCAN_OPTIMIZATION`, `FOLDER_NAME_ORDER`, `VERDICT_FIX`, `QML_FUNCTION_PLACEMENT`, `UI_UX` | Each has tests, measurements and decisions to move. The large ones: `IMPORT_TRACING`, its field contract to `LOGGING.md`, and its D-1 to D-9; `VERDICT_FIX`, the choices it asks the owner to confirm; `FOLDER_NAME_ORDER`, its figures and refused options, to the paged grid's plan; `SCAN_OPTIMIZATION`, what was never measured; `UI_UX`, a few leftovers |
| Delete with their stage | `SECURITY_FLOW_REVIEW` (1), `GRID_LOAD` (4), `TYPE_MISMATCH_VALIDATION` and `QT_SENTINEL_SWEEP` (4), `FAST_FIRST_IMPORT`, `DECODE_ONCE` and `IMPORT_READS` (6), `UI_RESTYLE` (when its choices are made) | `FAST_FIRST_IMPORT`: what stage 2 borrows moves in stage 2; the bulk writer's design, to the MFT plan. `GRID_LOAD`: its LD decisions still in force, to `IO.md`; its bug, that a window with a far selection never stops drawing, to `OPEN_ITEMS` now. `UI_RESTYLE`: its rules (section 2), to reference |
| Not finished: keep | `CATALOG_SIZE` | Reduced to D1, W10 and the hash storage. A3 and A4 to `OPEN_ITEMS`; the refused A2 to reference |
| Kept, but sorted | `OPEN_ITEMS` | Only what is left stays, in three lists: needs code or a decision, needs a run, needs a person |
| To reference | `DATABASE`, `VALUE_PROVENANCE_IDEAS`, and `scan-optimizations-validation` from `docs/webclient/` | `DATABASE`: its open measurements of engines are closed (RM15), and "attached" is corrected (RM13). Line citations become names, and the folder's README lists them. `STORAGE.md` is corrected with it |
| Ideas out, then delete | `UROCISSA_COMPARISON` | Three ideas, to the paged grid and the memory plan |
| One design in place of five | `WEB_CLIENT`, `WEB_CLIENT_DESIGN`, `WEB_CLIENT_RECONCILED`, `WEB_CLIENT_TECH_DECISIONS` and `INCREMENTAL_SYNC` in `docs/webclient/` | With stage 5. The rules for stage 7 move first |
| Goals and design only | `PLAN` | Its milestones and later list are here, and its open decisions are under Later |

Tasks found in `docs/eval` and `docs/reference` move to `OPEN_ITEMS` the same way.

### Where the rows of two shared plans go

Every open row of `BOUNDED_MEMORY_PLAN` and `STARTUP_PLAN` has one home:

| Home | `BOUNDED_MEMORY_PLAN` | `STARTUP_PLAN` |
|---|---|---|
| Stage 1 | 2.1.29 with 4.3.9; 2.2.7 to 2.2.10; 2.2.14 to 2.2.16, with `built_token` of 2.1.15; 3.1.8; 3.1.9 as RM16 changes it; what is left of 1.1.5; Q-R1 | 8.1, 8.3 |
| Stage 2 | 1.2.8 with 8.3.6 and the read census of 8.2; 1.2.9; 1.4.6 to 1.4.12; 2.1.28 with 3.5.4 to 3.5.6; 3.1.7; 3.4.4 to 3.4.6 with 2.1.27; 7.15.2. In the scan design: 2.1.17, 2.1.19, 2.1.21, 3.1.5 | 7.2 to 7.5 |
| Stage 3 | Pre-1.3 and Pre-4.2 first; 2.1.25 with 2.5.12 to 2.5.14; 7.16; 8.1 | 7.1, which is also 2.5.9 of the other plan |
| Stage 4 | 1.7.4, 7.2, 7.11, 7.12, 8.4 | 6.2 |
| Stage 5 | — | 8.2, 8.4, 9.1 |
| Stage 6 | 1.6.7, 1.6.8; 2.1.23, 2.1.26, 2.5.10, 2.5.11 and 4.1.8 as one piece; 2.6.5; 3.4.7, 3.4.8; 4.3.7, 4.3.8, 4.3.10; 4.4.4, which is also 4.5.4; 4.6.5 to 4.6.7; 4.7.3 | — |
| Stage 7 | 1.6.10, 1.8.7, 2.1.20, the journal's side of 3.1.5, 3.9, the journal's part of 8.6 | — |
| Hash and pair storage | 1.7.5, 1.8.8, 2.1.22, 2.1.24 with 4.1.7, 2.6.6, 2.6.7, phase 5, 6.5.4, 6.5.6, the pairing's part of 8.6 | — |
| Alongside | 1.2.10, 1.3.3, 1.8.6, 2.2.18, 2.5.15, 2.5.17, the rest of 8.2, 8.3.4, 8.3.5, 8.5 | — |
| Later, near-duplicates | 6.1 to 6.4, 6.6 to 6.8 | — |
| `OPEN_ITEMS` | Pre-1.2, Pre-2.7.2, Pre-2.8, 2.3, Q-SC1 | The timing of 2.2; the windowed looks of 4.3 to 4.5 and 5.3; the Linux build of 5.4; the first frame of 5.5 |
| With this cleanup | Pre-1.4 | 9.2 |

These are closed:

- by RM11: 7.4 to 7.10, 7.13, 7.17, 2.5.16, Q-G2 to Q-G4, and `STARTUP_PLAN`'s phase 6 but for 6.2;
- by RM9: 2.1.13, `view_epoch` (2.1.15, 2.2.13), 6.5.5, and 7.1.3 to 7.1.5;
- by RM37 to RM39: Q-S3 to Q-S7;
- with no use or no content left: 1.6.9, 1.8.5, 2.1.30, 7.14;
- because something else does the work: Pre-2.4 to Pre-2.6, Pre-3.3, 2.1.16, 2.1.18, 3.2.4, 3.2.5, 7.3;
- because they are built, though the plan says not: 1.8.9 for the passes, 2.2.17, 2.7, 3.1.10.

### Live documents

`tools/check_doc_refs.py` is extended first. A document is a record if it has the record header, and live if not; the two lists in the tool go. In live documents, links and their anchors are checked, a plan named without a
path must exist, and a file not made yet carries a mark that fails once it exists. Then this file drops its header, and a plan does when its stage starts, with its line numbers replaced by names. Plans under Later stay
records.

## Open questions

None. A question that a stage waits for goes in a table here, with the stage and a leaning.
