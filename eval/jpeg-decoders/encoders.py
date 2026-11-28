"""JPEG encoders against each other: bytes at equal SSIMULACRA2, and encode speed.

On Linux, with linux_build.py's tools in PG_JPEG_EVAL/bin; in the container, each step is
`just linux-eval eval/jpeg-decoders/encoders.py STEP`, with PG_JPEG_ENC_DIR (.env) the host folder it works in:
    python3 eval/jpeg-decoders/encoders.py prepare      # the inputs decoded once (libjpeg-turbo) to PPM
    python3 eval/jpeg-decoders/encoders.py encode       # CPU encoders, every quality, in parallel
    (Windows: gpu_encoders.py writes its nvJPEG and GPUJPEG outputs into the same out/ directory, PG_JPEG_ENC_DIR)
    python3 eval/jpeg-decoders/encoders.py speed        # one encode at a time, Q75: ms per megapixel
    python3 eval/jpeg-decoders/encoders.py score        # SSIMULACRA2 of every output, then the tables

Every output is decoded by the same libjpeg-turbo (djpeg) and scored against the PPM it was encoded from, so
decoder differences don't enter. The reference setting is ImageReduce's: libjpeg-turbo-compatible baseline, Q75,
4:4:4, optimized Huffman tables (it runs mozjpeg in JCP_FASTEST mode, which is plain libjpeg-turbo). For each
encoder, the bytes it needs to reach the reference's score are interpolated on its quality sweep (log bytes, linear
in score) and reported as a ratio to the reference's bytes.
"""

import csv
import io
import math
import os
import statistics
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # eval/: atomic, quality, stdio
import env
from timing import median_s, seconds_of

from atomic import atomic_path, atomic_text
from linux import ENCODES as W
from linux import EVAL, INPUTS, NAMES
from quality import bytes_at_score
from stdio import use_utf8_output

BIN = EVAL / "bin"
QUALITIES = [50, 60, 70, 75, 80, 85, 90, 95]
GUETZLI_Q = [84, 88, 92, 95]  # guetzli refuses quality below 84
GUETZLI_MAX_MP = 3.5  # minutes per megapixel and ~300 MB per megapixel: Pinterest-sized inputs only
REFERENCE = "turbo"
REF_Q = 75


def run(cmd, **kw):
    return subprocess.run([str(c) for c in cmd], check=True, capture_output=True, **kw)


def png_of(ppm):  # guetzli reads PNG only
    """The PNG of a PPM, written through a temp name of its own and renamed (atomic_path), so a concurrent caller never
    sees a half-written file: the four guetzli jobs of one file may all miss the PNG at once."""
    png = ppm.with_suffix(".png")
    if not png.exists():
        from PIL import Image  # the eval image's venv

        with atomic_path(png) as tmp:
            Image.open(ppm).save(tmp, format="PNG", compress_level=1)
    return png


# name -> (command for quality q, qualities); {i} input PPM, {o} output JPEG. All 4:4:4, as ImageReduce encodes.
ENCODERS = {
    "turbo": (lambda q: [BIN / "cjpeg-turbo", "-quality", q, "-sample", "1x1", "-optimize", "-outfile", "{o}", "{i}"], QUALITIES),
    "turbo-prog": (
        lambda q: [BIN / "cjpeg-turbo", "-quality", q, "-sample", "1x1", "-progressive", "-outfile", "{o}", "{i}"],
        QUALITIES,
    ),
    "mozjpeg": (lambda q: [BIN / "cjpeg-mozjpeg", "-quality", q, "-sample", "1x1", "-outfile", "{o}", "{i}"], QUALITIES),
    "mozjpeg-base": (
        lambda q: [BIN / "cjpeg-mozjpeg", "-quality", q, "-sample", "1x1", "-baseline", "-outfile", "{o}", "{i}"],
        QUALITIES,
    ),
    "jpegli": (lambda q: [BIN / "cjpegli", "{i}", "{o}", "-q", q, "--chroma_subsampling=444"], QUALITIES),
    "jpegli-base": (lambda q: [BIN / "cjpegli", "{i}", "{o}", "-q", q, "--chroma_subsampling=444", "-p", "0"], QUALITIES),
    "guetzli": (lambda q: [BIN / "guetzli", "--quality", q, "{png}", "{o}"], GUETZLI_Q),
}


def ppm_size(ppm):
    with Path(ppm).open("rb") as f:
        parts = f.read(64).split()
    return int(parts[1]), int(parts[2])


def jobs():
    for name in NAMES:
        ppm = W / "src" / f"{name}.ppm"
        w, h = ppm_size(ppm)
        for enc, (cmd, qs) in ENCODERS.items():
            if enc == "guetzli" and w * h / 1e6 > GUETZLI_MAX_MP:
                continue
            for q in qs:
                yield name, ppm, enc, q, cmd(q)


def expand(cmd, ppm, out):
    sub = {"{i}": ppm, "{o}": out, "{png}": png_of(ppm) if "{png}" in cmd else None}
    return [sub.get(c, c) if isinstance(c, str) else c for c in cmd]


def prepare():
    (W / "src").mkdir(parents=True, exist_ok=True)
    (W / "out").mkdir(exist_ok=True)
    for name in NAMES:
        ppm = W / "src" / f"{name}.ppm"
        if not ppm.exists():
            run([BIN / "djpeg-turbo", "-ppm", "-outfile", ppm, INPUTS / f"{name}.jpg"])
        w, h = ppm_size(ppm)
        if w * h / 1e6 <= GUETZLI_MAX_MP:  # the inputs guetzli gets; made here, serially, not by the parallel encode jobs
            png_of(ppm)
        print(name, w, h)


def encode():
    def one(job):
        name, ppm, enc, q, cmd = job
        out = W / "out" / f"{name}.{enc}.q{q}.jpg"
        if not out.exists():
            with atomic_path(out) as tmp:  # the encoder writes the temp name; it replaces out only when the encode succeeds
                run(expand(cmd, ppm, tmp))
        return out

    todo = sorted(jobs(), key=lambda j: j[2] == "guetzli", reverse=True)  # guetzli first: the longest
    with ThreadPoolExecutor(os.cpu_count()) as ex:
        for out in ex.map(one, todo):
            print(out.name, out.stat().st_size, flush=True)


def speed():
    print("Q75 (guetzli: its lowest, Q84), one encode at a time, median of 3 runs (PPM in, JPEG out): ms per megapixel")
    rows = []
    for name in NAMES:
        ppm = W / "src" / f"{name}.ppm"
        mp = math.prod(ppm_size(ppm)) / 1e6
        line = [name]
        for enc, (cmd, qs) in ENCODERS.items():
            q = REF_Q if REF_Q in qs else qs[0]
            if enc == "guetzli" and mp > GUETZLI_MAX_MP:
                line.append("—")
                continue
            out = W / "speed.jpg"
            reps = 1 if enc == "guetzli" else 3

            def timed(cmd=cmd, q=q, ppm=ppm, out=out):
                return seconds_of(lambda: run(expand(cmd(q), ppm, out)))

            secs = median_s(reps, timed)
            line.append(f"{secs * 1e3 / mp:.1f}")
        rows.append(line)
        print(*line, sep="\t", flush=True)
    lines = ["\t".join(["image", *ENCODERS])] + ["\t".join(r) for r in rows]
    atomic_text(W / "speed.tsv", "\n".join(lines) + "\n")


def score_one(out):
    name = out.name.split(".")[0]
    dec = out.with_suffix(".dec.ppm")
    run([BIN / "djpeg-turbo", "-ppm", "-outfile", dec, out])
    r = run([BIN / "ssimulacra2", W / "src" / f"{name}.ppm", dec], text=True)
    dec.unlink()
    return float(r.stdout.split()[-1])


CACHE_FIELDS = ["file", "bytes", "mtime_ns", "ssimulacra2"]


def score():
    """The SSIMULACRA2 of every output, from the cache where the output is still the file it was scored from: the same
    name, size and modification time. An output re-encoded under the same name is scored again."""
    cache = W / "scores.csv"
    known = {}  # output name -> (bytes, mtime_ns, score)
    if cache.exists():
        with cache.open(newline="", encoding="utf-8") as f:
            rows = csv.DictReader(f)
            if rows.fieldnames == CACHE_FIELDS:  # an older layout is scored again
                known = {r["file"]: (int(r["bytes"]), int(r["mtime_ns"]), float(r["ssimulacra2"])) for r in rows}
    outs = sorted(p for p in (W / "out").glob("*.jpg"))
    stats = {p: p.stat() for p in outs}

    def fresh(p):
        entry = known.get(p.name)
        return entry is not None and entry[:2] == (stats[p].st_size, stats[p].st_mtime_ns)

    todo = [p for p in outs if not fresh(p)]
    with ThreadPoolExecutor(os.cpu_count()) as ex:
        for p, s in zip(todo, ex.map(score_one, todo), strict=True):
            known[p.name] = (stats[p].st_size, stats[p].st_mtime_ns, s)
    buf = io.StringIO(newline="")
    wr = csv.writer(buf)
    wr.writerow(CACHE_FIELDS)
    for k in sorted(known):
        size, mtime, s = known[k]
        wr.writerow([k, size, mtime, f"{s:.3f}"])
    atomic_text(cache, buf.getvalue())
    # name -> enc -> [(q, bytes, score)]
    data = {}
    for p in outs:
        name, enc, q = p.name.split(".")[:3]
        data.setdefault(name, {}).setdefault(enc, []).append((int(q[1:]), stats[p].st_size, known[p.name][2]))
    encs = sorted({e for d in data.values() for e in d}, key=lambda e: (e != REFERENCE, e))
    print(
        f"Bytes to reach the score of {REFERENCE} Q{REF_Q} (4:4:4, optimized Huffman), as a ratio of its bytes; "
        "'<' = even the lowest quality tried scores higher, '>' = the highest scores lower"
    )
    print("image".ljust(22), "ref score".rjust(9), "ref bpp".rjust(8), *[e.rjust(13) for e in encs[1:]])
    ratios = {e: [] for e in encs}
    for name in NAMES:
        ref = next((r for r in data.get(name, {}).get(REFERENCE, []) if r[0] == REF_Q), None)
        if ref is None:  # a partial encode can leave the reference without its Q75 output
            print(name.ljust(22), f"skipped: no {REFERENCE} Q{REF_Q} output")
            continue
        w, h = ppm_size(W / "src" / f"{name}.ppm")
        cells = []
        for e in encs[1:]:
            points = [(s, b) for _, b, s in data[name].get(e, [])]  # (score, bytes): the sweep quality.py interpolates
            try:
                by, flag = bytes_at_score(points, ref[2])
            except ValueError as err:  # a sweep whose bytes fall as its score rises is not interpolated
                cells.append("sweep?")
                print(f"  {name}, {e}: {err}", file=sys.stderr)
                continue
            if by is None:
                cells.append("—")
                continue
            if flag:  # a bound: the sweep does not reach the reference score, so it stays out of the median
                cells.append(flag + f"{by / ref[1]:.3f}")
                continue
            ratios[e].append(by / ref[1])
            cells.append(f"{by / ref[1]:.3f}")
        print(name.ljust(22), f"{ref[2]:9.2f}", f"{ref[1] * 8 / (w * h):8.3f}", *[c.rjust(13) for c in cells])
    print("median".ljust(40), *[(f"{statistics.median(ratios[e]):.3f}" if ratios[e] else "—").rjust(13) for e in encs[1:]])
    print("\nEvery point: image encoder quality bytes bpp ssimulacra2")
    for name in NAMES:
        if name not in data:
            continue
        w, h = ppm_size(W / "src" / f"{name}.ppm")
        for e in encs:
            for q, by, s in sorted(data[name].get(e, [])):
                print(name, e, q, by, f"{by * 8 / (w * h):.3f}", f"{s:.2f}", sep="\t")


if __name__ == "__main__":
    use_utf8_output()
    print(env.line())
    {"prepare": prepare, "encode": encode, "speed": speed, "score": score}[sys.argv[1]]()
