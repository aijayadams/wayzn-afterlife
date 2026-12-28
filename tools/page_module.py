#!/usr/bin/env python3
"""Builds the browser's encryption (firmware/control-rs/setup-page) and puts it where it is needed ready-made:
the door page (tools/door-app/index.html) and the ESP32 Add-on (firmware/noise/page.h, with the setup page's script).
The Board swap's firmware builds its own. Run it after a change there; needs Rust with the wasm32-unknown-unknown target.
With --check it changes nothing, and fails if what is there isn't what it would make.
"""
import base64
import re
import subprocess
import sys
import zlib
from pathlib import Path

root = Path(__file__).resolve().parent.parent
rust = root / "firmware/control-rs"
subprocess.run(["cargo", "build", "--locked", "--release", "--target", "wasm32-unknown-unknown"],
               cwd=rust / "setup-page", check=True)
module = (rust / "setup-page/target/wasm32-unknown-unknown/release/setup_page.wasm").read_bytes()
text = base64.b64encode(module).decode()
script = (rust / "logic/src/setup.js").read_bytes()

if "--check" in sys.argv:
    there = re.search(r'const MODULE = "([^"]*)";', (root / "tools/door-app/index.html").read_text())[1]
    packed = (root / "firmware/noise/page.h").read_text().partition("PROGMEM = {")[2].partition("}")[0]
    unpacked = zlib.decompress(bytes(int(b) for b in packed.replace("\n", "").replace(" ", "").split(",") if b), -15)
    if there != text or unpacked != module + script:
        sys.exit("The door page or firmware/noise/page.h is out of date: run tools/page_module.py")
    sys.exit(print("The door page and the ESP32 Add-on have the module of this source"))

page = root / "tools/door-app/index.html"
html, n = re.subn(r'const MODULE = "[^"]*";', lambda _: f'const MODULE = "{text}";', page.read_text())
assert n == 1
page.write_text(html)

squeeze = zlib.compressobj(9, zlib.DEFLATED, -15)
small = squeeze.compress(module + script) + squeeze.flush()
rows = "\n".join("    " + "".join(f"{b}," for b in small[i : i + 32]) for i in range(0, len(small), 32))
(root / "firmware/noise/page.h").write_text(
    "// Made by tools/page_module.py: the setup page's encryption (WebAssembly), and its script after that. Deflated.\n"
    f"#pragma once\nstatic constexpr size_t PAGE_MODULE = {len(module)}, PAGE_SCRIPT = {len(script)};  // bytes unpacked\n"
    f"static const uint8_t kPage[] PROGMEM = {{\n{rows}\n}};\n")
print(f"{len(module)} bytes, with the script {len(small)} deflated")
