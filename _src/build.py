#!/usr/bin/env python3
"""Build the GitHub Pages site for the wayzn-afterlife control board.

Usage: python3 _src/build.py <path to a wayzn-afterlife checkout>

Reads the board's own sources (nothing here is hand-copied):
  hardware/control-board/design.py          parts, values, LCSC numbers, notes, pin -> net
  hardware/control-board/out/assembly.json  board geometry (KiCad dump: `<KiCad python> assembly.py dump`)
  hardware/control-board/fab/order-bom.csv  manufacturer and MPN
  hardware/control-board/out/steps.json     the order to place the parts in, from assembly.py
  hardware/control-board/gen_sch.py         where each block is on the schematic
  docs/*.svg                                the drawings of the "Under the hood" page
and copies the renders, PDFs and fab files. The pages themselves are hand-written. Needs poppler's pdftocairo.
"""
import csv
import importlib.util
import json
import os
import shutil
import subprocess
import sys

SITE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def rnd(polys):
    return [[[round(x, 3), round(y, 3)] for x, y in ring] for ring in polys]


def main(repo):
    cb = os.path.join(repo, "hardware/control-board")
    spec = importlib.util.spec_from_file_location("design", os.path.join(cb, "design.py"))
    design = importlib.util.module_from_spec(spec)
    sys.path.insert(0, cb)
    spec.loader.exec_module(design)
    parts = design.all_parts()

    mpn = {}
    with open(os.path.join(cb, "fab/order-bom.csv")) as f:
        for row in csv.DictReader(f):
            for ref in row["Refs"].split(","):
                mpn[ref.strip()] = {"mfr": row.get("Manufacturer") or "", "mpn": row.get("MPN") or ""}

    geo = json.load(open(os.path.join(cb, "out/assembly.json")))
    fps = []
    for f in geo["fps"]:
        p = parts.get(f["ref"], {})
        pins = p.get("pins", {})
        fps.append({
            "ref": f["ref"], "value": f["value"], "fp": f["fp"], "dnp": f["dnp"],
            "x": round(f["x"], 3), "y": round(f["y"], 3),
            "lcsc": p.get("lcsc") or "", "notes": p.get("notes") or "",
            **mpn.get(f["ref"], {"mfr": "", "mpn": ""}),
            "pads": [{"n": pd["num"], "net": pins.get(pd["num"]) or "", "th": pd["th"], "npth": pd["npth"],
                      "poly": rnd(pd["poly"])} for pd in f["pads"]],
            "fab": [rnd(s["poly"]) for s in f["fab"]],
            "court": rnd(f["court"]),
        })
    import gen_sch
    with open(os.path.join(cb, "out/steps.json")) as f:
        steps = json.load(f)
    out = {"steps": steps, "blocks": {title: box for title, (box, _) in gen_sch.BLOCKS.items()}, "bbox": geo["bbox"], "edge": rnd(geo["edge"]), "silk": rnd(geo["silk"]), "fps": fps}
    os.makedirs(os.path.join(SITE, "data"), exist_ok=True)
    with open(os.path.join(SITE, "data/board.json"), "w") as f:
        json.dump(out, f, separators=(",", ":"))

    copies = {
        "out/render-top.png": "img/render-top.png",
        "out/render-bottom.png": "img/render-bottom.png",
        "out/plan.png": "img/plan.png",
        "out/overlay-scan.jpg": "img/overlay-scan.jpg",
        "out/schematic-and-assembly.pdf": "files/schematic-and-assembly.pdf",
        "out/fit-check-1to1.pdf": "files/fit-check-1to1.pdf",
        "fab/control-gerbers.zip": "files/control-gerbers.zip",
        "fab/order-bom.csv": "files/order-bom.csv",
        "fab/control-bom.csv": "files/control-bom.csv",
        "fab/control-cpl.csv": "files/control-cpl.csv",
        "fab/pcbway-bom.csv": "files/pcbway-bom.csv",
        "fab/pcbway-centroid.csv": "files/pcbway-centroid.csv",
        **{f"../../docs/{n}.svg": f"tech/{n}.svg" for n in ("before-after", "presence", "left-behind-heat", "wiring", "control-paths", "encryption-steps", "encryption-handshake")},
        "../../docs/images/bringup/01-bare-board-power-end.jpg": "img/built-1-bare.jpg",
        "../../docs/images/bringup/05-board-1-populated.jpg": "img/built-2-placed.jpg",
        "../../docs/images/bringup/07-board-1-assembled.jpg": "img/built-3-done.jpg",
    }
    for src, dst in copies.items():
        os.makedirs(os.path.dirname(os.path.join(SITE, dst)), exist_ok=True)
        shutil.copyfile(os.path.join(cb, src), os.path.join(SITE, dst))
    shutil.copyfile(os.path.join(repo, "docs/images/control-board-render.png"), os.path.join(SITE, "img/render-both.png"))
    subprocess.run(["pdftocairo", "-svg", "-f", "1", "-l", "1", os.path.join(cb, "out/schematic-and-assembly.pdf"), os.path.join(SITE, "img/schematic.svg")], check=True)
    print(f"{len(fps)} footprints, {sum(len(f['pads']) for f in fps)} pads -> data/board.json")


if __name__ == "__main__":
    main(os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else "."))
