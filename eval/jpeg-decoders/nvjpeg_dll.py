"""The nvJPEG library that torchvision ships (nvjpeg64_13.dll), loaded through ctypes, and its version.

gpu.py and nvjpeg.py measure this DLL: torchvision's decode_jpeg runs on it, and nvjpeg.py calls it directly. The nvidia-nvjpeg
wheel and nvImageCodec load their own copy, which nvimgcodec_bench.py measures; this module is not that one. Both scripts
print the version this module reads, so every figure records which library made it.

Importing this module imports torch and torchvision (their folders hold the DLL). Declarations are from nvjpeg.h 13.2.
"""

import ctypes as C
import os
from pathlib import Path

import torch
import torchvision


class NvjpegImage(C.Structure):  # nvjpegImage_t
    _fields_ = [("channel", C.c_void_p * 4), ("pitch", C.c_size_t * 4)]


def load_nvjpeg():
    """The torchvision nvJPEG DLL with every function the scripts call declared (argument and result types)."""
    tv = Path(torchvision.__file__).parent
    os.add_dll_directory(str(Path(torch.__file__).parent / "lib"))  # cudart64_13.dll
    os.add_dll_directory(str(tv))
    lib = C.CDLL(str(tv / "nvjpeg64_13.dll"))
    v = C.c_void_p
    sigs = {
        "nvjpegCreateEx": [C.c_int, v, v, C.c_uint, C.POINTER(v)],
        "nvjpegDestroy": [v],
        "nvjpegJpegStateCreate": [v, C.POINTER(v)],
        "nvjpegJpegStateDestroy": [v],
        "nvjpegDecodeBatchedInitialize": [v, v, C.c_int, C.c_int, C.c_int],
        "nvjpegDecodeBatched": [v, v, C.POINTER(v), C.POINTER(C.c_size_t), C.POINTER(NvjpegImage), v],
        "nvjpegDecoderCreate": [v, C.c_int, C.POINTER(v)],
        "nvjpegDecoderDestroy": [v],
        "nvjpegDecoderStateCreate": [v, v, C.POINTER(v)],
        "nvjpegDecoderJpegSupported": [v, v, v, C.POINTER(C.c_int)],
        "nvjpegBufferPinnedCreate": [v, v, C.POINTER(v)],
        "nvjpegBufferPinnedDestroy": [v],
        "nvjpegBufferDeviceCreate": [v, v, C.POINTER(v)],
        "nvjpegBufferDeviceDestroy": [v],
        "nvjpegStateAttachPinnedBuffer": [v, v],
        "nvjpegStateAttachDeviceBuffer": [v, v],
        "nvjpegJpegStreamCreate": [v, C.POINTER(v)],
        "nvjpegJpegStreamDestroy": [v],
        "nvjpegJpegStreamParse": [v, v, C.c_size_t, C.c_int, C.c_int, v],
        "nvjpegDecodeParamsCreate": [v, C.POINTER(v)],
        "nvjpegDecodeParamsDestroy": [v],
        "nvjpegDecodeParamsSetOutputFormat": [v, C.c_int],
        "nvjpegDecodeJpegHost": [v, v, v, v, v],
        "nvjpegDecodeJpegTransferToDevice": [v, v, v, v, v],
        "nvjpegDecodeJpegDevice": [v, v, v, C.POINTER(NvjpegImage), v],
        "nvjpegGetProperty": [C.c_int, C.POINTER(C.c_int)],
    }
    for name, args in sigs.items():
        fn = getattr(lib, name)
        fn.argtypes, fn.restype = args, C.c_int
    return lib


def ok(status, what):
    if status != 0:
        raise RuntimeError(f"{what}: returned an error (code {status})")


def nvjpeg_version(lib) -> str:
    """The version of a loaded nvJPEG library, as MAJOR.MINOR.PATCH (nvjpegGetProperty)."""
    parts = []
    for prop in range(3):  # MAJOR_VERSION, MINOR_VERSION, PATCH_LEVEL
        val = C.c_int()
        ok(lib.nvjpegGetProperty(prop, C.byref(val)), "nvjpegGetProperty")
        parts.append(str(val.value))
    return ".".join(parts)
