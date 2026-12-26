# Checked types for every value from outside

> Record: content as of commit `26a39a84`, 2026-12-25.

No raw number or text that was read from outside the process crosses from one crate to another. Each reader returns a type of its own meaning, with a private payload and a constructor that checks. The catalog stores and reads those types and fails on a bad value instead of repairing it. SQL is built from literals only. The bridges to QML convert before anything else.

Why this way and not another is in [VALUE_PROVENANCE](../reference/VALUE_PROVENANCE.md). The [roadmap](../ROADMAP.md) has the order; the phase numbers here are cited there.

## Status

| Phase | What | Stage | State |
|---|---|---|---|
| 0 | Fuzz targets, exhaustive tests, the video facts as a function of their own | 1 (fuzz targets), 2 | Not begun |
| 1 | Counts, sizes and lengths; the size with [IMAGE_SIZE_PLAN](IMAGE_SIZE_PLAN.md) | 2 | Not begun |
| 2 | When a photo was taken | 2; the time zone from the file in 6 | Not begun |
| 3 | Orientation, turns, rating | 2 | Not begun |
| 4 | The readers return checked types | 2 | Not begun |
| 5 | The catalog stores and reads them | 2 (reads, and the checks with the first conversion), 3 (its new tables) | Not begun |
| 6 | SQL from literals only | 2, before the writes are reworked | Not begun |
| 7 | The bridges convert first | 2 (IDs, extensions and ranges, which the messages carry), 4 (the rest) | Not begun |
| 8 | Keeping it so | Alongside | Not begun |
| 9 | The check of each phase | With each phase | |

Items 7, 8 and 13 of [SECURITY_HARDENING_FIXES](SECURITY_HARDENING_FIXES.md) come before phase 1, since they change stored values.

## Rules for each type

- It lives in `pg-model`, which is `no_std` and uses `core` and `alloc` only. A type that one crate both reads and checks lives in that crate.
- The pattern is `RowHeight` (`crates/model/src/size.rs`): a private field, `const fn new -> Option`, constants for the bounds, `TryFrom` with an error type, and serde that checks when it reads.
- Each type that seals something gets `compile_fail` doctests that name the error code: constructor, pattern and private variant E0603, field E0616. A wrong code fails the test.
- `tools/crate-layers.txt` lists the edges between crates. A new optional edge goes in with the change that needs it.

## Phase 0. Tests before the types change

- **Fuzz targets:**

  | Target | What it checks |
  |---|---|
  | `patch_orientation` | For each of the 8 orientations: the patched file reads back as that orientation, has the same length, and its metadata can still be read |
  | `yandex_parse` | The four parsers on any text, with a dictionary and seeds from their tests: no panic. Adds `pg-yandex` to `fuzz/Cargo.lock` and `fuzz/deny.toml` |
  | `codec_decode` | `Format::sniff`, then a whole picture decoded, with at least 2 GB allowed. The C and C++ decoders are not seen from inside |

  Seeds are made when it runs, from `pg-codec`'s fixture encoders and ExifTool's `t/images`. None is committed. The comment in `fuzz/Cargo.toml` that names a `corpus` folder is wrong. The fuzzer runs on Windows once the folder of `clang_rt.asan_dynamic-x86_64.dll` is on `PATH`.
- **Exhaustive tests** in place of a prover: `round_half_away` against `f64::round` for all 2³² numbers of 32 bits (about 2 minutes on one thread), with a sweep around each half and each change of exponent; the star functions stay at 5 or below for the same input; `stars_of_percent` for all 256.
- **The video facts** (`probe`, `matrix_orientation`, `display_width`, `ticks_ms`) become one function without FFmpeg, over the raw numbers of the stream. Its tests: at least one frame, an orientation of 1 to 8, no panic on the smallest numbers and NaN, and all eight matrices.
- **Dates:** a round trip through `parse_iso_date` and `wall_clock_seconds`.

## Phase 1. Counts, sizes and lengths

- **`Frames`**, never 0, in the metadata, the analysis and the video facts. `pg-container` returns std's `NonZeroU32`. The border search asks `animated()`. An unknown number of frames is no longer read as 1 (`coalesce(a.frames, 1)`).
- **`Size`** and what an unknown one looks like: parts A to C of [IMAGE_SIZE_PLAN](IMAGE_SIZE_PLAN.md).
- **`DurationMs`** and **`PosterMs`**. An unknown length is none, in place of `Entry::NO_DURATION`. The entry of the grid keeps 4 bytes for it by storing `!ms` in a `NonZeroU32`. The poster's place is made only from a length: a tenth of it, 10 s at most. One optional `PosterMs`, for videos only, replaces today's three ways to say "none".
- **The JPEG quality** is a type of 1 to 100.

## Phase 2. When a photo was taken

```rust
pub enum Taken { Wall(WallClock), Zoned(WallClock, UtcOffset), Utc(Instant) }
```

- `WallClock`: seconds of the civil clock, years 1 to 9999. `Instant`: the same range. `UtcOffset`: up to 18 hours. The payloads are private. No date library is added.
- `parse_iso_date` keeps the offset it drops today. So a video's `creation_time` that isn't in UTC is right, and QuickTime's `creationdate` and EXIF's `OffsetTimeOriginal`, which isn't read today, give `Zoned`.
- Dates before 1970 are kept. Only the MP4 reader drops exactly 1970-01-01 00:00 UTC, which means "no clock". A camera's default such as 2000-01-01 can't be told from a real date and is kept.
- **Catalog:** `taken` holds the time on the clock, by which is filtered and sorted. `taken_utc` holds the instant where it is known, and a new column `taken_offset` the offset. A change of the computer's time zone changes only the rows that have an instant and no offset. The conversion to local time is `pg_localtime` (item 7 of the fix list).
- The photos already imported get their offset when stage 6 reads each file again.

## Phase 3. Orientation, turns, rating

- **`Orientation`**: 8 named cases, with every way to combine two of them, and no `_` in a `match`. That an unknown tag means upright is said in the EXIF and video readers only, so `Orientation::from_tag` is no longer public.
- **`Turns`**: 4 named cases, a type of its own, so neither the catalog nor a waiting write can hold a mirrored picture. `Turns::new` refuses what is out of range; `Turns::of` stays for signed turns of the user.
- **`Rating`**: an optional one takes one byte. `Rating::from_stars` says once that 0 means no rating, in place of the copies in the shell, the controller, the writer and the query.

## Phase 4. The readers return checked types

| Crate | Today | Then |
|---|---|---|
| `pg-metadata` | Seconds, a number of frames | `Taken`, `Frames` |
| `pg-container` | Frames as `u32`; the GIF's sides as `u16` | `NonZeroU32`; a checked rectangle. Places in the file stay `usize`, read with `.get` |
| `pg-codec` | Sides, delays and quality as numbers | `Size`, a delay, the quality |
| `pg-video` | Numbers, and `Taken` with a public payload | The types of phase 0's function |
| `pg-yandex` | Addresses as text | `ResultUrl` (item 3 of the fix list) |
| `pg-analysis` | Borders by unchecked subtraction | A `ContentBox` that lies in the picture, and the cut made from it |

- In `pg-metadata`, `tiff` moves under `exif`, and a tag's raw number is seen there only. It stays `u64`, which holds BYTE, SHORT, LONG and LONG8 without loss.
- **The rating:** each field gives a `RatingField` of `Unrated`, `Rejected` or `Stars`, with Windows' limits applied where it is read. The first field that the file holds decides, in Windows' order: Microsoft's percent, EXIF's percent, `xmp:Rating`, EXIF's `Rating`. So `xmp:Rating = -1` hides a lower EXIF rating, which it doesn't today.
- With it come XMP in other encodings and Windows' texts: 4 and 5 of [TYPE_MISMATCH_VALIDATION](TYPE_MISMATCH_VALIDATION.md).

**Open:** what Explorer shows for a file with `xmp:Rating=-1` and an EXIF rating of 4, tried on a made-up file; and whether a rejection in a file becomes the app's verdict "reject". Until that is answered it means no stars.

## Phase 5. The catalog stores and reads them

- **Conversions** (`FromSql`, `ToSql`) for each stored type, in `pg-model` behind an optional `rusqlite` feature, which the web build leaves off. They refuse what is out of range. Today a stored rating of 7 reads as none, an orientation of 9 as upright, and turns of 6 as 2.
- **Checks and `STRICT`** for every table come with the new file of stage 2, step 12 (RM10a). They are written from the tables of that time, column by column, with these rules:
  - each code, state and flag has its list or range, and a test holds the list equal to the Rust type's (`ext`, `format`, `rejected`, the names of the passes);
  - a count, size, version and time isn't negative; the lengths of hashes are fixed (`file_hash` 32, `pixel_hash` 16, `pdq_dihedral` 128);
  - `width`, `height` and `frames` are at least 1 or none, and an analysis has either an error or its sides, frames and orientation;
  - a photo has no video facts, `taken_utc` needs `taken`, and the four sides of a cut are all set or all none;
  - `taken` runs from -62135647200 to 253402351200, `taken_utc` from -62135596800 to 253402300800, `taken_offset` within 64800;
  - `pdq_pairs` has `a < b` and a distance of at most 256;
  - the counters in `meta` are whole numbers of 0 or more. A `seq` past the largest number would silently become a fraction.
- **Before three of them are added** it is looked up what `retry` and `poster_ms` can hold, and whether a cut can be larger than the picture.
- **A row that breaks a check** is repaired by a stated rule, or listed and set apart after asking (stage 2). A statement that copies a whole table fails as a whole, so that table is then copied row by row. `INSERT OR IGNORE` isn't used: it drops rows silently.

## Phase 6. SQL from literals only

No way to inject SQL was found. This makes the types say so.

- **`Sql`** with a private field, made by `sql!(…)`, which puts the text in a `const` block, so text made at run time can't reach it. It can be joined with another `Sql`, a number of placeholders, or a whole number.
- **`Ident`** for names of tables, columns and triggers: `[a-z_][a-z0-9_]*`, always quoted. The rebuild and `dbfile` use it.
- `Condition` holds an `Sql` and its values, both private. The seeds of `dbfile` are declared once with the expected layout, and no caller passes them.
- **`clippy.toml`** bans rusqlite's methods that take text, `Box::leak`, `String::leak` and the hidden constructor. All SQL goes through one trait that takes `Sql`. To try first: whether clippy flags the hidden constructor inside the macro's own expansion.

## Phase 7. The bridges convert first

- **A property that QML doesn't write has no `WRITE`.** That is 63 of 64. Rust sets them through a helper that also signals the change. The ones QML does write get a setter that checks.
- **IDs:** `FileId::new` and `ImageKey::parse` refuse 0 and below.
- **Extensions** become `Ext` at the bridge, and in the saved query and choices. An unknown one is ignored.
- **Numbers** such as widths and gaps are finite and above 0.
- Text from files that comes back from QML is matched against Rust's own list, as today.
- With it come 1 and 6 of [TYPE_MISMATCH_VALIDATION](TYPE_MISMATCH_VALIDATION.md).

## Phase 8. Keeping it so

- The doctests of each sealed type, with the type.
- **CodeQL** as a workflow: on a push to `main`, on pull requests and weekly; actions pinned by commit; Rust with `build-mode: none` and `security-extended`, on `crates` only; the pinned nightly; and for the video crate FFmpeg's headers and libclang. A model pack names Yandex's parsers as a source and the downloads as a sink. It finds steps back and proves nothing.
- The weekly fuzz run is RM40's.
- If review proves too weak: a lint with Dylint that no public field or result of a reader crate is a plain whole number, except `pg-container`'s places in a file.

## Phase 9. The check of each phase

`cargo test --workspace --locked`, the lints and the doctests, once at the end of a phase. For phase 5 also a conversion of a made-up catalog with one bad row for each check: each is found and named, and no value is changed to another.
