<p align="center"><img src="docs/images/logo.svg#gh-light-mode-only" height="150" alt="Wayzn Afterlife logo: a sliding dog door with a gold paw print and a halo above it"><img src="docs/images/logo-dark.svg#gh-dark-mode-only" height="150" alt="Wayzn Afterlife logo: a sliding dog door with a gold paw print and a halo above it"></p>

# wayzn-afterlife

Open firmware and hardware that give a Wayzn sliding dog door local interfaces, so it keeps working
after Wayzn's cloud shuts down in March 2027.

As sold, the door can only be reached through the cloud: a cloud-connected module (an Electric Imp) on
its control board decides when it moves. The rest of the door needs no cloud: the motor, the motor
controller and the thermal sensor that sees the dog. This project replaces the cloud module, so the door
answers on your own network instead:

- **Wi-Fi:** the door answers simple web requests on your home network (a local [API](docs/API.md)).
  An [integration](https://github.com/aijayadams/wayzn) for Home Assistant, the open-source smart-home
  hub, is built on it. Works today, with either way below.
- **Thread:** a low-power radio network for smart-home devices. Over it the door speaks Matter, the
  standard that Apple Home, Google Home and Home Assistant all understand. Tested with a simulated door on our own control board; not connected to the real door yet.

Questions and build help: [Discord](https://discord.gg/PcHCGrkvbK). Bugs:
[issues](https://github.com/aijayadams/wayzn-afterlife/issues).

**Setting up a door:** the one-page [pairing guide](docs/PAIRING.md) covers Wi-Fi, claiming it for Home Assistant
and Matter pairing.

## Two ways to do it

Pick one; neither needs the other first. Older posts and the [lab log](docs/LOG.md) use earlier names: "Phase A" is the
ESP32 Add-on and "Phase B" is the Board swap.

<img src="docs/before-after.svg#gh-light-mode-only" alt="Original, ESP32 Add-on and Board swap, one row per layer of the door. Original: the Wayzn app, the Wayzn and Electric Imp clouds, and on Wayzn's control board the imp module, the STM32 motor controller and the DRV8828 motor driver. ESP32 Add-on, works today: your home automation over local Wi-Fi with no cloud, and an ESP32 dev board, separate from Wayzn's control board and wired to it, as the brain; Wayzn's board stays, with its STM32 and DRV8828 working and its imp module held off. Board swap, works in a door: your home automation over Matter on Thread, or Home Assistant and the local API over Wi-Fi; our own control board, where an ESP32-C5 (with an ESP32-H2 radio for Thread) is the brain and runs the motor itself through a DRV8876 with a 1.1 A cap; the STM32 is gone. The door itself (motor, encoder, 8×8 thermal sensor, case) is kept either way.">
<img src="docs/before-after-dark.svg#gh-dark-mode-only" alt="Original, ESP32 Add-on and Board swap, one row per layer of the door. Original: the Wayzn app, the Wayzn and Electric Imp clouds, and on Wayzn's control board the imp module, the STM32 motor controller and the DRV8828 motor driver. ESP32 Add-on, works today: your home automation over local Wi-Fi with no cloud, and an ESP32 dev board, separate from Wayzn's control board and wired to it, as the brain; Wayzn's board stays, with its STM32 and DRV8828 working and its imp module held off. Board swap, works in a door: your home automation over Matter on Thread, or Home Assistant and the local API over Wi-Fi; our own control board, where an ESP32-C5 (with an ESP32-H2 radio for Thread) is the brain and runs the motor itself through a DRV8876 with a 1.1 A cap; the STM32 is gone. The door itself (motor, encoder, 8×8 thermal sensor, case) is kept either way.">

| | ESP32 Add-on | Board swap |
|---|---|---|
| **What changes** | An ESP32 dev board is wired to Wayzn's control board and takes over from the cloud module | Wayzn's control board is replaced by an open one of the same size and connectors |
| **Who runs the motor** | Wayzn's own motor controller chip, with its firmware and force limit untouched | The new board's ESP32-C5, through a driver that caps the current at 1.1 A in hardware |
| **Wayzn parts it needs** | A working Wayzn control board | Only the door itself: motor, encoder, thermal sensor, case |
| **Controlled by** | Home Assistant, or anything that speaks the local HTTP [API](docs/API.md), over Wi-Fi | The same, plus Matter over Thread for everyday open and close (planned) |
| **To build one** | An ESP32 dev board, seven wires and a jumper | A PCB to order and assemble |
| **Firmware** | [`firmware/brain`](firmware/brain/) | [`firmware/control`](firmware/control/), and [`firmware/h2-door`](firmware/h2-door/) for the Thread radio |
| **Status** | Ran a real door every day until the Board swap took over | Runs a real door since December 19, 2026. One board built so far, so expect rough edges |

## Getting started with the ESP32 Add-on

You need:

- an ESP32 dev board, the classic kind sold as "DevKitC" or "WROOM-32" (a few dollars)
- a soldering iron and thin wire, and some practice soldering to small pads
- a computer with [PlatformIO](https://platformio.org/install/cli), the free tool that builds the firmware
  and loads it onto the ESP32

Opening the case varies from door to door. Some are a friction fit and come apart by hand; others are
glued and take patience and a prying tool. Allow an evening, more if yours is glued.

**1. Get the code, build it and flash it over USB,** before the ESP32 is wired to the door. Nothing needs
filling in: the door asks for your Wi-Fi later, from your phone.

```
git clone https://github.com/aijayadams/wayzn-afterlife
cd wayzn-afterlife/firmware/brain
pio run -e brain -t upload
```

**2. Put it on your Wi-Fi and claim it,** still on the bench if you like: follow the one-page
[setup guide](docs/PAIRING.md). The ESP32 starts a `wayzn-door-…` network; your phone gives it your Wi-Fi, and
Home Assistant (or the door page) claims it and gets its key. Doing this before step 3 means you can still
use the ESP32's BOOT button easily.

**3. Wire it to the door's control board:** seven wires and one jumper, all to test points and pads that
are already there. The diagram and the connection table are in
[How it works](docs/HOW-IT-WORKS.md#wiring-the-esp32). The ESP32 takes its power from the board, so from
here on **never plug in its USB while it is wired to the door.**

**4. Power the door and stand clear.** The thermal sensor warms up for 90 seconds. Then, once the doorway
has been empty for 10 seconds, the door calibrates itself: it opens fully and closes, which takes about
90 seconds.

**5. Use it from Home Assistant** with the [`wayzn`](https://github.com/aijayadams/wayzn) integration: install it
from HACS (as a custom repository) or by hand ([how](docs/PAIRING.md)), and it finds the door by itself. Travel, open width, hold time and the detector's
thresholds are settings there ([what each one does](docs/API.md)).

No Home Assistant? The [door control page](https://aijayadams.github.io/wayzn-afterlife/door/) does the same
from a browser on your network ([how](docs/API.md#from-a-web-page)).

**Later updates go over Wi-Fi,** with the door still. They need the door's key (Home Assistant shows it under
*Configure → Show the door key*; the door page under *Door key*):

```
WAYZN_DOOR_KEY=<the door key> pio run -e brain-ota -t upload --upload-port wayzn-esp.local
```

What the firmware does in each situation, the console and the tests to run before a flash are in
[firmware/brain/README.md](firmware/brain/README.md). How it decides a dog is at the door is in
[Detection](docs/DETECTION-RESEARCH.md).

## Board swap: our own board runs the door

<p align="center"><img src="docs/images/board-swap-in-door.jpg" width="760" alt="A Wayzn door unit with its cover off, mounted on a sliding door. Our green control board sits where Wayzn's was, next to the motor: the 12 V and motor cables plug in on its left, the thermal sensor and encoder cables on its right, and two thin antenna cables run from its two radio modules"></p>

**🎉 Since December 19, 2026 our own board runs a real dog door,** with no Wayzn electronics driving it. It fits where
Wayzn's board was and uses the same cables, motor and sensor. What it does today:

- **Opens and closes** from the button, from Home Assistant, or when the thermal sensor sees something warm that wants out.
- **Stops for what's in the way.** It won't close on a warm doorway, and it opens again when the motor suddenly has to
  push harder. A pillow in the doorway was enough.
- **Finds itself after a power cut** by touching the open end once. It remembers how far the door travels.
- **Lets go when you swing the arm up:** the arm retracts and stays put until you put it back and press the button.
- **Works with the same Home Assistant integration as the ESP32 Add-on,** which recognises the board by itself.

What each light colour and button press means: [firmware/control](firmware/control/README.md#the-button).

Not done yet: Matter on the real door, moving as fast as Wayzn did, and a test of the motor driver's own current cap (the
firmware's lower limit is tested). It has only run for a short time in one door, and no dog has used it yet (it has opened for a person's warmth), so for a proven build start with the ESP32 Add-on.
Every check and its result is on the [bring-up page](docs/CONTROL-BOARD-BRINGUP.md); the design is in
[CONTROL-BOARD.md](docs/CONTROL-BOARD.md).

The board has two radios, so a Board swap door is meant to answer two ways at once. Wi-Fi works today; Matter is next
([details](docs/CONTROL-BOARD.md#control-paths-matter-over-thread-and-the-local-api)):

<img src="docs/control-paths.svg#gh-light-mode-only" alt="Two ways to control a Board swap door. Everyday, Matter over Thread: a Matter controller (Home Assistant, tested; Apple or Google Home in principle) talks Matter to a Thread border router, which reaches the board's ESP32-H2 Thread radio; it carries open, close, stop, the position or unknown, and dog in the doorway. Everything, Wi-Fi: Home Assistant with the wayzn integration talks to the ESP32-C5 over the local HTTP API; it carries settings, calibration, detector levels, fault detail, diagnostics and logs. Both paths reach the C5's door logic. The integration path never refuses an open, which automations rely on; Matter may refuse one, for example in its error state.">
<img src="docs/control-paths-dark.svg#gh-dark-mode-only" alt="Two ways to control a Board swap door. Everyday, Matter over Thread: a Matter controller (Home Assistant, tested; Apple or Google Home in principle) talks Matter to a Thread border router, which reaches the board's ESP32-H2 Thread radio; it carries open, close, stop, the position or unknown, and dog in the doorway. Everything, Wi-Fi: Home Assistant with the wayzn integration talks to the ESP32-C5 over the local HTTP API; it carries settings, calibration, detector levels, fault detail, diagnostics and logs. Both paths reach the C5's door logic. The integration path never refuses an open, which automations rely on; Matter may refuse one, for example in its error state.">

- **Wi-Fi:** the same local API and Home Assistant integration as the ESP32 Add-on, for everything, including all
  settings. This path never refuses an open.
- **Matter over Thread:** open, close, stop, position and "dog in the doorway", from any Matter
  controller. Tested with a simulated door in Home Assistant. Matter may refuse an open, for example
  while the door reports an error, so don't build a dog's way out on it.

To build the firmware: [firmware/README.md](firmware/README.md). To build the board:
[hardware/control-board](hardware/control-board/).

## Documentation

| | |
|---|---|
| [How it works](docs/HOW-IT-WORKS.md) | ESP32 Add-on: Wayzn's board and its buses, the wiring, how the ESP32 brain is put together |
| [API](docs/API.md) | The local HTTP API, every setting, and how the door looks in Home Assistant |
| [Detection](docs/DETECTION-RESEARCH.md) | How the 8×8 thermal sensor is turned into "a dog wants out" and "the doorway isn't clear" |
| [Control board](docs/CONTROL-BOARD.md) · [bring-up](docs/CONTROL-BOARD-BRINGUP.md) | Board swap: design, safety and control paths; what has been tested and found |
| [STM32 firmware](docs/STM-FIRMWARE.md) · [protocol](docs/STM-PROTOCOL.md) · [hardware](docs/hardware/) | Wayzn's motor controller, its serial protocol, and measurements of the board |
| [Lab log](docs/LOG.md) · [plan](docs/PLAN.md) · [probing](docs/PROBING.md) | The research notebook: each session, the decisions, the probing procedures |

## What's where

| Path | For | What |
|---|---|---|
| `firmware/brain/` | Add-on | The firmware for an ESP32 on Wayzn's board |
| `firmware/control/` | Board swap | The firmware for our control board's ESP32-C5: runs the motor, the door logic and the API |
| `firmware/h2-door/` | Board swap | The control board's ESP32-H2: a simulated door over Matter, for testing |
| `hardware/control-board/` | Board swap | The control board: KiCad project generated from Python, fab and order files, assembly guide |
| `hardware/carrier/` | Add-on | A plug-in PCB for the ESP32 Add-on. Parked, since the wiring works |
| `tools/` | Both | Probing tools (UART and I2C sniffers, SWD dump, power test, Ghidra scripts) and the diagram generators |
| `captures/`, `photos/` | | Raw logs the docs cite; board photos and scans |

## Licence

- **Software** (firmware, tools, the door page) and documentation: [MIT](LICENSE).
- **Hardware** (everything in [hardware/](hardware/): schematics, board layouts, the carrier, fab outputs):
  [CERN-OHL-P v2](hardware/LICENSE), the permissive CERN Open Hardware Licence.

Both let you use, change, make and sell what's here, as long as you keep the notice. Wayzn's own firmware isn't
part of this repo and isn't covered: it is never published here.
