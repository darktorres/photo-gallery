"""What the verifier's scripts share without the GPU stack: the rotation schedules, the CSV columns and the row helpers. It
imports no torch and no kornia, so verify.py and verify_synth.py take these from here. The resumable checkpoint is
eval/checkpoint.py's Checkpoint (JSON Lines, with the run's identity as its first line).

Features (the local-feature extractors) and PairRunner (which drives align and compare) use torch and kornia, so they stay
in verify.py.
"""

import numpy as np

ROTATIONS = {"none": (), "90": (90, 180, 270), "45": (45, 90, 135, 180, 225, 270, 315)}

COLUMNS = [
    "id",
    "label",
    "similarity",
    "decision",
    "correct",
    "inliers",
    "matches",
    "flipped",
    "rotation",
    "reference",
    "cover_a",
    "cover_b",
    "overlap",
    "color_to",
    "noise",
    "res_p99",
    "changed_frac",
    "blob_frac",
    "interior_changed_frac",
    "interior_regions",
    "moved_frac",
    "moved_share",
    "shortcut",
    "error",
    "path_a",
    "path_b",
]


def csv_row(r: dict) -> dict:
    return {k: (f"{v:.4f}" if isinstance(v, float) else v) for k, v in r.items()}


def plain_row(r: dict) -> dict:
    """A result row with its numpy scalars turned into Python ones, for the JSON checkpoint."""
    return {k: (v.item() if isinstance(v, np.generic) else v) for k, v in r.items()}
