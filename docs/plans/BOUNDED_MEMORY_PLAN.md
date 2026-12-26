# Bounded memory: what is left

> Record: content as of commit `26a39a84`, 2026-12-25.

Nothing the app keeps in memory grows with the library: lists are read in pages, sorts go to disk, and sets stand in the catalog or in scratch files. There are no memory caps (RM45 of the [roadmap](../ROADMAP.md)). This file holds the
rows still open, with their design. Where the roadmap says otherwise, it wins.

The numbers of rows and decisions are cited by code, other plans and the roadmap, so they are kept. A number that isn't here is built, or was dropped.

## Status

Every row is open. "Stage" is the roadmap's.

| Stage | Row | Task |
|---|---|---|
| 1 | 1.1.5 | The last connections whose temporary files go to the system's folder |
| 1 | 2.1.29, 4.3.9 | A write whose photo is missing waits, and is tried again when the photo changes |
| 1 | 2.2.7 | The repair of a damaged catalog |
| 1 | 2.2.8, 2.2.9, 2.2.10 | The rebuild copies in pages and checks in the right order |
| 1 | 2.2.14, 2.2.15, 2.2.16 | The rebuild on a full disk, after a kill, and at the swap |
| 1 | 3.1.8 | A stopped pairing marks nothing missing |
| 1 | 3.1.9 | Cloud files in a scan |
| 1 | 8.1 | The generator of large catalogs |
| 2 | 1.2.8, 8.3.6 | Every read has a name and a limit |
| 2 | 1.2.9, 1.4.7 | What the writer knows of the log |
| 2 | 1.4.8 to 1.4.12 | The bounds of a batch, and their tests |
| 2 | 2.1.19, 2.1.21, 3.1.5 | The scan's tables and its one stream, in the scan design |
| 2 | 2.1.27, 3.4.4, 3.4.5, 3.4.6 | A removal ends and is discarded in pages |
| 2 | 2.1.28, 3.5.4, 3.5.5, 3.5.6 | The thumbnails to forget are kept on disk |
| 2 | 3.1.7 | Skipped folders are not kept in memory |
| 2 | 3.4.8 | `adopt_hidden_folders` goes |
| 2 | 7.15.2 | The edit worker, which is RM6's writer |
| 3 | Pre-1.3 | The upper-case rules, tested on Linux too |
| 3 | Pre-4.2, 7.16 | The search for a part of a name |
| 3 | 2.1.25, 2.5.12, 2.5.13, 2.5.14 | Where the key of a name is stored, and how a new version of it comes in |
| 4 | 1.7.4 | IDs reach QML exactly |
| 4 | 7.2 | Filter counts in steps |
| 4 | 7.11 | The folder tree, read in parts |
| 4 | 7.12 | The folder picker on Linux |
| 4 | 8.4 | Tests with lists above 2^31 entries |
| 6 | 1.6.7, 1.6.8 | The platform code for the journal and for volumes |
| 6 | 2.1.23, 2.1.26, 2.5.10, 2.5.11, 4.1.8 | After a new version, the work goes on in the drive's order |
| 6 | 2.6.5 | A test of the count of failures that can be tried again |
| 6 | 3.4.7 | The leftover temps are read in pages |
| 6 | 4.3.7, 4.3.8, 4.3.10 | A write doesn't hold the whole file |
| 6 | 4.4.4 (also 4.5.4) | The check of the thumbnail cache skips what is empty |
| 6 | 4.6.5, 4.6.6, 4.6.7, 4.7.3 | The thumbnail pass: a restored catalog, a new drive, a crash |
| 7 | 1.6.10, 1.8.7, 2.1.20, 3.9 | The journal pass |
| Hash storage | 2.6.6 (identity counters), 6.5.6 | The counts of duplicates, and two indexes less |
| Alongside | 1.2.10, 1.3.3, 1.8.6, 2.2.18, 2.5.15, 2.5.17, 8.2, 8.3.4, 8.3.5, 8.5 | Tests, lints and small things |
| Later, near-duplicates | 1.7.5, 1.8.8, 2.1.22, 2.6.6 (band counters), phase 5, 6.1 to 6.4, 6.5.4, 6.6 to 6.8, 8.6 | Pairs and groups of similar pictures |

## What still grows

Checked in the code. Anything found later is added here, with its row.

| What is held | Where | Ends with |
|---|---|---|
| The open list, its rows, the list that replaces it on a refresh, and the edits kept until it is read | `crates/client/src/shown.rs`, `grid.rs`, `stream.rs`, `crates/catalog/src/browse/read/grid.rs`, `pool.rs` | Stage 4, [PAGED_GRID_PLAN](PAGED_GRID_PLAN.md) |
| The folder tree, held three times | `crates/catalog/src/browse/read/tree.rs`, `crates/client/src/tree.rs`, `crates/desktop-library/src/folders.rs` | 7.11 |
| One folder's subfolders in the picker | `crates/platform/src/dir.rs`, `crates/desktop-shared/src/picker.rs` | 7.12 |
| The photos of a crop, and those done | `crates/desktop-gallery/src/bridges/gallery_state.rs`, `crates/library/src/coordinator.rs`, `crates/crop/src/lib.rs` | Stage 4, `PAGED_GRID_PLAN` 5.6 |
| Every picture's hashes during the pairing | `crates/catalog/src/work.rs`, `crates/dedup/src/join.rs` | Stage 3, which takes the pairing out of the app |
| Folders that a walk skipped | `crates/scan/src/walk.rs` | 3.1.7 |
| Folders, files and temps of a discarded removal, and the history of all scans at a removal's end | `crates/catalog/src/removal.rs` | 3.4.4 to 3.4.6 |
| The subfolders of each folder on a moved folder's path | `crates/catalog/src/tree.rs` | Stage 2, step 6 (RM6) |
| Temps left behind | `crates/catalog/src/removal.rs`, `crates/app/src/library.rs` | 3.4.7 |

With one file, not with the library: the output of a turn and the read-back of a write (4.3.7, 4.3.8).

## Stage 1

**1.1.5. SQLite's temporary files** go to `<catalog>.scratch/sqlite`, on the catalog's drive (D21). Three connections don't use it yet: the readers of a walk (`FolderRowReader::open`, `roots.rs`), the rebuild's connection to the file it is building, and the reader of the
thumbnail cache. The one opener of stage 1 sets it for all.

**2.1.29, 4.3.9. A write whose photo is missing.**

- Today a photo that isn't found in a folder that is there counts as a failure. Five tries go by in about 30 seconds, and nothing sets the number back. Once the catalog marks the photo as missing, the write is dropped (`drop_gone_write`), and with it a turn that was not yet in the file.
- The write waits instead, with its cause, in the list of RM12. It costs no try, and it is never dropped because its photo is missing. No scan is queued for it (RM38).
- Three triggers take a write out of its wait today: `files_unpark_writes`, `links_unpark_writes` and `links_unpark_writes_new`. They notice only that a photo is missing or present, or that a link moved or was added. The wait has to end at any change the catalog sees for the photo: folder, name,
  presence, file reference, size, date.
- Tests: a photo deleted and put back under the same number keeps its write, and gets it; one renamed in its folder gets it after the scan; a write that failed many times is made after its photo changed.

**2.2.7. The repair.** One page that can't be read empties the whole catalog today (`restart_without_rows`, `rebuild.rs`). How the repair works is in the roadmap (stage 1, part 3, and RM48): page by page with SQLite's recovery extension, into a new file, with a list of what was lost.

- First it is found out which file is damaged: the range that failed is read once more from the old file alone. If that works, the new file is the damaged one, and only the copy begins again.
- A row that breaks a rule, such as a second one with the same key, can come from a damaged page that SQLite did not notice. So the old file is checked before the row is blamed.
- What referred to a lost row is taken out with it, one level after the other.

**2.2.8, 2.2.9, 2.2.10. The rebuild.**

- Every table with row numbers is copied by them, also one whose key has several parts (`file_writes`, `meta`, `temp_leftovers`). Read by its key, it would go through an index of the old file, so a damaged index would fail a copy that doesn't need it. Only `border_sides` and
  `pdq_pairs`, which have no row numbers, are read by their key.
- Two steps still read a whole table in one statement: `copy:borders` and the one that fills `volumes`. They become part of the copies in pages.
- The check goes through the tables with the parents before their children, not by name.
- All indexes are made anew from the rows (Q-R1). Copying them would be about twice as fast and would carry their damage over.

**2.2.14, 2.2.15, 2.2.16. The rebuild's end.**

- A test fills the disk during the rebuild: the old file and what was built stay, and it goes on when there is room.
- A test ends the process at random points, and the result is the same as without.
- After a crash at the swap, the file under the catalog's name is recognised by a random number (`built_token`) that the rebuild wrote into it and into its own record. Size and date don't do, since a copy keeps them, and a file number can change with the rename. The file is opened read-only for this,
  under the owner's hold.

**3.1.8. A stopped pairing.** When the pairing of new with missing photos is stopped, the walk still marks photos as missing and counts as finished, and the next walk starts the pairing over, so its later steps are never made for that scan. A stop has to make the walk
unfinished. The first step, which only takes rows the walk has just stored, is stopped only by the app's end, so that a walk that had to make way doesn't leave its photos looking new.

**3.1.9. Cloud files.** The walk doesn't look at the kind of a reparse entry: it keeps a file's row and skips every such folder. RM16 says what it does instead. The kind of a cloud entry is `tag & !0x0000F000 == 0x9000001A`.

**8.1. The generator.** A program that makes a catalog of any size, with invented photos and no files.

- Every value that a trigger keeps is made too, and compared with a count from the rows: `folders.present`, `counts`, `root_sets`, `hash_runs`, what each photo owes.
- Photos have several links in some cases, every folder has a row, and the library spans several volumes on several drives, so that lanes run side by side.
- It runs in a process of its own and is cached by the catalog's layout.
- It can measure the peak of a process's memory (`peak_private_bytes`, of 1.6.8).

The generators that exist make files or folder trees, not a catalog: `pg_scan::synthetic`, `crates/bench/examples/first_import_probe.rs`, `tools/profiling/synthetic_library.py`.

## Stage 2

**1.2.8, 8.3.6. The reads.** RM6 allows no read of more than 2 seconds, and wants a name for each.

- The time is measured where the read is held: in the layer over SQLite's file system that reads ahead (`crates/sqlite/src/ahead.rs`), not in a second one, and only in the build for checks. In a write-ahead log a reader takes a shared lock on one of the slots after offset 3, and gives it back at its end. That
  catches every connection, reads outside a transaction, and rows left open during slow work. A wrapper around transactions would miss the last two, which are the likely ones.
- A read in slot 0 needs nothing from the log and holds nothing up, so it is listed apart, and so are locks of a checkpoint. A read whose connection also holds the write lock is a write.
- The name is set for the thread (`read_tag`), like the names of writes. A lint refuses a read transaction in production code that has none.
- Tests: rows held during a pause give one read of that length; a transaction gives one; a write isn't counted as a read.

**1.2.9, 1.4.7. The log.** The largest size of a log is kept by the path the catalog was opened under, so the same file under another spelling, or an attached one, is counted wrongly. It is kept by the file. `pg_sqlite::wal_frames` gives two numbers, how much is in the
log and how much is copied, and drops the second. The writer needs both.

**1.4.8 to 1.4.12. A batch.**

- Two constants say how many pages a row writes: 40 (`PAGES_PER_ROW`, `batch.rs`) and 2, which is measured (`P_PIN`, `missing_writes.rs`). One stays, and the bound counts the pages that can't be written out because they are in use.
- A batch refuses a catalog that has no write-ahead log, and an attached file without one that it could write to: there, writing pages out early can fail.
- If writing pages out early reports that the file is busy, the batch is committed. Today it is lost.
- Tests: a reader that keeps its state for 5 seconds; and a rating within 150 ms while batches run, by RM6's own test.

**2.1.19, 2.1.21, 3.1.5. The scan design** (stage 2, step 2, with RM27) replaces the tables once planned here. It takes from them:

- a scan has a kind (walk, MFT read, journal pass);
- a scan row can be found by its library folder's key (`root_key`), which 3.4.6 needs;
- the journal's state is kept for each library folder on each volume, and for each folder beside its row, not in it. No table that belongs to the journal is carried into a rebuilt catalog;
- the code that lists a folder hands over one stream: subfolder, photo, cloud entry, link, skipped entry, end of the folder with its counts. One consumer takes it for the walk, and later one for the journal pass. `SortedSink` and the keys in `order.rs`, which nothing uses, are deleted, since no outcome
  depends on an order.

**2.1.27, 3.4.4 to 3.4.6. A removal.** Three transactions grow with the folder or with the app's age.

- **Discarding** the writes kept by a removal deletes every photo of the folder in one transaction, on the window's thread, with three lists in memory. It becomes a mark at the removal (`root_removals.discard`) that wakes the job. The job then deletes in pages as it does otherwise, but no
  longer spares photos with a write that waits. It forgets the thumbnails page by page, so no search through the whole cache follows, and it goes on after a crash.
- **Empty folders** are deleted in pages, children before their parents, then the merged folders that no folder belongs to any more. Today it is one statement.
- **The history of scans** is read whole at the end of each removal, and nothing else ever deletes from it. The scans of a folder are deleted by `root_key`, and a finished scan deletes the earlier ones of its folder.
- Tests: a removal discarded halfway and killed goes on; a folder of 100,000 empty folders goes in pages; each library folder keeps one finished scan.

**2.1.28, 3.5.4 to 3.5.6. The thumbnails to forget.** When the pairing finds that a photo was replaced or deleted, its thumbnails must go. The IDs wait in memory, and above 1,000 in a temporary table, so a crash loses them. A photo replaced by one with the same date and
turn would then keep the old picture.

- They go into a table (`thumb_forget`) in the transaction of the pairing's page. The lists in memory and `spill_outbox` are deleted.
- They are taken from there after a pairing, at the start of each thumbnail pass and at the start of the app: a page is read, forgotten in the cache, then deleted. To forget twice does no harm.
- Today a stop can't end this work, since the library passes a mark that is never set (`crates/library/src/passes.rs`).
- Tests: a kill between the two steps; a pass that starts with entries waiting.

**3.1.7. Skipped folders** go into the scan's state in the catalog as they are met, not into `Walker.skipped`. What marks photos as missing reads them from there.

**3.4.8. `adopt_hidden_folders`** finishes removals that an old build left halfway, and looks through all missing photos at each start. The first conversion finishes them once, then the function is deleted.

**7.15.2. The edit worker** is the writer of RM6. From this plan's design it takes the limit of 1,000 waiting edits, and that an answer names the state it was committed in.

## Stage 3

**Pre-1.3. Upper case.** Before the order of names is decided, these run on Linux as well as on Windows: names that differ only by case, keys of file references, the pairing over several volumes, and the tests of the upper-case table.

**Pre-4.2, 7.16. A part of a name.** RM13 has the design: a file of its own, FTS5 with its index of three letters, and its own tables of changed links and folders. From this plan:

- The table holds no names and only which entry has which letters (`content=''`, `detail=none`).
- Text of one or two letters is looked up in the index's list of terms (`fts5vocab`), as a range of terms that begin with it. For this each name is stored with two characters `U+0001` after it, so that its last letters begin a term too.
- The index is used while the entries it names are fewer than an eighth of what is searched, and the pages are sifted otherwise. The eighth is a starting value.
- Today each letter typed reads the whole folder (`pg_contains`, `crates/query/src/lib.rs`).

**2.1.25, 2.5.12 to 2.5.14. The name's key.** Today the index `links_mn` computes the key of a name, and a new version of the key is brought in by one `REINDEX`, during which nothing else is written. Until it ends, the index disagrees with the function, and a delete can fail as if the
file were damaged. By RM29 the key stays in the index only, unless a measurement asks for a column, and a new version is a conversion into a new file. So the `REINDEX` goes, and with it the time in which the two disagree. A test holds that a catalog of another key version is
converted before anything is deleted from it.

## Stage 4

**1.7.4. IDs in QML.** File IDs cross as `f64` today (`viewedFileId`, `crates/desktop-gallery/src/bridges/gallery_bridge.rs`), which is exact only up to 2^53. They cross as decimal text. The rules for numbers in Qt are in `PAGED_GRID_PLAN`.

**7.2. Filter counts.** One statement counts the whole folder, sorting its rows (`crates/catalog/src/browse/read/facets.rs`). Over all of E: it did not end within 120 seconds (2026-12-01). It is split into steps by a key's range, and what each step found is added up in a file, so that the counts can be
shown as they grow. A number is kept until its revision changes (RM9). First it is settled whether the counts of the sort tables can answer (stage 3).

**7.11. The folder tree.** The rows of all folders took 0.38 seconds to read (559,138 folders, 2026-12-01), and each has the number of its photos (`folders.present`). The tree is read in parts: only what is open and near the screen is held. Its current row
belongs to the model, and not to Qt's list. A folder can have 64,106 subfolders. No file is written for it. The tree stays merged over all drives.

**7.12. The folder picker** lists a folder on the window's thread (`folders_in`), which matters only on Linux. A worker does it, and sorts on disk what is over 4 MiB of names. A new folder cancels the old one. Its order is `PathBuf`'s.

**8.4. Long lists.** The app gets a list of made-up entries (`--synthetic-list`) and writes its state for a test to compare (`--dump-state`, `--bar-at`). Two scenes: `huge-list` with 2,148,532,231 entries, more than a signed 32-bit number holds, and `huge-keys` with IDs above 4,294,967,303.

## Stage 6

**1.6.7, 1.6.8. The platform code,** on Windows only. A trait `Journal` lets a made-up volume stand in for tests.

| Function | What it does |
|---|---|
| `JournalHandle::open` | Opens the volume's root folder to read attributes, shared for everything |
| `query` | The journal's ID, its first, next and lowest valid position, its size. Error 1179: there is none. 1178: it is being deleted |
| `read` | Reads records without administrator rights (`FSCTL_READ_UNPRIVILEGED_USN_JOURNAL`, 0x903AB), versions 2 and 3, all reasons, 1 MiB at a time. Each length and position is checked before it is used, and positions must rise. Error 1181: the position is overwritten. 87: it is not valid |
| `open_by_id`, `links`, `dir_path` | A file by its number, all its names, a folder's path. Tested without administrator rights on C:: a number with another count of reuse fails with 87, so a new file never passes for the old one; `FileNameInfo` gives one name without the drive; `FindFirstFileNameW` gives all names |
| `unpriv_selftest` | Whether that way of reading works on this volume. It writes no file: it compares a recent record with what the drive says (stage 6, item 1) |
| `access_projection` | A hash of what decides the user's access: the user, the groups that are on or only deny, restricted groups, an app container and its rights, the integrity level, and three privileges (backup, restore, change notify). The groups that name one sign-in are left out, else each sign-in would look like new rights |
| `probe_entry` | Whether a folder holds exactly this name |
| `mount_root` | The place a path is mounted at, from its text alone |
| `VolumeGuard` | Lets go of a volume that is about to be ejected (`CM_Register_Notification`), while something is read from it |

A journal is made or enlarged by the system service (RM39), and nothing waits on it (RM43), so neither is needed here.

**2.1.23, 2.1.26, 2.5.10, 2.5.11, 4.1.8. After a new version** of the import or of the borders, the photos concerned are marked with a 2 in the order of their IDs, and a second step then turns each 2 into a 1, which puts it into the list of open work. The plan was to read
the 2s in the drive's order instead, beside the list, without the second step.

- **First to settle, with RM33's list of open work** (stage 2, step 12): it says that all photos are marked first, in the one index. Then there are no 2s, and these rows are dropped.
- If they stay: how far each volume is stands in a table (`bulk_walks`), stored with the batch it belongs to. It is only a help. The end is reached when no 2 is left (`counts.stale`, `counts.borders_stale`), not at the end of the volume. A photo whose place or presence changes meanwhile is set to 1 by a
  trigger, since the walk may already be past it. Progress counts both numbers.

**2.6.5.** A test that `counts.failed_retryable` agrees with the failures, once RM12's retries exist.

**3.4.7. Leftover temps** of a removal are read whole (`temp_leftovers`), and so are all marks of removals for each path asked (`under_marker`). Both are read as needed. RM23 changes what happens to the temps themselves.

**4.3.7, 4.3.8, 4.3.10. Large files.**

- Reading back a rating, the check of the rotation after ExifTool, and the recovery's look at a temp read the whole file, because `Meta::read` takes its bytes. `pg_metadata` gets a way to read only the parts with metadata from an open file: a JPEG's segments before the picture, the
  chunks of PNG and WebP, a TIFF's directories.
- A turn gives its result as one block of memory (`Outcome::Rewritten`). It is written into the temp as it is made. The turn itself needs the whole picture, for one file at a time.
- The test with a file of 1 GB is switched off and only estimates. It gets a real file, and fails above 64 MiB, but for a turn.

**4.4.4. The cache's check.** It goes through the numbers of the entries in blocks of 65,536, also those where nothing is left, so it takes longer with every thumbnail ever made. It jumps to the next block that holds an entry or a stored total.

**4.6.5 to 4.6.7, 4.7.3. The thumbnail pass.**

- **A catalog older than the cache,** such as a restored one. Its change numbers then lie below the cache's mark. Today that starts a read of all photos in one piece (66.8 seconds at 4.6 million, 2026-12-01). At each opening of the cache its marks are compared with the catalog once, before a scan
  can raise the numbers. If one is ahead, all marks go, also those of an unfinished walk, and the pass walks in pages. `thumb_candidates` always gets a mark and reports one that is ahead. If the catalog has already passed the old mark, this can't be noticed.
- **A new drive** makes the pass walk through all drives, since the lowest mark counts for all. Only the drives without a mark are walked.
- **A crash** starts a walk from the beginning, since the position is stored only when a pass ends. It is stored with each batch: the failures go into the catalog first, then the thumbnails and the position into the cache, in one transaction. The position is the lowest page that isn't done, since
  results come out of order. The lowest change number of a photo to be tried again is stored with it. A cache that is full stores the position too; today each round walks up to it again.
- A check of the query plan for the cache's `entries_at`.
- Tests: a kill after each batch leaves no photo out and loses no failure; a new drive is walked alone; a mark ahead of the catalog.

## Stage 7

One design for the journal pass is written in [NTFS_MFT_SCAN_PLAN](NTFS_MFT_SCAN_PLAN.md) before the stage starts, and RM18, RM37 to RM39 and RM43 decide most of it. This is what this plan adds. An older and longer text is at `14856c5f:docs/plans/BOUNDED_MEMORY_PLAN.md`, step 3.9; where it judges by
folder listings, walks by itself, asks for consent, or doubts detachable drives, the rules above replace it.

**3.9. The pass.**

- **One read for all.** A volume's journal is read once for all library folders on it, from the lowest of their positions. Each gets only the records under it, and its position moves only when its own work is done.
- **A folder that spans volumes** has a position on each. A volume that is mounted or taken away inside it leaves a record at that folder in the outer volume.
- **A walk's position** is taken before its first listing on a volume, and counts only once the walk is complete, and only if the journal still reaches back to it.
- **The last record** that was read is remembered, and looked for again at the next look. A position from a walk that found no record yet has none, and then ID and range alone decide.
- **Hard links.** A record of a changed link names one folder, and the file's other folders are looked at too. A file has no main name.
- **Access rights.** When `access_projection` differs, folders are asked again whether they can be read, which takes 5 to 25 minutes for 10 to 50 million folders (calculated). No walk is needed.
- **A resume** is refused if the journal's ID, its range, the access rights, the volume or the library folder's own number changed. Nothing has been marked missing by then, so a new pass gives the same result.
- **A drive that is away** is skipped, and its position waits.
- **What it needs** (calculated): about 140 MiB of memory whatever the library's size, and 60 to 100 bytes on disk for each folder. Without a change at most 0.2 seconds, 1 to 3 seconds for 10,000 changes, 45 to 100 seconds for a day with a million records.
- **Tests:** the pass on a made-up volume and on real NTFS gives the same catalog as a walk, also with passes that are stopped and mixed with walks; and with a virtual drive, a journal deleted, made again, overrun and rolled back.

**Accepted,** beside what RM43 names:

- A file that is open or has several names keeps its last recorded size and date until its folder's entry is renewed.
- A file changed while the pass runs is stored as it was read, and the next look corrects it.
- A folder without a record, which could no longer be read for a reason other than its rights, counts as readable until something changes in it.
- Rights given to one sign-in only are looked at again when the folder or its parent has a record, or at a full scan.

**1.6.10. `first_call`** opens a folder and asks for its first entries, to know whether it can be read. It is built only if the pass's design uses it.

**1.8.7. What the user is told** of a journal (none, a gap, too small) is RM39's row of the drive, in place of the three notices planned.

**2.1.20. The app's own writes** are told apart by RM53's record, which holds NTFS's number of the write. The two columns planned on `files` are not needed.

**Refused:**

| | Why |
|---|---|
| One position for each volume, shared by its library folders | Each folder's scan ends at its own position |
| Keeping the journal's tables through a rebuild | They are cheap to make again |
| Reporting only records of closed files, or only some reasons | It hides changes |
| Reading Windows' upper-case table from the drive | It can't be opened without administrator rights |

## Hash storage

- **2.6.6. The counts of duplicates** come from `hash_runs`: for each hash the number of photos and of present ones. They become part of `counts`.
- **6.5.6. Two indexes,** `analysis_file_hash` and `analysis_pixel_hash`, are no longer needed for the Duplicates filter. The one that `CATALOG_SIZE_PLAN`'s B3 needs stays in some form.
- **What the filter leaves out.** When the last present copy goes, or the first comes back, the missing copies are not marked as changed: that would touch every one of them in one statement. Only present photos are listed, and one that comes back is marked by its own change. So a list that shows missing photos is read
  anew, not brought up to date.

## Alongside

- **1.2.10.** The build for checks, in which SQLite refuses an undeclared write of `missing`, runs with the scenarios of `pg-driver`.
- **1.3.3.** The checks of query plans run without statistics first, then with those of a billion rows.
- **1.8.6.** `PassPhase::Rebuild` is deleted: nothing sends it.
- **2.2.18.** The comment at the top of `crates/catalog/src/schema.rs` still names `carry_rows`, which is gone.
- **2.5.15.** Each family of counts can be counted again from its rows, page by page, for RM35's check in the health panel.
- **2.5.17.** A random test of writes during an upgrade: filters, the sort by date and the list equal a fresh count at every step.
- **8.2.** A list of all statements (`just plans`): name, plan, temporary sorting, how many rows a write touches, and whether an order is complete.
- **8.3.4, 8.3.5. Lints:** `pending_now!` and `taken_now!` wherever the two values are read; no automatic index on a large table; an index for each reference to another table; no upsert on `analysis` and no `REPLACE` on `files` or `file_writes`; no unchecked number between Rust and Qt.
- **8.5.** The reference documents say what this plan built.

## Later: near-duplicates

Stage 3 takes today's pairing out of the app, and how similar pictures are found and stored is designed anew. The roadmap says what that design keeps to. From this plan:

- Today's join holds about 270 bytes for each picture, and refuses more than 268 million (`MAX_PICTURES`, `crates/dedup/src/join.rs`). Reading the IDs alone took 46 seconds for 97.6 million photos (2026-12-01).
- The greatest distance is 31, and the result doesn't depend on when the pairing runs: each new picture is compared with every stored one, missing ones included, and readers leave the missing out (D25).
- The idea to start from: the stored side is on disk, in the join's own order for each of its 16 parts, grows by adding and merging, and is read in sequence for many new pictures and by blocks for few. Before anything is made for groups of very many similar pictures, their size is measured on a real library.
- Counts by distance use the bands 0 to 7, 8 to 15, 16 to 22 and 23 to 31, which are not final.
- No method compares all pairs exactly in much less than quadratic time in the worst case, and a group of k similar pictures has about k² pairs.

## Decisions in force

These are built. Code names them by number, and "plan" with a section there means this file.

| | Decision | Section |
|---|---|---|
| D2 | SQLite's temporary data is on disk (`temp_store = FILE`), never in memory. A check refuses the other setting | 1.1 |
| D21 | The folder for it lies beside the catalog. SQLite knows only one for the whole process, so a catalog's folder stays claimed until the process ends, and two catalogs in one process share the last one set | 1.1 |
| D3 | Each connection says what it is for (`Role`), and each role has a fixed cache, chosen for speed and not from the memory installed | 1.2 |
| D31 | A long set is read in many short reads. Rows that change meanwhile are read again, until a read finds none. RM6 sets the limit of 2 seconds | 1.2 |
| D18 | A background batch writes its pages out early and ends at a number of rows, after 250 ms or at 16 MiB, so it stays under about 26 MiB. RM6 replaces how the log is held small | 1.4 |
| D8 | `pending` is 0, 1 or 2; 2 means owed since a new version. Writers set only the flag, and a trigger gives the photo its new change number | 2.1 |
| D7 | When a photo's analysis goes, the photo is owed again and its borders are not | 2.1 |
| D24 | On a large table each rule of uniqueness is an index with a name, so that a rebuild can leave it out and make it at the end | 2.1 |
| D23 | A rebuild moves the old file aside, builds beside it in steps that each survive a crash, and swaps at the end. The old file is watched by its change counter | 2.2 |
| D20 | A new version costs the start nothing. The marks are set in batches afterwards, and every reader sees the exact value meanwhile, by the ID the batches have reached | 2.5 |
| D32 | A read that needs a step that isn't done refuses inside the catalog, not at each caller | 2.5 |
| D22 | Counts stand in one row, kept by triggers. Each family can be counted again by itself | 2.6 |
| D10 | `missing` is written one row at a time. The build for checks refuses any statement that isn't on the list | 3.8 |
| D6 | A pass works on what was owed when it started and still is. What changed since waits for the next pass, and leaves the total as it was | 4.1, 4.2 |
| D16 | A lease is a row in `scan_leases` with a kind and the time it was last renewed. RM7 makes most of them needless | 2.5 |
| D27 | Whether a photo is a duplicate is read from `hash_runs`. When a second copy comes or the last one goes, both photos are marked as changed | 6.5 |
| D29 | Numbers go to QML so that they stay exact: ranks and counts as `f64` below 2^48, IDs as decimal text. "Numbers" in [PAGED_GRID_PLAN](PAGED_GRID_PLAN.md) has the rest | 1.7.4 |
| D35 | The thumbnail pass keeps one mark for each height and drive. The height in use is never pushed out of the cache by others, or each round would walk the whole library again | 4.4 to 4.6 |

**Refused,** and not to be proposed again without new facts:

| | Why |
|---|---|
| A limit on memory, or one worked out from the memory installed | The owner's decision (RM45) |
| A mark on each photo for "seen in this scan" | It was most of a rescan's time when it was measured |
| Copying the list of work at a pass's start, or one read held for the whole pass | The first grows with the library, the second stops the log from being emptied |
| A copy of the cache's totals taken at each start | It reads every entry |
| Marks of the thumbnail pass for each height, with their own lists | The change numbers do the same |
| Folding the check for duplicates into one trigger that marks all missing copies | One statement would write as many rows as there are copies |

**What can't be done better:**

| | Cost |
|---|---|
| R1, R2 | A rebuild needs room for the old and the new file, and rewrites every row. A resume loses at most one statement, such as the making of one index |
| R5 | A photo that goes missing or comes back touches each of its pairs |
| R8 | Removing or marking many photos reads at random in every index but one. On a hard disk that is slow |
| R-SCAN | A walk lists every entry and looks each up in the catalog |
| R-TH1 | A thumbnail height without a mark walks all photos once |
| R-UP1 | A new version writes a mark into every photo's row |
