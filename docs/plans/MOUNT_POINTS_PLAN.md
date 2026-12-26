# Mounted folders and links

> Record: content as of commit `26a39a84`, 2026-12-25.

What is left of making a library folder work wherever its drive is mounted. The mount table, the root as a volume with a place on it, and the check that a root is still on its volume are built (`crates/platform/src/mounts.rs`, `crates/scan/src/run.rs`).

## Status

| # | Work | Stage of the [ROADMAP](../ROADMAP.md) | State |
|---|---|---|---|
| 1 | The library panel shows the state of each library folder | 1, part 3 | Not built |
| 2 | A mounted folder can be a library folder | 6, item 1 | Not built. It is refused as a link |
| 3 | Links inside a library folder are followed | 6, item 1 | Not built. Every one is skipped |
| 4 | A library folder has files on several volumes | 6, item 4 | Not built |

## 1. The states of a library folder

There; its drive is away; the folder is gone while its drive is there; another drive is in its place. A folder in one of the last three gets no background work. The state is a field of the folder's row in the list's model. For another drive in its place
the panel offers "Locate…" (RM28).

## 2. A mounted folder as a library folder

- **How it is told.** `GetVolumeNameForVolumeMountPointW(path + \)` succeeds on a volume's root and fails on a junction (error 87), an ordinary folder (4390) and a cloud folder (123). The reparse tag does not tell them apart: junctions and
  volume mounts share `0xA0000003`. On a mounted folder itself the call is expected to succeed and is tried first.
- **The check accepts it** when it is a volume's root; every other link given as a library folder is resolved to its target before.
- **The file system is asked of the volume,** not of the opened folder. A folder opened without following the mount answers for the drive around it, so a FAT32 or exFAT disk mounted under an NTFS folder would pass as NTFS.
- A disk with a drive letter too is expected to be stored under the letter.

## 3. Links inside a library folder

A junction, a symbolic link and a mounted folder are followed, for folders and files alike, when the target passes the checks of a library folder (RM44). A link whose target does not is recorded with the reason and skipped.

- **By the tag, from the listing.** `0xA000000C` is a symbolic link, `0xA0000003` a junction or a mounted folder. Every other tag is no link; cloud entries are RM16's. The listing already gives the tag, so nothing is opened to tell.
- **Never by comparing paths:** below a followed link every entry's real path differs from the one walked.
- **The link's own text is read first,** without opening its target. What does not lead to a local drive is refused (stage 6, item 4), since opening it could connect to a network address.
- **A folder link becomes a folder to list,** under the link's path. Its volume and number come from the opened target, and so do those of everything below it.
- **Loops.** The numbers of the folders on the way down are kept, the library folder's own included, so a link back to one of them ends there. A link to a folder above the library folder is refused. On Linux two links that point at each
  other fail with `ELOOP`, which is recorded as a folder that can't be read.
- **A file link** takes the target's volume, number, size and date. The listing gives the size 0 for one. A file reached by two paths is one photo with two names.
- **A target that is away later** keeps its photos, by RM47.

**Tests:** each kind of link to a good and to a refused target; a loop, a link to the library folder itself, and one to its parent; one file through two links; a target that is away at a later walk. A junction needs no rights to make, a symbolic link on
Windows does. In the Linux container links need none, and mounts need `docker run --cap-add SYS_ADMIN --user root`.

## 4. Files on several volumes

- After a complete walk the catalog knows the volumes a library folder spans: its own, and those of its mounts and followed links. The lists, the totals, the lanes, and what holds or wakes them go by these volumes.
- Today a mount inside a library folder on Linux is walked, and its files get their own volume, but every list goes by the library folder's volume. So these files are never imported, and the bar never reaches its end.
- A volume that is not mounted adds nothing until it is.
