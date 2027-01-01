#!/usr/bin/env python3
"""Generate control.kicad_sch from design.py: one sheet with a titled box for each block of the board (BLOCKS), every pin
connected by a net label at its end (unused pins get a no-connect flag). Run: python3 gen_sch.py
Then check with: kicad-cli sch erc control.kicad_sch"""
import os
import re
import uuid

import design

HERE = os.path.dirname(os.path.abspath(__file__))
KICAD_SYM = "/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols"
LIBS = {"Espressif": os.path.join(HERE, "lib/Espressif.kicad_sym"), "Control": os.path.join(HERE, "lib/Control.kicad_sym")}
NS = uuid.UUID("6b1d0f4e-6d0c-4c1e-9a77-0c8a2f1e5b10")  # stable uuids: same input, same file


def uid(*parts):
    return str(uuid.uuid5(NS, "/".join(map(str, parts))))


def lib_path(lib):
    return LIBS.get(lib) or os.path.join(KICAD_SYM, lib + ".kicad_sym")


def sexpr_block(text, start):
    depth = 0
    for k in range(start, len(text)):
        if text[k] == "(":
            depth += 1
        elif text[k] == ")":
            depth -= 1
            if depth == 0:
                return text[start:k + 1]
    raise ValueError("unbalanced")


_cache = {}


def symbol_def(lib_id):
    """(block text renamed to lib_id, [(pin number, x, y, angle)]) with `extends` resolved."""
    if lib_id in _cache:
        return _cache[lib_id]
    lib, name = lib_id.split(":")
    text = open(lib_path(lib)).read()
    i = text.find(f'(symbol "{name}"')
    if i < 0:
        raise KeyError(lib_id)
    blk = sexpr_block(text, i)
    ext = re.search(r'\(extends "([^"]+)"\)', blk)
    if ext:  # take the parent's graphics and pins, keep this symbol's properties
        parent = sexpr_block(text, text.find(f'(symbol "{ext.group(1)}"'))
        props = re.findall(r'\(property "[^"]+".*?\n\t\t\)', blk, re.S)
        body = parent[parent.find("\n"):]
        body = re.sub(r'\(property "[^"]+".*?\n\t\t\)', "", body, flags=re.S)
        body = body.replace(f'(symbol "{ext.group(1)}_', f'(symbol "{name}_')
        blk = f'(symbol "{name}"\n\t\t' + "\n\t\t".join(props) + body
    blk = blk.replace(f'(symbol "{name}"', f'(symbol "{lib_id}"', 1)
    pins = [(m.group(4), float(m.group(1)), float(m.group(2)), int(float(m.group(3))))
            for m in re.finditer(r'\(pin \w+ \w+\s*\(at ([-\d.]+) ([-\d.]+) ([-\d.]+)\).*?\(number "([^"]+)"', blk, re.S)]
    _cache[lib_id] = (blk, pins)
    return _cache[lib_id]


# The sheet, A3: title -> (left, top, right, bottom) in mm, and each part's place measured from the box's left top corner.
BLOCKS = {
    "12 V input": ((12, 12, 96, 82), {"J7": (22, 22), "TP1": (70, 26), "D1": (44, 26), "D2": (22, 50), "C1": (48, 50)}),
    "3.3 V supply": ((98, 12, 262, 82), {
        "U4": (54, 24), "C4": (14, 24), "C5": (14, 54), "C6": (88, 24), "L1": (106, 24), "R1": (36, 54), "C7": (54, 54),
        "R2": (70, 54), "C8": (88, 54), "C9": (106, 54), "TP2": (130, 26), "TP3": (146, 26)}),
    "12 V sense": ((264, 12, 312, 82), {"R3": (12, 24), "R4": (12, 54), "C10": (30, 54)}),
    "Status light": ((314, 12, 408, 82), {"U6": (28, 24), "D3": (66, 24), "C26": (10, 54), "C27": (30, 54), "R27": (50, 54), "R28": (68, 54)}),
    "Motor driver": ((12, 84, 212, 166), {
        "U5": (48, 38), "J6": (102, 26), "C3": (122, 24), "C11": (142, 24), "C12": (166, 24), "TP4": (184, 26),
        "R10": (92, 60), "R11": (108, 60), "R12": (124, 60), "R13": (140, 60), "R7": (154, 60), "R8": (168, 60),
        "R9": (180, 60), "C13": (190, 60)}),
    "ESP32-C5: door logic, motor control and Wi-Fi": ((214, 84, 408, 166), {
        "U1": (52, 46), "C16": (100, 24), "C17": (116, 24), "R20": (132, 24), "C18": (148, 24), "R21": (166, 24),
        "SW1": (116, 58), "SW2": (156, 58)}),
    "ESP32-H2: Matter over Thread": ((12, 168, 150, 248), {
        "U2": (48, 47), "C19": (96, 24), "C20": (112, 24), "R22": (92, 56), "C21": (104, 56), "R23": (116, 56), "R24": (128, 56)}),
    "Motor encoder": ((152, 168, 236, 248), {"J5": (24, 22), "R14": (48, 24), "R15": (64, 24), "R16": (14, 56), "R17": (32, 56), "C14": (50, 56), "C15": (66, 56)}),
    "Thermal sensor": ((238, 168, 300, 248), {"J2": (26, 22), "R18": (16, 56), "R19": (36, 56)}),
    "Accelerometer": ((302, 168, 408, 248), {"U3": (30, 36), "C22": (66, 24), "C23": (82, 24), "C24": (66, 56)}),
    "Door button": ((12, 250, 116, 284), {"SW3": (26, 18), "R25": (60, 18), "C25": (82, 18)}),
    "Programming": ((118, 250, 216, 284), {"J1": (28, 18), "JP1": (70, 18)}),
    "Case posts": ((218, 250, 270, 284), {"H1": (8, 20), "H2": (20, 20), "H3": (32, 20), "H4": (44, 20)}),
}
GRID = 1.27


def prop(name, value, x, y, hide=False, angle=0, left=False):
    just = "\n\t\t\t\t(justify left)" if left else ""
    h = "\n\t\t\t\t(hide yes)" if hide else ""
    return (f'\t\t(property "{name}" "{value}"\n\t\t\t(at {x:.2f} {y:.2f} {angle})\n\t\t\t(effects\n\t\t\t\t(font (size 1.27 1.27)){just}{h}\n'
            f'\t\t\t)\n\t\t)')


def main():
    parts = design.all_parts()
    root = uid("root")
    used = sorted({p["symbol"] for p in parts.values()} | {"power:PWR_FLAG"})
    out = ['(kicad_sch\n\t(version 20250114)\n\t(generator "wayzn-control-gen")\n\t(generator_version "10.0")',
           f'\t(uuid "{root}")\n\t(paper "A3")',
           '\t(title_block\n\t\t(title "wayzn-afterlife control board (WYP-BC-100 replacement)")\n\t\t(comment 1 "Generated by gen_sch.py from design.py: edit design.py, not this file")\n\t)',
           "\t(lib_symbols"]
    for lid in used:
        out.append("\t\t" + symbol_def(lid)[0].replace("\n", "\n\t"))
    out.append("\t)")

    slots = {}
    for title, ((x0, y0, x1, y1), places) in BLOCKS.items():
        out.append(f'\t(rectangle\n\t\t(start {x0} {y0})\n\t\t(end {x1} {y1})\n\t\t(stroke\n\t\t\t(width 0.2)\n\t\t\t(type solid)\n\t\t)\n'
                   f'\t\t(fill\n\t\t\t(type none)\n\t\t)\n\t\t(uuid "{uid("box", title)}")\n\t)')
        out.append(f'\t(text "{title}"\n\t\t(exclude_from_sim no)\n\t\t(at {x0 + 2} {y0 + 3.5} 0)\n\t\t(effects\n\t\t\t(font (size 2.2 2.2) (bold yes))\n'
                   f'\t\t\t(justify left)\n\t\t)\n\t\t(uuid "{uid("title", title)}")\n\t)')
        for ref, (x, y) in places.items():
            slots[ref] = (round((x0 + x) / GRID) * GRID, round((y0 + y) / GRID) * GRID)
    assert set(slots) == set(parts), f"BLOCKS and design.py differ: {set(slots) ^ set(parts)}"
    order = list(slots)
    labels = []
    for ref in order:
        p = parts[ref]
        blk, pins = symbol_def(p["symbol"])
        X, Y = slots[ref]
        if len(pins) == 2 and pins[0][1] == pins[1][1] == 0:  # upright: names beside it
            names = (X + 2.54, Y - 1.27), (X + 2.54, Y + 1.27)
        else:  # names above it
            top, left = Y - max([py for _, _, py, _ in pins] or [0]), X + min([px for _, px, _, _ in pins] or [-5.08]) + 2.54
            up = [len(p["pins"].get(n) or "") for n, _, _, ang in pins if ang == 270]  # net names standing on the top pins
            top -= max(up) + 1.27 if up else 1.27 if p["symbol"].startswith(("Regulator", "Connector_")) else 0
            names = (left, top - 5.08), (left, top - 2.54)
        inst = [f'\t(symbol\n\t\t(lib_id "{p["symbol"]}")\n\t\t(at {X:.2f} {Y:.2f} 0)\n\t\t(unit 1)',
                "\t\t(exclude_from_sim no)\n\t\t(in_bom " + ("no" if p["dnp"] else "yes") + ")\n\t\t(on_board yes)" + ("\n\t\t(dnp yes)" if p["dnp"] else "\n\t\t(dnp no)"),
                f'\t\t(uuid "{uid("sym", ref)}")',
                prop("Reference", ref, *names[0], left=True), prop("Value", p["value"], *names[1], left=True),
                prop("Footprint", p["footprint"], X, Y, hide=True), prop("Datasheet", "", X, Y, hide=True),
                prop("Description", p["notes"].replace('"', "'"), X, Y, hide=True),
                prop("LCSC", p["lcsc"], X, Y, hide=True)]
        seen = set()
        for num, px, py, ang in pins:
            if num in seen:
                continue
            seen.add(num)
            inst.append(f'\t\t(pin "{num}"\n\t\t\t(uuid "{uid("pin", ref, num)}")\n\t\t)')
        inst.append(f'\t\t(instances\n\t\t\t(project "control"\n\t\t\t\t(path "/{root}"\n\t\t\t\t\t(reference "{ref}")\n'
                    f'\t\t\t\t\t(unit 1)\n\t\t\t\t)\n\t\t\t)\n\t\t)\n\t)')
        out.append("\n".join(inst))
        for num, px, py, ang in pins:  # stacked pins (several GND with one number) share one point
            cx, cy = round(X + px, 2), round(Y - py, 2)
            if (cx, cy) in labels:
                continue
            labels.append((cx, cy))
            net = p["pins"].get(num, None)
            if net is None:
                out.append(f'\t(no_connect\n\t\t(at {cx:.2f} {cy:.2f})\n\t\t(uuid "{uid("nc", ref, num, cx, cy)}")\n\t)')
                continue
            la = (ang + 180) % 360
            just = {0: "left", 180: "right", 90: "left", 270: "right"}[la]
            out.append(f'\t(label "{net}"\n\t\t(at {cx:.2f} {cy:.2f} {la})\n\t\t(effects\n\t\t\t(font (size 1.0 1.0))\n'
                       f'\t\t\t(justify {just} bottom)\n\t\t)\n\t\t(uuid "{uid("lbl", ref, num, cx, cy)}")\n\t)')
    # PWR_FLAGs: the supply comes in on connectors (passive pins), so mark the rails as driven.
    _, fpins = symbol_def("power:PWR_FLAG")
    for i, net in enumerate([design.V, design.G, design.VM]):
        X, Y = round((278 + 10 * i) / GRID) * GRID, round(272 / GRID) * GRID
        ref = f"#FLG0{i + 1}"
        out.append(f'\t(symbol\n\t\t(lib_id "power:PWR_FLAG")\n\t\t(at {X:.2f} {Y:.2f} 0)\n\t\t(unit 1)\n'
                   f'\t\t(exclude_from_sim no)\n\t\t(in_bom yes)\n\t\t(on_board yes)\n\t\t(dnp no)\n\t\t(uuid "{uid("flag", net)}")\n'
                   + prop("Reference", ref, X, Y - 5, hide=True) + "\n" + prop("Value", "PWR_FLAG", X, Y + 3.81, hide=True) + "\n"
                   + prop("Footprint", "", X, Y, hide=True) + "\n" + prop("Datasheet", "", X, Y, hide=True) + "\n"
                   + f'\t\t(pin "1"\n\t\t\t(uuid "{uid("flagpin", net)}")\n\t\t)\n'
                   + f'\t\t(instances\n\t\t\t(project "control"\n\t\t\t\t(path "/{root}"\n\t\t\t\t\t(reference "{ref}")\n'
                   f'\t\t\t\t\t(unit 1)\n\t\t\t\t)\n\t\t\t)\n\t\t)\n\t)')
        num, px, py, ang = fpins[0]
        cx, cy = X + px, Y - py
        out.append(f'\t(label "{net}"\n\t\t(at {cx:.2f} {cy:.2f} 270)\n\t\t(effects\n\t\t\t(font (size 1.0 1.0))\n'
                   f'\t\t\t(justify right bottom)\n\t\t)\n\t\t(uuid "{uid("flaglbl", net)}")\n\t)')
    out.append(f'\t(sheet_instances\n\t\t(path "/"\n\t\t\t(page "1")\n\t\t)\n\t)\n\t(embedded_fonts no)\n)')
    open(os.path.join(HERE, "control.kicad_sch"), "w").write("\n".join(out) + "\n")
    print("wrote control.kicad_sch:", len(parts), "parts")


if __name__ == "__main__":
    main()
