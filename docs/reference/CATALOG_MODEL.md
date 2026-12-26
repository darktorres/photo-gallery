# How the catalog names files, folders and drives

What a row stands for, and the rules its writers keep. The tables are in `crates/catalog/src/baseline.sql`. When two names are one name is in [NAMES](NAMES.md).

| Table | One row is | Known by |
|---|---|---|
| `volumes` | A drive's volume | Its 64-bit serial (`FILE_ID_INFO`); on Linux the file system's UUID |
| `files` | A file, with its rating, analysis, turns and what waits to be written | Volume and file reference |
| `links` | One name of a file in one folder. A hard link is a second row | Folder and exact name; not unique |
| `directories` | A folder's identity | Volume and file reference |
| `folders` | A place where a folder is listed | Its parent and its name's key |
| `mfolders` | The same place on all drives, for the folder tree | The place's key, without the drive |

## Paths relative to their volume

- **No drive letter is stored.** A location is a volume's serial and a path without a letter (`crates/model/src/location.rs`). Library folders, folders, waiting writes, temps, failures, leases and notifications all hold locations. A drive with another letter, or mounted in another folder, keeps every row.
- **A full path is made only where a file is opened or a path is shown,** by `MountTable::full` (`crates/platform/src/mounts.rs`). A path that comes in, such as a picked folder, is turned into a location there. The catalog holds no table of drives, so its tests need none.
- **A drive that is mounted nowhere** is not connected. Its photos keep their rows and are not missing.
- **Two locations are one** when volume and place are one. A key is the volume's serial followed by the place's key, so all folders under one folder are one range on one volume.
- **A folder's volume is that of the library folder it is listed under,** also below a followed link or a mount inside. Its files have the volume they are really on.
- Saved cropped copies go into a folder named by the drive's label, or by its serial if there is no label or another drive has the same (`VolumeFolders` in `crates/crop/src/lib.rs`).

## Folders are one tree per volume

- **The tree begins at the volume's root,** the one row without a parent. Every other row has its parent's row, so the folders above a library folder have rows too. Adding a library folder around another one changes no parent.
- `parent_id`, `name` and `name_key` are the truth. `path`, `path_key` and the merged folder are worked out from them (`crates/catalog/src/tree.rs`), and nothing else writes them.
- **Place and identity are apart,** since one folder can be listed at two places through a link.
- **A moved folder** is noticed when a walk enters a place it has no row for. If the folder's old place no longer holds it, the row moves with everything below it (`move_folder`). If it still does, the new place is a second listing. An old place that can't be read, is on another volume, or is under a library folder that is being scanned counts as still holding it.
- **A folder whose name changed only in case** keeps its row and takes the new spelling (`respell`).
- **Rows go from the bottom up.** A folder's row is deleted when it has no names, no folders below it, and no other row names it.
- **Two rows that turn out to be one place** are joined by one function (`merge_folder`), down through their subfolders.
- Only folders with photos, and those above them, have rows today. From stage 6 on every folder has one: 827,945 on C:, 225,391 on D:, 587,166 on E: (2026-12-02).

## Links

- **Every name is a link of its own,** also under two library folders. A hard-linked photo is in the grid once in each of its folders; its rating and analysis are the file's.
- **A name the file has no link at** either moved there or is a further one. The disk is asked whether the places of the file's other links still hold it. The first that doesn't is the link that moves.
- **A link that a scan didn't find** is deleted if its file has another one, and else kept and marked missing. A file is missing when all its links are. So a missing file keeps its last place, by which it is found again.
- **Size and dates** are stored for each link as the listing gave them. The file's own are those of its present link with the latest date, then the largest size. Triggers do this (`links_file_inserted`, `links_file_updated`, `links_file_deleted`), and no statement writes these columns, or `missing`, in `files`.
- **Removing a library folder** deletes its links. A file with a link elsewhere stays.

## The content's number

`files.content_gen` counts up when size or date changes, and with each write of the app's own. What is derived from a file (analysis, thumbnail, an image's address) stores the number it was made from, beside size, date and turns. So a file rewritten with its old date isn't taken for unchanged.

## Writing a scan

- New files and links are put into a table in memory and written by one statement for each table and batch. With the triggers that took 71 to 89 ms for 4,000 new files, against 565 to 588 ms one by one.
- A known row that didn't change is only marked as seen. One that did is updated alone.
- The columns a writer must decide (`pending`, `seq`, `changed`, `content_gen`) have no default, so a statement that forgets one fails.
