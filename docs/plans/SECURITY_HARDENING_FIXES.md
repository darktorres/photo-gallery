# Hardening: what is left

> Record: content as of commit `26a39a84`, 2026-12-25.

What can still make the app read, write or delete the wrong file, lose data, or end because of a file from outside. Stage 1 of the [roadmap](../ROADMAP.md) builds this, but for items 7, 8 and 13, which are stage 2's. The roadmap says what is built, and wins where the two differ. This file says where
the fault is in the code and how it is fixed. `SEC-` numbers name single findings.

The file is deleted at the end of stage 2.

## Status

| Item | What | Stage and part | State |
|---|---|---|---|
| 1 | Sizes that a file declares | 1, part 4 | Built for JPEG, GIF, APNG and the pipeline's buffers; the rest open |
| 2 | Paths that come from the catalog | 1, parts 2 and 4 | Only the check of a temp's content before it is copied is built |
| 4 | A video that opens further files | 1, part 4 | Open |
| 5 | How SQLite is opened and built | 1, parts 1 and 4 | FTS5 is out of the build; the rest open |
| 6 | The listing of a folder | 1, part 4 | Open |
| 7 | Local time of past dates | 2, step 3 | Open |
| 8 | An unknown video length | 2, step 3 | Open |
| 9 | Numbers from QML | 1, part 4 | `View::Fit`, `file_id_of`, the animation and the grid's layout are built; the rest open |
| 10 | Text from outside | 1, part 4 | Open |
| 11 | ExifTool's answers | 1, part 4 | JSON is asked for on some calls; the rest open |
| 12 | Small arithmetic | 1, part 4 | Open |
| 13 | Comments that say the wrong thing | 2, with item 8 | Two left |
| — | [Single findings](#single-findings) | 1, some 2 | Open |

## 1. Sizes that a file declares

A size is checked against the limit of its format before memory is taken for it, and memory that can't be had is an error, not the end of the app. This is no memory cap (RM45).

- `jpeg_cropped` and `webp_lossy_cropped` (`crates/codec/src/encode.rs`) take memory from the size without a check.
- `to_rgb` (`crates/video/src/lib.rs`): the shape of a video's pixels, which the file declares, decides the width of the picture. With `MinSize::Full` nothing bounds it (SEC-012).
- `decode_jpeg` and `transform_into` check the size and then use `resize`, which ends the app if the memory isn't there. They use `try_reserve_exact`.
- `read_keep_times` reads a whole file of any size (SEC-014).

## 2. Paths that come from the catalog

A damaged or crafted catalog can name a file outside the library.

- **Names.** `disk_path` (`crates/platform/src/names.rs`) joins the stored names of folder and file, and refuses only NUL. A separator, `.`, `..`, and on Windows `:` pass. A listing never gives such a name, so the row is a damaged one and is reported, wherever a name is read from the catalog
  (`Name::from_raw` in `crates/catalog/src/lookup.rs` and in `crates/platform/src/mounts/table.rs`). Names that Windows reserves are allowed.
- **Temps.** `finish_copy`, `lost_temp` and `copy_lost` (`crates/writeback/src/lib.rs`) take the temp's path from the catalog. What they copy is checked by its hash, but what they delete is not, so a damaged row can delete any file (SEC-015). With RM53 nothing is copied from a temp any more, and one is deleted only
  under the conditions of the roadmap's part 4. The recorded path alone is never trusted: it doesn't follow a folder that was renamed.
- **The opened file** is checked to be the catalog's by its reference, beside its size and time (`open_for_copy` in `crates/platform/src/file.rs`; SEC-128).
- **The target folder** of a copy is checked as text (`is_under`, `crates/crop/src/lib.rs`), so a junction below the chosen folder can lead into the library, and the copy then replaces an original (SEC-079, SEC-083).

## 4. A video that opens further files

HLS, concat and `image2` make FFmpeg open other files that the video names. The release build knows only the protocol `file`, which is exactly the one to stop.

In `Input::open` (`crates/video/src/ffi.rs`), before `avformat_open_input`:

1. `io_open` is set to a function that refuses with `AVERROR(EPERM)`, and `io_close2` stays as it is. The app's own input has its reader already (`s->pb`) and never calls it. Nested inputs take it over; that was read in FFmpeg 9.0.2 and is read again in the pinned version.
2. The formats and codecs come from RM25's list. The codec is checked before `avcodec_find_decoder`.
3. If the dictionary of options isn't empty after the open, that is an error, so a misspelled option can't go unnoticed. `av_dict_set`, `av_dict_count` and `av_dict_free` are added to `Api` in `load.rs`.
4. An `interrupt_callback` ends a slow probe when the job is stopped.

The player is Qt's own FFmpeg and has no such hook. `QT_FFMPEG_PROTOCOL_WHITELIST` is set before the application starts. It must neither hold `file` nor be empty. To verify: that Qt 6.12 still reads it (`qffmpegmediadataholder.cpp`).

## 5. How SQLite is opened and built

Measured with the app's SQLite: a view in an old catalog that is named like a table runs the app's functions during a rebuild; a virtual table named `analysis` is read even with `trusted_schema` off; a stored counter of `i64::MAX` makes every later insert fail with "database or disk is full".

- **One opener** makes every connection, in tests too. It sets `DEFENSIVE`; `TRUSTED_SCHEMA`, `DQS_DDL` and `DQS_DML` off; and the limit of attached files: 1 for the rebuild and the connection that compacts, since `VACUUM` attaches a file itself, and 0 for all others. On the rebuild's,
  `ATTACH_WRITE` and `ATTACH_CREATE` are off, so the old file is attached by its plain path and read-only. `clippy.toml` refuses every way to open one elsewhere: `open`, `open_with_flags`, `open_with_flags_and_vfs`, `open_in_memory`, `open_in_memory_with_flags` and `from_handle_owned`.
- **The connections of today** that go through it: `core.rs`, `open.rs`, `rebuild.rs` in the catalog; `schema.rs`, `lib.rs`, `reader.rs` in the thumbnail cache; `copy.rs` and `judge.rs` in `pg-dbfile`.
- **The fork's build** (`photo-gallery-defaults`): without `SQLITE_USE_URI`, FTS3 and its option for brackets, RTREE, DBSTAT, SOUNDEX and the loading of extensions; with `SQLITE_TRUSTED_SCHEMA=0` and `SQLITE_DQS=0`. The list of `ENABLE_*` in `build.rs` is edited, not switched off again by `-U`.
  `SQLITE_ENABLE_DBPAGE_VTAB` is on, for the repair.
- **When FTS5 comes in** (stage 3, RM5), it is not dropped from a connection after the open: that frees memory its functions still point to. The fork takes it out of the list of what starts with every connection.
- **The app's functions:** `pg_ext`, `pg_ext_rank` and `pg_contains` get `SQLITE_DIRECTONLY`, since no stored statement uses them. `path_name_key` stays `SQLITE_INNOCUOUS`, because an index needs it.
- **The rebuild** carries only what is a table with pages of its own (`type = 'table' AND rootpage > 0`), runs `quick_check` on the old file first, with the app's functions there, and sets `cell_size_check`. Counters of rows: RM8 and the roadmap's part 4.
- **A refused attach or a failed check** never leads to an empty catalog (roadmap, part 3).
- **What was tried:** the app's whole schema works with all of this, triggers, views and both checks included. `ENABLE_VIEW` off does not, since the app has views. With `DQS` off, a text in double quotes such as `key = "seq"` is refused, so any of those is changed.

## 6. The listing of a folder

`Lister::each` (`crates/platform/src/dir.rs`) follows `NextEntryOffset` and `FileNameLength` of each record without comparing them with the buffer. Before a record is read, its header and its name must lie inside, and the next one must lie further on. A bad chain ends the listing with an error. Network drives are
refused before they are listed, so this guards against a faulty driver.

## 7. Local time of past dates

SQLite's `'localtime'` uses today's rules of the time zone for every date. In São Paulo's zone, 2015-01-15 12:00 UTC gets −3 hours, and Windows says −2, since there was summer time until 2019. Wrong today: every date taken that comes from UTC, from a summer before 2019; the modified date where it stands in for one; the limits of a day in
filters; and the mark that tells when the zone has changed (`TAKEN_ZONE_QUERY`).

One function, `pg_localtime(instant)`, from `pg_platform` (`GetDynamicTimeZoneInformation`, `SystemTimeToTzSpecificLocalTimeEx`), takes its place in `store_analysis`, `set_taken_zone`, `local_start_sql` and `key_sql`. The mark becomes the zone's name with a hash of the function's results over many years. When it changes, the
dates that come from UTC are worked out again. The sort by date rests on this value, so it comes before stage 3.

## 8. An unknown video length

`probe` (`crates/video/src/lib.rs`) turns FFmpeg's "unknown" into 0 ms (`input.duration().max(0) / 1000`). It becomes none, and NULL in the catalog. The type is phase 1's of [VALUE_PROVENANCE_PLAN](VALUE_PROVENANCE_PLAN.md).

## 9. Numbers from QML

- The viewport's `setMedia`, `setWindow`, `zoomAt` and `pan` refuse NaN and infinity.
- `step_preview` (`crates/desktop-search/src/yandex.rs`) adds two `i32` without a check.

## 10. Text from outside

- The status text of the image search (`YandexPanel.qml`) sets no `textFormat`. It is set to plain text, and the test in `qml_text.rs` covers `TextEdit` and the `text` of Qt's controls too, which show names of folders and views. To verify: whether those can show markup at all.
- `notice::tidy` removes control characters, but not those that change the direction of the text around them, and paths in notices skip it. What the console writes is raw. One `display_text()` serves all; `crates/platform/src/mounts/label.rs` already removes them for the names of drives.

## 11. ExifTool's answers

They are searched with `contains` (`crates/exiftool/src/lib.rs`) and read without a limit for a line (SEC-082). They are asked for as JSON (`-j`) and read into a type. A line longer than the longest answer the protocol can give is an error.

## 12. Small arithmetic

- `Detection::cut` (`crates/model/src/detection.rs`) subtracts from the width without knowing that the content lies inside the picture.
- `png_grid_search` (`crates/container/src/lib.rs`) can overflow on 32-bit targets.
- The count of a GIF's frames (`crates/metadata/src/container.rs`, `crates/codec/src/rewrite/gif.rs`) is not checked, unlike WebP's.
- The time of a video's frame minus its start can wrap (`crates/video/src/lib.rs`; SEC-013).

## 13. Comments that say the wrong thing

The comments on `NO_DURATION` (`crates/model/src/analysis.rs`, `crates/analysis/src/analyze.rs`) go with item 8. In `baseline.sql` the one on `pdq_pairs` says "dihedral variant", and the column holds a distance.

## Single findings

What the items above don't cover. Where the roadmap already says how it is solved, only the place in the code stands here.

**Stage 1, part 1**

| Finding | What is wrong | Where |
|---|---|---|
| SEC-028 | A relative `PG_HOME` or `PG_CATALOG_DIR` opens another, empty catalog, depending on the folder the app was started from | `crates/library/src/layout.rs` |
| SEC-029 | `PG_PREFS` can name the catalog, which is then moved aside as damaged preferences | `crates/app/src/store.rs` |
| SEC-109, SEC-110 (also 031) | Preferences are renamed without flushing the folder, and a failed save leaves its `.tmp` | `crates/app/src/store.rs` |
| SEC-112, SEC-113 | One wrong value drops all preferences, and if the unreadable file can't be moved aside, the next save overwrites it | `crates/app/src/prefs.rs`, `store.rs` |

**Stage 1, part 2**

| Finding | What is wrong | Where |
|---|---|---|
| SEC-086 (also 127) | A cut writes into the original, and after a crash nothing looks for the whole copy | `crates/writeback/src/inplace.rs`, `crates/crop/src/lib.rs` |
| SEC-074 | After a crash the copy goes on over a newer save by another program | `finish_copy` |
| SEC-032 (also 084) | A cropped copy is renamed without being flushed | `publish` in `crates/crop/src/lib.rs` |
| SEC-037 | A cropped copy replaces any file of its name | `publish` |
| SEC-064, SEC-065 | A temp with a fixed name is opened by cutting off what is there, also through a link | `crates/app/src/yandex/save.rs`, `publish` |
| SEC-075 | Some failures leave a temp beside the photo | `crates/writeback/src/lib.rs` |
| SEC-076 | A photo with a name near 255 characters can never take a rating, since the temp's name is too long | `temp_of` in `crates/writeback/src/file.rs` |
| SEC-077 | Any failure of ExifTool turns a rotation into one that is kept only in the catalog | `crates/writeback/src/lib.rs` |
| SEC-087 | A photo in a compressed BMP is saved without the turn given in the app. It follows from the code and wasn't tried | `crates/crop/src/lib.rs` |

**Stage 1, part 3**

| Finding | What is wrong | Where |
|---|---|---|
| SEC-020 | The settings of a file are changed before its version is checked | `open_for` in `crates/catalog/src/open.rs` |
| SEC-021 | One row with an unknown type fails the whole list | `crates/catalog/src/browse/read/entry.rs` |
| SEC-022 | Each open reads all of `meta` and the whole schema into memory, however large a crafted file makes them. The expected keys are asked for one by one instead | `crates/dbfile/src/schema.rs` |
| SEC-024 (also 095, 125) | A crash between two renames parts the thumbnail cache from its log | `move_aside` in `crates/platform/src/file.rs` |
| SEC-090 | The copy made before a migration can be an old one | `back_up` in `crates/catalog/src/rebuild.rs` |
| SEC-091 | That copy is renamed with a call that replaces | `back_up` |
| SEC-092 (also 094) | One bad row makes the catalog anew without any rows | `restart_without_rows` |

**Stage 1, part 4**

| Finding | What is wrong | Where |
|---|---|---|
| SEC-001 | A folder is opened by its path after it was checked for a link, so one swapped in between is followed | `crates/scan/src/listing.rs`, `crates/platform/src/file.rs` |
| SEC-002, SEC-005 | On Linux a device or a pipe with a photo's name is taken in, and an entry on another device is opened before it can be refused | `crates/scan/src/walk.rs` |
| SEC-003 | A folder's name with NUL in it is cut short, and another folder is listed | `crates/scan/src/listing.rs` |
| SEC-053 | A text with many `&` in Yandex's answer takes time that grows with its square | `crates/yandex/src/parse.rs` |
| SEC-058 (also 061, 121) | Every file of an image search's results stays in memory until the next search | `crates/app/src/yandex/images.rs` |
| SEC-080 (also 134) | `exiftool` is started by its bare name, which Windows looks for in the app's folder first | `crates/env/src/lib.rs` |

**Stage 2**

| Finding | What is wrong | Where |
|---|---|---|
| SEC-008 | A thumbnail is stored in the cache and its old failure is cleared in the catalog, in two files. A crash between leaves the failure. The pass clears it when it finds the thumbnail there; whether it does so already wasn't checked | `crates/thumbs/src/lib.rs` |
| SEC-047 | When a removal was stored and a later step fails, the message says that the folder was not removed | `remove_folder` in `crates/app/src/library.rs` |
| SEC-073 | Two processes can write with the same temp. The owner's lock ends it (RM7) | `crates/writeback/src/lib.rs` |

**Refused:** SEC-006, 007, 033 with 049, 069 and 111 ask for a limit on what is read into memory (RM45).
