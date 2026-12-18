# Library features: plan

> Record: content as of commit `1d99ea4b`, 2026-11-29.

Status: **partly built.** Culling flags (§3.5) are built as the verdict and the fix mark (`VERDICT_FIX_PLAN.md`); the rest is design, not built. Each feature states what it depends on. Every open decision
is marked **Decide:** in its section, with the default this plan proposes. The decisions are listed only there, so a
decision is changed in one place.

Features that the existing plans already cover are listed in §2 and are not designed again here.

## 1. Principles

- An original changes only when the user asks for it. A feature never changes an original on its own.
- A derived file (an edit, an HDR merge, a time-lapse) is a new file, stacked with its source (`MERGE_PLAN.md` §8),
  so the source is kept.
- Deletes go to the Recycle Bin, after the user confirms (`PLAN.md` §5). Nothing is deleted automatically (`PLAN.md` §1).
- The catalog is the source of truth for what the app knows (`PLAN.md` §2). A value is written into a file only when
  write-back is on, or when the user asks for it.
- Everything stays on the machine. Location, face and other personal data never go to a web service.
- No structure grows with the library in memory (`BOUNDED_MEMORY_PLAN.md`).

## 2. Already planned elsewhere

- Duplicate review: groups, compare, keep, "not a duplicate" (`PLAN.md` §7, §8 M3). Its grouping is not built.
- Delete to the Recycle Bin from the app (`PLAN.md` §5). It is built with the duplicate review.
- Cloud-file placeholders that the grid downloads (`OPEN_ITEMS.md`, "S-17.7"). A defect.
- HEIC, AVIF, RAW and JPEG XL decoding (`PLAN.md` §8, "Later"). The code has no HEIC decoder.
- Taskbar progress (`TASKBAR_PROGRESS_PLAN.md`, not built), window size and position, status-line text, inbox bell icon (built in `StatusBar.qml`; see `OPEN_ITEMS.md`).
- A configurable Yandex similar-image count (`OPEN_ITEMS.md`).
- Throttling while the UI is in use (`PLAN.md` §8 M4).
- Browsing any folder, not only the catalog's (`PLAN.md` §8, "Later").
- Semantic text search with SigLIP, and AI keywords (`PLAN.md` §8, "Later", and §9 decision 2).
- The phone and browser client (`docs/webclient/`).
- The video player choice (`OPEN_ITEMS.md`).
- Translation (`LANGUAGES.md`).
- Logs (the logging reference, `docs/reference/LOGGING.md`) and the import-failure ledgers (`IMPORT_FAILURES_PLAN.md`).
- Stacking, which the features in §7 depend on (`MERGE_PLAN.md` §8). Upscale stacks are in `UPSCALE_PLAN.md`.
- Waiting roots for drives that are not connected (`MOUNT_POINTS_PLAN.md`).
- Notices and the inbox (`NOTIFICATIONS_PLAN.md`).
- Catalog size (`CATALOG_SIZE_PLAN.md`).

## 3. Organising

### 3.1 Albums

**Why:** a user groups pictures for a trip or a project without moving files. A folder holds one file in one place, and an
album can hold a file in many groups.

- An album is a named, ordered list of files. A file can be in any number of albums.
- Albums appear as a virtual section of the tree. The usual filters, ratings and duplicate facets work on an album.
- Adding a file to an album, or removing it, never moves, copies or changes the file.
- A file that is deleted or missing stays in its albums, shown as missing.

**Depends on:** nothing new. **Storage:** `album` (id, name, created) and `album_member` (album, file, position).

**Decide:** whether albums nest (proposed: no, one level); whether an album can hold a missing file (proposed: yes, shown as
missing).

### 3.2 Smart collections

**Why:** users want views that are not folders or albums: all screenshots, all files without camera data, all very large
files, all unrated videos.

- A smart collection is a saved view with rules. The rules use the fields the catalog already has: names, dimensions, size,
  camera, ratings, tags and duration.
- Screenshots match by file-name pattern and by dimensions that match common screen sizes.
- The size and resolution thresholds are settings.

**Depends on:** saved views, which exist (`PLAN.md` §8 M2), and albums (§3.1).

**Decide:** whether smart collections and saved views are one feature with a name (proposed: yes); the v1 rule set;
whether thresholds are settings or fixed.

### 3.3 Tags and keywords

**Why:** ratings exist, but tags are how most users label pictures by subject ("beach", "2019 wedding").

- Tags are free text. Typing a known tag autocompletes it.
- Tags are a filter, with "any" and "all" for several tags.
- For images, tags are written as `XMP:Subject` (and optionally `IPTC:Keywords`), through the rating write-back path
  (`crates/writeback`, the stay-open ExifTool, the `file_writes` queue). Videos are skipped, as with ratings.
- Keywords already in a file are read at import.
- The catalog is the source of truth, as for ratings. When a file's keywords change outside the app, the next scan reads
  them, and the catalog's value is kept unless the user takes the file's. This rule must be written before the feature.

**Depends on:** write-back. **Storage:** `tag` (id, name, unique) and `file_tag` (file, tag).

**Decide:** flat tags or a hierarchy (proposed: flat); which keyword fields are written (proposed: `XMP:Subject`); whether
existing keywords are read at import (proposed: yes).

### 3.4 Folder names as tags

**Why:** a folder called "Italy 2019" already says what its pictures are.

- Rules map a folder name or path pattern to a tag. They apply at import, and again when a rule changes.
- Each tag records the rule that gave it. Removing a rule removes only the tags it gave, never a tag the user added.

**Decide:** whether a new rule applies to existing files at once (proposed: yes, with a preview); which folder levels a
pattern can match.

### 3.5 Culling flags

**Why:** ratings run 1 to 5, and 0 clears them. There is now a fast way to mark a picture "pick" or "reject" while sorting a large import (`P`, `X`, `Q`, `U`, `E` in the grid and the viewer; `VERDICT_FIX_PLAN.md`).

- A flag per file, separate from the rating: none, pick or reject. Keys set the flag and move to the next file.
- A filter hides rejects, and a count shows how many are hidden.
- A reject never deletes or moves the file.

**Depends on:** nothing new. **Storage (built):** two tables, `verdicts(file_id, verdict 1..3, updated)` and `fixes(file_id, marked)` (`crates/catalog/src/baseline.sql:101-110`), not a `file_flags` table or a column beside `file_ratings`.

**Decided and built:** the keys are `P`, `X`, `Q`, `U`, `E`; verdicts are catalog only and never written to a file; rejects are hidden by default through `Query.hide_rejected` (`crates/model/src/query.rs:377`; `VERDICT_FIX_PLAN.md`, 'Outcome').

### 3.6 Shoots and bursts

**Why:** frames taken in a short session, or in a burst, look alike but are different pictures. The eval notes record this
("Same-shoot frames are different pictures", `docs/eval/VERIFIER.md`), and nothing in the app keeps such frames out of the
duplicate review.

- Files whose taken times fall within a set gap are grouped as a shoot, shown as a collapsible group in the grid.
- Where a phone or camera writes a burst ID, the burst is the group, and the time gap applies only to files without one.
- A shoot is virtual, like an album. It never changes a duplicate group.
- Taken times follow the rules in `PLAN.md` §8 M2.

**Depends on:** the taken-time rules. **Decide:** the gap (for example 30 minutes); per folder or across folders; whether a
shoot can become an album.

### 3.7 Hidden items

**Why:** some pictures should be out of the grid without being removed.

- A hidden flag per file. Hidden files are left out of the grid, the facets, the counts and the duplicate groups, unless
  "show hidden" is on.
- Hiding never moves or changes a file.
- This is hiding, not protection. The catalog is plain SQLite and the originals are not encrypted. Anyone with access to the
  folder can see the files and the flag. Real protection needs encryption (§10.11).
- Backups carry the flag, in plain form.

**Decide:** whether hidden files count in the statistics (proposed: no); whether encryption is wanted at all (a separate
decision).

## 4. Finding things

### 4.1 Text search

**Why:** a search box is how most users find a file. The filter bar already has a typed name search ("contains", `FilterBar.qml:539-548`, any case, through `Query.name` and `pg_contains`). What is missing is search across fields, not search by typing.

- One box, matching across the library: file names and folder paths, camera make and model and the other fields the import
  reads, tags (§3.3), album names (§3.1), and captions (§5.4).
- An optional prefix syntax, such as `rating:4` or `camera:"Canon"`, shares its vocabulary with the facets.
- Semantic search (SigLIP) is a second mode on the same box, as §2 says.

**Depends on:** a full-text index. SQLite FTS5 is the likely choice. Substring matches inside paths need the trigram tokenizer. `docs/plans/BOUNDED_MEMORY_PLAN.md` (7.16, `names.sqlite`, not started) already designs an FTS5 trigram index for the name filter, so the two may share one index.
The rusqlite fork is not in `vendor/`. FTS5 is off in the workspace's feature build (`photo-gallery-defaults`, `Cargo.toml:50`; `docs/plans/BOUNDED_MEMORY_PLAN.md` Pre-4.1), so the answer is no until a build turns it on (Pre-4.2).

**Cost:** an index over 70M paths adds to the catalog's size. It is measured against `CATALOG_SIZE_PLAN.md` before it is built.

**Decide:** which fields are searchable in v1; substring or whole-word matching (proposed: substring for paths, word for the
rest); whether the prefix syntax is in v1 (proposed: yes).

### 4.2 Colour search

**Why:** "the blue one" is a common way to look for a picture.

- A small palette per file (proposed: five dominant colours, in a perceptual colour space).
- The palette is computed in the thumbnail pass, from the decoded thumbnail, so the original is not read again.
- Search by picking a colour, or by another picture's palette. Results are ranked by distance.

**Storage:** a few bytes per file, checked against the 70M budget (`PLAN.md` §6).

**Decide:** the palette size (proposed: five); the colour space; whether existing libraries are filled in by a background
pass (proposed: yes).

### 4.3 Similar photos, without a model

**Why:** the only "similar" search today is the online one (Yandex). Every file already has PDQ hashes, so local similarity
needs no model.

- "Show similar" on a file lists the files whose PDQ hash is within the pairing radius (`PLAN.md` §5, radius 31), ordered by
  distance.
- Rotated and mirrored matches are included, because the PDQ variants are already stored.

**Depends on:** the tier-1 pairs (`crates/dedup/src/join.rs`). Nothing new.

**Decide:** whether the distance is shown or only the order (proposed: shown); whether the search reaches beyond the tier-1
radius (proposed: no, so the results are exact).

### 4.4 On this day

**Why:** a simple way to find old pictures again, from the taken dates the app already has.

- A view that lists the files taken on today's month and day, grouped by year. The user chooses the years.
- The taken-time rules of `PLAN.md` §8 M2 apply. Hidden files stay out unless "show hidden" is on.

**Decide:** whether the view opens at startup (proposed: no); whether the days around the date are included (proposed: no).

### 4.5 Map

**Why:** pictures with GPS can be browsed by place.

- A map pane or tab, with a point or a cluster for each geotagged file. Clicking a cluster filters the grid to it.
- Clusters are computed in Rust by grid cell, at the current zoom. The Rust side returns counts per cell, never every point,
  so the map stays fast at 70M points.

**Prerequisite:** GPS is not read. `crates/metadata` mentions GPS only in a comment. The import must read latitude, longitude
and altitude, which adds columns to `analysis`. That is a schema change. `PLAN.md` §8 M2 says the baseline is frozen at version 1 and every layout change is a migration; the catalog is at schema version 7 (`CATALOG_SCHEMA_VERSION`, `crates/model/src/versions.rs:67`).

**Decide:** the basemap, from an online tile server or bundled offline; whether the map shows exact coordinates or only
places (proposed: exact in the info panel, places on the map).

### 4.6 Place names

**Why:** coordinates mean little to a user. "Lisbon, Portugal" does.

- Each geotagged file gets the nearest city and country from a gazetteer bundled with the app, stored in the catalog.
- The place name appears in the info panel (§12.8), in the text search (§4.1) and on the map (§4.5). The lookup is offline.

**Depends on:** GPS reading (§4.5).

**Licence:** a gazetteer such as GeoNames is published under an open licence that requires attribution. Check the exact
licence and the attribution text before bundling (§16).

**Decide:** the granularity (city, region or country); the dataset; the attribution text shown in the app.

### 4.7 Library statistics

**Why:** before a cleanup, the user needs to know how much duplicates take up and where the space goes.

- A panel with counts by year, camera and extension; size per drive and per folder; and the files in duplicate groups with
  their total size.
- Once keepers exist (`PLAN.md` §5), it shows the space a cleanup would free.

**Cost:** these are aggregates over the whole catalog. At 70M rows they must be cached and refreshed when the catalog
changes. `UROCISSA_COMPARISON.md` proposes caching facets by `meta.seq`; `facets()` has no cache today.

**Decide:** where the panel lives; whether counts update live or on request; which figures go in v1 (proposed: counts and
sizes, before keepers exist).

### 4.8 Text inside images (OCR)

**Why:** screenshots, receipts and scanned pages hold text that people want to find. `DATABASE.md` mentions OCR only as a possible
later addition, with no design.

- Run OCR over selected images (screenshots and scans first), and store the recognised text in the search index (§4.1).
- OCR runs only on the machine. Results show a snippet of the matching text.
- OCR is off by default, and runs per folder or by rule.

**Depends on:** the search index (§4.1).

**Decide:** the engine (the Windows OCR API, if a desktop app can use it, or a bundled engine); the languages covered; whether OCR is off
by default (proposed: yes); which images are processed (proposed: screenshots and scans); and whether the index is FTS5 (§4.1) or
tantivy, which `DATABASE.md` names.

## 5. Metadata and corrections

### 5.1 Sidecar files

**Why:** much of a library's metadata is outside the image. Three kinds are common, and the app treats none of them as a source.

- XMP sidecars (`photo.CR3.xmp`, `photo.xmp`), written by Lightroom, darktable, Capture One and similar. They hold ratings,
  labels, keywords, crops and edit history. RAW edits live only there.
- Google Takeout JSON (`photo.jpg.json`), which holds when and where a picture was taken. Its times are often better than
  the file's, because an export can strip or change EXIF.
- Apple `.AAE` files, the edit recipe beside an iPhone photo.

**What the code does now:** nothing with sidecars. The XMP that `crates/metadata` reads is inside the image. A grep of
`crates/` for `sidecar` finds no metadata sidecar: only the catalog's own `-wal`, `-shm` and `-journal` files, and the log's run-file liveness sidecar (`<start>-<pid>.live`). The scanner keeps only folders and files whose extension is in the media table (`crates/scan/src/walk.rs:214-218`, `crates/model/src/media.rs`), so `.xmp` and `.json` files are ignored and get no row.

**Proposed:**

- Read: a sidecar is a metadata source for its file, read at import. The precedence is set per field and shown in the info
  panel: embedded metadata first, then the sidecar for fields the file lacks, then the catalog's own edits, which always win.
- Takeout's `photoTakenTime` and `geoData` are read as a source, and the user is told where each time came from.
- Write (RAW ratings): the rating and label go into a RAW's XMP sidecar, only when write-back is on. The writer changes only
  the fields it owns and keeps everything else in the sidecar. A sidecar the app did not create is never replaced.
- Moves and deletes: a sidecar moves with its file, and the rebind (`pair_after_scan`) carries it. A delete sends the sidecar to
  the Recycle Bin too, and the confirmation lists it.
- A sidecar is never a row of its own, and never counts as a duplicate or a missing file.

**Decide:** which sidecars v1 reads (proposed: XMP and Takeout JSON; `.AAE` later); whether the app writes to RAW sidecars
(`PLAN.md` puts it in "Later"); which source wins for dates.

### 5.2 Date correction

**Why:** a camera's clock may be wrong, or set to the wrong time zone. Date sorting, the date filters and shoots (§3.6) all
depend on the taken time.

- Shift the taken time of a selection by an offset, or set a time zone. A preview shows each file's old and new time.
- The correction is stored in the catalog with its source (a user correction). The sort and the filters use it.
- The file's own dates change only when write-back is on.
- The taken-time rules of `PLAN.md` §8 M2 still apply. A correction follows them and does not replace them.

**Decide:** whether a correction is written to files by default (proposed: no); whether it can be reverted from the history
(§10.9, proposed: yes).

### 5.3 Geotagging from GPX tracks, and pins

**Why:** many pictures have no GPS. A phone or watch track, or a pin placed by hand, can supply it.

- Import a GPX track. For each photo without GPS, take the track position at its taken time, within a tolerance, with a
  clock offset the user can set. The proposed coordinates are listed, and the user accepts them.
- Pin mode on the map (§4.5): place a pin for the selected files.
- Accepted coordinates are stored with their source (GPX, pin or camera), and written to files through write-back when it is
  on.

**Depends on:** GPS reading and the map (§4.5).

**Decide:** the time tolerance (proposed: 10 minutes); whether coordinates are written into files (proposed: only per batch,
on confirmation); KML as well as GPX.

### 5.4 Captions

**Why:** a short caption ("Grandma's 80th") is more useful than a file name.

- One free-text caption per file, stored in the catalog, shown in the info panel, searched by §4.1, and written to
  `XMP:Description` (and optionally the IPTC caption field) through write-back.

**Decide:** whether a caption can have several lines; which IPTC field; whether writing to files is the default (proposed: no).

### 5.5 Camera and lens names

**Why:** one camera often appears under several strings, which differ in case, spacing or the vendor's name. That splits the
facets and the statistics.

- A mapping from raw make, model and lens strings to a display name, which the user edits.
- The raw value stays in the catalog and never changes in the file. The mapping applies to the facets, the search and the
  statistics.
- Suggestions come from grouping strings that differ only in case, spacing or punctuation.

**Decide:** whether suggestions appear automatically (proposed: no, shown on request); whether a mapping is shared between
libraries (§13.1).

### 5.6 Metadata copy and paste

**Why:** after tagging one picture from a trip, the user wants the same tags and rating on the others.

- Copy a chosen set of fields from one file (rating, verdict, fix mark, tags, albums) and paste them onto the selection.
- Each paste is one undo step (§12.1).
- Pixel edits (rotation, crop, border marks) are not copied, because each file's pixels differ.

**Decide:** the fields that can be copied; whether pasted tags replace or merge the existing ones (proposed: merge).

### 5.7 Batch rename

**Why:** cameras name files `IMG_4031.JPG`, and users want the date or the event in the name.

- Rename the selection with a pattern of tokens (`{date}`, `{camera}`, `{seq}`, `{name}`). A preview lists every old and new name.
- A collision is refused, not quietly given a suffix.
- Renaming changes the user's originals, so it needs a confirmation.
- A renamed file keeps its analysis, because identity is the NTFS file ID (`PLAN.md` §4), so nothing is rehashed. Its sidecars (§5.1)
  move with it.
- Each rename is written to a log of old and new names, so the batch can be reversed from the app.

**Decide:** the token set; whether the log is in the catalog (proposed) or in a file; whether a batch can be undone from the app
(proposed: yes).

## 6. People

### 6.1 Face grouping

**Why:** a family library is mostly people. Grouping faces into people, and letting the user name them, is the most requested
feature of this kind of app.

- Detect faces in each image, in a pass after the import, at reduced resolution.
- Compute one identity embedding per face, and cluster the embeddings into people.
- The user names a person once, and the name applies to every face in that cluster. Faces the clustering gets wrong can be
  moved to another person or set aside.
- A people facet filters the grid, and a person's page shows their pictures.

**Where it runs:** with the embeddings in `PLAN.md` §9 decision 6. Face detection needs a decoded image, so it should share a
decode with the other passes (`DECODE_ONCE_PLAN.md`) rather than read the originals again.

**Cost:** unmeasured. The faces per second on this GPU, and the share of decode time for 70M images, need a measurement before
the pass is planned (§16).

**Privacy and licence:**

- Everything runs locally. Face data stays in the catalog and goes to no service.
- Face embeddings are biometric data in some places. The face table needs a written retention rule: deleting a person deletes
  their embeddings, and nothing else.
- Check the model's licence before choosing it. Several well-known face-recognition models are released only for
  non-commercial research. Record the licence in `docs/eval/MODELS.md` before anything ships.

**Storage:** `face` (file, box, detector score, embedding), `person` (id, name, created), `face_person` (face, person,
confirmed by the user).

**Depends on:** the ONNX Runtime path (`ort`) that `PLAN.md` §9 already plans for the embeddings.

**Decide:** the model and its licence; whether a name is written into files (proposed: no, not `XMP:PersonInImage`); whether this
waits for semantic search, so both share one runtime (proposed: yes); how many people a user can name before reviewing becomes
too costly.

## 7. Edits and derived files

All features in this section make new files, stacked with their sources (`MERGE_PLAN.md` §8). None changes a source.

### 7.1 Edits as stacked files

**Why:** a border cut and a lossless rotation rewrite the original. `crates/writeback/src/inplace.rs` copies the new bytes into
the original and removes the temp file on success, so no copy of the old bytes is kept. That conflicts with the rule in §1.

- A pixel edit (border cut, lossless rotation, crop) writes a **new file** beside the original, in the same folder, and stacks
  it with the original. The edit is the root that the grid shows, and the original is a hidden member with its bytes
  unchanged.
- The stack's kind is `edit`. Undoing an edit removes the edited file and its stack, after confirmation, and the file goes to
  the Recycle Bin.
- Metadata write-back (ratings, tags, GPS) still changes an original's metadata. That is separate, and stays behind its own
  setting.
- Edits made before this change are rewritten in place and cannot be recovered. This change does not undo them.

**Depends on:** stacking (`MERGE_PLAN.md` §8) and the duplicate rule in §14.

**Cost:** each edit is a full-size copy on disk. This needs a measurement on the library (§16).

**Decide:** the root of an edit stack (proposed: the edit); whether edits go beside the original or in an edits folder
(proposed: beside); whether write-back still rewrites an original's metadata (proposed: yes, when enabled).

### 7.2 Edit recipes

**Why:** a stacked copy costs disk space and a rescan for every edit. A crop or a rotation is a few numbers.

- Store a crop box, a rotation and a border cut as a recipe in the catalog. The viewer, the thumbnails and the export apply it,
  and the original is never touched.
- "Reset edit" removes the recipe. Export writes the edited pixels.
- The viewer, the thumbnail cache and duplicate pairing must all know about recipes. A thumbnail made with a recipe is remade
  when the recipe changes.

**Decide:** whether recipes come now or after stacking (proposed: after, since stacking is the simpler route); which edits get
recipes (proposed: crop and rotation first).

### 7.3 Before-and-after toggle

**Why:** the user wants to see what an edit changed, without leaving the viewer.

- In the viewer, flip between an edited picture and its original, using the stack from §7.1. For a recipe edit (§7.2), the
  toggle shows the picture without the recipe.
- A key press and a button. The view does not change size when it flips.

**Decide:** whether the toggle holds the original while a key is down, or switches on each press (proposed: each press).

### 7.4 RAW and JPEG companions

**Why:** a camera that saves RAW and JPEG together makes two files of one shot. The duplicate pairing would flag them, and they
are not duplicates.

- Pair a RAW with the JPEG of the same shot (same base name, same taken time), and group them as a stack of kind `companion`.
- One member is the root the grid shows. The other is hidden there and visible in the info panel.
- Deleting one member asks whether to delete both, and sends the files to the Recycle Bin.

**Depends on:** §7.1 and the duplicate rule in §14.

**Decide:** which member is the root (RAW or JPEG); whether ratings and tags apply to both members or only the root (proposed:
both); whether pairs match by name alone or by name and taken time (proposed: both).

### 7.5 Exposure brackets and HDR

**Why:** bracketed shots are common in landscapes and interiors, and merging them by hand is slow.

- Inside a shoot (§3.6), find brackets: files of one scene, taken within seconds, whose exposure values differ by a set step.
- Offer to merge them into one HDR still. The result is a new file, stacked with its sources, kind `hdr`. The sources are not
  changed.

**Depends on:** shoot grouping and stacking. The merge itself is new code. The plans have HDR only for video posters
(`PLAN.md`, "Later").

**Decide:** the method (exposure fusion needs no exposure values; a true HDR merge does; proposed: fusion first); the output
format (proposed: 8-bit JPEG in v1); detection from a button or automatic (proposed: a button). Moving subjects (ghosts) are not
handled in v1.

### 7.6 Time-lapse from a sequence

**Why:** a shoot of stills makes a short video, and the user already has the stills.

- Choose a shoot or a selection, order it by taken time, and set a frame rate. Render it with FFmpeg through `pg-video` into an
  MP4. The result is stacked with its shoot, kind `timelapse`.
- Frames are read at the output size.

**Decide:** where the video is written (proposed: beside the first file, stacked); the rule for mixed frame sizes (proposed: fit
each frame into the first frame's size, with bars); the default frame rate (proposed: 24).

### 7.7 Scanned-document cleanup

**Why:** scanned pages are often skewed, badly cropped or grey. The app treats them as photographs.

- For a selected scan, find the page's edges and skew, deskew and crop the page, and optionally lift the background to white.
- The result is a new file stacked with the scan, kind `scan-clean`. The scan is not changed. It works on a batch.
- The border detector (`crates/analysis/src/borders.rs`) finds bars, not page edges, so page edges need their own method.

**Decide:** the output format (proposed: the scan's own format, or PNG); whether background lifting is in v1 (proposed: no);
whether detection runs for new scans (proposed: no).

### 7.8 Panorama stitching

**Why:** a sweep of shots makes a wide picture. `MERGE_PLAN.md` puts panorama blending out of scope for the merge feature.

- Find a sweep within a shoot: sequential shots with overlap, from taken order and visual matching. Stitch them with a stitching
  library, and stack the result with its sources, kind `panorama`.
- The work is feature matching, blending and exposure matching, which is more than the merge feature needs.

**Decide:** whether to build it at all (proposed: last, if at all); the stitching library and its licence; automatic or manual
detection.

## 8. Getting pictures out

### 8.1 Export

**Why:** pictures have to leave the library for other programs, phones, print shops and web pages.

- From a selection or an album, copy the files to a chosen folder.
- Size: the original, or a fit box (for example 2048 px on the long side), resized with the same Magic Kernel Sharp resize the
  viewer and thumbnails use (`crates/codec/src/resize.rs`).
- Format and quality: the original format, or JPEG at a chosen quality.
- Metadata: keep all, or strip. GPS is stripped by default.
- Copyright and watermark: a creator name and a copyright notice, written to the copy's `XMP:Creator` and
  `XMP:Rights`, and an optional text or image watermark at a chosen corner, with its size relative to the image and its opacity
  set. A watermark is pixels, so stripping metadata does not remove it.
- Alt text: an optional description per picture. In an HTML export it becomes the image's `alt` attribute. In the copy it becomes
  the caption (§5.4). When there is no caption, the export leaves it empty and says so.
- Names: the original name, or a pattern such as `{date}_{name}`. A name that exists in the target gets a suffix, and nothing in
  the target folder is overwritten.
- Originals are never changed, and nothing is deleted.
- Export to a folder outside the library by default. A copy inside a library folder would be scanned, and its resized copy would
  pair with the original as a duplicate.

**Decide:** the default size (proposed: the original); the metadata default (proposed: strip GPS, keep the rest); whether a zip is
wanted; whether an HTML export is in v1 (proposed: yes, since alt text needs it); whether an empty alt text blocks the export
(proposed: no, with a warning); the default watermark position; whether originals' metadata is ever written for copyright
(proposed: no).

### 8.2 Export presets

**Why:** the same export settings are used again and again: for social, for the web, for print.

- A preset holds the size, format and quality, metadata choice, watermark, copyright and file-name pattern. One click runs it.
- Presets are part of the export (§8.1), not a separate feature.

**Decide:** whether presets ship with defaults (proposed: three, for web, social and print); whether they are per library (§13.1)
or per app (proposed: per app).

### 8.3 Contact sheets

**Why:** a one-page overview of a folder or album is useful for sharing and for a quick look at a shoot. It is an export format,
not a print product.

- A grid of the selected thumbnails, with optional captions (file name, date, rating).
- The layout comes from `crates/client/src/layout.rs`, or a fixed grid. Output is PNG, JPEG or PDF. The page size is a preset or a
  pixel size.
- Thumbnails for the sheet are made at the export's size, so the thumbnail cache does not limit the sheet.

**Decide:** the output formats in v1; page-size presets; whether captions include file names by default.

### 8.4 Redaction before sharing

**Why:** sharing a picture can reveal faces, licence plates or a screen's contents.

- In an export, find faces (from §6.1), licence plates and screens, and offer to blur or pixelate each one in the copy.
- The user reviews every detection and can add a box by hand. Detections the user has not reviewed are not applied.
- The original is never changed. The redacted copy is an export, not a stacked library file, so it is not paired as a duplicate.

**Cautions:** a blur does not always hide identity. The dialog says so, and the default is pixelation at a coarse block size.
Plates and screens need their own detectors, each with its own licence check.

**Decide:** which regions are in v1 (proposed: faces and manual boxes); blur or pixelate (proposed: pixelate); whether detection runs at
export or from a button (proposed: a button).

### 8.5 One-way sync to a folder

**Why:** a phone's sync folder, or a folder for another device, should hold a chosen set of pictures: an album, or a rule such as
"rating 5".

- Keep a folder mirrored with an album or a rule. Files are copied outward only.
- A picture that leaves the set is removed from the target only after the user confirms. The source is never changed.
- The target is never a library root. A target inside the library would be scanned again, so the sync refuses it.
- `MOUNT_POINTS_PLAN.md` keeps cloud-sync folders refused as library roots (decision 8), so it does not bring them in. This is the outward direction.

**Decide:** whether removals from the target are confirmed each time or once per run (proposed: once per run); whether a network path
can be a target (proposed: not in v1).

### 8.6 Casting to a TV

**Why:** a slideshow is better on a large screen. The web client covers viewing from a browser on the LAN, not sending pictures to a
TV.

- Send a slideshow of chosen files to a renderer on the LAN, using DLNA/UPnP or a Chromecast-style device. The app serves the files
  only while a cast runs.
- The listener is the web client's LAN listener, if it is built as `docs/webclient/WEB_CLIENT_RECONCILED.md` §5 describes, or a
  separate one.

**Cautions:** serving originals exposes them to every device on the network. A cast needs pairing, an always-visible stop control,
and it never includes hidden files.

**Decide:** the first protocol (DLNA, or Chromecast); the listener; how a device is paired.

### 8.7 Wallpaper

**Why:** a chosen picture as the desktop background is a common request.

- Set a picture as the Windows wallpaper, through the Windows API. The app scales it to the monitor from the original, using the
  viewer's resize.

**Decide:** whether a daily change from an album is in v1 (proposed: no); which monitor the wallpaper uses on a multi-monitor setup
(proposed: all monitors, each at its own size). A screensaver that cycles a rated album is a later item, because it needs
packaging that the wallpaper does not.

### 8.8 Dragging files out

**Why:** a user drags a picture from the grid into Explorer or another program.

- Drag-out from the grid. It needs a C++ bridge like `crates/desktop-shared/cpp/clipboard.cpp`, because QML's drag handlers do not start a
  file drag for other programs.

**Decide:** whether drag-out copies or moves by default (proposed: copies).

### 8.9 Video frame capture

**Why:** a user sees a good moment in a video and wants it as a still picture.

- While a video plays, save the current frame as an image. The frame is decoded through FFmpeg, which the app loads at run time
  (`pg-video`).
- The image goes to a chosen folder, outside the library by default, so it is not paired as a duplicate. It joins the library only
  if the user adds that folder.

**Check first:** the frame must be the one shown, not the nearest keyframe. That needs testing against FFmpeg's seek on the library's
codecs (§16).

**Decide:** the output format (proposed: PNG); the output folder (proposed: outside the library); whether the saved frame joins the
library (proposed: no).

## 9. Bringing pictures in

### 9.1 Import from a card or folder

**Why:** new pictures arrive on memory cards and in phone sync folders. Users want them copied in, sorted, and checked against what the
library already holds.

- Choose a source: a card, a phone folder that mounts as a drive, or any folder. Each file is copied in, hashed on arrival, and skipped
  if its hash is already in the library.
- The destination is a pattern, such as `{yyyy}\{mm}`. The source is never changed by the import.
- Devices that do not mount as drives (MTP on Windows) are not in v1. That needs its own design.

**Decide:** the destination pattern; whether the source is ever removed after an import (proposed: never automatically); whether MTP is
wanted at all.

### 9.2 Import batches

**Why:** after an import, the user wants to see what came in, and to undo that import as a whole.

- Each import is recorded as a batch: its source, the time and the file count. The app lists the batches and shows the last import.
- A batch can be removed from the library. Removal changes the catalog only, and never a file on disk. A later scan can add the files
  back, if the user chooses.

**Note:** `DATABASE.md` mentions "import batches", but there it means write batching for speed. This is a different feature.

**Decide:** whether removing a batch also removes its album and stack membership (proposed: yes, with counts shown first); whether the
batch list is kept after removal (proposed: no).

### 9.3 Ignore rules

**Why:** the plans have folder removal but no rule for "skip files like this". Cloud temp files and `Thumbs.db` cannot enter the library (only `EXTENSIONS` files are recorded, and `crates/scan/src/skip.rs` skips some folders by name); generated previews with a media extension can end up in
the library.

- Glob patterns for file and folder names, checked by the scanner (`crates/scan`), so an ignored file is never listed.
- A new rule that matches a file already in the catalog hides it (§3.7). It does not delete it. Removing a rule shows the file again on the
  next scan.

**Decide:** where the rules are stored (proposed: the catalog, so a backup carries them); the default patterns; whether a rule covers
subfolders by default.

### 9.4 Live Photos and motion photos

**Why:** an iPhone Live Photo is a still and a short video that share a content ID. Android motion photos are similar. Today each half is a
separate item.

- Pair the still and the video, and show one grid item. Pressing and holding, or hovering, plays the video.
- The pair is one unit for rating, tagging and deleting. Pairs match by content ID. Without an ID, a pair is suggested by name and time,
  and the user confirms it.

**Checked:** nothing in `crates/` reads a content ID or a motion-photo marker. The import must add both.

**Decide:** whether a pair is always one unit (proposed: yes); whether the name-and-time suggestion is in v1 (proposed: yes).

### 9.5 Import from Lightroom and digiKam catalogs

**Why:** many users have years of ratings, keywords and collections in those programs. `DATABASE.md` lists both catalogs as SQLite files,
in a research table only.

- A read-only import. Each file is matched by path, and by hash where the path has changed.
- Ratings, keywords (as tags, §3.3), collections (as albums, §3.1) and captions are copied in. The other program's catalog is never
  written.
- The import ends with a report of matched and unmatched files, and why.

**Cautions:** these schemas are not documented and change between versions, so the import checks the version and refuses one it does not
know. Lightroom holds its catalog open while it runs, so the import works on a copy.

**Decide:** which program comes first (proposed: Lightroom Classic); whether collections are imported (proposed: yes); whether unmatched
files are listed in full (proposed: yes).

## 10. Keeping the library safe

### 10.1 Catalog backup and restore

**Why:** the catalog is the source of truth. Ratings, border marks, albums, tags and faces exist only in it unless write-back is on, and
write-back covers images only. The copies the app keeps today (`catalog.sqlite.replaced`, from a rebuild, and `catalog.sqlite.pre-v<N>.bak`, from a migration) are not backups, because they
exist only after a rebuild or a migration.

- A backup is a copy made while the app runs, with SQLite's online backup API or `VACUUM INTO`. It runs at a set interval, on idle, and on
  request.
- Backups go to a folder on D:, not the system drive (`PLAN.md` §1).
- Restore: with the app closed, a chosen backup becomes the catalog. The current catalog is kept as `catalog.sqlite.replaced`, the way a
  rebuild keeps it, by the rebuild's own state machine (`crates/catalog/src/rebuild.rs`, `move_parts`), not `pg-dbfile`'s replace.
- Do not copy the catalog file while the app runs. A WAL catalog copied without its `-wal` file gives a stale snapshot (SEC-171 and SEC-188
  in `SECURITY_FLOW_REVIEW.md`).
- The thumbnail cache is disposable (`PLAN.md` §6) and is not backed up.

**Decide:** the interval and the number kept (proposed: 7 daily and 4 weekly); whether old backups are pruned automatically (proposed: never
without the user's say-so; the rule is shown in settings).

### 10.2 Catalog health and kept files

**Why:** the app keeps `catalog.sqlite.replaced` and `catalog.sqlite.pre-v<N>.bak` files and never deletes them (`PLAN.md` §8 M2). They can take disk space without the user
knowing, and nothing in the app checks the catalog.

- A health panel shows an integrity check (SQLite's own, on request), the size and date of each kept file, and the age of the newest backup
  and whether it opens.
- Old kept files can be removed one at a time, after confirmation. Each goes to the Recycle Bin.

**Decide:** how old a kept file must be before it is offered for removal (proposed: 30 days); whether the integrity check runs at startup
(proposed: no).

### 10.3 Integrity check

**Why:** the catalog stores each file's BLAKE3 hash, but change detection uses only size and modified time (`PLAN.md` §4). A file that
changes on disk with those two unchanged goes unnoticed. For an archive, that is the failure that matters most.

- A verify pass re-hashes originals and compares each with its stored hash. A file whose hash differs while its size and time did not is
  reported as a possible corruption. The app never rewrites or deletes it.
- The pass runs on request or on a schedule, can be resumed, and reads in disk order (`PLAN.md` §4).
- A full verify reads the whole library. `PLAN.md` §4 estimates 1 to 3 days for one full read of the 21.4 TB library on this HDD. The pass
  is throttled and shows its progress.

**Storage:** a last-verified time per file.

**Decide:** the schedule; a full or rolling verify (for example, the oldest 1% each week); whether a changed file only raises a notice
(proposed: yes).

### 10.4 Free-space guard

**Why:** jobs fail when a drive fills up. The inbox reports its own write failures after they happen (`crates/app/src/inbox/journal.rs`). Before work starts, pg-spill refuses a claim the disk cannot hold (`crates/spill/src/error.rs`), and the catalog checks room before a migration or a VACUUM (`crates/catalog/src/lifecycle.rs`). Thumbnails, edit stacks, exports, backups and moves all use space.

- Before a job starts, estimate its space need: the thumbnail cache's cap, the size of an edit copy, an export's total, a backup's size.
  Compare it with the free space on that drive plus a margin.
- If there is not enough, the job pauses with a notice that names the drive and the shortfall, and resumes when space is freed.
- At startup, warn when a drive that holds a library, the catalog or the thumbnail cache is nearly full.

**Decide:** the margin (proposed: 5% of the drive or 5 GB, whichever is smaller); whether a paused job waits or asks the user.

### 10.5 Move and consolidate

**Why:** the app cannot move files. The rebind handles moves made outside the app (`OPEN_ITEMS.md`), but nothing in the app moves a file or a
folder to another drive.

- Move the selection to a target folder or drive. Each file is copied, the copy's BLAKE3 hash is checked against the original, and the
  catalog is updated to the new path.
- The source is removed only after the user confirms, and then to the Recycle Bin.
- A move that stops partway can resume from a journal. A copy made but not yet confirmed never removes its source.
- Collisions are refused. Sidecars move with their file (§5.1).

**Depends on:** the integrity check (§10.3), so that files are known good before any is moved.

**Decide:** whether removal is confirmed once per batch or once at the end (proposed: once at the end); whether a verify pass must finish
before any source is removed (proposed: yes).

### 10.6 Folder compare

**Why:** before consolidating or deleting a drive, the user needs to know what the other copy has that this one does not.

- Choose two folders or drives. List the files only in A, only in B, identical by hash, and present in both with different contents.
- The lists come from the hashes already in the catalog. Missing hashes are computed on demand, with progress shown.
- Read-only. The result can be exported as CSV (not yet specified: §8.1 covers file exports and has no CSV).

**Decide:** match by content only, or by name and content (proposed: content, with names shown).

### 10.7 Archive places

**Why:** users move old originals to an external disk or a NAS, and still want to browse them.

- A "move to archive" action, built on the move in §10.5, records a named archive place with its last known volume.
- The catalog keeps the rows, the thumbnails and the metadata, and shows each item as "on archive X". Opening one asks for the archive to be connected.
- This extends the waiting roots in `MOUNT_POINTS_PLAN.md` with a name and a user action. It does not change what happens when a drive is disconnected.
- The hashes stay in the catalog, so a file that returns is recognised.

**Decide:** whether a move to an archive needs verification (proposed: yes); how the archive's name is shown; whether thumbnails of archived
files stay on the local drive (proposed: yes).

### 10.8 Recently removed

**Why:** files the app sends to the Recycle Bin disappear from the grid, and restoring them is left to Explorer.

- A list of every file the app removed, with its original path, the time, its size and the reason (a duplicate removal, a move). Each entry opens the Recycle Bin in Explorer.
- The entries come from the per-file history (§10.9). The list records what happened and never restores a file on its own. Taking an
  entry off the list does not empty the Recycle Bin.

**Decide:** how long an entry stays on the list; whether the list is per library (§13.1) or shared.

### 10.9 Per-file history

**Why:** a user who wants to know what the app did to a file, and when, cannot find out today. The undo stack (§12.1) also needs a record of
what changed.

- An append-only log per file: rating, flag, tag, album, rename, move, rotation, border cut, and the result of each write-back.
- It is shown in the info panel (§12.8) and feeds the undo stack and §10.8.
- The history is read one file at a time, never loaded whole, so it does not add to memory as the library grows.

**Storage:** a `file_history` table: file, time, kind, and the value before and after.

**Decide:** keep every entry, or the last N per file (proposed: every entry); whether history appears in exports (proposed: no).

### 10.10 Hiding and what it does not do

Hidden items are described in §3.7. This section sets out the limit. The catalog and the originals are unencrypted, so a hidden file can
be found by anyone who can read the folder. The same holds for the backups.

### 10.11 App lock and encryption

**Why:** on a shared computer, the library and any hidden files should not open for whoever sits down.

- An optional lock at startup and after a period of idle time, opened with Windows Hello or the Windows PIN. Hidden files show only after
  an unlock.
- The lock protects the screen, not the files. Encryption of the catalog and the originals is a separate decision, with its own cost.

**Decide:** the idle time (proposed: 10 minutes); whether the lock covers the whole app or only the viewer and hidden files (proposed:
the whole app); whether encryption is wanted at all.

## 11. Duplicates beyond the review

- Collapse duplicates in the grid: show only each group's keeper, with a toggle. This depends on grouping (`PLAN.md` §8 M3), so it comes after
  it.
- Compare several images: a side-by-side view of 2, 4 or 9 selected images, with zoom and pan kept in step. Keys rate or pick each image
  without leaving the view. The duplicate compare, once built, handles pairs; this handles a set.

**Decide:** the maximum count in the compare view (proposed: 9); whether the view sorts by rating (proposed: no).

## 12. Using the app

### 12.1 Undo for catalog edits

There is no undo in the desktop code (checked). Ratings, border marks, verdicts, fix marks, albums and tags can be changed by mistake. A short undo stack for
catalog edits is cheap. It does not cover the Recycle Bin, whose restore is done in Explorer (`PLAN.md` §5).

**Depends on:** the per-file history (§10.9), so both use one log.

### 12.2 Missing files and relink

The catalog marks a file missing when it disappears, but no screen lists the missing rows (checked). The rebind (`pair_after_scan`) handles
moves made while the app was closed, but not a file moved out of the library's folders.

- A "Missing" facet, and a relink action that finds the new path by the file's stored hashes (BLAKE3 and PDQ).

### 12.3 Review queue

Several features leave work for the user: new unrated imports, duplicate groups waiting for a choice, faces to name, and OCR results to check.
Nothing collects them. The inbox (`NOTIFICATIONS_PLAN.md`) holds notices, not decisions, so the queue is separate.

- One list of everything that needs a decision, with a count. Each item links to its screen.
- An item leaves the queue when its decision is made, not when it is seen.

**Decide:** which kinds of work the queue shows in v1 (proposed: unrated imports and duplicate groups); whether its count shows in the status
bar (proposed: yes).

### 12.4 Timeline of dates

The grid sorts and filters by date, but has no date headers and no timeline scrubber (checked). The web client's notes mention timelines in
other apps (`docs/webclient/WEB_CLIENT.md`), not this one.

**Decide:** whether the timeline is a header per month, a scrubber, or both (proposed: headers first).

### 12.5 Slideshow

A full-screen, timed view that uses the existing viewer. It needs a delay setting and a way to stop.

**Decide:** the default delay (proposed: five seconds).

### 12.6 Command palette

The app has many actions and shortcuts, and a user cannot find them all. A searchable list of every action, with its shortcut, makes them
findable. The keys are already in `crates/desktop-shared/src/keymap.rs` (its Qt glue; the map is pg-client's, `crates/client/src/keys.rs`) and `crates/desktop-shared/qml/GlobalShortcuts.qml`.

- One table of actions, which the shortcuts, the menus and the palette all read.

**Decide:** keyboard only, or menus too (proposed: both); whether settings toggles appear in it (proposed: yes).

### 12.7 Accessibility

A desktop app should work with a screen reader, from the keyboard alone, with large text and in high contrast. Accessible names exist on a
few controls (`InboxPanel.qml`, `LaneRow.qml`, `RatingBar.qml`, `StatusBar.qml`, `GridCell.qml` and others). Some plans specify accessibility per control (`VERDICT_FIX_PLAN.md`, `VOLUME_OFFLINE_PLAN.md`); no plan covers it as a whole, and `LANGUAGES.md` covers translation, not this.

- An accessible name and role for every control, and the grid's current selection announced.
- Every action reachable from the keyboard, with a visible focus ring.
- Text that follows the Windows text size, and a high-contrast theme that follows the system setting.
- Announcements for background progress and duplicate counts.

**Depends on:** nothing. It starts early and runs alongside the rest, because it is cheaper to build in than to add later.

**Decide:** the contrast target (proposed: WCAG AA); the screen reader used for testing (proposed: Narrator).

### 12.8 File info panel

The grid shows pictures, but nothing shows what the app knows about one. I found no info panel in the QML (checked there; confirm in the app).

- Sections: capture (camera, lens, exposure, the date and its source), file (path, size, modified time, file ID), analysis (dimensions,
  orientation, frames, duration), identity (BLAKE3, XXH3, PDQ), and duplicates (each match, its tier and distance).
- Where a sidecar is a source (§5.1), each value shows which file it came from.

**Source:** EXIF is read by `crates/metadata`, and the rest is in the catalog.

**Decide:** a side panel or an overlay (proposed: side panel); raw hashes or only the duplicate summary (proposed: summary, with raw on request);
which EXIF fields show by default.

### 12.9 File actions

The app cannot copy a file's path or show the file in Explorer. The only "Reveal" opens the file inside the app (checked: nothing in `crates/`
calls `explorer.exe`, `SHOpenFolderAndSelectItems` or `ShellExecute`).

- From the context menu and the keyboard: copy path, copy name, show in Explorer (selecting the file), and open with the default program or a
  chosen one.
- Copying reuses the clipboard bridge (`crates/desktop-shared/cpp/clipboard.cpp`), which today copies only the inbox's text.

**Cautions:** opening an online-only cloud file downloads it (`OPEN_ITEMS.md`, S-17.7), so the action says so first. Opening in another
program runs that program on the original, and nothing is written back.

**Decide:** the v1 set of actions; the default program for "open with"; whether to confirm before a cloud file is downloaded (proposed: yes).

### 12.10 Scheduled and power-aware background work

The background passes (hashing, thumbnails, borders) run whenever the app is open. Laptop users, and users with a busy machine, want them at set
times or only on mains power.

- A schedule of hours in which the passes run, and an option to pause on battery power, with a notice. Passes resume on their own when the
  condition is met.
- This is separate from the throttling planned for use of the UI (`PLAN.md` §8 M4).

**Decide:** the default (proposed: no schedule, and no battery rule, so behaviour is unchanged); the battery threshold, if any.

### 12.11 First-run setup

A new user meets the app with no library and no idea what it will do to their files. The existing "onboarding" in `LANGUAGES.md` is for
translators, not users.

- A short sequence on first launch, skippable with the defaults: choose the folders to add (the scan writes nothing to any file); choose the
  defaults (duplicate detection and border detection on, write-back off, the thumbnail cache cap of `PLAN.md` §6); and a plain statement of
  what the app changes.
- The catalog and the cache go to a folder the user picks, not the system drive. The sequence can be reopened from the settings.

**Decide:** write-back off by default (proposed: yes); duplicate detection on by default (proposed: yes, since it only reads files); where the
catalog and cache go by default (proposed: a folder the user picks).

### 12.12 In-app help

Many features need explaining, and the non-destructive rules are not obvious: what the app deletes (only to the Recycle Bin, after
confirmation), what it writes to files (only through write-back, or a feature the user turns on), and what stays in the catalog.

- A help panel with short pages, one per area: the library, duplicates, edits, writing to files, backups. Each page says what its features
  change on disk and links to the actions.
- Keyboard shortcuts are listed there and in the command palette (§12.6). The text goes through `crates/wording`, so it can be translated.

**Decide:** offline only (proposed: yes); where the help text lives (proposed: a `docs/help` folder, read by the app).

### 12.13 Support bundle

A bug report needs the logs and the versions. A user should not have to find those files, or send photos, to report a problem.

- One button, in the log panel or the settings, writes a zip with: the app version and build, the Windows version, the settings, the catalog's
  counts and schema version, the recent logs (`docs/reference/LOGGING.md`), and the recent failure ledgers (`IMPORT_FAILURES_PLAN.md`).
- No photos are included. File names and folder paths are left out unless the user ticks "include paths". Logs can contain paths, so they are
  scrubbed by default. The privacy rules in `docs/reference/LOGGING.md` come first.
- The zip goes where the user chooses, and the app sends it nowhere.

**Decide:** whether paths are included (proposed: no); whether the catalog's counts are included (proposed: yes).

## 13. Libraries and accounts

### 13.1 Multiple libraries

Some users keep work and personal pictures apart, with separate duplicate groups and backups.

- Each library is its own folder with its own catalog, and the app switches between them. Jobs, lanes, the thumbnail cache and the backups
  are per library. Duplicate detection never crosses libraries.
- The catalog's location is already configurable (`PG_HOME` and `PG_CATALOG_DIR`). That is a starting point, not a design.

**Cost:** large. Every job, the cache, the settings and the backups become per library.

**Decide:** whether albums (§3.1) and shoots (§3.6) cover the need instead; whether a library can be opened read-only (proposed: yes).

### 13.2 Family or multi-user accounts

A household shares one library, and each person wants their own ratings, albums and hidden files.

- Per-user data in the catalog: ratings, flags, tags, albums, history and hidden files, each keyed by a user. Files and their shared metadata
  are the same for everyone.
- Write-back conflicts with this. One user's rating cannot be written into a file that another user rates differently, so write-back applies
  only to one owner's view, or is off for shared files.

**Status:** large, and it changes the single-catalog design. Considered, and not recommended now.

**Decide:** whether to plan it at all (proposed: no, not now); whether each user's data goes in the same catalog or in separate ones.

## 14. Rules for every feature

- **Stacked files and duplicates.** Members of one stack (edits, companions, brackets, panoramas, time-lapses, scan cleanups) are left out of
  duplicate pairing, and a stack is never suggested as duplicates. Until this rule exists, every edit would show up as a duplicate.
- **Exports stay out of the library.** An export inside a library folder would be scanned and paired with its source.
- **Write-back only on request.** A value is written into a file only when write-back is on, or the user asks. Each write changes only the
  fields the app owns, and keeps everything else in the file.
- **Schema changes.** Every catalog addition is a schema change. From schema version 2 on, it is a migration step (`PLAN.md` §8 M2; the catalog is at version 7). Each feature names
  its table or column.
- **Size.** Every catalog addition gets a size estimate, checked against `CATALOG_SIZE_PLAN.md` and the 70M budget (`PLAN.md` §6).
- **Privacy.** Location, face data and captions stay local. GPS is stripped on export by default.
- **Licences.** Any bundled model, dataset or library is checked, and its licence recorded (`docs/eval/MODELS.md` for models), before it ships.
- **Testing.** Tests use synthetic files, or the ExifTool clone's `t/images`, never samples taken from the machine. Runtime checks use a scratch
  catalog, never the real one.

## 15. Order of work

The order follows dependencies. Within a group, features are independent unless a feature says otherwise.

- **Safety first:** catalog backup (§10.1), catalog health (§10.2), the free-space guard (§10.4), the integrity check (§10.3), and the per-file
  history (§10.9), which the undo stack needs.
- **Organising and finding:** albums (§3.1), tags (§3.3), folder tags (§3.4), culling flags (§3.5; 2026-12-18: built as verdicts and fix marks by `VERDICT_FIX_PLAN.md`, which supersedes §3.5; rejects are hidden by default via `Query.hide_rejected`), text search (§4.1), similar photos (§4.3),
  colour search (§4.2), On this day (§4.4), statistics (§4.7), camera names (§5.5), captions (§5.4), metadata copy and paste (§5.6), the file
  info panel and actions (§12.8, §12.9), undo (§12.1), and accessibility, which runs from the start.
- **Stacking-based work,** after stacking (`MERGE_PLAN.md` §8) exists: edits as stacks (§7.1), the before-and-after toggle (§7.3), RAW and JPEG
  companions (§7.4), brackets and HDR (§7.5), time-lapse (§7.6), and scan cleanup (§7.7).
- **Exchange:** the export and its presets (§8.1, §8.2), contact sheets (§8.3), import from a card (§9.1), import batches (§9.2), ignore rules
  (§9.3), one-way sync (§8.5), Live Photos (§9.4), and the Lightroom and digiKam import (§9.5).
- **Places:** GPS reading and the map (§4.5), place names (§4.6), and geotagging (§5.3).
- **Before the first user release:** first-run setup (§12.11), in-app help (§12.12), and the support bundle (§12.13).
- **Large, or waiting on a decision:** face grouping (§6.1), redaction (§8.4), OCR (§4.8), edit recipes (§7.2), panoramas
  (§7.8), casting (§8.6), multiple libraries (§13.1), app lock and encryption (§10.11), and accounts (§13.2, not recommended now).

## 16. Claims not yet verified

- **Full-text search:** whether the rusqlite fork's bundled SQLite has FTS5. The fork is not in `vendor/`, so its features could not be read
  from this checkout (§4.1). 2026-12-18: answered: no. The workspace enables `photo-gallery-defaults` (`Cargo.toml:50`), and the pinned fork (`darktorres/rusqlite` rev `6f5c6dab`, `Cargo.toml:175`) leaves FTS5 out of that build on purpose (`libsqlite3-sys/build.rs:344-353`: a crafted catalog reaches the FTS5 code even with `trusted_schema` off). Turning it back on (`LIBSQLITE3_FLAGS` with `-DSQLITE_ENABLE_FTS5`, or a fork change) is an owner decision.
- **Sidecars:** whether the scanner accepts `.xmp` and `.json` files. Answered: the scanner records only the extensions in `pg_model::media::EXTENSIONS` (`crates/model/src/media.rs`), and `.xmp` and `.json` are not among them. No sidecar code was found
  (§5.1).
- **Frame capture:** whether FFmpeg's seek gives the exact frame shown, not the nearest keyframe (checked only by reasoning; to test on the
  library's codecs).
- **Battery rule:** the Windows power-status call, and whether the app can use it (§12.10).
- **Gazetteer:** the GeoNames licence and its attribution text (§4.6).
- **OCR:** whether the Windows OCR API can be used from a desktop app (§4.8).
- **Absence checks:** no info panel and no Explorer action exist in `crates/`, which now holds the desktop split across several crates (checked in the QML and the Rust code; confirm in the running app).
- **Costs, not measured:** the size of an edit copy (§7.1), the face pass's throughput (§6.1), the full verify's time (§10.3), and the palette's
  storage at 70M (§4.2).
- **Import and HEIC:** no HEIC decoder exists (checked). A HEIC file is not in `pg_model::media::EXTENSIONS` (`crates/model/src/media.rs`), so the scanner never lists it and it never reaches the import.
