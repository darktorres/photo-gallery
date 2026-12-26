# Plan: the scan, the journal, and the drive's own table

> Record: content as of commit `26a39a84`, 2026-12-25.

What is left to build so that a scan takes every photo in once, a change shows within seconds, and a drive with many folders is read from its own table of files (the MFT). The [roadmap](../ROADMAP.md) decides how: RM16 cloud files, RM18 and RM38 full scans, RM19 what became of a photo, RM27 the scan's progress, RM37, RM39 and RM43 the journal, RM49 and RM51 the system service and the table.

How the catalog names files, folders and drives is in [CATALOG_MODEL](../reference/CATALOG_MODEL.md), and what NTFS and Windows do is in [NTFS](../reference/NTFS.md).

## Status

| Row | What | Stage | State |
|---|---|---|---|
| 3.5 | The rules for an entry in a module of their own | 1 | Not built |
| 3.8b, 3.8c | An entry's attributes and tag reach the scan | 1 | Not built. The platform's listing has both |
| 3.9, cloud part | Cloud files and folders by RM16 | 1 | Not built |
| 1.15, 1.16 | The tables for a scan, for its folders and for the journal's position | 2, with RM27's | Not built |
| 1.14 | The order of a file's names | 3, with D1 | Not built |
| 2.1 | The check whether a drive's journal can be read | 6 | Not built |
| 3.7 | A row for every folder | 6 | Not built |
| 3.9, links | Following links and mounted folders | 6 | Designed in [MOUNT_POINTS_PLAN](MOUNT_POINTS_PLAN.md) |
| 3.10 | Entries a scan can't place | 6 | Not built |
| 3.11 | Deduplicated files | 6 | Not built |
| 3.12 to 3.16 | What a walk leaves for the journal | 6 | Not built |
| 10.3b | The peak of memory in a scan's record | 6 | Not built |
| 4 | The journal pass | 7 | To be designed here |
| 5.3 | The app's own writes told apart | 7 | RM53's record does it. Tests are missing |
| 9.4, 9.5 | Tests of following a drive | 7 | Not built |
| 7, 8 | The read of the table, and the system service | 7 | RM49 and RM51 are the design |
| 10 | Measurements after both | 7 | Not made |

## Stage 1. What an entry is

- **3.5.** The rules that say what the scan does with an entry stand in `walk.rs` and `skip.rs`. They move into `crates/scan/src/filter.rs`, so that every source of entries uses the same ones.
- **3.8b, 3.8c.** `DirEntry` (`listing.rs`) and `TreeEntry` (`fake.rs`) know only whether an entry has a tag. They get the attributes and the tag, which `pg_platform::dir::Entry` already reads.
- **3.9, cloud part.** A cloud entry is one with `tag & !0xF000 == 0x9000001A`. Whether it is online-only is told by its attributes, not by the tag, which a local file keeps. RM16 says the rest: cloud folders are entered, an online-only photo keeps its row and is never marked missing, and nothing opens it.
- The warning about a catalog in a cloud folder (`sync_folder` in `crates/platform/src/dir.rs`) keeps its list from the environment and adds the folders that Windows has registered.

**Tests:** the tags of a cloud file, a cloud folder, a link and a junction on a made-up listing; a photo that goes online-only and comes back; a folder of ordinary files under the path of a cloud program that isn't registered; and by hand a real Dropbox folder.

## Stage 2. The tables

With RM27's tables, in the one design of the scan:

- a scan's row holds for each volume the journal's ID and the position before the first listing there (1.16);
- a library folder has one position for each volume it spans, and a folder's state in the journal stands beside its row (1.15). None of it is carried into a rebuilt catalog.

## Stage 3. The order of a file's names

1.14. Where one name must stand for a file, it is the first by D1's order: the merged folder's key, the name's key, the exact name, the volume, the file reference. It is worked out when it is read. Today it is the lowest link ID, by `file_link!` (`crates/catalog/src/sql.rs`), and written out again in `baseline.sql` (`thumb_sources`), `pair.rs` and `writers.rs`. The grid's order changes with it.

## Stage 6. The walk

- **2.1.** Whether the journal can be read is found out once for each drive, without writing a file: a recent record is taken, and the folder it names is compared with the one the drive gives for that file.
- **3.7.** Every folder gets a row, also one without photos: about 1.6 million on C:, D: and E: together, 0.2 to 0.3 GB (calculated). The folder tree still shows only those with photos.
- **3.10.** Entries whose place can't be told are counted and named in the scan's result. Nothing below such a folder is marked missing.
- **3.11.** Every file with a tag that is neither a link nor a cloud file is an ordinary file, so a photo on a deduplicated drive is added. Today it never is. Tested with a made-up listing, since this Windows has no deduplication.
- **3.12 to 3.16.**
  - A walk stores, for each volume, the journal's position before its first listing there. A walk that goes on after a stop keeps the first one.
  - It becomes the library folder's position only when a walk of the whole folder is complete, in the transaction that ends the scan, and only if the journal still reaches back to it.
  - Each folder's state is written with its batch.
  - A crash between the marking of missing photos and the end of the scan leaves the old position, and has a test.
  - After a rebuild there is no position. The app offers a scan and doesn't start one (RM38).
- **10.3b.** The scan's record holds the most memory it used, without a limit.

**Tests:** a file changed through its second name, whose first name still lists the old size; a folder the user may not open; two made-up drives with one serial.

## Stage 7. The journal pass

**The design is written here before the stage starts.** RM43 is its core. [BOUNDED_MEMORY_PLAN](BOUNDED_MEMORY_PLAN.md), stage 7, has what one read for several library folders, hard links, access rights and a refused resume need. Still to be written down:

- the tables, and what one transaction holds;
- which reasons of a record mean what: a content reason (`DATA_OVERWRITE`, `DATA_EXTEND`, `DATA_TRUNCATION`), a new file or a new name leads to a read; a change of times or attributes alone doesn't, but can mean that a cloud file has come or gone (RM16);
- how folders that were moved in, or appeared, are listed;
- what the pass shows while it catches up;
- the size of a new journal (RM39).

**Hashes stay true.**

- For its own writes the app works out the hash from the bytes it writes and stores it with them.
- For a change by another program the file is hashed again when it is read again (RM18).
- Tried on 2026-11-14: a write whose date was put back afterwards is in the journal, with its content reason and the file's number. Not tried: a write through a hard link. RM43 says what is known of writes through memory.

**5.3. The app's own writes** are told apart by RM53's record with NTFS's number of the write. Tests: a rating written by the app starts no import; a change by another program just before, during or just after such a write is found, also when size and date are the same afterwards; one that is made while a viewer holds the photo open is found when that closes.

**Tests of the pass** (9.4), beside those of the roadmap:

- two library folders on one volume, with one read of the journal;
- a file created, written, renamed and deleted: each is there within the time, in order;
- a change in a volume mounted inside a library folder;
- a drive without a journal, and what happens after it was told (error 1179);
- the drive's messages in the orders Windows sends them, from a stand-in: asked and refused; asked, going, gone; locked, dismounted, gone. By hand, once: a real USB drive is ejected (9.5).

## Stage 7. The drive's table

RM51 says when the table is read, how the list is asked for, checked and stored, and what the service may hand out. RM49 says what the service is.

- **Access.** A folder that the user may not list is treated as the walk treats it: a failed folder, nothing below it taken in, and nothing below it marked missing. The walk is the measure.
- **A read that ends early** marks nothing missing and sets no position. What it stored stays.
- **Several library folders on one drive** share one read, and each is a scan of its own.
- **A running read isn't started over** for unrelated work. Today a new request stops the round at its next file (`route_scans` in `crates/library/src/coordinator.rs`), and so do turned photos and a changed set of drives. The lane already knows a read that can't be continued (`crates/library/src/inner.rs`). Only a removed folder, the user's stop and the close end it.
- **Today's raw reader is deleted** (`crates/volume`, `crates/platform/src/mft.rs` and its folder, the fuzz target `volume_record`), with its lines in `tools/crate-layers.txt` and [crates/README.md](../../crates/README.md).

**Tests:** on a virtual drive with paths over 260 characters, names outside the basic characters, a file with many hard links, links and a mounted folder, a sparse and a compressed file, a file that is being written, and one made just before the read. Then the comparison with a walk, on the drives and in the order the roadmap names: same files, links, folders and failed folders, by file reference.

## Stage 7. Measurements

- The whole read of E: with its sorting and storing, against 7.8 minutes for the raw read.
- The memory of the service and of the server, the same for a drive ten times as large.
- The time to walk a folder on each kind of drive, for RM51's limit.
- The results go to [NTFS](../reference/NTFS.md) and [IO](../reference/IO.md).

## Refused

| | Why |
|---|---|
| Taking the raw table apart in a program with administrator rights | Windows hands out the same as a list (RM51), so no untrusted bytes are parsed with those rights |
| A helper started when needed, with a question about administrator rights | RM49's service asks once, at the installation |
| Reading the folders' indexes for the listed sizes and dates | 29 minutes more on E:, for values that differ only where the copy is old |
| `ReadDirectoryChangesW` to wake the pass | It needs a folder kept open, drops what doesn't fit, and knows nothing of the time the server was stopped (RM43) |
| Waiting on the journal (`BytesToWaitFor`) | It wakes at every change on the drive |
| A short trial walk before each large scan | RM51 has a limit in folders for each drive |
| Making a new catalog without indexes and with a writer of its own | 100 million files in an estimated 820 s with the app's settings. But no index is left out of a first scan any more (RM27), counts are kept by triggers in one way (RM35), and a stop would lose the whole load |
| Dropping the triggers on new rows | They cost little once a batch is one statement ([CATALOG_MODEL](../reference/CATALOG_MODEL.md)) |
