#!/usr/bin/env python3
"""Hand-assembly guide for the control board -> out/schematic-and-assembly.pdf: the schematic, then the top side
(overview with every reference and pin 1 marked, close-ups of the three areas), a placement checklist in placement
order, and one board view per checklist line with its parts highlighted (paste one line at a time).
Two steps (the board is read with KiCad's Python; Chrome prints the SVG pages):
  <KiCad python> assembly.py dump   -> out/assembly.json
  python3 assembly.py               -> out/schematic-and-assembly.pdf (needs Google Chrome and poppler's pdfunite)
build.sh runs both."""
import html
import json
import os
import subprocess
import sys
from collections import OrderedDict

HERE = os.path.dirname(os.path.abspath(__file__))
JS = os.path.join(HERE, "out/assembly.json")
HTML = os.path.join(HERE, "out/assembly.html")
PDF = os.path.join(HERE, "out/schematic-and-assembly.pdf")
KC = "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli"
CHROME = os.environ.get("CHROME", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")
PW, PH = 279.4, 215.9  # US Letter landscape, mm


def dump():
    import pcbnew
    b = pcbnew.LoadBoard(os.path.join(HERE, "control.kicad_pcb"))
    T = pcbnew.ToMM

    def polys(sps):
        return [[[T(o.CPoint(j).x), T(o.CPoint(j).y)] for j in range(o.PointCount())]
                for o in (sps.Outline(i) for i in range(sps.OutlineCount()))]

    def outline(item, layer, err):
        s = pcbnew.SHAPE_POLY_SET()
        item.TransformShapeToPolygon(s, layer, 0, pcbnew.FromMM(err), pcbnew.ERROR_INSIDE)
        return polys(s)

    fps = []
    for f in b.GetFootprints():
        pads = [{"num": p.GetNumber(), "x": T(p.GetPosition().x), "y": T(p.GetPosition().y),
                 "th": p.GetAttribute() == pcbnew.PAD_ATTRIB_PTH, "npth": p.GetAttribute() == pcbnew.PAD_ATTRIB_NPTH,
                 "drill": T(p.GetDrillSize().x),
                 "poly": outline(p, pcbnew.F_Cu if p.IsOnLayer(pcbnew.F_Cu) else pcbnew.B_Cu, 0.02)}
                for p in f.Pads()]
        fab = [{"layer": g.GetLayerName(), "poly": outline(g, g.GetLayer(), 0.05)}
               for g in f.GraphicalItems()
               if g.GetLayer() in (pcbnew.F_Fab, pcbnew.F_SilkS) and isinstance(g, pcbnew.PCB_SHAPE)]
        fps.append({"ref": f.GetReference(), "value": f.GetValue(), "fp": str(f.GetFPID().GetLibItemName()),
                    "x": T(f.GetPosition().x), "y": T(f.GetPosition().y), "dnp": f.IsDNP(), "pads": pads,
                    "fab": fab, "court": polys(f.GetCourtyard(pcbnew.F_CrtYd))})
    edge, silk = [], []
    for d in b.GetDrawings():
        if d.GetLayer() == pcbnew.Edge_Cuts:
            edge += outline(d, d.GetLayer(), 0.02)
        elif d.GetLayer() == pcbnew.F_SilkS:
            silk += outline(d, d.GetLayer(), 0.05)
    bb = b.GetBoardEdgesBoundingBox()
    json.dump({"fps": fps, "edge": edge, "silk": silk,
               "bbox": [T(bb.GetX()), T(bb.GetY()), T(bb.GetWidth()), T(bb.GetHeight())]}, open(JS, "w"))
    print("wrote", JS)


def pdf():
    """out/assembly.html -> PDF (headless Chrome), then the schematic in front of it."""
    sch = os.path.join(HERE, "out/schematic.pdf")
    asm = os.path.join(HERE, "out/assembly-pages.pdf")
    subprocess.run([KC, "sch", "export", "pdf", "-o", sch, os.path.join(HERE, "control.kicad_sch")], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    subprocess.run([CHROME, "--headless", "--disable-gpu", "--no-pdf-header-footer", "--print-to-pdf=" + asm,
                    "file://" + HTML], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    subprocess.run(["pdfunite", sch, asm, PDF], check=True)
    for f in (sch, asm, HTML):
        os.remove(f)
    print("wrote", PDF)


if __name__ == "__main__" and sys.argv[1:] == ["dump"]:
    dump()
    sys.exit()

sys.path.insert(0, HERE)
import design  # noqa: E402

D = json.load(open(JS))
PARTS = design.all_parts()
FPS = {f["ref"]: f for f in D["fps"]}
X0, Y0, W, H = D["bbox"]
X1, Y1 = X0 + W, Y0 + H

POL = {
    "C1": "Pad 1 (marked) = + (VM). The can's stripe is −: stripe AWAY from the marked pad.",
    "D1": "Pad 1 (marked) = cathode: the band goes on the marked pad.",
    "D2": "Pad 1 (marked) = cathode: the band goes on the marked pad.",
    "D3": "Pin 1 (marked, DOUT, unused) = the part's notched/marked corner.",
    "U1": "Pin 1 (●) and module outline as drawn; castellations on the pads, flush with the outline.",
    "U2": "Rotated 180° from U1: pin 1 (●) as drawn; check before reflow.",
    "U3": "Pin 1 dot on the marked pad. 0.5 mm-pitch LGA: place by eye under magnification.",
    "U4": "Pin 1 (dot / bevel) on the marked pad.",
    "U5": "Pin 1 dimple on the marked pad; thermal pad gets paste.",
    "U6": "SOT-89: big tab is pin 2 (VM); pin 1 marked.",
    "J2": "SMD JST PH: mounting tabs and pin 1 as drawn.",
    "J5": "SMD JST PH: mounting tabs and pin 1 as drawn.",
}
HAND = ["J6", "J7", "SW3", "J1"]
NOT_PARTS = {"H1", "H2", "H3", "H4", "TP1", "TP2", "TP3", "TP4", "JP1"}


def T(x, y):
    """Board mm -> drawing mm, board rotated 90° (a rotation, not a mirror): board top (J6/J7 end) at left."""
    return (y - Y0), (X1 - x)


# ------------------------------------------------------------------ groups, in placement order
def key(ref):
    return (ref.rstrip("0123456789"), int(ref[len(ref.rstrip("0123456789")):] or 0))


smt = [r for r, f in FPS.items() if r not in NOT_PARTS and r not in HAND and not f["dnp"]]
groups = OrderedDict()
for r in sorted(smt, key=key):
    p = PARTS[r]
    k = (p["lcsc"] or p["value"], FPS[r]["fp"])
    groups.setdefault(k, []).append(r)

SIZE = {"LGA-12": 0, "HTSSOP": 1, "SOT-23": 2, "SOT-89": 3, "C_0402": 10, "R_0402": 11, "C_0603": 20,
        "C_0805": 30, "C_1206": 40, "D_SMA": 50, "D_SMB": 51, "LED_WS2812": 55, "L_Sunlord": 60,
        "CP_Elec": 65, "SW_Push": 70, "JST_PH": 75, "ESP32-H2": 90, "ESP32-C5": 91}


def rank(k):
    for s, v in SIZE.items():
        if k[1].startswith(s):
            return v
    return 80


order = sorted(groups.items(), key=lambda kv: (rank(kv[0]), key(kv[1][0])))
lines = [dict(value=" / ".join(OrderedDict.fromkeys(PARTS[r]["value"] for r in v)), fp=k[1], refs=v,
              step="Hotplate") for k, v in order]
for r in HAND:
    lines.append(dict(value=PARTS[r]["value"] if r in PARTS else FPS[r]["value"], fp=FPS[r]["fp"], refs=[r],
                      step="Iron, after reflow"))
for i, ln in enumerate(lines, 1):
    ln["n"] = i
    ln["lcsc"] = PARTS[ln["refs"][0]]["lcsc"] if ln["refs"][0] in PARTS else ""


json.dump([{"value": ln["value"], "refs": ln["refs"], "how": ln["step"], "note": next((POL[r] for r in ln["refs"] if r in POL), "")}
           for ln in lines], open(os.path.join(HERE, "out/steps.json"), "w"), indent=0)  # for the website's guide


# ------------------------------------------------------------------ drawing
def path(poly, ox, oy, s):
    out = []
    for ring in poly:
        pts = [T(x, y) for x, y in ring]
        out.append("M" + " L".join(f"{ox + a * s:.2f},{oy + b * s:.2f}" for a, b in pts) + " Z")
    return " ".join(out)


CLIP = [0]


def board_svg(ox, oy, s, hl=(), label="hl", region=None, dim_others=True):
    """region: (y_from, y_to) in board mm to clip; label: 'hl' labels highlighted refs, 'all' labels all."""
    g = []
    CLIP[0] += 1
    cid = f"clip{CLIP[0]}"
    if region:
        a, b = region
        g.append(f'<clipPath id="{cid}"><rect x="{ox + (a - Y0) * s:.2f}" y="{oy - 1:.2f}" '
                 f'width="{(b - a) * s:.2f}" height="{W * s + 2:.2f}"/></clipPath><g clip-path="url(#{cid})">')
    else:
        g.append("<g>")
    for e in D["edge"]:
        g.append(f'<path d="{path([e], ox, oy, s)}" fill="#1f5135" stroke="#0b2a1a" stroke-width="0.2"/>')
    for e in D["silk"]:
        g.append(f'<path d="{path([e], ox, oy, s)}" fill="#94aa9b"/>')
    hl = set(hl)
    for r, f in FPS.items():
        on = r in hl
        if on and f["court"]:
            g.append(f'<path d="{path(f["court"], ox, oy, s)}" fill="#8f8f3b" stroke="#ffb000" stroke-width="0.35"/>')
        for fb in f["fab"]:
            # solid colours, pre-blended over the board green: transparency makes Chrome's PDF ~10x bigger
            col = ("#f9fbf9" if on else "#678a75") if fb["layer"] == "F.SilkS" else ("#93b59f" if on else "#4a7a5b")
            g.append(f'<path d="{path(fb["poly"], ox, oy, s)}" fill="{col}"/>')
        for p in f["pads"]:
            if p["npth"]:
                col = "#0b2a1a"
            elif on:
                col = "#e0302a"
            else:
                col = "#c9a24a" if not (hl and dim_others) else "#8d8a74"
            if f["dnp"]:
                col = "#666"
            g.append(f'<path d="{path(p["poly"], ox, oy, s)}" fill="{col}"/>')
            if p["th"] or p["npth"]:
                cx, cy = T(p["x"], p["y"])
                g.append(f'<circle cx="{ox + cx * s:.2f}" cy="{oy + cy * s:.2f}" r="{p["drill"] / 2 * s:.2f}" '
                         f'fill="#0b2a1a"/>')
        # pin 1 marker on polarised / multi-pin parts
        pin1 = [p for p in f["pads"] if p["num"] == "1"]
        polar = r in POL or (len([p for p in f["pads"] if p["num"]]) > 2 and r[0] in "UDJ")
        if pin1 and polar and (on or label == "all"):
            cx, cy = T(pin1[0]["x"], pin1[0]["y"])
            rr = max(0.35, 0.25 * s)
            g.append(f'<circle cx="{ox + cx * s:.2f}" cy="{oy + cy * s:.2f}" r="{rr:.2f}" fill="#111" '
                     f'stroke="#fff" stroke-width="{rr * 0.35:.2f}"/>')
    # labels
    for r, f in FPS.items():
        if (label == "all" and r not in NOT_PARTS) or r in hl:
            cx, cy = T(f["x"], f["y"])
            if r in hl and label != "all":
                pts = [T(x, y) for ring in (f["court"] or [p["poly"][0] for p in f["pads"]]) for x, y in ring]
                xs = [a for a, _ in pts]; ys = [b for _, b in pts]
                rad = max(max(xs) - min(xs), max(ys) - min(ys)) * s / 2 + 2.2
                mx, my = (max(xs) + min(xs)) / 2, (max(ys) + min(ys)) / 2
                g.append(f'<circle cx="{ox + mx * s:.2f}" cy="{oy + my * s:.2f}" r="{rad:.2f}" fill="none" '
                         f'stroke="#e0302a" stroke-width="0.5"/>')
                cx, cy = mx, (my * s - rad - 2.0) / s
            fs = 2.6 if r in hl else min(2.2, max(1.3, 0.55 * s))
            big = r in hl or label == "all"
            txt = r + (" ×" if f["dnp"] else "")
            col = "#000" if r in hl else "#fff"
            bg = "#ffd23f" if r in hl else "#0b2a1a"
            if big:
                wbox = fs * 0.62 * len(txt) + 0.8
                g.append(f'<rect x="{ox + cx * s - wbox / 2:.2f}" y="{oy + cy * s - fs * 0.55:.2f}" '
                         f'width="{wbox:.2f}" height="{fs * 1.1:.2f}" rx="0.4" fill="{bg}"/>')
                g.append(f'<text x="{ox + cx * s:.2f}" y="{oy + cy * s + fs * 0.36:.2f}" font-size="{fs:.2f}" '
                         f'text-anchor="middle" fill="{col}" font-weight="700">{html.escape(txt)}</text>')
    g.append("</g>")
    return "\n".join(g)


def page(body):
    return (f'<div class="pg"><svg xmlns="http://www.w3.org/2000/svg" width="{PW}mm" height="{PH}mm" '
            f'viewBox="0 0 {PW} {PH}" font-family="Helvetica, Arial, sans-serif">{body}</svg></div>')


def text(x, y, s, fs=3.2, w="400", col="#111", anchor="start"):
    return (f'<text x="{x:.2f}" y="{y:.2f}" font-size="{fs}" font-weight="{w}" fill="{col}" '
            f'text-anchor="{anchor}">{html.escape(s)}</text>')


def header(title, sub=""):
    return (text(12, 14, title, 6, "700") + (text(12, 20.5, sub, 3.2, "400", "#444") if sub else "") +
            text(PW - 12, 14, "wayzn-afterlife control board v1 · top side · assembly", 3, "400", "#666", "end"))


def orient_note(y):
    return text(12, y, "Board drawn rotated 90°, top side up (not mirrored). Left = J6/J7 (motor, 12 V) end; "
                       "right = J2/J5 (sensor, encoder) end. ● = pin 1 / pad 1.", 2.8, "400", "#444")


pages = []

# ---- 1. overview
s = (PW - 24) / H
oy = 30
ov = header("Assembly overview",
            f"{sum(len(l['refs']) for l in lines if l['step'] == 'Hotplate')} SMD parts on the hotplate, "
            f"{len(HAND)} through-hole by iron afterwards. Nothing on the bottom side.")
ov += board_svg(12, oy, s, label="all")
y = oy + W * s + 8
ov += orient_note(y)
y += 7
ov += text(12, y, "Polarity and orientation checks", 4, "700")
y += 5.5
for r in ["C1", "D1", "D2", "D3", "U3", "U4", "U5", "U6", "U1", "U2", "J2", "J5"]:
    ov += text(14, y, f"{r}  ({PARTS[r]['value']})", 2.9, "700") + text(62, y, POL[r], 2.9)
    y += 4.3
y += 2
ov += text(12, y, "Do not fit: R28 (0 Ω, LED-from-3V3 fallback; drawn grey ×). JP1 stays open (solder only for a "
                  "bench flash). H1–H4 are holes, TP1–TP4 are test pads: no parts.", 2.9, "400", "#a00")
pages.append(page(ov))

# ---- 2-3. region zooms with every ref
regions = [("Power and motor end", (Y0, 80.5)), ("Modules and buttons", (80.5, 152.5)),
           ("Sensor end", (152.5, Y1))]
for name, (a, b) in regions:
    s = min((PW - 24) / (b - a), (PH - 60) / W)
    body = header(f"Detail: {name}", f"Board y {a - Y0:.0f}–{b - Y0:.0f} mm from the motor end, "
                                     f"{s:.1f}× scale. Every reference shown.")
    body += board_svg(12 - (a - Y0) * s, 30, s, label="all", region=(a, b))
    body += orient_note(30 + W * s + 8)
    pages.append(page(body))

# ---- checklist
rows_per = 24
chunks = [lines[i:i + rows_per] for i in range(0, len(lines), rows_per)]
for ci, chunk in enumerate(chunks):
    body = header("Placement checklist" + (f" ({ci + 1}/{len(chunks)})" if len(chunks) > 1 else ""),
                  "In placement order: fine-pitch ICs first, then small to large; modules last. Tick as placed.")
    cols = [(12, "✓"), (20, "#"), (28, "Qty"), (38, "Value"), (78, "Footprint"), (150, "References"),
            (230, "LCSC"), (250, "Step")]
    y = 30
    for x, c in cols:
        body += text(x, y, c, 3, "700")
    body += f'<line x1="12" y1="{y + 1.5}" x2="{PW - 12}" y2="{y + 1.5}" stroke="#333" stroke-width="0.3"/>'
    y += 6
    for ln in chunk:
        refs = ", ".join(ln["refs"])
        rl = [refs]
        if len(refs) > 44:
            cut = refs.rfind(", ", 0, 44)
            rl = [refs[:cut + 1], refs[cut + 2:]]
        rh = 6 + 3.6 * (len(rl) - 1)
        if ln["n"] % 2:
            body += f'<rect x="11" y="{y - 4.2}" width="{PW - 22}" height="{rh}" fill="#f1f3f1"/>'
        body += f'<rect x="12.5" y="{y - 3}" width="3.5" height="3.5" fill="none" stroke="#333" stroke-width="0.3"/>'
        fp = ln["fp"].split("_P")[0] if len(ln["fp"]) > 34 else ln["fp"]
        for x, v in [(20, str(ln["n"])), (28, str(len(ln["refs"]))), (38, ln["value"]), (78, fp),
                     (150, rl[0]), (230, ln["lcsc"]), (250, ln["step"])]:
            body += text(x, y, v, 2.8, "700" if x == 38 else "400")
        for k2, extra in enumerate(rl[1:], 1):
            body += text(150, y + 3.6 * k2, extra, 2.8)
        y += rh
    pages.append(page(body))

# ---- one board view per line, two per page
s = (PW - 24) / H
slot_h = (PH - 20) / 2
for i in range(0, len(lines), 2):
    body = text(PW - 12, 9, "wayzn-afterlife control board v1 · top side · placement", 2.6, "400", "#666", "end")
    for j, ln in enumerate(lines[i:i + 2]):
        top = 10 + j * slot_h
        refs = ln["refs"]
        body += text(12, top + 6, f"{ln['n']}.  {ln['value']}", 5.5, "700")
        body += text(12 + 6.2 * 0.6 * (len(str(ln['n'])) + len(ln["value"]) + 3) + 6, top + 6,
                     f"× {len(refs)}   ·   {ln['fp']}   ·   {ln['lcsc'] or '—'}   ·   {ln['step']}", 3, "400",
                     "#444")
        body += text(12, top + 11.5, ", ".join(refs), 3.2, "700", "#b01d18")
        notes = [POL[r] for r in refs if r in POL]
        if notes:
            body += text(12, top + 16, notes[0], 2.9, "400", "#000")
        body += board_svg(12, top + 19, s, hl=refs)
    pages.append(page(body))

htmldoc = f"""<!doctype html><html><head><meta charset="utf-8"><style>
@page {{ size: 279.4mm 215.9mm; margin: 0 }}
html, body {{ margin: 0; padding: 0 }}
.pg {{ width: 279.4mm; height: 215.9mm; page-break-after: always; overflow: hidden }}
.pg:last-child {{ page-break-after: auto }}
svg {{ display: block }}
</style></head><body>{''.join(pages)}</body></html>"""
open(HTML, "w").write(htmldoc)
print(len(pages) + 1, "pages;", len(lines), "checklist lines")
pdf()
