"""Shared paths, the canonical image list, and ground truth for the M0 model bake-off.

Row i of every embedding file corresponds to line i of files.txt, so all models are
compared on exactly the same images in the same order.
"""

import os
import sys
from collections import defaultdict
from dataclasses import dataclass
from itertools import combinations
from pathlib import Path
from typing import BinaryIO

import numpy as np
from PIL import Image, ImageOps

REPO_ROOT = Path(__file__).resolve().parent.parent

# The repository's .env is read by the one shared loader (tools/pgtools.py): a variable already set wins, quotes are
# stripped, and an empty value is unset. It runs before any PG_* variable below is read. The units of a size are pgtools'
# too, and the eval's scripts take them from here.
sys.path.insert(0, str(REPO_ROOT / "tools"))
from pgtools import GIB, KIB, MIB, load_env_file  # noqa: E402, F401 (after the path insert above; the units are passed on)

load_env_file()

from atomic import atomic_text  # noqa: E402 (the helpers below need it; eval/ is on sys.path for every script)
from stdio import use_utf8_output  # noqa: E402

use_utf8_output()


def pg_path(var: str | None, *parts: str) -> Path:
    """The value of the environment variable `var` if it is set, else PG_ROOT joined with `parts`.

    Fails with a message that names both variables when neither is set. There is no drive-letter default."""
    if var and os.environ.get(var):
        return Path(os.environ[var])
    root = os.environ.get("PG_ROOT")
    if root:
        return Path(root, *parts)
    names = f"{var} or PG_ROOT" if var else "PG_ROOT"
    raise SystemExit(f"{names} must be set (put PG_ROOT=<base folder> in {REPO_ROOT / '.env'}, or in the environment)")


def exe_name(name: str) -> str:
    """A program's file name on this OS: `name.exe` on Windows, `name` elsewhere."""
    return name + (".exe" if os.name == "nt" else "")


# A venv's interpreter, as (folder, file) under the venv: Scripts\python.exe on Windows, bin/python elsewhere.
VENV_PYTHON = ("Scripts" if os.name == "nt" else "bin", exe_name("python"))

# PG_DATA_ROOT is the datasets folder (default PG_ROOT/datasets). The test set is its folder TEST_SET, and every image path
# in the eval (files.txt rows, the embedding order, the viewer's paths) is relative to DATA_ROOT and starts with TEST_SET/.
DATA_ROOT = pg_path("PG_DATA_ROOT", "datasets")
TEST_SET = "pinterest"
TEST_PREFIX = TEST_SET + "/"
WORK_DIR = pg_path("PG_WORK_DIR", "eval")
CACHE_DIR = pg_path("PG_CACHE_DIR", "cache")

# One default per role: CPU process pools (pdq, plant, bench_thumbs, bench_decode) get one worker per CPU. The GPU image
# loaders take imgload.LOADER_WORKERS, and the verifier's threads take verify_common's. Every run prints its count.
CPU_WORKERS = os.cpu_count() or 1

# Keep model downloads off C: (nearly full). Must run before timm/open_clip are imported.
os.environ.setdefault("HF_HOME", str(CACHE_DIR / "hf"))
os.environ.setdefault("TORCH_HOME", str(CACHE_DIR / "torch"))

IMAGE_EXTS = {".jpg", ".jpeg", ".png", ".webp", ".bmp", ".gif"}

# The verifier's feature extraction resolution (long side); the DISK engine's largest input is the same size.
WORK_SIDE = 1024
# The library the projections are sized for: 70 million images.
LIBRARY_SIZE = 70e6
# The similarity of a row with nothing (itself, a padded slot): below every cosine (at least -1), so a top-k never picks it.
NO_SIM = float("-inf")
# The decode rule of the Rust import: the long side at least 512 and the short side at least 320, after orientation. The
# rule and these minimums are defined once, in pg-model (crates/model: DECODE_MIN_LONG, DECODE_MIN_SHORT and
# jpeg_scale_denom). This Python copy of the rule is pinned to it by the golden size table
# crates/model/tests/data/jpeg_scale_golden.csv, which the Rust tests and test_benches.py both check.
ANALYSIS_DRAFT_SIDES = (512, 320)

# The model the eval scripts use when none is named: the PyTorch SSCD baseline (models.py's SPECS).
DEFAULT_MODEL = "sscd_fp16"


def embedding_name(model: str, trim: bool = False, draft: bool = False) -> str:
    """The stem of a model's embedding files (emb_<stem>.npy, ok_<stem>.npy): the model, then _trim when its borders were
    cut first and _draft when its JPEGs were decoded at the import's draft scale. embed.py writes these names, and every
    reader builds them here too."""
    return model + ("_trim" if trim else "") + ("_draft" if draft else "")


def jpeg_scale_denom(w: int, h: int, min_long: int, min_short: int) -> int:
    """The DCT scale denominator (1, 2, 4 or 8) for a w x h JPEG: the smallest whose draft keeps the long side at least
    min_long and the short side at least min_short (the same rule as pg-model's jpeg_scale_denom)."""
    mw, mh = (min_long, min_short) if w >= h else (min_short, min_long)
    return next((d for d in (8, 4, 2) if -(-w // d) >= mw and -(-h // d) >= mh), 1)


def analysis_denom(w: int, h: int) -> int:
    """The DCT scale denominator the analysis rule picks for a w x h JPEG (ANALYSIS_DRAFT_SIDES)."""
    return jpeg_scale_denom(w, h, *ANALYSIS_DRAFT_SIDES)


# Local, trusted files; some Pinterest originals are huge.
Image.MAX_IMAGE_PIXELS = None


def quarter_turn(im: Image.Image) -> bool:
    """True when the EXIF orientation turns the image a quarter turn, so its width and height swap (orientations 5-8)."""
    return im.getexif().get(0x0112, 1) in (5, 6, 7, 8)


def load_rgb(
    path: Path | BinaryIO, draft: tuple[int, int] | None = None, draft_sides: tuple[int, int] | None = None
) -> Image.Image:
    """Decode, apply EXIF orientation, and flatten transparency onto white.

    draft=(w, h): let a JPEG decode at 1/2, 1/4 or 1/8 scale in the DCT (libjpeg-turbo) while staying at least
    w x h after orientation; other formats decode in full.
    draft_sides=(long, short): the same, keeping the long side >= long and the short side >= short; this is the
    Rust import's decode rule (ANALYSIS_DRAFT_SIDES, from crates/model/src/analysis.rs)."""
    with Image.open(path) as im:
        if draft_sides and im.format == "JPEG":
            long, short = draft_sides  # orientation doesn't change which side is the long one
            im.draft("RGB" if im.mode == "RGB" else None, (long, short) if im.width >= im.height else (short, long))
        elif draft and im.format == "JPEG":
            im.draft("RGB" if im.mode == "RGB" else None, (draft[1], draft[0]) if quarter_turn(im) else draft)
        oriented = ImageOps.exif_transpose(im)
        if oriented.mode in ("RGBA", "LA") or (oriented.mode == "P" and "transparency" in oriented.info):
            rgba = oriented.convert("RGBA")
            flat = Image.new("RGB", rgba.size, (255, 255, 255))
            flat.paste(rgba, mask=rgba.getchannel("A"))
            return flat
        return oriented.convert("RGB")


# dups2/<NNN>/<files>: matched duplicate groups.
# dups2/<file>: each file has a duplicate among the other loose files; not yet paired.
GROUPS_DIR = "dups2"
# Images that duplicate tools flagged as duplicates, but which aren't.
NEGATIVES_DIR = "similar_but_not_dups"


def require_negatives_dir() -> None:
    """Stop a run whose negatives folder is not on disk under NEGATIVES_DIR's name. `ground_truth` drops a file whose
    folder it does not know, with no message, so a misspelled constant would run with no hard negatives (RV-0664).
    Call it where the whole test set is used."""
    folder = DATA_ROOT / TEST_SET / NEGATIVES_DIR
    if not folder.is_dir():
        raise SystemExit(f"{folder} is missing: NEGATIVES_DIR in eval/common.py must name the hard-negatives folder on disk")


def vips_thumbnail(data: bytes, width: int, height: int) -> np.ndarray:
    """`data` fitted to width x height by libvips, as the 3-band sRGB array the other decoders give (the bench's `vips`
    pipeline: bench_decode.py and bench_thumbs.py both use this one)."""
    import pyvips  # the bench's only user of it: imported where it is used

    im = pyvips.Image.thumbnail_buffer(data, width, height=height, size="force")
    if im.interpretation not in ("srgb", "rgb", "b-w") or im.bands not in (1, 3):
        im = im.colourspace("srgb")
    if im.hasalpha():
        im = im.flatten(background=[255, 255, 255])
    if im.bands == 1:
        im = im.bandjoin([im, im])
    return np.ndarray(buffer=im.write_to_memory(), dtype=np.uint8, shape=(im.height, im.width, 3))


def image_list() -> list[str]:
    """Relative POSIX paths (from DATA_ROOT) of the test set's images, in a stable order (cached in WORK_DIR/files.txt).

    A cache written before DATA_ROOT became the datasets folder lists paths relative to the test set (no TEST_PREFIX); it
    is migrated once, by prefixing each row, which keeps the row order and so the embeddings' row meaning."""
    cache = WORK_DIR / "files.txt"
    if cache.exists():
        files = cache.read_text(encoding="utf-8").splitlines()
        if files and not any(f.startswith(TEST_PREFIX) for f in files):
            files = [TEST_PREFIX + f for f in files]
            atomic_text(cache, "\n".join(files))
            print(f"{cache.name}: prefixed {len(files)} rows with {TEST_PREFIX} (the test set's new path form)", flush=True)
        return files
    root = DATA_ROOT / TEST_SET
    if not root.is_dir():
        raise SystemExit(f"{root} not found: set PG_DATA_ROOT to the datasets folder that holds {TEST_SET}/")
    files = sorted(p.relative_to(DATA_ROOT).as_posix() for p in root.rglob("*") if p.is_file() and p.suffix.lower() in IMAGE_EXTS)
    WORK_DIR.mkdir(parents=True, exist_ok=True)
    atomic_text(cache, "\n".join(files))
    return files


@dataclass
class GroundTruth:
    """Row indices into the file list, as int64 arrays. An empty field keeps its shape: (0,) for a list of rows, (0, 2)
    for the pairs."""

    # Each matched group's rows, sorted; every group has at least two.
    groups: list[np.ndarray]
    # Every pair inside a matched group, one row per pair.
    positives: np.ndarray
    # Every file inside the negatives folder is a non-duplicate.
    negative_pool: np.ndarray
    # Loose dups2 files: each has a duplicate somewhere else in this pool.
    unpaired_pool: np.ndarray


def ground_truth(files: list[str]) -> GroundTruth:
    """The labelled structure of the test set inside `files` (DATA_ROOT-relative paths). Rows outside TEST_SET are not
    labelled and are left out of every pool."""
    by_group: dict[str, list[int]] = defaultdict(list)
    negative_pool: list[int] = []
    unpaired_pool: list[int] = []
    for i, f in enumerate(files):
        if not f.startswith(TEST_PREFIX):
            continue
        parts = f[len(TEST_PREFIX) :].split("/")
        if len(parts) == 3 and parts[0] == GROUPS_DIR:
            by_group[parts[1]].append(i)
        elif len(parts) == 2 and parts[0] == GROUPS_DIR:
            unpaired_pool.append(i)
        elif len(parts) == 2 and parts[0] == NEGATIVES_DIR:
            negative_pool.append(i)
    groups = [np.array(sorted(g), dtype=np.int64) for g in by_group.values() if len(g) >= 2]
    pairs = [pair for g in groups for pair in combinations(g.tolist(), 2)]
    return GroundTruth(
        groups,
        np.array(pairs, dtype=np.int64).reshape(-1, 2),
        np.array(negative_pool, dtype=np.int64),
        np.array(unpaired_pool, dtype=np.int64),
    )
