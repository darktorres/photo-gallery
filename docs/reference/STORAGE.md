# Storage: drive kinds and file systems

How the scanner and the read passes behave on drives other than the library's HDD, investigated 2026-11-01.
**Decision: only NTFS is supported for now.** The file-system table records what would break elsewhere. The behaviour described there is how Windows file systems are documented and
known to behave. Checked 2026-11-13 on this machine: the FAT32 and network-share refusals, and junction and
file-symlink handling on NTFS. Not tested against this code: exFAT, ReFS, and files of a cloud program.

## What assumes NTFS

The scanner (`crates/scan/src/lib.rs`; the listing is in `crates/platform/src/dir.rs`) lists folders with
`GetFileInformationByHandleEx(FileIdBothDirectoryInfo)` and takes each entry's file ID as the file's identity:
`files(volume, file_ref)` is `UNIQUE` (`crates/catalog/src/baseline.sql`), and the scan upserts on it (`ON CONFLICT(volume,
file_ref)`), so a moved or renamed file keeps its row and its analysis. `volume` is the root's 64-bit `FileIdInfo`
serial number, not the 32-bit `dwVolumeSerialNumber`: two volumes can share the low 32 bits (S-17.7 decision 1).

The passes over the originals (import, thumbnails) read in on-disk order, `ORDER BY f.volume, f.file_ref &
0xFFFFFFFFFFFF` (`pg_catalog::work`, and the thumbnail cache's `pending_sql`): the low 48 bits of an NTFS file ID are its MFT record
number. Reads go through `pipeline::run`, with `pg_jobs::pipeline::READERS` (8) as the default reader count; library lanes tune
each pass up to `pg_jobs::tuner::MAX_READERS` (16) unless pinned. The reads are plain `std::fs::File` reads.

A reparse point is not followed. A file with a row keeps it, and gets no content from the listing; a folder is not descended, so its files are kept and not marked missing. An entry with `FileId == 0` makes its folder unreadable, which is reported with the other unreadable folders (S-17.7 decisions 9 and 10).
The unreadable folders, the refused mounts and a refused library folder are kept one row per folder in the catalog's
folder ledger (`folder_failures`), which the inbox shows as one entry; the schema and its rules are in
`crates/catalog/src/baseline.sql` (storage), and the folder ledger is described in the module docs of `crates/catalog/src/roots.rs`.

## Drive kinds (on NTFS)

The two storage-specific choices, MFT order and 8 reads in flight, come from the HDD bench (IO.md "I/O":
either gives ~3× path order).

| Drive           | Behaviour                                                                                                                                                                                                                                                                                                                                             |
|-----------------|-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| HDD             | What it's tuned for: MFT order and queue depth each reach the disk's sequential speed.                                                                                                                                                                                                                                                                |
| SATA SSD / NVMe | MFT order is irrelevant but free. 8 in flight is shallow for NVMe, but IO.md "I/O" already has decoding as the bottleneck above ~1,600 files/s, so an SSD runs at decode speed. A deeper queue (picked from `IOCTL_STORAGE_QUERY_PROPERTY` / `StorageDeviceSeekPenaltyProperty`) is only worth it if a measurement shows readers waiting on the disk. |
| USB HDD         | MFT order still helps. Behind a bridge without UAS (USB mass storage "bulk-only"), there's no NCQ, so the drive can't reorder the 8 reads and the queue-depth gain shrinks; the MFT order is what's left.                                                                                                                                             |

### How the job tells the drives apart

The background job groups the library's folders by physical drive (`pg_platform::drive`): one lane per drive, the lanes
read at once, and folders on one drive stay one stream.

- **The drive** is the set of disks behind a volume (Windows: `IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS`; Linux: the
  block device under the mount, through `/sys/dev/block`). Two volumes that share a disk are one drive, and a volume
  spanning two disks joins both. Disk numbers change at a reboot, so the drive is never stored.
- **The kind** is read from the bus type and the seek penalty. A USB disk's bridge can say "no seek penalty" for a
  spinning disk, so a USB answer counts only when it says the disk spins. A disk whose kind can't be told is `Unknown`,
  which the job treats as an HDD. The kind does not decide the grouping; it tunes the reads.
- **A disk whose backing can't be seen** (a virtual or file-backed disk, Storage Spaces, iSCSI, an unknown bus, on Linux a
  RAID array or a device over several disks) may share a spindle with another such disk, so its drive is unsupported: it gets
  no lane, and its root is refused when it is added (below). Physical drives are not merged with it.
- **If a library folder's drive can't be told**, its root gets no lane, and it is not merged with the other roots
  ([LANES](LANES.md)). Its files wait under the offline notice until the drive returns, and their queued writes wait parked on
  it: the writer releases them when the drive is connected again (a change of the drives wakes it).
- **No setting forces one lane.** On Windows the setups that would need it are refused (below). On Linux a device-mapper
  device over one disk (LUKS or LVM on one disk) is followed to that disk, so it shares the disk's lane.

### How the app learns that a drive came or went

The table of mounted drives is read once at the start and again when the system reports a change (`crates/platform/src/mounts/`). No timer reads it. Measured on Windows 10 (22H2), 2026-12-06:

- **Windows.** `CM_Register_Notification` works without administrator rights, for the arrival and removal of a volume and, for each volume, for its events. A handle opened with access 0 is enough, and can be closed after registering.
- A drive letter or a folder mount that is added or removed is reported by `GUID_IO_VOLUME_NAME_CHANGE` on that volume, 0.1 to 0.25 s after the call, in 24 of 24 tries on NTFS, also with the computer busy. Two earlier runs had one report
  that came 8.6 s late and one that never came, both unexplained. Other file systems were not measured.
- The mount manager's own notice (`IOCTL_MOUNTMGR_CHANGE_NOTIFY`) needs administrator rights.
- A volume keeps its GUID path through a new format, a new label, a detach and going offline, so its serial is read again when the volume reports `DISMOUNT` or `MOUNT`. A clone attached beside its source has another GUID path and the same serial; attached
  alone it has the source's.
- A locked BitLocker drive keeps its mount point, and its identity can't be read (`0x80310000`): it shows as unreadable, not as away.
- **Asking does not wake a disk.** The listing, the volume query and an open with access 0 left a sleeping hard disk asleep.
- **Linux.** `poll` for `POLLPRI` on an open `/proc/self/mountinfo` reports every change. The file is opened before the first read, so no change is lost.

### Which disks are supported (Windows)

Only NTFS on plain physical disks. After the network, removable, link and NTFS checks, the scan's folder check
(`crates/scan/src/refusal.rs`, step 7) asks the drive probe (`pg_platform::drive::Drives`, the same one the lanes use) for the
folder's drive, and refuses an opaque one (`RefusedReason::OpaqueDisk`): a virtual or file-backed disk (VHD, VHDX),
Storage Spaces, a RAID controller, iSCSI, or an unknown bus. The rule is the probe's own (`OPAQUE_BUSES`), not a second
list. A USB disk is taken; its kind is `Unknown`. SCSI and SAS are taken. A probe that can't be read refuses the folder
(`Fact::Drive`). A folder already in the library on such a disk gets the same refusal at its next scan, through the folder
ledger. On Linux an opaque device is refused in the same way (`DriveKey::Unsupported`), and so is a volume without a block
device, such as btrfs, ZFS or overlay.

Not measured: a SATA or NVMe disk behind a RAID driver (Intel RST "RAID On") may report the RAID bus, and be refused.
Every scan test on Windows runs the real check, so a machine whose temp folder is on such a disk fails them.

## Other file systems (unsupported)

| File system                                       | What goes wrong                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | Severity                                     |
|---------------------------------------------------|--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|----------------------------------------------|
| FAT32 / exFAT (SD cards, USB sticks)              | Refused when added or scanned (not NTFS; on Linux, `vfat`, `msdos` and `exfat` by type). The file ID comes from the directory entry, so it is not stable, and FAT's local-time mtimes shift by an hour at each DST change.                                                                                                                                                                                                                                                                       | Refused                                      |
| ReFS                                              | Refused when added or scanned (not NTFS). Its file IDs are 128-bit, and the 64-bit `FileId` collides when one doesn't fit.                                                                                                                                                                                                                                                                                                                                                                       | Refused                                      |
| Network shares (SMB; on Linux, NFS, CIFS and SMB) | Refused when added or scanned: on Windows a UNC path by its text and a mapped network drive by its drive type, as a removable drive is (`crates/scan/src/refusal.rs`). The file IDs come from the server, which may give none or unstable ones.                                                                                                                                                                                                                                                  | Refused                                      |
| An accepted root that reports zero file IDs       | `FileId` is 0. The folder is unreadable and reported with the other unreadable folders, not dropped silently (S-17.7 decision 10).                                                                                                                                                                                                                                                                                                                                                               | Reported                                     |
| OneDrive / cloud-synced folders (on NTFS)         | Their files are reparse points (cloud tags) even when local. A placeholder file that already has a row keeps it and gets no content from the listing. A placeholder with no row is not added at all: the scan's message says it was indexed, but no row is written (checked 2026-11-13 with a file symlink, which takes the same path; S-17.7 decision 9). A reparse folder is not descended. What such files and folders look like in a listing is in [NTFS](NTFS.md), "Cloud folders", and stage 1 of the roadmap changes all of this (RM16). | New placeholders missing; existing rows kept |

On the non-NTFS volumes, masking to 48 bits makes the read order meaningless, which is harmless: queue depth
still helps.

## Linux

The identity is the volume and the inode. The volume is the file system's UUID (`pg_platform::dir`: from the kernel,
or from udev's database, or an ext file system's `f_fsid`, which the kernel builds from it), so a device renumbered at
a restart keeps its files. It is found per entry, because a mount has a device of its own (`/` and `/proc` are two
devices in the tests). A volume without one (procfs, tmpfs, a fuse or network mount, a FAT volume udev doesn't know), or one
another device already holds (a clone of a disk, a btrfs subvolume's device), is refused: a root on it is refused when it
is added and when it is scanned (`RefusedReason::NoStableIdentity`), and a folder under a mount on it is not walked,
since a device number can change across a restart (the owner's decision of 2026-12-03). The Linux tests run in CI on each
commit (the Linux job runs the catalog, scan and platform tests).

- **Birth time** is `statx` btime (`std::fs::Metadata::created()`). A file system that gives none (drvfs) gives NULL,
  and NULL matches any creation time: the file is still the same file by its identity (S-17.7 decision 2).
- **Refused:** NFS, CIFS and SMB roots, by their `statfs` magic numbers (`crates/scan/src/refusal.rs`, from `pg_platform::dir::fs_type`). Their inode numbers come
  from the server and can be unstable or duplicated. FAT (`vfat`, `msdos`) and exFAT roots, as on Windows: they store
  no inode numbers, so the kernel derives each one while the volume is mounted, and a file's number is not the same
  after a remount. The kernel's pseudo file systems (`/proc`, `/sys`, ...). A mount under a root is checked the same
  way (`refusal::check_mount`). `9p` (WSL's drvfs) and tmpfs are refused as unsupported drives, and so is every type that is
  not on the list of local ones (`LOCAL_FS_TYPES`). The other Unix systems refuse every
  root (`refusal::check_root` fails closed). Each refusal is a `pg_model::refusal::RefusedReason`, worded by the client.
- **Bind mounts:** a folder whose identity is already on the walk's path is not descended and is counted as a loop
  (`ScanStats::loops`, S-17.7 decision 11). A folder reached at two paths neither of which is above the other (a bind
  mount of a sibling) is listed at each, and its files have a link at each path, as a hard-linked file has one per name.
- **Open files:** a catalog or thumbnail cache that another process has open is not rebuilt or started over. Each holds
  `<db>.live` shared while it is open, and a rebuild or a start-over takes it exclusively (`crates/dbfile/src/lock.rs`). Before
  S-17 Unit F, Linux moved an open catalog aside and the other process went on writing to the moved file, while Windows
  refused the rename; both now refuse.
- **Tests:** the Linux job runs the whole workspace (`just test`), with the five library tests that were ignored on
  Linux before S-17 Unit F. Two tests need a file that can't be read or written (the borders file, the writeback copy);
  as root that can't be made, so they are skipped there, and the container runs them as the user `pg` (`docker/check.py`), where they check.
- **Timed:** a 10,000-file library scans in about 1.6 s warm and 4.8 s cold on WSL's ext4 disk, and a rescan after
  renumbering pairs every file with its row (`docs/reference/PROFILING.md`, Measurements, 2026-11-07). The Windows run (10,000
  files on `D:`, first scan 1.316 s) and the cold VM after `wsl --shutdown` (1.353 s) are in the same section.
