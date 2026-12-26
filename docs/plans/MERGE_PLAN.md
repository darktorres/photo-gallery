# Merge: one picture from its pieces

> Record: content as of commit `26a39a84`, 2026-12-25.

The user picks two or more files that are pieces of one picture and chooses "Merge into one image". The app finds how they lie, shows it, and after a yes writes one PNG beside the first piece. The pieces are never changed. The merged picture and its pieces are a stack. Designed, not built.

It comes under Later in the [roadmap](../ROADMAP.md) and needs stacks (RM56, stage 4), several photos picked at once, and a PNG encoder.

## 2. What it does

- Pieces lie edge to edge, without overlap, gap or scaling, in a row, a column or a grid. The last row or column may be short.
- Any format the app reads. Of an animation, the first frame.
- The result is a PNG with 8 bits and without loss.
- Not: overlapping pieces, panoramas, matching of exposure, turned pieces, an order given by hand.

## 4. Finding the layout

1. Each piece is decoded upright, at full size.
2. **The score of an edge.** For A left of B with equal heights: `mean|A.last − B.first| / (mean|A.last − A.second_last| + mean|B.first − B.second| + ε)`. For A above B the same with rows and equal widths. An even area scores 0, so a score is never accepted by itself.
3. **Links.** The best neighbour counts only if it is 1.3 times better than the second best, seen from both pieces.
4. **Places.** From the first piece along the links. A contradiction, or a piece that isn't reached, refuses the layout.
5. **Rectangle.** It is full, or lacks pieces only in the last row or only in the last column.
6. **Neighbours.** Every two pieces side by side in the result have an accepted link. Without this rule one wrong link among right ones can form a rectangle.
7. The pieces are copied to their places and the PNG is written row by row.

A refusal names its step. The preview shows the pieces numbered, since the checks can't prove a layout right.

**The rules are measured** with `tools/merge_measure.py`, which is the model for the code:

| Pieces | Right | Wrong | Refused |
|---|---|---|---|
| 40 photos in 360 grids | 248 | 0 | 112 |
| 40 screenshots in 360 grids | 31 | 0 | 329 |
| The photos with 1.6 in place of 1.3, and without rule 6 | 302 | 3 | 55 |
| Black areas, text, line drawings | 0 | 0 | All 27 |

So it refuses most screenshots and a quarter to a third of photos. That is meant.

## 5. When it doesn't work

| Case | What happens |
|---|---|
| Fewer than two pieces | The action is off |
| A piece can't be decoded | Refused, with its name |
| The result would be above the decoder's limit (512 MiB) | Refused before memory is asked for. Four pieces of 24 megapixels take 288 MB |
| The name is taken | The next free number. Nothing is replaced (RM22) |
| A piece has changed since the scan | Refused (RM8) |
| Stop | What was begun is deleted |

## 6. The window

- The action is on for two or more picked photos, with a menu entry and a key that is free.
- The dialog shows the layout with numbers, the name and folder, and the reason for a refusal. "Merge" is off until there is a layout.
- Three messages: merged, refused with the step, failed with the reason.

## 7. The file

- It is made by the library's background work, with progress, pause and stop. A crate of its own finds the layout, without files or catalog.
- `<name of the first>_merged.png`, beside the first piece. The app adds it to the library at once, as it does with an edited version (RM56).
- Its details are copied from the first piece, and its orientation is then set to upright. Copied as it is, the orientation would turn the merged picture.

## 8. The stack

The rules are RM56's. A merge differs in these points, which are decided before it is built:

- the merged picture shows, and all its pieces are hidden. RM56 hides one original in the same folder; pieces can lie in several;
- a rating is for the merged picture. Whether it holds for the pieces too, as RM56 has it for an edited version, is open;
- deleting the merged picture shows the pieces again; a piece that is missing leaves the merged one as it is;
- upscaling a merged picture ([UPSCALE_PLAN](UPSCALE_PLAN.md)): no stack holds another, so the larger file joins this one and shows;
- whether the search for duplicates pairs a merged picture with a piece. Files of one stack never count (RM56).

## 10. Tests

- Made-up pictures cut into a row, a column, a 3×2 grid and one with a short last row, shuffled: PNG pieces give the picture back exactly, JPEG pieces (quality 90 and 75) the same layout. Even areas are refused, a missing piece gives "no rectangle", and the case of the wrong link is made too.
- The PNG encoder gives back what went in, at 1×1 and odd sizes too.
- The job writes one file, changes no piece, and leaves nothing after a stop.
- The code's totals on the same files equal the tool's.

Not measured: its speed, and the memory of the real build.

## 13. The owner decides

Each with the proposal that holds if nothing else is said: details are copied; transparency is laid on white; the file goes beside the first piece.
