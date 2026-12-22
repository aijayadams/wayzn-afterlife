# The control board (Board swap)

Our replacement for Wayzn's WYP-BC-100 control board. Same outline, mounting holes, connectors and button position, so it
fits the case and uses the door's own cables, motor, encoder and thermal sensor. Nothing on it is Wayzn's, and Wayzn's
board stays intact: going back means moving the connectors.

<p align="center"><img src="images/board-swap-in-door.jpg" width="760" alt="The control board in the door unit, cover off, with the motor, thermal sensor, encoder and antennas connected"></p>

- Design files, parts, pin map and ordering: [hardware/control-board](../hardware/control-board/README.md)
- Firmware, button, light and console: [firmware/control](../firmware/control/README.md)
- Matter radio firmware: [firmware/h2-door](../firmware/h2-door/README.md)

<img src="control-board-blocks.svg#gh-light-mode-only" alt="The blocks of our control board, roughly where they sit: 12 V input, motor output, 3.3 V supply, motor driver, status LED, door button, ESP32-C5 for the door logic, motor control and Wi-Fi, ESP32-H2 for Matter over Thread, programming pins, accelerometer, thermal sensor and encoder connectors">
<img src="control-board-blocks-dark.svg#gh-dark-mode-only" alt="The blocks of our control board, roughly where they sit: 12 V input, motor output, 3.3 V supply, motor driver, status LED, door button, ESP32-C5 for the door logic, motor control and Wi-Fi, ESP32-H2 for Matter over Thread, programming pins, accelerometer, thermal sensor and encoder connectors">

## What replaces what

| Function | Wayzn's board | Ours |
|---|---|---|
| Door logic | imp004m module and Wayzn's cloud | ESP32-C5 |
| Motor control | STM32F051 | ESP32-C5 |
| Motor driver | DRV8828, current capped at 1.03 A | DRV8876, current cap set to 1.10 A |
| Radios | Wi-Fi and Bluetooth (imp004m) | Wi-Fi 6 on 2.4 and 5 GHz (C5), Thread (ESP32-H2) |
| Accelerometer | KXTJ3 | LIS2DH12 |
| 3.3 V supply | buck regulator | TPS54202 buck, 2 A |
| Input protection | Schottky diode | Schottky diode and a 12 V surge clamp (TVS) |
| Status light | LED under the light pipe | RGB LED under the same light pipe |
| 12 V, motor, encoder, sensor connectors | J7, J6, J5, J2 | The same connectors, pin orders and positions |

## Motor control

The C5 does everything; there is no separate motor controller.

- **Position:** the encoder is counted in hardware (PCNT, x4), so Wi-Fi activity can't lose counts. About 767 counts per
  inch.
- **Drive:** 20 kHz PWM on the driver's EN pin, direction on PH.
- **Speed:** a speed controller runs about once a millisecond during a move, with ramps at both ends. Normal moves run at
  800 counts/s (about 1 in/s); finding an end runs at 400 or slower.
- **Current:** read from the driver's current output (3.0 V/A) and averaged over 50 ms. Single readings swing by
  hundreds of mA at a steady speed.
- **Normal current:** a calibration records the usual current along the travel, per direction, at 400 and 800 counts/s.

### Finding its position

The encoder only counts movement, so after a power cut the position is unknown and is reported as unknown. The door then
touches the open end, which is enough because the travel is stored. A full calibration (both ends, then the normal current)
runs only when asked for. A software restart keeps the position.

The drive cuts its own motor current at both ends of its travel, so "stopped with no current" is an end and "stopped, still
drawing current" is something in the way. A loose motor wire looks like an end, so an end only counts once the arm has moved
away from it and touched it again.

### What stops a move

| Guard | Limit |
|---|---|
| Something warm in the doorway while closing | Stops and opens again |
| Current rises above this move's own normal | 90 mA closing (160 mA in the last 15 mm, at the seal), 150 mA opening |
| Average current | 850 mA; 700 mA when closing without a learned normal |
| Current peak held for 10 ms | 1.05 A |
| No movement | 0.2 s |
| Much slower than asked | 0.15 s |
| Move takes too long | Set from its distance and speed |
| Driver fault, or 12 V below 9 V for 20 ms | Stops |
| The door's button | Stops |
| Control loop stuck for 0.4 s | A separate timer puts the motor driver to sleep; the watchdog then restarts the board |
| Motor driver's current cap | 1.10 A, set by resistors, whatever the firmware does |

- A door that is stiffer along its whole length is not treated as blocked: each move first takes the steady extra, up to
  150 mA, as its baseline.
- **Opening keeps going through a push,** because a dog may shove the panel to get out faster and opening can't squeeze it.
  The other limits still apply, and a push that lasts over 2 s stops the move.
- The driver's enable, direction and sleep pins have pull-downs, so the motor is off during reset, flashing and brownouts.

## Control paths

The door answers on two paths at once:

<img src="control-paths.svg#gh-light-mode-only" alt="Two ways to control a Board swap door. Everyday, Matter over Thread: a Matter controller (Home Assistant or Apple Home, tested; Google Home in principle) talks Matter to a Thread border router, which reaches the board's ESP32-H2 Thread radio; it carries open, close, stop, the position or unknown, and dog in the doorway. Everything, Wi-Fi: Home Assistant with the wayzn integration talks to the ESP32-C5 over the local HTTP API; it carries settings, calibration, detector levels, fault detail, diagnostics and logs. Both paths reach the C5's door logic. The integration path never refuses an open, which automations rely on; Matter may refuse one, for example in its error state.">
<img src="control-paths-dark.svg#gh-dark-mode-only" alt="Two ways to control a Board swap door. Everyday, Matter over Thread: a Matter controller (Home Assistant or Apple Home, tested; Google Home in principle) talks Matter to a Thread border router, which reaches the board's ESP32-H2 Thread radio; it carries open, close, stop, the position or unknown, and dog in the doorway. Everything, Wi-Fi: Home Assistant with the wayzn integration talks to the ESP32-C5 over the local HTTP API; it carries settings, calibration, detector levels, fault detail, diagnostics and logs. Both paths reach the C5's door logic. The integration path never refuses an open, which automations rely on; Matter may refuse one, for example in its error state.">

- **Wi-Fi:** the [local API](API.md), used by the `wayzn` Home Assistant integration and the door page. It carries
  everything, including settings, calibration and faults. An open is refused only while the arm is swung up.
- **Matter over Thread:** open, close, stop, calibrate, position and "dog in the doorway". Matter has no fields for the
  door's settings. A Matter controller can refuse an open while the door reports an error, so don't rely on Matter to
  let a dog out.

Both paths end at the same checks in the C5.

## Test results

One board has been built, by hand. It has run a door in daily use since December 19, 2026.

| Block | Result |
|---|---|
| 3.3 V supply, 12 V sense | Good; 11.5 V measured after the input diode on a 12 V supply |
| ESP32-C5 | ESP32-C5HR8 rev 1.2, 8 MB flash, 8 MB PSRAM |
| ESP32-H2 | ESP32-H2FH4S rev 1.2, 4 MB flash; flashed over Wi-Fi through the C5 |
| Wi-Fi updates | Work, about 50 s |
| Matter over Thread | Pairs with Home Assistant and Apple Home |
| Motor, panel off | 13,557 counts of travel; about 350 counts/s at 220-235 mA and 30 % power |
| Motor, panel on | 13,424 counts to the closed door; closing takes 330-425 mA and opening 490-570 mA at 800 counts/s |
| End finding | Repeats within 5 counts |
| Blocked close | A pillow stops it on a rise of about 90 mA, and the door opens again |
| Warm doorway | Reverses a close, and holds one back until the doorway is clear |
| Button, light, accelerometer, thermal sensor, encoder | Work |

## Known limits

- The 1.10 A hardware cap hasn't been tested: the firmware stops well below it.
- The closed door is springy. At the default pressure it closes fully, but the latch can need a slight push.
- It moves more slowly than Wayzn's firmware did.
- A factory reset and set-up from new hasn't been run on this board (it has on the ESP32 Add-on).

## Mechanics

33.94 x 152.6 mm, four holes on 27.95 x 146.3 mm. Full measurements:
[WYP-BC-100-MECHANICAL.md](hardware/WYP-BC-100-MECHANICAL.md). Below, our parts drawn over a scan of Wayzn's board.

![The new board's parts outlined over a 1200 dpi scan of the Wayzn board: post holes, power and motor connector pins and the door button line up exactly](images/control-board-on-wayzn-scan.jpg)

## Building one

<p>
<img src="images/bringup/01-bare-board-power-end.jpg" width="320" alt="Bare control board held in hand, power end: 12 V input, buck converter and motor driver footprints, J1 programming holes">
<img src="images/bringup/05-board-1-populated.jpg" width="320" alt="Board 1 with paste and parts placed: both ESP32 modules, the buck inductor and the connectors">
<img src="images/bringup/07-board-1-assembled.jpg" width="240" alt="Board 1 assembled after reflow">
</p>

Ordering and assembly: [ORDER.md](../hardware/control-board/fab/ORDER.md). Test a new board in this order:

1. **Bench, current-limited 12 V supply, motor unplugged:** check 3.3 V, flash the C5, then run `status`, `i2c scan`, `acc`
   and `enc` on the [console](../firmware/control/README.md#console).
2. **Motor connected, arm off the panel:** `motor jog` for short moves, then `measure` for both ends.
3. **In the door, panel on, doorway clear:** `closed`, `learn`, then `door on`.

### First flash

The first flash needs a 3.3 V USB-serial adapter on J1: GND to GND, adapter RX to TXO, adapter TX to RXI. Hold BOOT, tap
RESET, release BOOT, then from `firmware/control`:

```
pio run -e control -t upload --upload-port <port>
```

Later updates go over Wi-Fi.

### Hardware notes for firmware

- **Status LED (WS2812B-2020):** needs a "0" pulse of 220-380 ns. Arduino's `rgbLedWrite()` sends 400 ns, which shows wrong
  colours; the firmware sends its own 300/800/1250 ns frames.
- **PlatformIO board:** `esp32-c5-devkitc1-n8r4` with 8 MB flash and DIO mode. `esp32-c5-devkitc-1` is a 4 MB board and
  boot-loops with an 8 MB partition table.
- **UART to the H2 (GPIO13/14):** `Serial1.begin()` in `setup()` leaves it unattached, so the firmware starts it on first
  use.
- **`psram_mspi: Failed to allocate dummy cacheline`** at boot is harmless; the PSRAM works.
- **Low currents:** the current reading is 15-30 % low around 10 mA.
