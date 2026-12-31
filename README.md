<p align="center"><img src="docs/images/logo.svg#gh-light-mode-only" height="150" alt="Wayzn Afterlife logo: a sliding dog door with a gold paw print and a halo above it"><img src="docs/images/logo-dark.svg#gh-dark-mode-only" height="150" alt="Wayzn Afterlife logo: a sliding dog door with a gold paw print and a halo above it"></p>

# wayzn-afterlife

Open firmware and hardware that keep a Wayzn sliding dog door working without Wayzn's cloud, which shuts down in March 2027.

As sold, the door depends on a cloud-connected module on its control board to decide when to move. This project replaces that
module, or the whole board, so the door runs on your own network:

- **Opens for your dog** using the door's own thermal sensor, and won't close on a warm doorway. This needs no network.
- **Home Assistant and a web page** control it over Wi-Fi, through a local [API](docs/API.md).
- **Apple Home, Google Home and other Matter apps** control it over Thread (Board swap only; tested with Apple Home and Home
  Assistant).

**Setting up a door:** [pairing guide](docs/PAIRING.md) · **Questions and build help:** [Discord](https://discord.gg/PcHCGrkvbK) ·
**Bugs:** [issues](https://github.com/aijayadams/wayzn-afterlife/issues)

## Two ways to do it

Pick one; neither needs the other.

<img src="docs/before-after.svg#gh-light-mode-only" alt="Original, ESP32 Add-on and Board swap, one row per layer of the door. Original: the Wayzn app, the Wayzn and Electric Imp clouds, and on Wayzn's control board the imp module, the STM32 motor controller and the DRV8828 motor driver. ESP32 Add-on, works today: your home automation over local Wi-Fi with no cloud, and an ESP32 dev board, separate from Wayzn's control board and wired to it, as the brain; Wayzn's board stays, with its STM32 and DRV8828 working and its imp module held off. Board swap, works in a door: your home automation over Matter on Thread, or Home Assistant and the local API over Wi-Fi; our own control board, where an ESP32-C5 (with an ESP32-H2 radio for Thread) is the brain and runs the motor itself through a DRV8876 with a 1.1 A cap; the STM32 is gone. The door itself (motor, encoder, 8×8 thermal sensor, case) is kept either way.">
<img src="docs/before-after-dark.svg#gh-dark-mode-only" alt="Original, ESP32 Add-on and Board swap, one row per layer of the door. Original: the Wayzn app, the Wayzn and Electric Imp clouds, and on Wayzn's control board the imp module, the STM32 motor controller and the DRV8828 motor driver. ESP32 Add-on, works today: your home automation over local Wi-Fi with no cloud, and an ESP32 dev board, separate from Wayzn's control board and wired to it, as the brain; Wayzn's board stays, with its STM32 and DRV8828 working and its imp module held off. Board swap, works in a door: your home automation over Matter on Thread, or Home Assistant and the local API over Wi-Fi; our own control board, where an ESP32-C5 (with an ESP32-H2 radio for Thread) is the brain and runs the motor itself through a DRV8876 with a 1.1 A cap; the STM32 is gone. The door itself (motor, encoder, 8×8 thermal sensor, case) is kept either way.">

| | ESP32 Add-on | Board swap |
|---|---|---|
| **What changes** | An ESP32 dev board is wired to Wayzn's control board and takes over from the cloud module | Wayzn's control board is replaced by ours, with the same size and connectors |
| **Who runs the motor** | Wayzn's motor controller, with its own firmware and force limit | Our board, with a force limit in firmware and a 1.1 A current cap in hardware |
| **Wayzn parts it needs** | A working control board | Only the door: motor, encoder, thermal sensor, case |
| **Controlled by** | Home Assistant, or anything that uses the [API](docs/API.md) | The same, plus Matter over Thread |
| **Arm swung up** | | Retracts the arm and leaves the door alone until you press the button |
| **To build one** | An ESP32 dev board, seven wires and a jumper | A circuit board to order and assemble |
| **Status** | Ran a real door every day | Runs a real door every day since December 19, 2026. One board built so far: [known limits](docs/CONTROL-BOARD.md#known-limits) |

<p align="center"><img src="docs/images/board-swap-in-door.jpg" width="760" alt="A Wayzn door unit with its cover off, mounted on a sliding door. Our green control board sits where Wayzn's was, next to the motor: the 12 V and motor cables plug in on its left, the thermal sensor and encoder cables on its right, and two thin antenna cables run from its two radio modules"></p>

## Getting started with the ESP32 Add-on

You need:

- an ESP32 dev board, the classic kind sold as "DevKitC" or "WROOM-32" (a few dollars)
- a soldering iron and thin wire, and some practice soldering to small pads
- a computer with [PlatformIO](https://platformio.org/install/cli), the free tool that builds the firmware
  and loads it onto the ESP32
- Home Assistant, or just a web browser on your network, to control the door

Opening the case varies from door to door. Some are a friction fit and come apart by hand; others are
glued and take patience and a prying tool. Allow an evening, more if yours is glued.

**1. Flash the ESP32 over USB, on the bench,** before it is wired to anything. Nothing needs filling in: the door
asks for your Wi-Fi later, from your phone.

```
git clone https://github.com/aijayadams/wayzn-afterlife
cd wayzn-afterlife/firmware/brain
pio run -e brain -t upload
```

Or skip PlatformIO and flash the [ready-made firmware](firmware/README.md#ready-made-firmware) from the latest release.

Unplug the USB when it's done.

**2. Wire it to the door's control board:** seven wires and one jumper, all to test points and pads that are already
there. The diagram and the connection table are in [ESP32 Add-on: wiring](docs/ADD-ON.md#wiring-the-esp32). The ESP32
takes its power from the board, so from here on **never plug in its USB while it is wired to the door.** Leave the
case open for now.

**3. Power the door and stand clear.** The thermal sensor warms up for 90 seconds. Then, once the doorway has been
empty for 10 seconds, the door calibrates itself: it opens fully and closes, which takes about 90 seconds. Meanwhile
the new ESP32, which doesn't know any Wi-Fi yet, starts its own `wayzn-door-…` network for setup.

If it hasn't closed properly after a few minutes, or stays open with a fault, go on with steps 4 and 5. Then measure
with a tape how far the panel slides from fully closed to fully open, enter it as **Expected travel**, and press
**Clear fault**: it calibrates again. On some doors Wayzn's motor controller can't finish a calibration without it.

**4. If you use Home Assistant, install the [`wayzn`](https://github.com/aijayadams/wayzn) integration,** from HACS
(as a custom repository) or by hand ([how](docs/PAIRING.md)).

**5. Put the door on your Wi-Fi and claim it,** with the one-page [setup guide](docs/PAIRING.md): your phone joins
the door's network and gives it your Wi-Fi, then Home Assistant (or the door page) finds the door, claims it and
keeps its key. About five minutes.

**6. Check it, then close the case.** Open and close it once from Home Assistant or the door page. Travel, open
width, hold time and the detector's thresholds are settings there ([what each one does](docs/API.md)). The ESP32's
BOOT button (setup again, or a factory reset) is inside the case once it's closed, but you only need it if the door
loses your Wi-Fi for good.

No Home Assistant? The [door control page](https://aijayadams.github.io/wayzn-afterlife/door/) does the same
from a browser on your network ([how](docs/API.md#from-a-web-page)).

**Later updates go over Wi-Fi,** with the door still. They need the door's key (Home Assistant shows it under
*Configure → Show the door key*; the door page under *Door key*):

```
pip install noiseprotocol
WAYZN_DOOR_KEY=<the door key> python3 tools/door.py wayzn-esp.local update wayzn-esp32-addon-<version>-update.bin
```

## Getting started with the Board swap

You need the board ([hardware/control-board](hardware/control-board/): order it, then fit the parts the fab
doesn't), a 3.3 V USB-serial adapter for the very first flash, a 12 V bench supply,
and Home Assistant or a web browser. To build the firmware yourself you also need
[Rust](firmware/control-rs/README.md#build-it) and [ESP-IDF](firmware/h2-door/README.md#build-and-flash).

1. **On the bench, flash the ESP32-C5 once over serial:** 12 V from the bench supply, the adapter on the board's J1
   header, nothing else plugged in ([how](docs/CONTROL-BOARD.md#first-flash)). Build it, or use the
   [ready-made firmware](firmware/README.md#ready-made-firmware). Everything after this goes over Wi-Fi.
2. **Still on the bench, put it on your Wi-Fi and claim it** with the [setup guide](docs/PAIRING.md) (install the
   Home Assistant integration first if you use it).
3. **Flash the Thread radio (ESP32-H2) through the C5,** over Wi-Fi with the door's key:
   `WAYZN_DOOR_KEY=<the door key> python tools/h2-pairing/h2test.py flash build` from `firmware/h2-door`
   ([details](firmware/h2-door/README.md#build-and-flash)), or its
   [ready-made firmware](firmware/README.md#ready-made-firmware).
4. **Power off, take out Wayzn's board and fit ours** with the same cables: 12 V, motor, thermal sensor, encoder.
5. **Power the door, stand clear and teach it the door once** with two buttons on the door page ([how](docs/PAIRING.md#step-3-teach-it-your-door-board-swap)):
   the ends of its travel, the closed position and the normal motor current. After that, a power cut only makes it touch
   the open end.
6. **Optional: add it to Apple Home, Google Home or another Matter app** by scanning the code Home Assistant or the
   door page shows ([setup guide](docs/PAIRING.md#optional-apple-home-google-home-and-other-matter-apps-board-swap)).

Later updates to both chips go over Wi-Fi with the door still; [firmware/README.md](firmware/README.md) has the
commands and the tests to run first.

## Documentation

| | |
|---|---|
| **Using it** | [Pairing guide](docs/PAIRING.md) · [Finding out what's wrong](docs/DEBUGGING.md) · [Button and light (Board swap)](firmware/control-rs/README.md#the-button) · [API and settings](docs/API.md) · [Encryption](docs/ENCRYPTION.md) |
| **ESP32 Add-on** | [Wiring and design](docs/ADD-ON.md) · [Firmware](firmware/brain/README.md) |
| **Board swap** | [The control board](docs/CONTROL-BOARD.md) · [Parts, pins and ordering](hardware/control-board/README.md) · [Firmware](firmware/control-rs/README.md) · [Matter firmware](firmware/h2-door/README.md) |
| **Both** | [Dog detection](docs/DETECTION.md) · [Firmware overview](firmware/README.md) |
| **Wayzn's hardware** | [Control board](docs/hardware/WYP-BC-100.md) · [Dimensions](docs/hardware/WYP-BC-100-MECHANICAL.md) · [Pin map](docs/hardware/STM32-PINMAP.md) · [Thermal sensor board](docs/hardware/ir-sensor-board.md) · [Motor controller firmware](docs/STM-FIRMWARE.md) · [Its protocol](docs/STM-PROTOCOL.md) |

### Tools and data

| | |
|---|---|
| [tools/door-app](tools/door-app/) | The door control web page |
| [tools/uart-sniffer](tools/uart-sniffer/), [tools/i2c-sniffer](tools/i2c-sniffer/) | Listen to Wayzn's board, or drive its motor controller, from an ESP32 |
| [tools/swd-dump](tools/swd-dump/), [tools/ghidra](tools/ghidra/) | Read your own board's motor controller firmware, and decompile it |
| [tools/h2-pairing](tools/h2-pairing/) | Flash and test the Board swap's Thread radio |
| [tools/power-test](tools/power-test/) | Check that a 3.3 V supply can run an ESP32 |
| [tools/diagrams](tools/diagrams/), [tools/wiring](tools/wiring/) | Generate the diagrams in these docs |
| [captures](captures/), [door-config](door-config/), [photos](photos/) | Raw recordings, one door's calibration, board photos |
| [hardware/carrier](hardware/carrier/) | An earlier plug-in board for the ESP32 Add-on, never built |

## Licence

- **Software** (firmware, tools, the door page) and documentation: [MIT](LICENSE).
- **Hardware** (everything in [hardware/](hardware/): schematics, board layouts, the carrier, fab outputs):
  [CERN-OHL-P v2](hardware/LICENSE), the permissive CERN Open Hardware Licence.

Both let you use, change, make and sell what's here, as long as you keep the notice. Wayzn's own firmware isn't
part of this repo and isn't covered: it is never published here.
