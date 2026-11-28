"""A second opinion for the PNG decoder comparison: Pillow's own PNG reader (its `zip` decoder over zlib-ng, not libpng),
on the same files as `png-decoders time`.

    python pillow_bench.py --dir DIR [--secs S] FILE...
    png-decoders compare-dumps DIR

DIR holds the app's output from `png-decoders dump DIR FILE...` (NAME.raw, and NAME.txt with its `status=ok` line). Each
file is read into memory first, so the timing is the decode alone, as the Rust harness times it: `Image.open` on the
bytes, `load()`, then a conversion only where the mode needs one to match the app's layout: a palette becomes RGBA if it
has transparency and RGB otherwise; grey with a colour key becomes LA and RGB with a key becomes RGBA; any other mode
without alpha becomes RGB, and one with alpha becomes RGBA. The output is dumped beside the app's as NAME.pillow.raw and
NAME.pillow.txt (the same `status=` format), and the comparison with the app's output is `compare-dumps`, not this script.

16-bit files are not timed or dumped as an image: Pillow reads a 16-bit RGB(A) PNG at 8 bits, so its output isn't the
app's, and its dump says so with `status=unsupported`.
"""

import argparse
import contextlib
import io
import pathlib
import statistics
import time
from importlib import metadata

import numpy as np
from PIL import Image, features


def versions() -> str:
    found = []
    for dist in ("numpy", "pillow"):
        with contextlib.suppress(metadata.PackageNotFoundError):
            found.append(f"{dist} {metadata.version(dist)}")
    return ", ".join(found)


# The 116 MP file is the library's largest; Pillow's decompression-bomb guard is for untrusted input, and this is ours.
Image.MAX_IMAGE_PIXELS = None


def decode(data: bytes) -> Image.Image:
    im = Image.open(io.BytesIO(data))
    im.load()
    if im.mode == "P":
        im = im.convert("RGBA" if "transparency" in im.info else "RGB")
    elif im.mode == "L" and "transparency" in im.info:  # a grey colour key: gray+alpha, as the app gives
        im = im.convert("LA")
    elif im.mode == "RGB" and "transparency" in im.info:  # an RGB colour key: RGBA
        im = im.convert("RGBA")
    elif im.mode not in ("L", "RGB", "RGBA"):
        im = im.convert("RGBA" if "A" in im.getbands() else "RGB")
    return im


def pixels(data: bytes) -> np.ndarray:
    """The decoded image as (height, width, channels), so a grayscale image is one channel, as the app's is."""
    arr = np.asarray(decode(data))
    return arr[..., None] if arr.ndim == 2 else arr


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--dir", type=pathlib.Path, required=True, help="the dump folder (the app's NAME.txt and NAME.raw)")
    ap.add_argument("--secs", type=float, default=1.0)
    ap.add_argument("files", nargs="+", type=pathlib.Path)
    args = ap.parse_args()

    print(f"Packages: {versions()}")
    print(f"Pillow's PNG reader on zlib {features.version('zlib')} (its wheel, not libpng)")
    print("Median ms per decode, one thread, full size. The output is dumped to DIR for `png-decoders compare-dumps DIR`.")
    width = max(len(p.stem) for p in args.files)
    for path in args.files:
        name = path.stem
        data = path.read_bytes()
        app = dict(field.split("=", 1) for field in (args.dir / f"{name}.txt").read_text().split() if "=" in field)
        raw_out = args.dir / f"{name}.pillow.raw"
        txt_out = args.dir / f"{name}.pillow.txt"
        if int(app["bytes_per_sample"]) != 1:
            why = "Pillow reads a 16-bit PNG at 8 bits, so its output is not the app's"
            txt_out.write_text(f"status=unsupported why={why}\n")
            print(f"{name:{width}}  {'n/a':>9}     16-bit: {why}")
            continue

        out = pixels(data)
        for _ in range(2):
            decode(data)
        samples = []
        start = time.perf_counter()
        while len(samples) < 5 or time.perf_counter() - start < args.secs:
            t = time.perf_counter()
            decode(data)
            samples.append((time.perf_counter() - t) * 1e3)
        ms = statistics.median(samples)

        height, w, channels = out.shape
        raw_out.write_bytes(out.tobytes())
        txt_out.write_text(f"status=ok width={w} height={height} channels={channels} bytes_per_sample=1\n")
        print(f"{name:{width}}  {ms:9.2f} ms  {w}x{height} {channels} ch")


if __name__ == "__main__":
    main()
