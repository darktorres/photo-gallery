"""The eval's pretrained weights, pinned: each file's repository and commit, its name, and its SHA-256 (RV-0936).

A weight is fetched from its pinned URL (a Hugging Face commit, which never changes, or a fixed FTP path) into
`WEIGHTS_DIR`, and it is verified against its digest before any loader reads it. A file that doesn't match is deleted and
the run stops. The loaders that take a local file (timm, open_clip) read the verified copy; kornia's loaders fetch by URL
from `main`, so their verified copies are installed where kornia's torch-hub cache looks (`install_torch_hub`), and kornia
then loads those without a request.

Stdlib only, so the pins can be checked without torch. The digests were taken on 2026-11-28 from the newest commit of each
repository (the Hub's X-Linked-Etag for each file at that commit, which matched the downloaded bytes). The SIFT tarball has
no upstream digest: its digest is that of the copy downloaded on that date.
"""

import hashlib
import os
import shutil
import sys
import urllib.request
from dataclasses import dataclass
from pathlib import Path

from common import CACHE_DIR, MIB

WEIGHTS_DIR = CACHE_DIR / "weights"
CHUNK = MIB


@dataclass(frozen=True)
class Weight:
    """One pinned file. `url` is where it is fetched from; `file` is its name in the cache and the name kornia's cache uses."""

    url: str
    sha256: str
    file: str


def _hf(repo: str, commit: str, file: str) -> str:
    return f"https://huggingface.co/{repo}/resolve/{commit}/{file}"


SPECS: dict[str, Weight] = {
    # timm, with the DINOv2 models (`timm/vit_*_patch14_dinov2.lvd142m`)
    "timm_dinov2_small": Weight(
        _hf("timm/vit_small_patch14_dinov2.lvd142m", "4610ca143709d58a633b6397a74412c2c3842454", "model.safetensors"),
        "04d27f3400d059fc0cfd7d17dd1909a75bf3ea8fb3eeb48b97cb99e57ee20081",
        "model.safetensors",
    ),
    "timm_dinov2_base": Weight(
        _hf("timm/vit_base_patch14_dinov2.lvd142m", "4685c99dabffe5affac90bd99dbffd25801ae58d", "model.safetensors"),
        "55cbb5d887b336d430e649c277b85a1429e724871f9d02ac16203235886d8c7b",
        "model.safetensors",
    ),
    # open_clip checkpoints: the ViT-B-32 laion2b tag, and the SigLIP 2 "webli" tags (bench_semantic.py's CANDIDATES)
    "clip_b32_laion2b": Weight(
        _hf("laion/CLIP-ViT-B-32-laion2B-s34B-b79K", "1a25a446712ba5ee05982a381eed697ef9b435cf", "open_clip_model.safetensors"),
        "ac4f8c4b88af6d963118cbf40ad93176d092abbedfcb752601ae1866352656e6",
        "open_clip_model.safetensors",
    ),
    "siglip2_b32_256": Weight(
        _hf("timm/ViT-B-32-SigLIP2-256", "cd1efb47643f2794413dd79ef24397c175032780", "open_clip_model.safetensors"),
        "7cdccf256ee0e4a9908c365f8e1c88d5db171980a3350c214f5221d50f8d9927",
        "open_clip_model.safetensors",
    ),
    "siglip2_b16": Weight(
        _hf("timm/ViT-B-16-SigLIP2", "eee10eff6dd8cabae2d7f379d4e8cfcd352030aa", "open_clip_model.safetensors"),
        "d0a51069d2fa6c95b371b3bffd2a2c765c1815004798ee99f075290dbca73041",
        "open_clip_model.safetensors",
    ),
    "siglip2_l16_256": Weight(
        _hf("timm/ViT-L-16-SigLIP2-256", "da9426945c7c5acbd3afd0c158c8bb9cfd4d8cc0", "open_clip_model.safetensors"),
        "cc0aca8f4ed217d87d61302f0d9cbe634a9987c485ea8fe35d5fb5ce339042d0",
        "open_clip_model.safetensors",
    ),
    "siglip2_so400m14": Weight(
        _hf("timm/ViT-SO400M-14-SigLIP2", "f9e2bfdc4807cd0fbadf67301e45193d6f330c20", "open_clip_model.safetensors"),
        "bd5884118e72b5cc24c37cff23b8d202e2c3dac723b8a150901b022785235626",
        "open_clip_model.safetensors",
    ),
    # kornia's verifier models (verify.py, accel.py), from the kornia Hugging Face repos at their pinned commits
    "disk_depth": Weight(
        _hf("kornia/disk", "485603ef6deccd8f64cbba964e469307fcfe7b0a", "depth-save.pth"),
        "9c2ee4ded238892dfa51569941372601e35e4a74aa6f84ea80053d2ab1c07abe",
        "depth-save.pth",
    ),
    "aliked_n16": Weight(
        _hf("kornia/aliked", "0e6209632e05e1f4e30908b63997870124985e9b", "aliked-n16.pth"),
        "5be8704840ed662d9d8c561bf7279c222092674e7eb05fd0feab94899e9d82f2",
        "aliked-n16.pth",
    ),
    "lightglue_disk": Weight(
        _hf("kornia/lightglue", "68c04837a6fe52a082beb1fecded7438a99c8496", "disk_lightglue.pth"),
        "b5b21d47ea24f2c5e501aec9c91b9716e4c8c3429a4dc1e615c133c4c9378335",
        "disk_lightglue.pth",
    ),
    "lightglue_aliked": Weight(
        _hf("kornia/lightglue", "68c04837a6fe52a082beb1fecded7438a99c8496", "aliked_lightglue.pth"),
        "d975e965b105311a6143194852297dff4f02aea5cc2e10cecfed966ca0e22503",
        "aliked_lightglue.pth",
    ),
    "lightglue_sift": Weight(
        _hf("kornia/lightglue", "68c04837a6fe52a082beb1fecded7438a99c8496", "sift_lightglue.pth"),
        "5b52b8d9982d43532dc042606b346bb9594c9f5a4bd6f64362c63866287b4ac0",
        "sift_lightglue.pth",
    ),
    # SIFT1M, the ANN benchmark's corpus (eval/ann/run.py): no upstream commit, so the digest is the one recorded here
    "sift1m": Weight(
        "ftp://ftp.irisa.fr/local/texmex/corpus/sift.tar.gz",
        "92f1270c5e3a0cb46b89983e72b0511e4df065c31a9fa0276d8c9b1fca5bc81a",
        "sift.tar.gz",
    ),
}

# The open_clip (architecture, pretrained tag) pairs the eval loads, by their pinned weight.
OPEN_CLIP: dict[tuple[str, str], str] = {
    ("ViT-B-32", "laion2b_s34b_b79k"): "clip_b32_laion2b",
    ("ViT-B-32-SigLIP2-256", "webli"): "siglip2_b32_256",
    ("ViT-B-16-SigLIP2", "webli"): "siglip2_b16",
    ("ViT-L-16-SigLIP2-256", "webli"): "siglip2_l16_256",
    ("ViT-SO400M-14-SigLIP2", "webli"): "siglip2_so400m14",
}

# The kornia loaders' cache names: kornia loads `depth-save.pth` etc. from torch's hub cache by file name.
KORNIA = {"disk_depth", "aliked_n16", "lightglue_disk", "lightglue_aliked", "lightglue_sift"}


def _digest(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(CHUNK), b""):
            h.update(chunk)
    return h.hexdigest()


def dest_of(name: str) -> Path:
    return WEIGHTS_DIR / name / SPECS[name].file


def fetch_verified(name: str) -> Path:
    """The local path of pinned weight `name`, downloaded if it is not there yet. Stops the run when the bytes don't match
    the pinned digest: the file is deleted, so the next run downloads it again."""
    spec = SPECS[name]
    dest = dest_of(name)
    if dest.exists() and _digest(dest) == spec.sha256:
        return dest
    dest.parent.mkdir(parents=True, exist_ok=True)
    partial = dest.with_suffix(dest.suffix + ".partial")
    print(f"weights: fetching {name} from {spec.url}", file=sys.stderr)
    with urllib.request.urlopen(spec.url, timeout=60) as response, partial.open("wb") as out:  # noqa: S310 (pinned URLs)
        shutil.copyfileobj(response, out, CHUNK)
    digest = _digest(partial)
    if digest != spec.sha256:
        partial.unlink()
        sys.exit(f"weights: {name}: SHA-256 {digest} does not match the pinned {spec.sha256}; nothing was loaded")
    partial.replace(dest)
    return dest


def open_clip_path(arch: str, tag: str) -> Path:
    """The verified local checkpoint for open_clip's (architecture, pretrained tag)."""
    return fetch_verified(OPEN_CLIP[(arch, tag)])


def torch_hub_checkpoints() -> Path:
    """torch's hub checkpoint folder, resolved as torch does (TORCH_HOME, then XDG_CACHE_HOME, then ~/.cache)."""
    if os.environ.get("TORCH_HOME"):
        return Path(os.environ["TORCH_HOME"]) / "hub" / "checkpoints"
    if os.environ.get("XDG_CACHE_HOME"):
        return Path(os.environ["XDG_CACHE_HOME"]) / "torch" / "hub" / "checkpoints"
    return Path.home() / ".cache" / "torch" / "hub" / "checkpoints"


def install_torch_hub(names: list[str]) -> None:
    """Put the verified kornia weights where kornia's loaders look, so they load them and make no request. The file name
    is the one kornia's URL ends in, which is what torch's cache is keyed by."""
    folder = torch_hub_checkpoints()
    folder.mkdir(parents=True, exist_ok=True)
    for name in names:
        if name not in KORNIA:
            raise KeyError(f"{name} is not a kornia weight")
        source = fetch_verified(name)
        target = folder / SPECS[name].file
        if not target.exists() or _digest(target) != SPECS[name].sha256:
            shutil.copyfile(source, target)
