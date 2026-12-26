# Poor pictures: enlarged, badly resized, over-compressed

> Record: content as of commit `26a39a84`, 2026-12-25.

Each photo gets measurements that say what is wrong with it and how sure that is, so that the user can filter for "enlarged" or "heavily compressed". Not a single score, which would hide the reason. Nothing is measured yet, and every number here is a guess until phase 1.

It is under Later in the [roadmap](../ROADMAP.md). It is a run of its own that reads every photo again (RM33), at full size. Phases 0 and 1 can start now.

**In it:** small pictures that were enlarged, bad resizing, too much sharpening, strong JPEG compression, blur, cut-off light and dark. **Not in it:** pictures enlarged by a model, which look genuine, and taste.

## Phases

| Phase | What | Needs |
|---|---|---|
| 0 | About 200 pictures, labelled by the owner: good ones from several cameras, among them fog, night and soft ones; enlarged; badly resized; compressed; blurred. They stay outside the repository | The owner |
| 1 | A prototype in Python under `tools/`: how well each measure parts the labels, and what it costs for each photo. A measure that doesn't part them is dropped. **If 1 and 2 don't part enlarged from genuine pictures, it ends here** | Phase 0 |
| 2 | In Rust, in `crates/analysis`, with its own mark in the list of open work. The results equal the prototype's, or the difference is explained | Phase 1 |
| 3 | A filter "Quality", with the reasons in the photo's details | Phase 2 |
| 4 | Comparing the copies in a group of duplicates: a larger one with no more detail than the smaller was enlarged | Groups of duplicates |

## Measures

On the brightness, at full stored size.

1. **Where detail ends.** The share of the possible frequencies above which only noise is left, taken apart for even and for rich areas.
2. **Its real size.** That share times the long side: "6000 pixels, really about 1500".
3. **Traces of resizing,** which repeat at a distance that gives the factor (Popescu and Farid, 2005). Weak after a new compression.
4. **Width of edges.** Enlarging widens them by about the factor.
5. **Halos** beside strong edges.
6. **False patterns** from reducing without a filter.
7. **JPEG quality** from the tables in the file (`pg_codec::encode::jpeg_quality` reads it), or "tables of its own".
8. **Blur.** `crates/analysis/src/borders.rs` has a measure for detail, but not the same one.
9. **Cut-off light and dark:** the share of pixels at 0 and 255.

- The numbers are stored, and the verdict is worked out when read, with its limits in one place. So a changed limit needs no new read.
- What can't be measured, as in a tiny picture, is "not measured" and never 0.
- The originals are measured, never thumbnails.

## Tests

Made-up pictures: a known one enlarged, one reduced without a filter, one with a known JPEG quality, a sharpened one. On the labelled set, how many of each kind are found and how many are found wrongly, since the kinds are of very different size. Then 30 photos with a mark and 30 without, looked at by hand.

## Risks

- Fog, night, blur on purpose and a camera's own smoothing look like enlarged pictures. So the labelled set has them, and the reason is always shown.
- Noise can hide where detail ends.

## The owner decides

- Are there pictures known to be enlarged, to begin with?
- Is "strongly compressed" a mark, or only a reason beside others?
- Is phase 4 wanted?
