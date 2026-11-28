"""PDQ perceptual hash (Meta's tier-1 near-duplicate hash), scored like the embedding models.

Usage: python pdq.py [--workers N]          # hash every image -> emb_pdq.npy (N defaults to common.CPU_WORKERS),
                                            # then: evaluate.py --model pdq
       python pdq.py --synth [--count 300]  # synthetic robustness, same edits; same sample as synth.py when both ok masks match

PDQ is a 256-bit hash compared by Hamming distance d. Each hash is stored as a +-1/16 vector, so
cosine similarity = 1 - d/128 and every embedding tool (evaluate.py, verify.py, the viewer) works on
it unchanged. Meta's recommended match threshold is d <= 31 (cosine >= 0.758).

Images are hashed upright (EXIF applied) after downscaling to <= 512 px, as Meta's reference
hasher recommends. The downscale is the app's (linear_resize.py: Magic Kernel Sharp 2021 on the sRGB bytes, no linear light),
so the eval hashes the same pixels as the app's PDQ; the hash itself downsamples to 64x64 internally.
"""

import argparse
import json
import random
import time
from multiprocessing import Pool

import numpy as np
import pdqhash
from PIL import Image

from atomic import atomic_text, atomic_write
from common import ANALYSIS_DRAFT_SIDES, CPU_WORKERS, DATA_ROOT, WORK_DIR, image_list, load_rgb
from edits import SYNTH_COUNT, SYNTH_SEED, TRANSFORMS, edit_seed, synth_sample
from linear_resize import FIT_SIDE, fit_within

# Meta's recommended PDQ match threshold. Source: crates/model/src/pdq.rs MATCH_DISTANCE (keep the two in step).
MEANINGFUL_D = 31


def prepare(im: Image.Image) -> np.ndarray:
    """The pixels PDQ hashes: the app's resize to <= 512 px (on the sRGB bytes), upright RGB."""
    return fit_within(np.asarray(im.convert("RGB")), FIT_SIDE)


def to_vector(bits: np.ndarray) -> np.ndarray:
    """0/1 bits (..., 256) -> +-1/16 float16 vectors: dot product = 1 - hamming/128."""
    return ((bits.astype(np.float32) * 2 - 1) / 16).astype(np.float16)


def hash_file(rel: str) -> tuple[np.ndarray, int] | None:
    try:
        # The app's decode: DCT-scaled, keeping the sides in common.ANALYSIS_DRAFT_SIDES (analyze.rs DECODE_MIN_*).
        # Measured on a 60-image sample, the draft decode moves the hash by 0 bits at the median and at most 6 bits.
        bits, quality = pdqhash.compute(prepare(load_rgb(DATA_ROOT / rel, draft_sides=ANALYSIS_DRAFT_SIDES)))
        return bits, int(quality)
    except Exception:  # noqa: BLE001 (a file that will not hash is reported as None)
        return None


def edited_hashes(job: tuple[str, str, int]) -> np.ndarray | None:
    """The 8 dihedral hashes of one edited sample image (row 0 = as is). The source decodes as hash_file's does, so the
    queries and the database hashes start from the same pixels."""
    rel, transform, seed = job
    try:
        im = TRANSFORMS[transform](load_rgb(DATA_ROOT / rel, draft_sides=ANALYSIS_DRAFT_SIDES), random.Random(seed))
        hashes, _ = pdqhash.compute_dihedral(prepare(im))
        return np.stack(hashes)
    except Exception:  # noqa: BLE001 (a transform that fails is reported as None)
        return None


def hash_all(workers: int) -> None:
    files = image_list()
    start = time.perf_counter()
    print(f"pdq: {workers} processes (CPU_WORKERS is {CPU_WORKERS})", flush=True)
    with Pool(workers) as pool:
        results = pool.map(hash_file, files, chunksize=32)
    elapsed = time.perf_counter() - start
    ok = np.array([r is not None for r in results])
    bits = np.zeros((len(files), 256), np.uint8)
    quality = np.zeros(len(files), np.int16)
    for i, r in enumerate(results):
        if r is not None:
            bits[i], quality[i] = r
    emb = to_vector(bits)
    emb[~ok] = 0
    WORK_DIR.mkdir(parents=True, exist_ok=True)
    atomic_write(WORK_DIR / "emb_pdq.npy", lambda f: np.save(f, emb))
    atomic_write(WORK_DIR / "quality_pdq.npy", lambda f: np.save(f, quality))
    atomic_write(WORK_DIR / "ok_pdq.npy", lambda f: np.save(f, ok))  # last: the mask is what readers gate on
    print(
        f"pdq: {len(files)} images, {elapsed:.0f} s ({len(files) / elapsed:.0f} img/s, {workers} processes), "
        f"{int((~ok).sum())} failed; quality < 50 (unreliable hash): {int(((quality < 50) & ok).sum())}"
    )


def top_k(sims: np.ndarray, k: int = 10) -> np.ndarray:
    """Each row's k largest entries, best first, as column indices. Equal values are ordered by index, which is what a
    stable full sort of -sims gives; the sort runs only over the candidates at the k-th value, not over each whole row.
    PDQ distances tie often, so the synth record says so (see synth below)."""
    neg = -sims
    k = min(k, sims.shape[1])
    out = np.empty((sims.shape[0], k), dtype=np.intp)
    kth = np.partition(neg, k - 1, axis=1)[:, k - 1]
    for r in range(sims.shape[0]):
        cand = np.flatnonzero(neg[r] <= kth[r])
        order = np.lexsort((cand, neg[r, cand]))  # primary: -sim; then the index
        out[r] = cand[order[:k]]
    return out


def dihedral_sims(q: np.ndarray, db: np.ndarray) -> np.ndarray:
    """Each query's best similarity over its 8 variants: q is (queries, 8, 256), db is (index, 256). The variants are
    folded in one at a time, so only one (queries, index) matrix is alive at once."""
    best = q[:, 0] @ db.T
    for v in range(1, q.shape[1]):
        np.maximum(best, q[:, v] @ db.T, out=best)
    return best


def synth_metrics(sims: np.ndarray, orig: np.ndarray, t95: float | None) -> dict:
    """Retrieval and distance metrics of one query form; sims is (queries, index) cosine similarity."""
    top = top_k(sims, 10)
    hits = top == orig[:, None]
    d = np.rint((1 - sims[np.arange(len(orig)), orig]) * 128)
    return {
        "r1": float(hits[:, 0].mean()),
        "r10": float(hits.any(1).mean()),
        "d_p50": float(np.quantile(d, 0.5)),
        "d_p90": float(np.quantile(d, 0.9)),
        "within_31": float((d <= MEANINGFUL_D).mean()),
        **({"above_t95": float((1 - d / 128 >= t95).mean())} if t95 is not None else {}),
    }


def synth(count: int, seed: int, workers: int) -> None:
    files = image_list()
    ok = np.load(WORK_DIR / "ok_pdq.npy")
    db = np.load(WORK_DIR / "emb_pdq.npy").astype(np.float32)
    sample = synth_sample(ok, count, seed)  # the same sample as synth.py and verify_synth.py
    originals = np.array(sample)

    t95 = None
    results_path = WORK_DIR / "results_pdq.json"
    if results_path.exists():
        points = json.loads(results_path.read_text(encoding="utf-8"))["operating_points"]
        t95 = next(p["threshold"] for p in points if p["target_recall"] == 0.95)

    rows = []
    with Pool(workers) as pool:
        for t_index, name in enumerate(TRANSFORMS):
            # Same per-image seeds as synth.py, so the edits are identical.
            jobs = [(files[i], name, edit_seed(seed + t_index, k)) for k, i in enumerate(sample)]
            hashes = pool.map(edited_hashes, jobs, chunksize=8)
            keep = np.array([h is not None for h in hashes])
            q = to_vector(np.stack([h for h in hashes if h is not None])).astype(np.float32)  # (m, 8, 256)
            orig = originals[keep]
            # Plain-query metrics at the top level (same fields as synth.py), dihedral nested.
            row: dict = {"transform": name, **synth_metrics(q[:, 0] @ db.T, orig, t95)}
            row["dihedral"] = synth_metrics(dihedral_sims(q, db), orig, t95)
            rows.append(row)
            print(f"  {name}: done", flush=True)

    atomic_text(WORK_DIR / "synth_pdq.json", json.dumps(rows, indent=2))
    print(
        f"## pdq: synthetic robustness, {count} images, retrieved from {len(files):,} (d = Hamming distance; "
        "equal distances are ranked by index, the lower index first)"
    )
    for variant in ("plain", "dihedral"):
        print(f"\n{variant} query{' (best of the 8 rotations/mirrors)' if variant == 'dihedral' else ''}:")
        extra = " | >= thr@95%recall" if t95 is not None else ""
        print(f"| transform | R@1 | R@10 | d p50 | d p90 | d <= 31{extra} |")
        print("|---|---|---|---|---|---|" + ("---|" if t95 is not None else ""))
        for r in rows:
            v = r["dihedral"] if variant == "dihedral" else r
            cells = [
                r["transform"],
                f"{v['r1']:.3f}",
                f"{v['r10']:.3f}",
                f"{v['d_p50']:.0f}",
                f"{v['d_p90']:.0f}",
                f"{v['within_31']:.3f}",
            ] + ([f"{v['above_t95']:.3f}"] if t95 is not None else [])
            print("| " + " | ".join(cells) + " |")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--synth", action="store_true")
    parser.add_argument("--count", type=int, default=SYNTH_COUNT)
    parser.add_argument("--seed", type=int, default=SYNTH_SEED)
    parser.add_argument("--workers", type=int, default=CPU_WORKERS)
    args = parser.parse_args()
    if args.synth:
        synth(args.count, args.seed, args.workers)
    else:
        hash_all(args.workers)


if __name__ == "__main__":
    main()
