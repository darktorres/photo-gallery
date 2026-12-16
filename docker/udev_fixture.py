"""Writes udev database entries for this machine's disks, for the Linux checks' tests.

The Linux drive probe identifies a disk with no serial number by its udev entry (`/run/udev/data/<major>:<minor>`). The
pg-dev container has no udev, so the tests that read real folders would refuse their disks. This writes one entry per
top-level block device into the folder given, with a GPT disk identity derived from the device number, so each disk has
its own identity. The tests name the folder with PG_TEST_UDEV (tools/linux.py sets it for the checks).

Usage: python3 docker/udev_fixture.py <folder>
"""

import sys
from pathlib import Path


def main(folder: str) -> None:
    out = Path(folder)
    out.mkdir(parents=True, exist_ok=True)
    for block in sorted(Path("/sys/block").iterdir()):
        major, minor = (int(part) for part in (block / "dev").read_text().strip().split(":"))
        # The GUID's last group is the device number: distinct for each device, never all zero.
        guid = f"00000000-0000-0000-0000-{major:04x}{minor:08x}"
        (out / f"b{major}:{minor}").write_text(f"E:ID_PART_TABLE_TYPE=gpt\nE:ID_PART_TABLE_UUID={guid}\n")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: udev_fixture.py <folder>")
    main(sys.argv[1])
