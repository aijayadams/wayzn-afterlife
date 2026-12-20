"""Generate the diagrams, each with a dark twin (name-dark.svg): docs/before-after.svg (original -> ESP32 Add-on or Board swap), docs/presence.svg,
docs/left-behind-heat.svg (the residue rule), docs/bringup-status.svg (our control board, block by block) and
docs/control-paths.svg (Board swap: Matter over Thread and Wi-Fi with the integration).

Usage: python3 tools/diagrams/gen_overview.py docs/
"""
import colorsys
import math
import os
import re
import sys

OUT = sys.argv[1] if len(sys.argv) > 1 else "."
FONT = 'font-family="Helvetica, Arial, sans-serif"'


DARK_BG = "#0d1117"  # GitHub's dark page


def dark(col):
    """A colour for the dark twin: same hue, lightness flipped, pale fills less saturated. White is the page."""
    if col.lower() == "#ffffff":
        return DARK_BG
    r, g, b = (int(col[i:i + 2], 16) / 255 for i in (1, 3, 5))
    h, l, s = colorsys.rgb_to_hls(r, g, b)
    if l > 0.8:
        s *= 0.55
    nl = 0.13 + 0.77 * (1 - l)
    r, g, b = colorsys.hls_to_rgb(h, nl, s)
    # Lines and text (not the pale fills) must stand out on the dark page: blues and indigos need more lightness.
    while l <= 0.8 and nl < 0.95 and (_lum(r, g, b) + 0.05) / (_lum(13 / 255, 17 / 255, 23 / 255) + 0.05) < 5.5:
        nl += 0.02
        r, g, b = colorsys.hls_to_rgb(h, nl, s)
    return "#%02x%02x%02x" % (round(r * 255), round(g * 255), round(b * 255))


def _lum(r, g, b):
    """WCAG relative luminance of an sRGB colour (components 0..1)."""
    f = lambda c: c / 12.92 if c <= 0.03928 else ((c + 0.055) / 1.055) ** 2.4
    return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)


def esc(s):
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


class Svg:
    def __init__(self, w, h, title):
        self.w, self.h = w, h
        self.o = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" {FONT}>',
                  f"<title>{esc(title)}</title>"]

    def add(self, s):
        self.o.append(s)

    def rect(self, x, y, w, h, fill, stroke="none", rx=14, sw=2, extra=""):
        self.add(f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{rx}" fill="{fill}" stroke="{stroke}" '
                 f'stroke-width="{sw}" {extra}/>')

    def text(self, x, y, s, size=16, fill="#0f172a", anchor="middle", weight="normal", extra=""):
        self.add(f'<text x="{x}" y="{y}" font-size="{size}" fill="{fill}" text-anchor="{anchor}" '
                 f'font-weight="{weight}" {extra}>{esc(s)}</text>')

    def save(self, name, keep=()):
        """Write name and its dark twin, name-dark.svg (the docs show the one that matches the GitHub theme). The dark one is
        the same drawing with every colour's lightness flipped; colours in `keep` stay (a drawn circuit board)."""
        self.add("</svg>")
        light = "\n".join(self.o)
        with open(os.path.join(OUT, name), "w") as f:
            f.write(light)
        keep = {k.lower() for k in keep}
        with open(os.path.join(OUT, name.replace(".svg", "-dark.svg")), "w") as f:
            f.write(re.sub(r"#[0-9a-fA-F]{6}\b", lambda m: m[0] if m[0].lower() in keep else dark(m[0]), light))




def arrow(svg, x1, y1, x2, y2, col, w=4, dash=None):
    d = f' stroke-dasharray="{dash}"' if dash else ""
    ang = math.atan2(y2 - y1, x2 - x1)
    hx, hy = x2 - 12 * math.cos(ang), y2 - 12 * math.sin(ang)
    svg.add(f'<line x1="{x1}" y1="{y1}" x2="{hx:.1f}" y2="{hy:.1f}" stroke="{col}" stroke-width="{w}"{d} '
            f'stroke-linecap="round"/>')
    a1, a2 = ang + 2.6, ang - 2.6
    svg.add(f'<polygon points="{x2},{y2} {x2 + 14 * math.cos(a1):.1f},{y2 + 14 * math.sin(a1):.1f} '
            f'{x2 + 14 * math.cos(a2):.1f},{y2 + 14 * math.sin(a2):.1f}" fill="{col}"/>')






# Icons are drawn here, not the Matter/Thread/Wi-Fi logos: those are certification marks, and this board isn't
# certified.
TH = ("#eef2ff", "#4f46e5", "#312e81", "#4338ca")   # Thread / Matter lane
WF = ("#e0f2fe", "#0284c7", "#0c4a6e", "#0369a1")   # Wi-Fi lane


def icon_wifi(s, x, y, r, col):
    """Wi-Fi fan: a dot and three arcs opening upwards, centred on (x, y) at the dot."""
    for k in (1, 2, 3):
        rr = r * k / 3
        a = math.radians(45)
        s.add(f'<path d="M {x - rr * math.sin(a):.1f} {y - rr * math.cos(a):.1f} A {rr:.1f} {rr:.1f} 0 0 1 '
              f'{x + rr * math.sin(a):.1f} {y - rr * math.cos(a):.1f}" fill="none" stroke="{col}" '
              f'stroke-width="{max(2.5, r / 9):.1f}" stroke-linecap="round"/>')
    s.add(f'<circle cx="{x}" cy="{y}" r="{max(2.5, r / 9):.1f}" fill="{col}"/>')


def icon_mesh(s, x, y, r, col):
    """A mesh: six nodes on a hexagon around a centre node, all linked."""
    pts = [(x + r * math.cos(math.radians(60 * i - 90)), y + r * math.sin(math.radians(60 * i - 90))) for i in range(6)]
    for i, (px, py) in enumerate(pts):
        qx, qy = pts[(i + 1) % 6]
        s.add(f'<line x1="{px:.1f}" y1="{py:.1f}" x2="{qx:.1f}" y2="{qy:.1f}" stroke="{col}" stroke-width="2" opacity=".55"/>')
        s.add(f'<line x1="{x}" y1="{y}" x2="{px:.1f}" y2="{py:.1f}" stroke="{col}" stroke-width="2" opacity=".55"/>')
    for px, py in pts:
        s.add(f'<circle cx="{px:.1f}" cy="{py:.1f}" r="{r / 4.2:.1f}" fill="#ffffff" stroke="{col}" stroke-width="2.2"/>')
    s.add(f'<circle cx="{x}" cy="{y}" r="{r / 3.4:.1f}" fill="{col}"/>')


def pill(s, x, y, label, sty, icon=None):
    fill, stroke, col, _ = sty
    w = 7.6 * len(label) + (58 if icon else 30)
    s.rect(x - w / 2, y - 17, w, 34, "#ffffff", stroke, rx=17, sw=2)
    if icon:
        icon(x - w / 2 + 22, y)
    s.text(x - w / 2 + (40 if icon else 15), y + 5, label, 14, col, "start", "bold")


# --------------------------------------------------------------------------------------- original -> A -> B
# One row per layer, one column per stage, so you read across a row to see what happened to that layer. One visual
# grammar: Wayzn's parts grey, ours teal, the door warm; a removed part is no box, just a dashed link and a note.
W, H = 1320, 740
v = Svg(W, H, "Original, ESP32 Add-on and Board swap: what each layer of the door becomes")
v.rect(0, 0, W, H, "#ffffff", rx=0)
STYLE = {
    "wayzn": ("#f1f5f9", "#94a3b8", "#1e293b", "#475569"),
    "ours": ("#ccfbf1", "#0f766e", "#134e4a", "#115e59"),
    "door": ("#fff7ed", "#ea580c", "#9a3412", "#c2410c"),
}
LINK = "#94a3b8"
X0, CW, BW, BH = 190, 370, 260, 54
ROWS = [("ctl", "You control it", 128), ("cloud", "Cloud", 212), ("brain", "Brain", 312),
        ("mcu", "Motor control", 432), ("drv", "Motor driver", 512)]
Y = {k: y for k, _, y in ROWS}
DOOR_Y = 606


def block(cx, y, who, label, sub, w=BW):
    fill, stroke, col, subcol = STYLE[who]
    v.rect(cx - w / 2, y, w, BH, fill, stroke, rx=10, sw=2)
    v.text(cx, y + 23, label, 16, col, weight="bold")
    v.text(cx, y + 42, sub, 12.5, subcol)


def link(cx, y1, y2, removed_note=None):
    if removed_note:
        v.add(f'<line x1="{cx}" y1="{y1}" x2="{cx}" y2="{y2 - 8}" stroke="{LINK}" stroke-width="2" '
              f'stroke-dasharray="3 5" stroke-linecap="round"/>')
        mid = (y1 + y2) / 2
        lines = removed_note.split("\n")
        for i, ln in enumerate(lines):
            v.text(cx + 14, mid + 4 + (i - (len(lines) - 1) / 2) * 16, ln, 12.5, "#64748b", "start",
                   extra='font-style="italic"')
    else:
        v.add(f'<line x1="{cx}" y1="{y1}" x2="{cx}" y2="{y2 - 8}" stroke="{LINK}" stroke-width="2"/>')
    v.add(f'<polygon points="{cx - 5},{y2 - 9} {cx + 5},{y2 - 9} {cx},{y2 - 1}" fill="{LINK}"/>')


cols = [("Original", "Cloud shuts down March 2027", "#dc2626"),
        ("ESP32 Add-on", "Works today", "#047857"),
        ("Board swap", "Works in a door", "#047857")]
# row guides and labels
for key, lab, y in ROWS:
    v.add(f'<line x1="24" y1="{y + BH / 2}" x2="{X0 - 14}" y2="{y + BH / 2}" stroke="#e2e8f0" stroke-width="1"/>')
    v.text(24, y + BH / 2 - 6, lab, 13, "#64748b", "start", "bold")
v.text(24, DOOR_Y + BH / 2 - 6, "The door", 13, "#64748b", "start", "bold")
for k, (title, status, scol) in enumerate(cols):
    cx = X0 + k * CW + CW / 2
    v.text(cx, 52, title, 26, "#0f172a", weight="bold")
    pw = 16 + 8.2 * len(status)
    v.rect(cx - pw / 2, 66, pw, 28, "#ffffff", scol, rx=14, sw=2)
    v.text(cx, 85, status, 13.5, scol, weight="bold")
    if k:
        v.add(f'<line x1="{X0 + k * CW}" y1="112" x2="{X0 + k * CW}" y2="{DOOR_Y - 18}" stroke="#e2e8f0" '
              f'stroke-width="1.5"/>')
        v.text(X0 + k * CW, 62, "→" if k == 1 else "or", 28 if k == 1 else 20, "#94a3b8", weight="bold")
    # the board each stage runs on: a frame around brain, motor control and driver
    who = "ours" if k == 2 else "wayzn"
    fx, fy, fw, fh = cx - BW / 2 - 18, Y["brain"] - 30, BW + 36, Y["drv"] + BH + 14 - (Y["brain"] - 30)
    if k == 1:  # the ESP32 is a board of its own, wired to Wayzn's
        v.rect(fx, fy, fw, BH + 40, "none", STYLE["ours"][1], rx=14, sw=1.5, extra='stroke-dasharray="5 4"')
        v.text(fx + 12, fy + 18, "ESP32 dev board", 12, STYLE["ours"][3], "start", "bold")
        fy, fh = Y["mcu"] - 34, Y["drv"] + BH + 14 - (Y["mcu"] - 34)
        v.text(cx + 14, fy + 18, "imp module held off", 12, "#64748b", "start", extra='font-style="italic"')
    v.rect(fx, fy, fw, fh, "none", STYLE[who][1], rx=14, sw=1.5, extra='stroke-dasharray="5 4"')
    v.text(fx + 12, fy + 18, "our control board" if k == 2 else "Wayzn's control board", 12, STYLE[who][3],
           "start", "bold")
    # rows
    if k == 0:
        block(cx, Y["ctl"], "wayzn", "Wayzn app", "on your phone")
        link(cx, Y["ctl"] + BH, Y["cloud"])
        block(cx - 66, Y["cloud"], "wayzn", "Wayzn cloud", "accounts, app", w=126)
        block(cx + 66, Y["cloud"], "wayzn", "Electric Imp", "device cloud", w=126)
        link(cx, Y["cloud"] + BH, Y["brain"])
        block(cx, Y["brain"], "wayzn", "imp module", "the cloud-connected brain")
    else:
        # no cloud: the door's local interfaces sit where the cloud was
        py = Y["cloud"] + BH / 2
        if k == 1:
            block(cx, Y["ctl"], "ours", "Your home automation", "e.g. Home Assistant, local API")
            link(cx, Y["ctl"] + BH, Y["brain"], " ")
            pill(v, cx, py, "Wi-Fi", WF, lambda x, y: icon_wifi(v, x, y + 7, 15, WF[1]))
            v.text(cx + 60, py + 4, "local, no cloud", 12.5, "#64748b", "start", extra='font-style="italic"')
        else:
            block(cx, Y["ctl"], "ours", "Your home automation", "Matter, or Home Assistant + API")
            link(cx, Y["ctl"] + BH, Y["brain"], " ")
            pill(v, cx - 55, py, "Thread", TH, lambda x, y: icon_mesh(v, x, y, 9, TH[1]))
            pill(v, cx + 55, py, "Wi-Fi", WF, lambda x, y: icon_wifi(v, x, y + 7, 15, WF[1]))
            v.text(cx + 112, py - 4, "local,", 12.5, "#64748b", "start", extra='font-style="italic"')
            v.text(cx + 112, py + 12, "no cloud", 12.5, "#64748b", "start", extra='font-style="italic"')
        block(cx, Y["brain"], "ours", "ESP32 brain" if k == 1 else "ESP32-C5",
              "wired on, takes over from the imp" if k == 1 else "+ H2 radio for Thread")
    if k < 2:
        link(cx, Y["brain"] + BH, Y["mcu"])
        block(cx, Y["mcu"], "wayzn", "STM32", "Wayzn's motor controller")
        link(cx, Y["mcu"] + BH, Y["drv"])
        block(cx, Y["drv"], "wayzn", "DRV8828", "Wayzn's motor driver")
    else:
        link(cx, Y["brain"] + BH, Y["drv"], "no STM32:\nthe C5 does it")
        block(cx, Y["drv"], "ours", "DRV8876", "motor driver, 1.1 A cap")
    link(cx, Y["drv"] + BH, DOOR_Y)
# the door: one block under all three stages
fill, stroke, col, subcol = STYLE["door"]
v.rect(X0 + 20, DOOR_Y, 3 * CW - 40, BH, fill, stroke, rx=10, sw=2)
v.text(X0 + 1.5 * CW, DOOR_Y + 23, "The door itself, kept either way", 16, col, weight="bold")
v.text(X0 + 1.5 * CW, DOOR_Y + 42, "motor · encoder · 8×8 thermal sensor · case", 12.5, subcol)
# legend
lx = X0 + 20
for who, lab in (("wayzn", "Wayzn's part"), ("ours", "ours (open)"), ("door", "the door, unchanged")):
    v.rect(lx, 690, 22, 18, STYLE[who][0], STYLE[who][1], rx=4, sw=2)
    v.text(lx + 30, 704, lab, 13, "#334155", "start")
    lx += 30 + 7.2 * len(lab) + 40
v.add(f'<line x1="{lx}" y1="699" x2="{lx + 22}" y2="699" stroke="{LINK}" stroke-width="2" stroke-dasharray="3 5"/>')
v.text(lx + 30, 704, "removed", 13, "#334155", "start")
v.save("before-after.svg")

# --------------------------------------------------------------------------------------- presence
p = Svg(1200, 470, "How the door sees your dog")
p.rect(0, 0, 1200, 470, "#ffffff", rx=0)
p.text(600, 44, "How the door sees your dog", 26, "#0f172a", weight="bold")
p.text(600, 70, "A tiny 8×8 thermal camera watches the doorway 10 times a second. Every pixel learns its own "
       "background and noise, so a dog stands out even when it only warms a pixel or two.", 14, "#475569")

# heatmap
gx, gy, cs = 60, 110, 34
p.text(gx + 4 * cs, gy - 14, "what the sensor sees", 14, "#334155", weight="bold")
for r in range(8):
    for c in range(8):
        heat = 0.9 * math.exp(-((r - 4.6) ** 2 / 3.2 + (c - 1.8) ** 2 / 1.6))
        heat += 0.05 * math.sin(r * 1.7 + c * 2.3) + 0.05
        heat = max(0.0, min(1.0, heat))
        rr = int(30 + 225 * heat)
        gg = int(64 + 120 * heat - 90 * heat * heat)
        bb = int(175 - 150 * heat)
        p.rect(gx + c * cs, gy + r * cs, cs - 3, cs - 3, f"rgb({rr},{max(gg, 20)},{max(bb, 20)})", rx=5)
p.add(f'<rect x="{gx + 0 * cs - 4}" y="{gy + 3 * cs - 4}" width="{4 * cs + 5}" height="{4 * cs + 5}" rx="10" '
      f'fill="none" stroke="#f97316" stroke-width="3" stroke-dasharray="7 5"/>')
p.text(gx + 4 * cs, gy + 8 * cs + 26, "a dog near the door: a few warm pixels", 13, "#9a3412")

arrow(p, 352, 248, 420, 248, "#64748b", 4)

# two levels
p.rect(432, 120, 330, 118, "#ecfdf5", "#10b981", rx=16, sw=2.5)
p.text(597, 154, "Presence", 22, "#047857", weight="bold")
p.text(597, 180, "a dog wants out", 15, "#065f46")
p.text(597, 210, "opens the door in ~0.5 s", 15, "#065f46", weight="bold")
p.rect(432, 262, 330, 138, "#fffbeb", "#f59e0b", rx=16, sw=2.5)
p.text(597, 296, "Occupied", 22, "#b45309", weight="bold")
p.text(597, 322, "anything in the doorway", 15, "#92400e")
p.text(597, 352, "the door never closes on it", 15, "#92400e", weight="bold")
p.text(597, 376, "and a closing door reverses", 15, "#92400e", weight="bold")
p.text(597, 428, "Occupied is the more sensitive of the two: a false alarm only delays", 12, "#64748b")
p.text(597, 444, "a close, so the door errs on the side of the dog.", 12, "#64748b")

# score trace
tx, ty, tw, th = 800, 120, 360, 250
p.rect(tx, ty, tw, th, "#f8fafc", "#e2e8f0", rx=14)
p.text(tx + tw / 2, ty + 26, "warmth score over a dog visit", 14, "#334155", weight="bold")
base = ty + th - 30
lvl_pres, lvl_occ = base - 120, base - 72
p.add(f'<line x1="{tx + 20}" y1="{lvl_pres}" x2="{tx + tw - 20}" y2="{lvl_pres}" stroke="#10b981" '
      f'stroke-width="2" stroke-dasharray="6 5"/>')
p.add(f'<line x1="{tx + 20}" y1="{lvl_occ}" x2="{tx + tw - 20}" y2="{lvl_occ}" stroke="#f59e0b" '
      f'stroke-width="2" stroke-dasharray="6 5"/>')
p.text(tx + tw - 22, lvl_pres - 6, "presence", 12, "#047857", "end", "bold")
p.text(tx + tw - 22, lvl_occ - 6, "occupied", 12, "#b45309", "end", "bold")
pts = []
for i in range(141):
    t = i / 140
    val = 175 * math.exp(-((t - 0.38) / 0.09) ** 2) + 60 * math.exp(-((t - 0.62) / 0.12) ** 2)
    val += 4 * math.sin(i * 1.9) + 3 * math.sin(i * 0.7)
    pts.append((tx + 20 + t * (tw - 40), base - max(val, 0) * 0.82))
p.add('<polyline points="' + " ".join(f"{x:.1f},{y:.1f}" for x, y in pts) +
      '" fill="none" stroke="#ea580c" stroke-width="3" stroke-linejoin="round"/>')
p.add(f'<line x1="{tx + 20}" y1="{base}" x2="{tx + tw - 20}" y2="{base}" stroke="#94a3b8" stroke-width="2"/>')
p.text(tx + 20 + 0.31 * (tw - 40), base + 20, "door opens", 12, "#047857", weight="bold")
p.text(tx + 20 + 0.80 * (tw - 40), base + 20, "clear: may close", 12, "#475569")
p.save("presence.svg")

# --------------------------------------------------------------------------------------- left-behind heat
# The residue rule (firmware/brain/src/presence2.h, docs/DETECTION-RESEARCH.md section 7), drawn for one pixel.
h = Svg(1200, 470, "Heat a dog leaves behind")
h.rect(0, 0, 1200, 470, "#ffffff", rx=0)
h.text(600, 44, "Heat a dog leaves behind", 26, "#0f172a", weight="bold")
h.text(600, 70, "To an 8×8 sensor, the warm patch where a dog lay looks just like a dog lying still. "
       "The difference the door can use is time.", 14, "#475569")


def heat_panel(x0, title, curve, notes, released_at=None, still_from=None):
    w, ht, top = 530, 300, 100
    h.rect(x0, top, w, ht, "#f8fafc", "#e2e8f0", rx=14)
    h.text(x0 + w / 2, top + 28, title, 16, "#334155", weight="bold")
    left, right, base = x0 + 56, x0 + w - 110, top + ht - 46
    ys = lambda v: base - v / 1.6 * (ht - 110)
    xs = lambda t: left + t / 240 * (right - left)
    h.text(x0 + 18, (top + base) / 2, "warmth, °C", 12, "#64748b", extra=f'transform="rotate(-90 {x0 + 18} {(top + base) / 2})"')
    for lvl, col, lab in ((0.6, "#f59e0b", "occupied"), (1.1, "#dc2626", "body level")):
        h.add(f'<line x1="{left}" y1="{ys(lvl):.1f}" x2="{right}" y2="{ys(lvl):.1f}" stroke="{col}" '
              f'stroke-width="2" stroke-dasharray="6 5"/>')
        h.text(right + 8, ys(lvl) + 4, lab, 12, col, "start", "bold")
    if still_from is not None and released_at is not None:
        h.add(f'<rect x="{xs(still_from):.1f}" y="{top + 44}" width="{xs(released_at) - xs(still_from):.1f}" '
              f'height="{base - top - 44}" fill="#e0e7ff" opacity="0.7"/>')
        h.text((xs(still_from) + xs(released_at)) / 2, top + 60, "unchanged for 90 s", 12, "#3730a3", weight="bold")
    seg, cur, last_col = [], None, None
    for i in range(241):
        t = i
        v = curve(t) + 0.025 * math.sin(i * 1.7) + 0.02 * math.sin(i * 0.53)
        col = "#94a3b8" if (released_at is not None and released_at <= t < notes.get("back", 1e9)) else "#ea580c"
        if col != last_col and seg:
            h.add('<polyline points="' + " ".join(f"{a:.1f},{b:.1f}" for a, b in seg) +
                  f'" fill="none" stroke="{last_col}" stroke-width="3" stroke-linejoin="round"'
                  + (' stroke-dasharray="5 4"' if last_col == "#94a3b8" else "") + "/>")
            seg = seg[-1:]
        seg.append((xs(t), ys(max(v, 0))))
        last_col = col
    h.add('<polyline points="' + " ".join(f"{a:.1f},{b:.1f}" for a, b in seg) +
          f'" fill="none" stroke="{last_col}" stroke-width="3" stroke-linejoin="round"/>')
    h.add(f'<line x1="{left}" y1="{base}" x2="{right}" y2="{base}" stroke="#94a3b8" stroke-width="2"/>')
    h.text((left + right) / 2, base + 22, "time, seconds →", 12, "#64748b")
    for t, v, lab, col in notes.get("labels", []):
        h.text(xs(t), ys(v), lab, 12, col, weight="bold")


def patch(t):
    if t < 150:
        return 0.68 - 0.0004 * t
    return 1.35 if t < 205 else 0.68  # a dog steps back onto the spot


heat_panel(40, "The dog has gone: a warm patch on the floor", patch,
           {"back": 150, "labels": [(122, 0.88, "then let go:", "#475569"),
                                     (122, 0.78, "counts for nothing", "#475569"),
                                     (178, 1.52, "dog back: occupied at once", "#ea580c")]},
           released_at=95, still_from=5)


def lying(t):
    return 0.15 + 1.15 * (1 - math.exp(-t / 12)) if t < 30 else 1.30


heat_panel(630, "A dog lying perfectly still", lying,
           {"labels": [(150, 0.95, "reached the body level:", "#b91c1c"),
                       (150, 0.84, "never let go, however still", "#b91c1c")]})
h.text(600, 440, "Set from a day of door recordings labelled against a camera on the doorway: the stillest dog "
       "held ~65 s, so 90 s loses none of them. The recordings are now the detector's test suite.", 13, "#64748b")
h.save("left-behind-heat.svg")

# --------------------------------------------------------------------------------------- bring-up status
# Our control board, blocks placed roughly where they sit (motor/power end left), coloured by bring-up status.
# Keep in step with docs/CONTROL-BOARD-BRINGUP.md.
OK, NEXT = ("#dcfce7", "#16a34a", "#14532d"), ("#fef3c7", "#d97706", "#78350f")
BLOCKS = [  # x, y, w, h (board drawing units), name, detail, status
    (20, 30, 150, 70, "12 V in", "J7, polarity + TVS", OK),
    (20, 110, 150, 70, "Motor out", "J6: runs the real motor", OK),
    (180, 30, 150, 70, "3.3 V supply", "TPS54202 buck", OK),
    (180, 110, 150, 70, "Motor driver", "drives, reads current", OK),
    (340, 30, 120, 70, "Status LED", "WS2812B", OK),
    (340, 110, 120, 70, "Door button", "SW3: starts and stops", OK),
    (470, 30, 210, 150, "ESP32-C5", "Wi-Fi 6 · OTA updates", OK),
    (690, 30, 180, 150, "ESP32-H2", "Thread + Matter test", OK),
    (880, 30, 110, 70, "Programming", "J1 · BOOT · RESET", OK),
    (880, 110, 110, 70, "Accel.", "LIS2DH12", OK),
    (1000, 30, 150, 70, "Thermal sensor", "J2: 8x8 frames read", OK),
    (1000, 110, 150, 70, "Encoder", "J5: counts both ways", OK),
]
b = Svg(1200, 325, "Our control board: what works")
b.rect(0, 0, 1200, 325, "#ffffff", rx=0)
b.text(600, 36, "Our control board: working in a door", 24, "#0f172a", weight="bold")
ox, oy = 15, 60
b.rect(ox, oy, 1170, 210, "#0f5132", "#0b3d26", rx=16, sw=3)
for hx, hy in ((ox + 18, oy + 18), (ox + 1152, oy + 18), (ox + 18, oy + 192), (ox + 1152, oy + 192)):
    b.add(f'<circle cx="{hx}" cy="{hy}" r="9" fill="#ffffff" stroke="#0b3d26" stroke-width="2"/>')
for x, y, w, ht, name, detail, (fill, stroke, col) in BLOCKS:
    b.rect(ox + x, oy + y, w, ht, fill, stroke, rx=10, sw=2.5)
    cy = oy + y + ht / 2
    b.text(ox + x + w / 2, cy - 4, name, 15 if ht < 100 else 20, col, weight="bold")
    b.text(ox + x + w / 2, cy + (16 if ht < 100 else 22), detail, 11 if ht < 100 else 13, col)
lx = 400
for (fill, stroke, col), lab in ((OK, "working"), (NEXT, "not tested yet"),):
    b.rect(lx, 288, 22, 22, fill, stroke, rx=5, sw=2)
    b.text(lx + 30, 305, lab, 14, "#334155", "start")
    lx += 240
b.save("bringup-status.svg", keep=("#0f5132", "#0b3d26") + OK + NEXT)
print("ok")

# --------------------------------------------------------------------------------------- control paths (Board swap)
# Two lanes, one per radio: Matter over Thread (everyday control) and Wi-Fi + the integration (everything).
OURS = STYLE["ours"]


def icon_phone(s, x, y, h, col):
    w = h * 0.55
    s.rect(x - w / 2, y - h / 2, w, h, "#ffffff", col, rx=h / 7, sw=2.4)
    s.add(f'<line x1="{x - w / 6:.1f}" y1="{y - h / 2 + h / 9:.1f}" x2="{x + w / 6:.1f}" y2="{y - h / 2 + h / 9:.1f}" '
          f'stroke="{col}" stroke-width="2.4" stroke-linecap="round"/>')
    s.add(f'<circle cx="{x}" cy="{y + h / 2 - h / 8:.1f}" r="{h / 22:.1f}" fill="{col}"/>')


def icon_house(s, x, y, w, col):
    h = w * 0.8
    s.add(f'<path d="M {x - w / 2:.1f} {y - h * .05:.1f} L {x:.1f} {y - h / 2:.1f} L {x + w / 2:.1f} {y - h * .05:.1f}" '
          f'fill="none" stroke="{col}" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>')
    s.rect(x - w * .36, y - h * .14, w * .72, h * .62, "#ffffff", col, rx=3, sw=2.6)
    s.rect(x - w * .1, y + h * .14, w * .2, h * .34, col, col, rx=2, sw=0)


def icon_chip(s, x, y, w, col):
    s.rect(x - w / 2, y - w / 2, w, w, "#ffffff", col, rx=4, sw=2.4)
    for k in (-1, 0, 1):
        o = k * w / 4
        for x1, y1, x2, y2 in ((x + o, y - w / 2, x + o, y - w / 2 - 6), (x + o, y + w / 2, x + o, y + w / 2 + 6),
                               (x - w / 2, y + o, x - w / 2 - 6, y + o), (x + w / 2, y + o, x + w / 2 + 6, y + o)):
            s.add(f'<line x1="{x1:.1f}" y1="{y1:.1f}" x2="{x2:.1f}" y2="{y2:.1f}" stroke="{col}" stroke-width="2.4" '
                  f'stroke-linecap="round"/>')


def card(s, x, y, w, h, sty, title, sub, icon=None):
    fill, stroke, col, subcol = sty
    s.rect(x, y, w, h, fill, stroke, rx=16, sw=2)
    tx = x + (92 if icon else w / 2)
    anchor = "start" if icon else "middle"
    if icon:
        icon(x + 48, y + h / 2)
    s.text(tx, y + h / 2 - (6 if sub else -6), title, 19, col, anchor, "bold")
    for i, line in enumerate(sub.split("\n") if sub else []):
        s.text(tx, y + h / 2 + 18 + 17 * i, line, 13.5, subcol, anchor)


def chips(s, x, y, items, sty):
    fill, stroke, col, _ = sty
    for it in items:
        w = 7.3 * len(it) + 22
        s.rect(x, y, w, 28, fill, "none", rx=14, sw=0)
        s.text(x + w / 2, y + 19, it, 13, col, weight="bold")
        x += w + 8


c = Svg(1240, 600, "Two ways to control a Board swap door: Matter over Thread, and Wi-Fi with the integration")
c.rect(0, 0, 1240, 600, "#ffffff", rx=0)
# lane labels
c.text(40, 44, "EVERYDAY", 12.5, TH[1], "start", "bold", 'letter-spacing="1.5"')
c.text(40, 64, "Matter over Thread", 22, TH[2], "start", "bold")
c.text(40, 330, "EVERYTHING", 12.5, WF[1], "start", "bold", 'letter-spacing="1.5"')
c.text(40, 350, "Wi-Fi: local API + Home Assistant integration", 22, WF[2], "start", "bold")

# the board, on the right
bx, by, bw, bh = 890, 30, 320, 540
c.rect(bx, by, bw, bh, "#f0fdfa", OURS[1], rx=20, sw=2, extra='stroke-dasharray="6 5"')
c.text(bx + 18, by + 28, "our control board", 13, OURS[2], "start", "bold")
card(c, bx + 24, 110, bw - 48, 104, OURS, "ESP32-H2", "Thread radio", lambda x, y: icon_chip(c, x, y, 34, OURS[1]))
card(c, bx + 24, 380, bw - 48, 118, OURS, "ESP32-C5", "door logic · motor\nWi-Fi radio", lambda x, y: icon_chip(c, x, y, 34, OURS[1]))
arrow(c, bx + bw / 2, 222, bx + bw / 2, 372, OURS[1], 3)
c.text(bx + bw / 2 + 12, 286, "one door logic;", 12.5, OURS[3], "start")
c.text(bx + bw / 2 + 12, 302, "Matter may refuse", 12.5, OURS[3], "start")
c.text(bx + bw / 2 + 12, 318, "an open (error)", 12.5, OURS[3], "start")
c.text(bx + bw / 2 + 12, 340, "Wi-Fi: open is", 12.5, WF[2], "start", "bold")
c.text(bx + bw / 2 + 12, 356, "never refused", 12.5, WF[2], "start", "bold")

# Thread lane
card(c, 40, 100, 300, 124, TH, "Matter controller", "Home Assistant (tested)\nApple, Google Home (in principle)",
     lambda x, y: icon_phone(c, x, y, 46, TH[1]))
card(c, 450, 110, 290, 104, TH, "Border router", "Thread ↔ your network\ne.g. Apple TV, HomePod, Nest",
     lambda x, y: icon_mesh(c, x, y, 22, TH[1]))
arrow(c, 346, 162, 444, 162, TH[1], 3)
arrow(c, 746, 162, bx + 18, 162, TH[1], 3)
pill(c, 395, 162, "Matter", TH)
pill(c, 818, 162, "Thread", TH, lambda x, y: icon_mesh(c, x, y, 9, TH[1]))
chips(c, 40, 244, ["open", "close", "stop", "position, or unknown", "dog in the doorway"], TH)

# Wi-Fi lane
card(c, 40, 388, 300, 124, WF, "Home Assistant", "+ the wayzn integration\nover the local HTTP API",
     lambda x, y: icon_house(c, x, y + 4, 46, WF[1]))
arrow(c, 346, 450, bx + 18, 450, WF[1], 3)
pill(c, 615, 450, "Wi-Fi · local API", WF, lambda x, y: icon_wifi(c, x, y + 7, 15, WF[1]))
chips(c, 40, 532, ["settings", "calibration", "detector levels", "fault detail", "diagnostics", "logs"], WF)
c.save("control-paths.svg")
