#!/usr/bin/env python3
"""Builds the browser's encryption (firmware/control-rs/setup-page) and puts it where it is needed ready-made:
the door page (tools/door-app/index.html) and the C++ firmware (firmware/noise/page.h, with the setup page's script).
The Rust firmware builds its own. Run it after a change there; needs Rust with the wasm32-unknown-unknown target.
"""
import base64
import re
import subprocess
from pathlib import Path

root = Path(__file__).resolve().parent.parent
rust = root / "firmware/control-rs"
subprocess.run(["cargo", "build", "--locked", "--release", "--target", "wasm32-unknown-unknown"],
               cwd=rust / "setup-page", check=True)
module = (rust / "setup-page/target/wasm32-unknown-unknown/release/setup_page.wasm").read_bytes()
text = base64.b64encode(module).decode()

page = root / "tools/door-app/index.html"
html, n = re.subn(r'const MODULE = "[^"]*";', lambda _: f'const MODULE = "{text}";', page.read_text())
assert n == 1
page.write_text(html)

script = (rust / "logic/src/setup.js").read_text()
assert ')JS"' not in script
(root / "firmware/noise/page.h").write_text(
    "// Made by tools/page_module.py: the setup page's script and its encryption (WebAssembly, in base64).\n#pragma once\n"
    f'static const char kPageModule[] PROGMEM = "{text}";\n'
    f'static const char kPageScript[] PROGMEM = R"JS({script})JS";\n')
print(f"{len(module)} bytes")
