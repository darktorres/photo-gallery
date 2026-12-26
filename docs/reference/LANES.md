# Lanes: one stream of work for each physical disk

How the background job shares the disks, and the decisions behind it. A lane is a thread that scans and processes the library folders on one physical disk. The lanes run at the same time, and folders on one disk go one after the other, since two
readers fight over a disk's head. The code is in `crates/library` (`lanes.rs`, `coordinator.rs`, `lane.rs`) and `crates/platform/src/drive.rs`; which disks are taken is in [STORAGE](STORAGE.md).

Code cites the decisions by number: `D-L` those on forming lanes, `D-T` those on totals, `D-M` those on the lanes as a whole. The [ROADMAP](../ROADMAP.md) changes some of them, as marked. In comments a `D` alone is one of three things:

- **D11 to D13, D15, D17 to D21 and D23** about totals, marks and lists are D-T11 to D-T23 here.
- **"Section 1, D1" to "D6"** and **"section 10, D1" to "D14"** are under [Removing a library folder](#removing-a-library-folder) and [Errors of a pass](#errors-of-a-pass), and so is a bare number in the same file.
- **The others** are in [BOUNDED_MEMORY_PLAN](../plans/BOUNDED_MEMORY_PLAN.md), such as D18 for the write-ahead log.

## The lanes as a whole

- **D-M1.** One lane for each physical disk, and each runs the whole sequence of passes. Splitting each pass by disk instead was refused: a fast disk could then not run ahead of a slow one.
- **D-M3.** A disk whose kind can't be told is treated as a hard disk, and one behind a bus that lies about it is never taken for an SSD.
- **D-M5.** Each lane has its own stop. A stop of the whole job goes to every lane.
- **D-M7.** Messages are put together by the coordinator. They name the disks in their text, never in their key.
- **D-M8.** A crop holds only the lanes that own its photos' volumes.
- **D-M9.** The lanes share the processor by permits, granted in the order of arrival (`CpuGate`).
- **D-M10.** Every work list is served by an index, volume by volume.
- **D-M11.** A pause is for all lanes or for one.

Not done, by decision: a lane for each partition or each folder; the physical disk stored in the catalog, since its number changes at a restart; a common account of bytes for several lanes, which could block them against each other.

## Forming lanes

- **D-L1.** A library folder whose drive is unknown forms no lane, and the lanes of known folders keep running.
- **D-L2.** A probe has no deadline: it waits for the answer or the error. RM36 changes this in stage 6: after 10 s the folder says that it waits, and a new probe can be started.
- **D-L3.** A lane works on a stated set of volumes, and lists only the folders of its library folders (D-L14).
- **D-L4.** An answer that is an error is asked again with a growing wait, and only errors are. RM36 adds the probe that does not answer.
- **D-L6.** A library folder without a lane shows its state in the list of lanes.
- **D-L7.** Each folder counts for itself: one that can't be read is not in its lane's list, and the others on its volume keep their lane.
- **D-L8.** When a folder's place changes and its disk is the lane's, it stays in the lane with its progress. If the disk differs it leaves, and a lane without folders ends.
- **D-L9.** A network share gets no lane: a mapped share, a UNC path, or a volume whose type is remote.
- **D-L10.** A disk whose real place can't be seen gets no lane: Storage Spaces, RAID, iSCSI, an unknown bus, a virtual disk in a file. Nothing follows a virtual disk to its host. On Linux a device-mapper device over one disk
  (LUKS, LVM) is followed to it; an md device, or a device over several disks, is not.
- **D-L12.** A waiting folder shows what it waits for and for how long. It acts on nothing. RM36 changes this in stage 6: a stuck probe is cancelled before a new one starts.
- **D-L13.** A new lane starts on a disk only when no other lane, one that is ending included, holds that disk. The coordinator never waits for it.
- **D-L14.** A lane's list holds only the files of its library folders, and its total is of the same files (D-T12).
- **D-L15.** A probe that panics has given an error. An answer from a probe that is no longer the running one is dropped.
- **D-L16.** A volume joins a lane when they have a disk in common. A question about identity that fails is an error, not a disk without an identity.
- **D-L18.** A volume without a block device on Linux (btrfs, ZFS, overlay) is not supported, and says why.
- **D-L19.** A folder that is missing on a connected drive is a state of its own, asked again with a growing wait. It forms no lane, and its scans wait apart, so the job goes quiet.
- **D-L20.** A folder on a drive that is not supported is refused when it is added. If its drive becomes so later, the list of lanes says why.
- **D-L21.** A library folder's files are those with a name below it, found by going down the folder tree. The catalog keeps the folders below each one (`folder_roots`).
- **D-L22.** A disk without any identity of its own is known by its volumes' GUIDs, never by its number.
- **D-L23, D-L27.** A pause belongs to the disk. It is stored, holds after a restart, and ends when the user resumes the lane or no library folder is left on the disk. A paused disk that is unplugged keeps its row.
- **D-L24.** A lane whose end can't be started yet is ended in a later round. The coordinator never waits for a lane to stop.
- **D-L25.** On Linux too a folder is refused by its disk, not only by its file system.
- **D-L26.** Whether a lane may start is decided by the disks that each lane holds or is about to take. A lane that gives up a disk holds it until its round ends.
- **D-L28.** On Linux these are refused too: a folder found on an unsupported drive at its next scan, with nothing deleted; a Windows drive seen from WSL (9p); and tmpfs, which is memory.
- **D-L29.** A disk without a serial number is known by its partition table: the GPT disk GUID, else the MBR signature. A new format does not change it. The volumes' GUIDs are the last resort (D-L22).

## Totals and progress

- **D-T1, D-T2.** A lane's total is the number of files its list will give, for its library folders, read in one state of the catalog.
- **D-T3, D-T17.** Triggers keep the counts, in rows for each different set of library folders that a file's names reach (`root_sets`). A lane's total is the sum of the rows that name one of its folders. Each file is in one row, so the
  sum is exact, and the number of rows does not depend on the number of files.
- **D-T4.** A catalog of an older version is counted after it opens, in the background, in batches that go on after a stop.
- **D-T6.** Thumbnails and placeholders have no known total and show their name only.
- **D-T8, D-T11, D-T15, D-T20, D-T21, D-T23.** A file that could not be read is marked for the current run, apart for each pass, and the list and the total leave it out. A run is one start of the app. The mark goes when the content
  changes. RM12 replaces all of this in stage 6 with one list of waiting files.
- **D-T10.** A pass's progress does not survive a quit. The next start begins with the work that is left, exact at that moment.
- **D-T12.** The list and the total are of the same files. Tests in `crates/catalog/src/cursors.rs` hold them equal.
- **D-T13.** Progress is kept for each volume and pass, not for each lane. A lane's bar is the sum, so a lane that joins another or ends moves no progress.
- **D-T18.** A work list has no "all": the caller names the library folders on connected volumes.
- **D-T19.** The count for borders leaves out files whose thumbnail failed, as its list does.

**Limits.** A bar can stop short of its end when a file leaves the list after the pass has begun. A bar for two joined lanes can stand behind the one that was further.

## What can block

- **A probe that never answers** stops its library folder and no other. **A read that never returns** holds its disk until it does, or until the app is started again.
- Windows ends a request to a disk that has stopped answering after its own time limit and resets the disk ([Event 129](https://learn.microsoft.com/en-us/archive/blogs/ntdebugging/understanding-storage-timeouts-and-event-129-errors),
  [Event 153](https://learn.microsoft.com/nl-nl/archive/blogs/ntdebugging/interpreting-event-153-errors), [Event 154](https://support.microsoft.com/en-us/help/2806730)). That limit does not hold for what lies above the disk: filter drivers and
  file-system locks have none that is known.

## The job itself

- From the moment a removal of a library folder begins, no lane starts work on a file in it, and no write lands on one.
- Scans run when a folder is added or when the user asks.
- A pass or round that fails is tried again with a growing wait, without end, and said once.

### Removing a library folder

Cited as "section 1".

- **D1.** The removal hides the folder's files in batches while the lanes on its volumes are held. It waits for the round they are in.
- **D2.** Only the volumes of the folder's files are held. A folder without any holds every lane.
- **D3.** When one of two similar photos is deleted before their pair is stored, nothing is stored, and it is no error.
- **D4.** The grid is told when the files are hidden, and again at the end.
- **D5.** Removals that an earlier run left hold their volumes before any lane starts.
- **D6.** A lane that is made during a removal waits for it too.

### Errors of a pass

Cited as "section 10".

- **D1, D3.** A pass that stops says whether the pipeline failed (a panic, a lost file) or the pass itself, with the pass's own error, also when it could not start.
- **D2.** Each file travels with its result, so nothing is looked up by its place.
- **D4.** What goes wrong with one file is that file's failure: not decodable, not readable, or a panic. Anything else ends the pass.
- **D5.** What makes the thumbnails is handed to the pass, so a test can hand it one that fails.
- **D6.** A pass that stops also says what it had done, and that is reported.
- **D7.** For thumbnails and placeholders: a cache that can't store or can't be read is told as that. An error of the catalog ends the round.
- **D8.** One bad row in the cache counts as a missing thumbnail and is made again.
- **D10.** The files to make are found by going through the catalog and the cache side by side, in the order of file IDs, never by a list of all of them.
- **D11.** Thumbnails without a photo are found in the same way, up to the highest ID at the start.
- **D12.** When clearing them fails, the user is told, and it is tried again. The removal itself has not failed.
- **D14.** When a scan recognises a photo, the thumbnail of the row it drops is forgotten at once.

### Not built, with the reason

- **Splitting a failed batch to find the bad file.** Each file is checked against the catalog inside the batch's transaction, so a stale one is skipped. A batch that fails is an error of the round.
- **A table of leases for work, with a heartbeat.** Every write of a walk checks its lease in its own transaction, so a walk that lost it writes nothing more.
- **Hiding a removed folder's files with one statement that skips the triggers.** Measured on the real code, it was not faster.
