# The scan, its writes and the instruments: what is left

> Record: content as of commit `26a39a84`, 2026-12-25.

What the first import of E: showed on 2026-12-10, and what is built because of it. What that import was fast by already is in [FIRST_IMPORT](../reference/FIRST_IMPORT.md). The [roadmap](../ROADMAP.md) decides who writes and copies the log (RM6), what a scan keeps in the catalog and how it goes on after a stop (RM27), and that no index is left out of a first scan. It wins where
this file says otherwise. The IDs are kept, since code, plans and the roadmap cite them; one that isn't here is done, replaced or refused.

## Status

Every row is open.

| Stage | ID | Task |
|---|---|---|
| 2 | L12 | One record of a folder from every source: the walk, the read of the drive's table, the journal pass |
| 2 | C4 | The scan's own state is in the catalog, and nothing is cleared row by row |
| 2 | C5 | A job that outlives the close loses nothing it was owed |
| 2 | C7, O21 | The two numbers of the write-ahead log, and a record of each time it starts over |
| 2 | C10, O23 | The close asks everybody at once, and the log shows each of its steps |
| 2 | C14 | Every background write knows its size before it begins |
| 2 | W14 | A batch renews its lease once |
| 2 | X3 | The version upgrade writes only when it has something to do |
| 2 | G1, O2, O11, O14, O27 | The instruments that stage 2's targets are measured with |
| 4 | G6 | The window's thread only shows a state that was read elsewhere |
| 6 | O10, L3 | How busy each drive is, and how many folders are listed at once |
| 6 | W15, W16 | A file's earlier state is checked against the moment of its listing; a root's first walk is known by the root |
| 6 | L2, L5, R1, R2, O8, O13 | Listing ahead on disk, each folder once, and going on after a stop |
| 6 | L10 | Folders listed in the order on disk |
| 6 | X1, W4 | A new drive gets its name at once, and a new folder takes fewer statements |
| 6 | W2, W5, W7, W11, W13, W17 | Speed of the writes |
| 6 | O3 | Folders left out by their name are told |
| 6, until L2 | L8, L9, L11 | Faults of today's listing ahead that L2 ends |
| Alongside | G2, G3, G4 | What a slow handler did, and two texts of the log that mislead |
| Alongside | O1, O5, O6, O7, O12, O15 to O20, O22, O24, O25, O26 | The trace and the snapshots |

## What the run showed

55.8 million files and 112,790 folders in 42 minutes, then stopped by the user. E: is a hard disk of 24 TB.

| Part of the run | Files a second | What limited it |
|---|---|---|
| First 3 minutes | 10,000 to 30,000 | Listing. The folders' records were still in memory from the day before |
| 3 to 10 minutes | 34,000 to 48,000 | The walk's thread: 17 to 23 s of each 30 writing, 7 to 14 s listing large folders again |
| 12 to 17 minutes | 25,000 to 31,000 | One folder of 9.2 million files, listed again and written on the walk's thread, while the workers had nothing to do |
| The rest | 7,500 to 25,000 | The disk: all four workers listing |

- **The walk's thread** waited for listings 42% of the time, wrote 35%, and listed folders a second time 22%. Writing kept it busy to 98%; the waiting and listing hardly used the processor.
- **Listing a folder** took about 9 ms and 0.18 ms for each entry, after opening it, which took 8 to 41 ms. In large folders an entry took 0.06 to 0.09 ms.
- **A write of one file** took 15.9 µs: 7.2 for its link, 3.6 for its row, 1.3 for the commit, 0.8 to look up its number, 0.7 to gather it, 0.6 to mark it as seen.
- **The catalog** took 360 bytes a file, 20 GB in all.

## Stage 2

**L12. One record.** The walk's workers, the read of the drive's table (RM51) and the journal pass hand over the same record of a folder: its place, the moment it was listed, its entries, and what the catalog had of it. The writer and the scan's state don't depend on the source. A writer that stores about 63,000 files a second is three times slower than the drive's
table can be read (about 210,000 records a second), so there the writer is the limit. The design states which speed is wanted, and how one writer reaches it.

**C4. The scan's state.** Two temporary tables hold one row for each file seen. To empty them, SQLite reads every page: 4.4 seconds at 55.8 million files, and more than that inside a write transaction at the end of a complete scan. RM27 replaces them by the finished folders and the links that were expected and not found. It has to cover, as these tables do:

- the folders skipped (`BOUNDED_MEMORY_PLAN` 3.1.7), and how far the pairing is;
- unchanged folders, stored with the next batch, in the transaction that counts them as finished;
- two lanes whose batches mix;
- in-memory catalogs in tests, and two scans on one connection.

Tests: the begin, the end and a stop read no page for each file seen; a pairing killed after each of its pages ends like one that wasn't.

**C5. A job that outlives the close.** `App::shutdown` closes the thumbnail cache and the inbox before it asks whether the job still runs. A walk that ends later can't tell the cache which thumbnails to forget, and its messages are dropped. `drain_pair_outbox` even drops what the cache refused. The table of thumbnails to forget
(`BOUNDED_MEMORY_PLAN` 2.1.28) ends that: a row goes only after the cache has forgotten. The inbox closes after the job's wait.

**C7, O21. The log.** `wal_frames` gives the number of pages in the log and the number copied, where it gives only the first today. "All copied" means that the next write can start the log over, not that it has. If a writer is just changing the log's head, SQLite can answer "busy" with no numbers: the question is then asked once more, and the answer counts as unknown, never as an
error. When the log starts over is guessed today from its size, and one start is missed when the first write after it is larger. It is read from the log's own counter (bytes 12 to 19 of the file).

**C10, O23. The close.** Today one owner after the other is asked and waited for. Each gets two functions: ask to stop, and wait until a time. `App::stop` asks all, then waits for all against one limit (`STARTUP_PLAN` 8.2), and says who is left. The reader and the quick reads are waited for with a limit. The read of a drive's identity can be given up. Each step is a
span with its time and what was left of the limit. Tests: a writer in the middle of a copy, a walk in the middle of a batch and a drive in the middle of a read stop within one limit; one that hangs is named.

**C14. The size of a write.** A batch of the walk is bounded by its entries only, and one of 10,000 entries in 10,000 new folders writes far more than one in a single folder. The bound is worked out before the write begins: rows times pages for a row, by kind (a file, a link, a folder), measured on the probe. A batch above it is cut at the end of a folder. The
pairing's pages and the marking of missing files state theirs too. A bound that is counted while writing doesn't work, since a transaction can't end in the middle of a statement. Test: the pages written by each batch stay under what was stated.

**W14. The lease.** A batch renews its lease in a write of its own and then again in its transaction. The first is removed: 5,086 writes in the run. Its clock starts again only when a batch has written something. The other renewals go through the writer.

**X3. The version upgrade** looks every 30 seconds whether it has work, and deletes its lease each time, though it has none: 86 deletes of nothing waited 5.7 seconds for the lock. It writes only when a step is due, and gives back only a lease it took.

**The instruments.** One change of the records' version for all of them.

- **G1.** A reading in the log is the last one before each snapshot, so a window that was held for 706 ms showed as 0. Three kinds are kept: a level, the greatest value since the last snapshot, and a histogram in steps that double. The time a request waits and the time the window is held go into histograms, which is what the target for
  ratings is measured with. A value that comes while a snapshot is taken counts once.
- **O2.** The processor's time of a step is sampled once a second and given to whatever runs then, which is wrong by half and more. It is counted for each step at its end, in all threads. Steps that run once for each file are left out, since the counting would cost more than they do.
- **O11.** A value that a span learns while it runs doesn't reach its record: of 121 records 117 had none. The tests don't see it, because they read another way.
- **O14.** A snapshot shows, for each step, the processor's time and the longest one since the last snapshot.
- **O27.** The thread that takes the snapshots waits for nothing: it reads published values only. Sizes of files, the process's figures and the drives are read by a thread of their own.

## Stage 4

**G6.** For each message from the library, the window's thread reads the state of the writes and of the lanes, under locks, and can even start the writes' thread again. The thread that receives the messages reads them and hands over the newest state; the window's sets values and compares a few rows. Asking for a state changes nothing any more.

## Stage 6: the walk

**O10. How busy each drive is.** The log has only the bytes of the whole process, from memory included, so nothing says when E: had nothing to do. For each drive the app uses, a snapshot shows the time it was busy, the bytes and reads in each direction, the queue, and what of it is the app's. Windows' own counters for physical disks are read, which changes nothing;
the direct question to the drive (`IOCTL_DISK_PERFORMANCE`) switches counting on for the whole system and is not used. Whether the app's own share can be had without administrator rights is tried first. On Linux it is `/sys/dev/block`.

**L3. How many folders are listed at once.** 4 today (`WORKERS`, `crates/scan/src/walk.rs`). The test, the choice of the numbers and the check on E: are in the roadmap, stage 6, item 1. The test program is new (`pg-driver bench listing`): the walk's own lister and workers without a catalog, with 1 to 32 workers, in the walk's order and in the order of the drive's table, with
larger buffers than today's 64 KiB, and with writing to L2's file.

**W15. An earlier state is checked against the listing.** The walk decides what a file was before when its folder is listed, and writes later. Between the two, a folder can move, or another write can change the file. A folder that moved during a first scan keeps the old values of a file that changed in it, until the next scan. So the batch reads each file's row and its change
number itself, before it writes any folder, and takes them if the number is not above that of the listing. The order matters: moving a folder gives its links new numbers. Then the shortcuts of a first scan save only time, and a wrong guess loses nothing. Tests: a folder moved in the middle of a scan with a changed file in it; a write by the app
between listing and batch; the new name of a file with several names in a moved folder.

**W16. The first walk of a root.** The shortcuts are given only on a catalog without any file, so a second drive's first scan doesn't get them. The scan's row records whether its root held anything when it first began. By RM27 this counts only for a library folder on whose drives the catalog knows no file.

**L2, L5, R1, R2. Listing ahead, and going on after a stop.** One piece of work, since a resume is made of the same parts.

- **The file.** Workers write each listed folder into a SQLite file among the catalog's scratch files, under a key in the walk's order: its record (L12) in pieces of at most 16,384 entries, and its subfolders as the next work, in one transaction. The walk takes them in order. The file is a cache: it is thrown away after a crash, and the catalog knows what
  is done.
- **Its size** is a window. A piece that would go beyond it waits, except one of the folder the walk needs next. If no worker is free, the walk lists that folder itself. So nothing can block for ever, and the file is never larger than the window and one piece for each worker. The window's size is measured first (RM27).
- **Each folder is listed once,** to its end, by one worker. Today a folder of more than 16,384 entries is listed twice: 32 million entries and 551 seconds in the run. If the listing fails, its earlier pieces stay, and what lies below is dropped.
- **Order.** A subfolder is taken only once its parent's listing has ended. The rows get the same numbers as in a walk with one thread. Folders on another device are listed by the walk.
- **A stop** keeps the file while the app runs, and the walk goes on from it. After a restart the folders that were listed and not written are listed again.
- **What stops a walk:** by RM27 only the user, the close, a removed library folder, and a crop or a turn that has to go before it on the drive (RM50), which holds it without ending it. Today a turned photo, a new library folder or a Retry ends the walk, and it begins again at its root.
- **A file that moved while the scan was stopped** is looked up before it is marked missing (RM27).
- **O8, O13.** Every listing ends in one of a few ways (written, cut short, thrown away at a stop), each is counted, and the counts must agree.

It comes after RM6's writer, C14 and W15. The gain on E: is about 510 of the 889 seconds the walk waited, and the 551 of listing twice (calculated).

Tests: the catalog, row numbers included, is that of a walk with one thread, for windows of one piece, a few and any number, with 0, 1 and 4 workers; a slow writer fills the window and no more, also with a folder larger than it; a stop with a full window ends in time; every worker inside a large folder while the walk needs another; a walk stopped, and one killed, at every batch
ends like one that wasn't, and lists each folder at most twice.

**L10. The order on disk.** Among the next 1,024 folders in the walk's order, a worker takes the one nearest to the last on the disk, by its number in the drive's table, or by the place of its index if that can be asked without administrator rights. It is built where L3's test shows a gain of 10%.

**L8, L9, L11** are faults of today's listing ahead, and end with L2: listings are dropped that make no room (`make_room`, `crates/scan/src/pool.rs`), a listing under way weighs the entries it reads and not those it keeps, and listing a large folder again queues behind the workers.

**O3.** Folders left out by their name (`$RECYCLE.BIN`, `System Volume Information`), loops and links are named in the log, a few for each reason, with a list at the end of the walk.

## Stage 6: speed of the writes

Measured with stage 3's filing in place. Figures are from this run, for 55.8 million files.

| ID | What | Expected |
|---|---|---|
| W2 | The trigger on a new link asks for the greatest date among the file's links twice. In the common case, a file's only link with the values the file already has, it needs no read | The link's insert is the largest single cost. The four triggers on inserts are 3.8 to 5.2 of 20 s at 1 million files |
| W4 | A new folder takes 24 statements. Five are enough: its key with its directory, the directory, the parent, the merged folder, the row. The volumes stand in a map for the transaction, and the folders still open are kept | About 5 of 20 s |
| W11 | The batch gives its new files their numbers itself, so that the links are stored without looking each file up again. A file that loses its identity later in the batch gives its staged links to the new one | Not measured |
| W13 | Whether looking up new files in the order of their key helps | Measured first, with file numbers as on E: |
| W17 | Whether the batch is stored straight from memory, without a temporary table | At most 42 of 886 s |
| W5 | Whether a write gets slower as the catalog grows. It rose from 10.3 to 11.2 µs up to 20 GB, unevenly | A measurement with 5 and 20 million files |
| W7 | Why a file takes 360 bytes. Names of 42 bytes on average, stored three times, would explain it | A read of the average length on the user's catalog, if the user agrees. The links' third copy goes in stage 3 (W10, [CATALOG_SIZE_PLAN](CATALOG_SIZE_PLAN.md)) |

**W2's trigger** keeps its two statements in their order, since other triggers rest on it. Before it is changed, a check on the catalog confirms that each file has the values of its latest link.

**X1. The name of a new drive** is asked for when a walk ends (`watch_walks`, `crates/app/src/library.rs`), so a drive found in the middle of a scan has none until then. All code that makes a row for a volume goes through W4's map, which tells the app after the commit. `watch_walks` is deleted.

## Alongside

**What a slow handler did**

- **G2.** The window was held for 706 ms once, and the log names the handler but not its parts. Each part gets its own time, QML apart from Rust. The window's thread never writes into the trace, which can make it wait.
- **G3.** The stage "first lane shown" counted 16 seconds of the user's own time, because the library was empty at the start. It is reached only if there were library folders at the start.
- **G4.** A note on a thread stays after the work it describes has ended: "the catalog is prepared" stood in 81 records. A note becomes the detail of a step and goes with it.

**The trace and the snapshots**

| ID | What |
|---|---|
| O1 | How long a thread waited because the trace's buffer was full: 6,295 waits, counted and not timed |
| O5 | A snapshot shows the time of steps that are still open. A long one appears only when it ends |
| O6 | The trace's second format. Two thirds of its records tie a file to its number and a listing to its folder, two for each, and are written inside the write transaction. One record for each file, written after the commit, so that a batch that is rolled back leaves none. The reader takes both formats |
| O7 | All settings of a scan and of the trace are logged from one place that fails to compile if one is left out |
| O12, O15 | A file can be followed to its folder and its listing. A folder's number in the trace is unique for the run, and tied to the catalog's |
| O16 | The trace holds the processor's time of a step |
| O17 | No record is written while the workers' lock is held. It ends with L2 |
| O18 | The thread that empties the buffers only copies. Compressing and writing get a thread of their own |
| O19 | The time each worker has nothing to do, with the reason, is in the trace |
| O20 | A batch is a unit of its own, with the time of its parts |
| O22 | The log's first record names the build: commit, whether it was changed, profile, compiler. One build script for this and for [SENTRY_PLAN](SENTRY_PLAN.md) |
| O24 | "Paused" names the lane by the number the user sees |
| O25 | A slow snapshot says what it did. After O27 |
| O26 | A step ends only when those inside it have ended. The time a transaction is open is cut off today |

**Refused:** a trigger that stands down while a batch adds its counts itself (RM35). A look-ahead held in memory, which either stops at a fixed number or grows. The look-ahead as a queue in order of arrival, since workers don't finish in the walk's order. Opening folders by their number, which reads the same record. A
file of its own for the scan's state, since a crash between two files can lose a mark and make a photo missing. A column "seen in this scan" on each file.
