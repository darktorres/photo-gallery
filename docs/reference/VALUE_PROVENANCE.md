# Where values come from, and why types check them

The reasons behind [VALUE_PROVENANCE_PLAN](../plans/VALUE_PROVENANCE_PLAN.md): which input is not trusted, what must never happen, and why the check is a type and not a tool that follows values. Tried with small programs outside the repository and with the tools' own sources, in November 2026.

## The answer

The question was whether a value can be followed from where it enters (a file's bytes, an answer from the network, a row of the catalog, an argument from QML) to where it is used (SQL, memory, a path, an address, a property), as Psalm does for PHP. Rust has no such tool. The best substitute is a **type for each meaning at every border**: the reader turns bytes straight into a type with a private payload and a constructor that checks, so a raw value never leaves the module that read it. The compiler then holds the border, tests hold the seals, and fuzzing and exhaustive tests check the readers.

## What isn't trusted, by risk

1. Yandex's answers and the addresses in them, which can point anywhere.
2. Photo files in the C decoders. Sizes in a header lead to memory being asked for.
3. Videos, through FFmpeg in the app and in Qt.
4. The catalog, as a source of paths for writes, and of rows for a rebuild.
5. EXIF, XMP and the files' own structure.
6. Listings of folders: on a network drive the buffer is the server's answer. The helper with administrator rights reads raw records of the drive, and each side of its pipe checks the other.
7. ExifTool's output.
8. Old catalogs, the thumbnail cache, stored notifications.
9. Settings, environment, command line, recorded sessions, the developer tool's pipe.
10. Arguments from QML.

Not sources: the clipboard, which is only written; the folder dialog, whose path stays in Rust; FFmpeg's libraries, which are looked for beside the program or in `PG_FFMPEG_BIN`, never in `PATH`.

## Who, what, and what must never happen

- **Attackers,** most likely first: a prepared photo or video on a scanned drive; Yandex's answers and what they point to; a prepared catalog or thumbnail cache, restored or copied; the user's own account, for robustness only.
- **What is protected:** the original photos, the user's ratings and other data, the network behind the computer, and that the app keeps running.
- **Never:** foreign code through a C decoder or SQLite; a write to a file the user didn't choose; an abort, by a panic or by asking for memory by an unchecked number; a wrong value stored as if it were right; a request to an address that isn't public; a wait without an end.
- **Not covered:** hiding the catalog from the user's own account, and slowness with large real files.

**SQL:** no way to inject any was found. Every value of a user or a file is bound. Only literals, the app's own names and whole numbers reach the text, and no `LIKE`, `GLOB` or `MATCH` is built from what a user typed.

## Why not a wrapper such as `Untrusted<T>`

- Within a reader crate it adds nothing: the only code it would bind is the code that checks.
- One check for each target type can't express the formats: EXIF's `Rating` and `RatingPercent` are both numbers and mean different things.
- No value has to cross a border before it can be checked, which is the one case for a wrapper.
- It has many ways out: a closure that returns the value, comparing it step by step, a hash, its debug text, or an error that carries it.
- If one is ever needed, it lives in `pg-model` with all its code beside it, and derives neither `PartialEq`, `PartialOrd`, `Hash`, `Debug` nor `Default`.

## What stays with each source

A public constructor such as `Rating::new` checks the range, so any value it lets through is valid. What a source means by a number stays in its own reader: that an unknown orientation is upright, that a rating above 5 is 5, which percent is how many stars. `Rating` can't be kept for files alone, since the user's own ratings use it.

Checked types print freely, since a file's values aren't secret and an error is clearer with the value in it. Text from outside that is shown or logged loses its control characters and marks of writing direction first.

## Tools

| Tool | Verdict |
|---|---|
| `compile_fail` doctests | Used. Each is a crate of its own, as a real caller is. It must name the error code, or a typing mistake would pass it |
| clippy's `disallowed-methods` | Used. It finds calls and function values in the whole crate, but not field reads. An entry for a method that doesn't exist warns on every run |
| Exhaustive tests | Used for the functions that narrow numbers, whose inputs are few |
| cargo-fuzz | Used for the readers of bytes |
| CodeQL for Rust 2.27.6 | A scan for steps back, no proof: it loses a value at closures passed to functions, at a locked map read on another thread, and at `params![…]`. It took 74 minutes on the whole folder, so it is limited to `crates` |
| Dylint 6.4 | In reserve |
| Kani, Paralegal | No Windows |
| Prusti | Crashed on code made by serde, and didn't finish `pg-model` in 45 minutes |
| Flowistry | One function at a time |
| MIRAI, Rudra, SafeDrop, MirChecker | No longer kept up, or for another question |

## Limits

- `unsafe` code and foreign functions aren't seen by any of this. `pg-metadata` forbids `unsafe`; the video and platform crates have most of it.
- Types don't reach inside libjpeg-turbo, libwebp, FFmpeg and SQLite. That is why photos and videos are decoded in a helper process (RM49).
- QML has no types. A value's path ends where Rust receives it.
