# Values that change on the way

> Record: content as of commit `26a39a84`, 2026-12-25.

Four places where a value is lost or becomes another one without a word. They belong to the types of [VALUE_PROVENANCE_PLAN](VALUE_PROVENANCE_PLAN.md). The numbers are cited from the [roadmap](../ROADMAP.md).

## Status

| Item | What | Stage | State |
|---|---|---|---|
| 1 | The session's last photo | 4 | Open. A failed read keeps what was remembered and says so |
| 4 | XMP in other encodings, and in GIF files | 2, step 3 | Open, designed |
| 5 | Windows' texts turned into Rust's with loss | 2, step 3 | Open, designed |
| 6 | Numbers and "none" between Rust and QML | 4 | Open |

## 1. The session's last photo

- **Today** `gallery.json` keeps the volume, the file's number, its size and its date. Writing a rating into the file changes the last two, so after that the photo isn't found at the next start.
- **Then** the session in the catalog keeps the link ID, the file ID and the list position, and looks for them in that order, in the list that was open (RM8). It is saved right when it changes (RM11), so nothing depends on the close.
- **A photo that leaves the list** while the selection's number stays the same, such as one deleted by another program, saves its neighbour, which is now the one shown. Today nothing notices that change.
- **A read that fails** at the save or at the start leaves what was remembered, and is told. That no photo is found is no failure.
- **"None" is stored** only when a list was shown in this run and nothing is selected in it. A start that failed doesn't erase it.

**Tests:** a photo is found again after a rating was written into it, after a rename, and after a move while the app was closed; a photo removed from the list; a read that fails at the save and at the start; a session that never showed a list; a kill right after the selection changed.

## 4. XMP in other encodings, and in GIF files

`xmp_properties` (`crates/metadata/src/xmp.rs`) reads every packet as UTF-8, and `gif_xmp` (`crates/metadata/src/container.rs`) needs the closing `<?xpacket end=`. Checked with made-up files:

| Case | Today | Then |
|---|---|---|
| A packet in UTF-16 or UTF-32 in PNG, WebP, JPEG or TIFF | Rating and dates are lost, if EXIF has none | Read |
| A GIF without the closing mark, which the XMP standard allows | No rating, an animation counts as 1 frame, and turning and cropping refuse the file as damaged | Read |
| A GIF with a packet in UTF-16 | No rating, 1 frame | The same. Such a packet has zero bytes, which break GIF's blocks, and ExifTool reads none either |
| `3&#x20;7` as the text of an element | Read as 3 | No rating: the value is `3 7` |

**The encoding.** The mark at the start decides; the marks of 4 bytes are looked at first: `FF FE 00 00` is UTF-32LE, `00 00 FE FF` UTF-32BE, then `FF FE` UTF-16LE, `FE FF` UTF-16BE, `EF BB BF` UTF-8. Without a mark, the wide forms of `<?xpacket begin=` are recognised, as ExifTool does. Everything else is UTF-8.

**Damaged bytes** become `?`, one for each, as in ExifTool, in place of U+FFFD. A damaged rating or date then doesn't parse and isn't used. The XML standard would stop reading; that isn't followed.

**Memory.** Only a wide packet is written into a buffer that `MetaScratch` keeps from file to file. A sound UTF-8 packet is read in place, as today.

**GIF.** The packet is found by going from block to block from the start of the application data, with the length bytes kept, up to the block of length 0. Its last 258 bytes must be the known trailer, which starts `01 FF FE FD`. The packet is what stands before it. `gif_xmp` and the block walker of `pg-container` call one function for this, so they can't differ. A trailer that is cut off leaves the file incomplete, as today.

**Parts of a value** are joined before the value is read.

**Sources:** XMP part 1, 7.1 (a reader honours the mark) and 7.3.2 (the wrapper is optional); part 3, 1.1.2 (GIF) and the tables that ask for UTF-8 in GIF, JPEG, PNG, TIFF, Photoshop and PDF; XML 1.0, 4.3.3 and appendix F; ExifTool 13.64 as the measure of behaviour.

**Tests,** all with files made in the test: the four wide encodings with and without a mark; a bad byte and half a character; the value in two parts, as element and as attribute; a GIF without the closing mark, short and about 2,000 bytes long, animated and still; one with it; a trailer that is cut off; a packet with a zero byte; and a GIF without the mark that is turned and keeps its packet byte for byte.

## 5. Windows' texts turned into Rust's with loss

`String::from_utf16_lossy` puts a replacement character where a text isn't sound UTF-16, and nobody notices. The names and paths of photos don't go this way. These do:

| Where | What | Then |
|---|---|---|
| `crates/platform/src/dir.rs`, `file.rs` | The file system's name | The exact units are compared with `NTFS` and the others, and nothing is converted |
| `drive.rs` | A drive's root, for its label | A root is a letter, `:` and `\`, compared as units. Any other gets the volume's own path as label |
| `mounts.rs`, `mounts/source/windows.rs` | A volume's own path and device name | Converted strictly. An error means that the volume can't be read |
| `under()` in `dir.rs` | Whether a folder lies in OneDrive's or Dropbox's | Compared by exact units, with case and separators folded as today. Today two different folders can count as one |

A drive's name is only shown, so it keeps today's conversion, and so do the arguments of the command line, which Qt takes that way.

**Tests:** for each, a text with half a character pair. `RootFacts::file_system` gives the exact units for it.

## 6. Numbers and "none" between Rust and QML

**What Qt does** (6.12, tried):

- A typed `int` of a function takes a missing value as 0, so the first row. A typed `int` property throws. A `QVariant` property keeps `undefined` and `null`, but Rust sees both as null.
- A number of JavaScript above the range of `int` wraps to another number and doesn't stop at the largest one.
- QML's `real` holds every whole number up to 2⁵³.
- A panic in a call from QML ends the process.
- A place above 2²⁴ pixels is drawn off by whole pixels, so what is drawn is placed relative to the window.

**What goes wrong today.** `-1` stands for "none", for "doesn't fit" and for some codes, in Rust and in about 90 lines of QML. Counts stop at the largest `int` without a word. Kinds are compared as bare numbers (`node.kind === 0` in `FolderTree.qml`, also in `FilterPanel.qml`, `TaskRow.qml`, `MediaView.qml` and the marks for a level), and `TopBar.qml` finds a sort's name by its place in a list. `crates/desktop-core/src/rows.rs` is the one place that converts.

**Then, by kind:**

| Kind | Form |
|---|---|
| Link and file IDs | Decimal text, empty for none (D29). `FileId::to_decimal` and `parse_decimal` are there |
| Counts from the catalog | `i64` in Rust, `real` in QML. `Words.count` takes a `real`; every number shown goes through it |
| A place in the list | The window's own row is an `int`. The absolute place is an `i64` and a `real`, and approximate where the scrollbar is |
| Counters of events, such as `revision` and `playRequests` | `real`, so they don't wrap |
| Small numbers with a fixed limit | `int`, with a test for the limit |
| Codes and kinds | A Rust enum with names. QML compares the names. Sorts are named by their key and not by their place |
| A missing size, length, place or share | A flag of its own beside the number, as `itemSized` in [IMAGE_SIZE_PLAN](IMAGE_SIZE_PLAN.md), never 0 or -1 |
| A number from outside: the command line, a picture's side | Checked where it is read. A side above the range makes the size unknown, with a notification |

- A conversion that fails is told and changes nothing. No call from QML may panic.
- The folder tree, the folder dialog and the search results are read in parts or have a limit, so none of them needs a check for more than 2³¹ rows.

**Tests:** a count of 2³¹ + 5 is shown right; an event counter goes past 2³¹; the numbers of the command line are refused above their limits; an ID above 2⁵³ and a missing value reach QML and come back unchanged; places at 2³¹ + 2²⁰ + 7 and at 2⁴⁰ are drawn right.
