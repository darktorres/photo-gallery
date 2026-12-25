# Roadmap

> Record: content as of commit `341a04a4`, 2026-12-25.

The app shows and sorts a very large collection of photos and videos on the user's own drives. This file says what is built next, in what order, and which rules span several plans. Some rules hold a whole design;
what they don't say is in the plan, and so is the status of a piece of work. Where a plan disagrees with this file, this file wins. Most plans still have to be corrected: each is when its stage begins or when it is [cleaned up](#cleaning-up-the-plans).

**Rule for every choice:** the most proper design. Churn and effort are no criterion.

The rules RM1 to RM57 are the owner's decisions; only the owner changes them. They say what holds when their stage is built ([which stage builds which rule](#which-stage-builds-which-rule)); the State column under [Order](#order) says
what is built.

**Until stage 1 is built,** these are the worst known dangers:

- no backup of ratings and marks is made. So the whole folder of the catalog is copied to another disk now, while the app is closed;
- a rebuild that meets a row it refuses opens an empty catalog, and a newer build converts an older catalog without asking;
- settings that can't be read turn the detections on;
- `pg-driver` runs detections that the settings have off, so it runs no job on the user's catalog;
- the reverse image search sends the photo's position;
- removing a library folder also gives up the changes not yet written into its files, and its question doesn't say so;
- a border cut overwrites the original and keeps no copy of it, and a second one can destroy the leftover of a failed first one, which can be the only whole copy.

Contents:

- [Reading this file](#reading-this-file): IDs, words, drives, and which stage builds which rule
- [Order](#order) and [gates](#gates)
- [Rules](#rules): [the project](#the-project), [the catalog](#the-catalog), [clients, lists and search](#clients-lists-and-search),
  [scans and the journal](#scans-and-the-journal), [a photo and its data](#a-photo-and-its-data), [reading files](#reading-files),
  [writing files](#writing-files), [video](#video)
- Stages: [1](#stage-1-protect-photos-and-the-catalog), [2](#stage-2-foundations), [3](#stage-3-paged-grid-catalog-side),
  [4](#stage-4-the-new-grid-in-the-window), [5](#stage-5-server-split-local-only), [6](#stage-6-import), [7](#stage-7-change-tracking), and
  [the hash storage](#hash-storage)
- [Alongside](#alongside), [Later](#later), [Cleaning up the plans](#cleaning-up-the-plans) with [the rows of two shared plans](#where-the-rows-of-two-shared-plans-go) and [live documents](#live-documents), [Open questions](#open-questions)

## Reading this file

| ID | Where it is defined |
|---|---|
| RM1 to RM57 | Here, under [Rules](#rules); RM14 under [Hash storage](#hash-storage) |
| C, D10 to D14, G1 to G6, L, O1 to O27, R, V, W, X | [FIRST_IMPORT_FOLLOWUPS_PLAN](plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md) |
| G13, G14 | [PAGED_GRID_PLAN](plans/PAGED_GRID_PLAN.md) |
| LD | [GRID_LOAD_PLAN](plans/GRID_LOAD_PLAN.md) |
| SEC | [SECURITY_FLOW_REVIEW](plans/SECURITY_FLOW_REVIEW.md) |
| "Item" 1 to 13, in stages 1 and 2 | [SECURITY_HARDENING_FIXES](plans/SECURITY_HARDENING_FIXES.md), called the fix list. The items of stage 6 are its own |
| D1, A1 to A4, B1 to B6 | [CATALOG_SIZE_PLAN](plans/CATALOG_SIZE_PLAN.md) |
| Another ID | Its plan is named beside it. The web files use some O numbers twice, so their file is named too |

| Word | Meaning |
|---|---|
| User, owner | The user is whoever uses the app. The owner decides about the project, and is its only user at present, so "the user's catalog" is the owner's real one |
| Window, desktop | `gallery.exe` |
| Server | The process that owns the catalog. Until stage 5 that is the window's own process, and a rule that names the server holds for it |
| Client | A window, and later also a browser |
| Decoding helper, system service | Programs of their own that decode files from outside (RM26), and that do what needs administrator rights (RM49) |
| `pg-driver` | The command-line tool for development |
| Drive, volume | One file system with its own serial. Several can lie on one physical disk. A hard disk is one with turning platters, unlike an SSD |
| Library folder, root | A folder whose photos the user added to the library, with those below it |
| Photo | A picture or a video that the catalog knows (RM47) |
| Link, entry | One name of a photo in one folder. A hard link is a second name for the same file on a drive; a followed link leads to another folder or file |
| File reference, number | The drive's own number for a file |
| ID | The catalog's number: a link ID names an entry in a folder, a file ID the picture (RM8) |
| List position | Where a photo stands in a sorted list (RM8). "Position" alone is a photo's place on the map or, at a journal, how far it was read |
| Change number | The server's number for a kind of thing that changed (RM9). "NTFS's number of the last change" is the drive's own (RM18) |
| Hash of the bytes | Made of the whole file. It counts only while the file is unchanged since it was made |
| Fingerprint | What tells two builds of the app's programs apart (RM49) |
| Change time | The time of a file's last change of any kind, its name and access rights included. NTFS and ext4 keep it beside the date, and few programs can set it |
| Pixel hash | The hash of the decoded pixels |
| Missing | The photo's drive is connected, its folder could be read, and the file is not there. On a drive that is away a photo is "not connected" |
| Locate | The user shows where a missing or not connected photo, folder or drive is now (RM28) |
| Renumbered drive | One that came back with another serial, for example after a format or a repair |
| Pairing | Deciding which new files are known photos that moved on their drive or were saved over (RM19). In the near-duplicate search: finding pictures that are alike |
| Walk | Listing the folders one by one |
| Scan | The comparison of a library folder with its drive, by a walk or by reading the MFT, the drive's table of all its files (RM51) |
| Complete scan | A scan of one library folder that came to its end, stopped and continued or not. A drive is scanned completely when each of its library folders is |
| Full scan | A complete scan that was not continued after a stop. A pause while the app runs is no stop. A full rescan is one of a folder that was scanned before |
| Import | Reading a new or changed photo's details from its file, after the scan has found it |
| Shared read | The one read and decode of each file for everything RM33 names (stage 6, item 3) |
| Pass, round | A pass is one kind of background work, such as the import or the borders. A round is one turn of all passes over what is left to do |
| Detections | The passes for borders and for duplicates |
| Lane | The queue of work of one physical disk |
| Frontier | The folders that a stopped walk still has to list |
| Filing | Putting a photo into the sort tables of the paged grid |
| Reference list | The whole list as the app reads it today, which the tests keep for comparison |
| Preparation | What is done to a catalog before the app opens it: migrations and rebuilds |
| Conversion | A migration that builds a new file (RM10a) |
| Rebuild, repair | A rebuild makes the catalog anew from the old file, a repair does it from a damaged one |
| Compacting | Writing the catalog without its unused pages (`VACUUM`) |
| Journal | The change journal that NTFS keeps on each drive |
| User file | The small file beside the catalog that holds the user's data (RM54). The catalog has a copy of it |
| WAL, log | SQLite's write-ahead log. What the app writes down about its work is "the logs" |
| Session | The folder, the sort and the photo that were shown last. The one of Windows is always called the Windows session |
| Inbox | The list in which the app tells and asks (RM46) |
| Verdict | The user's choice for a photo: reject, maybe or pick |
| Turn | A rotation the user gave |
| Fix mark, border mark | The user's note that a photo needs work, and that what was found is not a border |
| Temp | The new file that the app writes beside a photo before it takes the photo's name (RM53) |
| Cut, crop | A cut makes a version of the photo without its borders, beside the original (RM56); a crop saves a cropped copy in a folder that the user chooses (RM22). A "free crop" is a later feature, and makes an edited version as a cut does |
| Edited version | The file that a cut, or later another edit of the picture, makes beside the original, which stays as it is (RM56) |
| Stack | Several files that the grid shows as one, such as an original and its edited version (RM56) |
| Placeholder | The small blurred preview kept in the catalog. A photo whose content is only in the cloud is "online-only" (RM16) |
| Image key | The name of one version of a picture |
| The user's data | Ratings, verdicts, fix marks, border marks, turns, and stacks with their edits, together with what still waits to be written into files |
| The web files | The five designs in `docs/webclient/` that stage 5 replaces |

The owner's drives, which the tests and figures name:

| Drive | Kind | What it holds |
|---|---|---|
| C: | SSD (SATA) | Windows |
| D: | SSD (NVMe) | The catalog, the thumbnails, the project |
| E: | Hard disk | The library: 97,672,357 files in about 589,000 folders |
| F:, G: | Hard disks | Other files. Used for tests |

### Which stage builds which rule

| Stage | Rules |
|---|---|
| Always | RM1, RM4, RM10b, RM15, RM40, RM41, RM45 |
| 1 | RM7; RM10a's refusal to convert and its step back; RM12 for writes; RM16, RM17; RM19 to RM26; RM28; RM44 for two drives with one serial; RM46; RM47 but for the letting go of photos; the check of the catalog in RM48; RM49 for the decoding helper; RM53 to RM55; RM57's "Stop" |
| 2 | RM6, RM8, RM9; RM10a's new file; RM27's tables; RM30; RM33's list of open work, for the import; the rest of RM44; RM46's codes; RM48's checksums; RM57's Ctrl+Z |
| 3 | RM5, RM13, RM29, RM35; the catalog's side of RM11; the tables of RM33 and RM56; storing RM18's change times |
| 4 | RM11 in the window; RM56 |
| 5 | RM2, RM34, RM52; RM46's other notifications; RM49 for the server |
| 6 | RM12 for reads; the rest of RM27; RM33, RM36, RM38, RM50; comparing RM18's change times in a scan; RM46's notifications of a failing drive and of a photo that no longer opens |
| 7 | The rest of RM18; RM37, RM39, RM43, RM51; RM47's letting go of photos; RM49 for the system service |
| Hash storage | RM14, RM31, RM32 |
| After stage 5 | RM42 |
| Later | RM3 |

## Order

| Stage | Outcome | Waits for | State |
|---|---|---|---|
| 1. Protect photos and the catalog | No crash, stop, damaged file or failed step loses a photo, a rating or the catalog, and no cut changes an original | — | Not started |
| 2. Foundations | One process owns the catalog, one thread writes it, and a user's edit does not queue behind background work | 1 | Not started |
| 3. Paged grid, catalog side | The catalog gives any page of any folder in any sort and filter | 2, and the tables decided that the [gates](#gates) name: hashes, main colours, the files' details and stacks. Reading pages in name order needs none of them and can start before stage 2 | Not started |
| 4. The new grid in the window | Any folder opens at once, the window's memory does not grow with the library, and an original and its edited version show as one | 3 | Not started |
| 5. Server split, local only | The server owns the catalog and the jobs, and the desktop is its client | 2, 4 | Not started |
| 6. Import | A stopped import goes on where it was, and a failure is tried again when its cause is gone | 2. Its shared decode waits until the hash storage is built and its tests on made-up data pass; its speed step waits for 3 | Not started |
| 7. Change tracking | Changes on disk are noticed without a full walk, and appear as they are found | 5, 6 | Not started |
| [Hash storage](#hash-storage), built beside the stages | The hashes of the whole library fit in the catalog without slowing the grid, and E: is read only once for them | Its tables are made in stage 3. Its run over E: is the end of stage 6 | Not started |
| 8. Features | See [Later](#later) | Each states its own | Not started |

- Items 1, 2, 4 and 6 of stage 6 (the walk, the failures, roots over several volumes, the library panel) can move up to any point after stage 2, best to right after stage 3. More folders at once than today's 4 then wait for item 5, or photos would open more slowly for whole
  stages. What is built before stage 5 has its tests of stop and resume made again on the server.
- The new grid comes before the split. Otherwise the whole list, 7.8 GB (calculated), would have to be sent to the desktop, by code that the new grid then deletes.
- Stacks come before whatever makes one (RM56). Today's cut, which overwrites originals, is removed at the start of stage 1. Stage 3 makes the tables, counts and name search ready for stacks, and stage 4 builds first stacks and then cuts. Nothing is lost
  meanwhile: borders were never looked for on E:, and are not before the end of stage 6. Stage 5 then moves the finished job to the server.
- While a stage is being built the user runs the last finished build. It is kept in a folder of its own with its commit number, so that an urgent fix can be made on that version. No newer build opens the user's catalog before its part is finished (RM10a).
- Code health runs beside all stages: see [Alongside](#alongside).
- A migration gets its number when it is built. Plans don't number migrations ahead of time.

**The user's catalog is converted twice,** after stage 2 and after stage 3, each time into a new file with the old one kept. Every other change to it only adds small tables, in
place, with a tested step in the app to go back:

1. Before any other change to a catalog: the one opener, the refusal to convert the user's catalog (RM10a), the generator of large made-up catalogs, and the user file (RM54) with its backup and restore. From then on no change to the
   catalog can cost a rating.
2. Stage 1 adds small tables only, part by part. Each part is reviewed, tried on a test catalog and backed up before it reaches the user's catalog.
3. Stage 2 ends with the first conversion.
4. Stage 3 ends with the second and largest one, after the owner has tried a first version of the new grid on a converted copy. It also makes the tables for hashes, colours and the files' details, empty.
5. Stages 4 to 7 and the hash storage add small tables only. A column or an index that turns out to be missing is added in place, which takes minutes. Another new file is made only if there is no other way.

### Gates

| Before this | This is done |
|---|---|
| E: gets its next full read | The hash storage, the shared read and the list of what is taken from a file (RM33) are settled and built, and pictures that look different never get the same pixel hash (RM32). Until then duplicates, borders, placeholders and every other pass that goes over photos already imported stay off for the user's catalog. Scans go on, and so do the import of new and changed photos, a Retry, writes into photos, and thumbnails made for viewing. That unreadable preferences and `pg-driver` turn nothing on is among the first changes of stage 1 |
| A part of stage 1 begins | Its design, with tables, formats, folders and messages, is written in the one plan for stage 1. That holds above all for what no plan has yet: the user file and its backups, the decoding helper, Locate and the inbox |
| Stage 2's scan tables are made | The scan design is written, and the test of RM27's finished folders has passed |
| Stage 2's step 5, since the steps after it already store numbers that the messages carry | The types the messages carry exist, and a short contract is written: names, change numbers, edit IDs, error codes, order, withdrawal, and how numbers larger than a browser reads exactly (2^53) and names that are no valid text are written |
| Stage 3 begins | The paged grid's probe has run again with tables larger than memory, with every sort, the filing, and ratings meanwhile. It runs in a container with little memory, so a few million made-up photos are enough. So far they fitted into memory. The tables for hashes, main colours and the files' details (RM33) are decided, with how many colours are kept and in which form, the greatest length of each text, the version of each group, the sound codec of videos and the mark that a photo was decoded (stage 6, item 3), and where a photo's change time is kept (RM18). What stage 6 stores for each photo has its place then, since no large table changes after it. For the same reason the table of cases for stacks (RM56) is written and reviewed, and what the tables need for them is decided: several names, folders reached through a link, moves, missing files, copies, "Locate" and entries that become one, restore, going back, search, duplicates |
| Stage 5 begins | Its whole design is written. The test of RM42 is made before that design is finished. Phases 1, 2, 4 and 7 of `SENTRY_PLAN` (Alongside) are built |
| Stage 6's walk is changed | The target for its speed is written and accepted (stage 6, before item 1) |
| The shared read is built | The owner has confirmed its design, and with it the changes to two earlier decisions (stage 6, item 3) |
| Stage 7 begins | One design for the journal pass has replaced the three texts |
| A stage is finished | Every line of its "Done when" holds, its review by RM40 is made, and what it found that endangers photos, ratings, the catalog, access or private data is fixed |
| The user's catalog is converted | The conversion is reviewed (RM40), and the user's data is backed up (RM20). Before the second one the owner has also tried stage 3's copy and agreed |
| Something is first used that RM40 lists under "Before first use" | It is reviewed |
| A plan is deleted | See [Cleaning up the plans](#cleaning-up-the-plans) |

## Rules

### The project

- **RM1.** Work that is not a feature comes first. Near-duplicates and the web client come after it. The one exception is stacks with edited versions (RM56), since they bring back the cut that stage 1 takes out because it destroys originals.
- **RM2.** The server is a process of its own, and the desktop is its client. The server is not hosted inside the desktop app.
- **RM4.** A finished plan is deleted once what is open or still in force has moved to the places named under [Cleaning up the plans](#cleaning-up-the-plans). Git keeps the text.
- **RM10b.** Until the first release, flags, settings and preference files of an older form are not read, and take their default. A backup's settings are the exception: they are always read (RM20).
- **RM41.** The app may be given to others later, and that work waits for the owner's decision on a release. Until then no choice may block one. The app's
  licence is GPL-3.0-or-later, so parts under the GPL may be used. The licence file is added when the owner says so. Before a first release the licences of all
  bundled parts are checked, and FFmpeg is pinned to a build that may be distributed.
- **RM45.** The app has no memory caps: it refuses nothing because it already uses much memory. What it keeps must not grow with the library. The decoder's limit for a single picture (RM32) is no such cap. It stays, as a guard against files that
  declare a size they don't have.

#### RM40. Security reviews

| When | What is reviewed |
|---|---|
| Stage 1, before each part is rewritten | The old code that changes photos |
| Stage 1, before a part reaches the user's catalog | That part |
| The end of every stage | What changed in the reviewed code |
| Before every conversion of the user's catalog | The conversion |
| Before first use | The helper processes (stage 1), the server on the real library (stage 5), the system service on a real drive (stage 7), network access (later: login, encryption and rights), error reports and crash dumps from any process, and every new feature that sends something out |

- **Few doors.** Only named modules may write or delete files, change the catalog or use the network. Stage 1 builds the lint: `just lint` refuses those calls elsewhere. It is Clippy's `disallowed-methods`, which knows a function by its full path; the list stands in `clippy.toml`,
  Windows' own calls included, and a door allows them where it makes them. C++ and QML, which Clippy doesn't see, get a small check with a list of its own. The window's QML also gets a network object that refuses every request, so that
  nothing it shows can be loaded from the network. The one helper for photo writes (stage 1) and the one writer (stage 2) are such doors. A text search is no substitute, since it misses code that
  writes through helper functions.
- **Read in full once:** those modules, the code that decides what they write or delete, the code that reads data from outside, and the code that sends data out.
- **After that, the changes:** each changed line with its whole function and direct callers. Purely mechanical changes are skipped.
- One data file records which version of each file was read. It is made at the start of stage 1.
- In the forks of the build, the owner's own changes are reviewed. SQLite runs outside the helper processes, so its fork is reviewed with the catalog.
- The reviewer is never the one who wrote the code; an AI reviews in a new session. Each finding is checked against the code.
- What endangers photos, ratings, the catalog, access or private data is fixed before the stage ends. The rest becomes rows of `OPEN_ITEMS`. The repository is
  public and stays so, and a new weakness that others could exploit is kept outside it until it is fixed.
- The fuzz targets run once a week in the Linux container on the owner's computer, for hours, and not in CI, where anyone could read what they found. Their findings and their inputs are kept in a folder outside the repository. The inputs are always
  generated, never the user's photos. This is also the fuzz run of `VALUE_PROVENANCE_PLAN` phase 8. From stage 1 on there are targets that decode whole pictures of every format, and videos; none of today's 8 does.

### The catalog

- **RM15.** SQLite is the database engine.
- **RM35.** Counts are kept in one way: by the database's triggers, which run during a first import too. For stage 3's sort tables the filing adds the counts, and a trigger works only when a filed photo changes or
  is removed. If these counts make imports noticeably slower, all of them are looked at together. SQLite's own check doesn't notice a wrong count or a photo that a sort table lacks, so the health panel can compare both with their source, and fill them anew.

#### RM54. The user file

Everything that only the user can give is in a small SQLite file of its own beside the catalog. The catalog can be made again from the drives. It holds a copy of the user file for sorting and filtering, and nothing that happens to
the catalog costs a rating.

**What it holds**

- Ratings, verdicts, fix marks, border marks and turns; stacks, with the edits made in each (RM56); ratings, turns and cuts that still wait to be written, and RM53's records.
- What an edit replaced, for undo (RM57).
- For each photo with any of these: its drive, file number (in RM8's form from the start), folder and name, creation time, size, date, change time and, where known, the hash of its bytes, and the rating its file last held. Folders stand in a table of their own, so a
  renamed folder is one change.
- For the same photos, the capture time and the preview (about 25 bytes), which tell whether a file still shows the same picture (RM19). They are stored with the edit, while the photo is on the screen. Ratings from before the user file get
  them from the thumbnail cache, at the photo's next view, or from the shared read.
- Saved views, library folders, the answers about drives (RM44, RM12), the disks the user paused, the pictures marked "unavailable" in the image search, what the user marked or dismissed in the inbox, and the last number of each client (RM9).
- The settings of the two detections and the place of the second backup, so that damaged preferences lose neither. The other preferences keep their file, and the session is in the catalog.
- A rating that only a file gave stays in the catalog, since it can be read again. If such a file later holds none, the last one goes into the user file, since a missing rating clears nothing (RM19).

**Edits**

- Every edit is stored there in one transaction, flushed before it is answered. That flush is the only one the user waits for: 0.5 ms on D:, also beside a catalog that is being written heavily (measured).
- An edit names the client and its number, the photo (ID, place and file reference), the new value and the one it replaces. A turn, a cut or a border mark also names the picture's version, since only these depend on the picture (RM19); a write of the app's own makes no new version. The edit is
  compared with what the user file holds, stored and answered under one lock, so none is lost or made twice. An edit is refused only if the library no longer has the photo, its folder is being removed (RM21), a restore runs (RM20), another client changed the value meanwhile (RM9), or, for a turn, a cut or a border mark, the picture is another. An edit of a missing photo is taken and waits (RM12). A refused edit is told, and its outcome is stored with its number.
- If storing fails, the app opens the file anew and looks whether the edit is there before it answers. One that could not be saved, as on a full drive, is told at once, and the photo shows its old value again.
- The photo shows the edit at once, in every list it stands in. Which photos a filter takes, the order and the counts follow when the catalog has copied it. Adding or removing a folder waits, and says so.

**The catalog's copy**

- The user file counts its changes. The catalog copies what is newer than the number it knows, and stores the new number in the same transaction. A removed value stays as an empty one until it was copied and backed up. Copying twice
  changes nothing, and the whole copy can be made again in about a second for a million photos (measured).
- **An older state** of the user file can take its place: a backup, or a file brought back by hand. Its count is then lower, and new edits would get numbers that the catalog believes it has. So the first change of each start stores a random mark with the
  count it began at, in the same transaction. A start without a change stores none, so the file stays equal to its last backup. The catalog keeps the last mark it copied. When it is opened, another state is in place if that mark is missing, if the count is
  lower than the one the catalog knows, or if the mark after it began below that count. Then the whole copy is made anew.
- The same is done if the catalog is the older one: it knows less than the count up to which removed values have been deleted. The user file keeps that count.
- It copies every record whole, also one whose photo it doesn't have, so that each of the two files can be made again from the other. A record whose copying crashed the app twice is left out and told.
- A reader of the user's data adds what the catalog has not copied yet, so an edit is seen from the first list on, also after a crash or while the catalog's drive is full.
- It remembers which photo a record belongs to, and never trusts its own IDs alone. The photo of a record is the file with its drive and number, else the one it was linked to, else the one at its place with its creation time
  or the same picture (RM19). A record that has found its photo by one of these takes over the others.
- Before a new record is made, an existing one is looked for in the same way.
- Before a scan, a pass, Locate or a restore judges a photo, the catalog has copied what is new.
- What a scan finds out about a photo with a record (moved, saved over, another rating in the file) is first a note in the catalog, stored with the find. It goes to the user file at once, and is then deleted. A note names what it
  replaces, so passing it twice, or after a newer edit, changes nothing. If the catalog is lost in that moment, a photo that is then both moved and replaced again has to be located by the user (RM28). That is accepted.
- After each scan the records without a photo are looked up in the catalog, not every file in the records. Until one is found it is a missing photo (RM46), but for an edited version that the app can make again (RM56).

**Changes by rule.** What the app finds out about a file, in a scan or at any other look, changes the user's data only by RM17 and RM19. A Locate changes it by RM28. The old value is set aside with its cause and time, for a year, and the user can put it back.

**One at a time.** The removal of a library folder, "Forget these photos…", a Locate, a restore, a step back and a conversion never run together. Another one is refused with the reason, but for a restore: it first ends a removal or a Locate that is under way, and that is not
continued. Scans and passes stop at their next step and go on afterwards; a scan of a removed folder ends. Compacting waits for all of them.

**Safety**

- The file is checked whole at each start and before each backup (0.2 s for 146,000 photos, 1.6 s for a million). A damaged one is made anew from the catalog's copy, and from the last backup for what the copy lacks. The user is told.
- If it is missing beside a catalog, the catalog counts as a copy: nothing is written into photos and no detection runs until the user has confirmed it. Then it is made from the catalog's copy.
- If an older state of it is in place, the user is told, and the same holds until the user has confirmed it, since its waiting writes may have been made long ago. After that they are dropped as in a restore (RM20), and the app asks:
  "N ratings and turns are not in their files. Write them?" The question says that the photo files are changed by it, and about how long it takes. An older catalog holds nothing back.
- The same holds if the user file and the catalog are both older, or come from elsewhere, which neither can tell: a folder put back from a copy, or another catalog that the user chose. The app keeps the last mark of each user file it closed with its
  preferences, and asks if this one isn't among them and writes wait in it.
- It holds a mark while it is in use, which a clean close removes. If the mark stands and the file's own log is missing, as when somebody copied the file alone from a running app, the app says that the last edits can be missing.
- It has its own version and is migrated by itself, with a backup first. It is never part of a conversion of the catalog.
- Background work holds it only for short, bounded transactions.

#### RM6. The writer

**Who writes**

- One thread is the only code that begins a write transaction on the catalog. It is in the process that owns the catalog: the desktop until stage 5, then the
  server. The code that opens connections keeps this rule, not every caller.
- Every other connection is opened read-only (`SQLITE_OPEN_READONLY`; `query_only` would also refuse temporary tables), and so can't copy the write-ahead log either (tested). The preparation and a rebuild write before
  the writer starts.
- The user file (RM54), the thumbnail cache, the search file and the file of a filtered list's matches are files of their own, each with its own writer. In each of them too only one connection writes and copies the log. In the
  user file it copies only when no edit waits. The preferences file keeps its own worker. The session is in the catalog, so the writer stores it.

**Order and bounds**

- Work goes in four classes: what is new in the user file; the user's other commands, such as the session, or a library folder added or removed; the filing of edited photos, and what the writes into photos and the inbox store; then jobs. After a bounded number of edits each class is
  served, so none starves. A write that removes or joins photos, such as a removal or the pairing, first copies what is new, so it never overtakes an edit.
- What a write depends on is read again inside its transaction, and decided there.
- No transaction opens a file, waits for a drive, or does work that could be done before it. Each states its bound, in rows and in time. A background write lasts up to 250 ms and ends early, between two groups of rows, when an edit
  waits to be copied. A shorter limit slows imports the whole time: 50 ms cost over a third of their speed in a test on made-up data.
- Some statements can't be split: `CREATE INDEX`, `REINDEX`, dropping a large index or table, and adding a check to a large table. After one of them the log is as large as what it wrote, and copying it takes longer.
  Everything else is done in pages.
- These grow with a folder or the library and must be split: beginning, finishing and discarding a removal; a folder that moved with everything below it; finishing a scanned
  folder whose files are gone or replaced.
- New derived data is a table filled in batches, not an index built in one statement.

**The write-ahead log**

- The writer itself copies the log into the catalog, on its own connection. From 2010 to March 2026 SQLite had a rare bug that could damage a database, and it needed two connections that write or copy at the same moment. With one, that
  kind of fault can't occur. A second thread for the copying would make a first scan some minutes shorter, and an import from a hard disk no shorter: there the writer was busy about 3% of the time.
- After each transaction the waiting edits come first. Then the writer copies once 16 MiB have gathered since the last copy. The log starts over only when all of it is copied and no older read uses it. So above 64 MiB the
  writer also waits up to 50 ms for older reads. After 10 s with nothing to do it copies the rest.
- At 512 MiB, and again after each further 512 MiB, everything waits up to 5 s for the reads, in short tries, so that the log can start over. An edit is safe in the user file by then, and shows later in filters and counts. Closing the
  app ends the wait. If a read still blocks the log, the app records which one, and the writing goes on; RM20's free space is then the limit.
- In tests on made-up data, with writing at full speed, the log stayed below 100 MiB with short reads and at 520 MiB with overlapping reads of 2 s. The limits are chosen, not worked out.

**Reads**

- No read is open for more than 2 s. A longer one is split beforehand into ranges of a key, not of rows, since some find no row for minutes. Each has a name, and one that takes longer is recorded and fails the tests. It is not broken off,
  since a drive can be slow.
- While a read is open, the code does not wait for a write, a photo file, another thread or the window. In December 2026 the log was held back four times, for 7 to 31 minutes, probably by a read that was left open.
- Exceptions: the full check (RM48) and compacting, during which all background writes pause, and until stage 4 the old photo list.

**Compacting**

- `VACUUM INTO` writes the compacted catalog into a new file beside the old one, without the log. In a test it wrote a third of what `VACUUM` writes, in less than half the time. For the user's catalog it takes about 5 minutes (calculated).
- Reads go on meanwhile. Edits are stored in the user file and copied after the swap. For the swap every connection to the catalog closes for a moment, and RM10a's code swaps the files, so that a crash at any step leaves one whole catalog. All
  IDs stay, the catalog's too. The old file is deleted once the new one is checked and open.
- If the app closes before the swap, the unfinished file is deleted and nothing is lost.

**Answers and the end**

- A reply says what was committed and at which revision (RM9), so a read can tell whether it includes it. For an edit that the catalog has not copied yet it says "waits". A caller that then changes a file
  or deletes something is answered only once the write is on disk.
- A write still waiting can be withdrawn; one that has begun is finished. A panic rolls back, answers its caller and leaves the writer running.
- The writer stops last. No accepted edit is dropped at the close. What is left of the log is copied until the close's deadline at most, and the next start does the rest. SQLite would also copy it when the last connection closes, and
  knows no deadline, so that is switched off once the deadline has passed (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE`).

#### RM7. The owner's lock

- One process owns a catalog. It holds an exclusive lock from before the preparation until its last connection and every file beside the catalog are closed. If a thread hangs, the lock goes with the process. Its connections share that one hold.
- On Windows the lock is on a byte far past the end of a small file beside the catalog. So others can still read the file, and it can't be deleted while it is held. On Linux a held file can be deleted, and then a second process could take the lock too
  (tested). There the lock is on the catalog's folder (`flock`), which is opened so that no started program inherits it, since a helper that outlives the app would keep it.
- A catalog on a network drive is not opened, since SQLite's write-ahead log does not work there, and neither is one where the lock can't be taken at all. The app says why.
- The lock file is new. Neither `.live`, which every connection holds shared, nor `window.lock`, which lets the app go on when it can't be taken, can serve. To keep out builds from before the lock, the owner also holds `.live` and
  `.lock` for itself alone: such a build changes the catalog once it has `.lock`, before it asks for `.live`. The app's own connections stop taking them, and the thumbnail cache's own two are removed, since only the owner opens it.
- If the lock can't be taken, it is tried again for a few seconds, since the lock of a crashed holder is freed late, and for as long as a holder that is closing still runs. If that fails, the catalog is not opened, and the message gives the reason.
- The holder writes its process number and start time into the lock file, on Linux too, and is named from it. That counts only if such a process is running, since an old note stays after a crash. A holder that is frozen or hangs in a read keeps the lock:
  the message says so, and how to end it. When another Windows user has the catalog open, in a folder shared on purpose, it says that. The system frees the lock when its holder ends.
- The folders the app makes for its data, backups and tokens are open to the user only. For an existing folder, one of an earlier build too, the app says when others can read it or write to it, and offers
  to close it. The token by which a window and the server know each other lies in the user's profile, and token, logs, crash dumps and backups are closed to others whatever their folder allows.
- The repo's own scripts that open a catalog take the lock too, or work on a copy. Other programs, such as a database viewer, can't be kept out: when one blocks the
  catalog, the app waits briefly and says so, and no accepted edit is lost.
- `pg-driver` takes it for every command that opens a catalog, `status` included, and so does a screenshot run. Commands that only read logs don't. From stage 5
  `pg-driver` asks the server, or needs it stopped.
- A second launch brings the open window forward, or waits for one that is closing. It hands over its options, or says which ones it ignored. If the open window is of another build, the new one says so and offers to close it; from stage 5 on RM49 says what happens then.
- The lock holds within one operating system. That Windows and WSL don't see each other's locks is assumed, and tried when it is built. If it is so, the app in WSL refuses a catalog on a drive of Windows' and says why.
- If the catalog's drive goes away while the app runs, all work on the catalog stops, and the app says so. Once the drive is back, the app takes the lock again and opens everything anew before it writes.
- The owner's lock makes these needless, and they are removed in stage 2: the wait of up to 10 minutes for another instance's keys, the rechecks every 30 s that wait for another instance's lease, and the
  watcher for another process in `GUI_THREAD_PLAN`. The rechecks of a removal kept for an unfinished write, and after an error, stay. `two_instances.rs`, which wants two runs to succeed, is
  rewritten.

#### RM10. Migrations

Every catalog change is a migration, and the baseline is frozen.

**RM10a.**

- After a migration the layout is that of a new catalog: no column left unused, and nothing left to fill that the catalog itself can give, except the sort tables and the search file, whose
  filling shows its progress. Every table is `STRICT` and has its checks, `links`, `files` and `analysis` too.
- A small change is made in place, in one transaction with its version. Adding a plain column is quick at any size with the pinned SQLite 3.55, which a test holds when the fork is updated: older versions read a whole `STRICT` table for it. Adding one with a check, dropping an index,
  dropping a column and filling a column all grow with the table. On a large table they take minutes, and get the window of a long migration.
- A change that rewrites a large table builds a new file beside the old one, in steps, so that it can go on after a stop or a crash. The old file's WAL is merged and WAL mode left first; then the file
  keeps its name and content until the swap. The manifest and the new file have names of their own, which an older build does not take for its own. If an older build changed the old file while the conversion was stopped, which is checked before it goes on, it begins anew with a
  new backup.
- It uses the rebuild's code, changed so that:
  - a row that breaks a constraint is repaired first, from the photo or a backup. The rest is listed, the first 100 on screen and all in a file, and the app asks once, at the end before the swap, so that nobody has to wait beside a run of hours. After a yes
    these rows are set apart in a file; after a no the old file stays in use. Nothing is left out without asking;
  - a damaged page met on the way ends it. The old file stays in use, the repair is offered (RM48), and the conversion is run after it;
  - every fact is carried, `folders.directory_id`, the row counters and the clients' numbers too, and only what the catalog can give is made again. A test compares the old and the new, table by
    table. Stage 3 leaves out one thing: hashes and pairs, which RM31 and RM32 make anew. The user's catalog has none. The borders found so far are carried;
  - the old file is renamed only at the swap.
- File, link and folder IDs stay, and so does the catalog's ID (RM8), so the user file, the search file and the clients still fit. After the swap the old file gets a new catalog ID, so that nothing
  made for the new one is applied to it.
- The user file is backed up first (RM20) and is no part of the conversion (RM54), and the room is checked before anything is written. The old file is kept until the user deletes it. After 30 days (chosen) the app offers that.
- Going back is a step in the newer app: it lists what the older app won't show, and puts the user file into the form that app reads. What that form can't hold, such as stacks, is put aside in a file and comes back with a newer app. For an app from before the user file it writes the present values into the kept catalog, with
  what each file is now known to hold, and empties that catalog's queue of waiting writes, since the older app would else make them again and take the ratings in the files for new ones. Then it puts the kept file in its place and names the version of the app that fits. From stage 5 on that
  version's program folder is kept as long as the file. A user who just starts the older app gets no such list.
- An app never writes into a user file of a newer version. If the newer app does not start, so that its step back can't be used, the older one says that the file is newer, puts it aside under a name of its own, and offers the backup made before the
  migration. What was rated since is missing until a later version brings it back from the file put aside.
- Before a long migration a window says what is done, the time and the room it needs, with "Start" and "Quit". For the user's library the largest is estimated at 1 to 2 hours, in which the app
  can't be used; the preparing screen shows it. The server never starts one at sign-in.
- Large changes are combined into one run, also over several versions. The refusal to convert is the first piece built: the `pg-driver` command that makes a test copy marks it, by a small file beside it that names the catalog's ID and that only this command and the test helpers write. A build refuses to
  convert an unmarked catalog until the stage, the hash storage, or the part of stage 1, 6 or 7 that the migration belongs to is finished. A point of a stage that needs the user's catalog is done after the conversion. A catalog whose layout is not that of its version is not made anew unasked either, and a rebuild that was
  stopped goes on only if the user had started it.
- The time is measured on a made-up catalog of the user's size first.
- A new version of the analysis that would read all photos again offers it, with its reason and its likely time. The old results are used until the new ones are made, and also if the user says
  no.

#### RM20. Backups and free space

**What a backup is.** A checked copy of the user file (RM54), made with SQLite's own means. It keeps that file's version, so a later build can read it, and it holds nothing of the catalog. On made-up data it took 25 MB and 0.3 s for
146,000 photos, and 171 MB and 2.4 s for a million.

**When.**

| When a backup is made | What becomes of it |
|---|---|
| Each hour in which something changed, and at each close. One that was missed is made at the next start | It replaces the hourly one before it, and the first of a day also counts as that day's |
| Before a migration, a restore, the removal of a library folder, the forgetting of missing photos, a Locate of more than one photo, and the first MFT read that changes the catalog (RM51). None of these begins without a backup on the catalog's drive; the second disk may be away | It is kept until the user deletes it |
| When the user asks | It is kept until the user deletes it |

- A user file that can't be read is never backed up over a good one, and is copied aside as a file before a restore.
- A backup that equals the last one is dropped, and counts as a good one. If it was made for one of the actions in the table, the last one takes its place: it is kept for that action and no longer counts as a daily one.

**How many.** 7 daily, 4 weekly and 12 monthly. Older ones are deleted by the app, and the rule is shown in the settings. Those made by hand, or before one of the actions in the table, don't
count: they are listed apart and kept until the user deletes them. Each backup is read back once written, and one that fails does not count.
A last one dated in the future, after a wrong clock, doesn't keep the next from being made, and the deleting goes by their order as well as by the clock.
Each user file has an ID, which it keeps when it is made anew from the catalog's copy or restored. Backups are counted and deleted for each ID, so an empty start never pushes out the backups of the library before it: those are listed apart, and only the user
deletes them. A test copy (stage 3) writes none into the user's folders.

**When data is gone.** Each backup is compared with the one before. If a rating or mark is gone that neither an action of the user's (an edit, a removal, a Locate, a restore) nor a rule took away (the user file records them all), whatever the number, the app asks, with "That is right" and
"Compare and restore", and no older backup is deleted until it is answered. How the user takes back a change to many photos is in RM57.

**Where.** On the catalog's drive and on a second disk. The app proposes a folder on the other physical disk with the most room, and uses it once the user has agreed or chosen another. Another partition of the catalog's own disk
is no second disk, since both fail together, and the app says so when one is chosen. With only one disk, it says that where the folder is chosen. The second disk is known by its volume's serial too. If it is away, it is brought up to date when it is back.
A cloud or network folder can be a further copy; the user is told that it shows the names of folders and files, the ratings and marks, and the saved views to that service. For a disk whose file system knows no access rights, the app says that anybody who uses it can read them. A backup that keeps failing gives one lasting message: no good backup
since a date, and why. A second place that is behind is a line in the settings, and the same message after 30 days.

**Restore.**

- The user chooses what comes back: everything as it was then, one folder, or only what is gone now. Before anything changes, the app shows how many values are changed and cleared, how many were given after the backup and would go, and how many turns and cuts that wait would be dropped. "Compare and restore" offers what is gone.
- An app without a library offers "Restore from a backup…" beside "Add folder", and looks for backups on the connected drives, since on a new computer no setting names their place.
- The backup is checked whole before anything changes. If it is damaged, the next older good one is named.
- The state before the restore is backed up, so it can be undone. A write under way is finished, or keeps its record if its drive is away (RM53), and those that wait are dropped: that backup has the ratings and turns, and a cut has to be asked for again. No
  edits are taken meanwhile, and the steps are stored, so a stopped restore goes on. The backup it reads from is not deleted meanwhile, and a restore that can't go on can be given up, which brings back the state before it.
- The backup's value is put in place in the user file. What a photo's file was last known to hold stays as it is now; for a photo that the user file doesn't have, the backup's is used.
- A turn is restored only if the picture is unchanged since the backup, since the turn may have been written into it. The others are listed.
- Data of a photo that was located (RM28) since the backup goes to the photo at its new place.
- A photo that the catalog doesn't have yet gets its data when a scan finds it, as RM54 says. Until then it is a missing photo that the user can locate (RM28). Library folders brought back into a catalog without their photos are scanned as added ones, and what still waits is a line in the result.
- No old write is made by itself. About ratings that are not in their files, and turns that waited and whose picture is unchanged, the app asks as after an older user file (RM54).
- It shows which settings and folders change. The detections come on only if the user confirms them there.
- The catalog's ID stays as long as no ID in the catalog can come to mean another thing.

**Free space.** The app keeps 20 GB free on every drive it writes to, or 5% on one smaller than 400 GB. A job starts only if its own need fits above that, and looks again while it runs. Below it, the background jobs that write to that drive
pause, with one lasting message that names the drive, what is free and what is kept free, and go on by themselves when there is room. The user's edits go on. A backup may use the space that is kept
free, and writing what the user asked for into a photo needs only its own room on that drive. Every drive a job writes to counts, the catalog's also for SQLite's temporary files. A drive is called "full" in this file only when a write fails for lack of room.

**The room on D:.** 370 GB are free (2026-12-23). Each step says how much is missing before it begins.

| Step, with both old catalogs kept | GB (calculated) |
|---|---|
| Stage 2's conversion | 48 |
| Stage 3's conversion | 65 to 77 |
| Stage 3's test on the copy, freed afterwards | 113 to 125 |
| The search file | 6 to 8 |
| Hashes, change times, placeholders, borders and details | 39 to 49 |
| The thumbnail cache at its limit | 54 |
| The backups | Under 1 |
| Free afterwards, above the 20 GB floor | 113 to 138 |
| Needed for a while and freed again: the made-up catalog of the user's size with its trial conversion, before stage 2's | 96 to 125 |
| The same: SQLite's sorting while indexes are made, and the server's for the MFT read of E: | 10, and 10 to 20 |

Compacting needs room for the catalog a second time (RM6), and starts only if that fits above the floor.

#### RM48. Damage in the catalog

- Every page of the catalog has a checksum, which is checked each time the page is read from the file. SQLite's own add-on does it (`cksumvfs`, 8 bytes in each page of 4 KB, about 93 MB). It is not part of
  standard SQLite, and has to work together with the app's own file layer: it stands above the app's reading ahead, or each large read would report a fault that isn't there. The 8 bytes are set aside before the first page is written. It comes with the first conversion of the user's catalog (stage 2), which writes the file anew anyway, and every later new file has it too.
- What still stands only in the write-ahead log is not covered: a page gets its checksum when it is written into the catalog. A program that writes into the catalog without the add-on, or only opens and closes it after a crash, leaves pages that count as
  damaged. So if SQLite's own full check finds nothing wrong, the app offers to write the checksums anew. The app's own look at a file's version opens it so that closing copies nothing, and what scripts in `tools/` write into a catalog moves to `pg-driver`.
- SQLite reports a wrong checksum as a read error (`SQLITE_IOERR_DATA`), and the app treats it as damage. SQLite then gives nothing of that page, so the repair (stage 1) reads with the check turned off: one wrong bit
  must not cost everything else on its page. What it takes from such a page is listed.
- No check of the whole catalog starts by itself, neither at a start nor on a schedule. The user starts one in the health panel. It is one long read, so all background writes pause during it (RM6), and edits go on. The app offers one after a power cut or a crash of Windows, and when a page is found
  damaged. It shows how far it is and can be stopped. How long it takes for the user's catalog is measured on stage 3's copy.
- A power cut or a crash of Windows is known by a mark that the app sets at its start, with the time Windows was started, and removes at a clean close. If the mark stands and Windows was started since, it was one of the two.
- A checksum finds damage and does not repair it. Everything in the catalog can be made again, from the photos and from the user file (RM54). It does not find what was already wrong when it was written, nor a write that the
  drive left out, so the full check stays SQLite's own.
- The user file gets the same checksums in stage 2. It is written anew with them and gets a new version, so that no older app writes into it without them (RM10a). It is checked whole at each start and before each backup, before stage 2 by SQLite's own full check alone. A damaged one is made anew as RM54 says, the user is told, and no older backup is deleted until one succeeds again.
- The add-on is tested first with the write-ahead log, a checkpoint, compacting, a kill at each step and the app's file layer. If it fails, the rest of this rule holds without checksums.

### Clients, lists and search

- **RM3.** The web client reads the paged grid's pages and keeps no copy of a list. So it has no exact scrollbar and lays out no whole list.
- **RM34.** Thumbnails are JPEG, at the row height asked for, times the screen's scale. There is no set of fixed heights, for the desktop or for a web client.

#### RM8. Names

- A **list position** says where a page starts, and holds when its photo is gone: the sort's value or none, the folder's key, the name's key, the exact name, the volume's serial,
  the file reference, and last the link's ID, which only parts what is otherwise equal. A sort by date also says which kind of date.
- A **link ID** names an entry: selection, details, path, Reveal, delete, rename, move.
- A **file ID** names the picture: thumbnails, ratings, verdicts, marks, turns, crops, cuts.
- The **file reference** is stored with the place in the drive's table in front and the count of its reuse behind (NTFS gives them the other way round; on ext4 the inode is in front and its generation behind, from `name_to_handle_at`). So the index that identifies files is itself in the
  order of that table, and going through all photos of a drive needs no other.
- IDs hold only within one catalog. A catalog that is made again, or in which an ID could come to mean another thing, gets a new catalog ID, and a client then drops its IDs. A migration
  and a restore of the user's data keep it. A row counter is carried into a rebuilt catalog, so no ID is given out again; only one near the greatest value, or one that can't be read, is lowered,
  with a new catalog ID. A repair (stage 1) counts as a rebuild: it keeps the IDs of what it saves, and by this rule the catalog's too.
- A command that destroys something names the ID, the file's version (size, time, content generation) and its place. When they no longer agree it is not carried out. The app says so and
  shows the photo as it is now, so the user can ask for it anew. The same holds for a command that waited, such as a cut (RM56). A change the app made itself, such as writing a rating into the file, does not count as a difference.
- Other things: a folder by its path without the drive; a library folder by ID and path; a volume by its serial; a saved view by its name; a job by its ID; an entry of the inbox by the random number of its cause (RM46);
  a version of a picture by its image key.
- The session's last photo is kept by its link ID, its file ID and its list position, and looked for in that order. The file ID finds a photo that was moved while the window was closed, which has a new link ID. It is looked for only in the list that was open.

#### RM9. Following changes

- The server has one counter that rises after each change that a window can see: the revision. That is each commit, and each change of what isn't stored, such as a drive that comes or a job that goes on. The number of a kind of thing is the revision
  of its last change: lists, tree, filter counts, library folders, preferences, saved views, the inbox, missing photos, jobs, drives, similar-image search. With them go a value that is new at each server start, and the catalog's ID.
- A client that connects, sees another start, or sees a number it doesn't have, reads that thing again. It takes the number before it reads.
- For a list it reads its loaded pages together, in one state of the catalog, at most once a second and not while the view moves. Pages read during a long scroll come from different moments. So each page carries its revision, and a photo that stands in two of them is
  shown where the newer one has it.
- A running count of a filter is finished before the next begins, and the next waits at least as long as the last took.
- A photo whose rating, verdict, marks or turn the user changed stays where it is until the list is opened again, also when it no longer passes the filter. The client it was edited in holds it
  there, and other clients follow the filter.
- A rejected photo stays too, dimmed. "Hide rejected" takes it out, and so does opening the list again, which F5 does. A photo that is deleted or moved away is not held. If it is open in the viewer, its picture stays with a line that says so, and the viewer goes on only when the user does.
- Beside the list's count stands how many of its photos no longer match, with "Refresh". F5 does the same, and its hint says that it does not look for new files.
- A passing notice is an event, and may be lost.
- A client takes a new ID at each start, numbers its edits from 1 and sends them in order. The last number of each client is stored with its edit in one transaction of the user file, with
  refusals and answers not yet confirmed, so a repeat is neither carried out twice nor answered wrongly. A client is forgotten when it says goodbye with every answer received, else 30 days after it was last seen. The server
  refuses the numbers of a client it doesn't know: that one takes a new ID, shows its unanswered edits to its user, and sends none of them by itself.
- A rating, a verdict or a mark also names the value it replaces. When another client changed it meanwhile, the second edit is not stored: its user is asked, with both values, and until then the
  stored one holds. The question waits in the inbox if the photo is no longer on the screen, and a later edit of the same value answers it. A value that only the import changed is replaced without a question. A client's own edits, one after the other, are no conflict. A turn is added to those before it, and names no
  value.
- **Long lists.** A list or a question that can hold thousands of entries comes in pages, with a number and a summary first, and with one answer for all or for a folder.
- The server ties a client's ID to its connection, so no device can use another's.
- The connection carries the numbers, for a web client a WebSocket (O27 of `WEB_CLIENT_TECH_DECISIONS`). The change numbers on `files` and `links`, which the scan reads, stay. Tombstones and delta sync
  are not built, and `files_log` and `log_horizon` are removed in stage 3.

#### RM46. Where the user is told and asked

1. Before the library is open, one window serves every reason: what is wrong and what can be done.
2. What an edit or a drive waits for is shown at the photo or at the drive. An edit that could not be stored is told in whatever is on top, the viewer included, and stays there until it was read. The viewer then doesn't move on to the next photo, or goes back to the one
   concerned.
3. One list, the inbox, holds everything else from stage 1 on. An entry is a message, an offer with a button (a scan, reading again), or a question with answers. It says what happened, what each answer does and what holds until then.

   - **Order.** Danger to photos, ratings or the catalog comes first, with or without a question. Then come the open questions, then the rest, where what lasts comes before single events.
   - **An answer** counts only for what the window was shown, and only where that has not changed since. What came meanwhile stays a question. It takes away the question, and the entry only if the cause is gone too: after "Leave it stopped"
     the drive's entry stays as a message with "Go on".
   - **"Clear all"** dismisses what the window was shown, but no question and no danger. A warning about danger is never dropped to make room either.
   - **Numbers** are counted from where the thing is stored while the list is open, at most once a second (5 ms for 100,000 failures and 51 ms for a million, measured).
   - **A removed library folder** takes the questions about its data with it. One about a file that is still on the drive, such as a leftover copy, stays.
   - **The button** shows the number of unread entries, and a mark while a question is open.
   - **Not here:** the confirmation of something the user just did, which opens at once.
   - **Missing photos** have an entry for each library folder. It leads to their list, by folder, each with "Locate…" (RM28) and "Forget these photos…" (RM21). Photos with a rating or a mark come first, and only they count in the entry's number, so that 100,000 others deleted in Explorer don't bury them. A small table
     keeps the number of missing photos for each folder that has some; to look in every folder would take 1 to 2 minutes (calculated). RM56 says which files of a stack are in it.
4. An offer also has its button at its thing. To dismiss it is enough as a no.
5. The inbox tells once for each cause. A new cause is news: it shows briefly in the status bar and counts as unread. A number that only grows is no news.

   - **Cause.** A reason and a place, whichever step found it. The place is the library folder or, for a drive's problem, the drive itself and not its letter. An error the app has no code for has the system's
     number as its reason. Numbers, names, times and wording never count.
   - **When.** What the user did is answered at once and each time, also after a dismissal. The import that follows a scan the user started says at its end how many of the new photos can't be opened. A full drive is told at once, and
     a file when its tries are over (RM12). A folder, a scan and the app's own work are told when their tries are over, or when one still fails 10 minutes after the first failure, restarts included.
   - **Harm is news each time:** a photo that an earlier build may have left half-written (RM23), and one that opened before and no longer does, which can be told once stage 6 stores that a photo was decoded. While the entry is unread, more of it only raises the number. A
     photo changed in the last 10 minutes is read again first. Photos that stop opening after an update of the app are a cause of their own, told once for each update.
   - **Gone** means that the work succeeded, that a check found nothing left, or that the work is no longer wanted: its setting is off, or its folder removed. A drive that is away or a list emptied for a new
     try is not that. A cause that is back within an hour is no news, except harm and what the user did. The hour runs by a clock that a changed date doesn't move, and counts as over after a restart.
   - **Its number.** Each time a cause comes it gets a new random number, and each news on it one too. They are stored in the same transaction as the change that brought it, and so is its end. "Read" and "dismissed" (RM54) name these numbers,
     so neither a power cut nor a late click can hide something new. After a restart or a rebuild of the catalog, what was dismissed may be told once more. This is accepted.
   - **A dismissal** holds as long as its cause does, also after a restart. It covers all lines of its entry, and a new folder later brings back only its own line. A Retry that fails again is answered at once, and the entry stays dismissed. "No backup succeeds", "the catalog is damaged" and "work can't go on without the user" can only be marked as read while they hold.
   - **The list** has one entry for each reason, with a line for each folder or drive, and says how many came since the last look. What lasts disappears by itself when its cause is gone; a single event is news once and stays until it is dismissed.
     What went right by itself is listed and is no news.
   - **"What's new"** is one entry after an update that changes something the user is used to, such as a button that is gone or a file that is now written differently. It says what is different, and is dismissed like any message.
   - **A question** is news once and can only be answered. More of the same joins the open one. One that comes up while no window is open waits here, or at the drive.
   - A failure stored without a reason is no news when it gets one, if its entry had been read or dismissed.
   - The 10 minutes and the hour are chosen, not measured.
6. From stage 5 the server uses the system's notifications, on Windows and on Linux, for these causes only. The message in the window stays the one that counts.

   | Cause | When |
   |---|---|
   | Ratings or marks are gone without an action of the user's (RM20) | At once |
   | A photo that opened before no longer does, from stage 6 on, so that the user hears of it before a backup of the photos replaces the good copy | At once, but one changed in the last 10 minutes only after the second read (point 5). Not when an update of the app is the cause |
   | The catalog is damaged (RM48) | At once |
   | The catalog can't be opened, or needs a conversion that the user has to start | Still so after 5 minutes, and not because another Windows user has it open |
   | No backup succeeds, on the catalog's drive or on a second disk | Attempts failed on 3 different days since the last good one, so a computer that was off doesn't count |
   | A drive is failing (RM12) | Its background work was stopped |
   | Work can't go on without the user: the catalog's drive is full, decoding is broken (RM26), or writing into photos has stopped | Still so after 1 hour |
   | The server keeps crashing | On its last restart, before it does anything else. It counts its crashes in a file of its own |

   - It is shown only while no window of the app is in front, once for each cause, and again for a further photo that no longer opens, once the last message about one was read (point 5). It comes again after a week if the cause still holds and no
     window has been in front since: the only repeat of a cause that merely holds.
   - A click opens the window at the cause, and the notification is taken back when the cause is gone. The click carries only the cause's number and starts nothing else, since a web page could make the same call.
   - It may name the drive, and never a photo or a folder, since others may see the screen.
   - It is turned off in the system's settings, and the app has no switch of its own.
   - The 5 minutes, 3 days and 1 hour are chosen, not measured.
7. **Wording.** A message says what happened to which photos or which drive, what the user can do, and what happens if they do nothing. It uses none of the app's inside words: not "journal", "pairing", "identity" or "decoder", but "what Windows remembers of the changes on E:".
8. **Waits.** What takes longer than a second shows what is done, how far it is and what still works meanwhile, and can be stopped, or says that it can't. That holds for the backup before a removal or a Locate, for Locate's counting, a restore and a cut too.
9. **One place.** The inbox's button is the one entry to everything that waits for the user: questions, offers, missing photos, leftover copies, files that failed. Its number of unread entries (point 3) is the only such number in the window. Settings stand in one panel. A photo's state, and what can be done with it ("Locate…",
   "Download", a waiting edit), stand in its details, which open from the grid and from the viewer.

#### RM49. The programs

The user starts only `gallery.exe`. What has other tasks or other rights is a program of its own, so that a check can prove what it does not contain.

| Program | From | Does not contain |
|---|---|---|
| `gallery.exe`, the window | Now | — |
| The decoding helper (RM26) | Stage 1 | Qt, catalog code, network code |
| `gallery-server.exe`, the server | Stage 5 | Qt |
| The system service, for what needs administrator rights | Stage 7 | Qt, catalog code, network code |

- **One installation** sets up everything that needs administrator rights, and after it the app never asks for them: a program folder that only administrators can change, the server's service, and from stage 7 the system service.
  Until a first release it is a recipe, which also brings a new build into that folder. A build started from elsewhere works without the two services: it can't follow a drive without a journal, and its scans walk.
- **One server for each catalog.** That of the usual data folder is a per-user service of Windows, and on Linux a user service of systemd. It starts at sign-in and stays, also when a window or an update started it last. For a
  user who doesn't use the app, or who turned the start at sign-in off in the settings, it ends at once. The server of another catalog, and of a build that isn't installed, is started by the window from its own folder and
  ends when its last window is closed and its work is done. If it had taken the place of the installed server, that one is started again then, unless it can't open the catalog any more, which is told. If a window for the same catalog has another cache folder or preferences file than its server was started with, it says so and does not connect.
  The catalog's lock decides between two servers started at once: the second ends without a message, and its window joins the first.
- **After a crash** Windows starts the service again: at once, after 1 minute, after 5 minutes, and then no more. The count starts anew after an hour. An end in the Task Manager counts as a crash; the user stops the server in the
  app. From the second crash on it starts with its background work paused, until the user resumes it or a new version is installed. A server that a window started is started again by the window, by the same rules. Meanwhile the window says that it has lost the server and that no accepted edit is lost, and after the last restart it offers to start it once more.
- **If Windows doesn't take the server as a per-user service,** since Microsoft doesn't describe how an app makes its own, a task at sign-in starts it instead, and the window starts it again after a crash.
- **The system service** does two things: it asks Windows for the list of a drive's files (RM51), and it makes or enlarges a journal (RM39). It runs only while it has a request, serves one at a time, and gives up every other right first. Any program of a
  user signed in at this computer can call it, so it hands out a name only if the caller may list its folder, which Windows decides, and never the contents of a file. The most that can be done with it beyond the
  caller's own rights is to make a journal, or enlarge one up to the limit.
  It takes only drives that RM44 allows, and itself refuses to make a journal smaller, to delete one, or to go beyond RM39's limit. The server asks Windows for the number of the service's process and talks to no other, so that no program
  can pose as it.
- **One command builds and starts everything.** `cargo run`, `just run` and `just dev` start a small program of the workspace, the only one with `default-run`, so a plain `cargo build` still builds everything. It builds all programs and RM52's module, copies what
  changed into a run folder, and starts the window from there. It asks the server to stop, as at any close, only if the server's files changed, so a change to the window alone leaves the server and its import running. Everything runs from the run folder, since
  Windows lets no build replace a program that runs.
- **Installing is the same step** into the program folder. The new version is copied in full beside the old one, and then the two folders swap names.
- **The fingerprint** is the safety net. It is made while building, from all source files of the server, the decoding helper and the crates of the workspace that they use, as cargo itself names them, from `Cargo.lock`, and from FFmpeg's checksum. So nobody keeps a list
  of what counts, and a change of meaning that changes no message is noticed too. It is built into the window, the server and the decoding helper, and compared when they connect. The form of that first message never changes, and neither does that of the request to end and of the question which catalogs a server can open, since two builds that don't fit still need them. A changed remark in this code also counts as a
  change. The system service has a fingerprint of its own, which the server knows.
- **If the fingerprints differ,** the window first asks whether its own server can open this catalog. If not, the running server stays, and the window says that it is an older version. If it can only after a conversion, the old server stays until the user has chosen "Start" (RM10a). If so, the old server ends as at any
  close and the new one starts, at most once for each start of a window. An import goes on afterwards. A scan starts again until stage 6 is built. A window that loses its server this way does not take it back: it says that the app was
  updated, and offers to start again. If the server in the window's own folder doesn't fit either, as when an editor built the window alone, it says that `cargo run` builds everything. A file that is missing is told too.
- **A helper gives its fingerprint** before it gets its first file or request. If a decoding helper's is wrong, only decoding stops: nothing is stored, no photo is marked as failed, edits go on, and the app asks for a
  restart. A system service with a wrong one is not used, and the app says that it must be installed again.
- **`pg-driver`** is for developers and is not installed. It decodes in the helper as the app does. Its commands that delete, such as `remove`, make the same backup and need the same yes, since both sit in the code it shares with the app.
- **Checks.** `deny.toml` and the crate layers cover each program, with indirect dependencies too. In the decoding helper and the system service the network calls of Rust's own library are refused too.

#### RM52. Error reports and crash dumps

The app always sends its errors and crash dumps to the owner's Sentry server. It does not ask, and there is no setting for it.

- **Library.** Sentry's own for Rust (`sentry`, with its `minidump` feature). Each program but the decoding helper and the system service starts a second copy of itself at its start, which writes the dump when the program crashes, and only that program's or its helper's. The wait for it has a limit, after which the crashed program ends
  without a dump, since a server that waits for ever would keep the catalog locked. The second copy looks for work 100 times a second, from sign-in on; what that costs is measured, and if it keeps the computer from resting, it is changed to wait. The parts that add details by themselves are off, and
  every report passes the app's filter of allowed fields first. The app's own way of sending takes the place of the library's (`Transport`), for the next point.
- **Nothing gets lost.** A report is stored on disk before it is sent, and deleted only when the Sentry server has accepted it, which means the answer 200 without a limit for that kind of report. If that server loses it afterwards, that is accepted. The library alone sends once and deletes the dump whether that worked or not. What could not be sent is tried again
  after a growing wait, and at the next start. Each program keeps its newest 20, for 90 days. "Delete logs" deletes them too.
- **Sending.** Reports go only to the address built into the app, with the HTTP library it already has and no redirect followed, and wait when the Sentry server asks for it. A build without an address keeps the files and sends nothing.
- **Many alike.** Of crashes at the same place in the code one dump is sent a day, and the others are counted. So a folder of photos that crash the decoder does not send thousands.
- **What a dump holds:** the stacks of the threads and no other memory. That can still be ratings, pieces of a photo, search data and names of files and folders, also from outside the library.
- **The inbox** has an entry for each program that crashed, without a question (RM46). The next start makes it from the stored report. A run that ended without a word, neither closed nor with a report, gets one too.
- **Hard ends.** Sentry's library never hears of some ends: Rust's `abort`, which running out of memory also leads to, "fail fast", and a failed security check in C++ code. For these the app has a module of its own, a small library file that
  Windows' error reporting calls and that writes the dump. It has no Qt, catalog or network code, and is built and checked together with the programs (RM49). It needs one entry in the user's own part of the registry and no administrator rights.
  A program makes the entry at its start if it is missing, and removes the app's entries whose file is gone. The module only writes the dump. The next start makes the report from it, through the same filter and into the same queue.
  In a test on 2026-12-24 with both in one program, each of nine kinds of crash left a dump. The module also stepped in when the library's second copy had been ended.
- **One crash gives one report.** Memory freed twice and C's `abort` reach both, and then the library's dump is kept. The two are matched by the process number and the time the process started. Windows uses process numbers again, so a dump's file
  name holds both.
- **Where Windows' reporting service is off,** a hard end gives a report without a dump: the program, its version, the last log entries as far as the filter lets them through, and the error number if it is known. The app never switches the service on.
- **Helpers.** A decoding helper says on the connection it already has that it crashed, and the program that started it writes the dump. So the helper needs no further right. If that fails with its reduced rights (RM26), the crash is only
  noted. Whether the module works for a helper with these rights is tested in stage 5. The system service gets no dump, also not from the module, since it sees names from the whole drive (RM51); its crash is noted.
- **Windows' own reports.** No program of the app lets Windows report its crash to Microsoft, hard ends included. The means is Windows' list of programs that are not reported, with which the module still worked. It is never `SEM_NOGPFAULTERRORBOX`,
  which hides Windows' crash window and also stops the module.
- **On Linux** the system's own collector could store the whole memory, with photos and names. The decoding helper refuses that from stage 1 on (`PR_SET_DUMPABLE`). How the window and the server refuse it and still get the library's dump, which that setting shuts out too, is designed
  before a first release for Linux.
- **A test report** can be sent by a button. It says whether the Sentry server accepted it, or why not. It does not test the dumps.
- **Libraries.** The number of new ones is counted before they are taken in, and their versions are fixed. `just deny` also runs once a week, and fails at a security notice or at one that a library is abandoned; then the owner decides again.
  For that `unmaintained` and `unsound` are set to `all` in the four `deny.toml` files, since by default only direct dependencies count, and all six old ones here are indirect. GitHub stops a weekly run after 60 days without a change in the repository.

#### RM11. The paged grid

- The paged grid is the only grid. It pages from SQLite's own indexes, and the scrollbar may be approximate. No list is saved to disk, except the few matches of a narrow filter, for as long as
  its view is open (stage 3).
- Still to be copied into `PAGED_GRID_PLAN`, before it is worked on: D29 and D30 of `BOUNDED_MEMORY_PLAN` with the Qt findings of its 7.7 to 7.10; the edits kept over a page until a read holds
  them (its 7.7); and from its 7.13 that a job refuses before it writes, and goes on after a stop in any order.
- With nothing selected, the first arrow key selects the first photo in view (`FOCUS_LEDGER` 5.10). 7.9 of `BOUNDED_MEMORY_PLAN` says otherwise and doesn't hold.
- The folder, the sort and the last photo are saved right away, without waiting for a list. Stage 4 builds this.

#### RM29. The order of names

- Names are shown in one order that ships with the app, close to Explorer's, in the grid, the tree and on every device. Digits count by their value, case is ignored, and an
  accented letter sits beside its base letter, by the general international rule and not a language's.
- The rules come from a library, not from the app: ICU4X, if a test shows that it makes sort keys that can be stored. Its version is pinned together with its data, which it shares with other libraries that an ordinary update can change. The version of the
  keys stands in the catalog, and a test holds fixed names with their exact keys. A new version is a migration that builds a new file (RM10a), since the index, the folders' keys and the sort tables are made again.
- If the test shows that ICU4X can't do it, the library is chosen again; the app doesn't get rules of its own.
- The order is for display. Which names are the same is decided by the drive's rules, by the upper-case key, on Linux by the exact name.
- A name that is no valid text is turned into text in one way only, for the keys, the index and the filters, so that both systems give it the same key. A test holds such names.
- Names that differ can have the same sort key, such as `1` and `01`. So the key of a path is built level by level: for each level the sort key, the upper-case key, and the exact spelling only for
  the second of two folders that differ by case in one parent (RM30). `Photos` on one drive and `photos` on another share a key in this way, and one index serves the order and the lookups, where a name found is
  compared exactly.
- The key is in the index only, unless a measurement asks for a column. It adds 4 to 8 GB, and up to about 16 GB with a column too (calculated). The length of ICU4X's keys
  is measured first.
- The folders' keys change too, since the grid orders by folder first. A folder's key must stay the start of its subfolders' keys and of no other folder's, and two different folders must never
  share one. So each level ends with an end mark, after the spelling where it has one. Else opening `Photos` could show the photos of `photos` beside it.
- Photos with the same sort key have a fixed order, so a page neither skips nor repeats one.
- It comes with stage 3's migration. Before that its size, its speed and its differences from Explorer are measured.

#### RM13. Search

**For every kind of search.**

- The window asks the server to search, and never names an engine, so each engine can be replaced.
- An answer is read in pages and never held whole. It gives link IDs for names and file IDs for what is in the picture, which the server turns into entries, so the filters by folder, rating and
  date work with every search.
- Every index is derived and can be made again. Embeddings cost much to compute, so they are kept in a file of their own that depends on no engine. They stand
  there under the hash of the file's bytes, which every photo gets (RM33), so they outlive a catalog that is made again. When the app itself rewrites a file, it changes the key with it.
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
- Text that few names hold goes through the index. For text that many hold, and for a single letter, the grid's pages are read and sifted. The rarest three letters of the text decide, since the index can only be as quick as they are rare. In a camera's name such as `IMG_20150203` all of them can
  stand in millions of names, so such names get a test and a figure of their own. Text of two letters is looked up in the index's own list of terms, by their first letters (`BOUNDED_MEMORY_PLAN`
  7.16), since FTS5's index of three letters (`trigram`) finds nothing for fewer. In a small folder the names are read directly.
- A folder name finds folders, shown in pages in a list of their own above the photos. It does not add the photos inside.
- A stack is found by its original's name too (RM56). If the names of both files match, it is one result.
- While the file is being filled the app shows how far it is, and never shows a part of the result as all of it.
- It takes an estimated 6 to 8 GB at 98 million names, and 1.5 to 2.3 hours to fill (calculated from 400,000 made-up names). Its size, on names of real length, and its speed at full size are measured before the search is built into the grid.
- It is fed by the last link ID it holds, and by two tables in the catalog, of changed links and of changed folders. The entry of a link that was renamed or removed is deleted by the link's ID.
- The feeder reads up to a state of the catalog, asks the writer for one flushed commit that changes at least one row, and indexes only up to that state, so the file is never ahead of the catalog after a power loss. The file stores that state as its mark. The
  thumbnail cache's mark works the same way. The rows in the table of changed links are deleted only once the mark is on disk, and only with the change number that was read, so a crash repeats work and loses none.
- It holds the catalog's ID, the version of its keys and its mark. If one of the first two differs, or its mark is above the catalog's, it is made again.
- The catalog's read is opened before the search file's, so that the file can only know more than the catalog's state, never less. Every hit is checked against the catalog. Names not indexed yet are read directly up to a bound; above it the app shows how far the file is.

### Scans and the journal

#### RM44. Which drives

For now a library folder must be on a local NTFS drive on Windows, and on a local ext4 drive on Linux, where changes are not followed yet. Everything else, such as exFAT or a
network drive, is refused when the folder is added, with the reason. NTFS on Linux is refused too: its drivers write nothing to the journal, so the app on Windows would
miss what the app on Linux changed.

- A removable NTFS drive and a volume mounted in a folder are allowed. A RAID, iSCSI or Storage Spaces volume and a virtual disk are refused, as the code does already (D-L10 of
  `LANE_FORMATION_PLAN`).
- A folder that no longer passes is not scanned, says why, and none of its photos is marked missing.
- On Linux the type is taken from its name in `/proc/self/mountinfo`, since ext2 and ext3 share ext4's number. A drive that gives no UUID is refused, and never gets an identity made another way.
- Two connected drives with one serial, such as a cloned drive and its original, are told apart by the disk's own maker, model and serial number. A volume's GUID path won't do, since a clone connected alone has the original's. Neither is read or written until the user says which
  one is the library's, and the other is refused with the reason. The app asks again when the library's serial comes up on another disk, also if that is the only one connected, and the answer can be changed at the drive's row. Once a clone was seen, a disk that gives no such
  number is asked about each time it is connected.
- The automated tests on Linux run on another file system behind a stated switch, which only a test can set.

#### RM38. No full rescan by itself

- From stage 7 on the journal keeps the library in step, live.
- The app never starts a full rescan by itself: not on a schedule, at a start, at a drive's return, after a gap, after a rebuild or for a doubt. It offers one, and the user starts it. These are no
  rescans: the first scan of an added folder, a stopped scan that goes on, and one that starts again because its resume was refused or its walk failed.
- **RM18.** When the journal has a gap, the app says so and offers a scan. The drive is followed from there on, whether or not the user accepts. "Followed since" and "complete since"
  are two stored marks, and while a gap is open the journal does not count as a complete scan. "Complete since" keeps the journal's position from before the first gap that is still open, so a second gap doesn't hide what changed in the first.
  A long scan of a drive that is followed meanwhile never sets the position back to where the scan began. A drive without a journal is not followed until it has one (RM39), and its row says so.
- **Every scan compares each file's change time** beside its size and date, on ext4 too. The catalog keeps the one that the open file had at its last read, or after the app's own last write, taken once the date is
  put back. If the listing's differs, the file is opened, since a listing can be stale, and is read again if its own differs too. With the same hash only the new change time is stored; a photo without a hash is
  imported again. A photo without a stored change time gets it when its file is next read, at the latest by the shared read.
  - The offer of a scan names both parts with their times: the scan itself, and the reading of the files that turn out to differ, which can take days. The second can be declined by itself. Until stage 6 is built the offer also says that a stopped scan begins again.
  - When many differ, for example after new access rights on a whole drive, they are read in the background. The drive's row says how many and how long it takes, and that can be paused or postponed and goes on after a stop.
  - A journal record that names no change of the content, such as a new name or new access rights, only renews the stored change time.
  - Photos in cloud folders are compared by size and date only (RM16).
- **After a gap, or on a drive that had no journal until now,** the scan reads the MFT if the system service (RM49) is installed, also on a drive below RM51's limit. A drive without a journal gets one first (RM39); if it can't, it is walked. In a folder that is new to the library nothing is known yet that could have changed, so there RM51's limit alone counts. That read gives each file's own change time and NTFS's number of its last change. If the
  journal is still the same one, a file whose number was given after the gap began is read again even if its change time is the same, since a program can put that back too. In a journal that was made anew the numbers began anew as well, so there only the
  change time counts, and the drive's row says that such a change can be missed.
- Without the service, a walk doesn't see a change if a program put back the change time too or told Windows not to renew it, if it was made through another name of the file until that name is opened, or if Linux's new
  `ntfs` driver made it, which leaves the folder's entry as it was. This is accepted. "Read all files again" at the drive finds these, and damage by the disk. It says when it is needed and how long it takes, and never starts by itself.
- A scan the user starts, the first one included, reads the MFT or walks, by RM51.
- The service reads the MFT only for a scan the user started. A journal is made or enlarged by RM39.

#### RM37. Trust in a drive's journal

- The journal of any drive, detachable or not, is trusted when its ID is the same, the last position is still in it, and the last known record is unchanged. Else the app offers a scan.
- A folder looked at for a journal record may hold more changes than the journal explains, once the journal is read to its end again after the listing. They are taken in. If a name was added,
  removed, renamed or given to another file, the app also offers a scan of the drive, and that stays a button at the folder. A size or date alone is no sign: a listing shows an old size for a file
  changed through its other name.
- Free space that changed without a new record is no sign either.
- Changes that leave no record, such as Linux's or a disk repair's, stay unseen until their folder is looked at or the user scans. This is accepted. A restored image of the drive is noticed, since its old journal comes back with it.

#### RM39. The size of a journal

A gap needs a server that was stopped for long, another user's session, a drive used on another computer, or a journal that was deleted or made again, since the server reads the journal live from sign-in
on. By one measurement 320 MB reached back 1 to 2 days on C:, D: and F: and 88 days on E:. A computer that is off writes none.

- The app does it by itself, through the system service (RM49), and does not ask. A drive with a library folder and no journal gets one, of a fixed size from stage 7's design. A journal that is being deleted is waited for. That can take long, also after a restart, and the drive's row says so. Microsoft doesn't describe reading a journal
  without administrator rights, though it works; if Windows refuses it one day, the drive counts as one without a journal.
- After a gap whose cause is that the position was overwritten, the journal is made four times as large, but not larger than 1.3 GB or 1% of the drive, whichever is less, and only if the drive has room for it. Afterwards the size is
  read back. If gaps still come at that limit, the drive's row says so, and nothing grows further. Only the scan is offered to the user.
- A folder with a sound journal but no stored position has no gap, and its journal is not enlarged. It "needs one scan before changes can be followed", in one message for all drives, which opens the
  library panel.
- The app never makes a journal smaller and never deletes one, since other programs use it. If a larger journal gets a new ID, it is taken over once the old one is read to its end.
- The 1.3 GB, the 1% and the four times are chosen, not measured.
- The journal is always read to its end. Reading one of 320 MB took 2 to 16 s, without acting on it. The pass shows how far it is, goes on after a stop, and keeps the list of what is still to do on disk (RM43).
  No estimate of its cost starts a walk in its place.
- **A drive's row** says one thing in plain words, the most important one, such as "Changes since 3 May may be missing. Scan…", "Looks the same as another drive", "Too little room" or "Not allowed: network drive". Its details hold the rest: the last full scan, since when changes
  are followed, how far back the journal goes, how large it is, and when the app made or enlarged it. Where a rule here says that the row tells something, it can stand in the details.

#### RM51. Reading the MFT

The MFT is the drive's own table of its files. Windows reads it and hands out what it holds as a list (`FSCTL_QUERY_FILE_LAYOUT`): for each file its number, all its names with their folders, sizes, times, the number of its last change, and a number for its
access rights. The system service (RM49) asks for this list, in place of a walk through the folders. The app has no code that takes the raw table apart.

- **When.** A scan the user starts, the first one of an added folder included, reads the MFT if it has more folders to list than the drive's limit, or if RM18 asks for it, and walks otherwise. The limit is the number of folders whose walk
  takes as long as the whole read with its sorting. The read always covers the drive's whole MFT, so each drive has a limit of its own, worked out from the size of its MFT and from times measured for its type. From
  the main read alone it is about 32,000 folders on E:, 1,500 on G: and 1,400 on F: (calculated). For a library folder that the catalog knows, the count is known. A new one is walked until that many folders have turned
  up, and what the walk stored stays. The folders of one drive share one read.
- **Time.** E:'s list takes about 9 minutes (calculated from 2 minutes of it, at 176,000 to 216,000 files a second). The walk of all of E: took 2 hours and 9 minutes on 2026-12-11. Storing the 97.7 million files of a first scan takes 25 to 30 minutes
  (from the import's logs); a later scan mostly compares.
- **Permission.** Installing the app is the permission, and nothing asks again. Without the service, or where Windows refuses the request, the scan walks.
- **For this request the service only reads.** It asks for the next entries when the server wants them, and passes on named fields only: names, numbers, sizes, times and marks. What a file contains is not in the list. It writes no file, and nothing has to be written out
  first, since the list has the changes that still wait in memory (tested). The server sorts, with the user's own rights, and starts only if its temporary files have room (RM20): 10 to 20 GB for E: (calculated). Names from outside
  the library never reach the catalog or a log, and the temporary files are deleted.
- **The caller's rights.** All folders with one rights number have the same access rights. For each number the service opens one folder as the caller, as for listing it, and passes on the names in the folders of that number only if Windows allows it. The folders of
  D: have 23 different numbers.
- **Links and cloud files** have only a mark in the list, which does not say what they are. A folder that holds one is listed normally.
- **One pass.** First the journal's position is noted, so that nothing that changes during the read is missed. The list is then asked for from its beginning to its end, and after a pause from the last entry on. It is never asked for in small ranges: where millions of entries are unused, as on D:, Windows searches through all of them before it answers, for
  each range again. Such a search took up to 48 s. It holds up no other program and can be broken off at once (both tested).
- **Pause and eject.** Pausing the scan or ejecting the drive breaks off the request and closes the drive; the short waits of RM50 don't, and neither does the cutting of borders, which only goes before it on the drive. After a pause the journal gives what changed since the read began. If the journal
  can't, or the server was restarted, the read starts over, and what was stored stays. A read that was stopped or failed marks nothing as missing.
- **Giving way.** RM50 holds. One request is out at a time, and asks for no more entries than about 1 MB of the table holds. Larger ones are used only if stage 7's tests show that this is clearly slower.
- **Check of each read.** Before it is stored, 1,000 folders spread over the library, but at most every tenth, are listed and compared with it in both directions. Where a size or time differs, the open file decides, since
  a listing can be stale. What the journal shows as changed meanwhile is left out. A folder that differs is listed once more after a short wait, since a file that was being written explains itself only later. Only a difference that stays is an error, and a read error of the drive is none. A drive
  without a journal gets one first (RM39), or else is walked. After an error the read is dropped, the scan walks, and that drive's MFT is not read again until a new version of the app. An error in
  fewer than 3 of 1,000 folders can slip through, and on a small drive, where 150 are looked at, one in fewer than 2 of 100; RM27 still looks up each file before it is marked as missing.
- **Change times.** The read takes along each file's change time and NTFS's number of its last change (RM18). It sees changes that a walk misses, since a walk gets the folder's copy of the times.
- In a test on 2026-12-25 the list and a walk gave the same 325,210 entries of two folder trees on D:, with the same sizes and dates, files with several names included.
- The 1,000 folders and the tenth are chosen, not measured.

#### RM43. Following what changes

The server follows each connected drive that holds photos of the library by its journal alone, with the user's own rights.

- **Looking.** Once a second it asks the journal for new records and reads it to its end. Between two looks it keeps nothing open on the drive for this, so that the drive can be ejected. A look takes about 0.1 ms, and
  caused no read or write on E: and G: (tested). Windows' own reports of changes in a folder are not used, not even to wake the pass: they need a folder kept open, a full buffer is thrown away, and they say nothing of the
  time the server was stopped.
- **Position.** It is stored in one transaction with what the pass has taken in and the list of what is still to do, in small steps, so a pass that is stopped again and again still gets to its end. If nothing in the
  library changes, it is stored every 10 minutes and at the close, when it has moved: C:'s journal reached back only 25 hours (measured 2026-12-25).
- **By number.** Read without elevation, the records name files and folders by their numbers only. The new file is asked on the drive for its names and their folders, and the old one is looked up in the catalog. Where the
  file is now decides whether it belongs to the library, not the folder in the record. So a change made through another name of the file is seen too.
- **Gone** is a file whose number Windows no longer knows, or that has no name in the library any more. That it still opens by its number proves nothing, since a deleted file does so while a viewer has it open. If access is
  refused, the listing of its folder says whether it is there. After any other error it is tried again.
- **Moves.** What became of a photo that a record names is answered by RM19. In the Recycle Bin or outside the library it is missing and keeps its data. A second name beside the old one is a hard link.
  - A record names a moved folder, not the photos in it. A folder that came into the library is listed with all below it, and one that went is judged as a folder (RM19).
  - A copy followed by a delete, on one drive or to another, is a new photo and a missing one. The user locates it (RM28). The app does not guess.
- **When a changed photo is read.** NTFS records each kind of change to a file once, and then not again until the last program has closed the file, which gives a closing record. So while a viewer has a photo open, a second save
  leaves no record (tested). If a change has its closing record, the photo is read. If not, the app first asks whether somebody is still writing, by opening the file so that nobody else could write. If so, the photo waits. Else
  the app sets the closing record itself (`FSCTL_WRITE_USN_CLOSE_RECORD`) and reads after that, so that any later save leaves a new record.
  - The app sets it only where a change lacks it, and a record that only closes and names no change starts nothing. Else two programs that follow the same folders set each other off without end (tested).
  - It gives the photo a new number of its last change, which the app stores. A photo that the app is writing gets none before that write has ended, since the swap compares this number (RM53).
  - This wait begins at 1 s and doubles up to 1 minute. A photo that changes again and again is read in the same growing steps.
- **Accepted.** If a photo is open elsewhere and already changed when the app reads it for the first time, a further save is seen only once it is closed: closing records for all files of a first scan would push everything else
  out of the journal. A change made through memory is recorded by Windows some seconds late, in a test up to 63.
- A journal read to its end, with no gap open, counts as a complete scan of its drive for RM19 and RM27. It also clears the messages that a walk would, and updates the note on
  missing photos that kept their data, which opens their list (RM46).
- In a test on D: a model of these rules went through 16,800 random changes by other programs and 289 crashes, and ended without a difference (2026-12-25). The second, the 10 minutes and the steps are chosen.

#### RM27. The scan's progress

- **What was seen (D12).** The catalog keeps which folders a scan has finished, and the links it expected there and did not find, in transactions of a bounded size.
  It keeps no mark for each file. The listing of a large folder is sorted on disk by the index's own key and walked beside the index in pages, so nothing is held in memory. A small test comes before the
  tables. It covers hard links, links that move during the scan, one very large folder, files the app itself adds to a finished folder, and the same result as the present sets.
- **What is missing.** What became of a photo is answered by RM19, in a scan as outside one.
  - Links are marked missing only at the end of a complete scan, since a file may turn up in another folder.
  - Each file about to be marked is first looked up at its path, and by its file reference where the drive can be asked, in the order of the references and in steps. A folder looked up first settles all its files. ext4 can't be asked,
    so a photo moved there into a finished folder while the scan was stopped can be missing until the next scan.
  - A known folder neither finished nor skipped, and under no skipped one, is gone with all below it.
  - Missing is never final: a photo found later by its reference has everything back.
  - A photo of a format that only a newer version of the app knows is "not supported by this version", and never missing.
- **Resume (D11).** A stopped scan goes on by itself, under its own number. The folders it had not finished are listed again, and so are those listed ahead and not written.
  - A turned photo, a crop, a cut, a Retry or a new library folder does not stop a scan. A turn, a crop or a cut only goes before it on the drive (RM50).
  - While a scan runs or waits, its row shows how far it is and no other is offered. The button reads "Start again" and says what is given up. A scan whose drive or library folder is not the same any
    more starts fresh.
  - Changes made in finished folders while the app was closed are found by the journal pass (stage 7), and before that by the next full scan.
- **Listing ahead (D10).** The listings wait in a file of bounded size on disk. It is built in stage 6, after the writer and the bounded writes it depends on. Its size is
  measured first: a larger one keeps the workers busy, but more is listed again after a restart.
- **First scan (D14).** It skips the reading of file identities and the repeated listing of folders, but only for a library folder on whose drives the catalog knows no file at all, and after W15, so that a wrong guess costs only
  time. No index is left out of a first scan and built afterwards.

#### RM30. Names that differ only by case

NTFS can hold `Photos` and `photos` side by side, in a folder set to tell case apart. They are two entries.

- The parent's listing decides. One spelling in it is one entry, whatever its spelling and its file reference, since a folder deleted and made again gets a new file reference. Both in it are two
  entries, matched to those the catalog has by spelling and file reference together, then by reference, then by spelling.
- NTFS usually lists the two next to each other, and the scan checks that order. A large folder is read in pieces: the last folder name of a piece is held until the next is read. On other file systems the
  listing is read to its end first, and only the folder names are held. If the parent can't be read to its end, its entries stay as they are.
- For a library folder the parent's names are read once when it is added. If that is refused, the spelling the system reports counts.
- The same folder on two drives stays one entry in the tree. If one drive has both spellings, the other drive's folder joins the one spelled the same, or else the first by the exact bytes of the name.
- `a.jpg` and `A.jpg` in one folder are two photos. Such names can also stand in an ordinary folder, where a path opens only one of them. So the one opener of originals compares the opened file's
  drive and reference, for reads too. If they differ, RM47's table decides, and the photo is opened by its reference only if it is still a photo in the library.
- Every place that compares folders uses one rule: library folders, skipped folders, removals, lookups. More than 20 source files use the keys that ignore case.
- After the conversion that brings this rule the app offers a scan, and says that some photos may have a wrong path; the folder's row shows it until then. The scan finds them, and their failures are tried again. Ratings stay,
  since a photo is known by its file reference.
- It is built with stage 2's scan tables, since what RM27 keeps for a finished folder goes wrong when two folders share an entry.

#### RM16. Cloud files

A photo in a cloud folder is an ordinary photo when it is fully on this computer. Only an online-only file is left alone: no pass, view or edit reads its content. A known
photo that goes online-only keeps its row, rating and cached thumbnail, with a badge of its own, not the cloud with a slash of a drive that is away.

- The kind that Windows notes at the entry (its reparse tag) tells a cloud entry from a link, and the attributes whether it is online-only. Every process that lists or opens files asks Windows to show it which entries are online-only, since Windows may hide that.
- The scan enters cloud folders, and a folder inside one can be a library folder. After a listing that may be partial, nothing is marked missing.
- The catalog marks such a photo "online-only", apart from "not imported yet", from the listing. The file counts as seen, so it is never marked missing.
- Every read and write of an original goes through one opener. It lists that one name again, then opens the file and checks its attributes (`OFFLINE`, `RECALL_ON_DATA_ACCESS`; `RECALL_ON_OPEN` shows only in listings). A rating, turn or other edit of an online-only photo waits,
  uncounted, and the photo's "waiting" line says why.
- **RM24.** Opening an online-only photo never downloads it, nor its neighbours. The viewer shows its cached thumbnail, else the blurred preview from the catalog, else a cloud
  tile, with the badge and "Download" with the size. When the size or date changed online, the picture is marked as an older version.
- The thumbnails of online-only photos can't be made again. They are outside the cache's limit, the settings show their size, and they are carried over when the cache starts over. New ones stop only at the
  room kept free on the drive (RM20), and the user is told.
- **Downloads** start only when the user asks, for one photo or for the folder that is open, and for a selection once several photos can be picked (Later). The total is shown first and checked against the room to keep on that drive (RM20). They run on a
  thread of their own, with progress, piece by piece where the provider allows it, and a cancel closes the file. After a restart the app offers to go on, and does not by itself. After a no, "Download"
  stays at the photo.
- A finished download is imported at once, and its waiting changes are made. Windows may take the local copy away again when it needs room: the badge returns, and the user's data
  stays. Neither counts as a changed photo: only size and date are compared, not the change time, then the attributes are read again, not the content. Which records a download leaves in the journal is tested with a real cloud
  folder. A download by another program is noticed when the photo is opened, or by a later scan.
- An action other than an edit that needs the whole file says how many of the photos are online-only, and offers to download them first. No internet, downloads blocked for the app in Windows
  ("Automatic file downloads") and too little room each have their own message.

### A photo and its data

- **RM17.** When a file is replaced by another with the same name, its rating, verdict and fix mark stay, unless RM19 sees that the new file is another picture. If nothing tells, they stay too, but a rejection does not: a rejected photo is
  hidden, so a rejection passes to a new file only with proof that it is the same picture. Without it the rejection is set aside (RM54), the user is told, and can put it back. A photo copied over another in place keeps
  everything, since the file stays the same one.

#### RM47. A photo is known by its drive and its number

A photo is its drive together with its file reference on that drive, never its path alone. Two drives can use the same number, and a library folder can lead to another drive: one mounted inside it, or a link that is
followed.

What stands at the photo's path decides, wherever the app opens an original: to show it, in background work, and to write.

| At the path | What is done |
|---|---|
| The same drive and the same number | The file is opened or written |
| The same drive, another number | That one name is settled first by RM19: saved over, moved or new. Then the work goes on. Many programs save by making a new file, so this is common. Only after that is a photo opened by its number (RM30) |
| Another drive | The file is another photo, also with the same size and time. It is left alone, and for this photo the next row holds |
| Nothing | If the photo's own drive is not connected, the photo isn't either. If it is, also under another letter or folder, RM19 says what became of it. Its changes wait until it is found |

- Drive and number are asked from the opened file, not from the path, each time a write opens the photo: for ExifTool's copy and again just before the swap (RM53).
- **Letting go.** On Windows a photo that the app has open can't be replaced by another program in the usual way, whatever the app allows on opening it: while the app read a photo all the time, 179 of 350 such saves were refused. So
  the opener asks Windows in the same step to be told when another program needs the file (`FSCTL_REQUEST_OPLOCK` with `FILE_OPEN_REQUIRING_OPLOCK`), and then closes it at once, on a thread of its own. After that 0 of 353 were refused,
  at a cost of about 0.03 ms for each photo (tested 2026-12-25). The read is made again by RM12. On Linux an open file holds nobody up.
  - An image is read into memory and closed before it is decoded. If the app freezes while it has a photo open, a program that wants to replace or delete it waits until the app goes on or is ended.
  - A video is open while it plays, and is let go in the same way.
- "Connected" and "missing" follow the photo's own drive, not its folder's. A scan marks a photo missing only if that drive is connected when the photo is marked, and the file is then not at its place
  either (RM27). So a drive that was away for part of the scan costs nothing, and the scan keeps no record of it. This holds for whole folders and for retries too. When the drive is back at the same folder, its photos
  are there again without a scan.
- A photo is saved over only by a file on the same drive.
- Each write of the app's gives the photo a new number, which the user file stores together with the value that was written (RM53). A record left by a stop waits for the photo's own drive, also while another drive stands at the path.

#### RM19. What became of a photo

One table answers this for the whole app: views, passes, writes, scans, the journal pass and a restore. It never parts a photo from its data. A new file becomes a photo at once.

If the photo's own drive (RM47) is away, the photo is not connected. If its place can't be read, access is refused or Windows gives no file number, nothing can be told: nothing changes, and it is tried again (RM12). Else the place is
looked at, and then the old file is looked for by its file reference. "Nothing" means that the drive itself answered that there is no such file or folder, and "nowhere" that it no longer knows the reference. Any other error tells nothing.

| At the photo's place | The old file is now | What became of it |
|---|---|---|
| The same file | — | It is there |
| Nothing | In a library folder | It moved |
| Nothing | Nowhere in the library | It is missing |
| Another photo that the app knows | — | That one moved here, or has a second name here. This one moved or is missing |
| Another file, the same picture | In the library | It was saved over, as with a backup by renaming, and both files keep the data |
| Another file, clearly another picture | In the library | It moved, and the other file is a new photo |
| Another file, the same picture | Nowhere in the library | It was saved over. A rating that waits stays queued |
| Another file, clearly another picture | Nowhere in the library | It is missing and keeps its data, and the other file is a new photo |

- **The same picture:** equal bytes, equal size and date, equal capture time, or previews that are alike. That is the proof that RM17 asks for a rejection, but for the capture time, which shots of one second share.
- **Clearly another picture:** both capture times are known and differ, and the previews are not alike. If the old file is still in the library, two known previews that are not alike are enough.
- **If nothing tells:** with the old file in the library, both keep the data if it is in the same folder or its creation time was handed on; else it moved. With the old file nowhere, the photo was saved over. From stage 7 on the journal's times
  decide that: up to 10 s between the two is a save, more is a new photo. A photo that was already marked missing was saved over only by a file with its creation time.
- **Alike** means that the light and dark patterns of two previews agree by at least 0.9, turned and mirrored included. On the project's test set that held for 97 to 100% of ordinary edits, for a third of the photos cropped to
  80%, for none of 3,000 random pairs and for 1 in 300 neighbours in a folder (2026-12-24). So previews that are not alike prove nothing alone.
- **The creation time** is handed on by Windows only when the old file was deleted or renamed away at most 15 s before, for up to 256 files of a folder, and not when a temp is renamed over the photo.
- Until the new file has been read, the photo stays as it is. If it is then found to be another picture, the two are parted: the old data goes with the old photo, and what the user gave after the change stays with the new one.
- The photo that was present until now is judged first. A file it takes is a known one for the photos that stood there before.
- The callers differ in one point. A scan marks photos as missing at its end (RM27). The others mark them at once, after looking again once, more than 10 s later, for all of them together. On ext4, where a file can't be looked up by its
  reference, "missing" waits for the end of a complete scan.
- **A folder** gets the same question before its photos do: if it is gone but its drive is there, it is looked up by its own file reference, and everything below it moves along. For a library folder its new place is offered.
- A name that the drive takes for the same counts too. When the catalog has both spellings, the exact one goes first.
- With hard links the name counts, not only the file. A photo that loses one of its names is not missing.
- A move is only to a place where the library lists the file. In the Recycle Bin, outside the library, or under a name that is no photo's, such as `.bak`, the old file does not take the data along: it
  counts as being nowhere in the library.
- A file that the app itself makes, such as a saved copy or an edited version, is always a new photo. Its record (RM22) is kept until a scan has seen it or, from stage 7, the journal pass.
- When the app changes a photo, it stores the new number, size and time (RM53), so its own writes don't stop a match.
- Where a drive can't open a file by its reference (ext4), the photo counts as saved over by the new file unless that is clearly another picture, and the old file's reference, size and time are kept with it. If a later scan finds that file elsewhere, it
  gets the data, and what the new file only inherited, and nobody has set since, is taken back.
- **The same file** is the one with the same file reference, which also tells how often the number was used. NTFS keeps that count on the drive itself, so once an older image of the drive is put back, new files can get the references of lost photos. A file
  with the same reference is therefore another one if its creation time differs and its size or date too. If only the creation time differs, it is the same. On ext4 a deleted file's inode goes to the next new file at once, and only the generation tells the two apart (tested on 2,000 files). Where a file
  system does not give it, as in the test containers, the creation time decides.

**Which rating counts.** A new rating in the file replaces the user's. "New" means different from what the file was last known to hold, and that value is kept when the file is saved over, so every way of
saving gives the same answer.

- If the user's rating still waits to be written, both changed, and the user is asked.
- If the file is an older copy put back, with a modified time before the last known one, the user's rating stays.
- An explicit "no rating" (0) clears the user's. A missing rating does not.
- While nothing was ever known of the file's rating, as for a photo rated before its first import, the file's is stored as known and does not replace the user's.

**When two entries become one** (RM28):

- The user's data goes to the entry at the file's place, with the changes that wait. What the user set on that entry wins. The user file tells what the user set or cleared, since comparing can't tell,
  and a cleared rating counts as data. What a file got from its place, or from the import, is not set by the user.
- That the file had no rating until now counts only if it had been read. A failed analysis does not count as read.
- Place, identity and what is known of the file stay the new entry's. If its file holds another rating than the one shown, a write is queued.
- Turns given on the new entry, written or not (`turns_queued` is not 0), replace the old one's.
- Rows that were parted earlier are never joined by themselves. The old one is in the list of missing photos.

**Turns and border marks belong to the picture.** They stay while it is the same: equal bytes; or an equal pixel hash and orientation; or, where neither is known, equal dimensions and orientation. If the
picture changed, the app says which photos lost marks.

- A turn names the picture it was asked on. If another program has changed that picture since, a turn that waits is not made: the app says so and shows the picture as it is now (RM8). A turn asked after the
  change names the picture as it is now.
- A turn that can't be written yet waits in the user file, as a rating does.

#### RM28. Locate

The app does not guess where a photo went. A missing photo keeps its data, and the user shows where it is now.

- A drive that only got another letter needs nothing, since the catalog stores the drive and not its letter.
- "Locate…" stands at a photo, a folder, a library folder and a drive, missing or not connected. For a drive that was replaced, or came back with another serial, it is the way too. For anything else than a library folder or a drive, the new place may lie outside all library folders; then the app first offers to add it.
- If a library folder or a drive is still on the same drive, under another letter or folder, only its path changes. On another drive, or on one with a new serial, each photo is looked for and takes the drive and the
  file reference of the file found. The old numbers are never kept for the new drive, where they can belong to other photos. A photo that isn't found keeps its old drive and stays "not connected".
- Below a folder or a drive, each photo that is missing or not connected is looked for at the same path and name, by RM19's rule for a name that differs only by case. The counts are shown before anything changes: found, not found, different. "Different" means another size, or two
  hashes of the bytes that differ; those are left out unless the user includes them.
- If the catalog doesn't know the file there yet, the old entry gets the new place and keeps everything. If it does, the two become one (RM19), the entry there keeps its ID, and the old one is removed. A whole folder
  can be located at its own place, which joins rows that were parted earlier.
- Below a folder or a drive, Locate lists the folders and opens no photo, which would take days on E:. What it found stands in a file on disk until the user answers. The search shows how far it is and can be stopped. Which photos it changes is fixed with the yes, also if the old
  drive comes back meanwhile.
- Those that were not found are in the list of missing photos too (RM46), marked "not connected", where they can be located again or forgotten.
- **"Undo this Locate"** is the way back, for a single photo too. For each photo it changed, a Locate stores the old place, number and data for a year. The undo puts them back, and parts two entries that became one: the old photo is missing again with its data, and the
  other has what it had before. What the user gave it since stays with it. A restore is no way back here, since it gives a photo's data to its new place (RM20).
- For more than one photo a backup is made first (RM20). The work runs in steps, so that it can go on after a stop.
- The code's own matching of file references across drives is removed.

#### RM21. Removing a library folder

The user's data on its photos is deleted, after a question that says so. No photo file is deleted.

- The question opens at once and fills in its counts: how many ratings, verdicts, fix marks, border marks, turns and stacks are deleted; how many of the ratings are in the files too, and so come back if the folder is
  added again; how many changes are not written into the files yet. It says that no photo file is deleted, and names the backup made just before (RM20) as the way back. It can be confirmed once the counts are complete. After the yes edits of that folder are
  refused, then the backup is made, then the first data is deleted, so that no rating falls between them.
- If changes wait and the drive is connected, the answers are "Write them first, then remove", "Remove without writing" and "Cancel"; else the last two. A write under way is finished first, and a cut
  that waits counts as a change. "Write them first" tries each once. If some can't be written, the question comes back with their number and the reasons, and with the last two answers.
- A write that a stop cut short on a drive that is away doesn't hold the removal up: its record stays, and its temp is deleted when the drive is back (RM53).
- For a folder that is missing or not connected, the question points to "Locate", since removing it and adding the new one loses the data.
- A photo that is also in another library folder keeps everything. So that this holds for photos moved since the last scan too, those of the folder that have data are first looked up at their place and by their number (RM19). One found in another library
  folder moves there with its data before the counts are shown, and the question names how many are nowhere.
- **"Forget these photos…"**, for missing ones, deletes their data by the same rules: a question with the counts, a backup first (RM20), and "Cancel" as the default.
- If the folder is added again, its photos are new ones. The files of a stack stay on the drive like all others, and are then photos of their own.
- An unticked choice, "Also delete them from the backups", says that there is then no way back. Each backup is written anew without that data, one that is just being made is ended first, and the user file and the catalog overwrite what was deleted, which SQLite doesn't do by itself. Old catalogs, files
  put aside and lists of rows set apart that hold it are offered for deletion, and a backup disk that is away is done when it is back. The question says what stays: names of folders and files in logs and crash dumps, for up to 90 days.

**Logs** hold the names of folders and files, and never a rating or a mark. "Delete logs" is a button of its own in the settings, which says that they hold names, and that it deletes the crash dumps too (RM52). They are deleted by age alone, after 90 days, and a long run is
split into several files, so that this holds for the server too. One rule and this one button cover every kind: the traces and the stacks (`.trace`, `.stacks`), which are kept for the 5 newest runs today, and the logs written to the system's temporary folder when the usual place
fails. Traces are large, 5.4 GB for one import, so they also have a limit of 20 GB together (chosen), and the oldest go first.

### Reading files

#### RM12. Retries

One rule for every pass that reads files and for every write into a photo. A retry waits for its cause to be gone, and a timer is only the fallback; this also holds for a cause added later. After a failure the place is asked first (is
the drive there, the folder, the file), and the error's code second, since one code can mean a deleted file or a drive that is gone. A file that waits is stored as waiting, so a lane's list and its total agree.

| Cause | Holds back | What is done | What ends the wait |
|---|---|---|---|
| The photo's own drive (RM47) is away or locked | Everything | Nothing is counted | The drive's return |
| The drive does not answer: a read never returns | Everything | Nothing is counted, and only that drive's work waits (RM36) | The drive's answer, or its return |
| The file is online-only | Everything | Nothing is counted | Its attributes, asked again when its folder is checked or the user opens it |
| The file is not found | Everything | RM19 says what became of it. If it is missing, it is marked at once, since the next scan can be far away. Its edits wait | The photo is found again or located (RM28) |
| The same, where the drive can't be asked by reference (ext4) | Everything | Its folder is listed, once a round and without its subfolders | The next complete scan marks it missing |
| Another program has the file open or needs it (RM47), or it changed while it was read | What it forbids, often only writing | Not a failure | A wait of 10 s that doubles up to 1 day, without end. After a change that the journal shows, RM43's shorter steps |
| The file may not be read | Everything | Stored, with its reason | A look once a day, or the user asks |
| The file may not be changed: it is read-only, or its rights or its folder's forbid it | Writing | Stored, with its reason | A look once a day, or the user asks |
| The drive is write-protected | Writing | Stored for the drive | Its return, or a look once a day |
| The drive is there and can't read the file, or the error is unknown | Everything, or writing if it came from a write | Three tries: the one that failed, another 1 minute later, and the last 10 minutes after that. Then it is stored | The file changes, for a write also a new version of the app's writer, or the user asks |
| The drive is failing: 20 of its last 1,000 files can't be read, or 1,000 since the work last began or was continued | Background work and writing | The work stops, and the user is asked | The user continues. The 20 then no longer count, and it asks again after 1,000 more files that can't be read |
| The file does not decode, made a decoder panic, or crashed or hung two helpers (RM26) | Decoding | Stored at once. One changed in the last 10 minutes may still be being written, and counts as changed while it was read | The file or the decoder changes, or the user asks |
| The memory for one picture can't be had | Decoding | That picture waits, uncounted, and the others go on | A wait of 10 minutes that doubles up to 1 day, or the user asks |
| Writing into photos is held, since the user file was missing or is an older one (RM54), or the catalog is a test copy (stage 3) | Writing | Nothing is counted | The user's confirmation. A test copy never writes |
| A leftover copy (RM23) or a question about the photo (RM19) is open | Writing | Nothing is counted | The user settles it |
| The catalog's name for the file is damaged, or its type is another | Writing | Nothing is counted | The next listing of the folder |
| A folder in a walk could not be read | That folder | The folder is stored | That folder is listed again, after 1 minute, doubling up to 1 day |
| A walk failed | That walk | The library folder is queued again. From stage 6 on it goes on from where it stopped | 1 minute, doubling up to 1 day |
| The disk is full | What writes to it | The work stops, and says so | Room on the disk, looked at every minute |
| The catalog, the cache or a worker such as ExifTool failed | The round | The round fails, and no file is blamed | 15 s as today, doubling up to 10 minutes |

- **One list.** The waits of reads and writes stand in one list in the catalog: the place (drive, folder or file), the cause, the time of the first failure, the next time, the tries, and what is held back. The edits themselves are in the user file (RM54). If the catalog is lost,
  everything is tried again at once.
- **What holds back what.** A photo that can't be read isn't written either. A failed write never holds back a read, unless the drive or the folder can't be reached at all.
- **A new edit** is tried at once, whatever an earlier error says, unless its drive is away or stopped, writing is held, or a leftover or a question is open. An edit is never given up.
- **Something broken in the app.** After an unknown error in a write, the same write is tried on a test picture of the app's own, as RM26 does for decoding. If that fails too, writing stops with one message, no photo is marked, and it goes on when the user
  asks or with a new version of the app.
- **Files in use** each wait for themselves. One photo that stays open for weeks would else hold up all others in its folder.
- **Refused files** are looked at one for each folder first, another one each time, and the others only when that one opens. A folder whose files are all refused is one entry with a count.
- **The looks.** All that wait a day are looked at together, once a day for each drive, so that a sleeping hard disk isn't woken for each. Looking takes at most 1% of a drive's time. The folders take turns, and photos with a waiting edit come first: in a
  simulation 20 photos else waited 18 hours behind a folder with 100,000 files in use, and 26 minutes with turns.
- **The journal** (stage 7) ends a wait at once when another program has saved the file, or when the rights or attributes of the file or its folder have changed. Rights given back change neither the file's size nor its date, but its change time and
  its number in the journal. If a photo may not be read and its last change has no closing record, it is looked at in RM43's steps, since rights given back can then leave no record.
- The size, the date and the change time are asked from the open file before and after the read. If they differ, the file changed while it was read. If they agree but the scan's are older, the open file's are stored with
  the result, but only together with everything else that is taken from the file: the rating, the orientation, the dimensions and the date are read again too. Otherwise the photo would look up to date, and no scan would take in a newer rating.
- The tries, the due time and a drive's stop are stored, so a restart resets none of them. The stop stands in the user file, since "Leave it stopped" is the user's answer. The lane's idle wait takes the earliest due time. No wait is longer than its
  greatest length, so a clock that was changed holds nothing back.
- For a failing drive only errors of the device count, not refusals or unknown errors. Each file counts once, after its last try, and one that had failed before doesn't count when it is tried again; else the 15,676 stored failures of E: could stop a sound drive.
- A failing drive has two limits: 20 of the last 1,000 stops one that fails often, and 1,000 in all stops one that fails 1 file in 200, which the first misses. The question says how many failed out of how many,
  and whether in one folder or all over; in the second case it advises to copy the photos to another drive first. The answers are "Go on" and "Leave it stopped".
- A drive's stop holds back background work and writing. Photos can still be opened, and edits wait in the user file to be written. A sound drive with one damaged spot can be stopped too, so the
  user can continue.
- Every entry has its reason and a Retry, and one Retry does all. "May not be read" and "may not be changed" are two reasons.
- The limits are in one place in the code. Those of a failing drive come from a simulation, not from a real one. The 1% and the day are chosen.
- Read failures stored earlier as permanent are queued again once.
- The marks "for this run" of `LANE_TOTALS_PLAN` are removed, and so are the write queue's own counts and tables.

#### RM36. Drives that do not answer

- At most three probes run without an answer on one volume, each on a thread of its own. The other folders wait their turn, so one folder that hangs does not hold the rest.
- After 10 s without an answer the folder shows "Waiting for its drive to answer". A late answer still counts, unless a newer probe took its place. A drive has one state, in one wording: not connected, locked or
  unreadable, not answering, stopped after errors.
- A running probe is kept when its folder is removed, and used when the folder is added again.
- There is one count for each volume, which the walk, the passes and the window share; today three parts of the code count their own. When the drive is connected again, it starts anew. Retry asks for a new probe, and so does a timer: after 10 minutes, doubling up to once a
  day. While three are still out, neither gets one.
- Before a new probe starts for one of these reasons, the stuck ones are cancelled (`CancelSynchronousIo`). A cancel that comes between two calls does nothing, so the probe is marked, makes no further call, and the
  cancel is repeated for a few seconds. Whether a faulty drive obeys is not known. On Linux only the limit holds.
- When three are stuck and can't be cancelled, the app says that the drive does not answer, and that connecting it again or restarting the computer may help.
- Tests: many folders at once on a dead drive, one folder that hangs, several reconnections, and a cancel between two calls. The test that a blocked folder is not asked again changes:
  after a reconnection it is.

#### RM50. Background work gives way

Background work uses what the window leaves it, not a fixed share. The window here is every client, later the phone too.

- **Order.** First what the user sees, then photos loaded ahead, then what the user started (a turn, a crop, a cut), then imports, scans and the other passes, also those the user started. Only the first two hold
  background work back.
- **Drive.** That is the physical disk here, since two drives can be parts of one. While the window waits for a drive, background work starts nothing new there: no read, no write and no folder listing. It reads in pieces of at most 1 MB and also stops between pieces, in the helpers too. A
  photo's swap (RM53) is one step and is never held back once its file is complete. The catalog's own writes follow RM6.
- **Hard disks.** For 10 seconds after the window last read from one, and while a video plays from it, all background work together does one thing at a time there. A drive of unknown type counts as a hard disk.
- **Processor.** Heavy background computing runs in helper processes (RM26), which have a low priority. In the app and the server every thread has normal priority: when all cores are busy, a lowered thread that holds a lock or allocates memory holds up
  the window too, in a test for up to 36 s. What stays in the app, such as encoding thumbnails or comparing hashes, moves to a helper if stage 6 measures that it noticeably slows the computer. Stage 6 also measures on a quiet computer
  whether the helpers' priority is enough. If it is not, background work also starts no new file while a picture for the screen is decoded.
- **Limit.** One wait of the window holds background work back for at most 2 seconds. After that it goes on, one thing at a time. Waits that follow one another without a pause count as one, so browsing slows an import and doesn't stop it. So a read that hangs, or a very large file, does not stop it.
- These pauses don't change the number of reads that was learned for the drive, and never count as a hang or a failure (RM12, RM26, RM36).
- The import's row says why it is slower, beside its rate and the time left. The inbox gets no message.
- The 10 seconds, 2 seconds and 1 MB are chosen, not measured.

**Other programs** come first on the drives while somebody is at the computer. The app does not try to find out which program reads from which drive: short looks miss a person who browses a folder nearly always (1 of 28 in a test).

- **Somebody is there:** imports, scans and the other passes read and list at low priority. The signs are a key or the mouse in the last 5 minutes, another Windows user at the screen, or, for up to 4 hours after the last input, a program in full screen
  or one that keeps the screen on, as players do. A locked computer counts as nobody. If somebody comes back, it applies within a second.
- **Nobody is there:** normal priority, with as many reads as were learned. Every 10 s the background work pauses on the drive for about 0.1 s, once all of the app's own work there has ended, and looks at Windows' counters for the drive (`PhysicalDisk`, by
  their English names). What is read then comes from others, such as a backup or a copy. Writes count only on a drive the app itself does not write to. If the window reads meanwhile, the look doesn't count. Others on the drive give low priority until three
  looks in a row see nobody. A virus scanner that follows the import falls silent in the pause.
- **Nearly stopped:** if nobody is there and the work stays below a tenth of its usual speed for a minute, it goes on with one read at a time at normal priority, and the helpers at normal processor priority. While somebody is there it may nearly stop, and its
  row says why.
- **How:** Windows' background mode for the thread (`THREAD_MODE_BACKGROUND_BEGIN`), only during the one call that opens, reads or lists, with memory prepared beforehand. Priority set on an opened file does not cover the opening, which then runs at full
  speed (tested). The system service (RM51) gets the priority with each piece.
- **Normal priority on the drives** have the window, turns, crops, cuts and all writes into photos. The user waits for them, and a swap must not keep a photo open for long.
- A slow read of low priority is no drive that doesn't answer (RM36) as long as the drive works for others, and doesn't change the learned number of reads.
- **On Linux** it is the same where the desktop tells whether somebody is there and the disk's scheduler knows priorities (`bfq`, `mq-deadline`). Otherwise it is one read at a time.
- **The price.** With nobody else on the drive, low priority reads one file after the other. An import of E: like that of December 2026 takes 7 to 9% longer if somebody is at the computer 10 hours a day, and 19 to 26% if always (calculated).
- The 5 minutes, 4 hours, 10 and 0.1 seconds, the minute and the tenth are chosen.

#### RM26. Decoding in helper processes

Files from outside are decoded in helper processes, never in the app or the server, so a decoder that crashes or hangs ends only its helper. Video playback stays in the app until the app's
own player replaces Qt's (RM42).

- This holds for the import, the viewer, posters, animations, turns, cuts, crops, and the pictures of the web search, and also for a TIFF that is sent to it, the comparison of saved copies (RM22), the check of leftovers (RM23), and `pg-driver`.
- The helper is a program of its own, with a fingerprint that is checked before its first file (RM49). It loads libraries only from its own folder. Today the path of FFmpeg's folder on the building computer is compiled in and tried too (SEC-138).
- A helper has one file at a time, so the app knows which file it had. There are about as many helpers as the app has decoding threads before this change, and those for background work have a low priority (RM50). The window has its own, at normal priority, so it never waits
  for one that is busy with the import.
- The import's analysis runs in the helper, so only its results come back. For the viewer the helper decodes into shared memory, a piece of its own for each picture. The sizes come by message and not from that memory, where the helper could change them after the check. For a thumbnail it returns pixels and the app encodes them.
- The app checks the structure of every result (format, dimensions, details), and a result counts only when it is declared complete. A turn, a cut or a crop comes back as bytes, which a second helper decodes before
  the app writes them.
- **Before a write into a photo.** A crafted photo that takes over its helper could else falsify the next one. So the turn is made and checked by helpers that had no other file before, and the second one compares pixels: turned back they are the original's. After a
  rating or another detail they are unchanged. An edited version is compared with its part of the original in the same way: equal if it was cut without loss, else nearly equal; the limit is measured in stage 4, with the cuts. A helper can't open another one.
- If a read for the window has no answer after 10 s, its drive counts as not answering (RM36), and the window gets another helper, so that photos on other drives still open. The stuck helper counts among that drive's three probes.
- How a helper ended is looked at first. Too little memory, or an end from outside, as by the Task Manager or when Windows shuts down, says nothing about the photo and is no try.
- A file that crashes or hangs its helper is tried once more in a new one. For a video the second try is on the processor. If that crashes or hangs too, a new helper decodes a built-in test picture of that format, or a test clip of that video codec. If that works, the file is stored as failed
  (RM12). If not, the job stops and says that the app has a problem, no file is marked, and it goes on when the user asks or with a new version of the app.
- A helper that hangs is ended after a generous limit on its computing time, so a slow drive does not count. It is also ended when it has a file, does not wait for the app, and has neither computed nor read for
  a minute; a read that is still out is no hang.
- A helper has no network, no right to write files, and no way to a file of the user's, the library's or the app's that it wasn't handed. On Windows it is an AppContainer with no capability. That may still read some files of Windows and has an empty folder of its own. The step that fills the
  run folder or the program folder (RM49) gives it the right to read its own program and FFmpeg's libraries there. On Linux seccomp refuses every further opening of a file once its libraries are loaded, and Landlock comes on top where the system has it. If the helper can't be started with these rights, decoding
  stops with a message (RM49), and it is never started with more. FFmpeg's DLLs and decoding on the GPU are tested inside it; if the GPU can't be used there, helpers decode on the processor.
  It ends with its parent: it is started inside the Windows job that ends it, not put there afterwards, since a kill in between would leave it running. It asks Windows for no error report when it crashes, which a test checks. RM52 says how its crash dump is made.
- The app opens each file for it, so that others may read, write, rename and delete the file meanwhile, and lets go of it when another program needs it (RM47). It hands the file over with the right to read and no other, since a copy of its own handle
  could change the photo's dates (tested). Before it hands the file over, the app itself sets that reading it does not renew the time of the last access. The app's own write to a photo waits until no helper has it.
- ExifTool gets the same rights: no network, and a folder of its own, where it works on a copy that the app then checks and puts in place: the same pixels, and no detail changed but those asked for. An empty configuration is its first argument, since the one in the home
  folder is program code. Whether its Perl runs with those rights needs a test. If it doesn't, it gets the fewest it runs with, and is started anew for each photo it writes.
- The message says that the file crashed the decoder, or took too long.
- The switch that makes a helper crash or hang for a test exists only in builds for tests.
- The import's speed is measured before and after, on the same made-up library with its files in memory. If it drops by more than 10% (chosen), this is looked at again before the switch.

#### RM31. Decoding for the hashes

Whatever is compared between pictures is decoded on the processor. The pixel hash must be equal for a JPEG and its lossless copy, as between baseline and progressive, and the GPU decoders measured give
slightly other pixels. Equal pixels were seen with another build of libjpeg-turbo, not yet with the app's own and not on Linux, so the test below comes first.

- The way a file is decoded depends only on the file. A JPEG goes to the second decoder when the first refuses the file, because it is damaged or of a kind it doesn't take, such as CMYK. After another error,
  such as too little memory, the file is tried again later.
- Fixed test images check that Windows and Linux give the same hashes, and that lossless copies do. None is a progressive JPEG with missing scans, which the decoder smooths.
- A decoder's update that changes those hashes is not adopted just because it is newer, since the files must be read again. If one is needed, it is offered before E: is read, and only the files of
  that format are done again.
- E: is not sampled before the run, but for the videos whose sound codecs RM25 needs. The run takes days: about 1.5 to 3 for the disk alone, and probably more for the processor (calculated). A full decode took 135 ms and
  the hashes 41 ms, which may be counted in it, for JPEGs of 9.2 megapixels on average, on one thread (`DECODE_ONCE_PLAN`, measured 2026-11-13). If E:'s photos were that large, the run would take 13 to 16 days on 12 threads (calculated). How large they are stands in the catalog, so the days are worked out
  from it before the run, with the faster resizes (RM32). The run shows its rate and what is left, and can be paused and continued.
- The GPU stays possible for what is not compared exactly, such as embeddings.

#### RM32. One decode at full size

- One full decode gives a picture's hashes, borders and placeholder. Equal pixel hashes then mean equal pixels, so one picture can stand for its copies.
- Pictures that look different never get the same pixel hash. Today they can: only the first frame of an animation is decoded, and transparency is laid on white first. So all frames and the transparency go into the hash, or
  such a picture is compared by its bytes only. What a colour profile and more than 8 bits mean for it is decided with that. It is built before E: is read, or those files would have to be read again.
- The pixel hash is made of the stored pixels at full size, without the turns given in the app, since a turn would else make it wrong. It uses BLAKE3, cut to the 16 bytes of today's hash (XXH3), which crafted files can bring to agree. The design says for
  each result which size, rotation and colours it is made from.
- A picture over the decoder's memory limit is listed as too large.
- The viewer and the thumbnails may decode scaled, since nothing is compared there.
- The resizes are made faster before the run over E:, as they cost most of the time beside the decode.

#### RM33. What is taken from each file

- **By the settings:** borders, the hashes for duplicates, and thumbnails until their cache is full. The cache's limit is 5% of the drive, between 1 and 50 GiB, so 50 GiB here, which holds about 5% of the library
  at the default height. That is the limit of a new cache; an older one keeps its own until the user changes it, and `PG_THUMB_CAP_GIB` goes before both. A cache that reached its limit is the normal state and gives no message; the settings show the limit, the share and what
  more would take. A thumbnail that is missing only because the cache is full doesn't count as something the photo lacks, so no file is read again for it.
- **Always:** the hash of the file's bytes, the placeholder, the main colours (from the full decode, not from a thumbnail as in `LIBRARY_FEATURES_PLAN` 4.2), and the file's details: camera, lens and exposure; position, altitude and direction; title, caption and
  keywords; author, copyright and software; content and burst IDs; time zone and fractions of a second; bit depth and colour profile; how strongly a JPEG is compressed; the mark of a photo with a short video inside; the
  areas and names of faces and the colour label that other programs stored in the file; a video's colour data and sound codec. There is no new setting, and the placeholders don't stop when the thumbnail cache is off.
- Values are kept as the file has them, up to a greatest length for each text, and a cut one is marked. Each group has the version that read it, so only a missing group is read again.
- **Each group has its own outcome.** The helper hands over each as it is done: first the hash of the bytes and the details, which need no decode, then what the decode gives. So a crash in the search for borders costs only the borders, and a damaged picture still has the hash of its bytes.
- The rating and the number of frames are read again with it, since stage 2 corrects how some are read. The import's version is not raised for that, since it would read all of E: again before its time; until then a few old values stay wrong.
- **One list of open work.** Each photo's row says what it still owes: the import, or a group of the shared read. One index holds only the photos that owe something, by drive, urgency and file reference, so a few new photos don't wait behind
  millions that still need hashes. It is always kept, during a first scan too, so the import can begin or go on at any time.
  - A mark is set and cleared in the same transaction as the change or the result, and the health panel can compare the marks with the results. A photo that waits (RM12) is not in the list until its wait ends.
  - The order is that of the drive's table, not of the disk itself. On E: the two agree for about 94% of the files (measured 2026-12-13), and the owner decided to go no further.
  - When a new version of a group has to see every photo again, all of them are marked first. That is part of the time the app states when it offers it (RM10a).
- Turning borders or duplicates off says that photos added meanwhile must be read again. Turning one on says how many photos that is, from the catalog, and then how many bytes, and can be cancelled.
- Images come first, then videos, whose hash needs the whole file.
- The run watches the free space of the catalog's drive, and pauses with a message before it is short (RM20). The details take an estimated 6 to 16 GB for the library.
- Embeddings are not part of it. They get a run and a setting of their own later. Image quality is not measured either: if it is wanted later, every photo is read a second time for it.

#### RM25. Video formats

The containers and codecs that both builds must play are one checked-in list, read by `pg-video`, the build script and the tests. It names versions, not only families, and it is no whitelist: what a build plays
beyond it is not refused.

- It has AV1 and ProRes, and the usual picture and sound codecs of every accepted extension, WMV, MPEG and VP8 included. At present the static build lacks at least AV1, WMA, MP2, PCM, ADPCM, AMR,
  ALAC, DTS, the MS-MPEG-4 versions, DNxHD, Cinepak and Sorenson.
- H.263 is in the static build only because other decoders bring it along. So the recipe names it itself, with its parser, and the list has it.
- Before it is final, the codecs in the library are counted by a command of `pg-driver`, the videos that failed to import among them. One found there that the shared build plays goes on the list. The catalog has the
  picture's codec only, so the sound's are read from a sample by extension and from all videos that failed, started by the user. The shared read of stage 6 opens every video anyway and stores its sound codec, so
  the full count comes then.
- A video that no decoder takes keeps its row, with the size and length its container states, and a message that names the codec. One whose sound alone can't be decoded plays without it, and
  says so. When a decoder is added, the failed ones are tried again.
- The static build decodes on the GPU too. Its recipe leaves out every hwaccel (`--disable-everything`), and its check looks only for the device type; both change. For AV1 it gets both dav1d and FFmpeg's own
  decoder, which the GPU needs.

### Writing files

#### RM55. What happens to a photo's file

The app changes, moves or deletes a photo's file only when the user asks for it.

| What the user does | What happens to the file |
|---|---|
| Cut the borders, and later crop freely or edit the picture in another way | The original is not touched. The result is a new file beside it (RM56) |
| Turn | The photo itself is turned (RM53), always without loss: its pixels where the format and the size allow that, else its orientation tag. An animated GIF or a compressed BMP can hold neither, and its turn stays in the user file |
| Rate, and later give tags, a caption, a position or names of people, or correct the date it was taken | It is written into the photo itself (RM53). There is no setting for that, since people expect such details to move with the file. What the format can't hold, such as a rating in a BMP or a video, stays in the user file |
| The same for a RAW | It goes into a small file beside it (XMP), of which only the app's own fields change. The RAW itself is never written |
| Rename | The photo gets the new name, after a preview and a yes. It can be undone |
| Move | On one drive the file only gets its new place. To another drive it is copied, the copy is flushed, read back from that drive and compared, and then the old file is deleted. Nothing goes to the Recycle Bin and nothing is asked again, since the move is what was asked for |
| Delete a photo, a duplicate or an original in a stack | It goes to the Recycle Bin (RM23), after a question |
| Import from a card or another folder | The files are copied or moved, by a setting; it copies until the user changes it. A move deletes a file on the card only once its copy was compared as above. One that the library already has counts as copied once the library's file was read and compared |
| Choose between a photo that an earlier build may have left half-written and its leftover | The chosen one takes the photo's place, and the other goes to the Recycle Bin (RM23) |

- Verdicts, fix marks, border marks, albums and corrected names of cameras are only in the app.
- Saved copies, exports, pictures from the web search, stills from videos, and whatever is made of several photos are new files, and change no photo.
- An export keeps the metadata. Its privacy option removes all of it, names of people and the position included, but for the rotation and the colours, without which the picture would look wrong.
- A corrected detail overwrites the old one in the file, the camera's date included. Only undo (RM57) brings the old one back.
- If another program changes such a detail in the file, RM19's rule for ratings is the model, and each detail gets its cases with its feature.

#### RM56. Stacks and edited versions

A cut, or later another edit of the picture, makes a new file beside the original, the edited version. It changes no byte of the original, which stays until the user asks for its deletion. The two are a stack: the grid shows the edited version,
and the original is one click away.

- **The new file** has the original's name with `-edited` behind it or, if that is taken, the next free number, and never replaces another file (RM22). It takes over the original's details and dates, so it stands at the same place in an order by date.
- **One for each photo.** A further edit makes the edited version anew from the original, with all edits so far, and swaps it in (RM53). So a JPEG is encoded again once at most. Where the left and top edges of a cut lie on the JPEG's grid of 8 or 16
  pixels it is cut without loss, and a cut is never moved to fit the grid.
- **Changed elsewhere.** An edited version that another program has changed is not replaced without a question: replace it, or keep it as a photo of its own. If the original has changed since the cut was measured on it, the cut is not made, and the
  user is told. The same holds if the photo was rejected, or its border marked as none, while the cut waited.
- **One set of data.** A rating, verdict, mark, turn or other detail given to one of the two holds for both, and what RM55 writes into a file is written into both. The rectangle of a cut turns with them. If another program has given them two different ratings, the user is asked.
- **The user file holds it** (RM54): which files belong together, the kind of the stack, and the edits with their rectangles. A file is in at most one stack, and no stack holds another. A stack holds files, not places, so moving or renaming one of them doesn't end it.
- **Where the original is hidden.** It is left out of a folder's list and count only where its edited version stands in the same folder on the same drive. So a folder that holds the photo always shows one of the two, and its count fits its list. In different folders
  each shows in its own, and a list with subfolders shows both. A rejected stack counts as one hidden photo.
- **A photo with several names** (hard links) stays one photo. Its edited version is one file too, with a name beside each name of the original. In a folder that takes no new file the original stays visible, and the app says so. If the original still shows uncut in
  some folder and the same cut is asked there, the edited version gets a name in that folder too.
- **What leads to a hidden original** leads to its stack: Reveal, the selection, the last photo of the session, and a search by the original's name (RM13). What the original waits for, such as a rating not yet written into it, shows at the edited version. The list of
  failed photos names the original itself.
- **Duplicates.** The files of a stack are never duplicates of each other. A copy of a hidden original in another place is shown together with the stack. A single file of a stack is never suggested for deletion, and a copy outside only if the stack's original is
  at least as good.
- **Undo** moves the edited version to the Recycle Bin after a question, with all its names, and the original shows again.
- **Deleting.** The app asks which: the edited version, the original or both. If the original is deleted, the edited version is an ordinary photo from then on and keeps all data.
- **If one of them is missing** (RM19), the other shows alone with all data. The stack is whole again when the file is found.
  - A missing edited version is not in the list of missing photos, since the app can make it again, unless another program had changed it. If the photo is cut again meanwhile, the new version takes its place, and the old one is a photo of its own if it turns up.
  - A missing original is always in that list. A further edit needs it, so the app says that it is missing, and offers "Locate…" (RM28) or to go on with the edited version as a photo of its own.
- The new files need about as much room as their originals, so the job asks for its room first (RM20).

#### RM57. Undo and Stop

- **Ctrl+Z** takes back the last rating or other detail, verdict, fix mark, border mark or turn, and then the one before it. It brings back exactly what was there, "never rated" included, in the file too, and shows the photo even if it had left the list. Right after a cut it
  opens that cut's undo (RM56). In a text field it takes back only the text.
- If the value was changed since by another client or program, nothing is undone, and the user is told.
- An edit of many photos at once is one step, and can be undone for a year, also after a restart. The result of a job that made edited versions offers "Undo" for all of them. One that was changed since stays, and is named.
- **"Stop"** stands at every job that writes or makes many files. The file in hand is finished, the rest is dropped, and the job says how many are done. A job that nobody stopped goes on after a restart, but for a download from the cloud, which the app then only offers (RM16).
- For the removal of a library folder, the forgetting of missing photos and a restore, the backup made before is the way back (RM20). A Locate has an undo of its own (RM28). Renamed photos get their old names back from a stored list.

#### RM53. Changing a photo

A rating or another detail, a turn, and a further edit of an edited version are written by making the whole new file beside the photo and giving it the photo's name in one step. The photo is always the old file or the new one, so no crash, power
cut or other program ever meets a mixture, and a temp is never the only whole copy.

- **Asking first.** Before anything is copied, the photo is opened as for writing and closed again. If the answer is that it may not be changed or is in use, it waits by RM12 and no copy is made. The swap alone does not ask: Windows and Linux also
  allow it through the rights of the folder, so a protected photo would be replaced (tested). Asking leaves no trace on the file. A folder that forbids new files shows it when the temp is made.
- **On Linux** nothing forbids the swap of a photo that another program has open, and what that program saves afterwards is lost (tested on ext4). So the app takes a write lease (`F_SETLEASE`) before the copy and again for the swap, which Linux gives only
  when nobody else has the file open. The app closes its own reads of the photo first, which don't count as "in use". It ignores the signal that Linux sends when another program opens the file meanwhile (`SIGIO`), since that signal else ends the app.
- **The rating in the file** is read from the opened photo before another one is written. If it is not the one last known, another program has changed it meanwhile: nothing is written, and RM19 says which one counts.
- **Before.** The temp's name, folder and drive are recorded, with the photo and the value it will hold. The new file is written under that name and flushed, and its number is recorded.
- **The swap.** The photo is opened so that nobody else can write to it. It must still be the file that was read: the same number, size, date and change time and, where there is a journal, the same number of its last
  change (RM18). Then the new file takes its name (on Windows `FileRenameInfoEx` with POSIX semantics, on Linux `rename`), and that is flushed.
- **After.** One transaction of the user file (RM54) stores the value and the photo's new number, size, date and change time, and the capture time if the write changed it, and removes the record. From stage 7 on the record is only marked as done, and is removed once the journal pass has gone past the write. If the record is gone or done already, the transaction stores nothing, so nothing is counted twice.
- **At the next start,** or when the drive is back: if the file with the recorded number has the photo's name, only the transaction was missing. If not, the temp is deleted, and the edit, which still waits, is made again. This
  comes before any scan, pass, Locate or restore judges the photo.
- The record stands in the user file, in a table of its own, apart from the edits that wait. Those are deleted with the photo; the record stays until its temp is gone, also when the photo was removed meanwhile. One photo has at most one write at a time.
- **Carried over** to the new file are the creation time, the attributes, extra streams and access rights of its own. A photo with several names (hard links) stays one photo: each name is swapped, and after a stop the rest follow.
- If something can't be carried over, such as another owner, encryption, or a name in a folder the user may not write to, the photo is not touched. A rating or turn then stays in the user file only, as for a BMP or a video, and the
  photo's line says why. A cut only needs a new file beside the photo, and is refused with the reason in a folder that takes none.
- While another program has the photo open in a way that forbids the swap, the file counts as held (RM12).
- When a cut and a turn both wait, the cut's rectangle turns with the photo, so either order cuts the same place. The app's own writes don't count as a change of the picture that a cut or turn was asked on.
- Files made on the way, ExifTool's too, are in the app's own temporary folder. The one ExifTool works on has the photo's ending, since it takes the format from it. Beside the photo there is only ever the temp, which is copied from the finished file.
- If another program swaps in a file of its own between the app's last check and the app's swap, that save is lost. That is accepted: Windows offers no supported way to close this gap.

#### RM22. Saved copies

A saved copy never replaces a file, whoever made that file. For a saved result of the image search that is all; the rest is for cropped copies.

- If the same picture is there already, it is left alone. The same picture means the same pixels, rotation and colour profile. It is looked for under the numbered names too, gaps included. Each file is decoded at
  most once in a job, the size in pixels is compared first, and the hash is kept in a table on disk. An online-only file under such a name counts as a different picture, since it can't be read.
- When only the metadata differs, such as a rating written since, the copy there is kept, and the result counts those apart.
- A different picture gets the next free number, also when two photos of one save have the same destination. A name that would be too long is shortened first. The last step is a rename that
  refuses to replace (`rename_no_replace`).
- Saved copies, edited versions and search results have the same record as RM53's temps, and what a stop leaves of them is deleted in the same way. On a drive without file numbers it is found by its path.
- A cropped copy keeps all of the photo's metadata, the position included. Only an export has the option to leave it out (RM55). The position is always removed from anything the app sends out. The exception is a crash dump, which can hold pieces of the photo that was just being read (RM52).

#### RM23. Leftover temps

From stage 1 on, temps have one form of name, new for each temp, with the catalog's ID in it: `.pg-`, the first 8 signs of that ID, a random number and `.pg-tmp`. It leaves out the photo's name, which the record holds, so it is never too long for the drive. None is imported as a photo. The app deletes its own by their record (RM53). A full scan deletes one that no record explains once it
is a day old, that of another catalog on the same drive too, since its photo is whole either way.

**A temp of an earlier build is another matter,** since those builds copied into the photo, and the temp can be the only whole copy. A full scan finds and lists them, and the user decides.

- The names are `.<name>` with `.pg-write`, `.rating.pg-write`, `.turns.pg-write`, `.rotation.pg-write` or `.cut.pg-write` after it, `.<stem>.cut-tags.<ext>`, ExifTool's
  `_exiftool_tmp` after that one, `.pg-crop` for a saved copy and `.pg-save` for a saved search result. A turn's first form has `.<number>-<number>.staged` behind `.rotation.pg-write`. A save of a search result that crashed can also have left an empty file under its final name, which is
  listed if it lies in the library.
- One with exactly its photo's bytes, compared just before, is deleted. Every other one is listed with its photo: both pictures, their dates, and whether each opens fully. The app may say
  which looks complete, but the user chooses: the leftover may be the part-written one, or the photo may have been edited since.
- The user can delete the leftover, or put it in the photo's place. Then the replaced photo is kept beside it until the user confirms the result, and goes to the Recycle Bin. Its name is recorded and ends in `.pg-kept`, not in `.pg-tmp`: no scan of any catalog
  deletes such a file or imports it, and one that no record explains is listed as a leftover.
- A leftover is never written over or deleted for a new temp, also after an early error. A photo with an unsettled leftover is not changed: an edit of it stays in the user file and waits, uncounted, and its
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
  Adobe marker and EXIF colour space, a PNG's colour chunks. Everything else is left out: other EXIF, XMP, IPTC, comments, embedded previews and data after the picture's end. The pixels are not encoded again, except
  that a TIFF is sent as a JPEG. Of a colour profile only what decides the colours stays, since it can also name the device and hold a date and free text. BMP needs the app's own code. A file that can't be cleaned is not sent, and the user is told.
- **Today's cut is removed,** button and code, since it overwrites the original and a stop in the middle leaves it damaged (SEC-086 and SEC-127, one defect). "Save cropped copies" stays. Cuts come back in stage 4 as edited versions (RM56).
- **`pg-driver` follows the app's settings,** which are in the preferences file and then in the user file. It runs a detection that they have off only when an option of the command names it. Today it turns all of them on (`Features::ALL`).
- **Preferences.** Both detections move into the user file (RM54), and the setting for writing into photos is removed (RM55). If the preferences can't be read or understood when the user file is first made, or are missing beside a catalog that has photos,
  both detections are off until the user turns them on, and one lasting message says so and why. In the file that stays, one bad field resets only itself. It is never overwritten without a copy, a save is flushed with its folder, and a preferences path that names the catalog is
  refused (SEC-029, SEC-109, SEC-112, SEC-113). Windows on two catalogs share this file and the learned numbers of reads (`drive-profiles.json`): each save reads the file again under a lock and changes only its own fields, so none takes back what the other set.
- **A hold on reading originals.** A mark in the user's catalog holds every background pass that reads originals already imported, those for thumbnails and placeholders included, until the shared read is built. The import of new and changed photos goes on. The app and `pg-driver` obey it whatever the preferences say, since missing
  preferences would else turn the thumbnail cache on and start such a pass.
- **Rights of the data folder** (RM7): who else may read it or write to it is checked at each start, and logs, crash dumps and backups are closed to others.
- **One opener** makes every SQLite connection, in tests too, and always sets the hardening of item 5. The caller says the access, and whether it attaches a file: only the rebuild and the connection that compacts
  do. What a connection is for stays its `Role`. URIs are off in it and in the build. The rebuild attaches the old file by its plain path, which is read-only only with `ENABLE_ATTACH_WRITE` off.
- **The owner's lock** (RM7) comes with the opener and before the user file. Without it a `pg-driver` or a screenshot run beside the app could delete the temp of a write in progress, or change the user file under it.
- **The generator of large made-up catalogs** (`BOUNDED_MEMORY_PLAN` 8.1).
- **The user file** (RM54), with backup and restore (RM20), as soon as the opener, the lock and the generator are there. It is first made from today's catalog, before anything in that is changed, and is so the first backup too. Ratings that came from photo files can't always be told from the user's there, so
  all are taken over. From then on edits go into it first. The catalog's present tables hold the copy, and small new ones the notes, the number copied, which photo a record belongs to, and the records whole. The user file's table of cases, with hard links, several drives, a removed folder, "Locate" and two entries that become one, is written before the code.
- **The inbox** (RM46), with its questions and offers, comes right after the user file, since every later part tells and asks through it. A short design comes first: how the inbox, the settings panel and a photo's details look and where they open (point 9), and a table that says for each fact
  in which table it stands and who clears it. RM9's change numbers come with stage 2; until then the window reads the list anew at each change.
  - What is news (point 5) holds for every message this stage adds. Today any change of a message's stored data is news, so a full drive would be told again with each change of its free space, and a dismissal ends after 30 days
    (`crates/catalog/src/inbox.rs`). An action that fails twice with the same error shows nothing the second time.
  - The inbox's own log (`crates/app/src/inbox/journal.rs`) is removed, since what was read and dismissed stands in the user file (RM54).
- **Restore in two steps.** In this part it gives their data back to the photos that the catalog knows, and the rest waits in the user file. The list of missing photos and Locate, in part 2, take care of that rest.
- **Background work stops** before a drive is full (RM20).
- **The step back** from a change that only adds tables. After a backup the app lists what would be lost, first finishes the writes that have begun, and refuses while one can't be finished. It asks what to do with turns that wait. Then it takes out
  everything the change added and puts back what it replaced: tables, triggers, rows and the version number. The older app takes any difference for damage and would build the whole catalog anew. It finds the user's present values in the tables it knows.
- The data file of reviewed versions, and the lint for the few doors (RM40).

**2. Photos and ratings.**

- **The swap** (RM53) comes first. Ratings and turns go through it. The code that copies into a photo is removed. The temps that `file_writes` and `temp_leftovers` name at that moment are of an earlier build: they become
  entries in the list of leftovers (RM23), and the code that deletes them by itself is removed ("Discard" on a kept removal, the thread at each start, and the pairing of a replaced photo).
- **Leftovers of earlier builds** (RM23) come right after the swap: until then a scan can't tell a leftover from a write in progress, and from then on an unsettled one holds its photo back. One whose photo is gone may be the only copy: it is never deleted by
  itself, and can be restored as a photo. If a photo may be half-written and no temp matches, it becomes an entry in the list. The move to the Recycle Bin is built here, for leftovers and for kept catalog files.
- **"Stop"** (RM57) stands at the job of saved copies, and at the writing of the ratings and turns that the user has said yes to (RM54). Those not written then stay in the app.
- **What became of a photo** (RM19) is one piece of code that scans, passes, writes and a restore call from now on, with the lookup of a file by its reference. RM17 and RM19's rule for ratings hold with it. Its cases are tried on real files first,
  and the 0.9 for previews that are alike is measured again with the app's own previews.
- **Drive and number** (RM47) are checked in scans, wherever an original is opened, in the recovery of writes and in a restore. Today only the path counts. On Windows a waiting rating can be written into a photo that
  took another's name before the next scan. On Linux, where scans enter mounted drives, photos of a drive that is away are marked missing, and a file on another drive can take over a photo's entry.
- **Locate** (RM28) with its undo, and the list of missing photos with "Forget these photos…" (RM21). The code that moves a folder (`move_folder`) runs without end when the new place is one of the folder's own parents (`STARTUP_PLAN` 2.4). That is
  repaired first, since Locate and later the journal call it too.
- **A stopped pairing** marks nothing missing, and the walk counts as not finished, so it is run again (`BOUNDED_MEMORY_PLAN` 3.1.8).
- **Newer saves.** Nothing is copied into a photo after a crash any more, so a newer save by another program is never destroyed (SEC-074). The edit that waits is made again from what is there.
- **A photo moved after a crash in mid-write** is recorded as moved. Its temp is found by its number, also when its folder was renamed, and on ext4 by its name in the recorded folder.
- **Waiting writes.** RM12's list of waits is built here, first for the writes, with every cause that holds one back. It replaces the parked folders and the count of five tries, after which today's app gives a rating up within about half a minute, also
  when the photo was only open in an editor. The reads keep their own tables until stage 6. Ratings and turns that are not in
  their files when this part arrives, because today's app gave them up or its setting kept them out, are asked about once, in the words of RM54.
- **Writes that never happen.** A passing ExifTool failure is tried again, and does not turn a rotation into one kept only in the catalog (SEC-077). A long file name does not stop a write
  (SEC-076). A saved copy shows the photo as the app does (SEC-087).
- **Copies.** One helper writes every temp and replaces every file. It makes the temp new, never through an existing file (SEC-064, SEC-065), flushes it before the rename (SEC-032, SEC-084),
  and leaves no partial file after a failure (SEC-075, SEC-110). A copy never lands inside the library through a linked folder (SEC-079, SEC-083), which can replace an original today: the
  target folder is opened without following links, checked by that handle to be where it should, and held open until the rename is done, since a path that was only checked can lead elsewhere a moment later.
- **Cropped copies** never replace a file (RM22, SEC-037). A compressed BMP is saved without the ExifTool step, since ExifTool can't write BMP files.
- **The close.** The window closes only when the user's edits are stored, or the user says to close anyway. When Windows ends the session, the app asks it to wait for as long as Windows
  allows.
- **Decoder crashes and hangs** end only a helper process (RM26), which is the first program beside `gallery.exe`. With it come the program behind `cargo run`, the run folder, the fingerprint, and the helper's lines in the checks (RM49). Designed first:
  how the build profile, the features and the command line are passed on, how an editor's start button uses it, and what `pg-driver` does. How long a start takes with nothing changed is measured in the real app. RM42's test can follow.
  Once the helpers are there, the app's own threads are no longer lowered in priority (`crates/platform/src/priority.rs`: the import's readers and workers, and the pairing). The helpers get a low one instead (RM50).

**3. The catalog.**

- **A damaged catalog is never replaced by an empty one.** Not for a corrupt page, a row the new tables refuse, a file that is no longer a database, path rules that can't be read, or a refused
  attach (SEC-092, SEC-094). One window says what is wrong, that ratings and marks are safe in the user file, and gives the choices: try again, repair, make the catalog again from the drives, choose another, quit. Each says what it keeps
  and how long it takes. A catalog that is missing beside a user file, a backup or a kept file is asked about in the same way, not made new. The old file is always kept, under a new name and not as a copy, which would need its room twice. Damage found while the app runs is an entry in the inbox with the same choices. The texts that tell the user to rename a backup are removed.
- **The repair of a damaged catalog** (`BOUNDED_MEMORY_PLAN` 2.2.7) leaves out what it can't read, lists it, and goes on without asking. That is another case than a migration, which leaves nothing out without
  asking (RM10a). It saves what takes days to make again, such as the hashes. The user's data doesn't depend on it, but if the user file is missing or damaged too, every record whose own row can be read is taken from the catalog's copy.
  It changes nothing in the damaged file, writes a new one, and goes page by page with SQLite's recovery extension, which also makes a damaged header anew. The plan's way by row numbers would drop everything below one damaged inner page, though its own pages are sound.
- **Removing a library folder** follows RM21, and the logs its last paragraph. The one line that has marks (`pair.rs`) loses them.
- **The health panel** (`LIBRARY_FEATURES_PLAN` 10.2): the check of the catalog when asked or offered (RM48), the kept files, and the newest backup. All background writes pause during the check, and ratings go on.
- **A full thumbnail cache** gives no message any more (RM33). Today's text gives the number of thumbnails made as the number not made (`notice.rs`, `CacheFull`; `text.ftl`).
- **The library panel** shows each folder's last scan, and its text no longer reads as if new photos were noticed. Of step 7 of `MOUNT_POINTS_PLAN` it gets what is not built: the state of each library folder (there, its drive is away, the folder is gone while its
  drive is there, or another drive is in its place) with its words, and that a folder in one of the last three gets no background work. The state is a field of the folder's row in the list's model, not a list beside it, so `FOCUS_LEDGER` 5.3.5 is part of this. For another drive in its place there is "Locate…" (RM28)
  instead of the plan's "Use this disk".
- **Opening.** A relative `PG_HOME`, `PG_CATALOG_DIR` or `PG_PREFS` is refused (SEC-028). Nothing is written to a file before it is known to be this app's catalog, of a version it knows
  (SEC-020). One bad row is skipped and reported, and does not fail a whole list (SEC-021): the message says that the photo isn't shown, that its file is untouched, and that a scan makes the row again; its rating comes from the user file.
  No rename in a rebuild or backup replaces a file (SEC-091). The copy before a migration is always made anew, and one left from an earlier migration is not used in its place (SEC-090).
- **SQLite's temporary files** are on the catalog's drive. The check of the room before the catalog is compacted asks for that drive, no longer for the system's, and connections opened before any catalog are
  covered too.
- **Two drives with one serial** are told apart (RM44). At present they are merged into one on Windows. What a clone does to the serial, to the GUID path and to the disk's own number is tested first, on two scratch volumes. On Linux a drive
  whose UUID neither the kernel nor udev gives is refused with the reason (SEC-132).

**4. Damaged and crafted files.**

- **Temps.** By a record (RM53) only a regular file is ever deleted whose name has the app's form with this catalog's ID and, once a number is recorded, that number (item 2, SEC-015). Nothing is ever copied from one.
- **Names.** A name from the catalog that no folder listing could have given makes the row a damaged one, and it is reported (SEC-016). Names that Windows reserves, such as `aux.jpg`, are allowed, though item 2 of the fix list refuses them: they can stand on a drive, and the app opens exactly the name. A scan opens folders without following links, and checks each name and file
  type (SEC-001, SEC-002, SEC-003, SEC-005). Before a write, the opened file is checked to be the catalog's, by its file reference too (SEC-128). If another file stands there, RM19 settles
  that name and the write goes on. Only a write that fails the check of its name or file type waits, uncounted, until the next listing of the folder.
- **Rebuild.** It carries only real tables, checks the old file first, and carries the row counters: only one near the greatest value, or one that can't be read, is lowered, with a new catalog ID (RM8). SQLite
  modules that nothing uses are left out of the fork's build, but not the one that reads single pages (`SQLITE_ENABLE_DBPAGE_VTAB`), which the repair needs.
- **Videos.** A video can't make FFmpeg open another file (item 4). In `pg-video` the callback that opens further inputs refuses. The player is Qt's own FFmpeg, so it is limited by
  `QT_FFMPEG_PROTOCOL_WHITELIST`, whose value must neither contain `file` nor be empty, and the app hands over an open device. An option that FFmpeg did not take is an error, and a stop interrupts a slow probe.
- **Formats** (RM25). Its list replaces item 4's, which would refuse WMV, MPEG and VP8. The static app plays videos in this stage. After that it is built and tested automatically whenever Qt, FFmpeg or the video
  player changes, and at every release, by a job of its own on the Windows machines that CI uses. Those have no graphics card, so decoding on the GPU is tried by hand on the owner's computer.
- **Sizes.** A size that a file declares is checked against its format's limit before memory is taken, and memory that can't be had is an error, not the end of the app (item 1, SEC-012). The same holds for
  `read_keep_times`, which reads a whole file (SEC-014). This is no memory cap (RM45). Arithmetic on such sizes is checked in borders, the PNG grid, GIF frames and a video's frame times (item 12, SEC-013).
- **The files of an image search's results** go to the app's scratch folder, and only the grid's pictures stay in memory. They are deleted when the search closes, and at the next start after a crash. At present every file is kept whole, up to 100 MiB each (SEC-058, 061 and 121, one defect).
- **Listings.** A folder listing is checked against its buffer (item 6).
- **QML and text.** Numbers from QML are checked where they enter (item 9). Text from outside is shown as plain text, without control or direction-changing characters (item 10).
- **ExifTool** is found by its full path, not by name (SEC-080, SEC-134), and gets a helper's rights (RM26). Its answers are parsed as JSON, and an overlong line is an error (item 11).
- **Fuzzing and address checks** of [NIGHTLY_AND_BUILD_FLAGS_PLAN](plans/NIGHTLY_AND_BUILD_FLAGS_PLAN.md) run from now on, the fuzz targets by RM40.

**5. Cloud files** (RM16, RM24). First a probe, on photos the user picks for it, since two measurements disagree:

- what the app sees for an online-only file and folder, and for a local file with extended attributes, which shares a bit with them;
- whether listing such a folder, or opening such a file without reading it, downloads anything, and how a listing that is only partial can be told;
- how the pieces and the cancel of a download behave.

Then the rest.

**6. The review's findings.** About 95 defects are open, duplicates not counted. Those that threaten a photo, a rating or the catalog are in parts 1 to 4. Five ask for a memory cap and are refused by RM45: SEC-006; 007; 033
with 049; 069; and 111. The rest, mostly tools and measuring code, become rows of `OPEN_ITEMS`, each only after a look at the code, since about 25 findings are fixed already. The review kept no list of the files it read, so RM40's reviews start from the present code. Then the review is deleted.
The fix list follows at the end of stage 2, which needs its items 7, 8 and 13.

**Test tools.** Each is built in the first stage that needs it:

| Tool | Stage |
|---|---|
| A kill at a named step, in a child process, for each step of a write, migration, removal, scan batch and the search file | 1 |
| One fake drive for the walk, the passes and the writes, through one place in the code that opens, identifies, flushes and asks for room: goes away and returns, changes its serial, gives a chosen error, hangs, holds a file, marks files online-only, reports its file system and room | 1 |
| A power cut: a file layer that loses or reorders whatever was not flushed, for the swap, the user file, every migration and the search file. Ending the program doesn't show a missing flush, since Windows keeps what was written | 1 |
| A clock that the test sets. SQL that asks for the time itself is given it instead, or the test's clock would not reach it | 1 |
| The end of a Windows session, sent to the app by the test, and a Recycle Bin that refuses a file or is full | 1 |
| Real online-only files through Windows' Cloud Filter interface; whether that works in CI is tried | 1 |
| The made-up catalog, one folder of 10 million photos included, since the largest real one has 9,159,781 | 1, before the first conversion |
| A scratch volume on a virtual disk that only a test can make the app accept, and a recipe that runs the elevated tests | 1, for two drives with one serial |
| A folder on NTFS that tells case apart | 2 |
| A second client without a window | 5 |
| A false Sentry server that accepts, refuses, asks to wait or breaks off | 5 |
| The time to open photos while the import, a scan or the shared read works on the same hard disk. It needs a real one, F: or G: | 6 |
| Virtual drives of chosen contents, and a list of what is on them made without the app | 7 |
| A walk that compares every file with the catalog, for the MFT read and the journal pass | 7 |

**Done when**, in tests:

*Writes*

- nothing in the app, in `pg-driver` or in a request cuts an original any more;
- the app is killed at each step of a rating, a turn and a crop, asked but not begun included. The photo is whole at each of them, and what was asked is made exactly once, still waits, or its
  refusal is told. No temp and no part of a cropped copy is left, and the result says which copies were not made. The flushes before and after each swap are seen to be called;
- "Stop" after 50 of 10,000 cropped copies leaves 50 and drops the rest, after a restart too, and says so;
- a program that reads a photo again and again while it is rated and turned always gets a whole picture;
- after a swap the photo has its creation time, attributes, extra streams, access rights and every name it had, and in the catalog it is the same photo with its new number. One with another owner, an encrypted one, and one
  with a name in a folder that can't be written to are not touched, and the reason is shown;
- a photo that another program has open waits and is then written, and another program's save between a crash and the next start is kept. Of 20 such photos in one folder, one of which stays open, the other 19 are written. On Linux no save of the other
  program is lost, the app goes on when a program opens the photo during the lease, and its own reads don't count as "in use";
- a read-only photo, one whose rights forbid writing, and one in a folder that forbids new files are left as they are, on Windows and on Linux, no copy is made, and they can still be read and imported;
- each cause in RM12's table that holds back writing ends as the table says, also after a restart. An edit given anew to a photo with an old error is tried at once. With ExifTool broken by the test, 1,000 waiting ratings give one message, none is marked as
  failed, and all are written once it works again and the user asks;
- a write whose temp name is taken by a file or a link touches neither, and no write touches a leftover of an earlier build;
- a write for a missing, held or online-only photo is made once the photo can be written, and no turn is lost. A long name and an ExifTool failure that passes stop none;
- ratings and turns that are not in their files when stage 1 reaches the catalog, after an older user file or after a restore are written only once the user has said yes, and stay in the app with either answer, and also after "Stop" halfway;
- a rating given just before the close is there afterwards, and so is one given before Windows ends the session;
- cropped copies are saved twice into one folder, with ratings changed between: no file there changes and none is added; with changed borders, or two photos with one destination, the new copies stand beside the old. A
  compressed BMP is saved, and a copy saved through a linked folder into the library is refused;
- a temp of the new form without a record is deleted by a full scan once it is a day old. A leftover under each name of RM23's list is found by a full scan and not imported: one equal to its photo is deleted, and a part-written one, one beside an edited photo and one without its photo are listed and
  kept. A replaced photo that waits for the user's yes is still there after a full scan of this catalog and of another one, also when the user file was lost. A file larger than the Recycle Bin is not deleted without a question.

*A photo and its data.* A table of results is written in stage 1's plan before the code, for each row and rule of RM19 and each point of RM28. Among them:

- a photo with a rating, a verdict, a fix mark and a turn is saved over by another program, and one is on a drive that was renumbered and then located, through a real library folder; the import runs and the user rates
  during the walk. Afterwards each photo has one row, with the new rating and the old verdict and fix mark. The one on the renumbered drive keeps its turn. For the one saved over with another picture the turn is not
  made, and the user is told;
- a rated photo keeps its rating in each way that programs save: in place; a temp renamed over it; `ReplaceFile`; a backup by renaming; deleted and written again; each with the creation time kept and changed;
- another photo that comes to a rejected photo's name, from a new card, by a renumbering, or as a file without capture time and preview, is never rejected. A rejected photo that is only saved again stays rejected. A folder that is renamed or
  moved, a library folder too, marks none of its photos missing;
- each row of RM47's table, for a view, a background pass, a rating that waits and a write that a stop cut short: a mounted drive away; another one in its place with the same names, sizes and times; one removed during a scan
  and during a write; and a program that saves with a backup file. No photo gets another's data, and no file of another photo is written;
- a drive is copied to another so that the file numbers overlap, and is then located: every photo keeps its own rating;
- an older image is put back over a drive with newer rated photos, and new files get the references of the lost ones: none takes over a rating, and the lost photos are in the list of missing ones. A photo of which only the creation time was changed stays the same;
- a photo is rated in the app while its drive is away, and rated differently on another computer. When the drive is back, nothing is written before the user has chosen;
- a pairing is stopped at any point, then the import runs, then the scan again: every photo moved on its drive or saved over keeps its rating;
- "Locate" at a photo, a folder, a library folder and a drive shows its counts first and goes on after a stop: a folder moved to another drive, located before and after its new place was imported; one with files that
  differ; a photo rated at both places. An identical copy gets nothing by itself, and two rows parted earlier are listed and joined only by the user. "Undo this Locate" brings back every place and value
  from before, parts what was joined, and keeps what was rated since;
- the counts and the answers before a library folder is removed are right. With the app killed at any batch its data is gone, a photo also in another library folder keeps everything, and the folder added again has new
  photos. With the unticked choice taken, the data is gone from each backup, and a backup disk that was away is done when it is back. Photos that were moved
  to another library folder just before keep their data, without a scan between. "Forget these photos…" asks with the counts and makes its backup, and a restore brings the data back;
- a photo that is moved, or whose folder is renamed, after a crash in mid-write is recorded as moved, and its write is finished at its new place. A folder that is swapped for a link during a scan leads nowhere else;
- a log holds no rating and no mark: one session is run twice with other ratings and marks, and the two logs differ only in times and running numbers. A log is deleted after 90 days, that of a run still going included, file by file.

*The catalog and backups*

- a second process, an older build included, is refused the catalog, and the holder is named, one that is frozen and one of another Windows user too. On Linux it is refused also after the lock file was deleted. After a crash the catalog is free while a program that
  the app started still runs. A catalog on a network drive is refused with the reason;
- a build refuses to convert an unmarked catalog or to make one with another layout anew, and after the step back from each part the catalog has exactly the layout of the build before it, which opens it without building anything anew, with every rating, verdict, mark and turn;
- a data folder that others can read or write is told, and once closed no other Windows user reads a rating, a log, a crash dump or a backup in it;
- with missing or damaged preferences no background pass reads a photo already imported into a catalog that has the hold, in the app and in `pg-driver`;
- a catalog with a damaged header or a refused row, and one with known pages damaged, leaf and inner, of `files`, `links` and the rating tables, is not replaced by an empty one, and after each choice every rating,
  verdict, mark and turn is there. The same damage with the user file missing too keeps every record whose own row can be read, and lists the rest. A catalog missing beside a user file or a backup is asked about;
- random lives of a made-up library, with edits, scans, moves, copies, saves by other programs, the app's own writes, folders renamed and removed, "Locate", hard links and several drives, with the app killed, the power cut, the
  catalog lost or the user file lost at any point, or an older state of either put back, also one that was used elsewhere meanwhile, end with each photo's last rating and marks at that photo, in the list of missing photos or set aside, and never nowhere. At another picture
  stands no rejection at all, and a rating only where RM19 says that nothing tells. With any one of RM54's rules for the catalog's copy or RM19's rules switched off, the test fails;
- the user file is made from today's catalog with every rating, verdict, mark, waiting write, view and folder of it. One removed beside a catalog holds all writes and detections until the user confirms, and is then made again. So does an older one put in its place, whose old writes are never made, and a start
  without a change leaves the file as it was. A folder with both files put back from a copy, and another catalog that the user chose, write nothing into photos before the user has answered. A build refuses a newer user file, writes nothing into it, puts it aside and offers the backup from before the change. A value that a scan changed by rule can be put back;
- a relative path, a foreign file and an old copy are refused as "Opening" says, one bad row fails no list, and no rename in a rebuild or backup replaces a file;
- a backup is restored with every rating, verdict and mark, the turns that RM20 allows, and every saved view, folder and setting, also into an empty catalog whose photos are scanned afterwards. The
  detections come on only if the user confirms them. A turn written into its file since the backup is not made twice, a rating changed or cleared in the app does not go back to the file's, a restore killed at any step
  goes on, and it can be undone. A restore of one folder, or of what is gone, changes nothing else, and the counts shown beforehand are right. One asked in the middle of a removal ends it, and nothing is deleted afterwards. A backup with a changed
  byte is refused before anything changes, and an empty app finds the backups on a connected drive;
- over a made-up year, with some data changed each day, 7, 4 and 12 backups are kept beside the hourly one and those that don't count; one that can't be read back does not count; a rating gone without an edit or a rule gives the
  question, and no older backup is deleted until it is answered. One cleared by the user, by another program or by a rule gives none. The backup made for a removal is still there after that year, also if nothing had changed since the daily one, and an
  empty start, or a test copy with the same folder, deletes none of the backups that were there;
- a job that would fill the drive stops first and says so, and goes on by itself when there is room;
- preferences that don't parse, or are missing beside a catalog with photos, when the user file is first made leave both detections off, at the next start too, and the file is kept; and `pg-driver` runs no detection that the settings have off, unless told to;
- the health panel shows the kept files and the newest backup, and its check finds a damaged page. During the check no background write runs, and a rating is stored;
- after a power cut, an end of the app without a close, and a clean close, the check of the catalog is offered in the first case and not in the others (RM48);
- a second place for backups on the same disk is told as such, one that is away is caught up on when it is back, and one 30 days behind is told;
- a rebuild leaves out a view that poses as a table, and no ID it gives out was given before. Path rules that can't be read, and an attach that Windows refuses, leave the old catalog in place;
- a full thumbnail cache gives no message. The library panel shows each state of a library folder in its words. SQLite's temporary files lie on the catalog's drive, whose room is the one that is checked;
- a drive that stays full is told once while its free space changes, and "no backup succeeds" can be marked as read and not dismissed. A rating that can't be saved is told each time;
- a photo that may be damaged stands above an open question, and both stay after "Clear all" and when the inbox is full of other entries. "Delete all" on 12 leftover copies leaves alone the 5 that were found after the list was shown, and
  one of the 12 that changed since;
- random lives of the inbox, with failures, recoveries, late answers from two windows, removed folders, changed clocks, restarts, power cuts and a catalog made again: no cause that holds is missing from the list, no news is lost, each number is
  right, and what is gone is not listed.

*Files from outside*

- a file that crashes the decoder and one that hangs it, forced by a test, end their helper only, in every use that RM26 names: the import goes on, both are skipped at the next start, and a decoder that crashes on every
  file stops the job with no file marked. A helper can reach no network and no file of the user's, the library's or the app's that it wasn't handed, can't change the one it has, its dates and attributes included, ends with its parent, and leaves no report with
  Windows. Where it can't be started with these rights, decoding stops with the message;
- a helper that crashes can say so on the connection it has, with its reduced rights (RM52). The dump itself comes with stage 5;
- after a change to the helper alone, `cargo run` builds it and the window uses it, also while an old window is still open. `cargo check` builds no finished program;
- a helper with another fingerprint gets no file: decoding stops with the message, no photo is marked, and a rating is still stored. A helper made to depend on catalog or network code fails the checks;
- the bytes the reverse image search sends, for each format, hold no position or other detail, keep the rotation, decode to the same pixels, except a TIFF, which is sent as a JPEG, and show the same colours;
- a catalog row with a bad name is refused by every writer and deleter and reported, and one with a foreign temp path makes no file be opened, written or deleted that doesn't have the app's form of name;
- a size declared beyond its format's limit, memory that can't be had, or a size that overflows in borders, the PNG grid, GIF frames or frame times, is an error. Text from outside is shown without markup and control characters, and can't change the direction of
  the text around it;
- a folder listing that points outside its buffer, a number from QML outside its range and an overlong line from ExifTool are errors, and an `exiftool` earlier on the search path is not started;
- a video that names a second file opens it neither in `pg-video` nor in the player. A sample of every format on the list gives a poster and hands over its sound, in the shared build and in the static one, which also
  decodes on the GPU. Samples are made up: with FFmpeg, and those it can't write (WMV3, VC-1, WMA Pro, Lossless and Voice) with Windows' own encoders. Where neither can write a format, such as Sorenson 3 and MS-MPEG-4 v1, they are kept files that may be redistributed, never the user's;
- no content of an online-only file is read or written, a local one in the same folder is imported, and a known photo that goes online-only keeps its row, rating and thumbnail, also when the thumbnail cache is full or
  starts over. Stepping through a folder of them in the viewer downloads nothing, and a download that is cancelled leaves the photo online-only. Once by hand with a real cloud folder;
- two connected drives with one serial are neither read nor written until the user says which one is the library's. The one refused is refused also when it is connected alone, and the answer can be changed. On Linux a drive without a UUID is refused with the reason;
- an image search with 100 large results holds only the grid's pictures in memory, and leaves no file behind, after a crash not beyond the next start;
- a stop ends the slow probe of a video. A saved copy looks as the app shows its photo;
- the fuzz targets and the address checks have run on the finished stage, and what they found is fixed;
- a helper that a test makes falsify every file after its first changes no photo: the comparison finds it, for a turn and a rating;
- `clippy.toml` refuses a SQLite connection opened anywhere but in the opener, and `just lint` a write, a delete, a network call and a change of a thread's priority outside the named modules;
- with all processor cores kept busy by the test and an import running, no step of the window waits noticeably longer than without the import.

And RM40's reviews are made: of the old code before each part is rewritten, of the helper processes before their first use, of each part before it reaches the user's catalog, and of all that changed.

## Stage 2. Foundations

Plans: [GUI_THREAD_PLAN](plans/GUI_THREAD_PLAN.md), to be rewritten before step 5, except its Shutdown section; [FIRST_IMPORT_FOLLOWUPS_PLAN](plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md);
[LANGUAGES](plans/LANGUAGES.md) phase 5, the list of the app's errors; [VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phases 0 to 4 and 6, and the checked numbers and IDs of 7, but for the fuzz targets of stage 1 and the photos' time zone, which needs a read of every file (stage 6);
[IMAGE_SIZE_PLAN](plans/IMAGE_SIZE_PLAN.md) parts A to C; [TYPE_MISMATCH_VALIDATION](plans/TYPE_MISMATCH_VALIDATION.md) 4 and 5; [LIVE_SCAN_VIEW_PLAN](plans/LIVE_SCAN_VIEW_PLAN.md) step 1;
[NTFS_MFT_SCAN_PLAN](plans/NTFS_MFT_SCAN_PLAN.md) 1.15 and 1.16; [IMPORT_FAILURES_PLAN](plans/IMPORT_FAILURES_PLAN.md) 5.1; [STARTUP_PLAN](plans/STARTUP_PLAN.md) 7.1 to 7.3, 7.5, 8.2 and 8.4;
[BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md), its rows [listed below](#where-the-rows-of-two-shared-plans-go).

1. **The migration that builds a new file** (RM10a), before any change to a large table. What the owner's lock makes needless (RM7) is removed.
2. **One scan design**, before any of its tables. Stages 6 and 7 build on it, and add no other scan table. It settles:
   - the record that the walk, the MFT read and the journal pass all hand over (L12), hard links and followed links included;
   - the scan's state in the catalog (RM27): what was finished, not found and skipped, how far the pairing is, where a resume starts, and the state of a first scan. It is in the catalog, not in temporary tables of one connection. The table `bulk_walks` that `BOUNDED_MEMORY_PLAN` 2.1.23 plans belongs to the import (stage 6) and not to this;
   - a row and a state for every folder, with the due time of one that could not be read, and two rows for two folders that differ only by case (RM30). For that `folders` is made again, the merged folders and the keys
     below them too, with their three rules of uniqueness: `mfolders.key`, `folders(parent_id, name_key)` and `folders_path_key`. `links` need no rewrite if the IDs of the folders and of the merged folders stay;
     The first conversion makes this table and gives it a row for every folder that has photos; the ones without get theirs when stage 6's walk stores them;
   - the journal position, for each library folder on each volume it spans: when it is taken, what makes it valid, and what a resumed or partial walk does with it. With it go the two marks "followed since" and
     "complete since" (RM18), and a drive's last full scan;
   - what the journal pass has still to do, stored together with the position, and the numbers of the closing records that the app set itself (RM43);
   - for each drive its limit for the MFT read, the version of the app whose read failed there (RM51), and how far "Read all files again" is (RM18);
   - when a resume is refused (another drive or library folder, other access rights, another build's scan version; for the journal pass also another journal or a lost position), and what it can't notice where there is
     no journal;
   - how the app's own writes are told apart: by RM53's record. From stage 7 on it stays until the journal pass has gone past it, with NTFS's number of the write (`FSCTL_WRITE_USN_CLOSE_RECORD`, which needs no elevation);
   - which of these a catalog rebuild carries.

   Then come the tables and step 1 of `LIVE_SCAN_VIEW_PLAN`: the batch asks the disk before its transaction. The list of file systems on Linux, removable drives such as USB sticks and memory cards, which today's code refuses, also as targets of links, and what a folder shows that no longer
   passes (RM44), come here too.
3. **Types before messages.** The local time of past dates and unknown video length come first (items 7 and 8, with 13, and `TYPE_MISMATCH_VALIDATION` 4 and 5), since they change stored values and the date sort's key.
   Then `VALUE_PROVENANCE_PLAN` with `IMAGE_SIZE_PLAN`, and RM8's names. Until stage 4 one marked place turns an unknown size into the present layout's square. The app's own errors get types: a message carries codes and
   values, never worded text, and a stored failure gets a column for its code. What Windows, ExifTool or FFmpeg said is kept as recorded, as a value beside the code.
   With the codes RM46's point 5 holds for every message. A lasting problem now kept as a single event, such as a thumbnail cache that is off, becomes a lasting message; each kind of event is looked at for this.
   A failure stored before has no code until its file is tried again (stage 6).
4. **The close:** C10, `STARTUP_PLAN` 7.2, 8.2 and 8.4, and O23. Every owner of background work is asked to stop at once, against one deadline of 5 s after the window has gone. Today's writers stop after all of them, and
   step 8 adds the new one to the same deadline. A statement that can't be split (RM6) is broken off and stays owed. A write into a photo that hasn't come to its swap is given up, and its edit waits. Then what is left of the write-ahead log is copied, until that deadline at most (RM6), every file beside the catalog is closed, and the owner's lock is released. If a
   thread hangs, or the drive is still writing, the process ends anyway, and the lock goes with it. The status rows (`STARTUP_PLAN` 7.1) come with it.
5. **Nothing a transaction needs is on its connection:** C4, with RM27's finished folders in place of its runs of IDs, which covers C8 and C15; C5 with the durable list of thumbnails to forget; and the temporary table of a
   moved folder.
6. **Every write is declared and bounded:** C14 with a time bound, W14, X3, the writes that bypass the queue, and those that RM6 lists as growing. First the saved log of run `20261214-010811-203-37980` is read, in
   `D:\PhotoGallery\dev\runs`, to see which transaction made rounds fail with "database is locked". If it does not name the transaction, the case is made again on a made-up library. G1's histograms are built here with
   O2, O11, O14 and O27, since the target below can't be measured without them.
7. **The reads** (RM6): each gets its name and its limit (`BOUNDED_MEMORY_PLAN` 1.2.8 with 8.3.6). The thumbnail cache's cleanup at each start, which goes through all photo numbers in one read of 1 to 5 minutes (`crates/catalog/src/work.rs:155`), is
   split into ranges, and so is every other read that the limit finds. Two things stay for the list's readers (LD23) until the old list is removed in stage 4: the commit that each start makes, and one connection open for the life of
   the process.
8. **The writer** (RM6), which is `BOUNDED_MEMORY_PLAN`'s edit worker (7.15.2). The library's start leaves the thread that stores ratings (`STARTUP_PLAN` 7.3). It copies from
   the user file, which stage 1 made (RM54) and which answers C13. It also copies the write-ahead log, with C7 and O21, and every other place that does so today stops. The revision (RM9) comes with it. Steps 5 to 8 are one design, which also says what becomes of today's queue
   for writes (`crates/catalog/src/transaction.rs`) and of the window's own worker (`crates/desktop-core/src/worker.rs`).
9. **No index is left out of a first scan any more** (RM27). The table of owed indexes, its gates and the waits for it are removed, so C6, C11, D13 and `STARTUP_PLAN` 7.4 have nothing left to do. Compacting becomes an
   action (7.5) and writes a new file (RM6).
10. **The window's side,** parts 4 to 6 of `GUI_THREAD_PLAN`: the messages between window and catalog, by the contract that is written before step 5; an edit shows at once in the window that made it, and as waiting until it is stored in the user file; the file work still on the window's thread moves off it; and a blocking
    call from that thread is refused. Each has a test. The desktop asks and is answered by messages, and stage 5 carries the same messages between processes.
    Every answer carries the revision it was read at. Ctrl+Z (RM57) comes with it.
11. **Page checksums** (RM48): the add-on is tested, then built into the SQLite fork and the one opener. The user file is written anew with them here, and the catalog in step 12. The app takes its error for damage (`crates/dbfile/src/judge.rs` knows only SQLite's two others), and the repair reads
    without the check.
12. **The first conversion** of the user's catalog. It gives every page its checksum, and every table its checks and `STRICT` (RM10a). The checks are written from the tables of that time and tried on a made-up catalog of today's layout first, since the list in
    phase 5 of `VALUE_PROVENANCE_PLAN` would refuse good rows: it knows neither `scan-folders` nor `pending = 2`. It stores the file references with the drive's place in front (RM8). The list of open work (RM33), here only the import's, replaces `files_to_import`, and
    `files_present_order` is removed. The conversion also finishes the removals that an older build left half done, with their files hidden (`adopt_hidden_folders`), and the code for that is then deleted. These stored values change, and no others: the file references; a size or a video's length that is unknown, a length of 0 included; dates of old videos, made anew from
    `taken_utc`; and the error texts in `analysis`, `file_failures`, `file_writes` and `folder_failures`, which become a recorded text without a code. No copy of the catalog is needed for a trial, since the conversion builds a new file, compares it, and swaps only then.

**Done when**

- the opener gives a connection that can write only to the writer and the preparation, and on any other a write fails, and so does copying the log;
- during a scan and during an import, on a made-up library on a hard disk with a catalog of the user's size, 99% of at least 1,000 ratings are on disk in the user file within 150 ms of being asked, also
  while the catalog is compacted, and 99% show in filters and counts within half a second, but for the statements RM6 names and compacting. It is measured with the catalog on an SSD, and once with it on a hard disk. These are test
  targets: a slower rating is still saved and causes no error. If one is missed, the cause is looked for, or the owner accepts another figure;
- the log starts over with eight short reads at once, with overlapping reads of 2 s, and again after a read that blocked it for a minute has ended. A read that is never ended is recorded by name, and the import goes on. No read of the app is
  open for more than 2 s on a catalog of the user's size, but for those RM6 names;
- the app is killed, and a virtual computer switched off, in the middle of a copy of the log and at each step of compacting. No catalog is damaged and nothing accepted is lost, page checksums included;
- on folders of 1,000 and of 1 million photos no transaction passes its bound in rows, and 99% stay in their bound in time, but for the statements RM6 names. Under a stream of edits each class of writes is still served;
- during a rescan, a new file is in the list when its folder is opened again, before the scan ends;
- a first scan into an empty catalog, a later one, and each of them killed at any step end with the same tables and indexes. After each step exactly the photos that owe work and don't wait are in the list of open work, and the import of what
  was found can begin after a stop. Going through all photos comes in the order of the drive's table;
- `Photos` and `photos` in one folder are two entries whose photos all open, also when a piece of a large listing ends between them; a folder renamed only in case, or deleted and made again in another
  case, stays one entry; and `a.jpg` and `A.jpg` are two photos, also in an ordinary folder;
- a folder on a USB stick with NTFS is added and scanned, one on a drive that RM44 does not allow is refused with the reason, and one added earlier says why it isn't scanned, with none of its photos marked missing;
- a migration killed at any step goes on at the next start, and its result has the layout of a new catalog and every fact of the old one. A row that breaks a check is repaired, or listed and after asking set apart in a
  file, and the old catalog stays. Going back gives the older app every present rating and mark;
- a bit changed inside a stored value is found when its page is read by a list, and in the user file at the next start and before the next backup. The user is told, the user file is made anew from the catalog's copy, and no older
  backup is deleted. The repair of the catalog keeps everything else on that page (RM48);
- the app is killed with edits that the catalog has not copied. At the next start each is seen in the first list, and a turn is made once. An edit is refused only for one of RM54's causes, each of which is tried, and each refusal
  is told. A photo rated 3, written by the app and at once rated 4 has a 4;
- a backup, a restore and the removal of a folder, each asked while the catalog has edits to copy, count and keep them. A record that crashes the copying twice is left out and told, and all others arrive;
- a write that still waits can be withdrawn, and an edit on a full drive is told at once, with the old value shown again;
- Ctrl+Z brings back exactly what was there for a rating, a verdict, a mark and a turn, "never rated" included, in the file too, and shows a photo that had left the list. It changes nothing when another client or program changed the value since, and
  says so. In a text field it takes back only the text;
- a panic in one write gives its own caller the error, stores nothing of it, and leaves the next one working;
- with a write held for 60 s by the test, no round fails because it waited its turn;
- a dismissed cause stays dismissed when more files fail for it, after a restart, after 31 days by the test's clock, after a Retry that fails again, and when its drive was away. The same reason in another library folder is
  news, and so is another reason. One damaged photo that two steps meet is one entry. The entry of a detection disappears when the detection is turned off (RM46);
- the close ends within 5 s after the window has gone, with every accepted edit stored, also while the log is copied and while the writer waits for reads;
- after the first conversion each value it changes is as step 12's list says, in a made-up catalog that holds each case, and every other value is unchanged;
- a status row shows each long step of the start, of compacting and of the close. Compacting runs only when the user asks, and the size of the log stays under a limit written in the test while a long list is read;
- RM40's review of the writer, of the conversion and of what changed is made.

## Stage 3. Paged grid, catalog side

Plans: [PAGED_GRID_PLAN](plans/PAGED_GRID_PLAN.md), phases 1 to 4; [CATALOG_SIZE_PLAN](plans/CATALOG_SIZE_PLAN.md) the order of D1, and A1 (W10); [VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phase 5, and 9
for it; [NTFS_MFT_SCAN_PLAN](plans/NTFS_MFT_SCAN_PLAN.md) 1.14; [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md), its rows [listed below](#where-the-rows-of-two-shared-plans-go), with its 7.16 fed as RM13 says and not by
its own change feed; of [GRID_LOAD_PLAN](plans/GRID_LOAD_PLAN.md) R3 and R7 only what the first fill uses: the reading connections with an empty file cache, on a hard disk and on the copy of the user's catalog.

**First.** The first three change the new tables. The others are cheaper before the new tables are written.

- How an open sorted list keeps nothing in memory for each stretch of the sort table that it covers (G13).
- How a photo that a list leaves out leaves the counts: a rejected one, which is hidden by default, the original in a stack (RM56), and later a hidden file. Each can also be shown, so it stays in the tables. The original
  is hidden folder by folder, and a rejected stack counts once. The table of cases (see [Gates](#gates)) says what must hold. The tables for stacks are made empty, and stage 4 fills them.
- What the filter counts and the folder tree need from the tables (`BOUNDED_MEMORY_PLAN` 7.2 and 7.11), above all whether the table of counts can serve the filter counts. How they look and work is stage 4's.
- The total order of names (D1), which RM8's list position carries whole. Photos of one equal key are sorted as they are read, since the index on links can't hold the volume and the reference. The name's key
  is RM29's, in the index only unless a measurement asks for a column, and the folders' keys are made again with it. The length of ICU4X's keys is measured first.
- The new tables are `STRICT` and have their checks, as the others have since stage 2 (RM10a).
- `links_name` is not made in the new file (W10), which saves 6.4 GB. Seven reads choose it today. First tests show that each of them uses another index, with the check of which statement uses which index that `FAST_FIRST_IMPORT_PLAN` plans as its row 0.
- `files_log`, `log_horizon`, their triggers and their pruning are removed (RM9), once the search file has its own tables of changed links and folders.
- The tables for hashes, main colours and the files' details, with what the gate before this stage names, are made empty, so that `analysis` is made again once and the Duplicates filter written once. The
  detections are changed to write them in this stage, and only the run over E: waits.
- No table is made for pairs or groups of similar pictures. Today's pairing leaves the app until the near-duplicate search is designed ([Later](#later)). Until then the Duplicates filter finds files with the same bytes or
  pixels only, and says so.
- The marks of what a photo owes take in the groups of the shared read (RM33), hashes and borders among them. So `hashes_owed` and `files.borders_due` are removed, and no list is built for hashes alone (`BOUNDED_MEMORY_PLAN` 2.1.24 and 4.1.7).
- The three columns of `files` that mark a photo as unreadable "for this run" (`unreadable_run` and its two companions) move into a small table. Stage 6, which ends them (RM12), changes no large table.
- Each photo gets room for its change time (RM18), empty at first. From then on the import, every other read of a whole file and the app's own writes store it.

**Then** the sort tables, their filing, pages, jumps and filters, with:

- the name index (RM13), which finds a stack by either name. Without it a filter by part of a name reads the whole folder in every sort, by name too, which takes minutes over the library;
- a design for the Duplicates filter, or its stated cost, with what RM56 says of stacks. "Without duplicates" doesn't wait until every photo has its hashes: it leaves out those that still wait for one, and says how many;
- what happens when a filter works against the sort, as "newest first" with only photos of 2010, and when two wide filters hardly overlap: many photos are then read before a page is full;
- what a page needs to cross a process: reads that stop when the view or the client goes, a priority in each request, a jump that answers with its page, a request that names what is listed, for
  a stack's own view and later for albums, and the file's name for screen readers;
- a filtered list's matches in a file that any reader can page, not in a temporary table. It holds only the matches of a filter that keeps few, belongs to one view, is deleted with the view and at the
  next start, and is never changed. When the lists have changed (RM9), the matches are collected again into a new file, with the waits of the filter counts, and the view moves over to it. So it is no saved list (RM11);
- a status row for the first filing, which would otherwise run unseen.

On the user's catalog the app does not use the pages yet.

**The trial.** Before the user's catalog is converted, a first version of the new grid runs on the converted copy, with scrolling, jumping, filtering, the folder tree and the filter counts. It shows what the tables lack while only the copy has to be made
again. Stage 4 builds on this version. The present window is tried on the copy too, since it is the one in use until stage 4 is finished. The owner uses the copy for a while and decides.

**Measured on a copy of the user's catalog,** since the catalog itself is converted only when the stage is finished (RM10a). The copy is made while the app is closed, is marked as a test copy, stays on D:, and is deleted
after the trial. Writing to photos is off for it, and so are the import and the scans, since its waiting ratings and turns would otherwise be written into the real photos. The conversion is tried on it too:
every fact of the old catalog is there afterwards. Filling the tables takes an estimated 31 minutes and 20 GB; the copy and its conversion need 113 to 125 GB for a while (RM20). Every other test keeps to
made-up catalogs.

**Done when**

- the reference list is given the new order first: digits by value, case and accents as RM29 says. With every photo filed, the pages equal it in every sort and filter, Duplicates by the design chosen;
- with made-up stacks, whose files stand in one folder, in several, or under several names, and with rejected ones, the lists, the folder tree's counts and the filter counts agree in every folder. No folder that holds a photo shows none of its two files, and
  a search by either name finds the stack once;
- two different folders never share a key, and a folder's key is the start of its subfolders' keys and of no other folder's, `Photos` and `photos` in one folder included;
- an import on a made-up library is timed before and after the stage, for RM35;
- a count changed by the test and a photo taken out of one sort are found and put right from the health panel (RM35);
- with photos still to file, they differ only as the plan says;
- a status row shows the first filing. A file of matches is gone when its view is, and after a crash at the next start;
- names that are no valid text have the same keys on Windows and Linux, and are found by a search for what can be read of them;
- a folder of 10 million photos, like the largest real one, opens, sorts and jumps within the same targets as others;
- a stop at any step of filling the search file leaves it right. It is made again only for another catalog ID, another key version, or a mark above the catalog's;
- the targets for a page, a jump and a rating are met on the copy, and a turn of the filing keeps to its bound, or the owner has accepted the figure. Those that the plan lacks are written before they are measured. The
  file cache is emptied first (`tools/purge.ps1 -Full`, elevated);
- the first matches of a rare name are given within 0.2 s, as they are found and marked as unfinished, with the first read from the drive (a test target). The first page in its final order has a target of its own for each sort, since in any sort but by name it is known only when all
  matches are. Rare means below the number at which RM13 changes from the index to sifting, once that is measured. A camera's name, a filter against the sort and two wide filters that hardly overlap have targets too;
- the trial on the copy is done, also with the file cache emptied, since the converted catalog (65 to 77 GB) is only a little larger than this computer's memory (64 GB). The present window opens, filters, rates and searches there as before, and the owner has
  agreed;
- RM40's review of the conversion and of what changed is made.

Then the user's catalog is converted, and the figures are looked at once more there.

## Stage 4. The new grid in the window

Plans: [PAGED_GRID_PLAN](plans/PAGED_GRID_PLAN.md) phases 5 and 6; [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md) 1.7.4, 7.2, 7.11, 7.12 and 8.4; [FOCUS_LEDGER](plans/FOCUS_LEDGER.md) 5.10 and
5.9.3, with its decisions D1 to D9 as rules; [VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md), the rest of phase 7 (no automatic WRITE, enums, text from files) and its IDs where they cross to QML, with
[QT_SENTINEL_SWEEP](plans/QT_SENTINEL_SWEEP.md) and [TYPE_MISMATCH_VALIDATION](plans/TYPE_MISMATCH_VALIDATION.md) 1 and 6; [IMAGE_SIZE_PLAN](plans/IMAGE_SIZE_PLAN.md) parts D to F;
[LIVE_SCAN_VIEW_PLAN](plans/LIVE_SCAN_VIEW_PLAN.md) 8 to 10, as far as they are page reads, the tree and the counts; [STARTUP_PLAN](plans/STARTUP_PLAN.md) 6.2 of "Phase 6 as the order uses it" (changes are saved at once), and 9.1, which stage 5 measures again;
G6 of [FIRST_IMPORT_FOLLOWUPS_PLAN](plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md); [MERGE_PLAN](plans/MERGE_PLAN.md) 8 and
[LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 7.1 and 7.3, as RM56 changes them.

- The grid, the folder tree and the filter counts read by request, over stage 2's messages, in the same process. It starts from the version of stage 3's trial.
- Everything that reads the whole list moves with it: crops over the list, the count of photos with borders, the viewer's neighbours and preloading, its "N / M", where the selection goes when its photo leaves the list, a photo's other names, the numbers in the folder tree, Reveal, the last photo of the session, which moves from `gallery.json` into the catalog's
  session, and the check that a photo's drive is there.
- **Stacks** (RM56) are built before anything makes one, and tested with made-up ones. The user file gets its tables for them, by a change that only adds, with its step back. A stack shows as one: a badge on the edited version with the number of files, the
  stack's own view, the switch between edited version and original in the viewer, and the deletion of the original. In an open list the edited version takes the place of its original until the list is opened again.
- **Cuts** (RM56) come after them, as "Cut borders…".
  - A cut is recorded in the user file when it is asked, with its rectangle and the picture it was measured on, and is made at the next start if the app was stopped. A restore brings no waiting cut back (RM20), and the step back asks what to do with one.
  - The stack is stored with the new file. The app adds that file to the library at once, with the original's data, and from then on a rating, mark or turn holds for both.
  - A photo that already has this cut is skipped where its edited version shows. One that has another gets its edited version made anew, by the swap (RM53).
  - A compressed BMP is cut without the ExifTool step, as in stage 1's cropped copies.
  - The job has "Stop", and its result "Undo", which Ctrl+Z opens right after a cut (RM57).
- Selection is by link: the current photo now, and the form that several picked photos will take. That is single photos, ranges or the whole view, less exceptions, and is turned into photos only when an action starts, so 3 million photos picked with Shift are one range. Picking
  several is a feature, under Later.
- The tree is designed again first: read in parts, in RM29's order, with no tree file, and with a folder of 64,106 subfolders in mind.
- The folders that a search finds stand in a list of their own above the photos, in pages (RM13).
- The filter counts get a target, and show what is counted so far. On 2026-12-01 one such query, run outside the app on the catalog of E:, was stopped unfinished at a limit of 120 s.
- A photo whose rating, verdict, marks or turn the user changed stays where it is until the list is opened again, and a rejected one stays too, dimmed, with "Hide rejected". F5 and "Refresh" open the list again (RM9).
- An ID crosses to QML exactly, and a missing value never becomes 0.
- Accessibility is part of the view from its start.

**Done when**

- the whole-list grid is gone from the app. The reference list stays in the tests;
- what the window holds is counted, not only its bytes: entries, places, ranges and folders stay under a limit written in the test, worked out from the window's and the rows' height, for 10,000 and for 10 million made-up
  photos, and for 1,000 and for 1 million folders, in every sort, with a filter, and after a long scroll;
- everything elsewhere that still grows with the library is listed in `BOUNDED_MEMORY_PLAN`, with its row and stage, and the list is checked against heap profiles at 1 and at 10 million photos;
- the targets of `PAGED_GRID_PLAN` for the scrollbar and memory and of `STARTUP_PLAN` 9.1 for the start, and the one for the filter counts, which is written before it is measured, are met, or the owner has accepted the
  figure. They are measured on the user's converted catalog, by reading only;
- an original and its edited version are one entry in every folder that holds both, and in its counts. The badge opens both files, and the viewer switches between them in one step. After undo, or once another program has deleted the edited version, the original
  shows. The original is deleted only after a question, to the Recycle Bin, and the edited version then keeps every rating and mark. Each line of the table of cases is a test;
- a cut leaves its original with the same bytes, dates and file number, and makes one edited version beside it with the same rating, verdict, marks and dates, under the next free name if `-edited` is taken. The same job run again makes none. A rating
  and a turn given to one of the two are in both files, and the cut's rectangle has turned with them;
- a photo with three names gets one edited version with three. If one of the folders takes no new file, the original stays visible there and the app says so. Undo moves all names to the Recycle Bin;
- a further cut is made from the original and replaces only the app's own version: one that another program has changed stays until the user has answered. A JPEG whose cut lies on its grid loses nothing, and no cut is moved to fit the grid. With either
  file deleted, moved or renamed by another program, the other keeps all data, and the stack is whole again when the file is found;
- "Stop" after 50 of 10,000 cuts leaves 50 edited versions and drops the rest, after a restart too, and says so. "Undo" moves the job's versions to the Recycle Bin but for one that was changed since, which it names;
- the app is killed at each step of a cut, asked but not begun included. The original is whole, the cut is made exactly once, still waits, or its refusal is told, and no part of an edited version is left. A helper that falsifies files is found out here too;
- stage 1's random lives run again with cuts, their undo and stacks: each photo keeps its data as there, each stack holds its own files, every count fits its list, and no folder that holds a photo shows neither file;
- a user file with stacks goes back to the version before this stage and forward again, with ratings, moves and deletions in between, and no stack or rating is lost. If the two files then have different ratings, the user is asked. A backup is
  restored with every stack whose files are there, also into an empty catalog;
- a photo whose rating, verdict (reject, maybe or pick), marks or turn the user changed so that it no longer passes the filter stays until the list is opened again, by F5 too, and a rejected one is dimmed;
- crops and cuts over the whole list, the viewer's next and previous photo, its "N / M" and Reveal are right in a list that the window holds only a part of;
- during a long scroll with an import running no photo stands in the grid twice, and once the view rests none is lacking;
- under a narrow filter a photo that comes to match appears, and one that no longer does leaves the list when that is opened again, or at once if somebody else changed it;
- a search by a folder's name lists the folders found, and nothing holds all of them;
- the folder, the sort and the last photo are there after a kill right after they changed;
- an ID above 2^53 and a missing value reach QML and come back unchanged;
- a screen reader is given each photo's name, its number in the list, or "so far" while the list is still counted, and its state. The grid can be used with the keyboard alone, by the keys of `FOCUS_LEDGER` 5.10;
- RM40's review of what changed is made.

## Stage 5. Server split, local only

Plan: one new server and web client design, in place of the five designs in `docs/webclient/`. Also [STARTUP_PLAN](plans/STARTUP_PLAN.md) 9.1, and [SENTRY_PLAN](plans/SENTRY_PLAN.md) phases
3, 5, 6 and 8, whose D9 covers only `gallery.exe`.

- The server owns the catalog, the thumbnail cache, the originals and the jobs. Closing the window does not stop an import: a close during a job offers "Go on in the background" and "Stop and close". The first start of this stage says that a program now starts
  with Windows and runs on when the window is closed, with the switch for it (RM49). The server's close is stage 2's.
- It runs as the user, in the user's session and without administrator rights, as a per-user service that Windows starts at sign-in and after a crash (RM49). Each catalog has a server of its own. The recipe that installs the app is made
  here, since the service needs it.
- It has a hidden top-level window when a window or a task started it, since Windows then tells a process without one nothing of the session's end. What Windows tells the service is tried first. It has about 5 s and can't count on more, so
  every accepted edit is on disk before that. While a photo is being written, a server with a window also gives Windows the reason in words, which can bring it up to 30 s; nothing depends on them, since a write that is cut off is finished later (RM53).
- A second launch of the same build for the same catalog brings the open window forward (RM7). One of another build opens a window of its own, by RM49.
- A question that comes up while no window is open waits in the list or at the drive, and the few serious causes also give a system notification (RM46).
- Not in this stage: network access, login and the phone.

**The design must cover** what the desktop takes from the library. For each row it says what holds on Linux too, since several sentences here and in RM49 speak of Windows only:

| Area | To design |
|---|---|
| Rights | Which messages only the local window may send: deleting for good, what needs the system service, the settings that decide about files. Each message carries a mark for it, and one without a mark is refused to every other client |
| Connection | How the two processes talk, and how each knows the other: a token new at each start and after a window crashed, whose dump can hold the old one. The server first proves that it knows the token, and only then does the window show that it knows it too. Without it any web page or other Windows user could change photos. It doesn't keep out programs that run as the user; this is accepted. Programs that Windows keeps in a sandbox are refused, though. A window that was started as administrator starts a server with ordinary rights |
| Programs | The window and the server as programs of their own, by RM49, in place of `gallery serve` in `WEB_CLIENT`; the decoding helper is there already. The first message with the fingerprint, how a window finds the server of its catalog, and how it asks whether a server can open it. A web page that was open during an update, which fits no longer and loads itself again |
| Pictures | Decoding is always in a helper process (RM26): whether the server or the desktop starts the one for the viewer, and how the full image crosses. Thumbnails, missing ones included, and placeholders. Any height is served (RM34), also when two windows want different ones. A picture's address names the catalog and the version of its form, so none is taken from a store that was filled for another |
| Video and animations | Whether the desktop still opens the file itself. If so, it tells the server which drive it reads (RM50). RM42's test comes first. The speeds learned for each drive belong to the server |
| Reads | Pages, tree, counts and details: how a read is cancelled when the view goes, and its priority |
| Library folders | Add, remove, locate, scan again; a path chosen in the window; the wait for a drive |
| Jobs | Progress and totals of each lane, pause, retry, failed files. The computer is kept awake during batch work, with a permanent setting, off by default |
| Preferences | Split by owner. The detections and the cache are the server's; row height, filter style and the like are the window's |
| Settings of a start | The environment, the command line's options, and `gallery.json`, which is one file before the split |
| Notices, drives, saved views, session | State by message, for more than one client. Which client gets a passing notice, and notices the desktop itself raises. System notifications (RM46): how the installation registers the app with Windows, the click, and taking one back, each tried first; and how the server knows that a window is in front |
| Paths in words | Which side words a path, since that needs the table of drives |
| Edits, crops, cuts, stacks | Repeats and conflicts; a job's own list and its confirmation, "Stop" and undo (RM57) from any client; which side moves a file to the Recycle Bin, since the server never decides alone to delete for good (RM23) |
| Search | One interface for every kind (RM13), which answers in pages, with link IDs or file IDs |
| Similar-image search | Its results and its files |
| Start and stop | Progress of a migration before the catalog is open, and that none starts at sign-in (RM10a); a lost server, and what follows its third restart; a version mismatch; how the user sees without a window that the server runs, and stops it; how the recipe stops it before it puts in a new build; the end of the Windows session. The server never opens an error box of Windows', since it would wait there unseen and hold the lock. How the service learns the usual data folder, since it gets neither the window's environment nor its command line. What the small file beside the catalog holds: the count of crashes, whether the background work is paused, and what the user was already told. The window's lock file (`window.lock`) moves out of the catalog's folder |
| Installation | What the recipe sets up and in which order, the swap of the two folders (RM49) and what follows if it stops halfway, and how everything is removed again. The program folder is checked: no other user may write to it |
| "A run" | A server may run for weeks. It notices when the computer's time zone changes, and that a new day began. When a read that never returns is given up, and what becomes of its thread, its helper and its open file. RM12 and RM36 give the rest |
| Error reports | RM52, from every process. Which of them sends a stored report, so that none is sent twice. They are reviewed before first use (RM40) |
| The log | Two processes and two sets of run files: which the view shows, whose level it sets, who deletes the old ones |
| Developer tools | `pg-driver`, screenshots, and the tests that open an `App` in the window's process |

**From the web files.** The new design lists every owner decision in them as kept, changed or dropped.

- Kept: the server as the only writer, the controller in every client, the change numbers (O27 of `WEB_CLIENT_TECH_DECISIONS`), keep-awake by job, and the later decisions on login, certificates and the phone.
- Changed: the start at sign-in and after a crash is a per-user service in place of a scheduled task (O5 of `WEB_CLIENT_TECH_DECISIONS`, by RM49). Edits name the value they replace, and turns are added (RM9). The thumbnail address (RV-0532 and RV-0533 of `CODEBASE_REVIEW_VALIDATION`) needs the hash of a file's bytes, which no file has yet. Until then
  pictures are asked for by the image key.
- Dropped: list copies, the sync designs apart from O27, the model in which the desktop writes, the rules for a command-line client that writes, as there is none, and the test on the phone before the new view is
  written (O4 of `WEB_CLIENT_TECH_DECISIONS`). The phone's interface is chosen when we get there.
- Recommendations that the owner never accepted are not carried over as decisions.

**Done when**

- of the app's own files the desktop opens only its log, its window settings and the token of the server, which lies in the user's profile (RM7). The crates of the workspace that it may depend on are listed in `tools/crate-layers.txt`, and none of the library's is among them;
- stage 4's targets, a rating and a screen of cached thumbnails are measured before the split and met again after it, or the owner has accepted the figure;
- an import goes on after the window closes, and after the user logs on again without opening it (a real logon, by hand);
- the server is killed during a rating, a turn, a cut and an import. The window says so and connects again. It shows the same folder, sort, filter, photo and selection. Each edit that was answered is stored and carried
  out once; only one that was never answered may be reported as not done;
- a window and a server with different fingerprints never work together, also when both changed only in meaning and no message did. `cargo run` needs no other step after any change, with the server running and an old window open. That old window, and one
  that was built alone, say what to do. After an update the old server ends and the new one starts, and after a change to the window alone the server and its import go on. An older window whose server
  can't open the catalog leaves the newer server running. Two windows of different builds don't take the server from each other in turn;
- a window started on a scratch data folder, while the server of the usual one runs, gets a server of its own. That one ends when the window has closed and its import is done, and the other notices nothing;
- the window shows the progress of a migration, and each reason why a catalog can't be opened;
- with two clients, a changed setting, saved view, rating and kept notice shows in both. Of two edits of one value the second is not stored: its user sees both values and chooses, and then both clients show the chosen
  one. Two turns are added;
- another Windows user, made and removed by an elevated test, a sandboxed program, and a web page are refused, the page both when it calls the server's address directly and when it does so under a name of its own that leads to this computer. The window refuses a false server;
- the computer sleeps during an import and wakes, and the import goes on (by hand). A server that crashes before its catalog is open is started again and told by the same rules;
- a run with a sped-up clock, which stands for weeks, ends with no more memory, handles and threads than it had after its first hour. The end of standard time falls into it;
- with the window closed, an import keeps the computer awake if the setting says so, and only then. The log view shows the runs of both programs;
- the server starts at sign-in, and stops within stage 2's limit of 5 s when the user asks and when Windows ends the session (by hand), with every accepted edit stored. It starts again after a kill and after a panic, three times and then no
  more, from the second time on with its background work paused. It stays when the last window closes, also after an update, and ends at once for a user who doesn't use the app or who turned the start at sign-in off;
- two servers started at once for one catalog leave one, and the window of the other joins it without a message;
- the recipe installs everything on a computer without the app, puts a new build in place, and removes all of it again, services and registry entries included;
- each cause of RM46's table, but for the failing drive and the photo that no longer opens, which stage 6 builds and tests, gives one system notification, and none while a window is in front, before its time has passed, or for any other message. It goes when the cause is gone, and comes again after a week by the
  test's clock. It names no photo and no folder. A click opens the window at the cause (by hand);
- `STARTUP_PLAN` 9.1's targets for a cold start are met again, with the server not yet running, or the owner has accepted the figure;
- each kind of crash in RM52 gives one entry, for the window, the server and a decoding helper, with a dump where one is possible, while closing the app and the end of the session give none.
  Each dump reaches a false server without a question, once. While that server is away, refuses or ends in the middle, the report stays on disk and arrives later, also after a restart. 1,000 crashes at one place send one dump and a count.
  A crash that reaches both the library and the module gives one report, and two crashes with the same process number give two. With Windows' reporting service off, a hard end gives a report without a dump;
- on a computer where Windows' own error reports are on, no crash of the app's programs leaves one for Microsoft, a hard end included, and the app's own dump is written all the same (by hand);
- the test report says that the Sentry server accepted it, and says why when that server refuses it, asks to wait or can't be reached;
- RM40's review of the server is made before it runs on the real library: who may connect, and what they may do.

## Stage 6. Import

Plans: [FIRST_IMPORT_FOLLOWUPS_PLAN](plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md); [IMPORT_FAILURES_PLAN](plans/IMPORT_FAILURES_PLAN.md) but 5.1; [NTFS_MFT_SCAN_PLAN](plans/NTFS_MFT_SCAN_PLAN.md) 2.1, 3.7, the link rules of
3.9, 3.10 to 3.16 and 10.3b, 3.16 as RM38 changes it: a walk after a rebuild is only offered; [LIVE_SCAN_VIEW_PLAN](plans/LIVE_SCAN_VIEW_PLAN.md) step 4; [MOUNT_POINTS_PLAN](plans/MOUNT_POINTS_PLAN.md) steps 3 and 8;
[VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phase 2's time zone from the file; [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md), its rows
[listed below](#where-the-rows-of-two-shared-plans-go).

On E: the files are listed and their metadata is read. Their hashes (97.7 million), borders (97.0 million) and placeholders are not made. This stage serves those, rescans, new drives, and the 15,676 files
that failed.

**Before item 1** the speed of a rescan and of a first import is measured, and the target is written and accepted by the owner. With it stand the drive, the made-up library and the emptied file cache it was measured with, since a figure without them can't
be met or missed. If item 1 is built before stage 3, the measurement is made again after that stage, whose filing changes it.

Each item is a part that is finished by itself: reviewed, tried on a test catalog, and then used on the user's catalog (RM10a). So the walk can move up without holding that catalog back.

1. **The walk:** first L3 (below) and O10, which with a real scan give the size of the file for listing ahead (RM27); W15 and W16; a row for every folder, in the table that stage 2 made, and the following of links; the journal's platform code, whose self-test writes no file on a
   photo drive: it takes a recent record and compares the folder named there with the one the drive gives for that file; then L2 with O8 and O13, L5, R1
   and R2 as one step, because the resume is made of the look-ahead's pieces. One folder can be listed without its subfolders, which stage 7 uses too. Every walk records, for each volume, the journal's position before
   its first listing there. A resumed walk keeps the first. It becomes the folder's position only when a walk of the whole folder is complete. Every walk compares the change times (RM18), on Linux too.

   **How many folders are read at once (L3)** is a measured number, in place of today's 4: one for hard disks and one for SSDs. Drives of unknown type get the one for hard disks. Linux uses the same two, unmeasured.
   - **Test.** A virtual drive with made-up folders, as a file on E:, F:, G:, D: and C: in turn. The folders lie inside each other and vary in size as those on E: do, and the scan's own order is used, not `list_probe`'s
     even split. The app refuses such a drive, so the test program lists it without the catalog.
   - **Cold.** On a hard disk each run takes another group of folders, so that neither Windows nor the drive still has them in memory. On an SSD each run takes all of them, since a group would be read in a fraction of a
     second. The drive is detached between runs, and `tools/purge.ps1 -Full` helps where that is not enough. A run counts only if the folders really came from the drive.
   - **Choice.** 1, 2, 4, 8, 16 and 32 run three times each, in shuffled order, and the middle result counts, as a share of the best on the same drive.
     For each number the worst of its shares over all drives of the type is taken, and the highest worst share wins. If a smaller number is within 10% of it, the smaller one is taken. If a drive gets less than 80% of its best, the owner decides with the figures. If C:'s runs are too uneven, only D: counts for SSDs.
   - Reading in the order on disk (L10) and in larger pieces is tested in the same way.
   - E: is never taken offline and gets no scan for this. The owner decided on 2026-12-02 that cold scans are not timed. The exceptions are this test, the speed measured before item 1 and at the end of the stage, and stage 7's times of the MFT read. The
     pauses of RM50 count in no measurement.
   - The owner starts the test, since attaching a virtual drive needs administrator rights. The file is deleted afterwards. The 10% and 80% are chosen.
2. **Failures** (RM12), in all passes, which join the list that stage 1 made for the writes, with a list and a Retry for each. Only the listing of one folder depends on item 1. With them, drives that do not answer (RM36). The failures stored before get their reasons
   here, without being news again (RM46).
3. **One read and one decode for each image** that lacks anything RM33 names, the images already in the library included. Videos are part of it, with the hash of their bytes, their preview and their details. It waits until the hash storage is built and its tests on made-up data pass. Its design replaces
   `DECODE_ONCE_PLAN`, and the owner confirms it. It also changes two of the owner's decisions in `PLAN`, on thumbnails (2026-10-30) and on borders (2026-11-01). It stores that a photo has been decoded, and by which
   version, and that mark stays when the file changes. So a photo that no longer opens can be told (RM46).
4. **A root's files on every volume it spans** are imported, wait while their drive is away and go on when it is back, and their disk has its lane, also on a nested mount on Linux and in a mounted folder on Windows.
   Links to single files follow RM47 too, since the link and its file can be on two drives. Before any link is followed, its own text is read without opening its target, and what doesn't lead to a local drive is refused: opening a link to a network
   address would connect to that computer and may try to log on there with the user's account.
5. **Background work gives way** to the window (RM50, `PLAN` M4). First the test whether the helpers' low priority is enough for the processor. Then other programs: whether a service of the user's can ask for the last key or mouse move,
   what another program on a hard disk gains from the low priority, and what a virus scanner, a virtual machine and Linux do to the signs and the looks. This item is built before the run over E:.
6. **The library panel** groups its folders under their drive, and the heading is the drive's row (RM39). A folder that spans several drives stands under the one it begins on, and names the others, each with its own state.
7. **Speed:** X1 and the W and L rows that no stage has named yet, without W9 (RM35), measured with stage 3's filing in place. Reading in the order on disk and in larger pieces (L10) is built for each kind of drive where item 1's test shows a gain of at least 10% (chosen). Stage 7's MFT read is added beside the walk, not in place of it, so what makes the walk faster is not wasted.

The user is not asked to scan at the end of the stage. The journals of C:, D: and F: reach back only 1 to 2 days, so the positions would be lost before stage 7 uses them. Its first start asks (RM39).

**Done when**

- on a made-up library that does not change, a walk killed at each batch and continued gives the same content as one never stopped, and lists again only its frontier;
- each row of RM12's table has a test that ends as the table says, without a restart, and once more with a restart in the middle, with the same tries and due times. They use the fake drive, a forced decoder, a full disk
  and a failed worker;
- with 100,000 files in use in one folder, by the test's clock, looking at them takes at most 1% of the drive's time, and photos in another folder that were in use for an hour are read within the next hour;
- with every detection on, an image that has nothing made yet is opened once after the import and decoded once, or twice for a JPEG that goes to the second decoder. Each of RM33's groups of details is read from a made-up
  file that has it, a video too, and once the user has started it, a version raised for one group reads only that one again;
- the shared read is ended before, during and after the read of a file, between its decode and the storing, and within a batch. Continued, it gives the same result as one that was never stopped;
- a file that grew since its scan, but is quiet while it is read, is stored with the size and time of the open file, together with its rating, orientation, dimensions and date as they are now;
- a link to a network address, in a library folder on a drive from elsewhere, makes Windows connect to nothing;
- a photo that was decoded once and is then cut short is told as one that no longer opens, and one that is still being saved is not. If stage 5 is built it also gives one system notification, and a further one gives another only once the first message was read. Many that fail after a change of the decoder's version give one message and no notification;
- each walk has stored, for each library folder and drive, the journal's position from before its first listing there, also when it was stopped and continued, and a walk that did not finish has made none valid. Stage 7 rests on this;
- a followed link is taken in once, also when two links lead to one folder or one leads to a folder above it. One folder is listed alone, without those below it. W15 and W16 have the tests their plan names;
- the library panel shows each folder under its drive, one that spans two drives included, and the drive's row says one thing at a time (RM39);
- a root with a mount inside it is imported to the end, and its bar reaches the end;
- with an import on the same hard disk, 95% of photos open at most 50 ms later than on a quiet drive (a test target). The first photo after a pause in which the import came back to full speed waits longer, and has a target of its own, written before it is measured. The import has large files and videos among its files. It is also tried while a film plays, during a
  long cut, and with a read that hangs, and the import goes on in all three;
- the number of reads learned for a drive is the same after an hour of browsing during an import, and no pause of RM50 is stored or told as a failure;
- while somebody is at the computer, another program that reads or lists on the same hard disk as an import takes at most a tenth longer than without it (a test target), also in the folder the import is in. Each of RM50's signs is tried, with a
  locked computer, a second Windows user, and a full screen left open for more than 4 hours. With nobody there, a copy from or to the drive is noticed within 30 s, and neither the app's own work nor a virus scanner that follows the import counts as another program;
- with nobody there and another program reading without a pause, or keeping all cores busy, the import goes on and does not stay below a tenth of its speed. A turn and a rating given while a scan has low priority are written at once;
- what the process that owns the catalog holds during a scan and each pass stays under a limit written in the test, for 10,000 and for 10 million made-up photos;
- on NTFS a file moved from a folder not yet listed into a finished one, while the scan is stopped, is not marked missing, and neither is one moved during an unbroken scan. The photos of a folder that was deleted,
  with folders inside, are marked missing at the end of a complete scan, and those of one that was moved, with folders inside, keep their data at the new place;
- a photo turned during a scan does not stop it, and neither does a long job of crops or cuts;
- a photo overwritten with its size and date put back is read again by the next scan, on NTFS and on ext4. One that only got new access rights is read once and keeps everything, and the app's own writes cause no read. A file whose
  listing is stale is read once, not at every scan. With new access rights on every file, the row says how many are read again, and that can be paused and postponed;
- RM36's tests pass;
- a drive that begins to fail stops its background work, and gives one system notification if stage 5 is built;
- the speed of a rescan and of a first import meets the target written before item 1;
- by hand, once: a run on two drives works on both at once;
- RM40's review of what changed is made.

Then, on the user's catalog: by hand, once, a rescan of E:, stopped halfway, goes on where it was. In it L3's number for hard disks, half of it and double it (within 1 to 32) take turns every 30 s in shuffled order, and only
neighbouring stretches are compared, while every worker lists. The number changes only if another is clearly better, by at least 20%, since a smaller gain can't be told from chance in one scan, and if in item 1's test that one also came within 10% of the best on F: and G:, since it holds for every hard disk. The run over E: for the hashes is the last point of this stage and of the hash storage.

## Stage 7. Change tracking

Plans: what stages 1, 2, 3 and 6 leave of [NTFS_MFT_SCAN_PLAN](plans/NTFS_MFT_SCAN_PLAN.md); [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md) 3.9 and its rows for the journal;
[VOLUME_OFFLINE_PLAN](plans/VOLUME_OFFLINE_PLAN.md) 7.7; [LIVE_SCAN_VIEW_PLAN](plans/LIVE_SCAN_VIEW_PLAN.md) steps 5 to 15, but for what stage 4 took, designed again after stage 5.

**Before it starts,** one design for the journal pass replaces three texts: `NTFS_MFT_SCAN_PLAN`, `BOUNDED_MEMORY_PLAN` 3.9, and the older 3.9 that exists only at
`14856c5f:docs/plans/BOUNDED_MEMORY_PLAN.md`. It is written in `NTFS_MFT_SCAN_PLAN`. RM43 is its core. A virtual disk is refused, not placed on its host's disk; the tests admit a scratch volume with stage 1's tool. The rules on
hashes move there from the web files, before those are deleted with stage 5. Their full verification that starts by itself, its window of 30 days and their one request for elevation don't, by RM18, RM38 and RM39.

- It is the server's work, with the user's own rights. Each look goes on from the stored position (RM43), so the server's start, a drive's return and the computer's waking need no pass of their own.
- In this order: letting go of photos (RM47); the journal pass with its looks, together with telling the app's own writes apart; the live view; the system service; the MFT read. Each is a part that is finished by itself, as in stage 6.
- The service comes before the MFT read because it also makes or enlarges a drive's journal (RM39), which needs administrator rights. A new NTFS drive has no journal. The recipe of stage 5 installs it too.
- Its design says how a user without administrator rights may start it, and which rights it can give up and still ask for the list.
- The code that takes the raw table apart (`crates/volume`, `crates/platform/src/mft.rs` and `mft/`), which nothing uses, is deleted.
- **The MFT read (RM51) is tried in this order:** on a virtual drive; RM40's review of the service; on C:, D:, F: and G:, with test catalogs; on E:. On the first four, all files are compared with a walk, not only pictures and
  videos: C: has thousands of locked folders and millions of files with several names.
- **The first read of E: only compares** and changes nothing in the catalog. The user's data is backed up before it all the same (RM20). What it is compared with comes from stage 6's rescan and is brought up to date from the journal first. If the journal no longer holds that scan's position, the user scans E: once more before. Files that change during the read are left out.
- Every difference is looked up on the drive, and its cause is fixed, whether it lies in the read, the walk or the journal pass. If there are very many, a few of each kind come first, and the read is repeated. Until all are
  explained, the MFT read is used on no drive.
- The size of the requests, the time of the whole read with its sorting, and its memory are measured on these drives. They give each drive's limit.
- Moves and replaced files are recognised from the journal (RM43). The records that each way of saving leaves (stage 1's list) are looked at before it is built.
- After a gap, or without a journal, RM18 holds. "Read all files again" is built with it.
- No full rescan starts by itself (RM38). What this roadmap leaves to "the next full scan" waits for one that the user starts. The row of a drive says when it was last scanned in full, and since when changes may
  be missing.
- On Linux the user starts the scans, until changes are followed there (Later).

**Done when**, on an NTFS drive with an active journal and with no elevation, unless a point says otherwise:

- a file added, changed, renamed or moved shows within 5 s after Windows has recorded it (a test target), and so does a folder that was renamed, or moved in or out with all below it. A deleted photo shows as missing within 15 s, since RM19
  looks twice. 20,000 files that are added at once all arrive;
- other programs change files and folders at random: they save in place, by a new file and through memory, write slowly, keep photos open, put size and date back, take rights away and give them back, move and delete. The server is killed again and
  again meanwhile, and a second app follows the same folders. At the end every photo has the place and the content that the drive has, and once all is quiet nothing is read any more. The test fails if any one of these is taken
  out of RM43: the app's own closing record, set before the reading; the question whether somebody writes; the place that decides; a refusal that is no deletion; the stored list; the records that start nothing;
- while the app reads a photo all the time, other programs can replace, rename and delete it and rename its folder, and none is refused. With the app frozen they go on once it is ended;
- by hand or on a virtual drive, with administrator rights where needed: a power cut loses no change, or is told as a gap; a drive that is followed can be ejected; a journal that is deleted while the app runs is told as a gap; a drive that is
  mounted in a library folder meanwhile is taken in; the looks neither wake a sleeping hard disk nor keep one awake; a video that plays is let go, and other programs can replace it;
- the same changes, made while the server was stopped or the drive away, are found when it is back, without a full walk, as long as the journal still holds the last position;
- the app's own writes start no import, and a change by another program during such a write is still found;
- a photo that waits (RM12) is tried again within 5 s after Windows has recorded that it was saved and closed, or that the rights to it or its folder were given back. Where another program keeps it open, so that no record comes, RM43's steps hold;
- where the journal no longer holds the last position, the app says so and offers a scan, and the drive is followed from there on also when that is refused. Where there is no journal and none can be made, it says that changes are not followed. The
  drive's row shows since when changes may be missing, when it was last scanned in full, and how far back its journal goes;
- after a forced gap, and after a journal that was deleted and made again, the scan the user starts reads again only the files that changed, those with their size and date put back included, and that goes on after a stop;
- "Read all files again" finds a file that was changed with all its times put back, goes on after a stop, and starts only when the user asks;
- a change that no journal records is found by a scan the user starts, and neither a start, a gap, a date nor a drive's return starts a full rescan by itself;
- a folder that holds a name the journal doesn't explain is taken in, and a scan is offered at it;
- a rated photo keeps its data when it is moved by a rename on one drive, also while the server is stopped. Moved by a copy and a delete, on one drive or to another, it is in the list of missing photos with its data, and
  "Locate" gives them to the new file. A copy whose original stays or goes raises no question;
- what the server holds does not grow with the library.

And with the system service:

- it does only its requests, the MFT read and making or enlarging a journal. It refuses every other request and volume, a smaller journal, and one beyond RM39's limit. It ends after a request. Where it isn't installed, the app goes on
  without it;
- another program of the user, and another Windows user, get no name from it that they could not list themselves. The contents of a 100-byte file are in no message, temporary file or dump;
- a program that poses as the service gets no request from the server;
- no Windows question about administrator rights comes up after the installation, also for a user who isn't an administrator;
- the MFT read and a walk of the same drive give the same files, links, folders, and failed and skipped folders, by file reference. Sizes and times differ only where the listing is stale;
- after a gap the read finds what a walk misses (RM18): a file whose times were all put back, one changed through another name, and one changed on Linux by each of its three drivers (`ntfs-3g`, `ntfs3`, `ntfs`);
- a read made wrong by the test, with files left out or with false sizes, is dropped by the check, and the scan walks;
- a read that is paused goes on after its last entry and finds what changed meanwhile. A pause ends the read within a second, also on D:, where Windows searches through millions of unused entries, and no other program is held up. The drive can be ejected
  during a read. After a restart the read starts over;
- a new library folder with more folders than the drive's limit goes over from the walk to the read, and one with fewer is only walked;
- without the service, or when it doesn't answer, the scan walks. The cutting of borders during a read does not break it off;
- no name from outside the library or from a locked folder is in the catalog or a log, and no temporary file is left, after a kill none beyond the next start;
- a backup of the user's data exists from before the first MFT read. A drive that is followed can be ejected, also while its folders are being checked;
- after a forced gap the app enlarges the journal by itself and offers the scan, and a drive without a journal gets one. A larger one loses no change, whether or not its ID stays. At the limit, or without room on the drive, nothing grows,
  and the drive's row says so (RM39);
- RM40's review of the service is made before its first use on a real drive, and that of what changed at the end.

Then, on the user's catalog: the first MFT read of E: is compared with it, and no difference is left unexplained.

## Hash storage

Plans: [CATALOG_SIZE_PLAN](plans/CATALOG_SIZE_PLAN.md) B1, B3 and B4; [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md), its rows for hashes.

**RM14.** Not a stage but a gate: how hashes are stored is designed again before duplicates detection runs on E:. The tables are decided before stage 3 begins, because hashes kept in the photo's own row
make the grid's pages about 70% larger (B1), and stage 3's conversion makes them empty. The detections write them from then on. The passes run over E: once the shared read of stage 6 is built too, so that E: is read
once, for everything RM33 names. How similar pictures are found and stored belongs to the near-duplicate search ([Later](#later)), which works from the stored hashes and needs no photo read again for them.

- The catalog is about 48 GB. With the present design it would grow to about 120 GB after every pass, placeholders and borders included, about 32 GB of it pairs between identical files. With all the changes
  the estimate is about 104 to 126 GB (calculated), with RM29's key, RM33's details, the change times and stage 3's sort tables counted. Without B3 it is 6.5 GB more.
- Four image hashes of each picture are stored, as now, and all four are compared. They find mirrored copies and those turned by 90 degrees, and all pictures can be compared again without reading a photo. One hash would save about 10 GB. Among 187,802
  pictures of a real collection it finds 2,064 pairs, 2,153 if the new picture is also compared mirrored and turned, and the four find 2,214 (2026-12-25).
- B3 needs the two hash indexes that `BOUNDED_MEMORY_PLAN` 6.5.6 drops. One of the two gives way.
- The hash of a file's bytes also serves the web client's image addresses, and tells whether a file with a new change time really changed (RM18). So it is made with the shared read whether or not duplicates are looked for. The switch covers the pixel hash and
  the image hashes.
- Each image is decoded once, at full size (RM32), on the processor (RM31). Its rule for errors, its test images and the faster resizes come before the run.

**Done when**, on a made-up library with groups of tens of thousands of copies:

- the Duplicates filter lists all files with the same bytes or pixels;
- two animations with the same first frame, and two drawings that differ only in their transparency, do not count as the same picture (RM32);
- today's hash pass uses the full decode, so these tests don't wait for the shared read, which waits for them. Stopped at any step and continued, it gives the same hashes as one that was never stopped, on Windows and on Linux (RM31);
- with the switch turned off and on again, exactly the photos added meanwhile are read;
- memory does not grow with the library or with the size of a group, and each write is bounded in rows and in time;
- a page of the grid reads no more on a made-up catalog with hashes than on the same one without;
- a picture over the decoder's memory limit is listed as too large;
- RM40's review of what changed is made.

Then, after the run over E:, the catalog's size is measured again and compared, object by object, with the estimate above.

## Alongside

A sweep skips code that an open stage is about to replace.

| Work | Plan | Waits for |
|---|---|---|
| Lints, phase by phase | [CLIPPY_LEDGER](plans/CLIPPY_LEDGER.md) | — |
| CodeQL | [VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phase 8 | — |
| Tests that keep the types from slipping back | [VALUE_PROVENANCE_PLAN](plans/VALUE_PROVENANCE_PLAN.md) phase 8 | The types of stages 2 to 4 |
| Error reports: the pipeline without network, the audit of call sites, Qt messages, symbols (phases 1, 2, 4 and 7), in this order and not the plan's own, as RM52 changes them; `just deny` once a week | [SENTRY_PLAN](plans/SENTRY_PLAN.md) | Phase 7's check on a real dump waits for stage 5 |
| Keyboard and screen reader, but for what stage 4 takes; text in Windows' size, high contrast, and less motion where the system asks for it. Each stage tests its new lists and questions for these, and in every question the harmless answer has the focus | [FOCUS_LEDGER](plans/FOCUS_LEDGER.md), [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 12.7 | — |
| What the restyle left: the owner's choices, among them one filter style of seven | [UI_RESTYLE_PLAN](plans/UI_RESTYLE_PLAN.md) | The owner |
| RM42's test | [VIDEO_PLAYER](plans/VIDEO_PLAYER.md) | Stage 1's helpers. It comes before stage 5's design is finished |
| Video playback: the app's own player (RM42), in place of the stopgap that decodes on the CPU where the GPU has no AV1 | [VIDEO_PLAYER](plans/VIDEO_PLAYER.md) | Stage 5 |
| Build flags for speed (phases 1 to 3) and the time a build takes (phase 5). Then phase 6 with section 5: whether the nightly compiler stays, which is decided before a first release at the latest. A flag that needs a newer processor is chosen again with the oldest one supported (Later) | [NIGHTLY_AND_BUILD_FLAGS_PLAN](plans/NIGHTLY_AND_BUILD_FLAGS_PLAN.md) | Stage 6, to be measured on the code that stays |
| Qt's font fallback | [FONT_FALLBACK_PLAN](plans/FONT_FALLBACK_PLAN.md) | The owner's four decisions there |
| Instruments and tracing: the G and O rows that no stage names, and V1, V2 and V4 | [FIRST_IMPORT_FOLLOWUPS_PLAN](plans/FIRST_IMPORT_FOLLOWUPS_PLAN.md) | — |
| Tests, lints and small rows of the memory plan | [BOUNDED_MEMORY_PLAN](plans/BOUNDED_MEMORY_PLAN.md) | — |
| Measurements: the performance baseline, a run on two drives, device checks | [PROFILING_PLAN](plans/PROFILING_PLAN.md), S-16.4 of [REFACTOR_LEDGER](plans/REFACTOR_LEDGER.md), V5 of [MULTI_DRIVE_LANES_PLAN](plans/MULTI_DRIVE_LANES_PLAN.md) | The user's drives, for some |
| Everything small | [OPEN_ITEMS](plans/OPEN_ITEMS.md) | — |

## Later

Not in order. The first is chosen when stage 7 is near.

| Feature | Plan | Needs |
|---|---|---|
| First release to other people | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 12.11 to 12.13 | The owner's decision to release (RM41); the notices of the bundled parts; an installer in place of stage 5's recipe, which also runs Microsoft's own installer for the Visual C++ runtime, whose DLLs are not in the package; removing the app also removes its entries in the registry (RM52); signing and updates; the oldest processor supported; who receives the error reports; versions frozen; whether laptops whose ordinary disk reports itself as RAID (Intel RST) are refused (RM44), which nobody has measured; whether the room kept free (RM20) suits a small disk, where an import may never start; a limit for the MFT read on kinds of drives that the owner doesn't have (RM51); a list of what each version changed |
| Near-duplicates, the project's first goal | [PLAN](plans/PLAN.md) (M0, M3, M5), [TIER2_ANN_BAKEOFF_PLAN](plans/TIER2_ANN_BAKEOFF_PLAN.md) | The hand marks and the index comparison, which can start now. The comparison takes the candidates of both `PLAN` and `DATABASE`, and only those whose memory does not grow with the library. Then a model runtime; the design of the models' own run, apart from the first read (RM33); the hash storage; the design of pairs and groups, for which the points below hold; `PLAN`'s decisions 3 (mirrors) and 4 (heavy crops) and the trimming of 6; disk room, about 100 GB, which fits (RM20), and about 226 GB more (calculated) for the semantic model, which does not |
| Web client on the phone | Stage 5's design | Stage 5; the choice of its interface; network access, login, certificates, and a test on the phone |
| Several photos picked at once, and with it the undo of an edit of many photos as one step (RM57) | [PAGED_GRID_PLAN](plans/PAGED_GRID_PLAN.md) 5.6, [MERGE_PLAN](plans/MERGE_PLAN.md) | Stage 4 |
| Other shared pieces: tags and captions, written into the files (RM55), and a history for each file | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 3.3, 5.4, 10.9 | Stage 4 |
| Deleting any photo to the Recycle Bin, and the list of what was recently removed | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) | The history; what happens to a rating when a photo's last link is deleted |
| The check of the photos' files, then move and archive | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 10.3, 10.5, 10.7 | Stored hashes. The check comes first, so that files are known good before any is moved |
| More on stacks: free crop and other edits, RAW with JPEG, brackets | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 7 | Stage 4 |
| The other library features | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md), in its own order, but for 12.2 (missing files), which stage 1 builds as "Locate" | Each its own. RM55 says what each does to the files, and what an export leaves out |
| Search in captions, tags, cameras and albums | [LIBRARY_FEATURES_PLAN](plans/LIBRARY_FEATURES_PLAN.md) 4.1 | None of the four exists yet. Only captions wait for a search engine; the others are looked up in the catalog (RM13) |
| Merge, then upscale | [MERGE_PLAN](plans/MERGE_PLAN.md), [UPSCALE_PLAN](plans/UPSCALE_PLAN.md) | Stage 4, several photos picked, a PNG encoder; for upscale a model runtime and the licence of its weights |
| Image quality | [IMAGE_QUALITY_PLAN](plans/IMAGE_QUALITY_PLAN.md) | Images labelled by the owner and a prototype, which can start now; a read of all photos of its own, with a decode at full size (RM33); duplicate groups for its last phase |
| Languages | [LANGUAGES](plans/LANGUAGES.md) | Its phases 1 to 3; stage 2's typed errors, which are its phase 5; the owner's review of pt-BR, the second language |
| HEIC, AVIF, RAW and JPEG XL | [PLAN](plans/PLAN.md) | The decoders, under stage 1's size check; a new scan; for RAW also sidecar files (RM55) |
| Semantic search, a map of similar pictures, near-duplicate videos, format conversions, gallery-dl, HDR posters, browsing any folder, ratings written into videos, a vision model as judge of hard pairs, packed thumbnail files | [PLAN](plans/PLAN.md) | A plan each; the first two need the embeddings |
| Following changes on Linux | — | Stage 7; a plan. Nothing there keeps a history while the server is stopped, so changes can be followed only while it runs, and each start is a gap (RM18) |
| Drives without a lasting number for each file, such as exFAT and network drives | — | A plan. The catalog can give such files numbers of its own |
| Taskbar progress | [TASKBAR_PROGRESS_PLAN](plans/TASKBAR_PROGRESS_PLAN.md) | Stage 5 |
| A second reverse image search | [REVERSE_SEARCH_ENGINES_PLAN](plans/REVERSE_SEARCH_ENGINES_PLAN.md) | The owner's choice of engine; a probe |
| GPU thumbnails | [GPU_BATCHED_ENCODER_PLAN](plans/GPU_BATCHED_ENCODER_PLAN.md), [GPU_BATCH_FEASIBILITY](plans/GPU_BATCH_FEASIBILITY.md) | The open checks of the study. Hashes stay on the processor and at full size (RM31, RM32) |
| ExifTool in Rust | [EXIFTOOL_RUST_REWRITE_DESIGN](plans/EXIFTOOL_RUST_REWRITE_DESIGN.md) | A project of its own; its licence |

**Near-duplicates: what the design of pairs and groups keeps to.** How they are found and stored, and with which software, is open.

- The review shows groups of two or more pictures, not a list of pairs.
- A photo is suggested for deletion only if it is itself like the one that is kept. In a slowly changing series each picture is like the next, while the first and the last can be quite different, as in all of 120 made-up slow
  pans (2026-12-25).
- The image hashes alone never split a group. In a real collection that tore 15 to 24 of 2,214 pairs apart, and no group held an unrelated picture (2026-12-25).
- No pair is stored between pictures with the same pixels: one picture stands for them (B6). To design: how the others take over its pairs, what happens when it goes, and whether pairs in a large group of near-identical
  pictures are capped (R-109 of `REVIEW`).
- It holds neither every picture in memory, about 26 GB by calculation, nor the pairs it finds, which grow with the square of a group.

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
| An unfinished review: delete | `DOCS_STALENESS_REVIEW_PARTIAL` | Its questions for the owner. Those on stage 2, the window's writes thread and `Settling`, go to its design (step 8). Many of the others concern files that are deleted too, so they go to `OPEN_ITEMS`, and so do its unchecked claims about documents that stay |
| Ledgers: split by where each row belongs, then delete | `REFACTOR_LEDGER`, `REVIEW`, `REVIEW_LEDGER`, `NOTIFICATIONS`, `PROFILING`, `THUMBNAIL_RESAMPLING`, `CODEBASE_REVIEW_VALIDATION`, `CONSISTENCY_PROGRAM`, `BACKGROUND_JOB_AUDIT_FIXES`, `LINT_TOOLS` | The audit's decisions, and F-48 of `REFACTOR_LEDGER` on what belongs in QML, to reference. Two of the audit's are replaced: that a failure never leaves a job idle until the user acts (RM12, RM26), and that a folder removed and added again gets its analyses and ratings back (RM21). `LINT_TOOLS`: clippy matters to the clippy ledger, the rest to `OPEN_ITEMS`. `THUMBNAIL_RESAMPLING`: T-01, T-02, T-04, T-06 and T-08 are closed, and `docs/reference/PROFILING.md` line 424, which still speaks of linear light, is corrected with them. `REFACTOR_LEDGER`: F-04 is built, F-20 half |
| Mostly built or stale: reduced, then deleted with their stage | `MOUNT_POINTS` (6), `VOLUME_OFFLINE` (7) | `MOUNT_POINTS`: a mounted folder as a root and following links to stage 6, and what is left of its step 7 to stage 1, as part of the library panel. Its decision 8, on cloud folders, is replaced by RM16. `VOLUME_OFFLINE`: 6.8, the write states, 4.8, 10.11 and 13.12 to stage 1, 7.7 to stage 7, 8.6 and 8.7 closed by RM11, Q2 built, the rest to `OPEN_ITEMS`. Two of its rows are numbered 4.10 |
| Lanes: delete | `LANE_FORMATION`, `LANE_TOTALS`, `MULTI_DRIVE_LANES` | Their decisions, to a new `LANES.md` in `docs/reference/`. RM36 changes D-L2, D-L4 and D-L12 of `LANE_FORMATION`, and RM12 replaces D8, D11, D15, D20, D21 and D23 of `LANE_TOTALS`, and of D12 what it says of a mark for the current run. The plans number theirs alike, so two of them get prefixes (`D-T`, `D-M`). 147 lines of code cite `D-L` IDs, and some 50 to 60 more the others. Their open rows: nested mounts to stage 6, "database is locked" to stage 2, the second probe is answered by RM36, the rest to `OPEN_ITEMS` |
| Built: delete | `HEADLESS_SESSION`, `STORAGE_AND_CLEANUPS`, `DISK_ORDER_READS`, `IMPORT_TRACING`, `SCAN_OPTIMIZATION`, `FOLDER_NAME_ORDER`, `VERDICT_FIX`, `QML_FUNCTION_PLACEMENT`, `UI_UX` | Each has tests, measurements and decisions to move. The large ones: `IMPORT_TRACING`, its field contract to `LOGGING.md`, its decisions Q1 to Q9, its F and C rows and sections 2.3 to 3.5 and 7.3, which code cites, and what the code cites of its defects D-1 to D-11; `VERDICT_FIX`, the choices it asks the owner to confirm; `FOLDER_NAME_ORDER`, its figures and refused options, to the paged grid's plan; `SCAN_OPTIMIZATION`, what was never measured; `UI_UX`, a few leftovers |
| Delete with their stage | `SECURITY_FLOW_REVIEW` (1), `SECURITY_HARDENING_FIXES` (2), `GRID_LOAD` (4), `TYPE_MISMATCH_VALIDATION` and `QT_SENTINEL_SWEEP` (4), `FAST_FIRST_IMPORT`, `DECODE_ONCE` and `IMPORT_READS` (6), `UI_RESTYLE` (when its choices are made) | `FAST_FIRST_IMPORT`: what stage 2 borrows moves in stage 2; its row 0 to stage 3; the bulk writer's design, to the MFT plan. `IMPORT_READS`: whether reading the headers first and the whole file later is slower on a hard disk, to the design of the shared read (stage 6, item 3); the folder on the screen first, smaller reads for videos, WebP and BMP, and a check that stops at the first error, to `OPEN_ITEMS`. `GRID_LOAD`: its LD decisions still in force, to `IO.md`; its bug, that a window with a far selection never stops drawing, and its Linux check (R6) to `OPEN_ITEMS` now. `UI_RESTYLE`: its rules (section 2), to reference; the log's font, the log's scroll bar and the argument `held` of `relayout`, none of them built, to `OPEN_ITEMS` |
| Not finished: keep | `CATALOG_SIZE` | Reduced to D1, A1 (W10) and the hash storage. A3, A4 and B5 to `OPEN_ITEMS`; the refused A2 to reference; D6, compacting by itself, is closed, since only the user starts it (stage 2, step 9) |
| Kept, but sorted | `OPEN_ITEMS` | Only what is left stays, in three lists: needs code or a decision, needs a run, needs a person |
| To reference | `DATABASE`, `VALUE_PROVENANCE_IDEAS`, and `scan-optimizations-validation` from `docs/webclient/` | `DATABASE`: its open measurements of engines are closed (RM15), and "attached" is corrected (RM13). Line citations become names, and the folder's README lists them. `STORAGE.md` is corrected with it |
| Ideas out, then delete | `UROCISSA_COMPARISON` | Three ideas, to the paged grid and the memory plan |
| One design in place of five | `WEB_CLIENT`, `WEB_CLIENT_DESIGN`, `WEB_CLIENT_RECONCILED`, `WEB_CLIENT_TECH_DECISIONS` and `INCREMENTAL_SYNC` in `docs/webclient/` | With stage 5. The rules for stage 7 move first, to `NTFS_MFT_SCAN_PLAN` |
| Goals and design only | `PLAN` | Its milestones and later list are here, and the open decisions found so far are under Later. Two decisions change when the owner confirms the shared decode (stage 6), and "One program" is replaced by RM2 and RM49 |

Tasks found in `docs/eval` and `docs/reference` move to `OPEN_ITEMS` the same way. So do these, now: the folder dialog's start folder (step 6 of `MOUNT_POINTS`), "Not planned anywhere" of `IMAGE_SIZE_PLAN`, the handler that
held the window for 823 ms (`GUI_THREAD_PLAN`, "Dispatch stalls named"), `populateFontDatabase` (`FONT_FALLBACK_PLAN`), and the three questions of `FOCUS_LEDGER` that no stage waits for: a held Shift+Right that goes on as Right, Enter on a closed drop-down, and new reference screenshots.

**Known errors in the plans that stay,** corrected when the plan is next worked on:

- `VIDEO_PLAYER` lines 39 and 910 say that the pinned FFmpeg must not be distributed because of libzvbi, and lines 481–482 and 914–921 that another one must be pinned. That is done: the present build is made without it.
- `NTFS_MFT_SCAN_PLAN` 1.11 says "built", which is wrong. In 1.10 only the test of where a virtual disk is placed is gone; the one that detaches and reattaches a drive exists.
- `MOUNT_POINTS_PLAN` line 43 says that a cloned disk gets a new identity, which is probably wrong (stage 1 tests it).
- `FIRST_IMPORT_FOLLOWUPS_PLAN` L3 still names `MULTI_DRIVE_LANES_PLAN` as its owner and waits for its runs. It is stage 6's, item 1.
- `PAGED_GRID_PLAN` 0.1 says "not committed" and line 507 that the dialog for cuts is still to do. Both are done.
- `scan-optimizations-validation` lines 406 to 433 call two things open that are built, and `OPEN_ITEMS` asks four questions that RM16, RM17, RM34 and RM42 have answered.
- `IMPORT_FAILURES_PLAN` still asks the owner what exactly was seen. The list and the Retry of stage 6 answer it.

### Where the rows of two shared plans go

Every open row found of `BOUNDED_MEMORY_PLAN` and `STARTUP_PLAN` has one home. Step 1 above is the safeguard for one that is missing here.

| Home | `BOUNDED_MEMORY_PLAN` | `STARTUP_PLAN` |
|---|---|---|
| Stage 1 | 2.1.29 with 4.3.9, but for the scan that 4.3.9 queues, which RM38 forbids; 2.2.7 to 2.2.10; 2.2.14 to 2.2.16, with `built_token` of 2.1.15, and 2.2.16 by a plain read-only open under the hold, since URIs are off; 3.1.8; 3.1.9 as RM16 changes it; what is left of 1.1.5; Q-R1 with its option (a); 8.1 | 8.1, 8.3 |
| Stage 2 | 1.2.8 with 8.3.6 and the read census of 8.2; 1.2.9; 1.4.7 to 1.4.12; 2.1.28 with 3.5.4 to 3.5.6; 3.1.7; 3.4.4 to 3.4.6 with 2.1.27; 3.4.8; 7.15.2. In the scan design: 2.1.19, 2.1.21, 3.1.5 | 7.1, which is also 2.5.9 of the other plan; 7.2, 7.3, 7.5; 8.2, 8.4 |
| Stage 3 | Pre-1.3 and Pre-4.2 first; 2.1.25 with 2.5.12 to 2.5.14; 7.16 | — |
| Stage 4 | 1.7.4, 7.2, 7.11, 7.12, 8.4 | 6.2 of "Phase 6 as the order uses it"; 9.1 |
| Stage 5 | — | 9.1, measured again |
| Stage 6 | 1.6.7; 1.6.8 without `detachable()`; 2.1.23, 2.1.26, 2.5.10, 2.5.11 and 4.1.8 as one piece; 2.6.5; 3.4.7; 4.3.7, 4.3.8, 4.3.10; 4.4.4, which is also 4.5.4; 4.6.5 to 4.6.7; 4.7.3 | — |
| Stage 7 | 1.6.10, 1.8.7, 2.1.20, the journal's side of 3.1.5, 3.9 | — |
| Hash storage | The identity counters of 2.6.6, 2.6.7, 6.5.6 | — |
| Alongside | 1.2.10, 1.3.3, 1.8.6, 2.2.18, 2.5.15, 2.5.17, the rest of 8.2, 8.3.4, 8.3.5, 8.5 | — |
| Later, near-duplicates | 1.7.5, 1.8.8, 2.1.22, the band counters of 2.6.6, phase 5, 6.1 to 6.4, 6.5.4, 6.6 to 6.8, the pairing's part of 8.6 | — |
| `OPEN_ITEMS` | Pre-1.2, Pre-2.7.2, Pre-2.8, Q-SC1 | The timing of 1.1, 1.2 and 2.2; the windowed looks of 1.3, 4.2 to 4.5 and 5.3; 5.1 with a drive that sleeps; the two scenarios of 4.2; the Linux build of 5.4; the first frame of 5.5 |
| With this cleanup | Pre-1.4 | 9.2 |

These are closed:

- by RM11: 7.4 to 7.10, 7.13, 7.17, 2.5.16, Q-G2 to Q-G4, and `STARTUP_PLAN`'s phase 6 but for 6.2 of "Phase 6 as the order uses it";
- by RM10a: 2.3;
- by RM9: 2.1.13, `view_epoch` (2.1.15, 2.2.13), 6.5.5, and 7.1.3 to 7.1.5;
- by RM33's one list of open work: 2.1.24, 4.1.7;
- by RM37 to RM39: Q-S3 to Q-S7, `detachable()` of 1.6.8, and the journal's part of 8.6;
- with no use or no content left: 1.6.9, 1.8.5, 2.1.30, 7.14;
- because something else does the work: Pre-2.4 to Pre-2.6, Pre-3.3, 2.1.16 to 2.1.18, 3.2.4, 3.2.5, 7.3;
- because they are built, though the plan says not: 1.8.9 for the passes, 2.2.17, 2.7, 3.1.10.

And in the other plans:

- `LIVE_SCAN_VIEW_PLAN` 2, its tests for a possible match included, and 3: RM19 and RM28;
- `NTFS_MFT_SCAN_PLAN`:
  - its refusal of an atomic replace for writes into photos: RM53;
  - O1, the probe walk, the question for elevation, the join and temporary files in the helper, and all that takes the raw table and `$Secure` apart, 6.1 included: RM51;
  - O2, its measurements that nobody checked: RM51's own;
  - O3 and the verification walk: RM18 and RM38;
  - O4: RM28 and RM47, since nothing is matched across drives any more, though its text on gaps (c) and (d) was not found;
  - the watch on each library folder that wakes the pass (9.1, the debounce of 9.3, and 9.2b and 9.4 as far as they serve it), with the rejected wait on the journal: RM43;
  - 4.3: RM39; 6.4: done; 1.12d and 1.13: they are `VOLUME_OFFLINE_PLAN`'s;
- `FIRST_IMPORT_FOLLOWUPS_PLAN` C6, C11 and D13, `STARTUP_PLAN` 7.4 and the indexes that `FAST_FIRST_IMPORT_PLAN` sets aside (V2, N): RM27 and RM33; C1, C3 and C9, with 1.4.6 and D18 of `BOUNDED_MEMORY_PLAN`: RM6; C13 for other processes: RM7; what is left of C12: stage 1; R2's interim: stage 6;
- `GRID_LOAD_PLAN` R4, R5 and R8: RM11 and stage 4;
- `LIBRARY_FEATURES_PLAN` 12.2, which finds missing files by their hashes: RM28 and RM46; writing into files only by a setting or on request (1, 3.3, 5.1 to 5.4 and 14), 6.1's proposal to keep names of people out of them, the turn as a new
  file (7.1), the old file of a move in the Recycle Bin (10.5), 9.1's import that never empties the card, and the export that always drops the position by default (8.1 and 14): RM55; 12.1, where undo waits for the history: RM57;
- `MERGE_PLAN` 8, a rating for each file and a root that starts with none, as far as edited versions go: RM56;
- `IMPORT_FAILURES_PLAN` 5.6: RM44, RM12 and RM36;
- `NOTIFICATIONS_PLAN` D1: RM46;
- `SENTRY_PLAN` O1 to O3, O5 and O7, its D1 with the consent and the dialog, and the `crash-handler` and `minidumper` of its D3 used directly: RM52;
- `VOLUME_OFFLINE_PLAN` Q1 and 7.8: RM44; 8.6 and 8.7, which time the list that stage 4 deletes: RM11;
- `PAGED_GRID_PLAN`'s two instances and big folder moves: RM7 and RM6;
- `TYPE_MISMATCH_VALIDATION` 3: RM45; 2: built;
- `FIRST_IMPORT_FOLLOWUPS_PLAN` V3, the CI checks of an old commit: overtaken; V6, the logs of two runs: one log is kept in `D:\PhotoGallery\dev\runs`, the other and both traces are gone;
- `CATALOG_SIZE_PLAN` D1's rule for names that differ by case: RM30; its B2: RM14;
- `VALUE_PROVENANCE_PLAN` 8's fuzz run: RM40. Its phase 9 is done for each phase, with its stage;
- `QT_SENTINEL_SWEEP`'s order against 7.9: RM11.

### Live documents

`tools/check_doc_refs.py` is extended first. A document is a record if it has the record header, and live if not; the two lists in the tool are removed. A plan's short name in the table above counts as its full one. In live documents, links and their anchors are checked, a plan named without a
path must exist, and a file not made yet carries a mark that fails once it exists. Then this file drops its header, and a plan does when its stage, or its work under Alongside, starts, with its line numbers replaced by
names. Plans under Later stay records.

## Open questions

None. A question for the owner that a stage waits for comes here, with the stage and the leaning.
