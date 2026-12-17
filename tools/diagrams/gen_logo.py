"""Generate the logo, docs/images/logo.svg and logo-dark.svg: a sliding dog door with a paw print and a halo,
on no background. Two files because the door's frame has to contrast with the page: navy on a light page,
near-white on a dark one.

Usage: python3 tools/diagrams/gen_logo.py docs/images/
"""
import os
import sys

OUT = sys.argv[1] if len(sys.argv) > 1 else "."
GOLD, NAVY, GLASS, PALE = "#f4c542", "#1e3a5f", "#2c5282", "#e8eef6"


def logo(frame, panel_edge):
    toes = "".join(f'<ellipse cx="{x}" cy="{y}" rx="10" ry="14" fill="{GOLD}"/>'
                   for x, y in ((283, 294), (303, 279), (326, 279), (347, 294)))
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="126 72 260 376" width="260" height="376">
<title>Wayzn Afterlife: a sliding dog door with a paw print and a halo</title>
<ellipse cx="256" cy="104" rx="85" ry="21" fill="none" stroke="{GOLD}" stroke-width="9"/>
<rect x="152" y="156" width="208" height="278" rx="12" fill="{GLASS}" stroke="{frame}" stroke-width="12"/>
<rect x="166" y="170" width="96" height="250" rx="8" fill="{PALE}" stroke="{panel_edge}" stroke-width="2"/>
<rect x="244" y="270" width="6" height="50" rx="2" fill="{NAVY}"/>
<ellipse cx="314" cy="337" rx="30" ry="25" fill="{GOLD}"/>{toes}
</svg>
'''


for name, frame, edge in (("logo.svg", NAVY, NAVY), ("logo-dark.svg", PALE, PALE)):
    with open(os.path.join(OUT, name), "w") as f:
        f.write(logo(frame, edge))
print("ok")
