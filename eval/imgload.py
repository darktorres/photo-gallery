"""Batched embedding shared by embed.py, synth.py and check_groups.py."""

import os
import struct
import subprocess
from collections.abc import Sequence
from pathlib import Path
from typing import Protocol

import numpy as np
import torch
from PIL import Image
from torch.utils.data import DataLoader, Dataset
from tqdm import tqdm

from common import exe_name, load_rgb
from models import ModelSpec, run


class ImageSource(Protocol):
    """Produces the PIL image for item i. Must be picklable: DataLoader workers on
    Windows are spawned processes, so implementations are module-level classes."""

    def __len__(self) -> int: ...

    def __call__(self, i: int) -> Image.Image: ...


class FileSource:
    """With draft_sides=(long, short), JPEGs decode DCT-scaled as the Rust import does (common.load_rgb)."""

    def __init__(self, root: Path, files: Sequence[str], draft_sides: tuple[int, int] | None = None):
        self.root = root
        self.files = files
        self.draft_sides = draft_sides

    def __len__(self) -> int:
        return len(self.files)

    def __call__(self, i: int) -> Image.Image:
        return load_rgb(self.root / self.files[i], draft_sides=self.draft_sides)


# The gallery's border detector (crates/analysis/src/borders.rs), run on piped pixels by `pg-driver borders`
# (crates/driver/src/borders.rs).
DRIVER = Path(os.environ.get("PG_DRIVER") or Path(__file__).resolve().parents[1] / "target" / "release" / exe_name("pg-driver"))


class DetectorError(RuntimeError):
    """The gallery's detector cannot run at all. A setup problem, so it is not turned into a failed image load."""


def require_detector() -> None:
    if not DRIVER.is_file():
        raise DetectorError(f"{DRIVER} is missing (build it: cargo build --release -p pg-driver)")


class _Detector:
    """Its process in this worker: started on first use, and again if it ended."""

    process: subprocess.Popen | None = None


def content_box(im: Image.Image) -> tuple[int, int, int, int]:
    """What is left of `im` without its solid or blurred padding borders, as (left, top, right, bottom): the
    gallery's detector, one process per worker, kept running."""
    if _Detector.process is None or _Detector.process.poll() is not None:
        require_detector()
        args = [str(DRIVER), "borders"]
        try:
            _Detector.process = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        except OSError as e:
            raise DetectorError(f"{DRIVER} borders did not start: {e}") from e
    process = _Detector.process
    assert process.stdin is not None and process.stdout is not None
    rgb = im.convert("RGB")
    process.stdin.write(struct.pack("<II", *rgb.size) + rgb.tobytes())
    process.stdin.flush()
    line = process.stdout.readline()
    if not line:
        raise RuntimeError(f"{DRIVER} borders ended (build it: cargo build --release -p pg-driver)")
    left, top, right, bottom = map(int, line.split())
    return left, top, right, bottom


def trim_borders(im: Image.Image) -> Image.Image:
    """`im` without solid or blurred padding borders, as the gallery finds them before embedding."""
    box = content_box(im)
    return im if box == (0, 0, *im.size) else im.crop(box)


class TrimmedSource:
    """Another source's images with their borders trimmed (picklable, like the sources it wraps)."""

    def __init__(self, source: ImageSource):
        require_detector()  # before any image is read, in the caller's process
        self.source = source

    def __len__(self) -> int:
        return len(self.source)

    def __call__(self, i: int) -> Image.Image:
        return trim_borders(self.source(i))


class ImageDataset(Dataset):
    """Yields (tensor, ok); an item that fails to load yields zeros and ok=False."""

    def __init__(self, source: ImageSource, transform, size: int):
        self.source = source
        self.transform = transform
        self.size = size

    def __len__(self) -> int:
        return len(self.source)

    def __getitem__(self, i: int):
        try:
            return self.transform(self.source(i)), True
        except DetectorError:
            raise
        except Exception:  # noqa: BLE001 (a bad file yields a blank tensor, flagged False, not a crash)
            return torch.zeros(3, self.size, self.size), False


# The image-loader processes of every GPU embedding run (embed.py, synth.py, check_groups.py): one default, printed by each run.
# The CPU process pools use common.CPU_WORKERS; the verifier's threads use verify_common's.
LOADER_WORKERS = 10


def embed(
    model: torch.nn.Module,
    spec: ModelSpec,
    dataset: ImageDataset,
    batch_size: int,
    device: torch.device,
    desc: str,
    workers: int = LOADER_WORKERS,
) -> tuple[np.ndarray, np.ndarray]:
    """Returns (L2-normalized float16 embeddings, ok mask). Failed items get zero vectors. `workers` loader processes."""
    print(f"{desc}: {workers} loader workers (imgload.LOADER_WORKERS)", flush=True)
    loader = DataLoader(dataset, batch_size=batch_size, num_workers=workers, pin_memory=True)
    out: np.ndarray | None = None
    ok = np.zeros(len(dataset), dtype=bool)
    pos = 0
    with torch.inference_mode():
        for x, ok_batch in tqdm(loader, desc=desc, unit="batch"):
            y = run(model, spec, x.to(device, non_blocking=True))
            y = torch.nn.functional.normalize(y, dim=1)
            y[~ok_batch.to(device)] = 0
            if out is None:
                out = np.zeros((len(dataset), y.shape[1]), dtype=np.float16)
            out[pos : pos + len(y)] = y.cpu().numpy()
            ok[pos : pos + len(y)] = ok_batch.numpy()
            pos += len(y)
    assert out is not None
    return out, ok


def first_failures(files: Sequence[str], ok: np.ndarray, limit: int = 20) -> list[str]:
    return [files[int(i)] for i in np.flatnonzero(~ok)[:limit]]
