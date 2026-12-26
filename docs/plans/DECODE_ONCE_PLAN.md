# One read and one decode for each photo

> Record: content as of commit `26a39a84`, 2026-12-25.

What the shared read of the [roadmap](../ROADMAP.md) (stage 6, item 3) has to settle, and what is measured for it. The design is written here before it is built, and the owner confirms it.

## Status

Not designed. The import reads only a photo's head. Thumbnails, placeholders, hashes and borders are four passes, and each reads and decodes the file again. It waits for the hash storage (RM14) and its tests.

## What is decided

| Rule | Where |
|---|---|
| One decode at full size, on the processor, gives hashes, borders and placeholder | RM31, RM32 |
| What is taken from each file, in groups with an outcome and a version each | RM33 |
| Which photos owe what: one list, in the order of the drive's table, urgent ones first | RM33 |
| Decoding is in helper processes with one file each | RM26 |
| A failed read or decode is tried again by RM12's table | RM12 |
| The rate is shown, and the run can be paused and continued | RM31, RM50 |
| No budget of bytes | RM45 |

- **A stored value has one definition.** It comes from one function and one decode, whatever settings are on, which height the grid has, and which pass came first.
- **Thumbnails** are made for display and are never the source of a stored value.
- **Borders** are looked for on the stored pixels, before the picture is turned upright. The other results use the upright one, but for the pixel hash (RM32).
- **Videos** have no hash of pixels or image hash and no borders. Their bytes are hashed in pieces, and one frame gives the preview and the placeholder.

## What the design settles

1. **The order of work.** The photos on screen come first, then thumbnails, but thumbnails end when their cache is full, so the list of open work leads and a thumbnail is one of its results.
2. **Hard disks: the head first, then the whole file?** The import reads 16 to 64 KB of each file and the shared read reads all of it later, so the disk goes to each file twice. Whether that is slower in total than reading small files whole at once was never measured. If it is, two ways were thought of: small files are read whole on a hard disk, or both steps go through the same batch of files. It is measured on made-up files, never on E: without asking.
3. **What a batch writes.** One transaction for the results of at most 100 files or 250 ms, within the writer's bounds (RM6), and the thumbnails after it. A stop in between loses thumbnails only, which are then made again.
4. **A result that fails alone.** A crash in the search for borders costs the borders only. A thumbnail cache that is full or broken doesn't end the read.
5. **What the picture's memory is.** A picture takes 3 bytes a pixel, 512 MB at most by the decoder's limit, for each helper that decodes one. How many large ones are decoded at once follows from the helpers' number, without a budget.
6. **What changes in `PLAN`:** the decisions on thumbnails (2026-10-30) and borders (2026-11-01), which made each a pass of its own.
7. **That a photo was decoded once,** and by which version, is stored and stays when the file changes (RM46).

## Measured

One thread, a release build, 200 files of a wallpaper collection on an SSD: 122 JPEGs of 9.2 megapixels and 78 PNGs of 6.8 on average (2026-11-13).

| Step | JPEG | PNG |
|---|---|---|
| Decode at full size | 135 ms | 62 to 65 ms |
| Decode scaled down | 121 ms | The same |
| All hashes and the placeholder, from the full picture | 41 ms | |
| — the pixel hash (XXH3) | 3 ms | |
| — the image hashes | 16 ms | |
| — the placeholder | 22 ms | |
| The same from a scaled picture | 4 ms | |

The resizes cost most of the 41 ms, so they are made faster first (RM32).

## Tests

- With every setting on, a photo that has nothing yet is opened once and decoded once, by a counter in the decoder of the test.
- The stored values are the same with any setting on or off, and equal to those of today's passes on the full decode, borders and turned photos included.
- A stop before, during and after the read, between decode and store, and within a batch.
- A picture above the decoder's limit is never decoded, and is listed as too large.
- A panic in the search for borders keeps the other results.
- A picture gives the same thumbnail bytes, whichever way made it, at the same height.
