# What NTFS and Windows do

Facts that the scan, the journal pass and the read of the drive's table rest on. Measured on this computer (Windows 10 22H2) in November and December 2026, unless another source is named. C: is a SATA SSD with Windows, D: an NVMe SSD, E: the hard disk with the photos.

## A file's number

- The 64-bit number is the record in the drive's table (the lower 48 bits) and a count of its reuse (the upper 16). Asking for a number with an old count fails with error 87, so a new file never passes for the old one.
- The volume's serial has 64 bits (`FileIdInfo`). `vol` shows its lower half. A cloned drive has the same one.
- An entry whose number is 0 can't be known again. Google Drive's drive (FAT32) gives numbers other than 0.

## Listings

- A folder's listing holds a copy of each file's size and dates. The copy is old if the file was changed through another of its names, or is still open. Compared with the files' own records, 526 of 4.6 million entries differed on C: and 6 of 1.8 million on D:.
- The tag of a special entry (link, cloud file) stands in the listing's `EaSize` field.
- **Compressed system files** (WOF, tag `0x80000017`) look like ordinary files in a listing, with their full size.
- **Deduplicated files** have the tag `0x80000013`. Not tried here.

## Cloud folders

Tried with Dropbox, 2026-12-02:

- Windows names the registered cloud folders (`GetCurrentSyncRoots`). The top folder itself has no tag.
- Everything below has a tag for which `tag & !0xF000` is `0x9000001A`: folders `0x9000E01A`, files `0x9000601A`. **A file keeps its tag when its content is on the computer,** so the tag doesn't tell whether reading it downloads anything. The attributes do: `OFFLINE`, `RECALL_ON_DATA_ACCESS`, `RECALL_ON_OPEN`.
- OneDrive's folder here isn't registered and holds plain files.

## The journal

- **Without administrator rights** it is read with `FSCTL_READ_UNPRIVILEGED_USN_JOURNAL` (`0x903AB`), on a handle to the volume's root folder. Microsoft doesn't describe it; it stands in the SDK's `winioctl.h`. A handle to the volume itself gives error 1.
- Its records have no names. They have the file's number, its folder's, the reason and the attributes. They also cover files and folders the user may not open.
- A position in the middle of a record gives error 87. A drive without a journal gives 1179. A volume that isn't NTFS gives 1.
- **`FirstUsn` is the lower limit.** `LowestValidUsn` reads 0 here.
- A new NTFS volume has no journal. One that is deleted and made again has another ID.
- **Records are there at once:** 1 to 18 ms after a create, a write, a rename or a delete, and always above the position asked for before. One took 242 ms.
- **What it costs:** 317 bytes for a small new file, 6.5 KB for 10 MB written in pieces of 64 KB. An idle C: writes 12 to 13 MB an hour and D: 2.5 MB, so 320 MB last about a day on C:. E: writes nothing by itself.
- A volume mounted in a folder has its own journal, read through that folder. The outer volume records only that the mount came or went.
- The read with administrator rights gives names too, and needs two privileges (backup and manage volume). It isn't used: one way for everybody is tested once.

## The drive's table

| | C: | D: | E: |
|---|---|---|---|
| Records | 5.8 million (5.9 GB) | 17.7 million (18.1 GB) | 98.2 million (100.5 GB) |
| Read raw, in order | 13 s | 28 s | 7.8 minutes |
| Folders | 827,945 | 225,391 | 587,166 |
| Different access rights | 8,948 | 93 | 42 |
| Folders the user may not list | 8,708 | 15 | 10 |
| All folder indexes | 2.3 GB, 12 s | 0.5 GB, 6 s | 35.7 GB, 29 minutes |

- The app asks Windows for this table as a list and doesn't read it raw (RM51 of the [roadmap](../ROADMAP.md)). The raw read is its lower limit in time.
- **Low priority for reads** (`FileIoPriorityHintInfo`): Windows does a handle's low priority reads one at a time. The same 32 random reads at once took 143 to 148 s at low and 55 s at normal priority on E:. Large reads in order aren't slowed.
- Reading on through gaps gains nothing on a hard disk: 149 s against 147 s.
- A file whose times are set by a program has them in its record at once. The copy beside its name in the record stays old.
- **Replacing a file** by renaming another over it gives the path another number, and a second name of the old file keeps the old content.

## Ejecting

- A volume isn't ejected while a program holds a folder on it open. `CM_Register_Notification` tells of the wish, so the program can close it.
- A virtual disk refuses to be ejected for a reason of its own, so ejecting is tried with a real USB drive.
