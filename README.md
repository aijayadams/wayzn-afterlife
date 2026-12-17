<p align="center"><img src="docs/images/logo.png" width="140" alt="Wayzn Afterlife logo: a sliding dog door with a gold paw print and a halo above it"></p>

# wayzn-afterlife

**Your Wayzn dog door doesn't have to die with the cloud, and it can come back better.**

> **Questions, build help, or just want to talk doors?** Join us on **[Discord](https://discord.gg/PcHCGrkvbK)**.
> [Issues](https://github.com/aijayadams/wayzn-afterlife/issues) are for bugs.

Wayzn is shutting its service down in March 2027. The door itself is a good machine: a
strong motor, a careful motor controller and a thermal sensor that sees your dog. Only its
"brain" depends on the cloud. Replace the brain and the door runs entirely on your own
network.

![Original, Phase A and Phase B, one row per layer of the door. Original: the Wayzn app, the Wayzn and Electric Imp clouds, and on Wayzn's control board the imp module, the STM32 motor controller and the DRV8828 motor driver. Phase A, works today: your home automation over local Wi-Fi with no cloud, and an ESP32 brain in place of the imp; Wayzn's STM32 and DRV8828 stay. Phase B, first board on the bench: your home automation over Matter on Thread, or Home Assistant and the local API over Wi-Fi; our own control board, where an ESP32-C5 (with an ESP32-H2 radio for Thread) is the brain and runs the motor itself through a DRV8876 with a 1.1 A cap; the STM32 is gone. The door itself (motor, encoder, 8×8 thermal sensor, case) is kept in every stage.](docs/before-after.svg)

| | What it is | Status |
|---|---|---|
| **[Phase A](#phase-a-an-esp32-brain-for-your-door)** | An ESP32 dev board wired to the door's own control board, replacing the cloud brain | **Works today**, in a real door every day. **Start here.** |
| **[Phase B](#phase-b-our-own-control-board)** | A new control board that replaces Wayzn's: same size and connectors, and the ESP32 drives the motor itself | **First board built**, being tested on the bench. Not ready for a door yet |

## Phase A: an ESP32 brain for your door

- **No cloud, no account.** Nothing a company can switch off.
- **Local control:** open, close, live status and every setting over a small HTTP
  [API](docs/API.md), with a Home Assistant integration
  ([aijayadams/wayzn](https://github.com/aijayadams/wayzn), local mode).
- **Better dog detection** than Wayzn's small/medium/large setting: fewer false opens, and
  the door won't close on a dog standing beside it ([below](#how-it-sees-your-dog)).
- **Wayzn's safety stays.** Its motor controller and force limit keep running untouched,
  and anything unexpected leaves the door **open**: a dog is never locked out.

<p align="center"><img src="docs/images/ha-controls.png" width="380" alt="The door in Home Assistant. Controls: open and close, auto open, clear fault. Sensors: fault, obstruction, presence. Configuration: auto close, expected travel, hold open time, obstruction detection, occupied threshold, open position in inches, presence threshold. Diagnostic: last move effort, travel"></p>

### What it takes

An evening, if you're comfortable soldering wires to small pads.

1. **Open the case.** It's friction fit: no tools.
2. **Wire an ESP32 dev board:** seven wires and one jumper, all to test points and pads
   already on Wayzn's board ([connection table](docs/HOW-IT-WORKS.md#wiring-the-esp32)).

   ![Wiring the ESP32 to the Wayzn board](docs/wiring.svg)
3. **Flash the Phase A firmware, [firmware/brain](firmware/brain/)** (PlatformIO), once over USB, with the board
   unpowered; after that it updates over Wi-Fi.

### How it sees your dog

![An 8x8 thermal view with a dog shows up as a few warm pixels. "Presence" opens the door; the more sensitive "occupied" level means the door never closes on anything in the doorway.](docs/presence.svg)

- **Every pixel learns its own background and noise**, so a dog shows up even when it
  warms one pixel at the edge of the view.
- **Two levels:** *presence* opens the door; *occupied* is more sensitive and stops or
  reverses a close. A false "occupied" only keeps the door open a little longer, so its
  setting can be made more sensitive, never less.

**Learned from living with it:** a dog lying by the door leaves a warm patch on the floor
that looks just like a dog holding still, and it kept the door open for minutes after the
dog had gone. Faint warmth that hasn't changed for 90 s now counts for nothing, unless it
ever reached the level of a body:

![Two charts of one pixel's warmth over time. Left, the dog has gone: a faint warm patch stays just above the occupied level, unchanged for 90 s, then is let go and counts for nothing; when a dog steps back onto the spot the warmth jumps above the body level and it is occupied at once. Right, a dog lying perfectly still: its warmth reached the body level, so it is never let go however still it lies.](docs/left-behind-heat.svg)

A day of door recordings, labelled against a camera on the doorway, set these numbers and
is now the detector's test suite ([details](docs/DETECTION-RESEARCH.md#7-residue-warmth-a-dog-leaves-behind-verified-on-21-labelled-captures)).

## Phase B: our own control board

Phase A still relies on Wayzn's board and its motor controller. Phase B replaces that board
with an open design, so a door can be repaired without Wayzn parts and the motor control is
open too. Its firmware is [firmware/control](firmware/control/) (not the Phase A `brain`).

<p align="center"><img src="docs/images/bringup/07-board-1-assembled.jpg" width="380" alt="The first control board, assembled: the ESP32-C5 and ESP32-H2 modules in the middle, the power and motor-driver section at one end, the sensor connectors and the BOOT/RESET buttons at the other"></p>

- **One chip decides and drives.** An ESP32-C5 runs the door logic, Wi-Fi and the motor
  loop through a DRV8876 driver; its hardware counts encoder pulses and makes the PWM, so
  Wi-Fi can't upset the motor.
- **Safety in hardware:** the driver caps the motor current at 1.1 A (Wayzn's limit), and
  resistors hold the motor off through any reset, crash or update.
- **Drop-in:** Wayzn's outline, post holes, connectors and button position, measured from
  scans, so the door's cables and case fit unchanged.
- **Two ways in** (below): Matter over Thread for everyday open and close, from any Matter
  controller; Wi-Fi and the Home Assistant integration for everything.

### Two ways to control it

The board has two radios: the C5's Wi-Fi and an ESP32-H2 for Thread. Phase B will answer on both,
at the same time:

![Two ways to control a Phase B door. Everyday, Matter over Thread: a Matter controller (Home Assistant, tested; Apple or Google Home in principle) talks Matter to a Thread border router, which reaches the board's ESP32-H2 Thread radio; it carries open, close, stop, the position or unknown, and dog in the doorway. Everything, Wi-Fi: Home Assistant with the wayzn integration talks to the ESP32-C5 over the local HTTP API; it carries settings, calibration, detector levels, fault detail, diagnostics and logs. Both paths reach the C5's door logic. The integration path never refuses an open, which automations rely on; Matter may refuse one, for example in its error state.](docs/control-paths.svg)

| | **Matter over Thread** | **Wi-Fi: local API + Home Assistant integration** |
|---|---|---|
| For | Everyday use: open, close, stop, where the door is (or "unknown"), dog in the doorway | Everything: all settings, calibration, the detector's levels, fault detail, diagnostics, logs |
| Works with | Any Matter controller with a Thread border router (Home Assistant, and in principle Apple Home and Google Home) | Home Assistant with the [`wayzn`](https://github.com/aijayadams/wayzn) integration, as in Phase A |
| Setup | Pair with the phone, like any Matter device | Wi-Fi credentials, then the integration |
| Status | Tested on the bench with a simulated door ([results](docs/CONTROL-BOARD-BRINGUP.md#matter-door-a-simulated-door-in-home-assistant)) | Phase A's API, to be carried over |

Matter's door type (the Closure) covers the day-to-day: in Home Assistant a simulated door showed up
as a door, opened and closed in about half a second, reported "unknown" when it didn't know, and
reversed when a dog arrived mid-close. It has no place for the deeper settings, so those will always
need the integration. A door set up once over Wi-Fi can then live on Matter alone.

The two paths make different promises. **The integration never refuses an open:** Home Assistant
automations that let the dog out depend on that. **Matter follows Matter's own rules,** so it may refuse an
open, for example while the door reports an error. That's fine for a button on a phone, where the person
sees the refusal, but don't build a dog's way out on the Matter path.

### Where it stands

The first board is hand-built and on the bench, tested one block at a time:

![The control board drawn as blocks, roughly where they sit. Working on the bench: 12 V input, motor output and motor driver (driving a 1 kΩ test load both ways, reading its current), 3.3 V supply, status LED, ESP32-C5 (Wi-Fi, OTA updates), ESP32-H2 (Thread and Matter test), programming header and buttons, accelerometer. Not tested yet: door button (press test), thermal sensor and encoder connectors (need their boards).](docs/bringup-status.svg)

Next: the sensor connectors, then the motor with the belt disengaged, then the
motor-control firmware. Every check and what it found: **[bring-up](docs/CONTROL-BOARD-BRINGUP.md)**.
Design: [CONTROL-BOARD.md](docs/CONTROL-BOARD.md).

## Go deeper

| | |
|---|---|
| [How it works](docs/HOW-IT-WORKS.md) · [API](docs/API.md) | Phase A: the board, its buses, the brain's design; the local API and every setting |
| [Detection research](docs/DETECTION-RESEARCH.md) | The thermal sensor, the detector, and the left-behind-heat rule |
| [Control board](docs/CONTROL-BOARD.md) · [bring-up](docs/CONTROL-BOARD-BRINGUP.md) | Phase B: design, safety and control approach; what's been tested and found |
| [STM32 firmware](docs/STM-FIRMWARE.md) · [protocol](docs/STM-PROTOCOL.md) · [hardware](docs/hardware/) | Wayzn's motor controller, its serial protocol, and the board's measurements |
| [Lab log](docs/LOG.md) · [plan](docs/PLAN.md) · [probing](docs/PROBING.md) | The research notebook: every session, the decisions, the probing procedures |
| [AGENTS.md](AGENTS.md) | The principles every change follows |

Wayzn's own STM32 firmware isn't published here; [tools/swd-dump](tools/swd-dump/) reads
your board's copy if you want one.

## What's where

**Which firmware is which:** `firmware/brain` is Phase A (an ESP32 on Wayzn's board), `firmware/control` is Phase B (our own board). More in [firmware/README.md](firmware/README.md).

| Path | Phase | What |
|---|---|---|
| `firmware/brain/` | A | **Flash this into a door today.** ESP32 dev board on Wayzn's board; Wayzn's STM32 runs the motor |
| `firmware/control/` | B | Our control board's ESP32-C5: bring-up firmware for now (hardware checks, motor held off) |
| `hardware/control-board/` | B | The control board: KiCad project generated from Python, fab and order files, schematic and assembly guide |
| `hardware/carrier/` | A | A plug-in PCB for the Phase A brain; parked, since the wiring works |
| `docs/` | A, B | Everything above |
| `tools/` | A, B | Probing tools (UART/I2C sniffers, SWD dump, power test, Ghidra scripts) and the diagram generators |
| `captures/`, `photos/` | | Raw logs the docs cite; board photos and scans (labels blurred, no metadata) |

## Join in

Own a Wayzn door? Come and talk about it on **[Discord](https://discord.gg/PcHCGrkvbK)**: questions,
build help, photos and ideas.

[Issues](https://github.com/aijayadams/wayzn-afterlife/issues) are for bugs in the
firmware or the board design: what you saw, and how to make it happen again.

**[Join the Discord](https://discord.gg/PcHCGrkvbK)** and say hi. Every door that keeps running is a win.
