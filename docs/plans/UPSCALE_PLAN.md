# Upscaling with a model

> Record: content as of commit `26a39a84`, 2026-12-25.

The user picks one picture, or a merged one, and chooses "Upscale". A model makes a larger PNG beside it, and the two are a stack. The source is never changed. The model invents detail, so the true file stays one click away, and the dialog says that the result is generated. Designed, nothing measured.

It comes after [MERGE_PLAN](MERGE_PLAN.md), under Later in the [roadmap](../ROADMAP.md), and needs a runtime for models.

## Licence

| | Licence | Use |
|---|---|---|
| Upscayl and its engine (`upscayl-ncnn`) | AGPL-3.0 | No code, no program and no design of it |
| Real-ESRGAN, the model's code | BSD-3-Clause | Used |
| Real-ESRGAN's weights | Not read yet | The line on the page of the release is read before anything is built |

## Design

- **The runtime** is ONNX Runtime by the `ort` crate: DirectML on Windows, CUDA with an NVIDIA card, else the processor, which is slow, and the dialog says so. The runtime is chosen once for all of the app's models ([OPEN_ITEMS](OPEN_ITEMS.md), [MODELS](../eval/MODELS.md)). The weights are turned into ONNX once, in `eval/`, and compared with the original.
- **Tiles.** The picture goes through the model in overlapping tiles, so memory depends on the tile. The PNG is written row by row.
- **The file:** `<name>_x2.png`, with a number if that is taken. Details are copied, the orientation is set to upright, and the tags that hold the picture's size are set right. That last point is tried first.
- **A merged picture** is put together first and upscaled then. Each piece by itself would get an edge that the model treats as the picture's border.
- **The stack** is RM56's, but that this version is no edit that can be made anew from its numbers. Whether RM56's one edited version for each photo takes in the upscaled one is decided first.

## Sizes

The result must be decodable by the app, so it stays under 512 MiB, about 179 megapixels.

| Source | 2× | 4× |
|---|---|---|
| Up to 11 megapixels | Yes | Yes |
| 24 megapixels | Yes, 96 megapixels | No |
| Above 45 megapixels, such as two merged pieces of 24 | No | No |

## Order

1. **A trial outside the app,** in `eval/`: five photos of the owner's and a merged picture, with DirectML, CUDA and the processor. Time, memory, size of the file, the tile size at which no seams show, and the look beside Upscayl's own result, which the owner makes. If quality or speed is not enough, it ends here.
2. The runtime is chosen.
3. A crate that cuts into tiles, joins them and checks sizes, with a stand-in for the model that only enlarges, so the result is known exactly.
4. The job, the stack, the dialog and the messages.

## The owner decides

Each with its proposal: 2× first and 4× only where it fits; the larger file shows; a rating holds as RM56 says; only a model for photos, none for drawings.

## Not known

Whether weights for 2× exist in the same release; speed, memory and seams; whether both ways of the graphics card work with the version of `ort` that is taken.
