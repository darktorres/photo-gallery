"""Score one model's embeddings against the ground truth.

Usage: python evaluate.py --model sscd

"Flagged" pairs are pairs outside the labeled groups whose similarity clears the
threshold. They are an upper bound on false positives: the library surely holds
unlabeled duplicates too, so review_<model>.csv samples them for hand-labeling.
"""

import argparse
import csv
import json
import sys

import numpy as np
import torch

from atomic import atomic_text
from common import NO_SIM, TEST_PREFIX, WORK_DIR, GroundTruth, ground_truth, image_list, require_negatives_dir
from device import cuda_device

TARGET_RECALLS = (0.80, 0.90, 0.95, 0.98)
DEVICE = cuda_device()  # the eval's GPU; exits with this script's name when CUDA is absent (eval/README.md, Errors)


def index_tensor(values: np.ndarray) -> torch.Tensor:
    """An int64 tensor on DEVICE of the given row indices or labels (the GroundTruth arrays are int64 already, empty ones too)."""
    return torch.from_numpy(np.asarray(values, dtype=np.int64)).to(DEVICE)


def labeled_members(gt: GroundTruth, ok: np.ndarray) -> tuple[np.ndarray, np.ndarray]:
    """The rows of every labeled group that embedded, and each one's group number (int64, both empty when none)."""
    kept = [(gi, g[ok[g]]) for gi, g in enumerate(gt.groups)]
    members = np.concatenate([m for _, m in kept] + [np.empty(0, np.int64)])
    group = np.concatenate([np.full(len(m), gi, np.int64) for gi, m in kept] + [np.empty(0, np.int64)])
    return members, group


def share(mask: np.ndarray) -> float:
    """The share of True in a mask; nan for an empty one, rather than a division by zero."""
    return float(mask.mean()) if mask.size else float("nan")


def knn(emb: torch.Tensor, k: int, chunk: int = 2048) -> tuple[np.ndarray, np.ndarray]:
    """Exact top-k neighbors (self excluded) by cosine similarity, on the GPU."""
    n = emb.shape[0]
    sims = np.empty((n, k), dtype=np.float32)
    idx = np.empty((n, k), dtype=np.int64)
    for start in range(0, n, chunk):
        q = emb[start : start + chunk]
        s = q @ emb.T
        rows = torch.arange(len(q), device=emb.device)
        s[rows, rows + start] = NO_SIM
        values, indices = s.topk(k, dim=1)
        sims[start : start + len(q)] = values.float().cpu().numpy()
        idx[start : start + len(q)] = indices.cpu().numpy()
    return sims, idx


def pair_sims(
    x: torch.Tensor, groups: torch.Tensor | None = None, floor: float | None = None, chunk: int = 2048
) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    """(i, j, similarity) of every pair i < j of the rows of x, by cosine (x holds unit vectors).

    Each block of rows is multiplied on the device and only its pairs are copied to the host, so no N x N
    matrix is built. With `groups` (one label per row), only pairs whose labels differ are kept; with `floor`, only
    pairs whose similarity is at least floor.
    """
    n = x.shape[0]
    cols = torch.arange(n, device=x.device)
    rows_out, cols_out, sims_out = [np.empty(0, np.int64)], [np.empty(0, np.int64)], [np.empty(0, np.float32)]
    for start in range(0, n, chunk):
        stop = min(start + chunk, n)
        block = x[start:stop] @ x.T
        mask = cols[None, :] > torch.arange(start, stop, device=x.device)[:, None]
        if groups is not None:
            mask &= groups[start:stop, None] != groups[None, :]
        if floor is not None:
            mask &= block >= floor
        ri, cj = mask.nonzero(as_tuple=True)
        rows_out.append((ri + start).cpu().numpy())
        cols_out.append(cj.cpu().numpy())
        sims_out.append(block[mask].cpu().numpy())
    return np.concatenate(rows_out), np.concatenate(cols_out), np.concatenate(sims_out)


def unique_pairs(sims: np.ndarray, idx: np.ndarray, n: int) -> tuple[np.ndarray, np.ndarray]:
    """Collapse directed k-NN edges into unordered pairs: (keys a*n+b with a<b, similarity)."""
    rows = np.repeat(np.arange(sims.shape[0], dtype=np.int64), sims.shape[1])
    cols = idx.ravel()
    keys = np.minimum(rows, cols) * n + np.maximum(rows, cols)
    keys, first = np.unique(keys, return_index=True)
    return keys, sims.ravel()[first]


def directed_ranks(positives: list[tuple[int, int]], groups: list[list[int]], idx: np.ndarray) -> np.ndarray:
    """Rank (0-based) of the partner in each query's neighbor list, both directions; k if absent.

    Only images *outside* the query's group count as ranked ahead: in a group of 3+, another
    member legitimately coming first is not a retrieval miss.
    """
    k = idx.shape[1]
    group_of = {i: g for g, members in enumerate(groups) for i in members}
    ranks = []
    for a, b in positives:
        for q, target in ((a, b), (b, a)):
            hit = np.flatnonzero(idx[q] == target)
            if not len(hit):
                ranks.append(k)
                continue
            ahead = idx[q][: hit[0]]
            ranks.append(sum(group_of.get(int(j)) != group_of[q] for j in ahead))
    return np.array(ranks)


def quantiles(x: np.ndarray) -> str:
    q = np.quantile(x, [0.01, 0.10, 0.50, 0.90, 0.99]) if len(x) else [np.nan] * 5
    return " / ".join(f"{v:.3f}" for v in q)


def main() -> None:
    require_negatives_dir()
    parser = argparse.ArgumentParser()
    parser.add_argument("--model", required=True)
    parser.add_argument("--k", type=int, default=50)
    args = parser.parse_args()

    files = image_list()
    n = len(files)
    gt = ground_truth(files)
    ok = np.load(WORK_DIR / f"ok_{args.model}.npy")
    emb = torch.from_numpy(np.load(WORK_DIR / f"emb_{args.model}.npy")).to(DEVICE)

    # Labeled images that failed to load can't be scored.
    positives = gt.positives[ok[gt.positives].all(axis=1)]
    negative_pool = gt.negative_pool[ok[gt.negative_pool]]
    unpaired_pool = gt.unpaired_pool[ok[gt.unpaired_pool]]
    if not len(positives):
        sys.exit(
            f"evaluate: no labeled duplicate pairs with embeddings: each dups2 group under {TEST_PREFIX} needs two images "
            f"that embedded (check PG_DATA_ROOT, and ok_{args.model}.npy in PG_WORK_DIR)"
        )

    pos_sims = (emb[index_tensor(positives[:, 0])].float() * emb[index_tensor(positives[:, 1])].float()).sum(1).cpu().numpy()

    pool = emb[index_tensor(negative_pool)].float()
    neg_rows, neg_cols, neg_sims = pair_sims(pool)

    # True negatives: pairs from two different labeled groups are different pictures.
    members, member_group = labeled_members(gt, ok)
    m = emb[index_tensor(members)].float()
    _, _, cross_sims = pair_sims(m, groups=index_tensor(member_group))

    # Each loose dups2 file's best match among the other loose files (none when there are fewer than two).
    if len(unpaired_pool) >= 2:
        loose = emb[index_tensor(unpaired_pool)].float()
        loose_sims = loose @ loose.T
        loose_sims.fill_diagonal_(NO_SIM)
        best_sims, best_idx = (t.cpu().numpy() for t in loose_sims.max(dim=1))
    else:
        best_sims, best_idx = np.empty(0, np.float32), np.empty(0, np.int64)

    sims, idx = knn(emb, args.k)
    pair_keys, pair_similarities = unique_pairs(sims, idx, n)
    positive_keys = np.minimum(positives[:, 0], positives[:, 1]) * n + np.maximum(positives[:, 0], positives[:, 1])
    outside = ~np.isin(pair_keys, positive_keys)
    flagged_keys, flagged_sims = pair_keys[outside], pair_similarities[outside]

    ranks = directed_ranks(positives, gt.groups, idx)

    operating_points = []
    for target in TARGET_RECALLS:
        t = float(np.quantile(pos_sims, 1 - target, method="lower"))
        operating_points.append(
            {
                "target_recall": target,
                "threshold": t,
                "recall": float((pos_sims >= t).mean()),
                "flagged_pairs": int((flagged_sims >= t).sum()),
                "images_with_a_match": int((sims[:, 0] >= t).sum()),
                # Rows whose k-th neighbor still clears t: their flagged counts are truncated at k.
                "saturated_rows": int((sims[:, -1] >= t).sum()),
                "hard_negative_pairs_flagged": int((neg_sims >= t).sum()),
                "cross_group_pairs_flagged": int((cross_sims >= t).sum()),
                "unpaired_with_partner": share(best_sims >= t),
            }
        )

    summary = {
        "model": args.model,
        "dim": int(emb.shape[1]),
        "images": n,
        "failed_images": int((~ok).sum()),
        "groups": len(gt.groups),
        "positive_pairs": len(positives),
        "hard_negative_pairs": len(neg_sims),
        "cross_group_pairs": len(cross_sims),
        "unpaired_files": len(unpaired_pool),
        "recall_at_1": float((ranks < 1).mean()),
        "recall_at_10": float((ranks < 10).mean()),
        f"recall_at_{args.k}": float((ranks < args.k).mean()),
        "operating_points": operating_points,
    }
    atomic_text(WORK_DIR / f"results_{args.model}.json", json.dumps(summary, indent=2))

    # The labeled pairs the model scores lowest: what kinds of edits does it miss?
    with (WORK_DIR / f"misses_{args.model}.csv").open("w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["similarity", "path_a", "path_b"])
        for i in np.argsort(pos_sims)[:50]:
            a, b = positives[i]
            w.writerow([f"{pos_sims[i]:.4f}", files[a], files[b]])

    # The non-duplicates the model finds most similar: what fools it?
    with (WORK_DIR / f"hard_negatives_{args.model}.csv").open("w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["similarity", "path_a", "path_b"])
        for i in np.argsort(-neg_sims)[:50]:
            a, b = negative_pool[neg_rows[i]], negative_pool[neg_cols[i]]
            w.writerow([f"{neg_sims[i]:.4f}", files[a], files[b]])

    # Proposed pairing of the loose dups2 files (best match of each, deduplicated).
    # "mutual" = each is the other's best match: a strong candidate for a subfolder.
    proposals = {}
    for i, (j, s) in enumerate(zip(best_idx, best_sims, strict=True)):
        key = (min(i, int(j)), max(i, int(j)))
        proposals[key] = (float(s), int(best_idx[j]) == i)
    with (WORK_DIR / f"unpaired_pairs_{args.model}.csv").open("w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["similarity", "mutual", "path_a", "path_b"])
        for (i, j), (s, mutual) in sorted(proposals.items(), key=lambda kv: -kv[1][0]):
            w.writerow([f"{s:.4f}", mutual, files[unpaired_pool[i]], files[unpaired_pool[j]]])

    # Flagged unlabeled pairs at the 95%-recall threshold, spread evenly over the
    # similarity range, for hand-labeling to estimate real precision.
    t95 = next(p["threshold"] for p in operating_points if p["target_recall"] == 0.95)
    above = np.flatnonzero(flagged_sims >= t95)
    above = above[np.argsort(flagged_sims[above])]
    sample = above[np.linspace(0, len(above) - 1, min(300, len(above))).astype(int)] if len(above) else above
    with (WORK_DIR / f"review_{args.model}.csv").open("w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["similarity", "path_a", "path_b"])
        for i in sample:
            a, b = divmod(int(flagged_keys[i]), n)
            w.writerow([f"{flagged_sims[i]:.4f}", files[a], files[b]])

    print(f"## {args.model} (dim {summary['dim']}, {n} images, {summary['failed_images']} failed to load)")
    print(
        f"labeled: {len(gt.groups)} groups -> {len(positives)} positive pairs; {len(neg_sims)} hard negative pairs; "
        f"{len(unpaired_pool)} unpaired dups2 files"
    )
    print(
        f"retrieval of the partner: R@1 {summary['recall_at_1']:.3f}  R@10 {summary['recall_at_10']:.3f}  "
        f"R@{args.k} {summary[f'recall_at_{args.k}']:.3f}"
    )
    print(f"similarity quantiles p1/p10/p50/p90/p99: positives {quantiles(pos_sims)}")
    print(f"                                       hard negatives {quantiles(neg_sims)}")
    print(f"                                       cross-group    {quantiles(cross_sims)}")
    print()
    print(
        "| target recall | threshold | recall | unpaired files with a partner | flagged pairs (unlabeled) "
        "| images with a match | similar-folder pairs flagged | cross-group pairs flagged |"
    )
    print("|---|---|---|---|---|---|---|---|")
    for p in operating_points:
        print(
            f"| {p['target_recall']:.2f} | {p['threshold']:.3f} | {p['recall']:.3f} | {p['unpaired_with_partner']:.3f} "
            f"| {p['flagged_pairs']:,} | {p['images_with_a_match']:,} "
            f"| {p['hard_negative_pairs_flagged']} / {len(neg_sims)} "
            f"| {p['cross_group_pairs_flagged']} / {len(cross_sims):,} |"
        )


if __name__ == "__main__":
    main()
