"""Encode time for ImageReduce's switch: ImageReduce's libvips jpegsave (Q75, 4:4:4,
optimize_coding) against cjpegli baseline 4:4:4 (Q80), on the same pixels, as imagereduce_switch.py's run CSVs select
them. Encode only: the pixels are in memory (vips) or a PPM on disk (cjpegli) before the timer starts. cjpegli runs as
a process per file, so its wall time includes process start; the 8x8 baseline is subtracted for the "net" figure.

    python eval/jpeg-decoders/imagereduce_timing.py WORK --n 500

WORK holds library.csv and camera.csv from imagereduce_switch.py's run; timing.csv is written there. Settings as in
imagereduce_switch.py (PG_IMAGEREDUCE_VIPS_BIN, PG_JPEGLI_BUILD). VIPS_CONCURRENCY is 1; cjpegli's threads can't be set from
its command line, so its wall time may use more cores.
"""

import argparse
import csv
import io
import os
import random
import statistics
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # eval/: atomic, checkpoint, stdio
os.environ["VIPS_CONCURRENCY"] = "1"  # set before pyvips loads
import imagereduce_switch as s  # sets PATH for libvips and jpegli; the harness folder is on sys.path
from timing import median_s, seconds_of

from atomic import atomic_text
from checkpoint import Checkpoint, run_identity
from stdio import use_utf8_output

REPS = 3
JP_Q = 80
FIELDS = ["set", "path", "w", "h", "mpx", "vips_ms", "jp_ms", "jp_ms_net", "error"]


def load_px(path: Path):
    """The pixels ImageReduce would encode (imagereduce_switch.encoder_pixels, the same pixels its run encodes),
    materialized so the timer sees only the encode. Returns the reason instead when the file is skipped."""
    px = s.encoder_pixels(path.read_bytes())
    return px if isinstance(px, str) else px.copy_memory()


def cjpegli(src: Path, out: Path) -> None:
    subprocess.run(
        [str(s.CJPEGLI), str(src), str(out), "-q", str(JP_Q), "-p", "0", "--chroma_subsampling=444"],
        check=True,
        capture_output=True,
    )


def encoded_rows(path: Path) -> list[dict]:
    return [r for r in csv.DictReader(path.open(encoding="utf-8")) if not r.get("error") and not r.get("skip")]


def time_one(set_name: str, path: Path, work: Path, startup: float) -> dict:
    """One file's row: its pixels' size, and the median time of each encode, net of the cjpegli process baseline
    `startup`. A skipped file gives its reason instead."""
    px = load_px(path)
    if isinstance(px, str):
        return {"set": set_name, "path": str(path), "skip": px}
    t_vips = median_s(REPS, lambda: seconds_of(lambda: px.jpegsave_buffer(Q=75, subsample_mode="off", optimize_coding=True)))
    ppm = work / "time_in.ppm"
    s.write_ppm(px, ppm)
    t_jp = median_s(REPS, lambda: seconds_of(lambda: cjpegli(ppm, work / "time_out.jpg")))
    return {
        "set": set_name,
        "path": str(path),
        "w": px.width,
        "h": px.height,
        "mpx": px.width * px.height / 1e6,
        "vips_ms": t_vips * 1000,
        "jp_ms": t_jp * 1000,
        "jp_ms_net": max(t_jp - startup, 0) * 1000,
    }


def main() -> None:
    use_utf8_output()
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("work", type=Path)
    ap.add_argument("--n", type=int, default=500, help="library sample size (camera: all rows)")
    ap.add_argument("--seed", type=int, default=2)
    a = ap.parse_args()
    work: Path = a.work

    tiny = s.write_ppm(s.pyvips.Image.black(8, 8, bands=3).cast("uchar"), work / "tiny.ppm")
    startup = median_s(5, lambda: seconds_of(lambda: cjpegli(tiny, work / "tiny.jpg")))
    print(f"cjpegli process baseline (8x8): {startup * 1000:.1f} ms", flush=True)

    lib = encoded_rows(work / "library.csv")
    cam = encoded_rows(work / "camera.csv")
    lib = random.Random(a.seed).sample(lib, min(a.n, len(lib)))
    jobs = [("library", r["path"]) for r in lib] + [("camera", r["path"]) for r in cam]
    # Checkpointed like imagereduce_switch's run: each finished file is appended, and a rerun with the same sample resumes.
    identity = run_identity(jobs, n=a.n, seed=a.seed, reps=REPS, jp_q=JP_Q)
    ck = Checkpoint(work / "timing.partial.jsonl", identity, key="path")
    todo = [(set_name, path) for set_name, path in jobs if ck.done(path) is None]
    print(f"{len(jobs) - len(todo)} files already timed, {len(todo)} to time", flush=True)
    for set_name in ("library", "camera"):
        sample = [path for sn, path in todo if sn == set_name]
        for k, path in enumerate(sample, 1):
            try:
                row = time_one(set_name, Path(path), work, startup)
            except Exception as e:  # noqa: BLE001 (one file's failure is its error row; the others still run)
                row = {"set": set_name, "path": path, "error": f"{type(e).__name__}: {str(e)[:200]}"}
            ck.add(row)
            if k % 50 == 0 or k == len(sample):
                print(f"{set_name} {k}/{len(sample)}", flush=True)

    rows = [ck.rows[path] for _, path in jobs]
    buf = io.StringIO(newline="")
    writer = csv.DictWriter(buf, fieldnames=FIELDS, extrasaction="ignore")
    writer.writeheader()
    writer.writerows(rows)
    atomic_text(work / "timing.csv", buf.getvalue())
    ck.finish()
    rows = [r for r in rows if not r.get("error") and not r.get("skip")]
    for set_name in ("library", "camera"):
        rs = [r for r in rows if r["set"] == set_name]
        if not rs:
            continue
        per_mp = {k: statistics.median(float(r[k]) / float(r["mpx"]) for r in rs) for k in ("vips_ms", "jp_ms", "jp_ms_net")}
        ratio = sum(float(r["jp_ms"]) for r in rs) / sum(float(r["vips_ms"]) for r in rs)
        print(
            f"{set_name}: n={len(rs)} median ms/MP: vips Q75 {per_mp['vips_ms']:.1f}, cjpegli Q{JP_Q} "
            f"{per_mp['jp_ms']:.1f} (net of process start {per_mp['jp_ms_net']:.1f}), total time ratio {ratio:.2f}x",
            flush=True,
        )


if __name__ == "__main__":
    main()
