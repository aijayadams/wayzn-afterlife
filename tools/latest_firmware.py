#!/usr/bin/env python3
"""Makes the folder the door page updates from: a release's update files, and latest.json (docs/API.md, "Updates from a web page").

    tools/latest_firmware.py <version> <folder with the release's files> <new folder>
"""
import hashlib
import json
import shutil
import sys
from pathlib import Path

BUILDS = ["esp32-addon", "board-swap-c5"]  # `build` in /api/status
# Until 2026.12.28 the Board swap had two firmwares; the one in Rust called itself this, and is the one that stayed.
BEFORE = {"board-swap-c5-rust": "board-swap-c5"}

version, release, to = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3])
to.mkdir(parents=True, exist_ok=True)
files = {}
for build in BUILDS:
    name = f"wayzn-{build}-{version}-update.bin"
    image = (release / name).read_bytes()
    if image[0] != 0xE9:
        sys.exit(f"{name} is no firmware")
    shutil.copy(release / name, to / name)
    files[build] = {"name": name, "size": len(image), "md5": hashlib.md5(image).hexdigest()}
files |= {old: files[now] for old, now in BEFORE.items()}
(to / "latest.json").write_text(json.dumps({"version": version, "files": files}, indent=1) + "\n")
print((to / "latest.json").read_text())
