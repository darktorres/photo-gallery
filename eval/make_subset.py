"""Build the quick-test subset: every labeled file plus N random others.

Usage: python make_subset.py [--out PG_ROOT/eval_smoke] [--others 3000]

Writes <out>/files.txt from the dataset as it is now; run the other scripts with
PG_WORK_DIR=<out> to work on the subset. Rerun after editing the labeled folders.
"""

import argparse
import random
from pathlib import Path

from atomic import atomic_text
from common import DATA_ROOT, GROUPS_DIR, IMAGE_EXTS, NEGATIVES_DIR, TEST_PREFIX, TEST_SET, pg_path

# The seed of the random "others" in the subset. Dataset seed; changing it moves the sampled inputs.
SUBSET_SEED = 1


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=pg_path(None, "eval_smoke"), help="default: PG_ROOT/eval_smoke")
    parser.add_argument("--others", type=int, default=3000)
    parser.add_argument("--seed", type=int, default=SUBSET_SEED)
    args = parser.parse_args()

    # The test set only (TEST_SET under DATA_ROOT), with the rows in image_list's form: DATA_ROOT-relative, TEST_PREFIX first.
    root = DATA_ROOT / TEST_SET
    if not root.is_dir():
        raise SystemExit(f"{root} not found: set PG_DATA_ROOT to the datasets folder that holds {TEST_SET}/")
    files = sorted(
        TEST_PREFIX + p.relative_to(root).as_posix() for p in root.rglob("*") if p.is_file() and p.suffix.lower() in IMAGE_EXTS
    )
    labeled = [f for f in files if f.startswith((f"{TEST_PREFIX}{GROUPS_DIR}/", f"{TEST_PREFIX}{NEGATIVES_DIR}/"))]
    rest = sorted(set(files) - set(labeled))
    others = random.Random(args.seed).sample(rest, min(args.others, len(rest)))

    args.out.mkdir(parents=True, exist_ok=True)
    atomic_text(args.out / "files.txt", "\n".join(sorted(labeled + others)))
    print(f"{args.out / 'files.txt'}: {len(labeled)} labeled + {len(others)} others (of {len(files)} images)")


if __name__ == "__main__":
    main()
