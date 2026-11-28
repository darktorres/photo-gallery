"""The compute device of the GPU scripts. A script that needs CUDA gets it here, or stops with one message that names the
script (the README's run-cannot-start policy); none of them falls back to the CPU silently."""

import sys
from pathlib import Path


def cuda_device():
    """The torch CUDA device. Exits with a message naming this script when CUDA is not available."""
    import torch  # imported here, so the torch-free helpers can import this module

    if not torch.cuda.is_available():
        sys.exit(f"{Path(sys.argv[0]).name}: needs a CUDA GPU (torch.cuda.is_available() is False); see eval/README.md, Errors")
    return torch.device("cuda")
