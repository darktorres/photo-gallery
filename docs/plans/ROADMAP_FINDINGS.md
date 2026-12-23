# Findings on docs/ROADMAP.md, round 3

> Record: content as of commit `29006278`, 2026-12-23.

What 24 reviewers found in `docs/ROADMAP.md` at commit `29006278`. The line numbers ("L456") are of that version. Nothing in the roadmap has been changed yet.

Each finding has an ID, its severity, the lines, what is wrong, the proposed change, and its sources: `r9 F10` is finding F10 in `r9.md` in the folder
`D:\PhotoGallery\dev\roadmap-review\round3\reports`, outside the repository, which holds the full evidence and the exact proposed wording. A finding that several reviewers made is written once with all its sources.

**A finding here is a claim, not a fact.** The result of the validation is in the section "Results of the validation" at the end, by the same IDs. Thirteen IDs are missing in the lists because their entries were merged into others; the results say where each went.

Severities: *wrong* (states something untrue), *contradiction*, *lost* (dropped by the rewrite and still needed), *gap* (a builder would have to guess), *unclear*.

## A. How a photo keeps its data (RM17, 19, 21, 28, 43)

- **A1** [contradiction] L449, 460, 490. Removing a library folder of rejected copies, or giving up its drive, passes the reject on to the originals: for set-aside data "all present photos count", and matching fingerprints join without a question. *Change:* a photo the catalog knew beside the old one is a copy, not a move; its data is never joined by itself. — r9 F1
- **A2** [contradiction] L419, 445, 348, 368, 487. The replacement rule takes the data of a photo that only moved, to another library folder or during the scan, when a new file has its old name. A scan is of one folder, and the look-up by ID comes only before marking missing. *Change:* look the old file's ID up on its drive before a photo counts as saved over; the same for set-aside data. — r9 F2
- **A3** [contradiction] L349, 419, 470. A tool that copies the original into a backup folder and then writes the new file within 10 s: RM43 gives the data to the backup copy, RM19 to the new file. *Change:* one stated order of the rules. — r9 F3
- **A4** [contradiction] L349, 414, 419, 447, 468. A photo moved over an existing photo of the same name: the place says the old photo there, the content says the moved one. Nothing says which goes first; the moved photo can end up rejected and hidden. In stage 6 the replaced row keeps its low ID, so RM28 finds no candidate. *Change:* file ID first, then content, then place; a row taken by a replacement counts with the ID its file would have got. — r9 F4, r23 F2
- **A5** [contradiction] L419, 461, 464, 470. The place of a moved photo is filled by another file before the move is recognised: the new file takes the rating, and the moved photo has none and no question. The same with a question already open. *Change:* a photo with an open question keeps its data for it; the order of A4. — r9 F5
- **A6** [contradiction] L419, 428, 488, 213, 733. A photo put back from a backup at the same place, with a new ID and the same size and time, counts as saved over and loses its turns and border marks, though the picture is the same. RM43 would keep them. *Change:* equal size and time at the same place is the same photo. — r9 F6, r23 F11 (third point)
- **A7** [contradiction / wrong] L348, 419, 722. "The same file ID under another name: a move" also covers the Recycle Bin, a folder outside the library, and editors that rename the original to `.bak` or `_original` and write a new file: the rating follows the wrong file. A scan and the journal then disagree. *Change:* it is a move only to a place where the library would list the file; elsewhere the photo counts as deleted. A backup by renaming in the same folder: both files get the data (the owner's choice). — r9 F7, r23 F3
- **A8** [gap] L610, 414, 419. A saved copy that the app names `a (2).jpg` inherits the reject of an earlier, deleted `a (2).jpg`. *Change:* the next number that no photo in the catalog has or had there. Also unsaid: an online-only file under a numbered name can't be compared. — r9 F8
- **A9** [gap] L349–353. The 10 s rule leaves cases open: several candidates; candidates counted only from the new file's side; a deletion before the copy was finished; another name; both fingerprints known and different, which still joins without a question; a present duplicate of the deleted photo. *Change:* one candidate on both sides, differing fingerprints are no match, everything else that matches is asked. — r9 F9, r23 F7
- **A10** [wrong, most serious] L456, 427. For a file the app has written into, "the values it was found with count". A rated photo that is then moved has the values after the write, so neither size, time nor fingerprint match, and no question comes. Write-back is on by default, so this is the usual rated photo. *Change:* the last known values count, the app's own writes included; the values found with count too. — r9 F10, r23 F1
- **A11** [gap] L456. When an old copy from before a written turn or cut is matched by the values found with, the turn is lost without a word. *Change:* the app says so and offers to make it again. — r9 F11
- **A12** [lost] L349–351, 448. A copy made after the deletion (off to a stick, back next day; or a restore) belongs to no rule: RM43 names only "at most 10 s after" and "later", and RM28 is switched off where the journal shows the deletion. *Change:* RM28 holds for it. — r9 F12, r23 F7(b)
- **A13** [gap] L349, 354, 758, 763. The deletion time and the time a copy was finished, which the 10 s rule needs across two journals read days apart, are in no table, though stage 2 settles all scan tables. *Change:* add them to L763. — r9 F13
- **A14** [gap / wrong] L445, 353, 490. "A move on one drive keeps the file's ID" is untrue for programs that copy and delete (`robocopy /MOV`, in the old version's test). Before stage 7, after a gap and on Linux no rule covers it; RM21 has the same hole. *Change:* RM28 covers both drives. — r9 F14, r23 F4
- **A15** [contradiction] L414, 419. Hard links: when one name is saved over, the old file is still found under the other, so RM19 doesn't apply and the photo at the changed name loses its rating, against RM17. One name moved to another drive: no rule. *Change:* the name counts, not only the file; the new file gets a copy of the data. — r9 F15, r23 F13
- **A16** [gap] L419, 387. A save that changes only the letter case of the name is no replacement and no move; the rating is lost. *Change:* also a name the drive takes for the same, when only one of the two is there. — r9 F16
- **A17** [gap] L419, 432. Several old rows at one place (parted earlier): none binds, now and at each later save. *Change:* the one that was there last. — r9 F17
- **A18** [gap] L425. The old row's "none" wins even if its file had not been read yet, so a rating in the file is ignored for good. *Change:* only if the old file had been read. — r9 F18
- **A19** [gap; also today's code] L668, 425. A photo rated in the app while write-back is off and before its first import: the import writes the file's value over the user's. Stage 1 turns write-back off by itself. *Change:* the import never replaces a rating given before the file was first read. — r9 F18 (sister case)
- **A20** [wrong] L425, 426, 469, 463. "Given" can't be worked out by comparing: a rating set back to the file's value, or a verdict or mark taken off again, looks like none. An imported rating looks like the user's, so questions come for photos the user never rated. *Change:* the catalog stores that the user set or cleared a value. — r9 F19
- **A21** [unclear] L428. Turns given on the new row and already written look like none, so the old waiting turn is written too, and the file is turned twice. *Change:* written ones count too. — r9 F20
- **A22** [gap] L470, 483, 197. The backup and the set-aside don't say that a photo's data went to another photo, so it comes back at a later file. *Change:* store it; such an entry is not set aside. — r9 F21
- **A23** [gap] L470. The old file comes back, then the new one goes: the newer rating is lost without a word. *Change:* offer the newer data to the old photo. — r9 F22
- **A24** [gap] L406, 428, 653. A waiting turn is made on a picture another program has turned meanwhile, so the file is turned wrongly. A cut has a rule for this, a turn has none. *Change:* a turn names the picture it was asked on; if it changed, the user chooses. — r9 F23
- **A25** [contradiction] L439, 428. A turn given while a find waits can't be told from the older one, since turns are one sum. *Change:* if turned meanwhile, all turns stay. — r9 F24
- **A26** [contradiction] L414, 425, 426, 430, 722. Whether a rating by another program counts depends on how that program saves: in place it is taken, as a new file it is ignored; a program that drops the metadata in place clears the user's rating; an older copy put back in place replaces it. *Change (owner):* compare with the rating last known in the file; another value is taken unless a write of the app's waits or the file is an older copy. — r9 F25, r23 F6(a)
- **A27** [contradiction] L468, 197, 430. RM28 copies "what RM20 keeps", which includes the rating the old file was last known to hold; if the new file holds another, the next import overwrites or deletes the user's rating. It also includes the old file's place, identity, size and times. *Change:* only the user's data and the changes that wait are copied. — r23 F6(b), r7 D3, r19 15
- **A28** [unclear] L656–657. If a newer save is set aside by renaming it, the file ID and so the photo's data go with it. *Change:* it is copied aside. — r9 F27, r1 1
- **A29** [contradiction; also today's code] L688, 445. A photo moved after a crash in mid-write is stuck: the temp is looked for only where the photo is now, and today the move isn't recorded while a write is. *Change:* look in both folders; a scan records the move. — r9 F28
- **A30** [gap; today's code] L484. A begun write on a drive that never comes back can't be finished, and today's way out, `discard_removal`, deletes the temps, which can be the only whole copy. *Change:* the begun write is set aside with its temp's name and hash, and the temp is never deleted for it. — r9 F29
- **A31** [contradiction] L464, 471. "None of these" and an undo don't hold: fingerprints made later join the two again. *Change:* both are kept for that pair of photos. — r9 F30
- **A32** [gap, order] L440, 432, 474, 953. A find left open between stages 2 and 6 has no question to go to, and in stage 6 such photos are "only listed". *Change:* those that went missing after stage 2's marks are asked about when the questions are built; name the place of stage 1's list. — r9 F31, r2 8, r24 18, r22 walks
- **A33** [gap / contradiction] L348, 389, 439, 445. Same file ID with another creation time: the code takes it for another file, the roadmap calls it the same. On ext4, IDs are used again at once. *Change:* on NTFS the ID with its sequence number is enough; on ext4 a different creation time is another file unless name, size and time are equal. — r9 F32, r23 F10
- **A35** [contradiction] L346, 353, 447–449. RM28's mark ("highest ID at the last scan that found it") is not defined where the journal stands for a scan; read literally, each journal pass raises it and a real move is no longer recognised. *Change:* only scans note a mark. — r23 F5
- **A36** [unclear / contradiction] L351, 352, 448, 464, 966, 999. "Deleted later" doesn't say which copies count: with RM28's mark a copy known before is no move, RM43 asks about it. Fingerprints made later close the question in one rule and are only mentioned in the other. No index finds the copies. *Change:* present photos whenever added, one question, fingerprints don't close it. — r23 F8
- **A37** [lost] L428, 720, 348. No rule says how a photo on a renumbered drive is recognised, though a test wants it. "Same file ID" names no drive, so read literally it joins unrelated photos. *Change:* state the rule the code has. — r23 F9
- **A38** [contradiction] L406, 486, 488, 213, 428. Turns and border marks have different answers for the same facts (changed in place, set aside and changed, same values with a new ID); RM19 never names border marks. *Change:* both belong to the content, and are dropped when another program changed it. — r23 F11, r1 13
- **A39** [unclear] L419, 470. Does the replacement rule take a photo missing for a year? *Change:* yes, "in this scan or an earlier one". — r23 F12
- **A40** [gap] L198, 483, 214. A backup and the set-aside lack what RM28 matches by: fingerprint, dimensions, capture time and the values from before the app's first write. *Change:* add them where known. — r23 F14
- **A41** [unclear] L352, 353, 427, 453, 460, 464. "Fingerprint" is never defined; the code has a hash of the bytes and one of the pixels, and uses the word for other things. Until the shared read, no file on E: has one. *Change:* define it. — r23 F15, r1 17
- **A42** [unclear] L419, 447, 487, 317, 362, 370, 615, 989. "Complete scan", "full scan" and "full rescan" are not defined; a scan is of one library folder, and a drive can hold several. *Change:* define it per photo. — r23 F16, r19 14
- **A43** [gap, small] L474. A photo renamed or changed as well as moved is found by no rule; it should be said that it is only in the list. — r23 F17
- **A44** [unclear] L231, 348, 389, 419, 445–449, 763. "File ID" and "ID" mean the drive's file reference in some rules and the catalog's row in others, one paragraph apart in RM28. *Change:* "file reference" for the drive's. — r23 F10, r11 13, r19 1

## B. Crashes, order and concurrency (RM6, 7, 8, 9, 10a, 13, 20, 26, 27)

- **B1** [contradiction] L142, 249. An accepted edit in the edit log is dropped as a repeat when a later edit of the same client on another photo is committed first. *Change:* while the log holds an entry, every new edit goes to it. — r10 1
- **B2** [gap] L144, 142. An entry names neither its client nor its edit number, and the commit doesn't record it, so a crash between the commit and the entry's removal applies a turn twice. *Change:* the entry names them, and the number is stored in the applying transaction. — r10 2
- **B3** [gap] L142, 147, 422, 483. A folder's removal or the pairing can overtake a waiting entry; the photo is gone when it is applied. *Change:* that of B1. — r10 3
- **B4** [gap] L141–143. A failure to apply (full disk) isn't told apart from a refusal; by the inbox's rule the entry would be dropped. An entry that panics is tried at each start. *Change:* an entry leaves only when committed or decided against. — r10 4
- **B5** [gap] L142–143. After a power loss the commit can be gone while the entry's removal is on disk. *Change:* the commit is on disk before the entry leaves. — r10 5
- **B6** [gap] L142, 251. A conflict between two clients is found only after both were told "saved". *Change:* compare with the waiting entries before logging. — r10 6
- **B7** [gap] L249–250, 926. Only the last number is stored, so a repeat of a refused edit is answered "done". What a client is, and how long its number is kept, is unsaid. *Change:* store refusals and unconfirmed answers; a new client ID at each start; forget after 30 days (a proposal). — r10 7
- **B8** [gap] L210–215. A restore doesn't say what happens to entries in the edit log, to a stop halfway, or to writes that wait now. *Change:* empty the log first, run in steps, drop the waiting writes (the backup made before has them). — r10 8, r9 F26
- **B9** [contradiction] L197, 212–215, 738. The import undoes a restore: the restored "last known" rating differs from the file's, so the file's value is taken as newer. *Change:* the catalog's own last known value stays. — r10 8, r9 F26
- **B10** [unclear] L213, 215. A restored waiting turn must be queued, but "no old write is queued". — r9 F26 (5)
- **B11** [gap] L201. What happens when the backup before a migration, restore or removal can't be made is not said. *Change:* that step doesn't begin; the edit log is emptied before a backup. — r10 8
- **B12** [wrong] L301–302. After a power loss the search file can be ahead of the catalog, and names are never indexed; "loses none" is untrue. *Change:* it takes in only what is on disk in the catalog. — r10 9
- **B13** [gap] L302. A link that changes while it is being indexed is forgotten, since the delete removes the newer mark. *Change:* delete only with the change number that was read. — r10 10
- **B14** [gap] L304. A search that reads the search file before the catalog can miss a name. *Change:* open the catalog's read first. — r10 11
- **B15** [gap] L241–243, 151. When a change number rises is not said; raised before the commit, a client stays wrong. "Revision" is not explained. *Change:* after the commit; the revision is this number. — r10 12
- **B16** [gap] L147, 244, 251. A photo shows its old value again while its edit waits, and the user can conflict with themselves. *Change:* every answer carries the waiting edits. — r10 13
- **B17** [contradiction] L187–188, 232. After going back to the old file the catalog ID is the same but the contents differ, so the search file, cache marks and edit log are applied to other photos. *Change:* the old file gets a new catalog ID after the swap; the search file is also made again when its mark is above the catalog's. — r10 14
- **B18** [contradiction] L232, 212, 402. A restore of the user's data gives a new catalog ID, which empties the thumbnail cache, with the online-only thumbnails that can't be made again. *Change:* the ID stays as long as no ID in it can come to mean another thing. — r10 15, r18 1
- **B19** [contradiction] L696, 183, 187, 232. "Never takes over a row counter higher than the rows it carried" gives deleted IDs out again, against the owner's decision in `INCREMENTAL_SYNC` and today's code. *Change:* carry the counters; lower only one near the greatest value, with a new catalog ID. — r15 9, r10 15
- **B20** [gap] L368. A photo moved during an unbroken scan is marked missing, not only after a continued one. *Change:* after any scan, look up by ID and at its place. — r10 16
- **B21** [gap] L120–122, 779. A job that holds a read open while it waits for its own write can stop the writer for good, through the checkpoint. *Change:* no job waits for a write with a read open. — r10 17
- **B22** [gap] L139, 779, 790. A checkpoint that waits for a reader holds the writer's lock, up to 5 s a try, and delays every edit. *Change:* a short wait, then it gives its turn up; an edit that can't begin at once goes to the edit log. — r10 18
- **B23** [gap, small] L129. The middle class of writes can starve. — r10 19
- **B24** [gap] L552. A helper that hangs without computing (a deadlock) is never ended. *Change:* also when it has neither computed nor read for a minute. — r10 20, r11 4
- **B25** [contradiction] L527, 907. RM12 and stage 5 each say the other has the rule for a read that never returns; nobody has it. — r10 20, r19 5
- **B26** [contradiction] L550–551, 728. By the time "several in a row" stops the job, the first files are already stored as failed, though "no file is marked". *Change:* hold them as suspect first. — r10 21, r1 9
- **B27** [gap] L542–553. A helper can outlive the app and keep a photo's file open; a part-written result could be used. *Change:* it ends with its parent; a result counts only when declared complete. — r10 22
- **B28** [wrong] L133–134, 780, 783. `VACUUM` does not need every other connection closed in WAL mode; as written, step 9 couldn't run. *Change:* it needs the room twice, and the file shrinks only after older reads end. — r10 23, r12 1, r2 4
- **B29** [gap] L184, 798. After a migration that stops at a bad row, the new build can't open the old catalog, so one bad row locks the user out, and "the old catalog stays in use" is true only for the older app. *Change (owner):* offer to set such rows aside and go on. — r10 24, r22 F5
- **B30** [unclear] L181–182. If the old file stays in WAL mode, edits made in it between two steps are not noticed and are lost at the swap. *Change:* merge its log and leave WAL first. — r10 25
- **B31** [gap] L157. The new lock file doesn't keep out a build from before it. *Change:* also hold the old `.live` file. — r10 26
- **B32** [gap, small] L160. The holder's name file can name the wrong process. *Change:* process number with start time. — r10 27
- **B33** [contradiction, small] L157, 774–775. A hung reader keeps its connection past the deadline: by RM7 the lock may then not be released, by step 4 it is. The other files' workers are not named. — r10 28
- **B34** [gap] L251. A verdict names no value it replaces, so two clients overwrite each other. A value changed by the import isn't covered. — r10 29
- **B35** [gap] L677. A full disk at the open could be taken for damage. *Change:* add it to the causes that never lead to an empty catalog. — r10 E

- **B36** [gap] L143, 197, 201. Edits still in the edit log are missing from the backup made before a migration. *Change:* apply them before the backup, or put them into it. — r6 4
- **B37** [gap] L139–141, 146. It is not said how a statement is known to be long, so when an edit goes to the log. *Change:* an edit the writer can't begin within a stated time goes there. — r6 16, r10 18
- **B38** [gap] L210–215. A restore doesn't say whether the backup's value or a newer one wins, and data restored for an entry that has moved goes to an entry nobody sees. *Change:* to the photo it names. — r6 15
- **B39** [wrong] L188. The older app can't say which later changes are missing, since it was built before them. *Change:* the newer app writes a backup in the older form and lists the changes before going back. — r6 10
- **B40** [gap] L513, 552, 654 etc. "Hangs" and "crashes" are treated unevenly: a hang's second try is only in RM12. *Change:* same rule for both. — r1 9

## C. Stage 1: writes, files, preferences, reviews

- **C1** [wrong] L692–693. SEC-001, 002, 003 and 005 are about the scan and the identity probe, not about the check before a write; their real fix is nowhere. What happens when the check fails isn't said. *Change:* a scan opens folders without following links and checks them; the write check cites SEC-128, and a write that fails it waits. — r1 2
- **C2** [contradiction] L617, 622, 660, 688. "Every new temp has a new name" doesn't fit the fixed list of names, "the recorded path is never used", and shortened long names. *Change:* the file name is taken from the record, the folder is not; one new form of name that the scan knows. — r1 3
- **C3** [gap] L617–618, 662, 726. The temps of saved copies (`.pg-crop`) and saved search results (`.pg-save`) are in no list; with new names each time they pile up unseen. *Change:* recorded before writing and deleted at the next start; the test names RM23's list. — r1 4, r17 D6
- **C4** [contradiction, order] L399, 427, 758, 177–180. Stage 1's new marks need changes to large tables, whose migration stage 2 builds. *Change:* stage 1 uses small tables of its own. — r1 5, r6 9
- **C5** [gap; today's code] L66, 668, 734. Preferences that can't be *read* (a locked file) turn only write-back off; both detections stay on. "Can't be understood" reads as the other case only. — r1 6
- **C6** [wrong] L218–219, 782, 1128. SQLite's temporary files are mostly no longer on C:; the same leftover is in stage 1 as 1.1.5 and in stage 2 as C12. *Change:* say what is left, in one stage. — r1 7, r2 12, r5 3
- **C7** [contradiction] L749. Stage 1's closing review is narrower than RM40 (all that changed, and the conversion). — r1 8
- **C8** [contradiction] L651–653, 717. A cut is recorded only before its copy begins, but the order of asking and the test need the record when it is asked. What a removal or backup does with a waiting cut isn't said. — r1 10
- **C9** [wrong] L711. SEC-132 (one ext4 volume with two identities, so duplicate rows) threatens ratings and is not in parts 1 to 3. — r1 11
- **C10** [unclear] L198–199. Whether a backup holds every photo or only those with user data; about 10 GB each and 450 GB in all, or little. *Change (owner):* only photos with data. — r1 12
- **C11** [gap] L424–430. RM19 leaves out border marks and writes still waiting. — r1 13, r6 17
- **C12** [contradiction, small] L672, 731. "The pixels are not encoded again" has a TIFF exception only in the test. — r1 14
- **C13** [gap, small] L490. RM21 in stage 1 uses RM28, which is stage 6. — r1 15
- **C14** [contradiction] L624, 1067. The Recycle Bin is needed in stage 1 and placed under Later. *Change:* the call is built in stage 1, deleting photos stays later. — r1 16, r6 28
- **C15** [unclear, small] L644. NTFS rows 3.8b and 3.8c carry the cloud tag, RM16 tests attributes. — r1 18
- **C16** [unclear, small] L1128. Q-R1 is an open question, not a row. *Change:* "with its option (a)". — r1 18
- **C17** [gap] L644. LIBRARY_FEATURES 10.2 (the health panel) is listed but no text or test has it. — r1 18
- **C18** [unclear] L604. Whether RM22 also covers a saved result of the image search. — r1 18
- **C19** [gap] L663. No test for a copy saved through a linked folder into the library (SEC-079, SEC-083). — r1 18, r6 C
- **C20** [small] L711. SEC-144 asks for a cap too, so nine may be ten. — r1 18
- **C21** [contradiction, serious] L678, 736, 183–184. A bad row: a salvage leaves it out, or stops? That a migration stops at one can be read into the repair of a damaged catalog. *Change:* a salvage leaves out and lists, a migration never does. — r6 20, r19 3
- **C22** [gap] L487, 434, 681. Set-aside data waits in stage 1 with the waiting finds that stage 2 builds. *Change:* in stage 1 the file becomes a photo at once and is joined at the end. — r6 18
- **C23** [gap] L621–622. Whether a rating given to a photo with an unsettled leftover waits, and where the replaced version is kept, is not said. — r6 29
- **C24** [gap, small] L204. "Drop by much" has no figure. — r6 30
- **C25** [gap] stages 1 to 7. Many rules have no test under "Done when", and two tests have no rule; the list is in the source. — r6 C

## D. Order of the stages

- **D1** [contradiction] L437, 794–795, 944. Stage 2 is finished by a test of a continued scan, which stage 6 builds. *Change:* in stage 2 the scan is run again and takes the finds over; stage 6 repeats the test. — r2 1, r6 5
- **D2** [contradiction] L386, 266, 271, 276, 390. RM30's tie "by RM29's order" is always a tie, and RM29 comes a stage later. *Change:* by the exact bytes of the name. — r2 2, r3 4, r6 6
- **D3** [gap] L764. RM30 also needs the merged folders (`mfolders`, whose key is unique and ignores case) made again, with the keys below them. — r2 3
- **D4** [lost by the rewrite] L362–363, 775. That RM27 replaces C4's ranges of IDs is no longer said, while stage 2 says to build C4. — r2 5
- **D5** [contradiction] L177, 832, 844. "Nothing left to fill" after a migration against the first filing in the background. *Change:* state the exception. — r2 6
- **D6** [gap] L777. The trace that stage 2 starts with may be gone. *Now:* the trace is gone, the log is saved in `D:\PhotoGallery\dev\runs`. — r2 7
- **D7** [contradiction] L755, 774, 803, 879, 882, 1132. STARTUP 8.2 and 8.4 (the close) are given to stage 5, while stage 2 builds them; no figure for the close's limit (5 s by Q6). — r2 13, r5 2
- **D8** [gap] L1051, 954, 755. FIRST_IMPORT rows V1 to V4, V6 and X2, and IMAGE_SIZE part F, have no home; three rows of stage 2's plan list are in none of its steps. — r2 14, r3 18
- **D9** [contradiction] L177, 190, 798, 820. One conversion for stages 2 and 3 excludes "only when its stage is finished". *Change (owner):* converted once, after stage 3. — r6 9
- **D11** [gap] L52, 954. Stage 6's speed step needs stage 3. — r6 30
- **D12** [contradiction] L713, 771, 647, 1112. The fix list is deleted at the end of stage 1, though stage 2 needs its items 7, 8 and 13; it is in no cleanup group. — r5 5
- **D13** [contradiction] L1134, 759–767. The columns that tell the app's own writes apart are stage 7's, but stage 2's scan design settles them. — r5 6
- **D14** [contradiction] L1130, 192, 793. The generator of a large catalog (8.1) is in stage 3, stage 2 needs it. — r5 11
- **D15** [gap] L1015, 1022, 69. What B2 misses must be measured before stage 3, since it decides the table. — r3 13
- **D16** [gap] L580, 66, 948, 1015, 69. The main colours and the file's details have no tables, no stage and no plan, though the gate needs them. — r3 5, r6 27, r4 18
- **D17** [gap] L298, 857. The list of folders found by a search has no stage and no test. — r6 26

## E. Scans, drives, journal, names

- **E1** [contradiction] L979–980. Stage 7 takes over the web files' rules on elevation, which start a full verification by themselves and ask once; RM18, 38 and 39 replaced them. — r4 2
- **E2** [gap] L346, 447. Nothing says whether a journal pass renews RM28's highest ID; without it, long-known copies count as new after a while. (The opposite reading is A35.) — r4 3
- **E3** [gap] L317–318, 367, 515, 939. Three cases where a full walk could start by itself: a refused resume, a failed walk, and NTFS 3.16 after a rebuild. *Change (owner for the third):* the first two are still the scan asked for; the third is only offered. — r4 4
- **E4** [unclear] L316, 988. That changes are found only by the user's scans before stage 7 is said only in stage 7. — r4 5
- **E5** [gap] L319, 945. A folder with a sound journal but no stored position fits no rule. — r4 6
- **E6** [lost] L335. The measured reach of the journals (C:, D:, F: 1 to 2 days, E: 88 days) and that a computer that is off writes none. — r4 7
- **E7** [gap] L337–339, 1007. "Four times the present size" and "the next gap" mean nothing for a drive without a journal. — r4 8
- **E8** [gap] L508, 514, 363. What a listing of one folder outside a scan may change is not said. — r4 10, r6 30
- **E9** [gap] L310–311, 326, 950, 979. RM44 doesn't name removable drives, RAID, iSCSI, Storage Spaces and virtual disks, volumes mounted inside a folder, or library folders that no longer pass. — r4 11, r6 21
- **E10** [gap] L319, 987. RM18's reread: what happens to files without a hash, and that the app's own writes must store the new one. — r4 12
- **E11** [unclear] L512. "1,000 in one run" when a server runs for weeks. — r4 13, r6 D
- **E12** [contradiction, small] L319, 321. "Walked" against "the MFT read where allowed". — r4 15, r6 23, r19 20
- **E13** [unclear, small] L1005, 985. The helper's two requests leave out making a journal. — r4 16
- **E14** [lost, small] L341. The seconds to read a journal were without processing it. — r4 19
- **E15** [contradiction] L340, 321, 1005. Elevation is asked for "only then", but the MFT read needs it too, and no text says when. — r6 22
- **E16** [contradiction] L270–274, 387. "The same name is decided by the upper-case key" against RM30's two photos; two folders that differ by case must share a key and must not. *Change:* the exact name is added to the key. — r3 3, r6 7, r19 13, r2 2
- **E17** [gap] L348–349. A second name (hard link) beside the old one is no move; several candidates or a differing size within 10 s. — r6 24, r4 9

## F. Grid, search, storage, decoding

- **F1** [wrong] L562. A JPEG goes to the second decoder "only for an error in the file itself": valid CMYK JPEGs need it too and would be stored as failed. — r3 1
- **F2** [lost] L66, 1015. "E: waits for its next full read": the thumbnail cache's passes (placeholders) also read originals, and are no longer held back. — r3 2
- **F3** [contradiction] L821, 820, 181. `links_name` can't be dropped and its space used again when the migration makes a new file; it is just not made there. — r3 7
- **F4** [unclear] L283, 435, 904. "Photo IDs" don't exist in RM8. *Change:* link IDs for names, file IDs for what is in the picture. — r3 8, r6 D, r19 4
- **F5** [gap] L298, 301. Nothing feeds folder names into the search. — r3 9
- **F6** [gap] L294. FTS5 is a build flag for all connections; how it stays off the others is not said. — r3 10, r12 6
- **F7** [gap, figure] L272. RM29's key: 4 GB only if keys are as short as names, up to about 12 GB. — r3 11
- **F9** [gap] L846, 873. Targets for a filing and for the start are named but don't exist in the plan. — r3 14
- **F10** [unclear] L224. RM34's height: a row is drawn 0.79 to 1.24 times the height asked. — r3 16
- **F12** [gap, small] L247, 863. F5 is in RM9 and not in stage 4; whether it lets go of a rated photo isn't said. — r3 20
- **F13** [gap] L249. The stored numbers grow with the clients. — r3 6, r6 30, r10 7

## G. References, words and the cleanup

- **G1** [lost by the rewrite] L854, 1131, 1143. STARTUP_PLAN numbers 6.2 twice; the one meant is "changes are saved at once". — r3 15, r5 8, r19 6
- **G2** [unclear] L655, 678, 774, 781–783. Bare numbers (7.2 to 7.5, 2.2.7, 3.1.8) can be read as another plan's rows. — r2 9, r5 14, r6 D, r19 8
- **G3** [unclear] L774, 779. "The log is emptied" can be read as the edit log. *Change:* "SQLite's log", with a row in the word table. — r2 10, r6 D, r19 2
- **G4** [wrong in part] L168. "The rechecks every 30 s": three timers have that length, and only some go with the lock. — r2 11
- **G6** [unclear] L853, 754. Which part of VALUE_PROVENANCE phase 7 is stage 4's. — r3 18
- **G7** [gap] L809, 756, 939. The plan lists of stages 2, 3 and 6 don't point to their rows of the memory plan. — r3 19, r5 15
- **G8** [wrong, small] L808, 1113. W10 is not CATALOG_SIZE_PLAN's; its item is A1. — r3 21
- **G9** [contradiction] L1129, 1147. `folders.file_ref` is closed (Pre-2.6) and open (2.1.17). — r5 1
- **G10** [wrong] L1134, 1145, 1133. "The journal's part of 8.6" and `detachable()` in 1.6.8 have no content after RM37 and RM39. — r5 4
- **G11** [wrong] L1138. 2.3 goes to OPEN_ITEMS, though RM10a replaces it. — r5 7
- **G12** [contradiction] L645, 1109. VOLUME_OFFLINE 6.8 has two homes. — r5 9
- **G13** [gap] L1138. Open remainders of STARTUP 4.2 and 1.1 to 1.3 aren't named. — r5 10
- **G14** [lost] L1118. PLAN's decisions 3, 4 and 6 are not under Later, so they would be cut. — r5 12
- **G15** [gap] L1113. CATALOG_SIZE B5 has no home. — r5 13
- **G16** [unclear] L1052. The Alongside row for the memory plan is narrower than its rows. — r5 16
- **G17** [gap] L939. "Use this disk" (MOUNT_POINTS step 7) is missing from stage 6's plans. — r5 17
- **G18** [unclear] L1110. "Their 20 open rows" of the lanes can't be reproduced (24 to 26 counted). — r5 18
- **G19** [gap, small] L1153. When a plan under Alongside becomes live. — r5 19
- **G20** [unclear, small] L954. "The other W rows, the other L rows" takes in W10, W14 and L12, done earlier. — r4 17
- **G21** [unclear] L41, 233, 366, 429, 481, 502, 536, 547, 580, 651, 950. Words used but not explained: set aside (three meanings), cut and crop, renumbered drive, content generation, verdict and marks, lane, pass and run, root, placeholder, image key, "before that". — r6 D
- **G22** [unclear, small] L914, 917, 23, 916, 1108. O27, O4, RV-0532/0533 and F-48 without their file; RM14 is not under Rules. — r6 D, r5 14
- **G23** [gap] L883. What happens after the third restart, and at logon on Linux. — r6 30

## H. Lost or changed by the rewrite

- **H1** [lost, most serious here] L66, 670. "Neither unreadable preferences nor `pg-driver` turns them on" reads as true today; the old text said that stage 1 sees to it and that `pg-driver` turns every feature on now. — r7 1, r8 1
- **H2** [lost] L501. RM12's principle: a retry waits for its cause to be gone, a timer is only the fallback. — r7 3
- **H3** [lost] L584. "No limit decides what a large run is." — r7 7
- **H4** [lost] L587. Why embeddings need a second read (models change; pictures large enough don't fit). — r7 8
- **H5** [lost] L559–567. RM31: "GPU decoders *measured*"; jpeggpu refuses progressive files and nvJPEG needs an NVIDIA card; the app's own build and Linux are not tested; the run's speed isn't known. — r7 9
- **H6** [lost] L591–593, 700. RM25's list is the least and not a limit; nothing that plays today stops. — r7 10, r8 2
- **H7** [lost] L207. That the second disk is E: here. — r7 11
- **H8** [lost] L198, 644, 680. A backup is not a copy of the catalog, though 10.1 (listed for stage 1) says it is; the 20 GB is a judgement. — r7 12, r8 19
- **H9** [lost] L461. Why a match without fingerprints is only a question (0.6% wrong in a model, none with fingerprints). — r7 13
- **H10** [lost] L426, 432. RM19's reasons: 5 stars waiting would lose to the file's 3; a photo parted earlier looks like one deleted and later replaced. — r7 14
- **H11** [lost] L326. RM37: why "detachable" is no sign, and that the two settings for it aren't built. — r7 15
- **H12** [lost] L633. RM42: the passed spikes decoded in the player's own process and don't count as the test. — r7 16
- **H13** [weaker] L86. RM41: that the present FFmpeg build must not be distributed. (r12 says that this plan statement is itself out of date: the obstacle, libzvbi, is gone.) — r7 17, r12 table
- **H14** [lost] L157. RM7: why neither `.live` nor `window.lock` can serve. — r7 18, r2 11, r10 26
- **H15** [lost] L525. RM12: why the drive's limits are two. — r7 19
- **H16** [lost] L5–6. That the rules are the owner's to change; and now any stage note beats a plan. — r7 20
- **H17** [lost] facts about today's code that say what must change: the creation time must differ for a replacement (L419); a new row with data is never paired (L422); a known photo whose ID went elsewhere is hidden (L439); removing a folder deletes the data (L481); what the rebuild does with bad rows (L184); every read error is one class (L501); any error sends a JPEG to the second decoder (L562); hashes come from a scaled decode (L572); placeholders stop with the cache (L582); probes (L530); folders that differ by case are one entry (L378); a rejected photo goes when the viewer closes (L247); no fuzz target decodes a whole picture (L107); a decoder crash ends the app (L544); a scan imports `.a.cut-tags.jpg` and a second cut overwrites the first one's temp (L617, 622); local photos in Dropbox are skipped (L398); a video without a decoder fails (L598). — r7 B1–B17, r8 7, 8, 19
- **H19** [lost, small] reasons and caveats: one writer isn't faster (L120); why a write is reread (L131); why tombstones go (L253); that the time of the conversion isn't known (L192); a separate search server was refused (L285); the search file isn't fed by 7.16's change feed (L301, 809); RM27 isn't tested (L363); 9 to 21 million entries are listed again (L372); why ICU4X is pinned (L268); what RM35 costs, and W9 (L113); why a journal counts as a scan (L346); why the delete is the sign (L349); that a download's cancel isn't documented (L404, 708); no plan has been corrected yet (L5). — r7 C1–C15, r8 19
- **H20** [changed] L356. "Every move" was "all four kinds tested". — r7 D1
- **H21** [narrower] L346. A journal pass counts as a scan only for RM19, 21 and 28; confirm. — r7 D2
- **H23** [stronger] L199, 295, 258, 322. "Made-up" dropped from the 100 MB; FTS5's rule "could miss names"; the scrollbar "may be" approximate; "some hours" is an estimate. — r7 D4, D5, E, r16 5, 7
- **H24** [lost] L105, 712. That the review's findings are public already, so they may go into `OPEN_ITEMS`. — r7 C11, r8 3
- **H25** [weaker] L711. The memory-cap findings are refused by the owner's rule, not "since the app has none". — r8 4
- **H26** [lost] L712. That the review never read 106 of the 199 files. — r8 5
- **H27** [stronger, contradiction] L737, 41, 215. "All of the user's data" is restored includes waiting writes, which RM20 doesn't queue. — r8 6
- **H28** [lost] L948. The shared decode also replaces two owner decisions in `PLAN` (thumbnails 2026-10-30, borders 2026-11-01). — r8 9
- **H29** [lost] L979. NTFS rows 1.10 and 1.11 wrongly say "built". — r8 10
- **H30** [lost] L950. On Linux nested mounts are recorded but never imported; on Windows mounted folders are skipped. — r8 11
- **H31** [gap] L951, 308. What RM44 has to change is only Linux's list of file systems; ext2 and ext3 share ext4's number. — r8 12
- **H32** [unclear] L258, 830. A filtered list's file is by the letter forbidden by RM11. — r8 13
- **H33** [lost] L818. That the code's order still ends in the link's ID. — r8 14
- **H34** [changed] L1024. The pairing "may hold neither every picture nor the pairs"; meant is that neither may grow with the library. — r8 16
- **H35** [lost] L1043–1044, 107. That the weekly fuzz run is RM40's, not VALUE_PROVENANCE's (phase 8). — r8 17, r24 12
- **H36** [narrower] L990. "Where there is never a journal, as on Linux" became Linux only. — r8 18
- **H37** [small] L548, 1018, 711, 664, 929, 1109, 1111. "Today" for the number of helpers; "from samples"; "partly open"; BMP saves always fail; "as today"; MOUNT_POINTS decision 8 is replaced by RM16; UI_UX was answered. — r8 19, r16 4, 12

## I. Facts about Windows, NTFS, cloud files, libraries and formats

- **I1** [wrong] L397, 400. The test for an online-only file can't work as written: Windows may hide placeholders from a process; `RECALL_ON_OPEN` shows only in listings and opening may already download; the attributes aren't named. *Change:* expose placeholders, ask by name first, then open and check again. — r11 1
- **I2** [gap] L398. Listing a cloud folder can make the provider fetch names and can fail offline; then nothing may be marked missing. — r11 2
- **I3** [wrong] L404–405. "Piece by piece" and the cancel depend on the provider; some fetch the whole file. — r11 3
- **I4** [gap] L883. The logon task's defaults stop the server: after 72 hours, on battery, low priority. Its restart after a crash isn't settled. — r11 5
- **I5** [gap] L666, 906, 932. A server without a window gets about 5 s at the end of the session and can't ask for more. — r11 6
- **I6** [unclear] L340, 1007. That a larger journal keeps its ID isn't documented, and the size set may not be the size asked for. — r11 7
- **I7** [wrong] L335. The causes of a gap are incomplete: a journal deleted, made again or being deleted. After those a larger one is no cure. — r11 8
- **I8** [gap] L346–355. The close record can come after the delete; removing one of several names isn't a deleted file. — r11 9
- **I9** [wrong reason] L356. The journal also reports a rename as two records; the reason against the change notification is another. — r11 10
- **I10** [gap] L378. Two names that differ by case can also stand in an ordinary folder, where a path opens only one of them; a write could go to the wrong file. *Change:* compare the opened file's ID. — r11 11
- **I11** [unclear] L382. NTFS's order in a listing is usual, not guaranteed. *Change:* the scan checks it. — r11 12
- **I12** [small] L331. An older Linux driver stamped a new journal ID, which is the safe side; no change needed. — r11 14
- **I13** [gap] L624. Whether a file goes to the Recycle Bin also depends on the file's size and the bin's settings, and the server has no window for the question; Linux isn't named. — r11 15
- **I14** [gap] L553. "No network" needs an AppContainer; Linux isn't named. — r11 16, r21
- **I15** [gap] L406, stage 7. Downloads and removals of local copies may leave journal records and must not count as changed photos. — r11 17
- **I16** [small] L536. Each probe needs a thread of its own. — r11 18
- **I17** [small] L157–167. A refused lock is tried again for a few seconds; a holder in a hung read keeps it; that WSL doesn't see it is not documented. — r11 19
- **I18** [wrong] L595. H.263 is in the static build. — r12 2
- **I19** [contradiction] L271–274. Names other than by case can share a sort key too (`1` and `01`). *Change:* a folder's key is built level by level with the exact name. — r12 3, 4
- **I20** [gap] L295–297. FTS5's trigrams find nothing for fewer than three characters; two characters have no rule. — r12 5
- **I21** [gap] L594, 600. AV1 on the GPU needs FFmpeg's own decoder beside dav1d, and dav1d must be built for the static build. — r12 7
- **I22** [gap] L636. Dolby Vision profile 5 is not the only one without a usable base layer (AV1's 10.0). — r12 8
- **I23** [gap] L671–672. What "the colour profile" is by format: a JPEG's Adobe marker, EXIF colour space, a PNG's colour chunks; BMP needs the app's own code. — r12 9
- **I24** [unclear] L698. Qt 6.12.0 does read the variable; its value must not contain `file` nor be empty, and the app must hand over an open device. — r12 10
- **I25** [unclear] L695. A plain-path attach is read-only only with `ENABLE_ATTACH_WRITE` off; URIs are also in the opener's default flags. — r12 11
- **I26** [gap] L86, 1062. How the Visual C++ runtime reaches the user under the GPL. — r12 12
- **I27** [unclear, small] L559. A progressive JPEG with missing scans is smoothed, so its lossless copy differs. — r12 13

## J. Work without a home, or in two stages

- **J1** [contradiction] L759, 938, 975. The scan tables (NTFS 1.15, 1.16, 5.2) are named only by stage 7, though stage 2 builds them. — r13 A1
- **J2** [contradiction] L794. Stage 2 promises new files on screen during a scan; telling the window is stage 7. — r13 A2, r17 D6, r24 9
- **J3** [contradiction] L643, 774. Stage 1 takes the whole Shutdown section, whose steps need stage 2's threads. — r13 A3
- **J4** [wrong] L1045. Error reports phase 7 needs a real dump, which comes with stage 5. — r13 A4
- **J5** [unclear] L754, 853. IMAGE_SIZE's type changes in stage 2 and its readers in stage 4; a stopgap is needed, against "unknown is never a number". — r13 A6, r14 10
- **J6** [gap, serious] L362–364. A deleted folder is never finished, so its photos are never marked missing. *Change:* at the end of a complete scan a known folder neither finished nor skipped is gone. — r13 A7
- **J7** [contradiction] L371, 944, 954, 1051. The listing file's size is measured with L3 and O10, which come later. — r13 A8
- **J8** [gap] L1051. Some G and O rows are of use only before a stage. — r13 A9
- **J9** [wrong] L1158. "Open questions: None": twelve groups of questions to the owner are open in the plans. — r13 B1, r15 "Unanswered"
- **J10** [gap] L753, 785. Parts 3 to 6 of the GUI thread plan have no step in stage 2. — r13 B2
- **J11** [gap] L811. GRID_LOAD R6, the Linux check. — r13 B4
- **J12** [gap, low] smaller rows without a home: the folder dialog's start folder, focus 5.3.5, VOLUME_OFFLINE 4.8, 10.11 and 13.12, CATALOG_SIZE verification 6 to 8, IMAGE_SIZE part F, the Dylint lint, phase 9, the 823 ms handler, error reports from helpers, two drives with one serial, the elevated helper's folder. — r13 B5
- **J13** [unclear] L321. The MFT read by the letter also for a small folder, about 8 minutes; the plan's cost rule is neither kept nor dropped; the first scan isn't named. *Change (owner):* where it costs less. — r13 B6
- **J14** [contradiction and unclear] rows that two stages take: C1 to C10 (TYPE_MISMATCH 1, LIVE_SCAN 8, VALUE_PROVENANCE 0, 2 and 7, D1, IMPORT_FAILURES 5.1, NTFS 1.12d, 1.13, 2.1 and 10.3b). C4 is the fuzz targets that decode whole pictures, in stage 1 (L107) and in stage 2 (L754). — r13 C, r24 12
- **J15** [gap, low] seventeen rows that a rule closes without the roadmap saying so. — r13 D

## K. Owner's decisions contradicted or left unclear

- **K1** [contradiction] L1006. The MFT read and a walk do *not* give the same content where a listing is stale, by the owner's decision of 2026-12-02. — r14 1, r15 5, r17 A9
- **K2** [contradiction] L374. The set-aside of the indexes also holds for a first import that goes on after a stop (D7, built). — r14 2
- **K3** [contradiction] L512, 551. "A failure never leaves the job idle until the user does something" against the failing drive and the crashing decoder; what ends the second stop isn't said. — r14 3
- **K4** [unmarked] L535, 1110. RM36 also changes D-L4 and D-L12. — r14 4
- **K5** [unmarked] L509, 528. RM12 also replaces LANE_TOTALS D23. — r14 5
- **K6** [wrong] L1111. IMPORT_TRACING's decisions are Q1 to Q9; D-1 to D-11 are defects. — r14 6
- **K7** [gap] L367, 766. Two of three decided guards of a resume aren't named. — r14 7
- **K8** [contradiction] L954. L3's cold runs on E: against the owner's decision not to time cold walks. — r14 8
- **K9** [unclear] L772. "Never worded text" could drop what Windows, ExifTool or FFmpeg said, which the owner keeps. — r14 9
- **K10** [harmless] L1080. GPU_BATCH's third decision (scaled hashing) is replaced too. — r14 11
- **K11** [contradiction] L914, 252. "Versioned edits" are kept, but RM9's turns are added and name no value. — r15 2
- **K12** [contradiction] L1049, 84. NIGHTLY D1 (this processor only) against RM41. — r15 3
- **K13** [unclear] L113. RM35 reads as if stage 3's counts are kept by triggers during an import, against G4 and G11. — r15 4
- **K14** [unclear] L893. "One program or two" though the owner decided one. — r15 6
- **K15** [gap] L395, 401. The online-only badge must differ from the cloud with a slash. — r15 7
- **K16** [unclear] L898, 914. "Keep-awake, off by default": only the permanent setting is off. — r15 10
- **K17** [small] L237. The session's last photo also needs the file's creation time. — r15 "Seen"

## L. Figures

- **L1** [gap] L1018. "All the plan's changes" isn't all; B2 and B3 aren't certain; with RM29's key, RM33's details and the sort tables, all left out of the 63 GB, it is about 93 to 110 GB. — r16 2, r3 12
- **L2** [stale] L862. The 120 s were one query outside the app, stopped at a cap, on 2026-12-01. — r16 3
- **L3** [inconsistent] L711. 95 defects without duplicates, "nine" with; the nine are six defects. — r16 4
- **L4** [incomplete] L579. 50 GiB is 5% of the drive with that as the upper limit; the 5% of the library holds at the default height only. — r16 6
- **L5** [small] L287, 1063, 476, 58. 226 and 225 GB; 1 to 1.5 minutes; 7.8 GB is calculated. — r16 9 to 11

## M. "Done when": tests that are wrong, or prove nothing

- **M1** [contradiction, serious] L190, 848, 970, 1029. The user's catalog is converted only when a stage is finished, but stages 3 and 6 and the hash storage are finished only after work on that catalog. *Change:* points marked "after the conversion". — r17 A1, r24 1
- **M2** [contradiction] L1029, 1016, 948. The hash storage and stage 6 wait for each other. *Change:* stage 6 waits for the tables, the run waits for stage 6. — r17 A2, r24 1
- **M3** [contradiction] L720–722, 428. The test wants one row "with the old data" for a photo saved over, but RM19 drops its turns. *Change:* "but for the turns of the one saved over". — r17 A3, r9 "What a done-when line leaves open"
- **M4** [wrong] L870–872, 963, 1001. "The same" counts for 10,000 and 10 million can't be equal; a fixed limit can be. — r17 A5
- **M5** [unclear] L793. A measured time that "does not grow". — r17 A6
- **M6** [contradiction] L847, 834. "Shown" in stage 3, while the app doesn't use the pages yet; "rare" has no number. — r17 A7
- **M7** [contradiction] L992, 997. Tests without a journal stand under "with an active journal". — r17 A8
- **M8** [wrong] L733, 658. A locked photo's write is not made "once it can be written" but at the next start. — r17 A10
- **M9** [unclear] L742, 688. A foreign temp path is ignored, not "refused". — r17 A12
- **M10** [wrong] L743. No encoder exists for some listed formats, CI has only the shared build, and "plays with its sound" can't be checked as written. — r17 A13
- **M11** [gap] L1033. "No more than before" needs a figure taken before, and the grid may not exist yet. — r17 A14
- **M12** [gap, serious] L717. The kill test passes if the rating or cut is forgotten. — r17 B1
- **M13** [gap, serious] L927. The same for the server: accepted edits that are lost but reported pass. — r17 B2
- **M14** [gap] L800. Refusing every entry of the edit log passes. — r17 B3
- **M15** [gap] L845. Making the search file again after every stop passes. — r17 B4
- **M16** [gap] L736. "Every rating it can read" can't fail. — r17 B5
- **M17** [contradiction] L930, 251. Last-write-wins passes the test that RM9 forbids; "a changed notice shows in both" against L248 and 901. — r17 B6
- **M18** [gap] L728, 547, 553. The helper test covers the import only, not the other uses and not the missing rights. (Rights: Q3.) — r17 B7
- **M19** [gap] L737–741. Backups' numbers, the reading back, the warning, and that jobs go on by themselves have no test. — r17 B8
- **M20** [gap] L960. "Opened once" passes with three decodes. — r17 B9
- **M21** [gap] L872. The list of what still grows names no place, and a short list passes. — r17 B10
- **M22** [gap] L962, 969, 790, 803, 873, 846, 844, 994, 1034, 862. Targets that are not stated or can't fail; some figures are the owner's. — r17 C
- **M23** [gap, serious] Test tools that no stage builds: a kill at a named step, one fake drive, a clock, the made-up catalog, elevated tests, an admitted virtual disk, a folder that tells case apart. — r17 D1
- **M24** [gap] L959. RM12's table also needs a forced decoder, a full disk and a restart in the middle. — r17 D2
- **M25** [unclear] L966. "The right data" is not stated for the nine cases. — r17 D3
- **M26** [gap] L745. How a test gets an online-only file. — r17 D4
- **M27** [gap] L925, 928, 931, 932, 970, 1005. What is done by hand, elevated or with a second account isn't said. — r17 D5
- **M28** [small] L722, 789, 801, 802, 923–924, 929, 998, 1032. Smaller faults of the tests, listed in the source. — r17 D6
- **M29** [gap] Work of stages 1, 4 and 6 that no test covers; three of stage 1's can lose a photo. (Compare C25.) — r17 E

## N. Open rows of ledgers and reference documents

- **N1** [gap, serious] L402, 232, 744. The thumbnails of online-only photos are also lost when the cache starts over: another layout, schema, picture version or catalog ID, or a damaged cache. — r18 1, r22 F27, r24 20
- **N2** [gap, serious] L511, 948. A file that has grown since its scan, but is quiet while it is read, is stored as if it were the scanned one. — r18 2
- **N3** [gap] L743, 600, 1062. Stage 1's test needs a static `gallery.exe`, which was never linked from the present sources and is planned for the release. — r18 3
- **N4** [contradiction] L1107, 1093. Four questions that stage 2's design must answer are sent to `OPEN_ITEMS` (the write gate, the window's writes thread, the jobs' stop, `Settling`). — r18 4

## O. Language

- **O1** [unclear, high] L445–449, 763. "ID" is the drive's in one sentence and the catalog's in the next. *Change:* two terms. — r19 1, r11 13, r6 D
- **O4** [unclear] L262. "Saved at once". — r19 7
- **O5** [lost] Rules. Nothing says whether a present-tense sentence is built; only L624 carries "(to build)". (Compare H17.) — r19 9, r8
- **O6** [unclear] L201. "Or at the next start"; "where the catalog can be read". — r19 10
- **O7** [unclear] L259–261. "Copied into its plan first": done or to do. — r19 11
- **O8** [gap] L317, 362, 419, 447, 615, 989. "Full scan", "complete scan" and "full rescan" aren't defined, nor whether a folder or a drive. — r19 14, r22 F20
- **O9** [unclear] L198, 228, 235, 501. "Place" as a sort value and as a path, both within RM8. — r19 16, r3 17
- **O10** [unclear, small] L511, 512, 515, 536, 565, 141, 193, 204, 302, 400, 637 and 1048, 1071, 917, 978, 684, 286, 151, 668, 1016. Sentences with two readings, listed in the source. — r19 17 to 19, 21, 23, 24, 26, 28 to 35, C

## P. At the size of the user's library

- **P1** [wrong, serious] L362–363, 135. Finishing a large folder is one write of up to 9.2 million rows, or a set in memory; stage 3 removes the index order that could avoid it. — r20 1
- **P2** [gap] L319, 987. The reread of all files is days (27 hours at best) and isn't said; whether it goes on after a stop. — r20 2, r22 F14
- **P3** [lost] L567. The run over E: takes 2 to 8 days, and what is known of its rate. — r20 3
- **P4** [gap] L188, 838, 1019, 1063. Disk room was never added up; later steps don't fit on D: with kept old files. (The figure of free space is of 2026-12-20.) — r20 4, r22 F9
- **P5** [gap] L428–438. On a renumbered drive every file becomes a waiting find: about 15 GB, and hours to days of checks. *Change:* recognise the drive as a whole. — r20 6
- **P6** [wrong] L283, 298, 904. An answer of a search as "a list of IDs" grows with the library. — r20 7
- **P7** [wrong] L341, 355. Reading a journal takes seconds; looking up its files takes hours. (Compare E14.) — r20 8
- **P8** [gap] L351–352, 476. Finding a copy of one deleted photo has no index, so it is a pass over the library each time. — r20 9
- **P9** [gap] L197, 474, 584. Turns for each backup and the list of missing photos have no index. — r20 10
- **P10** [gap] L300, 304. The search file is likelier 4 to 8 GB; names not indexed yet are read directly without a bound. — r20 11
- **P11** [gap] L184, 213, 432, 461, 474, 493, 524. Lists and questions that can hold thousands to millions of entries, without pages or one answer for all. — r20 12
- **P12** [gap] L508. A file that is gone lists its folder; 1,000 gone files list a folder of 9 million 1,000 times. — r20 13
- **P13** [gap] L368. Looking up each missing file by its ID: hours, unless in the drive's order. — r20 14
- **P14** [gap] L217–219, 782. C: has 22 GB free, so stage 1's rule stops all jobs until C12 is built in stage 2. (Compare C6: most of C12 is built.) — r20 15
- **P15** [gap] L192, 906. The conversion takes 1 to 2 hours with the app closed; progress for it comes only in stage 5. — r20 16
- **P16** [gap] L596. The sound codecs need every video opened: 4 to 7 hours of E:. — r20 17
- **P17** [gap] L241–244, 862. Filter counts start again at each change and never finish during a scan. — r20 18
- **P18** [gap] L608. Looking under every numbered name grows with the square. — r20 19
- **P19** [gap] L382. A listing "read to its end first" is held in memory. — r20 20
- **P20** [gap, small] L136, 402, 583, 201, 476. Subfolders of a moved folder; the cache filled by online-only photos; lists for each group; a long read during a backup; one or several connections. — r20 21

## Q. Security and privacy

- **Q1** [gap, serious] L157, 882, 931, 1005. Nothing protects the data folder, backups, token and program files from another Windows user; on D: every signed-in user may modify new files. — r21 F1
- **Q2** [gap, in use today] L671. The reverse image search sends the photo's position now: JPEG, PNG, WebP, GIF and BMP go out as they are. *Change:* first change of stage 1. — r21 F2, r8 15
- **Q3** [gap] L553, 728. No test shows that a helper has no rights, and no means is named. (Compare I14.) — r21 F3
- **Q4** [gap] L548–553. What a helper returns is checked for turns and crops only. — r21 F4
- **Q5** [gap] L544, 705. ExifTool reads crafted photos with the user's full rights, and isn't named as an exception. — r21 F5
- **Q6** [gap] L294, 301–304. A crafted search file reaches FTS5. (The means: F6.) — r21 F6
- **Q7** [gap] L197–215, 668. A backup is trusted more than a catalog, and a restore can turn write-back on. — r21 F7
- **Q8** [gap] L207. The second disk is known only by its folder; another drive at that letter gets the names. — r21 F8
- **Q9** [gap] L491–494, 201. What is left after a deletion: backups for about a year, old catalogs, logs. — r21 F9
- **Q10** [gap] L73, 95, 908, 1045. Error reports are the second way out and aren't in the reviews before first use; the consent text. — r21 F10
- **Q11** [gap, partly inferred] L544–554. A crashing helper can hand photos to Windows' own error reports. — r21 F11
- **Q12** [wrong] L892. The token doesn't keep out programs that run as the user. — r21 F12
- **Q13** [gap] L984, 1005. How long the elevated helper lives; its parsers; names the user may not see. — r21 F13
- **Q14** [gap] L90–101, 1064. No general rule for features that send something; whether a saved copy keeps its position. — r21 F14
- **Q15** [gap] L97. No stage builds the lint of "few doors". — r21 F15, r24 11
- **Q16** [contradiction] L105–108. A weekly fuzz run in a public repository can publish a new weakness. — r21 F16

## R. What the user meets

- **R1** [gap, serious] L144, 213, 432, 440, 464, 474, 619. Questions have no home until stage 6, and the inbox deletes them. *Change (owner):* one list of questions, from stage 1. — r22 F1, F32, r24 10, r6 14
- **R2** [gap] L326, 987. After a refused scan it isn't said whether the drive is still followed. — r22 F2
- **R3** [gap] L346, 362, 474. Photos leave the grid and nothing says so. — r22 F3
- **R4** [contradiction, serious] L419, 428, 449, 950. A replaced drive has three rules and three outcomes; one drops waiting turns. — r22 F4
- **R6** [gap] L188–193. A migration of hours starts unasked, from stage 5 at logon. — r22 F6
- **R7** [gap] L205–217. A backup that keeps failing or an old second copy is never told. — r22 F7
- **R8** [gap] L204. The warning about dropped ratings has no answer, and then backups grow without end. — r22 F8
- **R9** [contradiction] L217, 516, 586. Low room has three rules, and by the letter ratings aren't written on a nearly full photo drive. — r22 F9
- **R10** [gap] L615–622. A leftover blocks a photo for good and only a list says so. — r22 F10
- **R11** [contradiction] L400, 408. An edit to an online-only photo waits silently, or offers a download. — r22 F12
- **R12** [gap] L365–367. A Rescan throws away hours of a stopped scan, also when the app itself offers it. — r22 F13
- **R13** [unclear] L337–339. "Don't ask again" may end the offer of a scan too. — r22 F15
- **R14** [gap] L318, 326, 944. At stage 7's first start folders have no position, so every drive offers a scan. (Compare E5.) — r22 F16
- **R15** [gap] L316, 988. Until stage 7 nothing says that new photos need a scan. (Compare E4.) — r22 F17
- **R16** [gap] L346. Kept messages that only a walk clears stay for ever. — r22 F18
- **R17** [gap] L342, 988. "The drive's row" doesn't exist. — r22 F19
- **R18** [gap] L440, 461. A new photo beside an open question looks as if its rating was lost. — r22 F21
- **R19** [unclear] L351, 461. "The whole group" has no end with a live journal. — r22 F22
- **R20** [gap] L512, 522. A failing drive: no ground for the answer, no advice to copy first. — r22 F23
- **R21** [gap] L882, 901. From stage 5 the server may need an answer with no window open. — r22 F24
- **R22** [gap] L678. A damaged or missing catalog: no choices named; today's text tells the user to rename a backup. — r22 F25
- **R23** [unclear] L214, 317. After a restore into an empty catalog the grid may stay empty. — r22 F26
- **R24** [gap] L668. Ratings given while write-back is off are never written later, and nothing says so. — r22 F28
- **R25** [contradiction] L533, 538, 506, 512. Messages for a drive that doesn't answer overlap. — r22 F30
- **R26** [unclear] L251, 930. Which value holds until a conflict between two clients is answered. — r22 F33
- **R27** [gap] L437. Waiting finds are a number without names. — r22 F34
- **R28** [gap, small] L193, 565. The questions about reading everything again have no "not now". — r22 F35
- **R29** [gap] L579. The full cache is a warning that comes back with each new number. — r22 F37

## S. Order, seen as a graph

- **S1** [wrong] L48. Stage 2 needs much more of stage 1 than the opener: backup, rebuild, joining, removal, cloud mark. — r24 4, r6 25
- **S2** [gap, serious] L190, 649. "First" protects the user last: all of stage 1 must be finished before it reaches the catalog; and the refusal to convert is built by no stage, nor can a build tell a copy from the original. *Change (owner):* stage 1's parts reach the catalog one by one. — r24 5
- **S3** [thrown-away work] L1016, 820, 827. `analysis` is made anew twice and the Duplicates filter written twice, unless the hash tables are made in stage 3's migration. — r24 7
- **S4** [gap] L785, 857, 753, 102. The messages between window and catalog, the rewrite of GUI_THREAD_PLAN and the data file of reviewed versions are in no step. (Others of that list: D16, F4, Q15, S2, P16.) — r24 11
- **S5** [contradiction] L135, 777, 1133. The adoption of hidden folders is cut into pages in stage 2 and deleted in stage 6. — r24 12
- **S7** [gap] L774, 781. Stage 2's step 4 needs step 8, which comes after step 5, which needs step 4. — r24 13
- **S8** [unclear] L633, 637, 895. RM42's test waits for the stage whose design needs its answer, and "it starts after stage 5" can mean the test or the player. — r24 15, r4 20
- **S9** [wrong] L53, 987. RM18's reread needs the hashes themselves, not only their tables. (Compare E10.) — r24 16
- **S10** [gap] L759–768. The scan design's list leaves out what later stages add. — r24 17
- **S12** [gap] L950, 310. RM44 is enforced four stages after it is relied on, and says nothing of folders already added. (Compare E9.) — r24 19, r22 F36
- **S13** [small] L756, 809, 49, 772, 779. The status rows come a stage late; stage 3's row leaves out its gate; the photos' time zone needs a read; LD23 goes with the old list. — r24 20

Further sources of entries above: D1 also r17 A4, r24 2; D2 also r24 3; D9 also r20 16, r24 8; D12 also r19 12, r24 20; D14 also r24 14; E1 also r15 1; E6 also r7 5, r22 F16; E9 also r18 5;
E14 also r7 6, r16 8; E15 also r19 22, r22 F29; F2 also r7 2; F7 also r16 1, r20 5; F10 also r15 8; C12 also r17 A11; C14 also r13 A5, r19 36, r24 12; C6 also r24 12; K15 also r22 F11;
K3 also r22 F31; B10 also r19 27; B39 also r19 25; J4 also r24 6.

## Results of the validation

Done 2026-12-23, by reading the roadmap, the plans, the code and the documentation of the libraries. **Nothing was built or run.** Ten reviewers tried to disprove each finding; the evidence for each ID is in `D:\PhotoGallery\dev\roadmap-review\round3\validation\v1.md` to `v10.md`. The roadmap has not been changed.

| Verdict | Count | Meaning |
|---|---|---|
| Confirmed | 252 | The defect is real. The proposed change may still be wrong, see below |
| Partly | 120 | A part of it is real |
| Refuted | 15 | No defect, nothing to change |
| Not decidable by reading | 2 | Needs a test |
| **Total** | **389** | 402 were reviewed, and 13 of them merged into others |

In the lists below, "as written" means that the finding holds and its proposed change can be used as it stands. Where a change is given here, it **replaces** the one in the entry above. "Data" marks what can lose or spoil a rating, a mark, a turn or a photo. "Decision 1" to "Decision 16" are the owner's, listed at the end.

### Merged entries

These IDs are used in the reports and in `v1.md` to `v10.md`, and no longer here. Their lines, content and sources are in the entry named.

| Merged | Into |
|---|---|
| A34 | M3 |
| D10 | S1 |
| D18 | S8 |
| F8 | L1 |
| F11 | O9 |
| G5 | H14 |
| H18 | Q2 |
| H22 | A27 |
| O2 | C21 |
| O3 | B25 |
| R5 | B29 |
| S6 | J14 (row C4, the fuzz targets) and H35 (their weekly run) |
| S11 | A32 |

Single rows of lists were merged too: line 319 of O10 into E12, and lines 726 and 794 of M28 into C3 and J2. E16 and I19 stay apart, but are settled by one change; so do E17 and A9.

### Checked again in the code by the coordinator

These were read in the code a second time, and hold:

- Turning a photo queues a write into its file even when writing into files is switched off (`crates/catalog/src/queue.rs`, `queue_rotation`; `crates/app/src/library.rs`, `turn`).
- After a file is saved over, the next import puts the new file's own rating in place of the user's, unless a write still waits (`crates/catalog/src/pair.rs`, `replace`; `crates/catalog/src/writers.rs`, `sync_file_rating`).
- Two connected drives with the same serial, such as a cloned drive and its original, are merged into one on Windows. The refusal compares devices, and the device is always empty there (`crates/platform/src/mounts/reader.rs`, `table`; `crates/platform/src/dir.rs`, `Lister::device`).
- A second border cut can delete or overwrite the only whole copy that a failed first cut left (`crates/writeback/src/inplace.rs`, `replace`).
- The pairing's rule for a renumbered drive wants the same file reference and the same folder row, so it doesn't cover photos copied to a new disk (`crates/catalog/src/pair.rs`, `SAME_NAME`).
- The "cache is full" message gives the number of thumbnails made as the number not made (`crates/model/src/notice.rs`, `CacheFull`; `crates/wording/locales/en/text.ftl`).
- The room check before the catalog is compacted asks for the system's temporary drive, not the catalog's (`crates/catalog/src/lifecycle.rs`, `vacuum_if_owed`).

### One rule for a file found at a known photo's place

The changes of A2 to A9, A15 to A17, A33 and A39 contradict each other when taken one by one. They are replaced by this order, which was played through for each of those cases. "File reference" is the drive's number for a file.

1. The file at the place is another known photo, by its file reference: that photo moved here with its data. The one that was here is missing and keeps its own.
2. Else it has the last known size and time of the photo that was here, and no differing fingerprint: it is the same photo, put back. It keeps everything.
3. Else it matches a missing photo by content (RM43, RM28): that photo moved here with its data. While that is still a question, the file shows the data of the place, and those values do not count as set on it.
4. Else the old file is looked up by its file reference. It moved with its data, and the file at the place is a new photo, if the old file has a photo's name that the catalog did not have, and the new file neither has the old one's creation time nor came within 10 seconds.
5. Else the photo was saved over. The file at the place gets the rating, the verdict and the fix mark. They are a copy where the old file still exists (a backup by renaming, another hard link).
6. In case 5 the old photo's data, size, time and fingerprint are kept as an entry without a place, which only a match by content can still take up.

Only the photo that was present until this scan can be saved over, or one deleted at most 10 seconds before (decision 4). In step 3, decision 1 says what passes without a question. A file that the app itself makes is always a new photo.

### A. How a photo keeps its data

- **As written:** A10 (also store the hash that each write of the app makes), A12, A14, A15, A16, A18, A21 (name the counter `turns_queued`), A23, A28 (also flush the copy first), A29 (the temp's name comes from the record), A31, A37 (with the path compared without the drive), A40 (with the entries of A22, A30 and A31), A44.
- **Partly:** A6, A13, A17, A21, A23, A25, A31, A35, A36, A38, A43. All others are confirmed. **Data:** all but A13, A21, A23, A25, A31, A36, A37, A40 to A44.
- **A1** Decision 1. For data set aside and for a drive that is given up, nothing is joined without a question. "Knew it beside the old one" can't decide it, since real moves look the same.
- **A2 to A9, A17, A33, A39** The rule above. A7 is not the owner's: RM17 and the test at line 722 settle that both files get the data. A9 also needs "and no present photo with the same name, size and time".
- **A11** A match by the values from before the app's own write is never joined without a question, and the question says what that copy lacks.
- **A13** Store the time of the deletion on the missing photo, and the end of a copy only for finds not yet matched.
- **A19** The rule is "while nothing is known of what the file held", not "before the first import", so that it covers a photo saved over.
- **A20** As written. A rating the user cleared also counts as data, or the file's old rating returns after a move.
- **A22** The entry is set aside with the photo its data went to, and comes back only to its own file. "Not set aside" would lose data.
- **A24, A38** One rule: turns and border marks belong to the picture, not to the file's size and time. If another program changed the picture, a waiting turn is not made, and the user is asked (decision 3). Dropping turns after any change would lose the turn of a video whose title was edited.
- **A25** If the user turned the photo meanwhile, all its turns stay.
- **A26** Decision 2. It needs a value known before: on a file read for the first time, or saved over, A19 holds.
- **A27** "The user's data on the photo is copied, with the changes that wait; place, identity and what is known of the file stay the new photo's." And where the new file's own rating differs from the one shown, a write is queued if writing into files is on.
- **A30** As written, and the list's delete button says when an entry holds a write that has begun.
- **A32** From stage 2 on, a find left open is stored as a question, with its marks, and the photo is shown. Stage 6 asks these questions. Only photos that went missing before stage 2's marks are merely listed. Stage 1's list of parted rows is the one list of R1.
- **A35** The change is harmful: a reject could pass to a good copy that has been known for years. A journal pass notes the mark as a scan does (E2), and line 353 is narrowed to "no usable journal on the old photo's drive".
- **A36** All present photos count, whenever added; one question. Different fingerprints close it, equal ones don't, and nothing is asked if the copy already has the same data. This holds where a journal shows the deletion; otherwise the list of missing photos is enough.
- **A41** The fingerprint is the hash of the file's bytes, made of the file as it is now. The pixel hash is a second word.
- **A42** A scan is complete for a photo when its library folder was walked to the end, its old folder could be read, and its file reference was looked up on the drive. Where a drive can't be asked by reference (ext4), every library folder on it was walked since.
- **A43** "A photo that was changed, or renamed without a fingerprint, as well as moved".

### B. Crashes and edits at the same time

- **As written:** B2, B3, B5, B6, B10, B13, B14, B17 to B21, B23, B28, B30 to B32, B34, B39.
- **Partly:** B16, B21, B22, B30, B37, B40. **Refuted:** B35. All others are confirmed. **Data:** B1 to B9, B11, B18 to B20, B34, B36, B38.
- **The edit log as one design (B1 to B7, B11, B16, B36, B37).** The changes break each other one by one. The most proper form: **every edit goes to the edit log first**, so there is one path and one order. An entry names its format, the client, its number, the catalog, the photo and the value it replaces. It is compared with the catalog and the waiting entries, stored and answered under one lock. The writer empties the log in order, before anything else. A failure keeps the entry and the order; a refusal, or an entry that panicked twice, is decided and told to the user. Every reader, the backup included, takes the waiting entries in: the log first, then the catalog, skipping what the catalog already has. The cost is a second flush for each edit.
- **B7** A client with a waiting entry is never forgotten.
- **B8** Writes that have begun are finished, those not begun are dropped, the steps are stored, and no edits are taken meanwhile.
- **B9** Only for a photo the catalog knows.
- **B11** No migration, restore or removal begins without a backup on the catalog's drive. Repairing a damaged catalog does not depend on one.
- **B12** Read up to a state, make one synced commit that writes something, then index only up to that state.
- **B15** One counter rises after each commit; the number of a kind is the counter's value at its last change.
- **B22** One clause at line 779, with the short wait the plans already set.
- **B24** Only while the helper has a file and is not waiting for the app.
- **B25** RM12 gets the rule: a read that does not come back means that the drive does not answer (RM36). The file is not counted as failed, and only that drive's work waits. Line 907 keeps what stage 5 designs: when a read is given up, and what becomes of its thread, its helper and its open file.
- **B26** At the second crash a new helper decodes a built-in test picture. If that works, the file is bad; if not, the job stops.
- **B27** As written. How a photo's file is shared with a helper still has to be designed.
- **B29** Decision 5.
- **B33** Every file beside the catalog is closed before the lock is released; if a thread hangs, the lock goes with the process.
- **B38** Second half as written. The first is not the owner's: a restore puts the backup's values in place.
- **B40** "Crashes or hangs" in lines 550 and 551.

### C. Stage 1

- **As written:** C1 (its wait ends with the next listing of the folder), C2 (joined with A29), C3, C4, C7, C9, C11, C12, C13, C14, C16, C17, C19, C22.
- **Partly:** C2, C7, C9, C10, C14, C15, C21, C25. **Refuted:** C20 (line 711's "nine" is right). All others are confirmed. **Data:** C1, C11, C19, C21.
- **C5** Can't be read: all three off until it can be read. Can't be understood: off until the user turns them on.
- **C6** Line 218 names the catalog's drive. What is left is the room check named above.
- **C8** The cut is recorded when asked. A waiting cut is set aside with the folder, not dropped.
- **C10** Not the owner's. The backup holds every photo with the user's data, or whose file holds a rating the catalog doesn't, since a cleared rating counts too.
- **C15** The change is wrong: a cloud folder is itself a reparse point. The scan reads the attributes beside the tag.
- **C18** A saved search result never replaces a file. Comparing pictures is for cropped copies.
- **C21** Two rules, told apart in the text. A migration follows decision 5: repair, ask, set aside, go on; it leaves nothing out without asking. The repair of a damaged catalog leaves out what it can't read, lists it, and goes on without asking. "A migration never does" in the entry above is out of date.
- **C23** The edit stays in the catalog and waits. The replaced version gets a name of the app's form.
- **C24** Decision 14, no figure.
- **C25** Three rows fail: two edits of one value in stage 2, RM18's reread, and equal hashes on both systems.

### D. The order of the work

- **As written:** D1 to D8, D11, D12, D15 to D17. **Partly:** D8, D13. All others are confirmed.
- **D9** Decision 6; see the order below. **D13** A small table made in stage 7, no columns. **D14** The generator is built before the first conversion.

Proposed order:

1. **Before any change to a catalog:** the one opener, the refusal to convert the user's catalog, the generator for large made-up catalogs, backup and restore.
2. **Stage 1** adds small tables only, in place, part by part (decision 7), each with its step to go back. It takes the refusal of two drives with one serial, and the static app's test (decision 8).
3. **Stage 2** ends with the first conversion, into a new file with the old one kept (decision 6). A new step 10 holds the messages between window and server and the edit shown as waiting.
4. **Stage 3** makes the second and largest conversion, also into a new file with the old one kept, with empty tables for hashes, pairs, colours and details.
5. **Stages 4 to 7** add small tables only. The test of RM42 comes before stage 5's design is finished.

### E. Scans and the journal

- **As written:** E1, E6 to E9, E11, E12, E14. **Partly:** E2 to E5, E10, E13, E15, E17. All others are confirmed. **Data:** E2.
- **E2** As written, with A35's correction. **E3** Not the owner's: RM38 already says "only offered"; line 939 says "3.16 as RM38 changes it". **E4** "From stage 7 on" in line 316. **E5** "A missing position is no gap, and no larger journal is offered for it." **E10** Every write of the app's, turns and cuts included. **E13** "Making or enlarging a journal". **E15** "For the journal" in line 340.
- **E16** The exact name must not be in every key, since that would part `Photos` and `photos` on two drives. For each level: the sort key, the upper-case key, and the exact spelling only for the second of two folders that differ by case in one parent.
- **E17** A move only if the old name is gone. The rest is A9.

### F, L, P. Grid, search, figures and scale

- **As written:** F1 to F5, F9, F10, F12, L2 to L5, P2, P6, P12, P13, P16 to P19. **Partly:** P1, P3 to P11, P15, P20. **Refuted:** P14 (SQLite's temporary files are on the catalog's drive since 2026-12-18). All others are confirmed.
- **F6** The fork takes FTS5 out of the list that starts with every connection; only the search file's opener starts it. **F7** The key is in the index only, unless a measurement asks for a column. **F13** A client takes a new ID at each start.
- **L1** One sentence for the catalog's final size: about 93 to 111 GB, calculated.
- **P1** A large folder's listing is sorted on disk by the index's key and walked beside the index, in pages.
- **P2** Decision 9. A full reread takes 1.5 to 3 days at full speed, calculated.
- **P3** The disk alone needs about 1.5 to 3 days; the processor probably more. No one has measured the decode at full size.
- **P4** D: has 370 GB free (2026-12-23). All of stages 2 to 6 fits with both old catalogs kept, and 130 to 153 GB stay above the 20 GB floor. The later semantic model (225 GB) does not fit.
- **P5** A drive that holds a known drive's folders, names, sizes and times, while that one is away, is offered as "This is the same drive".
- **P7** "Hours" is refuted. Reading a journal of 320 MB took 2 to 16 seconds, without acting on it.
- **P8, P9** Missing photos and known names are found by one seek in each folder. Only turns need an index, made in stage 3's conversion.
- **P10** Measured on names of real length. **P11** The rule on pages and one answer for a group; its rows on lines 493, 524 and 947 lack only pages. **P15** The preparing screen exists; the time is to be stated. **P20** Decision 11, for the cache filled by online-only photos; its other rows as written.

### G, H. References, words, and what the rewrite lost

- **As written:** G1 to G3, G6, G7, G9 to G13, G15 to G20, G22, H1, H2, H12, H20, H25, H31 (by the type name, not the number), H35. **Partly:** G7, G8, G14, G20, G21, G23, H2, H5, H7, H8, H10, H14, H15, H16, H17, H19, H23, H28, H29, H32, H37. All others that are not refuted are confirmed. **Data:** H10.
- **Refuted:** H3, H4, H9, H11, H13, H21, H24, H26, H30, H33, H34, H36. H13's change would have been wrong: the present FFmpeg is built without libzvbi. Lines 39 and 910 of `VIDEO_PLAYER` still say otherwise and are corrected.
- **H5** Line 559 says "the GPU decoders measured", since not all were. Line 564 says that no such test exists yet: equal pixels were seen with another build of libjpeg-turbo, not with the app's own and not on Linux.
- **H10** The reason for the rating rule isn't needed. For line 432, what "certain" means is: decision 1 lets it pass without a question. The same folder and name is not enough, since a photo parted by the old rule looks the same as one that was deleted and later replaced.
- **H15** With E11, which rewrites the second limit: "20 of the last 1,000 stops a drive that fails often. 1,000 in all stops one that fails 1 file in 200, which the first limit misses."
- **H32** One text with H23 at line 258: "no list is saved to disk, except the few matches of a narrow filter, for as long as its view is open (stage 3)".
- **G4** Only the rechecks for another instance's lease go. **G8** "A1 (W10)". **G14** Decisions 3 and 4 and the trimming of 6 go to line 1063. **G21** Words for set aside, cut and crop, lane, root, placeholder and image key. **G23** Added to line 906, with I4.
- **H6** RM25's list is what both builds must play; no whitelist refuses the rest.
- **H7** The app proposes the fixed local disk with the most room, other than the catalog's. **H8** "And not a copy of the catalog" at line 198. **H14** One text with B31: "The lock is a new file. Neither `.live`, which every connection holds shared, nor `window.lock`, which lets the app go on when it can't be taken, can serve. `.live` is held beside it only to keep out builds from before the lock." **H16** "The rules are the owner's decisions; only the owner changes them."
- **H17** Not seventeen sentences. One at the top: the rules say what holds when their stage is built. Beside it a short list, "Until stage 1 is built": `pg-driver`, the image search (Q2), removing a folder, and a second cut after a failed one. "No fuzz target decodes a whole picture" is false.
- **H19** Only 7.16's feed at line 809 and "none is corrected yet" at line 6. **H23** "May be approximate" at line 258. **H27** One text with B10. **H28** At line 1118. **H29** Corrected in the plan. **H37** Only the number of helpers, and decision 8 of `MOUNT_POINTS_PLAN`.

### I. Facts about Windows, the libraries and the formats

- **As written:** I2 to I5, I7 to I9, I11, I13 to I18, I21 to I24, I26, I27. **No change needed:** I12. **Partly:** I1, I2, I3, I10, I13, I17, I20, I25. **Not decidable by reading:** I15 (which records a cloud download leaves). All others are confirmed. **Data:** I5, I8, I10.
- **I1** The online-only mark has to come from the listing, since opening by name can't show it. **I5** The server also needs a hidden top-level window to be told that the session ends. **I6** Line 1007 must not demand that the journal keeps its ID. **I10** The check belongs in the one opener of originals, for reads too. **I19** As E16. **I20, I25** One clause each; the plans have the rest.

### J. Rows without a home

- **As written:** J1, J3 to J7, J11. **Partly:** J1, J2, J4, J9 to J12, J14, J15. All others are confirmed. **Data:** J6, and the row on two drives with one serial in J12.
- **J2** "Is in the list when its folder is opened again." **J8** The present form of O8 and O13 is dropped; they are built with L2. **J9** Five rows are real: the pairing's gaps (c) and (d), the cold runs, the raw read of E:, the check at each start, and four questions on error reports. **J10** Stage 2's new step 10. **J12** Rows on VOLUME_OFFLINE, CATALOG_SIZE 6 to 8 and Dylint have a home. **J13** Decision 10. **J14** As written but for C1 (whole in stage 4) and C7. **J15** NTFS 3.16 contradicts line 317; NTFS 6.4 is done.

### K. The owner's earlier decisions

- **As written:** K1, K2, K4 to K6, K9, K10, K13, K15 to K17. **Partly:** K3, K7, K11, K12, K14. All others are confirmed.
- **K3** One sentence: the job goes on when the user asks, or with a new version. **K7** In line 766. **K8** Still open, for stage 6. **K11** Moved from "Kept" to "Changed". **K12** Half a sentence at line 1049. **K14** Named at line 893; it belongs to stage 5's design.

### M. "Done when"

- **As written:** M1, M2, M4 to M7, M9 to M15, M17 to M21, M23, M24, M27. **Partly:** M4, M10, M22, M23, M27 to M29. All others are confirmed. **Data:** M12 to M14, M16, M19, M29.
- **M3** Each photo has one row, with the new rating and the old verdict and fix mark. The one on the renumbered drive keeps its turn. For the one saved over with another picture, decision 3 replaces the wording "has none": a turn that waits is not made, and the user is asked. Line 428's "drops them" changes in the same way.
- **M8** The rule changes, not the test: a held file waits as in RM12, a read-only one counts as "access refused". "At the next start" can be weeks away once the server runs for weeks.
- **M16** The test damages known pages and knows what was on them; every rating, mark and turn whose own row can be read is kept or set aside.
- **M22** Line 844 is fine. Lines 962 and 873 need figures (still open, for stages 6 and 5). **M25** A table of results, from the rules. **M26** Real test placeholders made by the test. **M28** Lines 929, 998 and 1032 are fine. **M29** Background work does have a test (line 962).

### N, O, Q

- **As written:** N1, N2, O4 to O7, O9, Q2, Q3, Q5, Q8, Q12, Q13, Q15, Q16. **Partly:** N4, O10, Q7, Q9, Q10, Q12 to Q14. **Not decidable by reading:** Q11 (the change is right either way). All others are confirmed. **Data:** N1, N2, O8, Q1.
- **N3** Decision 8. **N4** To stage 2's design.
- **O1** "File reference" for the drive's number, already in line 229. It goes in before the other changes. **O6** Only a repair goes on without a backup (B11). **O8** A complete scan is one library folder walked to its end; a drive is scanned completely when each of its folders is. **O10** Lines 565, 141, 302, 400, 978, 684, 286 and 1016 are fine; line 204 is decision 13.
- **Q1, Q4, Q6, Q7** The corrected changes are in `v4.md`, outside the repo. **Q9** Decision 15. **Q14** Decision 16. **Q10** Its part on consent fails.

### R. What the user sees and is asked

- **As written:** R6, R11, R15, R16, R18, R19, R22 to R24, R26, R28. **Partly:** R3, R4, R8, R9, R11, R13, R14, R18, R25, R29. All others are confirmed; R14 is mostly E5. **Data:** R1, R2, R4, R7 to R9, R24.
- **One design in place of about 15 new messages:** one window for everything that must be settled before the library opens; what an edit or a drive waits for is shown at the photo or the drive; one list of questions from stage 1, the same list as line 474's; offers are buttons and not questions; the inbox tells once for each cause. It covers R1, R10, R21, R22, R25 and R28 without a rule of their own.
- **R2** As written, and a journal pass does not count as a complete scan while a gap is open. **R3** The present note stays, is updated by the journal pass, and opens the list. **R4** On a disk the user accepts as the new one, a file at the same path with the same size and time is the same photo and keeps everything. **R7** One lasting message: no good backup since a date, and why. Its room is decision 12. **R8** Decision 14. **R9** Writing into a photo needs only its own room on that drive. **R12** No "Continue" button; the button reads "Start again". **R17** The folders are grouped under their drive, no second list. **R20** Two answers, "Go on" and "Leave it stopped". **R27** The number opens a list, without "It is a new photo". **R29** No message for a cache that reached its limit.

### S. The order as a graph

- **As written:** S1, S5, S7 to S9, S13. **Partly:** S4, S7, S9, S10, S12. All others are confirmed. **Data:** S2.
- **S2** The refusal to convert is the first piece built. Part by part: decision 7. **S3** As written, and "though not built" goes from line 69. **S4** In stage 2's step 10. **S10** The missing entries are added to line 759's list. **S12** Windows already refuses such drives; Linux's list and folders added earlier are left.

### New defects found by the validation

- **X1** data, today: two connected drives with one serial are merged on Windows. Stage 1: compare the volumes' GUID paths, refuse both, test it.
- **X2** data, today: turns are written into files with writing switched off, so line 668's safeguard would not protect photos.
- **X3** data, today: a second cut can delete the leftover of a failed one. Line 622 cures it; its test covers an early error too.
- **X4** data, today: a rating in a file that was saved over replaces the user's. With A19 and decision 2.
- **X5** data: a reject can pass to an original without a question when a backup was scanned first and the rejected backup is then deleted. Decision 1: a reject passes without a question only when the move is proven.
- **X6** data: values a file got from its place count as "set on the new photo" in line 469. Settled by step 3 above.
- **X7** data: the pairing's rule for a renumbered drive can't reach a library folder on that drive. With A37 and R4.
- **X8** data: the edit log has no format version, so an upgrade could drop accepted edits.
- **X9** data: the salvage deletes the children of lost rows, readable ratings included (`BOUNDED_MEMORY_PLAN`, 2.2.7). They are set aside.
- **X10** data: line 733 asks that no turn is lost, line 429 drops the turn of a photo saved over. The turn is not dropped; the user is asked (decision 3).
- **X11** data: a write must also check that the resolved path of a temp or a copy is under its folder.
- **X12** An older build that meets the new migration's files can't open the old catalog. The new migration uses its own file names.
- **X13** Applying the edit log at the start has no way on when the drive is full. The start goes on, with the entries read by every reader.
- **X14** `RECALL_ON_OPEN` and `FILE_ATTRIBUTE_EA` are the same bit, so a local photo with extended attributes might look online-only. The probe of line 708 covers one.
- **X15** Undoing a turn already written is not defined: the undo queues the opposite turn.
- **X16** `files.hashes_due` has to be in stage 3's conversion, and no rule says when the hash storage may convert the catalog.
- **X17** Steps 9 and 10 of `LIVE_SCAN` (stage 7) redo what stage 4 builds.
- **X18** The thumbnail cache can skip photos after a power loss, as B12.
- **X19** The room check before compacting looks at the wrong drive, and the "cache is full" message has its number wrong.
- **X20** The bytes of line 584 need a pass over the files, so they appear after the number.
- **X21** Four places of the roadmap don't say what the user can do: how often a scan is offered again (327), why RM30 asks for a scan (389), where a set-aside save lies (657, 689), and damaged rows (683, 692).
- **X22** `MOUNT_POINTS_PLAN` line 43 says that a cloned disk gets a new identity, which is probably wrong. Two scratch volumes settle it.
- **X23** Line 711 refuses nine findings because they ask for a memory cap. Two of the defects behind them are real and need no cap. SEC-014: `read_keep_times` (`crates/platform/src/file.rs`) takes memory for a whole file with `Vec::with_capacity`, which ends the app when there is not enough; it must be an error (`try_reserve_exact`), as line 701 already asks for sizes a file declares. SEC-058, 061 and 121: the image search keeps the whole file of every result in memory while the search is shown (`Fetched::file`, `crates/app/src/yandex/images.rs`), up to 100 MiB each; the files go to disk, and only the grid's pictures stay in memory. Line 711 refuses the caps, not these two.

### The owner's decisions

Decided 2026-12-23. They win over the entries and lists above.

| No. | Findings | Question | Decision |
|---|---|---|---|
| 1 | A1, X5 | May ratings and marks pass to a matching photo without asking? | Everything passes silently only when the move is proven: the same file reference, or the journal shows one copy and one deletion, with no other copy known. Where a scan only finds identical content, ratings and fix marks may pass, but a reject always asks, with one question for a group. Data set aside with a removed folder, and a drive that is given up, always ask |
| 2 | A26, A19, X4 | Do rating changes made in other programs count? | A new rating replaces the user's. If the user's still waits to be written, both changed, and the user is asked. If the file is an older copy put back, the user's stays. An explicit "no rating" (0) clears the user's, a missing rating does not |
| 3 | A24, A38, X10 | A turn waits, and another program changed the picture | It is not made. The user sees the picture as it is now and is asked |
| 4 | A39, A8, A17 | Is a later file with a deleted photo's name that photo? | No, it is a new photo, unless it comes within the 10 seconds of RM43. The deleted photo's data stays in the list of missing photos |
| 5 | B29, C21 | Damaged rows in a migration | Repaired first, from the photo or a backup. The rest is listed and, after asking, set aside in a file, and the migration goes on. The old catalog stays |
| 6 | D9 | How often is the user's catalog converted? | Twice, after stage 2 and after stage 3, each into a new file with the old one kept. A migration that only adds tables is made in place, with a tested step in the app to go back |
| 7 | S2 | May stage 1 reach the user's catalog in parts? | Yes. Each part is reviewed, tried on a test catalog, and backed up first |
| 8 | N3 | When must the static app play videos? | In stage 1. After that it is built and tested automatically whenever Qt, FFmpeg or the video player changes, and at every release |
| 9 | P2 | The reread after a gap in the journal | Only the files changed in the gap are read again, found by the change number that NTFS keeps in each file's record. Where those numbers can't help (the journal was deleted or made again, there was none, the drive was used from Linux), all files are read again in the background. That can be paused or postponed, and the drive shows "not fully checked since" a date until it is done |
| 10 | J13 | When is the MFT read instead of walking the folders? | Where it is quicker, decided from known counts (the folders to scan against the files on the drive), not from a time estimate. Both must give the same result |
| 11 | P20 | Thumbnails of online-only photos fill the cache | They are outside the cache's limit, and the settings show their size. New ones stop only at the 20 GB kept free on the drive, and the user is told |
| 12 | R7 | May a backup use the 20 GB that are kept free? | Yes |
| 13 | O10 (line 204) | Do backups made by hand, or before a migration, restore or removal, count among the 7, 4 and 12? | No. They are listed apart and kept until the user deletes them |
| 14 | C24, R8 | When does the app warn about lost ratings and marks? | As soon as one is gone without a recorded action of the user's; no percentage. No older backup is deleted until the user answers. Any action of the user's that changes many photos can be undone |
| 15 | Q9 | Does "Also delete my ratings and marks" reach the backups? | Offered as a choice of its own. Only that data is taken out of each backup, old catalogs that hold it are offered for deletion, and a backup disk that is away is done when it is back |
| 16 | Q14 | Does a cropped copy keep the photo's position? | Kept by default, with "Remove location" as a choice when saving. Always removed from anything the app sends out |

What they change and need:

- **Rules that change** (decision in brackets): RM28 and RM43 (1), RM19 (2, 3, 4), RM10a (5, 6, 7), RM18 (9), RM38 (10), RM16 (11), RM20 (12, 13, 14), RM21 (15), RM22 (16). The static build moves from "Later" (line 1062) to stage 1 (8).
- **Decision 9 is not tested.** Windows documents that the file table can be filtered by the last change number (`FSCTL_ENUM_USN_DATA` with `LowUsn` and `HighUsn`), and that deleting a journal sets those numbers to zero. It probably needs the elevated helper. A small test on a scratch drive comes first: a gap by overwriting, a deleted journal, a change from Linux. If it fails, or the helper is not allowed, the full reread is used after every gap.
- **Decision 14** needs a record of the user's own clearings and removals since the last backup.

Still open, with their stage: the share of drive and processor for background work, the cold runs on E: (stage 6); Windows notifications, the time to the first pictures (stage 5); the raw read of E: (stage 7); the questions on error reports; the pairing's gaps (c) and (d), which have to be written down first.
