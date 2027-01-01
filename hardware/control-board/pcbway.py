#!/usr/bin/env python3
"""Files for ordering the board fully assembled, through-hole parts included, from PCBWay or any assembler that buys the
parts by manufacturer number -> fab/:
  pcbway-bom.csv        one line per part, with manufacturer and number
  pcbway-centroid.csv   where each part sits: mm from the board's corner, seen from the top
The Gerbers are fab.py's control-gerbers.zip. How to order: fab/ORDER.md. Run: python3 pcbway.py (needs KiCad 10)"""
import csv
import os
import re

import design
import fab
import order

# What the other lists leave to the builder, or name with a remark.
PART = {"J1": ("Sullins", "PREC006SAAN-RC"), "C17168": ("UNI-ROYAL", "0402WGF0000TCE")}
NOTE = {
    "J1": "Any 1x6 pin header, 2.54 mm, straight",
    "L1": "Or any shielded 10 uH, 6 x 6 mm, at least 2 A saturation current",
    "SW3": "No substitutes: the case's button needs this plunger's length",
    "U3": "Bottom-terminated, 0.5 mm pitch",
    "U5": "Thermal pad: paste it",
}


def natural(ref):
    return re.match(r"[A-Z]+", ref).group(), int(re.search(r"\d+", ref).group())


def main():
    parts = {r: p for r, p in design.all_parts().items() if not p["dnp"] and not r.startswith(("TP", "JP", "H"))}
    lines = {}
    for ref in sorted(parts, key=natural):
        p = parts[ref]
        mfr, mpn = PART.get(ref) or PART.get(p["lcsc"]) or order.MFR[p["lcsc"]]
        lines.setdefault((mfr, re.sub(r" \(.*\)$", "", mpn)), []).append(ref)  # "(SOT-89)" is a remark, not the number
    with open(os.path.join(fab.OUT, "pcbway-bom.csv"), "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["Item #", "Ref Des", "Qty", "Manufacturer", "Mfg Part #", "Description / Value", "Package/Footprint", "Type", "Your Instructions / Notes"])
        for i, ((mfr, mpn), refs) in enumerate(lines.items(), 1):
            p = parts[refs[0]]
            w.writerow([i, ",".join(refs), len(refs), mfr, mpn, p["value"], p["footprint"].split(":")[1],
                        "thru-hole" if refs[0] in fab.HAND else "SMD", NOTE.get(refs[0], "")])
    pos = os.path.join(fab.OUT, "pos.csv")
    fab.run("pcb", "export", "pos", "--format", "csv", "--units", "mm", "--side", "both", "--use-drill-file-origin", "--exclude-dnp", "-o", pos, fab.PCB)
    with open(pos) as f:
        rows = {r["Ref"]: r for r in csv.DictReader(f)}
    os.remove(pos)
    with open(os.path.join(fab.OUT, "pcbway-centroid.csv"), "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["Designator", "Mid X (mm)", "Mid Y (mm)", "Rotation", "Layer"])
        for ref in sorted(parts, key=natural):
            r = rows[ref]
            w.writerow([ref, f'{float(r["PosX"]):.3f}', f'{float(r["PosY"]):.3f}', f'{float(r["Rot"]) % 360:.0f}', r["Side"].capitalize()])
    print("wrote", len(lines), "BOM lines,", len(parts), "parts placed")


if __name__ == "__main__":
    main()
