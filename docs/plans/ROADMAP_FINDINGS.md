# Findings on docs/ROADMAP.md

> Record: content as of commit `29006278`, 2026-12-23.

What is wrong in `docs/ROADMAP.md`, and the change that repairs it. "L456" is line 456 of the roadmap at commit `29006278`; "RM19" is its rule 19.

Each entry has its ID, its kind, the lines, the defect and the change. Kinds: *wrong* (states something untrue), *contradiction*, *lost* (needed, and not in the text), *gap* (a builder would have to guess), *unclear*. **data** marks what can lose or spoil a rating, a mark, a turn or a photo. **today** marks a defect that the present code has too. "Owner" marks a change that the owner has decided.

The entries rest on reading the roadmap, the plans, the code and the documentation of the libraries. Nothing was run; an entry that needs a test says so. The evidence is in `D:\PhotoGallery\dev\roadmap-review\round3`, outside the repository, by the same IDs.

"File reference" is the drive's number for a file, "ID" the catalog's.

## A. How a photo keeps its data (RM17, 19, 21, 28, 43)

- **A1** [contradiction, **data**] L449, 460, 463, 490. A reject can pass to an original without a question: when a library folder of rejected copies is removed, when its drive is given up, or when a backup was scanned first and its rejected copy is then deleted. "Knew it beside the old one" can't tell a copy from a move, since a real move looks the same when the new drive is scanned first. *Change (owner):* everything passes silently only when the move is proven: the same file reference, or a journal that shows one copy and one deletion, with no other copy known. Where a scan only finds identical content, ratings and fix marks may pass, but a reject is always asked about, with one question for a group. Data set aside with a removed folder, and a drive that is given up, always ask.
- **A2** [contradiction, **data**] L419, 445, 348, 368, 487. The replacement rule takes the data of a photo that only moved, to another library folder or during the scan, when a new file has its old name. A scan is of one folder, and the look-up by file reference comes only before marking missing. *Change:* A4, step 4; the same look-up for data set aside. Where a file can't be opened by its reference (ext4), nothing waits for scans the user may never start: the new file gets a copy (step 5), the old data stays matchable (step 6), and if the old file turns up elsewhere, what the new file only inherited is taken back.
- **A3** [contradiction, **data**] L349, 419, 470. A tool copies the original into a backup folder and then writes the new file within 10 s: RM43 gives the data to the backup copy, RM19 to the new file. *Change:* A4, steps 5 and 6: both have it.
- **A4** [contradiction, **data**] L349, 414, 419, 447, 468, 469. No order is given for the rules that can claim a file at a known photo's place. A photo moved over another of the same name can end up rejected and hidden: the place says the old photo, the content the moved one, and values the file got from its place count as "set on the new photo" (L469). *Change:* RM19 states this order:
  1. The file is another known photo, by its file reference: that photo moved here with its data. The one that was here is missing and keeps its own.
  2. Else it has the last known size and time of the photo that was here, and no differing fingerprint: it is the same photo, put back. It keeps everything.
  3. Else it matches a missing photo by content (RM43, RM28): that photo moved here with its data. While that is still a question, the file shows the data of the place, and those values do not count as set on it.
  4. Else the old file is looked up by its file reference. If it now has a photo's name that the catalog did not have, and the new file neither has the old one's creation time nor came within 10 s, the old photo moved with its data and the file here is a new photo. Where a scan can't know the 10 s and the drive doesn't hand the creation time on (ext4), an old file still in the same folder counts as a backup, so step 5 holds.
  5. Else the photo was saved over. The file here gets the rating, the verdict and the fix mark, as a copy where the old file still exists (a backup by renaming, another hard link).
  6. In step 5 the old photo's data, file reference, size, time and fingerprint are kept as an entry without a place, which only a match by reference or by content can still take up. If that shows that the old photo had moved (step 4), the values that the file here only inherited, and nobody has set since, are taken back, a reject above all.

  Only the photo that was present until this scan can be saved over, or one deleted at most 10 s before (A39). A file that the app itself makes is always a new photo (A8). A row taken by a replacement counts in RM28 with the ID its file would have got, which is stored (L763).
- **A5** [contradiction, **data**] L419, 461, 464, 470. The place of a moved photo is filled by another file before the move is recognised: the new file takes the rating, and the moved photo has none and no question. The same happens to a question already open. *Change:* A4, step 6. A replacement never uses the old data up, so the moved photo can still be matched, and an open question keeps its data.
- **A6** [contradiction, **data**] L419, 428, 488, 213, 733. A photo put back from a backup at the same place, with a new file reference and the same size and time, counts as saved over and loses its turns and border marks. *Change:* A4, step 2, compared with the last known values.
- **A7** [wrong, **data**] L348, 419, 722. "The same file under another name: a move" also covers the Recycle Bin, a folder outside the library, and editors that rename the original to `.bak` or `_original` and write a new file. The rating then follows the wrong file, and a scan and the journal disagree. *Change:* a move is only to a place where the library lists the file; elsewhere the photo counts as deleted. With a backup by renaming both files get the data, in any folder (A4, step 5): NTFS gives the new file the old one's creation time.
- **A8** [gap, **data**] L610, 414, 419. A copy that the app saves as `a (2).jpg`, or as `a.jpg`, inherits the reject of an earlier, deleted file of that name. *Change:* a file the app itself makes is a new photo and never a replacement; the marks of the app's own writes (L767) tell the scan. An online-only file under a numbered name counts as a different picture, since it can't be read to compare.
- **A9** [gap, **data**] L349–353. The 10 s rule leaves cases open: several candidates; candidates counted only from the new file's side; a deletion before the copy was finished; another name; two fingerprints that differ; a present duplicate of the deleted photo, whose reject then goes to the good copy. *Change:* joined by itself only with one candidate on both sides, no present photo with the same name, size and time, and no differing fingerprint. Everything else that matches is asked, but not where the answer changes nothing (L462, 463).
- **A10** [wrong, **data**, the most serious] L456, 427. For a file the app has written into, "the values it was found with count". A rated photo that is then moved has the values after the write, so nothing matches and no question comes. Write-back is on by default, so this is the usual rated photo. *Change:* the last known values count, the app's own writes included; the values it was found with count too. The hash that each write makes is stored, also for a file whose hashes are still owed (today it is dropped).
- **A11** [gap, **data**] L456. When a copy from before a written turn or cut is matched by the values found with, the turn or cut is lost without a word. *Change:* such a match is never joined without a question, and the question says what that copy lacks. After a yes the written turns are queued again, since `turns_queued` still counts them, and so is the rating. A cut is named, and can be made again from its record (C8).
- **A12** [gap, **data**] L349–351, 448. A copy made after the deletion (off to a stick, back next day; or a restore) belongs to no rule: RM43 names only "at most 10 s after" and "later", and RM28 is off where the journal shows the deletion. *Change:* RM43 decides for a file that was there at the deletion or came within 10 s; RM28 for one that came later.
- **A13** [gap] L349, 354, 758, 763. The 10 s rule needs the time of a deletion and the time a copy was finished, across two journals read days apart. No table has them, so the rule works only while the first journal still reaches back that far. *Change:* L763 adds the time of the deletion on the missing photo, and the end of a copy only for finds not yet matched, deleted once every connected journal is read past it.
- **A14** [wrong, **data**] L445, 353, 443, 490, 953. "A move on one drive keeps the file's ID" is untrue for programs that copy and delete, such as `robocopy /MOV`. Before stage 7, after a gap and on Linux no rule covers it; RM21 has the same hole. *Change:* RM28 covers a move on one drive too, in its title, in RM21 and in stage 6.
- **A15** [contradiction, **data**] L414, 419. Hard links: when one name is saved over, the old file is still found under the other, so RM19 doesn't apply and the photo at the changed name loses its rating. One name moved to another drive has no rule. *Change:* the name counts, not only the file: the new file gets a copy of the data (A4, step 5). RM28 looks for a missing name too, not only for a photo with no name left, and the file on the other drive gets a copy.
- **A16** [gap, **data**] L419, 387. A file deleted and written again with other letter case in its name is no replacement and no move, so the rating is lost. *Change:* a name that the drive takes for the same counts too; the exact name goes first when the catalog has both. On ext4 nothing changes.
- **A17** [gap, **data**] L419, 432. Several old rows can stand at one place, and the rule doesn't say which one is saved over. *Change:* the one that was present until this scan. An entry whose data went elsewhere is none.
- **A18** [gap, **data**] L425. The old row's "none" wins even if its file had not been read yet, so a rating in the file is ignored for good. *Change:* only if the old file had been read; a failed analysis doesn't count as read.
- **A19** [gap, **data**, **today**] L668, 425. The import writes the file's rating over the user's when nothing was known of what the file held: a photo rated before its first import while write-back is off, and any photo whose file was saved over (`pair.rs`, `replace`; `writers.rs`, `sync_file_rating`). The replacement deletes what the old file was last known to hold. Stage 1 turns write-back off by itself. *Change:* the replacement keeps the old file's last known rating, and the new file is compared with that (A26). Only while nothing was ever known, as before the first import, is the file's rating stored as known without replacing the user's.
- **A20** [wrong, **data**] L425, 426, 463, 469. "Given" can't be worked out by comparing. A rating set back to the file's value, or a verdict or mark taken off again, looks like none; an imported rating looks like the user's, so questions come for photos never rated; a cleared rating looks like no data, so the file's old one returns after a move. *Change:* the catalog stores that the user set or cleared a value, and a cleared rating counts as data. What a file got from its place is not "set on it".
- **A21** [unclear] L428. Turns given on the new row and already written can be taken for none, since nothing is queued any more; the old waiting turn is then written too and the file is turned twice. *Change:* "given" means that `turns_queued` is not 0, whether written or not.
- **A22** [gap, **data**] L470, 483, 197. The backup and the set-aside don't say that a photo's data went to another photo, so it comes back at a later file. *Change:* the entry is set aside with the photo its data went to (in a backup, that photo's place and identity), and comes back only to its own file.
- **A23** [gap] L470. The old file comes back, then the new one is deleted: the newer rating stays on a missing photo and nobody is told. *Change:* the newer data is offered to the old photo; the old entry already names the other one.
- **A24** [gap, **data**] L406, 428, 429, 653. A waiting turn is made on a picture that another program has turned or changed meanwhile, so the file is turned wrongly. A cut has a rule for this, a turn has none. *Change (owner):* a turn names the picture it was asked on. If another program has changed the picture since, the turn is not made; the user sees the picture as it is now and is asked. The pixel hash decides where there is one, else size in pixels and orientation, so a changed caption raises no question. A turn asked after the change renews the stored picture. This replaces "drops them" in L428 and 429 for a turn that waits.
- **A25** [contradiction] L439, 428. A turn given while a find waits is added to the older one, and the rule drops the one and keeps the other. *Change:* if the user turned the photo meanwhile, all its turns stay.
- **A26** [contradiction, **data**] L414, 425, 426, 430, 722. Whether a rating by another program counts depends on how that program saves: in place it is taken, as a new file it is ignored; a program that drops the metadata clears the user's rating; an older copy put back replaces it. *Change (owner):* a new rating in the file replaces the user's. If the user's still waits to be written, both changed and the user is asked. If the file is an older copy put back, the user's stays. An explicit "no rating" (0) clears the user's, a missing rating does not. *Change:* "new" means different from what the file was last known to hold, and that value is kept when the file is saved over (A19), so every way of saving gives the same answer. An older copy is known by a modified time before the last known one.
- **A27** [contradiction, **data**] L468, 197, 430. RM28 copies "what RM20 keeps", which includes the old file's place, identity, size and times and the rating it was last known to hold. If the new file holds another rating, the next import overwrites or deletes the user's. *Change:* "The user's data on the photo is copied, with the changes that wait; place, identity and what is known of the file stay the new photo's." Where the new file's own rating differs from the one shown, a write is queued if write-back is on.
- **A28** [unclear, **data**] L656–657. If a newer save is set aside by renaming it, the file reference and so the photo's data go with it. *Change:* it is copied aside, and the copy is flushed before the photo is written. Without room for the copy the write waits.
- **A29** [contradiction, **data**, **today**] L688, 445. A photo moved after a crash in mid-write is stuck: the temp is looked for only where the photo is now, and today the move isn't recorded while a write is. *Change:* the scan records the move. The temp is looked for where the photo is now and then in the folder it was moved from, which is a folder of the catalog and never the recorded path, by the name in the record.
- **A30** [gap, **data**, **today**] L484, 493. A begun write on a drive that never comes back can't be finished, and today's way out, `discard_removal`, deletes the temps when the drive returns; one can be the only whole copy. *Change:* the begun write is set aside with its temp's name and hash, and the temp is never deleted for it. The list's delete button says when an entry holds one.
- **A31** [unclear] L464, 471. "None of these" and an undo don't clearly hold: fingerprints made later can join the two again. *Change:* both answers are kept for that pair of photos, also against RM43's 10 s rule.
- **A32** [gap, **data**] L432, 440, 474, 763, 953. A find left open between stages 2 and 6 has no question to go to, and in stage 6 such photos are "only listed". *Change:* from stage 2 on it becomes a question in the list of R1 at once, by group, with its marks, and the photo is shown. Waiting for stage 6 would let the user rate the photo a second time. Stage 6 adds the matching of whole moves to another drive. Only photos that went missing before stage 2's marks are merely listed. Stage 1's list of parted rows is the list of R1.
- **A33** [contradiction, **data**] L348, 389, 439, 445. The same file reference with another creation time: the code takes it for another file, the roadmap for the same. A tool that sets the creation date parts a photo from its data; ext4 uses the numbers again at once. *Change:* it is another file only if its size and modified time differ and its place does. On NTFS, whose reference also counts how often the number was used, that is nearly always the same file, so there it is asked and not parted. At the same place with other content it is the photo saved over.
- **A35** [contradiction, **data**] L346, 353, 447–449. RM28's mark ("highest ID at the last scan that found it") is not defined where the journal stands for a scan. If only scans noted it, copies known for years would count as moves, and a reject could pass to a good copy. *Change:* a journal pass notes the mark as a scan does (E2), and L353 is narrowed to "no usable journal on the old photo's drive": where the old drive's journal shows the deletion, L351 holds whatever the new drive has.
- **A36** [unclear] L351, 352, 448, 464. "Deleted later" doesn't say which copies count, and fingerprints made later close the question in one rule and are only mentioned in the other. *Change:* where a journal shows the deletion, all present photos count, whenever added, in one question. Different fingerprints close it, equal ones don't, and nothing is asked if the copy already has the same data. Without a journal the list of missing photos is enough.
- **A37** [lost, **data**, **today**] L428, 720, 348. No rule says how a photo on a renumbered drive is recognised, though a test wants it. The code's rule can't fire for a library folder on such a drive: folder rows carry the serial, so the old rows aren't found. *Change:* "The same file reference, size and modified time, with the same creation time where both are known, at the same path without the drive, on a drive whose old number isn't connected, is the same photo and keeps everything. The library folder's place moves to the new number." "Use this disk" (R4) starts it. L348 says "on the same drive". The test goes through a real library folder.
- **A38** [contradiction, **data**] L406, 486, 488, 213, 424–430. Turns and border marks have different answers for the same facts, and RM19 never names border marks. Dropping them after any change of the file would lose the turn of a video whose title was edited. *Change:* they belong to the picture. They stay while it is the same: equal bytes, or an equal pixel hash and orientation, or, where neither is known, equal dimensions and orientation. If the picture changed, a waiting turn follows A24, and the app says which photos lost marks.
- **A39** [unclear, **data**] L419, 470. Does the replacement rule take a photo that has been missing for a year? A reject deleted in January would hide the next `IMG_0001.jpg` in December. *Change (owner):* no. A later file with a deleted photo's name is a new photo, unless it comes within RM43's 10 s. The deleted photo's data stays in the list of missing photos.
- **A40** [gap] L198, 483, 214. A backup and the set-aside lack what RM28 matches by. *Change:* add, where known, the fingerprint, dimensions, capture time and the values from before the app's first write; also the photo the data went to (A22), kept answers (A31) and a begun write (A30).
- **A41** [unclear] L352, 353, 427, 453, 460, 464. "Fingerprint" is never defined, and the code uses the word for other things. No file on E: has one until the shared read, so until then every match there is a question. *Change:* the fingerprint is the hash of the file's bytes (RM33), made of the file as it is now; one made before a later change doesn't count. "Pixel hash" is a second word.
- **A42** [unclear] L317, 362, 370, 419, 447, 487, 615, 989. When a photo may be decided on is not defined: a scan is of one library folder, and a drive can hold several. *Change:* "A scan is complete for a photo when its library folder was walked to the end, its old folder could be read, and its file reference was looked up on the drive. Where a drive can't be asked by reference (ext4), every library folder on it was walked since the photo was last seen." A continued scan counts. A replacement does not wait for this on ext4 (A2). The words are in O8.
- **A43** [gap] L474. Some moved photos are matched by no rule, and the text doesn't say so. *Change:* "A photo that was changed, or renamed without a fingerprint, as well as moved is found only in this list."
- **A44** [unclear] L231, 348, 368, 380, 381, 389, 439, 445–449, 763. "File ID" and "ID" mean the drive's number in some rules and the catalog's row in others. *Change:* O1.
- **A45** [gap] L471. Undoing a move says that what was written into the file is written back, which can't be done for a turn: the old bytes don't return. *Change:* the undo queues the opposite turn, as a write of the app's.

## B. Crashes, order and concurrency (RM6, 7, 8, 9, 10a, 13, 20, 26, 27)

- **B1** [contradiction, **data**] L129, 139–147, 249. An accepted edit in the edit log is dropped as a repeat when a later edit of the same client on another photo is committed first. *Change:* the edit log becomes one path with one order:
  1. Every edit goes to the edit log first. That flush is the only one the user waits for.
  2. An entry names its format, the client, the edit's number, the catalog, the photo (ID, place and identity), its version and the value it replaces.
  3. It is compared with the catalog and the waiting entries, stored and answered under one lock.
  4. The writer empties the log in order, before anything else; this is an exception to L129. Entries that wait together share one commit, each with its client's number in it. They leave the log only when that commit is on disk.
  5. A failure keeps the entry and the order. A refusal, or an entry that panicked twice, is decided: number and outcome are stored and the user is told.
  6. Every reader of the user's data, the backup included, takes the waiting entries in: the log first, then the catalog, skipping what the catalog already has.
- **B2** [gap, **data**] L142, 144. An entry names neither its client nor its number, and the commit doesn't record it, so a crash between the commit and the entry's removal applies a turn twice. *Change:* B1, points 2 and 4. A migration and a rebuild carry the table of client numbers.
- **B3** [gap, **data**] L142, 147, 422, 483. A folder's removal or the pairing can overtake a waiting entry, and the photo is gone when it is applied. *Change:* B1, point 4.
- **B4** [gap, **data**] L141–143, 153. A failure to apply (full disk) isn't told apart from a refusal; by the inbox's rule, which L141 takes as its model, the entry would be dropped. *Change:* B1, point 5.
- **B5** [gap, **data**] L142–143. After a power loss the commit can be gone while the entry's removal is on disk. *Change:* the commit is on disk before the entry leaves.
- **B6** [gap, **data**] L142, 251. A conflict between two clients is found only after both were told "saved". *Change:* B1, point 3. A late refusal stays possible, and L142's "told" stays.
- **B7** [gap, **data**] L249–250, 926. Only the last number is stored, so a repeat of a refused edit is answered "done". What a client is, and how long its number is kept, is unsaid. *Change:* refusals and unconfirmed answers are stored. A client takes a new ID at each start and numbers from 1. It is forgotten when it says goodbye with every answer received, else 30 days after it was last seen (a proposal), and never while an entry of its waits.
- **B8** [gap, **data**] L210–215. A restore doesn't say what happens to the edit log, to a stop halfway, or to writes that wait. *Change:* the log is emptied first; writes that have begun are finished, those not begun are dropped (the backup made before has them); the steps are stored, so a stopped restore goes on; no edits are taken meanwhile.
- **B9** [contradiction, **data**] L197, 212–215, 738. The import undoes a restore: the restored "last known" rating differs from the file's, so the file's value is taken as newer. *Change:* for a photo the catalog knows, the catalog's own last known value stays. For one it doesn't know, the backup's is used.
- **B10** [contradiction] L213, 215. A waiting turn is restored by queuing it, but "no old write is queued". *Change:* L215 "No old write is queued, but for a turn that waited and whose picture is unchanged (A24)."
- **B11** [gap, **data**] L201. What happens when the backup before a step can't be made is not said. *Change:* no migration, restore or removal begins without a backup on the catalog's drive; the second disk may be away. Repairing a damaged catalog does not depend on one.
- **B12** [wrong] L301–302. After a power loss the search file can be ahead of the catalog, and names are never indexed; "loses none" is untrue. The thumbnail cache's own mark has the same fault and skips photos. *Change:* the feeder reads up to a state, makes one flushed commit that writes something, and indexes only up to that state. The same for the cache.
- **B13** [gap] L302. A link that changes while it is being indexed is forgotten, since the delete removes the newer mark. *Change:* delete only with the change number that was read.
- **B14** [gap] L304. A search that reads the search file before the catalog can miss a name. *Change:* open the catalog's read first.
- **B15** [gap] L151, 241–243. When a change number rises is not said; raised before the commit, a client stays wrong. "Revision" is not explained. *Change:* one counter rises after each commit. The revision is its value, and the number of a kind of thing is the revision of the last commit that changed it. A reply for an edit still in the log says "waits".
- **B16** [gap] L147, 244, 251. A second client, a window opened again or a restarted server shows the old value while an edit waits, and the user can conflict with themselves. *Change:* B1, point 6, for every answer.
- **B17** [contradiction] L187–188, 232, 303. After going back to the old file the catalog ID is the same but the contents differ, so the search file, the cache's marks and the edit log are applied to other photos. *Change:* the old file gets a new catalog ID after the swap. The search file is also made again when its mark is above the catalog's.
- **B18** [contradiction, **data**] L232, 212, 402. A restore of the user's data gives a new catalog ID, which empties the thumbnail cache, with the online-only thumbnails that can't be made again. *Change:* the ID stays as long as no ID in the catalog can come to mean another thing.
- **B19** [contradiction, **data**] L696, 183, 187, 232. "Never takes over a row counter higher than the rows it carried" gives deleted IDs out again, against the owner's decision in `INCREMENTAL_SYNC` and today's code. *Change:* the counters are carried. Only one near the greatest value, or one that can't be read, is lowered, with a new catalog ID.
- **B20** [gap, **data**] L368. A photo moved during an unbroken scan is marked missing, since the look-up comes only after a continued one. *Change:* after any scan, a file about to go missing is looked up by its file reference and at its place. A7 judges what is found.
- **B21** [gap] L120–122, 779. A walk that keeps a read open while it waits for its own write can hang itself through the checkpoint. *Change:* no job waits for a write with a read open.
- **B22** [gap] L139, 779. A checkpoint that waits for a reader holds the writer's lock. *Change:* one clause at L779: a short wait (50 ms, again after 100 ms, as `BOUNDED_MEMORY_PLAN` D18 has it), then it gives its turn up.
- **B23** [gap] L129. The middle class of writes can starve behind edits. *Change:* it gets a turn after a bounded number of edits, as a job does.
- **B24** [gap] L552. A helper that hangs without computing (a deadlock) is never ended. *Change:* also when it has neither computed nor read for a minute, but only while it has a file and is not waiting for the app. A read that is still out is not a hang.
- **B25** [contradiction] L527, 907. RM12 and stage 5 each say that the other has the rule for a read that never returns. *Change:* RM12 gets it: the drive does not answer (RM36), the file is not counted as failed, and only that drive's work waits. L907 keeps what stage 5 designs: when a read is given up, and what becomes of its thread, its helper and its open file.
- **B26** [contradiction] L513, 550–551, 728. By the time "several in a row" stops the job, the first files are already stored as failed, though "no file is marked". *Change:* at a file's second crash a new helper decodes a built-in test picture of that format. If that works the file is bad and is stored; if not, the job stops.
- **B27** [gap] L542–553. A helper can outlive the app and keep a photo's file open, and a part-written result could be used. *Change:* a helper ends with its parent, and a result counts only when declared complete. The app opens the file so that others may read, write, rename and delete it meanwhile, and hands the helper that open file. The app's own write to a photo waits until no helper has it.
- **B28** [wrong] L133–134, 780, 783. `VACUUM` does not need every other connection closed in WAL mode; as written, step 9 couldn't run. *Change:* it holds the write lock throughout, so edits stay in the edit log; it needs the room twice; the file shrinks only after older reads end.
- **B29** [gap] L184, 188, 798. After a migration that stops at a bad row, the new build can't open the old catalog, so one bad row locks the user out. "The old catalog stays in use" is true only for the older app. *Change (owner):* damaged rows are repaired first, from the photo or a backup. The rest is listed and, after asking, set aside in a file, and the migration goes on. The old catalog stays. Room is checked before anything is written.
- **B30** [unclear] L181–182. "Keeps its content" can mislead: if the old file stayed in WAL mode, edits made in it between two steps would be lost at the swap. *Change:* say that its log is merged and WAL left first, as the code does.
- **B31** [gap] L157. The new lock file doesn't keep out a build from before it, so two apps could write photos. *Change:* the new build also holds the old `.live` file, and its own connections stop taking it.
- **B32** [gap] L160. The holder's name file can name the wrong process. *Change:* process number with start time.
- **B33** [contradiction] L157, 774–775. A hung reader keeps its connection past the deadline: by RM7 the lock may then not be released, by step 4 it is. *Change:* every file beside the catalog is closed before the lock is released; if a thread hangs, the lock goes with the process.
- **B34** [gap, **data**] L251. A verdict names no value it replaces, so two clients overwrite each other. *Change:* add the verdict. A value that only the import changed is replaced without a question.
- **B36** [gap, **data**] L143, 197, 201. Edits still in the edit log are missing from the backup made before a migration, and the new build can't apply them to the old layout. *Change:* the backup holds the values with the waiting edits taken in (B1, point 6).
- **B37** [gap] L139–141, 146. An edit goes to the log behind a statement declared long. What happens behind a write that only turns out slow, or behind another program's lock, is not said. *Change:* the question is gone with B1, point 1; the line under L139 and "either" in L146 change.
- **B38** [gap, **data**] L210–215, 468–470. A restore doesn't say whether the backup's value or a newer one wins, and data restored for an entry whose data went to another photo is seen by nobody. *Change:* the backup's value is put in place, since the state before is kept (L212). Data for such an entry goes to the photo it names.
- **B39** [wrong] L188. The older app can't say which later changes are missing, since it was built before them. *Change:* "Go back" is a step in the newer app: it lists the changes and writes a backup in the older form. A user who just starts the older app gets no list, and the text says so.
- **B40** [gap] L550, 551. "Hangs" and "crashes" are treated unevenly. *Change:* "crashes or hangs" in both lines.
- **B41** [gap, **data**] L144, 187. The edit log lives across a migration and has no format version, so a newer build could skip an accepted edit it can't read. *Change:* each entry names its format. One that can't be read is kept and told, except a torn last line.
- **B42** [gap] L181, 186. An older build that meets the new migration's files takes the old catalog for none of its own and can't open it. *Change:* the new migration uses its own names for its manifest and its building file.
- **B43** [gap] L143. "What a crash leaves is applied before the first list is read" has no way on when the drive is full. *Change:* the start goes on, with the entries taken in by every reader.

## C. Stage 1: writes, files, preferences, reviews

- **C1** [wrong, **data**] L692–693. SEC-001, 002, 003 and 005 are about the scan and the identity probe, not about the check before a write, and their real fix is nowhere. What happens when the check fails isn't said. *Change:* a scan opens folders without following links and checks each name and file type. The write check cites SEC-128 and compares the file reference. A write that fails it waits, uncounted, until the next listing of the folder.
- **C2** [contradiction] L617, 622, 660, 688. "Every new temp has a new name" doesn't fit the fixed list of names, shortened long names, or a photo renamed since. *Change:* the file name is taken from the record, only if it has the app's form; the folder is not (A29). One new form of name, which the scan knows.
- **C3** [gap] L617–618, 662, 726. The temps of saved copies (`.pg-crop`) and saved search results (`.pg-save`) are in no list; with new names each time they pile up unseen. *Change:* both join RM23's list, are recorded before writing and deleted at the next start, or when the drive is back. The test at L726 names "each name of RM23's list".
- **C4** [contradiction] L399, 427, 758, 177–180. Stage 1's new marks need changes to large tables, whose migration stage 2 builds. *Change:* stage 1 uses small tables of its own, and L399 says "a mark", not "the row gets a mark".
- **C5** [gap, **today**] L66, 668, 734. Preferences that can't be read (a locked file) turn only write-back off, and both detections stay on; a file that doesn't parse leaves even write-back on. *Change:* can't be read: all three off until it can be read. Can't be understood: off until the user turns them on. One bad field in a good file resets only itself; if it is one of the three, that one is off.
- **C6** [wrong, **today**] L218–219, 782, 1128. SQLite's temporary files are on the catalog's drive, no longer on C:. The room check before the catalog is compacted still asks for the system's temporary drive (`lifecycle.rs`, `vacuum_if_owed`). The leftover is named twice, as 1.1.5 in stage 1 and C12 in stage 2. *Change:* L218 names the catalog's drive. Stage 1 repairs the room check, and sees to connections opened before any catalog, with the one opener; C12 leaves L782.
- **C7** [unclear] L749. Stage 1's closing review is worded narrower than RM40, which binds it. *Change:* "all that changed, and the conversion (RM40)".
- **C8** [contradiction] L651–653, 717. A cut is recorded only before its copy begins, but the order of asking and the test need the record when it is asked. *Change:* it is recorded when asked. When its folder is removed, a waiting cut is set aside like the other changes that wait. A backup need not hold it.
- **C9** [gap] L711. SEC-132 (one ext4 volume with two identities, so duplicate rows) is not in parts 1 to 3. It needs a kernel without the UUID call and a missing udev record. *Change:* stage 1: a drive whose UUID neither gives is refused with the reason. It never gets a second identity made another way.
- **C10** [unclear] L198–199. Whether a backup holds every photo or only those with user data: about 10 GB each, or little. *Change:* "every photo with data of the user's, or whose file holds a rating the catalog doesn't". A cleared rating needs its entry, or the import takes the file's back.
- **C11** [gap, **data**] L424–430. RM19 leaves out border marks and writes still waiting. *Change:* border marks go as turns do (A38), a waiting rating stays queued, a waiting turn follows A24.
- **C12** [contradiction] L672, 731. "The pixels are not encoded again" has its TIFF exception only in the test. *Change:* name it in the rule.
- **C13** [gap] L490. RM21 in stage 1 uses RM28, which is stage 6. *Change:* "from stage 6".
- **C14** [unclear] L624, 1067. The Recycle Bin is needed in stage 1 and placed under Later. *Change:* the move to the bin is built in stage 1, for leftovers and kept catalog files; deleting photos, recently removed and undo stay later.
- **C15** [unclear] L644. NTFS rows 3.8b and 3.8c carry the cloud tag, RM16 tests attributes. Both are needed: a cloud folder is itself a reparse point. *Change:* "with the attributes beside the tag: the tag tells a cloud entry from a link, the attributes whether it is online-only".
- **C16** [unclear] L1128. Q-R1 is an open question, not a row. *Change:* "with its option (a)".
- **C17** [gap] L188, 644. `LIBRARY_FEATURES_PLAN` 10.2 (the health panel) is listed, but no text or test has it, and L188's "kept until the user deletes it" needs it. *Change:* stage 1 names the panel (integrity check on request, kept files, newest backup) and tests it.
- **C18** [unclear] L604, 606, 664. Whether RM22 also covers a saved result of the image search. *Change:* a saved search result never replaces a file; comparing pictures is for cropped copies.
- **C19** [gap, **data**] L663, 692–693. No test covers a copy saved through a linked folder into the library (SEC-079, SEC-083), which can replace an original today. *Change:* add the test. Before a write, the resolved path of a temp or a copy is also checked to be under its folder.
- **C21** [contradiction, **data**] L183–184, 677–678, 736. Whether a bad row stops the work or is left out is one text for two cases. The salvage that L678 takes over (`BOUNDED_MEMORY_PLAN` 2.2.7) also deletes the children of lost rows, readable ratings included. *Change:* two rules. A migration follows B29 and leaves nothing out without asking. The repair of a damaged catalog leaves out what it can't read, lists it, and goes on without asking. Data whose photo's row is lost is set aside with its path, or listed by its file's ID.
- **C22** [gap] L434, 487, 681. Set-aside data waits in stage 1 with the waiting finds that stage 2 builds, and the joining of RM19 needs an old row, which a removed photo lacks. *Change:* in stage 1 the file becomes a photo at once and is joined at the end of the scan, with the set-aside data as the source.
- **C23** [gap] L621–622. Whether a rating given to a photo with an unsettled leftover waits, and where the replaced version is kept, is not said. *Change:* the edit stays in the catalog and waits, uncounted. The replaced version gets a recorded name of the app's form.
- **C24** [gap] L204. "Drop by much" has no figure. *Change:* R8; no figure is needed.
- **C25** [gap] Rules without a test under "Done when":
  - Stage 1: undo of a restore; "Also delete my ratings and marks", the list and its button; two photos with one destination, a name too long (SEC-076), an ExifTool failure that passes (SEC-077); a catalog missing beside a backup (L679); L682–685; L701–705; GPU decoding in the static build; the few doors (Q15). The backups' numbers are in M19, linked folders in C19.
  - Stage 2: a withdrawn write; jobs that never starve (L129); an edit on a full drive (L146); the message about another Windows user (L161).
  - Stage 3: the order itself (L266); two folders never share a key (L273).
  - Stage 4: folder, sort and last photo saved at once (L262); IDs and missing values in QML (L864); accessibility (L865); a photo that is marked, not only rated.
  - Stage 6: "Use this disk"; RM33's groups of details; undo of a move (L471); "none of these"; a crop that only pauses a scan.
  - Stage 7: a folder that holds more than the journal explains, and the offer that follows (L327); the drive's row (L342, 989).
  - Hashes: a picture over the memory limit is listed (L573).
  - Tests without a rule: the logon task can be removed from the app (L933); the stated share of drive and processor (L962, M22).

  *Change:* a test for each, in its stage, and a rule for the last two.
- **C26** [gap, **data**, **today**] L668. Turns are written into files even when write-back is off (`queue.rs`, `queue_rotation`), so "leave write-back off" does not keep the app from writing into photos. *Change:* a turn obeys the setting as a rating does, and waits in the catalog.
- **C27** [gap, **data**, **today**] L617, 622. The temp of a border cut has a fixed name. A second cut can overwrite, or on an early error delete, the leftover of a failed first one, which can be the only whole copy (`inplace.rs`, `replace`). *Change:* L622's new names cure it; the test covers an early error too.

## D. Order of the stages

- **D1** [contradiction] L437, 794–795, 944. Stage 2 is finished by a test of a continued scan, which stage 6 builds. *Change:* in stage 2 the scan is run again and takes the finds over, each checked again on disk; stage 6 repeats the test with a continued one.
- **D2** [contradiction] L266, 271, 276, 385–386, 390. RM30's tie "by RM29's order" is always a tie, and RM29 comes a stage later. *Change:* by the exact bytes of the name.
- **D3** [gap] L764. RM30 also needs the merged folders made again, with the keys below them. *Change:* name all three uniqueness rules: `mfolders.key`, `folders(parent_id, name_key)` and `folders_path_key`. `links` need no rewrite if the folder IDs stay.
- **D4** [lost] L362–363, 775. RM27 replaces C4's ranges of IDs, while stage 2 says to build C4. *Change:* "C4, with RM27's finished folders in place of its ID runs".
- **D5** [contradiction] L177, 832, 844. "Nothing left to fill" after a migration, against the first filing in the background. *Change:* except the sort tables and the search file, whose filling shows its progress.
- **D6** [gap] L777. The trace that stage 2 starts with is not kept; its log is in `D:\PhotoGallery\dev\runs`. *Change:* "the saved log is read; if it does not name the transaction, the case is made again on a made-up library".
- **D7** [contradiction] L755, 774, 803, 879, 882, 1132. `STARTUP_PLAN` 8.2 and 8.4 (the close) are given to stage 5, while stage 2 builds them, and the close's limit has no figure. *Change:* both to stage 2; the limit is 5 s after the window has gone (Q6 of that plan). Stage 5 repeats the test on the server.
- **D8** [gap] L755, 1051. V1, V2 and V4 of `FIRST_IMPORT_FOLLOWUPS_PLAN` and part F of `IMAGE_SIZE_PLAN` have no home, and three rows of stage 2's plan list are in none of its steps. *Change:* V1, V2 and V4 to L1051; part F with part E in stage 4; the three rows named in steps 2 and 3.
- **D9** [contradiction] L69, 177, 190, 798, 820. One conversion for stages 2 and 3 excludes "only when its stage is finished". *Change (owner):* the user's catalog is converted twice, after stage 2 and after stage 3, each into a new file with the old one kept. A migration that only adds tables is made in place, with a tested step in the app to go back. The work then runs in this order:
  1. Before any change to a catalog: the one opener, the refusal to convert the user's catalog (S2), the generator of large made-up catalogs (D14), backup and restore.
  2. Stage 1 adds small tables only, in place, part by part (S2). It takes the refusal of two drives with one serial (E18) and the static app's test (N3).
  3. Stage 2 ends with the first conversion. Its new step 10 is J10.
  4. Stage 3 makes the second and largest conversion, with the tables for hashes, pairs, colours and details made empty (S3).
  5. Stages 4 to 7 add small tables only. RM42's test comes before stage 5's design is finished (S8).
- **D11** [gap] L52, 954. Stage 6's speed step needs stage 3. *Change:* L52 says so.
- **D12** [contradiction] L647, 713, 771, 1112. The fix list is deleted at the end of stage 1, though stage 2 needs its items 7, 8 and 13, and it is in no cleanup group. *Change:* it is deleted at the end of stage 2 and stands in L1112.
- **D13** [contradiction] L759–767, 1134. What tells the app's own writes apart is settled in stage 2's design and given to stage 7 as columns. *Change:* a small table (file, origin, journal position) in the scan design, made in stage 7; no column of a large table lies unused.
- **D14** [contradiction] L192, 793, 1130. The generator of a large catalog (8.1) is in stage 3, and stage 2 needs it. *Change:* it is built before the first conversion.
- **D15** [gap] L69, 1015, 1022. What B2 misses must be measured before stage 3, since it decides the table. *Change:* say so in L69.
- **D16** [gap] L66, 69, 580, 948, 1015. The main colours and the file's details have no tables, no stage and no plan, though the gate needs them. *Change:* L69 covers those tables too, and L948 says "lacks anything RM33 names".
- **D17** [gap] L298, 857. The list of folders found by a search has no stage and no test. *Change:* a line and a test in stage 4.

## E. Scans, drives, journal, names

- **E1** [contradiction] L979–980. Stage 7 takes over the web files' rules on elevation, which start a full verification by themselves and ask once; RM18, 38 and 39 say otherwise. *Change:* the rules on hashes move; the automatic verification, the 30-day window and the one-time request don't.
- **E2** [gap, **data**] L346, 447. A journal pass counts as a scan for RM28, but nothing says that a photo with no record counts as found by it. Without that its mark stays old, and long-known copies count as new after a while. *Change:* a photo with no record counts as found by the pass, and the pass notes the mark as a scan does (A35).
- **E3** [gap] L317–318, 367, 515, 939. A full walk could start by itself in three cases. *Change:* a refused resume and a failed walk are still the scan the user asked for. NTFS 3.16 after a rebuild is only offered: L939 says "3.16 as RM38 changes it".
- **E4** [unclear] L316, 988. L316 is untrue before stage 7. *Change:* "From stage 7 on".
- **E5** [gap] L319, 337, 945. A folder with a sound journal but no stored position is told of a gap that never was. *Change:* "A missing position is no gap, and no larger journal is offered for it"; R14 has the message.
- **E6** [lost] L335. *Change:* add the reach of the journals: by one measurement, 320 MB went back 1 to 2 days on C:, D: and F: and 88 days on E:; a computer that is off writes none.
- **E7** [gap] L337–339, 1007. "Four times the present size" and "the next gap" mean nothing for a drive without a journal. *Change:* a fixed size from stage 7's design, asked again at the next scan the user starts. The size is read back afterwards.
- **E8** [gap] L363, 508, 514. What a listing of one folder outside a scan may change is not said. *Change:* a file it doesn't find is looked up by its file reference. If another file stands at its place, A4 decides. If neither is on the drive, it is marked missing at once, since the next scan can be years away. Found under another name: A7 judges the move. Only where a drive can't be asked by reference (ext4) is it stored as gone, and marked missing by the next complete scan.
- **E9** [gap] L310–311, 326, 950, 979. RM44 doesn't name removable drives, RAID, iSCSI, Storage Spaces and virtual disks, volumes mounted inside a folder, or library folders that no longer pass. *Change:* state what the code already refuses, citing D-L10 of `LANE_FORMATION_PLAN`; a folder that no longer passes isn't scanned, and none of its photos is marked missing.
- **E10** [gap] L319, 987. RM18's reread doesn't say what happens to files without a hash. The app already stores the new hash when it writes a rating, but not after a turn or a cut. *Change:* a file without a hash gets one. Every write of the app's stores the new hash, turns and cuts included.
- **E11** [unclear] L512. "1,000 in one run" when a server runs for weeks. *Change:* "since the work last began or was continued".
- **E12** [contradiction] L319, 321. "Walked" against "the MFT read where allowed". *Change:* "scanned" in L319.
- **E13** [unclear] L985, 1005. The helper's two requests leave out making a journal. *Change:* "making or enlarging a journal".
- **E14** [lost] L341. The seconds to read a journal were without acting on it. *Change:* P7.
- **E15** [unclear] L321, 340, 1005. Elevation is asked for "only then", but the MFT read needs it too. *Change:* "For the journal" in L340. L321 adds that the helper starts only for a scan the user asked for or a journal change the user accepted.
- **E16** [contradiction] L270–274, 380, 385, 387. "The same name is decided by the upper-case key" against RM30's two photos: two folders that differ by case must share a key and must not. The exact name in every key would part `Photos` and `photos` on two drives. *Change:* for each level the sort key, the upper-case key, and the exact spelling only for the second of two folders that differ by case in one parent.
- **E17** [gap] L348–349. A second name (hard link) beside the old one reads as a move. *Change:* a move only if the old name is gone. Several candidates are A9.
- **E18** [wrong, **data**, **today**] L950. Two connected drives with the same serial, such as a cloned drive and its original, are merged into one on Windows: the refusal compares devices, and the device is always empty there (`mounts/reader.rs`; `dir.rs`, `Lister::device`). A photo can then be read or written on the wrong drive. `MOUNT_POINTS_PLAN` line 43 says that a cloned disk gets a new identity, which is probably wrong. *Change:* stage 1 tells the two apart by the volumes' GUID paths. Neither is read or written until the user says which one is the library's, since the stored path (`volumes.guid_path`) is only that of the last one connected. The answer is kept by GUID path, and the other drive is refused with the reason. **Needs a test** with two scratch volumes: what a clone does to the serial and to the GUID path.

## F. Grid, search, storage, decoding

- **F1** [wrong] L562. A JPEG goes to the second decoder "only for an error in the file itself", but valid CMYK JPEGs need it too and would be stored as failed. *Change:* when the first decoder refuses the file, because it is damaged or of a kind it doesn't take.
- **F2** [lost] L66, 581, 1015. The passes that make placeholders also read originals, and the gate on E: doesn't hold them back. *Change:* "E: waits for its next full read until the storage, the shared read and the list of facts are settled." It holds back background passes that read originals; thumbnails made for viewing go on.
- **F3** [contradiction] L181, 820, 821. `links_name` can't be dropped and its space used again when the migration makes a new file. *Change:* "it is not made in the new file (W10), which saves 6.4 GB".
- **F4** [unclear] L283, 435, 904. "Photo IDs" don't exist in RM8. *Change:* link IDs for names, file IDs for what is in the picture; the server turns file IDs into entries.
- **F5** [gap] L292, 298, 301. Nothing feeds folder names into the search. *Change:* a second table of changed folders, beside that of the changed links.
- **F6** [gap] L294. FTS5 is a build flag for all connections; how it stays off the others is not said. *Change:* the fork takes FTS5 out of the list that starts with every connection, and only the search file's opener starts it.
- **F7** [gap] L272, 819. RM29's key takes 4 GB only if keys are as short as names, and up to about 12 GB with a column too. *Change:* the key is in the index only, unless a measurement asks for a column. ICU4X's key length is measured first.
- **F9** [gap] L846, 873. Targets for a filing and for the start are named but don't exist in the plan. *Change:* both are set before they are measured (M22).
- **F10** [unclear] L224. A row is drawn 0.79 to 1.24 times the height asked. *Change:* "the row height asked for, times the screen's scale".
- **F12** [gap] L245, 247, 863, 874. F5 is in RM9 and not in stage 4, and whether it lets go of a rated photo isn't said. *Change:* "F5 opens the list again".
- **F13** [gap] L249. The stored numbers grow with the clients. *Change:* B7.

## G. References, words and the cleanup

- **G1** [unclear] L854, 1131, 1143. `STARTUP_PLAN` numbers 6.2 twice. *Change:* "6.2 of 'Phase 6 as the order uses it' (changes are saved at once)" at all three places.
- **G2** [unclear] L655, 678, 774, 781–783. Bare numbers can be read as another plan's rows. *Change:* "`STARTUP_PLAN` 7.2" to 7.5; "`BOUNDED_MEMORY_PLAN` 2.2.7" and 3.1.8.
- **G3** [unclear] L774, 779. "The log is emptied" can be read as the edit log. *Change:* "SQLite's write-ahead log", with a row in the word table.
- **G4** [wrong in part] L168. Not all rechecks every 30 s go with the lock. *Change:* only those that wait for another instance's lease. The recheck of a removal kept for an unfinished write, and that after an error, stay.
- **G6** [unclear] L754, 853. Which part of `VALUE_PROVENANCE_PLAN` phase 7 is stage 4's. *Change:* "the rest of phase 7 (no automatic WRITE, enums, text from files), and its IDs where they cross to QML (L864)".
- **G7** [gap] L756, 809, 939. The plan lists of stages 2, 3 and 6 don't point to their rows of the memory plan. *Change:* the pointer of L642.
- **G8** [unclear] L808, 1113. *Change:* "A1 (W10)" for the item of `CATALOG_SIZE_PLAN`.
- **G9** [contradiction] L1129, 1147. `folders.file_ref` is closed (Pre-2.6) and open (2.1.17); the schema has answered it. *Change:* close 2.1.17 too.
- **G10** [wrong] L1133, 1134, 1145. "The journal's part of 8.6" and `detachable()` in 1.6.8 have no content after RM37 and RM39. *Change:* strike both and keep the rest of the two rows.
- **G11** [wrong] L1138. Row 2.3 goes to `OPEN_ITEMS`, though RM10a replaces it. *Change:* closed by RM10a.
- **G12** [contradiction] L645, 1109. `VOLUME_OFFLINE_PLAN` 6.8 has two homes. *Change:* L1109 "6.8, the write states and the rows of J12 to stage 1".
- **G13** [gap] L1138. *Change:* name what is left of `STARTUP_PLAN`: the timing of 1.1, 1.2 and 2.2; the windowed looks of 1.3, 4.2 to 4.5 and 5.3; the two scenarios of 4.2; 5.4 and 5.5.
- **G14** [lost] L1063, 1118, 1124. `PLAN`'s decisions 3 (mirrors) and 4 (heavy crops) and the trimming of 6 are not under Later. *Change:* all three go to L1063's "Needs". L1118 and 1124 don't claim to be complete; the cleanup's step 1 is the safeguard.
- **G15** [gap] L1113. `CATALOG_SIZE_PLAN` B5 has no home. *Change:* to `OPEN_ITEMS`, with A3 and A4.
- **G16** [unclear] L1052, 1136. The Alongside row for the memory plan is narrower than its rows. *Change:* "tests, lints and small rows".
- **G17** [gap] L939. "Use this disk" is missing from stage 6's plans. *Change:* `MOUNT_POINTS_PLAN` "steps 3, 7 (what is left) and 8".
- **G18** [wrong] L1110. The lanes have at least 26 open rows, not 20. *Change:* "Their open rows:", without a figure.
- **G19** [gap] L1153. When a plan under Alongside becomes live. *Change:* "when its stage, or its work under Alongside, starts".
- **G20** [unclear] L954. "The other W rows, the other L rows" takes in rows done earlier. *Change:* "the W and L rows that no stage has named yet, but W9 (RM35)".
- **G21** [unclear] L41, 366, 429, 481, 502, 536, 580, 651, 656, 664, 782, 916, 950. Words used but not explained. *Change:* rows in the word table for set aside (the user's data only; indexes are "left out", a file is "kept under another name"), cut and crop, renumbered drive, verdict, lane, root, placeholder and image key. L536 "Before a new probe is allowed".
- **G22** [unclear] L23, 914, 916, 917, 1108. IDs without their file. *Change:* O27 and O4 are `WEB_CLIENT_TECH_DECISIONS`', RV-0532 and 0533 `CODEBASE_REVIEW_VALIDATION`'s, F-48 `REFACTOR_LEDGER`'s; RM14 stands under Hash and pair storage.
- **G23** [gap] L883, 906. What happens after the third restart, and at logon on Linux. *Change:* added to the list in L906, with I4.
- **G24** [wrong] `VIDEO_PLAYER` lines 39 and 910 say that the pinned FFmpeg must not be distributed because of libzvbi. The present build is made without it. *Change:* correct both lines in the plan; L86 of the roadmap is right.

## H. Missing or changed statements

- **H1** [wrong] L66, 670. "Neither unreadable preferences nor `pg-driver` turns them on" reads as true today, but `pg-driver` turns every feature on. *Change:* that `pg-driver` obeys the settings (L670) is among the first changes of stage 1, with Q2. "Until then `pg-driver` runs no job on that catalog."
- **H2** [lost] L501. *Change:* add RM12's principle, for causes added later: a retry waits for its cause to be gone, and a timer is only the fallback.
- **H5** [wrong] L559, 564. "GPU decoders" reads as all of them, and the equal pixels as proven. *Change:* L559 says "the GPU decoders measured". L564 says that no such test exists yet: equal pixels were seen with another build of libjpeg-turbo, not with the app's own and not on Linux.
- **H6** [lost] L591–593, 700. RM25's list can be taken for a whitelist, and what plays today beyond it would stop. *Change:* "It is what both builds must play, and no whitelist refuses the rest."
- **H7** [gap] L207. The second disk has no default. *Change:* the app proposes a folder on the other physical disk with the most room (E: on the user's computer). Another partition of the catalog's own disk is no second disk, since both fail together; the app says so when one is chosen. Q8 on knowing it again.
- **H8** [contradiction] L198, 644. `LIBRARY_FEATURES_PLAN` 10.1, listed for stage 1, says that a backup is a copy of the catalog and restores by swapping it. *Change:* "and not a copy of the catalog" at L198.
- **H10** [gap, **data**] L432. "Only where the match is certain" has no meaning given. The same folder and name is not enough: a photo parted by the old rule looks like one that was deleted and later replaced. *Change:* certain is what A1 lets pass without a question.
- **H12** [lost] L633. *Change:* the spikes that passed decoded in the player's own process and don't count as RM42's test.
- **H14** [gap] L157. The present lock files could be taken for the new one. *Change:* "The lock is a new file. Neither `.live`, which every connection holds shared, nor `window.lock`, which lets the app go on when it can't be taken, can serve. `.live` is held beside it only to keep out builds from before the lock" (B31).
- **H15** [gap] L525. Why a drive has two limits is not said, so one could be dropped. *Change:* "20 of the last 1,000 stops a drive that fails often. 1,000 in all stops one that fails 1 file in 200, which the first limit misses."
- **H16** [lost] L5–6. *Change:* "The rules RM1 to RM44 are the owner's decisions; only the owner changes them."
- **H17** [gap] A reader can take a rule for what the app does today, and be harmed until stage 1 is built. *Change:* O5's sentence, and beside it a short list, "Until stage 1 is built": `pg-driver` turns the detections on (H1); the image search sends the photo's position (Q2); removing a library folder deletes its ratings; a second cut can destroy the leftover of a failed one (C27).
- **H19** [lost] L6, 301, 809. *Change:* L809 "its 7.16, fed as RM13 says and not by its own change feed"; L6 "None of the plans is corrected yet."
- **H20** [wrong] L356. "Every move" is wider than the test. *Change:* I9.
- **H23** [wrong] L199, 258. *Change:* the 100 MB is "by a made-up backup"; the scrollbar "may be" approximate.
- **H25** [wrong, **today**] L701, 711. Nine findings are refused "since the app has no memory caps", which any future cap would undo. Two defects behind them are real and need no cap. *Change:* "refused by the owner's rule: the app has no memory caps; what it keeps must not grow with the library", stated under Rules. Not refused, and done in stage 1:
  - SEC-014: `read_keep_times` (`crates/platform/src/file.rs`) takes memory for a whole file in a way that ends the app when there is not enough. It must be an error.
  - SEC-058, 061 and 121: the image search keeps the whole file of every result in memory while the search is shown (`crates/app/src/yandex/images.rs`), up to 100 MiB each. The files go to disk; only the grid's pictures stay in memory.
- **H27** [contradiction] L41, 215, 737. "All of the user's data" is restored includes waiting writes, which RM20 doesn't queue. *Change:* L737 "with every rating, verdict and mark, and the turns that RM20 allows (B10)".
- **H28** [lost] L1118. The shared decode also changes two owner decisions in `PLAN` (thumbnails 2026-10-30, borders 2026-11-01). *Change:* L1118 says so, once the owner confirms the shared decode (L949).
- **H29** [wrong] L979. Rows 1.10 and 1.11 of `NTFS_MFT_SCAN_PLAN` wrongly say "built". *Change:* correct them in the plan.
- **H31** [gap] L308–312, 951. RM44 changes only Linux's list of file systems, but ext2 and ext3 share ext4's number. *Change:* test the type's name in `/proc/self/mountinfo`. The exception for the tests, which run on overlayfs, needs a stated switch.
- **H32** [unclear] L258, 830. A filtered list's file is by the letter forbidden by RM11. *Change:* L258 "no list is saved to disk, except the few matches of a narrow filter, for as long as its view is open (stage 3)".
- **H35** [lost] L107, 1043–1044. *Change:* "`VALUE_PROVENANCE_PLAN` phase 8's fuzz run is RM40's weekly one", so it isn't built twice.
- **H37** [unclear] L548, 1109. *Change:* the helpers are as many "as the app has decoding threads before this change"; decision 8 of `MOUNT_POINTS_PLAN` (cloud folders) is replaced by RM16.

## I. Facts about Windows, NTFS, cloud files, libraries and formats

- **I1** [gap] L397, 400, 708. The test for an online-only file can miss one as written: Windows may hide placeholders from a process, `RECALL_ON_OPEN` shows only in listings, and opening may already download. The same bit is `FILE_ATTRIBUTE_EA`, so a local photo with extended attributes might look online-only. *Change:* every process that lists or opens exposes placeholders. The mark comes from the listing. The opener lists that one name again, then opens it and checks `OFFLINE` and `RECALL_ON_DATA_ACCESS`. The probe of L708 covers a file with extended attributes.
- **I2** [gap] L398, 708. Listing a cloud folder can make the provider fetch names, so it can wait long, or seem to succeed with only part of them. A listing that fails is already covered (L514). *Change:* after a listing that may be partial nothing is marked missing, and the probe finds out how to tell.
- **I3** [unclear] L404–405. "Piece by piece" and the cancel are stated before the probe of L709 has shown them. With some providers an ordinary read fetches the whole file; for a download by pieces no document says it. *Change:* "where the provider allows it"; the cancel closes the file.
- **I4** [gap] L883. The logon task's defaults stop the server after 72 hours and on battery, and give it low priority. *Change:* no time limit, both battery settings off, priority 4. Its restart needs a test with a kill and with a panic.
- **I5** [gap, **data**] L666, 906, 932. A server without a window gets about 5 s at the end of the session, can't ask for more, and isn't told at all unless it has a hidden top-level window. *Change:* stage 5's design gives it one, and every accepted edit is on disk before that.
- **I6** [wrong] L340, 1007. That a larger journal keeps its ID isn't documented, and the size set may not be the size asked for. *Change:* the size is read back. L1007 "a larger one loses no change, whether or not its ID stays"; a new ID is taken over after the old journal is read to its end.
- **I7** [wrong] L335, 337. The causes of a gap leave out a journal that was deleted, made again or is being deleted. *Change:* add them. A larger one is offered only when the position was overwritten; "being deleted" waits.
- **I8** [gap, **data**] L346–355. The close record can come after the delete, so a plain move can miss "after the copy was finished"; removing one of several names isn't a deleted file. *Change:* the 10 s count from the last record that changed data or times, and a delete before the close is accepted.
- **I9** [wrong] L356. The journal reports a rename as two records too, so that isn't the reason against the change notification. *Change:* a full buffer is thrown away, and it says nothing of the time the server was stopped. "It reported each kind of move tested as two operations."
- **I10** [gap, **data**] L378, 400, 796. Two names that differ by case can also stand in an ordinary folder, where a path opens only one of them; viewing and import then read the wrong file. *Change:* the one opener of originals compares the opened file's reference, for reads too, and else opens by reference.
- **I11** [unclear] L382. NTFS's order in a listing is usual, not guaranteed. *Change:* the scan checks it.
- **I13** [gap] L624. Whether a file goes to the Recycle Bin also depends on its size and the bin's settings, the server has no window for the question, and Linux isn't named. *Change:* the move to the bin is asked for so that it fails rather than deletes for good; the window then asks, and the server never decides that by itself. On Linux it is the desktop's trash. Test a file larger than the bin.
- **I14** [gap] L553. "No network" needs an AppContainer on Windows, and Linux isn't named. *Change:* an AppContainer with no capability on Windows; on Linux seccomp and Landlock, or a namespace of its own. Test FFmpeg's DLLs and GPU decoding inside it.
- **I15** [gap] L406. Downloads and removals of local copies may leave journal records and must not count as changed photos. *Change:* size and date are compared first, then the attributes are read again, not the content. **Needs a test** with a real cloud folder: which records a download leaves is documented nowhere.
- **I16** [gap] L536. *Change:* each probe has a thread of its own.
- **I17** [gap] L157–167. *Change:* a refused lock is tried again for a few seconds, as a crashed holder's is freed late; a holder in a hung read keeps it; that WSL doesn't see it is assumed, and stage 1 tries it.
- **I18** [wrong] L595. H.263 is in the static build, through other decoders. *Change:* strike it; name it on RM25's list only if the recipe enables it by name.
- **I19** [contradiction] L271–274. Names other than by case can share a sort key too (`1` and `01`, two forms of `é`). *Change:* E16; the key is built level by level.
- **I20** [gap] L295–297. FTS5's trigrams find nothing for fewer than three characters, and L296 has a rule for one only. *Change:* for two, the way of `BOUNDED_MEMORY_PLAN` 7.16.
- **I21** [gap] L594, 600. AV1 on the GPU needs FFmpeg's own decoder beside dav1d, and the static build has neither. *Change:* it gets both.
- **I22** [gap] L636. Dolby Vision profile 5 is not the only one without a usable base layer. *Change:* add AV1's 10.0.
- **I23** [gap] L671–672. What "the colour profile" is by format isn't said. *Change:* a JPEG's Adobe marker and EXIF colour space and a PNG's colour chunks are kept; BMP needs the app's own code; a TIFF is sent as a JPEG (C12). The test compares colours, not only pixels.
- **I24** [unclear] L698. Qt 6.12.0 does read the variable. *Change:* drop "once Qt's source shows it". Its value must not contain `file` nor be empty, and the app hands over an open device.
- **I25** [unclear] L695. *Change:* one clause: a plain-path attach is read-only only with `ENABLE_ATTACH_WRITE` off, and URIs are off in the opener.
- **I26** [gap] L86, 1062. How the Visual C++ runtime reaches the user: its DLLs may not be shipped with a program under the GPL. *Change:* L1062: the app's installer runs Microsoft's own, and the DLLs are not in the package.
- **I27** [unclear] L559, 564. A progressive JPEG with missing scans is smoothed, so its lossless copy differs. *Change:* one clause; no test of equal hashes uses such a file.

## J. Work without a home, or in two stages

- **J1** [unclear] L759, 938, 975. The scan tables NTFS 1.15 and 1.16 are named by stage 7's whole plan, though stage 2 builds them. *Change:* name both in stage 2; stage 7 takes "what stages 1, 2, 3 and 6 leave".
- **J2** [contradiction] L794. Stage 2 promises new files on screen during a scan; telling the window is stage 7. *Change:* "is in the list when its folder is opened again".
- **J3** [contradiction] L643, 774. Stage 1 takes the whole Shutdown section, whose steps need stage 2's threads. *Change:* stage 1 takes "Closing the window" and "The operating system ending the session", on today's worker; stage 2 the steps.
- **J4** [unclear] L1045. The check of phase 7 of `SENTRY_PLAN` on a real dump waits for stage 5, and the plan's own order of phases doesn't hold. *Change:* say both.
- **J5** [unclear] L754, 853. `IMAGE_SIZE_PLAN`'s type changes in stage 2 and its readers in stage 4. *Change:* one marked place turns "unknown" into the present layout's square until stage 4.
- **J6** [gap, **data**] L362–364. A deleted folder is never finished, so its photos are never marked missing. *Change:* at the end of a complete scan a known folder neither finished nor skipped, and under no skipped one, is gone. The test covers a folder deleted or moved, with folders inside.
- **J7** [contradiction] L371, 944, 954, 1051. The listing file's size is measured with L3 and O10, which come later. *Change:* both come first in stage 6, step 1.
- **J8** [gap] L1051. Some G and O rows are of use only before a stage. *Change:* O8 and O13 are built for the listing file, with L2; O2, O11, O14 and O27 with G1 in stage 2, step 6.
- **J9** [wrong] L1158. "Open questions: None" is not so. *Change:* this table:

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
- **J10** [gap] L102, 753, 785. The messages between window and catalog, and parts 4 to 6 of `GUI_THREAD_PLAN`, have no step in stage 2. *Change:* a new step 10: the messages, an edit not yet stored shown as waiting, the file work still on the window's thread moved off it, a blocking call from that thread refused, each with a test. The plan is rewritten before step 5.
- **J11** [gap] L811. The Linux check of `GRID_LOAD_PLAN` (R6) has no home; what is left is a cold measurement. *Change:* to `OPEN_ITEMS`.
- **J12** [gap] Smaller rows without a home, or with one in `OPEN_ITEMS` where a stage changes the same code. *Change:*
  - the folder dialog's start folder, "Not planned anywhere" of `IMAGE_SIZE_PLAN`, and the handler that held the window for 823 ms: to `OPEN_ITEMS`;
  - `FOCUS_LEDGER` 5.3.5: stage 6, step 4;
  - `VOLUME_OFFLINE_PLAN` 4.8, 10.11 and 13.12: stage 1, which changes the same code;
  - phase 9 of `VALUE_PROVENANCE_PLAN`: for each phase, with its stage;
  - error reports: "from every process, the helpers included" (L908);
  - the elevated helper lies in a folder the user can write to: L1062 needs an installer that puts it in one only an administrator can.
- **J13** [unclear] L321. By the letter the MFT is read also for a small folder, about 8 minutes on E:, and the first scan isn't named. *Change (owner):* the MFT is read where it is quicker, decided from known counts (the folders to scan against the files on the drive), not from an estimate of time. Both must give the same result (K1). This holds for the first scan too, and the folders of one drive share one read.
- **J14** [contradiction] Rows that two stages take. *Change:*
  - `TYPE_MISMATCH_VALIDATION` 1 (L755): whole in stage 4, which replaces the saved last photo;
  - `LIVE_SCAN_VIEW_PLAN` 8, 9 and 10 (L976): in stage 4, as far as they are page reads, the tree and the counts;
  - `VALUE_PROVENANCE_PLAN` 0 (L107, 754): the fuzz targets that decode whole pictures in stage 1, the rest in stage 2;
  - its phase 2 (L581, 754): the time zone from the file is the shared read's, in stage 6;
  - its phase 7: G6;
  - `CATALOG_SIZE_PLAN` D1 (L764, 808): its order in stage 3; its rule for names that differ by case is replaced by RM30;
  - `IMPORT_FAILURES_PLAN` 5.1: in stage 2 only, so L938 says "but 5.1";
  - `NTFS_MFT_SCAN_PLAN` 1.12d and 1.13: dropped, they are `VOLUME_OFFLINE_PLAN`'s; 2.1 and 10.3b: stage 6, step 1.
- **J15** [gap] Rows that a rule closes without the roadmap saying so. *Change:* a second list of closed rows after L1148:
  - `LIVE_SCAN_VIEW_PLAN` 2 (but its tests) and 3: RM19;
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

- **K1** [contradiction] L1006. The MFT read and a walk don't give the same sizes and times where a listing is stale, by the owner's decision of 2026-12-02. *Change:* equal in files, links, folders, failed and skipped folders, by file reference; sizes and times differ only where the listing is stale.
- **K2** [contradiction] L374. Leaving the indexes out also holds for a first import that goes on after a stop (D7, built). *Change:* "needs an empty catalog, or a first scan that goes on after a stop and whose files are the catalog's only ones".
- **K3** [gap] L551. What starts the job again after "the app has a problem" isn't said. *Change:* "It goes on when the user asks, or with a new version of the app."
- **K4** [unclear] L535, 1110. *Change:* L1110 says that RM36 changes D-L2, D-L4 and D-L12 of `LANE_FORMATION_PLAN`.
- **K5** [unclear] L509, 1110. *Change:* L1110 says that RM12 replaces D23 of `LANE_TOTALS_PLAN`.
- **K6** [wrong] L1111. `IMPORT_TRACING_PLAN`'s decisions are Q1 to Q9; D-1 to D-11 are defects. *Change:* move Q1 to Q9, and what the code cites of D-1 to D-11.
- **K7** [gap] L766. When a resume is refused doesn't name other access rights, which the plan has decided. *Change:* "(another drive or library folder, other access rights, another build's scan version; for the journal pass also another journal or a lost position)".
- **K8** [contradiction] L371, 954. L3 needs up to 12 cold runs on E:, with E: dismounted before each, against the owner's decision not to time cold walks. *Change:* a question for stage 6 (J9).
- **K9** [unclear] L772. "Never worded text" could drop what Windows, ExifTool or FFmpeg said, which the owner keeps. *Change:* "What they said is kept as recorded, as a value beside the code."
- **K10** [unclear] L1080. *Change:* "(RM31, RM32)": `GPU_BATCH_FEASIBILITY`'s scaled hashing is replaced too.
- **K11** [contradiction] L252, 914. "Versioned edits" are listed as kept, but RM9 changes them. *Change:* moved to "Changed": "edits that name the value they replace, and turns that are added (RM9)".
- **K12** [unclear] L1049. `NIGHTLY_AND_BUILD_FLAGS_PLAN` D1 rests on one processor only, which RM41 ends. *Change:* "a flag that needs a newer processor is chosen again with the oldest one supported (Later)".
- **K13** [unclear] L113. RM35 reads as if triggers kept stage 3's counts during an import, against G4 and G11 of `PAGED_GRID_PLAN`. *Change:* the filing adds the counts, "and a trigger only when a filed photo changes or goes".
- **K14** [unclear] L893. *Change:* "One program or two. One so far: `gallery serve` in `WEB_CLIENT`, and the decision of 2026-10-30 in `PLAN`; two only if the owner agrees." It belongs to stage 5's design.
- **K15** [gap] L395, 401. *Change:* the online-only photo has "a badge of its own, not the cloud with a slash of a drive that is away".
- **K16** [unclear] L898, 914. "Keep-awake, off by default": only the permanent setting is off. *Change:* the computer is kept awake during batch work, "with a permanent setting, off by default".
- **K17** [gap] L237. *Change:* the session's last photo is known by "its place, and the file's identity and creation time".

## L. Figures

- **L1** [wrong] L1018. The final size of the catalog leaves out RM29's key, RM33's details and the sort tables, and counts B2 and B3 as certain. *Change:* one sentence for all places: about 93 to 111 GB, calculated; without B2 and B3 16.5 GB more.
- **L2** [wrong] L862. "At present 120 s" was one query outside the app, stopped at a cap, on 2026-12-01. *Change:* say so.
- **L3** [wrong] L711. The 95 count defects without duplicates, the "nine" with them; the nine are six defects. *Change:* count both alike.
- **L4** [unclear] L579. *Change:* the cache's limit is 5% of the drive, between 1 and 50 GiB, so 50 GiB here; the 5% of the library holds at the default height only.
- **L5** [unclear] L58, 287, 476, 1063. The embeddings are 226 GB in one place and 225 in the other, and calculated figures aren't marked. *Change:* 226 GB in both; "calculated" beside it and beside the 7.8 GB; "1 to 1.5 minutes" in L476.

## M. "Done when": tests that are wrong, or prove nothing

- **M1** [contradiction] L190, 848, 970, 1029. The user's catalog is converted only when a stage is finished, but stages 3 and 6 and the hash storage are finished only after work on that catalog. *Change:* those points are marked "after the conversion", and L190 names the hash storage too, which is no stage.
- **M2** [contradiction] L52, 948, 1016, 1029. The hash storage and stage 6 wait for each other. *Change:* stage 6 waits until the storage is built and its tests on made-up data pass. The run over E: is the last point of both.
- **M3** [contradiction, **data**] L428–429, 488, 720–722, 733. The test wants one row "with the old data" for a photo saved over, while RM19 drops its turns and L733 asks that no turn is lost. *Change:* each photo has one row, with the new rating and the old verdict and fix mark. The one on the renumbered drive keeps its turn. For the one saved over with another picture, a turn that waits is not made and the user is asked (A24).
- **M4** [wrong] L870–872, 963. "The same" counts for 10,000 and 10 million can't be equal. *Change:* a limit written in the test, from the window's and the rows' height. L963 also says "the process that owns the catalog".
- **M5** [unclear] L793. A measured time that "does not grow". *Change:* "no transaction passes its bound in rows; 99% stay in their bound in time".
- **M6** [contradiction] L834, 847. "Shown" in stage 3, while the app doesn't use the pages yet; "rare" has no number. *Change:* "given". The number is the point where RM13 changes from the index to sifting, once measured. Say whether the first read is from the drive.
- **M7** [contradiction] L992, 997, 998. Tests without a journal stand under "with an active journal". *Change:* "unless a point says otherwise".
- **M8** [contradiction] L658–659, 733. A write that failed on a locked file is tried again "at the latest at the next start", which can be weeks away once the server runs for weeks. *Change:* the rule changes, not the test: a held file waits as in RM12, a read-only one counts as "access refused".
- **M9** [unclear] L688, 742. The test wants a row with a foreign temp path "refused", but by the rule its folder is ignored and the write is made. *Change:* a row with a bad name is refused by every writer and deleter and reported. One with a foreign temp path makes nothing outside its photo's folder be opened, written or deleted.
- **M10** [wrong] L594, 743. No encoder exists for WMV3, VC-1, Sorenson 3, MS-MPEG-4 v1 and WMA Pro, Lossless and Voice, and CI has only the shared build. *Change:* samples for those are kept files that may be redistributed, never the user's. RM25's list names versions, not only families. "With its sound" counts the sound the player hands over. CI builds the static one too (N3).
- **M11** [gap] L1033. "No more than before" needs a figure taken before, and the grid may not exist yet. *Change:* the same made-up catalog with and without hashes.
- **M12** [gap, **data**] L717. The kill test passes if the rating or cut is forgotten. *Change:* "what was asked is made exactly once, still waits, or its refusal is told". For cropped copies: no part of a file is left, and the result says which copies were not made. Needs C8.
- **M13** [gap, **data**] L926–927. The same for the server: accepted edits that are lost but reported pass. *Change:* an answered edit is stored; only one that was never answered may be reported as not done.
- **M14** [gap, **data**] L800. Refusing every entry of the edit log passes. *Change:* each is applied, a turn once, and refused only for a stated cause: the photo is gone, its catalog or version no longer matches, or another client changed the value meanwhile. Each refusal is told.
- **M15** [gap] L845. Making the search file again after every stop passes. *Change:* made again only for another catalog ID, another key version, or a mark above the catalog's (B12, B17).
- **M16** [gap, **data**] L736. "Every rating it can read" can't fail. *Change:* the test damages known pages, leaf and inner, of `files`, `links` and the rating tables, and knows what was on them. Every rating, verdict, mark and turn whose own row can be read is kept or set aside with its path, and the rest is listed.
- **M17** [contradiction] L251, 930. Last-write-wins passes the test that RM9 forbids. *Change:* the second edit is not stored; its user sees both values and chooses, and then both clients show the chosen one. Two turns are added. "A kept notice", since a passing one may be lost (L248).
- **M18** [gap] L547, 553, 728. The helper test covers the import only. *Change:* every use of L547 is tested; the rights are Q3.
- **M19** [gap, **data**] L202–205, 217, 737–741. Backups' numbers, the reading back, the warning, and that jobs go on by themselves have no test. *Change:* add them; the test changes some data each day, since an equal backup is dropped.
- **M20** [gap] L960. "Opened once" passes with three decodes. *Change:* opened once and decoded once; twice for a JPEG that goes to the second decoder.
- **M21** [gap] L872. The list of what still grows names no place, and a short list passes. *Change:* it stands in `BOUNDED_MEMORY_PLAN` and is checked against heap profiles at 1 and 10 million photos.
- **M22** [gap] Targets that are not stated or can't fail. *Change:*
  - L790: a made-up library on a hard disk, with a catalog of the user's size;
  - L803: 5 s after the window has gone (D7);
  - L846: a turn of the filing keeps to its bound; the file cache is emptied first (`tools/purge.ps1`, elevated);
  - L862: the filter counts meet the target written for them;
  - L873: names `PAGED_GRID_PLAN` and `STARTUP_PLAN` for its targets; the first pictures need a figure (J9);
  - L962: the share of drive and processor needs a figure (J9);
  - L969: measured and written before item 1 begins, and accepted by the owner;
  - L994: 5 s, marked as a test's target;
  - L1034: compared object by object with the estimate of L1.
- **M23** [gap] Test tools that the tests need and no stage builds in time. *Change:* a table of tools, each with its first stage:

  | Tool | Stage |
  |---|---|
  | A kill at a named step, in a child process, for each step of a write, migration, removal, scan batch and the search file | 1 |
  | One fake drive for the walk and the passes: goes away and returns, changes its serial, gives a chosen error, hangs, holds a file, reports its file system and room | 1 |
  | A clock that the test sets | 1 |
  | The made-up catalog, one folder of 1 million photos included (D14) | Before the first conversion |
  | A folder on NTFS that tells case apart | 2 |
  | A scratch volume on a virtual disk that only a test can make the app accept, and a recipe that runs the elevated tests | 2 |
  | A second client without a window | 5 |

- **M24** [gap] L959. RM12's table also needs a forced decoder, a full disk and a failed worker. *Change:* add them, and one more run of each row with a restart in the middle, with the same tries and due time.
- **M25** [unclear] L966. "The right data" is not stated for the nine cases. *Change:* a table of results in the plan, derived from RM19, 21, 28 and 43, each with and without fingerprints, before the code.
- **M26** [gap] L745. How a test gets an online-only file. *Change:* the fake drive marks files, and the test makes real placeholders through Windows' Cloud Filter interface. Whether that works in CI needs a try.
- **M27** [gap] L925, 931, 932, 1005. What is done by hand, elevated or with a second account isn't said. *Change:* say it: a real logon and the end of the session by hand; another Windows user made and removed by an elevated test; the consent window by hand.
- **M28** [unclear] Smaller faults of the tests. *Change:*
  - L722 lists the ways programs save: in place; a temp renamed over it; `ReplaceFile`; a backup by renaming; deleted and written again; each with the creation time kept and changed;
  - L789: the opener gives a connection that can write only to the writer, the checkpointer and the preparation, and a write on any other fails;
  - L801: its own caller gets the error, with nothing of it stored;
  - L802: with a write held for 60 s by the test;
  - L923–924: the workspace crates it may depend on are listed in `tools/crate-layers.txt`, and indirect dependencies are checked too.
- **M29** [gap, **data**] Work that no test covers. *Change:* stage 1: a write whose temp name is taken by a file or a link touches neither; of two rows parted earlier a certain pair is joined and an uncertain one only listed; the end of the session (L666); declared sizes (L701); text direction (L704). Stages 4 and 6 are in C25.

## N. Open rows of ledgers and reference documents

- **N1** [gap, **data**] L232, 402, 744. The thumbnails of online-only photos are also lost when the cache starts over: another layout, schema, picture version or catalog ID, or a damaged cache. *Change:* they are carried over, and the test covers it.
- **N2** [gap, **data**, **today**] L511, 948. A file that has grown since its scan, but is quiet while it is read, is stored as if it were the scanned one. *Change:* size and time are asked from the open file before and after the read. If those two differ, it waits (L509). If they agree but the scan's are older, the open file's are stored together with the result.
- **N3** [gap] L743, 600, 1062. Stage 1's test needs a static `gallery.exe`, which was never linked from the present sources and is planned for the release. *Change (owner):* the static app plays videos in stage 1. After that it is built and tested automatically whenever Qt, FFmpeg or the video player changes, and at every release. The static build moves there from Later.
- **N4** [contradiction] L1093, 1107. Questions that stage 2's design must answer are sent to `OPEN_ITEMS`; still open are the window's writes thread and `Settling`. *Change:* L1107 "those on stage 2 go to its design".

## O. Language

- **O1** [unclear] L231, 348, 368, 380, 381, 389, 439, 445–449, 763. "ID" is the drive's in one sentence and the catalog's in the next; only the catalog's can be "higher" in L447. *Change:* "file reference" for the drive's number, as in L229, with a row for each in the word table. It goes in before the other changes.
- **O4** [unclear] L262. *Change:* "saved right away, without waiting for a list".
- **O5** [unclear] Rules. Nothing says whether a present-tense sentence is built. *Change:* after L17: "The rules say what holds when their stage is built; the State column says what is built." L624 loses "(to build)", L594 gets "at present".
- **O6** [unclear] L201. "Or at the next start" and "where the catalog can be read" have two readings. *Change:* a daily backup that was missed is made at the next start. Only a repair goes on without a backup (B11); before a restore an unreadable catalog is copied aside as a file.
- **O7** [unclear] L259–261. *Change:* "is copied into `PAGED_GRID_PLAN` first" is still to do; "7.9" names its plan.
- **O8** [gap, **data**] L317, 362, 369, 419, 447, 615, 795, 989. "Full scan", "complete scan" and "full rescan" aren't defined; read wrongly, files are marked missing too early or finds wait for ever. *Change:* "Complete scan: a scan of one library folder walked to its end, stopped and continued or not. A drive is scanned completely when each of its library folders is. Full scan: a complete scan that was not continued after a stop." L447 says "every library folder of its drive".
- **O9** [unclear] L198, 228, 235, 501. "Place" is a sort position and a path. *Change:* "volume and path" where a backup or a library folder is meant.
- **O10** [unclear] Sentences with two readings. *Change:*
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

- **P1** [wrong] L135, 362–363. Finishing a large folder whose files are gone or replaced is one write of up to 9.2 million rows, and finding what is gone needs a set in memory. *Change:* a large folder's listing is sorted on disk by the index's own key and walked beside the index in pages; the rows are written in pieces, and L135 names the case.
- **P2** [gap] L319, 987. The reread of all files after a gap takes 1.5 to 3 days at full speed (calculated), which isn't said, nor whether it goes on after a stop. *Change (owner):* only the files changed in the gap are read again, found by the change number that NTFS keeps in each file's record. Where those numbers can't help (the journal was deleted or made again, there was none, the drive was used from Linux), all files are read again in the background. That can be paused or postponed and goes on after a stop, and the drive shows "not fully checked since" a date until it is done. **Needs a test** on a scratch drive: `FSCTL_ENUM_USN_DATA` with `LowUsn` and `HighUsn`, after an overwritten journal, a deleted one and a change from Linux. It probably needs the elevated helper. If it fails, or the helper isn't allowed, the full reread follows every gap.
- **P3** [lost] L567. How long the run over E: takes isn't said. *Change:* "days: about 1.5 to 3 for the disk alone, and probably more for the processor". The rate of the full-size decode with hashes is not measured; files on D: can give it.
- **P4** [gap] L188, 838, 1019, 1063. Disk room was never added up. D: has 370 GB free (2026-12-23). *Change:* a table under RM20, and each step says how much is missing before it begins:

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
- **P5** [gap] L428–438. When a library was copied to a new disk, every file has a new file reference and becomes a waiting find: about 15 GB, and hours of checks (calculated). *Change:* a drive that holds a known drive's folders, names, sizes and times, while that one is away, is offered as "This is the same drive". Its photos are joined in pages during the scan, by place, size and time (A37, R4).
- **P6** [wrong] L283, 298, 904. An answer of a search as "a list of IDs" grows with the library. By name the grid's pages are sifted instead (L296), but the other searches and the list of folders found have no such rule. *Change:* read in pages, never held whole; the folders found are paged too.
- **P7** [unclear] L341, 355. *Change:* "Reading a journal of 320 MB took 2 to 16 s, without acting on it." The pass shows how far it is, goes on after a stop, and keeps its list of changed folders on disk.
- **P8** [gap] L351–352, 476. How a copy of a deleted photo is found isn't said. *Change:* by fingerprint, then the search file, then one seek for the name in each folder; once a round, not once a photo.
- **P9** [gap] L197, 474, 584. Turns, needed for each backup, have no index. *Change:* a partial index on files with turns, made in stage 3's conversion. Missing photos need none: one seek in each folder finds them. The bytes of L584 need a pass over the files, so they appear after the number.
- **P10** [gap] L299, 300, 304. The size of the search file rests on made-up short names, and after a large import the names not indexed yet are read directly without a bound. *Change:* the size is measured with the speed, on names of real length. The direct read gets a bound, above which L299's rule holds.
- **P11** [gap] L184, 213, 432, 461, 462, 474, 493, 524, 947. Lists and questions that can hold thousands to millions of entries. *Change:* one rule in RM9: pages, a number and a summary first, and one answer for all or for a folder. L184 shows the first 100 rows and keeps the rest in a file.
- **P12** [gap] L508. A file that is gone lists its folder; 1,000 gone files list a folder of 9 million 1,000 times. *Change:* the file is looked up by its reference (E8), which lists nothing. Where that can't be done, the folder is listed once a round.
- **P13** [gap] L368. Looking up each missing file by its reference takes hours in random order. *Change:* in the order of the references, in steps; a folder looked up first settles all its files.
- **P15** [gap] L192. The conversion takes an estimated 1 to 2 hours in which the app can't be used. *Change:* say so; the preparing screen shows it (R6).
- **P16** [gap] L596–597. The sound codecs need every video opened: 4 to 7 hours of E:. *Change:* a sample by extension plus all videos that failed, started by the user. The shared read of stage 6 opens every video anyway and stores its sound codec, so the full count comes then, and L598 handles a rare codec found by it.
- **P17** [gap] L241–244, 862. Filter counts start again at each change and never finish during a scan. *Change:* they have a number of their own, a running count is finished first, and the next waits at least as long as the last took.
- **P18** [gap] L608. Looking under every numbered name grows with the square. *Change:* each file is decoded at most once in a job, the size in pixels is compared first, and the hash is kept in a table on disk.
- **P19** [gap] L382. A listing "read to its end first" is held in memory. *Change:* only the folder names are held.
- **P20** [gap] Smaller ones. *Change:*
  - L136: a moved folder "with everything below it";
  - L402 (owner): thumbnails of online-only photos are outside the cache's limit, and the settings show their size. New ones stop only at the 20 GB kept free on the drive, and the user is told;
  - L476: the figure is for one connection on made-up tables; the real list took 102 s with eight and 17.9 min with one;
  - L583: one list for the shared read, not one for each group.

## Q. Security and privacy

- **Q1** [gap, **data**] L157, 161, 882, 931, 1005. Nothing protects the data folder, backups, token and program files from another Windows user; on D: every signed-in user may modify new files. *Change:* the app gives the folders it makes to the user only, and warns about an existing folder the user chose for backups. Before the elevated helper starts, it checks that no other user can write to its folder. The message of L161 is for a folder shared on purpose.
- **Q2** [gap, **today**] L671. The reverse image search sends the photo's position: JPEG, PNG, WebP, GIF and BMP go out as they are. *Change:* the first change of stage 1.
- **Q3** [gap] L553, 633, 728. No test shows that a helper has no rights, and no means is named. *Change:* the test, with I14's means; RM42's test runs with those rights.
- **Q4** [gap] L548–553, 701. What a helper returns is checked for turns and crops only, and how isn't said. *Change:* the app checks the structure (format, dimensions, details) of every result and a second helper decodes new bytes, since the app itself decodes nothing from outside (RM26). For a thumbnail the helper returns pixels and the app encodes them, so what the app later decodes is its own.
- **Q5** [gap] L544, 705. ExifTool reads crafted photos with the user's full rights, loads a configuration that is program code from the home folder, and isn't named as an exception. *Change:* it gets a helper's rights too: no network, and a folder of its own, where it works on a copy that the app then checks and puts in place. An empty configuration is its first argument. **Needs a test** whether its Perl runs with those rights; until then RM26 names it as an exception.
- **Q6** [gap] L294, 301–304. A crafted search file reaches FTS5, and comparing its tables doesn't protect. *Change:* the file is never taken from a backup or another folder, Q1 protects it, and the rest is stated as accepted.
- **Q7** [gap] L198, 668, 737. A restore brings the settings back and can turn write-back on. *Change:* it shows which settings and folders change; write-back and the detections come on only if the user confirms them there, and L737 says so.
- **Q8** [gap] L207. The second disk is known only by its folder; another drive at that letter gets the names and counts as a backup. *Change:* it is known by its volume's serial too (RM8).
- **Q9** [gap] L201, 491–494. After "Also delete my ratings and marks" the data stays in the backups for about a year, in old catalogs and in logs. *Change (owner):* removing it there is offered as a choice of its own. Only that data is taken out of each backup, old catalogs that hold it are offered for deletion, and a backup disk that is away is done when it is back. Run files go after 90 days or past the newest 20, which the text says.
- **Q10** [gap] L73, 95, 908, 1045. Error reports are the second way out and aren't in the reviews before first use; `SENTRY_PLAN` D9 covers `gallery.exe` only. *Change:* a row in L95 and L73, for every process. Who receives the reports is named before a release.
- **Q11** [gap] L544–554. A crashing helper may hand photos to Windows' own error reports. *Change:* a helper sets its error mode so that no system report is made; the app keeps its own crash handler. **Needs a test:** crash a helper on purpose and look for a report. The change is right either way.
- **Q12** [unclear] L892. *Change:* one sentence: the token doesn't keep out programs that run as the user; accepted.
- **Q13** [gap] L984, 1005. The plan has one elevated helper for each app session, which from stage 5 means weeks. *Change:* one for each request, ending with it, and the test "no elevated process is left".
- **Q14** [gap] L90–101, 1064. A new feature that sends something isn't in the reviews before first use, and whether a cropped copy keeps the photo's position isn't said. *Change:* a row in RM40. *Owner:* the copy keeps the position by default, with "Remove location" as a choice when saving. It is always removed from anything the app sends out.
- **Q15** [gap] L97. The few doors for files and network are stated as present, and no stage builds the lint. *Change:* stage 1: "`just lint` refuses a write or delete of a file, and a network call, outside the named modules".
- **Q16** [contradiction] L105–108. A weekly fuzz run in a public repository can publish a new weakness. *Change:* it runs where its results are private.

## R. What the user meets

- **R1** [gap, **data**] L144, 213, 432, 440, 464, 474, 619, 1070. Questions have no home until stage 6, and the inbox deletes them. Taken one by one the gaps of this section would add about 15 messages. *Change:* one design for all of them:
  1. Before the library is open, one window for every reason: what is wrong and what can be done.
  2. What an edit or a drive waits for is shown at the photo or at the drive.
  3. One list of questions from stage 1, with its own number. It is the list of L474, to which stage 6 adds the missing photos and RM28's questions; the row under Later loses that part. An entry says what happened, what each answer does and what holds until then. It leaves when it is answered or its cause is gone, never by "Clear all" or with its folder. Entries are paged and grouped, with one answer for a group.
  4. An offer (a scan, a larger journal, reading again) is a button at its thing and not a question. A no needs no memory.
  5. The inbox tells once for each cause. What lasts is one entry that goes by itself, and a number that only grows is no news.
- **R2** [gap, **data**] L319, 326, 346, 987, 989. After a refused scan it isn't said whether the drive is still followed. *Change:* it is followed from here on. "Follow from here" and "complete since" are two stored marks (L765). While a gap is open a journal pass does not count as a complete scan.
- **R3** [gap] L346, 362, 474. Today a note says how many missing files kept their ratings; nothing carries it to the journal pass, and it opens nothing. *Change:* the pass updates it too, and it opens the list of L474.
- **R4** [contradiction, **data**] L419, 428, 449, 950. A replaced drive has two rules (RM28, and saved over) and two outcomes, and the second drops waiting turns and border marks. "Use this disk" loses data in its usual case, photos copied to a new disk, since the code wants the same file reference. *Change:* on a disk the user accepts as the new one, a file at the same path without the drive, with the same size and modified time, is the same photo and keeps everything. Only the rest goes to RM28.
- **R6** [gap] L188–193, 906. A migration of hours starts unasked, from stage 5 at logon. *Change:* R1, point 1: time, room, "Start" or "Quit"; the server doesn't start one at logon.
- **R7** [gap, **data**] L205–217. A backup that keeps failing or an old second copy is never told. *Change:* one lasting message: no good backup since a date, and why. A second place that is behind is a line in the settings, and the same message after 30 days. "Only one disk" is said where the folder is chosen. *Owner:* a backup may use the 20 GB that are kept free.
- **R8** [gap, **data**] L204. The warning about dropped ratings has no answer and no end, and the usual rule could delete the good backups within a week. *Change (owner):* the app warns as soon as a rating or mark is gone without a recorded action of the user's; no percentage. It is a question with "That is right" and "Compare and restore", and no older backup is deleted until it is answered. Any action of the user's that changes many photos can be undone. This needs a record of the user's own clearings and removals since the last backup.
- **R9** [unclear, **data**] L217, 516, 522, 586. Whether ratings are still written into files on a nearly full photo drive isn't said: "the user's edits go on" can mean the catalog only. *Change:* "Writing what the user asked for into a photo needs only its own room on that drive." A pause for room is one lasting message with the drive, what is free and what is kept free.
- **R10** [gap] L615–622. A leftover blocks a photo for good and only a list says so. *Change:* the photo's "waiting" line gets the reason "a leftover copy must be settled first" and opens the entry (`VOLUME_OFFLINE_PLAN` 10.10).
- **R11** [unclear] L400, 408. A turn of an online-only photo waits, by the special rule, but "an action that needs the whole file" covers it too, and nobody tells the user. *Change:* L408 excepts edits, and the photo's "waiting" line says that the file is online-only.
- **R12** [gap] L318, 327, 365–367, 389. A Rescan throws away hours of a stopped scan, also when the app itself offers it. *Change:* a stopped scan goes on by itself. While one runs or waits, its row shows how far it is and no scan is offered. The button reads "Start again" and says what is given up.
- **R13** [unclear] L337–339, 1007. "Don't ask again" may end the offer of a scan too. *Change:* it "ends the offer of a larger journal on that drive, never the message about a gap".
- **R14** [gap] L318, 326, 944. At stage 7's first start a folder last walked before stage 6 has no position. *Change:* "needs one scan before changes can be followed", in one message for all drives that opens the library panel. The end of stage 6 tells the user to scan once.
- **R15** [gap] L316, 988. Until stage 7 nothing says that new photos need a scan, and the panel's text reads as if they were noticed. *Change:* each folder shows its last scan, and the text is corrected, in stage 1.
- **R16** [gap] L346. Messages that only a walk clears stay until the user dismisses them. *Change:* a journal pass read to its end clears them too.
- **R17** [gap] L342, 988. "The drive's row" doesn't exist. *Change:* the library panel groups its folders under their drive, and the heading is the drive's row; no second list. The line at each folder comes in stage 1, the headings in stage 6.
- **R18** [gap] L440, 461. A new photo beside an open question looks as if its data was lost, where the file doesn't hold it: verdicts, marks, turns kept in the catalog, and ratings not written yet. *Change:* the viewer says that a question is open and leads to it.
- **R19** [unclear] L351, 461. "The whole group" has no end with a live journal. *Change:* asked after a quiet time (10 minutes by default). Later ones between the same two folders join it while it is open, and single photos can be left out.
- **R20** [gap] L512, 522. A failing drive asks a question with one answer and no facts. *Change:* how many failed out of how many, and whether in one folder or all over; in the second case the advice to copy the photos to another drive first. Two answers: "Go on" and "Leave it stopped".
- **R21** [gap] L882, 883, 901. From stage 5 the server may need an answer with no window open. *Change:* it waits in the list or at the drive for the next window. The first close during a job says that it goes on, and where to stop it. Windows notifications, if wanted (J9), only when all work has stopped or no backup succeeds.
- **R22** [gap] L678–679. A damaged or missing catalog has no choices named. *Change:* R1, point 1: try again, restore a backup into a new catalog, choose another, start empty (asked twice), quit. The old file is always kept. The texts that tell the user to rename a backup go.
- **R23** [unclear] L214, 317. After a restore into an empty catalog the grid may stay empty. *Change:* "Library folders brought back into a catalog without their photos are scanned as added ones." What still waits is a line in the result.
- **R24** [gap, **data**, **today**] L668. Ratings given while write-back is off are never written later, and nothing says so. *Change:* on switching it on: "N ratings and turns are not in their files. Write them?" (C26). While it is off because of unreadable preferences, one lasting message.
- **R25** [unclear] L506, 533. "Waiting for the drive" sits beside "A scan is waiting for its drive" for one that isn't connected. *Change:* "Waiting for its drive to answer", and one state for each drive in one wording: not connected, locked or unreadable, not answering, stopped after errors.
- **R26** [unclear] L251, 930. *Change:* until a conflict between two clients is answered, the stored value holds.
- **R27** [gap] L437. Waiting finds are a number without names. *Change:* the number opens a list, in pages. A scan that waits for a drive that is away says so beside it.
- **R28** [gap] L193, 565. The questions about reading everything again have no "not now". *Change:* R1, point 4.
- **R29** [gap, **today**] L579. A full cache is a warning that comes back when its number changes, though it is the normal state, and its message gives the number of thumbnails made as the number not made (`notice.rs`, `CacheFull`; `text.ftl`). *Change:* no message for a cache that reached its limit; the settings show the limit, the share and what more would take. The present text is corrected.
- **R30** [gap] The user isn't told what to do. *Change:*
  - L327: a scan offered again stays a button at the folder;
  - L340: the consent to elevation is taken back in the settings;
  - L389: the offer after RM30's change says that some photos may have a wrong path, and the folder's row shows it until then;
  - L405: after a no to a download, "Download" at the photo stays;
  - L657, 689: a set-aside save or an incomplete photo is an entry in the list, with both pictures, under a name the scan knows;
  - L683, 692: a damaged row says that the photo isn't shown, that its file is untouched, and that a scan makes the row again, without its rating unless a backup has it.

## S. Order, seen as a graph

- **S1** [wrong] L48. Stage 2 needs much more of stage 1 than the opener: backup, rebuild, joining, removal. *Change:* "Waits for: Stage 1".
- **S2** [gap, **data**] L71, 190, 649. All of stage 1 must be finished before any of it reaches the user's catalog, though it holds what protects the data. No stage builds the refusal to convert, today's code converts any older catalog without asking, and a copy can't be told from the original. *Change (owner):* stage 1 reaches the user's catalog in parts, each reviewed, tried on a test catalog and backed up first. The refusal is the first piece built: the command that makes a test copy marks it, and an unmarked catalog is refused.
- **S3** [gap] L69, 820, 827, 1015–1016. `analysis` is made anew twice and the Duplicates filter written twice, unless the hash tables are made in stage 3's conversion. *Change:* they are, with `files.hashes_due` (`BOUNDED_MEMORY_PLAN` 2.1.24). "Though not built" goes from L69, the detections write the new tables from then on, and only the run over E: waits.
- **S4** [gap] L102, 753, 785. The messages between window and catalog, the rewrite of `GUI_THREAD_PLAN` and the data file of reviewed versions are in no step. *Change:* the first two are J10; the data file comes at the start of stage 1.
- **S5** [contradiction] L135, 777, 1133. The adoption of hidden folders is cut into pages in stage 2 and deleted in stage 6. *Change:* stage 2's conversion runs it a last time, and it is deleted there.
- **S7** [unclear] L774, 781. Stage 2's step 4 stops a writer that step 8 builds. *Change:* step 4 stops today's writers; step 8 adds the new one to the same deadline.
- **S8** [unclear] L70, 633, 637, 895, 1048. RM42's test waits for the stage whose design needs its answer. *Change:* the test comes after stage 1's helpers and before stage 5's design is finished, the player after stage 5.
- **S9** [unclear] L53. RM18's reread needs the hashes themselves, not only their tables. *Change:* "waits for the run over E:".
- **S10** [gap] L759–768. The scan design's list leaves out what later stages add. *Change:* add the due time of a folder that could not be read, a drive's last full scan, the state of a first scan, the app's own writes (D13) and R2's two marks; `bulk_walks` is the import's.
- **S12** [gap] L310, 950. RM44 is enforced four stages after it is relied on. Windows already refuses such drives. *Change:* Linux's list (H31) and what a folder added earlier shows (E9) come in stage 2.
- **S13** [unclear] L49, 756, 779, 809. *Change:* the status rows (7.1) move to stage 2, whose rows report in them; L49 names stage 3's gate; the photos' time zone needs a read of every file (J14); LD23 goes with the old list in stage 4.
