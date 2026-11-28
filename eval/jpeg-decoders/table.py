"""The decoder benches' callgrind totals (gungraun's target dir) as tables: M instructions per decode, and per pixel."""

import os
import re
import sys
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
# The inputs: their names from inputs.txt (the list linux.py and benches/ir.rs read), and their megapixels from the photos
# themselves, in PG_JPEG_INPUTS (linux.py's folder; a header read only).
INPUTS = Path(os.environ.get("PG_JPEG_INPUTS") or Path.home() / "jpeg-inputs")


def megapixels(path: Path) -> float:
    with Image.open(path) as im:
        return im.width * im.height / 1e6


FILES = [(name, megapixels(INPUTS / f"{name}.jpg")) for name in (HERE / "inputs.txt").read_text(encoding="utf-8").split()]
# Bench name -> display name, as the Rust harness prints it (Dec::name in src/lib.rs).
DECS = [
    ("turbo", "libjpeg-turbo"),
    ("turbo_fast", "libjpeg-turbo fast"),
    ("zune", "zune-jpeg"),
    ("jpeg_decoder", "jpeg-decoder"),
    ("ffmpeg", "FFmpeg mjpeg"),
    ("vips", "libvips"),
]
# Only these benches are this table's decoders: other library names in the target folder are left out.
DEC_KEYS = "|".join(re.escape(key) for key, _ in DECS)

root = Path(sys.argv[1])
ir = {}
threads = {}
for out in root.rglob("callgrind.*.out"):
    # One file per thread (.t1.p1, .t2.p1, ...) for decoders that start threads: summed.
    m = re.match(rf"callgrind\.(full|analyze)_({DEC_KEYS})\.file_(\d+)(\.t\d+\.p\d+)?\.out$", out.name)
    if not m:
        continue
    key = (m.group(1), m.group(2), int(m.group(3)))
    threads[key] = threads.get(key, 0) + 1
    for line in out.open():
        if line.startswith(("summary:", "totals:")):
            ir[key] = ir.get(key, 0) + int(line.split()[1])
            break

for mode in ("full", "analyze"):
    print(f"\n{mode}: M instructions per decode (instructions per pixel of the full image)")
    print(f"{'':20}" + "".join(f"{label:>22}" for _, label in DECS))
    for i, (name, mp) in enumerate(FILES):
        row = f"{name:20}"
        for key, _ in DECS:
            v = ir.get((mode, key, i))
            row += f"{'—':>22}" if v is None else f"{v / 1e6:>13.1f} ({v / (mp * 1e6):>5.1f})"
        print(row)
    multi = sorted({k[1] for k, n in threads.items() if n > 1 and k[0] == mode})
    if multi:
        # gungraun collects only while the benchmark function is on a thread's stack, so the work of the threads
        # these decoders start (libvips's worker, jpeg-decoder's) is mostly missing: `linux.py marginal` counts it.
        print(f"  (undercounted, they decode in their own threads: {', '.join(multi)}; see `linux.py marginal`)")
