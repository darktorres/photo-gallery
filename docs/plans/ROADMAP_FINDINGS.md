# Findings on docs/ROADMAP.md

> Record: content as of commit `29006278`, 2026-12-23.

What is wrong in `docs/ROADMAP.md`, and the change that repairs it. "L456" is line 456 of the roadmap at commit `29006278`; "RM19" is its rule 19.

Each heading gives the entry's ID and its kind:

- *wrong*: states something untrue
- *contradiction*
- *lost*: needed, and not in the text
- *gap*: a builder would have to guess
- *unclear*
- *data*: can lose or spoil a rating, a mark, a turn or a photo
- *today*: the present code has the defect too

Below it stand the roadmap's lines, the **Problem** and the **Fix**. "Fix (owner's decision)" is what the owner has decided, and "Fix (details)" what was added to it.

The entries rest on reading the roadmap, the plans, the code and the documentation of the libraries. Nothing was run; an entry that needs a test says so. The evidence is in `D:\PhotoGallery\dev\roadmap-review\round3`, outside the repository, by the same IDs.

"File reference" is the drive's number for a file, "ID" the catalog's.

## A. How a photo keeps its data (RM17, 19, 21, 28, 43)

### A1 · wrong · data

*Roadmap lines 349–356, 432, 434–440, 443–477, 762–763, 770, 794–795, 950, 953, 966, 986, 999*

**Problem:** The app guesses where a photo went by comparing files. A copy looks like a move, so data can land on the wrong photo, a reject on the only good one above all, and nobody notices.

**Fix (owner's decision):** The app doesn't guess. A missing photo keeps its data, and the user shows where it is now ("Locate"). RM28's matching, questions and undo go, and so do RM19's waiting finds and RM43's rules for a copy with a delete, with their tables, steps and tests. A new file becomes a photo at once. A move or rename on one drive is still known by the file reference, and a photo saved over by its place (A4).

**Fix (details):** RM28 becomes "Locate":

1. A photo is missing when its drive is connected, its folder could be read, and the file is not there. On a drive that is away it is "not connected". Both can be located.
2. "Locate…" stands at a photo, a folder, a library folder and a drive, and takes the place of "Use this disk". A library folder or a drive simply gets its new place. For anything else, a new place outside the library folders is offered to be added first.
3. Below a folder or a drive, each missing photo is looked for at the same path and name (A16). The counts are shown before anything changes: found, not found, different. "Different" means another size, or two fingerprints that differ; those are left out unless the user includes them.
4. If the catalog doesn't know the file there yet, the old entry gets the new place and keeps everything. If it does, the entry there keeps its ID and gets the data (A27), and the old entry goes.
5. For more than one photo a backup is made first, as before a removal; it is the way back. The work runs in steps that a stop can continue.
6. Stage 1 builds it, with the list of missing photos (R1).

If another file took a moved photo's place before the next scan, the old photo is not missing: it counts as saved over, as RM17 accepts.

### A2 · contradiction · data

*Roadmap lines 419, 348, 368*

**Problem:** The replacement rule takes the data of a photo that only moved, to another library folder or during the scan, when a new file has its old name. A scan is of one folder, and the look-up by file reference comes only before marking missing.

**Fix:** A4, step 3. Where a file can't be opened by its reference (ext4), nothing waits for scans the user may never start: the new file counts as saved over, and the old file reference, size and time are kept with it. If a later scan finds that file elsewhere, it gets the data, and what the new file only inherited, and nobody has set since, is taken back, a reject above all.

### A4 · contradiction · data

*Roadmap lines 348, 414, 419*

**Problem:** No order is given for the rules that can claim a file at a known photo's place. A photo moved over another of the same name can end up rejected and hidden: the place says the old photo, the file reference the moved one.

**Fix:** RM19 states this order:

1. The file is another known photo, missing or not, by its file reference (A33): that photo moved here with its data. The one that was here is missing and keeps its own.
2. Else it has the last known size and time of the photo that was here, and no differing fingerprint: it is the same photo, put back. It keeps everything.
3. Else the old file is looked up by its file reference. If it now has a photo's name that the catalog did not have, and the new file doesn't have the old one's creation time, the old photo moved with its data and the file here is a new photo. Where the drive doesn't hand the creation time on (ext4), an old file still in the same folder counts as a backup, so step 4 holds.
4. Else the photo was saved over. The file here gets the rating, the verdict and the fix mark, as a copy where the old file still exists (a backup by renaming, another hard link).

Only the photo that was present until this scan can be saved over, or one deleted at most 10 s before (A39). A file that the app itself makes is always a new photo (A8).

### A6 · contradiction · data

*Roadmap lines 419, 428, 488, 213, 733*

**Problem:** A photo put back from a backup at the same place, with a new file reference and the same size and time, counts as saved over and loses its turns and border marks.

**Fix:** A4, step 2, compared with the last known values.

### A7 · wrong · data

*Roadmap lines 348, 419, 722*

**Problem:** "The same file under another name: a move" also covers the Recycle Bin, a folder outside the library, and editors that rename the original to `.bak` or `_original` and write a new file. The rating then follows the wrong file, and a scan and the journal disagree.

**Fix:** A move is only to a place where the library lists the file; elsewhere the photo counts as deleted. With a backup by renaming both files get the data, in any folder (A4, step 4): NTFS gives the new file the old one's creation time.

### A8 · gap · data

*Roadmap lines 610, 414, 419*

**Problem:** A copy that the app saves as `a (2).jpg`, or as `a.jpg`, inherits the reject of an earlier, deleted file of that name.

**Fix:** A file the app itself makes is a new photo and never a replacement; the marks of the app's own writes (L767) tell the scan. An online-only file under a numbered name counts as a different picture, since it can't be read to compare.

### A15 · contradiction · data

*Roadmap lines 414, 419*

**Problem:** Hard links: when one name is saved over, the old file is still found under the other, so RM19 doesn't apply and the photo at the changed name loses its rating.

**Fix:** The name counts, not only the file: the new file gets a copy of the data (A4, step 4). A photo that loses one of its names is not missing.

### A16 · gap · data

*Roadmap lines 419, 387*

**Problem:** A file deleted and written again with other letter case in its name is no replacement and no move, so the rating is lost.

**Fix:** A name that the drive takes for the same counts too; the exact name goes first when the catalog has both. On ext4 nothing changes.

### A17 · gap · data

*Roadmap lines 419, 432*

**Problem:** Several old rows can stand at one place, and the rule doesn't say which one is saved over.

**Fix:** The one that was present until this scan.

### A18 · gap · data

*Roadmap line 425*

**Problem:** The old row's "none" wins even if its file had not been read yet, so a rating in the file is ignored for good.

**Fix:** Only if the old file had been read; a failed analysis doesn't count as read.

### A19 · gap · data · today

*Roadmap lines 668, 425*

**Problem:** The import writes the file's rating over the user's when nothing was known of what the file held: a photo rated before its first import while write-back is off, and any photo whose file was saved over (`pair.rs`, `replace`; `writers.rs`, `sync_file_rating`). The replacement deletes what the old file was last known to hold. Stage 1 turns write-back off by itself.

**Fix:** The replacement keeps the old file's last known rating, and the new file is compared with that (A26). Only while nothing was ever known, as before the first import, is the file's rating stored as known without replacing the user's.

### A20 · wrong · data

*Roadmap lines 425, 426, 463, 469*

**Problem:** "Given" can't be worked out by comparing. A rating set back to the file's value, or a verdict or mark taken off again, looks like none; an imported rating looks like the user's and could win over it when two entries become one; a cleared rating looks like no data, so the file's old one returns.

**Fix:** The catalog stores that the user set or cleared a value, and a cleared rating counts as data. What a file got from its place is not "set on it".

### A21 · unclear

*Roadmap line 428*

**Problem:** Turns given on the new row and already written can be taken for none, since nothing is queued any more; the old waiting turn is then written too and the file is turned twice.

**Fix:** "given" means that `turns_queued` is not 0, whether written or not.

### A24 · gap · data

*Roadmap lines 406, 428, 429, 653*

**Problem:** A waiting turn is made on a picture that another program has turned or changed meanwhile, so the file is turned wrongly. A cut has a rule for this, a turn has none.

**Fix (owner's decision):** A turn names the picture it was asked on. If another program has changed the picture since, the turn is not made; the user sees the picture as it is now and is asked. The pixel hash decides where there is one, else size in pixels and orientation, so a changed caption raises no question. A turn asked after the change renews the stored picture. This replaces "drops them" in L428 and 429 for a turn that waits.

### A26 · contradiction · data

*Roadmap lines 414, 425, 426, 430, 722*

**Problem:** Whether a rating by another program counts depends on how that program saves: in place it is taken, as a new file it is ignored; a program that drops the metadata clears the user's rating; an older copy put back replaces it.

**Fix (owner's decision):** A new rating in the file replaces the user's. If the user's still waits to be written, both changed and the user is asked. If the file is an older copy put back, the user's stays. An explicit "no rating" (0) clears the user's, a missing rating does not.

**Fix (details):** "new" means different from what the file was last known to hold, and that value is kept when the file is saved over (A19), so every way of saving gives the same answer. An older copy is known by a modified time before the last known one.

### A27 · contradiction · data

*Roadmap lines 468, 197, 430*

**Problem:** When data goes from one entry to another (Locate, A1), "what RM20 keeps" would include the old file's place, identity, size and times and the rating it was last known to hold. If the new file holds another rating, the next import overwrites or deletes the user's.

**Fix:** "The user's data on the photo is copied, with the changes that wait, and what the user set on the new photo wins; place, identity and what is known of the file stay the new photo's." Turns and border marks follow A38 and A24. Where the new file's own rating differs from the one shown, a write is queued if write-back is on.

### A28 · unclear · data

*Roadmap lines 656–657*

**Problem:** If a newer save is set aside by renaming it, the file reference and so the photo's data go with it.

**Fix:** It is copied aside, and the copy is flushed before the photo is written. Without room for the copy the write waits.

### A29 · contradiction · data · today

*Roadmap lines 688, 445*

**Problem:** A photo moved after a crash in mid-write is stuck: the temp is looked for only where the photo is now, and today the move isn't recorded while a write is.

**Fix:** The scan records the move. The temp is looked for where the photo is now and then in the folder it was moved from, which is a folder of the catalog and never the recorded path, by the name in the record.

### A30 · gap · data · today

*Roadmap lines 484, 493*

**Problem:** A begun write on a drive that never comes back can't be finished, and today's way out, `discard_removal`, deletes the temps when the drive returns; one can be the only whole copy.

**Fix:** The removal finishes without it. The temp's place, name and hash are kept in a table of their own, and the temp is never deleted for the removal: when the drive is back it is a leftover that the user settles (RM23). The question before the removal says so.

### A33 · contradiction · data

*Roadmap lines 348, 389, 439, 445*

**Problem:** The same file reference with another creation time: the code takes it for another file, the roadmap for the same. A tool that sets the creation date parts a photo from its data; ext4 uses the numbers again at once.

**Fix:** On NTFS, whose reference also counts how often the number was used, the reference alone decides. On ext4 it is another file if its size and modified time differ and its place does. At the same place with other content it is the photo saved over.

### A37 · lost · data · today

*Roadmap lines 428, 720, 348*

**Problem:** No rule says how a photo on a renumbered drive is recognised, though a test wants it. The code's rule can't fire for a library folder on such a drive: folder rows carry the serial, so the old rows aren't found.

**Fix:** It is a drive that the user locates (A1): the same path below it is the same photo and keeps everything, and the library folder's place moves to the new number. The code's own matching of file references across drives goes. L348 says "on the same drive". The test goes through a real library folder.

### A38 · contradiction · data

*Roadmap lines 406, 213, 424–430*

**Problem:** Turns and border marks have different answers for the same facts, and RM19 never names border marks. Dropping them after any change of the file would lose the turn of a video whose title was edited.

**Fix:** They belong to the picture. They stay while it is the same: equal bytes, or an equal pixel hash and orientation, or, where neither is known, equal dimensions and orientation. If the picture changed, a waiting turn follows A24, and the app says which photos lost marks.

### A39 · unclear · data

*Roadmap lines 419, 470*

**Problem:** Does the replacement rule take a photo that has been missing for a year? A reject deleted in January would hide the next `IMG_0001.jpg` in December.

**Fix (owner's decision):** No. A later file with a deleted photo's name is a new photo, unless it comes within 10 s. The deleted photo's data stays in the list of missing photos.

**Fix (details):** The 10 s are for programs that save by deleting the file and writing it again; the figure is an estimate and is tested first (L358).

### A40 · gap

*Roadmap lines 198, 214*

**Problem:** When a backup is restored into a catalog that lacks the photos, "if the match is not certain, the user is asked" has no meaning given.

**Fix:** A photo found by its file reference on its drive, or at its path with the same size and time, gets its data. The rest are missing photos that the user can locate (A1). The backup holds what this needs, and a begun write (A30).

### A41 · unclear

*Roadmap lines 352, 353, 427, 453, 460, 464*

**Problem:** "Fingerprint" is never defined, and the code uses the word for other things.

**Fix:** The fingerprint is the hash of the file's bytes (RM33), made of the file as it is now; one made before a later change doesn't count. "Pixel hash" is a second word.

### A42 · unclear

*Roadmap lines 317, 362, 370, 419, 615, 989*

**Problem:** When a photo may be called missing is not defined: a scan is of one library folder, and a drive can hold several.

**Fix:** "A photo is missing when its library folder was walked to the end, its old folder could be read, and its file reference was looked up on the drive, where the drive can be asked (not ext4)." A continued scan counts. Missing is never final: a photo found later by its file reference has everything back (A4, step 1). The words are in O8.

### A44 · unclear

*Roadmap lines 231, 348, 368, 380, 381, 389, 439, 445*

**Problem:** "File ID" and "ID" mean the drive's number in some rules and the catalog's row in others.

**Fix:** O1.

### A46 · wrong · data

*Roadmap lines 198, 205, 479–495, 681, 739*

**Problem:** RM21 keeps the data of a removed library folder and gives it back later by matching files.

**Fix (owner's decision):** Removing a library folder deletes the user's data on its photos, after a question that says so. RM21 becomes:

1. The question opens at once and fills in its counts: how many ratings, verdicts, fix marks, border marks and turns are deleted; how many of the ratings are in the files too and so come back if the folder is added again; how many changes are not written into the files yet. It says that no photo file is deleted, and that the backup made just before is the way back. The present text names neither border marks, nor turns, nor changes that wait, and gives no numbers.
2. If changes wait and the drive is connected, the answers are "Write them first, then remove", "Remove without writing" and "Cancel"; else the last two. A write that has begun is finished first (A30).
3. For a folder that is missing or not connected, the question points to "Locate" (A1), since removing it and adding the new one loses the data.
4. A photo that is also in another library folder keeps everything.
5. If the folder is added again, its photos are new ones. The test says so, with the app killed at any batch.

## B. Crashes, order and concurrency (RM6, 7, 8, 9, 10a, 13, 20, 26, 27)

### B1 · contradiction · data

*Roadmap lines 129, 139–147, 249*

**Problem:** An accepted edit in the edit log is dropped as a repeat when a later edit of the same client on another photo is committed first.

**Fix:** The edit log becomes one path with one order:

1. Every edit goes to the edit log first. That flush is the only one the user waits for.
2. An entry names its format, the client, the edit's number, the catalog, the photo (ID, place and identity), its version and the value it replaces.
3. It is compared with the catalog and the waiting entries, stored and answered under one lock.
4. The writer empties the log in order, before anything else; this is an exception to L129. Entries that wait together share one commit, each with its client's number in it. They leave the log only when that commit is on disk.
5. A failure keeps the entry and the order. A refusal, or an entry that panicked twice, is decided: number and outcome are stored and the user is told.
6. Every reader of the user's data, the backup included, takes the waiting entries in: the log first, then the catalog, skipping what the catalog already has.

### B2 · gap · data

*Roadmap lines 142, 144*

**Problem:** An entry names neither its client nor its number, and the commit doesn't record it, so a crash between the commit and the entry's removal applies a turn twice.

**Fix:** B1, points 2 and 4. A migration and a rebuild carry the table of client numbers.

### B3 · gap · data

*Roadmap lines 142, 147, 422, 483*

**Problem:** A folder's removal or the pairing can overtake a waiting entry, and the photo is gone when it is applied.

**Fix:** B1, point 4.

### B4 · gap · data

*Roadmap lines 141–143, 153*

**Problem:** A failure to apply (full disk) isn't told apart from a refusal; by the inbox's rule, which L141 takes as its model, the entry would be dropped.

**Fix:** B1, point 5.

### B5 · gap · data

*Roadmap lines 142–143*

**Problem:** After a power loss the commit can be gone while the entry's removal is on disk.

**Fix:** The commit is on disk before the entry leaves.

### B6 · gap · data

*Roadmap lines 142, 251*

**Problem:** A conflict between two clients is found only after both were told "saved".

**Fix:** B1, point 3. A late refusal stays possible, and L142's "told" stays.

### B7 · gap · data

*Roadmap lines 249–250, 926*

**Problem:** Only the last number is stored, so a repeat of a refused edit is answered "done". What a client is, and how long its number is kept, is unsaid.

**Fix:** Refusals and unconfirmed answers are stored. A client takes a new ID at each start and numbers from 1. It is forgotten when it says goodbye with every answer received, else 30 days after it was last seen (a proposal), and never while an entry of its waits.

### B8 · gap · data

*Roadmap lines 210–215*

**Problem:** A restore doesn't say what happens to the edit log, to a stop halfway, or to writes that wait.

**Fix:** The log is emptied first; writes that have begun are finished, those not begun are dropped (the backup made before has them); the steps are stored, so a stopped restore goes on; no edits are taken meanwhile.

### B9 · contradiction · data

*Roadmap lines 197, 212–215, 738*

**Problem:** The import undoes a restore: the restored "last known" rating differs from the file's, so the file's value is taken as newer.

**Fix:** For a photo the catalog knows, the catalog's own last known value stays. For one it doesn't know, the backup's is used.

### B10 · contradiction

*Roadmap lines 213, 215*

**Problem:** A waiting turn is restored by queuing it, but "no old write is queued".

**Fix:** L215 "No old write is queued, but for a turn that waited and whose picture is unchanged (A24)."

### B11 · gap · data

*Roadmap line 201*

**Problem:** What happens when the backup before a step can't be made is not said.

**Fix:** No migration, restore or removal begins without a backup on the catalog's drive; the second disk may be away. Repairing a damaged catalog does not depend on one.

### B12 · wrong

*Roadmap lines 301–302*

**Problem:** After a power loss the search file can be ahead of the catalog, and names are never indexed; "loses none" is untrue. The thumbnail cache's own mark has the same fault and skips photos.

**Fix:** The feeder reads up to a state, makes one flushed commit that writes something, and indexes only up to that state. The same for the cache.

### B13 · gap

*Roadmap line 302*

**Problem:** A link that changes while it is being indexed is forgotten, since the delete removes the newer mark.

**Fix:** Delete only with the change number that was read.

### B14 · gap

*Roadmap line 304*

**Problem:** A search that reads the search file before the catalog can miss a name.

**Fix:** Open the catalog's read first.

### B15 · gap

*Roadmap lines 151, 241–243*

**Problem:** When a change number rises is not said; raised before the commit, a client stays wrong. "Revision" is not explained.

**Fix:** One counter rises after each commit. The revision is its value, and the number of a kind of thing is the revision of the last commit that changed it. A reply for an edit still in the log says "waits".

### B16 · gap

*Roadmap lines 147, 244, 251*

**Problem:** A second client, a window opened again or a restarted server shows the old value while an edit waits, and the user can conflict with themselves.

**Fix:** B1, point 6, for every answer.

### B17 · contradiction

*Roadmap lines 187–188, 232, 303*

**Problem:** After going back to the old file the catalog ID is the same but the contents differ, so the search file, the cache's marks and the edit log are applied to other photos.

**Fix:** The old file gets a new catalog ID after the swap. The search file is also made again when its mark is above the catalog's.

### B18 · contradiction · data

*Roadmap lines 232, 212, 402*

**Problem:** A restore of the user's data gives a new catalog ID, which empties the thumbnail cache, with the online-only thumbnails that can't be made again.

**Fix:** The ID stays as long as no ID in the catalog can come to mean another thing.

### B19 · contradiction · data

*Roadmap lines 696, 183, 187, 232*

**Problem:** "Never takes over a row counter higher than the rows it carried" gives deleted IDs out again, against the owner's decision in `INCREMENTAL_SYNC` and today's code.

**Fix:** The counters are carried. Only one near the greatest value, or one that can't be read, is lowered, with a new catalog ID.

### B20 · gap · data

*Roadmap line 368*

**Problem:** A photo moved during an unbroken scan is marked missing, since the look-up comes only after a continued one.

**Fix:** After any scan, a file about to go missing is looked up by its file reference and at its place. A7 judges what is found.

### B21 · gap

*Roadmap lines 120–122, 779*

**Problem:** A walk that keeps a read open while it waits for its own write can hang itself through the checkpoint.

**Fix:** No job waits for a write with a read open.

### B22 · gap

*Roadmap lines 139, 779*

**Problem:** A checkpoint that waits for a reader holds the writer's lock.

**Fix:** One clause at L779: a short wait (50 ms, again after 100 ms, as `BOUNDED_MEMORY_PLAN` D18 has it), then it gives its turn up.

### B23 · gap

*Roadmap line 129*

**Problem:** The middle class of writes can starve behind edits.

**Fix:** It gets a turn after a bounded number of edits, as a job does.

### B24 · gap

*Roadmap line 552*

**Problem:** A helper that hangs without computing (a deadlock) is never ended.

**Fix:** Also when it has neither computed nor read for a minute, but only while it has a file and is not waiting for the app. A read that is still out is not a hang.

### B25 · contradiction

*Roadmap lines 527, 907*

**Problem:** RM12 and stage 5 each say that the other has the rule for a read that never returns.

**Fix:** RM12 gets it: the drive does not answer (RM36), the file is not counted as failed, and only that drive's work waits. L907 keeps what stage 5 designs: when a read is given up, and what becomes of its thread, its helper and its open file.

### B26 · contradiction

*Roadmap lines 513, 550–551, 728*

**Problem:** By the time "several in a row" stops the job, the first files are already stored as failed, though "no file is marked".

**Fix:** At a file's second crash a new helper decodes a built-in test picture of that format. If that works the file is bad and is stored; if not, the job stops.

### B27 · gap

*Roadmap lines 542–553*

**Problem:** A helper can outlive the app and keep a photo's file open, and a part-written result could be used.

**Fix:** A helper ends with its parent, and a result counts only when declared complete. The app opens the file so that others may read, write, rename and delete it meanwhile, and hands the helper that open file. The app's own write to a photo waits until no helper has it.

### B28 · wrong

*Roadmap lines 133–134, 780, 783*

**Problem:** `VACUUM` does not need every other connection closed in WAL mode; as written, step 9 couldn't run.

**Fix:** It holds the write lock throughout, so edits stay in the edit log; it needs the room twice; the file shrinks only after older reads end.

### B29 · gap

*Roadmap lines 184, 188, 798*

**Problem:** After a migration that stops at a bad row, the new build can't open the old catalog, so one bad row locks the user out. "The old catalog stays in use" is true only for the older app.

**Fix (owner's decision):** Damaged rows are repaired first, from the photo or a backup. The rest is listed and, after asking, set aside in a file, and the migration goes on. The old catalog stays. Room is checked before anything is written.

### B30 · unclear

*Roadmap lines 181–182*

**Problem:** "Keeps its content" can mislead: if the old file stayed in WAL mode, edits made in it between two steps would be lost at the swap.

**Fix:** Say that its log is merged and WAL left first, as the code does.

### B31 · gap

*Roadmap line 157*

**Problem:** The new lock file doesn't keep out a build from before it, so two apps could write photos.

**Fix:** The new build also holds the old `.live` file, and its own connections stop taking it.

### B32 · gap

*Roadmap line 160*

**Problem:** The holder's name file can name the wrong process.

**Fix:** Process number with start time.

### B33 · contradiction

*Roadmap lines 157, 774–775*

**Problem:** A hung reader keeps its connection past the deadline: by RM7 the lock may then not be released, by step 4 it is.

**Fix:** Every file beside the catalog is closed before the lock is released; if a thread hangs, the lock goes with the process.

### B34 · gap · data

*Roadmap line 251*

**Problem:** A verdict names no value it replaces, so two clients overwrite each other.

**Fix:** Add the verdict. A value that only the import changed is replaced without a question.

### B36 · gap · data

*Roadmap lines 143, 197, 201*

**Problem:** Edits still in the edit log are missing from the backup made before a migration, and the new build can't apply them to the old layout.

**Fix:** The backup holds the values with the waiting edits taken in (B1, point 6).

### B37 · gap

*Roadmap lines 139–141, 146*

**Problem:** An edit goes to the log behind a statement declared long. What happens behind a write that only turns out slow, or behind another program's lock, is not said.

**Fix:** The question is gone with B1, point 1; the line under L139 and "either" in L146 change.

### B38 · gap · data

*Roadmap lines 210–215, 468–470*

**Problem:** A restore doesn't say whether the backup's value or a newer one wins.

**Fix:** The backup's value is put in place, since the state before is kept (L212). Data of a photo that was located since then goes to the photo at its new place.

### B39 · wrong

*Roadmap line 188*

**Problem:** The older app can't say which later changes are missing, since it was built before them.

**Fix:** "Go back" is a step in the newer app: it lists the changes and writes a backup in the older form. A user who just starts the older app gets no list, and the text says so.

### B40 · gap

*Roadmap lines 550, 551*

**Problem:** "Hangs" and "crashes" are treated unevenly.

**Fix:** "crashes or hangs" in both lines.

### B41 · gap · data

*Roadmap lines 144, 187*

**Problem:** The edit log lives across a migration and has no format version, so a newer build could skip an accepted edit it can't read.

**Fix:** Each entry names its format. One that can't be read is kept and told, except a torn last line.

### B42 · gap

*Roadmap lines 181, 186*

**Problem:** An older build that meets the new migration's files takes the old catalog for none of its own and can't open it.

**Fix:** The new migration uses its own names for its manifest and its building file.

### B43 · gap

*Roadmap line 143*

**Problem:** "What a crash leaves is applied before the first list is read" has no way on when the drive is full.

**Fix:** The start goes on, with the entries taken in by every reader.

## C. Stage 1: writes, files, preferences, reviews

### C1 · wrong · data

*Roadmap lines 692–693*

**Problem:** SEC-001, 002, 003 and 005 are about the scan and the identity probe, not about the check before a write, and their real fix is nowhere. What happens when the check fails isn't said.

**Fix:** A scan opens folders without following links and checks each name and file type. The write check cites SEC-128 and compares the file reference. A write that fails it waits, uncounted, until the next listing of the folder.

### C2 · contradiction

*Roadmap lines 617, 622, 660, 688*

**Problem:** "Every new temp has a new name" doesn't fit the fixed list of names, shortened long names, or a photo renamed since.

**Fix:** The file name is taken from the record, only if it has the app's form; the folder is not (A29). One new form of name, which the scan knows.

### C3 · gap

*Roadmap lines 617–618, 662, 726*

**Problem:** The temps of saved copies (`.pg-crop`) and saved search results (`.pg-save`) are in no list; with new names each time they pile up unseen.

**Fix:** Both join RM23's list, are recorded before writing and deleted at the next start, or when the drive is back. The test at L726 names "each name of RM23's list".

### C4 · contradiction

*Roadmap lines 399, 427, 758, 177–180*

**Problem:** Stage 1's new marks need changes to large tables, whose migration stage 2 builds.

**Fix:** Stage 1 uses small tables of its own, and L399 says "a mark", not "the row gets a mark".

### C5 · gap · today

*Roadmap lines 66, 668, 734*

**Problem:** Preferences that can't be read (a locked file) turn only write-back off, and both detections stay on; a file that doesn't parse leaves even write-back on.

**Fix:** Can't be read: all three off until it can be read. Can't be understood: off until the user turns them on. One bad field in a good file resets only itself; if it is one of the three, that one is off.

### C6 · wrong · today

*Roadmap lines 218–219, 782, 1128*

**Problem:** SQLite's temporary files are on the catalog's drive, no longer on C:. The room check before the catalog is compacted still asks for the system's temporary drive (`lifecycle.rs`, `vacuum_if_owed`). The leftover is named twice, as 1.1.5 in stage 1 and C12 in stage 2.

**Fix:** L218 names the catalog's drive. Stage 1 repairs the room check, and sees to connections opened before any catalog, with the one opener; C12 leaves L782.

### C7 · unclear

*Roadmap line 749*

**Problem:** Stage 1's closing review is worded narrower than RM40, which binds it.

**Fix:** "all that changed, and the conversion (RM40)".

### C8 · contradiction

*Roadmap lines 651–653, 717*

**Problem:** A cut is recorded only before its copy begins, but the order of asking and the test need the record when it is asked.

**Fix:** It is recorded when asked. When its folder is removed, a waiting cut is written first or given up, like the other changes that wait (A46). A backup need not hold it.

### C9 · gap

*Roadmap line 711*

**Problem:** SEC-132 (one ext4 volume with two identities, so duplicate rows) is not in parts 1 to 3. It needs a kernel without the UUID call and a missing udev record.

**Fix:** Stage 1: a drive whose UUID neither gives is refused with the reason. It never gets a second identity made another way.

### C10 · unclear

*Roadmap lines 198–199*

**Problem:** Whether a backup holds every photo or only those with user data: about 10 GB each, or little.

**Fix:** "every photo with data of the user's, or whose file holds a rating the catalog doesn't". A cleared rating needs its entry, or the import takes the file's back.

### C11 · gap · data

*Roadmap lines 424–430*

**Problem:** RM19 leaves out border marks and writes still waiting.

**Fix:** Border marks go as turns do (A38), a waiting rating stays queued, a waiting turn follows A24.

### C12 · contradiction

*Roadmap lines 672, 731*

**Problem:** "The pixels are not encoded again" has its TIFF exception only in the test.

**Fix:** Name it in the rule.

### C14 · unclear

*Roadmap lines 624, 1067*

**Problem:** The Recycle Bin is needed in stage 1 and placed under Later.

**Fix:** The move to the bin is built in stage 1, for leftovers and kept catalog files; deleting photos, recently removed and undo stay later.

### C15 · unclear

*Roadmap line 644*

**Problem:** NTFS rows 3.8b and 3.8c carry the cloud tag, RM16 tests attributes. Both are needed: a cloud folder is itself a reparse point.

**Fix:** "with the attributes beside the tag: the tag tells a cloud entry from a link, the attributes whether it is online-only".

### C16 · unclear

*Roadmap line 1128*

**Problem:** Q-R1 is an open question, not a row.

**Fix:** "with its option (a)".

### C17 · gap

*Roadmap lines 188, 644*

**Problem:** `LIBRARY_FEATURES_PLAN` 10.2 (the health panel) is listed, but no text or test has it, and L188's "kept until the user deletes it" needs it.

**Fix:** Stage 1 names the panel (integrity check on request, kept files, newest backup) and tests it.

### C18 · unclear

*Roadmap lines 604, 606, 664*

**Problem:** Whether RM22 also covers a saved result of the image search.

**Fix:** A saved search result never replaces a file; comparing pictures is for cropped copies.

### C19 · gap · data

*Roadmap lines 663, 692–693*

**Problem:** No test covers a copy saved through a linked folder into the library (SEC-079, SEC-083), which can replace an original today.

**Fix:** Add the test. Before a write, the resolved path of a temp or a copy is also checked to be under its folder.

### C21 · contradiction · data

*Roadmap lines 183–184, 677–678, 736*

**Problem:** Whether a bad row stops the work or is left out is one text for two cases. The salvage that L678 takes over (`BOUNDED_MEMORY_PLAN` 2.2.7) also deletes the children of lost rows, readable ratings included.

**Fix:** Two rules. A migration follows B29 and leaves nothing out without asking. The repair of a damaged catalog leaves out what it can't read, lists it, and goes on without asking. Data whose photo's row is lost becomes a missing photo with its path, which a scan finds again or the user locates (A40), or is listed by its file's ID where the path is lost too.

### C23 · gap

*Roadmap lines 621–622*

**Problem:** Whether a rating given to a photo with an unsettled leftover waits, and where the replaced version is kept, is not said.

**Fix:** The edit stays in the catalog and waits, uncounted. The replaced version gets a recorded name of the app's form.

### C24 · gap

*Roadmap line 204*

**Problem:** "Drop by much" has no figure.

**Fix:** R8; no figure is needed.

### C25 · gap

**Problem:** Rules without a test under "Done when":

- Stage 1: undo of a restore; "Locate" at a photo, a folder, a library folder and a drive, with its counts and a stop halfway (A1); the counts and answers before a removal (A46); two photos with one destination, a name too long (SEC-076), an ExifTool failure that passes (SEC-077); a catalog missing beside a backup (L679); L682–685; L701–705; GPU decoding in the static build; the few doors (Q15). The backups' numbers are in M19, linked folders in C19.
- Stage 2: a withdrawn write; jobs that never starve (L129); an edit on a full drive (L146); the message about another Windows user (L161).
- Stage 3: the order itself (L266); two folders never share a key (L273).
- Stage 4: folder, sort and last photo saved at once (L262); IDs and missing values in QML (L864); accessibility (L865); a photo that is marked, not only rated.
- Stage 6: RM33's groups of details; a crop that only pauses a scan.
- Stage 7: a folder that holds more than the journal explains, and the offer that follows (L327); the drive's row (L342, 989).
- Hashes: a picture over the memory limit is listed (L573).
- Tests without a rule: the logon task can be removed from the app (L933); the stated share of drive and processor (L962, M22).

**Fix:** A test for each, in its stage, and a rule for the last two.

### C26 · gap · data · today

*Roadmap line 668*

**Problem:** Turns are written into files even when write-back is off (`queue.rs`, `queue_rotation`), so "leave write-back off" does not keep the app from writing into photos.

**Fix:** A turn obeys the setting as a rating does, and waits in the catalog.

### C27 · gap · data · today

*Roadmap lines 617, 622*

**Problem:** The temp of a border cut has a fixed name. A second cut can overwrite, or on an early error delete, the leftover of a failed first one, which can be the only whole copy (`inplace.rs`, `replace`).

**Fix:** L622's new names cure it; the test covers an early error too.

## D. Order of the stages

### D2 · contradiction

*Roadmap lines 266, 271, 276, 385–386, 390*

**Problem:** RM30's tie "by RM29's order" is always a tie, and RM29 comes a stage later.

**Fix:** By the exact bytes of the name.

### D3 · gap

*Roadmap line 764*

**Problem:** RM30 also needs the merged folders made again, with the keys below them.

**Fix:** Name all three uniqueness rules: `mfolders.key`, `folders(parent_id, name_key)` and `folders_path_key`. `links` need no rewrite if the folder IDs stay.

### D4 · lost

*Roadmap lines 362–363, 775*

**Problem:** RM27 replaces C4's ranges of IDs, while stage 2 says to build C4.

**Fix:** "C4, with RM27's finished folders in place of its ID runs".

### D5 · contradiction

*Roadmap lines 177, 832, 844*

**Problem:** "Nothing left to fill" after a migration, against the first filing in the background.

**Fix:** Except the sort tables and the search file, whose filling shows its progress.

### D6 · gap

*Roadmap line 777*

**Problem:** The trace that stage 2 starts with is not kept; its log is in `D:\PhotoGallery\dev\runs`.

**Fix:** "the saved log is read; if it does not name the transaction, the case is made again on a made-up library".

### D7 · contradiction

*Roadmap lines 755, 774, 803, 879, 882, 1132*

**Problem:** `STARTUP_PLAN` 8.2 and 8.4 (the close) are given to stage 5, while stage 2 builds them, and the close's limit has no figure.

**Fix:** Both to stage 2; the limit is 5 s after the window has gone (Q6 of that plan). Stage 5 repeats the test on the server.

### D8 · gap

*Roadmap lines 755, 1051*

**Problem:** V1, V2 and V4 of `FIRST_IMPORT_FOLLOWUPS_PLAN` and part F of `IMAGE_SIZE_PLAN` have no home, and three rows of stage 2's plan list are in none of its steps.

**Fix:** V1, V2 and V4 to L1051; part F with part E in stage 4; the three rows named in steps 2 and 3.

### D9 · contradiction

*Roadmap lines 69, 177, 190, 798, 820*

**Problem:** One conversion for stages 2 and 3 excludes "only when its stage is finished".

**Fix (owner's decision):** The user's catalog is converted twice, after stage 2 and after stage 3, each into a new file with the old one kept. A migration that only adds tables is made in place, with a tested step in the app to go back. The work then runs in this order:

1. Before any change to a catalog: the one opener, the refusal to convert the user's catalog (S2), the generator of large made-up catalogs (D14), backup and restore.
2. Stage 1 adds small tables only, in place, part by part (S2). It takes the refusal of two drives with one serial (E18) and the static app's test (N3).
3. Stage 2 ends with the first conversion. Its new step 10 is J10.
4. Stage 3 makes the second and largest conversion, with the tables for hashes, pairs, colours and details made empty (S3).
5. Stages 4 to 7 add small tables only. RM42's test comes before stage 5's design is finished (S8).

### D11 · gap

*Roadmap lines 52, 954*

**Problem:** Stage 6's speed step needs stage 3.

**Fix:** L52 says so.

### D12 · contradiction

*Roadmap lines 647, 713, 771, 1112*

**Problem:** The fix list is deleted at the end of stage 1, though stage 2 needs its items 7, 8 and 13, and it is in no cleanup group.

**Fix:** It is deleted at the end of stage 2 and stands in L1112.

### D13 · contradiction

*Roadmap lines 759–767, 1134*

**Problem:** What tells the app's own writes apart is settled in stage 2's design and given to stage 7 as columns.

**Fix:** A small table (file, origin, journal position) in the scan design, made in stage 7; no column of a large table lies unused.

### D14 · contradiction

*Roadmap lines 192, 793, 1130*

**Problem:** The generator of a large catalog (8.1) is in stage 3, and stage 2 needs it.

**Fix:** It is built before the first conversion.

### D15 · gap

*Roadmap lines 69, 1015, 1022*

**Problem:** What B2 misses must be measured before stage 3, since it decides the table.

**Fix:** Say so in L69.

### D16 · gap

*Roadmap lines 66, 69, 580, 948, 1015*

**Problem:** The main colours and the file's details have no tables, no stage and no plan, though the gate needs them.

**Fix:** L69 covers those tables too, and L948 says "lacks anything RM33 names".

### D17 · gap

*Roadmap lines 298, 857*

**Problem:** The list of folders found by a search has no stage and no test.

**Fix:** A line and a test in stage 4.

## E. Scans, drives, journal, names

### E1 · contradiction

*Roadmap lines 979–980*

**Problem:** Stage 7 takes over the web files' rules on elevation, which start a full verification by themselves and ask once; RM18, 38 and 39 say otherwise.

**Fix:** The rules on hashes move; the automatic verification, the 30-day window and the one-time request don't.

### E3 · gap

*Roadmap lines 317–318, 367, 515, 939*

**Problem:** A full walk could start by itself in three cases.

**Fix:** A refused resume and a failed walk are still the scan the user asked for. NTFS 3.16 after a rebuild is only offered: L939 says "3.16 as RM38 changes it".

### E4 · unclear

*Roadmap lines 316, 988*

**Problem:** L316 is untrue before stage 7.

**Fix:** "From stage 7 on".

### E5 · gap

*Roadmap lines 319, 337, 945*

**Problem:** A folder with a sound journal but no stored position is told of a gap that never was.

**Fix:** "A missing position is no gap, and no larger journal is offered for it"; R14 has the message.

### E6 · lost

*Roadmap line 335*

**Problem:** The text doesn't say how far back a journal reaches, so a gap looks rarer than it is.

**Fix:** Add the reach of the journals: by one measurement, 320 MB went back 1 to 2 days on C:, D: and F: and 88 days on E:; a computer that is off writes none.

### E7 · gap

*Roadmap lines 337–339, 1007*

**Problem:** "Four times the present size" and "the next gap" mean nothing for a drive without a journal.

**Fix:** A fixed size from stage 7's design, asked again at the next scan the user starts. The size is read back afterwards.

### E8 · gap

*Roadmap lines 363, 508, 514*

**Problem:** What a listing of one folder outside a scan may change is not said.

**Fix:** A file it doesn't find is looked up by its file reference. If another file stands at its place, A4 decides. If neither is on the drive, it is marked missing at once, since the next scan can be years away. Found under another name: A7 judges the move. Only where a drive can't be asked by reference (ext4) is it stored as gone, and marked missing by the next complete scan.

### E9 · gap

*Roadmap lines 310–311, 326, 950, 979*

**Problem:** RM44 doesn't name removable drives, RAID, iSCSI, Storage Spaces and virtual disks, volumes mounted inside a folder, or library folders that no longer pass.

**Fix:** State what the code already refuses, citing D-L10 of `LANE_FORMATION_PLAN`; a folder that no longer passes isn't scanned, and none of its photos is marked missing.

### E10 · gap

*Roadmap lines 319, 987*

**Problem:** RM18's reread doesn't say what happens to files without a hash. The app already stores the new hash when it writes a rating, but not after a turn or a cut.

**Fix:** A file without a hash gets one. Every write of the app's stores the new hash, turns and cuts included.

### E11 · unclear

*Roadmap line 512*

**Problem:** "1,000 in one run" when a server runs for weeks.

**Fix:** "since the work last began or was continued".

### E12 · contradiction

*Roadmap lines 319, 321*

**Problem:** "Walked" against "the MFT read where allowed".

**Fix:** "scanned" in L319.

### E13 · unclear

*Roadmap lines 985, 1005*

**Problem:** The helper's two requests leave out making a journal.

**Fix:** "making or enlarging a journal".

### E14 · lost

*Roadmap line 341*

**Problem:** The seconds to read a journal were without acting on it.

**Fix:** P7.

### E15 · unclear

*Roadmap lines 321, 340, 1005*

**Problem:** Elevation is asked for "only then", but the MFT read needs it too.

**Fix:** "For the journal" in L340. L321 adds that the helper starts only for a scan the user asked for or a journal change the user accepted.

### E16 · contradiction

*Roadmap lines 270–274, 380, 385, 387*

**Problem:** "The same name is decided by the upper-case key" against RM30's two photos: two folders that differ by case must share a key and must not. The exact name in every key would part `Photos` and `photos` on two drives.

**Fix:** For each level the sort key, the upper-case key, and the exact spelling only for the second of two folders that differ by case in one parent.

### E17 · gap

*Roadmap lines 348–349*

**Problem:** A second name (hard link) beside the old one reads as a move.

**Fix:** A move only if the old name is gone.

### E18 · wrong · data · today

*Roadmap line 950*

**Problem:** Two connected drives with the same serial, such as a cloned drive and its original, are merged into one on Windows: the refusal compares devices, and the device is always empty there (`mounts/reader.rs`; `dir.rs`, `Lister::device`). A photo can then be read or written on the wrong drive. `MOUNT_POINTS_PLAN` line 43 says that a cloned disk gets a new identity, which is probably wrong.

**Fix:** Stage 1 tells the two apart by the volumes' GUID paths. Neither is read or written until the user says which one is the library's, since the stored path (`volumes.guid_path`) is only that of the last one connected. The answer is kept by GUID path, and the other drive is refused with the reason. **Needs a test** with two scratch volumes: what a clone does to the serial and to the GUID path.

## F. Grid, search, storage, decoding

### F1 · wrong

*Roadmap line 562*

**Problem:** A JPEG goes to the second decoder "only for an error in the file itself", but valid CMYK JPEGs need it too and would be stored as failed.

**Fix:** When the first decoder refuses the file, because it is damaged or of a kind it doesn't take.

### F2 · lost

*Roadmap lines 66, 581, 1015*

**Problem:** The passes that make placeholders also read originals, and the gate on E: doesn't hold them back.

**Fix:** "E: waits for its next full read until the storage, the shared read and the list of facts are settled." It holds back background passes that read originals; thumbnails made for viewing go on.

### F3 · contradiction

*Roadmap lines 181, 820, 821*

**Problem:** `links_name` can't be dropped and its space used again when the migration makes a new file.

**Fix:** "it is not made in the new file (W10), which saves 6.4 GB".

### F4 · unclear

*Roadmap lines 283, 435, 904*

**Problem:** "Photo IDs" don't exist in RM8.

**Fix:** Link IDs for names, file IDs for what is in the picture; the server turns file IDs into entries.

### F5 · gap

*Roadmap lines 292, 298, 301*

**Problem:** Nothing feeds folder names into the search.

**Fix:** A second table of changed folders, beside that of the changed links.

### F6 · gap

*Roadmap line 294*

**Problem:** FTS5 is a build flag for all connections; how it stays off the others is not said.

**Fix:** The fork takes FTS5 out of the list that starts with every connection, and only the search file's opener starts it.

### F7 · gap

*Roadmap lines 272, 819*

**Problem:** RM29's key takes 4 GB only if keys are as short as names, and up to about 12 GB with a column too.

**Fix:** The key is in the index only, unless a measurement asks for a column. ICU4X's key length is measured first.

### F9 · gap

*Roadmap lines 846, 873*

**Problem:** Targets for a filing and for the start are named but don't exist in the plan.

**Fix:** Both are set before they are measured (M22).

### F10 · unclear

*Roadmap line 224*

**Problem:** A row is drawn 0.79 to 1.24 times the height asked.

**Fix:** "the row height asked for, times the screen's scale".

### F12 · gap

*Roadmap lines 245, 247, 863, 874*

**Problem:** F5 is in RM9 and not in stage 4, and whether it lets go of a rated photo isn't said.

**Fix:** "F5 opens the list again".

### F13 · gap

*Roadmap line 249*

**Problem:** The stored numbers grow with the clients.

**Fix:** B7.

## G. References, words and the cleanup

### G1 · unclear

*Roadmap lines 854, 1131, 1143*

**Problem:** `STARTUP_PLAN` numbers 6.2 twice.

**Fix:** "6.2 of 'Phase 6 as the order uses it' (changes are saved at once)" at all three places.

### G2 · unclear

*Roadmap lines 655, 678, 774, 781–783*

**Problem:** Bare numbers can be read as another plan's rows.

**Fix:** "`STARTUP_PLAN` 7.2" to 7.5; "`BOUNDED_MEMORY_PLAN` 2.2.7" and 3.1.8.

### G3 · unclear

*Roadmap lines 774, 779*

**Problem:** "The log is emptied" can be read as the edit log.

**Fix:** "SQLite's write-ahead log", with a row in the word table.

### G4 · wrong in part

*Roadmap line 168*

**Problem:** Not all rechecks every 30 s go with the lock.

**Fix:** Only those that wait for another instance's lease. The recheck of a removal kept for an unfinished write, and that after an error, stay.

### G6 · unclear

*Roadmap lines 754, 853*

**Problem:** Which part of `VALUE_PROVENANCE_PLAN` phase 7 is stage 4's.

**Fix:** "the rest of phase 7 (no automatic WRITE, enums, text from files), and its IDs where they cross to QML (L864)".

### G7 · gap

*Roadmap lines 756, 809, 939*

**Problem:** The plan lists of stages 2, 3 and 6 don't point to their rows of the memory plan.

**Fix:** The pointer of L642.

### G8 · unclear

*Roadmap lines 808, 1113*

**Problem:** W10 is named as an item of `CATALOG_SIZE_PLAN`, but it is an ID of `FIRST_IMPORT_FOLLOWUPS_PLAN`. The item there is A1.

**Fix:** "A1 (W10)" for the item of `CATALOG_SIZE_PLAN`.

### G9 · contradiction

*Roadmap lines 1129, 1147*

**Problem:** `folders.file_ref` is closed (Pre-2.6) and open (2.1.17); the schema has answered it.

**Fix:** Close 2.1.17 too.

### G10 · wrong

*Roadmap lines 1133, 1134, 1145*

**Problem:** "The journal's part of 8.6" and `detachable()` in 1.6.8 have no content after RM37 and RM39.

**Fix:** Strike both and keep the rest of the two rows.

### G11 · wrong

*Roadmap line 1138*

**Problem:** Row 2.3 goes to `OPEN_ITEMS`, though RM10a replaces it.

**Fix:** Closed by RM10a.

### G12 · contradiction

*Roadmap lines 645, 1109*

**Problem:** `VOLUME_OFFLINE_PLAN` 6.8 has two homes.

**Fix:** L1109 "6.8, the write states and the rows of J12 to stage 1".

### G13 · gap

*Roadmap line 1138*

**Problem:** The list of what is left of `STARTUP_PLAN` is not complete.

**Fix:** Name what is left of `STARTUP_PLAN`: the timing of 1.1, 1.2 and 2.2; the windowed looks of 1.3, 4.2 to 4.5 and 5.3; the two scenarios of 4.2; 5.4 and 5.5.

### G14 · lost

*Roadmap lines 1063, 1118, 1124*

**Problem:** `PLAN`'s decisions 3 (mirrors) and 4 (heavy crops) and the trimming of 6 are not under Later.

**Fix:** All three go to L1063's "Needs". L1118 and 1124 don't claim to be complete; the cleanup's step 1 is the safeguard.

### G15 · gap

*Roadmap line 1113*

**Problem:** `CATALOG_SIZE_PLAN` B5 has no home.

**Fix:** To `OPEN_ITEMS`, with A3 and A4.

### G16 · unclear

*Roadmap lines 1052, 1136*

**Problem:** The Alongside row for the memory plan is narrower than its rows.

**Fix:** "tests, lints and small rows".

### G17 · gap

*Roadmap lines 643, 939, 950, 1109*

**Problem:** "Use this disk" (`MOUNT_POINTS_PLAN` step 7) is in stage 6's work and not in its plans.

**Fix:** What is left of step 7 goes to stage 1 as part of "Locate" (A1).

### G18 · wrong

*Roadmap line 1110*

**Problem:** The lanes have at least 26 open rows, not 20.

**Fix:** "Their open rows:", without a figure.

### G19 · gap

*Roadmap line 1153*

**Problem:** When a plan under Alongside becomes live.

**Fix:** "when its stage, or its work under Alongside, starts".

### G20 · unclear

*Roadmap line 954*

**Problem:** "The other W rows, the other L rows" takes in rows done earlier.

**Fix:** "the W and L rows that no stage has named yet, but W9 (RM35)".

### G21 · unclear

*Roadmap lines 41, 366, 429, 481, 502, 536, 580, 651, 656, 664, 782, 916, 950*

**Problem:** Words used but not explained.

**Fix:** Rows in the word table for missing and "Locate" (A1), cut and crop, renumbered drive, verdict, lane, root, placeholder and image key. "Set aside" goes: indexes are "left out", and a file is "kept under another name". L536 "Before a new probe is allowed".

### G22 · unclear

*Roadmap lines 23, 914, 916, 917, 1108*

**Problem:** IDs without their file.

**Fix:** O27 and O4 are `WEB_CLIENT_TECH_DECISIONS`', RV-0532 and 0533 `CODEBASE_REVIEW_VALIDATION`'s, F-48 `REFACTOR_LEDGER`'s; RM14 stands under Hash and pair storage.

### G23 · gap

*Roadmap lines 883, 906*

**Problem:** What happens after the third restart, and at logon on Linux.

**Fix:** Added to the list in L906, with I4.

### G24 · wrong

**Problem:** `VIDEO_PLAYER` lines 39 and 910 say that the pinned FFmpeg must not be distributed because of libzvbi. The present build is made without it.

**Fix:** Correct both lines in the plan; L86 of the roadmap is right.

## H. Missing or changed statements

### H1 · wrong

*Roadmap lines 66, 670*

**Problem:** "Neither unreadable preferences nor `pg-driver` turns them on" reads as true today, but `pg-driver` turns every feature on.

**Fix:** That `pg-driver` obeys the settings (L670) is among the first changes of stage 1, with Q2. "Until then `pg-driver` runs no job on that catalog."

### H2 · lost

*Roadmap line 501*

**Problem:** RM12's table settles every known cause, but the principle behind it is no longer stated, so a cause added later has no rule.

**Fix:** Add RM12's principle, for causes added later: a retry waits for its cause to be gone, and a timer is only the fallback.

### H5 · wrong

*Roadmap lines 559, 564*

**Problem:** "GPU decoders" reads as all of them, and the equal pixels as proven.

**Fix:** L559 says "the GPU decoders measured". L564 says that no such test exists yet: equal pixels were seen with another build of libjpeg-turbo, not with the app's own and not on Linux.

### H6 · lost

*Roadmap lines 591–593, 700*

**Problem:** RM25's list can be taken for a whitelist, and what plays today beyond it would stop.

**Fix:** "It is what both builds must play, and no whitelist refuses the rest."

### H7 · gap

*Roadmap line 207*

**Problem:** The second disk has no default.

**Fix:** The app proposes a folder on the other physical disk with the most room (E: on the user's computer). Another partition of the catalog's own disk is no second disk, since both fail together; the app says so when one is chosen. Q8 on knowing it again.

### H8 · contradiction

*Roadmap lines 198, 644*

**Problem:** `LIBRARY_FEATURES_PLAN` 10.1, listed for stage 1, says that a backup is a copy of the catalog and restores by swapping it.

**Fix:** "and not a copy of the catalog" at L198.

### H10 · gap · data

*Roadmap line 432*

**Problem:** "Only where the match is certain" has no meaning given. The same folder and name is not enough: a photo parted by the old rule looks like one that was deleted and later replaced.

**Fix:** Rows parted earlier are never joined by themselves. The old one is in the list of missing photos, and the user joins the two with "Locate" (A1), for a whole folder at its own place in one go.

### H12 · lost

*Roadmap line 633*

**Problem:** Earlier spikes of the player passed, so RM42's test can be taken for done.

**Fix:** Say that the spikes that passed decoded in the player's own process and don't count as RM42's test.

### H14 · gap

*Roadmap line 157*

**Problem:** The present lock files could be taken for the new one.

**Fix:** "The lock is a new file. Neither `.live`, which every connection holds shared, nor `window.lock`, which lets the app go on when it can't be taken, can serve. `.live` is held beside it only to keep out builds from before the lock" (B31).

### H15 · gap

*Roadmap line 525*

**Problem:** Why a drive has two limits is not said, so one could be dropped.

**Fix:** "20 of the last 1,000 stops a drive that fails often. 1,000 in all stops one that fails 1 file in 200, which the first limit misses."

### H16 · lost

*Roadmap lines 5–6*

**Problem:** Nothing says whose decisions the rules are, so a builder could change one.

**Fix:** "The rules RM1 to RM44 are the owner's decisions; only the owner changes them."

### H17 · gap

**Problem:** A reader can take a rule for what the app does today, and be harmed until stage 1 is built.

**Fix:** O5's sentence, and beside it a short list, "Until stage 1 is built": `pg-driver` turns the detections on (H1); the image search sends the photo's position (Q2); removing a library folder also gives up the changes not yet written into its files, and its question doesn't say so (A46); a second cut can destroy the leftover of a failed one (C27).

### H19 · lost

*Roadmap lines 6, 301, 809*

**Problem:** L809 can be read as asking for two feeds of the search file, the plan's own and RM13's. That no plan has been corrected yet is said only far down (L1085).

**Fix:** L809 "its 7.16, fed as RM13 says and not by its own change feed"; L6 "None of the plans is corrected yet."

### H20 · wrong

*Roadmap line 356*

**Problem:** "Every move" is wider than the test.

**Fix:** I9.

### H23 · wrong

*Roadmap lines 199, 258*

**Problem:** The 100 MB for a backup doesn't say that it comes from made-up data. "The scrollbar is approximate" would refuse an exact one, which the plan allows.

**Fix:** The 100 MB is "by a made-up backup"; the scrollbar "may be" approximate.

### H25 · wrong · today

*Roadmap lines 701, 711*

**Problem:** Nine findings are refused "since the app has no memory caps", which any future cap would undo. Two defects behind them are real and need no cap.

**Fix:** "refused by the owner's rule: the app has no memory caps; what it keeps must not grow with the library", stated under Rules. Not refused, and done in stage 1:

- SEC-014: `read_keep_times` (`crates/platform/src/file.rs`) takes memory for a whole file in a way that ends the app when there is not enough. It must be an error.
- SEC-058, 061 and 121: the image search keeps the whole file of every result in memory while the search is shown (`crates/app/src/yandex/images.rs`), up to 100 MiB each. The files go to disk; only the grid's pictures stay in memory.

### H27 · contradiction

*Roadmap lines 41, 215, 737*

**Problem:** "All of the user's data" is restored includes waiting writes, which RM20 doesn't queue.

**Fix:** L737 "with every rating, verdict and mark, and the turns that RM20 allows (B10)".

### H28 · lost

*Roadmap line 1118*

**Problem:** The shared decode also changes two owner decisions in `PLAN` (thumbnails 2026-10-30, borders 2026-11-01).

**Fix:** L1118 says so, once the owner confirms the shared decode (L949).

### H29 · wrong

*Roadmap line 979*

**Problem:** Rows 1.10 and 1.11 of `NTFS_MFT_SCAN_PLAN` wrongly say "built".

**Fix:** Correct them in the plan.

### H31 · gap

*Roadmap lines 308–312, 951*

**Problem:** RM44 changes only Linux's list of file systems, but ext2 and ext3 share ext4's number.

**Fix:** Test the type's name in `/proc/self/mountinfo`. The exception for the tests, which run on overlayfs, needs a stated switch.

### H32 · unclear

*Roadmap lines 258, 830*

**Problem:** A filtered list's file is by the letter forbidden by RM11.

**Fix:** L258 "no list is saved to disk, except the few matches of a narrow filter, for as long as its view is open (stage 3)".

### H35 · lost

*Roadmap lines 107, 1043–1044*

**Problem:** One fuzz run stands in two places, in RM40 and in a plan, and nothing says that they are the same.

**Fix:** "`VALUE_PROVENANCE_PLAN` phase 8's fuzz run is RM40's weekly one", so it isn't built twice.

### H37 · unclear

*Roadmap lines 548, 1109*

**Problem:** "As many helpers as decoding threads" means nothing once the decoding has moved into the helpers. L1109 doesn't say that a decision of `MOUNT_POINTS_PLAN`, which refuses cloud folders, no longer holds.

**Fix:** The helpers are as many "as the app has decoding threads before this change"; decision 8 of `MOUNT_POINTS_PLAN` (cloud folders) is replaced by RM16.

## I. Facts about Windows, NTFS, cloud files, libraries and formats

### I1 · gap

*Roadmap lines 397, 400, 708*

**Problem:** The test for an online-only file can miss one as written: Windows may hide placeholders from a process, `RECALL_ON_OPEN` shows only in listings, and opening may already download. The same bit is `FILE_ATTRIBUTE_EA`, so a local photo with extended attributes might look online-only.

**Fix:** Every process that lists or opens exposes placeholders. The mark comes from the listing. The opener lists that one name again, then opens it and checks `OFFLINE` and `RECALL_ON_DATA_ACCESS`. The probe of L708 covers a file with extended attributes.

### I2 · gap

*Roadmap lines 398, 708*

**Problem:** Listing a cloud folder can make the provider fetch names, so it can wait long, or seem to succeed with only part of them. A listing that fails is already covered (L514).

**Fix:** After a listing that may be partial nothing is marked missing, and the probe finds out how to tell.

### I3 · unclear

*Roadmap lines 404–405*

**Problem:** "Piece by piece" and the cancel are stated before the probe of L709 has shown them. With some providers an ordinary read fetches the whole file; for a download by pieces no document says it.

**Fix:** "where the provider allows it"; the cancel closes the file.

### I4 · gap

*Roadmap line 883*

**Problem:** The logon task's defaults stop the server after 72 hours and on battery, and give it low priority.

**Fix:** No time limit, both battery settings off, priority 4. Its restart needs a test with a kill and with a panic.

### I5 · gap · data

*Roadmap lines 666, 906, 932*

**Problem:** A server without a window gets about 5 s at the end of the session, can't ask for more, and isn't told at all unless it has a hidden top-level window.

**Fix:** Stage 5's design gives it one, and every accepted edit is on disk before that.

### I6 · wrong

*Roadmap lines 340, 1007*

**Problem:** That a larger journal keeps its ID isn't documented, and the size set may not be the size asked for.

**Fix:** The size is read back. L1007 "a larger one loses no change, whether or not its ID stays"; a new ID is taken over after the old journal is read to its end.

### I7 · wrong

*Roadmap lines 335, 337*

**Problem:** The causes of a gap leave out a journal that was deleted, made again or is being deleted.

**Fix:** Add them. A larger one is offered only when the position was overwritten; "being deleted" waits.

### I9 · wrong

*Roadmap line 356*

**Problem:** The journal reports a rename as two records too, so that isn't the reason against the change notification.

**Fix:** A full buffer is thrown away, and it says nothing of the time the server was stopped. "It reported each kind of move tested as two operations."

### I10 · gap · data

*Roadmap lines 378, 400, 796*

**Problem:** Two names that differ by case can also stand in an ordinary folder, where a path opens only one of them; viewing and import then read the wrong file.

**Fix:** The one opener of originals compares the opened file's reference, for reads too, and else opens by reference.

### I11 · unclear

*Roadmap line 382*

**Problem:** NTFS's order in a listing is usual, not guaranteed.

**Fix:** The scan checks it.

### I13 · gap

*Roadmap line 624*

**Problem:** Whether a file goes to the Recycle Bin also depends on its size and the bin's settings, the server has no window for the question, and Linux isn't named.

**Fix:** The move to the bin is asked for so that it fails rather than deletes for good; the window then asks, and the server never decides that by itself. On Linux it is the desktop's trash. Test a file larger than the bin.

### I14 · gap

*Roadmap line 553*

**Problem:** "No network" needs an AppContainer on Windows, and Linux isn't named.

**Fix:** An AppContainer with no capability on Windows; on Linux seccomp and Landlock, or a namespace of its own. Test FFmpeg's DLLs and GPU decoding inside it.

### I15 · gap

*Roadmap line 406*

**Problem:** Downloads and removals of local copies may leave journal records and must not count as changed photos.

**Fix:** Size and date are compared first, then the attributes are read again, not the content. **Needs a test** with a real cloud folder: which records a download leaves is documented nowhere.

### I16 · gap

*Roadmap line 536*

**Problem:** Cancelling a stuck probe must not reach other work of its thread, and the text doesn't say how that is made sure.

**Fix:** Each probe has a thread of its own.

### I17 · gap

*Roadmap lines 157–167*

**Problem:** The rules of the lock leave out a holder that has just crashed and one that hangs in a read. That Windows and WSL don't see each other's locks is stated as a fact, but was never tested.

**Fix:** A refused lock is tried again for a few seconds, as a crashed holder's is freed late; a holder in a hung read keeps it; that WSL doesn't see it is assumed, and stage 1 tries it.

### I18 · wrong

*Roadmap line 595*

**Problem:** H.263 is in the static build, through other decoders.

**Fix:** Strike it; name it on RM25's list only if the recipe enables it by name.

### I19 · contradiction

*Roadmap lines 271–274*

**Problem:** Names other than by case can share a sort key too (`1` and `01`, two forms of `é`).

**Fix:** E16; the key is built level by level.

### I20 · gap

*Roadmap lines 295–297*

**Problem:** FTS5's trigrams find nothing for fewer than three characters, and L296 has a rule for one only.

**Fix:** For two, the way of `BOUNDED_MEMORY_PLAN` 7.16.

### I21 · gap

*Roadmap lines 594, 600*

**Problem:** AV1 on the GPU needs FFmpeg's own decoder beside dav1d, and the static build has neither.

**Fix:** It gets both.

### I22 · gap

*Roadmap line 636*

**Problem:** Dolby Vision profile 5 is not the only one without a usable base layer.

**Fix:** Add AV1's 10.0.

### I23 · gap

*Roadmap lines 671–672*

**Problem:** What "the colour profile" is by format isn't said.

**Fix:** A JPEG's Adobe marker and EXIF colour space and a PNG's colour chunks are kept; BMP needs the app's own code; a TIFF is sent as a JPEG (C12). The test compares colours, not only pixels.

### I24 · unclear

*Roadmap line 698*

**Problem:** Qt 6.12.0 does read the variable.

**Fix:** Drop "once Qt's source shows it". Its value must not contain `file` nor be empty, and the app hands over an open device.

### I25 · unclear

*Roadmap line 695*

**Problem:** The text says that the old file can be attached read-only by its plain path, but not what makes that so. The reason stands only in the fix list, which is to be deleted.

**Fix:** Add one clause: a plain-path attach is read-only only with `ENABLE_ATTACH_WRITE` off, and URIs are off in the opener.

### I26 · gap

*Roadmap lines 86, 1062*

**Problem:** How the Visual C++ runtime reaches the user: its DLLs may not be shipped with a program under the GPL.

**Fix:** L1062: the app's installer runs Microsoft's own, and the DLLs are not in the package.

### I27 · unclear

*Roadmap lines 559, 564*

**Problem:** A progressive JPEG with missing scans is smoothed, so its lossless copy differs.

**Fix:** One clause; no test of equal hashes uses such a file.

## J. Work without a home, or in two stages

### J1 · unclear

*Roadmap lines 759, 938, 975*

**Problem:** The scan tables NTFS 1.15 and 1.16 are named by stage 7's whole plan, though stage 2 builds them.

**Fix:** Name both in stage 2; stage 7 takes "what stages 1, 2, 3 and 6 leave".

### J2 · contradiction

*Roadmap line 794*

**Problem:** Stage 2 promises new files on screen during a scan; telling the window is stage 7.

**Fix:** "is in the list when its folder is opened again".

### J3 · contradiction

*Roadmap lines 643, 774*

**Problem:** Stage 1 takes the whole Shutdown section, whose steps need stage 2's threads.

**Fix:** Stage 1 takes "Closing the window" and "The operating system ending the session", on today's worker; stage 2 the steps.

### J4 · unclear

*Roadmap line 1045*

**Problem:** The check of phase 7 of `SENTRY_PLAN` on a real dump waits for stage 5, and the plan's own order of phases doesn't hold.

**Fix:** Say both.

### J5 · unclear

*Roadmap lines 754, 853*

**Problem:** `IMAGE_SIZE_PLAN`'s type changes in stage 2 and its readers in stage 4.

**Fix:** One marked place turns "unknown" into the present layout's square until stage 4.

### J6 · gap · data

*Roadmap lines 362–364*

**Problem:** A deleted folder is never finished, so its photos are never marked missing.

**Fix:** At the end of a complete scan a known folder neither finished nor skipped, and under no skipped one, is gone. The test covers a folder deleted or moved, with folders inside.

### J7 · contradiction

*Roadmap lines 371, 944, 954, 1051*

**Problem:** The listing file's size is measured with L3 and O10, which come later.

**Fix:** Both come first in stage 6, step 1.

### J8 · gap

*Roadmap line 1051*

**Problem:** Some G and O rows are of use only before a stage.

**Fix:** O8 and O13 are built for the listing file, with L2; O2, O11, O14 and O27 with G1 in stage 2, step 6.

### J9 · wrong

*Roadmap line 1158*

**Problem:** "Open questions: None" is not so.

**Fix:** This table:

| Question to the owner | Waits | Leaning |
|---|---|---|
| Whether the app checks the catalog at each start | Stage 1 | No, since reading 48 GB holds the start up: after a crash, and when asked, in the background |
| Gaps (c) and (d) of the rule for one journal read per volume (`NTFS_MFT_SCAN_PLAN` line 130) | Stage 2's scan design | None until they are written down |
| How long the first pictures may take after a cold start (M22) | Stage 5 | 3 s, once measured |
| Whether the server uses Windows notifications (R21) | Stage 5's design | Only when all work has stopped or no backup succeeds |
| What counts as news (D1 of `NOTIFICATIONS_PLAN`) | Stage 5's design | A new cause, not a number that grows (R1) |
| One program or two (K14) | Stage 5's design | One, started in two ways, so window and server always have one version |
| Which share of the drive and processor background work may take while the window is in use (M22) | Stage 6 | A quarter of each, and all of it again 10 s after the last input |
| Whether L3 may time cold listings on E: (K8) | Stage 6 | No: on another hard disk |
| Whether the full MFT read of E: may be run, a raw read of the drive | Stage 7 | Yes, after the helper's review; it only reads |
| O1, O2, O3 and O7 of `SENTRY_PLAN` | Alongside; O7 before the dependency is added | As the plan recommends |

The focus keys, the reference pictures and the look of a missing thumbnail go to `OPEN_ITEMS`.

### J10 · gap

*Roadmap lines 102, 753, 785*

**Problem:** The messages between window and catalog, and parts 4 to 6 of `GUI_THREAD_PLAN`, have no step in stage 2.

**Fix:** A new step 10: the messages, an edit not yet stored shown as waiting, the file work still on the window's thread moved off it, a blocking call from that thread refused, each with a test. The plan is rewritten before step 5.

### J11 · gap

*Roadmap line 811*

**Problem:** The Linux check of `GRID_LOAD_PLAN` (R6) has no home; what is left is a cold measurement.

**Fix:** To `OPEN_ITEMS`.

### J12 · gap

**Problem:** Smaller rows without a home, or with one in `OPEN_ITEMS` where a stage changes the same code.

**Fix:**

- the folder dialog's start folder, "Not planned anywhere" of `IMAGE_SIZE_PLAN`, and the handler that held the window for 823 ms: to `OPEN_ITEMS`;
- `FOCUS_LEDGER` 5.3.5: stage 6, step 4;
- `VOLUME_OFFLINE_PLAN` 4.8, 10.11 and 13.12: stage 1, which changes the same code;
- phase 9 of `VALUE_PROVENANCE_PLAN`: for each phase, with its stage;
- error reports: "from every process, the helpers included" (L908);
- the elevated helper lies in a folder the user can write to: L1062 needs an installer that puts it in one only an administrator can.

### J13 · unclear

*Roadmap line 321*

**Problem:** By the letter the MFT is read also for a small folder, about 8 minutes on E:, and the first scan isn't named.

**Fix (owner's decision):** The MFT is read where it is quicker, decided from known counts (the folders to scan against the files on the drive), not from an estimate of time. Both must give the same result (K1). This holds for the first scan too, and the folders of one drive share one read.

### J14 · contradiction

**Problem:** Rows that two stages take.

**Fix:**

- `TYPE_MISMATCH_VALIDATION` 1 (L755): whole in stage 4, which replaces the saved last photo;
- `LIVE_SCAN_VIEW_PLAN` 8, 9 and 10 (L976): in stage 4, as far as they are page reads, the tree and the counts;
- `VALUE_PROVENANCE_PLAN` 0 (L107, 754): the fuzz targets that decode whole pictures in stage 1, the rest in stage 2;
- its phase 2 (L581, 754): the time zone from the file is the shared read's, in stage 6;
- its phase 7: G6;
- `CATALOG_SIZE_PLAN` D1 (L764, 808): its order in stage 3; its rule for names that differ by case is replaced by RM30;
- `IMPORT_FAILURES_PLAN` 5.1: in stage 2 only, so L938 says "but 5.1";
- `NTFS_MFT_SCAN_PLAN` 1.12d and 1.13: dropped, they are `VOLUME_OFFLINE_PLAN`'s; 2.1 and 10.3b: stage 6, step 1.

### J15 · gap

**Problem:** Rows that a rule closes without the roadmap saying so.

**Fix:** A second list of closed rows after L1148:

- `LIVE_SCAN_VIEW_PLAN` 2, its tests for a possible match included (L755), and 3: A1;
- `NTFS_MFT_SCAN_PLAN` O3 and the verification walk: RM18 and RM38; 4.3: RM39; 6.4: done;
- `FIRST_IMPORT_FOLLOWUPS_PLAN` C1, C11 and C13 for other processes: RM7; R2's interim: stage 6;
- `GRID_LOAD_PLAN` R4, R5 and R8: RM11 and stage 4;
- `IMPORT_FAILURES_PLAN` 5.6: RM44, RM12 and RM36;
- `VOLUME_OFFLINE_PLAN` Q1 and 7.8: RM44; 8.6 and 8.7: stage 4;
- `PAGED_GRID_PLAN`'s two instances and big folder moves: RM7 and RM6;
- `TYPE_MISMATCH_VALIDATION` 3: no memory caps;
- `VALUE_PROVENANCE_PLAN` 8's fuzz run: RM40;
- `QT_SENTINEL_SWEEP`'s order against 7.9: RM11.

NTFS 3.16 contradicts L317 and is only offered (E3).

## K. Owner's decisions contradicted or left unclear

### K1 · contradiction

*Roadmap line 1006*

**Problem:** The MFT read and a walk don't give the same sizes and times where a listing is stale, by the owner's decision of 2026-12-02.

**Fix:** Equal in files, links, folders, failed and skipped folders, by file reference; sizes and times differ only where the listing is stale.

### K2 · contradiction

*Roadmap line 374*

**Problem:** Leaving the indexes out also holds for a first import that goes on after a stop (D7, built).

**Fix:** "needs an empty catalog, or a first scan that goes on after a stop and whose files are the catalog's only ones".

### K3 · gap

*Roadmap line 551*

**Problem:** What starts the job again after "the app has a problem" isn't said.

**Fix:** "It goes on when the user asks, or with a new version of the app."

### K4 · unclear

*Roadmap lines 535, 1110*

**Problem:** The lanes' decisions move to a reference document, and nothing says that RM36 has changed three of them.

**Fix:** L1110 says that RM36 changes D-L2, D-L4 and D-L12 of `LANE_FORMATION_PLAN`.

### K5 · unclear

*Roadmap lines 509, 1110*

**Problem:** The same move would carry over a decision that RM12 has replaced.

**Fix:** L1110 says that RM12 replaces D23 of `LANE_TOTALS_PLAN`.

### K6 · wrong

*Roadmap line 1111*

**Problem:** `IMPORT_TRACING_PLAN`'s decisions are Q1 to Q9; D-1 to D-11 are defects.

**Fix:** Move Q1 to Q9, and what the code cites of D-1 to D-11.

### K7 · gap

*Roadmap line 766*

**Problem:** When a resume is refused doesn't name other access rights, which the plan has decided.

**Fix:** "(another drive or library folder, other access rights, another build's scan version; for the journal pass also another journal or a lost position)".

### K8 · contradiction

*Roadmap lines 371, 954*

**Problem:** L3 needs up to 12 cold runs on E:, with E: dismounted before each, against the owner's decision not to time cold walks.

**Fix:** A question for stage 6 (J9).

### K9 · unclear

*Roadmap line 772*

**Problem:** "Never worded text" could drop what Windows, ExifTool or FFmpeg said, which the owner keeps.

**Fix:** "What they said is kept as recorded, as a value beside the code."

### K10 · unclear

*Roadmap line 1080*

**Problem:** The row names only RM31, though RM32 changes the study behind it too.

**Fix:** "(RM31, RM32)": `GPU_BATCH_FEASIBILITY`'s scaled hashing is replaced too.

### K11 · contradiction

*Roadmap lines 252, 914*

**Problem:** "Versioned edits" are listed as kept, but RM9 changes them.

**Fix:** Moved to "Changed": "edits that name the value they replace, and turns that are added (RM9)".

### K12 · unclear

*Roadmap line 1049*

**Problem:** `NIGHTLY_AND_BUILD_FLAGS_PLAN` D1 rests on one processor only, which RM41 ends.

**Fix:** "a flag that needs a newer processor is chosen again with the oldest one supported (Later)".

### K13 · unclear

*Roadmap line 113*

**Problem:** RM35 reads as if triggers kept stage 3's counts during an import, against G4 and G11 of `PAGED_GRID_PLAN`.

**Fix:** The filing adds the counts, "and a trigger only when a filed photo changes or goes".

### K14 · unclear

*Roadmap line 893*

**Problem:** The choice between one program and two is left open without naming the owner's earlier decision for one.

**Fix:** "One program or two. One so far: `gallery serve` in `WEB_CLIENT`, and the decision of 2026-10-30 in `PLAN`; two only if the owner agrees." It belongs to stage 5's design.

### K15 · gap

*Roadmap lines 395, 401*

**Problem:** The text says only "a badge", and the app already has a cloud badge that means something else.

**Fix:** The online-only photo has "a badge of its own, not the cloud with a slash of a drive that is away".

### K16 · unclear

*Roadmap lines 898, 914*

**Problem:** "Keep-awake, off by default": only the permanent setting is off.

**Fix:** The computer is kept awake during batch work, "with a permanent setting, off by default".

### K17 · gap

*Roadmap line 237*

**Problem:** What the session's last photo is known by leaves out the creation time.

**Fix:** The session's last photo is known by "its place, and the file's identity and creation time".

## L. Figures

### L1 · wrong

*Roadmap line 1018*

**Problem:** The final size of the catalog leaves out RM29's key, RM33's details and the sort tables, and counts B2 and B3 as certain.

**Fix:** One sentence for all places: about 93 to 111 GB, calculated; without B2 and B3 16.5 GB more.

### L2 · wrong

*Roadmap line 862*

**Problem:** "At present 120 s" was one query outside the app, stopped at a cap, on 2026-12-01.

**Fix:** Say so.

### L3 · wrong

*Roadmap line 711*

**Problem:** The 95 count defects without duplicates, the "nine" with them; the nine are six defects.

**Fix:** Count both alike.

### L4 · unclear

*Roadmap line 579*

**Problem:** "50 GiB" reads as a fixed limit, and "5% of the library" as true at any height of the thumbnails.

**Fix:** The cache's limit is 5% of the drive, between 1 and 50 GiB, so 50 GiB here; the 5% of the library holds at the default height only.

### L5 · unclear

*Roadmap lines 58, 287, 1063*

**Problem:** The embeddings are 226 GB in one place and 225 in the other, and calculated figures aren't marked.

**Fix:** 226 GB in both; "calculated" beside it and beside the 7.8 GB.

## M. "Done when": tests that are wrong, or prove nothing

### M1 · contradiction

*Roadmap lines 190, 848, 970, 1029*

**Problem:** The user's catalog is converted only when a stage is finished, but stages 3 and 6 and the hash storage are finished only after work on that catalog.

**Fix:** Those points are marked "after the conversion", and L190 names the hash storage too, which is no stage.

### M2 · contradiction

*Roadmap lines 52, 948, 1016, 1029*

**Problem:** The hash storage and stage 6 wait for each other.

**Fix:** Stage 6 waits until the storage is built and its tests on made-up data pass. The run over E: is the last point of both.

### M3 · contradiction · data

*Roadmap lines 428–429, 488, 720–722, 733*

**Problem:** The test wants one row "with the old data" for a photo saved over, while RM19 drops its turns and L733 asks that no turn is lost.

**Fix:** Each photo has one row, with the new rating and the old verdict and fix mark. The one on the renumbered drive keeps its turn once the drive is located (A37). For the one saved over with another picture, a turn that waits is not made and the user is asked (A24).

### M4 · wrong

*Roadmap lines 870–872, 963*

**Problem:** "The same" counts for 10,000 and 10 million can't be equal.

**Fix:** A limit written in the test, from the window's and the rows' height. L963 also says "the process that owns the catalog".

### M5 · unclear

*Roadmap line 793*

**Problem:** A measured time that "does not grow".

**Fix:** "no transaction passes its bound in rows; 99% stay in their bound in time".

### M6 · contradiction

*Roadmap lines 834, 847*

**Problem:** "Shown" in stage 3, while the app doesn't use the pages yet; "rare" has no number.

**Fix:** "given". The number is the point where RM13 changes from the index to sifting, once measured. Say whether the first read is from the drive.

### M7 · contradiction

*Roadmap lines 992, 997, 998*

**Problem:** Tests without a journal stand under "with an active journal".

**Fix:** "unless a point says otherwise".

### M8 · contradiction

*Roadmap lines 658–659, 733*

**Problem:** A write that failed on a locked file is tried again "at the latest at the next start", which can be weeks away once the server runs for weeks.

**Fix:** The rule changes, not the test: a held file waits as in RM12, a read-only one counts as "access refused".

### M9 · unclear

*Roadmap lines 688, 742*

**Problem:** The test wants a row with a foreign temp path "refused", but by the rule its folder is ignored and the write is made.

**Fix:** A row with a bad name is refused by every writer and deleter and reported. One with a foreign temp path makes nothing outside its photo's folder be opened, written or deleted.

### M10 · wrong

*Roadmap lines 594, 743*

**Problem:** No encoder exists for WMV3, VC-1, Sorenson 3, MS-MPEG-4 v1 and WMA Pro, Lossless and Voice, and CI has only the shared build.

**Fix:** Samples for those are kept files that may be redistributed, never the user's. RM25's list names versions, not only families. "With its sound" counts the sound the player hands over. CI builds the static one too (N3).

### M11 · gap

*Roadmap line 1033*

**Problem:** "No more than before" needs a figure taken before, and the grid may not exist yet.

**Fix:** The same made-up catalog with and without hashes.

### M12 · gap · data

*Roadmap line 717*

**Problem:** The kill test passes if the rating or cut is forgotten.

**Fix:** "what was asked is made exactly once, still waits, or its refusal is told". For cropped copies: no part of a file is left, and the result says which copies were not made. Needs C8.

### M13 · gap · data

*Roadmap lines 926–927*

**Problem:** The same for the server: accepted edits that are lost but reported pass.

**Fix:** An answered edit is stored; only one that was never answered may be reported as not done.

### M14 · gap · data

*Roadmap line 800*

**Problem:** Refusing every entry of the edit log passes.

**Fix:** Each is applied, a turn once, and refused only for a stated cause: the photo is gone, its catalog or version no longer matches, or another client changed the value meanwhile. Each refusal is told.

### M15 · gap

*Roadmap line 845*

**Problem:** Making the search file again after every stop passes.

**Fix:** Made again only for another catalog ID, another key version, or a mark above the catalog's (B12, B17).

### M16 · gap · data

*Roadmap line 736*

**Problem:** "Every rating it can read" can't fail.

**Fix:** The test damages known pages, leaf and inner, of `files`, `links` and the rating tables, and knows what was on them. Every rating, verdict, mark and turn whose own row can be read is kept, if need be at a missing photo (C21), and the rest is listed.

### M17 · contradiction

*Roadmap lines 251, 930*

**Problem:** Last-write-wins passes the test that RM9 forbids.

**Fix:** The second edit is not stored; its user sees both values and chooses, and then both clients show the chosen one. Two turns are added. "A kept notice", since a passing one may be lost (L248).

### M18 · gap

*Roadmap lines 547, 553, 728*

**Problem:** The helper test covers the import only.

**Fix:** Every use of L547 is tested; the rights are Q3.

### M19 · gap · data

*Roadmap lines 202–205, 217, 737–741*

**Problem:** Backups' numbers, the reading back, the warning, and that jobs go on by themselves have no test.

**Fix:** Add them; the test changes some data each day, since an equal backup is dropped.

### M20 · gap

*Roadmap line 960*

**Problem:** "Opened once" passes with three decodes.

**Fix:** Opened once and decoded once; twice for a JPEG that goes to the second decoder.

### M21 · gap

*Roadmap line 872*

**Problem:** The list of what still grows names no place, and a short list passes.

**Fix:** It stands in `BOUNDED_MEMORY_PLAN` and is checked against heap profiles at 1 and 10 million photos.

### M22 · gap

**Problem:** Targets that are not stated or can't fail.

**Fix:**

- L790: a made-up library on a hard disk, with a catalog of the user's size;
- L803: 5 s after the window has gone (D7);
- L846: a turn of the filing keeps to its bound; the file cache is emptied first (`tools/purge.ps1`, elevated);
- L862: the filter counts meet the target written for them;
- L873: names `PAGED_GRID_PLAN` and `STARTUP_PLAN` for its targets; the first pictures need a figure (J9);
- L962: the share of drive and processor needs a figure (J9);
- L969: measured and written before item 1 begins, and accepted by the owner;
- L994: 5 s, marked as a test's target;
- L1034: compared object by object with the estimate of L1.

### M23 · gap

**Problem:** Test tools that the tests need and no stage builds in time.

**Fix:** A table of tools, each with its first stage:

| Tool | Stage |
|---|---|
| A kill at a named step, in a child process, for each step of a write, migration, removal, scan batch and the search file | 1 |
| One fake drive for the walk and the passes: goes away and returns, changes its serial, gives a chosen error, hangs, holds a file, reports its file system and room | 1 |
| A clock that the test sets | 1 |
| The made-up catalog, one folder of 1 million photos included (D14) | Before the first conversion |
| A folder on NTFS that tells case apart | 2 |
| A scratch volume on a virtual disk that only a test can make the app accept, and a recipe that runs the elevated tests | 2 |
| A second client without a window | 5 |

### M24 · gap

*Roadmap line 959*

**Problem:** RM12's table also needs a forced decoder, a full disk and a failed worker.

**Fix:** Add them, and one more run of each row with a restart in the middle, with the same tries and due time.

### M25 · unclear

*Roadmap lines 966, 999*

**Problem:** "The right data" is not stated, and the cases test guesses that are gone (A1).

**Fix:** A table of results in the plan, before the code, for each step of A4 and each point of "Locate". Among them: a folder moved to another drive, located before and after its new place was imported; one with files that differ; a photo rated at both places; an identical copy, which gets nothing by itself.

### M26 · gap

*Roadmap line 745*

**Problem:** How a test gets an online-only file.

**Fix:** The fake drive marks files, and the test makes real placeholders through Windows' Cloud Filter interface. Whether that works in CI needs a try.

### M27 · gap

*Roadmap lines 925, 931, 932, 1005*

**Problem:** What is done by hand, elevated or with a second account isn't said.

**Fix:** Say it: a real logon and the end of the session by hand; another Windows user made and removed by an elevated test; the consent window by hand.

### M28 · unclear

**Problem:** Smaller faults of the tests.

**Fix:**

- L722 lists the ways programs save: in place; a temp renamed over it; `ReplaceFile`; a backup by renaming; deleted and written again; each with the creation time kept and changed;
- L789: the opener gives a connection that can write only to the writer, the checkpointer and the preparation, and a write on any other fails;
- L801: its own caller gets the error, with nothing of it stored;
- L802: with a write held for 60 s by the test;
- L923–924: the workspace crates it may depend on are listed in `tools/crate-layers.txt`, and indirect dependencies are checked too.

### M29 · gap · data

**Problem:** Work that no test covers.

**Fix:** Stage 1: a write whose temp name is taken by a file or a link touches neither; two rows parted earlier are listed and joined only by the user (H10); the end of the session (L666); declared sizes (L701); text direction (L704). Stages 4 and 6 are in C25.

## N. Open rows of ledgers and reference documents

### N1 · gap · data

*Roadmap lines 232, 402, 744*

**Problem:** The thumbnails of online-only photos are also lost when the cache starts over: another layout, schema, picture version or catalog ID, or a damaged cache.

**Fix:** They are carried over, and the test covers it.

### N2 · gap · data · today

*Roadmap lines 511, 948*

**Problem:** A file that has grown since its scan, but is quiet while it is read, is stored as if it were the scanned one.

**Fix:** Size and time are asked from the open file before and after the read. If those two differ, it waits (L509). If they agree but the scan's are older, the open file's are stored together with the result.

### N3 · gap

*Roadmap lines 743, 600, 1062*

**Problem:** Stage 1's test needs a static `gallery.exe`, which was never linked from the present sources and is planned for the release.

**Fix (owner's decision):** The static app plays videos in stage 1. After that it is built and tested automatically whenever Qt, FFmpeg or the video player changes, and at every release. The static build moves there from Later.

### N4 · contradiction

*Roadmap lines 1093, 1107*

**Problem:** Questions that stage 2's design must answer are sent to `OPEN_ITEMS`; still open are the window's writes thread and `Settling`.

**Fix:** L1107 "those on stage 2 go to its design".

## O. Language

### O1 · unclear

*Roadmap lines 231, 348, 368, 380, 381, 389, 439, 445*

**Problem:** "ID" is the drive's in one sentence and the catalog's in the next.

**Fix:** "file reference" for the drive's number, as in L229, with a row for each in the word table. It goes in before the other changes.

### O4 · unclear

*Roadmap line 262*

**Problem:** "Saved at once" can mean all together or right away.

**Fix:** "saved right away, without waiting for a list".

### O5 · unclear

**Problem:** Rules. Nothing says whether a present-tense sentence is built.

**Fix:** After L17: "The rules say what holds when their stage is built; the State column says what is built." L624 loses "(to build)", L594 gets "at present".

### O6 · unclear

*Roadmap line 201*

**Problem:** "Or at the next start" and "where the catalog can be read" have two readings.

**Fix:** A daily backup that was missed is made at the next start. Only a repair goes on without a backup (B11); before a restore an unreadable catalog is copied aside as a file.

### O7 · unclear

*Roadmap lines 259–261*

**Problem:** "Copied into its plan first" can be read as already done, and "7.9" doesn't say which plan it belongs to.

**Fix:** "is copied into `PAGED_GRID_PLAN` first" is still to do; "7.9" names its plan.

### O8 · gap · data

*Roadmap lines 317, 362, 369, 419, 615, 989*

**Problem:** "Full scan", "complete scan" and "full rescan" aren't defined; read wrongly, files are marked missing too early.

**Fix:** "Complete scan: a scan of one library folder walked to its end, stopped and continued or not. A drive is scanned completely when each of its library folders is. Full scan: a complete scan that was not continued after a stop."

### O9 · unclear

*Roadmap lines 198, 228, 235, 501*

**Problem:** "Place" is a sort position and a path.

**Fix:** "volume and path" where a backup or a library folder is meant.

### O10 · unclear

**Problem:** Sentences with two readings.

**Fix:**

- L151: "Some callers must not be answered before the write is on disk", and which ones;
- L193: the old results are used until the new ones are made, and also if the user says no;
- L204 (owner): backups made by hand, or before a migration, restore or removal, don't count among the 7, 4 and 12. They are listed apart and kept until the user deletes them;
- L511: at once, 1 minute after the first, 10 minutes after the second;
- L512: after the user continues, the 20 no longer count, and it asks again after 1,000 more files that can't be read;
- L515, 655: the library folder is queued again, which is no rescan; it goes on from where it stopped from stage 6 on;
- L536: before any of the three starts a new probe, the stuck ones are cancelled;
- L637, 1048: S8;
- L668: C5;
- L917: "the rules for a command-line client that writes, as there is none"; the options of L900 stay;
- L1071: only captions wait for a search engine; tags, albums and cameras are looked up in the catalog.

## P. At the size of the user's library

### P1 · wrong

*Roadmap lines 135, 362–363*

**Problem:** Finishing a large folder whose files are gone or replaced is one write of up to 9.2 million rows, and finding what is gone needs a set in memory.

**Fix:** A large folder's listing is sorted on disk by the index's own key and walked beside the index in pages; the rows are written in pieces, and L135 names the case.

### P2 · gap

*Roadmap lines 319, 987*

**Problem:** The reread of all files after a gap takes 1.5 to 3 days at full speed (calculated), which isn't said, nor whether it goes on after a stop.

**Fix (owner's decision):** Only the files changed in the gap are read again, found by the change number that NTFS keeps in each file's record. Where those numbers can't help (the journal was deleted or made again, there was none, the drive was used from Linux), all files are read again in the background. That can be paused or postponed and goes on after a stop, and the drive shows "not fully checked since" a date until it is done. **Needs a test** on a scratch drive: `FSCTL_ENUM_USN_DATA` with `LowUsn` and `HighUsn`, after an overwritten journal, a deleted one and a change from Linux. It probably needs the elevated helper. If it fails, or the helper isn't allowed, the full reread follows every gap.

### P3 · lost

*Roadmap line 567*

**Problem:** How long the run over E: takes isn't said.

**Fix:** "days: about 1.5 to 3 for the disk alone, and probably more for the processor". The rate of the full-size decode with hashes is not measured; files on D: can give it.

### P4 · gap

*Roadmap lines 188, 838, 1019, 1063*

**Problem:** Disk room was never added up. D: has 370 GB free (2026-12-23).

**Fix:** A table under RM20, and each step says how much is missing before it begins:

| Step, with both old catalogs kept | GB |
|---|---|
| Stage 2's conversion | 48 |
| Stage 3's conversion | 65 to 73 |
| Stage 3's test on the copy, freed afterwards | 113 to 121 |
| The search file | 3 to 8 |
| Hashes, placeholders, borders and details | 28 to 38 |
| The thumbnail cache at its limit | 54 |
| Free afterwards, above the 20 GB floor | 130 to 153 |

Near-duplicates (100) then fit. The semantic model (225) does not, and L1063 says so. Compacting needs twice the catalog's size and is refused until the old files are deleted.

### P6 · wrong

*Roadmap lines 283, 298, 904*

**Problem:** An answer of a search as "a list of IDs" grows with the library. By name the grid's pages are sifted instead (L296), but the other searches and the list of folders found have no such rule.

**Fix:** Read in pages, never held whole; the folders found are paged too.

### P7 · unclear

*Roadmap lines 341, 355*

**Problem:** "Seconds for one of 320 MB" was measured for reading alone, without acting on what was read.

**Fix:** "Reading a journal of 320 MB took 2 to 16 s, without acting on it." The pass shows how far it is, goes on after a stop, and keeps its list of changed folders on disk.

### P9 · gap

*Roadmap lines 197, 474, 584*

**Problem:** Turns, needed for each backup, have no index.

**Fix:** A partial index on files with turns, made in stage 3's conversion. Missing photos need none: one seek in each folder finds them. The bytes of L584 need a pass over the files, so they appear after the number.

### P10 · gap

*Roadmap lines 299, 300, 304*

**Problem:** The size of the search file rests on made-up short names, and after a large import the names not indexed yet are read directly without a bound.

**Fix:** The size is measured with the speed, on names of real length. The direct read gets a bound, above which L299's rule holds.

### P11 · gap

*Roadmap lines 184, 213, 432, 474, 524, 947*

**Problem:** Lists and questions that can hold thousands to millions of entries.

**Fix:** One rule in RM9: pages, a number and a summary first, and one answer for all or for a folder. L184 shows the first 100 rows and keeps the rest in a file.

### P12 · gap

*Roadmap line 508*

**Problem:** A file that is gone lists its folder; 1,000 gone files list a folder of 9 million 1,000 times.

**Fix:** The file is looked up by its reference (E8), which lists nothing. Where that can't be done, the folder is listed once a round.

### P13 · gap

*Roadmap line 368*

**Problem:** Looking up each missing file by its reference takes hours in random order.

**Fix:** In the order of the references, in steps; a folder looked up first settles all its files.

### P15 · gap

*Roadmap line 192*

**Problem:** The conversion takes an estimated 1 to 2 hours in which the app can't be used.

**Fix:** Say so; the preparing screen shows it (R6).

### P16 · gap

*Roadmap lines 596–597*

**Problem:** The sound codecs need every video opened: 4 to 7 hours of E:.

**Fix:** A sample by extension plus all videos that failed, started by the user. The shared read of stage 6 opens every video anyway and stores its sound codec, so the full count comes then, and L598 handles a rare codec found by it.

### P17 · gap

*Roadmap lines 241–244, 862*

**Problem:** Filter counts start again at each change and never finish during a scan.

**Fix:** They have a number of their own, a running count is finished first, and the next waits at least as long as the last took.

### P18 · gap

*Roadmap line 608*

**Problem:** Looking under every numbered name grows with the square.

**Fix:** Each file is decoded at most once in a job, the size in pixels is compared first, and the hash is kept in a table on disk.

### P19 · gap

*Roadmap line 382*

**Problem:** A listing "read to its end first" is held in memory.

**Fix:** Only the folder names are held.

### P20 · gap

**Problem:** Smaller ones.

**Fix:**

- L136: a moved folder "with everything below it";
- L402 (owner): thumbnails of online-only photos are outside the cache's limit, and the settings show their size. New ones stop only at the 20 GB kept free on the drive, and the user is told;
- L583: one list for the shared read, not one for each group.

## Q. Security and privacy

### Q1 · gap · data

*Roadmap lines 157, 161, 882, 931, 1005*

**Problem:** Nothing protects the data folder, backups, token and program files from another Windows user; on D: every signed-in user may modify new files.

**Fix:** The app gives the folders it makes to the user only, and warns about an existing folder the user chose for backups. Before the elevated helper starts, it checks that no other user can write to its folder. The message of L161 is for a folder shared on purpose.

### Q2 · gap · today

*Roadmap line 671*

**Problem:** The reverse image search sends the photo's position: JPEG, PNG, WebP, GIF and BMP go out as they are.

**Fix:** The first change of stage 1.

### Q3 · gap

*Roadmap lines 553, 633, 728*

**Problem:** No test shows that a helper has no rights, and no means is named.

**Fix:** The test, with I14's means; RM42's test runs with those rights.

### Q4 · gap

*Roadmap lines 548–553, 701*

**Problem:** What a helper returns is checked for turns and crops only, and how isn't said.

**Fix:** The app checks the structure (format, dimensions, details) of every result and a second helper decodes new bytes, since the app itself decodes nothing from outside (RM26). For a thumbnail the helper returns pixels and the app encodes them, so what the app later decodes is its own.

### Q5 · gap

*Roadmap lines 544, 705*

**Problem:** ExifTool reads crafted photos with the user's full rights, loads a configuration that is program code from the home folder, and isn't named as an exception.

**Fix:** It gets a helper's rights too: no network, and a folder of its own, where it works on a copy that the app then checks and puts in place. An empty configuration is its first argument. **Needs a test** whether its Perl runs with those rights; until then RM26 names it as an exception.

### Q6 · gap

*Roadmap lines 294, 301–304*

**Problem:** A crafted search file reaches FTS5, and comparing its tables doesn't protect.

**Fix:** The file is never taken from a backup or another folder, Q1 protects it, and the rest is stated as accepted.

### Q7 · gap

*Roadmap lines 198, 668, 737*

**Problem:** A restore brings the settings back and can turn write-back on.

**Fix:** It shows which settings and folders change; write-back and the detections come on only if the user confirms them there, and L737 says so.

### Q8 · gap

*Roadmap line 207*

**Problem:** The second disk is known only by its folder; another drive at that letter gets the names and counts as a backup.

**Fix:** It is known by its volume's serial too (RM8).

### Q9 · gap

*Roadmap lines 201, 491–494*

**Problem:** After a library folder is removed (A46), the user's data on its photos stays in the backups for about a year, and in old catalogs. The logs hold paths, no ratings; one line gives the marks that a replaced file loses (`pair.rs`). The newest 20 logs are kept whatever their age, which can mean years once the server runs for weeks.

**Fix (owner's decision):**

1. The question has an unticked choice "Also delete them from the backups", which says that there is then no way back. Only that data is taken out of each backup, old catalogs that hold it are offered for deletion, and a backup disk that is away is done when it is back.
2. Ratings and marks are never written to a log, and that line loses its marks.
3. "Delete logs" is a button of its own in the settings, which says that logs hold the names of folders and files.
4. Logs are deleted by age alone, after 90 days. A long run is split into several files, so that this holds for the server too.

### Q10 · gap

*Roadmap lines 73, 95, 908, 1045*

**Problem:** Error reports are the second way out and aren't in the reviews before first use; `SENTRY_PLAN` D9 covers `gallery.exe` only.

**Fix:** A row in L95 and L73, for every process. Who receives the reports is named before a release.

### Q11 · gap

*Roadmap lines 544–554*

**Problem:** A crashing helper may hand photos to Windows' own error reports.

**Fix:** A helper sets its error mode so that no system report is made; the app keeps its own crash handler. **Needs a test:** crash a helper on purpose and look for a report. The change is right either way.

### Q12 · unclear

*Roadmap line 892*

**Problem:** The text can be read as if the token stopped every other program, those that run as the user included.

**Fix:** Add one sentence: the token doesn't keep out programs that run as the user; accepted.

### Q13 · gap

*Roadmap lines 984, 1005*

**Problem:** The plan has one elevated helper for each app session, which from stage 5 means weeks.

**Fix:** One for each request, ending with it, and the test "no elevated process is left".

### Q14 · gap

*Roadmap lines 90–101, 1064*

**Problem:** A new feature that sends something isn't in the reviews before first use, and whether a cropped copy keeps the photo's position isn't said.

**Fix:** A row in RM40.

**Fix (owner's decision):** The copy keeps the position by default, with "Remove location" as a choice when saving. It is always removed from anything the app sends out.

### Q15 · gap

*Roadmap line 97*

**Problem:** The few doors for files and network are stated as present, and no stage builds the lint.

**Fix:** Stage 1: "`just lint` refuses a write or delete of a file, and a network call, outside the named modules".

### Q16 · contradiction

*Roadmap lines 105–108*

**Problem:** A weekly fuzz run in a public repository can publish a new weakness.

**Fix:** It runs where its results are private.

## R. What the user meets

### R1 · gap · data

*Roadmap lines 144, 213, 432, 440, 464, 474, 619, 1070*

**Problem:** Questions have no home until stage 6, and the inbox deletes them. Taken one by one the gaps of this section would add about 15 messages.

**Fix:** One design for all of them:

1. Before the library is open, one window for every reason: what is wrong and what can be done.
2. What an edit or a drive waits for is shown at the photo or at the drive.
3. One list of questions from stage 1, with its own number. Beside it stands the list of missing photos (L474), by folder, each with "Locate…" and "Remove from the library" (A1); the row under Later loses that part. A missing photo is not a question. An entry says what happened, what each answer does and what holds until then. It leaves when it is answered or its cause is gone, never by "Clear all" or with its folder. Entries are paged and grouped, with one answer for a group.
4. An offer (a scan, a larger journal, reading again) is a button at its thing and not a question. A no needs no memory.
5. The inbox tells once for each cause. What lasts is one entry that goes by itself, and a number that only grows is no news.

### R2 · gap · data

*Roadmap lines 319, 326, 346, 987, 989*

**Problem:** After a refused scan it isn't said whether the drive is still followed.

**Fix:** It is followed from here on. "Follow from here" and "complete since" are two stored marks (L765). While a gap is open a journal pass does not count as a complete scan.

### R3 · gap

*Roadmap lines 346, 362, 474*

**Problem:** Today a note says how many missing files kept their ratings; nothing carries it to the journal pass, and it opens nothing.

**Fix:** The pass updates it too, and it opens the list of missing photos (R1).

### R6 · gap

*Roadmap lines 188–193, 906*

**Problem:** A migration of hours starts unasked, from stage 5 at logon.

**Fix:** R1, point 1: time, room, "Start" or "Quit"; the server doesn't start one at logon.

### R7 · gap · data

*Roadmap lines 205–217*

**Problem:** A backup that keeps failing or an old second copy is never told.

**Fix:** One lasting message: no good backup since a date, and why. A second place that is behind is a line in the settings, and the same message after 30 days. "Only one disk" is said where the folder is chosen.

**Fix (owner's decision):** A backup may use the 20 GB that are kept free.

### R8 · gap · data

*Roadmap line 204*

**Problem:** The warning about dropped ratings has no answer and no end, and the usual rule could delete the good backups within a week.

**Fix (owner's decision):** The app warns as soon as a rating or mark is gone without a recorded action of the user's; no percentage. It is a question with "That is right" and "Compare and restore", and no older backup is deleted until it is answered. Any action of the user's that changes many photos can be undone. This needs a record of the user's own clearings and removals since the last backup.

### R9 · unclear · data

*Roadmap lines 217, 516, 522, 586*

**Problem:** Whether ratings are still written into files on a nearly full photo drive isn't said: "the user's edits go on" can mean the catalog only.

**Fix:** "Writing what the user asked for into a photo needs only its own room on that drive." A pause for room is one lasting message with the drive, what is free and what is kept free.

### R10 · gap

*Roadmap lines 615–622*

**Problem:** A leftover blocks a photo for good and only a list says so.

**Fix:** The photo's "waiting" line gets the reason "a leftover copy must be settled first" and opens the entry (`VOLUME_OFFLINE_PLAN` 10.10).

### R11 · unclear

*Roadmap lines 400, 408*

**Problem:** A turn of an online-only photo waits, by the special rule, but "an action that needs the whole file" covers it too, and nobody tells the user.

**Fix:** L408 excepts edits, and the photo's "waiting" line says that the file is online-only.

### R12 · gap

*Roadmap lines 318, 327, 365–367, 389*

**Problem:** A Rescan throws away hours of a stopped scan, also when the app itself offers it.

**Fix:** A stopped scan goes on by itself. While one runs or waits, its row shows how far it is and no scan is offered. The button reads "Start again" and says what is given up.

### R13 · unclear

*Roadmap lines 337–339, 1007*

**Problem:** "Don't ask again" may end the offer of a scan too.

**Fix:** It "ends the offer of a larger journal on that drive, never the message about a gap".

### R14 · gap

*Roadmap lines 318, 326, 944*

**Problem:** At stage 7's first start a folder last walked before stage 6 has no position.

**Fix:** "needs one scan before changes can be followed", in one message for all drives that opens the library panel. The end of stage 6 tells the user to scan once.

### R15 · gap

*Roadmap lines 316, 988*

**Problem:** Until stage 7 nothing says that new photos need a scan, and the panel's text reads as if they were noticed.

**Fix:** Each folder shows its last scan, and the text is corrected, in stage 1.

### R16 · gap

*Roadmap line 346*

**Problem:** Messages that only a walk clears stay until the user dismisses them.

**Fix:** A journal pass read to its end clears them too.

### R17 · gap

*Roadmap lines 342, 988*

**Problem:** "The drive's row" doesn't exist.

**Fix:** The library panel groups its folders under their drive, and the heading is the drive's row; no second list. The line at each folder comes in stage 1, the headings in stage 6.

### R20 · gap

*Roadmap lines 512, 522*

**Problem:** A failing drive asks a question with one answer and no facts.

**Fix:** How many failed out of how many, and whether in one folder or all over; in the second case the advice to copy the photos to another drive first. Two answers: "Go on" and "Leave it stopped".

### R21 · gap

*Roadmap lines 882, 883, 901*

**Problem:** From stage 5 the server may need an answer with no window open.

**Fix:** It waits in the list or at the drive for the next window. The first close during a job says that it goes on, and where to stop it. Windows notifications, if wanted (J9), only when all work has stopped or no backup succeeds.

### R22 · gap

*Roadmap lines 678–679*

**Problem:** A damaged or missing catalog has no choices named.

**Fix:** R1, point 1: try again, restore a backup into a new catalog, choose another, start empty (asked twice), quit. The old file is always kept. The texts that tell the user to rename a backup go.

### R23 · unclear

*Roadmap lines 214, 317*

**Problem:** After a restore into an empty catalog the grid may stay empty.

**Fix:** "Library folders brought back into a catalog without their photos are scanned as added ones." What still waits is a line in the result.

### R24 · gap · data · today

*Roadmap line 668*

**Problem:** Ratings given while write-back is off are never written later, and nothing says so.

**Fix:** On switching it on: "N ratings and turns are not in their files. Write them?" (C26). While it is off because of unreadable preferences, one lasting message.

### R25 · unclear

*Roadmap lines 506, 533*

**Problem:** "Waiting for the drive" sits beside "A scan is waiting for its drive" for one that isn't connected.

**Fix:** "Waiting for its drive to answer", and one state for each drive in one wording: not connected, locked or unreadable, not answering, stopped after errors.

### R26 · unclear

*Roadmap lines 251, 930*

**Problem:** Which value holds while the user hasn't yet chosen between two is not said.

**Fix:** Until a conflict between two clients is answered, the stored value holds.

### R28 · gap

*Roadmap lines 193, 565*

**Problem:** The questions about reading everything again have no "not now".

**Fix:** R1, point 4.

### R29 · gap · today

*Roadmap line 579*

**Problem:** A full cache is a warning that comes back when its number changes, though it is the normal state, and its message gives the number of thumbnails made as the number not made (`notice.rs`, `CacheFull`; `text.ftl`).

**Fix:** No message for a cache that reached its limit; the settings show the limit, the share and what more would take. The present text is corrected.

### R30 · gap

**Problem:** The user isn't told what to do.

**Fix:**

- L327: a scan offered again stays a button at the folder;
- L340: the consent to elevation is taken back in the settings;
- L389: the offer after RM30's change says that some photos may have a wrong path, and the folder's row shows it until then;
- L405: after a no to a download, "Download" at the photo stays;
- L657, 689: a set-aside save or an incomplete photo is an entry in the list, with both pictures, under a name the scan knows;
- L683, 692: a damaged row says that the photo isn't shown, that its file is untouched, and that a scan makes the row again, without its rating unless a backup has it.

## S. Order, seen as a graph

### S1 · wrong

*Roadmap line 48*

**Problem:** Stage 2 needs much more of stage 1 than the opener: backup, rebuild, joining, removal.

**Fix:** "Waits for: Stage 1".

### S2 · gap · data

*Roadmap lines 71, 190, 649*

**Problem:** All of stage 1 must be finished before any of it reaches the user's catalog, though it holds what protects the data. No stage builds the refusal to convert, today's code converts any older catalog without asking, and a copy can't be told from the original.

**Fix (owner's decision):** Stage 1 reaches the user's catalog in parts, each reviewed, tried on a test catalog and backed up first. The refusal is the first piece built: the command that makes a test copy marks it, and an unmarked catalog is refused.

### S3 · gap

*Roadmap lines 69, 820, 827, 1015–1016*

**Problem:** `analysis` is made anew twice and the Duplicates filter written twice, unless the hash tables are made in stage 3's conversion.

**Fix:** They are, with `files.hashes_due` (`BOUNDED_MEMORY_PLAN` 2.1.24). "Though not built" goes from L69, the detections write the new tables from then on, and only the run over E: waits.

### S4 · gap

*Roadmap lines 102, 753, 785*

**Problem:** The messages between window and catalog, the rewrite of `GUI_THREAD_PLAN` and the data file of reviewed versions are in no step.

**Fix:** The first two are J10; the data file comes at the start of stage 1.

### S5 · contradiction

*Roadmap lines 135, 777, 1133*

**Problem:** The adoption of hidden folders is cut into pages in stage 2 and deleted in stage 6.

**Fix:** Stage 2's conversion runs it a last time, and it is deleted there.

### S7 · unclear

*Roadmap lines 774, 781*

**Problem:** Stage 2's step 4 stops a writer that step 8 builds.

**Fix:** Step 4 stops today's writers; step 8 adds the new one to the same deadline.

### S8 · unclear

*Roadmap lines 70, 633, 637, 895, 1048*

**Problem:** RM42's test waits for the stage whose design needs its answer.

**Fix:** The test comes after stage 1's helpers and before stage 5's design is finished, the player after stage 5.

### S9 · unclear

*Roadmap line 53*

**Problem:** RM18's reread needs the hashes themselves, not only their tables.

**Fix:** "waits for the run over E:".

### S10 · gap

*Roadmap lines 759–768*

**Problem:** The scan design's list leaves out what later stages add.

**Fix:** Add the due time of a folder that could not be read, a drive's last full scan, the state of a first scan, the app's own writes (D13) and R2's two marks; `bulk_walks` is the import's. The table of waiting finds and RM28's marks leave the list (A1).

### S12 · gap

*Roadmap lines 310, 950*

**Problem:** RM44 is enforced four stages after it is relied on. Windows already refuses such drives.

**Fix:** Linux's list (H31) and what a folder added earlier shows (E9) come in stage 2.

### S13 · unclear

*Roadmap lines 49, 756, 779, 809*

**Problem:** Four small faults of order: the status rows come a stage after the work that reports in them; L49 leaves out stage 3's gate; the photos' time zone stands in a stage that doesn't read the files; and nothing says when LD23 ends.

**Fix:** The status rows (7.1) move to stage 2, whose rows report in them; L49 names stage 3's gate; the photos' time zone needs a read of every file (J14); LD23 goes with the old list in stage 4.
