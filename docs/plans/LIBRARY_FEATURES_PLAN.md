# Library features: albums, tags, search, export, map, faces, sidecars, backup, and the gaps around them

> Record: content as of commit `1d99ea4b`, 2026-11-29.

Status: **design, not built.** Nothing here is in the code, and nothing is measured unless a section says so. The
items that are already planned elsewhere are listed in §2 and are not designed again here. The user decisions each
section needs are in its "Decisions" line, and they are collected in §9.

## 1. Summary

The app detects duplicates and makes them easy to see, but a library of this size also needs ways to **organise**,
**find**, **share** and **keep** its contents. The features below are the ones that users of large photo libraries
expect and that no plan covers yet:

- Organise: albums (§3.1), tags and keywords (§3.2).
- Find: text search (§3.3), a map view (§3.5).
- Get pictures out: export (§3.4).
- Find people: face grouping (§3.8).
- Keep it safe: catalog backup and restore (§3.6), and sidecar files (§3.7).
- Smaller gaps found in the code (§5): undo for catalog edits, a view and relink for missing files, drag-out to other
  programs, a timeline of dates, and a slideshow.

Sections 3.9–3.20 add twelve smaller features: file info, file actions, culling flags, batch rename, shoot grouping,
library statistics, import ignore rules, hidden items, metadata copy and paste, a command palette, multiple libraries,
and offline place names. Sections 3.21–3.30 add ten more: an integrity check, Live Photos and motion photos, folder
compare, move and consolidate, import from a card, smart collections, video frame capture, scheduled work,
accessibility, and per-file history. Sections 3.31–3.38 add eight more: edits as stacked files, edit recipes, similar
photos without a model, geotagging from GPX tracks and pins, date correction, captions, folder names as tags, and import
from Lightroom and digiKam catalogs. Sections 3.39–3.46 add eight more: RAW and JPEG companions, a list of recently
removed files, a free-space guard, contact sheets, copyright and watermark on export, comparing several images, catalog
health, and camera name cleanup. Sections 3.47–3.50 add four more: "On this day", casting to a TV, app lock, and
family or multi-user accounts. Sections 3.51–3.53 add three more: first-run setup, in-app help, and a support bundle. Sections 3.54–3.59 add six more:
colour search, exposure brackets and HDR merge, time-lapse, archive places, text search inside images, and panorama
stitching. Sections 3.60–3.65 add six more: import batches, one-way sync to a folder, export presets, a before-and-after
toggle, wallpaper, and a review queue. Sections 3.66–3.68 add three more: redaction before sharing, scanned-document
cleanup, and alt text on export.

Every feature here follows the project's rules. Nothing is deleted or changed in an original file unless the user asks
for it, and the catalog remains the source of truth for what the app itself knows.

## 2. Already planned elsewhere (not designed here)

- **Duplicate review UI** (groups, compare, keep, delete, "not a duplicate"): `PLAN.md` §7 ("Duplicate review") and §8 M3. Its grouping is not built.
- **Delete to the Recycle Bin from the app:** `PLAN.md` §5 ("Removal (not built)"). It is part of the duplicate review, so it is built with it.
- **Cloud-file placeholders downloaded by the grid (a defect):** `OPEN_ITEMS.md`, "S-17.7" (the defect and the proposed design).
- **HEIC, AVIF, RAW and JPEG XL decoding:** `PLAN.md` §8, "Later" ("More formats"). The code has no HEIC decoder; `crates/client/src/facets.rs` only names the extension in a test.
- **Taskbar progress, window size and position, status-line text, inbox bell icon:** `OPEN_ITEMS.md`, "Pipeline" and "UI" sections.
- **Yandex similar-image count is fixed at 5:** `OPEN_ITEMS.md`, "Yandex".
- **Throttling while the UI is in use:** `PLAN.md` §8 M4.
- **Browsing any folder, not only the catalog's:** `PLAN.md` §8, "Later".
- **Semantic text search (SigLIP) and AI keywords:** `PLAN.md` §8 "Later" and §9 decision 2. Its text search is separate from §3.3 below.
- **Phone and browser client:** `docs/webclient/`.
- **Video player choice:** `OPEN_ITEMS.md`, "Video player".

## 3. New features

### 3.1 Albums

**Why:** a user wants to group pictures for a trip, a project or a client without moving files. Folders do not do this,
because a file lives in one folder but may belong to many groups.

**What:**

- An album is a named, ordered list of files. A file can be in any number of albums.
- Albums appear as a virtual section of the tree, beside the folders. Opening one shows its files in their album order,
  and the usual filters, ratings and duplicate facets work on it.
- Dragging or adding files to an album never moves or copies them. Removing a file from an album never touches the file.
- A file that is deleted or marked missing stays in the album as a missing entry, shown as such.

**Storage (catalog):** `album` (id, name, created) and `album_member` (album id, file id, position). Positions are
integers, renumbered when they run short. Both tables are in the catalog, so they are in the backup (§3.6).

**Overlap:** saved views already exist (`PLAN.md` §8 M2: "saved views and a restored session"). A smart album, which is
defined by a query, is a saved view with a name. Decide whether albums and saved views are one feature with two kinds
of content, or two features.

**Decisions:** one list or nested albums? Are smart albums in v1? Can an album hold a missing file (yes, as proposed)?

### 3.2 Tags and keywords

**Why:** ratings exist, but tags are the main way users label content by subject ("beach", "2019 wedding").

**What:**

- Tags are free text, attached to files. Typing a tag that exists autocompletes it.
- Tags can be filtered on as a facet (with "any" and "all" for several tags).
- For images, tags are written into the file as `XMP:Subject` (and `IPTC:Keywords` if the user wants that), through the
  same path as rating write-back (`crates/writeback`, the stay-open ExifTool, the `file_writes` queue). Videos are
  skipped, as ratings are.
- Keywords already in a file are read at import, so the catalog starts with them.

**Conflicts:** the catalog is the source of truth, as it is for ratings (`PLAN.md` §2). If a file's keywords change
outside the app, the next scan reads them, and the catalog's value is kept unless the user chooses to take the file's.
This needs a rule written down before the feature is built.

**Storage (catalog):** `tag` (id, name, unique) and `file_tag` (file id, tag id).

**Decisions:** flat tags, or hierarchical ("Places > Italy")? Write to `XMP:Subject`, `IPTC:Keywords`, or both? Read
existing keywords at import (proposed: yes)?

### 3.3 Text search

**Why:** a search box is how most users find a file. The facets filter; they do not search by typing.

**What:** one search box that matches, across the library:

- filename and folder path;
- camera make and model, lens, and other fields the import already reads;
- tags (§3.2) and album names (§3.1);
- optionally, with a prefix: `rating:4`, `date:2019`, `camera:"Canon"`, so that the facets and the search share one syntax.

Semantic search (SigLIP, "a dog on a beach") is a separate mode, already planned (`PLAN.md` §9 decision 2). It should be
a second button on the same box, not a second box.

**Implementation:** SQLite FTS5 over the searchable text. Substring matches inside paths need the trigram tokenizer.
Check first that the bundled SQLite (`libsqlite3-sys`, `rusqlite` from the fork) is built with FTS5. Not checked yet: the
rusqlite fork is not in `vendor/`, so the features it enables could not be read from this checkout.

**Cost:** an FTS index over 70M paths adds to the catalog's size. `docs/plans/CATALOG_SIZE_PLAN.md` is about shrinking the
catalog, so the search index's size must be measured against its budget before the feature is chosen.

**Decisions:** which fields are searchable in v1? Trigram (substring) or word match? Is the prefix syntax in v1?

### 3.4 Export

**Why:** pictures have to leave the library for other programs, a phone, a print shop or a web page.

**What:** from a selection or an album, copy the files to a chosen folder, with options:

- **Size:** the original, or a fit box (for example 2048 px on the long side), resized with the same Magic Kernel Sharp
  resize the viewer and thumbnails use (`crates/codec/src/resize.rs`).
- **Format and quality:** the original format, or JPEG at a chosen quality.
- **Metadata:** keep all, or strip. **GPS is stripped by default** in the export, because a copy sent to someone should
  not reveal where a picture was taken unless the user keeps it on purpose.
- **Names:** the original name, or a pattern such as `{date}_{name}`. A name that exists in the target folder gets a
  suffix. Nothing in the target folder is overwritten.
- Originals are never changed, and nothing is deleted.

**Interaction with the library:** an export written inside a library folder would be scanned, and its resized copy
would pair with the original as a duplicate (the PDQ tier matches re-sizes). So the export should default to a folder
outside the library, and show a warning if the target is inside one.

**Decisions:** is the default size the original or a fit box? Keep or strip metadata by default (proposed: strip GPS,
keep the rest)? Can an export be a zip file?

### 3.5 Map view

**Why:** pictures taken with GPS can be browsed by place.

**What:** a map pane (or a tab) with a point or a cluster for each geotagged file. Clicking a cluster filters the grid
to it. Clusters are computed in Rust by grid cell, so the map stays fast at 70M points (the Rust side returns counts per
cell at the current zoom, never the points).

**Prerequisite, not built:** GPS is not read. `crates/metadata` mentions GPS only in a comment, and nothing in
`crates/` parses the GPS tags. The import must read latitude, longitude and altitude, which adds columns to `analysis`.
A new column is a schema change: `PLAN.md` §8 M2 says the schema has no migrations yet, and the next one is `TO_2`.

**Decisions:** basemap from an online tile server, or bundled offline? Does the map show exact coordinates in the UI, or only places?

### 3.6 Catalog backup and restore

**Why:** the catalog is the source of truth. Ratings, border marks and the new albums, tags and faces exist only in it
unless write-back is on, and write-back covers images only. The disk holding the catalog is the one thing a failure
would take with everything else. Today the only copies are the `catalog.sqlite.replaced` files made by a rebuild
(`crates/catalog/src/rebuild.rs`). They are not a backup: they exist only after a rebuild.

**What:**

- A backup is a copy of the catalog made **while the app runs**, with SQLite's online backup API (or `VACUUM INTO`), at
  a set interval or on idle, and on demand.
- It is written to D: (the hardware budget in `PLAN.md` §1 says nothing goes on C:).
- Restore: with the app closed, a chosen backup becomes the catalog. The current catalog is kept as
  `catalog.sqlite.replaced`, the same way a rebuild keeps it, using `pg-dbfile`'s replace.

**Do not copy the catalog file while the app runs.** The security review found that copying a WAL catalog without its
`-wal` file gives a stale snapshot (`docs/plans/SECURITY_FLOW_REVIEW.md`, SEC-171 and SEC-188). The backup API avoids
that.

**Pruning:** "nothing is deleted automatically" (`PLAN.md` §1) applies to photos. For backups, the rule has to be set:
keep everything until the user prunes, or a count the user sets (for example, 7 daily and 4 weekly). Either way, the
rule is shown in the settings and never run silently.

**Not backed up:** the thumbnail cache is disposable (`PLAN.md` §6), and the logs are not part of the catalog.

**Decisions:** the backup interval and the number kept. Automatic pruning, or only with the user's say-so? Where the
backups go, beyond D:?

### 3.7 Sidecar files

**Why:** much of a library's metadata is not inside the image. Three kinds are common, and the app treats none of them:

- **XMP sidecars** (`photo.CR3.xmp`, `photo.xmp`): written by Lightroom, darktable, Capture One and other editors. They
  hold ratings, labels, keywords, crops and edit history. RAW files are the common case, because RAW edits live only in
  the sidecar.
- **Google Takeout JSON** (`photo.jpg.json`): the export's own record of when and where a picture was taken, and the
  description. Takeout's times are often more accurate than the file's, because the export strips or changes EXIF.
- **Apple `.AAE` files**: the edit recipe beside an iPhone photo, in iCloud and Photos exports.

**What the code does today:** nothing with sidecars. The embedded XMP that `crates/metadata` reads is inside the image,
not a sidecar. A grep of `crates/` for sidecar and `.xmp` finds only the catalog's own `-wal`, `-shm` and `-journal` files (`crates/dbfile`, `crates/catalog/src/rebuild.rs`) and the XMP inside images. I did not
check how the scanner treats a `.xmp` or `.json` file it finds; the answer is probably "ignored", and that needs a
check before the design.

**What (proposed):**

1. **Read:** a sidecar is a metadata source for its file, read at import. Precedence is decided per field, written
   down, and shown in the file's info panel with its source. The proposal: embedded metadata first, then a sidecar for
   the fields the file lacks, then the catalog's own edits (ratings and tags made in the app always win).
2. **Takeout:** its `photoTakenTime` and `geoData` are read as a sidecar source. The user is told which times came from
   where.
3. **Write (RAW ratings, per `PLAN.md` "Later"):** the rating and label go into the RAW's XMP sidecar, only when
   write-back is on. The writer changes only the fields it owns and keeps every other element of an existing sidecar
   (the editor's edit history and namespaces). A sidecar the app did not create is never replaced.
4. **Moves and deletes:** a sidecar moves with its file, and the scan's rebind (`pair_after_scan`) carries it. A delete
   to the Recycle Bin sends its sidecar too, and the confirmation dialog lists it.
5. **Never catalogued as a file:** a sidecar is not a row of its own, and it is never counted as a duplicate or a missing
   file.

**Decisions:** which sidecars does v1 read (proposed: XMP and Takeout JSON; `.AAE` later)? Does the app write to a RAW's
XMP sidecar (`PLAN.md` puts it in "Later")? Which source wins for dates?

### 3.8 Face grouping (people)

**Why:** a family library is mostly people. Grouping faces into "people" and letting the user name them is the most
requested feature in this kind of app.

**What:**

- Detect faces in each image (a small detector, run in a pass after the import, at reduced resolution).
- Compute one identity embedding per face, and cluster the embeddings into people.
- The user names a person once, and the names apply to every face in that cluster. Faces the clustering gets wrong can
  be moved to another person or set aside.
- A "people" facet filters the grid, and a person page shows that person's pictures.

**Where it runs:** the same pass family as the embeddings in `PLAN.md` §9 decision 6. Face detection needs a decoded
image, so it should share a decode with the other passes (`docs/plans/DECODE_ONCE_PLAN.md`) rather than read the
originals again. The cost (faces per second on this GPU, and the share of a 70M library's decode time) is **not
measured**, and it must be measured before the pass is planned.

**Privacy and licence:**

- Everything runs locally, the face data stays in the catalog, and nothing is sent to Yandex, Claude or any other
  service.
- The face embeddings are biometric data in some places. The catalog's face table needs a documented retention and
  deletion rule (deleting a person deletes their embeddings, and nothing else).
- Check the model's licence before choosing. Several well-known face-recognition models are released only for
  non-commercial research. A personal app may be fine under that, but the licence must be read and recorded in
  `docs/eval/MODELS.md` before anything ships.

**Storage (catalog):** `face` (id, file id, box, detector score, embedding), `person` (id, name, created) and
`face_person` (face id, person id, whether the user confirmed it).

**Dependencies:** the ONNX Runtime (`ort`) path that `PLAN.md` §9 already plans for the embeddings.

**Decisions:** the model and its licence; whether a person's name is written into the file (`XMP:PersonInImage`), which
the proposal says no; how many people a user can name before the review cost is too high; whether this waits for the
semantic search, so both use one embedding runtime.

### 3.9 File info panel

**Why:** the grid shows pictures, but nothing shows what the app knows about one: camera, lens, exposure, path,
hashes and duplicate matches.

**What:** a panel for the selected file, in sections: capture (camera, lens, exposure, and the date with its source),
file (path, size, modified time, file ID), analysis (dimensions, orientation, frames, and duration for video), identity
(BLAKE3, XXH3, PDQ), and duplicates (each match with its tier and distance). Where a sidecar is a source (§3.7), the
value shows which file it came from.

**Source:** EXIF is read by `crates/metadata`; the rest is in the catalog. I searched the QML for EXIF, camera and lens
terms and found no panel.

**Decisions:** a side panel or an overlay; show the raw hashes or only the duplicate summary; which EXIF fields show by
default.

### 3.10 File actions

**Why:** the app can't copy a file's path, show the file in Explorer, or open it in another program.

**What:** from the context menu and the keyboard: copy path, copy name, show in Explorer (selecting the file), and open
with the default program or a chosen one. Copying reuses the clipboard bridge (`crates/desktop/cpp/clipboard.cpp`),
which today copies only the inbox's text.

**Cautions:** opening an online-only cloud file downloads it (`OPEN_ITEMS.md`, S-17.7), so the action must say so first.
Opening in another program runs that program on the original; nothing is written back.

**Checked:** nothing in `crates/` calls `explorer.exe`, `SHOpenFolderAndSelectItems` or `ShellExecute`. The inbox's Reveal
opens the file inside the app, so none of these actions exists yet.

**Decisions:** the v1 set of actions; the default program for "open with"; whether to confirm before a cloud file is
downloaded.

### 3.11 Culling flags

**Why:** ratings are 1–5 and 0 clears them, so there is no fast way to mark a picture "pick" or "reject" while sorting a
large import.

**What:** a flag per file, separate from the rating: none, pick, or reject. Keys set the flag and move to the next file.
A filter hides rejects by default, and a count shows how many are hidden. A reject never deletes or moves the file.

**Storage:** a `file_flags` table, or a column beside `file_ratings`.

**Write-back:** a common convention writes a reject as `XMP:Rating` −1. That changes what the rating means in other
programs, so it is a decision, not a default. The flag stays in the catalog unless the user says otherwise.

**Decisions:** the keys; whether a reject is written to the file as −1 or kept only in the catalog; whether rejects are
hidden by default.

### 3.12 Batch rename

**Why:** cameras name files `IMG_4031.JPG`, and users want the date or the event in the name.

**What:** rename the selection with a pattern made of tokens (`{date}`, `{camera}`, `{seq}`, `{name}`). A preview lists
every old and new name. A collision is refused, not quietly suffixed. Renaming changes the user's originals, so it
needs a confirmation.

**Catalog:** a renamed file keeps its analysis, because identity is the NTFS file ID (`PLAN.md` §4), so nothing is
rehashed. Its sidecars (§3.7) move with it.

**Undo:** each rename is written to a log of old and new names, which lets the batch be reversed from the app.

**Decisions:** the token set; whether the log is in the catalog (proposed) or in a file; whether a batch can be undone
from the app (proposed: yes).

### 3.13 Shoot grouping

**Why:** a burst or a short session gives frames that look alike but are different pictures. The eval notes record
this ("Same-shoot frames are different pictures", `docs/eval/VERIFIER.md`), and nothing in the app keeps such frames out
of the duplicate review.

**What:** group files whose taken times fall within a set gap of each other, shown as a collapsible shoot in the grid.
A shoot is virtual, like an album (§3.1), and it never changes a duplicate group. Taken time follows the rules in
`PLAN.md` §8 M2.

**Bursts:** phones and many cameras write a burst ID into the metadata. Where a file has one, its burst is the group;
the time gap applies only to files without one. Frames with the same burst ID are one burst, and they are kept out of
the duplicate review in the same way.

**Decisions:** the gap (for example 30 minutes); whether shoots are per folder or across folders; whether a shoot can be
turned into an album.

### 3.14 Library statistics

**Why:** before a cleanup, the user needs to know how much duplicates take up and where the space goes.

**What:** a panel with counts by year, camera and extension; size per drive and per folder; and the files in duplicate
groups with their total size. Once keepers exist (`PLAN.md` §5), it shows the space a cleanup would free.

**Cost:** these are aggregates over the whole catalog. At 70M rows they must be cached and refreshed when the catalog
changes. `docs/plans/UROCISSA_COMPARISON.md` proposes caching facets by `meta.seq`; `facets()` has no cache today.

**Decisions:** where the panel lives; whether counts update live or on request; which figures go in v1 (proposed: counts
and sizes, before keepers exist).

### 3.15 Import ignore rules

**Why:** the plans have folder removal but no rule for "skip files like this". Cloud temp files, `Thumbs.db` and generated
previews end up in the library.

**What:** glob patterns for file and folder names, checked by the scanner (`crates/scan`), so an ignored file is never
listed. A new rule that matches a file already in the catalog hides it (§3.16) and does not delete it. Removing a rule
shows the file again on the next scan.

**Decisions:** where the rules are stored (proposed: the catalog, so a backup carries them); the default patterns; whether
a rule covers subfolders by default.

### 3.16 Hidden items

**Why:** some pictures should be out of the grid without being removed.

**What:** a hidden flag per file. Hidden files are left out of the grid, the facets, the counts and the duplicate groups,
unless "show hidden" is on. Hiding never moves or changes a file.

**Limit:** this is hiding, not protection. The catalog is plain SQLite and the originals are not encrypted, so anyone
with access to the folder can see the files and the flag. Real protection needs encryption, a separate decision.

**Backups:** backups (§3.6) carry the flag, in plain form.

**Decisions:** whether hidden files count in the statistics (§3.14); whether encryption is wanted at all.

### 3.17 Metadata copy and paste

**Why:** after tagging one picture from a trip, the user wants the same tags and rating on the others.

**What:** copy a chosen set of fields from one file (rating, flag, tags, albums), then paste them onto the selection. Each
paste is one undo step (§5). Pixel edits (rotation, crop, border marks) are not copied, because each file's pixels
differ.

**Decisions:** the set of fields that can be copied; whether pasted tags replace or merge with the existing ones.

### 3.18 Command palette

**Why:** the app has many actions and shortcuts, and a user can't find them all.

**What:** a palette (for example Ctrl+K) that lists every action with its shortcut, filters as the user types, and runs
the chosen one. It needs one table of actions that the shortcuts, the menus and the palette all read. The keys are
already in `crates/desktop/src/keymap.rs` and `GlobalShortcuts.qml`, which is where the table would start.

**Decisions:** keyboard only, or menus too; whether settings toggles appear in the palette.

### 3.19 Multiple libraries

**Why:** some users keep work and personal photos apart, with separate duplicate groups and backups.

**What:** each library is its own folder with its own catalog, and the app switches between them. Jobs, lanes, the
thumbnail cache and the backups are per library. Duplicate detection never crosses libraries.

**Cost:** a large change, because every job, the thumbnail cache, the settings and the backups become per library. The
catalog's location is already configurable (`PG_HOME` and `PG_CATALOG_DIR`), which is a starting point, not a design.

**Decisions:** whether albums (§3.1) and shoots (§3.13) cover the need instead; whether a library can be opened
read-only.

### 3.20 Offline place names

**Why:** coordinates mean little to a user; "Lisbon, Portugal" does.

**What:** each geotagged file gets the nearest city and country from a gazetteer bundled with the app, stored in the
catalog. The place name appears in the info panel (§3.9), in search (§3.3) and on the map (§3.5). The lookup is offline,
so no request leaves the machine.

**Prerequisite:** GPS must be read first (§3.5).

**Licence:** a gazetteer such as GeoNames is published under an open licence that requires attribution. Check the exact
licence and the attribution text before bundling it.

**Decisions:** the granularity (city, region or country); which dataset; the attribution shown in the app.

### 3.21 Integrity check (silent corruption)

**Why:** the catalog stores each file's BLAKE3 hash, but change detection uses only size and modified time
(`PLAN.md` §4). A file that changes on disk with those two unchanged goes unnoticed. For an archive, that is the
failure that matters most.

**What:** a verify pass that re-hashes originals and compares each with its stored hash. A file whose hash differs while
its size and time did not is reported as a possible corruption. The app never rewrites or deletes it. The pass runs on
demand or on a schedule, is resumable, and reads in the disk's order (§4 of `PLAN.md`).

**Cost:** a full verify reads the whole library. `PLAN.md` §4 estimates 1–3 days for one full read of the 21.4 TB
library on this HDD, so the pass must be throttled and resumable, and it must show its progress.

**Storage:** a last-verified time per file.

**Decisions:** the schedule; a full verify or a rolling one (for example, the oldest 1% a week); whether a changed file
only raises a notice (proposed: yes).

### 3.22 Live Photos and motion photos

**Why:** an iPhone Live Photo is a still and a short video that share a content ID. Android motion photos have a similar
pair. Today each half is a separate item, and the video is not shown as part of its still.

**What:** pair the still and the video, and show one grid item. Pressing and holding, or hovering, plays the video. The
pair is one unit for rating, tagging and deleting. Pairs are matched by content ID. When the ID is missing, a pair is
suggested by name and time, and the user confirms it.

**Checked:** nothing in `crates/` reads a content ID or a motion-photo marker, so the import must add both.

**Decisions:** whether a pair is always one unit, or the still and the video can be rated separately; whether the
name-and-time suggestion is in v1.

### 3.23 Folder compare

**Why:** before consolidating or deleting a drive, the user needs to know what the other copy has that this one doesn't.

**What:** choose two folders or drives and list the files that are only in A, only in B, identical by hash, and present
in both with different contents. The lists come from the hashes already in the catalog. Missing hashes are computed on
demand. The comparison is read-only, and its result can be exported as CSV (§3.4).

**Decisions:** match by content only, or by name and content; whether files not in the catalog are hashed on demand
(proposed: yes, with progress shown).

### 3.24 Move and consolidate

**Why:** the app can't move files. The rebind handles moves made outside it (`OPEN_ITEMS.md`), but nothing in the app
moves a file or a folder to another drive.

**What:** move the selection to a target folder or drive. Each file is copied, the copy's BLAKE3 hash is checked against
the original, and the catalog is updated to the new path. The source is removed only after the user confirms. Removal
goes to the Recycle Bin, as deletes do (`PLAN.md` §5). If the move stops partway, a journal lets it resume. A copy that
was made but not yet confirmed never removes its source. Collisions are refused, and sidecars (§3.7) move with their
file.

**Decisions:** whether removal is confirmed once per batch or once at the end; whether a verify pass must finish before
any source is removed (proposed: yes).

### 3.25 Import from a card or folder

**Why:** new photos arrive on memory cards and in phone sync folders. Users want them copied in, sorted, and checked
against what the library already holds.

**What:** choose a source folder (a card or a phone folder that mounts as a drive, or any folder). Each file is copied
into the library, hashed on arrival, and skipped if its hash is already in the library. The destination is a pattern
such as `{yyyy}\{mm}`. The source is never changed by the import.

**Not in v1:** devices that do not mount as drives (MTP on Windows). That needs its own design.

**Decisions:** the destination pattern; whether the source is ever removed after an import (proposed: never automatic);
whether MTP is wanted at all.

### 3.26 Smart collections

**Why:** a user often wants a view that is not a folder or an album: all screenshots, all files without camera data, all
very large files, all low-resolution files, or all unrated videos.

**What:** saved views with rules. The rules come from the facets and fields the catalog already has (names, dimensions,
file size, camera, ratings, tags, duration). Screenshots are matched by name pattern and by dimensions that match common
screen sizes. Thresholds for size and resolution are settings.

**Overlap:** saved views already exist (`PLAN.md` §8 M2), and albums are planned (§3.1). A smart collection is a saved
view with a name, so the three need one design.

**Decisions:** the v1 rule set; whether the thresholds are settings or fixed; whether smart collections are saved views
renamed.

### 3.27 Video frame capture

**Why:** a user sees a good moment in a video and wants it as a still picture.

**What:** while a video plays, save the current frame as an image. The frame is decoded through FFmpeg, which the app
already loads at run time (`pg-video`). The image is written to a chosen folder. It becomes part of the library only if
the user adds that folder, so it does not appear as a duplicate by default.

**Check first:** the frame must be the one shown, not the nearest keyframe. That needs checking against FFmpeg's seek
behaviour on the library's codecs.

**Decisions:** the output format; the output folder (proposed: outside the library); whether the saved frame is added to
the library.

### 3.28 Scheduled and power-aware background work

**Why:** the background passes (hashing, thumbnails, borders) run whenever the app is open. Users on laptops, or with a
busy computer, want them to run at set times or only on mains power.

**What:** a schedule of hours in which the passes run, and an option to pause on battery power with a notice. Passes
resume on their own when the condition is met. This is separate from the planned throttling while the UI is in use
(`PLAN.md` §8 M4). The power state comes from a Windows power-status call.

**Decisions:** the default (proposed: no schedule and no battery rule, so behaviour is unchanged); the battery rule's
threshold, if any.

### 3.29 Accessibility

**Why:** a desktop app should work for users with screen readers, keyboard-only use, low vision and large text. Little
of that is in place: I found accessible names on a few controls (`InboxPanel.qml`), and accessibility is not in any plan.
`docs/plans/LANGUAGES.md` covers translation, not this.

**What:**

- an accessible name and role for every control, and the grid's current selection announced;
- every action reachable from the keyboard, with a visible focus ring;
- text that follows the Windows text size;
- a high-contrast theme that follows the system setting;
- announcements for background progress and for duplicate counts.

**Decisions:** the target (proposed: WCAG AA contrast for the themes); the screen reader used for testing (Narrator is
the Windows one).

### 3.30 Per-file history

**Why:** a user who wants to know what the app did to a file, and when, currently can't. The undo stack (§5) also needs
a record of what changed.

**What:** an append-only log per file: rating, flag, tag, album, rename, move, rotation, border cut, and the result of
each write-back. It is shown in the info panel (§3.9) and feeds the undo stack. The history is read one file at a time,
never loaded whole, so it does not add to memory use as the library grows (`project_memory_bounded_in_n_no_caps`).

**Storage:** a `file_history` table: file id, time, kind, and the value before and after.

**Decisions:** keep every entry, or the last N per file; whether history is included in exports.

### 3.31 Edits as stacked files, not rewritten originals

**Why:** a border cut and a lossless rotation rewrite the original (`OPEN_ITEMS.md`; `crates/writeback/src/inplace.rs`),
and no copy of the old bytes is kept. That conflicts with the rule that originals are not changed without the user's
choice.

**What:** a pixel edit (border cut, lossless rotation, crop) writes a **new file** beside the original, in the same
folder, and stacks it with the original, using the stacking that `MERGE_PLAN.md` §8 already plans. The edited file is
the root that the grid shows, and the original is a hidden member with its bytes unchanged. The stack's kind is `edit`,
as the merge and upscale stacks have their own kinds (`UPSCALE_PLAN.md`). Undoing an edit removes the edited file and
its stack, after confirmation, and the removed file goes to the Recycle Bin.

**Cost:** each edit is a full-size copy on disk. The size of that cost needs a measurement on the library.

**Interactions:**

- The new file is scanned and paired. The PDQ tier would pair it with its original as a duplicate. Members of one stack
  must be left out of duplicate pairing, and a stack must never be suggested as duplicates.
- Metadata write-back (ratings, tags, GPS) still changes an original's metadata. That is separate, and it stays behind
  its own setting.
- Edits made before this change are rewritten in place and cannot be recovered. The change does not undo them.

**Decisions:** the root of an edit stack (proposed: the edit); whether stacked pairs are excluded from duplicates
(proposed: yes); whether edits go beside the original or in an edits folder; whether write-back still rewrites originals'
metadata (proposed: yes, when enabled).

### 3.32 Edit recipes (later)

**Why:** a stacked copy costs disk space and a rescan for every edit. A crop or a rotation is a few numbers.

**What:** store a crop box, a rotation and a border cut as a recipe in the catalog. The viewer, the thumbnails and the
export apply it, and the original is never touched. "Reset edit" removes the recipe. Export writes the edited pixels.

**Costs:** the viewer, the thumbnail cache and duplicate pairing must all know about recipes. A thumbnail made with a
recipe must be remade when the recipe changes.

**Decisions:** whether recipes are built now or after stacking (proposed: after, since stacking is planned already); which
edits get recipes (proposed: crop and rotation first).

### 3.33 Similar photos (local, without a model)

**Why:** the only "similar" search today is the online one (Yandex). Every file already has PDQ hashes and the pairing pass
has run on them, so local similarity needs no new model.

**What:** "Show similar" on a file lists the files whose PDQ hash is within the pairing radius (`PLAN.md` §5; radius 31),
ordered by distance, with the distance shown. Rotated and mirrored matches are included, because the PDQ dihedral
variants are already stored.

**Dependencies:** the tier-1 pairs (`crates/dedup/src/join.rs`). Nothing new is needed.

**Decisions:** whether the distance is shown or only the order; whether the search reaches beyond the tier-1 radius
(proposed: no, so that it stays exact).

### 3.34 Geotagging from GPX tracks and by pin

**Why:** many photos have no GPS. A phone or watch track, or a pin placed by hand, can supply it.

**What:**

- Import a GPX track. For each photo without GPS, take the track position at its taken time, within a tolerance, and
  with a clock offset that the user can set. The proposed coordinates are listed, and the user accepts them.
- Pin mode on the map (§3.5): place a pin for the selected files.
- Accepted coordinates are stored in the catalog with their source (GPX, pin, or camera), and written to the files
  through write-back when it is on.

**Dependencies:** GPS reading (§3.5), for the map and for files that already have coordinates.

**Decisions:** the time tolerance (for example 10 minutes); whether coordinates are written into files, or kept in the
catalog until the user says otherwise (proposed: written only per batch, on confirmation); KML as well as GPX.

### 3.35 Date correction

**Why:** a camera's clock may be wrong, or set to the wrong time zone. Date sorting, the date filters and shoot grouping
(§3.13) all depend on the taken time.

**What:** shift the taken time of a selection by an offset, or set a time zone. A preview shows each file's old and new
time. The correction is stored in the catalog with its source (a user correction), and the sort and filters use it. The
file's own dates are changed only when write-back is on.

**Interactions:** the taken-time rules of `PLAN.md` §8 M2 (the wall clock and the instant are both kept for videos).
The correction must follow those rules, not replace them.

**Decisions:** whether a correction is written to files by default (proposed: no); whether a correction can be reverted
from the history (§3.30; proposed: yes).

### 3.36 Captions

**Why:** a short caption ("Grandma's 80th") is more useful than a file name.

**What:** one free-text caption per file, stored in the catalog, shown in the info panel (§3.9), searched by §3.3, and
written to `XMP:Description` (and optionally to the IPTC caption field) through write-back.

**Decisions:** whether captions allow several lines; which IPTC field to use; whether writing to files is the default.

### 3.37 Folder names as tags

**Why:** a folder called "Italy 2019" already says what its photos are, and users would like that as a tag.

**What:** rules that map a folder name or path pattern to a tag. The rules apply at import, and again when a rule changes.
Each tag records the rule that gave it, so removing a rule removes only the tags it gave, and never a tag the user added
by hand.

**Decisions:** whether a new rule applies to existing files at once (proposed: yes, with a preview); which folder levels
a pattern can match.

### 3.38 Import from Lightroom and digiKam catalogs

**Why:** many users have years of ratings, keywords and collections in those programs. `DATABASE.md` lists both catalogs
as SQLite files, but only in its research table. No import is planned.

**What:** a read-only import. Each file is matched by path, and by hash where the path has changed. Ratings, keywords
(as tags, §3.2), collections (as albums, §3.1) and captions are copied in. The other program's catalog is never written.
The import ends with a report: matched, unmatched, and why.

**Cautions:** these catalogs' schemas are not documented and change between versions, so the import must check the
version and refuse one it does not know. Lightroom holds its catalog open while it runs, so the import works on a copy.

**Decisions:** which program comes first (proposed: Lightroom Classic, since its ratings and keywords are the most
common); whether collections are imported; whether unmatched files are listed in full.

### 3.39 RAW and JPEG companions

**Why:** a camera that saves RAW and JPEG together makes two files of one shot. The duplicate pairing would flag them, and
they are not duplicates.

**What:** pair a RAW with the JPEG of the same shot (same base name, and the same taken time), and group them as one
stack of kind `companion`, using the stacking in `MERGE_PLAN.md` §8. One member is the root that the grid shows, and the
other is hidden there and visible in the info panel (§3.9). Companions are left out of duplicate pairing, by the same
rule as edit stacks (§3.31). Deleting one member asks whether to delete both, and sends the files to the Recycle Bin.

**Dependencies:** stacking, and the duplicate-exclusion rule of §3.31.

**Decisions:** which member is the root (RAW or JPEG); whether ratings and tags apply to both members or only the root;
whether pairs are matched by name alone or by name and taken time (proposed: both).

### 3.40 Recently removed

**Why:** files the app sends to the Recycle Bin disappear from the grid, and the plans leave restoring them to Explorer.

**What:** a list of every file the app removed, with its original path, the time, its size, and the reason (a duplicate
removal, a move, a removed folder). Each entry has a button that opens the Recycle Bin in Explorer. The entries come from
the per-file history (§3.30). The list records what happened, and it never restores a file on its own. Taking an entry
off the list does not empty the Recycle Bin.

**Decisions:** how long an entry stays on the list; whether the list is per library (§3.19) or shared.

### 3.41 Free-space guard

**Why:** jobs fail when a drive fills up. The inbox reports disk-full errors after they happen (`crates/app/src/inbox/journal.rs`).
I found no warning before a job starts. Thumbnails, edit stacks (§3.31), exports, backups and moves all use space.

**What:** before a job starts, estimate its space need (the thumbnail cache's cap, the size of an edit copy, the export's
total, the backup's size), and compare it with the free space on that drive plus a margin. If there is not enough, the job
pauses with a notice that names the drive and the shortfall, and it resumes once the space is freed. The app also warns at
startup when a drive that holds a library, the catalog or the thumbnail cache is nearly full.

**Decisions:** the margin (proposed: 5% of the drive or 5 GB, whichever is smaller); whether a paused job waits or asks
the user to choose.

### 3.42 Contact sheets

**Why:** a one-page overview of a folder or album is useful for sharing, and for a quick look at a shoot. It is an export
format, not a print product (§7).

**What:** export a grid of the selected thumbnails, with optional captions (file name, date, rating). The layout comes from
the justified layout in `crates/client/src/layout.rs`, or from a fixed grid. Output is PNG, JPEG or PDF. The page size is
either a preset or a pixel size. Thumbnails for the sheet are made at the export's size, so the thumbnail cache does not
limit the sheet's size.

**Decisions:** the output formats in v1; the page-size presets; whether captions include file names by default.

### 3.43 Copyright and watermark on export

**Why:** people who share photos want credit on the copies, and sometimes a visible mark.

**What:** for exported copies only, a creator name and a copyright notice, written to the copy's `XMP:Creator` and
`XMP:Rights`, and an optional watermark (text or an image), placed at a chosen corner, with its size relative to the image
and its opacity set. The library and the originals are never changed. Writing the same fields into the originals is a
separate, explicit choice, through write-back.

**Note:** a watermark is part of the pixels, so stripping metadata from a copy does not remove it.

**Decisions:** the default watermark position; whether the originals' metadata is ever written (proposed: no, not in v1).

### 3.44 Compare several images

**Why:** choosing the best of a set of similar shots. The duplicate compare (§2) handles pairs; this handles a set.

**What:** a view of 2, 4 or 9 selected images in a grid, with zoom and pan kept in step. Keys rate or pick each image
without leaving the view, and the image in focus is highlighted. Each image is decoded at the size it is shown, using the
viewer's decoding.

**Decisions:** the maximum count (proposed: 9); whether the view can be sorted by rating.

### 3.45 Catalog health and kept files

**Why:** the app keeps the `catalog.sqlite.replaced` files of a rebuild and never deletes them (`PLAN.md` §8 M2). They can
take disk space without the user knowing. No screen shows them, and nothing checks the catalog from inside the app.

**What:** a health panel that shows:

- an integrity check of the catalog, run on request, using SQLite's own check;
- the size and date of each kept `.replaced` file;
- the age of the newest backup (§3.6) and whether it opens.

Old kept files can be removed, one confirmation at a time. Each goes to the Recycle Bin.

**Decisions:** how old a kept file must be before it is offered for removal; whether the integrity check runs at startup.

### 3.46 Camera and lens name cleanup

**Why:** one camera often appears under several strings, which differ in case or spacing or in the vendor's name. That
splits the facets and the statistics (§3.14).

**What:** a mapping from raw make, model and lens strings to a display name, which the user edits. The raw value is kept in
the catalog and is never changed in the file. The mapping applies to the facets, the search (§3.3) and the statistics.
Suggestions come from grouping strings that differ only in case, spacing or punctuation.

**Decisions:** whether suggestions appear automatically; whether a mapping is shared between libraries (§3.19).

### 3.47 "On this day"

**Why:** a simple way to find old photos again, built from the taken dates the app already has.

**What:** a view that lists, for today's month and day, the files from each earlier year, grouped by year. The user chooses
the years to show. The taken-time rules of `PLAN.md` §8 M2 apply, and hidden files (§3.16) stay out unless "show hidden"
is on. The view works from the catalog, so it needs no new data.

**Decisions:** whether the view opens at startup (proposed: no); whether to include the days just before and after
(proposed: the same day only).

### 3.48 Casting to a TV

**Why:** a slideshow is better on a large screen. The web client (`docs/webclient/`) covers viewing from a browser on the
LAN, not sending pictures to a TV.

**What:** send a slideshow of chosen files to a renderer on the LAN, using DLNA/UPnP, or a Chromecast-style device. The
app serves the files over the LAN only while a cast is running. The listener is the web client's LAN listener, if it is
built as `docs/webclient/WEB_CLIENT_RECONCILED.md` §5 describes, or a separate one.

**Cautions:** serving originals to the network exposes them to every device on it. A cast needs pairing with the device,
an always-visible stop control, and it must never include hidden files (§3.16).

**Decisions:** the first protocol (DLNA, or Chromecast); the listener (the web client's, or a separate one); how a device
is paired.

### 3.49 App lock

**Why:** on a shared computer, the library and any hidden files (§3.16) should not open for whoever sits down.

**What:** an optional lock at startup and after a period of idle time, unlocked with Windows Hello or the Windows PIN. Hidden
files are shown only after an unlock.

**Limits:** the catalog and the originals stay unencrypted on disk, so the lock protects the screen, not the files. Anyone
with access to the folder can read them. Encryption is a separate decision (§3.16).

**Decisions:** the idle time before the lock; whether the lock covers the whole app or only the viewer and hidden files.

### 3.50 Family or multi-user accounts

**Why:** a household shares one library, and each person wants their own ratings, albums and hidden files.

**What:** per-user data in the catalog: ratings, flags, tags, albums, history and hidden files, each keyed by a user. The
files and their shared metadata are the same for everyone. Write-back to a file conflicts with this design: one user's
rating cannot be written into a file that another user rates differently, so write-back would apply only to one owner's
view, or be off for shared files.

**Status:** large, and it changes the single-catalog design. Considered, and not recommended now (see §7).

**Decisions:** whether to plan it at all; whether each user's data goes in the same catalog or in separate catalogs (§3.19).

### 3.51 First-run setup

**Why:** a new user meets the app with no library and no idea what it will do to their files.

**What:** a short sequence on the first launch, skippable with the defaults:

1. Choose the folders to add. The app scans them, and it writes nothing to any file.
2. Choose the defaults: duplicate detection and border detection on, write-back off, and the thumbnail cache cap of `PLAN.md` §6.
3. A plain statement of what the app changes. The catalog and the cache go to a folder the user picks, not to the system drive. Nothing in an original changes unless the user turns on a feature that writes to files.

The sequence can be reopened from the settings.

**Decisions:** whether write-back is off by default (proposed: yes); whether duplicate detection is on by default (proposed: yes, since it only reads files); where the catalog and cache go by default (proposed: a folder the user picks at first run).

### 3.52 In-app help

**Why:** the plan has many features (§3.1–3.50), and the non-destructive rules are not obvious: what the app deletes (only to the Recycle Bin, and only after confirmation), what it writes to files (only through write-back, or a feature the user turns on), and what stays in the catalog.

**What:** a help panel with short pages, one for each area: the library, duplicates, edits, writing to files, and backups. Each page says what its features change on disk, and links to the actions. The keyboard shortcuts are listed there, and in the command palette (§3.18). The text goes through the wording files in `crates/wording`, so it can be translated.

**Decisions:** whether help works offline only (proposed: yes, no web pages); where the help text lives (proposed: a `docs/help` folder in the repo, read by the app).

### 3.53 Support bundle

**Why:** a bug report needs the logs and the versions. A user should not have to find those files, or send photos, to report a problem.

**What:** one button, in the log panel or the settings, that writes a zip file containing:

- the app version and build, and the Windows version;
- the settings;
- the catalog's counts and schema version;
- the recent log files (`LOGGING_PLAN.md`);
- the recent failure ledgers (`IMPORT_FAILURES_PLAN.md`).

No photos are included. File names and folder paths are left out unless the user ticks "include paths". The zip goes where the user chooses, and the app sends it nowhere. The user sends it, if they choose to.

**Note:** logs can contain paths, so they are scrubbed by default. The privacy rules in `LOGGING_PLAN.md` come first.

**Decisions:** whether paths are included by default (proposed: no); whether the catalog's counts are included (proposed: yes).

### 3.54 Colour search

**Why:** "the blue one" is a common way to look for a picture, and the plans have no colour search.

**What:** store a small palette per file (proposed: five dominant colours, in a perceptual colour space). It is computed in
the thumbnail pass from the decoded thumbnail, so no extra read of the original is needed. Search by picking a colour, or
by choosing another picture's palette. Results are ranked by distance.

**Storage:** a few bytes per file in the catalog, which must be checked against the 70M budget (`PLAN.md` §6).

**Decisions:** the palette size (proposed: five); the colour space; whether existing libraries are filled in by a background
pass (proposed: yes).

### 3.55 Exposure brackets and HDR merge

**Why:** bracketed shots are common in landscapes and interiors, and merging them by hand is slow.

**What:** inside a shoot (§3.13), find brackets: files of one scene, taken within seconds of each other, whose exposure values
differ by a set step. The app offers to merge them into one HDR still. The result is a new file, stacked with its sources
(§3.31, kind `hdr`), and the sources are not changed. Moving subjects (ghosts) are not handled in v1.

**Dependencies:** shoot grouping (§3.13) and stacking (§3.31). The merge itself is new code. The plans have HDR only for
video posters (`PLAN.md`, "Later").

**Decisions:** the merge method (exposure fusion needs no exposure values; a true HDR merge needs them, proposed: fusion
first); the output format (proposed: 8-bit JPEG in v1); whether detection runs automatically or from a button (proposed:
a button).

### 3.56 Time-lapse from a sequence

**Why:** a shoot of stills makes a short video, and the user has the stills already.

**What:** choose a shoot or a selection, order it by taken time, and set a frame rate. Render it with FFmpeg through
`pg-video` into an MP4. The result is stacked with its shoot (kind `timelapse`), and the frames are read at the output size.

**Decisions:** where the video is written (proposed: beside the first file, stacked); the rule for mixed frame sizes
(proposed: fit each frame into the first frame's size, with bars); the default frame rate (proposed: 24).

### 3.57 Archive places

**Why:** users move old originals to an external disk or a NAS, and still want to browse them.

**What:** a "move to archive" action, built on the move in §3.24, that records a named archive place with its last known
volume. The catalog keeps the rows, the thumbnails and the metadata, and the item shows as "on archive X". Opening it asks
for the archive to be connected. This extends the waiting roots in `MOUNT_POINTS_PLAN.md` with a name and a user action;
it does not change what happens when a drive is disconnected. The hashes stay in the catalog, so a file that returns is
recognised.

**Decisions:** whether a move to an archive needs the verification of §3.24 (proposed: yes); how the archive's name is shown;
whether thumbnails of archived files stay on the local drive (proposed: yes).

### 3.58 Text search inside images (OCR)

**Why:** screenshots, receipts and scanned pages hold text that people want to find. `DATABASE.md` mentions OCR only as a
possible later addition, with no design.

**What:** an OCR pass over the selected images (screenshots first), storing the recognised text in the search index of
§3.3. The OCR runs only on the machine. Results show a snippet of the matching text. OCR is off by default, and it runs per
folder or by rule.

**Decisions:** the OCR engine (the Windows OCR API, if a desktop app can use it, or a bundled engine); the languages covered;
whether it is off by default (proposed: yes); which images are processed (proposed: screenshots and scans first); and
whether the search index is FTS5 (§3.3) or tantivy, which `DATABASE.md` names.

### 3.59 Panorama stitching

**Why:** a sweep of shots makes a wide picture. `MERGE_PLAN.md` puts panorama blending out of scope.

**What:** find a sweep within a shoot: sequential shots with overlap, from taken order and visual matching. Stitch them with a
stitching library, and stack the result with its sources (kind `panorama`). The work is feature matching, blending and
exposure matching, which is more than the merge feature needs.

**Decisions:** whether to build it at all; the stitching library and its licence; whether detection runs automatically.

### 3.60 Import batches

**Why:** after a card or folder import (§3.25), the user wants to see what came in, and to undo that import as a whole.

**What:** each import is recorded as a batch: its source, the time, and the file count. The app lists the batches, shows
the last import, and can remove a whole batch from the library. Removal changes the catalog only, and never a file on
disk. The files stay on disk, and a scan that finds them again can add them back, as the user chooses.

**Note:** `DATABASE.md` mentions "import batches", but there it means write batching for speed. This is a different feature.

**Decisions:** whether removing a batch also removes the files' stacks and albums membership (proposed: yes, with the
counts shown first); whether the batch list is kept after an import is removed (proposed: no).

### 3.61 One-way sync to a folder

**Why:** a phone's sync folder, or a folder for another device, should hold a chosen set of pictures: an album, or a rule
such as "rating 5".

**What:** keep a folder mirrored with an album or a rule. Files are copied outward only. A picture that leaves the set is
removed from the target folder only after the user confirms, and the target is never a library root. The source is never
changed. `MOUNT_POINTS_PLAN.md` mentions sync folders, but as library roots that come in, not as outward sync.

**Cautions:** a target inside the library would be scanned again, which duplicates the pictures (the same issue as §3.4).
The sync must refuse such a target.

**Decisions:** whether removals from the target need a confirmation each time or once per run (proposed: once per run);
whether the target can be a network path (proposed: not in v1).

### 3.62 Export presets

**Why:** the same export settings are used again and again: for social, for the web, for print.

**What:** named export settings, saved and run with one click. A preset holds the size, the format and quality, the metadata
choice (§3.4), the watermark and copyright (§3.43), and the file-name pattern. The presets are part of the export
(§3.4), not a separate feature.

**Decisions:** whether presets ship with defaults (proposed: three, for web, social and print); whether presets are stored
per library (§3.19) or for the whole app (proposed: the whole app).

### 3.63 Before-and-after toggle in the viewer

**Why:** the user wants to see what an edit changed, without leaving the viewer.

**What:** in the viewer, flip between an edited picture and its original, using the stack of §3.31. For a recipe edit
(§3.32), the toggle shows the picture without the recipe. The toggle is a key press and a button, and the view does not
change size when it flips.

**Decisions:** whether the toggle holds the original while a key is down, or switches on each press (proposed: each press).

### 3.64 Wallpaper

**Why:** a chosen picture as the desktop background is a common request.

**What:** set the chosen picture as the Windows wallpaper, through the Windows API. The app scales it to the monitor's size
from the original, using the viewer's resize. It can set the wallpaper once, or pick a new one from an album each day.
A screensaver that cycles through a rated album is a later item: it needs packaging that the wallpaper does not.

**Decisions:** whether the daily change is in v1 (proposed: no, only one picture at a time); which monitor a wallpaper uses
on a multi-monitor setup (proposed: all monitors, each at its own size).

### 3.65 Review queue

**Why:** several features leave work for the user: new unrated imports, duplicate groups waiting for a choice, faces to name,
and OCR results to check. Those are spread across the app, and nothing collects them.

**What:** one list of everything that needs a decision, with a count, where each item links to its screen. The inbox
(`NOTIFICATIONS_PLAN.md`) holds notices, not decisions, so the queue is separate. An item leaves the queue when its
decision is made, not when it is seen.

**Decisions:** which kinds of work the queue shows in v1 (proposed: unrated imports and duplicate groups); whether the
queue's count shows in the status bar (proposed: yes).

### 3.66 Redaction before sharing

**Why:** sharing a picture can reveal faces, licence plates or the contents of a screen.

**What:** in an export (§3.4), find faces (from the face pass, §3.8), licence plates and screens, and offer to blur or
pixelate each one in the copy. The user reviews every detection, and can add a box by hand. Detections the user has not
reviewed are not applied. The original is never changed, and the redacted copy is written as an export, not stacked into
the library, so it is not paired as a duplicate.

**Cautions:** a blur does not always hide identity. The dialog must say so, and the default must be pixelation at a coarse
block size. Plates and screens need their own detectors, each with its own licence check.

**Decisions:** which kinds of region are in v1 (proposed: faces and manual boxes); blur or pixelate (proposed: pixelate);
whether detection runs at export or from a button (proposed: a button).

### 3.67 Scanned-document cleanup

**Why:** scanned pages are often skewed, badly cropped, or grey. The app treats them as photographs.

**What:** for a selected scan, find the page's edges and its skew, deskew and crop the page, and optionally lift the
background to white. The result is a new file, stacked with the scan (§3.31, kind `scan-clean`), and the scan is not
changed. It works on a batch. The border detector (`crates/analysis/src/borders.rs`) finds bars, not page edges, so the
page edges need their own method.

**Decisions:** the output format (proposed: the same format as the scan, or PNG); whether background lifting is in v1
(proposed: no); whether detection runs automatically for new scans (proposed: no).

### 3.68 Alt text on export

**Why:** a web page or an HTML gallery needs a text description for screen readers.

**What:** an optional description for each exported picture. In an HTML export it becomes the image's `alt` attribute, and
in the exported copy it becomes the description field (§3.36). The text comes from the caption when there is one. When
there is none, the export leaves it empty and says so. The original is never changed.

**Dependency:** an HTML export format, which §3.4 does not list yet. It is added there, or decided here.

**Decisions:** whether an empty alt text blocks the export (proposed: no, with a warning); whether the HTML format is in v1
(proposed: yes, if the export is built with it; otherwise later).

## 4. Suggested order (for these features only)

1. **Catalog backup (§3.6).** It protects everything built after it, and it is cheap to build.
2. **Albums (§3.1) and tags (§3.2).** Small catalog tables, and they fit the existing facets.
3. **Text search (§3.3).** It needs the FTS build check and a size measurement first.
4. **Export (§3.4).** It uses the existing resize and metadata writers.
5. **Sidecar reading (§3.7, items 1 and 2).** The rules for precedence come before the code.
6. **Map view (§3.5).** Needs GPS reading, then the offline basemap decision.
7. **Face grouping (§3.8).** After a measurement and a licence check, and ideally sharing a runtime with semantic search.

Sidecar writing (§3.7, item 3) follows the rating write-back that is already built, and belongs after the reading rules.

The smaller features (§3.9–3.20) follow their prerequisites. File info (§3.9) and file actions (§3.10) come first,
because they are the cheapest and the actions reuse the clipboard bridge. Culling (§3.11), batch rename (§3.12) and
metadata paste (§3.17) wait for the undo stack (§5). Place names (§3.20) wait for GPS (§3.5). Multiple libraries (§3.19)
comes last, because it touches every job.

The features in §3.21–3.30 follow their own prerequisites. The integrity check (§3.21) comes before move and
consolidate (§3.24), so that files are known good before any is moved. Per-file history (§3.30) is built before the
undo stack (§5), so both use one log. Accessibility (§3.29) starts early and runs alongside the rest, because it is
cheaper to build in than to add later.

The features in §3.31–3.38 come after their prerequisites. Edits as stacks (§3.31) need the stacking in `MERGE_PLAN.md`
§8 first, and edit recipes (§3.32) come after that, since stacking is the simpler route. Geotagging (§3.34) needs GPS
reading (§3.5). Similar photos (§3.33) needs nothing new, so it can come early.

The features in §3.39–3.46 come after their prerequisites. RAW and JPEG companions (§3.39) follow edit stacks (§3.31),
since they share the stacking and the duplicate rule. The free-space guard (§3.41) and catalog health (§3.45) should
come early, because every later feature uses disk space and writes to the catalog. Recently removed (§3.40) follows the
per-file history (§3.30). Contact sheets and export watermarks (§3.42, §3.43) follow the export (§3.4). Camera name cleanup
(§3.46) needs nothing new and can come at any point. "On this day" (§3.47) needs only the taken dates, and can come early.
Casting (§3.48) waits for the web client's LAN listener. App lock (§3.49) and multi-user accounts (§3.50) are later: the
first depends on the decision about encryption (§3.16), and the second changes the catalog's design.

First-run setup (§3.51) and in-app help (§3.52) belong with the first build that a new user sees, since they are the first
things such a user meets. The support bundle (§3.53) follows the logging plan (`LOGGING_PLAN.md`), and its privacy rules
come first.

The features in §3.54–3.59 come after their prerequisites. Colour search (§3.54) needs nothing beyond the thumbnail pass.
Brackets (§3.55) and time-lapse (§3.56) need shoot grouping (§3.13) and stacking (§3.31) first. Archive places (§3.57) need
the move in §3.24. OCR (§3.58) needs the search index (§3.3) and a check of the OCR options. Panorama stitching (§3.59)
comes last, because it is the largest.

The features in §3.60–3.65 come after their prerequisites. Import batches (§3.60) follow the import (§3.25). One-way sync
(§3.61) and export presets (§3.62) follow the export (§3.4). The before-and-after toggle (§3.63) follows edit stacks
(§3.31). Wallpaper (§3.64) needs nothing new and can come at any point. The review queue (§3.65) comes after the features
that leave work for it, so that it has something to list. Redaction (§3.66) needs the face pass (§3.8) and comes after it, and its detectors for
plates and screens need separate licence checks. Scan cleanup (§3.67) needs stacking (§3.31). Alt text (§3.68) needs the
caption (§3.36) and an HTML export.

## 5. Gaps found in the code

These are small features that the plans do not cover. Each was checked by searching `crates/desktop` and `docs/plans`.

- **Undo for catalog edits.** There is no undo in the desktop code. Ratings, border marks, and (with §3.1–3.2) albums and tags
  can be changed by mistake. A short undo stack for catalog edits is cheap. It does not cover the Recycle Bin, whose
  restore is done in Explorer (`PLAN.md` §5).
- **A view for missing files, and relink.** The catalog marks a file missing when it disappears, but no view lists the
  missing rows. The rebind (`pair_after_scan`) handles moves made while the app is closed, but not a file moved out of
  the library's folders. A "Missing" facet, with relink by the file's stored hashes (BLAKE3 and PDQ, which are already in
  the catalog), would find the new path.
- **Drag files out to other programs.** There is no drag-out from the grid. It needs a C++ bridge like
  `crates/desktop/cpp/clipboard.cpp`, because QML's drag handlers don't create a file drag for other programs.
- **A timeline.** The grid sorts and filters by date, but has no date headers or timeline scrubber. The web client's
  notes mention timelines in other apps (`docs/webclient/WEB_CLIENT.md`), not in this app.
- **A slideshow.** A full-screen timed view using the existing viewer. Cheap; it needs a delay setting and a way to stop.
- **Collapse duplicates in the grid.** Show only each group's keeper, with a toggle. This depends on grouping (`PLAN.md`
  §8 M3), so it comes after it.

## 6. Risks that cut across these features

- **Catalog size.** Albums, tags, search, faces and sidecar data all add rows or indexes. `docs/plans/CATALOG_SIZE_PLAN.md`
  (495 MiB down to about 200 MiB on the test library) and the 70M target in `PLAN.md` both constrain them. Each feature
  needs its size estimate before it is built.
- **Exports inside the library.** An export that lands in a library folder becomes a duplicate of its source (§3.4).
- **Metadata privacy.** GPS (§3.5, §3.4) and face data (§3.8) are personal. Keep them local, strip them on export by
  default, and document where they are stored.
- **Write-back conflicts.** Tags (§3.2) and sidecars (§3.7) are written into files that other programs also edit. Each
  write must change only the fields the app owns.
- **Hidden items are not protection.** §3.16 hides files from the grid; the catalog and the originals stay unencrypted,
  and the decision on encryption is separate.
- **Verify and move read or change the whole library.** A full verify reads every original (`PLAN.md` §4 estimates
  1–3 days on this HDD), and a move changes paths. Both must be resumable, and a move must never remove an original
  without the user's confirmation.
- **Stacked edits and duplicates.** An edit stack's files are the same picture, so the duplicate review would flag them
  unless stack members are excluded from pairing (§3.31). Until that rule exists, every edit would show up as a
  duplicate.

## 7. Not planned (considered, not recommended now)

- **Cloud sync of the catalog.** It conflicts with the local-only rule for face and location data, and with the
  "catalog on D:" budget.
- **Printing.** Export (§3.4) covers the need; a print layout is a separate product.
- **Social sharing links.** The phone and browser client (`docs/webclient/`) covers viewing over the LAN; a public link
  would publish personal photos, and the plans do not ask for it.

## 8. Testing (when these are built)

- Every catalog change (albums, tags, faces, GPS, FTS) is a schema change: it goes through the schema comparison and,
  from `TO_2` on, a migration step (`crates/catalog/src/schema.rs`).
- The backup and restore are tested with the `pg-dbfile` tests' pattern: a live catalog, a backup taken while it is
  written, and a restore that is checked by reading the result back.
- Export: the output's pixels and metadata are checked against the source, and the GPS strip is tested on a file that has
  GPS (synthetic fixtures, per the repo's rule in `feedback_synthetic_fixtures`).
- Runtime checks use a scratch catalog, never the real one (`feedback_scratch_catalog`).

## 9. Decisions needed from the user

1. Albums: one level or nested; are smart albums part of v1, or are saved views the same thing?
2. Tags: flat or hierarchical; write `XMP:Subject`, `IPTC:Keywords`, or both; read existing keywords at import?
3. Search: which fields in v1; substring or word match; is the prefix syntax in v1?
4. Export: default size, metadata defaults (strip GPS), and whether a zip is wanted.
5. Map: offline basemap or points only.
6. Backup: interval, the number kept, and whether pruning is automatic.
7. Sidecars: which kinds v1 reads; whether RAW XMP writing is wanted; which source wins for dates.
8. Faces: the model and its licence, whether names are written into files (proposed: no), and whether to wait for semantic search so both share one runtime.
9. File info (§3.9): a side panel or an overlay; raw hashes or only the duplicate summary; which EXIF fields show by default.
10. File actions (§3.10): the v1 set; the default program for "open with"; whether to confirm before a cloud file is downloaded.
11. Culling (§3.11): the keys; whether a reject is written to the file as `XMP:Rating` −1 or kept only in the catalog; whether rejects are hidden by default.
12. Batch rename (§3.12): the token set; whether the log is in the catalog or a file; whether a batch can be undone from the app.
13. Shoot grouping (§3.13): the gap; per folder or across folders; whether a shoot can become an album.
14. Statistics (§3.14): where the panel lives; live or on-request counts; which figures go in v1.
15. Ignore rules (§3.15): where they are stored; the default patterns; whether they cover subfolders by default.
16. Hidden items (§3.16): whether they count in the statistics; whether encryption is wanted at all.
17. Metadata paste (§3.17): which fields can be copied; whether pasted tags replace or merge.
18. Command palette (§3.18): keyboard only, or menus too; whether settings toggles appear in it.
19. Multiple libraries (§3.19): or do albums (§3.1) and shoots (§3.13) cover the need; read-only libraries.
20. Place names (§3.20): the granularity; the dataset and its licence; the attribution shown in the app.
21. Integrity (§3.21): the schedule; a full or rolling verify; whether a changed file only raises a notice (proposed: yes).
22. Live Photos (§3.22): whether a pair is always one unit; whether the name-and-time suggestion is in v1.
23. Folder compare (§3.23): match by content only, or by name and content; whether unknown files are hashed on demand.
24. Move (§3.24): whether removal is confirmed per batch or at the end; whether verification must finish before any removal (proposed: yes).
25. Import (§3.25): the destination pattern; whether the source is ever removed (proposed: never automatically); whether MTP is wanted.
26. Smart collections (§3.26): the v1 rule set; fixed or adjustable thresholds; whether they are saved views renamed.
27. Frame capture (§3.27): the output format and folder (proposed: outside the library); whether the frame joins the library.
28. Scheduled work (§3.28): the default (proposed: none); whether a battery rule has a threshold.
29. Accessibility (§3.29): the contrast target (proposed: WCAG AA); the screen reader used for testing.
30. History (§3.30): keep every entry or the last N per file; whether history is exported.
31. Edits as stacks (§3.31): the root of an edit stack (proposed: the edit); whether stacked pairs are excluded from duplicates (proposed: yes); edits beside the original or in an edits folder; whether write-back still rewrites originals' metadata (proposed: yes, when enabled).
32. Edit recipes (§3.32): built now or after stacking (proposed: after); which edits get recipes (proposed: crop and rotation first).
33. Similar photos (§3.33): whether the distance is shown or only the order; whether the search goes beyond the tier-1 radius (proposed: no).
34. Geotagging (§3.34): the time tolerance; whether coordinates are written into files (proposed: only per batch, on confirmation); KML as well as GPX.
35. Date correction (§3.35): whether a correction is written to files by default (proposed: no); whether it can be reverted from the history (proposed: yes).
36. Captions (§3.36): multi-line or single; which IPTC field; writing to files by default.
37. Folder names as tags (§3.37): whether a new rule applies to existing files at once (proposed: yes, with a preview); which folder levels a pattern can match.
38. Lightroom and digiKam import (§3.38): which program comes first (proposed: Lightroom Classic); whether collections are imported; whether unmatched files are listed in full.
39. Installer and updates (no section): is the app to be given to other people? If so, a packaged install and an update check need their own plan. I found neither in the plans.
40. RAW and JPEG companions (§3.39): which member is the root; whether ratings apply to both; name only, or name and taken time (proposed: both).
41. Recently removed (§3.40): how long an entry stays on the list; per library or shared.
42. Free-space guard (§3.41): the margin (proposed: 5% of the drive or 5 GB, whichever is smaller); whether a paused job waits or asks.
43. Contact sheets (§3.42): the output formats in v1; the page-size presets; whether captions include file names.
44. Copyright and watermark (§3.43): the default watermark position; whether originals' metadata is ever written (proposed: no).
45. Compare several (§3.44): the maximum count (proposed: 9); whether the view sorts by rating.
46. Catalog health (§3.45): how old a kept file must be before it is offered for removal; whether the integrity check runs at startup.
47. Camera names (§3.46): whether suggestions appear automatically; whether a mapping is shared between libraries.
48. "On this day" (§3.47): whether it opens at startup (proposed: no); whether the days around the date are included (proposed: no).
49. Casting (§3.48): the first protocol (DLNA, or Chromecast); whether the listener is the web client's or a separate one; how a device is paired.
50. App lock (§3.49): the idle time before the lock; whether it covers the whole app or only the viewer and hidden files.
51. Multi-user accounts (§3.50): whether to plan them at all; whether each user's data goes in the same catalog or in separate ones.
52. First-run setup (§3.51): whether write-back is off by default (proposed: yes); whether duplicate detection is on by default (proposed: yes); where the catalog and cache go by default (proposed: a folder the user picks).
53. In-app help (§3.52): whether help works offline only (proposed: yes); where the help text lives (proposed: a `docs/help` folder).
54. Support bundle (§3.53): whether paths are included by default (proposed: no); whether the catalog's counts are included (proposed: yes).
55. Colour search (§3.54): the palette size (proposed: five); the colour space; whether existing libraries are filled in by a background pass (proposed: yes).
56. Brackets and HDR (§3.55): exposure fusion first, or a true HDR merge (proposed: fusion); the output format (proposed: 8-bit JPEG); automatic detection or a button (proposed: a button).
57. Time-lapse (§3.56): where the video is written (proposed: beside the first file, stacked); the rule for mixed frame sizes (proposed: fit into the first frame's size); the default frame rate (proposed: 24).
58. Archive places (§3.57): whether a move to an archive needs verification (proposed: yes); how the archive's name is shown; whether thumbnails stay on the local drive (proposed: yes).
59. OCR (§3.58): the engine; the languages; off by default (proposed: yes); FTS5 or tantivy for the index.
60. Panorama stitching (§3.59): whether to build it at all; the stitching library and its licence; automatic or manual detection.
61. Import batches (§3.60): whether removing a batch also removes its albums and stacks membership (proposed: yes, with counts shown); whether the batch list is kept after removal (proposed: no).
62. One-way sync (§3.61): whether each removal from the target is confirmed or only once per run (proposed: once per run); whether a network path can be a target (proposed: not in v1).
63. Export presets (§3.62): whether presets ship with defaults (proposed: three, for web, social and print); whether they are per library or per app (proposed: per app).
64. Before-and-after (§3.63): whether the toggle holds the original while a key is down, or switches on each press (proposed: each press).
65. Wallpaper (§3.64): whether a daily change is in v1 (proposed: no); which monitor the wallpaper uses on a multi-monitor setup (proposed: all, each at its own size).
66. Review queue (§3.65): which kinds of work it shows in v1 (proposed: unrated imports and duplicate groups); whether its count shows in the status bar (proposed: yes).
67. Redaction (§3.66): which kinds of region are in v1 (proposed: faces and manual boxes); blur or pixelate (proposed: pixelate); detection at export or from a button (proposed: a button).
68. Scan cleanup (§3.67): the output format (proposed: the scan's own format, or PNG); whether background lifting is in v1 (proposed: no); whether detection runs for new scans (proposed: no).
69. Alt text (§3.68): whether an empty alt text blocks the export (proposed: no, with a warning); whether the HTML export is in v1 (proposed: yes, if built with it).
