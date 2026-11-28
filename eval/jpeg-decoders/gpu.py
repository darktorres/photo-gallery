"""nvJPEG (torchvision.io.decode_jpeg on CUDA) against CPU decoders on Windows.

Run with the eval venv (torch with CUDA): python eval/jpeg-decoders/gpu.py FILE...

- GPU: batches of the same file (1 to 64, capped by the decoded size), per-image time with the pixels left on
  the GPU and with them copied back to the host (what CPU code after the decode needs), and the process's CPU
  time per image: nvJPEG's hybrid backend does the Huffman decoding on the CPU.
- CPU references in the same process: Pillow (libjpeg-turbo, as the app decodes) and pyvips (libvips), one
  thread, full size and with DCT scaling at the denominator `analyze` uses (1/2, 1/4, 1/8).
- Output: nvJPEG against Pillow, mean absolute difference per channel value and PSNR.
"""

import io
import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # eval/: common's analysis rule
os.environ["VIPS_CONCURRENCY"] = "1"  # before pyvips loads libvips

import env
import numpy as np
import pyvips
import torch
from nvjpeg_dll import load_nvjpeg, nvjpeg_version
from PIL import Image
from timing import blocking_sync, max_batch, timed_s
from torchvision.io import ImageReadMode, decode_jpeg

from common import analysis_denom
from device import cuda_device
from stdio import use_utf8_output

pyvips.cache_set_max(0)  # otherwise decoding the same buffer again is a cache hit


def pillow(data, d=1):
    im = Image.open(io.BytesIO(data))
    if d > 1:
        w, h = im.size
        # Request the floor: Pillow picks the largest DCT scale that still gives at least the requested size, so this
        # keeps 1/d. The decoded size is the ceiling, ceil(w/d) (3840x2151 at d=4 is 960x538); a ceiling request can
        # pick a larger scale for a side that isn't a multiple of d.
        im.draft("RGB", (w // d, h // d))
        if im.size != (-(-w // d), -(-h // d)):
            raise RuntimeError(f"draft gave {im.size} for {w}x{h} at 1/{d}, expected {(-(-w // d), -(-h // d))}")
    im.load()
    return im


def vips(data, d=1):
    return pyvips.Image.new_from_buffer(data, "", access="sequential", shrink=d).write_to_memory()


def main():
    use_utf8_output()
    blocking_sync()
    cuda_device()
    vips_version = ".".join(str(pyvips.version(i)) for i in range(3))
    # The nvJPEG that decode_jpeg runs on is torchvision's DLL, which nvjpeg.py also loads; its version is stamped here.
    nvjpeg = nvjpeg_version(load_nvjpeg())
    print(f"{torch.cuda.get_device_name()}, libvips {vips_version}, nvJPEG {nvjpeg} (torchvision's DLL)")
    print(env.line())
    for path in sys.argv[1:]:
        data = Path(path).read_bytes()
        name = Path(path).stem
        im = pillow(data)
        w, h = im.size
        d = analysis_denom(w, h)
        ref = np.asarray(im.convert("RGB"), dtype=np.int16)
        cpu_tensor = torch.frombuffer(bytearray(data), dtype=torch.uint8)

        out = decode_jpeg(cpu_tensor, mode=ImageReadMode.RGB, device="cuda")
        torch.cuda.synchronize()
        gpu = out.permute(1, 2, 0).cpu().numpy().astype(np.int16)
        diff = np.abs(gpu - ref)
        mse = float((diff.astype(np.float64) ** 2).mean())
        psnr = float("inf") if mse == 0 else 10 * np.log10(255**2 / mse)

        print(f"\n{name}: {w}x{h} ({w * h / 1e6:.1f} MP), {len(data) / 1e3:.0f} KB")
        print(f"  nvJPEG vs Pillow: mean {diff.mean():.3f}, max {diff.max()}, {psnr:.1f} dB")
        for label, fn in [
            ("Pillow full", lambda data=data: pillow(data)),
            (f"Pillow 1/{d}", lambda data=data, d=d: pillow(data, d)),
            ("libvips full", lambda data=data: vips(data)),
            (f"libvips 1/{d}", lambda data=data, d=d: vips(data, d)),
        ]:
            wall, cpu = timed_s(fn)
            print(f"  {label:<22} {wall * 1e3:8.2f} ms/image   CPU {cpu * 1e3:7.2f} ms/image")

        cap = max_batch(w, h)
        for batch in [b for b in (1, 8, 32, 64) if b <= cap] or [1]:
            items = [cpu_tensor] * batch

            def on_gpu(items=items):
                decode_jpeg(items, mode=ImageReadMode.RGB, device="cuda")
                torch.cuda.synchronize()

            def to_host(items=items):
                outs = decode_jpeg(items, mode=ImageReadMode.RGB, device="cuda")
                for o in outs:
                    o.cpu()
                torch.cuda.synchronize()

            for label, fn in (("on GPU", on_gpu), ("to host", to_host)):
                wall, cpu = timed_s(fn, batch)
                rate = f"{1 / wall:7.0f} images/s"
                print(f"  nvJPEG batch {batch:>2} {label:<8} {wall * 1e3:8.2f} ms/image   CPU {cpu * 1e3:7.2f} ms/image   {rate}")
            torch.cuda.empty_cache()


if __name__ == "__main__":
    main()
