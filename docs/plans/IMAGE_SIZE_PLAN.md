# An unknown picture size is not a number

> Record: content as of commit `26a39a84`, 2026-12-25.

A picture's sides are known only once the import has read the file's head. Until then today's code writes 0, or takes a shape of 1.0, and each layer has its own rule. Here "unknown" becomes a value of its own, from the catalog to the window. This is the size of phase 1 of [VALUE_PROVENANCE_PLAN](VALUE_PROVENANCE_PLAN.md).

## Status

| Part | What | Stage | State |
|---|---|---|---|
| A | The types | 2 | Not begun |
| B | The grid's entry and the catalog's read | 2 | Not begun |
| C | What measures or states a size | 2 | Not begun |
| D | The layout | 4, with the new grid | Not begun |
| E | Bridges, QML, texts, viewer | 4 | Not begun |
| F | Comments, and the wire format of the web client | 4 and 5 | Not begun |

Between stages 2 and 4 one marked place turns an unknown size into today's square.

## Rules

- **No size is a shape.** An unknown one is never a number, not in the layout either. A photo without a size gets a tile as wide as its row is high. That is the layout's own rule, in one named function, so another look later changes only that. Nothing looks different today.
- **Everything that is a file's own size in pixels is a `Size`,** wherever it goes: results of borders, sources of crops, a codec's and a video's information, what is shown, what the texts get. Only buffers, and sizes asked for, stay plain numbers.
- **The catalog doesn't repair.** Two empty columns mean unknown. A 0, or one side without the other, is an error of the read. Stage 2's checks keep such rows out.

## A. The types

In `pg-model`, a new module `dimensions`, beside `size.rs`, which holds the rows' heights:

- **`Size`**: two sides, each at least 1. An optional one takes 8 bytes. It has the shape, the number of pixels, the sides swapped, and `oriented` for an orientation or turns, which replaces the copies of "if it swaps the axes" in the codec, the analysis, the video, the catalog and the entry.
- **`Aspect`**: width by height, finite and above 0, made only from a `Size`.

The name stands beside `pg_render::player::Size` and `SortKey::Size`; the module tells them apart.

## B. The entry and the read

- `Entry` holds an optional `Size` in place of `width` and `height`. `shown_size` and `aspect` are optional too. The 80 bytes that a check pins stay or are stated anew.
- `entry_columns!` no longer turns an empty side into 0 (`crates/catalog/src/browse/read/entry.rs`). The same holds there for the number of frames and the two orientations, which read as 1 today; they come with their own types.
- The other reader of a size is `crop_source` in `lookup.rs`.

## C. What measures or states a size

| Where | What changes |
|---|---|
| `Analysis`, and the catalog's writer | Holds a `Size` |
| `pg-codec`: `Info`, `Dims`, a frame of an animation | `Size`. `MinSize::fit_scale` divides by a side without a check today |
| `pg-video`: the probe and the display width | `Size`; the probe's refusals of 0 become the constructor |
| `pg-container`: a GIF frame's rectangle, `vp8x_with_canvas` | Sides of at least 1 |
| `pg-edit`, `pg-render`, `pg-analysis` | The arguments that are a picture's size. `crop.rs` adds two borders without a check today |
| Similar-image search | The app's own `Hit`, `Picture` and `Measured`. A picture that decodes to no size has none. `pg-yandex` reads no sizes |
| The developer tool's stream of borders | A side of 0 is an error |

A size of 0 from a file is not an error of the app: the reader says that the picture is damaged, as today.

## D. The layout

- It takes an optional `Aspect` for each photo and gives a width in row heights: the shape, held between 1:20 and 20:1 by two named limits, or the tile's width. Rows are packed by the sum of these widths, so no made-up shape exists inside either.
- A photo past the end of the list has no width; it is no longer 1.0.
- A photo whose size becomes known is laid out again, also when it turns out to be square.
- The tests make sizes, the extremes included, in place of plain numbers. Laws: a row never passes the width; a row of photos without a size fills it as a row of squares does; none is ever given a shape.

## E. Bridges, QML, texts, viewer

- **An explicit flag says whether there is a size** (`itemSized`, `viewedSized`, and one for the search results). The numbers beside it are read only when it is true. It works with QML's typed `int`, which takes a missing value as 0.
- The roles are the width in row heights, and the picture's shape only with the flag. The two `?? 1` in `GridRow.qml` go. A cell whose photo hasn't arrived isn't shown. The outline of borders is drawn only with a size.
- The viewer and its zoom, and the texts (`pg_wording::info`), take an optional `Size`.
- A side above Qt's `int` makes the size unknown, with a notification.

## F. Comments and the web client

The comments that say "0 until imported" change with the code. The web client's messages carry an optional size and not two zeros, which goes into stage 5's design.

## Tests

- `Size` refuses 0; swapping twice gives the same; an optional one is 8 bytes; a shape is finite and above 0.
- The read: two empty sides give none; a made-up row with one side, or a 0, is an error.
- The lists and the layout of a list with unknown sizes look as before.
- `pg-model` and `pg-client` still build for the web.
- No `coalesce(a.width`, `?? 1` for a shape, or `w > 0 && h > 0` is left.
