# Ordering: wayzn-afterlife control board v1

Two ways: **have it assembled**, or [assemble it yourself](#assemble-it-yourself).

## Have it assembled

**[Our project on PCBWay](https://www.pcbway.com/project/shareproject/Wayzn_Afterlife_open_replacement_control_board_for_the_Wayzn_dog_door_dfa16dc1.html)**
has the files loaded already: open it and order from there. Any other assembler that buys the parts by manufacturer number can use the
three files below. Every part is in them, also the connectors and the button, so nothing is left to solder. **Nobody has had a board made this way yet**; the
working ones were built by [JLCPCB](https://jlcpcb.com), and assembled by hand. Order a few, and check one on the bench before the rest.

| For another assembler | File |
|---|---|
| Gerber | `control-gerbers.zip` |
| BOM | `pcbway-bom.csv` |
| Centroid (pick and place) | `pcbway-centroid.csv` |

- **On PCBWay's order page, change three settings.** They don't fill themselves in:
  1. **Min track/spacing:** 4/4mil
  2. **Surface finish:** Immersion gold (ENIG)
  3. **Via process:** Plugged vias with solder mask

  Then enter the number of boards in both Quantity boxes. The layer order is optional: `control-F_Cu.gtl`, `control-In1_Cu.g1`,
  `control-In2_Cu.g2`, `control-B_Cu.gbl`.
- **The first price leaves out the parts.** PCBWay adds them when it reviews the order and emails you the list. Check it before you pay.
- **Another assembler:** the [settings below](#pcb-settings). **Assembly:** turnkey (they buy the parts), top side, 64 surface-mount and 4
  through-hole parts.
- **No substitutes for SW3,** the door button: the case needs its plunger length. Ask before any other part is replaced.
- **JP1 stays open,** and R28 isn't fitted. Neither is in the files.
- **Look at the placement they send you** before you approve it: pin 1 of U1 to U6, the LED (D3), and the bands of D1 and D2.
  [Part by part](https://aijayadams.github.io/wayzn-afterlife/board/#assemble).
- **You still need** two antennas (in `order-bom.csv`), a light pipe, and a 3.3 V USB-serial adapter for the
  [first flash](../../../docs/CONTROL-BOARD.md#first-flash).

JLCPCB is a harder fit. Its parts library has three of our parts for its Standard service only (the ESP32-C5, the LED and the accelerometer), and
that service takes boards from 70 x 70 mm; ours is 34 mm wide, so it would need a panel.

## Assemble it yourself


Same plan as the carrier: **bare PCBs + a top stencil** from JLCPCB, **loose parts** from LCSC, the **ESP32
modules** from Mouser/DigiKey, top-side SMD reflowed on the owner's 200 x 200 mm hotplate, through-hole parts by
iron afterwards.

| File | What |
|---|---|
| `order-bom.csv` | **Everything to buy**, quantities for 5 boards with spares (`python3 ../order.py <boards>` for other counts) |
| `control-gerbers.zip` | PCB + stencil files |
| `control-bom-jlc.csv` + `control-cpl-jlc.csv` | Only if JLC places the small parts: everything but the modules and the LED. Pair BOM/CPL files with the same suffix |

## Before ordering the PCB

1. Print `../out/fit-check-1to1.pdf` at 100 % and lay it on the Wayzn board: the four holes, J6/J7, the button pads
   and J2/J5 should line up (the drawing marks Wayzn's positions from the scan).
2. Light pipe: decide whether to reuse Wayzn's (if it comes off cleanly) or buy one; check the LED (D3) sits under
   its input.

## PCB settings

| Setting | Value |
|---|---|
| Layers | 4 (JLC default stackup) |
| Size | 33.94 x 152.6 mm |
| Thickness | 1.6 mm |
| Surface finish | ENIG (flat pads for the 0.5 mm-pitch LGA and the HTSSOP thermal pad) |
| Copper | 1 oz outer (the motor tracks are 0.8 mm for 1.1 A), 0.5 oz inner |
| Min track / clearance | 0.15 / 0.12 mm; vias 0.3/0.6 mm (motor 0.4/0.8): smallest hole 0.3 mm |
| Min via hole size | **0.3mm/(0.4/0.45mm)** (the default; a 0.2 mm option roughly doubles the price) |
| Via covering | Plugged (default): keeps solder from wicking down the DRV8876 thermal-pad vias |
| Quantity | 5 |
| Assembly | No, if you assemble it yourself |

**Stencil:** top only, 0.12 mm, electropolished. The board is 152.6 mm long: use a frame, or a jig of spare boards.

## Assembly at home

1. Bake the ESP32 modules if their bag has been open more than about a week (MSL 3).
2. Paste (Type 4), place every top SMD part (`../out/schematic-and-assembly.pdf`: checklist in placement order and
   one highlighted board view per line): the DRV8876's thermal pad gets paste; watch U3's pin-1 dot, D3's
   (RGB LED) pin-1 corner, D1/D2 cathode bands, C1's polarity.
3. Hotplate reflow (the board fits the 200 x 200 mm plate; nothing on the bottom).
4. Iron: J6, J7 (VH), SW3 (door button), J1 (1x6 cut from a strip). Leave JP1 open.
5. Test it on the bench before it goes in the door: [Building one](../../../docs/CONTROL-BOARD.md#building-one).
