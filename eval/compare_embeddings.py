"""Cosine agreement of two embedding files over the same images: n, min and p1. This is the recorded method for a runtime's
fidelity against another (docs/eval/MODELS.md's cosine columns).

Usage: python compare_embeddings.py WORK/emb_A.npy WORK/emb_B.npy

Row i of both files is the same image (files.txt order). A row counts when both files mark it ok (the ok_<stem>.npy beside
each, when present) and both vectors are nonzero. Each pair is compared after L2 normalization.
"""

import argparse
import sys
from pathlib import Path

import numpy as np


def load(path: Path) -> tuple[np.ndarray, np.ndarray]:
    """The embeddings (float32) and their ok mask: ok_<stem>.npy when it exists, else every row."""
    emb = np.load(path).astype(np.float32)
    ok_path = path.with_name(path.name.replace("emb_", "ok_", 1))
    ok = np.load(ok_path).astype(bool) if ok_path != path and ok_path.exists() else np.ones(len(emb), dtype=bool)
    return emb, ok


def cosines(a_path: Path, b_path: Path) -> np.ndarray:
    """The cosine of each row both files hold as a valid embedding."""
    a, ok_a = load(a_path)
    b, ok_b = load(b_path)
    if a.shape[0] != b.shape[0]:
        sys.exit(f"{a_path.name} has {a.shape[0]} rows and {b_path.name} has {b.shape[0]}: they must be the same images")
    keep = ok_a & ok_b & (np.linalg.norm(a, axis=1) > 0) & (np.linalg.norm(b, axis=1) > 0)
    a = a[keep] / np.linalg.norm(a[keep], axis=1, keepdims=True)
    b = b[keep] / np.linalg.norm(b[keep], axis=1, keepdims=True)
    return (a * b).sum(axis=1)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("a", type=Path, help="the reference embeddings (.npy)")
    parser.add_argument("b", type=Path, help="the embeddings to compare with it (.npy)")
    args = parser.parse_args()
    c = cosines(args.a, args.b)
    if c.size == 0:
        sys.exit("no row is valid in both files: nothing to compare")
    print(f"{args.a.name} vs {args.b.name}: n {c.size}, min {c.min():.4f}, p1 {np.percentile(c, 1):.4f}")


if __name__ == "__main__":
    main()
