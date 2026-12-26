# Drives that are away: what is left

> Record: content as of commit `26a39a84`, 2026-12-25.

The mark on photos whose drive is away or can't be read is built, and so are the live table of drives and what follows it (`crates/platform/src/mounts/`, `crates/app/src/mount_watch.rs`). How the app learns of a drive is in
[STORAGE](../reference/STORAGE.md). Small tests that are left are in [OPEN_ITEMS](OPEN_ITEMS.md).

## Status

| # | Work | Stage of the [ROADMAP](../ROADMAP.md) | State |
|---|---|---|---|
| 4.8 | Closing the app waits for the thread that adds a folder | 1, part 2 (the close) | Not built: the thread runs on by itself |
| 6.8 | A job of crops looks at the drives again for each file | 1, part 2 | Not built: it keeps one view of the drives for the whole job (`crates/library/src/coordinator.rs`) |
| 10.10, 13.10, 13.11 | A photo whose rating, verdict, mark or turn can't be written yet says "waiting for drive X" | 1, part 2 | Not built |
| 10.11, 13.12 | The removal of a library folder says why it waits | 1, part 3 | Not built |
| 7.7 | The guard that lets go of a drive before it is ejected | 7 | Not built |

## Waiting for a drive (stage 1)

- A rating, a verdict, a mark and a turn stay allowed on a photo whose drive is away. The photo says which drive they wait for, not "failed" and not "turning…".
- The line for writes is one line today, which any later successful write clears while others still wait. It says the reason: not connected, away, or locked and unreadable.
- The removal of a library folder and "Discard" name the drive they wait for.
- All of these get their words from one place, `Reachability` in `crates/platform/src/mounts.rs`.

## The guard (stage 7)

A program that holds a drive open keeps it from being ejected. The journal pass holds nothing open between two looks (RM43), so the guard is for what does: the system service's read of the MFT, and a listing under way.

- **What it is:** `guard(handle, callback) -> Guard` beside the Windows source in `crates/platform`, on the same registration with Windows (`CM_Register_Notification`). It reports that an eject is asked, that it failed, and that the drive is gone.
- **The callback closes the handle at once,** on Windows' own thread. It never ends its registration there, since that waits for the callback, and it always answers with success, since any other answer forbids the eject. A panic must not leave it.
- After a failed eject, or when the drive is back, the work opens the drive again.
- **Measured:** an open folder or an open volume keeps `FSCTL_LOCK_VOLUME` from succeeding (access denied), and it works once the handle is closed. Cancelling a read is not enough. `FSCTL_DISMOUNT_VOLUME` succeeds either way.
