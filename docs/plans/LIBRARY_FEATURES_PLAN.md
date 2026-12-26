# Library features

> Record: content as of commit `26a39a84`, 2026-12-25.

Features that a photo library has and this one lacks. Nothing here is built. The [roadmap](../ROADMAP.md) says when each group comes (mostly under Later), and its rules go before this text: RM55 what may happen to a photo's file, RM56 stacks and edited versions, RM13 search, RM57 undo, RM20 backups. The numbers are cited there.

**In brackets** is the proposal for a point that the owner decides when the feature's turn comes.

## Rules for every feature

- What the user gives a photo, such as a tag or a caption, is written into the photo itself where the format can hold it (RM55). The user file keeps it too (RM54).
- A feature that makes a picture writes a new file. Files of one stack are never duplicates of each other.
- An export goes to a folder outside the library, since a copy inside would be scanned and paired with its source.
- Nothing about places or people goes to a web service.
- Nothing held in memory grows with the library. Each new table gets an estimate of its size for 100 million photos, and is a migration.
- A model, a set of data or a library is used only after its licence was read. A model's licence stands in [MODELS](../eval/MODELS.md).
- Tests use made-up files.

## 3. Organising

| | Feature | To decide |
|---|---|---|
| 3.1 | **Albums:** a named, ordered list of photos, in the tree beside the folders. Adding and removing changes no file. A missing photo stays in it, shown as missing | Albums inside albums (no) |
| 3.2 | **Smart collections:** a saved view with rules, such as all screenshots, very large files, videos without a rating | Whether they are the same as saved views (yes); the first rules; limits as settings |
| 3.3 | **Tags:** free text that completes itself, with "any" and "all" as filters. Written as `XMP:Subject`, read from files at import. If another program changes them, RM19's rule for ratings is the model | Flat or a tree (flat); also `IPTC:Keywords` |
| 3.4 | **Folder names as tags:** rules from a name or a pattern. Each tag knows its rule, and only such tags go with the rule | Whether a new rule applies to old photos (yes, after a preview) |
| 3.6 | **Shoots and bursts:** photos taken close together are a group that can be folded, by the camera's burst number or else by time. They are different pictures, so they never change a group of duplicates ([VERIFIER](../eval/VERIFIER.md)) | The gap (30 minutes); across folders or not; whether one can become an album |
| 3.7 | **Hidden photos:** left out of lists, counts and duplicates unless asked for. Hiding is no protection: the files and the catalog can be read by anyone with access to them | Whether they count in statistics (no) |

## 4. Finding

| | Feature | To decide |
|---|---|---|
| 4.1 | **One search box** for names, folders, cameras, tags, albums and captions, by RM13. Words such as `rating:4` or `camera:"Canon"` are the filters' own | Which fields first; whether the words come at once (yes) |
| 4.2 | **Colour:** five main colours for each photo, taken by the shared read (RM33). Search by a colour or by another photo's | How many colours; in which colour space |
| 4.3 | **"Show similar"** without a model: photos within the image hash's distance, nearest first, turned and mirrored ones too | Whether the distance is shown (yes) |
| 4.4 | **On this day:** photos of today's day and month, by year | Days around it (no); shown at the start (no) |
| 4.5 | **Map:** points and clusters, counted in Rust for each cell at the present zoom, never every point. A click filters the grid | Map pictures from a server or shipped |
| 4.6 | **Names of places:** the nearest town and country from a list shipped with the app, looked up offline | Which list, such as GeoNames, whose licence asks to be named; how fine |
| 4.7 | **Statistics:** by year, camera and extension; size by drive and folder; what duplicates take. From stored counts | Where it stands; live or on request |
| 4.8 | **Text in pictures:** for screenshots and scans, on this computer, off at first | Windows' own reader, if a desktop app may use it, or one shipped; languages; SQLite or tantivy (RM13) |

## 5. Details and corrections

| | Feature | To decide |
|---|---|---|
| 5.1 | **Files beside a photo:** `.xmp` of Lightroom, darktable and others; Google Takeout's `.json`, whose date is often better than the file's; Apple's `.AAE`. They are never photos of their own, and move and are deleted with theirs. For each field the app shows where it came from: the photo, then the file beside it, then the user's own, which wins. For a RAW the app writes into its `.xmp`, only its own fields | Which come first (XMP and Takeout); which date wins |
| 5.2 | **Correcting dates:** shift the time of the chosen photos, or give a time zone, after a preview. The old value is overwritten (RM55), and only undo brings it back | — |
| 5.3 | **Places from a GPX track** by time, with an offset for the camera's clock, or by a pin on the map | How far apart in time (10 minutes); KML too |
| 5.4 | **Captions,** written as `XMP:Description` | Several lines; the IPTC field too |
| 5.5 | **Camera names:** a list that joins spellings of one camera for filters and statistics. The value in the file stays | Whether proposals appear by themselves (no) |
| 5.6 | **Copy details** such as rating, verdict and tags to other photos, as one step of undo. Never turns or cuts | Whether tags are added or replaced (added) |
| 5.7 | **Rename many** by a pattern (`{date}`, `{camera}`, `{seq}`, `{name}`), after a preview. A name that is taken is refused. The old names are kept in the catalog, so it can be undone | The parts of a pattern |

## 6. People

**6.1. Faces.** A pass finds faces and gives each a row of numbers, which are grouped into people. The user names a person once, moves wrong faces, and filters by person.

- It works with the embeddings' run and its runtime, not with the shared read (RM33).
- Face data stays in the app. Deleting a person deletes their numbers. Several well-known models may be used for research only.
- **To decide:** the model; whether names go into the files (RM55 lets the user ask for it). How many faces a second is not measured.

## 7. Edits and derived files

**7.1. Edited versions** and **7.3, the switch** between edited version and original, are stage 4's (RM56). A turn turns the photo itself.

| | Feature | To decide |
|---|---|---|
| 7.2 | **Edits as numbers** (cut, straighten) that are applied when shown and when exported, without a file. Viewer, thumbnails and duplicates would have to know them | Whether it is wanted beside RM56 |
| 7.4 | **RAW with its JPEG:** one shot, two files, a stack. They match by name and time. Deleting asks for one or both | Which one shows |
| 7.5 | **Brackets:** within a shoot, photos of one scene with different exposure are offered for merging | Blending first, true HDR later; 8-bit JPEG; by a button |
| 7.6 | **Time-lapse** from a shoot, made with FFmpeg | Frames a second (24); photos of different sizes fit into the first one's |
| 7.7 | **Scans:** straighten, cut to the page's edge, lighten the paper. The border search finds bars and not pages, so this needs its own way | Lightening at first (no) |
| 7.8 | **Panoramas** | Whether at all (last); the library and its licence |

## 8. Out of the library

| | Feature | To decide |
|---|---|---|
| 8.1 | **Export** to a folder: original or fitted to a size, with the app's own resize; format and quality; all details, or none with the privacy option (RM55); a creator's name; a watermark; a name by a pattern, never over a file that is there | Zip; an HTML page with a description for each picture (yes) |
| 8.2 | **Export presets** | Three to begin with: web, social, print |
| 8.3 | **Contact sheets** as PNG, JPEG or PDF, with thumbnails made for their size | Page sizes |
| 8.4 | **Hiding faces, plates and screens** in an exported copy. Every place is looked at by the user before it is applied. A blur doesn't always hide who it is, so coarse blocks are the default | Faces and boxes drawn by hand first |
| 8.5 | **A folder kept in step** with an album or a rule, one way only. What leaves the set is deleted there after a question. Never a library folder | Asked once for each run (yes); network folders (no) |
| 8.6 | **Showing on a TV** (DLNA or Chromecast). It serves originals to the network, so it needs pairing and a stop that is always in view | The first protocol. After the web client's network access |
| 8.7 | **Wallpaper** | Each screen at its own size (yes) |
| 8.8 | **Dragging photos** into another program, as copies | — |
| 8.9 | **A still from a video:** the picture that is shown, not the nearest key frame | PNG, outside the library |

## 9. Into the library

| | Feature | To decide |
|---|---|---|
| 9.1 | **Import** from a card or folder into a pattern such as `{yyyy}\{mm}`, copied or moved as RM55 says. What the library already has is skipped by its hash | Phones that aren't a drive (MTP) |
| 9.2 | **Batches:** each import is listed with its source and time, and can be taken out of the library as a whole. The files stay | — |
| 9.3 | **Ignoring:** patterns for files and folders that the scan leaves out. A photo that is in the catalog already is hidden, not removed | The first patterns; whether subfolders are included |
| 9.4 | **Live Photos:** a still and a short film with one content ID are one photo that moves when held | A guess by name and time when there is no ID (yes, after a question) |
| 9.5 | **From Lightroom and digiKam:** ratings, tags, collections and captions, read from a copy of their catalog, with a report of what didn't match. A version it doesn't know is refused | Lightroom Classic first |

## 10. Keeping it safe

| | Feature | State |
|---|---|---|
| 10.1 | **Backup and restore** | Stage 1, by RM20 |
| 10.2 | **The health panel:** the check of the catalog on request, the files that were kept aside with their size and date, and the newest backup with whether it opens. Old kept files can be removed one by one, to the Recycle Bin, once they are 30 days old. The app itself never deletes them | Stage 1 |
| 10.3 | **Checking the photos' files:** each is read again and compared with its hash. One that differs with the same size and date is reported as damaged, and never written. It goes on after a stop, in the drive's order. A whole read of the library takes an estimated 1 to 3 days. To decide: how often, or a small part each week | Later |
| 10.4 | **Room on the drive** is looked at before a job begins | Stage 1, by RM20 |
| 10.5 | **Moving** photos to another folder or drive, by RM55: copied, read back and compared, then deleted. It goes on after a stop. A name that is taken is refused | Later, after 10.3 |
| 10.6 | **Comparing two folders** by hash: only here, only there, the same, different. It changes nothing | Later |
| 10.7 | **Archive:** a move to a disk with a name. The photos stay in the catalog with their thumbnails, as "on archive X" | Later, after 10.5 |
| 10.8 | **Recently removed:** what the app put into the Recycle Bin, with its old place and the reason | Later, after 10.9 |
| 10.9 | **A photo's history:** each change by the app with its time, the value before and after. It is read for one photo at a time | Later |
| 10.11 | **A lock** at the start and after 10 minutes, opened by Windows Hello. It protects the screen, not the files. Whether anything is encrypted is a question of its own | Later |

## 11. Duplicates beyond the review

- Only the kept photo of each group in the grid, with a switch.
- Up to 9 photos side by side, with zoom and place in step, rated by key.

## 12. Using the app

| | Feature | To decide |
|---|---|---|
| 12.3 | **What waits for a decision:** new photos without a rating, groups of duplicates, faces to name. It is no inbox: an entry goes when it is decided, not when it was seen | Which kinds first |
| 12.4 | **Dates in the grid:** a heading for each month, and a scale to jump by | Headings first (yes) |
| 12.5 | **Slideshow** | 5 seconds for each |
| 12.6 | **A list of all actions** that can be searched, with their keys, from the one key map (`crates/client/src/keys.rs`) | Settings in it too (yes) |
| 12.7 | **Accessibility:** what [FOCUS_LEDGER](FOCUS_LEDGER.md) has, and text in Windows' size, a theme with high contrast that follows Windows, less motion where Windows asks for it, and announcements of background work. Runs alongside | The aim (WCAG AA) |
| 12.8 | **A photo's details** in a panel: camera and exposure, the file, what the app found, its hashes on request, its duplicates, and where each value came from | At the side (yes); which fields first |
| 12.9 | **File actions:** copy path or name, show in Explorer, open with another program. One that is online-only is downloaded only after a question (RM16) | — |
| 12.10 | **Hours and battery:** background work at set times, or only with mains power | Off at first (yes) |

12.1 is RM57, and 12.2 is "Locate" (RM28).

**Before a first release** (RM41):

- **12.11. The first start:** choose folders, what is looked for, where the data goes, and a plain sentence on what the app changes in files.
- **12.12. Help** in the app: a short page for each area, with what it changes on the disk, and the keys. Offline, from the words' files, so it can be translated.
- **12.13. A bundle for a bug report:** versions, settings, counts, the recent logs and failures. Without photos, and without names and paths unless the user ticks that. It is saved where the user chooses and sent nowhere.

## 13. Libraries and people

- **13.1. Several libraries,** each with its folder, catalog, settings and backups, and no duplicates across them. Large. To decide: whether albums are enough.
- **13.2. Several people** with their own ratings, albums and hidden photos. It conflicts with ratings that stand in the file. Not recommended now.

## 15. Order

Later's order in the roadmap goes first. Within it: albums, tags, search and the details panel; then exchange (export, import, ignoring); then places; then what waits for a decision or is large: faces, text in pictures, 7.2, 7.8, 8.4, 8.6, 10.11, 13.

## 16. To find out first

- Whether FFmpeg's seek gives the picture that is shown (8.9).
- Windows' reader for text and its question for the power state, from a desktop app (4.8, 12.10).
- The licence of the list of places (4.6).
- The room of an edited version, and the speed of the search for faces.
