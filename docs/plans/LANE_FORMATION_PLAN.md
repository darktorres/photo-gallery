# Lane formation: act only on known drives

> Record: content as of commit `6933bb76`, 2026-12-16.
> The code of this plan is done (`40f88a10`, `f04370f2`). The finished phases, the design and the test lists were removed on
> 2026-12-16; their text, with the phase numbers code comments cite, is in `6933bb76:docs/plans/LANE_FORMATION_PLAN.md`. Left
> here: what is open, the decisions (code comments cite them by number), and the known limits.

## Status

| Open | What                                                                                  | Needs                                   |
|------|---------------------------------------------------------------------------------------|-----------------------------------------|
| 1    | See the rows of folders with no lane on screen, and review their wording              | the user, a windowed run                |
| 2    | Read a partition table's identity from a real disk with no serial number (D-L29)      | such a disk                             |
| 3    | The replug test (D-L22, D-L29)                                                        | such a disk, and an explicit request    |
| 4    | A mapped network share is refused at add, and gets no lane (D-L9, D-L20)              | a mapped share                          |
| 5    | A real two-drive run (`V5` in `MULTI_DRIVE_LANES_PLAN.md`)                            | the user's drives, an explicit request  |
| 6    | A removed root that is added again can start a second probe while the first is blocked | the user's decision on the proposed fix |
| 7    | `just check-linux` on the work since `40f88a10`                                       | a request                               |

Status is kept here only. A row goes when it is closed.

## Open work

1. **The rows' wording** (`crates/wording/locales/en/text.ftl`, `msg-unlaned-*`; the rows are made in `lane_model.rs`,
   `unlaned_row`):
   - `Waiting for its drive to answer (42 s) · D:\Photos`
   - `Waiting for the work on E: to stop · D:\Photos`, or `Waiting for other work on its drive to stop · …` when that drive has no label
   - `Waiting to read which drives are paused · D:\Photos`
   - `Its drive can't be read · D:\Photos · <the drive's error>`
   - `Folder not found · D:\Photos · <the ledger's reason>`
   - `Not read · D:\Photos · <the ledger's reason>`
2. **The partition table's identity on a real disk.** D-L29 asks that the read be verified on this machine before it is trusted. No
   record of that was found: the one recorded run of the drive query here (2026-12-14) is older than D-L29, and every disk in it has a
   serial number, so the table is not asked. The parsing and the keys are tested on made-up layouts (`drive.rs`).
3. **Replug test.** Two volumes on a disk with no serial number, unplugged and replugged, with the disk number, the partition table's
   identity and the volume GUIDs compared before and after. The lane must be the same one.
4. **Mapped share.** The probe asks for the drive type of the volume's root (`drive.rs`, `DRIVE_REMOTE`). This machine has no mapped
   share to check it on.
5. **Two drives.** See `V5` in `MULTI_DRIVE_LANES_PLAN.md` for what the run checks.
6. **Removed roots and re-add.** The coordinator's `route` drops a removed root's probe entry (`reg.probes.retain`), so a root that is
   added again can start a second probe thread while the first is still blocked. Proposed, not decided: keep the entry until its thread
   answers.

## Decisions

Each is the rule as it is now, with its amendments taken in. All were confirmed, agreed or approved by the user (2026-12-14 and
2026-12-15), but for D-L10's Linux part, which records what the code does (2026-12-16).

- D-L1. A root whose drive is unknown forms no lane, and the lanes of known roots keep running.
- D-L2. A probe has no deadline: it waits for the answer or the error.
- D-L3. A lane's volume set is always `Only`, and it lists only its roots' folders (D-L14).
- D-L4. Error answers are retried on the capped backoff, and only errors are retried.
- D-L5. The option that forced one lane is not built.
- D-L6. A root with no lane shows its state in the lane list.
- D-L7. Per folder, not per volume: a folder whose readability or drive is unknown is not in its lane's list, and its volume's other
  folders keep their lane. The mechanism is D-L14.
- D-L8. On a change of a root's place: if the new drive is the lane's drive, the lane keeps the root, its progress and its membership,
  and re-keys. If the drive differs, the root leaves the lane, and a lane with no roots retires.
- D-L9. Network shares get no lane: a mapped share, a UNC path, or a volume whose drive type is remote.
- D-L10. Opaque and virtual disks get no lane: Storage Spaces, RAID, iSCSI, unknown buses, and file-backed virtual disks. Nothing
  follows a virtual disk to its host. On Linux a device-mapper device over one disk or partition (LUKS, LVM on one disk) is followed to
  that disk; an md device, and a device over several, is opaque.
- D-L11. Superseded by D-L22 and D-L29: a disk number is not a key.
- D-L12. A waiting root shows what it waits for, and for how long since its probe started. It acts on nothing: no cancel, no timeout.
- D-L13. Admission is per disk: a new lane starts on a disk only when no live or retiring lane holds it. It waits with no timeout and
  no cancel, and the coordinator never waits in its place.
- D-L14. A lane's list is filtered by folder: only the folders of its roots. Its total is of the same files
  (`LANE_TOTALS_PLAN.md`, D12).
- D-L15. A probe's panic is an error answer, retried on D-L4's backoff. An answer of a probe that is no longer the running one is
  dropped.
- D-L16. Identity is matched per disk: a volume joins a lane when any of its disks is among the lane's. A failed identity query is an
  error answer, retried, and not a disk with no identity.
- D-L17. Superseded by D-L22.
- D-L18. A volume with no block device on Linux (btrfs, ZFS, overlay) is `Unsupported`, with its reason, and not `Unknown`.
- D-L19. A folder missing on a mounted volume is a state of its own, `FolderMissing`, retried on D-L4's backoff and shown with its
  reason. It is refused into the folder ledger at once, forms no lane, and its scans wait apart until it is back, so the job goes quiet.
- D-L20. A root on an unsupported drive is refused at add. One that becomes unsupported later shows its reason in the lane list.
- D-L21. A root's files are the files with a link in its subtree, found by descending the folder tree from the root's folder. Nothing
  stores a root on a file, a link or a folder for this.
- D-L22. A disk with no identity of its own is keyed by its volumes' GUIDs, and not by its number. Since D-L29 this is the fallback,
  for a disk whose partition table names nothing.
- D-L23. A pause follows the disk: a replacement lane on a paused disk starts paused. Amended by D-L27.
- D-L24. A retirement whose thread cannot be started leaves its lanes in `reg.retiring` and joins them on a later round. The
  coordinator never waits on a lane's stop.
- D-L25. A root on a Linux volume with no block device is refused at add, by its drive key as on Windows, and not only by its
  file-system type. Extended by D-L28.
- D-L26. Admission is decided from the disks each lane claims (holds, or is about to take). A shrinking lane holds the disks it gives up
  until its round ends. A growing lane waits while a retiring lane holds a disk it is taking.
- D-L27. A pause is stored, keyed by the disk's identity (D-L29), and survives a restart. It is cleared when the user resumes the lane,
  or when no root remains on the disk. A paused disk that is unplugged shows a row.
- D-L28. Refusal on Linux also covers: (a) a root that is on an unsupported drive at its next scan, which the coordinator refuses into
  the folder ledger as it does a missing folder (D-L19), with nothing deleted; (b) WSL drive roots (the 9p file system, `/mnt/c`), until
  their disk identity is verified; (c) tmpfs, which is memory and not a disk.
- D-L29. A disk with no serial number is keyed by its GPT disk GUID, or its MBR signature where there is no GPT. A reformat does not
  change it. Volume GUIDs are the fallback only (D-L22), and then D-L26 applies. The read is verified on this machine before it is
  trusted: see open work 2.

## Known limits

- **A hung probe stops its root, not the library.** The root gets no lane and no reads, and it is not asked again while the probe runs
  (D-L2). If the call never returns, the root stays without a lane until the app restarts; its row shows the wait. Quitting does not
  wait for it.
- **A hung read holds its disk.** A new lane on that disk waits until the read returns or the app restarts (D-L13); the waiting row
  names the lane. Other disks are not affected.
- **Unsupported drives are not read at all** (D-L9, D-L10, D-L18), so local btrfs and ZFS libraries are not read on Linux.
- **Filter drivers and file-system lock waits have no found bound.** Probes and reads can block in those layers. The watchdog logs a
  stalled thread as a warning, and nothing is cancelled.
