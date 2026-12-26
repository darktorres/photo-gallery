# Thumbnails on the graphics card

> Record: content as of commit `26a39a84`, 2026-12-25.

Whether thumbnails can be made in batches on an NVIDIA card: decode, resize, encode. It is under Later in the [roadmap](../ROADMAP.md). Hashes, borders and placeholders stay on the processor and at full size (RM31, RM32), and the viewer decodes on the processor, so this is for thumbnails only.

Since the shared read decodes each photo on the processor anyway (RM33), the card can only save the resize and the encoding of that read, or serve thumbnails at another height afterwards. That gain is worked out first.

## Status

| Part | State |
|---|---|
| Decode | nvJPEG chosen, measured outside the app |
| Resize | Not begun |
| Encode | Own batched encoder, built and tested as a program of its own (`eval/jpeg-encoder`) |
| In the app | Not begun |

## Decode

| | Batches | What was found |
|---|---|---|
| **nvJPEG** (`nvjpegDecodeBatched`) | Yes, on the card from 50 pictures on | **First choice.** At 64 pictures a batch 0.02 to 0.08 ms of processor and 1.1 to 2.9 ms in all for a small picture. Progressive files, and those with restart markers, go back to the processor: 32 ms against 0.5 for photos of a phone. 24 megapixels don't fit in batches above 50 into 6 GB |
| **jpeggpu** (GPL-3.0) | No, but could be added in an estimated 2 to 4 weeks | In reserve, since the whole decode would be the app's own. No progressive files, at most 16 MiB for each scan |
| GPUJPEG | No | Needs restart markers in every file, and its colours are the weakest |
| parajpeg's CUDA part | No | 5 to 8 ms for a small file, slower than the processor |

nvJPEG's colours are near the processor's only with `NVJPEG_FLAGS_UPSAMPLING_WITH_INTERPOLATION` (61 against 29 dB). Its library may be shipped by NVIDIA's terms; the exact clause is read before that. More is in [JPEG_DECODERS](../reference/JPEG_DECODERS.md).

## Resize

The app's own kernel (MKS2021), as code for the card. It need not give the same bits, but one photo must not get two different thumbnails, by the card and by the processor, for the same key. That is decided first.

## Encode

The encoder makes baseline JPEGs, 4:2:0 or 4:4:4, from pictures in the card's memory, about 2,160 a second at batches of 64 (RTX 2060). Its design and results are in `eval/jpeg-encoder/README.md`.

- Its Huffman stage gives the same bytes as libjpeg-turbo for the same coefficients, in 42 of 42 tests. A picture gives the same bytes alone and in any batch.
- Files are 0.97 to 1.03 times as large as libjpeg-turbo's. PSNR is within 0.5 dB, and at quality 90 up to 0.9 dB better. That last rule was changed after the first run, so a run on 300 other pictures, with its limits written first, confirms it when it goes into the app.
- **Missing:** Huffman tables made for each picture, which saves room; a test with more than 2³² bits; its place in the app.

## Open

- nvJPEG's batches with the result left on the card: not measured.
- What it does beside the display, video decoding and later the models, on one card of 6 GB.
